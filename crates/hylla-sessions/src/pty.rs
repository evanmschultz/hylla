//! Opening a PTY and starting a shell on it, with the calls std does not
//! expose. Mirrors what `portable-pty` does on unix, so a shell started here
//! behaves as one the app starts today.

use std::fs::File;
#[cfg(test)]
use std::io::Read;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::proto::Open;

/// Held by every session's spawn from `openpty` until its shell is forked.
/// `openpty` hands back descriptors without close-on-exec, and a shell that
/// another spawn forked before they were marked would inherit this session's
/// PTY and keep it open after its own shell exits. The forks are the other
/// side of the race, so they must hold the lock too, as must every other
/// place this daemon makes a descriptor that close-on-exec is set on after.
pub(crate) static OPENING: Mutex<()> = Mutex::new(());

pub(crate) fn opening() -> std::sync::MutexGuard<'static, ()> {
    OPENING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The lock every fork in this daemon holds while a descriptor may still be
/// open without close-on-exec, for other code in the daemon's process that
/// forks or makes such descriptors. A poisoned lock is still the lock: take
/// it with `unwrap_or_else(PoisonError::into_inner)`, as the daemon does.
///
/// Every session's open and every handover waits on it, so hold it only from
/// making a descriptor to its close-on-exec mark or to the fork, as the
/// daemon does. Never hold it across I/O or a call to the daemon.
pub fn fork_lock() -> &'static Mutex<()> {
    &OPENING
}

pub struct Pty {
    pub master: File,
    pub child: Child,
}

pub fn spawn(open: &Open) -> io::Result<Pty> {
    let (program, args) = open
        .argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "argv is empty"))?;
    let opening = opening();
    let (master, slave) = open_pty(open.cols, open.rows)?;

    let mut cmd = Command::new(program);
    // Exactly the client's environment: the daemon's own is whatever the
    // launch that started it had, which may be long gone or someone else's.
    cmd.args(args)
        .env_clear()
        .envs(open.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    if let Some(cwd) = &open.cwd {
        cmd.current_dir(cwd);
    }
    // SAFETY: the closure runs in the forked child before exec and calls only
    // async-signal-safe functions (signal, sigprocmask, setsid, ioctl).
    unsafe {
        cmd.pre_exec(|| {
            // A daemon's inherited dispositions and mask must not reach the
            // shell, or Ctrl-C and job control silently stop working.
            for signo in [
                libc::SIGCHLD,
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGALRM,
            ] {
                libc::signal(signo, libc::SIG_DFL);
            }
            let empty: libc::sigset_t = std::mem::zeroed();
            libc::sigprocmask(libc::SIG_SETMASK, &empty, ptr::null_mut());
            // A new session with the PTY as its controlling terminal, so the
            // shell gets SIGHUP when the daemon goes and SIGWINCH on resize.
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            #[allow(clippy::cast_lossless)]
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    drop(opening);
    // The Command still holds the parent's copies of the slave; the master
    // sees EOF only once every slave copy outside the shell is closed.
    drop(cmd);
    // Non-blocking, so a shell that stops reading its input can hold a
    // writer for at most the declared input timeout. The flag lives on the
    // master's open file, which every clone of it shares; the shell holds
    // only the slave and never sees it.
    // SAFETY: fcntl on a descriptor this function owns.
    let set = unsafe {
        let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
        flags != -1
            && libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) != -1
    };
    if !set {
        let err = io::Error::last_os_error();
        let mut child = child;
        if let Err(e) = child.kill().and_then(|()| child.wait().map(drop)) {
            return Err(io::Error::other(format!(
                "{err}; and the shell it had started could not be stopped: {e}"
            )));
        }
        return Err(err);
    }
    Ok(Pty {
        master: File::from(master),
        child,
    })
}

/// Waits until `fd` is ready for `events` or `deadline` passes; false means
/// the deadline passed first. `None` waits for as long as it takes.
fn wait(fd: BorrowedFd<'_>, events: libc::c_short, deadline: Option<Instant>) -> io::Result<bool> {
    loop {
        let timeout_ms = match deadline {
            None => -1,
            Some(at) => {
                let left = at.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(false);
                }
                // Rounded up, so a sub-millisecond remainder is a real wait
                // and not a spin of zero-length polls.
                libc::c_int::try_from(left.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX)
            }
        };
        let mut pfd = libc::pollfd {
            fd: fd.as_raw_fd(),
            events,
            revents: 0,
        };
        // SAFETY: one pollfd, a live local, as poll(2) takes.
        match unsafe { libc::poll(&mut pfd, 1, timeout_ms) } {
            -1 => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
            0 => {}
            _ if pfd.revents & libc::POLLNVAL != 0 => {
                return Err(io::Error::other("poll: the PTY descriptor is not open"));
            }
            // A hangup or error counts as ready: the read or write that
            // follows reports what actually happened.
            _ => return Ok(true),
        }
    }
}

/// One read of the shell's output, waiting as long as it takes.
#[cfg(test)]
pub fn read_output(master: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match master.read(buf) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                wait(master.as_fd(), libc::POLLIN, None)?;
            }
            other => return other,
        }
    }
}

