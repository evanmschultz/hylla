//! A newer daemon taking every session over from an older one: the real
//! binary, real shells on real PTYs. Nothing a shell printed may be lost or
//! repeated, no shell may die, an attached client follows on its own, and a
//! handover that fails anywhere leaves the old daemon serving everything.
//! macOS only: it is the one system that tells a non-parent a shell's exit
//! status, which a handover needs.

#![cfg(target_os = "macos")]

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::client::{Reader, Writer};
use hylla_sessions::proto::{self, AttachOnly, Dismiss, Hello, Refused, Tag};
use hylla_sessions::{
    Client, ClientError, Event, Handover, Listed, Open, PROTOCOL, dismiss, identify, list,
};

use hylla_test_support::daemon_fixture::{directory as socket_dir, stage};

use crate::common::{REAPED_AFTER_EXIT, alive, left, reaped_within};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
const FAULT_ENV: &str = "HYLLA_SESSIONS_TEST_IMPORT_FAULT";
/// The test fault that tells a daemon this test placed a lifetime channel.
const LIFETIME: &str = "fixture-lifetime";
/// The descriptor a daemon finds its end of the lifetime channel on.
const LIFETIME_FD: RawFd = 4;

/// Held by every spawn in this file, from making a lifetime channel to the
/// spawn of the daemon it is placed in. Each end is marked close-on-exec only
/// after it is made, and a child another test forked in between would keep a
/// channel open after its daemons ended.
static SPAWNING: Mutex<()> = Mutex::new(());

fn spawning() -> MutexGuard<'static, ()> {
    SPAWNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A daemon this test started, tied to the test by its lifetime channel: the
/// daemon, and every daemon a handover starts from it, holds the other end
/// and exits by itself once this end closes.
struct Daemon {
    child: Child,
    /// The test's end. Nothing else holds it, and nothing is written on it.
    lifetime: UnixStream,
}

impl Daemon {
    fn start(socket: &Path, fault: Option<&str>) -> Self {
        Self::start_with(socket, fault, "2000")
    }

    /// With its log, and the log of any daemon it starts, written to `log`.
    fn start_logged(socket: &Path, fault: Option<&str>, log: &Path) -> Self {
        let log = std::fs::File::create(log).expect("the log file");
        Self::spawn(
            &socket_daemon(socket),
            socket,
            fault,
            "2000",
            Stdio::from(log),
        )
    }

    /// With `open_timeout_ms` as the bound on a connection's request.
    fn start_with(socket: &Path, fault: Option<&str>, open_timeout_ms: &str) -> Self {
        Self::spawn(
            &socket_daemon(socket),
            socket,
            fault,
            open_timeout_ms,
            Stdio::inherit(),
        )
    }

    fn spawn(
        exe: &str,
        socket: &Path,
        fault: Option<&str>,
        open_timeout_ms: &str,
        stderr: Stdio,
    ) -> Self {
        let mut cmd = Command::new(exe);
        cmd.args(["serve", "--socket"])
            .arg(socket)
            .args([
                "--client-write-timeout-ms",
                "2000",
                "--open-timeout-ms",
                open_timeout_ms,
                "--input-timeout-ms",
                "2000",
            ])
            .stdin(Stdio::null())
            .stderr(stderr);
        let faults = fault.map_or_else(|| LIFETIME.to_owned(), |f| format!("{LIFETIME},{f}"));
        cmd.env(FAULT_ENV, faults);
        let (child, lifetime) = spawn_with_lifetime(&mut cmd);
        // Built first, so a failure below still ends the daemon.
        let daemon = Self { child, lifetime };
        daemon.ready_within(STARTING, "the daemon never took its lifetime channel");
        let deadline = Instant::now() + STARTING;
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    /// Waits for the byte a daemon that this one started writes once it holds
    /// the lifetime channel too.
    fn took_by_successor(&self) {
        self.ready_within(EXITING, "no new daemon took the lifetime channel");
    }

    /// Reads one ready byte within `limit`. Only a daemon that took the
    /// channel writes the byte 1. A failed exec can write its error code on
    /// the channel instead, when std's error pipe landed on the channel's
    /// descriptor, and that code never starts with the byte 1.
    fn ready_within(&self, limit: Duration, why: &str) {
        // Refused only once every holder of the other end has gone; the read
        // below then ends at once.
        let _ = self.lifetime.set_read_timeout(Some(limit));
        let mut ready = [0u8; 1];
        if let Err(e) = (&self.lifetime).read_exact(&mut ready) {
            panic!("{why}: {e}");
        }
        assert_eq!(ready, [1], "{why}: it wrote {ready:?}");
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The exit status once the process has gone, within `limit`.
    fn gone_within(&mut self, limit: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits out the exit a handover that worked makes this daemon take,
    /// so nothing kills it while it is still writing on its way out.
    fn handed_over(&mut self) {
        let status = self.gone_within(EXITING);
        exited_by_itself(self.pid(), status);
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // First, even for a daemon already reaped: a new daemon a handover
        // started from it may outlive it, and ends only when this end closes.
        // A short step, set while the other end may still be open: macOS
        // refuses a timeout on a socket whose peer has gone. Every error is
        // ignored, because a panic here, while a failed test unwinds, would
        // abort.
        let _ = self
            .lifetime
            .set_read_timeout(Some(Duration::from_millis(100)));
        let _ = self.lifetime.shutdown(Shutdown::Write);
        if !drained(&self.lifetime, EXITING) {
            let line = format!(
                "a daemon of pid {}'s fixture still held its lifetime channel after {EXITING:?}\n",
                self.pid()
            );
            let _ = std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes());
        }
        // Exited and reaped: its pid may already be another process's.
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        // Its own handle. Already gone is fine; a kill that fails otherwise
        // leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads `stream` until the end of the file, within `limit`. The end comes
/// once every process that held the other end has closed it.
fn drained(stream: &UnixStream, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    let mut reader = stream;
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        match reader.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) => {}
            Err(_) => return false,
        }
    }
    false
}

/// Spawns `cmd` with one end of a new lifetime channel on [`LIFETIME_FD`],
/// and hands back the child and the other end. This process keeps no copy of
/// the daemon's end.
fn spawn_with_lifetime(cmd: &mut Command) -> (Child, UnixStream) {
    let _spawning = spawning();
    let (ours, theirs) = UnixStream::pair().expect("the lifetime channel");
    close_on_exec(&ours);
    close_on_exec(&theirs);
    let theirs_fd = theirs.as_raw_fd();
    // SAFETY: runs in the forked child before exec and calls only dup2 and
    // fcntl, both async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if theirs_fd == LIFETIME_FD {
                let flags = libc::fcntl(LIFETIME_FD, libc::F_GETFD);
                if flags == -1
                    || libc::fcntl(LIFETIME_FD, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
            } else if libc::dup2(theirs_fd, LIFETIME_FD) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd.spawn().expect("spawn hylla-sessions");
    drop(theirs);
    (child, ours)
}

fn close_on_exec(fd: &impl AsRawFd) {
    // SAFETY: fcntl on a descriptor this function borrows.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
    // SAFETY: as above.
    let set = flags != -1
        && unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, flags | libc::FD_CLOEXEC) } != -1;
    assert!(set, "close-on-exec: {}", std::io::Error::last_os_error());
}

/// Runs a program that only lists or counts, spawned under [`SPAWNING`] so it
/// inherits no lifetime channel, and hands back what it printed.
fn listing(cmd: &mut Command) -> std::io::Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = {
        let _spawning = spawning();
        cmd.spawn()?
    };
    child.wait_with_output()
}

/// A process this test started and no fixture may end. It ends only through
/// its own handle, when it drops.
struct Owned(Child);

impl Owned {
    /// A process that does nothing for a minute, to show a fixture's end
    /// leaves every other process alone.
    fn control() -> Self {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _spawning = spawning();
        Self(cmd.spawn().expect("the control process"))
    }

    fn still_runs(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // Its own handle. Already gone is fine.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// How long a daemon that handed over has to finish its own exit.
const EXITING: Duration = Duration::from_secs(10);

/// How long a new daemon has to take its lifetime channel and listen.
const STARTING: Duration = Duration::from_secs(10);

/// A daemon that handed over ends by its own `exit(0)`. A kill instead, or
/// one landing while it exits, cuts off what it writes on its way out.
fn exited_by_itself(pid: u32, status: Option<std::process::ExitStatus>) {
    let status =
        status.unwrap_or_else(|| panic!("pid {pid} still ran {EXITING:?} after handing over"));
    assert_eq!(
        status.code(),
        Some(0),
        "pid {pid} did not exit by itself after handing over: {status}"
    );
}

/// A daemon a handover started, watched only. No child of this test, so its
/// exit status comes from kqueue, which tells any process that may signal it;
/// the watch is taken at once, while the daemon still runs, or the status is
/// lost. Nothing here ends it: the fixture of the daemon it came from does,
/// through the lifetime channel.
struct Adopted {
    pid: u32,
    kq: OwnedFd,
    /// Its wait status once seen; from then on the pid may be another's.
    exited: Option<libc::c_int>,
    /// Gone before the watch was taken: no status.
    gone_unwatched: bool,
}

impl Adopted {
    fn new(pid: u32) -> Self {
        // SAFETY: kqueue takes no arguments.
        let fd = unsafe { libc::kqueue() };
        assert!(fd >= 0, "kqueue: {}", std::io::Error::last_os_error());
        // SAFETY: kqueue succeeded, so the descriptor is open and ours.
        let kq = unsafe { OwnedFd::from_raw_fd(fd) };
        let change = proc_exit(pid, libc::EV_ADD | libc::EV_RECEIPT | libc::EV_ONESHOT);
        let mut out = proc_exit(pid, 0);
        let zero = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: one change and one result slot, both live locals.
        let n = unsafe { libc::kevent(kq.as_raw_fd(), &change, 1, &mut out, 1, &zero) };
        assert_eq!(
            n,
            1,
            "watching pid {pid}: {}",
            std::io::Error::last_os_error()
        );
        // EV_RECEIPT answers the change with EV_ERROR; data 0 is success.
        // A copy: the struct is packed, so its fields take no reference.
        let errno = { out.data };
        let gone_unwatched = match errno {
            0 => false,
            e if e == libc::ESRCH as isize => true,
            e => panic!("watching pid {pid}: errno {e}"),
        };
        Self {
            pid,
            kq,
            exited: None,
            gone_unwatched,
        }
    }

    /// Its exit status once it has exited, within `limit`.
    fn gone_within(&mut self, limit: Duration) -> Option<std::process::ExitStatus> {
        assert!(
            !self.gone_unwatched,
            "pid {} was gone before it was watched; its status is unknown",
            self.pid
        );
        if self.exited.is_none() {
            self.exited = self.exit_event(limit);
        }
        self.exited.map(std::process::ExitStatus::from_raw)
    }

    /// The wait status the watch reported within `limit`, if any.
    fn exit_event(&self, limit: Duration) -> Option<libc::c_int> {
        let mut out = proc_exit(self.pid, 0);
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = libc::timespec {
                tv_sec: left.as_secs() as libc::time_t,
                tv_nsec: libc::c_long::from(left.subsec_nanos()),
            };
            let kq = self.kq.as_raw_fd();
            // SAFETY: no changes and one result slot, a live local.
            let n = unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut out, 1, &wait) };
            if n == 1 && out.fflags & libc::NOTE_EXIT != 0 {
                return Some(libc::c_int::try_from(out.data).expect("a wait status"));
            }
            if n == -1 {
                let e = std::io::Error::last_os_error();
                assert_eq!(
                    e.kind(),
                    std::io::ErrorKind::Interrupted,
                    "waiting on pid {}: {e}",
                    self.pid
                );
            } else if left.is_zero() {
                return None;
            }
        }
    }

    /// Waits out the exit a handover that worked makes this daemon take,
    /// so nothing kills it while it is still writing on its way out.
    fn handed_over(mut self) {
        let status = self.gone_within(EXITING);
        exited_by_itself(self.pid, status);
    }
}

