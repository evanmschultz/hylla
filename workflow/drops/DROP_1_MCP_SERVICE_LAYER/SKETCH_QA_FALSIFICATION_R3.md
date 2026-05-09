# Drop 1 — SKETCH QA Falsification — Round 3

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (post-QA-round-2 revisions, 2026-05-09)
**Round-2 reference:** SKETCH_QA_FALSIFICATION_R2.md (verdict: fail; B1/B2/B4/B9 unmitigated, B7 resolved by dev)

Round-2 unmitigated attacks B1+B9, B2, B4 were all addressed in the post-round-2 revision, but the propagation into the rest of the sketch is incomplete — the B1+B9 fix left a stale-claim leak in §7.2, and the B7 dev resolution was recorded only in the changelog and the round-2 QA file, never propagated into the sketch body itself. The B2 fix introduced rule-list asymmetry (the new rule has an explicit symmetric-inverse clause that the existing rules don't have, even though the same dead-config logic applies). Round-3 verdict is **fail** because at least one major-severity Unmitigated attack lands.

---

## New attacks (round 3)

### C1 — `core.MCPInstanceConfig` leak in §7.2 contradicts §5.1's "Drop 1 introduces NO new types" fix
- **Severity:** major
- **Sketch target:** §7.2 line 255 ("Add `core.MCPInstanceConfig` (transport / allowed-tools / denied-tools / scope / capabilities / shadow). **Drop 1 already introduces the type stub**; Drop 3 fills in scope + capability + shadow fields.")
- **Attack:** §5.1 line 132 (the post-round-2 fix) explicitly says: "**Drop 1 introduces NO new types and NO new axes** — pure refactor. The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig` and its validation entry point." But §7.2 (the Drop 3 section in §7) still asserts "**Drop 1 already introduces the type stub**" — a stale phrasing from before the round-2 fix. The two statements directly contradict each other:
  - §5.1: Drop 2 introduces `core.MCPInstanceConfig`.
  - §7.2 line 255: Drop 1 introduces the `MCPInstanceConfig` type stub.
  - The B1+B9 changelog (line 7) confirms the §5.1 framing is the intended one ("Drop 1 introduces NO new types. Type intro moves to Drop 2 (the first axis-introducing drop)"). §6.8 ContextBlock for MCPInstanceConfig was deleted per the same fix. But §7.2's stale claim survived the revision pass.
  - A future Drop 3 sketch author (or the planner subagent for any later drop) reading §7.2 will assume the type stub already exists in `internal/core/` from Drop 1 and plan Drop 3 around extending it. They will then discover the stub doesn't exist and have to either (a) push the type intro back into Drop 1 (re-opening the closed B1+B9 attack) or (b) push it into Drop 2 (consistent with §5.1 but inconsistent with §7.2's "Drop 1 already introduces"). Either way the contradiction generates churn.
- **Evidence:** §5.1 line 132 ("Drop 1 introduces NO new types"); §7.2 line 255 ("Drop 1 already introduces the type stub"); changelog line 7 (B1+B9 fix mandates Drop 1 introduces no new types); §6.8 line 233 ContextBlocks decision: "By-domain package split is LOCKED — 7 packages... See §2.5." (no MCPInstanceConfig stub mentioned in Drop 1's ContextBlocks, consistent with §5.1).
- **Status:** Unmitigated.
- **Required revision:** §7.2 line 255 rewrite to: "Add `core.MCPInstanceConfig` scope + capability + shadow fields, extending the type Drop 2 introduced (per §5.1). Drop 3 owns scope + capability + shadow fields specifically." Remove the "Drop 1 already introduces the type stub" clause entirely. Also re-check §4.16 line 106 ("Adding a per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — new flags on `parseMCPArgs` + new `MCPInstanceConfig` field on `mcpServer`") — that phrasing is forward-looking research framing that conflates "this is achievable as a localized addition" with the implicit assumption it lands in one drop. Either anchor §4.16's "localized addition" claim to Drop 2 explicitly (since that's where the type starts), or flag it as research-summary that doesn't bind to any single drop.

