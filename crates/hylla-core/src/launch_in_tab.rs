//! Starts one agent in a terminal tab of its own: checks the start, writes the prompt to a file,
//! saves the agent's record, opens the tab through the session daemon and types the launch line.
//!
//! The line the tab gets is
//! `<hylla> launch --saved=<name> --prompt-file=<path> [<call words>] -- <extra words>`, where
//! the call words are the launch's own call, each change in its option's word, in this order:
//! `--profile=`, `--model=`, then each `--set=`, `--unset=`, `--use=`, `--word=`, `--add=` and
//! `--drop=`. Each value rides in its option's own word, so a name that starts with a hyphen is
//! never read as an option. The prompt itself never goes on the line: it can hold any text, and the line
//! must be plain characters. The launched program reads it from the file.
//!
//! Each call runs its order once and looks up no earlier launch. The caller keeps its own receipt.
//! Every step that can refuse runs before the steps that leave something behind, and a step that
//! fails takes back what the steps before it made, except where the launched program may still
//! need it.
//!
//! No outcome holds the prompt, a word or the terminal's environment. A refusal names its input
//! by kind, or an extra word by its number.

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hylla_sessions::Open;
use hylla_settings::launcher_arguments::VALUE_LIMIT;
use hylla_settings::{CallEditError, LaunchCall, ProfileFaultKind};

use crate::launch_ask::READY_WITHIN;
use crate::launch_line::{LaunchLineError, launch_line};
use crate::open_and_type::{Outcome, Reason, open_and_type};

/// How the program's path must end: a `/` and its file name. The bytes are compared, because
/// a path's file name drops a trailing `/` or `/.`, and such a path names a folder.
const PROGRAM_END: &[u8] = b"/hylla";

/// The name the line is first built with when the workflow declared none. The save draws the
/// real one later; this only proves the rest of the line can be built before anything is saved.
/// It is not held to the limits on a tab's name: only a name the agent gets is.
const STAND_IN_NAME: &str = "agent";

/// The name of the private folder the launch keeps its prompt files in, inside the request's
/// prompt folder.
pub const PROMPT_FOLDER: &str = "hylla-prompts";

/// The permission bits of the group and of others. The private prompt folder has none of them.
const NOT_OWNER_BITS: u32 = 0o077;

/// The owner's permission bits. The private prompt folder has all of them, so its owner can
/// make, find and remove the prompt files in it.
const OWNER_BITS: u32 = 0o700;

/// The write bits of the group and of others. The prompt folder has none of them, unless it has
/// the sticky bit.
const OTHERS_WRITE_BITS: u32 = 0o022;

/// The sticky bit: in a folder that has it, only an entry's owner, the folder's owner and root
/// can rename or remove the entry.
const STICKY_BIT: u32 = 0o1000;

/// The user id of root, who can change any folder anyway.
const ROOT: u32 = 0;

/// The start of every prompt file's name.
const PROMPT_FILE_HEAD: &str = "hylla-prompt-";

/// The end of every prompt file's name.
const PROMPT_FILE_TAIL: &str = ".txt";

/// The most bytes the part of a prompt file's name made from the session's name may take, so
/// the whole name stays well inside the 255 bytes a file name may have.
const PROMPT_FILE_PART_MAX: usize = 200;

/// The place of the word that holds the name among the words of the line, counted from one.
const NAME_AT: usize = 2;

/// The place of the word that holds the prompt file's path, counted from one.
const PATH_AT: usize = 3;

/// How many words of the line come before the first extra word when the launch's call is
/// empty: the call's words stand right after them, before the extra words.
const EXTRAS_AFTER: usize = 4;

/// What the caller holds of the agents' records: the settings database, or a test double.
pub trait AgentStarts {
    /// Whether an agent of `agent_type` can start with `prompt`, `extra_words` and the
    /// launch's own `call`: the start profile it asks for, or its type's own, with its changes.
    /// A refusal stops the launch before anything is saved or written.
    fn check_start(
        &self,
        agent_type: &str,
        prompt: &str,
        extra_words: &[String],
        call: &LaunchCall,
    ) -> Result<(), StartRefused>;

    /// Saves the record of an agent that is starting in terminal `session`, under `name`, or
    /// under a name it draws when `name` is `None`.
    ///
    /// It must not panic once the record is saved: the launch never learns its short id then,
    /// so it cannot take the record back.
    fn save_starting(&self, name: Option<&str>, session: &str) -> Result<Saved, SaveRefused>;

    /// Removes the record of a start that never began, found by its short id.
    fn remove_unstarted(&self, short_id: &str) -> Result<Removal, RemovalFailed>;
}

/// Why a change the launch's call makes to its start line was refused. It shows no value and
/// no word text the person typed, so it can go back to any caller whole.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallRefusal {
    /// A change is not in its flag's form, clashes with another, or names a place, a word or a
    /// before-text name the start profile does not have.
    #[error(transparent)]
    Edit(#[from] CallEditError),
    /// A change names a start component no row has.
    #[error("no start component named {0:?}")]
    NoComponent(String),
    /// A name a change gives looks like a key value. The name is not shown.
    #[error("a name a change gives looks like a key value; keys do not go into a start line")]
    KeyLikeName,
    /// After the changes, the line breaks a rule every start line keeps.
    #[error("after the changes the line cannot start: {}", .0.rule())]
    Line(ProfileFaultKind),
}

