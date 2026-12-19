//! The one way a session daemon is started: by the app, and by a daemon for
//! the daemon it hands over to.
//!
//! macOS names a responsible process for every process: by default the one
//! its parent answers to. Privacy prompts, and the Developer Tools grant that
//! spares a new program the first-start check, are judged by it. The session
//! daemon outlives the app run that started it, so a daemon that kept the
//! app's value would answer to a process that has ended, and so would every
//! program started in its terminals. So on macOS the process that starts a
//! daemon disclaims it in that one spawn: the daemon answers for itself from
//! its start, and its shells, its plain children, answer to it. An exec keeps
//! the responsible process, so a daemon that execs its own program keeps it.
//!
//! `responsibility_spawnattrs_setdisclaim` and
//! `responsibility_get_pid_responsible_for_pid` are private exports of
//! libSystem with no header: Apple may remove them without notice. They are
//! looked up by name when first needed, so a macOS without them still starts
//! the daemon, plainly, and the child says why.
//!
//! Elsewhere the daemon is started plainly through the same spawn.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::ptr;

/// A session daemon to start: its program, arguments, environment and the
/// descriptors placed in it. Its stdin and stdout are `/dev/null`; its stderr
/// is this process's unless a descriptor is placed on 2. It starts in this
/// process's folder and process group, with no signal blocked and SIGPIPE at
/// its default, as a start through `std::process::Command` leaves them. On
/// macOS it holds no other descriptor, so one another thread opens without
/// close-on-exec at that moment never reaches a daemon that outlives this
/// process. Elsewhere every other descriptor without close-on-exec is
/// inherited, as through `Command`.
#[derive(Debug)]
pub struct DaemonCommand {
    program: OsString,
    args: Vec<OsString>,
    /// `None` inherits this process's environment.
    env: Option<Vec<(OsString, OsString)>>,
    placed: Vec<(OwnedFd, RawFd)>,
}

impl DaemonCommand {
    /// The daemon's program, by its path.
    #[must_use]
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            program: program.as_ref().to_owned(),
            args: Vec::new(),
            env: None,
            placed: Vec::new(),
        }
    }

    #[must_use]
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    /// Starts the daemon with an empty environment, then the variables
    /// [`DaemonCommand::env`] adds.
    #[must_use]
    pub fn env_clear(mut self) -> Self {
        self.env = Some(Vec::new());
        self
    }

    /// Sets `key` to `value` in the daemon's environment, in place of any
    /// value it already has there.
    #[must_use]
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        let key = key.as_ref();
        let env = self.env.get_or_insert_with(parent_env);
        // The daemon reads the first entry for a key, so a key holds one.
        env.retain(|(k, _)| k != key);
        env.push((key.to_owned(), value.as_ref().to_owned()));
        self
    }

    /// Places `fd` on descriptor `on` in the daemon, open across its exec.
    /// This process's copy closes once the daemon has started or failed to.
    #[must_use]
    pub fn place(mut self, fd: impl Into<OwnedFd>, on: RawFd) -> Self {
        self.placed.push((fd.into(), on));
        self
    }

    /// Starts the daemon as this process's child; on macOS, as its own
    /// responsible process when this macOS allows it.
    pub fn spawn(self) -> io::Result<DaemonChild> {
        let argv: Vec<CString> = std::iter::once(&self.program)
            .chain(&self.args)
            .map(|a| c_string(a.as_bytes()))
            .collect::<io::Result<_>>()?;
        let env: Option<Vec<CString>> = self
            .env
            .as_ref()
            .map(|env| {
                env.iter()
                    .map(|(k, v)| env_entry(k, v))
                    .collect::<io::Result<_>>()
            })
            .transpose()?;
        // Each placed descriptor first moves above every number a placement
        // targets, so no placement overwrites another's source in the child.
        let floor = self
            .placed
            .iter()
            .fold(libc::STDERR_FILENO, |top, &(_, on)| top.max(on))
            + 1;
        let placed = self
            .placed
            .iter()
            .map(|(fd, on)| Ok((above(fd, floor)?, *on)))
            .collect::<io::Result<Vec<(OwnedFd, RawFd)>>>()?;
        #[cfg(target_os = "macos")]
        {
            disclaimed_or_plain(
                Spawn::new(&argv, env.as_deref(), &placed)?.disclaim(),
                Spawn::run,
                || Spawn::new(&argv, env.as_deref(), &placed)?.run(),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            Spawn::new(&argv, env.as_deref(), &placed)?
                .run()
                .map(|pid| DaemonChild::new(pid, None))
        }
    }
}

