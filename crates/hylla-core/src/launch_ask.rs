//! The core's answer to a launch ask: it opens a tab in this daemon and launches an agent of a
//! stored type in it, through [`crate::launch_in_tab()`].
//!
//! The daemon serves only its own user, and any program of that user can already open a tab and
//! type into it. So the answer checks no name and takes no name as a permission. The board server
//! decides who may ask.
//!
//! The handler's own checks run before anything is made, except the board sessions folder the
//! admission read makes. One of them starts a process: the read of the login shell's search path
//! runs the account's login shell, and it comes before the settings are read. Then a terminal id is recorded, and the launch's own refusals come after
//! that, so each of them uses up one id. The answer's words come from fixed text or from errors
//! that hold no prompt. No log line and no panic holds a word of the ask.
//!
//! The tab's shell is the account's login shell, started with `-l` on a terminal of its own, so
//! it is also interactive and reads the user's own startup files, `.zprofile` and `.zshrc` too,
//! as a terminal app's shell does. The agent the typed line starts inherits every variable they
//! export, its `PATH` included. The `PATH` read before the tab opens only checks the start line.
//! The tab's shell starts from the launch's own variables alone, so a variable the daemon has
//! only from `launchctl setenv` reaches the agent only when a startup file exports it.
//!
//! This is the one launch that opens a tab: a launch ask to the daemon, as the board's launch
//! tool sends it. A workflow step's headless agent start opens no tab and does not come here.

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use hylla_config::login_shell::{CAPTURE_TIMEOUT, login_search_path};
use hylla_config::{
    Account, AccountError, DATA_DIR_VAR, DataDirs, ResolvedPath, TERMINAL_IDENTITY_VAR,
    installed_hylla,
};
use hylla_runtime::{GateProgram, board_admission, start_scope};
use hylla_sessions::ids::{self, IdFile};
use hylla_sessions::serve::LaunchHandler;
use hylla_sessions::terminals;
use hylla_sessions::{AGENT_LAUNCH_BOUND, AgentLaunchAnswer, AgentLaunchAsk, NOT_HOSTED_CODE};
use hylla_sessions::{Open, TerminalStartAnswer, TerminalStartAsk};
use hylla_settings::{
    LaunchCall, OpenLockBudget, ProfileName, SettingsDb, StartRowsError, TerminalSessionBounds,
};

use crate::entry::{Runner, Runtimes};
use crate::launch_in_tab::{Launch, LaunchRequest, Refusal, StartRefused, Terminal, launch_in_tab};
use crate::settings_starts::{
    OneStart, PreviewParts, RecordJob, SettingsStarts, TellUnheard, Unheard,
};

/// How long each record call of the launch waits for its job.
const WAIT: Duration = Duration::from_secs(5);

/// How long the open of the tab and the typing of its line may take.
const OPEN_WITHIN: Duration = Duration::from_secs(10);

/// After typing, wait briefly for visibility. A broken watch allows one fresh listing.
const READY_WITHIN: Duration = Duration::from_secs(2);

/// How long the read of the settings database may take.
const SETTINGS_WAIT: Duration = Duration::from_secs(5);

/// The longest the allocation of a terminal id waits for the id file's lock.
const ID_LOCK: Duration = Duration::from_secs(2);

/// How much output the daemon keeps for the next client of the tab. The app keeps as much.
const RING_BYTES: usize = 1 << 20;

/// The new tab's width in columns, until a client attaches and sets its own.
const COLS: u16 = 80;

/// The new tab's height in rows, until a client attaches and sets its own.
const ROWS: u16 = 24;

/// The terminal type the tab's shell is told.
pub(crate) const TERM: &str = "xterm-256color";

/// The space a launch opens its tab in when the ask names none. A launch always opens in a
/// space, because the daemon keeps such a session from every other client until the line is
/// typed; a tab with no space is attachable at once, and a client could take it over first.
const HOLDING_SPACE: &str = "default";

/// The space the tab of a launch that asked for `asked` opens in: never none.
fn tab_space(asked: Option<String>) -> String {
    asked.unwrap_or_else(|| HOLDING_SPACE.to_owned())
}

/// The counter the terminal id starts from. The id file keeps every id handed out, so the next
/// id is above them all whatever this is.
const FIRST_ID: u32 = 1;

/// How many times the open of the settings database is tried while another process holds it.
const OPEN_ATTEMPTS: NonZeroU32 = match NonZeroU32::new(3) {
    Some(attempts) => attempts,
    None => NonZeroU32::MIN,
};

/// The waits of a launch's bounded steps, added up: the settings read, the login shell, the id
/// file's lock, the open and the four record calls. It is not the launch's elapsed time: the
/// wait for the daemon's fork lock before the login shell has no bound, and the work between
/// the waits is not counted.
const LONGEST: Duration = SETTINGS_WAIT
    .saturating_add(CAPTURE_TIMEOUT)
    .saturating_add(ID_LOCK)
    .saturating_add(OPEN_WITHIN)
    .saturating_add(WAIT)
    .saturating_add(WAIT)
    .saturating_add(WAIT)
    .saturating_add(WAIT);

// A client waits up to its bound for the answer, so the bounded waits must add up to less.
const _: () = assert!(LONGEST.as_millis() < AGENT_LAUNCH_BOUND.as_millis());

// Terminal start: two settings waits (10s), id lock (2s), initial list and watch (5s each),
// open and type (10s), readiness (2s), then at most one fallback list (2s): 36s of budgets,
// below the client's 60s wait. Socket timeouts bound idle I/O, not total elapsed time.
const TERMINAL_START_WAITS: Duration = SETTINGS_WAIT
    .saturating_add(SETTINGS_WAIT)
    .saturating_add(ID_LOCK)
    .saturating_add(WAIT)
    .saturating_add(WAIT)
    .saturating_add(OPEN_WITHIN)
    .saturating_add(READY_WITHIN)
    .saturating_add(READY_WITHIN);
const _: () = assert!(TERMINAL_START_WAITS.as_millis() < AGENT_LAUNCH_BOUND.as_millis());

/// The words of the refusal while no core host runs.
const NOT_HOSTED_WORDS: &str =
    "the core is not running in this terminal service; nothing was started";

/// The words of the refusal of a type name no stored type has. They do not repeat the name.
const NO_SUCH_TYPE_WORDS: &str = "no agent type has the name this launch asked for";

/// The words of the refusal of a start profile name that is empty or only blank signs.
const NO_PROFILE_NAME_WORDS: &str = "the start profile this launch asked for has no name; nothing \
                                     was started";

