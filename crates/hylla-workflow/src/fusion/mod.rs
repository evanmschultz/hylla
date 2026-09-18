//! W7 fusion — turn N panel answers into ONE grounded aggregate.
//!
//! TWO user-selectable paths (HYLLA.md §1 "fusion = both paths"):
//! - [`naive::fuse_naive`] (DEFAULT): panel fan-out → a temp-0 judge emits the
//!   FIVE-FIELD structured [`JudgeVerdict`] {consensus, contradictions,
//!   partial_coverage, unique_insights, blind_spots} BEFORE composing
//!   (PLATFORM_VISION §G), one retry-on-invalid, evidence truncation LOGGED
//!   (SPEC §1.1.22 NO SILENT CAP).
//! - [`bage::fuse_bage`] (EG2, gated OFF): decompose→align by
//!   identity-triple/region-anchor→prefilter+pairwise→recompose→gap re-query.
//!   COMPILED but `FusionConfig::bage_unit_level=false` by default; enabling it
//!   WITHOUT an [`EvalRecord`] = typed [`FusionError::BageEnabledWithoutEval`]
//!   refusal (DEFERRED.md EG2 — promotion needs a blind-eval win first; never a
//!   silent enable).
//!
//! Both paths drive panel/judge agents ONLY through the [`AgentSpawner`] seam
//! (§1.1.30) — fusion never imports an LLM client, so it carries no hylla-llm
//! dep and every spawn rides the isolated-harness authority model. Per-agent
//! contribution % ([`Contribution`], xxHash64 region-anchor provenance) mirrors
//! `hylla_audit::Contribution` shape 1:1 so the harness maps it into the
//! audit.db `contributions` table with NO hylla-workflow→hylla-audit dep (§14.5
//! dep direction: harness writes audit.db).

pub mod bage;
pub mod naive;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::engine::{
    AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, SpawnAuthority,
};
use crate::event::{EventEmitter, EventError, EventName};

pub use bage::{BlindEval, ensure_eval_gate};
pub use naive::{attribute, fuse_naive};

// `fuse_bage` is intentionally NOT re-exported: the EG2 gate must be STRUCTURAL,
// not advisory. `fuse()` is the sole public entry to the bage path, and
// `fuse_bage` itself calls `ensure_eval_gate` before any spawn — keeping it
// crate-private removes the direct-call bypass surface entirely (was: a pub
// `fuse_bage` ran with `bage_unit_level=false` + no eval, gate lived only in the
// dispatcher).
use bage::fuse_bage;

/// Default judge-evidence budget: 256 KiB. Over-budget evidence is truncated
/// with a LOGGED `fusion_degraded` (never a silent cap).
const DEFAULT_EVIDENCE_BYTES: usize = 262_144;

/// One panel member's answer: the agent id + its raw JSON output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelResponse {
    /// Producing agent.
    pub agent_id: String,
    /// The agent's raw output value.
    pub output: Value,
}

/// Per-agent contribution slice. STRUCTURE mirrors `hylla_audit::Contribution`
/// field-for-field so the harness maps it into audit.db (§14.5) with no crate
/// dep — but the `pct` UNIT differs and the harness MUST convert, never insert
/// verbatim: here `pct` = PERCENT (fraction·100, a fusion's slices sum to ≈100
/// per AC3, the human-facing contribution-% the FE renders), whereas
/// `hylla_audit::Contribution.pct` = FRACTION `[0.0,1.0]`. The mapping boundary
/// scales `audit_pct = fusion_pct / 100.0`; a verbatim insert would be a 100×
/// unit error. There is deliberately NO hylla-workflow→hylla-audit dep to lock
/// this in a test, so the unit is spelled out here as the seam contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contribution {
    /// Owning workflow step, or `None`.
    pub step_key: Option<String>,
    /// xxHash64 (16-hex) of the region this slice was measured over.
    pub region_anchor_xxh64: String,
    /// The contributing agent.
    pub agent_id: String,
    /// Contribution PERCENT (fraction·100, slices sum ≈100). Harness scales
    /// `/100.0` into the audit fraction — NOT the same unit as audit's `pct`.
    pub pct: f64,
}

