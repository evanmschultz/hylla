//! The heavy queue's notice outbox: the notices each run owes its holder (submitted, ended), kept
//! durably, and their delivery through an [`Adapter`].
//!
//! Nothing here talks to the board; the adapter is the transport. A notice's session and card
//! never come from the request, and are fixed when the notice is first written. A run submitted
//! under a grant is noticed to its submitting session on the grant's card; an operator's run by
//! the operator's [`Assignment`] in the config; a lane's run on the
//! config's `lane_notice_card` to the owner recorded for the branch the lane's folder has at that
//! moment, or with none to each operator's session, one notice each
//! ([`Config::lane_assignments`]). Reading that owner is the one process started here: two `git`
//! reads in the folder ([`super::lane_owner`]). The outbox knows nothing of slots or
//! locks, so a notice that waits holds no build slot, and it needs no requester: a client that
//! disconnects loses nothing.
//!
//! Layout under the config's `state_dir`: `notices/<epoch>-r<N>.json`, one file per run and the
//! store epoch it was submitted under, outside the run folders, so a run the store sweeps keeps the
//! notices it still owes, and a run number used again after a counter reset gets a file of its own.
//! Writes go through the store's fsynced temp-and-rename. One service owns the outbox:
//! [`Outbox::open`] needs proof that a live store holds `serve.lock`, so it opens only through
//! [`super::owned::open`], with the store, and it holds an exclusive lock on `outbox.lock` for
//! the outbox's life. Every time is unix seconds the caller passes in, so tests need no clock.
//!
//! A notices file that cannot be read or parsed, or whose last write or removal failed, is set
//! apart: it is listed by [`Outbox::broken`] with its path, left on disk as it is, and every other
//! run's notices go on.
//!
//! An operator's act on a run ([`Outbox::enqueue_act`]) is noticed to that operator, in a file
//! of its own beside the run's for each of the operator's sessions that acted,
//! `notices/<epoch>-r<N>-acts-<operator>-<session tag>.json`, which only that session may look
//! at, claim or settle. The tag is a digest of the session's id, so any id makes a file name. Each act is a notice of its own, and its body
//! is the fixed-form text the service built for it.
//!
//! A notice handed to the submitting session's client is claimed: it is never handed out again,
//! and only that client's report settles it, as delivered with a confirmed entry id or as
//! uncertain. A claim whose client never reports, cut off by a restart or left past
//! [`CLAIM_TIMEOUT_SECS`], becomes uncertain, since the write may have landed; nothing claims or
//! sends it again blindly.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::config::{Assignment, Config};
use super::identity::{GrantRef, grants_match};
use super::lane_owner;
use super::request::{ECHO_MAX, cut_to};
use super::store::{
    Held, Meta, RunId, State, TEXTS, private_dir, read_json, remove_temps, sync_dir, write_atomic,
};

/// The notices folder under the state folder; the store reads its file names at open.
pub(super) const NOTICES_DIR: &str = "notices";
const OUTBOX_LOCK_FILE: &str = "outbox.lock";
/// How long a claimed notice waits for its client's report before it shows as uncertain. A
/// client writes one board entry and reports at once, so a claim this old was cut off.
pub const CLAIM_TIMEOUT_SECS: u64 = 600;
const CLAIM_CUT_OFF: &str =
    "it was handed to the client, which never reported; the write may have landed";
const CLAIM_TIMED_OUT: &str =
    "it was handed to the client, which did not report in time; the write may have landed";
const SEND_CUT_OFF: &str = "a send was cut off and may have landed";
/// Why a claimed notice is uncertain when the reply that handed it out failed to send; the
/// service's `notices-unsent` audit line keeps the send's error.
pub const REPLY_UNSENT: &str =
    "the reply that handed it to the client failed to send; the write may have landed";
/// The delivery reasons the outbox itself writes, which any requester may read.
const FIXED_REASONS: [&str; 4] = [CLAIM_CUT_OFF, CLAIM_TIMED_OUT, SEND_CUT_OFF, REPLY_UNSENT];
/// Why a notice of a run whose holder is no lane and no operator is failed: no session can look
/// at, claim or receive it.
pub const NO_OWNER: &str = "its run's holder is no lane and no operator, so no one can receive it";
/// The file in the notices folder whose presence says [`Outbox::settle_no_owner`] already ran.
const NO_OWNER_SETTLED: &str = "no-owner-settled";
/// What a requester is shown of a delivery reason the outbox did not write itself and the
/// requester's own client did not report: an adapter's or an older service's text may name paths.
const REASON_WITHHELD: &str = "the operator's audit log has the detail";

/// A report [`Outbox::report`] refuses for what the client sent. Its text names only the event
/// or item the client itself sent, so the requester may hear it; any other error of a report is
/// the store's own and names the service's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRefused(pub String);

impl fmt::Display for ReportRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReportRefused {}

/// Which notice of a run this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    Submitted,
    Ended,
    /// An operator's act on the run, noticed to that operator.
    OperatorAct,
    /// The run still runs past the config's `run_warn_secs`, or an operator job past its
    /// `operator_warn_secs`.
    Overdue,
    /// Past the config's `leftover_warn_secs` after the run's main program ended, processes of
    /// the run still keep its slot.
    Leftover,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Submitted => "submitted",
            EventKind::Ended => "ended",
            EventKind::OperatorAct => "operator-act",
            EventKind::Overdue => "overdue",
            EventKind::Leftover => "leftover",
        }
    }
}

/// A notice's id. It comes from the store epoch the run was submitted under, the run and the kind
/// alone, so the same notice has the same id across retries and restarts, and an idempotent
/// adapter can drop a repeat by it. The epoch changes whenever run numbers may start over, so a
/// number used again never repeats an id, even after the older run's notices were pruned.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EventId(pub String);

impl EventId {
    pub fn of(epoch: &str, run: RunId, kind: EventKind) -> Self {
        Self(format!("heavy-queue/{epoch}/{run}/{}", kind.as_str()))
    }

    /// The id of the copy of the `kind` notice of `run` addressed to `session`, when that notice
    /// goes to several sessions: the first keeps [`EventId::of`], each other one gets this.
    pub fn to(epoch: &str, run: RunId, kind: EventKind, session: &str) -> Self {
        Self(format!("{}/to/{session}", Self::of(epoch, run, kind).0))
    }

    /// Whether this is the `kind` notice of `run` under `epoch`, or a copy of it
    /// ([`EventId::to`]).
    pub fn is_of(&self, epoch: &str, run: RunId, kind: EventKind) -> bool {
        let base = Self::of(epoch, run, kind).0;
        self.0 == base
            || self
                .0
                .strip_prefix(base.as_str())
                .is_some_and(|rest| rest.starts_with("/to/"))
    }

    /// The id of act number `n` on run `run` by session `session` of operator `operator`,
    /// counted from 1 in that session's acts file of the run.
    pub fn act(epoch: &str, run: RunId, operator: &str, session: &str, n: usize) -> Self {
        let kind = EventKind::OperatorAct.as_str();
        let tag = session_tag(session);
        Self(format!(
            "heavy-queue/{epoch}/{run}/{kind}/{operator}/{tag}/{n}"
        ))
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
    /// The run's submitting session when it was submitted under a grant; an operator's session
    /// for an operator's run; for a lane's run, its recorded owner or one operator's session.
    pub session: String,
    /// The grant's card when the run was submitted under one; otherwise from the config.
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
    /// Handed at `at` to the submitting session's client, which writes it to the board and
    /// reports what became of it. It is never handed out or sent again.
    Claimed {
        at: u64,
    },
    Delivered {
        item_id: String,
    },
    /// A send may have landed. Tried again only through an adapter that is idempotent by event
    /// id, and never once a client was handed it; otherwise it stays, and shows as uncertain.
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
    /// Handed to the submitting session's client. Only that client's report settles it from then
    /// on: the outbox never sends it, since the client may have written it to the board.
    #[serde(default)]
    pub claimed: bool,
    /// The delivery reason and `last_reason` are what the submitting session's own client
    /// reported, so its requester may read them back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reported: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

/// `notices/<epoch>-r<N>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunNotices {
    /// The store epoch the run was submitted under.
    epoch: String,
    run: RunId,
    holder: String,
    /// The session that submitted the run; only it may look at, claim or settle these notices.
    requester: String,
    /// The grant the run was submitted under; only a principal whose grant has the same authority
    /// may look at, claim or settle these notices. A file made before grants were kept has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grant: Option<GrantRef>,
    /// The run's `submitted_at`, so a store whose run counter was reset cannot match these
    /// notices to a newer run of the same number.
    submitted_at: u64,
    events: Vec<Record>,
    /// [`TEXTS`] for a file this service made; 0 for one an older service made. Only a file that
    /// carries it shows a requester a reason its own client reported.
    #[serde(default)]
    texts: u32,
    /// In an acts file, the operator whose acts on the run it holds, who is its `holder` too;
    /// `None` in a run's own file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acts_by: Option<String>,
}

/// One operator act to notice: the run acted on, the operator and the session that asked, and the
/// fixed-form text the service built for the act.
pub struct ActNotice<'a> {
    pub run: RunId,
    /// The acted run's `submitted_at`, so a reset run counter cannot match the file to a newer run.
    pub run_submitted_at: u64,
    pub operator: &'a str,
    pub session: &'a str,
    pub grant: Option<&'a GrantRef>,
    pub body: String,
}

impl RunNotices {
    fn belongs_to(&self, holder: &str, session: &str, grant: Option<&GrantRef>) -> bool {
        self.holder == holder
            && self.requester == session
            && grants_match(self.grant.as_ref(), grant)
    }
}

/// What [`Outbox::reconcile`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reconciled {
    /// The notices it recorded, which the outbox lacked.
    pub added: Vec<EventId>,
    /// Runs recorded with no submitting session or no store epoch, from before either was kept:
    /// no session could claim a notice of theirs, so they get none.
    pub unbound: Vec<RunId>,
    /// Runs whose notices could not be recorded, with why; the other runs went on.
    pub failed: Vec<(RunId, String)>,
}

/// A notices file the outbox cannot read or parse, or whose last write or removal failed. It
/// stays on disk untouched, with whatever it still owes, until someone repairs or removes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Broken {
    pub path: PathBuf,
    pub error: String,
}

/// The notices files as one listing found them.
struct Scan {
    good: Vec<RunNotices>,
    broken: Vec<Broken>,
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
    /// The store's current epoch, which the notices of every new run carry.
    epoch: String,
    /// Each notices file whose last write or removal failed, with why. A later success clears it;
    /// a restart forgets it and reads the file afresh.
    failing: BTreeMap<PathBuf, String>,
    /// The exclusive lock on `outbox.lock`, given back when the outbox drops; the kernel frees
    /// it when the process dies.
    _lock: OutboxLock,
}

