# Drop 1 — SKETCH QA Proof — Round 4

**Verdict:** pass
**Reviewed sketch:** SKETCH.md (post-QA-round-3 revisions, 2026-05-09)
**Round-3 reference:** SKETCH_QA_PROOF_R3.md (verdict: fail) + SKETCH_QA_FALSIFICATION_R3.md (verdict: fail)

## Summary

Round-3 produced two Unmitigated falsification findings (C1: `MCPInstanceConfig` orphan reference at §7.2 line 255 contradicting §5.1; C2: B7 dev resolution recorded only in changelog/QA file, not propagated into sketch body), one Mitigated finding (C3: §5.1 rule-list asymmetry), one Mitigated/clarified finding (C5: §4.16 forward-looking research framing), and one Accepted finding (C4: §6.7.6 three-option list). Round 3's proof verdict was also fail because Phase C had non-empty cross-section contradictions.

The post-round-3 revision applied four surgical fixes:
- C1: §7.2 line 266 (now line 266 in revised sketch) rewritten to attribute type intro to Drop 2 with explicit "Drop 1 introduces NO new types" closer.
- C2: new §2.6 "Drop 1 lands on the current branch. DROP_2 ... is independent of Drop 1" lock, mirroring the A4 precedent at §2.5.
- C3: §5.1 lead-in line 135 — "All rules below are bidirectional ... the same logic applies to every rule."
- C5: §4.16 line 117 reframed as "introduced in Drop 2 per §5.1, extended in Drops 3-4" with explicit Drop 1 closer.
- C4: accepted, §6.7.6 α/β/γ options preserved with planner autonomy intact.

Phase A finds all four required revisions cleanly Closed and the C4 acceptance intact. Phase B finds round-1 + round-2 closures still hold. Phase C (attack on the round-3 revisions themselves) is empty — §2.6 doesn't conflict with §2.5; §5.1's bidirectional lead-in is consistent with each rule's wording; §4.16's narrowed "Drop 1 introduces NO new config types" is a clean specialization of §5.1's general "NO new types"; §7.2's reattribution aligns with §5.1. Phase D (memory rules + adjacent work) is clean — no v2 naming, pre-MVP framing intact, DROP_2 cross-reference matches project `PLAN.md` row 22.

Verdict **pass** because all Phase A entries are Closed (or Accepted-and-intact), Phase B holds, Phase C is empty, and Phase D shows no memory-rule violations.

## Phase A — Round-3 finding closure

