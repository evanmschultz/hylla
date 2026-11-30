//! What a lane and the operator see of a run that runs long, or whose processes keep its slot
//! after its main program ended, and how each stops it.
//!
//! Look. While a `playwright`, `knip` or `vitest` run's processes keep its slot after its main
//! program ended, its runner reports what it reads each time that changes
//! ([`Completion::settling`]): each process with its pid, program, start and how it was found. The
//! lane's own `list` row and `wait` progress line say how long ago the main program ended and
//! each process that still lives, with its pid, program, age and whether it is tracked or found by
//! the token alone; a shared daemon shows as "shared, left alone". The console's `held` says the
//! same of every run. Another lane counts the run only, as for any run.
//!
//! Stop. A lane stops its own running run (`Op::Stop`, `heavy stop`) through the operator's
//! `stop-run` path ([`Shared::stop_run_with`]), with the same checks before each signal: its group
//! gets one SIGTERM while its leader lives, and each process a proven link ties to the leader gets
//! its own, then one SIGKILL after the grace. It refuses another lane's run, an operator job and a
//! queued run, which `heavy cancel` ends. The service knows a lane only by the folder its request
//! names, as for a cancel, so any process of this user can stop a lane's run: this keeps honest
//! agents in order, and the audit names the peer. A process the token alone found is stopped only
//! on an operator's word: `stop-pid-attest` over the socket, or `stop-pid <run id> <pid> attest` at
//! the console ([`Shared::stop_pid_attest`]). The run's owner reads it again first, and sends one
//! SIGTERM, never a SIGKILL.
//!
//! Warn. On each tick, a live run past the config's `run_warn_secs` since its start, and one whose
//! processes keep its slot past `leftover_warn_secs` after its main program ended, get one console
//! line, one audit line (`run-overdue`, `run-leftover`) and one notice through the outbox to the
//! lane's owner and every operator ([`EventKind::Overdue`], [`EventKind::Leftover`]), each once
//! per run and kind. Each carries the view and the command that stops the run. The lane's client
//! prints the lane's open warnings before each command's own output (`Op::Warnings`); that reads
//! this service's state and claims no notice. With `leftover_stop_secs` set (300 s when the
//! config names none, `0` for off), a run whose tracked processes still keep its slot that long
//! after its main program ended has those processes stopped once: each gets one SIGTERM, then one
//! SIGKILL after the grace, and the run keeps its program's own exit, with a reason that names
//! the stop ([`Shared::leftover_stop`]).
//!
//! An operator job (the gate's round) runs longer than any lane's run, so it has its own number,
//! `operator_warn_secs`: past it, the job gets one console line, one `run-overdue` audit line and
//! one [`EventKind::Overdue`] notice to its operator and every other operator, once per job run.
//! That is all: no lane warning, no leftover warning, and no limit here ever stops an operator
//! job; the operator's `stop-job` does.
//!
//! The outbox writes no board entry itself: a notice reaches the board only once a session's
//! client claims it (`heavy notices --claim`), writes it and acks it. An older service sets a
//! notices file that holds a warning apart, so a rollback loses that run's notices, its
//! `submitted` and `ended` ones too; an older client cannot read a notices reply that holds a
//! warning, so the client and the service are installed together; and an older binary refuses a
//! config that names the four keys (`run_warn_secs`, `leftover_warn_secs`, `leftover_stop_secs`,
//! `operator_warn_secs`), so they go in only after the binary swap. With their defaults no config
//! change is needed at all.

use super::console::{Actor, Asker};
use super::operator_act::Acted;
use super::*;
use crate::heavy_queue::command_runner::{Settling, StragglerKind, age_text};
use crate::heavy_queue::protocol::PidStart;

impl Completion {
    /// Keeps what still keeps this run's slot after its leader's reap, as its runner last read
    /// it, while the run is live here.
    pub(crate) fn settling(&self, view: Settling) {
        let mut inner = self.shared.lock();
        if inner.live.contains(&self.id) {
            inner.settling.insert(self.id, view);
        }
    }
}

