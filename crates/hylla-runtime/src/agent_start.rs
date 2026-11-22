//! Agent start: one agent program started headless for one prompt, recorded while it lives, and
//! recorded as ended once its process is gone.
//!
//! This is no provenance check. `start_agent` takes a route and a request that an existing
//! workflow path built. It mints no authority, and it never falls back to driving the engine
//! directly. A production entry stays blocked until it can establish a workflow's authority.
//!
//! The record keeps the caller contract of the settings repo for agent records: the short id is
//! used outside the database only after its save has committed. One supervisor task owns the
//! run and drives it to its fate. Nothing else ends that task: not a dropped handle, not a lost
//! receiver, not a failed record write. A stop goes through the cancel token and nothing else.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no production caller until one can establish a workflow's authority; card \
                  lt-b15a-one-headless-agent-for-one-task-recorded-and-ended-2026-11-21"
    )
)]

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::time::SystemTime;

use hylla_harness::{AgentRoute, AgentRunEnd, ChildFate, WorkflowAgentSpawner};
use hylla_settings::{
    NewAgentRecord, SettingsDb, SettingsError, ShortId, ShortIdError, StoredNameError,
    readable_name_from_stored, short_id as draw_short_id,
};
use hylla_work::queue_holder::HolderObservation;
use hylla_work::{Author, EndedMarks, WorkGraph};
use hylla_workflow::{AgentOutcome, AgentSpawnError, AgentSpawnRequest, CancelToken};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::agent_end::{AgentEndError, AgentEnded, EndPolicy, agent_has_ended, record_has_ended};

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
    /// The caller's cancel token. Cancelling it asks the engine to end the agent's process
    /// group, as a stop through the handle does. Everything that shares the token stops with
    /// it, so a caller that wants to stop this agent alone passes a token of its own.
    pub(crate) cancel: CancelToken,
}

