use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use super::agent_detect::{AgentDetector, AgentSignal};
use super::da_filter::DaFilter;
use super::fanout::{Fanout, FanoutLimits, ReplayRing};
use super::shell_init;
use super::Owner;
use crate::modules::workspace::WorkspaceEnv;

const AGENT_EVENT: &str = "hylla:agent-signal";

// Flusher coalesces a short window after first-byte arrival so we send chunks,
// not single bytes. MAX_IDLE is only a safety net for missed signals.
const FLUSH_COALESCE: Duration = Duration::from_millis(4);
const FLUSH_MAX_IDLE: Duration = Duration::from_millis(50);
const READ_BUF: usize = 16 * 1024;
/// A ring of `cap` bytes replays everything written while that fits, and
/// otherwise its newest bytes up to the last one written, less at most 1 KiB
/// at the front skipped to open on a line start. At this floor that is at
/// least 15 KiB, several full screens. `REPLAY_RING_MIN` in
/// `app/src/modules/settings/replayRing.ts` must match.
pub(crate) const MIN_RELOAD_RING_BYTES: usize = 16 * 1024;
// Cap on buffered-but-not-yet-flushed bytes. On overflow we discard the
// entire pending buffer and emit an SGR-reset + notice in its place.
// Dropping a partial prefix would slice a CSI sequence in half and corrupt
// xterm's screen state. 4 MiB is ~1000 full 80x24 screens.
const MAX_PENDING: usize = 4 * 1024 * 1024;
// Hard reset (ESC c) + dim notice. Written verbatim into the stream when
// we're forced to discard backlog.
const OVERFLOW_NOTICE: &[u8] =
    b"\x1bc\x1b[2m[hylla: dropped output due to backpressure]\x1b[0m\r\n";

pub struct Session {
    // Field drop order is intentional. Rust drops fields top-to-bottom:
    //   1. `_job` — on Windows, closing the Job HANDLE fires
    //      KILL_ON_JOB_CLOSE, terminating the pwsh tree before the master
    //      pipe drops. Without this, ClosePseudoConsole in `master`'s Drop
    //      can block waiting for conhost to drain pending output, freezing
    //      the Tauri worker thread that triggered the close.
    //   2. `killer` — best-effort kill (redundant on Windows once Job
    //      closed, but harmless and required on Unix where there is no Job).
    //   3. `writer` — closes the input side of the master pipe.
    //   4. `master` — last; ClosePseudoConsole on Windows. By now the child
    //      is dead and conhost has nothing left to drain.
    #[cfg(windows)]
    _job: Option<crate::modules::proc::job::ProcessJob>,
    /// PID of the shell process. 0 means unknown; callers must skip checks when 0.
    pub shell_pid: u32,
    pub killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    pub writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pub master: Mutex<Box<dyn MasterPty + Send>>,
    // Set by the waiter once the child exits, so pty_open can reap a shell
    // that died before it was registered.
    pub(super) exited: Arc<AtomicBool>,
    /// Set when a person typed into this terminal, taken by the output
    /// reader: an agent that asks again after it is a new wait, not a repeat.
    pub(super) answered: Arc<AtomicBool>,
    /// `None` when no fanout bound is declared.
    pub fanout: Option<Arc<Fanout>>,
    pub(super) owner: Owner,
    /// The page this session's output goes to. Every delivery holds the lock
    /// across publish and send, so a reattach's replay and its first live
    /// chunk can neither overlap nor leave a gap.
    pub(super) sink: Arc<Mutex<Sink>>,
}

/// A page's two channels, plus what a reloaded page gets back. The channels
/// are `None` while no page holds the session: a reloaded page's channel ids
/// mean nothing to its successor, and a send into them queues payload for a
/// fetch nobody will make.
#[derive(Default)]
pub(crate) struct Sink {
    pub data: Option<Channel<Response>>,
    pub exit: Option<Channel<i32>>,
    /// The terminal's own replay, apart from the phone link's fanout, so a
    /// reload restores the screen whether or not a phone was ever paired.
    pub reload: Option<ReplayRing>,
}

impl Sink {
    pub(super) fn bind(&mut self, data: Channel<Response>, exit: Channel<i32>) {
        self.data = Some(data);
        self.exit = Some(exit);
    }

