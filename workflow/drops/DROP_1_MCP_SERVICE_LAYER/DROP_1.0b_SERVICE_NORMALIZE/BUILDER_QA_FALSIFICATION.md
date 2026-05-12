# DROP_1.0b — Builder QA Falsification Log

## Droplet 1.0b.1 — Round 1

- **QA agent:** go-qa-falsification-agent (claude-sonnet-4-6)
- **Date:** 2026-05-11
- **Verdict:** PASS

---

### Falsification Certificate

**Premises**

1. `NormalizeSearchTypes` is a byte-for-byte semantic port of `normalizeSearchTypes` at `internal/cli/mcp_tools.go:1625-1659` — same control flow, error messages, and constant-usage patterns; only visibility changed.
2. The switch expression uses `string(SearchSourceKeyword)` and `string(SearchSourceVector)` (typed constant dereference), not bare string literals.
3. `SearchSourceKeyword = "keyword"` and `SearchSourceVector = "vector"` — exact lowercase values matching source-of-truth.
4. `normalize_test.go` covers all 7 AC-required cases with element-by-element assertions, `t.Parallel()` at outer and inner levels.
5. `mage checkPkg ./internal/service/normalize` passes at 95.5% coverage.
6. Neither new file imports `internal/cli`. No `internal/cli/` files were modified in this commit.

---

**Evidence**

**Source-of-truth comparison (`internal/cli/mcp_tools.go:1625-1659` vs `normalize.go:45-78`):**

Verified via `Read` on both files. Line-by-line mapping (selected critical lines):

| Axis | Source (private) | Port (exported) | Delta |
|---|---|---|---|
| Func signature | `func normalizeSearchTypes(...)` | `func NormalizeSearchTypes(...)` | exported name only |
| Inference guard L1627/L46 | `if len(requested) == 0 {` | identical | none |
| Keyword append L1630/L49 | `string(searchSourceKeyword)` | `string(SearchSourceKeyword)` | exported constant name |
| Vector append L1633/L52 | `string(searchSourceVector)` | `string(SearchSourceVector)` | exported constant name |
| Empty-inference error L1636/L55 | `"search_types are required when query inputs are empty"` | identical | none |
| Switch case L1645/L64 | `case string(searchSourceKeyword), string(searchSourceVector):` | `case string(SearchSourceKeyword), string(SearchSourceVector):` | exported constant names |
| Unknown error L1652/L71 | `fmt.Errorf("unknown search_type %q", raw)` | identical | none |
| Empty-types guard L1656/L75 | `fmt.Errorf("search_types are empty")` | identical | none |

Source-of-truth constant values (`internal/cli/mcp_search.go:18-22`): `searchSourceKeyword searchSource = "keyword"`, `searchSourceVector searchSource = "vector"`. Port: `SearchSourceKeyword SearchSource = "keyword"` (line 23), `SearchSourceVector SearchSource = "vector"` (line 28). Values exact.

**Switch-case pattern:** `normalize.go` line 64 reads `case string(SearchSourceKeyword), string(SearchSourceVector):` — typed constant dereference confirmed, not bare `"keyword"` / `"vector"` literals.

**Test cases:** `normalize_test.go` table has 9 rows covering all 7 required AC cases (two AC requirements — "vector input infers vector" — are covered by two separate cases: `queryText` path and `vector` path). Element-by-element comparison at lines 132-141: checks `len(got) != len(tc.want)` then `got[i] != tc.want[i]` per index.

**Parallelism:** `t.Parallel()` at outer level line 10 and inner subtest level line 110. Both confirmed.

**Godoc coverage:** Package (lines 1-6), `SearchSource` type (lines 14-16), `SearchSourceKeyword` (lines 20-22), `SearchSourceVector` (lines 25-27), `NormalizeSearchTypes` (lines 31-44). All exported symbols have substantive Godoc explaining rationale.

**`mage checkPkg ./internal/service/normalize`:** Independently run this session. 10/10 tests passed, 95.5% coverage. The "10 tests" vs "9 table cases" discrepancy is expected — Go's test runner counts the outer function plus each `t.Run` subtest.

