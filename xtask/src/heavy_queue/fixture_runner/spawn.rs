//! The fixture job's spawn: `posix_spawn(2)` with the child's working folder taken from a held
//! folder handle, so the child starts in the run folder that was checked, whatever its path names
//! at spawn time.
//!
//! The child gets exactly three descriptors: 0 is `/dev/null` read-only, 1 and 2 are the output
//! pipe's write end. `POSIX_SPAWN_CLOEXEC_DEFAULT` closes every other descriptor at exec, so the
//! run folder handle and the parent's own copies of the pipe never reach the child. It starts in
//! a new process group whose id is its pid, with an empty signal mask and `SIGPIPE` at its
//! default action, as `std::process::Command` starts a child with `process_group(0)`.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

mod sdk {
    unsafe extern "C" {
        /// Adds an `fchdir(2)` to `fd` to the file actions, run in the child in order with the
        /// other actions, before the exec.
        ///
        /// ABI source: the macOS SDK's `usr/include/spawn.h` (lines 187-188 of the SDK this was
        /// written against) declares
        /// `int posix_spawn_file_actions_addfchdir_np(posix_spawn_file_actions_t *, int)`,
        /// available from macOS 10.15 and deprecated in macOS 26.0 in favour of
        /// `posix_spawn_file_actions_addfchdir`. That replacement exists only from macOS 26, above
        /// this crate's deployment minimum (Rust's default of 11.0 on aarch64); the `_np` form
        /// exists on every macOS from 11.0 on, so it is the one declared. The pinned libc does not
        /// declare it, so it is declared here and nowhere else; libSystem, linked by default,
        /// provides the symbol.
        ///
        /// It returns 0 on success, or an error number directly (for example `EBADF` for a
        /// negative `fd`, or `ENOMEM`); it does not set `errno`.
        pub(super) fn posix_spawn_file_actions_addfchdir_np(
            actions: *mut libc::posix_spawn_file_actions_t,
            fd: libc::c_int,
        ) -> libc::c_int;
    }
}

/// The `posix_spawn` family's convention: 0, or an error number returned directly. `errno` is
/// never read for these calls.
fn returned(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc))
    }
}

/// A `posix_spawn_file_actions_t`, destroyed on drop. Each descriptor an action names is borrowed
/// for `'fd`, so it stays open until the actions are gone, which is after the spawn that runs
/// them.
struct FileActions<'fd> {
    /// Boxed so the initialised object never moves.
    raw: Box<MaybeUninit<libc::posix_spawn_file_actions_t>>,
    fds: PhantomData<BorrowedFd<'fd>>,
}

impl<'fd> FileActions<'fd> {
    fn new() -> io::Result<Self> {
        let mut raw = Box::new(MaybeUninit::<libc::posix_spawn_file_actions_t>::uninit());
        // SAFETY: `raw` has room for one object and stays in place while it lives.
        returned(unsafe { libc::posix_spawn_file_actions_init(raw.as_mut_ptr().cast()) })?;
        // Only an initialised object is ever wrapped, so Drop destroys only what init made.
        Ok(Self {
            raw,
            fds: PhantomData,
        })
    }

    fn as_mut_ptr(&mut self) -> *mut libc::posix_spawn_file_actions_t {
        MaybeUninit::as_mut_ptr(&mut *self.raw)
    }

    fn as_ptr(&self) -> *const libc::posix_spawn_file_actions_t {
        MaybeUninit::as_ptr(&*self.raw)
    }

    /// In the child: `dup2(from, to)`, which clears close-on-exec on `to`.
    fn adddup2(&mut self, from: BorrowedFd<'fd>, to: libc::c_int) -> io::Result<()> {
        // SAFETY: the actions are initialised; `from` stays open for `'fd`.
        returned(unsafe {
            libc::posix_spawn_file_actions_adddup2(self.as_mut_ptr(), from.as_raw_fd(), to)
        })
    }

    /// In the child: `open(path, oflag)` placed at `fd`. The path is copied into the actions.
    fn addopen(&mut self, fd: libc::c_int, path: &CStr, oflag: libc::c_int) -> io::Result<()> {
        // SAFETY: the actions are initialised and `path` is NUL-terminated; no flag creates a
        // file, so the mode is unused.
        returned(unsafe {
            libc::posix_spawn_file_actions_addopen(self.as_mut_ptr(), fd, path.as_ptr(), oflag, 0)
        })
    }

