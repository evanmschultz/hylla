# DROP_1.2 — Closeout

Written at sub-drop close per `../../WORKFLOW.md` § "Phase 7 — Closeout". Sub-drop-local aggregation; parent DROP_1's Phase 7 rolls these findings up to project-root `HYLLA_FEEDBACK.md` and `REFINEMENTS.md`.

- **Closed:** 2026-05-11
- **Final droplet commit:** `feat(artifact): add list.go (1.2.3) — list executors + decode chain`
- **QA-green commit (final droplet):** `docs(drop-1.2): droplet 1.2.3 qa green`
- **CI run:** n/a — sub-drops do not gate on CI; parent DROP_1's Phase 6 runs the whole-tree `mage check` + `git push` + `gh run watch`.

## Summary

Phase 1b typed-service sub-drop. Pure-additive extraction of the typed artifact service (`overview` / `metadata` / `list`) into the new `internal/service/artifact/` package via Cut B (per-cluster). Three droplets in strict serial `blocked_by` chain (same-package compile-unit rule, AGENT_CASCADE_DESIGN.md §2.2):

- **1.2.1** `overview.go` + `overview_test.go` — `BuildOverviewQuery` + private `indentForNestedField` + `NormalizeOverviewPayload` + 3-level normalizer chain (`normalizeOverviewPayloadMap` → `normalizeOverviewMetadataRows` → `decodeStoredLLMCostSummary`) + `ExecuteOverview`. **`decodeStoredLLMCostSummary` lands here as a shared package-private helper** consumed by 1.2.2 + 1.2.3.
- **1.2.2** `metadata.go` + `metadata_test.go` — `ArtifactMetadataItem` (27-field exported struct, byte-port of `repoMetadataItem`) + `NormalizeMetadataItem` (returns typed struct, NOT `map[string]any`) + `ExecuteMetadata` (typed executor using `ports.StoragePort.LoadArtifactMetadata`).
- **1.2.3** `list.go` + `list_test.go` — `BuildListMetadataQuery` + `BuildListProjectFallbackQuery` + `ArtifactListItem` (21-field struct) + `repoListMetadataRow` (20-field private struct) + `decodeListMetadata` + `decodeProjectFallback` + `queryMetadataRows` + `artifactBranchKey` + `ExecuteList` (fallback-replace + 3-tuple sort + truncate semantics — byte-identical to live `handleRepoList`).

All three droplets passed `mage checkPkg ./internal/service/artifact` at every package round. Final cumulative coverage: **93.1%** across **74 tests** (~510 LOC production + ~1100 LOC tests).

Pure-additive invariant held: `git diff --stat` shows zero modifications to `internal/cli/{mcp_tools.go, mcp_queries.go}` across all three droplet commits. The originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes them.

**R3 prose-fix honored.** Per plan-QA R2 falsification 2.2.1: the `ExecuteList` description was rewritten from "merges and deduplicates" to "fallback-replace (`if len(repos) == 0 { repos = decodeProjectFallback(...) }`) + 3-tuple sort `(ArtifactRef, Branch, Source)` + truncate-after-sort". Both build-QA twins independently verified `list.go` matches the corrected semantics character-by-character against `handleRepoList` at `mcp_tools.go:521-578`.

**Shared-helper landing.** `decodeStoredLLMCostSummary` (originally private to `mcp_tools.go`) landed in `overview.go` (1.2.1) as package-private. Sub-drops 1.2.2 + 1.2.3 access it via bare-name same-package call. No duplication. Decision rationale documented in droplet 1.2.1's planner notes.

**Hexagonal pattern.** All 3 executors (`ExecuteOverview`, `ExecuteMetadata`, `ExecuteList`) accept `ports.StoragePort` as a parameter (NOT a struct field). This differs from sub-drop 1.1's `Service` struct shape — by design: artifact executors are stateless functions; search service is stateful (multiple methods sharing storage). Decision documented in 1.2 planner R3 notes.