/// Why the check of a start refused it. Nothing was saved or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartRefused {
    /// No agent type has the launch's type id.
    #[error("no agent type has the launch's type id")]
    NoSuchType,
    /// The agent type names no start profile, or its profile is not stored, so it has no start
    /// line.
    #[error("the agent type has no start profile, so it has no start line")]
    NoStartLine,
    /// The start profile the launch asks for is not stored.
    #[error("the start profile the launch asks for is not stored")]
    NoSuchProfile,
    /// A change the launch's call makes to its start line does not fit the profile, names a
    /// component no row has, or leaves a line that cannot start.
    #[error("a change the launch asks for to its start line is refused: {0}")]
    CallRefused(CallRefusal),
    /// The agent type's start line has no place for a prompt, and the launch gives one.
    #[error("the agent type's start line has no place for a prompt")]
    NoPromptPlace,
    /// The agent type's start line cannot be filled with the launch's values.
    #[error("the agent type's start line cannot be filled with the launch's values")]
    LineNotFilled,
    /// An extra word gives again a flag the agent type's start line already fills, such as
    /// `--model`.
    #[error(
        "an extra word gives again a flag the agent type's start line already fills, such as \
         --model from the type's model; change the type with hylla_admin_agent_type_upsert \
         instead"
    )]
    RepeatedFlag,
    /// The start line gives no program that would start: its program is not on the search
    /// path, the line names none, a word before the program is not `NAME=value`, or a word
    /// before it uses the home folder and none was given.
    #[error(
        "the start line gives no program that would start: its program is not on the search \
         path, the line names none, a word before it is wrong, or no home folder was given"
    )]
    NoProgram,
    /// The agent type's name moved to another type, or went away, while the start was checked.
    #[error("the agent type changed while the start was checked")]
    TypeChanged,
    /// The check was asked about another agent type than the one its records are for.
    #[error("the check was asked about another agent type than the launch's")]
    OtherType,
    /// The start folder is not UTF-8 text.
    #[error("the start folder is not UTF-8 text")]
    StartFolderNotText,
    /// The agent type or its start line could not be read.
    #[error("the agent type could not be read")]
    NotRead,
    /// The check gave no answer within its bound.
    #[error("the check of the start gave no answer in time")]
    NoAnswer,
}

/// Why the save of a record refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveRefused {
    /// Another agent holds the name. Nothing was saved.
    NameTaken(String),
    /// The declared name is not a board name, or is the name Hylla's own notes are signed with.
    /// Nothing was saved.
    GivenNameInvalid,
    /// The declared name starts with a hyphen. Nothing was saved.
    GivenNameHyphen,
    /// The save refused for another reason. Nothing was saved.
    Other,
}

/// How a failed tab start gave up its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// Undo removed the record.
    Removed,
    /// A terminal exit or another undo had already removed the record.
    AlreadyGone,
}

/// The removal of a record failed. The record may still be there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovalFailed;

/// A record the save made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// What the record is found by.
    pub short_id: String,
    /// The agent's name as saved: the declared one, or the one the save drew.
    pub name: String,
}

/// The terminal the tab runs, as the caller's settings give it.
pub struct Terminal {
    /// The shell and its arguments.
    pub argv: Vec<String>,
    /// The shell's whole environment. The daemon starts the shell with this and nothing else.
    pub env: Vec<(String, String)>,
    /// The terminal's width in columns.
    pub cols: u16,
    /// The terminal's height in rows.
    pub rows: u16,
    /// How much output the daemon keeps for the next client to attach.
    pub ring_bytes: usize,
    /// The longest tab name the daemon keeps, in characters.
    pub name_max_chars: u64,
}

/// One launch, as the caller gives it. It has no `Debug`, so the prompt, the words and the
/// environment are never formatted.
pub struct LaunchRequest {
    /// The session daemon's socket.
    pub socket: PathBuf,
    /// The terminal session's name. The caller chooses it; the launch never changes it.
    pub session: String,
    /// The space the terminal belongs to. A launch always names one: the daemon keeps a session
    /// opened in a space from every other client until its opener lets go, so no client takes
    /// the tab over before the line is typed.
    pub space: String,
    /// The desktop destination, only when the caller chose one.
    pub requested_space: Option<String>,
    /// The id of the agent's type.
    pub agent_type: String,
    /// The agent's declared name, or `None` when the save is to draw one.
    pub name: Option<String>,
    /// The folder the shell starts in. Absolute.
    pub start_folder: PathBuf,
    /// The folder the launch keeps its private prompt folder in, named [`PROMPT_FOLDER`].
    /// Absolute, and never a shared temporary folder: the caller holds to that, as the launch
    /// does not check it.
    ///
    /// Others may read it, as they often may an agent's start folder. But only its owner and
    /// root may change it, so that nobody else can move the private folder away and put their
    /// own in its place: a prompt folder its group or others can write, without the sticky bit,
    /// or one another user owns, is refused. The private folder inside it is made with mode
    /// 0700 when it is missing. One of that name that is a link, not a folder, another user's,
    /// or not mode 0700 in its permission bits is refused and left as it is. Only the mode bits
    /// and the owners are read: an access control list is not seen, and nor are the folders
    /// above the prompt folder.
    pub prompt_folder: PathBuf,
    /// The installed `hylla` program. Absolute, and its file name is exactly `hylla`.
    pub hylla: PathBuf,
    /// The rendered prompt, written to the prompt file as it is.
    pub prompt: String,
    /// The words that follow `--` on the line, each one word.
    pub extra_words: Vec<String>,
    /// The launch's own call: the start profile in place of its type's own, the model and the
    /// changes to the line. The check reads it, and the line carries each part in its option's
    /// word, so the typed launch uses it and keeps it on the record.
    pub call: LaunchCall,
    /// How long the open and the typing may take.
    pub within: Duration,
    /// The terminal the tab runs.
    pub terminal: Terminal,
}

/// What a launch left: the record, its name and the terminal it was started in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// The saved record's short id.
    pub short_id: String,
    /// The agent's saved name, which is also the tab's name.
    pub name: String,
    /// The terminal session's name.
    pub session: String,
}

/// What was wrong with a word of the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WordFault {
    /// The word was empty.
    #[error("is empty")]
    Empty,
    /// The word held a byte outside 0x20 to 0x7e.
    #[error("holds a byte that is not a plain character")]
    NotPlain,
    /// The agent's name held only spaces, which the daemon refuses as a tab's name.
    #[error("holds only spaces")]
    OnlySpaces,
    /// The agent's name was longer than the terminal's limit on a tab's name.
    #[error("is longer than a tab's name may be")]
    TooLong,
}

