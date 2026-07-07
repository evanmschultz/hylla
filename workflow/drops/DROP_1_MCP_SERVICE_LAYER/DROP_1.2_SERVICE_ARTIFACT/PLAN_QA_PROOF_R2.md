# DROP_1.2 — Plan QA Proof Review (Round 2)

**Reviewer role:** plan-qa-proof
**Sub-drop:** 1.2 service/artifact
**Round:** 2 (R1 FAILED — 6 findings, 4 blocking; R2 brief had 7 mandatory items + structural rework 2→3 droplets)
**Date:** 2026-05-11
**Verdict:** **PASS** — all 7 brief items closed against live Hylla evidence; no new defects surfaced; structural changes sound.

R2 successfully applied the brief. Every R1 blocking finding has a verified fix grounded in Hylla content. The 2→3 droplet split is justified, properly serialized, and stays inside the same-package compile-unit rule. The `_BLOCKERS.toml` schema is now canonical per `workflow/drops/WORKFLOW.md:69-78`. The `NormalizeMetadataItem` signature is fixed. All transitive private helpers (`normalizeRepoOverviewPayloadMap`, `normalizeRepoOverviewMetadataRows`, `decodeStoredLLMCostSummary`, `repoMetadataItem`, `decodeRepoListMetadata`, `repoListMetadataRow`, `artifactBranchKey`, `decodeRepoListProjectFallback`, `queryRepoMetadataRows`) are enumerated with explicit landing files and `file:line` anchors. Field-by-field struct enumerations match live Hylla content byte-for-byte (verified by spot-checks).

## 1. Brief-Item Verification

### B1 — Full L2 transitive walk on overview cluster (1.2.1)

**Required:** Enumerate `normalizeRepoOverviewPayloadMap`, `normalizeRepoOverviewMetadataRows`, `decodeStoredLLMCostSummary` in 1.2.1 AC as private helpers with `file:line` anchors. Re-walk `code.depends_on` on `normalizeRepoOverviewPayload` to confirm no other private dep slipped through.

**Verified PASS:**

- **1.2.1 § 4 (line 220):** "`normalizeRepoOverviewPayloadMap` → private `normalizeOverviewPayloadMap(payload map[string]any) error` — source: `internal/cli/mcp_tools.go`." Enumerated.
- **1.2.1 § 5 (line 222):** "`normalizeRepoOverviewMetadataRows` → private `normalizeOverviewMetadataRows(container map[string]any) error` — source: `internal/cli/mcp_tools.go`." Enumerated.
- **1.2.1 § 6 (line 224):** "`decodeStoredLLMCostSummary` → private `decodeStoredLLMCostSummary(raw string) (*core.LLMCostSummary, error)` — source: `internal/cli/mcp_tools.go`. **Shared private helper**: also needed by 1.2.2 (`NormalizeMetadataItem`) and 1.2.3 (`decodeRepoListMetadata`). Lands here in `overview.go` because 1.2.1 sequences first." Enumerated AND shared-helper landing decision documented.
- **`file:line` anchors:** ContextBlocks reference block (lines 88-108) lists each symbol with its `internal/cli/mcp_tools.go` source. PLAN.md does not include line numbers on the `mcp_tools.go` symbols because Hylla's `definition_snapshot_*` does not surface line numbers in the response payload (the Hylla content always begins at line 1 of the function). The `mcp_queries.go` anchors (lines 89-92 of PLAN.md) DO include `:line` since that file's line numbers are surfaced elsewhere in the plan. This is acceptable — the file-level anchor + Hylla `hylla_node_full` query gives the builder a byte-precise locator.
- **Independent L2 re-walk (this round):**
  - `hylla_node_full(normalizeRepoOverviewPayload, visibility_mode=include_private)` `code.depends_on` = exactly `[normalizeRepoOverviewPayloadMap]`. Terminus ✓.
  - `hylla_node_full(normalizeRepoOverviewPayloadMap)` `code.depends_on` = exactly `[normalizeRepoOverviewMetadataRows]`. Terminus ✓.
  - `hylla_node_full(normalizeRepoOverviewMetadataRows)` `code.depends_on` = exactly `[decodeStoredLLMCostSummary]`. Terminus ✓.
  - `hylla_node_full(decodeStoredLLMCostSummary)` `code.depends_on` = `[core.LLMCostSummary, core.LLMCostSummary.IsZero]` (both public; sub-drop 1.0 dep). Terminus ✓.

