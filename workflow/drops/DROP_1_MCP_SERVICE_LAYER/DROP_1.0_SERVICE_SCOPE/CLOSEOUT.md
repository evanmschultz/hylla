# DROP_1.0 — Closeout

Written at sub-drop close per `../../WORKFLOW.md` § "Phase 7 — Closeout". Sub-drop-local aggregation; parent DROP_1's Phase 7 rolls these findings up to project-root `HYLLA_FEEDBACK.md` and `REFINEMENTS.md`.

- **Closed:** 2026-05-11
- **Final droplet commit:** `aeb9218 feat(scope): add traversal.go (1.0.4) — traversal scope filters`
- **QA-green commit:** `dc81357 docs(drop-1.0): droplet 1.0.4 qa green`
- **CI run:** n/a — sub-drops do not gate on CI; parent DROP_1's Phase 6 runs the whole-tree `mage check` + `git push` + `gh run watch`.

## Summary

Phase 1a precursor sub-drop. Pure-additive extraction of 21 exported symbols into the new `internal/service/scope/` package via Cut A (per-source-file slice). Four droplets in strict serial `blocked_by` chain (same-package compile-unit rule, AGENT_CASCADE_DESIGN.md §2.2):

- **1.0.1** `field.go` — `StringField`, `BoolField` + package doc.
- **1.0.2** `parse.go` — `ParseArtifactRef`, `ParseOptionalRepoRef`, `ParseScopedRepoRef`.
- **1.0.3** `filter.go` — `OpenVersionEnd` const + 8 DQL filter primitives (`JoinFilterClauses`, `RepoBranchFilter`, `SourceScopeFilter`, `RepoRefValue`, `RepoScopeFilter`, `LatestVersionFilter`, `SnapshotVersionFilter`, `RootNodeFilter`).
- **1.0.4** `traversal.go` — 3 `TraversalScope*` constants + `NormalizeTraversalScope` + 3 assemblers (`TraversalFilter`, `NavTraversalFilter`, `InboundPackageTraversalFilter`).

All four droplets passed `mage checkPkg internal/service/scope` at every package round. Final cumulative coverage: 97.6% across 146 tests (the 2.4% gap is the byte-for-port-fidelity-preserved unreachable `RootNodeFilter` fallback in `TraversalFilter` / `NavTraversalFilter` source-scope arms — `SnapshotVersionFilter` is total over int64, so the fallback is provably unreachable).

Pure-additive invariant held: `git diff` shows zero modifications to `internal/cli/{mcp_tools.go, mcp_nav.go, mcp_queries.go, mcp_refs.go}` across all four droplet commits. The originals stay until Phase 2 sub-drop 1.8 rewires and deletes them.

## Hylla Feedback

Per-droplet `## Hylla Feedback` subsections were appended to `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md` across 4 droplets. Deduplicated below by issue. **Parent DROP_1's Phase 7 rolls this section up to project-root `HYLLA_FEEDBACK.md`.**

- **Query:** `hylla_search_keyword(query=<symbol>, visibility_mode=public_only, artifact_ref="github.com/evanmschultz/hylla@main")` against any lowercase private symbol in `internal/cli/` (e.g. `normalizeTraversalScope`, `parseScopedRepoRef`, `joinFilterClauses`, `stringField`).
  **Missed because:** default `visibility_mode=public_only` returned zero hits with no hint to retry. The entire surface of this sub-drop is lowercase private symbols being ported to exported; the default wrong-foots every byte-port workflow.
  **Worked via:** `visibility_mode=include_private` discovered in droplet 1.0.1 round 1; held across all subsequent droplets. **Four total recurrences (1.0.1, 1.0.2, 1.0.3, 1.0.4).**
  **Suggestion:** either default to `include_private`, or return a hint on zero-hit queries when private candidates exist (`searched_node_count` already-tracked field could carry this).

- **Query:** `hylla_node_full(node_id=<leaf-func>, detail_mode=raw, artifact_ref="github.com/evanmschultz/hylla@main")` against any 10-15 LOC leaf function in `internal/cli/`.
  **Missed because:** `detail_mode=raw` returned 125-131KB payloads per call (full neighborhood, not just target node), exceeding the tool's max-token boundary.
  **Worked via:** two `Read` calls covering the source ranges. **Three recurrences (1.0.2 worklog, 1.0.4 proof, 1.0.4 falsification).**
  **Suggestion:** split `detail_mode` into `raw_node` (this node only) vs `raw_full` (current behavior with neighbors), OR return `Truncated:true` with `next_offset` so callers can paginate.

- **Query (schema gripe):** `hylla_search` takes `field` (singular); `hylla_search_keyword` takes `fields` (plural).
  **Missed because:** parameter-name asymmetry — easy to swap. Tool-suggestion default makes `keyword` the obvious first try when `hylla_search(id_search_mode=tail_symbol)` would have been the right path for symbol-oriented lookups.
  **Worked via:** trial-and-error + consulting CLAUDE.md § "Hylla Query Hygiene". **Recurrence of DROP_2 finding** — confirms unresolved.
  **Suggestion:** unify on `fields` (plural) across both tools.

- **Query:** `hylla_search_keyword(query="ArtifactRef String method", fields=["content"], visibility_mode=include_private)` — multi-token `Type.Method` form.
  **Missed because:** multi-token AND-of-tokens matching produced false positives from common stdlib-ish names (`String`, `method`); the target `ArtifactRef.String` block was outranked.
  **Worked via:** direct `Read internal/core/types.go` after `Bash ls internal/core/`.
  **Suggestion:** auto-pivot to `hylla_search id_search_mode=tail_symbol` lookup when the query parses as a `Type.Method` form, OR add a "did you mean tail_symbol search?" hint on low-relevance keyword hits.

## Non-Hylla tooling note

Recording for orchestrator awareness; not a Hylla issue:

- `Bash gofumpt -d <file>`, `Bash gofumpt diagnostics`, `Bash grep -n` were all denied during droplet 1.0.4 build-QA, forcing reliance on `mage fix` (which worked correctly) rather than per-line drift diagnosis. CLAUDE.md mage discipline is unaffected; the denial just narrows the diagnostic surface. If the dev wants finer drift-diagnosis capability, the `bash` permission rules in settings could be widened for read-only `gofumpt -d` invocations.

## Refinements

- **F1 — const-block stylistic deviation accepted.** Droplet 1.0.4's `traversal.go:15, 23, 31` uses three separate `const` declarations instead of AC's literal "one `const ()` block". Build-QA falsification recommended accept (zero runtime impact, constant values test-pinned, renders better in `go doc`). Decision: accept as-is. No future-drop refinement triggered.
- **Cascade pattern validated.** Sub-drop 1.0 L2 plan-QA converged in **1 round** (vs L1 plan-QA's **4 rounds**, ~4× faster). The N.7.j L2-walk-obligation pattern (each L2 sub-planner walks closed transitive deps from its target symbols with full file-read access) was the cycle-break for the L1 propagation-orphan failure mode. No further action — already captured in parent DROP_1 PLAN.md N.7.j.

## Hylla Self-Reingest

Sub-drops do NOT trigger reingest individually. Parent DROP_1's Phase 7 owns the single drop-end reingest after the whole-tree `mage check` + `git push` + `gh run watch --exit-status` green sequence completes.