**Pure-additive invariant:** `git diff --stat HEAD~1 HEAD -- internal/cli/` produced no output. The commit touched only: `internal/service/normalize/normalize.go`, `internal/service/normalize/normalize_test.go`, `BUILDER_WORKLOG.md`, `PLAN.md` state field.

**No `internal/cli` imports:** `normalize.go` imports `fmt`, `strings` (lines 9-12). `normalize_test.go` imports `testing` and the local package (lines 3-7). Confirmed by vet pass and direct read.

**Mage invocation discipline:** Builder worklog line 20 records `mage checkPkg ./internal/service/normalize` with the correct `./` prefix. No raw `go` invocations found in worklog.

**Hylla Feedback entry:** Worklog lines 39-40 describe a magefile-not-indexed miss, fallback via `Read`, and a concrete rebuild-MCP suggestion (separate index category for build automation files). Content is rebuild-MCP friction per project rules.

---

**Trace or cases — attacks attempted**

| Axis | Attack | Outcome |
|---|---|---|
| A. Port divergence | Character-by-character diff of all control-flow paths, error messages, conditional guards | REFUTED — no divergence; only constant naming changed |
| B. Switch-on-constants | Checked normalize.go line 64 for literal strings vs constant dereference | REFUTED — `string(SearchSourceKeyword)` / `string(SearchSourceVector)` confirmed |
| C. Constant values | Checked normalize.go lines 23 and 28 against mcp_search.go lines 19-22 | REFUTED — exact lowercase match `"keyword"` / `"vector"` |
| D. AC coverage gaps | Mapped all 9 test cases to the 7 AC requirements | REFUTED — all 7 covered; 2 additional for thoroughness |
| E. `t.Parallel()` | Checked normalize_test.go lines 10 and 110 | REFUTED — both levels present |
| F. Assertion strength | Inspected assertion block lines 114-143 | REFUTED — element-by-element comparison, not weak length check |
| G. Coverage realism | Ran `mage checkPkg ./internal/service/normalize` independently | REFUTED — 95.5% confirmed; 4.5% is unreachable defensive guard |
| H. Pure-additive invariant | `git diff --stat HEAD~1 HEAD -- internal/cli/` | REFUTED — empty output |
| I. `internal/cli` imports | Read both file import blocks | REFUTED — only stdlib + local package |
| J. Over-export | Enumerated all exported identifiers | REFUTED — exactly 1 type + 2 constants + 1 function per AC |
| K. Type alias misuse | Checked for methods on `SearchSource` | REFUTED — no methods attached |
| L. Godoc completeness | Checked every exported declaration for leading Godoc | REFUTED — all 5 exports (type, 2 consts, 1 func, package) have Godoc |
| M. Godoc accuracy | Read each Godoc comment for substantive rationale | REFUTED — each explains why, not just restates name |
| N. Mage discipline | Checked worklog for raw `go` invocations and `./` prefix correctness | REFUTED — `mage checkPkg ./internal/service/normalize` with correct prefix; no raw go commands |
| O. Hylla Feedback | Evaluated worklog entry for rebuild-MCP friction content | REFUTED — substantive, names the indexing gap and gives concrete suggestion |
| P. Whitespace-only path semantics | Traced `requested=["  "]` through code: TrimSpace("  ")="" → switch default → `"unknown search_type"` error | REFUTED — matches source-of-truth behavior; AC requires byte-for-byte port; test label and errSubstr are correct |

---

**Conclusion**

PASS. No counterexample found across all 15 attack axes. The port is byte-for-byte semantically faithful; every AC bullet is independently verifiable; the test assertions are strict; the pure-additive invariant holds; mage discipline is correct throughout.

---

**Unknowns**

- The `len(types) == 0` guard at normalize.go line 74 is analytically unreachable in the current switch structure: any input that passes the switch case appends to `types` (the dedup check only skips, does not remove), so `types` can only be empty if every iteration hits `default:` — which returns early. This is acknowledged defensive code preserved from the source-of-truth. No finding.
- No other unknowns.

---

## Hylla Feedback

