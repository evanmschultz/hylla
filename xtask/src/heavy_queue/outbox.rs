//! The heavy queue's notice outbox: the notices each run owes its holder (submitted, ended), kept
//! durably, and their delivery through an [`Adapter`].
//!
//! Nothing here talks to the board or starts a process; the adapter is the transport. A notice's
//! session and card come from the holder's [`Assignment`](super::config::Assignment) in the config,
//! never from the request. The outbox knows nothing of slots or locks, so a notice that waits holds
//! no build slot, and it needs no requester: a client that disconnects loses nothing.
//!
//! Layout under the config's `state_dir`: `notices/r<N>.json`, one file per run, outside the run
//! folders, so a run the store sweeps keeps the notices it still owes. Writes go through the
//! store's fsynced temp-and-rename. One service owns the outbox: [`Outbox::open`] holds an
//! exclusive lock on `outbox.lock` for the outbox's life. Every time is unix seconds the caller
//! passes in, so tests need no clock.

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::config::Config;
use super::store::{Meta, RunId, private_dir, read_json, remove_temps, sync_dir, write_atomic};

const NOTICES_DIR: &str = "notices";
const OUTBOX_LOCK_FILE: &str = "outbox.lock";

/// Which notice of a run this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    Submitted,
    Ended,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Submitted => "submitted",
            EventKind::Ended => "ended",
        }
    }
}

/// A notice's id. It comes from the run and the kind alone, so the same notice has the same id
/// across retries and restarts, and an idempotent adapter can drop a repeat by it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EventId(pub String);

impl EventId {
    pub fn of(run: RunId, kind: EventKind) -> Self {
        Self(format!("heavy-queue/{run}/{}", kind.as_str()))
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One notice, as the adapter sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: EventId,
    pub run: RunId,
    pub kind: EventKind,
    pub holder: String,
    /// From the holder's assignment.
    pub session: String,
    /// From the holder's assignment.
    pub card: String,
    pub body: String,
}

/// Where a notice's delivery stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Delivery {
    /// Due at `next_at`; `attempts` sends were made before.
    Pending {
        attempts: u32,
        next_at: u64,
    },
    Delivered {
        item_id: String,
    },
    /// A send may have landed. Tried again only through an adapter that is idempotent by event
    /// id; otherwise it stays, and shows as uncertain.
    Uncertain {
        reason: String,
    },
    /// Known not delivered, and not tried again.
    Failed {
        reason: String,
    },
}

/// A notice and its delivery, as the outbox keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub event: Event,
    pub delivery: Delivery,
    /// Every send made, across restarts.
    pub sends: u32,
    /// Written before a send and cleared with its outcome. Found set on open, it means the service
    /// stopped mid-send, so the send may have landed.
    pub in_flight: bool,
    /// An earlier send may have landed, so a later refusal cannot prove the notice was never
    /// written.
    pub maybe_sent: bool,
    /// The reason of the last send that did not deliver.
    pub last_reason: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// `notices/r<N>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunNotices {
    run: RunId,
    holder: String,
    /// The run's `submitted_at`, so a store whose run counter was reset cannot match these
    /// notices to a newer run of the same number.
    submitted_at: u64,
    events: Vec<Record>,
}

/// What [`Outbox::reconcile`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reconciled {
    /// The notices it recorded, which the outbox lacked.
    pub added: Vec<EventId>,
    /// Runs whose holder has no notice assignment in the config, so they get no notice.
    pub unassigned: Vec<RunId>,
}

/// What one send did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered {
        item_id: String,
    },
    /// Known not written. `retryable` says whether a later send may succeed.
    NotDelivered {
        reason: String,
        retryable: bool,
    },
    /// The write may or may not have happened: a lost reply, a timeout, a write not yet visible.
    Uncertain {
        reason: String,
    },
}

/// What a holder's client reports after it was handed a notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientReport {
    /// Written to the board as this entry.
    Delivered { item_id: String },
    /// The write may or may not have landed.
    Uncertain { reason: String },
}

/// A transport for notices.
pub trait Adapter {
    /// True when a repeat send of one event id never makes a second write. Only then is an
    /// uncertain send tried again.
    fn idempotent_by_event_id(&self) -> bool;
    fn deliver(&mut self, event: &Event) -> Outcome;
}

/// When a retry is due: `base_secs` doubled per send, capped at `max_secs`. After
/// `max_attempts` sends a notice is not tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    pub base_secs: u64,
    pub max_secs: u64,
    pub max_attempts: u32,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            base_secs: 30,
            max_secs: 3600,
            max_attempts: 10,
        }
    }
}

impl Backoff {
    /// The wait after the `sends`-th send.
    pub fn delay(&self, sends: u32) -> u64 {
        let shift = sends.saturating_sub(1).min(32);
        self.base_secs
            .saturating_mul(1u64 << shift)
            .min(self.max_secs)
    }
}

pub struct Outbox {
    dir: PathBuf,
    /// The exclusive lock on `outbox.lock`; the kernel frees it when the outbox drops or the
    /// process dies.
    _lock: File,
}

impl Outbox {
    /// Opens the outbox under `state_dir` and takes its lock. A send a stopped service left in
    /// flight becomes uncertain; pending and uncertain notices stay as they were.
    pub fn open(state_dir: &Path, now: u64) -> Result<Self> {
        private_dir(state_dir)?;
        let lock = take_lock(state_dir)?;
        let dir = state_dir.join(NOTICES_DIR);
        private_dir(&dir)?;
        remove_temps(&dir)?;
        let outbox = Self { dir, _lock: lock };
        outbox.recover(now)?;
        Ok(outbox)
    }

    fn path(&self, run: RunId) -> PathBuf {
        self.dir.join(format!("{run}.json"))
    }

    fn load(&self, run: RunId) -> Result<Option<RunNotices>> {
        read_json(&self.path(run))
    }