impl Outbox {
    /// Opens the outbox beside the store `store` proves held, and takes its lock. A send a stopped
    /// service left in flight becomes uncertain; pending and uncertain notices stay as they were.
    pub(super) fn open(store: Held<'_>, now: u64) -> Result<Self> {
        let state_dir = store.root();
        private_dir(state_dir)?;
        let lock = take_lock(state_dir)?;
        let dir = state_dir.join(NOTICES_DIR);
        private_dir(&dir)?;
        remove_temps(&dir)?;
        let mut outbox = Self {
            dir,
            epoch: store.epoch().to_string(),
            failing: BTreeMap::new(),
            _lock: lock,
        };
        outbox.recover(now)?;
        Ok(outbox)
    }

    /// The store's current epoch, which the notices of every new run carry.
    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    /// The lock's descriptor, so a test can hold an incidental duplicate of it.
    #[cfg(test)]
    fn lock_file(&self) -> &File {
        &self._lock.0
    }

    fn path(&self, epoch: &str, run: RunId) -> PathBuf {
        self.dir.join(format!("{epoch}-{run}.json"))
    }

    /// The path of an acts file: the acts on run `run` by session `session` of `operator`.
    fn acts_path(&self, epoch: &str, run: RunId, operator: &str, session: &str) -> PathBuf {
        let tag = session_tag(session);
        self.dir
            .join(format!("{epoch}-{run}-acts-{operator}-{tag}.json"))
    }

    /// Where `notices` lives: its run's own file, or its operator's acts file.
    fn path_of(&self, notices: &RunNotices) -> PathBuf {
        match &notices.acts_by {
            Some(operator) => {
                self.acts_path(&notices.epoch, notices.run, operator, &notices.requester)
            }
            None => self.path(&notices.epoch, notices.run),
        }
    }

    fn load(&self, epoch: &str, run: RunId) -> Result<Option<RunNotices>> {
        read_json(&self.path(epoch, run))
    }

    /// Writes `notices`, and keeps the file listed as failing until a write of it succeeds.
    fn save(&mut self, notices: &RunNotices) -> Result<()> {
        let path = self.path_of(notices);
        let saved = serde_json::to_vec_pretty(notices)
            .context("cannot encode notices")
            .and_then(|bytes| write_atomic(&path, &bytes));
        self.note(path, &saved);
        saved
    }

    /// Records whether the last write or removal of `path` failed.
    fn note(&mut self, path: PathBuf, done: &Result<()>) {
        match done {
            Ok(()) => {
                self.failing.remove(&path);
            }
            Err(e) => {
                self.failing.insert(path, format!("{e:#}"));
            }
        }
    }

