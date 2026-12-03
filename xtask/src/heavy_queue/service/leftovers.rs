//! The scheduler's own free of a leftover slot claim. On every tick, beside the operator job's
//! hold, each held run whose plain proof holds now is freed with no person, through the console's
//! own check ([`super::console`]) and its own free, under the lock the scheduler already holds.
//!
//! Four kinds qualify. A run a restart found spawning or running, with its pid, group and start
//! time recorded, is freed once its group lists empty, no process has that pid with that start
//! time, no process holds its output file, which its identity file shows is the child's, and no
//! open copy of its hold file holds a lock; a run started with no hold file, as an older program
//! started it, keeps the output's proof alone. A run a restart found admitting started nothing,
//! since only the spawning write comes before a start; its lock is found by a search of the slot
//! locks when its record names none. A run that ended with its slot kept as `group-live`,
//! `cancelled` or `cancelled; group-live`, with its pid, group and start time recorded, is freed
//! once its group lists empty, no process has that pid with that start time, no process holds its
//! output file and no open copy of its hold file holds a lock. A run that ended with its slot kept
//! because its output stayed open after its child was reaped (`no-eof` or `cancelled; no-eof`),
//! with its pid, group and start time recorded, is freed once no process has that pid with that
//! start time, its group lists empty, no process holds its output file, which its identity file
//! shows is the child's, and no open copy of its hold file holds a lock; while this service keeps
//! the read end of its held pipe, that pipe must read end of file too. With no read end kept (the
//! service started again since, or the run's watch failed at its end), the hold file stands in for
//! the pipe, and the free is audited as `held-file-free`. A run kept for `no-eof` or for its group
//! that was started with no hold file is never freed here.
//!
//! A run whose end kept its slot while its record was gone or could not be read is a candidate
//! too, from what the service holds of it in memory ([`KeptUnparsed`]): its slot, its exact lock
//! line, its child and its held reason. The tick frees it on the same proof as a readable record
//! with that held reason, releasing its slot by that exact line, and writes the same
//! `leftover-freed` line, with `record` saying the record does not parse. A held reason the tick
//! never frees on a readable record is never freed here either. A restart keeps none of it in
//! memory, so after a restart only `reconcile <run id> attest` frees such a slot.
//!
//! Never here: a `playwright`, `knip` or `vitest` run whose claim was kept by its end or found
//! live by a restart, since its processes can leave its group and no proof here reads the whole
//! run ([`super::console::run_wide_claim`]). One such run is freed here: one kept for exactly
//! `cancelled`, whose owner proved its whole run empty and its output closed before it ended,
//! on the group's proof as for a cargo run. Never here either: a run held as not our child, as an uncertain watch, as
//! a spawn not recorded, as an owner that failed, as a child the log does not account for or as a
//! child that did not exit; a
//! run kept for `no-eof` whose held pipe this service keeps no read end of and that was started
//! with no hold file, and one kept for its group that was started with no hold file; a release
//! that failed; a record with no exact slot and lock line; and an operator job's run.
//! Those wait for the console, and `held` there says which command applies.
//!
//! The candidates are kept in memory, so a tick reads only their records: a restart's ordinary
//! leftovers, and each run whose end keeps its slot while the service runs. A candidate leaves once
//! it is freed or its record shows another kind. A check that waits (a child that lives, a group
//! with members) writes nothing. The audit gets one `leftover-freed` line for each free, with the
//! run, its slot, the kind of proof and the readings, and one `leftover-check-failed` line the
//! first time a check of a run fails, a held output or hold file, a replaced one and a probe that
//! failed among them, and one more when a later check refuses the rest-of-proof reading with
//! `Rest(Short::Attest)`, which only the attested reconcile lifts. A probe that failed is read again at each tick, and a later read may pass. A lock whose
//! line is gone is recorded free; a replacement lock on the slot is never touched, and nothing is
//! ever signalled. A process that left the run's group is seen while it keeps the child's stdout,
//! since that stdout carries the lock the service took on the output file, and while it keeps the
//! child's descriptor of the hold file, which carries a lock of its own; for one kept for `no-eof`,
//! it is also seen while it keeps the held pipe whose read end this service keeps. The tick frees
//! the run once that process ends, and `reconcile <run id> attest` at the console frees it before
//! then. A restart-left run's own free does not read the held pipe, since a restart has no read end
//! of it; the hold file stands in. An output or hold file the probe cannot prove the child's
//! (replaced, or with no identity file, or one that does not parse) keeps the run for the console.
//!
//! The tick also reads the output size of each run no owner reads
//! ([`Shared::bound_unowned_outputs`]). The service is not that run's parent, so it signals nothing
//! and removes nothing, and the file can still grow. Past the bound, the run is audited once and
//! its holder's runs are refused until the run's claim is freed.