    fn save(&self, notices: &RunNotices) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(notices).context("cannot encode notices")?;
        write_atomic(&self.path(notices.run), &bytes)
    }

    /// Every run's notices, oldest run first.
    fn all(&self) -> Result<Vec<RunNotices>> {
        let mut all = Vec::new();
        for entry in fs::read_dir(&self.dir)
            .with_context(|| format!("cannot list {}", self.dir.display()))?
        {
            let entry = entry?;
            let is_notices = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with('r') && n.ends_with(".json"));
            if !is_notices || !entry.file_type()?.is_file() {
                continue;
            }
            if let Some(notices) = read_json::<RunNotices>(&entry.path())? {
                if entry.path() != self.path(notices.run) {
                    bail!(
                        "{} holds the notices of {}",
                        entry.path().display(),
                        notices.run
                    );
                }
                all.push(notices);
            }
        }
        all.sort_by_key(|n| n.run);
        Ok(all)
    }

    fn recover(&self, now: u64) -> Result<()> {
        for mut notices in self.all()? {
            if settle_cut_off(&mut notices, now) {
                self.save(&notices)?;
            }
        }
        Ok(())
    }

    /// Records the `kind` notice of `meta`'s run, addressed by its holder's assignment in
    /// `config`. A second call for the same run and kind changes nothing and returns the same id.
    pub fn enqueue(
        &mut self,
        config: &Config,
        meta: &Meta,
        kind: EventKind,
        now: u64,
    ) -> Result<EventId> {
        Ok(self.add(config, meta, kind, now)?.0)
    }

    /// Records the notices every run in `runs` owes and the outbox lacks: a submitted notice for
    /// each, and an ended notice for each finished one. A crash between the store's write and the
    /// enqueue loses no notice, so the service calls this right after it opens the store. A run
    /// whose holder has no assignment is skipped and listed.
    pub fn reconcile(&mut self, config: &Config, runs: &[Meta], now: u64) -> Result<Reconciled> {
        let mut done = Reconciled::default();
        for meta in runs {
            if !config.notices.contains_key(&meta.holder) {
                done.unassigned.push(meta.id);
                continue;
            }
            let mut kinds = vec![EventKind::Submitted];
            if meta.state.is_finished() {
                kinds.push(EventKind::Ended);
            }
            for kind in kinds {
                let (id, added) = self.add(config, meta, kind, now)?;
                if added {
                    done.added.push(id);
                }
            }
        }
        Ok(done)
    }

    /// [`Self::enqueue`], also saying whether the notice is new.
    fn add(
        &mut self,
        config: &Config,
        meta: &Meta,
        kind: EventKind,
        now: u64,
    ) -> Result<(EventId, bool)> {
        let id = EventId::of(meta.id, kind);
        let mut notices = self.load(meta.id)?.unwrap_or_else(|| RunNotices {
            run: meta.id,
            holder: meta.holder.clone(),
            submitted_at: meta.submitted_at,
            events: Vec::new(),
        });
        if notices.holder != meta.holder {
            bail!(
                "the notices of {} belong to holder {:?}, not {:?}",
                meta.id,
                notices.holder,
                meta.holder
            );
        }
        if notices.submitted_at != meta.submitted_at {
            bail!(
                "the notices of {} belong to a run submitted at {}, not at {}; the run counter \
                 was reset",
                meta.id,
                notices.submitted_at,
                meta.submitted_at
            );
        }
        if notices.events.iter().any(|r| r.event.id == id) {
            return Ok((id, false));
        }
        if kind == EventKind::Ended && !meta.state.is_finished() {
            bail!("run {} has not ended; it is {}", meta.id, meta.state);
        }
        let assignment = config.notices.get(&meta.holder).ok_or_else(|| {
            anyhow!(
                "holder {:?} has no notice assignment in the config",
                meta.holder
            )
        })?;
        notices.events.push(Record {
            event: Event {
                id: id.clone(),
                run: meta.id,
                kind,
                holder: meta.holder.clone(),
                session: assignment.session.clone(),
                card: assignment.card.clone(),
                body: body(meta, kind),
            },
            delivery: Delivery::Pending {
                attempts: 0,
                next_at: now,
            },
            sends: 0,
            in_flight: false,
            maybe_sent: false,
            last_reason: None,
            created_at: now,
            updated_at: now,
        });
        self.save(&notices)?;
        Ok((id, true))
    }

    /// Every notice the outbox holds, oldest run first, so a status view shows each one's state.
    pub fn records(&self) -> Result<Vec<Record>> {
        Ok(self.all()?.into_iter().flat_map(|n| n.events).collect())
    }

    pub fn record(&self, run: RunId, kind: EventKind) -> Result<Option<Record>> {
        let id = EventId::of(run, kind);
        Ok(self
            .load(run)?
            .and_then(|n| n.events.into_iter().find(|r| r.event.id == id)))
    }

    /// The holder's notices still owed (pending or uncertain), oldest run first, as they stand. A
    /// look changes nothing, so anyone may look without making a notice seem maybe sent.
    pub fn owed(&self, holder: &str) -> Result<Vec<Record>> {
        Ok(self
            .all()?
            .into_iter()
            .filter(|notices| notices.holder == holder)
            .flat_map(|notices| notices.events)
            .filter(|record| {
                matches!(
                    record.delivery,
                    Delivery::Pending { .. } | Delivery::Uncertain { .. }
                )
            })
            .collect())
    }

    /// The holder's notices still owed (pending or uncertain), oldest run first, handed to its
    /// client, which writes them to the board. The client may write a notice before it reports
    /// back, so each pending notice handed out is marked as maybe sent: the record returned shows
    /// the mark as it stood before this hand-out, and a pump never resends it through an adapter
    /// that is not idempotent.
    pub fn hand_out(&mut self, holder: &str, now: u64) -> Result<Vec<Record>> {
        let mut out = Vec::new();
        for mut notices in self.all()? {
            if notices.holder != holder {
                continue;
            }
            let mut changed = settle_cut_off(&mut notices, now);
            for record in &mut notices.events {
                match record.delivery {
                    Delivery::Pending { .. } => {
                        out.push(record.clone());
                        record.maybe_sent = true;
                        record.sends = record.sends.saturating_add(1);
                        record.updated_at = now;
                        changed = true;
                    }
                    Delivery::Uncertain { .. } => out.push(record.clone()),
                    Delivery::Delivered { .. } | Delivery::Failed { .. } => {}
                }
            }
            if changed {
                self.save(&notices)?;
            }
        }
        Ok(out)
    }

    /// Records what the holder's client says became of one of its own notices. Refused for another
    /// holder's notice, for a delivered notice reported with another item, and for a delivered
    /// notice reported uncertain. Returns the notice's delivery.
    pub fn report(
        &mut self,
        event: &EventId,
        holder: &str,
        report: ClientReport,
        now: u64,
    ) -> Result<Delivery> {
        for mut notices in self.all()? {
            let Some(i) = notices.events.iter().position(|r| &r.event.id == event) else {
                continue;
            };
            let record = &mut notices.events[i];
            if record.event.holder != holder {
                bail!(
                    "notice {event} belongs to holder {:?}, not {holder:?}",
                    record.event.holder
                );
            }
            let next = match (&record.delivery, report) {
                (Delivery::Delivered { item_id }, ClientReport::Delivered { item_id: new }) => {
                    if *item_id != new {
                        bail!("notice {event} is already delivered as item {item_id}, not {new}");
                    }
                    return Ok(record.delivery.clone());
                }
                (Delivery::Delivered { item_id }, ClientReport::Uncertain { .. }) => {
                    bail!("notice {event} is already delivered as item {item_id}");
                }
                (_, ClientReport::Delivered { item_id }) => {
                    record.last_reason = None;
                    Delivery::Delivered { item_id }
                }
                (_, ClientReport::Uncertain { reason }) => {
                    record.maybe_sent = true;
                    record.last_reason = Some(reason.clone());
                    Delivery::Uncertain { reason }
                }
            };
            record.in_flight = false;
            record.delivery = next.clone();
            record.updated_at = now;
            self.save(&notices)?;
            return Ok(next);
        }
        bail!("there is no notice {event}")
    }

    /// Sends each due notice once (see [`is_due`]). Each send is marked in flight, durably, before
    /// it starts; a mark still set here, left by a send whose save failed or whose adapter
    /// panicked, makes the notice uncertain first. Returns each notice sent with its new delivery.
    pub fn pump(
        &mut self,
        adapter: &mut dyn Adapter,
        backoff: &Backoff,
        now: u64,
    ) -> Result<Vec<(EventId, Delivery)>> {
        let idempotent = adapter.idempotent_by_event_id();
        let mut sent = Vec::new();
        for mut notices in self.all()? {
            if settle_cut_off(&mut notices, now) {
                self.save(&notices)?;
            }
            let due: Vec<usize> = notices
                .events
                .iter()
                .enumerate()
                .filter(|(_, r)| is_due(r, idempotent, backoff, now))
                .map(|(i, _)| i)
                .collect();
            for i in due {
                notices.events[i].in_flight = true;
                notices.events[i].updated_at = now;
                self.save(&notices)?;
                let outcome = adapter.deliver(&notices.events[i].event);
                let record = &mut notices.events[i];
                record.in_flight = false;
                record.sends = record.sends.saturating_add(1);
                settle(record, outcome, idempotent, backoff, now);
                sent.push((record.event.id.clone(), record.delivery.clone()));
                self.save(&notices)?;
            }
        }
        Ok(sent)
    }

    /// Removes the notices of each run whose every notice is delivered or failed and unchanged for
    /// `keep_secs`. A run with a pending or uncertain notice is always kept, and so is every run in
    /// `held`, the runs the store still holds: their settled notices are the proof that stops a
    /// later enqueue or reconcile from sending them again.
    pub fn prune(&mut self, now: u64, keep_secs: u64, held: &[RunId]) -> Result<Vec<RunId>> {
        let mut removed = Vec::new();
        for notices in self.all()? {
            if held.contains(&notices.run) {
                continue;
            }
            let settled = notices.events.iter().all(|r| {
                matches!(
                    r.delivery,
                    Delivery::Delivered { .. } | Delivery::Failed { .. }
                ) && now.saturating_sub(r.updated_at) >= keep_secs
            });
            if !settled {
                continue;
            }
            let path = self.path(notices.run);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot remove {}", path.display()));
                }
            }
            removed.push(notices.run);
        }
        if !removed.is_empty() {
            sync_dir(&self.dir)?;
        }
        Ok(removed)
    }
}