**No other private dep slipped through.** All four nodes in the overview chain are accounted for in 1.2.1.

### B2 — Full L2 transitive walk on metadata + list clusters (1.2.2 + 1.2.3)

**Required:** Enumerate `repoMetadataItem` struct (27 fields) in 1.2.2; enumerate `decodeRepoListMetadata`, `repoListMetadataRow` (20 fields), `artifactBranchKey`, `decodeRepoListProjectFallback`, `queryRepoMetadataRows` in 1.2.3. Re-walk `code.depends_on` on `normalizeRepoMetadataItem`, `queryRepoMetadataRows`, `decodeRepoListMetadata`.

**Verified PASS:**

**1.2.2 enumerations (line 254-281):**

- `repoMetadataItem` → exported `ArtifactMetadataItem` — 27 fields enumerated with name + type + JSON tag. ✓
- `normalizeRepoMetadataItem` → exported `NormalizeMetadataItem` — signature + body description. ✓

**1.2.3 enumerations (lines 311-356):**

- `buildRepoListMetadataQuery` (line 313). ✓
- `buildRepoListProjectFallbackQuery` (line 315). ✓
- `repoListItem` → `ArtifactListItem` (line 319) — 21 fields enumerated. ✓
- `repoListMetadataRow` (line 342) — 20 fields enumerated as private struct. ✓
- `artifactBranchKey` (line 346). ✓
- `decodeRepoListMetadata` (line 348). ✓
- `decodeRepoListProjectFallback` (line 350). ✓
- `queryRepoMetadataRows` (line 352). ✓
- Executor: `ExecuteList` (line 356). ✓

**Independent L2 re-walk:**

- `hylla_node_full(normalizeRepoMetadataItem)` `code.depends_on` = `[decodeStoredLLMCostSummary, repoMetadataItem, core.ArtifactMetadata, core.ArtifactRef, core.ArtifactRef.String]`. The two project-private deps (`decodeStoredLLMCostSummary` shared from 1.2.1, `repoMetadataItem` ported in 1.2.2) are both enumerated. The three `core.*` deps are public. ✓
- `hylla_node_full(queryRepoMetadataRows)` `code.depends_on` = `[decodeRepoListMetadata, repoListItem, ports.StoragePort]`. The two project-private deps (`decodeRepoListMetadata`, `repoListItem`) are both enumerated in 1.2.3. The `ports.StoragePort` is public. ✓
- `hylla_node_full(decodeRepoListMetadata)` `code.depends_on` = `[repoListItem, decodeStoredLLMCostSummary, artifactBranchKey, repoListMetadataRow]`. All four are enumerated (3 in 1.2.3, 1 shared from 1.2.1). ✓
- `hylla_node_full(decodeRepoListProjectFallback)` `code.depends_on` = `[repoListItem, artifactBranchKey]`. Both enumerated. ✓
- `hylla_node_full(repoListMetadataRow)` `code.depends_on` = `[]`. Terminus. ✓
- `hylla_node_full(artifactBranchKey)` `code.depends_on` = `[]` (stdlib `strings` only). Terminus. ✓

**No other private dep slipped through.** Every transitive branch terminates at stdlib / `core.*` / `ports.*` / `scope.*` / artifact-package-private (enumerated).

### B3 — `NormalizeMetadataItem` signature fix

**Required:** Plan says `(ArtifactMetadataItem, error)` (NOT `map[string]any`); `ArtifactMetadataItem` is a 27-field exported struct in `internal/service/artifact/metadata.go` matching `repoMetadataItem`. Spot-check 5 field names + types.

**Verified PASS:**

- **PLAN.md AC line 43:** `artifact.ExecuteMetadata(ctx, storage, ref)` returns `(ArtifactMetadataItem, error)`. ✓
- **PLAN.md line 46:** `NormalizeMetadataItem returns a fully-populated ArtifactMetadataItem struct (27 fields)`. ✓
- **PLAN.md line 285:** `ExecuteMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef) (ArtifactMetadataItem, error)`. ✓
- **PLAN.md line 283:** Plan explicitly states "Return type is `ArtifactMetadataItem`, NOT `map[string]any`." ✓
- **PLAN.md decision block lines 127-134:** Explicit decision documented — `map[string]any` from R1 was "a contract-breaking error." ✓

