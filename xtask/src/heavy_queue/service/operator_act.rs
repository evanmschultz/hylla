//! An operator's acts over the socket (`Op::OperatorAct`): a holder the config's `[operators]`
//! names frees blocked or hung work with the console's own commands, on any run of any holder.
//! This is the operator's general power: it needs no listing among a job's requesters and no
//! ownership of the run.
//!
//! Each act runs the console's command of the same name through the same function and the same
//! checks, so no act frees a slot, lifts a hold or sends a signal the console would not:
//! `reconcile` and `reconcile-attest` ([`Shared::reconcile_by`]; the attested form frees a run a
//! restart found live, or an ended run whose kept slot no recorded proof covers), `clear-job` and
//! `clear-job-attest` ([`Shared::clear_job_by`]), `stop-job` ([`Shared::stop_job_by`]), and
//! `stop-run-attest` and `stop-job-attest`, the console's `stop-run <run id> attest` and
//! `stop-job <run id> attest` ([`Shared::stop_survivor_by`]): one SIGTERM, on the operator's
//! word, to the recorded group of a run or job a restart found live, only while its leader's pid
//! still has its recorded start time, once while this service runs, and never a SIGKILL; it
//! frees nothing. Its limit is the console's: this service is not that run's parent, so between
//! the reading and the signal the leader could end and its number go to a new group.
//! `stop-pid-attest`, the console's `stop-pid <run id> <pid> attest`
//! ([`Shared::stop_pid_attest`]): one SIGTERM, on the operator's word, to one process of a live
//! `playwright`, `knip` or `vitest` run that the run's token alone found, which no stop of the
//! run signals; the run's owner reads it again first, and never sends a SIGKILL.
//! Two acts have no console command. `cancel-run` ends a queued ordinary run of any holder
//! cancelled, as its submitter's own cancel does: it has no process, so nothing is signalled.
//! `stop-run` asks the runner to cancel a running ordinary run ([`Runner::cancel`]); the runner
//! sends the run's own group one SIGTERM under its own identity checks, and the run then ends
//! cancelled or held as the runner decides, its slot freed only on the runner's proof, as for any
//! run. A run that outlives that SIGTERM by
//! [`RUN_KILL_GRACE`](crate::heavy_queue::command_runner::RUN_KILL_GRACE) while it is still the
//! service's own unreaped child gets one SIGKILL to its own group, whatever `max_run_secs` says, so
//! a stop-run frees a hung run; its `run-kill` audit line names the operator and the reason of the
//! act. Besides a cancel, the runner signals a run on its own only when its output passes
//! [`OUTPUT_MAX`](crate::heavy_queue::command_runner::OUTPUT_MAX), and at its `max_run_secs` when
//! the config sets one. The command runner's module doc names every SIGKILL the service sends and
//! the checks each one needs.
//!
//! The console's "type it again" has no meaning over a socket: the credential and a required
//! reason stand in for it. A reason is 1 to [`ACT_REASON_MAX`] bytes, not blank, with no control
//! character; a bad one is refused before any run is read. The attested forms stay actions of their
//! own, so the audit shows that the operator chose them.
//!
//! Every act writes the three audit lines of its console command, with an intent line that names
//! `operator:<holder>`, the whole reason, the session and the peer; `cancel-run` and `stop-run`
//! write `run-cancel-*` and `run-stop-*` lines of the same form. An act that changed something is
//! noticed to the operator's own assignment through the outbox. When the outbox refuses, the act
//! stands and the `operator-act-notice` audit line says the notice was not recorded. The reply is
//! the console's line: `Reply::Acted` for an act that changed something or found it already done,
//! a denial for a refusal. The same act again finds it already done and sends nothing more.
//!
//! Every requester that is not an operator, whatever it names, hears [`OPERATOR_ONLY`], which
//! names no run or job; only the audit says why. The service cannot tell the operator from another
//! process of this user that reads the operator's secret file.

use super::console::{self, Actor, Asker, Attested, Reconciled, Survivor};
use super::operator::{self, Stopped};
use super::*;
use crate::heavy_queue::outbox::ActNotice;
use crate::heavy_queue::protocol::OperatorAction;

/// The one denial every requester that is not an operator hears.
pub(super) const OPERATOR_ONLY: &str =
    "operator acts are only for an operator the service's config names";
/// The longest reason an act takes, in bytes.
pub(super) const ACT_REASON_MAX: usize = 500;

