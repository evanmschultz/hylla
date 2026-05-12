# DROP_1.0 — service/scope shared helpers + traversal-scope constants + DQL filter primitives

**State:** done
**Blocked by:** —
**Paths (expected):** `internal/service/scope/**` (new dir only)
**Packages (expected):** `internal/service/scope` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.0 row in parent DROP_1's Planner section
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md` (parent's design source — Specify block at §6, mandate at §6.7.6)
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-09
**Closed:** 2026-05-11

## Scope

Phase 1a precursor sub-drop. Pure-additive extraction of scope-resolution helpers + traversal-scope constants + DQL filter primitives + traversal-filter assemblers from `internal/cli/{mcp_tools.go, mcp_nav.go, mcp_queries.go, mcp_refs.go}` into a new `internal/service/scope/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay; Phase 2 sub-drop 1.8 deletes duplicates). Sub-drops 1.1-1.7 import this package.

Symbol surface (~16 exported items per parent PLAN.md round-4 walk + round-4 falsification E2 fix): scope parsers (`ParseScopedRepoRef`, `ParseOptionalRepoRef`, `ParseArtifactRef`), JSON field accessors (`StringField`, `BoolField`), traversal-scope constants (`TraversalScopeArtifact`, `TraversalScopeGlobal`, `TraversalScopeSource`), normalizing utility (`NormalizeTraversalScope`), DQL filter primitives (`JoinFilterClauses`, `RepoBranchFilter`, `RootNodeFilter`, `SnapshotVersionFilter`, `SourceScopeFilter`, `RepoScopeFilter`, `RepoRefValue`, `LatestVersionFilter`, `OpenVersionEnd`), traversal-filter assemblers (`TraversalFilter`, `NavTraversalFilter`, `InboundPackageTraversalFilter`).

See parent DROP_1's PLAN.md "Sub-drop 1.0" row for full per-symbol enumeration with `code.depends_on` + `callers` walks (round-3 + round-4 walk evidence) AND parent's N.7.j L2-walk-obligation note.

## Planner

**Decomposition cut: per-source-file slice (Cut A).** Four droplets, one per target source file in `internal/service/scope/`. The parent's L1 plan (`../PLAN.md` Sub-drop 1.0 row, lines 47-77) suggested this split as the likely shape; L2 confirms after walking the closed transitive call graph via `hylla_node_full` against snapshot 3 (latest commit `497048e3bc7e62fb1ec005ec5fc60ee59e2ebe61`).

