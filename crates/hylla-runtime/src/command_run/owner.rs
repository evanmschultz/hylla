//! The owner of command runs: the state machine every step of a run goes through.
//!
//! It is pure: it reads no clock and starts no process. Every time is passed in. The steps are
//! ask (a new run, Asked), started (Asked to Running), start failed (Asked to Failed with no
//! code, when the process never started) and ended (Running to a final state). Any other step is
//! refused and changes nothing, and a final state never changes again.
//!
//! The owner is the only writer of its store. It holds each folder whose run holds it: a run
//! Asked or Running, and a run that ended but whose record says its folder is still held (see
//! [`crate::command_run::record::FolderHold`]). It knows the runs it asked, and reads the rest
//! from the store at its first ask or its start-up pass, so the one-run-per-folder rule reads the
//! whole store once, not on every ask, and again after a release, so a second record in that
//! folder can hold it. The hold lives in the record, so a restart and any number
//! of start-up passes keep it. Only `release_folder` frees a held folder. A spawner drives
//! `started`, `start_failed` and `ended`, and writes the output to the record's output path.
//!
//! A record the store cannot read is held, never ignored: it may be a newer build's record of a
//! run whose process still works in its folder. The owner holds the folder its bytes name, and
//! while one names no folder that can be read it refuses every ask, keyed or not. Both holds are
//! read again from the store at each load, so a restart and any number of passes keep them.
//! `release_unreadable`, a person's word, ends them: it sets that record aside. Each also ends by
//! itself once its entry in the store reads again: a block on every ask at the next ask, a
//! folder's hold at the next load.
//!
//! Folders are compared as written: `.` parts, repeated separators and a trailing separator are
//! dropped, and no link or `..` is resolved. So two spellings of one folder through a link or a
//! `..` count as two folders.
//!
//! The declared run's `folder_rule` is not read here: the ask names the folder.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_config::ConfigError;
use hylla_config::providers::EnvVarName;
use hylla_settings::DeclaredRunRow;
use uuid::Uuid;

use super::record::{
    COMMAND_RUN_SCHEMA_VERSION, CommandRunRecord, CommandRunState, FOLDER_FREED_NOTE, FolderHold,
};
use super::store::{CommandRunStore, CommandRunStoreError, SetAside, UnreadableRun};
use crate::core_host::{CoreRegistry, PieceOutcome};
use crate::one_line::OneLine;

/// The longest timeout a run may ask for.
pub const COMMAND_RUN_TIMEOUT_CEILING: Duration = Duration::from_secs(24 * 60 * 60);

/// The piece name the start-up pass and its tick register under.
pub const COMMAND_RUN_PIECE: &str = "command-runs";

/// How long the tick waits before it tries again to mark Lost a run the store failed to mark.
pub const COMMAND_RUN_RETRY_INTERVAL: Duration = Duration::from_secs(60);

/// Where a refused environment key name was declared, as a refusal names it. It is a config-key
/// shaped label, never the refused name.
const ENV_KEYS_DECLARED_BY: &str = "command_run";

/// What an asker gives for a new run.
#[derive(Debug, Clone, Copy)]
pub struct CommandRunAsk<'a> {
    /// The declared run to run. Its argv is taken as stored.
    pub declared: &'a DeclaredRunRow,
    /// The absolute folder the run works in.
    pub folder: &'a Path,
    /// The name of the agent or person who asks.
    pub asker: &'a str,
    /// The card the run is asked for, if any.
    pub card: Option<&'a str>,
    /// How long the run may take: at least one millisecond, at most
    /// [`COMMAND_RUN_TIMEOUT_CEILING`].
    pub timeout: Duration,
    /// The names of the environment keys passed to the run. Never a value: each must pass
    /// [`EnvVarName::parse`].
    pub env_key_names: &'a [String],
    /// Whether the folder stays held after any end, a clean one too, until it is released.
    pub hold_until_released: bool,
}

/// How a running run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRunOutcome {
    /// Exit code 0.
    Passed,
    /// Another exit code, or `None` when a signal ended the process.
    Failed {
        /// The exit code, or `None` for a signal.
        code: Option<i32>,
    },
    /// It ran past its timeout and was ended.
    TimedOut,
    /// Someone stopped it.
    Stopped,
}

impl From<CommandRunOutcome> for CommandRunState {
    fn from(outcome: CommandRunOutcome) -> Self {
        match outcome {
            CommandRunOutcome::Passed => Self::Passed,
            CommandRunOutcome::Failed { code } => Self::Failed { code },
            CommandRunOutcome::TimedOut => Self::TimedOut,
            CommandRunOutcome::Stopped => Self::Stopped,
        }
    }
}

/// How much output an ended run left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CommandRunOutput {
    /// How many output bytes were kept.
    pub bytes: u64,
    /// How many output bytes were cut and not kept.
    pub bytes_cut: u64,
}

/// A step after ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRunStep {
    /// Asked to Running.
    Start,
    /// Asked to Failed with no code: the process never started.
    StartFailed,
    /// Running to a final state.
    End,
    /// A held folder released: only from a final state.
    ReleaseFolder,
}

