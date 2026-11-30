//! macOS names a responsible process for every process: by default the one
//! its parent answers to. Privacy prompts, and the Developer Tools grant that
//! spares a new program the first-start check, are judged by it. The session
//! daemon outlives the app run that started it, so a daemon that kept the
//! app's value would answer to a process that has ended, and so would every
//! program started in its terminals. So the daemon answers for itself, once,
//! at its start. Its shells stay its plain children and answer to it.
//!
//! `responsibility_spawnattrs_setdisclaim` and
//! `responsibility_get_pid_responsible_for_pid` are private exports of
//! libSystem with no header: Apple may remove them without notice. They are
//! looked up by name when first needed, so a macOS without them still runs the
//! daemon. Then, when the in-place start fails, or when the check after it
//! finds that the daemon does not answer for itself, the daemon serves as
//! before and logs one line that programs in terminals answer for themselves.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::ptr;
use std::sync::OnceLock;

type SetDisclaim =
    unsafe extern "C" fn(attrs: *mut libc::posix_spawnattr_t, disclaim: libc::c_int) -> libc::c_int;
type ResponsibleFor = unsafe extern "C" fn(pid: libc::pid_t) -> libc::pid_t;

const SET_DISCLAIM: &CStr = c"responsibility_spawnattrs_setdisclaim";
const RESPONSIBLE_FOR: &CStr = c"responsibility_get_pid_responsible_for_pid";

/// The hidden flag the daemon adds to its own command line when it starts
/// itself again in place to answer for itself. A daemon started with it never
/// starts itself again, so there is at most one such start.
pub const AGAIN_FLAG: &str = "--answering-for-itself";

/// The test fault under which a debug daemon finds neither private call, as
/// on a macOS that has dropped them.
pub const NO_CALL_FAULT: &str = "no-responsibility-call";

/// The test fault under which a debug daemon cannot ready its start in place,
/// as when macOS refuses it.
pub const EXEC_FAULT: &str = "responsibility-exec-fails";

/// The start of the one line a daemon logs when its terminals' programs
/// answer for themselves.
pub const DEGRADED_LINE: &str = "hylla-sessions: programs in terminals answer for themselves";

/// `posix_spawn` replaces the caller, as exec does, keeping its pid, and
/// sets the signal mask and the signals reset to default, as an exec through
/// `Command` does.
const FLAGS: libc::c_short = (libc::POSIX_SPAWN_SETEXEC
    | libc::POSIX_SPAWN_SETSIGMASK
    | libc::POSIX_SPAWN_SETSIGDEF) as libc::c_short;

/// A private call this macOS does not export.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("this macOS has no {}", .0.to_string_lossy())]
struct Missing(&'static CStr);

/// The address of the libSystem export `name`.
fn lookup(name: &'static CStr) -> Result<*mut libc::c_void, Missing> {
    // SAFETY: dlsym reads one NUL-terminated name; RTLD_DEFAULT searches
    // every image already loaded.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if found.is_null() {
        Err(Missing(name))
    } else {
        Ok(found)
    }
}

/// `name` as a missing call when the test fault says so, else looked up.
fn found(name: &'static CStr) -> Result<*mut libc::c_void, Missing> {
    if crate::handover::fault(NO_CALL_FAULT) {
        return Err(Missing(name));
    }
    lookup(name)
}

/// Looked up once per process.
fn set_disclaim() -> Result<SetDisclaim, Missing> {
    static FOUND: OnceLock<Result<SetDisclaim, Missing>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let address = found(SET_DISCLAIM)?;
        // SAFETY: the export takes a spawn attribute pointer and an int and
        // returns an int, as this type says.
        Ok(unsafe { std::mem::transmute::<*mut libc::c_void, SetDisclaim>(address) })
    })
}

/// Looked up once per process.
fn responsible_for_fn() -> Result<ResponsibleFor, Missing> {
    static FOUND: OnceLock<Result<ResponsibleFor, Missing>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let address = found(RESPONSIBLE_FOR)?;
        // SAFETY: the export takes a pid and returns a pid, as this type says.
        Ok(unsafe { std::mem::transmute::<*mut libc::c_void, ResponsibleFor>(address) })
    })
}

/// The process macOS holds responsible for `pid`; `None` when it will not
/// say, or this macOS lacks the call.
pub fn responsible_for(pid: u32) -> Option<u32> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    let call = responsible_for_fn().ok()?;
    // SAFETY: takes a pid and no pointers.
    let responsible = unsafe { call(pid) };
    u32::try_from(responsible).ok().filter(|&r| r > 0)
}

