//! What Hylla does when an agent has ended: its stored record is marked ended, then its
//! unfinished duties on the board are marked and each card holding one is told.
//!
//! It ends no process and starts nothing. The caller passes the record's end time and the read
//! of the board-name locks; the board step stamps its own marks.

use std::time::SystemTime;

use hylla_settings::{AgentRecord, AgentState, SettingsDb, SettingsError, ShortId};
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

/// What one call did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEnded {
    /// The agent's stored record, ended.
    pub record: AgentRecord,
    /// Whether this call ended the record or found it ended.
    pub record_end: RecordEnd,
    /// What the board step marked and told.
    pub marks: EndedMarks,
}

/// Why the call stopped.
#[derive(Debug, thiserror::Error)]
pub enum AgentEndError {
    /// The record refused the end, or `settings.db` could not be read.
    #[error(transparent)]
    Record(#[from] SettingsError),
    /// The board step failed.
    #[error(transparent)]
    Board(#[from] WorkError),
}

/// Records that the agent with `short_id` has ended, then marks its unfinished duties on the
/// board and tells each card that holds one.
///
/// It ends no process. Call it after the agent's process is gone: a process that still runs may
/// still hold its board name. Then the record is ended but nothing is marked, and
/// [`EndedMarks::held_again`] is set in `marks`: call again later.
///
/// A second call, after a stop at any point, finishes what is left and repeats nothing. The
/// record's end time is kept, a duty already marked for this agent is not marked again, and no
/// second notice is written. The short id is the board step's token for this one ending.
///
/// The record's end time is `at`. Each mark carries the board step's own time. `lock` is the
/// caller's read of the board-name locks, as for [`hylla_work::names_held`].
///
/// # Errors
/// [`AgentEndError::Record`] with [`SettingsError::AgentRecordNotFound`] for an unknown short id,
/// [`SettingsError::AgentStateRefused`] for a starting agent, which is removed and not ended,
/// or a lost one, which is left as it is, or [`SettingsError::UnknownAgentState`] for an
/// unknown stored state; nothing is written then.
/// [`AgentEndError::Record`] also when the queue or the columns cannot be read, and
/// [`AgentEndError::Board`] when the board step fails. Both come after the record was ended: a
/// later call goes on from there once the cause is gone. A refusal that does not pass, such as a
/// writer that would be told, comes again on each call until the caller changes the policy.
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
    let queue = settings.board_queue().await?;
    let columns = hylla_work::board_columns(settings).await?;
    let sight = Sight::of(Reader::Agent, &columns);
    let marks = work
        .mark_ended_holder(
            settings,
            lock,
            EndedHolder {
                name: &record.agent.name,
                ending: short_id.as_str(),
                writer: policy.writer,
                queue: queue.as_ref(),
                sight: &sight,
                also_developer: policy.also_developer,
            },
        )
        .await?;
    Ok(AgentEnded {
        record,
        record_end,
        marks,
    })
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