    /// Keeps the replay: it is what the next page gets back.
    pub(super) fn detach(&mut self) {
        self.data = None;
        self.exit = None;
    }

    /// A refused send detaches the page instead of stopping the flusher: the
    /// session keeps running, and the ring keeps its output for a reattach.
    fn send(&mut self, chunk: Vec<u8>) {
        if let Some(reload) = &mut self.reload {
            reload.push(&chunk);
        }
        let Some(data) = &self.data else { return };
        if let Err(e) = data.send(Response::new(chunk)) {
            log::debug!("pty sink detached, channel refused: {e}");
            self.data = None;
        }
    }
}

pub(super) fn lock_sink(sink: &Mutex<Sink>) -> std::sync::MutexGuard<'_, Sink> {
    sink.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Drop for Session {
    fn drop(&mut self) {
        // If the session Arc is dropped without an explicit pty_close (e.g.
        // frontend disconnected, window crashed, dev HMR), the reader/flusher
        // threads would otherwise stay alive forever holding the child. Kill
        // the child here so the reader hits EOF and the threads unwind.
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
    }
}
// Serializes ConPTY create and close: overlapping pseudoconsole lifecycle
// calls corrupt the new console so its shell never pumps output (issue #356).
#[cfg(windows)]
static CONPTY_LIFECYCLE_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn drop_session(session: Arc<Session>) {
    #[cfg(windows)]
    let _guard = CONPTY_LIFECYCLE_LOCK.lock().unwrap();
    drop(session);
}

struct ChildKillGuard {
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
}

impl ChildKillGuard {
    fn new(killer: Box<dyn ChildKiller + Send + Sync>) -> Self {
        Self {
            killer: Some(killer),
        }
    }

    fn disarm(&mut self) {
        self.killer = None;
    }
}

impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        if let Some(mut k) = self.killer.take() {
            let _ = k.kill();
        }
    }
}

fn declared_fanout(cascade: &hylla_config::Cascade) -> Result<Option<Arc<Fanout>>, String> {
    let limits = FanoutLimits::declared(cascade).map_err(|e| e.to_string())?;
    Ok(limits.map(|l| Arc::new(Fanout::new(l))))
}

/// Where a session's threads report back to the app; the spawn path needs no
/// `AppHandle` of its own, so it runs unchanged without a Tauri app.
pub(super) struct SessionHost {
    pub on_agent: Box<dyn Fn(AgentSignal) + Send>,
    /// Runs once the child has exited and its last output is delivered.
    pub on_reaped: Box<dyn FnOnce() + Send>,
}

type Pending = (Mutex<Vec<u8>>, Condvar);

// Fanout first: a viewer attaching later must find every chunk the desktop
// was handed, in the order it was handed.
fn deliver(fanout: Option<&Fanout>, chunk: Vec<u8>, sink: impl FnOnce(Vec<u8>) -> bool) -> bool {
    if let Some(fanout) = fanout {
        fanout.publish(&chunk);
    }
    sink(chunk)
}