    /// Every readable run's notices, oldest run first, and every notices file set apart. Fails only
    /// when the folder itself cannot be listed.
    fn scan(&self) -> Result<Scan> {
        let mut scan = Scan {
            good: Vec::new(),
            broken: Vec::new(),
        };
        for entry in fs::read_dir(&self.dir)
            .with_context(|| format!("cannot list {}", self.dir.display()))?
        {
            let entry = entry.with_context(|| format!("cannot list {}", self.dir.display()))?;
            let path = entry.path();
            // Any JSON file here is a notices file; one under an unexpected name is set apart.
            let is_notices = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.ends_with(".json"));
            if !is_notices {
                continue;
            }
            let broken = |error: String| Broken {
                path: path.clone(),
                error,
            };
            match entry.file_type() {
                Ok(kind) if kind.is_file() => {}
                Ok(_) => continue,
                Err(e) => {
                    scan.broken
                        .push(broken(format!("cannot read its type: {e}")));
                    continue;
                }
            }
            match read_json::<RunNotices>(&path) {
                Ok(Some(notices)) if path != self.path_of(&notices) => {
                    scan.broken.push(broken(format!(
                        "it holds the notices of {} of epoch {}",
                        notices.run, notices.epoch
                    )));
                }
                Ok(Some(notices)) => scan.good.push(notices),
                // Gone since the listing: a prune removed it.
                Ok(None) => {}
                Err(e) => scan.broken.push(broken(format!("{e:#}"))),
            }
        }
        scan.good.sort_by_key(|n| n.run);
        scan.broken.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(scan)
    }

    /// Every readable run's notices, oldest run first; a broken file is passed over.
    fn all(&self) -> Result<Vec<RunNotices>> {
        Ok(self.scan()?.good)
    }

    /// The notices files set apart because they cannot be read or parsed, or because their last
    /// write or removal failed, each with its path and why. Nothing here changes or removes them.
    pub fn broken(&self) -> Result<Vec<Broken>> {
        let mut broken = self.scan()?.broken;
        for (path, error) in &self.failing {
            if !broken.iter().any(|b| &b.path == path) {
                broken.push(Broken {
                    path: path.clone(),
                    error: format!("its last write or removal failed: {error}"),
                });
            }
        }
        broken.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(broken)
    }

    /// A file whose write fails is listed as failing, and the other files go on. A claim a
    /// stopped service left unreported becomes uncertain: its client may have written it.
    fn recover(&mut self, now: u64) -> Result<()> {
        for mut notices in self.all()? {
            let claims = settle_claims(&mut notices, CLAIM_CUT_OFF, now, |_| true);
            if settle_cut_off(&mut notices, now) | claims {
                let _ = self.save(&notices);
            }
        }
        Ok(())
    }

    /// Fails every pending or claimed notice of a run whose holder `known` does not know, with
    /// [`NO_OWNER`], once per state folder: such a notice was made for a holder that no lane and
    /// no operator now is, so nothing could ever take it. The service calls it right after it opens
    /// the outbox, where [`Self::recover`] has already made every claim uncertain, since its client
    /// may have written it; an uncertain, delivered or failed notice stays as it is. `None` when an
    /// earlier open already ran it; otherwise each notice it failed, with its run's holder. The mark
    /// is written only once every changed file is saved, so an open that fails partway runs it again.
    pub fn settle_no_owner(
        &mut self,
        known: impl Fn(&str) -> bool,
        now: u64,
    ) -> Result<Option<Vec<(RunId, EventId, String)>>> {
        let mark = self.dir.join(NO_OWNER_SETTLED);
        match fs::symlink_metadata(&mark) {
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", mark.display())),
        }
        let mut failed = Vec::new();
        for mut notices in self.all()? {
            if known(&notices.holder) {
                continue;
            }
            let mut changed = false;
            for record in &mut notices.events {
                if matches!(
                    record.delivery,
                    Delivery::Pending { .. } | Delivery::Claimed { .. }
                ) {
                    record.delivery = Delivery::Failed {
                        reason: NO_OWNER.to_string(),
                    };
                    record.updated_at = now;
                    failed.push((notices.run, record.event.id.clone(), notices.holder.clone()));
                    changed = true;
                }
            }
            if changed {
                self.save(&notices)?;
            }
        }
        write_atomic(&mark, b"")?;
        Ok(Some(failed))
    }

    /// Records the `kind` notice of `meta`'s run, addressed to its submitting session on its
    /// grant's card; with no grant, by an operator's assignment in `config`, or for a lane by
    /// [`Config::lane_assignments`] with the owner its folder's branch has now, one notice for
    /// each session. A second call for the same run and kind changes nothing and returns the same
    /// id, that of the first notice.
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
    /// with no submitting session or no epoch is skipped and listed. A run whose notices cannot be
    /// recorded, such as one whose notices file is broken, is listed with why, its file left as it
    /// is, and the other runs go on.
    pub fn reconcile(&mut self, config: &Config, runs: &[Meta], now: u64) -> Result<Reconciled> {
        let mut done = Reconciled::default();
        for meta in runs {
            if meta.session.is_none() || meta.epoch.is_none() {
                done.unbound.push(meta.id);
                continue;
            }
            let mut kinds = vec![EventKind::Submitted];
            if meta.state.is_finished() {
                kinds.push(EventKind::Ended);
            }
            for kind in kinds {
                match self.add(config, meta, kind, now) {
                    Ok((id, true)) => done.added.push(id),
                    Ok((_, false)) => {}
                    Err(e) => {
                        done.failed.push((meta.id, format!("{e:#}")));
                        break;
                    }
                }
            }
        }
        Ok(done)
    }

    /// Records the warning `kind` ([`EventKind::Overdue`] or [`EventKind::Leftover`]) of
    /// `meta`'s run, with `body`, the service's own text of what the run's lane may see of it:
    /// to the lane's addresses as [`Self::enqueue`] has them, and to every operator's session
    /// besides, one notice for each session. Whether the notice is new: a run's warning of each
    /// kind is written once, across restarts too.
    pub fn enqueue_warning(
        &mut self,
        config: &Config,
        meta: &Meta,
        kind: EventKind,
        body: &str,
        now: u64,
    ) -> Result<(EventId, bool)> {
        if !matches!(kind, EventKind::Overdue | EventKind::Leftover) {
            bail!("{} is no warning", kind.as_str());
        }
        let mut to = self.addresses(config, meta);
        for assignment in config.operators.values() {
            if !to.iter().any(|seen| seen.session == assignment.session) {
                to.push(assignment.clone());
            }
        }
        self.add_to(meta, kind, to, Some(body), now)
    }

    /// Where `meta`'s run's notices go: its submitting session on its grant's card; with no
    /// grant, an operator's assignment for an operator's run, or for a lane
    /// [`Config::lane_assignments`] with the owner its folder's branch has now.
    fn addresses(&self, config: &Config, meta: &Meta) -> Vec<Assignment> {
        match (&meta.grant, &meta.session) {
            (Some(grant), Some(session)) => vec![Assignment {
                session: session.clone(),
                card: grant.card.clone(),
            }],
            _ if config.operators.contains_key(&meta.holder) => {
                vec![config.assignment(&meta.holder)]
            }
            _ => config.lane_assignments(&meta.holder, lane_owner::owner(&meta.checkout)),
        }
    }

    /// [`Self::enqueue`], also saying whether the notice is new.
    fn add(
        &mut self,
        config: &Config,
        meta: &Meta,
        kind: EventKind,
        now: u64,
    ) -> Result<(EventId, bool)> {
        let to = self.addresses(config, meta);
        self.add_to(meta, kind, to, None, now)
    }

    /// Records the `kind` notice of `meta`'s run to each of `to`, with `body` when the service
    /// built one, or else the stored body of its kind; whether it is new.
    fn add_to(
        &mut self,
        meta: &Meta,
        kind: EventKind,
        to: Vec<Assignment>,
        body: Option<&str>,
        now: u64,
    ) -> Result<(EventId, bool)> {
        let (Some(epoch), Some(session)) = (&meta.epoch, &meta.session) else {
            bail!(
                "run {} was recorded with no submitting session or no store epoch, so no \
                 session could claim its notices",
                meta.id
            );
        };
        let mut notices = self.load(epoch, meta.id)?.unwrap_or_else(|| RunNotices {
            epoch: epoch.clone(),
            run: meta.id,
            holder: meta.holder.clone(),
            requester: session.clone(),
            grant: meta.grant.clone(),
            submitted_at: meta.submitted_at,
            events: Vec::new(),
            texts: TEXTS,
            acts_by: None,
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
        if &notices.requester != session {
            bail!("the notices of {} belong to another session", meta.id);
        }
        if !grants_match(notices.grant.as_ref(), meta.grant.as_ref()) {
            bail!("the notices of {} belong to another grant", meta.id);
        }
        // By kind: a run's notice of each kind is written once, to every session it goes to,
        // whatever form its stored ids take.
        if let Some(held) = notices.events.iter().find(|r| r.event.kind == kind) {
            return Ok((held.event.id.clone(), false));
        }
        let id = EventId::of(epoch, meta.id, kind);
        if kind == EventKind::Ended && !meta.state.is_finished() {
            bail!("run {} has not ended; it is {}", meta.id, meta.state);
        }
        for (i, Assignment { session: to, card }) in to.into_iter().enumerate() {
            let copy = match i {
                0 => id.clone(),
                _ => EventId::to(epoch, meta.id, kind, &to),
            };
            notices.events.push(Record {
                event: Event {
                    id: copy,
                    run: meta.id,
                    kind,
                    holder: meta.holder.clone(),
                    session: to,
                    card,
                    body: body.map_or_else(|| stored_body(meta, kind), str::to_string),
                },
                delivery: Delivery::Pending {
                    attempts: 0,
                    next_at: now,
                },
                sends: 0,
                in_flight: false,
                maybe_sent: false,
                last_reason: None,
                claimed: false,
                reported: false,
                created_at: now,
                updated_at: now,
            });
        }
        self.save(&notices)?;
        Ok((id, true))
    }

    /// Records the notice of one operator act, addressed to the operator's session on its grant's
    /// card when it asked under a grant, or by the operator's assignment in `config`. Every call
    /// records a new notice. Its file is the asking session's acts file of the run, so another
    /// session of the same operator acting on the run gets a file of its own, and only the asking
    /// session, under a grant of the same authority, may look at, claim or settle it.
    pub fn enqueue_act(
        &mut self,
        config: &Config,
        act: &ActNotice<'_>,
        now: u64,
    ) -> Result<EventId> {
        let epoch = self.epoch.clone();
        let path = self.acts_path(&epoch, act.run, act.operator, act.session);
        let mut notices = read_json::<RunNotices>(&path)?.unwrap_or_else(|| RunNotices {
            epoch: epoch.clone(),
            run: act.run,
            holder: act.operator.to_string(),
            requester: act.session.to_string(),
            grant: act.grant.cloned(),
            submitted_at: act.run_submitted_at,
            events: Vec::new(),
            texts: TEXTS,
            acts_by: Some(act.operator.to_string()),
        });
        if !notices.belongs_to(act.operator, act.session, act.grant)
            || notices.acts_by.as_deref() != Some(act.operator)
        {
            bail!(
                "the acts file of {} for {:?} belongs to another session or grant",
                act.run,
                act.operator
            );
        }
        if notices.submitted_at != act.run_submitted_at {
            bail!(
                "the acts file of {} belongs to a run submitted at {}, not at {}; the run counter \
                 was reset",
                act.run,
                notices.submitted_at,
                act.run_submitted_at
            );
        }
        let (to, card) = match act.grant {
            Some(grant) => (act.session.to_string(), grant.card.clone()),
            None => {
                let assignment = config.operators.get(act.operator).ok_or_else(|| {
                    anyhow!(
                        "operator {:?} has no notice assignment in the config",
                        act.operator
                    )
                })?;
                (assignment.session.clone(), assignment.card.clone())
            }
        };
        let n = notices.events.len() + 1;
        let id = EventId::act(&epoch, act.run, act.operator, act.session, n);
        notices.events.push(Record {
            event: Event {
                id: id.clone(),
                run: act.run,
                kind: EventKind::OperatorAct,
                holder: act.operator.to_string(),
                session: to,
                card,
                body: act.body.clone(),
            },
            delivery: Delivery::Pending {
                attempts: 0,
                next_at: now,
            },
            sends: 0,
            in_flight: false,
            maybe_sent: false,
            last_reason: None,
            claimed: false,
            reported: false,
            created_at: now,
            updated_at: now,
        });
        self.save(&notices)?;
        Ok(id)
    }

    /// Every notice in a readable notices file, oldest run first, so a status view shows each one's
    /// state.
    pub fn records(&self) -> Result<Vec<Record>> {
        Ok(self.all()?.into_iter().flat_map(|n| n.events).collect())
    }

    /// The `kind` notice of run `run` of the store's current epoch.
    pub fn record(&self, run: RunId, kind: EventKind) -> Result<Option<Record>> {
        Ok(self
            .load(&self.epoch, run)?
            .and_then(|n| n.events.into_iter().find(|r| r.event.kind == kind)))
    }

    /// The notices still owed (pending, claimed or uncertain) of the holder's runs that `session`
    /// submitted under `grant` (see [`grants_match`]), oldest run first, as [`shown`] makes them.
    /// A look writes nothing; a claim past [`CLAIM_TIMEOUT_SECS`] shows as the uncertain notice it
    /// is.
    pub fn owed(
        &self,
        holder: &str,
        session: &str,
        grant: Option<&GrantRef>,
        now: u64,
    ) -> Result<Vec<Record>> {
        let mut out = Vec::new();
        for mut notices in self.all()? {
            if !notices.belongs_to(holder, session, grant) {
                continue;
            }
            settle_claims(&mut notices, CLAIM_TIMED_OUT, now, timed_out(now));
            let owed = notices.events.iter().filter(|record| {
                matches!(
                    record.delivery,
                    Delivery::Pending { .. }
                        | Delivery::Claimed { .. }
                        | Delivery::Uncertain { .. }
                )
            });
            out.extend(owed.map(|record| shown(record.clone(), &notices)));
        }
        Ok(out)
    }

    /// Hands the pending notices of the holder's runs that `session` submitted under `grant`,
    /// oldest run first, to that session's client, which writes them to the board. Each is
    /// claimed, durably, before it is handed out: the records returned show the claim, as
    /// [`shown`] makes them. A claimed or uncertain notice is never handed out again, since its
    /// write may have landed; only the client's report settles it. A file whose claim cannot be
    /// written hands out nothing and is listed as failing.
    pub fn hand_out(
        &mut self,
        holder: &str,
        session: &str,
        grant: Option<&GrantRef>,
        now: u64,
    ) -> Result<Vec<Record>> {
        let mut out = Vec::new();
        for mut notices in self.all()? {
            if !notices.belongs_to(holder, session, grant) {
                continue;
            }
            let claims = settle_claims(&mut notices, CLAIM_TIMED_OUT, now, timed_out(now));
            let mut changed = settle_cut_off(&mut notices, now) | claims;
            let mut handed = Vec::new();
            for record in &mut notices.events {
                if let Delivery::Pending { .. } = record.delivery {
                    record.delivery = Delivery::Claimed { at: now };
                    record.claimed = true;
                    record.maybe_sent = true;
                    record.sends = record.sends.saturating_add(1);
                    record.updated_at = now;
                    handed.push(record.clone());
                    changed = true;
                }
            }
            if changed && self.save(&notices).is_err() {
                continue;
            }
            out.extend(handed.into_iter().map(|record| shown(record, &notices)));
        }
        Ok(out)
    }

    /// Records what the client of the session that submitted the run says became of one of its
    /// notices. Only a notice handed to that client is settled this way: a pending or failed
    /// notice it was never handed gets the same refusal as one that does not exist. A delivery
    /// needs the board entry's id: one with an empty id is refused, so a claimed notice becomes
    /// delivered only on a confirmed write. Refused too for a delivered notice reported with
    /// another item, and for a delivered notice reported uncertain. Another holder's or another
    /// session's notice, or one of a run submitted under another grant, gets the same refusal as
    /// one that does not exist, so a refusal tells no one what others hold. Returns the notice's
    /// delivery.
    pub fn report(
        &mut self,
        event: &EventId,
        holder: &str,
        session: &str,
        grant: Option<&GrantRef>,
        report: ClientReport,
        now: u64,
    ) -> Result<Delivery> {
        // The requester names the event, so a refusal quotes only its start.
        let shown = cut_to(&event.to_string(), ECHO_MAX);
        if let ClientReport::Delivered { item_id } = &report
            && item_id.trim().is_empty()
        {
            return Err(refused(format!(
                "a delivery of notice {shown} needs the board entry's id"
            )));
        }
        for mut notices in self.all()? {
            if !notices.belongs_to(holder, session, grant) {
                continue;
            }
            let Some(i) = notices.events.iter().position(|r| &r.event.id == event) else {
                continue;
            };
            let record = &mut notices.events[i];
            if !record.claimed && !matches!(record.delivery, Delivery::Claimed { .. }) {
                return Err(refused(format!(
                    "there is no notice {shown} for this session"
                )));
            }
            let next = match (&record.delivery, report) {
                (Delivery::Delivered { item_id }, ClientReport::Delivered { item_id: new }) => {
                    if *item_id != new {
                        return Err(refused(format!(
                            "notice {event} is already delivered as item {item_id}, not {new}"
                        )));
                    }
                    return Ok(record.delivery.clone());
                }
                (Delivery::Delivered { item_id }, ClientReport::Uncertain { .. }) => {
                    return Err(refused(format!(
                        "notice {event} is already delivered as item {item_id}"
                    )));
                }
                (_, ClientReport::Delivered { item_id }) => {
                    record.last_reason = None;
                    Delivery::Delivered { item_id }
                }
                (_, ClientReport::Uncertain { reason }) => {
                    record.maybe_sent = true;
                    record.reported = true;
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
        Err(refused(format!(
            "there is no notice {shown} for this session"
        )))
    }

    /// Makes uncertain each notice in `handed` (an event and the time of the claim that handed it
    /// out) that is still under that very claim, once the reply carrying it failed to send. Part
    /// of the reply may have reached the client, so it may write the notice: it becomes uncertain,
    /// never pending, and nothing sends it again. A notice the client has settled since, or any
    /// other notice, is left as it is. A file that cannot be written is listed as failing and the
    /// other files go on; the first such error is returned once all were tried. Returns the
    /// notices it made uncertain.
    pub fn claim_unsent(
        &mut self,
        holder: &str,
        session: &str,
        grant: Option<&GrantRef>,
        handed: &[(EventId, u64)],
        reason: &str,
        now: u64,
    ) -> Result<Vec<EventId>> {
        let mut settled = Vec::new();
        let mut failed = None;
        for mut notices in self.all()? {
            if !notices.belongs_to(holder, session, grant) {
                continue;
            }
            let mut changed = Vec::new();
            for record in &mut notices.events {
                let Delivery::Claimed { at } = record.delivery else {
                    continue;
                };
                let ours = handed
                    .iter()
                    .any(|(id, claimed_at)| *id == record.event.id && *claimed_at == at);
                if !ours {
                    continue;
                }
                record.claimed = true;
                record.maybe_sent = true;
                record.reported = false;
                record.last_reason = Some(reason.to_string());
                record.delivery = Delivery::Uncertain {
                    reason: reason.to_string(),
                };
                record.updated_at = now;
                changed.push(record.event.id.clone());
            }
            if changed.is_empty() {
                continue;
            }
            match self.save(&notices) {
                Ok(()) => settled.extend(changed),
                Err(e) => {
                    failed.get_or_insert(e);
                }
            }
        }
        match failed {
            Some(e) => Err(e.context("cannot record a claim whose reply failed to send")),
            None => Ok(settled),
        }
    }

    /// Sends each due notice once (see [`is_due`]). Each send is marked in flight, durably, before
    /// it starts; a mark still set here, left by a send whose save failed or whose adapter
    /// panicked, makes the notice uncertain first. A file that cannot be written is listed as
    /// failing and sends nothing more this pass; the other files go on. Returns each notice sent
    /// with its new delivery.
    pub fn pump(
        &mut self,
        adapter: &mut dyn Adapter,
        backoff: &Backoff,
        now: u64,
    ) -> Result<Vec<(EventId, Delivery)>> {
        let idempotent = adapter.idempotent_by_event_id();
        let mut sent = Vec::new();
        'files: for mut notices in self.all()? {
            let claims = settle_claims(&mut notices, CLAIM_TIMED_OUT, now, timed_out(now));
            if (settle_cut_off(&mut notices, now) | claims) && self.save(&notices).is_err() {
                continue;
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
                if self.save(&notices).is_err() {
                    continue 'files;
                }
                let outcome = adapter.deliver(&sendable(&notices, i));
                let record = &mut notices.events[i];
                record.in_flight = false;
                record.sends = record.sends.saturating_add(1);
                settle(record, outcome, idempotent, backoff, now);
                sent.push((record.event.id.clone(), record.delivery.clone()));
                // Unsaved, the in-flight mark on disk makes the notice uncertain at the next look.
                if self.save(&notices).is_err() {
                    continue 'files;
                }
            }
        }
        Ok(sent)
    }

    /// Removes the notices of each run whose every notice is delivered or failed and unchanged for
    /// `keep_secs`. A run with a pending or uncertain notice is always kept, and so is every run in
    /// `held`, the runs the store still holds: their settled notices are the proof that stops a
    /// later enqueue or reconcile from sending them again. A file that cannot be removed is listed
    /// as failing, and the other files go on.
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
            let path = self.path_of(&notices);
            let gone = match fs::remove_file(&path) {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    Err(anyhow!(e).context(format!("cannot remove {}", path.display())))
                }
                _ => Ok(()),
            };
            let ok = gone.is_ok();
            self.note(path, &gone);
            if ok {
                removed.push(notices.run);
            }
        }
        if !removed.is_empty() {
            sync_dir(&self.dir)?;
        }
        Ok(removed)
    }
}

