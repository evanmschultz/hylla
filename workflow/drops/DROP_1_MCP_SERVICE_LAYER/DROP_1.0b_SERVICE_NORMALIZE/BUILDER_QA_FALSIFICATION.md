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
