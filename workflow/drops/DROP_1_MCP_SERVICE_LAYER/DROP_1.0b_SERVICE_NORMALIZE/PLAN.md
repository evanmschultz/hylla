# DROP_1.0b — service/normalize input-normalization helpers + searchSource enum

**State:** done
**Blocked by:** —
**Paths (expected):** `internal/service/normalize/**` (new dir only)
**Packages (expected):** `internal/service/normalize` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.0b row in parent DROP_1's Planner section
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md` (parent's design source — round-4 D3 dev-locked option (b) "shared internal/service/normalize/ package")
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** 2026-05-11

## Scope

Phase 1a precursor sub-drop (parallel peer of 1.0 service/scope). Pure-additive extraction of input-normalization helpers + searchSource type alias + searchSource enum constants from `internal/cli/{mcp_tools.go, mcp_search.go, tui_adapter.go}` into a new `internal/service/normalize/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay; Phase 2 sub-drops 1.8 / 1.9 / 1.10 delete duplicates). Sub-drops 1.1-1.7 import this package.

Symbol surface (~10 exported items per parent PLAN.md round-4 walk + round-4 falsification E1 fix):

- **Normalizers** (6): `NormalizeLimit` (17 callers across MCP handlers + history.go + tuiService), `NormalizeSearchTypes`, `NormalizeNodeType`, `NormalizeEmbeddingField`, `ContainsString`, `NormalizedGraphRefs` (calls `DedupeStringList`).
- **Transitive dep** (1): `DedupeStringList` (10 production + 1 test caller across MCP runtime + TUI adapter).
- **Search-source enum** (3): `SearchSource` type alias + `SearchSourceKeyword` constant + `SearchSourceVector` constant. Required because `NormalizeSearchTypes` switches on the constants and 5 OTHER non-const callers in `mcp_search.go` use `searchSource` as a field/return type.

See parent DROP_1 `PLAN.md` Sub-drop 1.0b row (lines 81-101) for full per-symbol enumeration with `code.depends_on` + `callers` walks AND the N.7.j L2-walk-obligation note (L2 sub-planner re-walks closed transitive graph against the live tree before authoring).

## Planner

### Droplet 1.0b.1 — Package scaffold + SearchSource enum + NormalizeSearchTypes

- **State:** done
- **Paths:**
  - `internal/service/normalize/normalize.go` (new — package doc, SearchSource type, SearchSourceKeyword, SearchSourceVector constants, NormalizeSearchTypes function)
  - `internal/service/normalize/normalize_test.go` (new — tests for NormalizeSearchTypes)
- **Packages:** `internal/service/normalize`
- **Blocked by:** —
- **Acceptance:**
  1. `internal/service/normalize/normalize.go` exists; `package normalize` declaration present; package-level Godoc comment describes the package purpose.
  2. `type SearchSource string` exported with Godoc.
  3. `const SearchSourceKeyword SearchSource = "keyword"` and `const SearchSourceVector SearchSource = "vector"` exported with Godoc.
  4. `func NormalizeSearchTypes(requested []string, query string, queryText string, vector []float32) ([]string, error)` exported with Godoc. Logic is a byte-for-byte semantic port of `normalizeSearchTypes` at `internal/cli/mcp_tools.go:1625-1659` (verified: switches on `string(SearchSourceKeyword)` and `string(SearchSourceVector)` — the constant usage pattern must match).
  5. `normalize_test.go` table-driven tests cover: empty `requested` with keyword input infers `["keyword"]`; empty `requested` with vector input infers `["vector"]`; both infer both; neither returns error; explicit valid list deduplicates and normalizes; unknown value returns error; empty list after normalization returns error.
  6. Test names follow `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` per CLAUDE.md § Tests + sub-drop 1.0 precedent (e.g. `TestNormalizeSearchTypes_Variants_ReturnsExpected`).
  7. `mage checkPkg internal/service/normalize` passes (build + vet + test + coverage ≥ 90%).
- **Source of truth:** `internal/cli/mcp_tools.go` (for `normalizeSearchTypes` body); `internal/cli/mcp_search.go` lines 15-23 (for `searchSource` type + constants). Both verified via Hylla `hylla_node_full` this session.