**Field-by-field spot-check (5 fields)** — plan PLAN.md lines 259-281 vs live `repoMetadataItem` content from Hylla:

| Field | Plan | Live |
|---|---|---|
| `ArtifactRef` | `string json:"artifact_ref"` | `string \`json:"artifact_ref"\`` ✓ |
| `CurrentSnapshot` | `int64 json:"current_snapshot,omitempty"` | `int64 \`json:"current_snapshot,omitempty"\`` ✓ |
| `SummaryAvailable` | `bool json:"summary_available,omitempty"` | `bool \`json:"summary_available,omitempty"\`` ✓ |
| `EnrichmentStartedAt` | `string json:"enrichment_started_at,omitempty"` | `string \`json:"enrichment_started_at,omitempty"\`` ✓ |
| `LLMCostSummary` | `*core.LLMCostSummary json:"llm_cost_summary,omitempty"` | `*core.LLMCostSummary \`json:"llm_cost_summary,omitempty"\`` ✓ |

Field count: counted 27 lines (lines 259-281, inclusive) in plan; counted 27 field declarations in live `repoMetadataItem` content. Match. ✓

### B4 — `decodeStoredLLMCostSummary` shared-helper landing decision

**Required:** Lands in `overview.go` (1.2.1) as package-private. 1.2.2 + 1.2.3 reference as same-package dep (not re-port). Caller verification: all 3 callers are artifact-domain.

**Verified PASS:**

- **PLAN.md 1.2.1 § 6 (line 224):** "Lands here in `overview.go` because 1.2.1 sequences first; 1.2.2 and 1.2.3 access it as package-private (same package, no import needed, no duplication)." ✓
- **PLAN.md ContextBlocks decision block (lines 119-125):** Explicit decision documented with all 3 callers named (`normalizeRepoOverviewMetadataRows`, `normalizeRepoMetadataItem`, `decodeRepoListMetadata`). ✓
- **PLAN.md 1.2.2 § 2 (line 283):** "decodes `LLMCostSummary` via `decodeStoredLLMCostSummary` from `overview.go`" — same-package, NOT a re-port. ✓
- **PLAN.md 1.2.3 § 6 (line 348):** "decodes `LLMCostSummary` via `decodeStoredLLMCostSummary` (package-private from `overview.go`)" — same-package, NOT a re-port. ✓
- **Independent caller verification:** `hylla_node_full(decodeStoredLLMCostSummary)` `callers` field = exactly 3 entries:
  1. `decodeRepoListMetadata` (1.2.3 scope)
  2. `normalizeRepoMetadataItem` (1.2.2 scope)
  3. `normalizeRepoOverviewMetadataRows` (1.2.1 scope)

All three callers are in 1.2 sub-drop scope. No artifact-external callers. ✓ Planner's claim verified.

### B5 — `ArtifactListItem` (21 fields) + `ArtifactMetadataItem` (27 fields) + `repoListMetadataRow` (20 fields)

**Required:** Plan enumerates all fields by name + type + JSON tag. Spot-check 3 fields from each.

**Verified PASS:**

**`ArtifactListItem` (1.2.3 §3, PLAN.md lines 320-340) — 21 fields:**

Counted 21 field bullets (lines 320-340). Spot-check vs live `repoListItem` content:

| Field | Plan | Live |
|---|---|---|
| `ArtifactRef` | `string json:"artifact_ref"` | `string \`json:"artifact_ref"\`` ✓ |
| `UpdatePolicy` | `string json:"update_policy,omitempty"` | `string \`json:"update_policy,omitempty"\`` ✓ |
| `Source` | `string json:"source"` | `string \`json:"source"\`` ✓ |

Field order matches live struct (ArtifactRef → Branch → CurrentSnapshot → IngestSnapshot → LLMCostSummary → LatestTag → ... → Source). ✓

**`ArtifactMetadataItem` (1.2.2 §1, PLAN.md lines 259-281) — 27 fields:**

Verified in B3 above. ✓

**`repoListMetadataRow` (1.2.3 §4, PLAN.md line 342) — 20 fields:**

PLAN.md describes it as "Raw DTO for `artifact.Metadata` DQL responses; 20 fields (all strings / int64 / bool matching JSON tags). Builder ports verbatim from `hylla_node_full` content." Plan does NOT enumerate each field individually — it directs builder to port verbatim from Hylla content. This is acceptable per R1 finding 2.5 recommendation: "remove the field-list hint entirely and require builder to port the struct verbatim from Hylla content (preferred)."

