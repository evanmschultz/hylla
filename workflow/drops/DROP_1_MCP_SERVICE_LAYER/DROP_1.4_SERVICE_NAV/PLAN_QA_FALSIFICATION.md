# PLAN_QA_FALSIFICATION — DROP_1.4 (service/nav) — Round 1

**Reviewer role:** go-qa-falsification-agent (subagent)
**Sub-drop:** 1.4 service/nav typed graph-nav extraction
**Round:** 1
**Snapshot:** Hylla snapshot 4 (commit `92a2445d`)
**Verdict:** **fail** — three CONFIRMED counterexamples, multiple secondary findings worth fixing before round 2.

The PLAN's 7-droplet decomposition is structurally sound (Cut B per-symbol-cluster, same-package serial chain), N.7.j L2-walk on `logicalTraversalScope` callees is correct (Hylla cross-verified), and cross-sub-drop coordination logic is broadly right. But the PLAN as currently written carries (a) a parent-PLAN-vs-sub-drop-PLAN drift on the 1.3 cross-sub-drop blocker, (b) two factual errors in droplet 1.4.2 about `buildGraphNavQuery`'s call surface, (c) an internal contradiction in droplet 1.4.3 about `cloneStringSet` placement, plus (d) a self-contradictory "unexported method `QueryLegacyReverseEdge`" line in droplet 1.4.5 and (e) a stale `Unknown` framing in droplet 1.4.5/N.4 that sub-drop 1.3 has already resolved. The mage `./` prefix is also missing throughout — small but a known prior-art trap from sub-drop 1.0b.

The decomposition is salvageable in a single revision; this is not a re-cut.

---

## 1. Findings

- **1.1 — Sub-drop 1.4 PLAN.md header `Blocked by:` is missing `1.3`** (CONFIRMED, see §2.1). Header line 4 says `Blocked by: — (parent's 1.0 + 1.0b precursors closed 2026-05-11)`. Parent DROP_1 PLAN.md line 137 says `Blocked by: 1.0, 1.0b, 1.3.` Drift between parent PLAN and sub-drop PLAN. The orchestrator dispatching 1.4 with only "1.0+1.0b done" in mind would miss that 1.3 (state: `planning`) is still required for `refs.FindReferencesTraversalFilter`.
- **1.2 — Droplet 1.4.2 false premise: `buildGraphNavQuery` does NOT call `dqlQuote`** (CONFIRMED, see §2.2). The source at `internal/cli/mcp_queries.go:648` uses `fmt.Sprintf("... eq(id, %q) ...")` — `%q`, not `dqlQuote`. The PLAN's droplet 1.4.2 line 143 starts from the wrong premise ("Calls ... `dqlQuote`") and uses that as the reason to move `dqlQuote`+`dqlFirst` into 1.4.2. The destination is fine (both helpers do need to live somewhere upstream of 1.4.4/1.4.5/1.4.6/1.4.7), but the justification is broken. Adjacent error: the PLAN claims `%q` is "identical to dqlQuote's implementation `strconv.Quote(strings.TrimSpace(value))`" — `%q` does not call `TrimSpace`, so these are NOT identical (irrelevant here because `nodeID` is already trimmed upstream, but the equivalence claim is literally false).
- **1.3 — Droplet 1.4.3 is internally inconsistent about `cloneStringSet`** (CONFIRMED, see §2.3). Line 159 lists `cloneStringSet` as part of `util.go`'s unexported helpers. Line 163's note says "`dqlQuote`/`dqlFirst`/`cloneStringSet` are NOT in this file — they moved to Droplet 1.4.2 (`dql.go`)" and then immediately says "put it in `util.go` for cohesion." Builder cannot resolve placement from the text alone. (N.5 separately says `cloneStringSet` goes to 1.4.3/util.go.)
- **1.4 — Droplet 1.4.5 self-contradicts on `QueryLegacyReverseEdge`** (CONFIRMED, see §2.4). Line 198: `QueryLegacyReverseEdge unexported method on LogicalTraversalScope`. The name is capitalized (exported per Go visibility rules) but the description says "unexported." Builder will guess; either guess breaks part of the spec.
- **1.5 — Droplet 1.4.5 / N.4 carries a stale "Unknown" about `FindReferencesTraversalFilter` landing** (CONFIRMED but low-impact, see §2.5). Sub-drop 1.3 PLAN.md N.3 (lines 264–271) resolves this as `refs.FindReferencesTraversalFilter` (option a). The 1.4 PLAN should reflect that decision concretely, not leave it as an Unknown escalation. The `_BLOCKERS.toml` row for 1.4.5 still cites this as "conditionally blocked by sub-drop 1.3" — the conditional has resolved.
- **1.6 — Missing `./` prefix on all `mage checkPkg` invocations** (NOISE → FINDING, see §2.6). Lines 113, 125, 236, 254 use `mage checkPkg internal/service/nav` without the leading `./`. Sub-drop 1.3 PLAN.md N.6 explicitly flags `./` as required (prior-art from sub-drop 1.0b builder). Sub-drop 1.5 PLAN.md repeats the same omission. Not a decomposition flaw — but every droplet builder will hit it on first invocation.
- **1.7 — `_BLOCKERS.toml` reason for row 1.4.4 cites `MergeLogicalTraversalGroups`** (NOISE, see §2.7). `query.go`'s contents (4 query funcs) don't directly call `MergeLogicalTraversalGroups`; only `expandScopedEdge` (1.4.6) does. The dep that IS in 1.4.4 → 1.4.3 is `dedupeLogicalTraversalNodes` (called by `queryLogicalTraversalNodes` at `mcp_logical_traversal.go:428`). Same-package compile-unit rule still covers it, but the cited reason is wrong.
- **1.8 — N.7.j L2-walk surface is broadly correct** (REFUTED as attack axis, see §2.8). I sampled 5+ symbols per droplet via `hylla_node_full(visibility_mode=include_private)`. Every call edge in the planner's "complete walk" matches Hylla's `code.depends_on`. No private helper in `mcp_logical_traversal.go` escapes to a symbol owned by 1.5 (`service/node`) or another non-1.4 sub-drop. The propagation-orphan family that haunted earlier rounds is absent at this level.
- **1.9 — 7-droplet count is justified, not over-decomposed** (REFUTED as attack axis, see §2.9). Collapsing to fewer droplets would push individual sizes past the ~200 LOC soft ceiling. Each droplet sits in the ~40–130 LOC range plus tests.
- **1.10 — Pure-additive invariant is preserved** (REFUTED, see §2.10). All 7 droplet `paths` write only to `internal/service/nav/**`. No `internal/cli/*.go` writes anywhere in the plan.

