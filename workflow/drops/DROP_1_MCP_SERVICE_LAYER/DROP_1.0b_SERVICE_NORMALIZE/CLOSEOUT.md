# DROP_1.0b — Closeout

Written at sub-drop close per `../../WORKFLOW.md` § "Phase 7 — Closeout". Sub-drop-local aggregation; parent DROP_1's Phase 7 rolls these findings up to project-root `HYLLA_FEEDBACK.md` and `REFINEMENTS.md`.

- **Closed:** 2026-05-11
- **Final droplet commit:** `1.0b.3 → feat(normalize): add graph_refs.go (1.0b.3) — dedupe + helper`
- **QA-green commit (final droplet):** `docs(drop-1.0b): droplet 1.0b.3 qa green`
- **CI run:** n/a — sub-drops do not gate on CI; parent DROP_1's Phase 6 runs the whole-tree `mage check` + `git push` + `gh run watch`.

## Summary

Phase 1a precursor sub-drop (parallel peer of 1.0 service/scope). Pure-additive extraction of 10 exported symbols into the new `internal/service/normalize/` package via Cut B (per-symbol-cluster). Three droplets in strict serial `blocked_by` chain (same-package compile-unit rule, AGENT_CASCADE_DESIGN.md §2.2):

- **1.0b.1** `normalize.go` + `normalize_test.go` — package scaffold + `SearchSource` type alias + `SearchSourceKeyword` / `SearchSourceVector` constants + `NormalizeSearchTypes`.
- **1.0b.2** `limit.go` + `normalizers.go` (+ tests) — `NormalizeLimit` (with error return) + `NormalizeNodeType` + `NormalizeEmbeddingField` + `ContainsString`.
- **1.0b.3** `graph_refs.go` (+ test) — `DedupeStringList` + `NormalizedGraphRefs` (caller→callee intra-group dep).

All three droplets passed `mage checkPkg ./internal/service/normalize` at every package round. Final cumulative coverage: **98.3%** across **55 tests**.

Pure-additive invariant held: `git diff --stat HEAD~N HEAD -- internal/cli/` empty across all 3 droplet commits. The originals stay until Phase 2 sub-drops 1.8/1.9/1.10 rewire callers and delete them.

**Cascade rhythm.** L2 plan-QA needed 2 rounds (vs sub-drop 1.0's 1 round) due to AC-text tightening (file:line anchors, ≥90% coverage threshold alignment, test-naming convention enforcement). Still well below L1 plan-QA's 4 rounds. Per-droplet build cadence held at 1 builder + 1 QA pair (3 spawns per droplet).

## Hylla Feedback

Per-droplet `## Hylla Feedback` subsections were appended to `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md` across 3 droplets. Substantive items below (deduplicated; recurrences of sub-drop 1.0 findings noted as reinforcement signals). **Parent DROP_1's Phase 7 rolls this section up to project-root `HYLLA_FEEDBACK.md`.**

- **Query:** `hylla_search_keyword(query="checkPkg mage target", artifact_ref="github.com/evanmschultz/hylla@main")` against any magefile-related symbol.
  **Missed because:** `magefile.go` is build-tagged `//go:build mage` and is not part of Hylla's index scope. Zero results returned with no hint that build-automation files are out of scope.
  **Worked via:** direct `Read(magefile.go)` + sub-drop 1.0 `BUILDER_WORKLOG.md` as reference.
  **Suggestion:** when `hylla_search_keyword` returns zero results, the response should note which file categories are excluded from index (build-tagged files, magefiles, makefiles, etc.) so callers can route to `Read` immediately. Recorded by 1.0b.1 builder.

- **Query:** `hylla_search_keyword(query="TestDedupeStringList", visibility_mode=include_private, artifact_ref="github.com/evanmschultz/hylla@main")` — test-function lookup with default `test_mode`.
  **Missed because:** default `test_mode=hide_tests` silently filtered out the `TestDedupeStringList` reference test in `internal/cli/tui_adapter_test.go`. Zero results with no hint that the filter likely suppressed matches.
  **Worked via:** adding `test_mode=include_tests` returned 1 hit immediately. Reproduced independently by both 1.0b.3 QA twins.
  **Suggestion:** when a zero-result query's terms match a test-function naming pattern (e.g. `Test*`, `Benchmark*`, `Example*`), the response should hint to add `test_mode=include_tests`. Same family as the `visibility_mode=public_only` no-hint finding from sub-drop 1.0.

- **Query:** `hylla_node_full(detail_mode=summary, node_id=<func>)` to resolve `file:line` for byte-port AC anchors during plan-QA round 2.
  **Missed because:** response includes `file_path` and `content` (full function body) but no `start_line` / `end_line` schema fields. Resolving exact line ranges required sequential `Read` calls into large files (`mcp_tools.go` is 1,839 LOC; `tui_adapter.go` is 3,740+ LOC) at progressively increasing offsets.
  **Worked via:** 8 sequential targeted `Read` calls — significant context cost vs. a single response field per node.
  **Suggestion:** `hylla_node_full` should expose `start_line` and `end_line` on every block node so planners can add `file:line` anchors without scanning entire files. Recorded by 1.0b plan-QA round-2 planner re-spawn.

### Recurrences from sub-drop 1.0 (reinforcement signals — already aggregated there)

The following sub-drop 1.0 findings recurred in 1.0b and continue to hold. Listed here for parent-DROP_1-rollup awareness; not re-detailed (full text in `../DROP_1.0_SERVICE_SCOPE/CLOSEOUT.md`):

- `visibility_mode=public_only` default with no hint on private-symbol queries (every droplet round; the include-private workaround held).
- `hylla_search` (singular `field`) vs `hylla_search_keyword` (plural `fields`) parameter asymmetry (schema gotcha).
- `hylla_node_full(detail_mode=raw)` payload-size blowout on small leaf functions (the `detail_mode=summary` workaround held in 1.0b).

## Refinements

- **PLAN.md `mage checkPkg` argument format.** Across both sub-drop 1.0 and 1.0b, the PLAN.md droplet `Acceptance:` bullets write `mage checkPkg internal/service/<pkg>` (no `./` prefix) but the actual mage target requires `mage checkPkg ./internal/service/<pkg>` (because the wrapper invokes `go vet`, which treats bare paths as stdlib-relative). Builders adapted correctly each time; not a functional defect. Future drops should adopt the `./<pkg>` form in PLAN.md acceptance criteria — proposal: update `workflow/drops/WORKFLOW.md` example AC wording at next opportunity.
- **Cascade pattern validated again.** Sub-drop 1.0b followed the same per-droplet rhythm as sub-drop 1.0 (1 builder spawn + 2 parallel QA spawns per droplet) and converged with no builder-round-2 needed for any of the 3 droplets. Total sub-drop 1.0b spawn count: 14 (L2 sub-planner + 2 plan-QA + planner round 2 + 2 plan-QA round 2 + 3 × (1 builder + 2 QA) = 14). The N.7.j L2-walk-obligation pattern continues to break the L1 propagation-orphan cycle.

## Hylla Self-Reingest

Sub-drops do NOT trigger reingest individually. Parent DROP_1's Phase 7 owns the single drop-end reingest after whole-tree `mage check` + `git push` + `gh run watch --exit-status` green.
