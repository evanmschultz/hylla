//! `hylla_workflow_status`: the read-only poll a caller uses to follow a workflow run while
//! another process drives it.
//!
//! It answers what the desktop's workflow event read answers — one page of the run's event log
//! after a cursor — and adds the run's state, so a caller can tell a finished run from one that
//! is still going without folding the log itself.
//!
//! The state is read BEFORE the page. A run that reads as ended therefore has its end event in
//! the log before the page is read, so paging on until a page comes back empty sees every event
//! the run wrote.

use std::collections::BTreeSet;

use hylla_settings::EventRow;
use hylla_workflow::EventName;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// The wire name, once: the scope check and the router must name the same tool.
const TOOL: &str = "hylla_workflow_status";

/// The events a run's state is folded from: its starts, its ends and its human gates. Read on
/// their own, so a poll never decodes the step and agent events of a long run to learn its
/// state.
static LIFECYCLE: [EventName; 7] = [
    EventName::RunStarted,
    EventName::WorkflowCompleted,
    EventName::RunFailed,
    EventName::RunCancelled,
    EventName::HumanGateWaiting,
    EventName::HumanGateResumed,
    EventName::HumanGateExpired,
];

/// `hylla_workflow_status` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStatusParams {
    /// The workflow run to read, as `hylla_workflow_run` or `hylla workflow run` named it.
    pub run_id: String,
    /// Return only events after this event id. Omitted = from the run's first event. Pass the
    /// previous reply's `next_after` to poll.
    pub after: Option<String>,
    /// Most events to return. Omitted = every event after `after`. When it cuts events,
    /// `truncated` says so.
    pub limit: Option<u32>,
}

/// Where a workflow run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRunState {
    /// Started and not ended, with no human gate open.
    Running,
    /// Its last end event is `workflow_completed`.
    Completed,
    /// Its last end event is `run_failed`.
    Failed,
    /// Its last end event is `run_cancelled`.
    Cancelled,
    /// Not ended, and a `human_gate_waiting` gate is still open: it waits for an answer.
    Suspended,
}

/// One logged workflow event, as the desktop's event read returns it.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct WorkflowEventDto {
    /// Event id: the cursor `after` takes.
    pub id: String,
    /// When it was logged, Unix ms.
    pub ts_ms: i64,
    /// Coarse scope: run, step, gate, verification, fusion or agent.
    pub scope: String,
    /// The run it belongs to.
    pub run_id: Option<String>,
    /// The workflow definition the run executes.
    pub workflow: Option<String>,
    /// The step instance it targets, if any.
    pub step_key: Option<String>,
    /// The event name.
    pub name: String,
    /// The event's own JSON payload, verbatim.
    pub payload: serde_json::Value,
    /// The id of the event that caused it, when one was recorded.
    pub caused_by: Option<String>,
}

impl From<EventRow> for WorkflowEventDto {
    fn from(row: EventRow) -> Self {
        // Destructured, so a column added to the log fails this build instead of vanishing
        // from the wire.
        let EventRow {
            id,
            ts_ms,
            scope,
            run_id,
            workflow,
            step_key,
            name,
            payload,
            caused_by,
        } = row;
        Self {
            id,
            ts_ms,
            scope,
            run_id,
            workflow,
            step_key,
            name,
            payload,
            caused_by,
        }
    }
}

/// `hylla_workflow_status` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkflowStatusOutput {
    /// The run read.
    pub run_id: String,
    /// Where the run stands, folded from its whole log, never only this page.
    pub state: WorkflowRunState,
    /// The run's events after `after`, in log order.
    pub events: Vec<WorkflowEventDto>,
    /// The `after` for the next poll: the last event's id, or the `after` given when the page
    /// is empty.
    pub next_after: Option<String>,
    /// The limit applied to this page; null when none was.
    pub limit: Option<u32>,
    /// `true` when `limit` cut events that exist.
    pub truncated: bool,
}