/// Why the owner refused or failed. A refusal changes nothing.
#[derive(Debug, thiserror::Error)]
pub enum CommandRunError {
    /// The folder is not an absolute path.
    #[error("the folder {} is not absolute", .folder.display())]
    FolderNotAbsolute {
        /// The folder given.
        folder: PathBuf,
    },
    /// The folder is not valid UTF-8, so its record cannot hold it.
    #[error("the folder {} is not valid UTF-8", .folder.display())]
    FolderNotText {
        /// The folder given.
        folder: PathBuf,
    },
    /// The asker is empty or only white space, so the record could not say who asked.
    #[error("the asker is blank")]
    AskerBlank,
    /// The releaser is empty or only white space, so the record could not say who released.
    #[error("the releaser is blank")]
    ReleaserBlank,
    /// The timeout is shorter than one millisecond.
    #[error("the timeout is zero")]
    TimeoutZero,
    /// The timeout is over the ceiling.
    #[error("the timeout {timeout:?} is over the ceiling {ceiling:?}")]
    TimeoutOverCeiling {
        /// The timeout given.
        timeout: Duration,
        /// The ceiling.
        ceiling: Duration,
    },
    /// An environment key name fails the crate's one name rule ([`EnvVarName::parse`]), so it may
    /// be a pasted value. The name itself is never repeated here.
    #[error("environment key name number {index} is refused: {source}")]
    EnvKeyNameInvalid {
        /// Its place in the list, from 0.
        index: usize,
        /// The rule that refused it, holding no part of the name.
        #[source]
        source: ConfigError,
    },
    /// A retry key already identifies a different request.
    #[error("the request key does not match the stored request")]
    RequestKeyConflict,
    /// The store cannot establish whether the request key was already used.
    #[error("the stored request keys cannot be verified")]
    RequestKeysUncertain,
    /// Another run holds the folder: it is Asked or Running, or it ended and its folder is held
    /// until released.
    #[error("run {run_id} holds {}: it is {}", .folder.display(), .state.name())]
    FolderBusy {
        /// The folder.
        folder: PathBuf,
        /// The run that holds it.
        run_id: Uuid,
        /// The state of the run that holds it.
        state: CommandRunState,
    },
    /// A record the store cannot read names the folder, so the folder stays held until a person
    /// sets that record aside ([`CommandRunOwner::release_unreadable`]) or, at the next load of
    /// the store, the record reads again.
    #[error(
        "the record at {} cannot be read ({reason}) and names {}: the folder stays held until \
         that record is set aside",
        .place.display(),
        .folder.display()
    )]
    FolderHeldByUnreadable {
        /// The folder.
        folder: PathBuf,
        /// The unreadable record's run folder in the store.
        place: PathBuf,
        /// Why the record cannot be read.
        reason: String,
    },
    /// A record the store cannot read names no folder that can be read, so it may hold any
    /// folder: no ask is taken until a person sets it aside
    /// ([`CommandRunOwner::release_unreadable`]) or it reads again. An entry of the store that
    /// cannot be listed blocks every ask too. Its place is the store's root, which is never set
    /// aside: that block ends by itself once the entry reads again.
    #[error(
        "the record at {} cannot be read ({reason}) and names no folder that can be read: no run \
         is asked until that record is set aside or reads again",
        .place.display()
    )]
    UnreadableBlocksEveryAsk {
        /// The unreadable record's place in the store.
        place: PathBuf,
        /// Why the record cannot be read.
        reason: String,
    },
    /// A time passed in lies before the Unix epoch or past what milliseconds in a `u64` hold.
    #[error("the time given cannot be stored in milliseconds since the Unix epoch")]
    TimeOutOfRange,
    /// No run with this id is stored.
    #[error("run {run_id} is not stored")]
    NotFound {
        /// The run id.
        run_id: Uuid,
    },
    /// The step does not go from the run's state.
    #[error("run {run_id} is {}: the {step:?} step does not go from there", .state.name())]
    StepRefused {
        /// The run id.
        run_id: Uuid,
        /// The state the run is in, unchanged.
        state: CommandRunState,
        /// The step refused.
        step: CommandRunStep,
    },
    /// The store failed.
    #[error(transparent)]
    Store(#[from] CommandRunStoreError),
}

/// What the start-up pass did.
#[derive(Debug, Default)]
pub struct StartUpPass {
    /// Each run marked Lost, as now stored.
    pub marked_lost: Vec<CommandRunRecord>,
    /// Each live run the store failed to mark Lost. It still holds its folder, the pass went on
    /// past it, and the tick tries it again.
    pub not_marked: Vec<NotMarkedRun>,
    /// Each run whose record could not be read. The pass went on past them.
    pub unreadable: Vec<UnreadableRun>,
}

impl StartUpPass {
    /// The most entries of each kind the log line lists. The counts stay exact, and the pass
    /// itself keeps every entry.
    pub const LINE_LIST_CAP: usize = 20;
}

/// One line for a log: the three counts, then each run marked Lost by id, each run not marked by
/// id with its reason, and each unreadable record by place with its reason. Each kind lists at
/// most [`StartUpPass::LINE_LIST_CAP`] entries, then says how many more there are. A place is
/// written in the quoted, escaped form of a path's `Debug`, which is not the rule of
/// [`crate::one_line`]. A reason is written whole, by that rule. So a folder's name cannot break
/// the line or forge another, and an escape in a reason cannot pass for an escaped character.
/// Every part is escaped here, where the line joins them, so the line goes to the host as a
/// [`PieceNote::written`] note and a log writer escapes none of it again. A reason's own `;`
/// and `:` are written as they are, so a reason can read like a further entry: only the counts
/// at the head of the line are exact.
///
/// [`PieceNote::written`]: crate::core_host::PieceNote::written
impl fmt::Display for StartUpPass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "command runs at start: {} marked lost, {} not marked, {} unreadable",
            self.marked_lost.len(),
            self.not_marked.len(),
            self.unreadable.len()
        )?;
        write_capped(f, "marked lost", &self.marked_lost, |f, record| {
            write!(f, "{}", record.run_id)
        })?;
        write_capped(f, "not marked", &self.not_marked, |f, run| {
            write!(f, "{}: {}", run.run_id, reason_line(&run.reason))
        })?;
        write_capped(f, "unreadable", &self.unreadable, |f, run| {
            write!(f, "{:?}: {}", run.place, reason_line(&run.reason))
        })
    }
}

