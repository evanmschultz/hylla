//! Naive judge-compose fusion (DEFAULT path; PLATFORM_VISION §G / MoA backbone).
//!
//! Panel evidence → temp-0 judge emits the five-field [`JudgeVerdict`] +
//! attributed `composition` BEFORE composing → contributions attributed by
//! xxHash64 region anchor. One retry on a schema-invalid judge output, then a
//! typed [`FusionError::JudgeSchemaInvalid`]. Evidence over
//! `cfg.max_evidence_bytes` is truncated with a LOGGED `fusion_degraded` — never
//! a silent cap (SPEC §1.1.22).

use serde_json::{Value, json};
use xxhash_rust::xxh64::xxh64;

use super::{
    Contribution, FusionConfig, FusionCtx, FusionError, FusionOutcome, JudgeVerdict, PanelResponse,
    Segment, emit, spawn_agent,
};
use crate::engine::{AgentSpawner, CancelToken};
use crate::event::EventName;

/// Max judge attempts: the initial call + ONE retry (AC1).
const JUDGE_ATTEMPTS: u32 = 2;

/// Naive fusion. See the module docs; emits `fusion_panel_completed` on success
/// and `fusion_degraded` on evidence-truncation / judge-retry.
///
/// # Errors
/// [`FusionError::JudgeSchemaInvalid`] (schema invalid after retry),
/// [`FusionError::Spawn`]/[`FusionError::Event`] on infra failure.
pub async fn fuse_naive<S: AgentSpawner>(
    spawner: &S,
    emitter: &crate::event::EventEmitter,
    cfg: &FusionConfig,
    ctx: &FusionCtx,
    panel: &[PanelResponse],
    cancel: &CancelToken,
) -> Result<FusionOutcome, FusionError> {
    // EMPTY PANEL = structurally unfusable: an empty `panel_ids` makes a valid
    // verdict impossible (every span is phantom provenance), so the two judge
    // spawns are guaranteed-dead token spend and the failure would misclassify as
    // `JudgeSchemaInvalid` (blaming the judge for the caller's unfusable input).
    // Reject PRE-SPAWN as `MalformedInput`, mirroring the bage path's empty-unit
    // reject (bage.rs) — same class, same fail-loud verdict, no wasted spend.
    if panel.is_empty() {
        return Err(FusionError::MalformedInput {
            location: ctx.step_key.clone(),
            detail: "empty panel — nothing to fuse (no agents to compose)".to_string(),
        });
    }
    let (evidence, mut degraded) = build_evidence(emitter, cfg, ctx, panel).await?;
    // Panel agent ids the judge is ALLOWED to attribute to (§14.5 honesty ledger:
    // a fabricated agent_id in the composition = fabricated audit.db attribution).
    let panel_ids: std::collections::BTreeSet<&str> =
        panel.iter().map(|p| p.agent_id.as_str()).collect();
    let (verdict, judge_degraded) =
        judge_with_retry(spawner, emitter, ctx, &evidence, &panel_ids, cancel).await?;
    degraded |= judge_degraded;

    // ZERO-MASS GUARD (aggregation exit): a schema-valid, provenance-clean verdict
    // whose spans are ALL empty text (e.g. `[{a0,""},{a0,""}]`) passes the
    // `is_empty()`/phantom gates yet composes to `"\n"` with 0 contributions — the
    // shared guard rejects it fail-loud BEFORE composing/emitting success.
    super::guard_nonzero_mass(&verdict.composition, &ctx.step_key)?;

    // Compose = concatenate the judge's attributed spans in order; contributions
    // = each span's byte share (region anchor = xxh64 of the span).
    let composed = verdict
        .composition
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let contributions = attribute(Some(ctx.step_key.clone()), &verdict.composition);

    emit(
        emitter,
        EventName::FusionPanelCompleted,
        ctx,
        json!({
            "panel": panel.len(),
            "segments": verdict.composition.len(),
            "degraded": degraded,
        }),
    )
    .await?;

    Ok(FusionOutcome {
        verdict: Some(verdict),
        composed,
        contributions,
        degraded,
    })
}