/// Why a status read failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WorkflowStatusToolError {
    /// No `settings.db` handle is wired, so there is no log to read. An empty answer would read
    /// as a run that has not started.
    #[error("`hylla_workflow_status` unavailable: no settings.db configured on this server")]
    SettingsNotConfigured,
    /// The log holds no start, end or gate event for this run id.
    #[error(
        "no workflow run {run_id:?} in the event log: a run is known once it has started, and \
         the id is the one `hylla workflow run` or `hylla_workflow_run` returned"
    )]
    UnknownRun {
        /// The id asked for.
        run_id: String,
    },
    /// The `settings.db` read failed.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
}

impl From<WorkflowStatusToolError> for rmcp::ErrorData {
    fn from(err: WorkflowStatusToolError) -> Self {
        match err {
            // The data names the id, so a caller can tell which run the log never saw.
            WorkflowStatusToolError::UnknownRun { ref run_id } => {
                let data = serde_json::json!({
                    "hylla_error": "workflow-unknown-run",
                    "run_id": run_id,
                });
                rmcp::ErrorData::invalid_params(err.to_string(), Some(data))
            }
            WorkflowStatusToolError::SettingsNotConfigured
            | WorkflowStatusToolError::Settings(_) => {
                rmcp::ErrorData::internal_error(err.to_string(), None)
            }
        }
    }
}

/// Folds a run's lifecycle events, in log order, into its state.
///
/// A later `run_started` clears an earlier end, because a resumed or re-driven run starts
/// again; a gate closes on its own step's answer or expiry, never on another gate's.
fn fold_state(lifecycle: &[EventRow]) -> WorkflowRunState {
    let mut ended = None;
    let mut waiting: BTreeSet<Option<&str>> = BTreeSet::new();
    for row in lifecycle {
        let is = |name: &EventName| row.name == name.wire();
        let step = row.step_key.as_deref();
        if is(&EventName::RunStarted) {
            ended = None;
        } else if is(&EventName::WorkflowCompleted) {
            ended = Some(WorkflowRunState::Completed);
        } else if is(&EventName::RunFailed) {
            ended = Some(WorkflowRunState::Failed);
        } else if is(&EventName::RunCancelled) {
            ended = Some(WorkflowRunState::Cancelled);
        } else if is(&EventName::HumanGateWaiting) {
            waiting.insert(step);
        } else if is(&EventName::HumanGateResumed) || is(&EventName::HumanGateExpired) {
            waiting.remove(&step);
        }
    }
    ended.unwrap_or(if waiting.is_empty() {
        WorkflowRunState::Running
    } else {
        WorkflowRunState::Suspended
    })
}

