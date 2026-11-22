//! The operator console of a running service: local reconciliation of held slot claims, and the
//! stop and the clear of an operator job.
//!
//! It reads commands from the serving process's own input, and only when that input is a
//! terminal. A redirected or null input turns the console off, with one audit line, so no script or
//! pipe drives it. Nothing here is reachable over the socket.
//!
//! `held` lists every ended run whose slot lock is still held: why, its recorded proof, and
//! whether a reconcile may free it. `reconcile <run id>` asks for the run id again. Typing it
//! confirms the operator's intent; it proves nothing about the run. A reconcile frees a lock only
//! on proof the service recorded when it learned it: the runner was never invoked (the admission
//! failed first), the runner was invoked but its spawn was not attempted (its dispatch check
//! failed), or the runner affirmed the run's end with no work remaining but the release or its
//! record failed. The run's recorded lock line names the exact lock. Only a lock that still
//! carries that line is freed; a lock whose line is already gone is recorded free; a replacement
//! lock is never touched, and no process is ever signalled. Every other held claim (an unknown
//! claim, an uncertain end, a run a restart found live, proof that contradicts the record) is
//! refused with its exact reason and changes nothing. There is no force. A reconcile cut off between freeing the lock and recording
//! it is finished by the next one, which finds the line gone. Every attempt audits its intent, its
//! evidence and its outcome.
//!
//! A held run with no surviving proof stays held: a gone or reused pid, an empty group scan or a
//! matching lock line does not show that its work ended. This console offers no clear for it, and
//! no cold recovery is described here, because the service cannot itself establish a new
//! execution boundary.
//!
//! An operator job ([`crate::heavy_queue::operator_job`]) holds admission with no slot, so
//! `held` lists it first, with its form, and two commands reach it, each confirmed by typing the
//! run id again and audited in three lines. `stop-job <run id>` sends a job this service runs its
//! one SIGTERM.
//! `clear-job <run id>` lifts a kept hold once its evidence is in. `clear-job <run id> attest`
//! lifts it on the operator's word, for a hold no evidence can lift: a group never recorded, or
//! one whose number the kernel gave to new processes. Both clears refuse while this service's
//! thread for the job lives or the job's marker stands, and neither removes a file or sends a
//! signal. Either form cancels a job that waits to start, since nothing of it started.

use std::io::{BufRead, IsTerminal};

use super::*;

const HELP: &str = "commands: held | reconcile <run id> | stop-job <run id> | clear-job <run id> \
                    [attest] | help | quit";
/// Why a run's slot shows as held when its record gives no reason of its own.
const NOT_RECORDED_FREE: &str = "its lock is not recorded free";
/// The most of an unparsable run id the audit keeps, so one long input line cannot bloat it.
const INPUT_KEPT: usize = 64;

/// Whether `input` is a terminal. The console reads only a terminal, so a redirected or null
/// input never drives it.
pub fn input_is_terminal(input: &impl IsTerminal) -> bool {
    input.is_terminal()
}

/// What one reconcile came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reconciled {
    /// The run's lock is recorded free: released by this reconcile (`freed_now`), or found
    /// already without the run's line.
    Released { freed_now: bool },
    /// The lock was already recorded free; nothing changed.
    AlreadyReleased,
    /// Nothing changed, with why.
    Refused(String),
    /// A step failed part way, with what happened. Reconciling the run again is safe.
    Failed(String),
}

/// A held run's exact lock, as its record names it, with the proof a reconcile rests on.
struct Plan {
    slot: PathBuf,
    line: String,
    evidence: SlotEvidence,
}

impl Service {
    /// Blocks on this process's standard input until the operator stops the service; the service
    /// keeps serving meanwhile. The serving process calls it once [`super::start`] returns, and
    /// stops the service when it returns. See [`Self::until_stopped`].
    pub fn until_stopped_on_stdin(&self) -> io::Result<()> {
        let stdin = io::stdin();
        let terminal = input_is_terminal(&stdin);
        self.until_stopped(stdin.lock(), &mut io::stdout(), terminal)
    }

    /// Returns when the operator stops the service. At a terminal that is the console's end:
    /// `quit`, or the end of the input; nothing is read after it. An input that is not a
    /// terminal drives no console, so its end is the stop.
    pub(crate) fn until_stopped(
        &self,
        mut input: impl BufRead,
        output: &mut impl Write,
        terminal: bool,
    ) -> io::Result<()> {
        self.console(&mut input, output, terminal)?;
        if !terminal {
            io::copy(&mut input, &mut io::sink())?;
        }
        Ok(())
    }

