//! bage unit-level fusion (EG2 research path; genuine novelty, zero prior art).
//!
//! Pipeline: **decompose** each panel answer into region-anchored units keyed by
//! identity-triple → **align** units across agents by that triple → **prefilter**
//! (skip pairwise when candidates are byte-identical) + **pairwise** LLM scoring
//! (via the [`AgentSpawner`] seam) to pick the winning unit per triple →
//! **recompose** winners in triple order → **gap re-query** triples not every
//! agent covered. Contribution % = each winning unit's byte share.
//!
//! GATED OFF (`FusionConfig::bage_unit_level=false` default). Enabling it needs
//! an [`EvalRecord`] proving a blind-eval win (DEFERRED.md EG2); [`ensure_eval_gate`]
//! enforces that fail-loud. The [`BlindEval`] harness EXISTS here (SPEC §14.2 —
//! "harness exists before (b) defaults") even though the eval corpus + acceptance
//! threshold stay deferred.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};
use xxhash_rust::xxh64::xxh64;

use super::naive::attribute;
use super::{
    Contribution, EvalRecord, FusionConfig, FusionCtx, FusionError, FusionOutcome, PanelResponse,
    Segment, emit, guard_nonzero_mass, spawn_agent,
};
use crate::engine::{AgentSpawner, CancelToken};
use crate::event::EventName;

/// The identity triple `(subject, predicate, object)` a unit is aligned on.
type Triple = (String, String, String);

/// Reserved synthetic agent id for gap re-query fill units. The `\u{1f}` (unit
/// separator) control-char wrapper makes collision with a REAL agent id
/// structurally impossible (real ids are printable/harness-minted), so a fill row
/// destined for audit.db (§14.5) is never indistinguishable from a real panel
/// agent literally named `gap`. A panel agent that DOES use this exact sentinel =
/// fail-loud [`FusionError::MalformedInput`] (checked at decompose).
pub(crate) const GAP_FILL_AGENT_ID: &str = "\u{1f}hylla-gap-fill\u{1f}";

/// One decomposed unit: the producing agent, its identity triple, the unit text,
/// and the xxHash64 region anchor over that text.
#[derive(Debug, Clone, Deserialize)]
struct Unit {
    #[serde(skip)]
    agent_id: String,
    triple: [String; 3],
    text: String,
}

/// A panel answer's decomposition envelope: `{ "units": [ {triple,text}, ... ] }`.
#[derive(Debug, Deserialize)]
struct Decomposed {
    units: Vec<Unit>,
}

/// Refuse to run the bage path unless it is enabled AND has a recorded eval WIN.
/// This is the EG2 promotion gate as CODE — win-gated, not presence-only:
/// `bage_unit_level=true` + `eval=None` ⇒ [`FusionError::BageEnabledWithoutEval`];
/// `eval=Some(rec)` with `rec.beat_naive=false` ⇒
/// [`FusionError::BageEvalDidNotBeatNaive`]. A recorded LOSS enabling the path
/// would be the exact silent-enable of an unproven path the gate exists to stop
/// (DEFERRED.md EG2 promotion requires a precision@budget WIN). Flag off = always
/// Ok, eval present or not.
///
/// # Errors
/// [`FusionError::BageEnabledWithoutEval`] (flag on, no eval);
/// [`FusionError::BageEvalDidNotBeatNaive`] (flag on, eval recorded a loss).
pub fn ensure_eval_gate(cfg: &FusionConfig, eval: Option<&EvalRecord>) -> Result<(), FusionError> {
    if !cfg.bage_unit_level {
        return Ok(());
    }
    match eval {
        None => Err(FusionError::BageEnabledWithoutEval),
        Some(rec) if !rec.beat_naive => Err(FusionError::BageEvalDidNotBeatNaive {
            precision_at_budget: rec.precision_at_budget,
        }),
        Some(_) => Ok(()),
    }
}