/// Runs the `disclaimed` start, or the `plain` one when macOS will not
/// disclaim: the daemon still serves, and the child says why. Any other
/// failure of the start, a missing program say, is the start's error, as a
/// plain start would meet it too.
#[cfg(target_os = "macos")]
fn disclaimed_or_plain<S>(
    disclaimed: io::Result<S>,
    run: impl FnOnce(&S) -> io::Result<libc::pid_t>,
    plain: impl FnOnce() -> io::Result<libc::pid_t>,
) -> io::Result<DaemonChild> {
    let why = match disclaimed {
        Err(e) => e.to_string(),
        Ok(spawn) => match run(&spawn) {
            Ok(pid) => return Ok(DaemonChild::new(pid, None)),
            // How posix_spawn refuses an attribute this macOS will not apply.
            Err(e) if matches!(e.raw_os_error(), Some(libc::EPERM | libc::EINVAL)) => {
                format!("macOS refused the disclaimed start: {e}")
            }
            Err(e) => return Err(e),
        },
    };
    plain().map(|pid| DaemonChild::new(pid, Some(why)))
}

/// A daemon [`DaemonCommand::spawn`] started. Like `std::process::Child`,
/// dropping it neither waits for nor ends the daemon.
#[derive(Debug)]
pub struct DaemonChild {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
    not_disclaimed: Option<String>,
}

impl DaemonChild {
    fn new(pid: libc::pid_t, not_disclaimed: Option<String>) -> Self {
        Self {
            pid,
            status: None,
            not_disclaimed,
        }
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        // posix_spawn hands back a positive pid.
        self.pid.unsigned_abs()
    }

    /// On macOS, why this daemon was started answering to this process's
    /// responsible process, not for itself; `None` when it answers for
    /// itself, and always elsewhere.
    #[must_use]
    pub fn not_disclaimed(&self) -> Option<&str> {
        self.not_disclaimed.as_deref()
    }

    /// Its exit status if it has exited, reaping it; `None` while it runs.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_some() {
            return Ok(self.status);
        }
        self.wait_with(libc::WNOHANG)
    }

    /// Waits for it to exit and reaps it.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        loop {
            match self.wait_with(0) {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// Sends it SIGKILL; a daemon already reaped is no error.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.status.is_some() {
            return Ok(());
        }
        // SAFETY: kill(2) on this process's own unreaped child, so the pid is
        // still that child's.
        if unsafe { libc::kill(self.pid, libc::SIGKILL) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait_with(&mut self, options: libc::c_int) -> io::Result<Option<ExitStatus>> {
        let mut status = 0;
        // SAFETY: waits on this process's own child and writes one live int.
        match unsafe { libc::waitpid(self.pid, &mut status, options) } {
            -1 => Err(io::Error::last_os_error()),
            0 => Ok(None),
            _ => {
                let status = ExitStatus::from_raw(status);
                self.status = Some(status);
                Ok(Some(status))
            }
        }
    }
}

/// A close-on-exec copy of `fd` numbered `floor` or above.
fn above(fd: &OwnedFd, floor: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: fcntl makes a new descriptor and touches no memory.
    let copy = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, floor) };
    if copy == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fcntl just made this descriptor for this process alone.
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

