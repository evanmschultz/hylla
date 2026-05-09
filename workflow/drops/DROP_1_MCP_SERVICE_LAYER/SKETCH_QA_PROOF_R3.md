# Drop 1 — SKETCH QA Proof — Round 3

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (post-QA-round-2 revisions, 2026-05-09)
**Round-2 reference:** SKETCH_QA_PROOF_R2.md (verdict: pass) + SKETCH_QA_FALSIFICATION_R2.md (verdict: fail)

## Summary

Round-2 unmitigated falsification findings B1+B9, B2, B4 were applied as sketch revisions and B7 was recorded as ACCEPTED via dev clarification. Phase A finds B1+B9, B2, and B7 cleanly closed at their primary rewrite sites (§5.1, §6.8 ContextBlock deletion); B4's primary site (§6.7.6) is also cleanly softened to three options. **However**, the round-2 revisions did NOT propagate consistently across the sketch, leaving two cross-section contradictions (Phase C):

- **C1**: §7.2 (Drop 3 sketch) still says "Drop 1 already introduces the type stub" — directly contradicts §5.1's revised framing that Drop 2 (not Drop 1) introduces `core.MCPInstanceConfig`. This is an orphan reference left by the B1+B9 fix at §5.1.
- **C2**: §6.8 ContextBlocks (line 231 — "constraint (high)") still pushes "the planner SHOULD prefer one sub-drop per new service package per §6.7.6 mandate" — directly contradicts §6.7.6's softened "the cut is the planner's call" with three options α/β/γ. The B4 fix at §6.7.6 was not propagated to §6.8.

Both are surgical 1-3 line edits but they ARE current contradictions in the sketch text — a planner subagent reading §6.8 will get instructions inconsistent with §6.7.6, and a reader of §7.2 will get a Drop 1 / Drop 2 type-introduction story inconsistent with §5.1. Phase B (PLAN.md package count) is clean. Phase D (memory rules + adjacent work) is clean.

Verdict **fail** because Phase C is non-empty with two major-equivalent inconsistencies.

## Phase A — Round-2 falsification finding closure

| Finding (round 2) | Severity | Status | Sketch reference (round 3 verification) |
|---|---|---|---|
| B1 + B9 (`MCPInstanceConfig` smuggling) | major (paired) | **Closed at primary site** (§5.1 rewritten; §6.8 ContextBlock deleted). See **C1** below — orphan reference at §7.2 line 255 not propagated. | §5.1 line 132 reads: "**Drop 1 introduces NO new types and NO new axes** — pure refactor. The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig` and its validation entry point alongside the first axis it represents. Drops 3–4 extend the type with their respective fields + add their join rules." This cleanly removes the round-2 smuggling. §6.8 ContextBlocks (lines 227-237): no `MCPInstanceConfig` ContextBlock — the round-2 ContextBlock about "validation entry point" is genuinely deleted. §6.1 line 140 "Pure refactor. No behavior change." aligned. **Internally consistent at the rewrite sites.** Orphan reference issue is in Phase C. |
| B2 (Shadow × Tool list join rule) | major | **Closed** | §5.1 line 129 adds the 5th bullet: "**Shadow × Tool list**: `--allow-tools=hylla.shadow.*` requires shadow context (`--shadow-source=` + `--shadow-target=` or equivalent profile-file fields). Without shadow config, shadow tools have no source/target to operate on — fail-loud. Symmetric inverse: `--shadow-source=...` declared with NO `hylla.shadow.*` tool allowed is a dead config (shadow context with no tool to use it) — also fail-loud." Both directions stated; fail-loud direction explicit; concrete CLI-flag syntax. Well-formed. The 5-rule list at §5.1 is now: capability×tool list (mutation), capability×tool list (ingest), shadow×capability (auto-copy), shadow×tool list (this rule), scope×tool list (bound-param compatibility). |
| B4 (sub-drop cut) | major | **Closed at primary site** (§6.7.6). See **C2** below — §6.8 ContextBlocks not propagated; still pushes option α as the preferred cut. | §6.7.6 lines 216-220 now lists three options: (α) by service package — 7 sub-drops, low parallelism due to shared `mcp_tools.go`; (β) by source file — 5 sub-drops, higher parallelism; (γ) two-phase — Phase 1 parallel skeletons + Phase 2 serialized rewiring. Each option has a distinct trade-off (parallelism vs. domain-boundary clarity vs. sequencing). Line 220: "The planner determines the optimal cut at Phase 1.2 given the shared-file serialization constraint per §6.7.9 + the cascade design's 'depth driven by domain, not constant' rule." Mandate language preserved ("Sub-drop decomposition is MANDATORY") at line 216 — the cascade-design §5.3 mandate survives, only the specific cut is softened. §6.8 line 232 (decision-block) still cites §5.3 mandate via §6.7.6 reference: "reference (normal): `AGENT_CASCADE_DESIGN.md` §2 — droplet sizing; §2.2 — droplets-share-package serialization; §5.3 — sub-drop decomposition mandate." The mandate-preservation property holds. |
| B7 (DROP_2 branching) | major | **ACCEPTED via dev clarification** | Recorded in `SKETCH_QA_FALSIFICATION_R2.md` lines 90-104 as Unmitigated, then dev clarified DROP_2 is independent. Sketch makes no DROP_2 branching claim that conflicts: §7.2 sketches "Drop 3" (Hylla's internal Drop-2 — confusingly numbered, but it's the next sketch-arc drop, not the project-`PLAN.md` DROP_2 row); §11 references `github.com/evanmschultz/hylla@main`; §1 / §11 / §6.1 do not state which git branch Drop 1's refactor lands on, but no claim contradicts dev's "DROP_2 is independent" resolution. The sketch's silence on the branch is non-load-bearing now that B7 is ACCEPTED. Drop 1 lands on `main`; project `PLAN.md` DROP_2 (Hylla SPEC.md) is independent — no cross-drop dependency claim in the SKETCH. **Clean.** |

