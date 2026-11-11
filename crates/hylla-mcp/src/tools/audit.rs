//! `hylla_audit_query_{workflow,agent,run}` — read-only projections over the
//! `audit.db` tool-call stream (SPEC §1.1.31 / §14.5).
//!
//! Ground truth for honesty checks lives in the THIRD database (`audit.db`,
//! distinct from corpus + settings): every hylla-spawned agent's finished run
//! promotes its transcript there, keyed by `workflow_id` / `agent_id` /
//! `run_id`. These three tools expose that stream over MCP:
//!   - `..._workflow` / `..._agent` → the run rows for one workflow / agent,
//!     newest-started first ([`hylla_audit::RunMeta`]);
//!   - `..._run` → one run's ORDERED tool-call stream
//!     ([`hylla_audit::ToolCallRecord`]) — the per-run rows the audit exists
//!     to surface.
//!
//! Cursor-drained by default (SPEC §1.1.22 NO SILENT CAPS): a limit-less query
//! drains fully (`truncated=false`); an explicit `limit` is the ONLY thing that
//! may cut rows, and when it does the wire output's `truncated=true` reports it.
//! An unknown/empty key is an empty result, never an error — a workflow with no
//! promoted runs simply has none yet.
//!
//! Read-only by construction: this module NEVER promotes/gc's — it holds an
//! [`hylla_audit::AuditDb`] handle only to query it. The handle is optional on
//! [`HyllaServer`](crate::HyllaServer); a server with none configured fails LOUD
//! ([`AuditQueryToolError::AuditNotConfigured`](crate::tools::audit::AuditQueryToolError::AuditNotConfigured)) rather than fabricating an
//! empty stream (that would be indistinguishable from "no runs yet").

use hylla_audit::{RunMeta, ToolCallRecord};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every audit-query tool method fails with one of these — a local type (not a
/// shared MCP error) for the same reason `tools::skill::SkillToolError` is:
/// each tool module owns its own failure surface so a variant added for one
/// tool never widens another's contract.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AuditQueryToolError {
    /// No `audit.db` handle is wired on this server. Fail LOUD rather than
    /// returning an empty stream: absent-audit and no-runs-yet are different
    /// states a caller must be able to tell apart (a headless read-only server
    /// that never wired audit vs a workflow that genuinely has no runs).
    #[error("audit query unavailable: no audit.db configured on this server")]
    AuditNotConfigured,
    /// The underlying `audit.db` read failed (driver / row reconstruction).
    #[error(transparent)]
    Audit(#[from] hylla_audit::AuditError),
}

impl From<AuditQueryToolError> for rmcp::ErrorData {
    fn from(err: AuditQueryToolError) -> Self {
        rmcp::ErrorData::internal_error(err.to_string(), None)
    }
}

/// One `runs` row, wire-shaped — mirrors [`RunMeta`] field-for-field.
/// `hylla-audit`'s [`RunMeta`] derives `Serialize`/`Deserialize` but not
/// `JsonSchema`, so this local DTO carries the schema derive the MCP tool
/// output needs without a schemars dep leaking into `hylla-audit`.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct RunMetaDto {
    /// UUIDv7 run identity.
    pub run_id: String,
    /// Owning workflow id, or `None` for a standalone run.
    pub workflow_id: Option<String>,
    /// The isolated agent that produced the run.
    pub agent_id: String,
    /// Coarse run classifier (`enrichment` / `fusion` / `judge` / `audit`).
    pub run_kind: String,
    /// The workflow DAG step key, or `None` outside a step.
    pub step_key: Option<String>,
    /// Harness that launched the agent (`claude` / `codex` / `omp`).
    pub harness: String,
    /// Model id the agent ran on.
    pub model: String,
    /// Run start, epoch millis.
    pub started_ms: i64,
    /// Run end, epoch millis, or `None` if no end was recorded.
    pub ended_ms: Option<i64>,
    /// Terminal outcome label (`ok` / `error` / `cancelled`).
    pub outcome: String,
    /// Opaque token-usage JSON, verbatim.
    pub usage_json: String,
    /// xxHash64 (hex) of the full promoted transcript.
    pub transcript_xxh64: String,
    /// The builtin-tool floor the run applied, verbatim JSON (an object carrying
    /// every floor field), or `None` for a run that recorded none. An empty floor
    /// is a full-shell spawn and must not read as a missing field.
    pub applied_deny_json: Option<String>,
    /// Why a run that did not succeed stopped, in the agent's own words, bounded with any cut
    /// stated; `None` for a run that succeeded or recorded no reason.
    pub failure_detail: Option<String>,
    /// The workflow RUN that spawned the agent (`workflow_id` names only its definition), or
    /// `None` for a run no workflow run spawned.
    pub workflow_run_id: Option<String>,
    /// Bytes of the terminal answer the agent returned, or `None` for a run that recorded no
    /// count.
    pub output_bytes: Option<i64>,
}