- **Miss (new package symbols not yet indexed):** The `internal/service/normalize` package was just committed at HEAD (`770f66d`). Hylla reingest is drop-end only per CLAUDE.md; no query was attempted for the new symbols. All verification proceeded via `Read` on the new files plus `git diff --stat`. This is expected behavior by design. No rebuild-MCP friction to report on this axis.
- **Ergonomic note (visibility_mode zero-result silence — confirmed pattern):** Private symbol queries without `visibility_mode=include_private` return zero results with no filter hint. This was not encountered in this review (no Hylla queries needed), but remains a live rebuild-MCP friction item from the planner rounds documented in PLAN.md § Hylla Feedback and the proof twin's certificate.

---

## Droplet 1.0b.2 — Round 1

- **QA agent:** go-qa-falsification-agent (claude-opus-4-7[1m])
- **Date:** 2026-05-11
- **Verdict:** PASS

---

### Falsification Certificate

**Premises**

1. `NormalizeLimit`, `NormalizeNodeType`, `NormalizeEmbeddingField`, and `ContainsString` are byte-for-byte semantic ports of `normalizeLimit` (`internal/cli/mcp_queries.go:261-273`), `normalizeNodeType` (`internal/cli/mcp_tools.go:1577-1584`), `normalizeEmbeddingField` (`internal/cli/mcp_tools.go:1661-1670`), and `containsString` (`internal/cli/mcp_tools.go:1813-1821`) — symbol visibility is the only change.
2. `NormalizeLimit` returns error on both AC error paths: value ≤ 0 after default substitution AND value > max, in that order, with the same threshold operators.
3. AC #5 enumerates required cases per function and every case is covered.
4. File split per planner: `limit.go` holds only `NormalizeLimit`; `normalizers.go` holds the three error-free leaves; test files paired correctly.
5. `mage checkPkg ./internal/service/normalize` passes at 97.6% coverage.
6. Pure-additive: no `internal/cli/*.go` modifications; no `internal/cli` imports in the new files.

---

**Evidence**

**A. Semantic drift comparison:**

| Function | Source (file:line) | Port (file:line) | Delta |
|---|---|---|---|
| `NormalizeLimit` | `mcp_queries.go:261-273` | `limit.go:14-26` | exported name + Godoc only |
| `NormalizeNodeType` | `mcp_tools.go:1577-1584` | `normalizers.go:13-19` | exported name + Godoc only |
| `NormalizeEmbeddingField` | `mcp_tools.go:1661-1670` | `normalizers.go:30-38` | exported name + Godoc only |
| `ContainsString` | `mcp_tools.go:1813-1821` | `normalizers.go:46-53` | exported name + Godoc only |

**`NormalizeLimit` line-by-line:** Source line 262 `limit := value` matches port line 15. Source line 263 `if limit <= 0` matches port line 16. Source line 266 `if limit <= 0` (post-default-substitution) matches port line 19. Source line 269 `if limit > max` matches port line 22. Error messages verbatim. Both error paths preserved in same order.

**`NormalizeEmbeddingField` switch order:** Source line 1665 `case "summary", "content", "docstring":` matches port line 33 — exact case order preserved.

**B. Test coverage (`limit_test.go` + `normalizers_test.go`):**

| Function | AC cases required | Cases present | Verdict |
|---|---|---|---|
| `NormalizeLimit` | zero, negative, valid, above-cap | 8 cases at `limit_test.go:23-86` covering all 4 AC + pathological defaults | covered |
| `NormalizeNodeType` | empty, whitespace, valid | 5 cases at `normalizers_test.go:20-49` covering all 3 AC + Pascal-case + trim-and-lower | covered |
| `NormalizeEmbeddingField` | each valid value, invalid value | 7 cases at `normalizers_test.go:75-109` covering all 3 valid values + invalid + empty + case + whitespace | covered |
| `ContainsString` | present, absent, empty slice | 7 cases at `normalizers_test.go:136-177` covering present (first/last/middle), absent, empty, nil, no-partial-match | covered |

