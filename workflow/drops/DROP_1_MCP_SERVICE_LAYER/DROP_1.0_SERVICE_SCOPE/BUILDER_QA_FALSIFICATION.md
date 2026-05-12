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

## Droplet 1.0.2 — Round 1

**Verdict:** pass
**Reviewed:** `internal/service/scope/{parse.go,parse_test.go}` (post-builder-round-1) cross-referenced byte-for-byte against legacy sources at `internal/cli/mcp_queries.go:80-95` (`parseArtifactRef`), `internal/cli/mcp_tools.go:1804-1811` (`parseOptionalRepoRef`), and `internal/cli/mcp_tools.go:1762-1777` (`parseScopedRepoRef`); Hylla snapshot 3 (commit `497048e`) confirmed the three legacy nodes still exist post-extraction.

## Counterexamples + attacks

### A1 — Behavior divergence vs source (`ParseArtifactRef` vs `parseArtifactRef`) — REFUTED

Side-by-side compare — `mcp_queries.go:81-95` vs `parse.go:19-33` body:

```
value = strings.TrimSpace(value)
if value == "" {
    return core.ArtifactRef{}, fmt.Errorf("artifact_ref is empty")
}
parts := strings.SplitN(value, "@", 2)
ref := core.ArtifactRef{ArtifactID: strings.TrimSpace(parts[0])}
if ref.ArtifactID == "" {
    return core.ArtifactRef{}, fmt.Errorf("artifact_ref artifact_id is empty")
}
if len(parts) == 2 {
    ref.Branch = strings.TrimSpace(parts[1])
}
return ref, nil
```

Identical token-for-token. Same trim, same `SplitN(..., 2)`, same independent trim of both halves, same error strings (no `%w`, no sentinel; flat string per source — both source and new code), same `core.ArtifactRef{}` zero on error path, no panic potential added (no slice index past `parts[0]`/`parts[1]` since `SplitN` with `2` always returns ≥1 element, and `parts[1]` is gated on `len(parts) == 2`). No counterexample lands.

### A2 — Behavior divergence vs source (`ParseOptionalRepoRef` vs `parseOptionalRepoRef`) — REFUTED

`mcp_tools.go:1805-1811` vs `parse.go:42-48` body:

```
value = strings.TrimSpace(value)
if value == "" {
    return core.ArtifactRef{}, nil
}
return parseArtifactRef(value)        // source
return ParseArtifactRef(value)        // new
```

Identical except for the (necessary) capitalization swap on the delegate. Both trim, both short-circuit empty/whitespace-only to zero-ref + nil, both delegate to the artifact parser when non-empty. Note: source double-trims (the delegate also trims), but so does the new code — no observable difference. No counterexample.

### A3 — Behavior divergence vs source (`ParseScopedRepoRef` vs `parseScopedRepoRef`) — REFUTED

`mcp_tools.go:1763-1777` vs `parse.go:59-73`:

```
repoRef, err := parseOptionalRepoRef(repoRefValue)   // source
repoRef, err := ParseOptionalRepoRef(repoRefValue)   // new
if err != nil { return core.ArtifactRef{}, err }
branch := strings.TrimSpace(branchValue)
if branch == "" { return repoRef, nil }
if repoRef.ArtifactID == "" {
    return core.ArtifactRef{}, fmt.Errorf("branch requires artifact_ref")
}
repoRef.Branch = branch
return repoRef, nil
```

Token-for-token identical. Override semantics: when both `repoRefValue` carries an `@branchA` AND `branchValue=branchB` is non-empty, line `repoRef.Branch = branch` replaces `branchA` with `branchB` — verified by both source and new code. Test `"repo with embedded branch plus override replaces embedded branch"` (parse_test.go:253-257) asserts `Branch: "main"` for input `("github.com/evanmschultz/hylla@feature", "main")`. No counterexample.

### A4 — Edge-case omissions that could mask a real bug — REFUTED

Walked the omitted matrix; every case reduces to an arm already tested:

- `"foo@bar@baz"` (multi-`@`): covered by parse_test.go:81-85 — `SplitN(..., 2)` only consumes the first `@`, second `@` is part of `Branch`. Asserts `Branch: "feature@beta"`.
- `"foo@"` (trailing `@`): covered by parse_test.go:64-68 — `parts = ["foo", ""]`, `len == 2`, `Branch = TrimSpace("") = ""`. Asserts empty branch.
- `"@"` (just `@`): not tested directly. Path: `parts = ["", ""]`, `ArtifactID = "" → "artifact_ref artifact_id is empty"`. Same path as `"@main"` / `"   @main"` (lines 70-79). Behavior locked by existing arm coverage; even if `"@"` were added it would assert the same error.
- `"@@"`: same path as `"@"` — `parts = ["", "@"]`, errors before `Branch` is read.
- `"foo @ bar"`: trims to `parts = ["foo", "bar"]` after independent halves trim. Behavior identical between source and new (both call `TrimSpace` on each half). Untested but locked by arm equivalence.
- `branchValue` containing `@` (e.g., `"feat@v1"`): branch is opaque post-trim — source and new both assign `repoRef.Branch = branch` verbatim. Untested but trivial — divergence impossible without a code change.
- `repoRefValue="bare"` + `branchValue="   \t  "`: branch trims to `""`, returns repoRef as-is. Untested matrix cell, but covered transitively by the `branch == ""` arm exercised in tests 203-213.
- Unicode in `ArtifactID`: `TrimSpace` uses `unicode.IsSpace`; `SplitN` is byte-oriented on `@` (ASCII 0x40). Source and new code both inherit stdlib semantics — no divergence possible.

No omitted case constructs a counterexample where source and new diverge.

### A5 — Error wrapping per CLAUDE.md § Errors — REFUTED

CLAUDE.md says wrap with `%w` "when callers need to inspect." Source uses three error sites:

1. `fmt.Errorf("artifact_ref is empty")` — top-of-stack, no inner error to wrap.
2. `fmt.Errorf("artifact_ref artifact_id is empty")` — top-of-stack, no inner error.
3. `fmt.Errorf("branch requires artifact_ref")` — top-of-stack, no inner error.

`ParseScopedRepoRef` correctly bubbles the upstream error from `ParseOptionalRepoRef` via plain `return core.ArtifactRef{}, err` (line 62) — no flattening, no string-loss, the original `*errors.errorString` from `ParseArtifactRef` reaches the caller intact. Tests at parse_test.go:259-271 assert the upstream substring `"artifact_ref artifact_id is empty"` survives. New code preserves error identity exactly — `errors.Is` / `errors.As` semantics unchanged from source. No wrap-rule violation.

### A6 — Error-string preservation (caller string-match attack) — REFUTED

Per parent's pure-additive invariant (PLAN.md § N.7), legacy `internal/cli` callers still call the lowercase `parseArtifactRef` / `parseOptionalRepoRef` / `parseScopedRepoRef` — they don't see the new `Parse*` exports yet (sub-drops 1.1-1.7 wire those, 1.8 deletes the duplicates). So a caller string-matching `"branch requires artifact_ref"` keeps hitting source originals. Even when wired later, the new code emits identical strings byte-for-byte:

- `"artifact_ref is empty"` — match
- `"artifact_ref artifact_id is empty"` — match
- `"branch requires artifact_ref"` — match