/// Attribute contribution % across composed spans: per span, region anchor =
/// xxHash64 of the span bytes, `pct` = span_bytes / total_bytes · 100. The
/// per-span slices sum to ≈100 (AC3). An all-empty composition yields no slices
/// (never a 0/0 NaN). Pure + LLM-free — the AC3 golden runs this directly on a
/// hand-spliced fixture.
pub fn attribute(step_key: Option<String>, segments: &[Segment]) -> Vec<Contribution> {
    let total: usize = segments.iter().map(|s| s.text.len()).sum();
    if total == 0 {
        return Vec::new();
    }
    segments
        .iter()
        .map(|s| Contribution {
            step_key: step_key.clone(),
            region_anchor_xxh64: format!("{:016x}", xxh64(s.text.as_bytes(), 0)),
            agent_id: s.agent_id.clone(),
            pct: s.text.len() as f64 / total as f64 * 100.0,
        })
        .collect()
}

/// Build the judge's evidence value from the panel, truncating to
/// `cfg.max_evidence_bytes` by DROPPING trailing responses (keeping ≥1) when the
/// serialized panel exceeds budget. A truncation emits `fusion_degraded` naming
/// the cap, the PRE-truncation `observed_bytes` (the size that BREACHED the cap),
/// the post-truncation `kept_bytes`, and kept/dropped counts — NO SILENT CAP
/// (§1.1.22). `observed_bytes` is the full untrimmed size on purpose: a post-drop
/// re-measure (which can read UNDER the cap) would misstate what was truncated.
async fn build_evidence(
    emitter: &crate::event::EventEmitter,
    cfg: &FusionConfig,
    ctx: &FusionCtx,
    panel: &[PanelResponse],
) -> Result<(Value, bool), FusionError> {
    let mut kept: Vec<&PanelResponse> = panel.iter().collect();
    // Full pre-truncation size = the "observed" the NO-SILENT-CAP event reports
    // (the size that breached the cap), captured BEFORE any drop.
    let observed = serialized_len(&kept, ctx)?;
    let mut kept_bytes = observed;
    let mut degraded = false;
    while kept_bytes > cfg.max_evidence_bytes && kept.len() > 1 {
        kept.pop();
        degraded = true;
        kept_bytes = serialized_len(&kept, ctx)?;
    }
    if degraded || kept_bytes > cfg.max_evidence_bytes {
        // `kept_bytes > cap` with a single kept response is still over budget: a
        // genuine degraded state, LOGGED (never silently accepted).
        degraded = true;
        emit(
            emitter,
            EventName::FusionDegraded,
            ctx,
            json!({
                "reason": "evidence_truncated",
                "cap_bytes": cfg.max_evidence_bytes,
                "observed_bytes": observed,
                "kept_bytes": kept_bytes,
                "kept": kept.len(),
                "dropped": panel.len() - kept.len(),
            }),
        )
        .await?;
    }
    Ok((json!({ "panel": kept }), degraded))
}

/// Serialized byte length of the kept panel slice. Fail-loud on a serialize
/// failure rather than swallow it as `0` bytes (which would read as "under
/// budget" and pass oversized evidence untruncated + unlogged). `PanelResponse`
/// is all `String`/`Value`, so failure is unreachable in practice — but it
/// errors, never coerces.
fn serialized_len(kept: &[&PanelResponse], ctx: &FusionCtx) -> Result<usize, FusionError> {
    serde_json::to_vec(kept)
        .map(|v| v.len())
        .map_err(|e| FusionError::MalformedInput {
            location: ctx.step_key.clone(),
            detail: format!("panel evidence not serializable: {e}"),
        })
}

