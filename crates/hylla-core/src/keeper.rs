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

/// Called only by the GUI after it holds app.lock. A helper, a second copy or
/// a development build must never replace the installed owner's registration.
///
/// # Errors
/// The installer state or this process's identity cannot be read or published.
pub fn register() -> io::Result<()> {
    if std::env::current_exe()? != Path::new(PROGRAM) {
        return Ok(());
    }
    let owner = SystemProcesses
        .instance(std::process::id())
        .ok_or_else(|| io::Error::other("no GUI audit token"))?;
    publish(&state_dir()?, owner)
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
        return;
    };
    if lock.try_lock_shared().is_ok()
        && state
            .join("keeper-paused")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        && registered(state).ok() == Some(owner)
    {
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

trait Events {
    fn exit(&self, owner: Instance) -> io::Result<(u32, i64)>;
    fn wait(&self) -> io::Result<()>;
}

fn follow(state: &Path, changes: impl Events, desktop: &mut impl Desktop) -> io::Result<()> {
    let mut keeper = Keeper::default();
    let mut last = None;
    loop {
        // Changes was armed before this first read. A manual launch racing
        // the previous exit remains queued. Never consume one owner twice.
        match registered(state) {
            Ok(owner) if last != Some(owner) => {
                last = Some(owner);
                match changes.exit(owner) {
                    Ok((flags, raw)) if flags & events::EXIT == events::EXIT => {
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
        changes.wait()?;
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

    #[test]
    fn each_registration_needs_its_own_confirmed_exit() {
        struct Source<'a>(&'a Path, std::cell::Cell<usize>);
        impl Events for Source<'_> {
            fn exit(&self, owner: Instance) -> io::Result<(u32, i64)> {
                match owner.version() {
                    1 => Ok((0x80000000, 10)), // NOTE_EXIT alone
                    2 => Ok((0x84000000, 10)),
                    3 => Ok((0x04000000, 10)), // no exit
                    4 => Ok((0x84000000, 0x6500)),
                    _ => unreachable!(),
                }
            }
            fn wait(&self) -> io::Result<()> {
                let i = self.1.get();
                let version = [1, 2, 2, 3, 4]
                    .get(i)
                    .ok_or_else(|| io::Error::other("done"))?;
                self.1.set(i + 1);
                publish(self.0, Instance([0, 0, 0, 0, 0, 42, 0, *version]))
            }
        }
        let folder = tempfile::tempdir().unwrap();
        let mut app = Fake::default();
        let source = Source(folder.path(), Default::default());
        assert!(follow(folder.path(), source, &mut app).is_err());
        assert_eq!(app.opened, [0, 0]);
        assert_eq!(app.problems, ["kernel omitted GUI exit status"; 2]);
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