/// Why a launch stopped before any record was saved. Nothing was opened, and no prompt file
/// was left behind.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The program's path does not start at the root.
    #[error("the program is not an absolute path")]
    ProgramNotAbsolute,
    /// The program's file name is not `hylla`.
    #[error("the program's file name is not hylla")]
    ProgramNotHylla,
    /// The program's path holds a byte that is not a plain character.
    #[error("the program's path holds a byte that is not a plain character")]
    ProgramNotPlain,
    /// The start folder does not start at the root.
    #[error("the start folder is not an absolute path")]
    StartFolderNotAbsolute,
    /// The start folder is not UTF-8, which the daemon's open request needs.
    #[error("the start folder is not UTF-8 text")]
    StartFolderNotText,
    /// The prompt folder does not start at the root.
    #[error("the prompt folder is not an absolute path")]
    PromptFolderNotAbsolute,
    /// The private prompt folder could not be made or looked at. A missing prompt folder is
    /// never made.
    #[error("the private prompt folder could not be made or looked at ({0})")]
    PromptFolderNotMade(io::ErrorKind),
    /// A symbolic link is at the private prompt folder's name. It was left as it is.
    #[error("the private prompt folder is a symbolic link; it was left as it is")]
    PromptFolderIsLink,
    /// Something that is not a folder is at the private prompt folder's name. It was left as it
    /// is.
    #[error("the private prompt folder is not a folder; it was left as it is")]
    PromptFolderNotFolder,
    /// The private prompt folder belongs to another user. It was left as it is.
    #[error("the private prompt folder belongs to another user; it was left as it is")]
    PromptFolderNotOwned,
    /// The private prompt folder lets its group or others in. It was left as it is.
    #[error("the private prompt folder is open to its group or others; it was left as it is")]
    PromptFolderNotPrivate,
    /// The private prompt folder does not let its owner read, write and enter it, so no prompt
    /// file can be made and found in it. It was left as it is.
    #[error("the private prompt folder does not let its owner in fully; it was left as it is")]
    PromptFolderLocked,
    /// The prompt folder lets a user other than its owner and root change it: its group or
    /// others can write it and it has no sticky bit, or another user owns it. Such a user could
    /// put their own private prompt folder in place of this one.
    #[error("the prompt folder lets another user change it")]
    PromptFolderParentOpen,
    /// Another folder took the private prompt folder's place while the prompt file was made.
    #[error("the private prompt folder changed while the prompt file was made")]
    PromptFolderChanged,
    /// The bound on the open and the typing was zero.
    #[error("the bound on the open was zero")]
    NoTime,
    /// The terminal names no shell to start.
    #[error("the terminal names no shell")]
    NoShell,
    /// The terminal keeps no output, which the daemon refuses.
    #[error("the terminal keeps no output")]
    NoOutputKept,
    /// The space is empty or holds a control character, which the daemon refuses.
    #[error("the space is empty or holds a control character")]
    SpaceNotOneLine,
    /// The prompt holds more bytes than the launched command reads from its prompt file.
    #[error(
        "the prompt holds more than {} bytes, the most the launched command reads from its \
         prompt file",
        VALUE_LIMIT
    )]
    PromptTooLarge,
    /// The check of the start refused it.
    #[error("the check of the start refused it: {0}")]
    Start(StartRefused),
    /// The agent's name cannot go on the line.
    #[error("the agent's name {0}")]
    Name(WordFault),
    /// The prompt file's path cannot go on the line.
    #[error("the prompt file's path {0}")]
    PromptFilePath(WordFault),
    /// A word of the launch's call cannot go on the line.
    #[error("a word of the launch's call {0}")]
    CallWord(WordFault),
    /// The extra word at this place among the extra words, counted from one, cannot go on the
    /// line.
    #[error("extra word {at} {fault}")]
    ExtraWord {
        /// The word's place among the extra words, counted from one.
        at: usize,
        /// What was wrong with it.
        fault: WordFault,
    },
    /// A file or a link is already at the prompt file's name. It was left as it is.
    #[error("something is already at the prompt file's name; it was left as it is")]
    PromptFileExists,
    /// The prompt file could not be made or written.
    #[error("the prompt file could not be written ({0})")]
    PromptFileNotWritten(io::ErrorKind),
    /// The save found that the declared name is not a board name, or is the name Hylla's own
    /// notes are signed with.
    #[error(
        "the agent's name is not a name an agent may be given: a board name of only a-z, 0-9, \
         '-', '_' and '.', and not {:?}, which Hylla's own notes are signed with",
        hylla_runtime::agent_end::CORE_WRITER
    )]
    GivenNameInvalid,
    /// The save found that the declared name starts with a hyphen, which a program would read
    /// as an option.
    #[error("the agent's name starts with '-', which a program would read as an option")]
    GivenNameHyphen,
    /// The save refused for a reason other than the name.
    #[error("the save of the agent's record refused")]
    SaveRefused,
}

/// Why a launch took back the record it saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unstarted {
    /// The line could not be built with the saved name.
    LineNotBuilt(Refusal),
    /// The open was not sent, so no terminal exists.
    NotTried(Reason),
    /// The connect to the daemon failed, or the daemon could not start the terminal, so no
    /// terminal exists.
    NotCreated(Reason),
    /// The daemon already held a session of that name. Nothing was typed into it.
    SessionInUse,
    /// The daemon created the terminal, and nothing was typed into it: its shell showed no
    /// output within the launch's bound, and the terminal was asked to close, or its shell ended
    /// before it showed any.
    NotTyped(Reason),
}

impl fmt::Display for Unstarted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LineNotBuilt(why) => write!(f, "the line could not be built: {why}"),
            Self::NotTried(why) => write!(f, "the terminal was not asked for: {why}"),
            Self::NotCreated(why) => write!(f, "no terminal was opened: {why}"),
            Self::SessionInUse => {
                f.write_str("a terminal of that name was already there; nothing was typed")
            }
            Self::NotTyped(why) => {
                write!(f, "the terminal was opened and nothing was typed: {why}")
            }
        }
    }
}

