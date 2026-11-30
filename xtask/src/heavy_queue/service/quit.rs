//! The two ways the operator stops the service: quit with drain, and force quit.
//!
//! A drain admits and starts nothing new. Every new submit and operator job is denied with
//! [`QUIT_DRAINING`], and each queued run, and a job that waits to start, ends cancelled with that
//! text at once, with its ended notice: a restart cancels a queued run anyway, so its requester
//! is told now and sends it again once the service is back. Each run and job already started goes
//! on to its own end, recorded as any end, and the service stops once the last one has ended and
//! every end line under way is sent. Meanwhile an operator's acts over the socket still work.
//!
//! A force quit drains too, and ends what was started through the paths a stop of one run takes:
//! the runner's cancel for an ordinary run ([`Shared::stop_run`]), and the job's own stop with its
//! SIGKILL armed ([`Shared::stop_job_armed`]). Each sends one SIGTERM under its own identity
//! checks, then one SIGKILL after the grace. Nothing here signals a process, and nothing a
//! restart left is touched. A run or job still starting is asked as soon as it can be, once. A
//! stop the runner refuses while the run is live is asked again, [`FORCE_ASKS`] times at most. A
//! run so ended records [`QUIT_FORCED`]. What has not ended [`FORCE_WAIT`] after the last stop
//! asked is named and left to the next start, which finds it live. While the operator job has not
//! recorded its end the wait is longer by what its thread waits after its program's end
//! ([`Shared::job_end_wait`]), so a stopped job's end is recorded before the service stops.
//!
//! The end of the console's input, an input or an output that fails, and a signal's flag all
//! drain; only the typed and confirmed `quit force` forces. A closed terminal therefore never
//! stops a started run. `quit force` begins the drain before it asks for its confirmation, so
//! nothing is admitted while the prompt waits; not confirmed, the drain goes on as a plain quit.
//!
//! A stop signal that comes while a drain or a force is under way ends the wait at once, audited
//! as `quit-signal-again`, and forces nothing: each started run is left running, keeps its slot
//! and is found live by the next start. So a second Ctrl-C, or a terminal closed during a long
//! run, still ends the service.

use std::io::BufRead;
use std::sync::atomic::AtomicI32;

use super::console::{Actor, input_is_terminal};
use super::operator_act::Acted;
use super::*;
use crate::heavy_queue::command_runner::RUN_KILL_GRACE;
use crate::heavy_queue::fixture_runner as fixture;
use crate::heavy_queue::operator_job::OUTPUT_DRAIN;

/// The denial of a submit or an operator job while the service drains, and the end reason of
/// each run the drain ended before it started. A key names its run for good, so the same key
/// would only give the ended run back.
pub(super) const QUIT_DRAINING: &str = "the run service is draining for a restart: it admits and \
     starts nothing new; send this again under a new key once it is back";
/// The end reason of an ordinary run the runner cancelled for a force quit.
pub(super) const QUIT_FORCED: &str = "stopped by the operator's force quit of the run service";
/// How long a force quit waits, after the last stop it asked, for what it stopped to end: the
/// grace before the one SIGKILL, the runner's wait for the output's end, and a margin. The
/// operator job's end adds [`Shared::job_end_wait`].
const FORCE_WAIT: Duration =
    Duration::from_secs(RUN_KILL_GRACE.as_secs() + fixture::EOF_BOUND.as_secs() + 5);
/// How many times a force quit asks the stop of one run whose runner refuses it, so a refusal
/// that lasts fills no audit.
const FORCE_ASKS: u8 = 3;
/// How long the stop waits for end lines still being sent.
const END_LINES_WAIT: Duration = Duration::from_secs(5);

/// Whether the service serves, drains or forces its stop.
pub(super) enum Quit {
    Serving,
    Draining,
    /// The runs and the job a stop was asked for and not refused, when the last one was asked,
    /// and how many times each run's runner refused the stop.
    Forcing {
        asked: BTreeSet<RunId>,
        asked_at: Instant,
        refused: BTreeMap<RunId, u8>,
    },
}

