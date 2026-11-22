//! Slots no run of this service can free by itself. A claim counts while an ordinary run's record
//! keeps it after the run ended for its client and its lock may stand: its slot still carries its
//! line, or a search finds its holder's line, or the locks cannot be read. A record whose lock the
//! slots read as free (a release whose record failed, a take that left nothing) refuses no run. A
//! slot a live run of this service holds is not counted, since that run will end. An operator
//! job's run takes no slot, and its kept hold has its own limit. A lock folder no run of this
//! service claims (the old locks' own holders) is not counted: it frees by itself.
//!
//! A counted claim is waiting or lost. It is waiting while the scheduler's tick frees it by
//! itself once its run's processes end ([`Shared::tick_frees_by_itself`]): the tick runs, the
//! claim is one of its candidates, its plain proof applies ([`super::leftovers::proof_of`]), and
//! no reading refuses that proof for good. That covers a run a restart found admitting, one a
//! restart found spawning or running with its spawn recorded, and one that ended with its slot
//! kept for its group (`group-live`, `cancelled`, a stop at the output bound or at its run limit).
//! A process table reading that fails keeps it waiting, since the tick reads again.
//!
//! Every other counted claim is lost: only an operator's act frees it. That is a claim with no
//! recorded proof, a spawn never recorded, a claim with no exact slot and lock line, a release that
//! failed, an end the store could not record, and every claim while the tick is off. A claim the
//! tick refuses for a reason no end of the run's own processes lifts is lost too, while that reason
//! stands: a recorded lock line not in the run's holder form, a recorded pid or group that cannot
//! be a run's child, a group whose leader's pid has another start time while the group lists
//! members (the kernel gave the group's number to a new process, whose end nothing ties to the
//! run), a restart-left run whose child and group are gone while a process outside its group holds
//! its output (only `reconcile <run id> attest` frees it then, as a run held `no-eof` waits for the
//! console), and a restart-left admitting run whose lock no search of the slot locks names or reads
//! whole.
//!
//! A waiting claim has a time limit, the config's `waiting_limit_secs`. It is counted from the
//! end the run's record names ([`waiting_since`]): for a run a restart found live, the end that
//! restart wrote, which a later restart keeps; for a run kept for its group, the end it took. A
//! waiting claim at or past its limit counts as lost for admission only. The limit frees no slot,
//! signals nothing and changes no record: the tick still frees the claim once its proof holds, and
//! the denial then lifts at the next read. A claim kept waiting by a reading that keeps failing
//! falls under the same limit.
//!
//! When the lost claims reach the number of slots the service may take ([`Slots::count`]),
//! every ordinary run would wait without end, so each submit and each queued head is refused
//! with [`ALL_SLOTS_LOST`] instead. When lost and waiting claims together take every slot and
//! one is waiting, runs queue as they do behind live runs, and the slots' hold names the wait
//! ([`SlotsWait`]). Both are read from the records, never latched: at each submit, each end that
//! keeps a claim, the scheduler's start, each look at a held head and `held`; and, while an
//! episode stands, at the queue's head, each list and each free, so it lifts the moment one
//! claim is freed, and a waiting claim that turns lost is counted lost at the next read.
//!
//! Each episode, from the moment every slot is lost to the moment one is not, gets one
//! `all-slots-lost` audit line with the runs and whether each is lost outright or past the
//! waiting limit, one line on the serving console's output, and one
//! `all-slots-lost-ended` audit line when it ends. Every session's list shows the same text as
//! its hold, and `held` at the console names the runs.

use super::leftovers::{Proof, proof_of};
use super::*;

/// What every session's hold says of the claims the tick frees by itself.
pub(super) const SLOTS_COME_BACK: &str = "their slots come back by themselves when they end";

/// An episode in which every slot is lost: the runs that hold them, those of them that waited
/// past the waiting limit, the number of slots and the limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AllLost {
    pub(super) ids: Vec<RunId>,
    pub(super) past_limit: Vec<RunId>,
    pub(super) slots: usize,
    pub(super) limit_secs: u64,
}

