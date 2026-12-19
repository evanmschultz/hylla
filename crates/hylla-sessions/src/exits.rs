//! Exit statuses of shells this daemon did not start. After a handover the
//! shells' parent is the old daemon, or launchd once it exits, so `waitpid`
//! cannot reach them. On macOS the kernel still tells any process that may
//! signal a shell its full wait status, through kqueue's `NOTE_EXITSTATUS`.
//! Linux has no such route for a non-child, so a handover there is refused.
//! An exit probe watches one adopted shell on its own, so a close can ask at
//! once whether that shell still holds its pid.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use crate::proto::Exited;

/// What an exit probe can say of its process now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProbeState {
    /// Its exit has not been posted: it holds its pid.
    Running,
    /// Its exit was posted, or it was gone when the watch was set.
    // Only the macOS probe constructs it; the shared readers and the tests match and build it everywhere.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Exited,
    /// The watch failed; nothing is known, and nothing may be assumed.
    Unknown(String),
}

/// A synchronous observer of one process's exit. Once it says `Exited` or
/// `Unknown` it says so for ever. It never records an exit: that stays the
/// board's and the waiter's work.
pub(crate) trait Probe {
    fn poll(&self) -> ProbeState;
}

/// Exit statuses by pid, as they become known, for whoever waits on one.
#[derive(Default)]
pub struct Board {
    known: Mutex<HashMap<u32, Exited>>,
    changed: Condvar,
}

impl Board {
    pub fn post(&self, pid: u32, exited: Exited) {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(pid, exited);
        self.changed.notify_all();
    }

