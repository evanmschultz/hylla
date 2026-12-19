//! The kernel's state flags of a socket, for the daemon's end and take-over
//! lines: they show whether a socket arrived already unable to receive. Only
//! macOS gives them to an unprivileged process; elsewhere nothing is read and
//! the lines say nothing of them. Reading never changes the socket.

use std::os::fd::RawFd;

/// A socket's `soi_state` and `soi_options`, as `<sys/proc_info.h>` gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SocketState {
    pub(crate) state: u16,
    pub(crate) options: u16,
}

/// `SOI_S_CANTRCVMORE`: the socket can receive nothing more, for good.
pub(crate) const CANT_RECEIVE: u16 = 0x0020;

/// The `soi_state` bits the lines name: the `SOI_S_*` values of the macOS
/// SDK's `<sys/proc_info.h>`.
const STATE_NAMES: [(u16, &str); 9] = [
    (0x0001, "no file reference"),
    (0x0002, "connected"),
    (0x0004, "connecting"),
    (0x0008, "disconnecting"),
    (0x0010, "cannot send more"),
    (CANT_RECEIVE, "cannot receive more"),
    (0x0100, "non-blocking"),
    (0x2000, "disconnected"),
    (0x4000, "draining"),
];

impl SocketState {
    /// "0x0022 (connected, cannot receive more) options 0x0000".
    pub(crate) fn words(self) -> String {
        let named: Vec<&str> = STATE_NAMES
            .iter()
            .filter(|(bit, _)| self.state & bit != 0)
            .map(|(_, name)| *name)
            .collect();
        let names = if named.is_empty() {
            String::new()
        } else {
            format!(" ({})", named.join(", "))
        };
        format!("0x{:04x}{names} options 0x{:04x}", self.state, self.options)
    }
}

/// `, <label> <state words>`, or nothing where the system gives no state.
pub(crate) fn fact_words(label: &str, read: Option<Result<SocketState, i32>>) -> String {
    match read {
        None => String::new(),
        Some(Ok(state)) => format!(", {label} {}", state.words()),
        Some(Err(e)) => format!(", {label} unreadable (errno {e})"),
    }
}

/// [`fact_words`] of the socket `fd` names now.
pub(crate) fn words(label: &str, fd: RawFd) -> String {
    fact_words(label, read(fd))
}