/// This process's environment block: the C library's null-terminated array
/// of `KEY=value` strings, which the daemon inherits when given no
/// environment of its own.
fn parent_environ() -> *const *mut libc::c_char {
    #[cfg(target_os = "macos")]
    {
        // A macOS library cannot link `environ` by name; libSystem hands out
        // its address instead.
        unsafe extern "C" {
            fn _NSGetEnviron() -> *mut *mut *mut libc::c_char;
        }
        // SAFETY: the call takes nothing and returns the address of
        // libSystem's `environ`, which lives as long as the process; the read
        // races only a `setenv`, which `std::env::set_var` makes `unsafe`.
        unsafe { (*_NSGetEnviron()).cast_const() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[allow(non_upper_case_globals)]
        unsafe extern "C" {
            static environ: *mut *mut libc::c_char;
        }
        // SAFETY: reads the C library's own pointer; the read races only a
        // `setenv`, which `std::env::set_var` makes `unsafe`.
        unsafe { environ.cast_const() }
    }
}

/// This process's environment as pairs, read from [`parent_environ`].
fn parent_env() -> Vec<(OsString, OsString)> {
    let mut pairs = Vec::new();
    let mut slot = parent_environ();
    if slot.is_null() {
        return pairs;
    }
    loop {
        // SAFETY: `slot` lies within the null-terminated array, since every
        // slot before it was non-null.
        let entry = unsafe { *slot };
        if entry.is_null() {
            return pairs;
        }
        // SAFETY: a non-null slot names a NUL-terminated string.
        let bytes = unsafe { CStr::from_ptr(entry) }.to_bytes();
        pairs.extend(env_pair(bytes));
        // SAFETY: this slot was non-null, so the next one is still in the
        // array.
        slot = unsafe { slot.add(1) };
    }
}

/// `KEY=value` split as `std::env::vars_os` splits it: the key is non-empty
/// and ends at the first `=` after its first byte; an entry with no such
/// `=` is no variable.
fn env_pair(entry: &[u8]) -> Option<(OsString, OsString)> {
    let at = entry.get(1..)?.iter().position(|&b| b == b'=')? + 1;
    Some((
        OsStr::from_bytes(&entry[..at]).to_owned(),
        OsStr::from_bytes(&entry[at + 1..]).to_owned(),
    ))
}

fn env_entry(key: &OsStr, value: &OsStr) -> io::Result<CString> {
    let mut entry = key.as_bytes().to_vec();
    entry.push(b'=');
    entry.extend_from_slice(value.as_bytes());
    c_string(&entry)
}

fn c_string(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "nul byte found in provided data",
        )
    })
}

/// A `posix_spawn` ready to run: the attributes and file actions, owned and
/// destroyed once, and the null-terminated arrays that point into strings the
/// caller keeps alive; no environment array means this process's own block.
struct Spawn<'a> {
    attr: libc::posix_spawnattr_t,
    actions: libc::posix_spawn_file_actions_t,
    path: &'a CString,
    argv: Vec<*mut libc::c_char>,
    envp: Option<Vec<*mut libc::c_char>>,
}

