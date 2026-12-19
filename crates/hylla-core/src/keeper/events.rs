//! Two queues: directory changes stay pending while a one-shot process
//! watch blocks. Neither queue polls or sends a signal.
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::path::Path;
use std::ptr;

use super::{Instance, PROGRAM, SystemProcesses};
use crate::server_record::Processes as _;

pub(super) struct Changes {
    queue: Queue,
    _directory: File,
}

impl Changes {
    pub(super) fn new(state: &Path) -> io::Result<Self> {
        let directory = File::open(state)?;
        let queue = Queue::new(
            directory.as_raw_fd() as usize,
            libc::EVFILT_VNODE,
            libc::EV_CLEAR,
            libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME,
        )?;
        Ok(Self {
            queue,
            _directory: directory,
        })
    }
}
impl super::Events for Changes {
    fn exit(&self, owner: Instance) -> io::Result<(u32, i64)> {
        exit(owner)
    }
    fn wait(&self) -> io::Result<()> {
        let change = self.queue.wait()?;
        if change.fflags & (libc::NOTE_DELETE | libc::NOTE_RENAME) != 0 {
            return Err(io::Error::other("installer state directory replaced"));
        }
        Ok(())
    }
}

pub(super) const EXIT: u32 = libc::NOTE_EXIT | libc::NOTE_EXITSTATUS;

fn exit(owner: Instance) -> io::Result<(u32, i64)> {
    let pid = owner.pid();
    if pid <= 1 || pid > i32::MAX as u32 || SystemProcesses.instance(pid) != Some(owner) {
        return Err(io::Error::other("GUI gone or replaced"));
    }
    let queue = Queue::new(pid as usize, libc::EVFILT_PROC, libc::EV_ONESHOT, EXIT)?;
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: pid fits pid_t, buf is writable for exactly the length given.
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0
        || buf.get(..n as usize) != Some(PROGRAM.as_bytes())
        || SystemProcesses.instance(pid) != Some(owner)
    {
        return Err(io::Error::other("not the registered Hylla program"));
    }
    super::report(&format!("watching GUI pid {pid}"));
    let event = queue.wait()?;
    Ok((event.fflags, event.data as i64))
}

struct Queue(OwnedFd);

impl Queue {
    fn new(ident: usize, filter: i16, flags: u16, fflags: u32) -> io::Result<Self> {
        // SAFETY: kqueue has no arguments and returns a new descriptor on success.
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: only this queue owns the successful descriptor.
        let queue = Self(unsafe { OwnedFd::from_raw_fd(fd) });
        let change = libc::kevent {
            ident,
            filter,
            flags: libc::EV_ADD | flags,
            fflags,
            data: 0,
            udata: ptr::null_mut(),
        };
        // SAFETY: one initialized change, no output slots; this only registers.
        if unsafe { libc::kevent(fd, &change, 1, ptr::null_mut(), 0, ptr::null()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(queue)
    }

    fn wait(&self) -> io::Result<libc::kevent> {
        let mut event = std::mem::MaybeUninit::uninit();
        loop {
            // SAFETY: no input changes, one writable output slot on a live queue.
            let n = unsafe {
                libc::kevent(
                    self.0.as_raw_fd(),
                    ptr::null(),
                    0,
                    event.as_mut_ptr(),
                    1,
                    ptr::null(),
                )
            };
            if n == 1 {
                // SAFETY: kevent filled exactly one slot.
                let result = unsafe { event.assume_init() };
                if result.flags & libc::EV_ERROR != 0 {
                    return Err(io::Error::from_raw_os_error(result.data as i32));
                }
                return Ok(result);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}
