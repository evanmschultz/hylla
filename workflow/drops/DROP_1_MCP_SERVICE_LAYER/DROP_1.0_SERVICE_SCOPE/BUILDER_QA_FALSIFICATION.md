# Build-QA Falsification — Drop 1.0 (Service Scope)

## Droplet 1.0.1 — Round 1

**Verdict:** pass
**Reviewed:** `internal/service/scope/{field.go,field_test.go}` (post-builder-round-2), cross-referenced against legacy `internal/cli/mcp_nav.go` lines 127-155 and Hylla nodes `internal/cli/stringField` + `internal/cli/boolField` (snapshot 3, commit `497048e`).

## Counterexamples + attacks

### A1 — Behavior divergence vs source — REFUTED

Side-by-side compare of `field.go` lines 24-58 vs `mcp_nav.go` lines 128-155:

`StringField` body (24-35):
```
value, ok := node[key]
if !ok { return "" }
switch typed := value.(type) {
case string: return strings.TrimSpace(typed)
default:     return strings.TrimSpace(fmt.Sprint(typed))
}
```

`stringField` body (mcp_nav.go 128-139): identical token-for-token.

`BoolField` body (45-58):
```
value, ok := node[key]
if !ok { return false }
switch typed := value.(type) {
case bool:   return typed
case string: return strings.EqualFold(strings.TrimSpace(typed), "true")
default:     return strings.EqualFold(strings.TrimSpace(fmt.Sprint(typed)), "true")
}
```

`boolField` body (mcp_nav.go 142-155): identical token-for-token.

Hylla `node_full` `content` field for both legacy helpers also matches byte-for-byte (modulo the symbol-name capitalization). No observable behavior difference: same return values for every `interface{}` payload, same trim/case-fold semantics, no new side effects, no new panics introduced.

### A2 — Edge-case omissions in tests — REFUTED (as falsification)

Considered cases not in the test matrix:

- `nil` as a map value (key present, value nil): `StringField` would return `strings.TrimSpace(fmt.Sprint(nil))` → `"<nil>"`; `BoolField` would return `false`. Both match legacy. Untested but correct.
- `*string` pointer: `fmt.Sprint(&"x")` returns a hex address; both helpers behave identically to legacy.
- `float64(1.0)` for `BoolField`: `fmt.Sprint(1.0)` → `"1"`, `EqualFold("1","true")` → `false`. Matches legacy.
- `json.Number("true")`: `BoolField` hits the `string` arm because `json.Number` is `type Number string`? **No** — `json.Number` is its own named type, type-switch on `case string` only catches the unnamed `string` type, so `json.Number("true")` hits the `default` arm → `fmt.Sprint(json.Number("true"))` → `"true"` → `EqualFold("true","true")` → `true`. Same in legacy.
- Non-ASCII unicode `"True"` variants (e.g. Turkish dotless I): `strings.EqualFold` uses simple Unicode case-folding — handled identically in both.
- `"  true  "` whitespace: covered by test `string with whitespace around true`.
- Bool `false`: covered.

No counterexample lands; AC ("semantics identical to source") is satisfied. The omitted cases would be nice-to-have for documentation, but their absence does not falsify correctness — they would assert the same thing the existing 25 cases already prove via the type-switch arms.

### A3 — Coverage without assertion — REFUTED

Every test case asserts `got == want` with a typed `want` literal and `t.Fatalf` on mismatch. No "test passes whatever value is returned" patterns. `t.Parallel()` use is safe — table cases are independent. Coverage = correctness here because each arm's behavior is asserted with a concrete expected value.

### A4 — Godoc accuracy — REFUTED

`StringField` Godoc (lines 19-23) claims:
- "Missing keys, nil maps, and empty strings yield ''" — verified: missing key returns `""` (line 27); nil map → `node[key]` on a nil map returns zero value + `ok=false` → `""`; empty string → `TrimSpace("")` → `""`.
- "Non-string typed values are formatted via `fmt.Sprint` and trimmed" — verified at lines 32-34.

