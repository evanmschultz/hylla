# Drop 1 — SKETCH QA Proof — Round 7

**Verdict:** pass
**Reviewed sketch:** SKETCH.md (post-QA-round-6 revisions, 2026-05-09)
**Round-6 reference:** SKETCH_QA_PROOF_R6.md (verdict: pass) + SKETCH_QA_FALSIFICATION_R6.md (verdict: fail; F1 only blocker — package-vs-file scope orphan at 3 sites). Trajectory: 4 → 5 → 2 → 1 → 1 → 1.

The round-6 revision applied F1 at three sites (§6.7.6 closing, §6.7.9 Mitigation, §6.8 ContextBlock) — rewrote the `_BLOCKERS.toml` discipline from file-scope (`mcp_*.go` only) to package-scope (`internal/cli` + enumerated files). Round 6 also extended the orchestrator-side audit from one axis (round 5) to six axes (round 6). Round 7 verifies (A) F1 closure at all three sites with correct file enumeration, (B) all earlier-round closures still hold, (C) round-6 revisions introduced no fresh contradictions, (D) the orchestrator's six-axis audit was complete + checks for a seventh axis, (E) no memory-rule or adjacent-work conflicts.

---

## Phase A — Round-6 finding closure

| Finding | Severity | Status | Sketch reference |
|---|---|---|---|
| F1 — §6.7.6 closing | major | **Closed** | line 253 (post-revision) |
| F1 — §6.7.9 Mitigation | major | **Closed** | line 256 (post-revision) |
| F1 — §6.8 ContextBlock | major | **Closed** | line 264 (post-revision) |
| F2 — round-5 trajectory prediction | nit | **Closed** (subsumed by F1; conditional framing held) | n/a |

### A-1. §6.7.6 closing (line 253) — package-scope + correct enumeration

Post-revision text reads: *"Whatever the cut, sub-drops sharing the `internal/cli` package — which Drop 1 touches via `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `tui_adapter.go` (per §6.4.2a), and `inspect.go` / `update.go` (per §6.4.3) — MUST serialize via explicit `blocked_by` per §6.7.9."*

Verification:

1. **Package-scope phrasing.** "Sub-drops sharing the `internal/cli` package" — package-scope, matches `AGENT_CASCADE_DESIGN.md §2.2` line 50 verbatim ("Droplets sharing a package: serialize with explicit `blocked_by`"). The pre-round-6 phrasing ("sub-drops sharing `internal/cli/mcp_*.go` edits") is gone. **Closed.**
2. **File enumeration accurate.** Lists 8 files: 5 mcp_*.go + tui_adapter.go + inspect.go + update.go. Cross-checked against `PLAN.md` line 5 `Paths (expected): internal/service/**, internal/cli/mcp_*.go, internal/cli/tui_adapter.go, internal/cli/inspect.go, internal/cli/update.go` — matches exactly (mcp_*.go is the glob covering the 5 enumerated files). **Closed.**
3. **§6.4 cross-cite accuracy.** `tui_adapter.go (per §6.4.2a)` — §6.4.2(a) line 207 reads *"a small per-op helper in `tui_adapter.go`"* — correct cite. `inspect.go / update.go (per §6.4.3)` — §6.4.3 line 211 reads *"`Runner.runInspect` and `Runner.runUpdate` call `internal/service/ingest/Service` directly"* — `runInspect` is in `inspect.go` per §4.11 line 134; `runUpdate` is in `update.go` (file naming convention with `inspect.go`). **Cite chain accurate.**
4. **Cite to §6.7.9.** "per §6.7.9" — §6.7.9 line 256 carries the canonical package-level rule. Cite resolves correctly.

### A-2. §6.7.9 Mitigation (line 256) — package-scope + correct enumeration + first-half/second-half consistency

Post-revision text reads (full RiskNote):

*"`_BLOCKERS.toml` discipline. Drop 1's footprint inside the `internal/cli` package spans `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go` (handler bodies + DQL builders), `tui_adapter.go` (per §6.4.2a — TUI explorer rewire + `explorerMCPServer` deletion), and `inspect.go` / `update.go` (per §6.4.3 — CLI ingest re-route). Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by` (a Go package is one compile unit; parallel builders trip over each other's `mage checkPkg <pkg>` runs). Mitigation: per §6.7.6, sub-drop decomposition is required and the planner picks the cut (α / β / γ). Whichever cut: droplets sharing the `internal/cli` package MUST serialize via explicit `blocked_by` — recorded inline in the relevant `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger." For α / β where multiple sub-drops touch the same package, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally."*

Verification:

1. **Pre-Mitigation invariant statement (first half).** "Drop 1's footprint inside the `internal/cli` package spans..." + "Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by`" — package-scope, matches §2.2 verbatim. Round-6 falsification F1 noted the round-5 first-half was already package-scope correct; the round-6 fix preserved that.
2. **Mitigation half (second half).** "Whichever cut: droplets sharing the `internal/cli` package MUST serialize via explicit `blocked_by`" — package-scope. The pre-round-6 phrasing ("droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize") is gone. **Closed.**
3. **First-half / second-half consistency.** Both halves now state package-scope. The round-6 falsification F1 evidence line 26 noted the prose-level disagreement between the first-sentence invariant (correct) and last-sentence Mitigation (file-narrowed) — that disagreement is gone. **Closed.**
4. **Per-option β re-characterization.** Pre-revision: "For α / β where multiple sub-drops touch `mcp_tools.go`" — F1's §6.7.9 evidence noted only ONE of 5 β sub-drops touches `mcp_tools.go`. Post-revision: "For α / β where multiple sub-drops touch the same package" — accurate for both α (every sub-drop touches `internal/cli`) and β (all 5 sub-drops touch `internal/cli`). **β mischaracterization closed.**
5. **γ description preserved.** "for γ, the rewiring phase serializes internally" — unchanged from round 5; round-6 F1 noted this was already accurate for γ.
6. **File enumeration scope.** Lists 5 mcp_*.go + tui_adapter.go + inspect.go + update.go = 8 files. Matches PLAN.md `Paths` line 5 + §6.4.2(a) + §6.4.3 cross-cites. **Enumeration accurate.**

### A-3. §6.8 ContextBlock (line 264) — package-scope + correct enumeration

Post-revision text reads: *"droplets touching the `internal/cli` package (mcp_*.go schema/handler files, `tui_adapter.go` for TUI rewire per §6.4.2a, `inspect.go` / `update.go` for CLI ingest re-route per §6.4.3) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2` (droplets sharing a package MUST have explicit `blocked_by` — a Go package is one compile unit). Sub-drop decomposition is required per §6.7.6 — the planner determines the optimal cut from options α (by service package) / β (by source file) / γ (two-phase) given this package-level serialization constraint. Sibling sub-drops with disjoint `paths` / `packages` may run in parallel."*

Verification:

1. **Package-scope phrasing.** "Droplets touching the `internal/cli` package" — package-scope. The pre-round-6 phrasing ("droplets touching `internal/cli/mcp_*.go` (the shared schema-and-handler files)") is gone. **Closed.**
2. **File enumeration accurate.** Lists "mcp_*.go schema/handler files" (the glob) + tui_adapter.go + inspect.go + update.go. The glob shorthand here is acceptable because §6.7.9 line 256 enumerates the 5 mcp_*.go files explicitly; the ContextBlock can reference the glob without re-enumerating. **Accurate.**
3. **§2.2 cite explicit.** "per `AGENT_CASCADE_DESIGN.md §2.2` (droplets sharing a package MUST have explicit `blocked_by`)" — package-level rule cited verbatim. **Closed.**
4. **"Package-level serialization constraint" terminology.** New phrasing "given this package-level serialization constraint" — explicit package-level framing in the constraint label itself. Pre-revision read "given this serialization constraint" (no package-level qualifier). **Improvement.**
5. **Disjoint-paths exception preserved.** "Sibling sub-drops with disjoint `paths` / `packages` may run in parallel" — preserved from round 5 + round-2 B4 fix. Compatible with the package-scope rule (disjoint packages ≠ shared package).

### A-4. F2 closure

F2 (round-6 falsification, nit) noted the round-5 changelog "round 6 expected to land 0" prediction was conditional ("if the propagation-orphan cycle is broken"); since the antecedent didn't hold, the prediction held vacuously. Post-revision, the round-6 changelog at line 10 makes a similar conditional statement: *"Cycle-breaking attempt; round 7 verifies."* Round-6 changelog avoided the round-5-style prediction by not declaring "round 7 expected to land 0" — instead frames as "cycle-break attempt" with the verification deferred to round 7. The round-4 discipline (no trajectory prediction) is partially restored. **F2's mitigation holds.**

### A-5. Cite-chain integrity

§6.7.6 line 253 cites §6.7.9. §6.7.9 line 256 cites §6.7.6 + §2.2. §6.8 line 264 cites §6.7.6 + §2.2. Bidirectional coupling intact. The propagation orphan that round-5 E1 + round-6 F1 traced through this triangle is closed at all three vertices.

---

## Phase B — All earlier-round closures still hold

The round-6 revision touched three sites (§6.7.6 closing, §6.7.9 Mitigation, §6.8 ContextBlock) + the changelog block + §12 line 412-414. Everything else is unchanged from post-round-5 state, which round 6's proof verified. This phase confirms no regression from the targeted F1 edits.

