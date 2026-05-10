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