**Test isolation (`t.Parallel()`):** `limit_test.go:13` (outer) + `:91` (inner). `normalizers_test.go:12,54` (NormalizeNodeType), `:68,114` (NormalizeEmbeddingField), `:128,182` (ContainsString). All confirmed at both levels.

**Test naming:** `TestNormalizeLimit_Variants_ReturnsExpected`, `TestNormalizeNodeType_Variants_ReturnsExpected`, `TestNormalizeEmbeddingField_Variants_ReturnsExpected`, `TestContainsString_Variants_ReturnsExpected` — all follow `TestFunc_Variants_ReturnsExpected`.

**C. Cumulative coverage (independent run):**

`mage checkPkg ./internal/service/normalize` rerun this session:
- Format: gofumpt passed.
- Vet: passed.
- Lint: golangci-lint passed.
- Tests: 41/41 passed (10 from 1.0b.1 + 31 from 1.0b.2).
- Coverage: **97.6%** (above 90% AC, well above 70% project floor).

**D. Pure-additive:**

`git diff --stat HEAD~1 HEAD -- internal/cli/` → empty. `git show --stat HEAD` confirms commit `322a900` touched only `internal/service/normalize/{limit.go,limit_test.go,normalizers.go,normalizers_test.go}` plus drop-dir MDs.

**No `internal/cli` imports:** `limit.go:3` imports only `fmt`. `normalizers.go:3` imports only `strings`. Test files import only `testing` + `github.com/evanmschultz/hylla/internal/service/normalize`.

**E. File-split discipline:**

- `limit.go` contains exactly one declaration: `func NormalizeLimit` (lines 14-26). No other production symbols. Matches planner's N.2 cluster rationale (NormalizeLimit isolated due to error return).
- `normalizers.go` contains exactly three declarations: `NormalizeNodeType` (lines 13-19), `NormalizeEmbeddingField` (lines 30-38), `ContainsString` (lines 46-53). Matches planner's grouping.
- `limit_test.go` contains exactly one test function (`TestNormalizeLimit_Variants_ReturnsExpected`). `normalizers_test.go` contains exactly three test functions (one per non-error normalizer). Pairing correct.

**F. YAGNI / surface:**

- Exactly 4 exported symbols across the new files: `NormalizeLimit`, `NormalizeNodeType`, `NormalizeEmbeddingField`, `ContainsString`. No over-export.
- Zero private helpers introduced in production or test files.

**G. Godoc on every exported function:**

- `NormalizeLimit` (`limit.go:5-13`): explains 3-step rule sequence + cites source-of-truth.
- `NormalizeNodeType` (`normalizers.go:5-12`): explains fallback + non-validation contract + cites source.
- `NormalizeEmbeddingField` (`normalizers.go:21-29`): enumerates valid set, explains empty-return for invalid, cites source.
- `ContainsString` (`normalizers.go:40-45`): explains exact-equality semantics + nil/empty handling, cites source.

All four Godoc blocks are WHY-focused (rationale, contract) rather than HOW-restating.

**H. Mage discipline:**

`BUILDER_WORKLOG.md` line 59 records `mage checkPkg ./internal/service/normalize` with the correct `./` prefix. No raw `go test` / `go build` / `go vet` / `go run` invocations anywhere in the round's worklog section.

---

**Trace or cases — attacks attempted**

