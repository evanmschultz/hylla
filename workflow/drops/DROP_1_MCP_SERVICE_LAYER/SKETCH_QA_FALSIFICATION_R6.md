# Drop 1 — SKETCH QA Falsification — Round 6

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (post-QA-round-5 revisions, 2026-05-09)
**Round-5 reference:** SKETCH_QA_FALSIFICATION_R5.md (verdict: fail; E1 unmitigated, D5 override; both closed in this revision per changelog line 7-8)

Round-5 fix (E1: §6.7.9 Mitigation rewritten option-agnostic) closed the option-α prescription cleanly — three options now treated symmetrically in the body of §6.7.9 line 249. Round-6 attacks the post-E1 sketch and lands **one fresh Unmitigated finding (F1)** on a different axis: the E1 fix retained the pre-existing **file-scope** framing (`mcp_*.go` literally) instead of moving to **package-scope** (`internal/cli`) as `AGENT_CASCADE_DESIGN.md §2.2` actually requires. The narrowing now misses two non-`mcp_*.go` files in the same `internal/cli` package (`tui_adapter.go`, `inspect.go`) that Drop 1 explicitly edits per §6.4.2(a) + §6.4.3. Same propagation-orphan failure mode the prior rounds chased — surfaced by the E1 fix itself, not by some downstream section.

R5's own override prescription used package-scope phrasing ("droplets sharing the `internal/cli` Go package (across or within sub-drops)"), but the applied fix retained file-scope (`mcp_*.go`). The orchestrator-side propagation audit per round-5 changelog line 9 verified α-prescriptive language is gone but did not check whether the §2.2 invariant (package-level) was being narrowed to file-level by the §6.7.9/§6.8/§6.7.6 phrasing.

Trajectory: 4 → 5 → 2 → 1 → 1 → 1. Pattern not yet broken — each round closes one orphan and surfaces another. Round 7 should be the first round with 0 unmitigated if F1's surgical fix lands. If round 7 finds yet another residual, the propagation-orphan cycle is endemic and a structural process change (e.g. a "package-vs-file scope re-check" sub-step inside Phase 3 propagation audits) is warranted.

---

## New attacks (round 6)

