//! Restart only the installed desktop after an observed crash.
use crate::server_record::{Instance, Processes as _, SystemProcesses};
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod events;

const APP: &str = "/Applications/Hylla.app";
const PROGRAM: &str = "/Applications/Hylla.app/Contents/MacOS/Hylla";
const OWNER: &str = "keeper-owner";

fn state_dir() -> io::Result<PathBuf> {
    let account = hylla_config::account_from_passwd().map_err(io::Error::other)?;
    let path = account
        .home
        .as_std_path()
        .join(".cargo/bin/.hylla-stable-install");
    // SAFETY: geteuid takes no arguments.
    trusted(path, unsafe { libc::geteuid() })
}

fn trusted(path: PathBuf, uid: u32) -> io::Result<PathBuf> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() || meta.mode() & 0o777 != 0o700 || meta.uid() != uid {
        return Err(io::Error::other("untrusted installation state directory"));
    }
    Ok(path)
}

static REGISTRATION: std::sync::OnceLock<(PathBuf, Instance)> = std::sync::OnceLock::new();

/// Called only by the GUI after it holds app.lock. A helper, a second copy or
/// a development build must never replace the installed owner's registration.
///
/// # Errors
/// The installer state or this process's identity cannot be read or published.
pub fn register(root: &Path) -> io::Result<()> {
    let account = hylla_config::account_from_passwd().map_err(io::Error::other)?;
    register_gui(
        &std::env::current_exe()?,
        account.home.as_std_path(),
        root,
        report,
        || {
            let owner = SystemProcesses
                .instance(std::process::id())
                .ok_or_else(|| io::Error::other("no GUI audit token"))?;
            let state = state_dir()?;
            let _ = REGISTRATION.set((state.clone(), owner));
            Ok((state, owner))
        },
    )
}

fn register_gui(
    exe: &Path,
    home: &Path,
    root: &Path,
    log: impl FnOnce(&str),
    identity: impl FnOnce() -> io::Result<(PathBuf, Instance)>,
) -> io::Result<()> {
    if exe != Path::new(PROGRAM) || root != home.join("Library/Application Support/io.hylla.app") {
        log("not the installed app: no crash keeper for this copy");
        return Ok(());
    }
    let (state, owner) = identity()?;
    publish(&state, owner)
}

/// Forget only this GUI before teardown can crash. AppKit and Tauri can both call it.
pub fn quitting() {
    if let Some((state, owner)) = REGISTRATION.get()
        && let Err(e) = withdraw(state, *owner)
    {
        report(&format!("could not withdraw GUI registration: {e}"));
    }
}

fn withdraw(state: &Path, owner: Instance) -> io::Result<()> {
    match registered(state) {
        Ok(current) if current == owner => fs::remove_file(state.join(OWNER)),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn publish(state: &Path, owner: Instance) -> io::Result<()> {
    let temp = state.join(format!(".owner-{}-{}", owner.pid(), owner.version()));
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = file
        .write_all(&serde_json::to_vec(&owner)?)
        .and_then(|()| fs::rename(&temp, state.join(OWNER)));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn registered(state: &Path) -> io::Result<Instance> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(state.join(OWNER))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("invalid keeper registration"));
    }
    Ok(serde_json::from_reader(file.take(256))?)
}

fn observed(
    state: &Path,
    owner: Instance,
    status: i32,
    keeper: &mut Keeper,
    desktop: &mut impl Desktop,
) {
    // Same directory and flock as stable-install.sh. Hold through open, not just its check.
    let Ok(lock) = File::open(state) else {
        desktop.problem("not reopening: cannot open install state");
        return;
    };
    if lock.try_lock_shared().is_err() {
        desktop.problem("not reopening: install state locked");
    } else if !state
        .join("keeper-paused")
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        desktop.problem("not reopening: keeper paused or pause unknown");
    } else if registered(state).ok() != Some(owner) {
        desktop.problem("not reopening: registration gone or changed");
    } else {
        keeper.ended(status, desktop);
    }
}

trait Desktop {
    fn now(&self) -> Duration;
    fn reopen(&mut self);
    fn problem(&mut self, why: &str);
}

#[derive(Default)]
struct Keeper {
    crashes: Vec<Duration>,
}