/// Spawn the judge, parse its output into a [`JudgeVerdict`], retrying ONCE on a
/// schema-invalid OR phantom-provenance output. Two validation gates: (1) serde
/// schema (six required fields); (2) every `composition` span's `agent_id` ∈
/// `panel_ids` — a judge attributing text to an agent NOT on the panel would
/// forge audit.db provenance (§14.5), so it is rejected exactly like a schema
/// error. The first failure emits `fusion_degraded` AND feeds `last_err` back
/// into the retry inputs (a deterministic temp-0 judge resent byte-identical
/// inputs would fail identically — the error is the only new signal that can
/// change the second attempt); a second failure =
/// [`FusionError::JudgeSchemaInvalid`]. Returns the verdict + whether a retry
/// happened (degraded signal).
async fn judge_with_retry<S: AgentSpawner>(
    spawner: &S,
    emitter: &crate::event::EventEmitter,
    ctx: &FusionCtx,
    evidence: &Value,
    panel_ids: &std::collections::BTreeSet<&str>,
    cancel: &CancelToken,
) -> Result<(JudgeVerdict, bool), FusionError> {
    let mut last_err = String::new();
    for attempt in 0..JUDGE_ATTEMPTS {
        // On retry, hand the judge its prior error so a temp-0 resend is not
        // guaranteed-dead token spend (recovery intent, not just AC1's letter).
        let mut inputs = json!({ "evidence": evidence, "temperature": 0 });
        if attempt > 0 {
            inputs["last_error"] = json!(last_err);
        }
        let raw = spawn_agent(
            spawner,
            ctx,
            "judge",
            &format!("judge#{attempt}"),
            inputs,
            cancel,
        )
        .await?;
        let parsed = serde_json::from_value::<JudgeVerdict>(raw)
            .map_err(|e| e.to_string())
            .and_then(|v| validate_provenance(&v, panel_ids).map(|()| v));
        match parsed {
            Ok(v) => return Ok((v, attempt > 0)),
            Err(e) => {
                last_err = e;
                if attempt + 1 < JUDGE_ATTEMPTS {
                    emit(
                        emitter,
                        EventName::FusionDegraded,
                        ctx,
                        json!({ "reason": "judge_retry", "detail": last_err }),
                    )
                    .await?;
                }
            }
        }
    }
    Err(FusionError::JudgeSchemaInvalid(last_err))
}