    /// The console on `input`, answering on `output`; off when `terminal` says `input` is not a
    /// terminal.
    pub(crate) fn console(
        &self,
        mut input: impl BufRead,
        output: &mut impl Write,
        terminal: bool,
    ) -> io::Result<()> {
        let shared = &self.shared;
        if !terminal {
            shared.audit.write(
                "console-off",
                json!({ "reason": "the service's input is not a terminal" }),
            );
            return Ok(());
        }
        shared.audit.write("console-on", json!({}));
        writeln!(output, "heavy console: {HELP}")?;
        let ended = loop {
            write!(output, "> ")?;
            output.flush()?;
            let line = match protocol::read_line(&mut input) {
                Ok(Some(line)) => line,
                Ok(None) => break "the input ended".to_string(),
                Err(e) => break format!("reading the input failed: {e}"),
            };
            let words: Vec<&str> = line.split_whitespace().collect();
            match words.as_slice() {
                [] => {}
                ["help"] => writeln!(output, "{HELP}")?,
                ["quit" | "exit"] => break "the operator quit".to_string(),
                ["held"] => {
                    for line in shared.held_lines() {
                        writeln!(output, "{line}")?;
                    }
                }
                ["reconcile", id] => {
                    let Some(id) = parse_run_id(id) else {
                        shared.reconcile_unparsable(id);
                        writeln!(output, "{id:?} is not a run id")?;
                        continue;
                    };
                    write!(output, "type {id} again to reconcile it: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.reconcile_intent(id, false);
                        shared.reconcile_evidence(
                            id,
                            json!({
                                "evidence": null,
                                "read": "no: the operator did not confirm",
                            }),
                        );
                        shared.reconcile_outcome(id, "not-confirmed", json!({}));
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    let reconciled = shared.reconcile(id);
                    writeln!(output, "{}", describe(id, &reconciled))?;
                }
                ["stop-job", typed] => {
                    let Some(id) = parse_run_id(typed) else {
                        shared.job_console_unchanged("job-stop", None, typed, json!({}));
                        writeln!(output, "{typed:?} is not a run id")?;
                        continue;
                    };
                    writeln!(output, "{}", shared.stop_preview(id))?;
                    write!(output, "type {id} again to send its group one SIGTERM: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.job_console_unchanged("job-stop", Some(id), typed, json!({}));
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    match shared.stop_job(id) {
                        Ok(()) => writeln!(output, "{id}: sent its group one SIGTERM")?,
                        Err(why) => writeln!(output, "{id}: refused, nothing sent: {why}")?,
                    }
                }
                ["clear-job", typed, rest @ ..] if matches!(rest, [] | ["attest"]) => {
                    let attest = !rest.is_empty();
                    let extra = json!({ "attest": attest });
                    let Some(id) = parse_run_id(typed) else {
                        shared.job_console_unchanged("job-clear", None, typed, extra);
                        writeln!(output, "{typed:?} is not a run id")?;
                        continue;
                    };
                    for line in shared.clear_preview(id, attest) {
                        writeln!(output, "{line}")?;
                    }
                    let word = if attest { " on your word" } else { "" };
                    write!(output, "type {id} again to clear its hold{word}: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.job_console_unchanged("job-clear", Some(id), typed, extra);
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    match shared.clear_job(id, attest) {
                        Ok(done) => writeln!(output, "{done}")?,
                        Err(why) => writeln!(output, "{id}: refused, nothing changed: {why}")?,
                    }
                }
                _ => writeln!(output, "unknown command {line:?}; {HELP}")?,
            }
        };
        shared
            .audit
            .write("console-off", json!({ "reason": ended }));
        Ok(())
    }
}

impl Shared {
    /// The scheduler's health, then each ended run whose slot lock is still held, every
    /// session's, with why, its proof and whether a reconcile may free it.
    fn held_lines(&self) -> Vec<String> {
        let inner = self.lock();
        let mut lines = vec![match self.scheduler_down() {
            Some(down) => format!("scheduler: {down}"),
            None => "scheduler: running".to_string(),
        }];
        lines.extend(self.operator_lines(&inner));
        let runs = match inner.store.runs() {
            Ok(runs) => runs,
            Err(e) => {
                lines.push(format!("cannot list the runs: {e:#}"));
                return lines;
            }
        };
        let held: Vec<&Meta> = runs
            .iter()
            .filter(|m| {
                m.lock_open() && (m.state.is_finished() || inner.unrecorded.contains_key(&m.id))
            })
            .collect();
        if held.is_empty() {
            lines.push("no held runs".to_string());
        }
        for meta in held {
            let slot = match &meta.slot {
                Some(slot) => slot.display().to_string(),
                None => "unknown".to_string(),
            };
            let line = match &meta.lock_line {
                Some(line) => format!("{line:?}"),
                None => "unknown".to_string(),
            };
            let (id, holder, state) = (meta.id, &meta.holder, meta.state);
            lines.push(format!(
                "{id} {holder} {state} slot {slot} lock line {line}"
            ));
            let held = meta.held.as_deref().unwrap_or(NOT_RECORDED_FREE);
            lines.push(format!("  held: {held}"));
            let evidence = match &meta.evidence {
                Some(evidence) => evidence.describe(),
                None => "none recorded".to_string(),
            };
            lines.push(format!("  evidence: {evidence}"));
            lines.push(match assess(&inner, meta) {
                Ok(_) => "  reconcile: may free its lock".to_string(),
                Err(why) => format!("  reconcile: refused: {why}"),
            });
        }
        lines
    }

    /// Frees run `id`'s held lock on its recorded proof, or says exactly why not. Runs under the
    /// service's lock, so no admission or end interleaves with it.
    pub(crate) fn reconcile(&self, id: RunId) -> Reconciled {
        let mut guard = self.lock();
        let inner = &mut *guard;
        self.reconcile_intent(id, true);
        let meta = match inner.store.meta(id) {
            Ok(Some(meta)) => meta,
            Ok(None) => return self.refuse(id, None, "no such run".to_string()),
            Err(e) => {
                return self.refuse(id, None, format!("cannot read the run's record: {e:#}"));
            }
        };
        if meta.lock_released_at.is_some() {
            self.reconcile_evidence(
                id,
                json!({
                    "evidence": meta.evidence,
                    "lock_released_at": meta.lock_released_at,
                }),
            );
            self.reconcile_outcome(id, "already-released", json!({}));
            return Reconciled::AlreadyReleased;
        }
        let plan = match assess(inner, &meta) {
            Ok(plan) => plan,
            Err(why) => return self.refuse(id, Some(&meta), why),
        };
        self.reconcile_evidence(
            id,
            json!({
                "slot": plan.slot.to_string_lossy(),
                "lock_line": cut_to(&plan.line, AUDIT_DETAIL_MAX),
                "evidence": plan.evidence,
                "held": meta.held.as_deref().map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
            }),
        );
        let lock = panic::catch_unwind(AssertUnwindSafe(|| {
            self.slots.holds(&plan.slot, &plan.line)
        }))
        .unwrap_or_else(|_| Err("reading the lock panicked".to_string()));
        let freed_now = match lock {
            Ok(true) => {
                let released = panic::catch_unwind(AssertUnwindSafe(|| {
                    self.slots.release(&plan.slot, &plan.line)
                }))
                .unwrap_or_else(|_| Err("releasing the lock panicked".to_string()));
                if let Err(e) = released {
                    let why = format!("releasing the lock failed: {e}; the claim stays held");
                    return self.reconcile_failed(id, "release-failed", why);
                }
                true
            }
            // The run's line is gone, so the run holds no lock; whatever the lock carries now is
            // another claim's and stays as it is.
            Ok(false) => false,
            Err(e) => {
                let why = format!("cannot read the lock: {e}; the claim stays held");
                return self.reconcile_failed(id, "lock-unreadable", why);
            }
        };
        let recorded = inner.store.mark_released(id, unix_now());
        self.changed.notify_all();
        match recorded {
            Ok(()) => {
                self.remove_home(&meta);
                self.reconcile_outcome(id, "released", json!({ "freed_now": freed_now }));
                Reconciled::Released { freed_now }
            }
            Err(e) => {
                let what = if freed_now {
                    "was released"
                } else {
                    "no longer carries the run's line"
                };
                let why = format!(
                    "the lock {what}, but recording its release failed: {e:#}; reconcile {id} \
                     again to record it"
                );
                self.reconcile_failed(id, "release-unrecorded", why)
            }
        }
    }

    fn refuse(&self, id: RunId, meta: Option<&Meta>, why: String) -> Reconciled {
        self.reconcile_evidence(
            id,
            json!({
                "state": meta.map(|m| m.state.as_str()),
                "held": meta
                    .and_then(|m| m.held.as_deref())
                    .map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
                "evidence": meta.and_then(|m| m.evidence.clone()),
            }),
        );
        self.reconcile_outcome(
            id,
            "refused",
            json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) }),
        );
        Reconciled::Refused(why)
    }

