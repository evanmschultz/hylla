# Plan QA Proof — DROP_1.4 service/nav — Round 1

**Verdict:** pass (with minor findings to address before Phase 4 build)

**Sub-drop:** 1.4 service/nav — Cut B per-symbol-cluster, 7 serial droplets across `internal/cli/mcp_logical_traversal.go` (669 LOC), `internal/cli/mcp_nav.go` (155 LOC), and a small `buildGraphNavQuery` snippet from `internal/cli/mcp_queries.go`.

**Round:** 1

**Reviewer:** go-qa-proof-agent

**Evidence base:**
- Drop PLAN.md: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.4_SERVICE_NAV/PLAN.md`
- `_BLOCKERS.toml`: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.4_SERVICE_NAV/_BLOCKERS.toml`
- Parent PLAN.md row 1.4: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/PLAN.md:130-137`
- Sibling 1.3 PLAN.md: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.3_SERVICE_REFS/PLAN.md`
- Source files: `internal/cli/mcp_logical_traversal.go`, `internal/cli/mcp_nav.go`, `internal/cli/mcp_queries.go`
- Service deps: `internal/service/scope/{field.go,filter.go,traversal.go}` (already in tree, snapshot 4)
- WORKFLOW.md file-lifecycle table; CLAUDE.md project rules.

---

## Verification axes — proof certificate

### Axis 1 — Symbol enumeration accuracy

Every symbol cited in the Planner's "Walk Findings" section was re-verified via direct file read against the live tree.

| Symbol | Plan cite | Verified at | Result |
|---|---|---|---|
| `graphNavItem` | `mcp_nav.go:11-22` | `mcp_nav.go:11-22` (struct, 12 lines) | match |
| `graphNavDedupe` | `mcp_nav.go:24-29` | `mcp_nav.go:24-29` (struct, 6 lines) | match |
| `dedupeGraphNav` | `mcp_nav.go:32-96` | `mcp_nav.go:32-96` (func, 65 lines) | match |
| `graphNavKey` | `mcp_nav.go:98-101` | `mcp_nav.go:98-101` (func, 4 lines) | match |
| `graphNavPayload` (struct) | `mcp_nav.go:103-106` | `mcp_nav.go:103-106` (struct, 4 lines) | match |
| `decodeGraphNavPayload` | `mcp_nav.go:108-125` | `mcp_nav.go:108-125` (func, 18 lines) | match |
| `stringField` | `mcp_nav.go:127-139` (plan range 127-155 covers both) | `mcp_nav.go:127-139` | match |
| `boolField` | `mcp_nav.go:141-155` | `mcp_nav.go:141-155` | match |
| `buildGraphNavQuery` | `mcp_queries.go:634-659` | `mcp_queries.go:634-659` (func, 26 lines) | match |
| `logicalTraversalNode` | `mcp_logical_traversal.go:17-39` | `mcp_logical_traversal.go:17-39` (struct, 23 lines) | match |
| `logicalTraversalEdgeRef` | `mcp_logical_traversal.go:41-44` | `mcp_logical_traversal.go:41-44` (struct, 4 lines) | match |
| `logicalTraversalNodeFields` (const) | `mcp_logical_traversal.go:46-68` | `mcp_logical_traversal.go:46-68` (const, 23 lines) | match |
| `logicalTraversalScope` (struct) | `mcp_logical_traversal.go:70-78` | `mcp_logical_traversal.go:70-78` (struct, 9 lines) | match |
| `logicalTraversalScope.loadRoot` | `mcp_logical_traversal.go:80-94` | `mcp_logical_traversal.go:80-94` | match |
| `logicalTraversalScope.refsScopeFilter` | `mcp_logical_traversal.go:96-99` | `mcp_logical_traversal.go:96-99` | match |
| `logicalTraversalScope.navScopeFilter` | `mcp_logical_traversal.go:101-104` | `mcp_logical_traversal.go:101-104` | match |
| `findReferencesPayload` method | `mcp_logical_traversal.go:106-135` | `mcp_logical_traversal.go:106-135` | match |
| `graphNavPayload` method | `mcp_logical_traversal.go:137-155` | `mcp_logical_traversal.go:137-155` | match |
| `expandNavNode` | `mcp_logical_traversal.go:157-193` | `mcp_logical_traversal.go:157-193` | match |
| `nodeFullPayload` method | `mcp_logical_traversal.go:195-253` | `mcp_logical_traversal.go:195-253` | match |
| `expandScopedEdge` | `mcp_logical_traversal.go:256-318` | `mcp_logical_traversal.go:256-318` | match |
| `queryLegacyReverseEdge` method | `mcp_logical_traversal.go:320-337` | `mcp_logical_traversal.go:320-337` | match |
| `effective*` methods (4) | `mcp_logical_traversal.go:339-357` | `mcp_logical_traversal.go:339-357` | match |
| `queryLogicalNodesByIDs` | `mcp_logical_traversal.go:359-382` | `mcp_logical_traversal.go:359-382` | match |
| `queryLogicalNodesByScalarMatch` | `mcp_logical_traversal.go:384-398` | `mcp_logical_traversal.go:384-398` | match |
| `queryLogicalTraversalNodes` | `mcp_logical_traversal.go:400-429` | `mcp_logical_traversal.go:400-429` | match |
| `queryLogicalTraversalRefs` | `mcp_logical_traversal.go:431-468` | `mcp_logical_traversal.go:431-468` | match |
| `loadNodeFullRootPayload` | `mcp_logical_traversal.go:470-487` | `mcp_logical_traversal.go:470-487` | match |
| `nodeFullRootNode` | `mcp_logical_traversal.go:489-504` | `mcp_logical_traversal.go:489-504` | match |
| `logicalNodesToMaps` | `mcp_logical_traversal.go:506-513` | `mcp_logical_traversal.go:506-513` | match |
| `logicalNodeToMap` | `mcp_logical_traversal.go:515-530` | `mcp_logical_traversal.go:515-530` | match |
| `dedupeLogicalTraversalNodes` | `mcp_logical_traversal.go:532-548` | `mcp_logical_traversal.go:532-548` | match |
| `mergeLogicalTraversalGroups` | `mcp_logical_traversal.go:550-561` | `mcp_logical_traversal.go:550-561` | match |
| `marshalLogicalTraversalEnvelope` | `mcp_logical_traversal.go:563-570` | `mcp_logical_traversal.go:563-570` | match |
| `buildLogicalIDFilter` | `mcp_logical_traversal.go:572-580` | `mcp_logical_traversal.go:572-580` | match |
| `sanitizeLogicalIDs` | `mcp_logical_traversal.go:582-601` | `mcp_logical_traversal.go:582-601` | match |
| `fallbackLogicalIDs` | `mcp_logical_traversal.go:603-609` | `mcp_logical_traversal.go:603-609` | match |
| `logicalTraversalEdgeIDs` | `mcp_logical_traversal.go:611-623` | `mcp_logical_traversal.go:611-623` | match |
| `firstLogicalTraversalEdgeID` | `mcp_logical_traversal.go:625-633` | `mcp_logical_traversal.go:625-633` | match |
| `firstNonEmptyLogicalTraversal` | `mcp_logical_traversal.go:635-643` | `mcp_logical_traversal.go:635-643` | match |
| `dqlQuote` | `mcp_logical_traversal.go:646-649` | `mcp_logical_traversal.go:646-649` | match |
| `dqlFirst` | `mcp_logical_traversal.go:651-657` | `mcp_logical_traversal.go:651-657` | match |
| `cloneStringSet` | `mcp_logical_traversal.go:659-669` | `mcp_logical_traversal.go:659-669` | match |