/// bage unit-level fusion. See the module docs. Emits `fusion_panel_completed`
/// with the decompose/align/gap census on success.
///
/// STRUCTURAL EG2 GATE: `fuse_bage` OWNS [`ensure_eval_gate`] (runs it FIRST,
/// before any spawn) so the win-gate is enforced regardless of caller — it is not
/// an advisory dispatcher check. `fuse_bage` is `pub(crate)`; `fuse()` is the sole
/// public entry.
///
/// `cfg.max_evidence_bytes` is the NAIVE-path judge-evidence budget and does NOT
/// apply here: bage never builds one evidence blob — units are already
/// region-anchor-bounded and pairwise candidates are per-triple. The knob is
/// accepted (shared [`FusionConfig`]) but deliberately N/A on this path.
///
/// # Errors
/// [`FusionError::BageEnabledWithoutEval`]/[`FusionError::BageEvalDidNotBeatNaive`]
/// (EG2 gate), [`FusionError::MalformedInput`] (a panel answer is not the
/// `{units:[...]}` envelope, an empty decomposition, or a reserved-id collision),
/// or [`FusionError::Spawn`]/[`FusionError::Event`] on infra failure.
pub(crate) async fn fuse_bage<S: AgentSpawner>(
    spawner: &S,
    emitter: &crate::event::EventEmitter,
    cfg: &FusionConfig,
    eval: Option<&EvalRecord>,
    ctx: &FusionCtx,
    panel: &[PanelResponse],
    cancel: &CancelToken,
) -> Result<FusionOutcome, FusionError> {
    // 0. EG2 GATE — fail-loud BEFORE any spawn; the gate lives WITH the path.
    ensure_eval_gate(cfg, eval)?;

    // 1. DECOMPOSE — parse each panel answer into region-anchored units.
    let mut units: Vec<Unit> = Vec::new();
    for r in panel {
        // Reserved-sentinel collision = fail-loud: a real agent literally using
        // the gap-fill id would make fill rows indistinguishable in audit.db.
        if r.agent_id == GAP_FILL_AGENT_ID {
            return Err(FusionError::MalformedInput {
                location: r.agent_id.clone(),
                detail: "panel agent id collides with the reserved gap-fill sentinel".to_string(),
            });
        }
        let dec: Decomposed =
            serde_json::from_value(r.output.clone()).map_err(|e| FusionError::MalformedInput {
                location: r.agent_id.clone(),
                detail: format!("expected {{units:[{{triple,text}}]}}: {e}"),
            })?;
        for mut u in dec.units {
            u.agent_id = r.agent_id.clone();
            units.push(u);
        }
    }

    // Empty decomposition = nothing to fuse: fail-loud, NEVER a silently-empty
    // `Ok{composed:"",contributions:[],degraded:false}` (PROBE P-E). A
    // schema-VALID all-`{units:[]}` panel is a degenerate answer, not an aggregate.
    if units.is_empty() {
        return Err(FusionError::MalformedInput {
            location: ctx.step_key.clone(),
            detail: "no units decomposed from any panel answer — nothing to fuse".to_string(),
        });
    }

    // 2. ALIGN — group units by identity triple (declaration-stable order).
    let mut groups: BTreeMap<Triple, Vec<Unit>> = BTreeMap::new();
    for u in units {
        let key = (
            u.triple[0].clone(),
            u.triple[1].clone(),
            u.triple[2].clone(),
        );
        groups.entry(key).or_default().push(u);
    }
    let group_count = groups.len();
    let agent_n = panel.len();

    // 3. PREFILTER + PAIRWISE — pick one winning unit per triple. Prefilter: a
    //    single candidate (or all-identical texts) needs no LLM pairwise call.
    //    Coverage gap = fewer DISTINCT AGENTS than the panel covered this triple
    //    (count agents, NOT units: one agent emitting two units for a triple does
    //    not "cover for" a silent agent — miscounting units masks the gap AND
    //    wastes a pairwise call adjudicating one agent against itself).
    let mut winners: Vec<Segment> = Vec::new();
    let mut gaps: Vec<Triple> = Vec::new();
    let mut degraded = false;
    for (triple, candidates) in groups {
        let distinct_agents = candidates
            .iter()
            .map(|c| c.agent_id.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        if distinct_agents < agent_n {
            gaps.push(triple.clone());
        }
        let (winner, winner_degraded) =
            pick_winner(spawner, emitter, ctx, &triple, candidates, cancel).await?;
        degraded |= winner_degraded;
        winners.push(Segment {
            agent_id: winner.agent_id,
            text: winner.text,
        });
    }

    // 4. GAP RE-QUERY — triples not every agent covered get ONE fill spawn; its
    //    returned units append to the recomposition (attributed to the reserved
    //    [`GAP_FILL_AGENT_ID`] sentinel, never a real/collidable agent id).
    if !gaps.is_empty() {
        degraded = true;
        emit(
            emitter,
            EventName::FusionDegraded,
            ctx,
            json!({ "reason": "coverage_gap", "gap_triples": gaps.len() }),
        )
        .await?;
        for seg in gap_requery(spawner, emitter, ctx, &gaps, cancel).await? {
            winners.push(seg);
        }
    }

    // ZERO-MASS GUARD (aggregation exit, POST-winner + POST-gap-fill): non-empty
    // units whose texts are ALL empty (e.g. `units:[{triple,""}]`, or an
    // empty-text gap fill) survive decompose/align/pick yet recompose to `""` with
    // 0 contributions — the SAME shared guard the naive path uses rejects it
    // fail-loud here, uniformly, before recomposing/emitting success.
    guard_nonzero_mass(&winners, &ctx.step_key)?;

    // 5. RECOMPOSE — winners in triple order → composed answer + contributions.
    let composed = winners
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let contributions: Vec<Contribution> = attribute(Some(ctx.step_key.clone()), &winners);

    emit(
        emitter,
        EventName::FusionPanelCompleted,
        ctx,
        json!({
            "path": "bage",
            "groups": group_count,
            "segments": winners.len(),
            "gaps": gaps.len(),
            "degraded": degraded,
        }),
    )
    .await?;

    Ok(FusionOutcome {
        verdict: None,
        composed,
        contributions,
        degraded,
    })
}

/// Pick the winning unit for one aligned triple. Prefilter: `<2` candidates or
/// byte-identical texts short-circuit (no LLM spend). Otherwise spawn a pairwise
/// judge (`agent_type=fusion`) whose `{winner_index: usize}` output selects the
/// unit BY POSITION. Winner is keyed by candidate INDEX, not `agent_id`: one
/// agent may contribute ≥2 candidates on a single triple, so an agent-id key is
/// ill-defined (it would silently select that agent's FIRST unit via `position()`,
/// leaving the others unaddressable). Every candidate carries its `index` in the
/// spawn payload. Returns `(unit, degraded)`: an out-of-range/absent
/// `winner_index` falls back to candidate[0] (fail-SAFE — a mis-scored pairwise
/// still yields a grounded unit) but is NOT silent (HYLLA.md §3 no silent
/// default-coercion): it emits `fusion_degraded(reason=pairwise_winner_unknown)`
/// and returns `degraded=true` so the outcome records the coercion.
///
/// The pairwise `step_key` sub-path is the xxHash64 of the FULL triple (all three
/// members, `\u{1f}`-delimited): a subject shared across predicates/objects would
/// otherwise collide two spawns onto one instance path, making audit.db per-spawn
/// attribution ambiguous (OQ6 step_key-as-unique-instance).
async fn pick_winner<S: AgentSpawner>(
    spawner: &S,
    emitter: &crate::event::EventEmitter,
    ctx: &FusionCtx,
    triple: &Triple,
    mut candidates: Vec<Unit>,
    cancel: &CancelToken,
) -> Result<(Unit, bool), FusionError> {
    let first_text = candidates[0].text.clone();
    let all_same = candidates.iter().all(|c| c.text == first_text);
    if candidates.len() < 2 || all_same {
        return Ok((candidates.swap_remove(0), false));
    }
    let anchor = xxh64(
        format!("{}\u{1f}{}\u{1f}{}", triple.0, triple.1, triple.2).as_bytes(),
        0,
    );
    let sub = format!("pairwise/{anchor:016x}");
    let cand_json: Vec<Value> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| json!({ "index": i, "agent_id": c.agent_id, "text": c.text }))
        .collect();
    let out = spawn_agent(
        spawner,
        ctx,
        "fusion",
        &sub,
        json!({ "triple": triple, "candidates": cand_json }),
        cancel,
    )
    .await?;
    // Winner selected BY INDEX — unambiguous even when one agent contributed ≥2
    // candidates on this triple (an agent-id key would be ill-defined).
    let winner_index = out.get("winner_index").and_then(Value::as_u64);
    match winner_index.filter(|&i| (i as usize) < candidates.len()) {
        Some(i) => Ok((candidates.swap_remove(i as usize), false)),
        None => {
            // Fail-SAFE (grounded fallback) but LOUD: log the coercion so a
            // pairwise judge returning an out-of-range/absent winner never
            // silently picks candidate[0].
            emit(
                emitter,
                EventName::FusionDegraded,
                ctx,
                json!({
                    "reason": "pairwise_winner_unknown",
                    "returned_winner_index": winner_index,
                    "candidate_count": candidates.len(),
                    "triple": [triple.0, triple.1, triple.2],
                }),
            )
            .await?;
            Ok((candidates.swap_remove(0), true))
        }
    }
}