| Finding (round 3) | Severity | Status | Sketch reference |
|---|---|---|---|
| C1 (MCPInstanceConfig leak in §7.2 contradicts §5.1) | major (paired with proof's C1) | **Closed** | §7.2 line 266: "Extend `core.MCPInstanceConfig` with scope + capability + shadow fields. Drop 2 introduces the type with transport + tool-list fields (per §5.1); Drop 3 extends; Drop 4 adds shadow-mutation fields. **Drop 1 introduces NO new types.**" Cleanly attributes the type intro to Drop 2 (matching §5.1 line 143's "The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig`"), with an explicit Drop 1 closer that hardens the invariant against future drift. The "Drop 1 already introduces the type stub" clause from round 3's reading is fully removed. Cross-checked: `MCPInstanceConfig` appears at §4.16 line 117 (now reframed — see C5), §5.1 line 143 (Drop 2 attribution), §7.2 line 266 (this fix). No fourth occurrence in §6, §8, §9, §10, §11. The leak is closed at every site. |
| C2 (B7 propagation gap; branch policy not in sketch body) | major | **Closed** | New §2.6 (lines 71-72): "**Drop 1 lands on the current branch.** DROP_2 (per project `PLAN.md` — 'Hylla SPEC.md, foundational specification for the rebuild on a new branch') is independent of Drop 1 and tracked separately. Drop 1's service-layer extraction stands alone on the current branch; the rebuild branch is DROP_2's territory. Per the A4 precedent established in §2.5, load-bearing branch policy goes in the sketch body — not in changelogs or QA artifacts — so a planner subagent reading `SKETCH.md` standalone has full branching context." This mirrors the A4 fix pattern that round-3 falsification specifically called for: lock the design fact in sketch body, cite the precedent. Branch policy now lives in the design source, not just the changelog/QA-file. Cross-checked §1, §2 (other subsections), §3, §11 — no contradicting branch claim. |
| C3 (§5.1 rule-list asymmetry) | minor (Mitigated → tightened) | **Closed** | §5.1 line 135 lead-in: "**All rules below are bidirectional** — a config tuple violates the rule whichever side is missing. The explicit 'symmetric inverse' phrasing on rule 4 (Shadow × Tool list) is illustrative; the same logic applies to every rule." This is the round-3-falsification-recommended path (collapse the inverse pattern across all 5 rules with a single lead-in rather than re-listing). Cross-checked rule wording: rule 1 ("Capability × Tool list" mutation), rule 2 (ingest), rule 3 ("Shadow × Capability" auto-copy), rule 4 (shadow tools w/ explicit symmetric inverse), rule 5 ("Scope × Tool list" bound-param compat) — each rule still phrased in one direction in the bullet, with the lead-in covering the inverse for all 5. No rule's wording contradicts the bidirectional framing. |
| C5 (§4.16 forward-looking) | minor (Mitigated → clarified) | **Closed** | §4.16 line 117: "The future per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — **introduced in Drop 2 per §5.1, extended in Drops 3-4** — via new flags on `parseMCPArgs` + a new config layer on `mcpServer`. **Drop 1 introduces NO new config types**; this paragraph describes the slot Drops 2-4 fill." The forward-looking framing is now explicitly anchored: Drop 2 introduces, Drops 3-4 extend, Drop 1 owns nothing on this axis. The narrowed "NO new config types" is a clean specialization of §5.1 line 143's general "Drop 1 introduces NO new types" — no conflict. |
| C4 (§6.7.6 three options α/β/γ) | accepted | **n/a** (still accepted; framing intact) | §6.7.6 lines 227-231 still presents α (by service package) / β (by source file) / γ (two-phase) with each option's parallelism trade-off explicit. Line 231 still reads: "The planner determines the optimal cut at Phase 1.2 given the shared-file serialization constraint per §6.7.9 + the cascade design's 'depth driven by domain, not constant' rule (`AGENT_CASCADE_DESIGN.md §5.3`). Whatever the cut, sub-drops sharing `internal/cli/mcp_*.go` edits MUST serialize via explicit `blocked_by` per §6.7.9." Planner autonomy preserved per `AGENT_CASCADE_DESIGN.md §5.3`. Round-3 acceptance holds. |

## Phase B — Earlier round closures still hold

- **F1 (round 1, BLOCKER, sizing math)**: Closed. §6.7.6 line 227 carries actual line counts (1817, 564, 697, 669, 977 ≈ 4724 total) — unchanged from round 2.
- **F2 (round 1, MAJOR, "15 → 16 tools")**: Closed. §4.4 line 99 still reads "16 tools registered as a static hard-coded sequence" — unchanged.
- **F3-F9, F12, F14 / A3, A5, A6, A8, A12 (round 1, minor + mitigated)**: Closed. All cite-precision and tactical fixes intact across §3, §4, §6, §11.
- **A1 (round 1, falsification UNMITIGATED, four-role TUI)**: Closed. §6.4.2 still enumerates (a) explorer rewire, (b) `StartMCP/StopMCP` unchanged, (c) `explorerMCPServer()` deletion, (d) chat-planner HTTP unchanged — round-3 revisions did not regress.
- **A2 (round 1, falsification UNMITIGATED, five-axis join validation)**: Closed. §5 introduction + §5.1 join-validation rules intact; round-3 lead-in addition (C3 fix) strengthens the framing without weakening the round-1 fix.
- **A4 (round 1, falsification UNMITIGATED, by-domain lock)**: Closed. §2.5 still locks the by-domain split. Round-3's C2 fix at §2.6 explicitly cites the A4 precedent ("Per the A4 precedent established in §2.5, load-bearing branch policy goes in the sketch body") — the precedent is not just preserved but actively extended.
- **A10 (round 1, falsification UNMITIGATED, `_BLOCKERS.toml`)**: Closed. §6.7.9 + §6.8 ContextBlocks intact.
- **B1 + B9 (round 2, falsification UNMITIGATED, MCPInstanceConfig smuggling)**: Closed. §5.1 line 143 plus C1's §7.2 propagation fix means the smuggling is closed at every site (§4.16, §5.1, §7.2). The fix is now consistently propagated — round-3's C1 finding addressed the last orphan.
- **B2 (round 2, falsification UNMITIGATED, Shadow × Tool list rule)**: Closed. §5.1 rule 4 with explicit symmetric inverse intact; round-3's C3 lead-in fix complements it.
- **B4 (round 2, falsification UNMITIGATED, sub-drop cut)**: Closed. §6.7.6 α/β/γ options + planner autonomy intact (also held by C4 acceptance).
- **B7 (round 2, falsification UNMITIGATED, DROP_2 branching)**: Closed. Round-3's C2 fix at §2.6 propagated dev's resolution from the changelog/QA file into the sketch body, finally closing this round-2 finding at the load-bearing site.
- **Advisory 5.1 (round 2, proof, PLAN.md package count)**: Closed. Drop's `PLAN.md` line 6 still reads 7 packages.