    /// In the child: `fchdir(dir)`.
    fn addfchdir(&mut self, dir: BorrowedFd<'fd>) -> io::Result<()> {
        // SAFETY: the actions are initialised; `dir` stays open for `'fd`. The declaration
        // states its ABI.
        returned(unsafe {
            sdk::posix_spawn_file_actions_addfchdir_np(self.as_mut_ptr(), dir.as_raw_fd())
        })
    }
}

impl Drop for FileActions<'_> {
    fn drop(&mut self) {
        // SAFETY: the object was initialised in `new` and is destroyed once, here.
        unsafe { libc::posix_spawn_file_actions_destroy(self.as_mut_ptr()) };
    }
}

/// A `posix_spawnattr_t`, destroyed on drop.
struct Attrs {
    /// Boxed so the initialised object never moves.
    raw: Box<MaybeUninit<libc::posix_spawnattr_t>>,
}

impl Attrs {
    fn new() -> io::Result<Self> {
        let mut raw = Box::new(MaybeUninit::<libc::posix_spawnattr_t>::uninit());
        // SAFETY: `raw` has room for one object and stays in place while it lives.
        returned(unsafe { libc::posix_spawnattr_init(MaybeUninit::as_mut_ptr(&mut *raw)) })?;
        Ok(Self { raw })
    }

    fn as_ptr(&self) -> *const libc::posix_spawnattr_t {
        MaybeUninit::as_ptr(&*self.raw)
    }

    /// The job's attributes. `SETPGROUP` with group 0 is `process_group(0)`. `CLOEXEC_DEFAULT`
    /// leaves the child only the descriptors the file actions name. An empty mask (`SETSIGMASK`)
    /// and `SIGPIPE` reset to its default (`SETSIGDEF`) are what std's own `posix_spawn` path
    /// on macOS sets: the Rust runtime ignores `SIGPIPE` in this process, and an ignored signal
    /// stays ignored across exec unless reset, so without the reset cargo would get `EPIPE`
    /// where a std-spawned cargo is killed.
    fn job() -> io::Result<Self> {
        let mut attrs = Self::new()?;
        let raw = MaybeUninit::as_mut_ptr(&mut *attrs.raw);
        let flags = libc::POSIX_SPAWN_SETPGROUP
            | libc::POSIX_SPAWN_SETSIGMASK
            | libc::POSIX_SPAWN_SETSIGDEF
            | libc::POSIX_SPAWN_CLOEXEC_DEFAULT;
        // The call takes the flags as a `c_short`; the constants' sum, 0x400E, fits it.
        let flags = flags
            .try_into()
            .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "the spawn flags do not fit"))?;
        // SAFETY: `raw` is initialised.
        returned(unsafe { libc::posix_spawnattr_setflags(raw, flags) })?;
        // SAFETY: `raw` is initialised; group 0 makes the child's pid its group id.
        returned(unsafe { libc::posix_spawnattr_setpgroup(raw, 0) })?;
        let empty = signal_set(&[])?;
        // SAFETY: `raw` is initialised and `empty` is a filled signal set the call copies.
        returned(unsafe { libc::posix_spawnattr_setsigmask(raw, &empty) })?;
        let default = signal_set(&[libc::SIGPIPE])?;
        // SAFETY: `raw` is initialised and `default` is a filled signal set the call copies.
        returned(unsafe { libc::posix_spawnattr_setsigdefault(raw, &default) })?;
        Ok(attrs)
    }
}

impl Drop for Attrs {
    fn drop(&mut self) {
        // SAFETY: the object was initialised in `new` and is destroyed once, here.
        unsafe { libc::posix_spawnattr_destroy(MaybeUninit::as_mut_ptr(&mut *self.raw)) };
    }
}