/// Makes each notice left in flight uncertain, since its send may have landed. Returns whether any
/// changed.
fn settle_cut_off(notices: &mut RunNotices, now: u64) -> bool {
    let mut changed = false;
    for record in notices.events.iter_mut().filter(|r| r.in_flight) {
        record.in_flight = false;
        record.maybe_sent = true;
        record.delivery = Delivery::Uncertain {
            reason: "a send was cut off and may have landed".into(),
        };
        record.updated_at = now;
        changed = true;
    }
    changed
}

/// Whether `record` is sent now. A notice an earlier send may have written goes again only
/// through an adapter where a repeat makes no second write, and an uncertain one keeps the send
/// limit and the backoff.
fn is_due(record: &Record, idempotent: bool, backoff: &Backoff, now: u64) -> bool {
    match record.delivery {
        Delivery::Pending { next_at, .. } => next_at <= now && (idempotent || !record.maybe_sent),
        Delivery::Uncertain { .. } => {
            idempotent
                && record.sends < backoff.max_attempts
                && record
                    .updated_at
                    .saturating_add(backoff.delay(record.sends))
                    <= now
        }
        Delivery::Delivered { .. } | Delivery::Failed { .. } => false,
    }
}

/// Moves `record` to the delivery `outcome` calls for.
fn settle(record: &mut Record, outcome: Outcome, idempotent: bool, backoff: &Backoff, now: u64) {
    let sends = record.sends;
    let retry = |reason: String| {
        if sends < backoff.max_attempts {
            Ok(Delivery::Pending {
                attempts: sends,
                next_at: now.saturating_add(backoff.delay(sends)),
            })
        } else {
            Err(format!("{reason}; stopped after {sends} sends"))
        }
    };
    record.updated_at = now;
    let delivery = match outcome {
        Outcome::Delivered { item_id } => {
            record.last_reason = None;
            Delivery::Delivered { item_id }
        }
        Outcome::Uncertain { reason } => {
            record.maybe_sent = true;
            record.last_reason = Some(reason.clone());
            if idempotent {
                retry(reason).unwrap_or_else(|reason| Delivery::Uncertain { reason })
            } else {
                Delivery::Uncertain { reason }
            }
        }
        Outcome::NotDelivered { reason, retryable } => {
            record.last_reason = Some(reason.clone());
            let next = if retryable {
                retry(reason)
            } else {
                Err(reason)
            };
            match next {
                Ok(pending) => pending,
                // An earlier send may have landed, so this refusal does not prove the notice absent.
                Err(reason) if record.maybe_sent => Delivery::Uncertain {
                    reason: format!("an earlier send may have landed; then: {reason}"),
                },
                Err(reason) => Delivery::Failed { reason },
            }
        }
    };
    record.delivery = delivery;
}