| # | Axis | Attack | Outcome |
|---|---|---|---|
| A1 | NormalizeLimit error-return paths | Collapsed paths? threshold flipped? default-substitution order swapped? | REFUTED — both paths preserved at same operators (`<=`, `>`), same order, identical messages |
| A2 | NormalizeNodeType byte-port | Trim/lower order swap? missing fallback? | REFUTED — line-for-line port |
| A3 | NormalizeEmbeddingField byte-port | Switch case order changed? valid set drift? default branch missing? | REFUTED — case order `"summary","content","docstring"` preserved |
| A4 | ContainsString byte-port | Case-folding added? nil-slice mishandled? | REFUTED — exact `==` loop preserved; nil slice returns false via `range` semantics |
| B5 | AC test coverage | Missing required case per function? | REFUTED — all 4 AC categories covered for each function |
| B6 | Test isolation | Missing `t.Parallel()` at outer or inner? | REFUTED — both levels in all 4 tests |
| B7 | Test naming | Misnamed test function? | REFUTED — all 4 follow `TestFunc_Variants_ReturnsExpected` |
| C8 | Cumulative coverage | Below 90% AC? | REFUTED — independent `mage checkPkg` run shows 97.6% |
| D9 | Pure-additive | `internal/cli` modified? | REFUTED — `git diff --stat HEAD~1 HEAD -- internal/cli/` empty |
| D10 | No `internal/cli` imports | Import slipped in? | REFUTED — only `fmt` and `strings` in production; only stdlib + local pkg in tests |
| E11 | `limit.go` contains only NormalizeLimit | Other functions lumped in? | REFUTED — single declaration confirmed |
| E12 | `normalizers.go` contains the 3 error-free leaves | Wrong set? | REFUTED — exactly the 3 expected functions |
| E13 | Test file pairing | Tests in wrong file? | REFUTED — limit_test.go tests only NormalizeLimit; normalizers_test.go tests the other 3 |
| F14 | Over-export | Symbols exported beyond AC? | REFUTED — exactly 4 |
| F15 | Helper bloat | Private helpers added? | REFUTED — none |
| G16 | Godoc on exports | Missing or HOW-focused Godoc? | REFUTED — all 4 have substantive WHY-focused Godoc citing source-of-truth |
| H17 | Mage discipline | Raw `go` invocations? wrong `checkPkg` argument format? | REFUTED — only `mage checkPkg ./internal/service/normalize` with correct `./` prefix |

---

**Conclusion**

PASS. No counterexample found across all 17 attack axes. The four functions are byte-for-byte semantic ports with only visibility + Godoc changes; every AC bullet is independently verifiable; tests cover every required case with strict assertions and full `t.Parallel()` discipline; file split matches planner's N.2 cluster rationale; pure-additive invariant holds; mage discipline is correct throughout.

---

**Unknowns**

None.

---

## Hylla Feedback

None — review touched only files in `internal/service/normalize` (newly committed at HEAD; per CLAUDE.md, files changed since last ingest go directly to `Read`) plus source-of-truth files at known offsets in `internal/cli/`. All verification used direct `Read` calls on known file paths. No Hylla queries were attempted; no fallback misses to report for this round.

---

## Droplet 1.0b.3 — Round 1

- **QA agent:** go-qa-falsification-agent (claude-opus-4-7[1m])
- **Date:** 2026-05-11
- **Verdict:** PASS

---

### Falsification Certificate

**Premises**

1. `DedupeStringList` is a byte-for-byte semantic port of `dedupeStringList` (`internal/cli/tui_adapter.go:3724-3740`) — same TrimSpace-before-empty-check order, same seen-set type, same preallocated `out` slice via `make([]string, 0, len(values))`, same first-seen-order preservation.
2. `NormalizedGraphRefs` is a byte-for-byte semantic port of `normalizedGraphRefs` (`internal/cli/tui_adapter.go:3711-3722`) — same fallback chain: `DedupeStringList(graphRefs)` → if non-empty return it → else `TrimSpace(defaultGraph)` → if empty return nil → else single-element slice.
3. `NormalizedGraphRefs` calls `DedupeStringList` directly (same package, no qualifier).
4. Acceptance test cases cover every AC-required variant for both functions, with `t.Parallel()` at outer + inner subtest levels and `TestFunc_Variants_ReturnsExpected` naming.
5. Cumulative `mage checkPkg ./internal/service/normalize` passes at 98.3% coverage across 55 tests covering all three droplets.
6. Pure-additive: no `internal/cli/*.go` modifications; no `internal/cli` imports in the new files.

---

**Evidence**

**A. Byte-port comparison (`tui_adapter.go:3711-3740` vs `graph_refs.go:9-42`):**