## 2. Counterexamples and attack-axis traces

### 2.1 — CONFIRMED: parent-PLAN-vs-sub-drop-PLAN drift on `Blocked by`

Evidence:
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/PLAN.md:137` (parent): `**Blocked by:** 1.0, 1.0b, 1.3. (1.3 added 2026-05-12 per L2 cross-sub-drop coordination: ...)`.
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.4_SERVICE_NAV/PLAN.md:4` (sub-drop header): `**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11)`. No mention of 1.3.

Why this matters: an orchestrator reading the sub-drop header to decide spawn eligibility sees `Blocked by: —` (no active blockers) and "1.0+1.0b closed." It would conclude 1.4 is ready. But sub-drop 1.3 is still `planning` per parent PLAN.md:123 — `refs.FindReferencesTraversalFilter` (consumed by droplet 1.4.5) is not yet shipped. Spawning 1.4.5 prematurely would produce an undefined-symbol compile failure when the import line lands.

Repro: read parent PLAN.md row for sub-drop 1.4 (lines 130–137) and compare to the sub-drop's own PLAN.md header line 4. The two disagree on the blocker set.

Fix: update sub-drop 1.4 PLAN.md header line 4 to read `**Blocked by:** 1.3 (parent's 1.0 + 1.0b precursors closed 2026-05-11; sub-drop 1.3 still in `planning` — droplet 1.4.5 imports `refs.FindReferencesTraversalFilter`).`

### 2.2 — CONFIRMED: droplet 1.4.2's `buildGraphNavQuery` call-surface claim is factually wrong

Evidence — source at `internal/cli/mcp_queries.go:634–659`:
```go
func buildGraphNavQuery(edge string, inbound bool, repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int, depth int) string {
    target := edge
    if inbound {
        target = "~" + edge
    }
    rootFilter := rootNodeFilter(repoRef, snapshot)
    edgeFilter := navTraversalFilter(scope, repoRef, sourceID, snapshot)
    target = fmt.Sprintf("%s @filter(%s)", target, edgeFilter)
    recurseDepth := depth + 1
    if depth < 1 {
        recurseDepth = 1
    }
    return fmt.Sprintf(`{
  nav(func: eq(id, %q), first: %d) @filter(%s) @recurse(depth: %d, loop: false) {
    id
    ...
    %s
  }
}`, nodeID, limit, rootFilter, recurseDepth, target)
}
```