impl From<RunMeta> for RunMetaDto {
    fn from(r: RunMeta) -> Self {
        // DESTRUCTURE, not field-access: a field added to `hylla-audit`'s
        // `RunMeta` then fails THIS build (missing binding) instead of being
        // silently dropped from the wire DTO — a fail-loud contract-drift guard
        // between the two mirrored, separately-versioned crates. `RunMeta` is
        // not `#[non_exhaustive]`, so the exhaustive bind is enforceable here.
        let RunMeta {
            run_id,
            workflow_id,
            agent_id,
            run_kind,
            step_key,
            harness,
            model,
            started_ms,
            ended_ms,
            outcome,
            usage_json,
            transcript_xxh64,
            applied_deny_json,
            failure_detail,
            workflow_run_id,
            output_bytes,
        } = r;
        Self {
            run_id,
            workflow_id,
            agent_id,
            run_kind,
            step_key,
            harness,
            model,
            started_ms,
            ended_ms,
            outcome,
            usage_json,
            transcript_xxh64,
            applied_deny_json,
            failure_detail,
            workflow_run_id,
            output_bytes,
        }
    }
}

/// One `tool_calls` row, wire-shaped — mirrors [`ToolCallRecord`]. Local DTO
/// for the same JsonSchema reason as [`RunMetaDto`].
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ToolCallDto {
    /// Monotonic per-run sequence number (0-based).
    pub seq: i64,
    /// Call timestamp, epoch millis.
    pub ts_ms: i64,
    /// Tool invoked (wire name).
    pub tool_name: String,
    /// Opaque call-arguments JSON, verbatim.
    pub args_json: String,
    /// Digest of the result payload (not the payload).
    pub result_digest: String,
    /// Byte length of the full result payload.
    pub result_bytes: i64,
    /// `true` iff the call errored.
    pub is_error: bool,
}

impl From<ToolCallRecord> for ToolCallDto {
    fn from(c: ToolCallRecord) -> Self {
        // Destructure for the same fail-loud drift guard as `RunMetaDto::from`:
        // a new `ToolCallRecord` field breaks this build rather than vanishing
        // from the wire.
        let ToolCallRecord {
            seq,
            ts_ms,
            tool_name,
            args_json,
            result_digest,
            result_bytes,
            is_error,
        } = c;
        Self {
            seq,
            ts_ms,
            tool_name,
            args_json,
            result_digest,
            result_bytes,
            is_error,
        }
    }
}

/// Wire params for `hylla_audit_query_workflow`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditQueryWorkflowParams {
    /// The workflow whose runs to list.
    pub workflow_id: String,
    /// Explicit row cap. Omitted = cursor-drained (every match). Present =
    /// the ONLY truncation source; when it cuts rows the output's `truncated`
    /// reports it (SPEC §1.1.22).
    pub limit: Option<u32>,
}

/// Wire params for `hylla_audit_query_agent`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditQueryAgentParams {
    /// The agent whose runs to list.
    pub agent_id: String,
    /// Explicit row cap (see [`AuditQueryWorkflowParams::limit`]).
    pub limit: Option<u32>,
}

/// Wire params for `hylla_audit_query_run`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditQueryRunParams {
    /// The run whose ORDERED tool-call stream to list.
    pub run_id: String,
    /// Explicit row cap (see [`AuditQueryWorkflowParams::limit`]).
    pub limit: Option<u32>,
}

/// `hylla_audit_query_{workflow,agent}` output — the run rows plus the explicit
/// truncation flag (never a silent cap).
#[derive(Debug, Serialize, JsonSchema)]
pub struct AuditRunsOutput {
    /// The matched runs, newest-started first, honoring any `limit`.
    pub runs: Vec<RunMetaDto>,
    /// `true` iff an explicit `limit` cut rows that otherwise exist.
    pub truncated: bool,
}

/// `hylla_audit_query_run` output — one run's ordered tool-call stream plus the
/// truncation flag.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AuditRunCallsOutput {
    /// The run's tool calls in `seq` order, honoring any `limit`.
    pub tool_calls: Vec<ToolCallDto>,
    /// `true` iff an explicit `limit` cut rows that otherwise exist.
    pub truncated: bool,
}