/// The words of a settings database that could not be read.
const SETTINGS_UNREADABLE_WORDS: &str = "settings.db could not be read; nothing was started";

/// Reads the account this process runs as: the account database in the daemon, a made-up account
/// in a test.
#[doc(hidden)]
pub type AccountFn = Arc<dyn Fn() -> Result<Account, AccountError> + Send + Sync>;

/// Reading PATH normally starts a login shell. A launch test supplies the path directly.
type LoginPath =
    Arc<dyn Fn(&str, &[(String, String)], &Mutex<()>) -> Option<std::ffi::OsString> + Send + Sync>;

/// What answers this daemon's launch asks.
#[derive(Clone)]
pub(crate) struct Asks {
    runtimes: Runtimes,
    /// The socket the daemon serves. Its folder is the data root.
    socket: PathBuf,
    sink: fn(&str),
    fork_lock: &'static Mutex<()>,
    account: AccountFn,
    login_path: LoginPath,
    admission: fn(&DataDirs) -> std::io::Result<hylla_runtime::AdmissionRead>,
}

/// What the settings database gave for one launch.
struct Read {
    settings: SettingsDb,
    bounds: TerminalSessionBounds,
    /// The id of the type the ask named.
    type_id: String,
}

impl Asks {
    /// The answers of a daemon that serves `socket`, writes its log to `sink` and forks under
    /// `fork_lock`, with its host's runtime found through `runtimes`.
    pub(crate) fn new(
        runtimes: Runtimes,
        socket: PathBuf,
        sink: fn(&str),
        fork_lock: &'static Mutex<()>,
        account: AccountFn,
    ) -> Self {
        Self {
            runtimes,
            socket,
            sink,
            fork_lock,
            account,
            login_path: Arc::new(login_search_path),
            admission: board_admission,
        }
    }

    /// These answers as the daemon's launch handler.
    pub(crate) fn into_handler(self) -> LaunchHandler {
        Box::new(move |ask: AgentLaunchAsk| self.answer(ask))
    }

    /// Launches what `ask` asks for, or says why not. Call it from a thread of no async runtime:
    /// it waits for jobs it hands to the host's runtime.
    pub(crate) fn answer(&self, ask: AgentLaunchAsk) -> AgentLaunchAnswer {
        match self.launch(ask) {
            Ok(answer) | Err(answer) => answer,
        }
    }

    fn launch(&self, ask: AgentLaunchAsk) -> Result<AgentLaunchAnswer, AgentLaunchAnswer> {
        let AgentLaunchAsk {
            agent_type,
            name,
            prompt,
            folder,
            space,
            profile,
            model,
        } = ask;
        // A board launch may pick a start profile and a model only: the ask carries no other
        // change, and the daemon refuses one before it gets here. It is always a new agent, so
        // it has no kept call to reset.
        let call = LaunchCall {
            profile,
            model,
            ..LaunchCall::default()
        };
        if let Err(why) = call.edits() {
            return Err(refused(
                "call-refused",
                format!(
                    "this launch's change to its start line is refused: {why}; nothing was started"
                ),
            ));
        }
        let run = self
            .runtimes
            .runner()
            .ok_or_else(|| refused(NOT_HOSTED_CODE, NOT_HOSTED_WORDS))?;
        let account =
            (self.account)().map_err(|error| refused("account-unreadable", error.to_string()))?;
        let link = installed_hylla(&account.home)
            .map_err(|error| refused("hylla-not-installed", error.to_string()))?;
        let program = GateProgram::new(link.clone())
            .map_err(|error| refused("hylla-not-installed", error.to_string()))?;
        let dirs = DataDirs::of_terminal_sessions_socket(&self.socket)
            .map_err(|error| refused("data-root-refused", error.to_string()))?;
        let root = dirs.root.path.clone();
        let shell = account.shell.to_string();
        let mut env = shell_env(&account, &dirs);
        let search_path = (self.login_path)(&shell, &env, self.fork_lock)
            .ok_or_else(|| refused("path-unread", "the login shell gave no PATH"))?;
        // Told apart from an unreadable file. The open itself never makes the file either.
        if !matches!(dirs.settings_db.path.as_std_path().try_exists(), Ok(true)) {
            return Err(refused(
                "settings-missing",
                "settings.db is not there; open the app once",
            ));
        }
        let read = read_settings(
            &run,
            dirs.settings_db.clone(),
            agent_type,
            call.profile.clone(),
            folder.clone(),
        )?;
        let admission = (self.admission)(&dirs).map_err(|_| {
            refused(
                "settings-unreadable",
                "the board sessions folder could not be made; nothing was started",
            )
        })?;
        let (id, identity) = terminal_identity(&dirs).map_err(|e| refused("no-terminal-id", e))?;
        env.push((TERMINAL_IDENTITY_VAR.to_owned(), identity));
        let one = OneStart {
            settings: read.settings,
            admission,
            hylla_made_start_folder: false,
            working_folder: None,
            // Until the saved launch claims its host, a restart leaves no boot proof for
            // a typed takeover (card 643e9577-8174-484a-824a-b1caee1e26e0).
            host: None,
            preview: PreviewParts {
                dirs,
                home: Some(account.home.into_std_path_buf()),
                program,
                search_path: Some(search_path),
            },
            run: Box::new(move |job: RecordJob| run(job)),
            wait: WAIT,
            unheard: unheard_to(self.sink),
        };
        let request = LaunchRequest {
            socket: self.socket.clone(),
            session: terminals::session_name(id),
            space: tab_space(space.clone()),
            requested_space: space,
            agent_type: read.type_id,
            name: Some(name),
            start_folder: PathBuf::from(folder),
            prompt_folder: root.into_std_path_buf(),
            hylla: link.into_std_path_buf(),
            prompt,
            extra_words: Vec::new(),
            call,
            within: OPEN_WITHIN,
            terminal: Terminal {
                argv: vec![shell, "-l".to_owned()],
                env,
                cols: COLS,
                rows: ROWS,
                ring_bytes: RING_BYTES,
                name_max_chars: read.bounds.name_max_chars.get(),
            },
        };
        let starts = SettingsStarts::new(one, &request);
        Ok(answer_of(launch_in_tab(request, &starts)))
    }
}

fn terminal_identity(dirs: &DataDirs) -> Result<(u32, String), String> {
    let file = IdFile::at(dirs.root.path.as_std_path());
    let number = ids::allocate(&AtomicU32::new(FIRST_ID), &file)?;
    Ok((number, file.identity(number)?))
}