    /// The first audit line of every reconcile attempt: the operator asked, and whether the
    /// retyped id confirmed it.
    fn reconcile_intent(&self, id: RunId, confirmed: bool) {
        self.audit.write(
            "reconcile-intent",
            json!({ "id": id.to_string(), "by": "console", "confirmed": confirmed }),
        );
    }

    /// The second audit line of every reconcile attempt: the recorded proof it read, or why it
    /// read none.
    fn reconcile_evidence(&self, id: RunId, fields: Value) {
        self.audit.write(
            "reconcile-evidence",
            with(&json!({ "id": id.to_string() }), fields),
        );
    }

    /// The intent, evidence and outcome lines of a reconcile whose id does not parse: no run is
    /// read and nothing changes.
    fn reconcile_unparsable(&self, input: &str) {
        let input: String = input.chars().take(INPUT_KEPT).collect();
        self.audit.write(
            "reconcile-intent",
            json!({ "id": null, "input": input, "by": "console", "confirmed": null }),
        );
        self.audit.write(
            "reconcile-evidence",
            json!({
                "id": null,
                "input": input,
                "evidence": null,
                "read": "no: the input is not a run id",
            }),
        );
        self.audit.write(
            "reconcile-outcome",
            json!({ "id": null, "input": input, "outcome": "not-a-run-id" }),
        );
    }