## Phase B — Round-2 proof advisory closure

| Advisory | Status | Verification |
|---|---|---|
| 5.1 (PLAN.md package-count staleness) | **Closed** | Drop's `PLAN.md` line 6 now reads: "**Packages (expected):** new `internal/service/{search,artifact,refs,nav,node,run,ingest}`; touch `internal/cli`". 7 packages enumerated, `dql/` dropped, matches §6.2 / §6.5.1 / §2.5 of the revised SKETCH. The SKETCH and the drop's PLAN.md are now consistent. |

## Phase C — New findings introduced by revisions

The B1+B9 and B4 fixes were applied surgically at their primary rewrite sites (§5.1 and §6.7.6 respectively). However, neither fix was propagated to a downstream section that depended on the prior wording, leaving two textual contradictions.

### C1 — `MCPInstanceConfig` orphan reference at §7.2 contradicts §5.1's revised attribution

- **Severity:** major (load-bearing — the sketch is a planner-input doc; cross-section contradictions seed planner confusion)
- **Sketch target:** §7.2 line 255 reads: "Add `core.MCPInstanceConfig` (transport / allowed-tools / denied-tools / scope / capabilities / shadow). **Drop 1 already introduces the type stub**; Drop 3 fills in scope + capability + shadow fields."
- **Contradiction:** §5.1 line 132 (revised in this round to fix B1+B9) explicitly says: "**Drop 1 introduces NO new types and NO new axes** — pure refactor. The first axis-introducing drop (**Drop 2** — transport + tool list) introduces `core.MCPInstanceConfig`..." The §5.1 attribution is **Drop 2 introduces the type**; the §7.2 attribution is **Drop 1 already introduces the type stub, Drop 3 extends it**. These are mutually inconsistent.
- **Why it matters:** the B1+B9 fix at §5.1 was specifically to stop Drop 1 from smuggling `MCPInstanceConfig`. §7.2's stale wording reasserts the smuggle. A planner subagent reading §7.2 alongside §5.1 will see a contradiction and either pick one (probably §7.2, since it's the more concrete "Drop X does Y" statement) or surface the contradiction back to the orchestrator — either way, B1+B9 is not actually closed across the sketch.
- **Required revision:** §7.2 line 255 — replace "Drop 1 already introduces the type stub; Drop 3 fills in scope + capability + shadow fields." with "Drop 2 introduces the type with transport + tool-list fields per §5.1; Drop 3 fills in scope + capability + shadow fields." (Or whatever attribution matches §5.1's revised framing — pick consistently.)

### C2 — §6.8 ContextBlocks pushes option α; §6.7.6 was softened to leave the cut to the planner

- **Severity:** major (load-bearing — the §6.8 ContextBlocks are exactly the "Specify block" the planner consumes; if §6.8 says "prefer α" but §6.7.6 says "the planner determines the cut," the planner has no clean rule to follow)
- **Sketch target:** §6.8 line 231 (constraint (high)) reads: "droplets touching `internal/cli/mcp_*.go` (the shared schema-and-handler files) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`. **The planner SHOULD prefer one sub-drop per new service package per §6.7.6 mandate**; inside each sub-drop, droplets touching the same `mcp_*.go` file serialize via `blocked_by`. Sibling sub-drops with disjoint `paths` / `packages` may run in parallel."
- **Contradiction:** §6.7.6 line 220 (revised in this round to fix B4) reads: "**The planner determines the optimal cut at Phase 1.2** given the shared-file serialization constraint per §6.7.9 + the cascade design's 'depth driven by domain, not constant' rule. Whatever the cut, sub-drops sharing `internal/cli/mcp_*.go` edits MUST serialize via explicit `blocked_by` per §6.7.9." §6.7.6 lists THREE options (α / β / γ) and explicitly does NOT prefer one over the others — the cut is left to Phase 1.2 planner judgment. §6.8 line 231 still asserts the option-α preference ("one sub-drop per new service package") that B4 was specifically meant to remove from a normative framing.
- **Why it matters:** the B4 attack was that option α serializes 7 sub-drops via shared `mcp_tools.go` edits, costing parallelism for sub-drop bookkeeping. The §6.7.6 fix lists three options and lets the planner choose. §6.8's stale "prefer α" wording revives the exact framing B4 attacked. A planner consuming §6.8 as the "Specify block" will read "prefer α" as a hard preference — defeating the round-2 fix.
- **Required revision:** §6.8 line 231 — replace "The planner SHOULD prefer one sub-drop per new service package per §6.7.6 mandate" with "The planner selects the sub-drop cut per §6.7.6 (options α / β / γ); whatever cut is chosen". The "shared file serialization via `blocked_by`" rule itself is correct and should remain.

### C-clean checks (passed; not findings)

For audit completeness, edge cases I checked and found clean:

1. **§5.1 5-rule list internal consistency**: 5 join rules listed (mutation, ingest, shadow×capability, shadow×tool list, scope×tool list). No duplicates, no contradicting fail-loud directions. Clean.
2. **§6.1 "pure refactor" invariant aligned with §5.1's "no new types"**: §6.1 line 140 ("Pure refactor. No behavior change.") aligns with §5.1 line 132 ("Drop 1 introduces NO new types and NO new axes"). Both invariants now point in the same direction. Clean.
3. **§6.5 ACs match §6.4 surface re-wiring**: §6.4.2 four-role TUI expansion still mapped to §6.5.5a-d ACs and §6.6.9 integration test. No regression. Clean.
4. **§6.7.6 mandate language preserved**: "Sub-drop decomposition is MANDATORY" survived B4's softening — only the specific cut was softened. The B4 fix specifically required preserving the mandate, which it did. Clean (re-verified per round-3 prompt's explicit ask).
5. **§7.2 sketch-arc Drop labelling**: §7.2 is "Drop 2 — stdio transport + tool allowlist" in the SKETCH's internal arc numbering. The sketch's "Drop 2" is NOT the project `PLAN.md`'s DROP_2 row (Hylla SPEC.md). This is confusing labelling but does not introduce a NEW contradiction — the labelling has been the SKETCH's internal numbering since round 1.
6. **No new `MCPInstanceConfig` references introduced beyond §7.2 / §7.3**: searched the full SKETCH for `MCPInstanceConfig` mentions. Found at §4.16 line 106 ("Adding a per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — new flags on `parseMCPArgs` + new `MCPInstanceConfig` field on `mcpServer`"), §5.1 line 132 (revised attribution to Drop 2), §7.2 line 255 (the C1 finding), §7.3 — confirmed no `core.MCPInstanceConfig` mention in §7.3 (Drop 3 sketch already attributes the new graph_edit/shadow tools without restating the type-introducer). §4.16 is in §4 "Hylla-side current state" framing future-tense additions in general (acceptable as research-finding context, not a Drop 1 attribution claim) — clean. The single load-bearing orphan is at §7.2.

