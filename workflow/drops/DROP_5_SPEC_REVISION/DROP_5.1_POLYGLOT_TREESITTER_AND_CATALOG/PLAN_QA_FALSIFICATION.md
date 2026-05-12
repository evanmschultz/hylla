# DROP_5.1 PLAN QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Counterexample count:** 4 CONFIRMED (3 low-sev, 1 medium-sev), 7 REFUTED, 2 EXHAUSTED (no counterexample found)

**Reviewer:** plan-QA falsification subagent, opus, round 1 (2026-05-12)

**Authority order applied** (per memory `feedback_qa_contradiction_authority_check.md`): SKETCH > PLAN.md (the planner translates the SKETCH; conflicts resolve to SKETCH unless dev override is in evidence).

**Files in scope:**
- PLAN.md under attack: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.1_POLYGLOT_TREESITTER_AND_CATALOG/PLAN.md`
- SKETCH R3 + SKETCH-QA R1+R2 proof + falsification (durable): same dir
- DROP_5 container PLAN.md
- Project-root PLAN.md + WORKFLOW.md + CLAUDE.md
- Current SPEC.md (verified §1.1.1-§1.1.10 + §6.1-§6.7 + §1.2.4)
- POLYGLOT_GDD_DESIGN_NOTES.md (read for context)

---

## Summary up-front

PLAN.md R1 absorbs the SKETCH R3 cleanly across 15 acceptance bullets. The four highest-leverage SKETCH-QA-R2 + R3 absorptions (§14.6b SQLite scope grounding, §14.16 kind-registry owner, §14.4b tier-2-skip-summary, §13.15 kind-registry sentinel) all materialise in either acceptance-bullet text or sentinel cross-refs. The 16-sentinel set from SKETCH §13 is wired to 14 of the 15 A-bullets — one sentinel (§13.12 "§6 main header preserved") is orphaned from the A-bullet set, which is the most concrete counterexample (C1 below; low severity, mechanical fix at planner Phase 1).

Three other CONFIRMED counterexamples are low-to-medium severity: A15's third clause (forward-references to 5.2 / 5.5) is hand-wavy and not mechanically checkable (C2, medium); A1's hierarchical-kind-resolution declaration accepts prose without requiring the SKETCH §3's MVP is-a table to land (C3, low); §1.1.X slot reservation has no build-time recheck sentinel against silent SPEC drift between plan-time and build-time (C4, low).

The single-droplet decomposition was attacked but the SKETCH §14.1 lock + R3 dev sign-off + acknowledged QA-failure-locality trade-off survive the attack — REFUTED. Cross-sub-drop scope fences (5.2 tuple syntax, 5.5 config storage) are explicit in the SKETCH §10 and inherited correctly by A8 — REFUTED. Deferred items (§14.13/14/15/16) are not leaked into A-bullets — REFUTED.

Verdict is `pass-with-mitigations` rather than `pass` because C1 + C2 are concrete authorship issues a builder reading the PLAN would replicate, and the mitigations are one-line fixes; rather than `fail` because none of the four counterexamples blocks Phase 4 build start. Planner Phase 1 R2 can absorb all four mitigations as a polish pass.

---

## Counterexamples

### C1 — CONFIRMED — Sentinel §13.12 ("§6 main header preserved") is orphaned from the A-bullet set

**Attack** (per prompt 3, sentinel coverage walk).

**Failure case.** SKETCH R3 §13.12 reads verbatim:

> §13.12 `grep -E '^## 6\. Polyglot tree-sitter ingestion' SPEC.md` still matches (section header preserved; only sub-section content changed).

This sentinel checks that the main `## 6. Polyglot tree-sitter ingestion` header survives the amendment intact. Walking all 16 sentinels (§13.1-§13.16) against the 15 PLAN.md A-bullets:

| Sentinel | A-bullet wired |
|---|---|
| §13.1 (§6.2 + 3-tier) | A1 |
| §13.2 (§6.8) | A5 |
| §13.3 (§6.9 ta-inspired) | A6 |
| §13.4 (§6.10 token-cascade) | A7 |
| §13.5 (NEVER USE ta DIRECTLY) | A4 |
| §13.6 (12 MVP languages) | A3 |
| §13.7 (LSP-required-from-day-one) | A2 |
| §13.8 (SQLite explicitly NOT used) | A11 |
| §13.9 (parent's content INCLUDES) | A1 |
| §13.10 (token_floor / in_code_prose / per_kind) | A8 |
| §13.11 (mage check exits 0) | A12 |
| **§13.12 (## 6. Polyglot tree-sitter ingestion preserved)** | **NONE** |
| §13.13 (no deletions per git diff) | A13 |
| §13.14 (no v2 framing) | A14 |
| §13.15 (kindregistry) | A1 |
| §13.16 (split_exhausted) | A7 |

**§13.12 is orphaned.** No A-bullet invokes it. A13 covers sub-heading deletions via the `git diff` sentinel (§13.13), but the main `## 6` header is a separate sentinel — and the absence-of-A-bullet means a build-QA reviewer following the A-list mechanically would not run §13.12.

**Quoted current SPEC.md line 532**:

> ## 6. Polyglot tree-sitter ingestion

The header exists today. A builder amending §6.2/§6.5/§6.6 and inserting §6.8/§6.9/§6.10 could inadvertently rename the main `## 6` header (e.g. "## 6. Polyglot ingestion + LSP" to reflect the new §6.8 scope) — that would not be caught by any A-bullet, since A13 + §13.13 only catches DELETED headings, not RENAMED ones. (The git-diff line for a rename would be `-## 6. Polyglot tree-sitter ingestion` followed by `+## 6. Polyglot ingestion + LSP` — §13.13 catches the `-` line, but A13's A-bullet wording specifically says "no `##` or `###` heading lines are removed," not "no `##` or `###` heading lines are renamed.")

**Canonical authority side**: SKETCH (the design source) explicitly defines §13.12 as a separate sentinel. PLAN.md must inherit it.

**Mitigation.** Add a sentinel-invocation to an existing A-bullet OR add a new A-bullet:

- Option A (minimal): extend A13 to invoke BOTH §13.13 AND §13.12: "no SPEC §6 sub-headings deleted (§13.13), AND the main `## 6. Polyglot tree-sitter ingestion` header survives intact (§13.12)."
- Option B (cleaner): add A16 covering §13.12 explicitly.

Option A is preferred — A13 is already the "tree-shape" bullet, and §13.12 is the same axis (heading preservation).

**Severity**: LOW. The sentinel exists in the SKETCH; the gap is in PLAN.md routing.

---

### C2 — CONFIRMED — A15 third clause ("forward-references to 5.2 / 5.5") is not mechanically checkable

**Attack** (per prompt 12, A15 cross-section coherence verifiability).

**Failure case.** A15 reads verbatim:

> 5.1.1.A15 — Cross-section coherence: no orphaned references; §1.1.11/12/13 match pre-reserved slots. The new §1.1.X numbers (§1.1.11, §1.1.12, §1.1.13) match the pre-reserved slot table in DROP_5 container PLAN.md (§1.1.11 → LSP-required, §1.1.12 → distribution-bundles-LSPs, §1.1.13 → no-SQLite). Cross-references from §6.2 / §6.9 / §6.10 to §6.6 (never-use-ta-directly) are present and not orphaned. **Forward-references to 5.2 (tuple keypath syntax) and 5.5 (config storage layer) in §1.2.4 prose are scoped as forward-references, not stale pointers.** Sources: SKETCH §14.11.

The first two clauses are mechanically checkable:

1. "§1.1.11/12/13 match pre-reserved slots" → grep SPEC.md + cross-check vs DROP_5 PLAN.md slot table.
2. "Cross-references from §6.2 / §6.9 / §6.10 to §6.6 ... are present and not orphaned" → grep SPEC.md for `§6.6` mentions; verify each appears alongside a §6.2/§6.9/§6.10 anchor.

The third clause is NOT mechanically checkable:

3. "Forward-references to 5.2 (tuple keypath syntax) and 5.5 (config storage layer) in §1.2.4 prose are scoped as forward-references, not stale pointers."

Problem: SPEC.md does not mention "5.2" or "5.5" as identifiers. Sub-drop IDs are workflow-layer constructs (drop-directory names), NOT SPEC-text constructs. A SPEC.md reader has no concept of "5.2 = tuple keypath syntax" — the SPEC speaks in §-numbers, not drop-numbers. So a "forward-reference to 5.2" in SPEC text is either:

- A literal string "5.2" in §1.2.4 prose → which would be a stale pointer immediately (a SPEC reader has no anchor).
- A reference to "§3.1.3" (the eventual home of tuple syntax per DROP_5 PLAN.md sub-drop 5.2 row) → in which case the A-bullet should say "Forward-references to §3.1.3 (tuple keypath syntax, landing in 5.2) and §3.1.X (config storage, landing in 5.5)" — i.e. the SPEC anchors are SECTIONS, not sub-drops.

The SKETCH §10 itself uses "5.2" / "5.5" as drop-IDs in SKETCH prose, but the actual SPEC text it proposes ("Cross-sub-drop scope fence: 5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer") — if that prose lands verbatim in SPEC, it would be the first SPEC text to reference workflow drops by ID. That's a category leak from workflow into the SPEC artifact.

**Quoted SKETCH §10 line 134**:

> 5.1 declares the rules; 5.2 declares how the rules are surfaced as tuple sub-axes; 5.5 declares where the values are stored (config cascade).

If this prose lands verbatim in SPEC §1.2.4, a SPEC reader (planner, builder, dev, future contributor) hits "5.2 declares how the rules are surfaced as tuple sub-axes" with no anchor for "5.2". The SPEC artifact does not declare a drop schema.

**Canonical authority side**: SKETCH §10 line 134 is internal-to-SKETCH framing ("Cross-sub-drop scope fence"). The phrasing was intended for SKETCH readers (planner, builder, dev) — not for landing verbatim in SPEC. A15 inherits the SKETCH phrasing without clarifying which side of the fence the SPEC text lives on.

**Mitigation.** A15 third clause needs rewriting to be mechanically checkable AND to clarify what lands in SPEC:

- Option A (mechanical): "Forward-references to future SPEC sections (§3.1.3 tuple syntax, §3.1.X config storage) in §1.2.4 prose are scoped as `(deferred to subsequent SPEC-revision drops)` — NOT as drop-ID strings like `5.2` or `5.5`. Sentinel: `grep -E '5\.[0-9]+' SPEC.md` in the lines added by this droplet returns ZERO matches (drop-IDs do not appear in SPEC artifact text)."
- Option B (drop the clause): if the planner/dev decide the SPEC text should NOT carry forward-references at all (since 5.2/5.5 SPEC sections don't exist yet, the SPEC text would just say "future axis" or omit the forward reference), then A15 should drop the third clause entirely.

Option A is preferred — it preserves the SKETCH §10 intent (cross-sub-drop fence is real) while making the SPEC artifact internally self-consistent (SPEC speaks in §-numbers).

**Severity**: MEDIUM. A SPEC artifact that imports workflow-layer identifiers (drop IDs) is a category leak with downstream cost — every future SPEC reader has to navigate workflow context. Build-QA review of A15 is also ill-defined because the third clause has no executable check.

---

### C3 — CONFIRMED — A1 hierarchical-kind-resolution declaration accepts prose-only; SKETCH §3's MVP is-a table is not required to land

**Attack** (per prompt 13).

**Failure case.** A1 reads in part:

> Kind-hierarchy resolution declared (Method is-a Function, etc.).

The "etc." defers enumeration. A1 does not require the SPEC text to commit any specific is-a relationships beyond one example. SKETCH §3 line 53 enumerates three MVP relationships:

> kinds form an is-a hierarchy (`Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`). Kind queries (`kinds_allow=[Function]`) resolve to include all is-a-Function kinds.

A builder satisfying A1 with the literal SPEC text "Kinds form an is-a hierarchy (e.g. `Method is-a Function`)" technically passes the A1 mechanical check — but loses the `MatchArm is-a Pattern` and `Trait is-a Abstraction` relationships the SKETCH explicitly named as MVP examples. Without those, cross-language queries (`kinds_allow=[Pattern]` should return Rust MatchArms; `kinds_allow=[Abstraction]` should return Rust Traits) lose their semantic anchor in SPEC.

Quoted A1:

> Kind-hierarchy resolution declared (Method is-a Function, etc.). §3.5 kind-registry clause present...

The "etc." is the gap. SKETCH §3 was specific; A1 generalizes the specificity away.

**Canonical authority side**: SKETCH §3 lists three MVP is-a relationships. PLAN.md A1 generalizes via "etc." — the planner translation lost a specific commitment the SKETCH made.

**Mitigation.** A1 should require the SPEC text to enumerate at minimum the three SKETCH §3 MVP relationships:

> Kind-hierarchy resolution declared with at minimum the three SKETCH §3 MVP relationships: `Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`. Sentinel: `grep -E '(Method.{0,10}is-a.{0,10}Function|MatchArm.{0,10}is-a.{0,10}Pattern|Trait.{0,10}is-a.{0,10}Abstraction)' SPEC.md` returns ≥3 distinct matches.

This makes the kind-hierarchy declaration mechanically checkable.

**Severity**: LOW. The downstream impact is modest — DROP_13 (kind-registry implementation per SKETCH §14.16) can add the missing relationships when it scaffolds. But the SPEC text should commit the MVP at 5.1.

---

### C4 — CONFIRMED — §1.1.X slot reservation lacks build-time recheck sentinel against silent SPEC drift

**Attack** (per prompt 6, §1.1.X numbering collision risk).

**Failure case.** PLAN.md A9/A10/A11 land invariants at §1.1.11/12/13 per the DROP_5 container PLAN.md slot reservation. PLAN.md Notes line 75 confirms slot availability via direct read at plan-time:

> §1.1.11/12/13 slot availability confirmed. Direct read of SPEC.md §1.1 (lines 15-27 in the file): §1.1.1 through §1.1.10 are enumerated; §1.2 starts on the next line.

Verified via direct read — SPEC.md lines 15-26 contain §1.1.1-§1.1.10, line 28 begins `### 1.2 Soft invariants`. Slot reservation is correct **at plan-time**.

But: between plan-time (R1 PLAN.md authoring) and build-time (Phase 4 builder spawn), SPEC.md could grow new §1.1.X clauses in parallel work — e.g. a hot-fix drop landing §1.1.11 for an unrelated invariant. The cascade rule serializes 5.4 + 5.5 after 5.1 via `_BLOCKERS.toml` chain (per DROP_5 container PLAN.md), but parallel unrelated drops (not blocked by 5.1) could touch §1.1.X.

A15 says "§1.1.11/12/13 match pre-reserved slots" — this is verifiable at **build-QA-time**, not at **build-time**. A builder writing the SPEC delta in Phase 4 doesn't have a mechanical guard against opening SPEC.md, finding §1.1.11 already exists from a parallel drop, and silently bumping to §1.1.14/15/16 (or worse, overwriting the existing §1.1.11). The build-QA falsification round would catch the bump via A15 cross-check against DROP_5 PLAN.md, but that's a round-trip.

**Quoted PLAN.md Notes lines 75-76**:

> §1.1.11/12/13 slot availability confirmed. Direct read of SPEC.md §1.1 (lines 15-27 in the file)...

The confirmation is plan-time only. No build-time recheck obligation is stated in A9/A10/A11 or in the Notes section.

**Canonical authority side**: SKETCH §14.11 LOCKED slot pre-reservation at the DROP_5 container level. The SKETCH expects sub-drop planners to "re-verify §1.1.X next-available numbers at Phase 1 start via grep on current SPEC.md" (per SKETCH-QA R1 finding F5 mitigation). The "Phase 1 start" obligation lands in PLAN.md correctly; the **builder Phase 4 start** obligation is unstated.

**Mitigation.** Add a builder-Phase-4-start obligation to A9/A10/A11 (or to PLAN.md Notes):

> Builder verifies at Phase 4 start (before writing any §1.1.X SPEC text): `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` returns exactly 10 lines (§1.1.1 through §1.1.10). If the count is >10, halt and route to orchestrator — a parallel drop has consumed §1.1.X slots; the DROP_5 container PLAN.md slot reservation must be updated before this droplet proceeds.

This converts the plan-time slot reservation into a build-time guard.

**Severity**: LOW. The DROP_5 sub-drop chain is sequential (5.1 → 5.2 → ... → 5.6), and 5.1 is the first sub-drop, so the parallel-drop-collision risk is low in practice. But the guard is one grep — cheap to add, and protects against the silent-bump failure mode.

---

## REFUTED attacks

### R1 — REFUTED — Single-droplet decomposition sacrifices QA-failure-locality

**Attempted attack** (prompts 1 + 11).

**Refutation.** SKETCH §14.1 explicitly weighed the trade-off and locked single-droplet with dev sign-off across R1/R2/R3:

> §14.1 Single droplet — LOCKED: one SPEC.md diff in one builder pass... Trade-off acknowledged (C11): multi-droplet would add QA-failure-locality (a regression in one section localizes to one droplet). Mitigated here by build-QA falsification's mandatory section-by-section walk of the SPEC diff — a regression in §6.2 doesn't go undetected just because §6.9 also changed in the same droplet. Single droplet retained for SKETCH simplicity; if build-QA finds the trade-off was wrong, R2 builder can split.

The SKETCH names the alternative, names the trade-off cost, names the mitigation (section-by-section walk), and commits to single-droplet with R2-builder-split as the escape hatch if build-QA finds the trade-off was wrong. PLAN.md inherits this LOCK at line 76:

> Single-droplet design per SKETCH §12.1. The entire 5.1 scope is one SPEC.md diff. Builder writes all amendments in one pass. Build-QA falsification verifies section by section (SKETCH §14.1 trade-off: multi-droplet would add QA-failure-locality; mitigated by build-QA falsification's mandatory section-by-section walk).

No counterexample constructed against the LOCK — the trade-off has been weighed and the escape hatch is real. A genuine falsification would need to show build-QA's section-by-section walk **cannot** localize a regression — but the 16 sentinels (§13.1-§13.16) all target specific SPEC sections, so a regression in §6.2 fires a §6.2-specific sentinel without false positives from other sections.

---

### R2 — REFUTED — Missing acceptance criteria for SKETCH §14.4b / §14.11 / §3.5

**Attempted attack** (prompt 2).

**Refutation.** Walking each:

- **§14.4b tier-2-skip-summary**: A8 explicitly includes "(d) tier-2 always-skip-summary regardless of token count (concept-tag inheritance from parent; per §14.4b lock)" — present.
- **§14.11 §1.1.X slot pre-reservation**: A15 covers "§1.1.11/12/13 match pre-reserved slots" + DROP_5 PLAN.md slot table cross-check — present.
- **§3.5 kind-registry**: A1 covers "§3.5 kind-registry clause present: `internal/core/kindregistry/` package named, adapter `init()` registration contract stated, `kindregistry.IsA()` queryability stated (sentinel §13.15)" — present.

All three SKETCH decisions are covered by at least one A-bullet. No counterexample constructed.

(C3 above is a SUB-case of A1's hierarchical-kind-resolution clause — A1 covers the declaration broadly but doesn't pin the MVP relationships specifically. That's a refinement, not a missing-criterion finding.)

---

### R3 — REFUTED — Cross-section dependency between A1 / A2 / A8

**Attempted attack** (prompt 5).

**Refutation.** A1 amends §6.2 + adds §3.5 kind-registry; A2 amends §6.1 + references §3.5; A8 amends §1.2.4 + references content-duplication from §6.2. The attack proposed `blocked_by` edges or explicit dependencies between A-bullets.

But: PLAN.md decomposes 5.1 into a **single droplet** (5.1.1) containing all 15 A-bullets. The builder writes the entire SPEC diff in one pass. Within a single droplet, there are no `blocked_by` edges between A-bullets — they all land atomically. A1 / A2 / A8 are not separate droplets, so the cross-section dependency doesn't manifest as a coordination problem.

If multi-droplet decomposition were chosen (refuted in R1), then yes, A1 → A2 → A8 would need explicit ordering. But the single-droplet LOCK absorbs the dependency naturally.

No counterexample constructed.

---

### R4 — REFUTED — Cross-sub-drop scope leakage on `summary_policy.*` keypaths

**Attempted attack** (prompt 7).

**Refutation.** SKETCH §10 line 134 establishes the cross-sub-drop fence explicitly:

> 5.1 declares the rules; 5.2 declares how the rules are surfaced as tuple sub-axes; 5.5 declares where the values are stored (config cascade). Cross-sub-drop scope fence: 5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer.

A8 inherits this fence with explicit cross-refs:

> Cross-refs noted: tuple keypath syntax → 5.2; storage layer → 5.5.

The literal tokens `summary_policy.token_floor` / `.in_code_prose` / `.per_kind` appear in A8 (and in sentinel §13.10 as the grep target). These are the **rule NAMES**, not the **storage keypaths**. The SKETCH deliberately uses the same string for both because the rule name IS the eventual TOML keypath — but the SPEC text at 5.1 declares the rules, not the TOML schema. 5.5 ships the TOML schema.

This was the C3-R1 absorption from SKETCH-QA R1. SKETCH R2 added the cross-ref fence explicitly. PLAN.md inherits it cleanly via A8's cross-refs noted clause.

(C2 above flags the OTHER direction — A15 third clause uses drop-IDs in SPEC text — which is a different issue. R4 here is specifically about whether `summary_policy.*` keypaths leak 5.5 scope into 5.1's SPEC text; the answer is no, the SKETCH fences it.)

No counterexample constructed.

---

### R5 — REFUTED — Deferred items (§14.13/14/15/16) leakage into A-bullets

**Attempted attack** (prompt 8).

**Refutation.** Walking each:

- **§14.13 hylla-project.md SQLite hedge cleanup**: PLAN.md Notes line 78 explicitly says "DONE in hylla-planning repo during R3 (SKETCH §14.13). No action in this droplet." Not in any A-bullet.
- **§14.14 LSP Tier-A bundle manifest**: A5 explicitly says "rust-analyzer and clangd subject to per-arch distribution-size budget" — declaring the framework, not committing membership. PLAN.md Notes line 79 says "deferred to LSP-shipping rebuild drop (SKETCH §14.14)." Not in any A-bullet.
- **§14.15 ta-import sentinel**: PLAN.md Notes line 80 says "deferred to first language-adapter drop (SKETCH §14.15). Discipline LOCK recorded in §6.6 SPEC text; sentinel enforcement arrives with first import-bearing drop." A4 covers the DISCIPLINE prose (sentinel §13.5 `grep -E 'NEVER USE ta DIRECTLY'`) but does NOT require an import-grep sentinel — correctly scoped.
- **§14.16 kind-registry Go package implementation**: PLAN.md Notes line 81 says "deferred to DROP_13 (first kind-emitting drop per SKETCH §14.16). 5.1 declares the registry's existence and contract in SPEC text only; no Go code in this drop." A1 covers SPEC-text declaration of the registry; no A-bullet asks for Go code. Correctly scoped.

All four deferrals are correctly fenced out of A-bullets. No counterexample constructed.

---

### R6 — REFUTED — Build-QA verifiability gap on A1-A14

**Attempted attack** (prompt 9).

**Refutation.** Walking each A-bullet:

- A1 → §13.1 + §13.9 + §13.15 (mechanical); plus direct SPEC read for content-duplication + kind-hierarchy prose presence.
- A2 → §13.7 (mechanical).
- A3 → §13.6 (mechanical).
- A4 → §13.5 (mechanical).
- A5 → §13.2 (mechanical).
- A6 → §13.3 (mechanical).
- A7 → §13.4 + §13.16 (mechanical).
- A8 → §13.10 (mechanical).
- A9/A10/A11 → §13.7 + §13.8 + direct SPEC read for §1.1.X invariant presence (mechanical).
- A12 → `mage check` exits 0 (mechanical).
- A13 → §13.13 (mechanical).
- A14 → existing audit allow-list (mechanical).

All 14 are either grep sentinel OR mage target OR direct SPEC read with crisp criteria. The single semi-vague bullet is A15 (covered by C2 above).

No counterexample constructed for A1-A14.

---

### R7 — REFUTED — Notes section accuracy (§1.1.10 last existing invariant)

**Attempted attack** (prompt 10).

**Refutation.** Direct read of SPEC.md verified at lines 15-26: §1.1.1 through §1.1.10 are enumerated in order; line 28 begins `### 1.2 Soft invariants`. PLAN.md Notes line 75 claim matches exactly. No counterexample.

---

## EXHAUSTED attacks (attempted, no counterexample constructed)

### E1 — EXHAUSTED — Multi-droplet alternative cost-benefit

**Attempted attack** (prompt 11): construct a concrete scenario where multi-droplet decomposition would have lower expected cost than single-droplet.

**Exhaustion.** SKETCH §14.1 acknowledges the QA-failure-locality cost of single-droplet and names the build-QA section-by-section walk as the mitigation. To CONSTRUCT a counterexample, I would need either:

1. A concrete builder-error pattern that the section-by-section walk would miss → I could not construct one. The 16 sentinels cover §6.2 / §6.5 / §6.6 / §6.8 / §6.9 / §6.10 / §1.2.4 / §1.1 distinctly; a regression in one fires a section-scoped sentinel without false positives from others.
2. A cost-curve argument that multi-droplet's plan + coordinate overhead is lower than single-droplet's QA-rollback overhead → I could not construct one. Multi-droplet on a single file (SPEC.md) doesn't parallelize (the file serializer is the same), so the parallel-builder argument doesn't apply.

The SKETCH §14.1 escape hatch ("if build-QA finds the trade-off was wrong, R2 builder can split") is the right deferred-decision strategy. No CONFIRMED counterexample.

(Risk-flagged via R1 refutation — the trade-off was weighed and locked with dev sign-off; falsification cannot promote it to CONFIRMED without concrete builder-error evidence.)

---

### E2 — EXHAUSTED — Hierarchical kind resolution grammar / table specification

**Attempted attack** (prompt 13, sub-attack of C3): construct a case where prose-only kind-hierarchy declaration is insufficient and a formal grammar/table is required at 5.1.

**Exhaustion.** SKETCH §3 + §14.16 defer kind-registry IMPLEMENTATION to DROP_13. The SPEC text at 5.1 declares the registry's existence + contract; the actual is-a relationship table lives in Go code (registered at adapter `init()` time) plus a queryable function (`kindregistry.IsA`). A formal SPEC-level grammar would either:

1. Duplicate the Go code (SPEC ↔ Go drift risk).
2. Commit a specific is-a table that constrains future adapters before they exist.

Both alternatives have higher cost than prose-only declaration + DROP_13 implementation. C3 above is the right refinement (commit the SKETCH §3 MVP three relationships in SPEC prose) — anything beyond that overspecifies the 5.1 scope.

No CONFIRMED counterexample beyond C3.

---

## Per-attack-axis summary table

| Prompt | Attack axis | Verdict | Counterexample ID |
|---|---|---|---|
| 1 | Single-droplet decomposition | REFUTED | — (R1) |
| 2 | Missing acceptance criteria (§14.4b / §14.11 / §3.5) | REFUTED | — (R2) |
| 3 | Sentinel coverage | **CONFIRMED** | C1 (§13.12 orphaned) |
| 4 | Acceptance bullet vagueness | partially CONFIRMED | C3 (A1 is-a "etc.") |
| 5 | Cross-section dependency A1/A2/A8 | REFUTED | — (R3) |
| 6 | §1.1.X numbering collision risk | **CONFIRMED** | C4 (no build-time recheck) |
| 7 | Cross-sub-drop scope leakage on `summary_policy.*` | REFUTED | — (R4) |
| 8 | Deferred items (§14.13/14/15/16) leakage | REFUTED | — (R5) |
| 9 | Build-QA verifiability A1-A14 | REFUTED | — (R6) |
| 10 | Notes section accuracy (§1.1.10) | REFUTED | — (R7) |
| 11 | Multi-droplet alternative | EXHAUSTED | — (E1) |
| 12 | A15 cross-section coherence verifiability | **CONFIRMED** | C2 (forward-refs hand-wavy) |
| 13 | Hierarchical kind resolution prose vs grammar | partially CONFIRMED via C3; EXHAUSTED beyond | — (E2) |

---

## Top counterexamples (severity-ordered)

- **C2** (medium): A15 third clause is not mechanically checkable and risks landing workflow-layer drop-IDs (5.2/5.5) in SPEC artifact text. Rewrite to use SPEC §-anchors or drop the clause.
- **C1** (low): Sentinel §13.12 (`## 6. Polyglot tree-sitter ingestion` header preserved) is orphaned from the A-bullet set. Extend A13 to invoke both §13.13 and §13.12, OR add A16.
- **C3** (low): A1 accepts prose-only kind-hierarchy declaration via "etc."; SKETCH §3 named three MVP is-a relationships that should land in SPEC text explicitly. Tighten A1 to require all three plus a sentinel.
- **C4** (low): No build-time recheck obligation against silent SPEC drift between plan-time (PLAN.md authoring) and build-time (Phase 4 spawn). Add a one-grep guard to A9/A10/A11 or PLAN.md Notes.

---

## Unknowns

- **U1**: Whether the dev considers "5.2" / "5.5" drop-IDs landing in SPEC text acceptable or a category violation. C2 mitigation Option A (rewrite to use §-anchors) is the safer default; dev confirmation routes the choice. Surfaces in the orchestrator-facing response for dev sign-off.
- **U2**: Whether C3's tightening (require all three SKETCH §3 MVP is-a relationships in SPEC) is in 5.1 scope or should be deferred to DROP_13's kind-registry scaffold. SKETCH §14.16 defers IMPLEMENTATION to DROP_13; the SPEC TEXT at 5.1 is the right home for the prose declaration, so C3 mitigation is in-scope — but the planner / dev can confirm.

---

## Hylla Feedback

N/A — this review touched non-Go files only (PLAN.md, SKETCH.md, SKETCH-QA proof + falsification markdown, DROP_5 PLAN.md, project-root PLAN.md, SPEC.md, WORKFLOW.md, CLAUDE.md, POLYGLOT_GDD_DESIGN_NOTES.md). Hylla is Go-only today; the review needed no Hylla MCP queries. No fallback misses to record.

---

## TL;DR

- **T1** Verdict: pass-with-mitigations. 4 CONFIRMED (C1 low / C2 medium / C3 low / C4 low), 7 REFUTED, 2 EXHAUSTED.
- **T2** C2 is the load-bearing finding — A15 third clause leaks workflow drop-IDs into SPEC artifact text and isn't mechanically checkable. Medium severity; one-clause rewrite.
- **T3** C1 + C3 + C4 are low-sev one-line fixes — orphaned sentinel §13.12, "etc." gap on A1's is-a relationships, missing build-time §1.1.X recheck.
- **T4** Single-droplet decomposition, cross-sub-drop fences, deferred items, and Notes-section accuracy all REFUTED via the SKETCH R3 locks + dev sign-off chain.
- **T5** Hylla Feedback: N/A — markdown-only review.
