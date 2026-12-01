//! `hylla-workflow` — declarative typed-DAG workflow engine.
//!
//! Foundation — the parts everything downstream contracts against:
//! - [`def`] — the serde-JSON DAG types ([`WorkflowDefinition`]/[`Graph`]/[`Node`])
//!   + byte-stable round-trip + canonical-JSON `input_hash`/`content_hash`.
//! - [`mod@validate`] — the static per-delta validator (typed `{code,path,message}`).
//! - [`selector`] — lexically-scoped step [`Selector`]s + `step_key` instancing.
//!
//! Runtime observation:
//! - [`event`] — the OPEN declared [`EventName`] registry + UUIDv7 [`Event`]
//!   envelope carrying the event that caused it + persist-then-broadcast
//!   [`EventEmitter`] over the append-only settings.db log.
//! - [`board`] — the versioned PURE kanban fold ([`Board`]) of events → columns.
//!
//! Sandboxed JS hooks (capability-scoped, guardrails set at
//! construction):
//! - [`hooks`] — the rquickjs/quickjs-ng [`HookRuntime`] with all four guardrails
//!   (memory/stack/interrupt-ops+deadline/gc), an injected `hylla` ops-only
//!   surface and a seeded deterministic clock/rng, over the OPEN
//!   [`HookKindRegistry`] whose names and result shapes come from the declaration.
//!
//! Execution:
//! - [`engine`] — the [`Engine`] driving a pinned def by readiness with bounded
//!   concurrency (`JoinSet` + `Semaphore`), retries, a durable resume [`StepCache`]
//!   keyed `(run_id, step_key, input_hash)`, cancel-as-tree-kill, and the single
//!   [`AgentSpawner`] seam (agents spawn through the harness
//!   runner) pinning branch+snapshot onto each [`AgentSpawnRequest`] it builds.
//!
//! End-of-workflow audit:
//! - [`audit_agent`] — the open [`FailureTaxonomy`] registry whose shipped default
//!   seeds MAST's 14 verified arXiv-2503.13657v3 modes and which refuses an
//!   undeclared [`FailureMode`] by name, the typed [`AuditReport`] (per-agent percent
//!   shares in `[0,100]` — the range `AuditReport::validate` enforces — plus
//!   findings + `audit_discrepancy` events + prompting-vs-model verdict) with a
//!   stub-value guard, and [`spawn_audit`] routing the auditor through the
//!   [`AgentSpawner`] seam `run_kind = audit` (itself audited).
//!
//! Spawn containment:
//! - [`lineage`] — [`SpawnLineage`], the serde carrier shaped to move ancestry
//!   across a process boundary. UNENFORCED AT HEAD: its uses are the definition
//!   in `lineage.rs`, the re-export below, the [`EngineError::MissingSpawnLineage`]
//!   docstring and that module's `#[cfg(test)]` block, so nothing in production
//!   constructs, serializes or reads one and a fresh CLI process still starts at
//!   depth 0. `depth` is an observation the carrier does not reinterpret as a
//!   limit — see `lineage`'s own module docs for what its round-trip test drives.
//!
//! Persistence deliberately RIDES the existing `hylla-settings` repos (the
//! `workflow_defs` JSON envelope + the `workflow_events` append-only log), so no
//! schema is duplicated. [`WorkflowDefinition::persist`]/[`load`](WorkflowDefinition::load) serialize the
//! typed DAG; [`EventEmitter`] appends/streams events through that log.

pub mod audit_agent;
pub mod board;
pub mod def;
pub mod defaults;
pub mod engine;
pub mod event;
pub mod hooks;
pub mod lineage;
pub mod selector;
pub mod validate;