/// Makes this daemon its own responsible process, before it opens, binds or
/// starts anything. Unless its command line already carries [`AGAIN_FLAG`]
/// (or `flagged` says the daemon's own command line does), it starts this
/// program again in place with the same command line, that flag and a
/// disclaim: the pid, the environment and every descriptor without
/// close-on-exec stay. It does so even when macOS already names it as its
/// own: a process whose responsible process has ended is named so too, and
/// its children would still not name it. With the flag, it checks the result
/// and never starts again. The flag is read from the process's own command
/// line, which an exec sets, so a caller that parses another line cannot make
/// it loop. Returns only when it does not start itself again, and never stops
/// the daemon from serving: a failure is one line in the log.
pub(crate) fn answer_for_self(flagged: bool) {
    let argv: Vec<OsString> = std::env::args_os().collect();
    let again = flagged || argv.iter().any(|a| a == AGAIN_FLAG);
    let reached = if again { check() } else { start_again(&argv) };
    if let Err(why) = reached {
        crate::daemon::log_line(&format!("{DEGRADED_LINE}: {why}"));
    }
}

/// Starts this program with `argv`, its own command line, and [`AGAIN_FLAG`]
/// in place of this process; returns only why it could not.
fn start_again(argv: &[OsString]) -> Result<(), String> {
    responsible_for_fn().map_err(|m| m.to_string())?;
    let program =
        std::env::current_exe().map_err(|e| format!("this program's own path is unknown: {e}"))?;
    let args = argv.get(1..).unwrap_or_default();
    match exec_answering_for_itself(program.as_os_str(), args) {
        Ok(never) => match never {},
        Err(e) => Err(format!(
            "{} could not start again to answer for itself: {e}",
            program.display()
        )),
    }
}

/// Whether this process, started again with a disclaim, answers for itself:
/// macOS names it as its own, and a child it forks names it too. The child
/// check tells a real disclaim from a process whose responsible process has
/// ended, which macOS also names as its own.
fn check() -> Result<(), String> {
    responsible_for_fn().map_err(|m| m.to_string())?;
    let me = std::process::id();
    match responsible_for(me) {
        Some(r) if r == me => {}
        other => {
            return Err(format!(
                "macOS names {other:?} as responsible for this daemon (pid {me})"
            ));
        }
    }
    match a_fresh_child_names().map(|(_, named)| named) {
        Ok(Some(r)) if r == me => Ok(()),
        Ok(other) => Err(format!(
            "a child of this daemon (pid {me}) answers to {other:?}"
        )),
        Err(e) => Err(format!(
            "cannot start a child to check whom it answers to: {e}"
        )),
    }
}

/// Forks a child that waits for this process to close a pipe, reads whom
/// macOS holds responsible for it, then lets it exit and reaps it. The child
/// runs no program, so macOS checks nothing new. Hands back the child's pid,
/// which a test reads, and whom macOS named.
fn a_fresh_child_names() -> io::Result<(libc::pid_t, Option<u32>)> {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: pipe writes two descriptors into the live array.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe made both descriptors for this process alone.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // SAFETY: fork takes no pointers. The child below calls only close, read
    // and _exit, which are async-signal-safe, so it is sound even if another
    // thread were running.
    let pid = unsafe { libc::fork() };
    if pid == -1 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        let mut byte = 0u8;
        // SAFETY: the child closes its copy of the write end, so the read
        // ends once the parent closes its own; read writes into one live
        // byte. Nothing is dropped: _exit never returns.
        unsafe {
            libc::close(write.as_raw_fd());
            loop {
                let n = libc::read(read.as_raw_fd(), (&raw mut byte).cast(), 1);
                if n != -1 || *libc::__error() != libc::EINTR {
                    break;
                }
            }
            libc::_exit(0);
        }
    }
    drop(read);
    // fork returned neither -1 nor 0, so the pid is positive and fits.
    let named = responsible_for(pid.unsigned_abs());
    drop(write);
    let mut status = 0;
    loop {
        // SAFETY: waits on the child forked above and writes one live int.
        if unsafe { libc::waitpid(pid, &mut status, 0) } != -1 {
            break;
        }
        let e = io::Error::last_os_error();
        // A daemon that inherited SIGCHLD set to ignore has its children
        // reaped for it, and macOS has already named the child.
        if e.raw_os_error() == Some(libc::ECHILD) {
            break;
        }
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    Ok((pid, named))
}

/// Replaces this process with `program` run with `args` and [`AGAIN_FLAG`],
/// as its own responsible process. The pid, the environment, the folder, the
/// session and every descriptor without close-on-exec stay,
/// as with exec. Returns only on failure. Called only at the start of a
/// daemon, before the daemon starts a thread of its own.
pub(crate) fn exec_answering_for_itself(
    program: &OsStr,
    args: &[OsString],
) -> io::Result<std::convert::Infallible> {
    let argv = std::iter::once(program)
        .chain(args.iter().map(OsString::as_os_str))
        .chain(std::iter::once(OsStr::new(AGAIN_FLAG)))
        .map(|a| c_string(a.as_bytes()))
        .collect::<io::Result<Vec<_>>>()?;
    Err(Exec::new(c_string(program.as_bytes())?, argv)?.exec())
}