/// A launch that saved a record and then took it back, because the line was never typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    /// Why the line was never typed.
    pub why: Unstarted,
    /// The record that was saved, and the terminal the launch asked for.
    pub receipt: Receipt,
    /// Whether the record was removed. When not, a person finds it by the receipt's short id.
    pub removal: Result<Removal, RemovalFailed>,
    /// Whether nothing is at the prompt file's name now: this call's file is gone, and nothing
    /// else was put at its name. Something else at the name is left as it is, and this is false.
    pub prompt_file_removed: bool,
}

impl fmt::Display for Undone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}; ", self.why)?;
        match self.removal {
            Ok(Removal::Removed) => f.write_str("the saved record was removed")?,
            Ok(Removal::AlreadyGone) => f.write_str("the start was already taken back")?,
            Err(RemovalFailed) => write!(
                f,
                "the saved record {} could not be removed and must be removed by hand",
                self.receipt.short_id
            )?,
        }
        if !self.prompt_file_removed {
            f.write_str("; something may still be at the prompt file's name")?;
        }
        Ok(())
    }
}

/// How one call of [`launch_in_tab()`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// The tab was opened and the line typed. The record and the prompt file stay.
    Typed(Receipt),
    /// The tab may be open and the line may run. The record and the prompt file stay, because
    /// the launched program may still read the file.
    Unknown(Receipt, Reason),
    /// The launch stopped before any record was saved.
    Refused(Refusal),
    /// Another agent holds the declared name. Nothing was saved or opened, and the prompt file
    /// was removed.
    NameTaken(String),
    /// A record was saved, but the line was never typed, so the record was taken back.
    Undone(Undone),
}

impl fmt::Display for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Typed(receipt) => write!(
                f,
                "agent {} ({}) was launched in terminal {}",
                receipt.name, receipt.short_id, receipt.session
            ),
            Self::Unknown(receipt, why) => write!(
                f,
                "agent {} ({}) was saved, and terminal {} may hold its launch line: {why}; the \
                 record and the prompt file stay",
                receipt.name, receipt.short_id, receipt.session
            ),
            Self::Refused(why) => write!(f, "nothing was saved: {why}"),
            Self::NameTaken(words) => f.write_str(words),
            Self::Undone(undone) => write!(f, "nothing was launched: {undone}"),
        }
    }
}

/// Launches one agent in a new terminal tab named for it, in this order:
///
/// 1. Refuses a program path that is not absolute or whose file name is not `hylla`, a start
///    folder or a prompt folder that is not absolute, and what the daemon would refuse only
///    after the open is sent: a zero bound, no shell, no output kept, an empty space or one with
///    a control character. Refuses a prompt longer than the launched command reads from its
///    prompt file, too, since that command would refuse it only inside the tab.
/// 2. Asks `starts` to check the start. A refusal stops here.
/// 3. Builds the line with the declared name, or a stand-in when none is declared, to prove it
///    can be built, and that the daemon takes a declared name as the tab's name. A refusal stops
///    here.
/// 4. Checks that only its owner and root can change the prompt folder, makes the private
///    prompt folder in it when it is missing, checks that, and writes the prompt file in it,
///    new, readable and writable by the user only.
/// 5. Saves the record. A refusal removes the prompt file and stops; a taken name is
///    [`Launch::NameTaken`], and a declared name the save finds is no board name, or starts
///    with a hyphen, is refused by its own kind.
/// 6. Builds the line with the saved name, and checks it as the tab's name.
/// 7. Opens the tab, named for the agent, in the request's space, and types the line once, after
///    the new shell has shown its first output. A shell that shows nothing within the bound gets
///    no line, and its terminal is asked to close.
///
/// When step 6 or 7 fails with nothing typed, the record and the prompt file are removed. When
/// the open's outcome is unknown, both stay. A panic in `starts` or after the prompt file is
/// written removes the prompt file as it unwinds; a panic inside the open, after the line may be
/// typed, removes it too, and the typed command then finds no file. Such a panic leaves the
/// record, because the tab may exist, and the call never returns its short id: a person finds
/// the record by the terminal session's name it was saved with. In a build that aborts on a
/// panic, nothing unwinds and the file stays.
///
/// The private prompt folder stays after every launch, for the next one. A prompt file that
/// stays, after a typed or an unknown launch, is removed by nothing here.
pub fn launch_in_tab(request: LaunchRequest, starts: &impl AgentStarts) -> Launch {
    let LaunchRequest {
        socket,
        session,
        space,
        requested_space,
        agent_type,
        name,
        start_folder,
        prompt_folder,
        hylla,
        prompt,
        extra_words,
        call,
        within,
        terminal,
    } = request;

    if !hylla.is_absolute() {
        return Launch::Refused(Refusal::ProgramNotAbsolute);
    }
    if !hylla.as_os_str().as_encoded_bytes().ends_with(PROGRAM_END) {
        return Launch::Refused(Refusal::ProgramNotHylla);
    }
    if !start_folder.is_absolute() {
        return Launch::Refused(Refusal::StartFolderNotAbsolute);
    }
    let Some(cwd) = start_folder.to_str() else {
        return Launch::Refused(Refusal::StartFolderNotText);
    };
    if !prompt_folder.is_absolute() {
        return Launch::Refused(Refusal::PromptFolderNotAbsolute);
    }
    if within.is_zero() {
        return Launch::Refused(Refusal::NoTime);
    }
    if terminal.argv.is_empty() {
        return Launch::Refused(Refusal::NoShell);
    }
    if terminal.ring_bytes == 0 {
        return Launch::Refused(Refusal::NoOutputKept);
    }
    if space.is_empty() || space.chars().any(char::is_control) {
        return Launch::Refused(Refusal::SpaceNotOneLine);
    }
    if prompt.len() > VALUE_LIMIT {
        return Launch::Refused(Refusal::PromptTooLarge);
    }

    if let Err(why) = starts.check_start(&agent_type, &prompt, &extra_words, &call) {
        return Launch::Refused(Refusal::Start(why));
    }

    let folder = prompt_folder.join(PROMPT_FOLDER);
    let path = folder.join(prompt_file_name(&session));
    let most = terminal.name_max_chars;
    let (proven, held_to) = match name.as_deref() {
        Some(declared) => (declared, Some(most)),
        None => (STAND_IN_NAME, None),
    };
    if let Err(why) = line(&hylla, proven, held_to, &path, &call, &extra_words) {
        return Launch::Refused(why);
    }

    let file = match PromptFile::create(&prompt_folder, &folder, &path, prompt.as_bytes()) {
        Ok(file) => file,
        Err(why) => return Launch::Refused(why),
    };

    let saved = match starts.save_starting(name.as_deref(), &session) {
        Ok(saved) => saved,
        Err(refused) => {
            file.remove();
            return match refused {
                SaveRefused::NameTaken(words) => Launch::NameTaken(words),
                SaveRefused::GivenNameInvalid => Launch::Refused(Refusal::GivenNameInvalid),
                SaveRefused::GivenNameHyphen => Launch::Refused(Refusal::GivenNameHyphen),
                SaveRefused::Other => Launch::Refused(Refusal::SaveRefused),
            };
        }
    };
    let receipt = Receipt {
        short_id: saved.short_id,
        name: saved.name,
        session,
    };

    let typed = match line(
        &hylla,
        &receipt.name,
        Some(most),
        &path,
        &call,
        &extra_words,
    ) {
        Ok(typed) => typed,
        Err(why) => return undo(starts, Unstarted::LineNotBuilt(why), receipt, file),
    };

    let open = Open {
        session: receipt.session.clone(),
        argv: terminal.argv,
        cwd: Some(cwd.to_owned()),
        env: terminal.env,
        cols: terminal.cols,
        rows: terminal.rows,
        ring_bytes: terminal.ring_bytes,
        space: Some(space),
        requested_space,
        name: Some(receipt.name.clone()),
        name_max_chars: Some(terminal.name_max_chars),
    };
    // Subscribe before opening. Disconnect only queues a release; the daemon
    // may not have published the session when open_and_type returns.
    let watch = hylla_sessions::watch(&socket, READY_WITHIN).ok();
    match open_and_type(&socket, open, &typed, within) {
        Outcome::Typed => {
            file.keep();
            if visible(&socket, &receipt.session, watch) {
                Launch::Typed(receipt)
            } else {
                Launch::Unknown(receipt, Reason::NotListed)
            }
        }
        Outcome::Unknown(why) => {
            file.keep();
            Launch::Unknown(receipt, why)
        }
        Outcome::NotTried(why) => undo(starts, Unstarted::NotTried(why), receipt, file),
        Outcome::NotCreated(why) => undo(starts, Unstarted::NotCreated(why), receipt, file),
        Outcome::Existing => undo(starts, Unstarted::SessionInUse, receipt, file),
        Outcome::NotTyped(why) => undo(starts, Unstarted::NotTyped(why), receipt, file),
    }
}