/// The warnings due at unix second `now` for a live run that started at `started_at`, whose
/// processes keep its slot as `settling` says, if its main program ended.
pub(super) fn due_warnings(
    config: &Config,
    now: u64,
    started_at: Option<u64>,
    settling: Option<&Settling>,
) -> Vec<EventKind> {
    let mut due = Vec::new();
    if started_at.is_some_and(|start| now.saturating_sub(start) >= config.run_warn_secs) {
        due.push(EventKind::Overdue);
    }
    // A view exists only while something keeps the slot after the main program ended: a process
    // found, the group, the output or a reading that failed. Each counts, a found process or not.
    if settling.is_some_and(|view| now.saturating_sub(view.reaped_at) >= config.leftover_warn_secs)
    {
        due.push(EventKind::Leftover);
    }
    due
}

/// Whether an operator job that started at `started_at` is past `operator_warn_secs` at unix
/// second `now`.
pub(super) fn operator_warning_due(config: &Config, now: u64, started_at: Option<u64>) -> bool {
    started_at.is_some_and(|start| now.saturating_sub(start) >= config.operator_warn_secs)
}

/// Whether the service stops a run at unix second `now` whose processes keep its slot as
/// `settling` says: `leftover_stop_secs` is set, has passed since its main program ended, and
/// a tracked process, which a stop reaches, still lives.
pub(super) fn leftover_stop_due(config: &Config, now: u64, settling: Option<&Settling>) -> bool {
    match (config.leftover_stop_secs, settling) {
        (Some(secs), Some(view)) => {
            now.saturating_sub(view.reaped_at) >= secs
                && view
                    .stragglers
                    .iter()
                    .any(|s| s.kind == StragglerKind::Tracked)
        }
        _ => false,
    }
}

impl Shared {
    /// What still keeps live run `id`'s slot after its main program ended, as a view says it:
    /// each process when `detail`, counts only otherwise. `None` while its main program runs.
    pub(super) fn settling_text(&self, inner: &Inner, id: RunId, detail: bool) -> Option<String> {
        inner
            .settling
            .get(&id)
            .filter(|_| inner.live.contains(&id))
            .map(|view| view.text(unix_now(), detail))
    }

    /// Warns of each live run a warning is due for at unix second `now` and not yet given
    /// ([`due_warnings`]), and of the running operator job past `operator_warn_secs`
    /// ([`operator_warning_due`]); gives the runs the service stops now at
    /// `leftover_stop_secs`, each once, for the caller to stop with the service's lock let go
    /// ([`Self::leftover_stop`]). An operator job is never among them.
    pub(super) fn warn_overdue_at(&self, inner: &mut Inner, now: u64) -> Vec<RunId> {
        self.warn_operator_job_at(inner, now);
        let mut stops = Vec::new();
        let live: Vec<RunId> = inner.live.iter().copied().collect();
        for id in live {
            let Ok(Some(meta)) = inner.store.meta(id) else {
                continue;
            };
            // An operator job has its own limits (`max_secs`, `held_limit_secs`) and its own
            // stop; a lane's warning and stop do not fit it.
            if meta.state != State::Running || self.operator_run(inner, &meta) {
                continue;
            }
            let settling = inner.settling.get(&id).cloned();
            for kind in due_warnings(&self.config, now, meta.started_at, settling.as_ref()) {
                if inner.warned.entry(id).or_default().insert(kind) {
                    self.warn_run(inner, &meta, kind, now);
                }
            }
            if leftover_stop_due(&self.config, now, settling.as_ref())
                && inner.leftover_stopped.insert(id)
            {
                stops.push(id);
            }
        }
        stops
    }