use super::console::{
    FreeFailed, Refused, Short, assess_claim_read, assess_read, group_kept, kept_of, output_kept,
    rest_of_proof, run_wide_claim, without_hold_file,
};
use super::*;

/// The plain proof a held run may be freed on by the scheduler's tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Proof {
    /// The run's recorded child is gone: its group lists empty, and no process has its pid with
    /// its start time. The free also reads what the child inherited: its output file, its hold
    /// file and, for one kept for `no-eof` whose read end this service keeps, its held pipe
    /// ([`super::console::rest_of_proof`]).
    ChildGone,
    /// A restart found the run admitting, so it started nothing.
    StartedNothing,
}

/// The proof the scheduler's tick may free run `meta`'s held claim on, or `None` when the tick
/// never frees it.
pub(super) fn proof_of(shared: &Shared, inner: &Inner, meta: &Meta) -> Option<Proof> {
    if inner.unrecorded.contains_key(&meta.id) {
        return None;
    }
    proof_of_claim(shared, inner, meta)
}

/// [`proof_of`] without its check that the service recorded the run's end, for a claim whose
/// record was gone or could not be read at its end: `meta` is what the service holds of it in
/// memory ([`KeptUnparsed::meta`]), so it is evidence where the record on disk is not.
pub(super) fn proof_of_claim(shared: &Shared, inner: &Inner, meta: &Meta) -> Option<Proof> {
    let claim = meta.lock_open() || meta.slot.is_some();
    if meta.lock_released_at.is_some()
        || !claim
        || !meta.state.is_finished()
        || shared.operator_run(inner, meta)
    {
        return None;
    }
    let spawned = super::spawn_recorded(meta.child_pid, meta.pgid, meta.child_start_time);
    let exact = meta.slot.is_some() && meta.lock_line.is_some();
    let held = meta.held.as_deref();
    // What the run's child inherited is probed at the free, never here: this runs at every read
    // of the claims.
    let kept = group_kept(held) || output_kept(held);
    match meta.interrupted {
        Some(State::Admitting) if exact || meta.lock_line.is_none() => Some(Proof::StartedNothing),
        // Its group's proof does not cover a run whose processes may leave it.
        Some(State::Spawning | State::Running) if run_wide_claim(meta) => None,
        Some(State::Spawning | State::Running) if spawned && exact => Some(Proof::ChildGone),
        None if spawned && exact && kept && meta.evidence.is_none() && !run_wide_claim(meta) => {
            Some(Proof::ChildGone)
        }
        _ => None,
    }
}

impl Shared {
    /// Frees each leftover claim whose plain proof holds now. The scheduler calls it under the
    /// service's lock on every tick; it does nothing when the service was started without it.
    pub(super) fn free_leftovers(&self, inner: &mut Inner) {
        if !self.frees_leftovers {
            return;
        }
        let ids: Vec<RunId> = inner.leftovers.iter().copied().collect();
        for id in ids {
            self.free_leftover(inner, id);
        }
        let kept: Vec<RunId> = inner.unparsed_kept.keys().copied().collect();
        for id in kept {
            self.free_unparsed_leftover(inner, id);
        }
    }

    /// One look at run `id`, whose end kept its slot while its record was gone or could not be
    /// read: frees its slot when the proof its held reason needs holds now, read from what the
    /// service holds of it in memory, and otherwise leaves it for the next tick or the attested
    /// reconcile. A record that reads again and holds the end the service recorded leaves the
    /// candidates: its own record decides then. One whose end went unrecorded stays, since that
    /// record is not evidence.
    fn free_unparsed_leftover(&self, inner: &mut Inner, id: RunId) {
        if matches!(inner.store.meta(id), Ok(Some(_))) && !inner.unrecorded.contains_key(&id) {
            inner.unparsed_kept.remove(&id);
            return;
        }
        let Some(meta) = inner.unparsed_kept.get(&id).map(|kept| kept.meta(id)) else {
            return;
        };
        if proof_of_claim(self, inner, &meta) != Some(Proof::ChildGone)
            || started_without_hold(self, inner, &meta)
        {
            return;
        }
        match self.child_gone(&meta) {
            Ok(true) => {}
            Ok(false) => return,
            Err(why) => {
                self.leftover_failed(inner, id, "process-table", &why, false);
                return;
            }
        }
        let plan = match assess_claim_read(self, inner, &meta, false) {
            Ok(plan) => plan,
            Err(why) => {
                self.refused(inner, id, why);
                return;
            }
        };
        match self.free_unparsed(inner, id, &plan) {
            Ok(freed_now) => self.audit.write(
                "leftover-freed",
                json!({
                    "id": id.to_string(),
                    "holder": meta.holder,
                    "by": "scheduler",
                    "record": super::console::record_word(inner, id),
                    "kind": plan.evidence["kind"],
                    "slot": plan.lock.as_ref().map(|(slot, _)| slot.to_string_lossy()),
                    "lock_line": plan
                        .lock
                        .as_ref()
                        .map(|(_, line)| cut_to(line, AUDIT_DETAIL_MAX)),
                    "evidence": plan.evidence,
                    "freed_now": freed_now,
                }),
            ),
            Err(FreeFailed { outcome, why, .. }) => {
                self.leftover_failed(inner, id, outcome, &why, false)
            }
        }
    }