### C2 — B7 dev resolution recorded in changelog + QA file only, NOT propagated into sketch body §1 / §2 / §3 / §11; future readers of SKETCH.md without QA-history context have no branching disclosure
- **Severity:** major
- **Sketch target:** changelog line 10 ("**B7 (round-2 falsification — RESOLVED by dev)**: DROP_2 branching ambiguity. Dev clarified DROP_2 is independent; Drop 1 lands on current branch. Recorded in `SKETCH_QA_FALSIFICATION_R2.md`; no sketch revision needed."); §1 lines 35-46 (Goal — no branching claim); §11 lines 336-368 (References — no branching claim).
- **Attack:** the round-2 attack B7 was: "sketch §1 / §11 don't disclose Drop 1's branch — planner subagent will spawn 7 sub-drops on `main` that may be invalidated when the rebuild branch arrives." The dev's resolution was a clear factual statement: "DROP_2 is independent of Drop 1; Drop 1 lands on current branch." The sketch's response was: record the resolution in the changelog + the round-2 QA file, but NOT in the sketch body.
  - Problem 1 — **changelog is not sketch body**. The Phase 1.2 planner subagent reads SKETCH.md as the design source. The changelog at the top is presented as a revision audit-trail, not as part of the design. A planner reading the changelog "B7 RESOLVED by dev" without reading SKETCH_QA_FALSIFICATION_R2.md may interpret it as "QA process bookkeeping, already handled" rather than "design fact: Drop 1 lands on `main`." The planner needs the design fact in the design body.
  - Problem 2 — **QA-file recordings rot**. SKETCH_QA_FALSIFICATION_R2.md is a round-2 artifact. After Drop 1 closes, the QA files become historical reference; they're not the source of truth for design. If a downstream drop (Drop 3, Drop 4) re-reads Drop 1's SKETCH for context, the branching disclosure should still be present in the sketch body, not in a stale QA file.
  - Problem 3 — **same pattern A4 corrected**. Round-1 A4 attack was "decision smuggling at §8.6"; the fix was to LOCK the decision in §2.5 (sketch body), not to record it in a QA file. B7's resolution should follow the same pattern: lock the branching fact in the sketch body. The current resolution mechanism is asymmetric with the precedent set by A4.
  - The B7 fix mechanism is therefore **incomplete** by the standard the sketch itself established. The changelog's "no sketch revision needed" framing under-states the propagation requirement.