#[tool_router(router = audit_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists the promoted runs for one workflow, newest-started first.
    #[tool(
        name = "hylla_audit_query_workflow",
        description = "Lists the audit.db runs promoted under a workflow id, newest first."
    )]
    async fn hylla_audit_query_workflow_tool(
        &self,
        Parameters(params): Parameters<AuditQueryWorkflowParams>,
    ) -> Result<Json<AuditRunsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_audit_query_workflow")?;
        self.run_audit_query_workflow(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists the promoted runs for one agent, newest-started first.
    #[tool(
        name = "hylla_audit_query_agent",
        description = "Lists the audit.db runs promoted for an agent id, newest first."
    )]
    async fn hylla_audit_query_agent_tool(
        &self,
        Parameters(params): Parameters<AuditQueryAgentParams>,
    ) -> Result<Json<AuditRunsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_audit_query_agent")?;
        self.run_audit_query_agent(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists one run's ordered tool-call stream — the per-run rows the audit
    /// exists to surface for honesty checks.
    #[tool(
        name = "hylla_audit_query_run",
        description = "Lists one run's ordered tool-call stream from audit.db."
    )]
    async fn hylla_audit_query_run_tool(
        &self,
        Parameters(params): Parameters<AuditQueryRunParams>,
    ) -> Result<Json<AuditRunCallsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_audit_query_run")?;
        self.run_audit_query_run(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_audit_query_workflow(
        &self,
        params: AuditQueryWorkflowParams,
    ) -> Result<AuditRunsOutput, AuditQueryToolError> {
        let listing = self
            .audit_db()?
            .runs_by_workflow(&params.workflow_id, params.limit.map(|n| n as usize))
            .await?;
        Ok(AuditRunsOutput {
            runs: listing.items.into_iter().map(RunMetaDto::from).collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_audit_query_agent(
        &self,
        params: AuditQueryAgentParams,
    ) -> Result<AuditRunsOutput, AuditQueryToolError> {
        let listing = self
            .audit_db()?
            .runs_by_agent(&params.agent_id, params.limit.map(|n| n as usize))
            .await?;
        Ok(AuditRunsOutput {
            runs: listing.items.into_iter().map(RunMetaDto::from).collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_audit_query_run(
        &self,
        params: AuditQueryRunParams,
    ) -> Result<AuditRunCallsOutput, AuditQueryToolError> {
        let listing = self
            .audit_db()?
            .tool_calls(&params.run_id, params.limit.map(|n| n as usize))
            .await?;
        Ok(AuditRunCallsOutput {
            tool_calls: listing.items.into_iter().map(ToolCallDto::from).collect(),
            truncated: listing.truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_audit::{AuditDb, Contribution, RunMeta, ToolCallRecord};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn run(id: &str, workflow: Option<&str>, agent: &str, started_ms: i64) -> RunMeta {
        RunMeta {
            run_id: id.to_owned(),
            workflow_id: workflow.map(str::to_owned),
            agent_id: agent.to_owned(),
            run_kind: "enrichment".to_owned(),
            step_key: Some("s1".to_owned()),
            harness: "claude".to_owned(),
            model: "opus".to_owned(),
            started_ms,
            ended_ms: Some(started_ms + 1_000),
            outcome: "ok".to_owned(),
            usage_json: r#"{"in":10,"out":20}"#.to_owned(),
            transcript_xxh64: "deadbeef".to_owned(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: None,
            output_bytes: None,
        }
    }

    fn call(seq: i64) -> ToolCallRecord {
        ToolCallRecord {
            seq,
            ts_ms: 1_000 + seq,
            tool_name: "hylla_search".to_owned(),
            args_json: "{}".to_owned(),
            result_digest: "abc".to_owned(),
            result_bytes: 42,
            is_error: seq % 2 == 1,
        }
    }

    /// A `HyllaServer` backed by real in-memory storage AND a real in-memory
    /// `audit.db` seeded with one promoted run (`r1`, workflow `wf1`, agent
    /// `a`) carrying a 3-call stream — the fixture every query test drills.
    async fn server_with_seeded_audit() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let audit = AuditDb::open_in_memory().await.expect("open audit");
        let calls: Vec<_> = (0..3).map(call).collect();
        audit
            .promote(
                &run("r1", Some("wf1"), "a", 100),
                &calls,
                &[Contribution {
                    step_key: Some("s1".to_owned()),
                    region_anchor_xxh64: "cafe".to_owned(),
                    agent_id: "a".to_owned(),
                    pct: 1.0,
                }],
            )
            .await
            .expect("promote r1");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_audit(audit)
    }

    /// AC1: each tool returns the rows for its key against a REAL promoted run
    /// — workflow → its run, agent → its run, run → its ordered tool-call
    /// stream.
    #[tokio::test]
    async fn each_tool_returns_rows_for_its_key_from_a_real_promoted_run() {
        let server = server_with_seeded_audit().await;

        let wf = server
            .run_audit_query_workflow(AuditQueryWorkflowParams {
                workflow_id: "wf1".into(),
                limit: None,
            })
            .await
            .expect("workflow query");
        assert!(!wf.truncated);
        assert_eq!(wf.runs.len(), 1);
        assert_eq!(wf.runs[0].run_id, "r1");
        assert_eq!(wf.runs[0].workflow_id.as_deref(), Some("wf1"));

        let agent = server
            .run_audit_query_agent(AuditQueryAgentParams {
                agent_id: "a".into(),
                limit: None,
            })
            .await
            .expect("agent query");
        assert_eq!(agent.runs.len(), 1);
        assert_eq!(agent.runs[0].agent_id, "a");

        let calls = server
            .run_audit_query_run(AuditQueryRunParams {
                run_id: "r1".into(),
                limit: None,
            })
            .await
            .expect("run query");
        assert!(!calls.truncated);
        // The full 3-call stream, in seq order.
        assert_eq!(
            calls.tool_calls.iter().map(|c| c.seq).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    /// AC2: cursor-drained by default; an explicit `limit` smaller than the
    /// match set reports `truncated=true` without silently dropping the fact
    /// (SPEC §1.1.22). Proven on BOTH the run-listing path (workflow) and the
    /// tool-call path (run).
    #[tokio::test]
    async fn explicit_limit_reports_truncation_default_drains() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let audit = AuditDb::open_in_memory().await.expect("open audit");
        // Three runs under wf1 (agent a), so a limit of 1 must truncate.
        audit
            .promote(&run("r1", Some("wf1"), "a", 100), &[], &[])
            .await
            .expect("r1");
        audit
            .promote(&run("r2", Some("wf1"), "a", 200), &[], &[])
            .await
            .expect("r2");
        audit
            .promote(
                &run("r3", Some("wf1"), "a", 300),
                &(0..4).map(call).collect::<Vec<_>>(),
                &[],
            )
            .await
            .expect("r3");
        let server =
            HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_audit(audit);

        // Default drains all three, no truncation.
        let full = server
            .run_audit_query_workflow(AuditQueryWorkflowParams {
                workflow_id: "wf1".into(),
                limit: None,
            })
            .await
            .expect("full");
        assert_eq!(full.runs.len(), 3);
        assert!(!full.truncated);

        // Explicit limit=1 => one row + truncated reported.
        let capped = server
            .run_audit_query_workflow(AuditQueryWorkflowParams {
                workflow_id: "wf1".into(),
                limit: Some(1),
            })
            .await
            .expect("capped");
        assert_eq!(capped.runs.len(), 1);
        assert!(capped.truncated, "explicit limit must report truncation");

        // Same contract on the tool-call stream: r3 has 4 calls, limit=2.
        let capped_calls = server
            .run_audit_query_run(AuditQueryRunParams {
                run_id: "r3".into(),
                limit: Some(2),
            })
            .await
            .expect("capped calls");
        assert_eq!(capped_calls.tool_calls.len(), 2);
        assert!(capped_calls.truncated);
    }

    /// AC5: an unknown/empty key is a typed EMPTY result, never an error —
    /// a workflow / agent / run with no promoted rows simply has none.
    #[tokio::test]
    async fn unknown_key_is_empty_not_error() {
        let server = server_with_seeded_audit().await;

        let wf = server
            .run_audit_query_workflow(AuditQueryWorkflowParams {
                workflow_id: "no-such-workflow".into(),
                limit: None,
            })
            .await
            .expect("unknown workflow is Ok(empty)");
        assert!(wf.runs.is_empty());
        assert!(!wf.truncated);

        let agent = server
            .run_audit_query_agent(AuditQueryAgentParams {
                agent_id: "no-such-agent".into(),
                limit: None,
            })
            .await
            .expect("unknown agent is Ok(empty)");
        assert!(agent.runs.is_empty());

        let calls = server
            .run_audit_query_run(AuditQueryRunParams {
                run_id: "no-such-run".into(),
                limit: None,
            })
            .await
            .expect("unknown run is Ok(empty)");
        assert!(calls.tool_calls.is_empty());
        assert!(!calls.truncated);
    }

    /// Fail-loud: a server with NO `audit.db` wired refuses the query with a
    /// typed [`AuditQueryToolError::AuditNotConfigured`] rather than
    /// fabricating an empty stream indistinguishable from "no runs yet".
    #[tokio::test]
    async fn no_audit_db_configured_is_typed_fail_loud() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let err = server
            .run_audit_query_workflow(AuditQueryWorkflowParams {
                workflow_id: "wf1".into(),
                limit: None,
            })
            .await
            .expect_err("no audit.db must fail loud");
        assert!(matches!(err, AuditQueryToolError::AuditNotConfigured));
    }

    /// AC4 (doc surface 1 — the human-readable table): the three audit tools
    /// appear in the GENERATED markdown docs (SPEC §1.1.26), driven from
    /// `registry::REGISTRY`. This table is wire-name/status/summary only — the
    /// PARAM SCHEMAS are the SECOND generated doc surface, asserted separately
    /// in `generated_tool_schemas_expose_each_audit_tools_params` below.
    #[test]
    fn generated_docs_include_the_three_audit_tools() {
        let docs = crate::view::generate_docs();
        for wire in [
            "hylla_audit_query_workflow",
            "hylla_audit_query_agent",
            "hylla_audit_query_run",
        ] {
            assert!(
                docs.contains(&format!("`{wire}`")),
                "generated docs missing {wire}"
            );
        }
    }

    /// AC4 (doc surface 2 — the `with param schemas` clause): the machine-facing
    /// generated docs are each tool's `input_schema`, auto-derived from the
    /// `#[tool]`/`JsonSchema` `*Params` types and shipped to clients via the
    /// live router's `tools/list`. This drills the REAL router (not the markdown
    /// table, which carries no schemas) and asserts every audit tool's schema
    /// names its own params — closing the half of AC4 the markdown test cannot.
    #[test]
    fn generated_tool_schemas_expose_each_audit_tools_params() {
        let tools = HyllaServer::combined_tool_router().list_all();
        for (wire, params) in [
            ("hylla_audit_query_workflow", &["workflow_id", "limit"][..]),
            ("hylla_audit_query_agent", &["agent_id", "limit"][..]),
            ("hylla_audit_query_run", &["run_id", "limit"][..]),
        ] {
            let tool = tools
                .iter()
                .find(|t| t.name.as_ref() == wire)
                .unwrap_or_else(|| panic!("router missing {wire}"));
            let schema = serde_json::to_string(&*tool.input_schema)
                .expect("input_schema serializes to JSON");
            for param in params {
                assert!(
                    schema.contains(&format!("\"{param}\"")),
                    "{wire} input_schema missing param {param}: {schema}"
                );
            }
        }
    }

    /// AC3-adjacent (SPEC §1.1.7 tool-identity gate, per-tool): the scope guard
    /// on each audit wrapper rejects a `tools_deny`-ed wire name with the typed
    /// [`McpError::ToolNotEnabled`] path BEFORE touching `audit.db` (so no audit
    /// handle is even needed). The generic view.rs `tools_deny` tests cover the
    /// list-visibility half; this covers the direct-`call_tool` half for exactly
    /// these three tools.
    #[tokio::test]
    async fn denied_scope_rejects_each_audit_tool_before_touching_audit_db() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let mut scope = ScopeBinding::unrestricted();
        scope.tools_deny = [
            "hylla_audit_query_workflow",
            "hylla_audit_query_agent",
            "hylla_audit_query_run",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        // No `.with_audit(..)`: a denied call must fail at the scope gate, never
        // reach the (absent) audit handle.
        let server = HyllaServer::new(scope, Arc::new(storage));

        // `Json<T>` isn't `Debug`, so match the `Err` arm directly rather than
        // `.expect_err` (which needs `T: Debug`).
        let Err(wf) = server
            .hylla_audit_query_workflow_tool(Parameters(AuditQueryWorkflowParams {
                workflow_id: "wf1".into(),
                limit: None,
            }))
            .await
        else {
            panic!("denied workflow tool must reject");
        };
        assert!(wf.message.contains("hylla_audit_query_workflow"));

        let Err(agent) = server
            .hylla_audit_query_agent_tool(Parameters(AuditQueryAgentParams {
                agent_id: "a".into(),
                limit: None,
            }))
            .await
        else {
            panic!("denied agent tool must reject");
        };
        assert!(agent.message.contains("hylla_audit_query_agent"));

        let Err(run) = server
            .hylla_audit_query_run_tool(Parameters(AuditQueryRunParams {
                run_id: "r1".into(),
                limit: None,
            }))
            .await
        else {
            panic!("denied run tool must reject");
        };
        assert!(run.message.contains("hylla_audit_query_run"));
    }
}
