# DROP_1.2 — Plan QA Proof Review (Round 1)

**Reviewer role:** plan-qa-proof
**Sub-drop:** 1.2 service/artifact
**Round:** 1
**Date:** 2026-05-11
**Verdict:** **FAIL** — plan revision required before Phase 4 (Build).

The plan's seed-symbol enumeration, hexagonal split, scope/normalize import claims, sibling boundary with 1.1, `_BLOCKERS.toml` alignment, paths/packages, and mage target are all correct. **However**, the L2 dependency walk is incomplete on the metadata-and-list side and the signature claimed for `NormalizeMetadataItem` is incompatible with the live function. Builder will encounter unported transitive symbols and a wrong return type, breaking the byte-for-byte port. Findings 1.1–1.6 below.

## 1. Verified Premises (PASS axes)

- **1.1 Seed symbol existence (all enumerated symbols verified live).**
  - `buildRepoOverviewQuery` — `internal/cli/mcp_queries.go:409` (docstring 408). Plan says `:408` — acceptable (docstring line).
  - `indentForNestedField` — `internal/cli/mcp_queries.go:687` (docstring 686). Plan says `:686` — acceptable.
  - `buildRepoListMetadataQuery` — `internal/cli/mcp_queries.go:371` ✓.
  - `buildRepoListProjectFallbackQuery` — `internal/cli/mcp_queries.go:399` (docstring 398). Plan says `:398` — acceptable.
  - `handleRepoOverview`, `handleRepoMetadata`, `handleRepoList` — confirmed in `internal/cli/mcp_tools.go` via Hylla.
  - `normalizeRepoOverviewPayload`, `normalizeRepoMetadataItem`, `queryRepoMetadataRows`, `decodeRepoListProjectFallback`, `repoListItem` — all confirmed in `internal/cli/mcp_tools.go` via Hylla.

- **1.2 `indentForNestedField` single-production-caller claim.**
  - `hylla_refs_find` inbound on `internal/cli/indentForNestedField` returns exactly one ref: `buildRepoOverviewQuery`. The plan's "exactly one caller" / "artifact-private helper" classification is correct. Porting to `internal/service/artifact/overview.go` as a private helper (NOT to `scope`) is sound.

- **1.3 `activeSnapshotForMetadata` stays in `mcp_tools.go`.**
  - Symbol confirmed live at `internal/cli/mcp_tools.go` via Hylla. `handleRepoOverview` content (Hylla `code.depends_on`) shows it calls `activeSnapshotForMetadata(metadata)` before `buildRepoOverviewQuery` — so resolving snapshot pre-call is correct hexagonal split. The plan's `ExecuteOverview(... snapshot int64 ...)` signature accepting a pre-resolved snapshot matches this constraint.

- **1.4 `scope.LatestVersionFilter` exists.**
  - Verified by Read at `internal/service/scope/filter.go:91`. The plan's claim that `buildRepoListProjectFallbackQuery` should call `scope.LatestVersionFilter` (rather than re-extracting) is correct.

- **1.5 Sibling boundary with 1.1.**
  - Sub-drop 1.1's `PLAN.md` cites `mcp_queries.go` lines 152, 159, 169, 182, 229, 247, 477, 514, 541, 550, 594. Sub-drop 1.2 cites lines 371, 398, 408, 686. No overlap ✓. The 1.1 N.4 cross-boundary note also explicitly excludes the 1.2 symbols.

- **1.6 `_BLOCKERS.toml` ↔ PLAN.md alignment.**
  - `_BLOCKERS.toml` declares `from = "1.2.2"`, `to = "1.2.1"`. Plan KindPayload declares 1.2.2 `blocked_by: ["1.2.1"]`. Aligned ✓. Same-package compile-unit rationale is correct.

- **1.7 Paths / Packages / Mage target.**
  - All droplets write only to `internal/service/artifact/**` ✓ (pure-additive).
  - Mage target `mage checkPkg ./internal/service/artifact` (with `./` prefix) — correct per 1.0b builder discovery.
  - Coverage ≥ 90% (not 70%) cited correctly per 1.0/1.0b precedent in AC, CompletionCriteria, and Droplet acceptance bullets ✓.

## 2. Findings

### 2.1 — BLOCKING: `NormalizeMetadataItem` signature contradicts live function

Plan Droplet 1.2.2 § 1 specifies:
> `NormalizeMetadataItem(metadata core.ArtifactMetadata) (map[string]any, error)`

And Plan AC line 42:
> `artifact.ExecuteMetadata(ctx, storage, ref)` … returns a normalized metadata item.