impl Quit {
    pub(super) fn serving(&self) -> bool {
        matches!(self, Quit::Serving)
    }

    /// Whether the force quit asked for run `id`'s stop, and its runner did not refuse.
    pub(super) fn forced(&self, id: RunId) -> bool {
        matches!(self, Quit::Forcing { asked, .. } if asked.contains(&id))
    }
}

impl Shared {
    /// Begins the drain for `why`, unless one has begun. See [`Shared::begin_drain_locked`].
    pub(super) fn begin_drain(&self, why: &str) -> bool {
        self.begin_drain_locked(&mut self.lock(), why)
    }

    /// Begins the drain: ends every queued run and a job that waits to start with
    /// [`QUIT_DRAINING`], and audits it once with what it ended and what it waits for. False when
    /// a drain or a force had already begun. Under the service's lock, so no submit is admitted
    /// between the drain's start and the queue's end.
    fn begin_drain_locked(&self, inner: &mut Inner, why: &str) -> bool {
        if !inner.quit.serving() {
            return false;
        }
        inner.quit = Quit::Draining;
        inner.hold = None;
        let mut cancelled = Vec::new();
        while let Some(id) = inner.pop_head() {
            let held = admitting_claim(inner, id, "the service began to drain");
            self.cancel_queued(inner, id, QUIT_DRAINING, held);
            cancelled.push(id.to_string());
        }
        if let Some(id) = operator::pending_job(inner) {
            self.cancel_pending(inner, id, QUIT_DRAINING, "quit-drain");
            cancelled.push(id.to_string());
        }
        let waits: Vec<String> = self
            .drain_waits(inner)
            .iter()
            .map(RunId::to_string)
            .collect();
        self.audit.write(
            "quit-drain",
            json!({ "reason": why, "cancelled": cancelled, "waits": waits }),
        );
        self.changed.notify_all();
        true
    }

    /// The runs and the job this service started that have not ended, the job until its thread
    /// has recorded its end, and a start under way.
    fn drain_waits(&self, inner: &Inner) -> Vec<RunId> {
        let mut waits = inner.live.clone();
        waits.extend(inner.job_thread);
        waits.extend(in_flight(self));
        waits.into_iter().collect()
    }

    /// Each of `waits` with its holder and state, or the operator job it runs.
    fn quit_waits_text(inner: &Inner, waits: &[RunId]) -> String {
        let named: Vec<String> = waits
            .iter()
            .map(|id| {
                let job = inner.operator.as_ref().filter(|active| active.id == *id);
                match (job, inner.store.meta(*id)) {
                    (Some(active), _) => format!("{id} (operator job {})", active.job),
                    (None, Ok(Some(meta))) => format!("{id} ({}, {})", meta.holder, meta.state),
                    (None, _) => id.to_string(),
                }
            })
            .collect();
        named.join(", ")
    }

    /// What a force quit's wait adds while the operator job has not recorded its end. Once the
    /// job's program has ended, its thread waits [`OUTPUT_DRAIN`] for its output's end, then the
    /// job's declared marker wait for its marker to go, and only then records the end. A job the
    /// service no longer names waits the longest any job declares.
    fn job_end_wait(&self, inner: &Inner) -> Duration {
        let Some(id) = inner.job_thread else {
            return Duration::ZERO;
        };
        let jobs = &self.config.operator_jobs;
        let declared = inner
            .operator
            .as_ref()
            .filter(|active| active.id == id)
            .and_then(|active| jobs.get(&active.job))
            .map(|job| job.marker_wait_secs);
        let marker_wait = declared
            .or_else(|| jobs.values().map(|job| job.marker_wait_secs).max())
            .unwrap_or(0);
        OUTPUT_DRAIN + Duration::from_secs(marker_wait)
    }

    /// What the stop waits for now, as the console and the serving thread show it.
    pub(super) fn quit_line(&self) -> String {
        let inner = self.lock();
        let waits = self.drain_waits(&inner);
        Self::quit_waits_line(&inner, &waits, FORCE_WAIT + self.job_end_wait(&inner))
    }

