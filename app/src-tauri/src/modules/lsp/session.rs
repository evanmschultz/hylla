use std::io::{self, Read, Write};
use std::process::{ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use shared_child::SharedChild;
use tauri::ipc::{Channel, Response};
use tauri::Manager;

use super::framing::{encode_frame, FrameDecoder};

const READ_BUF: usize = 32 * 1024;
const STDERR_LINE_CAP: usize = 512;
const STDERR_TAIL_LINES: usize = 8;
const MEM_POLL_INTERVAL: Duration = Duration::from_secs(30);
// Workspace loading transiently peaks far above steady state; only police
// steady state.
const MEM_STARTUP_GRACE: Duration = Duration::from_secs(120);
const DEFAULT_MAX_RSS_MB: u64 = 4096;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LspExit {
    pub code: Option<i32>,
    pub stderr_tail: String,
    pub reason: Option<String>,
}

#[cfg(unix)]
type GroupSignal = fn(libc::pid_t, libc::c_int) -> libc::c_int;

#[cfg(unix)]
fn signal_group(pgid: libc::pid_t, signal: libc::c_int) -> libc::c_int {
    // SAFETY: kill(2) takes plain integers and touches no memory of ours.
    unsafe { libc::kill(-pgid, signal) }
}

// Blocks until the child `pid` has exited, and leaves it un-reaped. A child
// that only stopped or continued is still alive and is not an exit: macOS's
// `waitid` returns for those too, so the wait is the exit-only one and the
// exit is then read back before anything acts on it.
#[cfg(unix)]
fn wait_exit_noreap(pid: u32) -> io::Result<()> {
    hylla_sessions::wait_exited(pid)?;
    if exited_unreaped(pid) {
        Ok(())
    } else {
        Err(io::Error::other(
            "the wait returned but no exit can be read",
        ))
    }
}

// True when the child `pid` has ended (exited, or was killed by a signal) and
// is not yet reaped. A stopped or continued child reads as false.
#[cfg(unix)]
fn exited_unreaped(pid: u32) -> bool {
    // SAFETY: siginfo_t is plain data, so all zeroes is a valid value.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid siginfo_t that waitid only writes into.
    let ret = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        )
    };
    ret == 0
        && info.si_signo == libc::SIGCHLD
        && [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED].contains(&info.si_code)
}

/// The server process, and whether it has been reaped.
///
/// The server leads its own process group, so the group id is its pid. That
/// id is ours only while the leader is an un-reaped child of ours. After the
/// reap the number can go to a new process, and a group signal could kill a
/// stranger's group. So the reap and every group signal take one lock, and no
/// group signal follows the reap. All reaps of the leader go through `wait`.
struct Leader {
    child: Arc<SharedChild>,
    pid: u32,
    reaped: Mutex<bool>,
    #[cfg(unix)]
    signal_group: GroupSignal,
}

impl Leader {
    fn new(child: Arc<SharedChild>) -> Self {
        let pid = child.id();
        Self {
            child,
            pid,
            reaped: Mutex::new(false),
            #[cfg(unix)]
            signal_group,
        }
    }

    fn lock_reaped(&self) -> MutexGuard<'_, bool> {
        // A bool cannot be left half-written, so a poisoned lock is still valid.
        self.reaped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Kills the leader and, on Unix, its group. Does nothing once the leader
    /// is reaped.
    fn kill(&self) {
        let reaped = self.lock_reaped();
        if *reaped {
            return;
        }
        #[cfg(unix)]
        {
            let _ = (self.signal_group)(self.pid as libc::pid_t, libc::SIGKILL);
        }
        let _ = self.child.kill();
    }

    /// Waits for the leader to exit, kills what is left of its group while
    /// the exited leader still holds the group id, then reaps the leader.
    #[cfg(unix)]
    fn wait(&self) -> io::Result<ExitStatus> {
        let exited = wait_exit_noreap(self.pid);
        let mut reaped = self.lock_reaped();
        if let Err(e) = exited {
            // We cannot tell whether we still hold the group id: send nothing.
            log::warn!("lsp pid={} exit wait failed: {e}", self.pid);
            *reaped = true;
            drop(reaped);
            return self.child.wait();
        }
        if !*reaped {
            let _ = (self.signal_group)(self.pid as libc::pid_t, libc::SIGKILL);
        }
        *reaped = true;
        // The leader has exited, so this reap returns at once, under the lock.
        let status = self.child.wait();
        drop(reaped);
        status
    }