impl AllLost {
    /// The console's line for this episode.
    pub(super) fn line(&self) -> String {
        let outright = outright(&self.ids, &self.past_limit);
        let mut parts = Vec::new();
        if !outright.is_empty() {
            parts.push(format!(
                "runs {} hold them and no end was proven",
                join_ids(&outright)
            ));
        }
        if !self.past_limit.is_empty() {
            parts.push(format!(
                "runs {} waited past the {}s waiting limit, and the scheduler still frees each \
                 once its processes end",
                join_ids(&self.past_limit),
                self.limit_secs
            ));
        }
        format!(
            "heavy: all {} slots are lost: {}; every session's runs are denied until one is \
             freed",
            self.slots,
            parts.join("; ")
        )
    }

    /// Each run with whether it is lost outright or waited past the limit, for the audit.
    fn kinds(&self) -> Vec<Value> {
        self.ids
            .iter()
            .map(|id| {
                let lost = if self.past_limit.contains(id) {
                    "past-waiting-limit"
                } else {
                    "outright"
                };
                json!({ "id": id.to_string(), "lost": lost })
            })
            .collect()
    }
}

/// Every slot is claimed by ended runs, and the tick frees some of them by itself: the runs it
/// waits for within the waiting limit, the lost runs, those of them that waited past the limit,
/// and the limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SlotsWait {
    pub(super) waiting: Vec<RunId>,
    pub(super) lost: Vec<RunId>,
    pub(super) past_limit: Vec<RunId>,
    pub(super) limit_secs: u64,
}

impl SlotsWait {
    /// What every session's hold adds: counts only, so it names no other session's run.
    pub(super) fn shown(&self) -> String {
        let (waiting, lost) = (self.waiting.len(), self.lost.len());
        let runs = if waiting == 1 { "run" } else { "runs" };
        let mut text = format!(
            "waiting for {waiting} restart-left or group-kept {runs} to end; {SLOTS_COME_BACK}; \
             past {}s a waiting run counts as lost",
            self.limit_secs
        );
        if lost == 1 {
            text.push_str("; 1 more is held by a run only an operator's act frees");
        } else if lost > 1 {
            text.push_str(&format!(
                "; {lost} more are held by runs only an operator's act frees"
            ));
        }
        text
    }

    /// The console's line for this wait.
    pub(super) fn line(&self) -> String {
        let mut text = format!(
            "heavy: every slot is claimed by an ended run: runs {} wait for their processes to \
             end, and the scheduler frees each by itself then; each counts as lost for admission \
             once it has waited {}s",
            join_ids(&self.waiting),
            self.limit_secs
        );
        let outright = outright(&self.lost, &self.past_limit);
        if !outright.is_empty() {
            text.push_str(&format!(
                "; runs {} only an operator's act frees",
                join_ids(&outright)
            ));
        }
        if !self.past_limit.is_empty() {
            text.push_str(&format!(
                "; runs {} waited past the {}s waiting limit and count as lost until the \
                 scheduler frees them",
                join_ids(&self.past_limit),
                self.limit_secs
            ));
        }
        text
    }
}

/// The counted claims, read at one moment: the number of slots, the lost claims, the waiting
/// ones, and the lost ones that are lost only because they waited past the limit.
struct Claims {
    count: usize,
    lost: Vec<RunId>,
    waiting: Vec<RunId>,
    past_limit: Vec<RunId>,
}

/// A search of the slot locks: the slot and line found, none, or why not every lock was read.
type Found = std::result::Result<Option<(PathBuf, String)>, String>;

/// The runs of `ids` not in `past_limit`: those lost outright.
fn outright(ids: &[RunId], past_limit: &[RunId]) -> Vec<RunId> {
    ids.iter()
        .filter(|id| !past_limit.contains(*id))
        .copied()
        .collect()
}

/// The unix second run `meta`'s waiting claim counts toward the waiting limit from: the end its
/// record names, or its submit when no end is recorded. A restart that finds a run live writes
/// that end once, and a later restart finds the run ended and keeps it.
fn waiting_since(meta: &Meta) -> u64 {
    meta.ended_at.unwrap_or(meta.submitted_at)
}