impl<'a> Spawn<'a> {
    fn new(
        argv: &'a [CString],
        env: Option<&'a [CString]>,
        placed: &[(OwnedFd, RawFd)],
    ) -> io::Result<Self> {
        let ptrs = |v: &[CString]| {
            v.iter()
                .map(|s| s.as_ptr().cast_mut())
                .chain(std::iter::once(ptr::null_mut()))
                .collect()
        };
        let path = argv
            .first()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no program"))?;
        // SAFETY: both are plain C objects that init fills in; all zero is
        // what they hold before it.
        let (mut attr, mut actions) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        // SAFETY: init writes one attribute object into a live local.
        check(unsafe { libc::posix_spawnattr_init(&mut attr) })?;
        // SAFETY: as above, for the file actions.
        if let Err(e) = check(unsafe { libc::posix_spawn_file_actions_init(&mut actions) }) {
            // SAFETY: on the attribute object init made, destroyed once.
            unsafe { libc::posix_spawnattr_destroy(&mut attr) };
            return Err(e);
        }
        // Owned from here, so an error below still destroys both.
        let mut spawn = Self {
            attr,
            actions,
            path,
            argv: ptrs(argv),
            envp: env.map(ptrs),
        };
        let flags = libc::POSIX_SPAWN_SETSIGMASK | libc::POSIX_SPAWN_SETSIGDEF;
        // Only the descriptors the file actions below name reach the daemon.
        #[cfg(target_os = "macos")]
        let flags = flags | libc::POSIX_SPAWN_CLOEXEC_DEFAULT;
        let flags = flags as libc::c_short;
        // SAFETY: on the attribute object `spawn` owns.
        check(unsafe { libc::posix_spawnattr_setflags(&mut spawn.attr, flags) })?;
        // SAFETY: an all-zero sigset_t is a valid value for sigemptyset to
        // fill in.
        let (mut none, mut pipe): (libc::sigset_t, libc::sigset_t) =
            unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        // SAFETY: each call writes one live local signal set.
        unsafe {
            libc::sigemptyset(&mut none);
            libc::sigemptyset(&mut pipe);
            libc::sigaddset(&mut pipe, libc::SIGPIPE);
        }
        // SAFETY: on the attribute object `spawn` owns, reading a live set.
        check(unsafe { libc::posix_spawnattr_setsigmask(&mut spawn.attr, &none) })?;
        // SAFETY: as above.
        check(unsafe { libc::posix_spawnattr_setsigdefault(&mut spawn.attr, &pipe) })?;
        for (fd, flags) in [
            (libc::STDIN_FILENO, libc::O_RDONLY),
            (libc::STDOUT_FILENO, libc::O_WRONLY),
        ] {
            // SAFETY: on the file actions `spawn` owns; the path is a static
            // NUL-terminated string.
            check(unsafe {
                libc::posix_spawn_file_actions_addopen(
                    &mut spawn.actions,
                    fd,
                    c"/dev/null".as_ptr(),
                    flags,
                    0,
                )
            })?;
        }
        for (fd, on) in placed {
            // SAFETY: on the file actions `spawn` owns; `fd` stays open until
            // after the spawn, and differs from `on`, so dup2 leaves the copy
            // open across the exec.
            check(unsafe {
                libc::posix_spawn_file_actions_adddup2(&mut spawn.actions, fd.as_raw_fd(), *on)
            })?;
        }
        // Under close-on-exec by default, this process's stderr reaches the
        // daemon only when named.
        #[cfg(target_os = "macos")]
        if !placed.iter().any(|&(_, on)| on == libc::STDERR_FILENO) {
            // SAFETY: on the file actions `spawn` owns; names a descriptor
            // number and reads no memory.
            check(unsafe {
                posix_spawn_file_actions_addinherit_np(&mut spawn.actions, libc::STDERR_FILENO)
            })?;
        }
        Ok(spawn)
    }

    /// The same start, as the daemon's own responsible process.
    #[cfg(target_os = "macos")]
    fn disclaim(mut self) -> io::Result<Self> {
        let disclaim = set_disclaim().map_err(|m| io::Error::new(io::ErrorKind::Unsupported, m))?;
        // SAFETY: the export takes the address of the attribute object this
        // value owns and an int, and returns an int.
        let rc = unsafe { disclaim(&mut self.attr, 1) };
        if rc != 0 {
            return Err(io::Error::other(format!(
                "macOS refused {}: {}",
                SET_DISCLAIM.to_string_lossy(),
                io::Error::from_raw_os_error(rc)
            )));
        }
        Ok(self)
    }

    fn run(&self) -> io::Result<libc::pid_t> {
        let mut pid: libc::pid_t = 0;
        let envp = self
            .envp
            .as_ref()
            .map_or_else(parent_environ, |envp| envp.as_ptr());
        // SAFETY: every pointer names a NUL-terminated string or a
        // null-terminated array of them that the caller keeps alive or the C
        // library holds, or an attribute or file action object this value
        // owns.
        let rc = unsafe {
            libc::posix_spawn(
                &mut pid,
                self.path.as_ptr(),
                &self.actions,
                &self.attr,
                self.argv.as_ptr(),
                envp,
            )
        };
        check(rc).map(|()| pid)
    }
}

impl Drop for Spawn<'_> {
    fn drop(&mut self) {
        // SAFETY: on the objects `new` made, each destroyed once.
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.actions);
            libc::posix_spawnattr_destroy(&mut self.attr);
        }
    }
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc))
    }
}

