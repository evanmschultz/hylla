# DROP_1.0 — Build QA Proof

Append a `## Droplet 1.0.M — Round K` section per build-QA proof attempt. See `../../WORKFLOW.md` § "File Lifecycle" — append-round single-file pattern. Never `git rm` rounds; every round stays in tree for audit.

## Droplet 1.0.1 — Round 1

- **Reviewer:** go-qa-proof-agent (claude-opus-4-7[1m])
- **Reviewed commit:** `b770aea` (`feat(scope): add field.go (1.0.1) — StringField + BoolField`)
- **Builder verdict reviewed:** complete (round 2)
- **Verdict:** **PASS**

### Phase A — Acceptance criteria

| AC | Bullet | Status | Evidence |
|---|---|---|---|
| AC1 | `field.go` declares package `scope` with package-level doc comment matching the AC wording | PASS | `field.go:1-12` declares `package scope` (line 12) with multi-paragraph Godoc covering "shared scope-resolution helpers, traversal-scope constants, and DQL filter primitives extracted from internal/cli for use by the typed service-layer packages under internal/service/" — verbatim match to AC plus an extra paragraph documenting the no-DI design and the Phase 2 deletion plan. |
| AC2 | `StringField(node map[string]any, key string) string` semantics identical to `internal/cli/mcp_nav.go:128-139` | PASS | `field.go:24-35` mirrors `mcp_nav.go:128-139` line-for-line: `value, ok := node[key]` + early `""` return; type-switch with `string` arm `TrimSpace(typed)` and `default` arm `TrimSpace(fmt.Sprint(typed))`. Identifier capitalization is the only diff. |
| AC3 | `BoolField(node map[string]any, key string) bool` with the type-switch semantics documented in the AC | PASS | `field.go:45-58` mirrors `mcp_nav.go:142-155` line-for-line: missing-key `false`; `case bool: return typed`; `case string: EqualFold(TrimSpace(typed), "true")`; `default: EqualFold(TrimSpace(fmt.Sprint(typed)), "true")`. Behavior parity verified for the json.Number / int / Stringer-trick cases the AC explicitly calls out. |
| AC4 | Co-located `field_test.go` table-driven tests cover all enumerated cases | PASS | `field_test.go` has 9 explicit StringField cases (nil map, missing key, string passthrough, whitespace trim, empty string, int, float64, bool-via-Sprint, json.Number) and 14 explicit BoolField cases (nil map, missing key, bool-true/false passthrough, "true"/"True"/"TRUE"/"false", whitespace-around-true, "other", empty string, json.Number 1, int 0, struct default arm). All AC-enumerated cases present plus extras. Mage reports 25 tests (subtest count matches the table-row totals). |
| AC5 | `mage checkPkg internal/service/scope` PASS + coverage ≥ 90% | PASS | Builder Round 2 reports `mage checkPkg ./internal/service/scope` PASS across Setup/Format/Vet/Lint/Tests stages, 25/25 tests, 100.0% line coverage on the package. Exceeds the 90% AC threshold and the 70% repo floor. |

### Phase B — Behavior parity vs source-of-truth

Side-by-side comparison of `internal/service/scope/field.go` vs `internal/cli/mcp_nav.go:120-155`:

- **`StringField` (new) vs `stringField` (source)**: identical control flow — `node[key]` lookup, early `""` return on missing, type-switch with `string` arm `TrimSpace(typed)` and `default` arm `TrimSpace(fmt.Sprint(typed))`. Observable behavior matches for every input.
- **`BoolField` (new) vs `boolField` (source)**: identical control flow — `node[key]` lookup, early `false` return on missing, three-arm type-switch (`bool`, `string`, `default`), each arm using the same call shape (`EqualFold(TrimSpace(...), "true")` for the string and default arms). Observable behavior matches.

No semantic drift. Whitespace, naming (PascalCase ↔ camelCase), and Godoc differ — all permitted by the AC.

### Phase C — Godoc completeness (CLAUDE.md § Structure + Style)

- Package doc: `field.go:1-11` (multi-paragraph). Present.
- `StringField` Godoc: `field.go:19-23`. Present. Explains *why* — documents the lossy-but-permissive `fmt.Sprint` fallback so future readers do not "fix" what looks like a bug, and ties back to the source helper.
- `BoolField` Godoc: `field.go:37-44`. Present. Explains *why* — documents the same lossy fallback, plus the `json.Number("1")` false-yield gotcha and the Stringer-trick `true` outcome, both inherited from the source semantics.

Test file Godoc: file-level comment at `field_test.go:1-4`, plus per-test Godoc at lines 12-15 and 92-96. Coverage is complete; CLAUDE.md § Tests does not require Godoc on every subtest in the table.

### Phase D — N.7 invariant (no `internal/cli/` writes)

- `git show --stat b770aea` shows changes in `internal/service/scope/field.go`, `internal/service/scope/field_test.go`, plus the drop's `BUILDER_WORKLOG.md` and `PLAN.md`. Zero entries under `internal/cli/`.
- `git diff --stat b770aea~1..b770aea -- internal/cli/` returned no output.

Invariant held. The chore(fmt) commit `74a8ee4` (which did touch `internal/cli/mcp_tools.go` for gofumpt formatting) is a separate orchestrator-authored hygiene commit, not part of droplet 1.0.1's diff. Per CLAUDE.md § Build Discipline that commit is project hygiene, not feature work, so it does not violate N.7.

### Phase E — Pure-additive

Droplet 1.0.1's commit (`b770aea`) adds two new files in a freshly-created `internal/service/scope/` directory. No modifications to any other Go file. Pure-additive invariant satisfied.

### Phase F — Hylla Feedback section reality-check

- Round 1 worklog (`BUILDER_WORKLOG.md:48-54`) has a substantive `## Hylla Feedback` section documenting one real miss:
  - **Query**: `hylla_search_keyword(query="stringField boolField", fields=["content"], limit=5)` returned zero results.
  - **Cause**: default `visibility_mode=public_only` excluded the lowercase private helpers (private package-level Go functions); plus suspected AND-across-tokens behavior on multi-word keyword queries against camelCase identifiers.
  - **Worked via**: `hylla_search_keyword(query="stringField", visibility_mode="include_private")` returned the node on first try.
  - **Suggestion**: default `visibility_mode=include_private` for `id_search_mode=tail_symbol` plus a zero-result hint when public-only would have hidden private matches.
- Reality check: the cited symbols (`stringField`, `boolField`) are private package-level functions in `internal/cli/mcp_nav.go:128`/`142`. The default-public-only filter behavior is documented in CLAUDE.md § "Hylla Query Hygiene" implicitly via the visibility_mode parameter. The miss is plausible and the suggested fix is constructive. The fallback path (single-symbol query + `visibility_mode=include_private`) is the right recovery per CLAUDE.md's "exhaust every Hylla search mode" rule.
- Round 2 records "None" — correct for a verification-only round with no Hylla queries.

### Findings

None. All six phases clean.

### Conclusion

PASS. Droplet 1.0.1 (`field.go` + `field_test.go`) meets every acceptance criterion:
- Production code is a faithful semantic port of the source-of-truth helpers in `internal/cli/mcp_nav.go:120-155`.
- Tests cover the full AC matrix with 25 cases + 100% line coverage.
- Pure-additive invariant held; N.7 (no `internal/cli/` writes) held.
- Godoc complete with rationale on both exported declarations and the package.
- `mage checkPkg` green across all stages.

Droplet 1.0.1 may stand as `done`. Droplet 1.0.2 (`parse.go`) unblocked per `_BLOCKERS.toml`.

