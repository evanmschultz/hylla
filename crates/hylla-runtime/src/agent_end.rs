//! What Hylla does when an agent has ended: its stored record is marked ended, then its
//! unfinished duties on the board are marked and each card holding one is told. The two steps
//! answer apart: a board step that fails leaves the record ended, and a later call finishes it.
//!
//! It ends no process and starts nothing. The caller passes the record's end time and the read
//! of the board-name locks; the board step stamps its own marks.
//!
//! The end of an agent's terminal ends its record, found by that terminal
//! ([`terminal_has_ended`](crate::agent_end::terminal_has_ended)). `hylla launch` ends its own
//! record and asks the core to run the board step. The core opens the board for each step.

use std::time::SystemTime;

use hylla_config::{Cascade, DataDirs, ResolvedPath, push_shipped_defaults};
use hylla_settings::{AgentExit, AgentRecord, AgentState, SettingsDb, SettingsError, ShortId};
use hylla_work::queue_holder::{HolderObservation, HolderUnknown, observe_session_holder};
use hylla_work::{Author, EndedHolder, EndedMarks, Reader, Sight, WorkError, WorkGraph};

/// The board's reserved author signs the core's marks and notices.
pub use hylla_config::BOARD_SYSTEM as CORE_WRITER;

/// Who writes the marks and the notices, and who is told. Both are the caller's choice.
#[derive(Debug, Clone, Copy)]
pub struct EndPolicy<'a> {
    /// Who writes the marks and the notices.
    pub writer: &'a Author,
    /// Whether the developer is told too when the queue's holder is.
    pub also_developer: bool,
}

/// What the call found the agent's stored record in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordEnd {
    /// The agent was living, and this call marked it ended.
    EndedNow,
    /// The agent was already ended. Its stored end time is kept.
    WasEnded,
}

/// What one call did: the record is ended, whatever the board step answered.
#[derive(Debug)]
pub struct AgentEnded {
    /// The agent's stored record, ended.
    pub record: AgentRecord,
    /// Whether this call ended the record or found it ended.
    pub record_end: RecordEnd,
    /// What the board step marked and told, or why it stopped.
    ///
    /// `Ok` with [`EndedMarks::held_again`] set is no proof that any duty was marked: the name
    /// was held, so nothing was read or written, and a later call must mark the duties. Read
    /// [`EndedMarks::cards`] and [`EndedMarks::unreadable`] for what was done.
    pub marks: Result<EndedMarks, BoardStepError>,
}