#[tool_router(router = workflow_status_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// One page of a workflow run's event log, with the run's state.
    #[tool(
        name = "hylla_workflow_status",
        description = "Orch-only, read-only: one page of a workflow run's event log after a cursor, with the run's state: running, completed, failed, cancelled, or suspended at an open human gate. Poll with the reply's next_after. limit bounds the page and truncated reports a cut. A run id with no logged start is refused."
    )]
    async fn hylla_workflow_status_tool(
        &self,
        Parameters(params): Parameters<WorkflowStatusParams>,
    ) -> Result<Json<WorkflowStatusOutput>, rmcp::ErrorData> {
        self.scope().check_tool(TOOL)?;
        self.run_workflow_status(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_workflow_status(
        &self,
        params: WorkflowStatusParams,
    ) -> Result<WorkflowStatusOutput, WorkflowStatusToolError> {
        let settings = self
            .settings
            .as_ref()
            .ok_or(WorkflowStatusToolError::SettingsNotConfigured)?;
        let names: Vec<&str> = LIFECYCLE.iter().map(EventName::wire).collect();
        let lifecycle = settings.run_events_named(&params.run_id, &names).await?;
        if lifecycle.is_empty() {
            return Err(WorkflowStatusToolError::UnknownRun {
                run_id: params.run_id,
            });
        }
        let state = fold_state(&lifecycle);
        let page = settings
            .events_after(
                params.after.as_deref(),
                Some(&params.run_id),
                params.limit.map(|n| n as usize),
            )
            .await?;
        let next_after = page
            .items
            .last()
            .map(|event| event.id.clone())
            .or(params.after);
        Ok(WorkflowStatusOutput {
            run_id: params.run_id,
            state,
            events: page.items.into_iter().map(WorkflowEventDto::from).collect(),
            next_after,
            limit: params.limit,
            truncated: page.truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_settings::SettingsDb;
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_workflow::EventEmitter;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::ScopeBinding;

    /// A real file-backed `settings.db`, the emitter the engine writes the log through, and a
    /// server reading that same file.
    async fn logged() -> (tempfile::TempDir, EventEmitter, HyllaServer) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let settings = SettingsDb::open(&path)
            .await
            .expect("open the real settings.db");
        let emitter = EventEmitter::new(settings.clone(), 16);
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_settings(settings);
        (dir, emitter, server)
    }

    /// Logs `name` for `run`, at `step` when given, and returns its id.
    async fn log(emitter: &EventEmitter, run: &str, name: EventName, step: Option<&str>) -> String {
        emitter
            .emit(
                name,
                Some(run.to_owned()),
                Some("wf1".to_owned()),
                step.map(str::to_owned),
                json!({ "run": run }),
            )
            .await
            .expect("log the event")
            .id
            .0
    }

    async fn status(
        server: &HyllaServer,
        run_id: &str,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<WorkflowStatusOutput, WorkflowStatusToolError> {
        server
            .run_workflow_status(WorkflowStatusParams {
                run_id: run_id.to_owned(),
                after: after.map(str::to_owned),
                limit,
            })
            .await
    }

    /// A poll pages the run's own events after its cursor, reports the applied limit and the
    /// cut, and folds the state from the WHOLE log: a page cut before the end event still reads
    /// `completed`. Another run's events never appear, and an empty page hands the cursor back.
    #[tokio::test]
    async fn a_poll_pages_the_runs_events_and_folds_its_state_from_the_whole_log() {
        let (_dir, emitter, server) = logged().await;
        let started = log(&emitter, "wr-a", EventName::RunStarted, None).await;
        log(&emitter, "wr-other", EventName::RunStarted, None).await;
        let stepped = log(&emitter, "wr-a", EventName::StepStarted, Some("a")).await;
        let ended = log(&emitter, "wr-a", EventName::WorkflowCompleted, None).await;

        let first = status(&server, "wr-a", None, Some(2))
            .await
            .expect("first page");
        assert_eq!(first.run_id, "wr-a");
        assert_eq!(first.state, WorkflowRunState::Completed);
        let ids = |out: &WorkflowStatusOutput| {
            out.events.iter().map(|e| e.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(ids(&first), [started.clone(), stepped.clone()]);
        assert!(first.truncated, "the cut is reported");
        assert_eq!(first.limit, Some(2), "the applied limit is reported");
        assert_eq!(first.next_after.as_deref(), Some(stepped.as_str()));
        assert_eq!(first.events[0].name, "run_started");
        assert_eq!(first.events[0].payload, json!({ "run": "wr-a" }));
        assert_eq!(first.events[1].step_key.as_deref(), Some("a"));

        let rest = status(&server, "wr-a", first.next_after.as_deref(), None)
            .await
            .expect("the rest");
        assert_eq!(ids(&rest), std::slice::from_ref(&ended));
        assert!(!rest.truncated);
        assert_eq!(rest.limit, None);
        assert_eq!(rest.next_after.as_deref(), Some(ended.as_str()));

        let empty = status(&server, "wr-a", Some(&ended), None)
            .await
            .expect("caught up");
        assert!(empty.events.is_empty());
        assert_eq!(
            empty.next_after.as_deref(),
            Some(ended.as_str()),
            "an empty page hands the cursor back"
        );
    }

    /// Each state comes from the run's last end event or an open human gate. A gate closes on
    /// its own answer or expiry, and a run that starts again after an end is running again.
    #[tokio::test]
    async fn the_state_is_the_last_end_event_or_an_open_gate() {
        use EventName as E;
        let (_dir, emitter, server) = logged().await;
        // A run's name, the events it logged with their step keys, and the state they give.
        type Case<'a> = (&'a str, Vec<(EventName, Option<&'a str>)>, WorkflowRunState);
        let runs: [Case; 8] = [
            (
                "running",
                vec![(E::RunStarted, None), (E::StepStarted, Some("a"))],
                WorkflowRunState::Running,
            ),
            (
                "failed",
                vec![(E::RunStarted, None), (E::RunFailed, Some("a"))],
                WorkflowRunState::Failed,
            ),
            (
                "cancelled",
                vec![(E::RunStarted, None), (E::RunCancelled, None)],
                WorkflowRunState::Cancelled,
            ),
            (
                "suspended",
                vec![(E::RunStarted, None), (E::HumanGateWaiting, Some("g"))],
                WorkflowRunState::Suspended,
            ),
            (
                "other-gate-answered",
                vec![
                    (E::RunStarted, None),
                    (E::HumanGateWaiting, Some("g")),
                    (E::HumanGateResumed, Some("h")),
                ],
                WorkflowRunState::Suspended,
            ),
            (
                "resumed",
                vec![
                    (E::RunStarted, None),
                    (E::HumanGateWaiting, Some("g")),
                    (E::HumanGateResumed, Some("g")),
                    (E::RunStarted, None),
                ],
                WorkflowRunState::Running,
            ),
            (
                "expired-then-completed",
                vec![
                    (E::RunStarted, None),
                    (E::HumanGateWaiting, Some("g")),
                    (E::HumanGateExpired, Some("g")),
                    (E::RunStarted, None),
                    (E::WorkflowCompleted, None),
                ],
                WorkflowRunState::Completed,
            ),
            (
                "failed-then-redriven",
                vec![
                    (E::RunStarted, None),
                    (E::RunFailed, None),
                    (E::RunStarted, None),
                ],
                WorkflowRunState::Running,
            ),
        ];
        for (run, events, _) in &runs {
            for (name, step) in events {
                log(&emitter, run, name.clone(), *step).await;
            }
        }
        for (run, _, want) in &runs {
            let got = status(&server, run, None, None).await.expect("status");
            assert_eq!(got.state, *want, "{run}");
        }
    }

    /// A run id the log never saw is the typed refusal, carried to the wire with its code; a
    /// server with no settings.db says so rather than reading as a run that never started.
    #[tokio::test]
    async fn an_unknown_run_and_a_missing_settings_db_are_typed_refusals() {
        let (_dir, emitter, server) = logged().await;
        log(&emitter, "wr-known", EventName::RunStarted, None).await;

        let err = status(&server, "wr-never", None, None)
            .await
            .expect_err("an unknown run is refused");
        assert!(
            matches!(&err, WorkflowStatusToolError::UnknownRun { run_id } if run_id == "wr-never"),
            "{err:?}"
        );
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(
            wire.data,
            Some(json!({ "hylla_error": "workflow-unknown-run", "run_id": "wr-never" }))
        );

        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let unwired = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let err = status(&unwired, "wr-known", None, None)
            .await
            .expect_err("no settings.db is refused");
        assert!(
            matches!(err, WorkflowStatusToolError::SettingsNotConfigured),
            "{err:?}"
        );
    }

    /// The tool is routed, registered as an orch-only read, in the generated docs, and its
    /// schema names its three params.
    #[test]
    fn the_tool_is_routed_registered_and_documented() {
        let spec = crate::registry::find(TOOL).expect("registered");
        assert!(!spec.planned);
        assert!(!spec.mutating, "a poll writes nothing");
        assert_eq!(spec.authority, crate::registry::AuthorityClass::Sm);
        assert!(crate::view::generate_docs().contains(&format!("`{TOOL}`")));
        let tools = HyllaServer::combined_tool_router().list_all();
        let tool = tools
            .iter()
            .find(|t| t.name.as_ref() == TOOL)
            .expect("routed");
        assert_eq!(tool.description.as_deref(), Some(spec.summary));
        let schema = serde_json::to_string(&*tool.input_schema).expect("schema serializes");
        for param in ["run_id", "after", "limit"] {
            assert!(schema.contains(&format!("\"{param}\"")), "{schema}");
        }
    }
}