### Droplet 1.0b.2 — NormalizeLimit, NormalizeNodeType, NormalizeEmbeddingField, ContainsString

- **State:** done
- **Paths:**
  - `internal/service/normalize/limit.go` (new — NormalizeLimit with error return)
  - `internal/service/normalize/limit_test.go` (new — table-driven tests for NormalizeLimit)
  - `internal/service/normalize/normalizers.go` (new — NormalizeNodeType, NormalizeEmbeddingField, ContainsString)
  - `internal/service/normalize/normalizers_test.go` (new — tests for each)
- **Packages:** `internal/service/normalize`
- **Blocked by:** 1.0b.1 (package must exist before adding files to same compile unit)
- **Acceptance:**
  1. `func NormalizeLimit(value int, defaultValue int, max int) (int, error)` — exported Godoc; logic is a byte-for-byte semantic port of `normalizeLimit` at `internal/cli/mcp_queries.go:261-273`. Returns error when value ≤ 0 after default substitution; returns error when value > max.
  2. `func NormalizeNodeType(value string, fallback string) string` — exported Godoc; port of `normalizeNodeType` at `internal/cli/mcp_tools.go:1577-1584`.
  3. `func NormalizeEmbeddingField(value string) string` — exported Godoc; port of `normalizeEmbeddingField` at `internal/cli/mcp_tools.go:1661-1670`. Returns `""` for invalid inputs.
  4. `func ContainsString(values []string, target string) bool` — exported Godoc; port of `containsString` at `internal/cli/mcp_tools.go:1813-1821`.
  5. Each function has Godoc on exported symbol. Tests are table-driven: `NormalizeLimit` covers zero value, negative value, valid value, above-cap; `NormalizeNodeType` covers empty, whitespace, valid; `NormalizeEmbeddingField` covers each valid value, invalid value; `ContainsString` covers present, absent, empty slice.
  6. Test names follow `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` per CLAUDE.md § Tests + sub-drop 1.0 precedent (e.g. `TestNormalizeLimit_Variants_ReturnsExpected`, `TestContainsString_Variants_ReturnsExpected`).
  7. `mage checkPkg internal/service/normalize` passes green (covers all files including 1.0b.1 artifacts; coverage ≥ 90%).
- **Source of truth:** `internal/cli/mcp_queries.go:261` (`normalizeLimit`); `internal/cli/mcp_tools.go` (remaining three functions). All verified via `hylla_node_full` and `Read` this session.

### Droplet 1.0b.3 — DedupeStringList, NormalizedGraphRefs

- **State:** done
- **Paths:**
  - `internal/service/normalize/graph_refs.go` (new — DedupeStringList, NormalizedGraphRefs)
  - `internal/service/normalize/graph_refs_test.go` (new — tests; existing `TestDedupeStringList` and `TestNormalizedGraphRefs` in `internal/cli/tui_adapter_test.go` are the reference test shapes)