/// Why no agent was started. Each refusal comes before any process starts.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AgentStartError {
    /// The spawner could not make the run ready. No record exists and no short id was drawn.
    #[error("the run could not be made ready")]
    Prepare(#[source] AgentSpawnError),
    /// No stored agent type has the id. The prepared run was dropped, and its tree with it.
    #[error("no stored agent type has the id {type_id:?}")]
    UnknownAgentType {
        /// The id the caller gave.
        type_id: String,
    },
    /// The stored type, the given short ids or the held names could not be read.
    #[error("the stored agent facts could not be read")]
    Read(#[source] SettingsError),
    /// No free short id could be drawn.
    #[error(transparent)]
    ShortId(#[from] ShortIdError),
    /// The stored naming rule gave no name.
    #[error(transparent)]
    Name(#[from] StoredNameError),
    /// The record could not be saved. The prepared run was dropped, and its tree with it.
    #[error("the agent's record could not be saved")]
    Save(#[source] SettingsError),
    /// Each save found the drawn name or short id taken by a start that saved first, as many
    /// times as a start may save. The prepared run was dropped, and its tree with it.
    #[error("no free name or short id for agent type {type_id:?} after {tries} saves")]
    SavesUsedUp {
        /// The id of the agent type.
        type_id: String,
        /// How many saves were refused.
        tries: u32,
    },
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
    /// [`agent_has_ended`] returned: when its marks say the name is held again, nothing was
    /// marked, so call it again later. Under [`EndMode::RecordOnly`] its marks are empty, since
    /// the board was not read.
    pub(crate) ended: Option<Result<AgentEnded, AgentEndError>>,
}

/// The supervisor stopped before it sent its report: a panic inside the run, the lock read or
/// the clock, or a runtime shutting down. The record is left as it stood then, and the caller
/// cannot tell which write ran.
#[derive(Debug, thiserror::Error)]
#[error("the agent's supervisor stopped before it sent its report")]
pub(crate) struct SupervisorLost;

/// A started agent: its short id and name, the caller's token that stops it, and the receiver of
/// its report. Dropping the handle drops the receiver only; the run still goes on to its fate.
pub(crate) struct AgentHandle {
    short_id: ShortId,
    name: String,
    cancel: CancelToken,
    report: oneshot::Receiver<AgentRunReport>,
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

    /// Asks the run to stop through the caller's cancel token, the same as the caller cancelling
    /// it. The engine ends the agent's process group, and the run still reaches its fate and its
    /// report. Everything else that shares the token stops too.
    pub(crate) fn stop(&self) {
        self.cancel.cancel();
    }

    /// Waits for the run's report.
    ///
    /// # Errors
    /// [`SupervisorLost`] when the supervisor stopped before it sent the report.
    pub(crate) async fn finished(self) -> Result<AgentRunReport, SupervisorLost> {
        self.report.await.map_err(|_closed| SupervisorLost)
    }
}

/// Starts the agent program of `start.route` headless for its one prompt, records the agent, and
/// returns at once with a handle.
///
/// The run is prepared first; a failure there leaves no record and draws no short id. Then the
/// stored type gives the name, a short id is drawn against every id given, and the record is
/// saved as starting, as [`draw_and_save`] says. Its start folder is the prepared run's own
/// workspace, which Hylla made for this run. The run's end removes or keeps that tree, so the
/// stored path may name a folder that is gone.
///
/// One supervisor task then owns the run. It marks the record living once the program spawned,
/// and once the process is gone it records the agent's end as `start.end.mode` says. A start
/// whose program never spawned has its record removed instead.
///
/// # Errors
/// [`AgentStartError`]: each refusal comes before any process starts, and one after the prepare
/// drops the prepared run, which removes its tree.
pub(crate) async fn start_agent<L, C>(
    spawner: &WorkflowAgentSpawner,
    start: AgentStart<L, C>,
) -> Result<AgentHandle, AgentStartError>
where
    L: Fn(&[String]) -> HolderObservation + Send + Sync + 'static,
    C: Fn() -> SystemTime + Send + Sync + 'static,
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
    let fill = |short_id: &ShortId, name: &str| NewAgentRecord {
        short_id: short_id.clone(),
        name: name.to_owned(),
        type_id: type_id.clone(),
        terminal: None,
        start_folder: start_folder.clone(),
        hylla_made_start_folder: true,
        working_folder: None,
        started_at: started_at.into(),
    };
    let declared = &agent_type.declaration;
    let naming = Naming {
        type_id: &type_id,
        rule: &declared.naming_rule,
        type_name: &declared.name,
    };
    let mut draw = || Uuid::new_v4().as_fields().0;
    let NewAgentRecord { short_id, name, .. } =
        draw_and_save(&settings, &naming, fill, &mut draw).await?;
    let book = StoredBook {
        settings,
        work,
        end,
    };
    Ok(launch(
        book,
        short_id,
        name,
        cancel,
        move |token, spawned| prepared.run(token, spawned),
    ))
}

/// How many saves one start makes at most. A save refused because a start that saved first
/// took the drawn name or short id is drawn and saved again, up to this count.
const SAVE_TRIES: u32 = 5;

/// What a draw must not give, read at one moment.
#[derive(Debug, Clone, Default)]
struct Taken {
    /// Every short id ever given.
    given: BTreeSet<ShortId>,
    /// The names starting and living agents hold.
    held: BTreeSet<String>,
}

/// The reads and the save of a start's draw. It is private so a test can stand in for the
/// store; [`SettingsDb`] is the one real implementation.
trait RecordStore {
    /// What a draw must not give.
    async fn taken(&self) -> Result<Taken, SettingsError>;

    /// Saves the record as starting.
    async fn save(&self, record: &NewAgentRecord) -> Result<(), SettingsError>;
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
}

/// The stored type's facts a draw needs.
struct Naming<'a> {
    /// The id of the stored type, which a refusal names.
    type_id: &'a str,
    /// The type's naming rule, as stored.
    rule: &'a str,
    /// The type's name, which fills the rule's `{type}` slot.
    type_name: &'a str,
}

/// Draws a short id and a name, and saves the record `fill` makes of them. Returns the saved
/// record.
///
/// Each try reads what is taken again first. A save refused because the drawn name or short id
/// was taken by a start that saved first is tried again, at most [`SAVE_TRIES`] saves in all.
/// Any other refusal returns at once. The caller starts nothing before this returns a saved
/// record.
///
/// A rule with no counter gives one name. Once a rival saved it, the next read finds it held,
/// and the draw refuses with [`AgentStartError::Name`] before a second save.
///
/// # Errors
/// [`AgentStartError::Read`], [`AgentStartError::ShortId`] or [`AgentStartError::Name`] when a
/// read or a draw fails; [`AgentStartError::Save`] for a save refused for any other reason than a
/// taken name or short id; [`AgentStartError::SavesUsedUp`] once every save was refused so.
async fn draw_and_save<S, F>(
    store: &S,
    naming: &Naming<'_>,
    fill: F,
    draw: &mut impl FnMut() -> u32,
) -> Result<NewAgentRecord, AgentStartError>
where
    S: RecordStore,
    F: Fn(&ShortId, &str) -> NewAgentRecord,
{
    for _ in 0..SAVE_TRIES {
        let taken = store.taken().await.map_err(AgentStartError::Read)?;
        let short_id = draw_short_id(&taken.given, draw)?;
        let name = readable_name_from_stored(naming.rule, naming.type_name, &taken.held)?;
        let record = fill(&short_id, &name);
        match store.save(&record).await {
            Ok(()) => return Ok(record),
            Err(SettingsError::AgentRecordTaken {
                field: "name" | "short_id",
                ..
            }) => {}
            Err(err) => return Err(AgentStartError::Save(err)),
        }
    }
    Err(AgentStartError::SavesUsedUp {
        type_id: naming.type_id.to_owned(),
        tries: SAVE_TRIES,
    })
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

    /// Records the agent's end once its process is gone.
    fn has_ended(
        &self,
        short_id: &ShortId,
    ) -> impl Future<Output = Result<AgentEnded, AgentEndError>> + Send;
}

/// The stores the record and the board live in, with the caller's terms for the end.
struct StoredBook<L, C> {
    settings: SettingsDb,
    work: Arc<WorkGraph>,
    end: EndTerms<L, C>,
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
                    marks: EndedMarks::default(),
                })
            }
        }
    }
}