**Contract shifts vs CLI source** (documented in executor Godocs):
- `ExecuteOverview` accepts pre-resolved `snapshot int64` — handler calls `activeSnapshotForMetadata` before invoking the typed executor (hexagonal pattern preserves cli-infrastructure helpers in cli layer).
- `ExecuteList` returns `[]ArtifactListItem` directly — MCP response-envelope wrapping is the future MCP adapter's responsibility.

**Cascade rhythm.** Required 3 rounds of plan-QA (R1 FAIL on both twins with 5 blocking + 5 confirmed counterexamples; R2 PASS after full L2 re-walk + signature fixes + TOML rewrite; R3 narrow prose-fix for one non-blocking foot-gun). 1.2 was the first sub-drop where the L1 propagation-orphan failure mode reappeared at L2 — root cause: R1 planner did not walk transitive closure deeply enough on the `mcp_tools.go` JSON-mutation chain. R2 brief with 7 mandatory items (B1-B7) reset the planner to the rigorous walk discipline. R3 was a 5-minute prose fix. All 3 droplet builders + QA twins ran clean (3 spawns per droplet = 9 build-phase spawns total). Total sub-drop 1.2 spawn count: ~17 (L2 sub-planner + 2 plan-QA + planner R2 + 2 plan-QA R2 + planner R3 + 3 × 3 build/QA).

## Hylla Feedback

Per-droplet `## Hylla Feedback` subsections were appended across 3 droplets + 3 plan-QA rounds + planner R2 + planner R3 + 5 builder rounds = 8 roles total. Substantive items below (deduplicated; recurrences noted as reinforcement signals). **Parent DROP_1's Phase 7 rolls this section up to project-root `HYLLA_FEEDBACK.md`.**

- **Query:** `hylla_node_full(detail_mode=raw)` against functions referencing stdlib packages.
  **Missed because:** `external_docs` payload bloat — 53K+ tokens / 132K+ characters on routine queries. Fifth+ independent observation across sub-drop 1.2.
  **Worked via:** `detail_mode=summary` + targeted `Read` of source file.
  **Suggestion:** add `detail_mode=content_only` returning `{id, content, callers, code.depends_on}` and dropping `external_docs`, `dependency_relations_*`, `summary`, `summary_context_ids`, `summary_dep_*`, `important_comments`, `enrichment_*`. Single highest-value rebuild-MCP refinement signal.

- **Query:** `hylla_node_full` returns `content` and `code.depends_on` and `callers` arrays but NO `start_line` / `end_line` for the block.
  **Missed because:** PLAN.md AC writing requires citing `file:line` anchors for byte-port discipline. Resolving line numbers required separate `Read` calls into large files (`mcp_tools.go` is 1,839 LOC; `mcp_queries.go` is 697 LOC) at progressively increasing offsets — 8 sequential `Read` calls during planner R2 prose-fix work.
  **Worked via:** sequential targeted `Read` calls.
  **Suggestion:** expose `start_line` / `end_line` on every block node in `hylla_node_full` response. Massive context cost reduction for planning-layer work.

- **Query:** `hylla_search_keyword(query="handleRepoList")` with default `visibility_mode=public_only`.
  **Missed because:** default `visibility_mode=public_only` returned zero hits with no hint that the filter likely suppressed matches. Required retry with `include_private`. Second independent observation in this sub-drop (also recorded in 1.0/1.0b/1.1).
  **Worked via:** `visibility_mode=include_private`.
  **Suggestion:** when zero-result + `public_only`, return hint suggesting `include_private` retry. Strong cross-sub-drop signal.

- **Query:** `hylla_search_keyword(query="handleRepoMetadata handleRepoList handleRepoOverview artifact handler")` — multi-symbol compound query.
  **Missed because:** multi-symbol-tokens query produced noisy ranking; `handleRepoMetadata` was absent from top results.
  **Worked via:** separate single-symbol query for the missing one.
  **Suggestion:** add `tail_symbol_set` mode accepting a list of exact-match symbols, returning all hits. Would eliminate the noisy-multi-token failure mode.