    /// The line for `waits`, with `bound` as the wait a force quit gives them.
    fn quit_waits_line(inner: &Inner, waits: &[RunId], bound: Duration) -> String {
        if waits.is_empty() {
            return "draining: nothing this service started still runs; it stops now".to_string();
        }
        let named = Self::quit_waits_text(inner, waits);
        match inner.quit {
            Quit::Forcing { .. } => format!(
                "forcing: waits for {named}, at most {}s after the last stop asked",
                bound.as_secs()
            ),
            _ => format!(
                "draining: waits for {named}; quit force at this console stops them now, as an \
                 operator's stop-run or stop-job does one"
            ),
        }
    }

    /// What a force quit would stop now, for the console to show before it asks again; none when
    /// nothing this service started still runs.
    pub(super) fn force_preview(&self) -> Option<String> {
        let inner = self.lock();
        let waits = self.drain_waits(&inner);
        (!waits.is_empty()).then(|| {
            format!(
                "quit force stops {} now: an ordinary run through its runner's cancel, an \
                 operator job through its own stop, each by one SIGTERM and one SIGKILL at most \
                 {}s later",
                Self::quit_waits_text(&inner, &waits),
                RUN_KILL_GRACE.as_secs()
            )
        })
    }

    /// Force quit: drains, then asks the stop of every run and job this service started, and
    /// gives one line for each asked. Audited once, naming what it found started.
    pub(super) fn force_quit(&self) -> Vec<String> {
        {
            let mut guard = self.lock();
            let inner = &mut *guard;
            self.begin_drain_locked(inner, "the operator's force quit");
            if !matches!(inner.quit, Quit::Forcing { .. }) {
                inner.quit = Quit::Forcing {
                    asked: BTreeSet::new(),
                    asked_at: Instant::now(),
                    refused: BTreeMap::new(),
                };
                let waits: Vec<String> = self
                    .drain_waits(inner)
                    .iter()
                    .map(RunId::to_string)
                    .collect();
                self.audit.write("quit-force", json!({ "waits": waits }));
            }
            self.changed.notify_all();
        }
        self.force_pass()
    }

    /// One pass of a force quit: asks the stop of each running ordinary run, and of the job whose
    /// program has started, that it has not asked yet, and gives one line for each. A run an
    /// operator's `stop-run` already asked for is left to that act. A run whose runner refuses the
    /// stop is asked again on a later pass ([`Shared::force_refused`]). Nothing while not forcing.
    fn force_pass(&self) -> Vec<String> {
        self.force_pass_with(|id| self.stop_run(id, Actor::Console))
    }

    /// [`Self::force_pass`], with `stop` as the stop of one ordinary run, so a test can act
    /// between the pass's look and the stop.
    pub(super) fn force_pass_with(&self, stop: impl Fn(RunId) -> (Acted, String)) -> Vec<String> {
        let (runs, job) = {
            let mut guard = self.lock();
            let inner = &mut *guard;
            let Quit::Forcing { asked, refused, .. } = &inner.quit else {
                return Vec::new();
            };
            let job = inner
                .job_control
                .as_ref()
                .map(|(id, _)| *id)
                .filter(|id| !asked.contains(id));
            let runs: Vec<RunId> = inner
                .live
                .iter()
                .copied()
                .filter(|id| Some(*id) != job && !asked.contains(id))
                .filter(|id| refused.get(id).is_none_or(|times| *times < FORCE_ASKS))
                .filter(|id| !inner.run_stops.contains_key(id))
                .filter(|id| {
                    matches!(inner.store.meta(*id), Ok(Some(meta)) if meta.state == State::Running)
                })
                .collect();
            if let Quit::Forcing {
                asked, asked_at, ..
            } = &mut inner.quit
                && (job.is_some() || !runs.is_empty())
            {
                asked.extend(runs.iter().copied().chain(job));
                *asked_at = Instant::now();
            }
            (runs, job)
        };
        let mut lines = Vec::new();
        for id in runs {
            let (acted, line) = stop(id);
            match acted {
                Acted::Refused => self.force_refused(id),
                // An operator's stop-run came first, between the look and this stop: its end is
                // that act's, not the force quit's.
                Acted::Already => self.force_not_asked(id),
                Acted::Changed => {}
            }
            lines.push(line);
        }
        if let Some(id) = job {
            let stopped = self.stop_job_armed(id, Actor::Console, true);
            lines.push(operator::stop_line(id, &stopped));
        }
        lines
    }