**Conclusion:** all 43 cited symbols / structs / constants present at the cited line ranges. Walk Findings section is rigorous.

### Axis 2 — `scope.*` import correctness

Plan claims the new package imports these from `internal/service/scope`:

| Plan claim | Verified | Source |
|---|---|---|
| `scope.StringField` | exists | `internal/service/scope/field.go:24` |
| `scope.BoolField` | exists | `internal/service/scope/field.go:45` |
| `scope.NavTraversalFilter` | exists | `internal/service/scope/traversal.go:94` |
| `scope.TraversalFilter` | exists | `internal/service/scope/traversal.go:71` |
| `scope.NormalizeTraversalScope` | exists | `internal/service/scope/traversal.go:41` |
| `scope.RootNodeFilter` | exists | `internal/service/scope/filter.go:116` |
| `scope.JoinFilterClauses` | exists | `internal/service/scope/filter.go:23` |
| `scope.TraversalScopeArtifact` (etc) | exists | `internal/service/scope/traversal.go:15,23,31` |

Hylla cross-check (snapshot 4) confirmed `scope.StringField` and `scope.BoolField` at the same paths. All seven claimed-from-`scope` symbols are available.

### Axis 3 — `refs.FindReferencesTraversalFilter` cross-sub-drop dependency

- Parent PLAN.md sub-drop 1.4 row, line 137: `Blocked by: 1.0, 1.0b, 1.3` ✓
- Sub-drop 1.3 PLAN.md explicitly declares `refs.FindReferencesTraversalFilter` as an export (its AcceptanceCriteria fourth bullet).
- 1.3's plan also documents the cross-domain caller: *"Sub-drop 1.4 (`service/nav`) imports `refs.FindReferencesTraversalFilter` — this cross-domain caller means 1.4 must be `blocked_by [1.3]` at the sub-drop level."*
- `internal/service/refs/` directory does not yet exist (1.3 is still in `planning` state) — 1.4.5 cannot build until 1.3's package compiles.