// A public libSystem call of spawn.h since macOS 10.7 that the libc crate
// does not bind.
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn posix_spawn_file_actions_addinherit_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        fd: libc::c_int,
    ) -> libc::c_int;
}

#[cfg(target_os = "macos")]
type SetDisclaim =
    unsafe extern "C" fn(attrs: *mut libc::posix_spawnattr_t, disclaim: libc::c_int) -> libc::c_int;
#[cfg(target_os = "macos")]
type ResponsibleFor = unsafe extern "C" fn(pid: libc::pid_t) -> libc::pid_t;

#[cfg(target_os = "macos")]
const SET_DISCLAIM: &std::ffi::CStr = c"responsibility_spawnattrs_setdisclaim";
#[cfg(target_os = "macos")]
const RESPONSIBLE_FOR: &std::ffi::CStr = c"responsibility_get_pid_responsible_for_pid";

/// A private call this macOS does not export.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("this macOS has no {}", .0.to_string_lossy())]
struct Missing(&'static std::ffi::CStr);

/// The address of the libSystem export `name`.
#[cfg(target_os = "macos")]
fn lookup(name: &'static std::ffi::CStr) -> Result<*mut libc::c_void, Missing> {
    // SAFETY: dlsym reads one NUL-terminated name; RTLD_DEFAULT searches
    // every image already loaded.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if found.is_null() {
        Err(Missing(name))
    } else {
        Ok(found)
    }
}

/// Looked up once per process.
#[cfg(target_os = "macos")]
fn set_disclaim() -> Result<SetDisclaim, Missing> {
    static FOUND: std::sync::OnceLock<Result<SetDisclaim, Missing>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let address = lookup(SET_DISCLAIM)?;
        // SAFETY: the export takes a spawn attribute pointer and an int and
        // returns an int, as this type says.
        Ok(unsafe { std::mem::transmute::<*mut libc::c_void, SetDisclaim>(address) })
    })
}

