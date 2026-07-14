//! `hylla-workflow` — declarative typed-DAG workflow engine (SPEC §14.2).
//!
//! W1 (foundation) lands the parts everything downstream contracts against:
//! - [`def`] — the serde-JSON DAG types ([`WorkflowDefinition`]/[`Graph`]/[`Node`])
//!   + byte-stable round-trip + canonical-JSON `input_hash`/`content_hash`.
//! - [`validate`] — the static per-delta validator (typed `{code,path,message}`).
//! - [`selector`] — lexically-scoped step [`Selector`]s + `step_key` instancing.
//!
//! W4 adds the runtime observation layer:
//! - [`event`] — the closed [`EventName`] taxonomy + UUIDv7 [`Event`] envelope +
//!   persist-then-broadcast [`EventEmitter`] over the append-only settings.db log.
//! - [`board`] — the versioned PURE kanban fold ([`Board`]) of events → columns.
//!
//! W3 adds the sandboxed JS hook runtime (§1.1.28 security invariant):
//! - [`hooks`] — the rquickjs/quickjs-ng [`HookRuntime`] with all four guardrails
//!   (memory/stack/interrupt-ops+deadline/gc) + injected `hylla` ops-only surface
//!   + seeded deterministic clock/rng, backing conditional/fan-out/reducer hooks.
//!
//! W5 adds the executor:
//! - [`engine`] — the [`Engine`] driving a pinned def by readiness with bounded
//!   concurrency (`JoinSet` + `Semaphore`), retries, a durable resume [`StepCache`]
//!   keyed `(run_id, step_key, input_hash)`, cancel-as-tree-kill, and the single
//!   [`AgentSpawner`] seam (§1.1.30) pinning branch+snapshot on every agent spawn.
//!
//! W8 adds the end-of-workflow audit agent (SPEC §14.2/§14.5, DL-10):
//! - [`audit_agent`] — the closed MAST [`FailureMode`] taxonomy (14 verified
//!   arXiv-2503.13657v3 modes), the typed [`AuditReport`] (contribution % +
//!   findings + `audit_discrepancy` events + prompting-vs-model verdict) with a
//!   stub-value guard, and [`spawn_audit`] routing the auditor through the
//!   [`AgentSpawner`] seam `run_kind = audit` (itself audited).
//!
//! Persistence deliberately RIDES the existing `hylla-settings` repos (the
//! `workflow_defs` JSON envelope + the `workflow_events` append-only log), so no
//! schema is duplicated. [`WorkflowDefinition::persist`]/[`load`] serialize the
//! typed DAG; [`EventEmitter`] appends/streams events through that log.

pub mod audit_agent;
pub mod board;
pub mod def;
pub mod engine;
pub mod event;
pub mod fusion;
pub mod hooks;
pub mod selector;
pub mod validate;

pub use audit_agent::{
    AUDIT_RUN_KIND, AgentContribution, AgentRunView, AuditDiscrepancy, AuditReport,
    AuditReportError, AuditSuspect, ClaimedCheck, EvidenceVerdict, FailureMode, MastFinding,
    RootCause, SpawnAuditError, ToolCallView, audit_report_prompt, audit_workflow, spawn_audit,
};
pub use board::{Board, Column};
pub use def::{
    Arm, DEFINITION_SCHEMA_VERSION, Edge, Graph, Inputs, Node, WorkflowDefinition, canonical_json,
    conditional_input_hash, input_hash,
};
pub use engine::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, Engine,
    EngineError, RetryPolicy, RunReport, RunSpec, RunStatus, SpawnAuthority, StepCache, StepResult,
};
pub use event::{
    Event, EventEmitter, EventError, EventId, EventIdGen, EventListing, EventName, EventScope,
};
pub use fusion::{
    BlindEval, Contribution, EvalRecord, FusionConfig, FusionCtx, FusionError, FusionOutcome,
    JudgeVerdict, PanelResponse, Segment, attribute, ensure_eval_gate, fuse, fuse_naive,
};
pub use hooks::{HookError, HookKind, HookLimits, HookRuntime};
pub use selector::{Selector, StepKey, StepSeg, resolves};
pub use validate::{MAX_NESTING, ValidationCode, ValidationError, validate};

use hylla_settings::{SettingsDb, SettingsError};
use thiserror::Error;

/// Failures round-tripping a [`WorkflowDefinition`] through `settings.db`.
/// Typed (never string-matched): a driver/`CHECK` failure and a JSON
/// (de)serialization failure are distinct branches.
#[derive(Debug, Error)]
pub enum WorkflowPersistError {
    /// The underlying `settings.db` repo failed (driver, `CHECK(json_valid)`, …).
    #[error("settings.db workflow repo error: {0}")]
    Settings(#[from] SettingsError),
    /// The stored envelope failed to (de)serialize into the typed DAG — a
    /// version skew or corruption, surfaced loudly rather than coerced.
    #[error("workflow definition (de)serialization failed: {0}")]
    Json(#[from] serde_json::Error),
}

impl WorkflowDefinition {
    /// Upserts this definition into `settings.db` (via the `workflow_defs` repo).
    /// The typed DAG serializes to the repo's JSON `definition` column.
    ///
    /// # Errors
    /// [`WorkflowPersistError`] on serialization or storage failure.
    pub async fn persist(&self, db: &SettingsDb) -> Result<(), WorkflowPersistError> {
        let value = serde_json::to_value(self)?;
        db.workflow_upsert(&self.id, &self.name, self.schema_version, &value)
            .await?;
        Ok(())
    }

    /// Loads a definition by id; miss = `Ok(None)`.
    ///
    /// # Errors
    /// [`WorkflowPersistError`] on storage failure or a stored envelope that no
    /// longer deserializes into the current DAG shape.
    pub async fn load(db: &SettingsDb, id: &str) -> Result<Option<Self>, WorkflowPersistError> {
        match db.workflow_get(id).await? {
            Some(row) => Ok(Some(serde_json::from_value(row.definition)?)),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::def::Inputs;

    /// AC: a definition persists to and loads from a REAL in-memory
    /// `settings.db` unchanged (no mocks — real libsql via hylla-settings).
    #[tokio::test]
    async fn persist_then_load_roundtrip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let def = WorkflowDefinition {
            id: "wf1".into(),
            name: "Round".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "enrichment".into(),
                    inputs: Inputs::new(),
                }],
                edges: vec![],
            },
        };
        def.persist(&db).await.expect("persist");
        let loaded = WorkflowDefinition::load(&db, "wf1")
            .await
            .expect("load")
            .expect("present");
        assert_eq!(def, loaded);
        // Content hash survives the storage round-trip.
        assert_eq!(def.content_hash(), loaded.content_hash());
    }

    #[tokio::test]
    async fn load_miss_is_none() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            WorkflowDefinition::load(&db, "nope")
                .await
                .expect("load")
                .is_none()
        );
    }
}