/// Spawn ONE gap-fill agent for the uncovered `triples`; parse its `{units:[...]}`
/// output into [`GAP_FILL_AGENT_ID`]-attributed segments (reserved sentinel, never
/// a collidable real agent id). A malformed gap answer yields no fill
/// rather than aborting the whole fusion — but is LOGGED
/// (`fusion_degraded(reason=gap_fill_malformed)`), distinct from the coverage-gap
/// event, so a dropped FILL is not silent (the earlier event reports the GAP, not
/// the failed re-query).
async fn gap_requery<S: AgentSpawner>(
    spawner: &S,
    emitter: &crate::event::EventEmitter,
    ctx: &FusionCtx,
    triples: &[Triple],
    cancel: &CancelToken,
) -> Result<Vec<Segment>, FusionError> {
    let out = spawn_agent(
        spawner,
        ctx,
        "fusion",
        "gap",
        json!({ "missing_triples": triples }),
        cancel,
    )
    .await?;
    let dec = match serde_json::from_value::<Decomposed>(out) {
        Ok(dec) => dec,
        Err(e) => {
            emit(
                emitter,
                EventName::FusionDegraded,
                ctx,
                json!({ "reason": "gap_fill_malformed", "detail": e.to_string() }),
            )
            .await?;
            return Ok(Vec::new());
        }
    };
    Ok(dec
        .units
        .into_iter()
        .map(|u| Segment {
            agent_id: GAP_FILL_AGENT_ID.to_string(),
            text: u.text,
        })
        .collect())
}

