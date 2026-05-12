# DROP_1.2 — Plan QA Falsification Review (Round 1)

**Reviewer role:** plan-qa-falsification
**Sub-drop:** 1.2 service/artifact
**Round:** 1
**Date:** 2026-05-11
**Verdict:** **FAIL** — multiple confirmed counterexamples; plan revision required before Phase 4 (Build).

This adversarial pass attempts to construct counterexamples against the plan's claims. It targets axes orthogonal to (and overlapping with) the parallel `PLAN_QA_PROOF.md` Round 1 review. Where overlap exists, this review provides independent Hylla-grounded reproduction; where unique, it surfaces issues the proof pass did not flag.

## 1. Findings

### 1.1 Attack axes attempted and outcomes

| # | Attack axis | Outcome | Detail |
|---|-------------|---------|--------|
| A.1 | Missing `blocked_by` between same-package droplets | REFUTED | `_BLOCKERS.toml` + Droplet 1.2.2 row both serialize 1.2.2 on 1.2.1. PLAN.md KindPayload also encodes the edge. |
| A.2 | Cycles in `blocked_by` | REFUTED | Single edge 1.2.2 → 1.2.1; acyclic. |
| A.3 | `_BLOCKERS.toml` ↔ PLAN.md drift | **CONFIRMED — schema drift** | See finding 1.3. |
| B.4 | Hidden caller in another sub-drop's scope | REFUTED | L2 walk against `mcp_queries.go` 1.2-anchor symbols (`:371`, `:399`, `:409`, `:687`) shows none are referenced from sub-drop 1.1 scope. |
| B.5 | `indentForNestedField` single-caller claim | REFUTED | `hylla_refs_find` inbound on `internal/cli/indentForNestedField` returns exactly one production ref: `buildRepoOverviewQuery`. Planner correct. |
| B.6 | `activeSnapshotForMetadata` ownership | REFUTED | `hylla_refs_find` inbound shows 4 production callers: `handleFindReferences`, `handleGraphNav`, `handleNodeFull`, `handleRepoOverview` + 1 test. Only `handleRepoOverview` is in 1.2 scope; the other 3 are owned by 1.3 / 1.4 / 1.5. Keeping it in `internal/cli/mcp_tools.go` and passing pre-resolved `snapshot int64` to `ExecuteOverview` is correct hexagonal choice. |
| B.7 | Boundary with 1.1 | REFUTED | 1.1 cites lines `:152`, `:159`, `:169`, `:182`, `:229`, `:247`, `:477`, `:514`, `:541`, `:550`, `:594`; 1.2 cites `:371`, `:399`, `:409`, `:687`. Disjoint. No symbol-level overlap. |
| B.8 | scope/normalize import correctness | REFUTED | `hylla_refs_find` outbound on `buildRepoOverviewQuery` returns `joinFilterClauses`, `repoBranchFilter`, `repoRefValue`, `repoScopeFilter`, `snapshotVersionFilter` (all sub-drop 1.0 scope/*), plus `indentForNestedField` (same-package) and `core.ArtifactRef`. Matches planner's claim. `buildRepoListProjectFallbackQuery` outbound = `latestVersionFilter` (1.0 scope) only. Matches. |
| C.9 | `file:line` anchor accuracy | REFUTED (with off-by-one notes — see 1.4) | Each cited anchor resolves to the documented symbol within ±1 line of the actual declaration. Acceptable (planner appears to be citing docstring line, not `func` line). |
| C.10 | Coverage ≥ 90% in AC | REFUTED | Both Droplet 1.2.1 and 1.2.2 AC bullets include "Coverage ≥ 90%." Specify block CompletionCriteria also requires it. |
| C.11 | Test naming convention | REFUTED | Both droplets cite `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` shape: `TestBuildOverviewQuery_Metadata`, `TestBuildOverviewQuery_WithSummary`, `TestNormalizeOverviewPayload_PassthroughWhenNoCostJSON`, `TestBuildListMetadataQuery_Format`, etc. |
| C.12 | `./` prefix on mage target | REFUTED | Both droplets and the Specify block use `mage checkPkg ./internal/service/artifact`. |
| D.13 | `ArtifactListItem` struct export | REFUTED (minor field-list issue, see 1.6) | Phase-2 callers (TUI + history + CLI MCP handler) consume the struct as a typed return; exporting it from `internal/service/artifact` is justified by the typed-service contract. |
| D.14 | Private helper placement (`indentForNestedField`) | REFUTED | Droplet 1.2.1 §2 explicitly ports as private. Notes N.3 confirms public-API surface excludes it. |
| D.15 | Hexagonal pattern (`ExecuteOverview` takes pre-resolved snapshot) | REFUTED | Signature `ExecuteOverview(ctx, storage, repoRef, snapshot, limit, includeSummary)` accepts pre-resolved `snapshot int64`. `ContextBlocks` decision-block lines 99–103 explicit. |
| E.16 | `internal/cli/*.go` modifications | REFUTED | Each droplet `Paths:` lists only `internal/service/artifact/*.go` files. Pure-additive invariant explicit in `ContextBlocks` line 62–64 and N.7. |
| F.17 | Specify-block format coverage of WORKFLOW.md mandatory fields | REFUTED | Specify block + Decomposition rows together provide State / Paths / Packages / Blocked by / Acceptance for each droplet. Format alternative is acceptable. |
| G.18 | Hylla Feedback substantiveness | UNKNOWN | The plan as written does not contain a Hylla Feedback section. The spawn prompt claimed 3 items recorded somewhere; not found in PLAN.md, BUILDER_WORKLOG.md, or CLOSEOUT.md (the latter two empty/stub for this round). See finding 1.7 — this is a non-defect for plan content but a spawn-prompt-vs-artifact drift orchestrator may want to track. |
| B.5+ | **Unported transitive deps in metadata+list cluster** | **CONFIRMED — see 1.2** | The N.7.j L2 re-walk surfaces 6+ symbols the planner did not enumerate. |
| B.5+ | **Unported transitive dep in overview cluster** | **CONFIRMED — see 1.5** | `normalizeRepoOverviewPayload` calls `normalizeRepoOverviewPayloadMap` → `normalizeRepoOverviewMetadataRows` → `decodeStoredLLMCostSummary`. None enumerated. |
| extra | **`NormalizeMetadataItem` signature contradicts live function** | **CONFIRMED — see 1.2c** | Live `normalizeRepoMetadataItem` returns `(repoMetadataItem, error)`; plan specifies `(map[string]any, error)`. |

## 1.2 CONFIRMED counterexample — Droplet 1.2.2 metadata+list cluster has 5 unported transitive deps

**Claim under attack:** Plan N.4 line 264: *"No cross-sub-drop residuals found. No E1/E2-class symbols surfaced. All deps are either going to `scope`, `normalize`, `core`, stdlib, or are artifact-exclusive helpers ported in 1.2 itself."*

**Counterexample reproduction:**

1. **`decodeRepoListMetadata` (mcp_tools.go).**
   - `hylla_refs_find` outbound on `internal/cli/queryRepoMetadataRows` returns `decodeRepoListMetadata`, `repoListItem`, `StoragePort`. Live function body (Hylla `content`):
     ```go
     func queryRepoMetadataRows(ctx context.Context, storage ports.StoragePort, query string) ([]repoListItem, error) {
         if storage == nil { return nil, fmt.Errorf("storage is nil") }
         raw, err := storage.Query(ctx, query, nil)
         if err != nil { return nil, err }
         return decodeRepoListMetadata(raw)
     }
     ```
   - Planner ports `queryRepoMetadataRows` (Droplet 1.2.2 §6) but does NOT enumerate `decodeRepoListMetadata` anywhere. After port, the ported `queryMetadataRows` calls an undefined symbol; `mage checkPkg ./internal/service/artifact` will fail with `undefined: decodeRepoListMetadata`.
   - `hylla_refs_find` inbound on `decodeRepoListMetadata` confirms its only production caller is `queryRepoMetadataRows`. It is artifact-private — port to `internal/service/artifact/list.go` (or shared file) as private helper.

2. **`repoListMetadataRow` (struct, mcp_tools.go).**
   - `hylla_refs_find` inbound returns 1 production ref: `decodeRepoListMetadata`. `hylla_node_full` content on `decodeRepoListMetadata` shows `decoded.Repos []repoListMetadataRow`. Port required to satisfy the typed unmarshal target inside `decodeRepoListMetadata`.

3. **`artifactBranchKey` (mcp_tools.go).**
   - `hylla_refs_find` inbound returns 2 production refs: `decodeRepoListMetadata`, `decodeRepoListProjectFallback`. Both are 1.2.2 ports. Port required as private helper.

4. **`decodeStoredLLMCostSummary` (mcp_tools.go).**
   - `hylla_refs_find` inbound returns 3 production refs: `decodeRepoListMetadata`, `normalizeRepoMetadataItem`, `normalizeRepoOverviewMetadataRows`. All three callers are inside the 1.2 sub-drop scope (the first two are direct ports; the third is a missed transitive — see 1.5). Artifact-private. Port required.

5. **`repoMetadataItem` (struct, mcp_tools.go).**
   - `hylla_refs_find` outbound on `normalizeRepoMetadataItem` (live function) returns `decodeStoredLLMCostSummary`, `repoMetadataItem`, `core.ArtifactMetadata`, `core.ArtifactRef`, `core.ArtifactRef.String`. The live return type is `repoMetadataItem`, not `map[string]any` — see 1.2c.

### 1.2c CONFIRMED — `NormalizeMetadataItem` signature contradicts the live function (also flagged by QA Proof § 2.1)

Plan Droplet 1.2.2 §1 specifies `NormalizeMetadataItem(metadata core.ArtifactMetadata) (map[string]any, error)`.

Live `normalizeRepoMetadataItem` returns `(repoMetadataItem, error)` — a typed struct with explicit JSON tags. Converting to `map[string]any` is not a byte-for-byte port; it changes the observable JSON shape and ordering of the eventual MCP `toolResult(...)` response. Falsification confirms the QA Proof finding; the structural fix is to port `repoMetadataItem` as exported `ArtifactMetadataItem` (parallel to `repoListItem` → `ArtifactListItem`) and return that typed value from `NormalizeMetadataItem` and `ExecuteMetadata`. Otherwise the Phase 2 sub-drop 1.8 caller-rewire will not be a behavior-preserving swap.

## 1.3 CONFIRMED counterexample — `_BLOCKERS.toml` uses wrong schema vs WORKFLOW.md canonical form

**Claim under attack:** N.5 line 270-277 of PLAN.md and the live `_BLOCKERS.toml` file.

**Canonical schema** per `workflow/drops/WORKFLOW.md:69-78`:
```toml
[[blockers]]
node = "1.3"
blocked_by = ["1.1", "1.2"]
reason = "..."
```

**Live file** at `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/_BLOCKERS.toml`:
```toml
[[blocker]]
from   = "1.2.2"
to     = "1.2.1"
reason = "same-package compile unit: internal/service/artifact — parallel builders would trip each other's mage checkPkg run"
```

Three structural deviations from canonical:
- `[[blocker]]` (singular) vs canonical `[[blockers]]` (plural).
- `from` / `to` keys vs canonical `node` / `blocked_by` keys.
- `to` as scalar string vs canonical `blocked_by` as array of strings.

**Why this matters beyond cosmetics:**
- WORKFLOW.md line 82 states: *"When Tillsyn ships a coordination runtime that hylla adopts, `_BLOCKERS.toml` becomes the one-shot migration source: each `[[blockers]]` row loads into the runtime `blocked_by` field."* A loader keyed on `[[blockers]]` array-of-tables with `node` + `blocked_by[]` will silently see zero rows from this file's `[[blocker]]` array. Migration would lose the serialization edge.
- The sibling sub-drop 1.1's PLAN.md N.5 (line 174-187) proposes the **canonical** schema. The two sub-drops will produce inconsistent TOML if both ship as-is.

**Sibling 1.1 N.5 (correct shape):**
```toml
[[blockers]]
node = "1.1.2"
blocked_by = ["1.1.1"]
reason = "same-package compile unit — 1.1.1 must commit first"
```

**Required fix in 1.2:** regenerate `_BLOCKERS.toml` and update N.5 in PLAN.md to use the canonical `[[blockers]]` / `node` / `blocked_by[]` schema:
```toml
[[blockers]]
node = "1.2.2"
blocked_by = ["1.2.1"]
reason = "same-package compile unit: internal/service/artifact"
```

Note QA Proof § 1.6 marked this axis as "Aligned ✓" — that check confirmed the PLAN-vs-TOML serialization edge agrees, but did NOT check the TOML schema against WORKFLOW.md canonical form. The two reviews are complementary; this falsification finding extends the proof.

## 1.4 file:line off-by-one drift (REFUTED as defect, recorded as note)

Planner cites:
- `buildRepoOverviewQuery internal/cli/mcp_queries.go:408` — actual `func` declaration line 409 (docstring 408). Acceptable.
- `indentForNestedField internal/cli/mcp_queries.go:686` — actual `func` declaration line 687 (docstring 686). Acceptable.
- `buildRepoListProjectFallbackQuery internal/cli/mcp_queries.go:398` — actual `func` declaration line 399 (docstring 398). Acceptable.
- `buildRepoListMetadataQuery internal/cli/mcp_queries.go:371` — exact match. Good.

The planner appears to be citing docstring start lines consistently. This is fine, but a future builder reading `:408` and jumping to that line lands on a `//`-comment and may flinch. Non-blocking. Suggest the planner cite the `func` declaration line as the convention for source anchors in subsequent plans (matches Hylla's `definition_snapshot_*` semantics).

## 1.5 CONFIRMED counterexample — Droplet 1.2.1 overview cluster has 3 unported transitive deps

**Claim under attack:** Droplet 1.2.1 §3 lists `normalizeRepoOverviewPayload` as the only normalizer. RiskNotes line 52-53 hedges that "builder must read the full function body" — this is a deferral, not an enumeration.

**Counterexample reproduction:**

1. **`normalizeRepoOverviewPayloadMap`** — `hylla_refs_find` outbound on `normalizeRepoOverviewPayload` returns this single dep. Inbound on `normalizeRepoOverviewPayloadMap` confirms `normalizeRepoOverviewPayload` is its only caller. Artifact-private. Must port.
2. **`normalizeRepoOverviewMetadataRows`** — `hylla_refs_find` outbound on `normalizeRepoOverviewPayloadMap` returns this. Inbound on `normalizeRepoOverviewMetadataRows` confirms `normalizeRepoOverviewPayloadMap` is its only caller. Artifact-private. Must port.
3. **`decodeStoredLLMCostSummary`** — outbound on `normalizeRepoOverviewMetadataRows` reaches this (also reached from `normalizeRepoMetadataItem` and `decodeRepoListMetadata` per 1.2 item 4). Shared across 1.2.1 + 1.2.2.

After port, the chain `NormalizeOverviewPayload` → `normalizeRepoOverviewPayloadMap` → `normalizeRepoOverviewMetadataRows` → `decodeStoredLLMCostSummary` must land entirely inside `internal/service/artifact/`. If `decodeStoredLLMCostSummary` lands first in 1.2.2 (`metadata.go`) and 1.2.1 (`overview.go`) needs it, the cross-droplet dep is intra-package access (same-package private symbol is fine) — but the planner must declare which droplet owns the file containing the helper. Without that declaration, two builders racing same-package compilation will both author it.

**Required fix:** Enumerate items 1–3 in Droplet 1.2.1 Description. Add a Notes § entry declaring shared-helper landing (e.g. *"`decodeStoredLLMCostSummary` lands in `internal/service/artifact/overview.go` (1.2.1) since 1.2.1 sequences first; 1.2.2 references it as a package-private symbol."*).

This finding parallels QA Proof § 2.2 — independent reproduction confirms.

## 1.6 `repoListItem` field-list hint is misleading (matches QA Proof § 2.5)

Droplet 1.2.2 § 5 lists three fields (`ArtifactRef`, `Branch`, `Source`) plus a hedge "and any other fields confirmed by reading the struct." Live `repoListItem` has 21 fields including `*core.LLMCostSummary` pointer. The half-listed form risks an incomplete port. Independent confirmation via `hylla_node_full` on `internal/cli/repoListItem` (`content` field returns the full struct definition).

**Required fix:** Either enumerate all 21 fields (preferred for reproducibility) or drop the field-list hint entirely and require builder to port the struct from Hylla `content` verbatim.

## 1.7 Hylla Feedback section not present in PLAN.md (UNKNOWN — spawn-prompt artifact drift)

The spawn prompt for this falsification round stated the planner recorded "3 Hylla Feedback items (multi-symbol query noise, `detail_mode=summary` content payload, `callers` test-inclusion)." A `## Hylla Feedback` section is **not** present in `PLAN.md`. The drop directory's `BUILDER_WORKLOG.md` and `CLOSEOUT.md` are empty stubs at Round 1, so the feedback is not there either.

Per the Agent Spawn Contract in `workflow/drops/WORKFLOW.md`, `## Hylla Feedback` belongs in the durable QA / builder MD that was produced by the agent encountering the friction. Since the planner is the one who hit the friction (per the spawn prompt), the canonical place would be either (a) at the end of PLAN.md, (b) in a planner-side worklog, or (c) inline in the QA review where the agent surfaces it. The current absence means the feedback either (i) was never recorded, (ii) lives in the orchestrator's session transcript only, or (iii) is in an unrelated file the falsification reviewer did not search.

**Routed to orchestrator:** confirm whether the planner emitted Hylla Feedback and, if so, where. If yes, sanity-check the 3 items meet the rebuild-MCP-friction-only bar (per `feedback_hylla_feedback_rebuild_only.md`). If no, the spawn-prompt assertion was inaccurate and the orchestrator may want to amend prompt templates.

This is **not** a plan-content defect on its own — but it is a gate-process artifact gap.

## 1.8 Decomposition sanity (REFUTED — minor sizing under-estimate noted)

- Cut B (per-cluster) is reasonable.
- Two droplets within the 1-4 code-block / 200-LOC rule.
- Sizing claim: 1.2.1 ~120 LOC, 1.2.2 ~140 LOC. Once findings 1.2 + 1.5 transitive ports are added, 1.2.2 likely grows to ~190-210 LOC and 1.2.1 to ~150-170 LOC. Both still atomic but the 200 LOC soft ceiling on 1.2.2 is tighter than the plan claims. Non-blocking; planner can re-size in Round 2 or note the revised estimate.

## 2. Counterexamples

### 2.1 CONFIRMED counterexamples (block plan)

- **2.1.1 — Droplet 1.2.2 unported transitive deps:** `decodeRepoListMetadata`, `repoListMetadataRow`, `artifactBranchKey`, `decodeStoredLLMCostSummary`, `repoMetadataItem`. (Detail in finding 1.2.)
- **2.1.2 — `NormalizeMetadataItem` signature wrong:** spec says `(map[string]any, error)`, live function returns `(repoMetadataItem, error)`. (Detail in 1.2c.)
- **2.1.3 — `_BLOCKERS.toml` schema deviates from WORKFLOW.md canonical:** `[[blocker]]` + `from` / `to` scalar instead of `[[blockers]]` + `node` / `blocked_by[]`. (Detail in 1.3.)
- **2.1.4 — Droplet 1.2.1 unported transitive deps:** `normalizeRepoOverviewPayloadMap`, `normalizeRepoOverviewMetadataRows`, `decodeStoredLLMCostSummary`. (Detail in 1.5.)
- **2.1.5 — `repoListItem` field-list incomplete:** 3 fields named, 21 fields actual. (Detail in 1.6.)

### 2.2 REFUTED attack axes (plan defensible)

- Same-package serialization, acyclicity, sibling boundary with 1.1, `indentForNestedField` single-caller, `activeSnapshotForMetadata` ownership, scope/normalize import correctness, coverage / test-naming / mage-target hygiene, pure-additive invariant, Specify-block format coverage.

### 2.3 UNKNOWNS (routed to orchestrator)

- Planner-emitted Hylla Feedback location (per 1.7). Confirm or amend spawn-prompt template.

## 3. Summary

**Verdict:** **FAIL — Round 1.**

Five blocking counterexamples landed. Three (1.2.1, 1.2.2, 1.2.4 in §2.1) are L2-walk-obligation defects — the planner's N.7.j re-walk missed transitive deps in both droplets. One (1.2.2 in §2.1) is a signature contradiction with live source. One (1.2.3 in §2.1) is a WORKFLOW.md schema-conformance defect that QA Proof did not flag.

All five are addressable by:
1. A focused L2 re-walk on three `mcp_tools.go` anchor symbols (`normalizeRepoOverviewPayload`, `normalizeRepoMetadataItem`, `queryRepoMetadataRows`) — one `hylla_node_full` per symbol gives the full transitive chain. Surfaces the missing port list.
2. Reading the live `normalizeRepoMetadataItem` return type and replacing the plan's `map[string]any` with a ported `ArtifactMetadataItem` struct.
3. Rewriting `_BLOCKERS.toml` and N.5 in PLAN.md to the canonical `[[blockers]]` / `node` / `blocked_by[]` schema.
4. Enumerating all 21 fields of `repoListItem` (or instructing builder to port from Hylla `content` verbatim).
5. Declaring shared-helper landing for `decodeStoredLLMCostSummary` in a Notes § entry.

Recommend: route back to planner (Phase 3 cleanup) with this FALSIFICATION + the proof sibling output. No spawn of build droplets until Round 2 plan-QA closes green.

## Hylla Feedback

- **Multi-symbol keyword query returned all named symbols plus useful near-neighbors.** A single `hylla_search_keyword` over `"repoListMetadataRow repoMetadataItem normalizeRepoOverviewPayloadMap"` returned all three plus `normalizeRepoMetadataItem`, `decodeRepoListMetadata`, `renderArtifactHistoryDetail`. The near-neighbor surfacing was load-bearing for this review — it pre-loaded several of the missing transitive deps before the explicit `hylla_refs_find` walks. Rebuild MCP should preserve this behavior.
- **`hylla_refs_find` inbound/outbound covered every transitive walk this review needed.** No fallback to `Grep`/`Read` for Go semantic queries.
- **One small friction.** `hylla_node_full` on a function returns the entire `content` (full source body) and the entire `external_docs` for every stdlib symbol referenced. For a 30-LOC `decodeRepoListMetadata` the response carried ~6 KB of `external_docs` (full Godoc for `json.Unmarshal`, `fmt.Errorf`, `strings.TrimSpace`) — useful occasionally but mostly noise when the question is "what does this function depend on?". A `detail_mode=concise` (drop `external_docs` / drop `dependency_relations_*` JSON-string blobs) would cut payload by ~80% for the common "just give me callers + content" query shape. Tracked as a rebuild-MCP ergonomic-friction request.
- **Read fallback for non-Go files only.** Used `Read` for PLAN.md / WORKFLOW.md / `_BLOCKERS.toml` (markdown, TOML — out of Hylla scope) and `Bash` was sandbox-denied so all source reads went through `Read` rather than `grep`. Non-defect; expected.

## TL;DR

- T1: Seventeen attack axes attempted; twelve REFUTED, five CONFIRMED counterexamples landed, one UNKNOWN routed.
- T2: Five CONFIRMED counterexamples block — 3 unported transitive-dep clusters (1.2.1 overview, 1.2.2 metadata, 1.2.2 list), 1 signature contradiction (`NormalizeMetadataItem` return type), 1 schema deviation (`_BLOCKERS.toml` not matching WORKFLOW.md canonical).
- T3: FAIL Round 1; revise via L2 re-walk on three `mcp_tools.go` anchors + signature fix + TOML rewrite; spawn Round 2 plan-QA before Phase 4.