pub use audit_agent::{
    AUDIT_RUN_KIND, AgentContribution, AgentRunView, AuditDiscrepancy, AuditReport,
    AuditReportError, AuditSpawn, AuditSuspect, ClaimedCheck, DECLARED_MODES_KEY, EVIDENCE_KEY,
    EvidenceVerdict, FailureFinding, FailureMode, FailureModeDecl, FailureTaxonomy, RootCause,
    SpawnAuditError, TaxonomyError, ToolCallView, audit_declared_modes, audit_workflow,
    spawn_audit,
};
pub mod board_decl;
pub mod board_eval;

pub use board::{Board, Column};
pub use board_decl::{
    BoardAxes, BoardDeclaration, BoardEffect, BoardEndpoint, BoardMetadataAxis, BoardPlacementAxis,
    BoardPredicate, BoardTransition, CommandUnavailable,
};
pub use def::{
    Arm, COMPOSITE_KIND, CompositeDef, CompositeError, CompositeLibrary, DEFINITION_SCHEMA_VERSION,
    Edge, ForEach, Gate, GateExpiry, Graph, Inputs, ItemExhausted, ItemRetry, Node, PromptKey,
    SchemaShapeError, Subscription, WorkflowDefinition, canonical_json, conditional_input_hash,
    definition_json_schema, executable_node_kinds, input_hash,
};
pub use defaults::{
    ResetError, SeedError, SeedReport, ShippedComponent, ShippedProfile, ShippedPrompt,
    reset_to_shipped, seed_shipped_defaults, shipped_default_definitions,
    shipped_delivered_prompts, shipped_differences, shipped_prompt_components,
    shipped_prompt_seeds, shipped_prompts, shipped_rendered_prompts,
};
pub use engine::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, Driven, Engine,
    EngineError, RetryPolicy, RunReport, RunSpec, RunStart, RunStatus, SpawnAuthority, StepCache,
    StepResult, SuspendedGate, TypedStepTarget, refuse_unknown_end,
};
pub use event::{
    Event, EventEmitter, EventError, EventId, EventIdGen, EventListing, EventName, EventScope,
};
pub use hooks::{
    HookError, HookKind, HookKindDecl, HookKindError, HookKindRegistry, HookLimits, HookRuntime,
    JsonShape, SHIPPED_HOOK_KINDS, SHIPPED_PREDICATE_KIND,
};
pub use lineage::SpawnLineage;
pub use selector::{Selector, StepKey, StepSeg, resolves};
pub use validate::{MAX_NESTING, ValidationCode, ValidationError, validate};

use hylla_settings::{SettingsDb, SettingsError};
use serde_json::Value;
use thiserror::Error;