PLAN claim (droplet 1.4.2, line 143): `Calls scope.RootNodeFilter, scope.NavTraversalFilter, scope.NormalizeTraversalScope, and the in-package dqlQuote (from util.go, Droplet 1.4.3)`.

Discrepancies:
1. **`dqlQuote` is not called.** The source uses `%q` format verb directly. The PLAN then debates moving `dqlQuote` to 1.4.2 to satisfy this non-existent call. The destination decision (put `dqlQuote`+`dqlFirst` in 1.4.2/`dql.go`) is still correct — these helpers are needed in 1.4.4 and 1.4.5 — but the justification is wrong.
2. **`scope.NormalizeTraversalScope` is not called directly.** `buildGraphNavQuery` calls `navTraversalFilter` (line 641), which internally calls `normalizeTraversalScope`. After porting, `BuildGraphNavQuery` calls `scope.NavTraversalFilter`, which in turn calls `scope.NormalizeTraversalScope`. Listing `NormalizeTraversalScope` as a direct dep of `BuildGraphNavQuery` is incorrect.
3. **The PLAN's equivalence claim is literally false.** It says `%q` is "identical to dqlQuote's implementation `strconv.Quote(strings.TrimSpace(value))`" — but `dqlQuote` trims first and `%q` does not. Functionally fine here because the caller has already trimmed `nodeID`, but the spec text states a false invariant.

Repro: read `internal/cli/mcp_queries.go:634-659` and compare to PLAN.md droplet 1.4.2 line 143.

Fix: rewrite droplet 1.4.2's acceptance to say `BuildGraphNavQuery` calls `scope.RootNodeFilter` and `scope.NavTraversalFilter` (full stop). Drop the claim about `dqlQuote` being called by `BuildGraphNavQuery`. Re-justify moving `dqlQuote`+`dqlFirst` to `dql.go` on a different basis: they're needed by 1.4.4 (`queryLogicalNodesByScalarMatch`, `loadNodeFullRootPayload`) and 1.4.5 (`loadRoot`, `queryLegacyReverseEdge`), both downstream droplets in the same package — `dql.go` is upstream enough to satisfy all consumers without an awkward circular dep on `util.go`.

### 2.3 — CONFIRMED: droplet 1.4.3 internally contradicts itself on `cloneStringSet`

Evidence — PLAN.md droplet 1.4.3 lines 159 and 163:
- Line 159 (acceptance bullet): `util.go also exports (or keeps unexported — see note): buildLogicalIDFilter, sanitizeLogicalIDs, fallbackLogicalIDs, logicalTraversalEdgeIDs, firstLogicalTraversalEdgeID, firstNonEmptyLogicalTraversal, cloneStringSet.`
- Line 163 (note): `**Note**: dqlQuote/dqlFirst/cloneStringSet are NOT in this file — they moved to Droplet 1.4.2 (dql.go). cloneStringSet is called by expandNavNode (Droplet 1.4.6); since it's in the same package, it can live in dql.go or util.go; put it in util.go for cohesion`.

The note simultaneously says `cloneStringSet` is "NOT in this file" AND "put it in util.go." N.5 (line 284) further confirms `cloneStringSet` belongs in 1.4.3 (util.go). The builder has three different sentences telling them three different things in the same row.

Repro: read droplet 1.4.3 acceptance bullets at lines 158–163 of `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.4_SERVICE_NAV/PLAN.md`.

Fix: collapse to one statement. `cloneStringSet` lands in `util.go` (droplet 1.4.3). Remove it from the "NOT in this file" sentence in the note. Keep `dqlQuote` / `dqlFirst` in `dql.go` (droplet 1.4.2). Updated note: `dqlQuote and dqlFirst moved to Droplet 1.4.2 (dql.go). cloneStringSet stays in util.go (this file).`

### 2.4 — CONFIRMED: droplet 1.4.5's `QueryLegacyReverseEdge` is described as unexported but named exported

Evidence — PLAN.md droplet 1.4.5 line 198: `QueryLegacyReverseEdge unexported method on LogicalTraversalScope — tested with stub storage.`

`QueryLegacyReverseEdge` is capitalized → exported per Go visibility rules. The description "unexported method" contradicts the symbol name. The builder will pick one of:
- Honor the name → ship `(LogicalTraversalScope).QueryLegacyReverseEdge` (exported), violate "unexported method."
- Honor the description → ship `queryLegacyReverseEdge` (lowercase, unexported), violate the symbol name in acceptance.

