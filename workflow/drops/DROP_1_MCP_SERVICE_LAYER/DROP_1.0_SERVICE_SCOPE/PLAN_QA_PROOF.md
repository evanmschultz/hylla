# Plan-QA Proof Review — DROP_1.0 Round 1

**Subject:** L2 sub-planner decomposition for sub-drop 1.0 (`internal/service/scope/` extraction).
**Reviewed file:** `PLAN.md` (Planner section + Notes), this dir.
**Companion ledger reviewed:** `_BLOCKERS.toml`, this dir.
**Parent reference (locked enumeration):** `../PLAN.md` lines 43-79 (Sub-drop 1.0 row + N.7.j L2-walk obligation).
**Frozen design:** `../SKETCH.md` (post-§8 sign-off).
**Round number:** 1 (no prior PLAN_QA_PROOF*.md in this dir; first L2 plan-QA cycle).
**Verdict:** **PASS** — all nine phases (A-I) clean. The decomposition is ready to enter discuss / cleanup (Phase 3 of WORKFLOW.md).

---

## 1. Phase A — Symbol-surface coverage (21/21)

Parent DROP_1 PLAN.md sub-drop 1.0 row enumerates 21 exported symbols (lines 47-77 + N.1 R2.5 utility-package wording at line 213). L2 PLAN.md Acceptance bullets mention each symbol verbatim. Per-symbol mapping:

- 1.1 **field.go (1.0.1) — 2 symbols**: `StringField` (parent line 53; AC line 42), `BoolField` (parent line 54; AC line 43). Source: `internal/cli/mcp_nav.go:128-155`. Verified by direct Read above.
- 1.2 **parse.go (1.0.2) — 3 symbols**: `ParseScopedRepoRef` (parent line 49; AC line 58), `ParseOptionalRepoRef` (parent line 50; AC line 57), `ParseArtifactRef` (parent line 51; AC line 56). `parseArtifactRef` lives in `internal/cli/mcp_queries.go` per round-3 R2.1; L2 AC line 56 cites this correctly.
- 1.3 **filter.go (1.0.3) — 9 symbols**: `JoinFilterClauses` (parent line 62; AC line 73), `RepoBranchFilter` (parent line 63; AC line 74), `RootNodeFilter` (parent line 64; AC line 80), `SnapshotVersionFilter` (parent line 65; AC line 79), `SourceScopeFilter` (parent line 66; AC line 75), `RepoScopeFilter` (parent line 67; AC line 77), `RepoRefValue` (parent line 68; AC line 76), `LatestVersionFilter` (parent line 69; AC line 78), `OpenVersionEnd` const (parent line 70; AC line 71). All 9 cited; `OpenVersionEnd`'s expression `int64(^uint64(0) >> 1)` (AC line 71) matches the sentinel semantics from `latestVersionFilter` body verified via Hylla `node_full`.
- 1.4 **traversal.go (1.0.4) — 7 symbols**: `TraversalScopeArtifact` (parent line 56; AC line 95), `TraversalScopeGlobal` (parent line 57; AC line 96), `TraversalScopeSource` (parent line 58; AC line 97), `NormalizeTraversalScope` (parent line 60; AC line 98), `TraversalFilter` (parent line 72; AC line 100), `NavTraversalFilter` (parent line 73; AC line 101), `InboundPackageTraversalFilter` (parent line 74; AC line 102). All 7 cited; literal string values of the three constants (`"artifact"` / `"global"` / `"source"`) match parent enumeration.

Total: 2 + 3 + 9 + 7 = **21 symbols**. No orphan, no double-count.

**N.7.j cross-check (parent's `~16 exported items` hedge at L2 PLAN.md line 19):** L2 PLAN.md line 31 explicitly notes "21 exported symbols total (parent's "~16" undercount; round-4 E2 added `LatestVersionFilter` + `OpenVersionEnd` for 21)." Consistent with parent's round-4 E2 fix at parent N.7.j (line 282). Not a finding — L2 caught and reconciled the parent's undercount in writing.

## 2. Phase B — Per-droplet AcceptanceCriteria are yes/no-verifiable

Spot-checked each droplet for testable bullets. All AC bullets are concrete and binary-checkable post-build:

- 2.1 **1.0.1 ACs (lines 41-45):** every bullet anchors to a literal cite in `mcp_nav.go` (lines 128-139, 142-155). The semantic-identity bullet ("semantics identical to today's `internal/cli/mcp_nav.go:128-139` private `stringField`") is verifiable via direct diff between the new file and the cited lines. Test-coverage bullet enumerates concrete cases (missing key, whitespace, nil map, EqualFold variants) — yes/no. Coverage bullet cites the 90% target with the 70% repo floor.
- 2.2 **1.0.2 ACs (lines 55-60):** ditto — cites parent's source files (`mcp_tools.go` for `parseScopedRepoRef`/`parseOptionalRepoRef`, `mcp_queries.go` for `parseArtifactRef`); enumerates the error case `"branch requires artifact_ref"` verbatim (matches body verified via Hylla `parseScopedRepoRef.content`).
- 2.3 **1.0.3 ACs (lines 70-83):** every primitive is named with its expected DQL output shape. `OpenVersionEnd` literal expression cited (`int64(^uint64(0) >> 1)`). `LatestVersionFilter` exact-string assertion required. `SnapshotVersionFilter` explicitly handles `snapshot=0`, `snapshot=-1`, positive snapshot. The "existing tests stay unchanged" bullet (line 82) reaffirms the N.2 pure-additive invariant from a test-side angle.
- 2.4 **1.0.4 ACs (lines 93-104):** all three constants have literal-string assertions; `NormalizeTraversalScope` cases enumerated (empty, valid, mixed-case, whitespace, invalid); the three assemblers each have their `Source` / `Global` / default branches enumerated with `ArtifactRef{ID,""}`/`ArtifactRef{ID,Branch}` and `sourceID==""`/non-empty combinatorics — yes/no testable.

No vague "feels right" / "looks good" language found. PASS.

## 3. Phase C — Cut alignment with parent suggestion

Parent DROP_1 PLAN.md line 75 explicitly suggests `parse.go / traversal.go / filter.go / field.go`. L2 PLAN.md picks the same four files (1.0.1 = field.go, 1.0.2 = parse.go, 1.0.3 = filter.go, 1.0.4 = traversal.go). Each file gets exactly one droplet — no double-assignment.

Per-file content allocation matches parent's round-4 walk groupings:

- 3.1 `field.go` ↔ JSON field accessors (leaves, no `core` dep) → matches parent's "JSON field accessors (leaves)" cluster at line 52.
- 3.2 `parse.go` ↔ scope parsers → matches parent's "Scope parsers" cluster at line 48.
- 3.3 `filter.go` ↔ DQL filter primitives → matches parent's "DQL filter primitives" cluster at line 61.
- 3.4 `traversal.go` ↔ traversal-scope constants + `NormalizeTraversalScope` + traversal-filter assemblers → matches parent's clusters at lines 55, 59, 71.

Cut consistent with `AGENT_CASCADE_DESIGN.md §2.1` "ideally one production file per droplet" target.

## 4. Phase D — `_BLOCKERS.toml` ↔ PLAN.md consistency

L2 PLAN.md `Blocked by:` bullets:
- 4.1 1.0.1: `Blocked by: —` (line 46) — leaf, correct.
- 4.2 1.0.2: `Blocked by: 1.0.1` (line 61).
- 4.3 1.0.3: `Blocked by: 1.0.2` (line 84).
- 4.4 1.0.4: `Blocked by: 1.0.3` (line 105).

`_BLOCKERS.toml` (lines 16-29):
- 4.5 `node="1.0.2"` blocked_by `["1.0.1"]` ✔
- 4.6 `node="1.0.3"` blocked_by `["1.0.2"]` ✔
- 4.7 `node="1.0.4"` blocked_by `["1.0.3"]` ✔
- 4.8 1.0.1 has no entry (correct — leaf).

All three TOML reasons cite the package-share serialization rule per `AGENT_CASCADE_DESIGN.md §2.2`. 1.0.3 reason additionally notes the `core.ArtifactRef` import dep (correct — `RepoBranchFilter` / `RepoScopeFilter` / `RepoRefValue` use `core.ArtifactRef`). 1.0.4 reason notes the `depends_on` chain matching the `blocked_by` chain (correct — assemblers call DQL primitives from filter.go).

PASS.

## 5. Phase E — DAG check + intra-package serialization

Strict serial chain `1.0.1 → 1.0.2 → 1.0.3 → 1.0.4`. No cycles possible (linear). All four droplets share `internal/service/scope` package per `AGENT_CASCADE_DESIGN.md §2.2` (one Go package = one compile unit). Serialization is required and correctly enforced. L2 rationale at PLAN.md line 33 cites §2.2 explicitly.

Topological-order check against actual code-deps:
- 5.1 `field.go` (no `core` dep) is a true leaf → first ✔
- 5.2 `parse.go` (imports `core`) → after field.go (artificial blocker for compile-share, not code-share) ✔ — chain order is fine even though `parse.go` does not call `field.go`; the §2.2 rule is about compile-unit conflict, not call dep.
- 5.3 `filter.go` (imports `core`) → after parse.go ✔ (same compile-share reasoning; no call dep on parse.go either).
- 5.4 `traversal.go` (calls all DQL primitives in filter.go + uses 3 constants it itself owns) → MUST come after filter.go ✔ (genuine call dep, not just compile-share).