### F1 — §6.7.9 + §6.8 + §6.7.6 closing line all narrow `AGENT_CASCADE_DESIGN.md §2.2`'s package-level rule to `mcp_*.go` files; misses `tui_adapter.go` + `inspect.go` in the same `internal/cli` package (Drop 1 explicitly edits both)
- **Severity:** major
- **Sketch target:** §6.7.9 line 249 (Mitigation, post-E1: *"Whichever cut: droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize via explicit `blocked_by`..."*); §6.8 line 257 (ContextBlock: *"droplets touching `internal/cli/mcp_*.go` (the shared schema-and-handler files) MUST be serialized..."*); §6.7.6 line 246 closing (*"Whatever the cut, sub-drops sharing `internal/cli/mcp_*.go` edits MUST serialize via explicit `blocked_by` per §6.7.9."*).
- **Attack:** `AGENT_CASCADE_DESIGN.md §2.2` line 50 reads: *"**Droplets sharing a package**: serialize with explicit `blocked_by` between them. A package is a single compile unit; parallel builders on the same package would trip over each other's test runs."* Package-level rule, not file-level. The §6.7.9 first half captures this correctly: line 249 first sentence reads *"Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by` (a Go package is one compile unit; parallel builders trip over each other's `mage checkPkg <pkg>` runs)"* — package-level. **But the Mitigation half (last sentence) narrows back to `mcp_*.go` files.** Same narrowing in §6.8 and §6.7.6 closing.
  - Counter-scenario 1 (load-bearing): Drop 1's §6.4.2(a) line 200 says *"the translation from `args map[string]any` to typed request structs becomes a small per-op helper in `tui_adapter.go`"* — Drop 1 explicitly edits `internal/cli/tui_adapter.go`. Drop 1's §6.4.3 line 204 says *"`Runner.runInspect` and `Runner.runUpdate` call `internal/service/ingest/Service` directly"* — Drop 1 explicitly edits `internal/cli/inspect.go` (per §4.11 line 127, `Runner.runInspect` lives in `internal/cli/inspect.go`). Both files are in `internal/cli`, the same Go package as `mcp_*.go`. Per §2.2, droplets editing `tui_adapter.go` and droplets editing `mcp_*.go` MUST serialize. **§6.7.9/§6.8/§6.7.6 line-by-line text does not say this.** A planner reading those sections to understand the serialization constraint sees only `mcp_*.go` and could let `tui_adapter.go` droplet run in parallel with an `mcp_search.go` droplet — both compile against `internal/cli`, both trigger `mage checkPkg internal/cli`, both race.
  - Counter-scenario 2 (option β specifically): per §6.7.6 line 244, β has 5 sub-drops one per source file, plus the rewiring sub-drop for `mcp_tools.go`. If a sub-drop "by source file" decomposition assigns `tui_adapter.go` rewiring (per §6.4.2(a)) to Sub-drop 6 and `mcp_search.go` extraction to Sub-drop 1, both sub-drops execute droplets in `internal/cli`. The planner reading §6.7.9 sees "droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize" — strictly speaking, neither `tui_adapter.go` nor a future `mcp_search.go` droplet is the file the rule names if the planner reads narrowly. Per §2.2, both serialize anyway because they share the package. But §6.7.9's text doesn't say "package"; it says `mcp_*.go` files. Planner under deadline pressure → potential mis-decomposition.
  - Counter-scenario 3 (Phase 1 of γ): per §6.7.6 line 245, γ Phase 1 has "service-package skeletons (parallel droplets, one per package, no shared-file edits)." This is fine — Phase 1 droplets create NEW packages (`internal/service/<domain>/`), each its own package, no `internal/cli` package shared. Phase 2 of γ has "handler rewiring (serialized droplets editing `mcp_tools.go`, `mcp_ingest.go`)." But γ Phase 2 also implicitly needs to edit `tui_adapter.go` (per §6.4.2(a)) and `inspect.go` (per §6.4.3) — those rewires are part of the "thin transport-shape wrapper" pass. §6.7.6 line 245's γ description names only `mcp_tools.go, mcp_ingest.go` — also file-narrowed. So γ Phase 2's actual scope is `internal/cli` package-wide, but §6.7.6 + §6.7.9 + §6.8 together describe it as `mcp_*.go`-only.
  - Cross-section integrity: §6.4.2(a) edits `tui_adapter.go` (per "small per-op helper in `tui_adapter.go`"); §6.4.3 edits `inspect.go` (per `Runner.runInspect` callsite); both are in `internal/cli` per §4.11/§4.12 evidence cites. The serialization sections (§6.7.9/§6.8/§6.7.6) describe only `mcp_*.go`. Cross-section inconsistency: **what Drop 1 actually edits ≠ what the serialization rule describes.**
  - This is a **NEW propagation orphan from the E1 fix itself.** R5's prescription used package-scope ("droplets sharing the `internal/cli` Go package (across or within sub-drops)") but the applied fix retained file-scope (`mcp_*.go`). The orchestrator-side propagation audit (round-5 changelog line 9) checked α-prescriptive wording but not file-vs-package scope. This is the same propagation-orphan failure mode as C2 (round 3), D1 (round 4), E1 (round 5): a fix at site X retains a wording quirk that contradicts an upstream/cited rule at site Y. Specifically: round-5 fixed §6.7.9's α-prescription but retained the round-1 A10 file-scope framing.
  - Note on the §6.7.9 first-sentence rescue: §6.7.9 line 249's FIRST sentence states the package-level rule correctly ("droplets sharing a package MUST have explicit `blocked_by`"). A planner reading the full paragraph would recover. But the Mitigation sentence (the actionable guidance) is the part the planner uses for sub-drop decomposition decisions. The prose-level disagreement between the first-sentence invariant and the last-sentence Mitigation is itself a planner-input ambiguity.
- **Evidence:**
  - SKETCH.md §6.7.9 line 249 — full text quoted above (Mitigation = file-scope).
  - SKETCH.md §6.8 line 257 — *"droplets touching `internal/cli/mcp_*.go`"* (file-scope).
  - SKETCH.md §6.7.6 line 246 closing — *"sub-drops sharing `internal/cli/mcp_*.go` edits"* (file-scope).
  - AGENT_CASCADE_DESIGN.md §2.2 line 50 — *"Droplets sharing a package: serialize with explicit `blocked_by`"* (package-scope, the canonical rule).
  - SKETCH.md §6.4.2(a) line 200 — Drop 1 edits `tui_adapter.go`.
  - SKETCH.md §6.4.3 line 204 — Drop 1 edits `inspect.go` (callsite for `Runner.runInspect`).
  - SKETCH.md §4.11 line 127 — `inspect.go` lives in `internal/cli/`.
  - SKETCH.md §4.12 line 128 — `tui_adapter.go` lives in `internal/cli/`.
  - SKETCH_QA_FALSIFICATION_R5.md line 28 (E1 prescription) — used package-scope phrasing.
  - SKETCH.md changelog line 9 — orchestrator audit checked α-prescription but did not check file-vs-package scope.
- **Status:** Unmitigated.
- **Required revision:** apply package-scope phrasing consistently across all three sections.
  - §6.7.9 line 249 last sentence — replace *"Whichever cut: droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize via explicit `blocked_by` — recorded inline in the relevant `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger." For α / β where multiple sub-drops touch `mcp_tools.go`, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally."* with: *"Whichever cut: droplets sharing the `internal/cli` Go package (across or within sub-drops, including any of `mcp_*.go`, `tui_adapter.go`, `inspect.go`, `update.go`, or any other file in `internal/cli`) MUST serialize via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2` — recorded inline in the relevant `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger." For α / β where multiple sub-drops touch the same package, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally."*
  - §6.8 line 257 — replace *"droplets touching `internal/cli/mcp_*.go` (the shared schema-and-handler files) MUST be serialized..."* with: *"droplets touching `internal/cli` (any file — `mcp_*.go`, `tui_adapter.go`, `inspect.go`, `update.go`, etc.) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`..."*
  - §6.7.6 line 246 closing — replace *"Whatever the cut, sub-drops sharing `internal/cli/mcp_*.go` edits MUST serialize..."* with: *"Whatever the cut, sub-drops sharing `internal/cli` package edits (any file in that directory) MUST serialize via explicit `blocked_by` per §6.7.9."*
  - Three surgical text edits. Closes the package-vs-file scope orphan and aligns sketch text with `AGENT_CASCADE_DESIGN.md §2.2`'s actual rule.