| Axis | Source (private) | Port (exported) | Delta |
|---|---|---|---|
| `dedupeStringList` signature | `func dedupeStringList(values []string) []string` (L3725) | `func DedupeStringList(values []string) []string` (L9) | exported name only |
| seen-set init | `seen := map[string]struct{}{}` (L3726) | identical (L10) | none |
| out preallocation | `out := make([]string, 0, len(values))` (L3727) | identical (L11) | none |
| trim-then-skip-empty | `value = strings.TrimSpace(value); if value == "" { continue }` (L3729-3732) | identical (L13-16) | none |
| seen-skip | `if _, ok := seen[value]; ok { continue }` (L3733-3735) | identical (L17-19) | none |
| append branch | `seen[value] = struct{}{}; out = append(out, value)` (L3736-3737) | identical (L20-21) | none |
| `normalizedGraphRefs` signature | `func normalizedGraphRefs(graphRefs []string, defaultGraph string) []string` (L3712) | `func NormalizedGraphRefs(graphRefs []string, defaultGraph string) []string` (L32) | exported name only |
| dedup call | `refs := dedupeStringList(graphRefs)` (L3713) | `refs := DedupeStringList(graphRefs)` (L33) | exported callee name |
| non-empty short-circuit | `if len(refs) > 0 { return refs }` (L3714-3716) | identical (L34-36) | none |
| TrimSpace default | `defaultGraph = strings.TrimSpace(defaultGraph)` (L3717) | identical (L37) | none |
| empty-default nil return | `if defaultGraph == "" { return nil }` (L3718-3720) | identical (L38-40) | none |
| single-element wrap | `return []string{defaultGraph}` (L3721) | identical (L41) | none |

**Order semantics:** trim-then-empty-check order preserved — TrimSpace runs BEFORE the empty check, so whitespace-only inputs (`"  "`, `"\t"`, `"\n"`) are correctly skipped.

**First-seen vs last-seen order:** `seen` membership is checked BEFORE `append`, so the first occurrence is preserved and subsequent duplicates are dropped. Verified directly in port L17-21 — matches source L3733-3737.

**Nil-vs-empty return contract:**
- `DedupeStringList`: returns `make([]string, 0, len(values))` — for `nil` input this is `make([]string, 0, 0)` which is a **non-nil empty slice**. Caller's tests at `graph_refs_test.go:21-28` use `len(got) != len(tc.want)` comparison via `want: []string{}`, which correctly handles both nil and empty.
- `NormalizedGraphRefs`: returns literal `nil` at L40 when both deduped list and `TrimSpace(defaultGraph)` are empty — NOT `[]string{}`. Tests at `graph_refs_test.go:129-134` explicitly check `if tc.want == nil { if got != nil { t.Fatalf(...) } }` — distinguishes nil from empty slice as AC #2 requires.

**TrimSpace whitespace-only `defaultGraph`:** Test case at `graph_refs_test.go:108-113` (`"whitespace-only default with empty list returns nil"`, `defaultGraph: "   "`) confirms: `TrimSpace("   ") == ""` → port falls through `if defaultGraph == "" { return nil }`. Behavior correct.

**B. Test coverage for AC #3:**

| Function | AC variant required | Test case location | Verdict |
|---|---|---|---|
| `DedupeStringList` | nil input | L21-24 `"nil input returns empty slice"` | covered |
| `DedupeStringList` | empty slice | L25-28 `"empty slice returns empty slice"` | covered |
| `DedupeStringList` | duplicates | L30-34 `"duplicates are removed preserving first-seen order"` | covered |
| `DedupeStringList` | whitespace-only entries | L35-39 `"whitespace-only entries are skipped"` | covered |
| `DedupeStringList` | mixed | L40-49 `"values are whitespace-trimmed before dedup"` + `"mixed empty and non-empty values..."` | covered |
| `NormalizedGraphRefs` | non-empty list (deduped) | L84-89 `"non-empty list is deduped..."` | covered |
| `NormalizedGraphRefs` | empty list + non-empty default | L90-95 `"empty list with non-empty default..."` | covered |
| `NormalizedGraphRefs` | empty list + empty default → nil | L96-101 `"empty list with empty default returns nil"` | covered |
| `NormalizedGraphRefs` | single-element list | L102-107 `"single-element list is returned as-is"` | covered |