fn join_ids(ids: &[RunId]) -> String {
    ids.iter()
        .map(RunId::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl Shared {
    /// Whether run `meta`'s record keeps a slot claim no live run of this service owns, with a
    /// lock that may still stand.
    fn counts_as_claim(&self, inner: &Inner, meta: &Meta) -> bool {
        let ended = meta.state.is_finished() || inner.unrecorded.contains_key(&meta.id);
        meta.lock_open() && ended && !self.operator_run(inner, meta) && self.lock_may_stand(meta)
    }

    /// Whether the lock run `meta` claims may still stand: its slot carries its exact line, or,
    /// with no line recorded, some slot carries a line in its holder's form. A lock that cannot be
    /// read, or a check that panics, counts as standing; only a lock read as free does not.
    fn lock_may_stand(&self, meta: &Meta) -> bool {
        let read = match (&meta.slot, &meta.lock_line) {
            (Some(slot), Some(line)) => {
                panic::catch_unwind(AssertUnwindSafe(|| self.slots.holds(slot, line)))
            }
            _ => self
                .find_holder_line(meta)
                .map(|found| found.map(|line| line.is_some())),
        };
        !matches!(read, Ok(Ok(false)))
    }

    /// A search of the slot locks for a line in run `meta`'s holder form, with a panic caught.
    fn find_holder_line(&self, meta: &Meta) -> std::thread::Result<Found> {
        let holder = meta.id.lock_holder(&meta.holder);
        let owns = |line: &str| crate::heavy_run::is_holder_line_of(line, &holder);
        panic::catch_unwind(AssertUnwindSafe(|| self.slots.find_line(&owns)))
    }

    /// Whether the scheduler's tick frees run `meta`'s counted claim by itself once its run's
    /// processes end: the tick runs, the claim is its candidate, its plain proof applies, and no
    /// reading refuses that proof for good.
    fn tick_frees_by_itself(&self, inner: &Inner, meta: &Meta) -> bool {
        if !self.frees_leftovers || !inner.leftovers.contains(&meta.id) {
            return false;
        }
        let holder = meta.id.lock_holder(&meta.holder);
        let foreign_line = meta
            .lock_line
            .as_deref()
            .is_some_and(|line| !crate::heavy_run::is_holder_line_of(line, &holder));
        if meta.interrupted.is_some() && foreign_line {
            return false;
        }
        match proof_of(self, inner, meta) {
            None => false,
            Some(Proof::StartedNothing) => {
                meta.lock_line.is_some() || matches!(self.find_holder_line(meta), Ok(Ok(Some(_))))
            }
            Some(Proof::ChildGone) => {
                !self.group_refused_for_good(meta)
                    && !(meta.interrupted.is_some() && self.output_held_outside(inner, meta))
            }
        }
    }

    /// Whether a process outside run `meta`'s group holds its output now, while its recorded
    /// child is gone and its group lists empty. The tick refuses a restart-left run then, and only
    /// the attested reconcile frees it. An output the probe cannot prove free (replaced, or with no
    /// identity file) counts the same: the tick refuses it every time.
    fn output_held_outside(&self, inner: &Inner, meta: &Meta) -> bool {
        let (Some(pid), Some(pgid), Some(start)) =
            (meta.child_pid, meta.pgid, meta.child_start_time)
        else {
            return false;
        };
        let leader_gone = matches!(self.processes.start_time(pid), Ok(now) if now != Some(start));
        leader_gone
            && self.processes.group_is_empty(pgid) == Some(true)
            && !matches!(
                self.processes
                    .output_free(&inner.store.output_path(meta.id)),
                Ok(true)
            )
    }

    /// Whether the plain proof that run `meta`'s recorded child is gone can never hold: its pid or
    /// group cannot be a run's child, or its group's leader was the child and that pid now has
    /// another start time while the group lists members, so the members are a new process's.
    fn group_refused_for_good(&self, meta: &Meta) -> bool {
        let (Some(pid), Some(pgid), Some(start)) =
            (meta.child_pid, meta.pgid, meta.child_start_time)
        else {
            return true;
        };
        if pid <= 1 || pgid <= 1 {
            return true;
        }
        let pid_reused = matches!(self.processes.start_time(pid), Ok(Some(now)) if now != start);
        pid == pgid && pid_reused && self.processes.group_is_empty(pgid) == Some(false)
    }

    /// The counted claims read at unix second `now`, or none when a record cannot be read or the
    /// slots do not say their count. A waiting claim at or past the waiting limit is lost.
    fn claims(&self, inner: &Inner, now: u64) -> Option<Claims> {
        let count = panic::catch_unwind(AssertUnwindSafe(|| self.slots.count())).ok()??;
        let runs = inner.store.runs().ok()?;
        let limit = self.config.waiting_limit_secs;
        let mut claims = Claims {
            count,
            lost: Vec::new(),
            waiting: Vec::new(),
            past_limit: Vec::new(),
        };
        for meta in runs.iter().filter(|meta| self.counts_as_claim(inner, meta)) {
            if !self.tick_frees_by_itself(inner, meta) {
                claims.lost.push(meta.id);
            } else if now >= waiting_since(meta).saturating_add(limit) {
                claims.lost.push(meta.id);
                claims.past_limit.push(meta.id);
            } else {
                claims.waiting.push(meta.id);
            }
        }
        Some(claims)
    }

    /// The episode when every slot is lost now, read from the records, with the audit and the
    /// console told once when an episode starts or ends. A record that cannot be read, or slots
    /// that do not say their count, give none and change nothing, so a doubt never refuses a run.
    pub(super) fn all_slots_lost(&self, inner: &mut Inner) -> Option<AllLost> {
        self.all_slots_lost_at(inner, unix_now())
    }

    /// [`Shared::all_slots_lost`] at unix second `now`, which the waiting limit is measured on,
    /// so a test passes a moment at the limit and sleeps for none.
    pub(super) fn all_slots_lost_at(&self, inner: &mut Inner, now: u64) -> Option<AllLost> {
        let claims = self.claims(inner, now)?;
        self.episode(inner, &claims)
    }

    /// The episode `claims` show, told once at its start and once at its end.
    fn episode(&self, inner: &mut Inner, claims: &Claims) -> Option<AllLost> {
        let (count, ids) = (claims.count, &claims.lost);
        if count > 0 && ids.len() >= count {
            let lost = AllLost {
                ids: ids.clone(),
                past_limit: claims.past_limit.clone(),
                slots: count,
                limit_secs: self.config.waiting_limit_secs,
            };
            if inner.all_lost.is_none() {
                self.audit.write(
                    "all-slots-lost",
                    json!({
                        "ids": lost.ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                        "runs": lost.kinds(),
                        "slots": count,
                        "waiting_limit_secs": lost.limit_secs,
                    }),
                );
                eprintln!("{}", lost.line());
            }
            inner.all_lost = Some(lost.clone());
            return Some(lost);
        }
        if let Some(was) = inner.all_lost.take() {
            self.audit.write(
                "all-slots-lost-ended",
                json!({
                    "ids": was.ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "lost_now": ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "slots": count,
                }),
            );
        }
        None
    }

    /// [`Shared::all_slots_lost`] only while an episode stands, so a caller on a hot path reads
    /// the records only then.
    pub(super) fn still_all_lost(&self, inner: &mut Inner) -> Option<AllLost> {
        inner.all_lost.as_ref()?;
        self.all_slots_lost(inner)
    }

    /// The wait when ended runs' claims take every slot, not every one is lost, and at least one
    /// is waiting. It reads the records only while the tick has candidates, and it starts or ends
    /// an episode as [`Shared::all_slots_lost`] does, so a waiting claim that turned lost is
    /// counted at once.
    pub(super) fn slots_wait(&self, inner: &mut Inner) -> Option<SlotsWait> {
        self.slots_wait_at(inner, unix_now())
    }

    /// [`Shared::slots_wait`] at unix second `now`, which the waiting limit is measured on.
    pub(super) fn slots_wait_at(&self, inner: &mut Inner, now: u64) -> Option<SlotsWait> {
        if !self.frees_leftovers || inner.leftovers.is_empty() {
            return None;
        }
        let claims = self.claims(inner, now)?;
        if self.episode(inner, &claims).is_some()
            || claims.waiting.is_empty()
            || claims.lost.len() + claims.waiting.len() < claims.count
        {
            return None;
        }
        Some(SlotsWait {
            waiting: claims.waiting,
            lost: claims.lost,
            past_limit: claims.past_limit,
            limit_secs: self.config.waiting_limit_secs,
        })
    }

    /// The slots' `hold`, with the wait added to its reason while one stands.
    pub(super) fn with_slots_wait(&self, inner: &mut Inner, mut hold: Hold) -> Hold {
        if let Some(wait) = self.slots_wait(inner) {
            hold.reason = format!("{}; {}", hold.reason, wait.shown());
        }
        hold
    }
}
