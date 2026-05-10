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

## Droplet 1.0.2 — Round 1

- **Reviewer:** go-qa-proof-agent (claude-opus-4-7[1m])
- **Reviewed commit:** `a2d14a7` (`feat(scope): add parse.go (1.0.2) — Parse* scope ref helpers`)
- **Builder verdict reviewed:** complete (round 1; mage checkPkg PASS first try, 54/54 tests, 100% coverage)
- **Verdict:** **PASS**

### Phase A — Acceptance criteria

| AC | Bullet | Status | Evidence |
|---|---|---|---|
| AC1 | `parse.go` declares package `scope`, imports `core` for `core.ArtifactRef` | PASS | `parse.go:1` `package scope`; `parse.go:7` imports `github.com/evanmschultz/hylla/internal/core`. Plus `fmt` + `strings` (necessary for the implementation, beyond the AC's literal mention but consistent with source's import set). |
| AC2 | `ParseArtifactRef` semantics identical to `internal/cli/mcp_queries.go:81-95` `parseArtifactRef` | PASS | `parse.go:19-33` line-by-line port: `TrimSpace(value)` → empty error → `SplitN(value, "@", 2)` → `TrimSpace(parts[0])` → empty-id error → `len(parts) == 2 → TrimSpace(parts[1])` → return. See Phase B side-by-side. |
| AC3 | `ParseOptionalRepoRef` semantics identical to `internal/cli/mcp_tools.go:1804-1811` `parseOptionalRepoRef` | PASS | `parse.go:42-48` line-by-line port: `TrimSpace(value)` → empty returns zero ref no error → else delegate to `ParseArtifactRef`. |
| AC4 | `ParseScopedRepoRef` semantics identical to `internal/cli/mcp_tools.go:1762-1777` `parseScopedRepoRef` | PASS | `parse.go:59-73` line-by-line port: delegate to `ParseOptionalRepoRef` → propagate err → `TrimSpace(branchValue)` → empty branch returns repoRef → empty ArtifactID with non-empty branch errors `"branch requires artifact_ref"` → assign `repoRef.Branch = branch` → return. |
| AC5 | `parse_test.go` covers empty, bare, `@branch` empty-id error, `ParseScopedRepoRef` combinatorics | PASS | 26 distinct table cases (10 ParseArtifactRef + 5 ParseOptionalRepoRef + 11 ParseScopedRepoRef) — every AC-enumerated case present plus extras (whitespace-only, two-`@`-signs, branch-override-with-upstream-error). All `t.Parallel()` outer + inner. |
| AC6 | `mage checkPkg internal/service/scope` PASS + coverage stays high (≥ 90%) | PASS | Builder reports 54/54 tests across both droplets (25 from 1.0.1 + 29 from 1.0.2), 100.0% line coverage on the package, 1.29s wall. Exceeds AC threshold and the 70% repo floor. TDD red-then-green sequence documented in worklog. |

### Phase B — Behavior parity vs source-of-truth

Side-by-side line comparison of `internal/service/scope/parse.go` vs source helpers:

**`ParseArtifactRef` (parse.go:19-33) vs `parseArtifactRef` (mcp_queries.go:81-95)**

| Step | Source | New | Match |
|---|---|---|---|
| Trim input | `value = strings.TrimSpace(value)` | identical | PASS |
| Empty error | `fmt.Errorf("artifact_ref is empty")` | identical | PASS |
| Split | `parts := strings.SplitN(value, "@", 2)` | identical | PASS |
| Build ref | `core.ArtifactRef{ArtifactID: strings.TrimSpace(parts[0])}` | identical | PASS |
| Empty-id error | `fmt.Errorf("artifact_ref artifact_id is empty")` | identical | PASS |
| Branch assign | `if len(parts) == 2 { ref.Branch = strings.TrimSpace(parts[1]) }` | identical | PASS |
| Return | `return ref, nil` | identical | PASS |

**`ParseOptionalRepoRef` (parse.go:42-48) vs `parseOptionalRepoRef` (mcp_tools.go:1804-1811)**

| Step | Source | New | Match |
|---|---|---|---|
| Trim | `value = strings.TrimSpace(value)` | identical | PASS |
| Empty zero-no-error | `return core.ArtifactRef{}, nil` | identical | PASS |
| Delegate | `return parseArtifactRef(value)` | `return ParseArtifactRef(value)` (renamed to exported) | PASS |

**`ParseScopedRepoRef` (parse.go:59-73) vs `parseScopedRepoRef` (mcp_tools.go:1762-1777)**

| Step | Source | New | Match |
|---|---|---|---|
| Delegate optional | `repoRef, err := parseOptionalRepoRef(repoRefValue)` | `repoRef, err := ParseOptionalRepoRef(repoRefValue)` | PASS |
| Err propagation | `return core.ArtifactRef{}, err` | identical | PASS |
| Trim branch | `branch := strings.TrimSpace(branchValue)` | identical | PASS |
| Empty branch early-return | `if branch == "" { return repoRef, nil }` | identical | PASS |
| Empty-id error | `fmt.Errorf("branch requires artifact_ref")` | identical | PASS |
| Branch override | `repoRef.Branch = branch` | identical | PASS |
| Return | `return repoRef, nil` | identical | PASS |