/// The process macOS holds responsible for `pid`; `None` when it will not
/// say, or this macOS lacks the call. A process whose responsible process
/// has ended is named as its own too, so a check that a daemon answers for
/// itself also asks about a child it started.
#[cfg(target_os = "macos")]
#[must_use]
pub fn responsible_for(pid: u32) -> Option<u32> {
    static FOUND: std::sync::OnceLock<Result<ResponsibleFor, Missing>> = std::sync::OnceLock::new();
    let call = (*FOUND.get_or_init(|| {
        let address = lookup(RESPONSIBLE_FOR)?;
        // SAFETY: the export takes a pid and returns a pid, as this type says.
        Ok(unsafe { std::mem::transmute::<*mut libc::c_void, ResponsibleFor>(address) })
    }))
    .ok()?;
    let pid = libc::pid_t::try_from(pid).ok()?;
    // SAFETY: takes a pid and no pointers.
    let responsible = unsafe { call(pid) };
    u32::try_from(responsible).ok().filter(|&r| r > 0)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    /// A call this macOS lacks is a typed failure, and both real calls
    /// resolve.
    #[cfg(target_os = "macos")]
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

    /// A key the daemon would inherit holds one entry, the value given.
    #[test]
    fn env_replaces_an_inherited_key() {
        let (key, _) = std::env::vars_os()
            .next()
            .expect("the test runs with an environment");
        let cmd = DaemonCommand::new("/bin/sh").env(&key, "hylla-new");
        let values: Vec<&OsString> = cmd
            .env
            .as_ref()
            .expect("an environment")
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .collect();
        assert_eq!(values, [&OsString::from("hylla-new")]);
    }

    /// The environment block reads as the same pairs std reads.
    #[test]
    fn the_parent_environment_reads_as_std_reads_it() {
        let std_pairs: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        assert_eq!(parent_env(), std_pairs);
    }

    /// Only a refused disclaim, or a start that refuses its attributes,
    /// falls back to a plain start; any other failure is the start's.
    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_refused_disclaim_falls_back_to_a_plain_start() {
        let outcome = |disclaimed: io::Result<()>, run: Option<i32>| {
            let mut plain_starts = 0;
            let child = disclaimed_or_plain(
                disclaimed,
                |_: &()| run.map_or(Ok(42), |rc| Err(io::Error::from_raw_os_error(rc))),
                || {
                    plain_starts += 1;
                    Ok(43)
                },
            );
            let child = child.map(|c| (c.id(), c.not_disclaimed().is_some()));
            (child.map_err(|e| e.raw_os_error()), plain_starts)
        };
        assert_eq!(
            [
                outcome(Ok(()), None),
                outcome(Ok(()), Some(libc::ENOENT)),
                outcome(Ok(()), Some(libc::EPERM)),
                outcome(Ok(()), Some(libc::EINVAL)),
                outcome(Err(io::Error::other("no disclaim")), None),
            ],
            [
                (Ok((42, false)), 0),
                (Err(Some(libc::ENOENT)), 0),
                (Ok((43, true)), 1),
                (Ok((43, true)), 1),
                (Ok((43, true)), 1),
            ]
        );
    }

    mod real_program {
        use super::*;

        /// The start gives the program the environment it is told, stdin and
        /// stdout on /dev/null and each placed descriptor on its number, and the
        /// child reports how the program exited.
        #[test]
        fn a_start_places_its_descriptors_and_environment_and_reports_the_exit() {
            let (mut three, three_w) = std::io::pipe().expect("a pipe");
            let (mut four, four_w) = std::io::pipe().expect("a pipe");
            let script = "printf '%s|' \"$HYLLA_LAUNCH_TEST\" >&3; \
                      read x || printf 'null|' >&3; \
                      printf 'four' >&4; exit 7";
            let mut child = DaemonCommand::new("/bin/sh")
                .args(["-c", script])
                .env_clear()
                .env("HYLLA_LAUNCH_TEST", "set")
                .place(three_w, 3)
                .place(four_w, 4)
                .spawn()
                .expect("spawn");
            let (mut said, mut fourth) = (String::new(), String::new());
            three.read_to_string(&mut said).expect("read 3");
            four.read_to_string(&mut fourth).expect("read 4");
            let status = child.wait().expect("wait");
            let again = child.try_wait().expect("try_wait");
            assert_eq!(
                (
                    said.as_str(),
                    fourth.as_str(),
                    status.code(),
                    again.and_then(|s| s.code()),
                    child.kill().is_ok()
                ),
                ("set|null|", "four", Some(7), Some(7), true)
            );
        }

        /// A program that does not exist is one failed start: no plain retry.
        #[test]
        fn a_missing_program_is_the_starts_error() {
            let e = DaemonCommand::new("/hylla/no/such/program")
                .spawn()
                .expect_err("no program");
            assert_eq!(e.kind(), io::ErrorKind::NotFound, "{e}");
        }

        /// A descriptor this process holds without close-on-exec stays out of
        /// the daemon, while a placed one and this process's stderr reach it.
        #[cfg(target_os = "macos")]
        #[test]
        fn only_named_descriptors_reach_the_daemon() {
            // SAFETY: open reads one NUL-terminated path; fcntl copies the
            // descriptor to 20 or above, without close-on-exec, and close ends
            // the first.
            let stray = unsafe {
                let first = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                assert!(first >= 0, "open: {}", io::Error::last_os_error());
                let copy = libc::fcntl(first, libc::F_DUPFD, 20);
                libc::close(first);
                assert!(copy >= 0, "fcntl: {}", io::Error::last_os_error());
                OwnedFd::from_raw_fd(copy)
            };
            let raw = stray.as_raw_fd();
            let (mut said, said_w) = std::io::pipe().expect("a pipe");
            let script = format!(
                "if (exec 9>&{raw}) 2>/dev/null; then printf 'stray|'; else printf 'none|'; fi >&3; \
             if (exec 9>&2); then printf 'stderr'; fi >&3"
            );
            let mut child = DaemonCommand::new("/bin/sh")
                .args(["-c", &script])
                .env_clear()
                .place(said_w, 3)
                .spawn()
                .expect("spawn");
            let mut text = String::new();
            said.read_to_string(&mut text).expect("read 3");
            child.wait().expect("wait");
            drop(stray);
            assert_eq!(text, "none|stderr");
        }
    }
}