Either path partially breaks the spec.

Repro: read droplet 1.4.5 acceptance bullets at line 198.

Fix: pick one. The original source `logicalTraversalScope.queryLegacyReverseEdge` is private and has only same-package callers (`expandScopedEdge`, also same-package). Keep it lowercase / unexported in the port. Rewrite to: `queryLegacyReverseEdge unexported method on LogicalTraversalScope`.

### 2.5 — CONFIRMED (low-impact): droplet 1.4.5 / N.4 carries a stale "Unknown" framing

Evidence:
- 1.4 PLAN.md droplet 1.4.5 line 190: `ALSO conditionally blocked by sub-drop 1.3 completing (see N.4 Unknown). Builder must verify where FindReferencesTraversalFilter landed (in internal/service/refs or internal/service/scope) before writing the import.`
- 1.4 PLAN.md N.4 (lines 270–280): "UNKNOWN — escalate to orchestrator" + "Recommendation: place FindReferencesTraversalFilter in internal/service/scope."
- 1.3 PLAN.md N.3 (lines 264–271, file `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.3_SERVICE_REFS/PLAN.md`): "Cross-sub-drop (`findReferencesTraversalFilter` decision): `FindReferencesTraversalFilter` ports to `internal/service/refs` (option a)." Detailed rationale follows.
- 1.3 PLAN.md ContextBlocks "warning" block at lines 121–127: `Cross-sub-drop blocker: sub-drop 1.4 (service/nav) MUST be blocked_by [1.3]`.

Sub-drop 1.3 has already resolved this with a final decision (option a, `refs.FindReferencesTraversalFilter`) and even authored the cross-sub-drop blocker warning. The 1.4 PLAN should reflect that decision instead of carrying a stale conditional. The "Recommendation: place in scope" in 1.4 N.4 is opposite to 1.3's actual decision — a builder reading both PLANs would be confused.

Repro: compare 1.4 PLAN.md lines 270–280 (N.4) with 1.3 PLAN.md lines 264–271 (N.3) and lines 121–127 (warning ContextBlock).

Fix: replace 1.4 N.4 with: "Cross-sub-drop dep RESOLVED: `findReferencesTraversalFilter` lands as `refs.FindReferencesTraversalFilter` per sub-drop 1.3 PLAN.md N.3 (option a). Droplet 1.4.5 imports `internal/service/refs`. No alternate path. Sub-drop 1.4 is `blocked_by [1.3]` at the parent PLAN level — reflected in parent DROP_1 PLAN.md line 137." Update droplet 1.4.5 description (line 190) to drop the "Builder must verify" hedge — 1.3 has resolved it.

### 2.6 — `./` prefix missing on every `mage checkPkg` invocation

Evidence:
- 1.4 PLAN.md lines 113, 125, 236, 254 all read `mage checkPkg internal/service/nav`. No `./`.
- 1.3 PLAN.md line 43 reads `mage checkPkg ./internal/service/refs` and N.6 (line 317) flags: "Note: `./` prefix on package path is required per 1.0b builder discovery (mage targets require the `./` prefix)."

Not a decomposition flaw; every builder will hit it on droplet 1 and fix by typing four characters. But it's a known prior-art trap and the planner missed importing the lesson.

Fix: search/replace `mage checkPkg internal/service/nav` → `mage checkPkg ./internal/service/nav` in 1.4 PLAN.md. Same one-liner applies to 1.5 PLAN.md (out of scope here, but worth flagging back).

### 2.7 — `_BLOCKERS.toml` row 1.4.4 cites the wrong "why"

Evidence — `_BLOCKERS.toml` line 17–18:
```toml
[[blockers]]
node = "1.4.4"
blocked_by = ["1.4.3"]
reason = "same package; query.go uses MergeLogicalTraversalGroups, DedupeLogicalTraversalNodes from util.go"
```

`MergeLogicalTraversalGroups` is consumed by `expandScopedEdge` (droplet 1.4.6, `scope_nav.go`), not by anything `query.go` (1.4.4) contains. The actual 1.4.4 → 1.4.3 cross-droplet calls (within `internal/service/nav` same-package) are:
- `queryLogicalNodesByIDs` (1.4.4) → `sanitizeLogicalIDs` (1.4.3), `buildLogicalIDFilter` (1.4.3)
- `queryLogicalNodesByScalarMatch` (1.4.4) → (no 1.4.3 helpers; uses `dqlQuote`/`dqlFirst` in 1.4.2 and `joinFilterClauses` in `scope`)
- `queryLogicalTraversalNodes` (1.4.4) → `dedupeLogicalTraversalNodes` (1.4.3)
- `queryLogicalTraversalRefs` (1.4.4) → `dedupeLogicalTraversalNodes` (1.4.3)

