# Sub-drop 1.0 — PLAN-QA Falsification — Round 1

**Verdict:** pass
**Reviewed plan:** sub-drop 1.0's PLAN.md (L2, post-planner-spawn round 1) at `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md`. L2 picked Cut A (per-source-file) producing 4 droplets: 1.0.1 `field.go` → 1.0.2 `parse.go` → 1.0.3 `filter.go` → 1.0.4 `traversal.go`, all writing to new package `internal/service/scope`, serialized via `blocked_by` chain.

## Counterexamples + attacks

### A1 — `BoolField` AC under-specifies the non-string/non-bool default case (MITIGATED)

**Hypothesis.** Droplet 1.0.1's AC for `BoolField` says "returns `false` for missing/empty, `EqualFold("true")` for string variants" but does not explicitly call out the `default:` arm, which today reads:

```go
default:
    return strings.EqualFold(strings.TrimSpace(fmt.Sprint(typed)), "true")
```

A builder reading only the AC paraphrase could legitimately interpret the function as a 3-case switch (missing / string / bool) and drop the `default` arm because the AC enumerates only those three cases verbatim.

**Evidence.**
- Read `internal/cli/mcp_nav.go:142-155` directly (confirmed via `Read` of the file).
- L2 PLAN.md lines 41-45 — AC text.

**Mitigation.** The AC pins the function with the phrase "semantics identical to today's `internal/cli/mcp_nav.go:142-155` private `boolField`" — the file:line anchor is binding. Builders are required (per project N.7-style invariants) to copy behavior byte-for-byte. The `bool-typed-value passthrough` test case bullet at L2 line 44 forces at least one `case bool` test, which combined with the file:line anchor closes the loop.

**Status.** REFUTED — the file:line anchor is the binding contract; the prose paraphrase is convenience. Recommend a clarifying tweak in the AC text ("`EqualFold('true')` for any non-bool value, including numeric / nil / structured fallback via `fmt.Sprint`") but it is not load-bearing — round-1 build-QA will catch a builder that drops the `default` arm regardless.

### A2 — `OpenVersionEnd` constant declaration drifts from source typing (MITIGATED)

**Hypothesis.** Droplet 1.0.3's AC line 71 declares the export as:

> `OpenVersionEnd int64 = int64(^uint64(0) >> 1)`

But Hylla `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/openVersionEnd` returns `content`:

```go
const openVersionEnd = int64(^uint64(0) >> 1)
```

The source has NO explicit `int64` type before the `=` — the type is implicit via the conversion. L2's AC adds an explicit `int64` type. The exported type is the same in both forms (`int64` typed constant), so callers see no behavior diff, but the source declaration is technically not byte-identical to the AC.

**Evidence.** Hylla `hylla_node_full` content field for `openVersionEnd`.

**Mitigation.** Both forms produce a typed `int64` constant. The "identical behavior" anchor in N.7 holds because the constant value is identical (`MaxInt64`) and the typed-constant kind is identical. Builder may write either form and `mage checkPkg` accepts both. No call site is sensitive to the const declaration syntax.

**Status.** REFUTED — semantic equivalence holds. Recommend the AC drop the redundant `int64` type to mirror source verbatim, but it is style-only.

### A3 — `LatestVersionFilter` content deviation: `OpenVersionEnd` vs `openVersionEnd` (MITIGATED)

**Hypothesis.** L2 spec for `LatestVersionFilter` says it "embeds `OpenVersionEnd` twice" but today's source is:

```go
return fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", openVersionEnd, openVersionEnd)
```

A naive port that writes `OpenVersionEnd` (the new exported name) instead of the lowercase original is correct for the new package, BUT the exact-string assertion in the test — required by AC line 81 ("`LatestVersionFilter` exact-string assertion (uses `OpenVersionEnd`)") — must use the value `9223372036854775807` (MaxInt64), not the symbol name, to assert the exact DQL string. A builder who hardcodes the literal MaxInt64 in the test breaks the link to `OpenVersionEnd`; one who uses `fmt.Sprintf("%d", OpenVersionEnd)` in test setup is fine.

**Evidence.** Hylla `hylla_node_full` content for `latestVersionFilter` and `openVersionEnd`.