fn body(meta: &Meta, kind: EventKind) -> String {
    match kind {
        EventKind::Submitted => format!(
            "{} submitted by {}: {}",
            meta.id,
            meta.holder,
            meta.argv.join(" ")
        ),
        EventKind::Ended => match (meta.code, &meta.reason) {
            (Some(code), _) => format!("{} ended {} (exit {code})", meta.id, meta.state),
            (None, Some(reason)) => format!("{} ended {}: {reason}", meta.id, meta.state),
            (None, None) => format!("{} ended {}", meta.id, meta.state),
        },
    }
}

/// Opens `<state_dir>/outbox.lock` and takes an exclusive lock on it without waiting.
fn take_lock(state_dir: &Path) -> Result<File> {
    let path = state_dir.join(OUTBOX_LOCK_FILE);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!(
            "another heavy queue service holds {}; this one opens nothing",
            path.display()
        ),
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

/// A board stand-in for tests: it keeps the writes it committed and plays a script of behaviours,
/// one per new write.
#[cfg(test)]
pub(crate) mod fixture {
    use std::collections::{BTreeMap, VecDeque};

    use super::{Adapter, Event, EventId, Outcome};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Step {
        /// Commits the write and replies.
        Accept,
        /// Commits the write; the reply is lost.
        LoseReply,
        /// Commits the write; the read-back that confirms it misses this many times, then sees it.
        VisibleAfter(u32),
        /// Writes nothing.
        Refuse { reason: String, retryable: bool },
    }

    /// One write the board holds.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Write {
        pub event_id: EventId,
        pub item_id: String,
        pub session: String,
        pub card: String,
    }

    #[derive(Debug, Default)]
    pub struct FixtureAdapter {
        pub idempotent: bool,
        script: VecDeque<Step>,
        pub writes: Vec<Write>,
        pub sends: usize,
        /// Read-backs each item still misses.
        hidden: BTreeMap<String, u32>,
    }

    impl FixtureAdapter {
        /// Plays `script` in order, then accepts every write.
        pub fn new(idempotent: bool, script: impl IntoIterator<Item = Step>) -> Self {
            Self {
                idempotent,
                script: script.into_iter().collect(),
                ..Self::default()
            }
        }

        fn commit(&mut self, event: &Event) -> String {
            let item_id = format!("item-{}", self.writes.len() + 1);
            self.writes.push(Write {
                event_id: event.id.clone(),
                item_id: item_id.clone(),
                session: event.session.clone(),
                card: event.card.clone(),
            });
            item_id
        }

        fn read_back(&mut self, item_id: String) -> Outcome {
            match self.hidden.get_mut(&item_id) {
                Some(misses) if *misses > 0 => {
                    *misses -= 1;
                    Outcome::Uncertain {
                        reason: "written but not yet visible".into(),
                    }
                }
                _ => Outcome::Delivered { item_id },
            }
        }
    }

    impl Adapter for FixtureAdapter {
        fn idempotent_by_event_id(&self) -> bool {
            self.idempotent
        }

        fn deliver(&mut self, event: &Event) -> Outcome {
            self.sends += 1;
            // An idempotent board finds the write it holds for this id and makes no second one.
            if self.idempotent
                && let Some(held) = self.writes.iter().find(|w| w.event_id == event.id)
            {
                let item_id = held.item_id.clone();
                return self.read_back(item_id);
            }
            match self.script.pop_front().unwrap_or(Step::Accept) {
                Step::Accept => Outcome::Delivered {
                    item_id: self.commit(event),
                },
                Step::LoseReply => {
                    self.commit(event);
                    Outcome::Uncertain {
                        reason: "the reply was lost".into(),
                    }
                }
                Step::VisibleAfter(misses) => {
                    let item_id = self.commit(event);
                    self.hidden.insert(item_id.clone(), misses);
                    self.read_back(item_id)
                }
                Step::Refuse { reason, retryable } => Outcome::NotDelivered { reason, retryable },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::fixture::{FixtureAdapter, Step};
    use super::*;
    use crate::heavy_queue::config::tests::GOOD;
    use crate::heavy_queue::request::Request;
    use crate::heavy_queue::store::{Change, Limits, RunSpec, State, Store, Submitted};

    const T0: u64 = 1_000_000;
    const HOUR: u64 = 3600;

    fn config() -> Config {
        Config::parse(GOOD).unwrap()
    }

    fn state_dir(dir: &TempDir) -> PathBuf {
        dir.path().join("queue")
    }

    fn fresh() -> (TempDir, Store, Outbox) {
        let dir = TempDir::new().unwrap();
        let (store, _) = Store::open(&state_dir(&dir), T0).unwrap();
        let outbox = Outbox::open(&state_dir(&dir), T0).unwrap();
        (dir, store, outbox)
    }

    fn reopen(dir: &TempDir, now: u64) -> Outbox {
        Outbox::open(&state_dir(dir), now).unwrap()
    }

    fn run(store: &mut Store, holder: &str, key: &str) -> Meta {
        let spec = RunSpec {
            holder: holder.into(),
            key: key.into(),
            request_hash: format!("hash-{key}"),
            checkout: format!("/repo/lanes/wt-{holder}").into(),
            argv: vec!["cargo".into(), "test".into()],
            env_keys: Vec::new(),
        };
        let Submitted::New(id) = store.submit(&spec, T0).unwrap() else {
            panic!("expected a new run");
        };
        store.meta(id).unwrap().unwrap()
    }

    fn submitted(outbox: &mut Outbox, meta: &Meta) -> EventId {
        outbox
            .enqueue(&config(), meta, EventKind::Submitted, T0)
            .unwrap()
    }

    fn delivery(outbox: &Outbox, meta: &Meta) -> Delivery {
        outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap()
            .delivery
    }

    fn backoff() -> Backoff {
        Backoff {
            base_secs: 30,
            max_secs: 600,
            max_attempts: 5,
        }
    }

    #[test]
    fn the_event_id_comes_from_the_run_and_kind_alone() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        assert_eq!(id, EventId::of(meta.id, EventKind::Submitted));
        assert_eq!(id.to_string(), format!("heavy-queue/{}/submitted", meta.id));
        assert_ne!(id, EventId::of(meta.id, EventKind::Ended));
        // A second enqueue keeps the one notice and its id.
        assert_eq!(submitted(&mut outbox, &meta), id);
        assert_eq!(outbox.records().unwrap().len(), 1);
    }

    #[test]
    fn the_event_id_is_stable_across_a_restart() {
        let (dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        drop(outbox);
        let mut outbox = reopen(&dir, T0 + 1);
        let records = outbox.records().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].event.id, id);
        assert_eq!(submitted(&mut outbox, &meta), id);
        assert_eq!(outbox.records().unwrap().len(), 1);
    }

    #[test]
    fn a_plain_success_delivers_once() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut adapter = FixtureAdapter::new(false, []);
        let sent = outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        let delivered = Delivery::Delivered {
            item_id: "item-1".into(),
        };
        assert_eq!(
            sent,
            [(
                EventId::of(meta.id, EventKind::Submitted),
                delivered.clone()
            )]
        );
        assert_eq!(delivery(&outbox, &meta), delivered);
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(adapter.writes.len(), 1);
    }

    #[test]
    fn the_destination_comes_from_the_holders_assignment() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        submitted(&mut outbox, &ada);
        submitted(&mut outbox, &bo);
        let mut adapter = FixtureAdapter::new(false, []);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        let to: Vec<_> = adapter
            .writes
            .iter()
            .map(|w| (w.session.as_str(), w.card.as_str()))
            .collect();
        assert_eq!(to, [("ada-session", "lane-ada"), ("bo-session", "lane-bo")]);
    }

    #[test]
    fn a_request_cannot_name_a_recipient_or_card() {
        for extra in [
            r#""card":"lane-bo""#,
            r#""session":"orch""#,
            r#""to":["orch"]"#,
        ] {
            let text = format!(
                r#"{{"holder":"ada","key":"k1","checkout":"/repo/lanes/wt-ada","argv":["cargo"],{extra}}}"#
            );
            let err = serde_json::from_str::<Request>(&text).unwrap_err();
            assert!(err.to_string().contains("unknown field"), "{extra}: {err}");
        }
    }

    #[test]
    fn a_holder_with_no_assignment_gets_no_notice() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let mut config = config();
        config.notices.remove("ada");
        let err = outbox
            .enqueue(&config, &meta, EventKind::Submitted, T0)
            .unwrap_err();
        assert!(err.to_string().contains("no notice assignment"), "{err}");
        assert!(outbox.records().unwrap().is_empty());
    }

    #[test]
    fn an_ended_notice_waits_for_the_run_to_end() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let err = outbox
            .enqueue(&config(), &meta, EventKind::Ended, T0)
            .unwrap_err();
        assert!(err.to_string().contains("has not ended"), "{err}");
        let ended = store
            .set_state(meta.id, State::Cancelled, Change::default(), T0)
            .unwrap();
        let id = outbox
            .enqueue(&config(), &ended, EventKind::Ended, T0)
            .unwrap();
        assert_eq!(id, EventId::of(meta.id, EventKind::Ended));
        let record = outbox.record(meta.id, EventKind::Ended).unwrap().unwrap();
        assert_eq!(record.event.body, format!("{} ended cancelled", meta.id));
    }

    #[test]
    fn a_lost_reply_on_a_non_idempotent_adapter_stays_uncertain_and_is_not_sent_again() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut adapter = FixtureAdapter::new(false, [Step::LoseReply]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        let uncertain = Delivery::Uncertain {
            reason: "the reply was lost".into(),
        };
        assert_eq!(delivery(&outbox, &meta), uncertain);
        for later in [T0 + 30, T0 + HOUR, T0 + 100 * HOUR] {
            assert!(
                outbox
                    .pump(&mut adapter, &backoff(), later)
                    .unwrap()
                    .is_empty()
            );
        }
        assert_eq!((adapter.sends, adapter.writes.len()), (1, 1));
        // It shows as uncertain.
        let shown = outbox.records().unwrap();
        assert_eq!(shown[0].delivery, uncertain);
    }

    #[test]
    fn a_lost_reply_on_an_idempotent_adapter_is_retried_into_one_write() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut adapter = FixtureAdapter::new(true, [Step::LoseReply]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Pending {
                attempts: 1,
                next_at: T0 + 30
            }
        );
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), T0 + 29)
                .unwrap()
                .is_empty()
        );
        outbox.pump(&mut adapter, &backoff(), T0 + 30).unwrap();
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Delivered {
                item_id: "item-1".into()
            }
        );
        assert_eq!(adapter.sends, 2);
        assert_eq!(adapter.writes.len(), 1, "{:?}", adapter.writes);
    }

    #[test]
    fn a_write_visible_only_later_is_delivered_once_it_shows() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut adapter = FixtureAdapter::new(true, [Step::VisibleAfter(2)]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Pending { attempts: 1, .. }
        ));
        outbox.pump(&mut adapter, &backoff(), T0 + 30).unwrap();
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Pending {
                attempts: 2,
                next_at: T0 + 90
            }
        );
        outbox.pump(&mut adapter, &backoff(), T0 + 90).unwrap();
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Delivered {
                item_id: "item-1".into()
            }
        );
        assert_eq!((adapter.sends, adapter.writes.len()), (3, 1));
    }

    #[test]
    fn a_write_visible_only_later_on_a_non_idempotent_adapter_stays_uncertain() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut adapter = FixtureAdapter::new(false, [Step::VisibleAfter(1)]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        outbox.pump(&mut adapter, &backoff(), T0 + HOUR).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Uncertain { .. }
        ));
        assert_eq!((adapter.sends, adapter.writes.len()), (1, 1));
    }

    #[test]
    fn a_permanent_refusal_fails_and_is_not_sent_again() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let refuse = Step::Refuse {
            reason: "no such card".into(),
            retryable: false,
        };
        let mut adapter = FixtureAdapter::new(false, [refuse]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Failed {
                reason: "no such card".into()
            }
        );
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!((adapter.sends, adapter.writes.len()), (1, 0));
    }

    #[test]
    fn a_refusal_after_a_send_that_may_have_landed_stays_uncertain() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut lost = FixtureAdapter::new(true, [Step::LoseReply]);
        outbox.pump(&mut lost, &backoff(), T0).unwrap();
        // A second transport that does not see the first write refuses for good.
        let refuse = Step::Refuse {
            reason: "closed".into(),
            retryable: false,
        };
        let mut refusing = FixtureAdapter::new(true, [refuse]);
        outbox.pump(&mut refusing, &backoff(), T0 + 30).unwrap();
        let Delivery::Uncertain { reason } = delivery(&outbox, &meta) else {
            panic!("expected uncertain, got {:?}", delivery(&outbox, &meta));
        };
        assert!(reason.contains("may have landed"), "{reason}");
    }

    #[test]
    fn a_retryable_refusal_backs_off_by_the_given_clock() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let busy = || Step::Refuse {
            reason: "busy".into(),
            retryable: true,
        };
        let mut adapter = FixtureAdapter::new(false, [busy(), busy(), busy()]);
        let mut now = T0;
        for (attempts, wait) in [(1, 30), (2, 60), (3, 120)] {
            outbox.pump(&mut adapter, &backoff(), now).unwrap();
            assert_eq!(
                delivery(&outbox, &meta),
                Delivery::Pending {
                    attempts,
                    next_at: now + wait
                }
            );
            assert!(
                outbox
                    .pump(&mut adapter, &backoff(), now + wait - 1)
                    .unwrap()
                    .is_empty()
            );
            now += wait;
        }
        outbox.pump(&mut adapter, &backoff(), now).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Delivered { .. }
        ));
        assert_eq!((adapter.sends, adapter.writes.len()), (4, 1));
    }

    #[test]
    fn the_wait_is_capped_and_retries_stop_at_the_limit() {
        let limit = Backoff {
            base_secs: 30,
            max_secs: 100,
            max_attempts: 3,
        };
        assert_eq!(
            [1, 2, 3, 4, 40].map(|n| limit.delay(n)),
            [30, 60, 100, 100, 100]
        );
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let busy = || Step::Refuse {
            reason: "busy".into(),
            retryable: true,
        };
        let mut adapter = FixtureAdapter::new(false, [busy(), busy(), busy(), busy()]);
        for now in [T0, T0 + HOUR, T0 + 2 * HOUR, T0 + 3 * HOUR] {
            outbox.pump(&mut adapter, &limit, now).unwrap();
        }
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Failed {
                reason: "busy; stopped after 3 sends".into()
            }
        );
        assert_eq!(adapter.sends, 3);
    }

    #[test]
    fn a_restart_keeps_pending_and_uncertain_notices() {
        let (dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        submitted(&mut outbox, &ada);
        submitted(&mut outbox, &bo);
        let busy = Step::Refuse {
            reason: "busy".into(),
            retryable: true,
        };
        let mut adapter = FixtureAdapter::new(false, [busy, Step::LoseReply]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        let before = outbox.records().unwrap();
        assert!(matches!(before[0].delivery, Delivery::Pending { .. }));
        assert!(matches!(before[1].delivery, Delivery::Uncertain { .. }));
        drop(outbox);
        let mut outbox = reopen(&dir, T0 + 10);
        assert_eq!(outbox.records().unwrap(), before);
        // Pending goes on; uncertain stays without an idempotent adapter.
        let mut adapter = FixtureAdapter::new(false, []);
        outbox.pump(&mut adapter, &backoff(), T0 + 30).unwrap();
        assert!(matches!(
            delivery(&outbox, &ada),
            Delivery::Delivered { .. }
        ));
        assert!(matches!(delivery(&outbox, &bo), Delivery::Uncertain { .. }));
        assert_eq!(adapter.sends, 1);
    }

    #[test]
    fn an_uncertain_notice_stops_at_the_send_limit_and_keeps_the_backoff() {
        let limit = Backoff {
            base_secs: 30,
            max_secs: 600,
            max_attempts: 3,
        };
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        // Never visible, so every send stays uncertain.
        let mut adapter = FixtureAdapter::new(true, [Step::VisibleAfter(100)]);
        let mut now = T0;
        for _ in 0..5 {
            outbox.pump(&mut adapter, &limit, now).unwrap();
            now += HOUR;
        }
        assert_eq!(adapter.sends, 3);
        assert_eq!(adapter.writes.len(), 1);
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Uncertain { .. }
        ));
    }

    #[test]
    fn an_uncertain_notice_waits_out_its_backoff() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut blind = FixtureAdapter::new(false, [Step::LoseReply]);
        outbox.pump(&mut blind, &backoff(), T0).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Uncertain { .. }
        ));
        let mut idempotent = FixtureAdapter::new(true, []);
        // One send was made, so the wait is 30 seconds from the last change.
        assert!(
            outbox
                .pump(&mut idempotent, &backoff(), T0 + 29)
                .unwrap()
                .is_empty()
        );
        outbox.pump(&mut idempotent, &backoff(), T0 + 30).unwrap();
        assert_eq!(idempotent.sends, 1);
    }

    #[test]
    fn a_maybe_sent_pending_notice_is_not_sent_through_a_non_idempotent_adapter() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut lost = FixtureAdapter::new(true, [Step::LoseReply]);
        outbox.pump(&mut lost, &backoff(), T0).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Pending { attempts: 1, .. }
        ));
        let mut blind = FixtureAdapter::new(false, []);
        assert!(
            outbox
                .pump(&mut blind, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(blind.sends, 0);
        outbox.pump(&mut lost, &backoff(), T0 + HOUR).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Delivered { .. }
        ));
        assert_eq!(lost.writes.len(), 1);
    }

    /// Reads the outbox's file inside each send, to see what a crash there would leave.
    struct Peek {
        path: PathBuf,
        in_flight: Vec<bool>,
    }

    impl Adapter for Peek {
        fn idempotent_by_event_id(&self) -> bool {
            false
        }

        fn deliver(&mut self, event: &Event) -> Outcome {
            let notices = read_json::<RunNotices>(&self.path).unwrap().unwrap();
            let record = notices
                .events
                .iter()
                .find(|r| r.event.id == event.id)
                .unwrap();
            self.in_flight.push(record.in_flight);
            Outcome::Delivered {
                item_id: "item-1".into(),
            }
        }
    }

    #[test]
    fn a_send_is_marked_in_flight_on_disk_before_it_starts() {
        let (dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut peek = Peek {
            path: state_dir(&dir)
                .join(NOTICES_DIR)
                .join(format!("{}.json", meta.id)),
            in_flight: Vec::new(),
        };
        outbox.pump(&mut peek, &backoff(), T0).unwrap();
        assert_eq!(peek.in_flight, [true]);
        let record = outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap();
        assert!(!record.in_flight);
    }

    #[test]
    fn a_send_cut_off_inside_a_running_service_is_not_sent_again_blindly() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        // As a failed save after the send, or a caught panic in the adapter, would leave it.
        let mut notices = outbox.load(meta.id).unwrap().unwrap();
        notices.events[0].in_flight = true;
        outbox.save(&notices).unwrap();
        let mut blind = FixtureAdapter::new(false, []);
        assert!(
            outbox
                .pump(&mut blind, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(blind.sends, 0);
        let record = outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap();
        assert!(!record.in_flight && record.maybe_sent);
        assert!(matches!(record.delivery, Delivery::Uncertain { .. }));
    }

    #[test]
    fn a_reset_run_counter_cannot_reuse_an_older_runs_notices() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut newer = meta.clone();
        newer.submitted_at = T0 + HOUR;
        let err = outbox
            .enqueue(&config(), &newer, EventKind::Submitted, T0 + HOUR)
            .unwrap_err();
        assert!(err.to_string().contains("run counter was reset"), "{err}");
    }

    #[test]
    fn a_runs_notices_belong_to_its_holder() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut other = meta.clone();
        other.holder = "bo".into();
        let err = outbox
            .enqueue(&config(), &other, EventKind::Submitted, T0)
            .unwrap_err();
        assert!(err.to_string().contains("belong to holder"), "{err}");
    }

    #[test]
    fn a_notices_file_under_another_runs_name_is_refused() {
        let (dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let notices = outbox.load(meta.id).unwrap().unwrap();
        let bytes = serde_json::to_vec_pretty(&notices).unwrap();
        write_atomic(&state_dir(&dir).join(NOTICES_DIR).join("r99.json"), &bytes).unwrap();
        let err = outbox.records().unwrap_err();
        assert!(err.to_string().contains("holds the notices of"), "{err}");
    }

    #[test]
    fn opening_the_outbox_removes_temp_files() {
        let (dir, _store, outbox) = fresh();
        let temp = state_dir(&dir).join(NOTICES_DIR).join("r9.json.tmp");
        fs::write(&temp, b"{").unwrap();
        drop(outbox);
        reopen(&dir, T0);
        assert!(!temp.exists());
    }

    #[test]
    fn an_ended_body_names_the_exit_code_or_the_reason() {
        let (_dir, mut store, _outbox) = fresh();
        let mut meta = run(&mut store, "ada", "k1");
        meta.state = State::Failed;
        meta.code = Some(2);
        meta.reason = Some("ignored when there is a code".into());
        assert_eq!(
            body(&meta, EventKind::Ended),
            format!("{} ended failed (exit 2)", meta.id)
        );
        meta.state = State::Lost;
        meta.code = None;
        meta.reason = Some("service restarted".into());
        assert_eq!(
            body(&meta, EventKind::Ended),
            format!("{} ended lost: service restarted", meta.id)
        );
    }

    #[test]
    fn a_send_cut_off_by_a_stop_is_uncertain_after_restart() {
        let (dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        // As a crash between the in-flight mark and the outcome would leave it.
        let mut notices = outbox.load(meta.id).unwrap().unwrap();
        notices.events[0].in_flight = true;
        outbox.save(&notices).unwrap();
        drop(outbox);
        let mut outbox = reopen(&dir, T0 + 5);
        let record = outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap();
        assert!(!record.in_flight && record.maybe_sent);
        assert!(matches!(record.delivery, Delivery::Uncertain { .. }));
        let mut blind = FixtureAdapter::new(false, []);
        assert!(
            outbox
                .pump(&mut blind, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        let mut idempotent = FixtureAdapter::new(true, []);
        outbox.pump(&mut idempotent, &backoff(), T0 + HOUR).unwrap();
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Delivered { .. }
        ));
        assert_eq!(idempotent.writes.len(), 1);
    }

    #[test]
    fn delivery_outlives_the_requester_and_the_runs_own_record() {
        let (dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let ended = store
            .set_state(meta.id, State::Cancelled, Change::default(), T0)
            .unwrap();
        outbox
            .enqueue(&config(), &ended, EventKind::Ended, T0)
            .unwrap();
        // The run's folder goes; nothing of the run, its slot or a client is needed to deliver.
        let later = T0 + 100 * HOUR;
        let swept = store.sweep(later, &Limits::default()).unwrap();
        assert_eq!(swept.runs, [meta.id]);
        drop(store);
        drop(outbox);
        let mut outbox = reopen(&dir, later);
        let mut adapter = FixtureAdapter::new(false, []);
        let sent = outbox.pump(&mut adapter, &backoff(), later).unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(adapter.writes.len(), 2);
    }

    #[test]
    fn prune_keeps_a_run_with_a_notice_still_owed() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        submitted(&mut outbox, &ada);
        submitted(&mut outbox, &bo);
        let mut adapter = FixtureAdapter::new(false, [Step::Accept, Step::LoseReply]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        // Ada's submitted notice is delivered; her ended notice is still owed.
        let ended = store
            .set_state(ada.id, State::Cancelled, Change::default(), T0)
            .unwrap();
        outbox
            .enqueue(&config(), &ended, EventKind::Ended, T0)
            .unwrap();
        assert!(outbox.prune(T0 + 10, 3600, &[]).unwrap().is_empty());
        assert!(outbox.prune(T0 + HOUR, 3600, &[]).unwrap().is_empty());
        let later = T0 + HOUR;
        outbox.pump(&mut adapter, &backoff(), later).unwrap();
        assert!(outbox.prune(later + 10, 3600, &[]).unwrap().is_empty());
        assert_eq!(outbox.prune(later + HOUR, 3600, &[]).unwrap(), [ada.id]);
        assert_eq!(outbox.records().unwrap().len(), 1);
        assert!(matches!(delivery(&outbox, &bo), Delivery::Uncertain { .. }));
    }

    #[test]
    fn prune_removes_a_run_whose_notice_failed() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let refuse = Step::Refuse {
            reason: "no such card".into(),
            retryable: false,
        };
        let mut adapter = FixtureAdapter::new(false, [refuse]);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert!(matches!(delivery(&outbox, &meta), Delivery::Failed { .. }));
        assert_eq!(outbox.prune(T0 + HOUR, 3600, &[]).unwrap(), [meta.id]);
        assert!(outbox.records().unwrap().is_empty());
    }

    #[test]
    fn prune_keeps_a_run_the_store_still_holds_so_it_is_not_sent_again() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut adapter = FixtureAdapter::new(false, []);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert!(
            outbox
                .prune(T0 + HOUR, 3600, &[meta.id])
                .unwrap()
                .is_empty()
        );
        // A resubmit answered from its key record, or a reconcile, enqueues it again.
        submitted(&mut outbox, &meta);
        let runs = store.runs().unwrap();
        let done = outbox.reconcile(&config(), &runs, T0 + HOUR).unwrap();
        assert!(done.added.is_empty(), "{done:?}");
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(adapter.writes.len(), 1);
        assert_eq!(outbox.prune(T0 + HOUR, 3600, &[]).unwrap(), [meta.id]);
    }

    #[test]
    fn reconcile_records_the_notices_a_crash_lost() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        // Ada's submitted notice and Bo's ended notice were lost between the store and the outbox.
        submitted(&mut outbox, &bo);
        store
            .set_state(bo.id, State::Cancelled, Change::default(), T0)
            .unwrap();
        let runs = store.runs().unwrap();
        let done = outbox.reconcile(&config(), &runs, T0).unwrap();
        assert_eq!(
            done,
            Reconciled {
                added: vec![
                    EventId::of(ada.id, EventKind::Submitted),
                    EventId::of(bo.id, EventKind::Ended),
                ],
                unassigned: Vec::new(),
            }
        );
        assert_eq!(outbox.records().unwrap().len(), 3);
        let again = outbox.reconcile(&config(), &runs, T0 + 1).unwrap();
        assert_eq!(again, Reconciled::default());
    }

    #[test]
    fn reconcile_skips_and_lists_a_holder_with_no_assignment() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let mut config = config();
        config.notices.remove("ada");
        let runs = store.runs().unwrap();
        let done = outbox.reconcile(&config, &runs, T0).unwrap();
        assert_eq!(done.unassigned, [ada.id]);
        assert!(done.added.is_empty());
        assert!(outbox.records().unwrap().is_empty());
    }

    #[test]
    fn a_second_open_fails_while_the_first_outbox_lives() {
        let (dir, _store, outbox) = fresh();
        let Err(err) = Outbox::open(&state_dir(&dir), T0) else {
            panic!("a second open succeeded");
        };
        assert!(
            err.to_string()
                .contains("another heavy queue service holds"),
            "{err:#}"
        );
        drop(outbox);
        reopen(&dir, T0);
    }
}