### F2 — Round-5 changelog "trajectory: 4 → 5 → 2 → 1 → 1; round 6 expected to land 0" prediction is contradicted by F1 above
- **Severity:** nit (subsumed by F1's fix)
- **Sketch target:** changelog line 11 (round-5 trajectory claim).
- **Attack:** the round-5 changelog at line 11 predicted "round 6 expected to land 0 if the propagation-orphan cycle is broken." F1 above shows round 6 lands 1 — the cycle is not yet broken. The prediction is contradicted.
  - Counter-counter: round-5 changelog at line 11 said *"if the propagation-orphan cycle is broken"* — conditional, not absolute. Since the cycle is NOT yet broken, the prediction holds vacuously (the conditional's antecedent is false). So the prediction is technically not "contradicted" — it's just the conditional's antecedent didn't hold yet.
  - Cost of confusion: a future round-7 reader looking at the round-5 changelog might infer round 6 was expected to land 0 and round 6 actually landed 1 — interpreting it as a prediction failure. But the conditional framing makes this misreading recoverable. Mitigated by changelog framing precision.
  - The R4-changelog-style discipline (no trajectory prediction in the round-5 fix changelog, just the trajectory record) would be cleaner. But round-5 changelog DID add the prediction. R4's wisdom (don't predict) was abandoned by R5's optimism.
  - Once F1's fix lands, round 7 should land 0. If it doesn't, F2 escalates from nit to major.
- **Evidence:** SKETCH.md changelog line 11; F1 above.
- **Status:** Mitigated (subsumed by F1's fix; the trajectory will resume converging once F1 closes).
- **Required revision:** none beyond F1's required revision. Optional: future changelogs avoid trajectory predictions per R4's discipline (D4 Accepted holds).

---

## Re-attack of round-5 fix (E1)

| Round-5 fix | Genuinely closed? | Notes |
|---|---|---|
| E1 (§6.7.9 option-agnostic) | **Partially.** The α-prescriptive prose IS gone — three options treated symmetrically in line 249. **But** the fix retained the pre-existing file-scope framing (`mcp_*.go`) instead of moving to package-scope (`internal/cli`) as R5's own prescription stated and as `AGENT_CASCADE_DESIGN.md §2.2` line 50 actually requires. F1 above formalizes the residual. The α-axis is closed; the file-vs-package-axis is now the open propagation orphan. | Per-option clarification ("for α / β where multiple sub-drops touch `mcp_tools.go`, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally") is option-aware and accurate as written, but file-scoped. |

**Side-attack on the per-option clarification.** Reading the new sentence: *"For α / β where multiple sub-drops touch `mcp_tools.go`, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally."*
- α (line 243): "every sub-drop edits shared `internal/cli/mcp_tools.go` handlers" → multiple sub-drops touch `mcp_tools.go`. Accurate.
- β (line 244): "5 sub-drops, one per `mcp_*.go` source file (`mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_tools.go` rewiring, `mcp_ingest.go`). Each sub-drop owns one source file's extraction." → only ONE of 5 sub-drops in β touches `mcp_tools.go` (the rewiring sub-drop). The other 4 own different source files. **Inaccurate on β specifically.** β's serialization is at the `internal/cli` package level (all 5 sub-drops share `internal/cli`), not at the `mcp_tools.go` file level.
- γ: "Phase 1: service-package skeletons (parallel droplets, one per package, no shared-file edits). Phase 2: handler rewiring (serialized droplets editing `mcp_tools.go`, `mcp_ingest.go`)." Phase 2 serializes — accurate. But the description "the rewiring phase serializes internally" is correct for γ Phase 2.

Per-option clarification is α-correct + γ-correct + **β-incorrect**. β doesn't have multiple sub-drops touching `mcp_tools.go`; it has multiple sub-drops touching `internal/cli` package. F1's required revision (move to package-scope) closes the β mischaracterization too — reframing as "sub-drops touching the same package" is accurate for all three options.

**Cross-sketch package-scope sweep.** Searched the full SKETCH.md (visual scan from full Read) for sites that should reference `internal/cli` package serialization but reference only `mcp_*.go` files:
- §6.7.6 line 246 closing: file-scoped. F1.
- §6.7.9 line 249 Mitigation: file-scoped. F1.
- §6.8 line 257: file-scoped. F1.
- §11 References: cite-specific paths (e.g. `internal/cli/mcp.go:165-168`), not serialization rules. OK.
- All other sections: no serialization-rule wording. Clean.

Three sites all need the same package-scope fix. F1's required revision lists all three.

---

## Independent propagation audit

(Don't trust orchestrator's audit at round-5 changelog line 9. Independent visual scan of the full SKETCH.md.)

### α-prescriptive sub-drop language ("one sub-drop per", "the planner SHOULD prefer", "MANDATES sub-drop")
- Visual scan of full sketch:
  - §6.7.6 line 242: *"Sub-drop decomposition is MANDATORY; the cut is the planner's call."* — option-agnostic, not α-prescriptive. Clean.
  - §6.7.6 line 242 (continued): *"7 new packages exceeds the 1-package threshold and MANDATES sub-drop decomposition"* — caps "MANDATES" is about the requirement to decompose into sub-drops AT ALL, not about which option to choose. Reading the full sentence: it's the threshold-trigger justification, not an α-prescription. Clean.
  - §6.7.6 line 243 (α): *"every sub-drop edits shared `internal/cli/mcp_tools.go` handlers"* — describes α's behavior, not prescribing α. Clean.
  - §6.7.6 line 245 (γ): *"Maximizes parallelism on Phase 1; tightest sequencing on Phase 2."* — describes γ. Clean.
  - §6.7.6 line 246: *"The planner determines the optimal cut at Phase 1.2 given the shared-file serialization constraint per §6.7.9 + the cascade design's 'depth driven by domain, not constant' rule"* — option-agnostic. Clean.
  - §6.7.9 line 249 Mitigation: *"per §6.7.6, sub-drop decomposition is required and the planner picks the cut (α / β / γ). Whichever cut: droplets touching..."* — option-agnostic on the cut, but file-scope-narrowed (F1). The α-prescription axis is clean; the file-vs-package axis is F1.
  - §6.8 line 257: *"the planner determines the optimal cut from options α (by service package) / β (by source file) / γ (two-phase)"* — option-agnostic. Clean on α-axis; file-scoped on serialization (F1).
- **No α-prescriptive language remains.** R5 fix's α-axis is genuinely closed. The orchestrator's audit was accurate on this axis.

### Deictic branch references ("current branch", "this branch", "active branch", "working branch")
- §2.6 line 86: *"Drop 1 lands on `main`. ... Drop 1's service-layer extraction stands alone on `main`; the rebuild branch is DROP_2's territory."* — literal `` `main` ``. Clean.
- Changelog line 7 (round-5 fix description): does not contain "current branch" — describes the round-5 E1 fix, not the round-4 D1 fix. Clean.
- Changelog line 15 (round-4 D1 description): *"§2.6 said 'current branch'..."* — historical quote of pre-D1 wording. Audit-trail integrity preserved.
- Changelog line 23 (round-3 C2 description): *"B7's resolution ('Drop 1 lands on current branch; DROP_2 is independent' — dev statement)..."* — historical quote. OK.
- Changelog line 35 (round-2 B7 description): *"DROP_2 branching ambiguity. Dev clarified DROP_2 is independent; Drop 1 lands on current branch."* — historical quote. OK.
- §3 / §4 / §6 / §7 / §8 / §11 sections: no deictic branch references. Clean.
- **Sweep clean** on deictic-branch axis. Same conclusion as R5's E2 (Mitigated).

### v-naming ("v1", "v2", "version 1", "version 2")
- `v0.46.0` (mark3labs/mcp-go semver) — library version. OK.
- `dgraph_v25.dql` — file path. OK.
- `_R2 / _R3 / _R4 / _R5 / _R6` — round suffix per `WORKFLOW.md` convention. NOT version naming.
- "Round 1 / Round 2 / round-3 / round-4 / round-5" — round-numbering. NOT version naming.
- "Drop 1 / Drop 2 / DROP_2 / Drops 3-4" — drop identifiers. NOT version naming.
- No "v1 / v2 / version 1 / version 2" feature/API naming detected anywhere in the sketch. Clean.

### Stale tool counts ("15 tools", "8 tools", any number that disagrees with "16 tools")
- §4.4 line 114: *"16 tools registered as a static hard-coded sequence"* — matches the 16-bullet enumeration immediately below. Clean.
- No "15 tools" / "8 tools" anywhere in the sketch. Clean.

### Stale package counts ("8 packages", "8 service packages", `dql/`)
- §2.5 line 86: *"7 new packages at `internal/service/{search,artifact,refs,nav,node,run,ingest}/`"* — 7 packages, no `dql/`. Clean.
- §6.2 line 171-181: package layout shows 7 packages (search, artifact, refs, nav, node, run, ingest). Clean.
- §6.2 line 186: *"No separate `dql/` package — `handleDQLQuery` is small and shares the search package's DI surface."* — explicitly explains why `dql/` was dropped. Clean.
- §6.5.1 line 208: *"7 service packages exist at `internal/service/{search,artifact,refs,nav,node,run,ingest}/`"* — 7 packages. Clean.
- §6.7.6 line 242: *"7 new service packages"* — 7. Clean.
- §10 / §11: no package counts. Clean.
- No stale "8 packages" or `dql/`-as-package references. Clean.

### `MCPInstanceConfig` Drop-1 attribution ("Drop 1 introduces the type", "Drop 1 already introduces")
- §4.16 line 132: *"introduced in Drop 2 per §5.1; extended in Drops 3-4. Drop 1 introduces NO new config types"* — Drop 2 attribution. Clean.
- §5.1 line 158: *"Drop 1 introduces NO new types and NO new axes — pure refactor. The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig`..."* — Drop 2 attribution. Clean.
- §7.2 line 281: *"Extend `core.MCPInstanceConfig` with scope + capability + shadow fields. Drop 2 introduces the type with transport + tool-list fields..."* — Drop 2 attribution. Clean.
- No Drop-1 attribution for `MCPInstanceConfig` anywhere. Clean.

### Pre-A4-lock framing ("flat package", "8.6 open decision")
- §2.5 line 86: *"The flat-package alternative was considered and rejected"* — historical justification text, post-A4 lock framing. OK.
- §8 line 322: *"Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)"* — explicit count update + lock cite. OK.
- §8.1-8.6 enumeration: tool-name dot/underscore, capability tier names, shadow auto_cleanup, mutation tool naming, user-supplied bound-param values, CLI-flag vs env-var support. By-domain is NOT in the open decisions list. Clean.
- No active "flat package" framing as a viable choice. Clean.

### NEW orphans (not on the orchestrator's checklist)
- **F1** above — file-scope vs package-scope serialization framing in §6.7.9/§6.8/§6.7.6. **Not on the orchestrator's audit checklist.** This is the orphan the orchestrator missed.

---

## All-prior-rounds verdict integrity

| Attack | Round | Original verdict | Current state |
|---|---|---|---|
| A1 (TUI 4 roles) | 1 | UNMITIGATED → fixed | **Closed.** §6.4.2 (a/b/c/d) + ACs 6.5.5a-d + integration test 6.6.9 + RiskNote 6.7.8 all present. |
| A2 (orthogonality) | 1 | UNMITIGATED → fixed | **Closed.** §5 line 137 ("five independent axes ... fail-loud at instance startup"). §5.1 join-validation rule list (5 rules + bidirectional lead-in) intact. |
| A4 (decision smuggling) | 1 | UNMITIGATED → fixed | **Closed.** §2.5 line 86 lock present. §8 line 322 says "Six gating decisions." |
| A10 (`_BLOCKERS.toml`) | 1 | UNMITIGATED → fixed | **Compromised by F1 above.** §6.8 ContextBlock + §6.7.9 RiskNote present, but **both narrow §2.2's package-level rule to `mcp_*.go` files**. R5 line 134's "intact and option-agnostic" claim about §6.8 was accurate on the option-axis but missed the file-vs-package scope axis. F1 formalizes the residual. The cascade-rule-§2.2 cite is correct, but the prose narrows the rule. **A10 is reopened on the package-scope axis.** |
| B1 + B9 (`MCPInstanceConfig` smuggling) | 2 | UNMITIGATED → fixed | **Closed.** §4.16 / §5.1 / §7.2 all attribute type intro to Drop 2. §6.8 ContextBlocks carry no `MCPInstanceConfig` block. Cross-section consistency intact. |
| B2 (Shadow × Tool list) | 2 | UNMITIGATED → fixed | **Closed.** §5.1 rule 4 with explicit symmetric inverse + bidirectional lead-in. |
| B4 (sub-drop cut) | 2 | UNMITIGATED → fixed | **Compromised by F1 above.** §6.7.6 three options α/β/γ + planner-determines framing intact. **But §6.7.6 line 246 closing narrows §2.2's package-level rule to `mcp_*.go` files.** Per-option clarification on β is also inaccurate (only one of 5 β sub-drops touches `mcp_tools.go`; all 5 touch `internal/cli`). F1 reopens B4 on the package-scope axis. |
| B7 (DROP_2 branching) | 2 | RESOLVED by dev → propagation gap (C2) → fix (D1) | **Closed.** §2.6 declares branch policy with literal `` `main` `` lock. |
| C1 (§7.2 stale `MCPInstanceConfig` claim) | 3 | UNMITIGATED → fixed | **Closed.** §7.2 line 281 attributes type intro to Drop 2; consistent with §5.1 and §4.16. |
| C2 (B7 → §2.6 propagation) | 3 | UNMITIGATED → wording gap (D1) → fix | **Closed.** §2.6 with literal `` `main` ``. |
| C3 (rule-list bidirectional lead-in) | 3 | Mitigated → fix landed | **Closed.** §5.1 line 142 "All rules below are bidirectional" lead-in present. |
| C5 (§4.16 forward-looking) | 3 | Mitigated → fix landed | **Closed.** §4.16 line 132 forward-pointer + Drop 1 disclaimer. |
| D1 (§2.6 deictic "current branch") | 4 | UNMITIGATED → fixed | **Closed.** §2.6 with literal `` `main` ``. |
| E1 (§6.7.9 α-prescriptive) | 5 | UNMITIGATED → fixed | **Partially closed.** α-axis closed (Mitigation no longer prescribes one option); file-vs-package-scope axis newly opened (F1). E1's α-axis is genuinely closed; F1 is a different axis surfaced by the same fix. |
| D5 R4 override (§6.7.6 β option-framing residual) | 5 | OVERRIDE → Unmitigated, subsumed by E1 | **Partially closed.** Per E1's α-axis closure — β's option-framing-as-symptom-of-α-orphan is gone. **But F1 reveals β has its own residual**: §6.7.6's per-option text on β (line 244) is accurate as written, but §6.7.9's per-option clarification on β ("for α / β where multiple sub-drops touch `mcp_tools.go`") is inaccurate (only one β sub-drop touches `mcp_tools.go`). The β-mischaracterization is part of the file-vs-package scope orphan F1 closes. D5's package-scope dimension is reopened by F1. |

**Summary**: A1/A2/A4/B1+B9/B2/B7/C1/C2/C3/C5/D1 fully closed. A10 + B4 + E1 + D5 partially compromised by F1's package-vs-file scope orphan — all the same axis. The α-axis is closed across all five rounds; the file-vs-package-scope axis is newly opened by round-6 F1.

**Round 6 verdict is `fail` because of F1.** F1 is a single conceptual issue (file-scope vs package-scope) manifesting at three sites (§6.7.9, §6.8, §6.7.6 closing). One required revision sentence per site, three surgical edits total.

---

## Memory-rule + adjacent-work conflicts

### `feedback_no_v2_naming.md` — clean
- Visual scan: `v0.46.0` (mark3labs/mcp-go semver — library version, OK), `dgraph_v25.dql` (file path, OK), `_R2 / _R3 / _R4 / _R5 / _R6` (round numbering per `WORKFLOW.md`), "Round N" / "round N" prose. No "v1 / v2 / version 1 / version 2" feature/API naming.
- Round-tagging vs version-tagging: round numbers (1-6) are ordinal sequence within QA naming. Not a re-version of any concept. Clean.

### `project_hylla_pre_mvp.md` — clean
- §1 frames Hylla as a "flexible primitives provider" — pre-MVP plumbing.
- §6.1 line 166: *"Pure refactor. No behavior change."* — local invariant, pre-MVP-compatible.
- §10 (out-of-scope) lists future drops without invoking shipped-product vocabulary.
- §2.6 / §11 reference DROP_2's "rebuild on a new branch" framing — DROP_2's territory, Drop 1 ≠ rebuild. Memory rule applies to DROP_2 framing, not Drop 1. Clean.

### `feedback_no_sycophancy_verify_first.md` — round-6 self-attack
- Round 6 attacks the round-5 E1 fix and the orchestrator's audit directly via F1.
- **Was E1 over-flagged in round 5?** Re-checking R5 E1 prescription: *"droplets sharing the `internal/cli` Go package (across or within sub-drops) MUST serialize via explicit `blocked_by`"* — package-scope. R5's prescription was correct. The applied fix in round-5 changelog line 7 used file-scope (`mcp_*.go`) instead of package-scope (`internal/cli`). So R5's E1 attack was correctly flagged; the round-5 revision applied the fix in a narrowed form. F1 is the residual the narrowed fix introduces. **Not a sycophancy issue — a fix-application precision issue.**
- **Was F1 over-flagged in round 6?** Re-checking F1: §6.7.9 line 249 last sentence reads *"droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize"*. AGENT_CASCADE_DESIGN.md §2.2 line 50 reads *"Droplets sharing a package: serialize with explicit `blocked_by`"*. §6.7.9 says files; §2.2 says package. Different scopes. §6.4.2(a) edits `tui_adapter.go`; §6.4.3 edits `inspect.go`. Both are in `internal/cli`. So the file-scope phrasing in §6.7.9/§6.8/§6.7.6 fails to cover edits Drop 1 explicitly makes. F1 is correctly flagged.
- **Was the orchestrator's audit incomplete?** Round-5 changelog line 9 lists checked patterns: α-prescriptive wording, deictic branches, v-naming, tool counts, package counts, MCPInstanceConfig Drop-1 attribution. **The audit checklist did not include "file-scope vs package-scope" of the `_BLOCKERS.toml` rule cite.** The audit verified what it set out to verify; it didn't cover the dimension F1 addresses. The audit's "Result: only E1 (line 241) found" claim is accurate within the checklist scope, but F1 is outside the checklist. **The audit was complete-as-defined but not exhaustive of all propagation-orphan axes.**
- **Round-5 verdict integrity**: round 5's E1 attack was correctly flagged at the α-prescription axis. Round 5's D5 override was correctly flagged. Round 5's other findings (E2 Mitigated, E3 Accepted, E4 Mitigated subsumed) hold under round-6 re-attack — visual confirmation in the propagation audit above. The orchestrator-side audit was sound on every axis it checked; F1 is an axis it didn't check.

### `feedback_tillsyn_enforces_templates.md` — N/A
- Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern.

### Cascade-rule conflicts (`AGENT_CASCADE_DESIGN.md` re-check)
- **§2.1 droplet sizing**: §6.4.2(c) line 202 contingency clause has soft-stretch potential (D7 Mitigated, holds). §6.5.5c grep AC is the gate.
- **§2.2 droplets-share-package serialization**: §6.7.9 line 249 first half (the invariant) is package-scope and correctly states the rule per §2.2. **§6.7.9 line 249 Mitigation half (the actionable guidance) is file-scope** — F1 finding. §6.8 line 257 is file-scope — F1. §6.7.6 line 246 closing is file-scope — F1. The cascade rule is honored conceptually in the §6.7.9 first sentence; the actionable Mitigation prose narrows it. **Three sites need package-scope phrasing.**
- **§5.3 sub-drop decomposition mandate**: §6.7.6 line 242 (*"Sub-drop decomposition is MANDATORY"*) + §6.8 line 257 carry the mandate. Compliant.
- **Section labels (a/b/c/d)**: §6.5.5 sub-letters each have explicit grep / integration-test verification. Compliant.

### DROP_2 cross-reference — clean
- §2.6 references DROP_2's "rebuild on a new branch" wording from project `PLAN.md` row 22 verbatim. §11 line 384 cites the artifact_ref `github.com/evanmschultz/hylla@main`. Consistent cross-reference chain.

---

## Convergence trajectory + claim audit

| Round | Unmitigated | New attacks | Cumulative scope |
|---|---|---|---|
| 1 | 4 (A1, A2, A4, A10) | 9 findings | First-draft sketch attack surface |
| 2 | 5 (B1, B2, B4, B7, B9) | 5 new + round-1 closed | Type-intro smuggling + sub-drop cut + branch ambiguity |
| 3 | 2 (C1, C2) | 4 new + round-2 closed | Cross-section propagation orphans (§7.2 stale + §2.6 missing) |
| 4 | 1 (D1) | 7 new + round-3 closed | Wording-precision residual on round-3 §2.6 fix |
| 5 | 1 (E1) + 1 R4 override (D5) | 4 new + round-4 partially closed | Propagation orphan from round-2 B4 fix at §6.7.9 (option-α prescription axis) |
| 6 | 1 (F1) — package-vs-file scope of `_BLOCKERS.toml` rule | 2 new + round-5 partially closed (E1 α-axis genuinely closed; F1 reopens A10/B4/E1/D5 on a different axis) | Propagation orphan from round-1 A10 + round-5 E1's narrowed fix at §6.7.9 / §6.8 / §6.7.6 (file-scope-vs-package-scope axis) |

**Trajectory analysis**: 4 → 5 → 2 → 1 → 1 → 1. The cycle has not yet broken — each round closes one orphan and surfaces another on a different axis. Round 6's F1 is on a NEW axis (file-vs-package scope) that no prior round flagged because every prior round's Mitigation framing inherited the round-1 A10 file-scope wording without questioning it. The round-5 E1 fix exposed the file-scope issue by removing the option-α prescription that had previously concealed it.

**Cross-attack on the convergence claim**: are there NEW attack surfaces the cumulative revisions opened that haven't been audited yet?
- **§2.5 (round-1 A4 lock)**: stable. No new opened surface.
- **§2.6 (round-3 C2 add + round-4 D1 fix)**: post-D1 fix internally consistent. No new opened surface.
- **§4.16 (round-3 C5 reframe)**: stable. No new opened surface.
- **§5.1 (round-2 B2 + round-3 C3 lead-in)**: stable. No new opened surface.
- **§6.4.2 (round-1 A1 expand + round-2 B5 sub-letters)**: stable. **But the §6.4.2(a) `tui_adapter.go` edit + §6.4.3 `inspect.go` edit are now load-bearing evidence for F1** — they show Drop 1's actual edit footprint extends beyond `mcp_*.go`.
- **§6.7.6 (round-2 B4 softening)**: round-6 F1 finds the closing line's file-scope narrowing. **One opened surface.**
- **§6.7.9 (round-1 A10 add + round-5 E1 rewrite)**: round-6 F1 finds the Mitigation half's file-scope narrowing. **The opened surface.**
- **§6.8 ContextBlocks (round-1 A10 + round-2 B1+B9 delete)**: round-6 F1 finds the `_BLOCKERS.toml` ContextBlock's file-scope narrowing. **The opened surface.**
- **§7.2 (round-3 C1 rewrite)**: stable. No new opened surface.
- **§8 (round-1 A4 renumber + count update)**: stable. No new opened surface.

**Conclusion**: cumulative revisions opened exactly one new conceptual surface that round 6 catches — package-scope vs file-scope of the `_BLOCKERS.toml` serialization rule. Three sites all need the same package-scope phrasing. F1's surgical fix (three sentence rewrites) closes it.

**Endemic-cycle hypothesis**: trajectory is 4 → 5 → 2 → 1 → 1 → 1. After 6 rounds the propagation-orphan failure mode is still active. Hypothesis: the failure mode is **structural** rather than agent-skill-bound. Each round of fixes either retains or surfaces a new wording orphan on a different axis. If round 7 (after F1's fix) lands 0 or also lands 1+, that distinguishes:
- Round 7 = 0: F1 was the last orphan on this sketch. Cycle broken on round 6's catch.
- Round 7 ≥ 1: cycle is endemic. Recommend a structural process change at the orchestrator level — e.g. a "cumulative-revision propagation audit" sub-step inside Phase 3 that explicitly enumerates all axes (option-prescriptiveness, scope-narrowing, deictic, count-staleness, attribution-staleness, terminology-drift, etc.) before each round of QA spawns. The current orchestrator audit checks named patterns but doesn't enumerate the dimension space.

---

## Summary

- **Unmitigated (1 + 1 axis-reopens)**: F1 (§6.7.9 + §6.8 + §6.7.6 closing all narrow §2.2's package-level rule to `mcp_*.go` files; misses `tui_adapter.go` + `inspect.go` in same `internal/cli` package, both edited by Drop 1 per §6.4.2(a) + §6.4.3 — propagation orphan from round-1 A10 file-scope framing that round-5 E1 fix exposed by removing the α-prescription concealment). **Plus**: A10 + B4 + E1 (α-axis) + D5 (R4 override) all partially reopen on the package-scope axis — same conceptual issue as F1, three sites need the same fix.
- **Mitigated (1)**: F2 (round-5 changelog "trajectory: round 6 expected to land 0" prediction — conditional framing rescues; subsumed by F1's fix).
- **Accepted (0)**: none new.

**Verdict: fail.** One Unmitigated attack lands at major severity:

- **F1** is a load-bearing planner-input gap. The Phase 1.2 planner subagent reading §6.7.9/§6.8/§6.7.6 closing for serialization guidance sees `mcp_*.go` file-scope only; could let droplets editing `tui_adapter.go` (per §6.4.2(a)) and droplets editing `mcp_*.go` files run in parallel even though §2.2 mandates serialization at the package level. Both files compile against `internal/cli`; both trigger `mage checkPkg internal/cli`; parallel builders race per the §2.2 rule the sketch's first-sentence invariant correctly cites.
- **Surgical 3-sentence fix** to §6.7.9 line 249 Mitigation, §6.8 line 257, and §6.7.6 line 246 closing — replace `mcp_*.go` file-scope phrasing with `internal/cli` package-scope phrasing per F1's required revision.

**Round-5 fix for E1 closed the α-axis cleanly.** R5 verdict labels (E2 Mitigated, E3 Accepted, E4 Mitigated subsumed) all hold under round-6 re-attack. R5's D5 override was correct on the α-axis; F1 reopens D5 on the package-scope axis (different dimension).

**All prior-round attacks closed except A10/B4/E1/D5 partial residuals at §6.7.9/§6.8/§6.7.6 closing on the package-scope axis** — F1's three-site fix closes all of them simultaneously.

**Round-6 progress vs round 5**: round 5 had 1 Unmitigated (E1, α-axis propagation orphan); round 6 has 1 Unmitigated (F1, package-vs-file-scope propagation orphan, surfaced by E1's fix). Pattern: each round catches some orphans, surfaces or introduces new ones on a different axis. **Round 7 should land 0 unmitigated** if F1's three-sentence fix lands. If round 7 surfaces yet another residual on yet another axis, the propagation-orphan failure mode is endemic and a structural process change (e.g. multi-axis propagation audit checklist) is warranted at the orchestrator level.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback.

**N/A — round was MD-only, no Go code under review.** The round-6 attack surface is entirely sketch-internal cross-section consistency, propagation-orphan detection, round-5-fix re-attack, R5 self-flagged-label re-attack, memory-rule re-checks, and convergence-claim auditing. All evidence-gathering used direct `Read` on `SKETCH.md` (full 410-line pass), `SKETCH_QA_FALSIFICATION_R5.md` (full file), `SKETCH_QA_PROOF_R5.md` (full file), the drop's `PLAN.md`, and `AGENT_CASCADE_DESIGN.md` lines 40-145 (specifically §2.2 line 50 + §5.3 line 144). All sources are MD files (not Go code), so Hylla's Go-only index does not cover them per `CLAUDE.md` § "Code Understanding Rules" rule 3. No `hylla_*` MCP queries were issued this round because no Go code symbol resolution was needed.

**Bash sandbox denials**: bash `grep` invocations for cross-checking `mcp_*.go` references and §2.2 package-level wording were denied this round (2 attempts). Worked around via visual scan of the full SKETCH.md (read in single 410-line pass, after R5 file read) + `Read` on AGENT_CASCADE_DESIGN.md lines 40-145 — adequate for sketch-QA scope. **Same environment artifact as rounds 2-3-4-5 — not a Hylla gap.**