## Phase D — Memory-rule + adjacent-work conflicts

- **v2 naming check** (`feedback_no_v2_naming.md`): clean. Visual scan of the full revised SKETCH for "v1" / "v2" / "version 1" / "version 2" / "v 1" / "v 2" patterns finds only:
  - `v0.46.0` — `mark3labs/mcp-go` library semver (lines 86, 130 (round-2 changelog), 234, 247).
  - `dgraph_v25.dql` — DGraph v25 schema file path (DGraph project's own version naming).
  - `version_start` / `version_end` / `version_start/end` — DQL schema predicate names (lines 41, 100, 268).
  - `as_of_version` — proposed query input (line 100).
  - `snapshot_start/end` — DQL schema (line 100).
  - "old version stays intact" / "prior version of every row" — version-row semantics in DQL (lines 41, 100).
  - `_R2` / `Round 2` / "round-2" / "Round-3" — round-suffix per `WORKFLOW.md` naming convention; round numbering, not version numbering.
  None reference Hylla product/project versioning. Library semver, DB-schema predicate names, and round-suffix are out of scope for the rule. **Clean.**
- **Pre-MVP rebuild framing check** (`project_hylla_pre_mvp.md`): clean. §6.1 "Pure refactor. No behavior change" remains a refactor invariant about local test behavior preservation, not a "preserve user-facing parity" claim. §1 frames Hylla as "primitives provider" for orchestrators (Tillsyn first); §10 lists Drops 2-5 work as in-scope-future, not as upgrade-from-shipped. No shipped-product framing introduced. **Clean.**
- **DROP_2 cross-reference check** (project `PLAN.md` row 22): clean per **B7 ACCEPTED**. The SKETCH does not name the git branch Drop 1 lands on, and dev clarified DROP_2 (Hylla SPEC.md) is independent. No SKETCH claim contradicts that. The sketch's silence on the branch is non-load-bearing. **Clean.**

## Hylla Feedback

None. Round 3 was a verification pass over the revised SKETCH.md against round-2 QA findings, the project PLAN.md, the cascade design doc, and memory rules. All evidence-gathering used direct `Read` on the revised SKETCH, the round-2 QA files, the drop's PLAN.md, and the project `PLAN.md`. The SKETCH is an MD file (not Go code), so `hylla_search` is N/A — Hylla's Go-only index doesn't cover MD content per `CLAUDE.md` § "Code Understanding Rules" rule 3. No Hylla queries were issued; no fallbacks were forced. **N/A — round was MD-only, no Go code under review.**
