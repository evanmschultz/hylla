//! The desktop's link to the session daemon: one per data directory, started
//! detached as its own program beside this app's executable, so every shell
//! outlives a quit, a crash or an update of the app, the next launch attaches
//! to it again, and no process listing shows it as the app.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(all(feature = "wdio", target_os = "macos"))]
#[path = "quit_spawn.rs"]
mod quit_spawn;

use hylla_sessions::launch::{DaemonChild, DaemonCommand};
use hylla_sessions::{Client, ClientError, Listed, Open};
use hylla_settings::{TerminalSessionBounds, TERMINAL_SESSIONS_KEY};
use portable_pty::CommandBuilder;

/// The daemon's socket and log, in the data directory: one daemon per data
/// directory, so a test app with its own directory never meets the user's.
/// The CLI and MCP find the same socket through `DataDirs`.
const SOCKET_FILE: &str = hylla_config::TERMINAL_SESSIONS_SOCKET;
const LOG_FILE: &str = "sessions-daemon.log";

/// Between checks for a daemon this app just started.
const START_POLL: Duration = Duration::from_millis(20);

pub(crate) struct Link {
    socket: PathBuf,
    log: PathBuf,
    /// This app's own executable: a daemon still running it is an older
    /// build's, to be moved to `program`.
    exe: PathBuf,
    /// The daemon's own program, beside `exe`, so it is never listed as the app.
    program: PathBuf,
    bounds: TerminalSessionBounds,
    /// One start at a time from this process; another process racing it is
    /// the daemon's own lock to settle.
    starting: Mutex<()>,
    /// Held while a running daemon is asked whether it is this version's,
    /// and moved here if it is not; true once that has run.
    checked: Mutex<bool>,
    /// Words for the person, once, when the terminals could not move to
    /// this version's terminal service, and what they are about.
    notice: Mutex<Option<(NoticeKind, String)>>,
    /// Why the service before the one this app last started is gone, so a
    /// saved tab whose shell went with it can say so when restored.
    ended: Mutex<Option<super::ShellsEnded>>,
    /// The log said once that the service does not say its input bound.
    unsaid_bound: std::sync::atomic::AtomicBool,
}

/// What a notice about the terminal service says happened: its title says
/// that, in a few words, and what the person may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    /// The terminals still run on an older service, and keep working there.
    Older,
    /// Terminals may have ended while moving to this version's service.
    Ended,
}

impl NoticeKind {
    fn title(self) -> &'static str {
        match self {
            Self::Older => "Your terminals run on an older terminal service. They keep working.",
            Self::Ended => "Some terminals may have ended in the update. Check your tabs.",
        }
    }
}

static LINK: OnceLock<Result<Link, String>> = OnceLock::new();

/// Called once at startup, and only with the data directory claimed: a second
/// app on it would take the first one's terminals. A failure is kept, not
/// raised: the app runs, and each terminal it cannot open says why.
pub(crate) fn install(
    _claim: &crate::instance::Claim,
    data_root: &Path,
    bounds: Result<Option<TerminalSessionBounds>, String>,
) {
    let link = Link::new(data_root, bounds);
    if let Err(e) = &link {
        log::error!("terminal sessions: {e}");
    }
    if LINK.set(link).is_err() {
        log::error!("terminal sessions: the daemon link was installed twice; the first is kept");
    }
}

#[cfg(not(test))]
pub(crate) fn link() -> Result<&'static Link, String> {
    match LINK.get() {
        Some(Ok(link)) => Ok(link),
        Some(Err(e)) => Err(e.clone()),
        None => Err("terminal sessions: the daemon link was never installed".into()),
    }
}

/// Tests reach a real daemon, served from this process on its own socket, so
/// every terminal a test opens goes the way the app's do.
#[cfg(test)]
pub(crate) fn link() -> Result<&'static Link, String> {
    static TEST: std::sync::LazyLock<Link> = std::sync::LazyLock::new(test_support::in_process);
    Ok(&TEST)
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A daemon on a fresh socket, serving from a thread for the life of the
    /// test process, with the shipped bounds.
    pub(crate) fn in_process() -> Link {
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        // Short: the socket's whole path must fit a Unix socket address.
        let dir = crate::test_dirs::for_process("hl");
        let link = Link::new(&dir, Ok(Some(bounds))).expect("a test link");
        serve(&link.socket, bounds);
        link
    }

    /// Serves `socket` from a thread of this process until it exits.
    pub(crate) fn serve(socket: &Path, bounds: TerminalSessionBounds) {
        let ms = |n: std::num::NonZeroU64| Duration::from_millis(n.get());
        let daemon = hylla_sessions::Daemon::bind(hylla_sessions::Config {
            socket: socket.to_owned(),
            client_write_timeout: ms(bounds.client_write_timeout_ms),
            open_timeout: ms(bounds.open_timeout_ms),
            input_timeout: ms(bounds.input_timeout_ms),
            // Served inside the test process, which is no daemon to restart.
            relaunch: None,
        })
        .expect("the test daemon binds");
        thread::Builder::new()
            .name("hylla-sessions-test-daemon".into())
            .spawn(move || {
                if let Err(e) = daemon.serve() {
                    panic!("the test daemon stopped: {e}");
                }
            })
            .expect("the test daemon's thread");
    }

    /// A link to a daemon of the test's own, so a test that lists or ends
    /// every session never touches another test's. Leaked, as the app's is
    /// static: a session holds its link for as long as it lives.
    pub(crate) fn private() -> (&'static Link, tempfile::TempDir) {
        private_with(hylla_settings::shipped_terminal_sessions().expect("the shipped bounds"))
    }

    /// A daemon serving `running`, and this app's link to it declaring
    /// `ours`: the setting changed while the service ran on.
    pub(crate) fn private_changed(
        running: TerminalSessionBounds,
        ours: TerminalSessionBounds,
    ) -> (&'static Link, tempfile::TempDir) {
        let dir = tempfile::Builder::new()
            .prefix("hl")
            .tempdir()
            .expect("a socket dir");
        let theirs = Link::new(dir.path(), Ok(Some(running))).expect("the service's link");
        serve(&theirs.socket, running);
        let link = Link::new(dir.path(), Ok(Some(ours))).expect("the app's link");
        (Box::leak(Box::new(link)), dir)
    }

    /// A daemon of its own, serving `bounds`: a test that waits out one of
    /// them declares it short.
    pub(crate) fn private_with(
        bounds: TerminalSessionBounds,
    ) -> (&'static Link, tempfile::TempDir) {
        let dir = tempfile::Builder::new()
            .prefix("hl")
            .tempdir()
            .expect("a socket dir");
        let link = Link::new(dir.path(), Ok(Some(bounds))).expect("a test link");
        serve(&link.socket, bounds);
        (Box::leak(Box::new(link)), dir)
    }

    /// Leaves `link` a notice that terminals ended, as a failed move does,
    /// without an older service to move from.
    pub(crate) fn tell_ended(link: &Link, words: &str) {
        *link.notice.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((NoticeKind::Ended, words.to_owned()));
    }

    /// A link for an app whose executable is `exe`, starting `program` as
    /// its daemon, with `bounds`.
    pub(crate) fn starting(
        dir: &Path,
        bounds: TerminalSessionBounds,
        exe: PathBuf,
        program: PathBuf,
    ) -> Link {
        Link::at(dir, Ok(Some(bounds)), exe, program).expect("a test link")
    }
}

#[cfg(test)]
mod process_dir_tests {
    use super::*;

    /// Run alone by the test below, in a child process: reaches the shared
    /// test daemon, so its socket dir exists while the child runs.
    #[test]
    #[ignore = "run by the_test_daemons_socket_dir_is_gone_once_its_process_exits"]
    fn uses_the_test_daemon() {
        let link = link().expect("the test daemon");
        assert!(link.socket.exists(), "{}", link.socket.display());
    }

    #[test]
    fn the_test_daemons_socket_dir_is_gone_once_its_process_exits() {
        let left = hylla_test_support::tmp_leak::left_in_tmp(
            "modules::pty::daemon::process_dir_tests::uses_the_test_daemon",
            true,
        );
        assert_eq!(
            left,
            Vec::<String>::new(),
            "the socket dir outlived its process"
        );
    }
}

/// The name the daemon holds terminal `id` under, wherever it was started:
/// the phone never owns a terminal.
pub(crate) fn session_name(id: u32) -> String {
    hylla_sessions::terminals::session_name(id)
}

/// Why a service is gone, from when its socket was bound and when the
/// computer last started.
pub(crate) fn ended_by(
    bound: Option<std::time::SystemTime>,
    booted: Option<std::time::SystemTime>,
) -> super::ShellsEnded {
    match (bound, booted) {
        (Some(bound), Some(booted)) if bound < booted => super::ShellsEnded::Restart,
        _ => super::ShellsEnded::Stopped,
    }
}