/// One act, as its request gives it.
pub(super) struct Ask<'a> {
    pub(super) credential: &'a Credential,
    pub(super) holder: &'a str,
    pub(super) action: OperatorAction,
    pub(super) id: RunId,
    pub(super) reason: &'a str,
    /// The process `stop-pid-attest` names; no other action takes one.
    pub(super) pid: Option<crate::heavy_queue::protocol::PidStart>,
}

/// What an act came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Acted {
    /// It changed something.
    Changed,
    /// What it asks was already done; nothing changed.
    Already,
    /// It changed nothing; its line says why.
    Refused,
}

impl Shared {
    /// Runs one operator act, or refuses it: a requester that is not an operator, and a bad
    /// reason, are refused before any run is read. The reply carries the console's line.
    pub(super) fn operator_act(&self, ask: &Ask<'_>, conn: &Conn) -> Reply {
        let op = "operator-act";
        let principal = match self.authorize(op, ask.credential, None, conn) {
            Ok(principal) => principal,
            Err(reply) => return reply,
        };
        let (action, id) = (ask.action, ask.id);
        let fields = json!({
            "op": op,
            "action": action.word(),
            "id": id.to_string(),
            "holder": ask.holder,
            "session": principal.session_id,
            "peer_uid": conn.peer_uid,
            "peer_pid": conn.peer_pid,
        });
        let not_operator = |detail: String| {
            let denied = Denied {
                reason: OPERATOR_ONLY.into(),
                detail: Some(detail),
            };
            self.deny_with(&fields, denied)
        };
        if principal.holder != ask.holder {
            return not_operator("the credential names another holder".into());
        }
        if !self.config.operators.contains_key(&principal.holder) {
            return not_operator("the requester is not in [operators]".into());
        }
        if let Err(denied) = self.check_grant(&principal) {
            return not_operator(denied.detail.unwrap_or(denied.reason));
        }
        if let Err(why) = check_reason(ask.reason) {
            return self.deny(&fields, why);
        }
        if ask.pid.is_some() != (action == OperatorAction::StopPidAttest) {
            let why = format!(
                "stop-pid-attest names one process of the run, and no other act names one; {} {}",
                action.word(),
                if ask.pid.is_some() {
                    "takes no process"
                } else {
                    "needs --pid <pid> --start <start>"
                }
            );
            return self.deny(&fields, why);
        }
        let asker = Asker {
            holder: &principal.holder,
            session: &principal.session_id,
            reason: ask.reason,
            peer_uid: conn.peer_uid,
            peer_pid: conn.peer_pid,
        };
        let actor = Actor::Operator(&asker);
        let (acted, line) = match action {
            OperatorAction::Reconcile | OperatorAction::ReconcileAttest => {
                let attest = action == OperatorAction::ReconcileAttest;
                let reconciled = self.reconcile_by(id, attest, actor);
                // A reconcile that released the lock and then failed to record it changed
                // something, so it is noticed and answered as an act.
                let acted = match &reconciled {
                    Reconciled::Released { .. } | Reconciled::Failed { released: true, .. } => {
                        Acted::Changed
                    }
                    Reconciled::AlreadyReleased => Acted::Already,
                    Reconciled::Refused(_) | Reconciled::Failed { .. } => Acted::Refused,
                };
                (acted, console::describe(id, &reconciled))
            }
            OperatorAction::ClearJob | OperatorAction::ClearJobAttest => {
                let attest = action == OperatorAction::ClearJobAttest;
                let cleared = self.clear_job_by(id, attest, actor);
                let acted = match &cleared {
                    Ok(cleared) if cleared.changed => Acted::Changed,
                    Ok(_) => Acted::Already,
                    Err(_) => Acted::Refused,
                };
                (acted, operator::clear_line(id, &cleared))
            }
            OperatorAction::StopJob => {
                let stopped = self.stop_job_by(id, actor);
                let acted = match &stopped {
                    Stopped::Sent => Acted::Changed,
                    // A stop that armed the SIGKILL changed what happens to the job.
                    Stopped::Already(repeat) if repeat.armed_now => Acted::Changed,
                    Stopped::Already(_) => Acted::Already,
                    Stopped::Refused(_) => Acted::Refused,
                };
                (acted, operator::stop_line(id, &stopped))
            }
            OperatorAction::CancelRun => self.cancel_run(id, actor),
            OperatorAction::StopRun => self.stop_run(id, actor),
            OperatorAction::StopRunAttest | OperatorAction::StopJobAttest => {
                let survivor = if action == OperatorAction::StopRunAttest {
                    Survivor::Run
                } else {
                    Survivor::Job
                };
                let stopped = self.stop_survivor_by(id, survivor, actor);
                let acted = match stopped.came_to {
                    Attested::Sent => Acted::Changed,
                    Attested::Already => Acted::Already,
                    Attested::Refused => Acted::Refused,
                };
                (acted, stopped.line)
            }
            OperatorAction::StopPidAttest => match ask.pid {
                Some(named) => self.stop_pid_attest(id, named, actor),
                None => (Acted::Refused, format!("{id}: no process was named")),
            },
        };
        if acted == Acted::Changed {
            self.notice_act(&principal, action, id, &line, ask.reason);
        }
        let text = cut_to(&line, AUDIT_DETAIL_MAX);
        match acted {
            Acted::Changed | Acted::Already => Reply::Acted { id, text },
            Acted::Refused => Reply::Denied { reason: text },
        }
    }