/// A program and its arguments, ready to replace the calling process as its
/// own responsible process.
struct Exec {
    attr: libc::posix_spawnattr_t,
    path: CString,
    _strings: Vec<CString>,
    argv: Vec<*mut libc::c_char>,
}

impl Exec {
    fn new(path: CString, args: Vec<CString>) -> io::Result<Self> {
        if crate::handover::fault(EXEC_FAULT) {
            return Err(io::Error::other(format!("the test fault {EXEC_FAULT}")));
        }
        let disclaim = set_disclaim().map_err(|m| io::Error::new(io::ErrorKind::Unsupported, m))?;
        let mut attr: libc::posix_spawnattr_t = ptr::null_mut();
        // SAFETY: init writes one attribute object into a live local.
        let rc = unsafe { libc::posix_spawnattr_init(&mut attr) };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        // A CString's bytes stay where they are when the CString moves, so
        // the pointers taken here stay good inside `_strings`.
        let argv = args
            .iter()
            .map(|s| s.as_ptr().cast_mut())
            .chain(std::iter::once(ptr::null_mut()))
            .collect();
        // Owned from here, so an error below still destroys the attributes.
        let mut exec = Self {
            attr,
            path,
            _strings: args,
            argv,
        };
        // SAFETY: on the attribute object init made, which `exec` owns.
        let rc = unsafe { libc::posix_spawnattr_setflags(&mut exec.attr, FLAGS) };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        // No signal blocked, and SIGPIPE back to default from the ignore
        // Rust sets at start, as an exec through `Command` leaves them.
        let mut none: libc::sigset_t = 0;
        let mut pipe: libc::sigset_t = 0;
        // SAFETY: each call writes one live local signal set.
        unsafe {
            libc::sigemptyset(&mut none);
            libc::sigemptyset(&mut pipe);
            libc::sigaddset(&mut pipe, libc::SIGPIPE);
        }
        // SAFETY: on the attribute object `exec` owns, reading a live set.
        let rc = unsafe { libc::posix_spawnattr_setsigmask(&mut exec.attr, &none) };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        // SAFETY: as above.
        let rc = unsafe { libc::posix_spawnattr_setsigdefault(&mut exec.attr, &pipe) };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        // SAFETY: as above; the export takes that object's address and an int.
        let rc = unsafe { disclaim(&mut exec.attr, 1) };
        if rc != 0 {
            return Err(io::Error::other(format!(
                "macOS refused {}: {}",
                SET_DISCLAIM.to_string_lossy(),
                io::Error::from_raw_os_error(rc)
            )));
        }
        Ok(exec)
    }

    /// Replaces the calling process with the program. Returns only on failure.
    fn exec(&self) -> io::Error {
        // SAFETY: `_NSGetEnviron` returns the live environment's address.
        let envp = unsafe { *libc::_NSGetEnviron() }.cast_const();
        let mut pid: libc::pid_t = 0;
        // SAFETY: every pointer names a NUL-terminated string or a
        // null-terminated array this value owns, the attribute object it
        // owns, or the live environment. No file actions: descriptors stay as
        // exec leaves them.
        let rc = unsafe {
            libc::posix_spawn(
                &mut pid,
                self.path.as_ptr(),
                ptr::null(),
                &self.attr,
                self.argv.as_ptr(),
                envp,
            )
        };
        io::Error::from_raw_os_error(rc)
    }
}

impl Drop for Exec {
    fn drop(&mut self) {
        // SAFETY: on the attribute object `new` made, destroyed once.
        unsafe { libc::posix_spawnattr_destroy(&mut self.attr) };
    }
}

fn c_string(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "nul byte found in provided data",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call this macOS lacks is a typed failure, and both real calls
    /// resolve. macOS only: the calls are its private exports.
    #[test]
    fn a_call_this_macos_lacks_is_a_typed_failure_and_both_real_calls_resolve() {
        let made_up = lookup(c"hylla_no_such_responsibility_call").map(drop);
        assert_eq!(
            (
                made_up.map_err(|m| m.to_string()),
                lookup(SET_DISCLAIM).is_ok(),
                lookup(RESPONSIBLE_FOR).is_ok(),
            ),
            (
                Err("this macOS has no hylla_no_such_responsibility_call".to_owned()),
                true,
                true
            )
        );
    }

    /// The check's child starts, is named by macOS and is reaped. Whom it
    /// names depends on how the test run was started, so that is not checked
    /// here; `tests/responsibility.rs` checks it on a daemon.
    #[test]
    fn the_checks_child_is_named_and_reaped() {
        let (pid, named) = a_fresh_child_names().expect("the child");
        let mut status = 0;
        // SAFETY: waitpid on the pid of this test's own child, writing one
        // live int; WNOHANG keeps it from blocking.
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        assert_eq!(
            (
                named.is_some(),
                waited,
                io::Error::last_os_error().raw_os_error()
            ),
            (true, -1, Some(libc::ECHILD))
        );
    }
}
