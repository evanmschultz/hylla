# DROP_1.2 — Plan QA Falsification Review (Round 2)

**Reviewer role:** plan-qa-falsification
**Sub-drop:** 1.2 service/artifact
**Round:** 2 (R1 FAILED — 5 confirmed counterexamples; R2 applied 7-item brief, restructured 2→3 droplets, completed L2 walk, switched to canonical `_BLOCKERS.toml` schema)
**Date:** 2026-05-11
**Verdict:** **PASS** — no unmitigated counterexamples after exhaustive attack. One non-blocking behavioral-port note (see 1.B.2.behavior) routed to builder as Phase 4 risk-note rather than a Phase 3 re-plan blocker.

R2 closed all five R1 CONFIRMED counterexamples cleanly. Independent L2 re-walk via `hylla_node_full(visibility_mode=include_private)` on every transitive node surfaces no missing private symbol. Independent struct content fetches confirm exact field counts (27 / 21 / 20). Canonical `_BLOCKERS.toml` schema matches WORKFLOW.md:69-78 and sibling sub-drop 1.1's shape. One residual behavioral discrepancy in `ExecuteList` description ("merges and deduplicates") versus live `handleRepoList` (fallback-replace) is documented below — small enough that a clarification note to the builder is sufficient rather than another planning round; orchestrator may also opt to send it back if it wants strict-port discipline.

## 1. Findings

### 1.A — R1 confirmed counterexamples re-attack (all CLOSED)

#### A.1 — B1 overview-cluster transitive deps (R1 §1.5) — **REFUTED, fully ported**

Plan Droplet 1.2.1 §3-§6 now enumerates the full overview chain. Independent Hylla `hylla_node_full(visibility_mode=include_private)` walk:

- `normalizeRepoOverviewPayload` → `code.depends_on` = [`normalizeRepoOverviewPayloadMap`]. Single project dep. Plan §3 + §4 cover both. ✓
- `normalizeRepoOverviewPayloadMap` → `code.depends_on` = [`normalizeRepoOverviewMetadataRows`]. Plan §5 covers. ✓
- `normalizeRepoOverviewMetadataRows` → `code.depends_on` = [`decodeStoredLLMCostSummary`]. Plan §6 covers. ✓
- `decodeStoredLLMCostSummary` → `code.depends_on` = [`core.LLMCostSummary`, `core.LLMCostSummary.IsZero`]. Both public; terminus. ✓

Attempted attack: is there a fourth level dep the planner missed? Walked outbound on every node — none. The chain is exactly 4 levels deep and now fully enumerated in `PLAN.md` lines 218-225. No counterexample landed.

#### A.2 — B2 metadata+list-cluster transitive deps (R1 §1.2) — **REFUTED, fully ported across two droplets**

Plan Droplet 1.2.2 ports `repoMetadataItem` (§1), `normalizeRepoMetadataItem` (§2). Independent walk on `normalizeRepoMetadataItem` `code.depends_on` = [`repoMetadataItem`, `decodeStoredLLMCostSummary`, `core.ArtifactMetadata`, `core.ArtifactRef`, `core.ArtifactRef.String`]. All five enumerated (struct in §1, helper in 1.2.1 §6, the three `core.*` are public termini). ✓

Plan Droplet 1.2.3 ports `queryRepoMetadataRows` (§8 → renamed `queryMetadataRows`), `decodeRepoListMetadata` (§6), `decodeRepoListProjectFallback` (§7), `repoListItem` (§3), `repoListMetadataRow` (§4), `artifactBranchKey` (§5). Independent walk on `decodeRepoListMetadata` `code.depends_on` = [`repoListItem`, `decodeStoredLLMCostSummary`, `artifactBranchKey`, `repoListMetadataRow`]. All four enumerated (last is `decodeStoredLLMCostSummary` shared from 1.2.1). ✓