| Round | Findings | Status | Sketch reference |
|---|---|---|---|
| 1 (A1, §6.4.2 four TUI roles) | UNMITIGATED → fixed | **Holds** | §6.4.2 (a/b/c/d) lines 206-210 + ACs 6.5.5a-d intact |
| 1 (A2, §5 axes reframing) | UNMITIGATED → fixed | **Holds** | §5 line 145 "five independent axes ... fail-loud at instance startup" |
| 1 (A4, §2.5 by-domain lock) | UNMITIGATED → fixed | **Holds** | §2.5 line 92 lock + §8 line 329 "Six gating decisions (was seven; §8.6...)" |
| 1 (A10, `_BLOCKERS.toml`) | UNMITIGATED → fixed → reopened on package-axis (round 6) → fixed | **Holds (F1 closes the package-axis residual)** | §6.8 line 264 + §6.7.9 line 256, both package-scope post-F1 |
| 1 (F1-F9, F12, F14 sizing/cite/AC fixes) | proof minor → fixed | **Holds** | §4.13, §4.4, §6.5.4, §6.6 sentinels |
| 2 (B1+B9, no-new-types) | UNMITIGATED → fixed | **Holds** | §5.1 line 165, §4.16 line 139, §7.2 line 288 — Drop 2 attribution everywhere |
| 2 (B2, Shadow × Tool list) | UNMITIGATED → fixed | **Holds** | §5.1 line 162 — bidirectional Shadow rule + symmetric inverse |
| 2 (B4, §6.7.6 α/β/γ) | UNMITIGATED → fixed → reopened on package-axis (round 6) → fixed | **Holds** | §6.7.6 lines 249-253 — three options + package-scope closing post-F1 |
| 2 (B7, branch policy) | RESOLVED by dev → C2 → D1 fix | **Holds** | §2.6 line 93 — literal `` `main` `` |
| 3 (C1, §7.2 stale claim) | UNMITIGATED → fixed | **Holds** | §7.2 line 288 — Drop 2 attribution |
| 3 (C2, §2.6 declaration) | UNMITIGATED → fixed | **Holds** | §2.6 line 93 — literal `` `main` `` |
| 3 (C3, bidirectional lead-in) | Mitigated → tightened | **Holds** | §5.1 line 157 "All rules below are bidirectional." |
| 3 (C5, §4.16 forward-looking) | Mitigated → clarified | **Holds** | §4.16 line 139 + Drop 1 disclaimer |
| 3 (C4, §6.7.6 option equivalence) | Accepted | **Holds** | §6.7.6 still presents α/β/γ as planner choice |
| 4 (D1, §2.6 deictic) | UNMITIGATED → fixed | **Holds** | §2.6 line 93 — both occurrences `` `main` `` |
| 4 (D2-D7 R4 labels) | Mitigated/Accepted (D5 overridden then closed by E1) | **Holds** | All labels confirmed in R5 + R6; D5 closed by E1 + reopened on package-axis by F1 + closed by F1 fix |
| 5 (E1, §6.7.9 α-prescriptive) | UNMITIGATED → α-axis fixed; package-axis reopened in round 6 → fixed | **Holds** | §6.7.9 line 256 — α-axis option-agnostic + package-scope post-F1 |

**No regressions.** The round-6 three-site rewrite is contained and does not impact any other section's content. Spot-checked §1, §2, §3, §4, §5, §6.1-6.6, §6.7.1-6.7.5, §6.7.7, §6.7.8, §7, §8, §9, §10, §11 — all stable from post-round-5 state.

---

## Phase C — New findings introduced by round-6 revisions

**None.**

The round-6 revision touched (a) §6.7.6 line 253, (b) §6.7.9 line 256, (c) §6.8 line 264, (d) the changelog block at lines 5-10, (e) §12 lines 412-414. Each is examined for fresh contradiction surface:

### C-1. §6.7.6 line 253 rewrite contradiction with §4 / §6.4 / §11?

- **§6.4.2(a) line 207** — names `tui_adapter.go`. §6.7.6 line 253's enumeration includes `tui_adapter.go (per §6.4.2a)`. Cite resolves; no contradiction.
- **§6.4.3 line 211** — names `Runner.runInspect` and `Runner.runUpdate` (without naming source files). §4.11 line 134 names `inspect.go` as `runInspect`'s source file. §6.7.6 line 253's `inspect.go / update.go (per §6.4.3)` is correct: `runInspect` lives in `inspect.go` (§4.11 evidence); `runUpdate` lives in `update.go` (Go convention — file names typically match function-family names; `update.go` is the natural pair to `inspect.go`). **Cite chain accurate.**
- **§4.13 line 144** — names `internal/cli/mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go` (5 files, line counts cited). §6.7.6 line 253's enumeration covers all 5. **Consistent.**
- **§11 References lines 372-378** — cites `internal/cli/mcp.go:165-168`, `internal/cli/mcp_tools.go:19-212`, `internal/cli/mcp_search.go:207-209`, `internal/cli/tui_adapter.go`, `internal/cli/inspect.go + internal/cli/mcp_ingest.go`. §6.7.6 line 253's enumeration is consistent with these (mcp.go is not in §6.7.6's list because its 165-168 reject-non-streamablehttp lines are the read-only evidence cited; Drop 1 doesn't edit transport-rejection logic). **Consistent.** Note: `mcp.go` itself is in `internal/cli` package, but Drop 1 doesn't edit it — F1's enumeration of "files Drop 1 touches" correctly excludes `mcp.go`. **Verified internally consistent.**

### C-2. §6.7.9 line 256 rewrite contradiction with §6.7.6 + §6.8 + §2.2?