- **Packages:** `internal/service/normalize`
- **Blocked by:** 1.0b.2 (serializes `mage checkPkg` runs across same package; avoids compile-unit race between concurrent builders)
- **Acceptance:**
  1. `func DedupeStringList(values []string) []string` — exported Godoc; port of `dedupeStringList` at `internal/cli/tui_adapter.go:3724-3740`. Behavior: trims whitespace, skips empty, deduplicates preserving first-seen order.
  2. `func NormalizedGraphRefs(graphRefs []string, defaultGraph string) []string` — exported Godoc; port of `normalizedGraphRefs` at `internal/cli/tui_adapter.go:3711-3722`. Calls `DedupeStringList` (same package). Falls back to `strings.TrimSpace(defaultGraph)` single-element slice if deduped list is empty; returns nil if both empty.
  3. Table-driven tests: `DedupeStringList` covers nil input, empty slice, duplicates, whitespace-only entries, mixed; `NormalizedGraphRefs` covers non-empty list (deduped), empty list with non-empty default, empty list with empty default (nil), single-element list.
  4. Test names follow `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` per CLAUDE.md § Tests + sub-drop 1.0 precedent (e.g. `TestDedupeStringList_Variants_ReturnsExpected`, `TestNormalizedGraphRefs_Variants_ReturnsExpected`).
  5. `mage checkPkg internal/service/normalize` passes green (all three droplets' files covered; coverage ≥ 90%).
  6. No import of any `internal/cli` package (pure extract — no circular dependency).
- **Source of truth:** `internal/cli/tui_adapter.go` (`normalizedGraphRefs`, `dedupeStringList`); `internal/cli/tui_adapter_test.go` (`TestDedupeStringList`, `TestNormalizedGraphRefs`) as reference for test shape. All verified via `hylla_node_full` this session.

## Notes

### N.1 — Sizing

- 1.0b.1: ~35 LOC production (type + 2 consts + 1 function). Small but intentionally isolated — type + constants must be in the same compilation with `NormalizeSearchTypes` which switches on them. Tests add ~40 LOC.
- 1.0b.2: ~55 LOC production (4 functions split across 2 files). Tests add ~60 LOC. Within 80-120 LOC soft target.
- 1.0b.3: ~25 LOC production (2 functions). Tests add ~30 LOC. Small but logically cohesive (intra-group dep: `NormalizedGraphRefs` calls `DedupeStringList`).

### N.2 — Decomposition cut rationale

Cut B (per-symbol-cluster) chosen over Cut A (per-source-file). Rationale:

- Cut A would produce 4 droplets (one per source file: `mcp_tools.go`, `mcp_queries.go`, `mcp_search.go`, `tui_adapter.go`). But `normalizeLimit` from `mcp_queries.go` is a single small function — a solo droplet would be artificially tiny and wasteful.
- Cut B clusters by semantic coupling and size:
  - 1.0b.1: `SearchSource` type + constants + `NormalizeSearchTypes` are inseparably coupled (function switches on constants of the type). They must compile together.
  - 1.0b.2: Four independent leaf normalizers. Grouping keeps them in one builder pass (~55 LOC) without exceeding size targets.
  - 1.0b.3: `DedupeStringList` + `NormalizedGraphRefs` share an intra-group dep (callee + caller). Natural unit.
- Sub-drop 1.0 used Cut A successfully, but the functions there were file-aligned by design. Here the `normalizeLimit` solo-file case makes Cut B preferable.

### N.3 — Cross-droplet design coordination

- **Package doc:** Builder for 1.0b.1 writes the package-level Godoc comment in `normalize.go`. Subsequent droplets do NOT add a second `package normalize` doc block — Go only uses the first one.
- **Pascal-case rename:** All exported symbols use standard Go exported naming (Pascal-case). One-to-one mapping: `normalizeLimit` → `NormalizeLimit`, `normalizeSearchTypes` → `NormalizeSearchTypes`, `normalizeNodeType` → `NormalizeNodeType`, `normalizeEmbeddingField` → `NormalizeEmbeddingField`, `containsString` → `ContainsString`, `normalizedGraphRefs` → `NormalizedGraphRefs`, `dedupeStringList` → `DedupeStringList`, `searchSource` → `SearchSource`, `searchSourceKeyword` → `SearchSourceKeyword`, `searchSourceVector` → `SearchSourceVector`.
- **No `internal/cli` imports:** `internal/service/normalize` must not import anything from `internal/cli`. Verified: all 10 exported items depend only on stdlib (`fmt`, `strings`). Zero third-party or project-internal deps.
- **`SearchSource` const type:** Constants must use the exported type name: `const SearchSourceKeyword SearchSource = "keyword"`. NOT `const SearchSourceKeyword = "keyword"` (untyped string would break callers that expect `SearchSource`).

### N.4 — L2-walk findings (N.7.j obligation)

**Within-1.0b residuals (E3 — absorbed):**
- `normalizedGraphRefs` depends on `dedupeStringList` (confirmed via `hylla_node_full` `code.depends_on` edge). Both are in scope; 1.0b.3 ports both. Absorbed.
- `normalizeSearchTypes` depends on `searchSourceKeyword` and `searchSourceVector` (confirmed via `code.depends_on`). Both are in scope; 1.0b.1 ports all three. Absorbed.

**Cross-sub-drop residuals (E1/E2 — none):**
- All callers of all 10 symbols live in `internal/cli`. No caller is in another sub-drop's scope. The callers will be rewired in Phase 2 sub-drops 1.8/1.9/1.10.
- Sub-drop 1.1 (search) will import `internal/service/normalize` for `SearchSourceKeyword`, `SearchSourceVector`, `ContainsString` (verified: sub-drop 1.1 row in parent PLAN.md line 107 already names this import).

**Data correction to escalate to orch:**
- Parent PLAN.md sub-drop 1.0b row (line 86) states `normalizeLimit` "today in `internal/cli/mcp_queries.go`" — CORRECT per Hylla `hylla_node_full` (`file_path: "internal/cli/mcp_queries.go"`). However, the parent row's introductory text at line 86 says "(today in `internal/cli/mcp_queries.go`)" which IS accurate. No correction needed for that field. However, the spawn prompt says "seed symbols live in `internal/cli/*.go` (`mcp_tools.go`, `mcp_search.go`, `tui_adapter.go`, `mcp_queries.go`, `history.go`)" — this is accurate and matches.

**No cross-sub-drop residuals found. L2-walk is complete.**

### N.5 — `_BLOCKERS.toml` shape

3 droplets emit at this dir. Orch creates `_BLOCKERS.toml` after plan commits:

```toml
# _BLOCKERS.toml — workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/
# Immediate-children sibling blocker ledger.
# Mirrors inline `Blocked by:` bullets in PLAN.md; PLAN.md is truth.

[[blockers]]
node = "1.0b.2"
blocked_by = ["1.0b.1"]
reason = "package must exist (normalize.go scaffold + SearchSource type) before adding additional files to the compile unit"

[[blockers]]
node = "1.0b.3"
blocked_by = ["1.0b.2"]
reason = "serializes mage checkPkg runs across the shared internal/service/normalize package; avoids compile-unit race"
```

### N.6 — Verification target

Per-droplet gate: `mage checkPkg internal/service/normalize` after each droplet. The first invocation (after 1.0b.1) covers only the scaffold + SearchSource + NormalizeSearchTypes. The second (after 1.0b.2) covers those plus the four additional normalizers. The third (after 1.0b.3) covers all 10 exported items.

Drop-end gate: `mage check` after all three droplets pass build-QA.

### N.7 — Pure-additive invariant reaffirmation

The following files are **read-only** throughout this sub-drop. No builder may edit them:

- `internal/cli/mcp_tools.go`
- `internal/cli/mcp_search.go`
- `internal/cli/mcp_queries.go`
- `internal/cli/tui_adapter.go`
- `internal/cli/tui_adapter_test.go`
- `internal/cli/history.go`
- `internal/cli/mcp.go`
- `internal/cli/mcp_runtime_sync.go`

The originals stay intact. Phase 2 sub-drops 1.8/1.9/1.10 rewire callers and delete the duplicates.

## Hylla Feedback

- **Miss (file location for `normalizeLimit`):** Keyword search for `normalizeLimit` against `fields=["content", "docstring"]` returned `mcpServer.handleRepoList` as the top hit (content match to `normalizeLimit` call site) rather than the `normalizeLimit` function definition itself. Worked via: `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/normalizeLimit")` which returned `file_path: "internal/cli/mcp_queries.go"` — confirmed. Suggestion: keyword search on function name should rank the definition block higher than call-site blocks.
- **Ergonomic note (visibility_mode):** Querying private symbols without `visibility_mode=include_private` returns zero results without any hint that the result is filtered. A warning in the response when zero results are returned due to visibility filtering would save a retry loop. This was noted in the 1.0 sub-drop feedback and confirmed again here.
- **Miss (round 2 — `start_line`/`end_line` not in schema):** `hylla_node_full(detail_mode=summary)` was tried to resolve function line ranges for C.1 anchors. The response does not include `start_line` or `end_line` fields — only `file_path` and the function body via `content`. Worked via: sequential `Read` calls into the source files at targeted offsets until each function declaration was located. Suggestion: `hylla_node_full` responses should expose `start_line` and `end_line` so planners can add `file:line` anchors to AC bullets without scanning entire large files. This is a rebuild-MCP schema gap that caused multiple Read calls per symbol.
