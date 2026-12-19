//! Launch: one agent program started in this terminal, under one saved record that holds its
//! name and short id.
//!
//! A launch has two ways in. [`LaunchWho::Type`] draws a new record from a stored agent type.
//! [`LaunchWho::Saved`] takes an unclaimed start saved by another step; when the record that holds the name is of an earlier boot of this machine, in any state
//! that holds a name, it starts a new record in its place, under the same name, type, folders
//! and kept call, and ends the old one in the new one's save. Either way the name and the short
//! id come from one record, so the two never part.
//!
//! The order, and what each stop leaves:
//! 0. The shipped agent types and start rows are seeded ([`crate::settings_ready()`]), so a store
//!    no host has opened before finds its types. A failed seed stops the launch before anything
//!    is read.
//! 1. On a new start, a name the person gave is checked first. The start line is checked, with
//!    that name or a stand-in in the name's place and stand-ins for the rest the save makes, and
//!    the line's first word is found on the caller's search path: the program word, or the
//!    first wrapper when wrapper words stand before it. On a saved start the record is read
//!    first.
//! 2. A new start draws and saves its record: its short id, and the name given or one drawn by
//!    the type's rule. So a name that is taken never costs the prompt file. A given name held by
//!    a proven-gone holder is taken over in the same save. An unclaimed tab is undone;
//!    other holders are ended and kept, reported in [`Starting::took_over`]. The launch's own
//!    call is saved on the record, so a later saved start of the same agent asks the same.
//! 3. A prompt given as a private file is read whole and removed.
//! 4. The board entry is minted from the record, when the line has a `{board_config}` slot.
//! 5. The line is filled with the record's values, and the caller is told what starts.
//! 6. The program, or the first wrapper, starts with no shell, in the record's start folder, with
//!    the terminal's input and output. From here one owner task holds it: the task binds the
//!    record living and waits for the program's end, and the launch waits for the task's answer.
//! 7. The owner task marks the record ended.
//!
//! Before a record of this launch exists, a stop leaves nothing but the host folder a new start
//! claims, which no step of a launch removes. Once a record exists, every stop removes it while
//! it is still starting, and removes the run folder the mint made. Two stops keep it: a saved
//! start whose line needs a home folder and was given none leaves the record as found, and a
//! started program whose end is not confirmed leaves the record, its name and the run folder in
//! place. A failed wait for the program sends it no signal: a failed wait does not show that the
//! process is still this launch's. Each stop says what it left in [`LaunchError`].
//!
//! The launch takes in the terminal's interrupt, quit and hangup signals from before its first
//! step, so none of them ends it by default. Before the program starts, the first one stops the
//! launch through the same stop as any other fault: the step that runs ends first, the caller is
//! handed one line at once, and further signals change nothing. Once the program has started,
//! the launch waits on: the terminal sends the signals to the program too, and the program
//! decides.
//!
//! The runtime reads no environment variable. The caller hands in the home folder, the search
//! path and its own Hylla program.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use hylla_config::DataDirs;
use hylla_harness::GateProgram;
use hylla_sessions::{AgentEndedAnswer, AgentEndedAsk};
use hylla_settings::launcher_arguments::{RepeatedFlag, VALUE_LIMIT, Values, check_extra_words};
use hylla_settings::{
    AgentExit, AgentHost, AgentHostError, AgentRecord, AgentState, AgentTypeKey,
    AgentTypeStartLine, AgentTypeStartLineError, CallEditError, CallLayout, CallRow, CallSave,
    CallSaveError, CallSaved, KeptCall, LaunchCall, LineSource, LineWord, ProfileName, RepoRows,
    RowHome, SaveAsk, SettingsDb, SettingsError, ShortId, StartScope, TakenOut,
};

use futures::FutureExt as _;
use tokio::sync::oneshot;

use crate::agent_start::{
    AgentStartError, DrawAgent, TakenBy, board_admission, draw_agent, given_name_valid,
};
use crate::board_connection::{FolderLeft, MintSaved, MintSavedError, RecordLeft, mint_saved};
use crate::settings_ready::{ReadyError, settings_ready};

/// The key of the board entry under `mcpServers`: the server the shipped start line's channel
/// word names.
pub const BOARD_SERVER: &str = "hylla_board";

/// The variable that tells the started program its agent's name.
pub const AGENT_NAME_VAR: &str = "HYLLA_AGENT_NAME";

/// The variable that tells the started program its agent type's name.
pub const AGENT_TYPE_VAR: &str = "HYLLA_AGENT_TYPE";

/// The ceiling on the mint's live tool probe.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// The one expansion a before word's value may start with, alone or before a `/`.
const HOME_PREFIX: &str = "$HOME";

/// What a preview shows in place of the agent's name, which the save draws.
const NAME_STAND_IN: &str = "{name}";

/// What a preview shows in place of the short id, which the save draws.
const ID_STAND_IN: &str = "{id}";

/// What a preview shows in place of the board entry's path, which the mint writes.
const BOARD_CONFIG_STAND_IN: &str = "{board_config}";

/// What a preview shows in place of a prompt that a launch reads from a file.
const PROMPT_STAND_IN: &str = "{prompt}";

/// How long a stop waits for the program's end after it asks the program to stop.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// Which agent a launch starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchWho {
    /// A new agent of a stored agent type. The launch checks a given name first, then saves the
    /// name and a new short id in one record, and only then takes the prompt file.
    Type {
        /// The agent type's name.
        name: String,
        /// The folder the agent starts in: an absolute path in UTF-8.
        start_folder: PathBuf,
        /// The name the person gives the new agent; `None` draws one by the type's naming rule.
        /// A name that is not a board name stops the launch before anything is saved.
        agent_name: Option<String>,
    },
    /// The starting record that holds an agent name, saved before by another step; or, in place
    /// of a record of an earlier boot of this machine that holds it, a new record of the same
    /// name, type, folders and kept call.
    Saved {
        /// The agent's name, as its record holds it.
        name: String,
    },
}

/// Where the first prompt comes from.
#[derive(Clone, PartialEq, Eq)]
pub enum PromptFrom {
    /// The prompt itself.
    Text(String),
    /// A private file that holds the prompt: an absolute path to a regular file of the data
    /// folder's owner, with one name only, open to nobody else. A launch reads it whole and
    /// removes it, and a later stop does not put it back.
    File(PathBuf),
}

/// Shows the size of a prompt, never its text: a `Debug` form ends up in logs.
impl std::fmt::Debug for PromptFrom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => f
                .debug_tuple("Text")
                .field(&format_args!("<{} bytes>", text.len()))
                .finish(),
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
        }
    }
}

/// What one launch takes. Every value is the caller's.
pub struct LaunchAsk {
    /// The open `settings.db` the types, the start rows and the records are in.
    pub settings: SettingsDb,
    /// The resolved data root, with its run folder, its agent hosts and its board-name locks.
    pub dirs: DataDirs,
    /// Which agent starts.
    pub who: LaunchWho,
    /// Graph name supplied for this launch only, independent of the agent name.
    pub artifact_id: Option<String>,
    /// The first prompt, when one is given.
    pub prompt: Option<PromptFrom>,
    /// Words the caller adds to the line, put where the line says they may go.
    pub extra: Vec<String>,
    /// The person's home folder, as the environment gives it: a before word's `$HOME` is this.
    /// A line whose before words use `$HOME` is refused when it is `None` or empty.
    pub home: Option<PathBuf>,
    /// The host's own Hylla program, which the board entry launches.
    pub program: GateProgram,
    /// The caller's own search path, in the form of `PATH`. The line's first word, the program
    /// word or the first wrapper, is found through it, and through nothing else; `None` finds
    /// no program.
    pub search_path: Option<OsString>,
    /// This launch's own call: the start profile it uses in place of its type's own, the model
    /// that fills `{model}` before the profile's and the type's, and its changes to the line.
    /// Empty uses the type's own line. A call that does not fit stops the launch at its line,
    /// before a new start saves anything. A new start saves a call that is not empty on its
    /// record. A saved start with an empty call uses the call its record keeps; one with a call
    /// of its own uses that and saves it on the record in place of the kept one, so a later
    /// saved start of the same agent asks the same.
    pub call: LaunchCall,
}

/// What a launch would start, read with nothing saved.
#[derive(Debug, Clone)]
pub struct LaunchPreview {
    /// The id of the agent type this preview read. The type's row and its line come from one
    /// read, so this is the type whose line was filled, whoever holds the name later.
    pub type_id: String,
    /// The agent type's name.
    pub type_name: String,
    /// The agent type's naming rule, as stored.
    pub naming_rule: String,
    /// The start profile whose words make the line: the one the ask named, else the type's own.
    pub profile: String,
    /// Where the start profile was found: the project's rows, the repository file or the
    /// user's rows.
    pub profile_home: RowHome,
    /// The type's own start profile in the project the launch runs in: the project's choice,
    /// else the repository file's, else the one the type names; empty when none names one.
    pub type_profile: String,
    /// Each component the line's places hold, once each, in line order, with where it was
    /// found.
    pub component_homes: Vec<(ProfileName, RowHome)>,
    /// The project the launch runs in, by its key ([`start_scope`]): the real path of its
    /// repository's common git folder, else of its root folder; `None` when its start folder
    /// is in none, and the user's rows alone are read.
    pub project: Option<String>,
    /// The project's repository file when the launch read one. No launch reads it until a
    /// trust step for its rows is ruled, so it is `None`.
    pub repo_file: Option<PathBuf>,
    /// Every word of the start line, each with the row it came from. A value the launch makes
    /// later is shown as its slot name in braces.
    pub words: Vec<LineWord>,
    /// What the launch's own call took out of the stored line whole, which no word shows.
    pub taken_out: Vec<TakenOut>,
    /// The rows a person edits the call by, in line order: each component of the line with its
    /// words before the fill, where it was found and what the call changed of it, and each place
    /// the call took out where it stood.
    pub rows: Vec<CallRow>,
    /// The index in `rows` of the row the caller's extra words go before; `None` puts them
    /// after the last row.
    pub extra_row: Option<usize>,
    /// How many words after the before text are wrapper words, which stand before the program
    /// word.
    pub wrappers: usize,
    /// The index in `words` where the caller's extra words go; `None` puts them at the end.
    pub extra_at: Option<usize>,
    /// Whether the type's start profile has a place for a first prompt, given or not.
    pub has_prompt_place: bool,
    /// The index in `words` of the word that holds the prompt, when a prompt was given.
    pub prompt_at: Option<usize>,
    /// The slots whose values the launch makes when it saves: `id` on a new start, `name` too
    /// when no name was given, and `board_config` when the line has that slot.
    pub made_at_save: Vec<&'static str>,
    /// The indexes in `words` of the words that hold a stand-in for a value the launch makes
    /// when it saves, in order. The word that holds the prompt is never one of them.
    pub made_at: Vec<usize>,
    /// The file the prompt is read from, when it comes from one. The preview does not read it,
    /// and shows `{prompt}` in its place.
    pub prompt_from_file: Option<PathBuf>,
    /// The file the launch would start, found on the caller's search path as the launch finds
    /// it, and the words it hands that file when it is a wrapper; or the core's words for why
    /// none would start.
    pub program: PreviewProgram,
    /// The name the person gave a new start; `None` when the save draws it by the naming rule,
    /// and on a saved start.
    pub given_name: Option<String>,
    /// On a saved start of a name held by a record of an earlier boot, the record the launch
    /// would take the name back from, or would leave as it was when no program is found;
    /// `None` on every other preview.
    pub takes_back: Option<TakeBack>,
}

/// The record of an earlier boot a saved start would take its name back from, as its preview
/// shows it. The launch ends that record and keeps it, and starts a new agent under the name
/// with a new short id, of the record's type, in its start folder, with the call it keeps
/// under the ask's own, or the type's own on a reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeBack {
    /// The name the record holds.
    pub name: String,
    /// The record's short id.
    pub from: ShortId,
    /// The start folder the record keeps.
    pub start_folder: String,
}

/// The file a launch would start, as its preview finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewProgram {
    /// The absolute path of the file the launch would start: the program itself.
    Found(PathBuf),
    /// The line is wrapped: the launch would start the first wrapper and hand it words to run
    /// by its own means. Hylla does not look for those words.
    Wrapped {
        /// The absolute path of the first wrapper: the file the launch would start.
        wrapper: PathBuf,
        /// The words it is handed before the program's own arguments, in order: the later
        /// wrapper words, then the program word, each as stored.
        hands_on: Vec<String>,
    },
    /// The core's words for why the launch would start no program: the program or the first
    /// wrapper is not on the search path, or the line gives no child.
    NoProgram(String),
}

/// What the caller is told just before the program starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Starting {
    /// The record's short id.
    pub short_id: ShortId,
    /// The agent's name, as its record holds it.
    pub name: String,
    /// The agent type's name.
    pub type_name: String,
    /// The folder the program starts in.
    pub folder: PathBuf,
    /// The graph the agent can read, or why the launch has no graph connection.
    pub graph: String,
    /// The record this new start took the name over from; `None` when it
    /// took over none.
    pub took_over: Option<TookOver>,
}

/// A new start took its given name over from a proven-gone holder. That
/// record is ended and kept under its own short id; the new agent has a new short id and a new
/// conversation. The name's duties and assignments on the board go on under the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TookOver {
    /// The name taken over.
    pub name: String,
    /// The short id of the ended record.
    pub from: ShortId,
    /// The board's check admitted the name to the new start. False when the start stopped at
    /// that check: the board holds the name, or its holders could not be read, so nothing says
    /// the name is free.
    pub name_admitted: bool,
}

/// The line a person reads: the old conversation was lost.
impl std::fmt::Display for TookOver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "took over the name {} from agent record {}: that \
             record is ended, and its conversation was lost. This is a new agent under the same \
             name.",
            self.name, self.from
        )
    }
}

/// What a launch tells its caller. Each is called at most once.
pub struct LaunchCalls<'a> {
    /// Called once the start line is filled, just before the program starts, with what starts.
    /// A terminal signal seen right after this call still stops the launch, and then no program
    /// starts. It must not panic: the launch catches no panic here, so its record would stay
    /// starting and hold its name.
    pub starting: Box<dyn FnOnce(&Starting) + Send + 'a>,
    /// Called at once when a terminal signal arrives while a step of the launch runs, before the
    /// program starts, with one line in the core's words. The step runs to its end, and then
    /// the launch stops. A signal between two steps stops the launch at once, with no line.
    pub stopping: StoppingCall<'a>,
    /// Called once the launch listens for the terminal's signals, before its first step: the
    /// signal the caller itself heard since it stopped watching for one, if any. The launch then
    /// stops as for a signal of its own, with nothing saved. So no signal is lost between a
    /// caller's own watch and the launch's. The watch this asks must have been made before the
    /// caller's own waiting watch: a signal sent before a watch is made never reaches it.
    pub heard_before: Box<dyn FnOnce() -> Option<StopSignal> + Send + 'a>,
}

/// One of the terminal's three signals a launch takes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopSignal {
    /// The interrupt, as Ctrl-C sends it.
    Interrupt,
    /// The quit, as Ctrl-\ sends it.
    Quit,
    /// The hangup, as a closed terminal sends it.
    Hangup,
}

impl StopSignal {
    /// The signal's number, the same on macOS and Linux.
    fn number(self) -> i32 {
        match self {
            Self::Hangup => 1,
            Self::Interrupt => 2,
            Self::Quit => 3,
        }
    }

    /// The exit status a command gives when this signal ends it: 128 and the signal's number.
    #[must_use]
    pub fn exit_status(self) -> u8 {
        u8::try_from(self.number() + SIGNAL_BASE).unwrap_or(u8::MAX)
    }
}

/// What the signal did to the launch, in plain words.
impl std::fmt::Display for StopSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Interrupt => "interrupted",
            Self::Quit => "quit",
            Self::Hangup => "hung up",
        })
    }
}

/// A launch whose program ran and ended.
#[derive(Debug)]
pub struct Launched {
    /// The record's short id.
    pub short_id: ShortId,
    /// The agent's name, as its record holds it.
    pub name: String,
    /// How the program ended.
    pub end: ChildEnd,
    /// Whether the record was marked ended. A failure here never hides how the program ended.
    pub end_write: Result<(), SettingsError>,
    /// Whether the core took the board step of the ended record: `Err` with why when it could
    /// not be asked or would not take it, and then the agent's board duties stay unmarked.
    /// `None` when the record was not marked ended, so the core was not asked. A failure here
    /// leaves the record ended.
    pub board_ask: Option<Result<(), String>>,
}

/// How the started program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChildEnd {
    /// It exited with this code.
    Exited(i32),
    /// A signal of this number ended it.
    Signalled(i32),
    /// Neither an exit code nor a signal was read.
    Unknown,
}

/// The exit status of a program whose end could not be read, or whose code is out of range.
const UNREAD_END: u8 = 1;

/// What a shell adds to a signal's number to make the exit status of a program it ended.
const SIGNAL_BASE: i32 = 128;

impl ChildEnd {
    /// The exit status a command that ran the program gives: the program's own code, 128 and
    /// the signal's number for a signal, and 1 for an end that could not be read.
    #[must_use]
    pub fn exit_status(&self) -> u8 {
        match *self {
            Self::Exited(code) => u8::try_from(code).unwrap_or(UNREAD_END),
            Self::Signalled(signal) => u8::try_from(signal + SIGNAL_BASE).unwrap_or(u8::MAX),
            Self::Unknown => UNREAD_END,
        }
    }
}

/// The end the agent's record keeps.
impl From<ChildEnd> for AgentExit {
    fn from(end: ChildEnd) -> Self {
        match end {
            ChildEnd::Exited(code) => AgentExit::Exited(code),
            ChildEnd::Signalled(signal) => AgentExit::Signalled(signal),
            ChildEnd::Unknown => AgentExit::Unknown,
        }
    }
}

impl std::fmt::Display for ChildEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exited(code) => write!(f, "exit {code}"),
            Self::Signalled(signal) => write!(f, "signal {signal}"),
            Self::Unknown => f.write_str("no exit code or signal was read"),
        }
    }
}

/// What a stop of the started program saw. Only the wait after the stop request decides it:
/// a stop request that fails says nothing, since a program that already ended cannot be stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum ChildStop {
    /// The wait after the stop request confirmed the program's end, and this is how it ended.
    Ended(ChildEnd),
    /// The wait after the stop request failed, so the program's end is not confirmed.
    WaitFailed(std::io::Error),
    /// The wait after the stop request gave no answer within this bound, so the program's end
    /// is not confirmed.
    NoAnswer(Duration),
}

impl ChildStop {
    /// Whether the program's end was confirmed. Only a confirmed end lets a stop free the
    /// record's name or remove what the launch made.
    fn confirmed(&self) -> bool {
        matches!(self, Self::Ended(_))
    }
}

impl std::fmt::Display for ChildStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ended(end) => write!(f, "it ended ({end})"),
            Self::WaitFailed(err) => write!(
                f,
                "its end could not be confirmed: the wait after the stop failed ({})",
                chained(err)
            ),
            Self::NoAnswer(waited) => write!(
                f,
                "its end could not be confirmed: the wait after the stop gave no answer within \
                 {waited:?}"
            ),
        }
    }
}

/// The end line: the agent's name and how its program ended, why its record was not marked
/// ended when that write failed, and, loudly, that its board duties were left unmarked when the
/// core could not be asked to mark them.
impl std::fmt::Display for Launched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ended: {}", self.name, self.end)?;
        if let Some(words) = self.end_write_words() {
            write!(f, "; its record was not marked ended: {words}")?;
        }
        if let Some(Err(why)) = &self.board_ask {
            write!(
                f,
                "; BOARD DUTIES LEFT UNMARKED: the core was not told that {} ({}) ended, so its \
                 unfinished board duties were not marked: {why}",
                self.name, self.short_id
            )?;
        }
        Ok(())
    }
}

/// How long `hylla launch` waits to reach the core's socket when its agent's program has ended.
pub(crate) const CORE_CONNECT: Duration = Duration::from_secs(2);

/// Where a launch tells the core that its agent's program ended and its record is ended, so the
/// core runs the agent's board step: the core's socket in the program, a fake in a test.
pub(crate) trait CoreEnds: Send + Sync + 'static {
    /// Asks the core to mark the board duties of the ended record `short_id`. `Ok` once the core
    /// took the step; `Err` with why when it could not be reached or would not take it.
    fn agent_ended(
        &self,
        short_id: &ShortId,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>>;
}

/// The core's socket of one data root.
pub(crate) struct CoreSocket {
    socket: PathBuf,
}

impl CoreSocket {
    /// The core's socket of the data root `dirs`.
    pub(crate) fn of(dirs: &DataDirs) -> Self {
        Self {
            socket: dirs.terminal_sessions_socket().path.into_std_path_buf(),
        }
    }
}

impl CoreEnds for CoreSocket {
    fn agent_ended(
        &self,
        short_id: &ShortId,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        let socket = self.socket.clone();
        let ask = AgentEndedAsk {
            short_id: short_id.as_str().to_owned(),
        };
        Box::pin(async move {
            // The client's socket calls block, so they run off the async workers.
            let asked = tokio::task::spawn_blocking(move || {
                hylla_sessions::agent_ended(&socket, &ask, CORE_CONNECT)
            })
            .await;
            match asked {
                Ok(Ok(AgentEndedAnswer::Taken { .. })) => Ok(()),
                Ok(Ok(AgentEndedAnswer::Refused { code, words })) => {
                    Err(format!("the core refused the ask ({code}): {words}"))
                }
                Ok(Err(err)) => Err(chained(&err)),
                Err(join) => Err(format!("the ask did not run: {join}")),
            }
        })
    }
}

impl Launched {
    /// The words of the failed end write, with each cause under it; `None` when the record was
    /// marked ended.
    #[must_use]
    pub fn end_write_words(&self) -> Option<String> {
        self.end_write.as_ref().err().map(|err| chained(err))
    }
}

/// The words of `err`, then the words of each cause under it that they do not already hold.
fn chained(err: &dyn std::error::Error) -> String {
    let mut words = err.to_string();
    let mut cause = err.source();
    while let Some(next) = cause {
        let text = next.to_string();
        if !words.contains(&text) {
            words.push_str(": ");
            words.push_str(&text);
        }
        cause = next.source();
    }
    words
}

/// The step at which a launch stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaunchStep {
    /// Reading the saved record, or drawing a new one.
    Record,
    /// Checking the start line before the record is used.
    Line,
    /// Finding the line's first word, the program word or the first wrapper, on the search path.
    Program,
    /// Reading and removing the prompt file.
    PromptFile,
    /// Claiming this process as a host of agents.
    Host,
    /// Minting the board entry.
    Mint,
    /// Filling the start line with the record's values.
    Fill,
    /// Making the streams that take in the terminal's signals, and the first look at them.
    Signals,
    /// Starting the program.
    Spawn,
    /// Marking the record living.
    Bind,
    /// Waiting for the program's end.
    Wait,
    /// Saving the edited call as start rows.
    Save,
    /// Seeding the shipped agent types and start rows, before any type is read.
    ShippedRows,
}

impl std::fmt::Display for LaunchStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Record => "the agent record",
            Self::Line => "the start line",
            Self::Program => "the program search",
            Self::PromptFile => "the prompt file",
            Self::Host => "the host claim",
            Self::Mint => "the board entry",
            Self::Fill => "the filled start line",
            Self::Signals => "the signal streams",
            Self::Spawn => "the program start",
            Self::Bind => "marking the agent living",
            Self::Wait => "the wait for the program",
            Self::Save => "the save of the edited call",
            Self::ShippedRows => "the seed of the shipped agent types and start rows",
        })
    }
}

/// What a stopped launch left of the agent's record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordState {
    /// No record of this launch was saved.
    NoneSaved,
    /// The starting record was removed. Its short id stays given.
    Removed,
    /// The record was left as it was found.
    LeftAsFound,
    /// The starting record could not be removed. It may still hold its name.
    NotRemoved {
        /// The record's short id.
        short_id: ShortId,
    },
    /// The draw may have left a record; its own error says why.
    NotConfirmed,
    /// The record was marked ended.
    MarkedEnded,
    /// The record was not marked ended, and may still read as living: its end write failed, or
    /// the wait for the program failed and its end is not known.
    LeftLiving {
        /// The record's short id.
        short_id: ShortId,
    },
    /// The starting record was kept, with its name and any run folder, because the program's
    /// end could not be confirmed after a stop. Nothing frees the name while the program may
    /// still run.
    EndNotConfirmed {
        /// The record's short id, by which a person finds the record.
        short_id: ShortId,
    },
}

impl std::fmt::Display for RecordState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoneSaved => f.write_str("none saved"),
            Self::Removed => f.write_str("removed"),
            Self::LeftAsFound => f.write_str("left as found"),
            Self::NotRemoved { short_id } => write!(f, "not removed (short id {short_id})"),
            Self::NotConfirmed => f.write_str("not confirmed removed"),
            Self::MarkedEnded => f.write_str("marked ended"),
            Self::LeftLiving { short_id } => write!(f, "left living (short id {short_id})"),
            Self::EndNotConfirmed { short_id } => write!(
                f,
                "kept with its name and any run folder, since the program's end could not be \
                 confirmed (short id {short_id})"
            ),
        }
    }
}

/// Why a launch stopped, at which step, and what it left.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
#[error("stopped at {step}: {source}; record: {record}{}{}", folder_words(.folder.as_ref()), capture_advice(.source, .record))]
pub struct LaunchError {
    /// The step that stopped.
    pub step: LaunchStep,
    /// What was left of the agent's record.
    pub record: RecordState,
    /// What this stop did with the run folder the mint made: `Some` when it removed it or
    /// tried to. `None` when it did not touch one: none was made, the mint's own stop cleaned
    /// its folder up, or the folder is kept, as after a failed wait or a stop that could not
    /// confirm the program's end.
    pub folder: Option<FolderLeft>,
    /// Why it stopped.
    pub source: LaunchFault,
    /// The record this launch took the name over from before it stopped;
    /// `None` when it took over none, or when the caller was told of it in
    /// [`Starting::took_over`] before the stop. That record stays ended: an end is final.
    pub took_over: Option<Box<TookOver>>,
}

/// The exit status of a launch stopped by anything but a terminal signal.
const STOPPED: u8 = 1;

impl LaunchError {
    /// The exit status a command whose launch stopped gives: 128 and the signal's number for a
    /// launch a terminal signal stopped, and 1 for every other stop.
    #[must_use]
    pub fn exit_status(&self) -> u8 {
        if let LaunchFault::Signalled { signal } = &self.source {
            return signal.exit_status();
        }
        STOPPED
    }

    /// The core's words for a launch that stopped because the given name is held, by another
    /// agent or on the board: the same words the stop shows for its cause. `None` for every
    /// other stop.
    #[must_use]
    pub fn name_taken(&self) -> Option<String> {
        match &self.source {
            LaunchFault::Draw(draw)
                if matches!(
                    **draw,
                    AgentStartError::NameTaken { .. }
                        | AgentStartError::NameHeldByAnotherType { .. }
                ) =>
            {
                Some(draw.to_string())
            }
            _ => None,
        }
    }

    /// The core's line for a launch that took a name over from a previous record and
    /// then stopped: that record stays ended, and the name is free when this launch left no
    /// record of its own that holds it and the board's check admitted the name. A stop at that
    /// check says nothing of the name, whatever fault the stop shows. `None` when it took over
    /// no name.
    #[must_use]
    pub fn took_over_line(&self) -> Option<String> {
        let TookOver {
            name,
            from,
            name_admitted,
        } = self.took_over.as_deref()?;
        let free = *name_admitted
            && matches!(
                self.record,
                RecordState::NoneSaved | RecordState::Removed | RecordState::MarkedEnded
            );
        Some(format!(
            "this launch took over the name {name} from agent record {from}, \
             before it stopped: that record is ended and stays ended, and its \
             conversation was lost.{}",
            if free {
                format!(" The name {name} is free now.")
            } else {
                String::new()
            }
        ))
    }

    /// This stop, carrying `took_over` when the launch took a name over before it.
    fn after(mut self, took_over: Option<TookOver>) -> Self {
        if let Some(took_over) = took_over {
            self.took_over = Some(Box::new(took_over));
        }
        self
    }
}

/// A confirmed stop alone is not proof the record released its name.
fn capture_advice(fault: &LaunchFault, record: &RecordState) -> &'static str {
    if matches!(fault, LaunchFault::CaptureChild { .. }) && *record == RecordState::Removed {
        "; the agent did not finish starting; the name is free; try launching again"
    } else {
        ""
    }
}

/// The folder part of a stop's words.
fn folder_words(folder: Option<&FolderLeft>) -> String {
    folder.map(|left| format!("; {left}")).unwrap_or_default()
}

/// Why a launch stopped.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LaunchFault {
    /// The start folder of a new start is not an absolute path in UTF-8.
    #[error("the start folder {folder:?} {why}")]
    StartFolder {
        /// The folder given.
        folder: PathBuf,
        /// What is wrong with it.
        why: &'static str,
    },
    /// The agent type gives no start line, or the values do not fill it.
    #[error("{}", chained(.0))]
    Line(Box<AgentTypeStartLineError>),
    /// A prompt was given, and the type's start profile has no place for one.
    #[error(
        "agent type {type_name:?}: its start profile has no place for a first prompt. Leave the \
         prompt out, or add a component with a {{prompt}} slot to the profile"
    )]
    NoPlaceForPrompt {
        /// The agent type's name.
        type_name: String,
    },
    /// The start line names no program.
    #[error("the start line names no program")]
    LineHasNoProgram,
    /// An extra word gives again a flag the agent type already fills on the line.
    #[error(transparent)]
    RepeatedFlag(#[from] RepeatedFlag),
    /// A before word is not `NAME=value`. Its text is not shown: it may hold a secret.
    #[error("a word before the program is not NAME=value")]
    BeforeWord,
    /// A before word uses `$HOME`, and no home folder was given.
    #[error("a word before the program uses $HOME, and no home folder was given: set HOME")]
    NoHome,
    /// The start profile the ask names is no profile name: it is empty or only blank signs.
    #[error("the start profile asked for has no name; give a stored start profile's name")]
    ProfileNameBlank,
    /// A change the ask makes to its start line is not written in its flag's form, or clashes
    /// with another change.
    #[error("this launch's change to its start line is refused: {0}")]
    Call(CallEditError),
    /// A save the ask makes of its edited call is not written in its flag's form.
    #[error("this launch's save is refused: {0}")]
    SaveAsk(CallSaveError),
    /// The edited call could not be saved as start rows; nothing of it was saved.
    #[error("{}", chained(.0))]
    Save(Box<AgentTypeStartLineError>),
    /// A save for the project of a saved start whose start folder Hylla made for it: that
    /// folder is its own project, which no later launch finds, so the rows would be lost.
    #[error(
        "the start folder {folder} is one Hylla made for this agent, so no later launch finds \
         rows saved for its project; give --user to save them in your own rows"
    )]
    SaveInMadeFolder {
        /// The start folder Hylla made.
        folder: String,
    },
    /// A save for the project of a start folder that is in no project: it is not there, or its
    /// real path is not UTF-8 text. The rows would land nowhere a later launch finds them.
    #[error(
        "the start folder {folder} is in no project, so no later launch finds rows saved for \
         its project; give --user to save them in your own rows"
    )]
    SaveInNoProject {
        /// The start folder of the launch.
        folder: String,
    },
    /// The launch's call could not be read from, or saved on, its record.
    #[error("the launch's call could not be kept on its record: {0}")]
    CallRecord(Box<SettingsError>),
    /// The place changes the saved agent's record keeps were counted against its start
    /// profile's places as they stood then, and those places, a component at one of them, or a
    /// component a kept `--use` or `--add` puts in, have changed since, so a kept change would
    /// now change another component or word.
    #[error(
        "agent {name}'s record keeps changes to places of its start profile, and the profile's \
         places, a component at one of them, or a component the changes put in changed since \
         they were kept; give the place changes again, or --reset-call to start from the type's \
         own line"
    )]
    KeptCallMoved {
        /// The saved agent's name.
        name: String,
    },
    /// The call the saved agent's record keeps cannot be read: a later build may have saved
    /// it with a change this build does not know.
    #[error(
        "the call agent {name}'s record keeps cannot be read: {}; give --reset-call to start \
         from the type's own line",
        chained(.cause)
    )]
    KeptCallUnread {
        /// The saved agent's name.
        name: String,
        /// Why the read failed.
        cause: Box<SettingsError>,
    },
    /// The call the saved agent's record keeps no longer makes a line that can start: a
    /// profile it names is gone, a name it unsets is no longer set, or a change it makes no
    /// longer fits.
    #[error(
        "the call agent {name}'s record keeps no longer fits its start profile: {fault}; give \
         the changes again, or --reset-call to start from the type's own line"
    )]
    KeptCallUnfit {
        /// The saved agent's name.
        name: String,
        /// Why the line was refused.
        fault: Box<LaunchFault>,
    },
    /// The program word was not found as an executable file on the search path.
    #[error(
        "no program {word:?} was found on the search path given. Install it, or put its folder \
         on PATH"
    )]
    ProgramNotFound {
        /// The program word.
        word: String,
    },
    /// The first wrapper word was not found as an executable file on the search path.
    #[error(
        "no wrapper {word:?} was found on your login shell's PATH; a PATH in the before text is \
         not searched. Install it, or put its folder on your login shell's PATH"
    )]
    WrapperNotFound {
        /// The first wrapper word.
        word: String,
    },
    /// The prompt file was refused or could not be taken.
    #[error(transparent)]
    PromptFile(#[from] PromptFileError),
    /// This process could not claim its place as a host of agents.
    #[error("this process could not claim its place as a host of agents: {}", chained(.0))]
    HostClaim(AgentHostError),
    /// The board sessions folder, where serves claim names, could not be made.
    #[error("the board sessions folder could not be made: {}", chained(.0))]
    SessionsFolder(std::io::Error),
    /// The new agent's name and short id were not drawn and saved.
    #[error("{}", chained(.0))]
    Draw(Box<AgentStartError>),
    /// The saved starting record could not be bound to this host.
    #[error("the saved agent record could not be bound to this host: {}", chained(.0))]
    BindSavedHost(Box<SettingsError>),
    /// A command typed in an old tab cannot start its replacement.
    #[error("the saved start belongs to a different terminal; nothing was started")]
    WrongTerminal,
    /// The saved record could not be read.
    #[error("the saved agent record could not be read: {}", chained(.0))]
    ReadSaved(Box<SettingsError>),
    /// The shipped agent types and start rows could not be seeded before a type was read.
    #[error("the settings store is not ready: {}", chained(.0))]
    NotReady(Box<ReadyError>),
    /// No starting, living or lost agent holds the name.
    #[error("no agent record holds the name {name:?}. Start the agent from its type")]
    NoSavedAgent {
        /// The name asked for.
        name: String,
    },
    /// Another launcher already claimed this start, even if its host has since died.
    #[error(
        "agent {name} has a start that bound its host and stored no program identity. Its program may still run. If the launcher died, use another name until the next boot"
    )]
    AlreadyBound {
        /// The held name.
        name: String,
    },
    /// The record that holds the name is not starting, so its launch is over or under way.
    #[error("agent {name} is {}, not starting, so it is not launched again", .state.as_str())]
    NotStarting {
        /// The name asked for.
        name: String,
        /// The state the record was found in.
        state: AgentState,
    },
    /// A take-over of a name from a record of an earlier boot was refused before that record
    /// was ended: the start folder the record keeps is missing, is not a folder, cannot be
    /// entered, or could not be checked, so the new agent could not start there.
    #[error(transparent)]
    KeptStartFolder(Box<KeptStartFolderError>),
    /// The board entry was not minted.
    #[error("{}", chained(.0))]
    Mint(Box<MintSavedError>),
    /// A path the fill needs is not UTF-8 text.
    #[error("the {what} is not UTF-8 text")]
    NotText {
        /// Which path.
        what: &'static str,
    },
    /// The streams that take in the terminal's signals could not be made.
    #[error("the streams that take in the terminal's signals could not be made: {}", chained(.0))]
    Signals(std::io::Error),
    /// A terminal signal arrived before the program started, so the launch stopped and started
    /// nothing.
    #[error("{signal} before the program started, so nothing was started")]
    Signalled {
        /// The signal that arrived first.
        signal: StopSignal,
    },
    /// The program did not start.
    #[error("the program {program:?} did not start: {}", chained(.cause))]
    Spawn {
        /// The program's absolute path.
        program: PathBuf,
        /// The start's own fault.
        cause: std::io::Error,
    },
    /// The child was spawned but its kernel identity could not be captured.
    #[error(
        "could not capture the child process identity ({cause}), so its program was asked to stop, and {stop}"
    )]
    CaptureChild {
        /// Why the pid and start stamp could not be read.
        cause: std::io::Error,
        /// What the stop saw.
        stop: ChildStop,
    },
    /// The record could not be marked living, so the program was asked to stop.
    #[error(
        "the agent could not be marked living ({}), so its program was asked to stop, and {stop}",
        chained(.cause)
    )]
    Bind {
        /// Why the record could not be marked living.
        cause: Box<SettingsError>,
        /// What the stop saw.
        stop: ChildStop,
    },
    /// The wait for the program failed. The program was sent no signal: a failed wait does not
    /// show that the process is still this launch's.
    #[error(
        "the wait for the program failed ({}); no signal was sent to it, since a failed wait \
         does not show the process is still this launch's, so its end is not known",
        chained(.cause)
    )]
    Wait {
        /// Why the wait failed.
        cause: std::io::Error,
    },
    /// The task that owns the started program ended before it answered, as when the runtime
    /// shuts down. The program's end and the record's state are not known.
    #[error(
        "the task that owns the program ended before it answered, so the program's end and its \
         record's state are not known"
    )]
    OwnerLost,
}

/// Why a take-over refused the start folder a record of an earlier boot keeps: it names the
/// folder, what is wrong with it, and what a person can do.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
#[error(
    "the start folder {folder} that agent {name}'s record keeps {why}, so the name {name} is not \
     taken back and that record is left as it was. {}, or start the name anew from another \
     folder: hylla launch {type_name} --name={name}",
    .why.advice()
)]
pub struct KeptStartFolderError {
    /// The name the record holds.
    pub name: String,
    /// The record's agent type.
    pub type_name: String,
    /// The start folder the record keeps.
    pub folder: String,
    /// What is wrong with it.
    pub why: KeptStartFolderFault,
}

/// What is wrong with the start folder a record of an earlier boot keeps.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KeptStartFolderFault {
    /// Nothing is at the path.
    #[error("does not exist")]
    Missing,
    /// Something other than a folder is at the path.
    #[error("is not a folder")]
    NotAFolder,
    /// The path could not be read: the folder or one above it cannot be searched, a loop of
    /// links, or a disk fault. The folder may well be there. It also covers a folder that is
    /// there but cannot be entered (no search permission).
    #[error("could not be checked ({0})")]
    Unchecked(#[source] std::io::Error),
}

impl KeptStartFolderFault {
    /// What a person can do before running the same command again. A folder that could not
    /// be checked may be there, so restoring it would not help.
    fn advice(&self) -> &'static str {
        match self {
            Self::Missing | Self::NotAFolder => "Restore the folder and run the same command again",
            Self::Unchecked(_) => "Fix the cause in brackets and run the same command again",
        }
    }
}

/// Why a prompt file was not taken. It names the path and the reason, never the contents.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
#[error("the prompt file {path:?} {why}")]
pub struct PromptFileError {
    /// The path given.
    pub path: PathBuf,
    /// What is wrong.
    pub why: PromptFileFault,
}

/// What is wrong with a prompt file.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PromptFileFault {
    /// The path is not absolute.
    #[error("is not an absolute path")]
    NotAbsolute,
    /// No file is at the path.
    #[error("does not exist")]
    Missing,
    /// The path is not a regular file: a link, a folder or another kind.
    #[error("is not a regular file")]
    NotAFile,
    /// The data folder's owner could not be read.
    #[error("could not be checked, since the data folder's owner could not be read ({0})")]
    OwnerUnknown(#[source] std::io::Error),
    /// The file's owner is not the data folder's owner.
    #[error("is not owned by the user who owns the data folder")]
    NotYours,
    /// Its group or others may read, write or run it.
    #[error("is open to others: give it mode 600")]
    OpenToOthers,
    /// It has a second name, a hard link, so its removal would leave its text on disk.
    #[error("has more than one name (a hard link): give it one name only")]
    Linked,
    /// The file changed between its check and its open.
    #[error("changed while it was opened")]
    Changed,
    /// The file could not be read.
    #[error("could not be read ({0})")]
    Read(#[source] std::io::Error),
    /// The file is not UTF-8 text.
    #[error("is not UTF-8 text")]
    NotText,
    /// The file holds more bytes than one value of a start line may hold.
    #[error(
        "holds more than {} bytes, the most one value of a start line may hold",
        VALUE_LIMIT
    )]
    TooLarge,
    /// The file was read and could not be removed, so the prompt is not used.
    #[error("was read, but could not be removed ({0})")]
    NotRemoved(#[source] std::io::Error),
}

/// The program and its arguments and variables, as the child is started with them.
pub struct ChildSpec {
    /// The wrapper words that stand before the program word, in order. When there is one, the
    /// first is the file the child starts, and it is handed [`Self::handed_on`] first.
    pub wrappers: Vec<String>,
    /// The program word: the first word of the line after the before text and the wrappers.
    pub program: String,
    /// Every word after the program word, with the caller's extra words in their place.
    pub args: Vec<String>,
    /// The variables set on the child, in order: the before words, then the agent's name and
    /// type.
    pub envs: Vec<(String, OsString)>,
}

/// Shows the program, the count of arguments and the variable names, never a value: an
/// argument may hold the prompt, and a variable a secret.
impl std::fmt::Debug for ChildSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.envs.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("ChildSpec")
            .field("wrappers", &self.wrappers)
            .field("program", &self.program)
            .field("args", &format_args!("<{} words>", self.args.len()))
            .field("envs", &names)
            .finish()
    }
}

impl ChildSpec {
    /// The words the first wrapper is handed before [`Self::args`]: the later wrapper words and
    /// the program word, as stored. Empty when the line has no wrapper: the program itself starts.
    #[must_use]
    pub fn handed_on(&self) -> Vec<String> {
        if self.wrappers.is_empty() {
            return Vec::new();
        }
        let later = self.wrappers.iter().skip(1).cloned();
        later.chain(std::iter::once(self.program.clone())).collect()
    }
}

/// The child that the filled `line` starts for the agent `agent_name`.
///
/// The first [`AgentTypeStartLine::wrappers`] words after the before text are the wrapper
/// words, and the next word is the program word. Each before word is split on
/// `' '` and then on its first `=`; a value's leading `$HOME` is `home`. The caller's
/// `extra` words go at the line's `extra_at`, or at the end when it is `None`, so the prompt
/// keeps its place. [`AGENT_NAME_VAR`] and [`AGENT_TYPE_VAR`] are set last, from the agent's
/// name and the line's type; a before word that sets either is left out, so each is set once.
/// An extra word that gives a flag the line already holds and that the type fills, such as
/// `--model`, is refused, so the type's model is the one the program reads.
///
/// # Errors
/// [`LaunchFault::LineHasNoProgram`] when the line has no program word after its before text
/// and its wrappers;
/// [`LaunchFault::RepeatedFlag`] when an extra word gives such a flag again;
/// [`LaunchFault::BeforeWord`] when a before word is not `NAME=value`;
/// [`LaunchFault::NoHome`] when a before word uses `$HOME` and `home` is `None` or empty.
pub fn child_spec(
    line: &AgentTypeStartLine,
    extra: &[String],
    home: Option<&Path>,
    agent_name: &str,
) -> Result<ChildSpec, LaunchFault> {
    let start = line
        .words
        .iter()
        .position(|word| matches!(word.source, LineSource::Component(_)))
        .ok_or(LaunchFault::LineHasNoProgram)?;
    let (before, rest) = line.words.split_at(start);
    let (wrappers, rest) = rest
        .split_at_checked(line.wrappers)
        .ok_or(LaunchFault::LineHasNoProgram)?;
    let Some((program, after)) = rest.split_first() else {
        return Err(LaunchFault::LineHasNoProgram);
    };
    // The program word's index in the line, from which `extra_at` is read into `args`.
    let at = start + wrappers.len();
    let mut args: Vec<String> = after.iter().map(|word| word.text.clone()).collect();
    check_extra_words(&program.text, &args, extra)?;
    let place = line
        .extra_at
        .map_or(args.len(), |extra_at| extra_at.saturating_sub(at + 1))
        .min(args.len());
    args.splice(place..place, extra.iter().cloned());
    let mut envs = Vec::new();
    for word in before
        .iter()
        .filter(|word| word.source == LineSource::Before)
    {
        for pair in word.text.split(' ').filter(|pair| !pair.is_empty()) {
            let (name, value) = pair.split_once('=').ok_or(LaunchFault::BeforeWord)?;
            if name == AGENT_NAME_VAR || name == AGENT_TYPE_VAR {
                continue;
            }
            envs.push((name.to_owned(), with_home(value, home)?));
        }
    }
    envs.push((AGENT_NAME_VAR.to_owned(), OsString::from(agent_name)));
    let type_name = line.agent_type.declaration.name.as_str();
    envs.push((AGENT_TYPE_VAR.to_owned(), OsString::from(type_name)));
    Ok(ChildSpec {
        wrappers: wrappers.iter().map(|word| word.text.clone()).collect(),
        program: program.text.clone(),
        args,
        envs,
    })
}

/// `value` with a leading `$HOME`, alone or before a `/`, made `home`. A value that uses
/// `$HOME` is refused when no home folder is given, or an empty one.
fn with_home(value: &str, home: Option<&Path>) -> Result<OsString, LaunchFault> {
    match value.strip_prefix(HOME_PREFIX) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let Some(home) = home.filter(|home| !home.as_os_str().is_empty()) else {
                return Err(LaunchFault::NoHome);
            };
            let mut resolved = home.as_os_str().to_owned();
            resolved.push(rest);
            Ok(resolved)
        }
        _ => Ok(OsString::from(value)),
    }
}

/// The absolute path of the executable file `word` names on `search_path`, a list in the form
/// of `PATH`; `None` when no folder of it holds one.
///
/// Only absolute folders are searched, in order. A word that holds a `/` is no program word
/// and finds nothing.
#[must_use]
pub(crate) fn find_program(word: &str, search_path: Option<&OsStr>) -> Option<PathBuf> {
    if word.is_empty() || word.contains('/') {
        return None;
    }
    std::env::split_paths(search_path?)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(word))
        .find(|candidate| executable_file(candidate))
}

/// Whether `path` is a regular file, after links, that someone may run.
fn executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// The file the child starts, found on the caller's `search_path`: `spec`'s first wrapper word
/// when it has one, else its program word. A word behind a wrapper is not looked for: the
/// wrapper runs it by its own means. A before word never changes the file, whatever `PATH` it
/// sets on the child.
fn program_path(spec: &ChildSpec, search_path: Option<&OsStr>) -> Result<PathBuf, LaunchFault> {
    if let Some(wrapper) = spec.wrappers.first() {
        return find_program(wrapper, search_path).ok_or_else(|| LaunchFault::WrapperNotFound {
            word: wrapper.clone(),
        });
    }
    find_program(&spec.program, search_path).ok_or_else(|| LaunchFault::ProgramNotFound {
        word: spec.program.clone(),
    })
}

/// Reads the prompt file at `path` whole as UTF-8 text, then removes it.
///
/// The file must be a regular file, not a link, with one name only, owned by the owner of
/// `owner_of`, and closed to group and others: its mode bits for them are zero. It is checked
/// before it is opened and again on the open handle. It may hold at most [`VALUE_LIMIT`] bytes,
/// the most one value of a start line may hold. A refused file is left where it is.
///
/// # Errors
/// [`PromptFileError`], naming the path and the reason, never the contents:
/// [`PromptFileFault::NotAbsolute`], [`PromptFileFault::Missing`],
/// [`PromptFileFault::NotAFile`], [`PromptFileFault::OwnerUnknown`],
/// [`PromptFileFault::NotYours`], [`PromptFileFault::OpenToOthers`],
/// [`PromptFileFault::Linked`], [`PromptFileFault::Changed`], [`PromptFileFault::Read`],
/// [`PromptFileFault::TooLarge`], [`PromptFileFault::NotText`], or
/// [`PromptFileFault::NotRemoved`] when it was read and could not be removed.
pub(crate) fn take_prompt_file(path: &Path, owner_of: &Path) -> Result<String, PromptFileError> {
    use std::io::Read as _;
    use std::os::unix::fs::MetadataExt as _;

    let fail = |why| PromptFileError {
        path: path.to_path_buf(),
        why,
    };
    if !path.is_absolute() {
        return Err(fail(PromptFileFault::NotAbsolute));
    }
    let owner = std::fs::metadata(owner_of)
        .map_err(|err| fail(PromptFileFault::OwnerUnknown(err)))?
        .uid();
    let seen = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(fail(PromptFileFault::Missing));
        }
        Err(err) => return Err(fail(PromptFileFault::Read(err))),
    };
    private_file(&seen, owner).map_err(fail)?;
    let file = open_prompt(path).map_err(|err| {
        fail(if err.raw_os_error() == Some(libc::ELOOP) {
            PromptFileFault::Changed
        } else {
            PromptFileFault::Read(err)
        })
    })?;
    let opened = file
        .metadata()
        .map_err(|err| fail(PromptFileFault::Read(err)))?;
    if (opened.dev(), opened.ino()) != (seen.dev(), seen.ino()) {
        return Err(fail(PromptFileFault::Changed));
    }
    private_file(&opened, owner).map_err(fail)?;
    let limit = VALUE_LIMIT as u64;
    if opened.len() > limit {
        return Err(fail(PromptFileFault::TooLarge));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| fail(PromptFileFault::Read(err)))?;
    if bytes.len() as u64 > limit {
        return Err(fail(PromptFileFault::TooLarge));
    }
    let text = String::from_utf8(bytes).map_err(|_| fail(PromptFileFault::NotText))?;
    std::fs::remove_file(path).map_err(|err| fail(PromptFileFault::NotRemoved(err)))?;
    Ok(text)
}

/// Opens the prompt file at `path` for reading.
fn open_prompt(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    // O_NOFOLLOW refuses a link swapped in after the check; O_NONBLOCK keeps a swapped-in pipe
    // from holding the open until a writer comes.
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

/// Refuses a file that is not regular, not `owner`'s, open to group or others, or with a
/// second name.
fn private_file(meta: &std::fs::Metadata, owner: u32) -> Result<(), PromptFileFault> {
    use std::os::unix::fs::MetadataExt as _;
    if !meta.file_type().is_file() {
        return Err(PromptFileFault::NotAFile);
    }
    if meta.uid() != owner {
        return Err(PromptFileFault::NotYours);
    }
    if meta.mode() & 0o077 != 0 {
        return Err(PromptFileFault::OpenToOthers);
    }
    if meta.nlink() != 1 {
        return Err(PromptFileFault::Linked);
    }
    Ok(())
}

/// The prompt as text: the text given, or the file read and removed. The data root's owner is
/// the owner a prompt file must have.
fn prompt_text(prompt: Option<PromptFrom>, dirs: &DataDirs) -> Result<Option<String>, LaunchFault> {
    match prompt {
        None => Ok(None),
        Some(PromptFrom::Text(text)) => Ok(Some(text)),
        Some(PromptFrom::File(path)) => take_prompt_file(&path, dirs.root.path.as_std_path())
            .map(Some)
            .map_err(LaunchFault::from),
    }
}

/// The text a preview fills the prompt slot with: the prompt given, or a stand-in for a file.
fn preview_prompt(prompt: Option<&PromptFrom>) -> Option<&str> {
    match prompt? {
        PromptFrom::Text(text) => Some(text),
        PromptFrom::File(_) => Some(PROMPT_STAND_IN),
    }
}

/// The values one fill takes.
struct Facts<'a> {
    name: &'a str,
    id: &'a str,
    start_folder: &'a str,
    working_folder: Option<&'a str>,
    board_config: Option<&'a str>,
    prompt: Option<&'a str>,
    /// The launch's own call.
    call: &'a LaunchCall,
}

/// The start line of the agent type `key` filled with `facts`, from the profile the facts' call
/// asks for or the type's own, with the call's changes. A prompt given to a line with no place
/// for one is refused.
async fn filled(
    settings: &SettingsDb,
    key: AgentTypeKey<'_>,
    facts: &Facts<'_>,
) -> Result<AgentTypeStartLine, LaunchFault> {
    let values = Values {
        name: Some(facts.name),
        id: Some(facts.id),
        start_folder: Some(facts.start_folder),
        working_folder: facts.working_folder,
        board_config: facts.board_config,
        prompt: facts.prompt,
        ..Values::default()
    };
    let profile = facts
        .call
        .profile
        .as_deref()
        .map(|raw| ProfileName::parse(raw).map_err(|_| LaunchFault::ProfileNameBlank))
        .transpose()?;
    let edits = facts.call.edits().map_err(LaunchFault::Call)?;
    let scope = start_scope(facts.start_folder);
    let line = settings
        .agent_type_start_line_in(&scope, key, &values, profile.as_ref(), &edits)
        .await
        .map_err(|err| LaunchFault::Line(Box::new(err)))?;
    if facts.prompt.is_some() && !line.has_prompt_place {
        return Err(LaunchFault::NoPlaceForPrompt {
            type_name: line.agent_type.declaration.name,
        });
    }
    Ok(line)
}

/// Where a launch in `start_folder` reads its start rows: the project whose root holds that
/// folder, before the user's own rows. The root is the nearest folder at or above it that holds
/// `.git`, else the folder itself. A git repository is one project for its main checkout and
/// every linked worktree, so a root holding `.git` is keyed by the real path of the
/// repository's common git folder (`common_git_folder`); a root outside git is keyed by its
/// own real path. A folder that is not there, or whose key is not UTF-8, is in no project: the
/// launch reads the user's rows alone, its preview says so, and a save for its project is
/// refused ([`LaunchFault::SaveInNoProject`]).
///
/// The project's repository file is not read. Its rows would choose the program and the before
/// text a launch runs from what a cloned repository holds, so they wait for a trust step the
/// developer rules on.
#[must_use]
pub fn start_scope(start_folder: &str) -> StartScope {
    let Ok((root, _)) = hylla_work::new_file::project_root(Path::new(start_folder)) else {
        return StartScope::user();
    };
    let key = common_git_folder(&root).unwrap_or(root);
    let Some(key) = key.to_str() else {
        return StartScope::user();
    };
    StartScope::project(key.to_owned(), RepoRows::default())
}

/// The real path of the common git folder of the repository whose root folder `root` holds
/// `.git`, read from files alone: `.git` itself when it is a folder; else the folder its
/// `gitdir:` line names, relative to `root` or absolute, and then the folder that folder's
/// `commondir` file names, relative to it or absolute, when it has that file. The main
/// checkout and each linked worktree of one repository give the same folder. `None` when
/// `root` holds no `.git` or a step does not read (unreadable, malformed, not UTF-8, a
/// folder that is not there): the caller keys the root by itself, so a launch never fails for
/// it.
fn common_git_folder(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    let git = if std::fs::metadata(&dot_git).ok()?.is_dir() {
        dot_git
    } else {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let named = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        if named.is_empty() {
            return None;
        }
        root.join(named)
    };
    let common = match std::fs::read_to_string(git.join("commondir")) {
        Ok(text) => {
            let named = text.trim_end();
            if named.is_empty() {
                return None;
            }
            git.join(named)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => git,
        Err(_) => return None,
    };
    let real = std::fs::canonicalize(common).ok()?;
    real.is_dir().then_some(real)
}

/// The start folder of a new start as text: it must be absolute and UTF-8.
fn folder_text(folder: &Path) -> Result<&str, LaunchFault> {
    let refuse = |why| LaunchFault::StartFolder {
        folder: folder.to_path_buf(),
        why,
    };
    if !folder.is_absolute() {
        return Err(refuse("is not an absolute path"));
    }
    folder.to_str().ok_or_else(|| refuse("is not UTF-8 text"))
}

/// Checks the name a person gave a new start, when one was given.
///
/// # Errors
/// [`LaunchFault::Draw`] with [`AgentStartError::GivenNameInvalid`] when it is not a board
/// name, or [`AgentStartError::GivenNameHyphen`] when it starts with a hyphen.
fn check_given(agent_name: Option<&str>) -> Result<(), LaunchFault> {
    agent_name.map_or(Ok(()), |name| {
        given_name_valid(name).map_err(|err| LaunchFault::Draw(Box::new(err)))
    })
}

/// The line a new start of the type `type_name` makes in `start_folder`, with stand-ins for
/// what the save makes. A given `agent_name` fills the name's slot; with none, a stand-in does.
async fn type_line(
    settings: &SettingsDb,
    prompt: Option<&PromptFrom>,
    type_name: &str,
    start_folder: &str,
    agent_name: Option<&str>,
    call: &LaunchCall,
) -> Result<AgentTypeStartLine, LaunchFault> {
    let facts = Facts {
        name: agent_name.unwrap_or(NAME_STAND_IN),
        id: ID_STAND_IN,
        start_folder,
        working_folder: None,
        board_config: Some(BOARD_CONFIG_STAND_IN),
        prompt: preview_prompt(prompt),
        call,
    };
    filled(settings, AgentTypeKey::Name(type_name), &facts).await
}

/// The line the saved `record` makes with `saved`'s call, with a stand-in for the board entry.
/// When the call's place changes are the ones the record keeps, the profile's places must be
/// the ones they were counted against. When the call uses any part the record keeps, a line it
/// cannot make is the kept call's fault, so the start leaves the record for `--reset-call`.
async fn saved_line(
    settings: &SettingsDb,
    prompt: Option<&PromptFrom>,
    record: &AgentRecord,
    saved: &SavedCall,
) -> Result<AgentTypeStartLine, LaunchFault> {
    saved_line_with_id(
        settings,
        prompt,
        record,
        saved,
        record.agent.short_id.as_str(),
    )
    .await
}

/// [`saved_line`] with `id` in the short id's slot: a take-over's preview shows the stand-in
/// there, since the launch makes a new short id.
async fn saved_line_with_id(
    settings: &SettingsDb,
    prompt: Option<&PromptFrom>,
    record: &AgentRecord,
    saved: &SavedCall,
    id: &str,
) -> Result<AgentTypeStartLine, LaunchFault> {
    let agent = &record.agent;
    let facts = Facts {
        name: &agent.name,
        id,
        start_folder: agent.start_folder.as_str(),
        working_folder: agent.working_folder.as_ref().map(AsRef::<str>::as_ref),
        board_config: Some(BOARD_CONFIG_STAND_IN),
        prompt: preview_prompt(prompt),
        call: &saved.call,
    };
    match filled(settings, AgentTypeKey::Id(&agent.type_id), &facts).await {
        Ok(line) => match &saved.kept_places {
            Some(kept) if kept.as_ref() != Some(&line.layout) => Err(LaunchFault::KeptCallMoved {
                name: agent.name.clone(),
            }),
            _ => Ok(line),
        },
        Err(
            fault @ (LaunchFault::Line(_)
            | LaunchFault::NoPlaceForPrompt { .. }
            | LaunchFault::Call(_)
            | LaunchFault::ProfileNameBlank),
        ) if saved.uses_kept => Err(LaunchFault::KeptCallUnfit {
            name: agent.name.clone(),
            fault: Box::new(fault),
        }),
        Err(fault) => Err(fault),
    }
}

/// The call a saved start uses, and what its kept place changes were counted against.
struct SavedCall {
    /// The ask's call laid over the record's, as [`LaunchCall::over`] lays it.
    call: LaunchCall,
    /// `Some` when the call's place changes are the ones the record keeps: the layout the
    /// record kept with them, `None` inside when it kept none.
    kept_places: Option<Option<CallLayout>>,
    /// Whether the call holds any part the record keeps that the ask did not give.
    uses_kept: bool,
}

/// The call a saved start of `record` uses: the ask's own laid over the one the record keeps.
/// With a reset the record's call is not read, so a kept call that does not read cannot stop
/// the start.
async fn saved_call(
    settings: &SettingsDb,
    asked: &LaunchCall,
    record: &AgentRecord,
) -> Result<SavedCall, LaunchFault> {
    if asked.reset {
        return Ok(SavedCall {
            call: asked.over(&LaunchCall::default()),
            kept_places: None,
            uses_kept: false,
        });
    }
    let kept = settings
        .agent_record_launch_call(&record.agent.short_id)
        .await
        .map_err(|err| LaunchFault::KeptCallUnread {
            name: record.agent.name.clone(),
            cause: Box::new(err),
        })?;
    let call = asked.over(&kept.call);
    let kept_places = (!asked.changes_places() && call.changes_places()).then_some(kept.layout);
    let uses_kept = call != asked.over(&LaunchCall::default());
    Ok(SavedCall {
        call,
        kept_places,
        uses_kept,
    })
}

/// A stop at `step` that left `record` and made no run folder.
fn stop(step: LaunchStep, record: RecordState, source: LaunchFault) -> LaunchError {
    LaunchError {
        step,
        record,
        folder: None,
        source,
        took_over: None,
    }
}

/// The record that holds `name`, in any state. A read that fails, or no record, stops the
/// launch and leaves the record as found.
async fn record_holding(settings: &SettingsDb, name: &str) -> Result<AgentRecord, LaunchError> {
    let found = settings
        .agent_record_holding_name(name)
        .await
        .map_err(|err| as_found(LaunchFault::ReadSaved(Box::new(err))))?;
    found.ok_or_else(|| {
        as_found(LaunchFault::NoSavedAgent {
            name: name.to_owned(),
        })
    })
}

/// Only an unclaimed start may be handed off. A dead host may have left a live child.
fn starting_only(record: AgentRecord, name: &str) -> Result<AgentRecord, LaunchError> {
    if record.state != AgentState::Starting {
        return Err(as_found(LaunchFault::NotStarting {
            name: name.to_owned(),
            state: record.state,
        }));
    }
    if record.agent.host.is_some() {
        return Err(as_found(LaunchFault::AlreadyBound {
            name: name.to_owned(),
        }));
    }
    Ok(record)
}

/// What a stop before any record is read leaves of the record `who` names.
fn untouched(who: &LaunchWho) -> RecordState {
    match who {
        LaunchWho::Type { .. } => RecordState::NoneSaved,
        LaunchWho::Saved { .. } => RecordState::LeftAsFound,
    }
}

/// Seeds the shipped agent types and start rows before a launch, a preview or a save reads a
/// type. A failed seed stops it before anything is read, with every record as found.
async fn ready_for(settings: &SettingsDb, who: &LaunchWho) -> Result<(), LaunchError> {
    settings_ready(settings)
        .await
        .map(|_ready| ())
        .map_err(|err| {
            let fault = LaunchFault::NotReady(Box::new(err));
            stop(LaunchStep::ShippedRows, untouched(who), fault)
        })
}

/// A stop at the record step that left the record as found.
fn as_found(fault: LaunchFault) -> LaunchError {
    stop(LaunchStep::Record, RecordState::LeftAsFound, fault)
}

// The environment identifies a tab, not a secret: deliberate local forgery is out of scope.
// The generated prompt path also identifies a delayed tab command when a shell launch
// (which stores no terminal) now holds the name, or the shell stripped the environment.
fn check_terminal(
    dirs: &DataDirs,
    terminal: Option<&str>,
    prompt: Option<&PromptFrom>,
    exported: Option<&str>,
) -> Result<(), LaunchError> {
    let typed = match prompt {
        Some(PromptFrom::File(path)) => path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("hylla-prompt-"))
            .and_then(|n| n.strip_suffix(".txt"))
            .filter(|s| hylla_sessions::terminals::id_of(s).is_some()),
        _ => None,
    };
    let wrong = || as_found(LaunchFault::WrongTerminal);
    if typed.is_some() && typed != terminal {
        return Err(wrong());
    }
    if let Some(session) = terminal {
        let id = hylla_sessions::terminals::id_of(session).ok_or_else(wrong)?;
        let expected = hylla_sessions::ids::IdFile::at(dirs.root.path.as_std_path())
            .identity(id)
            .map_err(|_| wrong())?;
        if exported != Some(expected.as_str()) {
            return Err(wrong());
        }
    }
    Ok(())
}

/// The record a saved start of a name starts from.
enum SavedFound {
    /// The starting record that holds the name, started as it is.
    Starting(AgentRecord),
    /// The record that holds the name is of an earlier boot of this machine, as the take-over
    /// of a given name proves it, in any state that holds a name. A new agent starts under its
    /// name, and the save of its record ends this one.
    OfAnEarlierBoot(AgentRecord),
}

/// The record that holds `name`, and how a saved start uses it: a record proven of an earlier
/// boot of this machine, with `hosts` the agent hosts folder, is taken over whatever its
/// state; any other record must be starting and unclaimed. Every stop leaves the record as found.
async fn saved_found(
    settings: &SettingsDb,
    hosts: &Path,
    name: &str,
) -> Result<SavedFound, LaunchError> {
    let record = record_holding(settings, name).await?;
    let earlier = settings
        .agent_record_name_held_from_an_earlier_boot(name, hosts)
        .await
        .map_err(|err| as_found(LaunchFault::ReadSaved(Box::new(err))))?;
    if earlier.as_ref() == Some(&record.agent.short_id) {
        return Ok(SavedFound::OfAnEarlierBoot(record));
    }
    starting_only(record, name).map(SavedFound::Starting)
}

/// Checks that the start folder `record` keeps is there, is a folder and can be entered, before
/// a take-over of its name ends it: a launch that cannot start there would end the record for
/// nothing.
/// `type_name` is the record's type, for the way out the refusal names.
///
/// # Errors
/// [`LaunchFault::KeptStartFolder`] when the folder is missing, is not a folder, or cannot be
/// entered or checked.
fn kept_start_folder(record: &AgentRecord, type_name: &str) -> Result<(), LaunchFault> {
    let folder = record.agent.start_folder.as_str();
    let why = match std::fs::metadata(folder) {
        // The path through the folder needs search permission on it, as the start's change of
        // folder does.
        Ok(meta) if meta.is_dir() => match std::fs::metadata(Path::new(folder).join(".")) {
            Ok(_) => return Ok(()),
            Err(err) => KeptStartFolderFault::Unchecked(err),
        },
        Ok(_) => KeptStartFolderFault::NotAFolder,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => KeptStartFolderFault::Missing,
        Err(err) => KeptStartFolderFault::Unchecked(err),
    };
    Err(LaunchFault::KeptStartFolder(Box::new(
        KeptStartFolderError {
            name: record.agent.name.clone(),
            type_name: type_name.to_owned(),
            folder: folder.to_owned(),
            why,
        },
    )))
}

/// The preview of a filled `line` and its `program`. A `new_start` makes the short id at the
/// save, and the name too unless `given_name` gives it; a saved start that `takes_back` a name
/// makes the short id too; the board entry is made when the line has its slot.
fn preview_of(
    line: AgentTypeStartLine,
    new_start: bool,
    given_name: Option<&str>,
    prompt: Option<&PromptFrom>,
    program: PreviewProgram,
    takes_back: Option<TakeBack>,
) -> LaunchPreview {
    let mut made: Vec<(&'static str, &'static str)> = Vec::new();
    if new_start && given_name.is_none() {
        made.push(("name", NAME_STAND_IN));
    }
    if new_start || takes_back.is_some() {
        made.push(("id", ID_STAND_IN));
    }
    if line.uses_board_config {
        made.push(("board_config", BOARD_CONFIG_STAND_IN));
    }
    let prompt_from_file = match prompt {
        Some(PromptFrom::File(path)) => Some(path.clone()),
        Some(PromptFrom::Text(_)) | None => None,
    };
    let prompt_at = prompt_index(&line.words, line.extra_at);
    // The prompt is the caller's text and may hold anything, and the before text takes no slot.
    let made_at = line
        .words
        .iter()
        .enumerate()
        .filter(|(at, word)| {
            Some(*at) != prompt_at
                && matches!(word.source, LineSource::Component(_))
                && made
                    .iter()
                    .any(|(_, stand_in)| word.text.contains(stand_in))
        })
        .map(|(at, _)| at)
        .collect();
    let made_at_save = made.iter().map(|(slot, _)| *slot).collect();
    let row = line.agent_type;
    let declared = row.declaration;
    LaunchPreview {
        type_id: row.id,
        type_name: declared.name,
        naming_rule: declared.naming_rule,
        profile: line.profile.as_str().to_owned(),
        profile_home: line.profile_home,
        type_profile: line
            .type_profile
            .map(|(name, _)| name.as_str().to_owned())
            .unwrap_or_default(),
        component_homes: line.component_homes,
        project: line.project,
        repo_file: line.repo_file,
        words: line.words,
        taken_out: line.taken_out,
        rows: line.rows,
        extra_row: line.extra_row,
        wrappers: line.wrappers,
        extra_at: line.extra_at,
        has_prompt_place: line.has_prompt_place,
        prompt_at,
        made_at_save,
        made_at,
        prompt_from_file,
        program,
        given_name: given_name.map(str::to_owned),
        takes_back,
    }
}

/// What a preview of the filled `line` shows for its program: the file the launch `ask`
/// would start, with the words it hands that file when it is a wrapper, or the core's words
/// for why none would start.
///
/// # Errors
/// [`LaunchFault::RepeatedFlag`] when an extra word of the `ask` gives again a flag the line
/// already fills: the launch refuses it as the caller's own fault, so the preview does too.
fn preview_program(
    line: &AgentTypeStartLine,
    ask: &LaunchAsk,
) -> Result<PreviewProgram, LaunchFault> {
    let extra = &ask.extra;
    let found = line_program(line, extra, ask.home.as_deref(), ask.search_path.as_deref());
    Ok(match found {
        Ok((spec, wrapper)) if !spec.wrappers.is_empty() => PreviewProgram::Wrapped {
            wrapper,
            hands_on: spec.handed_on(),
        },
        Ok((_spec, path)) => PreviewProgram::Found(path),
        Err((_step, LaunchFault::RepeatedFlag(repeated))) => {
            return Err(LaunchFault::RepeatedFlag(repeated));
        }
        Err((_step, fault)) => PreviewProgram::NoProgram(fault.to_string()),
    })
}

/// The child the filled `line` makes, with the caller's `extra` words and `home` folder, and
/// the file it starts, found on `search_path` as [`program_path`] finds it.
///
/// # Errors
/// At [`LaunchStep::Line`] every fault [`child_spec`] gives; at [`LaunchStep::Program`]
/// [`LaunchFault::ProgramNotFound`] or [`LaunchFault::WrapperNotFound`].
fn line_program(
    line: &AgentTypeStartLine,
    extra: &[String],
    home: Option<&Path>,
    search_path: Option<&OsStr>,
) -> Result<(ChildSpec, PathBuf), (LaunchStep, LaunchFault)> {
    let spec =
        child_spec(line, extra, home, NAME_STAND_IN).map_err(|fault| (LaunchStep::Line, fault))?;
    let path = program_path(&spec, search_path).map_err(|fault| (LaunchStep::Program, fault))?;
    Ok((spec, path))
}

/// The literal word that ends a program's flags, so every word after it is plain text.
const SEPARATOR: &str = "--";

/// The index in `words` of the word that holds the prompt, read from `extra_at`: the first word
/// of what guards the prompt. The start line's rules leave three cases:
/// - the guard is the literal `--`, and the prompt is read as the word right after it;
/// - the guard is a flag that takes one value: a literal flag with no `=`, then its value, then
///   the prompt;
/// - there is no guard, and the word is the prompt itself. An unguarded prompt word that starts
///   with `-` is refused unless it is a `--name=` word, so it is never taken for a flag.
///
/// `None` when no word holds the prompt.
fn prompt_index(words: &[LineWord], extra_at: Option<usize>) -> Option<usize> {
    let at = extra_at?;
    let guard = words.get(at)?.text.as_str();
    let prompt_at = if guard == SEPARATOR {
        at + 1
    } else if guard.starts_with(SEPARATOR) && !guard.contains('=') {
        at + 2
    } else {
        at
    };
    (prompt_at < words.len()).then_some(prompt_at)
}

impl LaunchPreview {
    /// The core's words for a start profile with no place for a first prompt; `None` when it
    /// has one.
    #[must_use]
    pub fn no_prompt_place(&self) -> Option<String> {
        (!self.has_prompt_place).then(|| {
            let fault = LaunchFault::NoPlaceForPrompt {
                type_name: self.type_name.clone(),
            };
            fault.to_string()
        })
    }

    /// The line a person reads for the program: its absolute path; for a wrapped line the first
    /// wrapper's path and the words it is handed to run itself; or the core's words for why none
    /// was found.
    #[must_use]
    pub fn program_line(&self) -> String {
        match &self.program {
            PreviewProgram::Found(path) => format!("program: {}", path.display()),
            PreviewProgram::Wrapped { wrapper, hands_on } => format!(
                "program: {}, a wrapper; it is handed \"{}\" to run itself",
                wrapper.display(),
                hands_on.join(" ")
            ),
            PreviewProgram::NoProgram(words) => format!("program: {words}"),
        }
    }

    /// The line a person reads of how a new start gets its name: by the naming rule when the
    /// save draws it, or the name given. It is for a new start only: on a saved start the name
    /// and the short id are already in the record, and this line does not say so.
    #[must_use]
    pub fn name_line(&self) -> String {
        match &self.given_name {
            Some(name) => format!(
                "name {name}, given: the short id is made when you start it, and the start \
                 stops if the name is taken then"
            ),
            None => format!(
                "naming rule {}: the name and the short id are made when you start it",
                self.naming_rule
            ),
        }
    }

    /// The line a person reads of where the rows came from: the project the launch runs in and
    /// its repository file, then the start profile and each component with its home.
    #[must_use]
    pub fn rows_line(&self) -> String {
        let place = match (&self.project, &self.repo_file) {
            (Some(project), Some(file)) => {
                format!("project {project}, repository file {}", file.display())
            }
            (Some(project), None) => format!("project {project}, repository file not read"),
            (None, _) => "no project, the user's rows alone".to_owned(),
        };
        let components: Vec<String> = self
            .component_homes
            .iter()
            .map(|(name, home)| format!("{} ({})", name.as_str(), home.label()))
            .collect();
        format!(
            "rows for {place}: start profile {} ({}); components {}",
            self.profile,
            self.profile_home.label(),
            components.join(", ")
        )
    }

    /// The lines a person reads, in order: the type and its naming rule or the name given,
    /// the take-back of a name from a record of an earlier boot when there is one (or, with no
    /// program found, that the launch stops before it and leaves that record as it was), the
    /// start profile, where each row came from, every word with the row it came from, each
    /// wrapper word tagged so and each word this
    /// launch's own call changed tagged `changed for this launch`, each part of the stored line
    /// that call took out whole tagged `taken out for this launch`, where the extra words go,
    /// what the save makes, the prompt's file when one holds it, and the program.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let head = match &self.given_name {
            Some(name) => format!(
                "preview of agent type {}, named {name} (given; the naming rule is not used). \
                 Nothing is saved or started.",
                self.type_name
            ),
            None => format!(
                "preview of agent type {} (naming rule {}). Nothing is saved or started.",
                self.type_name, self.naming_rule
            ),
        };
        let profile = if self.profile == self.type_profile {
            format!("start profile {}, the type's own", self.profile)
        } else if self.type_profile.is_empty() {
            format!(
                "start profile {}, asked for this launch; the type names none",
                self.profile
            )
        } else {
            format!(
                "start profile {}, asked for this launch in place of the type's own {}",
                self.profile, self.type_profile
            )
        };
        let mut lines = vec![head];
        if let Some(TakeBack {
            name,
            from,
            start_folder,
        }) = &self.takes_back
        {
            // With no program the launch stops before it takes the name back.
            lines.push(if matches!(self.program, PreviewProgram::NoProgram(_)) {
                format!(
                    "name {name} is held by agent record {from}, of an earlier boot of this Mac. \
                     No program was found, so the start stops before it takes the name back, and \
                     that record is left as it was."
                )
            } else {
                format!(
                    "name {name} is held by agent record {from}, of an earlier boot of this Mac: \
                     the start takes the name back, ends that record and keeps it, and its \
                     conversation is lost. It starts a new agent with a new short id, of type {}, \
                     in {start_folder}, with the call shown below",
                    self.type_name
                )
            });
        }
        lines.extend([profile, self.rows_line()]);
        let wrappers = self
            .words
            .iter()
            .position(|word| matches!(word.source, LineSource::Component(_)))
            .map_or(0..0, |first| first..first + self.wrappers);
        for (at, word) in self.words.iter().enumerate() {
            let source = match &word.source {
                LineSource::Before => "before",
                LineSource::Component(name) => name.as_str(),
            };
            let tag = match (wrappers.contains(&at), word.changed) {
                (true, true) => " (wrapper, changed for this launch)",
                (true, false) => " (wrapper)",
                (false, true) => " (changed for this launch)",
                (false, false) => "",
            };
            lines.push(format!("{source}{tag}: {:?}", word.text));
        }
        for taken in &self.taken_out {
            lines.push(match taken {
                TakenOut::Before => {
                    "before (taken out for this launch): every name it set is unset".to_owned()
                }
                TakenOut::Place { place, component } => {
                    format!("{component} (taken out for this launch): place {place} is dropped")
                }
            });
        }
        let place = self
            .extra_at
            .and_then(|at| self.words.get(at).map(|word| (at, &word.text)));
        lines.push(place.map_or_else(
            || "extra words go at the end".to_owned(),
            |(at, text)| format!("extra words go before word {at}, {text:?}"),
        ));
        lines.push(if self.made_at_save.is_empty() {
            "made at the save: nothing".to_owned()
        } else {
            format!("made at the save: {}", self.made_at_save.join(", "))
        });
        if let Some(path) = &self.prompt_from_file {
            lines.push(format!(
                "the prompt is read from {} when the launch runs",
                path.display()
            ));
        }
        lines.push(self.program_line());
        lines
    }

    /// The exit status a command gives for this preview: 1 when no program was found, else 0.
    #[must_use]
    pub fn exit_status(&self) -> u8 {
        match self.program {
            PreviewProgram::Found(_) | PreviewProgram::Wrapped { .. } => 0,
            PreviewProgram::NoProgram(_) => 1,
        }
    }
}

/// One stored agent type, as a launch sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchType {
    /// The type's name.
    pub name: String,
    /// The name of its start profile; `None` when it names none.
    pub profile: Option<String>,
    /// Its naming rule, as stored.
    pub naming_rule: String,
    /// The core's words for why the type cannot be started; `None` when it names a start
    /// profile. A launch can still refuse a type whose profile is missing or does not fill.
    pub not_startable: Option<String>,
}

/// Why a launch's list of agent types or start rows could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LaunchListError {
    /// The shipped agent types and start rows could not be seeded first.
    #[error("the settings store is not ready")]
    NotReady(#[source] ReadyError),
    /// The rows could not be read.
    #[error("the rows could not be read")]
    Read(#[source] SettingsError),
}

/// Every stored agent type, by name, with whether a launch can start it. The shipped types and
/// start rows are seeded first, as [`settings_ready`] seeds them.
///
/// # Errors
/// [`LaunchListError::NotReady`] when the seed fails; [`LaunchListError::Read`] when the agent
/// types cannot be read.
pub async fn launch_types(settings: &SettingsDb) -> Result<Vec<LaunchType>, LaunchListError> {
    settings_ready(settings)
        .await
        .map_err(LaunchListError::NotReady)?;
    let listed = settings
        .agent_type_list(None)
        .await
        .map_err(LaunchListError::Read)?;
    Ok(listed
        .items
        .into_iter()
        .map(|row| {
            let declared = row.declaration;
            let startable = !declared.profile.is_empty();
            let not_startable = (!startable).then(|| {
                let fault = AgentTypeStartLineError::NoStartProfile {
                    name: declared.name.clone(),
                };
                fault.to_string()
            });
            LaunchType {
                name: declared.name,
                profile: startable.then_some(declared.profile),
                naming_rule: declared.naming_rule,
                not_startable,
            }
        })
        .collect())
}

/// What a launch would start, with nothing saved, and nothing read beyond the rows it needs.
///
/// On [`LaunchWho::Saved`] the record holding the name is read first, as the launch reads it,
/// and its type, name and short id fill the line. A record the launch would take the name
/// back from, one of an earlier boot, is only read: the preview says so in
/// [`LaunchPreview::takes_back`], shows the short id as a stand-in, and checks the start folder
/// the record keeps as the launch checks it, after the program: when no program is found the
/// launch stops before that check, so the preview skips it. On [`LaunchWho::Type`] a given
/// name is checked first, as the launch checks it, and fills the line; the short id is a
/// stand-in, and so is the name when none is
/// given. Whether a given name is taken is decided only by the launch's save, so the preview
/// never says it. The board entry's path is a stand-in on both, and so is a prompt that comes
/// from a file: the preview never reads or removes that file, and checks only that the line has
/// a place for a prompt. A preview with no prompt is not refused for a profile with no place
/// for one: it says so in [`LaunchPreview::has_prompt_place`]. The program is looked for on the
/// ask's search path as a launch looks for it; a program not found, or a line that gives no
/// child, is no refusal: the preview says so in [`LaunchPreview::program`]. An extra word
/// that gives again a flag the line fills is a refusal, as at the launch. A refusal leaves
/// everything as found.
///
/// The shipped agent types and start rows are seeded first, as [`settings_ready`] seeds them.
///
/// # Errors
/// [`LaunchError`] at [`LaunchStep::ShippedRows`] with [`LaunchFault::NotReady`] when that seed
/// fails; at [`LaunchStep::Record`] when the saved record cannot be read, is missing,
/// or is not starting and not one the launch would take the name back from
/// ([`LaunchFault::NotStarting`]), or for such a record whose kept start folder is missing,
/// is not a folder, cannot be entered, or cannot be checked when a program is found
/// ([`LaunchFault::KeptStartFolder`]); at [`LaunchStep::Line`] for a given name that is not a
/// board name
/// or starts with a hyphen ([`LaunchFault::Draw`] with
/// [`AgentStartError::GivenNameInvalid`] or [`AgentStartError::GivenNameHyphen`]), a start
/// folder that is
/// not absolute UTF-8, a line the type does not give or the values do not fill (the program
/// rule, a missing value, the prompt's position, the size), [`LaunchFault::NoPlaceForPrompt`],
/// or [`LaunchFault::RepeatedFlag`] for an extra word that gives again a flag the line fills.
pub async fn launch_preview(ask: &LaunchAsk) -> Result<LaunchPreview, LaunchError> {
    ready_for(&ask.settings, &ask.who).await?;
    let prompt = ask.prompt.as_ref();
    match &ask.who {
        LaunchWho::Type {
            name,
            start_folder,
            agent_name,
        } => {
            let none = |fault| stop(LaunchStep::Line, RecordState::NoneSaved, fault);
            let given = agent_name.as_deref();
            check_given(given).map_err(none)?;
            let folder = folder_text(start_folder).map_err(none)?;
            let line = type_line(&ask.settings, prompt, name, folder, given, &ask.call)
                .await
                .map_err(none)?;
            let program = preview_program(&line, ask).map_err(none)?;
            Ok(preview_of(line, true, given, prompt, program, None))
        }
        LaunchWho::Saved { name } => {
            let hosts = ask.dirs.agent_hosts().path;
            let (record, earlier) =
                match saved_found(&ask.settings, hosts.as_std_path(), name).await? {
                    SavedFound::Starting(record) => (record, false),
                    SavedFound::OfAnEarlierBoot(record) => (record, true),
                };
            let as_found = |step: LaunchStep| {
                move |fault: LaunchFault| stop(step, RecordState::LeftAsFound, fault)
            };
            let call = saved_call(&ask.settings, &ask.call, &record)
                .await
                .map_err(as_found(LaunchStep::Record))?;
            // A take-over makes a new short id, so its slot shows the stand-in.
            let id = if earlier {
                ID_STAND_IN
            } else {
                record.agent.short_id.as_str()
            };
            let line = saved_line_with_id(&ask.settings, prompt, &record, &call, id)
                .await
                .map_err(as_found(LaunchStep::Line))?;
            let program = preview_program(&line, ask).map_err(as_found(LaunchStep::Line))?;
            let takes_back = if earlier {
                // The launch stops at the program check before it reads the kept start folder,
                // so with no program the preview does not read it either.
                if !matches!(program, PreviewProgram::NoProgram(_)) {
                    kept_start_folder(&record, &line.agent_type.declaration.name)
                        .map_err(as_found(LaunchStep::Record))?;
                }
                Some(TakeBack {
                    name: record.agent.name.clone(),
                    from: record.agent.short_id.clone(),
                    start_folder: record.agent.start_folder.as_str().to_owned(),
                })
            } else {
                None
            };
            Ok(preview_of(line, false, None, prompt, program, takes_back))
        }
    }
}

/// Saves what `save` asks of the edited call `ask` makes, and starts nothing: the whole call
/// as a new start profile, the edited words of a component as a new start component, or both,
/// as [`SettingsDb::agent_type_call_save`] writes them. A new start's call is its own; a saved
/// start's is the one [`launch_preview`] reads, the ask's laid over the one its record keeps,
/// on a record of an earlier boot the launch would take the name back from too. The line is
/// checked first as the preview checks it, so a call that makes no line saves nothing. No
/// record is saved or changed. The start folder of a record a take-over would end is not
/// checked: the save starts nothing there and ends no record.
///
/// # Errors
/// [`LaunchError`] at [`LaunchStep::Save`] for a save not in its flag's form
/// ([`LaunchFault::SaveAsk`]), for a save of a saved start whose start folder Hylla made that
/// does not ask for the user's rows ([`LaunchFault::SaveInMadeFolder`]), for a save in a start
/// folder that is in no project that does not ask for them ([`LaunchFault::SaveInNoProject`]),
/// and for a save the
/// store refuses ([`LaunchFault::Save`]: a taken name with no replace, a place the edited line
/// does not keep, a row that breaks a stored rule); every stop [`launch_preview`] makes at the
/// seed of the shipped rows, the record and the line, but the check of that start folder.
pub async fn save_call(ask: &LaunchAsk, save: &CallSave) -> Result<CallSaved, LaunchError> {
    let left = untouched(&ask.who);
    let asked = save
        .read()
        .map_err(|err| stop(LaunchStep::Save, left.clone(), LaunchFault::SaveAsk(err)))?;
    ready_for(&ask.settings, &ask.who).await?;
    let prompt = ask.prompt.as_ref();
    let (type_id, call, folder, made) = match &ask.who {
        LaunchWho::Type {
            name,
            start_folder,
            agent_name,
        } => {
            let none = |fault| stop(LaunchStep::Line, RecordState::NoneSaved, fault);
            let given = agent_name.as_deref();
            check_given(given).map_err(none)?;
            let folder = folder_text(start_folder).map_err(none)?;
            let line = type_line(&ask.settings, prompt, name, folder, given, &ask.call)
                .await
                .map_err(none)?;
            (
                line.agent_type.id,
                ask.call.clone(),
                folder.to_owned(),
                false,
            )
        }
        LaunchWho::Saved { name } => {
            let hosts = ask.dirs.agent_hosts().path;
            // A record a take-over would end is read as it is: the save changes no record.
            let record = match saved_found(&ask.settings, hosts.as_std_path(), name).await? {
                SavedFound::Starting(record) | SavedFound::OfAnEarlierBoot(record) => record,
            };
            let saved = saved_call(&ask.settings, &ask.call, &record)
                .await
                .map_err(|fault| stop(LaunchStep::Record, RecordState::LeftAsFound, fault))?;
            saved_line(&ask.settings, prompt, &record, &saved)
                .await
                .map_err(|fault| stop(LaunchStep::Line, RecordState::LeftAsFound, fault))?;
            let folder = record.agent.start_folder.to_string();
            let made = record.agent.hylla_made_start_folder;
            (record.agent.type_id, saved.call, folder, made)
        }
    };
    if made && !asked.user {
        return Err(stop(
            LaunchStep::Save,
            left,
            LaunchFault::SaveInMadeFolder { folder },
        ));
    }
    store_call(&ask.settings, &type_id, &folder, &call, &asked)
        .await
        .map_err(|fault| stop(LaunchStep::Save, left, fault))
}

/// Saves `save` of the line the agent type `type_id` makes with `call` in `start_folder`: in
/// the rows of the project the folder is in, or with `save.user` in the user's rows.
async fn store_call(
    settings: &SettingsDb,
    type_id: &str,
    start_folder: &str,
    call: &LaunchCall,
    save: &SaveAsk,
) -> Result<CallSaved, LaunchFault> {
    let profile = call
        .profile
        .as_deref()
        .map(|raw| ProfileName::parse(raw).map_err(|_| LaunchFault::ProfileNameBlank))
        .transpose()?;
    let edits = call.edits().map_err(LaunchFault::Call)?;
    let scope = start_scope(start_folder);
    if scope.project_key().is_none() && !save.user {
        return Err(LaunchFault::SaveInNoProject {
            folder: start_folder.to_owned(),
        });
    }
    settings
        .agent_type_call_save_in(
            &scope,
            AgentTypeKey::Id(type_id),
            profile.as_ref(),
            &edits,
            save,
        )
        .await
        .map_err(|err| LaunchFault::Save(Box::new(err)))
}

/// What every step of one launch reads: the parts of its [`LaunchAsk`] but the agent and the
/// prompt.
struct Context<'a> {
    artifact_id: Option<&'a str>,
    settings: &'a SettingsDb,
    dirs: &'a DataDirs,
    extra: &'a [String],
    home: Option<&'a Path>,
    program: &'a GateProgram,
    search_path: Option<&'a OsStr>,
    /// The ask's own call.
    call: &'a LaunchCall,
}

impl Context<'_> {
    /// Checks that the filled `line` gives a child, and that its program is on the search path.
    fn check_program(&self, line: &AgentTypeStartLine) -> Result<(), (LaunchStep, LaunchFault)> {
        line_program(line, self.extra, self.home, self.search_path).map(|_child| ())
    }
}

/// A launch whose record exists and is starting, with what the rest of the launch needs.
struct Begun {
    short_id: ShortId,
    name: String,
    type_id: String,
    type_name: String,
    start_folder: String,
    working_folder: Option<String>,
    prompt: Option<String>,
    uses_board_config: bool,
    /// The host claim a new record names, held until the launch ends.
    host: Option<Arc<AgentHost>>,
    /// The call the line is made with: the ask's own, or on a saved start, the ask's own laid
    /// over the record's.
    call: LaunchCall,
    /// The record a new start took the name over from.
    took_over: Option<TookOver>,
}

/// Starts one agent's program in this terminal under one record, and waits for its end.
///
/// On [`LaunchWho::Type`] a given name is checked first; then the line is checked and the
/// program found, all before anything is saved; then this process claims its place as a host
/// of agents, the record is drawn and saved with the given name, or one the type's rule draws,
/// and no terminal, and only then a prompt file is taken. On [`LaunchWho::Saved`] the starting
/// record must still be unclaimed; the line is checked and the program found, then the
/// launch binds its host before taking the prompt file. Then, on both: the board entry is
/// minted from the record when the line has a `{board_config}` slot; the line is filled with the record's values; `starting`
/// is called; the program starts with no shell, by its absolute path, in the record's start
/// folder, with the terminal's input and output; one owner task takes the program, marks the
/// record living, waits, taking in the terminal's interrupt, quit and hangup signals, marks the
/// record ended, and answers this function.
///
/// Before any of that, the shipped agent types and start rows are seeded, as [`settings_ready`]
/// seeds them, so a store no host has opened finds its types.
///
/// The streams that take in those three signals are made first, before any step, and are the
/// ones the owner task takes. Before the program starts, the launch asks between its steps,
/// without waiting, whether one of them has arrived: at the start; after the seed of the
/// shipped rows; on a new start after the
/// program is found, after the record and after the prompt file; on a saved start after the
/// record, after the program is found and after the prompt file; then after the mint, after
/// the fill, and right before the program starts. A stop before the prompt file is taken leaves
/// the file unread, where it was. While a step runs it watches them beside the step. A step is
/// never cut off in the middle: a signal that arrives while a step runs hands `calls.stopping`
/// one line at once, the step runs to its end, and then the launch stops with
/// [`LaunchFault::Signalled`]. A Ctrl-C during the mint so takes effect when the mint has
/// answered, at most its probe's bound later. Further signals are taken in and change nothing.
/// The stop follows the same rule as every other: before a record exists nothing is saved;
/// after, the starting record and the run folder are removed, or the mint's own stop says what
/// it left when the mint failed.
///
/// Every stop after a record of this launch exists removes it, as a starting record only, and
/// removes the run folder the mint made. A saved start stopped by [`LaunchFault::NoHome`]
/// leaves its record as found: the fault is in the caller's environment, not in the record. A
/// failed bind asks the program to stop and waits a few seconds for its end. Only a confirmed
/// end lets the stop act: it removes the record and the run folder. When the end is not
/// confirmed, the record, its name and the run folder are kept
/// ([`RecordState::EndNotConfirmed`]). A failed wait for the program sends it no signal, since
/// a failed wait does not show that the process is still this launch's: the record stays living
/// ([`RecordState::LeftLiving`]) and the fault says the end is not known.
///
/// A dropped future: before the program starts, the launch stops where it stands, and a record
/// it saved stays starting and holds its name. Once the
/// program has started, the owner task holds it, the program keeps running, and the owner marks
/// the record living and, when the program ends, ended, just as when the caller waits. One case
/// leaves the record unfinished: the runtime itself ends before the program does, and the
/// record stays as the owner task left it.
///
/// # Errors
/// [`LaunchError`], with the step, what was left of the record and the run folder, and the
/// fault: every refusal [`launch_preview`] gives, [`LaunchFault::NotReady`] included;
/// [`LaunchFault::ProgramNotFound`];
/// [`LaunchFault::WrapperNotFound`];
/// [`LaunchFault::PromptFile`]; [`LaunchFault::HostClaim`]; [`LaunchFault::SessionsFolder`];
/// [`LaunchFault::Draw`]; [`LaunchFault::Mint`]; [`LaunchFault::Line`] at the fill;
/// [`LaunchFault::NotText`]; [`LaunchFault::BeforeWord`]; [`LaunchFault::NoHome`];
/// [`LaunchFault::RepeatedFlag`]; on a saved start, [`LaunchFault::KeptCallUnread`],
/// [`LaunchFault::KeptCallMoved`] and [`LaunchFault::KeptCallUnfit`], which leave the record
/// as found; on a take-over, [`LaunchFault::KeptStartFolder`], which leaves the record as
/// found;
/// [`LaunchFault::Signals`]; [`LaunchFault::Signalled`];
/// [`LaunchFault::Spawn`]; [`LaunchFault::Bind`]; [`LaunchFault::Wait`];
/// [`LaunchFault::OwnerLost`] when the owner task ended before it answered. How the program
/// ended is never an error: it is [`Launched::end`].
///
/// # Panics
/// When the owner task panicked before it answered: its panic is passed on.
pub async fn launch_agent(ask: LaunchAsk, calls: LaunchCalls<'_>) -> Result<Launched, LaunchError> {
    let signals = Signals::take().map_err(|err| {
        let fault = LaunchFault::Signals(err);
        stop(LaunchStep::Signals, RecordState::NoneSaved, fault)
    })?;
    Box::pin(launch_watched(ask, calls, signals)).await
}

/// [`launch_agent`] with the signal streams `source` already made. A test hands in a stand-in
/// that makes a signal arrive at a chosen step.
async fn launch_watched<W: SignalWatch>(
    ask: LaunchAsk,
    calls: LaunchCalls<'_>,
    source: W,
) -> Result<Launched, LaunchError> {
    launch_in_terminal(ask, calls, source, ShellTerminal).await
}

trait TerminalIdentity {
    fn exported(&self) -> impl Future<Output = Option<String>> + Send;
}

struct ShellTerminal;

impl TerminalIdentity for ShellTerminal {
    async fn exported(&self) -> Option<String> {
        hylla_config::terminal_identity().ok().flatten()
    }
}

async fn launch_in_terminal<W: SignalWatch>(
    ask: LaunchAsk,
    calls: LaunchCalls<'_>,
    source: W,
    terminal: impl TerminalIdentity + Sync,
) -> Result<Launched, LaunchError> {
    let LaunchCalls {
        starting,
        stopping,
        heard_before,
    } = calls;
    let mut watch = Watch {
        source,
        stopping: Some(stopping),
        seen: heard_before(),
    };
    if let Some(signal) = watch.arrived(LaunchStep::Signals) {
        let fault = LaunchFault::Signalled { signal };
        return Err(stop(LaunchStep::Signals, RecordState::NoneSaved, fault));
    }
    let LaunchAsk {
        artifact_id,
        settings,
        dirs,
        who,
        prompt,
        extra,
        home,
        program,
        search_path,
        call,
    } = ask;
    let context = Context {
        artifact_id: artifact_id.as_deref(),
        settings: &settings,
        dirs: &dirs,
        extra: &extra,
        home: home.as_deref(),
        program: &program,
        search_path: search_path.as_deref(),
        call: &call,
    };
    let left = untouched(&who);
    let readied = watch
        .during(LaunchStep::ShippedRows, settings_ready(&settings))
        .await;
    if let Err(err) = readied {
        let fault = LaunchFault::NotReady(Box::new(err));
        let fault = watch.fault(LaunchStep::ShippedRows, fault);
        return Err(stop(LaunchStep::ShippedRows, left, fault));
    }
    if let Some(signal) = watch.arrived(LaunchStep::ShippedRows) {
        let fault = LaunchFault::Signalled { signal };
        return Err(stop(LaunchStep::ShippedRows, left, fault));
    }
    let begun = match who {
        LaunchWho::Type {
            name,
            start_folder,
            agent_name,
        } => {
            Box::pin(new_start(
                &context,
                &mut watch,
                prompt,
                &name,
                &start_folder,
                agent_name.as_deref(),
            ))
            .await?
        }
        LaunchWho::Saved { name } => {
            Box::pin(saved_start(&context, &mut watch, prompt, &name, &terminal)).await?
        }
    };
    let took_over = begun.took_over.clone();
    // A stop after the caller was told of the take-over does not tell it again.
    let told = AtomicBool::new(false);
    let starting: Box<dyn FnOnce(&Starting) + Send + '_> = Box::new(|start: &Starting| {
        told.store(true, Ordering::SeqCst);
        starting(start);
    });
    Box::pin(run_begun(&context, begun, starting, watch))
        .await
        .map_err(|err| {
            if told.load(Ordering::SeqCst) {
                err
            } else {
                err.after(took_over)
            }
        })
}

/// Checks a given `agent_name`, checks the line and finds the program, then draws and saves a
/// new record of the type `type_name`, and only then takes the prompt, as [`draw_start`] does.
/// Every stop before the draw leaves no record of this launch saved, and leaves the prompt file
/// unread.
async fn new_start<W: SignalWatch>(
    context: &Context<'_>,
    watch: &mut Watch<'_, W>,
    prompt: Option<PromptFrom>,
    type_name: &str,
    start_folder: &Path,
    agent_name: Option<&str>,
) -> Result<Begun, LaunchError> {
    let none = |(step, fault): (LaunchStep, LaunchFault)| stop(step, RecordState::NoneSaved, fault);
    check_given(agent_name).map_err(|fault| none((LaunchStep::Line, fault)))?;
    let folder = folder_text(start_folder).map_err(|fault| none((LaunchStep::Line, fault)))?;
    let line = type_line(
        context.settings,
        prompt.as_ref(),
        type_name,
        folder,
        agent_name,
        context.call,
    )
    .await
    .map_err(|fault| none((LaunchStep::Line, fault)))?;
    context.check_program(&line).map_err(none)?;
    if let Some(signal) = watch.arrived(LaunchStep::Program) {
        return Err(none((
            LaunchStep::Program,
            LaunchFault::Signalled { signal },
        )));
    }
    let drawing = Drawing {
        name: agent_name,
        start_folder: folder,
        hylla_made_start_folder: false,
        working_folder: None,
        call: context.call,
    };
    draw_start(context, watch, prompt, line, &drawing).await
}

/// What [`draw_start`] saves on the new record, beside the short id it draws and the type of
/// its line.
struct Drawing<'a> {
    /// The name given; `None` draws one by the type's naming rule.
    name: Option<&'a str>,
    /// The folder the agent starts in: an absolute path.
    start_folder: &'a str,
    /// Whether Hylla made the start folder.
    hylla_made_start_folder: bool,
    /// The folder the agent works in, when it has one.
    working_folder: Option<&'a str>,
    /// The call the start is made with, kept on the record.
    call: &'a LaunchCall,
}

/// Claims this process as a host, draws and saves a new record of the type of the checked
/// `line` with what `drawing` holds, keeps the call on it, and only then takes the prompt. A
/// given name held by a proven-gone record is taken over in the save. A
/// failed draw says what it left, as [`draw_stop_record`] reads it. Every stop after the draw
/// removes the record drawn: a signal that `watch` sees during or after the draw, a call that
/// could not be kept, a prompt file that is refused, and a signal seen after the prompt file.
/// Every stop after a save that took a name over carries that fact in
/// [`LaunchError::took_over`].
async fn draw_start<W: SignalWatch>(
    context: &Context<'_>,
    watch: &mut Watch<'_, W>,
    prompt: Option<PromptFrom>,
    line: AgentTypeStartLine,
    drawing: &Drawing<'_>,
) -> Result<Begun, LaunchError> {
    let none = |(step, fault): (LaunchStep, LaunchFault)| stop(step, RecordState::NoneSaved, fault);
    let host = AgentHost::claim(context.dirs.agent_hosts().path.as_std_path())
        .map(Arc::new)
        .map_err(|err| none((LaunchStep::Host, LaunchFault::HostClaim(err))))?;
    let admission = board_admission(context.dirs)
        .map_err(|err| none((LaunchStep::Record, LaunchFault::SessionsFolder(err))))?;
    let draw = draw_agent(DrawAgent {
        settings: context.settings.clone(),
        admission,
        type_id: line.agent_type.id.clone(),
        name: drawing.name.map(str::to_owned),
        terminal: None,
        start_folder: drawing.start_folder.to_owned(),
        hylla_made_start_folder: drawing.hylla_made_start_folder,
        working_folder: drawing.working_folder.map(str::to_owned),
        started_at: SystemTime::now(),
        host: Some(Arc::clone(&host)),
        take_over: Some(context.dirs.clone()),
    });
    let drawn = match watch.during(LaunchStep::Record, draw).await {
        Ok(drawn) => drawn,
        Err(err) => {
            let (took_over, record, err) = draw_stopped(err);
            let fault = watch.fault(LaunchStep::Record, LaunchFault::Draw(Box::new(err)));
            return Err(stop(LaunchStep::Record, record, fault).after(took_over));
        }
    };
    let took_over = drawn.took_over_from.clone().map(|from| TookOver {
        name: drawn.name.clone(),
        from,
        name_admitted: true,
    });
    let after = |err: LaunchError| err.after(took_over.clone());
    // Asked before the prompt file is taken, so a stop here leaves the file where it was.
    if let Some(signal) = watch.arrived(LaunchStep::Record) {
        let step = LaunchStep::Record;
        return Err(after(
            signalled(context.settings, &drawn.short_id, None, step, signal).await,
        ));
    }
    // A new record keeps no call yet, so an empty call needs no write.
    if !drawing.call.is_empty()
        && let Err(fault) = keep_call(context.settings, &drawn.short_id, drawing.call, &line).await
    {
        let step = LaunchStep::Record;
        return Err(after(
            undone(context.settings, &drawn.short_id, None, step, fault).await,
        ));
    }
    let prompt = match prompt_text(prompt, context.dirs) {
        Ok(prompt) => prompt,
        Err(fault) => {
            let step = LaunchStep::PromptFile;
            return Err(after(
                undone(context.settings, &drawn.short_id, None, step, fault).await,
            ));
        }
    };
    if let Some(signal) = watch.arrived(LaunchStep::PromptFile) {
        let step = LaunchStep::PromptFile;
        return Err(after(
            signalled(context.settings, &drawn.short_id, None, step, signal).await,
        ));
    }
    Ok(Begun {
        short_id: drawn.short_id,
        name: drawn.name,
        type_id: line.agent_type.id,
        type_name: line.agent_type.declaration.name,
        start_folder: drawing.start_folder.to_owned(),
        working_folder: drawing.working_folder.map(str::to_owned),
        prompt,
        uses_board_config: line.uses_board_config,
        host: Some(host),
        call: drawing.call.clone(),
        took_over,
    })
}

/// Saves `call` on the starting record `short_id`, with the layout of `line` when the call
/// changes places, so a later saved start of the same agent asks the same. An empty call
/// clears what the record kept.
async fn keep_call(
    settings: &SettingsDb,
    short_id: &ShortId,
    call: &LaunchCall,
    line: &AgentTypeStartLine,
) -> Result<(), LaunchFault> {
    let kept = KeptCall {
        call: call.over(&LaunchCall::default()),
        layout: call.changes_places().then(|| line.layout.clone()),
    };
    settings
        .agent_record_set_launch_call(short_id, &kept)
        .await
        .map_err(|err| LaunchFault::CallRecord(Box::new(err)))
}

/// A draw's stop `err` taken apart: the take-over it carries, what it left of the record, and
/// the stop inside. The record is read from the whole stop: one inside a take-over comes after
/// the save, so a stop that alone would say none saved left the record removed.
fn draw_stopped(err: AgentStartError) -> (Option<TookOver>, RecordState, AgentStartError) {
    let record = draw_stop_record(&err);
    let (took_over, err) = took_over_apart(err);
    (took_over, record, err)
}

/// The take-over a draw's error `err` carries, when the draw took a name over before it
/// stopped, and the stop itself; `err` as it is, and `None`, for every other error. A draw
/// returns once the board admits its name, so every stop it carries after a take-over comes at
/// or before that check: the name was not admitted.
fn took_over_apart(err: AgentStartError) -> (Option<TookOver>, AgentStartError) {
    match err {
        AgentStartError::StoppedAfterTakeOver {
            name,
            took_over_from,
            source,
        } => (
            Some(TookOver {
                name,
                from: took_over_from,
                name_admitted: false,
            }),
            *source,
        ),
        err => (None, err),
    }
}

/// What a failed draw left of its record, as the draw's error `err` says it. Two errors may
/// leave the record, and their own words say why. Three come only after the draw saved the
/// record and removed it again, and so does every stop after a save that took a name over. Every
/// other error gives none saved: it comes before any save, from a refused save, or on a later
/// try, once the record of an earlier try was removed.
fn draw_stop_record(err: &AgentStartError) -> RecordState {
    use AgentStartError::{
        NameTaken, NamesUnreadAfterSave, NotAdmitted, OwnerLost, RemoveRefusedStart,
        StoppedAfterTakeOver,
    };
    match err {
        StoppedAfterTakeOver { source, .. } => match draw_stop_record(source) {
            RecordState::NoneSaved => RecordState::Removed,
            left => left,
        },
        RemoveRefusedStart { .. } | OwnerLost => RecordState::NotConfirmed,
        NameTaken {
            by: TakenBy::Board, ..
        }
        | NotAdmitted { .. }
        | NamesUnreadAfterSave(_) => RecordState::Removed,
        _ => RecordState::NoneSaved,
    }
}

/// Reads the record that holds `name`. A record of an earlier boot of this machine is taken
/// over: a new agent starts in its place, and the stops are those of [`taken_over_start`].
/// A starting record is started as it is: this checks its line, finds the program and takes
/// the prompt. There a stop at the read, for a missing home folder, for a first wrapper not on
/// the search path, or for a kept call that no longer fits, leaves the record as found; every
/// other stop removes it, a signal that `watch` sees after the read too. A signal it sees right
/// before the prompt file is taken leaves the file unread.
async fn saved_start<W: SignalWatch>(
    context: &Context<'_>,
    watch: &mut Watch<'_, W>,
    prompt: Option<PromptFrom>,
    name: &str,
    identity: &(impl TerminalIdentity + Sync),
) -> Result<Begun, LaunchError> {
    let hosts = context.dirs.agent_hosts().path;
    let read = saved_found(context.settings, hosts.as_std_path(), name);
    let found = match watch.during(LaunchStep::Record, read).await {
        Ok(found) => found,
        Err(mut err) => {
            err.source = watch.fault(LaunchStep::Record, err.source);
            return Err(err);
        }
    };
    // A manual earlier-boot takeover is not a tab handoff.
    let terminal = match &found {
        SavedFound::Starting(current) => current.agent.terminal.as_deref(),
        SavedFound::OfAnEarlierBoot(_) => None,
    };
    check_terminal(
        context.dirs,
        terminal,
        prompt.as_ref(),
        identity.exported().await.as_deref(),
    )?;
    let record = match found {
        SavedFound::Starting(record) => record,
        SavedFound::OfAnEarlierBoot(record) => {
            return Box::pin(taken_over_start(context, watch, prompt, record)).await;
        }
    };
    let short_id = record.agent.short_id.clone();
    if let Some(signal) = watch.arrived(LaunchStep::Record) {
        let step = LaunchStep::Record;
        return Err(unclaimed_stop(
            context.settings,
            &short_id,
            step,
            LaunchFault::Signalled { signal },
        )
        .await);
    }
    let saved = match saved_call(context.settings, context.call, &record).await {
        Ok(saved) => saved,
        Err(fault) => return Err(stop(LaunchStep::Record, RecordState::LeftAsFound, fault)),
    };
    let checked = match saved_line(context.settings, prompt.as_ref(), &record, &saved).await {
        Ok(line) => context.check_program(&line).map(|()| line),
        Err(fault) => Err((LaunchStep::Line, fault)),
    };
    let call = saved.call;
    let line = match checked {
        Ok(line) => line,
        Err((
            step,
            fault @ (LaunchFault::NoHome
            | LaunchFault::WrapperNotFound { .. }
            | LaunchFault::KeptCallMoved { .. }
            | LaunchFault::KeptCallUnfit { .. }),
        )) => {
            return Err(stop(step, RecordState::LeftAsFound, fault));
        }
        Err((step, fault)) => {
            return Err(unclaimed_stop(context.settings, &short_id, step, fault).await);
        }
    };
    // Asked before the prompt file is taken, so a stop here leaves the file where it was.
    if let Some(signal) = watch.arrived(LaunchStep::Program) {
        let step = LaunchStep::Program;
        return Err(unclaimed_stop(
            context.settings,
            &short_id,
            step,
            LaunchFault::Signalled { signal },
        )
        .await);
    }
    // The read is not a reservation: two saved launches can both see no host.
    let host = {
        let host = match AgentHost::claim(hosts.as_std_path()) {
            Ok(host) => host,
            Err(err) => {
                return Err(unclaimed_stop(
                    context.settings,
                    &short_id,
                    LaunchStep::Host,
                    LaunchFault::HostClaim(err),
                )
                .await);
            }
        };
        if let Err(err) = context
            .settings
            .agent_record_bind_host(&short_id, &host)
            .await
        {
            return Err(unclaimed_stop(
                context.settings,
                &short_id,
                LaunchStep::Record,
                LaunchFault::BindSavedHost(Box::new(err)),
            )
            .await);
        }
        Some(Arc::new(host))
    };
    if let Err(fault) = keep_call(context.settings, &short_id, &call, &line).await {
        let step = LaunchStep::Record;
        return Err(undone(context.settings, &short_id, None, step, fault).await);
    }
    let prompt = match prompt_text(prompt, context.dirs) {
        Ok(prompt) => prompt,
        Err(fault) => {
            let step = LaunchStep::PromptFile;
            return Err(undone(context.settings, &short_id, None, step, fault).await);
        }
    };
    if let Some(signal) = watch.arrived(LaunchStep::PromptFile) {
        let step = LaunchStep::PromptFile;
        return Err(signalled(context.settings, &short_id, None, step, signal).await);
    }
    let agent = record.agent;
    Ok(Begun {
        short_id,
        name: agent.name,
        type_id: agent.type_id,
        type_name: line.agent_type.declaration.name,
        start_folder: String::from(agent.start_folder),
        working_folder: agent.working_folder.map(String::from),
        prompt,
        uses_board_config: line.uses_board_config,
        host,
        call,
        took_over: None,
    })
}

/// Starts a new agent in place of `record`, a record of an earlier boot of this machine that
/// holds its name: under the same name, of the record's type, in its start and working
/// folders, with the call it keeps under the ask's own, as a saved start of it would; with a
/// new short id and a new host, as a new start. The record is ended in the new record's save,
/// which proves the earlier boot again, and the caller is told so in [`Starting::took_over`].
/// A start folder the record keeps that is missing, is not a folder, cannot be entered, or
/// cannot be checked stops it before that save. Every stop before that save leaves `record` as
/// found, and the prompt file unread; from the save on, the stops are those of [`draw_start`].
async fn taken_over_start<W: SignalWatch>(
    context: &Context<'_>,
    watch: &mut Watch<'_, W>,
    prompt: Option<PromptFrom>,
    record: AgentRecord,
) -> Result<Begun, LaunchError> {
    let as_found =
        |(step, fault): (LaunchStep, LaunchFault)| stop(step, RecordState::LeftAsFound, fault);
    if let Some(signal) = watch.arrived(LaunchStep::Record) {
        return Err(as_found((
            LaunchStep::Record,
            LaunchFault::Signalled { signal },
        )));
    }
    let saved = saved_call(context.settings, context.call, &record)
        .await
        .map_err(|fault| as_found((LaunchStep::Record, fault)))?;
    let line = saved_line(context.settings, prompt.as_ref(), &record, &saved)
        .await
        .map_err(|fault| as_found((LaunchStep::Line, fault)))?;
    context.check_program(&line).map_err(as_found)?;
    kept_start_folder(&record, &line.agent_type.declaration.name)
        .map_err(|fault| as_found((LaunchStep::Record, fault)))?;
    if let Some(signal) = watch.arrived(LaunchStep::Program) {
        return Err(as_found((
            LaunchStep::Program,
            LaunchFault::Signalled { signal },
        )));
    }
    let agent = &record.agent;
    let drawing = Drawing {
        name: Some(&agent.name),
        start_folder: agent.start_folder.as_str(),
        hylla_made_start_folder: agent.hylla_made_start_folder,
        working_folder: agent.working_folder.as_ref().map(AsRef::<str>::as_ref),
        call: &saved.call,
    };
    draw_start(context, watch, prompt, line, &drawing).await
}

/// A failed claim has no authority over a starting record another launch has bound.
async fn unclaimed_stop(
    settings: &SettingsDb,
    id: &ShortId,
    step: LaunchStep,
    fault: LaunchFault,
) -> LaunchError {
    let record = match settings.agent_record_remove_unclaimed_start(id).await {
        Ok(true) => RecordState::Removed,
        Ok(false) => RecordState::LeftAsFound,
        Err(err) => {
            tracing::warn!(short_id = %id, error = %err, "could not release the unclaimed start");
            RecordState::NotRemoved {
                short_id: id.clone(),
            }
        }
    };
    stop(step, record, fault)
}

/// Removes the starting record `short_id` and the run `folder`, when there is one, and gives
/// the stop at `step` with what was left.
async fn undone(
    settings: &SettingsDb,
    short_id: &ShortId,
    folder: Option<&Path>,
    step: LaunchStep,
    source: LaunchFault,
) -> LaunchError {
    let folder = match folder {
        Some(folder) => Some(remove_folder(folder).await),
        None => None,
    };
    LaunchError {
        step,
        record: remove_record(settings, short_id).await,
        folder,
        source,
        took_over: None,
    }
}

/// The stop at `step` for a terminal `signal`, through [`undone`]: the starting record
/// `short_id` and the run `folder` are removed.
async fn signalled(
    settings: &SettingsDb,
    short_id: &ShortId,
    folder: Option<&Path>,
    step: LaunchStep,
    signal: StopSignal,
) -> LaunchError {
    undone(
        settings,
        short_id,
        folder,
        step,
        LaunchFault::Signalled { signal },
    )
    .await
}

/// Removes the starting record `short_id`, and says what was done. A refused removal is logged
/// with its cause, which the record state does not carry. A short id is never given twice, so a
/// record that another start saved under the same name is never removed here. Before binding
/// a saved start, use `unclaimed_stop` instead: another launcher may have bound that id.
async fn remove_record(settings: &SettingsDb, short_id: &ShortId) -> RecordState {
    match settings.agent_record_remove_failed_start(short_id).await {
        Ok(()) => RecordState::Removed,
        Err(err) => {
            tracing::warn!(
                short_id = %short_id,
                error = %err,
                "the record of a stopped launch could not be removed; it may still hold its name"
            );
            RecordState::NotRemoved {
                short_id: short_id.clone(),
            }
        }
    }
}

/// Removes the run folder `folder`, and says what was done. A folder already gone counts as
/// removed.
async fn remove_folder(folder: &Path) -> FolderLeft {
    match tokio::fs::remove_dir_all(folder).await {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => FolderLeft::NotRemoved(err),
        _ => FolderLeft::Removed,
    }
}

/// The record state a mint's `RecordLeft` says, for the record `short_id`.
fn record_state(left: &RecordLeft, short_id: &ShortId) -> RecordState {
    match left {
        RecordLeft::Removed => RecordState::Removed,
        RecordLeft::NotRemoved(_) => RecordState::NotRemoved {
            short_id: short_id.clone(),
        },
        RecordLeft::LeftAsFound => RecordState::LeftAsFound,
    }
}

/// A copy of what a mint left of its run folder. The error inside is copied by its kind and its
/// words.
fn folder_copy(left: &FolderLeft) -> FolderLeft {
    match left {
        FolderLeft::Removed => FolderLeft::Removed,
        FolderLeft::NotRemoved(err) => {
            FolderLeft::NotRemoved(std::io::Error::new(err.kind(), err.to_string()))
        }
    }
}

/// The stop a failed mint gives. The mint removed the record and its folder where its rule says
/// so; a record it did not touch, after a read that failed, is removed here.
///
/// When `watch` saw a signal, the stop gives the signal's fault, and the mint's own is logged.
async fn mint_stop<W: SignalWatch>(
    settings: &SettingsDb,
    short_id: &ShortId,
    err: MintSavedError,
    watch: &mut Watch<'_, W>,
) -> LaunchError {
    let (record, folder) = match &err {
        MintSavedError::Mint { record, .. } => (record_state(record, short_id), None),
        MintSavedError::NameDiffers { record, folder, .. } => {
            (record_state(record, short_id), Some(folder_copy(folder)))
        }
        MintSavedError::NotFound { .. } | MintSavedError::NotStarting { .. } => {
            (RecordState::LeftAsFound, None)
        }
        MintSavedError::Read(_) => (remove_record(settings, short_id).await, None),
    };
    LaunchError {
        step: LaunchStep::Mint,
        record,
        folder,
        source: watch.fault(LaunchStep::Mint, LaunchFault::Mint(Box::new(err))),
        took_over: None,
    }
}

/// Mints the board entry when the line needs it, fills the line and makes the child, then
/// starts it and waits for its end. A signal `watch` sees during or after the mint or the fill,
/// or right before the start, removes the record and the run folder, or, after a failed mint,
/// leaves what the mint's own stop left.
async fn run_begun<W: SignalWatch>(
    context: &Context<'_>,
    begun: Begun,
    starting: Box<dyn FnOnce(&Starting) + Send + '_>,
    mut watch: Watch<'_, W>,
) -> Result<Launched, LaunchError> {
    let settings = context.settings;
    let minted = if begun.uses_board_config {
        let ask = MintSaved {
            artifact_id: context.artifact_id,
            settings,
            dirs: context.dirs,
            short_id: &begun.short_id,
            program: context.program,
            server_name: BOARD_SERVER,
            probe_timeout: PROBE_TIMEOUT,
        };
        let minting = watch.during(LaunchStep::Mint, Box::pin(mint_saved(ask)));
        match minting.await {
            Ok(minted) => Some(minted),
            Err(err) => return Err(mint_stop(settings, &begun.short_id, err, &mut watch).await),
        }
    } else {
        None
    };
    let board_config = minted
        .as_ref()
        .map(|minted| minted.connection.config_path.as_path());
    let folder = minted
        .as_ref()
        .map(|minted| minted.connection.run.root().as_std_path().to_path_buf());
    let short_id = begun.short_id.clone();
    let run_folder = folder.as_deref();
    if minted.is_some()
        && let Some(signal) = watch.arrived(LaunchStep::Mint)
    {
        return Err(signalled(settings, &short_id, run_folder, LaunchStep::Mint, signal).await);
    }
    let filled = watch.during(LaunchStep::Fill, child_of(context, &begun, board_config));
    let (spec, program) = match filled.await {
        Ok(child) => child,
        Err((step, fault)) => {
            let fault = watch.fault(step, fault);
            return Err(undone(settings, &short_id, run_folder, step, fault).await);
        }
    };
    if let Some(signal) = watch.arrived(LaunchStep::Fill) {
        return Err(signalled(settings, &short_id, run_folder, LaunchStep::Fill, signal).await);
    }
    starting(&Starting {
        short_id: begun.short_id.clone(),
        name: begun.name.clone(),
        type_name: begun.type_name.clone(),
        folder: PathBuf::from(&begun.start_folder),
        graph: minted.as_ref().map_or_else(
            || "No graph: the start profile does not load the board connection.".to_owned(),
            |saved| saved.graph.clone(),
        ),
        took_over: begun.took_over.clone(),
    });
    if let Some(signal) = watch.arrived(LaunchStep::Spawn) {
        return Err(signalled(settings, &short_id, run_folder, LaunchStep::Spawn, signal).await);
    }
    let signals = watch.source;
    let core = Box::new(CoreSocket::of(context.dirs));
    Box::pin(run_child(
        settings, begun, &spec, program, folder, signals, core,
    ))
    .await
}

/// Starts the child of `spec` from `program` in the record's start folder, and hands it to one
/// spawned owner task, which binds the record living, waits for the child's end while it takes
/// in the launch's own `signals`, marks the record ended, and asks `core` to mark the agent's
/// board duties. A stop before the child starts removes the record and the run `folder`. The
/// owner runs on when this future is dropped, so the record is finished either way.
///
/// # Panics
/// When the owner task panicked before it answered: its panic is passed on.
async fn run_child<W: SignalWatch>(
    settings: &SettingsDb,
    begun: Begun,
    spec: &ChildSpec,
    program: PathBuf,
    folder: Option<PathBuf>,
    signals: W,
    core: Box<dyn CoreEnds>,
) -> Result<Launched, LaunchError> {
    let short_id = begun.short_id.clone();
    let mut command = command_of(&program, spec, Path::new(&begun.start_folder));
    let child = match command.spawn() {
        Ok(child) => child,
        Err(cause) => {
            let fault = LaunchFault::Spawn { program, cause };
            let step = LaunchStep::Spawn;
            return Err(undone(settings, &short_id, folder.as_deref(), step, fault).await);
        }
    };
    let owned = Owned {
        settings: settings.clone(),
        short_id: begun.short_id,
        name: begun.name,
        folder,
        host: begun.host,
        signals,
        core,
    };
    let (reply, answer) = oneshot::channel();
    // WHY: no await comes between the program's start and this spawn, so a dropped caller always
    // leaves the started program with its owner.
    let owner = tokio::spawn(own(owned, child, reply));
    match answer.await {
        // Dropping the join handle detaches the task; it does not stop it.
        Ok(answer) => answer,
        // The owner answers on every path that returns, so a closed reply means it ended early.
        Err(_closed) => match owner.await {
            Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
            Err(_) | Ok(()) => Err(LaunchError {
                step: LaunchStep::Wait,
                record: RecordState::LeftLiving { short_id },
                folder: None,
                source: LaunchFault::OwnerLost,
                took_over: None,
            }),
        },
    }
}

/// What the owner of a started child holds until the child's end.
struct Owned<W> {
    settings: SettingsDb,
    short_id: ShortId,
    name: String,
    /// The run folder the mint made, which a failed bind removes once the child's end is
    /// confirmed.
    folder: Option<PathBuf>,
    /// The host claim a new record names, held while the owner runs.
    host: Option<Arc<AgentHost>>,
    /// The streams the launch made first, which take in the terminal's signals while it waits.
    signals: W,
    /// The core, asked to mark this agent's board duties once its record is ended.
    core: Box<dyn CoreEnds>,
}

/// Owns one started child from the bind to its end, and answers the caller through `reply`.
/// It runs to its end whether or not the caller still listens.
async fn own<W: SignalWatch>(
    owned: Owned<W>,
    child: tokio::process::Child,
    reply: oneshot::Sender<Result<Launched, LaunchError>>,
) {
    // WHY ignored: a caller that went away needs no answer; the record is finished either way.
    let _ = reply.send(Box::pin(own_child(owned, child)).await);
}

/// Only kernel evidence of absence is distinct from a failed read.
#[cfg(target_os = "macos")]
pub(crate) fn process_start(pid: i32) -> std::io::Result<Option<i64>> {
    match hylla_harness::proc_probe::read_proc_info(pid) {
        Ok(info) => i64::try_from(info.start)
            .map(Some)
            .map_err(std::io::Error::other),
        Err(libc::ESRCH) => Ok(None),
        Err(errno) => Err(std::io::Error::from_raw_os_error(errno)),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn process_start(pid: i32) -> std::io::Result<Option<i64>> {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => linux_start(&stat)
            .map(Some)
            .ok_or_else(|| std::io::Error::other("invalid process stamp")),
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && Path::new("/proc/self/stat").is_file() =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

#[cfg(target_os = "linux")]
fn linux_start(stat: &str) -> Option<i64> {
    // Field 22 is in boot ticks. The command can contain spaces and closing parentheses.
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn process_start(_: i32) -> std::io::Result<Option<i64>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub(crate) fn session_running<'a>(
    listed: impl IntoIterator<Item = (&'a str, bool)>,
    session: &str,
) -> bool {
    listed
        .into_iter()
        .any(|(id, running)| id == session && running)
}

/// Binds the record living, waits for `child`'s end, marks the record ended, then asks the core
/// to mark the agent's unfinished board duties. The core runs that step, with its own tries;
/// this side runs none. Failed capture or bind stops the child. Only a confirmed end permits undo.
/// A failed first wait does not signal a process whose ownership is now uncertain.
async fn own_child<W: SignalWatch>(
    owned: Owned<W>,
    mut child: tokio::process::Child,
) -> Result<Launched, LaunchError> {
    let Owned {
        settings,
        short_id,
        name,
        folder,
        host,
        mut signals,
        core,
    } = owned;
    bind_owned_child(&settings, &short_id, folder.as_deref(), &mut child).await?;
    // A `hylla launch` killed outright, or a failed wait, leaves the record living. A record a
    // tab started names its terminal, and the end of that tab ends it. One typed at a shell
    // names no terminal: only the pass that finds its host gone marks it, as lost. Card
    // 914d146a-fc47-4ee8-b077-538eb465c338.
    let status = match signals.wait_child(&mut child).await {
        Ok(status) => status,
        Err(err) => return Err(wait_failed(&short_id, err)),
    };
    let end = child_end(status);
    let end_write = settings
        .agent_record_mark_ended_as(&short_id, SystemTime::now().into(), end.into())
        .await
        .map(|_ended| ());
    // The host claim the record names is let go only after the ended mark was tried.
    drop(host);
    // Only an ended record frees the name, so only then is the core asked to mark its duties.
    // The ask's answer never changes the record's end.
    let board_ask = match &end_write {
        Ok(()) => Some(core.agent_ended(&short_id).await),
        Err(_) => None,
    };
    Ok(Launched {
        short_id,
        name,
        end,
        end_write,
        board_ask,
    })
}

async fn bind_owned_child<C: OwnedChild>(
    settings: &SettingsDb,
    short_id: &ShortId,
    folder: Option<&Path>,
    child: &mut C,
) -> Result<(), LaunchError> {
    let identity = match child.identity() {
        Ok(identity) => identity,
        Err(cause) => {
            return Err(bind_failed(settings, short_id, folder, child, |stop| {
                LaunchFault::CaptureChild { cause, stop }
            })
            .await);
        }
    };
    if let Err(cause) = settings
        .agent_record_bind_child(short_id, Some(identity))
        .await
    {
        return Err(bind_failed(settings, short_id, folder, child, |stop| {
            LaunchFault::Bind {
                cause: Box::new(cause),
                stop,
            }
        })
        .await);
    }
    Ok(())
}

/// The stop a failed living-state write gives, after `child` is asked to stop. A confirmed end
/// removes the starting record `short_id` and the run `folder`. An end not confirmed keeps
/// both, and the record's name, since the program may still run:
/// [`RecordState::EndNotConfirmed`].
async fn bind_failed<C: OwnedChild>(
    settings: &SettingsDb,
    short_id: &ShortId,
    folder: Option<&Path>,
    child: &mut C,
    fault: impl FnOnce(ChildStop) -> LaunchFault,
) -> LaunchError {
    let stopped = stop_child(child, STOP_WAIT).await;
    let confirmed = stopped.confirmed();
    let fault = fault(stopped);
    if confirmed {
        return undone(settings, short_id, folder, LaunchStep::Bind, fault).await;
    }
    LaunchError {
        step: LaunchStep::Bind,
        record: RecordState::EndNotConfirmed {
            short_id: short_id.clone(),
        },
        folder: None,
        source: fault,
        took_over: None,
    }
}

/// The stop a failed first wait gives. It is handed no child: a failed wait does not show that
/// the process is still this launch's, so the program is sent no signal and asked nothing. The
/// living record `short_id`, its name and the run folder are kept:
/// [`RecordState::LeftLiving`].
fn wait_failed(short_id: &ShortId, cause: std::io::Error) -> LaunchError {
    LaunchError {
        step: LaunchStep::Wait,
        record: RecordState::LeftLiving {
            short_id: short_id.clone(),
        },
        folder: None,
        source: LaunchFault::Wait { cause },
        took_over: None,
    }
}

/// The command that starts the file `program` by its absolute path with `spec`'s arguments and
/// variables, in `folder`, with the terminal's input and output. No shell reads it. When
/// `program` is the first wrapper, its arguments start with [`ChildSpec::handed_on`], each
/// word as stored.
fn command_of(program: &Path, spec: &ChildSpec, folder: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command.args(spec.handed_on());
    command.args(&spec.args);
    for (name, value) in &spec.envs {
        command.env(name, value);
    }
    command
        .current_dir(folder)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    command
}

/// The line filled with the record's values and the board entry at `board_config`, made into
/// the child, and the absolute path of the file it starts: the program, or the first wrapper.
async fn child_of(
    context: &Context<'_>,
    begun: &Begun,
    board_config: Option<&Path>,
) -> Result<(ChildSpec, PathBuf), (LaunchStep, LaunchFault)> {
    let not_text = LaunchFault::NotText {
        what: "board entry's path",
    };
    let board_config = match board_config {
        Some(path) => Some(path.to_str().ok_or((LaunchStep::Fill, not_text))?),
        None => None,
    };
    let facts = Facts {
        name: &begun.name,
        id: begun.short_id.as_str(),
        start_folder: &begun.start_folder,
        working_folder: begun.working_folder.as_deref(),
        board_config,
        prompt: begun.prompt.as_deref(),
        call: &begun.call,
    };
    let line = filled(context.settings, AgentTypeKey::Id(&begun.type_id), &facts)
        .await
        .map_err(|fault| (LaunchStep::Fill, fault))?;
    let spec = child_spec(&line, context.extra, context.home, &begun.name)
        .map_err(|fault| (LaunchStep::Fill, fault))?;
    let program =
        program_path(&spec, context.search_path).map_err(|fault| (LaunchStep::Program, fault))?;
    Ok((spec, program))
}

/// Capture and stop operate on the same owned child. It is private so a test can
/// stand in for a child whose wait fails or never answers; [`tokio::process::Child`] is the one
/// real implementation.
trait OwnedChild: Send {
    fn pid(&self) -> Option<u32>;
    fn start(&self, pid: u32) -> std::io::Result<Option<i64>>;

    fn identity(&self) -> std::io::Result<(i64, i64)> {
        let pid = self
            .pid()
            .filter(|pid| *pid > 0)
            .ok_or_else(|| std::io::Error::other("child pid unavailable"))?;
        let stamp = self
            .start(pid)?
            .ok_or_else(|| std::io::Error::other("no process for the child pid"))?;
        if stamp < 0 {
            return Err(std::io::Error::other("invalid child start stamp"));
        }
        Ok((i64::from(pid), stamp))
    }

    /// Asks this child, and nothing else, to stop.
    ///
    /// # Errors
    /// The request's own fault, as for a child that already ended.
    fn send_stop(&mut self) -> std::io::Result<()>;

    /// Waits for this child's end and reaps it.
    fn end(
        &mut self,
    ) -> impl std::future::Future<Output = std::io::Result<std::process::ExitStatus>> + Send;

    fn wait_bounded(&mut self, bound: Duration) -> impl Future<Output = ChildStop> + Send {
        wait_for_stop(self, bound)
    }
}

impl OwnedChild for tokio::process::Child {
    fn pid(&self) -> Option<u32> {
        self.id()
    }
    fn start(&self, pid: u32) -> std::io::Result<Option<i64>> {
        process_start(i32::try_from(pid).map_err(std::io::Error::other)?)
    }

    fn send_stop(&mut self) -> std::io::Result<()> {
        self.start_kill()
    }

    fn end(
        &mut self,
    ) -> impl std::future::Future<Output = std::io::Result<std::process::ExitStatus>> + Send {
        self.wait()
    }
}

/// Asks the started `child` to stop, and waits up to `bound` for its end. The wait decides
/// what the stop saw: a confirmed end with how the child ended, or an end not confirmed, with
/// why. The stop goes to this one child handle and to nothing else.
async fn stop_child<C: OwnedChild>(child: &mut C, bound: Duration) -> ChildStop {
    // WHY ignored: a child that already ended cannot be stopped; the wait below decides.
    let _ = child.send_stop();
    child.wait_bounded(bound).await
}

async fn wait_for_stop<C: OwnedChild + ?Sized>(child: &mut C, bound: Duration) -> ChildStop {
    let waited = tokio::time::timeout(bound, child.end()).await;
    match waited {
        Ok(Ok(status)) => ChildStop::Ended(child_end(status)),
        Ok(Err(err)) => ChildStop::WaitFailed(err),
        Err(_) => ChildStop::NoAnswer(bound),
    }
}

/// How `status` says the child ended.
fn child_end(status: std::process::ExitStatus) -> ChildEnd {
    use std::os::unix::process::ExitStatusExt as _;
    match (status.code(), status.signal()) {
        (Some(code), _) => ChildEnd::Exited(code),
        (None, Some(signal)) => ChildEnd::Signalled(signal),
        (None, None) => ChildEnd::Unknown,
    }
}

/// The streams that take in the terminal's interrupt, quit and hangup signals. Made at the start
/// of a launch, before its first step, so from then on none of the three ends the launch by its
/// default action. The same streams go on to the owner of the started child. A caught signal
/// goes back to its default in the child when it starts its program.
struct Signals {
    interrupt: tokio::signal::unix::Signal,
    quit: tokio::signal::unix::Signal,
    hangup: tokio::signal::unix::Signal,
}

impl Signals {
    /// Makes the three streams.
    fn take() -> std::io::Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            quit: signal(SignalKind::quit())?,
            hangup: signal(SignalKind::hangup())?,
        })
    }

    /// Waits for `child`'s end. A signal is taken in and the wait goes on: the terminal gives
    /// it to the child too, and the child decides whether it ends.
    async fn wait(
        &mut self,
        child: &mut tokio::process::Child,
    ) -> std::io::Result<std::process::ExitStatus> {
        loop {
            tokio::select! {
                status = child.wait() => return status,
                _ = self.interrupt.recv() => {}
                _ = self.quit.recv() => {}
                _ = self.hangup.recv() => {}
            }
        }
    }
}

/// The terminal's interrupt, quit and hangup signals, for a caller that shows a screen of its own
/// before and between launches. A launch takes these three in for the whole process, so after a
/// launch that came back none of them ends the process by its default action.
///
/// A caller may hold two watches. It waits on one beside its screen, with [`Self::next`], and
/// ends the process itself when a signal arrives there. The other, made first, it only asks with
/// [`Self::heard`]: a signal the waiting watch took while no screen was up is still there.
pub struct TerminalSignals(Signals);

impl TerminalSignals {
    /// Starts to hear the three signals. From this call on none of them ends the process by
    /// its default action.
    ///
    /// # Errors
    /// The signal streams cannot be made.
    pub fn watch() -> std::io::Result<Self> {
        Signals::take().map(Self)
    }

    /// Waits for the next of the three signals.
    pub async fn next(&mut self) -> StopSignal {
        self.0.next_signal(LaunchStep::Signals).await
    }

    /// The signal that arrived since the last one this gave, asked without waiting. A caller
    /// that hands this to a launch as `heard_before` makes this watch before any other watch of
    /// its own and before any start, and reads it only here.
    pub fn heard(&mut self) -> Option<StopSignal> {
        self.0.arrived(LaunchStep::Signals)
    }
}

/// Where a launch learns of the terminal's signals. It is private so a test can make a signal
/// arrive at a chosen step without sending a real one; [`Signals`] is the one real
/// implementation. Each step is named so a stand-in can choose; the real streams do not look.
trait SignalWatch: Send + 'static {
    /// The signal that has arrived by the end of `after`, asked without waiting; `None` when
    /// none has.
    fn arrived(&mut self, after: LaunchStep) -> Option<StopSignal>;

    /// Waits for the next signal while `step` runs.
    fn next_signal(&mut self, step: LaunchStep) -> impl Future<Output = StopSignal> + Send;

    /// Waits for `child`'s end. Every signal is taken in and changes nothing.
    fn wait_child(
        &mut self,
        child: &mut tokio::process::Child,
    ) -> impl Future<Output = std::io::Result<std::process::ExitStatus>> + Send;
}

impl SignalWatch for Signals {
    fn arrived(&mut self, after: LaunchStep) -> Option<StopSignal> {
        self.next_signal(after).now_or_never()
    }

    async fn next_signal(&mut self, _step: LaunchStep) -> StopSignal {
        tokio::select! {
            Some(()) = self.interrupt.recv() => StopSignal::Interrupt,
            Some(()) = self.quit.recv() => StopSignal::Quit,
            Some(()) = self.hangup.recv() => StopSignal::Hangup,
            // A closed stream brings no signal, so the watch waits on with none.
            else => std::future::pending().await,
        }
    }

    fn wait_child(
        &mut self,
        child: &mut tokio::process::Child,
    ) -> impl Future<Output = std::io::Result<std::process::ExitStatus>> + Send {
        self.wait(child)
    }
}

/// The caller's call for the one line a launch hands over when a signal stops it.
type StoppingCall<'a> = Box<dyn FnOnce(&str) + Send + 'a>;

/// The signals a launch has seen before its program starts, and the caller's one line.
struct Watch<'a, W> {
    /// Where the signals come from.
    source: W,
    /// The caller's line for a signal that arrives while a step runs; taken when it is used.
    stopping: Option<StoppingCall<'a>>,
    /// The first signal seen. Once one is seen, the launch stops after the step it is in.
    seen: Option<StopSignal>,
}

impl<W: SignalWatch> Watch<'_, W> {
    /// The first signal seen by the end of `after`: one seen before, or one asked for now,
    /// without waiting.
    fn arrived(&mut self, after: LaunchStep) -> Option<StopSignal> {
        if self.seen.is_none() {
            self.seen = self.source.arrived(after);
        }
        self.seen
    }

    /// Runs `work`, the step `step`, to its end while it watches the signals beside it. The
    /// first signal hands the caller its line at once; the step is never cut off, and later
    /// signals change nothing. A signal that is already there is seen before the step is
    /// asked, so a step that ends at once does not hide it.
    async fn during<T>(&mut self, step: LaunchStep, work: impl Future<Output = T>) -> T {
        let mut work = std::pin::pin!(work);
        loop {
            tokio::select! {
                // WHY biased: the signals are asked first, so a waiting signal is always seen.
                biased;
                signal = self.source.next_signal(step) => {
                    if self.seen.is_none() {
                        self.seen = Some(signal);
                    }
                    if let Some(stopping) = self.stopping.take() {
                        stopping(stopping_words(step));
                    }
                }
                done = &mut work => return done,
            }
        }
    }

    /// The fault a stop at `after` gives for `fault`: the signal's, when one was seen, since the
    /// person asked the launch to stop and was told it would; else `fault` itself. A fault set
    /// aside is logged.
    fn fault(&mut self, after: LaunchStep, fault: LaunchFault) -> LaunchFault {
        let Some(signal) = self.arrived(after) else {
            return fault;
        };
        tracing::warn!(
            step = %after,
            error = %fault,
            "a step failed while the launch was stopping for a signal"
        );
        LaunchFault::Signalled { signal }
    }
}

/// The line the caller is handed when a signal arrives while `step` runs. It says only where
/// the launch stops: what the stop leaves is known only once the step ends, and the stop's own
/// words say it.
fn stopping_words(step: LaunchStep) -> &'static str {
    match step {
        LaunchStep::Record => "stopping after the agent record",
        LaunchStep::Mint => "stopping after the board entry",
        LaunchStep::Fill => "stopping after the start line is filled",
        _ => "stopping after this step",
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use hylla_config::{Cascade, DATA_DIR_VAR, Layer, resolve_data_dirs};
    use hylla_settings::{
        AgentHostMark, HostLockIdentity, NewAgentRecord, ProfileName, StartEntry, StartPart,
    };
    use hylla_work::queue_holder::HolderUnknown;

    use super::*;
    use crate::agent_end::test_board;

    /// The home folder the child-spec tests resolve `$HOME` to.
    const HOME: &str = "/home/someone";

    /// A made-up before word that uses `$HOME`.
    const HOME_WORD: &str = "HYLLA_MADE_UP_DIR=$HOME/.made-up";

    /// The text of a prompt file a stopped launch must leave as it was: two lines and a
    /// non-ASCII letter.
    const PROMPT_BYTES: &[u8] = "first line\nsecond: \u{fc}ber".as_bytes();

    /// A data root under a temp folder that is removed when this is dropped; its settings; and a
    /// folder holding a stand-in `claude` and a stand-in `codex`.
    struct Fixture {
        temp: tempfile::TempDir,
        settings: SettingsDb,
        dirs: DataDirs,
        bin: PathBuf,
    }

    /// A [`Fixture`] whose settings hold the shipped start rows and agent types, seeded as a
    /// host that opened the store first would leave them.
    async fn fixture() -> Fixture {
        let f = unseeded().await;
        f.settings
            .seed_default_start_rows()
            .await
            .expect("the shipped start rows");
        f.settings
            .seed_default_agent_types()
            .await
            .expect("the shipped agent types");
        f
    }

    /// A [`Fixture`] whose settings no host has seeded: no agent type and no start row.
    async fn unseeded() -> Fixture {
        let temp = tempfile::tempdir().expect("tempdir");
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            temp.path().to_str().expect("utf8").to_owned(),
        ))));
        let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let bin = temp.path().join("bin");
        stand_in(&bin, "claude");
        stand_in(&bin, "codex");
        Fixture {
            temp,
            settings,
            dirs,
            bin,
        }
    }

    /// Puts an executable stand-in for the program `word` in `folder`. No test runs it.
    fn stand_in(folder: &Path, word: &str) {
        std::fs::create_dir_all(folder).expect("the stand-in's folder");
        let program = folder.join(word);
        std::fs::write(&program, "#!/bin/sh\nexit 3\n").expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    /// Writes `text` to `path` with `mode`.
    fn private_text(path: &Path, text: &[u8], mode: u32) {
        std::fs::write(path, text).expect("the prompt file");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("the prompt file's mode");
    }

    /// The calls of a launch whose caller notes only that the program was about to start.
    fn noting(started: &mut bool) -> LaunchCalls<'_> {
        LaunchCalls {
            starting: Box::new(move |_| *started = true),
            stopping: Box::new(|_| {}),
            heard_before: Box::new(|| None),
        }
    }

    /// The calls of a launch whose caller notes nothing.
    fn quiet() -> LaunchCalls<'static> {
        LaunchCalls {
            starting: Box::new(|_| {}),
            stopping: Box::new(|_| {}),
            heard_before: Box::new(|| None),
        }
    }

    impl Fixture {
        /// What a launch of `who` with `prompt` takes in this fixture.
        fn ask(&self, who: LaunchWho, prompt: Option<PromptFrom>) -> LaunchAsk {
            LaunchAsk {
                artifact_id: None,
                settings: self.settings.clone(),
                dirs: self.dirs.clone(),
                who,
                prompt,
                extra: Vec::new(),
                home: Some(self.temp.path().join("home")),
                program: GateProgram::new("/fixture/hylla").expect("an absolute program"),
                search_path: Some(self.bin.clone().into_os_string()),
                call: LaunchCall::default(),
            }
        }

        /// The id of the stored agent type `name`.
        async fn type_id(&self, name: &str) -> String {
            self.settings
                .agent_type_list(None)
                .await
                .expect("the types")
                .items
                .into_iter()
                .find(|row| row.declaration.name == name)
                .expect("the type is stored")
                .id
        }

        /// Stores a copy of the shipped builder type as `name`, with `profile` and `rule`. A copy
        /// whose profile is not `claude-code` keeps no model: the builder's model is a Claude one.
        async fn add_type(&self, name: &str, profile: &str, rule: &str) {
            let builder = self.type_id("builder").await;
            let mut declared = self
                .settings
                .agent_type_get(&builder)
                .await
                .expect("the builder")
                .expect("the builder is stored")
                .declaration;
            declared.name = name.to_owned();
            declared.profile = profile.to_owned();
            declared.naming_rule = rule.to_owned();
            if profile != "claude-code" {
                declared.model = String::new();
            }
            self.settings
                .agent_type_upsert(None, &declared.stated())
                .await
                .expect("the type is stored");
        }

        /// Saves a starting record of the type `type_name` that holds `name`, and its short id.
        async fn save(&self, type_name: &str, name: &str) -> ShortId {
            let short_id = ShortId::parse("abcdef").expect("a short id");
            let record = NewAgentRecord {
                short_id: short_id.clone(),
                name: name.to_owned(),
                type_id: self.type_id(type_name).await,
                terminal: None,
                start_folder: self.temp.path().to_str().expect("utf8").into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: SystemTime::now().into(),
                host: None,
            };
            self.settings
                .agent_record_save(&record)
                .await
                .expect("the record is saved");
            short_id
        }

        /// Puts [`HOME_WORD`] first in the stored claude-code profile's before text: the
        /// shipped profile uses no `$HOME`.
        async fn home_before(&self) {
            let own = ProfileName::parse("claude-code").expect("a name");
            let stored = self
                .settings
                .start_profile_get(&own)
                .await
                .expect("the profile");
            assert!(!stored.before.contains("$HOME"), "{}", stored.before);
            self.settings
                .start_profile_update(
                    &own,
                    &format!("{HOME_WORD} {}", stored.before),
                    &stored.components,
                )
                .await
                .expect("a before word that uses $HOME");
        }

        /// The stored record of `short_id`, when there is one.
        async fn record(&self, short_id: &ShortId) -> Option<AgentRecord> {
            self.settings
                .agent_record_get(short_id)
                .await
                .expect("the record read")
        }
    }

    /// The shipped builder's line, filled as a launch of `builder7` fills it.
    async fn builder_line(settings: &SettingsDb, prompt: Option<&str>) -> AgentTypeStartLine {
        let values = Values {
            name: Some("builder7"),
            id: Some("abcdef"),
            start_folder: Some("/work/start"),
            board_config: Some("/runs/agent-abcdef/claude/board.json"),
            prompt,
            ..Values::default()
        };
        settings
            .agent_type_start_line(AgentTypeKey::Name("builder"), &values)
            .await
            .expect("the builder's line")
    }

    /// The variables of `spec` whose names start with `prefix`, in order.
    fn envs_named<'a>(spec: &'a ChildSpec, prefix: &str) -> Vec<(&'a str, &'a OsStr)> {
        spec.envs
            .iter()
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|(name, value)| (name.as_str(), value.as_os_str()))
            .collect()
    }

    /// The prompt stays one word, spaces, quotes and a line break and all, and the caller's
    /// extra words go before the prompt's guard, so the prompt still follows the value of
    /// `--append-system-prompt`.
    ///
    /// Red: in `child_spec`, change
    /// `.map_or(args.len(), |extra_at| extra_at.saturating_sub(at + 1))` to
    /// `.map_or(args.len(), |_| args.len() - 1)`, which puts the extra words at the prompt.
    #[tokio::test]
    async fn child_spec_keeps_the_prompt_as_one_word_and_extra_words_before_its_guard() {
        let f = fixture().await;
        let prompt = "a b \"c\" 'd'\ne";
        let line = builder_line(&f.settings, Some(prompt)).await;
        let extra = vec!["--extra-one".to_owned(), "two".to_owned()];
        let spec = child_spec(&line, &extra, Some(Path::new(HOME)), "builder7").expect("a child");
        let guard = spec
            .args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .expect("the guard");
        assert_eq!(spec.program, "claude");
        assert_eq!(
            spec.args[guard - 2..],
            [
                "--extra-one",
                "two",
                "--append-system-prompt",
                "Your Hylla agent type is builder.",
                prompt
            ]
        );
    }

    /// Each before word is a variable on the child, its `$HOME` made the home folder given,
    /// and no before word is an argument.
    ///
    /// Red: in `child_spec`, change
    /// `envs.push((name.to_owned(), with_home(value, home)?));` to
    /// `envs.push((name.to_owned(), OsString::from(value)));`.
    #[tokio::test]
    async fn child_spec_resolves_home_and_splits_before_words() {
        let f = fixture().await;
        f.home_before().await;
        let line = builder_line(&f.settings, None).await;
        let spec = child_spec(&line, &[], Some(Path::new(HOME)), "builder7").expect("a child");
        assert_eq!(
            envs_named(&spec, "HYLLA_MADE_UP_"),
            [("HYLLA_MADE_UP_DIR", OsStr::new("/home/someone/.made-up"))]
        );
        assert_eq!(
            envs_named(&spec, "CLAUDE_"),
            [
                ("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE", OsStr::new("1")),
                ("CLAUDE_CODE_AUTO_COMPACT_WINDOW", OsStr::new("733000")),
            ]
        );
        assert_eq!(spec.program, "claude");
        assert_eq!(spec.args.first().map(String::as_str), Some("--mcp-config"));
        assert!(
            !spec.args.iter().any(|arg| arg.starts_with("CLAUDE_")),
            "a before word is no argument"
        );
    }

    /// The child gets the agent's name and type as variables, each set once from the record and
    /// the type, even when a before word sets them.
    ///
    /// Red: in `child_spec`, change
    /// `if name == AGENT_NAME_VAR || name == AGENT_TYPE_VAR {` to `if name.is_empty() {`.
    #[tokio::test]
    async fn the_child_gets_the_agents_name_and_type_as_variables() {
        let f = fixture().await;
        let mut line = builder_line(&f.settings, None).await;
        assert_eq!(line.words[0].source, LineSource::Before);
        line.words[0]
            .text
            .push_str(" HYLLA_AGENT_NAME=someone-else HYLLA_AGENT_TYPE=other");
        let spec = child_spec(&line, &[], Some(Path::new(HOME)), "builder7").expect("a child");
        assert_eq!(
            envs_named(&spec, "HYLLA_AGENT_"),
            [
                (AGENT_NAME_VAR, OsStr::new("builder7")),
                (AGENT_TYPE_VAR, OsStr::new("builder")),
            ]
        );
    }

    /// The program is found on the caller's search path. A before word that sets `PATH` sets
    /// it on the child and does not change which file starts.
    ///
    /// Red: in `program_path`, change
    /// `find_program(&spec.program, search_path).ok_or_else(|| LaunchFault::ProgramNotFound {`
    /// to `find_program(&spec.program, spec.envs.iter().find(|(name, _)| name == "PATH")
    /// .map(|(_, path)| path.as_os_str())).ok_or_else(|| LaunchFault::ProgramNotFound {`.
    #[tokio::test]
    async fn the_program_is_found_through_the_callers_path_not_a_before_word() {
        let f = fixture().await;
        let elsewhere = f.temp.path().join("elsewhere");
        stand_in(&elsewhere, "claude");
        let mut line = builder_line(&f.settings, None).await;
        line.words[0].text = format!("PATH={}", elsewhere.display());
        let spec = child_spec(&line, &[], Some(Path::new(HOME)), "builder7").expect("a child");
        assert_eq!(
            envs_named(&spec, "PATH"),
            [("PATH", elsewhere.as_os_str())],
            "the before word still sets PATH on the child"
        );
        let found = program_path(&spec, Some(f.bin.as_os_str())).expect("the program");
        assert_eq!(found, f.bin.join("claude"));
    }

    /// The child is started by the found file's absolute path, so the `PATH` a before word sets
    /// on the child cannot choose another file.
    ///
    /// Red: in `command_of`, change `let mut command = tokio::process::Command::new(program);` to
    /// `let mut command = tokio::process::Command::new(&spec.program);`.
    #[tokio::test]
    async fn the_child_is_started_by_the_found_files_absolute_path() {
        let f = fixture().await;
        let mut line = builder_line(&f.settings, None).await;
        line.words[0].text = format!("PATH={}", f.temp.path().join("elsewhere").display());
        let spec = child_spec(&line, &[], Some(Path::new(HOME)), "builder7").expect("a child");
        let found = program_path(&spec, Some(f.bin.as_os_str())).expect("the program");
        let command = command_of(&found, &spec, f.temp.path());
        assert_eq!(
            command.as_std().get_program(),
            f.bin.join("claude").as_os_str()
        );
    }

    /// The extra words go at the end of the line when the line gives no place for them: here
    /// the prompt's part drops out, and with it the place.
    ///
    /// Red: in `child_spec`, change
    /// `.map_or(args.len(), |extra_at| extra_at.saturating_sub(at + 1))` to
    /// `.map_or(0, |extra_at| extra_at.saturating_sub(at + 1))`.
    #[tokio::test]
    async fn extra_words_go_at_the_end_when_the_line_gives_no_place() {
        let f = fixture().await;
        let line = builder_line(&f.settings, None).await;
        assert_eq!(line.extra_at, None, "control: no prompt, no place");
        let extra = vec!["--extra-one".to_owned(), "two".to_owned()];
        let spec = child_spec(&line, &extra, Some(Path::new(HOME)), "builder7").expect("a child");
        assert_eq!(spec.args[spec.args.len() - 2..], ["--extra-one", "two"]);
        assert_eq!(spec.args.first().map(String::as_str), Some("--mcp-config"));
    }

    /// Only an executable file in an absolute folder of the search path is found, and a word
    /// that holds a `/` finds nothing.
    ///
    /// Red: in `find_program`, change `.filter(|folder| folder.is_absolute())` to
    /// `.filter(|_| true)`. The same test is red when `|| word.contains('/')` is dropped, or
    /// when `meta.permissions().mode() & 0o111 != 0` is made `true`.
    #[test]
    fn the_program_search_skips_relative_folders_and_files_no_one_may_run() {
        let temp = tempfile::tempdir().expect("tempdir");
        let relative = temp.path().join("relative");
        stand_in(&relative, "claude");
        let closed = temp.path().join("closed");
        stand_in(&closed, "claude");
        let no_one_may_run = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(closed.join("claude"), no_one_may_run).expect("the mode");
        let bin = temp.path().join("bin");
        stand_in(&bin, "claude");
        let here = std::env::current_dir().expect("the test's folder");
        let up: PathBuf = here.components().map(|_| "..").collect();
        let relative = up.join(relative.strip_prefix("/").expect("an absolute temp folder"));
        assert!(
            relative.join("claude").is_file(),
            "control: the relative folder holds one"
        );
        let search = std::env::join_paths([relative, closed, bin.clone()]).expect("a search path");
        assert_eq!(
            find_program("claude", Some(search.as_os_str())),
            Some(bin.join("claude"))
        );
        assert_eq!(find_program("./claude", Some(bin.as_os_str())), None);
    }

    /// A private prompt file is read whole, line breaks and all, and then removed.
    ///
    /// Red: in `take_prompt_file`, change
    /// `std::fs::remove_file(path).map_err(|err| fail(PromptFileFault::NotRemoved(err)))?;` to
    /// `let _ = path;`.
    #[test]
    fn a_prompt_file_is_read_whole_then_removed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        let text = "first line\nsecond: \u{fc} \"quoted\"\n";
        private_text(&path, text.as_bytes(), 0o600);
        let taken = take_prompt_file(&path, temp.path()).expect("the prompt");
        assert_eq!(taken, text);
        assert!(!path.exists(), "the file is removed");
    }

    /// A prompt file others may read is refused, left where it is, and its contents are not in
    /// the words.
    ///
    /// Red: in `private_file`, change `if meta.mode() & 0o077 != 0 {` to
    /// `if meta.mode() & 0o000 != 0 {`.
    #[test]
    fn a_prompt_file_open_to_others_is_refused_and_left() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        private_text(&path, b"secret-prompt-words", 0o644);
        let err = take_prompt_file(&path, temp.path()).expect_err("open to others");
        assert!(matches!(err.why, PromptFileFault::OpenToOthers), "{err:?}");
        assert!(path.exists(), "a refused file is left");
        let words = err.to_string();
        assert!(words.contains("prompt"), "{words}");
        assert!(!words.contains("secret-prompt-words"), "{words}");
    }

    /// A prompt file that is not there is refused as missing.
    ///
    /// Red: in `take_prompt_file`, change
    /// `Err(err) if err.kind() == std::io::ErrorKind::NotFound => {` to `Err(_) if false => {`.
    #[test]
    fn a_missing_prompt_file_is_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("no-such-prompt");
        let err = take_prompt_file(&path, temp.path()).expect_err("missing");
        assert!(matches!(err.why, PromptFileFault::Missing), "{err:?}");
        assert_eq!(err.path, path);
    }

    /// A prompt file whose owner is not the owner of the data folder is refused and left. The
    /// root folder stands in for a data folder another user owns.
    ///
    /// Red: in `private_file`, change `if meta.uid() != owner {` to `if false {`.
    #[test]
    fn a_prompt_file_of_another_owner_is_refused_and_left() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        private_text(&path, b"hello", 0o600);
        let err = take_prompt_file(&path, Path::new("/")).expect_err("not the owner's");
        assert!(matches!(err.why, PromptFileFault::NotYours), "{err:?}");
        assert!(path.exists(), "a refused file is left");
    }

    /// A link to a private file is refused as no regular file, and the link and its target
    /// are both left.
    ///
    /// Red: in `take_prompt_file`, change `let seen = match std::fs::symlink_metadata(path) {`
    /// to `let seen = match std::fs::metadata(path) {`.
    #[test]
    fn a_link_to_a_prompt_file_is_refused_and_left() {
        let temp = tempfile::tempdir().expect("tempdir");
        let target = temp.path().join("prompt");
        private_text(&target, b"hello", 0o600);
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("the link");
        let err = take_prompt_file(&link, temp.path()).expect_err("a link");
        assert!(matches!(err.why, PromptFileFault::NotAFile), "{err:?}");
        assert!(
            link.exists() && target.exists(),
            "the link and its target are left"
        );
    }

    /// A prompt file with a second name is refused and left: removing one name would leave its
    /// text on disk.
    ///
    /// Red: in `private_file`, change `if meta.nlink() != 1 {` to `if false {`.
    #[test]
    fn a_prompt_file_with_a_second_name_is_refused_and_left() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        private_text(&path, b"hello", 0o600);
        let second = temp.path().join("second");
        std::fs::hard_link(&path, &second).expect("the second name");
        let err = take_prompt_file(&path, temp.path()).expect_err("two names");
        assert!(matches!(err.why, PromptFileFault::Linked), "{err:?}");
        assert!(path.exists() && second.exists(), "both names are left");
    }

    /// A prompt file given by a relative path is refused.
    ///
    /// Red: in `take_prompt_file`, change `if !path.is_absolute() {` to `if false {`.
    #[test]
    fn a_relative_prompt_file_path_is_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let err = take_prompt_file(Path::new("prompt"), temp.path()).expect_err("relative");
        assert!(matches!(err.why, PromptFileFault::NotAbsolute), "{err:?}");
    }

    /// The prompt file's open does not follow a link, even to a regular file.
    ///
    /// Red: in `open_prompt`, change `.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)` to
    /// `.custom_flags(libc::O_NONBLOCK)`.
    #[test]
    fn a_link_at_the_prompt_file_open_is_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let target = temp.path().join("prompt");
        private_text(&target, b"hello", 0o600);
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("the link");
        let err = open_prompt(&link).expect_err("a link");
        assert_eq!(err.raw_os_error(), Some(libc::ELOOP), "{err:?}");
    }

    /// The prompt file's open of a named pipe returns at once, with no writer, so a pipe swapped
    /// in cannot hold the launch.
    ///
    /// Red: in `open_prompt`, change `.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)` to
    /// `.custom_flags(libc::O_NOFOLLOW)`.
    #[test]
    fn a_prompt_file_open_of_a_pipe_returns_at_once() {
        use std::os::unix::ffi::OsStrExt as _;
        let temp = tempfile::tempdir().expect("tempdir");
        let pipe = temp.path().join("pipe");
        let name = std::ffi::CString::new(pipe.as_os_str().as_bytes()).expect("no NUL");
        // SAFETY: name is a NUL-terminated path that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (sent, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sent.send(open_prompt(&pipe).is_ok());
        });
        let opened = got
            .recv_timeout(Duration::from_secs(5))
            .expect("the open returns with no writer");
        assert!(opened, "the pipe opens with no writer");
    }

    /// A prompt file one byte over the limit is refused and left with its bytes.
    ///
    /// Red: in `take_prompt_file`, change `let limit = VALUE_LIMIT as u64;` to
    /// `let limit = VALUE_LIMIT as u64 + 1;`.
    #[test]
    fn a_prompt_file_over_the_limit_is_refused_and_left() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        let text = vec![b'a'; VALUE_LIMIT + 1];
        private_text(&path, &text, 0o600);
        let err = take_prompt_file(&path, temp.path()).expect_err("too large");
        assert!(matches!(err.why, PromptFileFault::TooLarge), "{err:?}");
        assert_eq!(std::fs::read(&path).expect("the file is left"), text);
    }

    /// A prompt file of exactly the limit is taken.
    ///
    /// Red: in `take_prompt_file`, change `if opened.len() > limit {` to
    /// `if opened.len() >= limit {`.
    #[test]
    fn a_prompt_file_at_the_limit_is_taken() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        private_text(&path, &vec![b'a'; VALUE_LIMIT], 0o600);
        let taken = take_prompt_file(&path, temp.path()).expect("the prompt");
        assert_eq!(taken.len(), VALUE_LIMIT);
        assert!(!path.exists(), "the file is removed");
    }

    /// A prompt file that is not UTF-8 is refused and left.
    ///
    /// Red: in `take_prompt_file`, change
    /// `let text = String::from_utf8(bytes).map_err(|_| fail(PromptFileFault::NotText))?;` to
    /// `let text = String::from_utf8_lossy(&bytes).into_owned();`.
    #[test]
    fn a_prompt_file_that_is_not_text_is_refused_and_left() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("prompt");
        private_text(&path, &[0xff, 0xfe, 0x00], 0o600);
        let err = take_prompt_file(&path, temp.path()).expect_err("not text");
        assert!(matches!(err.why, PromptFileFault::NotText), "{err:?}");
        assert!(path.exists(), "a refused file is left");
    }

    /// A prompt for a type whose profile has no place for one is refused before anything is
    /// saved: no record, no short id given, and nothing started.
    ///
    /// Red: in `filled`, change `if facts.prompt.is_some() && !line.has_prompt_place {` to
    /// `if false {`.
    #[tokio::test]
    async fn a_prompt_with_no_place_is_refused_before_anything_is_saved() {
        let f = fixture().await;
        let only_program = StartEntry {
            component: ProfileName::parse("claude-program").expect("a name"),
            optional: false,
        };
        f.settings
            .start_profile_create(
                &ProfileName::parse("no-prompt").expect("a name"),
                "",
                &[only_program],
            )
            .await
            .expect("the profile");
        f.add_type("quiet", "no-prompt", "{type}{n}").await;
        let who = LaunchWho::Type {
            name: "quiet".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let prompt = Some(PromptFrom::Text("hello".to_owned()));
        let mut started = false;
        let err = launch_agent(f.ask(who, prompt), noting(&mut started))
            .await
            .expect_err("no place for the prompt");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::NoneSaved)
        );
        assert!(
            matches!(
                &err.source,
                LaunchFault::NoPlaceForPrompt { type_name } if type_name == "quiet"
            ),
            "{err:?}"
        );
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// A draw refused by the type's rule stops the launch with nothing saved and nothing
    /// started: the rule has no counter, and its one name is held.
    ///
    /// Red: in `draw_stop_record`, change `_ => RecordState::NoneSaved,` to
    /// `_ => RecordState::NotConfirmed,`.
    #[tokio::test]
    async fn a_failed_draw_starts_nothing() {
        let f = fixture().await;
        f.add_type("solo", "claude-code", "lead").await;
        let held = f.save("solo", "lead").await;
        let who = LaunchWho::Type {
            name: "solo".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut started = false;
        let err = launch_agent(f.ask(who, None), noting(&mut started))
            .await
            .expect_err("no free name");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::NoneSaved)
        );
        assert!(
            matches!(
                &err.source,
                LaunchFault::Draw(draw) if matches!(**draw, AgentStartError::Name(_))
            ),
            "{err:?}"
        );
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert_eq!(given.into_iter().collect::<Vec<_>>(), [held]);
    }

    /// A saved name whose record is living is refused, and the record is left as found.
    ///
    /// Red: in `starting_only`, change `if record.state != AgentState::Starting {` to
    /// `if false {`.
    #[tokio::test]
    async fn a_saved_name_that_is_living_is_refused() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        f.settings
            .agent_record_mark_living(&short_id)
            .await
            .expect("living");
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let err = launch_agent(f.ask(who, None), quiet())
            .await
            .expect_err("living");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::LeftAsFound)
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::NotStarting {
                    state: AgentState::Living,
                    ..
                }
            ),
            "{err:?}"
        );
        let record = f.record(&short_id).await.expect("the record is kept");
        assert_eq!(record.state, AgentState::Living);
    }

    // At the environment read the old launcher already has its record. Simulate
    // the opener dying and another launch taking over the still-hidden tab.
    struct TabEnvironment<'a> {
        exported: Option<String>,
        replace: Option<(&'a Fixture, NewAgentRecord)>,
    }

    struct HiddenTab;
    impl hylla_settings::AgentLiveness for HiddenTab {
        fn process_start(&self, _: i32) -> std::io::Result<Option<i64>> {
            unreachable!()
        }
        fn terminal_running(&self, _: &str) -> std::io::Result<bool> {
            Ok(false)
        }
    }

    impl TerminalIdentity for TabEnvironment<'_> {
        async fn exported(&self) -> Option<String> {
            if let Some((f, new)) = &self.replace {
                let saved = f
                    .settings
                    .agent_record_save_taking_over(new, &f.dirs, HiddenTab)
                    .await
                    .expect("replace");
                assert!(
                    matches!(saved, hylla_settings::NameSave::Saved { .. }),
                    "{saved:?}"
                );
            }
            self.exported.clone()
        }
    }

    #[tokio::test]
    async fn a_tab_needs_its_own_namespace_and_number_and_must_win_the_bind() {
        for case in ["missing", "namespace", "number", "late bind"] {
            let f = fixture().await;
            let id = f.save("builder", "seed").await;
            let mut old = f.record(&id).await.expect("seed").agent;
            old.name = "builder9".into();
            old.short_id = ShortId::parse("aaaaaa").expect("id");
            old.terminal = Some("desktop-7".into());
            f.settings.agent_record_save(&old).await.expect("start");
            let ids = hylla_sessions::ids::IdFile::at(f.temp.path());
            let mut new = old.clone();
            new.short_id = ShortId::parse("bbbbbb").expect("id");
            new.terminal = Some("desktop-8".into());
            let env = TabEnvironment {
                exported: match case {
                    "missing" => None,
                    "namespace" => Some("another.7".into()),
                    "number" => Some(ids.identity(8).expect("identity")),
                    _ => Some(ids.identity(7).expect("identity")),
                },
                replace: (case == "late bind").then_some((&f, new.clone())),
            };
            let who = LaunchWho::Saved {
                name: old.name.clone(),
            };
            let prompt = PromptFrom::File(
                f.temp
                    .path()
                    .join("hylla-prompts/hylla-prompt-desktop-7.txt"),
            );
            let mut started = false;
            let signals = StandInSignals {
                after: None,
                during: None,
                count: 0,
            };
            let err =
                launch_in_terminal(f.ask(who, Some(prompt)), noting(&mut started), signals, env)
                    .await
                    .expect_err(case);
            assert!(!started);
            assert_eq!(err.record, RecordState::LeftAsFound, "{case}: {err}");
            let held = f
                .settings
                .agent_record_holding_name("builder9")
                .await
                .expect("read")
                .expect("holder");
            if case == "late bind" {
                assert!(matches!(err.source, LaunchFault::BindSavedHost(_)), "{err}");
                assert_eq!(held.agent.short_id, new.short_id);
            } else {
                assert!(matches!(err.source, LaunchFault::WrongTerminal), "{err}");
                assert_eq!(held.agent.short_id, old.short_id);
            }
            assert!(held.agent.host.is_none());
        }
    }

    #[tokio::test]
    async fn a_late_tab_command_cannot_take_a_shell_replacement_by_name() {
        let f = fixture().await;
        let id = f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".into(),
        };
        let prompt = PromptFrom::File(
            f.temp
                .path()
                .join("hylla-prompts/hylla-prompt-desktop-7.txt"),
        );
        let mut started = false;
        let err = launch_agent(f.ask(who, Some(prompt)), noting(&mut started))
            .await
            .expect_err("wrong terminal");
        assert_eq!(
            (err.step, err.record),
            (LaunchStep::Record, RecordState::LeftAsFound)
        );
        assert!(!started);
        assert!(
            f.record(&id)
                .await
                .expect("replacement")
                .agent
                .host
                .is_none()
        );
    }

    /// A line refused after a saved name is read removes the starting record, and says so: the
    /// prompt starts with a dash and has no `--` before it.
    ///
    /// Red: in `saved_start`, in the `Err((step, fault))` arm of `let line = match checked {`,
    /// change `return Err(undone(context.settings, &short_id, None, step, fault).await);` to
    /// `return Err(stop(step, RecordState::LeftAsFound, fault));`.
    #[tokio::test]
    async fn a_refused_line_after_a_saved_name_is_read_removes_the_record() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let prompt = Some(PromptFrom::Text("-x".to_owned()));
        let err = launch_agent(f.ask(who, prompt), quiet())
            .await
            .expect_err("a refused line");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::Removed)
        );
        assert!(err.to_string().contains("record: removed"), "{err}");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
    }

    /// A prompt file refused on the saved path removes the starting record, says so, and leaves
    /// the file.
    ///
    /// Red: in `saved_start`, in the `Err(fault)` arm of
    /// `let prompt = match prompt_text(prompt, context.dirs) {`, change
    /// `return Err(undone(context.settings, &short_id, None, step, fault).await);` to
    /// `return Err(stop(step, RecordState::LeftAsFound, fault));`.
    #[tokio::test]
    async fn a_refused_prompt_file_on_the_saved_path_removes_the_record() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let path = f.temp.path().join("prompt");
        private_text(&path, b"hello", 0o644);
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let prompt = Some(PromptFrom::File(path.clone()));
        let err = launch_agent(f.ask(who, prompt), quiet())
            .await
            .expect_err("a refused file");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::PromptFile, &RecordState::Removed)
        );
        assert!(err.to_string().contains("record: removed"), "{err}");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
        assert!(path.exists(), "the refused file is left");
    }

    /// A program word not on the search path stops a new start before anything is saved.
    ///
    /// Red: in `new_start`, change `context.check_program(&line).map_err(none)?;` to
    /// `let _ = &line;`.
    #[tokio::test]
    async fn a_program_missing_on_a_new_start_saves_nothing() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, None);
        ask.search_path = None;
        let mut started = false;
        let err = launch_agent(ask, noting(&mut started))
            .await
            .expect_err("no program");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Program, &RecordState::NoneSaved)
        );
        assert!(
            matches!(&err.source, LaunchFault::ProgramNotFound { word } if word == "claude"),
            "{err:?}"
        );
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// Every way into a launch finds the shipped agent types and start rows on a store no host
    /// has seeded: the type list holds the builder, the start rows hold its profile, a preview
    /// and a save fill its line, and a launch gets past the line to the program search.
    ///
    /// Red: drop the `settings_ready` call from `launch_types`, `launch_rows`,
    /// `launch_preview`, `save_call` or `launch_watched`, and that way in finds no agent type.
    #[tokio::test]
    async fn every_way_into_a_launch_finds_the_shipped_rows_on_a_store_no_host_seeded() {
        for way in ["types", "rows", "preview", "save", "launch"] {
            let f = unseeded().await;
            let who = LaunchWho::Type {
                name: "builder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: None,
            };
            let found: Result<(), String> = match way {
                "types" => launch_types(&f.settings)
                    .await
                    .map_err(|err| err.to_string())
                    .and_then(|types| {
                        types
                            .iter()
                            .any(|t| t.name == "builder")
                            .then_some(())
                            .ok_or_else(|| format!("no builder in {types:?}"))
                    }),
                "rows" => crate::launch_rows::launch_rows(&f.settings, f.temp.path())
                    .await
                    .map_err(|err| err.to_string())
                    .and_then(|rows| {
                        rows.profiles
                            .iter()
                            .any(|p| p.name.as_str() == "claude-code")
                            .then_some(())
                            .ok_or_else(|| format!("no claude-code profile in {rows:?}"))
                    }),
                "preview" => launch_preview(&f.ask(who, None))
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "save" => {
                    let mut ask = f.ask(who, None);
                    ask.call = LaunchCall {
                        words: vec!["6.2=plan".to_owned()],
                        ..LaunchCall::default()
                    };
                    let mine = CallSave {
                        profile: Some("mine".to_owned()),
                        ..CallSave::default()
                    };
                    save_call(&ask, &mine)
                        .await
                        .map(|_| ())
                        .map_err(|err| err.to_string())
                }
                _ => {
                    let mut ask = f.ask(who, None);
                    ask.search_path = None;
                    match launch_agent(ask, quiet()).await {
                        Err(err) if matches!(err.source, LaunchFault::ProgramNotFound { .. }) => {
                            Ok(())
                        }
                        Err(err) => Err(err.to_string()),
                        Ok(_) => Err("a launch with no search path ran".to_owned()),
                    }
                }
            };
            assert_eq!(found, Ok(()), "{way}");
        }
    }

    /// A preview of the shipped builder with the `codex` profile asked for shows the codex
    /// profile's words, the type's own model in them, and says which profile it used, in place
    /// of which. The control is the same preview with no profile asked for.
    ///
    /// Red: in `filled`, change `.agent_type_start_line_with(key, &values, profile.as_ref(), &edits)`
    /// to `.agent_type_start_line_with(key, &values, None, &edits)`.
    #[tokio::test]
    async fn a_preview_with_another_profile_shows_that_profiles_words() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let prompt = Some(PromptFrom::Text("hello".to_owned()));
        let own = launch_preview(&f.ask(who.clone(), prompt.clone()))
            .await
            .expect("a preview");
        assert_eq!(
            (own.profile.as_str(), own.type_profile.as_str()),
            ("claude-code", "claude-code")
        );
        let mut ask = f.ask(who, prompt);
        ask.call.profile = Some("codex".to_owned());
        let call = launch_preview(&ask).await.expect("a preview");
        assert_eq!(
            (call.profile.as_str(), call.type_profile.as_str()),
            ("codex", "claude-code")
        );
        let shown: Vec<(&str, &str)> = call
            .words
            .iter()
            .map(|word| match &word.source {
                LineSource::Before => ("before", word.text.as_str()),
                LineSource::Component(name) => (name.as_str(), word.text.as_str()),
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("codex-program", "codex"),
                ("codex-model", "--model=claude-opus-5-5"),
                ("codex-first-prompt", "--"),
                ("codex-first-prompt", "hello"),
            ]
        );
        assert_eq!(
            call.lines()[1],
            "start profile codex, asked for this launch in place of the type's own claude-code"
        );
        assert_eq!(call.program, PreviewProgram::Found(f.bin.join("codex")));
    }

    /// A start profile no row has stops a new start at its line, naming the profile, before
    /// any record is saved or any short id is given; a preview is refused the same way.
    ///
    /// Red: in `SettingsDb::agent_type_start_line_with`, change `Some(name) => name,` to
    /// `Some(_) => ProfileName::parse("claude-code").expect("a name"),`.
    #[tokio::test]
    async fn an_unknown_profile_is_refused_and_saves_no_record() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, None);
        ask.call.profile = Some("no-such-profile".to_owned());
        let previewed = launch_preview(&ask).await.expect_err("an unknown profile");
        assert_eq!(
            (previewed.step, &previewed.record),
            (LaunchStep::Line, &RecordState::NoneSaved)
        );
        let mut started = false;
        let err = launch_agent(ask, noting(&mut started))
            .await
            .expect_err("an unknown profile");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::NoneSaved)
        );
        assert!(
            err.to_string()
                .contains("no start profile named \"no-such-profile\""),
            "{err}"
        );
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");

        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut blank = f.ask(who, None);
        blank.call.profile = Some("  ".to_owned());
        let err = launch_preview(&blank).await.expect_err("a blank profile");
        assert!(
            matches!(err.source, LaunchFault::ProfileNameBlank),
            "{err:?}"
        );
    }

    /// A preview with the launch's own model, `--set` and `--word` tags each word they changed
    /// as changed for this launch, and no other word. Control: the same preview with no call
    /// tags none.
    ///
    /// Red: in `LaunchPreview::lines`, change `(false, true) => " (changed for this launch)",`
    /// to `(false, true) => "",`.
    #[tokio::test]
    async fn a_preview_tags_each_word_the_launchs_call_changed() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let own = launch_preview(&f.ask(who.clone(), None))
            .await
            .expect("a preview");
        assert!(
            own.lines()
                .iter()
                .all(|line| !line.contains("changed for this launch")),
            "{:?}",
            own.lines()
        );
        let mut ask = f.ask(who, None);
        ask.call = LaunchCall {
            model: Some("claude-made-up-1".to_owned()),
            set: vec!["CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=0".to_owned()],
            words: vec!["6.2=plan".to_owned()],
            ..LaunchCall::default()
        };
        let call = launch_preview(&ask).await.expect("a preview");
        let tagged: Vec<String> = call
            .lines()
            .into_iter()
            .filter(|line| line.contains("changed for this launch"))
            .collect();
        assert_eq!(
            tagged,
            [
                "before (changed for this launch): \"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=0 \
                 CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000\"",
                "claude-model (changed for this launch): \"claude-made-up-1\"",
                "claude-permission-mode (changed for this launch): \"plan\"",
            ]
        );
        assert!(
            call.lines()
                .contains(&"claude-permission-mode: \"--permission-mode\"".to_owned()),
            "{:?}",
            call.lines()
        );
    }

    /// `save_call` saves the edited call of a new start as a start profile and starts nothing:
    /// a preview from the saved profile with no changes shows the changed word as stored. A
    /// save not in its form and a taken name stop at the save, with none saved.
    ///
    /// Red: in `save_call`, pass `&LaunchCall::default()` to `store_call` in place of the
    /// new start's call.
    #[tokio::test]
    async fn a_new_starts_edited_call_is_saved_as_a_profile_and_nothing_starts() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who.clone(), None);
        ask.call = LaunchCall {
            words: vec!["6.2=plan".to_owned()],
            ..LaunchCall::default()
        };
        let mine = CallSave {
            profile: Some("mine".to_owned()),
            ..CallSave::default()
        };
        let saved = save_call(&ask, &mine).await.expect("the save");
        let real = std::fs::canonicalize(f.temp.path()).expect("the real folder");
        let key = real.to_str().expect("utf8");
        assert_eq!(
            saved.lines(),
            [
                format!("saved start component \"mine-claude-permission-mode\" for project {key}"),
                format!("saved start profile \"mine\" for project {key}"),
            ]
        );
        let records = f.settings.agent_record_list(None).await.expect("records");
        assert!(records.items.is_empty(), "a save starts nothing");

        let mut from_saved = f.ask(who, None);
        from_saved.call.profile = Some("mine".to_owned());
        let previewed = launch_preview(&from_saved).await.expect("a preview");
        assert!(
            previewed
                .lines()
                .contains(&"mine-claude-permission-mode: \"plan\"".to_owned()),
            "{:?}",
            previewed.lines()
        );

        let refused = save_call(&ask, &mine).await.expect_err("the name is taken");
        assert_eq!(refused.step, LaunchStep::Save);
        assert_eq!(refused.record, RecordState::NoneSaved);
        assert!(
            matches!(refused.source, LaunchFault::Save(_)),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("--replace"), "{refused}");
        let bad = CallSave {
            components: vec!["six:x".to_owned()],
            ..CallSave::default()
        };
        let refused = save_call(&ask, &bad).await.expect_err("not in its form");
        assert!(
            matches!(refused.source, LaunchFault::SaveAsk(_)),
            "{refused:?}"
        );
    }

    /// A launch reads its start rows by the project its start folder is in, and never its
    /// repository file: a component the file names keeps the user's words, a file that does not
    /// read stops nothing, and the preview names the project. A save goes to that project's
    /// rows, so a launch in another folder does not read it; with `user` it goes to the user's
    /// rows, which every folder reads.
    ///
    /// Red: in `start_scope`, return `StartScope::user()` first, and the save lands in the
    /// user's rows.
    #[tokio::test]
    async fn a_launch_reads_and_saves_the_rows_of_the_project_it_runs_in() {
        let f = fixture().await;
        let root = f.temp.path().join("project");
        let start = root.join("crates/one");
        std::fs::create_dir_all(&start).expect("the start folder");
        std::fs::create_dir_all(root.join(".git")).expect("the project's .git");
        std::fs::create_dir_all(root.join(".hylla")).expect("the project's own folder");
        std::fs::write(
            root.join(hylla_settings::REPO_FILE),
            r#"{"version": 1, "start_components": [{"name": "claude-permission-mode",
                "declaration": {"words": [[{"text": "--permission-mode"}], [{"text": "plan"}]]}}]}"#,
        )
        .expect("the repository file");
        let real = std::fs::canonicalize(root.join(".git")).expect("the real git folder");
        let key = real.to_str().expect("utf8").to_owned();
        let who = |folder: &Path| LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: folder.to_path_buf(),
            agent_name: None,
        };
        let previewed = launch_preview(&f.ask(who(&start), None))
            .await
            .expect("a preview");
        let lines = previewed.lines();
        assert!(
            lines.contains(&"claude-permission-mode: \"auto\"".to_owned()),
            "the repository file is not read: {lines:?}"
        );
        assert_eq!(previewed.project.as_deref(), Some(key.as_str()));
        assert_eq!(previewed.repo_file, None);
        assert_eq!(previewed.profile_home, RowHome::User);
        assert!(
            lines[2].starts_with(&format!(
                "rows for project {key}, repository file not read: start profile claude-code"
            )),
            "{}",
            lines[2]
        );

        let mut ask = f.ask(who(&start), None);
        ask.call.words = vec!["6.2=default".to_owned()];
        let mine = CallSave {
            profile: Some("mine".to_owned()),
            ..CallSave::default()
        };
        let saved = save_call(&ask, &mine).await.expect("the save");
        assert_eq!(
            saved.lines(),
            [
                format!("saved start component \"mine-claude-permission-mode\" for project {key}"),
                format!("saved start profile \"mine\" for project {key}"),
            ]
        );
        let other = f.temp.path().join("other");
        std::fs::create_dir_all(&other).expect("another folder");
        let mut elsewhere = f.ask(who(&other), None);
        elsewhere.call.profile = Some("mine".to_owned());
        launch_preview(&elsewhere)
            .await
            .expect_err("another project does not read it");
        let mut here = f.ask(who(&root), None);
        here.call.profile = Some("mine".to_owned());
        let read = launch_preview(&here).await.expect("its project reads it");
        assert_eq!(read.profile_home, RowHome::Project);

        let everywhere = CallSave {
            profile: Some("everywhere".to_owned()),
            user: true,
            ..CallSave::default()
        };
        save_call(&ask, &everywhere).await.expect("the save");
        elsewhere.call.profile = Some("everywhere".to_owned());
        let read = launch_preview(&elsewhere)
            .await
            .expect("every folder reads it");
        assert_eq!(read.profile_home, RowHome::User);

        std::fs::write(root.join(hylla_settings::REPO_FILE), "not json").expect("a bad file");
        launch_preview(&f.ask(who(&start), None))
            .await
            .expect("a file that is not read stops nothing");
    }

    /// The key of a launch's start rows in `folder`.
    fn start_rows_key(folder: &Path) -> Option<String> {
        start_scope(folder.to_str().expect("utf8"))
            .project_key()
            .map(str::to_owned)
    }

    /// A main checkout and a linked worktree of one repository, made by hand in `temp`: the
    /// main checkout's `.git` folder, with the worktree's git folder `worktrees/w1` below it,
    /// and the worktree's `.git` file naming that folder. Returns both roots and the real path
    /// of the common git folder as text.
    fn repository_with_a_worktree(temp: &Path) -> (PathBuf, PathBuf, String) {
        let main = temp.join("main");
        let admin = main.join(".git/worktrees/w1");
        std::fs::create_dir_all(&admin).expect("the worktree's git folder");
        std::fs::write(admin.join("commondir"), "../..\n").expect("its commondir");
        let lane = temp.join("lane");
        std::fs::create_dir_all(lane.join("crates/one")).expect("the worktree");
        std::fs::write(lane.join(".git"), format!("gitdir: {}\n", admin.display()))
            .expect("the worktree's .git file");
        let common = std::fs::canonicalize(main.join(".git"))
            .expect("the real common folder")
            .to_str()
            .expect("utf8")
            .to_owned();
        (main, lane, common)
    }

    /// A git repository is one project for its start rows: its main checkout, a linked worktree
    /// and a folder below the worktree all key it by the real path of its common git folder.
    ///
    /// Red: in `start_scope`, change `common_git_folder(&root).unwrap_or(root)` to `root`, and
    /// each worktree keys a project of its own.
    #[test]
    fn every_worktree_of_one_repository_keys_one_project() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (main, lane, common) = repository_with_a_worktree(temp.path());
        assert_eq!(start_rows_key(&main).as_deref(), Some(common.as_str()));
        assert_eq!(start_rows_key(&lane).as_deref(), Some(common.as_str()));
        assert_eq!(
            start_rows_key(&lane.join("crates/one")).as_deref(),
            Some(common.as_str())
        );
    }

    /// A worktree's `gitdir:` line may name its git folder relative to the worktree's root, and
    /// its `commondir` file may name the common folder by an absolute path; a git folder with
    /// no `commondir` file is the common folder itself.
    ///
    /// Red: in `common_git_folder`, change `root.join(named)` to `PathBuf::from(named)`, and
    /// the relative line does not resolve, so the worktree keys itself.
    #[test]
    fn a_relative_gitdir_line_resolves_from_the_worktrees_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (main, _, common) = repository_with_a_worktree(temp.path());
        let admin = main.join(".git/worktrees/w2");
        std::fs::create_dir_all(&admin).expect("the second worktree's git folder");
        std::fs::write(admin.join("commondir"), format!("{common}\n")).expect("its commondir");
        let lane = temp.path().join("lane2");
        std::fs::create_dir_all(&lane).expect("the second worktree");
        std::fs::write(lane.join(".git"), "gitdir: ../main/.git/worktrees/w2\n")
            .expect("a relative .git file");
        assert_eq!(start_rows_key(&lane).as_deref(), Some(common.as_str()));

        let alone = temp.path().join("alone-git");
        std::fs::create_dir_all(&alone).expect("a git folder of its own");
        let bare = temp.path().join("bare");
        std::fs::create_dir_all(&bare).expect("a folder whose git folder has no commondir");
        std::fs::write(bare.join(".git"), "gitdir: ../alone-git").expect("its .git file");
        let real = std::fs::canonicalize(&alone).expect("the real git folder");
        assert_eq!(start_rows_key(&bare).as_deref(), real.to_str());
    }

    /// Two repositories are two projects, and a folder outside git keys a project of its own by
    /// its real path.
    ///
    /// Red: in `common_git_folder`, return `Some(PathBuf::from("/"))` first, and every folder
    /// keys one project.
    #[test]
    fn another_repository_and_a_folder_outside_git_key_their_own_projects() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (main, _, common) = repository_with_a_worktree(temp.path());
        let other = temp.path().join("other");
        std::fs::create_dir_all(other.join(".git")).expect("another repository");
        let other_key = start_rows_key(&other).expect("a project");
        assert_ne!(other_key, common);
        assert_eq!(start_rows_key(&main).as_deref(), Some(common.as_str()));
        let plain = temp.path().join("plain");
        std::fs::create_dir_all(&plain).expect("a folder outside git");
        let real = std::fs::canonicalize(&plain).expect("the real folder");
        assert_eq!(start_rows_key(&plain).as_deref(), real.to_str());
    }

    /// A `.git` file that does not read as a worktree's keys the root by its own real path, and
    /// the launch goes on: a file with no `gitdir:` line, an empty line, a line naming a folder
    /// that is not there, and a `commondir` naming one.
    ///
    /// Red: in `start_scope`, change `common_git_folder(&root).unwrap_or(root)` to
    /// `common_git_folder(&root).unwrap_or_default()`, and each key is empty.
    #[test]
    fn a_git_file_that_does_not_read_keys_the_root_by_itself() {
        let temp = tempfile::tempdir().expect("tempdir");
        let admin = temp.path().join("admin");
        std::fs::create_dir_all(&admin).expect("a git folder");
        std::fs::write(admin.join("commondir"), "../no-such-common\n")
            .expect("a commondir to nowhere");
        let cases = [
            ("no-line", "not a git file".to_owned()),
            ("empty", "gitdir:   \n".to_owned()),
            (
                "gone",
                format!("gitdir: {}\n", temp.path().join("no-such-git").display()),
            ),
            ("no-common", format!("gitdir: {}\n", admin.display())),
        ];
        for (name, text) in cases {
            let root = temp.path().join(name);
            std::fs::create_dir_all(&root).expect("a root");
            std::fs::write(root.join(".git"), text).expect("a .git file");
            let real = std::fs::canonicalize(&root).expect("the real root");
            assert_eq!(start_rows_key(&root).as_deref(), real.to_str(), "{name}");
        }
    }

    /// A save of a saved start whose start folder Hylla made is refused unless it asks for the
    /// user's rows: that folder is its own project, which no later launch finds. With `user` the
    /// save lands in the user's rows.
    ///
    /// Red: in `save_call`, change `if made && !asked.user` to `if false`, and the save lands
    /// in rows keyed by the made folder.
    #[tokio::test]
    async fn a_save_in_a_folder_hylla_made_needs_the_users_rows() {
        let f = fixture().await;
        let short_id = ShortId::parse("abcdef").expect("a short id");
        let made = f.temp.path().join("made");
        std::fs::create_dir_all(&made).expect("the made folder");
        let record = NewAgentRecord {
            short_id: short_id.clone(),
            name: "ana".to_owned(),
            type_id: f.type_id("builder").await,
            terminal: None,
            start_folder: made.to_str().expect("utf8").into(),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: SystemTime::now().into(),
            host: None,
        };
        f.settings
            .agent_record_save(&record)
            .await
            .expect("the record is saved");
        let ask = f.ask(
            LaunchWho::Saved {
                name: "ana".to_owned(),
            },
            None,
        );
        let project = CallSave {
            profile: Some("lost".to_owned()),
            ..CallSave::default()
        };
        let refused = save_call(&ask, &project)
            .await
            .expect_err("a made folder is no project");
        assert!(
            matches!(refused.source, LaunchFault::SaveInMadeFolder { .. }),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("--user"), "{refused}");
        let user = CallSave {
            profile: Some("kept".to_owned()),
            user: true,
            ..CallSave::default()
        };
        save_call(&ask, &user).await.expect("the save");
        f.settings
            .start_profile_get(&ProfileName::parse("kept").expect("a name"))
            .await
            .expect("the user's rows hold it");
        assert!(
            f.settings
                .start_profile_get(&ProfileName::parse("lost").expect("a name"))
                .await
                .is_err(),
            "nothing of the refused save was written"
        );
        let record = f.record(&short_id).await.expect("the record stays");
        assert_eq!(record.state, AgentState::Starting);
    }

    /// A save of a start whose start folder is in no project is refused unless it asks for the
    /// user's rows, and never falls back to the user's rows unasked.
    ///
    /// Red: in `store_call`, drop the `scope.project_key().is_none()` check, and the save lands
    /// in the user's rows, which every project reads.
    #[tokio::test]
    async fn a_save_in_no_project_needs_the_users_rows() {
        let f = fixture().await;
        let short_id = ShortId::parse("abcdef").expect("a short id");
        let gone = f.temp.path().join("gone");
        let record = NewAgentRecord {
            short_id: short_id.clone(),
            name: "ana".to_owned(),
            type_id: f.type_id("builder").await,
            terminal: None,
            start_folder: gone.to_str().expect("utf8").into(),
            hylla_made_start_folder: false,
            working_folder: None,
            started_at: SystemTime::now().into(),
            host: None,
        };
        f.settings
            .agent_record_save(&record)
            .await
            .expect("the record is saved");
        let ask = f.ask(
            LaunchWho::Saved {
                name: "ana".to_owned(),
            },
            None,
        );
        let project = CallSave {
            profile: Some("lost".to_owned()),
            ..CallSave::default()
        };
        let refused = save_call(&ask, &project)
            .await
            .expect_err("a folder that is not there is in no project");
        assert!(
            matches!(refused.source, LaunchFault::SaveInNoProject { .. }),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("--user"), "{refused}");
        assert!(
            f.settings
                .start_profile_get(&ProfileName::parse("lost").expect("a name"))
                .await
                .is_err(),
            "nothing of the refused save was written"
        );
        let user = CallSave {
            profile: Some("kept".to_owned()),
            user: true,
            ..CallSave::default()
        };
        save_call(&ask, &user).await.expect("the save");
        f.settings
            .start_profile_get(&ProfileName::parse("kept").expect("a name"))
            .await
            .expect("the user's rows hold it");
    }

    /// A saved start's save uses the call its record keeps, and leaves the record as found.
    ///
    /// Red: in `save_call`, pass `&ask.call` to `store_call` for a saved start.
    #[tokio::test]
    async fn a_saved_starts_save_uses_the_kept_call_and_leaves_the_record() {
        let f = fixture().await;
        let short_id = f.save("builder", "ana").await;
        let kept = KeptCall {
            call: LaunchCall {
                model: Some("claude-made-up-1".to_owned()),
                ..LaunchCall::default()
            },
            layout: None,
        };
        f.settings
            .agent_record_set_launch_call(&short_id, &kept)
            .await
            .expect("a kept call");
        let ask = f.ask(
            LaunchWho::Saved {
                name: "ana".to_owned(),
            },
            None,
        );
        let save = CallSave {
            profile: Some("kept".to_owned()),
            user: true,
            ..CallSave::default()
        };
        save_call(&ask, &save).await.expect("the save");
        let profile = f
            .settings
            .start_profile_get(&ProfileName::parse("kept").expect("a name"))
            .await
            .expect("the saved profile");
        assert_eq!(profile.model, "claude-made-up-1");
        let record = f.record(&short_id).await.expect("the record stays");
        assert_eq!(record.state, AgentState::Starting);
    }

    /// A call that does not fit is refused at the line before anything is saved, with its
    /// reason: a place the profile does not have, and a change not in its flag's form.
    ///
    /// Red: in `filled`, change `let edits = facts.call.edits().map_err(LaunchFault::Call)?;`
    /// to `let edits = hylla_settings::LineEdits::default();`, and the bad form passes.
    #[tokio::test]
    async fn a_call_that_does_not_fit_is_refused_with_its_reason_and_saves_nothing() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        for (call, words) in [
            (
                LaunchCall {
                    drops: vec!["9".to_owned()],
                    ..LaunchCall::default()
                },
                "--drop names place 9, and the start profile has 8",
            ),
            (
                LaunchCall {
                    uses: vec!["two=claude-name".to_owned()],
                    ..LaunchCall::default()
                },
                "--use number 1 is not <place>=<component>",
            ),
        ] {
            let mut ask = f.ask(who.clone(), None);
            ask.call = call;
            let mut started = false;
            let err = launch_agent(ask, noting(&mut started))
                .await
                .expect_err("the call does not fit");
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Line, &RecordState::NoneSaved)
            );
            assert!(err.to_string().contains(words), "{err}");
            assert!(!started, "nothing started");
        }
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// A saved start keeps each part of the kept call it does not give; a kept place change
    /// counted against places that have changed since is refused with the way out, and the
    /// record stays; a reset or new place changes start without the kept ones.
    ///
    /// Red: in `saved_line`, change
    /// `Some(kept) if kept.as_ref() != Some(&line.layout) => Err(LaunchFault::KeptCallMoved {`
    /// to `Some(kept) if false => Err(LaunchFault::KeptCallMoved {`, and the moved layout is not
    /// refused.
    #[tokio::test]
    async fn a_kept_place_change_holds_only_for_the_places_it_was_counted_against() {
        let f = fixture().await;
        let short_id = f.save("builder", "b9").await;
        let saved = LaunchWho::Saved {
            name: "b9".to_owned(),
        };
        let layout = builder_line(&f.settings, None).await.layout;
        let keep = |layout: Option<CallLayout>| KeptCall {
            call: LaunchCall {
                words: vec!["6.2=plan".to_owned()],
                ..LaunchCall::default()
            },
            layout,
        };
        let preview = |call: LaunchCall| {
            let mut ask = f.ask(saved.clone(), None);
            ask.call = call;
            async move { launch_preview(&ask).await }
        };
        let tagged = |previewed: &LaunchPreview| -> Vec<String> {
            previewed
                .lines()
                .into_iter()
                .filter(|line| line.contains("changed for this launch"))
                .collect()
        };
        let plan = "claude-permission-mode (changed for this launch): \"plan\"".to_owned();

        f.settings
            .agent_record_set_launch_call(&short_id, &keep(Some(layout.clone())))
            .await
            .expect("a kept call");
        let model_only = LaunchCall {
            model: Some("claude-made-up-1".to_owned()),
            ..LaunchCall::default()
        };
        let previewed = preview(model_only.clone()).await.expect("a preview");
        assert_eq!(
            tagged(&previewed),
            [
                "claude-model (changed for this launch): \"claude-made-up-1\"".to_owned(),
                plan.clone()
            ],
            "a model alone keeps the kept place change"
        );

        let mut moved = layout.clone();
        moved.0[0].updated_at = "2000-01-01T00:00:00Z".to_owned();
        for stale in [Some(moved), None] {
            f.settings
                .agent_record_set_launch_call(&short_id, &keep(stale))
                .await
                .expect("a kept call");
            let refused = preview(model_only.clone())
                .await
                .expect_err("the places moved");
            assert!(
                matches!(&refused.source, LaunchFault::KeptCallMoved { name } if name == "b9"),
                "{refused}"
            );
            assert!(refused.to_string().contains("--reset-call"), "{refused}");
            let reset = LaunchCall {
                reset: true,
                ..LaunchCall::default()
            };
            let fresh = preview(reset)
                .await
                .expect("a reset starts from the type's own line");
            assert!(tagged(&fresh).is_empty(), "{:?}", tagged(&fresh));
            let given = LaunchCall {
                words: vec!["6.2=default".to_owned()],
                ..LaunchCall::default()
            };
            let anew = preview(given).await.expect("new place changes");
            assert_eq!(
                tagged(&anew),
                ["claude-permission-mode (changed for this launch): \"default\""]
            );
        }

        let mut ask = f.ask(saved, None);
        ask.call = model_only;
        let mut started = false;
        let err = launch_agent(ask, noting(&mut started))
            .await
            .expect_err("the kept call no longer fits");
        assert!(
            matches!(err.source, LaunchFault::KeptCallMoved { .. }),
            "{err}"
        );
        assert_eq!(err.record, RecordState::LeftAsFound);
        assert!(!started);
        assert!(f.record(&short_id).await.is_some(), "the record stays");
    }

    /// A kept `--word` at a place a kept `--use` filled counts the words of the component put
    /// in, so a later change to that component refuses the start, as a change to one of the
    /// profile's own does, and the record stays.
    ///
    /// Red: in `layout_of`, change `for component in named.chain(put_in) {` to
    /// `for component in named {`, and the layout holds no stamp of the used component.
    #[tokio::test]
    async fn a_kept_word_change_at_a_used_component_holds_only_while_that_component_stays() {
        let f = fixture().await;
        let short_id = f.save("builder", "b9").await;
        let mode = ProfileName::parse("mode-of-b9").expect("a name");
        let words = |raw: &[&str]| -> Vec<Vec<StartPart>> {
            raw.iter()
                .map(|word| vec![StartPart::Text((*word).to_owned())])
                .collect()
        };
        f.settings
            .start_component_create(&mode, &words(&["--permission-mode", "auto"]))
            .await
            .expect("the component is stored");
        let call = LaunchCall {
            uses: vec!["6=mode-of-b9".to_owned()],
            words: vec!["6.2=plan".to_owned()],
            ..LaunchCall::default()
        };
        let values = Values {
            name: Some("b9"),
            id: Some("abcdef"),
            start_folder: Some("/work/start"),
            board_config: Some("/runs/agent-abcdef/claude/board.json"),
            ..Values::default()
        };
        let layout = f
            .settings
            .agent_type_start_line_with(
                AgentTypeKey::Name("builder"),
                &values,
                None,
                &call.edits().expect("the call reads"),
            )
            .await
            .expect("the builder's line with the call")
            .layout;
        assert!(
            layout
                .0
                .last()
                .is_some_and(|stamp| stamp.component == "mode-of-b9"),
            "{layout:?}"
        );
        f.settings
            .agent_record_set_launch_call(
                &short_id,
                &KeptCall {
                    call,
                    layout: Some(layout),
                },
            )
            .await
            .expect("a kept call");
        let saved = LaunchWho::Saved {
            name: "b9".to_owned(),
        };
        let held = launch_preview(&f.ask(saved.clone(), None))
            .await
            .expect("the kept call fits");
        assert!(
            held.lines()
                .iter()
                .any(|line| line == "mode-of-b9 (changed for this launch): \"plan\""),
            "{:?}",
            held.lines()
        );

        f.settings
            .start_component_update(&mode, &words(&["--verbose", "--permission-mode", "auto"]))
            .await
            .expect("the component changes");
        let refused = launch_preview(&f.ask(saved.clone(), None))
            .await
            .expect_err("the used component moved");
        assert!(
            matches!(&refused.source, LaunchFault::KeptCallMoved { name } if name == "b9"),
            "{refused}"
        );
        let mut started = false;
        let err = launch_agent(f.ask(saved, None), noting(&mut started))
            .await
            .expect_err("the kept call no longer fits");
        assert!(
            matches!(err.source, LaunchFault::KeptCallMoved { .. }),
            "{err}"
        );
        assert_eq!(err.record, RecordState::LeftAsFound);
        assert!(!started);
        assert!(f.record(&short_id).await.is_some(), "the record stays");
    }

    /// A kept call this build cannot read refuses a saved start at the record, with the way
    /// out, and leaves the record; a reset does not read the kept call and starts the line.
    ///
    /// Red: where a saved start reads its call, change
    /// `Err(fault) => return Err(stop(LaunchStep::Record, RecordState::LeftAsFound, fault)),` to
    /// `Err(fault) => return Err(undone(context.settings, &short_id, None, LaunchStep::Record, fault).await),`,
    /// and the start removes the record.
    #[tokio::test]
    async fn a_kept_call_this_build_cannot_read_refuses_the_start_and_leaves_the_record() {
        let f = fixture().await;
        let short_id = f.save("builder", "b9").await;
        f.settings
            .agent_record_set_launch_call_text(&short_id, r#"{"call":{},"from_a_later_build":1}"#)
            .await
            .expect("the text is stored");
        let saved = LaunchWho::Saved {
            name: "b9".to_owned(),
        };
        let refused = launch_preview(&f.ask(saved.clone(), None))
            .await
            .expect_err("the kept call does not read");
        assert!(
            matches!(&refused.source, LaunchFault::KeptCallUnread { name, .. } if name == "b9"),
            "{refused}"
        );
        assert_eq!(refused.step, LaunchStep::Record);
        assert!(refused.to_string().contains("--reset-call"), "{refused}");

        let mut started = false;
        let err = launch_agent(f.ask(saved.clone(), None), noting(&mut started))
            .await
            .expect_err("the kept call does not read");
        assert!(
            matches!(err.source, LaunchFault::KeptCallUnread { .. }),
            "{err}"
        );
        assert_eq!(err.step, LaunchStep::Record);
        assert_eq!(err.record, RecordState::LeftAsFound);
        assert!(!started);
        assert!(f.record(&short_id).await.is_some(), "the record stays");

        let mut reset = f.ask(saved, None);
        reset.call = LaunchCall {
            reset: true,
            ..LaunchCall::default()
        };
        launch_preview(&reset)
            .await
            .expect("a reset starts from the type's own line");
    }

    /// A kept call that uses no place change and no longer makes a line is the kept call's
    /// fault: a kept `--unset` of a name the profile has since stopped setting, and a kept
    /// `--profile` whose profile was since deleted. Each refuses the start with the way out,
    /// leaves the record, and a reset then starts from the type's own line.
    ///
    /// Red: in `saved_line`, change `) if saved.uses_kept => Err(LaunchFault::KeptCallUnfit {`
    /// to `) if false => Err(LaunchFault::KeptCallUnfit {`, and the start removes the record.
    #[tokio::test]
    async fn a_kept_call_with_no_place_change_that_no_longer_fits_leaves_the_record() {
        let own = ProfileName::parse("claude-code").expect("a name");
        let copy = ProfileName::parse("claude-copy").expect("a name");
        let unset = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
        let kept_calls = [
            LaunchCall {
                unset: vec![unset.to_owned()],
                ..LaunchCall::default()
            },
            LaunchCall {
                profile: Some(copy.as_str().to_owned()),
                ..LaunchCall::default()
            },
        ];
        for kept in kept_calls {
            let f = fixture().await;
            let stored = f
                .settings
                .start_profile_get(&own)
                .await
                .expect("the profile");
            assert!(stored.before.contains(unset), "{}", stored.before);
            f.settings
                .start_profile_create(&copy, &stored.before, &stored.components)
                .await
                .expect("a copy of the profile");
            let short_id = f.save("builder", "b9").await;
            f.settings
                .agent_record_set_launch_call(
                    &short_id,
                    &KeptCall {
                        call: kept,
                        layout: None,
                    },
                )
                .await
                .expect("a kept call");
            let saved = LaunchWho::Saved {
                name: "b9".to_owned(),
            };
            launch_preview(&f.ask(saved.clone(), None))
                .await
                .expect("control: the kept call fits before the profiles change");
            let before: Vec<&str> = stored
                .before
                .split(' ')
                .filter(|word| !word.starts_with(&format!("{unset}=")))
                .collect();
            f.settings
                .start_profile_update(&own, &before.join(" "), &stored.components)
                .await
                .expect("the profile no longer sets the name");
            assert!(
                f.settings
                    .start_profile_delete(&copy)
                    .await
                    .expect("the copy is deleted")
            );
            let mut started = false;
            let err = launch_agent(f.ask(saved.clone(), None), noting(&mut started))
                .await
                .expect_err("the kept call no longer fits");
            assert!(
                matches!(&err.source, LaunchFault::KeptCallUnfit { name, .. } if name == "b9"),
                "{err}"
            );
            assert!(err.to_string().contains("--reset-call"), "{err}");
            assert_eq!(err.record, RecordState::LeftAsFound);
            assert!(!started);
            assert!(f.record(&short_id).await.is_some(), "the record stays");
            let mut reset = f.ask(saved, None);
            reset.call = LaunchCall {
                reset: true,
                ..LaunchCall::default()
            };
            launch_preview(&reset)
                .await
                .expect("a reset starts from the type's own line");
        }
    }

    /// A kept call that does not read names the way out.
    ///
    /// Red: in `LaunchFault::KeptCallUnread`'s words, drop `give --reset-call`.
    #[test]
    fn an_unread_kept_call_names_the_reset() {
        let fault = LaunchFault::KeptCallUnread {
            name: "b9".to_owned(),
            cause: Box::new(SettingsError::CorruptRow(
                "a field it does not know".to_owned(),
            )),
        };
        let words = fault.to_string();
        assert!(words.contains("agent b9's record"), "{words}");
        assert!(words.contains("--reset-call"), "{words}");
    }

    /// A preview names each part of the stored line the launch's own call took out whole: an
    /// emptied before text and a dropped place, which no word shows.
    ///
    /// Red: in `LaunchPreview::lines`, drop the loop over `self.taken_out`.
    #[tokio::test]
    async fn a_preview_names_what_the_call_takes_out_whole() {
        let f = fixture().await;
        let own = ProfileName::parse("claude-code").expect("a name");
        let stored = f
            .settings
            .start_profile_get(&own)
            .await
            .expect("the profile");
        let unset = stored
            .before
            .split(' ')
            .filter_map(|word| word.split_once('=').map(|(name, _)| name.to_owned()))
            .collect();
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, None);
        ask.call = LaunchCall {
            unset,
            drops: vec!["3".to_owned()],
            ..LaunchCall::default()
        };
        let previewed = launch_preview(&ask).await.expect("a preview");
        let taken: Vec<String> = previewed
            .lines()
            .into_iter()
            .filter(|line| line.contains("taken out for this launch"))
            .collect();
        assert_eq!(
            taken,
            [
                "before (taken out for this launch): every name it set is unset".to_owned(),
                format!(
                    "{} (taken out for this launch): place 3 is dropped",
                    stored.components[2].component
                ),
            ]
        );
    }

    /// A program word not on the search path, after a saved name is read, removes the starting
    /// record and says so.
    ///
    /// Red: in `saved_start`, change
    /// `Ok(line) => context.check_program(&line).map(|()| line),` to `Ok(line) => Ok(line),`.
    #[tokio::test]
    async fn a_program_missing_on_the_saved_path_removes_the_record() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let mut ask = f.ask(who, None);
        ask.search_path = None;
        let err = launch_agent(ask, quiet()).await.expect_err("no program");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Program, &RecordState::Removed)
        );
        assert!(err.to_string().contains("record: removed"), "{err}");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
    }

    /// A child's end says how the program ended, gives the exit status the command ends
    /// with (the program's own code, 128 and the number for a signal, and 1 for an end that
    /// could not be read) and the end the agent's record keeps, an unread end as unknown and
    /// never as exit 0. The end line names the agent, and a failed end write after it.
    ///
    /// Red: in `ChildEnd::exit_status`, change
    /// `Self::Signalled(signal) => u8::try_from(signal + SIGNAL_BASE).unwrap_or(u8::MAX),` to
    /// `Self::Signalled(signal) => u8::try_from(signal).unwrap_or(u8::MAX),`.
    #[test]
    fn a_child_end_says_how_it_ended_and_gives_its_exit_status() {
        for (end, words, status, kept) in [
            (ChildEnd::Exited(0), "exit 0", 0, AgentExit::Exited(0)),
            (ChildEnd::Exited(7), "exit 7", 7, AgentExit::Exited(7)),
            (
                ChildEnd::Signalled(15),
                "signal 15",
                143,
                AgentExit::Signalled(15),
            ),
            (
                ChildEnd::Unknown,
                "no exit code or signal was read",
                1,
                AgentExit::Unknown,
            ),
        ] {
            assert_eq!(
                (end.to_string(), end.exit_status(), AgentExit::from(end)),
                (words.to_owned(), status, kept),
                "{end:?}"
            );
        }
        let short_id = ShortId::parse("abcdef").expect("a short id");
        let mut launched = Launched {
            short_id,
            name: "builder7".to_owned(),
            end: ChildEnd::Exited(7),
            end_write: Ok(()),
            board_ask: Some(Ok(())),
        };
        assert_eq!(launched.to_string(), "builder7 ended: exit 7");
        launched.board_ask = Some(Err("no core listens".to_owned()));
        let line = launched.to_string();
        assert!(
            line.starts_with("builder7 ended: exit 7; BOARD DUTIES LEFT UNMARKED: "),
            "{line}"
        );
        for part in ["builder7 (abcdef)", "no core listens"] {
            assert!(line.contains(part), "{line}");
        }
        launched.board_ask = None;
        launched.end_write = Err(SettingsError::CorruptRow("the end".to_owned()));
        let line = launched.to_string();
        assert!(
            line.starts_with("builder7 ended: exit 7; its record was not marked ended: "),
            "{line}"
        );
        assert!(line.contains("the end"), "{line}");
    }

    /// A before word that uses `$HOME` is refused, in the core's words, when no home folder is
    /// given, before anything is saved. A line with no `$HOME` needs no home folder. On a saved
    /// start the record is left as found.
    ///
    /// Red: in `with_home`, change `return Err(LaunchFault::NoHome);` to
    /// `return Ok(OsString::from(value));`. Also red: in `saved_start`, change
    /// `Err((step, fault @ LaunchFault::NoHome)) => {` to
    /// `Err((step, fault @ LaunchFault::NoHome)) if false => {`.
    #[tokio::test]
    async fn a_before_word_with_home_and_no_home_given_is_refused() {
        let f = fixture().await;
        f.home_before().await;
        let line = builder_line(&f.settings, None).await;
        let err = child_spec(&line, &[], None, "builder7").expect_err("no home folder");
        assert!(matches!(err, LaunchFault::NoHome), "{err:?}");
        let mut plain = line.clone();
        plain.words[0].text = "A=1".to_owned();
        child_spec(&plain, &[], None, "builder7").expect("no $HOME, so no home folder is needed");

        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, None);
        ask.home = None;
        let mut started = false;
        let err = launch_agent(ask, noting(&mut started))
            .await
            .expect_err("no home folder");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::NoneSaved)
        );
        assert!(matches!(err.source, LaunchFault::NoHome), "{err:?}");
        assert!(err.to_string().contains("$HOME"), "{err}");
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");

        let short_id = f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let mut ask = f.ask(who, None);
        ask.home = None;
        let err = launch_agent(ask, quiet())
            .await
            .expect_err("no home folder");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::LeftAsFound)
        );
        assert!(
            f.record(&short_id).await.is_some(),
            "the saved record is kept"
        );
    }

    /// How a stand-in child's wait answers.
    #[derive(Debug, Clone, Copy)]
    enum Answer {
        /// The wait fails with an error.
        Fails,
        /// The wait never answers.
        Never,
        /// The fake clock has reached the stop bound.
        TimedOut,
        /// The wait reaps a child that the kill signal ended.
        Exits,
    }

    /// A stand-in for a started child. It is no process, so its stop request goes nowhere: the
    /// request always fails, as for a child that already ended, and the wait answers as told.
    struct StandInChild {
        answer: Answer,
        stops: usize,
        stamp: std::io::Result<Option<i64>>,
    }

    impl StandInChild {
        fn new(answer: Answer) -> Self {
            Self {
                answer,
                stops: 0,
                stamp: Err(std::io::Error::other("process table denied")),
            }
        }
    }

    impl OwnedChild for StandInChild {
        fn pid(&self) -> Option<u32> {
            Some(42)
        }
        fn start(&self, pid: u32) -> std::io::Result<Option<i64>> {
            assert_eq!(pid, 42);
            self.stamp
                .as_ref()
                .copied()
                .map_err(|e| std::io::Error::other(e.to_string()))
        }

        fn send_stop(&mut self) -> std::io::Result<()> {
            self.stops += 1;
            Err(std::io::Error::other("the stand-in has no process to stop"))
        }

        fn end(
            &mut self,
        ) -> impl std::future::Future<Output = std::io::Result<std::process::ExitStatus>> + Send
        {
            use std::os::unix::process::ExitStatusExt as _;
            let answer = self.answer;
            Box::pin(async move {
                match answer {
                    Answer::Fails => Err(std::io::Error::other("the stand-in's wait fails")),
                    Answer::Never | Answer::TimedOut => std::future::pending().await,
                    Answer::Exits => Ok(std::process::ExitStatus::from_raw(KILL_SIGNAL)),
                }
            })
        }

        async fn wait_bounded(&mut self, bound: Duration) -> ChildStop {
            if matches!(self.answer, Answer::TimedOut) {
                assert_eq!(bound, STOP_WAIT);
                return ChildStop::NoAnswer(bound);
            }
            wait_for_stop(self, bound).await
        }
    }

    /// The kill signal's number, which a stop sends.
    const KILL_SIGNAL: i32 = 9;

    /// The longest any wait of these tests takes before it fails.
    const BOUND: Duration = Duration::from_secs(10);

    /// How often a bounded poll looks again.
    #[cfg(target_os = "macos")]
    const POLL: Duration = Duration::from_millis(20);

    /// Whether the record `short_id` reaches `want` within [`BOUND`].
    #[cfg(target_os = "macos")]
    async fn reaches(f: &Fixture, short_id: &ShortId, want: AgentState) -> bool {
        let deadline = tokio::time::Instant::now() + BOUND;
        loop {
            if f.record(short_id)
                .await
                .is_some_and(|record| record.state == want)
            {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// A run folder with one file in it, as a mint leaves one.
    fn run_folder(f: &Fixture) -> PathBuf {
        let folder = f.temp.path().join("agent-run");
        std::fs::create_dir_all(&folder).expect("the run folder");
        std::fs::write(folder.join("board.json"), b"{}").expect("the run folder's file");
        folder
    }

    /// A stop whose wait fails has not seen the child end, even though it asked the child to
    /// stop.
    ///
    /// Red: in `stop_child`, change `Ok(Err(err)) => ChildStop::WaitFailed(err),` to
    /// `Ok(Err(_err)) => ChildStop::Ended(ChildEnd::Unknown),`.
    #[tokio::test]
    async fn a_wait_that_fails_after_the_stop_is_not_an_exit() {
        let mut child = StandInChild::new(Answer::Fails);
        let stopped = stop_child(&mut child, STOP_WAIT).await;
        assert!(matches!(stopped, ChildStop::WaitFailed(_)), "{stopped:?}");
        assert!(!stopped.confirmed(), "{stopped:?}");
        assert_eq!(child.stops, 1, "the stop was asked once");
        assert!(
            stopped.to_string().contains("could not be confirmed"),
            "{stopped}"
        );
    }

    mod real_wait {
        use super::*;

        /// A stop whose wait never answers ends at its bound, with the end not confirmed. The bound
        /// here is short so the test is quick; the outer bound is the test's own.
        ///
        /// Red: in `stop_child`, change
        /// `let waited = tokio::time::timeout(bound, child.end()).await;` to
        /// `let waited = Ok::<_, tokio::time::error::Elapsed>(child.end().await);`.
        #[tokio::test]
        async fn a_wait_that_never_answers_ends_at_the_bound() {
            let mut child = StandInChild::new(Answer::Never);
            let bound = Duration::from_millis(50);
            let stopped = tokio::time::timeout(BOUND, stop_child(&mut child, bound))
                .await
                .expect("the stop ends at its own bound");
            assert!(
                matches!(stopped, ChildStop::NoAnswer(waited) if waited == bound),
                "{stopped:?}"
            );
            assert!(!stopped.confirmed(), "{stopped:?}");
            assert_eq!(child.stops, 1, "the stop was asked once");
        }
    }

    #[tokio::test]
    async fn child_capture_failure_stops_only_the_owned_child_and_releases_only_after_reap() {
        for confirmed in [true, false] {
            let f = fixture().await;
            let id = f.save("builder", "builder9").await;
            let host = AgentHost::claim(f.dirs.agent_hosts().path.as_std_path()).expect("host");
            f.settings
                .agent_record_bind_host(&id, &host)
                .await
                .expect("bind host");
            let folder = run_folder(&f);
            let mut child = StandInChild::new(if confirmed {
                Answer::Exits
            } else {
                Answer::TimedOut
            });
            let err = bind_owned_child(&f.settings, &id, Some(&folder), &mut child)
                .await
                .expect_err("no stamp");
            assert_eq!(err.step, LaunchStep::Bind);
            assert!(err.to_string().contains("process table denied"), "{err}");
            assert!(child.stops > 0, "the owned handle must be stopped");
            if confirmed {
                assert!(
                    err.to_string()
                        .contains("the name is free; try launching again"),
                    "{err}"
                );
                assert_eq!(err.record, RecordState::Removed);
                assert!(f.record(&id).await.is_none());
                assert!(!folder.exists());
            } else {
                assert!(!err.to_string().contains("name is free"));
                assert!(err.to_string().contains("could not be confirmed"), "{err}");
                assert_eq!(
                    err.record,
                    RecordState::EndNotConfirmed {
                        short_id: id.clone()
                    }
                );
                let kept = f.record(&id).await.expect("kept");
                assert!(kept.holds_name);
                assert_eq!(kept.state, AgentState::Starting);
                assert!(folder.exists());
            }
        }
    }

    #[tokio::test]
    async fn child_capture_requires_a_process_and_keeps_the_exact_stamp() {
        for stamp in [None, Some(123)] {
            let f = fixture().await;
            let id = f.save("builder", "builder9").await;
            let mut child = StandInChild::new(Answer::Exits);
            child.stamp = Ok(stamp);
            let result = bind_owned_child(&f.settings, &id, None, &mut child).await;
            if stamp.is_some() {
                result.expect("bound");
                assert_eq!(
                    f.settings
                        .agent_child_identity(&id)
                        .await
                        .expect("identity"),
                    Some((42, 123))
                );
                assert_eq!(
                    f.record(&id).await.expect("living").state,
                    AgentState::Living
                );
            } else {
                assert!(result.expect_err("gone").to_string().contains("no process"));
                assert!(f.record(&id).await.is_none());
            }
        }
    }

    /// A failed bind whose stop could not confirm the program's end keeps the starting record,
    /// its name and the run folder, and says so with the short id.
    ///
    /// Red: in `bind_failed`, change `let confirmed = stopped.confirmed();` to
    /// `let confirmed = true;`.
    #[tokio::test]
    async fn a_failed_bind_with_an_unconfirmed_stop_keeps_the_record_and_the_folder() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let folder = run_folder(&f);
        let mut child = StandInChild::new(Answer::Fails);
        let cause = SettingsError::CorruptRow("the bind".to_owned());
        let err = bind_failed(
            &f.settings,
            &short_id,
            Some(folder.as_path()),
            &mut child,
            |stop| LaunchFault::Bind {
                cause: Box::new(cause),
                stop,
            },
        )
        .await;
        let kept = RecordState::EndNotConfirmed {
            short_id: short_id.clone(),
        };
        assert_eq!((err.step, &err.record), (LaunchStep::Bind, &kept));
        assert!(err.folder.is_none(), "the folder was not touched: {err}");
        let words = err.to_string();
        assert!(words.contains("could not be confirmed"), "{words}");
        assert!(words.contains(short_id.as_str()), "{words}");
        let record = f.record(&short_id).await.expect("the record is kept");
        assert_eq!(record.state, AgentState::Starting);
        assert!(folder.join("board.json").exists(), "the run folder is kept");
    }

    /// The control: a failed bind whose stop confirmed the program's end removes the starting
    /// record and the run folder.
    ///
    /// Red: in `bind_failed`, change `if confirmed {` to `if false {`.
    #[tokio::test]
    async fn a_failed_bind_with_a_confirmed_stop_removes_them() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let folder = run_folder(&f);
        let mut child = StandInChild::new(Answer::Exits);
        let cause = SettingsError::CorruptRow("the bind".to_owned());
        let err = bind_failed(
            &f.settings,
            &short_id,
            Some(folder.as_path()),
            &mut child,
            |stop| LaunchFault::Bind {
                cause: Box::new(cause),
                stop,
            },
        )
        .await;
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Bind, &RecordState::Removed)
        );
        assert!(
            matches!(err.folder, Some(FolderLeft::Removed)),
            "the folder was removed: {err}"
        );
        assert!(err.to_string().contains("it ended (signal 9)"), "{err}");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
        assert!(!folder.exists(), "the run folder is gone");
    }

    /// A failed first wait leaves the record living, with its name, and says that no signal was
    /// sent and the end is not known. The branch is handed no child, so it can ask nothing of
    /// the program.
    ///
    /// Red: in `wait_failed`, change `record: RecordState::LeftLiving {` to
    /// `record: RecordState::EndNotConfirmed {`.
    #[tokio::test]
    async fn a_failed_first_wait_sends_no_signal_and_leaves_the_record_living() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        f.settings
            .agent_record_mark_living(&short_id)
            .await
            .expect("living");
        let err = wait_failed(&short_id, std::io::Error::other("the first wait"));
        let living = RecordState::LeftLiving {
            short_id: short_id.clone(),
        };
        assert_eq!((err.step, &err.record), (LaunchStep::Wait, &living));
        let words = err.to_string();
        assert!(words.contains("no signal was sent"), "{words}");
        assert!(words.contains("its end is not known"), "{words}");
        let record = f.record(&short_id).await.expect("the record is kept");
        assert_eq!(record.state, AgentState::Living);
        assert!(record.holds_name, "{record:?}");
    }

    /// Puts a stand-in for the program `word` in `folder` that waits for the file `gate`, writes
    /// `gate.seen` once it saw the gate, then exits 0. It gives up after about thirty seconds, so
    /// a failed test leaves no program behind.
    #[cfg(target_os = "macos")]
    fn waiting_stand_in(folder: &Path, word: &str, gate: &Path) {
        let gate = gate.to_str().expect("utf8");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$$\" > '{gate}.pid'\ni=0\nwhile [ ! -e '{gate}' ] && [ $i -lt 600 ]; do sleep 0.05; \
             i=$((i+1)); done\n[ -e '{gate}' ] && : > '{gate}.seen'\nexit 0\n"
        );
        let program = folder.join(word);
        std::fs::write(&program, script).expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_failed_saved_host_claim_releases_the_name() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let id = f.save("coder", "ana").await;
        stand_in(&f.bin, "codex");
        let hosts = f.dirs.agent_hosts().path;
        std::fs::create_dir_all(hosts.parent().unwrap()).unwrap();
        std::fs::write(hosts, b"not a directory").unwrap();
        let err = launch_agent(f.ask(saved_ana(), None), quiet())
            .await
            .unwrap_err();
        assert!(matches!(err.source, LaunchFault::HostClaim(_)), "{err}");
        assert_eq!(err.record, RecordState::Removed);
        assert!(f.record(&id).await.is_none());
    }

    /// A short folder for a test daemon's socket: a unix socket path is capped near 104 bytes on
    /// macOS.
    fn socket_dir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("hl")
            .tempdir()
            .expect("tempdir")
    }

    /// Serves a session daemon on `socket` in this process, as a stand-in for the core: its
    /// ended handler sends each short id it is asked about on `heard` and takes the ask. It
    /// starts no process; its thread ends with this test's own process.
    fn fake_core(socket: &Path, heard: std::sync::mpsc::Sender<String>) {
        use hylla_sessions::serve::{ServeHook, Start, serve_with};
        let wait = Duration::from_secs(5);
        let daemon = hylla_sessions::Daemon::bind(hylla_sessions::Config {
            socket: socket.to_owned(),
            client_write_timeout: wait,
            open_timeout: wait,
            input_timeout: wait,
            relaunch: None,
        })
        .expect("bind a daemon");
        let heard = std::sync::Mutex::new(heard);
        let handler: hylla_sessions::serve::EndedHandler = Box::new(move |ask: AgentEndedAsk| {
            // WHY ignored: the receiver is gone only once the check has already failed.
            let _ = heard
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send(ask.short_id);
            AgentEndedAnswer::Taken {
                words: "taken".to_owned(),
            }
        });
        let (set, was_set) = std::sync::mpsc::channel();
        let hook = ServeHook::new(move |context| {
            // WHY ignored: the receiver is gone only once the check has already failed.
            let _ = set.send(context.ended_slot().answer_with(handler).is_ok());
            None
        });
        let socket = socket.to_owned();
        std::thread::spawn(move || {
            // WHY ignored: a daemon that stops serving fails the check that talks to it.
            let _ = serve_with(daemon, &socket, Start::Serve, Some(hook));
        });
        assert_eq!(was_set.recv_timeout(wait), Ok(true), "no handler was set");
    }

    /// The owner of `child`, the started stand-in of the record `short_id` of `builder9`, that
    /// asks `core` once the program ends.
    fn owned_by(f: &Fixture, short_id: &ShortId, core: CoreSocket) -> Owned<StandInSignals> {
        Owned {
            settings: f.settings.clone(),
            short_id: short_id.clone(),
            name: "builder9".to_owned(),
            folder: None,
            host: None,
            signals: StandInSignals {
                after: None,
                during: None,
                count: 0,
            },
            core: Box::new(core),
        }
    }

    /// The stand-in `codex` of `f`, started.
    fn stand_in_child(f: &Fixture) -> tokio::process::Child {
        tokio::process::Command::new(f.bin.join("codex"))
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("the stand-in starts")
    }

    /// `signalled`, which every saved-path stop calls, removes only the short id it is given.
    /// A short id is never given twice, so once that record is gone and another start holds the
    /// same name under a new short id, the stop leaves the new record.
    ///
    /// Red: in `agent_record_remove_failed_start` in hylla-settings, change
    /// `WHERE short_id = ?1 AND state = ?2` to `WHERE (short_id = ?1 OR 1) AND state = ?2`.
    #[tokio::test]
    async fn a_saved_stop_leaves_the_record_that_holds_the_name_now() {
        let f = fixture().await;
        let read = f.save("builder", "builder9").await;
        let mut again = f.record(&read).await.expect("the read record").agent;
        f.settings
            .agent_record_remove_failed_start(&read)
            .await
            .expect("the read record goes");
        again.short_id = ShortId::parse("ghjkmn").expect("a short id");
        f.settings
            .agent_record_save(&again)
            .await
            .expect("another start saves the name");

        let step = LaunchStep::Record;
        let err = signalled(&f.settings, &read, None, step, StopSignal::Interrupt).await;

        let left = RecordState::NotRemoved {
            short_id: read.clone(),
        };
        assert_eq!((err.step, &err.record), (step, &left), "{err}");
        let now = f
            .record(&again.short_id)
            .await
            .expect("the new record is kept");
        assert_eq!(now.state, AgentState::Starting);
        assert!(now.holds_name, "the new record still holds the name");
    }

    /// A stand-in for the signal streams. It sends no real signal: an interrupt is found at the
    /// question after one chosen step, or arrives while one chosen step runs, as often as told.
    struct StandInSignals {
        /// The step after which the question finds an interrupt.
        after: Option<LaunchStep>,
        /// The step while which interrupts arrive.
        during: Option<LaunchStep>,
        /// How many interrupts arrive while that step runs.
        count: usize,
    }

    impl SignalWatch for StandInSignals {
        fn arrived(&mut self, after: LaunchStep) -> Option<StopSignal> {
            (self.after == Some(after)).then_some(StopSignal::Interrupt)
        }

        fn next_signal(&mut self, step: LaunchStep) -> impl Future<Output = StopSignal> + Send {
            let due = self.during == Some(step) && self.count > 0;
            if due {
                self.count -= 1;
            }
            async move {
                if due {
                    StopSignal::Interrupt
                } else {
                    std::future::pending().await
                }
            }
        }

        fn wait_child(
            &mut self,
            child: &mut tokio::process::Child,
        ) -> impl Future<Output = std::io::Result<std::process::ExitStatus>> + Send {
            child.wait()
        }
    }

    /// A signal that is already there is seen though the step ends at its first poll.
    ///
    /// Red: in `Watch::during`, remove the line `biased;`: the step's branch then wins about
    /// half of the rounds, so one of the 64 rounds sees no signal.
    #[tokio::test]
    async fn a_signal_already_there_is_seen_though_the_step_ends_at_once() {
        for round in 0..64 {
            let mut watch = Watch {
                source: StandInSignals {
                    after: None,
                    during: Some(LaunchStep::Fill),
                    count: 1,
                },
                stopping: None,
                seen: None,
            };
            watch.during(LaunchStep::Fill, std::future::ready(())).await;
            assert_eq!(watch.seen, Some(StopSignal::Interrupt), "round {round}");
        }
    }

    /// Puts a stand-in for the program `word` in `folder` that leaves the file `marker` when it
    /// runs.
    fn marking_stand_in(folder: &Path, word: &str, marker: &Path) {
        let marker = marker.to_str().expect("utf8");
        let program = folder.join(word);
        std::fs::write(&program, format!("#!/bin/sh\n: > '{marker}'\nexit 0\n"))
            .expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    /// The one short id given in `f`, and whether its record is still stored.
    async fn the_one_short_id(f: &Fixture) -> (ShortId, bool) {
        let given: Vec<ShortId> = f
            .settings
            .agent_short_ids_given()
            .await
            .expect("ids")
            .into_iter()
            .collect();
        assert_eq!(given.len(), 1, "one short id was given: {given:?}");
        let stored = f.record(&given[0]).await.is_some();
        (given[0].clone(), stored)
    }

    /// An interrupt that arrives while the mint runs hands the caller the stopping line at once,
    /// in the mint's words, and a second one hands over no other line. Once the mint has
    /// answered, the launch stops at the mint's step with the signal's fault: the starting
    /// record and the run folder are gone, and no program was started. In this fixture the mint
    /// fails at its probe, which finds no Hylla program, so the stop is the mint's own, given
    /// the signal's fault.
    ///
    /// What this test does not prove. The mint's own stop already removes the record and its run
    /// folder, so those two checks hold without the signal code; only the fault and the line
    /// tell the cases apart. No unit test reaches a mint that succeeded, since the fixture has no
    /// stand-in Hylla program that answers the probe, so the check after a good mint and its
    /// removal of the run folder are not covered here. That the line comes before the mint
    /// answers, and that it comes once, hold by the design of `Watch::during`: the line is
    /// taken once, and the step is polled to its end.
    ///
    /// Red: in `mint_stop`, change
    /// `source: watch.fault(LaunchStep::Mint, LaunchFault::Mint(Box::new(err))),` to
    /// `source: LaunchFault::Mint(Box::new(err)),`. Also red: in `Watch::during`, change
    /// `stopping(stopping_words(step));` to `let _ = stopping;`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn an_interrupt_during_the_mint_removes_the_record_and_the_run_folder() {
        let f = fixture().await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "claude", &marker);
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: None,
            during: Some(LaunchStep::Mint),
            count: 2,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Mint, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert_eq!(told, ["stopping after the board entry"]);
        assert!(!started, "the caller was not told of a start");
        assert!(!marker.exists(), "no program was started");
        let (short_id, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone");
        let runs = f.dirs.agent_runs();
        let run = runs.path.as_std_path().join(format!("agent-{short_id}"));
        assert!(!run.exists(), "the run folder is gone");
    }

    /// An interrupt found at the question after the draw, on a line with no board entry, so no
    /// mint, removes the record drawn, leaves the prompt file unread, byte for byte, and starts
    /// nothing. A signal found between steps hands over no line: the stop follows at once.
    ///
    /// Red: in `draw_start`, change `if let Some(signal) = watch.arrived(LaunchStep::Record) {`
    /// to `if let Some(signal) = None::<StopSignal> {`.
    #[tokio::test]
    async fn an_interrupt_after_the_draw_removes_the_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let path = f.temp.path().join("prompt");
        private_text(&path, PROMPT_BYTES, 0o600);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Record),
            during: None,
            count: 0,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let prompt = Some(PromptFrom::File(path.clone()));
        let err = launch_watched(f.ask(who, prompt), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::Removed),
            "{err}"
        );
        let words = err.to_string();
        assert!(
            words.contains("interrupted before the program started"),
            "{err}"
        );
        assert!(told.is_empty(), "{told:?}");
        assert!(!started, "the caller was not told of a start");
        assert!(!marker.exists(), "no program was started");
        let left = std::fs::read(&path).expect("the prompt file is left");
        assert_eq!(left, PROMPT_BYTES, "the prompt file is unchanged");
        let (_, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone");
    }

    /// An interrupt found at the first question, before any step, saves nothing: no record and
    /// no short id given.
    ///
    /// Red: in `launch_watched`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::Signals) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[tokio::test]
    async fn an_interrupt_before_any_record_saves_nothing() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Signals),
            during: None,
            count: 0,
        };
        let mut started = false;
        let err = launch_watched(f.ask(who, None), noting(&mut started), signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Signals, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(err.to_string().contains("record: none saved"), "{err}");
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// An interrupt while the shipped rows are seeded lets the seed end, then stops the launch
    /// after it, at once or when found after the step, with nothing saved: the seed's rows stay.
    ///
    /// Red: in `launch_watched`, drop the `watch.arrived(LaunchStep::ShippedRows)` check, and the
    /// launch goes on to the line.
    #[tokio::test]
    async fn an_interrupt_during_the_seed_stops_after_it_with_nothing_saved() {
        let cases = [
            ("during", None, Some(LaunchStep::ShippedRows), 1),
            ("after", Some(LaunchStep::ShippedRows), None, 0),
        ];
        for (case, after, during, count) in cases {
            let f = unseeded().await;
            let who = LaunchWho::Type {
                name: "builder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: None,
            };
            let signals = StandInSignals {
                after,
                during,
                count,
            };
            let mut started = false;
            let err = launch_watched(f.ask(who, None), noting(&mut started), signals)
                .await
                .expect_err(case);
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::ShippedRows, &RecordState::NoneSaved),
                "{case}: {err}"
            );
            assert!(
                matches!(err.source, LaunchFault::Signalled { .. }),
                "{case}: {err:?}"
            );
            assert!(!started, "{case}: nothing started");
            let given = f.settings.agent_short_ids_given().await.expect("ids");
            assert!(given.is_empty(), "{case}: no short id was given");
            let types = launch_types(&f.settings).await.expect("the types");
            assert!(!types.is_empty(), "{case}: the seed ran to its end");
        }
    }

    /// A signal the caller heard before the launch listened stops the launch at its first
    /// question: no record, no short id given, nothing started, and the signal's exit status.
    ///
    /// Red: in `launch_watched`, change `seen: heard_before(),` to `seen: None,`.
    #[tokio::test]
    async fn a_signal_the_caller_heard_before_stops_the_launch_with_nothing_saved() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: None,
            during: None,
            count: 0,
        };
        let mut started = false;
        let calls = LaunchCalls {
            heard_before: Box::new(|| Some(StopSignal::Hangup)),
            ..noting(&mut started)
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("hung up");
        assert_eq!(
            (err.step, &err.record, err.exit_status()),
            (LaunchStep::Signals, &RecordState::NoneSaved, 129),
            "{err}"
        );
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// An interrupt found at the question after the prompt file, on a new start, removes the
    /// record drawn, and nothing is started. Its short id stays given.
    ///
    /// Red: in `draw_start`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::PromptFile) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn an_interrupt_after_the_prompt_file_on_a_new_start_removes_the_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::PromptFile),
            during: None,
            count: 0,
        };
        let mut started = false;
        let err = launch_watched(f.ask(who, None), noting(&mut started), signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::PromptFile, &RecordState::Removed),
            "{err}"
        );
        assert!(!started, "nothing started");
        assert!(!marker.exists(), "no program was started");
        let (_, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone");
    }

    /// An interrupt found at the question after the program search, on a new start, saves
    /// nothing and leaves the prompt file where it was, unread, byte for byte.
    ///
    /// Red: in `new_start`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::Program) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[tokio::test]
    async fn an_interrupt_before_the_prompt_file_on_a_new_start_leaves_the_file() {
        let f = fixture().await;
        let path = f.temp.path().join("prompt");
        private_text(&path, PROMPT_BYTES, 0o600);
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Program),
            during: None,
            count: 0,
        };
        let mut started = false;
        let prompt = Some(PromptFrom::File(path.clone()));
        let err = launch_watched(f.ask(who, prompt), noting(&mut started), signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Program, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        let left = std::fs::read(&path).expect("the prompt file is left");
        assert_eq!(left, PROMPT_BYTES, "the prompt file is unchanged");
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// An interrupt found at the question right before the prompt file is taken, on the saved
    /// path, removes the starting record as every stop after the read does, and leaves the file
    /// where it was, unread, byte for byte.
    ///
    /// Red: in `saved_start`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::Program) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[tokio::test]
    async fn an_interrupt_before_the_prompt_file_on_the_saved_path_leaves_the_file() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let path = f.temp.path().join("prompt");
        private_text(&path, PROMPT_BYTES, 0o600);
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Program),
            during: None,
            count: 0,
        };
        let mut started = false;
        let prompt = Some(PromptFrom::File(path.clone()));
        let err = launch_watched(f.ask(who, prompt), noting(&mut started), signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Program, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        let left = std::fs::read(&path).expect("the prompt file is left");
        assert_eq!(left, PROMPT_BYTES, "the prompt file is unchanged");
        assert!(!started, "nothing started");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
    }

    /// An interrupt found at the question after a saved record is read removes that record, and
    /// nothing is started.
    ///
    /// Red: in `saved_start`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::Record) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[tokio::test]
    async fn an_interrupt_after_the_saved_read_removes_the_record() {
        let f = fixture().await;
        let short_id = f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Record),
            during: None,
            count: 0,
        };
        let mut started = false;
        let err = launch_watched(f.ask(who, None), noting(&mut started), signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert!(!started, "nothing started");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
    }

    /// An interrupt found at the last question, after the caller was told of the start, removes
    /// the record, and the program is not started.
    ///
    /// Red: in `run_begun`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::Spawn) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn an_interrupt_right_before_the_start_removes_the_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Spawn),
            during: None,
            count: 0,
        };
        let mut started = false;
        let err = launch_watched(f.ask(who, None), noting(&mut started), signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Spawn, &RecordState::Removed),
            "{err}"
        );
        assert!(
            started,
            "the caller was told of the start before the last question"
        );
        assert!(!marker.exists(), "no program was started");
        let (_, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone");
    }

    /// An interrupt found at the question after the fill, on a line with no board entry, so no
    /// mint and no run folder, removes the record, and the program is never started. A signal
    /// found between steps hands over no line.
    ///
    /// Red: in `run_begun`, change `if let Some(signal) = watch.arrived(LaunchStep::Fill) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn an_interrupt_after_the_fill_removes_the_record_and_starts_nothing() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::Fill),
            during: None,
            count: 0,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Fill, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert!(err.folder.is_none(), "no mint ran, so no run folder: {err}");
        assert!(told.is_empty(), "{told:?}");
        assert!(!started, "the caller was not told of a start");
        assert!(!marker.exists(), "no program was started");
        let (_, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone");
    }

    /// An interrupt found at the question after the prompt file, on the saved path, removes the
    /// starting record, and nothing is started. The file was taken before the question, so it
    /// is gone.
    ///
    /// Red: in `saved_start`, change
    /// `if let Some(signal) = watch.arrived(LaunchStep::PromptFile) {` to
    /// `if let Some(signal) = None::<StopSignal> {`.
    #[tokio::test]
    async fn an_interrupt_after_the_prompt_file_on_the_saved_path_removes_the_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let short_id = f.save("coder", "coder9").await;
        let path = f.temp.path().join("prompt");
        private_text(&path, PROMPT_BYTES, 0o600);
        let who = LaunchWho::Saved {
            name: "coder9".to_owned(),
        };
        let signals = StandInSignals {
            after: Some(LaunchStep::PromptFile),
            during: None,
            count: 0,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let prompt = Some(PromptFrom::File(path.clone()));
        let err = launch_watched(f.ask(who, prompt), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::PromptFile, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert!(!path.exists(), "the prompt file was taken");
        assert!(told.is_empty(), "{told:?}");
        assert!(!started, "nothing started");
        assert!(!marker.exists(), "no program was started");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
    }

    /// An interrupt that arrives while the draw runs hands the caller the stopping line at once,
    /// in the record step's words. Once the draw has answered, the launch stops at the record
    /// step with the signal's fault: the record drawn is removed, so it holds no name, and
    /// nothing is started.
    ///
    /// Red: in `draw_start`, change
    /// `let drawn = match watch.during(LaunchStep::Record, draw).await {` to
    /// `let drawn = match draw.await {`.
    #[tokio::test]
    async fn an_interrupt_during_the_draw_removes_the_record_drawn() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: None,
            during: Some(LaunchStep::Record),
            count: 1,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        let words = err.to_string();
        assert!(
            words.contains("interrupted before the program started"),
            "{err}"
        );
        assert!(words.contains("record: removed"), "{err}");
        assert_eq!(told, ["stopping after the agent record"]);
        assert!(!started, "the caller was not told of a start");
        assert!(!marker.exists(), "no program was started");
        let (_, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone, and its name with it");
    }

    /// A draw that fails after an interrupt arrived while it ran stops with the signal's fault,
    /// not the draw's, and saves nothing: the type's rule has no counter, and its one name is
    /// held.
    ///
    /// Red: in `draw_start`, change
    /// `let fault = watch.fault(LaunchStep::Record, LaunchFault::Draw(Box::new(err)));` to
    /// `let fault = LaunchFault::Draw(Box::new(err));`.
    #[tokio::test]
    async fn an_interrupt_during_a_failed_draw_gives_the_signals_fault() {
        let f = fixture().await;
        f.add_type("solo", "claude-code", "lead").await;
        let held = f.save("solo", "lead").await;
        let who = LaunchWho::Type {
            name: "solo".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let signals = StandInSignals {
            after: None,
            during: Some(LaunchStep::Record),
            count: 1,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert_eq!(told, ["stopping after the agent record"]);
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert_eq!(given.into_iter().collect::<Vec<_>>(), [held]);
    }

    /// An interrupt that arrives while a saved record is read hands the caller the stopping
    /// line at once. Once the read has answered, the launch stops at the record step with the
    /// signal's fault: the record read is removed, and nothing is started.
    ///
    /// Red: in `saved_start`, change
    /// `let record = match watch.during(LaunchStep::Record, read).await {` to
    /// `let record = match read.await {`.
    #[tokio::test]
    async fn an_interrupt_during_the_saved_read_removes_the_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "codex", &marker);
        let short_id = f.save("coder", "coder9").await;
        let who = LaunchWho::Saved {
            name: "coder9".to_owned(),
        };
        let signals = StandInSignals {
            after: None,
            during: Some(LaunchStep::Record),
            count: 1,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert!(err.to_string().contains("record: removed"), "{err}");
        assert_eq!(told, ["stopping after the agent record"]);
        assert!(!started, "nothing started");
        assert!(!marker.exists(), "no program was started");
        assert!(f.record(&short_id).await.is_none(), "the record is gone");
    }

    /// A saved read that fails after an interrupt arrived while it ran stops with the signal's
    /// fault, not the read's, and leaves the records as found: no record holds the name.
    ///
    /// Red: in `saved_start`, change `err.source = watch.fault(LaunchStep::Record, err.source);`
    /// to `let _ = &mut err;`.
    #[tokio::test]
    async fn an_interrupt_during_a_failed_saved_read_gives_the_signals_fault() {
        let f = fixture().await;
        let who = LaunchWho::Saved {
            name: "nobody9".to_owned(),
        };
        let signals = StandInSignals {
            after: None,
            during: Some(LaunchStep::Record),
            count: 1,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(f.ask(who, None), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::LeftAsFound),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert_eq!(told, ["stopping after the agent record"]);
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// A fill that fails after an interrupt arrived while it ran stops at the fill with the
    /// signal's fault, not the fill's, and removes the record. The profile puts the prompt last,
    /// right after the agent type's one-value flag and its value, with no `--`, so it saves.
    /// The check before the record fills a stand-in for a prompt from a file and passes; the
    /// real fill fails, because the file's text starts with a dash. The control, with no
    /// signal, shows the fill's own fault.
    ///
    /// Red: in `run_begun`, change `let fault = watch.fault(step, fault);` to
    /// `let fault = fault;`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn an_interrupt_during_a_failed_fill_gives_the_signals_fault() {
        let f = fixture().await;
        let entries = [
            ("claude-program", false),
            ("claude-agent-type", false),
            ("claude-first-prompt", true),
        ]
        .map(|(name, optional)| StartEntry {
            component: ProfileName::parse(name).expect("a name"),
            optional,
        });
        f.settings
            .start_profile_create(
                &ProfileName::parse("bare-prompt").expect("a name"),
                "",
                &entries,
            )
            .await
            .expect("the profile");
        f.add_type("plain", "bare-prompt", "{type}{n}").await;
        let marker = f.temp.path().join("started");
        marking_stand_in(&f.bin, "claude", &marker);
        let dashed = |file: &str| {
            let path = f.temp.path().join(file);
            private_text(&path, b"-x", 0o600);
            let who = LaunchWho::Type {
                name: "plain".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: None,
            };
            f.ask(who, Some(PromptFrom::File(path)))
        };

        let unsignalled = StandInSignals {
            after: None,
            during: None,
            count: 0,
        };
        let control = launch_watched(dashed("control"), quiet(), unsignalled)
            .await
            .expect_err("the fill refuses the prompt");
        assert_eq!(
            (control.step, &control.record),
            (LaunchStep::Fill, &RecordState::Removed),
            "{control}"
        );
        assert!(
            matches!(control.source, LaunchFault::Line(_)),
            "{control:?}"
        );

        let signals = StandInSignals {
            after: None,
            during: Some(LaunchStep::Fill),
            count: 1,
        };
        let mut started = false;
        let mut told = Vec::new();
        let calls = LaunchCalls {
            starting: Box::new(|_| started = true),
            stopping: Box::new(|words| told.push(words.to_owned())),
            heard_before: Box::new(|| None),
        };
        let err = launch_watched(dashed("prompt"), calls, signals)
            .await
            .expect_err("interrupted");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Fill, &RecordState::Removed),
            "{err}"
        );
        assert!(
            matches!(
                err.source,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt
                }
            ),
            "{err:?}"
        );
        assert_eq!(err.exit_status(), 130);
        assert_eq!(told, ["stopping after the start line is filled"]);
        assert!(!started, "the caller was not told of a start");
        assert!(!marker.exists(), "no program was started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert_eq!(given.len(), 2, "each launch drew one short id: {given:?}");
        for short_id in given {
            assert!(f.record(&short_id).await.is_none(), "{short_id} is gone");
        }
    }

    /// A launch a terminal signal stopped gives 128 and the signal's number as its exit status,
    /// and names the signal in plain words. Every other stop gives 1.
    ///
    /// Red: in `LaunchError::exit_status`, change
    /// `if let LaunchFault::Signalled { signal } = &self.source {` to
    /// `if let Some(signal) = None::<&StopSignal> {`.
    #[test]
    fn a_stop_by_signal_gives_128_plus_its_number() {
        for (signal, status, words) in [
            (StopSignal::Interrupt, 130, "interrupted"),
            (StopSignal::Quit, 131, "quit"),
            (StopSignal::Hangup, 129, "hung up"),
        ] {
            let fault = LaunchFault::Signalled { signal };
            let err = stop(LaunchStep::Mint, RecordState::Removed, fault);
            assert_eq!(err.exit_status(), status, "{signal:?}");
            let said = format!("{words} before the program started, so nothing was started");
            assert!(err.to_string().contains(&said), "{err}");
        }
        let fault = LaunchFault::LineHasNoProgram;
        let ordinary = stop(LaunchStep::Line, RecordState::NoneSaved, fault);
        assert_eq!(ordinary.exit_status(), 1);
    }

    /// A stop gives the core's words for a taken name only when the given name is held, by an
    /// agent or on the board. A bad name, used-up saves, a signal and a missing program give
    /// none.
    ///
    /// Red: in `LaunchError::name_taken`, change
    /// `LaunchFault::Draw(draw) if matches!(**draw, AgentStartError::NameTaken { .. }) => {` to
    /// `LaunchFault::Draw(draw) if true => {`.
    #[test]
    fn the_stop_gives_the_core_s_words_only_when_the_given_name_is_taken() {
        let draw = |err: AgentStartError| {
            let fault = LaunchFault::Draw(Box::new(err));
            stop(LaunchStep::Record, RecordState::NoneSaved, fault)
        };
        let name = || "ana".to_owned();
        for (by, said) in [
            (
                TakenBy::Agent,
                "the name ana is held by another agent Hylla started.",
            ),
            (TakenBy::Board, "ana is already connected on the board,"),
        ] {
            let err = draw(AgentStartError::NameTaken { name: name(), by });
            let words = err.name_taken().expect("the core's words for a taken name");
            assert!(words.starts_with(said), "{words}");
            assert!(err.to_string().contains(&words), "{err}");
        }
        let others = [
            draw(AgentStartError::GivenNameInvalid { name: name() }),
            draw(AgentStartError::GivenNameHyphen { name: name() }),
            draw(AgentStartError::SavesUsedUp {
                type_id: "coder".to_owned(),
                tries: 5,
            }),
            stop(
                LaunchStep::Mint,
                RecordState::Removed,
                LaunchFault::Signalled {
                    signal: StopSignal::Interrupt,
                },
            ),
            stop(
                LaunchStep::Line,
                RecordState::NoneSaved,
                LaunchFault::ProgramNotFound { word: name() },
            ),
        ];
        for err in others {
            assert_eq!(err.name_taken(), None, "{err:?}");
        }
    }

    /// A cause under a fault's words.
    #[derive(Debug)]
    struct Under(&'static str, Option<Box<Under>>);

    impl std::fmt::Display for Under {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.0)
        }
    }

    impl std::error::Error for Under {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1
                .as_deref()
                .map(|under| under as &(dyn std::error::Error + 'static))
        }
    }

    /// A fault's words carry its cause chain, and a cause whose words are already there is not
    /// said twice.
    ///
    /// Red: in `chained`, change `words.push_str(&text);` to `words.push_str("");`. Also red:
    /// in `LaunchFault`, change
    /// `#[error("the program {program:?} did not start: {}", chained(.cause))]` to
    /// `#[error("the program {program:?} did not start")]`.
    #[test]
    fn a_fault_says_its_cause_chain_once() {
        let outer = Under("x-outer", Some(Box::new(Under("x-inner", None))));
        assert_eq!(chained(&outer), "x-outer: x-inner");
        let said = Under("x-outer: x-inner", Some(Box::new(Under("x-inner", None))));
        assert_eq!(chained(&said), "x-outer: x-inner");

        let fault = LaunchFault::Spawn {
            program: PathBuf::from("/bin/x"),
            cause: std::io::Error::other(outer),
        };
        let words = fault.to_string();
        assert!(words.contains("x-outer: x-inner"), "{words}");
        assert_eq!(words.matches("x-inner").count(), 1, "{words}");
    }

    /// A preview says whether the type's start profile has a place for a first prompt, and
    /// which word holds the prompt: after the one-value flag and its value on the claude line,
    /// after the `--` on the codex line. With no prompt there is no prompt word, and a profile
    /// with no place is no refusal: the preview says so, in the core's words.
    ///
    /// Red: in `preview_of`, change `let prompt_at = prompt_index(&line.words, line.extra_at);`
    /// to `let prompt_at = line.extra_at;`.
    ///
    /// The preview also gives the id of the type it read. Red: in `preview_of`, change
    /// `type_id: row.id,` to `type_id: String::new(),`.
    #[tokio::test]
    async fn a_preview_says_whether_the_profile_has_a_prompt_place_and_where_the_prompt_is() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let only_program = StartEntry {
            component: ProfileName::parse("claude-program").expect("a name"),
            optional: false,
        };
        f.settings
            .start_profile_create(
                &ProfileName::parse("no-prompt").expect("a name"),
                "",
                &[only_program],
            )
            .await
            .expect("the profile");
        f.add_type("quiet", "no-prompt", "{type}{n}").await;
        let preview = |type_name: &str, prompt: Option<&str>| {
            let who = LaunchWho::Type {
                name: type_name.to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: None,
            };
            f.ask(who, prompt.map(|text| PromptFrom::Text(text.to_owned())))
        };
        let prompt = "a b";
        for (type_name, guard_words) in [("builder", 2), ("coder", 1)] {
            let call = launch_preview(&preview(type_name, Some(prompt)))
                .await
                .expect("a preview");
            assert!(call.has_prompt_place, "{type_name}");
            assert_eq!(call.type_id, f.type_id(type_name).await, "{type_name}");
            let at = call.prompt_at.expect("the prompt's word");
            assert_eq!(call.words[at].text, prompt, "{type_name}: {call:?}");
            assert_eq!(call.extra_at, Some(at - guard_words), "{type_name}");
            assert_eq!(call.no_prompt_place(), None, "{type_name}");
        }

        let unprompted = launch_preview(&preview("builder", None))
            .await
            .expect("a preview with no prompt");
        assert!(unprompted.has_prompt_place);
        assert_eq!(unprompted.prompt_at, None);

        let quiet = launch_preview(&preview("quiet", None))
            .await
            .expect("no place and no prompt is no refusal");
        assert!(!quiet.has_prompt_place);
        assert_eq!(quiet.prompt_at, None);
        let words = quiet.no_prompt_place().expect("the core's words");
        assert!(words.contains("no place for a first prompt"), "{words}");
    }

    /// A preview of a new start looks for the program on the ask's search path, as a launch
    /// does, and shows the absolute path of the file that would start.
    ///
    /// Red: in `preview_program`, change `Ok((_spec, path)) => PreviewProgram::Found(path),` to
    /// `Ok((_spec, _path)) => PreviewProgram::NoProgram(String::new()),`.
    #[tokio::test]
    async fn a_preview_shows_the_absolute_path_of_the_program_it_found() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let call = launch_preview(&f.ask(who, None)).await.expect("a preview");
        assert_eq!(call.program, PreviewProgram::Found(f.bin.join("claude")));
        assert_eq!(call.exit_status(), 0);
    }

    /// A preview whose program is not on the search path is no refusal: it carries the core's
    /// words for the miss, and its exit status is 1.
    ///
    /// Red: in `LaunchPreview::exit_status`, change `PreviewProgram::NoProgram(_) => 1,` to
    /// `PreviewProgram::NoProgram(_) => 0,`.
    #[tokio::test]
    async fn a_preview_with_no_program_on_the_search_path_says_so_and_gives_1() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, None);
        ask.search_path = None;
        let call = launch_preview(&ask).await.expect("a miss is no refusal");
        let words = LaunchFault::ProgramNotFound {
            word: "claude".to_owned(),
        }
        .to_string();
        assert_eq!(call.program, PreviewProgram::NoProgram(words.clone()));
        assert_eq!(call.program_line(), format!("program: {words}"));
        assert_eq!(call.exit_status(), 1);
    }

    /// A preview of a saved name looks for the program too.
    ///
    /// Red: in `launch_preview`, change `Ok(preview_of(line, false, None, prompt, program))` to
    /// `Ok(preview_of(line, false, None, prompt, PreviewProgram::NoProgram(String::new())))`.
    #[tokio::test]
    async fn a_preview_of_a_saved_name_shows_its_program() {
        let f = fixture().await;
        f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let call = launch_preview(&f.ask(who, None)).await.expect("a preview");
        assert_eq!(call.program, PreviewProgram::Found(f.bin.join("claude")));
    }

    /// A preview whose line gives no child is no refusal either: with no home folder, as the
    /// daemon may ask, it carries the core's words for the fault, and its exit status is 1.
    ///
    /// Red: in `preview_program`, change
    /// `Err((_step, fault)) => PreviewProgram::NoProgram(fault.to_string()),` to
    /// `Err((_step, _fault)) => PreviewProgram::NoProgram(String::new()),`.
    #[tokio::test]
    async fn a_preview_whose_line_gives_no_child_says_so_and_gives_1() {
        let f = fixture().await;
        f.home_before().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, None);
        ask.home = None;
        let call = launch_preview(&ask).await.expect("no child is no refusal");
        let words = LaunchFault::NoHome.to_string();
        assert_eq!(call.program, PreviewProgram::NoProgram(words));
        assert_eq!(call.exit_status(), 1);
    }

    /// The core lists the words that hold a stand-in for what the save makes: the board entry
    /// and the name on a new start, the board entry alone on a saved start. A prompt that holds
    /// a stand-in's text is the caller's and is not listed.
    ///
    /// Red: in `preview_of`, change `.any(|(_, stand_in)| word.text.contains(stand_in))` to
    /// `.any(|_| true)`.
    #[tokio::test]
    async fn a_preview_lists_the_words_the_save_makes() {
        let f = fixture().await;
        let prompt = Some(PromptFrom::Text(NAME_STAND_IN.to_owned()));
        let made = |call: &LaunchPreview| -> Vec<String> {
            call.made_at
                .iter()
                .map(|at| call.words[*at].text.clone())
                .collect()
        };
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let new = launch_preview(&f.ask(who, prompt.clone()))
            .await
            .expect("a preview");
        assert_eq!(made(&new), [BOARD_CONFIG_STAND_IN, NAME_STAND_IN]);

        f.save("builder", "builder9").await;
        let who = LaunchWho::Saved {
            name: "builder9".to_owned(),
        };
        let saved = launch_preview(&f.ask(who, prompt))
            .await
            .expect("a preview");
        assert_eq!(made(&saved), [BOARD_CONFIG_STAND_IN]);
        assert_eq!(saved.made_at_save, ["board_config"]);
    }

    /// The lines a person reads of a preview of the shipped builder, in order, with the program
    /// last.
    ///
    /// Red: in `LaunchPreview::lines`, change `lines.push(self.program_line());` to
    /// `let _ = self.program_line();`.
    #[tokio::test]
    async fn a_preview_gives_the_lines_a_person_reads() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let prompt = Some(PromptFrom::Text("hello".to_owned()));
        let call = launch_preview(&f.ask(who, prompt))
            .await
            .expect("a preview");
        let program = format!("program: {}", f.bin.join("claude").display());
        let real = std::fs::canonicalize(f.temp.path()).expect("the real folder");
        let rows = format!(
            "rows for project {}, repository file not read: start profile claude-code (the \
             user's rows); components claude-program (the user's rows), claude-board-connection (the \
             user's rows), claude-channels (the user's rows), claude-name (the user's rows), \
             claude-model (the user's rows), claude-permission-mode (the user's rows), \
             claude-agent-type (the user's rows), claude-first-prompt (the user's rows)",
            real.display()
        );
        assert_eq!(
            call.lines(),
            [
                "preview of agent type builder (naming rule {type}{n}). Nothing is saved or \
                 started.",
                "start profile claude-code, the type's own",
                rows.as_str(),
                "before: \"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 \
                 CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000\"",
                "claude-program: \"claude\"",
                "claude-board-connection: \"--mcp-config\"",
                "claude-board-connection: \"{board_config}\"",
                "claude-channels: \"--dangerously-load-development-channels\"",
                "claude-channels: \"server:hylla_board\"",
                "claude-name: \"--name\"",
                "claude-name: \"{name}\"",
                "claude-model: \"--model\"",
                "claude-model: \"claude-opus-5-5\"",
                "claude-permission-mode: \"--permission-mode\"",
                "claude-permission-mode: \"auto\"",
                "claude-agent-type: \"--append-system-prompt\"",
                "claude-agent-type: \"Your Hylla agent type is builder.\"",
                "claude-first-prompt: \"hello\"",
                "extra words go before word 12, \"--append-system-prompt\"",
                "made at the save: name, id, board_config",
                program.as_str(),
            ]
        );
    }

    /// A type whose profile is `claude-code` and that has no model stops a new start at the line,
    /// before anything is saved: no short id is given and nothing starts. The words name the
    /// type and the tool that sets its model. The control is the shipped builder, whose model
    /// fills the line.
    ///
    /// Red: in `seed/start_profiles.json`, set the `claude-model` place of `claude-code` back to
    /// `"optional": true`.
    #[tokio::test]
    async fn a_claude_type_with_no_model_is_refused_before_any_save() {
        let f = fixture().await;
        let builder = f.type_id("builder").await;
        let mut bare = f
            .settings
            .agent_type_get(&builder)
            .await
            .expect("the builder")
            .expect("the builder is stored")
            .declaration;
        bare.name = "bare".to_owned();
        bare.model = String::new();
        f.settings
            .agent_type_upsert(None, &bare.stated())
            .await
            .expect("a type with no model");
        let who = LaunchWho::Type {
            name: "bare".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut started = false;
        let err = launch_agent(f.ask(who, None), noting(&mut started))
            .await
            .expect_err("a claude-code type with no model");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::NoneSaved)
        );
        let words = err.source.to_string();
        assert!(
            words.contains("\"bare\" has no model")
                && words.contains("hylla_admin_agent_type_upsert"),
            "{words}"
        );
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");

        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        launch_preview(&f.ask(who, None))
            .await
            .expect("control: the shipped builder's model fills its line");
    }

    /// A second `--model` in the caller's extra words is refused, as its own word and as
    /// `--model=`, with words that name the flag and say the type's model stands on the line.
    /// The controls: other extra words pass, and on a claude line with no `--model` the same
    /// words pass.
    ///
    /// Red: in `ONCE_FLAGS`, change `&[("claude", "--model")]` to `&[]`. Red for the control:
    /// in `check_extra_words`, change `if held && extra` to `if extra`.
    #[tokio::test]
    async fn a_second_model_word_in_the_extras_is_refused() {
        let f = fixture().await;
        let line = builder_line(&f.settings, Some("hello")).await;
        let home = Some(Path::new(HOME));
        for extra in [vec!["--model", "x"], vec!["--model=x"]] {
            let extra: Vec<String> = extra.into_iter().map(str::to_owned).collect();
            let Err(err) = child_spec(&line, &extra, home, "builder7") else {
                panic!("a second --model must be refused: {extra:?}");
            };
            assert!(
                matches!(&err, LaunchFault::RepeatedFlag(repeated) if repeated.flag == "--model"),
                "{err:?}"
            );
            let words = err.to_string();
            assert!(
                words.contains("--model") && words.contains("agent type's model"),
                "{words}"
            );
        }
        let other = vec!["--modelx".to_owned(), "--extra-one".to_owned()];
        child_spec(&line, &other, home, "builder7").expect("control: other words pass");

        let only_program = StartEntry {
            component: ProfileName::parse("claude-program").expect("a name"),
            optional: false,
        };
        f.settings
            .start_profile_create(
                &ProfileName::parse("no-prompt").expect("a name"),
                "",
                &[only_program],
            )
            .await
            .expect("the profile");
        f.add_type("quiet", "no-prompt", "{type}{n}").await;
        let values = Values {
            name: Some("quiet7"),
            id: Some("abcdef"),
            start_folder: Some("/work/start"),
            ..Values::default()
        };
        let bare = f
            .settings
            .agent_type_start_line(AgentTypeKey::Name("quiet"), &values)
            .await
            .expect("the quiet type's line");
        let extra = vec!["--model=x".to_owned()];
        child_spec(&bare, &extra, home, "quiet7")
            .expect("control: a claude line that holds no --model takes one");
    }

    /// A type with no start profile is listed with the core's words for why it cannot be
    /// started: the same words a preview of it stops with. A type with a profile has none.
    ///
    /// Red: in `launch_types`, change `let startable = !declared.profile.is_empty();` to
    /// `let startable = true;`.
    #[tokio::test]
    async fn a_type_with_no_start_profile_is_listed_with_the_cores_words() {
        let f = fixture().await;
        let mut no_line = f
            .settings
            .agent_type_get_by_name("builder")
            .await
            .expect("read")
            .expect("the shipped builder")
            .declaration;
        no_line.name = "no-line".to_owned();
        no_line.profile = String::new();
        no_line.model = String::new();
        f.settings
            .agent_type_upsert(None, &no_line.stated())
            .await
            .expect("a type that names no start profile");
        let types = launch_types(&f.settings).await.expect("the types");
        let found = |name: &str| {
            types
                .iter()
                .find(|row| row.name == name)
                .unwrap_or_else(|| panic!("the type {name}"))
                .clone()
        };
        let no_profile = found("no-line");
        assert_eq!(no_profile.profile, None);
        let words = no_profile
            .not_startable
            .expect("a type with no start profile cannot be started");
        assert!(words.contains("names no start profile"), "{words}");
        let who = LaunchWho::Type {
            name: "no-line".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let err = launch_preview(&f.ask(who, None))
            .await
            .expect_err("no-line has no start line");
        assert!(err.to_string().contains(&words), "{err}");

        let builder = found("builder");
        assert_eq!(builder.profile.as_deref(), Some("claude-code"));
        assert_eq!(builder.not_startable, None);
    }

    /// Puts a stand-in for the program `word` in `folder` that writes the agent's name it was
    /// given into the file `written`.
    #[cfg(target_os = "macos")]
    fn naming_stand_in(folder: &Path, word: &str, written: &Path) {
        let written = written.to_str().expect("utf8");
        let program = folder.join(word);
        let script =
            format!("#!/bin/sh\nprintf '%s' \"${AGENT_NAME_VAR}\" > '{written}'\nexit 0\n");
        std::fs::write(&program, script).expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    /// A given name that is not a board name stops a new start at the line, before anything is
    /// saved: no short id is given, and the prompt file stays where it was, byte for byte.
    ///
    /// Red: in `new_start`, change
    /// `check_given(agent_name).map_err(|fault| none((LaunchStep::Line, fault)))?;` to
    /// `let _ = agent_name;`.
    #[tokio::test]
    async fn a_given_name_that_is_no_board_name_stops_at_the_line_and_keeps_the_prompt_file() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let path = f.temp.path().join("prompt");
        private_text(&path, PROMPT_BYTES, 0o600);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: Some("Builder 1".to_owned()),
        };
        let prompt = Some(PromptFrom::File(path.clone()));
        let mut started = false;
        let err = launch_agent(f.ask(who, prompt), noting(&mut started))
            .await
            .expect_err("not a board name");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(
            matches!(
                &err.source,
                LaunchFault::Draw(draw) if matches!(
                    &**draw,
                    AgentStartError::GivenNameInvalid { name } if name == "Builder 1"
                )
            ),
            "{err:?}"
        );
        let left = std::fs::read(&path).expect("the prompt file is left");
        assert_eq!(left, PROMPT_BYTES, "the prompt file is unchanged");
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// A given name that another starting agent holds stops the draw in words that say it is
    /// taken. Nothing of this launch is saved, and the prompt file stays where it was, byte for
    /// byte, since the draw comes before the file is taken.
    ///
    /// Red: in `draw_and_save` in `agent_start.rs`, change the `if naming.given.is_some() {`
    /// right after `Err(SettingsError::AgentRecordTaken { field: "name", .. }) =>` to
    /// `if false {`: the draw then ends with
    /// `SavesUsedUp`, whose words do not say the name is taken.
    #[tokio::test]
    async fn a_given_name_another_agent_holds_stops_the_draw_and_keeps_the_prompt_file() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let held = f.save("coder", "ana").await;
        let path = f.temp.path().join("prompt");
        private_text(&path, PROMPT_BYTES, 0o600);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: Some("ana".to_owned()),
        };
        let prompt = Some(PromptFrom::File(path.clone()));
        let mut started = false;
        let err = launch_agent(f.ask(who, prompt), noting(&mut started))
            .await
            .expect_err("the name is taken");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(
            err.to_string()
                .contains("the name ana is held by another agent Hylla started"),
            "{err}"
        );
        let words = err.name_taken().expect("name refusal");
        for part in [
            "abcdef",
            "coder",
            "starting",
            "terminal: none",
            "no stored identity",
        ] {
            assert!(words.contains(part), "missing {part}: {words}");
        }
        assert!(!words.contains(f.temp.path().to_str().expect("root")));
        let left = std::fs::read(&path).expect("the prompt file is left");
        assert_eq!(left, PROMPT_BYTES, "the prompt file is unchanged");
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert_eq!(given.into_iter().collect::<Vec<_>>(), [held]);
    }

    /// A boot id no boot of this machine reads.
    const EARLIER_BOOT: &str = "00000000-0000-4000-8000-000000000000";

    impl Fixture {
        /// Saves a living record of the type `type_name` that holds `name`, as a host of an
        /// earlier boot saved it, and its short id. No folder of that host is under the agent
        /// hosts folder, so its lock is not held.
        async fn save_of_an_earlier_boot(&self, type_name: &str, name: &str) -> ShortId {
            let short_id = self
                .save_marked(
                    type_name,
                    name,
                    Some(unclaimed_earlier_host()),
                    self.temp.path(),
                )
                .await;
            self.settings
                .agent_record_mark_living(&short_id)
                .await
                .expect("living");
            short_id
        }

        /// Saves a starting record `aaaaaa` of the type `type_name` that holds `name`, starts
        /// in `folder` and stores `host`, and its short id.
        async fn save_marked(
            &self,
            type_name: &str,
            name: &str,
            host: Option<AgentHostMark>,
            folder: &Path,
        ) -> ShortId {
            let short_id = ShortId::parse("aaaaaa").expect("a short id");
            let record = NewAgentRecord {
                short_id: short_id.clone(),
                name: name.to_owned(),
                type_id: self.type_id(type_name).await,
                terminal: None,
                start_folder: folder.to_str().expect("utf8").into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: SystemTime::now().into(),
                host,
            };
            self.settings
                .agent_record_save(&record)
                .await
                .expect("the record is saved");
            short_id
        }
    }

    /// The mark of a host of an earlier boot with no folder under the agent hosts folder, so
    /// its lock is not held.
    fn unclaimed_earlier_host() -> AgentHostMark {
        AgentHostMark {
            id: "1-2-3".to_owned(),
            lock: HostLockIdentity { dev: 1, ino: 2 },
            boot: Some(EARLIER_BOOT.to_owned()),
        }
    }

    /// Puts a stand-in for the program `word` in `folder` that writes its real working folder
    /// and then each argument, one to a line, into the file `written`, then exits 0.
    #[cfg(target_os = "macos")]
    fn arguments_stand_in(folder: &Path, word: &str, written: &Path) {
        let written = written.to_str().expect("utf8");
        let script =
            format!("#!/bin/sh\n{{ pwd -P; printf '%s\\n' \"$@\"; }} > '{written}'\nexit 0\n");
        let program = folder.join(word);
        std::fs::write(&program, script).expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    /// A given name held by a record of an earlier boot of another type is not taken over: the
    /// draw stops in words that name the record, the type it has and why, nothing of this launch
    /// is saved, and the record keeps its name and state.
    ///
    /// Red: in `draw_and_save` in `agent_start.rs`, change the
    /// `Ok(TakeOver::HeldByAnotherType {` arm to answer `None`. Also red: in the
    /// `save_taking_over` of `SettingsDb` there, change
    /// `.map(|row| row.declaration.name);` to `.map(|_| String::new());`.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_given_name_held_by_a_record_of_an_earlier_boot_of_another_type_is_kept() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let old = f.save_of_an_earlier_boot("builder", "ana").await;
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: Some("ana".to_owned()),
        };
        let mut started = false;
        let err = launch_agent(f.ask(who, None), noting(&mut started))
            .await
            .expect_err("another type");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Record, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(
            err.to_string().contains(
                "the name ana is held by agent record aaaaaa, \
                 which is of agent type builder, not coder. A launch takes over a name only \
                 for the type its record had. Nothing was saved. Give another name, or launch \
                 type builder."
            ),
            "{err}"
        );
        assert!(err.name_taken().is_some(), "{err:?}");
        assert!(!started, "nothing started");
        let kept = f.record(&old).await.expect("the record is kept");
        assert_eq!((kept.state, kept.holds_name), (AgentState::Living, true));
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert_eq!(given.into_iter().collect::<Vec<_>>(), [old]);
    }

    #[tokio::test]
    async fn a_saved_loser_cannot_adopt_the_new_starts_replacement() {
        for state in ["starting", "host gone", "living"] {
            let f = fixture().await;
            let old = f.save_of_an_earlier_boot("builder", "ana").await;
            let host =
                Arc::new(AgentHost::claim(f.dirs.agent_hosts().path.as_std_path()).expect("claim"));
            let winner = draw_agent(DrawAgent {
                settings: f.settings.clone(),
                admission: test_board::admit_all(),
                type_id: f.type_id("builder").await,
                name: Some("ana".into()),
                terminal: None,
                start_folder: f.temp.path().to_str().expect("folder").into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: SystemTime::now(),
                host: Some(Arc::clone(&host)),
                take_over: Some(f.dirs.clone()),
            })
            .await
            .expect("winner");
            assert_eq!(winner.took_over_from, Some(old.clone()));
            assert_eq!(f.record(&old).await.expect("kept").state, AgentState::Ended);
            if state == "living" {
                f.settings
                    .agent_record_bind_child(&winner.short_id, Some((42, 123)))
                    .await
                    .expect("living");
            }
            if state == "host gone" {
                drop(host);
            }
            let before = records_seen(&f).await;
            // A missing prompt deliberately stops before spawn even with the guard removed.
            let mut ask = f.ask(
                saved_ana(),
                Some(PromptFrom::File(f.temp.path().join("missing"))),
            );
            ask.call.model = Some("loser-model".into());
            let mut started = false;
            let err = launch_agent(ask, noting(&mut started))
                .await
                .expect_err("held");
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Record, &RecordState::LeftAsFound),
                "{state}: {err}"
            );
            assert!(!started && err.took_over.is_none());
            if state != "living" {
                assert!(
                    err.to_string()
                        .contains("bound its host and stored no program identity"),
                    "{err}"
                );
            }
            assert_eq!(records_seen(&f).await, before);
        }
    }

    #[tokio::test]
    async fn a_saved_losers_pre_bind_stop_never_removes_the_winner() {
        struct Winner<'a>(&'a SettingsDb, &'a ShortId, &'a AgentHost);
        impl TerminalIdentity for Winner<'_> {
            async fn exported(&self) -> Option<String> {
                self.0
                    .agent_record_bind_host(self.1, self.2)
                    .await
                    .expect("winner binds");
                None
            }
        }
        for after in [Some(LaunchStep::Record), Some(LaunchStep::Program), None] {
            let f = fixture().await;
            let id = f.save("builder", "ana").await;
            let host = AgentHost::claim(f.dirs.agent_hosts().path.as_std_path()).expect("claim");
            let signals = StandInSignals {
                after,
                during: None,
                count: 0,
            };
            let prompt = if after.is_none() {
                PromptFrom::Text("-x".into())
            } else {
                PromptFrom::File(f.temp.path().join("missing"))
            };
            let mut started = false;
            let err = launch_in_terminal(
                f.ask(saved_ana(), Some(prompt)),
                noting(&mut started),
                signals,
                Winner(&f.settings, &id, &host),
            )
            .await
            .expect_err("loser stops");
            assert!(!started && err.took_over.is_none());
            assert_eq!(err.step, after.unwrap_or(LaunchStep::Line), "{err}");
            assert_eq!(err.record, RecordState::LeftAsFound, "{after:?}: {err}");
            let held = f.record(&id).await.expect("winner");
            assert!(held.holds_name);
            assert_eq!(held.agent.host, host.mark());
        }
    }

    /// A new start that took a name over and then stopped carries the take-over in its stop,
    /// and its line says the old record stays ended and the name is free: a refused prompt file,
    /// and an interrupt right after the record. The old record stays ended, and the new one is
    /// removed.
    ///
    /// Red: in `draw_start`, change
    /// `let after = |err: LaunchError| err.after(took_over.clone());` to
    /// `let after = |err: LaunchError| err;`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_stop_after_a_take_over_says_the_old_record_stays_ended_and_the_name_is_free() {
        for (case, prompt_mode, after) in [
            ("a refused prompt file", Some(0o644), None),
            (
                "an interrupt after the record",
                None,
                Some(LaunchStep::Record),
            ),
        ] {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let old = f.save_of_an_earlier_boot("coder", "ana").await;
            let prompt = prompt_mode.map(|mode| {
                let path = f.temp.path().join("prompt");
                private_text(&path, b"hello", mode);
                PromptFrom::File(path)
            });
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: Some("ana".to_owned()),
            };
            let signals = StandInSignals {
                after,
                during: None,
                count: 0,
            };
            let err = launch_watched(f.ask(who, prompt), quiet(), signals)
                .await
                .expect_err(case);
            assert_eq!(err.record, RecordState::Removed, "{case}: {err}");
            assert_eq!(
                err.took_over.as_deref(),
                Some(&TookOver {
                    name: "ana".to_owned(),
                    from: old.clone(),
                    name_admitted: true,
                }),
                "{case}"
            );
            assert_eq!(
                err.took_over_line().as_deref(),
                Some(
                    "this launch took over the name ana from agent record aaaaaa, \
                     before it stopped: that record is ended and stays ended, \
                     and its conversation was lost. The name ana is free now."
                ),
                "{case}"
            );
            let ended = f.record(&old).await.expect("the old record is kept");
            assert_eq!(ended.state, AgentState::Ended, "{case}");
            assert!(
                f.settings
                    .agent_record_holding_name("ana")
                    .await
                    .expect("read")
                    .is_none(),
                "{case}: the name is free"
            );
        }
    }

    /// A draw's stop that carries a take-over gives the take-over, what the stop left and the
    /// stop inside, in the order `draw_start` reads them. Every stop inside a take-over comes at
    /// the board's check of the name, after the save: the record reads as the draw left it after
    /// that save, and the line never says the name is free, whether the stop shows the draw's
    /// fault or a signal's. Every other stop carries none.
    ///
    /// Red: in `draw_stopped`, read the record after `took_over_apart`: a read error inside
    /// then reads as none saved.
    #[test]
    fn a_draw_stopped_after_a_take_over_gives_the_take_over_apart() {
        let from = || ShortId::parse("aaaaaa").expect("a short id");
        let board = || AgentStartError::NameTaken {
            name: "ana".to_owned(),
            by: TakenBy::Board,
        };
        let cases = [
            ("the board holds the name", board(), RecordState::Removed),
            (
                "a lock not read",
                AgentStartError::NotAdmitted {
                    name: "ana".to_owned(),
                    spelling: None,
                    why: HolderUnknown::NotRegular,
                },
                RecordState::Removed,
            ),
            (
                "the board's names not read",
                AgentStartError::Read(SettingsError::AgentRecordNotFound {
                    short_id: "bbbbbb".to_owned(),
                }),
                RecordState::Removed,
            ),
            (
                "the removal refused",
                AgentStartError::RemoveRefusedStart {
                    name: "ana".to_owned(),
                    refusal: None,
                    source: Box::new(SettingsError::AgentRecordTaken {
                        field: "name",
                        value: "ana".to_owned(),
                    }),
                },
                RecordState::NotConfirmed,
            ),
        ];
        for (case, inner, want) in cases {
            let wrapped = AgentStartError::StoppedAfterTakeOver {
                name: "ana".to_owned(),
                took_over_from: from(),
                source: Box::new(inner),
            };
            let (took, record, inner) = draw_stopped(wrapped);
            assert_eq!(record, want, "{case}");
            assert!(
                !matches!(inner, AgentStartError::StoppedAfterTakeOver { .. }),
                "{case}: {inner:?}"
            );
            let took = took.expect(case);
            assert_eq!((took.name.as_str(), &took.from), ("ana", &from()), "{case}");
            let mut err = stop(
                LaunchStep::Record,
                record,
                LaunchFault::Draw(Box::new(inner)),
            )
            .after(Some(took));
            for shown in ["the draw's fault", "a signal's fault"] {
                let line = err.took_over_line().expect("a line");
                assert!(line.contains("stays ended"), "{case}, {shown}: {line}");
                assert!(!line.contains("free"), "{case}, {shown}: {line}");
                err.source = LaunchFault::Signalled {
                    signal: StopSignal::Interrupt,
                };
            }
            err.took_over = None;
            assert_eq!(err.took_over_line(), None, "{case}");
        }
        let (took, record, inner) = draw_stopped(board());
        assert_eq!((took, record), (None, RecordState::Removed));
        assert!(
            matches!(inner, AgentStartError::NameTaken { .. }),
            "{inner:?}"
        );
    }

    /// Red: match terminal names by prefix or ignore the exit state.
    #[test]
    fn lost_orch_matches_the_full_session_string_and_ignores_ended_terminals() {
        let listed = [("tab-448", false), ("tab-448-split", true)];
        assert!(!session_running(listed, "tab-448"));
        assert!(!session_running(listed, "tab-44"));
        assert!(session_running(listed, "tab-448-split"));
    }

    /// Red: split the stat line at the first closing parenthesis.
    #[cfg(target_os = "linux")]
    #[test]
    fn lost_orch_linux_stamp_follows_the_whole_process_name() {
        assert_eq!(
            linux_start("42 (a ) b) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 123 23"),
            Some(123)
        );
        assert_eq!(linux_start("42 (a ) b) S 4"), None);
    }

    /// The line a person reads for a name taken over says the old conversation was lost. Red:
    /// drop `its conversation was lost` from `TookOver`'s words.
    #[test]
    fn a_name_taken_over_says_the_old_conversation_was_lost() {
        let took = TookOver {
            name: "orch1".to_owned(),
            from: ShortId::parse("aaaaaa").expect("a short id"),
            name_admitted: true,
        };
        assert_eq!(
            took.to_string(),
            "took over the name orch1 from agent record aaaaaa: \
             that record is ended, and its conversation was lost. This is a new agent under the \
             same name."
        );
    }

    /// A live board lock or an unreadable one must stop the save before the old record ends.
    /// Red: move the board check after the transaction that ends the old record.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_held_or_unreadable_board_lock_leaves_the_old_holder_unchanged() {
        #[derive(Debug, Clone, Copy)]
        enum Board {
            Holds,
            Unreadable,
        }
        for (board, signal) in [
            (Board::Holds, true),
            (Board::Holds, false),
            (Board::Unreadable, true),
            (Board::Unreadable, false),
        ] {
            let case = format!("{board:?}, an interrupt during the draw: {signal}");
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let old = f.save_of_an_earlier_boot("coder", "ana").await;
            let sessions = f.dirs.board_sessions().path.into_std_path_buf();
            std::fs::create_dir_all(&sessions).expect("the sessions folder");
            let serve = match board {
                Board::Holds => Some(
                    hylla_settings::claim_board_name(&sessions, "ana").expect("the serve's lock"),
                ),
                Board::Unreadable => {
                    std::fs::create_dir(sessions.join("ana.lock"))
                        .expect("a folder in the lock's place");
                    None
                }
            };
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: Some("ana".to_owned()),
            };
            let signals = StandInSignals {
                after: None,
                during: signal.then_some(LaunchStep::Record),
                count: usize::from(signal),
            };
            let err = launch_watched(f.ask(who, None), quiet(), signals)
                .await
                .expect_err(&case);
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Record, &RecordState::NoneSaved),
                "{case}: {err}"
            );
            assert_eq!(
                matches!(err.source, LaunchFault::Signalled { .. }),
                signal,
                "{case}: {err:?}"
            );
            // An interrupt may give its own fault, so the check's stop is read only without one.
            if !signal {
                let draw = match &err.source {
                    LaunchFault::Draw(draw) => Some(&**draw),
                    _ => None,
                };
                let at_the_check = match board {
                    Board::Holds => matches!(
                        draw,
                        Some(AgentStartError::NameTaken {
                            by: TakenBy::BoardBeforeSave(_),
                            ..
                        })
                    ),
                    Board::Unreadable => {
                        matches!(draw, Some(AgentStartError::BoardUnreadable { .. }))
                            && err.to_string().contains("ana.lock")
                    }
                };
                assert!(at_the_check, "{case}: {err:?}");
            }
            assert!(err.took_over.is_none(), "{case}");
            assert_eq!(
                f.record(&old).await.expect("the old holder").state,
                AgentState::Living
            );
            assert_eq!(
                f.settings
                    .agent_record_holding_name("ana")
                    .await
                    .expect("read")
                    .expect("holder")
                    .agent
                    .short_id,
                old,
                "{case}"
            );
            drop(serve);
        }
    }

    /// A saved start of a name held by a living record that is not proven of an earlier boot
    /// is refused as not starting and leaves the record as found: a record of this boot, and a
    /// record that stores no boot id. No lock is read, so this runs where no lock read answers.
    ///
    /// Red: in `saved_found`, change `if earlier.as_ref() == Some(&record.agent.short_id) {`
    /// to `if true {`.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_saved_start_refuses_a_name_held_by_a_record_not_of_an_earlier_boot() {
        #[derive(Debug, Clone, Copy)]
        enum Holder {
            ThisBoot,
            NoStoredBoot,
        }
        for holder in [Holder::ThisBoot, Holder::NoStoredBoot] {
            let case = format!("{holder:?}");
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let hosts = f.dirs.agent_hosts().path.into_std_path_buf();
            let live = match holder {
                Holder::ThisBoot => Some(AgentHost::claim(&hosts).expect("a host claim")),
                Holder::NoStoredBoot => None,
            };
            let mark = match &live {
                Some(host) => host.mark(),
                None => Some(AgentHostMark {
                    boot: None,
                    ..unclaimed_earlier_host()
                }),
            };
            let old = f.save_marked("coder", "ana", mark, f.temp.path()).await;
            f.settings
                .agent_record_mark_living(&old)
                .await
                .expect("living");
            let who = LaunchWho::Saved {
                name: "ana".to_owned(),
            };
            let mut started = false;
            let err = launch_agent(f.ask(who, None), noting(&mut started))
                .await
                .expect_err(&case);
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Record, &RecordState::LeftAsFound),
                "{case}: {err}"
            );
            assert!(
                matches!(
                    &err.source,
                    LaunchFault::NotStarting { name, state: AgentState::Living } if name == "ana"
                ),
                "{case}: {err:?}"
            );
            assert_eq!(err.took_over, None, "{case}");
            assert!(!started, "{case}: nothing started");
            let kept = f.record(&old).await.expect("the record is kept");
            assert_eq!(
                (kept.state, kept.holds_name),
                (AgentState::Living, true),
                "{case}"
            );
            let given = f.settings.agent_short_ids_given().await.expect("ids");
            assert_eq!(given.into_iter().collect::<Vec<_>>(), [old], "{case}");
            drop(live);
        }
    }

    /// What [`records_seen`] reads of one record: its state, its name, whether it holds the
    /// name, its start folder and the call it keeps.
    type RecordSeen = (AgentState, String, bool, String, KeptCall);

    /// What a test reads of the store to prove a step changed no agent record: each short id
    /// given, with the state, the name, whether it holds the name, the start folder and the kept
    /// call of its record, when one is kept.
    async fn records_seen(f: &Fixture) -> Vec<(ShortId, Option<RecordSeen>)> {
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        let mut seen = Vec::new();
        for short_id in given {
            let kept = match f.record(&short_id).await {
                Some(record) => {
                    let call = f
                        .settings
                        .agent_record_launch_call(&short_id)
                        .await
                        .expect("the kept call");
                    Some((
                        record.state,
                        record.agent.name,
                        record.holds_name,
                        record.agent.start_folder.as_str().to_owned(),
                        call,
                    ))
                }
                None => None,
            };
            seen.push((short_id, kept));
        }
        seen
    }

    impl Fixture {
        /// Saves a living record `aaaaaa` of the type `coder` that holds `ana`, starts in
        /// `folder` and keeps the model `gpt-made-up-1`, as a host of an earlier boot saved it,
        /// and its short id. Its host's lock is not held.
        async fn ana_of_an_earlier_boot(&self, folder: &Path) -> ShortId {
            let old = self
                .save_marked("coder", "ana", Some(unclaimed_earlier_host()), folder)
                .await;
            let kept = KeptCall {
                call: LaunchCall {
                    model: Some("gpt-made-up-1".to_owned()),
                    ..LaunchCall::default()
                },
                layout: None,
            };
            self.settings
                .agent_record_set_launch_call(&old, &kept)
                .await
                .expect("a kept call");
            self.settings
                .agent_record_mark_living(&old)
                .await
                .expect("living");
            old
        }
    }

    /// The ask of a saved start of `ana`.
    fn saved_ana() -> LaunchWho {
        LaunchWho::Saved {
            name: "ana".to_owned(),
        }
    }

    /// A preview of a name held by a record of an earlier boot shows what the launch would do:
    /// the record's type, its start folder and the call it keeps, or the type's own on a reset;
    /// that the name is taken back, that record ended and kept and its conversation lost, and
    /// the short id new. It ends nothing and saves nothing: the
    /// records, their states and the short ids given are as before, and no host folder is made.
    ///
    /// Red: in `launch_preview`, change `SavedFound::OfAnEarlierBoot(record) => (record, true),`
    /// to `SavedFound::OfAnEarlierBoot(record) => (starting_only(record, name)?, false),`: the
    /// preview is refused as not starting.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_preview_of_a_record_of_an_earlier_boot_shows_the_take_over_and_changes_nothing() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let work = f.temp.path().join("work");
        std::fs::create_dir_all(&work).expect("the kept start folder");
        f.ana_of_an_earlier_boot(&work).await;
        let hosts = f.dirs.agent_hosts().path.into_std_path_buf();
        let (before, hosts_before) = (records_seen(&f).await, hosts.exists());
        let previewed = launch_preview(&f.ask(saved_ana(), None))
            .await
            .expect("a preview");
        let lines = previewed.lines();
        assert_eq!(previewed.type_name, "coder");
        let take_back = format!(
            "name ana is held by agent record aaaaaa, of an earlier boot of this Mac: the start \
             takes the name back, ends that record and keeps it, and its conversation is lost. It \
             starts a new agent with a new short id, of type coder, in {}, with the call shown \
             below",
            work.display()
        );
        assert_eq!(lines.get(1), Some(&take_back), "{lines:#?}");
        assert!(
            lines.iter().any(|line| line.contains("gpt-made-up-1")),
            "the kept call: {lines:#?}"
        );
        let mut reset = f.ask(saved_ana(), None);
        reset.call = LaunchCall {
            reset: true,
            ..LaunchCall::default()
        };
        let fresh = launch_preview(&reset)
            .await
            .expect("a reset preview")
            .lines();
        assert_eq!(fresh.get(1), Some(&take_back), "{fresh:#?}");
        assert!(
            !fresh.iter().any(|line| line.contains("gpt-made-up-1")),
            "a reset does not use the kept call: {fresh:#?}"
        );
        assert!(
            lines.iter().any(|line| line == "made at the save: id"),
            "{lines:#?}"
        );
        assert_eq!(records_seen(&f).await, before, "no record changed");
        assert_eq!(hosts.exists(), hosts_before, "no host folder made");
    }

    /// The save of the call of a name held by a record of an earlier boot works as on a starting
    /// record: it saves the call the record keeps and changes no agent record.
    ///
    /// Red: in `save_call`, change
    /// `SavedFound::Starting(record) | SavedFound::OfAnEarlierBoot(record) => record,` to
    /// `SavedFound::Starting(record) => record,` and
    /// `SavedFound::OfAnEarlierBoot(record) => starting_only(record, name)?,`: the save is
    /// refused as not starting.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_save_of_the_call_of_a_record_of_an_earlier_boot_changes_no_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let work = f.temp.path().join("work");
        std::fs::create_dir_all(&work).expect("the kept start folder");
        f.ana_of_an_earlier_boot(&work).await;
        let before = records_seen(&f).await;
        let save = CallSave {
            profile: Some("kept".to_owned()),
            user: true,
            ..CallSave::default()
        };
        save_call(&f.ask(saved_ana(), None), &save)
            .await
            .expect("the save");
        let profile = f
            .settings
            .start_profile_get(&ProfileName::parse("kept").expect("a name"))
            .await
            .expect("the saved profile");
        assert_eq!(profile.model, "gpt-made-up-1");
        assert_eq!(records_seen(&f).await, before, "no record changed");
    }

    /// A name whose record the launch refuses is refused by the preview, the save and the
    /// launch alike, in the same words, and the record is left as found: a living record of this
    /// boot, a record of an earlier boot whose host's lock is held, and a record that stores no
    /// boot id.
    ///
    /// Red: in `saved_found`, change `if earlier.as_ref() == Some(&record.agent.short_id) {` to
    /// `if true {`.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_name_the_launch_refuses_is_refused_by_the_preview_and_the_save_in_its_words() {
        #[derive(Debug, Clone, Copy)]
        enum Holder {
            ThisBootLiving,
            EarlierBootLockHeld,
            NoStoredBoot,
        }
        for holder in [
            Holder::ThisBootLiving,
            Holder::EarlierBootLockHeld,
            Holder::NoStoredBoot,
        ] {
            let case = format!("{holder:?}");
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let hosts = f.dirs.agent_hosts().path.into_std_path_buf();
            let live = match holder {
                Holder::ThisBootLiving | Holder::EarlierBootLockHeld => {
                    Some(AgentHost::claim(&hosts).expect("a host claim"))
                }
                Holder::NoStoredBoot => None,
            };
            let mark = match (holder, &live) {
                (Holder::ThisBootLiving, Some(host)) => host.mark(),
                (_, Some(host)) => host.mark().map(|mark| AgentHostMark {
                    boot: Some(EARLIER_BOOT.to_owned()),
                    ..mark
                }),
                (_, None) => Some(AgentHostMark {
                    boot: None,
                    ..unclaimed_earlier_host()
                }),
            };
            let old = f.save_marked("coder", "ana", mark, f.temp.path()).await;
            f.settings
                .agent_record_mark_living(&old)
                .await
                .expect("living");
            let before = records_seen(&f).await;
            let previewed = launch_preview(&f.ask(saved_ana(), None))
                .await
                .expect_err(&case);
            let save = CallSave {
                profile: Some("kept".to_owned()),
                user: true,
                ..CallSave::default()
            };
            let saved = save_call(&f.ask(saved_ana(), None), &save)
                .await
                .expect_err(&case);
            let mut started = false;
            let launched = launch_agent(f.ask(saved_ana(), None), noting(&mut started))
                .await
                .expect_err(&case);
            assert!(
                matches!(
                    &launched.source,
                    LaunchFault::NotStarting { name, state: AgentState::Living } if name == "ana"
                ),
                "{case}: {launched:?}"
            );
            assert_eq!(
                (launched.step, &launched.record),
                (LaunchStep::Record, &RecordState::LeftAsFound),
                "{case}"
            );
            let words = launched.to_string();
            assert_eq!(previewed.to_string(), words, "{case}: the preview");
            assert_eq!(saved.to_string(), words, "{case}: the save");
            assert!(!started, "{case}: nothing started");
            assert_eq!(records_seen(&f).await, before, "{case}: no record changed");
            drop(live);
        }
    }

    /// A saved start that would take a name over from a record of an earlier boot whose kept
    /// start folder is gone, is not a folder, cannot be entered, or cannot be checked, is refused
    /// before that record is ended: the record keeps its state, its name and its short id,
    /// nothing new is saved, and the line names the folder and what a person can do, which is not
    /// to restore a folder that could not be checked. The preview refuses it in the same words.
    ///
    /// Red: in `taken_over_start`, drop the check of the kept start folder: the draw ends the
    /// record, and the start fails after it. Also red: in `kept_start_folder`, drop the check
    /// that the folder can be entered: a folder with no search permission passes.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_take_over_whose_start_folder_is_gone_leaves_the_record_as_found() {
        use std::os::unix::fs::PermissionsExt as _;
        #[derive(Debug, Clone, Copy)]
        enum Kept {
            Gone,
            AFile,
            ALoopOfLinks,
            NoEntry,
        }
        /// Gives the folder back its search permission, so the test's folder can be removed.
        struct Enterable(std::path::PathBuf);
        impl Drop for Enterable {
            fn drop(&mut self) {
                // WHY ignored: a folder already removed needs no permission back.
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
            }
        }
        const RESTORE: &str = "Restore the folder and run the same command again";
        const FIX_CAUSE: &str = "Fix the cause in brackets and run the same command again";
        for kept in [Kept::Gone, Kept::AFile, Kept::ALoopOfLinks, Kept::NoEntry] {
            let case = &format!("{kept:?}");
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let work = f.temp.path().join("work");
            let _enterable = Enterable(work.clone());
            let (why, advice) = match kept {
                Kept::Gone => ("does not exist".to_owned(), RESTORE),
                Kept::AFile => {
                    std::fs::write(&work, b"").expect("a file where the folder was");
                    ("is not a folder".to_owned(), RESTORE)
                }
                Kept::ALoopOfLinks => {
                    // A link to itself is a path no one can read, whoever runs the test.
                    std::os::unix::fs::symlink(&work, &work).expect("a link to itself");
                    let err = std::fs::metadata(&work).expect_err("a loop of links");
                    (format!("could not be checked ({err})"), FIX_CAUSE)
                }
                Kept::NoEntry => {
                    std::fs::create_dir(&work).expect("the kept start folder");
                    std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o000))
                        .expect("no permission on the folder");
                    // Root enters any folder: then this case has nothing to show.
                    let Err(err) = std::fs::metadata(work.join(".")) else {
                        continue;
                    };
                    (format!("could not be checked ({err})"), FIX_CAUSE)
                }
            };
            f.ana_of_an_earlier_boot(&work).await;
            let before = records_seen(&f).await;
            let mut started = false;
            let err = launch_agent(f.ask(saved_ana(), None), noting(&mut started))
                .await
                .expect_err(case);
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Record, &RecordState::LeftAsFound),
                "{case}: {err}"
            );
            assert_eq!(err.took_over, None, "{case}");
            let words = format!(
                "stopped at the agent record: the start folder {} that agent ana's record keeps \
                 {why}, so the name ana is not taken back and that record is left as it was. \
                 {advice}, or start the name anew from another folder: hylla launch coder \
                 --name=ana; record: left as found",
                work.display()
            );
            assert_eq!(err.to_string(), words, "{case}");
            assert!(!started, "{case}: nothing started");
            assert_eq!(records_seen(&f).await, before, "{case}: no record changed");
            let previewed = launch_preview(&f.ask(saved_ana(), None))
                .await
                .expect_err(case);
            assert_eq!(previewed.to_string(), words, "{case}: the preview");
            assert_eq!(records_seen(&f).await, before, "{case}: no record changed");
        }
    }

    /// A preview of a name held by a record of an earlier boot follows the launch's order when no
    /// program is found: the launch stops at the program check before it reads the kept start
    /// folder or takes the name back, so the preview checks no folder and says the record is
    /// left as it was, in place of the take-back. The preview and the launch speak of the
    /// program, whether the kept start folder is there or not, and change no record.
    ///
    /// Red: in `launch_preview`, check the kept start folder whatever the program, and in
    /// `LaunchPreview::lines` print the take-back line whatever the program: the preview with
    /// the folder gives the take-back line, and the one without it is refused for the folder.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_preview_of_a_take_over_with_no_program_checks_no_folder_and_takes_nothing_back() {
        #[derive(Debug, Clone, Copy)]
        enum Kept {
            There,
            Gone,
        }
        for kept in [Kept::Gone, Kept::There] {
            let case = &format!("{kept:?}");
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let work = f.temp.path().join("work");
            if matches!(kept, Kept::There) {
                std::fs::create_dir_all(&work).expect("the kept start folder");
            }
            f.ana_of_an_earlier_boot(&work).await;
            let before = records_seen(&f).await;
            let missing = LaunchFault::ProgramNotFound {
                word: "codex".to_owned(),
            }
            .to_string();
            let mut ask = f.ask(saved_ana(), None);
            ask.search_path = None;
            let previewed = launch_preview(&ask).await.expect(case);
            assert_eq!(
                previewed.program,
                PreviewProgram::NoProgram(missing.clone()),
                "{case}"
            );
            let lines = previewed.lines();
            let left = "name ana is held by agent record aaaaaa, of an earlier boot of this \
                        Mac. No program was found, so the start stops before it takes the name \
                        back, and that record is left as it was.";
            assert_eq!(
                lines.get(1).map(String::as_str),
                Some(left),
                "{case}: {lines:#?}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("takes the name back, ends")),
                "{case}: no take-back line: {lines:#?}"
            );
            assert_eq!(previewed.exit_status(), 1, "{case}");
            assert_eq!(
                records_seen(&f).await,
                before,
                "{case}: the preview changed a record"
            );
            let mut ask = f.ask(saved_ana(), None);
            ask.search_path = None;
            let mut started = false;
            let err = launch_agent(ask, noting(&mut started))
                .await
                .expect_err(case);
            assert_eq!(
                (err.step, &err.record, err.source.to_string()),
                (LaunchStep::Program, &RecordState::LeftAsFound, missing),
                "{case}: {err}"
            );
            assert_eq!(err.took_over, None, "{case}");
            assert!(!started, "{case}: nothing started");
            assert_eq!(
                records_seen(&f).await,
                before,
                "{case}: the launch changed a record"
            );
        }
    }

    /// A prompt file refused on a new start comes after the draw, so the stop removes the record
    /// drawn and leaves the file. Its short id stays given.
    ///
    /// Red: in `draw_start`, in the `Err(fault)` arm of
    /// `let prompt = match prompt_text(prompt, context.dirs) {`, change
    /// `undone(context.settings, &drawn.short_id, None, step, fault).await,` to
    /// `stop(step, RecordState::NoneSaved, fault),`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_refused_prompt_file_on_a_new_start_removes_the_record_drawn() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        let path = f.temp.path().join("prompt");
        private_text(&path, b"hello", 0o644);
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let prompt = Some(PromptFrom::File(path.clone()));
        let mut started = false;
        let err = launch_agent(f.ask(who, prompt), noting(&mut started))
            .await
            .expect_err("a refused file");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::PromptFile, &RecordState::Removed),
            "{err}"
        );
        assert!(err.to_string().contains("record: removed"), "{err}");
        assert!(path.exists(), "the refused file is left");
        assert!(!started, "nothing started");
        let (_, stored) = the_one_short_id(&f).await;
        assert!(!stored, "the record is gone");
    }

    /// What a failed draw left of the record is read from its error alone, one case each.
    ///
    /// Red: in `draw_stop_record`, change `| NotAdmitted { .. } => RecordState::Removed,` to
    /// `| NotAdmitted { .. } => RecordState::NoneSaved,`.
    #[test]
    fn a_failed_draw_says_what_it_left_of_the_record() {
        let name = || "ana".to_owned();
        let refused = SettingsError::AgentRecordTaken {
            field: "name",
            value: name(),
        };
        let cases = [
            (AgentStartError::OwnerLost, RecordState::NotConfirmed),
            (
                AgentStartError::RemoveRefusedStart {
                    name: name(),
                    refusal: None,
                    source: Box::new(refused),
                },
                RecordState::NotConfirmed,
            ),
            (
                AgentStartError::NameTaken {
                    name: name(),
                    by: TakenBy::Board,
                },
                RecordState::Removed,
            ),
            (
                AgentStartError::NotAdmitted {
                    name: name(),
                    spelling: None,
                    why: HolderUnknown::NotRegular,
                },
                RecordState::Removed,
            ),
            (
                AgentStartError::NameTaken {
                    name: name(),
                    by: TakenBy::Agent,
                },
                RecordState::NoneSaved,
            ),
            (
                AgentStartError::GivenNameInvalid { name: name() },
                RecordState::NoneSaved,
            ),
            (AgentStartError::Cancelled, RecordState::NoneSaved),
            (
                AgentStartError::NamesUnreadAfterSave(SettingsError::CorruptRow(
                    "board.aliases".to_owned(),
                )),
                RecordState::Removed,
            ),
            (
                AgentStartError::StoppedAfterTakeOver {
                    name: name(),
                    took_over_from: ShortId::parse("aaaaaa").expect("a short id"),
                    source: Box::new(AgentStartError::OwnerLost),
                },
                RecordState::NotConfirmed,
            ),
        ];
        for (err, want) in cases {
            assert_eq!(draw_stop_record(&err), want, "{err:?}");
        }
        let lost = AgentStartError::StoppedAfterTakeOver {
            name: name(),
            took_over_from: ShortId::parse("aaaaaa").expect("a short id"),
            source: Box::new(AgentStartError::OwnerLost),
        };
        let (took, record, inner) = draw_stopped(lost);
        assert_eq!(
            took.map(|took| (took.name, took.from.as_str().to_owned())),
            Some(("ana".to_owned(), "aaaaaa".to_owned()))
        );
        assert_eq!(record, RecordState::NotConfirmed);
        assert!(matches!(inner, AgentStartError::OwnerLost), "{inner:?}");
    }

    /// A preview with a given name puts the name in the line with no mark, lists only the short
    /// id and the board entry as made at the save, and names it in its first line and its
    /// naming line. With no name, the naming line names the rule.
    ///
    /// Red: in `type_line`, change `name: agent_name.unwrap_or(NAME_STAND_IN),` to
    /// `name: NAME_STAND_IN,`.
    #[tokio::test]
    async fn a_preview_with_a_given_name_shows_the_name() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: Some("ana".to_owned()),
        };
        let call = launch_preview(&f.ask(who, None)).await.expect("a preview");
        let at = call
            .words
            .iter()
            .position(|word| word.text == "ana")
            .expect("the name's word");
        assert!(!call.made_at.contains(&at), "{call:?}");
        let made: Vec<&str> = call
            .made_at
            .iter()
            .map(|at| call.words[*at].text.as_str())
            .collect();
        assert_eq!(made, [BOARD_CONFIG_STAND_IN]);
        assert_eq!(call.made_at_save, ["id", "board_config"]);
        assert_eq!(call.given_name.as_deref(), Some("ana"));
        assert_eq!(
            call.lines()[0],
            "preview of agent type builder, named ana (given; the naming rule is not used). \
             Nothing is saved or started."
        );
        assert_eq!(
            call.name_line(),
            "name ana, given: the short id is made when you start it, and the start stops if \
             the name is taken then"
        );

        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let drawn = launch_preview(&f.ask(who, None)).await.expect("a preview");
        assert_eq!(
            drawn.name_line(),
            "naming rule {type}{n}: the name and the short id are made when you start it"
        );
    }

    /// A preview with a given name that is not a board name is refused at the line, as the
    /// launch is, and saves nothing.
    ///
    /// Red: in `launch_preview`, change `check_given(given).map_err(none)?;` to
    /// `let _ = given;`.
    #[tokio::test]
    async fn a_preview_with_a_given_name_that_is_no_board_name_is_refused() {
        let f = fixture().await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: Some("Builder 1".to_owned()),
        };
        let err = launch_preview(&f.ask(who, None))
            .await
            .expect_err("not a board name");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Line, &RecordState::NoneSaved),
            "{err}"
        );
        assert!(
            matches!(
                &err.source,
                LaunchFault::Draw(draw)
                    if matches!(&**draw, AgentStartError::GivenNameInvalid { .. })
            ),
            "{err:?}"
        );
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// The core's words for a first wrapper `ful` that is on no search path. In these tests
    /// `ful` and `ocx` are example wrapper words: each test writes its own stand-in, or none.
    const WRAPPER_MISSING: &str = "no wrapper \"ful\" was found on your login shell's PATH; a \
                                   PATH in the before text is not searched. Install it, or put \
                                   its folder on your login shell's PATH";

    /// Stores `words`, each one literal word, as the words of the start component `component`.
    async fn wrap(settings: &SettingsDb, component: &str, words: &[&str]) {
        let words: Vec<Vec<StartPart>> = words
            .iter()
            .map(|word| vec![StartPart::Text((*word).to_owned())])
            .collect();
        settings
            .start_component_update(&ProfileName::parse(component).expect("a name"), &words)
            .await
            .expect("the wrapped component is stored");
    }

    /// Puts a stand-in wrapper `word` in `folder` that writes each argument it was given, with
    /// a NUL after each, into the file `written`, then exits 0.
    #[cfg(target_os = "macos")]
    fn recording_wrapper(folder: &Path, word: &str, written: &Path) {
        let written = written.to_str().expect("utf8");
        std::fs::create_dir_all(folder).expect("the wrapper's folder");
        let program = folder.join(word);
        let script = format!("#!/bin/sh\nprintf '%s\\0' \"$@\" > '{written}'\nexit 0\n");
        std::fs::write(&program, script).expect("the stand-in wrapper");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in wrapper's mode");
    }

    /// The arguments a recording stand-in wrote into `written`, in order.
    #[cfg(target_os = "macos")]
    fn recorded(written: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(written).expect("the wrapper wrote its arguments");
        let mut args: Vec<String> = text.split('\0').map(str::to_owned).collect();
        assert_eq!(
            args.pop().as_deref(),
            Some(""),
            "each argument ends with a NUL"
        );
        args
    }

    /// A new start of the `coder` type, a copy of the builder that runs the shipped codex
    /// profile, with the prompt `hello` and one extra word.
    fn coder_start(f: &Fixture) -> LaunchAsk {
        let who = LaunchWho::Type {
            name: "coder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let mut ask = f.ask(who, Some(PromptFrom::Text("hello".to_owned())));
        ask.extra = vec!["--extra-one".to_owned()];
        ask
    }

    mod real_program {
        use super::*;

        // The name-lock read exists only on macOS: the tests gated for it start or draw an agent.
        /// A new start saves its call on its record; a saved start with no call of its own uses the
        /// call its record keeps, and one that gives the model uses its own model and keeps it in
        /// place of the old. The `codex` line has no board entry, so no mint runs, and its stand-in ends at
        /// once.
        ///
        /// Red: in `saved_call`, answer `Ok(asked.clone())` always, and the saved preview shows no
        /// model.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn the_call_is_kept_on_the_record_and_a_saved_start_asks_the_same() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let first = LaunchCall {
                model: Some("gpt-made-up-1".to_owned()),
                ..LaunchCall::default()
            };
            let mut ask = f.ask(
                LaunchWho::Type {
                    name: "coder".to_owned(),
                    start_folder: f.temp.path().to_path_buf(),
                    agent_name: None,
                },
                None,
            );
            ask.call = first.clone();
            let launched = launch_agent(ask, quiet()).await.expect("it ran");
            assert_eq!(launched.end, ChildEnd::Exited(3));
            assert_eq!(
                f.record(&launched.short_id)
                    .await
                    .expect("the ended record")
                    .exit,
                AgentExit::Exited(3),
                "the record keeps how its program ended"
            );
            assert_eq!(
                f.settings
                    .agent_record_launch_call(&launched.short_id)
                    .await
                    .expect("the call"),
                KeptCall {
                    call: first.clone(),
                    layout: None
                }
            );

            let short_id = f.save("coder", "c9").await;
            let kept = KeptCall {
                call: first.clone(),
                layout: None,
            };
            f.settings
                .agent_record_set_launch_call(&short_id, &kept)
                .await
                .expect("a kept call");
            let saved = LaunchWho::Saved {
                name: "c9".to_owned(),
            };
            let previewed = launch_preview(&f.ask(saved.clone(), None))
                .await
                .expect("a preview");
            let model: Vec<(&str, bool)> = previewed
                .words
                .iter()
                .filter(|word| word.text.starts_with("--model="))
                .map(|word| (word.text.as_str(), word.changed))
                .collect();
            assert_eq!(model, [("--model=gpt-made-up-1", true)]);

            let second = LaunchCall {
                model: Some("gpt-made-up-2".to_owned()),
                ..LaunchCall::default()
            };
            let mut again = f.ask(saved, None);
            again.call = second.clone();
            let relaunched = launch_agent(again, quiet()).await.expect("it ran");
            assert_eq!(relaunched.short_id, short_id);
            assert_eq!(
                f.settings
                    .agent_record_launch_call(&short_id)
                    .await
                    .expect("the call"),
                KeptCall {
                    call: second,
                    layout: None
                }
            );
        }

        /// A program that does not start removes the record its new start saved, and says so. The
        /// `codex` line has no board entry, so no mint runs; the start folder is not there, so the
        /// start fails and no program runs.
        ///
        /// Red: in `run_child`, in the `Err(cause)` arm of `command.spawn()`, change
        /// `return Err(undone(settings, &short_id, folder.as_deref(), step, fault).await);` to
        /// `return Err(stop(step, RecordState::LeftAsFound, fault));`.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_failed_spawn_removes_the_record() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().join("gone"),
                agent_name: None,
            };
            let mut started = false;
            let err = launch_agent(f.ask(who, None), noting(&mut started))
                .await
                .expect_err("no start folder");
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Spawn, &RecordState::Removed)
            );
            assert!(err.folder.is_none(), "no mint ran, so no run folder: {err}");
            assert!(started, "the caller is told before the start");
            let given: Vec<ShortId> = f
                .settings
                .agent_short_ids_given()
                .await
                .expect("ids")
                .into_iter()
                .collect();
            assert_eq!(given.len(), 1, "one short id was given: {given:?}");
            assert!(f.record(&given[0]).await.is_none(), "the record is gone");
        }

        /// A real child this test starts, stopped through the same function, is reaped: a confirmed
        /// end by the kill signal, and the child is gone. The stop goes to this child alone.
        ///
        /// Red: in `stop_child`, change
        /// `let waited = tokio::time::timeout(bound, child.end()).await;` to
        /// `let waited = Ok::<_, tokio::time::error::Elapsed>(Ok(std::os::unix::process::ExitStatusExt::from_raw(9)));`.
        #[tokio::test]
        async fn a_stopped_child_that_is_reaped_is_a_confirmed_exit() {
            let temp = tempfile::tempdir().expect("tempdir");
            let sleeper = temp.path().join("sleeper");
            std::fs::write(&sleeper, "#!/bin/sh\nexec sleep 30\n").expect("the stand-in");
            std::fs::set_permissions(&sleeper, std::fs::Permissions::from_mode(0o755))
                .expect("the stand-in's mode");
            let mut child = tokio::process::Command::new(&sleeper)
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .expect("the stand-in starts");
            let stopped = stop_child(&mut child, STOP_WAIT).await;
            assert!(
                matches!(stopped, ChildStop::Ended(ChildEnd::Signalled(KILL_SIGNAL))),
                "{stopped:?}"
            );
            assert!(stopped.confirmed(), "{stopped:?}");
            assert!(child.id().is_none(), "the child was reaped");
        }

        /// Nightly only. Keep the child alive on a pipe until both reads have finished.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        #[tokio::test]
        async fn a_spawned_child_records_its_kernel_identity() {
            let f = fixture().await;
            let id = f.save("builder", "builder9").await;
            let mut child = tokio::process::Command::new("/bin/cat")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .expect("start the pipe reader");
            let pid = child.id().expect("spawned pid");
            let bound = bind_owned_child(&f.settings, &id, None, &mut child).await;
            let stamp = process_start(i32::try_from(pid).expect("pid"));
            // Closing stdin lets the reader exit even if an assertion below fails.
            drop(child.stdin.take());
            let status = child.wait().await.expect("reap the pipe reader");
            bound.expect("capture the live child's identity");
            assert!(status.success());
            let stamp = stamp.expect("kernel read").expect("live process");
            assert!(stamp > 0);
            assert_eq!(
                f.settings
                    .agent_child_identity(&id)
                    .await
                    .expect("stored identity"),
                Some((i64::from(pid), stamp))
            );
        }

        /// A saved start keeps its short id and owns the lock named by its record until exit.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_hostless_saved_start_holds_its_recorded_host_until_exit() {
            use std::os::unix::fs::MetadataExt;

            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let id = f.save("coder", "ana").await;
            let gate = f.temp.path().join("gate");
            waiting_stand_in(&f.bin, "codex", &gate);
            let launch = launch_agent(f.ask(saved_ana(), None), quiet());
            let observe = async {
                let living = reaches(&f, &id, AgentState::Living).await;
                let mark = f.record(&id).await.and_then(|record| record.agent.host);
                let lock = mark.as_ref().map(|mark| {
                    let path = f
                        .dirs
                        .agent_hosts()
                        .path
                        .join(format!("host-{}/lock", mark.id));
                    std::fs::File::open(path)
                });
                let held = lock.as_ref().is_some_and(|file| {
                    file.as_ref().is_ok_and(|lock| {
                        matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock))
                    })
                });
                std::fs::write(&gate, b"").expect("release the stand-in");
                (living, mark, lock, held)
            };
            let (result, (living, mark, lock, held)) = tokio::join!(launch, observe);
            let launched = result.expect("saved start");
            assert_eq!(launched.short_id, id);
            assert!(living, "the same record became living");
            let mark = mark.expect("the living saved record names its host");
            assert!(mark.boot.is_some(), "the host kept its boot id");
            let lock = lock
                .expect("the lock named by the host")
                .expect("open lock");
            let meta = lock.metadata().expect("the lock identity");
            assert_eq!((mark.lock.dev, mark.lock.ino), (meta.dev(), meta.ino()));
            assert!(held, "the child owner held the lock");
            lock.try_lock()
                .expect("the owner released the lock on exit");
        }

        /// A launch whose future is dropped after its program started still marks the record ended
        /// when the program ends: the owner task holds the program, not the caller, and the program
        /// runs on until it sees the gate. Before the program ends the record is living.
        ///
        /// Red: in `run_child`, change `let owner = tokio::spawn(own(owned, child, reply));` to
        /// `let owner = tokio::spawn(async {}); own(owned, child, reply).await;`.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_dropped_launch_after_the_spawn_still_ends_the_record_when_the_program_ends() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let gate = f.temp.path().join("gate");
            waiting_stand_in(&f.bin, "codex", &gate);
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: None,
            };
            let (told, heard) = std::sync::mpsc::channel();
            let calls = LaunchCalls {
                starting: Box::new(move |starting| {
                    // WHY ignored: the test reads the short id once; a closed channel fails it below.
                    let _ = told.send(starting.short_id.clone());
                }),
                stopping: Box::new(|_| {}),
                heard_before: Box::new(|| None),
            };
            let mut launch = Box::pin(launch_agent(f.ask(who, None), calls));
            let short_id = tokio::time::timeout(BOUND, async {
                let mut short_id = None;
                loop {
                    tokio::select! {
                        end = &mut launch => panic!("the launch ended before the drop: {end:?}"),
                        () = tokio::time::sleep(POLL) => {}
                    }
                    if short_id.is_none() {
                        short_id = heard.try_recv().ok();
                    }
                    if let Some(short_id) = &short_id {
                        let living = f
                            .record(short_id)
                            .await
                            .is_some_and(|record| record.state == AgentState::Living);
                        if living {
                            return short_id.clone();
                        }
                    }
                }
            })
            .await
            .expect("the program started and its record is living");
            drop(launch);
            let record = f.record(&short_id).await.expect("the record");
            assert_eq!(record.state, AgentState::Living, "the program still runs");
            #[cfg(target_os = "macos")]
            let captured = f
                .settings
                .agent_child_identity(&short_id)
                .await
                .expect("read child identity");
            std::fs::write(&gate, b"").expect("the gate file");
            assert!(
                reaches(&f, &short_id, AgentState::Ended).await,
                "the record is marked ended once the program ends"
            );
            assert!(
                f.temp.path().join("gate.seen").exists(),
                "the program ran on after the drop until it saw the gate"
            );
            #[cfg(target_os = "macos")]
            {
                let child_pid: i64 = std::fs::read_to_string(gate.with_extension("pid"))
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
                let (stored_pid, start) = captured.expect("living record names the spawned child");
                assert_eq!(stored_pid, child_pid);
                assert!(start > 0);
            }
        }

        /// Once its program ends, the owner of a launch marks the record ended, then asks the core,
        /// over its socket, to mark the agent's duties under the record's short id, once. The launch
        /// itself writes nothing on the board: no mark and no notice of any writer. The record names
        /// no terminal, so the ask carries the short id alone.
        ///
        /// Red: in `own_child`, change `Ok(()) => Some(core.agent_ended(&short_id).await),` to
        /// `Ok(()) => None,`.
        #[tokio::test]
        async fn the_owner_asks_the_core_once_its_program_ends() {
            let f = fixture().await;
            let short_id = f.save("builder", "builder9").await;
            assert_eq!(
                f.record(&short_id).await.expect("saved").agent.terminal,
                None
            );
            let (work, limits) = test_board::open(&f.dirs).await;
            let held = test_board::duty_of(&work, &limits, "held", "builder9").await;
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let (heard, asked) = std::sync::mpsc::channel();
            fake_core(&socket, heard);
            let owned = owned_by(&f, &short_id, CoreSocket { socket });
            let launched = tokio::time::timeout(BOUND, own_child(owned, stand_in_child(&f)))
                .await
                .expect("the program ends")
                .expect("the launch ran");
            assert_eq!(launched.end, ChildEnd::Exited(3));
            assert!(launched.end_write.is_ok(), "{launched:?}");
            let record = f.record(&short_id).await.expect("the record is kept");
            assert_eq!(record.state, AgentState::Ended);
            assert_eq!(launched.board_ask, Some(Ok(())), "{launched:?}");
            let got: Vec<String> = asked.try_iter().collect();
            assert_eq!(got, [short_id.as_str().to_owned()]);
            assert_eq!(launched.to_string(), "builder9 ended: exit 3");
            assert_eq!(
                test_board::mark_on(&work, &held).await,
                None,
                "the launch marked"
            );
            let told = test_board::notices(&work, &held, "builder9").await;
            assert!(told.is_empty(), "the launch wrote a notice: {told:?}");
        }

        /// When no core listens on the socket at the program's end, the record is still ended, the
        /// end line says loudly that the board duties were left unmarked, naming the agent and its
        /// short id, and the launch marks nothing itself.
        ///
        /// Red: in `Launched`'s `Display`, drop the `if let Some(Err(why)) = &self.board_ask` part.
        #[tokio::test]
        async fn an_unreachable_core_leaves_the_duties_unmarked_with_a_loud_line() {
            let f = fixture().await;
            let short_id = f.save("builder", "builder9").await;
            let (work, limits) = test_board::open(&f.dirs).await;
            let held = test_board::duty_of(&work, &limits, "held", "builder9").await;
            let dir = socket_dir();
            let core = CoreSocket {
                socket: dir.path().join("s.sock"),
            };
            let owned = owned_by(&f, &short_id, core);
            let launched = tokio::time::timeout(BOUND, own_child(owned, stand_in_child(&f)))
                .await
                .expect("the program ends")
                .expect("the launch ran");
            let record = f.record(&short_id).await.expect("the record is kept");
            assert_eq!(record.state, AgentState::Ended);
            assert!(matches!(&launched.board_ask, Some(Err(_))), "{launched:?}");
            let line = launched.to_string();
            for part in [
                "builder9 ended: exit 3; BOARD DUTIES LEFT UNMARKED",
                "builder9 (abcdef)",
                "not marked",
            ] {
                assert!(line.contains(part), "{line}");
            }
            assert_eq!(test_board::mark_on(&work, &held).await, None, "marked");
        }

        /// The name check before a start is the record's own: a name whose record is ended is free
        /// to give again at once, though its duties on the board are not marked yet and no core
        /// was told of its end. The board's marks play no part in it.
        ///
        /// Red: in `agent_record_save`'s name check in hylla-settings, count an ended record of the
        /// name as holding it.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn an_ended_name_is_given_again_while_its_duties_are_unmarked() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let old = f.save("coder", "ana").await;
            f.settings
                .agent_record_mark_living(&old)
                .await
                .expect("living");
            f.settings
                .agent_record_mark_ended(&old, SystemTime::now().into())
                .await
                .expect("ended");
            let (work, limits) = test_board::open(&f.dirs).await;
            let held = test_board::duty_of(&work, &limits, "held", "ana").await;
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: Some("ana".to_owned()),
            };
            let launched = launch_agent(f.ask(who, None), quiet())
                .await
                .expect("the name is free");
            assert_eq!(launched.name, "ana");
            assert_ne!(launched.short_id, old);
            assert_eq!(test_board::mark_on(&work, &held).await, None, "marked");
        }

        /// A type whose profile is `codex` and that has no model still starts: the codex model
        /// place is optional, so the line leaves it out and the program runs.
        ///
        /// Red: in `SettingsDb::agent_type_start_line`, replace the `missing_model` guard by a
        /// refusal whenever the model is `None` and the profile holds a `{model}` slot
        /// (`Template::holds_slot("model")`). Also red: in `seed/start_profiles.json`, change the
        /// `codex-model` place of `codex` to `"optional": false`.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_codex_type_with_no_model_still_starts() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let coder = f.type_id("coder").await;
            let stored = f
                .settings
                .agent_type_get(&coder)
                .await
                .expect("the coder")
                .expect("the coder is stored");
            assert_eq!(
                stored.declaration.model, "",
                "control: the copy has no model"
            );
            let written = f.temp.path().join("name");
            naming_stand_in(&f.bin, "codex", &written);
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: None,
            };
            let launched = launch_agent(f.ask(who, None), quiet())
                .await
                .expect("a codex type with no model starts");
            assert_eq!(launched.end, ChildEnd::Exited(0));
        }

        /// A name the person gives is the agent's name: the record holds it, and the program gets
        /// it as `HYLLA_AGENT_NAME`.
        ///
        /// Red: in `draw_start`, change `name: drawing.name.map(str::to_owned),` to `name: None,`.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_given_name_is_the_agents_name() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let written = f.temp.path().join("name");
            naming_stand_in(&f.bin, "codex", &written);
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: Some("ana".to_owned()),
            };
            let launched = launch_agent(f.ask(who, None), quiet())
                .await
                .expect("the launch");
            assert_eq!(launched.name, "ana");
            let record = f.record(&launched.short_id).await.expect("the record");
            assert_eq!(record.agent.name, "ana");
            let got = std::fs::read_to_string(&written).expect("the program wrote its name");
            assert_eq!(got, "ana");
        }

        /// A given name held by a living record of an earlier boot is taken over: the caller is
        /// told which record before the start, that record is ended and kept under its short id,
        /// and the new start has a new short id. The `codex` line has no board entry, so no mint
        /// runs; the start folder is not there, so the start fails after the caller is told, and
        /// the new record is removed while the old one stays ended. The caller was told of the
        /// take-over at the start, so the stop does not carry it again.
        ///
        /// Red: in `draw_start`, change
        /// `take_over: Some(context.dirs.clone()),` to
        /// `take_over: None,`: the draw then stops with the name taken. Also red: in
        /// `launch_watched`, change `if told.load(Ordering::SeqCst) {` to `if false {`: the stop
        /// says the take-over a second time.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_given_name_held_by_a_record_of_an_earlier_boot_is_taken_over() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let old = f.save_of_an_earlier_boot("coder", "ana").await;
            let who = LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().join("gone"),
                agent_name: Some("ana".to_owned()),
            };
            let (told, heard) = std::sync::mpsc::channel();
            let calls = LaunchCalls {
                starting: Box::new(move |starting| {
                    // WHY ignored: the test reads it once; a closed channel fails it below.
                    let _ = told.send(starting.clone());
                }),
                stopping: Box::new(|_| {}),
                heard_before: Box::new(|| None),
            };
            let err = launch_agent(f.ask(who, None), calls)
                .await
                .expect_err("no start folder");
            assert_eq!(
                (err.step, &err.record),
                (LaunchStep::Spawn, &RecordState::Removed),
                "{err}"
            );
            let starting = heard
                .try_recv()
                .expect("the caller is told before the start");
            assert_eq!(
                starting.took_over,
                Some(TookOver {
                    name: "ana".to_owned(),
                    from: old.clone(),
                    name_admitted: true,
                })
            );
            assert_ne!(starting.short_id, old, "a new short id");
            assert_eq!(err.took_over, None, "told once, at the start");
            let ended = f.record(&old).await.expect("the old record is kept");
            assert_eq!(ended.state, AgentState::Ended);
            assert!(!ended.holds_name);
            assert!(
                f.record(&starting.short_id).await.is_none(),
                "the new record is removed"
            );
        }

        /// A saved start takes over the record that holds its name only when that record is proven of
        /// an earlier boot by the same proof and the same lock rule as a new start's take-over, in
        /// any state that holds a name. It then ends that record and starts a new agent under the
        /// name with a new short id, of the record's type, in its start folder and with the call
        /// it keeps, and tells the caller of the take-over; the program gets the kept model and
        /// starts in the kept folder. Only an unclaimed start can use its own short id;
        /// a bound one is refused even after its host lets go.
        ///
        /// Red: in `saved_found`, change
        /// `if earlier.as_ref() == Some(&record.agent.short_id) {` to `if false {` (every case
        /// that takes over is refused, or starts under the old short id), or to `if true {` (the
        /// held, replaced, unreadable, this-boot and no-boot cases take over).
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_saved_start_takes_over_only_a_record_proven_of_an_earlier_boot() {
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            enum Holder {
                EarlierBootLivingNoHostFolder,
                EarlierBootStarting,
                EarlierBootMarkedLost,
                EarlierBootLockFree,
                EarlierBootLockHeld,
                EarlierBootLockFileReplaced,
                EarlierBootLockUnreadable,
                ThisBootLiving,
                ThisBootStarting,
                Unclaimed,
                NoStoredBoot,
            }
            #[derive(Debug, PartialEq, Eq)]
            enum Want {
                TakenOver,
                AsSaved,
                AlreadyBound,
                NotStarting,
            }
            for (holder, want) in [
                (Holder::EarlierBootLivingNoHostFolder, Want::TakenOver),
                (Holder::EarlierBootStarting, Want::TakenOver),
                (Holder::EarlierBootMarkedLost, Want::TakenOver),
                (Holder::EarlierBootLockFree, Want::TakenOver),
                (Holder::EarlierBootLockHeld, Want::NotStarting),
                (Holder::EarlierBootLockFileReplaced, Want::NotStarting),
                (Holder::EarlierBootLockUnreadable, Want::NotStarting),
                (Holder::ThisBootLiving, Want::NotStarting),
                (Holder::ThisBootStarting, Want::AlreadyBound),
                (Holder::Unclaimed, Want::AsSaved),
                (Holder::NoStoredBoot, Want::NotStarting),
            ] {
                let f = fixture().await;
                f.add_type("coder", "codex", "{type}{n}").await;
                let written = f.temp.path().join("written");
                arguments_stand_in(&f.bin, "codex", &written);
                let work = f.temp.path().join("work");
                std::fs::create_dir_all(&work).expect("the kept start folder");
                let hosts = f.dirs.agent_hosts().path.into_std_path_buf();
                let claimed = match holder {
                    Holder::Unclaimed
                    | Holder::EarlierBootLivingNoHostFolder
                    | Holder::EarlierBootStarting
                    | Holder::EarlierBootMarkedLost
                    | Holder::NoStoredBoot => None,
                    _ => Some(AgentHost::claim(&hosts).expect("a host claim")),
                };
                let mark = match (holder, claimed.as_ref()) {
                    (Holder::Unclaimed, _) => None,
                    (Holder::NoStoredBoot, _) => Some(AgentHostMark {
                        boot: None,
                        ..unclaimed_earlier_host()
                    }),
                    (_, None) => Some(unclaimed_earlier_host()),
                    (Holder::ThisBootLiving | Holder::ThisBootStarting, Some(host)) => host.mark(),
                    (_, Some(host)) => host.mark().map(|mark| AgentHostMark {
                        boot: Some(EARLIER_BOOT.to_owned()),
                        ..mark
                    }),
                };
                let stored_lock = mark.as_ref().map(|mark| mark.lock);
                let old = f.save_marked("coder", "ana", mark, &work).await;
                let kept = KeptCall {
                    call: LaunchCall {
                        model: Some("gpt-made-up-1".to_owned()),
                        ..LaunchCall::default()
                    },
                    layout: None,
                };
                f.settings
                    .agent_record_set_launch_call(&old, &kept)
                    .await
                    .expect("a kept call");
                if !matches!(
                    holder,
                    Holder::EarlierBootStarting | Holder::ThisBootStarting | Holder::Unclaimed
                ) {
                    f.settings
                        .agent_record_mark_living(&old)
                        .await
                        .expect("living");
                }
                if holder == Holder::EarlierBootMarkedLost {
                    let pass = f
                        .settings
                        .agent_records_lost_pass(&hosts, None)
                        .await
                        .expect("the lost pass");
                    assert_eq!(
                        pass.marked_lost,
                        std::slice::from_ref(&old),
                        "{holder:?}: {pass}"
                    );
                }
                // The claim stays held only where the case needs a live host.
                let live = match holder {
                    Holder::EarlierBootLockHeld | Holder::ThisBootLiving => claimed,
                    _ => {
                        drop(claimed);
                        None
                    }
                };
                if let Some(mark) = stored_lock
                    && matches!(
                        holder,
                        Holder::EarlierBootLockFileReplaced | Holder::EarlierBootLockUnreadable
                    )
                {
                    let lock = std::fs::read_dir(&hosts)
                        .expect("the hosts folder")
                        .map(|entry| entry.expect("an entry").path().join("lock"))
                        .find(|path| {
                            std::fs::metadata(path).is_ok_and(|meta| {
                                use std::os::unix::fs::MetadataExt as _;
                                (meta.dev(), meta.ino()) == (mark.dev, mark.ino)
                            })
                        })
                        .expect("the stored lock file");
                    if holder == Holder::EarlierBootLockFileReplaced {
                        // Made while the first still exists, so it has another inode.
                        let other = lock.with_extension("other");
                        std::fs::write(&other, b"").expect("another lock file");
                        std::fs::rename(&other, &lock).expect("put in the lock file's place");
                    } else {
                        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000))
                            .expect("make the lock file unreadable");
                        assert!(
                            std::fs::File::open(&lock).is_err(),
                            "control: the lock file cannot be opened"
                        );
                    }
                }
                let before = f.record(&old).await.expect("the old record");
                let who = LaunchWho::Saved {
                    name: "ana".to_owned(),
                };
                let (told, heard) = std::sync::mpsc::channel();
                let calls = LaunchCalls {
                    starting: Box::new(move |starting| {
                        // WHY ignored: the test reads it once; a closed channel fails it below.
                        let _ = told.send(starting.clone());
                    }),
                    stopping: Box::new(|_| {}),
                    heard_before: Box::new(|| None),
                };
                let launched = launch_agent(f.ask(who, None), calls).await;
                let why = format!("{holder:?}: {launched:?}");
                match want {
                    Want::AlreadyBound | Want::NotStarting => {
                        let err = launched.expect_err(&why);
                        assert_eq!(
                            (err.step, &err.record),
                            (LaunchStep::Record, &RecordState::LeftAsFound),
                            "{why}"
                        );
                        assert!(
                            match want {
                                Want::AlreadyBound =>
                                    matches!(&err.source, LaunchFault::AlreadyBound { name } if name == "ana"),
                                _ =>
                                    matches!(&err.source, LaunchFault::NotStarting { name, .. } if name == "ana"),
                            },
                            "{why}"
                        );
                        assert_eq!(err.took_over, None, "{why}");
                        assert!(heard.try_recv().is_err(), "{why}: nothing started");
                        let after = f.record(&old).await.expect("the record is kept");
                        assert_eq!(
                            (after.state, after.holds_name),
                            (before.state, true),
                            "{why}"
                        );
                        let given = f.settings.agent_short_ids_given().await.expect("ids");
                        assert_eq!(
                            given.into_iter().collect::<Vec<_>>(),
                            std::slice::from_ref(&old),
                            "{why}"
                        );
                    }
                    Want::AsSaved => {
                        let launched = launched.expect(&why);
                        assert_eq!(launched.short_id, old, "{why}");
                        let starting = heard.try_recv().expect("the caller is told");
                        assert_eq!(starting.took_over, None, "{why}");
                    }
                    Want::TakenOver => {
                        let launched = launched.expect(&why);
                        assert_eq!(launched.end, ChildEnd::Exited(0), "{why}");
                        let starting = heard.try_recv().expect("the caller is told");
                        assert_eq!(
                            starting.took_over,
                            Some(TookOver {
                                name: "ana".to_owned(),
                                from: old.clone(),
                                name_admitted: true,
                            }),
                            "{why}"
                        );
                        assert_ne!(starting.short_id, old, "{why}: a new short id");
                        assert_eq!(starting.short_id, launched.short_id, "{why}");
                        assert_eq!(
                            (starting.name.as_str(), starting.type_name.as_str()),
                            ("ana", "coder"),
                            "{why}"
                        );
                        assert_eq!(starting.folder, work, "{why}");
                        let ended = f.record(&old).await.expect("the old record is kept");
                        assert_eq!(
                            (ended.state, ended.holds_name),
                            (AgentState::Ended, false),
                            "{why}"
                        );
                        let new = f.record(&launched.short_id).await.expect("the new record");
                        assert_eq!(new.agent.type_id, before.agent.type_id, "{why}");
                        assert_eq!(new.agent.start_folder, before.agent.start_folder, "{why}");
                        assert_eq!(
                            f.settings
                                .agent_record_launch_call(&launched.short_id)
                                .await
                                .expect("the call"),
                            kept,
                            "{why}"
                        );
                        let got = std::fs::read_to_string(&written).expect("the program wrote");
                        let mut lines = got.lines();
                        let real = std::fs::canonicalize(&work).expect("the real folder");
                        assert_eq!(lines.next(), real.to_str(), "{why}");
                        assert!(
                            lines.any(|word| word == "--model=gpt-made-up-1"),
                            "{why}: {got}"
                        );
                    }
                }
                drop(live);
            }
        }

        /// A saved start and a new start that give one name at once, while a record of an earlier
        /// boot holds it, take it over once: one ends that record and starts, and the other does
        /// not take it over. The program of the one that starts waits until the other has stopped,
        /// so the name is still held when the other reads or saves. Which of the two wins, and
        /// whether both read before either writes, is not chosen here: the store's own test of two
        /// saves at once holds them at that point. So the store's guards on the end write are not
        /// what this checks: with them dropped, this still passes.
        ///
        /// Red: in `run_begun`, change `took_over: begun.took_over.clone(),` to `took_over: None,`:
        /// no start says it took the name over.
        #[cfg(target_os = "macos")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_saved_and_a_new_start_at_once_take_the_name_over_once() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            let gate = f.temp.path().join("gate");
            waiting_stand_in(&f.bin, "codex", &gate);
            let old = f.save_of_an_earlier_boot("coder", "ana").await;
            let stopped = Arc::new(tokio::sync::Notify::new());
            let (told, heard) = std::sync::mpsc::channel();
            let calls = || {
                let told = told.clone();
                LaunchCalls {
                    starting: Box::new(move |starting: &Starting| {
                        // WHY ignored: the test reads every one below.
                        let _ = told.send(starting.took_over.clone());
                    }),
                    stopping: Box::new(|_| {}),
                    heard_before: Box::new(|| None),
                }
            };
            let run = |who: LaunchWho| {
                let stopped = Arc::clone(&stopped);
                let launch = launch_agent(f.ask(who, None), calls());
                async move {
                    let launched = launch.await;
                    if launched.is_err() {
                        stopped.notify_one();
                    }
                    launched
                }
            };
            let saved = run(LaunchWho::Saved {
                name: "ana".to_owned(),
            });
            let named = run(LaunchWho::Type {
                name: "coder".to_owned(),
                start_folder: f.temp.path().to_path_buf(),
                agent_name: Some("ana".to_owned()),
            });
            let open = async {
                stopped.notified().await;
                std::fs::write(&gate, b"").expect("open the gate");
            };
            let (saved, named, ()) = tokio::time::timeout(Duration::from_secs(60), async {
                tokio::join!(saved, named, open)
            })
            .await
            .expect("one launch stopped and the other ended");
            let answers = [saved, named];
            assert_eq!(
                answers.iter().filter(|answer| answer.is_ok()).count(),
                1,
                "{answers:?}"
            );
            // A late saved read can see the winner either before or after it marks Living.
            for err in answers.iter().filter_map(|answer| answer.as_ref().err()) {
                let lost = match &err.source {
                    LaunchFault::Draw(draw) => matches!(**draw, AgentStartError::NameTaken { .. }),
                    LaunchFault::NotStarting { .. } | LaunchFault::AlreadyBound { .. } => true,
                    _ => false,
                };
                assert!(lost && err.took_over.is_none(), "{answers:?}");
            }
            drop(told);
            let took: Vec<TookOver> = heard.iter().flatten().collect();
            assert_eq!(
                took,
                [TookOver {
                    name: "ana".to_owned(),
                    from: old.clone(),
                    name_admitted: true,
                }],
                "{answers:?}"
            );
            let ended = f.record(&old).await.expect("the old record is kept");
            assert_eq!(ended.state, AgentState::Ended);
        }

        /// It fails when the agent's program does not get every variable of the process that starts
        /// it, or misses a variable of its line. A launch typed into a tab hands on what the tab's
        /// shell exports, the user's `.zshrc` exports too, only so.
        ///
        /// Red: add `command.env_clear();` in `command_of`.
        #[tokio::test]
        async fn the_program_inherits_the_starting_processs_variables_and_gets_its_lines() {
            let folder = tempfile::tempdir().expect("tempdir");
            let spec = ChildSpec {
                wrappers: Vec::new(),
                program: "env".to_owned(),
                args: Vec::new(),
                envs: vec![(
                    "HYLLA_LINE_MARK".to_owned(),
                    OsString::from("from-the-line"),
                )],
            };
            let mut command = command_of(Path::new("/usr/bin/env"), &spec, folder.path());
            let output = command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .output()
                .await
                .expect("run env");
            assert!(output.status.success(), "{output:?}");
            let seen = String::from_utf8_lossy(&output.stdout);
            let lines: std::collections::BTreeSet<&str> = seen.lines().collect();
            assert!(lines.contains("HYLLA_LINE_MARK=from-the-line"), "{seen}");
            let own: Vec<String> = std::env::vars_os()
                .filter_map(|(name, value)| Some(format!("{}={}", name.to_str()?, value.to_str()?)))
                .filter(|pair| !pair.contains('\n'))
                // macOS drops `DYLD_` variables when it starts a system program such as `env`.
                .filter(|pair| !pair.starts_with("DYLD_"))
                .collect();
            assert!(
                own.iter().any(|pair| pair.starts_with("PATH=")),
                "control: this process has a PATH to hand on"
            );
            for pair in &own {
                assert!(
                    lines.contains(pair.as_str()),
                    "{pair} did not reach the program"
                );
            }
        }

        /// A wrapped line starts the wrapper by its absolute path, not the program, and hands it
        /// the program word as stored, the bare word, then the program's arguments, with the extra
        /// words before the prompt's guard: the place for extra words moves by the wrapper count.
        ///
        /// Red: in `command_of`, change `command.args(spec.handed_on());` to
        /// `command.args(spec.wrappers.iter().skip(1));`. Also red: in `child_spec`, change
        /// `let at = start + wrappers.len();` to `let at = start;`.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_wrapped_line_starts_the_wrapper_and_hands_it_the_bare_program_word() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            wrap(&f.settings, "codex-program", &["ful", "codex"]).await;
            let written = f.temp.path().join("args");
            recording_wrapper(&f.bin, "ful", &written);
            let launched = launch_agent(coder_start(&f), quiet())
                .await
                .expect("the launch");
            assert_eq!(
                launched.end,
                ChildEnd::Exited(0),
                "the wrapper ran, not the program"
            );
            let args = recorded(&written);
            assert_eq!(args.first().map(String::as_str), Some("codex"), "{args:?}");
            assert_eq!(
                args[args.len() - 3..],
                ["--extra-one", "--", "hello"],
                "{args:?}"
            );
        }

        /// Two wrappers stand in order: Hylla starts the first, found on the caller's search path,
        /// and hands it the second wrapper word and the program word unchanged. Neither later word
        /// is looked for: here neither is on any search path, and the start goes on.
        ///
        /// Red: in `ChildSpec::handed_on`, change `let later = self.wrappers.iter().skip(1).cloned();`
        /// to `let later = self.wrappers.iter().skip(2).cloned();`. Also red: in `program_path`,
        /// change `if let Some(wrapper) = spec.wrappers.first() {` to
        /// `if let Some(wrapper) = spec.wrappers.last() {`.
        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn two_wrappers_start_the_first_and_later_words_are_not_looked_for() {
            let f = fixture().await;
            f.add_type("coder", "codex", "{type}{n}").await;
            wrap(&f.settings, "codex-program", &["ful", "ocx", "codex"]).await;
            let only = f.temp.path().join("only-the-wrapper");
            let written = f.temp.path().join("args");
            recording_wrapper(&only, "ful", &written);
            let mut ask = coder_start(&f);
            ask.search_path = Some(only.into_os_string());
            let launched = launch_agent(ask, quiet()).await.expect("the launch");
            assert_eq!(launched.end, ChildEnd::Exited(0));
            let args = recorded(&written);
            assert_eq!(args[..2], ["ocx", "codex"], "{args:?}");
            assert_eq!(
                args[args.len() - 3..],
                ["--extra-one", "--", "hello"],
                "{args:?}"
            );
        }
    }

    /// A first wrapper not on the search path stops a new start before anything is saved, in
    /// the exact words.
    ///
    /// Red: in `program_path`, change `if let Some(wrapper) = spec.wrappers.first() {` to
    /// `if let Some(wrapper) = spec.wrappers.get(usize::MAX) {`, so the program is looked for
    /// and started.
    #[tokio::test]
    async fn a_wrapper_missing_on_a_new_start_saves_nothing() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        wrap(&f.settings, "codex-program", &["ful", "codex"]).await;
        let mut started = false;
        let err = launch_agent(coder_start(&f), noting(&mut started))
            .await
            .expect_err("no wrapper");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Program, &RecordState::NoneSaved)
        );
        assert!(
            matches!(&err.source, LaunchFault::WrapperNotFound { word } if word == "ful"),
            "{err:?}"
        );
        assert_eq!(err.source.to_string(), WRAPPER_MISSING);
        assert!(!started, "nothing started");
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }

    /// A first wrapper not on the search path, on a saved start, makes no new record, starts
    /// nothing, and leaves the saved record as it was.
    ///
    /// Red: in `saved_start`, change
    /// `Err((step, fault @ (LaunchFault::NoHome | LaunchFault::WrapperNotFound { .. }))) => {` to
    /// `Err((step, fault @ LaunchFault::NoHome)) => {`.
    #[tokio::test]
    async fn a_wrapper_missing_on_a_saved_start_starts_nothing_and_keeps_the_record() {
        let f = fixture().await;
        f.add_type("coder", "codex", "{type}{n}").await;
        wrap(&f.settings, "codex-program", &["ful", "codex"]).await;
        let short_id = f.save("coder", "coder9").await;
        let saved = f.record(&short_id).await.expect("the saved record");
        let who = LaunchWho::Saved {
            name: "coder9".to_owned(),
        };
        let mut started = false;
        let err = launch_agent(f.ask(who, None), noting(&mut started))
            .await
            .expect_err("no wrapper");
        assert_eq!(
            (err.step, &err.record),
            (LaunchStep::Program, &RecordState::LeftAsFound)
        );
        assert!(
            matches!(&err.source, LaunchFault::WrapperNotFound { word } if word == "ful"),
            "{err:?}"
        );
        assert!(!started, "nothing started");
        assert_eq!(
            f.record(&short_id).await,
            Some(saved),
            "the record is as it was"
        );
        let given = f.settings.agent_short_ids_given().await.expect("ids");
        assert_eq!(given.len(), 1, "no new record");
    }

    /// The preview of a wrapped line names the file Hylla starts, the first wrapper, and the
    /// words it hands it, tags the wrapper's word line, and exits 0.
    ///
    /// Red: in `LaunchPreview::lines`, change `" (wrapper)"` to `""`. Also red: in
    /// `preview_program`, change `Ok((spec, wrapper)) if !spec.wrappers.is_empty() =>` to
    /// `Ok((spec, wrapper)) if false =>`.
    #[tokio::test]
    async fn a_preview_of_a_wrapped_line_names_the_wrapper_and_what_it_is_handed() {
        let f = fixture().await;
        wrap(&f.settings, "claude-program", &["ful", "claude"]).await;
        stand_in(&f.bin, "ful");
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let prompt = Some(PromptFrom::Text("hello".to_owned()));
        let call = launch_preview(&f.ask(who, prompt))
            .await
            .expect("a preview");
        assert_eq!(
            call.program,
            PreviewProgram::Wrapped {
                wrapper: f.bin.join("ful"),
                hands_on: vec!["claude".to_owned()],
            }
        );
        assert_eq!(call.exit_status(), 0);
        let program = format!(
            "program: {}, a wrapper; it is handed \"claude\" to run itself",
            f.bin.join("ful").display()
        );
        assert_eq!(call.program_line(), program);
        let lines = call.lines();
        let at = lines
            .iter()
            .position(|line| line == "claude-program (wrapper): \"ful\"")
            .expect("the wrapper's tagged line");
        assert_eq!(lines[at + 1], "claude-program: \"claude\"", "{lines:?}");
        assert_eq!(lines.last(), Some(&program));
        let guard = lines
            .iter()
            .find(|line| line.starts_with("extra words go before word "))
            .expect("the place for extra words");
        assert_eq!(
            guard,
            "extra words go before word 13, \"--append-system-prompt\""
        );
    }

    /// A preview whose first wrapper is not on the search path says so in the exact words, and
    /// its exit status is 1.
    ///
    /// Red: in `program_path`, change
    /// `return find_program(wrapper, search_path).ok_or_else(|| LaunchFault::WrapperNotFound {`
    /// to
    /// `return find_program(&spec.program, search_path).ok_or_else(|| LaunchFault::WrapperNotFound {`.
    #[tokio::test]
    async fn a_preview_with_no_wrapper_on_the_search_path_says_so_and_gives_1() {
        let f = fixture().await;
        wrap(&f.settings, "claude-program", &["ful", "claude"]).await;
        let who = LaunchWho::Type {
            name: "builder".to_owned(),
            start_folder: f.temp.path().to_path_buf(),
            agent_name: None,
        };
        let call = launch_preview(&f.ask(who, None))
            .await
            .expect("a miss is no refusal");
        assert_eq!(
            call.program,
            PreviewProgram::NoProgram(WRAPPER_MISSING.to_owned())
        );
        assert_eq!(call.program_line(), format!("program: {WRAPPER_MISSING}"));
        assert_eq!(call.exit_status(), 1);
    }
}
