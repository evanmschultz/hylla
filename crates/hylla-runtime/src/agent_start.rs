//! Agent start: one agent program started headless for one prompt, recorded while it lives, and
//! recorded as ended once its process is gone.
//!
//! This is no provenance check. `start_agent` takes a route and a request that an existing
//! workflow path built. It mints no authority, and it never falls back to driving the engine
//! directly.
//!
//! The record keeps the caller contract of the settings repo for agent records: the short id is
//! used outside the database only after its save has committed. One owner task per start owns
//! every save, the admission and the hand-over of the handle, so a caller that goes away
//! mid-start leaves no save unsettled; that task then supervises the run and drives it to its
//! fate. Each start runs its agent under a cancel token of its own. A
//! stop through the handle, a dropped handle, a dropped pending wait for the report, or the
//! caller's cancel fires that token. That is a request to stop: the engine then tries to end the
//! agent's process group, a program can still spawn when the request comes just after the gate,
//! and a fate the engine could not confirm leaves the record held. Nothing fires the caller's
//! token, so other work under it goes on. Nothing ends the supervisor task: not a stop, not a
//! dropped handle, not a lost receiver, not a failed record write.
//!
//! [`draw_agent`] is the part a caller outside this crate reaches: it draws an agent's name and
//! short id and saves them together in one record, under the same contract and one owner task,
//! and starts nothing.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the headless start (start_agent and its run) has no production caller yet; \
                  card lt-b15a-one-headless-agent-for-one-task-recorded-and-ended-2026-11-21"
    )
)]

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use futures::future::Either;
use hylla_config::DataDirs;
use hylla_harness::{AgentRoute, AgentRunEnd, ChildFate, PreparedAgentRun, WorkflowAgentSpawner};
use hylla_settings::{
    AgentHost, NameSave, NewAgentRecord, SettingsDb, SettingsError, ShortId, ShortIdError,
    StoredNameError, readable_name_from_stored, short_id as draw_short_id,
};
use hylla_work::queue_holder::{Admission, HolderObservation, HolderUnknown, admission_read};
use hylla_work::{Author, EndedMarks, WorkGraph};
use hylla_workflow::{AgentOutcome, AgentSpawnError, AgentSpawnRequest, CancelToken};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::agent_end::{
    AgentEndError, AgentEnded, BoardStepError, CORE_WRITER, EndPolicy, agent_has_ended,
    ended_board_step, record_has_ended,
};

/// How the agent's end is recorded once its process is gone. Each part is the caller's choice.
pub(crate) struct EndTerms<L, C> {
    /// The clock the record's end time is read from, once, after the process is gone.
    pub(crate) clock: C,
    /// What the end writes beside the record's end. It has no default: each caller chooses.
    pub(crate) mode: EndMode<L>,
}

/// What the end of a started agent writes once its process is gone.
///
/// A record's name is its board name, and names are reused. A duty assigned to that name may
/// belong to a session that held the name before this agent, or between its runs, and the
/// board's ended-holder step finds duties by name alone. A caller that cannot show the name's
/// duties are this agent's chooses [`EndMode::RecordOnly`].
///
/// A later agent may draw the name as soon as this record is ended. The marks of
/// [`EndMode::MarkBoard`] carry the record's short id as their token, so a step run again marks
/// no duty twice; the core's own tries of the step stop once a record of the same name, under
/// any spelling, started after this one started, so a late try never marks a newer holder's
/// duties.
pub(crate) enum EndMode<L> {
    /// End the record, then mark the unfinished duties assigned to its name and tell each card
    /// holding one, through [`agent_has_ended`].
    MarkBoard {
        /// The caller's read of the board-name locks, as for [`agent_has_ended`].
        lock: L,
        /// Who writes the marks and the notices.
        writer: Author,
        /// Whether the developer is told too when the queue's holder is.
        also_developer: bool,
    },
    /// End the record alone, keyed by its short id, and free its name. No board duty is read or
    /// marked, no notice is written and no lock is read.
    RecordOnly,
}

/// One admission read's answer, given once its file system reads are done.
pub type AdmissionAnswer = Pin<Box<dyn Future<Output = Admission> + Send>>;

/// The start's read of the serves' locks for every spelling of a drawn name, kept apart from the
/// end's lock read: [`board_admission`] makes the real one.
pub type AdmissionRead = Box<dyn Fn(Vec<String>) -> AdmissionAnswer + Send + Sync>;

/// The admission read over the board sessions folder of `dirs`, the data dirs whose root holds
/// the settings the start saves in. It takes the folder from the same `board_sessions` a serve
/// claims in, so no caller names a folder of its own. The folder is made here, as a serve's
/// claim makes it, so a fresh root admits a name no serve ever claimed; the read itself makes
/// nothing.
///
/// # Errors
/// The folder could not be made.
pub fn board_admission(dirs: &DataDirs) -> std::io::Result<AdmissionRead> {
    let sessions = Arc::new(dirs.board_sessions().path.into_std_path_buf());
    std::fs::create_dir_all(sessions.as_path())?;
    Ok(Box::new(move |names: Vec<String>| -> AdmissionAnswer {
        let sessions = Arc::clone(&sessions);
        Box::pin(async move {
            // The read makes blocking file system calls, so it runs off the async workers.
            match tokio::task::spawn_blocking(move || admission_read(&sessions, &names)).await {
                Ok(admission) => admission,
                Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
                // A read the runtime dropped proved nothing free.
                Err(_) => Admission::NotAdmitted {
                    name: None,
                    why: HolderUnknown::Io {
                        operation: "join lock read",
                        code: None,
                    },
                },
            }
        })
    }))
}

/// One start: the stores, the route and the request an existing workflow path built, and the
/// facts of the record that the caller gives.
pub(crate) struct AgentStart<L, C> {
    /// Where the agent's record is kept.
    pub(crate) settings: SettingsDb,
    /// The board whose duties the agent's end marks.
    pub(crate) work: Arc<WorkGraph>,
    /// The route the run is prepared under, as a workflow path built it.
    pub(crate) route: AgentRoute,
    /// The request the run is prepared for, with the authority a workflow path gave it.
    pub(crate) request: AgentSpawnRequest,
    /// The id of a stored agent type. Its naming rule gives the agent's name.
    pub(crate) type_id: String,
    /// When the agent was started, as its record stores it.
    pub(crate) started_at: SystemTime,
    /// How the agent's end is recorded.
    pub(crate) end: EndTerms<L, C>,
    /// The caller's cancel token. Cancelled before the owner's last check before the hand-over,
    /// it refuses the start with [`AgentStartError::Cancelled`]; cancelled just after that
    /// check, the handle comes back but its run is never called, and its report says the program
    /// never spawned. Cancelled once the run is called, it fires the agent's own token: a
    /// request to stop, as a stop through the handle is. The start never fires it, so a
    /// stop or a dropped handle leaves other work under it running.
    pub(crate) cancel: CancelToken,
    /// The read of the serves' locks that admits a saved name, as [`board_admission`] makes it.
    pub(crate) admission: AdmissionRead,
    /// The calling process's claim as a host of agents, as its slot keeps it. The record
    /// stores it, and the supervisor holds a clone until its task ends, so the claim lives at
    /// least as long as every agent that names it.
    pub(crate) host: Arc<AgentHost>,
}

/// Why no agent was started. Each refusal comes before any process starts.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentStartError {
    /// The caller's token fired before the owner's last check before the hand-over. No save was
    /// begun once the cancel was seen, and nothing was spawned. A record that a save already in
    /// flight committed was removed before this was sent; when its removal failed, the caller
    /// gets [`AgentStartError::RemoveRefusedStart`] in place of this. The start also stops this
    /// way before its next read or save when its caller has gone away; nobody receives the
    /// refusal then.
    #[error("the start was cancelled before its agent was handed over")]
    Cancelled,
    /// The task that owned the start ended before it answered, as a runtime shutting down ends
    /// it. A record it had saved is left as it stood. When a draw's save had taken a name over
    /// before that end, the caller gets [`AgentStartError::StoppedAfterTakeOver`] with this
    /// inside.
    #[error("the start's owner task ended before it answered")]
    OwnerLost,
    /// The spawner could not make the run ready. No record exists and no short id was drawn.
    #[error("the run could not be made ready")]
    Prepare(#[source] AgentSpawnError),
    /// No stored agent type has the id. When a run was prepared, it was dropped, and its tree
    /// with it.
    #[error("no stored agent type has the id {type_id:?}")]
    UnknownAgentType {
        /// The id the caller gave.
        type_id: String,
    },
    /// The stored type, the given short ids or the held names could not be read. No record of
    /// this start is left saved.
    #[error("the stored agent facts could not be read")]
    Read(#[source] SettingsError),
    /// The board's names could not be read after the record was saved, so the name was not
    /// proven free. The record was removed; when its removal failed, the caller gets
    /// [`AgentStartError::RemoveRefusedStart`] with this inside.
    #[error(
        "the board's names could not be read after the record was saved, so the name was not \
         proven free"
    )]
    NamesUnreadAfterSave(#[source] SettingsError),
    /// No free short id could be drawn.
    #[error(transparent)]
    ShortId(#[from] ShortIdError),
    /// The stored naming rule gave no name.
    #[error(transparent)]
    Name(#[from] StoredNameError),
    /// The record could not be saved. When a run was prepared, it was dropped, and its tree with
    /// it.
    #[error("the agent's record could not be saved")]
    Save(#[source] SettingsError),
    /// Each save found the drawn name or short id taken by a start that saved first, or the name
    /// held by a serve, as many times as a start may save. When a run was prepared, it was
    /// dropped, and its tree with it.
    #[error("no free name or short id for agent type {type_id:?} after {tries} saves")]
    SavesUsedUp {
        /// The id of the agent type.
        type_id: String,
        /// How many saves were refused.
        tries: u32,
    },
    /// Board ownership was unreadable before a take-over. No record changed.
    #[error("who holds the name {name:?} on the board could not be read: {why}. Nothing was saved")]
    BoardUnreadable {
        /// The requested name.
        name: String,
        /// Which board lock check failed and why.
        why: String,
    },
    /// Who holds a spelling of the saved name could not be read, so the name is not proven
    /// free. The record was removed. When a run was prepared, it was dropped, and its tree with
    /// it.
    #[error("who holds the name {name:?} could not be read ({why:?}), so no agent took it")]
    NotAdmitted {
        /// The drawn name.
        name: String,
        /// The spelling whose lock could not be read; `None` when the folder could not be.
        spelling: Option<String>,
        /// Why.
        why: HolderUnknown,
    },
    /// The saved record of a refused start could not be removed: its name was not admitted, or
    /// its caller cancelled. Nothing was spawned and nothing drawn again; the record may still
    /// read as starting. When a run was prepared, it was dropped, and its tree with it. The
    /// failed removal is logged where it failed, whether or not anyone receives this. It
    /// carries the drawn name and has no short id field; the record's short id is in that log
    /// line.
    #[error("the record of a start not admitted to the name {name:?} could not be removed")]
    RemoveRefusedStart {
        /// The drawn name.
        name: String,
        /// Why the start was refused: `None` when a serve held a spelling of the name.
        refusal: Option<Box<AgentStartError>>,
        /// Why the removal failed.
        #[source]
        source: Box<SettingsError>,
    },
    /// The given name is not a board name, or is the name Hylla's own notes are signed with. It
    /// was checked before any read of what is taken, so nothing was saved.
    #[error(
        "{name:?} is not a name an agent may be given: a board name of only a-z, 0-9, '-', '_' \
         and '.', and not {:?}, which Hylla's own notes are signed with. Nothing was saved",
        CORE_WRITER
    )]
    GivenNameInvalid {
        /// The name the caller gave.
        name: String,
    },
    /// The given name starts with a hyphen. A program reads such a word of its start line as an
    /// option, so no given name may. It was checked before any read, so nothing was saved.
    #[error(
        "{name:?} starts with '-'. A given name may not: a program would read it as an option. \
         Nothing was saved"
    )]
    GivenNameHyphen {
        /// The name the caller gave.
        name: String,
    },
    /// The given name is held, so no record of this start holds it now. No other name was drawn
    /// in its place.
    #[error("{}", taken_words(.name, .by))]
    NameTaken {
        /// The name the caller gave.
        name: String,
        /// Who holds it.
        by: TakenBy,
    },
    /// The given name is held by a record of another agent
    /// type. A name is taken over only for the type its record had, so nothing was saved.
    #[error(
        "the name {name} is held by agent record {holder}, which \
         is of {}, not {type_name}. A launch takes over a name only for the type its record \
         had. Nothing was saved. Give another name{}. {details}",
        holder_kind(.holder_type.as_deref()),
        launch_hint(.holder_type.as_deref())
    )]
    NameHeldByAnotherType {
        /// State and terminal evidence.
        details: String,
        /// The name the caller gave.
        name: String,
        /// The short id of the record that holds it.
        holder: ShortId,
        /// The name of the agent type this start asked for.
        type_name: String,
        /// The name of the agent type the record that holds it has; `None` when no stored type
        /// has its id now, or the type could not be read, so the words name no type to launch.
        holder_type: Option<String>,
    },
    /// The start took its given name over from a record,
    /// then stopped for `source`. That record stays ended: an end is final.
    #[error(
        "{source} Before it stopped, this start took the name {name} over from agent record \
         {took_over_from}, which stays ended."
    )]
    StoppedAfterTakeOver {
        /// The name taken over.
        name: String,
        /// The short id of the ended record.
        took_over_from: ShortId,
        /// Why the start stopped.
        source: Box<AgentStartError>,
    },
}

/// The type a refusal of [`AgentStartError::NameHeldByAnotherType`] names for the holder:
/// `holder_type` when it is known.
fn holder_kind(holder_type: Option<&str>) -> String {
    holder_type.map_or_else(
        || "another agent type".to_owned(),
        |name| format!("agent type {name}"),
    )
}

/// The other way out such a refusal offers: a launch of the holder's type, only when that type
/// can be named.
fn launch_hint(holder_type: Option<&str>) -> String {
    holder_type.map_or_else(String::new, |name| format!(", or launch type {name}"))
}

/// Who holds a given name that a draw refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakenBy {
    /// Another agent Hylla started holds it: this start's save was refused.
    Agent,
    /// A connected session blocked a take-over before the old record was ended.
    BoardBeforeSave(String),
    /// The holder and the proof that failed.
    Holder(String),
    /// A connected board session holds it, or the board knows it as an older name of another
    /// session. The saved record was removed.
    Board,
}

/// The words of [`AgentStartError::NameTaken`].
fn taken_words(name: &str, by: &TakenBy) -> String {
    match by {
        TakenBy::Agent => format!(
            "the name {name} is held by another agent Hylla started. Nothing was saved, and no \
             other name was drawn. Give another name, or give none to draw one by the type's \
             rule."
        ),
        TakenBy::Holder(why) => format!(
            "the name {name} is held by another agent Hylla started. {why}. Nothing was saved."
        ),
        TakenBy::BoardBeforeSave(details) => format!(
            "{name} is already connected on the board, or is an older name of another session. \
             Nothing was saved. The old record still holds the name. {details}."
        ),
        TakenBy::Board => format!(
            "{name} is already connected on the board, or is an older name of another session. \
             Its saved record was removed, and no other name was drawn. Give another name, or \
             give none to draw one by the type's rule."
        ),
    }
}

/// Checks that `name` is a name that may be given to a new agent: a board name, not the name
/// Hylla's own notes are signed with ([`CORE_WRITER`]), that does not start with a hyphen. This
/// is the one check of a given name, so the draw, the launch and the launch's preview judge it
/// alike.
///
/// # Errors
/// [`AgentStartError::GivenNameInvalid`] when `name` is not a board name or is
/// [`CORE_WRITER`]; [`AgentStartError::GivenNameHyphen`] when it starts with a hyphen.
pub fn given_name_valid(name: &str) -> Result<(), AgentStartError> {
    if !hylla_config::is_board_name(name) || name == CORE_WRITER {
        return Err(AgentStartError::GivenNameInvalid {
            name: name.to_owned(),
        });
    }
    // WHY: the name stands as a word of the program's start line, where '-' starts an option.
    if name.starts_with('-') {
        return Err(AgentStartError::GivenNameHyphen {
            name: name.to_owned(),
        });
    }
    Ok(())
}

/// A record write that failed after the start. The supervisor keeps it and still drives the run
/// to its fate.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RecordFault {
    /// The record could not be marked living. It stays as it was, and its end is not recorded.
    #[error("the agent's record could not be marked living")]
    MarkLiving(#[source] SettingsError),
    /// The record of a start whose program never spawned could not be removed.
    #[error("the record of a start that never spawned could not be removed")]
    RemoveFailedStart(#[source] SettingsError),
}

/// How one started agent ended. It always carries the fate and the run's own result, and also
/// the record fault and the end step's answer when there were any.
#[derive(Debug)]
pub(crate) struct AgentRunReport {
    /// What the engine says became of the agent's process.
    pub(crate) fate: ChildFate,
    /// The run's own result, as the spawner gave it.
    pub(crate) result: Result<AgentOutcome, AgentSpawnError>,
    /// The record write that failed, if one did.
    pub(crate) fault: Option<RecordFault>,
    /// What the end step returned, when it ran. Under [`EndMode::MarkBoard`] it is what
    /// [`agent_has_ended`] returned first, with the marks of its last board try: a board step
    /// that failed was tried again, up to [`BOARD_TRIES`] in all, and a failure left in the
    /// marks is the last one. The record is ended then all the same, and the run's own result
    /// stands. When the marks say the name is held again, nothing was marked, so call it again
    /// later. Under [`EndMode::RecordOnly`] its marks are empty, since the board was not read.
    pub(crate) ended: Option<Result<AgentEnded, AgentEndError>>,
}

/// The supervisor stopped before it sent its report: a panic inside the run, the lock read or
/// the clock, or a runtime shutting down. The record is left as it stood then, and the caller
/// cannot tell which write ran.
#[derive(Debug, thiserror::Error)]
#[error("the agent's supervisor stopped before it sent its report")]
pub(crate) struct SupervisorLost;

/// A started agent: its short id and name, the guard over the agent's own token, and the
/// receiver of its report. Dropping the handle fires that token, which asks the agent to stop;
/// the run still goes on to its fate, and the supervisor records it.
pub(crate) struct AgentHandle {
    short_id: ShortId,
    name: String,
    report: oneshot::Receiver<AgentRunReport>,
    stop: StopOnDrop,
}

/// The guard a handle holds over its agent's own token. Dropping it fires the token, unless a
/// received report disarmed it first.
struct StopOnDrop(Option<CancelToken>);

impl StopOnDrop {
    /// Fires the agent's token, unless the guard is disarmed.
    fn stop(&self) {
        if let Some(agent) = &self.0 {
            agent.cancel();
        }
    }

    /// Lets the token go unfired: the report came, so the run has reached its fate.
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.stop();
    }
}

impl std::fmt::Debug for AgentHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentHandle")
            .field("short_id", &self.short_id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl AgentHandle {
    /// The agent's short id, which its record is kept under.
    pub(crate) fn short_id(&self) -> &ShortId {
        &self.short_id
    }

    /// The agent's readable name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Asks the run to stop through the agent's own token. It is a request: the engine then
    /// tries to end the agent's process group, and the run still reaches its fate and its
    /// report, which says whether the end was confirmed. The caller's token, and every other
    /// agent, is left as it is.
    pub(crate) fn stop(&self) {
        self.stop.stop();
    }

    /// Waits for the run's report. Dropping this wait before the report comes asks the agent to
    /// stop, as dropping the handle does.
    ///
    /// # Errors
    /// [`SupervisorLost`] when the supervisor stopped before it sent the report. The agent's
    /// token is fired then too.
    pub(crate) async fn finished(self) -> Result<AgentRunReport, SupervisorLost> {
        let mut stop = self.stop;
        let report = self.report.await.map_err(|_closed| SupervisorLost)?;
        stop.disarm();
        Ok(report)
    }
}

/// Starts the agent program of `start.route` headless for its one prompt, records the agent, and
/// returns with a handle once the record is saved and its name admitted.
///
/// The run is prepared and the stored type read in the caller's future; a failure in the
/// prepare leaves no record and draws no short id. One owner task, spawned here, then owns the
/// start, as [`own_start`] says: it draws a name and a short id, saves the record as starting
/// and admits it against the serves' locks, as [`draw_and_save`] says, and hands the handle
/// over. A save it began runs to its end inside that task, so a caller that goes away or
/// cancels mid-start never leaves a saved record unsettled. The record's start folder is the
/// prepared run's own workspace, which Hylla made for this run. The run's end removes or keeps
/// that tree, so the stored path may name a folder that is gone.
///
/// The same task then supervises the run, under a cancel token of the agent's own that the
/// handle's guard fires on a stop or a drop. It marks the record living once the program
/// spawned, and once the process is gone it records the agent's end as `start.end.mode` says. A
/// start whose program never spawned has its record removed instead.
///
/// # Errors
/// [`AgentStartError`]: each refusal comes before any process starts, and one after the prepare
/// drops the prepared run, which removes its tree. [`AgentStartError::Cancelled`] when the
/// caller's token fired before the owner's last check before the hand-over; a cancel just after
/// that check gives a handle whose run is never called. [`AgentStartError::OwnerLost`] when the
/// owner task ended before it answered.
///
/// # Panics
/// When the owner task panicked before it answered: its panic is passed on.
pub(crate) async fn start_agent<L, C>(
    spawner: &WorkflowAgentSpawner,
    start: AgentStart<L, C>,
) -> Result<AgentHandle, AgentStartError>
where
    L: Fn(&[String]) -> HolderObservation + Send + Sync + 'static,
    C: Fn() -> SystemTime + Send + Sync + 'static,
{
    start_agent_with(spawner, start, PreparedAgentRun::run).await
}

/// Only driving the prepared child varies. Preparation, admission, ownership
/// and the supervision of the child are identical for either driver.
async fn start_agent_with<L, C, R, F>(
    spawner: &WorkflowAgentSpawner,
    start: AgentStart<L, C>,
    run: R,
) -> Result<AgentHandle, AgentStartError>
where
    L: Fn(&[String]) -> HolderObservation + Send + Sync + 'static,
    C: Fn() -> SystemTime + Send + Sync + 'static,
    R: FnOnce(PreparedAgentRun, CancelToken, Option<oneshot::Sender<()>>) -> F + Send + 'static,
    F: Future<Output = AgentRunEnd> + Send + 'static,
{
    let AgentStart {
        settings,
        work,
        route,
        request,
        type_id,
        started_at,
        end,
        cancel,
        admission,
        host,
    } = start;
    let prepared = spawner
        .prepare_route(route, request)
        .await
        .map_err(AgentStartError::Prepare)?;
    let Some(agent_type) = settings
        .agent_type_get(&type_id)
        .await
        .map_err(AgentStartError::Read)?
    else {
        return Err(AgentStartError::UnknownAgentType { type_id });
    };
    let start_folder = prepared.workspace().to_path_buf();
    let record_type = type_id.clone();
    let marked = Arc::clone(&host);
    let fill = move |short_id: &ShortId, name: &str| NewAgentRecord {
        short_id: short_id.clone(),
        name: name.to_owned(),
        type_id: record_type.clone(),
        terminal: None,
        start_folder: start_folder.clone(),
        hylla_made_start_folder: true,
        working_folder: None,
        started_at: started_at.into(),
        host: marked.mark(),
    };
    let declared = agent_type.declaration;
    let book = StoredBook {
        settings: settings.clone(),
        work,
        end,
        _host: host,
    };
    let owned = OwnedStart {
        store: settings,
        type_id,
        rule: declared.naming_rule,
        type_name: declared.name,
        fill,
        admission,
        book,
        run: move |token: CancelToken, spawned: Option<oneshot::Sender<()>>| {
            run(prepared, token, spawned)
        },
        caller: cancel,
    };
    let (reply, answer) = oneshot::channel();
    let owner = tokio::spawn(own_start(owned, reply));
    match answer.await {
        Ok(answer) => {
            // Dropping the join handle detaches the task; it does not stop it.
            drop(owner);
            answer
        }
        // The owner answers on every path that returns, so a closed reply means it ended early.
        Err(_closed) => match owner.await {
            Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
            Err(_) | Ok(_) => Err(AgentStartError::OwnerLost),
        },
    }
}

/// What one start's owner task owns: the store the record is saved in, the stored type's naming
/// facts, what fills the record, the admission read, the book the supervision writes in, the
/// run, and the caller's token.
struct OwnedStart<S, B, F, R> {
    store: S,
    /// The id of the stored type, which a refusal names.
    type_id: String,
    /// The type's naming rule, as stored.
    rule: String,
    /// The type's name, which fills the rule's `{type}` slot.
    type_name: String,
    /// Makes the record of a drawn short id and name.
    fill: F,
    admission: AdmissionRead,
    book: B,
    run: R,
    caller: CancelToken,
}

/// Owns one start from its first save to its run's report, and answers the caller through
/// `reply`. Returns the report when nobody received it.
///
/// Each save try checks that the start is still wanted, before its read and again before its
/// save: `reply` still has its receiver and the caller's token has not fired. A save already
/// begun is settled first. A refusal from the draw is sent as it is, and the run is dropped
/// unrun. Once a record is saved and admitted:
/// - when the caller's token has fired, the run is dropped unrun, this start's own starting
///   record is removed, since nothing spawned, and then the caller gets
///   [`AgentStartError::Cancelled`], or [`AgentStartError::RemoveRefusedStart`] when the
///   removal failed;
/// - otherwise the handle is sent. When the send fails, nobody holds the handle, so [`drive`]
///   drops the run unrun and the record goes the never-spawned way. The handle the failed send
///   gives back lives until [`drive`] ends, so the failed send alone decides the gate, not that
///   handle's guard.
///
/// Every path that returns has sent its answer, or found nobody to send it to.
async fn own_start<S, B, F, R, RF>(
    start: OwnedStart<S, B, F, R>,
    reply: oneshot::Sender<Result<AgentHandle, AgentStartError>>,
) -> Option<AgentRunReport>
where
    S: RecordStore,
    B: AgentBook,
    F: Fn(&ShortId, &str) -> NewAgentRecord,
    R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> RF,
    RF: Future<Output = AgentRunEnd>,
{
    let OwnedStart {
        store,
        type_id,
        rule,
        type_name,
        fill,
        admission,
        book,
        run,
        caller,
    } = start;
    let saved = {
        let naming = Naming {
            type_id: &type_id,
            rule: &rule,
            type_name: &type_name,
            given: None,
            take_over: None,
        };
        let mut draw = || Uuid::new_v4().as_fields().0;
        let wanted = || !reply.is_closed() && !caller.is_cancelled();
        draw_and_save(&store, &naming, fill, &mut draw, &wanted, &*admission).await
    };
    let NewAgentRecord { short_id, name, .. } = match saved.map(|saved| saved.record) {
        Ok(record) => record,
        Err(refusal) => {
            // The prepared run, and its tree with it, is gone before the caller hears why.
            drop(run);
            refuse(reply, refusal);
            return None;
        }
    };
    if caller.is_cancelled() {
        // The caller cancelled while the last save was in flight. Nothing spawned, so this
        // start's own starting record is removed, and then the caller hears the refusal.
        drop(run);
        let refusal = match book.remove_failed_start(&short_id).await {
            Ok(()) => AgentStartError::Cancelled,
            Err(source) => {
                tracing::warn!(
                    short_id = %short_id,
                    agent = %name,
                    error = %source,
                    "the record of a cancelled start could not be removed; its removal is not \
                     confirmed, so it may still be starting and hold its name"
                );
                AgentStartError::RemoveRefusedStart {
                    name,
                    refusal: Some(Box::new(AgentStartError::Cancelled)),
                    source: Box::new(source),
                }
            }
        };
        refuse(reply, refusal);
        return None;
    }
    let (handle, armed) = arm(caller.clone(), short_id, name);
    let back = reply.send(Ok(handle));
    let gone = back.is_err();
    let unread = drive(&book, armed, run, gone).await;
    // The handle a failed send gave back dies only now, so `gone` alone decided the gate.
    drop(back);
    unread
}

/// Sends `refusal` to the caller. A record write that failed behind the refusal was logged
/// where it failed, so a refusal that nobody receives, or nobody reads, loses no diagnostic.
fn refuse(reply: oneshot::Sender<Result<AgentHandle, AgentStartError>>, refusal: AgentStartError) {
    // WHY: a caller that went away needs no answer.
    let _ = reply.send(Err(refusal));
}

/// What [`draw_agent`] takes: the store, the read of the serves' locks, the stored type, and the
/// facts of the record that the caller gives.
pub struct DrawAgent {
    /// Where the agent's record is kept.
    pub settings: SettingsDb,
    /// The read of the serves' locks that admits a saved name, as [`board_admission`] makes it.
    pub admission: AdmissionRead,
    /// The id of a stored agent type. Its naming rule gives the agent's name when `name` is
    /// `None`.
    pub type_id: String,
    /// The name the caller gives, saved exactly as given. `None` draws one by the type's rule.
    /// A given name that an agent or a connected board session holds is refused with
    /// [`AgentStartError::NameTaken`], and no other name is drawn.
    pub name: Option<String>,
    /// The core's session string for the agent's terminal; `None` for an agent with no
    /// terminal. No starting, living or lost agent may hold it.
    pub terminal: Option<String>,
    /// The folder the agent starts in: an absolute path.
    pub start_folder: String,
    /// Whether Hylla made the start folder.
    pub hylla_made_start_folder: bool,
    /// The folder the agent works in, when it has one: an absolute path.
    pub working_folder: Option<String>,
    /// When the agent was started, as its record stores it.
    pub started_at: SystemTime,
    /// The calling process's claim as a host of agents, which the record stores; `None` stores
    /// no host. The caller keeps a clone of the host claim for as long as the agent lives. A
    /// dropped claim proves the host gone, and the lost pass may then mark a record that has no
    /// terminal.
    pub host: Option<Arc<AgentHost>>,
    /// The data root for checking a given name against its holder and board locks, as
    /// [`SettingsDb::agent_record_save_taking_over`] says. `None` takes over no name.
    pub take_over: Option<DataDirs>,
}

/// The name and short id one saved record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawnAgent {
    /// The agent's short id, which its record is kept under.
    pub short_id: ShortId,
    /// The agent's readable name, which its record holds.
    pub name: String,
    /// The short id of the record whose name this save took over, and which
    /// it ended; `None` when it took over no name.
    pub took_over_from: Option<ShortId>,
}