    /// Reads the output size of each run no owner reads whose record still holds its claim. A run
    /// whose output passes the service's bound enters `over_bound` once, with one
    /// `output-bound-unowned` audit line, and nothing is signalled or removed: the service is not
    /// its parent, and the file can still grow. A run whose claim is gone leaves, which lifts its
    /// holder's refusal. The scheduler calls it under the service's lock on every tick, whether or
    /// not it frees leftovers itself.
    pub(super) fn bound_unowned_outputs(&self, inner: &mut Inner) {
        if inner.unowned.is_empty() {
            return;
        }
        let ids: Vec<RunId> = inner.unowned.iter().copied().collect();
        for id in ids {
            self.bound_unowned_output(inner, id);
        }
    }

    /// One look at the output size of run `id`, which no owner reads.
    fn bound_unowned_output(&self, inner: &mut Inner, id: RunId) {
        let meta = match inner.store.meta(id) {
            Ok(Some(meta)) => meta,
            Ok(None) => {
                unbind(inner, id);
                return;
            }
            Err(e) => {
                self.bound_failed(inner, id, &format!("cannot read the run's record: {e:#}"));
                return;
            }
        };
        if meta.lock_released_at.is_some() || !(meta.lock_open() || meta.slot.is_some()) {
            unbind(inner, id);
            return;
        }
        if inner.over_bound.contains_key(&id) {
            return;
        }
        let output = inner.store.output_path(id);
        let size = match crate::heavy_queue::command_runner::output_size_at(&output) {
            Ok(Some(size)) => size,
            Ok(None) => return,
            Err(why) => {
                self.bound_failed(inner, id, &why);
                return;
            }
        };
        if size <= self.output_max {
            return;
        }
        let stopped = super::stopped_at_bound(&meta);
        audit_over_bound(
            &self.audit,
            id,
            &meta.holder,
            size,
            self.output_max,
            stopped,
        );
        let over = OverBound {
            holder: meta.holder,
            size,
        };
        inner.over_bound.insert(id, over);
    }

    /// Audits that the output size of run `id` cannot be read, the first time only; the run stays
    /// read, so a cause that passes lets a later tick read it.
    fn bound_failed(&self, inner: &mut Inner, id: RunId, why: &str) {
        if inner.bound_erred.insert(id) {
            audit_bound_failed(&self.audit, id, why);
        }
    }

    /// One look at leftover run `id`: frees it when its proof holds, drops it when the tick never
    /// frees it, and otherwise leaves it for the next tick.
    fn free_leftover(&self, inner: &mut Inner, id: RunId) {
        let meta = match inner.store.meta(id) {
            Ok(Some(meta)) => meta,
            Ok(None) => {
                forget(inner, id);
                return;
            }
            Err(e) => {
                let why = format!("cannot read the run's record: {e:#}");
                self.leftover_failed(inner, id, "read", &why, false);
                return;
            }
        };
        let Some(proof) = proof_of(self, inner, &meta) else {
            forget(inner, id);
            return;
        };
        if proof == Proof::ChildGone && started_without_hold(self, inner, &meta) {
            forget(inner, id);
            return;
        }
        if proof == Proof::ChildGone {
            match self.child_gone(&meta) {
                Ok(true) => {}
                Ok(false) => return,
                Err(why) => {
                    self.leftover_failed(inner, id, "process-table", &why, false);
                    return;
                }
            }
        }
        let plan = match assess_read(self, inner, &meta, false) {
            Ok(plan) => plan,
            Err(why) => {
                self.refused(inner, id, why);
                return;
            }
        };
        match self.free_planned(inner, &meta, &plan) {
            Ok(freed_now) => self.audit.write(
                "leftover-freed",
                json!({
                    "id": id.to_string(),
                    "holder": meta.holder,
                    "by": "scheduler",
                    "kind": plan.evidence["kind"],
                    "slot": plan.lock.as_ref().map(|(slot, _)| slot.to_string_lossy()),
                    "lock_line": plan
                        .lock
                        .as_ref()
                        .map(|(_, line)| cut_to(line, AUDIT_DETAIL_MAX)),
                    "evidence": plan.evidence,
                    "freed_now": freed_now,
                }),
            ),
            Err(FreeFailed { outcome, why, .. }) => {
                self.leftover_failed(inner, id, outcome, &why, false)
            }
        }
    }