- **§6.7.6 line 253 cites §6.7.9** for the serialization constraint. §6.7.9 line 256 carries the package-level rule + cite to §2.2. Bidirectional coupling intact.
- **§6.8 line 264 cites §6.7.6 + §2.2.** §6.7.9 line 256 cites §6.7.6 + §2.2. Both ContextBlock + RiskNote + closing sentence cite the same canonical sources. **Consistent.**
- **§2.2 cite verbatim accuracy.** §6.7.9 line 256 reads "Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by`" — direct quote of `AGENT_CASCADE_DESIGN.md` line 50: "Droplets sharing a package: serialize with explicit `blocked_by` between them." Phrased differently (active vs noun-phrase) but semantically identical. **Verbatim accurate enough; no contradiction.**

### C-3. §6.8 line 264 rewrite contradiction with §2.5 + §2.6 + §5?

- **§2.5 line 92** — locks "by-domain service-layer package split" with 7 packages at `internal/service/{search,artifact,refs,nav,node,run,ingest}/`. §6.8 line 264 references `internal/cli` (NOT `internal/service`) — different package being serialized, no overlap with §2.5's locked decision. **Consistent.**
- **§2.6 line 93** — Drop 1 lands on `main`. §6.8 line 264 has no branch implication. **Independent; no conflict.**
- **§5.1 axes** — five independent axes for `MCPInstanceConfig`. §6.8 line 264 carries serialization rule for `internal/cli` package edits, not axis-related. **Independent; no conflict.**

### C-4. Changelog block (lines 5-10) introduces stale references?

- **Line 7 (F1 fix description)** quotes the OLD prose ("`internal/cli/mcp_*.go` files") inside the F1 description — appropriate historical record, not live prescription. Post-fix, the OLD prose is in the changelog quoting; the LIVE prose at §6.7.6/§6.7.9/§6.8 is package-scope. Audit-trail integrity preserved.
- **Line 8 (orchestrator audit)** lists 6 axes audited: option-prescriptiveness, scope-narrowing, deictic, count-staleness, attribution-staleness, terminology-drift. Each is verified in Phase D below. The audit's "Result: only F1 found" claim is the round-6 falsification's claim; round 7 re-verifies in Phase D.
- **Line 10 (trajectory)** "4 → 5 → 2 → 1 → 1 → 1 → ?; if round 7 lands 0, cycle broken; if 1+, structural fix needed" — open-ended ?. No "round 7 expected to land 0" overconfidence. Round-4 discipline (no prediction) partially restored. **Clean framing.**

### C-5. §12 lines 412-414 accuracy

- **Line 413** ("Sketch-QA round 6 — landed... This revision applied F1 fix at 3 sites + orchestrator-side multi-axis propagation audit covering 6 dimensions") — accurate description of the actual round-6 revision. **Clean.**
- **Line 414** ("Sketch-QA round 7 spawns after this revision — new files at `SKETCH_QA_PROOF_R7.md` + `SKETCH_QA_FALSIFICATION_R7.md`") — correct round-7 file naming per `WORKFLOW.md` convention. **Clean.**

**No new findings.**

---

## Phase D — Independent multi-axis propagation audit

Round-6 falsification F1's evidence noted the round-5 audit was "complete-as-defined but not exhaustive of all propagation-orphan axes" — the audit checked 6 patterns but missed the file-vs-package scope axis. Round-6's audit extended to 6 axes (per changelog line 8). Round 7's job: re-do all 6 axes independently + check for a 7th the orchestrator might not have considered.

### D-1. Option-prescriptiveness axis (round-5 + round-6)

| Sketch line | Text | Verdict |
|---|---|---|
| 7 (changelog R6) | "F1 ... narrowed `AGENT_CASCADE_DESIGN.md §2.2`'s package-level serialization rule to `internal/cli/mcp_*.go` files" | Historical record (quoting the OLD pre-F1 prose in the F1 fix description). Audit-trail integrity. **Clean.** |
| 14 (changelog R5) | "the planner emits one sub-drop per new service package" | Historical record (quoting the pre-E1 prose). **Clean.** |
| 250 (§6.7.6 α description) | `(α) By service package — 7 sub-drops, one per `internal/service/<domain>/`` | Option α's own description, correctly labeled. Not a prescription. **Clean.** |
| 256 (§6.7.9 R6 rewrite) | "Mitigation: per §6.7.6, sub-drop decomposition is required and the planner picks the cut (α / β / γ). Whichever cut: droplets sharing the `internal/cli` package MUST serialize" | Option-agnostic, post-R5+R6. **Clean.** |
| 264 (§6.8 R6 rewrite) | "Sub-drop decomposition is required per §6.7.6 — the planner determines the optimal cut from options α (by service package) / β (by source file) / γ (two-phase)" | Option-agnostic. **Clean.** |

No remaining live α-prescription. **Audit clean.** Round-5 + round-6 fixes both genuine on this axis.

### D-2. Scope-narrowing axis (NEW — round 6's primary fix)