Live function `normalizeRepoMetadataItem` (Hylla `content` field) returns `(repoMetadataItem, error)` — a **typed struct**, not `map[string]any`. The struct `repoMetadataItem` is referenced 21+ fields deep with JSON tags. Converting the typed return to `map[string]any` is NOT a byte-for-byte semantic port — it changes the public contract observable to the eventual caller (MCP handler `handleRepoMetadata` returns this object via `toolResult(...)`, and stable JSON ordering / omitempty semantics depend on the typed struct's tag set).

**Action required:** Either (a) port `repoMetadataItem` as exported `ArtifactMetadataItem` (matching the `ArtifactListItem` pattern in § 5) and have `NormalizeMetadataItem` return `(ArtifactMetadataItem, error)`, OR (b) document explicitly that the typed service deliberately drops to `map[string]any` and how downstream JSON shape is preserved. Option (a) is the byte-for-byte safe choice and parallels how 1.2.2 handles `repoListItem` → `ArtifactListItem`.

### 2.2 — BLOCKING: Unported transitive deps in overview cluster

Plan Droplet 1.2.1 § 3 lists `normalizeRepoOverviewPayload` for porting. Hylla `code.depends_on` shows it calls `normalizeRepoOverviewPayloadMap` (also private, in `internal/cli/mcp_tools.go`). This callee is **not enumerated** anywhere in the plan or `RiskNotes`.

Additionally, the same `mcp_tools.go` file contains `normalizeRepoOverviewMetadataRows` ("upgrades overview metadata rows with decoded cost summaries") — likely a sibling helper invoked transitively from the overview-normalize chain.

**Action required:** Enumerate the full transitive helper chain that `normalizeRepoOverviewPayload` calls (read the live source between the function's declaration and the next sibling function), and decide for each: port to `internal/service/artifact/overview.go` private OR inline. Add a §3-bis entry to Droplet 1.2.1's Description. The current "builder MUST read the full function body" hedge in `RiskNotes` is not sufficient — the planner must enumerate, not defer.

### 2.3 — BLOCKING: Unported transitive deps in metadata cluster

Plan Droplet 1.2.2 § 1 lists `normalizeRepoMetadataItem`. Hylla `code.depends_on` shows it calls `decodeStoredLLMCostSummary` (also private, in `internal/cli/mcp_tools.go`). Without porting / inlining `decodeStoredLLMCostSummary`, `NormalizeMetadataItem` won't compile in the new package.

`decodeStoredLLMCostSummary` is also used by `decodeRepoListMetadata` (see 2.4), so it's a shared dep across metadata+list — it should land in its own file (`metadata.go` or a new private `cost.go`) and be reused.

**Action required:** Enumerate `decodeStoredLLMCostSummary` as a private helper to port. Confirm by Hylla that no callers outside the artifact domain reference it (a quick `hylla_refs_find` inbound check). If artifact-private, port; if shared with non-artifact callers, decide on re-extract vs. duplicate.

### 2.4 — BLOCKING: Unported transitive deps in list cluster

Plan Droplet 1.2.2 § 6 ports `queryRepoMetadataRows`. Hylla `content` field shows the live function body is:

```go
func queryRepoMetadataRows(ctx context.Context, storage ports.StoragePort, query string) ([]repoListItem, error) {
    if storage == nil { return nil, fmt.Errorf("storage is nil") }
    raw, err := storage.Query(ctx, query, nil)
    if err != nil { return nil, err }
    return decodeRepoListMetadata(raw)
}
```

`decodeRepoListMetadata` is **not enumerated** in the plan. Without porting it (or inlining its ~50-LOC body), 1.2.2 won't compile.

`decodeRepoListMetadata` further depends on:
- `repoListMetadataRow` (struct, raw artifact.Metadata DTO) — **not enumerated**.
- `artifactBranchKey` (private helper, dedup key) — **not enumerated**.
- `decodeStoredLLMCostSummary` (see 2.3) — **not enumerated**.

**Action required:** Enumerate `decodeRepoListMetadata`, `repoListMetadataRow`, `artifactBranchKey` (after verifying each is artifact-private via Hylla refs walks) and add them to Droplet 1.2.2's Description and Acceptance bullets. Update the `~140 LOC` size estimate — the metadata+list cluster is likely closer to ~200 LOC once these are included, still within the 200 LOC soft ceiling but tighter than the plan claims.

### 2.5 — `repoListItem` field-list hint is misleading

Plan Droplet 1.2.2 § 5 says:
> Fields: `ArtifactRef string`, `Branch string`, `Source string` (and any other fields confirmed by reading the struct).

Live `repoListItem` (Hylla `content` field) has **21 fields** including a `*core.LLMCostSummary` pointer field. The three-field hint is misleading and may bias a builder toward an incomplete port. The hedge "(and any other fields confirmed by reading the struct)" recovers, but the seed list misrepresents the struct.

**Action required:** Either (a) remove the field-list hint entirely and require builder to port the struct verbatim from Hylla `content` (preferred), OR (b) list all 21 fields. The current half-listed form is the worst of both options.

### 2.6 — Recommend explicit "shared-helper landing" decision

Items 2.2 / 2.3 / 2.4 surface a shared private helper (`decodeStoredLLMCostSummary`) used by both metadata-port (1.2.2 §1) and list-port (1.2.2 §6). The plan does not say where it lives in the new package. Builder needs explicit guidance, otherwise they may duplicate.

**Action required:** Add a Notes § entry — e.g. "Shared private helper `decodeStoredLLMCostSummary` lands in `metadata.go` and is imported by `list.go` via package-private access (same package, no import needed)."

## 3. Acceptance Criteria Sufficiency

- AC bullets are QA-checkable (`mage checkPkg ./internal/service/artifact`, name-pattern checks, coverage threshold) ✓.
- Test-naming convention `TestFunc_State_Expected` enforced ✓.
- `file:line` anchors on byte-port claims present in `RiskNotes` reference block ✓.
- Coverage ≥ 90% cited correctly per precedent ✓.
- **Gap:** No AC bullet explicitly says "no `internal/cli` files modified" beyond the constraint block. The CompletionCriteria has it implicitly. Consider promoting to a top-level AC bullet for verifier convenience — minor / non-blocking.

## 4. Decomposition Sanity

- Cut B (per-cluster) is reasonable.
- Two droplets — within the 1-4 code-block / 200-LOC droplet sizing rule.
- Same-package serialization via `blocked_by` is correctly applied (1.2.2 depends on 1.2.1).
- N.2 sizing claim "~120 LOC production" for 1.2.1 likely accurate; "~140 LOC production" for 1.2.2 is understated once findings 2.3 and 2.4 transitive ports are added — likely ~180-200 LOC. Still atomic.

## 5. Hylla Feedback

- **Hylla coverage was good for this review** — all named symbols resolved on first keyword lookup, `code.depends_on` and `callers` arrays surfaced every transitive helper the plan missed. `hylla_node_full` with default `detail_mode=normal` returned full `content` for the in-scope functions, which was sufficient to flag the signature mismatch in finding 2.1 without falling back to Read on `mcp_tools.go`.
- One minor ergonomic friction: `hylla_search_keyword` on a multi-symbol query (5 symbols comma-or-space-separated) returned all 5 plus some near-neighbors (e.g. `decodeRepoListMetadata`, `normalizeRepoOverviewMetadataRows`) in the same call. That's actually useful here because the near-neighbors turned out to be the missing transitive deps. The rebuild MCP should preserve this "near-neighbor surfacing" behavior — keyword search with `fields=["content"]` over a topic-clustered set is a good evidence shape for L2-walk verification.
- No misses, no fallbacks to `Read` / `Grep` / `Glob` for Go semantic queries this round. Two Read calls used: one for `PLAN.md` (markdown, Hylla out of scope) and one for `internal/service/scope/filter.go` (verifying `LatestVersionFilter` body — could have been a `hylla_node_full` call but the file is short enough that Read was faster).

## 6. Verdict

**FAIL — Round 1.** The plan needs revision on findings 2.1 (signature contradiction), 2.2 / 2.3 / 2.4 (unported transitive deps), 2.5 (misleading field hint), 2.6 (shared-helper landing). All blockers are addressable by a focused L2 re-walk of `mcp_tools.go` symbols `normalizeRepoOverviewPayload`, `normalizeRepoMetadataItem`, `queryRepoMetadataRows` — one `hylla_node_full` per symbol gives the full transitive dep set.

Recommend: route back to planner (Phase 3 cleanup) with this PROOF + the falsification sibling output. Round 2 should re-walk and re-enumerate. No spawn of build droplets (Phase 4) until Round 2 passes.

## TL;DR

- T1: Seven verification axes (seed-symbol enumeration, single-caller claim, hexagonal split, scope import, 1.1 boundary, blockers ledger, paths/packages/mage) all PASS.
- T2: Six findings block — `NormalizeMetadataItem` returns wrong type; `normalizeRepoOverviewPayloadMap`, `decodeStoredLLMCostSummary`, `decodeRepoListMetadata`, `repoListMetadataRow`, `artifactBranchKey` are unported transitive deps; `repoListItem` field hint misleading; shared-helper landing undefined.
- T3: AC bullets, test-naming, coverage, file:line anchors all sufficient — minor gap on "no internal/cli modified" promotion.
- T4: Decomposition is sound; 1.2.2 size estimate likely understated by 40-60 LOC once transitive ports are added; still atomic.
- T5: Hylla covered everything this review needed — no fallbacks.
- T6: FAIL Round 1; revise via L2 re-walk on three `mcp_tools.go` anchor symbols; spawn Round 2 plan-QA before Phase 4.