    pub fn get(&self, pid: u32) -> Option<Exited> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&pid)
            .copied()
    }

    /// Blocks until `pid`'s status is posted, or until `deadline` if given.
    pub fn wait(&self, pid: u32, deadline: Option<Instant>) -> Option<Exited> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(exited) = known.get(&pid) {
                return Some(*exited);
            }
            known = match deadline {
                None => self
                    .changed
                    .wait(known)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return None;
                    }
                    self.changed
                        .wait_timeout(known, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::ptr;

    use super::*;

    /// A wait status as the shell's exit.
    fn decode(status: libc::c_int) -> Exited {
        if libc::WIFEXITED(status) {
            Exited {
                code: Some(libc::WEXITSTATUS(status)),
                signal: None,
            }
        } else if libc::WIFSIGNALED(status) {
            Exited {
                code: None,
                signal: Some(libc::WTERMSIG(status)),
            }
        } else {
            Exited {
                code: None,
                signal: None,
            }
        }
    }

    pub struct Watcher {
        kq: OwnedFd,
    }

    fn event(pid: u32, flags: u16) -> libc::kevent {
        libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags,
            fflags: libc::NOTE_EXIT | libc::NOTE_EXITSTATUS,
            data: 0,
            udata: ptr::null_mut(),
        }
    }

    impl Watcher {
        pub fn new() -> io::Result<Self> {
            let _opening = crate::pty::opening();
            // SAFETY: kqueue takes no arguments.
            let fd = unsafe { libc::kqueue() };
            if fd == -1 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: kqueue succeeded, so the descriptor is open and ours.
            let kq = unsafe { OwnedFd::from_raw_fd(fd) };
            crate::pty::close_on_exec(&kq)?;
            Ok(Self { kq })
        }

        /// Starts watching `pid`; the error is the errno the kernel gave:
        /// ESRCH for a shell already gone (a zombie included), EACCES for
        /// one this user may not signal.
        pub fn watch(&self, pid: u32) -> Result<(), i32> {
            let change = event(pid, libc::EV_ADD | libc::EV_RECEIPT | libc::EV_ONESHOT);
            let mut out = event(pid, 0);
            let zero = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: one change and one result slot, both live locals.
            let n = unsafe { libc::kevent(self.kq.as_raw_fd(), &change, 1, &mut out, 1, &zero) };
            if n == -1 {
                return Err(io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO));
            }
            // EV_RECEIPT answers every change with EV_ERROR; data 0 is success.
            match (n, out.data) {
                (1, 0) => Ok(()),
                (1, errno) => Err(i32::try_from(errno).unwrap_or(libc::EIO)),
                _ => Err(libc::EIO),
            }
        }

        /// Posts each watched shell's status to `board` as it exits, for as
        /// long as the daemon runs.
        pub fn run(self, board: Arc<Board>) -> io::Result<()> {
            std::thread::Builder::new()
                .name("hylla-sessions-exits".into())
                .spawn(move || {
                    let mut events = [event(0, 0); 16];
                    loop {
                        // SAFETY: a result array of its own length, no changes.
                        let n = unsafe {
                            libc::kevent(
                                self.kq.as_raw_fd(),
                                ptr::null(),
                                0,
                                events.as_mut_ptr(),
                                events.len() as libc::c_int,
                                ptr::null(),
                            )
                        };
                        if n == -1 {
                            let e = io::Error::last_os_error();
                            if e.kind() == io::ErrorKind::Interrupted {
                                continue;
                            }
                            crate::daemon::log_line(&format!(
                                "hylla-sessions: watching adopted shells failed: {e}; their \
                                 exits are now reported without a code"
                            ));
                            return;
                        }
                        for ev in &events[..usize::try_from(n).unwrap_or(0)] {
                            if ev.fflags & libc::NOTE_EXIT == 0 {
                                continue;
                            }
                            let pid = u32::try_from(ev.ident).unwrap_or(0);
                            let status = libc::c_int::try_from(ev.data).unwrap_or(0);
                            board.post(pid, decode(status));
                        }
                    }
                })
                .map(drop)
        }
    }

    /// One process's exit, watched on a kqueue of its own. The watch is bound
    /// to the process one pid lookup found when it was set, and never to a
    /// later process on the same number. The kernel posts the exit to it
    /// before the process is a zombie, or, where the exit is not posted to
    /// it, the reap, and both come before its pid can be freed: while a poll
    /// finds neither, the pid is still that process's.
    pub(crate) struct ExitProbe {
        pid: u32,
        /// `None` when no watch was set. Read only while the state is
        /// `Running`; it closes with the probe.
        kq: Option<OwnedFd>,
        /// Held across each read of the queue: the exit is handed out once,
        /// so it must be latched before another poll can look.
        state: Mutex<ProbeState>,
    }

    /// The kernel's note that a process was reaped, as `sys/event.h`
    /// defines it. A traced process can post its exit to its tracer alone,
    /// so a watch that is not its parent may never see it; its reap is
    /// posted to every watch, before its pid is freed.
    pub(super) const NOTE_REAP: u32 = 0x1000_0000;

    /// What a probe asks for: the exit, or failing that the reap.
    const EXIT_OR_REAP: u32 = libc::NOTE_EXIT | NOTE_REAP;

    fn exit_event(pid: u32, flags: u16, fflags: u32) -> libc::kevent {
        libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags,
            // No NOTE_EXITSTATUS: the status needs a right a plain watch
            // does not, and the board already carries it.
            fflags,
            data: 0,
            udata: ptr::null_mut(),
        }
    }

    const NOW: libc::timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };

    impl ExitProbe {
        /// Watches `pid` from now on. A process already exiting, a zombie or
        /// none at all refuses the watch with ESRCH: `Exited`. Any other
        /// failure is `Unknown`.
        pub(crate) fn watch(pid: u32) -> Self {
            Self::watch_for(pid, EXIT_OR_REAP)
        }

        /// Watches `pid` for the notes `fflags` names alone.
        pub(super) fn watch_for(pid: u32, fflags: u32) -> Self {
            let kq = {
                let _opening = crate::pty::opening();
                // SAFETY: kqueue takes no arguments.
                let fd = unsafe { libc::kqueue() };
                if fd == -1 {
                    let e = io::Error::last_os_error();
                    return Self::latched(pid, ProbeState::Unknown(format!("no kqueue: {e}")));
                }
                // SAFETY: kqueue succeeded, so the descriptor is open and ours.
                let kq = unsafe { OwnedFd::from_raw_fd(fd) };
                if let Err(e) = crate::pty::close_on_exec(&kq) {
                    return Self::latched(pid, ProbeState::Unknown(format!("its kqueue: {e}")));
                }
                kq
            };
            let change = exit_event(
                pid,
                libc::EV_ADD | libc::EV_RECEIPT | libc::EV_ONESHOT,
                fflags,
            );
            let mut out = exit_event(pid, 0, 0);
            // SAFETY: one change and one result slot, both live locals.
            let n = unsafe { libc::kevent(kq.as_raw_fd(), &change, 1, &mut out, 1, &NOW) };
            let errno = if n == -1 {
                io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO)
            } else if n == 1 {
                // EV_RECEIPT answers the change with EV_ERROR; data 0 is
                // success. A copy: the struct is packed.
                let data = { out.data };
                i32::try_from(data).unwrap_or(libc::EIO)
            } else {
                libc::EIO
            };
            match errno {
                0 => Self {
                    pid,
                    kq: Some(kq),
                    state: Mutex::new(ProbeState::Running),
                },
                libc::ESRCH => Self::latched(pid, ProbeState::Exited),
                e => Self::latched(
                    pid,
                    ProbeState::Unknown(format!(
                        "setting its exit watch: {}",
                        io::Error::from_raw_os_error(e)
                    )),
                ),
            }
        }

        fn latched(pid: u32, state: ProbeState) -> Self {
            Self {
                pid,
                kq: None,
                state: Mutex::new(state),
            }
        }

        /// Puts `kq` where the probe's queue was and returns that one, so a
        /// test can break the descriptor and mend it again.
        #[cfg(test)]
        pub(crate) fn swap_queue(&mut self, kq: Option<OwnedFd>) -> Option<OwnedFd> {
            std::mem::replace(&mut self.kq, kq)
        }
    }

    impl Probe for ExitProbe {
        fn poll(&self) -> ProbeState {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if *state != ProbeState::Running {
                return state.clone();
            }
            let next = match &self.kq {
                None => ProbeState::Unknown("its exit watch is gone".into()),
                Some(kq) => loop {
                    let mut out = exit_event(self.pid, 0, 0);
                    // SAFETY: no changes and one result slot, a live local.
                    let n =
                        unsafe { libc::kevent(kq.as_raw_fd(), ptr::null(), 0, &mut out, 1, &NOW) };
                    // Copies: the struct is packed.
                    let (flags, fflags, data) = ({ out.flags }, { out.fflags }, { out.data });
                    let (ident, filter) = ({ out.ident }, { out.filter });
                    match n {
                        0 => break ProbeState::Running,
                        // Only this probe's own watch may speak: an event for
                        // another filter or another process proves nothing.
                        1 if filter != libc::EVFILT_PROC
                            || ident != self.pid as libc::uintptr_t =>
                        {
                            break ProbeState::Unknown(format!(
                                "an event of filter {filter} for {ident}, not its exit watch"
                            ));
                        }
                        1 if flags & libc::EV_ERROR != 0 => {
                            break ProbeState::Unknown(format!(
                                "its exit watch: {}",
                                io::Error::from_raw_os_error(i32::try_from(data).unwrap_or(0))
                            ));
                        }
                        1 if fflags & EXIT_OR_REAP != 0 => break ProbeState::Exited,
                        1 => break ProbeState::Unknown("an event that was not its exit".into()),
                        _ => {
                            let e = io::Error::last_os_error();
                            if e.kind() != io::ErrorKind::Interrupted {
                                break ProbeState::Unknown(format!("its exit watch: {e}"));
                            }
                        }
                    }
                },
            };
            if let ProbeState::Unknown(why) = &next {
                crate::daemon::log_line(&format!(
                    "hylla-sessions: pid {}: cannot tell whether it has exited ({why}); a close \
                     of its terminal ends nothing left in its session",
                    self.pid
                ));
            }
            *state = next.clone();
            next
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

    /// No process-exit watch for a non-child here, and no handover either.
    pub(crate) struct ExitProbe;

    impl ExitProbe {
        pub(crate) fn watch(_pid: u32) -> Self {
            Self
        }
    }

    impl Probe for ExitProbe {
        fn poll(&self) -> ProbeState {
            ProbeState::Unknown("this system cannot watch a process it did not start".into())
        }
    }

    pub struct Watcher;

    impl Watcher {
        pub fn new() -> io::Result<Self> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this system gives a process that is not a shell's parent no exit status, so \
                 a handover would lose every exit code",
            ))
        }

        pub fn watch(&self, _pid: u32) -> Result<(), i32> {
            Err(libc::ENOSYS)
        }

        pub fn run(self, _board: Arc<Board>) -> io::Result<()> {
            Ok(())
        }
    }
}