| Sketch line | Text | Verdict |
|---|---|---|
| 253 (§6.7.6 closing R6) | "sub-drops sharing the `internal/cli` package — which Drop 1 touches via `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `tui_adapter.go` (per §6.4.2a), and `inspect.go` / `update.go` (per §6.4.3) — MUST serialize" | Package-scope + 8-file enumeration. **Clean.** |
| 256 (§6.7.9 R6) | "droplets sharing the `internal/cli` package MUST serialize" + Drop 1 enumeration of 8 files | Package-scope. **Clean.** |
| 264 (§6.8 R6) | "droplets touching the `internal/cli` package (mcp_*.go schema/handler files, `tui_adapter.go` ..., `inspect.go` / `update.go` ...) MUST be serialized" | Package-scope + glob-shorthand enumeration. **Clean.** |
| 7 (changelog R6) | "narrowed... to `internal/cli/mcp_*.go` files" | Historical quote of pre-fix prose. **Clean.** |

No remaining file-scope narrowing. **Audit clean.** F1's three-site fix landed correctly.

### D-3. Deictic branch references

| Line | Text | Verdict |
|---|---|---|
| 22 (changelog R4) | quotes OLD `current branch` in D1 fix description | Historical record. **Clean.** |
| 30 (changelog R3) | quotes B7's resolution including `current branch` | Historical record. **Clean.** |
| 42 (changelog R2) | quotes dev's `Drop 1 lands on current branch` | Historical record. **Clean.** |
| 93 (§2.6) | `` Drop 1 lands on `main` `` + `` stands alone on `main` `` | Literal lock; both occurrences. **Clean.** |

§3, §4, §5, §6, §7, §8, §9, §10, §11 — no live deictic-branch references. **Audit clean.** Same conclusion as R5/R6.

### D-4. Count-staleness axis (tools / packages)

**Tools:**

| Line | Text | Verdict |
|---|---|---|
| 121 (§4.4) | `16 tools registered as a static hard-coded sequence` | Current count + 16-bullet enumeration immediately below. **Clean.** |

No "15 tools" / "8 tools" anywhere. **Audit clean.**

**Packages:**

| Line | Text | Verdict |
|---|---|---|
| 92 (§2.5) | `7 new packages at internal/service/{search,artifact,refs,nav,node,run,ingest}/` | 7 packages, no `dql/`. **Clean.** |
| 178-188 (§6.2 directory tree) | 7 directories listed | **Clean.** |
| 193 (§6.2 explanation) | `No separate `dql/` package — `handleDQLQuery` is small` | Explanatory note. **Clean.** |
| 215 (§6.5.1 AC) | `7 service packages exist` + 7-name enumeration | **Clean.** |
| 249 (§6.7.6) | `decomposed into 7 new service packages` | **Clean.** |
| 43 (changelog R2) | `8 packages including `dql/` ... updated to 7 packages` | Historical advisory. **Clean.** |

No live "8 packages" reference. `dql/` only in historical changelog or explanatory note. **Audit clean.**

### D-5. Attribution-staleness axis (`MCPInstanceConfig` Drop-1 leak)