    /// Sends `signal` to the leader alone, under the lock the reap takes, so
    /// it reaches this child or, once reaped, nobody. False when reaped.
    #[cfg(all(test, unix))]
    fn signal_held_leader(&self, signal: libc::c_int) -> bool {
        let reaped = self.lock_reaped();
        if *reaped {
            return false;
        }
        // SAFETY: kill(2) takes plain integers. The lock is held and the
        // leader is not reaped, so the pid is this child's.
        unsafe { libc::kill(self.pid as libc::pid_t, signal) == 0 }
    }

    /// Waits for the leader to exit and reaps it. The open process handle
    /// keeps the pid ours, so this waits without the lock and `kill` never
    /// blocks behind it.
    #[cfg(windows)]
    fn wait(&self) -> io::Result<ExitStatus> {
        let status = self.child.wait();
        *self.lock_reaped() = true;
        status
    }
}

pub struct LspSession {
    #[cfg(windows)]
    _job: Option<crate::modules::proc::job::ProcessJob>,
    leader: Arc<Leader>,
    stdin: Mutex<Option<ChildStdin>>,
    pub(super) exited: Arc<AtomicBool>,
}

impl LspSession {
    // A frame is built before its first byte is written, and nothing after that
    // panics, so a poisoned pipe still holds whole frames. Recovering keeps
    // `kill`, and so `Drop`, from panicking.
    fn lock_stdin(&self) -> MutexGuard<'_, Option<ChildStdin>> {
        self.stdin.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn write_message(&self, payload: &str) -> Result<(), String> {
        let mut guard = self.lock_stdin();
        let stdin = guard.as_mut().ok_or("lsp session stdin closed")?;
        stdin
            .write_all(&encode_frame(payload))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("lsp write failed: {e}"))
    }

    // Servers fork helpers (cargo check, rustc, proc-macro hosts); killing
    // only the leader leaves them burning CPU. Unix: signal the process
    // group while the leader is held. Windows: the Job Object covers the tree.
    pub fn kill(&self) {
        *self.lock_stdin() = None;
        self.leader.kill();
    }
}