pub(crate) use imp::ExitProbe;
pub use imp::Watcher;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::io::Write;
    use std::os::fd::OwnedFd;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use super::*;

    /// A child this test owns, ended through its handle and reaped on every
    /// path. Until then its pid names nobody else.
    struct Owned(Child);

    impl Drop for Owned {
        fn drop(&mut self) {
            let _ = self.0.kill(); // already gone is fine
            let _ = self.0.wait(); // reaps it; nothing to report either way
        }
    }

    fn sleeper() -> Owned {
        Owned(Command::new("/bin/sleep").arg("30").spawn().unwrap())
    }

    /// The probe's answer once it is no longer `Running`, or `Running` after
    /// five seconds of polls.
    fn settled(probe: &ExitProbe) -> ProbeState {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = probe.poll();
            if state != ProbeState::Running || Instant::now() >= deadline {
                return state;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A pid no process has reads as exited: the watch is refused with
    /// ESRCH. That is the safe reading: `Exited` only denies a capture, and
    /// records no exit, so a missing shell is never taken as one still
    /// holding its number. Catches: a refused watch read as a running shell.
    #[test]
    fn a_probe_on_a_missing_pid_says_exited() {
        // pid_t is 32-bit and no system hands out its largest value.
        let probe = ExitProbe::watch(i32::MAX as u32);
        assert_eq!(probe.poll(), ProbeState::Exited);
        assert_eq!(probe.poll(), ProbeState::Exited);
    }

    mod real_program {
        use super::*;

        /// A child that has exited and is not yet reaped refuses the watch, so a
        /// probe set on it says exited at once. Catches: a probe that a zombie,
        /// still holding its pid, passes as running.
        #[test]
        fn a_probe_set_on_an_exited_unreaped_child_says_exited() {
            let mut child = sleeper();
            // Ends our own child through its handle; it stays unreaped.
            child.0.kill().unwrap();
            crate::pty::wait_exited(child.0.id()).unwrap();
            let probe = ExitProbe::watch(child.0.id());
            assert_eq!(probe.poll(), ProbeState::Exited);
        }

        /// A probe on a live child says running; once the child is ended, and
        /// before it is reaped, it says exited, and goes on saying so though the
        /// kernel hands the event out once. Catches: a probe that misses an exit
        /// until the reap, or forgets one it has read.
        #[test]
        fn a_probe_says_exited_before_the_reap_and_stays_so() {
            let mut child = sleeper();
            let probe = ExitProbe::watch(child.0.id());
            assert_eq!(probe.poll(), ProbeState::Running);
            // Ends our own child through its handle; reaped only on drop.
            child.0.kill().unwrap();
            assert_eq!(settled(&probe), ProbeState::Exited);
            assert_eq!(probe.poll(), ProbeState::Exited);
        }

        /// A probe whose queue cannot be read says it cannot tell, and goes on
        /// saying so once the queue is whole again, where a fresh probe on the
        /// same live child says running. Catches: a read error taken as running,
        /// or one forgotten by the next poll.
        #[test]
        fn a_broken_probe_says_unknown_and_stays_so() {
            let child = sleeper();
            let mut probe = ExitProbe::watch(child.0.id());
            let null = OwnedFd::from(std::fs::File::open("/dev/null").unwrap());
            let queue = probe.swap_queue(Some(null));
            assert!(matches!(probe.poll(), ProbeState::Unknown(_)));
            probe.swap_queue(queue);
            assert!(matches!(probe.poll(), ProbeState::Unknown(_)));
            // The control: the child still runs.
            assert_eq!(ExitProbe::watch(child.0.id()).poll(), ProbeState::Running);
        }

        /// A watch for the reap alone, set by this test on a process whose parent
        /// has gone, so launchd reaps it, is told of that reap. This is the note a
        /// probe falls back on when an exit is posted to a tracer alone. Catches:
        /// a kernel that refuses the note, or posts it only to the parent.
        #[test]
        fn a_reap_is_posted_to_a_watch_that_is_not_the_parent() {
            // The shell starts the sleep and exits at once, so the sleep's
            // parent is launchd before the watch is set. It ends by itself.
            let out = Command::new("/bin/sh")
                .args(["-c", "/bin/sleep 1 </dev/null >/dev/null 2>&1 & echo $!"])
                .stdout(Stdio::piped())
                .output()
                .unwrap();
            let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
            let probe = ExitProbe::watch_for(pid, imp::NOTE_REAP);
            // The control: the sleep runs, and the watch did not fire at once.
            // The forked shell may not have run its exec yet, so its name is
            // waited for.
            assert_eq!(probe.poll(), ProbeState::Running);
            let deadline = Instant::now() + Duration::from_millis(500);
            while crate::process::name(pid).as_deref() != Some("sleep") {
                assert!(Instant::now() < deadline, "the child never ran sleep");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(settled(&probe), ProbeState::Exited);
        }

        /// An exec in the watched child keeps its probe running: the watch is
        /// on the process, not on the program it runs. Its exit after the exec
        /// is still seen. Catches: a probe that reads an exec as an exit, which
        /// would refuse every shell that exec'd a program.
        #[test]
        fn an_exec_in_the_watched_child_keeps_its_probe_running() {
            let mut child = Owned(
                Command::new("/bin/sh")
                    .args(["-c", "read x; exec /bin/sleep 30"])
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap(),
            );
            let pid = child.0.id();
            let probe = ExitProbe::watch(pid);
            assert_eq!(probe.poll(), ProbeState::Running);
            child.0.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while crate::process::name(pid).as_deref() != Some("sleep") {
                assert!(Instant::now() < deadline, "the child never ran sleep");
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(probe.poll(), ProbeState::Running);
            // Ends our own child through its handle; reaped only on drop.
            child.0.kill().unwrap();
            assert_eq!(settled(&probe), ProbeState::Exited);
        }
    }
}