fn shell_env(account: &Account, dirs: &DataDirs) -> Vec<(String, String)> {
    vec![
        ("HOME".into(), account.home.to_string()),
        ("USER".into(), account.user.clone()),
        ("LOGNAME".into(), account.user.clone()),
        ("SHELL".into(), account.shell.to_string()),
        ("TERM".into(), TERM.into()),
        (DATA_DIR_VAR.into(), dirs.root.path.to_string()),
    ]
}

async fn terminal_bounds(
    settings: &SettingsDb,
) -> Result<TerminalSessionBounds, (&'static str, &'static str)> {
    settings
        .terminal_sessions()
        .await
        .map_err(|_| ("settings-unreadable", SETTINGS_UNREADABLE_WORDS))?
        .ok_or((
            "no-terminal-bounds",
            "settings.db holds no bounds for terminals; nothing was started",
        ))
}

impl hylla_sessions::serve::TerminalStartHost for Asks {
    fn terminal_start(&self, ask: TerminalStartAsk) -> TerminalStartAnswer {
        match self.start_command(ask) {
            Ok(answer) | Err(answer) => answer,
        }
    }
}

fn command_refused(code: &str, words: impl Into<String>) -> TerminalStartAnswer {
    TerminalStartAnswer::Refused {
        code: code.into(),
        words: words.into(),
    }
}

/// Keep the original command for the log, apart from the bytes sent to the terminal.
fn command_line(
    command: hylla_sessions::proto::TerminalStartCommand,
) -> Result<(String, Vec<u8>), TerminalStartAnswer> {
    use hylla_sessions::proto::TerminalStartCommand;

    let (original, line) = match command {
        TerminalStartCommand::Shell(line) => (format!("{line:?}"), line.into_bytes()),
        TerminalStartCommand::Words(words) => {
            if words.first().is_none_or(String::is_empty) {
                return Err(command_refused(
                    "invalid-command",
                    "the program name must not be empty",
                ));
            }
            let mut line = Vec::new();
            for word in &words {
                if !line.is_empty() {
                    line.push(b' ');
                }
                crate::launch_line::quote(&mut line, word.as_bytes());
            }
            (format!("{words:?}"), line)
        }
    };
    if let Some(why) = crate::open_and_type::refusal(&line, OPEN_WITHIN) {
        return Err(command_refused("invalid-command", why.to_string()));
    }
    Ok((original, line))
}

impl Asks {
    fn start_command(
        &self,
        ask: TerminalStartAsk,
    ) -> Result<TerminalStartAnswer, TerminalStartAnswer> {
        use crate::open_and_type::{Outcome, open_and_type};
        let forbidden = ['\0', '\r', '\n'];
        if ask.folder.contains(forbidden) {
            return Err(command_refused(
                "invalid-folder",
                "folder cannot contain NUL, CR or LF",
            ));
        }
        let folder = std::path::Path::new(&ask.folder);
        if !folder.is_absolute() {
            return Err(command_refused(
                "invalid-folder",
                "folder must be an absolute path",
            ));
        }
        if !folder.is_dir() {
            return Err(command_refused(
                "invalid-folder",
                "folder must be an existing directory",
            ));
        }
        let (original, line) = command_line(ask.command)?;
        let run = self
            .runtimes
            .runner_within(SETTINGS_WAIT)
            .ok_or_else(|| command_refused(NOT_HOSTED_CODE, NOT_HOSTED_WORDS))?;
        let dirs = DataDirs::of_terminal_sessions_socket(&self.socket)
            .map_err(|e| command_refused("data-root-refused", e.to_string()))?;
        let path = dirs.settings_db.path.clone();
        let (sent, heard) = mpsc::sync_channel(1);
        run(Box::pin(async move {
            let result =
                match SettingsDb::open_existing_with_lock_budget(&path, open_budget()).await {
                    Ok(settings) => terminal_bounds(&settings).await,
                    Err(_) => Err(("settings-unreadable", SETTINGS_UNREADABLE_WORDS)),
                };
            let _ = sent.try_send(result);
        }));
        let bounds = heard
            .recv_timeout(SETTINGS_WAIT)
            .map_err(|_| command_refused("settings-unreadable", SETTINGS_UNREADABLE_WORDS))?
            .map_err(|(code, words)| command_refused(code, words))?;
        hylla_sessions::daemon::check_name(&ask.name, bounds.name_max_chars.get())
            .map_err(|why| command_refused("invalid-name", why))?;
        if let Some(space) = &ask.space {
            hylla_sessions::daemon::check_space(space)
                .map_err(|why| command_refused("invalid-space", why))?;
        }
        let account =
            (self.account)().map_err(|e| command_refused("account-unreadable", e.to_string()))?;
        let mut other_same_name: Vec<u32> = hylla_sessions::list(&self.socket, WAIT)
            .map_err(|e| command_refused("listing-unavailable", e.to_string()))?
            .into_iter()
            .filter(|tab| tab.name.as_deref() == Some(ask.name.as_str()))
            .filter_map(|tab| terminals::id_of(&tab.session))
            .collect();
        other_same_name.sort_unstable();
        let (terminal, identity) =
            terminal_identity(&dirs).map_err(|e| command_refused("no-terminal-id", e))?;
        let mut env = shell_env(&account, &dirs);
        env.push((TERMINAL_IDENTITY_VAR.into(), identity));
        let mut chars = original.chars();
        let mut shown: String = chars.by_ref().take(512).collect();
        if chars.next().is_some() {
            shown.push_str(" [truncated]");
        }
        (self.sink)(&format!(
            "hylla-core: terminal start: asker={:?} terminal={terminal} name={:?} folder={:?} command={shown}",
            ask.asker.as_deref().unwrap_or("cli"),
            ask.name,
            ask.folder
        ));
        let open = Open {
            session: terminals::session_name(terminal),
            argv: vec![account.shell.to_string(), "-l".into()],
            env,
            cwd: Some(ask.folder),
            cols: COLS,
            rows: ROWS,
            ring_bytes: RING_BYTES,
            space: Some(tab_space(ask.space.clone())),
            requested_space: ask.space,
            name: Some(ask.name),
            name_max_chars: Some(bounds.name_max_chars.get()),
        };
        // Subscribe before creation: the daemon may announce the new tab before typing returns.
        let watch = hylla_sessions::watch(&self.socket, WAIT)
            .map_err(|e| command_refused("watch-unavailable", e.to_string()))?;
        let session = open.session.clone();
        let outcome = open_and_type(&self.socket, open, &line, OPEN_WITHIN);
        Ok(match outcome {
            Outcome::Typed => {
                let deadline = std::time::Instant::now() + READY_WITHIN;
                let visible = match watch.wait_for_session(&session, deadline) {
                    Ok(()) => true,
                    Err(hylla_sessions::ClientError::NoReply { .. }) => false,
                    Err(_) => hylla_sessions::list(&self.socket, READY_WITHIN)
                        .is_ok_and(|tabs| tabs.iter().any(|tab| tab.session == session)),
                };
                if visible {
                    TerminalStartAnswer::Opened {
                        terminal,
                        other_same_name,
                    }
                } else {
                    TerminalStartAnswer::Unknown {
                        terminal,
                        other_same_name,
                        words: "the command was typed, but the daemon did not confirm that the terminal is listed".into(),
                    }
                }
            }
            Outcome::Unknown(_) => TerminalStartAnswer::Unknown {
                terminal,
                other_same_name,
                words: outcome.to_string(),
            },
            Outcome::NotTyped(_)
            | Outcome::NotTried(_)
            | Outcome::NotCreated(_)
            | Outcome::Existing => command_refused("terminal-not-started", outcome.to_string()),
        })
    }
}

