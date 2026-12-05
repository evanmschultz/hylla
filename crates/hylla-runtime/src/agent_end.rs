//! What Hylla does when an agent has ended: its stored record is marked ended, then its
//! unfinished duties on the board are marked and each card holding one is told. The two steps
//! answer apart: a board step that fails leaves the record ended, and a later call finishes it.
//!
//! It ends no process and starts nothing. The caller passes the record's end time and the read
//! of the board-name locks; the board step stamps its own marks.
//!
//! The end of an agent's terminal ends its record alone, found by that terminal
//! ([`terminal_has_ended`](crate::agent_end::terminal_has_ended)).

use std::time::SystemTime;

use hylla_settings::{AgentExit, AgentRecord, AgentState, SettingsDb, SettingsError, ShortId};
use hylla_work::queue_holder::HolderObservation;
use hylla_work::{Author, EndedHolder, EndedMarks, Reader, Sight, WorkError, WorkGraph};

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
    /// The board queue's settings row could not be read.
    #[error("the board queue could not be read from settings")]
    Queue(#[source] SettingsError),
    /// The board's columns could not be read from settings.
    #[error("the board columns could not be read from settings")]
    Columns(#[source] SettingsError),
    /// The marks or the notices could not be written.
    #[error("the ended agent's duties could not be marked")]
    Marks(#[source] WorkError),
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

/// Records that the terminal `terminal` has ended as `exit`: the living or lost agent whose
/// record holds it is marked ended at `at` with that exit, and its name is free to be drawn
/// again. A starting agent's record is left to the launch that saved it. `Ok(None)` when no
/// such agent holds it, and nothing is written. It reads and writes nothing on the
/// board, as the end that `hylla launch` writes for its own child does not.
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
