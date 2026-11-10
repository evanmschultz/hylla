//! Shared driving surface for the integration tests that spawn the real
//! `hylla serve` binary over stdio.
//!
//! Every wait here is decided by the CHILD'S LIVENESS WHERE LIVENESS CAN DECIDE
//! IT: the answer arriving, or a child that EXITED and so can never send it.
//! Those arms exist because these tests spawn a real binary under whatever load
//! the rest of the suite imposes, and a wall-clock deadline gets MORE unfair as
//! the machine gets busier — it fails a healthy-but-slow start and it makes a
//! dead child wait the deadline out before saying so.
//!
//! An ALIVE-BUT-SILENT child emits no liveness signal at all, so that one case
//! is bounded by [`response_ceiling`] — a declared fixed backstop, overridable
//! via [`CEILING_ENV`] precisely because no clock is fair here.
//!
//! The exit arm drains what is still in flight before judging, since exit closes
//! the pipe without joining the reader: one `LIVENESS_SLICE` in
//! [`ServeIo::wait_for_stderr`], a final `try_recv` in
//! [`ServeIo::recv_response`].

use std::io::{BufRead, BufReader, Write};
use std::process::Child;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long one `recv` waits before re-asking whether `hylla serve` is still
/// alive. Short enough that a dead child is reported promptly, long enough
/// that the poll costs nothing.
const LIVENESS_SLICE: Duration = Duration::from_millis(250);

/// Env var overriding [`response_ceiling`] on a machine slower than the one
/// the default was measured against.
pub const CEILING_ENV: &str = "HYLLA_TEST_SERVE_RESPONSE_CEILING_SECS";

/// Absolute ceiling on ONE response, guarding only against a child that is
/// alive but permanently wedged — liveness is the real oracle, so this is a
/// backstop rather than a threshold to tune.
///
/// WHY 30 s: `.config/nextest.toml:19` sets
/// `slow-timeout = { period = "45s", terminate-after = 2 }`, so this project's
/// own runner SIGKILLs the test at 90 s; a ceiling at or above that is a
/// backstop that can never fire, since nextest would kill the process first
/// and report an anonymous timeout instead of the named diagnosis below. 30 s
/// clears the worst response observed on this probe (9.94 s under deliberate
/// parallel cargo load) by 3×, and still leaves the earlier calls of a
/// multi-call test room to finish inside the 90 s kill.
pub fn response_ceiling() -> Duration {
    let Ok(raw) = std::env::var(CEILING_ENV) else {
        return Duration::from_secs(30);
    };
    let secs: u64 = raw
        .parse()
        .unwrap_or_else(|e| panic!("{CEILING_ENV}={raw:?} is not a second count: {e}"));
    // A zero ceiling cannot express "no backstop": the wait is sliced, so it
    // would silently round UP to one LIVENESS_SLICE and then report that slice
    // as the ceiling. Refuse the declaration instead of honouring a value the
    // mechanism cannot hold.
    assert!(
        secs > 0,
        "{CEILING_ENV}=0 is not a ceiling: the wait polls in {LIVENESS_SLICE:?} slices, so 0 \
         cannot be honoured. Declare a positive second count, or unset the variable."
    );
    Duration::from_secs(secs)
}

/// Writes one JSON-RPC message as a single newline-delimited line — the
/// framing `rmcp`'s `transport-io` stdio transport uses (verified by
/// `serve_stdout_purity.rs`'s own line-oriented stdout assertions).
pub fn send_line(stdin: &mut impl Write, msg: &Value) {
    let line = serde_json::to_string(msg).expect("serialize JSON-RPC message");
    writeln!(stdin, "{line}").expect("write JSON-RPC line to hylla serve's stdin");
    stdin.flush().expect("flush stdin");
}

/// Reads one newline-terminated chunk, rendering undecodable bytes LOSSILY.
///
/// Decoding per line rather than iterating `BufRead::lines` is what keeps the
/// drain alive: `lines` surfaces invalid UTF-8 as an `Err`, and a reader that
/// stops there loses every LATER line and stops emptying the pipe, which at
/// 64 KiB wedges the child the drain exists to keep talking. `None` is the end
/// of the drain — EOF, or an I/O error on a pipe that has nothing more to give.
fn read_lossy_line(reader: &mut impl BufRead, raw: &mut Vec<u8>) -> Option<String> {
    raw.clear();
    match reader.read_until(b'\n', raw) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(
            String::from_utf8_lossy(raw)
                .trim_end_matches('\n')
                .trim_end_matches('\r')
                .to_string(),
        ),
    }
}

