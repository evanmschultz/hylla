//! Two queues: directory changes stay pending while a one-shot process
//! watch blocks. Neither queue polls or sends a signal.
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::path::Path;
use std::ptr;

use super::{EXIT, Instance, Note, SystemProcesses};
use crate::server_record::Processes as _;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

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
    type Process = Queue;
    fn instance(&self, pid: u32) -> Option<Instance> {
        SystemProcesses.instance(pid)
    }
    fn attach(&self, pid: i32) -> io::Result<Queue> {
        Queue::new(pid as usize, libc::EVFILT_PROC, libc::EV_ONESHOT, EXIT)
    }
    fn program(&self, pid: i32) -> io::Result<PathBuf> {
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: buf is writable for exactly the length given.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if n == 0 {
            return Err(io::Error::other("proc_pidpath returned no path"));
        }
        let len = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
        buf.truncate(len);
        Ok(std::ffi::OsString::from_vec(buf).into())
    }
    fn watching(&self, pid: u32) {
        super::report(&format!("watching GUI pid {pid}"));
    }
    fn directory(&self) -> &impl super::Queue {
        &self.queue
    }
}

pub(super) struct Queue(OwnedFd);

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
}
impl super::Queue for Queue {
    fn read(&self) -> io::Result<Note> {
        let mut event = libc::kevent::default();
        // SAFETY: no input changes, one writable output slot on a live queue.
        let n = unsafe {
            libc::kevent(
                self.0.as_raw_fd(),
                ptr::null(),
                0,
                &mut event,
                1,
                ptr::null(),
            )
        };
        match n {
            1 => Ok(Note {
                flags: event.flags,
                filter_flags: event.fflags,
                data: event.data as i64,
            }),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