**Mitigation.** The AC at line 81 already requires "exact-string assertion (uses `OpenVersionEnd`)" — the explicit "uses `OpenVersionEnd`" phrasing routes the builder toward the symbol-driven assertion, not a hardcoded literal. Build-QA round 1 will catch a builder that hardcodes 9223372036854775807 because the test would not exercise the constant.

**Status.** REFUTED — AC wording closes the gap.

### A4 — Cut A vs per-symbol-cluster — Cut A wins (REFUTED counter-cut)

**Hypothesis.** A per-symbol-cluster cut (e.g. `parsers` / `field-accessors` / `dql-leaves` / `dql-composers` / `traversal-constants+normalize` / `traversal-assemblers`) might give cleaner audit boundaries than per-source-file.

**Evidence.** Examined the call graph via `hylla_node_full` on every named symbol:
- 5 leaves: `joinFilterClauses`, `repoBranchFilter`, `sourceScopeFilter`, `repoRefValue`, `latestVersionFilter` (reads `openVersionEnd`).
- 2 mid: `repoScopeFilter` (calls 3 leaves), `snapshotVersionFilter` (calls `latestVersionFilter`).
- 1 composer: `rootNodeFilter` (calls `repoScopeFilter` + `snapshotVersionFilter` + `joinFilterClauses`).
- 3 traversal assemblers: `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter` — all reach all 3 traversal-scope constants AND most DQL primitives (verified via `code.depends_on`).

**Counter-counter.** A per-symbol-cluster cut would produce 5–6 droplets where Cut A produces 4. Each cluster cut would still serialize via `blocked_by` (same package), giving NO wall-time win. The audit boundary is *worse* in the cluster cut because the DQL primitives + DQL composers + DQL assemblers form one transitive cone that keeps recurring across cluster boundaries. Cut A's file boundary aligns with the natural Go-package convention "one concern per file." Cut A also matches the ports already drawn in the source (`mcp_queries.go` is mostly DQL; `mcp_nav.go` is field accessors; `mcp_tools.go` mixes parse + traversal-scope). L2's cut is ergonomically defensible.

**Status.** REFUTED — Cut A is at least as good as the alternatives. No counter-cut wins on wall-time, audit, or test surface.

### A5 — 1.0.3 sizing — keep-as-one is defensible (REFUTED)

**Hypothesis.** L2 admits 1.0.3 is ~180-250 LOC, near the §2.1 ~200 LOC soft ceiling. Pre-emptive split to 1.0.3a/b would prevent ceiling pressure.

**Evidence.** Measured production LOC via Hylla `hylla_node_full` content fields for the 9 symbols + const:
- `joinFilterClauses` body: 9 lines
- `repoBranchFilter` body: 5 lines
- `sourceScopeFilter` body: 5 lines
- `repoRefValue` body: 1 line
- `repoScopeFilter` body: 4 lines
- `latestVersionFilter` body: 1 line
- `snapshotVersionFilter` body: 4 lines
- `rootNodeFilter` body: 1 line
- `openVersionEnd` const: 1 line
- Total bodies: ~31 LOC.
- Plus 9 signatures + 9 godoc comments + 1 package decl + 5 import lines: ~25 more.
- **Production total: ~55-65 LOC** — substantially LESS than L2's hedged "80-100 LOC."
- Tests: 9 functions × ~12-20 LOC table-driven each → ~108-180 LOC test code.
- **Drop total: ~165-245 LOC** — within §2.1 soft ceiling, no pre-emptive split warranted.

**Counter-counter.** L2's hedge over-estimated production by a factor of ~1.5×. The actual cluster IS small in production code (4-line average body). Splitting into 1.0.3a + 1.0.3b would:
- Add one extra serialized `blocked_by` step (no parallelism gained, package-share rule).
- Fragment test setup (the composer `rootNodeFilter` test would either re-stub leaves OR depend on 1.0.3a being committed first — adding awkwardness).
- Cost an additional builder spawn + QA round.

**Status.** REFUTED — keep as one. The fallback split is documented in N.1 if a build-QA round surfaces an actual sizing problem; pre-emptive split is YAGNI.

### A6 — L2 walk completeness — closed graph confirmed (REFUTED)