/// Opens the settings database at `settings_db` and reads the terminals' bounds, the type
/// named `type_name` and the start profile `profile` when the ask names one, as a launch in
/// `folder` finds it, in one job on the host's runtime, waited for up to [`SETTINGS_WAIT`]. A
/// job that answers late finishes its open and its reads, and nobody hears them. A job that is
/// dropped unrun, as a stopped runtime drops it, is refused as not hosted.
fn read_settings(
    run: &Runner,
    settings_db: ResolvedPath,
    type_name: String,
    profile: Option<String>,
    folder: String,
) -> Result<Read, AgentLaunchAnswer> {
    let (sent, heard) = mpsc::sync_channel(1);
    run(Box::pin(async move {
        let read = read_rows(settings_db, type_name, profile, folder).await;
        // WHY: the caller stopped waiting, so nobody needs the answer.
        let _ = sent.try_send(read);
    }));
    match heard.recv_timeout(SETTINGS_WAIT) {
        Ok(read) => read,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            Err(refused("settings-unreadable", SETTINGS_UNREADABLE_WORDS))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(refused(NOT_HOSTED_CODE, NOT_HOSTED_WORDS))
        }
    }
}

async fn read_rows(
    settings_db: ResolvedPath,
    type_name: String,
    profile: Option<String>,
    folder: String,
) -> Result<Read, AgentLaunchAnswer> {
    let unreadable = |_| refused("settings-unreadable", SETTINGS_UNREADABLE_WORDS);
    // Never the open that makes the file: one moved away after the check above is refused.
    let settings = SettingsDb::open_existing_with_lock_budget(&settings_db.path, open_budget())
        .await
        .map_err(unreadable)?;
    let bounds = terminal_bounds(&settings)
        .await
        .map_err(|(code, words)| refused(code, words))?;
    let row = settings
        .agent_type_get_by_name(&type_name)
        .await
        .map_err(unreadable)?
        .ok_or_else(|| refused("no-such-type", NO_SUCH_TYPE_WORDS))?;
    if let Some(profile) = profile {
        stored_profile(&settings, &folder, &profile).await?;
    }
    Ok(Read {
        settings,
        bounds,
        type_id: row.id,
    })
}

/// Refuses a start profile name that no row a launch in `folder` reads has, naming it,
/// before any terminal id is used: the rows of the project the folder is in and the user's
/// rows. The store's words for a missing profile do not show a name that looks like a key
/// value.
async fn stored_profile(
    settings: &SettingsDb,
    folder: &str,
    profile: &str,
) -> Result<(), AgentLaunchAnswer> {
    let Ok(name) = ProfileName::parse(profile) else {
        return Err(refused("no-such-profile", NO_PROFILE_NAME_WORDS));
    };
    let scope = start_scope(folder);
    match settings.start_profile_get_in(&scope, &name).await {
        Ok(_) => Ok(()),
        Err(
            missing @ (StartRowsError::ProfileNotFound { .. } | StartRowsError::KeyLikeName { .. }),
        ) => Err(refused(
            "no-such-profile",
            format!("{missing}; nothing was started"),
        )),
        Err(_) => Err(refused("settings-unreadable", SETTINGS_UNREADABLE_WORDS)),
    }
}

/// The open's budget against another process that holds the file: well inside
/// [`SETTINGS_WAIT`].
pub(crate) fn open_budget() -> OpenLockBudget {
    OpenLockBudget::new(
        OPEN_ATTEMPTS,
        Duration::from_millis(100),
        Duration::from_millis(500),
    )
    .with_busy_timeout(Duration::from_millis(500))
}

/// Tells `sink` of a record call whose job ended after its launch stopped waiting, by the
/// record's short id alone.
fn unheard_to(sink: fn(&str)) -> TellUnheard {
    Arc::new(move |unheard: &Unheard| sink(&unheard_line(unheard)))
}

/// The log line of `unheard`. It names no agent: a name came with the ask.
fn unheard_line(unheard: &Unheard) -> String {
    match unheard {
        Unheard::Saved {
            short_id, removed, ..
        } => format!(
            "hylla-core: launch: the record {short_id} was saved after its launch stopped \
             waiting; removed: {removed}"
        ),
        Unheard::Removal { short_id, removed } => format!(
            "hylla-core: launch: the removal of the record {short_id} ended after its launch \
             stopped waiting; removed: {removed}"
        ),
    }
}

/// The answer for how the launch ended. Its words are the launch's own, which hold no prompt.
fn answer_of(launch: Launch) -> AgentLaunchAnswer {
    let words = launch.to_string();
    match launch {
        Launch::Typed(receipt) => AgentLaunchAnswer::Typed {
            terminal: terminals::id_of(&receipt.session),
            short_id: receipt.short_id,
            name: receipt.name,
            session: receipt.session,
            words,
        },
        Launch::Unknown(receipt, _) => AgentLaunchAnswer::Unknown {
            short_id: receipt.short_id,
            name: receipt.name,
            session: receipt.session,
            words,
        },
        Launch::Refused(why) => refused(refusal_code(&why), words),
        Launch::NameTaken(words) => refused("name-taken", words),
        Launch::Undone(undone) => AgentLaunchAnswer::Undone {
            code: "launch-undone".to_owned(),
            words,
            short_id: undone.receipt.short_id,
            record_removed: undone.removal.is_ok(),
            prompt_file_removed: undone.prompt_file_removed,
        },
    }
}