/// What one tick's retry did: each run it marked Lost, and each it still could not mark. When
/// the start-up pass itself failed, the tick runs the whole pass instead, and says so here.
#[derive(Debug, Default)]
pub struct LostMarkRetry {
    /// Each run marked Lost, as now stored.
    pub marked_lost: Vec<CommandRunRecord>,
    /// Each run still not marked. It still holds its folder, and the next tick tries it again.
    pub not_marked: Vec<NotMarkedRun>,
    /// Each run whose record could not be read, when the tick ran the whole start-up pass.
    pub unreadable: Vec<UnreadableRun>,
    /// Why the store could not be listed, when the tick tried the whole start-up pass and it
    /// failed again. The next tick tries it again.
    pub pass_failed: Option<CommandRunStoreError>,
}

impl LostMarkRetry {
    /// Whether the retry had nothing to try.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.marked_lost.is_empty()
            && self.not_marked.is_empty()
            && self.unreadable.is_empty()
            && self.pass_failed.is_none()
    }

    /// Whether something is still left to try, so the tick asks to wake again.
    #[must_use]
    pub fn left_to_try(&self) -> bool {
        !self.not_marked.is_empty() || self.pass_failed.is_some()
    }
}

/// One line for a log, written as the start-up pass writes its own: the two counts, then each
/// run marked Lost by id, each run not marked by id with its reason, and each unreadable record
/// by place with its reason, each kind capped at [`StartUpPass::LINE_LIST_CAP`]; last, when the
/// whole pass failed again, why.
impl fmt::Display for LostMarkRetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "command runs on tick: {} marked lost, {} not marked",
            self.marked_lost.len(),
            self.not_marked.len()
        )?;
        write_capped(f, "marked lost", &self.marked_lost, |f, record| {
            write!(f, "{}", record.run_id)
        })?;
        write_capped(f, "not marked", &self.not_marked, |f, run| {
            write!(f, "{}: {}", run.run_id, reason_line(&run.reason))
        })?;
        write_capped(f, "unreadable", &self.unreadable, |f, run| {
            write!(f, "{:?}: {}", run.place, reason_line(&run.reason))
        })?;
        if let Some(reason) = &self.pass_failed {
            write!(f, "; start-up pass failed again: {}", reason_line(reason))?;
        }
        Ok(())
    }
}