/// Failures round-tripping a [`WorkflowDefinition`] through `settings.db`.
///
/// Typed (never string-matched) — each branch is a distinct fail-loud gate so
/// callers/tests discriminate via `matches!` on the variant, never a message
/// substring. The gate is HERE (the typed crate), not in the
/// `Value`-typed `hylla-settings` repo (dep direction: settings cannot see the
/// DAG types), so a bad def is rejected BEFORE any row is written on persist and
/// AFTER deserialization on load.
#[derive(Debug, Error)]
pub enum WorkflowPersistError {
    /// The underlying `settings.db` repo failed (driver, `CHECK(json_valid)`, …).
    #[error("settings.db workflow repo error: {0}")]
    Settings(#[from] SettingsError),
    /// The stored envelope failed to (de)serialize into the typed DAG — a
    /// version skew or corruption, surfaced loudly rather than coerced.
    #[error("workflow definition (de)serialization failed: {0}")]
    Json(#[from] serde_json::Error),
    /// The def failed static [`fn@validate`] — persist refuses to write it; load
    /// refuses to hand back an invalid stored def. Carries every typed
    /// [`ValidationError`] so the FE/MCP editor pins each to its `path`.
    #[error("workflow definition failed validation ({} violations)", .0.len())]
    Invalid(Vec<ValidationError>),
    /// The def's `schema_version` ≠ [`DEFINITION_SCHEMA_VERSION`]. On persist a
    /// stale-format def is refused (no row written); on load a stored def at any
    /// other version is refused BEFORE it is decoded. Nothing converts one: every
    /// agent step now names its prompt key, and only the definition's author can
    /// choose which registered template a step runs, so the message says how to
    /// re-declare it rather than guessing.
    #[error(
        "workflow definition schema_version {stored} is not the supported version {expected}; \
         nothing converts it, because each agent step must name its own prompt — re-declare \
         the definition with schema_version = {expected}, give every agent step a `prompt` \
         key {{group, node_type, action}} naming a registered prompt template, and upsert it \
         again"
    )]
    SchemaVersionMismatch {
        /// The version found on the def/envelope.
        stored: i64,
        /// The only accepted version ([`DEFINITION_SCHEMA_VERSION`]).
        expected: i64,
    },
    /// The stored envelope's indexed column disagrees with the serialized def
    /// body (`id` or `schema_version`). The `workflow_defs` row duplicates these
    /// as top-level columns for querying; a divergence = corruption/tampering, so
    /// load fails loud rather than trusting either side.
    #[error(
        "workflow envelope/definition mismatch on {field}: envelope={envelope} definition={definition}"
    )]
    EnvelopeMismatch {
        /// The disagreeing field name (`"id"` / `"schema_version"`).
        field: &'static str,
        /// The value on the envelope column.
        envelope: String,
        /// The value inside the serialized definition body.
        definition: String,
    },
    /// A stored DECLARATION referenced a composite that could not be resolved
    /// into the executable node kinds (unknown name, unbound parameter,
    /// malformed reference, unusable stored row). Nothing runs — the refusal
    /// names the composite. Transparent: the composite's own text is already the
    /// headline, and a prefix would only push it further from the reader.
    #[error(transparent)]
    Composite(#[from] CompositeError),
    /// A stored workflow row does not decode as a definition. Named by row and
    /// pointer, because a `Value` decode reports no location of its own. A row
    /// every write path gates cannot reach this shape, so it is corruption or a
    /// raw write, never a declaration the API accepted.
    #[error(
        "Workflow {id:?} is stored in a shape this build cannot read, at {}. Fix it in \
         settings.db, table workflow_defs.",
        def::pointer_label(.path)
    )]
    CorruptDefinition {
        /// The row's id.
        id: String,
        /// JSON pointer into the stored declaration; empty when no narrower
        /// location exists.
        path: String,
        /// The decoder's own account.
        #[source]
        source: serde_json::Error,
    },
}

impl WorkflowDefinition {
    /// Upserts this definition into `settings.db` (via the `workflow_defs` repo)
    /// AFTER passing the two write gates — nothing is written on reject.
    ///
    /// Gates (fail-loud, in order): (1) static [`fn@validate`] → [`Invalid`] on any
    /// violation; (2) `schema_version` must equal [`DEFINITION_SCHEMA_VERSION`] →
    /// [`SchemaVersionMismatch`] otherwise. Only then does the typed DAG
    /// serialize to the repo's JSON `definition` column.
    ///
    /// [`Invalid`]: WorkflowPersistError::Invalid
    /// [`SchemaVersionMismatch`]: WorkflowPersistError::SchemaVersionMismatch
    ///
    /// # Errors
    /// [`WorkflowPersistError`] on validation, schema-version skew, serialization,
    /// or storage failure.
    pub async fn persist(&self, db: &SettingsDb) -> Result<(), WorkflowPersistError> {
        validate(self).map_err(WorkflowPersistError::Invalid)?;
        if self.schema_version != DEFINITION_SCHEMA_VERSION {
            return Err(WorkflowPersistError::SchemaVersionMismatch {
                stored: self.schema_version,
                expected: DEFINITION_SCHEMA_VERSION,
            });
        }
        let value = serde_json::to_value(self)?;
        db.workflow_upsert(&self.id, &self.name, self.schema_version, &value)
            .await?;
        Ok(())
    }