pub(crate) fn visible(socket: &Path, session: &str, watch: Option<hylla_sessions::Watch>) -> bool {
    if let Some(watch) = watch {
        match watch.wait_for_session(session, std::time::Instant::now() + READY_WITHIN) {
            Ok(()) => return true,
            Err(hylla_sessions::ClientError::NoReply { .. }) => return false,
            Err(_) => (),
        }
    }
    hylla_sessions::list(socket, READY_WITHIN)
        .is_ok_and(|tabs| tabs.iter().any(|tab| tab.session == session))
}

/// Removes the saved record and the prompt file of a launch whose line was never typed.
fn undo(starts: &impl AgentStarts, why: Unstarted, receipt: Receipt, file: PromptFile) -> Launch {
    let removal = starts.remove_unstarted(&receipt.short_id);
    let prompt_file_removed = file.remove();
    Launch::Undone(Undone {
        why,
        receipt,
        removal,
        prompt_file_removed,
    })
}

/// The launch line for `name`, the prompt file at `path`, the words of the launch's `call`,
/// and the extra words. When `most` is
/// given, it also refuses a name the daemon would refuse as the tab's name, longer than `most`
/// characters or of only spaces, because the daemon refuses it only after the open is sent. A
/// stand-in name is given no `most`, as no tab gets it.
fn line(
    hylla: &Path,
    name: &str,
    most: Option<u64>,
    path: &Path,
    call: &LaunchCall,
    extra_words: &[String],
) -> Result<Vec<u8>, Refusal> {
    // The option's own word is never empty, so the line builder cannot name an empty name.
    if name.is_empty() {
        return Err(Refusal::Name(WordFault::Empty));
    }
    let name_word = [b"--saved=".as_slice(), name.as_bytes()].concat();
    let path_word = [
        b"--prompt-file=".as_slice(),
        path.as_os_str().as_encoded_bytes(),
    ]
    .concat();
    let call_words = call_words(call);
    let mut words: Vec<&[u8]> = vec![b"launch".as_slice(), &name_word, &path_word];
    words.extend(call_words.iter().map(Vec::as_slice));
    if !extra_words.is_empty() {
        words.push(b"--");
        words.extend(extra_words.iter().map(String::as_bytes));
    }
    let extras_after = EXTRAS_AFTER + call_words.len();
    let built = launch_line(hylla, &words).map_err(|error| refusal_of(error, extras_after))?;
    let Some(most) = most else {
        return Ok(built);
    };
    // The name is plain ASCII here, so its bytes are its characters.
    if name.bytes().all(|byte| byte == b' ') {
        return Err(Refusal::Name(WordFault::OnlySpaces));
    }
    if usize::try_from(most).is_ok_and(|most| name.len() > most) {
        return Err(Refusal::Name(WordFault::TooLong));
    }
    Ok(built)
}

/// The words of `call` on the line, each change in its option's own word, in the order the
/// module's line names.
fn call_words(call: &LaunchCall) -> Vec<Vec<u8>> {
    let word = |option: &str, value: &str| [option.as_bytes(), value.as_bytes()].concat();
    let mut words = Vec::new();
    words.extend(call.profile.iter().map(|value| word("--profile=", value)));
    words.extend(call.model.iter().map(|value| word("--model=", value)));
    for (option, values) in [
        ("--set=", &call.set),
        ("--unset=", &call.unset),
        ("--use=", &call.uses),
        ("--word=", &call.words),
        ("--add=", &call.adds),
        ("--drop=", &call.drops),
    ] {
        words.extend(values.iter().map(|value| word(option, value)));
    }
    words
}