/// Validate a schema-parsed verdict before it composes. TWO fail-loud gates,
/// both routed through the retry loop then [`FusionError::JudgeSchemaInvalid`]:
/// (1) EMPTY composition — a schema-VALID verdict with `composition:[]` would
/// compose to `""` with a 0-mass contribution set, silently breaking AC3
/// (sum≈100 → sum=0); it is a degenerate judge answer, NOT a valid empty
/// aggregate (mod.rs contract: never coerce a malformed answer into an empty
/// aggregate). (2) PHANTOM provenance — any span crediting an agent NOT on the
/// panel forges audit.db attribution (§14.5 honesty ledger). Returns an error
/// string (fed into the retry loop as `last_err`), never a coerced pass.
fn validate_provenance(
    verdict: &JudgeVerdict,
    panel_ids: &std::collections::BTreeSet<&str>,
) -> Result<(), String> {
    if verdict.composition.is_empty() {
        return Err(
            "judge composition is empty — nothing to fuse (would yield a 0-mass aggregate)"
                .to_string(),
        );
    }
    for seg in &verdict.composition {
        if !panel_ids.contains(seg.agent_id.as_str()) {
            return Err(format!(
                "composition credits agent '{}' not on the panel (phantom provenance)",
                seg.agent_id
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;
    use crate::engine::AgentSpawnError;
    use crate::event::EventName;
    use crate::fusion::{FusionConfig, FusionError, PanelResponse};

    fn panel(n: usize, body_bytes: usize) -> Vec<PanelResponse> {
        (0..n)
            .map(|i| PanelResponse {
                agent_id: format!("a{i}"),
                output: json!({ "text": "x".repeat(body_bytes) }),
            })
            .collect()
    }

    async fn names(emitter: &crate::event::EventEmitter) -> Vec<EventName> {
        emitter
            .events_after(None, Some("run-fuse"), None)
            .await
            .expect("events")
            .items
            .into_iter()
            .map(|e| e.name)
            .collect()
    }

    /// AC3: contribution % attributed by region anchor sum to ≈100 over a
    /// hand-spliced fixture, with the exact xxHash64 region anchors + per-span
    /// byte-share pcts. Pure, LLM-free.
    #[test]
    fn attribute_pcts_sum_100_golden() {
        // 10 + 30 + 60 bytes = 100 total → 10% / 30% / 60%.
        let spans = segs(&[
            ("a0", &"x".repeat(10)),
            ("a1", &"y".repeat(30)),
            ("a2", &"z".repeat(60)),
        ]);
        let c = attribute(Some("fuse".into()), &spans);
        assert_eq!(c.len(), 3);
        let sum: f64 = c.iter().map(|x| x.pct).sum();
        assert!((sum - 100.0).abs() < 1e-9, "sum={sum}");
        assert!((c[0].pct - 10.0).abs() < 1e-9);
        assert!((c[1].pct - 30.0).abs() < 1e-9);
        assert!((c[2].pct - 60.0).abs() < 1e-9);
        // Region anchor is the xxh64 of the span bytes (provenance key).
        assert_eq!(
            c[0].region_anchor_xxh64,
            format!("{:016x}", xxh64("x".repeat(10).as_bytes(), 0))
        );
        assert_eq!(c[0].agent_id, "a0");
        // Empty composition → no slices (no 0/0 NaN).
        assert!(attribute(None, &[]).is_empty());
    }

    /// AC1 (valid) + AC2: a schema-valid judge composes; contributions sum ≈100;
    /// `fusion_panel_completed` is emitted; exactly ONE spawn.
    #[tokio::test]
    async fn naive_valid_judge_composes_and_emits() {
        let verdict = valid_verdict(&[("a0", "hello"), ("a1", "world!!")]);
        assert_verdict_parses(&verdict);
        let spawner = ScriptedSpawner::new(move |_r, _n| Ok(verdict.clone()));
        let emitter = emitter().await;
        let out = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(2, 4),
            &CancelToken::new(),
        )
        .await
        .expect("fuse");
        assert!(out.verdict.is_some());
        assert_eq!(out.composed, "hello\nworld!!");
        assert!(!out.degraded);
        let sum: f64 = out.contributions.iter().map(|c| c.pct).sum();
        assert!((sum - 100.0).abs() < 1e-9);
        assert_eq!(spawner.calls(), 1);
        assert!(
            names(&emitter)
                .await
                .contains(&EventName::FusionPanelCompleted)
        );
    }

    /// AC1 (retry): first judge output is schema-invalid, second is valid →
    /// success, `degraded=true`, TWO spawns, a `fusion_degraded` (judge_retry).
    #[tokio::test]
    async fn naive_judge_retry_then_valid() {
        let good = valid_verdict(&[("a0", "ok")]);
        let spawner = ScriptedSpawner::new(move |_r, n| {
            if n == 0 {
                Ok(json!({ "consensus": ["missing other fields"] }))
            } else {
                Ok(good.clone())
            }
        });
        let emitter = emitter().await;
        let out = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect("fuse");
        assert!(out.degraded);
        assert_eq!(spawner.calls(), 2);
        let ns = names(&emitter).await;
        assert!(ns.contains(&EventName::FusionDegraded));
        assert!(ns.contains(&EventName::FusionPanelCompleted));
    }

    /// §14.5 honesty ledger: a schema-VALID verdict crediting an agent NOT on the
    /// panel (phantom provenance) is rejected like a schema error — retried then
    /// typed `JudgeSchemaInvalid`, never a fabricated audit.db attribution.
    #[tokio::test]
    async fn naive_phantom_agent_id_rejected() {
        // Panel is a0/a1; judge credits a fabricated "ghost".
        let bad = valid_verdict(&[("ghost", "forged")]);
        let spawner = ScriptedSpawner::new(move |_r, _n| Ok(bad.clone()));
        let emitter = emitter().await;
        let err = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(2, 4),
            &CancelToken::new(),
        )
        .await
        .expect_err("phantom provenance → error");
        assert!(matches!(err, FusionError::JudgeSchemaInvalid(_)));
        assert_eq!(spawner.calls(), 2, "retry budget spent");
    }

    /// A schema-invalid FIRST attempt feeds `last_error` into the retry inputs
    /// (recovery intent, not just AC1's letter — a temp-0 judge resent
    /// byte-identical inputs would fail identically). The second spawn's inputs
    /// carry the prior error; the first does not.
    #[tokio::test]
    async fn naive_retry_feeds_last_error() {
        let good = valid_verdict(&[("a0", "ok")]);
        let spawner = ScriptedSpawner::new(move |_r, n| {
            if n == 0 {
                Ok(json!({ "consensus": ["only one field"] }))
            } else {
                Ok(good.clone())
            }
        });
        let emitter = emitter().await;
        fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect("fuse");
        let reqs = spawner.requests();
        assert_eq!(reqs.len(), 2);
        assert!(
            reqs[0].inputs.get("last_error").is_none(),
            "first has no error"
        );
        let fed = reqs[1].inputs["last_error"]
            .as_str()
            .expect("retry error fed");
        assert!(!fed.is_empty(), "retry carries the prior schema error");
    }

    /// AC1 (fail): a schema-invalid judge on BOTH attempts = typed
    /// `JudgeSchemaInvalid`; exactly the retry budget (2) was spent.
    #[tokio::test]
    async fn naive_judge_invalid_twice_fails() {
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({ "bogus": true })));
        let emitter = emitter().await;
        let err = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect_err("must fail");
        assert!(matches!(err, FusionError::JudgeSchemaInvalid(_)));
        assert_eq!(spawner.calls(), 2);
    }

    /// AC2 + NO SILENT CAP (§1.1.22): evidence over the byte budget is truncated
    /// with a LOGGED `fusion_degraded` naming cap+observed; outcome degraded.
    #[tokio::test]
    async fn naive_evidence_truncation_logged() {
        let good = valid_verdict(&[("a0", "z")]);
        let spawner = ScriptedSpawner::new(move |_r, _n| Ok(good.clone()));
        let emitter = emitter().await;
        let cfg = FusionConfig {
            bage_unit_level: false,
            max_evidence_bytes: 64, // tiny → 3 big panel answers overflow
        };
        let out = fuse_naive(
            &spawner,
            &emitter,
            &cfg,
            &ctx(),
            &panel(3, 200),
            &CancelToken::new(),
        )
        .await
        .expect("fuse");
        assert!(out.degraded);
        // The degraded event names the cap + observed bytes (no silent cap).
        let ev = emitter
            .events_after(None, Some("run-fuse"), None)
            .await
            .expect("events")
            .items
            .into_iter()
            .find(|e| e.name == EventName::FusionDegraded)
            .expect("fusion_degraded emitted");
        assert_eq!(ev.payload["reason"], "evidence_truncated");
        assert_eq!(ev.payload["cap_bytes"], 64);
        // `observed_bytes` = PRE-truncation full size, MUST breach the cap (the
        // bug this locks: a post-drop re-measure could report UNDER the cap).
        let observed = ev.payload["observed_bytes"].as_u64().unwrap();
        assert!(observed > 64, "observed={observed} must exceed cap=64");
        // `kept_bytes` = post-truncation retained size, ≤ observed.
        let kept_bytes = ev.payload["kept_bytes"].as_u64().unwrap();
        assert!(kept_bytes <= observed);
    }

    /// PROBE P-A (MUST-FIX): a schema-VALID judge with an EMPTY composition is a
    /// degenerate 0-mass answer, NOT a silent empty aggregate — retried then typed
    /// `JudgeSchemaInvalid`, never `Ok{composed:"",contributions:[]}`.
    #[tokio::test]
    async fn naive_empty_composition_fails_loud() {
        let spawner = ScriptedSpawner::new(|_r, _n| {
            Ok(json!({
                "consensus": [], "contradictions": [], "partial_coverage": [],
                "unique_insights": [], "blind_spots": [], "composition": [],
            }))
        });
        let emitter = emitter().await;
        let err = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect_err("empty composition → error, never empty aggregate");
        assert!(matches!(err, FusionError::JudgeSchemaInvalid(_)));
        assert_eq!(spawner.calls(), 2, "retry budget spent then fail");
    }

    /// PROBE P-ZM (MUST-FIX, fable falsifier): a schema-VALID, provenance-clean
    /// verdict whose composition spans are NON-empty but ALL empty-text
    /// (`[{a0,""},{a0,""}]`) is the twin zero-mass bypass — it passes the
    /// `is_empty()` + phantom gates, would compose to `"\n"` with `contributions=[]`
    /// + `degraded=false` and emit `fusion_panel_completed` as bogus success. The
    /// shared `guard_nonzero_mass` rejects it typed [`FusionError::ZeroMass`] at the
    /// compose exit, never `Ok`. Only ONE spawn (the guard is post-retry).
    #[tokio::test]
    async fn naive_all_empty_text_spans_zero_mass_fails_loud() {
        // a0 is on panel(1,4) → provenance-clean; two empty-text spans → 0 mass.
        let verdict = valid_verdict(&[("a0", ""), ("a0", "")]);
        assert_verdict_parses(&verdict);
        let spawner = ScriptedSpawner::new(move |_r, _n| Ok(verdict.clone()));
        let emitter = emitter().await;
        let err = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect_err("all-empty spans → zero mass, never empty aggregate");
        assert!(matches!(err, FusionError::ZeroMass { .. }));
        // No bogus success event: fusion_panel_completed must NOT be emitted.
        assert!(
            !names(&emitter)
                .await
                .contains(&EventName::FusionPanelCompleted),
            "zero-mass must not emit a success event"
        );
    }

    /// A single empty-text span (`[{a0,""}]`) is the same zero-mass class — the
    /// guard is byte-mass, so ONE empty span is caught exactly like many.
    #[tokio::test]
    async fn naive_single_empty_span_zero_mass_fails_loud() {
        let verdict = valid_verdict(&[("a0", "")]);
        let spawner = ScriptedSpawner::new(move |_r, _n| Ok(verdict.clone()));
        let emitter = emitter().await;
        let err = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect_err("single empty span → zero mass");
        assert!(matches!(err, FusionError::ZeroMass { .. }));
    }

    /// Byte-mass boundary (fable third-path attack: whitespace-only): a single
    /// SPACE span has len 1 → NON-zero mass → composes normally (pct 100). The
    /// guard is byte-length, NOT trimmed — whitespace is content, consistent with
    /// the pct byte-share; documented so the boundary is not silent.
    #[tokio::test]
    async fn naive_whitespace_span_is_nonzero_mass() {
        let verdict = valid_verdict(&[("a0", " ")]);
        let spawner = ScriptedSpawner::new(move |_r, _n| Ok(verdict.clone()));
        let emitter = emitter().await;
        let out = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(1, 4),
            &CancelToken::new(),
        )
        .await
        .expect("whitespace is non-zero mass → composes");
        assert_eq!(out.composed, " ");
        let sum: f64 = out.contributions.iter().map(|c| c.pct).sum();
        assert!((sum - 100.0).abs() < 1e-9);
    }

    /// Empty panel = structurally unfusable → typed `MalformedInput` PRE-SPAWN,
    /// never a wasted judge spawn nor a misclassified `JudgeSchemaInvalid`. Mirrors
    /// the bage path's empty-unit reject: same class, same fail-loud verdict, zero
    /// token spend (`calls()==0`).
    #[tokio::test]
    async fn naive_empty_panel_rejected_pre_spawn() {
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(valid_verdict(&[("a0", "x")])));
        let emitter = emitter().await;
        let err = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &[],
            &CancelToken::new(),
        )
        .await
        .expect_err("empty panel → MalformedInput, never a judge spawn");
        assert!(matches!(err, FusionError::MalformedInput { .. }));
        assert_eq!(spawner.calls(), 0, "no spawn on an unfusable empty panel");
    }

    /// LLM opt-in tier (SPEC §3): a REAL ollama judge drives the naive path.
    /// `#[ignore]` IS the SKIP mechanism — a default `cargo nextest run -p
    /// hylla-workflow` never runs this (reported skipped, never a false PASS).
    /// FORCING it via `--run-ignored`/`--ignored` = explicitly opting into the
    /// tier, so a MISSING `HYLLA_FUSION_OLLAMA` is a loud PANIC (not an early
    /// `return`, which nextest would count as a green PASS — the false-PASS
    /// hazard). Run with `HYLLA_FUSION_OLLAMA=<model> cargo nextest run -p
    /// hylla-workflow -- --ignored naive_fusion_real_ollama_judge`.
    #[tokio::test]
    #[ignore = "LLM opt-in tier: set HYLLA_FUSION_OLLAMA=<model> + a local ollama"]
    async fn naive_fusion_real_ollama_judge() {
        let model = std::env::var("HYLLA_FUSION_OLLAMA").expect(
            "opt-in ollama tier force-run without HYLLA_FUSION_OLLAMA — set the model env \
             or do not --run-ignored this test (fail-loud, never a false PASS)",
        );
        // Spawner shells a real `ollama run <model>` per judge call, asking for the
        // six-field JSON verdict — a genuine LLM, not a fixture.
        let spawner = ScriptedSpawner::new(move |req, _n| {
            let prompt = format!(
                "Return ONLY minified JSON with keys consensus,contradictions,\
                 partial_coverage,unique_insights,blind_spots (arrays of strings) and \
                 composition (array of {{agent_id,text}}). Evidence: {}",
                req.inputs
            );
            let out = std::process::Command::new("ollama")
                .arg("run")
                .arg(&model)
                .arg(&prompt)
                .output()
                .map_err(|e| AgentSpawnError::Spawn(e.to_string()))?;
            let text = String::from_utf8_lossy(&out.stdout);
            serde_json::from_str::<Value>(text.trim())
                .map_err(|e| AgentSpawnError::Failed(format!("non-JSON judge output: {e}")))
        });
        let emitter = emitter().await;
        let out = fuse_naive(
            &spawner,
            &emitter,
            &FusionConfig::default(),
            &ctx(),
            &panel(2, 8),
            &CancelToken::new(),
        )
        .await
        .expect("real judge fuse");
        assert!(out.verdict.is_some());
    }
}