    /// Warns once of the operator job this service keeps, while it runs past
    /// `operator_warn_secs` at unix second `now`. Warn only: nothing is stopped. Its mark in
    /// `warned` goes once the service keeps another job or none, as a lane run's goes at its end.
    fn warn_operator_job_at(&self, inner: &mut Inner, now: u64) {
        let job = inner
            .operator
            .as_ref()
            .map(|active| (active.id, active.job.clone()));
        let kept = job.as_ref().map(|(id, _)| *id);
        let (warned, live) = (&mut inner.warned, &inner.live);
        warned.retain(|id, _| live.contains(id) || Some(*id) == kept);
        let Some((id, job)) = job else {
            return;
        };
        let Ok(Some(meta)) = inner.store.meta(id) else {
            return;
        };
        if meta.state != State::Running || !operator_warning_due(&self.config, now, meta.started_at)
        {
            return;
        }
        if inner
            .warned
            .entry(id)
            .or_default()
            .insert(EventKind::Overdue)
        {
            let ran = now.saturating_sub(meta.started_at.unwrap_or(now));
            let text = format!(
                "{id}, operator job {job} of {}, has run {} (operator_warn_secs {}); a warning \
                 stops nothing, and no limit of this service stops an operator job: heavy \
                 operator stop-job {id} --holder <operator> --reason <why>, or stop-job {id} at \
                 the console, stops it",
                meta.holder,
                age_text(ran),
                self.config.operator_warn_secs
            );
            self.tell_warning(inner, &meta, EventKind::Overdue, &text, now);
        }
    }

    /// The one console line, audit line and notice of warning `kind` for run `meta`.
    fn warn_run(&self, inner: &mut Inner, meta: &Meta, kind: EventKind, now: u64) {
        let text = self.warning_text(inner, meta, kind, now);
        self.tell_warning(inner, meta, kind, &text, now);
    }

    /// Says warning `kind` of run `meta`, as `text`, once each on the console, in the audit and
    /// as a notice.
    fn tell_warning(&self, inner: &mut Inner, meta: &Meta, kind: EventKind, text: &str, now: u64) {
        warn(format!("heavy: warning: {text}"));
        let event = match kind {
            EventKind::Overdue => "run-overdue",
            _ => "run-leftover",
        };
        self.audit.write(
            event,
            json!({
                "id": meta.id.to_string(),
                "holder": meta.holder,
                "text": cut_to(text, AUDIT_DETAIL_MAX),
            }),
        );
        if let Err(e) = inner
            .outbox
            .enqueue_warning(&self.config, meta, kind, text, now)
        {
            self.audit.write(
                "notice-error",
                json!({
                    "id": meta.id.to_string(),
                    "kind": kind.as_str(),
                    "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
                }),
            );
        }
    }

    /// The text of warning `kind` for run `meta` at unix second `now`: what passed, the view
    /// with each process, and the commands that stop the run.
    pub(super) fn warning_text(
        &self,
        inner: &Inner,
        meta: &Meta,
        kind: EventKind,
        now: u64,
    ) -> String {
        let id = meta.id;
        let view = inner.settling.get(&id);
        let shown = self.settling_text(inner, id, true);
        let stop = format!(
            "heavy stop {id} --checkout {} stops it",
            meta.checkout.display()
        );
        let said = match kind {
            EventKind::Overdue => {
                let ran = now.saturating_sub(meta.started_at.unwrap_or(now));
                let main = shown.unwrap_or_else(|| "its main program still runs".to_string());
                format!(
                    "{id} of {} has run {} (run_warn_secs {}); {main}",
                    meta.holder,
                    age_text(ran),
                    self.config.run_warn_secs
                )
            }
            _ => format!(
                "{id} of {}: {} (leftover_warn_secs {})",
                meta.holder,
                shown.unwrap_or_else(|| "its main program ended".to_string()),
                self.config.leftover_warn_secs
            ),
        };
        let token_only: Vec<String> = view
            .map(|view| {
                view.stragglers
                    .iter()
                    .filter(|s| s.kind == StragglerKind::TokenOnly)
                    .map(|s| format!("--pid {} --start {}", s.pid, s.start_us))
                    .collect()
            })
            .unwrap_or_default();
        if view.is_some_and(|view| view.holding() == 0) {
            format!(
                "{said}; no process of the run was found, so no stop reaches what keeps it: the \
                 run's output names the processes that hold it, and once they end the slot is \
                 freed"
            )
        } else if token_only.is_empty() {
            format!("{said}; {stop}")
        } else {
            format!(
                "{said}; {stop}, but not a process the token alone found: only an operator's \
                 heavy operator stop-pid-attest {id} --holder <operator> --reason <why> with {}, \
                 sent with the operator's credential, stops one",
                token_only.join(" or ")
            )
        }
    }