fn refused(code: &str, words: impl Into<String>) -> AgentLaunchAnswer {
    AgentLaunchAnswer::Refused {
        code: code.to_owned(),
        words: words.into(),
    }
}

/// The code of the launch's refusal `why`: its kind's name in kebab case. A refusal of the
/// start's check is `start-` and the check's kind, and a word that cannot go on the line is
/// named by its place.
pub(crate) fn refusal_code(why: &Refusal) -> &'static str {
    match why {
        Refusal::ProgramNotAbsolute => "program-not-absolute",
        Refusal::ProgramNotHylla => "program-not-hylla",
        Refusal::ProgramNotPlain => "program-not-plain",
        Refusal::StartFolderNotAbsolute => "start-folder-not-absolute",
        Refusal::StartFolderNotText => "start-folder-not-text",
        Refusal::PromptFolderNotAbsolute => "prompt-folder-not-absolute",
        Refusal::PromptFolderNotMade(_) => "prompt-folder-not-made",
        Refusal::PromptFolderIsLink => "prompt-folder-is-link",
        Refusal::PromptFolderNotFolder => "prompt-folder-not-folder",
        Refusal::PromptFolderNotOwned => "prompt-folder-not-owned",
        Refusal::PromptFolderNotPrivate => "prompt-folder-not-private",
        Refusal::PromptFolderLocked => "prompt-folder-locked",
        Refusal::PromptFolderParentOpen => "prompt-folder-parent-open",
        Refusal::PromptFolderChanged => "prompt-folder-changed",
        Refusal::NoTime => "no-time",
        Refusal::NoShell => "no-shell",
        Refusal::NoOutputKept => "no-output-kept",
        Refusal::SpaceNotOneLine => "space-not-one-line",
        Refusal::PromptTooLarge => "prompt-too-large",
        Refusal::Start(start) => start_code(start),
        Refusal::Name(_) => "name-not-a-word",
        Refusal::PromptFilePath(_) => "prompt-file-path-not-a-word",
        Refusal::CallWord(_) => "call-word-not-a-word",
        Refusal::ExtraWord { .. } => "extra-word-not-a-word",
        Refusal::PromptFileExists => "prompt-file-exists",
        Refusal::PromptFileNotWritten(_) => "prompt-file-not-written",
        Refusal::GivenNameInvalid => "given-name-invalid",
        Refusal::GivenNameHyphen => "given-name-hyphen",
        Refusal::SaveRefused => "save-refused",
    }
}