/// Why the call stopped before it wrote anything. The record step refused the end, or
/// `settings.db` could not be read for it.
#[derive(Debug, thiserror::Error)]
pub enum AgentEndError {
    /// The record refused the end, or `settings.db` could not be read.
    #[error(transparent)]
    Record(#[from] SettingsError),
}

/// Which part of the board step failed, after the record was ended.
#[derive(Debug, thiserror::Error)]
pub enum BoardStepError {
    /// The board's `work.db` could not be opened, and nothing was marked.
    #[error("the board could not be opened")]
    Open(#[source] WorkError),
    /// The board queue's settings row could not be read.
    #[error("the board queue could not be read from settings")]
    Queue(#[source] SettingsError),
    /// The board's columns could not be read from settings.
    #[error("the board columns could not be read from settings")]
    Columns(#[source] SettingsError),
    /// The marks or the notices could not be written.
    #[error("the ended agent's duties could not be marked")]
    Marks(#[source] WorkError),
    /// The agent's board name counted as held, so nothing was read or written.
    #[error("its board name counted as held: {0}")]
    HeldAgain(NameHeld),
}

/// Why an ended agent's board name counted as held at its board step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameHeld {
    /// A live process holds its board-name lock, as the agent's own serve does while it exits.
    Lock,
    /// A starting, living or lost agent's record holds the name.
    Record,
    /// Its board-name lock could not be read, and an unread lock counts as held.
    Unread(HolderUnknown),
}

impl NameHeld {
    /// Whether a later step may find the name free: a live lock and a record let go, and a lock
    /// read that failed by chance may read again. A platform that reads no lock, a name that is
    /// no board name, and a lock file that is missing or not a regular file stay as they are.
    #[must_use]
    pub fn may_pass(self) -> bool {
        match self {
            Self::Lock
            | Self::Record
            | Self::Unread(HolderUnknown::Io { .. } | HolderUnknown::IdentityChanged) => true,
            Self::Unread(
                HolderUnknown::UnsupportedPlatform
                | HolderUnknown::InvalidName
                | HolderUnknown::Missing
                | HolderUnknown::NotRegular,
            ) => false,
        }
    }
}

impl std::fmt::Display for NameHeld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lock => f.write_str("a live process holds its board-name lock"),
            Self::Record => f.write_str("a starting, living or lost agent's record holds it"),
            Self::Unread(HolderUnknown::UnsupportedPlatform) => {
                f.write_str("this platform cannot read board-name locks")
            }
            Self::Unread(HolderUnknown::InvalidName) => {
                f.write_str("its board-name lock could not be read: the name is no board name")
            }
            Self::Unread(HolderUnknown::Missing) => f.write_str("it has no board-name lock file"),
            Self::Unread(HolderUnknown::NotRegular) => {
                f.write_str("its board-name lock is not a regular file")
            }
            Self::Unread(HolderUnknown::IdentityChanged) => {
                f.write_str("its board-name lock or the lock folder changed while it was read")
            }
            Self::Unread(HolderUnknown::Io { operation, code }) => {
                write!(
                    f,
                    "its board-name lock could not be read: {operation} failed"
                )?;
                match code {
                    Some(code) => write!(f, " (OS error {code})"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// Records that the agent with `short_id` has ended, then marks its unfinished duties on the
/// board and tells each card that holds one.
///
/// It ends no process. Call it after the agent's process is gone: a process that still runs may
/// still hold its board name. Then the record is ended but nothing is marked, and
/// [`EndedMarks::held_again`] is set in `marks`: call again later.
///
/// What the caller holds:
/// - `Err`: the record step refused, and nothing was written.
/// - `Ok` with `marks` `Ok`: the record is ended, and the board step ran to its end. Read the
///   marks for what it did; a name held again marked nothing.
/// - `Ok` with `marks` `Err`: the record is ended, and the board step stopped at the queue
///   read, the columns read or the marks write, as [`BoardStepError`] names. Some cards may be
///   marked. Call again once the cause is gone.
///
/// A second call, after a stop at any point, finishes the board step only and repeats nothing.
/// It finds the record ended and does not write it again, so the first end time is kept; it
/// marks with the same short id, so a duty already marked for this agent is not marked again and
/// no second notice is written. The short id is the board step's token for this one ending.
///
/// The record's end time is `at`. Each mark carries the board step's own time. `lock` is the
/// caller's read of the board-name locks, as for [`hylla_work::names_held`].
///
/// # Errors
/// [`AgentEndError::Record`] with [`SettingsError::AgentRecordNotFound`] for an unknown short id,
/// [`SettingsError::AgentStateRefused`] for a starting agent, which is removed and not ended,
/// or a lost one, which is left as it is, or [`SettingsError::UnknownAgentState`] for an
/// unknown stored state; nothing is written then. A board step that fails is in `marks`, never
/// here. A board refusal that does not pass, such as a writer that would be told, comes again on
/// each call until the caller changes the policy.
pub async fn agent_has_ended<L>(
    settings: &SettingsDb,
    work: &WorkGraph,
    short_id: &ShortId,
    lock: L,
    at: SystemTime,
    policy: EndPolicy<'_>,
) -> Result<AgentEnded, AgentEndError>
where
    L: Fn(&[String]) -> HolderObservation,
{
    let (record, record_end) = record_has_ended(settings, short_id, at).await?;
    let marks = ended_board_step(settings, work, &record.agent.name, short_id, lock, policy).await;
    Ok(AgentEnded {
        record,
        record_end,
        marks,
    })
}

/// The board step of [`agent_has_ended`] alone, for an agent whose record is already ended:
/// reads the queue and the columns, then marks the duties of `name` under the token `short_id`
/// and tells each card. It reads and writes no agent record.
///
/// A second run with the same `short_id` repeats nothing: a duty already marked for this ending
/// is not marked again, and no second notice is written.
///
/// # Errors
/// [`BoardStepError::Queue`] or [`BoardStepError::Columns`] when `settings.db` could not be
/// read for the queue or the columns, and nothing was marked; [`BoardStepError::Marks`] when the
/// marks or the notices could not be written, and some cards may be marked.
pub(crate) async fn ended_board_step<L>(
    settings: &SettingsDb,
    work: &WorkGraph,
    name: &str,
    short_id: &ShortId,
    lock: L,
    policy: EndPolicy<'_>,
) -> Result<EndedMarks, BoardStepError>
where
    L: Fn(&[String]) -> HolderObservation,
{
    let queue = settings
        .board_queue()
        .await
        .map_err(BoardStepError::Queue)?;
    let columns = hylla_work::board_columns(settings)
        .await
        .map_err(BoardStepError::Columns)?;
    let sight = Sight::of(Reader::Agent, &columns);
    work.mark_ended_holder(
        settings,
        lock,
        EndedHolder {
            name,
            ending: short_id.as_str(),
            writer: policy.writer,
            queue: queue.as_ref(),
            sight: &sight,
            also_developer: policy.also_developer,
        },
    )
    .await
    .map_err(BoardStepError::Marks)
}

/// The read of the board-name locks an [`EndedBoard`] goes by, as for
/// [`hylla_work::names_held`].
pub type LockRead = Box<dyn Fn(&[String]) -> HolderObservation + Send + Sync>;

/// The board of one data root, for the board step of an agent whose record its caller ended:
/// its `work.db`, its board-name locks, and who writes the marks. The developer is told only
/// when nobody holds the queue.
///
/// Each step opens `work.db` and closes it at its end. The core daemon outlives app installs
/// and their migrations, so it holds the file open only while a step runs.
///
/// The step finds duties by the agent's name, and a later agent may draw that name once the
/// record is ended. The record's short id is the token every mark of this ending carries, so a
/// step run again marks no duty twice; the core's tries of the step stop once a record of the
/// same name, under any spelling, started after this record started, so no late try marks a
/// newer holder's duties.
pub struct EndedBoard {
    work_db: ResolvedPath,
    lock: LockRead,
    writer: &'static str,
}

impl EndedBoard {
    /// The board of the data root `dirs`, its locks read in its board sessions folder, its marks
    /// written as `writer`.
    #[must_use]
    pub fn of(dirs: &DataDirs, writer: &'static str) -> Self {
        let sessions = dirs.board_sessions().path.into_std_path_buf();
        Self::with_lock(
            dirs,
            writer,
            Box::new(move |names: &[String]| observe_session_holder(&sessions, names)),
        )
    }

    /// [`of`](Self::of) with the lock read given.
    #[must_use]
    pub fn with_lock(dirs: &DataDirs, writer: &'static str, lock: LockRead) -> Self {
        Self {
            work_db: dirs.work_db(),
            lock,
            writer,
        }
    }

    /// Marks the unfinished duties of the agent `name`, whose record is ended, under the token
    /// `short_id`, and tells each card, as [`agent_has_ended`]'s board step does. It reads and
    /// writes no agent record. A data root with no `work.db` has no duty: nothing is marked and
    /// no file is made. A second step with the same `short_id` repeats nothing. Each mark and
    /// notice stores the id its writer's name means in `settings`.
    ///
    /// The record is ended, so a board-name lock file of `name` that is not there counts as
    /// free: nothing can hold it. A lock a live process holds, or one that cannot be read,
    /// still counts as held.
    ///
    /// # Errors
    /// [`BoardStepError::Open`] when `work.db` is there and cannot be opened;
    /// [`BoardStepError::Marks`] for a blank writer; [`BoardStepError::HeldAgain`] when the
    /// name counted as held, and nothing was read or written; else as the board step of
    /// [`agent_has_ended`].
    pub async fn step(
        &self,
        settings: &SettingsDb,
        name: &str,
        short_id: &ShortId,
    ) -> Result<EndedMarks, BoardStepError> {
        let Some(work) = self.open(settings).await? else {
            return Ok(EndedMarks::default());
        };
        let writer = Author::new(self.writer).map_err(BoardStepError::Marks)?;
        let policy = EndPolicy {
            writer: &writer,
            also_developer: false,
        };
        let seen = std::sync::Mutex::new(None);
        let lock = |names: &[String]| {
            let mut read = (self.lock)(names);
            if names.iter().any(|spelling| spelling == name) {
                if read == HolderObservation::Unknown(HolderUnknown::Missing) {
                    read = HolderObservation::Free;
                }
                *seen
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(read);
            }
            read
        };
        let marks = ended_board_step(settings, &work, name, short_id, lock, policy).await?;
        if !marks.held_again {
            return Ok(marks);
        }
        // The record read comes before the lock read, and only a name no record holds has its
        // lock read.
        let seen = seen
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Err(BoardStepError::HeldAgain(match seen {
            None | Some(HolderObservation::Free) => NameHeld::Record,
            Some(HolderObservation::Held) => NameHeld::Lock,
            Some(HolderObservation::Unknown(why)) => NameHeld::Unread(why),
        }))
    }

    /// The board, opened for one step and writing each writer's id from `settings`; `None`
    /// while `work.db` is missing.
    async fn open(&self, settings: &SettingsDb) -> Result<Option<WorkGraph>, BoardStepError> {
        if matches!(self.work_db.path.as_std_path().try_exists(), Ok(false)) {
            return Ok(None);
        }
        // The daemon reads no environment, so the shipped write policy opens the file.
        let mut cascade = Cascade::new();
        push_shipped_defaults(&mut cascade)
            .map_err(|e| BoardStepError::Open(WorkError::from(e)))?;
        let work = WorkGraph::open_at(&self.work_db.path, &cascade)
            .await
            .map_err(BoardStepError::Open)?;
        Ok(Some(work.with_author_ids(settings.clone())))
    }
}

/// What a board step did, in words for a log or an end line: `Ok` when it ran to its end and
/// left nothing; `Err` when it left something, as the words say. Only a step that failed or
/// found the name held can be finished by a later step; duties that could not be read stay
/// unread.
///
/// # Errors
/// The words of a step that failed, of a name held again, or of duties left unread.
pub fn board_step_words(marks: &Result<EndedMarks, BoardStepError>) -> Result<String, String> {
    match marks {
        Err(err) => {
            let mut words = err.to_string();
            let mut cause = std::error::Error::source(err);
            while let Some(next) = cause {
                words.push_str(": ");
                words.push_str(&next.to_string());
                cause = next.source();
            }
            Err(format!(
                "its unfinished board duties were not marked: {words}"
            ))
        }
        // The caller's lock read gave no reason, so none is named.
        Ok(marks) if marks.held_again => Err(
            "its unfinished board duties were not marked: its board name counted as held"
                .to_owned(),
        ),
        Ok(marks) if marks.unreadable > 0 => Err(format!(
            "its unfinished duties on {} cards were marked, and {} duties could not be read and \
             were left unmarked",
            marks.cards.len(),
            marks.unreadable
        )),
        Ok(marks) if marks.cards.is_empty() => {
            Ok("it had no unfinished duty to mark on the board".to_owned())
        }
        Ok(marks) => Ok(format!(
            "its unfinished duties on {} cards were marked and each card was told",
            marks.cards.len()
        )),
    }
}

/// Records that the terminal `terminal` has ended as `exit`: the living or lost agent whose
/// record holds it is marked ended at `at` with that exit, and its name is free to be drawn
/// again. An unclaimed start is removed without a board step. A claimed start is left to its
/// launcher. Both return `Ok(None)`, as does a terminal no agent holds. It reads and writes nothing on the board: the
/// caller runs the board step after it, through [`EndedBoard::step`].
///
/// It ends no process: the terminal's shell is gone, and a program it started may still run.
///
/// # Errors
/// As [`SettingsDb::agent_record_end_holding_terminal`]; nothing is written then.
pub async fn terminal_has_ended(
    settings: &SettingsDb,
    terminal: &str,
    at: SystemTime,
    exit: AgentExit,
) -> Result<Option<AgentRecord>, SettingsError> {
    settings
        .agent_record_end_holding_terminal(terminal, at.into(), exit)
        .await
}

/// Marks the stored record of the agent with `short_id` ended at `at` and frees its name, or
/// reads it back when it was already ended, keeping its stored end time. It reads and writes
/// nothing on the board.
///
/// # Errors
/// As the record step of [`agent_has_ended`]: [`SettingsError::AgentRecordNotFound`],
/// [`SettingsError::AgentStateRefused`] for a starting or a lost agent, or
/// [`SettingsError::UnknownAgentState`]; nothing is written then.
pub(crate) async fn record_has_ended(
    settings: &SettingsDb,
    short_id: &ShortId,
    at: SystemTime,
) -> Result<(AgentRecord, RecordEnd), SettingsError> {
    match settings.agent_record_mark_ended(short_id, at.into()).await {
        Ok(record) => Ok((record, RecordEnd::EndedNow)),
        Err(SettingsError::AgentStateRefused {
            found: AgentState::Ended,
            ..
        }) => {
            let record = settings.agent_record_get(short_id).await?.ok_or_else(|| {
                SettingsError::AgentRecordNotFound {
                    short_id: short_id.as_str().to_owned(),
                }
            })?;
            Ok((record, RecordEnd::WasEnded))
        }
        Err(other) => Err(other),
    }
}

/// A board with duties on it, for the tests of the steps that mark an ended agent's duties, here
/// and in the crates that call them.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_board {
    use std::collections::BTreeSet;

    use hylla_settings::{BoardNames, QueueStateMeans, shipped_board_queue, shipped_board_settled};
    /// What a lock read sees, named for a test of a crate that does not reach the board itself.
    pub use hylla_work::queue_holder::{HolderObservation, HolderUnknown};
    use hylla_work::{
        AssignmentSet, BoardColumns, DeclaredColumns, HolderEnded, NewCard, QueueRules,
        WorkEdgeKind, WorkLimits, WorkNodeKind,
    };
    /// The board and its nodes, named for a test of a crate that does not reach the board itself.
    pub use hylla_work::{WorkGraph, WorkNode};

    use super::*;

    /// The one column every card of these tests is in.
    const COLUMN: &str = "ready";

    /// A post-save admission read for a board with no connected sessions.
    pub fn admit_all() -> crate::AdmissionRead {
        Box::new(|_| {
            Box::pin(std::future::ready(
                hylla_work::queue_holder::Admission::Admitted,
            ))
        })
    }

    /// A lock read that finds every lock free.
    pub fn all_free() -> LockRead {
        Box::new(|_: &[String]| HolderObservation::Free)
    }

    /// The board of `dirs`, opened as [`EndedBoard`] opens it, which makes its `work.db`.
    pub async fn open(dirs: &DataDirs) -> (WorkGraph, WorkLimits) {
        let mut cascade = Cascade::new();
        push_shipped_defaults(&mut cascade).expect("the shipped definitions");
        let work = WorkGraph::open_at(&dirs.work_db().path, &cascade)
            .await
            .expect("open work");
        (work, WorkLimits::resolve(&cascade).expect("limits"))
    }

    /// A card `key` whose one duty `assignee` does, waiting.
    pub async fn duty_of(
        work: &WorkGraph,
        limits: &WorkLimits,
        key: &str,
        assignee: &str,
    ) -> WorkNode {
        let card = work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: Author::new("orch").expect("author"),
                    title: format!("Title of {key}"),
                    column: COLUMN.to_owned(),
                    body: format!("Body of {key}"),
                    to: Vec::new(),
                },
                &DeclaredColumns::new([COLUMN]).expect("columns"),
            )
            .await
            .expect("card");
        // A queue that declares no event, so the write lands the row alone.
        let mut queue = shipped_board_queue().expect("the shipped queue");
        queue.triggers.clear();
        let waiting = queue
            .states
            .iter()
            .find(|state| state.means == QueueStateMeans::Waiting)
            .expect("declared")
            .name
            .clone();
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let names = BoardNames::default();
        let columns = BoardColumns::new([COLUMN], &BTreeSet::new());
        let settled = shipped_board_settled().expect("the seed");
        work.assignment_set(
            AssignmentSet {
                card: card.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some(assignee.to_owned()),
                rank: Some(1),
                state: waiting,
                blocked_by: Vec::new(),
                scope: "the scope".to_owned(),
                author: Author::new("orch").expect("author"),
            },
            None,
            QueueRules {
                queue: &queue,
                sight: &sight,
                names: &names,
                columns: &columns,
                settled: &settled,
            },
            &[assignee.to_owned()],
            limits,
        )
        .await
        .expect("assigned");
        card
    }

    /// The mark an ended agent left on the card's one duty.
    pub async fn mark_on(work: &WorkGraph, card: &WorkNode) -> Option<HolderEnded> {
        work.assignment(&card.id, None)
            .await
            .expect("read")
            .expect("there")
            .record
            .holder_ended
    }

    /// Every comment on `card` that says `name` ended, oldest first.
    pub async fn notices(work: &WorkGraph, card: &WorkNode, name: &str) -> Vec<WorkNode> {
        let head = work.head().await.expect("head");
        head.sources_into(&card.id, WorkEdgeKind::On)
            .iter()
            .map(|id| head.node(id).expect("node"))
            .filter(|node| {
                node.kind == WorkNodeKind::Comment
                    && node.body.starts_with(&format!("{name} has ended"))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use hylla_config::{DATA_DIR_VAR, Layer, resolve_data_dirs};
    use hylla_work::EndedCard;

    use super::test_board::{all_free, duty_of, mark_on, notices, open};
    use super::*;

    /// The ended agent's board name.
    const GONE: &str = "b-gone";

    /// The data dirs of a root under `temp`.
    fn dirs_in(temp: &tempfile::TempDir) -> DataDirs {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            temp.path().to_str().expect("utf8").to_owned(),
        ))));
        resolve_data_dirs(&cascade, None).expect("data dirs")
    }

    fn short_id() -> ShortId {
        ShortId::parse("abcdef").expect("a short id")
    }

    /// The board step of an ended agent marks its held duty under its short id and tells the
    /// card, written as the board's writer with the id that name means; a second step marks
    /// nothing and tells no one again. Another name's duty is left.
    ///
    /// Red: in `EndedBoard::open`, return `work` in place of
    /// `work.with_author_ids(settings.clone())`, and the notice has no writer id.
    #[tokio::test]
    async fn the_board_step_marks_a_held_duty_once_and_tells_its_card() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = dirs_in(&temp);
        let (work, limits) = open(&dirs).await;
        let held = duty_of(&work, &limits, "held", GONE).await;
        let other = duty_of(&work, &limits, "other", "b-an1").await;
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let board = EndedBoard::with_lock(&dirs, CORE_WRITER, all_free());

        let once = board
            .step(&settings, GONE, &short_id())
            .await
            .expect("the step ran");
        assert!(!once.held_again, "{once:?}");
        let cards: Vec<_> = once.cards.iter().map(|card| card.card.clone()).collect();
        assert_eq!(cards, std::slice::from_ref(&held.id), "{once:?}");
        let mark = mark_on(&work, &held).await.expect("marked");
        assert_eq!((mark.name.as_str(), mark.ending.as_str()), (GONE, "abcdef"));
        let told = notices(&work, &held, GONE).await;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0].author.as_str(), CORE_WRITER);
        assert!(
            told[0].author.id().is_some(),
            "the notice stores no writer id: {:?}",
            told[0].author
        );
        assert_eq!(
            mark_on(&work, &other).await,
            None,
            "control: another name's"
        );