    /// What the process table says now of run `meta`'s recorded child: gone (`true`) when its
    /// group lists empty and no process has its pid with its start time, still there (`false`)
    /// otherwise, or why the table cannot tell.
    fn child_gone(&self, meta: &Meta) -> std::result::Result<bool, String> {
        let (Some(pid), Some(pgid), Some(start)) =
            (meta.child_pid, meta.pgid, meta.child_start_time)
        else {
            return Err("no spawn of the run was recorded".to_string());
        };
        if pid <= 1 || pgid <= 1 {
            let why = format!("the recorded pid {pid} or group {pgid} cannot be a run's child");
            return Err(why);
        }
        match self.processes.start_time(pid) {
            Ok(Some(now)) if now == start => return Ok(false),
            Ok(_) => {}
            Err(errno) => return Err(format!("pid {pid} cannot be read (errno {errno})")),
        }
        match self.processes.group_is_empty(pgid) {
            Some(empty) => Ok(empty),
            None => Err(format!("process group {pgid} cannot be read whole")),
        }
    }

    /// Audits that the plain proof refused run `id`'s claim with `why`, in the words of the check
    /// that refused. It is marked as a cause only the attested reconcile lifts when that check is
    /// the rest of the proof and it reads so ([`Short::Attest`]), so words and mark come from one
    /// reading of the hold or output file. A check that refused before the rest of the proof keeps
    /// its own words, unmarked, though the rest might read so too.
    fn refused(&self, inner: &mut Inner, id: RunId, why: Refused) {
        match why {
            Refused::Rest(Short::Attest(why)) => {
                self.leftover_failed(inner, id, "refused", &why, true)
            }
            why => self.leftover_failed(inner, id, "refused", &why.why(), false),
        }
    }

    /// Audits that a tick's check of leftover run `id` failed at `step` with `why`, the first
    /// time only; the run stays a candidate, so a cause that passes lets a later tick free it. A
    /// cause only the attested reconcile lifts (`attest`) gets its own line once, even after an
    /// earlier line, so a wait audited first never hides it.
    fn leftover_failed(&self, inner: &mut Inner, id: RunId, step: &str, why: &str, attest: bool) {
        let audited = inner.leftover_erred.get(&id).copied();
        if audited.is_none() || (attest && audited == Some(false)) {
            inner.leftover_erred.insert(id, attest);
            self.audit.write(
                "leftover-check-failed",
                json!({
                    "id": id.to_string(),
                    "step": step,
                    "error": cut_to(why, AUDIT_DETAIL_MAX),
                }),
            );
        }
    }
}

/// Whether run `meta` was started with no hold file and its kept reason has no older proof, so no
/// reading the tick takes can ever free it ([`super::console::without_hold_file`]).
fn started_without_hold(shared: &Shared, inner: &Inner, meta: &Meta) -> bool {
    let output = inner.store.output_path(meta.id);
    kept_of(inner, meta, &output)
        .is_some_and(|kept| without_hold_file(shared, meta.id, kept).is_some())
}

/// Whether no reading can complete the proof of run `meta`'s claim, so only the attested
/// reconcile frees it: the run was started with no hold file and its kept reason has no older
/// proof, or its output or hold file is not shown to be the one its child got.
pub(super) fn attest_only(shared: &Shared, inner: &Inner, meta: &Meta) -> bool {
    let output = inner.store.output_path(meta.id);
    kept_of(inner, meta, &output)
        .is_some_and(|kept| matches!(rest_of_proof(shared, meta.id, kept), Err(Short::Attest(_))))
}

/// Whether the tick may still free run `meta`'s claim on its own: its plain proof applies, and no
/// reading refuses that proof for good ([`attest_only`]).
pub(super) fn tick_may_free(shared: &Shared, inner: &Inner, meta: &Meta) -> bool {
    proof_of(shared, inner, meta).is_some() && !attest_only(shared, inner, meta)
}

/// Takes run `id` out of the runs whose output the tick reads, which lifts its holder's refusal.
pub(super) fn unbind(inner: &mut Inner, id: RunId) {
    inner.unowned.remove(&id);
    inner.over_bound.remove(&id);
    inner.bound_erred.remove(&id);
}

/// Takes run `id` out of the tick's candidates.
fn forget(inner: &mut Inner, id: RunId) {
    inner.leftovers.remove(&id);
    inner.leftover_erred.remove(&id);
}
