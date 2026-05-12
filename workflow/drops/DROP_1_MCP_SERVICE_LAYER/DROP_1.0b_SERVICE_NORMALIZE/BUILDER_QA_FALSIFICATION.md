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