/// Starts the one supervisor task that owns `run`, and returns the handle at once.
///
/// `run` gets `cancel`, the caller's token that the handle also holds, and the spawn notice. It
/// must fire or drop the notice by the time its future ends, as
/// [`hylla_harness::PreparedAgentRun::run`] does.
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
    let (report_tx, report_rx) = oneshot::channel();
    let run_cancel = cancel.clone();
    let run_id = short_id.clone();
    // Dropping the join handle detaches the task; it does not stop it.
    drop(tokio::spawn(async move {
        let report = supervise(&book, &run_id, run, run_cancel).await;
        // WHY: a dropped handle drops only the receiver; the run has reached its fate anyway.
        let _ = report_tx.send(report);
    }));
    AgentHandle {
        short_id,
        name,
        cancel,
        report: report_rx,
    }
}

/// Drives `run` to its fate, marks the record living at most once, and then takes the one step
/// [`at_fate`] chooses.
///
/// The living write is tried at whichever comes first: the received spawn notice, or a fate that
/// shows the program did spawn. A closed notice channel is no spawn notice. A failed write is
/// kept as the fault, and the same run is still driven to its fate.
async fn supervise<B, R, F>(
    book: &B,
    short_id: &ShortId,
    run: R,
    cancel: CancelToken,
) -> AgentRunReport
where
    B: AgentBook,
    R: FnOnce(CancelToken, Option<oneshot::Sender<()>>) -> F,
    F: Future<Output = AgentRunEnd>,
{
    let (notice, noticed) = oneshot::channel();
    let mut run = pin!(run(cancel, Some(notice)));
    let mut on_notice = pin!(async {
        match noticed.await {
            Ok(()) => Some(book.mark_living(short_id).await),
            Err(_closed) => None,
        }
    });
    let mut tried_on_notice = None;
    let end = loop {
        tokio::select! {
            end = &mut run => break end,
            tried = &mut on_notice, if tried_on_notice.is_none() => {
                tried_on_notice = Some(tried);
            }
        }
    };
    // The run has ended, so its notice was fired or dropped: a write it started finishes here.
    let tried = match tried_on_notice {
        Some(tried) => tried,
        None => on_notice.await,
    };
    let tried = match tried {
        None if did_spawn(end.fate) => Some(book.mark_living(short_id).await),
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
                fault = Some(RecordFault::RemoveFailedStart(err));
            }
        }
        AtFate::End => ended = Some(book.has_ended(short_id).await),
        AtFate::Leave => {}
    }
    AgentRunReport {
        fate: end.fate,
        result: end.result,
        fault,
        ended,
    }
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
    };
    use hylla_work::{
        Assignment, AssignmentSet, DeclaredColumns, NewCard, QueueRules, Reader, Sight,
        WorkEdgeKind, WorkLimits, WorkNode, WorkNodeKind,
    };
    use hylla_workflow::SpawnAuthority;
    use serde_json::json;
    use time::OffsetDateTime;
    use tokio::sync::mpsc;

    use super::*;
    use crate::agent_end::RecordEnd;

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

    /// Real settings, a real work graph, a real audit database and a real spawner, all under one
    /// temp folder that is removed when this is dropped.
    struct Stores {
        dir: tempfile::TempDir,
        settings: SettingsDb,
        work: Arc<WorkGraph>,
        limits: WorkLimits,
        spawner: WorkflowAgentSpawner,
        type_id: String,
    }

    impl Stores {
        fn path(&self, name: &str) -> String {
            format!(
                "{}/{name}",
                self.dir.path().to_str().expect("a utf8 temp folder")
            )
        }
    }

    async fn stores() -> Stores {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().to_str().expect("a utf8 temp folder").to_owned();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
        cascade.push(Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            base.clone(),
        ))));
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
        let declared = AgentTypeDeclaration {
            name: "builder".to_owned(),
            constitutions: Vec::new(),
            lagom_limit: "builder".to_owned(),
            profile: "start-builder".to_owned(),
            prompt_parts: Vec::new(),
            skills: Vec::new(),
            naming_rule: "{type}-{n}".to_owned(),
            start_folder_rule: "a fresh folder".to_owned(),
            working_folder_rule: "a lent checkout".to_owned(),
            when_cut_off: WhenCutOff::Offer,
            fresh_or_kept: AgentTypeFreshOrKept::FollowBoard,
        };
        let type_id = settings
            .agent_type_upsert(None, &declared.stated())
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
        Stores {
            dir,
            settings,
            work: Arc::new(work),
            limits,
            spawner,
            type_id,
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

    /// Script lines that print a finished claude transcript whose answer is `done`.
    fn answer() -> String {
        [
            r#"{"type":"system","subtype":"init","session_id":"s","model":"m","mcp_servers":[]}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"done"}"#,
        ]
        .iter()
        .map(|line| format!("printf '%s\\n' '{line}'\n"))
        .collect()
    }

    /// Script lines that wait for `release` to exist, for at most 15 s.
    fn wait_for(release: &str) -> String {
        format!(
            "i=0\nwhile [ ! -f '{release}' ]; do\n  i=$((i+1))\n  [ \"$i\" -gt 150 ] && exit 4\n  \
             sleep 0.1\ndone\n"
        )
    }

    /// Script lines that start a background child appending a line to `beat` every 0.2 s for at
    /// most 15 s, then wait 15 s.
    fn heartbeat(beat: &str) -> String {
        format!(
            "( i=0; while [ \"$i\" -lt 75 ]; do echo beat >> '{beat}'; i=$((i+1)); sleep 0.2; \
             done ) &\nsleep 15\n"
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

    /// Starts `route` as [`start`] does, under the caller's `cancel`.
    async fn start_under(
        stores: &Stores,
        route: AgentRoute,
        type_id: &str,
        lock: Lock,
        cancel: CancelToken,
    ) -> Result<AgentHandle, AgentStartError> {
        start_with(stores, route, type_id, cancel, mark_board(lock)).await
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
    /// caller's `cancel`.
    async fn start_with(
        stores: &Stores,
        route: AgentRoute,
        type_id: &str,
        cancel: CancelToken,
        mode: EndMode<Lock>,
    ) -> Result<AgentHandle, AgentStartError> {
        let end: EndTerms<Lock, Clock> = EndTerms {
            clock: end_clock,
            mode,
        };
        start_agent(
            &stores.spawner,
            AgentStart {
                settings: stores.settings.clone(),
                work: Arc::clone(&stores.work),
                route,
                request: request(),
                type_id: type_id.to_owned(),
                started_at: started_at(),
                end,
                cancel,
            },
        )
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

    /// The record once it reads `want`, read every 50 ms for at most 20 s.
    async fn until_state(stores: &Stores, short_id: &ShortId, want: AgentState) -> AgentRecord {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let found = record(stores, short_id).await;
            if found.state == want {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "the record never read {want:?}: {found:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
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

    /// Waits, for at most 20 s, until `path` holds a line.
    async fn until_beating(path: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while lines_in(path) == 0 {
            assert!(Instant::now() < deadline, "the heartbeat never started");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The heartbeat has beaten, and stays unchanged for 1 s: no process of the agent is left.
    async fn assert_quiet(path: &str) {
        let first = lines_in(path);
        assert!(first > 0, "control: the background child beat");
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(lines_in(path), first, "a process outlived the agent's end");
    }

    /// The run trees left under the spawner's base.
    fn run_trees(stores: &Stores) -> usize {
        match std::fs::read_dir(stores.path("runs/runs")) {
            Ok(entries) => entries.count(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => panic!("read the run trees: {e}"),
        }
    }

    /// Waits, for at most 20 s, until the supervisor has let go of the work graph: its task has
    /// ended, so nothing still writes the stores the test is about to remove.
    async fn until_supervisor_gone(stores: &Stores) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Arc::strong_count(&stores.work) > 1 {
            assert!(Instant::now() < deadline, "the supervisor never ended");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The record reads living while the child runs, and ended once it is gone. Fails when the
    /// start saves no record, or marks it living only at the end.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_record_is_living_while_the_child_runs() {
        let stores = stores().await;
        let release = stores.path("release");
        let body = format!("{}{}", wait_for(&release), answer());
        let program = script(&stores, "agent.sh", &body);
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        let living = until_state(&stores, &id, AgentState::Living).await;
        assert!(living.holds_name, "{living:?}");
        assert_eq!(living.agent.name, handle.name());

        std::fs::write(release, "go").expect("release the child");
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
        let program = script(&stores, "agent.sh", &answer());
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
        assert!(!ended.marks.held_again, "{:?}", ended.marks);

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
        let stores = stores().await;
        let program = script(&stores, "agent.sh", "echo failing >&2\nexit 3\n");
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

    /// The route's deadline ends the agent, its background child too, and the record is ended,
    /// well before the script's own 15 s end. Fails when nothing ends the run at its deadline, or
    /// a process outlives the end.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_deadline_ends_the_agent_and_leaves_no_process() {
        let stores = stores().await;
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
        let stores = stores().await;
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

    /// Cancelling the caller's token, not the handle, ends the agent within seconds, well before
    /// the script's own 15 s end, and the record is ended. Fails when the start runs the agent
    /// under a token of its own.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_callers_cancel_ends_the_agent() {
        let stores = stores().await;
        let beat = stores.path("heartbeat");
        let program = script(&stores, "agent.sh", &heartbeat(&beat));
        let cancel = CancelToken::new();
        let handle = start_under(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            all_free,
            cancel.clone(),
        )
        .await
        .expect("started");
        let id = handle.short_id().clone();
        until_beating(&beat).await;
        cancel.cancel();
        let report = tokio::time::timeout(Duration::from_secs(5), handle.finished())
            .await
            .expect("the caller's cancel did not end the run")
            .expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert!(report.result.is_err(), "a cancelled run is no success");
        report.ended.expect("the end ran").expect("ended");
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
        assert_quiet(&beat).await;
    }

    /// A handle dropped mid-run stops nothing: the run reaches its fate, the record is ended, and
    /// the supervisor ends by itself. Fails when the run lives in the handle, or a lost receiver
    /// stops the supervisor.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_handle_still_ends_the_record() {
        let stores = stores().await;
        let release = stores.path("release");
        let body = format!("{}{}", wait_for(&release), answer());
        let program = script(&stores, "agent.sh", &body);
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_free)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        until_state(&stores, &id, AgentState::Living).await;
        drop(handle);
        std::fs::write(release, "go").expect("release the child");
        until_state(&stores, &id, AgentState::Ended).await;
        until_supervisor_gone(&stores).await;
    }

    /// An unknown type is refused before any process: the script never ran, no record and no
    /// short id exist, and the prepared tree is gone. Fails when the type is read after the
    /// spawn.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unknown_type_is_refused_before_any_process() {
        let stores = stores().await;
        let marker = stores.path("ran");
        let body = format!(": > '{marker}'\n{}", answer());
        let program = script(&stores, "agent.sh", &body);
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
        assert!(!Path::new(&marker).exists(), "the program ran");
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
        let stores = stores().await;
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
        let program = script(&stores, "agent.sh", &answer());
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
        let program = script(&stores, "agent.sh", &answer());
        let handle = start(&stores, route(&program, 30_000), &stores.type_id, all_held)
            .await
            .expect("started");
        let id = handle.short_id().clone();
        let report = handle.finished().await.expect("a report");
        let ended = report.ended.expect("the end ran").expect("ended");
        assert!(ended.marks.held_again, "{:?}", ended.marks);
        assert!(ended.marks.cards.is_empty(), "{:?}", ended.marks);
        assert_eq!(record(&stores, &id).await.state, AgentState::Ended);
    }

    /// Four starts of one type begun together all start, with four names and four short ids,
    /// and all four records end. Each script waits for one release file, so every name is held
    /// while the others are drawn. It fails without the redraw only when two starts read before
    /// either saves, which the timing does not force; the seam tests below hold the sure red.
    #[tokio::test(flavor = "multi_thread")]
    async fn four_starts_of_one_type_begun_together_all_start() {
        let stores = stores().await;
        let release = stores.path("release");
        let body = format!("{}{}", wait_for(&release), answer());
        let program = script(&stores, "agent.sh", &body);
        let begin = || start(&stores, route(&program, 30_000), &stores.type_id, all_free);
        let (a, b, c, d) = tokio::join!(begin(), begin(), begin(), begin());
        let handles = [a, b, c, d].map(|started| started.expect("started"));
        let names: BTreeSet<String> = handles.iter().map(|h| h.name().to_owned()).collect();
        let ids: BTreeSet<ShortId> = handles.iter().map(|h| h.short_id().clone()).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert_eq!(ids.len(), 4, "{ids:?}");

        std::fs::write(&release, "go").expect("release the children");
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
        let program = script(&stores, "agent.sh", &answer());
        let handle = start_with(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            CancelToken::new(),
            EndMode::RecordOnly,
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
        assert_eq!(ended.marks, EndedMarks::default());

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
        let program = script(&stores, "agent.sh", &answer());
        let handle = start_with(
            &stores,
            route(&program, 30_000),
            &stores.type_id,
            CancelToken::new(),
            mark_board(all_free),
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
        assert_eq!(ended.marks.cards.len(), 1, "{:?}", ended.marks);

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
    }

    /// A stand-in for the stores: it logs each call, tells the test of it, keeps the record's
    /// state, and fails the first living write or the first removal when asked to.
    #[derive(Clone)]
    struct FakeBook {
        calls: Arc<Mutex<Vec<Call>>>,
        state: Arc<Mutex<Option<AgentState>>>,
        fail_living: Arc<AtomicBool>,
        fail_remove: Arc<AtomicBool>,
        told: mpsc::UnboundedSender<Call>,
    }

    impl FakeBook {
        /// A book holding a starting record, and the receiver of its calls.
        fn new(fail_living: bool) -> (Self, mpsc::UnboundedReceiver<Call>) {
            let (told, hear) = mpsc::unbounded_channel();
            let book = Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                state: Arc::new(Mutex::new(Some(AgentState::Starting))),
                fail_living: Arc::new(AtomicBool::new(fail_living)),
                fail_remove: Arc::new(AtomicBool::new(false)),
                told,
            };
            (book, hear)
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("calls").clone()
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
            self.set(Some(AgentState::Ended));
            std::future::ready(Ok(AgentEnded {
                record: ended_record(short_id),
                record_end: RecordEnd::EndedNow,
                marks: EndedMarks::default(),
            }))
        }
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
            },
            state: AgentState::Ended,
            ended_at: Some(OffsetDateTime::UNIX_EPOCH),
            holds_name: false,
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

    /// The handle's stop reaches the run's cancel token and writes nothing itself. Fails when
    /// the stop goes any other way, or the run gets a token the handle does not hold.
    #[tokio::test]
    async fn a_stop_reaches_only_the_runs_cancel_token() {
        let (book, mut told) = FakeBook::new(false);
        let (token_tx, token_rx) = oneshot::channel();
        let handle = launch_fake(&book, |cancel, notice| async move {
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
        assert_eq!(book.calls(), [Call::Living], "the stop wrote by itself");
        let report = handle.finished().await.expect("a report");
        assert_eq!(report.fate, ChildFate::LeaderReaped);
        assert_eq!(book.calls(), [Call::Living, Call::Ended]);
    }

    /// Cancelling the caller's token, not the handle, reaches the run's token, and the report
    /// comes. Fails when the run gets a token the caller does not hold.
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

    /// A stand-in store for the draw. It answers the reads from its own sets, answers each save
    /// as `answer` says for that save's number, and keeps every record it was asked to save. A
    /// refused name or short id is added to its sets, as a rival's save would add it.
    struct FakeStore<A> {
        taken: Mutex<Taken>,
        answer: A,
        saves: Mutex<Vec<NewAgentRecord>>,
        reads: AtomicUsize,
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
            }
        }

        fn saves(&self) -> Vec<NewAgentRecord> {
            self.saves.lock().expect("saves").clone()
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
                return Ok(());
            };
            if let SettingsError::AgentRecordTaken { field, .. } = &err {
                let mut taken = self.taken.lock().expect("taken");
                match *field {
                    "name" => {
                        taken.held.insert(record.name.clone());
                    }
                    "short_id" => {
                        taken.given.insert(record.short_id.clone());
                    }
                    _ => {}
                }
            }
            Err(err)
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
        }
    }

    /// Draws and saves under `store` as a type named `builder` whose rule has a counter, with
    /// draws that never repeat.
    async fn draw_fake<A>(store: &FakeStore<A>) -> Result<NewAgentRecord, AgentStartError>
    where
        A: Fn(usize, &NewAgentRecord) -> Option<SettingsError>,
    {
        let naming = Naming {
            type_id: "type",
            rule: "{type}-{n}",
            type_name: "builder",
        };
        let mut n = 0_u32;
        let mut draw = || {
            n += 1;
            n
        };
        draw_and_save(store, &naming, fill_fake, &mut draw).await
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
        };
        let mut n = 0_u32;
        let mut draw = || {
            n += 1;
            n
        };
        let refused = draw_and_save(&store, &naming, fill_fake, &mut draw)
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
