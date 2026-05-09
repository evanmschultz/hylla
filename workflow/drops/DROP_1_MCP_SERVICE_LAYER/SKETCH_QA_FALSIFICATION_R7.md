# Drop 1 — SKETCH QA Falsification — Round 7

**Verdict:** pass
**Reviewed sketch:** SKETCH.md (post-QA-round-6 revisions, 2026-05-09)
**Round-6 reference:** SKETCH_QA_FALSIFICATION_R6.md (verdict: fail; F1 unmitigated, applied at 3 sites in this revision per changelog line 7).

Round 7 is the cycle-break test after round 6's F1 fix at 3 sites + the orchestrator's post-fix multi-axis propagation audit. Trajectory: 4 → 5 → 2 → 1 → 1 → 1 → **0**. After exhaustive re-attack across F1's three rewritten sites, all prior-round residuals, an independent multi-axis re-scan including a hunt for a 7th axis the orchestrator might have missed, and a memory-rule sweep, **round 7 lands zero substantive new attacks**. F1's fix closed all four partially-reopened prior attacks (A10, B4, E1, D5) simultaneously per single-conceptual-issue diagnosis. The propagation-orphan failure mode the prior 6 rounds chased is broken on this sketch.

The R6 self-attack hypothesized: "if round 7 lands 1+, the failure mode is endemic and a structural process change at the orchestrator level is warranted." Since round 7 lands 0 substantive attacks, the hypothesis test resolves the other way — F1 was the last orphan on this sketch, the multi-axis post-fix audit succeeded as a one-shot cycle-break, no structural process change required for this drop. (Note: that doesn't prove the failure mode is *globally* gone — only that this drop's sketch has converged. Future drops' sketches will retest.)

---

## New attacks (round 7)

Seven attack hypotheses generated; none land as substantive counterexamples. Listed below with full reasoning so a future round-8 (if dev requests) can re-attack the same axes.

### G1 — File-enumeration drift across the three F1-fix sites
- **Severity:** stylistic (subsumed by the package-scope rule, which all three sites correctly state).
- **Sketch target:** §6.7.6 line 253 closing (8 files explicitly listed); §6.7.9 line 256 (8 files explicitly listed); §6.8 line 264 (`mcp_*.go schema/handler files` glob + 3 explicit names).
- **Attack:** the three F1-fix sites disagree on the file enumeration shape. Sections 1+2 enumerate 8 files explicitly (`mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `tui_adapter.go`, `inspect.go`, `update.go`). Section 3 uses a glob `mcp_*.go schema/handler files` + 3 explicit names. The glob *implicitly* covers more files than the explicit 5-mcp-file list (per §4.1: `mcp.go`, `mcp_runtime.go`, `mcp_graphs.go`, `mcp_runtime_sync.go` are also `mcp_*.go` files). So Section 3 implies ≥9 files; Sections 1+2 enumerate 8.
  - **Counter-counter:** the package-scope rule itself (the load-bearing claim) is universal across all three sites — "droplets sharing the `internal/cli` package MUST serialize via explicit `blocked_by`." Whether the illustration enumerates 8 or 9 files, the rule applies to *every* file in the package by §2.2. The disagreement is in the illustrative subset, not the rule's scope.
  - **Counter-counter:** a Phase 1.2 planner reading any of the three sections sees the package-scope rule and applies it package-wide. A builder following the planner's `_BLOCKERS.toml` doesn't depend on the sketch's enumeration completeness.
  - **Round-7 ruling:** stylistic, not substantive. The illustration drift is a minor cosmetic — does not change planner behavior. Recording for completeness; no fix required.
- **Evidence:**
  - SKETCH.md §4.1 line 118 (full file list of `internal/cli/mcp_*.go`: `mcp.go`, `mcp_tools.go`, `mcp_runtime.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_graphs.go`, `mcp_runtime_sync.go`, `mcp_ingest.go`, `mcp_logical_traversal.go`, etc.).
  - SKETCH.md §6.7.6 line 253 closing — 8 files explicit.
  - SKETCH.md §6.7.9 line 256 — 8 files explicit.
  - SKETCH.md §6.8 line 264 — `mcp_*.go schema/handler files` glob.
  - AGENT_CASCADE_DESIGN.md §2.2 line 50 — package-scope rule (canonical).
- **Status:** Stylistic note (no fix required).

### G2 — `internal/cli/tui/` alternate path in §6.4.2(a)
- **Severity:** stylistic / underspecified.
- **Sketch target:** §6.4.2(a) line 207: *"becomes a small per-op helper in `tui_adapter.go` (or `internal/cli/tui/` per planner's choice)."*
- **Attack:** if the planner picks the alternative `internal/cli/tui/`, the helper lands in a NEW Go package (`tui`, distinct from `cli`). Drop 1's footprint then spans 2 packages: `internal/cli` + `internal/cli/tui`. The F1-fix sites all package-scope to `internal/cli`. Does the F1 fix still cover the cross-package case?
  - **Counter-counter:** even if the planner picks `internal/cli/tui/`, the rewire still requires deleting `invokeExplorerTool` callers in `tui_adapter.go` (which is in `internal/cli`). So the droplet would touch *both* packages — and the package-scope rule applies to whichever packages the droplet actually edits. The sketch's wording correctly says "sub-drops sharing the `internal/cli` package" — that statement doesn't exclude additional same-droplet edits in other packages, it just states the rule for `internal/cli`. The cross-package case is still well-formed.
  - **Counter-counter:** if a droplet edits `internal/cli/tui/foo.go` only (no `tui_adapter.go` edit), it doesn't share `internal/cli` with sibling droplets and isn't subject to the F1-rule. That's the correct behavior per §2.2 (rule is per-package).
  - **Round-7 ruling:** the planner-alternate-path framing is intentional flexibility per `AGENT_CASCADE_DESIGN.md §5.3` ("planner has decomposition autonomy"). The F1 fix's package-scope rule handles whichever choice the planner makes. Not a counterexample.
- **Evidence:** §6.4.2(a) line 207; §6.7.6 line 253; §2.2 line 50.
- **Status:** Mitigated (rule's package-scope applies regardless of planner's path choice).

### G3 — `update.go` may not exist as a separate file
- **Severity:** stylistic / unverifiable from sketch.
- **Sketch target:** §6.4.3 line 211 (*"`Runner.runInspect` and `Runner.runUpdate` call `internal/service/ingest/Service` directly"*); F1 fix sites at §6.7.6, §6.7.9, §6.8 reference `update.go` as a separate file.
- **Attack:** §4.11 line 134 cites only `Runner.runInspect (internal/cli/inspect.go)`; the sketch never literally states `update.go` exists. `Runner.runUpdate` could be a sibling method in `inspect.go`, not its own file. If so, the F1-fix enumeration listing `update.go` is fictitious.
  - **Counter-counter:** even if `update.go` doesn't exist, listing it is at most an inert citation — a builder spot-checking the file finds nothing to extract there and the planner adjusts. The package-scope rule covers `inspect.go` (which definitely exists), so the serialization constraint still holds correctly.
  - **Counter-counter:** §6.4.3 explicitly names `Runner.runUpdate` as a method that gets re-routed; whether it lives in its own file or co-located in `inspect.go`, Drop 1 edits its body. If co-located in `inspect.go`, the file count drops by 1 but the package-scope rule is unchanged.
  - **Counter-counter:** the planner Phase 1.2 spot-check (`grep -rn 'func (.*Runner) runUpdate'` or LSP lookup) resolves the question before authoring droplets. Sketch is not the place to enumerate every file path.
  - **Round-7 ruling:** stylistic / planner-spot-check resolves. Not substantive.
- **Evidence:** §4.11 line 134; §6.4.3 line 211; F1-fix sites at §6.7.6, §6.7.9, §6.8.
- **Status:** Mitigated (planner spot-check at Phase 1.2 resolves enumeration; rule's package-scope holds regardless).

### G4 — `internal/cli/*_test.go` files not enumerated in F1-fix sites
- **Severity:** stylistic (rule's package-scope covers them).
- **Sketch target:** F1-fix sites enumerate 8 (or 9 via glob) production files; no `*_test.go` files explicitly listed. §6.6.9 chat-planner integration test would land in `internal/cli/*_test.go` (TUI test mode), so Drop 1 DOES write to test files in the package.
- **Attack:** if a builder reads "droplets sharing `internal/cli` package... e.g. `mcp_tools.go`, `tui_adapter.go`, ...etc" and infers the rule applies only to the enumerated files, a `*_test.go` edit could escape serialization.
  - **Counter-counter:** the package-scope rule statement is unambiguous: "droplets sharing the `internal/cli` package MUST serialize" — *the package*, not "the listed files." Test files are part of the package compile (`mage checkPkg internal/cli` runs them). A planner reading the rule applies it package-wide.
  - **Counter-counter:** this is the OPPOSITE failure mode from R6's F1. R6's F1 had "droplets touching the shared `internal/cli/mcp_*.go` files" — the rule itself was file-scoped, narrowing §2.2's package rule to a file glob. The R7-current sites have "droplets sharing the `internal/cli` package" — package-scope IN THE RULE STATEMENT. The enumeration is appositional ("e.g. these files"), not constraining ("only these files"). A planner gets the right answer.
  - **Counter-counter:** R6's F1 was substantive because the rule narrowed §2.2; G4's hypothesis is stylistic because the rule does not narrow §2.2 — the enumeration is illustrative, not exhaustive.
  - **Round-7 ruling:** stylistic / package-scope rule covers all package files including tests. Not substantive.
- **Evidence:** F1-fix sites at §6.7.6 line 253, §6.7.9 line 256, §6.8 line 264; AGENT_CASCADE_DESIGN.md §2.2 line 50; SKETCH.md §6.6.9 (chat-planner integration test, lands in `internal/cli/*_test.go`).
- **Status:** Mitigated (rule statement is package-scope; enumeration is illustrative).

### G5 — `magefile.go` scope outside F1 fix
- **Severity:** N/A (out of scope by design).
- **Sketch target:** §9.4 line 345 (*"Sentinel grep target. Magefile target..."*) — Drop 1 may add a magefile target.
- **Attack:** F1 fix sites scope to `internal/cli`. A magefile-target droplet lives in the magefile package (root, distinct from `internal/cli`). Does §6.7.9 / §6.8 / §6.7.6 cover it?
  - **Counter-counter:** §2.2's rule is per-package. Magefile droplets serialize against other magefile droplets at the magefile-package level (if the planner emits >1 magefile droplet); they do NOT serialize against `internal/cli` droplets via §2.2. F1's fix correctly scopes to `internal/cli`.
  - **Counter-counter:** if the planner emits ≥2 magefile droplets, it must add `_BLOCKERS.toml` for them at the magefile-package level — which is the planner's call at Phase 1.2, not the sketch's responsibility. The sketch's §6.7.6 / §6.7.9 / §6.8 sites correctly call out the largest-blast-radius package (`internal/cli`); other-package serializations are downstream.
  - **Round-7 ruling:** out of scope of F1's fix by design. Not a counterexample.
- **Evidence:** §9.4 line 345; AGENT_CASCADE_DESIGN.md §2.2 (per-package rule).
- **Status:** N/A (out of F1's scope; correctly handled by §2.2's per-package framing).

### G6 — schema files (`resources/schema/*.dql`)
- **Severity:** N/A (not edited by Drop 1).
- **Sketch target:** §4.7 line 130 + §7.2 line 287-290 — schema-edit work scoped to Drop 3 (sub-package scoping) and Drop 4 (graph-edit primitives), not Drop 1.
- **Attack:** if Drop 1 unexpectedly edits `dgraph_v25.dql`, F1 fix doesn't cover it.
  - **Counter-counter:** §6.1 line 173 explicitly says "Pure refactor. No behavior change." Schema edits are behavior changes. So Drop 1 cannot edit schema files without violating its own invariant — a separate hard rule that supersedes any serialization framing.
  - **Counter-counter:** §6.5.9 + §6.6.7 (`go.mod` diff sentinel — zero added require lines) + the pure-refactor invariant in §6.8 ContextBlocks would catch a schema edit during build-QA.
  - **Round-7 ruling:** out of Drop 1 scope. Not a counterexample.
- **Evidence:** §6.1 line 173; §4.7 line 130; §7.2 line 287-290; §6.8 line 260 (pure-refactor constraint).
- **Status:** N/A (not in Drop 1's scope by design).

### G7 — 7th-axis hunt: cross-section evidence chain integrity (the orchestrator's audit didn't check it)
- **Severity:** stylistic (all chains verified).
- **Sketch target:** every cross-section cite in F1's three rewritten sites.
- **Attack:** the orchestrator's R6-post audit covered 6 axes (option-prescriptiveness, scope-narrowing, deictic, count-staleness, attribution-staleness, terminology-drift). Per the R6 file's self-flagged hypothesis (line 187 — "the audit was complete-as-defined but not exhaustive of all propagation-orphan axes"), R7 must look for axes the audit missed. **Cross-section evidence chain integrity** is one such axis — when §X cites §Y, does §Y actually contain the cited claim?
  - **Trace through F1 fix sites:**
    - §6.7.6 line 253 cites "§6.4.2a" — exists, says `tui_adapter.go` rewire. ✓
    - §6.7.6 line 253 cites "§6.4.3" — exists, says `Runner.runInspect`/`Runner.runUpdate` re-route. ✓
    - §6.7.6 line 253 cites "§6.7.9" — exists, contains the package-scope serialization rule. ✓
    - §6.7.9 line 256 cites `AGENT_CASCADE_DESIGN.md §2.2` — read the actual file lines 40-50; §2.2 line 50 is the canonical package-scope rule. ✓
    - §6.7.9 line 256 cites "§6.7.6" — exists, contains the sub-drop decomposition mandate. ✓
    - §6.8 line 264 cites `AGENT_CASCADE_DESIGN.md §2.2` — same as above, ✓.
    - §6.8 line 264 cites "§6.7.6" + "§6.4.2a" + "§6.4.3" — all exist with the cited content. ✓
  - **Cross-section evidence chain: clean.** No broken cites.
  - **Trace AC-coverage:** every §6.8 ContextBlock constraint has at least one §6.5 AC + §6.6 validator (verified in body of this round). Clean.
  - **Round-7 ruling:** the 7th axis exists but every chain holds. No counterexample.
- **Evidence:** AGENT_CASCADE_DESIGN.md §2.2 line 50 (read); SKETCH.md §6.4.2(a) line 207, §6.4.3 line 211, §6.7.6 line 253, §6.7.9 line 256, §6.8 line 264 (all verified).
- **Status:** Mitigated (axis exists, all chains clean).

### Other axes considered + dismissed (no attack mounted)
- **Cite-line accuracy** (`mcp_tools.go:19-212` matches actual file): would require Read on actual Go files; out of sketch-QA scope. R1 F1 already fixed sizing math via `wc -l`; line numbers in R7-current are consistent with each other.
- **§ section-numbering staleness**: §8 went from 7 to 6 decisions after A4 lock; cross-references to §8 sub-numbers checked — all valid (§8.1-8.6 enumerated; §6.7.6 cites §5.3 of cascade design, not §8). Clean.
- **YAGNI / scope-creep**: §10 out-of-scope list is explicit. §7.1-7.5 sketch downstream Drops without forcing them into Drop 1's scope. Clean.
- **Drop attribution drift** (which Drop introduces a feature): R5 + R6 audits covered `MCPInstanceConfig` Drop-2 attribution; visual scan finds no other type-intro mis-attributions. Clean.

---

## Re-attack of round-6 F1 fix

The F1 fix was applied at 3 sites per the post-R6 changelog (line 7). Re-attack each site for genuine closure:

| Round-6 fix site | Genuinely closed? | Notes |
|---|---|---|
| §6.7.6 line 253 closing — package-scope rephrase + 8-file enumeration | **Yes.** Reads "sub-drops sharing the `internal/cli` package... MUST serialize via explicit `blocked_by` per §6.7.9." Rule statement is package-scope; enumeration is illustrative. R6's required revision matches. | The 8-file enumeration omits `*_test.go` (G4) and `mcp.go`/`mcp_runtime.go`/etc. (G1) — both stylistic, rule covers them by package-scope. |
| §6.7.9 line 256 — package-scope rephrase + 8-file enumeration + per-option clarification | **Yes.** Reads "droplets sharing a package MUST have explicit `blocked_by`" (package-scope) + "Whichever cut: droplets sharing the `internal/cli` package... MUST serialize." Per-option clarification: "For α / β where multiple sub-drops touch the same package..." (R6's β-mischaracterization fixed — reads "the same package" not `mcp_tools.go`). | β-mischaracterization closed (D5 R4 override resolved). |
| §6.8 line 264 ContextBlock — package-scope rephrase + glob enumeration | **Yes.** Reads "droplets touching the `internal/cli` package (mcp_*.go schema/handler files, `tui_adapter.go`, `inspect.go` / `update.go`) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`." Rule statement is package-scope; enumeration is illustrative glob + 3 names. | The mcp_*.go glob is broader than the explicit 5-file list at the other 2 sites (G1) — stylistic. |

**Summary**: F1 fix landed cleanly at all 3 sites. Package-scope rule is correctly stated at every site. Per-option clarification at §6.7.9 fixes the R6 D5-axis β-mischaracterization. The minor enumeration drift (G1) and `*_test.go` omission (G4) are stylistic — rule's package-scope covers them.

---

## Independent multi-axis propagation audit (7+ axes)

| Axis | Findings |
|---|---|
| 1. option-prescriptiveness ("one sub-drop per", "the planner SHOULD prefer", α-prescription) | Clean. §6.7.6 lines 250-252 list α/β/γ symmetrically; §6.7.9 per-option clarification is option-symmetric ("for α / β" / "for γ"); §6.8 says "the planner determines the optimal cut." No α-bias. |
| 2. scope-narrowing (file-vs-package serialization rule) | Clean. F1 fix's three sites all state package-scope rule. R6's narrowing orphan closed. |
| 3. deictic branch references ("current branch", "this branch") | Clean. §2.6 uses literal `` `main` ``. Changelog references are historical quotes (not active deixis). |
| 4. count-staleness (16 tools, 7 packages) | Clean. §4.4 = 16 tools. §2.5, §6.2, §6.5.1, §6.7.6 = 7 packages. No stale counts. |
| 5. attribution-staleness (`MCPInstanceConfig` Drop-1 leak) | Clean. §4.16, §5.1, §7.2 all attribute type intro to Drop 2. |
| 6. terminology-drift ("service-layer" vs "service layer") | Cosmetic only; sketch uses both forms. R6 audit flagged this as "minor cosmetic; not actively confusing." Confirmed cosmetic. |
| 7. **NEW — cross-section evidence chain integrity** (every §X cite resolves to §Y's actual content) | Clean. Every cite in F1's 3 sites verified (G7). All chains hold. |
| 7-bonus — AC coverage (every §6.8 constraint has a §6.5 AC + §6.6 validator) | Clean. Verified in body. |
| 7-bonus — § section-numbering staleness (renumbered cross-refs) | Clean. §8 enumeration (§8.1-8.6) consistent; cite chains hold. |
| 7-bonus — YAGNI / scope-creep | Clean. §10 out-of-scope explicit; §7.1-7.5 downstream Drops fenced. |

**Result:** zero new propagation orphans. All axes (including R7's new 7th axis) clean.

---

## All-prior-rounds verdict integrity

| Attack | Round | Original verdict | Round-7 state |
|---|---|---|---|
| A1 (TUI 4 roles) | 1 | UNMITIGATED → fixed | Closed. §6.4.2 a/b/c/d + ACs 6.5.5a-d + integration test 6.6.9 + RiskNote 6.7.8 all present. |
| A2 (orthogonality) | 1 | UNMITIGATED → fixed | Closed. §5 + §5.1 join-validation rule list intact. |
| A4 (decision smuggling) | 1 | UNMITIGATED → fixed | Closed. §2.5 lock + §8 "six gating decisions." |
| A10 (`_BLOCKERS.toml`) | 1 | UNMITIGATED → R6-partial → R7-fixed | **Closed.** §6.8 ContextBlock + §6.7.9 RiskNote both package-scope per F1 fix. R6's reopened axis closed. |
| B1 + B9 (`MCPInstanceConfig` smuggling) | 2 | UNMITIGATED → fixed | Closed. §4.16 / §5.1 / §7.2 all attribute type intro to Drop 2. |
| B2 (Shadow × Tool list) | 2 | UNMITIGATED → fixed | Closed. §5.1 rule 4 + bidirectional lead-in. |
| B4 (sub-drop cut) | 2 | UNMITIGATED → R6-partial → R7-fixed | **Closed.** §6.7.6 three options α/β/γ + planner-determines + package-scope closing per F1 fix. R6's reopened axis closed. |
| B7 (DROP_2 branching) | 2 | RESOLVED by dev → propagation gap (C2) → fix (D1) | Closed. §2.6 with literal `` `main` ``. |
| C1 (§7.2 stale `MCPInstanceConfig`) | 3 | UNMITIGATED → fixed | Closed. §7.2 line 281 attributes type intro to Drop 2. |
| C2 (B7 → §2.6 propagation) | 3 | UNMITIGATED → wording gap (D1) → fix | Closed. §2.6 with literal `` `main` ``. |
| C3 (rule-list bidirectional lead-in) | 3 | Mitigated → fix landed | Closed. §5.1 line 142 lead-in present. |
| C5 (§4.16 forward-looking) | 3 | Mitigated → fix landed | Closed. §4.16 line 132 forward-pointer + Drop 1 disclaimer. |
| D1 (§2.6 deictic "current branch") | 4 | UNMITIGATED → fixed | Closed. §2.6 with literal `` `main` ``. |
| E1 (§6.7.9 α-prescriptive) | 5 | UNMITIGATED → R5-α-axis-fixed → R6-package-axis-reopened → R7-fixed | **Closed on both axes.** α-axis closed in R5; package-axis closed in R6's F1 fix. |
| D5 R4 override (§6.7.6 β option-framing residual) | 5 | OVERRIDE → R6-partial → R7-fixed | **Closed.** β-mischaracterization fixed: §6.7.9 per-option clarification reads "the same package" not `mcp_tools.go`. |
| F1 (§6.7.9/§6.8/§6.7.6 file-vs-package scope) | 6 | UNMITIGATED → fixed at 3 sites | **Closed.** R7 verified all 3 sites; rule statement is package-scope at every site. |
| F2 (round-5 changelog trajectory prediction) | 6 | Mitigated (subsumed by F1) | Mitigated (vacuous; F1 fix lands round 7 = 0 as F2's conditional implied). |

**Round-7 summary**: all 17 prior-round attacks closed. F1's three-site fix in R6 closed all 4 partially-reopened R6 attacks (A10, B4, E1, D5) simultaneously per single-conceptual-issue diagnosis. Round 7 verification: clean.

---

## Memory + adjacent work

### `feedback_no_v2_naming.md` — clean
- `v0.46.0` (mark3labs/mcp-go semver — library version, OK), `dgraph_v25.dql` (file path, OK), `_R2 / _R3 / _R4 / _R5 / _R6 / _R7` (round suffix per `WORKFLOW.md`), "Round N" / "Drop N" / "DROP_N" prose. No `v1 / v2 / version 1 / version 2` feature/API naming. Clean.

### `project_hylla_pre_mvp.md` — clean
- §1 frames Hylla as "flexible primitives provider" — pre-MVP plumbing.
- §6.1 line 173: "Pure refactor. No behavior change." — local invariant, pre-MVP-compatible.
- §10 out-of-scope list does not invoke shipped-product vocabulary.
- §2.6 + §11 reference DROP_2's "rebuild on a new branch" framing — DROP_2's territory; pre-MVP rule applies to DROP_2's framing, not Drop 1. Clean.

### `feedback_no_sycophancy_verify_first.md` — round-7 self-attack
- **Was R6's F1 over-flagged?** R6's F1 attack flagged §6.7.9 + §6.8 + §6.7.6 closing for narrowing §2.2's package-rule to `mcp_*.go` files. Re-checking R6: the round-6 sketch did say `mcp_*.go` (file-scope) and §2.2 says "package" (package-scope) — different scopes. Drop 1 edits `tui_adapter.go` + `inspect.go` per §6.4.2a + §6.4.3 (in `internal/cli` package, not `mcp_*.go`). R6's F1 was correctly flagged.
- **Was R7's PASS-with-stylistic-notes verdict over-soft?** Per round-7 prompt: "If the only findings are stylistic ... prefer marking PASS with stylistic notes rather than FAIL — the sketch has been through 7 rounds and stylistic perfection isn't the bar." G1-G7 are all stylistic-or-vacuous. PASS holds.
- **Was R7's 7th axis (cross-section evidence chain integrity) genuinely independent?** Yes — the R6-post orchestrator audit listed 6 named patterns; cross-section cite-resolution wasn't on the list. R7 actively traced every cite in F1's 3 sites and found all chains clean — independent verification, not rubber-stamping the orchestrator.
- **Cycle-break claim verification:** R6 self-attack (line 233) wrote "Round 7 ≥ 1 substantive: cycle is endemic." R7 lands 0 substantive attacks. By R6's own hypothesis-test, the cycle is broken on this sketch. Self-consistent.

### `feedback_tillsyn_enforces_templates.md` — N/A
- Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern.

### Cascade-rule conflicts (`AGENT_CASCADE_DESIGN.md` re-check)
- §2.1 droplet sizing: §6.4.2(c) contingency clause has soft-stretch potential (D7 Mitigated, holds). §6.5.5c grep AC is the gate.
- **§2.2 droplets-share-package serialization**: F1 fix's three sites correctly state package-scope rule. **All three sites cite §2.2 explicitly** (§6.7.9 + §6.8). Cite chain holds.
- §5.3 sub-drop decomposition mandate: §6.7.6 line 242 + §6.8 line 264 carry the mandate. Compliant.
- Section labels (a/b/c/d): §6.5.5 sub-letters each have explicit grep / integration-test verification. Compliant.

### DROP_2 cross-reference — clean
- §2.6 references DROP_2's "rebuild on a new branch" wording from project `PLAN.md` row 22 verbatim. §11 cites the artifact_ref `github.com/evanmschultz/hylla@main`. Consistent cross-reference chain.

---

## Convergence claim verdict

**Yes — the convergence claim holds. The propagation-orphan cycle is broken on this sketch.**

Trajectory: 4 → 5 → 2 → 1 → 1 → 1 → **0**.

Round 6's F1 fix at 3 sites + the orchestrator's post-fix multi-axis propagation audit successfully closed the propagation-orphan cycle. Round 7's exhaustive re-attack across F1 sites, all prior-round residuals, an independent 6-axis re-scan, a 7th-axis hunt (cross-section evidence chain integrity), and a memory-rule sweep produces zero substantive new attacks. The seven hypotheses generated (G1-G7) are all stylistic-or-vacuous: enumeration drift across illustration text (G1, G4), planner-flexibility paths the rule already covers (G2, G3), out-of-scope cases (G5, G6), and a verified-clean 7th axis (G7).

Per round-7 prompt: "If the only findings are stylistic ... and no substantive bugs land, prefer marking PASS with stylistic notes rather than FAIL." The findings are stylistic; PASS is the correct verdict.

**No structural process change required for this drop.** The R6 self-attack hypothesized that round 7 landing 1+ substantive attacks would mean the failure mode is endemic and a process change (e.g. a canonical multi-axis audit checklist as a sketch-QA prerequisite) was warranted. Since round 7 lands 0 substantive attacks, the hypothesis does not trigger. The multi-axis post-fix audit pattern (orchestrator-side audit using a 6-axis checklist after each propagation-orphan finding) succeeded as a one-shot cycle-break for this drop.

**Note for future drops:** while the cycle is broken on Drop 1's sketch, the underlying failure mode (a fix at site X retaining a wording quirk that contradicts an upstream/cited rule at site Y) is generic. The orchestrator's multi-axis post-fix audit checklist is a worth-keeping pattern for Drop 2+ sketches; codifying it in `WORKFLOW.md` (or a new `SKETCH_QA_AUDIT_CHECKLIST.md` reference doc) could prevent the cycle entirely on future sketches. **Recommend** the orchestrator consider adding such a checklist to the workflow docs as a soft refinement (post-Drop-1, not blocking). This is a process refinement, not a structural process change — the cycle-break worked for this drop without one.

**Sketch is ready for Phase 1.2** (planner subagent spawn) pending dev sign-off on the six remaining open decisions in §8.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback.

**N/A — round was MD-only, no Go code under review.** The round-7 attack surface is entirely sketch-internal cross-section consistency, F1-fix re-attack at three sites, all-prior-rounds verdict integrity, independent multi-axis propagation audit (6 named axes + 7th-axis hunt), memory-rule re-checks, and convergence-claim auditing. All evidence-gathering used direct `Read` on `SKETCH.md` (full 418-line pass split across two reads due to token limit), `SKETCH_QA_FALSIFICATION_R6.md` (full file), `WORKFLOW.md` (full file), and `AGENT_CASCADE_DESIGN.md` lines 40-160 (specifically §2.2 line 50 + §5.3 line 144). All sources are MD files (not Go code), so Hylla's Go-only index does not cover them per `CLAUDE.md` § "Code Understanding Rules" rule 3. No `hylla_*` MCP queries were issued this round because no Go code symbol resolution was needed.

**Bash sandbox denials**: bash `grep` invocations for cross-checking enumeration shape and `internal/cli` references were denied this round (3 attempts). Worked around via visual scan of the full SKETCH.md (read in two passes, 1-220 + 220-418, after R6 file read) + `Read` on AGENT_CASCADE_DESIGN.md lines 40-160 + `Read` on WORKFLOW.md (full) — adequate for sketch-QA scope. **Same environment artifact as rounds 2-3-4-5-6 — not a Hylla gap.** Stable persistent friction; recording for orchestrator's awareness if it ever wants to lift the bash-grep restriction for sketch-QA agents.

**Token-limit fragmentation note**: SKETCH.md is now 418 lines — large enough that a single Read fails the 25k-token cap. Required two passes (1-220 + 220-418). Worked fine; minor friction. Future sketches may benefit from being split into multiple files (e.g. SKETCH.md + SKETCH_DROPS_2_5.md for the downstream-drops anchor) once they cross 400 lines. **Process refinement, not Hylla-specific.**