The cross-sub-drop block is correctly documented, correctly reflected in the parent PLAN row, and correctly mirrored on 1.4.5's `Blocked by:` line.

### Axis 4 — `_BLOCKERS.toml` chain integrity

7 droplets → 6 sibling blocker edges. The file declares exactly six `[[blockers]]` rows:

| Blocker | Blocked by | Reason check |
|---|---|---|
| 1.4.2 | 1.4.1 | establishes package | reasonable |
| 1.4.3 | 1.4.2 | util.go uses dqlQuote/dqlFirst from dql.go | matches N.5 decision |
| 1.4.4 | 1.4.3 | query.go uses MergeLogicalTraversalGroups, DedupeLogicalTraversalNodes from util.go | matches plan body |
| 1.4.5 | 1.4.4 | uses LogicalTraversalNode and QueryLogicalTraversalNodes from query.go; ALSO conditionally on sub-drop 1.3 | documented |
| 1.4.6 | 1.4.5 | uses ExpandScopedEdge + QueryLegacyReverseEdge from scope.go | matches plan body |
| 1.4.7 | 1.4.6 | uses ExpandScopedEdge from scope_nav.go | matches plan body |

No cycles (linear chain). Every PLAN.md inline `Blocked by:` bullet maps to a matching `[[blockers]]` row; no `_BLOCKERS.toml` row without a `PLAN.md` mirror. Drift check passes.

### Axis 5 — Coverage / test-name / `mage` invocation discipline

- Coverage: each droplet's AcceptanceCriteria carries "Coverage ≥90%" — matches CLAUDE.md "90% coverage goal" and clears the 70% hard floor.
- Test names: droplet 1.4.1 acceptance cites `TestDedupeGraphNav` — verified to exist in `internal/cli/mcp_nav_test.go:7` (function `TestDedupeGraphNav(t *testing.T)`). The plan claims behavioral parity with the existing test, which is the right contract.
- Mage invocation: plan uses `mage checkPkg internal/service/nav` (no `./` prefix). Sibling 1.3 plan uses `./internal/service/refs`. Inconsistency flagged as finding (not blocker — mage accepts both forms).

### Axis 6 — Pure-additive invariant

Every droplet's `Paths` line writes only to `internal/service/nav/<file>.go` and its `_test.go`. No droplet modifies `internal/cli/mcp_nav.go`, `internal/cli/mcp_logical_traversal.go`, or `internal/cli/mcp_queries.go`. Plan N.2 and droplet 1.4.1 / 1.4.2 / 1.4.4 acceptance lines explicitly state "No modification to `internal/cli/<file>`". ✓

### Axis 7 — Surface size justifies 7-droplet Cut B

- `mcp_logical_traversal.go`: 669 LOC (`wc -l` verified)
- `mcp_nav.go`: 155 LOC (`wc -l` verified)
- `mcp_queries.go` snippet: 26 LOC for `buildGraphNavQuery` (lines 634-659)

Plan's "~850 LOC" estimate is `669 + 155 + 26 = 850` — exact.

Single droplet ceiling (~200 LOC per `AGENT_CASCADE_DESIGN.md §2.1`) clearly exceeded. Cut B's 7-droplet decomposition produces droplets in the ~30-160 LOC band (production-only):

| Droplet | Production LOC (verified ranges) |
|---|---|
| 1.4.1 | mcp_nav.go:11-125 = 115 LOC |
| 1.4.2 | mcp_queries.go:634-659 (26) + mcp_logical_traversal.go:646-657 (12) = 38 LOC |
| 1.4.3 | mcp_logical_traversal.go:506-643 + 659-669 ≈ 145 LOC (excluding dqlQuote/dqlFirst per N.5) |
| 1.4.4 | mcp_logical_traversal.go:17-68 (52) + 359-468 (110) = 162 LOC |
| 1.4.5 | mcp_logical_traversal.go:70-104 (35) + 320-357 (38) = 73 LOC |
| 1.4.6 | mcp_logical_traversal.go:137-318 = 182 LOC (largest — near 200 ceiling) |
| 1.4.7 | mcp_logical_traversal.go:106-135 (30) + 195-253 (59) + 470-504 (35) = 124 LOC |