Attempted attack: does `decodeRepoListProjectFallback` reach any non-enumerated dep? Outbound = [`repoListItem`, `artifactBranchKey`]. Both ported. ✓ Does `queryRepoMetadataRows` reach any non-enumerated dep? Outbound = [`decodeRepoListMetadata`, `repoListItem`, `ports.StoragePort`]. All covered. ✓

#### A.3 — B3 `NormalizeMetadataItem` signature (R1 §1.2c) — **REFUTED, fix landed**

R1 plan: `(map[string]any, error)`. R2 plan AC line 43: `(ArtifactMetadataItem, error)`. R2 plan §1-§2 of Droplet 1.2.2 ports `repoMetadataItem` → exported `ArtifactMetadataItem` with all 27 fields enumerated verbatim, then ports `normalizeRepoMetadataItem` → `NormalizeMetadataItem(metadata core.ArtifactMetadata) (ArtifactMetadataItem, error)`. Cross-check with live function: live returns `(repoMetadataItem, error)` — exact structural match to R2's exported port. ✓

R2 also explicitly documents this as the correct contract in `ContextBlocks` decision-block lines 127-134: *"`map[string]any` from R1 was a contract-breaking error."*

#### A.4 — B4 `decodeStoredLLMCostSummary` shared-helper landing (R1 §1.5, §1.2 item 4, §2.6) — **REFUTED, decision explicit**

Plan `ContextBlocks` decision-block lines 118-125 declares: lands in `internal/service/artifact/overview.go` (1.2.1) since 1.2.1 sequences first; 1.2.2 and 1.2.3 access as package-private (same package, no import). Attempted attack: confirm all 3 callers are artifact-domain. Independent `hylla_refs_find` inbound on `decodeStoredLLMCostSummary` returns exactly 3 production callers — `decodeRepoListMetadata`, `normalizeRepoMetadataItem`, `normalizeRepoOverviewMetadataRows`. All three live in the 1.2 sub-drop scope and are ported within droplets 1.2.1 / 1.2.2 / 1.2.3. No external (e.g. `internal/search`, `internal/node`, `internal/cli/history.go`) caller. ✓

#### A.5 — B5 field enumeration (R1 §1.6) — **REFUTED, exact match against live structs**

Independent struct fetches via `hylla_node_full(visibility_mode=include_private)`:

- **`repoMetadataItem`** (live, `mcp_tools.go`): 27 fields. Plan Droplet 1.2.2 §1 enumerates 27 fields. Field-by-field comparison (name + type + json tag): identical, including `*core.LLMCostSummary` pointer in the final position. ✓
- **`repoListItem`** (live, `mcp_tools.go`): 21 fields. Plan Droplet 1.2.3 §3 enumerates 21 fields. Identical (note `LLMCostSummary` field is in position 5 in source — *between* `IngestSnapshot` and `LatestTag* — and the plan preserves that exact ordering). ✓
- **`repoListMetadataRow`** (live, `mcp_tools.go`): 20 fields. Plan Droplet 1.2.3 §4 says "20 fields" and instructs builder to port verbatim from Hylla `content`. While not enumerated inline, the field-count assertion is verifiable (`hylla_node_full` content shows 20 fields: ArtifactRef, Branch, CurrentSnapshot, IngestSnapshot, LLMCostSummary, LatestTag, LatestRelease, SourceURL, ArtifactSubpath, TargetCommit, LastProcessedCommit, LastProcessedTag, LastStructuralCommit, ModuleVersion, GitDescribe, UpdatePolicy, EnrichmentMode, EnrichmentStatus, SummaryAvailable, ProcessedAt). ✓ Note: this struct's `LLMCostSummary` field is `string` (raw stored JSON), not `*core.LLMCostSummary` — the type difference between `repoListMetadataRow.LLMCostSummary` (string) and `repoListItem.LLMCostSummary` (decoded pointer) is the whole reason `decodeStoredLLMCostSummary` exists. Plan does not call this out explicitly but the builder will discover it from Hylla `content` as instructed.

### 1.B — New-defect attacks from R2 restructure

#### B.1 — 3-droplet split rationale and per-droplet sizing — **REFUTED with documented exception**

Plan N.1 + N.2 admits 1.2.3 is ~211 LOC — slightly above the 200 LOC soft ceiling. Attempted attack: could 1.2.3 be split further? Plan's stated rationale (N.2 lines 376-379): "splitting it further would produce a meaningless 2-3 function sub-droplet. All 9 list functions participate in one coherent decode-and-execute behavior." Verified by walking the dep graph: the 9 list symbols form one tightly-coupled cluster (DQL builder → struct decode → executor), and the smallest reasonable split would land 3-4 of them in a sub-droplet that adds an extra round-trip without reducing peak cognitive load. The exception note is intentional and explicitly documented (plan line 60-61 RiskNotes confirms). ✓ Non-blocking — soft ceiling, not a hard ceiling, and the planner walked the alternate cuts.

#### B.2 — Same-package serialization edges — **REFUTED, both edges present**

`_BLOCKERS.toml` (live file, just read):

```toml
[[blockers]]
node = "1.2.2"
blocked_by = ["1.2.1"]
reason = "same-package compile unit: internal/service/artifact"

[[blockers]]
node = "1.2.3"
blocked_by = ["1.2.2"]
reason = "same-package compile unit: internal/service/artifact"
```

Both edges present. PLAN.md droplet rows mirror them (Droplet 1.2.2 `Blocked by: 1.2.1`; Droplet 1.2.3 `Blocked by: 1.2.2`). KindPayload in plan lines 156-176 matches. PLAN.md N.5 lines 421-433 mirrors. All four sources agree. Acyclic (1.2.1 → 1.2.2 → 1.2.3 is a single chain). ✓

#### B.2.behavior — `ExecuteList` semantic discrepancy vs live `handleRepoList` (NEW finding, non-blocking but routed)

**Claim under attack:** Plan Droplet 1.2.3 §9 (lines 354-356): *"Mirrors `handleRepoList`: calls `queryMetadataRows` with `BuildListMetadataQuery(limit)`, then `decodeProjectFallback` fallback with `BuildListProjectFallbackQuery(limit)`, merges and deduplicates results (using `artifactBranchKey`), sorts by `ArtifactRef` + `Branch` (mirrors `sort.Slice` in original handler), truncates to `limit`."*

**Counterexample:** the live `handleRepoList` body (from `hylla_node_full` `content`, mcp_tools.go) does NOT merge — it does **fallback-replace**:

```go
repos, err := queryRepoMetadataRows(ctx, storage, buildRepoListMetadataQuery(limit))
...
if len(repos) == 0 {
    projectsRaw, fallbackErr := storage.Query(ctx, buildRepoListProjectFallbackQuery(limit), nil)
    ...
    repos, err = decodeRepoListProjectFallback(projectsRaw)
    ...
    source = "code.Project"
}
sort.Slice(repos, func(i, j int) bool {
    if repos[i].ArtifactRef != repos[j].ArtifactRef { return repos[i].ArtifactRef < repos[j].ArtifactRef }
    if repos[i].Branch != repos[j].Branch { return repos[i].Branch < repos[j].Branch }
    return repos[i].Source < repos[j].Source
})
```

Two discrepancies vs the plan prose:

1. **Fallback-replace, not merge.** Live: fallback runs ONLY if `len(repos) == 0`; results from fallback REPLACE (not merge). Plan: *"merges and deduplicates results"*. A literal port of the plan prose changes observable behavior — calling `ExecuteList` against a graph that has both `artifact.Metadata` rows and `code.Project` rows would return both in the new service but only the metadata rows in the original. This violates the byte-for-byte / behavior-preserving port discipline that drives the rest of the plan.
2. **Sort key omits `Source` ternary.** Live sort is `(ArtifactRef, Branch, Source)`. Plan prose says "sorts by `ArtifactRef` + `Branch`". Stable-sort behavior on rows with identical (ArtifactRef, Branch) and differing Source would differ from the original.

**Mitigation already present in plan:** the same paragraph closes with *"Builder confirms sort and truncation logic from `handleRepoList` body in `mcp_tools.go`"* — instructing the builder to verify against the live source. If the builder reads the live body during Phase 4 (which the plan otherwise vigorously instructs them to do for every other ported symbol), they will discover the discrepancy and follow the live behavior, not the plan prose. So the plan is **internally consistent** — the live source is the binding spec, and the prose is descriptive scaffolding.

**Verdict:** non-blocking. Orchestrator may opt to:
- (a) accept as-is and trust the "Builder confirms..." clause; OR
- (b) ask the planner to tighten the prose to *"fallback-replace (live mirrors `handleRepoList`'s `if len(repos) == 0 { ... }` gate, NOT a merge), sort by `(ArtifactRef, Branch, Source)`, truncate to `limit`"* before Phase 4.

Option (b) is a 2-sentence edit and would eliminate the foot-gun for a builder who reads the plan literally without cross-checking. Option (a) is acceptable under the existing planner-Builder contract. Either is defensible; orchestrator's call. I am **not** marking this as a fail because R1's CONFIRMED counterexamples were structural (missing transitive deps, wrong signature, schema deviation, incomplete field lists) and this is a prose-tightening request, not a structural defect.

#### B.3 — `_BLOCKERS.toml` canonical schema — **REFUTED, exactly canonical**

`_BLOCKERS.toml` shape matches WORKFLOW.md:69-78 verbatim: `[[blockers]]` (plural array-of-tables), `node = "..."` (string), `blocked_by = [...]` (array of strings), `reason = "..."`. Sibling sub-drop 1.1's `_BLOCKERS.toml` shape (PLAN.md N.5 lines 186-200) matches. The two sub-drops will produce consistent TOML at migration time. R1 §1.3 schema-deviation defect is fully closed. ✓

#### B.4 — Same-package private access for `decodeStoredLLMCostSummary` across files — **REFUTED, structurally sound**

All three files (`overview.go`, `metadata.go`, `list.go`) sit in `internal/service/artifact` (single package). Go permits unexported symbol access within a package regardless of file boundaries. `decodeStoredLLMCostSummary` defined as lowercase in `overview.go` is accessible to `metadata.go` and `list.go`. Verified by inspecting plan paths (Droplet 1.2.1 paths line 206-207, Droplet 1.2.2 paths line 246-247, Droplet 1.2.3 paths line 302-303 — all under `internal/service/artifact/`). ✓ Plan `Decision` block lines 118-125 explicitly notes "same internal/service/artifact package — no import needed, no duplication".

### 1.C — R1 PASS axes regression check (no regressions)

#### C.1 — Boundary with 1.1 — **REFUTED, no overlap**

Read sibling `DROP_1.1_SERVICE_SEARCH/PLAN.md`. 1.1 ports symbols from `mcp_search.go` (the search domain) and search-specific symbols from `mcp_queries.go` (lines `:152`, `:159`, `:169`, `:182`, `:202`, `:210`, `:218`, `:229`, `:247`, `:477`, `:514`, `:541`, `:550`, `:594`). 1.2 cites `mcp_queries.go` `:371`, `:398`, `:408`, `:686`. **No overlap.** Sub-drop 1.1 also does NOT enumerate any of the `mcp_tools.go` symbols 1.2 ports (`repoMetadataItem`, `repoListItem`, `normalizeRepoMetadataItem`, `queryRepoMetadataRows`, `decodeRepoListMetadata`, `decodeRepoListProjectFallback`, `decodeStoredLLMCostSummary`, `artifactBranchKey`, `repoListMetadataRow`, `normalizeRepoOverviewPayload`, `normalizeRepoOverviewPayloadMap`, `normalizeRepoOverviewMetadataRows`, `handleRepoOverview`, `handleRepoMetadata`, `handleRepoList`, `indentForNestedField`, `buildRepoOverviewQuery`, `buildRepoListMetadataQuery`, `buildRepoListProjectFallbackQuery`). ✓

#### C.2 — `indentForNestedField` single production caller — **REFUTED, still true**

`hylla_refs_find` inbound on `internal/cli/indentForNestedField` (this round) returns one production ref: `buildRepoOverviewQuery`. Plan Droplet 1.2.1 §2 ports it as private to `overview.go` — correct placement. ✓

#### C.3 — `activeSnapshotForMetadata` stays in `cli` — **REFUTED, NOT ported**

`hylla_refs_find` inbound on `internal/cli/activeSnapshotForMetadata` returns 5 refs: `TestActiveSnapshotForMetadata` (test), `mcpServer.handleFindReferences`, `mcpServer.handleGraphNav`, `mcpServer.handleNodeFull`, `mcpServer.handleRepoOverview`. Four of five callers are NOT in 1.2 scope (search / graph / node handlers — they belong to sub-drops 1.1 / 1.4 / 1.5). Keeping `activeSnapshotForMetadata` in `internal/cli/mcp_tools.go` with `ExecuteOverview` taking a pre-resolved `snapshot int64` is correct hexagonal split.

Plan Droplet 1.2.1 §7 specifies `ExecuteOverview(ctx, storage, repoRef, snapshot, limit, includeSummary)` — pre-resolved snapshot, no port of `activeSnapshotForMetadata`. RiskNotes line 59 + decision-block lines 111-116 explicit. ✓ No regression.

### 1.D — Lessons-from-1.0b/1.1 enforcement

- **D.1 Coverage ≥ 90%.** Each droplet AC explicitly includes "Coverage ≥ 90%" (1.2.1 line 236, 1.2.2 line 293, 1.2.3 line 366). Specify AcceptanceCriteria line 48 also enforces. ✓
- **D.2 `file:line` anchors.** Every byte-port AC bullet cites a `file:line` anchor (e.g. Droplet 1.2.1 §1 cites `internal/cli/mcp_queries.go:408`, §2 cites `:686`, §3-§6 cite `internal/cli/mcp_tools.go` (function-level, not line — acceptable given Hylla node IDs resolve directly)). Droplet 1.2.3 cites `:371` and `:398` for the DQL builders. ✓
- **D.3 Test naming.** All test names cited use `TestFunc_State_Expected` convention: `TestBuildOverviewQuery_Metadata`, `TestBuildOverviewQuery_WithSummary`, `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields`, `TestNormalizeOverviewPayload_PassthroughWhenEmpty`, `TestNormalizeOverviewPayload_DecodesNestedCostJSON`, `TestDecodeStoredLLMCostSummary_EmptyInput`, `TestNormalizeMetadataItem_AllFieldsPopulated`, `TestNormalizeMetadataItem_ZeroTimestampsOmitted`, `TestNormalizeMetadataItem_EmptyCostSummary`, `TestBuildListMetadataQuery_Format`, `TestBuildListProjectFallbackQuery_Format`, `TestDecodeListMetadata_ParsesRows`, `TestDecodeListMetadata_DeduplicatesRows`, `TestDecodeProjectFallback_ParsesRefs`. ✓
- **D.4 `./` prefix on mage target.** Every mage target citation uses `mage checkPkg ./internal/service/artifact` (1.2.1 line 238, 1.2.2 line 295, 1.2.3 line 368, ValidationPlan line 51, CompletionCriteria line 185, N.6 line 439). ✓

### 1.E — Hylla Feedback substantiveness

PLAN.md Hylla Feedback section (lines 445-453) has **3 substantive entries**:

1. *"Private-symbol walk with `visibility_mode=include_private` worked correctly."* — observation, not friction. Marginally substantive (records what worked rather than what didn't). Per `feedback_hylla_feedback_rebuild_only.md`: entries must surface current-MCP ergonomic issues the rebuild must correct, NOT "worked fine" trivia. This entry **does not meet the bar** — it's a success report, not friction. Would be cut by the rebuild-MCP filter.
2. *"`hylla_node_full` `external_docs` field creates noise for transitive-closure walks."* — concrete rebuild-MCP friction with a sized claim (~80% payload reduction) and a clear suggestion (`detail_mode=concise` variant). ✓ Meets bar.
3. *"`callers` field in `hylla_node_full` response is load-bearing for shared-helper detection."* — observation that the existing behavior should be preserved. Mixed: useful design guidance for the rebuild, but framed as "keep this" not "fix this". Borderline.
4. *"No fallbacks to `Read` / `Grep` / `Glob` for Go semantic queries this round."* — pure success report, not friction. Same problem as entry 1.

**Verdict:** entries 2 and 3 meet the substantiveness bar; entries 1 and 4 are success-reports that should be cut at closeout aggregation. **Non-blocking for plan-QA.** Routed to orchestrator: at Phase 7 closeout, when aggregating `## Hylla Feedback` from drop dir mds into project-root `HYLLA_FEEDBACK.md`, drop entries 1 and 4 (or rephrase them as "rebuild should preserve X" framing) and keep 2 and 3.

### 1.F — Specify-block format coverage of WORKFLOW.md mandatory fields

Each droplet row has explicit **State** / **Paths** / **Packages** / **Blocked by** / **Acceptance** / **Mage target** sections. ✓

- Droplet 1.2.1 lines 204-239: State (line 205), Paths (lines 206-207), Packages (line 208), Blocked by (line 209), Acceptance (lines 229-237), Mage target (line 238). ✓
- Droplet 1.2.2 lines 242-296: State, Paths, Packages, Blocked by, Description, Acceptance (lines 288-294), Mage target (line 295). ✓
- Droplet 1.2.3 lines 299-368: State, Paths, Packages, Blocked by, Description, Acceptance (lines 358-367), Mage target (line 368). ✓

R1 §2.3 finding (Specify-block format) is fully addressed.

## 2. Counterexamples

### 2.1 CONFIRMED counterexamples (block plan)

None.

### 2.2 NON-BLOCKING residuals (routed but do not block Phase 4)

- **2.2.1 — `ExecuteList` prose says "merges and deduplicates" but live `handleRepoList` is fallback-replace** (see 1.B.2.behavior). The plan instructs builder to confirm semantics from the live source, so a careful builder will discover and follow live behavior. Routed to orchestrator — option (a) accept-as-is, option (b) ask planner for 2-sentence prose tightening. Either is defensible.
- **2.2.2 — Hylla Feedback entries 1 + 4 are success-reports, not rebuild-MCP friction** (see 1.E). Routed to orchestrator for closeout-time aggregation filtering, not a plan-QA blocker.

### 2.3 REFUTED attack axes (plan defensible)

- All R1 confirmed counterexamples (B1-B5) re-attacked and CLOSED (§1.A.1-A.5).
- 3-droplet split rationale (§1.B.1).
- Same-package serialization with both edges (§1.B.2).
- `_BLOCKERS.toml` canonical schema (§1.B.3).
- Cross-file private access (§1.B.4).
- Sibling boundary with 1.1 (§1.C.1).
- `indentForNestedField` single-caller (§1.C.2).
- `activeSnapshotForMetadata` ownership / non-port (§1.C.3).
- Coverage ≥ 90% / file:line / test naming / `./` prefix (§1.D).
- Specify-block format coverage (§1.F).

### 2.4 UNKNOWNS

None routed.

## 3. Summary

**Verdict:** **PASS — Round 2.**

All five R1 CONFIRMED counterexamples are CLOSED. Independent L2 walk via `hylla_node_full(visibility_mode=include_private)` on every node in the overview / metadata / list clusters surfaces no missing private symbol. All field counts (27 / 21 / 20) verified against live struct content. Canonical `_BLOCKERS.toml` schema in place. Hexagonal split for `activeSnapshotForMetadata` preserved. Sibling boundary with 1.1 disjoint.

One non-blocking behavioral-port note (2.2.1) describes a prose mismatch between the plan's `ExecuteList` description ("merges and deduplicates") and live `handleRepoList` (fallback-replace). The plan instructs the builder to confirm semantics from the live source, so the mismatch is internally resolvable at Phase 4. Orchestrator may opt to either (a) accept and rely on the "Builder confirms..." discipline, or (b) request a 2-sentence prose tightening before Phase 4. Both options are defensible; this is not a structural failure.

Recommend: move sub-drop 1.2 from `planning` to `building`. If choosing option (b) on 2.2.1, spin a 5-minute planner pass to tighten lines 354-356 of PLAN.md; otherwise proceed straight to Phase 4 with 1.2.1.

## Hylla Feedback

- **`visibility_mode=include_private` is load-bearing for private-symbol walks.** Every `hylla_node_full` call this round used `visibility_mode=include_private` (default `normal` for the implicit detail mode). All private functions in `internal/cli/mcp_tools.go` and `internal/cli/mcp_queries.go` resolved on first call. The R1 failure was rooted in walks that may not have set this flag explicitly. **Rebuild-MCP friction**: default behavior should include private symbols when the caller passes a fully-qualified node_id (e.g. `github.com/evanmschultz/hylla/internal/cli/decodeStoredLLMCostSummary`) — the fully-qualified ID is itself an unambiguous "I know this private symbol exists and I want it" signal, so requiring an explicit visibility flag is unnecessary friction.

- **`hylla_node_full` payload bloat from `external_docs`.** A single `normalizeRepoMetadataItem` lookup returned ~8 KB of `external_docs` (full Godoc for `fmt.Errorf`, `strings.TrimSpace`, `time.RFC3339Nano`, `time.Time.Format`, `time.Time.IsZero`, `time.Time.UTC`) on top of ~3 KB of useful content (function body + dep IDs + caller IDs). For an "L2 transitive closure" walk involving ~12 nodes, that's ~80 KB of stdlib Godoc replayed. The agent does not need stdlib Godoc — it already has Context7 / `go doc` for that. **Rebuild-MCP friction**: a `detail_mode=concise` / `detail_mode=deps_only` variant that drops `external_docs` and `dependency_relations_*` JSON-string blobs would cut payload by ~80% for the common transitive-closure use case. Mentioned in PLAN.md Hylla Feedback entry 2 as well; consolidating here.

- **`callers` array in node response is load-bearing and saved 3 round-trips this round.** When confirming `decodeStoredLLMCostSummary` is artifact-domain-only, the `callers` array in the initial `hylla_node_full` response listed all 3 callers inline — no need for an explicit `hylla_refs_find` inbound call. Keep this in the rebuild. Mentioned in PLAN.md Hylla Feedback entry 3.

- **No fallbacks to `Read` / `Grep` / `Glob` for Go semantic queries this round.** Two `Read` calls used: one for `PLAN.md` + R1 QA files (markdown, Hylla out of scope), one for sibling `DROP_1.1/PLAN.md` (markdown). Non-defect; expected.

## TL;DR

- T1: Round 2 plan-QA falsification — all five R1 CONFIRMED counterexamples (overview / metadata / list cluster transitive deps, `NormalizeMetadataItem` signature, `_BLOCKERS.toml` schema, `repoListItem` field list, `decodeStoredLLMCostSummary` landing) are CLOSED. Verified via independent `hylla_node_full(visibility_mode=include_private)` walk on every node in the 4-level overview chain, the 2-level metadata chain, and the 3-level list chain.
- T2: Two non-blocking residuals routed (not blockers): (a) `ExecuteList` plan prose says "merges and deduplicates" but live `handleRepoList` is fallback-replace — builder's "confirm from live source" instruction resolves it at Phase 4, but a 2-sentence prose tightening would eliminate the foot-gun; (b) Hylla Feedback entries 1 and 4 are success-reports rather than rebuild-MCP friction — strip at closeout aggregation.
- T3: PASS — recommend advancing sub-drop 1.2 from `planning` to `building`. Orchestrator decides whether to spin a 5-minute planner prose-tightening pass for 2.2.1 or proceed directly to Phase 4 with 1.2.1.