/// Writes `; <label> <entry>` for at most [`StartUpPass::LINE_LIST_CAP`] entries, then
/// `; and <M> more <label>` when there are more.
fn write_capped<T>(
    f: &mut fmt::Formatter<'_>,
    label: &str,
    entries: &[T],
    entry: impl Fn(&mut fmt::Formatter<'_>, &T) -> fmt::Result,
) -> fmt::Result {
    for item in entries.iter().take(StartUpPass::LINE_LIST_CAP) {
        write!(f, "; {label} ")?;
        entry(f, item)?;
    }
    let more = entries.len().saturating_sub(StartUpPass::LINE_LIST_CAP);
    if more > 0 {
        write!(f, "; and {more} more {label}")?;
    }
    Ok(())
}

/// A reason as the log line writes it: whole, on one line, by the rule of [`crate::one_line`].
/// The line has no cap of characters for a reason: [`StartUpPass::LINE_LIST_CAP`] bounds how many
/// it lists.
fn reason_line(reason: &impl fmt::Display) -> String {
    OneLine::whole(&reason.to_string()).to_string()
}

/// A live run the start-up pass could not mark Lost, and why.
#[derive(Debug)]
pub struct NotMarkedRun {
    /// The run's id.
    pub run_id: Uuid,
    /// The store's failure to write it.
    pub reason: CommandRunStoreError,
}

/// Why the registered start-up pass or its tick failed.
#[derive(Debug, thiserror::Error)]
pub enum StartUpPassError {
    /// The pass or the tick's retry itself failed.
    #[error(transparent)]
    Pass(#[from] CommandRunError),
    /// The blocking thread the pass or the retry ran on did not finish.
    #[error("the start-up pass or its tick did not finish: {0}")]
    Join(#[from] tokio::task::JoinError),
}

/// A run that holds its folder.
#[derive(Debug, Clone, Copy)]
struct Hold {
    run_id: Uuid,
    /// The run's state as last stored, so a refused ask can name it.
    state: CommandRunState,
    /// This owner asked it, so its process is not lost and the start-up pass leaves it.
    asked_here: bool,
}

/// A record the store cannot read, as a refused ask names it.
#[derive(Debug, Clone)]
struct UnreadableHold {
    /// Its place in the store.
    place: PathBuf,
    /// Why it cannot be read.
    reason: String,
}

/// The folders held by a run or by an unreadable record, and the live runs the store failed to
/// mark Lost.
#[derive(Debug, Default)]
struct Holds {
    /// Whether the held folders already in the store were read in.
    loaded: bool,
    by_folder: HashMap<PathBuf, Hold>,
    by_key: HashMap<Uuid, Uuid>,
    keys_uncertain: bool,
    /// Each folder an unreadable record names, with the first such record by place.
    unreadable_folders: HashMap<PathBuf, UnreadableHold>,
    /// Each unreadable record that names no folder that can be read. While one stands, every
    /// ask is refused.
    blocks: Vec<UnreadableHold>,
    /// Each live run the last start-up pass or tick failed to mark Lost, for the tick to retry.
    not_marked: Vec<Uuid>,
    /// Whether a start-up pass began and did not finish, so the tick runs the whole pass.
    pass_pending: bool,
}

/// Whether the record's run holds its folder: it is live, or its record says the folder is held.
fn holds_folder(record: &CommandRunRecord) -> bool {
    !record.state.is_final() || record.folder_hold.is_held()
}

impl Holds {
    /// Holds the folder of each record that holds it and whose folder is not held yet. A second
    /// such record in a held folder is not held until the first is released and the store is
    /// read again: a rare edge. Fix once the feature is built; card
    /// edge-two-live-run-records-in-one-folder-only-the-first-holds-it-2026-11-17.
    ///
    /// The unreadable records' holds are built again whole from the listing: each holds the
    /// folder its bytes name, or blocks every ask when they name none. An unreadable record also
    /// makes every request key uncertain.
    fn hold_live(&mut self, listing: &super::store::CommandRunListing) {
        self.keys_uncertain = !listing.unreadable.is_empty();
        self.unreadable_folders.clear();
        self.blocks.clear();
        for run in &listing.unreadable {
            let hold = UnreadableHold {
                place: run.place.clone(),
                reason: run.reason.to_string(),
            };
            match &run.folder {
                Some(folder) => {
                    self.unreadable_folders
                        .entry(folder.clone())
                        .or_insert(hold);
                }
                None => self.blocks.push(hold),
            }
        }
        self.by_key.clear();
        for record in &listing.records {
            if let Some(key) = record.request_key {
                self.keys_uncertain |= self.by_key.insert(key, record.run_id).is_some();
            }
        }
        for record in listing.records.iter().filter(|record| holds_folder(record)) {
            let hold = self.by_folder.entry(record.folder.clone()).or_insert(Hold {
                run_id: record.run_id,
                state: record.state,
                asked_here: false,
            });
            if hold.run_id == record.run_id {
                hold.state = record.state;
            }
        }
        self.loaded = true;
    }

    /// Brings the folder's hold in line with the record as now stored: the run keeps holding a
    /// folder its record says it holds, with its new state, and frees one its record frees.
    fn follow(&mut self, record: &CommandRunRecord) {
        if !holds_folder(record) {
            self.release(record);
            return;
        }
        if let Some(hold) = self
            .by_folder
            .get_mut(&record.folder)
            .filter(|hold| hold.run_id == record.run_id)
        {
            hold.state = record.state;
        }
    }

    /// Frees the record's folder when this run holds it.
    fn release(&mut self, record: &CommandRunRecord) {
        if self
            .by_folder
            .get(&record.folder)
            .is_some_and(|hold| hold.run_id == record.run_id)
        {
            self.by_folder.remove(&record.folder);
        }
    }

    fn asked_here(&self, record: &CommandRunRecord) -> bool {
        self.by_folder
            .get(&record.folder)
            .is_some_and(|hold| hold.run_id == record.run_id && hold.asked_here)
    }
}

/// The owner of command runs over a store.
pub struct CommandRunOwner<S> {
    store: S,
    /// Each folder a run holds: one Asked or Running, or one whose record says its folder is
    /// still held. The lock also makes each step one read and one write that no other step comes
    /// between.
    holds: Mutex<Holds>,
}

impl<S: CommandRunStore> CommandRunOwner<S> {
    /// An owner over `store`. It reads the runs already stored that hold their folders at its
    /// first ask or its start-up pass, whichever comes first.
    pub fn new(store: S) -> Self {
        Self {
            store,
            holds: Mutex::new(Holds::default()),
        }
    }

    /// The store the owner writes.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Asks for a new run. The record is stored in state Asked and returned.
    ///
    /// The argv is the declared run's, as stored. The folder is kept with `.` parts, repeated
    /// separators and a trailing separator dropped; it is compared as written, with no link or
    /// `..` resolved.
    ///
    /// # Errors
    /// [`CommandRunError::FolderNotAbsolute`], [`CommandRunError::FolderNotText`],
    /// [`CommandRunError::AskerBlank`], [`CommandRunError::TimeoutZero`],
    /// [`CommandRunError::TimeoutOverCeiling`], [`CommandRunError::EnvKeyNameInvalid`],
    /// [`CommandRunError::TimeOutOfRange`],
    /// [`CommandRunError::UnreadableBlocksEveryAsk`] while an unreadable record names no folder,
    /// [`CommandRunError::FolderHeldByUnreadable`] when one names this folder,
    /// [`CommandRunError::FolderBusy`] with the run that holds the folder and its state, or a
    /// store failure.
    pub fn ask(
        &self,
        ask: &CommandRunAsk<'_>,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        self.ask_inner(None, ask, now)
    }

    /// Returns the current record when the caller repeats the same request.
    ///
    /// # Errors
    /// As for [`Self::ask`], or a conflict or uncertain key when recovery is unsafe.
    pub fn ask_with_key(
        &self,
        key: Uuid,
        ask: &CommandRunAsk<'_>,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        self.ask_inner(Some(key), ask, now)
    }

    fn ask_inner(
        &self,
        key: Option<Uuid>,
        ask: &CommandRunAsk<'_>,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        if !ask.folder.is_absolute() {
            return Err(CommandRunError::FolderNotAbsolute {
                folder: ask.folder.to_path_buf(),
            });
        }
        if ask.folder.to_str().is_none() {
            return Err(CommandRunError::FolderNotText {
                folder: ask.folder.to_path_buf(),
            });
        }
        let folder: PathBuf = ask.folder.components().collect();
        if ask.asker.trim().is_empty() {
            return Err(CommandRunError::AskerBlank);
        }
        let timeout_ms = timeout_ms(ask.timeout)?;
        for (index, name) in ask.env_key_names.iter().enumerate() {
            EnvVarName::parse(ENV_KEYS_DECLARED_BY, name.clone())
                .map_err(|source| CommandRunError::EnvKeyNameInvalid { index, source })?;
        }
        let asked_at_ms = millis(now)?;

        let mut holds = self.lock();
        // While a block stands the store is read again first, so a block whose entry reads
        // again, or that a person set aside, ends at once.
        if !holds.loaded || !holds.blocks.is_empty() {
            let listing = self.store.list()?;
            holds.hold_live(&listing);
        }
        if let Some(block) = holds.blocks.first() {
            return Err(CommandRunError::UnreadableBlocksEveryAsk {
                place: block.place.clone(),
                reason: block.reason.clone(),
            });
        }
        if let Some(hold) = holds.unreadable_folders.get(&folder) {
            return Err(CommandRunError::FolderHeldByUnreadable {
                place: hold.place.clone(),
                reason: hold.reason.clone(),
                folder,
            });
        }
        if let Some(key) = key {
            if holds.keys_uncertain {
                return Err(CommandRunError::RequestKeysUncertain);
            }
            if let Some(&id) = holds.by_key.get(&key) {
                let record = self.stored(id, &mut holds)?;
                if record.request_key == Some(key)
                    && record.folder == folder
                    && record.asker == ask.asker
                    && record.card.as_deref() == ask.card
                    && record.timeout_ms == timeout_ms
                    && record.env_key_names == ask.env_key_names
                    && record.declared_run_id == ask.declared.id
                    && record.declared_run_name == ask.declared.declaration.name
                    && record.argv == ask.declared.declaration.argv
                    && record.hold_until_released == ask.hold_until_released
                {
                    return Ok(record);
                }
                return Err(CommandRunError::RequestKeyConflict);
            }
        }
        if let Some(hold) = holds.by_folder.get(&folder) {
            return Err(CommandRunError::FolderBusy {
                folder,
                run_id: hold.run_id,
                state: hold.state,
            });
        }
        let run_id = Uuid::new_v4();
        let record = CommandRunRecord {
            schema_version: COMMAND_RUN_SCHEMA_VERSION,
            request_key: key,
            run_id,
            declared_run_id: ask.declared.id.clone(),
            declared_run_name: ask.declared.declaration.name.clone(),
            argv: ask.declared.declaration.argv.clone(),
            folder: folder.clone(),
            asker: ask.asker.to_owned(),
            card: ask.card.map(str::to_owned),
            timeout_ms,
            env_key_names: ask.env_key_names.to_vec(),
            asked_at_ms,
            started_at_ms: None,
            ended_at_ms: None,
            state: CommandRunState::Asked,
            output_path: self.store.output_path(run_id),
            output_bytes: 0,
            output_bytes_cut: 0,
            depends_on: None,
            folder_hold: FolderHold::for_state(CommandRunState::Asked, ask.hold_until_released),
            hold_until_released: ask.hold_until_released,
        };
        if let Err(error) = self.store.put_new(&record) {
            // A final sync can fail after the record became visible.
            holds.loaded = false;
            return Err(error.into());
        }
        if let Some(key) = key {
            holds.by_key.insert(key, run_id);
        }
        holds.by_folder.insert(
            folder,
            Hold {
                run_id,
                state: CommandRunState::Asked,
                asked_here: true,
            },
        );
        Ok(record)
    }

    /// Marks the run's process started: Asked to Running.
    ///
    /// # Errors
    /// [`CommandRunError::NotFound`], [`CommandRunError::StepRefused`] from any state but
    /// Asked, [`CommandRunError::TimeOutOfRange`], or a store failure.
    pub fn started(
        &self,
        run_id: Uuid,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        let started_at_ms = millis(now)?;
        let mut holds = self.lock();
        let mut record = self.stored(run_id, &mut holds)?;
        if record.state != CommandRunState::Asked {
            return Err(CommandRunError::StepRefused {
                run_id,
                state: record.state,
                step: CommandRunStep::Start,
            });
        }
        record.state = CommandRunState::Running;
        record.started_at_ms = Some(started_at_ms);
        self.store.replace(&record)?;
        holds.follow(&record);
        Ok(record)
    }

    /// Marks that the run's process never started: Asked to Failed with no exit code, ended at
    /// `now`. The run frees its folder, unless it asked to hold it until released.
    ///
    /// # Errors
    /// [`CommandRunError::NotFound`], [`CommandRunError::StepRefused`] from any state but
    /// Asked, [`CommandRunError::TimeOutOfRange`], or a store failure.
    pub fn start_failed(
        &self,
        run_id: Uuid,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        let ended_at_ms = millis(now)?;
        let mut holds = self.lock();
        let mut record = self.stored(run_id, &mut holds)?;
        if record.state != CommandRunState::Asked {
            return Err(CommandRunError::StepRefused {
                run_id,
                state: record.state,
                step: CommandRunStep::StartFailed,
            });
        }
        record.state = CommandRunState::Failed { code: None };
        record.ended_at_ms = Some(ended_at_ms);
        record.folder_hold = FolderHold::never_started(record.hold_until_released);
        self.store.replace(&record)?;
        holds.follow(&record);
        Ok(record)
    }

    /// Marks the run ended: Running to the final state `outcome` names, with its output's size.
    /// The folder's hold follows [`FolderHold::for_state`]: an end with an exit code frees it,
    /// unless the run asked to hold it until released; any other end keeps it held.
    ///
    /// # Errors
    /// [`CommandRunError::NotFound`], [`CommandRunError::StepRefused`] from any state but
    /// Running, [`CommandRunError::TimeOutOfRange`], or a store failure.
    pub fn ended(
        &self,
        run_id: Uuid,
        outcome: CommandRunOutcome,
        output: CommandRunOutput,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        let ended_at_ms = millis(now)?;
        let mut holds = self.lock();
        let mut record = self.stored(run_id, &mut holds)?;
        if record.state != CommandRunState::Running {
            return Err(CommandRunError::StepRefused {
                run_id,
                state: record.state,
                step: CommandRunStep::End,
            });
        }
        record.state = outcome.into();
        record.ended_at_ms = Some(ended_at_ms);
        record.output_bytes = output.bytes;
        record.output_bytes_cut = output.bytes_cut;
        record.folder_hold = FolderHold::for_state(record.state, record.hold_until_released);
        self.store.replace(&record)?;
        holds.follow(&record);
        Ok(record)
    }

    /// The record of `run_id`, whoever asked for it, or `None` when no such run is stored.
    ///
    /// # Errors
    /// A store failure, or [`CommandRunStoreError::Unreadable`] for a broken record.
    pub fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunError> {
        Ok(self.store.get(run_id)?)
    }

    /// The start-up pass: every run still Asked or Running becomes Lost, ended at `now`, since
    /// its process died with the host that owned it. A Lost run keeps its folder held, since its
    /// process may still work there. A run this owner asked is left alone. A broken record is
    /// named in the result, does not stop the pass, and holds as the module doc says. A live run
    /// the store fails to mark is named in the result, still holds its folder, and does not stop
    /// the pass either; the tick ([`Self::retry_lost_marks`]) and a later pass try it again. A
    /// second pass marks nothing new and frees nothing: every folder a record holds stays held.
    /// A pass that fails is run whole by the next tick.
    ///
    /// # Errors
    /// [`CommandRunError::TimeOutOfRange`], or a failure of the store's list.
    pub fn mark_lost_at_start(&self, now: SystemTime) -> Result<StartUpPass, CommandRunError> {
        let mut holds = self.lock();
        holds.pass_pending = true;
        let ended_at_ms = millis(now)?;
        let pass = self.pass(&mut holds, ended_at_ms)?;
        holds.pass_pending = false;
        Ok(pass)
    }

    /// The start-up pass's walk over the whole store, under the lock.
    fn pass(
        &self,
        holds: &mut Holds,
        ended_at_ms: u64,
    ) -> Result<StartUpPass, CommandRunStoreError> {
        let listing = self.store.list()?;
        holds.hold_live(&listing);
        holds.not_marked.clear();
        let mut marked_lost = Vec::new();
        let mut not_marked = Vec::new();
        for record in listing.records {
            if record.state.is_final() || holds.asked_here(&record) {
                holds.follow(&record);
                continue;
            }
            match self.mark_lost(record, ended_at_ms, holds) {
                Ok(record) => marked_lost.push(record),
                Err(run) => not_marked.push(run),
            }
        }
        Ok(StartUpPass {
            marked_lost,
            not_marked,
            unreadable: listing.unreadable,
        })
    }

    /// The tick's retry: each live run the last start-up pass or tick failed to mark Lost is
    /// read again and, if still live, marked Lost, ended at `now`. Only those runs are tried,
    /// never a run this owner asked. A run still not marked keeps its folder held and is tried
    /// on the next tick. A run found final already is dropped from the list, and its folder
    /// follows its record.
    ///
    /// When a start-up pass began and did not finish, the tick runs the whole pass instead, with
    /// the same rule for a run this owner asked. If the store's list fails again, the result
    /// says why, and the next tick tries again.
    ///
    /// # Errors
    /// [`CommandRunError::TimeOutOfRange`]. A failed list, read or write is named in the result
    /// instead.
    pub fn retry_lost_marks(&self, now: SystemTime) -> Result<LostMarkRetry, CommandRunError> {
        let ended_at_ms = millis(now)?;
        let mut holds = self.lock();
        let mut retry = LostMarkRetry::default();
        if holds.pass_pending {
            match self.pass(&mut holds, ended_at_ms) {
                Ok(pass) => {
                    holds.pass_pending = false;
                    retry.marked_lost = pass.marked_lost;
                    retry.not_marked = pass.not_marked;
                    retry.unreadable = pass.unreadable;
                }
                Err(reason) => retry.pass_failed = Some(reason),
            }
            return Ok(retry);
        }
        for run_id in std::mem::take(&mut holds.not_marked) {
            let record = match self.store.get(run_id) {
                Ok(Some(record)) => record,
                // The store never removes a run; nothing is left to mark.
                Ok(None) => continue,
                Err(reason) => {
                    holds.not_marked.push(run_id);
                    retry.not_marked.push(NotMarkedRun { run_id, reason });
                    continue;
                }
            };
            if record.state.is_final() || holds.asked_here(&record) {
                holds.follow(&record);
                continue;
            }
            match self.mark_lost(record, ended_at_ms, &mut holds) {
                Ok(record) => retry.marked_lost.push(record),
                Err(run) => retry.not_marked.push(run),
            }
        }
        Ok(retry)
    }

    /// Frees the folder a final run holds, and writes on its record who released it and when.
    /// The run's state does not change. This is the only way a run's held folder is freed: no
    /// restart, start-up pass, tick, ask or time frees it. It ends nothing and signals nothing.
    ///
    /// A run that does not hold its folder is returned as stored, with nothing written: a second
    /// release keeps the first one's name and time.
    ///
    /// # Errors
    /// [`CommandRunError::ReleaserBlank`], [`CommandRunError::TimeOutOfRange`],
    /// [`CommandRunError::NotFound`], [`CommandRunError::StepRefused`] for a run Asked or
    /// Running, or a store failure.
    pub fn release_folder(
        &self,
        run_id: Uuid,
        by: &str,
        now: SystemTime,
    ) -> Result<CommandRunRecord, CommandRunError> {
        if by.trim().is_empty() {
            return Err(CommandRunError::ReleaserBlank);
        }
        let at_ms = millis(now)?;
        let mut holds = self.lock();
        let mut record = self.stored(run_id, &mut holds)?;
        if !record.state.is_final() {
            return Err(CommandRunError::StepRefused {
                run_id,
                state: record.state,
                step: CommandRunStep::ReleaseFolder,
            });
        }
        let FolderHold::Held { why } = record.folder_hold else {
            return Ok(record);
        };
        record.folder_hold = FolderHold::Released {
            was: why,
            by: by.to_owned(),
            at_ms,
            note: FOLDER_FREED_NOTE.to_owned(),
        };
        let replaced = self.store.replace(&record);
        // Another record may hold the same folder (the edge at `Holds::hold_live`): the next
        // ask reads the store again, so that one holds it. A final sync can fail after the
        // record was written, so both steps run whatever the result: this run's hold goes, and
        // the read puts it back when the store still says the run holds the folder.
        holds.release(&record);
        holds.loaded = false;
        replaced?;
        Ok(record)
    }

    /// Sets aside the run folder at `place`, whose record the store cannot read, on a person's
    /// word: the store moves it out of the listed set with every byte kept, and notes who set it
    /// aside and when (for the file store, see [`crate::command_run::FileCommandRunStore`]).
    /// Then the folder the record named is free, and a block it put on every ask ends. While the
    /// record stays unreadable, this is the only way its hold ends. It ends nothing and signals
    /// nothing: a process of that run may still work in its folder.
    ///
    /// A second call writes nothing and returns the first call's note. A record that reads is
    /// refused: its folder is released by [`Self::release_folder`].
    ///
    /// # Errors
    /// [`CommandRunError::ReleaserBlank`], [`CommandRunError::TimeOutOfRange`],
    /// [`CommandRunStoreError::SetAsideReadable`] for a record that reads,
    /// [`CommandRunStoreError::NothingToSetAside`] for a place that is no run folder of the
    /// store, or a store failure.
    pub fn release_unreadable(
        &self,
        place: &Path,
        by: &str,
        now: SystemTime,
    ) -> Result<SetAside, CommandRunError> {
        if by.trim().is_empty() {
            return Err(CommandRunError::ReleaserBlank);
        }
        let at_ms = millis(now)?;
        let mut holds = self.lock();
        let set_aside = self.store.set_aside(place, by, at_ms);
        // The holds follow the records left: the next ask or pass reads the store again. A final
        // sync can fail after the folder was moved, so this holds whatever the result.
        holds.loaded = false;
        Ok(set_aside?)
    }

    /// Marks one live record Lost, ended at `ended_at_ms`, with its folder held. A failed write
    /// is returned, and the run is kept for the tick to retry.
    fn mark_lost(
        &self,
        mut record: CommandRunRecord,
        ended_at_ms: u64,
        holds: &mut Holds,
    ) -> Result<CommandRunRecord, NotMarkedRun> {
        record.state = CommandRunState::Lost;
        record.ended_at_ms = Some(ended_at_ms);
        record.folder_hold = FolderHold::for_state(record.state, record.hold_until_released);
        match self.store.replace(&record) {
            Ok(()) => {
                holds.follow(&record);
                Ok(record)
            }
            Err(reason) => {
                holds.not_marked.push(record.run_id);
                Err(NotMarkedRun {
                    run_id: record.run_id,
                    reason,
                })
            }
        }
    }

    /// The stored record of `run_id`. A record that no longer holds its folder frees it, so a
    /// step whose write landed but then reported a failure does not hold the folder until a
    /// restart. A record that holds its folder keeps it held.
    fn stored(&self, run_id: Uuid, holds: &mut Holds) -> Result<CommandRunRecord, CommandRunError> {
        let record = self
            .store
            .get(run_id)?
            .ok_or(CommandRunError::NotFound { run_id })?;
        holds.follow(&record);
        Ok(record)
    }

    /// A panic part way through a step leaves at most one written record, so the holds are still
    /// usable after a poisoned lock.
    fn lock(&self) -> MutexGuard<'_, Holds> {
        self.holds.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Puts the owner's start-up pass and its tick on `registry` under [`COMMAND_RUN_PIECE`]. Both
/// run on a blocking thread, since the store is sync.
///
/// Its [`StartUpPass`] goes to the host as the call's note, every time the pass succeeds, even
/// when it found nothing, so a log shows the pass ran. Both notes say their line is already
/// written by the rule of [`crate::one_line`]. While a run is not marked, the pass asks
/// to wake after [`COMMAND_RUN_RETRY_INTERVAL`]; otherwise it wants no wake time. A pass that
/// fails is the piece's failure and carries no note; the tick runs it again.
///
/// The tick runs [`CommandRunOwner::retry_lost_marks`]. When it had something to try, its
/// [`LostMarkRetry`] goes to the host as the note, and while something is left to try it asks
/// to wake again after [`COMMAND_RUN_RETRY_INTERVAL`]. With nothing to try it says nothing and
/// wants no wake time.
pub fn register_command_runs<S>(registry: &mut CoreRegistry, owner: Arc<CommandRunOwner<S>>)
where
    S: CommandRunStore + 'static,
{
    let tick_owner = Arc::clone(&owner);
    registry.on_start_noting(COMMAND_RUN_PIECE, move |now| {
        let owner = Arc::clone(&owner);
        async move {
            let pass = tokio::task::spawn_blocking(move || owner.mark_lost_at_start(now)).await??;
            let wake_at = if pass.not_marked.is_empty() {
                None
            } else {
                now.checked_add(COMMAND_RUN_RETRY_INTERVAL)
            };
            Ok::<_, StartUpPassError>(PieceOutcome::noted_written(wake_at, pass))
        }
    });
    registry.on_tick_noting(COMMAND_RUN_PIECE, move |now| {
        let owner = Arc::clone(&tick_owner);
        async move {
            let retry = tokio::task::spawn_blocking(move || owner.retry_lost_marks(now)).await??;
            if retry.is_empty() {
                return Ok::<_, StartUpPassError>(PieceOutcome::default());
            }
            let wake_at = if retry.left_to_try() {
                now.checked_add(COMMAND_RUN_RETRY_INTERVAL)
            } else {
                None
            };
            Ok(PieceOutcome::noted_written(wake_at, retry))
        }
    });
}

fn timeout_ms(timeout: Duration) -> Result<u64, CommandRunError> {
    if timeout > COMMAND_RUN_TIMEOUT_CEILING {
        return Err(CommandRunError::TimeoutOverCeiling {
            timeout,
            ceiling: COMMAND_RUN_TIMEOUT_CEILING,
        });
    }
    // At most the ceiling, so the milliseconds always fit in a u64.
    let ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
    if ms == 0 {
        return Err(CommandRunError::TimeoutZero);
    }
    Ok(ms)
}

fn millis(time: SystemTime) -> Result<u64, CommandRunError> {
    let since = time
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CommandRunError::TimeOutOfRange)?;
    u64::try_from(since.as_millis()).map_err(|_| CommandRunError::TimeOutOfRange)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_outcome_becomes_its_final_state() {
        let pairs = [
            (CommandRunOutcome::Passed, CommandRunState::Passed),
            (
                CommandRunOutcome::Failed { code: Some(3) },
                CommandRunState::Failed { code: Some(3) },
            ),
            (
                CommandRunOutcome::Failed { code: None },
                CommandRunState::Failed { code: None },
            ),
            (CommandRunOutcome::TimedOut, CommandRunState::TimedOut),
            (CommandRunOutcome::Stopped, CommandRunState::Stopped),
        ];
        for (outcome, state) in pairs {
            let ended: CommandRunState = outcome.into();
            assert_eq!(ended, state);
            assert!(ended.is_final());
        }
    }

    #[test]
    fn the_timeout_is_one_millisecond_to_the_ceiling() {
        assert!(matches!(
            timeout_ms(Duration::ZERO),
            Err(CommandRunError::TimeoutZero)
        ));
        assert!(matches!(
            timeout_ms(Duration::from_micros(999)),
            Err(CommandRunError::TimeoutZero)
        ));
        assert_eq!(timeout_ms(Duration::from_millis(1)).ok(), Some(1));
        assert_eq!(
            timeout_ms(COMMAND_RUN_TIMEOUT_CEILING).ok(),
            Some(86_400_000)
        );
        assert!(matches!(
            timeout_ms(COMMAND_RUN_TIMEOUT_CEILING + Duration::from_millis(1)),
            Err(CommandRunError::TimeoutOverCeiling { .. })
        ));
    }

    #[test]
    fn a_time_before_the_epoch_is_refused() {
        let before = UNIX_EPOCH - Duration::from_secs(1);
        assert!(matches!(
            millis(before),
            Err(CommandRunError::TimeOutOfRange)
        ));
        assert_eq!(
            millis(UNIX_EPOCH + Duration::from_millis(1_500)).ok(),
            Some(1_500)
        );
    }
}