Two additional `NormalizedGraphRefs` cases (`whitespace-only default` L108-113, `default trimmed` L114-119) extend coverage beyond AC. Strict assertions: `len()` check then element-by-element loop at L136-143; explicit nil-vs-non-nil branch at L129-134.

**C. Test isolation & naming:** `t.Parallel()` outer at L13, L76; inner at L55, L125. Naming: `TestDedupeStringList_Variants_ReturnsExpected`, `TestNormalizedGraphRefs_Variants_ReturnsExpected` — both follow `TestFunc_Variants_ReturnsExpected`.

**D. Cumulative coverage (independent run):**

`mage checkPkg ./internal/service/normalize` rerun this session:
- Format: gofumpt passed.
- Vet: passed.
- Lint: golangci-lint passed.
- Tests: **55/55 passed** (10 from 1.0b.1 + 31 from 1.0b.2 + 14 from 1.0b.3).
- Coverage: **98.3%** (above 90% AC, well above 70% project floor).

55 tests confirmed; coverage value confirmed exactly as builder reported. The remaining 1.7% gap is the same unreachable `len(types) == 0` defensive guard in `NormalizeSearchTypes` documented in 1.0b.1 Round 1's certificate.

**E. Pure-additive:**

- `git diff --stat HEAD~1 HEAD` → only 4 files changed: `internal/service/normalize/graph_refs.go` (+42), `internal/service/normalize/graph_refs_test.go` (+146), `BUILDER_WORKLOG.md` (+40), `PLAN.md` (1-line state change). No `internal/cli/` paths.
- `git diff --stat HEAD~1 HEAD -- internal/cli/` → empty output. Confirmed.

**F. No `internal/cli` imports:**

- `graph_refs.go:3` imports only `strings`.
- `graph_refs_test.go:3-7` imports only `testing` and `github.com/evanmschultz/hylla/internal/service/normalize`.

Confirmed via Read on both files.

**G. Intra-package call:**

`graph_refs.go:33` reads `refs := DedupeStringList(graphRefs)` — bare identifier, no `normalize.` qualifier. Confirms intra-package call as required by AC.

**H. YAGNI / surface:**

- Exactly 2 exported symbols added: `DedupeStringList`, `NormalizedGraphRefs`. Matches AC #1 + AC #2 exactly.
- Zero private helpers introduced in production or test files.
- No `trimAndFilterEmpty` or similar over-abstracted exports.

**I. Godoc on every export:**

- `DedupeStringList` (`graph_refs.go:5-8`): explains contract (trim, skip empty, dedupe, preserve first-seen order, no-mutate original).
- `NormalizedGraphRefs` (`graph_refs.go:26-31`): explains fallback chain (dedupe → default → nil).

Both Godoc blocks are WHY/contract-focused, not HOW-restating.

**J. Mage discipline:**

`BUILDER_WORKLOG.md` lines 96-103 record `mage fix` and `mage checkPkg ./internal/service/normalize` with correct `./` prefix. No raw `go test` / `go build` / `go vet` / `go run` invocations anywhere in the round's worklog section.

**K. Hylla finding substantiveness (axis I.16 from spawn prompt):**

Reproduced builder's `test_mode=hide_tests` finding this session:

- `hylla_search_keyword(query="TestDedupeStringList", visibility_mode=include_private)` without `test_mode=include_tests` → `results: []` (zero hits).
- Same query with `test_mode=include_tests` → returns `internal/cli/TestDedupeStringList` from `internal/cli/tui_adapter_test.go`.

Builder's finding is accurate and substantive — the default `hide_tests` mode silently filters test results with no hint in the zero-result response. Valid rebuild-MCP friction.

---

**Trace or cases — attacks attempted**

