# PLAN_QA_FALSIFICATION — sub-drop 1.1 service/search Round 2

**Verdict:** `pass` — no CONFIRMED load-bearing counterexamples constructed across attack axes A-D. R1's 5 soft findings (F-1..F-5) are correctly closed in R2. One fresh cosmetic finding (F-6) surfaced from R2's edits.

**Reviewed artifact:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/PLAN.md` (R2 revision).
**R1 QA history reviewed (read-only):** `PLAN_QA_PROOF.md`, `PLAN_QA_FALSIFICATION.md`.
**Evidence sources:** direct `Read` of live `internal/cli/mcp_queries.go`, `internal/cli/mcp_search.go`, `internal/ports/storage.go`, `internal/service/normalize/normalizers.go`; `_BLOCKERS.toml` byte-comparison.

---

## Attack axes summary

| Axis | Attack | Verdict | Evidence |
|---|---|---|---|
| A.1 | F-1 closure regression (private filter helpers omitted) | REFUTED | R2 PLAN.md AC#3a lists `searchVisibilityFilter` / `searchTestFilter` / `searchInternalFilter` with anchors `:202` / `:210` / `:218`. Live `mcp_queries.go` confirms function declarations at exactly those lines (Godoc one line above each). Byte-accurate. |
| A.2 | F-2 closure regression (Service struct shape) | REFUTED | R2 PLAN.md 1.1.3 AC#1 pins `type Service struct { storage ports.StoragePort }` + `NewService(storage ports.StoragePort) *Service`. Live `internal/ports/storage.go:11` declares `type StoragePort interface` — interface name verified. |
| A.3 | F-3 closure regression (`includeSummary` derivation) | REFUTED | R2 PLAN.md 1.1.3 AC#3 `KeywordSearch` signature: 11 parameters, `includeSummary` NOT among them. Derivation explicitly specified: "`includeSummary` is derived internally via `normalize.ContainsString(fields, "summary")`". Source `normalize.ContainsString` at live `internal/service/normalize/normalizers.go:46` — confirmed. Live `mcp_search.go:136` performs the same `containsString(fields, "summary")` — byte-port intent preserved. |
| A.4 | F-4 closure regression (import list redundancy) | REFUTED | R2 N.6 import discipline lists `internal/service/normalize` for `normalize.ContainsString` (used by `KeywordSearch` to derive `includeSummary`). Import is genuinely used. No redundant imports added. |
| A.5 | F-5 closure regression (test-naming convention) | REFUTED | 1.1.1 AC#5: "Test naming: `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected`". 1.1.3 AC#4: same pattern. 1.1.2 AC#5: "Test naming: `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` (same convention as 1.1.1 and 1.1.3)" — explicit pattern present. Convention is unified across all three droplets. |
| B.6 | `Service` struct YAGNI (storage field unused by all 3 methods) | REFUTED | R2 1.1.3 AC#3.i `KeywordSearch`: "`storage` is accessed via the receiver field `s.storage`, not a per-call parameter." AC#3.ii `VectorSearch`: "`storage` is accessed via `s.storage`." AC#3.iii `RawDQL`: "`storage` is accessed via `s.storage`." All three methods use the receiver field — no YAGNI. |
| B.7 | F-3 consequence: AC must specify internal derivation of `includeSummary` | REFUTED | R2 AC#3.i explicitly states the derivation expression. N.3 design decision #2 cross-references both the source line (`mcp_search.go:136`) and the dependency (`normalize.ContainsString`). |
| B.8 | `NewService` constructor over-design | REFUTED | Constructor matches hexagonal-DI pattern used elsewhere in repo (R2 PLAN.md cites verification against `internal/ingest/activation/Service` and `internal/update/Service` via Hylla `hylla_node_full`). DI via constructor is the project's established idiom; value-instantiation would be inconsistent with neighboring service packages. |
| B.9 | AC renumbering created stale cross-references | REFUTED for downstream; **SOFT FINDING F-6** for cosmetic | Numbering anomaly: R2 inserted `3a` between `2` and `3` (order: 1, 2, 3a, 3, 4, 5, 6). The "3a-before-3" reading order is unconventional. AC#2's `SearchModeFilter` description references "AC#3a below" which works grammatically since 3a appears immediately next. No stale cross-references found in Notes or other droplets. **Cosmetic only — flagging for tidying, not blocking.** |
| B.10 | `_BLOCKERS.toml` drift from R1 | REFUTED | Byte-identical to R1 content: blockers for 1.1.2 (blocked_by 1.1.1) + 1.1.3 (blocked_by 1.1.2) with identical reason strings. |
| C.11 | N.7.j L2-walk anchor drift (sample) | REFUTED | Spot-checked: `vectorSearchScopedOversampleFactor` at `mcp_queries.go:17` ✓, search-mode constants at `:19-35` ✓ (planner cites `:19-35` and the closing brace is at `:35`), `keywordSearchQuery` at `:477` ✓. No drift in sampled anchors. |
| C.12 | Pure-additive invariant violation | REFUTED | All three droplets `Paths:` only enumerate `internal/service/search/*.go` files. N.7 explicit. No `internal/cli/*.go` modifications. |
| D.13 | Hylla Feedback substantiveness (3 entries) | REFUTED | Entry 1 (snapshot lag not surfaced in artifact metadata): substantive rebuild-MCP friction with concrete suggestion (`last_ingest_at` / `commits_since_ingest`). Entry 2 (`hylla_refs_find` triplicated response shape): substantive ergonomic issue with concrete suggestion (flatter `refs[]` + top-level `unique_count`). Entry 3 (private-symbol-lookup snapshot-lag hint): substantive with concrete suggestion (lag-vs-not-found hint). All three meet `feedback_hylla_feedback_rebuild_only.md` bar. |

---

## Counterexamples (CONFIRMED)

None. All hard attacks REFUTED.

---

## Soft findings (R2-introduced; for orchestrator triage)

### F-6 — AC numbering anomaly in droplet 1.1.1 (severity: cosmetic)

R2 inserted `AC#3a` between `AC#2` and `AC#3`, producing the order: 1, 2, 3a, 3, 4, 5, 6. Conventional numbering would place `3a` immediately after `3` as a sub-bullet, or renumber the trailing bullets (3a → 3, original 3 → 4, etc.). The current order reads correctly because `3a` follows `2` (where it's cross-referenced from `SearchModeFilter`'s description), but a reader skimming top-to-bottom hits `3a` before `3` which is mildly disorienting.

**Recommended fix (tidying, non-blocking):** Either renumber as 1, 2, 3, 4, 5, 6, 7 (collapsing 3a into 3 and renumbering subsequent bullets) OR move the private-helper block to `3.a` as a true sub-bullet under the renamed AC#3 (with original AC#3 mode-string-constants relabeled). Builder can still execute the plan as-is; the issue is only readability.

This finding is suitable for orchestrator discussion at Phase 3 cleanup, or accept-as-is given R2 is otherwise solid.

---

## §4.4 global L1 sweep result (re-run on R2)

| Sweep | Verdict |
|---|---|
| Blocker-graph acyclicity | PASS — 1.1.1 ← 1.1.2 ← 1.1.3 linear chain (unchanged from R1). |
| Sibling-overlap-without-blockers | PASS — three same-package droplets fully serialized. |
| Leaf-AC-compose-into-L1-outcome | PASS — DQL builders + types/decoders + executors compose to full search service. |
| Orphan-droplet check | PASS — all three droplets parented to sub-drop 1.1, chained or chain-head. |

---

## Closure summary for R1 findings F-1 through F-5

| R1 finding | R2 resolution | Verdict |
|---|---|---|
| F-1 (private filter helpers omitted) | Added AC#3a with three helpers + line anchors `:202` / `:210` / `:218`. | CLOSED — anchors byte-accurate. |
| F-2 (`Service` shape ambiguous "struct or functional wrapper") | Pinned `type Service struct { storage ports.StoragePort }` + `NewService`. | CLOSED — struct + constructor specified. |
| F-3 (`includeSummary` caller-param mismatch foot-gun) | Removed `includeSummary` from `KeywordSearch` signature. Derive internally via `normalize.ContainsString(fields, "summary")`. | CLOSED — internal derivation specified. |
| F-4 (`normalize.ContainsString` import possibly redundant) | Import now genuinely used by the internal derivation. | CLOSED — import is load-bearing. |
| F-5 (test-naming convention not restated in 1.1.2) | 1.1.2 AC#5 now reads "Test naming: `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` (same convention as 1.1.1 and 1.1.3)". | CLOSED — pattern restated. |

---

## Hylla Feedback

None — this R2 falsification pass relied solely on filesystem `Read` against the live tree to verify R1-finding closures and check for new defects. No Hylla queries were issued (the verification surface was tightly scoped to R2 deltas, and the R1 walk already exhausted Hylla coverage). The R2 PLAN.md's own `## Hylla Feedback` section already aggregates 3 substantive entries from R1 + R2 planner — no additional friction to surface from this round.