    /// Loads a definition by id; miss = `Ok(None)`.
    ///
    /// Read gates (fail-loud, in order): typed deserialize ([`Json`]) → envelope
    /// vs body consistency (`id` / `schema_version`, [`EnvelopeMismatch`]; the
    /// row's indexed columns are discarded by the naive path, so a tampered
    /// envelope would slip through) → `schema_version` ==
    /// [`DEFINITION_SCHEMA_VERSION`] ([`SchemaVersionMismatch`]) → static
    /// [`fn@validate`] ([`Invalid`]). A stored def that no longer parses/validates
    /// is surfaced, never coerced.
    ///
    /// [`Json`]: WorkflowPersistError::Json
    /// [`EnvelopeMismatch`]: WorkflowPersistError::EnvelopeMismatch
    /// [`SchemaVersionMismatch`]: WorkflowPersistError::SchemaVersionMismatch
    /// [`Invalid`]: WorkflowPersistError::Invalid
    ///
    /// # Errors
    /// [`WorkflowPersistError`] on storage failure or a stored envelope that no
    /// longer deserializes/agrees/validates against the current DAG shape.
    pub async fn load(db: &SettingsDb, id: &str) -> Result<Option<Self>, WorkflowPersistError> {
        let Some(row) = db.workflow_get(id).await? else {
            return Ok(None);
        };
        // Capture the indexed envelope columns BEFORE `definition` is consumed.
        let env_id = row.id;
        let env_schema = row.schema_version;
        Self::gate_stored_version(env_schema, &row.definition)?;
        let def: Self = serde_json::from_value(row.definition)?;
        Self::gate(env_id, env_schema, def).map(Some)
    }

    /// Loads a stored DECLARATION and resolves its composite references against
    /// `lib` BEFORE the typed gates — the production read path for a definition a
    /// user wrote in terms of composites (`judge`, `fusion`, their own).
    ///
    /// Resolution is the ONLY difference from [`Self::load`]: the same envelope /
    /// schema-version / [`fn@validate`] gates then run over the LOWERED graph, so a
    /// composite cannot smuggle past a check the executable form must pass. An
    /// unresolvable reference is [`WorkflowPersistError::Composite`] — nothing is
    /// returned, so nothing spawns.
    ///
    /// # Errors
    /// [`WorkflowPersistError`] on storage failure, composite resolution failure,
    /// or a stored declaration that no longer agrees/validates.
    pub async fn load_declared(
        db: &SettingsDb,
        id: &str,
        lib: &CompositeLibrary,
    ) -> Result<Option<Self>, WorkflowPersistError> {
        let Some(row) = db.workflow_get(id).await? else {
            return Ok(None);
        };
        let env_id = row.id;
        let env_schema = row.schema_version;
        Self::gate_stored_version(env_schema, &row.definition)?;
        let def = Self::resolve_row(&env_id, &row.definition, lib)?;
        Self::gate(env_id, env_schema, def).map(Some)
    }

    /// THE PRODUCTION READ every host uses: the declaration resolved against the
    /// composites STORED in `settings.db` that it references
    /// ([`CompositeLibrary::from_settings_for`]).
    ///
    /// One function rather than a library each host builds for itself: a host
    /// resolving against [`CompositeLibrary::shipped`] would run a different
    /// vocabulary from its neighbours, so what a declaration means would depend
    /// on which surface opened it.
    ///
    /// The workflow row is read FIRST: a miss is `Ok(None)` whatever state the
    /// composite rows are in, and only the rows this declaration names are
    /// decoded, so one bad row cannot refuse a workflow that never uses it.
    ///
    /// # Errors
    /// [`WorkflowPersistError`] on storage failure, an unusable REFERENCED
    /// composite, composite resolution failure, or a declaration that no longer
    /// agrees/validates.
    pub async fn load_stored(
        db: &SettingsDb,
        id: &str,
    ) -> Result<Option<Self>, WorkflowPersistError> {
        let Some(row) = db.workflow_get(id).await? else {
            return Ok(None);
        };
        let env_id = row.id;
        let env_schema = row.schema_version;
        Self::gate_stored_version(env_schema, &row.definition)?;
        let lib = CompositeLibrary::from_settings_for(db, &row.definition).await?;
        let def = Self::resolve_row(&env_id, &row.definition, &lib)?;
        Self::gate(env_id, env_schema, def).map(Some)
    }