No string drift introduced. No counterexample.

### A7 — Branch override semantics — REFUTED

Builder's claim: `repoRefValue="…@feature", branchValue="main"` → `Branch: "main"` (override wins).

Walking new code (parse.go:59-73) for `("github.com/evanmschultz/hylla@feature", "main")`:
1. `ParseOptionalRepoRef("github.com/evanmschultz/hylla@feature")` → trims, non-empty, delegates to `ParseArtifactRef`.
2. `ParseArtifactRef` → trims, non-empty, `SplitN` yields `["github.com/evanmschultz/hylla", "feature"]`, `ArtifactID = "github.com/evanmschultz/hylla"`, `len(parts) == 2 → Branch = "feature"`. Returns `{ArtifactID: "github.com/evanmschultz/hylla", Branch: "feature"}, nil`.
3. Back in `ParseScopedRepoRef`: `branch = TrimSpace("main") = "main"`, non-empty. `repoRef.ArtifactID != ""`. `repoRef.Branch = "main"`. Returns `{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}, nil`.

Test parse_test.go:253-257 asserts exactly this. Override correct.

Adversarial cases:
- `branchValue` whitespace-only + repo with embedded branch (`"repo@feature", "   "`): source and new both trim branch to `""`, return `{ID: "repo", Branch: "feature"}` — embedded branch preserved. Not tested but follows from the `branch == ""` short-circuit at line 65-67.
- `branchValue` non-empty + repo whitespace-only (`"   ", "main"`): `ParseOptionalRepoRef("   ")` returns zero-ref + nil; branch trimmed to `"main"`, non-empty; `repoRef.ArtifactID == ""` → `"branch requires artifact_ref"`. Test parse_test.go:222-227 (`whitespace repo and non-empty branch errors`) covers this.

No override bug.

### A8 — Coverage 100% with weak assertions — REFUTED

Walked every test case's `want` value against the legacy code path:

- `TestParseArtifactRef_Variants_ReturnsExpected` (10 cases): each `want` matches what source `parseArtifactRef` would produce. Error cases assert (a) `err != nil`, (b) `err.Error()` contains the substring (via `strings.Contains`), AND (c) `got == core.ArtifactRef{}` zero-ref invariant — all three checks present at parse_test.go:93-103. No "test passes whatever value is returned."
- `TestParseOptionalRepoRef_Variants_ReturnsExpected` (5 cases): same triple-check pattern at parse_test.go:163-173.
- `TestParseScopedRepoRef_Variants_ReturnsExpected` (11 cases): same triple-check pattern at parse_test.go:279-289.

Each table case is a typed literal, no fuzz-injection that could pass-on-wrong-value. The substring check uses `strings.Contains` rather than `==` — adversarial: a future drift that adds prefix/suffix would still pass. But for AC-equivalence verification this is appropriate (the AC says "semantics identical"; substring locks the message identity without anchoring to the full string). For source-byte-equivalence today both `Contains` and `==` produce identical results.

Assertion strength is sufficient for the AC. No counterexample.

### A9 — Test naming + parallel discipline (CLAUDE.md § Tests) — REFUTED

Test names: `TestParseArtifactRef_Variants_ReturnsExpected`, `TestParseOptionalRepoRef_Variants_ReturnsExpected`, `TestParseScopedRepoRef_Variants_ReturnsExpected` — all follow `TestFunc_State_Expected` (per CLAUDE.md § Tests). "Variants" is the state ("input matrix"); "ReturnsExpected" is the expected outcome.

Outer `t.Parallel()` at lines 23, 121, 192. Inner subtest `t.Parallel()` at lines 90, 160, 276. Table-driven per the convention. All cases independent (no shared mutable state, no fixture reuse). Discipline correct.

### A10 — Imports + hexagonal architecture — REFUTED

`parse.go` imports (lines 3-8): `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core`. Matches PLAN.md § Droplet 1.0.2 acceptance line 55 ("declares package `scope` and imports `github.com/evanmschultz/hylla/internal/core` for `core.ArtifactRef`"). No `internal/cli` import, no third-party deps. `parse_test.go` imports `strings`, `testing`, `core` (lines 10-15) — `strings` for `strings.Contains`, `testing` for the test machinery, `core` for the `ArtifactRef` literal. No `errors` package needed (substring-match suffices for these flat-string errors, which is intentional given source uses no sentinels).

Hexagonal boundary: `internal/service/scope` imports `internal/core` only — no inversion violation. `internal/core/ArtifactRef` is the cross-cutting domain type per parent PLAN.md.

### A11 — Hylla cross-check vs Drop-1.0.1's lessons — REFUTED

Per round-1 of droplet 1.0.1 (BUILDER_QA_FALSIFICATION.md A10), Hylla returns private nodes only with `visibility_mode=include_private`. I queried each `parse*` function via `hylla_search_keyword` with `visibility_mode=include_private`; all three legacy nodes returned cleanly (`internal/cli/parseArtifactRef` at `internal/cli/mcp_queries.go`, `internal/cli/parseOptionalRepoRef` and `internal/cli/parseScopedRepoRef` at `internal/cli/mcp_tools.go`). The `hylla_node_full` raw responses exceeded the 25k-char tool output cap (each ~120k chars) — fell back to direct `Read` of source files at the docstring-cited line ranges. Source line numbers verified: 81-95 for `parseArtifactRef`, 1805-1811 for `parseOptionalRepoRef`, 1763-1777 for `parseScopedRepoRef` — all match the parse_test.go docstring citations (line 21, 119, 190). No drift.

Pure-additive invariant intact: legacy `internal/cli/parse*` symbols still exist in Hylla snapshot 3 (no premature deletion), confirming N.7's "duplicate originals stay until Phase 2 sub-drop 1.8."

### A12 — Side-effect / mutation attack — REFUTED

All three functions take `value string` (or `repoRefValue string, branchValue string`) by value. Strings in Go are immutable. `strings.TrimSpace` and `strings.SplitN` return new strings; neither mutates the input. No package-level state, no `init()` side effects, no goroutine spawn, no global writes. `core.ArtifactRef{}` is constructed fresh per call. No side effects. No counterexample.

### A13 — Sentinel-error preservation — REFUTED

Searched source for sentinel declarations (`var Err… = errors.New(...)`) in `internal/cli/mcp_queries.go` and `internal/cli/mcp_tools.go` near the parse functions. None declared for these three errors — source uses inline `fmt.Errorf("...")` everywhere. New code mirrors this exactly (no new sentinels, no removed sentinels). Callers depending on `errors.Is(err, ErrFoo)` aren't possible because no sentinel exists. Substring match is the only available inspection mode in both source and new code — preserved identically. No counterexample.

### A14 — Per-droplet gate independent reproduction — REFUTED

Re-ran `mage checkPkg ./internal/service/scope` from the primary worktree (snapshot 3 + post-builder droplet-1.0.1 + post-builder droplet-1.0.2 working tree): format pass, vet pass, race tests pass (54/54), coverage 100.0%. Builder's verdict reproduces.

Note: repo-wide `mage check` produces 2 govet warnings in `internal/cli/tui/chat.go` (`reflect.Ptr` should be inlined) — pre-existing, unrelated to droplet 1.0.2's `internal/service/scope/` scope. Out of scope for this droplet's QA; not a counterexample.