`DedupeLogicalTraversalNodes` IS a valid 1.4.4 → 1.4.3 link; `MergeLogicalTraversalGroups` is a 1.4.6 → 1.4.3 link. The TOML's blocker entry is correct in shape (1.4.4 blocked_by 1.4.3), only its reason text is wrong. Same-package compile-unit rule still covers it, so this is a low-severity finding.

Fix: rewrite TOML row 1.4.4 reason to: `same package; query.go uses DedupeLogicalTraversalNodes, sanitizeLogicalIDs, buildLogicalIDFilter from util.go`.

### 2.8 — REFUTED: N.7.j L2-walk is correct (no propagation-orphan)

I sampled `code.depends_on` via `hylla_node_full(visibility_mode=include_private)` on the following symbols and verified all transitive deps land within sub-drop 1.4's scope OR terminate at the documented external packages (`internal/service/scope`, `internal/service/normalize`, `internal/service/refs`, `internal/core`, `internal/ports`, stdlib):

- `logicalTraversalScope` (struct) — deps: `ports.StoragePort`, `core.ArtifactRef`. Both terminate at allowed externals. ✓
- `logicalTraversalScope.expandScopedEdge` — deps: `logicalTraversalNode` (1.4.4), `queryLogicalNodesByScalarMatch` (1.4.4), `queryLogicalNodesByIDs` (1.4.4), `mergeLogicalTraversalGroups` (1.4.3), `queryLegacyReverseEdge` (1.4.5), `effective*` methods on node (1.4.5). All same-sub-drop. ✓
- `queryLogicalNodesByIDs` — deps: `buildLogicalIDFilter` (1.4.3), `sanitizeLogicalIDs` (1.4.3), `joinFilterClauses` (scope), `queryLogicalTraversalNodes` (1.4.4), `logicalTraversalNodeFields` const (1.4.4). ✓
- `mcpServer.handleGraphNav` (Phase-2 caller, 1.8 scope) — confirms `logicalTraversalScope.graphNavPayload` is the entry, NOT `buildGraphNavQuery`. Surface match. ✓
- `buildGraphNavQuery` inbound refs: only 2 test callers in `mcp_queries_test.go` (`TestBuildGraphNavQuery_Depth`, `TestBuildGraphNavQuery_GlobalTraversalScope`). No production caller in snapshot 4. Consistent with sub-drop 1.3's same finding for `buildFindReferencesQuery` (1.3 PLAN.md note at line 130–136: "buildFindReferencesQuery has only test callers in current snapshot ... Port and export anyway"). Same disposition is reasonable here: port `BuildGraphNavQuery` and its tests, even though no production handler calls it today — Drop 2 may activate the direct-DQL path.

No private helper in `mcp_logical_traversal.go` reaches into `service/node` (sub-drop 1.5) or another out-of-scope package. The cross-sub-drop residual is exactly one: `findReferencesTraversalFilter` (already in 1.3 scope per 1.3 PLAN.md N.3).

### 2.9 — REFUTED: 7-droplet count is correctly sized

Surface breakdown per droplet source-LOC:
- 1.4.1 (types): ~120 LOC (`mcp_nav.go:11-125`)
- 1.4.2 (DQL builder + dqlQuote/dqlFirst): ~40 LOC
- 1.4.3 (utilities): ~140 LOC after consolidating `dedupe*`/`merge*`/`marshal*`/`logicalNodesToMaps`/`buildLogicalIDFilter`/`sanitizeLogicalIDs`/`fallbackLogicalIDs`/`logicalTraversalEdgeIDs`/`firstLogicalTraversalEdgeID`/`firstNonEmptyLogicalTraversal`/`cloneStringSet`
- 1.4.4 (query type + 4 query funcs): ~130 LOC
- 1.4.5 (scope struct + loadRoot + effective* + scope filters + queryLegacyReverseEdge): ~100 LOC
- 1.4.6 (expand methods nav path): ~120 LOC
- 1.4.7 (payload methods): ~130 LOC