    /// The open warnings of `principal`'s own live runs, one line each, as they stand now.
    pub(super) fn warnings(&self, principal: &Principal) -> Reply {
        let inner = self.lock();
        let now = unix_now();
        let mut lines = Vec::new();
        for (id, kinds) in &inner.warned {
            if !inner.live.contains(id) {
                continue;
            }
            let Ok(Some(meta)) = inner.store.meta(*id) else {
                continue;
            };
            if !owns(principal, &meta) {
                continue;
            }
            for kind in kinds {
                lines.push(self.warning_text(&inner, &meta, *kind, now));
            }
        }
        Reply::Warnings { lines }
    }

    /// A lane's stop of its own running run `id`: the operator's `stop-run` path, asked as the
    /// lane. Another session's run gets the denial of a run that does not exist; an operator job
    /// and a queued run get their own denials, and nothing changes.
    pub(super) fn lane_stop(&self, principal: &Principal, id: RunId, conn: &Conn) -> Reply {
        let fields = json!({
            "op": "stop",
            "id": id.to_string(),
            "session": principal.session_id,
            "peer_uid": conn.peer_uid,
            "peer_pid": conn.peer_pid,
        });
        {
            let inner = self.lock();
            let meta = match self.run_of(&inner, "stop", id, principal) {
                Ok(meta) => meta,
                Err(reply) => return reply,
            };
            if operator::pending_job(&inner) == Some(id) || self.operator_run(&inner, &meta) {
                let reason =
                    format!("run {id} is an operator job; only an operator's stop-job ends it");
                return self.deny(&fields, reason);
            }
            if meta.state == State::Queued {
                let reason =
                    format!("run {id} is queued, so it has no process; heavy cancel {id} ends it");
                return self.deny(&fields, reason);
            }
        }
        let asker = Asker {
            holder: &principal.holder,
            session: &principal.session_id,
            reason: "the lane stops its own run",
            peer_uid: conn.peer_uid,
            peer_pid: conn.peer_pid,
        };
        let (acted, line) = self.stop_run(id, Actor::Lane(&asker));
        let text = cut_to(&line, AUDIT_DETAIL_MAX);
        match acted {
            Acted::Changed | Acted::Already => Reply::Acted { id, text },
            Acted::Refused => Reply::Denied { reason: text },
        }
    }

    /// The service's own stop of live run `id` at `leftover_stop_secs`: its runner sends each
    /// tracked process the run left one SIGTERM, then one SIGKILL after the grace, and the run
    /// keeps its program's own exit, with a reason that names this stop and the pids it reached
    /// ([`Runner::stop_leftovers`]), so a passed run still reads ok. It refuses an operator job's
    /// run and a run that is not running here. Audited in `leftover-stop` intent and outcome
    /// lines; its line goes to the console.
    pub(super) fn leftover_stop(&self, id: RunId) {
        const WHAT: &str = "leftover-stop";
        self.run_act_intent(WHAT, id, Actor::Tick);
        let refused = {
            let inner = self.lock();
            match self.run_act_meta(WHAT, &inner, id) {
                Err(why) => Some(why),
                Ok(meta) if self.operator_run(&inner, &meta) => Some(format!(
                    "run {id} is an operator job's run, and no limit stops one"
                )),
                Ok(meta) if meta.state != State::Running || !inner.live.contains(&id) => Some(
                    format!("run {id} is {}, so nothing of it is stopped", meta.state),
                ),
                Ok(_) => None,
            }
        };
        // Asked with the service's lock let go, as every runner ask is.
        let asked = match refused {
            Some(why) => Err(why),
            None => self.runner.stop_leftovers(id),
        };
        let line = match asked {
            Ok(()) => {
                self.run_act_outcome(WHAT, id, "asked", None);
                format!(
                    "{id}: asked its runner to stop what the run left running: each tracked \
                     process gets one SIGTERM, and one SIGKILL {}s later; the run keeps its \
                     program's own exit, and its reason names this stop",
                    crate::heavy_queue::command_runner::RUN_KILL_GRACE.as_secs()
                )
            }
            Err(why) => self.run_act_refused(WHAT, id, why).1,
        };
        warn(format!("heavy: leftover_stop_secs: {line}"));
    }