/// A signal set holding `signals`. `sigemptyset` and `sigaddset` use the errno convention.
fn signal_set(signals: &[libc::c_int]) -> io::Result<libc::sigset_t> {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `set` has room for one signal set, which sigemptyset fills.
    if unsafe { libc::sigemptyset(set.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for &signal in signals {
        // SAFETY: `set` was filled by sigemptyset.
        if unsafe { libc::sigaddset(set.as_mut_ptr(), signal) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: sigemptyset filled `set`.
    Ok(unsafe { set.assume_init() })
}

/// Everything `posix_spawn` needs for one job, built and checked, with no process started. It
/// borrows the run folder handle, the output descriptors and the exec's strings for `'a`, so each
/// stays open and in place until the spawn has run. Dropping it without a spawn destroys the
/// actions and attributes and leaves nothing else behind.
pub(super) struct Prepared<'a> {
    exec: &'a Exec,
    /// Null-terminated arrays of pointers into `exec`'s strings.
    argv: Vec<*mut libc::c_char>,
    envp: Vec<*mut libc::c_char>,
    actions: FileActions<'a>,
    attrs: Attrs,
}

/// Prepares the spawn of `exec.program` (an absolute path, run as given, never searched in
/// `PATH`) with `exec.argv` and exactly `exec.envp`, in the folder `dir` holds, with stdin
/// `/dev/null` and stdout and stderr on `stdout` and `stderr`.
///
/// The file actions run in the child in this order: the open of `/dev/null` at 0, the dup2s
/// onto 1 and 2, then the fchdir. The fchdir is last so no earlier action is resolved against the
/// run folder (`/dev/null` is absolute anyway). Every source descriptor must be above 2, or an
/// earlier action would replace it before a later one reads it; one at 0 to 2 is refused, as is an
/// empty argv, before any action or attribute is built.
///
/// No call here starts a process, so any error it returns is a failure before a spawn was
/// attempted. Every path drops what it built, which destroys it.
pub(super) fn prepare<'a>(
    dir: &'a File,
    exec: &'a Exec,
    stdout: BorrowedFd<'a>,
    stderr: BorrowedFd<'a>,
) -> io::Result<Prepared<'a>> {
    let dir = dir.as_fd();
    if [dir, stdout, stderr].iter().any(|fd| fd.as_raw_fd() <= 2) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "a descriptor the spawn hands on is 0, 1 or 2",
        ));
    }
    if exec.argv.is_empty() {
        return Err(io::Error::new(ErrorKind::InvalidInput, "argv is empty"));
    }
    let mut actions = FileActions::new()?;
    actions.addopen(libc::STDIN_FILENO, c"/dev/null", libc::O_RDONLY)?;
    actions.adddup2(stdout, libc::STDOUT_FILENO)?;
    actions.adddup2(stderr, libc::STDERR_FILENO)?;
    actions.addfchdir(dir)?;
    let attrs = Attrs::job()?;
    Ok(Prepared {
        exec,
        argv: null_terminated(&exec.argv),
        envp: null_terminated(&exec.envp),
        actions,
        attrs,
    })
}

impl Prepared<'_> {
    /// Calls `posix_spawn` and nothing else. Returns the child's pid; a nonzero result is
    /// returned as that error number. The actions and attributes are destroyed on return.
    pub(super) fn spawn(self) -> io::Result<libc::pid_t> {
        let mut pid: libc::pid_t = 0;
        // SAFETY: `program` is NUL-terminated; `argv` and `envp` are null-terminated arrays of
        // NUL-terminated strings borrowed from `exec`, which outlives the call, and the call does
        // not write through them; the actions and attributes are initialised; every descriptor
        // the actions name is borrowed past the call.
        let rc = unsafe {
            libc::posix_spawn(
                &mut pid,
                self.exec.program.as_ptr(),
                self.actions.as_ptr(),
                self.attrs.as_ptr(),
                self.argv.as_ptr(),
                self.envp.as_ptr(),
            )
        };
        returned(rc)?;
        Ok(pid)
    }
}

fn null_terminated(strings: &[CString]) -> Vec<*mut libc::c_char> {
    strings
        .iter()
        .map(|s| s.as_ptr().cast_mut())
        .chain(std::iter::once(std::ptr::null_mut()))
        .collect()
}

/// What the job's spawn runs: its program, its whole argv (`argv[0]` is the program, as std
/// sets it) and its whole environment as `NAME=value` strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Exec {
    pub(super) program: CString,
    pub(super) argv: Vec<CString>,
    pub(super) envp: Vec<CString>,
}