    /// The three audit lines of a `stop-job` or `clear-job` (`what` is `job-stop` or
    /// `job-clear`) that changed nothing: its id did not parse (`id` is `None`, `input` what was
    /// typed), or the retyped id did not confirm it. `extra` joins the intent line.
    fn job_console_unchanged(&self, what: &str, id: Option<RunId>, input: &str, extra: Value) {
        let input: String = input.chars().take(INPUT_KEPT).collect();
        let shown = id.map(|id| id.to_string());
        let (read, outcome) = match id {
            Some(_) => ("no: the operator did not confirm", "not-confirmed"),
            None => ("no: the input is not a run id", "not-a-run-id"),
        };
        let confirmed = id.map(|_| false);
        let intent =
            json!({ "id": shown, "input": input, "by": "console", "confirmed": confirmed });
        self.audit
            .write(&format!("{what}-intent"), with(&intent, extra));
        self.audit.write(
            &format!("{what}-evidence"),
            json!({ "id": shown, "input": input, "read": read }),
        );
        self.audit.write(
            &format!("{what}-outcome"),
            json!({ "id": shown, "input": input, "outcome": outcome }),
        );
    }

    fn reconcile_failed(&self, id: RunId, outcome: &str, why: String) -> Reconciled {
        self.reconcile_outcome(
            id,
            outcome,
            json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) }),
        );
        Reconciled::Failed(why)
    }

    fn reconcile_outcome(&self, id: RunId, outcome: &str, fields: Value) {
        self.audit.write(
            "reconcile-outcome",
            with(&json!({ "id": id.to_string(), "outcome": outcome }), fields),
        );
    }
}