- **Evidence:** SKETCH.md changelog line 10; §1 lines 35-46 (no branch claim); §2 lines 49-60 (no branch claim); §3 lines 64-77 (no branch claim); §11 lines 336-368 (no branch claim); A4 precedent at §2.5 line 60; project root PLAN.md line 22 (DROP_2 row's "rebuild on a new branch" wording — the original ambiguity source).
- **Status:** Unmitigated.
- **Required revision:** §1 (Goal) or §2 (Boundary) gain a one-line branch declaration: "**Drop 1 lands on the current `main` branch.** DROP_2 (Hylla SPEC.md, per project root PLAN.md row 22) authors a foundational specification document for ongoing work on `main`, NOT a separate rebuild branch — the SPEC governs subsequent drops on `main`." This mirrors the A4 fix pattern (lock the design fact in sketch body, reference the QA history in the changelog). Alternative: §11 (References) gains a "Branching" subsection with the same one-line declaration. Either placement closes the gap; the changelog-only recording does not.

### C3 — B2 fix introduces rule-list asymmetry: new "Shadow × Tool list" rule has explicit symmetric-inverse clause; the four existing rules don't, even though the same dead-config logic applies to (Capability × Tool list) rules 1 and 2
- **Severity:** minor
- **Sketch target:** §5.1 lines 126-130 (5-rule list).
- **Attack:** the post-round-2 §5.1 reads:
  - Rule 1: `--allow-tools=hylla.graph_edit.*` requires `--allow-mutation` → fail-loud if missing.
  - Rule 2: `--allow-tools=hylla.ingest` requires `--allow-ingest` → fail-loud if missing.
  - Rule 3: `--shadow-auto-copy=true` requires `--allow-mutation` → fail-loud rather than silently no-op.
  - Rule 4 (new — B2 fix): `--allow-tools=hylla.shadow.*` requires shadow context (`--shadow-source` + `--shadow-target`); **Symmetric inverse**: `--shadow-source=...` declared with NO `hylla.shadow.*` tool allowed is a dead config — also fail-loud.
  - Rule 5: scope binding to a tool that doesn't accept the bound param → fail-loud.

  The new rule 4 has an explicit "Symmetric inverse" clause covering the dead-config inverse. But:
  - **Rule 1's inverse**: `--allow-mutation` declared with NO mutation-class tool (`hylla.graph_edit.*` or `hylla.shadow.*`) in `--allow-tools` is a dead config — capability granted but no tool can use it. Same fail-loud logic applies. Not stated.
  - **Rule 2's inverse**: `--allow-ingest` declared with NO `hylla.ingest` in `--allow-tools` is a dead config — capability granted but no tool can use it. Same fail-loud logic applies. Not stated.
  - **Rule 3's inverse**: `--shadow-auto-copy=false` (default) with `--allow-mutation` is fine (mutation has other uses); `--shadow-auto-copy=true` with `--allow-mutation` is a dead config IF no shadow tool or shadow context is configured — but this is already covered by rule 4's symmetric inverse.
  - **Rule 5's inverse**: a tool that REQUIRES scope binding (e.g. `artifact.overview` requires `artifact_ref` per §4.6) without scope binding configured at instance creation — runtime error, not startup. Different gate; OK to skip.

  The new rule 4 sets a pattern (explicit inverse statement). Rules 1 and 2 should follow the same pattern for consistency, OR §5.1 should state once that "all rules in this list are bidirectional — a capability or context declared without a tool to use it is also fail-loud." The current asymmetry invites a future Drops 2-4 author to implement only the literal one-direction reading of rules 1+2, missing the inverse cases.
- **Evidence:** §5.1 lines 126-130; rule 4's explicit "Symmetric inverse" clause at line 129.
- **Status:** Mitigated.
- **Required revision:** §5.1 lead-in (line 124, the sentence before the bullet list) add: "All rules below are bidirectional: a capability or context declared without a tool authorized to use it is the symmetric dead-config case and also fails loud." This collapses the inverse-statement pattern across all 5 rules without re-listing each one. Alternative: add explicit "Symmetric inverse" clauses to rules 1 and 2 matching rule 4's format.

### C4 — §6.7.6 three-option list hides a real recommendation: option γ (two-phase) is strictly higher parallelism than α / β under the cascade workflow's parallel-spawn discipline
- **Severity:** minor
- **Sketch target:** §6.7.6 lines 217-220 (three options α / β / γ for sub-drop cut).
- **Attack:** §6.7.6 lists three options for sub-drop decomposition cut and says "the planner determines the optimal cut at Phase 1.2 given the shared-file serialization constraint per §6.7.9." But under the cascade workflow's parallel-spawn discipline, the options are NOT equally good:
  - **α (by service package, 7 sub-drops)**: every sub-drop touches `mcp_tools.go` for its own handler's registration entry. 7 sub-drops serialize. **Effective parallelism: 1.**
  - **β (by source file, 5 sub-drops)**: 4 sub-drops touch one `mcp_*.go` source file each (parallel-able), 1 sub-drop ("`mcp_tools.go` rewiring") touches the shared registration file. **Effective parallelism: 4 + sequential rewiring step ≈ 4.**
  - **γ (two-phase)**: Phase 1 = 7 parallel skeleton sub-drops (each touches only NEW files at `internal/service/<pkg>/`, no shared-file edits). Phase 2 = 1 serialized rewiring sub-drop. **Effective parallelism: 7 + sequential rewiring step ≈ 7.**

  γ ≥ β > α by a clear factor. The sketch's "planner determines" framing presents the three as roughly equivalent trade-offs. They are not — γ wins on parallelism, has the cleanest separation of concerns (skeleton-first then rewire), and matches the cascade workflow's preference for parallel sibling spawns.

  The risk of false neutrality: the planner subagent reading §6.7.6 may pick α (because "by service package" matches the natural domain symmetry of §6.2's package layout), missing γ's parallelism win. The sketch's neutrality framing actively helps α (the lowest-parallelism option) by making it look as good as γ.

  Counter-argument: the planner has the autonomy to pick. The sketch is explicit about trade-offs. This isn't a counterexample to Drop 1's correctness; it's a design-judgment hedge.
- **Evidence:** §6.7.6 lines 217-220; AGENT_CASCADE_DESIGN.md (parallel-spawn discipline, sibling parallelism preference).
- **Status:** Accepted (the framing is defensible under "planner determines"; the trade-offs ARE listed; and falsification's job is to find counterexamples, not impose preferences).
- **Required revision:** none required. Optional improvement: §6.7.6 could note "γ maximizes parallelism if the planner judges Phase-1 / Phase-2 cascade routing acceptable; α and β are simpler bookkeeping at the cost of effective parallelism." This makes the parallelism trade-off explicit without picking for the planner.

### C5 — §4.16 forward-looking research framing ("new `MCPInstanceConfig` field on `mcpServer`") is implicit Drop 1 design absent the §5.1 fix
- **Severity:** minor
- **Sketch target:** §4.16 line 106 ("Adding a per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — new flags on `parseMCPArgs` + new `MCPInstanceConfig` field on `mcpServer`.")
- **Attack:** §4.16 is in §4 ("Hylla-side current state") which the sketch frames as "research findings... cited evidence." The line reads as research-summary describing where future MCP-instance config plumbing would go. But the phrase "new `MCPInstanceConfig` field on `mcpServer`" implicitly assumes the field gets added in Drop 1 (because §4 is Hylla-current-state research that bounds Drop 1's design). After the round-2 B1+B9 fix moved type intro to Drop 2, this §4.16 phrasing is technically still consistent (it's research-summary, not Drop 1 commitment) but it's now ambiguous about which drop owns the field addition.
  - Less load-bearing than C1 (§7.2 stale claim) because §4 is research-summary, not specification. But the same pattern: B1+B9 fix didn't fully propagate.
- **Evidence:** §4.16 line 106; B1+B9 fix at §5.1 line 132.
- **Status:** Mitigated (research-summary framing absorbs the ambiguity; not load-bearing).
- **Required revision:** optional one-line clarification: §4.16 add "(field intro lands in Drop 2 per §5.1; §4.16 here describes the post-Drop-2 end-state, not Drop 1's footprint)."

---

## Re-attack of round-2 unmitigated attacks (B1+B9, B2, B4)

| Round-2 attack | Genuinely closed? | Notes |
|---|---|---|
| **B1 + B9 (MCPInstanceConfig smuggling)** | **Partially** | The §5.1 fix correctly defers type intro to Drop 2. §6.8's MCPInstanceConfig ContextBlock was deleted. Drop 1's ACs / RiskNotes / ValidationPlan have no MCPInstanceConfig references — clean. **BUT** §7.2 line 255 still asserts "Drop 1 already introduces the type stub," directly contradicting §5.1. C1 above flags this leak. The round-2 pairing of B1 (shape) + B9 (placement) was correct logic — both axes resolved by "no new type in Drop 1." The leak is in the propagation of the fix, not the fix itself. **Closing requires C1's revision.** |
| **B2 (Shadow × Tool list)** | **Yes** | §5.1 added rule 4 with explicit symmetric-inverse clause. The rule covers the operator's dead-config scenario the round-2 attack described. **BUT** the new rule's symmetric-inverse statement creates rule-list asymmetry — rules 1+2 don't have explicit inverse statements even though the same logic applies. C3 above flags this as a structural inconsistency, severity minor. The B2 attack content is closed; the new asymmetry is C3's separate concern. |
| **B4 (sub-drop cut)** | **Yes (deferred)** | §6.7.6 was softened: sub-drop decomposition still MANDATORY per `AGENT_CASCADE_DESIGN.md §5.3`, but the cut is the planner's call. Three options listed (α / β / γ). The round-2 demand was "pick (a) or (b) explicitly OR justify why per-package serialization is acceptable." The fix did the third path: defer the cut to the planner with full trade-off disclosure. This is defensible — the planner is the right decision-maker for parallelism vs. bookkeeping trade-offs given the shared-file constraint. C4 above flags one residual concern (γ is strictly higher-parallelism than α/β; the "planner determines" framing presents them as equivalent), but C4 is Accepted because the trade-offs ARE listed and the planner has autonomy. **Closed in the load-bearing sense.** |

---

## Re-attack of round-2 RESOLVED-by-dev (B7)

The dev's statement (per round-2 falsification verdict + the prompt's pre-amble): "DROP_2 branching ambiguity. Dev clarified DROP_2 is independent; Drop 1 lands on current branch."

Re-reading the dev's statement carefully against the round-2 attack:
- The round-2 B7 attack had three scenarios: (i) rebuild on a new branch, eventually merged into `main`; (ii) rebuild on a new branch, ultimately replacing `main`; (iii) rebuild = redesign of `main`, no separate branch. The attack's load-bearing demand was: "sketch must declare which scenario applies."
- The dev's resolution: "DROP_2 is independent; Drop 1 lands on current branch." This unambiguously rules out scenarios (i) and (ii) — Drop 1 lives on the current branch, DROP_2 doesn't gate or invalidate it. Scenario (iii) is the implicit answer (or a fourth scenario: "DROP_2 is documentation work, not a rebuild branch at all" — also independent of Drop 1's destination).
- **B7's content is genuinely resolved by the dev's statement.** Not ambiguous.

But the **resolution mechanism** is what C2 flags: changelog-only + QA-file recording is asymmetric with the sketch's own A4 precedent (lock design facts in sketch body). The B7 fact "Drop 1 lands on current branch" is a load-bearing piece of design context — a planner reading the sketch needs it as much as they need the §2.5 by-domain lock. The fix should follow the A4 pattern.

**Verdict on B7**: dev's statement is unambiguous, content-resolution is correct. **But C2's propagation issue is unresolved** — the resolution lives only in the changelog and QA file, not in the sketch body. If C2's revision (one-line declaration in §1 / §2 / §11) lands, B7 closes fully. As-is, B7's load-bearing fact remains absent from the design source. **Round-3 escalation: C2 is the active gap.**

---

## Memory-rule + adjacent-work conflicts

### `feedback_no_v2_naming.md` — clean
- Visual scan of full SKETCH.md content for "v2" / "version 2" / "v 2" / "v.2" / "v_2" / "ver2" patterns. Hits in revised sketch:
  - `v0.46.0` (mark3labs/mcp-go semver, lines 86, 234, 247, 348) — library version, OK.
  - `dgraph_v25.dql` (DGraph schema file path, line 350) — DGraph project's version naming, file path, OK.
  - `_R2` / "round-2" / "Round 2" / "QA round 2" — round numbering per WORKFLOW.md, NOT version naming. The changelog text uses "round-2" repeatedly (lines 5-13). **Confirmed: round-2 is round, not version.** No Hylla concept-version naming detected.
  - `v25-emoji-style-version-2-thing`-style strings: NONE. No "Drop 1 v2," no "service-layer v2," no "MCP v2," no "graph_edit v2." Clean.

### `project_hylla_pre_mvp.md` — clean
- §1 frames the goal as building flexible primitives (current state has 16 tools, current MCP is HTTP-only — Hylla is pre-MVP plumbing). §6.1 "pure refactor, no behavior change" is about local test invariants per §6.6.1, not shipped-product parity. §10 lists out-of-scope items without invoking shipped-product vocabulary. **No shipped-product framing detected.** Clean. (Same as round 2's verdict — the post-round-2 revisions did not regress this property.)

### `feedback_no_sycophancy_verify_first.md` — round-2 verdict integrity check
- Round-3 attack on round-2's verdicts produced these conclusions:
  - **B1 over-flagged?** No. The round-2 type-shape attack was real — Drop 1's type intro was under-specified. The fix (deferral to Drop 2) is the correct resolution. Round-2 verdict stands.
  - **B2 over-flagged?** No. Missing rule was real; fix is real; new asymmetry (C3) is the residual.
  - **B4 over-flagged?** Defensibly maybe — the round-2 attack's required revision was "pick (a) or (b) explicitly OR justify." The fix did the third path ("planner determines"). One could argue this should have been "Accepted" rather than "Unmitigated" in round 2. But under round-2's framing (the cut IS load-bearing for parallelism), demanding explicit treatment was reasonable. The sketch's response (defer with full trade-off disclosure) is one valid response. Round-2 verdict was strict but defensible.
  - **B7 over-flagged?** No. The branching ambiguity was a real planner-time blocker. The dev's resolution closes the content. C2 above flags the propagation gap.
  - **B9 over-flagged?** No. `internal/core/` was an undeclared `paths` / `packages` touch. Fix (no new type in Drop 1) resolves it.
- **Round-2 verdict integrity confirmed.** Round-3 takes its prior verdicts as defensible.

### DROP_2 branching propagation — UNCLEAN (re-instance via C2)
- Round-2 B7 attack identified the ambiguity. Round-2 closed via dev statement + changelog/QA-file recording. Round-3 C2 attack identifies the propagation gap (sketch body still lacks the branch declaration). The gap is not yet closed.

### `feedback_tillsyn_enforces_templates.md` — N/A
- Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern for this drop.

---

## Summary

- **Unmitigated (2)**: C1 (`MCPInstanceConfig` leak in §7.2 contradicts §5.1 fix), C2 (B7 dev resolution not propagated into sketch body).
- **Mitigated (2)**: C3 (B2 fix introduces rule-list asymmetry), C5 (§4.16 forward-looking research framing).
- **Accepted (1)**: C4 (§6.7.6 three-option list hides γ-recommendation).

**Verdict: fail.** Two Unmitigated attacks land at major severity:
- **C1** is a direct contradiction within the sketch — §5.1 says one thing, §7.2 says the opposite. The B1+B9 fix's propagation is incomplete.
- **C2** is a load-bearing design fact (Drop 1's branch destination) recorded only in the changelog + a round-2 QA file, never in the sketch body. The Phase 1.2 planner subagent needs this fact in the design source per the precedent set by A4's §2.5 lock.

**Both C1 and C2 are surgical 1-3 line edits** (C1: rewrite §7.2 line 255; C2: add a one-line branch declaration in §1 or §2). Both must close before the planner subagent is spawned for Phase 1.2.

**Round-2 attacks B1+B9 / B2 / B4 are otherwise genuinely closed in their load-bearing senses.** C3 (rule-list asymmetry) and C5 (§4.16 phrasing) are structural-consistency residuals from the B1+B9 / B2 fixes — Mitigated, can be addressed if the dev wants tighter consistency, but not blockers.

**B7 dev resolution content is unambiguous; only the propagation mechanism is incomplete (C2).**

Round-3 progress vs. round 2: round-2 had 5 Unmitigated; round-3 has 2 Unmitigated, both surgical. The post-round-2 revisions closed the load-bearing concerns; the residuals are propagation/asymmetry artifacts of the fixes themselves. Round 4 should be small if C1 and C2 land cleanly.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback.

None — round 3 was a verification pass over the revised SKETCH.md against round-2 QA findings, the project PLAN.md, the drop's PLAN.md, and memory rules. All evidence-gathering used direct `Read` on the revised SKETCH.md, the round-2 QA files (`SKETCH_QA_FALSIFICATION_R2.md`, `SKETCH_QA_PROOF_R2.md`), the project root `PLAN.md`, and the drop's `PLAN.md`. The SKETCH is an MD file (not Go code), so Hylla's Go-only index does not cover it per `CLAUDE.md` § "Code Understanding Rules" rule 3. No `hylla_*` MCP queries were issued this round because no Go code symbol resolution was needed — the round-3 attack surface is entirely sketch-internal consistency, changelog-vs-body propagation, and round-2-fix re-attacks. No Hylla miss occurred.

Bash `grep` invocations for v2-pattern hunts and MCPInstanceConfig leaks were sandbox-denied (3 attempts). Worked around via visual scan of the full SKETCH.md content (read in single 382-line pass). The visual-scan fallback path is slower for raw-text searches but adequate for sketch-QA scope. **Same environment artifact as round 2 — not a Hylla gap.**