/// Owns the two reader threads draining a spawned `hylla serve`'s stdout and
/// stderr.
///
/// Both pipes are drained, not merely piped: an undrained stderr pipe fills at
/// 64 KiB and BLOCKS the child, which then presents as "alive but silent" —
/// the one failure mode with no useful diagnosis. Draining it also means a
/// child that dies with a reason gets to say the reason, since the tail is
/// attached to every panic below.
pub struct ServeIo {
    rx: Receiver<String>,
    stderr: Arc<Mutex<String>>,
    stdout_reader: JoinHandle<()>,
    stderr_reader: JoinHandle<()>,
}

impl ServeIo {
    /// Takes the child's stdout and stderr and starts draining both.
    pub fn attach(child: &mut Child) -> Self {
        let stdout = child.stdout.take().expect("child stdout");
        let stderr = child.stderr.take().expect("child stderr");

        let (tx, rx) = mpsc::channel::<String>();
        let stdout_reader = std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut raw = Vec::new();
            while let Some(line) = read_lossy_line(&mut reader, &mut raw) {
                if line.trim().is_empty() {
                    continue;
                }
                if tx.send(line).is_err() {
                    break;
                }
            }
        });

        let sink = Arc::new(Mutex::new(String::new()));
        let sink_for_thread = Arc::clone(&sink);
        // Per LINE, never `read_to_end`: reading to EOF publishes nothing until
        // the child closes fd 2, so the one arm that has no other diagnosis —
        // a child ALIVE but wedged — would print an empty stderr precisely
        // because the child is still running.
        let stderr_reader = std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut raw = Vec::new();
            while let Some(line) = read_lossy_line(&mut reader, &mut raw) {
                let mut sink = sink_for_thread.lock().expect("stderr sink");
                sink.push_str(&line);
                sink.push('\n');
            }
        });

        Self {
            rx,
            stderr: sink,
            stdout_reader,
            stderr_reader,
        }
    }

    /// The newline-terminated stderr lines the reader thread has been
    /// scheduled to observe, rendered for a panic message; undecodable bytes
    /// appear lossily rather than ending the drain.
    ///
    /// BOUND: a trailing partial line is held in the reader's buffer until its
    /// newline arrives or the pipe closes, so while the child is alive that
    /// line is NOT visible here.
    pub fn stderr_so_far(&self) -> String {
        let seen = self.stderr.lock().expect("stderr sink");
        if seen.trim().is_empty() {
            "<empty>".to_string()
        } else {
            seen.trim_end().to_string()
        }
    }

    /// Waits until the stderr sink holds `needle`, bounded by the CHILD'S OWN
    /// LIVENESS.
    ///
    /// WHY: a test that reads the sink at some wall-clock moment asserts on the
    /// SCHEDULER, not on the drain — a busy machine that has not yet run the
    /// child's write fails it exactly like a regression. A child that EXITED
    /// without ever writing the needle can never write it, so that is the only
    /// verdict a clock is not needed for. [`response_ceiling`] is an outermost
    /// backstop against a live child that never speaks, never the oracle.
    // Each test binary compiles this module on its own, so a helper only one of
    // them needs is genuinely dead in the others.
    #[allow(dead_code)]
    pub fn wait_for_stderr(&self, child: &mut Child, needle: &str) {
        let started = Instant::now();
        let ceiling = response_ceiling();
        loop {
            if self.stderr_so_far().contains(needle) {
                return;
            }
            if let Some(status) = child.try_wait().expect("poll child") {
                // Exit closes the pipe but does not JOIN the reader: the last
                // lines may still be in flight, so give the drain one slice
                // before calling the needle absent.
                std::thread::sleep(LIVENESS_SLICE);
                assert!(
                    self.stderr_so_far().contains(needle),
                    "child exited ({status:?}) without ever writing {needle:?} to stderr\n\
                     --- child stderr ---\n{}",
                    self.stderr_so_far()
                );
                return;
            }
            assert!(
                started.elapsed() < ceiling,
                "child stayed alive but never wrote {needle:?} to stderr within {ceiling:?} \
                 (raise {CEILING_ENV} if this machine is genuinely slower)\n\
                 --- child stderr ---\n{}",
                self.stderr_so_far()
            );
            std::thread::sleep(LIVENESS_SLICE);
        }
    }

    /// Waits for one JSON-RPC response line, bounded by the CHILD'S OWN
    /// LIVENESS: every slice that yields nothing re-asks whether `hylla serve`
    /// is still running, so a binary that dies (or never binds, closing
    /// stdout) fails in milliseconds instead of riding out a deadline, while a
    /// slow-but-live startup is not punished for the machine being busy.
    #[allow(dead_code)]
    pub fn recv_response(&self, child: &mut Child, ceiling: Duration) -> Value {
        let line = self.recv_line(child, ceiling);
        serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("response line is not valid JSON: {line:?}: {e}"))
    }

    /// [`Self::recv_response`], as the line the child wrote, with its line end
    /// removed: only a measure of what crossed the pipe needs the bytes.
    #[allow(dead_code)]
    pub fn recv_line(&self, child: &mut Child, ceiling: Duration) -> String {
        let started = Instant::now();
        loop {
            match self.rx.recv_timeout(LIVENESS_SLICE) {
                Ok(line) => return line,
                // Reader thread ended: the child closed stdout without answering.
                Err(RecvTimeoutError::Disconnected) => panic!(
                    "hylla serve's stdout closed without answering (exit status: {:?})\n\
                     --- child stderr ---\n{}",
                    child.try_wait().expect("poll hylla serve"),
                    self.stderr_so_far()
                ),
                Err(RecvTimeoutError::Timeout) => {
                    // Drain BEFORE judging the exit: a child that answered and
                    // exited inside one slice leaves its line in flight while
                    // `try_wait` already reports the exit, and reporting that
                    // as "exited without answering" is a false RED naming the
                    // wrong cause.
                    if let Ok(line) = self.rx.try_recv() {
                        return line;
                    }
                    if let Some(status) = child.try_wait().expect("poll hylla serve") {
                        panic!(
                            "hylla serve exited ({status:?}) without answering\n\
                             --- child stderr ---\n{}",
                            self.stderr_so_far()
                        );
                    }
                    assert!(
                        started.elapsed() < ceiling,
                        "hylla serve stayed alive but produced no response within {ceiling:?} \
                         (raise {CEILING_ENV} if this machine is genuinely slower)\n\
                         --- child stderr ---\n{}",
                        self.stderr_so_far()
                    );
                }
            }
        }
    }

    /// Receives within one caller-declared deadline across all response and event lines.
    #[allow(dead_code)]
    pub fn recv_until(&self, child: &mut Child, deadline: Instant) -> Result<Value, String> {
        loop {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return Err("harness bound expired".to_owned());
            };
            match self.rx.recv_timeout(left.min(LIVENESS_SLICE)) {
                Ok(line) => {
                    return serde_json::from_str(&line)
                        .map_err(|error| format!("invalid JSON-RPC line: {error}: {line:?}"));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("serve stdout closed: {:?}", child.try_wait()));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                        return Err(format!("serve exited before response: {status}"));
                    }
                }
            }
        }
    }

    /// Every stdout line not yet received, read to the end of the pipe. Call
    /// only once the child has exited: it blocks until stdout closes.
    #[allow(dead_code)]
    pub fn remaining_after_exit(&self) -> Vec<Value> {
        self.rx
            .iter()
            .map(|line| {
                serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("stdout line is not valid JSON: {line:?}: {e}"))
            })
            .collect()
    }

    /// Whether both drains have reached EOF without waiting for either pipe.
    #[allow(dead_code)]
    pub fn drains_finished(&self) -> bool {
        self.stdout_reader.is_finished() && self.stderr_reader.is_finished()
    }

    /// Joins the drains before returning the complete stderr evidence.
    #[allow(dead_code)]
    pub fn join_with_stderr(self) -> String {
        self.stdout_reader
            .join()
            .expect("stdout reader thread panicked");
        self.stderr_reader
            .join()
            .expect("stderr reader thread panicked");
        self.stderr.lock().expect("stderr sink").clone()
    }

    /// Joins both reader threads, surfacing a panic in either.
    #[allow(dead_code)]
    pub fn join(self) {
        self.stdout_reader
            .join()
            .expect("stdout reader thread panicked");
        self.stderr_reader
            .join()
            .expect("stderr reader thread panicked");
    }
}
