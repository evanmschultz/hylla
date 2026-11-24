//! A debug build's tie to the test that started it. A test that declares the
//! [`LIFETIME`] fault places one end of a socket pair on [`LIFETIME_FD`] and
//! keeps the other end. This daemon, and every daemon it hands over to, holds
//! that end and exits by itself once the test's end closes. So a test that
//! fails, or is killed, leaves no daemon behind, and nothing has to signal a
//! pid it looked up. The daemon's exit closes its terminals, so each shell
//! gets a hang-up; a shell that ignores the hang-up outlives the test. No
//! release build holds any of this.

use std::io::{self, Read, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::OnceLock;
use std::thread;

/// The test fault that tells a daemon a test placed the channel.
pub(crate) const LIFETIME: &str = "fixture-lifetime";

/// The descriptor a test places the daemon's end of the channel on, and the
/// one every daemon places it on for the daemon it hands over to.
pub(crate) const LIFETIME_FD: RawFd = 4;

/// The exit code of a daemon whose channel closed: the code the crate's test
/// faults already end a daemon with.
const CLOSED: i32 = 3;

/// Set once this daemon holds the channel.
static ADOPTED: OnceLock<()> = OnceLock::new();

/// Whether this daemon holds the channel, so a daemon it starts gets it too.
pub(crate) fn adopted() -> bool {
    ADOPTED.get().is_some()
}

/// Takes the channel a test placed, when the test declared [`LIFETIME`]; with
/// no such fault it touches nothing. It marks the descriptor close-on-exec
/// before this daemon forks anything, so no shell inherits it, and starts the
/// thread that ends the daemon when the channel closes. Then it writes one
/// byte, which tells the test this daemon holds the channel.
pub(crate) fn adopt() -> io::Result<()> {
    if !crate::handover::fault(LIFETIME) {
        return Ok(());
    }
    {
        // Held so no fork in this process runs between here and the mark.
        let _opening = crate::pty::opening();
        // SAFETY: an all-zero stat is a valid value of a plain C struct.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: fstat writes only into the live local it is given.
        if unsafe { libc::fstat(LIFETIME_FD, &mut stat) } == -1 {
            let e = io::Error::last_os_error();
            return Err(io::Error::other(format!(
                "the test declared {LIFETIME}, but descriptor {LIFETIME_FD} is not open: {e}"
            )));
        }
        if stat.st_mode & libc::S_IFMT != libc::S_IFSOCK {
            return Err(io::Error::other(format!(
                "the test declared {LIFETIME}, but descriptor {LIFETIME_FD} is not a socket"
            )));
        }
        // SAFETY: fcntl reads and sets only the flags of an open descriptor.
        let flags = unsafe { libc::fcntl(LIFETIME_FD, libc::F_GETFD) };
        // SAFETY: as above.
        if flags == -1
            || unsafe { libc::fcntl(LIFETIME_FD, libc::F_SETFD, flags | libc::FD_CLOEXEC) } == -1
        {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: the test, or the daemon that started this one, placed this
    // socket on this descriptor for this process, and nothing here owns it.
    // The stream is never dropped while the process runs, so the descriptor
    // stays the channel's.
    let stream = unsafe { UnixStream::from_raw_fd(LIFETIME_FD) };
    // A clone is close-on-exec, so no shell inherits it.
    let ready = stream.try_clone()?;
    thread::Builder::new()
        .name(LIFETIME.into())
        .spawn(move || watch(stream))?;
    // Set only once, by the start of this process.
    let _ = ADOPTED.set(());
    (&ready).write_all(&[1])?;
    Ok(())
}

/// Reads the channel until it closes, then ends the daemon by a plain exit:
/// no signal, and the same exit path a daemon takes after a handover. A
/// channel that cannot be read can no longer tell that the test still runs,
/// so a read error ends the daemon too, and the log line names the error.
fn watch(mut stream: UnixStream) {
    let mut buf = [0u8; 64];
    let failed = loop {
        match stream.read(&mut buf) {
            Ok(0) => break None,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => break Some(e),
        }
    };
    let why = match failed {
        None => "closed".to_owned(),
        Some(e) => format!("failed: {e}"),
    };
    crate::daemon::log_line(&format!(
        "hylla-sessions: the fixture's lifetime channel {why}; exiting"
    ));
    std::process::exit(CLOSED)
}

/// Leaves the channel open across the exec of a daemon this one starts. It
/// calls only fcntl, so it is async-signal-safe. The channel already sits on
/// [`LIFETIME_FD`], so it needs no dup2.
///
/// # Safety
///
/// Call it only in a forked child before exec, as in a `pre_exec` closure.
/// Called in the daemon itself, it would let every shell the daemon starts
/// later inherit the channel, and the channel would then never close.
pub(crate) unsafe fn place_in_child() -> io::Result<()> {
    // SAFETY: fcntl reads and sets only the flags of a descriptor number.
    let flags = unsafe { libc::fcntl(LIFETIME_FD, libc::F_GETFD) };
    // SAFETY: as above.
    if flags == -1
        || unsafe { libc::fcntl(LIFETIME_FD, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } == -1
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