Note: 1.0.2 → 1.0.3 ordering is conservative (no genuine call dep). 1.0.4 → 1.0.3 IS a genuine call dep. The chain order is correct end-to-end.

## 6. Phase F — Closed-graph termination claim

L2 sub-planner claims (PLAN.md line 33-34, N.4 line 129-136) the call graph terminates at `core.ArtifactRef` + stdlib `fmt` / `strings` for every 1.0 symbol with NO `internal/cli` deps leaking back.

Hylla `hylla_node_full` spot-checks (snapshot 3, latest commit `497048e3`):

- 6.1 **`parseScopedRepoRef`**: `code.depends_on` = `[parseOptionalRepoRef, core.ArtifactRef]`; `deps_stdlib` = `[strings, fmt]`. Closed at `core` boundary ✔
- 6.2 **`normalizeTraversalScope`**: `code.depends_on` = `[traversalScopeArtifact, traversalScopeGlobal, traversalScopeSource]` (all three internal `internal/cli` constants that 1.0.4 itself ports — they will be resolved within `internal/service/scope` post-port); `deps_stdlib` = `[strings]`. Closed (the 3 deps are sibling within the new `scope` package) ✔
- 6.3 **`latestVersionFilter`**: `code.depends_on` = `[openVersionEnd]` (sibling const within same droplet 1.0.3); `deps_stdlib` = `[fmt]`. Closed ✔

No `internal/cli`-back-edge for any of the three spot-checks. L2's closed-graph claim is supported.