    /// Lowers the stored declaration, then decodes it, naming the ROW and a
    /// pointer when the decode fails — a composite error there would blame a
    /// composite the row may not even use.
    fn resolve_row(
        id: &str,
        declaration: &Value,
        lib: &CompositeLibrary,
    ) -> Result<Self, WorkflowPersistError> {
        let lowered = lib.lower_declaration(declaration)?;
        <Self as serde::Deserialize>::deserialize(&lowered).map_err(|source| {
            WorkflowPersistError::CorruptDefinition {
                id: id.to_string(),
                path: def::locate_workflow(&lowered),
                source,
            }
        })
    }

    /// The version gate, run on the RAW stored body before it is decoded: a body
    /// in another format fails decoding on whatever field changed, which names
    /// the field and hides that the row is simply a different version.
    ///
    /// A body carrying no integer `schema_version` is left to the decoder, whose
    /// error names the missing field; an envelope disagreeing with the body is
    /// corruption and is refused as such, before either side is trusted.
    fn gate_stored_version(env_schema: i64, body: &Value) -> Result<(), WorkflowPersistError> {
        let Some(stored) = body.get("schema_version").and_then(Value::as_i64) else {
            return Ok(());
        };
        if env_schema != stored {
            return Err(WorkflowPersistError::EnvelopeMismatch {
                field: "schema_version",
                envelope: env_schema.to_string(),
                definition: stored.to_string(),
            });
        }
        if stored != DEFINITION_SCHEMA_VERSION {
            return Err(WorkflowPersistError::SchemaVersionMismatch {
                stored,
                expected: DEFINITION_SCHEMA_VERSION,
            });
        }
        Ok(())
    }

    /// The shared read gates: envelope-vs-body agreement → schema version →
    /// static [`fn@validate`]. Single-sourced so the declaration path cannot drift
    /// into a weaker check than the executable path.
    fn gate(env_id: String, env_schema: i64, def: Self) -> Result<Self, WorkflowPersistError> {
        if env_id != def.id {
            return Err(WorkflowPersistError::EnvelopeMismatch {
                field: "id",
                envelope: env_id,
                definition: def.id,
            });
        }
        if env_schema != def.schema_version {
            return Err(WorkflowPersistError::EnvelopeMismatch {
                field: "schema_version",
                envelope: env_schema.to_string(),
                definition: def.schema_version.to_string(),
            });
        }
        if def.schema_version != DEFINITION_SCHEMA_VERSION {
            return Err(WorkflowPersistError::SchemaVersionMismatch {
                stored: def.schema_version,
                expected: DEFINITION_SCHEMA_VERSION,
            });
        }
        validate(&def).map_err(WorkflowPersistError::Invalid)?;
        Ok(def)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::def::Inputs;
    use serde_json::json;

    /// AC: a definition persists to and loads from a REAL in-memory
    /// `settings.db` unchanged (no mocks — real SQLite via hylla-settings).
    #[tokio::test]
    async fn persist_then_load_roundtrip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let def = WorkflowDefinition {
            id: "wf1".into(),
            name: "Round".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "enrichment".into(),
                    prompt: PromptKey::new("g", "enrichment", "summarize"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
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

    /// One valid single-agent def at the current schema version.
    fn valid_def(id: &str) -> WorkflowDefinition {
        WorkflowDefinition {
            id: id.into(),
            name: "n".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "enrichment".into(),
                    prompt: PromptKey::new("g", "enrichment", "summarize"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
                }],
                edges: vec![],
            },
        }
    }

    /// A structurally-parseable but validate-FAILING def (two nodes share id
    /// `a` → [`ValidationCode::DuplicateId`]).
    fn dup_id_def(id: &str) -> WorkflowDefinition {
        let mut def = valid_def(id);
        def.graph.nodes.push(Node::Agent {
            id: "a".into(),
            agent_type: "enrichment".into(),
            prompt: PromptKey::new("g", "enrichment", "summarize"),
            inputs: Inputs::new(),
            gate: None,
            for_each: None,
        });
        def
    }

    /// AC1: persist of a def with duplicate node ids → `Invalid` carrying
    /// `DuplicateId`, and NOTHING is written (workflow_get = Ok(None)).
    #[tokio::test]
    async fn persist_duplicate_ids_rejected_no_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = dup_id_def("wf-dup").persist(&db).await.unwrap_err();
        let WorkflowPersistError::Invalid(errs) = err else {
            panic!("expected Invalid, got {err:?}");
        };
        assert!(
            errs.iter().any(|e| e.code == ValidationCode::DuplicateId),
            "must carry DuplicateId: {errs:?}"
        );
        assert!(
            db.workflow_get("wf-dup").await.expect("get").is_none(),
            "no row on reject"
        );
    }