/// Draws an agent's short id, and its name from the stored type `input.type_id` unless
/// `input.name` gives it, and saves them together in one record, as starting. Returns them only
/// once that save has committed and the serves' locks admit the name, so the two are always one
/// record's.
///
/// One owner task, spawned here, owns every save. It reads the stored type, draws, saves and
/// admits; a short id that a start saved first is drawn and saved again, and so is a drawn name
/// that a start saved first or a serve holds, at most five saves in all. A given name is never
/// drawn again: a start or a serve that holds it refuses the draw. Before each read of what is
/// taken, and before each save, it checks that the caller is still there. A save already begun
/// runs to its end inside that task. The owner keeps the saved record until this function has
/// taken the pair and told it so, in the same poll as the take. A record whose pair was never
/// taken is removed, so a caller that goes away leaves no record. A removal that fails is logged
/// with the short id and the name, as not confirmed. One case leaves the record as it stood:
/// the owner task itself ends before it hears that the pair was taken, as at runtime shutdown or
/// a panic. When that end comes before it answers, the caller gets the panic, or
/// [`AgentStartError::OwnerLost`]: inside [`AgentStartError::StoppedAfterTakeOver`] when its
/// save had taken a name over, since that record stays ended.
///
/// Nothing here marks the record living, ends it, or frees its name or terminal. The record
/// stays starting and holds its name until the caller marks it living or removes it. A caller
/// whose later step fails calls [`SettingsDb::agent_record_remove_failed_start`] with the short
/// id.
///
/// # Errors
/// [`AgentStartError::GivenNameInvalid`] when the given name is not a board name;
/// [`AgentStartError::GivenNameHyphen`] when it starts with a hyphen;
/// [`AgentStartError::UnknownAgentType`] when no stored type has the id;
/// [`AgentStartError::Read`] when the type, the given short ids or the held names could not be
/// read; [`AgentStartError::NamesUnreadAfterSave`] when the board's names could not be read after
/// the save; [`AgentStartError::ShortId`] when no free short id could be drawn;
/// [`AgentStartError::Name`] when the rule gives no free name; [`AgentStartError::Save`] for a
/// save refused for any other reason than a taken name or short id, as a held terminal is;
/// [`AgentStartError::NameTaken`] when an agent or a board session holds the given name;
/// [`AgentStartError::SavesUsedUp`] once every save was refused or found its name held;
/// [`AgentStartError::NotAdmitted`] when a lock could not be read;
/// [`AgentStartError::RemoveRefusedStart`] when a refused record could not be removed;
/// [`AgentStartError::StoppedAfterTakeOver`], with the refusal inside, when the save took a
/// given name over before the refusal;
/// [`AgentStartError::OwnerLost`] when the owner task ended before it answered, inside
/// [`AgentStartError::StoppedAfterTakeOver`] after a save that took a name over. A refusal has
/// no short id field of its own; a settings error inside one may name the short id. Only
/// [`AgentStartError::GivenNameInvalid`], [`AgentStartError::GivenNameHyphen`],
/// [`AgentStartError::NotAdmitted`], [`AgentStartError::RemoveRefusedStart`] and
/// [`AgentStartError::NameTaken`] carry the name.
///
/// # Panics
/// When the owner task panicked before it answered: its panic is passed on.
pub async fn draw_agent(input: DrawAgent) -> Result<DrawnAgent, AgentStartError> {
    let (reply, answer) = oneshot::channel();
    let (taken, heard_taken) = oneshot::channel();
    let took_over = Arc::new(OnceLock::new());
    let owner = tokio::spawn(own_draw(input, reply, heard_taken, Arc::clone(&took_over)));
    answer_of(owner, answer, taken, &took_over).await
}

/// The name, and the short id of the record, that a draw's save took over.
type TookOverSlot = OnceLock<(String, ShortId)>;

/// The caller's side of a draw: the answer of the owner task `owner` on `answer`, and the word on
/// `taken` that the pair was taken. When the owner ends before it answers, `took_over` says
/// whether its save had taken a name over.
///
/// # Panics
/// When the owner task panicked before it answered: its panic is passed on.
async fn answer_of(
    owner: tokio::task::JoinHandle<()>,
    answer: oneshot::Receiver<Result<DrawnAgent, AgentStartError>>,
    taken: oneshot::Sender<()>,
    took_over: &TookOverSlot,
) -> Result<DrawnAgent, AgentStartError> {
    match answer.await {
        Ok(answer) => {
            // WHY: no await may come between the take and this word, or a drop between them
            // would leave a record nobody holds. A refusal's owner no longer listens.
            let _ = taken.send(());
            // Dropping the join handle detaches the task; it does not stop it.
            drop(owner);
            answer
        }
        // The owner answers on every path that returns, so a closed reply means it ended early.
        Err(_closed) => match owner.await {
            Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
            Err(_) | Ok(()) => Err(owner_lost(took_over)),
        },
    }
}

/// The stop of a draw whose owner ended before it answered: [`AgentStartError::OwnerLost`],
/// inside [`AgentStartError::StoppedAfterTakeOver`] when `took_over` holds a take-over its save
/// made, since that end is committed and final.
fn owner_lost(took_over: &TookOverSlot) -> AgentStartError {
    match took_over.get() {
        Some((name, from)) => AgentStartError::StoppedAfterTakeOver {
            name: name.clone(),
            took_over_from: from.clone(),
            source: Box::new(AgentStartError::OwnerLost),
        },
        None => AgentStartError::OwnerLost,
    }
}

/// A store that keeps, in `took_over`, the name and the ended record of a save that took a
/// name over, so the caller still learns of that end when the owner task ends before it answers.
struct NotingTakeOver<'a, S> {
    store: &'a S,
    took_over: &'a TookOverSlot,
}

impl<S: RecordStore> RecordStore for NotingTakeOver<'_, S> {
    async fn taken(&self) -> Result<Taken, SettingsError> {
        self.store.taken().await
    }

    async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
        self.store.save(record).await
    }

    async fn save_taking_over(
        &self,
        record: &NewAgentRecord,
        dirs: &DataDirs,
    ) -> Result<TakeOver, SettingsError> {
        let saved = self.store.save_taking_over(record, dirs).await?;
        if let TakeOver::Saved(Some(from)) = &saved {
            // WHY ignored: a draw's save commits at most once, so the slot is still empty.
            let _ = self.took_over.set((record.name.clone(), from.clone()));
        }
        Ok(saved)
    }

    async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
        self.store.names_of(name).await
    }

    async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
        self.store.remove_failed_start(short_id).await
    }
}

/// Owns one draw from its type read to its answer, and answers the caller through `reply`.
/// The draw is wanted while `reply` still has its receiver. After it sends the pair, it waits
/// on `taken` for the caller's word that it took the pair. The record is removed when the send
/// fails, or when `taken` closes with no word, since then no caller knows its name or short id.
/// A save that took a name over is kept in `took_over` as soon as it commits.
async fn own_draw(
    input: DrawAgent,
    reply: oneshot::Sender<Result<DrawnAgent, AgentStartError>>,
    taken: oneshot::Receiver<()>,
    took_over: Arc<TookOverSlot>,
) {
    let saved = {
        let wanted = || !reply.is_closed();
        let store = NotingTakeOver {
            store: &input.settings,
            took_over: &took_over,
        };
        draw_with(&store, &input, &wanted).await
    };
    let Saved {
        record: NewAgentRecord { short_id, name, .. },
        took_over_from,
    } = match saved {
        Ok(saved) => saved,
        Err(refusal) => {
            // WHY: a caller that went away needs no answer.
            let _ = reply.send(Err(refusal));
            return;
        }
    };
    let drawn = DrawnAgent {
        short_id: short_id.clone(),
        name: name.clone(),
        took_over_from,
    };
    if reply.send(Ok(drawn)).is_ok() && taken.await.is_ok() {
        return;
    }
    if let Err(source) = input
        .settings
        .agent_record_remove_failed_start(&short_id)
        .await
    {
        tracing::warn!(
            short_id = %short_id,
            agent = %name,
            error = %source,
            "the record of a draw whose caller went away could not be removed; its removal is \
             not confirmed, so it may still be starting and hold its name"
        );
    }
}

/// Reads the stored type of `input` and draws and saves its record through `store`, as
/// [`draw_and_save`] does, while `wanted` answers true. A given name that is not a board name
/// is refused before any read of what is taken. The type is read from `input.settings`; `store`
/// is apart only so a test can stand in for it.
async fn draw_with<S, W>(store: &S, input: &DrawAgent, wanted: &W) -> Result<Saved, AgentStartError>
where
    S: RecordStore,
    W: Fn() -> bool,
{
    if let Some(name) = &input.name {
        given_name_valid(name)?;
    }
    let Some(agent_type) = input
        .settings
        .agent_type_get(&input.type_id)
        .await
        .map_err(AgentStartError::Read)?
    else {
        return Err(AgentStartError::UnknownAgentType {
            type_id: input.type_id.clone(),
        });
    };
    let declared = agent_type.declaration;
    let naming = Naming {
        type_id: &input.type_id,
        rule: &declared.naming_rule,
        type_name: &declared.name,
        given: input.name.as_deref(),
        take_over: input.take_over.as_ref(),
    };
    let fill = |short_id: &ShortId, name: &str| NewAgentRecord {
        short_id: short_id.clone(),
        name: name.to_owned(),
        type_id: input.type_id.clone(),
        terminal: input.terminal.clone(),
        start_folder: input.start_folder.clone().into(),
        hylla_made_start_folder: input.hylla_made_start_folder,
        working_folder: input.working_folder.clone().map(Into::into),
        started_at: input.started_at.into(),
        host: input.host.as_ref().and_then(|host| host.mark()),
    };
    let mut draw = || Uuid::new_v4().as_fields().0;
    draw_and_save(store, &naming, fill, &mut draw, wanted, &*input.admission).await
}

/// How many saves one start makes at most. A save refused because a start that saved first
/// took the drawn name or short id is drawn and saved again, up to this count.
const SAVE_TRIES: u32 = 5;

/// What a draw must not give, read at one moment.
#[derive(Debug, Clone, Default)]
struct Taken {
    /// Every short id ever given.
    given: BTreeSet<ShortId>,
    /// The names starting, living and lost agents hold.
    held: BTreeSet<String>,
}

/// The reads and the save of a start's draw. It is private so a test can stand in for the
/// store; [`SettingsDb`] is the one real implementation.
trait RecordStore {
    /// What a draw must not give.
    async fn taken(&self) -> Result<Taken, SettingsError>;

    /// Saves the record as starting.
    async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError>;

    /// Saves the record as starting, taking its name over from a record
    /// with the data dirs `dirs`, as [`SettingsDb::agent_record_save_taking_over`]
    /// does. A stand-in store saves as [`RecordStore::save`] does and takes over no name.
    async fn save_taking_over(
        &self,
        record: &NewAgentRecord,
        _dirs: &DataDirs,
    ) -> Result<TakeOver, SettingsError> {
        self.save(record).await.map(|()| TakeOver::Saved(None))
    }

    /// Every spelling of `name`, as the board's names give it now.
    async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError>;

    /// Removes the starting record of a start whose name was not admitted.
    async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError>;
}

/// Check records against one terminal listing per restart, off the async workers.
///
/// # Errors
/// Returns the settings store's lost-pass error.
pub async fn check_agent_hosts(
    settings: &SettingsDb,
    dirs: &DataDirs,
) -> Result<hylla_settings::AgentLostPass, SettingsError> {
    settings
        .agent_records_lost_pass_with_terminals(
            dirs.agent_hosts().path.as_std_path(),
            LaunchProbe::new(dirs),
        )
        .await
}

struct LaunchProbe {
    #[cfg(unix)]
    socket: std::path::PathBuf,
    #[cfg(unix)]
    listed: OnceLock<std::io::Result<Vec<hylla_sessions::Listed>>>,
}

impl LaunchProbe {
    fn new(_dirs: &DataDirs) -> Self {
        Self {
            #[cfg(unix)]
            socket: _dirs.terminal_sessions_socket().path.into_std_path_buf(),
            #[cfg(unix)]
            listed: OnceLock::new(),
        }
    }
}

impl hylla_settings::AgentLiveness for LaunchProbe {
    #[cfg(unix)]
    fn process_start(&self, pid: i32) -> std::io::Result<Option<i64>> {
        crate::launch::process_start(pid)
    }

    #[cfg(unix)]
    fn terminal_running(&self, session: &str) -> std::io::Result<bool> {
        let listed = self
            .listed
            .get_or_init(|| {
                hylla_sessions::list(&self.socket, crate::launch::CORE_CONNECT)
                    .map_err(std::io::Error::other)
            })
            .as_ref()
            .map_err(|e| std::io::Error::from(e.kind()))?;
        Ok(crate::launch::session_running(
            listed
                .iter()
                .map(|row| (row.session.as_str(), row.exited.is_none())),
            session,
        ))
    }

    #[cfg(not(unix))]
    fn process_start(&self, _: i32) -> std::io::Result<Option<i64>> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    #[cfg(not(unix))]
    fn terminal_running(&self, _: &str) -> std::io::Result<bool> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

impl RecordStore for SettingsDb {
    async fn taken(&self) -> Result<Taken, SettingsError> {
        let given = self.agent_short_ids_given().await?;
        let held = self.agent_held_names().await?;
        Ok(Taken { given, held })
    }

    async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
        self.agent_record_save(record).await.map(|_saved| ())
    }

    async fn save_taking_over(
        &self,
        record: &NewAgentRecord,
        dirs: &DataDirs,
    ) -> Result<TakeOver, SettingsError> {
        Ok(
            match self
                .agent_record_save_taking_over(record, dirs, LaunchProbe::new(dirs))
                .await?
            {
                NameSave::BoardHeld(details) => TakeOver::BoardHeld(details),
                NameSave::Held(why) => TakeOver::Held(why),
                NameSave::BoardUnreadable(why) => TakeOver::BoardUnreadable(why),
                NameSave::Saved { took_over_from, .. } => TakeOver::Saved(took_over_from),
                NameSave::HeldByAnotherType {
                    holder,
                    holder_type,
                    details,
                    ..
                } => TakeOver::HeldByAnotherType {
                    holder,
                    holder_type,
                    details,
                },
            },
        )
    }

    async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
        Ok(self.board_names().await?.all_names_of(name))
    }

    async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
        self.agent_record_remove_failed_start(short_id).await
    }
}

/// The stored type's facts a draw needs.
struct Naming<'a> {
    /// The id of the stored type, which a refusal names.
    type_id: &'a str,
    /// The type's naming rule, as stored.
    rule: &'a str,
    /// The type's name, which fills the rule's `{type}` slot.
    type_name: &'a str,
    /// The name the caller gave, used in place of the rule's; `None` draws by the rule.
    given: Option<&'a str>,
    /// The data dirs, when a given name held by a record is taken
    /// over; `None` takes over no name.
    take_over: Option<&'a DataDirs>,
}

/// What a save that may take a name over answered.
#[derive(Debug)]
enum TakeOver {
    BoardHeld(String),
    BoardUnreadable(String),
    Held(String),
    /// Saved; the short id of the record it ended, if any.
    Saved(Option<ShortId>),
    /// A record of another type holds the name; nothing was saved.
    HeldByAnotherType {
        details: String,
        /// The short id of that record.
        holder: ShortId,
        /// The name of that record's type; `None` when it cannot be named.
        holder_type: Option<String>,
    },
}

/// A saved record, and the record whose name its save took over.
#[derive(Debug)]
struct Saved {
    record: NewAgentRecord,
    took_over_from: Option<ShortId>,
}

/// Draws a short id and a name, saves the record `fill` makes of them, and admits the name
/// through `admit`. Returns the saved record.
///
/// Each try asks `wanted` before its read and again before its save; when it answers false,
/// the start stops with [`AgentStartError::Cancelled`] there. A save already begun is never cut
/// short by it. Each try then reads what is taken again. A save refused because the
/// drawn name or short id was taken by a start that saved first is tried again, at most
/// [`SAVE_TRIES`] saves in all. Any other refusal returns at once. The caller starts nothing
/// before this returns a saved record.
///
/// Once a save commits, the serves' locks are read for every spelling of the name, as
/// [`admitted`] says. A name a serve holds is drawn again, as a taken name is; any other answer
/// but a free name refuses the start. A refused record is removed first.
///
/// A name refused under another spelling, by a record or by a serve, is kept out of every later
/// draw of this start: the held names a read gives do not show it.
///
/// A rule with no counter gives one name. Once a rival saved it or a serve holds it, the next
/// draw refuses with [`AgentStartError::Name`] before a second save.
///
/// A given name in `naming` is saved as it is, and the rule is not read. A save refused for
/// that name, or a serve that holds it, refuses the start with [`AgentStartError::NameTaken`]
/// at once; a taken short id is drawn again under the same name. When `naming` gives data dirs,
/// a given name held by a proven-gone record is taken over in the save,
/// and the answer names that record; one of another type refuses the start with
/// [`AgentStartError::NameHeldByAnotherType`].
///
/// # Errors
/// [`AgentStartError::Read`], [`AgentStartError::ShortId`] or [`AgentStartError::Name`] when a
/// read or a draw fails; [`AgentStartError::NamesUnreadAfterSave`] when the board's names could
/// not be read after a save; [`AgentStartError::Save`] for a save refused for any other reason than a
/// taken name or short id; [`AgentStartError::NotAdmitted`] when a lock could not be read;
/// [`AgentStartError::RemoveRefusedStart`] when a refused record could not be removed;
/// [`AgentStartError::NameTaken`] when a record or a serve holds the given name;
/// [`AgentStartError::NameHeldByAnotherType`] when a record of another type
/// holds it; [`AgentStartError::SavesUsedUp`] once every save was refused or found its name
/// held; [`AgentStartError::Cancelled`] when `wanted` answered false before a read or a save.
/// A stop after a save that took a name over is [`AgentStartError::StoppedAfterTakeOver`],
/// with the stop inside.
async fn draw_and_save<S, F, W, A, R>(
    store: &S,
    naming: &Naming<'_>,
    fill: F,
    draw: &mut impl FnMut() -> u32,
    wanted: &W,
    admit: &A,
) -> Result<Saved, AgentStartError>
where
    S: RecordStore,
    F: Fn(&ShortId, &str) -> NewAgentRecord,
    W: Fn() -> bool,
    A: Fn(Vec<String>) -> R + ?Sized,
    R: Future<Output = Admission>,
{
    let mut refused = BTreeSet::new();
    for _ in 0..SAVE_TRIES {
        if !wanted() {
            return Err(AgentStartError::Cancelled);
        }
        let mut taken = store.taken().await.map_err(AgentStartError::Read)?;
        taken.held.extend(refused.iter().cloned());
        let short_id = draw_short_id(&taken.given, draw)?;
        let name = match naming.given {
            Some(given) => given.to_owned(),
            None => readable_name_from_stored(naming.rule, naming.type_name, &taken.held)?,
        };
        let record = fill(&short_id, &name);
        if !wanted() {
            return Err(AgentStartError::Cancelled);
        }
        let saved = match (naming.given, naming.take_over) {
            (Some(_), Some(dirs)) => store.save_taking_over(&record, dirs).await,
            _ => store.save(&record).await.map(|()| TakeOver::Saved(None)),
        };
        let took_over_from = match saved {
            Ok(TakeOver::Held(why)) => {
                return Err(AgentStartError::NameTaken {
                    name,
                    by: TakenBy::Holder(why),
                });
            }
            Ok(TakeOver::BoardHeld(details)) => {
                return Err(AgentStartError::NameTaken {
                    name,
                    by: TakenBy::BoardBeforeSave(details),
                });
            }
            Ok(TakeOver::BoardUnreadable(why)) => {
                return Err(AgentStartError::BoardUnreadable { name, why });
            }
            Ok(TakeOver::Saved(took_over_from)) => took_over_from,
            Ok(TakeOver::HeldByAnotherType {
                details,
                holder,
                holder_type,
            }) => {
                return Err(AgentStartError::NameHeldByAnotherType {
                    details,
                    name,
                    holder,
                    type_name: naming.type_name.to_owned(),
                    holder_type,
                });
            }
            Err(SettingsError::AgentRecordTaken { field: "name", .. }) => {
                if naming.given.is_some() {
                    return Err(AgentStartError::NameTaken {
                        name,
                        by: TakenBy::Agent,
                    });
                }
                refused.insert(name);
                continue;
            }
            Err(SettingsError::AgentRecordTaken {
                field: "short_id", ..
            }) => continue,
            Err(err) => return Err(AgentStartError::Save(err)),
        };
        // The end of a record taken over is committed and final, so a stop from here on says so.
        let after_take_over = |source: AgentStartError| match &took_over_from {
            Some(from) => AgentStartError::StoppedAfterTakeOver {
                name: name.clone(),
                took_over_from: from.clone(),
                source: Box::new(source),
            },
            None => source,
        };
        if admitted(store, &record, admit)
            .await
            .map_err(after_take_over)?
        {
            return Ok(Saved {
                record,
                took_over_from,
            });
        }
        if naming.given.is_some() {
            return Err(after_take_over(AgentStartError::NameTaken {
                name: name.clone(),
                by: TakenBy::Board,
            }));
        }
        refused.insert(name);
    }
    Err(AgentStartError::SavesUsedUp {
        type_id: naming.type_id.to_owned(),
        tries: SAVE_TRIES,
    })
}

/// Reads the serves' locks for every spelling of the saved `record`'s name through `admit`.
/// Answers `true` when no serve holds it, and `false` when one does, once the record is removed.
/// A name the board knows as an older name of another session answers `false` the same way.
///
/// The record is committed before the locks are read. A serve consults no record to claim its
/// name: a serve that holds the name's lock when the locks are read moves the start on to the next
/// name, and a serve that takes it later binds.
///
/// # Errors
/// [`AgentStartError::NamesUnreadAfterSave`] when the board's names could not be read, and
/// [`AgentStartError::NotAdmitted`] when a lock could not be read, each once the record is
/// removed; [`AgentStartError::RemoveRefusedStart`], carrying that refusal, when it could not
/// be.
async fn admitted<S, A, R>(
    store: &S,
    record: &NewAgentRecord,
    admit: &A,
) -> Result<bool, AgentStartError>
where
    S: RecordStore,
    A: Fn(Vec<String>) -> R + ?Sized,
    R: Future<Output = Admission>,
{
    let refusal = match store.names_of(&record.name).await {
        Err(err) => Some(AgentStartError::NamesUnreadAfterSave(err)),
        // The board's current name comes first. A drawn name that is an older name of another
        // session resolves to that session and can never bind, so it is given up as a held
        // name is, and no lock is read for it.
        Ok(names) if names.first().is_some_and(|current| *current != record.name) => None,
        Ok(names) => match admit(names).await {
            // The name is admitted, yet its lock stays free until the agent's own server takes
            // it, so a hand-started serve can take the name first; that server is then refused
            // as Taken. A rare edge, on card
            // edge-a-hand-started-serve-can-take-a-started-agents-name-before-its-own-server-2026-11-24.
            Admission::Admitted => return Ok(true),
            Admission::Held { .. } => None,
            Admission::NotAdmitted { name, why } => Some(AgentStartError::NotAdmitted {
                name: record.name.clone(),
                spelling: name,
                why,
            }),
        },
    };
    if let Err(source) = store.remove_failed_start(&record.short_id).await {
        tracing::warn!(
            short_id = %record.short_id,
            agent = %record.name,
            error = %source,
            "the record of a start not admitted to its name could not be removed; its removal is \
             not confirmed, so it may still be starting and hold its name"
        );
        return Err(AgentStartError::RemoveRefusedStart {
            name: record.name.clone(),
            refusal: refusal.map(Box::new),
            source: Box::new(source),
        });
    }
    refusal.map_or(Ok(false), Err)
}