**Why per-source-file over per-symbol-cluster or sub-sub-drops:**
- Symbols cluster cleanly by file: JSON field accessors (leaves), parse chain (3-deep), DQL filter primitives (mutually-coupled cluster), traversal-scope constants + `NormalizeTraversalScope` + traversal-filter assemblers (constants + utility + composers that reach the DQL primitives).
- Each droplet stays under the AGENT_CASCADE_DESIGN.md §2.1 ~80 LOC target. The largest (1.0.3, DQL primitives) approaches the ~200 LOC soft ceiling at ~80-100 LOC production + ~100-150 LOC table-driven tests; that is acceptable because the 9 symbols form a tightly-coupled mutual cluster (every primitive calls every other; splitting them fragments the test surface and forces an extra `blocked_by`).
- Cascade recursion (sub-sub-drops 1.0.1.M etc.) per N.7.g authorization is NOT triggered — surface fits 4 droplets under the budget.
- 21 exported symbols total (parent's "~16" undercount; round-4 E2 added `LatestVersionFilter` + `OpenVersionEnd` for 21).

**Package-share serialization (per AGENT_CASCADE_DESIGN.md §2.2):** all four droplets write to `internal/service/scope`. A Go package is one compile unit. Parallel builders on the same package would trip over each other's `mage checkPkg internal/service/scope` runs. Strict chain enforced via `blocked_by`: `1.0.1 → 1.0.2 → 1.0.3 → 1.0.4`. The chain order matches the dependency graph: leaves first (`field.go`, `parse.go`), then the DQL primitive cluster, then the traversal layer that consumes everything.

### Droplet 1.0.1 — field.go (JSON field accessors + package doc)

- **State:** done
- **Paths:** `internal/service/scope/field.go`, `internal/service/scope/field_test.go`
- **Packages:** `internal/service/scope`
- **Acceptance:**
  - New file `internal/service/scope/field.go` declares package `scope` with a one-paragraph package-level doc comment summarizing the package as "shared scope-resolution helpers, traversal-scope constants, and DQL filter primitives extracted from internal/cli for use by the typed service-layer packages under internal/service/."
  - Exports `StringField(node map[string]any, key string) string` — semantics identical to today's `internal/cli/mcp_nav.go:128-139` private `stringField` (trims string + falls back to `fmt.Sprint(typed)` for non-string types).
  - Exports `BoolField(node map[string]any, key string) bool` — semantics identical to today's `internal/cli/mcp_nav.go:142-155` private `boolField` (returns `false` for missing/empty, bool-typed values pass through directly via type-switch, string variants use `strings.EqualFold("true")` for case-insensitive truth match, default arm calls `fmt.Sprint(typed)` then re-tests case-insensitively for `"true"` to handle non-string non-bool typed values like `json.Number`).
  - Co-located `field_test.go` table-driven tests cover: missing key, string value with surrounding whitespace, non-string scalar (e.g. `int`, `float64`), nil map, the `"true"` / `"True"` / `"TRUE"` / `"false"` / `"other"` cases for `BoolField`, and the bool-typed-value passthrough.
  - `mage checkPkg internal/service/scope` passes. Coverage on the new file is at or above 90% (these are pure leaf functions; trivial to cover fully).
- **Blocked by:** —
- **Verification:** `mage checkPkg internal/service/scope`.

### Droplet 1.0.2 — parse.go (scope parsers)

- **State:** done
- **Paths:** `internal/service/scope/parse.go`, `internal/service/scope/parse_test.go`
- **Packages:** `internal/service/scope`
- **Acceptance:**
  - New file `internal/service/scope/parse.go` declares package `scope` and imports `github.com/evanmschultz/hylla/internal/core` for `core.ArtifactRef`.
  - Exports `ParseArtifactRef(value string) (core.ArtifactRef, error)` — semantics identical to today's `internal/cli/mcp_queries.go` private `parseArtifactRef` (trim, error on empty, split on first `@`, error if `ArtifactID` is empty after split, set `Branch` from second part if present).
  - Exports `ParseOptionalRepoRef(value string) (core.ArtifactRef, error)` — semantics identical to today's `internal/cli/mcp_tools.go` private `parseOptionalRepoRef` (return zero `ArtifactRef` for empty input; otherwise delegate to `ParseArtifactRef`).
  - Exports `ParseScopedRepoRef(repoRefValue string, branchValue string) (core.ArtifactRef, error)` — semantics identical to today's `internal/cli/mcp_tools.go` private `parseScopedRepoRef` (call `ParseOptionalRepoRef`; if `branchValue` is non-empty after trim, require non-empty `ArtifactID` else error `"branch requires artifact_ref"`; assign `Branch`).
  - Co-located `parse_test.go` table-driven tests cover: empty input (both `ParseArtifactRef` and `ParseOptionalRepoRef`), bare `ArtifactID`, `ArtifactID@branch`, leading/trailing whitespace, the `"@branch"` empty-id error case, and `ParseScopedRepoRef`'s combinatorics — empty `repoRef`+empty `branch`, empty `repoRef`+non-empty `branch` (error), bare `repoRef`+`branch` (override), `repoRef@branchA`+`branchB` (override).
  - `mage checkPkg internal/service/scope` passes with the new tests + the prior 1.0.1 tests still green.
- **Blocked by:** 1.0.1
- **Verification:** `mage checkPkg internal/service/scope`.

### Droplet 1.0.3 — filter.go (DQL filter primitives)

- **State:** done
- **Paths:** `internal/service/scope/filter.go`, `internal/service/scope/filter_test.go`
- **Packages:** `internal/service/scope`
- **Acceptance:**
  - New file `internal/service/scope/filter.go` declares package `scope`, imports `fmt`, `strings`, and `github.com/evanmschultz/hylla/internal/core` for `core.ArtifactRef`.
  - Exports the const `OpenVersionEnd = int64(^uint64(0) >> 1)` (mirrors source verbatim; the `int64(...)` conversion on the RHS already types the constant — explicit type annotation on LHS is redundant per `mcp_queries.go` source) with a Godoc comment matching today's `internal/cli/mcp_queries.go` `openVersionEnd` ("the sentinel used for open version ranges").
  - Exports the following functions with semantics identical to their lowercase counterparts in `internal/cli/mcp_queries.go`:
    - `JoinFilterClauses(clauses ...string) string` — trim each, drop empty, `strings.Join(..., " AND ")`.
    - `RepoBranchFilter(ref core.ArtifactRef) string` — empty if `ref.Branch` blank; else `eq(branch, %q)`.
    - `SourceScopeFilter(sourceID string) string` — empty if blank; else `eq(source_id, %q)`.
    - `RepoRefValue(ref core.ArtifactRef) string` — `strings.TrimSpace(ref.String())`.
    - `RepoScopeFilter(ref core.ArtifactRef) string` — `JoinFilterClauses(eq(artifact_ref, %q), RepoBranchFilter(ref))` using `RepoRefValue(ref)` inside the `Sprintf`.
    - `LatestVersionFilter() string` — DQL expression for open `snapshot_end` rows with the `version_end` legacy fallback, embedding `OpenVersionEnd` twice.
    - `SnapshotVersionFilter(snapshot int64) string` — fall back to `LatestVersionFilter()` when `snapshot <= 0`; else `Sprintf` the bidirectional snapshot/version interval clause.
    - `RootNodeFilter(ref core.ArtifactRef, snapshot int64) string` — `JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(snapshot))`.
  - Co-located `filter_test.go` table-driven tests cover: each filter primitive in isolation (empty input → empty output where applicable, populated input → exact DQL string match), `JoinFilterClauses` with mixed empty/non-empty/whitespace inputs, `LatestVersionFilter` exact-string assertion (uses `OpenVersionEnd`), `SnapshotVersionFilter` for `snapshot=0`, `snapshot=-1`, and a positive snapshot, `RepoScopeFilter` for `ArtifactRef{ArtifactID, ""}` and `ArtifactRef{ArtifactID, Branch}`, `RootNodeFilter` for the same combinatorics.
  - The existing `internal/cli/mcp_queries_test.go::TestSnapshotVersionFilter` and `TestLatestVersionFilter` remain unchanged (they exercise the still-present `internal/cli` duplicates per N.2 — Phase 1 pure-additive). The new tests in `filter_test.go` are NOT a migration; they are net-new coverage for the new exports.
  - `mage checkPkg internal/service/scope` passes with all prior tests still green.
- **Blocked by:** 1.0.2
- **Verification:** `mage checkPkg internal/service/scope`.

### Droplet 1.0.4 — traversal.go (traversal-scope constants + NormalizeTraversalScope + traversal-filter assemblers)

- **State:** done
- **Paths:** `internal/service/scope/traversal.go`, `internal/service/scope/traversal_test.go`
- **Packages:** `internal/service/scope`
- **Acceptance:**
  - New file `internal/service/scope/traversal.go` declares package `scope`, imports `strings` and `github.com/evanmschultz/hylla/internal/core` for `core.ArtifactRef`.
  - Exports the three traversal-scope constants in one `const ()` block with Godoc comments:
    - `TraversalScopeArtifact = "artifact"`
    - `TraversalScopeGlobal = "global"`
    - `TraversalScopeSource = "source"`
  - Exports `NormalizeTraversalScope(value string, fallback string) string` — semantics identical to today's `internal/cli/mcp_tools.go` private `normalizeTraversalScope` (lowercase + trim; empty returns fallback; if value is one of the three constants return it; else return fallback).
  - Exports the three traversal-filter assemblers with semantics identical to today's `internal/cli/mcp_queries.go` privates:
    - `TraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string` — switch on `NormalizeTraversalScope(scope, TraversalScopeArtifact)`: `Source` → join `SourceScopeFilter` + `RepoBranchFilter` + `SnapshotVersionFilter`, fall back to `RootNodeFilter` if join is empty; `Global` → `SnapshotVersionFilter` only; default → `RootNodeFilter`.
    - `NavTraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string` — same shape as `TraversalFilter` (today's implementation is byte-identical to `traversalFilter` per Hylla `content` field; verify equality during build, do not introduce a behavior diff).
    - `InboundPackageTraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string` — switch on `NormalizeTraversalScope`: `Source` → `JoinFilterClauses(SourceScopeFilter, RepoBranchFilter, SnapshotVersionFilter)` (no fallback); `Global` → `SnapshotVersionFilter` only; default → `JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter)`.
  - Co-located `traversal_test.go` table-driven tests cover: each constant's literal string value, `NormalizeTraversalScope` with empty input, valid scopes (mixed case + whitespace), invalid input → fallback, and the three assemblers with `Source` / `Global` / `Artifact` (default) for `ArtifactRef{ID, ""}` and `ArtifactRef{ID, Branch}` and a non-empty `sourceID` and `sourceID == ""`, with explicit DQL-string assertions.
  - `mage checkPkg internal/service/scope` passes with all prior tests still green. Coverage at or above the 70% repo floor (closer to 90% expected given the small surface).
- **Blocked by:** 1.0.3
- **Verification:** `mage checkPkg internal/service/scope`.

## Notes

### N.1 — Sizing and the LOC ceiling for 1.0.3

Droplet 1.0.3 (filter.go) clusters 9 symbols into one droplet. Body LOC verified via `hylla_node_full` content fields: total ~43 LOC of function bodies + signatures + Godoc + imports → ~80-100 LOC production. Co-located table-driven tests for 9 symbols → ~100-150 LOC. Total ~180-250 LOC, near the AGENT_CASCADE_DESIGN.md §2.1 ~200 LOC soft ceiling. The cluster is kept as one droplet because the 9 symbols form a tight mutual call graph (`RepoScopeFilter` calls `JoinFilterClauses` + `RepoBranchFilter` + `RepoRefValue`; `RootNodeFilter` calls `JoinFilterClauses` + `RepoScopeFilter` + `SnapshotVersionFilter`; `SnapshotVersionFilter` calls `LatestVersionFilter` which reads `OpenVersionEnd`). Splitting the file would force two droplets in strict `blocked_by` chain (same-package serialization per §2.2) AND fragment test setup. If sub-drop plan-QA falsification flags the size, the fallback split is "leaves" (`JoinFilterClauses` + `OpenVersionEnd` + `LatestVersionFilter` + `SnapshotVersionFilter` + `SourceScopeFilter` + `RepoBranchFilter` + `RepoRefValue`) into 1.0.3a and "composers" (`RepoScopeFilter` + `RootNodeFilter`) into 1.0.3b; that split is documented here so the L2 falsification round can attack both options on equal footing.

### N.2 — Why Cut A (per-source-file) over Cut B (per-dependency-layer) over cascade recursion

- **Cut B (per-dependency-layer)** would group all 5 leaves (StringField, BoolField, ParseArtifactRef, JoinFilterClauses, OpenVersionEnd, SourceScopeFilter, RepoBranchFilter) into droplet 1, then 2-call-deep (ParseOptionalRepoRef, RepoRefValue, SnapshotVersionFilter, LatestVersionFilter), then 3-deep (ParseScopedRepoRef, RepoScopeFilter), then everything else. Layer-based decomposition produces the same number of droplets but does NOT align with file boundaries — each droplet would touch 2-3 files, defeating §2.1's "one source file" target.
- **Cut C (cascade recursion / sub-sub-drops)** is overkill at 21 symbols across ~270 LOC of bodies. Per N.7.g, it's authorized but not warranted. Reserve recursion for cases that genuinely exceed atomic-droplet sizing (e.g. 1.7 ingest-merge per parent N.7.e).

### N.3 — Cross-droplet design coordination

- Each droplet uses `package scope` (lowercase). The package directory is `internal/service/scope/`. Builders verify the directory is freshly created; no package-name collision risk.
- Imports across droplets: `parse.go` imports `core`; `filter.go` imports `core` + `fmt` + `strings`; `traversal.go` imports `core` + `strings`. `field.go` imports `fmt` + `strings` only — no `core` dep, so it's the dependency leaf and the natural home for the package doc.
- Naming: lowercase originals → exported PascalCase per Go convention. Acceptance criteria above name every export verbatim.
- No `Service` struct, no constructor, no DI surface — this is a utility package per parent N.1 R2.5. Builders MUST NOT introduce a struct wrapper "for testability" or "for symmetry with the typed services" — the parent's design call is settled.
- Test naming follows project convention `TestFunc_State_Expected` (per CLAUDE.md § Tests). Table-driven where input variants exist (every droplet here qualifies).

### N.4 — L2-walk findings (per N.7.j obligation)

Walked closed transitive call graph from each L1-named symbol via `hylla_node_full` against snapshot 3 (commit `497048e3bc7e62fb1ec005ec5fc60ee59e2ebe61`). Symbols verified: `parseScopedRepoRef`, `parseOptionalRepoRef`, `parseArtifactRef`, `normalizeTraversalScope`, `joinFilterClauses`, `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`, `repoScopeFilter`, `rootNodeFilter`, `snapshotVersionFilter`, `sourceScopeFilter`, `repoBranchFilter`, `repoRefValue`, `latestVersionFilter`, `openVersionEnd`, `traversalScopeArtifact` — plus the JSON field accessors `stringField` / `boolField` via direct Read of `internal/cli/mcp_nav.go`.

**Within-1.0-scope discoveries (E3-class single-domain, absorbed):**
- `repoRefValue` calls `core.ArtifactRef.String()` — covered transitively via the `core.ArtifactRef` import already documented in parent's L1 plan; not a new cross-package dep.
- `RepoScopeFilter` reaches `RepoRefValue` reaches `core.ArtifactRef.String` — closed at the `core` boundary.
- `latestVersionFilter` and `snapshotVersionFilter` form a tight pair (`snapshotVersionFilter` falls back to `latestVersionFilter`) — both port together inside 1.0.3 as the round-4 E2 fix demands.

**Cross-sub-drop boundary discoveries (E1/E2-class, would escalate):** NONE. The closed transitive graph from every 1.0 symbol terminates at `core.ArtifactRef` (+ stdlib `fmt`, `strings`) — module boundary with no leakage into 1.0b normalize, 1.1-1.7 services, or 1.8-1.10 rewires. Parent's round-4 walk already caught the cross-sub-drop dependencies (E1 search-source type, E2 latestVersionFilter+openVersionEnd) and applied them inline; L2 walk re-confirms no additional fan-out.

### N.5 — `_BLOCKERS.toml` at this dir

This sub-drop has 4 droplets — more than one immediate child — so per WORKFLOW.md § "_BLOCKERS.toml — Sibling Blocker Ledger", a `_BLOCKERS.toml` lives at this dir. Orch creates it after this Planner section commits (planner does NOT write the TOML). Expected shape (regenerable from the inline `Blocked by:` bullets above; PLAN.md is truth):

```toml
# _BLOCKERS.toml — workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/
# Immediate-children sibling blocker ledger.
# Mirrors inline `Blocked by:` bullets in PLAN.md; PLAN.md is truth.

[[blockers]]
node = "1.0.2"
blocked_by = ["1.0.1"]
reason = "shared package internal/service/scope; 1.0.1 lands package doc + field accessors first"

[[blockers]]
node = "1.0.3"
blocked_by = ["1.0.2"]
reason = "shared package internal/service/scope; 1.0.2 lands core.ArtifactRef-using parse chain first"

[[blockers]]
node = "1.0.4"
blocked_by = ["1.0.3"]
reason = "shared package internal/service/scope; 1.0.3 lands DQL filter primitives that traversal-filter assemblers compose"
```

### N.6 — Verification target

Every droplet's verification step is `mage checkPkg internal/service/scope` (confirmed via `mage -l`: target `checkPkg` is "the strict package-scoped verification lane"). Drop-end `mage check` runs from the primary worktree per WORKFLOW.md Phase 6, but per-droplet verification stays scoped. NEVER `mage install`, NEVER raw `go test`, NEVER `mage integration` — none apply to this sub-drop's pure-additive utility-package extraction.

### N.7 — Pure-additive invariant (parent N.2 reaffirmed)

NONE of `internal/cli/mcp_tools.go`, `internal/cli/mcp_nav.go`, `internal/cli/mcp_queries.go`, `internal/cli/mcp_refs.go` may be modified by ANY droplet in this sub-drop. Builders that touch those files trip both build-QA and the parent N.2 invariant — escalate immediately. The duplicate originals stay until Phase 2 sub-drop 1.8 deletes them. The L2 sub-planner brief and every builder spawn must reaffirm this.