/// The refusal for a line the line builder refused, by the place of the word it named. The
/// first extra word follows the first `extras_after` words.
fn refusal_of(error: LaunchLineError, extras_after: usize) -> Refusal {
    match error {
        LaunchLineError::ProgramNotAbsolute => Refusal::ProgramNotAbsolute,
        LaunchLineError::ProgramNotPlain => Refusal::ProgramNotPlain,
        LaunchLineError::EmptyWord(at) => word_refusal(at, extras_after, WordFault::Empty),
        LaunchLineError::WordNotPlain(at) => word_refusal(at, extras_after, WordFault::NotPlain),
    }
}

/// The refusal for the word at `at` on the line, counted from one. The fixed words are plain,
/// so the builder only ever names the name, the path, a word of the call or an extra word. The
/// call's words stand right after the path, before the extra words.
fn word_refusal(at: usize, extras_after: usize, fault: WordFault) -> Refusal {
    match at {
        NAME_AT => Refusal::Name(fault),
        PATH_AT => Refusal::PromptFilePath(fault),
        at if at <= extras_after => Refusal::CallWord(fault),
        at => Refusal::ExtraWord {
            at: at.saturating_sub(extras_after),
            fault,
        },
    }
}

/// The prompt file's name for terminal `session`. The session's name can hold any character,
/// so only ASCII letters, digits and `-` are kept as they are; every other byte is written as
/// `_` and two lowercase hex digits. The result is plain ASCII with no `/`, so it cannot
/// leave its folder, and different names give different files. A name whose written part would
/// pass [`PROMPT_FILE_PART_MAX`] bytes is cut there; two such names that share that start meet
/// at one file, and the second launch is refused because the file exists.
fn prompt_file_name(session: &str) -> String {
    let mut part = String::new();
    for byte in session.bytes() {
        let piece = if byte.is_ascii_alphanumeric() || byte == b'-' {
            char::from(byte).to_string()
        } else {
            format!("_{byte:02x}")
        };
        if part.len() + piece.len() > PROMPT_FILE_PART_MAX {
            break;
        }
        part.push_str(&piece);
    }
    format!("{PROMPT_FILE_HEAD}{part}{PROMPT_FILE_TAIL}")
}

/// A prompt file this call made. It is removed when dropped, a drop in a panic too, unless the
/// launch keeps it.
struct PromptFile {
    path: PathBuf,
    /// The file's device and inode, so only the file this call made is removed.
    id: (u64, u64),
    /// Kept or removed already: the drop does nothing.
    settled: bool,
}

impl PromptFile {
    /// Checks the prompt folder `parent`, makes the private prompt `folder` in it when it is
    /// missing and checks that, then makes the file at `path` inside it, new and with mode 0600
    /// from its making, and writes `bytes` to it. Anything already at `path`, a link too, is
    /// refused and left as it is. The new file belongs to the user this process runs as, so the
    /// owners of both folders are checked against it before a byte is written.
    ///
    /// The private folder is looked at again then, by its device and inode: a folder put in its
    /// place that is still there is refused. A swap undone before that look is not seen. Only
    /// this user and root can make such a swap, as the checks of the prompt folder hold.
    fn create(parent: &Path, folder: &Path, path: &Path, bytes: &[u8]) -> Result<Self, Refusal> {
        let checked = private_folder(parent, folder)?;
        let mut file: File = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| match e.kind() {
                io::ErrorKind::AlreadyExists => Refusal::PromptFileExists,
                kind => Refusal::PromptFileNotWritten(kind),
            })?;
        let made = match file.metadata() {
            Ok(made) => made,
            Err(e) => {
                // Without its identity the file cannot be told from one put there later, so it
                // is removed by its path at once.
                let _ = fs::remove_file(path);
                return Err(Refusal::PromptFileNotWritten(e.kind()));
            }
        };
        let guard = Self {
            path: path.to_owned(),
            id: (made.dev(), made.ino()),
            settled: false,
        };
        // A failed check drops the guard, which removes the empty file.
        if made.uid() != checked.owner {
            return Err(Refusal::PromptFolderNotOwned);
        }
        if checked.parent_owner != made.uid() && checked.parent_owner != ROOT {
            return Err(Refusal::PromptFolderParentOpen);
        }
        match fs::symlink_metadata(folder) {
            Ok(now) if (now.dev(), now.ino()) == checked.id => {}
            _ => return Err(Refusal::PromptFolderChanged),
        }
        // A failed write drops the guard, which removes the file.
        file.write_all(bytes)
            .and_then(|()| file.flush())
            .map_err(|e| Refusal::PromptFileNotWritten(e.kind()))?;
        Ok(guard)
    }

    /// Leaves the file for the launched program.
    fn keep(mut self) {
        self.settled = true;
    }

    /// Removes the file, and gives whether nothing is at its name now.
    fn remove(mut self) -> bool {
        self.settled = true;
        remove_ours(&self.path, self.id)
    }
}

impl Drop for PromptFile {
    fn drop(&mut self) {
        if !self.settled {
            let _ = remove_ours(&self.path, self.id);
        }
    }
}

