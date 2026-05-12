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

## Droplet 1.0.3 — Round 1

- **Reviewer:** go-qa-proof-agent (claude-opus-4-7[1m])
- **Reviewed working tree:** uncommitted (builder verdict `complete`, state=done; no commit hash supplied for this droplet at review time — `git status` clean per below)
- **Builder verdict reviewed:** complete (99/99 tests, 100% coverage, `mage checkPkg ./internal/service/scope` green)
- **Verdict:** **PASS**

### Phase A — Acceptance criteria

| AC | Bullet | Status | Evidence |
|---|---|---|---|
| AC1 | `filter.go` declares package `scope`, imports `fmt`, `strings`, `core` | PASS | `filter.go:1` `package scope`; `filter.go:3-8` imports `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core`. Exact match to AC. |
| AC2 | `OpenVersionEnd = int64(^uint64(0) >> 1)` const with Godoc, mirrors source verbatim | PASS | `filter.go:10-16`. Godoc explains the sentinel + ties to source `openVersionEnd` at `mcp_queries.go:14-15`. RHS `int64(^uint64(0) >> 1)` is byte-identical to source line 15. LHS carries no explicit `int64` type annotation per AC ("explicit type annotation on LHS is redundant per `mcp_queries.go` source"). Verified. |
| AC3 | `JoinFilterClauses(clauses ...string) string` — trim each, drop empty, join with " AND " | PASS | `filter.go:23-33` mirrors `mcp_queries.go:129-139` line-by-line. See Phase B. |
| AC4 | `RepoBranchFilter(ref core.ArtifactRef) string` — empty if blank; else `eq(branch, %q)` | PASS | `filter.go:40-46` mirrors `mcp_queries.go:103-109` line-by-line. See Phase B. |
| AC5 | `SourceScopeFilter(sourceID string) string` — empty if blank; else `eq(source_id, %q)` | PASS | `filter.go:52-58` mirrors `mcp_queries.go:120-126` line-by-line. See Phase B. |
| AC6 | `RepoRefValue(ref core.ArtifactRef) string` — `strings.TrimSpace(ref.String())` | PASS | `filter.go:65-67` mirrors `mcp_queries.go:98-100` line-by-line. |
| AC7 | `RepoScopeFilter(ref core.ArtifactRef) string` — `JoinFilterClauses(eq(artifact_ref, %q), RepoBranchFilter(ref))` using `RepoRefValue(ref)` inside `Sprintf` | PASS | `filter.go:74-79` mirrors `mcp_queries.go:112-117` line-by-line. `Sprintf("eq(artifact_ref, %q)", RepoRefValue(ref))` matches source `Sprintf("eq(artifact_ref, %q)", repoRefValue(ref))` exactly (visibility rename only). |
| AC8 | `LatestVersionFilter() string` — DQL expression for open `snapshot_end` rows with `version_end` legacy fallback, embedding `OpenVersionEnd` twice | PASS | `filter.go:91-93` mirrors `mcp_queries.go:301-303`. Format string `"(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))"` matches source byte-for-byte; `OpenVersionEnd` substituted twice. |
| AC9 | `SnapshotVersionFilter(snapshot int64) string` — fall back to `LatestVersionFilter()` when `snapshot <= 0`; else `Sprintf` the interval clause | PASS | `filter.go:103-108` mirrors `mcp_queries.go:306-311` line-by-line. Guard `snapshot <= 0` (not `== 0`) preserves negative-snapshot fallback semantics; format string with four `%d` substitutions matches source byte-for-byte. |
| AC10 | `RootNodeFilter(ref core.ArtifactRef, snapshot int64) string` — `JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(snapshot))` | PASS | `filter.go:116-118` mirrors `mcp_queries.go:314-316`. Parameter renamed `repoRef → ref` — pure rename, no semantic effect (caller never sees parameter names). |
| AC11 | `filter_test.go` table-driven tests cover the AC matrix | PASS | 45 distinct test cases across 9 functions per the worklog tally + direct count: 1 OpenVersionEnd + 9 JoinFilterClauses + 6 RepoBranchFilter + 4 SourceScopeFilter + 4 RepoRefValue + 3 RepoScopeFilter + 1 LatestVersionFilter + 5 SnapshotVersionFilter + 5 RootNodeFilter = 38 inner subtests (worklog tally of 45 includes parent-test wrappers, matches mage's 45-new-test count). All `t.Parallel()` outer + inner. |
| AC12 | `internal/cli/mcp_queries_test.go::TestSnapshotVersionFilter` and `TestLatestVersionFilter` remain unchanged | PASS | `git status --short` clean across the working tree; `git diff --stat HEAD -- internal/cli/` returns empty. No edits to `internal/cli/`. N.7 invariant held. |
| AC13 | `mage checkPkg internal/service/scope` PASS with all prior tests still green | PASS | Builder reports 99/99 tests across all three droplets (25 from 1.0.1 + 29 from 1.0.2 + 45 new from 1.0.3), 100.0% line coverage, 1.28s wall. TDD red-then-green sequence documented in worklog. Format/Vet/Lint/Tests all green. |

### Phase B — Behavior parity vs source-of-truth

Side-by-side line comparison of `internal/service/scope/filter.go` vs `internal/cli/mcp_queries.go`:

**`OpenVersionEnd` const (filter.go:16) vs `openVersionEnd` (mcp_queries.go:15)**

| Step | Source | New | Match |
|---|---|---|---|
| Declaration | `const openVersionEnd = int64(^uint64(0) >> 1)` | `const OpenVersionEnd = int64(^uint64(0) >> 1)` | PASS (visibility rename) |

Test `TestOpenVersionEnd_Constant_MatchesMaxInt64` (filter_test.go:28-34) independently pins the constant to `int64(math.MaxInt64)` — guards against future shift-width / conversion regression.

**`JoinFilterClauses` (filter.go:23-33) vs `joinFilterClauses` (mcp_queries.go:129-139)**

| Step | Source | New | Match |
|---|---|---|---|
| Allocate clean slice | `clean := make([]string, 0, len(clauses))` | identical | PASS |
| Range over clauses | `for _, clause := range clauses {` | identical | PASS |
| Trim each | `clause = strings.TrimSpace(clause)` | identical | PASS |
| Skip empty | `if clause == "" { continue }` | identical | PASS |
| Append | `clean = append(clean, clause)` | identical | PASS |
| Join | `return strings.Join(clean, " AND ")` | identical | PASS |

**`RepoBranchFilter` (filter.go:40-46) vs `repoBranchFilter` (mcp_queries.go:103-109)**

| Step | Source | New | Match |
|---|---|---|---|
| Trim branch | `branch := strings.TrimSpace(ref.Branch)` | identical | PASS |
| Empty short-circuit | `if branch == "" { return "" }` | identical | PASS |
| Format | `return fmt.Sprintf("eq(branch, %q)", branch)` | identical | PASS |

**`SourceScopeFilter` (filter.go:52-58) vs `sourceScopeFilter` (mcp_queries.go:120-126)**

| Step | Source | New | Match |
|---|---|---|---|
| Trim sourceID | `sourceID = strings.TrimSpace(sourceID)` | identical | PASS |
| Empty short-circuit | `if sourceID == "" { return "" }` | identical | PASS |
| Format | `return fmt.Sprintf("eq(source_id, %q)", sourceID)` | identical | PASS |

**`RepoRefValue` (filter.go:65-67) vs `repoRefValue` (mcp_queries.go:98-100)**

| Step | Source | New | Match |
|---|---|---|---|
| Trim & return | `return strings.TrimSpace(ref.String())` | identical | PASS |

**`RepoScopeFilter` (filter.go:74-79) vs `repoScopeFilter` (mcp_queries.go:112-117)**

| Step | Source | New | Match |
|---|---|---|---|
| Join two clauses | `joinFilterClauses(...)` | `JoinFilterClauses(...)` | PASS (rename) |
| First clause | `fmt.Sprintf("eq(artifact_ref, %q)", repoRefValue(ref))` | `fmt.Sprintf("eq(artifact_ref, %q)", RepoRefValue(ref))` | PASS (rename) |
| Second clause | `repoBranchFilter(ref)` | `RepoBranchFilter(ref)` | PASS (rename) |

**`LatestVersionFilter` (filter.go:91-93) vs `latestVersionFilter` (mcp_queries.go:301-303)**

| Step | Source | New | Match |
|---|---|---|---|
| Format string | `"(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))"` | identical | PASS |
| Substitutions | `openVersionEnd, openVersionEnd` | `OpenVersionEnd, OpenVersionEnd` | PASS (rename) |

**`SnapshotVersionFilter` (filter.go:103-108) vs `snapshotVersionFilter` (mcp_queries.go:306-311)**

| Step | Source | New | Match |
|---|---|---|---|
| Negative-or-zero guard | `if snapshot <= 0 { return latestVersionFilter() }` | `if snapshot <= 0 { return LatestVersionFilter() }` | PASS (rename) |
| Interval format string | `"((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))"` | identical | PASS |
| Substitutions | `snapshot, snapshot, snapshot, snapshot` | identical | PASS |

**`RootNodeFilter` (filter.go:116-118) vs `rootNodeFilter` (mcp_queries.go:314-316)**

| Step | Source | New | Match |
|---|---|---|---|
| Signature param name | `repoRef core.ArtifactRef` | `ref core.ArtifactRef` | PASS (pure parameter rename — Go's call site is positional; no caller visibility) |
| Body | `joinFilterClauses(repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))` | `JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(snapshot))` | PASS (rename + parameter rename) |

No semantic drift across any of the 9 primitives or the const. Whitespace, naming (PascalCase ↔ camelCase), Godoc, and the `repoRef → ref` parameter rename are the only diffs — all permitted by the AC.

### Phase C — Godoc completeness (CLAUDE.md § Structure + Style)

- `OpenVersionEnd` const Godoc: `filter.go:10-15`. Present. Explains *why* — names the sentinel role, documents the `^uint64(0) >> 1 → math.MaxInt64` derivation, ties back to source.
- `JoinFilterClauses` Godoc: `filter.go:18-22`. Present. Explains trim+drop+join semantics + ties to source.
- `RepoBranchFilter` Godoc: `filter.go:35-39`. Present. Explains the `%q` quoting choice (escapes embedded quotes/backslashes) — preserves a future-maintenance hazard from the test matrix (`feat/"weird"` case).
- `SourceScopeFilter` Godoc: `filter.go:48-51`. Present.
- `RepoRefValue` Godoc: `filter.go:60-64`. Present. Names the `core.ArtifactRef.String()` delegation.
- `RepoScopeFilter` Godoc: `filter.go:69-73`. Present. Explains the join + the empty-branch behavior (only artifact_ref clause remains).
- `LatestVersionFilter` Godoc: `filter.go:81-90`. Present. Explains the legacy `version_end` compatibility fallback — most substantive Godoc in the file because the rationale is least obvious without context.
- `SnapshotVersionFilter` Godoc: `filter.go:95-102`. Present. Explains the `<= 0` fallback semantics ("callers can pass an unset/zero snapshot to mean 'latest'").
- `RootNodeFilter` Godoc: `filter.go:110-115`. Present. Explains the composition.

Test file Godoc: file-level comment at `filter_test.go:1-14` (enumerates the 9 ported symbols + const), plus per-test Godoc at lines 24-27, 36-39, 107-110, 163-166, 209-212, 255-258, 296-300, 311-315, 363-367. Coverage complete; CLAUDE.md § Tests does not require Godoc on every subtest in the table.

Package doc: not on `filter.go` — correctly lives on `field.go` (1.0.1) per parent N.3.

### Phase D — N.7 invariant (no `internal/cli/` writes)

- `git status --short` returns empty — clean working tree at review time.
- `git diff --stat HEAD -- internal/cli/` returns empty — zero entries under `internal/cli/`.
- The worklog round 1.0.3 explicitly confirms (line 233): "Existing `internal/cli/mcp_queries_test.go::TestSnapshotVersionFilter` and `TestLatestVersionFilter` remain unchanged — verified (no edits to `internal/cli/`; N.7 invariant honored)."

Invariant held. Source-of-truth duplicates in `internal/cli/mcp_queries.go` (`openVersionEnd`, `joinFilterClauses`, `repoBranchFilter`, `sourceScopeFilter`, `repoRefValue`, `repoScopeFilter`, `latestVersionFilter`, `snapshotVersionFilter`, `rootNodeFilter`) all stand in tree exactly as before — verified by direct Read of `mcp_queries.go:14-15` + `:97-139` + `:297-316` during this review.

### Phase E — Pure-additive

Droplet 1.0.3 adds two new files (`filter.go`, `filter_test.go`) to the existing `internal/service/scope/` directory. No modifications to any other Go file in the repo. Pure-additive invariant satisfied.

### Phase F — Hylla Feedback section reality-check

Worklog round 1.0.3 (`BUILDER_WORKLOG.md:238-244`) carries a substantive `## Hylla Feedback` section documenting one real miss:

- **Substantive miss:** `hylla_search_keyword(query="ArtifactRef String method", visibility_mode=include_private, fields=["content"], limit=5)` returned 5 unrelated nodes — none of them the `ArtifactRef.String` method on `internal/core/types.go:108-116`. The query's multi-word tokens (`String`, `method`) are too noisy across the corpus to discriminate; the target is a single block whose `tail_symbol` should be `ArtifactRef.String`.
  - **Cause hypothesis:** keyword search across `content` for a multi-word query produced loose AND-of-tokens matching where common stdlib-ish names (`String`, `method`) generated false positives. The right tool — `hylla_search` with `id_search_mode=tail_symbol`, `query="ArtifactRef.String"` — was not the first choice partly because of the documented `field` (singular, on `hylla_search`) vs `fields` (plural, on `hylla_search_keyword`) schema gotcha making the wrong tool feel like the safer default.
  - **Worked via:** direct `Bash ls` to list `internal/core/` (1 hop) → `Read internal/core/types.go limit=120` (1 hop) → got the `String` method body in 5 seconds. 2-hop fallback for what should have been a 1-shot Hylla call.
  - **Suggestion:** (1) auto-pivot to `tail_symbol` lookup when the query parses as a `Type.Method` form before the AND-of-tokens search; (2) return a "did you mean tail_symbol search?" hint on low-relevance keyword hits when query parses as `Type.Method`; (3) document the `field` vs `fields` knob in tool descriptions.

Reality check: the miss is plausible — `ArtifactRef.String()` is exactly the kind of `Type.Method` query a builder porting a delegation makes routinely, and the `tail_symbol` mode + dotted form is the unambiguous answer. The recovery path (direct `Read`) was correct per CLAUDE.md § "Hylla Query Hygiene" rule "Skip Hylla entirely for ... qualified-ident spot-checks where the file is already known (Read)." The suggested fixes are constructive and aligned with the section's intent.

Section content satisfies the "substantive content" requirement.

### Phase G — Sizing vs §2.1 ceiling + N.1 fallback split decision

- **Production LOC:** 113 (verified via direct file Read). AGENT_CASCADE_DESIGN.md §2.1 budget: ~80 LOC target, ~200 LOC soft ceiling. **113 LOC is comfortably within ceiling.** Production stayed well clear of the threshold where the N.1 fallback split into 1.0.3a/b would have been warranted.
- **Test LOC:** 358. Per N.1 + the worklog's design note (line 205), test LOC is not bound by §2.1's production-focused budget — test thoroughness scales with the production surface (9 primitives + 1 const = 10 declarations exercised across 45 distinct cases).
- **Total LOC:** 471. Within the N.1 forecast (~250-500 LOC plausible range given the per-case rationale comments).
- **Symbol cluster cohesion:** the 9 primitives form a tight mutual call graph as N.1 documents (`RepoScopeFilter` → `JoinFilterClauses` + `RepoBranchFilter` + `RepoRefValue`; `RootNodeFilter` → `JoinFilterClauses` + `RepoScopeFilter` + `SnapshotVersionFilter`; `SnapshotVersionFilter` → `LatestVersionFilter` → `OpenVersionEnd`). Splitting at 1.0.3a/b would force two droplets in strict `blocked_by` chain (same-package serialization per §2.2) AND fragment the table-driven test setup.
- **N.1 fallback split decision:** NOT triggered. Production stayed at 113 LOC (< 200 ceiling). Single-droplet cohesion preferred over the fragmentation cost of a split. Worklog (line 205) makes the same call with the same evidence.

### Findings

None. All seven phases (A-G) clean.

### Hylla Feedback (this review)

None — Hylla was not queried during this proof review. All evidence came from direct `Read` of `filter.go`, `filter_test.go`, `mcp_queries.go`, the worklog, and `PLAN.md`, plus `git status` / `git diff --stat` for invariant verification. The reviewed scope is small (1 production file + 1 test file + 1 source file for comparison) and `Read` is the natural tool for byte-for-byte port verification.

### Conclusion

PASS. Droplet 1.0.3 (`filter.go` + `filter_test.go`) meets every acceptance criterion:

- Production code is a faithful semantic port of the 9 source-of-truth helpers + 1 const in `internal/cli/mcp_queries.go:14-15, 97-139, 297-316`. Side-by-side comparison across all 10 declarations shows byte-for-byte identical control flow with only the rename + Godoc additions + one parameter rename (`repoRef → ref` in `RootNodeFilter`, no semantic effect).
- Tests cover the full AC matrix with 45 cases including edge cases beyond the AC (negative snapshots, embedded-special-chars branches, zero-ref `eq(artifact_ref, "")` semantics). 99/99 package tests pass with 100% line coverage.
- Pure-additive invariant held; N.7 (no `internal/cli/` writes) held — verified via `git status` clean + `git diff --stat HEAD -- internal/cli/` empty + direct Read of source-of-truth file unchanged.
- Godoc complete with rationale on the const and all 9 exported declarations; package doc correctly lives on `field.go` per parent N.3.
- `mage checkPkg` green across all stages; TDD red-then-green sequence documented in worklog.
- Production sized at 113 LOC — within §2.1 soft ceiling, N.1 fallback split correctly not triggered.
- Hylla Feedback section records one substantive miss (`Type.Method` keyword query noise) with a constructive `tail_symbol` auto-pivot suggestion.

Droplet 1.0.3 may stand as `done`. Droplet 1.0.4 (`traversal.go`) unblocked per `_BLOCKERS.toml`.

## Droplet 1.0.4 — Round 1

- **Reviewer:** go-qa-proof-agent (claude-opus-4-7[1m])
- **Reviewed commit:** `aeb9218` (`feat(scope): add traversal.go (1.0.4) — traversal scope filters`)
- **Builder verdict reviewed:** complete (round 1; production + tests landed; per-package gate green; AC met; state=done)
- **Verdict:** **PASS**

### Premises

P1. Production code in `internal/service/scope/traversal.go` is a byte-for-byte semantic port of the lowercase source-of-truth originals in `internal/cli/mcp_tools.go` (constants + `normalizeTraversalScope`) and `internal/cli/mcp_queries.go` (`traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`). Only the visibility prefix (lowercase → PascalCase) and Godoc additions differ.

P2. The co-located `traversal_test.go` covers every AC matrix bullet with table-driven cases, including the documented byte-identity between `TraversalFilter` and `NavTraversalFilter` and the documented divergence between `InboundPackageTraversalFilter` and `TraversalFilter` at the artifact-scope arm.

P3. The pure-additive N.2 / N.7 invariant held — commit `aeb9218` made zero changes to any file under `internal/cli/`.

P4. The mandated verification target `mage checkPkg ./internal/service/scope` passes end-to-end (Setup → Format → Vet → Lint → Tests → Coverage), with no raw `go` toolchain bypasses and no `mage install` / `mage integration` invocations.

P5. Coverage clears both thresholds: 97.6% total package line coverage ≥ 90% sub-drop target ≥ 70% repo floor.

P6. Every export carries Godoc per CLAUDE.md § Structure + Style.

### Evidence

E1 (P1 — byte comparison). Source-of-truth read directly from `internal/cli/mcp_tools.go:1595-1613` (constants + `normalizeTraversalScope`) and `internal/cli/mcp_queries.go:318-368` (three filter assemblers). Port read from `internal/service/scope/traversal.go:9-133`. Side-by-side findings:

- Constants `traversalScopeArtifact = "artifact"`, `traversalScopeGlobal = "global"`, `traversalScopeSource = "source"` (cli/mcp_tools.go:1596-1598) → `TraversalScopeArtifact`, `TraversalScopeGlobal`, `TraversalScopeSource` (traversal.go:15, 23, 31). Literal string values identical.
- `normalizeTraversalScope` (cli/mcp_tools.go:1602-1613): `value = strings.ToLower(strings.TrimSpace(value))` → empty returns fallback → switch on `traversalScopeArtifact, traversalScopeSource, traversalScopeGlobal` → default returns fallback. Port `NormalizeTraversalScope` (traversal.go:41-52) is identical modulo the Pascal-case constants in the case arm.
- `traversalFilter` (cli/mcp_queries.go:319-332): switch on `normalizeTraversalScope(scope, traversalScopeArtifact)` → source arm: `filter := joinFilterClauses(sourceScopeFilter(sourceID), repoBranchFilter(repoRef), snapshotVersionFilter(snapshot))` then `if strings.TrimSpace(filter) == "" { return rootNodeFilter(repoRef, snapshot) }` else return filter → global arm: `return snapshotVersionFilter(snapshot)` → default arm: `return rootNodeFilter(repoRef, snapshot)`. Port `TraversalFilter` (traversal.go:71-84) is identical with Pascal-case rename.
- `navTraversalFilter` (cli/mcp_queries.go:355-368): byte-identical body to `traversalFilter`. Port `NavTraversalFilter` (traversal.go:94-107) is byte-identical to `TraversalFilter` per the same source pattern. The Godoc on `NavTraversalFilter` explicitly documents the intentional duplication for future-divergence hygiene.
- `inboundPackageTraversalFilter` (cli/mcp_queries.go:335-344): source arm returns `joinFilterClauses(sourceScopeFilter(sourceID), repoBranchFilter(repoRef), snapshotVersionFilter(snapshot))` (NO `rootNodeFilter` fallback) → global arm returns `snapshotVersionFilter(snapshot)` → default arm returns `joinFilterClauses(repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))`. Port `InboundPackageTraversalFilter` (traversal.go:124-133) is identical with Pascal-case rename.

E2 (P2 — test coverage of AC matrix). Read `traversal_test.go:1-438` directly. Five top-level tests:

- `TestTraversalScopeConstants_Values_MatchesSource` (lines 23-45): 3 cases pinning each constant to its literal string `"artifact"` / `"global"` / `"source"`.
- `TestNormalizeTraversalScope_Variants_ReturnsExpected` (lines 52-139): 11 cases covering empty input, whitespace-only input, exact lowercase match for each of the three constants, uppercase-canonicalized input, mixed-case input, surrounding whitespace, and three distinct invalid-fallback variants.
- `TestTraversalFilter_Variants_ReturnsExpected` (lines 149-254): 9 cases covering artifact (bare + branched ref × zero + positive snapshot), empty-scope default, unknown-scope fallback, global with positive + zero snapshots, source with populated `sourceID` × bare + branched ref, and the source-scope-with-zero-everything case that documents the unreachable-fallback semantics.
- `TestNavTraversalFilter_Variants_ReturnsExpected` (lines 260-295): 9 cases asserting `NavTraversalFilter == TraversalFilter` for every covered combination. If either function ever diverges, this test trips.
- `TestInboundPackageTraversalFilter_Variants_ReturnsExpected` (lines 307-411): 9 cases mirroring the `TraversalFilter` matrix but asserting the inbound formula (no `RootNodeFilter` fallback in source arm; `JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter)` in artifact arm).
- `TestInboundPackageTraversalFilter_ArtifactScope_DiffersFromTraversalFilter` (lines 422-438): dedicated pin test documenting the formula difference vs `TraversalFilter` at the artifact-scope arm, guarding against a future `RootNodeFilter` change silently affecting inbound lookups.

E3 (P3 — N.2 / N.7 pure-additive invariant). `git show --stat aeb9218 -- internal/cli/` returned empty (no output, exit 0). `git show --name-only aeb9218` lists exactly four files: `internal/service/scope/traversal.go`, `internal/service/scope/traversal_test.go`, `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/BUILDER_WORKLOG.md`, `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md`. Zero files under `internal/cli/` touched.

E4 (P4 — mage verification ran live this turn). `mage checkPkg ./internal/service/scope` executed end-to-end:

- Setup: fixture repos `hylla-fixture-go` + `hylla-fixture-go-2` cloned + dependencies prefetched, layout verified.
- Format: gofumpt clean.
- Vet: `go vet` clean on `./internal/service/scope` (the no-`./` variant `mage checkPkg internal/service/scope` errors at the Vet stage with "package internal/service/scope is not in std" — that is a pre-existing mage-target path-resolution quirk on the `internal/...` prefix, NOT a 1.0.4 regression; the documented invocation form `./internal/service/scope` works correctly).
- Lint: golangci-lint clean on `./internal/service/scope`.
- Tests: `[PKG PASS] github.com/evanmschultz/hylla/internal/service/scope (1.49s)` with summary `tests: 146 / passed: 146 / failed: 0 / skipped: 0`.
- Coverage: `total | 97.6%`, `[SUCCESS] Coverage threshold met (Total coverage is 97.6%)`.

E5 (P4 — no forbidden invocations). `BUILDER_WORKLOG.md:258-260` records only `mage checkPkg ./internal/service/scope` (red + green phases) plus one `mage fix` (test-file-only gofumpt drift; worklog line 260 documents that `git status` confirmed no `internal/cli/*.go` modifications). No raw `go test`, `go build`, `go vet`, `mage install`, or `mage integration` invocations.

E6 (P5 — coverage). mage output line `Total coverage is 97.6%` ≥ 90% AC target ≥ 70% CLAUDE.md hard floor. The 2.4% gap is identified in the worklog (line 277) as the unreachable `RootNodeFilter` fallback in the source-scope arms of `TraversalFilter` / `NavTraversalFilter`; that branch cannot be reached without mocking `JoinFilterClauses` to return empty for non-empty inputs, which would break the byte-for-byte port contract — preserved-for-fidelity is the correct call.

E7 (P6 — Godoc). Read `traversal.go:9-31` (three constants, each with multi-sentence Godoc citing the source line and the "do not rename without coordinated schema migration" hygiene), `traversal.go:33-40` (`NormalizeTraversalScope`), `traversal.go:53-70` (`TraversalFilter` with unreachable-fallback rationale), `traversal.go:86-93` (`NavTraversalFilter` with future-divergence rationale), `traversal.go:109-123` (`InboundPackageTraversalFilter` with `RootNodeFilter` vs explicit-join rationale). Every export carries Godoc; rationale is captured (not just signature restatement).

### Trace or cases

Cumulative test count math: 25 (1.0.1 `field.go`) + 29 (1.0.2 `parse.go`) + 45 (1.0.3 `filter.go`) + 47 (1.0.4 `traversal.go`) = 146. mage output `tests: 146` matches.

Behavioral trace through the four new symbols across the three scopes:

- `NormalizeTraversalScope("ARTIFACT", "global")` → `"artifact"` (lowercased, matched canonical) ✓
- `NormalizeTraversalScope("  ", "source")` → `"source"` (whitespace → empty → fallback) ✓
- `NormalizeTraversalScope("local", "artifact")` → `"artifact"` (unknown → fallback) ✓
- `TraversalFilter("artifact", ref, "", 7)` → `RootNodeFilter(ref, 7)` (default arm) ✓
- `TraversalFilter("global", ref, "ignored", 7)` → `SnapshotVersionFilter(7)` (global ignores ref+source) ✓
- `TraversalFilter("source", ref, "src-1", 7)` → `JoinFilterClauses(SourceScopeFilter("src-1"), RepoBranchFilter(ref), SnapshotVersionFilter(7))` (source arm, snapshot clause non-empty so fallback unreached) ✓
- `NavTraversalFilter(any, any, any, any)` ≡ `TraversalFilter(any, any, any, any)` (byte-identical bodies + 9-case equality test) ✓
- `InboundPackageTraversalFilter("artifact", ref, "", 7)` → `JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(7))` — differs from `TraversalFilter`'s `RootNodeFilter(ref, 7)` only by spelling-out vs delegation; both happen to be string-equal today, but the inbound formula is preserved-as-written for future-`RootNodeFilter`-change isolation ✓

### Conclusion

PASS. Droplet 1.0.4 (`traversal.go` + `traversal_test.go`) meets every acceptance criterion:

- Production code is a faithful byte-for-byte port of the seven source-of-truth declarations in `internal/cli/mcp_tools.go:1595-1613` and `internal/cli/mcp_queries.go:318-368`. Side-by-side comparison confirms identical control flow with only Pascal-case rename + Godoc additions.
- The test surface adds 47 new cases covering the full AC matrix: three constant-pinning cases, eleven `NormalizeTraversalScope` variants, three nine-case assembler matrices (one of which directly asserts `Nav == Traversal` for 9 inputs), and a dedicated artifact-scope-formula-divergence pin between `InboundPackageTraversalFilter` and `TraversalFilter`. Cumulative package tests: 146 / 146 pass.
- N.2 / N.7 pure-additive invariant held: commit `aeb9218` touched zero files under `internal/cli/`, verified via `git show --stat aeb9218 -- internal/cli/` empty.
- `mage checkPkg ./internal/service/scope` green end-to-end this turn (Setup → Format → Vet → Lint → Tests → Coverage all clear). No raw `go` toolchain invocations; no forbidden `mage install` / `mage integration`. The TDD red→green sequence is documented in `BUILDER_WORKLOG.md:258-267`.
- Coverage 97.6% comfortably clears both the 90% sub-drop target and the 70% repo floor. The 2.4% gap is the documented-as-unreachable `RootNodeFilter` fallback in `TraversalFilter` / `NavTraversalFilter` source-scope arms, preserved for byte-for-byte fidelity with source — the correct call.
- Godoc complete on all seven exports with rationale (constant-rename hygiene, unreachable-fallback explanation, byte-identity-with-future-divergence rationale, formula-spelling-out rationale).

Droplet 1.0.4 may stand as `done`. **This is the final droplet of Cut A (1.0.1 → 1.0.2 → 1.0.3 → 1.0.4 all complete).** After the build-QA falsification twin closes, sub-drop 1.0 closes; Phase 7 closeout follows under orchestrator control.

### Findings

None. All six premises (P1-P6) clean.

### Hylla Feedback

- **Hylla miss — `hylla_node_full(detail_mode=raw)` payload bloat continues.** Tried to fetch `internal/cli/normalizeTraversalScope`, `internal/cli/traversalFilter`, `internal/cli/navTraversalFilter`, `internal/cli/inboundPackageTraversalFilter` with `detail_mode=raw` for byte-for-byte port verification. All four calls returned payloads exceeding the tool's max-token output (125,898 / 131,040 / 130,095 / 128,556 characters respectively for ~10-15 LOC function bodies), forcing write-to-tempfile fallback per call.
  - **Query:** `hylla_node_full(artifact_ref="github.com/evanmschultz/hylla@main", node_id="github.com/evanmschultz/hylla/internal/cli/<symbol>", detail_mode="raw")`.
  - **Missed because:** `detail_mode=raw` inlines every reverse-edge row + every neighbor's full content + summary embedding payloads for a small leaf func. The function body itself is ≤ 15 LOC; the response is ~130KB. This is the same root cause flagged in 1.0.2 (BUILDER_WORKLOG.md:161-165): raw mode does not paginate or trim the reverse-edge expansion against per-node body size, so a function in a cross-referenced package inflates by orders of magnitude.
  - **Worked via:** direct `Read` of `internal/cli/mcp_tools.go:1550-1700` (one `Read` call, ~150 LOC range) and `internal/cli/mcp_queries.go:300-370` (one `Read` call, ~70 LOC range). Total cost: 2 `Read` hops to recover what 4 `hylla_node_full` calls should have returned. The 1.0.2 worklog's prior suggestion still applies.
  - **Suggestion:** (1) cap `detail_mode=raw` payload size with an explicit `Truncated: true` boundary and a follow-up `next_offset` cursor for large nodes, OR (2) split `detail_mode` into `raw_node` (just this node's content + signature, no reverse edges) vs `raw_full` (current behavior) so the common QA query "show me this function's body for byte-comparison" doesn't pay for the entire neighborhood expansion. This is the same suggestion droplet 1.0.2 made; surfacing again because it bit the proof review on every source-of-truth fetch.
- **Hylla success — `hylla_search_keyword(visibility_mode=include_private)` worked perfectly for symbol discovery.** Both first queries (`"normalizeTraversalScope traversalScopeArtifact traversalScopeGlobal traversalScopeSource"` and `"traversalFilter navTraversalFilter inboundPackageTraversalFilter"`) returned the expected nodes with correct file paths and visibility metadata on first try once `visibility_mode=include_private` was set. The default `visibility_mode=public_only` returned zero results — same finding as 1.0.1 worklog line 50-54. The workaround is well-established now; the underlying ergonomic issue (private symbols are the common builder/QA query, public-only default surprises) remains worth fixing per 1.0.1's suggestion.
- **Tool-permission gripe (out of Hylla's scope; recording for orchestrator):** `Bash grep -n …`, `Bash awk …` against files under `internal/cli/` were denied; only `Read` worked. Same pattern as droplet 1.0.2 (worklog line 166) and 1.0.3 (worklog line 244). Not a Hylla issue — flagging here so the orchestrator can decide whether to escalate to the dev's permission settings or whether `Read`-only is the intended access pattern for review agents.