/// What woke a reader.
pub enum Woke {
    /// The shell's output: a read may follow, or report what happened.
    Output,
    /// The reader's own wake pipe: it has been told something.
    Told,
}

/// Waits, for as long as it takes, until the shell has output or the
/// reader is told something through `wake`. Told wins a tie, so a reader
/// asked to stop never takes one more read first.
pub fn wait_output(master: BorrowedFd<'_>, wake: BorrowedFd<'_>) -> io::Result<Woke> {
    loop {
        let mut fds = [
            libc::pollfd {
                fd: master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: two pollfds in a live local array, as poll(2) takes.
        match unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } {
            -1 => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
            0 => {}
            _ if fds[1].revents != 0 => return Ok(Woke::Told),
            _ if fds[0].revents & libc::POLLNVAL != 0 => {
                return Err(io::Error::other("poll: the PTY descriptor is not open"));
            }
            _ => return Ok(Woke::Output),
        }
    }
}

/// A pipe a thread blocked in `poll` can be woken through. Both ends are
/// non-blocking and close-on-exec: a shell never inherits one.
pub struct Wake {
    read: OwnedFd,
    write: OwnedFd,
}

impl Wake {
    pub fn new() -> io::Result<Self> {
        let _opening = opening();
        let mut fds = [-1; 2];
        // SAFETY: pipe(2) writes two descriptors into a live local array.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: pipe succeeded, so both are open and owned by nobody else.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        for fd in [&read, &write] {
            close_on_exec(fd)?;
            set_nonblocking(fd.as_raw_fd())?;
        }
        Ok(Self { read, write })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.read.as_fd()
    }

    /// A full pipe already wakes its reader, so a refused byte is no loss.
    pub fn ring(&self) {
        // SAFETY: one byte from a live local to a descriptor this owns.
        unsafe { libc::write(self.write.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
    }

    /// Empties the pipe, so the next wait blocks until the next ring.
    pub fn drain(&self) {
        let mut buf = [0u8; 64];
        // SAFETY: reads into a live local buffer of its own length.
        while unsafe { libc::read(self.read.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {
        }
    }
}

pub(crate) fn set_nonblocking(fd: std::os::fd::RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor the caller holds open.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags != -1 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) != -1
    };
    if set {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Points `fd` at `/dev/null` in place, so the PTY master it held loses one
/// reference while the number stays open and can never be reused under
/// another thread that still uses it. Once no descriptor holds the master,
/// the kernel hangs the terminal up: its shell gets SIGHUP, as when a
/// terminal window closes. Unlike a signal by pid, this cannot reach a
/// stranger that reused the pid of a shell already reaped.
pub fn let_go_of_master(fd: std::os::fd::RawFd) -> io::Result<()> {
    let _opening = opening();
    let null = File::open("/dev/null")?;
    // SAFETY: dup2 onto a descriptor the caller holds open; the old file it
    // named is released atomically.
    if unsafe { libc::dup2(null.as_raw_fd(), fd) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // dup2 clears close-on-exec on its target.
    // SAFETY: fcntl on the descriptor dup2 just made.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Debug)]
pub enum InputError {
    /// The shell took none of `undelivered` within the timeout.
    Stalled {
        undelivered: usize,
    },
    Io(io::Error),
}

/// Writes all of `bytes` to the shell. The timeout counts from the last byte
/// the shell took, so a slow but reading shell is never cut off.
pub fn write_input(master: &mut File, bytes: &[u8], timeout: Duration) -> Result<(), InputError> {
    write_input_with(master, bytes, timeout, Instant::now, |master, deadline| {
        wait(master.as_fd(), libc::POLLOUT, Some(deadline))
    })
}

fn write_input_with<W: Write>(
    master: &mut W,
    mut bytes: &[u8],
    timeout: Duration,
    mut now: impl FnMut() -> Instant,
    mut ready: impl FnMut(&mut W, Instant) -> io::Result<bool>,
) -> Result<(), InputError> {
    let mut deadline = now() + timeout;
    while !bytes.is_empty() {
        match master.write(bytes) {
            Ok(0) => return Err(InputError::Io(io::ErrorKind::WriteZero.into())),
            Ok(n) => {
                bytes = &bytes[n..];
                deadline = now() + timeout;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if !ready(master, deadline).map_err(InputError::Io)? {
                    return Err(InputError::Stalled {
                        undelivered: bytes.len(),
                    });
                }
            }
            Err(e) => return Err(InputError::Io(e)),
        }
    }
    Ok(())
}

/// Sets the PTY's size; the kernel sends SIGWINCH to the shell's foreground
/// process group.
pub fn set_size(master: &File, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCSWINSZ reads one winsize from a live local.
    #[allow(clippy::cast_lossless)]
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The PTY's size as `(cols, rows)`.
pub fn get_size(master: &File) -> io::Result<(u16, u16)> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes one winsize into a live local.
    #[allow(clippy::cast_lossless)]
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCGWINSZ as _, &mut size) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok((size.ws_col, size.ws_row))
}

/// Returns once `pid` has exited, leaving it unreaped: until the caller reaps
/// it, the pid cannot be reused, so a signal sent meanwhile cannot reach a
/// stranger.
///
/// macOS's `waitid` also returns for a child that only stopped or continued,
/// whatever the options ask; the caller's reap would then block, holding the
/// status every handover reads, until the shell really ends. kqueue's
/// `NOTE_EXIT` fires on the exit alone, and a child already gone refuses the
/// watch with ESRCH.
#[cfg(target_os = "macos")]
pub fn wait_exited(pid: u32) -> io::Result<()> {
    let kq = {
        let _opening = opening();
        // SAFETY: kqueue takes no arguments.
        let fd = unsafe { libc::kqueue() };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: kqueue succeeded, so the descriptor is open and ours.
        let kq = unsafe { OwnedFd::from_raw_fd(fd) };
        close_on_exec(&kq)?;
        kq
    };
    let watch = libc::kevent {
        ident: pid as libc::uintptr_t,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: ptr::null_mut(),
    };
    // SAFETY: one change and no result slots, from a live local.
    if unsafe { libc::kevent(kq.as_raw_fd(), &watch, 1, ptr::null_mut(), 0, ptr::null()) } == -1 {
        let e = io::Error::last_os_error();
        return if e.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(e)
        };
    }
    let mut fired = watch;
    loop {
        // SAFETY: no changes and one result slot, a live local. The exit is
        // the only event registered, so any event is it.
        let n = unsafe { libc::kevent(kq.as_raw_fd(), ptr::null(), 0, &mut fired, 1, ptr::null()) };
        if n == 1 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if n == -1 && e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn wait_exited(pid: u32) -> io::Result<()> {
    let id = libc::id_t::from(pid);
    loop {
        // SAFETY: waitid writes one siginfo_t into a zeroed live local.
        let rc = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if rc == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// How long [`exited_unreaped_once_gone`] asks again for a status.
const ZOMBIE_SETTLE: Duration = Duration::from_millis(100);

/// The exit status of child `pid`, which [`wait_exited`] has seen exit, read
/// without reaping it. macOS tells the exit before the child is a zombie,
/// and `waitid` reads a status only from a zombie, so a read that finds
/// none asks again each millisecond, for at most [`ZOMBIE_SETTLE`].
pub(crate) fn exited_unreaped_once_gone(pid: u32) -> Option<crate::proto::Exited> {
    let deadline = Instant::now() + ZOMBIE_SETTLE;
    loop {
        let exited = exited_unreaped(pid);
        if exited.is_some() || Instant::now() >= deadline {
            return exited;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The exit status of child `pid`, read without reaping it, so the pid
/// stays the child's until the caller reaps it. `None` while it has not
/// exited, or when the system will not say.
pub(crate) fn exited_unreaped(pid: u32) -> Option<crate::proto::Exited> {
    let id = libc::id_t::from(pid);
    // SAFETY: siginfo_t is plain data, so all zeroes is a valid value.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: waitid writes one siginfo_t into a live local.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                id,
                &mut info,
                libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
            )
        };
        if rc == 0 {
            break;
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return None;
        }
    }
    // With WNOHANG and no exit yet, nothing is written.
    if info.si_signo != libc::SIGCHLD {
        return None;
    }
    // SAFETY: waitid filled in a SIGCHLD record, which carries the status.
    let status = unsafe { info.si_status() };
    match info.si_code {
        // The low eight bits are the code, as a reap reads it.
        libc::CLD_EXITED => Some(crate::proto::Exited {
            code: Some(status & 0xff),
            signal: None,
        }),
        libc::CLD_KILLED | libc::CLD_DUMPED => Some(crate::proto::Exited {
            code: None,
            signal: Some(status),
        }),
        _ => None,
    }
}

fn open_pty(cols: u16, rows: u16) -> io::Result<(OwnedFd, OwnedFd)> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // Apple's openpty takes the terminal settings and size as `*mut`,
    // glibc's as `*const`; both only read them.
    #[cfg(target_os = "macos")]
    let mut size = size;
    #[cfg(target_os = "macos")]
    let (termp, winp) = (ptr::null_mut::<libc::termios>(), &mut size);
    #[cfg(not(target_os = "macos"))]
    let (termp, winp) = (ptr::null::<libc::termios>(), &size);
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: every pointer is to a live local or null, as openpty(3) allows.
    let rc = unsafe { libc::openpty(&mut master, &mut slave, ptr::null_mut(), termp, winp) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openpty succeeded, so both are open descriptors owned by nobody else.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    close_on_exec(&master)?;
    close_on_exec(&slave)?;
    Ok((master, slave))
}

pub(crate) fn close_on_exec(fd: &impl AsRawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor this function borrows.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
    if flags == -1
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, flags | libc::FD_CLOEXEC) } == -1
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    fn run(argv: &[&str]) -> Open {
        Open {
            session: "t".into(),
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            cwd: None,
            env: vec![],
            cols: 80,
            rows: 24,
            ring_bytes: 1024,
            space: None,
            name: None,
            name_max_chars: None,
            requested_space: None,
        }
    }

    /// Everything the shell printed, until the PTY's last slave closes.
    fn drain(master: &mut File) -> String {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match read_output(master, &mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if e.raw_os_error() == Some(libc::EIO) => break,
                Err(e) => panic!("reading the PTY: {e}"),
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Script only the OS write/readiness boundary; the production loop must
    /// renew its inactivity deadline without relying on reader scheduling.
    #[test]
    fn input_a_slow_but_reading_shell_takes_is_never_cut_off() {
        use std::cell::Cell;

        struct Reader {
            blocked: bool,
            received: Vec<u8>,
        }
        impl Write for Reader {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.blocked {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                self.blocked = true;
                self.received.push(bytes[0]);
                Ok(1)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let start = Instant::now();
        let clock = Cell::new(start);
        let timeout = Duration::from_millis(400);
        let mut reader = Reader {
            blocked: true,
            received: Vec::new(),
        };
        let input = b"slow input arrives whole";
        let mut waits = 0;
        write_input_with(
            &mut reader,
            input,
            timeout,
            || clock.get(),
            |reader, deadline| {
                assert_eq!(deadline, clock.get() + timeout);
                clock.set(clock.get() + Duration::from_millis(300));
                reader.blocked = false;
                waits += 1;
                Ok(true)
            },
        )
        .expect("every wait permits progress before its deadline");
        assert_eq!(reader.received, input);
        assert_eq!(waits, input.len());
        assert!(clock.get().duration_since(start) > timeout * 2);
    }

    mod real_wait {
        use super::*;

        #[test]
        fn input_resumes_when_the_real_pty_reader_drains_it() {
            let (master, slave) = open_pty(80, 24).expect("openpty");
            // SAFETY: termios acts only on this test's live slave descriptor.
            unsafe {
                let mut mode: libc::termios = std::mem::zeroed();
                assert_eq!(libc::tcgetattr(slave.as_raw_fd(), &mut mode), 0);
                libc::cfmakeraw(&mut mode);
                assert_eq!(libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &mode), 0);
            }
            set_nonblocking(master.as_raw_fd()).expect("nonblocking");
            let input: Vec<u8> = (0..64 * 1024).map(|n| (n % 251) as u8).collect();
            let expected = input.clone();
            let (ready, started) = std::sync::mpsc::sync_channel(0);
            let reader = thread::spawn(move || {
                let mut slave = File::from(slave);
                ready.send(()).expect("reader ready");
                let mut received = vec![0; expected.len()];
                std::io::Read::read_exact(&mut slave, &mut received).expect("read whole input");
                assert_eq!(received, expected);
            });
            started.recv().expect("reader ready before writing");
            let mut master = File::from(master);
            write_input(&mut master, &input, Duration::from_millis(400))
                .expect("real PTY progress");
            reader.join().expect("reader completed");
        }
    }

    mod real_program {
        use super::*;

        /// Many sessions starting at once: every shell must see only its own
        /// stdio, never a PTY another session opened in the same moment.
        #[test]
        fn a_shell_started_alongside_others_inherits_no_other_sessions_pty() {
            fn listed() -> usize {
                let Pty {
                    mut master,
                    mut child,
                } = spawn(&run(&["/bin/ls", "/dev/fd"])).expect("spawn");
                let listed = drain(&mut master);
                child.wait().expect("reap");
                listed.split_whitespace().count()
            }
            // Started alone, a shell holds only its stdio plus what `ls` opens
            // for itself; anything above that came from another session. A count
            // below it is output macOS dropped when `ls` exited before the master
            // read it, which says nothing about descriptors.
            let alone = (0..10).map(|_| listed()).max().unwrap_or(0);
            assert!(alone >= 3, "a lone shell listed {alone} descriptors");
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    thread::spawn(move || {
                        (0..40)
                            .map(|_| listed())
                            .filter(|&n| n > alone)
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let leaks: Vec<usize> = workers
                .into_iter()
                .flat_map(|w| w.join().expect("worker"))
                .collect();
            assert!(
                leaks.is_empty(),
                "{} of 320 shells held more than the {alone} descriptors of a lone shell: {leaks:?}",
                leaks.len()
            );
        }

        #[test]
        fn input_the_shell_never_reads_stalls_within_the_timeout() {
            // Raw mode, so the PTY holds a bounded queue and then refuses more.
            let Pty {
                mut master,
                mut child,
            } = spawn(&run(&[
                "/bin/sh",
                "-c",
                "stty raw -echo; echo ready; sleep 30",
            ]))
            .expect("spawn");
            let mut seen = Vec::new();
            let mut buf = [0u8; 256];
            while !String::from_utf8_lossy(&seen).contains("ready") {
                let n = read_output(&mut master, &mut buf).expect("read");
                assert!(n > 0, "the shell ended early");
                seen.extend_from_slice(&buf[..n]);
            }
            let started = Instant::now();
            let result = write_input(&mut master, &[b'a'; 64 * 1024], Duration::from_millis(300));
            let took = started.elapsed();
            child.kill().expect("kill");
            child.wait().expect("reap");
            match result {
                Err(InputError::Stalled { undelivered }) => {
                    assert!(undelivered > 0 && undelivered < 64 * 1024, "{undelivered}");
                }
                other => panic!("{other:?}"),
            }
            assert!(
                took >= Duration::from_millis(300) && took < Duration::from_secs(3),
                "{took:?}"
            );
        }

        #[test]
        fn a_resize_reaches_the_pty() {
            let Pty {
                mut master,
                mut child,
            } = spawn(&run(&["/bin/sh", "-c", "sleep 0.5; stty size"])).expect("spawn");
            set_size(&master, 123, 45).expect("resize");
            let printed = drain(&mut master);
            child.wait().expect("reap");
            assert!(printed.contains("45 123"), "{printed:?}");
        }

        /// A child's status is read as a reap would read it, an exit code or a
        /// killing signal, and the child stays unreaped: the reap still finds
        /// it, with the same status. One still running reads as none. Catches: a
        /// read that reaps, which frees the pid while a close still needs it, or
        /// a status decoded unlike the reap's.
        #[test]
        fn an_exit_is_read_without_the_reap() {
            use std::os::unix::process::ExitStatusExt;
            let mut running = std::process::Command::new("/bin/sleep")
                .arg("30")
                .spawn()
                .unwrap();
            let mut coded = std::process::Command::new("/bin/sh")
                .args(["-c", "exit 3"])
                .spawn()
                .unwrap();
            let mut killed = std::process::Command::new("/bin/sleep")
                .arg("30")
                .spawn()
                .unwrap();
            let still = exited_unreaped(running.id());
            killed.kill().unwrap();
            wait_exited(coded.id()).unwrap();
            wait_exited(killed.id()).unwrap();
            let read = [
                exited_unreaped_once_gone(coded.id()),
                exited_unreaped_once_gone(killed.id()),
            ];
            let reaped = [coded.wait().unwrap(), killed.wait().unwrap()];
            let _ = running.kill(); // ends the stand-in
            let _ = running.wait(); // reaps it; nothing to report either way
            assert_eq!(still, None);
            assert_eq!(
                read,
                [
                    Some(crate::proto::Exited {
                        code: Some(3),
                        signal: None,
                    }),
                    Some(crate::proto::Exited {
                        code: None,
                        signal: Some(libc::SIGKILL),
                    }),
                ]
            );
            assert_eq!(reaped[0].code(), Some(3));
            assert_eq!(reaped[1].signal(), Some(libc::SIGKILL));
        }
    }
}