/// The exact lock a reconcile may free and the proof it rests on, or why the run's claim must stay
/// held.
fn assess(inner: &Inner, meta: &Meta) -> std::result::Result<Plan, String> {
    if inner.unrecorded.contains_key(&meta.id) {
        return Err(
            "the service could not record this run's end, so its record is not evidence"
                .to_string(),
        );
    }
    if !meta.state.is_finished() {
        return Err(format!(
            "the run is {}, not ended; only an ended run's claim is reconciled",
            meta.state
        ));
    }
    if let Some(was) = meta.interrupted {
        return Err(format!(
            "a restart found the run {was} and ended it {}; no proof of what became of its work \
             survives, and no force-clear exists",
            meta.state
        ));
    }
    let Some(evidence) = meta.evidence.clone() else {
        return Err(format!(
            "no proof is recorded that the runner was never invoked, that its spawn was not \
             attempted or that it completed; the slot is held because: {}",
            meta.held.as_deref().unwrap_or(NOT_RECORDED_FREE)
        ));
    };
    let (Some(slot), Some(line)) = (meta.slot.clone(), meta.lock_line.clone()) else {
        return Err(
            "the run's record names no exact slot and lock line, so its lock cannot be told \
             from a replacement"
                .to_string(),
        );
    };
    if evidence.lock_line() != line {
        return Err(format!(
            "contradictory evidence: the proof names lock line {:?}, the run's record {line:?}",
            evidence.lock_line()
        ));
    }
    match &evidence {
        // A failed admission ends cancelled, with no start or child.
        SlotEvidence::RunnerNotInvoked { .. } => {
            if meta.state != State::Cancelled
                || meta.child_pid.is_some()
                || meta.started_at.is_some()
            {
                return Err(format!(
                    "contradictory evidence: the proof says the runner was never invoked, but \
                     the run is {} with a start or a child recorded",
                    meta.state
                ));
            }
        }
        // A start whose spawn was not attempted ends failed, with no start, child or exit code.
        SlotEvidence::SpawnNotAttempted { .. } => {
            if meta.state != State::Failed
                || meta.child_pid.is_some()
                || meta.started_at.is_some()
                || meta.code.is_some()
            {
                return Err(format!(
                    "contradictory evidence: the proof says spawn not attempted, but the run is \
                     {} with a start, a child or an exit code recorded",
                    meta.state
                ));
            }
        }
        SlotEvidence::RunnerCompleted { .. } => {
            if !matches!(meta.state, State::Ok | State::Failed) {
                return Err(format!(
                    "contradictory evidence: the proof says the runner completed, but the run \
                     is {}",
                    meta.state
                ));
            }
        }
    }
    Ok(Plan {
        slot,
        line,
        evidence,
    })
}

/// A run id as `r<N>` or `<N>`.
fn parse_run_id(text: &str) -> Option<RunId> {
    let text = text.trim();
    let number = text.strip_prefix('r').unwrap_or(text);
    number.parse().ok().map(RunId)
}

fn describe(id: RunId, reconciled: &Reconciled) -> String {
    match reconciled {
        Reconciled::Released { freed_now: true } => {
            format!("{id}: released its lock and recorded it free")
        }
        Reconciled::Released { freed_now: false } => {
            format!("{id}: its lock no longer carried the run's line; recorded free")
        }
        Reconciled::AlreadyReleased => {
            format!("{id}: already recorded free; nothing changed")
        }
        Reconciled::Refused(why) => format!("{id}: refused, nothing changed: {why}"),
        Reconciled::Failed(why) => format!("{id}: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::fd::OwnedFd;

    use super::*;

    #[test]
    fn a_null_or_redirected_input_is_not_a_terminal() {
        let null = File::open("/dev/null").unwrap();
        assert!(!input_is_terminal(&null));
        let file = tempfile::tempfile().unwrap();
        assert!(!input_is_terminal(&file));
        let (one, _other) = UnixStream::pair().unwrap();
        assert!(!input_is_terminal(&OwnedFd::from(one)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pseudo_terminal_is_a_terminal() {
        use std::os::fd::FromRawFd;
        use std::ptr;

        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: every pointer is to a live local or null, as openpty(3) allows; Apple's openpty
        // takes the settings and size as `*mut` and only reads them.
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                ptr::null_mut(),
                ptr::null_mut::<libc::termios>(),
                &mut size,
            )
        };
        assert_eq!(rc, 0, "openpty: {}", io::Error::last_os_error());
        // SAFETY: openpty succeeded, so both are open descriptors owned by nobody else.
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        assert!(input_is_terminal(&slave));
        drop((master, slave));
    }

    #[test]
    fn a_run_id_reads_with_or_without_its_r() {
        assert_eq!(parse_run_id("r12"), Some(RunId(12)));
        assert_eq!(parse_run_id(" 12 "), Some(RunId(12)));
        assert_eq!(parse_run_id("r"), None);
        assert_eq!(parse_run_id("r1x"), None);
    }
}