    /// The start a view now shows for `pid` among live run `id`'s processes, for the console's
    /// `stop-pid`.
    pub(super) fn shown_start(&self, id: RunId, pid: i32) -> Option<u64> {
        let inner = self.lock();
        inner
            .settling
            .get(&id)
            .filter(|_| inner.live.contains(&id))
            .and_then(|view| view.stragglers.iter().find(|s| s.pid == pid))
            .map(|s| s.start_us)
    }

    /// The attested stop of `named`, a process of live run `id` that the token alone found: when
    /// the run's view shows it so, with the start it was named with, the runner is asked to read it
    /// again and send it one SIGTERM ([`Runner::stop_pid`]); never a SIGKILL. Asked once per
    /// process. Audited in three `pid-stop` lines.
    pub(super) fn stop_pid_attest(
        &self,
        id: RunId,
        named: PidStart,
        actor: Actor<'_>,
    ) -> (Acted, String) {
        let PidStart { pid, start_us } = named;
        let intent = json!({
            "id": id.to_string(),
            "pid": pid,
            "start_us": start_us,
            "confirmed": true,
        });
        self.audit.write("pid-stop-intent", actor.intent(intent));
        let outcome = |outcome: &str, why: &str| {
            self.audit.write(
                "pid-stop-outcome",
                json!({
                    "id": id.to_string(),
                    "pid": pid,
                    "outcome": outcome,
                    "why": cut_to(why, AUDIT_DETAIL_MAX),
                }),
            );
        };
        let mut inner = self.lock();
        let read = match inner.store.meta(id) {
            Ok(Some(_)) => None,
            Ok(None) => Some(format!("there is no run {id}")),
            Err(e) => Some(set_aside_act(id, &e)),
        };
        if let Some(why) = read {
            outcome("refused", &why);
            return (Acted::Refused, why);
        }
        let shown = inner
            .settling
            .get(&id)
            .filter(|_| inner.live.contains(&id))
            .and_then(|view| view.stragglers.iter().find(|s| s.pid == pid))
            .cloned();
        self.audit.write(
            "pid-stop-evidence",
            json!({
                "id": id.to_string(),
                "pid": pid,
                "shown": shown.as_ref().map(|s| json!({
                    "start_us": s.start_us,
                    "program": s.program,
                    "kind": s.kind.word(),
                })),
            }),
        );
        let refused = match &shown {
            None => Some(format!(
                "{id}: pid {pid} is no process the run's view shows now; held and the lane's list \
                 name the run's processes"
            )),
            Some(s) if s.start_us != start_us => Some(format!(
                "{id}: pid {pid} now shows start {}, not {start_us}, so it is another process",
                s.start_us
            )),
            Some(s) => match s.kind {
                StragglerKind::TokenOnly => None,
                StragglerKind::Tracked => Some(format!(
                    "{id}: pid {pid} is a tracked process; stop-run {id} sends it its SIGTERM"
                )),
                StragglerKind::Shared => Some(format!(
                    "{id}: pid {pid} is a shared daemon that serves other runs too; it is never \
                     signalled"
                )),
            },
        };
        if let Some(why) = refused {
            outcome("refused", &why);
            return (Acted::Refused, why);
        }
        if !inner.pid_stops.insert((id, pid)) {
            let line = format!("{id}: pid {pid} was already asked for; nothing more was sent");
            outcome("already-asked", &line);
            return (Acted::Already, line);
        }
        drop(inner);
        let asked =
            panic::catch_unwind(AssertUnwindSafe(|| self.runner.stop_pid(id, pid, start_us)))
                .unwrap_or_else(|_| Err("the runner's stop of the process panicked".to_string()));
        if let Err(why) = asked {
            self.lock().pid_stops.remove(&(id, pid));
            outcome("refused", &why);
            return (Acted::Refused, format!("{id}: {why}"));
        }
        let line = format!(
            "{id}: asked its runner to send pid {pid} one SIGTERM on your word, once it has read \
             it again: the same start, this user, started at or after the run's leader, and the \
             run's token still in its environment; no SIGKILL follows, and the run's output says \
             whether it was sent"
        );
        outcome("asked", &line);
        (Acted::Changed, line)
    }
}