/// Fusion config (settings.db-backed). `bage_unit_level` = the EG2 flag, DEFAULT
/// FALSE (DEFERRED.md EG2). `max_evidence_bytes` bounds judge evidence — over
/// budget = a LOGGED truncation (SPEC §1.1.22), never silent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FusionConfig {
    /// Enable the eval-gated bage unit-level path. Default `false`.
    #[serde(default)]
    pub bage_unit_level: bool,
    /// Judge-evidence byte budget.
    #[serde(default = "default_evidence_bytes")]
    pub max_evidence_bytes: usize,
}

fn default_evidence_bytes() -> usize {
    DEFAULT_EVIDENCE_BYTES
}

impl Default for FusionConfig {
    fn default() -> Self {
        Self {
            bage_unit_level: false,
            max_evidence_bytes: DEFAULT_EVIDENCE_BYTES,
        }
    }
}

/// A recorded EG2 blind-eval outcome. Its PRESENCE is the gate that lets
/// `bage_unit_level=true` run (DES-181: the blind-eval harness EXISTS before
/// (b) defaults); flag-on with `eval=None` = typed refusal. The scoring lives in
/// [`BlindEval`]; the eval CORPUS + acceptance threshold stay deferred (EG2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalRecord {
    /// Whether bage beat naive at precision@budget on this run.
    pub beat_naive: bool,
    /// bage's measured precision@budget.
    pub precision_at_budget: f64,
    /// Unix-ms the eval was recorded.
    pub recorded_at_ms: i64,
}

/// One attributed span of the composed answer (which agent produced this text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// Producing agent.
    pub agent_id: String,
    /// The span text (region anchor = xxh64 of these bytes).
    pub text: String,
}

/// The five-field pre-composition judge verdict (PLATFORM_VISION §G) PLUS the
/// attributed `composition` the judge assembled. ALL SIX fields REQUIRED — a
/// missing field is a schema-invalid judge output (AC1); serde's absent-field
/// error IS the validation. Extra keys are TOLERATED (no `deny_unknown_fields`):
/// a real LLM judge emitting an incidental `reasoning`/`notes` field must not
/// force a retry-then-fail on an otherwise-usable six-field verdict; a MISSING
/// required field still fails loud (each field is non-optional).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JudgeVerdict {
    /// Points every panel member agreed on.
    pub consensus: Vec<String>,
    /// Direct disagreements between members.
    pub contradictions: Vec<String>,
    /// Claims only some members covered.
    pub partial_coverage: Vec<String>,
    /// Insights a single member uniquely raised.
    pub unique_insights: Vec<String>,
    /// Gaps NO member addressed.
    pub blind_spots: Vec<String>,
    /// The attributed composed answer (source of contribution %).
    pub composition: Vec<Segment>,
}

/// A fusion result: the judge verdict (naive only), the composed answer text,
/// per-agent contributions, and whether the run was degraded (evidence
/// truncated / judge retry / bage fallback).
#[derive(Debug, Clone, PartialEq)]
pub struct FusionOutcome {
    /// The five-field verdict — `Some` for naive, `None` for bage (bage has no
    /// pre-composition judge stage).
    pub verdict: Option<JudgeVerdict>,
    /// The composed aggregate answer.
    pub composed: String,
    /// Per-agent contribution %, summing to ≈100.
    pub contributions: Vec<Contribution>,
    /// `true` if the run entered any degraded mode (LOGGED as `fusion_degraded`).
    pub degraded: bool,
}

/// Immutable per-fusion context threaded into agent spawns + events. Carries the
/// PINNED `branch` + `snapshot` (§1.1.30 lagom authority) every spawn inherits.
#[derive(Debug, Clone)]
pub struct FusionCtx {
    /// Owning run id.
    pub run_id: String,
    /// Owning workflow id.
    pub workflow_id: String,
    /// The fusion node's step key (agent sub-steps hang off it as `<key>/<sub>`).
    pub step_key: String,
    /// Pinned branch — lagom policy bound.
    pub branch: String,
    /// Pinned snapshot — lagom policy bound.
    pub snapshot: i64,
    /// Pinned artifact id (G14-D). EXPLICIT + optional (AC2): a fusion panel run
    /// outside a workflow may have none — `spawn_agent` then hands `None` rather
    /// than inventing one. `Some` ⇒ each sub-agent gets the full [`SpawnAuthority`]
    /// (this ctx's `workflow_id` + `artifact_id`); the `workflow_id` field stays
    /// mandatory because events always need it even when no artifact is pinned.
    pub artifact_id: Option<String>,
}