fn proc_exit(pid: u32, flags: u16) -> libc::kevent {
    libc::kevent {
        ident: pid as libc::uintptr_t,
        filter: libc::EVFILT_PROC,
        flags,
        fflags: libc::NOTE_EXIT | libc::NOTE_EXITSTATUS,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}

/// Keep both daemon launches off removable storage even if TMPDIR points there.
fn local_daemon() -> (tempfile::TempDir, String) {
    let dir = socket_dir();
    let exe = stage_daemon(dir.path());
    (dir, exe)
}

const DAEMON_NAME: &str = "hylla-sessions";

fn stage_daemon(dir: &Path) -> String {
    // A warm-up that spawns must not inherit another fixture's lifetime channel.
    let _spawning = spawning();
    let exe = dir.join(DAEMON_NAME);
    let exe = if exe.exists() {
        exe // A second server on this socket uses the same executable.
    } else {
        stage(Path::new(BIN), dir, DAEMON_NAME.as_ref())
    };
    exe.to_str().expect("local daemon path").to_owned()
}

fn socket_daemon(socket: &Path) -> String {
    stage_daemon(socket.parent().expect("the socket directory"))
}

fn shell(session: &str) -> Open {
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into()],
        cwd: None,
        env: vec![("PS1".into(), "$ ".into()), ("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        ring_bytes: 256 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    }
}

fn request(exe: &str, timeout_ms: u64) -> Handover {
    Handover {
        exe: exe.into(),
        timeout_ms,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    }
}

fn hand_over(socket: &Path, timeout_ms: u64) -> Result<u32, ClientError> {
    hand_over_to(&socket_daemon(socket), socket, timeout_ms)
}

fn hand_over_to(exe: &str, socket: &Path, timeout_ms: u64) -> Result<u32, ClientError> {
    hylla_sessions::handover(
        socket,
        &request(exe, timeout_ms),
        Duration::from_millis(timeout_ms) * 2 + TIMEOUT,
    )
}

/// The pid of the daemon serving `socket` once it is no longer `old`: for a
/// handover whose asker never heard the answer.
fn served_by_other_than(socket: &Path, old: u32) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(identity) = identify(socket, left(deadline))
            && identity.pid != old
        {
            return identity.pid;
        }
        assert!(
            Instant::now() < deadline,
            "no daemon other than pid {old} ever served"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// The pid of the new daemon a handover started, from the old daemon's log.
fn new_daemon_in(log: &Path) -> u32 {
    const SAID: &str = "handing over to pid ";
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if let Some(pid) = text
            .lines()
            .find_map(|l| l.split_once(SAID))
            .and_then(|(_, pid)| pid.trim().parse().ok())
        {
            return pid;
        }
        assert!(
            Instant::now() < deadline,
            "no new daemon in the log: {text}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// A watched shell ends with SIGHUP when its client closes it: nothing else
/// holds its terminal open.
fn close_ends_with_hang_up(watching: &mut Watching, pid: u32) {
    watching.writer.close().expect("close");
    let exit = exited(watching);
    assert_eq!(exit.signal, Some(libc::SIGHUP), "{exit:?}");
    if let Err(lingering) = reaped_within(pid, REAPED_AFTER_EXIT) {
        panic!("the shell outlived its close: {lingering}");
    }
}

/// A shell at its prompt, watched, with its pid.
fn prompt(socket: &Path, name: &str) -> (Watching, u32) {
    let client = Client::open(socket, &shell(name), TIMEOUT).expect("open");
    let pid = client.attached().pid;
    let mut watching = Watching::start(client);
    watching.writer.send(b"echo re$((2+2))dy\n").expect("send");
    watching.wait_for("the prompt", |t| t.contains("re4dy"));
    (watching, pid)
}

/// Everything a split client has been handed, as it arrives, on a thread of
/// its own: a move happens inside its reads.
struct Watching {
    seen: Arc<Mutex<Vec<u8>>>,
    ended: Arc<Mutex<Option<Result<Event, String>>>>,
    writer: Writer,
}

impl Watching {
    fn start(client: Client) -> Self {
        let parts = client.into_parts().expect("split");
        let seen = Arc::new(Mutex::new(parts.replay));
        let ended = Arc::new(Mutex::new(None));
        let (into, end) = (seen.clone(), ended.clone());
        let mut reader: Reader = parts.reader;
        thread::spawn(move || {
            loop {
                match reader.next_event() {
                    Ok(Event::Output(bytes)) => into.lock().unwrap().extend(bytes),
                    Ok(exit @ Event::Exit(_)) => {
                        *end.lock().unwrap() = Some(Ok(exit));
                        return;
                    }
                    Ok(dropped @ Event::InputDropped { .. }) => {
                        *end.lock().unwrap() = Some(Err(format!("{dropped:?}")));
                        return;
                    }
                    Err(e) => {
                        *end.lock().unwrap() = Some(Err(e.to_string()));
                        return;
                    }
                }
            }
        });
        Self {
            seen,
            ended,
            writer: parts.writer,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, what: &str, ready: impl Fn(&str) -> bool) {
        self.wait_for_noting(what, "", ready);
    }

    /// [`Self::wait_for`], with `note` in the message of an end that came
    /// first.
    fn wait_for_noting(&self, what: &str, note: &str, ready: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let text = self.text();
            if ready(&text) {
                return;
            }
            if let Some(end) = &*self.ended.lock().unwrap() {
                panic!("ended ({end:?}) before {what}{note}; saw {:?}", tail(&text));
            }
            assert!(
                Instant::now() < deadline,
                "never {what}{note}; saw {:?}",
                tail(&text)
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn ended(&self) -> Option<Result<Event, String>> {
        self.ended.lock().unwrap().clone()
    }
}

fn tail(text: &str) -> &str {
    let start = text.len().saturating_sub(400);
    let mut at = start;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[at..]
}

/// Every complete `tick-N` line the shell printed, in order. Whatever follows
/// the last line end is dropped: it may be a line still being written.
fn ticks(text: &str) -> Vec<u64> {
    let complete = text.rfind(['\r', '\n']).map_or("", |end| &text[..end]);
    complete
        .split(['\r', '\n'])
        .filter_map(|l| l.strip_prefix("tick-")?.parse().ok())
        .collect()
}

/// Ticks from 1 with no number missing or repeated.
fn assert_unbroken(text: &str) -> u64 {
    let got = ticks(text);
    assert!(!got.is_empty(), "no ticks at all");
    for (i, n) in got.iter().enumerate() {
        assert_eq!(
            *n,
            i as u64 + 1,
            "tick {} is {n}: a gap or a repeat around {:?}",
            i + 1,
            &got[i.saturating_sub(3)..(i + 3).min(got.len())]
        );
    }
    *got.last().unwrap()
}

fn last_tick(text: &str) -> u64 {
    ticks(text).last().copied().unwrap_or(0)
}

/// Text read while the shell is still printing can end inside a line, whose
/// digits so far name another number.
#[test]
fn a_half_written_last_line_is_not_a_tick() {
    let text = "tick-22142\r\ntick-22143\r\ntick-221";
    let mut whole = String::new();
    for n in 1..=22143 {
        whole.push_str(&format!("tick-{n}\r\n"));
    }
    whole.push_str("tick-221");
    assert_eq!(assert_unbroken(&whole), 22143);
    assert_eq!(last_tick(&whole), 22143);
    assert_eq!(ticks(text), [22142, 22143]);
}

#[test]
fn a_line_ended_by_its_carriage_return_alone_is_complete() {
    assert_eq!(assert_unbroken("tick-1\r\ntick-2\r"), 2);
}

#[test]
#[should_panic(expected = "tick 2 is 3: a gap or a repeat")]
fn a_gap_still_fails_with_a_half_line_after_it() {
    assert_unbroken("tick-1\r\ntick-3\r\ntick-4\r\ntick-");
}

#[test]
#[should_panic(expected = "tick 3 is 2: a gap or a repeat")]
fn a_repeat_still_fails() {
    assert_unbroken("tick-1\r\ntick-2\r\ntick-2\r\n");
}

#[test]
#[should_panic(expected = "tick 3 is 4: a gap or a repeat")]
fn a_gap_in_the_last_complete_line_still_fails() {
    assert_unbroken("tick-1\r\ntick-2\r\ntick-4\r\ntick-5");
}

/// A counter printing a numbered line every 5 ms, for as long as the test.
fn counter(socket: &Path, name: &str) -> Watching {
    let mut client = Client::open(socket, &shell(name), TIMEOUT).expect("open the counter");
    client
        .send(b"i=0; while [ $i -lt 1000000 ]; do i=$((i+1)); echo tick-$i; sleep 0.005; done\n")
        .expect("start the counter");
    let watching = Watching::start(client);
    watching.wait_for("the first ticks", |t| last_tick(t) >= 20);
    watching
}

fn ptmx_count(pid: u32) -> usize {
    let mut cmd = Command::new("/usr/sbin/lsof");
    cmd.args(["-n", "-P", "-p", &pid.to_string()]);
    let out = listing(&mut cmd).expect("lsof");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("/dev/ptmx"))
        .count()
}

/// What a handover carries of each session, without what the system reports
/// of it live: a shell may print, or start a program, while it moves.
fn carried(listed: Vec<Listed>) -> Vec<Listed> {
    listed
        .into_iter()
        .map(|l| Listed {
            command: None,
            folder: None,
            output_ms: None,
            ..l
        })
        .collect()
}

fn listed_until(socket: &Path, what: &str, ready: impl Fn(&[Listed]) -> bool) -> Vec<Listed> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = list(socket, TIMEOUT).expect("list");
        if ready(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "never {what}: {now:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn replay_of(socket: &Path, name: &str) -> Vec<u8> {
    Client::attach(socket, name, TIMEOUT)
        .expect("attach")
        .replay()
        .to_vec()
}

/// Output until `needle`; the typed command is echoed too, so needles are
/// what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains(needle) {
        assert!(Instant::now() < deadline, "no {needle:?}");
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for {needle:?}: {other:?}"),
        }
    }
}

/// The exit a watched client was told, within ten seconds.
fn exited(watching: &Watching) -> hylla_sessions::Exited {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match watching.ended() {
            Some(Ok(Event::Exit(exit))) => return exit,
            Some(other) => panic!("ended without an exit: {other:?}"),
            None => {}
        }
        assert!(
            Instant::now() < deadline,
            "no exit; saw {:?}",
            tail(&watching.text())
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn exit_code(watching: &Watching) -> Option<i32> {
    exited(watching).code
}

fn exit_of(client: &mut Client) -> hylla_sessions::Exited {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no exit");
        match client.next_event() {
            Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
            Ok(Event::Exit(exit)) => return exit,
            Ok(dropped @ Event::InputDropped { .. }) => panic!("waiting for the exit: {dropped:?}"),
            Err(e) => panic!("waiting for the exit: {e}"),
        }
    }
}

/// The children of `pid` whose command line holds `import`: a new daemon
/// that outlived its handover.
fn imports_of(pid: u32) -> Vec<u32> {
    let mut cmd = Command::new("/usr/bin/pgrep");
    cmd.args(["-P", &pid.to_string(), "-f", "import"]);
    let out = listing(&mut cmd).expect("pgrep");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

fn a_handover_to_a_reader_rolls_back(fault: &str, reads: &str) {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let old = Daemon::start(&socket, Some(fault));
    for name in ["b", "a"] {
        drop(Client::open(&socket, &shell(name), TIMEOUT).expect("open"));
    }
    let before = list(&socket, TIMEOUT).expect("list");
    match hand_over(&socket, 10_000) {
        Err(ClientError::HandoverFailed(why)) => {
            assert!(
                why.contains(&format!("versions {reads};")) && why.contains("only 3"),
                "{fault}: {why}"
            );
        }
        other => panic!("{fault}: a daemon that reads {reads} took the sessions: {other:?}"),
    }
    assert_eq!(identify(&socket, TIMEOUT).expect("identify").pid, old.pid());
    assert!(
        imports_of(old.pid()).is_empty(),
        "a new daemon was left running"
    );
    let after = list(&socket, TIMEOUT).expect("list");
    assert_eq!(carried(after.clone()), carried(before));
    let places: Vec<(&str, Option<u64>)> =
        after.iter().map(|l| (l.session.as_str(), l.at)).collect();
    assert_eq!(places, [("b", Some(0)), ("a", Some(1))]);
}

/// The pid of the daemon serving `socket`, asked on a connection that waits
/// `PAUSE` before it writes, so the daemon reads it before any byte has
/// come: a connection the kernel made unable to receive reads the end of the
/// file then, though one that had written at once would still be served.
fn identify_after_a_pause(socket: &Path) -> Result<u32, String> {
    const PAUSE: Duration = Duration::from_millis(300);
    let mut conn = UnixStream::connect(socket).map_err(|e| format!("connect: {e}"))?;
    // Before the pause: macOS refuses a timeout on a socket whose peer closed.
    conn.set_read_timeout(Some(TIMEOUT))
        .map_err(|e| format!("read timeout: {e}"))?;
    thread::sleep(PAUSE);
    proto::write_frame(&mut conn, Tag::Identify, &[]).map_err(|e| format!("write: {e}"))?;
    match proto::read_frame(&mut conn) {
        Ok(Some((Tag::Identity, body))) => {
            proto::parse::<hylla_sessions::proto::Identity>(Tag::Identity, &body)
                .map(|identity| identity.pid)
                .map_err(|e| e.to_string())
        }
        Ok(Some((tag, _))) => Err(format!("a {tag:?} frame where the identity was due")),
        Ok(None) => Err("the daemon closed the connection before a frame".into()),
        Err(e) => Err(format!("read: {e}")),
    }
}

/// Waits until the daemon on `socket` holds `session`, asking by a rename
/// that changes nothing: a session made for a space is not listed before its
/// opener lets go of it, and asking must not attach to it.
/// The rename clears the name, which changes nothing only for a session made
/// with none; one made with a name would lose it here.
fn held_until(socket: &Path, session: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !hylla_sessions::rename(socket, session, None, 1, TIMEOUT).expect("rename") {
        assert!(Instant::now() < deadline, "the daemon never held {session}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The next news on `watching`, which must come within the bound.
fn news_on(watching: &mut hylla_sessions::Watch) -> Listed {
    match watching.next_opened(TIMEOUT) {
        Ok(Some(news)) => news,
        other => panic!("no news within {TIMEOUT:?}: {other:?}"),
    }
}

/// The handover's bound in the test below: how long a daemon that rolled back
/// keeps a moved client's session held for it.
#[cfg(debug_assertions)]
const HELD_MS: u64 = 5000;

/// One request on a connection that already said hello, and the frame that
/// answers it.
fn ask<T: serde::Serialize>(conn: &mut UnixStream, tag: Tag, request: &T) -> (Tag, Vec<u8>) {
    // Before the write: a daemon that answers and closes at once leaves a
    // socket macOS refuses a timeout on (EINVAL).
    conn.set_read_timeout(Some(TIMEOUT)).expect("read timeout");
    proto::write_json(conn, tag, request).expect("the request");
    proto::read_frame(conn)
        .expect("an answer")
        .expect("an answer, not the end")
}

fn assert_moving((tag, body): (Tag, Vec<u8>), what: &str) {
    assert_eq!(
        tag,
        Tag::Refused,
        "{what}: {}",
        String::from_utf8_lossy(&body)
    );
    let refused: Refused = proto::parse(Tag::Refused, &body).expect("a refusal");
    assert!(
        refused.message.contains("moving to a newer version"),
        "{what}: {}",
        refused.message
    );
}

/// A FIFO at `path`.
fn fifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path with no NUL");
    // SAFETY: a NUL-terminated path in a live local.
    let made = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
}

/// A background job in a terminal, kept from hang-ups, that copies what it
/// reads from one FIFO into another. Only it holds the second FIFO's write
/// end, so that end closing says the job has ended; nothing here signals it.
/// It also ends by itself once this test lets go of the first FIFO, so a
/// failed run leaves it behind no longer than that.
struct Job {
    feed: std::fs::File,
    out: std::fs::File,
}

impl Job {
    fn start(client: &mut Client, dir: &Path) -> Self {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let (feed_path, out_path) = (dir.join("feed"), dir.join("out"));
        fifo(&feed_path);
        fifo(&out_path);
        // Opened first, so the job's open for writing never waits.
        let out = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&out_path)
            .expect("the job's output");
        let line = format!(
            "nohup cat <'{}' >'{}' 2>/dev/null & echo bg-$((1+1))\n",
            feed_path.display(),
            out_path.display()
        );
        client.send(line.as_bytes()).expect("start the job");
        read_until(client, "bg-2");
        // Refused until the job has opened its end for reading.
        let deadline = Instant::now() + Duration::from_secs(10);
        let feed = loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&feed_path)
            {
                Ok(feed) => break feed,
                Err(e) if e.raw_os_error() == Some(libc::ENXIO) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("the job never opened its feed: {e}"),
            }
        };
        let mut job = Self { feed, out };
        job.feed.write_all(b"up\n").expect("feed the job");
        job.heard("up");
        job
    }

    /// Reads the job's output until it holds `what`. An end read before
    /// then is the job not yet holding its output.
    fn heard(&mut self, what: &str) {
        use std::io::Read;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        let mut buf = [0u8; 256];
        while !String::from_utf8_lossy(&seen).contains(what) {
            assert!(Instant::now() < deadline, "the job never said {what:?}");
            match self.out.read(&mut buf) {
                Ok(n) => seen.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("reading the job: {e}"),
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether the job ended within `limit`: the only write end of its
    /// output closed. Its feed stays open, so it cannot end by itself.
    fn ended_within(&mut self, limit: Duration) -> bool {
        use std::io::Read;
        let deadline = Instant::now() + limit;
        let mut buf = [0u8; 256];
        loop {
            match self.out.read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("reading the job: {e}"),
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A terminal with a job in its session moves `moves` times, then is closed
/// with a grace: the new daemon ends the job, and its log says it killed it.
fn a_job_ends_when_its_terminal_closes_after(moves: usize) {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let log = dir.path().join("daemons.log");
    let mut first = Daemon::start_logged(&socket, None, &log);
    let mut client = Client::open(&socket, &shell("job"), TIMEOUT).expect("open");
    let mut job = Job::start(&mut client, dir.path());
    drop(client);

    let mut serving = Adopted::new(hand_over(&socket, 10_000).expect("the first handover"));
    first.handed_over();
    for n in 1..moves {
        let pid = hand_over(&socket, 10_000).unwrap_or_else(|e| panic!("handover {}: {e}", n + 1));
        let next = Adopted::new(pid);
        serving.handed_over();
        serving = next;
    }
    assert!(
        !job.ended_within(Duration::ZERO),
        "the job ended before its terminal was closed"
    );

    assert!(
        dismiss(&socket, "job", Duration::from_millis(300), TIMEOUT).expect("close"),
        "no such terminal"
    );
    let ended = job.ended_within(Duration::from_secs(10));
    let said = |log: &str| log.contains("job: killed");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut text = std::fs::read_to_string(&log).unwrap_or_default();
    while ended && !said(&text) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
        text = std::fs::read_to_string(&log).unwrap_or_default();
    }
    assert!(
        ended,
        "after {moves} move(s), closing left the job running; log: {text}"
    );
    assert!(
        said(&text),
        "after {moves} move(s), no kill was logged: {text}"
    );
    drop(serving);
}

/// A shell opened on `socket` that runs `script` with the write end of a
/// fifo in `dir` on its descriptor 9, that fifo's read end, and the first line
/// the script wrote on it.
fn fifo_script(socket: &Path, dir: &Path, name: &str, script: &str) -> (File, String) {
    let path = dir.join(format!("{name}.fifo"));
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a fifo path");
    // SAFETY: mkfifo reads only the live string it is given.
    let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "mkfifo {path:?}: {}",
        std::io::Error::last_os_error()
    );
    // Opened close-on-exec by std in the same call, so it needs no lock.
    let mut fifo = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .expect("the fifo's read end");
    let fifo_path = path.to_str().expect("a fifo path in plain text").to_owned();
    let open = Open {
        argv: vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("exec 9>\"$FIFO\"; {script}"),
        ],
        env: vec![("TERM".into(), "dumb".into()), ("FIFO".into(), fifo_path)],
        ..shell(name)
    };
    drop(Client::open(socket, &open, TIMEOUT).expect("open the fifo's shell"));
    // Before the shell opens the write end, a read finds nothing and no end.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    let mut buf = [0u8; 64];
    while !seen.contains(&b'\n') {
        assert!(
            Instant::now() < deadline,
            "the shell {name} never wrote a line on its fifo"
        );
        match fifo.read(&mut buf) {
            Ok(n) => seen.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => panic!("reading the fifo of {name}: {e}"),
        }
        thread::sleep(Duration::from_millis(10));
    }
    let line = String::from_utf8_lossy(&seen).trim_end().to_owned();
    (fifo, line)
}

/// A shell opened on `socket` whose start line holds the write end of a fifo
/// in `dir` for as long as it runs, and that fifo's read end. The read end
/// reaches the end of the file only once the shell has ended.
fn fifo_shell(socket: &Path, dir: &Path, name: &str) -> File {
    // `exec cat` keeps the shell's pid, so the session's leader holds the
    // write end until the terminal hangs up.
    let (fifo, line) = fifo_script(socket, dir, name, "echo up >&9; exec cat");
    assert_eq!(line, "up", "the shell {name} never held its fifo");
    fifo
}

/// Whether a fifo [`fifo_shell`] gave back reaches the end of the file
/// within `limit`: its shell has ended.
fn fifo_ends(fifo: &mut File, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        match fifo.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return false,
        }
    }
    false
}

/// Drops `fixture` inside a test that fails on purpose, as a failed test
/// does, and checks that its drop brought the lifetime channel to its end
/// within the bound. Hands back a copy of the test's end.
fn fail_inside(fixture: Daemon, why: &'static str) -> UnixStream {
    let end = fixture
        .lifetime
        .try_clone()
        .expect("a copy of the test's end");
    let started = Instant::now();
    let failed: std::thread::Result<()> = catch_unwind(AssertUnwindSafe(move || {
        let _fixture = fixture;
        panic!("{why}");
    }));
    let took = started.elapsed();
    assert!(failed.is_err(), "the test was meant to fail");
    assert!(
        took < EXITING,
        "the fixture's drop took {took:?}: a daemon held its channel"
    );
    end.set_nonblocking(true).expect("nonblocking");
    let mut byte = [0u8; 1];
    let read = (&end).read(&mut byte);
    assert!(
        matches!(read, Ok(0)),
        "the lifetime channel is not at its end: {read:?}"
    );
    end
}

/// What every failed test must leave: the watched new daemon gone, each
/// fifo's shell gone, no daemon serving `socket`, and the control alive.
fn nothing_left(
    new: &mut Adopted,
    fifos: &mut [File],
    socket: &Path,
    control: &mut Owned,
) -> Option<std::process::ExitStatus> {
    let status = new.gone_within(EXITING);
    assert!(status.is_some(), "the new daemon outlived the fixture");
    for (i, fifo) in fifos.iter_mut().enumerate() {
        assert!(fifo_ends(fifo, EXITING), "shell {i} outlived the fixture");
    }
    assert!(
        UnixStream::connect(socket).is_err(),
        "a daemon still serves {socket:?}"
    );
    assert!(
        control.still_runs(),
        "the fixture's end ended a process it never started"
    );
    status
}

/// How long a daemon with no lifetime fault is watched for leaving descriptor
/// 4 alone. A daemon that took the channel writes its byte, or exits at the
/// channel's end, within a few milliseconds, so a longer wait proves no more.
const QUIET: Duration = Duration::from_millis(500);

mod real_program {
    use super::*;

    #[test]
    fn a_counter_runs_through_a_handover_with_no_gap_and_the_new_daemon_serves_everything() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let count = counter(&socket, "count");

        let mut still = Client::open(&socket, &shell("still"), TIMEOUT).expect("open still");
        still
            .send(b"echo st$((1+1))ill; tput cup 5 10 2>/dev/null; echo here\n")
            .expect("send");
        read_until(&mut still, "st2ill");
        drop(still);
        thread::sleep(Duration::from_millis(200));
        let still_before = replay_of(&socket, "still");

        let mut ended = Client::open(&socket, &shell("ended"), TIMEOUT).expect("open ended");
        ended.send(b"echo by$((2+3))e; exit 3\n").expect("send");
        assert_eq!(exit_of(&mut ended).code, Some(3));
        drop(ended);

        let before = list(&socket, TIMEOUT).expect("list");
        let old_ptmx = ptmx_count(old.pid());
        assert!(old_ptmx >= before.len(), "lsof saw {old_ptmx} masters");
        let identity = identify(&socket, TIMEOUT).expect("identify");
        assert_eq!(identity.pid, old.pid());
        assert!(identity.can_hand_over, "{identity:?}");
        let ticks_before = last_tick(&count.text());

        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        assert_ne!(new_pid, old.pid());
        old.handed_over();
        assert!(alive(new_pid));
        assert_eq!(identify(&socket, TIMEOUT).expect("identify").pid, new_pid);

        // The attached client followed by itself, and the counter never stopped.
        count.wait_for("ticks after the handover", |t| {
            last_tick(t) > ticks_before + 150
        });
        let last = assert_unbroken(&count.text());
        assert!(count.ended().is_none(), "{:?}", count.ended());

        let after = list(&socket, TIMEOUT).expect("list");
        assert_eq!(
            carried(after.clone()),
            carried(before),
            "the same sessions, shells and ended states"
        );
        for listed in &after {
            if listed.exited.is_none() {
                assert!(alive(listed.pid), "{} died", listed.session);
            }
        }
        assert_eq!(
            after
                .iter()
                .find(|l| l.session == "ended")
                .and_then(|l| l.exited)
                .and_then(|e| e.code),
            Some(3)
        );
        assert_eq!(
            replay_of(&socket, "still"),
            still_before,
            "the ring moved byte for byte"
        );
        assert_eq!(
            ptmx_count(new_pid),
            old_ptmx,
            "every master arrived, and no other"
        );

        // Input still reaches the counter's shell through the moved client.
        // The shell hands its terminal's foreground to each `sleep` and back; on
        // a loaded machine a ^C the terminal did receive can land mid-change and
        // leave the loop running, so it is sent again until the loop stops. A ^C
        // discards any line typed before it, so the line follows each one.
        let mut writer = count.writer;
        let typed = |seen: &Mutex<Vec<u8>>| seen.lock().unwrap().windows(4).any(|w| w == b"do9n");
        let deadline = Instant::now() + Duration::from_secs(10);
        'typing: loop {
            writer.send(b"\x03").expect("interrupt the counter");
            writer
                .send(b"echo do$((4+5))ne\n")
                .expect("type after the move");
            let retry = Instant::now() + Duration::from_millis(500);
            while Instant::now() < retry {
                if typed(&count.seen) {
                    break 'typing;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(
                Instant::now() < deadline,
                "typing after the move reached nothing; ended {:?}, saw {:?}",
                count.ended.lock().unwrap().clone(),
                tail(&String::from_utf8_lossy(&count.seen.lock().unwrap()))
            );
        }
        assert!(last >= ticks_before + 150);
        for listed in after {
            dismiss(&socket, &listed.session, Duration::from_secs(1), TIMEOUT).expect("dismiss");
        }
    }

    #[test]
    fn exit_codes_and_hang_ups_stay_right_across_a_chain_of_handovers() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut first = Daemon::start(&socket, None);
        let open = |name: &str| {
            let client = Client::open(&socket, &shell(name), TIMEOUT).expect("open");
            let pid = client.attached().pid;
            (Watching::start(client), pid)
        };
        let (mut seven, seven_pid) = open("seven");
        seven.writer.send(b"echo re$((2+2))dy\n").expect("send");
        seven.wait_for("the prompt", |t| t.contains("re4dy"));
        let (mut closing, closing_pid) = open("closing");
        let (mut between, _) = open("between");

        let second = Adopted::new(hand_over(&socket, 10_000).expect("first handover"));
        first.handed_over();
        // Ends while the second daemon holds it, which is not its parent.
        between.writer.send(b"exit 5\n").expect("send");
        assert_eq!(exit_code(&between), Some(5), "an exit in the second daemon");

        let _third = Adopted::new(hand_over(&socket, 10_000).expect("second handover"));
        second.handed_over();
        let listed = list(&socket, TIMEOUT).expect("list");
        assert_eq!(
            listed
                .iter()
                .find(|l| l.session == "between")
                .and_then(|l| l.exited)
                .and_then(|e| e.code),
            Some(5),
            "an ended session and its code crossed the second handover: {listed:?}"
        );

        seven
            .writer
            .send(b"exit 7\n")
            .expect("send after two moves");
        assert_eq!(
            exit_code(&seven),
            Some(7),
            "the exit code after two handovers"
        );
        // The exit is reported when the kernel says the shell ended; whoever
        // inherited it once its first daemon exited reaps it a moment later.
        if let Err(lingering) = reaped_within(seven_pid, REAPED_AFTER_EXIT) {
            panic!("the shell outlived its exit: {lingering}");
        }

        closing.writer.close().expect("close after two moves");
        let exit = exited(&closing);
        assert_eq!(exit.signal, Some(libc::SIGHUP), "{exit:?}");
        // Reaped a moment after its exit is told, as the shell above.
        if let Err(lingering) = reaped_within(closing_pid, REAPED_AFTER_EXIT) {
            panic!("a close after the handovers left the shell: {lingering}");
        }
        listed_until(&socket, "the closed session gone", |l| {
            !l.iter().any(|s| s.session == "closing")
        });
    }

    /// A shell printing as fast as it can into a ring far smaller than what it
    /// prints while its client reconnects: the moved client still gets every
    /// byte, because nothing is read past its offset until it is back.
    #[test]
    fn a_flood_into_a_tiny_ring_crosses_a_handover_with_every_byte() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        // The new daemon serves its first connection late, so the flood keeps
        // coming while the moved client waits.
        let mut old = Daemon::start(&socket, Some("slow-accept"));
        let mut open = shell("flood");
        open.ring_bytes = 1024;
        let mut client = Client::open(&socket, &open, TIMEOUT).expect("open");
        client
            .send(b"i=0; while [ $i -lt 400000 ]; do i=$((i+1)); echo tick-$i; done\n")
            .expect("start the flood");
        let flood = Watching::start(client);
        flood.wait_for("the flood", |t| last_tick(t) >= 2000);
        let at = last_tick(&flood.text());
        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        flood.wait_for("the flood after the handover", |t| {
            last_tick(t) > at + 20_000
        });
        assert!(flood.ended().is_none(), "{:?}", flood.ended());
        assert_unbroken(&flood.text());
    }

    /// The modes a full-screen program set long before what its ring now keeps
    /// travel with the ring: the new daemon's replay still opens in them.
    #[test]
    fn the_modes_a_cut_ring_opens_in_cross_a_handover() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let mut open = shell("modes");
        open.ring_bytes = 1024;
        let mut client = Client::open(&socket, &open, TIMEOUT).expect("open");
        client
            .send(
                b"printf '\\033[?1049h\\033[?1000h\\033[?1006h'; yes line | head -n 2000; \
              echo done-$((2*3))\n",
            )
            .expect("send");
        read_until(&mut client, "done-6");
        drop(client);
        let header: &[u8] = b"\x1b[?1049h\x1b[?1000h\x1b[?1006h";
        let before = replay_of(&socket, "modes");

        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        let after = replay_of(&socket, "modes");

        assert_eq!(
            (before.starts_with(header), after.starts_with(header)),
            (true, true),
            "before {:?}\nafter {:?}",
            String::from_utf8_lossy(&before[..48.min(before.len())]),
            String::from_utf8_lossy(&after[..48.min(after.len())]),
        );
    }

    /// An update hands sessions over; a replay read after it at one width would
    /// erase the rows a narrower terminal wrapped, so the sizes travel too.
    #[test]
    fn the_sizes_a_replay_was_drawn_at_cross_a_handover() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let open = Open {
            cols: 30,
            ..shell("sizes")
        };
        let mut client = Client::open(&socket, &open, TIMEOUT).expect("open");
        client.send(b"echo narrow-$((1+1))\n").expect("send");
        read_until(&mut client, "narrow-2");
        client.resize(120, 24).expect("resize");
        client.send(b"echo wide-$((2+1))\n").expect("send");
        read_until(&mut client, "wide-3");
        drop(client);
        let sizes_of = || {
            let attached = Client::attach(&socket, "sizes", TIMEOUT).expect("attach");
            let replay = attached.replay().to_vec();
            let sizes = attached.attached().sizes;
            let wide = sizes.get(1).map_or(0, |s| s.at as usize).min(replay.len());
            let parts = (
                String::from_utf8_lossy(&replay[..wide]).contains("narrow-2"),
                String::from_utf8_lossy(&replay[wide..]).contains("wide-3"),
            );
            (sizes.iter().map(|s| s.cols).collect::<Vec<_>>(), parts)
        };
        let before = sizes_of();

        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();

        assert_eq!(
            (before, sizes_of()),
            ((vec![30, 120], (true, true)), (vec![30, 120], (true, true)))
        );
    }

    /// A shell that ends after the old daemon counted it but before the new one
    /// could watch it: its status must travel with it, or its exit code is lost.
    #[test]
    fn a_shell_that_ends_mid_handover_keeps_its_exit_code() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        // The old daemon records the exit it knows only after the new one is
        // told what to watch, the window its status must cross.
        let mut old = Daemon::start(&socket, Some("slow-watch,slow-record"));
        let mut late = Client::open(&socket, &shell("late"), TIMEOUT).expect("open");
        late.send(b"sleep 0.3; echo la$((3+3))te; exit 6\n")
            .expect("send");
        let pid = late.attached().pid;
        drop(late);
        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        // Ended during the handover, but the old daemon may exit before its
        // waiter reaps the shell, which launchd then reaps a moment later.
        if let Err(lingering) = reaped_within(pid, REAPED_AFTER_EXIT) {
            panic!("the shell was meant to end during the handover: {lingering}");
        }
        let listed = listed_until(&socket, "the late shell ended", |l| {
            l.iter().any(|s| s.session == "late" && s.exited.is_some())
        });
        assert_eq!(
            listed[0].exited.and_then(|e| e.code),
            Some(6),
            "the code of a shell that ended mid-handover: {listed:?}"
        );
        assert!(String::from_utf8_lossy(&replay_of(&socket, "late")).contains("la6te"));
    }

    /// Every way the new daemon can fail, before or after the commit: the old
    /// daemon keeps every session, the counter never skips, and no second daemon
    /// is left running.
    #[test]
    fn every_failed_handover_leaves_the_old_daemon_serving_with_nothing_lost() {
        for fault in [
            "exit-at-start",
            "unknown-version",
            "reads-only-version-1",
            "hang-after-ready",
            "cut-fds",
            "exit-after-restored",
            "exit-after-commit",
        ] {
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let mut old = Daemon::start(&socket, Some(fault));
            let count = counter(&socket, "count");
            let before = list(&socket, TIMEOUT).expect("list");
            let ticks_before = last_tick(&count.text());

            let timeout_ms = if fault == "hang-after-ready" {
                1500
            } else {
                10_000
            };
            let asking = {
                let socket = socket.clone();
                thread::spawn(move || hand_over(&socket, timeout_ms))
            };
            // A connection made while the handover runs waits in the queue and
            // is served once it is over.
            let queued = {
                let socket = socket.clone();
                thread::spawn(move || list(&socket, Duration::from_secs(20)))
            };
            let got = asking.join().expect("the asking thread");
            match got {
                Err(ClientError::HandoverFailed(why)) => {
                    assert!(!why.is_empty(), "{fault}: no reason");
                }
                other => panic!("{fault}: {other:?}"),
            }
            assert!(
                old.gone_within(Duration::from_millis(200)).is_none(),
                "{fault}: the old daemon exited"
            );
            assert_eq!(
                carried(
                    queued
                        .join()
                        .expect("the queued thread")
                        .expect("the queued list")
                ),
                carried(before.clone()),
                "{fault}"
            );
            assert_eq!(
                identify(&socket, TIMEOUT).expect("identify").pid,
                old.pid(),
                "{fault}"
            );
            assert!(
                imports_of(old.pid()).is_empty(),
                "{fault}: a new daemon was left running"
            );
            count.wait_for("ticks after the rollback", |t| {
                last_tick(t) > ticks_before + 100
            });
            assert_unbroken(&count.text());
            assert!(count.ended().is_none(), "{fault}: {:?}", count.ended());
            for listed in before {
                assert!(alive(listed.pid), "{fault}: {} died", listed.session);
            }
        }
    }

    /// A downgrade: the new daemon reads only version 1, as the build before places
    /// does, or only versions 2 and 1, as the build before the inherited listener
    /// does, and this daemon writes only version 3. No record is sent: the
    /// handover rolls back, says why, and every session stays here in its place.
    /// It fails when such a daemon takes the sessions, when the asker is not told
    /// the versions, or when a session or a place is lost.
    #[test]
    fn a_handover_to_an_older_reader_rolls_back_and_every_session_keeps_its_place() {
        for (fault, reads) in [
            ("reads-only-version-1", "[1]"),
            ("reads-up-to-version-2", "[2, 1]"),
        ] {
            a_handover_to_a_reader_rolls_back(fault, reads);
        }
    }

    /// An update from the build before places: its record, version 1, carries
    /// none. The new daemon takes every session and places each as a tab of its
    /// own, by the number its id ends in, which is the order the app numbered them
    /// in. It fails when a session of a version 1 record is lost or listed without
    /// a place, or when its places are not whole.
    #[test]
    fn an_update_from_the_build_before_places_places_every_session_by_its_ids_number() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, Some("old-writes-version-1"));
        for name in ["desktop-10", "desktop-2", "desktop-3"] {
            drop(Client::open(&socket, &shell(name), TIMEOUT).expect("open"));
        }
        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        type Row = (String, Option<String>, Option<u64>, Option<u64>);
        let rows: Vec<Row> = list(&socket, TIMEOUT)
            .expect("list")
            .into_iter()
            .map(|l| (l.session, l.tab, l.at, l.pane))
            .collect();
        let row = |name: &str, at: u64| (name.to_owned(), Some(name.to_owned()), Some(at), Some(0));
        assert_eq!(
            rows,
            [
                row("desktop-2", 0),
                row("desktop-3", 1),
                row("desktop-10", 2)
            ]
        );
    }

    /// While a handover runs, the socket's lock is held throughout, so a third
    /// daemon started then refuses rather than splitting the sessions.
    #[test]
    fn a_daemon_started_during_a_handover_refuses_to_serve() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let old = Daemon::start(&socket, Some("hang-after-ready"));
        let asking = {
            let socket = socket.clone();
            thread::spawn(move || hand_over(&socket, 3000))
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while imports_of(old.pid()).is_empty() {
            assert!(Instant::now() < deadline, "the new daemon never started");
            thread::sleep(Duration::from_millis(5));
        }
        let mut cmd = Command::new(socket_daemon(&socket));
        cmd.args(["serve", "--socket"])
            .arg(&socket)
            .args([
                "--client-write-timeout-ms",
                "2000",
                "--open-timeout-ms",
                "2000",
                "--input-timeout-ms",
                "2000",
            ])
            .env(FAULT_ENV, LIFETIME)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (mut third, _lifetime) = spawn_with_lifetime(&mut cmd);
        // Bounded, so a third daemon that serves fails the test; its channel then
        // closes as the test unwinds, and it ends by itself.
        let deadline = Instant::now() + EXITING;
        while third.try_wait().expect("try_wait").is_none() {
            assert!(Instant::now() < deadline, "a third daemon served");
            thread::sleep(Duration::from_millis(10));
        }
        let third = third.wait_with_output().expect("a third daemon");
        assert!(!third.status.success());
        let said = String::from_utf8_lossy(&third.stderr);
        assert!(said.contains("already serving"), "{said}");
        assert!(matches!(
            asking.join().expect("the asking thread"),
            Err(ClientError::HandoverFailed(_))
        ));
    }

    /// More sessions than one descriptor message carries.
    #[test]
    fn seventy_sessions_all_move() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let names: Vec<String> = (0..70).map(|i| format!("s{i:02}")).collect();
        for name in &names {
            let mut client = Client::open(&socket, &shell(name), TIMEOUT).expect("open");
            client
                .send(format!("echo mark-{name}\n").as_bytes())
                .expect("send");
        }
        let before = list(&socket, TIMEOUT).expect("list");
        assert_eq!(before.len(), 70);
        let new_pid = hand_over(&socket, 20_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        assert_eq!(
            carried(list(&socket, TIMEOUT).expect("list")),
            carried(before.clone())
        );
        for listed in &before {
            assert!(alive(listed.pid), "{} died", listed.session);
        }
        assert_eq!(ptmx_count(new_pid), 3 * 70);
        let mut last = Client::attach(&socket, "s69", TIMEOUT).expect("attach");
        last.send(b"echo al$((1+1))ive\n").expect("send");
        read_until(&mut last, "al2ive");
    }

    /// A shell that ignores hang-ups outlives its close; once it ends in the new
    /// daemon, its closed mark sends it away rather than leaving it listed.
    #[test]
    fn a_closed_shell_still_running_is_forgotten_when_it_ends_in_the_new_daemon() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (_program_dir, exe) = local_daemon();
        let mut old = Daemon::spawn(&exe, &socket, None, "2000", Stdio::inherit());
        let release = dir.path().join("release");
        fifo(&release);
        // The shell reads EOF when this handle drops, including on unwind.
        let hold = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&release)
            .expect("hold the shell's exit");
        let mut open = shell("stubborn");
        open.cwd = Some(dir.path().to_str().expect("a UTF-8 folder").to_owned());
        let mut stubborn = Client::open(&socket, &open, TIMEOUT).expect("open");
        stubborn
            .send(b"exec 9<release; trap '' HUP; echo tr$((1+1))apped; read -r line <&9; exit 4\n")
            .expect("send");
        read_until(&mut stubborn, "tr2apped");
        let pid = stubborn.attached().pid;
        stubborn.close().expect("close");
        listed_until(&socket, "the old daemon to record the close", |_| {
            hylla_sessions::list_closed(&socket, TIMEOUT).expect("closed sessions") == ["stubborn"]
        });
        assert!(alive(pid), "the shell was meant to ignore its hang-up");
        drop(stubborn);
        let new_pid = hand_over_to(&exe, &socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        assert!(alive(pid), "the handover ended a closed shell early");
        drop(hold);
        listed_until(&socket, "the closed shell gone", <[Listed]>::is_empty);
        // Reaped a moment after its exit is reported, by whoever inherited it.
        if let Err(lingering) = reaped_within(pid, REAPED_AFTER_EXIT) {
            panic!("the shell outlived its exit: {lingering}");
        }
    }

    /// Only the program the daemon started from may be started: anything else
    /// is refused before a thing is touched.
    #[test]
    fn a_handover_to_another_program_is_refused_and_nothing_moves() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let old = Daemon::start(&socket, None);
        let count = counter(&socket, "count");
        let request = Handover {
            exe: "/bin/sh".into(),
            timeout_ms: 5000,
            client_write_timeout_ms: None,
            open_timeout_ms: None,
            input_timeout_ms: None,
        };
        match hylla_sessions::handover(&socket, &request, TIMEOUT) {
            Err(ClientError::HandoverFailed(why)) => {
                assert!(
                    why.contains("/bin/sh") && why.contains("started from"),
                    "{why}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(imports_of(old.pid()).is_empty());
        let at = last_tick(&count.text());
        count.wait_for("the counter going on", |t| last_tick(t) > at + 20);
        assert_unbroken(&count.text());
    }

    /// A daemon that handed over exits by itself, with status 0, and so does the
    /// daemon it handed to once that one hands on: no kill ends either.
    #[test]
    fn a_daemon_that_handed_over_exits_by_itself_and_so_does_the_next() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut first = Daemon::start(&socket, None);
        let (mut closing, pid) = prompt(&socket, "closing");
        let second = Adopted::new(hand_over(&socket, 10_000).expect("first handover"));
        first.handed_over();
        let third = Adopted::new(hand_over(&socket, 10_000).expect("second handover"));
        second.handed_over();
        assert!(alive(third.pid), "the third daemon died");
        close_ends_with_hang_up(&mut closing, pid);
    }

    /// An asker that stops waiting before the answer still leaves exactly one
    /// daemon: the old one exits once the new one owns everything, so no copy of
    /// a terminal it kept can hold a closed shell open.
    #[test]
    fn the_old_daemon_exits_even_when_the_asker_left_before_the_answer() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let (mut closing, pid) = prompt(&socket, "closing");
        // The asker asks and closes its end without reading: it has left before
        // any answer, whatever the daemon's speed.
        let mut asker = UnixStream::connect(&socket).expect("connect");
        let handover = request(&socket_daemon(&socket), 10_000);
        proto::write_json(&mut asker, Tag::Handover, &handover).expect("ask");
        drop(asker);
        let new_pid = served_by_other_than(&socket, old.pid());
        let _new = Adopted::new(new_pid);
        // Outliving a handover nobody heard the end of fails here.
        old.handed_over();
        close_ends_with_hang_up(&mut closing, pid);
    }

    /// Once the new daemon holds the terminals, it keeps every shell whatever
    /// becomes of the old one: here the old one dies after each step from the
    /// descriptors on. The adopted daemon serves as fully as one started any
    /// other way, down to handing over again.
    #[test]
    fn the_new_daemon_serves_everything_whichever_step_the_old_one_dies_after() {
        for fault in [
            "old-dies-after-fds",
            "old-dies-after-fds,slow-before-restored",
            "old-dies-after-restored",
            "old-dies-after-commit",
            "old-dies-after-commit,wait-before-owned",
            "old-dies-after-owned",
            "old-dies-after-released",
        ] {
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let mut old = Daemon::start(&socket, Some(fault));
            let count = counter(&socket, "count");
            let (mut closing, pid) = prompt(&socket, "closing");
            let before = list(&socket, TIMEOUT).expect("list");
            let ticks_before = last_tick(&count.text());

            let asked = hand_over(&socket, 10_000);
            assert!(
                asked.is_err(),
                "{fault}: the old daemon died before answering: {asked:?}"
            );
            let status = old
                .gone_within(Duration::from_secs(5))
                .unwrap_or_else(|| panic!("{fault}: the old daemon never died"));
            assert_eq!(status.signal(), Some(libc::SIGKILL), "{fault}: {status}");
            let new_pid = served_by_other_than(&socket, old.pid());
            let mut new = Adopted::new(new_pid);

            count.wait_for("ticks after the handover", |t| {
                last_tick(t) > ticks_before + 150
            });
            assert_unbroken(&count.text());
            assert!(count.ended().is_none(), "{fault}: {:?}", count.ended());
            assert_eq!(
                carried(list(&socket, TIMEOUT).expect("list")),
                carried(before.clone()),
                "{fault}"
            );
            for listed in &before {
                assert!(alive(listed.pid), "{fault}: {} died", listed.session);
            }

            // The fault travels to every daemon a handover starts, so the
            // adopted daemon dies at the same step when it hands on, and a third
            // adopts from it.
            let asked = hand_over(&socket, 10_000);
            assert!(asked.is_err(), "{fault}: the second handover: {asked:?}");
            let status = new
                .gone_within(EXITING)
                .unwrap_or_else(|| panic!("{fault}: the adopted daemon never died"));
            assert_eq!(status.signal(), Some(libc::SIGKILL), "{fault}: {status}");
            let third = served_by_other_than(&socket, new_pid);
            let _third = Adopted::new(third);
            let at = last_tick(&count.text());
            // The daemons share this test's stderr, and each names its pid on
            // every attach and every attached connection's end.
            let daemons = format!(
                " (daemons by pid: first {}, second {new_pid}, serving now {third})",
                old.pid()
            );
            count.wait_for_noting("ticks after the next handover", &daemons, |t| {
                last_tick(t) > at + 50
            });
            assert_unbroken(&count.text());
            assert_eq!(
                carried(list(&socket, TIMEOUT).expect("list")),
                carried(before.clone()),
                "{fault}"
            );
            close_ends_with_hang_up(&mut closing, pid);
        }
    }

    /// A new daemon that receives its descriptors only once the old daemon has
    /// died and the kernel's collector of descriptors in flight has run still
    /// serves: a client that connects after the take-over is served. Each case
    /// runs five times on fresh daemons. It fails when the listener reaches the
    /// new daemon unable to receive, as one sent in a message whose sender died
    /// does: a new connection the daemon reads before its client has written
    /// reads the end of the file.
    #[test]
    fn a_client_that_connects_after_the_old_daemon_died_mid_handover_is_served() {
        // Version 3 places the listener in the new daemon, so the attached client
        // follows too, and nothing is bound anew. Version 1 sends it in a message:
        // the new daemon finds it marked and binds the socket anew, and a client
        // that connected before that, the moving one here, was made unable to
        // receive and is lost, while its session is kept. Only macOS gives the
        // mark to read, so only there must the log say the socket was bound anew;
        // elsewhere the version 1 case proves only that a new client is served.
        let (_program_dir, exe) = local_daemon();
        let cases = [
            ("old-dies-after-fds,gc-before-fds-recv", true),
            (
                "old-writes-version-1,old-dies-after-fds,gc-before-fds-recv",
                false,
            ),
        ];
        for (fault, follows, round) in cases
            .iter()
            .flat_map(|&(f, follows)| (1..=5).map(move |r| (f, follows, r)))
        {
            let case = format!("{fault}, round {round}");
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let log = dir.path().join("daemons.log");
            let stderr = File::create(&log).expect("the log file");
            let mut old = Daemon::spawn(&exe, &socket, Some(fault), "2000", Stdio::from(stderr));
            let (mut closing, pid) = prompt(&socket, "closing");
            let asked = hand_over_to(&exe, &socket, 10_000);
            assert!(
                asked.is_err(),
                "{case}: the old daemon died before answering: {asked:?}"
            );
            let status = old
                .gone_within(TIMEOUT)
                .unwrap_or_else(|| panic!("{case}: the old daemon never died"));
            assert_eq!(status.signal(), Some(libc::SIGKILL), "{case}: {status}");
            let new_pid = served_by_other_than(&socket, old.pid());
            let _new = Adopted::new(new_pid);
            assert_eq!(
                identify_after_a_pause(&socket),
                Ok(new_pid),
                "{case}: a new client that waits before it writes"
            );
            // The new daemon logs this before it serves any client.
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            let bound_anew = text.contains("binding ") && text.contains(" anew");
            let want_bound_anew = !follows && cfg!(target_os = "macos");
            assert_eq!(bound_anew, want_bound_anew, "{case}: the log: {text}");
            let listed = list(&socket, TIMEOUT).expect("list");
            assert!(
                listed
                    .iter()
                    .any(|l| l.session == "closing" && l.pid == pid)
                    && alive(pid),
                "{case}: the session was not kept: {listed:?}"
            );
            if follows {
                closing
                    .writer
                    .send(b"echo fol$((1+1))owed\n")
                    .expect("send");
                closing.wait_for("the attached client following", |t| t.contains("fol2owed"));
                close_ends_with_hang_up(&mut closing, pid);
            } else {
                let mut fresh = Client::open(&socket, &shell("fresh"), TIMEOUT).expect("open");
                fresh.send(b"echo fr$((1+1))esh\n").expect("send");
                read_until(&mut fresh, "fr2esh");
            }
        }
    }

    /// Before any terminal has reached the new daemon, the old one's death is a
    /// crash like any other: its shells hang up with it, and the new daemon,
    /// holding nothing, exits rather than lingering. The socket is free for the
    /// next daemon.
    #[test]
    fn an_old_daemon_that_dies_before_the_terminals_moved_leaves_no_daemon_behind() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let log = dir.path().join("old.log");
        let mut old = Daemon::start_logged(&socket, Some("old-dies-before-fds"), &log);
        let (_shell, shell_pid) = prompt(&socket, "kept");
        let asked = hand_over(&socket, 10_000);
        assert!(asked.is_err(), "{asked:?}");
        let status = old
            .gone_within(Duration::from_secs(5))
            .expect("the old daemon died");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        let new_pid = new_daemon_in(&log);
        let _new = Adopted::new(new_pid);
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(new_pid) || alive(shell_pid) {
            assert!(
                Instant::now() < deadline,
                "the new daemon (alive: {}) or the shell (alive: {}) outlived the old daemon",
                alive(new_pid),
                alive(shell_pid)
            );
            thread::sleep(Duration::from_millis(10));
        }
        let _next = Daemon::start(&socket, None);
        Client::open(&socket, &shell("fresh"), TIMEOUT).expect("a fresh daemon serves");
    }

    /// More sessions than one descriptor message carries, and the old daemon
    /// dies between two messages: the new daemon keeps every session whose
    /// terminal arrived. The rest were hung up with the old daemon.
    #[test]
    fn an_old_daemon_that_dies_between_descriptor_batches_leaves_every_arrived_session_served() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, Some("old-dies-between-fd-batches"));
        let names: Vec<String> = (0..70).map(|i| format!("s{i:02}")).collect();
        for name in &names {
            Client::open(&socket, &shell(name), TIMEOUT).expect("open");
        }
        let before = list(&socket, TIMEOUT).expect("list");
        assert_eq!(before.len(), 70);
        assert!(hand_over(&socket, 20_000).is_err());
        old.gone_within(Duration::from_secs(5))
            .expect("the old daemon died");
        let new_pid = served_by_other_than(&socket, old.pid());
        let _new = Adopted::new(new_pid);
        // The first message carries the socket's lock and the first 63
        // terminals, in the order of the sessions' names; the listener was placed
        // in the new daemon when it started.
        let (arrived, lost) = before.split_at(63);
        assert_eq!(
            carried(list(&socket, TIMEOUT).expect("list")),
            carried(arrived.to_vec())
        );
        for listed in arrived {
            assert!(alive(listed.pid), "{} died", listed.session);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while lost.iter().any(|l| alive(l.pid)) {
            assert!(
                Instant::now() < deadline,
                "a shell whose terminal never arrived outlived the old daemon"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let mut last = Client::attach(&socket, "s62", TIMEOUT).expect("attach");
        last.send(b"echo al$((1+1))ive\n").expect("send");
        read_until(&mut last, "al2ive");
    }

    /// Every way a handover can be taken back after the commit, while the new
    /// daemon may already hold the terminals: nothing a shell printed meanwhile
    /// may have been read by the new daemon and lost with it, and the old daemon
    /// serves on. The new daemon exits before it says it owns everything; dies
    /// once it has, which the old daemon learns when it cannot tell it to start;
    /// or is let go of only after a pause, past its own deadline too, then
    /// killed. The counter has no client, so nothing holds its output back.
    #[test]
    fn every_rollback_after_the_commit_leaves_no_gap_in_the_output() {
        for (fault, timeout_ms) in [
            ("exit-before-owned", 10_000),
            ("new-dies-after-owned,wait-before-released", 10_000),
            ("old-rolls-back-after-owned", 10_000),
            ("old-rolls-back-past-the-deadline", 2000),
        ] {
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let mut old = Daemon::start(&socket, Some(fault));
            let mut client = Client::open(&socket, &shell("count"), TIMEOUT).expect("open");
            client
            .send(
                b"i=0; while [ $i -lt 1000000 ]; do i=$((i+1)); echo tick-$i; sleep 0.005; done\n",
            )
            .expect("start the counter");
            read_until(&mut client, "tick-20\r");
            drop(client);

            match hand_over(&socket, timeout_ms) {
                Err(ClientError::HandoverFailed(why)) => {
                    assert!(!why.is_empty(), "{fault}: no reason");
                }
                other => panic!("{fault}: {other:?}"),
            }
            assert!(
                old.gone_within(Duration::from_millis(200)).is_none(),
                "{fault}: the old daemon exited"
            );
            assert_eq!(
                identify(&socket, TIMEOUT).expect("identify").pid,
                old.pid(),
                "{fault}"
            );
            assert!(
                imports_of(old.pid()).is_empty(),
                "{fault}: a new daemon was left running"
            );
            let at = last_tick(&String::from_utf8_lossy(&replay_of(&socket, "count")));
            let deadline = Instant::now() + Duration::from_secs(10);
            let replay = loop {
                let replay = String::from_utf8_lossy(&replay_of(&socket, "count")).into_owned();
                if last_tick(&replay) > at + 50 {
                    break replay;
                }
                assert!(
                    Instant::now() < deadline,
                    "{fault}: the counter stopped at {at}"
                );
                thread::sleep(Duration::from_millis(50));
            };
            assert_unbroken(&replay);
        }
    }

    /// A handover that fails leaves the daemon free to try again.
    #[test]
    fn a_failed_handover_leaves_the_daemon_free_to_hand_over_next_time() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let (_shell, pid) = prompt(&socket, "kept");
        let elsewhere = request("/bin/sh", 5000);
        assert!(matches!(
            hylla_sessions::handover(&socket, &elsewhere, TIMEOUT),
            Err(ClientError::HandoverFailed(_))
        ));
        let new_pid = hand_over(&socket, 10_000).expect("a handover after a failed one");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        assert!(alive(pid));
    }

    /// A handover that panics in the old daemon while it carries the sessions,
    /// with every terminal paused and every client told to move, rolls back as a
    /// failed one does: the asker hears the panic, the old daemon lists every
    /// session, a moved client's terminal echoes a line, and the next handover in
    /// the same daemon, with no fault, carries every session. It fails when the
    /// panic leaves the handover marked as running, so the next one is refused,
    /// when it leaves a terminal paused or a moved client unserved, or when it
    /// ends the old daemon. A release build reads no test fault.
    #[test]
    fn a_handover_that_panics_rolls_back_and_the_next_one_carries_every_session() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, Some("old-panics-once-while-carrying"));
        let count = counter(&socket, "count");
        let (mut typing, pid) = prompt(&socket, "typing");
        let before = list(&socket, TIMEOUT).expect("list");
        let ticks_before = last_tick(&count.text());

        match hand_over(&socket, 10_000) {
            Err(ClientError::HandoverFailed(why)) => {
                // Fixed words: the panic's own message names a session, and no asker reads it.
                assert_eq!(why, "the handover panicked");
            }
            other => panic!("the handover that panics: {other:?}"),
        }
        assert!(
            old.gone_within(Duration::from_millis(200)).is_none(),
            "the old daemon exited after the panic"
        );
        let serving = identify(&socket, TIMEOUT).expect("identify").pid;
        assert_eq!(serving, old.pid(), "another daemon serves after the panic");
        assert!(
            imports_of(old.pid()).is_empty(),
            "a new daemon was left running after the panic"
        );
        assert_eq!(
            carried(list(&socket, TIMEOUT).expect("list after the panic")),
            carried(before.clone())
        );
        typing
            .writer
            .send(b"echo back$((3+4))here\n")
            .expect("send after the panic");
        typing.wait_for("the echo after the panic", |t| t.contains("back7here"));
        count.wait_for("ticks after the panic", |t| {
            last_tick(t) > ticks_before + 100
        });
        assert_unbroken(&count.text());

        let new_pid = hand_over(&socket, 10_000).expect("the handover after the one that panicked");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        assert_eq!(
            carried(list(&socket, TIMEOUT).expect("list in the new daemon")),
            carried(before.clone())
        );
        typing
            .writer
            .send(b"echo new$((5+6))one\n")
            .expect("send to the new daemon");
        typing.wait_for("the echo in the new daemon", |t| t.contains("new11one"));
        let at = last_tick(&count.text());
        count.wait_for("ticks in the new daemon", |t| last_tick(t) > at + 50);
        assert_unbroken(&count.text());
        assert!(count.ended().is_none(), "{:?}", count.ended());
        for listed in before {
            assert!(alive(listed.pid), "{} died", listed.session);
        }
        assert!(alive(pid));
    }

    /// Input a client sent before its session moved reaches the shell before any
    /// it sends after, and none is lost: an 8 MB paste across three handovers
    /// arrives byte for byte. Each handover starts with the reading program
    /// stopped and more input sent than it has taken, so the old daemon still
    /// holds input the shell has not read. The paste is held back until the last
    /// handover, so the reader cannot finish first.
    #[test]
    fn an_eight_megabyte_paste_crosses_three_handovers_byte_for_byte() {
        const SIZE: usize = 8 * MIB;
        const MIB: usize = 1024 * 1024;
        const CHUNK: usize = 64 * 1024;
        // A whole number of chunks. Three rounds of two each stay short of SIZE.
        const HEADROOM: usize = MIB / 2;
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let out = dir.path().join("pasted");
        let mut first = Daemon::start(&socket, None);
        let mut open = shell("paste");
        open.argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!(
                "stty raw -echo; echo re$((1+1))ady; exec head -c {SIZE} > '{}'",
                out.display()
            ),
        ];
        let client = Client::open(&socket, &open, TIMEOUT).expect("open");
        // The shell execs the reader, which keeps its pid.
        let pid = client.attached().pid as libc::pid_t;
        let watching = Watching::start(client);
        watching.wait_for("raw mode", |t| t.contains("re2ady"));

        // Printable bytes and newlines in no repeating run.
        let mut seed: u32 = 0x2545_f491;
        let paste: Arc<Vec<u8>> = Arc::new(
            (0..SIZE)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    match (seed >> 24) as u8 % 96 {
                        95 => b'\n',
                        b => b' ' + b,
                    }
                })
                .collect(),
        );
        let Watching { ended, writer, .. } = watching;
        // The sender sends only up to `allowance`, so the reader cannot take the
        // whole paste and end before the last handover. `sent` counts the bytes
        // of every send that returned.
        let allowance = Arc::new(AtomicUsize::new(0));
        let sent = Arc::new(AtomicUsize::new(0));
        let sending = {
            let paste = paste.clone();
            let (allowance, sent) = (allowance.clone(), sent.clone());
            let mut writer = writer;
            thread::spawn(move || {
                for chunk in paste.chunks(CHUNK) {
                    while sent.load(Ordering::SeqCst) >= allowance.load(Ordering::SeqCst) {
                        // The test has ended and dropped its handle: stop.
                        if Arc::strong_count(&allowance) == 1 {
                            return Ok(writer);
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                    writer.send(chunk)?;
                    sent.fetch_add(chunk.len(), Ordering::SeqCst);
                    // Room for the reading half to take the line for a move.
                    thread::sleep(Duration::from_millis(1));
                }
                Ok::<_, ClientError>(writer)
            })
        };
        let pasted = || std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        let ended_as = || ended.lock().unwrap().clone();
        let signal = |round: usize, sig: libc::c_int| {
            // SAFETY: kill(2) on the paste's own reader, which this test started.
            let done = unsafe { libc::kill(pid, sig) };
            assert_eq!(
                done,
                0,
                "round {round}: kill({sig}) failed with {}; {} bytes arrived; the reader ended: {:?}",
                std::io::Error::last_os_error(),
                pasted(),
                ended_as()
            );
        };
        let mut serving: Option<Adopted> = None;
        for round in 1..=3usize {
            let deadline = Instant::now() + Duration::from_secs(30);
            // Enough for the file to pass this round's mark, and well short of
            // the whole paste.
            allowance.store(round * 2 * MIB + HEADROOM, Ordering::SeqCst);
            while pasted() < (round * 2 * MIB) as u64 {
                assert!(
                    Instant::now() < deadline,
                    "round {round}: the paste stalled at {} bytes; the reader ended: {:?}",
                    pasted(),
                    ended_as()
                );
                thread::sleep(Duration::from_millis(5));
            }
            signal(round, libc::SIGSTOP);
            // More input than the stopped reader has taken. The daemon takes at
            // least one more frame from the socket, so `sent` passes what the
            // reader holds even if it had taken all the rest.
            allowance.fetch_add(HEADROOM, Ordering::SeqCst);
            while sent.load(Ordering::SeqCst) as u64 <= pasted() {
                assert!(
                    Instant::now() < deadline,
                    "round {round}: the stopped reader took all {} bytes sent",
                    sent.load(Ordering::SeqCst)
                );
                thread::sleep(Duration::from_millis(1));
            }
            thread::sleep(Duration::from_millis(300));
            let asking = {
                let socket = socket.clone();
                thread::spawn(move || hand_over(&socket, 10_000))
            };
            thread::sleep(Duration::from_millis(600));
            signal(round, libc::SIGCONT);
            let new_pid = asking
                .join()
                .expect("the asking thread")
                .unwrap_or_else(|e| panic!("round {round}: {e}"));
            let handed = serving.replace(Adopted::new(new_pid));
            match handed {
                Some(adopted) => adopted.handed_over(),
                None => first.handed_over(),
            }
        }
        allowance.store(SIZE, Ordering::SeqCst);
        let _writer = sending
            .join()
            .expect("the sending thread")
            .expect("every chunk sent");
        let deadline = Instant::now() + Duration::from_secs(30);
        let exit = loop {
            if let Some(end) = ended.lock().unwrap().clone() {
                break end;
            }
            assert!(
                Instant::now() < deadline,
                "the reader never finished: {} bytes arrived",
                pasted()
            );
            thread::sleep(Duration::from_millis(10));
        };
        assert!(
            matches!(exit, Ok(Event::Exit(e)) if e.code == Some(0)),
            "{exit:?}"
        );
        let got = std::fs::read(&out).expect("the pasted file");
        let first_difference = got.iter().zip(paste.iter()).position(|(a, b)| a != b);
        assert_eq!(
            (got.len(), first_difference),
            (SIZE, None),
            "the paste arrived as {} bytes",
            got.len()
        );
    }

    /// A shell that has ended but is not yet reaped cannot be watched by the new
    /// daemon; the old one waits for its status and sends it along, or its exit
    /// code is lost.
    #[test]
    fn a_shell_ended_but_not_yet_reaped_keeps_its_exit_code() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        // The new daemon watches only once the shell has ended, and the old
        // daemon reaps it two seconds after it ends: the kernel refuses the watch
        // and the status is not yet known.
        let mut old = Daemon::start(&socket, Some("watch-once-gone,slow-reap"));
        let mut late = Client::open(&socket, &shell("late"), TIMEOUT).expect("open");
        late.send(b"exit 6\n").expect("send");
        drop(late);
        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        let listed = listed_until(&socket, "the late shell ended", |l| {
            l.iter().any(|s| s.session == "late" && s.exited.is_some())
        });
        assert_eq!(
            listed[0].exited.and_then(|e| e.code),
            Some(6),
            "the code of a shell reaped mid-handover: {listed:?}"
        );
    }

    /// A shell stopped by a signal has not ended: a handover carries it like any
    /// other, and it runs on, with its own exit code, once it is continued.
    #[test]
    fn a_stopped_shell_does_not_stall_a_handover() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let (mut stopped, pid) = prompt(&socket, "stopped");
        // SAFETY: kill(2) on the shell this test started.
        assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGSTOP) }, 0);
        // Room for the old daemon to hear of the stop.
        thread::sleep(Duration::from_millis(200));
        let handover = request(&socket_daemon(&socket), 3000);
        let asked = hylla_sessions::handover(&socket, &handover, Duration::from_secs(12));
        // SAFETY: as above.
        assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) }, 0);
        let new_pid = asked.expect("a handover while a shell is stopped");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        stopped
            .writer
            .send(b"exit 9\n")
            .expect("send after the move");
        assert_eq!(exit_code(&stopped), Some(9));
    }

    /// A handover that counts the sessions after a new session is in but before
    /// its opener is attached refuses that opener with the moving words, and the
    /// session stays listed, with its space, in the daemon that serves on. It
    /// fails when the opener is attached or hears no reason, or when the session
    /// or its space is lost.
    #[test]
    fn a_handover_between_an_open_and_its_attach_refuses_the_opener_and_keeps_the_session() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        // The new daemon never answers, so the old one stays counted until the
        // handover's bound and then serves on; the opener waits for the count.
        let faults = "hang-after-ready,open-waits-for-handover";
        let _old = Daemon::start_with(&socket, Some(faults), "30000");
        let opening = {
            let socket = socket.clone();
            let open = Open {
                space: Some("space-7".into()),
                ..shell("caught")
            };
            thread::spawn(move || {
                Client::open(&socket, &open, Duration::from_secs(30)).map(|c| c.attached())
            })
        };
        held_until(&socket, "caught");

        let handed = hand_over(&socket, 4000);
        assert!(
            matches!(handed, Err(ClientError::HandoverFailed(_))),
            "{handed:?}"
        );
        match opening.join().expect("the opening thread") {
            Err(ClientError::Refused(why)) => {
                assert!(why.contains("moving to a newer version"), "{why}");
            }
            other => panic!("the opener was not refused: {other:?}"),
        }
        let listed = list(&socket, TIMEOUT).expect("list");
        let caught: Vec<&Listed> = listed.iter().filter(|l| l.session == "caught").collect();
        assert_eq!(caught.len(), 1, "{listed:?}");
        assert_eq!(caught[0].space.as_deref(), Some("space-7"));
        assert_eq!(caught[0].exited, None, "{listed:?}");
        let mut again = Client::attach(&socket, "caught", TIMEOUT).expect("attach to it");
        assert_eq!(again.attached().space.as_deref(), Some("space-7"));
        again.send(b"echo ca$((1+1))ught\n").expect("send");
        read_until(&mut again, "ca2ught");
    }

    /// A handover that counts the sessions after a new session is in but before
    /// its opener is attached, and then succeeds, carries the session, with its
    /// space, to the new daemon, and the opener is not attached. It fails when the
    /// new daemon loses the session or its space, or when the opener is attached
    /// to a daemon that gave the session up.
    #[test]
    fn a_handover_that_succeeds_between_an_open_and_its_attach_carries_the_session_and_its_space() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start_with(&socket, Some("open-waits-for-handover"), "30000");
        let opening = {
            let socket = socket.clone();
            let open = Open {
                space: Some("space-7".into()),
                ..shell("caught")
            };
            thread::spawn(move || {
                Client::open(&socket, &open, Duration::from_secs(30)).map(|c| c.attached())
            })
        };
        held_until(&socket, "caught");

        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        match opening.join().expect("the opening thread") {
            Err(ClientError::Refused(why)) => {
                assert!(why.contains("moving to a newer version"), "{why}");
            }
            // The old daemon may exit before its refusal reaches the opener.
            Err(ClientError::DaemonGone(_)) => {}
            other => panic!("the opener was not refused: {other:?}"),
        }
        let listed = list(&socket, TIMEOUT).expect("list");
        let caught: Vec<&Listed> = listed.iter().filter(|l| l.session == "caught").collect();
        assert_eq!(caught.len(), 1, "{listed:?}");
        assert_eq!(caught[0].space.as_deref(), Some("space-7"));
        assert_eq!(caught[0].exited, None, "{listed:?}");
        let mut again = Client::attach(&socket, "caught", TIMEOUT).expect("attach to it");
        assert_eq!(again.attached().space.as_deref(), Some("space-7"));
        again.send(b"echo ca$((1+1))ught\n").expect("send");
        read_until(&mut again, "ca2ught");
    }

    /// A handover ends every watch with the old daemon. The new daemon lists every
    /// session it carried at once, with its space, and sends no news of any: an
    /// ordinary one; an assigned one whose creator typed and still held it, so
    /// the old daemon kept it hidden; and an assigned one whose creator had not
    /// typed, listed without another keystroke. A watcher that watches the new
    /// daemon again gets them from the listing, and typing after the move owes
    /// no news of them. It fails when the old daemon shows a held session, when
    /// the watch outlives the old daemon, when a carried session is missing from
    /// the new listing or lost its space, or when one is announced after the new
    /// watch begins; news sent before that watch is not seen here.
    #[test]
    fn a_handover_ends_the_watch_and_the_new_daemon_lists_what_it_carried_with_no_news() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let (_typed, _) = prompt(&socket, "typed");
        let done = Open {
            space: Some("space-3".into()),
            ..shell("done")
        };
        let mut done = match Client::create(&socket, &done, TIMEOUT).expect("create") {
            hylla_sessions::Created::New(client) => Watching::start(*client),
            hylla_sessions::Created::AlreadyThere => panic!("a new session was said to be there"),
        };
        done.writer
            .send(b"echo do$((1+1))ne\n")
            .expect("send before the move");
        done.wait_for("the line", |t| t.contains("do2ne"));
        let assigned = Open {
            space: Some("space-7".into()),
            ..shell("assigned")
        };
        let mut opener = match Client::create(&socket, &assigned, TIMEOUT).expect("create") {
            hylla_sessions::Created::New(client) => Watching::start(*client),
            hylla_sessions::Created::AlreadyThere => panic!("a new session was said to be there"),
        };
        let mut before = hylla_sessions::watch(&socket, TIMEOUT).expect("watch");
        let held: Vec<String> = list(&socket, TIMEOUT)
            .expect("list the old daemon")
            .into_iter()
            .map(|l| l.session)
            .collect();
        assert_eq!(
            held,
            ["typed"],
            "the old daemon showed a session its creator holds"
        );

        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let _new = Adopted::new(new_pid);
        old.handed_over();
        match before.next_opened(TIMEOUT) {
            Err(ClientError::DaemonGone(_)) => {}
            other => panic!("the watch outlived the old daemon: {other:?}"),
        }

        let mut after = hylla_sessions::watch(&socket, TIMEOUT).expect("watch the new daemon");
        // Sorted by space, absent first; each session the old daemon kept hidden
        // takes its place as the new daemon lists it.
        let rows: Vec<(String, Option<String>, Option<u64>)> = list(&socket, TIMEOUT)
            .expect("list")
            .into_iter()
            .map(|l| (l.session, l.space, l.at))
            .collect();
        let space = |s: &str| Some(s.to_owned());
        assert_eq!(
            rows,
            [
                ("typed".to_owned(), None, Some(0)),
                ("done".to_owned(), space("space-3"), Some(0)),
                ("assigned".to_owned(), space("space-7"), Some(0)),
            ]
        );
        // News comes in order: the marker's first means none came for a carried
        // session before it.
        let _mark = Client::open(&socket, &shell("mark"), TIMEOUT).expect("open the marker");
        assert_eq!(news_on(&mut after).session, "mark");

        opener
            .writer
            .send(b"echo as$((1+1))signed\n")
            .expect("send after the move");
        opener.wait_for("the line", |t| t.contains("as2signed"));
        let _second = Client::open(&socket, &shell("mark2"), TIMEOUT).expect("open the marker");
        assert_eq!(news_on(&mut after).session, "mark2");
    }

    /// A creator told to move by a handover that then rolls back, and that never
    /// comes back, keeps its session made for a space hidden only until the
    /// rolled-back daemon's release deadline: until then no listing shows it, no
    /// watcher hears of it and a plain open is refused as not ready; at the
    /// deadline it is news once, listed with its space, and attachable. The
    /// creator here is a client that is never read again, so it never follows. It
    /// fails when such a session stays hidden past the deadline, when it shows
    /// before it, or when it is announced twice. A release build reads no test
    /// fault.
    #[cfg(debug_assertions)]
    #[test]
    fn an_assigned_session_whose_moved_creator_never_comes_back_is_listed_at_the_deadline() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let _old = Daemon::start(&socket, Some("old-rolls-back-after-owned"));
        let assigned = Open {
            space: Some("space-7".into()),
            ..shell("assigned")
        };
        let _creator = match Client::create(&socket, &assigned, TIMEOUT).expect("create") {
            hylla_sessions::Created::New(client) => client,
            hylla_sessions::Created::AlreadyThere => panic!("a new session was said to be there"),
        };

        let handed = hand_over(&socket, HELD_MS);
        assert!(
            matches!(handed, Err(ClientError::HandoverFailed(_))),
            "{handed:?}"
        );
        let mut watching = hylla_sessions::watch(&socket, TIMEOUT).expect("watch");
        let names = |socket: &Path| -> Vec<String> {
            list(socket, TIMEOUT)
                .expect("list")
                .into_iter()
                .map(|l| l.session)
                .collect()
        };
        assert_eq!(
            names(&socket),
            Vec::<String>::new(),
            "shown before the deadline"
        );
        match Client::open(&socket, &assigned, TIMEOUT) {
            Err(ClientError::Refused(why)) => assert!(why.contains("not ready yet"), "{why}"),
            other => panic!(
                "a plain open before the deadline: {:?}",
                other.map(|c| c.attached())
            ),
        }
        // News comes in order: the marker's coming first means none came for the
        // held session before it.
        let _mark = Client::open(&socket, &shell("mark"), TIMEOUT).expect("open the marker");
        assert_eq!(news_on(&mut watching).session, "mark");

        let at_deadline = match watching.next_opened(Duration::from_millis(HELD_MS) + TIMEOUT) {
            Ok(Some(news)) => news,
            other => panic!("no news of the held session by its deadline: {other:?}"),
        };
        assert_eq!(
            (at_deadline.session.as_str(), at_deadline.space.as_deref()),
            ("assigned", Some("space-7"))
        );
        // A terminal with no space lists before every space.
        assert_eq!(names(&socket), ["mark", "assigned"]);
        let mut again =
            Client::attach(&socket, "assigned", TIMEOUT).expect("attach at the deadline");
        again.send(b"echo de$((1+1))adline\n").expect("send");
        read_until(&mut again, "de2adline");
        let _second = Client::open(&socket, &shell("mark2"), TIMEOUT).expect("open the marker");
        assert_eq!(news_on(&mut watching).session, "mark2");
    }

    /// Once a handover has counted the sessions, a connection it had already
    /// accepted may not open, attach to or dismiss one, or the new daemon would
    /// never hear of it. Each is refused with words the app can show, and
    /// nothing changes.
    #[test]
    fn opening_attaching_or_dismissing_while_a_handover_counts_is_refused() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        // The new daemon never answers, so the old one stays counted until its
        // timeout; accepted connections may wait long for their request.
        let _old = Daemon::start_with(&socket, Some("hang-after-ready"), "30000");
        let (_kept, kept_pid) = prompt(&socket, "kept");
        let mut pool: Vec<UnixStream> = Vec::new();
        // In batches well under the listen queue's length, each accepted before
        // the next: connections are accepted in the order they came, so once the
        // listing is answered every connection before it is being served.
        for _ in 0..4 {
            for _ in 0..50 {
                let mut conn = UnixStream::connect(&socket).expect("connect");
                proto::write_json(&mut conn, Tag::Hello, &Hello { protocol: PROTOCOL })
                    .expect("hello");
                pool.push(conn);
            }
            list(&socket, TIMEOUT).expect("list");
        }
        let asking = {
            let socket = socket.clone();
            thread::spawn(move || hand_over(&socket, 4000))
        };
        // Counted once dismissing a session nobody holds is refused rather than
        // answered.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let mut conn = pool.pop().expect("connections enough to see the count");
            let nobody = Dismiss {
                session: "nobody".into(),
                grace_ms: None,
            };
            match ask(&mut conn, Tag::Dismiss, &nobody) {
                (Tag::NoSession, _) => {}
                refused @ (Tag::Refused, _) => {
                    assert_moving(refused, "a dismissal");
                    break;
                }
                (tag, _) => panic!("{tag:?}"),
            }
            assert!(Instant::now() < deadline, "the handover never counted");
            thread::sleep(Duration::from_millis(10));
        }
        let mut next = || pool.pop().expect("a connection");
        assert_moving(ask(&mut next(), Tag::Open, &shell("fresh")), "an open");
        let kept = AttachOnly {
            session: "kept".into(),
            from: None,
        };
        assert_moving(ask(&mut next(), Tag::Attach, &kept), "an attach");
        let kept = Dismiss {
            session: "kept".into(),
            grace_ms: None,
        };
        assert_moving(ask(&mut next(), Tag::Dismiss, &kept), "a dismissal");

        assert!(matches!(
            asking.join().expect("the asking thread"),
            Err(ClientError::HandoverFailed(_))
        ));
        let listed = list(&socket, TIMEOUT).expect("list");
        assert_eq!(
            listed
                .iter()
                .map(|l| l.session.as_str())
                .collect::<Vec<_>>(),
            ["kept"],
            "nothing opened or dismissed: {listed:?}"
        );
        assert!(alive(kept_pid));
        // Rolled back, the daemon opens again.
        Client::open(&socket, &shell("fresh"), TIMEOUT).expect("an open after the rollback");
    }

    /// A terminal moved once by a handover, then closed, ends the job left in
    /// its session, as one never moved does. Catches: an adopted terminal whose
    /// close ends nothing, which after every app update is every terminal.
    #[test]
    fn closing_a_moved_terminal_ends_the_job_left_in_it() {
        a_job_ends_when_its_terminal_closes_after(1);
    }

    /// The same after two moves: the second daemon proves the shell its own and
    /// carries that proof on. Catches: proof carried by the first handover only,
    /// lost at the next.
    #[test]
    fn closing_a_terminal_moved_twice_ends_the_job_left_in_it() {
        a_job_ends_when_its_terminal_closes_after(2);
    }

    /// It fails when a test that fails after a handover leaves the new daemon or
    /// its shells running, when anything but the lifetime channel ends the new
    /// daemon, or when the fixture's end touches a process the fixture did not
    /// start.
    #[test]
    fn a_test_that_fails_after_adoption_ends_its_new_daemon_and_its_shells() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut control = Owned::control();
        let mut old = Daemon::start(&socket, None);
        let mut fifos = [
            fifo_shell(&socket, dir.path(), "one"),
            fifo_shell(&socket, dir.path(), "two"),
        ];
        let new_pid = hand_over(&socket, 10_000).expect("the handover");
        let mut new = Adopted::new(new_pid);
        old.handed_over();
        old.took_by_successor();

        let _end = fail_inside(old, "fails on purpose after adoption");
        let status = nothing_left(&mut new, &mut fifos, &socket, &mut control);
        assert_eq!(
            status.and_then(|s| s.code()),
            Some(3),
            "the new daemon did not end by its channel: {status:?}"
        );
    }

    /// It fails when a test that fails while a new daemon serves on after its old
    /// one died leaves that daemon or its shells running. Nothing but the
    /// lifetime channel ends this daemon: it serves on whatever else happens.
    #[test]
    fn a_test_that_fails_while_the_new_daemon_outlives_its_old_one_ends_it_and_its_shells() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut control = Owned::control();
        let mut old = Daemon::start(&socket, Some("old-dies-after-fds"));
        let mut fifos = [
            fifo_shell(&socket, dir.path(), "one"),
            fifo_shell(&socket, dir.path(), "two"),
        ];
        let asked = hand_over(&socket, 10_000);
        assert!(
            asked.is_err(),
            "the old daemon died before answering: {asked:?}"
        );
        let status = old.gone_within(TIMEOUT).expect("the old daemon never died");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        let new_pid = served_by_other_than(&socket, old.pid());
        let mut new = Adopted::new(new_pid);
        old.took_by_successor();

        let _end = fail_inside(
            old,
            "fails on purpose while the new daemon outlives its old one",
        );
        let status = nothing_left(&mut new, &mut fifos, &socket, &mut control);
        assert_eq!(
            status.and_then(|s| s.code()),
            Some(3),
            "the new daemon did not end by its channel: {status:?}"
        );
    }

    /// It fails when a test that fails mid-handover leaves either daemon or a
    /// shell running, or leaves the asker waiting. The drop ends the old daemon by
    /// its own handle only after the channel reached its end, so that end shows
    /// the old daemon, mid-transfer, exited by itself.
    #[test]
    fn a_test_that_fails_mid_handover_ends_both_daemons() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let log = dir.path().join("old.log");
        let mut control = Owned::control();
        let old = Daemon::start_logged(&socket, Some("hang-after-ready"), &log);
        let mut fifos = [
            fifo_shell(&socket, dir.path(), "one"),
            fifo_shell(&socket, dir.path(), "two"),
        ];
        let asking = {
            let socket = socket.clone();
            thread::spawn(move || hand_over(&socket, 30_000))
        };
        old.took_by_successor();
        let mut new = Adopted::new(new_daemon_in(&log));

        let _end = fail_inside(old, "fails on purpose mid-handover");
        nothing_left(&mut new, &mut fifos, &socket, &mut control);
        let deadline = Instant::now() + EXITING;
        while !asking.is_finished() {
            assert!(Instant::now() < deadline, "the asker still waits");
            thread::sleep(Duration::from_millis(10));
        }
        let asked = asking.join().expect("the asking thread");
        assert!(
            asked.is_err(),
            "a handover to a daemon that ended: {asked:?}"
        );
    }

    /// It fails when a daemon started without the lifetime fault writes on
    /// descriptor 4, closes it, or exits when its other end closes: only a test
    /// that declares the fault ties a daemon to itself.
    #[test]
    fn a_daemon_started_without_the_lifetime_fault_leaves_descriptor_4_alone() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut cmd = Command::new(socket_daemon(&socket));
        cmd.args(["serve", "--socket"])
            .arg(&socket)
            .args([
                "--client-write-timeout-ms",
                "2000",
                "--open-timeout-ms",
                "2000",
                "--input-timeout-ms",
                "2000",
            ])
            .env_remove(FAULT_ENV)
            .stdin(Stdio::null());
        let (child, end) = spawn_with_lifetime(&mut cmd);
        let mut daemon = Owned(child);
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        end.set_read_timeout(Some(QUIET)).expect("read timeout");
        let mut byte = [0u8; 1];
        let read = (&end).read(&mut byte);
        assert!(
            matches!(&read, Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)),
            "the daemon wrote on descriptor 4 or closed it: {read:?}"
        );
        end.shutdown(Shutdown::Write).expect("shut the test's end");
        thread::sleep(QUIET);
        assert!(
            daemon.still_runs(),
            "the daemon exited when descriptor 4 closed"
        );
        // A listing forks nothing, so no shell inherits descriptor 4, which this
        // daemon leaves open across exec.
        list(&socket, TIMEOUT).expect("the daemon still serves");
        let read = (&end).read(&mut byte);
        assert!(
            matches!(&read, Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)),
            "the daemon closed descriptor 4: {read:?}"
        );
        // Its own handle: once it has gone, nothing holds the other end.
        drop(daemon);
        assert!(
            drained(&end, TIMEOUT),
            "something but the daemon held descriptor 4"
        );
    }

    /// It fails when a shell that a tied daemon starts inherits the lifetime
    /// channel: such a shell would keep the channel open after its daemon ended,
    /// and could write on it.
    #[test]
    fn a_shell_of_a_tied_daemon_does_not_inherit_the_lifetime_channel() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let _daemon = Daemon::start(&socket, None);
        let (_fifo, line) = fifo_script(
            &socket,
            dir.path(),
            "probe",
            "if (: >&4) 2>/dev/null; then echo held >&9; else echo free >&9; fi; exec cat",
        );
        assert_eq!(line, "free", "the shell found descriptor 4 open");
    }

    /// It fails when a shell that a daemon which took over starts inherits the
    /// listener the old daemon placed in it: such a shell would hold the socket
    /// open after its daemon ended.
    #[test]
    fn a_shell_of_a_daemon_that_took_over_does_not_inherit_the_listener() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let _new = Adopted::new(hand_over(&socket, 10_000).expect("the handover"));
        old.handed_over();
        let (_fifo, line) = fifo_script(
            &socket,
            dir.path(),
            "probe",
            "if (: >&5) 2>/dev/null; then echo held >&9; else echo free >&9; fi; exec cat",
        );
        assert_eq!(line, "free", "the shell found descriptor 5 open");
    }

    /// It fails when a daemon that took over answers a launch ask with anything but the refusal of
    /// a daemon that hosts no core, or makes a session for it.
    #[test]
    fn a_daemon_that_took_over_refuses_a_launch_ask_and_makes_nothing() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, None);
        let ask = hylla_sessions::AgentLaunchAsk {
            agent_type: "builder".into(),
            name: "ada".into(),
            prompt: "a prompt".into(),
            folder: "/".into(),
            space: None,
            ..hylla_sessions::AgentLaunchAsk::default()
        };
        let refused_unhosted = |when: &str| {
            let before = list(&socket, TIMEOUT).expect("list before").len();
            match hylla_sessions::agent_launch(&socket, &ask, TIMEOUT) {
                Ok(hylla_sessions::AgentLaunchAnswer::Refused { code, .. }) => {
                    assert_eq!(code, hylla_sessions::NOT_HOSTED_CODE, "{when}");
                }
                other => {
                    panic!("{when}: expected the refusal of a daemon with no core, got {other:?}")
                }
            }
            let after = list(&socket, TIMEOUT).expect("list after").len();
            assert_eq!(after, before, "{when}: a session was made");
        };
        refused_unhosted("the daemon that bound the socket");
        let _new = Adopted::new(hand_over(&socket, 10_000).expect("the handover"));
        old.handed_over();
        refused_unhosted("the daemon that took over");
    }
}