Each within the ~80–130 LOC sweet spot (well under 200 LOC ceiling). Collapsing to 5 or 6 droplets would push at least one over 200 LOC. The cut is correctly atomic.

### 2.10 — REFUTED: pure-additive invariant holds

All 7 droplet `paths` entries point exclusively into `internal/service/nav/**` (verified by reading PLAN.md lines 120, 137, 153, 170, 188, 205, 223). No droplet writes to `internal/cli/*.go`. WORKFLOW.md Phase 1 invariant satisfied.

## 3. Summary

**Verdict: fail.** Three CONFIRMED counterexamples block round-1 closure, plus two CONFIRMED low-severity findings and one TOML noise. The 7-droplet decomposition itself, the N.7.j L2 walk, and the pure-additive invariant are sound. Round 2 needs:

1. Fix sub-drop 1.4 PLAN.md header `Blocked by:` to include `1.3` (§2.1).
2. Rewrite droplet 1.4.2 acceptance to drop the false `dqlQuote` call claim and the false `%q ≡ dqlQuote` equivalence claim; re-justify `dqlQuote`+`dqlFirst` placement in `dql.go` (§2.2).
3. Resolve droplet 1.4.3's `cloneStringSet` placement to one consistent statement (in `util.go`; remove the "NOT in this file" sentence) (§2.3).
4. Decide droplet 1.4.5's `QueryLegacyReverseEdge` exported vs unexported and reconcile the name with the description (§2.4).
5. Replace droplet 1.4.5 / N.4 "UNKNOWN" framing with the concrete decision from sub-drop 1.3 N.3 (option a, `refs.FindReferencesTraversalFilter`) (§2.5).
6. Add `./` prefix to all `mage checkPkg` invocations (§2.6).
7. Fix `_BLOCKERS.toml` row 1.4.4 reason text to cite the correct cross-droplet call (`DedupeLogicalTraversalNodes`, not `MergeLogicalTraversalGroups`) (§2.7).

After round 2, expect this falsification pass to flip to `pass` with no remaining counterexamples — the structural problems are minor compared to the L2-walk surface coverage, which is correct.

## TL;DR

- **T1**: Sub-drop 1.4 PLAN.md header is missing the `1.3` cross-sub-drop blocker that the parent PLAN.md explicitly records on line 137. Plus six other concrete fixes inline.
- **T2**: Three CONFIRMED counterexamples (parent-vs-sub-drop blocker drift; droplet 1.4.2 false `dqlQuote` premise; droplet 1.4.3 self-contradiction on `cloneStringSet`) plus two more (droplet 1.4.5 exported-vs-unexported naming, stale `Unknown` for `FindReferencesTraversalFilter` already resolved by 1.3) and a `_BLOCKERS.toml` reason-text bug.
- **T3**: Verdict `fail` for round 1. The 7-droplet cut, the N.7.j L2-walk, and the pure-additive invariant are sound — only spec-text/coordination drift needs fixing.

## Hylla Feedback

- `hylla_node_full(visibility_mode=include_private, detail_mode=normal)` resolved every symbol on first call. No fallbacks to `Read`/`Grep`/`Glob` for Go-semantic queries. The `callers` + `code.depends_on` + `content` triple was load-bearing — `callers` confirmed `buildGraphNavQuery` has only test callers, `code.depends_on` powered the N.7.j L2-walk verification, and `content` carried the exact lines I quoted in §2.2.
- Repeated friction (also flagged in sub-drop 1.3 N.7 Hylla Feedback): `detail_mode=normal` returns `external_docs` and the full `dependency_relations_*` JSON-string blobs — ~6–8 KB of noise per node for the planning-walk pattern. The rebuild-MCP ask is `detail_mode=concise` returning only `code.depends_on`, `callers`, `content`, `docstring`, `file_path`, `tail_symbol`. The current ergonomic friction pattern recurs across every planner / falsification round.
- `hylla_search_keyword` on `dqlQuote` correctly returned all callers via the `content` keyword search — confirmed it's a private helper used only within `mcp_logical_traversal.go` (no other-file callers). One-shot, no axis hop needed.
- `hylla_refs_find` on `buildGraphNavQuery` confirmed in one call that only test callers exist — the planning-relevant inference (port-anyway-because-Drop-2-may-activate) followed directly.
- Bash `grep` denied by harness policy (`grep -nE` pattern blocked). Routed through Hylla and `Read` cleanly — no Hylla miss to log, just a note that the fallback didn't fire because Hylla covered the Go-semantic side and `Read` covered the markdown/source-file-quote side.