`BoolField` Godoc (lines 37-44) claims:
- "Bool-typed values pass through directly" — line 52.
- "String values are matched case-insensitively against 'true' after trimming" — line 54.
- "Other typed values are formatted via `fmt.Sprint` and re-tested case-insensitively" — line 56.
- The cited example "json.Number('1') yields false" — verified by test case at line 175-179.
- "A custom Stringer that prints 'true' would yield true" — would hit `default` arm; `fmt.Sprint` invokes `String()` method; `EqualFold("true","true")` → `true`. Accurate.

All Godoc claims map to actual code paths.

### A5 — Type-switch order — REFUTED

`BoolField` cases ordered: `bool`, `string`, `default` (lines 51-57). For an `interface{}` containing a typed `bool`, the `case bool` arm matches first — correct. If the order were `string` first, an interface containing a `bool` would still NOT fall through to `string` (Go type-switches match exact dynamic type, not assignability), so the order is robustness-only — but the order chosen is also the order in legacy `boolField`, so identical semantics either way.

For `StringField`: `string` then `default`. An `interface{}` containing `string` matches `case string`. Correct.

No reordering bug.

### A6 — Dead code / unused params — REFUTED

`StringField`: both params (`node`, `key`) used at line 25. No unused locals. `typed` used at line 31, `value` used at line 33 indirectly via `typed`.

`BoolField`: both params used at line 46. `typed` used at lines 52/54/56.

`go vet` clean (just verified via `mage checkPkg ./internal/service/scope`). No dead code.

### A7 — Map iteration / determinism — REFUTED

Neither helper iterates the map. Both use direct lookup `node[key]`. Map ordering is not in play. No race-detector concern (functions are pure, no shared state).

### A8 — Test asserts wrong behavior — REFUTED

Walked every `want` in both tables against the legacy code path:
- `TestStringField`: 9 cases. Each `want` matches what legacy `stringField` would produce for that input. The `bool true` case asserts `"true"` because `fmt.Sprint(true) == "true"`. Verified via `go doc fmt.Sprint` + Hylla `external_docs` field.
- `TestBoolField`: 16 cases (4 bool/string/missing edges + 12 truthy/falsy variants). Each `want` matches legacy. The `default arm json.Number("1") returns false` case correctly asserts `false` because `fmt.Sprint(json.Number("1")) == "1"` and `EqualFold("1","true")` is `false`.

No "preserved bug + asserted bug" pattern. Both code and tests reflect legacy behavior accurately.

### A9 — Imports / hexagonal architecture — REFUTED

`field.go` imports (lines 14-17): `fmt`, `strings`. No `internal/cli`, no other internal packages. No third-party deps. `field_test.go` imports `encoding/json` (for `json.Number` test fixture) + `testing`. Hexagonal boundary intact: `internal/service/scope` is a leaf package with stdlib-only deps as designed.

### A10 — Hylla cross-check — REFUTED

`hylla_node_full` retrieved for both legacy helpers (snapshot 3, `latest_commit: 497048e`):
- `internal/cli/stringField` `content` matches `field.go` lines 24-35 exactly.
- `internal/cli/boolField` `content` matches `field.go` lines 45-58 exactly.

Both legacy nodes still exist (this is Phase 1a additive extraction; deletion comes in a later sub-drop, per the package Godoc lines 7-11). Caller list unchanged: `dedupeGraphNav` + `referenceItemFromNode`. Confirms no premature deletion of legacy code.

## Independent verification

Re-ran `mage checkPkg ./internal/service/scope`: format pass, vet pass, race-tests pass (25/25), coverage 100.0%. Builder's verdict reproduces exactly.

## Hylla Feedback

- **Query**: `hylla_search_keyword` with `query="stringField boolField"`, `fields=["content"]`, `node_type="block"`, default `visibility_mode=public_only`.
- **Missed because**: default visibility filter excludes private symbols. The two helpers are private (`internal=true`, `visibility=private`), so the result set was empty.
- **Worked via**: re-ran the same query with `visibility_mode=include_private` — both nodes returned at top of results.
- **Suggestion**: when `node_type=block` is queried without explicit `visibility_mode`, consider either (a) defaulting to `include_private` for `node_type=block` queries (private blocks are the bulk of any Go module's surface area), or (b) returning a hint in the empty-result envelope: "0 results — try `visibility_mode=include_private`." Today the empty envelope gives no signal that a filter is hiding hits.