/// The EG2 blind-eval harness (SPEC §14.2 — it EXISTS before the bage path may
/// default). `precision_at_budget` = the share of a fusion answer covered by its
/// strongest `budget` grounded contributions (the top-`budget` pct mass / total
/// pct). [`Self::compare`] scores naive vs bage into an [`EvalRecord`].
///
/// This is the harness SCAFFOLD: the eval CORPUS and the acceptance threshold
/// that would flip `bage_unit_level` on stay deferred (DEFERRED.md EG2) — the
/// harness computes a defensible metric, a human/CI ratifies promotion.
#[derive(Debug, Clone, Copy)]
pub struct BlindEval {
    /// How many top contributions define the budget.
    pub budget: usize,
}

impl BlindEval {
    /// precision@budget for one outcome: sum of the top-`budget` contribution
    /// pcts, divided by the total pct mass (≈100). `0.0` for an empty answer.
    ///
    /// KNOWN SCAFFOLD LIMITATION (metric integrity, deferred to EG2): this is a
    /// grounded-mass CONCENTRATION metric — an answer with `≤budget`
    /// contributions trivially scores `1.0` (all mass fits the budget), so a
    /// tighter answer scores higher regardless of coverage. Whether concentration
    /// is the RIGHT promotion criterion (vs coverage/recall) is exactly the open
    /// EG2 question; the eval CORPUS + acceptance THRESHOLD that resolve it stay
    /// deferred (DEFERRED.md EG2), and [`Self::compare`] deliberately does NOT
    /// autonomously flip `bage_unit_level` — it records a metric a human/CI
    /// ratifies. Documented here so the caveat is not silent.
    pub fn precision_at_budget(&self, outcome: &FusionOutcome) -> f64 {
        let total: f64 = outcome.contributions.iter().map(|c| c.pct).sum();
        if total <= 0.0 {
            return 0.0;
        }
        let mut pcts: Vec<f64> = outcome.contributions.iter().map(|c| c.pct).collect();
        pcts.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let top: f64 = pcts.into_iter().take(self.budget).sum();
        top / total
    }