**Hypothesis.** L2 might have missed a transitive symbol — particularly within `internal/cli` proper (a private helper one of the 21 symbols reaches that L2 didn't surface).

**Evidence.** Walked `code.depends_on` via `hylla_node_full` on all 21 named symbols + the 3 traversal assemblers + `openVersionEnd`. Edge inventory:
- `parseScopedRepoRef`: deps = `parseOptionalRepoRef`, `core.ArtifactRef`. Closed.
- `parseOptionalRepoRef`: deps = `parseArtifactRef`, `core.ArtifactRef`. Closed.
- `parseArtifactRef`: deps = `core.ArtifactRef`. Closed at module boundary.
- `stringField`/`boolField`: deps = stdlib only. Closed.
- `normalizeTraversalScope`: deps = `traversalScope*` constants only. Closed.
- All DQL primitives: deps = `core.ArtifactRef` + each other (within the named set) + `openVersionEnd`. Closed.
- All 3 traversal assemblers: deps = `normalizeTraversalScope` + DQL primitives + `traversalScope*` constants + `core.ArtifactRef`. Closed.

**Confirmation.** Every transitive `code.depends_on` lands inside the L2-named set OR at `core.ArtifactRef`/`core.ArtifactRef.String` (module-boundary, named in N.4) OR stdlib. NO leakage to `internal/cli` private helpers outside the L2-named set.

**Status.** REFUTED — closed graph confirmed.

### A7 — Symbol count discrepancy — 21 is correct (REFUTED)

**Hypothesis.** Parent says "~16," L2 says 21 — possible over-count.

**Evidence.** Enumerated L2's symbol surface from PLAN.md "Scope" line 19:
1. `ParseScopedRepoRef` 2. `ParseOptionalRepoRef` 3. `ParseArtifactRef`
4. `StringField` 5. `BoolField`
6. `TraversalScopeArtifact` 7. `TraversalScopeGlobal` 8. `TraversalScopeSource`
9. `NormalizeTraversalScope`
10. `JoinFilterClauses` 11. `RepoBranchFilter` 12. `RootNodeFilter` 13. `SnapshotVersionFilter` 14. `SourceScopeFilter` 15. `RepoScopeFilter` 16. `RepoRefValue` 17. `LatestVersionFilter` 18. `OpenVersionEnd`
19. `TraversalFilter` 20. `NavTraversalFilter` 21. `InboundPackageTraversalFilter`

**Confirmation.** Exactly 21 symbols. Parent's "~16" is the tilde-prefixed approximate from a pre-round-4-walk era; L2's 21 is the post-round-4-walk truth (the walk surfaced `LatestVersionFilter` + `OpenVersionEnd` = +2, plus the 3 traversal assemblers were already counted by parent as one cluster).

**Status.** REFUTED — count is correct.

### A8 — Hidden cross-sub-drop dep (REFUTED)

**Hypothesis.** A symbol owned by 1.0 might be reached transitively by a symbol owned by 1.3 (refs) / 1.4 (nav) / etc. in a way L2 missed.

**Evidence.** Walked `callers` (reverse edges) on every 1.0 symbol via `hylla_node_full`. All callers are either:
- handlers in `mcp_tools.go` (1.8 territory — handler rewire);
- DQL builders / refs helpers in `mcp_queries.go` / `mcp_refs.go` / `mcp_logical_traversal.go` (1.3, 1.4, 1.5 territories — they will IMPORT 1.0 in their own builds);
- TUI methods in `tui_adapter.go` (1.9 territory — TUI rewire);
- `update.go` callsite (1.10 territory — CLI rewire);
- tests (`mcp_queries_test.go`, `mcp_tools_test.go` — stay attached to current originals per N.2 pure-additive).

The reverse-edge analysis confirms: 1.0 has NO outbound dependency on 1.3/1.4/1.5/1.7/1.8/1.9/1.10 territory. The flow is one-way: downstream sub-drops import 1.0; 1.0 imports nothing from them. NO escalation.

**Status.** REFUTED.

### A9 — Required-attack family: `_BLOCKERS.toml` / PLAN.md drift (REFUTED)

**Hypothesis.** PLAN.md `Blocked by:` bullets and `_BLOCKERS.toml` `[[blockers]]` rows must agree.

**Evidence.** Compared PLAN.md droplet rows (lines 38-106) with `_BLOCKERS.toml` (lines 16-29):
- Droplet 1.0.1: PLAN.md says "Blocked by: —"; TOML has no entry. Match (TOML omits unblocked nodes per N.5 / WORKFLOW.md convention).
- Droplet 1.0.2: PLAN.md "Blocked by: 1.0.1"; TOML `node = "1.0.2", blocked_by = ["1.0.1"]`. Match.
- Droplet 1.0.3: PLAN.md "Blocked by: 1.0.2"; TOML `node = "1.0.3", blocked_by = ["1.0.2"]`. Match.
- Droplet 1.0.4: PLAN.md "Blocked by: 1.0.3"; TOML `node = "1.0.4", blocked_by = ["1.0.3"]`. Match.

**Status.** REFUTED — perfect drift-free match.

### A10 — Required-attack family: cycles in `blocked_by` (REFUTED)

**Hypothesis.** The 4-node graph might contain a cycle.

**Evidence.** Linear chain `1.0.1 → 1.0.2 → 1.0.3 → 1.0.4`. DAG. No back-edges.

**Status.** REFUTED.

### A11 — Required-attack family: missing `blocked_by` between droplets sharing a file/package (REFUTED)

**Hypothesis.** All 4 droplets share package `internal/service/scope`. Per AGENT_CASCADE_DESIGN.md §2.2, they MUST serialize.

**Evidence.** Chain `1.0.1 → 1.0.2 → 1.0.3 → 1.0.4` is a strict total order. Every droplet has every prior droplet as a transitive blocker. No two droplets are in parallel.

**Status.** REFUTED — chain is correct and complete.

### A12 — §8 LOCKED inputs leak (REFUTED — N/A)

**Hypothesis.** Drop 1 is pure refactor; no §8 references should appear in 1.0 scope.

**Evidence.** Read all of L2 PLAN.md (170 lines). No mention of §8, no LOCKED-input references, no test_mode / visibility_mode / id_search_mode parameter leakage from §8.

**Status.** REFUTED — N/A; §8 is not in scope.

### A13 — Memory rules: `v1` / `v2` / version naming (REFUTED — N/A)

**Hypothesis.** Package or symbol naming might violate version-suffix rules.

**Evidence.** Package is `internal/service/scope` (no version suffix). Symbol names: `JoinFilterClauses`, `RepoBranchFilter`, etc. No `v1`/`v2`/`Version` suffix anywhere.

**Status.** REFUTED — N/A.

### A14 — `traversalFilter` vs `navTraversalFilter` byte-equality claim (CONFIRMED — but L2 spec ALREADY accommodates) — REFUTED

**Hypothesis.** L2 spec line 101 says `NavTraversalFilter` "is byte-identical to `traversalFilter` per Hylla `content` field; verify equality during build, do not introduce a behavior diff." If the bodies were NOT byte-identical, builders would silently introduce a diff.

**Evidence.** Compared `content` fields from `hylla_node_full` on `traversalFilter` and `navTraversalFilter`. Body texts are character-for-character identical (same switch shape, same `joinFilterClauses` arg order, same fallback to `rootNodeFilter`).

**Status.** REFUTED — L2's byte-identity claim is verified true; the explicit "verify equality during build" guidance is correct safety scaffold.

### A15 — `inboundPackageTraversalFilter` `Source` arm differs from `traversalFilter` (REFUTED — already documented)

**Hypothesis.** L2 spec says `InboundPackageTraversalFilter`'s `Source` arm calls `JoinFilterClauses(SourceScopeFilter, RepoBranchFilter, SnapshotVersionFilter)` "(no fallback)" while `TraversalFilter`'s `Source` arm DOES fall back to `RootNodeFilter` if join is empty.

**Evidence.** From `hylla_node_full` content:
- `traversalFilter` Source arm: builds filter, checks `if strings.TrimSpace(filter) == ""`, falls back to `rootNodeFilter`.
- `inboundPackageTraversalFilter` Source arm: builds and returns filter directly, NO empty-check fallback.

**Status.** REFUTED — L2 correctly documents the difference. Source ground truth matches L2's spec line 102.

## Required-attack-family results

| Attack | Result |
|---|---|
| 1. Missing `blocked_by` between droplets sharing file/package | REFUTED (A11) |
| 2. Cycles in `blocked_by` | REFUTED (A10) |
| 3. `_BLOCKERS.toml` / PLAN.md drift | REFUTED (A9) |
| 4. Cut A vs alternatives | REFUTED (A4) |
| 5. 1.0.3 sizing | REFUTED (A5) — actual ~165-245 LOC, well within ceiling |
| 6. L2 walk completeness | REFUTED (A6) |
| 7. Per-droplet AC ambiguity / coverage / fallback | REFUTED (A1, A2, A3) — all mitigated by file:line anchors and explicit test bullets |
| 8. Symbol count discrepancy (21 vs ~16) | REFUTED (A7) — 21 is correct |
| 9. Hidden cross-sub-drop dep | REFUTED (A8) |
| 10. §8 LOCKED inputs leak | REFUTED (A12) — N/A for refactor drop |
| 11. Memory rules (v1/v2/version naming) | REFUTED (A13) — N/A |

## Summary

**No CONFIRMED counterexample.** All 15 attempted attacks REFUTE / mitigate. The L2 sub-planner's Cut A decomposition is sound:

- The 4-droplet chain serializes correctly via `blocked_by` (same-package rule).
- The closed call graph is verified — no escalation, no leakage to other sub-drops.
- LOC estimates are conservative (actual ~55-65 production / ~165-245 total for 1.0.3 — comfortably under §2.1 soft ceiling).
- AC text is bound by file:line anchors and "identical to today's" semantics; minor prose looseness in 1.0.1's `BoolField` AC and 1.0.3's `OpenVersionEnd` declaration are style-only and caught at build-QA via the byte-identical-to-source contract.
- `_BLOCKERS.toml` and PLAN.md are drift-free.

Two minor non-blocking recommendations:
- (R1) Tighten 1.0.1 `BoolField` AC text to spell out the `default` arm (`fmt.Sprint(typed)` fallback) — currently relies on file:line anchor only.
- (R2) Drop the redundant `int64` type in 1.0.3 `OpenVersionEnd` AC declaration to mirror source verbatim (`const OpenVersionEnd = int64(^uint64(0) >> 1)`).

Neither is load-bearing; round-1 build-QA enforces semantic equivalence regardless. **Verdict: pass.**

## Hylla Feedback

Two ergonomic gripes worth recording.

### F1 — `visibility_mode` default `public_only` silently hides private functions

**Query.** `hylla_search_keyword` for `parseArtifactRef` and `normalizeTraversalScope` with default args (no `visibility_mode`).
**Missed because.** Default `visibility_mode=public_only` excludes `visibility=private` results. Both functions are private (lowercase Go identifiers), so the search returned zero results despite the targets existing. The schema field `internal: true` and `visibility: "private"` were both set on the targets — the filter matched.
**Worked via.** Re-running the same `hylla_search_keyword` with `visibility_mode: "include_private"` returned the expected 5 / 7 hits respectively.
**Suggestion.** When a `tail_symbol` lookup with `id_search_mode: "tail_symbol"` returns zero results AND the search query is a Go identifier starting with a lowercase letter (the universal Go private-visibility convention), Hylla should auto-retry with `include_private` and surface a one-line note in the response (`note: "expanded to include_private because lowercase identifier matched zero public results"`). Alternatively: change the default to `include_private` for tail_symbol searches against a Go artifact, since the lowercase/uppercase distinction is already a strong signal. Today's silent zero-result is the worst UX — it implies the symbol does not exist when in fact it is just filtered out.

### F2 — `hylla_node_full` requires fully-qualified ID, no fuzzy resolution

**Query.** Wanted to fetch `parseArtifactRef`'s node by tail_symbol; had to first do `hylla_search_keyword` with `include_private` to get the full ID `github.com/evanmschultz/hylla/internal/cli/parseArtifactRef`, then pass it to `hylla_node_full`.
**Missed because.** `hylla_node_full` accepts only `node_id` (full stable ID). For falsification work where the agent has a symbol name in a spec but not its full path, this is a 2-call dance.
**Worked via.** Two-call pattern: `hylla_search_keyword` first, copy ID into `hylla_node_full`.
**Suggestion.** Add a `tail_symbol` + `artifact_ref` shortcut to `hylla_node_full` (or a sibling `hylla_node_by_symbol` tool) that resolves tail_symbol → full ID internally, with a disambiguation error if multiple match. This would cut a large fraction of falsification-pass tool calls in half.