`repoRefValue` reaches `core.ArtifactRef.String()` per N.4 line 133 — also closed at `core`. Not separately spot-checked by Hylla (transitively confirmed via parent's round-4 walk + AC bullet at line 76).

## 7. Phase G — N.1 cut rationale + N.7.j L2-walk obligation

- 7.1 **N.1 (PLAN.md lines 110-112):** L2 records the LOC analysis for 1.0.3 (~80-100 prod + ~100-150 tests = ~180-250 LOC) approaching the `AGENT_CASCADE_DESIGN.md §2.1` ~200 LOC soft ceiling. Rationale for keeping all 9 symbols in one droplet (tight mutual call graph; splitting fragments test surface and forces an extra `blocked_by`) is concrete and references actual call relationships (`RepoScopeFilter` → `JoinFilterClauses` + `RepoBranchFilter` + `RepoRefValue`; `RootNodeFilter` → `JoinFilterClauses` + `RepoScopeFilter` + `SnapshotVersionFilter`; `SnapshotVersionFilter` → `LatestVersionFilter` → reads `OpenVersionEnd`). All confirmed against parent's round-4 walk.
- 7.2 **N.7.j L2-walk obligation (parent line 282):** L2 PLAN.md N.4 (lines 127-136) documents the walk explicitly: "Walked closed transitive call graph from each L1-named symbol via `hylla_node_full` against snapshot 3 (commit `497048e3bc7e62fb1ec005ec5fc60ee59e2ebe61`)." Lists the 17 walked symbols by name (parsers, normalize, four traversal-filter pieces, six DQL primitives, the const, plus field accessors via direct Read). Explicitly enumerates within-1.0 discoveries (E3-class, absorbed) and cross-sub-drop discoveries ("NONE"). Walk methodology meets parent's N.7.j L2 obligation: full file-read access + closed transitive walk + explicit cross-sub-drop fan-out audit. PASS.

## 8. Phase H — 1.0.3 sizing fallback

L2 PLAN.md N.1 (lines 110-112) documents the fallback split explicitly: "leaves" (`JoinFilterClauses`+`OpenVersionEnd`+`LatestVersionFilter`+`SnapshotVersionFilter`+`SourceScopeFilter`+`RepoBranchFilter`+`RepoRefValue`) → 1.0.3a; "composers" (`RepoScopeFilter`+`RootNodeFilter`) → 1.0.3b. Documented "so the L2 falsification round can attack both options on equal footing." The split aligns with the call-graph leaf/composer boundary verified in Phase G. The fallback is concrete and unblocks an L2 falsification challenge if needed. PASS.

Minor observation (not a finding): the fallback puts `LatestVersionFilter` in the "leaves" bucket even though it reads `OpenVersionEnd` — both move together so the bucket stays self-contained. The text bundles `LatestVersionFilter` with the leaves rather than with composers; this is internally consistent.

## 9. Phase I — Memory + adjacent

- 9.1 **Pure-additive invariant (parent N.2):** L2 N.7 (lines 167-169) reaffirms NO modifications to `internal/cli/mcp_tools.go` / `mcp_nav.go` / `mcp_queries.go` / `mcp_refs.go` allowed, and explicitly tells builders to "trip both build-QA and the parent N.2 invariant — escalate immediately" if they touch those files. Drop-1 SKETCH §6.1 + parent N.3 forbid behavior change; pure refactor is correctly preserved.
- 9.2 **DROP_2 cross-impact:** none expected (Drop 1 is foundation; Drop 2 stdio transport sits on top). L2 PLAN.md does not introduce any cross-drop coupling.
- 9.3 **No `Service` struct / DI surface:** L2 N.3 (line 124) explicitly forbids it — "Builders MUST NOT introduce a struct wrapper "for testability" or "for symmetry with the typed services" — the parent's design call is settled." Matches parent N.1 R2.5 utility-vs-typed-service distinction (parent line 213).
- 9.4 **No v2 naming / `_BLOCKERS.toml` schema concerns:** all sibling-blocker entries use the canonical `[[blockers]]` table-array shape per WORKFLOW.md.
- 9.5 **No `mage install` / raw `go test` directives anywhere in plan:** N.6 line 165 calls them out explicitly as forbidden.
- 9.6 **Verification target:** every droplet uses `mage checkPkg internal/service/scope`, the per-package gate per CLAUDE.md. Drop-end `mage check` runs from the parent's Phase 6 closeout. Consistent with WORKFLOW.md.

PASS.

## 10. Hylla Feedback

- 10.1 **Query**: `hylla_search_keyword(query="stringField boolField", fields=["content"])` — returned 0 results.
  **Missed because**: package-private symbols (`stringField`, `boolField`) at the `tail_symbol` level were missed by keyword search even with `internal_mode=include_internal` (default). The defaults `visibility_mode=public_only` may also be a contributing factor — these are package-private (`visibility=private` per Hylla's own metadata).
  **Worked via**: direct `Read` of `internal/cli/mcp_nav.go:120-155`.
  **Suggestion**: when `id_search_mode=tail_symbol` is in play, surface package-private blocks transparently at least when `internal_mode=include_internal` is set; or document the default `visibility_mode=public_only` more loudly so QA agents know to flip it.
- 10.2 **Query**: `hylla_search(search_types=["keyword"], query="normalizeTraversalScope traversalFilter inboundPackageTraversalFilter", fields=["content"])` — 0 results.
  **Missed because**: same package-private-symbol gap as above. The three function names are all `visibility=private` in Hylla's metadata.
  **Worked via**: `hylla_node_full` with explicit `node_id=github.com/evanmschultz/hylla/internal/cli/normalizeTraversalScope`. `node_full` returned the full record cleanly.
  **Suggestion**: hybrid keyword search should include private symbols by default when the query terms exactly match a tail_symbol — visibility filtering at search-time is a footgun for refactor-extraction QA work.
- 10.3 **Query**: `hylla_search(search_types=["keyword"], query="latestVersionFilter openVersionEnd snapshotVersionFilter", fields=["content"])` — 0 results.
  **Missed because**: same private-visibility gap.
  **Worked via**: `hylla_node_full` with `node_id=github.com/evanmschultz/hylla/internal/cli/latestVersionFilter`. Worked perfectly — returned the body, callers (6), `code.depends_on` (`openVersionEnd`), and `dependency_relations_project` annotations.
  **Suggestion**: same as 10.1 — a default `visibility_mode=include_private` (or auto-flip when `id_search_mode=tail_symbol` matches) would have eliminated three round-trips here.

Aggregate: 3 misses, all the same root cause (default `visibility_mode=public_only` masking package-private symbols at keyword search even with `internal_mode=include_internal`). `hylla_node_full` consistently delivered when handed the full ID — that path is the QA-agent's reliable foothold.

---

## Summary

PASS — all 9 phases (A-I) clean; verdict ready for orchestrator handoff to Phase 3 (discuss + cleanup) of WORKFLOW.md. No revisions required.

Symbol coverage matrix (21/21):

| Symbol | Droplet | File |
|---|---|---|
| StringField, BoolField | 1.0.1 | field.go |
| ParseArtifactRef, ParseOptionalRepoRef, ParseScopedRepoRef | 1.0.2 | parse.go |
| JoinFilterClauses, RepoBranchFilter, RootNodeFilter, SnapshotVersionFilter, SourceScopeFilter, RepoScopeFilter, RepoRefValue, LatestVersionFilter, OpenVersionEnd | 1.0.3 | filter.go |
| TraversalScopeArtifact, TraversalScopeGlobal, TraversalScopeSource, NormalizeTraversalScope, TraversalFilter, NavTraversalFilter, InboundPackageTraversalFilter | 1.0.4 | traversal.go |