        let again = board
            .step(&settings, GONE, &short_id())
            .await
            .expect("the second step ran");
        assert!(again.cards.is_empty(), "{again:?}");
        assert_eq!(
            notices(&work, &held, GONE).await.len(),
            1,
            "no second notice"
        );
    }

    /// A data root with no `work.db` has no duty: the step marks nothing and makes no file. A
    /// `work.db` that is there and cannot be opened fails the step as an open.
    ///
    /// Red: in `EndedBoard::open`, change `Ok(false)` to `Ok(true)`.
    #[tokio::test]
    async fn the_board_step_makes_no_board_and_fails_on_one_it_cannot_open() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = dirs_in(&temp);
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let board = EndedBoard::with_lock(&dirs, CORE_WRITER, all_free());
        let none = board
            .step(&settings, GONE, &short_id())
            .await
            .expect("no board");
        assert_eq!(none, EndedMarks::default());
        assert!(!dirs.work_db().path.exists(), "the step made work.db");

        std::fs::create_dir_all(&dirs.work_db().path).expect("a folder in work.db's place");
        let err = board
            .step(&settings, GONE, &short_id())
            .await
            .expect_err("a folder is no board");
        assert!(matches!(err, BoardStepError::Open(_)), "{err:?}");
    }

    /// Each step opens `work.db` anew and lets it go: a board put in its place between two
    /// steps, as an install's migration may do, is the one the second step marks.
    ///
    /// Red: keep the first step's open board in the `EndedBoard` and use it for every step.
    #[tokio::test]
    async fn each_board_step_opens_the_board_anew() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = dirs_in(&temp);
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let board = EndedBoard::with_lock(&dirs, CORE_WRITER, all_free());
        let (first, _) = open(&dirs).await;
        drop(first);
        let none = board
            .step(&settings, GONE, &short_id())
            .await
            .expect("the first step ran");
        assert_eq!(none, EndedMarks::default());

        let path = dirs.work_db().path.into_std_path_buf();
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.clone().into_os_string();
            file.push(suffix);
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => panic!("remove {file:?}: {e}"),
            }
        }
        let (work, limits) = open(&dirs).await;
        let held = duty_of(&work, &limits, "held", GONE).await;
        let marked = board
            .step(&settings, GONE, &short_id())
            .await
            .expect("the second step ran");
        assert_eq!(marked.cards.len(), 1, "{marked:?}");
        assert!(mark_on(&work, &held).await.is_some(), "the new board");
    }

    /// A step reads the ended name's lock: a lock file that is not there counts as free, since
    /// the record is ended, and its duty is marked; a lock a live process holds, one that cannot
    /// be read and a record that holds the name again each leave it unmarked and say which.
    /// Other names' reads are left as they are.
    ///
    /// Red: in `EndedBoard::step`, remove the `if read == ...Missing { read = Free }` lines.
    #[tokio::test]
    async fn a_missing_lock_counts_as_free_and_a_held_name_says_why() {
        let io = HolderUnknown::Io {
            operation: "open lock",
            code: Some(13),
        };
        let cases = [
            ("free", HolderObservation::Free, false, None),
            (
                "no lock file",
                HolderObservation::Unknown(HolderUnknown::Missing),
                false,
                None,
            ),
            (
                "a live lock",
                HolderObservation::Held,
                false,
                Some(NameHeld::Lock),
            ),
            (
                "an unread lock",
                HolderObservation::Unknown(io),
                false,
                Some(NameHeld::Unread(io)),
            ),
            (
                "no lock read here",
                HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform),
                false,
                Some(NameHeld::Unread(HolderUnknown::UnsupportedPlatform)),
            ),
            (
                "a record holds it",
                HolderObservation::Free,
                true,
                Some(NameHeld::Record),
            ),
        ];
        for (case, seen, recorded, held_by) in cases {
            let temp = tempfile::tempdir().expect("tempdir");
            let dirs = dirs_in(&temp);
            let (work, limits) = open(&dirs).await;
            let held = duty_of(&work, &limits, "held", GONE).await;
            let settings = SettingsDb::open_in_memory().await.expect("settings");
            if recorded {
                hold_name(&settings, GONE).await;
            }
            let lock: LockRead = Box::new(move |names: &[String]| {
                if names.iter().any(|name| name == GONE) {
                    seen
                } else {
                    HolderObservation::Free
                }
            });
            let board = EndedBoard::with_lock(&dirs, CORE_WRITER, lock);
            let step = board.step(&settings, GONE, &short_id()).await;
            match held_by {
                None => {
                    let marks = step.unwrap_or_else(|e| panic!("{case}: {e}"));
                    assert_eq!(marks.cards.len(), 1, "{case}: {marks:?}");
                    assert!(mark_on(&work, &held).await.is_some(), "{case}");
                }
                Some(why) => {
                    assert!(
                        matches!(&step, Err(BoardStepError::HeldAgain(got)) if *got == why),
                        "{case}: {step:?}"
                    );
                    assert_eq!(mark_on(&work, &held).await, None, "{case}");
                }
            }
        }
    }

    /// With the real lock read and a board sessions folder that holds no lock file of the
    /// ended name, the step marks its duty where the platform reads locks, and says it cannot
    /// read them where it does not.
    ///
    /// Red: in `EndedBoard::step`, remove the `if read == ...Missing { read = Free }` lines.
    #[tokio::test]
    async fn an_empty_board_sessions_folder_frees_the_ended_name() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = dirs_in(&temp);
        std::fs::create_dir_all(dirs.board_sessions().path).expect("the sessions folder");
        let (work, limits) = open(&dirs).await;
        let held = duty_of(&work, &limits, "held", GONE).await;
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let board = EndedBoard::of(&dirs, CORE_WRITER);
        let step = board.step(&settings, GONE, &short_id()).await;
        if cfg!(target_os = "macos") {
            let marks = step.expect("the step ran");
            assert_eq!(marks.cards.len(), 1, "{marks:?}");
            assert!(mark_on(&work, &held).await.is_some());
        } else {
            assert!(
                matches!(
                    step,
                    Err(BoardStepError::HeldAgain(NameHeld::Unread(
                        HolderUnknown::UnsupportedPlatform
                    )))
                ),
                "{step:?}"
            );
        }
    }

    /// Saves a starting record that holds `name`.
    async fn hold_name(settings: &SettingsDb, name: &str) {
        settings
            .seed_default_start_rows()
            .await
            .expect("the shipped start rows");
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped agent types");
        let type_id = settings
            .agent_type_list(None)
            .await
            .expect("the types")
            .items
            .into_iter()
            .find(|row| row.declaration.name == "builder")
            .expect("the builder is stored")
            .id;
        settings
            .agent_record_save(&hylla_settings::NewAgentRecord {
                short_id: ShortId::parse("bcdefg").expect("a short id"),
                name: name.to_owned(),
                type_id,
                terminal: None,
                start_folder: "/agents/bcdefg".into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: SystemTime::now().into(),
                host: None,
            })
            .await
            .expect("the record is saved");
    }

    /// Only a held name that a later step may find free is worth a try again: a live lock, a
    /// record, and a lock read that failed by chance. A cause that stays (no lock read on this
    /// platform, a name that is no board name, a lock file missing or not regular) is not.
    ///
    /// Red: in `NameHeld::may_pass`, return `true` for every cause.
    #[test]
    fn only_a_held_name_that_may_pass_is_worth_a_try_again() {
        for (case, why, again) in [
            ("a live lock", NameHeld::Lock, true),
            ("a record", NameHeld::Record, true),
            (
                "a failed read",
                NameHeld::Unread(HolderUnknown::Io {
                    operation: "open lock",
                    code: Some(13),
                }),
                true,
            ),
            (
                "a lock changed while read",
                NameHeld::Unread(HolderUnknown::IdentityChanged),
                true,
            ),
            (
                "no lock read here",
                NameHeld::Unread(HolderUnknown::UnsupportedPlatform),
                false,
            ),
            (
                "no board name",
                NameHeld::Unread(HolderUnknown::InvalidName),
                false,
            ),
            (
                "no lock file",
                NameHeld::Unread(HolderUnknown::Missing),
                false,
            ),
            (
                "not a regular file",
                NameHeld::Unread(HolderUnknown::NotRegular),
                false,
            ),
        ] {
            assert_eq!(why.may_pass(), again, "{case}");
        }
    }

    /// The words of each outcome: a step that left nothing is `Ok`; one that failed, found the
    /// name held or left unread duties is `Err`, naming why. A held name says what held it: a
    /// live lock, a record, or a lock that could not be read, and why.
    ///
    /// Red: in `NameHeld`'s `Display`, write "its board name is held again" for every case.
    #[test]
    fn the_board_steps_words_say_what_is_left() {
        let marked = EndedMarks {
            cards: vec![EndedCard {
                card: serde_json::from_str("\"c1\"").expect("a node id"),
                duties: Vec::new(),
                told: Vec::new(),
                orphaned: true,
                no_notice: None,
            }],
            ..EndedMarks::default()
        };
        let held = |why| Err(BoardStepError::HeldAgain(why));
        let cases: [(&str, Result<EndedMarks, BoardStepError>, bool, &str); 9] = [
            (
                "nothing held",
                Ok(EndedMarks::default()),
                true,
                "no unfinished duty",
            ),
            ("marked", Ok(marked.clone()), true, "on 1 cards were marked"),
            (
                "held again",
                Ok(EndedMarks {
                    held_again: true,
                    ..EndedMarks::default()
                }),
                false,
                "its board name counted as held",
            ),
            (
                "a live lock",
                held(NameHeld::Lock),
                false,
                "counted as held: a live process holds its board-name lock",
            ),
            (
                "a record",
                held(NameHeld::Record),
                false,
                "agent's record holds it",
            ),
            (
                "an unread lock",
                held(NameHeld::Unread(HolderUnknown::Io {
                    operation: "open lock",
                    code: Some(13),
                })),
                false,
                "could not be read: open lock failed (OS error 13)",
            ),
            (
                "no lock read here",
                held(NameHeld::Unread(HolderUnknown::UnsupportedPlatform)),
                false,
                "this platform cannot read board-name locks",
            ),
            (
                "unreadable",
                Ok(EndedMarks {
                    unreadable: 2,
                    ..marked
                }),
                false,
                "2 duties could not be read",
            ),
            (
                "failed",
                Err(BoardStepError::Columns(SettingsError::CorruptRow(
                    "the columns row".to_owned(),
                ))),
                false,
                "the columns row",
            ),
        ];
        for (case, marks, clean, part) in cases {
            let words = board_step_words(&marks);
            assert_eq!(words.is_ok(), clean, "{case}: {words:?}");
            let text = words.unwrap_or_else(|left| left);
            assert!(text.contains(part), "{case}: {text}");
        }
    }
}