/// The state of the socket `fd` names in this process; `None` where the
/// system gives none.
pub(crate) fn read(fd: RawFd) -> Option<Result<SocketState, i32>> {
    #[cfg(target_os = "macos")]
    {
        Some(macos::read(fd))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = fd;
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::io;
    use std::os::fd::RawFd;

    use super::SocketState;

    /// `PROC_PIDFDSOCKETINFO` of `<sys/proc_info.h>`; libc does not name it.
    const PROC_PIDFDSOCKETINFO: libc::c_int = 3;

    /// `struct socket_fdinfo` of the macOS SDK's `<sys/proc_info.h>`: its
    /// `pfi`, then `psi` (`struct socket_info`) with only the fields read
    /// here named; the rest is kept as bytes so the size matches.
    #[repr(C)]
    pub(super) struct SocketFdinfo {
        /// `struct proc_fileinfo`.
        _pfi: [u64; 3],
        _soi_stat: libc::vinfo_stat,
        _soi_so: u64,
        _soi_pcb: u64,
        _soi_type: i32,
        _soi_protocol: i32,
        _soi_family: i32,
        pub(super) soi_options: i16,
        _soi_linger: i16,
        pub(super) soi_state: i16,
        /// `soi_qlen` to the end of `soi_proto`.
        _rest: [u8; 598],
    }

    pub(super) fn read(fd: RawFd) -> Result<SocketState, i32> {
        let errno = || io::Error::last_os_error().raw_os_error().unwrap_or(0);
        let size = libc::c_int::try_from(size_of::<SocketFdinfo>()).map_err(|_| libc::EINVAL)?;
        let pid = libc::c_int::try_from(std::process::id()).map_err(|_| libc::EINVAL)?;
        // SAFETY: an all-zero value is valid for this struct of integers.
        let mut info: SocketFdinfo = unsafe { std::mem::zeroed() };
        // SAFETY: the buffer is live, writable and exactly `size` bytes long;
        // the call only reads this process's own descriptor table.
        let got = unsafe {
            libc::proc_pidfdinfo(pid, fd, PROC_PIDFDSOCKETINFO, (&raw mut info).cast(), size)
        };
        if got != size {
            return Err(if got <= 0 { errno() } else { libc::EINVAL });
        }
        Ok(SocketState {
            state: u16::from_ne_bytes(info.soi_state.to_ne_bytes()),
            options: u16::from_ne_bytes(info.soi_options.to_ne_bytes()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each bit is named in the table's order, an unnamed bit stays only in
    /// the hex, and no bit gives no list. Catches: a wrong value for a name
    /// the hand-over probe relies on, or a name printed for a clear bit.
    #[test]
    fn the_state_bits_read_as_words() {
        let cases = [
            ("none", 0x0000, 0x0000, "0x0000 options 0x0000"),
            (
                "connected and cannot receive",
                0x0022,
                0x0000,
                "0x0022 (connected, cannot receive more) options 0x0000",
            ),
            (
                "a listener that cannot receive",
                0x0120,
                0x0002,
                "0x0120 (cannot receive more, non-blocking) options 0x0002",
            ),
            (
                "every named bit",
                0x613f,
                0x0000,
                "0x613f (no file reference, connected, connecting, disconnecting, \
                 cannot send more, cannot receive more, non-blocking, disconnected, draining) \
                 options 0x0000",
            ),
            ("only unnamed bits", 0x0840, 0x0000, "0x0840 options 0x0000"),
        ];
        for (case, state, options, want) in cases {
            assert_eq!(SocketState { state, options }.words(), want, "{case}");
        }
        assert_eq!(fact_words("state", None), "", "no state on this system");
        assert_eq!(
            fact_words("state", Some(Err(9))),
            ", state unreadable (errno 9)",
            "unreadable"
        );
    }

    /// The struct the kernel fills has the SDK's size and offsets, as
    /// `sizeof` and `offsetof` print them for `<sys/proc_info.h>` on arm64
    /// macOS. Catches: a layout that makes the kernel refuse the buffer or
    /// reads the wrong field.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_socket_fdinfo_struct_matches_the_sdk() {
        use std::mem::offset_of;

        use super::macos::SocketFdinfo;
        assert_eq!(size_of::<SocketFdinfo>(), 792);
        assert_eq!(offset_of!(SocketFdinfo, soi_options), 188);
        assert_eq!(offset_of!(SocketFdinfo, soi_state), 192);
    }

    mod real_wait {
        use super::*;

        /// The kernel's flags of real sockets: a fresh listener and an accepted
        /// connection are not marked, and the accepted end reads "cannot receive
        /// more" once its peer shuts its write side. Catches: a probe that reads
        /// the wrong field or a stale value, so a marked listener could not be seen.
        #[cfg(target_os = "macos")]
        #[test]
        fn real_sockets_report_their_kernel_state() {
            use std::net::Shutdown;
            use std::os::fd::AsRawFd;
            use std::os::unix::net::{UnixListener, UnixStream};

            const CONNECTED: u16 = 0x0002;
            const ACCEPTING: u16 = 0x0002;
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("s");
            let listener = UnixListener::bind(&path).unwrap();
            let client = UnixStream::connect(&path).unwrap();
            let (accepted, _) = listener.accept().unwrap();

            let heard = read(listener.as_raw_fd()).unwrap().unwrap();
            assert_eq!(heard.state & CANT_RECEIVE, 0, "listener: {}", heard.words());
            assert_ne!(heard.options & ACCEPTING, 0, "listener: {}", heard.words());

            let open = read(accepted.as_raw_fd()).unwrap().unwrap();
            assert_ne!(open.state & CONNECTED, 0, "accepted: {}", open.words());
            assert_eq!(open.state & CANT_RECEIVE, 0, "accepted: {}", open.words());

            client.shutdown(Shutdown::Write).unwrap();
            let shut = read(accepted.as_raw_fd()).unwrap().unwrap();
            assert_ne!(
                shut.state & CANT_RECEIVE,
                0,
                "after shutdown: {}",
                shut.words()
            );
            assert!(
                words("state", accepted.as_raw_fd()).contains("cannot receive more"),
                "after shutdown"
            );
        }

        /// The kernel's collector of descriptors in flight marks a listener whose
        /// only reference is a message not yet received "cannot receive more", for
        /// good; a listener this process still holds a copy of stays unmarked. The
        /// collector runs on its own time, so the first is sent in flight again
        /// until it reads marked. Catches: a macOS that no longer does this, when
        /// the hand-over's choice to never send its listener in a message could be
        /// looked at again.
        #[cfg(target_os = "macos")]
        #[test]
        fn the_collector_marks_a_listener_whose_only_reference_is_in_flight() {
            use std::os::fd::{AsRawFd, OwnedFd};
            use std::os::unix::net::{UnixListener, UnixStream};
            use std::time::{Duration, Instant};

            // A hang guard, far above the few milliseconds a pass takes.
            const HANG_GUARD: Duration = Duration::from_secs(30);
            let dir = tempfile::tempdir().unwrap();
            let (sender, receiver) = UnixStream::pair().unwrap();
            let guard = Instant::now() + HANG_GUARD;
            let mut only_in_flight =
                OwnedFd::from(UnixListener::bind(dir.path().join("in-flight-only")).unwrap());
            loop {
                crate::handover::send_fds(&sender, &[only_in_flight.as_raw_fd()], guard).unwrap();
                drop(only_in_flight);
                // Closing a unix socket queues the collector.
                drop(UnixStream::pair().unwrap());
                std::thread::sleep(Duration::from_millis(5));
                only_in_flight = crate::handover::recv_fds(&receiver, 1, guard)
                    .unwrap()
                    .remove(0);
                let state = read(only_in_flight.as_raw_fd()).unwrap().unwrap();
                if state.state & CANT_RECEIVE != 0 {
                    break;
                }
                assert!(
                    Instant::now() < guard,
                    "in-flight-only: never marked within the hang guard: {}",
                    state.words()
                );
            }

            let listener = UnixListener::bind(dir.path().join("held")).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            crate::handover::send_fds(&sender, &[listener.as_raw_fd()], deadline).unwrap();
            let held = listener.try_clone().unwrap();
            drop(listener);
            // Closing a unix socket queues the collector.
            drop(UnixStream::pair().unwrap());
            std::thread::sleep(Duration::from_millis(200));
            let got = crate::handover::recv_fds(&receiver, 1, deadline).unwrap();
            let state = read(got[0].as_raw_fd()).unwrap().unwrap();
            assert_eq!(state.state & CANT_RECEIVE, 0, "held: {}", state.words());
            drop(held);
        }
    }
}