## Phase C — New findings introduced by revisions

None.

Cross-section attack on the four round-3 revisions found no new conflicts:

- **§2.6 vs §2.5**: different axes (decomposition vs. git branch). §2.6 cites §2.5's A4 precedent — actively reinforces, doesn't conflict.
- **§5.1 "All rules bidirectional" vs each rule's wording**: each individual rule still phrased one-directionally in its bullet; the lead-in collapses the inverse pattern across all 5. Rule 4's explicit "Symmetric inverse" clause is now described as "illustrative" — no contradiction with the lead-in's "same logic applies to every rule."
- **§4.16's "Drop 1 introduces NO new config types" vs §5.1's "Drop 1 introduces NO new types"**: §4.16 specializes to config types (§4 context is config flow); §5.1 generalizes to all types. The specialization is a strict subset of the general rule — clean.
- **§7.2 reattribution**: now says "Drop 2 introduces the type ... Drop 1 introduces NO new types." Matches §5.1 line 143 verbatim in spirit. The Drop 1 closer hardens the invariant.

## Phase D — Memory-rule + adjacent-work conflicts

- **v2 naming check (`feedback_no_v2_naming.md`)**: clean. SKETCH-wide visual scan for `v2` / `version 2` / `v 2` / `v.2` / `v_2` / `ver2` patterns finds only:
  - `v0.46.0` — `mark3labs/mcp-go` library semver (multiple lines).
  - `dgraph_v25.dql` — DGraph schema file path (DGraph project's own version naming).
  - `version_start` / `version_end` / `version_start/end` / `as_of_version` / `snapshot_start/end` — DGraph schema predicate names.
  - `_R2` / `_R3` / `_R4` / "round-2" / "round-3" / "Round 2" / etc. — round-suffix per WORKFLOW.md naming convention; round numbering, not version numbering.
  - "Drop 2" — sketch internal arc drop label or project PLAN.md row reference. Not a Hylla concept-version.
  None reference Hylla product/project/concept versioning. Library semver, DB-schema predicate names, file path, round numbering, drop label — all out of scope for the rule.
- **Pre-MVP rebuild framing (`project_hylla_pre_mvp.md`)**: clean. §6.1 "Pure refactor. No behavior change" remains a local-test invariant per §6.6.1, not a shipped-product parity claim. §1 frames Hylla as primitives provider; §10 lists out-of-scope-future without shipped-product vocabulary. Round-3 revisions did not regress.
- **DROP_2 cross-reference (project `PLAN.md` row 22)**: clean. Project `PLAN.md` row 22 reads "DROP_2 | Hylla SPEC.md (foundational specification for the rebuild on a new branch) | planning | — | `workflow/drops/DROP_2_HYLLA_SPEC/` | —". Sketch's §2.6 framing is "DROP_2 (per project `PLAN.md` — 'Hylla SPEC.md, foundational specification for the rebuild on a new branch') is independent of Drop 1." The sketch's understanding matches project `PLAN.md` exactly: DROP_2 is its own row with no `Blocked by` link to DROP_1 ("—" in column 4); independence is correct. The "rebuild on a new branch" wording is preserved verbatim, attributed to DROP_2's destination, not Drop 1's. No conflict.

## Hylla Feedback

N/A — action item touched non-Go files only. Round 4 was a verification pass over the revised SKETCH.md (markdown), the round-3 QA files (markdown), the project root `PLAN.md` (markdown), and the drop's `PLAN.md` (markdown). The SKETCH and PLAN are MD files; per `CLAUDE.md` § "Code Understanding Rules" rule 3, Hylla's Go-only index does not cover MD content. No `hylla_*` MCP queries were issued; no fallbacks were forced. Same environment artifact as rounds 2 + 3: Bash `grep` invocations sandbox-denied; visual scan over the read sketch (single 394-line pass) was the working substitute. Not a Hylla gap.