    /// Notes that the stop of run `id` was refused, so nothing was asked of its runner: an end
    /// that comes later is not recorded as the force quit's, and a run still live is asked again
    /// on the next pass, [`FORCE_ASKS`] times at most.
    fn force_refused(&self, id: RunId) {
        if let Quit::Forcing { asked, refused, .. } = &mut self.lock().quit {
            asked.remove(&id);
            let times = refused.entry(id).or_default();
            *times = times.saturating_add(1);
        }
    }

    /// Notes that run `id` was not asked by the force quit, since an operator's stop had asked it
    /// first, so its end is not recorded as the force quit's.
    fn force_not_asked(&self, id: RunId) {
        if let Quit::Forcing { asked, .. } = &mut self.lock().quit {
            asked.remove(&id);
        }
    }

    /// Reads the operator's input to its end, then drains: the console at a terminal, and any
    /// other input unread, since no script drives the console. An input or an output that fails
    /// drains too, and is the error returned.
    fn operate(
        &self,
        mut input: impl BufRead,
        output: &mut impl Write,
        terminal: bool,
    ) -> io::Result<()> {
        let read = self.console(&mut input, output, terminal).and_then(|()| {
            if terminal {
                return Ok(());
            }
            io::copy(&mut input, &mut io::sink()).map(drop)
        });
        self.begin_drain(match &read {
            Ok(()) => "the operator's input ended",
            Err(_) => "the console's input or output failed",
        });
        read
    }
}