/// Makes each claimed notice `stale` picks uncertain with `reason`, since its client may have
/// written it. Returns whether any changed.
fn settle_claims(
    notices: &mut RunNotices,
    reason: &str,
    now: u64,
    stale: impl Fn(u64) -> bool,
) -> bool {
    let mut changed = false;
    for record in &mut notices.events {
        if let Delivery::Claimed { at } = record.delivery
            && stale(at)
        {
            record.claimed = true;
            record.maybe_sent = true;
            record.reported = false;
            record.last_reason = Some(reason.to_string());
            record.delivery = Delivery::Uncertain {
                reason: reason.to_string(),
            };
            record.updated_at = now;
            changed = true;
        }
    }
    changed
}

/// Whether a claim made at a given time has waited past [`CLAIM_TIMEOUT_SECS`] by `now`.
fn timed_out(now: u64) -> impl Fn(u64) -> bool {
    move |at| now.saturating_sub(at) >= CLAIM_TIMEOUT_SECS
}

/// Makes each notice left in flight uncertain, since its send may have landed. Returns whether any
/// changed.
fn settle_cut_off(notices: &mut RunNotices, now: u64) -> bool {
    let mut changed = false;
    for record in notices.events.iter_mut().filter(|r| r.in_flight) {
        record.in_flight = false;
        record.maybe_sent = true;
        record.delivery = Delivery::Uncertain {
            reason: SEND_CUT_OFF.into(),
        };
        record.updated_at = now;
        changed = true;
    }
    changed
}

/// Whether `record` is sent now. A notice an earlier send may have written goes again only
/// through an adapter where a repeat makes no second write, and an uncertain one keeps the send
/// limit and the backoff. A notice handed to a client is never sent: that client wrote it outside
/// the adapter's own repeat check, so a send could write it twice.
fn is_due(record: &Record, idempotent: bool, backoff: &Backoff, now: u64) -> bool {
    if record.claimed {
        return false;
    }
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
        Delivery::Claimed { .. } | Delivery::Delivered { .. } | Delivery::Failed { .. } => false,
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
    record.reported = false;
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

fn refused(text: String) -> anyhow::Error {
    ReportRefused(text).into()
}

/// A run's end as a notice may tell it: its state, its exit code and a reason its requester may
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndShown<'a> {
    pub state: State,
    pub code: Option<i32>,
    pub reason: Option<&'a str>,
}

/// A notice's body, built from the run's number, the holder and, for an ended notice, the run's
/// end as `end` gives it. No stored text reaches it.
pub fn body_of(run: RunId, kind: EventKind, holder: &str, end: Option<EndShown<'_>>) -> String {
    match (kind, end) {
        (EventKind::Submitted, _) => format!("{run} submitted by {holder}"),
        (EventKind::OperatorAct, _) => format!("{run}: an act of operator {holder}"),
        (EventKind::Overdue, _) => format!("{run} of {holder} still runs past its warning time"),
        (EventKind::Leftover, _) => format!(
            "{run} of {holder}: processes of the run still keep its slot after its main program \
             ended"
        ),
        (EventKind::Ended, None) => format!("{run} ended"),
        (
            EventKind::Ended,
            Some(EndShown {
                state,
                code,
                reason,
            }),
        ) => match (code, reason) {
            (Some(code), _) => format!("{run} ended {state} (exit {code})"),
            (None, Some(reason)) => format!("{run} ended {state}: {reason}"),
            (None, None) => format!("{run} ended {state}"),
        },
    }
}

/// The body a new notice is stored with. It leaves out the run's reason, which only the service
/// can tell is fit for a requester; a requester's view builds its body afresh ([`shown`]).
fn stored_body(meta: &Meta, kind: EventKind) -> String {
    let end = EndShown {
        state: meta.state,
        code: meta.code,
        reason: None,
    };
    body_of(meta.id, kind, &meta.holder, Some(end))
}

/// `record` as its requester is shown it. Its body is built from the run's number and the file's
/// holder, never read from the file: an older service stored argv and paths there. For the same
/// reason a notice of a run with no grant in a file that does not carry [`TEXTS`] is shown with
/// an empty session and card. The service adds the run's end to an ended notice's body, and gives
/// such an empty address, and every notice of an operator's run, the holder's assignment in its
/// config. A delivery reason is shown as stored only when it is
/// one of the outbox's own fixed texts, or what the requester's own client reported in a file
/// that carries [`TEXTS`]; any other, such as an adapter's error, is replaced with a fixed text.
/// The event id, the delivery's kind and every count stay as stored.
fn shown(mut record: Record, notices: &RunNotices) -> Record {
    let event = &mut record.event;
    event.body = body_for(notices, event);
    if notices.texts < TEXTS && notices.grant.is_none() {
        event.session.clear();
        event.card.clear();
    }
    let reported = record.reported && notices.texts >= TEXTS;
    let readable = |reason: &str| reported || FIXED_REASONS.contains(&reason);
    if let Delivery::Uncertain { reason } | Delivery::Failed { reason } = &mut record.delivery
        && !readable(reason.as_str())
    {
        *reason = REASON_WITHHELD.into();
    }
    if record.last_reason.as_deref().is_some_and(|r| !readable(r)) {
        record.last_reason = Some(REASON_WITHHELD.into());
    }
    record
}

/// The event an adapter sends for notice `i` of `notices`, its body built afresh from the run's
/// number and the file's holder: a stored body is never sent, since an older service stored argv
/// and paths there.
fn sendable(notices: &RunNotices, i: usize) -> Event {
    let mut event = notices.events[i].event.clone();
    event.body = body_for(notices, &event);
    event
}

/// The body `event` of `notices` is shown and sent with: built from the run's number and the
/// file's holder, except an act's in an acts file this service made, and a warning's in a file
/// this service made, whose stored body is the fixed-form text the service built for it.
fn body_for(notices: &RunNotices, event: &Event) -> String {
    let act =
        event.kind == EventKind::OperatorAct && notices.acts_by.is_some() && notices.texts >= TEXTS;
    let warning = matches!(event.kind, EventKind::Overdue | EventKind::Leftover)
        && notices.acts_by.is_none()
        && notices.texts >= TEXTS;
    if act || warning {
        return event.body.clone();
    }
    body_of(event.run, event.kind, &notices.holder, None)
}