| # | Axis | Attack | Outcome |
|---|---|---|---|
| A1 | DedupeStringList trim order | TrimSpace after empty-check? | REFUTED — port L13-16 mirrors source L3729-3732 (trim THEN check) |
| A2 | DedupeStringList seen-set semantics | Case-folding added? Different key type? | REFUTED — `map[string]struct{}{}` with exact string key, no folding |
| A3 | DedupeStringList ordering | Last-seen wins? Append-then-mark? | REFUTED — seen check BEFORE append, first-seen wins |
| A4 | DedupeStringList allocation | Nil-init `out` instead of preallocated? | REFUTED — `make([]string, 0, len(values))` preserves source pattern |
| A5 | NormalizedGraphRefs fallback ordering | dedupe-then-default reversed? | REFUTED — L33 dedup first, L37 TrimSpace default after |
| A6 | NormalizedGraphRefs whitespace-only default | `"   "` falls through correctly? | REFUTED — test case L108-113 confirms returns nil |
| A7 | nil vs `[]string{}` return for NormalizedGraphRefs | Returns empty slice when AC requires nil? | REFUTED — literal `return nil` at port L40; test L129-134 enforces |
| B8 | AC #3 coverage gaps | Missing required variant? | REFUTED — all 9 AC-required cases covered (5 for DedupeStringList, 4 for NormalizedGraphRefs) |
| B9 | Test isolation | Missing `t.Parallel()`? | REFUTED — outer L13/L76, inner L55/L125 |
| B10 | Test naming | Misnamed? | REFUTED — `TestDedupeStringList_Variants_ReturnsExpected`, `TestNormalizedGraphRefs_Variants_ReturnsExpected` |
| C11 | Cumulative coverage realism | <90% in reality? | REFUTED — independent `mage checkPkg` run shows 55/55 tests, 98.3% |
| D12 | Pure-additive: `internal/cli/*.go` modified | `git diff --stat HEAD~1 HEAD -- internal/cli/` | REFUTED — empty output |
| D13 | No `internal/cli` imports | Import slipped in? | REFUTED — only `strings` in prod; only stdlib + local pkg in tests |
| E14 | Intra-group call qualifier | Uses `normalize.DedupeStringList(...)`? | REFUTED — bare `DedupeStringList(...)` at L33 (same package) |
| F15 | Over-export | Extra helpers exported? | REFUTED — exactly 2 |
| F16 | Helper bloat | Private helpers added unnecessarily? | REFUTED — none |
| G17 | Godoc on exports | Missing or HOW-focused? | REFUTED — both have substantive WHY/contract Godoc |
| H18 | Mage discipline | Raw `go` invocations? wrong prefix? | REFUTED — `mage checkPkg ./internal/service/normalize` with correct `./` prefix; `mage fix` also legitimate |
| I19 | Hylla finding accuracy | Builder's `test_mode` finding reproducible? | REFUTED — reproduced this session: zero results without `test_mode=include_tests`, valid hit with it; builder's report is accurate rebuild-MCP friction |

---

**Conclusion**

PASS. No counterexample found across all 19 attack axes. Both functions are byte-for-byte semantic ports with only visibility + Godoc changes; the intra-package call uses the correct bare-identifier form; the nil-vs-empty return contract is preserved exactly (DedupeStringList returns non-nil empty, NormalizedGraphRefs returns literal nil); all 9 AC-required test variants are covered with strict assertions and full `t.Parallel()` discipline; cumulative coverage independently confirmed at 98.3% across 55 tests; pure-additive invariant holds; intra-group call qualifier is correct; mage discipline is intact; the builder's `test_mode` Hylla finding is substantive and reproducible.

---

**Unknowns**

None.

---

## Hylla Feedback

- **Confirmed friction (`test_mode=hide_tests` silent filtering — round 3 reconfirmation):** Reproduced builder's finding this session. `hylla_search_keyword(query="TestDedupeStringList", visibility_mode=include_private)` returned `results: []` with no indication that test functions were filtered out. Adding `test_mode=include_tests` immediately surfaced `internal/cli/TestDedupeStringList`. Suggestion (rebuild-MCP friction): when a keyword query returns zero results AND the query terms are plausibly test-function names (start with `Test`, end with table-driven suffixes, etc.), the response should hint that results may be hidden by `test_mode=hide_tests` and suggest the flag. This is a multi-round confirmation of the same friction documented in BUILDER_WORKLOG.md droplet 1.0b.3 Hylla Feedback.