impl Service {
    /// Serves until the operator's stop is complete, and returns what the input came to and the
    /// runs a force quit left running. The console reads this process's standard input on a
    /// thread of its own, so a drain goes on with no input, and `signal` is read on every tick: a
    /// signal number stored there begins a drain, or ends the wait once one has begun. The serving process calls it once
    /// [`super::start`] returns, and stops the service when it returns. The console's thread may
    /// still be in a command then; a reconcile cut off is finished by the next one.
    pub fn until_stopped_on_stdin(&self, signal: &AtomicI32) -> (io::Result<()>, Vec<RunId>) {
        let shared = Arc::clone(&self.shared);
        let console = thread::Builder::new()
            .name("heavy-console".into())
            .spawn(move || {
                let operated = panic::catch_unwind(AssertUnwindSafe(|| {
                    let stdin = io::stdin();
                    let terminal = input_is_terminal(&stdin);
                    shared.operate(stdin.lock(), &mut io::stdout(), terminal)
                }));
                operated.unwrap_or_else(|_| {
                    shared.begin_drain("the console panicked");
                    Err(io::Error::other("the console panicked"))
                })
            });
        let console = match console {
            Ok(console) => console,
            Err(e) => {
                self.shared
                    .begin_drain("the console's thread did not start");
                return (Err(e), self.until_quit(&mut io::stdout(), signal));
            }
        };
        let left = self.until_quit(&mut io::stdout(), signal);
        // A console still reading has failed at nothing.
        let read = if console.is_finished() {
            console
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("the console panicked")))
        } else {
            Ok(())
        };
        (read, left)
    }

    /// [`Self::until_stopped_on_stdin`] on `input` and `output`, read on the calling thread, with
    /// no signal: the input is read to its end, which drains, then the drain is waited for. At a
    /// terminal the console reads it; an input that is not a terminal drives no console. An input
    /// that cannot be read is an error, so `heavy serve` exits non-zero.
    #[cfg(test)]
    pub(crate) fn until_stopped(
        &self,
        input: impl BufRead,
        output: &mut impl Write,
        terminal: bool,
    ) -> io::Result<()> {
        let read = self.shared.operate(input, output, terminal);
        self.until_quit(output, &AtomicI32::new(0));
        read
    }

    /// Blocks until a drain is complete or a force quit's wait has passed, and returns the runs
    /// still going then: none after a drain. It shows on `out` what it waits for, each time that
    /// changes. See [`Self::until_quit_within`].
    pub(crate) fn until_quit(&self, out: &mut impl Write, signal: &AtomicI32) -> Vec<RunId> {
        self.until_quit_within(out, signal, FORCE_WAIT)
    }

    /// [`Self::until_quit`], with `force_wait` in place of [`FORCE_WAIT`]; the operator job's end
    /// still adds [`Shared::job_end_wait`]. A signal that comes once a drain or a force has
    /// begun ends the wait at once and forces nothing: what still runs is returned, left to the
    /// next start. The stop is decided by the
    /// service's state alone: a line `out` refuses is dropped. An end line a waiter still sends is
    /// waited for, within [`END_LINES_WAIT`], so the requester of the last run reads its end.
    pub(super) fn until_quit_within(
        &self,
        out: &mut impl Write,
        signal: &AtomicI32,
        force_wait: Duration,
    ) -> Vec<RunId> {
        let shared = &self.shared;
        let mut shown = None;
        let (left, bound, again) = loop {
            let signalled = signal.swap(0, Ordering::SeqCst);
            if signalled != 0 && !shared.begin_drain(&format!("signal {signalled}")) {
                let inner = shared.lock();
                let waits = shared.drain_waits(&inner);
                let left: Vec<String> = waits.iter().map(RunId::to_string).collect();
                shared.audit.write(
                    "quit-signal-again",
                    json!({ "signal": signalled, "left": left }),
                );
                let bound = force_wait + shared.job_end_wait(&inner);
                break (waits, bound, Some(signalled));
            }
            // Each look, so a run or job that was still starting is asked once it can be.
            for line in shared.force_pass() {
                let _ = writeln!(out, "{line}");
            }
            let inner = shared.lock();
            let bound = force_wait + shared.job_end_wait(&inner);
            let limit = match &inner.quit {
                Quit::Serving => None,
                Quit::Draining => Some(None),
                Quit::Forcing { asked_at, .. } => Some(asked_at.checked_add(bound)),
            };
            let now = Instant::now();
            let mut wait = TICK;
            if let Some(until) = limit {
                let waits = shared.drain_waits(&inner);
                if waits.is_empty() || until.is_some_and(|until| now >= until) {
                    break (waits, bound, None);
                }
                let line = Shared::quit_waits_line(&inner, &waits, bound);
                if shown.as_ref() != Some(&line) {
                    // Written with the lock let go, then looked at again before any wait.
                    drop(inner);
                    let _ = writeln!(out, "{line}");
                    shown = Some(line);
                    continue;
                }
                if let Some(until) = until {
                    wait = wait.min(until.saturating_duration_since(now));
                }
            }
            drop(
                shared
                    .changed
                    .wait_timeout(inner, wait)
                    .unwrap_or_else(|e| e.into_inner()),
            );
        };
        let until = Instant::now() + END_LINES_WAIT;
        let mut inner = shared.lock();
        // A waiter on a run left running has no end to send.
        while inner.sending > 0 || (left.is_empty() && inner.waiters > 0) {
            let now = Instant::now();
            if now >= until {
                break;
            }
            inner = shared
                .changed
                .wait_timeout(inner, until - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        if !left.is_empty() {
            let named = Shared::quit_waits_text(&inner, &left);
            drop(inner);
            let _ = match again {
                Some(signalled) => writeln!(
                    out,
                    "signal {signalled} again: stops now and forces nothing; {named} left \
                     running, each kept for the next start"
                ),
                None => writeln!(
                    out,
                    "forcing: {named} did not end within {}s of the last stop asked; left running",
                    bound.as_secs()
                ),
            };
        }
        left
    }
}
