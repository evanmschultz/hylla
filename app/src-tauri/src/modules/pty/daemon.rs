//! The desktop's link to the session daemon: one per data directory, started
//! detached as its own program beside this app's executable, so every shell
//! outlives a quit, a crash or an update of the app, the next launch attaches
//! to it again, and no process listing shows it as the app.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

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
    /// this version's terminal service.
    notice: Mutex<Option<String>>,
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
        let dir = tempfile::Builder::new()
            .prefix("hl")
            .tempdir()
            .expect("a socket dir")
            .keep();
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
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let dir = tempfile::Builder::new()
            .prefix("hl")
            .tempdir()
            .expect("a socket dir");
        let link = Link::new(dir.path(), Ok(Some(bounds))).expect("a test link");
        serve(&link.socket, bounds);
        (Box::leak(Box::new(link)), dir)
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

/// The name the daemon holds a terminal under. A phone's carries its key, so
/// two phones' terminals never share a name.
pub(crate) fn session_name(owner: super::Owner, id: u32) -> String {
    match owner {
        super::Owner::Desktop => hylla_sessions::terminals::session_name(id),
        super::Owner::Remote(phone) => hylla_sessions::terminals::phone_session_name(id, &phone.0),
    }
}

/// The terminal number in a name [`session_name`] gives; `None` for a name
/// this app never gives. Who opened it is not read back: whatever a launch
/// finds in the daemon is a desktop terminal, usable from the desktop and
/// any paired phone (DL-653 item 1).
pub(crate) fn parse_name(name: &str) -> Option<u32> {
    hylla_sessions::terminals::parse(name).map(|(_, id)| id)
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
        })
    }

    /// What the person should hear about the terminal service, once.
    pub(crate) fn take_notice(&self) -> Option<String> {
        self.notice
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Moves every terminal to this app's own terminal service when the one
    /// running was started from an older build of this same program: the
    /// shells keep running, and the new service speaks this app's version.
    /// Once per launch, before any terminal is listed or opened.
    fn move_to_this_version(&self) {
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if *checked {
            return;
        }
        *checked = true;
        let identity = match hylla_sessions::identify(&self.socket, self.timeout()) {
            Ok(identity) => identity,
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
                let words = handover_failed_words(&e);
                log::warn!("terminal sessions: {words}");
                *self.notice.lock().unwrap_or_else(PoisonError::into_inner) = Some(words);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn socket(&self) -> &Path {
        &self.socket
    }

    pub(crate) fn timeout(&self) -> Duration {
        Duration::from_millis(self.bounds.connect_timeout_ms.get())
    }

    /// Every session the daemon holds, starting it first if none is running.
    pub(crate) fn list(&self) -> Result<Vec<Listed>, String> {
        self.ensure()?;
        hylla_sessions::list(&self.socket, self.timeout()).map_err(|e| self.say(e))
    }

    pub(crate) fn open(&self, open: &Open) -> Result<Client, String> {
        self.ensure()?;
        Client::open(&self.socket, open, self.timeout()).map_err(|e| self.say(e))
    }

    /// `None` when the daemon holds no such session.
    pub(crate) fn attach(&self, name: &str) -> Result<Option<Client>, String> {
        self.ensure()?;
        match Client::attach(&self.socket, name, self.timeout()) {
            Ok(client) => Ok(Some(client)),
            Err(ClientError::NoSession(_)) => Ok(None),
            Err(e) => Err(self.say(e)),
        }
    }

    /// Whether a daemon answers and still runs `name`'s shell. Asks the one
    /// already running and never starts one: a daemon started now would hold
    /// nothing.
    pub(crate) fn running(&self, name: &str) -> bool {
        hylla_sessions::list(&self.socket, self.timeout()).is_ok_and(|listed| {
            listed
                .iter()
                .any(|l| l.session == name && l.exited.is_none())
        })
    }

    /// Ends `name` in the daemon without attaching to it: its shell is hung
    /// up, and whatever is still running in its session after the declared
    /// `close_grace_ms` is killed (DL-429). A daemon that is not running, or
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
            Answering::Ours => {
                self.move_to_this_version();
                return Ok(true);
            }
            Answering::Other(_) => self.move_to_this_version(),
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
    fn start(&self) -> Result<Child, String> {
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
        let child = Command::new(&self.program)
            .arg("serve")
            .arg("--socket")
            .arg(&self.socket)
            .args([
                "--client-write-timeout-ms",
                &b.client_write_timeout_ms.to_string(),
            ])
            .args(["--open-timeout-ms", &b.open_timeout_ms.to_string()])
            .args(["--input-timeout-ms", &b.input_timeout_ms.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .map_err(|e| {
                format!(
                    "the session daemon did not start from {}: {e}",
                    self.program.display()
                )
            })?;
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
fn reap_later(mut child: Child) {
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
    })
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use super::*;
    use crate::modules::pty::{Owner, PhoneKey};
    use hylla_sessions::proto::{self, Tag};

    fn ms(n: u64) -> NonZeroU64 {
        NonZeroU64::new(n).expect("nonzero")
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
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexec sleep 2\n",
        )
        .expect("write the stand-in daemon");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let bounds = TerminalSessionBounds {
            connect_timeout_ms: ms(1000),
            start_timeout_ms: ms(300),
            client_write_timeout_ms: ms(4111),
            open_timeout_ms: ms(4222),
            input_timeout_ms: ms(4333),
            handover_timeout_ms: ms(4444),
            name_max_chars: ms(120),
            close_grace_ms: ms(1000),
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

    /// A stand-in daemon on `link`'s socket: each connection gets `answer`'s
    /// frames for the first frame it sent, until `n` connections are served
    /// or ten seconds pass, so a test expecting more than came never hangs.
    /// Returns what each connection sent first.
    ///
    /// Kept because what it plays is a daemon no build of this tree is: one
    /// of a NEWER protocol, or an older build whose move failed. A daemon of
    /// the older protocol is real (`sessions_program`), and the real daemon of
    /// this build answers in `hylla-sessions`' own suites.
    fn stand_in(
        link: &Link,
        n: usize,
        answer: impl Fn(Tag, &[u8]) -> Vec<(Tag, Vec<u8>)> + Send + 'static,
    ) -> thread::JoinHandle<Vec<(Tag, Vec<u8>)>> {
        let listener = UnixListener::bind(&link.socket).expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        thread::spawn(move || {
            let mut firsts = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while firsts.len() < n && Instant::now() < deadline {
                let mut stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("accept: {e}"),
                };
                stream.set_nonblocking(false).expect("blocking");
                let (tag, body) = proto::read_frame(&mut stream)
                    .expect("a frame")
                    .expect("not a bare close");
                for (reply, payload) in answer(tag, &body) {
                    proto::write_frame(&mut stream, reply, &payload).expect("reply");
                }
                firsts.push((tag, body));
            }
            firsts
        })
    }

    fn json<T: serde::Serialize>(value: &T) -> Vec<u8> {
        serde_json::to_vec(value).expect("json")
    }

    /// The person at the terminal reads these words, so they are the whole
    /// of what is checked: the version each side speaks, that the move was
    /// tried, and that running terminals are safe. Here the service is
    /// another program entirely, which this app never moves. The service's
    /// pid is never offered, as ending it ends every shell.
    #[test]
    fn a_daemon_of_another_version_is_named_in_plain_words_and_never_offers_its_pid() {
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
        let link = test_support::starting(
            dir.path(),
            bounds,
            PathBuf::from("/nonexistent"),
            PathBuf::from("/nonexistent"),
        );
        let elsewhere = dir.path().join("another-program");
        std::fs::write(&elsewhere, "x").expect("write");
        let theirs = identity_of(&elsewhere, true);
        let daemon = stand_in(&link, 3, move |tag, _| match tag {
            Tag::Hello => {
                let theirs = hylla_sessions::proto::Mismatch {
                    protocol: hylla_sessions::PROTOCOL + 1,
                    pid: 4242,
                };
                vec![(Tag::Mismatch, json(&theirs))]
            }
            Tag::Identify => vec![(Tag::Identity, json(&theirs))],
            other => panic!("the stand-in got {other:?}"),
        });
        let err = link.list().expect_err("another version");
        let tags: Vec<Tag> = daemon
            .join()
            .expect("the stand-in")
            .iter()
            .map(|(t, _)| *t)
            .collect();
        let ours = hylla_sessions::PROTOCOL;
        assert_eq!(
            err,
            format!(
                "Hylla's terminal service is from another version of Hylla (it speaks version \
                 {}, this app speaks {ours}) and could not move to this version, so new \
                 terminals cannot open. Terminals already running in it keep running.",
                ours + 1
            )
        );
        assert_eq!(
            tags,
            [Tag::Hello, Tag::Identify, Tag::Hello],
            "asked, never moved"
        );
        assert!(!err.contains("4242"), "the service's pid is offered: {err}");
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
    /// the person is told once, in plain words, and the old daemon is kept.
    #[test]
    fn a_launch_after_an_update_asks_to_move_with_the_declared_bounds_and_says_why_it_could_not() {
        let dir = tempfile::Builder::new().prefix("hl").tempdir().unwrap();
        let exe = dir.path().join(hylla_sessions::serve::PROGRAM);
        std::fs::write(&exe, "old build").expect("write");
        let old = identity_of(&exe, true);
        std::fs::remove_file(&exe).expect("remove");
        std::fs::write(&exe, "new build").expect("write");
        let bounds = TerminalSessionBounds {
            handover_timeout_ms: ms(7123),
            client_write_timeout_ms: ms(4111),
            open_timeout_ms: ms(4222),
            input_timeout_ms: ms(4333),
            ..hylla_settings::shipped_terminal_sessions().expect("the shipped bounds")
        };
        let link =
            test_support::starting(dir.path(), bounds, dir.path().join("Hylla"), exe.clone());
        let daemon = stand_in(&link, 6, move |tag, _| match tag {
            Tag::Hello => vec![(Tag::Listing, json(&Vec::<Listed>::new()))],
            Tag::Identify => vec![(Tag::Identity, json(&old))],
            Tag::Handover => {
                let result = hylla_sessions::HandoverResult {
                    new_pid: None,
                    failed: Some("the new service exited (exit status: 3).".into()),
                };
                vec![(Tag::HandoverResult, json(&result))]
            }
            other => panic!("the stand-in got {other:?}"),
        });
        link.list().expect("the old daemon still serves");
        link.list().expect("and is asked only once");
        let firsts = daemon.join().expect("the stand-in");
        let tags: Vec<Tag> = firsts.iter().map(|(t, _)| *t).collect();
        assert_eq!(
            tags,
            [
                Tag::Hello,
                Tag::Identify,
                Tag::Handover,
                Tag::Hello,
                Tag::Hello,
                Tag::Hello
            ],
            "check, identify, move, then the listing; the second call only checks and lists"
        );
        let asked: hylla_sessions::Handover =
            serde_json::from_slice(&firsts[2].1).expect("the request");
        assert_eq!(
            asked,
            hylla_sessions::Handover {
                exe: exe.display().to_string(),
                timeout_ms: 7123,
                client_write_timeout_ms: Some(4111),
                open_timeout_ms: Some(4222),
                input_timeout_ms: Some(4333),
            }
        );
        assert_eq!(
            link.take_notice().as_deref(),
            Some(
                "Your terminals keep running on the older terminal service until they close. It \
                 could not move to this version: the new service exited (exit status: 3)."
            )
        );
        assert_eq!(link.take_notice(), None, "said once");
    }

    /// `hylla-sessions` built from this tree into a folder of its own under
    /// this test's target directory, speaking the older protocol when `older`.
    /// Built with the locked dependencies and no network, as the gate builds.
    fn sessions_program(older: bool) -> PathBuf {
        let exe = std::env::current_exe().expect("this test's executable");
        // <target>/<profile>/deps/<this test>
        let target = exe
            .ancestors()
            .nth(3)
            .expect("the test runs from a cargo target directory");
        let into = target
            .join("protocol-test")
            .join(if older { "older" } else { "current" });
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut build = Command::new(env!("CARGO"));
        build
            .current_dir(&root)
            .args(["build", "--frozen", "-p", "hylla-sessions", "--bin"])
            .arg(hylla_sessions::serve::PROGRAM)
            .arg("--target-dir")
            .arg(&into);
        if older {
            build.args(["--features", "older-protocol"]);
        }
        let out = build.output().expect("run cargo");
        assert!(
            out.status.success(),
            "building {} (older: {older}) failed:\n{}",
            hylla_sessions::serve::PROGRAM,
            String::from_utf8_lossy(&out.stderr)
        );
        into.join("debug").join(hylla_sessions::serve::PROGRAM)
    }

    /// Ends the daemons a test started, whoever started them, once it leaves.
    struct Reap(Vec<u32>);

    impl Drop for Reap {
        fn drop(&mut self) {
            for pid in &self.0 {
                // SAFETY: kill(2) on a daemon this test's own program started.
                unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
            }
        }
    }

    /// A newer app meeting a daemon an older build started, which speaks an
    /// older protocol, still moves every terminal to this version: Identify
    /// and Handover never change shape, so the mismatch is a reason to move,
    /// never an end. Run against a REAL daemon of the older protocol, this
    /// crate built with `older-protocol`, holding a real shell; then the
    /// install's program is replaced by this version's, as an update does.
    #[test]
    fn a_daemon_of_an_older_protocol_is_moved_to_this_version_and_keeps_its_shell() {
        let older = sessions_program(true);
        let current = sessions_program(false);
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
        let mut reap = Reap(Vec::new());
        let old = Command::new(&program)
            .args(["serve", "--socket"])
            .arg(link.socket())
            .args([
                "--client-write-timeout-ms",
                "2000",
                "--open-timeout-ms",
                "2000",
                "--input-timeout-ms",
                "2000",
            ])
            .stdin(Stdio::null())
            .spawn()
            .expect("start the older daemon");
        reap.0.push(old.id());
        reap_later(old);
        let deadline = Instant::now() + Duration::from_secs(10);
        let before = loop {
            if let Ok(identity) = hylla_sessions::identify(link.socket(), link.timeout()) {
                break identity;
            }
            assert!(Instant::now() < deadline, "the older daemon never served");
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(before.protocol, hylla_sessions::PROTOCOL - 1, "{before:?}");

        // A shell in it, opened as the older build's app opened one: its own
        // protocol in the greeting.
        let mut opener = std::os::unix::net::UnixStream::connect(link.socket()).expect("connect");
        let older_hello = hylla_sessions::proto::Hello {
            protocol: before.protocol,
        };
        proto::write_json(&mut opener, Tag::Hello, &older_hello).expect("hello");
        let open = Open {
            session: "desktop-5".into(),
            argv: vec!["/bin/sh".into()],
            cwd: None,
            env: vec![("PS1".into(), "$ ".into())],
            cols: 80,
            rows: 24,
            ring_bytes: 64 * 1024,
        };
        proto::write_json(&mut opener, Tag::Open, &open).expect("open");
        let (tag, body) = proto::read_frame(&mut opener)
            .expect("a frame")
            .expect("an answer");
        assert_eq!(tag, Tag::Attached, "{}", String::from_utf8_lossy(&body));
        let shell: hylla_sessions::Attached = proto::parse(tag, &body).expect("attached");
        drop(opener);

        // The update: a new file where the older program was.
        std::fs::remove_file(&program).expect("remove the older program");
        std::fs::copy(&current, &program).expect("this version's program");

        let listed = link.list().expect("the terminals, once moved");
        let after =
            hylla_sessions::identify(link.socket(), link.timeout()).expect("the new daemon");
        reap.0.push(after.pid);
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
        // SAFETY: signal 0 only asks whether the pid exists.
        assert!(
            unsafe { libc::kill(shell.pid as libc::pid_t, 0) } == 0,
            "the shell died in the move"
        );
        reap.0.push(shell.pid);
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

    #[test]
    fn a_name_carries_its_id_and_reads_back() {
        for (owner, id) in [(Owner::Desktop, 7), (Owner::Remote(PhoneKey([3; 32])), 42)] {
            assert_eq!(parse_name(&session_name(owner, id)), Some(id));
        }
        // An older build's name for a phone's terminal says no phone.
        assert_eq!(parse_name("phone-5"), Some(5));
        assert_ne!(
            session_name(Owner::Remote(PhoneKey([3; 32])), 42),
            session_name(Owner::Remote(PhoneKey([4; 32])), 42),
            "two phones' terminals share a name"
        );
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