/// A short hex digest of session id `session`, which names its acts files.
fn session_tag(session: &str) -> String {
    Sha256::digest(session.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The held `outbox.lock`, made only once its lock is taken, so only the owner unlocks it.
struct OutboxLock(File);

impl Drop for OutboxLock {
    /// Unlocks before the close. A copy of the descriptor a child is still holding (inherited
    /// between its fork and its exec) shares this lock, so a close alone would leave the lock held
    /// until that copy closes; the unlock frees it now. A failed unlock leaves the close to free it.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Opens `<state_dir>/outbox.lock` and takes an exclusive lock on it without waiting.
fn take_lock(state_dir: &Path) -> Result<OutboxLock> {
    let path = state_dir.join(OUTBOX_LOCK_FILE);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(OutboxLock(file)),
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
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::fixture::{FixtureAdapter, Step};
    use super::*;
    use crate::heavy_queue::config::tests::GOOD;
    use crate::heavy_queue::owned::{self, Owned};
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
        let Owned { store, outbox, .. } = owned::open(&state_dir(&dir), T0).unwrap();
        (dir, store, outbox)
    }

    /// The outbox opened again beside `store`, once the last one has dropped and no forked copy
    /// of its locked descriptor is left.
    fn reopen(store: &Store, now: u64) -> Outbox {
        owned::tests::once_free("the outbox did not open again", || {
            Outbox::open(store.held(), now)
        })
    }

    /// The store and outbox of `dir` opened again, once the last ones have dropped and no forked
    /// copy of their locked descriptors is left.
    fn reopen_owned(dir: &TempDir, now: u64) -> Owned {
        owned::tests::once_free("the folder did not open again", || {
            owned::open(&state_dir(dir), now)
        })
    }

    /// The notices file of `meta`'s run.
    fn file_of(outbox: &Outbox, meta: &Meta) -> PathBuf {
        outbox.path(meta.epoch.as_deref().unwrap(), meta.id)
    }

    fn run(store: &mut Store, holder: &str, key: &str) -> Meta {
        let spec = RunSpec {
            holder: holder.into(),
            key: key.into(),
            session: format!("{holder}-requester"),
            grant: None,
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
    fn the_event_id_comes_from_the_epoch_the_run_and_the_kind_alone() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        assert_eq!(outbox.epoch(), store.epoch());
        assert_eq!(
            id,
            EventId::of(store.epoch(), meta.id, EventKind::Submitted)
        );
        assert_eq!(
            id.to_string(),
            format!("heavy-queue/{}/{}/submitted", store.epoch(), meta.id)
        );
        assert_ne!(id, EventId::of(store.epoch(), meta.id, EventKind::Ended));
        // A second enqueue keeps the one notice and its id.
        assert_eq!(submitted(&mut outbox, &meta), id);
        assert_eq!(outbox.records().unwrap().len(), 1);
    }

    #[test]
    fn a_warning_is_written_once_per_run_and_kind_with_its_body_across_a_restart_too() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        for kind in [EventKind::Overdue, EventKind::Leftover] {
            let line = serde_json::to_string(&kind).unwrap();
            assert_eq!(line, format!("{:?}", kind.as_str()));
            assert_eq!(serde_json::from_str::<EventKind>(&line).unwrap(), kind);
        }
        let config = config();
        let (id, new) = outbox
            .enqueue_warning(&config, &meta, EventKind::Overdue, "r1 has run 1h", T0)
            .unwrap();
        assert!(new);
        assert_eq!(id, EventId::of(store.epoch(), meta.id, EventKind::Overdue));
        assert!(
            outbox
                .enqueue_warning(&config, &meta, EventKind::Submitted, "no", T0)
                .is_err(),
            "only a warning kind"
        );
        drop(outbox);
        let mut outbox = reopen(&store, T0 + 1);
        let again = outbox
            .enqueue_warning(&config, &meta, EventKind::Overdue, "r1 has run 2h", T0 + 1)
            .unwrap();
        assert_eq!(again, (id, false), "once per run and kind");
        let records = outbox.records().unwrap();
        let warned: Vec<&Record> = records
            .iter()
            .filter(|r| r.event.kind == EventKind::Overdue)
            .collect();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert_eq!(warned[0].event.body, "r1 has run 1h");
    }

    #[test]
    fn the_event_id_is_stable_across_a_restart() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        drop(outbox);
        let mut outbox = reopen(&store, T0 + 1);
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
                EventId::of(outbox.epoch(), meta.id, EventKind::Submitted),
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

    /// The run `key` of `holder`, submitted from the folder `checkout`.
    fn run_in(store: &mut Store, holder: &str, key: &str, checkout: &Path) -> Meta {
        let spec = RunSpec {
            holder: holder.into(),
            key: key.into(),
            session: format!("{holder}-requester"),
            grant: None,
            request_hash: format!("hash-{key}"),
            checkout: checkout.to_path_buf(),
            argv: vec!["cargo".into(), "test".into()],
            env_keys: Vec::new(),
        };
        let Submitted::New(id) = store.submit(&spec, T0).unwrap() else {
            panic!("expected a new run");
        };
        store.meta(id).unwrap().unwrap()
    }

    /// The config with operators `orch` and `orch2`, and `gate`, a second name of orch's session.
    fn config_with_operators() -> Config {
        let mut config = config();
        for (name, session) in [("orch", "orch"), ("orch2", "orch2"), ("gate", "orch")] {
            let assignment = Assignment {
                session: session.into(),
                card: format!("card-{name}"),
            };
            config.operators.insert(name.into(), assignment);
        }
        config
    }

    /// The id, session and card of every notice of `meta`'s run, in the order they were written.
    fn addressed(outbox: &Outbox, meta: &Meta) -> Vec<(EventId, String, String)> {
        let notices = outbox
            .load(meta.epoch.as_deref().unwrap(), meta.id)
            .unwrap()
            .unwrap();
        notices
            .events
            .into_iter()
            .map(|r| (r.event.id, r.event.session, r.event.card))
            .collect()
    }

    #[test]
    fn a_lane_with_no_owner_is_noticed_to_each_operators_session_once_each_written_once() {
        let (_dir, mut store, mut outbox) = fresh();
        let config = config_with_operators();
        let meta = run(&mut store, "ada", "k1");
        let id = outbox
            .enqueue(&config, &meta, EventKind::Submitted, T0)
            .unwrap();
        let base = EventId::of(store.epoch(), meta.id, EventKind::Submitted);
        assert_eq!(id, base);
        let copy = EventId::to(store.epoch(), meta.id, EventKind::Submitted, "orch2");
        assert!(copy.is_of(store.epoch(), meta.id, EventKind::Submitted));
        assert!(!copy.is_of(store.epoch(), meta.id, EventKind::Ended));
        let want = vec![
            (base.clone(), "orch".to_string(), "lanes-card".to_string()),
            (copy, "orch2".to_string(), "lanes-card".to_string()),
        ];
        assert_eq!(addressed(&outbox, &meta), want);
        // A second write of the same kind adds nothing and returns the first id.
        let again = outbox
            .enqueue(&config, &meta, EventKind::Submitted, T0 + 1)
            .unwrap();
        assert_eq!(again, base);
        assert_eq!(addressed(&outbox, &meta), want);
    }

    #[test]
    fn an_operators_run_keeps_its_operator_assignment_whatever_owner_its_folder_has() {
        let dir = TempDir::new().unwrap();
        let lane = dir.path().join("wt-batch3");
        lane_owner::tests::checkout_on(&lane, "batch");
        lane_owner::tests::own(&lane, "batch", "builder-1");
        let (_state, mut store, mut outbox) = fresh();
        let meta = run_in(&mut store, "orch2", "k1", &lane);
        outbox
            .enqueue(&config_with_operators(), &meta, EventKind::Submitted, T0)
            .unwrap();
        let id = EventId::of(store.epoch(), meta.id, EventKind::Submitted);
        assert_eq!(
            addressed(&outbox, &meta),
            [(id, "orch2".to_string(), "card-orch2".to_string())]
        );
    }

    #[test]
    fn a_lane_with_no_owner_and_no_operator_is_noticed_under_its_folders_name() {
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
        assert_eq!(to, [("ada", "lanes-card"), ("bo", "lanes-card")]);
    }

    /// Run `key` of ada's session, submitted under `grant`.
    fn granted_run(store: &mut Store, key: &str, grant: &GrantRef) -> Meta {
        let spec = RunSpec {
            holder: "ada".into(),
            key: key.into(),
            session: "ada-requester".into(),
            grant: Some(grant.clone()),
            request_hash: format!("hash-{key}"),
            checkout: "/repo/lanes/wt-ada".into(),
            argv: vec!["cargo".into(), "test".into()],
            env_keys: Vec::new(),
        };
        let Submitted::New(id) = store.submit(&spec, T0).unwrap() else {
            panic!("expected a new run");
        };
        store.meta(id).unwrap().unwrap()
    }

    /// Where the notices of a run submitted under [`ada_grant`] go.
    const GRANTED: (&str, &str) = ("ada-requester", "card-of-the-grant");

    fn ada_grant(generation: u64) -> GrantRef {
        GrantRef {
            assignment_id: "a-ada".into(),
            assignee: "ada-requester".into(),
            generation,
            job: "check".into(),
            card: "card-of-the-grant".into(),
        }
    }

    #[test]
    fn a_granted_runs_notices_go_to_its_session_on_the_grants_card_and_only_to_that_grant() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = granted_run(&mut store, "k1", &ada_grant(1));
        let id = submitted(&mut outbox, &meta);
        let event = |outbox: &Outbox| {
            let record = outbox
                .record(meta.id, EventKind::Submitted)
                .unwrap()
                .unwrap();
            record.event
        };
        let shown = event(&outbox);
        assert_eq!((shown.session.as_str(), shown.card.as_str()), GRANTED);

        // Only the same authority looks at, claims or settles them.
        let grant = ada_grant(1);
        let retired = ada_grant(2);
        assert!(
            outbox
                .owed("ada", "ada-requester", Some(&retired), T0)
                .unwrap()
                .is_empty()
        );
        assert!(
            outbox
                .owed("ada", "ada-requester", None, T0)
                .unwrap()
                .is_empty()
        );
        assert!(
            outbox
                .hand_out("ada", "ada-requester", Some(&retired), T0)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(delivery(&outbox, &meta), Delivery::Pending { .. }));
        let handed = outbox
            .hand_out("ada", "ada-requester", Some(&grant), T0)
            .unwrap();
        assert_eq!(handed.len(), 1, "{handed:?}");
        let item = ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        let err = outbox
            .report(
                &id,
                "ada",
                "ada-requester",
                Some(&retired),
                item.clone(),
                T0,
            )
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("there is no notice {id} for this session")
        );
        outbox
            .report(&id, "ada", "ada-requester", Some(&grant), item, T0)
            .unwrap();

        // A reconcile that finds the notices missing addresses them to the grant's card again.
        let path = file_of(&outbox, &meta);
        fs::remove_file(&path).unwrap();
        let done = outbox
            .reconcile(&config(), std::slice::from_ref(&meta), T0 + 1)
            .unwrap();
        assert_eq!(done.added, [id], "{done:?}");
        let shown = event(&outbox);
        assert_eq!((shown.session.as_str(), shown.card.as_str()), GRANTED);
        let stored: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored["grant"]["generation"], 1, "{stored}");
    }

    #[test]
    fn a_granted_run_is_noticed_on_its_grants_card() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = granted_run(&mut store, "k1", &ada_grant(1));
        let done = outbox
            .reconcile(&config(), std::slice::from_ref(&meta), T0)
            .unwrap();
        let id = EventId::of(outbox.epoch(), meta.id, EventKind::Submitted);
        assert_eq!(done.added, [id], "{done:?}");
        let record = outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap();
        let event = &record.event;
        assert_eq!((event.session.as_str(), event.card.as_str()), GRANTED);
    }

    #[test]
    fn a_notices_file_kept_under_another_grant_is_refused_and_left_as_it_is() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = granted_run(&mut store, "k1", &ada_grant(1));
        submitted(&mut outbox, &meta);
        let path = file_of(&outbox, &meta);
        let mut stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        stored["grant"]["generation"] = 2.into();
        fs::write(&path, serde_json::to_vec(&stored).unwrap()).unwrap();
        let err = outbox
            .enqueue(&config(), &meta, EventKind::Submitted, T0)
            .unwrap_err();
        assert!(err.to_string().contains("belong to another grant"), "{err}");
        assert_eq!(
            fs::read(&path).unwrap(),
            serde_json::to_vec(&stored).unwrap()
        );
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
        assert_eq!(id, EventId::of(outbox.epoch(), meta.id, EventKind::Ended));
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
        let (_dir, mut store, mut outbox) = fresh();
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
        let mut outbox = reopen(&store, T0 + 10);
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
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let mut peek = Peek {
            path: file_of(&outbox, &meta),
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
        let mut notices = outbox.load(outbox.epoch(), meta.id).unwrap().unwrap();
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
    fn an_operators_acts_are_its_own_notices_each_with_its_body_and_only_its_session_sees_them() {
        use crate::heavy_queue::config::Assignment;

        let (_dir, mut store, mut outbox) = fresh();
        let mut config = config();
        let assignment = Assignment {
            session: "orch-session".into(),
            card: "orch-card".into(),
        };
        config.operators.insert("orch".into(), assignment);
        let meta = run(&mut store, "ada", "k1");
        let own = submitted(&mut outbox, &meta);
        let act = |body: &str| ActNotice {
            run: meta.id,
            run_submitted_at: meta.submitted_at,
            operator: "orch",
            session: "orch-requester",
            grant: None,
            body: body.into(),
        };
        let first = outbox
            .enqueue_act(&config, &act("stop-run r1: one"), T0)
            .unwrap();
        let second = outbox
            .enqueue_act(&config, &act("reconcile r1: two"), T0)
            .unwrap();
        assert_ne!(first, second, "every act is a notice of its own");
        assert_eq!(
            first,
            EventId::act(outbox.epoch(), meta.id, "orch", "orch-requester", 1),
            "{first}"
        );
        assert!(
            outbox.broken().unwrap().is_empty(),
            "an acts file is no stray"
        );
        let owed = outbox.owed("orch", "orch-requester", None, T0).unwrap();
        let bodies: Vec<(&str, &str, &str)> = owed
            .iter()
            .map(|r| {
                let event = &r.event;
                (
                    event.body.as_str(),
                    event.session.as_str(),
                    event.card.as_str(),
                )
            })
            .collect();
        assert_eq!(
            bodies,
            [
                ("stop-run r1: one", "orch-session", "orch-card"),
                ("reconcile r1: two", "orch-session", "orch-card"),
            ]
        );
        let holders = outbox.owed("ada", "ada-requester", None, T0).unwrap();
        let ids: Vec<&EventId> = holders.iter().map(|r| &r.event.id).collect();
        assert_eq!(ids, [&own], "the run's holder sees only its own notice");
        let others = outbox.owed("orch", "another-session", None, T0).unwrap();
        assert!(
            others.is_empty(),
            "another session of the operator sees none"
        );
        let handed = outbox.hand_out("orch", "orch-requester", None, T0).unwrap();
        assert_eq!(handed.len(), 2);

        // A later session of the same operator acts on the same run: its notice is recorded in
        // a file of its own, which only it sees.
        let later = outbox
            .enqueue_act(
                &config,
                &ActNotice {
                    session: "another-session",
                    ..act("clear-job r1: three")
                },
                T0,
            )
            .unwrap();
        assert_eq!(
            later,
            EventId::act(outbox.epoch(), meta.id, "orch", "another-session", 1)
        );
        assert_ne!(later, first);
        let theirs = outbox.owed("orch", "another-session", None, T0).unwrap();
        let ids: Vec<&EventId> = theirs.iter().map(|r| &r.event.id).collect();
        assert_eq!(ids, [&later], "the later session sees only its own act");
        assert_eq!(theirs[0].event.body, "clear-job r1: three");
        let mine = outbox.hand_out("orch", "orch-requester", None, T0).unwrap();
        assert!(
            mine.is_empty(),
            "the first session sees nothing new: {mine:?}"
        );
        assert!(outbox.broken().unwrap().is_empty());
    }

    #[test]
    fn a_notices_file_under_another_runs_name_is_set_apart() {
        let (dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let notices = outbox.load(outbox.epoch(), meta.id).unwrap().unwrap();
        let bytes = serde_json::to_vec_pretty(&notices).unwrap();
        let stray = state_dir(&dir)
            .join(NOTICES_DIR)
            .join(format!("{}-r99.json", outbox.epoch()));
        write_atomic(&stray, &bytes).unwrap();
        assert_eq!(outbox.records().unwrap().len(), 1);
        let broken = outbox.broken().unwrap();
        assert_eq!(broken.len(), 1, "{broken:?}");
        assert_eq!(broken[0].path, stray);
        assert!(
            broken[0].error.contains("holds the notices of"),
            "{broken:?}"
        );
        assert_eq!(fs::read(&stray).unwrap(), bytes);
    }

    #[test]
    fn opening_the_outbox_removes_temp_files() {
        let (dir, store, outbox) = fresh();
        let temp = state_dir(&dir).join(NOTICES_DIR).join("r9.json.tmp");
        fs::write(&temp, b"{").unwrap();
        drop(outbox);
        reopen(&store, T0);
        assert!(!temp.exists());
    }

    #[test]
    fn an_ended_body_names_the_exit_code_or_the_reason_it_is_given() {
        let ended = |state, code, reason| {
            let end = EndShown {
                state,
                code,
                reason,
            };
            body_of(RunId(4), EventKind::Ended, "ada", Some(end))
        };
        let r = RunId(4);
        assert_eq!(
            ended(State::Failed, Some(2), Some("ignored")),
            "r4 ended failed (exit 2)"
        );
        assert_eq!(
            ended(State::Lost, None, Some("service restarted")),
            "r4 ended lost: service restarted"
        );
        assert_eq!(ended(State::Cancelled, None, None), "r4 ended cancelled");
        assert_eq!(body_of(r, EventKind::Ended, "ada", None), "r4 ended");
        assert_eq!(
            body_of(r, EventKind::Submitted, "ada", None),
            "r4 submitted by ada"
        );
    }

    #[test]
    fn a_stored_body_leaves_out_the_runs_reason() {
        let (_dir, mut store, _outbox) = fresh();
        let mut meta = run(&mut store, "ada", "k1");
        meta.state = State::Lost;
        meta.reason = Some("/PATHMARK-2b7d/state".into());
        assert_eq!(
            stored_body(&meta, EventKind::Ended),
            format!("{} ended lost", meta.id)
        );
    }

    #[test]
    fn a_send_cut_off_by_a_stop_is_uncertain_after_restart() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        // As a crash between the in-flight mark and the outcome would leave it.
        let mut notices = outbox.load(outbox.epoch(), meta.id).unwrap().unwrap();
        notices.events[0].in_flight = true;
        outbox.save(&notices).unwrap();
        drop(outbox);
        let mut outbox = reopen(&store, T0 + 5);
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
        let (_dir, mut store, mut outbox) = fresh();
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
        drop(outbox);
        let mut outbox = reopen(&store, later);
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
                    EventId::of(outbox.epoch(), ada.id, EventKind::Submitted),
                    EventId::of(outbox.epoch(), bo.id, EventKind::Ended),
                ],
                unbound: Vec::new(),
                failed: Vec::new(),
            }
        );
        assert_eq!(outbox.records().unwrap().len(), 3);
        let again = outbox.reconcile(&config(), &runs, T0 + 1).unwrap();
        assert_eq!(again, Reconciled::default());
    }

    #[test]
    fn a_broken_notices_file_is_set_apart_and_the_other_runs_go_on() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        submitted(&mut outbox, &ada);
        submitted(&mut outbox, &bo);
        let bad = file_of(&outbox, &bo);
        let garbage = b"{\"run\": 2, \"holder\": \"bo\", cut off".to_vec();
        fs::write(&bad, &garbage).unwrap();

        // It neither stops an open nor goes unreported.
        drop(outbox);
        let mut outbox = reopen(&store, T0 + 1);
        let broken = outbox.broken().unwrap();
        assert_eq!(
            broken.iter().map(|b| b.path.clone()).collect::<Vec<_>>(),
            std::slice::from_ref(&bad)
        );
        assert_eq!(outbox.records().unwrap().len(), 1);

        assert_eq!(
            outbox
                .owed("ada", "ada-requester", None, T0 + 1)
                .unwrap()
                .len(),
            1
        );
        let handed = outbox
            .hand_out("ada", "ada-requester", None, T0 + 1)
            .unwrap();
        assert_eq!(handed.len(), 1);
        // Its client writes it and reports the entry; a claimed notice is never pumped.
        let entry = ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        outbox
            .report(
                &handed[0].event.id,
                "ada",
                "ada-requester",
                None,
                entry,
                T0 + 2,
            )
            .unwrap();

        store
            .set_state(ada.id, State::Cancelled, Change::default(), T0 + 2)
            .unwrap();
        let runs = store.runs().unwrap();
        let done = outbox.reconcile(&config(), &runs, T0 + 2).unwrap();
        assert_eq!(
            done.added,
            [EventId::of(outbox.epoch(), ada.id, EventKind::Ended)]
        );
        assert_eq!(
            done.failed.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [bo.id]
        );

        let mut adapter = FixtureAdapter::new(true, []);
        assert_eq!(
            outbox.pump(&mut adapter, &backoff(), T0 + 2).unwrap().len(),
            1
        );
        assert!(adapter.writes.iter().all(|w| w.session == "ada"));
        assert_eq!(outbox.prune(T0 + 2 + HOUR, 3600, &[]).unwrap(), [ada.id]);

        // Its pending work stays on disk as it was.
        assert_eq!(fs::read(&bad).unwrap(), garbage);
        assert_eq!(outbox.broken().unwrap().len(), 1);
    }

    #[test]
    fn a_run_number_used_again_after_a_counter_reset_gets_a_new_event_id() {
        let (dir, mut store, mut outbox) = fresh();
        let first = run(&mut store, "ada", "k1");
        let first_id = submitted(&mut outbox, &first);
        let mut adapter = FixtureAdapter::new(true, []);
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert_eq!(outbox.prune(T0 + HOUR, 3600, &[]).unwrap(), [first.id]);
        drop(store);
        drop(outbox);
        // Every mark is lost, its pruned notices file too, and the old run is gone: run numbers
        // start over.
        lose_every_mark(&dir, first.id);

        let Owned {
            mut store,
            mut outbox,
            ..
        } = reopen_owned(&dir, T0 + HOUR);
        let again = run(&mut store, "ada", "k2");
        assert_eq!(again.id, first.id);
        let again_id = submitted(&mut outbox, &again);
        assert_ne!(again_id, first_id);
        outbox.pump(&mut adapter, &backoff(), T0 + HOUR).unwrap();
        assert_eq!(
            adapter.writes.len(),
            2,
            "a board that drops a repeat by event id still takes the new run's notice"
        );
    }

    #[test]
    fn only_the_submitting_session_looks_at_claims_or_settles_its_notices() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        assert!(outbox.owed("ada", "intruder", None, T0).unwrap().is_empty());
        assert!(
            outbox
                .hand_out("ada", "intruder", None, T0)
                .unwrap()
                .is_empty()
        );
        let record = outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap();
        assert!(!record.maybe_sent, "a refused claim marks nothing");
        let item = || ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        let refusal = |event: &EventId| format!("there is no notice {event} for this session");
        let err = outbox
            .report(&id, "ada", "intruder", None, item(), T0)
            .unwrap_err();
        assert_eq!(err.to_string(), refusal(&id));
        // Another holder's notice and one that does not exist get the same refusal.
        let err = outbox
            .report(&id, "bo", "ada-requester", None, item(), T0)
            .unwrap_err();
        assert_eq!(err.to_string(), refusal(&id));
        let made_up = EventId::of(outbox.epoch(), RunId(99), EventKind::Submitted);
        let err = outbox
            .report(&made_up, "ada", "ada-requester", None, item(), T0)
            .unwrap_err();
        assert_eq!(err.to_string(), refusal(&made_up));
        assert!(matches!(delivery(&outbox, &meta), Delivery::Pending { .. }));

        assert_eq!(
            outbox.owed("ada", "ada-requester", None, T0).unwrap().len(),
            1
        );
        // Its own session settles only a notice it was handed.
        let err = outbox
            .report(&id, "ada", "ada-requester", None, item(), T0)
            .unwrap_err();
        assert_eq!(err.to_string(), refusal(&id));
        claim_one(&mut outbox, &meta, T0);
        let settled = outbox
            .report(&id, "ada", "ada-requester", None, item(), T0)
            .unwrap();
        assert_eq!(
            settled,
            Delivery::Delivered {
                item_id: "entry-1".into()
            }
        );
    }

    #[test]
    // Assumes a non-root run: root ignores these permission bits.
    fn an_unreadable_notices_file_is_set_apart_untouched_and_the_other_runs_go_on() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        submitted(&mut outbox, &ada);
        submitted(&mut outbox, &bo);
        let unreadable = file_of(&outbox, &bo);
        let bytes = fs::read(&unreadable).unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();

        drop(outbox);
        let mut outbox = reopen(&store, T0 + 1);
        let broken = outbox.broken().unwrap();
        assert_eq!(broken.len(), 1, "{broken:?}");
        assert_eq!(broken[0].path, unreadable);
        assert!(broken[0].error.contains("cannot read"), "{broken:?}");
        assert!(
            outbox
                .owed("bo", "bo-requester", None, T0 + 1)
                .unwrap()
                .is_empty()
        );
        let mut adapter = FixtureAdapter::new(false, []);
        assert_eq!(
            outbox.pump(&mut adapter, &backoff(), T0 + 1).unwrap().len(),
            1
        );
        assert!(adapter.writes.iter().all(|w| w.session == "ada"));
        assert_eq!(outbox.prune(T0 + 1 + HOUR, 3600, &[]).unwrap(), [ada.id]);

        // It is left as it was: same mode, same bytes.
        let mode = fs::metadata(&unreadable).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o000);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(&unreadable).unwrap(), bytes);
    }

    #[test]
    fn a_notices_file_that_cannot_be_written_is_listed_and_the_other_runs_go_on() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        submitted(&mut outbox, &ada);
        submitted(&mut outbox, &bo);
        // A folder where a write's temp file goes makes every write of bo's file fail.
        let blocked = file_of(&outbox, &bo);
        let name = blocked.file_name().unwrap().to_string_lossy().into_owned();
        let temp = blocked.with_file_name(format!("{name}.tmp"));
        fs::create_dir(&temp).unwrap();

        let mut adapter = FixtureAdapter::new(false, []);
        let sent = outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(
            adapter.writes.len(),
            1,
            "a notice whose mark cannot be written is not sent"
        );
        assert!(adapter.writes.iter().all(|w| w.session == "ada"));
        let broken = outbox.broken().unwrap();
        assert_eq!(
            broken.iter().map(|b| b.path.clone()).collect::<Vec<_>>(),
            std::slice::from_ref(&blocked)
        );
        assert!(
            outbox
                .hand_out("bo", "bo-requester", None, T0)
                .unwrap()
                .is_empty()
        );
        let record = outbox.record(bo.id, EventKind::Submitted).unwrap().unwrap();
        assert!(!record.maybe_sent && matches!(record.delivery, Delivery::Pending { .. }));

        fs::remove_dir(&temp).unwrap();
        outbox.pump(&mut adapter, &backoff(), T0).unwrap();
        assert!(matches!(delivery(&outbox, &bo), Delivery::Delivered { .. }));
        assert!(outbox.broken().unwrap().is_empty());
    }

    /// Removes the counter, the epoch file and the run folder of `id` under `dir`: every mark the
    /// store keeps of the numbers it gave out but the notices files, whatever their epoch.
    fn lose_every_mark(dir: &TempDir, id: RunId) {
        let state = state_dir(dir).join("state");
        fs::remove_file(state.join("next_id")).unwrap();
        fs::remove_file(state.join("epoch")).unwrap();
        fs::remove_dir_all(state_dir(dir).join("runs").join(id.to_string())).unwrap();
    }

    #[test]
    fn an_old_runs_owed_notices_alone_number_a_new_run_past_them_and_stay_owed() {
        let (dir, mut store, mut outbox) = fresh();
        let first = run(&mut store, "ada", "k1");
        let first_id = submitted(&mut outbox, &first);
        drop(store);
        drop(outbox);
        // Every mark but the old run's owed notices is lost. Those notices still name its number,
        // so the number does not come back: a new run of the same number cannot meet them.
        lose_every_mark(&dir, first.id);

        let Owned {
            mut store,
            mut outbox,
            ..
        } = reopen_owned(&dir, T0 + HOUR);
        let again = run(&mut store, "ada", "k2");
        assert!(again.id > first.id, "{} is not past {}", again.id, first.id);
        let runs = store.runs().unwrap();
        let done = outbox.reconcile(&config(), &runs, T0 + HOUR).unwrap();
        assert!(done.failed.is_empty(), "{done:?}");
        let again_id = EventId::of(store.epoch(), again.id, EventKind::Submitted);
        assert_eq!(done.added, std::slice::from_ref(&again_id));
        let owed: Vec<EventId> = outbox
            .owed("ada", "ada-requester", None, T0 + HOUR)
            .unwrap()
            .into_iter()
            .map(|r| r.event.id)
            .collect();
        assert_eq!(owed.len(), 2, "{owed:?}");
        assert!(
            owed.contains(&first_id) && owed.contains(&again_id),
            "{owed:?}"
        );
        let handed: Vec<EventId> = outbox
            .hand_out("ada", "ada-requester", None, T0 + HOUR)
            .unwrap()
            .into_iter()
            .map(|r| r.event.id)
            .collect();
        assert!(
            handed.contains(&first_id) && handed.contains(&again_id),
            "the old run's notice is still handed out: {handed:?}"
        );
        assert!(outbox.broken().unwrap().is_empty());
    }

    #[test]
    fn a_lost_counter_numbers_a_new_run_past_an_old_runs_owed_notices_which_stay_owed() {
        let (dir, mut store, mut outbox) = fresh();
        let first = run(&mut store, "ada", "k1");
        let first_id = submitted(&mut outbox, &first);
        drop(store);
        drop(outbox);
        // The counter is lost and the old run is gone, but the epoch file's mark and the old
        // run's notices file still name its number.
        fs::remove_file(state_dir(&dir).join("state").join("next_id")).unwrap();
        fs::remove_dir_all(state_dir(&dir).join("runs").join(first.id.to_string())).unwrap();

        let Owned {
            mut store,
            mut outbox,
            ..
        } = reopen_owned(&dir, T0 + HOUR);
        assert!(
            store.issued_below() > first.id.0,
            "{}",
            store.issued_below()
        );
        let again = run(&mut store, "ada", "k2");
        assert!(again.id > first.id, "{} is not past {}", again.id, first.id);
        let runs = store.runs().unwrap();
        let done = outbox.reconcile(&config(), &runs, T0 + HOUR).unwrap();
        assert!(done.failed.is_empty(), "{done:?}");
        let again_id = EventId::of(store.epoch(), again.id, EventKind::Submitted);
        assert_eq!(done.added, std::slice::from_ref(&again_id));
        let owed: Vec<EventId> = outbox
            .owed("ada", "ada-requester", None, T0 + HOUR)
            .unwrap()
            .into_iter()
            .map(|r| r.event.id)
            .collect();
        assert_eq!(owed.len(), 2, "{owed:?}");
        assert!(
            owed.contains(&first_id) && owed.contains(&again_id),
            "{owed:?}"
        );
        let handed: Vec<EventId> = outbox
            .hand_out("ada", "ada-requester", None, T0 + HOUR)
            .unwrap()
            .into_iter()
            .map(|r| r.event.id)
            .collect();
        assert_eq!(handed.len(), 2, "{handed:?}");
        assert!(
            handed.contains(&first_id) && handed.contains(&again_id),
            "the old run's notice is still handed out: {handed:?}"
        );
        assert!(outbox.broken().unwrap().is_empty());
    }

    #[test]
    fn reconcile_lists_a_run_with_no_session_or_epoch_and_makes_it_no_notice() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let bo = run(&mut store, "bo", "k1");
        let mut no_session = ada.clone();
        no_session.session = None;
        let mut no_epoch = bo.clone();
        no_epoch.epoch = None;
        let runs = [no_session.clone(), no_epoch];
        let done = outbox.reconcile(&config(), &runs, T0).unwrap();
        assert_eq!(done.unbound, [ada.id, bo.id]);
        assert!(done.added.is_empty() && done.failed.is_empty(), "{done:?}");
        assert!(outbox.records().unwrap().is_empty());
        let err = outbox
            .enqueue(&config(), &no_session, EventKind::Submitted, T0)
            .unwrap_err();
        assert!(err.to_string().contains("no submitting session"), "{err}");
    }

    /// The one notice of `meta`'s run, claimed once by its own session.
    fn claim_one(outbox: &mut Outbox, meta: &Meta, now: u64) -> Record {
        let mut handed = outbox
            .hand_out(&meta.holder, "ada-requester", None, now)
            .unwrap();
        assert_eq!(handed.len(), 1, "{handed:?}");
        handed.remove(0)
    }

    #[test]
    fn a_claimed_notice_shows_as_claimed_and_is_never_handed_out_again() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        let claimed = claim_one(&mut outbox, &meta, T0);
        assert_eq!(claimed.delivery, Delivery::Claimed { at: T0 });
        assert!(claimed.maybe_sent);
        assert_eq!(delivery(&outbox, &meta), Delivery::Claimed { at: T0 });
        let owed = outbox.owed("ada", "ada-requester", None, T0 + 1).unwrap();
        assert_eq!(owed.len(), 1);
        assert_eq!(owed[0].delivery, Delivery::Claimed { at: T0 });

        // A second claim, at once or later within the timeout, hands out nothing.
        for later in [T0, T0 + 1, T0 + CLAIM_TIMEOUT_SECS - 1] {
            assert!(
                outbox
                    .hand_out("ada", "ada-requester", None, later)
                    .unwrap()
                    .is_empty()
            );
        }
        // Nor does a pump send it, even through an idempotent adapter.
        let mut adapter = FixtureAdapter::new(true, []);
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), T0 + 1)
                .unwrap()
                .is_empty()
        );
        assert_eq!(adapter.sends, 0);
        assert_eq!(delivery(&outbox, &meta), Delivery::Claimed { at: T0 });
    }

    #[test]
    fn a_claimed_notice_becomes_delivered_only_with_an_entry_id() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        claim_one(&mut outbox, &meta, T0);
        for empty in ["", "   "] {
            let report = ClientReport::Delivered {
                item_id: empty.into(),
            };
            let err = outbox
                .report(&id, "ada", "ada-requester", None, report, T0 + 1)
                .unwrap_err();
            assert!(
                err.to_string().contains("needs the board entry's id"),
                "{err}"
            );
        }
        assert_eq!(delivery(&outbox, &meta), Delivery::Claimed { at: T0 });
        let report = ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        let settled = outbox
            .report(&id, "ada", "ada-requester", None, report, T0 + 1)
            .unwrap();
        let delivered = Delivery::Delivered {
            item_id: "entry-1".into(),
        };
        assert_eq!(settled, delivered);
        assert_eq!(delivery(&outbox, &meta), delivered);
        assert!(
            outbox
                .owed("ada", "ada-requester", None, T0 + 1)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn an_unsent_claim_reply_makes_only_that_claim_uncertain() {
        let (_dir, mut store, mut outbox) = fresh();
        let delivered_meta = run(&mut store, "ada", "k1");
        let delivered_id = submitted(&mut outbox, &delivered_meta);
        claim_one(&mut outbox, &delivered_meta, T0);
        let report = ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        outbox
            .report(&delivered_id, "ada", "ada-requester", None, report, T0 + 1)
            .unwrap();
        let meta = run(&mut store, "ada", "k2");
        let id = submitted(&mut outbox, &meta);
        let handed = claim_one(&mut outbox, &meta, T0 + 2);
        assert_eq!(handed.delivery, Delivery::Claimed { at: T0 + 2 });

        // A claim time that does not match changes nothing, and nor does a delivered notice.
        let stale = [(id.clone(), T0 + 1), (delivered_id.clone(), T0)];
        let changed = outbox
            .claim_unsent(
                "ada",
                "ada-requester",
                None,
                &stale,
                "the reply failed",
                T0 + 3,
            )
            .unwrap();
        assert!(changed.is_empty(), "{changed:?}");
        assert_eq!(delivery(&outbox, &meta), Delivery::Claimed { at: T0 + 2 });

        let both = [(id.clone(), T0 + 2), (delivered_id.clone(), T0)];
        let changed = outbox
            .claim_unsent(
                "ada",
                "ada-requester",
                None,
                &both,
                "the reply failed",
                T0 + 3,
            )
            .unwrap();
        assert_eq!(changed, vec![id]);
        assert_eq!(
            delivery(&outbox, &meta),
            Delivery::Uncertain {
                reason: "the reply failed".into()
            }
        );
        assert_eq!(
            delivery(&outbox, &delivered_meta),
            Delivery::Delivered {
                item_id: "entry-1".into()
            }
        );
        // Another session's request changes nothing, and nothing is handed out or sent again.
        assert!(
            outbox
                .claim_unsent("ada", "bo-requester", None, &both, "x", T0 + 4)
                .unwrap()
                .is_empty()
        );
        assert!(
            outbox
                .hand_out("ada", "ada-requester", None, T0 + 4)
                .unwrap()
                .is_empty()
        );
        let mut adapter = FixtureAdapter::new(true, []);
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), T0 + 4)
                .unwrap()
                .is_empty()
        );
        assert_eq!(adapter.sends, 0);
    }

    #[test]
    fn a_lost_reply_leaves_a_claimed_notice_uncertain_and_never_handed_out_again() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        claim_one(&mut outbox, &meta, T0);
        let lost = ClientReport::Uncertain {
            reason: "the board's reply was lost".into(),
        };
        let settled = outbox
            .report(&id, "ada", "ada-requester", None, lost, T0 + 1)
            .unwrap();
        let uncertain = Delivery::Uncertain {
            reason: "the board's reply was lost".into(),
        };
        assert_eq!(settled, uncertain);
        assert!(
            outbox
                .hand_out("ada", "ada-requester", None, T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        let owed = outbox
            .owed("ada", "ada-requester", None, T0 + HOUR)
            .unwrap();
        assert_eq!(owed.len(), 1);
        assert_eq!(owed[0].delivery, uncertain);
        let mut blind = FixtureAdapter::new(false, []);
        assert!(
            outbox
                .pump(&mut blind, &backoff(), T0 + HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(blind.sends, 0);
    }

    #[test]
    fn a_claim_whose_client_never_reports_is_uncertain_after_a_restart() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        claim_one(&mut outbox, &meta, T0);
        drop(outbox);
        let mut outbox = reopen(&store, T0 + 5);
        let Delivery::Uncertain { reason } = delivery(&outbox, &meta) else {
            panic!("expected uncertain, got {:?}", delivery(&outbox, &meta));
        };
        assert!(reason.contains("never reported"), "{reason}");
        let record = outbox
            .record(meta.id, EventKind::Submitted)
            .unwrap()
            .unwrap();
        assert!(record.maybe_sent);
        assert_eq!(record.sends, 1);
        assert!(
            outbox
                .hand_out("ada", "ada-requester", None, T0 + 6)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_claim_whose_client_never_reports_is_uncertain_after_the_timeout() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        submitted(&mut outbox, &meta);
        claim_one(&mut outbox, &meta, T0);
        let due = T0 + CLAIM_TIMEOUT_SECS;
        let before = outbox.owed("ada", "ada-requester", None, due - 1).unwrap();
        assert_eq!(before[0].delivery, Delivery::Claimed { at: T0 });
        // A look shows it uncertain and writes nothing.
        let shown = outbox.owed("ada", "ada-requester", None, due).unwrap();
        let Delivery::Uncertain { reason } = &shown[0].delivery else {
            panic!("a claim past its timeout shows {shown:?}");
        };
        assert!(reason.contains("in time"), "{reason}");
        assert_eq!(delivery(&outbox, &meta), Delivery::Claimed { at: T0 });
        // A claim records it uncertain and hands out nothing.
        assert!(
            outbox
                .hand_out("ada", "ada-requester", None, due)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            delivery(&outbox, &meta),
            Delivery::Uncertain { .. }
        ));
    }

    #[test]
    fn a_notice_never_handed_out_cannot_be_settled_by_a_report() {
        let (_dir, mut store, mut outbox) = fresh();
        let meta = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &meta);
        let refusal = format!("there is no notice {id} for this session");
        let delivered = || ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        let lost = || ClientReport::Uncertain {
            reason: "the board's reply was lost".into(),
        };
        for report in [delivered(), lost()] {
            let err = outbox
                .report(&id, "ada", "ada-requester", None, report, T0)
                .unwrap_err();
            assert_eq!(err.to_string(), refusal);
        }
        assert!(matches!(delivery(&outbox, &meta), Delivery::Pending { .. }));

        // A notice the outbox failed to send stays failed.
        let refuse = Step::Refuse {
            reason: "no such card".into(),
            retryable: false,
        };
        outbox
            .pump(&mut FixtureAdapter::new(false, [refuse]), &backoff(), T0)
            .unwrap();
        let err = outbox
            .report(&id, "ada", "ada-requester", None, delivered(), T0 + 1)
            .unwrap_err();
        assert_eq!(err.to_string(), refusal);
        assert!(matches!(delivery(&outbox, &meta), Delivery::Failed { .. }));
    }

    #[test]
    fn a_claimed_notice_made_uncertain_is_never_pumped_even_through_an_idempotent_adapter() {
        let (_dir, mut store, mut outbox) = fresh();
        let ada = run(&mut store, "ada", "k1");
        let id = submitted(&mut outbox, &ada);
        claim_one(&mut outbox, &ada, T0);
        // The client reports a lost reply.
        let lost = ClientReport::Uncertain {
            reason: "the board's reply was lost".into(),
        };
        outbox
            .report(&id, "ada", "ada-requester", None, lost, T0 + 1)
            .unwrap();
        let mut adapter = FixtureAdapter::new(true, []);
        for later in [T0 + HOUR, T0 + 100 * HOUR] {
            assert!(
                outbox
                    .pump(&mut adapter, &backoff(), later)
                    .unwrap()
                    .is_empty()
            );
        }

        // A claim past its timeout, and a claim a restart cut off, are not sent either.
        let timed = run(&mut store, "ada", "k2");
        submitted(&mut outbox, &timed);
        let late = T0 + 200 * HOUR;
        claim_one(&mut outbox, &timed, late);
        let after = late + CLAIM_TIMEOUT_SECS;
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), after)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            delivery(&outbox, &timed),
            Delivery::Uncertain { .. }
        ));
        let cut = run(&mut store, "ada", "k3");
        submitted(&mut outbox, &cut);
        claim_one(&mut outbox, &cut, after);
        drop(outbox);
        let mut outbox = reopen(&store, after + 1);
        assert!(matches!(
            delivery(&outbox, &cut),
            Delivery::Uncertain { .. }
        ));
        assert!(
            outbox
                .pump(&mut adapter, &backoff(), after + 100 * HOUR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(adapter.sends, 0);
        assert!(adapter.writes.is_empty());

        // The client that finds its entry still settles it with the entry's id.
        let found = ClientReport::Delivered {
            item_id: "entry-1".into(),
        };
        outbox
            .report(&id, "ada", "ada-requester", None, found, after + 2)
            .unwrap();
        assert!(matches!(
            delivery(&outbox, &ada),
            Delivery::Delivered { .. }
        ));
    }

    #[test]
    fn a_dropped_outbox_frees_its_lock_at_once_while_a_duplicate_stays_open() {
        let (_dir, store, outbox) = fresh();
        // A duplicate shares the open file, as a child forked before its exec does.
        let duplicate = outbox.lock_file().try_clone().unwrap();
        drop(outbox);
        let successor =
            Outbox::open(store.held(), T0).expect("a reopen after the drop, the duplicate open");
        drop(duplicate);
        let Err(err) = Outbox::open(store.held(), T0) else {
            panic!("a second open succeeded while the successor lives");
        };
        assert!(
            err.to_string()
                .contains("another heavy queue service holds"),
            "{err:#}"
        );
        drop(successor);
    }

    #[test]
    fn a_second_open_fails_while_the_first_outbox_lives() {
        let (_dir, store, outbox) = fresh();
        let Err(err) = Outbox::open(store.held(), T0) else {
            panic!("a second open succeeded");
        };
        assert!(
            err.to_string()
                .contains("another heavy queue service holds"),
            "{err:#}"
        );
        drop(outbox);
        reopen(&store, T0);
    }
}