    /// Score `bage` against `naive` at `now_ms` into an [`EvalRecord`]; `beat_naive`
    /// iff bage's precision@budget STRICTLY exceeds naive's (`>`, never `>=`): a
    /// TIE is not a win, so a degenerate metric that ties never promotes the
    /// unproven path (the presence-only-then-tie silent-enable hazard).
    pub fn compare(&self, naive: &FusionOutcome, bage: &FusionOutcome, now_ms: i64) -> EvalRecord {
        let bage_p = self.precision_at_budget(bage);
        let naive_p = self.precision_at_budget(naive);
        EvalRecord {
            beat_naive: bage_p > naive_p,
            precision_at_budget: bage_p,
            recorded_at_ms: now_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;
    use crate::event::EventName;
    use crate::fusion::{
        Contribution, EvalRecord, FusionConfig, FusionError, FusionOutcome, PanelResponse,
    };

    /// Panel answer as the `{units:[{triple,text}]}` envelope bage decomposes.
    fn units_answer(agent: &str, units: &[([&str; 3], &str)]) -> PanelResponse {
        let us: Vec<Value> = units
            .iter()
            .map(|(t, text)| json!({ "triple": t, "text": text }))
            .collect();
        PanelResponse {
            agent_id: agent.into(),
            output: json!({ "units": us }),
        }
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

    fn bage_cfg() -> FusionConfig {
        FusionConfig {
            bage_unit_level: true,
            ..Default::default()
        }
    }

    /// A recorded EG2 WIN — opens the structural gate `fuse_bage` now enforces.
    fn win() -> EvalRecord {
        EvalRecord {
            beat_naive: true,
            precision_at_budget: 0.9,
            recorded_at_ms: 1,
        }
    }

    /// AC3 (bage) + AC2: decompose→align→prefilter→recompose over two agents.
    /// Both cover triple T1 with IDENTICAL text (prefiltered, NO pairwise spawn);
    /// agent a1 uniquely covers T2 (a coverage gap → gap re-query spawn).
    /// Contributions sum ≈100; `fusion_panel_completed(path=bage)` emitted.
    #[tokio::test]
    async fn bage_align_recompose_contributions_sum_100() {
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "shared")]),
            units_answer(
                "a1",
                &[(["s", "p", "o"], "shared"), (["s2", "p2", "o2"], "extra")],
            ),
        ];
        // Only the gap re-query spawns (identical T1 prefiltered away). It returns
        // one fill unit.
        let spawner = ScriptedSpawner::new(|req, _n| {
            if req.step_key.ends_with("/gap") {
                Ok(json!({ "units": [ { "triple": ["s3","p3","o3"], "text": "filled" } ] }))
            } else {
                panic!("unexpected spawn: {}", req.step_key)
            }
        });
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        assert!(out.verdict.is_none(), "bage has no five-field verdict");
        assert!(out.degraded, "coverage gap → degraded");
        let sum: f64 = out.contributions.iter().map(|c| c.pct).sum();
        assert!((sum - 100.0).abs() < 1e-9, "sum={sum}");
        assert_eq!(spawner.calls(), 1, "only the gap re-query spawns");
        let ns = names(&emitter).await;
        assert!(ns.contains(&EventName::FusionPanelCompleted));
        assert!(ns.contains(&EventName::FusionDegraded));
    }

    /// A differing-text aligned triple drives ONE pairwise spawn whose winner is
    /// honored in the recomposition.
    #[tokio::test]
    async fn bage_pairwise_winner_selected() {
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "alpha")]),
            units_answer("a1", &[(["s", "p", "o"], "beta")]),
        ];
        let spawner = ScriptedSpawner::new(|req, _n| {
            assert!(req.step_key.contains("/pairwise/"), "pairwise spawn");
            // a0=alpha (index 0), a1=beta (index 1) → select index 1.
            Ok(json!({ "winner_index": 1 }))
        });
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        assert_eq!(out.composed, "beta");
        assert_eq!(out.contributions.len(), 1);
        assert_eq!(out.contributions[0].agent_id, "a1");
        assert_eq!(spawner.calls(), 1);
    }

    /// PROBE3: coverage gap counts DISTINCT AGENTS, not units. a0 emits TWO units
    /// on triple T1 (differing text) and a1 emits none → 1 distinct agent < panel
    /// of 2 → gap detected (degraded + gap re-query), never masked by the unit
    /// count reaching `agent_n`.
    #[tokio::test]
    async fn bage_gap_counts_distinct_agents_not_units() {
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "one"), (["s", "p", "o"], "two")]),
            units_answer("a1", &[(["z", "z", "z"], "elsewhere")]),
        ];
        // a0's two T1 units differ → pairwise; a1's lone triple is also a gap
        // (only 1 agent). Gap re-query + pairwise both spawn.
        let spawner = ScriptedSpawner::new(|req, _n| {
            if req.step_key.ends_with("/gap") {
                Ok(json!({ "units": [] }))
            } else if req.step_key.contains("/pairwise/") {
                Ok(json!({ "winner_index": 0 }))
            } else {
                panic!("unexpected spawn: {}", req.step_key)
            }
        });
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        assert!(out.degraded, "T1 covered by only a0 → coverage gap");
        assert!(names(&emitter).await.contains(&EventName::FusionDegraded));
    }

    /// PROBE5: the pairwise `step_key` hashes the FULL triple — two triples that
    /// share a subject (`s,p1,o1`) + (`s,p2,o2`) get DISTINCT step_keys, so
    /// per-spawn audit attribution never collides.
    #[tokio::test]
    async fn bage_pairwise_step_key_hashes_full_triple() {
        let panel = vec![
            units_answer("a0", &[(["s", "p1", "o1"], "a"), (["s", "p2", "o2"], "c")]),
            units_answer("a1", &[(["s", "p1", "o1"], "b"), (["s", "p2", "o2"], "d")]),
        ];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({ "winner_index": 0 })));
        let emitter = emitter().await;
        fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        let keys: Vec<String> = spawner
            .requests()
            .into_iter()
            .map(|r| r.step_key)
            .filter(|k| k.contains("/pairwise/"))
            .collect();
        assert_eq!(keys.len(), 2, "two differing triples → two pairwise spawns");
        assert_ne!(keys[0], keys[1], "shared-subject triples must not collide");
    }

    /// PROBE4: an unknown pairwise winner is a LOGGED fail-safe, not silent. The
    /// judge returns `winner='zzz'` (no such candidate) → fall back to candidate
    /// [0] BUT `degraded=true` + a `fusion_degraded(pairwise_winner_unknown)`.
    #[tokio::test]
    async fn bage_unknown_pairwise_winner_logged_degraded() {
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "alpha")]),
            units_answer("a1", &[(["s", "p", "o"], "beta")]),
        ];
        // Out-of-range index (only 2 candidates) → fail-safe fallback + degraded.
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({ "winner_index": 99 })));
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        assert_eq!(out.composed, "alpha", "fail-safe fallback to candidate[0]");
        assert!(out.degraded, "unknown winner → degraded, never silent");
        let ev = emitter
            .events_after(None, Some("run-fuse"), None)
            .await
            .expect("events")
            .items
            .into_iter()
            .find(|e| e.name == EventName::FusionDegraded)
            .expect("degraded emitted");
        assert_eq!(ev.payload["reason"], "pairwise_winner_unknown");
    }

    /// Fail-loud: a panel answer that is not the `{units:[...]}` envelope =
    /// typed `MalformedInput`, never a silently-empty aggregate.
    #[tokio::test]
    async fn bage_malformed_input_fails_loud() {
        let panel = vec![PanelResponse {
            agent_id: "bad".into(),
            output: json!({ "not_units": 1 }),
        }];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({})));
        let emitter = emitter().await;
        let err = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("malformed → error");
        assert!(matches!(err, FusionError::MalformedInput { .. }));
        assert_eq!(spawner.calls(), 0);
    }

    /// AC5: the blind-eval harness EXISTS and produces an [`EvalRecord`] — a bage
    /// outcome with more concentrated grounded contributions beats naive at
    /// precision@budget.
    #[test]
    fn blind_eval_harness_exists() {
        let mk = |slices: &[(f64, &str)]| FusionOutcome {
            verdict: None,
            composed: String::new(),
            contributions: slices
                .iter()
                .map(|(pct, a)| Contribution {
                    step_key: None,
                    region_anchor_xxh64: "0".into(),
                    agent_id: (*a).into(),
                    pct: *pct,
                })
                .collect(),
            degraded: false,
        };
        // naive: diffuse (4×25). bage: concentrated (70 + 3×10).
        let naive = mk(&[(25.0, "a"), (25.0, "b"), (25.0, "c"), (25.0, "d")]);
        let bage = mk(&[(70.0, "a"), (10.0, "b"), (10.0, "c"), (10.0, "d")]);
        let harness = BlindEval { budget: 1 };
        let rec = harness.compare(&naive, &bage, 42);
        assert!(
            rec.beat_naive,
            "concentrated bage beats diffuse naive @budget=1"
        );
        assert!(rec.precision_at_budget > 0.25);
        assert_eq!(rec.recorded_at_ms, 42);
    }

    /// PROBE P-F (structural EG2 gate): `fuse_bage` enforces `ensure_eval_gate`
    /// ITSELF — calling it directly with the flag on + NO eval refuses BEFORE any
    /// spawn, so the gate is not a bypassable dispatcher-only advisory.
    #[tokio::test]
    async fn fuse_bage_direct_without_eval_refuses_pre_spawn() {
        let panel = vec![units_answer("a0", &[(["s", "p", "o"], "x")])];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({ "units": [] })));
        let emitter = emitter().await;
        let err = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            None,
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("no eval → refuse");
        assert!(matches!(err, FusionError::BageEnabledWithoutEval));
        assert_eq!(spawner.calls(), 0, "gate refuses before any spawn");
    }

    /// PROBE P-E (MUST-FIX): an all-`{units:[]}` panel is a schema-VALID but empty
    /// decomposition — fail-loud `MalformedInput`, NEVER a silently-empty
    /// `Ok{composed:"",contributions:[],degraded:false}`.
    #[tokio::test]
    async fn bage_empty_panel_fails_loud() {
        let panel = vec![
            PanelResponse {
                agent_id: "a0".into(),
                output: json!({ "units": [] }),
            },
            PanelResponse {
                agent_id: "a1".into(),
                output: json!({ "units": [] }),
            },
        ];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({})));
        let emitter = emitter().await;
        let err = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("empty decomposition → error, never empty aggregate");
        assert!(matches!(err, FusionError::MalformedInput { .. }));
        assert_eq!(spawner.calls(), 0, "nothing to fuse → no spawn");
    }

    /// PROBE P-D: winner keyed by candidate INDEX addresses each unit even when
    /// one agent contributes ≥2 candidates on a triple. a0 emits TWO differing
    /// units + a1 one on T1 (3 candidates, 2 distinct agents = no gap); judge
    /// picks index 1 (a0's SECOND unit) → that exact unit wins, not a0's first.
    #[tokio::test]
    async fn bage_pairwise_winner_by_index_addresses_same_agent_units() {
        let panel = vec![
            units_answer(
                "a0",
                &[(["s", "p", "o"], "first"), (["s", "p", "o"], "second")],
            ),
            units_answer("a1", &[(["s", "p", "o"], "third")]),
        ];
        // candidates order = panel order: [a0/first(0), a0/second(1), a1/third(2)].
        let spawner = ScriptedSpawner::new(|req, _n| {
            assert!(req.step_key.contains("/pairwise/"));
            Ok(json!({ "winner_index": 1 }))
        });
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        assert_eq!(
            out.composed, "second",
            "index 1 = a0's second unit, addressable"
        );
        assert_eq!(out.contributions.len(), 1);
        assert_eq!(out.contributions[0].agent_id, "a0");
    }

    /// PROBE P-C: gap-fill units are attributed to the RESERVED sentinel id, not a
    /// bare `"gap"` a real agent could collide with; the fill segment's agent_id
    /// is [`GAP_FILL_AGENT_ID`], distinguishable in audit.db.
    #[tokio::test]
    async fn bage_gap_fill_uses_reserved_sentinel_id() {
        // Two agents, disjoint triples → each triple covered by 1 of 2 → gaps →
        // gap re-query spawns and returns a fill unit.
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "x")]),
            units_answer("a1", &[(["s2", "p2", "o2"], "y")]),
        ];
        let spawner = ScriptedSpawner::new(|req, _n| {
            if req.step_key.ends_with("/gap") {
                Ok(json!({ "units": [ { "triple": ["s2","p2","o2"], "text": "filled" } ] }))
            } else {
                panic!("unexpected spawn: {}", req.step_key)
            }
        });
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        // The filled segment carries the reserved sentinel, never a bare "gap".
        assert!(
            out.contributions
                .iter()
                .any(|c| c.agent_id == GAP_FILL_AGENT_ID),
            "gap fill attributed to reserved sentinel"
        );
        assert!(
            !out.contributions.iter().any(|c| c.agent_id == "gap"),
            "no bare 'gap' attribution"
        );
    }

    /// PROBE P-C (collision guard): a real panel agent literally using the reserved
    /// gap-fill sentinel = fail-loud `MalformedInput`, never a silent conflation.
    #[tokio::test]
    async fn bage_reserved_id_collision_fails_loud() {
        let panel = vec![units_answer(GAP_FILL_AGENT_ID, &[(["s", "p", "o"], "x")])];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({})));
        let emitter = emitter().await;
        let err = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("reserved-id collision → error");
        assert!(matches!(err, FusionError::MalformedInput { .. }));
        assert_eq!(spawner.calls(), 0);
    }

    /// PROBE P-ZM (MUST-FIX, fable falsifier — bage twin): a NON-empty unit set
    /// whose text is empty (`units:[{triple,""}]`) survives decompose (units
    /// non-empty), align, and prefilter-pick, yet recomposes to `""` with 0
    /// contributions + `degraded=false` — the exact empty aggregate. The SAME
    /// shared `guard_nonzero_mass` rejects it typed [`FusionError::ZeroMass`] at the
    /// recompose exit, never `Ok`. No spawn (single candidate prefiltered).
    #[tokio::test]
    async fn bage_all_empty_units_zero_mass_fails_loud() {
        let panel = vec![units_answer("a0", &[(["s", "p", "o"], "")])];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({})));
        let emitter = emitter().await;
        let err = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("all-empty units → zero mass, never empty aggregate");
        assert!(matches!(err, FusionError::ZeroMass { .. }));
        assert_eq!(
            spawner.calls(),
            0,
            "single candidate prefiltered → no spawn"
        );
        // No bogus success event.
        assert!(
            !names(&emitter)
                .await
                .contains(&EventName::FusionPanelCompleted),
            "zero-mass must not emit a success event"
        );
    }

    /// PROBE P-ZM (third path, fable attack — gap-fill empty): winners drawn from
    /// panel AND an empty-text gap fill are still ALL empty → the POST-winner guard
    /// placement (after gap append) catches it. Two agents, disjoint triples with
    /// empty text → both gaps → gap re-query returns an empty-text fill → every
    /// winner is massless → typed [`FusionError::ZeroMass`], never `Ok`.
    #[tokio::test]
    async fn bage_gap_fill_all_empty_zero_mass_fails_loud() {
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "")]),
            units_answer("a1", &[(["s2", "p2", "o2"], "")]),
        ];
        let spawner = ScriptedSpawner::new(|req, _n| {
            if req.step_key.ends_with("/gap") {
                Ok(json!({ "units": [ { "triple": ["s3","p3","o3"], "text": "" } ] }))
            } else {
                panic!("unexpected spawn: {}", req.step_key)
            }
        });
        let emitter = emitter().await;
        let err = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect_err("all-empty winners incl gap fill → zero mass");
        assert!(matches!(err, FusionError::ZeroMass { .. }));
        assert_eq!(spawner.calls(), 1, "only the gap re-query spawned");
    }

    /// AUDrange seam: [`Contribution::audit_fraction`] is the percent→fraction
    /// converter the harness applies at the audit.db insert boundary. In-fusion
    /// `pct` stays PERCENT (sum≈100); `audit_fraction()` = `pct/100.0` lands in the
    /// `[0,1]` `hylla_audit` range. Golden: a real bage recompose's slices sum ≈100
    /// as percent AND ≈1.0 as audit fractions, each fraction ∈ `[0,1]`.
    #[tokio::test]
    async fn audit_fraction_rescales_percent_to_unit_range() {
        let panel = vec![
            units_answer("a0", &[(["s", "p", "o"], "alpha")]),
            units_answer("a1", &[(["s", "p", "o"], "beta")]),
        ];
        let spawner = ScriptedSpawner::new(|_r, _n| Ok(json!({ "winner_index": 0 })));
        let emitter = emitter().await;
        let out = fuse_bage(
            &spawner,
            &emitter,
            &bage_cfg(),
            Some(&win()),
            &ctx(),
            &panel,
            &CancelToken::new(),
        )
        .await
        .expect("bage fuse");
        let pct_sum: f64 = out.contributions.iter().map(|c| c.pct).sum();
        assert!(
            (pct_sum - 100.0).abs() < 1e-9,
            "in-fusion pct stays percent"
        );
        let frac_sum: f64 = out.contributions.iter().map(|c| c.audit_fraction()).sum();
        assert!((frac_sum - 1.0).abs() < 1e-9, "audit fractions sum ≈1.0");
        for c in &out.contributions {
            assert_eq!(c.audit_fraction(), c.pct / 100.0);
            assert!(
                (0.0..=1.0).contains(&c.audit_fraction()),
                "fraction in hylla_audit [0,1] range"
            );
        }
    }
}