    /// Ends queued ordinary run `id`, of any holder, cancelled with [`CANCELLED_BY_OPERATOR`],
    /// as its submitter's own cancel does; it has no process, so nothing is signalled. Audited in
    /// three `run-cancel` lines.
    fn cancel_run(&self, id: RunId, actor: Actor<'_>) -> (Acted, String) {
        const WHAT: &str = "run-cancel";
        let mut guard = self.lock();
        let inner = &mut *guard;
        self.run_act_intent(WHAT, id, actor);
        let meta = match self.run_act_meta(WHAT, inner, id) {
            Ok(meta) => meta,
            Err(why) => return self.run_act_refused(WHAT, id, why),
        };
        self.audit.write(
            "run-cancel-evidence",
            json!({
                "id": id.to_string(),
                "holder": meta.holder,
                "state": meta.state.as_str(),
                "queued": inner.queue.contains(&id),
                "reason": meta.reason.as_deref().map(|r| cut_to(r, AUDIT_DETAIL_MAX)),
            }),
        );
        if operator::pending_job(inner) == Some(id) || self.operator_run(inner, &meta) {
            let why = format!(
                "run {id} is an operator job's run; clear-job {id} cancels one that waits to start"
            );
            return self.run_act_refused(WHAT, id, why);
        }
        if cancelled_end(inner, &meta, CANCELLED_BY_OPERATOR).is_some() {
            self.run_act_outcome(WHAT, id, "already-cancelled", None);
            return (
                Acted::Already,
                format!("{id}: already cancelled while queued; nothing changed"),
            );
        }
        if self
            .cancel_if_queued(inner, &meta, CANCELLED_BY_OPERATOR, || {})
            .is_none()
        {
            let state = meta.state;
            let why = format!(
                "run {id} is {state}, not queued; only a queued run is cancelled; stop-run {id} \
                 asks the runner to end a running one"
            );
            return self.run_act_refused(WHAT, id, why);
        }
        self.run_act_outcome(WHAT, id, "cancelled", None);
        (
            Acted::Changed,
            format!("{id}: cancelled while queued; it never started"),
        )
    }

    /// Asks the runner to cancel running ordinary run `id`, of any holder: the runner sends its
    /// group one SIGTERM under its own identity checks, unless the output bound or the run limit
    /// already sent it, then one SIGKILL at most a grace later if the run is still its unreaped
    /// child, and the run reports its own end. Asked once per run: the same act again asks
    /// nothing more. The act's intent fields stay with the run, so the SIGKILL's
    /// audit line names this operator. The runner is asked with the service's lock let go, since
    /// it may report an end meanwhile. A cancel the runner accepted whose wake of the run's owner
    /// failed is still an act asked, and its intent stays: the owner takes it at its next look.
    /// Audited in three `run-stop` lines.
    pub(super) fn stop_run(&self, id: RunId, actor: Actor<'_>) -> (Acted, String) {
        self.stop_run_with(id, actor, |id| self.runner.cancel(id))
    }