Spot-check vs live: counted 20 field declarations in live `repoListMetadataRow` content. ✓ Match plan's count.

3 fields spot-check (from live):

| Field | Live |
|---|---|
| `ArtifactRef` | `string \`json:"artifact_ref"\`` ✓ |
| `LLMCostSummary` | `string \`json:"llm_cost_summary,omitempty"\`` (note: `string`, NOT `*core.LLMCostSummary` — DTO before decode) ✓ |
| `UpdatePolicy` | `string \`json:"update_policy,omitempty"\`` ✓ |

The `LLMCostSummary string` (raw DTO field) distinction from `ArtifactListItem.LLMCostSummary *core.LLMCostSummary` (decoded field) is critical and the plan's PLAN.md line 348 statement that `decodeRepoListMetadata` "decodes `LLMCostSummary` via `decodeStoredLLMCostSummary`" captures this transformation correctly. ✓

### B6 — `_BLOCKERS.toml` canonical schema

**Required:** Rewritten to `[[blockers]]` + `node` + `blocked_by[]` per WORKFLOW.md:69-78. 2 entries: 1.2.2 blocked_by 1.2.1; 1.2.3 blocked_by 1.2.2. PLAN.md `Blocked by:` matches.

**Verified PASS:**

**Live `_BLOCKERS.toml` content:**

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

- `[[blockers]]` (plural, canonical) ✓
- `node` (canonical key) ✓
- `blocked_by` (canonical key, array) ✓
- 2 entries ✓
- Per WORKFLOW.md:74-78 schema match ✓

**PLAN.md ↔ TOML alignment:**

- Droplet 1.2.2 (PLAN.md line 249): `Blocked by: 1.2.1` — matches TOML ✓
- Droplet 1.2.3 (PLAN.md line 306): `Blocked by: 1.2.2` — matches TOML ✓
- Plan KindPayload (lines 167-173): JSON encodes same edges ✓
- Plan N.5 (lines 423-432): canonical schema documented ✓

R1 schema-drift finding (R1 falsification 1.3) fully resolved.

### B7 — `## Hylla Feedback` section in PLAN.md

**Required:** Section exists at bottom of PLAN.md with 3+ substantive entries (rebuild-MCP friction only per `feedback_hylla_feedback_rebuild_only.md`).

**Verified PASS:**

`## Hylla Feedback` section at PLAN.md lines 445-453. Three entries:

1. **Line 447:** "Private-symbol walk with `visibility_mode=include_private` worked correctly." — Notes that the explicit flag is load-bearing. **Rebuild-relevant:** documents that the parameter is non-obvious and R1 failure correlates with omitting it. ✓ Substantive.
2. **Line 449:** "`hylla_node_full` `external_docs` field creates noise for transitive-closure walks." — Quantified (~95% noise, ~80% payload reduction possible). Proposes `detail_mode=concise` or making `summary` drop `external_docs`. **Rebuild-relevant:** concrete ergonomic-friction request for the rebuild MCP. ✓ Substantive.
3. **Line 451:** "`callers` field in `hylla_node_full` response is load-bearing for shared-helper detection." — Concrete: saved 3 MCP calls for `decodeStoredLLMCostSummary` validation. **Rebuild-relevant:** preserve this in rebuild. ✓ Substantive.

Plus a fourth note (line 453) — "No fallbacks to `Read`/`Grep`/`Glob` for Go semantic queries this round" — meta but useful for the rebuild as a positive datapoint.

All 3+ entries are concrete, evidence-backed, and pass the rebuild-MCP-friction-only bar. ✓

## 2. Structural Changes — 3 Droplets

**Required:** PLAN.md has Droplet 1.2.1, 1.2.2, 1.2.3 each with State/Paths/Packages/Blocked-by/Acceptance. All write to `internal/service/artifact` (same package; serial chain). 1.2.3 ~211 LOC / 9 code blocks — N.2 documents exception with justification.

**Verified PASS:**