    /// AC2: persist of an otherwise-valid def stamped `schema_version = 1` →
    /// `SchemaVersionMismatch{stored:1,expected:2}`, no row.
    #[tokio::test]
    async fn persist_stale_schema_version_rejected_no_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut def = valid_def("wf-old");
        def.schema_version = 1;
        let err = def.persist(&db).await.unwrap_err();
        assert!(
            matches!(
                err,
                WorkflowPersistError::SchemaVersionMismatch {
                    stored: 1,
                    expected
                } if expected == DEFINITION_SCHEMA_VERSION
            ),
            "expected SchemaVersionMismatch, got {err:?}"
        );
        assert!(db.workflow_get("wf-old").await.expect("get").is_none());
    }

    /// AC3: load of a raw-upserted junk envelope (`{"junk":1}`) → `Json`, never
    /// `Ok` — deserialize is the first gate.
    #[tokio::test]
    async fn load_unparseable_envelope_is_json_err() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.workflow_upsert(
            "wf-junk",
            "n",
            DEFINITION_SCHEMA_VERSION,
            &json!({ "junk": 1 }),
        )
        .await
        .expect("raw upsert");
        let err = WorkflowDefinition::load(&db, "wf-junk").await.unwrap_err();
        assert!(matches!(err, WorkflowPersistError::Json(_)), "got {err:?}");
    }

    /// AC4: load of a raw-upserted parseable-but-invalid def → `Invalid`
    /// (envelope agrees; validation is the deepest gate).
    #[tokio::test]
    async fn load_parseable_but_invalid_def_is_invalid() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let def = dup_id_def("wf-bad");
        let value = serde_json::to_value(&def).expect("to_value");
        db.workflow_upsert("wf-bad", "n", DEFINITION_SCHEMA_VERSION, &value)
            .await
            .expect("raw upsert");
        let err = WorkflowDefinition::load(&db, "wf-bad").await.unwrap_err();
        let WorkflowPersistError::Invalid(errs) = err else {
            panic!("expected Invalid, got {err:?}");
        };
        assert!(errs.iter().any(|e| e.code == ValidationCode::DuplicateId));
    }

    /// AC5: envelope `schema_version` ≠ body `schema_version` → `EnvelopeMismatch`
    /// on the `schema_version` field.
    #[tokio::test]
    async fn load_envelope_schema_mismatch() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let value = serde_json::to_value(valid_def("wf-sm")).expect("to_value");
        // Envelope column disagrees with the body (which stamps v2).
        db.workflow_upsert("wf-sm", "n", 1, &value)
            .await
            .expect("raw upsert");
        let err = WorkflowDefinition::load(&db, "wf-sm").await.unwrap_err();
        let WorkflowPersistError::EnvelopeMismatch {
            field,
            envelope,
            definition,
        } = err
        else {
            panic!("expected EnvelopeMismatch, got {err:?}");
        };
        assert_eq!(field, "schema_version");
        assert_eq!(envelope, "1", "envelope column value carried verbatim");
        assert_eq!(
            definition,
            DEFINITION_SCHEMA_VERSION.to_string(),
            "body value carried verbatim"
        );
    }

    /// AC6: envelope `id` ≠ body `id` → `EnvelopeMismatch` on the `id` field.
    #[tokio::test]
    async fn load_envelope_id_mismatch() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // Body id = "real"; stored under a different envelope key.
        let value = serde_json::to_value(valid_def("real")).expect("to_value");
        db.workflow_upsert("other", "n", DEFINITION_SCHEMA_VERSION, &value)
            .await
            .expect("raw upsert");
        let err = WorkflowDefinition::load(&db, "other").await.unwrap_err();
        let WorkflowPersistError::EnvelopeMismatch {
            field,
            envelope,
            definition,
        } = err
        else {
            panic!("expected EnvelopeMismatch, got {err:?}");
        };
        assert_eq!(field, "id");
        assert_eq!(envelope, "other", "envelope key carried verbatim");
        assert_eq!(definition, "real", "body id carried verbatim");
    }

    /// AC7 (MAJOR): a stored def whose envelope AND body are CONSISTENTLY at the
    /// old `schema_version = 1` clears the envelope-mismatch gate and hits the
    /// dedicated schema gate (lib.rs:194) — pre-MVP no-migration ruling W1b-1.
    /// Distinct from AC5 (which is caught earlier by the envelope disagreement).
    #[tokio::test]
    async fn load_consistent_stale_schema_version_is_mismatch() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut def = valid_def("wf-v1");
        def.schema_version = 1; // body stamped v1
        let value = serde_json::to_value(&def).expect("to_value");
        // Envelope column ALSO v1 → env_schema == def.schema_version, gate passes.
        db.workflow_upsert("wf-v1", "n", 1, &value)
            .await
            .expect("raw upsert");
        let err = WorkflowDefinition::load(&db, "wf-v1").await.unwrap_err();
        assert!(
            matches!(
                err,
                WorkflowPersistError::SchemaVersionMismatch {
                    stored: 1,
                    expected
                } if expected == DEFINITION_SCHEMA_VERSION
            ),
            "expected SchemaVersionMismatch{{stored:1,expected:2}}, got {err:?}"
        );
    }

    /// A definition stored at the previous format — agent steps carrying no
    /// `prompt` key — is refused on BOTH read paths by the version gate, naming
    /// the stored version, the supported one, and what re-declaring it takes. A
    /// deserialize error about a missing field would be loud but would not tell
    /// the operator the row is a version behind or how to bring it forward.
    #[tokio::test]
    async fn a_stored_previous_version_definition_is_refused_naming_the_version_and_the_migration()
    {
        const PREVIOUS: i64 = DEFINITION_SCHEMA_VERSION - 1;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let body = json!({
            "id": "wf-prev",
            "name": "n",
            "schema_version": PREVIOUS,
            "graph": {
                "nodes": [{"kind": "agent", "id": "a", "agent_type": "enrichment", "inputs": {}}],
                "edges": []
            }
        });
        db.workflow_upsert("wf-prev", "n", PREVIOUS, &body)
            .await
            .expect("raw upsert of a previous-format row");
        let lib = CompositeLibrary::shipped().expect("shipped composites");

        for err in [
            WorkflowDefinition::load(&db, "wf-prev").await.unwrap_err(),
            WorkflowDefinition::load_declared(&db, "wf-prev", &lib)
                .await
                .unwrap_err(),
        ] {
            assert!(
                matches!(
                    err,
                    WorkflowPersistError::SchemaVersionMismatch { stored, expected }
                        if stored == PREVIOUS && expected == DEFINITION_SCHEMA_VERSION
                ),
                "expected SchemaVersionMismatch, got {err:?}"
            );
            let message = err.to_string();
            for named in [
                PREVIOUS.to_string(),
                DEFINITION_SCHEMA_VERSION.to_string(),
                "prompt".to_owned(),
                "group".to_owned(),
                "node_type".to_owned(),
                "action".to_owned(),
            ] {
                assert!(message.contains(&named), "{named:?} missing: {message}");
            }
        }
    }

    /// A stored current-version row holding a kind this build does not know is
    /// refused LOUDLY on both read paths, naming the unknown tag: never a skipped
    /// step, never a step read as another kind. The version gate passes it (the row
    /// is at the current version), so the decode refusal is what the reader sees.
    #[tokio::test]
    async fn a_stored_row_with_an_unknown_kind_is_refused_naming_it() {
        const LATER: &str = "agent_of_some_later_kind";
        let db = SettingsDb::open_in_memory().await.expect("open");
        let body = json!({
            "id": "wf-later",
            "name": "n",
            "schema_version": DEFINITION_SCHEMA_VERSION,
            "graph": {
                "nodes": [
                    {"kind": "agent", "id": "a", "agent_type": "enrichment",
                     "prompt": {"group": "g", "node_type": "enrichment", "action": "act"}},
                    {"kind": LATER, "id": "b", "agent_type": "builder"}
                ],
                "edges": []
            }
        });
        db.workflow_upsert("wf-later", "n", DEFINITION_SCHEMA_VERSION, &body)
            .await
            .expect("raw upsert of a row a later build wrote");

        let plain = WorkflowDefinition::load(&db, "wf-later").await.unwrap_err();
        let WorkflowPersistError::Json(source) = &plain else {
            panic!("expected a decode refusal, got {plain:?}");
        };
        assert!(
            source
                .to_string()
                .contains(&format!("unknown variant `{LATER}`")),
            "{source}"
        );

        let stored = WorkflowDefinition::load_stored(&db, "wf-later")
            .await
            .unwrap_err();
        let WorkflowPersistError::CorruptDefinition { id, path, source } = &stored else {
            panic!("expected a decode refusal naming the row, got {stored:?}");
        };
        assert_eq!(id, "wf-later");
        assert_eq!(path, "/graph/nodes/1/kind");
        assert!(
            source
                .to_string()
                .contains(&format!("unknown variant `{LATER}`")),
            "{source}"
        );
    }

    /// AC8 (MINOR): a VALID def seeded under id X survives later REJECTED persists
    /// (invalid + stale-version) under the SAME id — nothing partially overwrites
    /// it, so the original round-trips byte-identical (the two write gates fire
    /// BEFORE any `workflow_upsert`).
    #[tokio::test]
    async fn rejected_persist_leaves_prior_row_intact() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let original = valid_def("wf-keep");
        original.persist(&db).await.expect("seed persist");

        // Attempt 1: invalid (duplicate ids) under the same id.
        let inv = dup_id_def("wf-keep");
        assert!(matches!(
            inv.persist(&db).await.unwrap_err(),
            WorkflowPersistError::Invalid(_)
        ));

        // Attempt 2: stale schema_version under the same id.
        let mut stale = valid_def("wf-keep");
        stale.schema_version = 1;
        assert!(matches!(
            stale.persist(&db).await.unwrap_err(),
            WorkflowPersistError::SchemaVersionMismatch { .. }
        ));

        // Original still loads, byte-identical (content hash + full equality).
        let loaded = WorkflowDefinition::load(&db, "wf-keep")
            .await
            .expect("load")
            .expect("present");
        assert_eq!(loaded, original);
        assert_eq!(loaded.content_hash(), original.content_hash());
    }
}
