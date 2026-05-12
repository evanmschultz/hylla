# PLAN_QA_FALSIFICATION — sub-drop 1.1 service/search Round 1

**Verdict:** `pass` — no CONFIRMED counterexamples constructed across attack axes A-F. Five soft findings surfaced for dev review at Phase 3 discussion.

**Reviewed artifact:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/PLAN.md` (3 droplets: 1.1.1 DQL builders + mode-filter cluster; 1.1.2 types + decoder/filter; 1.1.3 executors + RawDQL).
**Sibling planning compared:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/PLAN.md`.
**Evidence sources:** Hylla snapshot 4 (`github.com/evanmschultz/hylla@main`) via `hylla_search_keyword` + `hylla_refs_find`; direct file `Read` of source + sibling plan + scope/normalize package files (Hylla snapshot 4 predates 1.0b commit — confirmed exports via filesystem, see Hylla Feedback section).

---

## Attack axes summary

| Axis | Attack | Verdict | Evidence |
|---|---|---|---|
| A.1 | Missing `blocked_by` between same-package droplets | REFUTED | Serial chain 1.1.1 ← 1.1.2 ← 1.1.3 present in PLAN.md + `_BLOCKERS.toml`. |
| A.2 | Cycles in `blocked_by` | REFUTED | Three-node linear chain; no back-edges. |
| A.3 | `_BLOCKERS.toml` ↔ PLAN.md drift | REFUTED | Both files agree: 1.1.2 blocked_by [1.1.1]; 1.1.3 blocked_by [1.1.2]. |
| B.4 | Hidden caller in another sub-drop's scope | REFUTED | Hylla refs_find on `embeddingPredicate`, `normalizeKeywordFields`, `validateSearchNodeType`, `dgraphTypeForSearch`: callers exclusively `executeKeywordSearch` / `executeVectorSearch` + tests. No callers in `scope` / `normalize` / `artifact` / node / traversal sub-drop surfaces. |
| B.5 | E1 mitigation incomplete (`normalize.SearchSource`) | REFUTED | Filesystem Read of `internal/service/normalize/normalize.go` confirms `SearchSource string` type + `SearchSourceKeyword` + `SearchSourceVector` constants at lines 14-29. |
| B.6 | Missed cross-sub-drop residuals | REFUTED | Plan's N.4 list (`embedQueryText`, `ensureQueryMetadata`, `ensureVectorMetadata`, `normalizeNodeFullDetailMode`, `normalizeDQLVars`, `detectQueryNeeds`, `containsField`, `queryNeeds`) is exhaustive. Hylla refs_find on `normalizeDQLVars` confirms sole prod caller is `handleDQLQuery` (mcp_tools.go) — not search-domain. No 1.1-scoped symbol's `code.depends_on` reaches an unexported `scope` / `normalize` symbol. |
| B.7 | Boundary overlap with sub-drop 1.2 in `mcp_queries.go` | REFUTED | 1.1 owns lines 142, 152, 159, 169, 182, 229, 247, 477, 514, 541, 550, 594. 1.2 owns lines 371-396, 398-406, 408-474, 686-698. Disjoint. |
| C.8 | Line-anchor accuracy | REFUTED (with note) | Spot-checked anchors via Read of `mcp_queries.go` + `mcp_search.go`. All anchors within ±1 line — some point at Godoc-line (e.g. plan says `:229` for `searchModeFilter`; Godoc at 229, func at 230). Acceptable, byte-port intent is clear. |
| C.9 | Coverage threshold ≥ 90% | REFUTED | Every droplet AC cites ≥ 90%. |
| C.10 | Test naming convention `TestFunc_State_Expected` | REFUTED (with cosmetic finding F-5) | 1.1.1 AC#5 + 1.1.3 AC#4 cite the pattern; 1.1.2 AC#5 defers to "per CLAUDE.md § Tests" without restating. |
| C.11 | `./` prefix on mage target | REFUTED | All AC verification bullets cite `mage checkPkg ./internal/service/search` with `./` prefix. |
| D.12 | Over-export of mode-string constants | REFUTED | 1.1.1 AC#3 explicitly declares the 9 constants UNEXPORTED. |
| D.13 | `Service` type design — premature abstraction | SOFT FINDING F-2 | Plan permits "struct or functional wrapper" but no fields enumerated; could be package-level functions. |
| D.14 | Stage-3 helpers should live closer to call site | REFUTED | `embeddingPredicate`, `normalizeKeywordFields`, `trimOuterBraces`, `dgraphTypeForSearch` all have only search-side callers (Hylla refs_find). Belong in `internal/service/search`. |
| E.15 | `internal/cli/*.go` modifications | REFUTED | All three droplets' `Paths:` enumerate only `internal/service/search/**`. PLAN.md N.7 explicitly invariants pure-additive. |
| F.16 | Hylla Feedback substantiveness | REFUTED | Sketch-side `detail_mode=summary` content payload finding is substantive rebuild-MCP friction (search returns truncated content under `detail_mode=summary` which a rebuilder would call a usability bug). |

---

## Counterexamples (CONFIRMED)

None. All hard attacks REFUTED.

---

## Soft findings (design tradeoffs for dev review at Phase 3 discussion)

### F-1 — Private filter helpers omitted from explicit enumeration (severity: low)