/// Removes the file at `path` if it is still the one with `id`, and gives whether nothing is at
/// that name afterwards. Something else put at that name is left as it is, and gives false. The
/// check and the removal are two steps, so a file put at the name between them is removed. Only
/// this user and root can put one there: the private prompt folder is open to its owner alone,
/// and the prompt folder lets nobody else move it, as long as nobody else can change a folder
/// above them.
fn remove_ours(path: &Path, id: (u64, u64)) -> bool {
    match fs::symlink_metadata(path) {
        Ok(found) if (found.dev(), found.ino()) == id => fs::remove_file(path).is_ok(),
        Ok(_) => false,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// A private prompt folder as it was checked.
struct Checked {
    /// Its device and inode, so a folder put in its place is told apart.
    id: (u64, u64),
    /// The user it belongs to.
    owner: u32,
    /// The user the prompt folder around it belongs to.
    parent_owner: u32,
}

/// Checks that the prompt folder `parent` exists and that its group and others cannot write it,
/// unless it has the sticky bit. Then makes `folder` in it with mode 0700 when nothing is at
/// its name, and checks what is there: a folder, not a link, whose permission bits are 0700
/// exactly. Only the last part of the path is made. A folder that fails a check is refused and
/// never changed.
///
/// Mode 0700 exactly, not only no bits for the group and others: a folder its owner cannot
/// write or enter, such as one a strict umask made, would refuse every later launch at the
/// file instead of saying what is wrong.
///
/// Only the mode bits and the owners are read. An access control list, which the mode bits do
/// not show, is not seen.
fn private_folder(parent: &Path, folder: &Path) -> Result<Checked, Refusal> {
    // Followed if it is a link: the folder it names is the one others must not change.
    let around = match fs::metadata(parent) {
        Ok(around) => around,
        Err(e) => return Err(Refusal::PromptFolderNotMade(e.kind())),
    };
    if around.mode() & OTHERS_WRITE_BITS != 0 && around.mode() & STICKY_BIT == 0 {
        return Err(Refusal::PromptFolderParentOpen);
    }
    match DirBuilder::new().mode(0o700).create(folder) {
        Ok(()) => {}
        // A link of that name, a dangling one too, is here as well, and the check below sees it.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(Refusal::PromptFolderNotMade(e.kind())),
    }
    let found = fs::symlink_metadata(folder).map_err(|e| Refusal::PromptFolderNotMade(e.kind()))?;
    let kind = found.file_type();
    if kind.is_symlink() {
        return Err(Refusal::PromptFolderIsLink);
    }
    if !kind.is_dir() {
        return Err(Refusal::PromptFolderNotFolder);
    }
    if found.mode() & NOT_OWNER_BITS != 0 {
        return Err(Refusal::PromptFolderNotPrivate);
    }
    if found.mode() & OWNER_BITS != OWNER_BITS {
        return Err(Refusal::PromptFolderLocked);
    }
    Ok(Checked {
        id: (found.dev(), found.ino()),
        owner: found.uid(),
        parent_owner: around.uid(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It fails when a session's name gives a file name that is not plain ASCII, holds a `/`,
    /// is `.` or `..`, is too long, or is the same for two different names.
    #[test]
    fn the_prompt_file_name_stays_in_its_folder_and_tells_names_apart() {
        let long = "x/".repeat(400);
        let names = [
            "agent-1", "../x", "/", ".", "..", "a b", "a_2f", "a/", "\u{e9}", "\n", "", &long,
        ];
        let mut seen = Vec::new();
        for name in names {
            let file = prompt_file_name(name);
            assert!(file.bytes().all(|b| (0x21..=0x7e).contains(&b)), "{file:?}");
            assert!(!file.contains('/'), "{file:?}");
            assert!(file.starts_with(PROMPT_FILE_HEAD), "{file:?}");
            assert!(file.len() <= 255, "{} bytes", file.len());
            assert!(!seen.contains(&file), "{name:?} gives {file:?} twice");
            seen.push(file);
        }
        assert_eq!(prompt_file_name("agent-1"), "hylla-prompt-agent-1.txt");
        assert_eq!(prompt_file_name("a b/_"), "hylla-prompt-a_20b_2f_5f.txt");
    }

    /// The longest tab name the line checks here.
    const MOST: u64 = 8;

    /// It fails when a word refused on the line is named by the wrong kind, or an extra word by
    /// another number than its place among the extra words, or when a name the daemon refuses as
    /// a tab's name is let through.
    #[test]
    fn each_word_refused_is_named_by_its_kind_or_its_number_among_the_extra_words() {
        let hylla = Path::new("/bin/hylla");
        let path = Path::new("/p/f");
        let words = |w: &[&str]| w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            line(hylla, "", Some(MOST), path, &LaunchCall::default(), &[]),
            Err(Refusal::Name(WordFault::Empty))
        );
        assert_eq!(
            line(
                hylla,
                "n\u{e9}",
                Some(MOST),
                path,
                &LaunchCall::default(),
                &[]
            ),
            Err(Refusal::Name(WordFault::NotPlain))
        );
        assert_eq!(
            line(
                hylla,
                "n",
                Some(MOST),
                Path::new("/p/\u{e9}"),
                &LaunchCall::default(),
                &[]
            ),
            Err(Refusal::PromptFilePath(WordFault::NotPlain))
        );
        assert_eq!(
            line(
                hylla,
                "n",
                Some(MOST),
                path,
                &LaunchCall::default(),
                &words(&["a", "", "b"])
            ),
            Err(Refusal::ExtraWord {
                at: 2,
                fault: WordFault::Empty,
            })
        );
        assert_eq!(
            line(
                hylla,
                "n",
                Some(MOST),
                path,
                &LaunchCall::default(),
                &words(&["\t"])
            ),
            Err(Refusal::ExtraWord {
                at: 1,
                fault: WordFault::NotPlain,
            })
        );
        assert_eq!(
            line(
                Path::new("/b\u{e9}/hylla"),
                "n",
                Some(MOST),
                path,
                &LaunchCall::default(),
                &[]
            ),
            Err(Refusal::ProgramNotPlain)
        );
        assert_eq!(
            line(hylla, "   ", Some(MOST), path, &LaunchCall::default(), &[]),
            Err(Refusal::Name(WordFault::OnlySpaces))
        );
        assert_eq!(
            line(
                hylla,
                "123456789",
                Some(MOST),
                path,
                &LaunchCall::default(),
                &[]
            ),
            Err(Refusal::Name(WordFault::TooLong))
        );
        assert!(
            line(
                hylla,
                "12345678",
                Some(MOST),
                path,
                &LaunchCall::default(),
                &[]
            )
            .is_ok()
        );
        assert!(line(hylla, "123456789", None, path, &LaunchCall::default(), &[]).is_ok());
        assert!(line(hylla, "   ", None, path, &LaunchCall::default(), &[]).is_ok());
        assert!(line(hylla, " x ", Some(MOST), path, &LaunchCall::default(), &[]).is_ok());
        let built = line(
            hylla,
            "n",
            Some(MOST),
            path,
            &LaunchCall::default(),
            &words(&["x"]),
        )
        .expect("plain words");
        assert_eq!(
            String::from_utf8_lossy(&built),
            "'/bin/hylla' 'launch' '--saved=n' '--prompt-file=/p/f' '--' 'x'"
        );
        let bare =
            line(hylla, "n", Some(MOST), path, &LaunchCall::default(), &[]).expect("plain words");
        assert!(!String::from_utf8_lossy(&bare).contains("'--'"));
        let hyphen = line(hylla, "-x", Some(MOST), path, &LaunchCall::default(), &[])
            .expect("a name with a hyphen first");
        assert!(String::from_utf8_lossy(&hyphen).contains("'--saved=-x'"));
    }

    /// It fails when the line drops a part of the launch's call, puts one after the `--` that
    /// ends the options, or names a refused call word as an extra word or counts the extra
    /// words from the wrong place once the call's words stand before them.
    #[test]
    fn the_line_carries_the_launchs_call_before_the_extra_words() {
        let hylla = Path::new("/bin/hylla");
        let path = Path::new("/p/f");
        let words = |w: &[&str]| w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let profiled = LaunchCall {
            profile: Some("codex".to_owned()),
            ..LaunchCall::default()
        };
        let built =
            line(hylla, "n", Some(MOST), path, &profiled, &words(&["x"])).expect("plain words");
        assert_eq!(
            String::from_utf8_lossy(&built),
            "'/bin/hylla' 'launch' '--saved=n' '--prompt-file=/p/f' '--profile=codex' '--' 'x'"
        );
        let whole = LaunchCall {
            reset: false,
            profile: Some("codex".to_owned()),
            model: Some("m".to_owned()),
            set: words(&["A=1"]),
            unset: words(&["B"]),
            uses: words(&["2=c"]),
            words: words(&["1.1=x"]),
            adds: words(&["3=d"]),
            drops: words(&["4"]),
        };
        let bare = line(hylla, "n", Some(MOST), path, &whole, &[]).expect("plain words");
        assert_eq!(
            String::from_utf8_lossy(&bare),
            "'/bin/hylla' 'launch' '--saved=n' '--prompt-file=/p/f' '--profile=codex' \
             '--model=m' '--set=A=1' '--unset=B' '--use=2=c' '--word=1.1=x' '--add=3=d' \
             '--drop=4'"
        );
        let not_plain = LaunchCall {
            profile: Some("codex".to_owned()),
            set: words(&["A=c\u{e9}"]),
            ..LaunchCall::default()
        };
        assert_eq!(
            line(hylla, "n", Some(MOST), path, &not_plain, &[]),
            Err(Refusal::CallWord(WordFault::NotPlain))
        );
        assert_eq!(
            line(hylla, "n", Some(MOST), path, &whole, &words(&["a", "\t"])),
            Err(Refusal::ExtraWord {
                at: 2,
                fault: WordFault::NotPlain,
            })
        );
    }

    /// It fails when a hostile value of any option of the launch's call is not quoted to exactly
    /// these bytes, so that a space, a quote, `$(...)`, a backtick, a semicolon or a backslash
    /// in it would split the word or run as shell syntax; or when a value with a line end is not
    /// refused as a call word.
    #[test]
    fn each_hostile_value_of_the_call_is_quoted_to_exactly_these_bytes() {
        let hylla = Path::new("/bin/hylla");
        let path = Path::new("/p/f");
        let head = "'/bin/hylla' 'launch' '--saved=n' '--prompt-file=/p/f' ";
        type Build = fn(String) -> LaunchCall;
        let options: [(&str, Build); 8] = [
            ("--profile=", |value| LaunchCall {
                profile: Some(value),
                ..LaunchCall::default()
            }),
            ("--model=", |value| LaunchCall {
                model: Some(value),
                ..LaunchCall::default()
            }),
            ("--set=", |value| LaunchCall {
                set: vec![value],
                ..LaunchCall::default()
            }),
            ("--unset=", |value| LaunchCall {
                unset: vec![value],
                ..LaunchCall::default()
            }),
            ("--use=", |value| LaunchCall {
                uses: vec![value],
                ..LaunchCall::default()
            }),
            ("--word=", |value| LaunchCall {
                words: vec![value],
                ..LaunchCall::default()
            }),
            ("--add=", |value| LaunchCall {
                adds: vec![value],
                ..LaunchCall::default()
            }),
            ("--drop=", |value| LaunchCall {
                drops: vec![value],
                ..LaunchCall::default()
            }),
        ];
        // Each value, and what follows the option's name in its quoted word, which starts
        // with a quote and the option's name.
        let rows: [(&str, &str); 11] = [
            ("a b", "a b'"),
            ("it's", r"it'\''s'"),
            ("'", r"'\'"),
            (r#"say "hi""#, r#"say "hi"'"#),
            ("$(touch p)", "$(touch p)'"),
            ("`touch p`", "`touch p`'"),
            ("a;touch p;#", "a;touch p;#'"),
            ("-x", "-x'"),
            (r"x\", r"x'\\"),
            (r"\'", r"'\\\'"),
            ("A=it's = $(id) b", r"A=it'\''s = $(id) b'"),
        ];
        for (option, call) in options {
            for (value, tail) in rows {
                let built = line(hylla, "n", Some(MOST), path, &call(value.to_owned()), &[])
                    .expect("plain words");
                assert_eq!(
                    String::from_utf8_lossy(&built),
                    format!("{head}'{option}{tail}"),
                    "{option} with {value:?}"
                );
            }
            assert_eq!(
                line(
                    hylla,
                    "n",
                    Some(MOST),
                    path,
                    &call("a\ntouch p".to_owned()),
                    &[]
                ),
                Err(Refusal::CallWord(WordFault::NotPlain)),
                "{option} with a line end"
            );
        }
    }
}