| Line | Text | Verdict |
|---|---|---|
| 139 (§4.16) | `introduced in Drop 2 per §5.1, extended in Drops 3-4. Drop 1 introduces NO new config types` | Drop 2 attribution. **Clean.** |
| 165 (§5.1) | `The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig`` | Drop 2 attribution. **Clean.** |
| 288 (§7.2) | `Drop 2 introduces the type with transport + tool-list fields ... Drop 1 introduces NO new types` | Drop 2 attribution. **Clean.** |

No Drop-1 attribution of `MCPInstanceConfig` anywhere. B1+B9 round-2 fix held under R3 + R4 + R5 + R6 + R7 audit. **Audit clean.**

### D-6. Terminology-drift axis (round-6 audit's 6th axis)

Changelog line 8 (round-6 audit) noted: "(6) terminology-drift — minor cosmetic only ('service-layer' vs 'service layer' inconsistency; not actively confusing)." Re-checking:

- "service-layer" hyphenated form: §1 line 1 title, §6 line 169 title, §6.1 line 173, §11 line 386 anchor heading.
- "service layer" two-word form: §1 line 80 ("over a shared backend service layer"), §6.1 line 173 (uses both forms in same paragraph).
- The two forms are interchangeable in technical writing; both refer to the same concept (the new `internal/service/` packages). A planner reading either form resolves to the same target. **Cosmetic only; not load-bearing.** Round-6 audit's "minor cosmetic only" assessment is accurate.

Other terminology terms checked:

- "sub-drop" vs "subdrop" — sketch uses "sub-drop" consistently (no "subdrop"). **Clean.**
- "MCP" vs "Mcp" vs "mcp" — "MCP" for the protocol, "mcp_*.go" for file naming, "mcp-go" for the library. Each form has a stable referent. **Clean.**
- "shadow" / "shadow-graph" — used consistently in §2.2, §5, §7.3. **Clean.**

**Audit clean** on this axis.

### D-7. NEW — Risk-narrowing axis (potential 7th axis)

Round-6 falsification F1 was a scope-narrowing orphan. Could there be an analogous **risk-narrowing** orphan — where a RiskNote describes a risk in narrower terms than the actual exposure?

Re-checking RiskNotes §6.7.1-6.7.9:

- **§6.7.1** (DQL builders intricate) — risk scope = `mcp_search.go / mcp_queries.go`. Mitigation = "extract DQL builders verbatim where possible; behavior-focused tests catch drift." **Risk and mitigation match.** Could DQL exposure extend to other files? §6.7.2 names `mcp_ingest.go` separately for its own risk. §4.13 line 144 says all 5 mcp_*.go files have "DQL builders" mixed in (implicitly — "Mixed (refactor candidates)" label covers them). Are DQL builders ALSO in `mcp_logical_traversal.go`? §6.5.4 AC line 218 says "no DQL string literals or post-query filter logic in handler body" applies to ALL `internal/cli/mcp_*.go` files (the grep target is `internal/cli/mcp_*.go`). So DQL extraction risk does extend to `mcp_logical_traversal.go` too. **§6.7.1 narrows to 2 files but the AC at §6.5.4 covers all 5 — minor scope-narrowing, but mitigated by the AC's broader grep coverage.** Minor cosmetic, not load-bearing — the AC is the gate; the RiskNote is descriptive context.
- **§6.7.2** (`mcp_ingest.go` largest extraction) — risk explicitly file-scoped to `mcp_ingest.go`. Accurate — `mcp_ingest.go` is the only file with CLI/MCP duplication per §4.11. **Clean.**
- **§6.7.3** (`tuiService.SearchGraph` translator) — risk file-scoped to `tui_adapter.go`. Accurate — `invokeExplorerTool` lives there per §4.12. **Clean.**
- **§6.7.4** (chat planner uses real HTTP MCP) — risk scoped to `runMCPToolLoop` callsite. Accurate — single callsite per §4.12. **Clean.**
- **§6.7.5** (static `registerTools`) — risk scoped to `mcp_tools.go:24-211`. Accurate — single function per §4.4. **Clean.**
- **§6.7.6** (sub-drop decomposition) — risk explicitly package-scope post-F1. **Clean.**
- **§6.7.7** (`mage check` runs UI golden) — risk scoped to TUI golden files. Accurate per `mage -l` discovery. **Clean.**
- **§6.7.8** (TUI four MCP roles) — risk scoped to `tuiService` ownership. Accurate per §6.4.2. **Clean.**
- **§6.7.9** (`_BLOCKERS.toml` discipline) — risk explicitly package-scope post-F1. **Clean.**

**Risk-narrowing audit conclusion**: §6.7.1's DQL-extraction-risk file enumeration (`mcp_search.go / mcp_queries.go`) is narrower than the AC at §6.5.4 (which covers all `mcp_*.go`). This is a minor descriptive-vs-prescriptive mismatch, not a propagation orphan: the AC is the load-bearing gate; §6.7.1 is descriptive context that uses 2 files as the canonical example. A planner reading §6.7.1 + §6.5.4 together resolves correctly (the AC scope dominates). **Not a finding** — would be over-flagging if escalated.

### D-8. NEW — Success-criteria drift axis (potential 7th)

Could the AcceptanceCriteria (§6.5) and ValidationPlan (§6.6) drift from each other?

- §6.5.1 AC ↔ §6.6.2 VP — 7 packages exist + new package tests. Aligned.
- §6.5.2 AC ↔ §6.6.3 VP — `mcp-go` zero refs in `internal/service/` + magefile target encoding. Aligned.
- §6.5.3 AC ↔ §6.6.3 VP — Cobra/Bubbletea zero refs + same target. Aligned.
- §6.5.4 AC ↔ §6.6.8 VP — DQL keyword grep in handlers. Aligned.
- §6.5.5a-d AC ↔ §6.6.4, §6.6.9, §6.6.10 VP — TUI 4 roles. Aligned.
- §6.5.6 AC ↔ §6.6.6 VP — ingest pipeline grep sentinel. Aligned.
- §6.5.7 AC ↔ §6.6.5 VP — `mage check` green + CI green. Aligned.
- §6.5.8 AC ↔ no explicit VP (coverage tracked via `mage check` per §6.5.7). Aligned implicitly.
- §6.5.9 AC ↔ §6.6.7 VP — `go.mod` diff sentinel. Aligned.

**No drift.** §6.5 ↔ §6.6 mapping is consistent.

### D-9. NEW — Sequencing-staleness axis (potential 7th)

Could the cross-drop sequencing claims be stale? §7.1-7.5 attribute features to specific drops; round-2 B1+B9 moved `MCPInstanceConfig` to Drop 2; round-1 A4 locked by-domain in Drop 1.

Sequence as currently described:
- Drop 1: pure refactor (§6).
- Drop 2: stdio transport + tool allowlist; introduces `core.MCPInstanceConfig` (§7.1, §5.1, §4.16, §7.2).
- Drop 3: scope binding + new tool inputs (§7.2).
- Drop 4: shadow graph + GDD primitives + `internal/service/graph_edit/` (§7.3, §6.2 line 191).
- Drop 5: tier shorthand + Tillsyn integration docs (§7.4).
- Drop 6 (DEFERRED): daemon mode (§7.5).

Cross-checks:
- **§5 line 148-153 axis table** lists "Drop introducing it" column: Transport=2, Tool list=2, Scope binding=3, Capability gating=4, Shadow graph=4. Matches §7.1-7.3.
- **§6.2 line 191** — `internal/service/graph_edit/` deferred to Drop 4. Matches §7.3.
- **§4.16 line 139** — extended in Drops 3-4. Matches §7.2-7.3.
- **§5.1 line 165** — Drops 2-4 each add join rules for their axes. Consistent.

**No sequencing drift.** **Audit clean.**

### D-10. Cross-section consistency (planner-side reading test)

A Phase 1.2 planner reading SKETCH.md top-to-bottom should resolve every load-bearing question unambiguously:

- **"What does Drop 1 deliver?"** → §1 + §2 + §6 (consistent: 7 service packages, pure refactor).
- **"Does Drop 1 introduce new types?"** → §4.16 + §5.1 + §6.1 + §7.2 + §6.5 (consistent: NO new types).
- **"What branch?"** → §2.6 (literal `` `main` ``).
- **"What sub-drop cut?"** → §6.7.6 + §6.7.9 + §6.8 (consistent: planner's call from α/β/γ; whichever cut, `internal/cli` package serialization mandatory).
- **"What's locked vs open?"** → §2.5 + §2.6 (locked) + §8 (6 open).
- **"How many tools?"** → §4.4 (16, enumerated).
- **"Which files does Drop 1 touch in `internal/cli`?"** → §6.7.6 line 253 + §6.7.9 line 256 + §6.8 line 264 + PLAN.md line 5 (all consistent: 5 mcp_*.go + tui_adapter.go + inspect.go + update.go).

No section contradicts another. **Audit clean.**

### D-11. Phase D summary

Round 6's six-axis audit (option-prescriptiveness, scope-narrowing, deictic, count-staleness, attribution-staleness, terminology-drift) is verified independently — all clean. Round 7 also checked three additional candidate axes (risk-narrowing, success-criteria drift, sequencing-staleness) + cross-section reading test — all clean except a minor non-load-bearing descriptive-vs-prescriptive mismatch in §6.7.1 (RiskNote 2 files vs AC 5 files — AC dominates as the gate).

**No remaining stale references found. No new findings.** **The propagation-orphan cycle is broken at round 6's catch.**

---

## Phase E — Memory-rule + adjacent-work

### `feedback_no_v2_naming.md` — clean

`v0.46.0` (mark3labs/mcp-go semver), `dgraph_v25.dql` (file path), `_R2 / _R3 / _R4 / _R5 / _R6 / _R7` (round-suffix per WORKFLOW.md), "Round N / round N" (round-numbering). No "v1 / v2 / version 1 / version 2" feature/API naming. **Clean.**

### `project_hylla_pre_mvp.md` — clean

§1 frames Hylla as "flexible primitives provider" — pre-MVP plumbing. §6.1 "Pure refactor. No behavior change." §7.5 explicitly labels Drop 6 "DEFERRED — out of MVP" with empirical (not time-bound) trigger criterion. No "release / GA / v1.0" framing anywhere. **Pre-MVP discipline intact.**

### `feedback_no_sycophancy_verify_first.md` — round-7 self-attack

The R5 falsification's self-attack on R4 D5 (override → Unmitigated) was the load-bearing application of this rule in round 5. R6 falsification F1's catch of the package-vs-file scope orphan is the load-bearing application in round 6. R7's job: am I over-claiming PASS?

Re-read each F1 site directly one more time:

- **§6.7.6 line 253**: "sub-drops sharing the `internal/cli` package — which Drop 1 touches via `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `tui_adapter.go` (per §6.4.2a), and `inspect.go` / `update.go` (per §6.4.3) — MUST serialize via explicit `blocked_by` per §6.7.9." Package-scope. Enumeration matches PLAN.md line 5 + §6.4.2(a) + §6.4.3 cross-cites. **Closed.**
- **§6.7.9 line 256**: "Drop 1's footprint inside the `internal/cli` package spans... `tui_adapter.go` (per §6.4.2a — TUI explorer rewire + `explorerMCPServer` deletion), and `inspect.go` / `update.go` (per §6.4.3 — CLI ingest re-route)... Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by`... Whichever cut: droplets sharing the `internal/cli` package MUST serialize via explicit `blocked_by`... For α / β where multiple sub-drops touch the same package, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally." Package-scope throughout. β characterization correct ("touch the same package", not "touch `mcp_tools.go`"). **Closed.**
- **§6.8 line 264**: "droplets touching the `internal/cli` package (mcp_*.go schema/handler files, `tui_adapter.go` for TUI rewire per §6.4.2a, `inspect.go` / `update.go` for CLI ingest re-route per §6.4.3) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`..." Package-scope + glob shorthand. **Closed.**

