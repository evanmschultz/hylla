# PLAN_QA_FALSIFICATION — DROP_1.3 service/refs (Round 1)

**Round:** 1
**Target:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.3_SERVICE_REFS/PLAN.md`
**Verdict:** `pass` — no unmitigated counterexample found.

Plan QA Falsification reviewer attempted counterexamples across WORKFLOW.md mandatory checks, N.7.j L2-walk attacks, AC tightening (1.0b lessons), cross-sub-drop coordination, pure-additive invariant, and Hylla Feedback substantiveness. Every attack is recorded below as CONFIRMED / REFUTED / EXHAUSTED.

---

## Attack table

### A. WORKFLOW.md mandatory

#### A.1 — Missing `blocked_by` between same-package droplets — REFUTED

**Claim attacked:** PLAN.md says 1.3.1 and 1.3.2 both write to `internal/service/refs` and must serialize.

**Evidence:**
- PLAN.md:182-186 — Droplet 1.3.1 paths = `internal/service/refs/query.go` + `_test.go`, Packages = `internal/service/refs`, `Blocked by: —`.
- PLAN.md:210-214 — Droplet 1.3.2 paths = `internal/service/refs/helpers.go` + `_test.go`, Packages = `internal/service/refs`, `Blocked by: 1.3.1`.
- `_BLOCKERS.toml:13-17` — `[[blockers]] node = "1.3.2", blocked_by = ["1.3.1"], reason = "same-package compile unit: internal/service/refs ..."`.

**Trace:** 1.3.2 lists `1.3.1` in its `blocked_by`; ledger matches. 1.3.1 is leaf (no entry in ledger, no PLAN.md `Blocked by`). Order is acyclic.

**Conclusion:** REFUTED. Serialization is explicit and consistent between PLAN.md and `_BLOCKERS.toml`.

#### A.2 — Cycles in `blocked_by` — REFUTED

**Trace:** Only edge inside 1.3 is `1.3.2 ← blocked_by ← 1.3.1`. Single directed edge, no cycle possible.

**Conclusion:** REFUTED.

#### A.3 — `_BLOCKERS.toml` / `PLAN.md` drift — REFUTED

**Evidence:**
- PLAN.md:214 — `Blocked by: 1.3.1`.
- `_BLOCKERS.toml:13-17` — single `[[blockers]]` row, `node = "1.3.2"`, `blocked_by = ["1.3.1"]`.

**Conclusion:** REFUTED. PLAN.md inline bullets and `_BLOCKERS.toml` rows match 1:1.

---

### B. N.7.j L2-walk attacks

#### B.1 — Hidden caller in another sub-drop of `findReferencesTraversalFilter` — REFUTED

**Claim attacked:** PLAN.md (N.4 + ContextBlocks decision) asserts exactly 2 callers — `buildFindReferencesQuery` + `logicalTraversalScope.refsScopeFilter`.

**Evidence:**
- `hylla_refs_find(internal/cli/findReferencesTraversalFilter, direction=inbound, limit=20)` — returns exactly 2 inbound refs:
  1. `github.com/evanmschultz/hylla/internal/cli/buildFindReferencesQuery` (file `internal/cli/mcp_queries.go`).
  2. `github.com/evanmschultz/hylla/internal/cli/logicalTraversalScope.refsScopeFilter` (file `internal/cli/mcp_logical_traversal.go`).
- `hylla_node_full(...findReferencesTraversalFilter, detail_mode=normal)` `callers` field — same 2 entries.
- `dedupe.unique = 2`, `dedupe.total = 2`, `dedupe.duplicates = 0`.

**Conclusion:** REFUTED. No third caller in `internal/cli` or anywhere else in `github.com/evanmschultz/hylla@main` snapshot 4.

#### B.2 — Hidden `code.depends_on` — REFUTED

**Evidence:**
- `hylla_node_full(...findReferencesTraversalFilter)` `code.depends_on` field — exactly:
  - `internal/cli/inboundPackageTraversalFilter` (→ `scope.InboundPackageTraversalFilter`, sub-drop 1.0 done).
  - `internal/cli/traversalFilter` (→ `scope.TraversalFilter`, sub-drop 1.0 done).
  - `internal/core/ArtifactRef` (public terminus).
- `content` field confirms function body uses only these three: `inboundPackageTraversalFilter(...)`, `traversalFilter(...)`, `core.ArtifactRef`.

PLAN.md ContextBlocks (lines 59, 191) lists exactly the same three deps + maps both `traversalFilter` and `inboundPackageTraversalFilter` to the already-ported `scope.*` exports. No extra import surface escapes.

**Conclusion:** REFUTED.

#### B.3 — `FindReferencesTraversalFilter` placement decision — option (a) vs option (b) — REFUTED

**Claim attacked:** Plan picks `service/refs` for the function. Could `service/scope` be better, and does the plan adequately reject option (b)?

**Evidence:**
- PLAN.md:267-272 (N.3 decision rationale) — option (b) rejected because the function encodes refs-specific policy (special-cases `edge == "code.depends_on_package"`) — not a generic traversal primitive.
- The function body (Hylla `content` field): `if inbound && edge == "code.depends_on_package" { return inboundPackageTraversalFilter(...) } return traversalFilter(...)` — confirms refs-specific switch.
- `service/scope` is already done (sub-drop 1.0 closed). Adding a refs-policy function there would require reopening a closed sub-drop AND would violate cohesion (scope holds generic DQL primitives; this is refs domain logic).

**Conclusion:** REFUTED. The decision is well-grounded; option (b) is correctly rejected on cohesion grounds; closed-sub-drop reopening would also be a process violation.

#### B.4 — `findReferencesPayload` naming collision with `logicalTraversalScope.findReferencesPayload` METHOD — REFUTED (plan correctly identifies the no-collision)

**Claim attacked:** PLAN.md:61 RiskNote and PLAN.md:223 instructs builder to keep `findReferencesPayload` as a private struct, hedging that the collision is between a struct and a method.

**Evidence:**
- `hylla_search_keyword(findReferencesPayload, fields=content, id_search_mode=tail_symbol, visibility_mode=include_private)` returns:
  1. `internal/cli/logicalTraversalScope.findReferencesPayload` — `block_kind = method`, file `mcp_logical_traversal.go`, **parent_id = `internal/cli/logicalTraversalScope`**.
  2. `internal/cli/findReferencesPayload` — `block_kind = struct`, file `mcp_refs.go`, **parent_id = `internal/cli`**.
- Two distinct symbols at different parent scopes today in the same `internal/cli` package — they already coexist without collision because one is a method (method-set bound to `logicalTraversalScope`) and the other is a package-scope struct.

**Live observation:** The two coexist in `internal/cli` today. After porting the struct to `internal/service/refs`, the method stays in `internal/cli` — they're in different packages and can never collide.

**Plan's choice:** keep the struct private (lowercase `findReferencesPayload`) in `internal/service/refs/helpers.go`. This is conservative — it works whether or not there's a collision. The plan acknowledges this is "no collision risk since it's package-private" (PLAN.md:61).

**Conclusion:** REFUTED. The "potential collision" is acknowledged hedge in the plan, not an unresolved issue. Plan picks the conservative no-export path, which is correct because the struct has no external callers (it is an internal decode wrapper).

#### B.5 — Cohort transitivity terminus — REFUTED

**Evidence:**
- `findReferencesTraversalFilter.code.depends_on`: terminates at `scope.InboundPackageTraversalFilter` / `scope.TraversalFilter` (done) + `core.ArtifactRef` (public). Closed.
- `buildFindReferencesQuery` Hylla `code.depends_on` (per PLAN.md N.4 walk): `findReferencesTraversalFilter` (1.3 scope) + `rootNodeFilter` (→ `scope.RootNodeFilter`, done) + `core.ArtifactRef` (public). Closed.
- `referenceItemFromNode` → `stringField` (→ `scope.StringField`, done). Closed.
- `defaultReferenceTraversalScope` → `traversalScopeGlobal` / `traversalScopeArtifact` (→ `scope.TraversalScopeGlobal` / `scope.TraversalScopeArtifact`, done). Closed.

**Conclusion:** REFUTED. All transitive deps terminate at sub-drop 1.0 / 1.0b done exports, stdlib, or `core` public types. No private `internal/cli` symbol escapes the 1.3 enumeration.

---

### C. AC tightening lessons from 1.0b

#### C.1 — `file:line` anchors on byte-port instructions — REFUTED

**Evidence:**
- 10 port instructions in Description sections at PLAN.md:191-194 (1.3.1) + PLAN.md:219-233 (1.3.2). Each carries `source: internal/cli/mcp_queries.go:<line>` or `source: internal/cli/mcp_refs.go:<line>`.
- Anchored set: `mcp_queries.go:347` (`findReferencesTraversalFilter`), `mcp_queries.go:604` (`buildFindReferencesQuery`); `mcp_refs.go:11, :22, :29, :34, :53, :98, :111, :116` (all 8 mcp_refs.go symbols).
- ContextBlocks "reference" block at PLAN.md:87-98 also enumerates all 10 source lines.
- Cross-check against the live `internal/cli/mcp_refs.go`: lines match (`referenceItem` struct at :11, `referencesDedupe` at :22, `findReferencesPayload` at :29, `decodeFindReferencesPayload` at :34, `flattenFindReferences` at :53, `referenceItemFromNode` at :98, `referenceItemKey` at :111, `defaultReferenceTraversalScope` at :116). Live file content matches PLAN.md anchors.

**Caveat:** AC bullets at PLAN.md:43-50 describe **contract / behavior** ("returns `scope.InboundPackageTraversalFilter(...)` when ...") rather than re-stating the source line numbers. This is acceptable — the line anchors live in Description (port instructions) + ContextBlocks (reference table), and AC bullets carry the executable contract. Two-layer anchoring is adequate for byte-port verification.

**Conclusion:** REFUTED — line anchors are present on every port instruction, just not on every AC bullet. The 1.0b lesson is "make verification deterministic"; the current shape achieves that.

#### C.2 — Coverage threshold ≥90% — REFUTED

**Evidence:** PLAN.md:50, :201, :245 all carry `Coverage ≥ 90%` (with the parenthetical that `mage checkPkg` enforces the 70% floor and builder targets 90%).

**Conclusion:** REFUTED.

#### C.3 — Test naming convention `TestFunc_State_Expected` — REFUTED

**Evidence:** Listed tests:
- `TestBuildFindReferencesQuery_SourceTraversalScope` / `_GlobalTraversalScope` — `TestFunc_State`.
- `TestFindReferencesTraversalFilter_InboundPackage` / `_OutboundOrNonPackage` — `TestFunc_State`.
- `TestDecodeFindReferencesPayload_DataEnvelope` / `_RawForm` — `TestFunc_State`.
- `TestFlattenFindReferences_DeduplicatesRefs` / `_EmptyPayload` — `TestFunc_State_Expected`.
- `TestReferenceItemFromNode_AllFields` — `TestFunc_State`.
- `TestReferenceItemKey_Stable` — `TestFunc_State`.
- `TestDefaultReferenceTraversalScope_InboundPackage` / `_BlockInbound` — `TestFunc_State`.

All conform to `TestFunc_State` or `TestFunc_State_Expected` per CLAUDE.md.

**Conclusion:** REFUTED.

#### C.4 — `./` prefix on mage target — REFUTED

**Evidence:**
- PLAN.md:43 — `mage checkPkg ./internal/service/refs`.
- PLAN.md:53 — `mage checkPkg ./internal/service/refs`.
- PLAN.md:163 — `mage checkPkg ./internal/service/refs`.
- PLAN.md:203 — `mage checkPkg ./internal/service/refs`.
- PLAN.md:247 — `mage checkPkg ./internal/service/refs`.
- PLAN.md:315 — `mage checkPkg ./internal/service/refs`, with a note documenting that `./` prefix is required per 1.0b builder discovery.

**Conclusion:** REFUTED. All mage invocations carry the `./` prefix and the convention is explicitly documented in N.6.

---

### D. Cross-sub-drop coordination

#### D.1 — Parent PLAN.md sub-drop 1.4 `blocked_by` update — REFUTED

**Claim attacked:** PLAN.md:40 + 271 say parent PLAN.md sub-drop 1.4 row MUST add `blocked_by [1.3]`. Verify the update is actually present.

**Evidence:** Parent `DROP_1_MCP_SERVICE_LAYER/PLAN.md:137` reads exactly:

> `**Blocked by:** 1.0, 1.0b, 1.3. (1.3 added 2026-05-12 per L2 cross-sub-drop coordination: ...refsScopeFilter calls findReferencesTraversalFilter which 1.3 ports as refs.FindReferencesTraversalFilter; 1.4 imports internal/service/refs for this filter.)`

**Conclusion:** REFUTED. The parent PLAN.md sub-drop 1.4 row already lists `blocked_by [1.0, 1.0b, 1.3]` with the exact reason captured in the parenthetical. Update is in tree.

#### D.2 — Sub-drop 1.4 `BLOCKERS.toml` siblings update — UNKNOWN (defer to 1.4 planner)

**Surface:** Parent DROP_1 `_BLOCKERS.toml` should also reflect `1.4 blocked_by [1.0, 1.0b, 1.3]` if it lists sibling blockers at parent scope.

**Evidence held:** Did not enumerate parent `_BLOCKERS.toml` content this round. WORKFLOW.md says `PLAN.md` is truth; `_BLOCKERS.toml` mirrors. If drift exists, it's a parent-level drift not in 1.3's write footprint. Recommendation routed to orchestrator: verify `workflow/drops/DROP_1_MCP_SERVICE_LAYER/_BLOCKERS.toml` row for 1.4 includes 1.3, regenerate if drift detected.

**Conclusion:** UNKNOWN, routed to orchestrator. Not a 1.3 counterexample.

---

### E. Pure-additive invariant

#### E.1 — No `internal/cli/*.go` writes — REFUTED

**Evidence:**
- PLAN.md:67-69 ContextBlocks constraint (critical): "Pure-additive invariant: builder writes ONLY to internal/service/refs/** and its _test.go files. internal/cli/*.go files are NOT in the write footprint."
- Droplet 1.3.1 paths (PLAN.md:183-184): `internal/service/refs/query.go` + `_test.go`. No `internal/cli/*` files.
- Droplet 1.3.2 paths (PLAN.md:211-212): `internal/service/refs/helpers.go` + `_test.go`. No `internal/cli/*` files.
- PLAN.md:319-321 N.7 confirms: "This sub-drop creates `internal/service/refs/` only. No file in `internal/cli/` is modified."

**Conclusion:** REFUTED. Pure-additive invariant is explicit and enforced via critical-severity ContextBlock + per-droplet path lists + N.7.

#### E.2 — Re-extraction of `scope` exports — REFUTED

**Evidence:** PLAN.md:77-83 ContextBlocks constraint (high) explicitly forbids re-extracting `scope.TraversalFilter`, `scope.InboundPackageTraversalFilter`, `scope.RootNodeFilter`, `scope.StringField`, `scope.TraversalScopeGlobal`, `scope.TraversalScopeArtifact` — all of which are already in `internal/service/scope` from sub-drop 1.0 (done). Builder MUST import, not copy.

Per-port RiskNotes (PLAN.md:56-61) repeat the rule for `defaultReferenceTraversalScope`, `referenceItemFromNode`, and `findReferencesTraversalFilter`.

**Conclusion:** REFUTED.

---

### F. Hylla Feedback substantiveness

#### F.1 — Hylla Feedback substantive rebuild-MCP friction only — REFUTED (acceptable)

**Evidence:** PLAN.md:323-327 Hylla Feedback section contains:

1. A confirmation that `hylla_node_full(visibility_mode=include_private, detail_mode=summary)` resolved all 10 seed symbols in one call without fallback — **trivial / "worked fine" content; per `feedback_hylla_feedback_rebuild_only`, this should be omitted from `## Hylla Feedback`.** Borderline noise.
2. A substantive ergonomic ask: `detail_mode=summary` still includes `external_docs` + `dependency_relations_*` JSON string blobs (~6-8 KB per node, ~95% noise for transitive-closure walks). The rebuild MCP ergonomic ask: add `detail_mode=concise` that returns `code.depends_on`, `callers`, `content`, `docstring`, `file_path`, `tail_symbol` only. **Substantive rebuild-MCP friction.** Acceptable.
3. A statement that no fallbacks were needed for Go semantic queries this round. **Trivial / "worked fine".**

**Conclusion:** REFUTED — there is one substantive entry (item 2) which is real rebuild-MCP friction worth carrying forward. Items 1 and 3 are noise but do not rise to a counterexample. **Optional refinement (not a fail):** orchestrator could ask planner to strip the "worked fine" parts in any future revision; not load-bearing for this round.

---

## Unknowns

- **U.1** Parent DROP_1 `_BLOCKERS.toml` may not yet reflect sub-drop 1.4 → 1.3 dependency. Did not enumerate this round. Routed to orchestrator (see D.2). Not a 1.3 counterexample because parent-scope ledger drift is fixable independently of 1.3's plan.
- **U.2** `mage checkPkg ./internal/service/refs` will be exercised at Phase 4/5; no observable counterexample to the target target string itself at plan time.

---

## Hylla Feedback

- **`hylla_refs_find` directionality vs `hylla_node_full.callers`**: both surfaces returned the same 2 inbound entries for `findReferencesTraversalFilter`; redundancy is useful for cross-checking but adds a tool-call cost. Rebuild MCP ergonomic ask: `hylla_node_full` with a `caller_detail=full` mode could include all the fields `hylla_refs_find` returns (parent_id, source_id, branch, etc.) so a planner doesn't need both calls. Today the `callers` field in `hylla_node_full` returns the same shape, so this is mild — but worth noting for the rebuild's "single-call closes the walk" goal.
- **`hylla_node_full` payload still heavy**: `dependency_relations_project` returns a JSON-encoded string literal that's redundant with `code.depends_on` + `callers` (~95% overlap). Recording this miss; same as the planner's own Hylla Feedback finding #2 — independently observed during this falsification round.

---

## Summary

Verdict: **PASS** (no unmitigated counterexample).

Attack surfaces A.1–A.3, B.1–B.5, C.1–C.4, D.1, E.1–E.2, F.1 all REFUTED. One Unknown (U.1, parent `_BLOCKERS.toml` for 1.4 row drift) routed to orchestrator — does not fall on 1.3. Plan is ready to advance to Phase 4 once orchestrator confirms U.1.