    /// [`Self::stop_run`], with `cancel` as the runner's cancel, so a test gives its answer.
    pub(super) fn stop_run_with(
        &self,
        id: RunId,
        actor: Actor<'_>,
        cancel: impl FnOnce(RunId) -> std::result::Result<(), String>,
    ) -> (Acted, String) {
        const WHAT: &str = "run-stop";
        let mut guard = self.lock();
        let inner = &mut *guard;
        self.run_act_intent(WHAT, id, actor);
        let meta = match self.run_act_meta(WHAT, inner, id) {
            Ok(meta) => meta,
            Err(why) => return self.run_act_refused(WHAT, id, why),
        };
        let asked = inner.run_stops.contains_key(&id);
        self.audit.write(
            "run-stop-evidence",
            json!({
                "id": id.to_string(),
                "holder": meta.holder,
                "state": meta.state.as_str(),
                "child_pid": meta.child_pid,
                "pgid": meta.pgid,
                "child_start_time": meta.child_start_time,
                "asked_before": asked,
            }),
        );
        if self.operator_run(inner, &meta) {
            let why = format!(
                "run {id} is an operator job's run; stop-job {id} sends it its one SIGTERM"
            );
            return self.run_act_refused(WHAT, id, why);
        }
        let state = meta.state;
        if asked {
            self.run_act_outcome(WHAT, id, "already-asked", None);
            let line = if state.is_finished() {
                format!("{id}: its runner was already asked to end it, and it ended {state}")
            } else {
                format!("{id}: its runner was already asked to end it; nothing more was sent")
            };
            return (Acted::Already, line);
        }
        let refused = if inner.unrecorded.contains_key(&id) {
            Some(format!(
                "the service could not record run {id}'s end, so no process of it runs here"
            ))
        } else {
            match state {
                State::Running => None,
                State::Queued => Some(format!(
                    "run {id} is queued, so it has no process; cancel-run {id} ends it"
                )),
                _ if state.is_finished() => Some(format!(
                    "run {id} has ended {state}, so nothing of it is stopped; reconcile {id} frees \
                     a slot it keeps, on its proof, and reconcile-attest {id}, on your word, one \
                     no recorded proof covers{}",
                    if matches!(meta.interrupted, Some(State::Spawning | State::Running)) {
                        format!(
                            "; a restart found it live, so stop-run-attest {id} sends its group \
                             one SIGTERM on your word while its leader still has its recorded \
                             start time"
                        )
                    } else {
                        String::new()
                    }
                )),
                _ => Some(format!(
                    "run {id} is {state}, and its runner does not hold it yet; stop-run {id} again \
                     once it runs"
                )),
            }
        };
        if let Some(why) = refused {
            return self.run_act_refused(WHAT, id, why);
        }
        inner.run_stops.insert(id, actor.intent(json!({})));
        drop(guard);
        let cancelled = panic::catch_unwind(AssertUnwindSafe(move || cancel(id)))
            .unwrap_or_else(|_| Err("the runner's cancel panicked".to_string()));
        // An accepted cancel stands though its wake failed, so its intent stays for the SIGKILL's
        // audit line.
        let unwoken = match cancelled {
            Ok(()) => None,
            Err(why) if crate::heavy_queue::command_runner::is_unwoken_cancel(&why) => Some(why),
            Err(why) => {
                self.lock().run_stops.remove(&id);
                return self.run_act_refused(WHAT, id, why);
            }
        };
        self.run_act_outcome(WHAT, id, "cancel-asked", unwoken.as_deref());
        let woke = if unwoken.is_some() {
            format!(
                "; its wake of the run's owner failed, so the owner takes it at its next look, \
                 within {}s",
                crate::heavy_queue::command_runner::OUTPUT_POLL.as_secs()
            )
        } else {
            String::new()
        };
        let line = format!(
            "{id}: asked its runner to end it{woke}; the runner sends its group one SIGTERM under \
             its own identity checks, unless it already had one, and one SIGKILL at most {}s later \
             if the run is still its unreaped child, and the run ends cancelled or held as the \
             runner decides",
            crate::heavy_queue::command_runner::RUN_KILL_GRACE.as_secs()
        );
        (Acted::Changed, line)
    }

    /// The first audit line of a `cancel-run`, a `stop-run` or the service's leftover stop
    /// (`what` is `run-cancel`, `run-stop` or `leftover-stop`): who asked. The credential and the reason confirm it.
    pub(super) fn run_act_intent(&self, what: &str, id: RunId, actor: Actor<'_>) {
        let fields = json!({ "id": id.to_string(), "confirmed": true });
        self.audit
            .write(&format!("{what}-intent"), actor.intent(fields));
    }