All three sites cleanly closed. **Not over-claiming PASS.**

Could I be missing an attack the falsification sibling will catch? Re-checking my Phase D audit: I covered 6 axes the orchestrator named + 3 candidate 7th axes (risk-narrowing, success-criteria drift, sequencing-staleness) + cross-section reading test. The §6.7.1 minor scope-mismatch I flagged is not load-bearing (AC at §6.5.4 dominates as the gate). **No silent over-claim detected.**

### `feedback_tillsyn_enforces_templates.md` — N/A

Sketch is on the Hylla side. Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern.

### Cascade-rule conflicts (`AGENT_CASCADE_DESIGN.md` re-check)

- **§2.1 droplet sizing**: §6.4.2(c) line 209 contingency clause has soft-stretch potential (R4 D7 Mitigated, R5/R6/R7 confirm). §6.5.5c grep AC is the gate. Not regressed.
- **§2.2 droplets-share-package serialization**: §6.7.6 line 253 + §6.7.9 line 256 + §6.8 line 264 all cite §2.2 + state package-scope rule. **Cascade rule honored — propagation orphan closed.**
- **§5.3 sub-drop decomposition mandate**: §6.7.6 line 249 ("Sub-drop decomposition is MANDATORY") + §6.8 line 264 carry the mandate. Compliant.