/// When the computer last started; `None` where it cannot say, and the words
/// then name only the stopped service, which is true either way.
fn booted_at() -> Option<std::time::SystemTime> {
    #[cfg(target_os = "macos")]
    {
        let mut tv = libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        };
        let mut size = std::mem::size_of::<libc::timeval>();
        let mut mib = [libc::CTL_KERN, libc::KERN_BOOTTIME];
        // SAFETY: the buffer is a timeval and `size` says so; kern.boottime
        // writes one timeval and nothing more.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                2,
                std::ptr::addr_of_mut!(tv).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        let secs = u64::try_from(tv.tv_sec).ok().filter(|s| *s > 0);
        let micros = u32::try_from(tv.tv_usec).ok()?;
        (rc == 0)
            .then_some(secs)
            .flatten()
            .map(|s| std::time::UNIX_EPOCH + Duration::new(s, micros.saturating_mul(1000)))
    }
    #[cfg(target_os = "linux")]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes one timespec into the one given.
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } != 0 {
            return None;
        }
        let up = Duration::new(
            u64::try_from(ts.tv_sec).ok()?,
            u32::try_from(ts.tv_nsec).ok()?,
        );
        std::time::SystemTime::now().checked_sub(up)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// The terminal number in a name this app gives, or one an older build gave
/// a terminal a phone started; `None` for any other name. Whatever a launch
/// finds in the daemon is a desktop terminal, usable from the desktop and any
/// paired phone.
pub(crate) fn parse_name(name: &str) -> Option<u32> {
    hylla_sessions::terminals::id_of(name)
}