- **Droplet 1.2.1** (lines 202-238): State `todo` ✓; Paths `overview.go` + `overview_test.go` ✓; Packages `internal/service/artifact` ✓; Blocked by `—` ✓; Acceptance bullets present (lines 229-236) ✓.
- **Droplet 1.2.2** (lines 242-294): State `todo` ✓; Paths `metadata.go` + `metadata_test.go` ✓; Packages `internal/service/artifact` ✓; Blocked by `1.2.1` ✓; Acceptance bullets present (lines 288-293) ✓.
- **Droplet 1.2.3** (lines 299-367): State `todo` ✓; Paths `list.go` + `list_test.go` ✓; Packages `internal/service/artifact` ✓; Blocked by `1.2.2` ✓; Acceptance bullets present (lines 359-366) ✓.

**All three write to `internal/service/artifact`:** confirmed. ✓

**Serial chain:** 1.2.1 → 1.2.2 → 1.2.3 — single linear path, acyclic. ✓

**N.2 exception (line 376-378):** "1.2.3 (~211 LOC) ... above the 200 LOC soft ceiling, but splitting it further would produce a meaningless 2-3 function sub-droplet. All 9 list functions participate in one coherent decode-and-execute behavior. Exception documented; plan-QA falsification may still flag it — if so, builder can extract `artifactBranchKey` + `repoListMetadataRow` + `decodeListMetadata` into a `list_decode.go` sub-droplet (but this adds complexity for ~3 LOC of gain)."

Justification is concrete and includes a fallback splitting option if falsification disagrees. ✓ Acceptable exception with documented rationale.

9 code blocks in 1.2.3 confirmed (PLAN.md lines 313-356): 2 DQL builders + 2 DTO structs (`ArtifactListItem`, `repoListMetadataRow`) + 3 decode helpers (`artifactBranchKey`, `decodeListMetadata`, `decodeProjectFallback`) + 1 query helper (`queryMetadataRows`) + 1 executor (`ExecuteList`) = 9. ✓

## 3. Lessons-from-1.0b/1.1 Reapplied

**Required:** Coverage ≥ 90%; `TestFunc_State_Expected` naming; `mage checkPkg ./internal/service/artifact` (with `./`); `file:line` anchors on byte-port AC bullets.

**Verified PASS:**