impl Exec {
    /// Refuses a program, argument or variable with a NUL byte, and a variable name that is empty
    /// or holds `=`.
    pub(super) fn new<S: AsRef<OsStr>>(
        program: &Path,
        args: &[S],
        env: &[(&str, OsString)],
    ) -> Result<Self, String> {
        let c = |what: &str, bytes: Vec<u8>| {
            CString::new(bytes).map_err(|_| format!("the job's {what} holds a NUL byte"))
        };
        let program = c("program", program.as_os_str().as_bytes().to_vec())?;
        let mut argv = vec![program.clone()];
        for arg in args {
            argv.push(c("argument", arg.as_ref().as_bytes().to_vec())?);
        }
        let mut envp = Vec::with_capacity(env.len());
        for (name, value) in env {
            if name.is_empty() || name.contains('=') {
                return Err(format!(
                    "the job's variable name {name:?} is empty or holds `=`"
                ));
            }
            let mut pair = OsString::from(format!("{name}="));
            pair.push(value);
            envp.push(c("environment", pair.into_vec())?);
        }
        Ok(Self {
            program,
            argv,
            envp,
        })
    }
}

/// Opens `path` as a folder handle, refusing a link at its last name.
fn open_dir(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
}

/// The path the system holds for the open `file`, through fcntl(2)'s `F_GETPATH`. A local twin
/// of the private `opened_path` in `facts.rs`, kept apart so no code moves between modules.
fn opened_path(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `buf` holds PATH_MAX bytes, the most F_GETPATH writes, and `file` keeps the
    // descriptor open for the call.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    let end = buf.iter().position(|b| *b == 0).ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidData,
            "the opened file's path is not terminated",
        )
    })?;
    buf.truncate(end);
    Ok(PathBuf::from(OsString::from_vec(buf)))
}

/// The file type bits and the device and inode of `name` in the folder `parent` holds, by
/// `fstatat(2)` with `AT_SYMLINK_NOFOLLOW`. A local twin of the private `entry_at` in
/// `facts.rs`, kept apart so no code moves between modules.
fn entry_at(parent: &File, name: &OsStr) -> io::Result<(libc::mode_t, (u64, u64))> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "a name holds a NUL byte"))?;
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is NUL-terminated, `stat` has room for one `struct stat`, and `parent`
    // stays open for the call.
    let rc = unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstatat returned 0, so it filled `stat`.
    let stat = unsafe { stat.assume_init() };
    // The field types differ by platform; these casts match the ones `MetadataExt` makes.
    #[allow(clippy::unnecessary_cast)]
    let identity = (stat.st_dev as u64, stat.st_ino as u64);
    Ok((stat.st_mode & libc::S_IFMT, identity))
}