impl Link {
    fn new(
        data_root: &Path,
        bounds: Result<Option<TerminalSessionBounds>, String>,
    ) -> Result<Self, String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("terminal sessions: this app's own executable is unknown: {e}"))?;
        let program = hylla_sessions::serve::program_beside(&exe).ok_or_else(|| {
            format!(
                "terminal sessions: {} has no folder to find {} in",
                exe.display(),
                hylla_sessions::serve::PROGRAM
            )
        })?;
        Self::at(data_root, bounds, exe, program)
    }

    /// `program` is what runs as the daemon: the one beside `exe`, except in
    /// a test that watches what a start is given.
    fn at(
        data_root: &Path,
        bounds: Result<Option<TerminalSessionBounds>, String>,
        exe: PathBuf,
        program: PathBuf,
    ) -> Result<Self, String> {
        let bounds = bounds?.ok_or_else(|| {
            format!(
                "settings.db declares no `{TERMINAL_SESSIONS_KEY}`; terminals cannot open until it is declared"
            )
        })?;
        let socket = data_root.join(SOCKET_FILE);
        // SAFETY: sockaddr_un is plain data; an all-zero one is valid.
        let room = unsafe { std::mem::zeroed::<libc::sockaddr_un>() }
            .sun_path
            .len();
        if socket.as_os_str().len() >= room {
            return Err(format!(
                "the session socket {} is {} bytes; a unix socket path must be under {room}. Set HYLLA_DATA_DIR to a shorter directory",
                socket.display(),
                socket.as_os_str().len()
            ));
        }
        Ok(Self {
            socket,
            log: data_root.join(LOG_FILE),
            exe,
            program,
            bounds,
            starting: Mutex::new(()),
            checked: Mutex::new(false),
            notice: Mutex::new(None),
            ended: Mutex::new(None),
            unsaid_bound: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Why a shell a saved tab names is gone, when no person closed it.
    pub(crate) fn ended(&self) -> super::ShellsEnded {
        self.ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or(super::ShellsEnded::Stopped)
    }

    /// The sessions a person closed while the running daemon has served,
    /// starting it first if none is running: a new one has none. A daemon
    /// that answers for its live shells but not for the closed ones, as one
    /// from before that record does, names none: every saved tab stays and
    /// the live shells come back, rather than none of them until it stops,
    /// and the person is told what could not be checked.
    pub(crate) fn closed(&self) -> Result<Vec<String>, String> {
        self.ensure()?;
        self.closed_running()
    }

    /// [`Link::closed`] of the running daemon. Never starts one.
    pub(crate) fn closed_running(&self) -> Result<Vec<String>, String> {
        let unread = match hylla_sessions::list_closed(&self.socket, self.timeout()) {
            Ok(closed) => return Ok(closed),
            // How a daemon answers a request it cannot read.
            Err(e @ ClientError::Refused(_)) => e,
            Err(e) => return Err(self.say(e)),
        };
        if let Err(listing) = hylla_sessions::list(&self.socket, self.timeout()) {
            return Err(self.say(listing));
        }
        log::warn!("terminal sessions: the closed terminals could not be read: {unread}");
        let mut notice = self.notice.lock().unwrap_or_else(PoisonError::into_inner);
        let words = closed_unread_words();
        match notice.as_mut() {
            Some((_, said)) if said.contains(&words) => {}
            // A notice already said keeps its title: terminals that ended
            // outweigh a service that is older.
            Some((_, said)) => {
                said.push(' ');
                said.push_str(&words);
            }
            None => *notice = Some((NoticeKind::Older, words)),
        }
        Ok(Vec::new())
    }

    /// What the person should hear about the terminal service, once.
    pub(crate) fn take_service_notice(&self) -> Option<super::ServiceNotice> {
        self.notice
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .map(|(kind, words)| super::ServiceNotice {
                title: kind.title(),
                words,
            })
    }

    #[cfg(test)]
    pub(crate) fn take_notice(&self) -> Option<String> {
        self.take_service_notice().map(|n| n.words)
    }

    /// Moves every terminal to this app's own terminal service when the one
    /// running was started from an older build of this same program: the
    /// shells keep running, and the new service speaks this app's version.
    /// Once per launch, before any terminal is listed or opened. True when
    /// this call was that once, so whoever answers must be asked again.
    fn move_to_this_version(&self) -> bool {
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if *checked {
            return false;
        }
        *checked = true;
        self.move_once();
        true
    }

    fn move_once(&self) {
        let identity = match hylla_sessions::identify(&self.socket, self.timeout()) {
            Ok(identity) => identity,
            // It answered a moment ago; gone now, it stopped since, and
            // any terminal it held ended with it.
            Err(e) if self.gone(&e) => {
                let words = ended_words(None);
                log::warn!("terminal sessions: {words}");
                *self.notice.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((NoticeKind::Ended, words));
                return;
            }
            Err(e) => {
                log::warn!(
                    "terminal sessions: the running terminal service cannot say what it is, so \
                     it is kept as it is: {e}"
                );
                return;
            }
        };
        let Some(theirs) = handover_from(&identity, &self.exe, &self.program) else {
            return;
        };
        // What it runs before the move, when it speaks this app's protocol,
        // so a move it does not survive can name what ended.
        let before = hylla_sessions::list(&self.socket, self.timeout())
            .ok()
            .map(|listed| running_names(&listed));
        let b = &self.bounds;
        let request = hylla_sessions::Handover {
            exe: theirs,
            timeout_ms: b.handover_timeout_ms.get(),
            client_write_timeout_ms: Some(b.client_write_timeout_ms.get()),
            open_timeout_ms: Some(b.open_timeout_ms.get()),
            input_timeout_ms: Some(b.input_timeout_ms.get()),
        };
        let reply = Duration::from_millis(b.handover_timeout_ms.get())
            + Duration::from_millis(b.connect_timeout_ms.get());
        match hylla_sessions::handover(&self.socket, &request, reply) {
            Ok(pid) => log::info!(
                "terminal sessions: moved every terminal from pid {} to this version's terminal \
                 service, pid {pid}",
                identity.pid
            ),
            Err(e) => {
                let Some((kind, words)) = self.after_failed_move(identity.pid, before, &e) else {
                    return;
                };
                log::warn!("terminal sessions: {words}");
                *self.notice.lock().unwrap_or_else(PoisonError::into_inner) = Some((kind, words));
            }
        }
    }

    /// Whether the service that just failed with `e` has stopped: nothing
    /// listens on its socket, now or when `e` was raised.
    fn gone(&self, e: &ClientError) -> bool {
        matches!(e, ClientError::DaemonNotRunning { .. })
            || matches!(
                hylla_sessions::identify(&self.socket, self.timeout()),
                Err(ClientError::DaemonNotRunning { .. })
            )
    }

    /// What is true once a move did not report success, read from whoever
    /// answers now: the old service still serving, a new one serving what
    /// was handed to it, or nobody. `None` when no terminal is known lost:
    /// what a new service lists is what reached it.
    fn after_failed_move(
        &self,
        old_pid: u32,
        before: Option<Vec<String>>,
        e: &ClientError,
    ) -> Option<(NoticeKind, String)> {
        let ended = |words: String| (NoticeKind::Ended, words);
        match hylla_sessions::identify(&self.socket, self.timeout()) {
            Ok(now) if now.pid == old_pid => Some((NoticeKind::Older, handover_failed_words(e))),
            // The old service stopped after handing its terminals over: the
            // new one serves whatever reached it.
            Ok(now) => match hylla_sessions::list(&self.socket, self.timeout()) {
                Ok(listed) => {
                    let words = after_new_service(before, &running_names(&listed));
                    if words.is_none() {
                        log::info!(
                            "terminal sessions: the move to this version finished in pid {} \
                             after the old service stopped ({e})",
                            now.pid
                        );
                    }
                    words.map(ended)
                }
                Err(listing) => Some(ended(unknown_words(&listing))),
            },
            Err(asking) if self.gone(&asking) => match before {
                Some(names) if names.is_empty() => None,
                names => Some(ended(ended_words(names.as_deref()))),
            },
            Err(asking) => Some(ended(unknown_words(&asking))),
        }
    }

    #[cfg(test)]
    pub(crate) fn socket(&self) -> &Path {
        &self.socket
    }

    pub(crate) fn timeout(&self) -> Duration {
        Duration::from_millis(self.bounds.connect_timeout_ms.get())
    }

    /// How long a write the daemon would not take waits for its word that the
    /// input stalled: the input bound the serving daemon says it runs with,
    /// and one connect bound over it for the word to travel. Past it, the
    /// daemon hangs. `theirs` is what the daemon just attached said.
    pub(crate) fn bound_stall_wait(
        &self,
        writer: &mut hylla_sessions::client::Writer,
        theirs: Option<u64>,
    ) {
        let declared = Duration::from_millis(self.bounds.input_timeout_ms.get());
        writer.set_stall_wait(self.timeout(), declared);
        // A daemon that does not say keeps whatever bound it started with,
        // which can differ from this app's setting: the wait is a guess.
        if theirs.is_none() && !self.unsaid_bound.swap(true, Ordering::Relaxed) {
            log::warn!(
                "terminal sessions: the running terminal service does not say how long it waits \
                 on a shell that takes no input, so a stalled paste waits on this app's own \
                 setting ({} ms); if the service started with a longer one, a stall can show \
                 the terminal as lost before the service says the input was dropped",
                declared.as_millis()
            );
        }
    }

    /// After the declared quiet spell, a terminal asks the daemon whether it
    /// still answers, within one connect bound: one that does not is lost.
    pub(crate) fn bound_liveness(&self, reader: &mut hylla_sessions::client::Reader) {
        reader.set_liveness(
            Duration::from_millis(self.bounds.liveness_check_ms.get()),
            self.timeout(),
        );
    }

    /// Every session the daemon holds, starting it first if none is running.
    pub(crate) fn list(&self) -> Result<Vec<Listed>, String> {
        self.ensure()?;
        hylla_sessions::list(&self.socket, self.timeout()).map_err(|e| self.say(e))
    }

    /// Every session the running daemon holds. Never starts one.
    pub(crate) fn listed(&self) -> Result<Vec<Listed>, String> {
        hylla_sessions::list(&self.socket, self.timeout()).map_err(|e| self.say(e))
    }

    /// A connection to the running daemon that hears of each session as it
    /// becomes attachable. Never starts one.
    pub(crate) fn watch(&self) -> Result<hylla_sessions::client::Watch, String> {
        hylla_sessions::client::watch(&self.socket, self.timeout()).map_err(|e| self.say(e))
    }

    pub(crate) fn open(&self, open: &Open) -> Result<Client, String> {
        self.ensure()?;
        Client::open(&self.socket, open, self.timeout()).map_err(|e| self.say(e))
    }

    /// Attaches to `name` in the running daemon. Never starts one: a daemon
    /// started now would hold nothing. `None` when no daemon runs or it
    /// holds no such session.
    pub(crate) fn attach(&self, name: &str) -> Result<Option<Client>, String> {
        match Client::attach(&self.socket, name, self.timeout()) {
            Ok(client) => Ok(Some(client)),
            Err(ClientError::NoSession(_) | ClientError::DaemonNotRunning { .. }) => Ok(None),
            Err(e) => Err(self.say(e)),
        }
    }

    /// Whether the daemon still runs `name`'s shell: `Err` with the reason
    /// when it cannot say. Only a daemon that answers, or none listening at
    /// all, settles it; one that is paused or slow says nothing, and a shell
    /// it still holds must never be called ended. Asks the one already
    /// running and never starts one: a daemon started now would hold nothing.
    pub(crate) fn running(&self, name: &str) -> Result<bool, String> {
        match hylla_sessions::list(&self.socket, self.timeout()) {
            Ok(listed) => Ok(listed
                .iter()
                .any(|l| l.session == name && l.exited.is_none())),
            Err(ClientError::DaemonNotRunning { .. }) => Ok(false),
            Err(e) => Err(self.say(e)),
        }
    }

    /// Ends `name` in the daemon without attaching to it: its shell is hung
    /// up, and whatever is still running in its session after the declared
    /// `close_grace_ms` is killed. A daemon that is not running, or
    /// that no longer holds the session, has nothing left to end, so neither
    /// starts a daemon nor fails.
    pub(crate) fn dismiss(&self, name: &str) -> Result<(), String> {
        let grace = Duration::from_millis(self.bounds.close_grace_ms.get());
        match hylla_sessions::dismiss(&self.socket, name, grace, self.timeout()) {
            Ok(_) | Err(ClientError::DaemonNotRunning { .. }) => Ok(()),
            Err(e) => Err(self.say(e)),
        }
    }

    /// Gives `name` the person's own label, or takes it away. False when the
    /// daemon holds no such session; a label past the declared
    /// `name_max_chars` is refused, naming the limit.
    pub(crate) fn rename(&self, name: &str, label: Option<&str>) -> Result<bool, String> {
        self.ensure()?;
        let max = self.bounds.name_max_chars.get();
        match hylla_sessions::rename(&self.socket, name, label, max, self.timeout()) {
            // The daemon's own words, which name the limit, for the person
            // who typed the name.
            Err(ClientError::Refused(why)) => Err(why),
            got => got.map_err(|e| self.say(e)),
        }
    }

    /// Keeps who has control of `name` with the session, so it outlives this
    /// app and every link. False when the daemon holds no such
    /// session.
    pub(crate) fn set_owner(
        &self,
        name: &str,
        owner: &hylla_sessions::Owner,
    ) -> Result<bool, String> {
        self.ensure()?;
        hylla_sessions::set_owner(&self.socket, name, Some(owner), self.timeout())
            .map_err(|e| self.say(e))
    }

    /// Writes the prompt reset into `name`'s output, for every viewer and
    /// every later replay. False when the daemon holds no such session.
    pub(crate) fn reset_modes(&self, name: &str) -> Result<bool, String> {
        self.ensure()?;
        hylla_sessions::reset_modes(&self.socket, name, self.timeout()).map_err(|e| self.say(e))
    }

    /// The daemon's socket, which names the service in a listing: one per
    /// data directory.
    pub(crate) fn service(&self) -> &Path {
        &self.socket
    }

    fn say(&self, e: ClientError) -> String {
        match e {
            // Read by the person at the terminal. Said only once a move to
            // this version was tried and did not happen, so it promises no
            // relaunch fixes it. It never names the service's process:
            // ending it ends every shell in it.
            ClientError::ProtocolMismatch { daemon, client, .. } => format!(
                "Hylla's terminal service is from another version of Hylla (it speaks version \
                 {daemon}, this app speaks {client}) and could not move to this version, so new \
                 terminals cannot open. Terminals already running in it keep running."
            ),
            e => format!("terminal sessions on {}: {e}", self.socket.display()),
        }
    }

    fn ensure(&self) -> Result<(), String> {
        if self.serving()? {
            return Ok(());
        }
        let _one = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        if self.serving()? {
            return Ok(());
        }
        // Before the new service binds the socket over the old one's: the old
        // socket's time is when the service that is gone began.
        let bound = std::fs::metadata(&self.socket)
            .and_then(|m| m.modified())
            .ok();
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(ended_by(bound, booted_at()));
        let mut child = self.start()?;
        let deadline = Instant::now() + Duration::from_millis(self.bounds.start_timeout_ms.get());
        let outcome = loop {
            // A daemon another launch started wins the lock, and ours exits
            // having found it serving: whoever answers is the one to use.
            match self.answers() {
                Ok(true) => break Ok(()),
                Ok(false) => {}
                Err(e) => break Err(e),
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    break Err(format!(
                        "the session daemon exited ({status}) before it served; its log is {}",
                        self.log.display()
                    ))
                }
                Ok(None) => {}
                Err(e) => break Err(format!("the session daemon cannot be watched: {e}")),
            }
            if Instant::now() >= deadline {
                break Err(format!(
                    "the session daemon did not answer within {} ms (`{TERMINAL_SESSIONS_KEY}`.start_timeout_ms); its log is {}",
                    self.bounds.start_timeout_ms,
                    self.log.display()
                ));
            }
            thread::sleep(START_POLL);
        };
        reap_later(child);
        outcome
    }

    /// Whether a daemon of this version serves, once any running one has been
    /// moved to this version. One that speaks another protocol is moved too:
    /// Identify and Handover never change shape, so an older build's daemon
    /// can always be asked, and refusing it would strand every terminal it
    /// holds on the old version. False when none is running.
    fn serving(&self) -> Result<bool, String> {
        match self.answering()? {
            Answering::Nobody => return Ok(false),
            // A move tried just now may have ended the service that answered.
            Answering::Ours => {
                if !self.move_to_this_version() {
                    return Ok(true);
                }
            }
            Answering::Other(_) => {
                self.move_to_this_version();
            }
        }
        match self.answering()? {
            Answering::Nobody => Ok(false),
            Answering::Ours => Ok(true),
            // Not moved: the notice, when there is one, says why.
            Answering::Other(e) => Err(self.say(e)),
        }
    }

    /// Whether a daemon answers on the socket; any failure other than none
    /// listening is an error, never a reason to start a second daemon.
    fn answers(&self) -> Result<bool, String> {
        match self.answering()? {
            Answering::Nobody => Ok(false),
            Answering::Ours => Ok(true),
            Answering::Other(e) => Err(self.say(e)),
        }
    }

    fn answering(&self) -> Result<Answering, String> {
        match hylla_sessions::list(&self.socket, self.timeout()) {
            Ok(_) => Ok(Answering::Ours),
            Err(ClientError::DaemonNotRunning { .. }) => Ok(Answering::Nobody),
            Err(e @ ClientError::ProtocolMismatch { .. }) => Ok(Answering::Other(e)),
            Err(e) => Err(self.say(e)),
        }
    }

    /// An ordinary child, never a process-group leader: the daemon makes its
    /// own session at startup, which a group leader cannot, and a daemon that
    /// stays in this app's session dies with it.
    fn start(&self) -> Result<DaemonChild, String> {
        if !self.program.is_file() {
            return Err(format!(
                "the session daemon's own program {} is missing from this install, so no \
                 terminal can open; reinstall Hylla",
                self.program.display()
            ));
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .map_err(|e| format!("the session daemon's log {}: {e}", self.log.display()))?;
        let b = &self.bounds;
        let child = DaemonCommand::new(&self.program)
            .arg("serve")
            .arg("--socket")
            .arg(&self.socket)
            .args([
                "--client-write-timeout-ms",
                &b.client_write_timeout_ms.to_string(),
            ])
            .args(["--open-timeout-ms", &b.open_timeout_ms.to_string()])
            .args(["--input-timeout-ms", &b.input_timeout_ms.to_string()])
            .place(log, 2)
            .spawn()
            .map_err(|e| {
                format!(
                    "the session daemon did not start from {}: {e}",
                    self.program.display()
                )
            })?;
        if let Some(why) = child.not_disclaimed() {
            log::warn!(
                "terminal sessions: daemon pid {} and the programs in its terminals answer to \
                 this app: {why}",
                child.id()
            );
        }
        #[cfg(all(feature = "wdio", target_os = "macos"))]
        if std::env::var_os(quit_spawn::ENABLE).as_deref() == Some(std::ffi::OsStr::new("1")) {
            if let Err(error) =
                quit_spawn::record(child.id(), self.socket.parent().expect("socket directory"))
            {
                log::error!("quit fixture cannot bind the daemon at launch: {error}");
            }
        }
        log::info!(
            "terminal sessions: started daemon pid {} on {}",
            child.id(),
            self.socket.display()
        );
        Ok(child)
    }
}

/// The program the daemon `identity` describes runs, when it should move to
/// this install's daemon program `program`: it is the request's `exe`, the one
/// path that daemon will start. Two daemons move. One running this app's
/// executable `exe`, as an older build ran it, whatever file is there now: it
/// is listed as the app, and its move starts `program`. And one running an
/// older build of `program`: the same path, now a different file. A daemon
/// started from another program entirely is left alone, and one that cannot
/// move is kept.
fn handover_from(
    identity: &hylla_sessions::Identity,
    exe: &Path,
    program: &Path,
) -> Option<String> {
    let (Some(theirs), Some(dev), Some(ino)) =
        (identity.exe.as_deref(), identity.exe_dev, identity.exe_ino)
    else {
        return None;
    };
    if !identity.can_hand_over {
        return None;
    }
    let same = |ours: &Path| match (Path::new(theirs).canonicalize(), ours.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => Path::new(theirs) == ours,
    };
    if same(exe) {
        return Some(theirs.to_owned());
    }
    if !same(program) {
        return None;
    }
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(program) {
        Ok(ours) => ((ours.dev(), ours.ino()) != (dev, ino)).then(|| theirs.to_owned()),
        Err(e) => {
            log::warn!(
                "terminal sessions: this install's daemon program {} cannot be read ({e}); the \
                 running terminal service is kept",
                program.display()
            );
            None
        }
    }
}

/// Read by the person who just updated Hylla: their terminals are fine, and
/// only the move to the newer service did not happen.
fn handover_failed_words(e: &ClientError) -> String {
    let why = match e {
        ClientError::HandoverFailed(why) => why.clone(),
        ClientError::Refused(_) => "it is too old to move".to_owned(),
        other => other.to_string(),
    };
    format!(
        "Your terminals keep running on the older terminal service until they close. It could \
         not move to this version: {}.",
        why.trim_end_matches('.')
    )
}

/// Read by the person who just updated Hylla, when the older service stopped
/// during the move: the terminals it held ended, named when they are known.
fn ended_words(names: Option<&[String]>) -> String {
    match names {
        Some(names) if !names.is_empty() => format!(
            "The older terminal service stopped while moving to this version, and these \
             terminals ended with it: {}.",
            names.join(", ")
        ),
        _ => "The older terminal service stopped while moving to this version, and any \
              terminals it held ended with it."
            .to_owned(),
    }
}

/// What to tell the person once a new service answers after a move that did
/// not report success, from what the old one ran before the move (`None`
/// when it spoke an older protocol and could not say) and what the new one
/// runs now. `None` only when the old list was read and every name on it is
/// still running.
fn after_new_service(before: Option<Vec<String>>, kept: &[String]) -> Option<String> {
    let Some(before) = before else {
        return Some(
            "The older terminal service stopped while moving to this version. It could not say \
             which terminals it held, so any that are not open now ended with it."
                .to_owned(),
        );
    };
    let ended: Vec<String> = before
        .into_iter()
        .filter(|name| !kept.contains(name))
        .collect();
    (!ended.is_empty()).then(|| ended_words(Some(&ended)))
}

/// Read by the person whose terminal service is older than this app: their
/// running terminals are back, and the tabs of any they closed may be too.
fn closed_unread_words() -> String {
    "Hylla could not check which terminals were closed: the terminal service running now is \
     older than this app. Every saved tab is kept, and a tab whose terminal is not running \
     says so; close any you no longer want."
        .to_owned()
}

/// When nothing can be learned of what survived the move, said as that.
fn unknown_words(e: &ClientError) -> String {
    format!(
        "The terminal service stopped answering while moving to this version ({e}), so \
         terminals may have ended."
    )
}

/// The sessions whose shells still run.
fn running_names(listed: &[Listed]) -> Vec<String> {
    listed
        .iter()
        .filter(|l| l.exited.is_none())
        .map(|l| l.session.clone())
        .collect()
}

/// Who answers on the daemon's socket.
enum Answering {
    Nobody,
    /// A daemon of this app's protocol.
    Ours,
    /// A daemon of another protocol, as its mismatch said.
    Other(ClientError),
}

/// The daemon is this app's child until the app exits; reaping it keeps a
/// daemon that dies meanwhile from lingering as a zombie.
fn reap_later(mut child: DaemonChild) {
    let pid = child.id();
    let spawned = thread::Builder::new()
        .name(format!("hylla-sessions-reap-{pid}"))
        .spawn(move || match child.wait() {
            Ok(status) => log::warn!("terminal sessions: daemon pid {pid} exited ({status})"),
            Err(e) => log::warn!("terminal sessions: daemon pid {pid} could not be waited on: {e}"),
        });
    if let Err(e) = spawned {
        log::warn!("terminal sessions: daemon pid {pid} will not be reaped: {e}");
    }
}

/// What the daemon needs to start the shell `cmd` describes, resolved the way
/// portable-pty resolves it, so a shell the daemon starts is the one the app
/// would have started itself.
pub(crate) fn open_request(
    name: String,
    cmd: &CommandBuilder,
    cols: u16,
    rows: u16,
    ring_bytes: usize,
) -> Result<Open, String> {
    if cmd.is_default_prog() {
        return Err("terminal sessions: the shell command names no program".into());
    }
    let cwd = cmd
        .get_cwd()
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .or_else(dirs::home_dir)
        .ok_or("terminal sessions: no working directory and no home directory")?;
    let mut argv = Vec::with_capacity(cmd.get_argv().len());
    for arg in cmd.get_argv() {
        argv.push(
            arg.to_str()
                .ok_or_else(|| format!("terminal sessions: argument {arg:?} is not UTF-8"))?
                .to_owned(),
        );
    }
    let program = Path::new(&argv[0]);
    if !program.is_absolute() {
        let resolved = which::which_in(program, cmd.get_env("PATH"), &cwd)
            .map_err(|e| format!("terminal sessions: {} not found on PATH: {e}", argv[0]))?;
        argv[0] = resolved
            .to_str()
            .ok_or_else(|| format!("terminal sessions: {} is not UTF-8", resolved.display()))?
            .to_owned();
    }
    // SHELL first, so a SHELL the command declares overrides it, as in
    // portable-pty.
    let mut env = vec![("SHELL".to_owned(), cmd.get_shell())];
    env.extend(
        cmd.iter_full_env_as_str()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
    );
    Ok(Open {
        session: name,
        argv,
        cwd: Some(
            cwd.to_str()
                .ok_or_else(|| format!("terminal sessions: {} is not UTF-8", cwd.display()))?
                .to_owned(),
        ),
        env,
        cols,
        rows,
        ring_bytes,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    })
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use std::process::{Command, Stdio};

    use super::*;
    use hylla_sessions::proto::{self, Tag};
    use hylla_test_support::warm_up::{admit, ADMIT_ARG, SCRIPT_ADMIT_LINE};

    fn ms(n: u64) -> NonZeroU64 {
        NonZeroU64::new(n).expect("nonzero")
    }

    /// The setting changed while the terminal service ran on with the bound it
    /// started with: a stalled paste waits on the service's bound, never the
    /// app's new one, so the service's word of the stall still arrives in time.
    #[test]
    fn a_stall_waits_on_the_input_bound_the_running_service_started_with() {
        let shipped = hylla_settings::shipped_terminal_sessions().expect("shipped bounds");
        let theirs = TerminalSessionBounds {
            input_timeout_ms: ms(4333),
            ..shipped
        };
        let ours = TerminalSessionBounds {
            input_timeout_ms: ms(60_000),
            connect_timeout_ms: ms(700),
            ..shipped
        };
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let running = Link::new(dir.path(), Ok(Some(theirs))).expect("the running service's link");
        super::test_support::serve(&running.socket, theirs);
        let app = Link::new(dir.path(), Ok(Some(ours))).expect("the app's link now");
        let client =
            hylla_sessions::Client::open(&app.socket, &sh_open("s"), app.timeout()).expect("open");
        let theirs_said = client.attached().input_timeout_ms;
        let mut writer = client.into_parts().expect("split").writer;
        app.bound_stall_wait(&mut writer, theirs_said);

        assert_eq!(theirs_said, Some(4333));
        assert_eq!(writer.stall_wait(), Some(Duration::from_millis(4333 + 700)));
    }

    /// An older service that does not say its bound: the app's own setting is
    /// used, and the log says once, for that service, that the wait is a guess.
    #[test]
    fn a_service_that_does_not_say_its_input_bound_is_waited_on_by_the_setting_loudly_once() {
        crate::modules::remote::log_capture::install();
        let bounds = TerminalSessionBounds {
            input_timeout_ms: ms(4321),
            connect_timeout_ms: ms(700),
            ..hylla_settings::shipped_terminal_sessions().expect("shipped bounds")
        };
        let (link, _dir) = test_support::private_with(bounds);
        // Said with the first shell, then never again.
        for (name, expected) in [("one", 1), ("two", 0), ("three", 0)] {
            let client = hylla_sessions::Client::open(&link.socket, &sh_open(name), link.timeout())
                .expect("open");
            let mut writer = client.into_parts().expect("split").writer;
            link.bound_stall_wait(&mut writer, None);
            assert_eq!(writer.stall_wait(), Some(Duration::from_millis(4321 + 700)));
            let said = crate::modules::remote::log_capture::take_containing("(4321 ms)");
            let warned = said
                .iter()
                .filter(|line| line.starts_with("WARN") && line.contains("does not say how long"))
                .count();
            assert_eq!(warned, expected, "shell {name}: {said:?}");
        }
    }

    fn sh_open(name: &str) -> Open {
        Open {
            session: name.into(),
            argv: vec!["/bin/sh".into()],
            cwd: None,
            env: vec![("PS1".into(), "$ ".into())],
            cols: 80,
            rows: 24,
            ring_bytes: 64 * 1024,
            space: None,
            name: None,
            name_max_chars: None,
            requested_space: None,
        }
    }

    /// A daemon that accepts and then says nothing costs the app exactly the
    /// declared connect timeout, never a compiled one.
    #[test]
    fn the_declared_connect_timeout_bounds_a_daemon_that_never_answers() {
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let bounds = TerminalSessionBounds {
            connect_timeout_ms: ms(150),
            ..hylla_settings::shipped_terminal_sessions().expect("the shipped bounds")
        };
        let link = test_support::starting(
            dir.path(),
            bounds,
            PathBuf::from("/nonexistent"),
            PathBuf::from("/nonexistent"),
        );
        let listener = UnixListener::bind(&link.socket).expect("bind");
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let silent = thread::spawn(move || {
            let accepted = listener.accept().expect("accept");
            // Held open and unanswered until the test has its answer.
            let _ = hold.recv();
            drop(accepted);
        });
        let started = Instant::now();
        let err = link.list().expect_err("a daemon that never answers");
        let took = started.elapsed();
        release.send(()).expect("release");
        silent.join().expect("the silent daemon");
        assert!(err.contains("within 150ms"), "{err}");
        assert!(
            took >= Duration::from_millis(150) && took < Duration::from_millis(1500),
            "the declared 150 ms bound took {took:?}"
        );
    }

    /// The daemon's own three bounds reach its command line as declared, and
    /// a daemon that never serves costs the app the declared start timeout.
    #[test]
    fn the_declared_bounds_reach_the_daemon_and_bound_its_start() {
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let exe = dir.path().join("never-serves");
        std::fs::write(
            &exe,
            format!(
                "#!/bin/sh\n{SCRIPT_ADMIT_LINE}printf '%s\\n' \"$@\" > \"$0.args\"\nexec sleep 2\n"
            ),
        )
        .expect("write the stand-in daemon");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        // macOS's check of this new file is paid here, so the 300 ms start
        // bound below times the link, not the OS.
        admit(&exe, &[ADMIT_ARG]);
        assert!(
            !dir.path().join("never-serves.args").exists(),
            "the warm-up start was recorded as the daemon's start"
        );
        let bounds = TerminalSessionBounds {
            connect_timeout_ms: ms(1000),
            start_timeout_ms: ms(300),
            client_write_timeout_ms: ms(4111),
            open_timeout_ms: ms(4222),
            input_timeout_ms: ms(4333),
            handover_timeout_ms: ms(4444),
            name_max_chars: ms(120),
            close_grace_ms: ms(1000),
            liveness_check_ms: ms(5000),
        };
        let link = test_support::starting(
            dir.path(),
            bounds,
            PathBuf::from("/nonexistent"),
            exe.clone(),
        );
        let started = Instant::now();
        let err = link.list().expect_err("a daemon that never serves");
        let took = started.elapsed();
        assert!(err.contains("within 300 ms"), "{err}");
        assert!(
            took >= Duration::from_millis(300) && took < Duration::from_millis(2000),
            "the declared 300 ms start took {took:?}"
        );
        let args_file = dir.path().join("never-serves.args");
        let deadline = Instant::now() + Duration::from_secs(5);
        let args = loop {
            if let Ok(args) = std::fs::read_to_string(&args_file) {
                if args.ends_with('\n') {
                    break args;
                }
            }
            assert!(Instant::now() < deadline, "the stand-in never ran");
            thread::sleep(Duration::from_millis(20));
        };
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(
            args.first().copied(),
            Some("serve"),
            "the daemon's own program serves; no app argument comes first: {args:?}"
        );
        for (flag, value) in [
            ("--client-write-timeout-ms", "4111"),
            ("--open-timeout-ms", "4222"),
            ("--input-timeout-ms", "4333"),
        ] {
            let at = args.iter().position(|a| *a == flag);
            assert_eq!(
                at.and_then(|i| args.get(i + 1)).copied(),
                Some(value),
                "{flag} in {args:?}"
            );
        }
    }

    /// The person at the terminal reads these words, so they are the whole
    /// of what is checked: the version each side speaks, that the move was
    /// tried, and that running terminals are safe. Here the service is a REAL
    /// daemon of a NEWER protocol, started from another program entirely,
    /// which this app never moves: it keeps its pid and its shell. The
    /// service's pid is never offered, as ending it ends every shell.
    #[test]
    fn a_daemon_of_another_version_is_named_in_plain_words_and_never_offers_its_pid() {
        let ours = hylla_sessions::PROTOCOL;
        let newer = sessions_program(Some(ours + 1));
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let link = test_support::starting(
            dir.path(),
            bounds,
            PathBuf::from("/nonexistent"),
            PathBuf::from("/nonexistent"),
        );
        let elsewhere = dir.path().join("another-program");
        std::fs::copy(&newer, &elsewhere).expect("the newer program");
        let mut reap = Reap::of(dir.path());
        let theirs = serve_real(&elsewhere, link.socket(), &[], &mut reap);
        assert_eq!(theirs.protocol, ours + 1, "{theirs:?}");
        let shell = open_shell(link.socket(), theirs.protocol, "desktop-3");
        reap.push(shell.pid);

        let err = link.list().expect_err("another version");
        assert_eq!(
            err,
            format!(
                "Hylla's terminal service is from another version of Hylla (it speaks version \
                 {}, this app speaks {ours}) and could not move to this version, so new \
                 terminals cannot open. Terminals already running in it keep running.",
                ours + 1
            )
        );
        assert!(
            !err.contains(&theirs.pid.to_string()),
            "the service's pid is offered: {err}"
        );
        let after = hylla_sessions::identify(link.socket(), link.timeout()).expect("still there");
        assert_eq!(after.pid, theirs.pid, "asked, never moved");
        assert!(alive(shell.pid), "its shell did not keep running");
        assert_eq!(
            link.take_notice(),
            None,
            "no move was tried, so none failed"
        );
    }

    fn identity_of(exe: &Path, can_hand_over: bool) -> hylla_sessions::Identity {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(exe).expect("stat");
        hylla_sessions::Identity {
            protocol: hylla_sessions::PROTOCOL,
            pid: 4242,
            exe: Some(exe.display().to_string()),
            exe_dev: Some(meta.dev()),
            exe_ino: Some(meta.ino()),
            can_hand_over,
        }
    }

    /// An update replaces the daemon's program at the same path with a new
    /// file: that is a reason to move. So is a daemon still running the app's
    /// own executable, as an older build ran it. The same file, another
    /// program, or a daemon that cannot move are left as they are. The move
    /// always names the program the daemon runs, the one it will start.
    #[test]
    fn a_daemon_moves_from_an_older_program_or_from_the_apps_own_executable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("Hylla");
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        std::fs::write(&exe, "app").expect("write");
        std::fs::write(&program, "old").expect("write");
        let theirs = |p: &Path| Some(p.display().to_string());
        let old = identity_of(&program, true);
        assert_eq!(handover_from(&old, &exe, &program), None, "the same file");
        // What an update does: a new file where the old one was.
        std::fs::remove_file(&program).expect("remove");
        std::fs::write(&program, "new").expect("write");
        assert_eq!(
            handover_from(&old, &exe, &program),
            theirs(&program),
            "a newer build at the same path"
        );
        let cannot = hylla_sessions::Identity {
            can_hand_over: false,
            ..old.clone()
        };
        assert_eq!(
            handover_from(&cannot, &exe, &program),
            None,
            "a daemon that cannot move"
        );
        let as_app = identity_of(&exe, true);
        assert_eq!(
            handover_from(&as_app, &exe, &program),
            theirs(&exe),
            "a daemon listed as the app, even this build's"
        );
        std::fs::remove_file(&exe).expect("remove");
        std::fs::write(&exe, "app, updated").expect("write");
        assert_eq!(
            handover_from(&as_app, &exe, &program),
            theirs(&exe),
            "an older build's daemon running the app"
        );
        let other = dir.path().join("Other");
        std::fs::write(&other, "x").expect("write");
        assert_eq!(
            handover_from(&identity_of(&other, true), &exe, &program),
            None,
            "another program"
        );
    }

    /// A launch after an update asks the running daemon to move to this
    /// build, with the declared bounds and no compiled one; when it cannot,
    /// the person is told once, in plain words, and the old daemon is kept
    /// with its shell. The old daemon is a REAL build of this tree; the
    /// update puts in its place a real program that records what it was
    /// started with and exits 3.
    #[test]
    fn a_launch_after_an_update_asks_to_move_with_the_declared_bounds_and_says_why_it_could_not() {
        let current = sessions_program(None);
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        std::fs::copy(&current, &program).expect("the older install's program");
        let bounds = TerminalSessionBounds {
            handover_timeout_ms: ms(7123),
            client_write_timeout_ms: ms(4111),
            open_timeout_ms: ms(4222),
            input_timeout_ms: ms(4333),
            ..hylla_settings::shipped_terminal_sessions().expect("the shipped bounds")
        };
        let link = test_support::starting(
            dir.path(),
            bounds,
            dir.path().join("Hylla"),
            program.clone(),
        );
        let mut reap = Reap::of(dir.path());
        let old = serve_real(&program, link.socket(), &[], &mut reap);
        let shell = open_shell(link.socket(), old.protocol, "desktop-5");
        reap.push(shell.pid);

        // The update: a new file where the old program was, one that fails.
        std::fs::remove_file(&program).expect("remove the older program");
        std::fs::write(
            &program,
            format!("#!/bin/sh\n{SCRIPT_ADMIT_LINE}printf '%s\\n' \"$@\" > \"$0.args\"\nexit 3\n"),
        )
        .expect("write the failing program");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        admit(&program, &[ADMIT_ARG]);
        assert!(
            !dir.path()
                .join(format!("{}.args", hylla_sessions::serve::PROGRAM))
                .exists(),
            "the warm-up start was recorded as the move's start"
        );

        let listed = link.list().expect("the old daemon still serves");
        link.list().expect("and is asked only once");
        let args = std::fs::read_to_string(
            dir.path()
                .join(format!("{}.args", hylla_sessions::serve::PROGRAM)),
        )
        .expect("the failing program ran, once");
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args.first().copied(), Some("import"), "{args:?}");
        for (flag, value) in [
            ("--timeout-ms", "7123"),
            ("--client-write-timeout-ms", "4111"),
            ("--open-timeout-ms", "4222"),
            ("--input-timeout-ms", "4333"),
        ] {
            let at = args.iter().position(|a| *a == flag);
            assert_eq!(
                at.and_then(|i| args.get(i + 1)).copied(),
                Some(value),
                "{flag} in {args:?}"
            );
        }
        let told = link.take_service_notice().expect("the person is told");
        // The title says what is true: the terminals run on, on the old one.
        assert_eq!(
            told.title,
            "Your terminals run on an older terminal service. They keep working."
        );
        let notice = told.words;
        assert!(
            notice.starts_with(
                "Your terminals keep running on the older terminal service until they close. It \
                 could not move to this version: the new terminal service exited (exit status: \
                 3)"
            ),
            "{notice}"
        );
        assert_eq!(link.take_notice(), None, "said once");
        // And what it says is so.
        let now = hylla_sessions::identify(link.socket(), link.timeout()).expect("still serving");
        assert_eq!(now.pid, old.pid, "the old daemon was replaced");
        assert_eq!(
            listed
                .iter()
                .map(|l| (l.session.as_str(), l.pid, l.exited.is_none()))
                .collect::<Vec<_>>(),
            [("desktop-5", shell.pid, true)]
        );
        assert!(alive(shell.pid), "the shell ended");
    }

    /// `hylla-sessions` built from this tree into a folder of its own under
    /// this test's target directory, speaking `protocol` when given (a build
    /// made through `hylla_sessions::proto::TEST_PROTOCOL_VAR`), else the
    /// shipped one. Built with the locked dependencies and no network, as the
    /// gate builds.
    fn sessions_program(protocol: Option<u32>) -> PathBuf {
        let exe = std::env::current_exe().expect("this test's executable");
        // <target>/<profile>/deps/<this test>
        let target = exe
            .ancestors()
            .nth(3)
            .expect("the test runs from a cargo target directory");
        let into = target.join("protocol-test").join(match protocol {
            Some(n) => format!("protocol-{n}"),
            None => "current".to_owned(),
        });
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let var = hylla_sessions::proto::TEST_PROTOCOL_VAR;
        let mut build = Command::new(env!("CARGO"));
        build
            .current_dir(&root)
            .args(["build", "--frozen", "-p", "hylla-sessions", "--bin"])
            .arg(hylla_sessions::serve::PROGRAM)
            .arg("--target-dir")
            .arg(&into);
        match protocol {
            Some(n) => build.env(var, n.to_string()),
            None => build.env_remove(var),
        };
        let out = build.output().expect("run cargo");
        assert!(
            out.status.success(),
            "building {} (protocol {protocol:?}) failed:\n{}",
            hylla_sessions::serve::PROGRAM,
            String::from_utf8_lossy(&out.stderr)
        );
        into.join("debug").join(hylla_sessions::serve::PROGRAM)
    }

    /// The daemon's own program at `program`, a file the test just copied
    /// there, started once so macOS's check of a new file is paid outside
    /// every timed wait: `--help` prints and exits, starting nothing.
    fn admit_sessions_program(program: &Path) {
        admit(program, &["--help"]);
    }

    /// A real daemon from `program` serving `socket`, with `env` added to its
    /// own, once it answers. Ended when `reap` is dropped.
    fn serve_real(
        program: &Path,
        socket: &Path,
        env: &[(&str, &str)],
        reap: &mut Reap,
    ) -> hylla_sessions::Identity {
        admit_sessions_program(program);
        let mut serve = Command::new(program);
        serve
            .args(["serve", "--socket"])
            .arg(socket)
            .args([
                "--client-write-timeout-ms",
                "2000",
                "--open-timeout-ms",
                "2000",
                "--input-timeout-ms",
                "2000",
            ])
            .envs(env.iter().copied())
            .stdin(Stdio::null());
        let daemon = serve.spawn().expect("start the daemon");
        reap.push(daemon.id());
        record_exit(daemon);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(identity) = hylla_sessions::identify(socket, Duration::from_secs(2)) {
                return identity;
            }
            assert!(Instant::now() < deadline, "the daemon never served");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// A shell opened as an app speaking `protocol` opens one.
    fn open_shell(socket: &Path, protocol: u32, name: &str) -> hylla_sessions::Attached {
        let mut opener = std::os::unix::net::UnixStream::connect(socket).expect("connect");
        let hello = hylla_sessions::proto::Hello { protocol };
        proto::write_json(&mut opener, Tag::Hello, &hello).expect("hello");
        let open = Open {
            session: name.into(),
            argv: vec!["/bin/sh".into()],
            cwd: None,
            env: vec![("PS1".into(), "$ ".into())],
            cols: 80,
            rows: 24,
            ring_bytes: 64 * 1024,
            space: None,
            name: None,
            name_max_chars: None,
            requested_space: None,
        };
        proto::write_json(&mut opener, Tag::Open, &open).expect("open");
        let (tag, body) = proto::read_frame(&mut opener)
            .expect("a frame")
            .expect("an answer");
        assert_eq!(tag, Tag::Attached, "{}", String::from_utf8_lossy(&body));
        proto::parse(tag, &body).expect("attached")
    }

    /// How each daemon a test started ended, by pid, once it is reaped.
    static EXITS: (
        Mutex<Vec<(u32, std::process::ExitStatus)>>,
        std::sync::Condvar,
    ) = (Mutex::new(Vec::new()), std::sync::Condvar::new());

    /// Reaps `child` from a thread and records how it ended. A killed child
    /// still answers `kill(pid, 0)` until it is reaped, so "it ended" is read
    /// from its exit, never from whether its pid still answers.
    fn record_exit(mut child: std::process::Child) {
        let pid = child.id();
        thread::Builder::new()
            .name(format!("test-daemon-reap-{pid}"))
            .spawn(move || {
                if let Ok(status) = child.wait() {
                    EXITS.0.lock().unwrap().push((pid, status));
                    EXITS.1.notify_all();
                }
            })
            .expect("a reaper thread");
    }

    /// The signal that ended daemon `pid`, once it has ended, within `within`.
    fn killed_by(pid: u32, within: Duration) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        let deadline = Instant::now() + within;
        let mut exits = EXITS.0.lock().unwrap();
        loop {
            if let Some((_, status)) = exits.iter().find(|(p, _)| *p == pid) {
                return status.signal();
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            exits = EXITS.1.wait_timeout(exits, left).unwrap().0;
        }
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: signal 0 only asks whether the pid exists.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    /// Whether `pid` is gone within `within`: a hung-up shell takes a moment.
    fn ends_within(pid: u32, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while alive(pid) {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// Ends the daemons a test started, whoever started them, once it leaves,
    /// a panic included: each pid it was told of, and every process running
    /// a file from the test's folder. A service a move started runs from that
    /// folder, so it is ended though the test never learned its pid; left
    /// running, it would outlive the folder and serve nothing, ever.
    struct Reap {
        pids: Vec<u32>,
        roots: Vec<PathBuf>,
    }

    impl Reap {
        /// For a test whose daemons run their program from `dir`.
        fn of(dir: &Path) -> Self {
            Self {
                pids: Vec::new(),
                roots: spellings(dir),
            }
        }

        fn push(&mut self, pid: u32) {
            self.pids.push(pid);
        }
    }

    impl Drop for Reap {
        fn drop(&mut self) {
            let kill = |pid: u32| {
                // SAFETY: kill(2) on a process this test's own program started.
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
            };
            self.pids.iter().copied().for_each(kill);
            // Until none is left: a move under way when the test left may
            // start its new service after the first look.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let left = running_from(&self.roots);
                if left.is_empty() {
                    return;
                }
                let unnoted: Vec<u32> = left
                    .iter()
                    .copied()
                    .filter(|pid| !self.pids.contains(pid))
                    .collect();
                if !unnoted.is_empty() {
                    eprintln!(
                        "ending daemons the test never noted, from {:?}: {unnoted:?}",
                        self.roots
                    );
                }
                left.into_iter().for_each(kill);
                if Instant::now() >= deadline {
                    eprintln!(
                        "processes still run from {:?} 5 s after the test",
                        self.roots
                    );
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    /// A newer app meeting a daemon an older build started, which speaks an
    /// older protocol, still moves every terminal to this version: Identify
    /// and Handover never change shape, so the mismatch is a reason to move,
    /// never an end. Run against a REAL daemon of the older protocol, this
    /// crate built speaking the protocol before this one, holding a real
    /// shell; then the install's program is replaced by this version's, as
    /// an update does.
    #[test]
    fn a_daemon_of_an_older_protocol_is_moved_to_this_version_and_keeps_its_shell() {
        let older = sessions_program(Some(hylla_sessions::PROTOCOL - 1));
        let current = sessions_program(None);
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        std::fs::copy(&older, &program).expect("the older install's program");
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let link = test_support::starting(
            dir.path(),
            bounds,
            dir.path().join("Hylla"),
            program.clone(),
        );
        let mut reap = Reap::of(dir.path());
        let before = serve_real(&program, link.socket(), &[], &mut reap);
        assert_eq!(before.protocol, hylla_sessions::PROTOCOL - 1, "{before:?}");
        // A shell in it, opened as the older build's app opened one: its own
        // protocol in the greeting.
        let shell = open_shell(link.socket(), before.protocol, "desktop-5");

        // The update: a new file where the older program was.
        std::fs::remove_file(&program).expect("remove the older program");
        std::fs::copy(&current, &program).expect("this version's program");
        admit_sessions_program(&program);

        let listed = link.list().expect("the terminals, once moved");
        let after =
            hylla_sessions::identify(link.socket(), link.timeout()).expect("the new daemon");
        reap.push(after.pid);
        assert_eq!(link.take_notice(), None, "the move was said to fail");
        assert_eq!(
            (after.protocol, after.pid != before.pid),
            (hylla_sessions::PROTOCOL, true),
            "{after:?}"
        );
        assert_eq!(
            listed
                .iter()
                .map(|l| (l.session.as_str(), l.pid, l.exited.is_none()))
                .collect::<Vec<_>>(),
            [("desktop-5", shell.pid, true)]
        );
        assert!(alive(shell.pid), "the shell died in the move");
        reap.push(shell.pid);
    }

    /// A service from before the closed record cannot say which terminals a
    /// person closed. Its live shells still come back, none is said to be
    /// closed, so no saved tab goes, and the person is told closed terminals
    /// could not be checked. Run against a REAL daemon that cannot read the
    /// request, the same install's program, so nothing moves it.
    #[test]
    fn a_service_that_cannot_list_closed_terminals_still_gives_back_its_shells() {
        let current = sessions_program(None);
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        std::fs::copy(&current, &program).expect("the install's program");
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let link = test_support::starting(
            dir.path(),
            bounds,
            dir.path().join("Hylla"),
            program.clone(),
        );
        let mut reap = Reap::of(dir.path());
        let fault = [(
            hylla_config::sessions_env::SESSIONS_TEST_FAULT_VAR,
            hylla_sessions::daemon::NO_LIST_CLOSED_FAULT,
        )];
        let old = serve_real(&program, link.socket(), &fault, &mut reap);
        let shell = open_shell(link.socket(), old.protocol, "desktop-5");
        reap.push(shell.pid);
        assert!(
            matches!(
                hylla_sessions::list_closed(link.socket(), link.timeout()),
                Err(ClientError::Refused(_))
            ),
            "the daemon read the closed record it was built not to"
        );

        let closed = link.closed();
        let listed = link.list().expect("the live shells");
        let now = hylla_sessions::identify(link.socket(), link.timeout()).expect("the service");
        let told = link.take_service_notice();
        assert_eq!(
            told.as_ref().map(|n| n.title),
            Some("Your terminals run on an older terminal service. They keep working.")
        );
        let notice = told.map(|n| n.words).unwrap_or_default();
        assert_eq!(
            (
                closed,
                now.pid == old.pid,
                listed
                    .iter()
                    .map(|l| (l.session.as_str(), l.pid, l.exited.is_none()))
                    .collect::<Vec<_>>(),
            ),
            (Ok(Vec::new()), true, vec![("desktop-5", shell.pid, true)]),
        );
        assert!(
            notice.contains("could not check which terminals were closed"),
            "{notice:?}"
        );
    }

    /// An installed older build, a real daemon of this tree started from the
    /// install's program with `faults`, holding the shell `desktop-5`; then
    /// the update puts this version's program in its place.
    struct Updated {
        link: Link,
        _dir: tempfile::TempDir,
        old: hylla_sessions::Identity,
        shell: hylla_sessions::Attached,
        reap: Reap,
    }

    fn updated(faults: Option<&str>) -> Updated {
        let current = sessions_program(None);
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        std::fs::copy(&current, &program).expect("the older install's program");
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let link = test_support::starting(
            dir.path(),
            bounds,
            dir.path().join("Hylla"),
            program.clone(),
        );
        let mut reap = Reap::of(dir.path());
        let env: Vec<(&str, &str)> = faults
            .map(|f| (hylla_config::sessions_env::SESSIONS_TEST_FAULT_VAR, f))
            .into_iter()
            .collect();
        let old = serve_real(&program, link.socket(), &env, &mut reap);
        let shell = open_shell(link.socket(), old.protocol, "desktop-5");
        reap.push(shell.pid);
        std::fs::remove_file(&program).expect("remove the older program");
        std::fs::copy(&current, &program).expect("this version's program");
        admit_sessions_program(&program);
        Updated {
            link,
            _dir: dir,
            old,
            shell,
            reap,
        }
    }

    /// The old service dying partway through the move is never said to keep
    /// the terminals: what is said is read from what runs afterwards. Before
    /// it passed its terminals on, its shell ended with it, and is named;
    /// after, the new service serves the shell, and nothing is said.
    #[test]
    fn an_old_service_that_dies_mid_move_says_which_terminals_ended() {
        let mut u = updated(Some("old-dies-before-fds"));
        u.link.list().expect("a new service, holding nothing");
        if let Ok(now) = hylla_sessions::identify(u.link.socket(), u.link.timeout()) {
            u.reap.push(now.pid);
        }
        assert_eq!(
            killed_by(u.old.pid, Duration::from_secs(5)),
            Some(libc::SIGKILL),
            "the fault did not end the old service"
        );
        assert!(
            ends_within(u.shell.pid, Duration::from_secs(5)),
            "the shell outlived its service"
        );
        assert_eq!(
            u.link.take_service_notice(),
            Some(super::super::ServiceNotice {
                title: "Some terminals may have ended in the update. Check your tabs.",
                words: "The older terminal service stopped while moving to this version, and \
                        these terminals ended with it: desktop-5."
                    .to_owned(),
            })
        );

        let mut u = updated(Some("old-dies-after-fds"));
        let listed = u.link.list().expect("the new service");
        let now = hylla_sessions::identify(u.link.socket(), u.link.timeout()).expect("serving");
        u.reap.push(now.pid);
        assert_ne!(now.pid, u.old.pid);
        assert_eq!(
            killed_by(u.old.pid, Duration::from_secs(5)),
            Some(libc::SIGKILL),
            "the fault did not end the old service"
        );
        assert_eq!(
            listed
                .iter()
                .map(|l| (l.session.as_str(), l.pid, l.exited.is_none()))
                .collect::<Vec<_>>(),
            [("desktop-5", u.shell.pid, true)]
        );
        assert!(alive(u.shell.pid), "the shell died in the move");
        assert_eq!(
            u.link.take_notice(),
            None,
            "nothing ended, so nothing is said"
        );
    }

    /// `dir` as it was given and resolved, while it exists: `ps` names a
    /// process by the path it was started from, which may be either.
    fn spellings(dir: &Path) -> Vec<PathBuf> {
        let mut roots = vec![dir.to_path_buf()];
        roots.extend(std::fs::canonicalize(dir).ok().filter(|real| real != dir));
        roots
    }

    /// Every process running a file inside one of `roots`: a daemon of a
    /// test's own runs its program from the test's folder, and the shells it
    /// holds run `/bin/sh`.
    fn running_from(roots: &[PathBuf]) -> Vec<u32> {
        let out = Command::new("ps")
            .args(["-axww", "-o", "pid=,comm="])
            .output()
            .expect("run ps");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let (pid, comm) = line.trim_start().split_once(' ')?;
                let exe = Path::new(comm.trim());
                let inside = roots
                    .iter()
                    .any(|root| root.is_absolute() && exe.starts_with(root) && exe != root);
                inside.then(|| pid.parse().ok()).flatten()
            })
            .filter(|pid| *pid > 1)
            .collect()
    }

    /// A test that panics partway through a move leaves no daemon behind:
    /// the new service the move started is ended with the test, though the
    /// test never learned its pid. Its folder is gone after the test, so a
    /// daemon left running would serve nothing, ever, and hold its shells.
    #[test]
    fn a_test_that_panics_mid_move_leaves_no_daemon_running() {
        let dir = Mutex::new(Vec::new());
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let u = updated(None);
            *dir.lock().unwrap() = spellings(u._dir.path());
            u.link.list().expect("the move to this version");
            let moved = hylla_sessions::identify(u.link.socket(), u.link.timeout())
                .expect("the new service serves");
            assert_ne!(moved.pid, u.old.pid, "nothing moved");
            panic!("the test fails here, before it could note the new service");
        }));
        let dir = dir.into_inner().unwrap();
        assert!(panicked.is_err(), "the test did not panic");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut left = running_from(&dir);
        while !left.is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
            left = running_from(&dir);
        }
        // Ended here either way, so a red run leaves nothing behind either.
        for pid in &left {
            // SAFETY: kill(2) on a daemon this test's own program started.
            unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
        }
        assert_eq!(
            left,
            Vec::<u32>::new(),
            "daemons outlived the test in {dir:?}"
        );
    }

    /// The old service killed at any moment from 0 to 40 ms into the move,
    /// while the new one is held back so the move cannot finish first: the
    /// person is told the terminals ended, never that they keep running. At
    /// 0 ms it is gone before the move can ask what it is, the path right
    /// after the first listing saw it answer.
    #[test]
    fn an_old_service_killed_early_in_the_move_is_said_to_have_ended_its_terminals() {
        for after_ms in [0u64, 2, 5, 10, 20, 40] {
            let u = updated(Some("slow-watch"));
            assert!(
                matches!(u.link.answering(), Ok(Answering::Ours)),
                "{after_ms} ms: the old service does not answer"
            );
            let old = u.old.pid;
            let killer = thread::spawn(move || {
                thread::sleep(Duration::from_millis(after_ms));
                // SAFETY: kill(2) on the daemon this test started.
                unsafe { libc::kill(old as libc::pid_t, libc::SIGKILL) };
            });
            let killer = if after_ms == 0 {
                killer.join().expect("the kill");
                assert!(
                    ends_within(old, Duration::from_secs(5)),
                    "the old service lived"
                );
                None
            } else {
                Some(killer)
            };
            u.link.move_to_this_version();
            if let Some(killer) = killer {
                killer.join().expect("the kill");
            }
            let notice = u.link.take_notice();
            assert!(
                ends_within(u.shell.pid, Duration::from_secs(5)),
                "{after_ms} ms: the shell outlived its service"
            );
            let notice = notice.unwrap_or_else(|| panic!("{after_ms} ms: nothing was said"));
            assert!(
                notice.starts_with(
                    "The older terminal service stopped while moving to this version, and"
                ) && notice.contains("ended with it")
                    && !notice.contains("keep running"),
                "{after_ms} ms: {notice}"
            );
        }
    }

    /// A move from an older protocol that did not report success, with a
    /// new service answering, still says terminals may have ended: the old
    /// one could not say what it held, so silence would hide any it lost.
    #[test]
    fn a_failed_move_from_an_older_protocol_says_unlisted_terminals_ended() {
        let kept = vec!["desktop-1".to_owned()];
        let words = after_new_service(None, &kept)
            .expect("a move from an older protocol cannot claim nothing was lost");
        assert!(words.contains("ended with it"), "{words}");
        assert!(words.contains("older terminal service"), "{words}");
        // Known lists still name exactly what ended, and nothing when none did.
        assert_eq!(after_new_service(Some(kept.clone()), &kept), None);
        let named = after_new_service(Some(vec!["desktop-2".into()]), &kept).expect("one ended");
        assert!(named.contains("desktop-2"), "{named}");
    }

    /// An install missing the daemon's own program opens no terminal, and
    /// says which file is missing; it never runs the daemon as the app.
    #[test]
    fn a_missing_daemon_program_is_refused_by_name() {
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        let link = test_support::starting(
            dir.path(),
            bounds,
            std::env::current_exe().expect("this test's executable"),
            program.clone(),
        );
        let err = link.list().expect_err("no program to start");
        assert_eq!(
            err,
            format!(
                "the session daemon's own program {} is missing from this install, so no \
                 terminal can open; reinstall Hylla",
                program.display()
            )
        );
        assert!(
            hylla_sessions::list(link.socket(), Duration::from_millis(200)).is_err(),
            "nothing serves"
        );
    }

    /// The follower of the service's news and the adoption it makes never
    /// start the service: one started then would hold nothing. A start tried
    /// on this link fails naming its missing program, so any call that tries
    /// one says so.
    ///
    /// Red: call `ensure` in `attach`.
    #[test]
    fn the_calls_the_news_follower_makes_never_start_the_service() {
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let program = dir.path().join(hylla_sessions::serve::PROGRAM);
        let link = test_support::starting(
            dir.path(),
            bounds,
            std::env::current_exe().expect("this test's executable"),
            program,
        );
        let attached = link.attach(&session_name(1)).map(|c| c.is_some());
        assert_eq!(attached, Ok(false), "attach");
        let tried: [(&str, Result<(), String>); 3] = [
            ("listed", link.listed().map(drop)),
            ("watch", link.watch().map(drop)),
            ("closed_running", link.closed_running().map(drop)),
        ];
        for (call, got) in tried {
            let err = got.expect_err("nothing serves");
            assert!(
                !err.contains("is missing from this install"),
                "{call}: {err}"
            );
        }
        assert!(
            hylla_sessions::list(link.socket(), Duration::from_millis(200)).is_err(),
            "nothing serves"
        );
    }

    #[test]
    fn a_name_carries_its_id_and_reads_back() {
        for id in [7, 42] {
            assert_eq!(parse_name(&session_name(id)), Some(id));
        }
        // What older builds named a terminal a phone started, with and
        // without the phone's key: still running in the daemon after an
        // update, each comes back by its number.
        let keyed = format!("phone-42-{}", "03".repeat(32));
        assert_eq!(parse_name(&keyed), Some(42));
        assert_eq!(parse_name("phone-5"), Some(5));
        for foreign in ["desktop-", "desktop-x", "phone--1", "s", "desktop-7-extra"] {
            assert_eq!(parse_name(foreign), None, "{foreign}");
        }
    }

    #[test]
    fn a_relative_program_resolves_on_the_commands_own_path() {
        let mut cmd = CommandBuilder::new("sh");
        cmd.arg("-c");
        cmd.arg("true");
        cmd.env("PATH", "/bin:/usr/bin");
        cmd.env("MARK", "m1");
        let dir = tempfile::tempdir().expect("tempdir");
        cmd.cwd(dir.path());
        let open = open_request("desktop-1".into(), &cmd, 90, 30, 1 << 16).expect("request");
        assert!(Path::new(&open.argv[0]).is_absolute(), "{:?}", open.argv);
        assert_eq!(&open.argv[1..], ["-c", "true"]);
        assert_eq!(open.cwd.as_deref(), dir.path().to_str());
        assert!(open.env.contains(&("MARK".into(), "m1".into())));
        assert_eq!((open.cols, open.rows, open.ring_bytes), (90, 30, 1 << 16));
    }

    #[test]
    fn a_missing_directory_starts_the_shell_at_home_as_portable_pty_does() {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.cwd("/no/such/directory/anywhere");
        let open = open_request("desktop-1".into(), &cmd, 80, 24, 1 << 16).expect("request");
        assert_eq!(
            open.cwd.map(PathBuf::from),
            dirs::home_dir(),
            "a missing cwd falls back to home"
        );
    }
}
