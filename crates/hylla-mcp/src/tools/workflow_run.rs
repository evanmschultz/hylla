//! `hylla_workflow_run` and `hylla_workflow_resume`: the orchestrator drives a DECLARED workflow
//! and answers the gate it suspends at.
//!
//! This crate reaches the runtime only through [`WorkflowControl`](crate::tools::workflow_run::WorkflowControl), which the serving binary
//! implements over `hylla_runtime::run`: the runtime crate also holds the capability mint, and no
//! dependency path from here may reach it. Admission, composition, projection and the engine
//! therefore stay in one place every surface shares. The capability travels as an argument
//! because minting stays off MCP; it never reaches `audit.db` (see the audit wrapper in `lib.rs`).

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// `hylla_workflow_run` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunParams {
    /// Id of a workflow definition declared in settings.db.
    pub workflow_id: String,
    /// Artifact the capability was minted for.
    pub artifact_id: String,
    /// Branch the capability was minted for.
    pub branch: String,
    /// Snapshot the capability was minted for.
    pub snapshot: i64,
    /// Capability token from `hylla capability mint`. Secret: never recorded.
    pub capability: String,
    /// Replay seed for conditional predicates; a resume must pass the same one.
    pub hook_seed: u64,
}

/// `hylla_workflow_resume` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowResumeParams {
    /// The suspended run.
    pub run_id: String,
    /// Step key of the gate being answered, as reported in `suspended.step_key`.
    pub gate: String,
    /// The answer, any JSON value; successors read it as the gated step's `answer` field.
    #[schemars(with = "AnyJson")]
    pub answer: serde_json::Value,
    /// Capability token the run was admitted under. Secret: never recorded.
    pub capability: String,
    /// The replay seed the run was started with.
    pub hook_seed: u64,
}

/// Schema stand-in for an answer: every JSON type is accepted, and each is named so a caller
/// can construct one.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum AnyJson {
    Text(String),
    Number(f64),
    Flag(bool),
    List(Vec<serde_json::Value>),
    Object(serde_json::Map<String, serde_json::Value>),
}

/// Where a suspended run waits.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WaitingGate {
    /// Gated step key — the `gate` argument to `hylla_workflow_resume`.
    pub step_key: String,
    /// Declared recipient.
    pub recipient: String,
    /// Unix-ms deadline; past it the declared expiry action owns the run.
    pub deadline_ms: i64,
    /// The event that opened the gate.
    pub waiting_event: String,
}

/// A run's disposition after a drive.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkflowRunOutput {
    /// The admitted run id.
    pub run_id: String,
    /// `completed`, `failed`, `cancelled`, or `suspended`.
    pub status: String,
    /// Failure detail when `failed`.
    pub error: Option<String>,
    /// The gate the run waits at when `suspended`.
    pub suspended: Option<WaitingGate>,
}

/// Why a workflow could not be run or resumed, as the caller must branch on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowRefusal {
    /// The capability does not authorize this run, scope, or definition.
    NotAdmitted,
    /// No definition is declared under the id.
    UnknownDefinition,
    /// The named gate is absent, already answered, or already expired.
    GateNotWaiting,
    /// The gate's declared timeout lapsed; its expiry action owns the run.
    GateExpired,
    /// The gate was opened by another definition.
    GateMismatch,
    /// Composing or driving the run failed in this server, or the run ended and its board
    /// projection failed. A run that ended has its id and status in the error's data, whatever
    /// that status is, so the caller does not run finished work again.
    Failed,
    /// The run ENDED but its audit report was not recorded. When the drive returned a
    /// disposition, the error's data carries the run's id and status, so the caller does not run
    /// finished work again, whether or not its projection also failed. When the drive or its
    /// projection ended on an error, the data carries the run's id, the message is fixed words,
    /// and the server log has both failures.
    Unaudited,
    /// A board write refused by a fault no read cures. It holds no id and no row text; the server
    /// log has the detail. A run that ended has its id and status in the error's data too.
    ReadCannotComplete,
}

impl WorkflowRefusal {
    /// The stable `hylla_error` code.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::NotAdmitted => "workflow-not-admitted",
            Self::UnknownDefinition => "workflow-unknown-definition",
            Self::GateNotWaiting => "workflow-gate-not-waiting",
            Self::GateExpired => "workflow-gate-expired",
            Self::GateMismatch => "workflow-gate-mismatch",
            Self::Failed => "workflow-run-failed",
            Self::Unaudited => "workflow-run-unaudited",
            Self::ReadCannotComplete => "read-cannot-complete",
        }
    }
}

/// A refusal plus its full rendered cause.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct WorkflowControlError {
    /// What the caller branches on.
    pub refusal: WorkflowRefusal,
    /// The cause, rendered through its whole source chain. A drift or a raw storage refusal that
    /// lost a race says only the fixed sentence in place of its own words, and a storage fault says
    /// only that board data failed a check, so neither names a row or another writer's change. A
    /// run that hit an error and went unaudited says only that. A raw refusal's real error and an
    /// unaudited run's failures are in the server log. Never carries the capability.
    pub message: String,
    /// What the drive returned, when the run was driven to an end before the refusal. A drive
    /// that hit an error and went unaudited returned nothing, so this holds its id and `failed`,
    /// or `unknown` when the drive cannot say whether it started the run.
    pub run: Option<WorkflowRunOutput>,
}