impl Drop for LspSession {
    fn drop(&mut self) {
        self.kill();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn(
    id: u32,
    app: tauri::AppHandle,
    binary: &std::path::Path,
    args: &[String],
    extra_env: &std::collections::HashMap<String, String>,
    root: &std::path::Path,
    max_rss_mb: Option<u64>,
    on_message: Channel<Response>,
    on_exit: Channel<LspExit>,
) -> Result<Arc<LspSession>, String> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .current_dir(root)
        .envs(super::env::server_env_overlay())
        .envs(extra_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::modules::proc::hide_console(&mut cmd);
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }

    let child = Arc::new(
        SharedChild::spawn(&mut cmd)
            .map_err(|e| format!("lsp spawn failed for {}: {e}", binary.display()))?,
    );
    let kill_on_fail = || {
        let _ = child.kill();
    };
    let stdin = child.take_stdin().ok_or_else(|| {
        kill_on_fail();
        "lsp: no stdin pipe".to_string()
    })?;
    let mut stdout = child.take_stdout().ok_or_else(|| {
        kill_on_fail();
        "lsp: no stdout pipe".to_string()
    })?;
    let mut stderr = child.take_stderr().ok_or_else(|| {
        kill_on_fail();
        "lsp: no stderr pipe".to_string()
    })?;

    #[cfg(windows)]
    let job = match crate::modules::proc::job::ProcessJob::create_for(child.id()) {
        Ok(j) => Some(j),
        Err(e) => {
            log::warn!("lsp job-object setup failed for pid={}: {e}", child.id());
            None
        }
    };

    let leader = Arc::new(Leader::new(child));
    let exited = Arc::new(AtomicBool::new(false));
    let session = Arc::new(LspSession {
        #[cfg(windows)]
        _job: job,
        leader: leader.clone(),
        stdin: Mutex::new(Some(stdin)),
        exited: exited.clone(),
    });

    let session_reader = session.clone();
    let reader_thread = thread::Builder::new()
        .name(format!("hylla-lsp-reader-{id}"))
        .spawn(move || {
            let mut decoder = FrameDecoder::default();
            let mut buf = [0u8; READ_BUF];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => match decoder.push(&buf[..n]) {
                        Ok(messages) => {
                            for msg in messages {
                                if on_message.send(Response::new(msg.into_bytes())).is_err() {
                                    log::info!("lsp id={id}: channel closed; killing server");
                                    session_reader.kill();
                                    return;
                                }
                            }
                        }
                        Err(e) => {
                            log::error!("lsp id={id}: {e}; killing server");
                            session_reader.kill();
                            return;
                        }
                    },
                    Err(e) => {
                        log::debug!("lsp id={id} stdout ended: {e}");
                        break;
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;

    let stderr_tail: Arc<Mutex<std::collections::VecDeque<String>>> =
        Arc::new(Mutex::new(std::collections::VecDeque::new()));
    let stderr_tail_w = stderr_tail.clone();
    thread::Builder::new()
        .name(format!("hylla-lsp-stderr-{id}"))
        .spawn(move || {
            let mut buf = [0u8; 4096];
            let mut line: Vec<u8> = Vec::new();
            let push_line = |line: &mut Vec<u8>| {
                if line.is_empty() {
                    return;
                }
                let text = String::from_utf8_lossy(line).into_owned();
                log::debug!("lsp id={id} stderr: {text}");
                let mut tail = stderr_tail_w.lock().unwrap();
                if tail.len() >= STDERR_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(text);
                line.clear();
            };
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for &b in &buf[..n] {
                    if b == b'\n' {
                        push_line(&mut line);
                    } else if line.len() < STDERR_LINE_CAP {
                        line.push(b);
                    }
                }
            }
            push_line(&mut line);
        })
        .map_err(|e| e.to_string())?;

    let kill_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    {
        let cap_mb = max_rss_mb.unwrap_or(DEFAULT_MAX_RSS_MB);
        let pid = leader.pid;
        let session_w = session.clone();
        let exited_m = exited.clone();
        let reason_w = kill_reason.clone();
        thread::Builder::new()
            .name(format!("hylla-lsp-memwatch-{id}"))
            .spawn(move || {
                let grace_deadline = Instant::now() + MEM_STARTUP_GRACE;
                while Instant::now() < grace_deadline {
                    if exited_m.load(Ordering::Acquire) {
                        return;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
                loop {
                    if exited_m.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(rss) = super::rss::rss_bytes(pid) {
                        let rss_mb = rss / (1024 * 1024);
                        if rss_mb > cap_mb {
                            log::warn!(
                                "lsp id={id} rss {rss_mb} MB over budget {cap_mb} MB; killing"
                            );
                            *reason_w.lock().unwrap() = Some(format!(
                                "Killed after exceeding the {cap_mb} MB memory budget ({rss_mb} MB resident)."
                            ));
                            session_w.kill();
                            return;
                        }
                    }
                    thread::sleep(MEM_POLL_INTERVAL);
                }
            })
            .map_err(|e| e.to_string())?;
    }

    let leader_waiter = leader;
    let exited_w = exited;
    thread::Builder::new()
        .name(format!("hylla-lsp-waiter-{id}"))
        .spawn(move || {
            let code = match leader_waiter.wait() {
                Ok(status) => status.code(),
                Err(e) => {
                    log::warn!("lsp id={id} wait failed: {e}");
                    None
                }
            };
            exited_w.store(true, Ordering::Release);
            // Bounded, not join: a grandchild inheriting stdout keeps the
            // pipe open past child exit and would hang us.
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline && !reader_thread.is_finished() {
                thread::sleep(Duration::from_millis(10));
            }
            if let Some(state) = app.try_state::<super::LspState>() {
                state.take(id);
            }
            log::info!("lsp id={id} exited code={code:?}");
            let tail: Vec<String> = stderr_tail.lock().unwrap().iter().cloned().collect();
            let exit = LspExit {
                code,
                stderr_tail: tail.join("\n"),
                reason: kill_reason.lock().unwrap().take(),
            };
            if on_exit.send(exit).is_err() {
                log::debug!("lsp id={id} exit send failed (channel closed)");
            }
        })
        .map_err(|e| e.to_string())?;

    Ok(session)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    fn session_with(leader: Leader, stdin: Option<ChildStdin>) -> LspSession {
        LspSession {
            leader: Arc::new(leader),
            stdin: Mutex::new(stdin),
            exited: Arc::new(AtomicBool::new(false)),
        }
    }

    fn dummy_session(child: Arc<SharedChild>, stdin: Option<ChildStdin>) -> LspSession {
        session_with(Leader::new(child), stdin)
    }

    fn assert_gone_within(pid: libc::pid_t, limit: Duration, what: &str) {
        let deadline = Instant::now() + limit;
        // SAFETY: signal 0 sends nothing; it only checks that the pid exists.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(Instant::now() < deadline, "{what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn is_unreaped_zombie(pid: libc::pid_t) -> bool {
        exited_unreaped(pid as u32)
    }

    static AFTER_REAP_SIGNALS: AtomicUsize = AtomicUsize::new(0);

    fn count_after_reap_signal(_pgid: libc::pid_t, _signal: libc::c_int) -> libc::c_int {
        AFTER_REAP_SIGNALS.fetch_add(1, Ordering::SeqCst);
        0
    }

    /// Once the leader is reaped, neither `kill` nor `Drop` signals its group.
    /// Catches: a `kill` that signals the group without checking that the
    /// leader is still held, which can kill a stranger's group after pid reuse.
    #[test]
    fn kill_after_reap_sends_no_group_signal() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "exit 0"]).stdin(Stdio::null());
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let leader = Leader {
            signal_group: count_after_reap_signal,
            ..Leader::new(child)
        };
        let session = session_with(leader, None);

        session.leader.wait().expect("wait");
        let at_reap = AFTER_REAP_SIGNALS.load(Ordering::SeqCst);
        session.kill();
        drop(session);

        assert_eq!(
            AFTER_REAP_SIGNALS.load(Ordering::SeqCst),
            at_reap,
            "group signalled after the leader was reaped"
        );
    }

    static EXIT_SIGNALS: AtomicUsize = AtomicUsize::new(0);
    static EXIT_SIGNALS_HELD: AtomicUsize = AtomicUsize::new(0);

    fn record_exit_signal(pgid: libc::pid_t, signal: libc::c_int) -> libc::c_int {
        EXIT_SIGNALS.fetch_add(1, Ordering::SeqCst);
        if is_unreaped_zombie(pgid) {
            EXIT_SIGNALS_HELD.fetch_add(1, Ordering::SeqCst);
        }
        signal_group(pgid, signal)
    }

    /// When the leader exits by itself, `wait` kills the helper left in its
    /// group, with one group signal sent while the exited leader is not yet
    /// reaped.
    /// Catches: a waiter that reaps first and signals the group later, or
    /// never, which leaves helpers running or signals a group we no longer hold.
    #[test]
    fn leader_exit_kills_group_before_reap() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30 >/dev/null 2>&1 & echo $!"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .process_group(0);
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let mut stdout = child.take_stdout();
        let leader = Leader {
            signal_group: record_exit_signal,
            ..Leader::new(child)
        };
        let session = session_with(leader, None);

        let mut out = String::new();
        stdout
            .as_mut()
            .expect("stdout")
            .read_to_string(&mut out)
            .expect("read helper pid");
        let helper: libc::pid_t = out.trim().parse().expect("pid");

        session.leader.wait().expect("wait");
        assert_gone_within(helper, Duration::from_secs(2), "helper outlived its leader");
        drop(session);

        assert_eq!(EXIT_SIGNALS.load(Ordering::SeqCst), 1, "group signals sent");
        assert_eq!(
            EXIT_SIGNALS_HELD.load(Ordering::SeqCst),
            1,
            "group signals sent while the leader was held"
        );
    }

    static STOPPED_SIGNALS: AtomicUsize = AtomicUsize::new(0);

    fn count_stopped_signal(pgid: libc::pid_t, signal: libc::c_int) -> libc::c_int {
        STOPPED_SIGNALS.fetch_add(1, Ordering::SeqCst);
        signal_group(pgid, signal)
    }

    /// A server that is stopped and continued is alive: `wait` neither returns
    /// nor signals its group until it really ends.
    /// Catches: a wait that takes any child event for an exit, as macOS's
    /// `waitid` reports a stop or a continue, and kills a live server's group.
    #[test]
    fn a_stopped_and_continued_leader_is_not_taken_for_exited() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30").stdin(Stdio::null()).process_group(0);
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let pid = child.id() as libc::pid_t;
        let leader = Leader {
            signal_group: count_stopped_signal,
            ..Leader::new(child)
        };
        let session = Arc::new(session_with(leader, None));
        // Ends the server however the test ends, through the session's own
        // locked kill, so the waiter thread is never left behind a live one.
        struct EndOnDrop(Arc<LspSession>);
        impl Drop for EndOnDrop {
            fn drop(&mut self) {
                self.0.kill();
            }
        }
        let _end = EndOnDrop(session.clone());
        let returned = Arc::new(AtomicBool::new(false));
        let waiter = {
            let (session, returned) = (session.clone(), returned.clone());
            thread::spawn(move || {
                let status = session.leader.wait();
                returned.store(true, Ordering::SeqCst);
                status
            })
        };

        for signal in [libc::SIGSTOP, libc::SIGCONT] {
            assert!(
                session.leader.signal_held_leader(signal),
                "signal {signal} could not be sent: the server was already reaped"
            );
            // No event can show that nothing happened: the wait is given this
            // long to wrongly return.
            thread::sleep(Duration::from_millis(300));
            assert!(
                !returned.load(Ordering::SeqCst),
                "the wait returned after signal {signal} to a live server"
            );
            assert_eq!(
                STOPPED_SIGNALS.load(Ordering::SeqCst),
                0,
                "the group was signalled after signal {signal} to a live server"
            );
            assert!(!exited_unreaped(pid as u32), "a live server read as exited");
        }

        session.kill();
        waiter.join().expect("the waiter").expect("wait");
        assert!(returned.load(Ordering::SeqCst));
    }