/// The record writes and the end step the supervisor makes. It is private so a test can stand
/// in for the stores; [`StoredBook`] is the one real implementation.
trait AgentBook: Send + Sync {
    /// Marks the starting record living.
    fn mark_living(
        &self,
        short_id: &ShortId,
    ) -> impl Future<Output = Result<(), SettingsError>> + Send;

    /// Removes the record of a start whose program never spawned.
    fn remove_failed_start(
        &self,
        short_id: &ShortId,
    ) -> impl Future<Output = Result<(), SettingsError>> + Send;

    /// Records the agent's end once its process is gone. A second call finds the record ended
    /// and does the board step alone.
    fn has_ended(
        &self,
        short_id: &ShortId,
    ) -> impl Future<Output = Result<AgentEnded, AgentEndError>> + Send;

    /// Runs the board step alone again for `ended`, the record a call of
    /// [`AgentBook::has_ended`] already ended. It reads and writes no record.
    fn board_step_again(
        &self,
        ended: &AgentEnded,
    ) -> impl Future<Output = Result<EndedMarks, BoardStepError>> + Send;

    /// Wait before retrying a failed board step.
    fn board_retry_wait(&self) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(BOARD_RETRY_WAIT)
    }
}

/// How many times the supervisor runs the end's board step at most, the first included.
const BOARD_TRIES: u32 = 3;

/// How long the supervisor waits between two tries of the end's board step.
const BOARD_RETRY_WAIT: Duration = Duration::from_millis(500);

/// The stores the record and the board live in, with the caller's terms for the end, and the
/// host claim the record names.
struct StoredBook<L, C> {
    settings: SettingsDb,
    work: Arc<WorkGraph>,
    end: EndTerms<L, C>,
    // Held, never read: the supervisor task owns the book, so the host's lock outlives the run.
    _host: Arc<AgentHost>,
}

impl<L, C> AgentBook for StoredBook<L, C>
where
    L: Fn(&[String]) -> HolderObservation + Send + Sync,
    C: Fn() -> SystemTime + Send + Sync,
{
    async fn mark_living(&self, short_id: &ShortId) -> Result<(), SettingsError> {
        self.settings
            .agent_record_mark_living(short_id)
            .await
            .map(|_record| ())
    }

    fn remove_failed_start(
        &self,
        short_id: &ShortId,
    ) -> impl Future<Output = Result<(), SettingsError>> + Send {
        self.settings.agent_record_remove_failed_start(short_id)
    }

    async fn has_ended(&self, short_id: &ShortId) -> Result<AgentEnded, AgentEndError> {
        let at = (self.end.clock)();
        match &self.end.mode {
            EndMode::MarkBoard {
                lock,
                writer,
                also_developer,
            } => {
                let policy = EndPolicy {
                    writer,
                    also_developer: *also_developer,
                };
                agent_has_ended(&self.settings, &self.work, short_id, lock, at, policy).await
            }
            EndMode::RecordOnly => {
                let (record, record_end) = record_has_ended(&self.settings, short_id, at).await?;
                Ok(AgentEnded {
                    record,
                    record_end,
                    marks: Ok(EndedMarks::default()),
                })
            }
        }
    }

    async fn board_step_again(&self, ended: &AgentEnded) -> Result<EndedMarks, BoardStepError> {
        match &self.end.mode {
            EndMode::MarkBoard {
                lock,
                writer,
                also_developer,
            } => {
                let policy = EndPolicy {
                    writer,
                    also_developer: *also_developer,
                };
                let agent = &ended.record.agent;
                ended_board_step(
                    &self.settings,
                    &self.work,
                    &agent.name,
                    &agent.short_id,
                    lock,
                    policy,
                )
                .await
            }
            EndMode::RecordOnly => Ok(EndedMarks::default()),
        }
    }
}

/// Starts the one supervisor task that owns `run`, and returns the handle at once.
///
/// The start gets a token of its own, as [`arm`] makes it. `run` gets that token and the spawn
/// notice. It must fire or drop the notice by the time its future ends, as
/// [`hylla_harness::PreparedAgentRun::run`] does. The handle's guard fires the token on a stop
/// or a drop, and the supervisor fires it when `cancel`, the caller's token, fires.
fn launch<B, R, F>(
    book: B,
    short_id: ShortId,
    name: String,
    cancel: CancelToken,
    run: R,
) -> AgentHandle
where
    B: AgentBook + 'static,
    R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> F + Send + 'static,
    F: Future<Output = AgentRunEnd> + Send + 'static,
{
    let (handle, armed) = arm(cancel, short_id, name);
    // Dropping the join handle detaches the task; it does not stop it.
    drop(tokio::spawn(async move {
        drive(&book, armed, run, false).await;
    }));
    handle
}

/// What the supervision of one start holds: the agent's own token, the caller's token, and the
/// sender of the report.
struct Armed {
    short_id: ShortId,
    agent: CancelToken,
    caller: CancelToken,
    report: oneshot::Sender<AgentRunReport>,
}

/// Makes one start's own token, the supervision's hold on it, and the handle whose guard fires
/// it.
///
/// The supervision's clone of the token and the report's sender exist before the handle is
/// built, so a handle dropped at any moment after this returns is seen: the flag stays set. The
/// guard holds the agent's token, never `caller`, so a dropped handle stops this agent alone.
fn arm(caller: CancelToken, short_id: ShortId, name: String) -> (AgentHandle, Armed) {
    let agent = CancelToken::new();
    let watch = agent.clone();
    let (report_tx, report_rx) = oneshot::channel();
    let armed = Armed {
        short_id: short_id.clone(),
        agent: watch,
        caller,
        report: report_tx,
    };
    let handle = AgentHandle {
        short_id,
        name,
        report: report_rx,
        stop: StopOnDrop(Some(agent)),
    };
    (handle, armed)
}

/// Drives one armed start to its report, and sends the report to the handle.
///
/// The gate comes first. When `gone` says the handle never reached its caller, or the agent's
/// token or the caller's token has already fired, `run` is dropped unrun and the start takes
/// the never-spawned path: [`at_fate`] then removes this start's own starting record. A run is
/// never called just because a token fired, since a run called under a fired token can still
/// spawn its program before it ends it. Otherwise [`supervise`] drives `run` under the agent's
/// token.
///
/// Returns the report when nobody receives it: the handle never reached its caller, or it was
/// dropped before the report came. A record write that failed in it was logged where it failed,
/// as it is for a report that is sent and never read.
async fn drive<B, R, F>(book: &B, armed: Armed, run: R, gone: bool) -> Option<AgentRunReport>
where
    B: AgentBook,
    R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> F,
    F: Future<Output = AgentRunEnd>,
{
    let Armed {
        short_id,
        agent,
        caller,
        report,
    } = armed;
    let run = if gone || agent.is_cancelled() || caller.is_cancelled() {
        drop(run);
        None
    } else {
        Some(run)
    };
    let start = move |token: CancelToken, notice: Option<oneshot::Sender<()>>| match run {
        Some(run) => Either::Right(run(token, notice)),
        None => {
            drop(notice);
            Either::Left(std::future::ready(never_ran()))
        }
    };
    let ran = supervise(book, &short_id, start, agent, &caller).await;
    if gone {
        Some(ran)
    } else {
        report.send(ran).err()
    }
}

/// The end of a run the gate dropped unrun: no program was spawned. The engine reads
/// [`AgentSpawnError::Failed`] as worth another try, so a caller that turns this report into an
/// engine result must not retry it: the start was stopped on purpose.
fn never_ran() -> AgentRunEnd {
    let why = "stopped before the program started".to_owned();
    AgentRunEnd {
        fate: ChildFate::NeverSpawned,
        result: Err(AgentSpawnError::Failed(why)),
    }
}

/// Drives `run` to its fate, marks the record living at most once, and then takes the one step
/// [`at_fate`] chooses.
///
/// The living write is tried at whichever comes first: the received spawn notice, or a fate that
/// shows the program did spawn. A closed notice channel is no spawn notice. A failed write is
/// kept as the fault, and the same run is still driven to its fate. Each failed write is logged
/// once where it fails, by [`mark_living_logged`], whether or not anyone reads the report.
///
/// `run` gets `agent`, the agent's own token. When `caller` fires while the run goes on, it
/// fires `agent` once; nothing here fires `caller`.
async fn supervise<B, R, F>(
    book: &B,
    short_id: &ShortId,
    run: R,
    agent: CancelToken,
    caller: &CancelToken,
) -> AgentRunReport
where
    B: AgentBook,
    R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> F,
    F: Future<Output = AgentRunEnd>,
{
    let forward = agent.clone();
    let (notice, noticed) = oneshot::channel();
    let mut run = pin!(run(agent, Some(notice)));
    let mut on_notice = pin!(async {
        match noticed.await {
            Ok(()) => Some(mark_living_logged(book, short_id).await),
            Err(_closed) => None,
        }
    });
    let mut tried_on_notice = None;
    let mut forwarded = false;
    let end = loop {
        tokio::select! {
            end = &mut run => break end,
            tried = &mut on_notice, if tried_on_notice.is_none() => {
                tried_on_notice = Some(tried);
            }
            () = caller.cancelled(), if !forwarded => {
                forwarded = true;
                forward.cancel();
            }
        }
    };
    // The run has ended, so its notice was fired or dropped: a write it started finishes here.
    let tried = match tried_on_notice {
        Some(tried) => tried,
        None => on_notice.await,
    };
    let tried = match tried {
        None if did_spawn(end.fate) => Some(mark_living_logged(book, short_id).await),
        tried => tried,
    };
    let (living, mut fault) = match tried {
        None => (Living::NotTried, None),
        Some(Ok(())) => (Living::Written, None),
        Some(Err(err)) => (Living::Failed, Some(RecordFault::MarkLiving(err))),
    };
    let mut ended = None;
    match at_fate(end.fate, living) {
        AtFate::RemoveFailedStart => {
            if let Err(err) = book.remove_failed_start(short_id).await {
                tracing::warn!(
                    short_id = %short_id,
                    error = %err,
                    "the record of a start whose program never spawned could not be removed; its \
                     removal is not confirmed, so it may still be starting and hold its name"
                );
                fault = Some(RecordFault::RemoveFailedStart(err));
            }
        }
        AtFate::End => ended = Some(end_with_board_tries(book, short_id).await),
        AtFate::Leave => {}
    }
    AgentRunReport {
        fate: end.fate,
        result: end.result,
        fault,
        ended,
    }
}

/// Marks the record living and logs a failed write at once: the run may go on for hours, or its
/// supervisor may never get past it, so the line cannot wait for the report.
async fn mark_living_logged<B>(book: &B, short_id: &ShortId) -> Result<(), SettingsError>
where
    B: AgentBook,
{
    let written = book.mark_living(short_id).await;
    if let Err(err) = &written {
        tracing::warn!(
            short_id = %short_id,
            error = %err,
            "the agent's record could not be marked living; it stays as it was, and its end \
             will not be recorded"
        );
    }
    written
}

/// Records the agent's end, then, while the board step fails, waits and runs the board step alone
/// again for the record the first call ended, up to [`BOARD_TRIES`] board steps in all. The record
/// and how it ended come from the first call, the marks from the last board step. It reads the
/// record once and never starts the run again.
///
/// A failed record step is logged once. A board step still failing after the last try is logged
/// once, with the count of tries: a try that failed before one that passed left nothing to
/// report, so one line per end is the most this writes.
///
/// # Errors
/// The first call's [`AgentEndError`]: the record step refused and nothing was written.
async fn end_with_board_tries<B>(book: &B, short_id: &ShortId) -> Result<AgentEnded, AgentEndError>
where
    B: AgentBook,
{
    let mut ended = match book.has_ended(short_id).await {
        Ok(ended) => ended,
        Err(err) => {
            tracing::warn!(
                short_id = %short_id,
                error = %err,
                "the agent's end could not be recorded; its record stays as it was and its name \
                 is not freed"
            );
            return Err(err);
        }
    };
    let mut tries = 1;
    while ended.marks.is_err() && tries < BOARD_TRIES {
        book.board_retry_wait().await;
        let marks = book.board_step_again(&ended).await;
        ended.marks = marks;
        tries += 1;
    }
    if let Err(err) = &ended.marks {
        tracing::warn!(
            short_id = %short_id,
            tries,
            error = %err,
            "the agent's end is recorded and stands, but its board marks failed on every try"
        );
    }
    Ok(ended)
}

/// Where the one living write stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Living {
    /// Not tried: no notice came, and the fate does not show a spawn.
    NotTried,
    /// The record was marked living.
    Written,
    /// The one try failed.
    Failed,
}

/// The one step the supervisor takes on the record at the run's fate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtFate {
    /// Remove the record as a failed start.
    RemoveFailedStart,
    /// Record the agent's end.
    End,
    /// Leave the record as it is.
    Leave,
}

/// Whether `fate` shows the program did spawn, whether or not its notice was handled.
fn did_spawn(fate: ChildFate) -> bool {
    matches!(fate, ChildFate::LeaderReaped | ChildFate::Unconfirmed)
}