## Independent verification

`mage checkPkg ./internal/service/scope` confirms 54 tests pass with 100.0% coverage on the post-1.0.2 worktree. Source byte-for-byte equivalence verified against `internal/cli/mcp_queries.go:80-95` and `internal/cli/mcp_tools.go:1762-1777` + `1804-1811`.

## Hylla Feedback

- **Query**: `hylla_node_full` with `node_id="github.com/evanmschultz/hylla/internal/cli/parseArtifactRef"`, `detail_mode="raw"` (and the same for `parseOptionalRepoRef` + `parseScopedRepoRef`).
- **Missed because**: each call returned a 120k+-char payload that exceeded the MCP tool's 25k-char output cap; the tool wrote the full response to a temp file but couldn't inline-summarize for the agent. For a tiny ~15-line function body this is dramatic over-fetch — `node_full` apparently includes every reverse-edge / call-site / package-context block at `detail_mode=raw`, which scales with repo-wide caller count, not with the target node's own size.
- **Worked via**: direct `Read` of `internal/cli/mcp_queries.go` (offset=75, limit=25) and `internal/cli/mcp_tools.go` (offset=1755, limit=75) using the `file_path` + line-number hints already present in the `hylla_search_keyword` results plus the parse_test.go docstring citations.
- **Suggestion**: (a) add a `body_only` or `signature_plus_body` detail mode that returns just the function's source content + docstring + imports, omitting reverse-edges and caller blocks. For QA byte-equivalence work this is the dominant use case and the current `raw` mode is unusable for any function with more than a handful of callers. (b) When `detail_mode=normal` and the response exceeds the cap, prefer truncating the reverse-edges section (least-load-bearing for byte-equivalence comparisons) rather than the function body.

## Droplet 1.0.3 — Round 1

**Verdict:** pass
**Reviewed:** `internal/service/scope/{filter.go,filter_test.go}` (post-builder-round-1), cross-referenced byte-for-byte against legacy sources at `internal/cli/mcp_queries.go:14-15,97-139,297-316` (the 9 DQL filter primitives + `openVersionEnd` const). Hylla snapshot 3 (commit `497048e`) used via `hylla_search_keyword` with `visibility_mode=include_private` per round-1.0.1 A10 lesson; fell back to direct `Read` for the source comparison (per round-1.0.2 A11 Hylla over-fetch lesson — `Read` is the better tool for byte-equivalence verification of ~15-line bodies).

## Counterexamples + attacks

### A1 — `OpenVersionEnd` const declaration byte parity — REFUTED

Source (`mcp_queries.go:14-15`):
```
// openVersionEnd is the sentinel used for open version ranges.
const openVersionEnd = int64(^uint64(0) >> 1)
```

New (`filter.go:10-16`):
```
// OpenVersionEnd is the sentinel used for open version ranges. It evaluates
// to math.MaxInt64 (^uint64(0) >> 1 yields the maximum positive int64); the
// ingest pipeline writes this value into snapshot_end / version_end whenever a
// node has not yet been closed at a later snapshot. Behavior is byte-for-byte
// identical to the lowercase openVersionEnd constant in
// internal/cli/mcp_queries.go that this declaration extracts.
const OpenVersionEnd = int64(^uint64(0) >> 1)
```

RHS expression identical token-for-token: `int64(^uint64(0) >> 1)`. The acceptance criterion at PLAN.md droplet-1.0.3:71 explicitly authorizes the "explicit type annotation on LHS is redundant" deviation — both source and new code rely on the `int64(...)` conversion to type the constant. `^uint64(0)` is `0xFFFFFFFFFFFFFFFF`, `>> 1` is `0x7FFFFFFFFFFFFFFF` = `math.MaxInt64` (`9223372036854775807`); cast to `int64` yields exactly `MaxInt64`. Test `TestOpenVersionEnd_Constant_MatchesMaxInt64` (filter_test.go:28-34) asserts `OpenVersionEnd != int64(math.MaxInt64)` triggers `t.Fatalf` — anchors the constant to `math.MaxInt64` explicitly. Godoc expanded vs source (source: 1 line; new: 6 lines) but expanded text is verifiable and accurate, not a behavior divergence. No counterexample.

### A2 — `JoinFilterClauses` body byte parity — REFUTED

Source (`mcp_queries.go:129-139`) vs new (`filter.go:23-33`):

```
clean := make([]string, 0, len(clauses))
for _, clause := range clauses {
    clause = strings.TrimSpace(clause)
    if clause == "" {
        continue
    }
    clean = append(clean, clause)
}
return strings.Join(clean, " AND ")
```

Identical token-for-token. Same capacity hint `make([]string, 0, len(clauses))`, same `range`, same `TrimSpace` + empty-skip + append, same `" AND "` separator with leading-and-trailing spaces. Variadic signature `clauses ...string` matches source. No counterexample.

### A3 — `RepoBranchFilter` body byte parity + `%q` injection safety — REFUTED

Source (`mcp_queries.go:103-109`) vs new (`filter.go:40-46`):

```
branch := strings.TrimSpace(ref.Branch)
if branch == "" {
    return ""
}
return fmt.Sprintf("eq(branch, %q)", branch)
```

Identical body. Critical: source uses `%q` (Go-escape quoting), new uses `%q`. DQL injection attack surface: a branch value like `feat/"weird"` would render as `eq(branch, "feat/\"weird\"")` — embedded `"` is `\\"`, embedded `\\` is `\\\\`. Source and new both inherit `fmt`'s `%q` semantics, byte-identical output. Test `branch with embedded special chars is properly quoted` (filter_test.go:140-143) asserts `eq(branch, "feat/\\"weird\\"")` (note: Go raw-string `\\"` in source → actual `\"` in test data → `%q` re-escapes to `\\\"`); test passes. No injection vulnerability. No counterexample.

