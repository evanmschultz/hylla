//! Exit statuses of shells this daemon did not start. After a handover the
//! shells' parent is the old daemon, or launchd once it exits, so `waitpid`
//! cannot reach them. On macOS the kernel still tells any process that may
//! signal a shell its full wait status, through kqueue's `NOTE_EXITSTATUS`.
//! Linux has no such route for a non-child, so a handover there is refused.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use crate::proto::Exited;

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
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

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

pub use imp::Watcher;