All seven droplets sit within the soft 200 LOC ceiling. Cut B justification is sound.

---

## 1. Findings (corrections to address before/during Phase 4 build)

- 1.1 [Axis: spec-conformance] [severity: low] Internal contradiction in Droplet 1.4.3 note about `cloneStringSet` placement → PLAN.md line 159 lists `cloneStringSet` among util.go's exports, while line 163 says *"`dqlQuote`/`dqlFirst`/**`cloneStringSet`** are NOT in this file"* then immediately adds *"put it in util.go for cohesion"* → tighten the note to drop `cloneStringSet` from the "NOT in this file" enumeration; final placement (util.go in 1.4.3) is correct and matches `_BLOCKERS.toml:13` ("cloneStringSet serves expandNavNode in later droplets").
- 1.2 [Axis: spec-conformance] [severity: low] Summary table line 246 source range `mcp_logical_traversal.go:506-669` for Droplet 1.4.3 still includes lines 646-657 (`dqlQuote` + `dqlFirst`) which N.5 explicitly moves to Droplet 1.4.2 → either edit the table to read `506-643 + 659-669` for 1.4.3, or add a parenthetical "(excl. 646-657, see N.5)".
- 1.3 [Axis: cross-sub-drop-coordination] [severity: low] Droplet 1.4.5 AcceptanceCriterion text (PLAN.md line 196) still hedges between `refs.FindReferencesTraversalFilter` and `scope.FindReferencesTraversalFilter` ("builder chooses based on where 1.3 landed it") → sub-drop 1.3 has now LOCKED the placement to `refs.FindReferencesTraversalFilter` (1.3 PLAN.md Specify block, third AcceptanceCriterion); update 1.4.5's acceptance line to commit to `refs.FindReferencesTraversalFilter` and drop the scope.* alternative. Also drop the inline `// NOTE: import path depends on 1.3 planner decision` comment from the proposed code.
- 1.4 [Axis: build-discipline] [severity: low] Mage invocation form is inconsistent with sibling 1.3 → plan line 113 + 254 + droplet acceptance lines use `mage checkPkg internal/service/nav` while 1.3 uses `mage checkPkg ./internal/service/refs` → align on the `./` prefix form (mage tolerates both, but a single form across sub-drops eases scripting and grep audits).
- 1.5 [Axis: spec-conformance] [severity: low] Coverage acceptance says "Coverage ≥90% for the file" but CLAUDE.md frames 90% as the *target* and 70% as the hard floor → clarify wording (e.g. "Coverage target ≥90% for the file; hard floor 70% per `mage check`") so a build at 88% does not get scored as a failure when the floor is actually clear.

## 2. Missing evidence

None — every claim in the plan is backed by file evidence the planner walked. The plan's "Walk Findings" section is unusually rigorous: line-range citations for all 43 affected symbols and consistent mapping to `service/scope` ports for the non-extracted helpers. No gap requiring additional research before build.

## 3. Summary

**PASS** with five low-severity findings (all spec-conformance / coordination edits that fit inside one planner revision spawn). The decomposition is structurally sound:

- Symbol enumeration is accurate and complete (43/43 verified).
- All claimed `scope.*` imports exist in `internal/service/scope/` and resolve at compile time.
- Cross-sub-drop dependency on 1.3 is correctly documented, mirrored on the parent PLAN.md row (`Blocked by: 1.0, 1.0b, 1.3`), and consistently described in `_BLOCKERS.toml`.
- The 6-edge serial blocker chain over 7 droplets is acyclic and matches PLAN.md inline `Blocked by:` bullets — no drift.
- ~850 LOC across three source files justifies 7 droplets under Cut B; per-droplet production LOC stays under the 200 LOC ceiling (largest is 1.4.6 at 182 LOC).
- Pure-additive invariant holds — no droplet edits `internal/cli/**`.
- Test-name reference (`TestDedupeGraphNav`) verified live in the source tree.

The findings are presentation-level (one internal contradiction, one stale table range, one cross-sub-drop hedge that 1.3 has resolved, one consistency note on `mage checkPkg` form, one wording note on coverage target vs floor). None blocks Phase 4 — they should be folded into a quick planner revision spawn in Phase 3.

## Hylla Feedback

None — Hylla answered every claim that needed snapshot-time evidence (live `scope.StringField` / `BoolField` resolution at snapshot 4; full enumeration of `internal/cli` Walk Findings symbols). For files modified within DROP_1.4 itself (which is `planning`, not `building`), no Hylla query was attempted — direct `Read` is the correct evidence source per CLAUDE.md rule 2 ("Changed since last ingest").