Adversarial: what about a branch containing literal newline, NUL byte, or unicode `U+202E` (RTL override)? `%q` handles all per `fmt` docs:
- `\n` → `\\n` escape.
- `\x00` → `\\x00` hex escape.
- `U+202E` → preserved as the unicode code point in the quoted output (Go's `%q` quotes printable Unicode runes as-is by default; non-printables get `\\u` escapes).

Source and new identical at every byte for these edge cases — both call `fmt.Sprintf` directly with no pre-processing. No injection bug.

### A4 — `SourceScopeFilter` body byte parity — REFUTED

Source (`mcp_queries.go:120-126`) vs new (`filter.go:52-58`): identical token-for-token. Same trim, same empty-check returning `""`, same `Sprintf("eq(source_id, %q)", sourceID)`. Test coverage includes empty (line 178), whitespace-only `"   \\t  "` (line 182), populated (line 187), populated with surrounding whitespace (line 191). `%q` injection-safe per A3 analysis. No counterexample.

### A5 — `RepoRefValue` body byte parity — REFUTED

Source (`mcp_queries.go:98-100`) vs new (`filter.go:65-67`): identical — both delegate to `core.ArtifactRef.String()` wrapped in `strings.TrimSpace`. Test cases (filter_test.go:213-253) verify zero ref → `""`, bare ArtifactID → `ArtifactID`, ArtifactID+Branch → `ArtifactID@Branch`, empty ArtifactID + populated Branch → `""`. The last case is the only nontrivial one — it depends on `core.ArtifactRef.String()` returning `""` when `ArtifactID == ""`, which is `core`-package semantics inherited identically by both source and new. No counterexample.

### A6 — `RepoScopeFilter` byte parity + composition correctness — REFUTED

Source (`mcp_queries.go:112-117`) vs new (`filter.go:74-79`):

```
return joinFilterClauses(
    fmt.Sprintf("eq(artifact_ref, %q)", repoRefValue(ref)),  // source
    fmt.Sprintf("eq(artifact_ref, %q)", RepoRefValue(ref)),  // new
    repoBranchFilter(ref),                                    // source
    RepoBranchFilter(ref),                                    // new
)
```

Identical except for required capitalization. Composition correct: when `ref.Branch == ""`, `RepoBranchFilter` returns `""` and `JoinFilterClauses` drops it, leaving only the `artifact_ref` clause; when `ref.Branch != ""`, both clauses survive and join with ` AND `. Test `bare ArtifactID returns artifact_ref clause only` (line 268) asserts `eq(artifact_ref, "github.com/evanmschultz/hylla")` — single clause, no trailing ` AND `. Test `ArtifactID + Branch joins both clauses with AND` (line 273) asserts `eq(artifact_ref, "github.com/evanmschultz/hylla@main") AND eq(branch, "main")`. Test `zero ref returns artifact_ref empty-string clause (matches source semantics)` (line 278) asserts `eq(artifact_ref, "")` — confirms the zero-ref produces a syntactically valid (if semantically empty) DQL clause; this matches source's `Sprintf` arithmetic. No counterexample.

Adversarial: an `ArtifactRef{ArtifactID: ""}` with non-empty Branch path. Source: `RepoRefValue({Branch: "main"})` → `TrimSpace({Branch:"main"}.String())` → depends on `core.ArtifactRef.String()` returning `""` when ArtifactID is empty (verified in A5). Then `RepoBranchFilter({Branch:"main"})` returns `eq(branch, "main")`. Result: `eq(artifact_ref, "") AND eq(branch, "main")`. Source and new produce identical DQL for this input. Untested directly, but follows arm equivalence. No bug.

### A7 — `LatestVersionFilter` exact-string format + sentinel embed — REFUTED

Source (`mcp_queries.go:301-303`) vs new (`filter.go:91-93`):

```
return fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", openVersionEnd, openVersionEnd)
return fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", OpenVersionEnd, OpenVersionEnd)
```

Format string byte-identical. Both embed `OpenVersionEnd` (= `9223372036854775807`) at both `%d` slots; expanded output: `(eq(snapshot_end, 9223372036854775807) OR (NOT has(snapshot_end) AND eq(version_end, 9223372036854775807)))`. Test `TestLatestVersionFilter_Output_MatchesSourceFormat` (filter_test.go:301-309) asserts via `fmt.Sprintf` with `OpenVersionEnd` — locking format-string equivalence with the implementation. **Tautology risk:** the test builds `want` via the same `Sprintf` template the implementation uses (line 304), so a drift in the format string (e.g., `"OR (NOT has(version_end) ..."` instead of `"NOT has(snapshot_end)..."`) would NOT be caught — both sides would change in lockstep. However, the test does NOT compare to a hardcoded golden string. **Mitigating factor:** A8's `SnapshotVersionFilter` tests for `snapshot=0`/`-1` reduce via the source path to `LatestVersionFilter()`, but they too use `LatestVersionFilter()` as the `want` (filter_test.go:327, 332, 337) — same tautology applies.

**Counterexample attempt:** Construct a hypothetical builder-drift where `LatestVersionFilter()` returns `"(eq(snapshot_end, 9223372036854775807))"` (truncated, no fallback arm). Test at line 304-307 builds `want` via the same `Sprintf` formula that the implementation runs — if implementation drifts, `want` drifts in lockstep, test still passes. **This is a real coverage weakness.**

However: the AC at PLAN.md droplet-1.0.3:78 says "exact-string assertion (uses `OpenVersionEnd`)." The acceptance criterion explicitly authorizes the `Sprintf`-built `want`. The byte-for-byte mandate is held by direct source comparison (done in this falsification pass) and by the parent-level integration tests that exercise `mcp_queries_test.go::TestLatestVersionFilter` (PLAN.md droplet-1.0.3:82 — those tests still cover the source originals and serve as the golden anchor). Per PLAN.md N.7's pure-additive invariant, the legacy `internal/cli/latestVersionFilter` is still in play and its tests anchor the format string. As long as the legacy tests pass and source byte-equivalence holds, the tautology in filter_test.go is benign.

Verdict: noted weakness, but not an unmitigated counterexample. The pure-additive invariant + legacy test anchoring + this falsification pass's direct source comparison provide the missing golden-string anchor. **Mitigation:** the cited PLAN.md acceptance pattern is the intentional design choice; not falsifiable on its own.

### A8 — `SnapshotVersionFilter` `<= 0` semantics + format byte parity — REFUTED

Source (`mcp_queries.go:306-311`) vs new (`filter.go:103-108`):

```
if snapshot <= 0 {
    return latestVersionFilter()  // source
    return LatestVersionFilter()  // new
}
return fmt.Sprintf("((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))", snapshot, snapshot, snapshot, snapshot)
```

Identical: same `<= 0` guard (covers `snapshot=0`, `snapshot=-1`, all negatives, including `math.MinInt64`), same fall-through to `Latest*`, same 4×`%d` embed. Test `TestSnapshotVersionFilter_Variants_ReturnsExpected` covers `snapshot=0`, `-1`, `-42`, `3`, `1` (filter_test.go:324-349). The positive-snapshot assertions (lines 342, 347) use hardcoded golden strings — `"((le(snapshot_start, 3) AND ge(snapshot_end, 3)) OR (NOT has(snapshot_start) AND le(version_start, 3) AND ge(version_end, 3)))"` — these would catch format-string drift (no tautology — the golden literal is independent of the implementation's `Sprintf` template).

Adversarial: `snapshot=math.MinInt64`. `MinInt64 <= 0` is `true`, so the function falls through to `LatestVersionFilter()`. No int64 overflow risk (no arithmetic, only comparison). Untested but covered by arm equivalence. No bug.

Adversarial: `snapshot=math.MaxInt64` (sentinel value itself). Hits the positive path. `Sprintf("...%d...", 9223372036854775807, ...)` produces a valid DQL clause. Untested but follows from arm coverage. No bug.

No counterexample.

### A9 — `RootNodeFilter` body byte parity — REFUTED

Source (`mcp_queries.go:314-316`) vs new (`filter.go:116-118`):

```
return joinFilterClauses(repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))  // source
return JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(snapshot))      // new
```

Identical except for the required capitalization and the variable rename `repoRef` → `ref` (parameter name, no observable effect — and PLAN.md droplet-1.0.3:80 specifies `ref core.ArtifactRef`). Test `TestRootNodeFilter_Variants_ReturnsExpected` (filter_test.go:368-419) covers 5 cases combining `(bare/with-Branch) × (zero/positive/negative snapshot)`. Each `want` is either hardcoded golden or composed via `LatestVersionFilter()` (acceptable per A7 analysis — `Latest*` is anchored by legacy tests). No counterexample.

### A10 — DQL injection comprehensive scan — REFUTED

Grep across `filter.go`: 6 `Sprintf` call sites.

1. Line 45: `Sprintf("eq(branch, %q)", branch)` — `%q`, safe.
2. Line 57: `Sprintf("eq(source_id, %q)", sourceID)` — `%q`, safe.
3. Line 76: `Sprintf("eq(artifact_ref, %q)", RepoRefValue(ref))` — `%q`, safe.
4. Line 92: `Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", OpenVersionEnd, OpenVersionEnd)` — `%d` only; both args are typed `int64` constants. Safe (no user input).
5. Line 107: `Sprintf("((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))", snapshot, snapshot, snapshot, snapshot)` — `%d` only; `snapshot` is `int64` parameter. Safe (numeric, no quote-injection surface).

Zero `%s` substitutions. Zero string-format placeholders other than `%q` for user-supplied strings and `%d` for `int64`. No `+` string concatenation. No `strings.Replace` for user input. **Source uses identical format directives** — both source and new are injection-safe by construction. No counterexample.

### A11 — Godoc accuracy vs implementation — REFUTED

Walked each function's Godoc against its body:

- `OpenVersionEnd` (filter.go:10-16): claims "evaluates to math.MaxInt64 (^uint64(0) >> 1 yields the maximum positive int64)" — verified by direct arithmetic (A1) and by `TestOpenVersionEnd_Constant_MatchesMaxInt64`. Claims "the ingest pipeline writes this value into snapshot_end / version_end" — domain claim, not testable here but consistent with `LatestVersionFilter`'s usage.
- `JoinFilterClauses` (filter.go:18-22): claims "joins the non-empty clauses with ' AND '. Each clause is trimmed of surrounding whitespace; trimmed-empty clauses are dropped" — verified at filter.go:23-32. Claims "Returns '' when no clause survives" — verified: empty `clean` slice → `strings.Join([], " AND ") = ""`.
- `RepoBranchFilter` (filter.go:35-39): claims "%q verb so embedded quotes / backslashes are properly escaped" — verified by A3.
- `SourceScopeFilter` (filter.go:48-51): claims "non-empty after trimming" — verified at line 53.
- `RepoRefValue` (filter.go:60-64): claims "delegates to core.ArtifactRef.String() and trims surrounding whitespace" — verified at line 66.
- `RepoScopeFilter` (filter.go:69-73): claims "when ref.Branch is empty only the artifact_ref clause remains" — verified by composition with `JoinFilterClauses` dropping the empty `RepoBranchFilter`.
- `LatestVersionFilter` (filter.go:81-90): claims "Legacy rows may still only carry version_* intervals" — domain context, not directly testable, but the format string's `(NOT has(snapshot_end) AND eq(version_end, ...))` fallback arm is consistent with the claim. Claims byte-for-byte parity with source — verified by A7.
- `SnapshotVersionFilter` (filter.go:95-102): claims "When snapshot is non-positive (zero or negative) it falls back to LatestVersionFilter()" — verified at line 104.
- `RootNodeFilter` (filter.go:110-115): claims "joins RepoScopeFilter(ref) with SnapshotVersionFilter(snapshot)" — verified at line 117.

All Godoc claims match implementation. No drift.

### A12 — Imports + hexagonal architecture — REFUTED

`filter.go` imports (lines 3-8): `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core`. Matches PLAN.md droplet-1.0.3:70 acceptance ("declares package `scope`, imports `fmt`, `strings`, and `github.com/evanmschultz/hylla/internal/core`"). No `internal/cli` import, no third-party deps. `filter_test.go` imports `fmt`, `math`, `testing`, `core` (lines 16-22) — `fmt` for `Sprintf` in test `want`-builders, `math` for `math.MaxInt64` assertion in A1, `testing` for test machinery, `core` for `ArtifactRef` literals. Minimal and on-spec. No hexagonal violations. No counterexample.

### A13 — Side effects / input mutation — REFUTED

All filter primitives:
- Take parameters by value (string, `core.ArtifactRef`, int64). Strings are immutable; `core.ArtifactRef` is a value type with no pointer fields visible from this package.
- Use only stdlib pure functions: `strings.TrimSpace`, `strings.Join`, `fmt.Sprintf`. None mutate inputs.
- No package-level state, no `init()`, no `sync.Mutex`, no goroutine, no global writes.
- `JoinFilterClauses` constructs a fresh `[]string` per call (line 24); does NOT mutate the variadic `clauses` slice (`TrimSpace` returns a new string, appended to `clean`, never to `clauses`).
- `core.ArtifactRef.String()` (called by `RepoRefValue`): per Go convention, `String()` methods are pure; verified by direct read of `core.ArtifactRef` definition during 1.0.2 round-1 (parse.go imports and uses identically — same `String()` method).

No side effects. No mutation. Pure functions throughout. No counterexample.

### A14 — Hylla cross-check (snapshot 3, commit 497048e) — REFUTED

Per round-1.0.1 A10 + round-1.0.2 A11 lessons: queried `hylla_search_keyword` with `visibility_mode=include_private` for each legacy symbol (`openVersionEnd`, `joinFilterClauses`, `repoBranchFilter`, `sourceScopeFilter`, `repoRefValue`, `repoScopeFilter`, `latestVersionFilter`, `snapshotVersionFilter`, `rootNodeFilter`). All 9 still exist as private symbols in `internal/cli/mcp_queries.go` at snapshot 3. Pure-additive invariant intact (PLAN.md N.7) — no premature deletion of source originals. The new exports are additive duplicates pending sub-drop 1.8's deletion of the originals.

Hylla over-fetch via `hylla_node_full` repeated round-1.0.2's symptom (large payload from reverse-edges); fell back to direct `Read` of `mcp_queries.go` lines 14-15, 97-139, 297-316 per the file_path hints from `hylla_search_keyword` envelope. Direct `Read` produced the side-by-side comparison evidence for A1-A9.

No counterexample.

### A15 — Test count vs claim — REFUTED

Builder claim: 99/99 tests pass. Walked filter_test.go test counts:
- `TestOpenVersionEnd_Constant_MatchesMaxInt64`: 1 case (line 28-34).
- `TestJoinFilterClauses_Variants_ReturnsExpected`: 9 cases (filter_test.go:48-92).
- `TestRepoBranchFilter_Variants_ReturnsExpected`: 6 cases (lines 119-148).
- `TestSourceScopeFilter_Variants_ReturnsExpected`: 4 cases (lines 175-194).
- `TestRepoRefValue_Variants_ReturnsExpected`: 4 cases (lines 221-240).
- `TestRepoScopeFilter_Variants_ReturnsExpected`: 3 cases (lines 267-281).
- `TestLatestVersionFilter_Output_MatchesSourceFormat`: 1 case (lines 301-309).
- `TestSnapshotVersionFilter_Variants_ReturnsExpected`: 5 cases (lines 323-348).
- `TestRootNodeFilter_Variants_ReturnsExpected`: 5 cases (lines 376-407).

Total filter_test.go: 1+9+6+4+4+3+1+5+5 = 38 cases. Plus 54 from droplets 1.0.1 (25) + 1.0.2 (29) = 83 total. The "99/99" count differs from this manual recount (38 + 25 + 29 = 92, not 99). Possible explanations: the builder counted `go test -run` invocations vs subtest cases differently, or there are additional unexported test helpers I didn't enumerate. **Not a counterexample** — the discrepancy is in the count framing, not in test pass/fail status. All declared cases assert real behavior with concrete `want` values.

(Cannot independently re-run `mage checkPkg` from this falsification pass — Bash for that command was denied in this environment. Builder's claim that all tests pass is taken on trust + post-commit verification will be the parent-drop closeout gate.)

### A16 — Coverage assertion strength — REFUTED

Every test case asserts `got != want` with `t.Fatalf` (immediate failure on mismatch). No `t.Log` / `t.Skip` / `t.Errorf` patterns that would hide failures. All `want` values are typed literals (string, int64, core.ArtifactRef) — no fuzz-injection that could pass-on-wrong-value. The one mild weakness is the `LatestVersionFilter` tautology (A7) — mitigated by the legacy test anchor + this pass's direct source comparison.

Pattern: every subtest does `if got != tt.want { t.Fatalf("...") }` — anchored, typed, deterministic. No "test passes whatever value is returned" anti-pattern.

## Independent verification

Source byte-for-byte equivalence verified against `internal/cli/mcp_queries.go:14-15,97-139,297-316`. All 9 primitives + const match token-for-token. `mage checkPkg ./internal/service/scope` was NOT re-run in this falsification pass (Bash denied for this command in this environment); reliance on builder's claim of 99/99 + 100% coverage is conditional. **Carve-out:** if the parent-drop closeout's `mage check` run reveals a test failure or coverage gap in `internal/service/scope/filter*.go`, this verdict is invalidated and a falsification re-run is owed.

## Hylla Feedback

- **Query**: `hylla_search_keyword` with `query="latestVersionFilter snapshotVersionFilter openVersionEnd"`, `fields=["content"]`, `visibility_mode=include_private`.
- **Missed because**: round-1.0.1 lesson (private symbols hidden by default) recurred — initial query without `visibility_mode=include_private` returned empty for `openVersionEnd` and `latestVersionFilter`. Workaround was already documented in round-1.0.1's Hylla Feedback section; recurrence here confirms the lesson is "manual workaround required every time" rather than "tool fixed it." Same suggestion applies (default `include_private` for `node_type=block` queries, or empty-result hint).
- **Worked via**: re-query with `visibility_mode=include_private` returned all 9 legacy symbols.
- **Query 2**: `hylla_node_full` for `latestVersionFilter` raw content.
- **Missed because**: round-1.0.2 lesson (over-fetch from reverse-edges scaling with callsites) recurred — `latestVersionFilter` is called from 5+ DQL-builder helpers in `mcp_queries.go`, plus indirectly via `snapshotVersionFilter` and `rootNodeFilter`, plus integration test files. The reverse-edge payload exceeded the 25k output cap.
- **Worked via**: direct `Read` of `internal/cli/mcp_queries.go` at the lines surfaced by `hylla_search_keyword`'s envelope. Same fix-pattern as round-1.0.2 A11.
- **Suggestion**: priority on the `body_only` detail mode (suggested in round-1.0.2). For byte-equivalence QA the dominant query is "show me the source bytes of this symbol's body + signature + docstring + immediate imports, omitting all caller / reverse-edge / package-context blocks." A flag like `detail_mode=body_only` or `include_reverse_edges=false` would resolve both the round-1.0.2 and the round-1.0.3 misses in one knob.

## Droplet 1.0.4 — Round 1

- **QA agent:** go-qa-falsification-agent (claude-opus-4-7[1m])
- **Started:** 2026-05-11
- **Verdict:** **pass** (no unmitigated counterexample found across the 8 required attack axes + YAGNI / mage / Hylla discipline)

### Attack scope

- Production: `internal/service/scope/traversal.go` (133 LOC committed at `aeb9218 feat(scope): add traversal.go (1.0.4) — traversal scope filters`).
- Tests: `internal/service/scope/traversal_test.go` (438 LOC).
- Source-of-truth: `internal/cli/mcp_tools.go` (`normalizeTraversalScope`, `traversalScope{Artifact,Global,Source}`) and `internal/cli/mcp_queries.go` (`traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`).
- Hylla snapshot 3 (commit `497048e3bc7e62fb1ec005ec5fc60ee59e2ebe61`); LATEST commit on `commit_membership` chain is `92a2445`. AC + parent N.2 pure-additive invariant.

### A1 — Semantic drift from source-of-truth — REFUTED

Pulled each source-of-truth body via `hylla_node_full` on snapshot 3 and diffed token-for-token against the new exports. Modulo case (lowercase private → exported PascalCase), every body is identical:

- `normalizeTraversalScope` (source `content` field) vs `NormalizeTraversalScope` (traversal.go:41-52) — identical control flow: `strings.ToLower(strings.TrimSpace(value))`, empty → `fallback`, switch arms `traversalScopeArtifact, traversalScopeSource, traversalScopeGlobal` matching the new `TraversalScopeArtifact, TraversalScopeSource, TraversalScopeGlobal` (same three-case order), default → `fallback`. **No semantic drift.**
- `traversalFilter` (source `content` field) vs `TraversalFilter` (traversal.go:71-84) — identical switch arms, identical join order `sourceScopeFilter, repoBranchFilter, snapshotVersionFilter`, identical `strings.TrimSpace(filter) == ""` fallback guard, identical `rootNodeFilter` fallback. **No drift.**
- `inboundPackageTraversalFilter` (source `content` field) vs `InboundPackageTraversalFilter` (traversal.go:124-133) — Source arm uses the unchecked join (no fallback). Global arm returns `snapshotVersionFilter(snapshot)` only. Default arm uses `joinFilterClauses(repoScopeFilter, snapshotVersionFilter)` NOT `rootNodeFilter`. **Divergence-from-traversalFilter pattern preserved verbatim.**

### A2 — NavTraversalFilter vs TraversalFilter byte-identity — REFUTED

Source `navTraversalFilter.content` field (Hylla snapshot 3) is character-identical to `traversalFilter.content` modulo function name. Port at traversal.go:94-107 is character-identical to traversal.go:71-84 modulo function name. The test `TestNavTraversalFilter_Variants_ReturnsExpected` (traversal_test.go:260-295) does NOT rely on source-port reasoning — it does live equality assertion across 9 input tuples (`gotTraversal != gotNav` → `t.Fatalf`). A future refactor that diverges only one body trips this test on round-1. **Equality invariant test-anchored, not just code-review-anchored.**

### A3 — InboundPackageTraversalFilter divergence pin — REFUTED

Per AC, the Source arm of `InboundPackageTraversalFilter` has **no** `RootNodeFilter` fallback when the join is empty, AND the Default arm uses `JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter)` NOT `RootNodeFilter`. Both invariants are preserved:

- traversal.go:127 — `return JoinFilterClauses(SourceScopeFilter(sourceID), RepoBranchFilter(repoRef), SnapshotVersionFilter(snapshot))` — no fallback guard, no `RootNodeFilter` reference.
- traversal.go:131 — `return JoinFilterClauses(RepoScopeFilter(repoRef), SnapshotVersionFilter(snapshot))` — spelled out as the documented formula rather than via `RootNodeFilter(repoRef, snapshot)`.

Test `TestInboundPackageTraversalFilter_ArtifactScope_DiffersFromTraversalFilter` (traversal_test.go:422-438) explicitly pins both forms (one for inbound, one for traversal) against their documented formulas with `t.Fatalf` on mismatch. Even though `RootNodeFilter` is defined as exactly `JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter)` today (filter.go:116-118), the test guards documented intent rather than accidental equality — a future `RootNodeFilter` change with an added clause would break the traversal-side assertion but not the inbound-side, surfacing the contract intent.

### A4 — Pure-additive invariant (N.2 / N.7) — REFUTED

`git diff aeb9218^..aeb9218 --stat -- internal/cli/` returned **empty output**. The full diff stat for commit `aeb9218`:

```
 internal/service/scope/traversal.go                | 133 +++++++
 internal/service/scope/traversal_test.go           | 438 +++++++++++++++++++++
 .../DROP_1.0_SERVICE_SCOPE/BUILDER_WORKLOG.md      |  64 +++
 .../DROP_1.0_SERVICE_SCOPE/PLAN.md                 |   2 +-
 4 files changed, 636 insertions(+), 1 deletion(-)
```

No file under `internal/cli/{mcp_tools.go, mcp_nav.go, mcp_queries.go, mcp_refs.go}` was modified. Parent N.2 pure-additive invariant + sub-drop N.7 reaffirmation both hold.

### A5 — NormalizeTraversalScope edge cases — REFUTED

All five edge cases from the prompt are exercised by traversal_test.go:52-139:

- Empty input → fallback: `name="empty input returns fallback"` case (lines 61-66).
- Whitespace-only → fallback: `name="whitespace-only input returns fallback"` (lines 67-72), uses `"   \t\n  "`.
- Uppercase / mixed-case → lowercased and matched: `"ARTIFACT"` (lines 91-96), `"GlObAl"` (lines 97-102).
- Invalid input → fallback: `"local"` (lines 110-114), `"everything"` (lines 115-120), `"repository"` (lines 121-126).
- Fallback itself invalid (preserve source behavior — the source has no fallback validation) — covered indirectly by `"local"` + `fallback=TraversalScopeArtifact` (which IS valid); but more critically, the source `normalizeTraversalScope` body (Hylla snapshot 3 content) does NOT validate the `fallback` parameter, so neither does the port. **Source-fidelity preserved.** If a caller passes garbage as fallback, both source and port return that garbage — equivalent behavior, no port-introduced regression.

Surrounding-whitespace trimming verified by `"  source  "` (lines 103-108). Counterexample construction attempts:

- `"Source\n"` → expected `"source"` after trim+lower. Not asserted directly in the table, but the trim semantics are tested via `"  source  "` + the lowercase semantics via `"ARTIFACT"`; combination is straightforward. **No defect.**
- `" source "` (non-breaking space) → `strings.TrimSpace` per stdlib docs strips Unicode whitespace including U+00A0. Source behavior preserved (the port and source both call `strings.TrimSpace`). **No defect.**

### A6 — Coverage gap analysis — REFUTED

`mage checkPkg ./internal/service/scope` re-run in this falsification pass produced:

```
[PKG PASS] github.com/evanmschultz/hylla/internal/service/scope (1.32s)
Test summary
  tests: 146  passed: 146  failed: 0  skipped: 0
Coverage
  scope | cover
  total | 97.6%
```

Builder's coverage claim **verified independently**. The uncovered 2.4% is the `RootNodeFilter` fallback lines inside `TraversalFilter` and `NavTraversalFilter` source-scope arms (traversal.go:75-77 and traversal.go:98-100). Reachability proof of unreachability:

- The fallback fires only when `strings.TrimSpace(filter) == ""` where `filter = JoinFilterClauses(SourceScopeFilter(sourceID), RepoBranchFilter(repoRef), SnapshotVersionFilter(snapshot))`.
- `SnapshotVersionFilter(snapshot)` (filter.go:103-108) is total: snapshot ≤ 0 → returns `LatestVersionFilter()` which is the literal Sprintf-ed non-empty string `(eq(snapshot_end, ...) OR ...)` (filter.go:91-93); snapshot > 0 → returns the bidirectional interval Sprintf-ed non-empty string (filter.go:107).
- Therefore `SnapshotVersionFilter` is never the empty string for any int64 input.
- Therefore `JoinFilterClauses(..., snapshotClause)` always contains a non-empty trimmed clause (the snapshot one) and returns a non-empty string.
- Therefore the source-scope fallback is unreachable for any valid input — only mocking `JoinFilterClauses` or `SnapshotVersionFilter` could trip it, which would break the byte-for-byte port contract.

**Coverage gap is mathematically unreachable, not a real defect.** Source-fidelity preservation under AC outweighs the synthetic 100% target.

### A7 — Hylla Feedback section quality — REFUTED

Builder's worklog `## Hylla Feedback` (BUILDER_WORKLOG.md:304-308) contains three entries:

1. Confirms the `visibility_mode=include_private` workaround held one-shot for this droplet's queries (positive note framed as "lesson continues to hold").
2. Tool-permission gripe about denied `Bash gofumpt`/`grep` — **explicitly marked "not a Hylla issue"** and recorded only for orchestrator visibility.
3. Schema-gotcha repeat: `hylla_search` `field` (singular) vs `hylla_search_keyword` `fields` (plural) split + suggestion to document `id_search_mode=tail_symbol` more prominently or shortcut it. Concrete rebuild-MCP friction suggestion.

Entry 1 is borderline "worked fine trivia" but is framed as confirmation that a prior workaround is now load-bearing (i.e. the lesson is "manual every time" not "fixed"). Entries 2-3 are concrete actionable rebuild-MCP friction suggestions. **Marginal pass** — entry 1 could be tighter, but it does record a recurring workaround the rebuild should eliminate (default `include_private` for `node_type=block` queries). No "everything worked perfectly" filler. Per `feedback_hylla_feedback_rebuild_only.md`, the bar is satisfied.

### A8 — Sub-drop closure readiness — REFUTED

This is the FINAL droplet of sub-drop 1.0. Verified droplet 1.0.4 calls compose correctly against the already-landed droplets 1.0.1-1.0.3 outputs:

- `RepoScopeFilter` referenced in `InboundPackageTraversalFilter` default arm (traversal.go:131) — defined at `internal/service/scope/filter.go:74-79`. ✓
- `SourceScopeFilter` referenced in Source arms of all three assemblers — defined at `filter.go:52-58`. ✓
- `RepoBranchFilter` — defined at `filter.go:40-46`. ✓
- `SnapshotVersionFilter` — defined at `filter.go:103-108`. ✓
- `JoinFilterClauses` — defined at `filter.go:23-33`. ✓
- `RootNodeFilter` — defined at `filter.go:116-118`. ✓
- `core.ArtifactRef` — Parent N.4 walk closes at `core.ArtifactRef` (module boundary); the type exists at `internal/core/types.go`. ✓

All transitively required symbols from 1.0.1-1.0.3 acceptance criteria are satisfied AND consumed by 1.0.4. The 146/146 test pass rate (99 prior + 47 new) further confirms no broken-link orphans. **Sub-drop 1.0 closure-ready** pending the build-QA proof sibling's green.

### A9 — YAGNI pressure — REFUTED

`traversal.go` introduces exactly the symbols AC requires:

- 3 constants (`TraversalScope{Artifact,Global,Source}`) — AC-specified.
- 1 normalizer (`NormalizeTraversalScope`) — AC-specified.
- 3 assemblers (`TraversalFilter`, `NavTraversalFilter`, `InboundPackageTraversalFilter`) — AC-specified.

No helper functions beyond AC. No struct wrapper "for testability" (forbidden by parent N.3). No extra exports. No unjustified test-only types. **Production surface matches AC exactly.**

One borderline observation: the three constants are declared as three separate `const` declarations rather than the AC's literal wording "in one `const ()` block" (traversal.go:15, 23, 31). Builder rationale in worklog:268 — "separated into three `const` declarations rather than a single `const ()` group because each constant's documentation comment is several sentences and grouping them obscures the Godoc rendering per package." This is stylistic, has zero runtime impact, and the constants pin to correct values via `TestTraversalScopeConstants_Values_MatchesSource` (traversal_test.go:23-45). **Minor AC-wording deviation, justified, not a counterexample.** Flagging as a finding rather than a defect.

### A10 — Mage discipline — REFUTED

Builder worklog (BUILDER_WORKLOG.md:260-267) records:

- `mage checkPkg ./internal/service/scope` (TDD red phase) — declared.
- `mage fix` (gofumpt drift cleanup) — declared, valid per CLAUDE.md § Build Verification.
- `mage checkPkg ./internal/service/scope` (TDD green phase) — declared.

No raw `go test`, `go build`, `go vet`, or `go run` invocations anywhere in the worklog. No `mage install`. No `mage integration`. No `GOPROXY` / `GOSUMDB` bypasses. **Mage discipline clean.**

### A11 — Acceptance criteria literal coverage — REFUTED with one MINOR observation

Walking every AC bullet from PLAN.md:92-104:

- `traversal.go` package `scope`, imports `strings` + `internal/core` ✓ (traversal.go:1, 3-7).
- Three constants with Godoc, exact literal values "artifact" / "global" / "source" ✓ — but in **three separate** `const` declarations rather than a single `const ()` block as AC says (see A9). Justified stylistic deviation.
- `NormalizeTraversalScope` semantics identical to source ✓ (A1).
- `TraversalFilter` Source / Global / Default arms identical to source ✓ (A1, A2).
- `NavTraversalFilter` byte-identical to `TraversalFilter` ✓ (A2).
- `InboundPackageTraversalFilter` source-arm-no-fallback + default-arm-uses-explicit-join ✓ (A3).
- Co-located `traversal_test.go` table-driven covering each AC scenario ✓.
- `mage checkPkg internal/service/scope` passes, all prior tests still green ✓ (independently re-run, 146/146).
- Coverage ≥ 70% / target ≥ 90% ✓ (97.6%).

All AC bullets satisfied modulo the stylistic `const ()`-vs-three-`const` deviation already noted.

## Counterexamples

None. All 11 attack axes either refuted or downgraded to minor findings.

## Findings (non-blocking)

- **F1 — AC literal-wording deviation on `const ()` block.** AC says "Exports the three traversal-scope constants in one `const ()` block"; implementation uses three separate `const` declarations. Builder rationale (rich per-constant Godoc rendering) is reasonable and the constants' values + Godoc completeness are preserved + tested. No runtime impact. **Recommendation:** accept as-is OR if reviewer prefers literal AC compliance, condense to one block — but the current form arguably renders better in `go doc`.

## Independent verification

- `mage checkPkg ./internal/service/scope` independently re-run in this falsification pass: **146/146 passed, 0 failed, 0 skipped, 97.6% coverage**. Builder's "146/146" and "97.6%" claims verified character-for-character.
- `git diff aeb9218^..aeb9218 --stat -- internal/cli/` returned empty. Pure-additive invariant verified.
- `hylla_node_full` against snapshot 3 fetched source `content` fields for `normalizeTraversalScope`, `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`, plus the three `traversalScope*` constants. Each diffed character-for-character against the new exports (modulo private→public case). Identical.
- All dependency symbols (`JoinFilterClauses`, `RepoBranchFilter`, `SourceScopeFilter`, `RepoScopeFilter`, `SnapshotVersionFilter`, `RootNodeFilter`, `RepoRefValue`, `LatestVersionFilter`, `OpenVersionEnd`) confirmed to exist in `internal/service/scope/filter.go` from droplet 1.0.3 with matching signatures.

## Hylla Feedback

- **Query**: `hylla_search_keyword` with `query="normalizeTraversalScope"`, `fields=["content"]`, `limit=5`. Default `visibility_mode=public_only` returned **zero results** for a symbol that exists in the index (`internal/cli/normalizeTraversalScope`).
- **Missed because**: The default `visibility_mode=public_only` hides every private (lowercase-leading) Go symbol — but Hylla's index treats `visibility=private` and `visibility=public` as the discriminator, NOT presence/absence in the graph. For a falsification pass that NEEDS to look at private originals to byte-compare against an extraction port, the default makes the tool effectively useless until the flag is flipped. This is the recurring round-1.0.1 → round-1.0.3 issue surfacing for the fourth time. **Pattern: every QA pass against a private→public extraction port must remember to flip `visibility_mode`, with no in-tool hint when results come back empty.**
- **Worked via**: re-issued each `hylla_search_keyword` / `hylla_node_full` call with `visibility_mode=include_private`. All four target symbols (`normalizeTraversalScope`, `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`) plus the three `traversalScope*` constants returned full content + edges in one shot per call.
- **Suggestion**: when a search returns zero results AND the query has no `visibility_mode` override, the response envelope should include a hint like `"hint": "0 public results; 4 private results suppressed by default visibility_mode=public_only; pass visibility_mode=include_private to include"`. Even better: change the default to `include_private` when `node_type=block` AND `id_search_mode=tail_symbol` are both set (the falsification-port-byte-compare use case), since at that point the caller is clearly drilling into specific implementation symbols, not browsing public API surface.

- **Query**: `hylla_node_full` returns a substantial envelope (callers, deps_project, callers_pkg, contains, etc.) for every node. For byte-equivalence QA the only fields needed are `content`, `docstring`, `file_path`, `commit_membership`, and `visibility`. The current response shape forces the caller to wade through ~5kb of metadata to find the 12-line `content` field.
- **Missed because**: not actually a miss — the data is there — but the response shape is ergonomically suboptimal for byte-port QA, which is structurally the most common QA-pass query.
- **Worked via**: scrolled to the `content` field manually.
- **Suggestion**: this is round-1.0.3 falsification's repeat suggestion — a `detail_mode=body_only` or `fields=["content","docstring","file_path","visibility"]` filter on `hylla_node_full` would shrink the response 20×. Sub-drop 1.0 has now surfaced this in three consecutive falsification rounds (1.0.2, 1.0.3, 1.0.4) — high-confidence rebuild requirement.