    /// Run `id`'s record for a `cancel-run`, a `stop-run` or the service's leftover stop, or why
    /// there is none, with the
    /// evidence line that says no record was read.
    pub(super) fn run_act_meta(
        &self,
        what: &str,
        inner: &Inner,
        id: RunId,
    ) -> std::result::Result<Meta, String> {
        let why = match inner.store.meta(id) {
            Ok(Some(meta)) => return Ok(meta),
            Ok(None) => format!("there is no run {id}"),
            Err(e) => set_aside_act(id, &e),
        };
        self.audit.write(
            &format!("{what}-evidence"),
            json!({ "id": id.to_string(), "read": cut_to(&why, AUDIT_DETAIL_MAX) }),
        );
        Err(why)
    }

    /// The outcome line of a `cancel-run`, a `stop-run` or the service's leftover stop.
    pub(super) fn run_act_outcome(
        &self,
        what: &str,
        id: RunId,
        outcome: &str,
        reason: Option<&str>,
    ) {
        self.audit.write(
            &format!("{what}-outcome"),
            json!({
                "id": id.to_string(),
                "outcome": outcome,
                "reason": reason.map(|why| cut_to(why, AUDIT_DETAIL_MAX)),
            }),
        );
    }

    /// A `cancel-run`, a `stop-run` or the service's leftover stop that changed nothing, with
    /// why, audited.
    pub(super) fn run_act_refused(&self, what: &str, id: RunId, why: String) -> (Acted, String) {
        self.run_act_outcome(what, id, "refused", Some(&why));
        let nothing = if what == "run-stop" {
            "nothing sent"
        } else {
            "nothing changed"
        };
        (Acted::Refused, format!("{id}: refused, {nothing}: {why}"))
    }

    /// Notices act `action` on run `id`, which changed something, to the asking operator's own
    /// assignment: the action, the run, the act's line and the reason. When the outbox refuses,
    /// the act stands, and the audit says the notice was not recorded.
    fn notice_act(
        &self,
        principal: &Principal,
        action: OperatorAction,
        id: RunId,
        line: &str,
        reason: &str,
    ) {
        let holder = principal.holder.as_str();
        let body = format!(
            "operator {holder} {} {id}: {}; reason: {reason}",
            action.word(),
            cut_to(line, AUDIT_DETAIL_MAX)
        );
        let fields = json!({
            "id": id.to_string(),
            "action": action.word(),
            "holder": holder,
            "session": principal.session_id,
        });
        let mut guard = self.lock();
        let inner = &mut *guard;
        let recorded = match inner.store.meta(id) {
            Ok(Some(meta)) => {
                let act = ActNotice {
                    run: id,
                    run_submitted_at: meta.submitted_at,
                    operator: holder,
                    session: &principal.session_id,
                    grant: principal.grant.as_ref(),
                    body,
                };
                inner.outbox.enqueue_act(&self.config, &act, unix_now())
            }
            Ok(None) => Err(anyhow!("run {id} has no record to notice the act by")),
            Err(e) => Err(e),
        };
        let outcome = match recorded {
            Ok(event) => json!({ "recorded": true, "notice": event.to_string() }),
            Err(e) => json!({
                "recorded": false,
                "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
            }),
        };
        self.audit
            .write("operator-act-notice", with(&fields, outcome));
    }
}

/// Why `reason` is not an act's reason, if it is not: it must have 1 to [`ACT_REASON_MAX`]
/// bytes, not all blank, and no control character.
fn check_reason(reason: &str) -> std::result::Result<(), String> {
    if reason.trim().is_empty() {
        return Err("an operator's act needs a reason, and this one is empty or blank".to_string());
    }
    if reason.len() > ACT_REASON_MAX {
        return Err(format!(
            "a reason is at most {ACT_REASON_MAX} bytes, and this one has {}",
            reason.len()
        ));
    }
    if reason.chars().any(char::is_control) {
        return Err("a reason holds no control character, a newline or a tab".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_needs_text_within_its_bound_and_no_control_character() {
        assert!(check_reason("the gate hung on r3").is_ok());
        assert!(check_reason(&"x".repeat(ACT_REASON_MAX)).is_ok());
        for bad in ["", "   ", "\t", "two\nlines", "bell\u{7}"] {
            assert!(check_reason(bad).is_err(), "{bad:?}");
        }
        assert!(check_reason(&"x".repeat(ACT_REASON_MAX + 1)).is_err());
    }
}