/// Returns once `done` is set with nothing pending, or when `emit` refuses.
fn run_flusher(pending: &Pending, done: &AtomicBool, mut emit: impl FnMut(Vec<u8>) -> bool) {
    let (lock, cv) = pending;
    loop {
        {
            let mut g = lock.lock().unwrap();
            while g.is_empty() {
                if done.load(Ordering::Acquire) {
                    return;
                }
                let (next, _) = cv.wait_timeout(g, FLUSH_MAX_IDLE).unwrap();
                g = next;
            }
        }
        // Coalesce a short window so a burst flushes as one chunk.
        thread::sleep(FLUSH_COALESCE);
        let chunk = std::mem::take(&mut *lock.lock().unwrap());
        if chunk.is_empty() {
            continue;
        }
        if !emit(chunk) {
            return;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn<R: Runtime>(
    id: u32,
    app: AppHandle<R>,
    owner: Owner,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
    reload_ring_bytes: Option<usize>,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<(Arc<Session>, PtySize), String> {
    // Per spawn, so a phone-link edit reaches the next terminal opened.
    let cascade = app
        .try_state::<crate::phone_link::FanoutBounds>()
        .ok_or("phone link settings are not loaded")?
        .cascade();
    let cmd = shell_init::build_command(cwd, workspace, blocks, shell)?;
    let app_agent = app.clone();
    let host = SessionHost {
        // Emit fails only once the app is shutting down; nothing listens then.
        on_agent: Box::new(move |signal| {
            let _ = app_agent.emit(AGENT_EVENT, signal);
        }),
        on_reaped: Box::new(move || {
            if let Some(state) = app.try_state::<super::PtyState>() {
                if let Some(s) = state.take(id) {
                    drop_session(s);
                }
            }
        }),
    };
    spawn_command(
        id,
        &cascade,
        cmd,
        owner,
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        },
        host,
        reload_ring_bytes,
        on_data,
        on_exit,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_command(
    id: u32,
    cascade: &hylla_config::Cascade,
    cmd: CommandBuilder,
    owner: Owner,
    size: PtySize,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<(Arc<Session>, PtySize), String> {
    // Before the child exists, so a malformed declaration spawns nothing.
    let fanout = declared_fanout(cascade)?;
    if let Some(n) = reload_ring_bytes.filter(|&n| n < MIN_RELOAD_RING_BYTES) {
        return Err(format!(
            "{} = {n} is too small; it must be at least {MIN_RELOAD_RING_BYTES}",
            super::RELOAD_RING_KEY
        ));
    }

    #[cfg(windows)]
    let _spawn_guard = CONPTY_LIFECYCLE_LOCK.lock().unwrap();

    let pty_system = native_pty_system();
    let pair = pty_system.openpty(size).map_err(|e| e.to_string())?;

    let mut child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    drop(pair.slave);

    // Kill the child if any of the pipe setup below fails so the spawned shell
    // can't outlive an aborted pty_open.
    let mut guard = ChildKillGuard::new(child.clone_killer());
    let killer = child.clone_killer();
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(
        pair.master.take_writer().map_err(|e| e.to_string())?,
    ));
    guard.disarm();

    let shell_pid = child.process_id().unwrap_or(0);

    #[cfg(windows)]
    let job = match child.process_id() {
        Some(pid) => match crate::modules::proc::job::ProcessJob::create_for(pid) {
            Ok(j) => Some(j),
            Err(e) => {
                log::warn!("pty job-object setup failed for pid={pid}: {e}");
                None
            }
        },
        None => None,
    };

    let exited = Arc::new(AtomicBool::new(false));
    let answered = Arc::new(AtomicBool::new(false));
    let sink = Arc::new(Mutex::new(Sink {
        data: Some(on_data),
        exit: Some(on_exit),
        reload: reload_ring_bytes.map(ReplayRing::new),
    }));

    let session = Arc::new(Session {
        #[cfg(windows)]
        _job: job,
        shell_pid,
        killer: Mutex::new(killer),
        writer: writer.clone(),
        master: Mutex::new(pair.master),
        exited: exited.clone(),
        answered: answered.clone(),
        fanout: fanout.clone(),
        owner,
        sink: sink.clone(),
    });

    let pending: Arc<Pending> =
        Arc::new((Mutex::new(Vec::with_capacity(READ_BUF)), Condvar::new()));
    let done = Arc::new(AtomicBool::new(false));
    let spawn_at = Instant::now();

    let first_byte = Arc::new(AtomicBool::new(false));

    let pending_r = pending.clone();
    let writer_for_da = writer.clone();
    let SessionHost {
        on_agent,
        on_reaped,
    } = host;
    let first_byte_r = first_byte;
    let reader_thread = thread::Builder::new()
        .name("hylla-pty-reader".into())
        .spawn(move || {
            let mut buf = [0u8; READ_BUF];
            let mut filtered: Vec<u8> = Vec::with_capacity(READ_BUF);
            let mut da_filter = DaFilter::new();
            let mut agent_detect = AgentDetector::new();
            let mut dropped_bytes: u64 = 0;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if !first_byte_r.load(Ordering::Relaxed) {
                            first_byte_r.store(true, Ordering::Release);
                            log::debug!(
                                "pty first byte after {}ms",
                                spawn_at.elapsed().as_millis()
                            );
                        }
                        // Taken after the read returns: an answer that caused
                        // this output was written before it, so it is seen.
                        if answered.swap(false, Ordering::AcqRel) {
                            agent_detect.person_answered();
                        }
                        agent_detect.process(&buf[..n], |t| on_agent(t.into_signal(id)));
                        filtered.clear();
                        da_filter.process(&buf[..n], &mut filtered, |reply| {
                            if let Ok(mut w) = writer_for_da.lock() {
                                let _ = w.write_all(reply);
                            }
                        });
                        if filtered.is_empty() {
                            continue;
                        }
                        let (lock, cv) = &*pending_r;
                        let mut g = lock.lock().unwrap();
                        if g.len() + filtered.len() > MAX_PENDING {
                            dropped_bytes += g.len() as u64;
                            g.clear();
                            g.extend_from_slice(OVERFLOW_NOTICE);
                        }
                        g.extend_from_slice(&filtered);
                        cv.notify_one();
                    }
                    Err(e) => {
                        log::debug!("pty reader ended: {e}");
                        break;
                    }
                }
            }
            agent_detect.finish(|t| on_agent(t.into_signal(id)));
            pending_r.1.notify_one();
            if dropped_bytes > 0 {
                log::warn!("pty backpressure: dropped {dropped_bytes} bytes (cap {MAX_PENDING})");
            }
        })
        .expect("spawn pty reader thread");

    let sink_f = sink.clone();
    let pending_f = pending.clone();
    let done_f = done.clone();
    let fanout_f = fanout.clone();
    thread::Builder::new()
        .name("hylla-pty-flusher".into())
        .spawn(move || {
            run_flusher(&pending_f, &done_f, |chunk| {
                let mut sink = lock_sink(&sink_f);
                deliver(fanout_f.as_deref(), chunk, |chunk| {
                    sink.send(chunk);
                    true
                })
            });
        })
        .expect("spawn pty flusher thread");

    let sink_e = sink;
    let pending_e = pending;
    let done_e = done;
    let fanout_e = fanout;
    let exited_w = exited;
    thread::Builder::new()
        .name("hylla-pty-waiter".into())
        .spawn(move || {
            let code = match child.wait() {
                Ok(status) => status.exit_code() as i32,
                Err(e) => {
                    log::warn!("pty child wait failed: {e}");
                    -1
                }
            };
            exited_w.store(true, Ordering::Release);
            // Wait for the reader to hit EOF before taking a final snapshot of
            // `pending`, so the last line of output never races the Exit event.
            #[cfg(windows)]
            {
                let deadline = Instant::now() + Duration::from_millis(50);
                while Instant::now() < deadline && !reader_thread.is_finished() {
                    thread::sleep(Duration::from_millis(5));
                }
            }
            #[cfg(not(windows))]
            if let Err(e) = reader_thread.join() {
                log::error!("pty reader thread panicked: {e:?}");
            }
            let (lock, cv) = &*pending_e;
            {
                let mut sink = lock_sink(&sink_e);
                let tail = std::mem::take(&mut *lock.lock().unwrap());
                if !tail.is_empty() {
                    deliver(fanout_e.as_deref(), tail, |tail| {
                        sink.send(tail);
                        true
                    });
                }
                done_e.store(true, Ordering::Release);
                cv.notify_all();
                if let Some(exit) = &sink.exit {
                    if let Err(e) = exit.send(code) {
                        log::debug!("pty exit send failed (channel closed): {e}");
                    }
                }
            }
            on_reaped();
        })
        .expect("spawn pty waiter thread");

    Ok((session, size))
}

#[cfg(test)]
mod ring_tests {
    use super::*;

    #[test]
    fn reload_ring_keeps_the_newest_bytes_of_a_burst_larger_than_itself() {
        let mut sink = Sink {
            reload: Some(ReplayRing::new(MIN_RELOAD_RING_BYTES)),
            ..Sink::default()
        };
        sink.send(b"before".to_vec());
        let line = b"\x1b[32mok\x1b[0m build step \xe2\x9c\x93\n";
        let big: Vec<u8> = line.iter().copied().cycle().take(MAX_PENDING).collect();
        sink.send(big.clone());
        let prompt = b"\x1b[1;32m~\x1b[0m $ ";
        sink.send(prompt.to_vec());
        let got = sink.reload.as_ref().expect("ring").snapshot();
        assert!(got.truncated);
        assert!(!got.bytes.is_empty() && got.bytes.len() <= MIN_RELOAD_RING_BYTES);
        assert!([&big[..], &prompt[..]].concat().ends_with(&got.bytes));
        assert!(got.bytes.starts_with(b"\x1b[32mok"), "cut at a line start");
        assert!(MIN_RELOAD_RING_BYTES - got.bytes.len() < line.len());
    }

    #[test]
    fn reload_ring_replays_match_the_model_after_every_send() {
        use super::super::fanout::model;
        let mut rng = model::Seeded::new(0x5EED_0002);
        for cap in [MIN_RELOAD_RING_BYTES, 32 * 1024, 1024 * 1024] {
            for lf in model::LF_DENSITIES {
                let mut sink = Sink {
                    reload: Some(ReplayRing::new(cap)),
                    ..Sink::default()
                };
                let mut written = Vec::new();
                let pushes = if cap >= 1024 * 1024 { 6 } else { 14 };
                for step in 0..pushes {
                    let len = rng.chunk_len(cap);
                    let chunk = rng.bytes(len, lf);
                    written.extend_from_slice(&chunk);
                    sink.send(chunk);
                    let at = format!("cap {cap} lf 1/{lf} step {step}");
                    let got = sink.reload.as_ref().expect("ring").snapshot();
                    model::assert_bounds(&got, &written, cap, &at);
                    assert_eq!(got, model::replay(&written, cap), "{at}");
                }
            }
        }
    }

    #[test]
    fn reload_ring_at_the_default_size_looks_for_a_line_start_in_the_first_kib() {
        use super::super::fanout::model;
        let cap = 1024 * 1024;
        for lf in [1023, 1024] {
            let mut sink = Sink {
                reload: Some(ReplayRing::new(cap)),
                ..Sink::default()
            };
            let mut burst = vec![b'x'; cap];
            burst[lf] = b'\n';
            sink.send(b"older".to_vec());
            sink.send(burst.clone());
            let got = sink.reload.as_ref().expect("ring").snapshot();
            let want = if lf == 1023 {
                &burst[1024..]
            } else {
                &burst[..]
            };
            assert_eq!(got.bytes, want, "lf at {lf}");
            assert_eq!(got, model::replay(&[&b"older"[..], &burst].concat(), cap));
        }
    }

    /// The settings page refuses what the desktop would refuse at spawn only
    /// while both sides agree on the floor.
    #[test]
    fn ts_replay_ring_min_matches_the_rust_floor() {
        let src = include_str!("../../../../src/modules/settings/replayRing.ts");
        let expr = src
            .lines()
            .find_map(|l| l.strip_prefix("export const REPLAY_RING_MIN ="))
            .expect("REPLAY_RING_MIN declared in replayRing.ts");
        let value: usize = expr
            .trim()
            .trim_end_matches(';')
            .split('*')
            .map(|f| f.trim().parse::<usize>().expect("an integer product"))
            .product();
        assert_eq!(value, MIN_RELOAD_RING_BYTES);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use portable_pty::CommandBuilder;

    #[test]
    fn drop_kills_child_process() {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size).expect("openpty");

        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg("sleep 30");
        let mut child = pair.slave.spawn_command(cmd).expect("spawn");
        drop(pair.slave);

        let killer = child.clone_killer();
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));

        let session = Arc::new(Session {
            shell_pid: child.process_id().unwrap_or(0),
            killer: Mutex::new(killer),
            writer,
            master: Mutex::new(pair.master),
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            owner: Owner::Desktop,
            sink: Default::default(),
        });

        assert!(
            child.try_wait().unwrap().is_none(),
            "child must be alive before drop",
        );

        drop(session);

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut exited = false;
        while Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                exited = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(exited, "child still running 2s after Session drop");
    }

    #[test]
    fn drop_session_succeeds_after_child_already_exited() {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size).expect("openpty");

        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg("exit 0");
        let mut child = pair.slave.spawn_command(cmd).expect("spawn");
        drop(pair.slave);
        let _ = child.wait();

        let killer = child.clone_killer();
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));

        let session = Arc::new(Session {
            shell_pid: 0,
            killer: Mutex::new(killer),
            writer,
            master: Mutex::new(pair.master),
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            owner: Owner::Desktop,
            sink: Default::default(),
        });

        drop_session(session);
    }

    use super::super::fanout::{Delivery, Replay, Subscriber};

    /// Through the production spawn: the flusher the desktop reads from must
    /// publish into the very fanout the session hands a viewer.
    #[test]
    fn spawned_session_output_reaches_a_fanout_subscriber() {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(hylla_config::Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "1048576"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "256"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        let desktop = Arc::new(Mutex::new(Vec::new()));
        let into = desktop.clone();
        let on_data = Channel::<Response>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        let on_exit = Channel::<i32>::new(|_| Ok(()));
        let host = SessionHost {
            on_agent: Box::new(|_| {}),
            on_reaped: Box::new(|| {}),
        };
        let (session, _) = spawn_command(
            7001,
            &cascade,
            CommandBuilder::new("/bin/cat"),
            Owner::Desktop,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            on_data,
            on_exit,
        )
        .expect("spawn");
        let (replay, mut sub) = session
            .fanout
            .as_ref()
            .expect("a declared fanout on the spawned session")
            .attach();

        session
            .writer
            .lock()
            .unwrap()
            .write_all(b"fanout-probe\n")
            .expect("write");
        wait_until("desktop echo", || {
            occurrences(&desktop.lock().unwrap(), b"fanout-probe") >= 2
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let events = rt.block_on(async {
            let mut events = Vec::new();
            while let Ok(Some(event)) =
                tokio::time::timeout(Duration::from_millis(300), sub.recv()).await
            {
                events.push(event);
            }
            events
        });
        let viewer = rendered(&replay, &events);
        let desktop = desktop.lock().unwrap().clone();
        drop(session);

        assert_eq!(
            (occurrences(&viewer, b"fanout-probe"), viewer == desktop),
            (2, true),
            "viewer {:?}\ndesktop {:?}",
            String::from_utf8_lossy(&viewer),
            String::from_utf8_lossy(&desktop)
        );
    }

    /// Each approval prompt in one agent turn is its own wait. The person
    /// answering the first one, from the desktop or the phone, is what tells
    /// the second apart from a repeat of the first.
    #[test]
    fn an_answered_wait_then_a_new_one_reads_as_working_in_between() {
        let signals = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let into = signals.clone();
        let host = SessionHost {
            on_agent: Box::new(move |s| into.lock().unwrap().push(s.kind)),
            on_reaped: Box::new(|| {}),
        };
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg(
            "m='\\033]777;notify;Hylla;attention\\007'; \
             printf \"$m\"; printf \"$m\"; read _; printf \"$m\"; sleep 5",
        );
        let (session, _) = spawn_command(
            7002,
            &hylla_config::Cascade::new(),
            cmd,
            Owner::Desktop,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            Channel::<Response>::new(|_| Ok(())),
            Channel::<i32>::new(|_| Ok(())),
        )
        .expect("spawn");

        wait_until("the first two marks", || signals.lock().unwrap().len() >= 3);
        super::super::write_input(&session, b"y\r", true).expect("answer");
        wait_until("the mark after the answer", || {
            signals.lock().unwrap().len() >= 5
        });
        drop(session);

        assert_eq!(
            signals.lock().unwrap()[..5],
            ["started", "attention", "attention", "working", "attention"]
        );
    }

    fn rendered(initial: &Replay, events: &[Delivery]) -> Vec<u8> {
        let mut screen = initial.bytes.clone();
        for event in events {
            match event {
                Delivery::Output(chunk) => screen.extend_from_slice(chunk),
                Delivery::Resync(replay) => screen = replay.bytes.clone(),
            }
        }
        screen
    }

    fn occurrences(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    async fn collect(mut sub: Subscriber) -> Vec<Delivery> {
        let mut events = Vec::new();
        while let Some(event) = sub.recv().await {
            events.push(event);
        }
        events
    }

    #[test]
    fn fanout_real_pty_every_subscriber_renders_exactly_the_desktop_bytes() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("runtime");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let mut child = pair
            .slave
            .spawn_command(CommandBuilder::new("/bin/cat"))
            .expect("spawn");
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().expect("reader");
        let mut writer = pair.master.take_writer().expect("writer");

        let pending: Arc<Pending> = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let done = Arc::new(AtomicBool::new(false));
        let (pending_r, done_r) = (pending.clone(), done.clone());
        let reader_thread = thread::spawn(move || {
            let mut buf = [0u8; READ_BUF];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                let (lock, cv) = &*pending_r;
                lock.lock().unwrap().extend_from_slice(&buf[..n]);
                cv.notify_one();
            }
            done_r.store(true, Ordering::Release);
            pending_r.1.notify_all();
        });

        // Two broadcast slots against a dozen chunks: an idle subscriber must lag.
        let fanout = Arc::new(Fanout::new(FanoutLimits {
            ring_bytes: 1 << 20,
            broadcast_chunks: 2,
        }));
        let (replay_a, sub_a) = fanout.attach();
        let (replay_l, mut sub_l) = fanout.attach();
        let a_task = rt.spawn(collect(sub_a));

        let sink = Arc::new(Mutex::new(Vec::new()));
        let (sink_f, fanout_f, pending_f, done_f) =
            (sink.clone(), fanout.clone(), pending.clone(), done.clone());
        let flusher = thread::spawn(move || {
            run_flusher(&pending_f, &done_f, |chunk| {
                deliver(Some(&fanout_f), chunk, |chunk| {
                    sink_f.lock().unwrap().extend_from_slice(&chunk);
                    true
                })
            });
        });

        let mut midstream = None;
        for i in 0..12 {
            let line = format!("alpha{i}\n");
            writer.write_all(line.as_bytes()).expect("write");
            writer.flush().expect("flush");
            // Line-discipline echo plus cat's own copy.
            wait_until(&line, || {
                occurrences(&sink.lock().unwrap(), line.trim_end().as_bytes()) >= 2
            });
            if i == 5 {
                let (replay_b, sub_b) = fanout.attach();
                midstream = Some((replay_b, rt.spawn(collect(sub_b))));
            }
        }
        let (replay_b, b_task) = midstream.expect("mid-stream attach");

        let mut l_events = rt.block_on(async {
            let mut events = Vec::new();
            while let Ok(Some(event)) =
                tokio::time::timeout(Duration::from_millis(300), sub_l.recv()).await
            {
                events.push(event);
            }
            events
        });
        let l_resynced = l_events
            .iter()
            .any(|e| matches!(e, Delivery::Resync(r) if !r.truncated));
        let l_caught_up = rendered(&replay_l, &l_events) == *sink.lock().unwrap();

        writer.write_all(b"\x04").expect("eof");
        writer.flush().expect("flush");
        reader_thread.join().expect("reader");
        flusher.join().expect("flusher");
        drop(fanout);
        let _ = child.wait();

        l_events.extend(rt.block_on(collect(sub_l)));
        let a_events = rt.block_on(a_task).expect("a");
        let b_events = rt.block_on(b_task).expect("b");
        let sink = sink.lock().unwrap().clone();

        let chunk_x = a_events.iter().find_map(|e| match e {
            Delivery::Output(c) if occurrences(c, b"alpha11") > 0 => Some(c.clone()),
            _ => None,
        });
        let x_in_both = chunk_x.is_some_and(|x| b_events.contains(&Delivery::Output(x)));
        let b_midstream = !replay_b.truncated
            && !replay_b.bytes.is_empty()
            && replay_b.bytes.len() < sink.len()
            && sink.starts_with(&replay_b.bytes);

        assert_eq!(
            (
                rendered(&replay_a, &a_events) == sink,
                rendered(&replay_b, &b_events) == sink,
                b_midstream,
                x_in_both,
                l_resynced,
                l_caught_up,
                rendered(&replay_l, &l_events) == sink,
            ),
            (true, true, true, true, true, true, true),
            "sink {} bytes; a {:?}; b replay {} bytes, events {}; l events {:?}",
            sink.len(),
            a_events.len(),
            replay_b.bytes.len(),
            b_events.len(),
            l_events
                .iter()
                .map(|e| match e {
                    Delivery::Output(c) => format!("out{}", c.len()),
                    Delivery::Resync(r) => format!("resync{}", r.bytes.len()),
                })
                .collect::<Vec<_>>(),
        );
    }
}