/// What to do with the record at `fate`, with the living write in `living`.
///
/// Only a start that never spawned and was never marked living is removed: a spawned record is
/// never removed as a failed start. Only a reaped leader whose record is living is ended. An
/// unconfirmed end, or a record whose living write failed, is left as it is.
fn at_fate(fate: ChildFate, living: Living) -> AtFate {
    match (fate, living) {
        (ChildFate::NeverSpawned, Living::NotTried) => AtFate::RemoveFailedStart,
        (ChildFate::LeaderReaped, Living::Written) => AtFate::End,
        _ => AtFate::Leave,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant, UNIX_EPOCH};

    use hylla_config::{
        Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML, resolve_data_dirs,
    };
    use hylla_harness::{
        ApiConfig, AuthMode, ConfigSeed, DenySetDocument, ExtraSeedFile, GateProgram, HarnessKind,
        HarnessProfile, OutputMode, SpawnCredentials, SpawnEngine, ToolDef, UpstreamCommand,
    };
    use hylla_model::{NodeId, Snapshot};
    use hylla_settings::{
        AgentRecord, AgentState, AgentTypeDeclaration, AgentTypeFreshOrKept, BOARD_QUEUE_KEY,
        BoardNames, BoardQueue, QueueStateMeans, WhenCutOff, shipped_board_queue,
        shipped_board_settled,
    };
    use hylla_work::{
        Assignment, AssignmentSet, BoardColumns, DeclaredColumns, NewCard, QueueRules, Reader,
        Sight, WorkEdgeKind, WorkLimits, WorkNode, WorkNodeKind,
    };
    use hylla_workflow::SpawnAuthority;
    use serde_json::json;
    use time::OffsetDateTime;
    use tokio::sync::mpsc;

    use super::*;
    use crate::agent_end::RecordEnd;

    /// The warning for board marks that failed on every try writes the step's fixed words and
    /// leaves out the nested cause, which can hold text from a stored row. This checks the
    /// formatting the warning uses, not the log itself. Control: format the error with `{:?}`,
    /// as the warning once did, and the marker is in the text.
    #[test]
    fn the_board_marks_warning_names_the_step_and_omits_the_nested_cause() {
        let marker = "synthetic-nested-marker";
        let err = BoardStepError::Queue(SettingsError::CorruptRow(marker.to_owned()));
        let logged = format!("{err}");
        assert_eq!(logged, "the board queue could not be read from settings");
        assert!(!logged.contains(marker), "{logged}");
        assert!(
            format!("{err:?}").contains(marker),
            "the cause sits in the typed error"
        );
    }

    /// The lock read and the end clock the real-engine tests pass.
    type Lock = fn(&[String]) -> HolderObservation;
    type Clock = fn() -> SystemTime;

    /// The gate every agent's MCP entry names. No test script launches it.
    const GATE: &str = "/opt/hylla/bin/hylla";

    /// The one tool the route's ceiling keeps.
    const TOOL: &str = "hylla_enrichment_context";

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn started_at() -> SystemTime {
        at(1_800_000_000)
    }

    fn end_clock() -> SystemTime {
        at(1_800_000_100)
    }

    /// A lock read that finds every lock free.
    fn all_free(_: &[String]) -> HolderObservation {
        HolderObservation::Free
    }

    /// A lock read that finds every lock held.
    fn all_held(_: &[String]) -> HolderObservation {
        HolderObservation::Held
    }

    /// An admission read that admits every name.
    fn admit_all(_: &[String]) -> Admission {
        Admission::Admitted
    }

    /// The admission read a start takes, answering at once as `read` says.
    fn admit_sync(read: fn(&[String]) -> Admission) -> AdmissionRead {
        Box::new(move |names: Vec<String>| -> AdmissionAnswer {
            Box::pin(std::future::ready(read(&names)))
        })
    }

    /// Real settings, a real work graph, a real audit database and a real spawner, all under one
    /// temp folder that is removed when this is dropped.
    struct Stores {
        dir: tempfile::TempDir,
        /// The data dirs of the temp root.
        dirs: DataDirs,
        settings: SettingsDb,
        work: Arc<WorkGraph>,
        limits: WorkLimits,
        spawner: WorkflowAgentSpawner,
        child: Child,
        type_id: String,
        /// This test's host claim, under the temp root's agent hosts folder.
        host: Arc<AgentHost>,
    }

    impl Stores {
        fn path(&self, name: &str) -> String {
            format!(
                "{}/{name}",
                self.dir.path().to_str().expect("a utf8 temp folder")
            )
        }
    }

    /// The type every test starts: `builder`, named `{type}-{n}`.
    fn builder_type() -> AgentTypeDeclaration {
        AgentTypeDeclaration {
            name: "builder".to_owned(),
            constitutions: Vec::new(),
            lagom_limit: "builder".to_owned(),
            profile: String::new(),
            prompt_parts: Vec::new(),
            skills: Vec::new(),
            naming_rule: "{type}-{n}".to_owned(),
            start_folder_rule: "a fresh folder".to_owned(),
            working_folder_rule: "a lent checkout".to_owned(),
            when_cut_off: WhenCutOff::Offer,
            fresh_or_kept: AgentTypeFreshOrKept::FollowBoard,
            model: String::new(),
        }
    }

    /// The configuration of a data root at `base`.
    fn cascade_at(base: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
        cascade.push(Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            base.to_owned(),
        ))));
        cascade
    }

    async fn stores() -> Stores {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().to_str().expect("a utf8 temp folder").to_owned();
        let cascade = cascade_at(&base);
        let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
        let work = WorkGraph::open(&dirs, &cascade).await.expect("open work");
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
            .await
            .expect("open settings");
        for (at, column) in (1000..).step_by(10).zip(["ready", "running"]) {
            settings
                .vocab_column_declare(column, at)
                .await
                .expect("column");
        }
        settings
            .setting_set(
                BOARD_QUEUE_KEY,
                &serde_json::to_value(quiet_queue()).expect("queue json"),
            )
            .await
            .expect("queue stored");
        let type_id = settings
            .agent_type_upsert(None, &builder_type().stated())
            .await
            .expect("a stored type")
            .id;
        let audit = hylla_audit::AuditDb::open(
            format!("{base}/audit.db").as_str(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit");
        let spawner = WorkflowAgentSpawner::new(
            HashMap::new(),
            SpawnEngine::new(2),
            audit,
            format!("{base}/runs"),
            BTreeMap::new(),
            GateProgram::new(GATE).expect("absolute"),
        );
        let host = Arc::new(
            AgentHost::claim(dirs.agent_hosts().path.as_std_path()).expect("a host claim"),
        );
        Stores {
            dir,
            dirs,
            settings,
            work: Arc::new(work),
            limits,
            spawner,
            child: Child::Answer,
            type_id,
            host,
        }
    }

    /// The shipped queue, declaring no event, so a duty write lands the row alone.
    fn quiet_queue() -> BoardQueue {
        let mut queue = shipped_board_queue().expect("the shipped queue");
        queue.triggers.clear();
        queue
    }

    /// Writes `body` as a `sh` script named `name` in the stores' folder, admitted by macOS before
    /// any timed start, and returns its path.
    fn script(stores: &Stores, name: &str, body: &str) -> String {
        let path = stores.path(name);
        hylla_test_support::warm_up::write_admitted_script(
            Path::new(&path),
            &format!("#!/bin/sh\n{body}"),
        );
        path
    }

    /// A prepared child stays alive until the test releases it or supervision
    /// forwards cancellation. No shell, heartbeat file or clock participates.
    #[derive(Clone)]
    enum Child {
        Answer,
        Fail,
        Missing,
        Held(CancelToken),
        UntilStopped(mpsc::UnboundedSender<(String, oneshot::Sender<()>)>),
        Deadline(CancelToken),
        Forbidden(Arc<AtomicBool>),
        Real,
    }

    impl Child {
        async fn run(
            self,
            prepared: PreparedAgentRun,
            token: CancelToken,
            notice: Option<oneshot::Sender<()>>,
        ) -> AgentRunEnd {
            match self {
                Self::Real => unreachable!("nightly takes the production path"),
                Self::Missing => return run_end(ChildFate::NeverSpawned),
                Self::Forbidden(ran) => {
                    ran.store(true, Ordering::SeqCst);
                    return run_end(ChildFate::NeverSpawned);
                }
                Self::Answer
                | Self::Fail
                | Self::Held(_)
                | Self::UntilStopped(_)
                | Self::Deadline(_) => {}
            }
            notice
                .expect("notice")
                .send(())
                .expect("supervisor listens");
            let failed = match self {
                Self::Held(release) => tokio::select! {
                    () = release.cancelled() => false,
                    () = token.cancelled() => true,
                },
                Self::UntilStopped(stop) => {
                    token.cancelled().await;
                    let audit_run_id = prepared.run_id().to_owned();
                    let (reap, reaped) = oneshot::channel();
                    stop.send((audit_run_id.clone(), reap))
                        .expect("child listens");
                    reaped.await.expect("child confirmed exit");
                    return AgentRunEnd {
                        result: Err(AgentSpawnError::FailedAudited {
                            detail: "agent run terminal disposition: cancelled".into(),
                            audit_run_id,
                        }),
                        fate: ChildFate::LeaderReaped,
                    };
                }
                Self::Deadline(clock) => {
                    clock.cancelled().await;
                    return AgentRunEnd {
                        result: Err(AgentSpawnError::FailedAudited {
                            detail: "timed_out".into(),
                            audit_run_id: "timed-out-child".into(),
                        }),
                        fate: ChildFate::LeaderReaped,
                    };
                }
                Self::Fail => true,
                _ => false,
            };
            let mut end = run_end(ChildFate::LeaderReaped);
            if failed {
                end.result = Err(AgentSpawnError::Failed("child stopped".into()));
            }
            end
        }
    }

    /// Script lines that start a background child appending a line to `beat` every 0.2 s for at
    /// most 15 s, then wait 15 s.
    fn heartbeat(beat: &str) -> String {
        format!(
            "sleep 15 & sleeper=$!\necho \"$sleeper\" > '{beat}.pid'\n\
             ( i=0; while [ \"$i\" -lt 75 ]; do echo beat >> '{beat}'; i=$((i+1)); sleep 0.2; \
             done ) &\nwait \"$sleeper\"\n"
        )
    }

    /// A route whose harness program is `program`, run as claude with a `timeout_ms` deadline.
    fn route(program: &str, timeout_ms: u64) -> AgentRoute {
        let profile = HarnessProfile {
            prefix: vec![program.to_owned()],
            cmd: "claude".to_owned(),
            headless_cmd: Vec::new(),
            args: Vec::new(),
            env: BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
            cwd: None,
            config_seed: ConfigSeed {
                config_dir: "/unused".into(),
                mcp_seed: json!({"mcpServers": {}}),
            },
            output_mode: OutputMode::ClaudeJson,
            timeout_ms,
            api: ApiConfig {
                auth_mode: AuthMode::None,
                key_env_var: String::new(),
                base_url: None,
            },
        };
        let deny = DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: Vec::new(),
            settings: serde_json::Map::new(),
            argv_allow: vec![program.to_owned(), "claude".to_owned()],
            config_allow: Vec::new(),
        };
        AgentRoute {
            kind: HarnessKind::Claude,
            profile,
            task_text: "Say done.".to_owned(),
            model: "m".to_owned(),
            agent_id: "agent-start-test".to_owned(),
            base_policy: serde_json::from_value(json!({
                "default_presence": "drop",
                "tools": { "hylla_enrichment_context": { "presence": "keep" } }
            }))
            .expect("policy"),
            deny_tools: deny.into(),
            pin_tools: vec![ToolDef::new(
                TOOL,
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "artifact_id": {"type": "string"},
                        "branch": {"type": "string"},
                        "version_pin": {"type": "string"}
                    },
                    "required": ["artifact_id", "branch", "version_pin"]
                }),
            )],
            upstream: UpstreamCommand {
                command: "unused".to_owned(),
                args: Vec::new(),
                env: Vec::new(),
            },
            bind_gdd_identity: false,
            card_id: None,
            node: None,
            effort: None,
            credentials: SpawnCredentials::None,
            extra_seed_files: vec![ExtraSeedFile {
                dest: hylla_agent_skill::SkillHarness::Claude.rundir_dest().into(),
                bytes: b"# protocol\n".to_vec(),
            }],
        }
    }

    /// A request with the authority a workflow path gives it.
    fn request() -> AgentSpawnRequest {
        AgentSpawnRequest {
            run_id: "run-1".to_owned(),
            step_key: "start".to_owned(),
            agent_type: "builder".to_owned(),
            name: None,
            target: None,
            branch: "main".to_owned(),
            snapshot: 5,
            authority: SpawnAuthority {
                workflow_id: "wf".to_owned(),
                artifact_id: "github.com/me/foo".to_owned(),
            },
            prompt: None,
            inputs: json!({}),
            for_each: None,
        }
    }

    /// Starts `route` as an agent of `type_id`, its end written as `queue` under `lock`, under a
    /// cancel token of its own.
    async fn start(
        stores: &Stores,
        route: AgentRoute,
        type_id: &str,
        lock: Lock,
    ) -> Result<AgentHandle, AgentStartError> {
        start_under(stores, route, type_id, lock, CancelToken::new()).await
    }

    /// Starts `route` as [`start`] does, under the caller's `cancel`, admitting every name.
    async fn start_under(
        stores: &Stores,
        route: AgentRoute,
        type_id: &str,
        lock: Lock,
        cancel: CancelToken,
    ) -> Result<AgentHandle, AgentStartError> {
        let admission = admit_sync(admit_all);
        start_admitted(stores, route, type_id, lock, cancel, admission).await
    }

    /// Starts `route` as [`start_under`] does, its names admitted by `admission`.
    async fn start_admitted(
        stores: &Stores,
        route: AgentRoute,
        type_id: &str,
        lock: Lock,
        cancel: CancelToken,
        admission: AdmissionRead,
    ) -> Result<AgentHandle, AgentStartError> {
        start_with(stores, route, type_id, cancel, mark_board(lock), admission).await
    }

    /// The board-marking end, written as `queue` under `lock`, the developer not told.
    fn mark_board(lock: Lock) -> EndMode<Lock> {
        EndMode::MarkBoard {
            lock,
            writer: Author::new("queue").expect("writer"),
            also_developer: false,
        }
    }

    /// Starts `route` as an agent of `type_id`, its end written as `mode` says, under the
    /// caller's `cancel`, its names admitted by `admission`.
    async fn start_with(
        stores: &Stores,
        route: AgentRoute,
        type_id: &str,
        cancel: CancelToken,
        mode: EndMode<Lock>,
        admission: AdmissionRead,
    ) -> Result<AgentHandle, AgentStartError> {
        let end: EndTerms<Lock, Clock> = EndTerms {
            clock: end_clock,
            mode,
        };
        let start = AgentStart {
            settings: stores.settings.clone(),
            work: Arc::clone(&stores.work),
            route,
            request: request(),
            type_id: type_id.to_owned(),
            started_at: started_at(),
            end,
            cancel,
            admission,
            host: Arc::clone(&stores.host),
        };
        let child = stores.child.clone();
        if matches!(child, Child::Real) {
            return start_agent(&stores.spawner, start).await;
        }
        start_agent_with(&stores.spawner, start, move |prepared, token, notice| {
            child.run(prepared, token, notice)
        })
        .await
    }

    async fn record(stores: &Stores, short_id: &ShortId) -> AgentRecord {
        stores
            .settings
            .agent_record_get(short_id)
            .await
            .expect("read the record")
            .expect("a record")
    }

    async fn records(stores: &Stores) -> Vec<AgentRecord> {
        stores
            .settings
            .agent_record_list(None)
            .await
            .expect("list the records")
            .items
    }

    /// The held child cannot finish before the test releases it. Yield between reads.
    async fn until_living(stores: &Stores, short_id: &ShortId) -> AgentRecord {
        tokio::time::timeout(Duration::from_secs(20), wait_for_living(stores, short_id))
            .await
            .expect("the record never became living")
    }

    async fn wait_for_living(stores: &Stores, short_id: &ShortId) -> AgentRecord {
        loop {
            let found = record(stores, short_id).await;
            if found.state == AgentState::Living {
                return found;
            }
            assert_eq!(
                found.state,
                AgentState::Starting,
                "unexpected state: {found:?}"
            );
            tokio::task::yield_now().await;
        }
    }

    /// How many lines `path` holds; none when it does not exist.
    fn lines_in(path: &str) -> usize {
        match std::fs::read_to_string(path) {
            Ok(text) => text.lines().count(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => panic!("read {path}: {e}"),
        }
    }

    /// Poll the nightly child’s heartbeat file every 50 ms until it holds a line.
    async fn until_beating(path: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while lines_in(path) == 0 {
            assert!(Instant::now() < deadline, "the heartbeat never started");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Check the heartbeat writer and the separate sleeper: a quiet file alone cannot see the
    /// sleeper.
    async fn assert_quiet(path: &str) {
        let first = lines_in(path);
        assert!(first > 0, "control: the background child beat");
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(lines_in(path), first, "a process outlived the agent's end");
        let pid: u32 = std::fs::read_to_string(format!("{path}.pid"))
            .expect("fixture recorded the sleeper before its first beat")
            .trim()
            .parse()
            .expect("numeric sleeper pid");
        let lookup = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "pid="])
            .output()
            .expect("look up the fixture sleeper");
        assert!(
            lookup.status.code() == Some(1) && lookup.stdout.is_empty() && lookup.stderr.is_empty(),
            "sleeper {pid} still exists or its lookup failed: {lookup:?}"
        );
    }

    /// The run trees left under the spawner's base.
    fn run_trees(stores: &Stores) -> usize {
        match std::fs::read_dir(stores.path("runs/runs")) {
            Ok(entries) => entries.count(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => panic!("read the run trees: {e}"),
        }
    }

    /// Yield until the supervisor has let go of the work graph: its task has
    /// ended, so nothing still writes the stores the test is about to remove.
    async fn until_supervisor_gone(stores: &Stores) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while Arc::strong_count(&stores.work) > 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the supervisor never ended");
    }

    /// The record reads living while the child runs, and ended once it is gone; it names the
    /// caller's host claim by id and lock identity. Fails when the start saves no record,
    /// marks it living only at the end, or saves it without its host.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_record_is_living_while_the_child_runs() {
        let mut stores = stores().await;
        let release = CancelToken::new();
        stores.child = Child::Held(release.clone());
        let program = stores.path("agent.sh");
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        let living = until_living(&stores, &id).await;
        assert!(living.holds_name, "{living:?}");
        assert_eq!(living.agent.name, handle.name());
        assert_eq!(living.agent.host, stores.host.mark());
        assert!(living.agent.host.is_some() || !cfg!(unix), "{living:?}");

        release.cancel();
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.fault.is_none(), "{:?}", report.fault);
        let ended = report.ended.expect("the end ran").expect("ended");
        assert_eq!(ended.record.state, AgentState::Ended);
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    /// A clean exit ends the record at the caller's end time and frees the name. Fails when
    /// nothing calls the end step.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_clean_exit_ends_the_record_and_frees_the_name() {
        let stores = stores().await;
        let program = stores.path("agent.sh");
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
            .await
            .expect("started");
        let (id, name) = (handle.short_id().clone(), handle.name().to_owned());
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        let outcome = report.result.expect("the agent answered");
        assert_eq!(outcome.output, json!("done"));
        let ended = report.ended.expect("the end ran").expect("ended");
        assert_eq!(ended.record.agent.short_id, id);
        assert_eq!(ended.record_end, RecordEnd::EndedNow);
        let marks = ended.marks.as_ref().expect("the board step passed");
        assert!(!marks.held_again, "{marks:?}");

        let stored = record(&stores, &id).await;
        assert_eq!(stored.state, AgentState::Ended);
        assert_eq!(stored.ended_at, Some(OffsetDateTime::from(end_clock())));
        assert_eq!(stored.agent.started_at, OffsetDateTime::from(started_at()));
        let holder = stores
            .settings
            .agent_record_holding_name(&name)
            .await
            .expect("read the holder");
        assert_eq!(holder, None, "the name is free");
    }

    /// A failing exit ends the record too. Fails when only a successful run is ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failing_exit_ends_the_record() {
        let mut stores = stores().await;
        stores.child = Child::Fail;
        let program = stores.path("agent.sh");
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.result.is_err(), "a failing exit is no success");
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    /// The harness owns the timer. When it reports a reaped timeout, the
    /// supervisor must keep the failure and end the living record.
    #[tokio::test]
    async fn a_reaped_deadline_ends_the_living_record() {
        let mut stores = stores().await;
        let deadline = CancelToken::new();
        stores.child = Child::Deadline(deadline.clone());
        let handle = start(
            &stores,
            route(&stores.path("agent.sh"), 1_500),
            &stores.type_id,
            all_free,
        )
        .await
        .expect("started");
        let id = handle.short_id().clone();
        until_living(&stores, &id).await;
        deadline.cancel();
        let report = handle.finished().await.expect("a report");
        assert!(
            matches!(report.result, Err(AgentSpawnError::FailedAudited { detail, audit_run_id }) if detail == "timed_out" && audit_run_id == "timed-out-child")
        );
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    #[tokio::test]
    async fn a_handle_stop_ends_the_living_record() {
        let mut stores = stores().await;
        stores.child = Child::Held(CancelToken::new());
        let handle = start(
            &stores,
            route(&stores.path("agent.sh"), 30_000),
            &stores.type_id,
            all_free,
        )
        .await
        .expect("started");
        let id = handle.short_id().clone();
        until_living(&stores, &id).await;
        handle.stop();
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.result.is_err());
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    /// The route's deadline ends the agent, its background child too, and the record is ended,
    /// well before the script's own 15 s end. Fails when nothing ends the run at its deadline, or
    /// a process outlives the end.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_deadline_ends_the_agent_and_leaves_no_process() {
        let mut stores = stores().await;
        stores.child = Child::Real;
        let beat = stores.path("heartbeat");
        let program = script(&stores, "agent.sh", &heartbeat(&beat));
        let begun = Instant::now();
        let handle = start(&stores, route(&program, 1_500), &stores.type_id, all_free)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        let report = handle.finished().await.expect("a report");
        let took = begun.elapsed();
        let beats = lines_in(&beat);
        assert!(
            took < Duration::from_secs(8),
            "the run outlived its deadline: {took:?}"
        );
        assert!(
            beats < 50,
            "the heartbeat ran on to its own end: {beats} lines"
        );
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.result.is_err(), "a deadline is no success");
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
        assert_quiet(&beat).await;
    }

    /// A stop through the handle ends the agent within seconds, its background child too, and
    /// the record is ended. Fails when the stop does not reach the run.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stop_through_the_handle_ends_the_agent_and_leaves_no_process() {
        let mut stores = stores().await;
        stores.child = Child::Real;
        let beat = stores.path("heartbeat");
        let program = script(&stores, "agent.sh", &heartbeat(&beat));
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        until_beating(&beat).await;
        handle.stop();
        let stopped = Instant::now();
        let report = handle.finished().await.expect("a report");
        let took = stopped.elapsed();
        assert!(
            took < Duration::from_secs(5),
            "the stop did not end the run: {took:?}"
        );
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.result.is_err(), "a stopped run is no success");
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
        assert_quiet(&beat).await;
    }

    #[tokio::test]
    async fn the_callers_cancel_ends_the_agent() {
        check_child_stop(|handle, cancel| {
            cancel.cancel();
            handle.finished()
        })
        .await;
    }

    #[tokio::test]
    async fn a_dropped_handle_stops_the_agent_and_ends_the_record() {
        check_child_stop(|mut handle, _| {
            // Keep the supervisor's reply without keeping the stop guard alive.
            let report = std::mem::replace(&mut handle.report, oneshot::channel().1);
            drop(handle);
            async move { report.await.map_err(|_| SupervisorLost) }
        })
        .await;
    }

    /// A stop request is not an exit. Hold the child alive until it confirms the
    /// stop, then check that the supervisor passes on that run's cancellation.
    async fn check_child_stop<F>(stop_run: impl FnOnce(AgentHandle, CancelToken) -> F)
    where
        F: Future<Output = Result<AgentRunReport, SupervisorLost>>,
    {
        let mut stores = stores().await;
        let (stop, mut child) = mpsc::unbounded_channel();
        stores.child = Child::UntilStopped(stop);
        let cancel = CancelToken::new();
        let handle = start_under(
            &stores,
            route(&stores.path("agent.sh"), 30_000),
            &stores.type_id,
            all_free,
            cancel.clone(),
        )
        .await
        .expect("started");
        let id = handle.short_id().clone();
        // No clock here: nextest's slow limit flags a stalled stop or exit.
        wait_for_living(&stores, &id).await;
        assert!(matches!(
            child.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        let finished = stop_run(handle, cancel);
        let (run_id, reap) = child.recv().await.expect("child received a stop");
        assert_eq!(record(&stores, &id).await.state, AgentState::Living);
        reap.send(()).expect("supervisor waited for exit");
        let report = finished.await.expect("supervisor reported the exit");
        // The stand-in supplies fate and result; we check the supervisor forwards both.
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(
            matches!(report.result, Err(AgentSpawnError::FailedAudited { detail, audit_run_id })
            if detail == "agent run terminal disposition: cancelled" && audit_run_id == run_id)
        );
        assert!(report.fault.is_none(), "{:?}", report.fault);
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    /// An unknown type is refused before any process: the child never ran, no record and no
    /// short id exist, and the prepared tree is gone. Fails when the type is read after the
    /// spawn.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unknown_type_is_refused_before_any_process() {
        let mut stores = stores().await;
        let ran = Arc::new(AtomicBool::new(false));
        stores.child = Child::Forbidden(Arc::clone(&ran));
        let program = stores.path("agent.sh");
        let refused = start(&stores, route(&program, 30_000), "no-such-type", all_free)
            .await
            .expect_err("an unknown type is refused");
        assert!(
            matches!(
                &refused,
                AgentStartError::UnknownAgentType { type_id } if type_id == "no-such-type"
            ),
            "{refused:?}"
        );
        assert!(!ran.load(Ordering::SeqCst), "the program ran");
        assert!(records(&stores).await.is_empty());
        let given = stores
            .settings
            .agent_short_ids_given()
            .await
            .expect("read the given ids");
        assert!(given.is_empty(), "{given:?}");
        assert_eq!(
            run_trees(&stores),
            0,
            "the prepared tree outlived the refusal"
        );
    }

    /// A program that cannot start leaves no record. Fails when a start that never spawned is
    /// kept.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_program_that_cannot_start_leaves_no_record() {
        let mut stores = stores().await;
        stores.child = Child::Missing;
        let missing = stores.path("no-such-program");
        let handle = start(&stores, route(&missing, 30_000), &stores.type_id, all_free)
            .await
            .expect("the program is looked for only at the spawn");
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::NeverSpawned);
        assert!(report.result.is_err());
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.ended.is_none());
        assert!(records(&stores).await.is_empty());
    }

    /// Two starts on one base get two start folders, each the run's own workspace under the
    /// base. Fails when the record names the base instead of the run's tree.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_starts_on_one_base_get_two_start_folders() {
        let stores = stores().await;
        let program = stores.path("agent.sh");
        let mut ids = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..2 {
            let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
                .await
                .expect("started");
            ids.push(handle.short_id().clone());
            handles.push(handle);
        }
        assert_ne!(ids[0], ids[1]);
        for handle in handles {
            let report = handle.finished().await.expect("a report");
            report.ended.expect("the end ran").expect("ended");
        }
        let runs = stores.path("runs");
        let canonical = std::fs::canonicalize(&runs).expect("the run base");
        let mut folders = Vec::new();
        for id in &ids {
            let stored = record(&stores, id).await;
            assert!(stored.agent.hylla_made_start_folder, "{stored:?}");
            let folder = stored.agent.start_folder.as_std_path();
            assert!(
                folder.starts_with(&runs) || folder.starts_with(&canonical),
                "{stored:?}"
            );
            folders.push(stored.agent.start_folder);
        }
        assert_ne!(folders[0], folders[1]);
    }

    /// A name held again is passed on whole: the record is ended and the marks say to call
    /// again. Fails when the supervisor swallows the end step's answer.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_name_held_again_is_passed_on() {
        let stores = stores().await;
        let program = stores.path("agent.sh");
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_held)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        let report = handle.finished().await.expect("a report");
        let ended = report.ended.expect("the end ran").expect("ended");
        let marks = ended.marks.as_ref().expect("the board step passed");
        assert!(marks.held_again, "{marks:?}");
        assert!(marks.cards.is_empty(), "{marks:?}");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    /// Four starts of one type begun together all start, with four names and four short ids,
    /// and all four records end. Each child waits for the same release, so every name is held
    /// while the others are drawn. It fails without the redraw only when two starts read before
    /// either saves, which the timing does not force; the seam tests below hold the sure red.
    #[tokio::test(flavor = "multi_thread")]
    async fn four_starts_of_one_type_begun_together_all_start() {
        let mut stores = stores().await;
        let release = CancelToken::new();
        stores.child = Child::Held(release.clone());
        let program = stores.path("agent.sh");
        let begin = || start(&stores, route(&program, 30_000), &stores.type_id, all_free);
        let (a, b, c, d) = tokio::join!(begin(), begin(), begin(), begin());
        let handles = [a, b, c, d].map(|started| started.expect("started"));
        let names: BTreeSet<String> = handles.iter().map(|h| h.name().to_owned()).collect();
        let ids: BTreeSet<ShortId> = handles.iter().map(|h| h.short_id().clone()).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert_eq!(ids.len(), 4, "{ids:?}");

        release.cancel();
        for handle in handles {
            let id = handle.short_id().clone();
            let report = tokio::time::timeout(Duration::from_secs(20), handle.finished())
                .await
                .expect("the run never ended")
                .expect("a report");
            report.ended.expect("the end ran").expect("ended");
            assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
        }
    }

    /// The name the first start of the stored type draws.
    const DRAWN: &str = "builder-1";

    /// A card in Ready whose one duty waits, assigned by name to `assignee`, as a session that
    /// was started by hand and held that name would hold it.
    async fn card_with_duty(stores: &Stores, assignee: &str) -> WorkNode {
        let columns = DeclaredColumns::new(["ready", "running"]).expect("columns");
        let card = stores
            .work
            .create_card(
                NewCard {
                    key: "earlier".to_owned(),
                    author: Author::new("orch").expect("author"),
                    title: "Title of earlier".to_owned(),
                    column: "ready".to_owned(),
                    body: "Body of earlier".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        let queue = quiet_queue();
        let waiting = queue
            .states
            .iter()
            .find(|s| s.means == QueueStateMeans::Waiting)
            .expect("declared")
            .name
            .clone();
        let (sight, names) = (
            Sight::new(Reader::Agent, BTreeSet::new()),
            BoardNames::default(),
        );
        let board_columns = BoardColumns::new(["ready", "running"], &BTreeSet::new());
        let settled = shipped_board_settled().expect("the seed");
        stores
            .work
            .assignment_set(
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
                    columns: &board_columns,
                    settled: &settled,
                },
                &[assignee.to_owned()],
                &stores.limits,
            )
            .await
            .expect("assigned");
        card
    }

    /// The card's one duty as it stands, its version and its marks with it.
    async fn duty_on(stores: &Stores, card: &WorkNode) -> Assignment {
        stores
            .work
            .assignment(&card.id, None)
            .await
            .expect("read the duty")
            .expect("a duty")
    }

    /// Every comment on the board, in id order.
    async fn comments(stores: &Stores) -> Vec<NodeId> {
        stores
            .work
            .head()
            .await
            .expect("head")
            .ids_of(WorkNodeKind::Comment)
    }

    /// Every comment on `card` saying [`DRAWN`] ended.
    async fn notices_on(stores: &Stores, card: &WorkNode) -> Vec<WorkNode> {
        let head = stores.work.head().await.expect("head");
        head.sources_into(&card.id, WorkEdgeKind::On)
            .iter()
            .map(|id| head.node(id).expect("node"))
            .filter(|node| {
                node.kind == WorkNodeKind::Comment
                    && node.body.starts_with(&format!("{DRAWN} has ended"))
            })
            .collect()
    }

    /// The board's latest write.
    async fn high_water(stores: &Stores) -> Snapshot {
        stores.work.high_water().await.expect("high water")
    }

    /// A recorded agent draws the name an earlier hand-started session let go, while that
    /// session's duty is still assigned to the name. With the record-only end the agent's end
    /// ends its record and frees the name, and leaves the board as it was: the duty with its
    /// version and marks, every comment, and the board's latest write. Fails without the mode
    /// when the end marks the earlier duty by name: the duty's version and mark change, a notice
    /// is written, and the board moves.
    #[tokio::test(flavor = "multi_thread")]
    async fn record_only_leaves_an_earlier_holders_duty_of_the_same_name_untouched() {
        let stores = stores().await;
        let card = card_with_duty(&stores, DRAWN).await;
        let duty = duty_on(&stores, &card).await;
        assert_eq!(duty.record.holder_ended, None, "control: not marked yet");
        let (water, before) = (high_water(&stores).await, comments(&stores).await);
        let program = stores.path("agent.sh");
        let handle = start_with(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            CancelToken::new(),
            EndMode::RecordOnly,
            admit_sync(admit_all),
        )
        .await
        .expect("started");
        assert_eq!(
            handle.name(),
            DRAWN,
            "control: the agent drew the earlier name"
        );
        let id = handle.short_id().clone();
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.fault.is_none(), "{:?}", report.fault);
        let ended = report.ended.expect("the end ran").expect("ended");
        assert_eq!(ended.record_end, RecordEnd::EndedNow);
        assert_eq!(
            ended.marks.as_ref().ok(),
            Some(&EndedMarks::default()),
            "{:?}",
            ended.marks
        );

        assert_eq!(
            duty_on(&stores, &card).await,
            duty,
            "the earlier duty was written"
        );
        assert_eq!(comments(&stores).await, before, "a comment was written");
        assert_eq!(high_water(&stores).await, water, "the board was written");
        let stored = record(&stores, &id).await;
        assert_eq!(stored.state, AgentState::Ended);
        assert_eq!(stored.ended_at, Some(OffsetDateTime::from(end_clock())));
        assert!(!stored.holds_name, "{stored:?}");
        let holder = stores
            .settings
            .agent_record_holding_name(DRAWN)
            .await
            .expect("read the holder");
        assert_eq!(holder, None, "the name is free");
        until_supervisor_gone(&stores).await;
    }

    /// Control: the same set-up with the board-marking end marks the earlier session's duty by
    /// name, under this agent's short id, and tells its card. Fails when the board-marking end
    /// stops marking duties.
    #[tokio::test(flavor = "multi_thread")]
    async fn mark_board_still_marks_a_duty_of_the_same_name() {
        let stores = stores().await;
        let card = card_with_duty(&stores, DRAWN).await;
        let water = high_water(&stores).await;
        let program = stores.path("agent.sh");
        let handle = start_with(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            CancelToken::new(),
            mark_board(all_free),
            admit_sync(admit_all),
        )
        .await
        .expect("started");
        assert_eq!(
            handle.name(),
            DRAWN,
            "control: the agent drew the earlier name"
        );
        let id = handle.short_id().clone();
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        let ended = report.ended.expect("the end ran").expect("ended");
        let marks = ended.marks.as_ref().expect("the board step passed");
        assert_eq!(marks.cards.len(), 1, "{marks:?}");

        let mark = duty_on(&stores, &card)
            .await
            .record
            .holder_ended
            .expect("marked");
        assert_eq!(mark.name, DRAWN);
        assert_eq!(mark.ending, id.as_str());
        assert_eq!(notices_on(&stores, &card).await.len(), 1);
        assert_ne!(
            high_water(&stores).await,
            water,
            "the board was not written"
        );
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
        until_supervisor_gone(&stores).await;
    }

    /// The real stores' book, its end written as `mode` says.
    fn stored_book(stores: &Stores, mode: EndMode<Lock>) -> StoredBook<Lock, Clock> {
        StoredBook {
            settings: stores.settings.clone(),
            work: Arc::clone(&stores.work),
            end: EndTerms {
                clock: end_clock,
                mode,
            },
            _host: Arc::clone(&stores.host),
        }
    }

    /// Saves a starting record named [`DRAWN`] under [`fake_id`] in the real stores.
    async fn save_drawn(stores: &Stores) {
        let agent = NewAgentRecord {
            short_id: fake_id(),
            name: DRAWN.to_owned(),
            type_id: stores.type_id.clone(),
            terminal: None,
            start_folder: stores.path("runs/run/workspace").into(),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: started_at().into(),
            host: None,
        };
        stores
            .settings
            .agent_record_save(&agent)
            .await
            .expect("saved");
    }

    /// Both modes, so a test can show the record-only end acts as the board-marking one.
    fn both_modes() -> [(&'static str, EndMode<Lock>); 2] {
        [
            ("record only", EndMode::RecordOnly),
            ("mark board", mark_board(all_free)),
        ]
    }

    /// At an unconfirmed fate the end does not run in either mode: the record stays living and
    /// holds its name, and the board is not written. A control: the mode is read only inside
    /// the end, so this guards that the fate table still keeps the end from running.
    #[tokio::test]
    async fn record_only_leaves_an_unconfirmed_end_as_today() {
        for (label, mode) in both_modes() {
            let stores = stores().await;
            let card = card_with_duty(&stores, DRAWN).await;
            let (duty, water) = (duty_on(&stores, &card).await, high_water(&stores).await);
            save_drawn(&stores).await;
            let book = stored_book(&stores, mode);
            let handle = launch(
                book,
                fake_id(),
                DRAWN.to_owned(),
                CancelToken::new(),
                |_, notice| async move {
                    notice
                        .expect("a notice")
                        .send(())
                        .expect("the notice is heard");
                    run_end(ChildFate::Unconfirmed)
                },
            );
            let report = handle.finished().await.expect("a report");
            assert_eq!(report.fate, ChildFate::Unconfirmed, "{label}");
            assert!(report.fault.is_none(), "{label}: {:?}", report.fault);
            assert!(report.ended.is_none(), "{label}: the end ran");
            let stored = record(&stores, &fake_id()).await;
            assert_eq!(stored.state, AgentState::Living, "{label}");
            assert!(stored.holds_name, "{label}: {stored:?}");
            assert_eq!(duty_on(&stores, &card).await, duty, "{label}");
            assert_eq!(high_water(&stores).await, water, "{label}");
            until_supervisor_gone(&stores).await;
        }
    }

    /// The supervisor holds the host claim while its run goes on: with the caller's own handle
    /// to the claim dropped, a lost pass in this process still finds the host alive and marks
    /// nothing, and the claim goes only once the supervisor has ended. Fails when `launch`
    /// lets the book go before the supervisor ends. That `start_agent` puts its own claim in
    /// the book is held by the book's field, not by this test.
    #[tokio::test]
    async fn the_supervisor_keeps_the_host_claim_while_the_run_goes_on() {
        let stores = stores().await;
        let hosts = stores.dirs.agent_hosts().path.into_std_path_buf();
        let host = Arc::new(AgentHost::claim(&hosts).expect("claim"));
        let agent = NewAgentRecord {
            short_id: fake_id(),
            name: DRAWN.to_owned(),
            type_id: stores.type_id.clone(),
            terminal: None,
            start_folder: stores.path("runs/run/workspace").into(),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: started_at().into(),
            host: host.mark(),
        };
        stores
            .settings
            .agent_record_save(&agent)
            .await
            .expect("saved");
        let book = StoredBook {
            settings: stores.settings.clone(),
            work: Arc::clone(&stores.work),
            end: EndTerms {
                clock: end_clock,
                mode: EndMode::<Lock>::RecordOnly,
            },
            _host: Arc::clone(&host),
        };
        let (release, released) = oneshot::channel::<()>();
        let handle = launch(
            book,
            fake_id(),
            DRAWN.to_owned(),
            CancelToken::new(),
            |_, notice| async move {
                notice
                    .expect("a notice")
                    .send(())
                    .expect("the notice is heard");
                // WHY ignored: a dropped sender lets the run end as a sent one does.
                let _ = released.await;
                run_end(ChildFate::Unconfirmed)
            },
        );
        let claim = Arc::downgrade(&host);
        drop(host);
        assert!(claim.upgrade().is_some(), "the supervisor holds the claim");
        let pass = stores
            .settings
            .agent_records_lost_pass(&hosts, None)
            .await
            .expect("pass");
        assert!(pass.marked_lost.is_empty(), "{pass}");
        assert_ne!(record(&stores, &fake_id()).await.state, AgentState::Lost);

        release.send(()).expect("the run waits");
        handle.finished().await.expect("a report");
        until_supervisor_gone(&stores).await;
        assert!(
            claim.upgrade().is_none(),
            "the claim outlived the supervisor"
        );
    }

    /// A start that never spawned has its record removed in either mode, and the board is not
    /// written. A control: the mode is read only inside the end, so this guards that the fate
    /// table still removes a failed start.
    #[tokio::test]
    async fn record_only_removes_a_start_that_never_spawned_as_today() {
        for (label, mode) in both_modes() {
            let stores = stores().await;
            let card = card_with_duty(&stores, DRAWN).await;
            let (duty, water) = (duty_on(&stores, &card).await, high_water(&stores).await);
            save_drawn(&stores).await;
            let book = stored_book(&stores, mode);
            let handle = launch(
                book,
                fake_id(),
                DRAWN.to_owned(),
                CancelToken::new(),
                |_, notice| {
                    drop(notice);
                    std::future::ready(run_end(ChildFate::NeverSpawned))
                },
            );
            let report = handle.finished().await.expect("a report");
            assert_eq!(report.fate, ChildFate::NeverSpawned, "{label}");
            assert!(report.fault.is_none(), "{label}: {:?}", report.fault);
            assert!(report.ended.is_none(), "{label}: the end ran");
            assert!(
                records(&stores).await.is_empty(),
                "{label}: the start was kept"
            );
            assert_eq!(duty_on(&stores, &card).await, duty, "{label}");
            assert_eq!(high_water(&stores).await, water, "{label}");
            until_supervisor_gone(&stores).await;
        }
    }

    /// What the stand-in book was asked.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Living,
        Removed,
        Ended,
        BoardAgain,
    }

    /// A stand-in for the stores: it logs each call, tells the test of it, keeps the record's
    /// state and every short id it was asked to remove, fails the first living write or the
    /// first removal when asked to, and fails the end's board step as many times as
    /// `board_fails` says. Each failure names its attempt.
    #[derive(Clone)]
    struct FakeBook {
        calls: Arc<Mutex<Vec<Call>>>,
        removed: Arc<Mutex<Vec<ShortId>>>,
        state: Arc<Mutex<Option<AgentState>>>,
        fail_living: Arc<AtomicBool>,
        fail_remove: Arc<AtomicBool>,
        board_fails: Arc<AtomicUsize>,
        board_attempts: Arc<AtomicUsize>,
        told: mpsc::UnboundedSender<Call>,
    }

    impl FakeBook {
        /// A book holding a starting record, and the receiver of its calls.
        fn new(fail_living: bool) -> (Self, mpsc::UnboundedReceiver<Call>) {
            let (told, hear) = mpsc::unbounded_channel();
            let book = Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                removed: Arc::new(Mutex::new(Vec::new())),
                state: Arc::new(Mutex::new(Some(AgentState::Starting))),
                fail_living: Arc::new(AtomicBool::new(fail_living)),
                fail_remove: Arc::new(AtomicBool::new(false)),
                board_fails: Arc::new(AtomicUsize::new(0)),
                board_attempts: Arc::new(AtomicUsize::new(0)),
                told,
            };
            (book, hear)
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("calls").clone()
        }

        /// The short ids the book was asked to remove, in order.
        fn removed_ids(&self) -> Vec<ShortId> {
            self.removed.lock().expect("removed").clone()
        }

        /// The record's state; `None` once removed.
        fn state(&self) -> Option<AgentState> {
            *self.state.lock().expect("state")
        }

        fn log(&self, call: Call) {
            self.calls.lock().expect("calls").push(call);
            // WHY: a test that does not listen has dropped its receiver on purpose.
            let _ = self.told.send(call);
        }

        fn set(&self, state: Option<AgentState>) {
            *self.state.lock().expect("state") = state;
        }

        /// One board attempt: it fails while `board_fails` is above zero, naming its attempt.
        fn board_attempt(&self) -> Result<EndedMarks, BoardStepError> {
            let attempt = self.board_attempts.fetch_add(1, Ordering::SeqCst) + 1;
            let fails = self
                .board_fails
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
            if fails {
                let why = format!("the stand-in queue does not read, attempt {attempt}");
                Err(BoardStepError::Queue(SettingsError::CorruptRow(why)))
            } else {
                Ok(EndedMarks::default())
            }
        }

        fn board_attempts(&self) -> usize {
            self.board_attempts.load(Ordering::SeqCst)
        }
    }

    impl AgentBook for FakeBook {
        fn mark_living(
            &self,
            short_id: &ShortId,
        ) -> impl Future<Output = Result<(), SettingsError>> + Send {
            self.log(Call::Living);
            let result = if self.fail_living.swap(false, Ordering::SeqCst) {
                Err(SettingsError::AgentRecordNotFound {
                    short_id: short_id.as_str().to_owned(),
                })
            } else {
                self.set(Some(AgentState::Living));
                Ok(())
            };
            std::future::ready(result)
        }

        fn remove_failed_start(
            &self,
            short_id: &ShortId,
        ) -> impl Future<Output = Result<(), SettingsError>> + Send {
            self.log(Call::Removed);
            self.removed.lock().expect("removed").push(short_id.clone());
            let result = if self.fail_remove.swap(false, Ordering::SeqCst) {
                Err(SettingsError::AgentRecordNotFound {
                    short_id: short_id.as_str().to_owned(),
                })
            } else {
                self.set(None);
                Ok(())
            };
            std::future::ready(result)
        }

        fn has_ended(
            &self,
            short_id: &ShortId,
        ) -> impl Future<Output = Result<AgentEnded, AgentEndError>> + Send {
            self.log(Call::Ended);
            let record_end = if self.state() == Some(AgentState::Ended) {
                RecordEnd::WasEnded
            } else {
                RecordEnd::EndedNow
            };
            self.set(Some(AgentState::Ended));
            let marks = self.board_attempt();
            std::future::ready(Ok(AgentEnded {
                record: ended_record(short_id),
                record_end,
                marks,
            }))
        }

        fn board_step_again(
            &self,
            _ended: &AgentEnded,
        ) -> impl Future<Output = Result<EndedMarks, BoardStepError>> + Send {
            self.log(Call::BoardAgain);
            std::future::ready(self.board_attempt())
        }

        async fn board_retry_wait(&self) {}
    }

    fn ended_record(short_id: &ShortId) -> AgentRecord {
        AgentRecord {
            agent: NewAgentRecord {
                short_id: short_id.clone(),
                name: "builder-1".to_owned(),
                type_id: "type".to_owned(),
                terminal: None,
                start_folder: "/runs/run/workspace".into(),
                hylla_made_start_folder: true,
                working_folder: None,
                started_at: OffsetDateTime::UNIX_EPOCH,
                host: None,
            },
            state: AgentState::Ended,
            ended_at: Some(OffsetDateTime::UNIX_EPOCH),
            holds_name: false,
            exit: hylla_settings::AgentExit::Unknown,
        }
    }

    fn fake_id() -> ShortId {
        ShortId::parse("abcdef").expect("a short id")
    }

    /// Launches `run` under `book`, as the supervisor of the agent `builder-1`, under a cancel
    /// token of its own.
    fn launch_fake<R, F>(book: &FakeBook, run: R) -> AgentHandle
    where
        R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> F + Send + 'static,
        F: Future<Output = AgentRunEnd> + Send + 'static,
    {
        launch_fake_under(book, CancelToken::new(), run)
    }

    /// Launches `run` as [`launch_fake`] does, under the caller's `cancel`.
    fn launch_fake_under<R, F>(book: &FakeBook, cancel: CancelToken, run: R) -> AgentHandle
    where
        R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> F + Send + 'static,
        F: Future<Output = AgentRunEnd> + Send + 'static,
    {
        launch(book.clone(), fake_id(), "builder-1".to_owned(), cancel, run)
    }

    /// The next call the book is told of, waited for at most 5 s so a supervisor that never
    /// writes fails the test by name.
    async fn next_call(told: &mut mpsc::UnboundedReceiver<Call>) -> Option<Call> {
        tokio::time::timeout(Duration::from_secs(5), told.recv())
            .await
            .expect("the living write was never made while the run was pending")
    }

    /// The end a fake run returns at `fate`.
    fn run_end(fate: ChildFate) -> AgentRunEnd {
        let result = match fate {
            ChildFate::LeaderReaped => Ok(AgentOutcome {
                output: json!("done"),
                audit_run_id: None,
            }),
            _ => Err(AgentSpawnError::Spawn("no answer".to_owned())),
        };
        AgentRunEnd { result, fate }
    }

    /// Living fails after the notice: the run still reaches its fate, no end is written, and
    /// the caller gets the fate and the fault. Fails when a fault cancels the run or the end
    /// runs anyway.
    #[tokio::test]
    async fn a_failed_living_write_still_reaches_the_fate_and_ends_nothing() {
        let (book, mut told) = FakeBook::new(true);
        let (go, gate) = oneshot::channel::<()>();
        let handle = launch_fake(&book, |cancel, notice| async move {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            gate.await.expect("the test lets the run end");
            assert!(!cancel.is_cancelled(), "a fault cancelled the run");
            run_end(ChildFate::LeaderReaped)
        });
        assert_eq!(next_call(&mut told).await, Some(Call::Living));
        go.send(()).expect("the run waits");
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.result.is_ok(), "{:?}", report.result);
        assert!(
            matches!(report.fault, Some(RecordFault::MarkLiving(_))),
            "{:?}",
            report.fault
        );
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Living]);
        assert_eq!(book.state(), Some(AgentState::Starting));
    }

    /// The fate comes before any notice: living is written once, then the end. Fails when only
    /// a received notice marks the record living.
    #[tokio::test]
    async fn a_fate_before_the_notice_marks_living_then_ends() {
        let (book, _told) = FakeBook::new(false);
        let handle = launch_fake(&book, |_, notice| {
            drop(notice);
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        let report = handle.finished().await.expect("a report");
        assert!(report.fault.is_none(), "{:?}", report.fault);
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(book.calls(), [Call::Living, Call::Ended]);
        assert_eq!(book.state(), Some(AgentState::Ended));
    }

    /// A board step that fails twice and then passes is tried three times, the record read once:
    /// the report holds the first call's end and the passing marks. Fails when the supervisor does
    /// not try the board step again, reads the record again for it, or keeps the first failure.
    #[tokio::test]
    async fn a_board_step_that_fails_twice_is_tried_again_until_it_passes() {
        let (book, _told) = FakeBook::new(false);
        book.board_fails.store(2, Ordering::SeqCst);
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        let handle = launch_fake(&book, move |_, notice| {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(notice);
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the supervisor kept trying the board step")
            .expect("a report");
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.result.is_ok(), "{:?}", report.result);
        let ended = report.ended.expect("the end ran").expect("ended");
        assert_eq!(
            ended.record_end,
            RecordEnd::EndedNow,
            "the first call's end"
        );
        assert_eq!(
            ended.marks.as_ref().ok(),
            Some(&EndedMarks::default()),
            "{:?}",
            ended.marks
        );
        assert_eq!(
            book.calls(),
            [
                Call::Living,
                Call::Ended,
                Call::BoardAgain,
                Call::BoardAgain
            ]
        );
        assert_eq!(book.board_attempts(), 3, "three board steps in all");
        assert_eq!(runs.load(Ordering::SeqCst), 1, "the run started once");
        assert_eq!(book.state(), Some(AgentState::Ended));
    }

    /// A board step that always fails is tried three times and no more, the record read once: the
    /// report holds the ended record and the third attempt's failure, the run's own result stands,
    /// and the run is not started again. Fails when the supervisor tries without end, reads the
    /// record again, turns the board failure into a failed run or a fault, or reports a failure
    /// other than the last one.
    #[tokio::test]
    async fn a_board_step_that_always_fails_is_reported_after_three_tries() {
        let (book, _told) = FakeBook::new(false);
        book.board_fails.store(usize::MAX, Ordering::SeqCst);
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        let handle = launch_fake(&book, move |_, notice| {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(notice);
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the supervisor kept trying the board step")
            .expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.result.is_ok(), "{:?}", report.result);
        let ended = report
            .ended
            .expect("the end ran")
            .expect("the record step passed");
        assert_eq!(ended.record_end, RecordEnd::EndedNow);
        assert_eq!(ended.record.state, AgentState::Ended);
        assert!(
            matches!(
                &ended.marks,
                Err(BoardStepError::Queue(SettingsError::CorruptRow(why)))
                    if why.ends_with("attempt 3")
            ),
            "the last attempt's failure: {:?}",
            ended.marks
        );
        assert_eq!(
            book.calls(),
            [
                Call::Living,
                Call::Ended,
                Call::BoardAgain,
                Call::BoardAgain
            ]
        );
        let calls = book.calls();
        let reads = calls.iter().filter(|call| **call == Call::Ended).count();
        assert_eq!(reads, 1, "the record was read once");
        assert_eq!(book.board_attempts(), 3, "three board steps in all");
        assert_eq!(runs.load(Ordering::SeqCst), 1, "the run started once");
        assert_eq!(book.state(), Some(AgentState::Ended));
    }

    /// The notice is sent and the run ends in the same poll: living is written once, then the
    /// end. Fails when a sent notice that was not yet handled is lost, or written twice.
    #[tokio::test]
    async fn a_notice_sent_as_the_run_ends_marks_living_once() {
        let (book, _told) = FakeBook::new(false);
        let handle = launch_fake(&book, |_, notice| {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        let report = handle.finished().await.expect("a report");
        assert!(report.fault.is_none(), "{:?}", report.fault);
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(book.calls(), [Call::Living, Call::Ended]);
    }

    /// A sent notice beside a never-spawned fate: the record was marked living, so it is not
    /// removed. Fails when a sent notice is dropped once the run has ended.
    #[tokio::test]
    async fn a_sent_notice_keeps_a_never_spawned_record() {
        let (book, _told) = FakeBook::new(false);
        let handle = launch_fake(&book, |_, notice| {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            std::future::ready(run_end(ChildFate::NeverSpawned))
        });
        let report = handle.finished().await.expect("a report");
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Living]);
        assert_eq!(book.state(), Some(AgentState::Living));
    }

    /// Unconfirmed, living written: the record stays living, with no end and no removal. Fails
    /// when an unconfirmed end is read as an end.
    #[tokio::test]
    async fn an_unconfirmed_fate_leaves_a_living_record() {
        let (book, mut told) = FakeBook::new(false);
        let (go, gate) = oneshot::channel::<()>();
        let handle = launch_fake(&book, |_, notice| async move {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            gate.await.expect("the test lets the run end");
            run_end(ChildFate::Unconfirmed)
        });
        assert_eq!(next_call(&mut told).await, Some(Call::Living));
        go.send(()).expect("the run waits");
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::Unconfirmed);
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Living]);
        assert_eq!(book.state(), Some(AgentState::Living));
    }

    /// Unconfirmed, and the one living write fails: the fault is reported, with no end, no
    /// removal and no second try. Fails when a failed write is tried again or read as a failed
    /// start.
    #[tokio::test]
    async fn an_unconfirmed_fate_with_a_failed_living_write_tries_once() {
        let (book, _told) = FakeBook::new(true);
        let handle = launch_fake(&book, |_, notice| {
            drop(notice);
            std::future::ready(run_end(ChildFate::Unconfirmed))
        });
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::Unconfirmed);
        assert!(
            matches!(report.fault, Some(RecordFault::MarkLiving(_))),
            "{:?}",
            report.fault
        );
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Living]);
        assert_eq!(book.state(), Some(AgentState::Starting));
    }

    /// A closed notice channel and a run that never spawned: no living write, and the record is
    /// removed. Fails when a closed channel is read as a spawn notice.
    #[tokio::test]
    async fn a_closed_notice_and_no_spawn_removes_the_record() {
        let (book, _told) = FakeBook::new(false);
        let handle = launch_fake(&book, |_, notice| {
            drop(notice);
            std::future::ready(run_end(ChildFate::NeverSpawned))
        });
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::NeverSpawned);
        assert!(report.result.is_err());
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.state(), None);
    }

    /// A start that never spawned, and its removal fails: the fault is reported and nothing
    /// else runs. Fails when the removal's error is dropped or replaced.
    #[tokio::test]
    async fn a_failed_removal_is_reported() {
        let (book, _told) = FakeBook::new(false);
        book.fail_remove.store(true, Ordering::SeqCst);
        let handle = launch_fake(&book, |_, notice| {
            drop(notice);
            std::future::ready(run_end(ChildFate::NeverSpawned))
        });
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::NeverSpawned);
        assert!(
            matches!(report.fault, Some(RecordFault::RemoveFailedStart(_))),
            "{:?}",
            report.fault
        );
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.state(), Some(AgentState::Starting));
    }

    /// The handle's stop reaches the run's cancel token, leaves the caller's token unfired, and
    /// writes nothing itself. Fails when the stop fires the caller's token, goes any other way,
    /// or the run gets a token the handle does not hold.
    #[tokio::test]
    async fn a_stop_reaches_only_the_runs_cancel_token() {
        let (book, mut told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (token_tx, token_rx) = oneshot::channel();
        let handle = launch_fake_under(&book, caller.clone(), |cancel, notice| async move {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            assert!(
                token_tx.send(cancel.clone()).is_ok(),
                "the test takes the token"
            );
            cancel.cancelled().await;
            run_end(ChildFate::LeaderReaped)
        });
        let token = tokio::time::timeout(Duration::from_secs(5), token_rx)
            .await
            .expect("the run never started")
            .expect("the run's token");
        assert_eq!(next_call(&mut told).await, Some(Call::Living));
        assert!(
            !token.is_cancelled(),
            "control: nothing stopped the run yet"
        );
        assert_eq!(book.calls(), [Call::Living], "control");

        handle.stop();
        assert!(
            token.is_cancelled(),
            "the stop did not reach the run's token"
        );
        assert!(!caller.is_cancelled(), "the stop fired the caller's token");
        assert_eq!(book.calls(), [Call::Living], "the stop wrote by itself");
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert_eq!(book.calls(), [Call::Living, Call::Ended]);
    }

    /// Cancelling the caller's token, not the handle, reaches the run's token, and the report
    /// comes. Fails when the caller's cancel is not forwarded to the agent's token.
    #[tokio::test]
    async fn the_callers_cancel_reaches_the_runs_token() {
        let (book, mut told) = FakeBook::new(false);
        let cancel = CancelToken::new();
        let handle = launch_fake_under(&book, cancel.clone(), |token, notice| async move {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            tokio::time::timeout(Duration::from_secs(20), token.cancelled())
                .await
                .expect("the caller's cancel never reached the run");
            run_end(ChildFate::LeaderReaped)
        });
        assert_eq!(next_call(&mut told).await, Some(Call::Living));
        assert_eq!(book.calls(), [Call::Living], "control");

        cancel.cancel();
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the caller's cancel did not end the run")
            .expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.fault.is_none(), "{:?}", report.fault);
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(book.calls(), [Call::Living, Call::Ended]);
    }

    /// A run that sends its notice, hands the test its token through `hand`, and ends once that
    /// token fires, waited for at most 20 s.
    async fn until_stopped(
        token: CancelToken,
        notice: Option<oneshot::Sender<()>>,
        hand: oneshot::Sender<CancelToken>,
    ) -> AgentRunEnd {
        notice
            .expect("a notice")
            .send(())
            .expect("the notice is heard");
        let kept = token.clone();
        assert!(hand.send(token).is_ok(), "the test takes the token");
        tokio::time::timeout(Duration::from_secs(20), kept.cancelled())
            .await
            .expect("nothing stopped the run");
        run_end(ChildFate::LeaderReaped)
    }

    /// The token a run hands the test, waited for at most 5 s.
    async fn the_runs_token(taken: oneshot::Receiver<CancelToken>) -> CancelToken {
        tokio::time::timeout(Duration::from_secs(5), taken)
            .await
            .expect("the run never started")
            .expect("the run's token")
    }

    /// Waits, for at most 5 s, until `token` fires.
    async fn fires(token: &CancelToken, why: &str) {
        tokio::time::timeout(Duration::from_secs(5), token.cancelled())
            .await
            .expect(why);
    }

    /// A handle read and then dropped stops its agent: the run's token fires, the caller's token
    /// stays unfired, and the record is ended. Fails when `arm` gives the guard a fresh token
    /// in place of the agent's.
    #[tokio::test]
    async fn a_dropped_handle_fires_its_agents_token_alone() {
        let (book, mut told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (hand, taken) = oneshot::channel();
        let handle = launch_fake_under(&book, caller.clone(), move |token, notice| {
            until_stopped(token, notice, hand)
        });
        let token = the_runs_token(taken).await;
        assert_eq!(next_call(&mut told).await, Some(Call::Living));
        assert!(
            !token.is_cancelled(),
            "control: nothing stopped the run yet"
        );

        drop(handle);
        fires(&token, "the dropped handle did not stop the run").await;
        assert!(!caller.is_cancelled(), "the drop fired the caller's token");
        assert_eq!(next_call(&mut told).await, Some(Call::Ended));
    }

    /// A wait for the report that is dropped while pending stops the agent, leaves the caller's
    /// token unfired, and the record is ended. Fails when `finished` disarms the guard before
    /// the report comes.
    #[tokio::test]
    async fn a_dropped_pending_wait_stops_the_agent() {
        let (book, mut told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (hand, taken) = oneshot::channel();
        let handle = launch_fake_under(&book, caller.clone(), move |token, notice| {
            until_stopped(token, notice, hand)
        });
        let token = the_runs_token(taken).await;
        assert_eq!(next_call(&mut told).await, Some(Call::Living));

        let mut finished = Box::pin(handle.finished());
        assert!(
            futures::FutureExt::now_or_never(finished.as_mut()).is_none(),
            "control: the report is still pending"
        );
        assert!(
            !token.is_cancelled(),
            "control: a pending wait stops nothing"
        );
        drop(finished);
        fires(&token, "the dropped wait did not stop the run").await;
        assert!(!caller.is_cancelled(), "the drop fired the caller's token");
        assert_eq!(next_call(&mut told).await, Some(Call::Ended));
    }

    /// Control: a run that ends by itself leaves both tokens unfired once its report is read,
    /// and the record is ended. Fails when `finished` does not disarm the guard on a received
    /// report.
    #[tokio::test]
    async fn a_received_report_fires_no_token() {
        let (book, _told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (hand, taken) = oneshot::channel();
        let handle = launch_fake_under(&book, caller.clone(), move |token, notice| {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            assert!(hand.send(token).is_ok(), "the test takes the token");
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the run never ended")
            .expect("a report");
        let token = the_runs_token(taken).await;
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        report.ended.expect("the end ran").expect("ended");
        assert!(
            !token.is_cancelled(),
            "the read report fired the agent's token"
        );
        assert!(
            !caller.is_cancelled(),
            "the read report fired the caller's token"
        );
        assert_eq!(book.calls(), [Call::Living, Call::Ended]);
    }

    /// Two agents under one caller's token: dropping the first handle stops the first agent
    /// alone. The second agent's token and the caller's token stay unfired, and the second run
    /// ends by itself. Fails when `arm` gives the guard the caller's token.
    #[tokio::test]
    async fn a_dropped_handle_leaves_its_sibling_running() {
        let caller = CancelToken::new();
        let (book_1, mut told_1) = FakeBook::new(false);
        let (book_2, mut told_2) = FakeBook::new(false);
        let (first_hand, first_taken) = oneshot::channel();
        let first = launch_fake_under(&book_1, caller.clone(), move |token, notice| {
            until_stopped(token, notice, first_hand)
        });
        let (second_hand, second_taken) = oneshot::channel();
        let (go, gate) = oneshot::channel::<()>();
        let second = launch_fake_under(&book_2, caller.clone(), move |token, notice| async move {
            notice
                .expect("a notice")
                .send(())
                .expect("the notice is heard");
            assert!(second_hand.send(token).is_ok(), "the test takes it");
            gate.await.expect("the test lets the run end");
            run_end(ChildFate::LeaderReaped)
        });
        let first_token = the_runs_token(first_taken).await;
        let second_token = the_runs_token(second_taken).await;
        assert_eq!(next_call(&mut told_1).await, Some(Call::Living));
        assert_eq!(next_call(&mut told_2).await, Some(Call::Living));

        drop(first);
        fires(&first_token, "the dropped handle did not stop its run").await;
        assert!(!caller.is_cancelled(), "the drop fired the caller's token");
        assert_eq!(next_call(&mut told_1).await, Some(Call::Ended));
        assert!(!second_token.is_cancelled(), "the sibling was stopped");

        go.send(()).expect("the sibling waits");
        let report = tokio::time::timeout(Duration::from_secs(5), second.finished())
            .await
            .expect("the sibling never ended")
            .expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        report.ended.expect("the end ran").expect("ended");
        assert!(!second_token.is_cancelled(), "the sibling's token fired");
        assert_eq!(book_2.calls(), [Call::Living, Call::Ended]);
    }

    /// A start under a caller's token that already fired drops its run unrun: the run is never
    /// called, the fate is never spawned, and this start's own starting record is removed.
    /// Fails when the gate does not read the caller's token.
    #[tokio::test]
    async fn a_start_under_a_fired_callers_token_runs_nothing_and_removes_its_record() {
        let (book, _told) = FakeBook::new(false);
        let caller = CancelToken::new();
        caller.cancel();
        let (called, heard) = oneshot::channel::<()>();
        let handle = launch_fake_under(&book, caller, move |_, notice| {
            drop(notice);
            assert!(called.send(()).is_ok(), "the test listens");
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the start never reported")
            .expect("a report");
        let ran = tokio::time::timeout(Duration::from_secs(5), heard)
            .await
            .expect("the run was neither called nor dropped");
        assert!(ran.is_err(), "the run was called under a fired token");
        assert_eq!(report.fate, ChildFate::NeverSpawned);
        assert!(report.result.is_err(), "{:?}", report.result);
        assert!(report.fault.is_none(), "{:?}", report.fault);
        assert!(report.ended.is_none());
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.removed_ids(), [fake_id()]);
        assert_eq!(book.state(), None);
    }

    /// A start stopped through its handle before its supervisor ran drops its run unrun: the
    /// run is never called, the fate is never spawned, and this start's own starting record is
    /// removed. Fails when the gate does not read the agent's token.
    #[tokio::test]
    async fn a_start_stopped_before_its_run_runs_nothing_and_removes_its_record() {
        let (book, _told) = FakeBook::new(false);
        let (called, heard) = oneshot::channel::<()>();
        let handle = launch_fake(&book, move |_, notice| {
            drop(notice);
            assert!(called.send(()).is_ok(), "the test listens");
            std::future::ready(run_end(ChildFate::LeaderReaped))
        });
        // The current-thread runtime has not polled the supervisor yet, so the stop comes
        // before the gate.
        handle.stop();
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the start never reported")
            .expect("a report");
        let ran = tokio::time::timeout(Duration::from_secs(5), heard)
            .await
            .expect("the run was neither called nor dropped");
        assert!(ran.is_err(), "the run was called under a fired token");
        assert_eq!(report.fate, ChildFate::NeverSpawned);
        assert!(report.result.is_err(), "{:?}", report.result);
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.removed_ids(), [fake_id()]);
        assert_eq!(book.state(), None);
    }

    /// A supervisor that stops before its report, here by a panic in the run, gives
    /// [`SupervisorLost`], and the agent's token fires. Fails when `finished` disarms the guard
    /// before it reads whether a report came.
    #[tokio::test]
    async fn a_lost_supervisor_still_stops_the_agent() {
        let (book, _told) = FakeBook::new(false);
        let (hand, taken) = oneshot::channel();
        let handle = launch_fake(&book, move |token, notice| {
            panics_after_handing(token, notice, hand)
        });
        let lost = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the closed report was never seen");
        assert!(lost.is_err(), "a report came from a run that panicked");
        let token = the_runs_token(taken).await;
        fires(&token, "the agent's token never fired").await;
        assert!(book.calls().is_empty(), "the record is left as it stood");
    }

    /// A run that hands the test its token through `hand` and then panics before it ends.
    fn panics_after_handing(
        token: CancelToken,
        notice: Option<oneshot::Sender<()>>,
        hand: oneshot::Sender<CancelToken>,
    ) -> std::future::Ready<AgentRunEnd> {
        drop(notice);
        assert!(hand.send(token).is_ok(), "the test takes the token");
        panic!("the run panics before it ends");
    }

    /// One hold point of a start: the start tells the test it got there, and waits until
    /// the test lets it go on.
    type Hook = (oneshot::Sender<()>, oneshot::Receiver<()>);

    /// A hold point, and the test's ends of it: where it hears the start got there, and
    /// where it lets the start go on.
    fn hook() -> (Hook, (oneshot::Receiver<()>, oneshot::Sender<()>)) {
        let (reached, heard) = oneshot::channel();
        let (go, gone) = oneshot::channel();
        ((reached, gone), (heard, go))
    }

    /// Waits at most 10 s for `signal`.
    async fn wait(signal: oneshot::Receiver<()>) {
        tokio::time::timeout(Duration::from_secs(10), signal)
            .await
            .expect("the other side never got there")
            .expect("the other side went away");
    }

    async fn hold(slot: &Mutex<Option<Hook>>) {
        let hook = slot.lock().expect("hook").take();
        if let Some((reached, go_on)) = hook {
            reached.send(()).expect("the test listens");
            wait(go_on).await;
        }
    }

    /// A stand-in store for the draw. It answers the reads from its own sets, answers each save
    /// as `answer` says for that save's number, and keeps every record it was asked to save and
    /// every short id it was asked to remove. A refused name or short id is added to its sets,
    /// as a rival's save would add it, unless `other_spelling` says a rival holds the name under
    /// another spelling, which the held names do not show. It holds the start at its hooks:
    /// `before_taken` before what is taken is read, `after_save` once a save has its answer,
    /// `before_names` before the board's names are read. Each hook holds once.
    struct FakeStore<A> {
        taken: Mutex<Taken>,
        answer: A,
        saves: Mutex<Vec<NewAgentRecord>>,
        reads: AtomicUsize,
        other_spelling: AtomicBool,
        spellings: Mutex<BTreeMap<String, Vec<String>>>,
        names_fail: AtomicBool,
        removed: Mutex<Vec<ShortId>>,
        remove_fails: AtomicBool,
        before_taken: Mutex<Option<Hook>>,
        after_save: Mutex<Option<Hook>>,
        before_names: Mutex<Option<Hook>>,
    }

    impl<A> FakeStore<A>
    where
        A: Fn(usize, &NewAgentRecord) -> Option<SettingsError>,
    {
        fn new(answer: A) -> Self {
            Self {
                taken: Mutex::new(Taken::default()),
                answer,
                saves: Mutex::new(Vec::new()),
                reads: AtomicUsize::new(0),
                other_spelling: AtomicBool::new(false),
                spellings: Mutex::new(BTreeMap::new()),
                names_fail: AtomicBool::new(false),
                removed: Mutex::new(Vec::new()),
                remove_fails: AtomicBool::new(false),
                before_taken: Mutex::new(None),
                after_save: Mutex::new(None),
                before_names: Mutex::new(None),
            }
        }

        fn saves(&self) -> Vec<NewAgentRecord> {
            self.saves.lock().expect("saves").clone()
        }

        fn names(&self) -> Vec<String> {
            self.saves().into_iter().map(|r| r.name).collect()
        }

        fn removed(&self) -> Vec<ShortId> {
            self.removed.lock().expect("removed").clone()
        }

        fn reads(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }
    }

    impl<A> RecordStore for FakeStore<A>
    where
        A: Fn(usize, &NewAgentRecord) -> Option<SettingsError>,
    {
        async fn taken(&self) -> Result<Taken, SettingsError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            hold(&self.before_taken).await;
            Ok(self.taken.lock().expect("taken").clone())
        }

        async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
            let refusal = {
                let mut saves = self.saves.lock().expect("saves");
                let refusal = (self.answer)(saves.len(), record);
                saves.push(record.clone());
                refusal
            };
            let Some(err) = refusal else {
                hold(&self.after_save).await;
                return Ok(());
            };
            if let SettingsError::AgentRecordTaken { field, .. } = &err {
                let mut taken = self.taken.lock().expect("taken");
                match *field {
                    "name" if self.other_spelling.load(Ordering::SeqCst) => {}
                    "name" => {
                        taken.held.insert(record.name.clone());
                    }
                    "short_id" => {
                        taken.given.insert(record.short_id.clone());
                    }
                    _ => {}
                }
            }
            hold(&self.after_save).await;
            Err(err)
        }

        async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
            hold(&self.before_names).await;
            if self.names_fail.load(Ordering::SeqCst) {
                return Err(SettingsError::CorruptRow("board.aliases".to_owned()));
            }
            let spellings = self.spellings.lock().expect("spellings");
            Ok(spellings
                .get(name)
                .cloned()
                .unwrap_or_else(|| vec![name.to_owned()]))
        }

        async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
            self.removed.lock().expect("removed").push(short_id.clone());
            if self.remove_fails.load(Ordering::SeqCst) {
                return Err(SettingsError::AgentRecordNotFound {
                    short_id: short_id.as_str().to_owned(),
                });
            }
            Ok(())
        }
    }

    /// Lets a test keep a clone of a stand-in store that an owner task owns.
    impl<S: RecordStore> RecordStore for Arc<S> {
        async fn taken(&self) -> Result<Taken, SettingsError> {
            S::taken(self).await
        }

        async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
            S::save(self, record).await
        }

        async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
            S::names_of(self, name).await
        }

        async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
            S::remove_failed_start(self, short_id).await
        }
    }

    /// The store's refusal of a taken `field` with `value`.
    fn taken_field(field: &'static str, value: &str) -> SettingsError {
        SettingsError::AgentRecordTaken {
            field,
            value: value.to_owned(),
        }
    }

    /// The record a stand-in draw saves.
    fn fill_fake(short_id: &ShortId, name: &str) -> NewAgentRecord {
        NewAgentRecord {
            short_id: short_id.clone(),
            name: name.to_owned(),
            type_id: "type".to_owned(),
            terminal: None,
            start_folder: "/runs/run/workspace".into(),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: OffsetDateTime::UNIX_EPOCH,
            host: None,
        }
    }

    /// Draws and saves under `store` as a type named `builder` whose rule has a counter, with
    /// draws that never repeat, admitting every name.
    async fn draw_fake<A>(store: &FakeStore<A>) -> Result<NewAgentRecord, AgentStartError>
    where
        A: Fn(usize, &NewAgentRecord) -> Option<SettingsError>,
    {
        draw_ruled(store, "{type}-{n}", &admit_all).await
    }

    /// Draws and saves under `store` as [`draw_fake`] does, under `rule`, admitting names
    /// through `admit`.
    async fn draw_ruled<S, D>(
        store: &S,
        rule: &str,
        admit: &D,
    ) -> Result<NewAgentRecord, AgentStartError>
    where
        S: RecordStore,
        D: Fn(&[String]) -> Admission + ?Sized,
    {
        let at_once = |names: Vec<String>| std::future::ready(admit(&names));
        draw_typed(store, "type", rule, &at_once).await
    }

    /// Draws and saves under `store` as [`draw_ruled`] does, for the stored type `type_id`,
    /// admitting names through the async `admit`.
    async fn draw_typed<S, D, R>(
        store: &S,
        type_id: &str,
        rule: &str,
        admit: &D,
    ) -> Result<NewAgentRecord, AgentStartError>
    where
        S: RecordStore,
        D: Fn(Vec<String>) -> R + ?Sized,
        R: Future<Output = Admission>,
    {
        let naming = Naming {
            type_id,
            rule,
            type_name: "builder",
            given: None,
            take_over: None,
        };
        let fill = |short_id: &ShortId, name: &str| NewAgentRecord {
            type_id: type_id.to_owned(),
            ..fill_fake(short_id, name)
        };
        let mut n = 0_u32;
        let mut draw = || {
            n += 1;
            n
        };
        draw_and_save(store, &naming, fill, &mut draw, &|| true, admit)
            .await
            .map(|saved| saved.record)
    }

    /// The save answers that the name is taken twice, then saves: three saves, each after a new
    /// read, with three names, and the third record comes back. Fails when a taken name is not
    /// drawn again.
    #[tokio::test]
    async fn a_taken_name_is_drawn_and_saved_again() {
        let store = FakeStore::new(|at, record: &NewAgentRecord| {
            (at < 2).then(|| taken_field("name", &record.name))
        });
        let saved = draw_fake(&store).await.expect("the third save");
        let names: Vec<String> = store.saves().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["builder-1", "builder-2", "builder-3"]);
        assert_eq!(store.reads(), 3);
        assert_eq!(saved.name, "builder-3");
    }

    /// The save always answers that the name is taken: exactly five saves, then the typed
    /// refusal naming the type and the tries. Fails when the redraw is unbounded or refuses
    /// with another error.
    #[tokio::test]
    async fn a_name_taken_at_every_save_refuses_after_five_saves() {
        let store =
            FakeStore::new(|_, record: &NewAgentRecord| Some(taken_field("name", &record.name)));
        let refused = draw_fake(&store).await.expect_err("every save is refused");
        assert!(
            matches!(
                &refused,
                AgentStartError::SavesUsedUp { type_id, tries: 5 } if type_id == "type"
            ),
            "{refused:?}"
        );
        assert_eq!(store.saves().len(), 5);
    }

    /// A save refused for another reason, a taken terminal too, is tried once and its error
    /// comes back. Fails when any other refusal is drawn again.
    #[tokio::test]
    async fn another_refusal_of_the_save_is_not_tried_again() {
        let invalid = FakeStore::new(|_, _: &NewAgentRecord| {
            Some(SettingsError::InvalidAgentRecord {
                field: "type_id",
                reason: "names no stored agent type",
            })
        });
        let refused = draw_fake(&invalid).await.expect_err("the save is refused");
        assert!(
            matches!(
                &refused,
                AgentStartError::Save(SettingsError::InvalidAgentRecord {
                    field: "type_id",
                    ..
                })
            ),
            "{refused:?}"
        );
        assert_eq!(invalid.saves().len(), 1);

        let terminal = FakeStore::new(|_, _: &NewAgentRecord| Some(taken_field("terminal", "t")));
        let refused = draw_fake(&terminal).await.expect_err("the save is refused");
        assert!(
            matches!(
                &refused,
                AgentStartError::Save(SettingsError::AgentRecordTaken {
                    field: "terminal",
                    ..
                })
            ),
            "{refused:?}"
        );
        assert_eq!(terminal.saves().len(), 1);
    }

    /// The save answers that the short id is taken twice, then saves: three saves, each after a
    /// new read, with three short ids and the one free name. Fails when a taken short id is not
    /// drawn again.
    #[tokio::test]
    async fn a_taken_short_id_is_drawn_and_saved_again() {
        let store = FakeStore::new(|at, record: &NewAgentRecord| {
            (at < 2).then(|| taken_field("short_id", record.short_id.as_str()))
        });
        let saved = draw_fake(&store).await.expect("the third save");
        let saves = store.saves();
        let ids: BTreeSet<ShortId> = saves.iter().map(|r| r.short_id.clone()).collect();
        assert_eq!(saves.len(), 3);
        assert_eq!(ids.len(), 3, "{ids:?}");
        assert!(saves.iter().all(|r| r.name == "builder-1"), "{saves:?}");
        assert_eq!(store.reads(), 3);
        assert_eq!(saved.short_id, saves[2].short_id);
    }

    /// A rule with no counter gives one name. After a rival saved it, the next read finds it
    /// held and the draw refuses as the naming rule does, after exactly one save. Fails when
    /// such a rule loops or saves again.
    #[tokio::test]
    async fn a_rule_with_one_name_refuses_after_one_taken_save() {
        let store =
            FakeStore::new(|_, record: &NewAgentRecord| Some(taken_field("name", &record.name)));
        let naming = Naming {
            type_id: "type",
            rule: "{type}",
            type_name: "builder",
            given: None,
            take_over: None,
        };
        let mut n = 0_u32;
        let mut draw = || {
            n += 1;
            n
        };
        let admit = |_: Vec<String>| std::future::ready(Admission::Admitted);
        let refused = draw_and_save(&store, &naming, fill_fake, &mut draw, &|| true, &admit)
            .await
            .expect_err("the one name is taken");
        assert!(
            matches!(
                &refused,
                AgentStartError::Name(StoredNameError::Name(hylla_settings::NameError::InUse {
                    name
                })) if name == "builder"
            ),
            "{refused:?}"
        );
        assert_eq!(store.saves().len(), 1);
        assert_eq!(store.reads(), 2);
    }

    /// Admits every name but `builder-1`, which a serve holds.
    fn builder_1_held(names: &[String]) -> Admission {
        if names.iter().any(|n| n == "builder-1") {
            Admission::Held {
                name: "builder-1".to_owned(),
            }
        } else {
            Admission::Admitted
        }
    }

    /// A lock read that finds `builder-1`'s lock file is no regular file.
    fn unreadable(_: &[String]) -> Admission {
        Admission::NotAdmitted {
            name: Some("builder-1".to_owned()),
            why: HolderUnknown::NotRegular,
        }
    }

    /// A counted name whose first number a serve holds: the saved record is removed, the next
    /// number is drawn, and the held one is not drawn again. Fails when the start keeps a name
    /// a serve holds, leaves the refused record, or draws the held name again.
    #[tokio::test]
    async fn a_name_a_serve_holds_is_removed_and_the_next_number_drawn() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        let saved = draw_ruled(&store, "{type}-{n}", &builder_1_held)
            .await
            .expect("the next number");
        assert_eq!(saved.name, "builder-2");
        assert_eq!(store.names(), ["builder-1", "builder-2"]);
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
        assert_eq!(store.reads(), 2);
    }

    /// A rule with no counter whose one name a serve holds: one save, its record removed, then
    /// the naming rule's own refusal, with no second save. Fails when such a start loops or
    /// keeps the name.
    #[tokio::test]
    async fn a_one_name_rule_a_serve_holds_is_refused_after_one_save() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        let held = |_: &[String]| Admission::Held {
            name: "builder".to_owned(),
        };
        let refused = draw_ruled(&store, "{type}", &held)
            .await
            .expect_err("the one name is held");
        assert!(
            matches!(
                &refused,
                AgentStartError::Name(StoredNameError::Name(hylla_settings::NameError::InUse {
                    name
                })) if name == "builder"
            ),
            "{refused:?}"
        );
        assert_eq!(store.names(), ["builder"]);
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
    }

    /// A lock that cannot be read refuses the start, with no redraw, once its record is
    /// removed. Fails when an unreadable lock admits, is drawn again, or leaves the record.
    #[tokio::test]
    async fn an_unreadable_lock_refuses_the_start_and_removes_its_record() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        let refused = draw_ruled(&store, "{type}-{n}", &unreadable)
            .await
            .expect_err("not proven free");
        assert!(
            matches!(
                &refused,
                AgentStartError::NotAdmitted {
                    name,
                    spelling: Some(spelling),
                    why: HolderUnknown::NotRegular,
                } if name == "builder-1" && spelling == "builder-1"
            ),
            "{refused:?}"
        );
        assert_eq!(store.names(), ["builder-1"]);
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
    }

    /// A refused record whose removal fails stops the start with that fault: no redraw, and
    /// nothing left to spawn. Fails when the fault is dropped and the start draws again.
    #[tokio::test]
    async fn a_failed_removal_stops_the_start_with_no_redraw() {
        type Read<'a> = &'a dyn Fn(&[String]) -> Admission;
        let refusals: [(Read<'_>, bool); 2] = [(&builder_1_held, false), (&unreadable, true)];
        for (admit, unread) in refusals {
            let store = FakeStore::new(|_, _: &NewAgentRecord| None);
            store.remove_fails.store(true, Ordering::SeqCst);
            let refused = draw_ruled(&store, "{type}-{n}", admit)
                .await
                .expect_err("the removal failed");
            let AgentStartError::RemoveRefusedStart {
                name,
                refusal,
                source,
            } = &refused
            else {
                panic!("{refused:?}");
            };
            assert_eq!(name, "builder-1");
            assert!(
                matches!(**source, SettingsError::AgentRecordNotFound { .. }),
                "{source:?}"
            );
            // The fault keeps why the name was not admitted; a held name needs no reason.
            let kept = matches!(
                refusal.as_deref(),
                Some(AgentStartError::NotAdmitted {
                    why: HolderUnknown::NotRegular,
                    ..
                })
            );
            assert_eq!(kept, unread, "{refusal:?}");
            assert_eq!(refusal.is_none(), !unread, "{refusal:?}");
            assert_eq!(store.names(), ["builder-1"]);
            assert_eq!(store.removed().len(), 1);
        }
    }

    /// The locks are read for every spelling of the drawn name, once its save committed. Fails
    /// when only the drawn spelling is read.
    #[tokio::test]
    async fn the_locks_are_read_for_every_spelling_of_the_drawn_name() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        store.spellings.lock().expect("spellings").insert(
            "builder-1".to_owned(),
            vec!["builder-1".to_owned(), "b-old".to_owned()],
        );
        let read: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
        let admit = |names: &[String]| {
            assert_eq!(
                store.saves().len(),
                1,
                "the locks were read before the save"
            );
            read.lock().expect("read").push(names.to_vec());
            Admission::Admitted
        };
        draw_ruled(&store, "{type}-{n}", &admit)
            .await
            .expect("admitted");
        assert_eq!(
            *read.lock().expect("read"),
            [vec!["builder-1".to_owned(), "b-old".to_owned()]]
        );
    }

    /// The spellings the board gives for a drawn name that is an older name of `fable4`.
    fn older_name_of_fable4<A>(store: &FakeStore<A>, drawn: &str) {
        store.spellings.lock().expect("spellings").insert(
            drawn.to_owned(),
            vec!["fable4".to_owned(), drawn.to_owned()],
        );
    }

    /// A counted name whose first number is an older name of another session: the saved record
    /// is removed, no lock is read for it, and the next number is drawn. Fails when a start is
    /// admitted under a name the board resolves to another session.
    #[tokio::test]
    async fn a_drawn_name_that_is_another_sessions_older_name_is_given_up() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        older_name_of_fable4(&store, "builder-1");
        let read: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
        let admit = |names: &[String]| {
            read.lock().expect("read").push(names.to_vec());
            Admission::Admitted
        };
        let saved = draw_ruled(&store, "{type}-{n}", &admit)
            .await
            .expect("the next number");
        assert_eq!(saved.name, "builder-2");
        assert_eq!(store.names(), ["builder-1", "builder-2"]);
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
        assert_eq!(*read.lock().expect("read"), [vec!["builder-2".to_owned()]]);
    }

    /// A rule with no counter whose one name is an older name of another session: one save, its
    /// record removed, then the naming rule's own refusal. Fails when such a start loops or
    /// keeps the name.
    #[tokio::test]
    async fn a_one_name_rule_that_is_another_sessions_older_name_is_refused() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        older_name_of_fable4(&store, "builder");
        let refused = draw_ruled(&store, "{type}", &admit_all)
            .await
            .expect_err("the one name is another session's");
        assert!(
            matches!(
                &refused,
                AgentStartError::Name(StoredNameError::Name(hylla_settings::NameError::InUse {
                    name
                })) if name == "builder"
            ),
            "{refused:?}"
        );
        assert_eq!(store.names(), ["builder"]);
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
    }

    /// The record of a name given up as another session's older name could not be removed: the
    /// start stops there, with no second draw. Fails when the start draws again past a record
    /// it could not remove.
    #[tokio::test]
    async fn an_older_name_whose_record_cannot_be_removed_stops_the_start() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        older_name_of_fable4(&store, "builder-1");
        store.remove_fails.store(true, Ordering::SeqCst);
        let refused = draw_ruled(&store, "{type}-{n}", &admit_all)
            .await
            .expect_err("the record stays");
        assert!(
            matches!(
                &refused,
                AgentStartError::RemoveRefusedStart { name, refusal: None, .. }
                    if name == "builder-1"
            ),
            "{refused:?}"
        );
        assert_eq!(store.names(), ["builder-1"]);
    }

    /// A save refused because a record holds the name under another spelling, which the held
    /// names a read gives do not show: the next number is drawn, not the same name again. Fails
    /// when the refused name is not kept out of the next draw.
    #[tokio::test]
    async fn a_name_held_under_another_spelling_is_not_drawn_again() {
        let store = FakeStore::new(|at, record: &NewAgentRecord| {
            (at == 0).then(|| taken_field("name", &record.name))
        });
        store.other_spelling.store(true, Ordering::SeqCst);
        let saved = draw_fake(&store).await.expect("the next number");
        assert_eq!(store.names(), ["builder-1", "builder-2"]);
        assert_eq!(saved.name, "builder-2");
        assert!(store.removed().is_empty(), "{:?}", store.removed());
    }

    /// Board names that cannot be read after the save refuse the start once its record is
    /// removed, and no lock is read. Fails when a saved record is left behind.
    #[tokio::test]
    async fn board_names_that_cannot_be_read_refuse_and_remove_the_record() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        store.names_fail.store(true, Ordering::SeqCst);
        let never = |_: &[String]| -> Admission { panic!("a lock was read without the names") };
        let refused = draw_ruled(&store, "{type}-{n}", &never)
            .await
            .expect_err("the names could not be read");
        assert!(
            matches!(
                &refused,
                AgentStartError::NamesUnreadAfterSave(SettingsError::CorruptRow(_))
            ),
            "{refused:?}"
        );
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
    }

    /// A start whose every name a serve holds is refused before any process: the child never
    /// ran, no record is left, and the prepared tree is gone. Fails when the start spawns
    /// before its name is admitted.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_whose_every_name_is_held_runs_nothing_and_leaves_no_record() {
        let mut stores = stores().await;
        let ran = Arc::new(AtomicBool::new(false));
        stores.child = Child::Forbidden(Arc::clone(&ran));
        let program = stores.path("agent.sh");
        let held = admit_sync(|names| Admission::Held {
            name: names.join(" "),
        });
        let refused = start_admitted(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            all_free,
            CancelToken::new(),
            held,
        )
        .await
        .expect_err("every name is held");
        assert!(
            matches!(&refused, AgentStartError::SavesUsedUp { tries: 5, .. }),
            "{refused:?}"
        );
        assert!(!ran.load(Ordering::SeqCst), "the program ran");
        assert!(records(&stores).await.is_empty());
        assert_eq!(
            run_trees(&stores),
            0,
            "the prepared tree outlived the refusal"
        );
    }

    /// A start whose refused record cannot be removed stops with that fault before any
    /// process: the child never ran, and the prepared tree is gone. Fails when the start
    /// spawns, or draws again, once the removal failed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_removal_runs_nothing() {
        let mut stores = stores().await;
        let ran = Arc::new(AtomicBool::new(false));
        stores.child = Child::Forbidden(Arc::clone(&ran));
        let program = stores.path("agent.sh");
        let settings = stores.settings.clone();
        // The read moves the saved record on to living, so its removal as a failed start is
        // refused.
        let held: AdmissionRead = Box::new(move |names: Vec<String>| -> AdmissionAnswer {
            let settings = settings.clone();
            Box::pin(async move {
                let saved = settings
                    .agent_record_holding_name("builder-1")
                    .await
                    .expect("records")
                    .expect("the saved record");
                settings
                    .agent_record_mark_living(&saved.agent.short_id)
                    .await
                    .expect("living");
                Admission::Held {
                    name: names.join(" "),
                }
            })
        });
        let refused = start_admitted(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            all_free,
            CancelToken::new(),
            held,
        )
        .await
        .expect_err("the removal failed");
        assert!(
            matches!(
                &refused,
                AgentStartError::RemoveRefusedStart { name, refusal: None, .. }
                    if name == "builder-1"
            ),
            "{refused:?}"
        );
        assert!(!ran.load(Ordering::SeqCst), "the program ran");
        let left: Vec<String> = records(&stores)
            .await
            .into_iter()
            .map(|r| r.agent.name)
            .collect();
        assert_eq!(left, ["builder-1"], "a second name was drawn");
        assert_eq!(
            run_trees(&stores),
            0,
            "the prepared tree outlived the refusal"
        );
    }

    /// Saves every record.
    fn saves_all(_: usize, _: &NewAgentRecord) -> Option<SettingsError> {
        None
    }

    /// Refuses the first save, as a start that saved the name first would, and saves the rest.
    fn first_name_taken(at: usize, record: &NewAgentRecord) -> Option<SettingsError> {
        (at == 0).then(|| taken_field("name", &record.name))
    }

    /// What fills the record of an owner test's start.
    type Fill = fn(&ShortId, &str) -> NewAgentRecord;

    /// The start an owner test hands its owner task: `store` saves, every name is admitted,
    /// `book` keeps the record, and `run` is the run, under the caller's `caller`.
    fn owned<A, R>(
        store: &Arc<FakeStore<A>>,
        book: &FakeBook,
        caller: CancelToken,
        run: R,
    ) -> OwnedStart<Arc<FakeStore<A>>, FakeBook, Fill, R> {
        OwnedStart {
            store: Arc::clone(store),
            type_id: "type".to_owned(),
            rule: "{type}-{n}".to_owned(),
            type_name: "builder".to_owned(),
            fill: fill_fake,
            admission: admit_sync(admit_all),
            book: book.clone(),
            run,
            caller,
        }
    }

    /// A run that says through `called` that it was called; dropped unrun, it closes `called`.
    fn says_called(
        called: oneshot::Sender<()>,
    ) -> impl FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> std::future::Ready<AgentRunEnd>
    {
        move |_, notice| {
            drop(notice);
            assert!(called.send(()).is_ok(), "the test listens");
            std::future::ready(run_end(ChildFate::LeaderReaped))
        }
    }

    /// Whether the run was called: `true` once it said so, `false` once it was dropped unrun,
    /// waited for at most 5 s.
    async fn was_called(heard: oneshot::Receiver<()>) -> bool {
        tokio::time::timeout(Duration::from_secs(5), heard)
            .await
            .expect("the run was neither called nor dropped")
            .is_ok()
    }

    /// The owner's answer, waited for at most 5 s.
    async fn answered(
        answer: oneshot::Receiver<Result<AgentHandle, AgentStartError>>,
    ) -> Result<AgentHandle, AgentStartError> {
        tokio::time::timeout(Duration::from_secs(5), answer)
            .await
            .expect("the owner never answered")
            .expect("the owner went away with no answer")
    }

    /// The owner task's end, waited for at most 5 s: the report nobody received, if any.
    async fn owner_end(
        owner: tokio::task::JoinHandle<Option<AgentRunReport>>,
    ) -> Option<AgentRunReport> {
        tokio::time::timeout(Duration::from_secs(5), owner)
            .await
            .expect("the owner never ended")
            .expect("the owner ended by a panic")
    }

    /// The caller goes away while a save is in flight: the save settles and its name is still
    /// admitted, the run is never called, and only the record that save committed is removed.
    /// Control: make the owner return at a failed hand-over in place of calling `drive`; the
    /// saved record is then never removed.
    #[tokio::test]
    async fn a_caller_gone_during_a_save_runs_nothing_and_removes_the_saved_record() {
        let (at_save, (saved, go)) = hook();
        let store = Arc::new(FakeStore::new(saves_all));
        *store.after_save.lock().expect("hook") = Some(at_save);
        let (book, _told) = FakeBook::new(false);
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, CancelToken::new(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(saved).await;
        assert_eq!(store.saves().len(), 1, "control: the save has its answer");
        drop(answer);
        go.send(()).expect("the save waits");
        assert!(!was_called(heard).await, "the run ran with no caller");
        owner_end(owner).await;
        assert_eq!(book.removed_ids(), [store.saves()[0].short_id.clone()]);
        assert_eq!(book.state(), None);
    }

    /// The caller goes away while a save that is refused as taken is in flight: no further save
    /// is tried, no run is called and no record is written. Control: delete the `if !wanted()`
    /// check in `draw_and_save`; a second save is then tried.
    #[tokio::test]
    async fn a_caller_gone_during_a_refused_save_tries_no_further_save() {
        let (at_save, (saved, go)) = hook();
        let store = Arc::new(FakeStore::new(first_name_taken));
        *store.after_save.lock().expect("hook") = Some(at_save);
        let (book, _told) = FakeBook::new(false);
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, CancelToken::new(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(saved).await;
        drop(answer);
        go.send(()).expect("the save waits");
        assert!(!was_called(heard).await, "the run ran with no caller");
        let unread = owner_end(owner).await;
        assert!(unread.is_none(), "{unread:?}");
        assert_eq!(store.saves().len(), 1, "a save was tried with no caller");
        assert!(book.calls().is_empty(), "{:?}", book.calls());
    }

    /// The caller's token fires while a save that is refused as taken is in flight, and the
    /// caller still waits: no further save is tried, no run is called, no record is written,
    /// and the caller gets the refusal. Control: make `wanted` in `own_start` read only the
    /// receiver; a second save is then tried and its record removed.
    #[tokio::test]
    async fn a_cancel_during_a_refused_save_tries_no_further_save_and_refuses_the_caller() {
        let (at_save, (saved, go)) = hook();
        let store = Arc::new(FakeStore::new(first_name_taken));
        *store.after_save.lock().expect("hook") = Some(at_save);
        let (book, _told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, caller.clone(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(saved).await;
        caller.cancel();
        go.send(()).expect("the save waits");
        let refused = answered(answer).await;
        assert!(
            matches!(&refused, Err(AgentStartError::Cancelled)),
            "{refused:?}"
        );
        assert!(!was_called(heard).await, "the run ran after the cancel");
        owner_end(owner).await;
        assert_eq!(store.saves().len(), 1, "a save was tried after the cancel");
        assert!(book.calls().is_empty(), "{:?}", book.calls());
    }

    /// The caller's token fires while a save is in flight, and the caller still waits: the
    /// save settles, the run is never called, the record that save committed is removed, and
    /// then the caller gets the refusal. Control: delete the owner's `if caller.is_cancelled()`
    /// branch after the draw; the caller then gets a handle.
    #[tokio::test]
    async fn a_cancel_during_a_save_removes_the_saved_record_and_refuses_the_caller() {
        let (at_save, (saved, go)) = hook();
        let store = Arc::new(FakeStore::new(saves_all));
        *store.after_save.lock().expect("hook") = Some(at_save);
        let (book, _told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, caller.clone(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(saved).await;
        caller.cancel();
        go.send(()).expect("the save waits");
        let refused = answered(answer).await;
        assert!(
            matches!(&refused, Err(AgentStartError::Cancelled)),
            "{refused:?}"
        );
        assert!(!was_called(heard).await, "the run ran after the cancel");
        assert_eq!(store.saves().len(), 1, "a save was tried after the cancel");
        assert_eq!(book.removed_ids(), [store.saves()[0].short_id.clone()]);
        assert_eq!(book.state(), None);
        let unread = owner_end(owner).await;
        assert!(unread.is_none(), "{unread:?}");
    }

    /// As the test above, with a removal that fails: it is tried once, the record stays
    /// starting, and the caller gets the failed removal with the cancel as its refusal, not a
    /// plain cancel. Control: answer `Cancelled` in the owner's cancel branch whatever the
    /// removal says; the caller then cannot tell that the record stays.
    #[tokio::test]
    async fn a_cancel_during_a_save_whose_removal_fails_tells_the_caller() {
        let (at_save, (saved, go)) = hook();
        let store = Arc::new(FakeStore::new(saves_all));
        *store.after_save.lock().expect("hook") = Some(at_save);
        let (book, _told) = FakeBook::new(false);
        book.fail_remove.store(true, Ordering::SeqCst);
        let caller = CancelToken::new();
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, caller.clone(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(saved).await;
        caller.cancel();
        go.send(()).expect("the save waits");
        let refused = answered(answer).await;
        assert!(
            matches!(
                &refused,
                Err(AgentStartError::RemoveRefusedStart { refusal: Some(why), .. })
                    if matches!(**why, AgentStartError::Cancelled)
            ),
            "{refused:?}"
        );
        assert!(!was_called(heard).await, "the run ran after the cancel");
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.state(), Some(AgentState::Starting));
        let unread = owner_end(owner).await;
        assert!(unread.is_none(), "{unread:?}");
    }

    /// A cancel during a save whose removal fails, with a caller that never reads the refusal:
    /// whether the refusal finds no receiver or is sent and dropped unread, the removal is tried
    /// once, the run is never called, the owner returns nothing and the record stays starting.
    /// The two cases are the failed send, where the receiver is gone before the owner answers,
    /// and the sent and unread refusal, where the send found the waiting receiver, which is
    /// dropped only after the owner has ended. Control: delete the `book.remove_failed_start`
    /// call in the cancel branch of `own_start`; neither case then records a removal.
    #[tokio::test]
    async fn a_refusal_whose_removal_failed_leaves_the_same_record_read_or_not() {
        for sent in [false, true] {
            let (at_save, (saved, go)) = hook();
            let store = Arc::new(FakeStore::new(saves_all));
            *store.after_save.lock().expect("hook") = Some(at_save);
            let (book, _told) = FakeBook::new(false);
            book.fail_remove.store(true, Ordering::SeqCst);
            let caller = CancelToken::new();
            let (called, heard) = oneshot::channel();
            let (reply, answer) = oneshot::channel();
            let start = owned(&store, &book, caller.clone(), says_called(called));
            let owner = tokio::spawn(own_start(start, reply));
            wait(saved).await;
            caller.cancel();
            let answer = if sent {
                Some(answer)
            } else {
                drop(answer);
                None
            };
            go.send(()).expect("the save waits");
            assert!(
                !was_called(heard).await,
                "sent {sent}: the run ran after the cancel"
            );
            let unread = owner_end(owner).await;
            drop(answer);
            assert!(unread.is_none(), "sent {sent}: {unread:?}");
            assert_eq!(book.calls(), [Call::Removed], "sent {sent}");
            assert_eq!(
                book.removed_ids(),
                [store.saves()[0].short_id.clone()],
                "sent {sent}"
            );
            assert_eq!(book.state(), Some(AgentState::Starting), "sent {sent}");
        }
    }

    /// The caller's token fires while what is taken is read, and the caller still waits: no
    /// save is tried, no run is called, no record is written, and the caller gets the refusal.
    /// Control: delete the `if !wanted()` check just before the save in `draw_and_save`; a
    /// save is then made.
    #[tokio::test]
    async fn a_cancel_during_the_read_before_a_save_tries_no_save() {
        let (at_read, (reading, go)) = hook();
        let store = Arc::new(FakeStore::new(saves_all));
        *store.before_taken.lock().expect("hook") = Some(at_read);
        let (book, _told) = FakeBook::new(false);
        let caller = CancelToken::new();
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, caller.clone(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(reading).await;
        caller.cancel();
        go.send(()).expect("the read waits");
        let refused = answered(answer).await;
        assert!(
            matches!(&refused, Err(AgentStartError::Cancelled)),
            "{refused:?}"
        );
        assert!(!was_called(heard).await, "the run ran after the cancel");
        let unread = owner_end(owner).await;
        assert!(unread.is_none(), "{unread:?}");
        assert!(
            store.saves().is_empty(),
            "a save was tried after the cancel"
        );
        assert!(book.calls().is_empty(), "{:?}", book.calls());
    }

    /// The caller goes away while the saved name is admitted: the handle finds no receiver, so
    /// the run is never called and this start's own record is removed, once. Control: delete
    /// `gone ||` from the gate in `drive`; the handle the failed send gave back keeps the
    /// agent's token unfired, so the run is called.
    #[tokio::test]
    async fn a_caller_gone_during_the_admission_runs_nothing_and_removes_its_record() {
        let (at_names, (reading, go)) = hook();
        let store = Arc::new(FakeStore::new(saves_all));
        *store.before_names.lock().expect("hook") = Some(at_names);
        let (book, _told) = FakeBook::new(false);
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, CancelToken::new(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(reading).await;
        drop(answer);
        go.send(()).expect("the admission waits");
        assert!(!was_called(heard).await, "the run ran with no caller");
        owner_end(owner).await;
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.removed_ids(), [store.saves()[0].short_id.clone()]);
        assert_eq!(book.state(), None);
    }

    /// As the test above, with a removal that fails: it is tried once, the record stays
    /// starting, the owner still ends, and the report it made, which nobody reads, carries the
    /// fault. Control: try the removal again when it fails; a second removal is then made.
    #[tokio::test]
    async fn a_failed_removal_after_the_caller_went_keeps_the_record_and_the_fault() {
        let (at_names, (reading, go)) = hook();
        let store = Arc::new(FakeStore::new(saves_all));
        *store.before_names.lock().expect("hook") = Some(at_names);
        let (book, _told) = FakeBook::new(false);
        book.fail_remove.store(true, Ordering::SeqCst);
        let (called, heard) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, CancelToken::new(), says_called(called));
        let owner = tokio::spawn(own_start(start, reply));
        wait(reading).await;
        drop(answer);
        go.send(()).expect("the admission waits");
        assert!(!was_called(heard).await, "the run ran with no caller");
        let unread = owner_end(owner).await.expect("nobody reads the report");
        assert!(
            matches!(unread.fault, Some(RecordFault::RemoveFailedStart(_))),
            "{:?}",
            unread.fault
        );
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.state(), Some(AgentState::Starting));
    }

    /// The control beside the test above: the handle reaches its caller, who holds it until the
    /// owner has ended and then drops it with its report unread. The run is called and never
    /// spawns, the removal fails and is tried once, and the record stays starting, as when the
    /// caller went away. The owner returns nothing here, since the report was sent to the live
    /// handle: the fault went with that unread report, and the warning logged at the failed
    /// removal is the only trace left. Control: make `drive` keep the report its send delivered
    /// (`Some(ran)` in place of `report.send(ran).err()`); the owner then returns it.
    #[tokio::test]
    async fn a_failed_removal_in_a_report_sent_and_dropped_unread_keeps_the_record() {
        let store = Arc::new(FakeStore::new(saves_all));
        let (book, _told) = FakeBook::new(false);
        book.fail_remove.store(true, Ordering::SeqCst);
        let (called, heard) = oneshot::channel();
        let run = move |_token: CancelToken, notice: Option<oneshot::Sender<()>>| {
            drop(notice);
            assert!(called.send(()).is_ok(), "the test listens");
            std::future::ready(run_end(ChildFate::NeverSpawned))
        };
        let (reply, answer) = oneshot::channel();
        let start = owned(&store, &book, CancelToken::new(), run);
        let owner = tokio::spawn(own_start(start, reply));
        let handle = answered(answer).await.expect("the handle");
        assert!(was_called(heard).await, "the run was never called");
        let unread = owner_end(owner).await;
        drop(handle);
        assert!(
            unread.is_none(),
            "the owner kept the delivered report: {unread:?}"
        );
        assert_eq!(book.calls(), [Call::Removed]);
        assert_eq!(book.removed_ids(), [store.saves()[0].short_id.clone()]);
        assert_eq!(book.state(), Some(AgentState::Starting));
    }

    /// The handle is sent, and the caller drops its receiver without reading it: the handle is
    /// dropped with it, its guard fires the agent's token, and the record is ended. Control:
    /// delete the `cancel()` in `StopOnDrop::drop`; the run's token then never fires.
    #[tokio::test]
    async fn a_handle_sent_and_dropped_unread_stops_its_agent() {
        let store = Arc::new(FakeStore::new(saves_all));
        let (book, mut told) = FakeBook::new(false);
        let (hand, taken) = oneshot::channel();
        let (reply, answer) = oneshot::channel();
        let run = move |token: CancelToken, notice: Option<oneshot::Sender<()>>| {
            until_stopped(token, notice, hand)
        };
        let start = owned(&store, &book, CancelToken::new(), run);
        let owner = tokio::spawn(own_start(start, reply));
        // The run is called only once the handle was sent.
        let token = the_runs_token(taken).await;
        assert_eq!(next_call(&mut told).await, Some(Call::Living));
        assert!(
            !token.is_cancelled(),
            "control: nothing stopped the run yet"
        );
        drop(answer);
        fires(&token, "the unread handle did not stop the run").await;
        assert_eq!(next_call(&mut told).await, Some(Call::Ended));
        owner_end(owner).await;
    }

    /// The caller drops a real start while its saved name is admitted: the owner still settles
    /// the start, so the starting record is removed, the program never runs, and the prepared
    /// tree is gone. Control: make the owner return at a failed hand-over in place of calling
    /// `drive`; the starting record then stays.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_dropped_during_its_admission_spawns_nothing_and_leaves_no_record() {
        let mut stores = stores().await;
        let ran = Arc::new(AtomicBool::new(false));
        stores.child = Child::Forbidden(Arc::clone(&ran));
        let program = stores.path("agent.sh");
        let (at_admission, (reached, go)) = hook();
        let slot = Arc::new(Mutex::new(Some(at_admission)));
        let admission: AdmissionRead = Box::new(move |_names: Vec<String>| -> AdmissionAnswer {
            let slot = Arc::clone(&slot);
            Box::pin(async move {
                hold(&slot).await;
                Admission::Admitted
            })
        });
        let started = Box::pin(start_admitted(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            all_free,
            CancelToken::new(),
            admission,
        ));
        let raced = tokio::time::timeout(
            Duration::from_secs(10),
            futures::future::select(started, reached),
        )
        .await
        .expect("the admission was never read");
        let Either::Right((heard, started)) = raced else {
            panic!("the start answered before its admission was read");
        };
        heard.expect("the admission read went away");
        let rows = records(&stores).await;
        assert_eq!(rows.len(), 1, "control: the record was saved: {rows:?}");
        assert_eq!(rows[0].state, AgentState::Starting, "{rows:?}");
        drop(started);
        go.send(()).expect("the admission read waits");
        until_supervisor_gone(&stores).await;
        let left = records(&stores).await;
        assert!(left.is_empty(), "{left:?}");
        assert!(!ran.load(Ordering::SeqCst), "the program ran");
        assert_eq!(
            run_trees(&stores),
            0,
            "the prepared tree outlived the start"
        );
    }

    /// A store with the `builder` type, in memory, and that type's id.
    async fn typed_store() -> (SettingsDb, String) {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let type_id = db
            .agent_type_upsert(None, &builder_type().stated())
            .await
            .expect("a stored type")
            .id;
        (db, type_id)
    }

    /// What `draw_agent` takes to draw a `builder` of `type_id` in `terminal`, with no host,
    /// admitting names through `admission`.
    fn draw_input(
        db: &SettingsDb,
        type_id: &str,
        terminal: Option<&str>,
        admission: AdmissionRead,
    ) -> DrawAgent {
        DrawAgent {
            settings: db.clone(),
            admission,
            type_id: type_id.to_owned(),
            terminal: terminal.map(str::to_owned),
            start_folder: "/runs/run/workspace".to_owned(),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: started_at(),
            host: None,
            name: None,
            take_over: None,
        }
    }

    /// The names records hold now.
    async fn held_names(db: &SettingsDb) -> BTreeSet<String> {
        db.agent_held_names().await.expect("held names")
    }

    /// A save refused because another record holds the terminal returns the refusal with no name
    /// and no id, and leaves no record and no given short id behind. The seam is the real save,
    /// which never draws a held terminal again. Control: the same draw in a free terminal returns
    /// a name and an id, and the record that holds them is already saved, as starting. Fails
    /// when a refused save returns a name or an id, or writes one.
    #[tokio::test]
    async fn a_failed_save_returns_no_name_and_no_id() {
        let (db, type_id) = typed_store().await;
        let first = NewAgentRecord {
            type_id: type_id.clone(),
            terminal: Some("t1".to_owned()),
            ..fill_fake(&fake_id(), DRAWN)
        };
        db.agent_record_save(&first).await.expect("first");
        let given = db.agent_short_ids_given().await.expect("given ids");

        let held_terminal = draw_input(&db, &type_id, Some("t1"), admit_sync(admit_all));
        let refusal = draw_agent(held_terminal)
            .await
            .expect_err("a held terminal refuses the save");
        let AgentStartError::Save(SettingsError::AgentRecordTaken { field, .. }) = &refusal else {
            panic!("a held terminal refuses the save: {refusal:?}");
        };
        assert_eq!(*field, "terminal");
        assert_eq!(held_names(&db).await, BTreeSet::from([DRAWN.to_owned()]));
        assert_eq!(db.agent_short_ids_given().await.expect("given ids"), given);

        let free_terminal = draw_input(&db, &type_id, Some("t2"), admit_sync(admit_all));
        let drawn = draw_agent(free_terminal)
            .await
            .expect("control: a free terminal draws");
        assert_eq!(drawn.name, "builder-2");
        let saved = db
            .agent_record_get(&drawn.short_id)
            .await
            .expect("read the record")
            .expect("control: the drawn id's record is saved");
        assert_eq!(saved.state, AgentState::Starting);
        assert!(saved.holds_name);
        assert_eq!(saved.agent.name, drawn.name);
    }

    /// Draws under `store` for the stored `builder` type, named `{type}-{n}`, with the given
    /// `name`, admitting names through `read`, as the owner task of `draw_agent` does.
    async fn draw_given<A>(
        store: &FakeStore<A>,
        name: &str,
        read: fn(&[String]) -> Admission,
    ) -> Result<NewAgentRecord, AgentStartError>
    where
        A: Fn(usize, &NewAgentRecord) -> Option<SettingsError>,
    {
        let (db, type_id) = typed_store().await;
        let input = DrawAgent {
            name: Some(name.to_owned()),
            ..draw_input(&db, &type_id, None, admit_sync(read))
        };
        draw_with(store, &input, &|| true)
            .await
            .map(|saved| saved.record)
    }

    /// A given name is saved exactly as given, under a rule with a counter, in one save with its
    /// own short id. Fails when the rule draws the name in place of the given one: change
    /// `Some(given) => given.to_owned(),` in `draw_and_save` to
    /// `Some(_) => readable_name_from_stored(naming.rule, naming.type_name, &taken.held)?,` and
    /// the record holds `builder-1`.
    #[tokio::test]
    async fn a_given_name_is_saved_exactly_with_a_new_short_id() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        let saved = draw_given(&store, "planner-x", admit_all)
            .await
            .expect("the given name is saved");
        assert_eq!(saved.name, "planner-x");
        assert_eq!(store.names(), ["planner-x"]);
        assert_eq!(saved.short_id, store.saves()[0].short_id);
        assert_eq!(store.reads(), 1);
    }

    /// A save refused because a record holds the given name refuses the start at once, after one
    /// read and one save, and draws no other name. Fails when a given name is drawn again as a
    /// drawn name is: in `draw_and_save`, change the `if naming.given.is_some() {` right after
    /// `Err(SettingsError::AgentRecordTaken { field: "name", .. }) =>` to `if false {`, and the
    /// start ends with `SavesUsedUp` after five saves.
    #[tokio::test]
    async fn a_given_name_refused_at_the_save_is_refused_and_nothing_is_drawn() {
        let store =
            FakeStore::new(|_, record: &NewAgentRecord| Some(taken_field("name", &record.name)));
        let refused = draw_given(&store, "planner-x", admit_all)
            .await
            .expect_err("a record holds the given name");
        assert!(
            matches!(
                &refused,
                AgentStartError::NameTaken { name, by: TakenBy::Agent } if name == "planner-x"
            ),
            "{refused:?}"
        );
        assert!(
            refused.to_string().contains("no other name was drawn"),
            "{refused}"
        );
        assert_eq!(store.names(), ["planner-x"]);
        assert_eq!(store.reads(), 1);
    }

    /// A given name that a serve holds: its one saved record is removed and the start is refused
    /// as already connected, with no second save. Fails when a given name a serve holds is
    /// drawn again: in `draw_and_save`, change the `if naming.given.is_some() {` just after
    /// `if admitted(store, &record, admit).await?` to `if false {`, and the start ends with
    /// `SavesUsedUp` after five saves.
    #[tokio::test]
    async fn a_given_name_a_serve_holds_is_refused_already_connected() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        let refused = draw_given(&store, "builder-1", builder_1_held)
            .await
            .expect_err("a serve holds the given name");
        assert!(
            matches!(
                &refused,
                AgentStartError::NameTaken { name, by: TakenBy::Board } if name == "builder-1"
            ),
            "{refused:?}"
        );
        assert!(
            refused.to_string().contains("already connected"),
            "{refused}"
        );
        assert_eq!(store.names(), ["builder-1"]);
        assert_eq!(store.removed(), [store.saves()[0].short_id.clone()]);
    }

    /// A save refused because its short id is taken draws a new short id and saves the same given
    /// name again. Fails when a taken short id under a given name refuses the start: in
    /// `draw_and_save`, change `}) => continue,` in the `"short_id"` arm to
    /// `}) if naming.given.is_none() => continue,`, and the start ends with `Save`.
    #[tokio::test]
    async fn a_taken_short_id_with_a_given_name_is_drawn_again() {
        let store = FakeStore::new(|at, record: &NewAgentRecord| {
            (at == 0).then(|| taken_field("short_id", record.short_id.as_str()))
        });
        let saved = draw_given(&store, "planner-x", admit_all)
            .await
            .expect("the second save");
        let saves = store.saves();
        assert_eq!(saves.len(), 2);
        assert_ne!(saves[0].short_id, saves[1].short_id);
        assert_eq!(store.names(), ["planner-x", "planner-x"]);
        assert_eq!(saved.name, "planner-x");
        assert_eq!(saved.short_id, saves[1].short_id);
    }

    /// A given name that is no board name is refused before any read of what is taken, and
    /// nothing is saved. Fails when the check is gone: in `draw_with`, change
    /// `given_name_valid(name)?;` to `let _ = name;`, and the store saves `Builder 1`.
    #[tokio::test]
    async fn a_given_name_that_is_no_board_name_is_refused_before_any_read_of_held_names() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        let refused = draw_given(&store, "Builder 1", admit_all)
            .await
            .expect_err("not a board name");
        assert!(
            matches!(&refused, AgentStartError::GivenNameInvalid { name } if name == "Builder 1"),
            "{refused:?}"
        );
        assert_eq!(store.reads(), 0);
        assert!(store.saves().is_empty());
    }

    /// The name Hylla's own notes are signed with is refused as a given name before any read, and
    /// nothing is saved: an agent of that name would read as Hylla itself on the board.
    ///
    /// Red: in `given_name_valid`, remove the check of `CORE_WRITER`.
    #[tokio::test]
    async fn the_name_hyllas_own_notes_are_signed_with_is_refused() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        for given in ["system", crate::agent_end::CORE_WRITER] {
            let refused = draw_given(&store, given, admit_all)
                .await
                .expect_err("the core's name");
            assert!(
                matches!(&refused, AgentStartError::GivenNameInvalid { name } if name == given),
                "{refused:?}"
            );
            assert!(refused.to_string().contains("signed"), "{refused}");
        }
        assert_eq!(store.reads(), 0);
        assert!(store.saves().is_empty());
        assert!(given_name_valid("system-2").is_ok(), "control");
    }

    /// A given name that starts with a hyphen is refused before any read, and nothing is saved.
    /// Fails when the hyphen check is gone: in `given_name_valid`, change
    /// `if name.starts_with('-') {` to `if false {`.
    #[tokio::test]
    async fn a_given_name_that_starts_with_a_hyphen_is_refused_before_any_read() {
        let store = FakeStore::new(|_, _: &NewAgentRecord| None);
        for given in ["-x", "--help"] {
            let refused = draw_given(&store, given, admit_all)
                .await
                .expect_err("a leading hyphen");
            assert!(
                matches!(&refused, AgentStartError::GivenNameHyphen { name } if name == given),
                "{refused:?}"
            );
        }
        assert_eq!(store.reads(), 0);
        assert!(store.saves().is_empty());
    }

    /// A refusal for a name held by a record of another type names that type
    /// and offers a launch of it only when the type can be named; with no type, it offers only
    /// another name.
    ///
    /// Red: in `launch_hint`, change `String::new` to `|| ", or launch type ?".to_owned()`.
    #[test]
    fn a_name_held_by_another_type_offers_its_type_only_when_named() {
        for (case, holder_type, want) in [
            (
                "named",
                Some("builder"),
                "which is of agent type builder, not coder. A launch takes over a name only for \
                 the type its record had. Nothing was saved. Give another name, or launch type \
                 builder.",
            ),
            (
                "unnamed",
                None,
                "which is of another agent type, not coder. A launch takes over a name only for \
                 the type its record had. Nothing was saved. Give another name.",
            ),
        ] {
            let err = AgentStartError::NameHeldByAnotherType {
                details: "terminal: none".into(),
                name: "ana".to_owned(),
                holder: ShortId::parse("aaaaaa").expect("a short id"),
                type_name: "coder".to_owned(),
                holder_type: holder_type.map(str::to_owned),
            };
            let words = err.to_string();
            assert!(
                words.ends_with(&format!("{want} terminal: none")),
                "{case}: {words}"
            );
        }
    }

    /// Red: check board admission only after the save ends the holder.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn lost_orch_draw_keeps_the_holder_until_the_board_is_free() {
        let (db, ty) = typed_store().await;
        let root = tempfile::tempdir().expect("root");
        let dirs = resolve_data_dirs(&cascade_at(root.path().to_str().expect("path")), None)
            .expect("private root");
        let hosts = dirs.agent_hosts().path.into_std_path_buf();
        let host = AgentHost::claim(&hosts).expect("host");
        let old = ShortId::parse("aaaaaa").expect("id");
        db.agent_record_save(&NewAgentRecord {
            type_id: ty.clone(),
            host: host.mark().map(|mut mark| {
                mark.boot = Some("older-boot".to_owned());
                mark
            }),
            ..fill_fake(&old, "orch1")
        })
        .await
        .expect("save");
        db.agent_record_mark_living(&old).await.expect("living");
        drop(host);
        assert_eq!(
            db.agent_records_lost_pass(&hosts, None)
                .await
                .expect("pass")
                .marked_lost
                .len(),
            1
        );
        let claim =
            hylla_settings::claim_board_name(dirs.board_sessions().path.as_std_path(), "orch1")
                .expect("board lock");
        let input = || DrawAgent {
            name: Some("orch1".to_owned()),
            take_over: Some(dirs.clone()),
            ..draw_input(&db, &ty, None, board_admission(&dirs).expect("admission"))
        };
        let err = draw_agent(input()).await.expect_err("board holds name");
        assert!(err.to_string().contains("board"), "{err}");
        assert_eq!(
            db.agent_record_get(&old)
                .await
                .expect("read")
                .expect("kept")
                .state,
            AgentState::Lost
        );
        drop(claim);
        assert_eq!(
            draw_agent(input()).await.expect("free").took_over_from,
            Some(old)
        );
    }

    /// A stand-in store whose save of a given name to take over saves as the inner store does,
    /// and answers that it ended the record `aaaaaa`.
    struct TookOverStore<A>(FakeStore<A>);

    impl<A> RecordStore for TookOverStore<A>
    where
        A: Fn(usize, &NewAgentRecord) -> Option<SettingsError>,
    {
        async fn taken(&self) -> Result<Taken, SettingsError> {
            self.0.taken().await
        }

        async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
            self.0.save(record).await
        }

        async fn save_taking_over(
            &self,
            record: &NewAgentRecord,
            _dirs: &DataDirs,
        ) -> Result<TakeOver, SettingsError> {
            self.0.save(record).await?;
            Ok(TakeOver::Saved(Some(
                ShortId::parse("aaaaaa").expect("a short id"),
            )))
        }

        async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
            self.0.names_of(name).await
        }

        async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
            self.0.remove_failed_start(short_id).await
        }
    }

    /// A start that took its given name over in the save and is then refused says so: the stop
    /// holds the name, the short id of the ended record and the refusal itself, and this
    /// start's record is removed. Each refusal after the save: the board holds the name, a lock
    /// could not be read, and the board's names could not be read.
    ///
    /// Red: in `draw_and_save`, change
    /// `let after_take_over = |source: AgentStartError| match &took_over_from {` to
    /// `let after_take_over = |source: AgentStartError| match &None::<ShortId> {`.
    #[tokio::test]
    async fn a_stop_after_a_name_was_taken_over_says_which_record_was_ended() {
        type Read = fn(&[String]) -> Admission;
        let held: Read = |_| Admission::Held {
            name: "ana".to_owned(),
        };
        let unread: Read = |_| Admission::NotAdmitted {
            name: None,
            why: HolderUnknown::Io {
                operation: "join lock read",
                code: None,
            },
        };
        for (case, read, names_fail) in [
            ("held on the board", held, false),
            ("a lock unread", unread, false),
            ("the board's names unread", admit_all as Read, true),
        ] {
            let store = TookOverStore(FakeStore::new(|_, _: &NewAgentRecord| None));
            store.0.names_fail.store(names_fail, Ordering::SeqCst);
            let naming = Naming {
                type_id: "type",
                rule: "{type}",
                type_name: "builder",
                given: Some("ana"),
                take_over: Some(&resolve_data_dirs(&cascade_at("/hosts"), None).expect("dirs")),
            };
            let mut n = 0_u32;
            let mut draw = || {
                n += 1;
                n
            };
            let admit = admit_sync(read);
            let refused = draw_and_save(&store, &naming, fill_fake, &mut draw, &|| true, &*admit)
                .await
                .expect_err(case);
            let AgentStartError::StoppedAfterTakeOver {
                name,
                took_over_from,
                source,
            } = &refused
            else {
                panic!("{case}: {refused:?}");
            };
            assert_eq!(
                (name.as_str(), took_over_from.as_str()),
                ("ana", "aaaaaa"),
                "{case}"
            );
            let inner = match &**source {
                AgentStartError::NameTaken {
                    by: TakenBy::Board, ..
                } => "held on the board",
                AgentStartError::NotAdmitted { .. } => "a lock unread",
                AgentStartError::NamesUnreadAfterSave(_) => "the board's names unread",
                other => panic!("{case}: {other:?}"),
            };
            assert_eq!(inner, case);
            assert!(
                refused
                    .to_string()
                    .contains("this start took the name ana over from agent record aaaaaa"),
                "{case}: {refused}"
            );
            assert_eq!(
                store.0.removed(),
                [store.0.saves()[0].short_id.clone()],
                "{case}"
            );
        }
    }

    /// A draw whose owner task ends before it answers says which record its
    /// save ended, when the save took a name over, and only that the owner was lost otherwise.
    ///
    /// Red: in `answer_of`, change `Err(_) | Ok(()) => Err(owner_lost(took_over)),` to
    /// `Err(_) | Ok(()) => Err(AgentStartError::OwnerLost),`.
    #[tokio::test]
    async fn an_owner_lost_after_a_take_over_says_which_record_was_ended() {
        for (case, took) in [("a take-over saved", true), ("no take-over", false)] {
            let slot = Arc::new(TookOverSlot::new());
            let (reply, answer) = oneshot::channel::<Result<DrawnAgent, AgentStartError>>();
            let (taken, _heard) = oneshot::channel();
            let noted = Arc::clone(&slot);
            let owner = tokio::spawn(async move {
                if took {
                    let old = ShortId::parse("aaaaaa").expect("a short id");
                    noted.set(("ana".to_owned(), old)).expect("set once");
                }
                // The owner ends before it answers, as at runtime shutdown.
                drop(reply);
            });
            let err = answer_of(owner, answer, taken, &slot)
                .await
                .expect_err(case);
            match (&err, took) {
                (
                    AgentStartError::StoppedAfterTakeOver {
                        name,
                        took_over_from,
                        source,
                    },
                    true,
                ) => {
                    assert_eq!(
                        (name.as_str(), took_over_from.as_str()),
                        ("ana", "aaaaaa"),
                        "{case}"
                    );
                    assert!(
                        matches!(**source, AgentStartError::OwnerLost),
                        "{case}: {err:?}"
                    );
                }
                (AgentStartError::OwnerLost, false) => {}
                _ => panic!("{case}: {err:?}"),
            }
        }
    }

    /// Draws a given name through a store that notes a take-over over `inner`, and gives what
    /// it noted.
    async fn noted_take_over<S: RecordStore>(inner: &S) -> Option<(String, ShortId)> {
        let slot = TookOverSlot::new();
        let store = NotingTakeOver {
            store: inner,
            took_over: &slot,
        };
        let naming = Naming {
            type_id: "type",
            rule: "{type}",
            type_name: "builder",
            given: Some("ana"),
            take_over: Some(&resolve_data_dirs(&cascade_at("/hosts"), None).expect("dirs")),
        };
        let mut n = 0_u32;
        let mut draw = || {
            n += 1;
            n
        };
        let admit = admit_sync(admit_all);
        draw_and_save(&store, &naming, fill_fake, &mut draw, &|| true, &*admit)
            .await
            .expect("the draw saves");
        slot.into_inner()
    }

    /// The store an owner task draws through keeps the name and the ended record of a save that
    /// took a name over, and nothing for a save that took none.
    ///
    /// Red: in `NotingTakeOver::save_taking_over`, return the save's answer without setting
    /// `took_over`.
    #[tokio::test]
    async fn the_owner_s_store_keeps_a_take_over_its_save_made() {
        let took =
            noted_take_over(&TookOverStore(FakeStore::new(|_, _: &NewAgentRecord| None))).await;
        let old = ShortId::parse("aaaaaa").expect("a short id");
        assert_eq!(took, Some(("ana".to_owned(), old)));
        let plain = noted_take_over(&FakeStore::new(|_, _: &NewAgentRecord| None)).await;
        assert_eq!(plain, None);
    }

    /// The real store. Its first read of what is taken waits, once read, until the other draw
    /// sharing `meet` has read too, so both draws read before either saves. Later reads go
    /// straight through.
    struct MeetAfterFirstRead<'a> {
        db: &'a SettingsDb,
        meet: Arc<tokio::sync::Barrier>,
        met: AtomicBool,
    }

    impl RecordStore for MeetAfterFirstRead<'_> {
        async fn taken(&self) -> Result<Taken, SettingsError> {
            let taken = self.db.taken().await;
            if !self.met.swap(true, Ordering::SeqCst) {
                self.meet.wait().await;
            }
            taken
        }

        async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
            self.db.save(record).await
        }

        async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
            self.db.names_of(name).await
        }

        async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
            RecordStore::remove_failed_start(self.db, short_id).await
        }
    }

    /// Two draws of one type at once, each reading what is taken before either saves, return two
    /// names and two short ids, and both records hold their names: the save that comes second is
    /// refused its name and draws the next. Control: make the `field: "name"` arm of
    /// `draw_and_save` return its error; the second draw then fails with
    /// `Save(AgentRecordTaken { field: "name", .. })`.
    #[tokio::test]
    async fn two_draws_at_once_never_return_the_same_name_or_id() {
        let (db, type_id) = typed_store().await;
        let meet = Arc::new(tokio::sync::Barrier::new(2));
        let store = || MeetAfterFirstRead {
            db: &db,
            meet: Arc::clone(&meet),
            met: AtomicBool::new(false),
        };
        let (one, two) = (store(), store());
        let first = draw_input(&db, &type_id, None, admit_sync(admit_all));
        let second = draw_input(&db, &type_id, None, admit_sync(admit_all));
        let wanted = || true;
        let (a, b) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                draw_with(&one, &first, &wanted),
                draw_with(&two, &second, &wanted)
            )
        })
        .await
        .expect("both draws met at their first read and answered");
        let (a, b) = (
            a.expect("the first draw").record,
            b.expect("the second draw").record,
        );
        let names = BTreeSet::from([a.name.clone(), b.name.clone()]);
        assert_eq!(
            names,
            BTreeSet::from(["builder-1".to_owned(), "builder-2".to_owned()])
        );
        assert_ne!(a.short_id, b.short_id);
        assert_eq!(held_names(&db).await, names);
    }

    /// An admission read that says through `at` that it was reached, holds until the test lets
    /// it go on, and then admits the name.
    fn held_admission(at: Hook) -> AdmissionRead {
        let slot = Arc::new(Mutex::new(Some(at)));
        Box::new(move |_names: Vec<String>| -> AdmissionAnswer {
            let slot = Arc::clone(&slot);
            Box::pin(async move {
                hold(&slot).await;
                Admission::Admitted
            })
        })
    }

    /// Races `draw` against `reached`, waited for at most 10 s, and gives the draw back once its
    /// admission was reached.
    async fn at_admission<F: Future + Unpin>(draw: F, reached: oneshot::Receiver<()>) -> F {
        let raced = tokio::time::timeout(
            Duration::from_secs(10),
            futures::future::select(draw, reached),
        )
        .await
        .expect("the admission was never read");
        let Either::Right((heard, draw)) = raced else {
            panic!("the draw answered before its admission was read");
        };
        heard.expect("the admission read went away");
        draw
    }

    /// A caller that drops its draw while the saved name is admitted leaves no record: the owner
    /// task settles the draw, finds nobody to give the name and the id to, and removes the
    /// record. Control, run first on a store of its own: the same draw run inline, with no owner
    /// task, and dropped at the same point, leaves its record starting and holding its name.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_caller_that_goes_away_leaves_no_record() {
        let (db, type_id) = typed_store().await;
        let (at, (reached, _go)) = hook();
        let input = draw_input(&db, &type_id, None, held_admission(at));
        let wanted = || true;
        let inline = at_admission(Box::pin(draw_with(&db, &input, &wanted)), reached).await;
        drop(inline);
        assert_eq!(held_names(&db).await, BTreeSet::from([DRAWN.to_owned()]));
        let kept = db
            .agent_record_holding_name(DRAWN)
            .await
            .expect("read the record")
            .expect("control: the inline draw's record stays");
        assert_eq!(kept.state, AgentState::Starting);

        let (db, type_id) = typed_store().await;
        let (at, (reached, go)) = hook();
        let input = draw_input(&db, &type_id, None, held_admission(at));
        let drawn = at_admission(Box::pin(draw_agent(input)), reached).await;
        let saved = db
            .agent_record_holding_name(DRAWN)
            .await
            .expect("read the record")
            .expect("control: the record was saved before the caller went");
        drop(drawn);
        go.send(()).expect("the admission read waits");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !held_names(&db).await.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the record of a draw nobody received was never removed");
        let left = db
            .agent_record_get(&saved.agent.short_id)
            .await
            .expect("read the record");
        assert_eq!(left, None);
    }

    /// The owner task, the reply's receiver and the taken word's sender of one draw.
    type SentPair = (
        tokio::task::JoinHandle<()>,
        oneshot::Receiver<Result<DrawnAgent, AgentStartError>>,
        oneshot::Sender<()>,
    );

    /// Starts `own_draw` with both channel ends in the test's hands, and waits at most 10 s until
    /// the owner has sent its pair.
    async fn sent_pair(db: &SettingsDb, type_id: &str) -> SentPair {
        let (reply, answer) = oneshot::channel();
        let (taken, heard_taken) = oneshot::channel();
        let input = draw_input(db, type_id, None, admit_sync(admit_all));
        let owner = tokio::spawn(own_draw(input, reply, heard_taken, Arc::default()));
        tokio::time::timeout(Duration::from_secs(10), async {
            while answer.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the owner never sent its pair");
        (owner, answer, taken)
    }

    /// Waits at most 5 s for the owner task to end.
    async fn owner_ends(owner: tokio::task::JoinHandle<()>) {
        tokio::time::timeout(Duration::from_secs(5), owner)
            .await
            .expect("the owner task never ended")
            .expect("the owner task panicked");
    }

    /// A pair the owner sent but the caller never took leaves no record and no held name.
    /// Control, on a store of its own: the caller takes the pair and says so, and the record
    /// stays starting and holding its name. Fails when `own_draw` returns right after a send
    /// that went through.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pair_sent_but_never_received_leaves_no_record() {
        let (db, type_id) = typed_store().await;
        let (owner, answer, taken) = sent_pair(&db, &type_id).await;
        let drawn = answer
            .await
            .expect("the owner sent")
            .expect("control: the draw gives a pair");
        taken.send(()).expect("the owner waits for the word");
        owner_ends(owner).await;
        let kept = db
            .agent_record_get(&drawn.short_id)
            .await
            .expect("read the record")
            .expect("control: a taken pair's record stays");
        assert_eq!(kept.state, AgentState::Starting);
        assert!(kept.holds_name);
        assert_eq!(kept.agent.name, drawn.name);
        assert_eq!(held_names(&db).await, BTreeSet::from([drawn.name.clone()]));

        let (db, type_id) = typed_store().await;
        let (owner, answer, taken) = sent_pair(&db, &type_id).await;
        assert_eq!(
            held_names(&db).await,
            BTreeSet::from([DRAWN.to_owned()]),
            "control: the record was saved before the pair went unread"
        );
        drop(answer);
        drop(taken);
        owner_ends(owner).await;
        assert!(held_names(&db).await.is_empty());
        let left = db
            .agent_record_holding_name(DRAWN)
            .await
            .expect("read the record");
        assert_eq!(left, None);
    }

    /// With no lock answer on this platform, the real read over a start's data root refuses
    /// every name. Fails when a platform with no answer is read as free.
    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn with_no_lock_answer_every_name_is_refused() {
        let stores = stores().await;
        let read = board_admission(&stores.dirs).expect("the folder");
        assert_eq!(
            read(vec!["builder-1".to_owned()]).await,
            Admission::NotAdmitted {
                name: None,
                why: HolderUnknown::UnsupportedPlatform
            }
        );
    }

    /// The start against real serves' locks and a real store. The lock read answers only on
    /// macOS.
    #[cfg(target_os = "macos")]
    mod locks {
        use hylla_settings::{claim_board_name, claim_living_board_name};

        use super::*;

        /// A store with the `builder` type, and the real admission read over a board sessions
        /// folder that [`board_admission`] made, all under one temp folder.
        struct Real {
            _dir: tempfile::TempDir,
            sessions: std::path::PathBuf,
            db: SettingsDb,
            type_id: String,
            admission: AdmissionRead,
        }

        async fn real() -> Real {
            let dir = tempfile::tempdir().expect("tempdir");
            let base = dir.path().to_str().expect("a utf8 temp folder");
            let dirs = resolve_data_dirs(&cascade_at(base), None).expect("data dirs");
            let sessions = dirs.board_sessions().path.into_std_path_buf();
            assert!(!sessions.exists(), "control: a fresh root has no folder");
            let db = SettingsDb::open_in_memory().await.expect("open");
            let type_id = db
                .agent_type_upsert(None, &builder_type().stated())
                .await
                .expect("a stored type")
                .id;
            let admission = board_admission(&dirs).expect("the folder");
            Real {
                _dir: dir,
                sessions,
                db,
                type_id,
                admission,
            }
        }

        /// Draws and saves under `store` as a `builder` under `rule`, through the real read.
        async fn draw_real<S: RecordStore>(
            store: &S,
            real: &Real,
            rule: &str,
        ) -> Result<NewAgentRecord, AgentStartError> {
            draw_typed(store, &real.type_id, rule, &*real.admission).await
        }

        async fn held(db: &SettingsDb) -> BTreeSet<String> {
            db.agent_held_names().await.expect("held names")
        }

        fn free(real: &Real, name: &str) {
            drop(claim_board_name(&real.sessions, name).expect("no lock is held"));
        }

        /// The real store, holding the start at its hook once its save committed and before it
        /// reads the locks. The hook holds once.
        struct Paused<'a> {
            db: &'a SettingsDb,
            before_read: Mutex<Option<Hook>>,
        }

        impl RecordStore for Paused<'_> {
            async fn taken(&self) -> Result<Taken, SettingsError> {
                self.db.taken().await
            }

            async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError> {
                self.db.save(record).await
            }

            async fn names_of(&self, name: &str) -> Result<Vec<String>, SettingsError> {
                hold(&self.before_read).await;
                self.db.names_of(name).await
            }

            async fn remove_failed_start(&self, short_id: &ShortId) -> Result<(), SettingsError> {
                RecordStore::remove_failed_start(self.db, short_id).await
            }
        }

        /// A fresh data root admits a name no serve ever claimed, and the read leaves the
        /// folder as the start's composition made it. Fails when the folder is not made before
        /// the read, since an absent folder is not admitted.
        #[tokio::test]
        async fn a_fresh_root_admits_a_name_no_serve_ever_claimed() {
            let real = real().await;
            let saved = draw_real(&real.db, &real, "{type}-{n}")
                .await
                .expect("a fresh name starts");
            assert_eq!(saved.name, "builder-1");
            assert_eq!(
                held(&real.db).await,
                BTreeSet::from(["builder-1".to_owned()])
            );
            let left = std::fs::read_dir(&real.sessions)
                .expect("the folder")
                .count();
            assert_eq!(left, 0, "the read made a file");
        }

        /// A serve bound first: a start drawing its name backs off and takes the next number.
        /// Once the serve lets the name go, the next start takes it. Fails when a start keeps
        /// a name a living serve holds, or a released name stays refused.
        #[tokio::test]
        async fn a_serve_bound_first_moves_the_start_on_and_a_released_name_is_taken() {
            let real = real().await;
            let serve = claim_living_board_name(&real.db, &real.sessions, "builder-1", "builder-1")
                .await
                .expect("the serve binds first");
            let saved = draw_real(&real.db, &real, "{type}-{n}")
                .await
                .expect("the next number");
            assert_eq!(saved.name, "builder-2");
            assert_eq!(
                held(&real.db).await,
                BTreeSet::from(["builder-2".to_owned()])
            );
            drop(serve);
            let saved = draw_real(&real.db, &real, "{type}-{n}")
                .await
                .expect("the released name");
            assert_eq!(saved.name, "builder-1");
        }

        /// A name an ended record freed is taken again. Fails when an ended record keeps its
        /// name from the admission.
        #[tokio::test]
        async fn a_name_freed_by_an_ended_record_is_taken_again() {
            let real = real().await;
            let first = draw_real(&real.db, &real, "{type}-{n}")
                .await
                .expect("the first start");
            real.db
                .agent_record_mark_living(&first.short_id)
                .await
                .expect("living");
            real.db
                .agent_record_mark_ended(&first.short_id, OffsetDateTime::UNIX_EPOCH)
                .await
                .expect("ended");
            let again = draw_real(&real.db, &real, "{type}-{n}")
                .await
                .expect("the freed name");
            assert_eq!(again.name, "builder-1");
            assert_ne!(again.short_id, first.short_id);
        }

        /// A serve holding one spelling of a session stops a start under the other, both ways:
        /// one started before the alias still holds the old name's lock. Fails when only the
        /// drawn spelling's lock is read.
        #[tokio::test]
        async fn a_serve_under_one_spelling_stops_a_start_under_the_other() {
            let real = real().await;
            real.db
                .setting_set(
                    hylla_settings::BOARD_ALIASES_KEY,
                    &json!({"aliases": {"b-old": "b-new"}}),
                )
                .await
                .expect("aliases");
            for (serve, rule) in [("b-old", "b-new"), ("b-new", "b-old")] {
                let lock = claim_board_name(&real.sessions, serve).expect("the serve's lock");
                let refused = draw_real(&real.db, &real, rule)
                    .await
                    .expect_err("another spelling is held");
                assert!(
                    matches!(
                        &refused,
                        AgentStartError::Name(StoredNameError::Name(
                            hylla_settings::NameError::InUse { name }
                        )) if name == rule
                    ),
                    "{serve} {rule}: {refused:?}"
                );
                assert!(held(&real.db).await.is_empty(), "{serve} {rule}");
                drop(lock);
            }
        }

        /// With the board's own alias resolution and every lock free: a rule that draws the
        /// older name is refused and leaves no record, and a rule that draws the current name
        /// of the same session is admitted. Fails when the older name is admitted, or when a
        /// current name is refused only because it has an older one.
        #[tokio::test]
        async fn an_older_name_is_refused_and_its_current_name_is_admitted() {
            let real = real().await;
            real.db
                .setting_set(
                    hylla_settings::BOARD_ALIASES_KEY,
                    &json!({"aliases": {"b-old": "b-new"}}),
                )
                .await
                .expect("aliases");
            let refused = draw_real(&real.db, &real, "b-old")
                .await
                .expect_err("an older name of another session");
            assert!(
                matches!(
                    &refused,
                    AgentStartError::Name(StoredNameError::Name(
                        hylla_settings::NameError::InUse { name }
                    )) if name == "b-old"
                ),
                "{refused:?}"
            );
            assert!(held(&real.db).await.is_empty());
            let saved = draw_real(&real.db, &real, "b-new")
                .await
                .expect("the current name, every lock free");
            assert_eq!(saved.name, "b-new");
        }

        /// A lock that cannot be read refuses the start and leaves no record. Fails when an
        /// unreadable lock admits, or the refused record stays.
        #[tokio::test]
        async fn an_unreadable_lock_refuses_and_leaves_no_record() {
            let real = real().await;
            std::fs::create_dir(real.sessions.join("builder-1.lock")).expect("folder fixture");
            let refused = draw_real(&real.db, &real, "{type}-{n}")
                .await
                .expect_err("not proven free");
            assert!(
                matches!(
                    &refused,
                    AgentStartError::NotAdmitted {
                        why: HolderUnknown::NotRegular,
                        ..
                    }
                ),
                "{refused:?}"
            );
            let left = real.db.agent_record_list(None).await.expect("records");
            assert!(left.items.is_empty(), "{:?}", left.items);
        }

        /// A serve that binds once a start's record is committed, before the start reads the
        /// locks, binds: a serve consults no record to claim its name. The start then finds the lock held, removes
        /// its record and draws the next number, so only the serve holds the name. Fails when a
        /// serve reads the records, or a start keeps a name whose lock it found held.
        #[tokio::test]
        async fn a_serve_binding_after_a_start_saved_binds_and_the_start_moves_on() {
            let real = real().await;
            let (at_read, (saved, go)) = hook();
            let paused = Paused {
                db: &real.db,
                before_read: Mutex::new(Some(at_read)),
            };
            let serve = async {
                wait(saved).await;
                let bound =
                    claim_living_board_name(&real.db, &real.sessions, "builder-1", "builder-1")
                        .await;
                go.send(()).expect("the start waits");
                bound
            };
            let (started, bound) = tokio::join!(draw_real(&paused, &real, "{type}-{n}"), serve);
            let bound = bound.expect("the serve binds over a start's committed record");
            assert_eq!(bound.name(), "builder-1");
            assert_eq!(
                started.expect("the start drew the next number").name,
                "builder-2"
            );
            assert_eq!(
                held(&real.db).await,
                BTreeSet::from(["builder-2".to_owned()])
            );
            drop(bound);
            free(&real, "builder-1");
        }

        /// The real start through the real read: a name a serve holds is passed over, the
        /// agent runs under the next one, and its record ends. Fails when the start does not
        /// read the locks it is given.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_start_passes_over_a_name_a_serve_holds() {
            let stores = stores().await;
            let sessions = stores.dirs.board_sessions().path.into_std_path_buf();
            let serve = claim_board_name(&sessions, "builder-1").expect("the serve's lock");
            let program = stores.path("agent.sh");
            let admission = board_admission(&stores.dirs).expect("the folder");
            let handle = start_admitted(
                &stores,
                route(&program, 30_000),
                &stores.type_id,
                all_free,
                CancelToken::new(),
                admission,
            )
            .await
            .expect("started");
            assert_eq!(handle.name(), "builder-2");
            let report = handle.finished().await.expect("a report");
            report.ended.expect("the end ran").expect("ended");
            drop(serve);
        }
    }

    /// The decision table: only a start never spawned and never living is removed, only a
    /// reaped leader whose record is living is ended, and every other case is left alone.
    #[test]
    fn the_fate_and_the_living_write_choose_one_step() {
        use ChildFate::{LeaderReaped, NeverSpawned, Unconfirmed};
        for (fate, living, want) in [
            (NeverSpawned, Living::NotTried, AtFate::RemoveFailedStart),
            (NeverSpawned, Living::Written, AtFate::Leave),
            (NeverSpawned, Living::Failed, AtFate::Leave),
            (LeaderReaped, Living::Written, AtFate::End),
            (LeaderReaped, Living::Failed, AtFate::Leave),
            (LeaderReaped, Living::NotTried, AtFate::Leave),
            (Unconfirmed, Living::Written, AtFate::Leave),
            (Unconfirmed, Living::Failed, AtFate::Leave),
            (Unconfirmed, Living::NotTried, AtFate::Leave),
        ] {
            assert_eq!(at_fate(fate, living), want, "{fate:?} {living:?}");
        }
        assert!(!did_spawn(NeverSpawned));
        assert!(did_spawn(LeaderReaped) && did_spawn(Unconfirmed));
    }
}