impl Keeper {
    fn ended(&mut self, status: i32, desktop: &mut impl Desktop) {
        use std::os::unix::process::ExitStatusExt as _;
        let exit = std::process::ExitStatus::from_raw(status);
        if exit.code() == Some(101)
            || matches!(
                exit.signal(),
                Some(
                    libc::SIGBUS
                        | libc::SIGSEGV
                        | libc::SIGILL
                        | libc::SIGABRT
                        | libc::SIGFPE
                        | libc::SIGTRAP
                )
            )
        {
            let now = desktop.now();
            self.crashes
                .retain(|&at| now.saturating_sub(at) < Duration::from_secs(300));
            self.crashes.push(now);
            if self.crashes.len() < 3 {
                desktop.reopen();
            } else {
                self.crashes.remove(0);
                desktop.problem("three crashes in five minutes; open Hylla manually");
            }
        }
    }
}

struct Mac(Instant);
impl Desktop for Mac {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn problem(&mut self, why: &str) {
        report(why);
    }
    fn reopen(&mut self) {
        match std::process::Command::new("/usr/bin/open")
            .args(["-g", APP])
            .status()
        {
            Ok(status) if status.success() => {
                report("asked Launch Services to reopen Hylla after a crash")
            }
            other => report(&format!("open failed: {other:?}")),
        }
    }
}

fn report(message: &str) {
    // LaunchAgents have no terminal. Keep diagnostics in the local system log.
    if let Ok(line) = std::ffi::CString::new(format!("Hylla crash keeper: {message}")) {
        // SAFETY: a constant format and one matching, live C string.
        unsafe {
            libc::syslog(libc::LOG_NOTICE, c"%s".as_ptr(), line.as_ptr());
        }
    }
}

/// Separate launchd job, not a session daemon. A restart of this job only
/// attaches to a live owner. Absence, including at login, never opens Hylla.
pub fn run() -> std::process::ExitCode {
    if let Err(error) = watch() {
        report(&format!("watch failed: {error}"));
    }
    std::process::ExitCode::FAILURE
}

fn watch() -> io::Result<()> {
    let state = state_dir()?;
    let changes = events::Changes::new(&state)?;
    follow(&state, changes, &mut Mac(Instant::now()))
}

const EXIT: u32 = libc::NOTE_EXIT | libc::NOTE_EXITSTATUS;

struct Note {
    flags: u16,
    filter_flags: u32,
    data: i64,
}
trait Queue {
    fn read(&self) -> io::Result<Note>;
}

fn receive(queue: &impl Queue) -> io::Result<Note> {
    loop {
        match queue.read() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Ok(note) if note.flags & libc::EV_ERROR != 0 => {
                return Err(io::Error::from_raw_os_error(note.data as i32));
            }
            result => return result,
        }
    }
}

trait Events {
    type Process: Queue;
    fn instance(&self, pid: u32) -> Option<Instance>;
    fn attach(&self, pid: i32) -> io::Result<Self::Process>;
    fn program(&self, pid: i32) -> io::Result<PathBuf>;
    fn directory(&self) -> &impl Queue;
    fn watching(&self, _pid: u32) {}
}

fn verified_exit(source: &impl Events, owner: Instance) -> io::Result<Note> {
    let pid = owner.pid();
    let raw = i32::try_from(pid).map_err(io::Error::other)?;
    if pid <= 1 || source.instance(pid) != Some(owner) {
        return Err(io::Error::other("GUI gone or replaced"));
    }
    // Bind the queue before checking again: a reused pid must not turn
    // another process's crash into a reason to open the GUI.
    let process = loop {
        match source.attach(raw) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => break result?,
        }
    };
    let path = source.program(raw)?;
    if path.as_os_str().is_empty() {
        return Err(io::Error::other("proc_pidpath returned no path"));
    }
    if path != Path::new(PROGRAM) || source.instance(pid) != Some(owner) {
        return Err(io::Error::other("not the registered Hylla program"));
    }
    source.watching(pid);
    receive(&process)
}

fn changed(source: &impl Events) -> io::Result<()> {
    let note = receive(source.directory())?;
    if note.filter_flags & (libc::NOTE_DELETE | libc::NOTE_RENAME) != 0 {
        return Err(io::Error::other("installer state directory replaced"));
    }
    Ok(())
}