    #[test]
    fn drop_kills_child() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30"]).stdin(Stdio::piped());
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let stdin = child.take_stdin();
        let session = dummy_session(child.clone(), stdin);

        assert!(child.try_wait().expect("try_wait").is_none());
        drop(session);

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if child.try_wait().expect("try_wait").is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "child alive 2s after drop");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// `kill` on a live session ends the leader and the helper in its group.
    /// Catches: a `kill` that signals only the leader, or that skips the group
    /// while the leader is still held.
    #[test]
    fn kill_takes_down_process_group() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30 & echo $!; wait"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0);
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let stdin = child.take_stdin();
        let mut stdout = child.take_stdout();
        let session = dummy_session(child, stdin);

        let mut buf = [0u8; 32];
        let n = stdout
            .as_mut()
            .expect("stdout")
            .read(&mut buf)
            .expect("read grandchild pid");
        let grandchild: libc::pid_t = String::from_utf8_lossy(&buf[..n])
            .trim()
            .parse()
            .expect("pid");

        session.kill();
        session.leader.wait().expect("wait");
        assert_gone_within(
            grandchild,
            Duration::from_secs(2),
            "grandchild survived group kill",
        );
    }

    /// A panic while the stdin lock is held leaves `kill` and `Drop` working.
    /// Catches: an unwrap left on the stdin lock, which panics in `Drop` and,
    /// during an unwind, aborts the process.
    #[test]
    fn kill_and_drop_survive_a_poisoned_stdin_lock() {
        let mut cmd = Command::new("/bin/cat");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let stdin = child.take_stdin();
        let session = dummy_session(child, stdin);

        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = session.stdin.lock().expect("a fresh lock");
            panic!("a panic while the stdin lock is held");
        }));
        assert!(poisoned.is_err() && session.stdin.is_poisoned());

        session.kill();
        assert!(session.write_message("{}").is_err());
        session.leader.wait().expect("wait");
        drop(session);
    }

    /// After `kill`, writes fail instead of reaching a dead server.
    /// Catches: a `kill` that leaves the stdin pipe open.
    #[test]
    fn write_after_kill_errors() {
        let mut cmd = Command::new("/bin/cat");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
        let stdin = child.take_stdin();
        let session = dummy_session(child, stdin);

        session.kill();
        assert!(session.write_message("{}").is_err());
        session.leader.wait().expect("wait");
    }
}