- **Query (response shape):** `hylla_node_full` includes test callers (e.g. `TestBuildRepoOverviewQuery_*`) in the `callers` reverse-edge by default.
  **Missed because:** `test_mode=hide_tests` parameter applies to search results but not to `callers` reverse-edge in `node_full`. The "who are the production callers" intent requires manual filtering.
  **Suggestion:** `test_mode=hide_tests` should apply to `callers` reverse-edge in `node_full`, OR add separate `callers_test_mode` parameter.

- **Positive control** (keep-this signal): `hylla_node_full` returning `content`+`callers`+`code.depends_on` in-band continues to be the load-bearing QA byte-port verification path. Single call returns the full triplet; saves 2+ follow-up MCP round-trips per symbol verified. Preserve this shape in the rebuild.

### Recurrences from prior sub-drops (reinforcement signals — aggregated in 1.0/1.0b/1.1 CLOSEOUTs)

- Snapshot-staleness on `internal/service/{scope,normalize,artifact}` — Hylla artifact `last_ingest_commit` exposure would short-circuit dead queries.
- `Read` fallback used for DQL string-literal preview — `unescaped_content` field would reduce escape-noise friction.

## Refinements

- **R1 plan-QA failure mode recurrence** — sub-drop 1.2 R1 planner under-walked transitive deps on 3 anchor symbols (`normalizeRepoOverviewPayload`, `normalizeRepoMetadataItem`, `queryRepoMetadataRows`), producing 5 blocking counterexamples (unported helper chain + signature mismatch). R2 brief with 7 mandatory items reset the discipline; R2 PASSED both twins. **Lesson**: L2 sub-planners need explicit "walk the closed transitive graph completely" instruction when the anchor symbol's `code.depends_on` set is non-trivial. Sub-drop 1.0's planner did this naturally; 1.0b/1.1 did it cleanly; 1.2 R1 didn't. Future spawn prompts should include "for each anchor symbol: walk `code.depends_on` until termini hit stdlib/core/already-extracted packages, enumerating every private dep along the way."
- **`_BLOCKERS.toml` schema deviation in R1** (recorded as R1 falsification finding B4): R1 planner used `[[blocker]]` + `from`/`to` scalars instead of canonical `[[blockers]]` + `node`/`blocked_by[]`. R2 rewrite restored canonical schema. **Lesson**: planner spawn prompts should include the canonical schema verbatim or reference `WORKFLOW.md:69-78` explicitly. Future drops will benefit.
- **3-droplet split decision** (R2 N.2 exception): 1.2.3 at ~211 LOC was slightly above the 200 LOC soft ceiling per AGENT_CASCADE_DESIGN.md §2.1. Builder produced 233 LOC actual. Both QA twins accepted the exception (size justified by tight 9-function coupling; further split would produce meaningless 2-3 function sub-droplets). The N.2 exception pattern is healthy — soft ceilings should accommodate cohesion-driven exceptions.
- **R3 prose-fix mechanism validated.** When R2 plan-QA returns "PASS with non-blocking prose foot-gun", a narrow R3 planner re-spawn (~5 min, sonnet, single-finding brief) is the right tool. Avoids both (a) accepting a foot-gun and (b) running a full plan-QA R3 cycle for a mechanical fix. Sub-drop 1.2 was the first instance of this pattern; works cleanly.
- **Hexagonal pattern variance is intentional.** Sub-drop 1.1's `Service` struct vs sub-drop 1.2's stateless executor functions — different shapes, both correct. Stateful multi-method services use the struct; stateless single-call executors use functions. Document at parent DROP_1 closeout.
- **Shipped-but-not-wired pattern continues.** `internal/service/artifact` has no production callers post-1.2.3. Phase 2 sub-drop 1.8 must wire all callers. **Track at DROP_1 closeout** — combined with sub-drop 1.1 (also unwired), the dead-code surface grows until 1.8.

## Hylla Self-Reingest

Sub-drops do NOT trigger reingest individually. Parent DROP_1's Phase 7 owns the single drop-end reingest after whole-tree `mage check` + `git push` + `gh run watch --exit-status` green.