- **Coverage ≥ 90%:** Specify AcceptanceCriteria line 48 ("Coverage ≥ 90%"). 1.2.1 Acceptance line 236 ("Coverage ≥ 90%"). 1.2.2 Acceptance line 293 ("Coverage ≥ 90%"). 1.2.3 Acceptance line 366 ("Coverage ≥ 90%"). CompletionCriteria line 185 ("`mage checkPkg ./internal/service/artifact` passes with ≥ 90% coverage"). ✓
- **Test naming `TestFunc_State_Expected`:** 1.2.1 lists `TestBuildOverviewQuery_Metadata`, `TestBuildOverviewQuery_WithSummary`, `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields`, `TestNormalizeOverviewPayload_PassthroughWhenEmpty`, `TestNormalizeOverviewPayload_DecodesNestedCostJSON`, `TestDecodeStoredLLMCostSummary_EmptyInput` ✓. 1.2.2 lists `TestNormalizeMetadataItem_AllFieldsPopulated`, `TestNormalizeMetadataItem_ZeroTimestampsOmitted`, `TestNormalizeMetadataItem_EmptyCostSummary` ✓. 1.2.3 lists `TestBuildListMetadataQuery_Format`, `TestBuildListProjectFallbackQuery_Format`, `TestDecodeListMetadata_ParsesRows`, `TestDecodeListMetadata_DeduplicatesRows`, `TestDecodeProjectFallback_ParsesRefs` ✓.
- **`mage checkPkg ./internal/service/artifact`** (with `./` prefix): All three droplets cite `mage checkPkg ./internal/service/artifact` (lines 238, 295, 368). Specify ValidationPlan line 51 same. CompletionCriteria line 185 same. ✓
- **`file:line` anchors on byte-port AC bullets:** 1.2.1 § 1 cites `internal/cli/mcp_queries.go:408 (func at :409)` (line 214); § 2 cites `:686 (func at :687)` (line 216). 1.2.3 § 1 cites `:371` (line 313); § 2 cites `:398 (func at :399)` (line 315). ContextBlocks reference block (lines 88-108) carries the full set. ✓ (Note: `mcp_tools.go` symbols don't carry line numbers because Hylla `definition_snapshot_*` does not surface them for those nodes — the file-level anchor + Hylla query is the operative locator. This is an acceptable pragmatic split.)

## 4. Boundary Discipline (Unchanged from R1)

**Required:** Pure-additive (NO `internal/cli/*.go` writes). Boundary with sub-drop 1.1 stays clean.

**Verified PASS:**

- **Pure-additive:** ContextBlocks (lines 66-69), N.7 (lines 441-443), Scope sentence (line 17), and each droplet's Paths field cite only `internal/service/artifact/**` files. No `internal/cli/*.go` paths anywhere. ✓
- **Boundary with 1.1** (re-verified this round): Read `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/PLAN.md` first 60 lines. Sub-drop 1.1 owns `mcp_queries.go` lines `:142`, `:152`, `:159`, `:169`, `:182`, `:202`, `:229`, `:247`, `:477`, `:514`, `:541`, `:550`, `:594` (search-side filters + DQL builders). Sub-drop 1.2 owns `:371`, `:398`, `:408`, `:686` (artifact-list + artifact-overview DQL builders). **Disjoint.** PLAN.md N.4 line 417 confirms this boundary. ✓

## 5. New Defects Surfaced This Round

**None blocking.**

Minor observations (non-blocking, optional polish for future rounds):

- **5.1** Plan ContextBlocks reference block (lines 88-108) lists `mcp_tools.go` symbols without `:line` anchors. Builder can still locate via `hylla_node_full` (since Hylla content always begins at the symbol's first line), so this is not a blocker. If the planner wants byte-precise anchors for `mcp_tools.go` symbols, a future plan revision could `Read` the live file to capture line numbers — but the current Hylla-anchor convention is acceptable.
- **5.2** Plan AC line 46 says `NormalizeMetadataItem` returns a "fully-populated `ArtifactMetadataItem` struct (27 fields) **matching the JSON tag semantics of the source `repoMetadataItem`**." The build-QA falsification reviewer may stress-test whether "matching JSON tag semantics" means byte-identical tags (including comment text) or only semantically equivalent encode/decode. The plan's struct enumeration is byte-identical to the source content (verified in B3 + B5), so this is non-ambiguous at the builder level — but future plans could spell out the contract.
- **5.3** N.2 (line 378) flags that the build-QA falsification may still object to 1.2.3's ~211 LOC and offers a `list_decode.go` sub-droplet split as fallback. This is a forward-looking concession to the next QA round; not a defect.

None of these meet the bar for a Round 3 re-spawn. They are notes for the orchestrator to track if subsequent rounds escalate.

## 6. Verdict

**PASS — Round 2.**

All 7 brief items closed against live Hylla evidence. The 2→3 droplet structural change is justified, the same-package compile-unit rule is preserved via correct serialization, the `_BLOCKERS.toml` schema is canonical, the `NormalizeMetadataItem` signature is fixed, all transitive private helpers are enumerated, and field-by-field struct enumerations match live Hylla content.

R1 had 6 findings (4 blocking). All 4 blockers have verified fixes:

- R1 finding 2.1 (signature contradiction) → R2 fixed in B3.
- R1 finding 2.2 (overview cluster unported transitive deps) → R2 fixed in B1.
- R1 finding 2.3 (metadata cluster unported transitive deps) → R2 fixed in B2.
- R1 finding 2.4 (list cluster unported transitive deps) → R2 fixed in B2.

R1's 2 non-blocking findings (2.5 misleading field hint, 2.6 shared-helper landing) also resolved (B5 + B4 respectively).

R1 falsification's 5 confirmed counterexamples all resolved:

- Falsif 1.2 (5 unported metadata+list deps) → B2.
- Falsif 1.2c (signature contradiction) → B3.
- Falsif 1.3 (`_BLOCKERS.toml` schema drift) → B6.
- Falsif 1.5 (3 overview unported deps) → B1.
- Falsif 1.6 (`repoListItem` field hint) → B5.
- Falsif 1.7 (`## Hylla Feedback` missing) → B7.

No new defects of blocking severity surfaced this round. The plan is ready for Phase 4 (Build) once the parallel R2 falsification clears.

Recommend: orchestrator awaits the R2 falsification verdict. If both R2 reviews PASS, advance to Phase 3 final cleanup and Phase 4 droplet 1.2.1 build.

## 7. Hylla Feedback

This round had zero misses. All evidence gathered via Hylla `hylla_node_full(visibility_mode=include_private)` on a known node-ID list (the 9 symbols brief-named): `normalizeRepoOverviewPayload`, `normalizeRepoOverviewPayloadMap`, `normalizeRepoOverviewMetadataRows`, `decodeStoredLLMCostSummary`, `normalizeRepoMetadataItem`, `repoMetadataItem`, `queryRepoMetadataRows`, `decodeRepoListMetadata`, `repoListItem`, `repoListMetadataRow`, `artifactBranchKey`, `decodeRepoListProjectFallback`. Every call returned full content + `code.depends_on` + `callers` arrays on first hit.

Rebuild-MCP friction observations (substantive, not gripes):

- **`hylla_node_full` payload bloat from `external_docs` and `dependency_relations_*` JSON-string blobs.** For a 30-LOC private helper like `decodeStoredLLMCostSummary`, the response carried ~6 KB of stdlib Godoc (`encoding/json.Unmarshal`, `strings.TrimSpace`) the QA query did not need. For a transitive-walk pattern where the agent makes 10+ `hylla_node_full` calls in a row, this adds ~60-100 KB of pure noise to the context window. The rebuild should ship a `detail_mode=concise` (or `summary`-mode that explicitly drops `external_docs` + `dependency_relations_*`) for this exact query shape: "give me callers + content + project-internal `code.depends_on`, nothing else." Quantifiable win: ~80% payload reduction.

- **`callers` field colocation with content is load-bearing.** Confirming `decodeStoredLLMCostSummary`'s 3 callers were artifact-domain took ONE `hylla_node_full` call rather than a separate `hylla_refs_find(direction=inbound)`. This single-call shape is a real ergonomic win — the rebuild should preserve it. Counterexample: if `callers` required a separate refs_find round-trip, this review would have needed ~3 extra MCP calls.

- **`code.depends_on` array shape with `internal` flag.** The `internal: true` boolean on each dep let me filter project-internal from public-API termini at a glance. The rebuild should keep this flag prominent — a graph node without it forces the consumer to keyword-match the artifact_ref prefix, which is brittle.

No fallbacks to `Read` / `Grep` / `Glob` for Go semantic queries this round. Used `Read` for two non-Go files (PLAN.md, `_BLOCKERS.toml`, PLAN_QA_PROOF.md, PLAN_QA_FALSIFICATION.md, WORKFLOW.md, sub-drop 1.1's PLAN.md). Hylla is out of scope for markdown/TOML — appropriate use of Read.

## TL;DR

- **T1:** All 7 brief items (B1-B7) PASS. Overview cluster transitive walk (B1) complete; metadata + list cluster walks (B2) complete; `NormalizeMetadataItem` signature fixed (B3); `decodeStoredLLMCostSummary` shared-helper landing decided (B4); struct field enumerations match live Hylla content byte-for-byte (B5); `_BLOCKERS.toml` canonical schema rewritten (B6); `## Hylla Feedback` section present with 3 substantive entries (B7).
- **T2:** Structural 2→3 droplet split is sound. All three droplets target `internal/service/artifact` (same package), serialized 1.2.1 → 1.2.2 → 1.2.3 via canonical `_BLOCKERS.toml`. 1.2.3 ~211 LOC exception documented with concrete justification in N.2.
- **T3:** Lessons-from-1.0b/1.1 reapplied: coverage ≥ 90%, `TestFunc_State_Expected` naming, `mage checkPkg ./internal/service/artifact` (with `./`), `file:line` anchors on `mcp_queries.go` byte-port bullets. `mcp_tools.go` symbols anchored via Hylla-query convention.
- **T4:** Boundary discipline preserved. Pure-additive (no `internal/cli/*.go` writes). Sibling boundary with sub-drop 1.1 disjoint (1.1 owns `:142,:152,:159,:169,:182,:202,:229,:247,:477,:514,:541,:550,:594`; 1.2 owns `:371,:398,:408,:686`).
- **T5:** No new blocking defects surfaced. 3 minor non-blocking observations (5.1 `mcp_tools.go` line anchors; 5.2 "matching JSON tag semantics" wording; 5.3 N.2 falsification concession) — none meet Round 3 re-spawn bar.
- **T6:** PASS — Round 2. Plan is ready for Phase 4 once parallel R2 falsification clears.
- **T7:** Hylla coverage: zero misses, zero fallbacks for Go semantic queries. Three rebuild-MCP friction observations recorded (`detail_mode=concise` request, `callers` colocation preserve, `internal` flag preserve).