No semantic drift. Naming (PascalCase vs camelCase), Godoc, whitespace differ only as required by the rename + extraction. Observable behavior is byte-for-byte identical for every documented input.

### Phase C — Godoc completeness (CLAUDE.md § Structure + Style)

- `ParseArtifactRef` Godoc: `parse.go:10-18`. Present. Explains *why* — documents the trim+split+empty-id semantics, ties back to the source helper, names the exact "@branch" empty-id error case so future readers understand the contract. Permissive about input whitespace, strict about empty halves.
- `ParseOptionalRepoRef` Godoc: `parse.go:35-41`. Present. Explains the empty-vs-non-empty fork plus the inherited-error path through `ParseArtifactRef`.
- `ParseScopedRepoRef` Godoc: `parse.go:50-58`. Present. Explains the two-stage parse, the trim of `branchValue`, the "branch requires artifact_ref" error case, and the unconditional override of any embedded branch.
- File-level package doc: not required on `parse.go` because the package doc lives on `field.go` (1.0.1) per parent N.3 — `field.go` is the dependency leaf and the AC-designated home for the package comment. Verified `field.go:1-11` carries it.
- Test-file Godoc: `parse_test.go:1-8` file-level comment + per-test Godoc at lines 17-21, 115-119, 185-190. Coverage complete; CLAUDE.md § Tests does not require Godoc on every subtest.

### Phase D — N.7 invariant (no `internal/cli/` writes)

- `git diff --stat HEAD~1..HEAD -- internal/cli/` returns empty (no output, exit 0). Confirmed.
- Full diff stat for HEAD shows only `internal/service/scope/parse.go` (+73), `internal/service/scope/parse_test.go` (+299), and the drop's `BUILDER_WORKLOG.md` + `PLAN.md` updates. Zero entries under `internal/cli/`.
- The earlier `chore(fmt)` commit (`74a8ee4`) is two commits behind HEAD, was authored by the orchestrator as project-wide gofumpt hygiene, and is not part of droplet 1.0.2's commit. Not in scope of this round's N.7 check.

### Phase E — Pure-additive

Droplet 1.0.2's commit (`a2d14a7`) adds two new files (`parse.go`, `parse_test.go`) to the existing `internal/service/scope/` directory. No modifications to any other Go file in the repo. Pure-additive invariant satisfied.

### Phase F — Hylla Feedback section reality-check

Worklog round 1.0.2 (`BUILDER_WORKLOG.md:158-166`) carries a substantive `## Hylla Feedback` section documenting one real miss + one real ergonomic gripe:

- **Confirmed working:** `hylla_search_keyword(query="parseScopedRepoRef", visibility_mode=include_private, fields=["content"])` returned the expected node on first try — the round-1 1.0.1 visibility-mode learning held across rounds.
- **Substantive miss:** `hylla_node_full(node_id=…/parseScopedRepoRef, detail_mode=raw)` returned a 129,563-character payload that exceeded the tool's max-token output and forced a write-to-tempfile fallback. Same pattern for `parseOptionalRepoRef` (120,572 chars). The function bodies themselves are ~15 LOC; the response is ~130KB.
  - **Cause:** `detail_mode=raw` appears to inline every reverse-edge row + every neighbor's full content + summary embedding payloads without trimming against per-node body size.
  - **Worked via:** direct `Read` of `internal/cli/mcp_tools.go` lines 1760-1838 with `offset`/`limit` after `rg` returned line numbers.
  - **Suggestion:** (1) cap `detail_mode=raw` payload with `Truncated: true` + `next_offset` cursor, OR (2) split into `raw_node` (just the node) vs `raw_full` (current behavior).

The miss is plausible (verified independently — `node_full` raw mode is known to fan out via reverse edges), the recovery path was correct (direct `Read` of the source file with line-range), and the suggested fix is constructive. Section content satisfies the AC's "substantive content" requirement.

The worklog also flags an out-of-scope `Bash` permission denial pattern for `grep`/`awk`/`rg` — correctly routed as orchestrator-facing rather than Hylla-facing. Acceptable framing.

### Findings

None. All six phases clean.

### Conclusion

PASS. Droplet 1.0.2 (`parse.go` + `parse_test.go`) meets every acceptance criterion:

- Production code is a faithful semantic port of the three source-of-truth helpers (`parseArtifactRef`, `parseOptionalRepoRef`, `parseScopedRepoRef`). Side-by-side comparison shows byte-for-byte identical control flow with only the rename + Godoc additions.
- Tests cover the full AC matrix with 26 cases (10 + 5 + 11) plus parent-test wrappers. 54/54 package tests pass with 100% line coverage.
- Pure-additive invariant held; N.7 (no `internal/cli/` writes) held.
- Godoc complete with rationale on all three exported declarations; package doc correctly lives on `field.go` per parent N.3.
- `mage checkPkg` green across all stages on first attempt (TDD red-then-green documented).
- Hylla Feedback section records one substantive miss (`node_full(detail_mode=raw)` payload bloat) with constructive suggestion.

Droplet 1.0.2 may stand as `done`. Droplet 1.0.3 (`filter.go`) unblocked per `_BLOCKERS.toml`.