fn start_code(why: &StartRefused) -> &'static str {
    match why {
        StartRefused::NoSuchType => "start-no-such-type",
        StartRefused::NoStartLine => "start-no-start-line",
        StartRefused::NoSuchProfile => "start-no-such-profile",
        StartRefused::CallRefused(_) => "start-call-refused",
        StartRefused::NoPromptPlace => "start-no-prompt-place",
        StartRefused::LineNotFilled => "start-line-not-filled",
        StartRefused::NoProgram => "start-no-program",
        StartRefused::RepeatedFlag => "start-repeated-flag",
        StartRefused::TypeChanged => "start-type-changed",
        StartRefused::OtherType => "start-other-type",
        StartRefused::StartFolderNotText => "start-start-folder-not-text",
        StartRefused::NotRead => "start-not-read",
        StartRefused::NoAnswer => "start-no-answer",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io;
    use std::path::Path;

    use hylla_runtime::core_host::{CoreHost, CoreRegistry, HostConfig, HostLimits, StartGate};
    use hylla_sessions::serve::Start;

    use super::*;
    use crate::entry::{Backoff, HostState, KeptHost, SpawnFn, kept_host_with};
    use crate::launch_in_tab::{CallRefusal, WordFault};

    /// The failure bound of every wait. A passing test never waits this long.
    const BOUND: Duration = Duration::from_secs(10);

    /// The codes this module gives besides the launch's own refusals.
    const OWN_CODES: [&str; 13] = [
        NOT_HOSTED_CODE,
        "account-unreadable",
        "hylla-not-installed",
        "data-root-refused",
        "path-unread",
        "settings-missing",
        "settings-unreadable",
        "no-terminal-bounds",
        "no-such-type",
        "no-such-profile",
        "call-refused",
        "no-terminal-id",
        "name-taken",
    ];

    /// Every refusal kind once, with the code it must have. The words of a refused word do not
    /// change its code, so each such kind is here with one.
    fn every_refusal() -> Vec<(Refusal, &'static str)> {
        let kind = io::ErrorKind::Other;
        let fault = WordFault::Empty;
        let mut every = vec![
            (Refusal::ProgramNotAbsolute, "program-not-absolute"),
            (Refusal::ProgramNotHylla, "program-not-hylla"),
            (Refusal::ProgramNotPlain, "program-not-plain"),
            (Refusal::StartFolderNotAbsolute, "start-folder-not-absolute"),
            (Refusal::StartFolderNotText, "start-folder-not-text"),
            (
                Refusal::PromptFolderNotAbsolute,
                "prompt-folder-not-absolute",
            ),
            (Refusal::PromptFolderNotMade(kind), "prompt-folder-not-made"),
            (Refusal::PromptFolderIsLink, "prompt-folder-is-link"),
            (Refusal::PromptFolderNotFolder, "prompt-folder-not-folder"),
            (Refusal::PromptFolderNotOwned, "prompt-folder-not-owned"),
            (Refusal::PromptFolderNotPrivate, "prompt-folder-not-private"),
            (Refusal::PromptFolderLocked, "prompt-folder-locked"),
            (Refusal::PromptFolderParentOpen, "prompt-folder-parent-open"),
            (Refusal::PromptFolderChanged, "prompt-folder-changed"),
            (Refusal::NoTime, "no-time"),
            (Refusal::NoShell, "no-shell"),
            (Refusal::NoOutputKept, "no-output-kept"),
            (Refusal::SpaceNotOneLine, "space-not-one-line"),
            (Refusal::PromptTooLarge, "prompt-too-large"),
            (Refusal::Name(fault), "name-not-a-word"),
            (
                Refusal::PromptFilePath(fault),
                "prompt-file-path-not-a-word",
            ),
            (Refusal::CallWord(fault), "call-word-not-a-word"),
            (Refusal::ExtraWord { at: 1, fault }, "extra-word-not-a-word"),
            (Refusal::PromptFileExists, "prompt-file-exists"),
            (
                Refusal::PromptFileNotWritten(kind),
                "prompt-file-not-written",
            ),
            (Refusal::GivenNameInvalid, "given-name-invalid"),
            (Refusal::GivenNameHyphen, "given-name-hyphen"),
            (Refusal::SaveRefused, "save-refused"),
        ];
        every.extend(
            [
                (StartRefused::NoSuchType, "start-no-such-type"),
                (StartRefused::NoStartLine, "start-no-start-line"),
                (StartRefused::NoSuchProfile, "start-no-such-profile"),
                (
                    StartRefused::CallRefused(CallRefusal::KeyLikeName),
                    "start-call-refused",
                ),
                (StartRefused::NoPromptPlace, "start-no-prompt-place"),
                (StartRefused::LineNotFilled, "start-line-not-filled"),
                (StartRefused::NoProgram, "start-no-program"),
                (StartRefused::RepeatedFlag, "start-repeated-flag"),
                (StartRefused::TypeChanged, "start-type-changed"),
                (StartRefused::OtherType, "start-other-type"),
                (
                    StartRefused::StartFolderNotText,
                    "start-start-folder-not-text",
                ),
                (StartRefused::NotRead, "start-not-read"),
                (StartRefused::NoAnswer, "start-no-answer"),
            ]
            .map(|(why, code)| (Refusal::Start(why), code)),
        );
        every
    }

    fn no_line(_: &str) {}

    fn no_account() -> AccountFn {
        Arc::new(|| -> Result<Account, AccountError> { Err(AccountError::Unsupported) })
    }

    /// A host's handle from `spawn`, with one quick try, once its tries have ended.
    /// The real host with no piece: nothing but the test opens the data root's files, as the
    /// core's own pieces would at its start.
    fn no_pieces() -> SpawnFn {
        Box::new(|_: CoreRegistry, config: HostConfig, gate: StartGate| {
            CoreHost::spawn_gated(CoreRegistry::new(), config, gate)
        })
    }

    fn kept(socket: &Path, spawn: SpawnFn) -> KeptHost {
        let host = kept_host_with(
            Start::Serve,
            socket.to_owned(),
            hylla_sessions::fork_lock(),
            no_line,
            HostLimits {
                longest_sleep: Duration::from_secs(60),
                piece_limit: Duration::from_secs(120),
                shutdown_limit: Duration::from_secs(2),
            },
            Backoff {
                first: Duration::from_millis(1),
                factor: 1,
                cap: Duration::from_millis(1),
                tries: 1,
            },
            BOUND,
            spawn,
        );
        assert!(
            !matches!(host.settled_within(BOUND), HostState::Trying),
            "the tries did not end within {BOUND:?}"
        );
        host
    }

    fn asks(host: &KeptHost, socket: &Path) -> Asks {
        Asks::new(
            host.runtimes(),
            socket.to_owned(),
            no_line,
            hylla_sessions::fork_lock(),
            no_account(),
        )
    }

    fn ask() -> AgentLaunchAsk {
        AgentLaunchAsk {
            agent_type: "builder".to_owned(),
            name: "b-ada".to_owned(),
            prompt: "the first words".to_owned(),
            folder: "/abs/lane".to_owned(),
            space: None,
            ..AgentLaunchAsk::default()
        }
    }

    /// Red: disable named takeover in SettingsStarts. The ask then refuses the name
    /// instead of reaching the deliberately absent terminal socket after saving.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_tool_launch_takes_over_an_earlier_boot_name_before_opening_the_tab() {
        use hylla_settings::{AgentHost, AgentState, NewAgentRecord, ShortId};
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("root");
        let socket = dir.path().join("sessions.sock");
        let host = kept(&socket, no_pieces());
        let run = host.runtimes().runner().expect("runner");
        let dirs = DataDirs::of_terminal_sessions_socket(&socket).expect("private root");
        let home = dirs.root.path.clone();
        let link = hylla_config::hylla_link(&home);
        std::fs::create_dir_all(link.parent().expect("bin")).expect("bin");
        for file in [link, home.join("claude")] {
            std::fs::write(&file, b"").expect("stand-in");
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
        let mut request = ask();
        request.folder = home.to_string();
        let name = request.name.clone();
        let (send, recv) = mpsc::sync_channel(1);
        run(Box::pin(async move {
            let db = SettingsDb::open(&dirs.settings_db.path)
                .await
                .expect("settings");
            db.seed_default_terminal_sessions().await.expect("bounds");
            db.seed_default_start_rows().await.expect("starts");
            db.seed_default_agent_types().await.expect("types");
            let ty = db
                .agent_type_get_by_name("builder")
                .await
                .expect("read")
                .expect("builder");
            let old = ShortId::parse("aaaaaa").expect("id");
            let owner = AgentHost::claim(dirs.agent_hosts().path.as_std_path()).expect("host");
            let mut mark = owner.mark().expect("mark");
            mark.boot = Some("older-boot".into());
            let mut record = NewAgentRecord {
                short_id: old.clone(),
                name,
                type_id: ty.id,
                terminal: Some("old-tab".into()),
                start_folder: dirs.root.path,
                working_folder: None,
                hylla_made_start_folder: false,
                started_at: std::time::SystemTime::UNIX_EPOCH.into(),
                host: Some(mark),
            };
            db.agent_record_save(&record).await.expect("save");
            record.host = None;
            record.short_id = ShortId::parse("bbbbbb").expect("pending id");
            record.name = "pending".into();
            record.terminal = Some("pending-tab".into());
            db.agent_record_save(&record).await.expect("unclaimed");
            db.agent_record_mark_living(&old).await.expect("living");
            drop(owner);
            send.send((db, old)).expect("fixture");
        }));
        let (db, old) = recv.recv_timeout(BOUND).expect("seeded");
        let mut asks = asks(&host, &socket);
        let path = home.clone().into_std_path_buf().into_os_string();
        asks.login_path = Arc::new(move |_, _, _| Some(path.clone()));
        asks.admission = |_| Ok(hylla_runtime::agent_end::test_board::admit_all());
        asks.account = Arc::new(move || {
            Ok(Account {
                home: home.clone(),
                user: "test".into(),
                shell: "/unused".into(),
            })
        });
        let handler = asks.into_handler();
        let mut pending = ask();
        pending.folder = request.folder.clone();
        pending.name = "pending".into();
        let answer = handler(pending);
        assert_eq!(code_of(&answer), "name-taken", "{answer:?}");
        let AgentLaunchAnswer::Refused { words, .. } = answer else {
            panic!("expected refusal")
        };
        for part in [
            "bbbbbb",
            "builder",
            "starting",
            "terminal: unknown",
            "a start that never claimed its terminal",
            "no stored identity",
        ] {
            assert!(words.contains(part), "missing {part}: {words}");
        }
        assert!(!words.contains(&request.folder));
        let answer = handler(request);
        assert_eq!(code_of(&answer), "launch-undone", "{answer:?}");
        let (send, recv) = mpsc::sync_channel(1);
        run(Box::pin(async move {
            let row = db
                .agent_record_get(&old)
                .await
                .expect("read")
                .expect("kept");
            send.send(row.state).expect("result");
        }));
        assert_eq!(recv.recv_timeout(BOUND), Ok(AgentState::Ended));
    }

    fn code_of(answer: &AgentLaunchAnswer) -> &str {
        match answer {
            AgentLaunchAnswer::Refused { code, .. } | AgentLaunchAnswer::Undone { code, .. } => {
                code
            }
            AgentLaunchAnswer::Typed { .. } => "typed",
            AgentLaunchAnswer::Unknown { .. } => "unknown",
        }
    }

    /// It fails when a refusal kind does not get its own code, as when two arms are swapped, when
    /// two kinds share a code, when a code is not plain lowercase words joined by hyphens, or when
    /// a launch's code is one this module gives for its own steps.
    #[test]
    fn every_refusal_code_is_its_own_and_plain() {
        let every = every_refusal();
        for (why, code) in &every {
            assert_eq!(refusal_code(why), *code, "a refusal kind has another code");
        }
        let codes: BTreeSet<&str> = every.iter().map(|(_, code)| *code).collect();
        assert_eq!(
            codes.len(),
            every.len(),
            "two kinds share a code: {codes:?}"
        );
        for code in &codes {
            assert!(
                !code.is_empty()
                    && !code.starts_with('-')
                    && !code.ends_with('-')
                    && !code.contains("--")
                    && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{code} is not plain"
            );
            assert!(!OWN_CODES.contains(code), "{code} is also a step's code");
        }
    }

    /// It fails when a daemon whose host never started answers anything but `core-not-hosted`,
    /// or makes a file in the data root first, such as the id file.
    #[test]
    fn no_host_refuses_before_anything_is_made() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sessions.sock");
        let host = kept(
            &socket,
            Box::new(
                |_: CoreRegistry, _: HostConfig, _: StartGate| -> io::Result<CoreHost> {
                    Err(io::Error::new(io::ErrorKind::InvalidInput, "refused"))
                },
            ),
        );
        let answer = asks(&host, &socket).answer(ask());
        assert_eq!(code_of(&answer), NOT_HOSTED_CODE, "{answer:?}");
        let made: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read the root")
            .collect();
        assert!(made.is_empty(), "the refusal made {made:?}");
    }

    /// It fails when the read of the settings makes a `settings.db` that is not there, as when
    /// the file was moved away after the check that it is there, or when a file that is there is
    /// refused as unreadable.
    #[test]
    fn a_settings_database_moved_away_before_its_open_is_refused_and_not_made() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sessions.sock");
        let host = kept(&socket, no_pieces());
        let run = host.runtimes().runner().expect("a running host");
        let dirs = DataDirs::of_terminal_sessions_socket(&socket).expect("the data root");
        let path = dirs.settings_db.path.as_std_path().to_owned();
        let code = |read: Result<Read, AgentLaunchAnswer>| match read {
            Ok(_) => "read".to_owned(),
            Err(answer) => code_of(&answer).to_owned(),
        };

        let (made, was_made) = mpsc::sync_channel(1);
        let at = dirs.settings_db.path.clone();
        run(Box::pin(async move {
            let opened = SettingsDb::open(&at).await.is_ok();
            // WHY: the receiver is gone only once the check has already failed.
            let _ = made.try_send(opened);
        }));
        assert_eq!(was_made.recv_timeout(BOUND), Ok(true), "the control file");
        let there = code(read_settings(
            &run,
            dirs.settings_db.clone(),
            "builder".to_owned(),
            None,
            dir.path().to_str().expect("utf8").to_owned(),
        ));
        assert_ne!(there, "settings-unreadable", "a file that is there");
        assert!(path.exists(), "the control file stays");

        let moved = dir.path().join("moved-away.db");
        std::fs::rename(&path, &moved).expect("move the file away");
        let gone = code(read_settings(
            &run,
            dirs.settings_db.clone(),
            "builder".to_owned(),
            None,
            dir.path().to_str().expect("utf8").to_owned(),
        ));
        assert_eq!(gone, "settings-unreadable");
        assert!(!path.exists(), "the read made a settings.db");
    }

    /// The profile check reads the rows of the project the launch's folder is in and the
    /// user's rows, never its repository file: a profile saved for the project passes there and
    /// is missing in another project, and a profile only the repository file names is missing,
    /// even once the file does not read.
    ///
    /// Red: in `stored_profile`, change `settings.start_profile_get_in(&scope, &name)` to
    /// `settings.start_profile_get_in(&hylla_settings::StartScope::user(), &name)`.
    #[test]
    fn the_profile_check_reads_the_rows_of_the_launchs_project() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sessions.sock");
        let host = kept(&socket, no_pieces());
        let run = host.runtimes().runner().expect("a running host");
        let project = dir.path().join("project");
        let other = dir.path().join("other");
        std::fs::create_dir_all(project.join(".git")).expect("the project's .git");
        std::fs::create_dir_all(project.join(".hylla")).expect("the project's own folder");
        std::fs::create_dir_all(&other).expect("another folder");
        let file = project.join(hylla_settings::REPO_FILE);
        std::fs::write(
            &file,
            r#"{"version": 1, "start_profiles": [{"name": "shared",
                "declaration": {"before_text": "", "components": []}}]}"#,
        )
        .expect("the repository file");
        let (sent, heard) = mpsc::sync_channel(1);
        let here = project.to_str().expect("utf8").to_owned();
        let there = other.to_str().expect("utf8").to_owned();
        let broken = file.clone();
        run(Box::pin(async move {
            let settings = SettingsDb::open_in_memory().await.expect("settings");
            settings.seed_default_start_rows().await.expect("seed");
            settings
                .seed_default_agent_types()
                .await
                .expect("seed the types");
            let save = hylla_settings::CallSave {
                profile: Some("mine".to_owned()),
                ..hylla_settings::CallSave::default()
            };
            settings
                .agent_type_call_save_in(
                    &start_scope(&here),
                    hylla_settings::AgentTypeKey::Name("builder"),
                    None,
                    &hylla_settings::LineEdits::default(),
                    &save.read().expect("the save reads"),
                )
                .await
                .expect("a project row");
            let found = stored_profile(&settings, &here, "mine").await;
            let missing = stored_profile(&settings, &there, "mine").await;
            let unread = stored_profile(&settings, &here, "shared").await;
            std::fs::write(&broken, "not json").expect("a file that does not read");
            let still = stored_profile(&settings, &here, "shared").await;
            // WHY: the receiver is gone only once the check has already failed.
            let _ = sent.try_send((found, missing, unread, still));
        }));
        let (found, missing, unread, still) = heard.recv_timeout(BOUND).expect("the job ran");
        assert!(found.is_ok(), "{found:?}");
        for refused in [missing, unread, still] {
            let refused = refused.expect_err("missing");
            assert_eq!(code_of(&refused), "no-such-profile", "{refused:?}");
        }
    }

    /// It fails when the answer finds the host's runtime once, when it is made, and not at each
    /// ask: after the daemon dropped what its hook gave it, the ask must be refused as not hosted.
    #[test]
    fn a_dropped_host_is_not_hosted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sessions.sock");
        let host = kept(&socket, no_pieces());
        assert!(
            matches!(host.settled_within(BOUND), HostState::Hosting(_)),
            "the host did not start"
        );
        let asks = asks(&host, &socket);
        assert!(
            asks.runtimes.runner().is_some(),
            "a running host gave no runner"
        );
        drop(host);
        let answer = asks.answer(ask());
        assert_eq!(code_of(&answer), NOT_HOSTED_CODE, "{answer:?}");
    }

    #[test]
    fn a_lost_watch_confirms_only_the_typed_session_from_one_listing() {
        use std::os::unix::net::{UnixListener, UnixStream};

        use hylla_sessions::proto::{self, Listed, Tag, TerminalStartCommand};
        use hylla_sessions::serve::TerminalStartHost;

        for own_session_listed in [false, true] {
            let dir = tempfile::Builder::new()
                .prefix("hc")
                .tempdir()
                .expect("root");
            let socket = dir.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
            let host = kept(&socket, no_pieces());
            let mut asks = asks(&host, &socket);
            let home = dir.path().to_str().expect("utf8").to_owned();
            asks.account = Arc::new(move || {
                Ok(Account {
                    home: home.clone().into(),
                    user: "tester".into(),
                    shell: "/bin/sh".into(),
                })
            });
            let path = DataDirs::of_terminal_sessions_socket(&socket)
                .expect("data root")
                .settings_db
                .path;
            let (sent, heard) = mpsc::sync_channel(1);
            host.runtimes().runner().expect("running host")(Box::pin(async move {
                let db = SettingsDb::open(&path).await.expect("settings");
                db.seed_default_terminal_sessions().await.expect("bounds");
                sent.send(()).expect("seeded");
            }));
            heard.recv_timeout(BOUND).expect("seed settings");

            let listener = UnixListener::bind(&socket).expect("listen");
            let peer = std::thread::spawn(move || {
                let other = Listed {
                    name: Some("same".into()),
                    session: terminals::session_name(99),
                    ..Listed::default()
                };
                let mut own = None;
                loop {
                    let (mut stream, _) = listener.accept().expect("accept");
                    stream.set_read_timeout(Some(BOUND)).expect("bound reads");
                    let Some((hello, _)) = proto::read_frame(&mut stream).expect("hello") else {
                        break;
                    };
                    assert_eq!(hello, Tag::Hello);
                    let (tag, body) = proto::read_frame(&mut stream)
                        .expect("request")
                        .expect("frame");
                    match tag {
                        Tag::List => {
                            let mut rows = vec![other.clone()];
                            if own_session_listed && let Some(session) = &own {
                                rows.push(Listed {
                                    session: String::clone(session),
                                    ..Listed::default()
                                });
                            }
                            proto::write_json(&mut stream, Tag::Listing, &rows).expect("listing");
                        }
                        Tag::Watch => {
                            proto::write_frame(&mut stream, Tag::Watching, &[]).expect("watch");
                            // Closing this connection loses the announcement, not the command.
                        }
                        Tag::Create => {
                            let open: Open = proto::parse(tag, &body).expect("open");
                            own = Some(open.session);
                            let attached = hylla_sessions::Attached {
                                pid: 1,
                                created: true,
                                truncated: false,
                                replay_bytes: 1,
                                cols: COLS,
                                rows: ROWS,
                                offset: 1,
                                resumed: false,
                                sizes: Vec::new(),
                                input_timeout_ms: None,
                                space: open.space,
                            };
                            proto::write_json(&mut stream, Tag::Attached, &attached)
                                .expect("attach");
                            proto::write_frame(&mut stream, Tag::Replay, b"$").expect("prompt");
                            assert_eq!(
                                proto::read_frame(&mut stream).expect("input"),
                                Some((Tag::Input, b"true\r".to_vec()))
                            );
                            proto::write_frame(&mut stream, Tag::Output, b"true\r\n")
                                .expect("echo");
                        }
                        _ => panic!("unexpected request {tag:?}"),
                    }
                }
                own.expect("created session")
            });
            let answer = asks.terminal_start(TerminalStartAsk {
                command: TerminalStartCommand::Shell("true".into()),
                name: "same".into(),
                folder: dir.path().to_str().expect("utf8").into(),
                space: None,
                asker: None,
            });
            let end = UnixStream::connect(&socket).expect("end peer");
            end.shutdown(std::net::Shutdown::Write).expect("send EOF");
            let session = peer.join().expect("peer");
            let (opened, terminal, others) = match answer {
                TerminalStartAnswer::Opened {
                    terminal,
                    other_same_name,
                } => (true, terminal, other_same_name),
                TerminalStartAnswer::Unknown {
                    terminal,
                    other_same_name,
                    ..
                } => (false, terminal, other_same_name),
                other => panic!("unexpected answer {other:?}"),
            };
            assert_eq!(opened, own_session_listed);
            assert_eq!(terminals::session_name(terminal), session);
            assert_eq!(others, [99]);
        }
    }

    /// It fails when a launch could open a tab with no space: the daemon lists and announces such
    /// a session at once, and a client attaching then takes it over before the line is typed.
    #[test]
    fn a_launch_never_opens_a_tab_with_no_space() {
        let cases = [
            ("no space asked", None, HOLDING_SPACE),
            ("a space asked", Some("work"), "work"),
        ];
        for (case, asked, want) in cases {
            assert_eq!(tab_space(asked.map(str::to_owned)), want, "{case}");
        }
    }
}