/// Fusion failures — typed, branched never string-matched (HYLLA.md §8).
#[derive(Debug, Error)]
pub enum FusionError {
    /// Judge output failed the six-field schema AFTER one retry (AC1).
    #[error("judge output invalid after retry: {0}")]
    JudgeSchemaInvalid(String),
    /// `bage_unit_level=true` with NO [`EvalRecord`] — refuse to silently enable
    /// an unproven path (AC4; DEFERRED.md EG2 promotion gate).
    #[error("bage unit-level fusion enabled without an EG2 eval record — refusing")]
    BageEnabledWithoutEval,
    /// `bage_unit_level=true` WITH an [`EvalRecord`] that did NOT beat naive
    /// (`beat_naive=false`) — presence of an eval is not enough; EG2 promotion
    /// requires a recorded WIN at precision@budget. A recorded LOSS enabling the
    /// path would be exactly the silent-enable the gate exists to prevent.
    #[error(
        "bage unit-level fusion enabled but its EG2 eval did not beat naive \
         (precision@budget={precision_at_budget}) — refusing"
    )]
    BageEvalDidNotBeatNaive {
        /// The failing eval's recorded bage precision@budget (for the report).
        precision_at_budget: f64,
    },
    /// A panel/judge agent spawn failed.
    #[error("fusion agent spawn failed: {0}")]
    Spawn(#[from] AgentSpawnError),
    /// Emitting a fusion event failed.
    #[error("fusion event emit failed: {0}")]
    Event(#[from] EventError),
    /// A panel/unit output did not match the shape a path requires (fail-loud,
    /// never coerce a malformed answer into an empty aggregate).
    #[error("malformed fusion input at {location}: {detail}")]
    MalformedInput {
        /// Where the shape mismatch was found (agent id / step).
        location: String,
        /// What was wrong.
        detail: String,
    },
    /// A compose/recompose exit produced ZERO total byte mass — a NON-empty
    /// span/unit set whose texts are ALL `""`. Distinct from the empty-set checks
    /// (`composition.is_empty()`/`units.is_empty()`): those catch a MISSING
    /// aggregate, this catches a PRESENT-but-massless one that would still compose
    /// to `""`/`"\n"`, yield 0 contributions ([`attribute`] returns empty on
    /// total==0), and emit `fusion_panel_completed` as a bogus success with a
    /// broken (sum=0, not ≈100) pct set. Rejecting it is the shared
    /// [`guard_nonzero_mass`] at EVERY aggregation exit (naive compose + bage
    /// recompose) — never coerce it into an empty aggregate.
    #[error("fusion produced zero total byte mass at {location} — refusing the empty aggregate")]
    ZeroMass {
        /// Aggregation exit that produced the massless answer (step key).
        location: String,
    },
}

/// Shared ZERO-BYTE-MASS guard for BOTH fusion paths' aggregation exits (naive
/// compose, bage recompose). ONE guard, not per-site: the twin zero-mass bypass
/// (a non-empty span/unit set whose texts sum to 0 bytes) is the exact empty
/// aggregate fusion exists to prevent, so it is rejected UNIFORMLY here. Byte-mass
/// semantics match [`attribute`] (which returns no slices on `total==0`): a
/// massless set would otherwise pass as `Ok` with `contributions=[]` +
/// `degraded=false`. Fail-loud [`FusionError::ZeroMass`], never `Ok`. Whitespace
/// is non-zero mass (len>0) BY DESIGN — the guard is byte-length, not trimmed,
/// consistent with the pct byte-share.
pub(crate) fn guard_nonzero_mass(segments: &[Segment], location: &str) -> Result<(), FusionError> {
    let mass: usize = segments.iter().map(|s| s.text.len()).sum();
    if mass == 0 {
        return Err(FusionError::ZeroMass {
            location: location.to_string(),
        });
    }
    Ok(())
}

impl Contribution {
    /// The audit.db-canonical contribution weight: `pct / 100.0` — the in-fusion
    /// PERCENT (`[0,100]`, slices sum ≈100) rescaled to the FRACTION `[0,1]` that
    /// `hylla_audit::Contribution.pct` requires (AUDrange: audit.db is
    /// `[0,1]`-canonical). THIS is the seam conversion the harness MUST apply at
    /// the audit insert boundary; a verbatim `pct` insert is a 100× unit error
    /// that trips `hylla_audit`'s `PctOutOfRange` on any slice >1%. The in-fusion
    /// `pct` STAYS percent (the FE/golden sum≈100 unit) — only the audit write leg
    /// divides. Deliberately no hylla-workflow→hylla-audit dep, so this converter
    /// is the single EXECUTABLE source of the unit contract (was: doc-only).
    pub fn audit_fraction(&self) -> f64 {
        self.pct / 100.0
    }
}

/// Fuse `panel` responses into ONE grounded aggregate. Dispatches on
/// `cfg.bage_unit_level`: default = [`naive::fuse_naive`]; `true` = the bage path
/// but ONLY with an `eval` record present (else [`FusionError::BageEnabledWithoutEval`],
/// fail-loud). `cancel` is honored by every spawn.
///
/// # Errors
/// Any [`FusionError`] variant — the eval-gate refusal, a schema-invalid judge,
/// a spawn/event failure, or a malformed panel input.
pub async fn fuse<S: AgentSpawner>(
    spawner: &S,
    emitter: &EventEmitter,
    cfg: &FusionConfig,
    eval: Option<&EvalRecord>,
    ctx: &FusionCtx,
    panel: &[PanelResponse],
    cancel: &CancelToken,
) -> Result<FusionOutcome, FusionError> {
    if cfg.bage_unit_level {
        // `fuse_bage` OWNS `ensure_eval_gate` (before any spawn) — the gate is
        // structural (lives WITH the path), never an advisory dispatcher check a
        // direct caller could skip.
        return fuse_bage(spawner, emitter, cfg, eval, ctx, panel, cancel).await;
    }
    fuse_naive(spawner, emitter, cfg, ctx, panel, cancel).await
}

/// Emit one fusion event with the ctx's run/workflow/step ids auto-filled.
pub(crate) async fn emit(
    emitter: &EventEmitter,
    name: EventName,
    ctx: &FusionCtx,
    payload: Value,
) -> Result<(), FusionError> {
    emitter
        .emit(
            name,
            Some(ctx.run_id.clone()),
            Some(ctx.workflow_id.clone()),
            Some(ctx.step_key.clone()),
            payload,
        )
        .await?;
    Ok(())
}

/// Drive ONE fusion sub-agent (judge/pairwise/gap) through the [`AgentSpawner`]
/// seam, inheriting the ctx's pinned branch+snapshot AND its workflow+artifact
/// [`SpawnAuthority`] (G14-D). `sub` becomes the spawn's `<step_key>/<sub>`
/// instance path. Returns the agent's raw output value.
pub(crate) async fn spawn_agent<S: AgentSpawner>(
    spawner: &S,
    ctx: &FusionCtx,
    agent_type: &str,
    sub: &str,
    inputs: Value,
    cancel: &CancelToken,
) -> Result<Value, FusionError> {
    // Authority is present ONLY when the ctx pins an artifact — never invented
    // (AC2): no artifact ⇒ `None`, and workflow_id alone is not an authority.
    let authority = ctx.artifact_id.clone().map(|artifact_id| SpawnAuthority {
        workflow_id: ctx.workflow_id.clone(),
        artifact_id,
    });
    let req = AgentSpawnRequest {
        run_id: ctx.run_id.clone(),
        step_key: format!("{}/{}", ctx.step_key, sub),
        agent_type: agent_type.to_string(),
        branch: ctx.branch.clone(),
        snapshot: ctx.snapshot,
        authority,
        prompt: None,
        inputs,
    };
    let out = spawner.spawn(req, cancel.clone()).await?;
    Ok(out.output)
}

#[cfg(test)]
pub(crate) mod testutil {
    //! Shared fusion test scaffolding: a scripted [`AgentSpawner`] (the standard
    //! harness-seam double this crate already uses in engine tests — a real-data
    //! provider of scripted agent outputs, NOT a behavioral LLM mock) + real
    //! in-memory [`EventEmitter`] helpers.
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::{FusionCtx, JudgeVerdict, Segment};
    use crate::engine::{
        AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken,
    };
    use crate::event::EventEmitter;
    use hylla_settings::SettingsDb;

    /// The scripted-spawner decision fn: `(request, call_index) -> raw output`.
    type Decide =
        Box<dyn Fn(&AgentSpawnRequest, usize) -> Result<Value, AgentSpawnError> + Send + Sync>;

    /// Scripted harness seam: `decide(req, call_index)` returns the agent's raw
    /// output value (or a typed spawn error). Records every request + a call
    /// count so tests assert spawn counts (e.g. zero-spawn on the eval gate).
    pub(crate) struct ScriptedSpawner {
        decide: Decide,
        calls: Arc<AtomicUsize>,
        seen: Arc<Mutex<Vec<AgentSpawnRequest>>>,
    }

    impl ScriptedSpawner {
        pub(crate) fn new(
            decide: impl Fn(&AgentSpawnRequest, usize) -> Result<Value, AgentSpawnError>
            + Send
            + Sync
            + 'static,
        ) -> Self {
            Self {
                decide: Box::new(decide),
                calls: Arc::new(AtomicUsize::new(0)),
                seen: Arc::new(Mutex::new(Vec::new())),
            }
        }
        /// Total spawn calls observed.
        pub(crate) fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
        /// Every spawn request seen, in call order (for input/step_key asserts).
        pub(crate) fn requests(&self) -> Vec<AgentSpawnRequest> {
            self.seen.lock().expect("seen").clone()
        }
    }

    impl AgentSpawner for ScriptedSpawner {
        fn spawn(
            &self,
            req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen.lock().expect("seen").push(req.clone());
            let res = (self.decide)(&req, n).map(|output| AgentOutcome {
                output,
                audit_run_id: None,
            });
            async move { res }
        }
    }

    /// A real in-memory [`EventEmitter`] (no mocks — real settings.db).
    pub(crate) async fn emitter() -> Arc<EventEmitter> {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        Arc::new(EventEmitter::new(db, 4096))
    }

    /// A stock fusion ctx (branch/snapshot pinned).
    pub(crate) fn ctx() -> FusionCtx {
        FusionCtx {
            run_id: "run-fuse".into(),
            workflow_id: "wf-fuse".into(),
            step_key: "fuse".into(),
            branch: "main".into(),
            snapshot: 7,
            artifact_id: Some("github.com/acme/fused".into()),
        }
    }

    /// A schema-valid judge verdict JSON with the given attributed spans.
    pub(crate) fn valid_verdict(spans: &[(&str, &str)]) -> Value {
        let composition: Vec<Value> = spans
            .iter()
            .map(|(a, t)| json!({ "agent_id": a, "text": t }))
            .collect();
        json!({
            "consensus": ["c"],
            "contradictions": [],
            "partial_coverage": ["p"],
            "unique_insights": ["u"],
            "blind_spots": [],
            "composition": composition,
        })
    }

    /// Assert a verdict Value deserializes (schema guard sanity).
    pub(crate) fn assert_verdict_parses(v: &Value) {
        serde_json::from_value::<JudgeVerdict>(v.clone()).expect("verdict parses");
    }

    /// Build attributed segments for the AC3 golden.
    pub(crate) fn segs(spans: &[(&str, &str)]) -> Vec<Segment> {
        spans
            .iter()
            .map(|(a, t)| Segment {
                agent_id: (*a).into(),
                text: (*t).into(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use serde_json::json;

    /// AC4: the EG2 flag is OFF by default — bage never runs unless explicitly
    /// enabled AND eval-proven.
    #[test]
    fn fusion_config_default_bage_off() {
        assert!(!FusionConfig::default().bage_unit_level);
    }

    /// The shared zero-mass guard (pure): a non-empty span set with ALL empty text
    /// = ZeroMass; any non-empty byte (incl a single space) passes; the empty set
    /// is also ZeroMass. ONE guard both paths call — locked here directly.
    #[test]
    fn guard_nonzero_mass_rejects_massless_only() {
        assert!(matches!(
            guard_nonzero_mass(&segs(&[("a0", ""), ("a0", "")]), "k"),
            Err(FusionError::ZeroMass { .. })
        ));
        assert!(matches!(
            guard_nonzero_mass(&[], "k"),
            Err(FusionError::ZeroMass { .. })
        ));
        assert!(guard_nonzero_mass(&segs(&[("a0", " ")]), "k").is_ok());
        assert!(guard_nonzero_mass(&segs(&[("a0", "x")]), "k").is_ok());
    }

    /// AC1/AC2: `spawn_agent` folds the ctx's workflow+artifact into each
    /// sub-agent's [`SpawnAuthority`] when the ctx pins an artifact, and hands
    /// `None` (never invented) when it does not.
    #[tokio::test]
    async fn spawn_agent_carries_ctx_authority() {
        // Artifact pinned ⇒ full authority.
        let spawner = ScriptedSpawner::new(|_, _| Ok(json!({ "ok": true })));
        spawn_agent(
            &spawner,
            &ctx(),
            "judge",
            "j",
            json!({}),
            &CancelToken::new(),
        )
        .await
        .expect("spawn");
        let req = spawner.requests().pop().expect("one request");
        assert_eq!(
            req.authority,
            Some(SpawnAuthority {
                workflow_id: "wf-fuse".into(),
                artifact_id: "github.com/acme/fused".into(),
            })
        );

        // No artifact ⇒ None (workflow_id alone is not an authority).
        let spawner = ScriptedSpawner::new(|_, _| Ok(json!({ "ok": true })));
        let mut c = ctx();
        c.artifact_id = None;
        spawn_agent(&spawner, &c, "judge", "j", json!({}), &CancelToken::new())
            .await
            .expect("spawn");
        assert_eq!(spawner.requests().pop().expect("one").authority, None);
    }

    /// AUDrange converter golden (pure): `audit_fraction` = `pct/100.0`; a percent
    /// slice set summing ≈100 maps to fractions summing ≈1.0, each ∈ `[0,1]`.
    #[test]
    fn audit_fraction_is_pct_over_100() {
        let c = |pct: f64| Contribution {
            step_key: None,
            region_anchor_xxh64: "0".into(),
            agent_id: "a".into(),
            pct,
        };
        assert!((c(42.0).audit_fraction() - 0.42).abs() < 1e-12);
        assert_eq!(c(100.0).audit_fraction(), 1.0);
        assert_eq!(c(0.0).audit_fraction(), 0.0);
    }

    /// AC4: the EG2 gate is WIN-gated, not presence-only. Flag on + NO record =
    /// [`FusionError::BageEnabledWithoutEval`]; flag on + a recorded LOSS
    /// (`beat_naive=false`) = [`FusionError::BageEvalDidNotBeatNaive`] (PROBE1 — a
    /// recorded loss must NOT silently enable the path); flag on + a recorded WIN
    /// = Ok; flag off = always Ok. The gate is loud in every branch.
    #[test]
    fn eval_gate_is_win_gated() {
        let cfg = FusionConfig {
            bage_unit_level: true,
            ..Default::default()
        };
        assert!(matches!(
            ensure_eval_gate(&cfg, None),
            Err(FusionError::BageEnabledWithoutEval)
        ));
        // PROBE1: a recorded LOSS refuses — presence alone is not the gate.
        let loss = EvalRecord {
            beat_naive: false,
            precision_at_budget: 0.0,
            recorded_at_ms: 1,
        };
        assert!(matches!(
            ensure_eval_gate(&cfg, Some(&loss)),
            Err(FusionError::BageEvalDidNotBeatNaive { .. })
        ));
        let win = EvalRecord {
            beat_naive: true,
            precision_at_budget: 0.9,
            recorded_at_ms: 1,
        };
        assert!(ensure_eval_gate(&cfg, Some(&win)).is_ok());
        // Default (flag off) never refuses, eval present or not.
        assert!(ensure_eval_gate(&FusionConfig::default(), None).is_ok());
        assert!(ensure_eval_gate(&FusionConfig::default(), Some(&loss)).is_ok());
    }

    /// AC4: the dispatcher refuses the bage path BEFORE any spawn when the flag
    /// is on without an eval record (fail-loud + zero token spend).
    #[tokio::test]
    async fn fuse_dispatch_bage_without_eval_refuses_pre_spawn() {
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(valid_verdict(&[("a", "x")])));
        let emitter = emitter().await;
        let cfg = FusionConfig {
            bage_unit_level: true,
            ..Default::default()
        };
        let panel = [PanelResponse {
            agent_id: "a".into(),
            output: serde_json::json!({"units": []}),
        }];
        let err = fuse(
            &spawner,
            &emitter,
            &cfg,
            None,
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("must refuse");
        assert!(matches!(err, FusionError::BageEnabledWithoutEval));
        assert_eq!(spawner.calls(), 0, "no spawn before the gate");
    }
}