fn follow(state: &Path, changes: impl Events, desktop: &mut impl Desktop) -> io::Result<()> {
    let mut keeper = Keeper::default();
    let mut last = None;
    let mut retry = None;
    loop {
        // Changes was armed before this first read. A manual launch racing
        // the previous exit remains queued. Never consume one owner twice.
        match registered(state) {
            Ok(owner) if last != Some(owner) => {
                let result = verified_exit(&changes, owner);
                // A failed attach may not produce a directory event. Retry once
                // immediately, then on changes; never spin on a stale record.
                if result.is_ok() {
                    last = Some(owner);
                } else if retry != Some(owner) {
                    retry = Some(owner);
                    continue;
                }
                retry = None;
                match result {
                    Ok(Note {
                        filter_flags,
                        data: raw,
                        ..
                    }) if filter_flags & EXIT == EXIT => {
                        if let Ok(status) = i32::try_from(raw) {
                            observed(state, owner, status, &mut keeper, desktop);
                        }
                    }
                    Ok(_) => desktop.problem("kernel omitted GUI exit status"),
                    Err(e) => desktop.problem(&format!("no verified GUI exit: {e}")),
                }
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                desktop.problem(&format!("registration: {e}"))
            }
            _ => {}
        }
        changed(&changes)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        seconds: u64,
        opened: Vec<u64>,
        problems: Vec<String>,
    }
    impl Desktop for Fake {
        fn now(&self) -> Duration {
            Duration::from_secs(self.seconds)
        }
        fn problem(&mut self, why: &str) {
            self.problems.push(why.to_owned());
        }
        fn reopen(&mut self) {
            self.opened.push(self.seconds);
        }
    }

    struct Answer(std::cell::RefCell<std::collections::VecDeque<io::Result<Note>>>);
    impl Answer {
        fn new(filter_flags: u32, data: i64) -> Self {
            Self(std::cell::RefCell::new(
                [Ok(Note {
                    flags: 0,
                    filter_flags,
                    data,
                })]
                .into(),
            ))
        }
    }
    impl Queue for Answer {
        fn read(&self) -> io::Result<Note> {
            self.0.borrow_mut().pop_front().expect("unexpected read")
        }
    }

    #[test]
    fn only_stable_gui_publishes() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        let identity = || Ok((dir.path().to_owned(), owner));
        let home = Path::new("/Users/example");
        let root = Path::new("/Users/example/Library/Application Support/io.hylla.app");
        let mut lines = Vec::new();
        let mut log = |line: &str| lines.push(line.to_owned());
        register_gui(Path::new("/tmp/Hylla"), home, root, &mut log, identity).unwrap();
        register_gui(
            Path::new(PROGRAM),
            home,
            Path::new("/tmp/test-root"),
            &mut log,
            identity,
        )
        .unwrap();
        assert!(!dir.path().join(OWNER).exists());
        register_gui(
            Path::new("/Applications/Hylla.app/Contents/MacOS/Hylla"),
            home,
            root,
            &mut log,
            identity,
        )
        .unwrap();
        assert_eq!(registered(dir.path()).unwrap(), owner);
        assert_eq!(
            lines,
            ["not the installed app: no crash keeper for this copy"; 2]
        );
    }

    #[test]
    fn teardown_crash_after_withdrawal_does_not_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        let owner = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        let mut app = Fake::default();
        publish(state, owner).unwrap();
        withdraw(state, Instance([0, 0, 0, 0, 0, 42, 0, 2])).unwrap();
        assert_eq!(registered(state).unwrap(), owner);
        withdraw(state, owner).unwrap();
        withdraw(state, owner).unwrap(); // AppKit and Tauri both announce the same quit.
        observed(state, owner, 11, &mut Keeper::default(), &mut app);
        fs::write(state.join(OWNER), b"malformed").unwrap();
        assert!(withdraw(state, owner).is_err());
        assert!(app.opened.is_empty());
        assert_eq!(
            app.problems,
            ["not reopening: registration gone or changed"]
        );
    }

    #[test]
    fn interrupted_attachment_and_failed_path_read_do_not_lose_the_gui() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        publish(dir.path(), owner).unwrap();
        let mut app = Fake::default();
        let source = Probe {
            interrupted: true.into(),
            path_error: true.into(),
            ..probe(owner)
        };
        // No directory write will rescue a missed attach.
        source.directory.0.borrow_mut().clear();
        source
            .directory
            .0
            .borrow_mut()
            .push_back(Err(io::Error::other("done")));
        assert!(follow(dir.path(), source, &mut app).is_err());
        assert_eq!(app.opened, [0]);
    }

    #[test]
    fn attach_refusal_and_empty_path_are_distinct_failures() {
        let owner = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        let denied = Probe {
            denied: true.into(),
            ..probe(owner)
        };
        assert_eq!(
            verified_exit(&denied, owner).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        let missing = Probe {
            path: "",
            ..probe(owner)
        };
        assert_eq!(
            verified_exit(&missing, owner).err().unwrap().to_string(),
            "proc_pidpath returned no path"
        );
    }

    struct Probe {
        denied: std::cell::Cell<bool>,
        interrupted: std::cell::Cell<bool>,
        path_error: std::cell::Cell<bool>,
        before: Option<Instance>,
        after: Option<Instance>,
        attached: std::cell::Cell<bool>,
        path: &'static str,
        directory: Answer,
    }
    impl Events for Probe {
        type Process = Answer;
        fn instance(&self, _: u32) -> Option<Instance> {
            if self.attached.get() {
                self.after
            } else {
                self.before
            }
        }
        fn program(&self, _: i32) -> io::Result<PathBuf> {
            if self.path_error.take() {
                return Err(io::Error::other("transient"));
            }
            Ok(self.path.into())
        }
        fn attach(&self, _: i32) -> io::Result<Answer> {
            if self.denied.take() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if self.interrupted.take() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.attached.set(true);
            Ok(Answer::new(0x84000000, 10))
        }
        fn directory(&self) -> &impl Queue {
            &self.directory
        }
    }
    fn probe(owner: Instance) -> Probe {
        Probe {
            denied: Default::default(),
            interrupted: Default::default(),
            path_error: Default::default(),
            before: Some(owner),
            after: Some(owner),
            attached: Default::default(),
            path: "/Applications/Hylla.app/Contents/MacOS/Hylla",
            directory: Answer::new(2, 0),
        }
    }

    #[test]
    fn only_the_same_gui_on_both_sides_of_attach_is_watched() {
        for pid in [0, 1, 2, 42, 2147483647, 2147483648, u32::MAX] {
            let owner = Instance([0, 0, 0, 0, 0, pid, 0, 1]);
            let source = probe(owner);
            let valid = matches!(pid, 2 | 42 | 2147483647);
            assert_eq!(verified_exit(&source, owner).is_ok(), valid);
            assert_eq!(source.attached.get(), valid);
        }
        let owner = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        let other = Some(Instance([0, 0, 0, 0, 0, 42, 0, 2]));
        let stale = Probe {
            before: other,
            ..probe(owner)
        };
        assert!(verified_exit(&stale, owner).is_err());
        assert!(!stale.attached.get());
        assert!(
            verified_exit(
                &Probe {
                    after: other,
                    ..probe(owner)
                },
                owner
            )
            .is_err()
        );
        assert!(
            verified_exit(
                &Probe {
                    path: "/other/Hylla",
                    ..probe(owner)
                },
                owner
            )
            .is_err()
        );
    }

    #[test]
    fn directory_removal_or_rename_stops_the_watch() {
        for flags in [1, 32, 33, 2] {
            let source = Probe {
                directory: Answer::new(flags, 0),
                ..probe(Instance([0; 8]))
            };
            assert_eq!(changed(&source).is_ok(), flags == 2);
        }
    }

    #[test]
    fn retry_only_interruption_and_surface_kernel_errors() {
        let q = Answer::new(2, 0);
        q.0.borrow_mut()
            .push_front(Err(io::ErrorKind::Interrupted.into()));
        assert_eq!(receive(&q).unwrap().filter_flags, 2);
        q.0.borrow_mut()
            .push_back(Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(
            receive(&q).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        q.0.borrow_mut().push_back(Ok(Note {
            flags: 0x4001,
            filter_flags: 0,
            data: 13,
        }));
        assert_eq!(receive(&q).err().unwrap().raw_os_error(), Some(13));
    }

    #[test]
    fn each_registration_needs_its_own_confirmed_exit() {
        struct Source<'a>(&'a Path, std::cell::Cell<usize>);
        impl Events for Source<'_> {
            type Process = Answer;
            fn instance(&self, _: u32) -> Option<Instance> {
                registered(self.0).ok()
            }
            fn program(&self, _: i32) -> io::Result<PathBuf> {
                Ok(PROGRAM.into())
            }
            fn directory(&self) -> &impl Queue {
                self
            }
            fn attach(&self, _: i32) -> io::Result<Answer> {
                let owner = registered(self.0)?;
                let (flags, data) = match owner.version() {
                    1 => (0x80000000, 10), // NOTE_EXIT alone
                    2 => (0x84000000, 10),
                    3 => (0x04000000, 10), // no exit
                    4 => (0x84000000, 0x6500),
                    5 => (0, 10), // neither flag: never trust the status word
                    _ => unreachable!(),
                };
                Ok(Answer::new(flags, data))
            }
        }
        impl Queue for Source<'_> {
            fn read(&self) -> io::Result<Note> {
                let i = self.1.get();
                self.1.set(i + 1);
                if i == 0 {
                    fs::write(self.0.join(OWNER), b"broken registration")?;
                    return Ok(Note {
                        flags: 0,
                        filter_flags: 2,
                        data: 0,
                    });
                }
                let version = [1, 2, 2, 3, 4, 5]
                    .get(i - 1)
                    .ok_or_else(|| io::Error::other("done"))?;
                publish(self.0, Instance([0, 0, 0, 0, 0, 42, 0, *version]))?;
                Ok(Note {
                    flags: 0,
                    filter_flags: 2,
                    data: 0,
                })
            }
        }
        let folder = tempfile::tempdir().unwrap();
        let mut app = Fake::default();
        let source = Source(folder.path(), Default::default());
        assert!(follow(folder.path(), source, &mut app).is_err());
        assert_eq!(app.opened, [0, 0]);
        assert!(app.problems[0].starts_with("registration:"));
        assert_eq!(app.problems[1..], ["kernel omitted GUI exit status"; 3]);
    }

    #[test]
    fn registration_requires_a_private_owned_directory_and_no_symlink() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let folder = tempfile::tempdir().unwrap();
        let state = folder.path();
        let uid = state.metadata().unwrap().uid();
        fs::set_permissions(state, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(trusted(state.into(), uid).is_ok());
        assert!(trusted(state.into(), uid + 1).is_err());
        let owner = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        publish(state, owner).unwrap();
        fs::rename(state.join(OWNER), state.join("other")).unwrap();
        symlink("other", state.join(OWNER)).unwrap();
        let mut app = Fake::default();
        observed(state, owner, 10, &mut Keeper::default(), &mut app);
        assert!(app.opened.is_empty());
        fs::set_permissions(state, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(trusted(state.into(), uid).is_err());
    }

    #[test]
    fn only_the_current_owner_outside_an_install_can_restart() {
        let folder = tempfile::tempdir().unwrap();
        let state = folder.path();
        let mut app = Fake::default();
        let mut keeper = Keeper::default();
        let first = Instance([0, 0, 0, 0, 0, 42, 0, 1]);
        let next = Instance([0, 0, 0, 0, 0, 42, 0, 2]);
        publish(state, first).unwrap();
        publish(state, next).unwrap();
        observed(state, first, 10, &mut keeper, &mut app);
        let lock = std::fs::File::open(state).unwrap();
        lock.try_lock().unwrap();
        observed(state, next, 10, &mut keeper, &mut app);
        drop(lock);
        std::fs::create_dir(state.join("keeper-paused")).unwrap();
        observed(state, next, 10, &mut keeper, &mut app);
        assert!(app.opened.is_empty());
        assert_eq!(
            app.problems,
            [
                "not reopening: registration gone or changed",
                "not reopening: install state locked",
                "not reopening: keeper paused or pause unknown"
            ]
        );
        std::fs::remove_dir(state.join("keeper-paused")).unwrap();
        observed(state, next, 10, &mut keeper, &mut app);
        assert_eq!(app.opened, [0]);
    }

    #[test]
    fn third_crash_in_five_minutes_stops_reopens_until_the_window_clears() {
        let mut keeper = Keeper::default();
        let mut app = Fake::default();
        for seconds in [0, 10, 299, 300, 599, 600] {
            app.seconds = seconds;
            keeper.ended(10, &mut app);
        }
        assert_eq!(app.opened, [0, 10, 599, 600]);
    }

    #[test]
    fn only_crash_signals_and_an_unwound_panic_reopen_the_app() {
        for status in [10, 11, 4, 6, 8, 5, 0x6500, 0x8b] {
            let mut app = Fake::default();
            Keeper::default().ended(status, &mut app);
            assert_eq!(app.opened, [0], "wait status {status}");
        }
        for status in [0, 0x100, 15, 9, 2, 1, 0x6600, 0x7f] {
            let mut app = Fake::default();
            Keeper::default().ended(status, &mut app);
            assert!(app.opened.is_empty(), "wait status {status}");
        }
    }
}