/// Opens the canonical run folder `run` as the handle the spawn changes into, and refuses it
/// unless the handle is that folder: no link at its last name, the path the system holds for it
/// is `run`, and in its parent folder (opened the same way, its held path checked the same way)
/// the entry at `run`'s last name is a folder with the handle's device and inode. The error is
/// a fixed text naming the step, never a path.
pub(super) fn open_run_dir(run: &Path) -> Result<File, &'static str> {
    let (Some(parent), Some(name)) = (run.parent(), run.file_name()) else {
        return Err("the run folder has no parent folder");
    };
    let dir = open_dir(run).map_err(|_| "the run folder cannot be opened as a folder")?;
    if opened_path(&dir).map_err(|_| "the run folder's handle has no path")? != run {
        return Err("the run folder's handle is not at the run folder's path");
    }
    let held = dir
        .metadata()
        .map_err(|_| "the run folder's handle cannot be read")?;
    let above = open_dir(parent).map_err(|_| "the run folder's parent cannot be opened")?;
    if opened_path(&above).map_err(|_| "the run folder's parent has no path")? != parent {
        return Err("the run folder's parent is not at its path");
    }
    let (kind, identity) =
        entry_at(&above, name).map_err(|_| "the run folder's entry cannot be read")?;
    if kind != libc::S_IFDIR || identity != (held.dev(), held.ino()) {
        return Err("the run folder's entry is not the opened folder");
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use std::io::{PipeReader, PipeWriter, Read};
    use std::os::fd::FromRawFd;
    use std::process::Command;

    use super::super::{SANDBOX_EXEC, sandbox_args};
    use super::*;

    fn pieces() -> (Vec<OsString>, Vec<(&'static str, OsString)>) {
        let params = vec![
            ("RUN".to_string(), PathBuf::from("/r/run")),
            ("PKG".to_string(), PathBuf::from("/r/pkg")),
        ];
        let args = sandbox_args(
            Path::new("/r/run/ro/profile.sb"),
            &params,
            Path::new("/tc/bin/cargo"),
            &["build", "-j", "1"],
        );
        let env = vec![
            ("PATH", OsString::from("/tc/bin")),
            ("LANG", OsString::from("C")),
        ];
        (args, env)
    }

    #[test]
    fn the_spawn_runs_the_program_arguments_and_environment_the_command_would() {
        let (args, env) = pieces();
        let exec = Exec::new(Path::new(SANDBOX_EXEC), &args, &env).unwrap();
        let mut cmd = Command::new(SANDBOX_EXEC);
        cmd.args(&args).env_clear().envs(env.iter().cloned());
        assert_eq!(exec.program.as_bytes(), cmd.get_program().as_bytes());
        assert_eq!(exec.argv[0], exec.program);
        let argv: Vec<&[u8]> = exec.argv[1..].iter().map(|a| a.as_bytes()).collect();
        let want: Vec<&[u8]> = cmd.get_args().map(OsStrExt::as_bytes).collect();
        assert_eq!(argv, want);
        let mut envp: Vec<Vec<u8>> = exec.envp.iter().map(|e| e.as_bytes().to_vec()).collect();
        let mut want: Vec<Vec<u8>> = cmd
            .get_envs()
            .map(|(k, v)| {
                let mut pair = k.as_bytes().to_vec();
                pair.push(b'=');
                pair.extend_from_slice(v.unwrap().as_bytes());
                pair
            })
            .collect();
        envp.sort();
        want.sort();
        assert_eq!(envp, want);
    }

    #[test]
    fn the_sandbox_arguments_name_the_profile_each_parameter_then_the_tool() {
        let (args, _) = pieces();
        let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "-f",
                "/r/run/ro/profile.sb",
                "-D",
                "RUN=/r/run",
                "-D",
                "PKG=/r/pkg",
                "/tc/bin/cargo",
                "build",
                "-j",
                "1",
            ]
        );
    }

    #[test]
    fn a_nul_byte_or_a_bad_variable_name_is_refused() {
        let env = |name: &'static str, value: &str| vec![(name, OsString::from(value))];
        let none: [&str; 0] = [];
        assert!(Exec::new(Path::new("/bin/\0x"), &none, &[]).is_err());
        assert!(Exec::new(Path::new("/bin/x"), &["a\0b"], &[]).is_err());
        assert!(Exec::new(Path::new("/bin/x"), &none, &env("A", "x\0")).is_err());
        assert!(Exec::new(Path::new("/bin/x"), &none, &env("A=B", "x")).is_err());
        assert!(Exec::new(Path::new("/bin/x"), &none, &env("", "x")).is_err());
    }

    /// An owned temporary folder and its canonical path. The run folder checks compare the path
    /// the system holds with the given one, and the system holds `/private/var`, not `/var`.
    fn canonical_tmp() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        (tmp, base)
    }

    /// Makes the folder `path` holding `witness.txt` with exactly `witness`, no newline.
    fn folder_with_witness(path: &Path, witness: &str) {
        std::fs::create_dir(path).unwrap();
        std::fs::write(path.join("witness.txt"), witness).unwrap();
    }

    fn sh(script: &str) -> Vec<CString> {
        ["/bin/sh", "-c", script]
            .iter()
            .map(|s| CString::new(*s).unwrap())
            .collect()
    }

    fn minimal_env() -> Vec<CString> {
        vec![CString::new("PATH=/usr/bin:/bin").unwrap()]
    }

    fn sh_exec(script: &str) -> Exec {
        Exec {
            program: CString::from(c"/bin/sh"),
            argv: sh(script),
            envp: minimal_env(),
        }
    }

    /// Prepares and spawns in one step, as `launch()` does with its other steps between.
    fn spawn_in(
        dir: &File,
        program: &CStr,
        argv: &[CString],
        envp: &[CString],
        stdout: BorrowedFd<'_>,
        stderr: BorrowedFd<'_>,
    ) -> io::Result<libc::pid_t> {
        let exec = Exec {
            program: program.to_owned(),
            argv: argv.to_vec(),
            envp: envp.to_vec(),
        };
        prepare(dir, &exec, stdout, stderr)?.spawn()
    }

    /// Reaps `pid` and returns its wait status; only an interrupted wait is retried.
    fn reap(pid: libc::pid_t) -> libc::c_int {
        let mut status = 0;
        loop {
            // SAFETY: `status` is a valid place for the wait status.
            if unsafe { libc::waitpid(pid, &mut status, 0) } == pid {
                return status;
            }
            let err = io::Error::last_os_error();
            assert_eq!(err.kind(), ErrorKind::Interrupted, "waitpid failed: {err}");
        }
    }

    /// Spawns `/bin/sh -c script` in `dir` with stdout and stderr on `writer`, drops the
    /// parent's write end so the read ends when the child exits, then reaps the child.
    fn run_sh(
        dir: &File,
        script: &str,
        mut reader: PipeReader,
        writer: PipeWriter,
    ) -> (String, libc::c_int) {
        let pid = spawn_in(
            dir,
            c"/bin/sh",
            &sh(script),
            &minimal_env(),
            writer.as_fd(),
            writer.as_fd(),
        )
        .unwrap();
        drop(writer);
        let mut out = Vec::new();
        let read = reader.read_to_end(&mut out);
        let status = reap(pid);
        read.unwrap();
        (String::from_utf8_lossy(&out).into_owned(), status)
    }

    fn run_in(dir: &File, script: &str) -> (String, libc::c_int) {
        let (reader, writer) = io::pipe().unwrap();
        run_sh(dir, script, reader, writer)
    }

    fn exited_zero(status: libc::c_int) -> bool {
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
    }

    /// Direct helper: calls the test's `spawn_in`, not a run through the service's `launch()`.
    #[test]
    fn a_child_spawned_in_the_opened_run_folder_reads_its_witness_by_relative_path() {
        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        let (out, status) = run_in(&dir, "cat witness.txt");
        assert_eq!(out, "original");
        assert!(exited_zero(status), "status {status:#x}");
    }

    /// Direct helper: calls the test's `spawn_in`, not a run through the service's `launch()`.
    #[test]
    fn a_held_handle_runs_the_child_in_the_original_folder_after_its_path_names_a_replacement() {
        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        std::fs::rename(&run, base.join("run-moved")).unwrap();
        folder_with_witness(&run, "replacement");
        assert_eq!(
            std::fs::read_to_string(run.join("witness.txt")).unwrap(),
            "replacement"
        );
        let (out, status) = run_in(&dir, "cat witness.txt");
        assert_eq!(out, "original");
        assert!(exited_zero(status), "status {status:#x}");
    }

    /// Direct helper: calls `open_run_dir` itself, not a run through the service's `launch()`.
    #[test]
    fn a_link_at_the_run_folder_name_is_refused_so_no_child_can_be_spawned() {
        let (_tmp, base) = canonical_tmp();
        let other = base.join("other");
        folder_with_witness(&other, "replacement");
        let run = base.join("run");
        std::os::unix::fs::symlink(&other, &run).unwrap();
        assert_eq!(
            open_run_dir(&run).err(),
            Some("the run folder cannot be opened as a folder")
        );
    }

    /// Direct helper: calls `open_run_dir` itself, not a run through the service's `launch()`.
    #[test]
    fn a_run_folder_path_through_a_linked_parent_is_refused_so_no_child_can_be_spawned() {
        let (_tmp, base) = canonical_tmp();
        let real = base.join("real");
        std::fs::create_dir(&real).unwrap();
        folder_with_witness(&real.join("run"), "original");
        let linked = base.join("linked");
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        assert_eq!(
            open_run_dir(&linked.join("run")).err(),
            Some("the run folder's handle is not at the run folder's path")
        );
    }

    /// Direct helper: calls the test's `spawn_in`, not a run through the service's `launch()`.
    ///
    /// The parent holds three sentinels, each a dup of its own file with its own content
    /// (`sentinel-A`, `sentinel-B`, `sentinel-C`), with close-on-exec clear, and the parent
    /// reads each content back through its dup. The child, a `/bin/sh`, then tries `cat <&N` at
    /// each sentinel's number. What this measures: no sentinel's content is readable at its own
    /// number in the child, the run folder's handle is not duplicable at its own number, and
    /// descriptors 0, 1 and 2 are open there. Each negative check is followed, in the same child,
    /// by an accept control at the same number with the same redirection (a read of known bytes
    /// at each sentinel number, a duplicate of the run folder's number once the shell populates
    /// it), so a silent negative is not an unsupported redirection. Its limits: it reports those
    /// numbers only, not a full inventory, and says nothing of the state before the shell
    /// started.
    #[test]
    fn direct_helper_the_childs_sentinel_numbers_do_not_read_the_parents_inheritable_objects() {
        use std::os::unix::fs::FileExt;

        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        let contents = ["sentinel-A", "sentinel-B", "sentinel-C"];
        let sentinels: Vec<File> = contents
            .iter()
            .map(|content| {
                let path = base.join(format!("{content}.txt"));
                std::fs::write(&path, content).unwrap();
                let owned = File::open(&path).unwrap();
                // While this test runs, a child that another test thread spawns can inherit these
                // dups too. That is accepted: each is a read-only file in this test's own folder,
                // and it closes when that child ends.
                // SAFETY: `owned` stays open for the call; dup returns a new descriptor or -1.
                let fd = unsafe { libc::dup(owned.as_raw_fd()) };
                assert!(fd >= 0, "dup failed: {}", io::Error::last_os_error());
                // SAFETY: `fd` is a new descriptor that only this test holds.
                unsafe { File::from_raw_fd(fd) }
            })
            .collect();
        for (sentinel, content) in sentinels.iter().zip(contents) {
            // SAFETY: `sentinel` stays open for the call, which only reads its flags.
            let flags = unsafe { libc::fcntl(sentinel.as_raw_fd(), libc::F_GETFD) };
            assert_eq!(flags & libc::FD_CLOEXEC, 0, "a dup is not close-on-exec");
            let mut buf = vec![0u8; content.len()];
            // A positioned read leaves the shared offset at 0 for the child's attempt.
            sentinel.read_exact_at(&mut buf, 0).unwrap();
            assert_eq!(
                buf,
                content.as_bytes(),
                "the parent's dup holds its sentinel"
            );
        }
        let mut script = vec![
            "(exec 9<&0) && echo 'open 0'".to_string(),
            "(exec 9>&1) && echo 'open 1'".to_string(),
            "(exec 9>&2) && echo 'open 2'".to_string(),
        ];
        // Negative checks first, at each tested number: a sentinel's content must not be readable
        // there, and the run folder's handle must not be duplicable there.
        script.extend(
            sentinels
                .iter()
                .map(|s| format!("(cat <&{}) 2>/dev/null", s.as_raw_fd())),
        );
        let held = dir.as_raw_fd();
        let probe = if held == 9 { 8 } else { 9 };
        script.push(format!(
            "(exec {probe}<&{held}) 2>/dev/null && echo 'held {held}'"
        ));
        // Then accept controls at the same numbers, with the same redirections, in the same
        // child: each number is populated by the shell itself only after its negative check, so
        // a silent negative means that number held nothing at exec, not that the shell could not
        // parse the redirection. A missing control fails the test.
        for (sentinel, content) in sentinels.iter().zip(contents) {
            let n = sentinel.as_raw_fd();
            let control = base.join(format!("control-{n}.txt"));
            std::fs::write(&control, format!("control-{content}")).unwrap();
            script.push(format!("exec {n}<'{}'", control.display()));
            script.push(format!("(cat <&{n}) 2>/dev/null; echo"));
            script.push(format!("exec {n}<&-"));
        }
        script.push(format!("exec {held}</dev/null"));
        script.push(format!(
            "(exec {probe}<&{held}) 2>/dev/null && echo 'control held {held}'"
        ));
        let (out, status) = run_in(&dir, &script.join("\n"));
        assert!(
            !out.lines().any(|l| l.starts_with("held ")),
            "the run folder's handle reached the child: {out}"
        );
        assert!(
            out.contains(&format!("control held {held}")),
            "the shell could not duplicate number {held} once populated: {out}"
        );
        for content in contents {
            assert!(
                out.contains(&format!("control-{content}")),
                "the shell could not read the control at {content}'s number: {out}"
            );
        }
        let open: Vec<&str> = out.lines().filter(|l| l.starts_with("open ")).collect();
        assert_eq!(open, ["open 0", "open 1", "open 2"], "whole output: {out}");
        assert!(
            !out.lines().any(|l| l.starts_with("sentinel-")),
            "a sentinel reached the child: {out}"
        );
        // Only a normal exit is asserted: the last `cat` fails on its number, so the status is
        // not zero.
        assert!(libc::WIFEXITED(status), "status {status:#x}");
        drop(sentinels);
    }

    /// Direct helper: calls the test's `spawn_in`, not a run through the service's `launch()`.
    ///
    /// No signal is sent. The child, a `/bin/sh`, waits until the file `go` exists in its run
    /// folder (at most about 60 s), then exits 0 by itself. So the parent, not a timer, decides
    /// when the child ends, and the child is alive for both reads however loaded the machine is.
    /// The parent reads the child's group twice: `getpgid(2)`, and the kernel's `pbi_pgid`
    /// through `proc_pidinfo(PROC_PIDTBSDINFO)` with the same arguments the fixture runner uses.
    /// Then it creates `go` and reaps the child before any assertion, so a failed one leaves no
    /// child.
    #[test]
    fn direct_helper_the_child_leads_a_new_process_group_whose_id_is_its_pid() {
        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).unwrap();
        let wait_for_go = "i=0; while [ ! -e go ] && [ $i -lt 600 ]; do /bin/sleep 0.1; i=$((i+1)); done; [ -e go ]";
        let (reader, writer) = io::pipe().unwrap();
        let pid = spawn_in(
            &dir,
            c"/bin/sh",
            &sh(wait_for_go),
            &minimal_env(),
            writer.as_fd(),
            writer.as_fd(),
        )
        .unwrap();
        drop(writer);
        // SAFETY: getpgid only reads the group of a child this test has not reaped yet.
        let group = unsafe { libc::getpgid(pid) };
        // SAFETY: getpgid(0) only reads this process's own group.
        let ours = unsafe { libc::getpgid(0) };
        // SAFETY: an all-zero proc_bsdinfo is a valid value of a C struct of integers and byte
        // arrays; proc_pidinfo fills at most `size` bytes.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        // SAFETY: the buffer is live, writable and exactly `size` bytes long; the call only reads
        // the unreaped child's record.
        let got = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 1, (&raw mut info).cast(), size)
        };
        let released = std::fs::write(run.join("go"), "");
        let status = reap(pid);
        released.unwrap();
        drop(reader);
        assert_eq!(got, size, "proc_pidinfo answered {got} bytes");
        assert_eq!(group, pid);
        assert_eq!(
            i64::from(info.pbi_pgid),
            i64::from(pid),
            "the kernel's group id"
        );
        assert_ne!(group, ours);
        assert!(exited_zero(status), "status {status:#x}");
    }

    // SIGPIPE's disposition in the child is source-reviewed (`Attrs::job` sets `SETSIGDEF` for
    // it), not measured at run time: no test here induces SIGPIPE, and `proc_bsdinfo` carries no
    // signal set. Whether the pinned libc declares a struct that does is not established here.

    /// Pure: calls `prepare` only, which starts no process.
    #[test]
    fn prepare_refuses_a_standard_descriptor_as_an_output() {
        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        let exec = sh_exec("exit 0");
        let (_reader, writer) = io::pipe().unwrap();
        let stdout = io::stdout();
        let stderr = io::stderr();
        for (out, err) in [
            (stdout.as_fd(), writer.as_fd()),
            (writer.as_fd(), stderr.as_fd()),
        ] {
            let Err(e) = prepare(&dir, &exec, out, err) else {
                panic!("a standard descriptor as an output was prepared");
            };
            assert_eq!(e.kind(), ErrorKind::InvalidInput);
            assert_eq!(
                e.to_string(),
                "a descriptor the spawn hands on is 0, 1 or 2"
            );
        }
    }

    /// Pure: calls `prepare` only, which starts no process.
    #[test]
    fn prepare_refuses_an_empty_argv() {
        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        let exec = Exec {
            argv: Vec::new(),
            ..sh_exec("exit 0")
        };
        let (_reader, writer) = io::pipe().unwrap();
        let Err(e) = prepare(&dir, &exec, writer.as_fd(), writer.as_fd()) else {
            panic!("an empty argv was prepared");
        };
        assert_eq!(e.kind(), ErrorKind::InvalidInput);
        assert_eq!(e.to_string(), "argv is empty");
    }

    /// Pure: a prepared spawn dropped without being spawned, as when a later step of the start
    /// fails, destroys what it built and starts nothing.
    #[test]
    fn a_prepared_spawn_drops_without_spawning() {
        let (_tmp, base) = canonical_tmp();
        let run = base.join("run");
        folder_with_witness(&run, "original");
        let dir = open_run_dir(&run).unwrap();
        let exec = sh_exec("exit 0");
        let (_reader, writer) = io::pipe().unwrap();
        let prepared = prepare(&dir, &exec, writer.as_fd(), writer.as_fd()).unwrap();
        assert_eq!(prepared.argv.len(), exec.argv.len() + 1);
        assert_eq!(prepared.argv.last(), Some(&std::ptr::null_mut()));
        assert_eq!(prepared.envp.len(), exec.envp.len() + 1);
        drop(prepared);
    }
}