/// What a [`WorkflowControl`] call resolves to.
pub type WorkflowControlFuture<'a> = std::pin::Pin<
    Box<dyn Future<Output = Result<WorkflowRunOutput, WorkflowControlError>> + Send + 'a>,
>;

/// Runs and resumes declared workflows. The serving binary implements it over the runtime.
pub trait WorkflowControl: Send + Sync {
    /// Admits, runs and projects the declared workflow until it completes, fails or suspends.
    fn run(&self, params: WorkflowRunParams) -> WorkflowControlFuture<'_>;

    /// Answers a suspended run's gate and continues it from its durable state.
    fn resume(&self, params: WorkflowResumeParams) -> WorkflowControlFuture<'_>;
}

fn refused(tool: &'static str, err: WorkflowControlError) -> rmcp::ErrorData {
    let mut data = serde_json::json!({ "hylla_error": err.refusal.code() });
    if let Some(run) = &err.run {
        data["run"] = serde_json::json!({ "run_id": run.run_id, "status": run.status });
    }
    let data = Some(data);
    if err.refusal == WorkflowRefusal::ReadCannotComplete {
        return rmcp::ErrorData::internal_error(
            format!("`{tool}` cannot complete: {}", err.message),
            data,
        );
    }
    let message = format!("`{tool}` refused: {}", err.message);
    match err.refusal {
        WorkflowRefusal::Failed | WorkflowRefusal::Unaudited => {
            rmcp::ErrorData::internal_error(message, data)
        }
        _ => rmcp::ErrorData::invalid_params(message, data),
    }
}

fn not_configured(tool: &'static str) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(
        format!("`{tool}` unavailable: this server drives no workflows"),
        Some(serde_json::json!({ "hylla_error": "workflow-host-not-configured" })),
    )
}

#[tool_router(router = workflow_run_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Drives a declared workflow until it completes, fails, or suspends at a declared gate.
    #[tool(
        name = "hylla_workflow_run",
        description = "Orch-only: admits the capability, runs the declared workflow projected onto the board, and returns the run id and status; a run suspended at a declared gate names it."
    )]
    async fn hylla_workflow_run_tool(
        &self,
        Parameters(params): Parameters<WorkflowRunParams>,
    ) -> Result<Json<WorkflowRunOutput>, rmcp::ErrorData> {
        const TOOL: &str = "hylla_workflow_run";
        let control = self
            .workflow_control()
            .ok_or_else(|| not_configured(TOOL))?;
        control
            .run(params)
            .await
            .map(Json)
            .map_err(|err| refused(TOOL, err))
    }

    /// Answers a suspended run's gate and continues the run.
    #[tool(
        name = "hylla_workflow_resume",
        description = "Orch-only: answers the waiting gate of a suspended run and continues it from its durable state, in any process; returns the new status. Refuses a gate that is absent, already settled, or expired."
    )]
    async fn hylla_workflow_resume_tool(
        &self,
        Parameters(params): Parameters<WorkflowResumeParams>,
    ) -> Result<Json<WorkflowRunOutput>, rmcp::ErrorData> {
        const TOOL: &str = "hylla_workflow_resume";
        let control = self
            .workflow_control()
            .ok_or_else(|| not_configured(TOOL))?;
        control
            .resume(params)
            .await
            .map(Json)
            .map_err(|err| refused(TOOL, err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run that finished but was not audited is its own refusal, and the error's data names
    /// the run and its status: the caller must be able to tell finished work from failed work.
    #[test]
    fn an_unaudited_run_names_itself_in_the_refusal() {
        let err = refused(
            "hylla_workflow_run",
            WorkflowControlError {
                refusal: WorkflowRefusal::Unaudited,
                message: "workflow run wr-1 finished Completed but its audit report was not \
                          recorded"
                    .to_owned(),
                run: Some(WorkflowRunOutput {
                    run_id: "wr-1".to_owned(),
                    status: "completed".to_owned(),
                    error: None,
                    suspended: None,
                }),
            },
        );
        assert_eq!(
            err.data,
            Some(serde_json::json!({
                "hylla_error": "workflow-run-unaudited",
                "run": { "run_id": "wr-1", "status": "completed" }
            }))
        );

        let plain = refused(
            "hylla_workflow_run",
            WorkflowControlError {
                refusal: WorkflowRefusal::Failed,
                message: "boom".to_owned(),
                run: None,
            },
        );
        assert_eq!(
            plain.data,
            Some(serde_json::json!({ "hylla_error": "workflow-run-failed" }))
        );
    }

    /// A storage fault's wire says only that the call cannot complete, as the board tools do, and
    /// a run that ended stays named beside it.
    #[test]
    fn a_fault_reads_as_cannot_complete_on_the_wire() {
        let err = refused(
            "hylla_workflow_run",
            WorkflowControlError {
                refusal: WorkflowRefusal::ReadCannotComplete,
                message: crate::tools::card::BOARD_DATA_FAILED.to_owned(),
                run: Some(WorkflowRunOutput {
                    run_id: "wr-1".to_owned(),
                    status: "completed".to_owned(),
                    error: None,
                    suspended: None,
                }),
            },
        );
        assert_eq!(err.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(
            err.message,
            "`hylla_workflow_run` cannot complete: board data failed a check; the server log has \
             the detail"
        );
        assert_eq!(
            err.data,
            Some(serde_json::json!({
                "hylla_error": "read-cannot-complete",
                "run": { "run_id": "wr-1", "status": "completed" }
            }))
        );
    }
}