### DROP_2 cross-reference (project `PLAN.md` row 22) — clean

§2.6 line 93 references DROP_2's "rebuild on a new branch" wording from project `PLAN.md` row 22 verbatim. §11 line 400 references `github.com/evanmschultz/hylla@main` artifact_ref convention. Drop 1 lands on `main`; DROP_2 on its own new branch — no conflict.

### `_BLOCKERS.toml` discipline — N/A for sketch phase

Drop 1's `PLAN.md` line 4 reads `**Blocked by:** —` (no current blockers). The `_BLOCKERS.toml` discipline activates at Phase 1.2 planner subagent emit. Sketch-QA's job: ensure planner has correct guidance — Phase D verified §6.7.6 + §6.7.9 + §6.8 are all package-scope post-F1. **Sketch-phase compliance verified.**

### Phase E summary

No memory-rule or adjacent-work conflicts surfaced.

---

## Verdict synthesis

| Phase | Result |
|---|---|
| A — F1 closure (3 sites) + F2 closure | **Closed at all 3 sites; F2 closed (subsumed by F1)** |
| B — earlier-round closures | **All hold; no regressions** |
| C — new findings from R6 revisions | **None** |
| D — independent multi-axis propagation audit (6 stated axes + 3 candidate 7th axes + cross-section reading test) | **All clean; no new findings** |
| E — memory-rule + adjacent-work | **Clean** |

**Verdict: pass.** All five phases pass. F1's three-site fix landed cleanly. The orchestrator-side six-axis audit is verified independently. Three additional candidate 7th axes were checked — all clean. The convergence trajectory **4 → 5 → 2 → 1 → 1 → 1 → 0** lands at 0 unmitigated for round 7 if the falsification sibling agrees. **The propagation-orphan cycle is broken** at round 6's catch — no structural process change needed beyond what round 6 already adopted (the multi-axis audit checklist).

**Sketch is ready for Phase 1.2 planner spawn** pending dev sign-off on the six remaining open decisions in §8 (per §12 line 415).

---

## Hylla Feedback

**N/A — round was MD-only, no Go code under review.** Round 7's verification is entirely sketch-internal (R6 revision verification, prior-round closure re-check, six-axis propagation audit, candidate-7th-axis hunt, memory-rule sweep). All evidence-gathering used direct `Read` on `SKETCH.md` (chunked: lines 1-100, 100-210, 200-320, 320-419), `SKETCH_QA_PROOF_R6.md`, `SKETCH_QA_FALSIFICATION_R6.md`, `SKETCH_QA_FALSIFICATION_R5.md` (lines 1-50), drop's `PLAN.md`, and `AGENT_CASCADE_DESIGN.md` lines 40-160 (§2.2 line 50 + §5.3 line 144 + Phase 4/5 context). Per `CLAUDE.md` § "Code Understanding Rules" rule 3, non-Go markdown files use `Read` directly without a Hylla fallback miss to log. No `hylla_*` MCP queries were issued this round.

**Bash sandbox denials**: bash `grep` invocations attempted for cross-checking `internal/cli` references and `mcp_*.go` residual file-scope phrasing were denied this round (3 attempts: grep for `internal/cli` in SKETCH.md, grep for file-scope patterns, sed for AGENT_CASCADE_DESIGN.md §2.2 region). Also `wc -l` for line count succeeded (single bash call). Worked around via chunked `Read` (4 segments covering lines 1-419 of SKETCH.md) + targeted `Read` on AGENT_CASCADE_DESIGN.md lines 40-160. Adequate for sketch-QA scope. **Same environment artifact as rounds 2-3-4-5-6 — not a Hylla gap.**