`SearchModeFilter` (1.1.1 AC#2) byte-ports from `searchModeFilter` at `mcp_queries.go:230`. That function calls three private callees: `searchVisibilityFilter` (line 202), `searchTestFilter` (line 210), `searchInternalFilter` (line 218). Each has exactly one caller per Hylla refs_find: `searchModeFilter` itself.

The plan does not explicitly list these three in the 1.1.1 AC#2 function-port list. It does describe the path as "mode-filter cluster" (1.1.1 Paths bullet) and the AC#2 phrasing "byte-for-byte semantic port" implicitly bundles transitive private helpers.

**Recommended fix:** Add an explicit private-helper sentence to 1.1.1 AC#3 (or new AC#3a): "`searchVisibilityFilter`, `searchTestFilter`, and `searchInternalFilter` (private, sole-called by `SearchModeFilter`) port as private helpers in `dql.go`." Avoids builder confusion mid-port.

### F-2 — `Service` type may be YAGNI (severity: design tradeoff)

1.1.3 AC#1: "A `Service` type (struct or functional wrapper) is declared with injected deps sufficient to run keyword and vector search without referencing `internal/cli`."

The three exposed methods (`KeywordSearch`, `VectorSearch`, `RawDQL`) each take `ports.StoragePort` as a parameter. No shared state across calls is enumerated. A `Service` struct with no fields is a namespace marker, not a stateful service. The plan acknowledges flexibility ("struct or functional wrapper") but doesn't pick.

**Recommended fix:** Either (a) pick package-level functions (simpler, fewer ceremonies) OR (b) move `StoragePort` from per-method parameter to struct field (genuine DI, callers compose once). The current "struct OR functional wrapper" leaves the builder to guess.

### F-3 — `KeywordSearch.includeSummary` caller-param creates fields/flag mismatch foot-gun (severity: design tradeoff)

Plan moves `includeSummary` from internal-derive (`containsString(fields, "summary")`, current line 136) to a caller-provided boolean. Plan N.3#2 acknowledges this and trusts the caller to pre-validate enrichment.

Risk: a caller can pass `fields=["docstring", "summary"]` with `includeSummary=false` (summary requested in fields but not loaded into DQL), or `fields=["docstring"]` with `includeSummary=true` (summary loaded but caller doesn't request it). Both produce semantically inconsistent results without compile-time guard.

**Recommended fix:** Either (a) compute `includeSummary` inside the method from `fields` (preserving byte-port semantics), OR (b) drop `fields` and treat `includeSummary` as the sole knob with a fixed predicate list. Mid-position (caller passes both) invites drift.

### F-4 — Possibly-redundant `normalize.ContainsString` import (severity: low)

Plan N.6.3 lists `normalize.ContainsString` as one of the imports `internal/service/search` brings in (from `internal/service/normalize`). The current production use is `containsString(fields, "summary")` to derive `includeSummary` (current `mcp_search.go:136`).

If finding F-3 is resolved by making `includeSummary` a caller param, this import is unused. If F-3 stays with caller-param + internal-validate, then `ContainsString` is still used for a sanity check.

**Recommended fix:** Either resolve F-3 first, then re-check the import list, OR explicitly state that `ContainsString` is used for `includeSummary`-vs-`fields` consistency validation inside `KeywordSearch`.

### F-5 — Test-naming convention pattern not restated in 1.1.2 AC#5 (severity: cosmetic)

1.1.1 AC#5 cites `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` directly. 1.1.3 AC#4 cites `TestFunc_State_Expected`. 1.1.2 AC#5 only says "Test naming convention per CLAUDE.md § Tests" — no explicit pattern.

**Recommended fix:** Restate the pattern verbatim in 1.1.2 AC#5 for builder convenience.

---

## §4.4 global L1 sweep result

| Sweep | Verdict |
|---|---|
| Blocker-graph acyclicity | PASS — 1.1.1 ← 1.1.2 ← 1.1.3 linear chain. |
| Sibling-overlap-without-blockers | PASS — three same-package droplets fully serialized. |
| Leaf-AC-compose-into-L1-outcome | PASS — DQL builders + types/decoders + executors compose to full search service. |
| Orphan-droplet check | PASS — all three droplets parented to sub-drop 1.1, chained or chain-head. |

---

## Hylla Feedback

**Hylla snapshot 4 staleness** (rebuild-MCP friction): Hylla `hylla_search_keyword` returns `containsString` only in `internal/cli/mcp_tools.go` and `normalizeLimit` only in `internal/cli/mcp_queries.go`, missing the 1.0b exports `normalize.ContainsString` + `normalize.NormalizeLimit` that exist in tree (verified via filesystem Read of `internal/service/normalize/normalizers.go` line 46 + `internal/service/normalize/limit.go` line 14). Snapshot 4 predates the 1.0b commit. The "@main resolves to latest ingest" contract in CLAUDE.md / WIKI is technically honored — there has been no drop-end reingest since 1.0b closed — but a reviewer reading the plan in real time has to cross-check filesystem against Hylla to confirm dependencies exist. The rebuild MCP should expose `last_ingest_at` / `lag_vs_head` in the artifact metadata so QA agents can detect this mismatch automatically rather than via fallback-tool divergence.

**`hylla_refs_find` response shape** (rebuild-MCP friction): the response duplicates the same ref list in three top-level keys (`response.data.root[0].refs`, `results`, plus the `root` block). The dedupe key is buried in `dedupe.total/unique/duplicates`. For a reviewer iterating quickly across 5-10 symbols, the triplicated payload makes terminal grepping cumbersome — a flatter shape (one canonical `refs[]` list with a `unique_count` integer) would compress the round-trip latency in agent thinking. Not a bug, but rebuild ergonomic friction worth resolving.
