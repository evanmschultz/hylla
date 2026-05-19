# DROP_6.5 — Builder QA Falsification

## Droplet 6.5.1 — Round 1

**Verdict:** PASS — no counterexample.

**Commit under attack:** `5adf924 feat(structural): drop 6.5.1 delete old tree at root`

**Scope claim:** Delete the old tree at root (`cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `hylla` binary) while leaving `next/`, `workflow/`, `docs/`, `resources/`, `.github/`, `.claude/`, `.hylla/`, hidden config (`.gitignore`, `.golangci.yml`, `.goreleaser.yml`), and project-root markdown (CLAUDE.md, PLAN.md, SPEC.md, legacy planning docs, etc.) byte-identical to the prior commit.

### Premises

- PLAN.md droplet 6.5.1 (lines 68–84) explicitly bounds the deletion to `cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `hylla` binary.
- A6.5.1.1 — `ls` at root shows no `cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `hylla` binary; `next/` still present.
- A6.5.1.2 — `git status` shows deletions for all old-tree tracked files; no new untracked Go files.
- A6.5.1.3 — No `mage check` (intentional broken-module state until 6.5.3).
- A6.5.1.4 — Fail loudly if any unexpected root-level Go files survive.
- WORKLOG records R1 self-claim that all four ACs PASS.

### Evidence

- `git log -1 --oneline` → `5adf924 feat(structural): drop 6.5.1 delete old tree at root`.
- `git show --stat 5adf924` tail → `404 files changed, 22 insertions(+), 145661 deletions(-)`.
- `git diff-tree --no-commit-id --diff-filter=M --name-status -r 5adf924` → only `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/BUILDER_WORKLOG.md` and `.../PLAN.md` (expected — droplet self-records state + worklog round).
- `git diff-tree --no-commit-id --diff-filter=A --name-status -r 5adf924` → (empty).
- `git diff-tree --no-commit-id --diff-filter=D --name-only -r 5adf924 -- ':(exclude)cmd' ':(exclude)internal' ':(exclude)magefile.go' ':(exclude)go.mod' ':(exclude)go.sum'` → (empty); zero deletions outside the PLAN-scoped paths.
- Per-scope deletion counts: `cmd/` → 3, `internal/` → 396, root Go files (`magefile.go`, `go.mod`, `go.sum`) → 3, plus 2 M's for the drop's WORKLOG / PLAN. Sum 404 matches commit stat.
- `git ls-files cmd internal magefile.go go.mod go.sum` → (empty) post-commit. Under-deletion attack zero hits.
- `ls *.go` at root → `zsh: no matches found` — confirms A6.5.1.4 backstop holds in current working tree.
- `git log -1 --oneline -- next/` → `e60398d test(slog): drop 6.3 r2 add chained-with accumulation test` — last touch on `next/` is the prior DROP_6.3 R2 commit, NOT 6.5.1. next/ untouched.
- `git ls-files next | wc -l` → 21 files under `next/` still tracked.
- `git diff 5adf924~1 5adf924 -- PLAN.md CLAUDE.md .gitignore` → (empty diff). Project-root MD and `.gitignore` untouched.
- `git diff 5adf924~1 5adf924 -- .github/ .golangci.yml .goreleaser.yml` → (empty diff). Hidden config untouched.
- `git diff 5adf924~1 5adf924 -- LEGACY_PLAN.md AGILE_PLAN.md ARCHITECTURE.md COST_TRACKING_PLAN.md FINDINGS.md REFACTOR.md roadmap.md SPEC.md AGENT_CASCADE_DESIGN.md` → (empty diff). Legacy planning docs untouched.
- `git show 5adf924~1:cmd/hylla/main.go` and `git show main:cmd/hylla/main.go` both return old-tree contents — git history reachability preserved for reference.
- PLAN.md state-flip diff: only the `- **State:** todo` → `- **State:** done` line under droplet 6.5.1 (lines 67–84 area). Exactly the expected change.

### Trace or cases

| # | Attack | Result | Repro |
|---|---|---|---|
| 1 | Over-deletion outside PLAN scope | REFUTED | `git diff-tree --diff-filter=D -- ':(exclude)cmd' ':(exclude)internal' ':(exclude)magefile.go' ':(exclude)go.mod' ':(exclude)go.sum'` → empty. Zero deletions outside scope. |
| 2 | Under-deletion: any old-tree path survives | REFUTED | `git ls-files cmd internal magefile.go go.mod go.sum` → empty. `ls *.go` at root → no matches. |
| 3 | `next/` byte-touched | REFUTED | `git log -1 -- next/` → e60398d (prior commit, not 5adf924). `git show 5adf924 -- next/` → empty (no diff content). `git diff 5adf924~1 5adf924 -- next/` → empty. |
| 4 | `resources/` byte-touched | REFUTED | `git diff 5adf924~1 5adf924 -- resources/` → empty. (Old-tree Go files under `resources/llm/`, `resources/prompts/`, `resources/schema/` ARE out-of-scope for 6.5.1 per PLAN — they remain tracked, byte-identical, and that is intentional planner-bounded behavior, not a counterexample.) |
| 5 | Preserved root MDs touched | REFUTED | `git diff 5adf924~1 5adf924 -- PLAN.md CLAUDE.md SPEC.md AGENT_CASCADE_DESIGN.md LEGACY_PLAN.md AGILE_PLAN.md ARCHITECTURE.md COST_TRACKING_PLAN.md FINDINGS.md REFACTOR.md roadmap.md` → empty. |
| 6 | Hidden config / `.github/` / `.gitignore` / `.golangci.yml` / `.goreleaser.yml` accidentally deleted or modified | REFUTED | `git diff 5adf924~1 5adf924 -- .github/ .golangci.yml .goreleaser.yml .gitignore` → empty. All present in `ls -la` root listing post-commit. |
| 7 | Git history broken / old-tree contents unreachable | REFUTED | `git show 5adf924~1:cmd/hylla/main.go` and `git show main:cmd/hylla/main.go` both return identical old-tree content — history fully reachable from prior commit and from `main` branch. |
| 8 | Legacy planning docs missing | REFUTED | `ls -la` root listing post-commit shows LEGACY_PLAN.md, AGILE_PLAN.md, ARCHITECTURE.md, COST_TRACKING_PLAN.md, FINDINGS.md, REFACTOR.md, roadmap.md, SPEC.md, AGENT_CASCADE_DESIGN.md all present. Empty diffs for each. |
| 9 | Sanity: broken-Go-module state at root is NOT a bug | REFUTED-AS-INTENDED | PLAN.md line 78 + A6.5.1.3 explicitly designate this state as intentional; mage check terminal AC fires at droplet 6.5.3 close, not 6.5.1. The "broken module" state is the explicit contract between 6.5.1 and 6.5.3. |
| 10 | PLAN.md / WORKLOG state inconsistency | REFUTED | PLAN.md diff shows only the 6.5.1 state-flip `todo` → `done`. WORKLOG has `## Droplet 6.5.1 — Round 1` section, completed 2026-05-16, AC PASS table consistent with the actual filesystem + git state. |
| 11 | Speculative: `git log --name-only -- next/` showed `next/internal/adapters/log/slog/adapter_test.go` and `git log --name-only -- resources/` showed `resources/schema/embed.go` — apparent touch? | INVESTIGATED + REFUTED | `git log --name-only -- <path>` is matching paths via default rename/copy similarity detection across the massive 145k-line deletion. The authoritative probes `git show --pretty=format:"" 5adf924 -- next/`, `git show --pretty=format:"" 5adf924 -- resources/`, `git diff-tree -r --name-status 5adf924 -- next/`, `git diff 5adf924~1 5adf924 -- next/ resources/` all return empty. Byte-content of next/ and resources/ files is identical pre/post commit. No actual modification — git's rename-detection heuristic produced a phantom association across the huge deletion, but it's not a real touch. REFUTED. |

### Conclusion

PASS — droplet 6.5.1 R1 build is structurally clean. All 11 attempted attacks land REFUTED:

- Deletion stayed strictly within PLAN-bounded scope (`cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `hylla` binary).
- Every PLAN-scoped path is fully deleted; zero survivors.
- `next/`, `resources/`, `docs/`, `.github/`, `.claude/`, `.hylla/`, project-root MDs, legacy planning docs, hidden config all byte-identical pre/post commit.
- Git history fully reachable for old-tree content from both `5adf924~1` and `main` branch.
- PLAN.md state-flip clean; WORKLOG round consistent with filesystem + git state.
- Broken-Go-module state at root is contract-correct per PLAN A6.5.1.3 (NOT a bug; mage check fires at 6.5.3).

### Unknowns

None. All attack surfaces had concrete probe-able evidence; no probe was inconclusive.

### Hylla Feedback

N/A — action item touched non-Go files only (deletion of Go source tree at structural level — falsification verified via `git` diff-tree / show / ls-files, not Hylla; Hylla would be stale on the deleted tree anyway and the rebuild tree under `next/` was not in 6.5.1 scope).

## Droplet 6.5.2 — Round 1

**Verdict:** PASS — no counterexample.

**Commit under attack:** `2c2e800 feat(structural): drop 6.5.2 move next/ to root + gitignore updates`

**Scope claim:** Move rebuild tree from `next/` to root via `git mv` (history-preserving) for `next/cmd`, `next/internal`, `next/magefile.go`, `next/go.mod`, `next/README.md`. Remove `next/bin/` (gitignored) + `next/cover.out` (untracked) via `git clean -fdx`. Apply 3 `.gitignore` edits: rename `/next/bin/` → `/bin/`, remove dead `/hylla`, remove redundant `coverage.out`. Module path remains `github.com/evanmschultz/hylla-next` (intentional broken-import window until 6.5.3). No `mage check` (correct — module path drift vs file location).

### Premises

- PLAN.md droplet 6.5.2 (lines 88-108) bounds operations to the 5 `git mv` calls + `next/` directory cleanup + 3 `.gitignore` edits.
- A6.5.2.1 — `git status` shows renames (not copies) for all moved files.
- A6.5.2.2 — `ls` at root confirms `cmd/`, `internal/`, `magefile.go`, `go.mod`, `README.md` present; no `next/` directory.
- A6.5.2.3 — `git ls-files next/cover.out` decision recorded; if untracked, file removed from `next/`.
- A6.5.2.4 — `.gitignore` 3-edit scope: `/bin/` replaces `/next/bin/`, no `/hylla` line, no `coverage.out` line.
- A6.5.2.5 — No `mage check` (module path still `hylla-next`, compile intentionally broken until 6.5.3).
- WORKLOG records R1 self-claim with operations + AC PASS verification (lines 29-57).

### Evidence

- `git show --stat 2c2e800` → 24 file changes; every Go-file move shown as `{next/x => x} | 0` rename detections (gold-standard `git mv` preservation, zero byte deltas).
- `cat go.mod` → `module github.com/evanmschultz/hylla-next\n\ngo 1.26.1` — module path correctly retained per planner's broken-window design.
- `git log --follow --oneline internal/ports/logger.go` → `2c2e800` + `e87ebe9` (DROP_6.1 origin pre-move). `git mv` history continuity verified through the rename.
- `ls -la` at worktree root → no `next/` directory listed; no executable `hylla` binary at root.
- `git ls-files` output has zero entries with `next/` prefix.
- `.gitignore` direct read (76 lines): line 12 `*.out` (preserved wildcard), line 53 `/bin/` (renamed-to entry), no `/hylla` literal line, no `coverage.out` literal line. Lines 52-54 read: `*.log` / `/bin/` / `/.hylla/config.toml` — clean syntax with no bleed.
- Test import sampling: `internal/ports/logger_test.go:6` imports `"github.com/evanmschultz/hylla-next/internal/ports"`; `internal/adapters/log/slog/adapter_test.go:9-10` imports `slogadapter "github.com/evanmschultz/hylla-next/internal/adapters/log/slog"` + `"github.com/evanmschultz/hylla-next/internal/ports"`; `internal/adapters/log/noop/adapter.go:13` imports `"github.com/evanmschultz/hylla-next/internal/ports"`. All match go.mod's `hylla-next` module path — broken-window state honored exactly.
- Root file inventory: only `magefile.go` (14.1K, `//go:build mage` tag) is a `.go` file at root. `cmd/hylla/main.go` is the rebuild help stub (32 LOC, stdlib only).
- `internal/` subtree post-move: `adapters/`, `core/`, `ports/` — rebuild-only, no old-tree resurrections.
- PLAN.md line 90 (`### Droplet 6.5.2 — Move rebuild tree from \`next/\` to root + update .gitignore`): `- **State:** done`.
- BUILDER_WORKLOG.md line 29: `## Droplet 6.5.2 — Round 1`; section 29-57 documents 5 `git mv` operations + `git clean -fdx next/` + 3 `.gitignore` edits + per-AC PASS lines + "Mage targets run: None — intentional broken-imports state until 6.5.3" rationale.
- `git status --short` → only ` M workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/BUILDER_QA_PROOF.md` (sibling proof's R1 6.5.2 round write — orchestrator-coordinated parallel QA, not a 6.5.2 build artifact).

### Trace or cases

| # | Attack | Result | Repro / refutation |
|---|---|---|---|
| 1 | Hidden `next/` references in moved Go files | REFUTED | Commit stat shows every Go file move as `\|  0` byte change. Sampled imports in `logger_test.go`, `slog/adapter_test.go`, `noop/adapter.go`, `noop/adapter_test.go`, `slog/adapter.go` all use `github.com/evanmschultz/hylla-next/internal/...` — matches go.mod exactly. No `next/`-path-prefix imports anywhere. |
| 2 | `git mv` did NOT preserve history (cp + delete shape) | REFUTED | `git log --follow --oneline internal/ports/logger.go` returns 2 commits: `2c2e800` (the move) + `e87ebe9` (`feat(ports): drop 6.1 add logger port interface + loggerconfig`) from the pre-move era. Commit `--stat` shows `{next/internal => internal}/ports/logger.go \| 0` — git's rename-detection threshold satisfied. |
| 3 | `.gitignore` `*.out` wildcard accidentally removed | REFUTED | Line 12 reads exactly `*.out` — wildcard preserved. Covers both `cover.out` and `coverage.out` artifacts via pattern match. |
| 4 | New `/bin/` entry malformed (trailing-newline issue, missing slash, syntax error) | REFUTED | Line 53 reads `/bin/` (anchored absolute, trailing slash for directory-only match). Lines 52/53/54 are `*.log` / `/bin/` / `/.hylla/config.toml` — clean structure, no bleed, no syntax error. |
| 5 | `next/` directory not truly empty / artifact still lurking | REFUTED | `git ls-files` enumeration has zero entries with `next/` prefix (tracked files cleaned). Root `ls` listing does not include `next/` among directories. `git clean -fdx next/` removed gitignored `bin/` + untracked `cover.out` before the now-empty directory was removed. |
| 6 | Old-tree leakage at root (`cmd/`, `internal/` repopulated, `go.sum` reappeared) | REFUTED | Root `ls -la`: only `cmd/`, `internal/`, `docs/`, `resources/`, `workflow/`, `.github/`, `.hylla/`, `.claude/` directories plus the preserved markdown + `magefile.go` + `go.mod` + `README.md` + dot-config files. NO `go.sum` (rebuild has no deps). `cmd/hylla/` contains only `main.go` (rebuild help stub). `internal/` contains only `adapters/log/{noop,slog}/`, `core/`, `ports/` — rebuild-only, no old-tree adapters/cli/ingest/lang/service/testutil/update resurrected. |
| 7 | `go.mod` syntactically invalid / missing module directive | REFUTED | `cat go.mod` (53 bytes total) → `module github.com/evanmschultz/hylla-next\n\ngo 1.26.1`. Valid two-directive go.mod — module + go-version. |
| 8 | Import paths drift from go.mod (some files reference `hylla` not `hylla-next`) | REFUTED | All sampled imports use `hylla-next` consistently. This is the planner-intended pre-rename state (PLAN.md line 101: "module path still `hylla-next` — broken compile until 6.5.3"). Coherent state, just intentionally broken at compile-time. |
| 9 | Preserved root markdown content modified during the move | REFUTED | Commit stat enumerates only 4 categories: 22 rename moves (`{next/x => x} \|  0`), `.gitignore` (4 lines edited), `BUILDER_WORKLOG.md` (30 lines added), `PLAN.md` (2 lines — state flip). No other root markdown touched. CLAUDE.md, SPEC.md, PLAN.md (root), REFINEMENTS.md, POLYGLOT_GDD_DESIGN_NOTES.md, AGENT_CASCADE_DESIGN.md, HYLLA_FEEDBACK.md all unmodified. |
| 10 | `README.md` content describes old `next/` rationale (silent content drift) | REFUTED — out-of-scope | `README.md` was `git mv`'d from `next/README.md` so its content carried over byte-identical (still describes `next/` subdirectory rationale). Per PLAN.md line 156, the README rewrite is explicitly scoped to droplet 6.5.4, NOT 6.5.2. Unchanged content is contract-correct for 6.5.2. |
| 11 | Compiled `hylla` binary survives at root | REFUTED | Root `ls -la` shows no executable `hylla` file (only directories + `.md`/`.toml`/`.yml`/`.go`/`.mod` files). Binary deleted in 6.5.1 (`rm -f hylla`) and not reintroduced by 6.5.2's file moves. |
| 12 | PLAN.md state-flip inconsistent with WORKLOG round | REFUTED | PLAN.md line 90: `**State:** done`. BUILDER_WORKLOG.md line 29: `## Droplet 6.5.2 — Round 1` heading with operations table + per-AC PASS lines + intentional-no-mage-check rationale matching PLAN.md line 101. State + worklog coherent. |
| 13 | `/hylla` or `coverage.out` literal lines still present in `.gitignore` | REFUTED | Direct read of all 76 lines: no `/hylla` literal anywhere; no `coverage.out` literal anywhere. Removal complete. |
| 14 | Stray `.go` files at root level (rogue test file, leftover scaffolding) | REFUTED | Only `magefile.go` at root (build-tag-gated via `//go:build mage`, excluded from regular builds). No stray `_test.go` or implementation Go files at root level. |
| 15 | BUILDER_QA_PROOF.md uncommitted-modification implies 6.5.2 build state mismatch | REFUTED | `git status --short` shows only ` M workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/BUILDER_QA_PROOF.md` — that's the QA-proof sibling's in-flight R1 6.5.2 append, parallel-dispatched alongside this falsification. Not a 6.5.2 build leftover; the 6.5.2 commit `2c2e800` itself is clean. |
| 16 | Speculative: `resources/llm/`, `resources/prompts/`, `resources/schema/embed.go` contain old-tree Go code (`package llm`, `package prompts`) still tracked | OBSERVATION, not 6.5.2 counterexample | `resources/` Go files originate from commit `7ee4ad7` (Mar 2026 pre-rebuild). PLAN.md drop 6.5 audit (lines 21-27) bounds 6.5.1 deletion to exactly 6 paths (`cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, root `hylla` binary). `resources/` is NOT in 6.5.1 deletion scope and NOT in 6.5.2 move scope. The 6.5.1 falsification (this file, case #4) already noted this as planner-bounded intentional behavior. Out-of-scope for 6.5.2 attack surface. **Downstream-relevant**: when 6.5.3 module rename runs `mage check`, the `resources/*.go` files claim `package llm` / `package prompts` / `package schema` and live under module path `hylla-next` (per current go.mod) → after rename to `hylla`, they will be reachable via `github.com/evanmschultz/hylla/resources/...` and must either build cleanly (likely fail — they import old-tree packages no longer present) or be deleted before 6.5.3 close. Logged here as observation for orchestrator awareness; not a falsification of 6.5.2. |

### Conclusion

PASS — droplet 6.5.2 R1 build is structurally clean. All 15 in-scope attempted attacks land REFUTED; 1 observation (case #16, `resources/*.go`) is explicitly out-of-scope for 6.5.2 and was previously acknowledged in the 6.5.1 falsification as planner-bounded behavior.

- File moves are all gold-standard `git mv` (zero byte changes per file, rename-detection-confirmed).
- `git log --follow` history continuity verified through one representative file.
- `.gitignore` 3-edit scope landed exactly: `/bin/` present, `/next/bin/` removed, `/hylla` removed, `coverage.out` removed, `*.out` wildcard preserved.
- `next/` directory truly absent (no tracked files, no directory in root listing).
- Module path `hylla-next` unchanged (planner-intended pre-rename state for the 6.5.3 broken-import window).
- All imports in moved Go files consistent with go.mod (`hylla-next/internal/...`).
- README.md unchanged content is contract-correct for 6.5.2 (rewrite scoped to 6.5.4 per PLAN line 156).
- No `mage check` invocation (correctly suppressed per A6.5.2.5 — compile intentionally broken until 6.5.3).
- PLAN.md state and BUILDER_WORKLOG.md round entry coherent.
- No stray `.go` files at root; no compiled `hylla` binary at root.
- Preserved root markdown / config / .github / docs / workflow untouched.

### Unknowns

**Observation (out-of-scope for 6.5.2 verdict but relevant downstream):** `resources/llm/`, `resources/prompts/`, `resources/schema/embed.go` contain old-tree Go source (16 .go files total) currently dormant — root `go.mod` claims module `hylla-next` and these packages live under that namespace. When 6.5.3 runs `mage check` post-rename, they will either compile cleanly under the renamed `hylla` module (unlikely — likely import unresolvable old-tree packages) or fail the gate. Orchestrator should flag for 6.5.3 planner attention before that droplet starts. This is NOT a 6.5.2 falsification (PLAN.md does not put `resources/` in 6.5.2 scope), just a downstream signal.

### Hylla Feedback

N/A — droplet 6.5.2 touched zero Go file contents (pure file-rename + .gitignore + markdown edits). Falsification probed via `git show --stat`, `git log --follow`, `git ls-files`, direct `Read` of `.gitignore` / `go.mod` / moved Go files. Hylla MCP not in scope; Hylla would be stale on the just-moved tree until next reingest anyway.

---

## Droplet 6.5.3 — Round 1 (Falsification)

**Verdict:** PASS — no counterexample. Module rename landed cleanly; `mage check` confirms post-rename compile + test green at 100% coverage on the 4 testable packages; forward-doc scope correctly reserved for 6.5.4.

### Premises

The builder claims droplet 6.5.3 renamed module `github.com/evanmschultz/hylla-next` → `github.com/evanmschultz/hylla` cleanly: (a) `go.mod` declares the new module path, (b) every Go import statement points at the new path, (c) `magefile.go` stale-string sweep absorbed all `next/` references including the 6 sites the builder surfaced beyond the original 2 planner-anchored ones, (d) `mage check` from worktree root passes with 4 packages at 100% coverage, (e) forward-doc files (CLAUDE.md, SPEC.md, root PLAN.md) and CI YAML are byte-identical to the pre-droplet state (scope reserved for 6.5.4), (f) per A6.5.3.1 test-data exempt strings in `internal/core/artifact_ref_test.go` cases-struct fixtures are the ONLY remaining `hylla-next` literals in Go/magefile/go.mod scope.

### Evidence

- `head -1 go.mod` → `module github.com/evanmschultz/hylla` (no `-next` suffix). ✓
- `rg "hylla-next" magefile.go internal/ cmd/ go.mod` → 4 matches, ALL inside the cases-struct literal in `internal/core/artifact_ref_test.go:33,34,38,39` (test-fixture string data exercising `ArtifactRef` parser; explicitly exempt per A6.5.3.1). Zero matches in import declarations or module decl. ✓
- Read of `internal/core/artifact_ref_test.go` confirms line 11 import = `"github.com/evanmschultz/hylla/internal/core"` (renamed); lines 33-39 are inside `cases := []struct{…}{ … }` literal, NOT import block. ✓
- Read of all 8 Go import sites planner enumerated: `internal/core/enrichment_mode_test.go:11`, `internal/adapters/log/noop/adapter.go:13`, `internal/adapters/log/noop/adapter_test.go:6-7`, `internal/adapters/log/slog/adapter.go:15`, `internal/adapters/log/slog/adapter_test.go:9-10`, `internal/ports/logger_test.go:6`, `internal/ports/ports_test.go:8` — every import path on the new `github.com/evanmschultz/hylla/internal/…` form. ✓
- Read of `internal/core/artifact_ref.go:27` godoc example string = `"github.com/evanmschultz/hylla"` (planner explicitly called out this NON-exempt godoc string in droplet path bullet; correctly updated, NOT left as `hylla-next`). ✓
- `rg "next/" magefile.go` → 0 matches; A6.5.3.3 holds. Diff inspection (`git show 733f3ec -- magefile.go`) confirms 7 distinct sites updated: package comment line 3 (`next/` → `the Hylla rebuild`), binDir docstring (`under next/` → empty / `bin/hylla` substituted), Build docstring (`next/bin/hylla` → `bin/hylla`), CheckPkg pre-validation comment block (`escape next/` → `escape the module root`, `next/ itself` → `everything`), CheckPkg error message (`must be inside next/` → `must be a relative path inside the module root`), CheckPkg coverage scan comment (`entire next/ tree` → `entire module tree`), coverageGate path example (`hylla-next/cmd/hylla` → `hylla/cmd/hylla`). All 6 sites the builder surfaced plus the 1 `hylla-next` line covered. ✓
- Live `mage check` from worktree root: 4 packages report on the new `github.com/evanmschultz/hylla/internal/…` paths, all at `coverage: 100.0% of statements`; `cmd/hylla` reports `coverage: 0.0%` (DROP_3 help-stub carve-out, planner-explicit). No build failure or test failure surfaced. ✓
- `git status --short` → clean (commit absorbed all changes; zero broken-state residue). ✓
- `git diff 161924e -- CLAUDE.md SPEC.md PLAN.md` → empty (forward-doc files byte-identical to pre-6.5.3 commit 161924e = 6.5.2.5 nuke). ✓
- `rg "mage bootstrap|mage checkLive" .github/workflows/ci.yml` → 5 matches still present (correctly reserved for 6.5.4 per attack #11 expectation). ✓
- `ls /…/resources/` → `No such file or directory`; 6.5.2.5 nuke holds (attack #12). ✓
- `git show --stat 733f3ec` → only files touched: go.mod, 8 internal/ Go files, magefile.go, drop's BUILDER_WORKLOG.md, drop's PLAN.md state-flip. Zero `.github/`, zero `SPEC.md`, zero root `PLAN.md`, zero `CLAUDE.md`, zero `README.md`. Scope clean. ✓

### Attempted Counterexamples

- **CE-1: `hylla-next` Go-scope residue in non-exempt sites.** Refuted. Every Go-scope `hylla-next` match is inside the `cases` struct literal in `artifact_ref_test.go` (test fixtures), not in imports or module declarations. A6.5.3.1 explicitly exempts these.
- **CE-2: godoc example string at `artifact_ref.go:27` left as `hylla-next`.** Refuted. Read confirms the godoc reads `"github.com/evanmschultz/hylla"`. Planner-required edit landed.
- **CE-3: One of the 8 import sites missed.** Refuted. Direct Read of all 8 enumerated files confirms each import uses the new `github.com/evanmschultz/hylla/internal/…` form.
- **CE-4: `next/` residue in magefile.** Refuted. `rg "next/" magefile.go` returns 0 matches; A6.5.3.3 satisfied. The 6 builder-surfaced sites + the godoc + the `hylla-next` line all landed (verified by direct diff inspection).
- **CE-5: `mage check` failure or coverage regression.** Refuted. Live run shows 4 testable packages at 100% coverage on the renamed module path; cmd/hylla at 0.0% is the DROP_3 help-stub carve-out (planner-explicit, not a regression). No `FAIL` or `--- FAIL` markers in output. Coverage matches pre-collapse baseline (100% on all 4 testable packages).
- **CE-6: go.mod has `-next` suffix or unexpected dependency.** Refuted. `head -1 go.mod` = `module github.com/evanmschultz/hylla`; full file is 3 lines (module + blank + `go 1.26.1`). No dependencies to drift.
- **CE-7: Coverage gate-gaming (placeholder test files reporting 0%).** Refuted. Each of the 4 testable packages has real test functions (verified earlier via Read of each `*_test.go`); 100% on each. The 0.0% on `cmd/hylla` is intentional carve-out for the testless help stub per DROP_3 acceptance — not gate-gaming.
- **CE-8: Broken-state residue in working tree.** Refuted. `git status --short` clean.
- **CE-9: Forward-doc scope drift (CLAUDE.md / SPEC.md / root PLAN.md modified outside 6.5.4 scope).** Refuted. `git diff 161924e -- CLAUDE.md SPEC.md PLAN.md` returns empty diff. Files byte-identical to 6.5.2.5 commit.
- **CE-10: `.github/workflows/ci.yml` touched in 6.5.3 (should be 6.5.4).** Refuted. `git show --stat 733f3ec` shows zero `.github/` files in commit; `rg "mage bootstrap|mage checkLive" ci.yml` returns 5 matches (still present, awaiting 6.5.4).
- **CE-11: Old-tree `resources/*.go` files survived.** Refuted. `ls resources/` returns `No such file or directory`. 6.5.2.5 nuke holds; rename can't break what doesn't exist.
- **CE-12: Per-file edit approach violated (A6.5.3.4) — bulk sed used.** Refuted by commit-diff inspection. Each file shows surgical, semantic edits (e.g., `next/bin/hylla` → `bin/hylla` in docstrings rewords surrounding prose, not just substitutes the substring). Pattern is consistent with per-file `Edit`-tool work, not a global sed sweep.
- **CE-13: Surplus magefile sites unaddressed (builder found 6 not 2 per spawn brief).** Refuted. Diff shows all 6 sites updated (package comment, binDir docstring, Build docstring, CheckPkg pre-validation comment, CheckPkg error message, CheckPkg coverage scan comment) + coverageGate path example + line-212 `hylla-next` → `hylla`. Surplus surfaced + absorbed.

### Trace / Cases

| Attack | Method | Result |
|---|---|---|
| 1. Hidden `hylla-next` residue (non-Go scope) | `rg "hylla-next" .` full-repo sweep | All non-Go matches are forward docs (6.5.4 scope), historical drop dirs (audit trail), RESEARCH dir (historical), POLYGLOT_* / REFINEMENTS / SESSION_HANDOFF (project-level docs out of 6.5.3 scope), or test-data exempt. REFUTED — no in-scope residue. |
| 2. Test-data exemption correctness | Read `artifact_ref_test.go` full | Lines 33-39 are inside `cases := []struct{…}{ … }` literal (test fixtures). Line 11 import is renamed. REFUTED. |
| 3. `mage check` live re-run | Live `mage check` from polyglot-foundation root | 4 packages at 100% coverage on renamed paths; cmd/hylla at 0.0% (carve-out). No FAIL markers. REFUTED. |
| 4. Surplus magefile sites cleared | `rg "next/" magefile.go` + diff inspection | 0 matches; 6 surplus + 1 hylla-next line all updated. REFUTED. |
| 5. No old-tree imports surviving | `rg "github.com/evanmschultz/hylla-next" --type go .` | Only exempt test-fixture matches in `artifact_ref_test.go`. REFUTED. |
| 6. go.mod integrity | `head -1 go.mod` + full Read | `module github.com/evanmschultz/hylla`; no `-next` suffix. REFUTED. |
| 7. Coverage non-regression | Live mage output | 4 testable packages at 100% (pre-collapse baseline matches). REFUTED. |
| 8. No broken-state residue | `git status --short` | Empty. REFUTED. |
| 9. Forward-docs unchanged | `git diff 161924e -- CLAUDE.md SPEC.md PLAN.md` | Empty diff. REFUTED. |
| 10. Cascade impact on historical drop dirs | Sweep matches | All `workflow/drops/DROP_3.../`, `DROP_4.../`, `DROP_5.../`, `DROP_5c.../`, `DROP_5.3.../`, `DROP_5.6.../`, `RESEARCH/` matches are historical audit-trail. Explicitly OUT of 6.5.3 scope per attack-#10 framing. REFUTED. |
| 11. ci.yml not touched | `git show --stat` + `rg "mage bootstrap"` | Zero `.github/` files in 6.5.3 commit; ci.yml still has 5 mage bootstrap / checkLive references awaiting 6.5.4. REFUTED. |
| 12. Old-tree `resources/*.go` absent | `ls resources/` | `No such file or directory`. REFUTED. |

### Conclusion

PASS — no counterexample. Every attack family attempted produced a REFUTED counterexample backed by direct file Read, live `rg` sweep, live `mage check` output, or `git diff`/`git show` evidence. The droplet's claim (module path renamed cleanly, 8 Go import sites updated, magefile `next/` references swept, godoc example refreshed, mage check PASS at 100% on 4 testable packages, forward-doc scope reserved for 6.5.4) survives adversarial review.

### Unknowns

None in-scope for 6.5.3. The 4-package 100% coverage state and renamed-module compile are now the verified baseline for the L1-drop close (Phase 6) and for downstream 6.5.4 forward-doc work.

### Hylla Feedback

N/A — Hylla index is stale on the just-renamed module (rebuild artifact `hylla-next@polyglot-foundation` indexed pre-rename, and reingest is drop-end-only per CLAUDE.md). Falsification probed via direct filesystem `rg` / `Read`, `git show` / `git diff`, and live `mage check`. Hylla MCP not in scope for this droplet's verification.

---

## Droplet 6.5.4 — Round 1 (Falsification)

**Verdict:** PASS — no counterexample. Forward-doc updates landed cleanly across CLAUDE.md / SPEC.md / root PLAN.md / README.md / ci.yml; the ci.yml orch-direct cleanup (mage bootstrap + checkLive removal) absorbed into the same commit; zero `.go` files touched; `mage check` non-regression confirmed; historical drop rows in root PLAN.md byte-identical; cross-droplet integrity preserved.

### Premises

The builder claims droplet 6.5.4 swept every forward-looking `next/` and `hylla-next` reference from the project's living docs and CI YAML: (a) CLAUDE.md case-insensitive-clean of both tokens, (b) SPEC.md ditto, (c) root PLAN.md only the two intended lines changed (Branch Context line 19 + Hylla artifacts line 25-area), (d) README.md fully rewritten as a forward-looking rebuild project README (single historical mention of `next/` in the explicit branch-history note is intentional context), (e) ci.yml `mage bootstrap` and `mage checkLive` removed (Option A: `if: false` stub for live jobs awaiting rebuild magefile parity), (f) `.golangci.yml` / `.goreleaser.yml` clean (verified no stale refs), (g) zero `.go` files modified, (h) `mage check` PASS at 100% on 4 testable packages (non-regression).

### Evidence

- `rg -i "next/" CLAUDE.md` → 0 matches; `rg -i "hylla-next" CLAUDE.md` → 0 matches; `rg "_next|/next\b" CLAUDE.md` → 0 matches. Case-insensitive case-variant sweep (attack #1) returns clean. ✓
- `rg -i "next/" SPEC.md` → 0 matches; `rg -i "hylla-next" SPEC.md` → 0 matches; `rg "source_dir.*next" SPEC.md` → 0 matches (attack #2). ✓
- `git diff 883aecd~1 883aecd -- PLAN.md` → exactly 4 lines changed (2 line-pairs): line 19 Branch Context rewrite + line 25 Hylla artifacts row updated (`hylla-next@polyglot-foundation` → `hylla@polyglot-foundation`, `next/` framing removed). Historical drop rows untouched (attack #3 satisfied; A6.5.4.3 PASS). ✓
- `git diff --name-only 883aecd~1 883aecd` → 7 files: ci.yml, CLAUDE.md, PLAN.md, README.md, SPEC.md, drop's BUILDER_WORKLOG.md, drop's PLAN.md. Zero `.go` files (attack #7 PASS; A6.5.4.7 holds). ✓
- `git diff 883aecd~1 883aecd -- .github/workflows/ci.yml` → 8 insertions / 22 deletions: removed `Install pinned Go tools` (mage bootstrap) and `Show pinned tool versions` blocks from `check` job (lines 95-104 removed); removed `Install pinned Go tools` from `llm-provider-live` job; removed `Install pinned Go tools` from `llm-mcp-live` job; replaced both `Run provider live checks` + `Run MCP live checks` step bodies with `if: false` + `echo` stub and added explanatory comments. ci.yml YAML structure validated by direct Read of lines 85-214 — every step properly indented under `steps:`, each `name:`/`run:` pair well-formed (attack #4 PASS). ✓
- Read of README.md full file (45 lines) confirms substantive rewrite: title section, repository layout fenced code block (`cmd/hylla/`, `internal/`, `magefile.go`, `go.mod / go.sum`, doc list, `workflow/drops/`), prerequisites (Go 1.26+, Mage, Docker), common commands fenced block (`mage build`, `mage check`, `mage checkPkg`, `mage fix`), no-raw-go warning, design documents list, branch history note. NOT a boilerplate stub. The single `next/` mention in §"Branch history note" is intentional historical context explaining the pre-collapse layout (attack #5 PASS). ✓
- Live `mage check` from worktree root: `internal/adapters/log/noop` 100%, `internal/adapters/log/slog` 100%, `internal/core` 100%, `internal/ports` 100%, `cmd/hylla` 0.0% (testless help-stub carve-out per DROP_3 acceptance). Exit 0. Non-regression confirmed (attack #6 PASS). ✓
- `git diff --stat 883aecd~1 883aecd` → 7 files; no `.yml`/`.yaml` files beyond the explicit `.github/workflows/ci.yml` (attack #8 PASS — no hidden config-file edits). ✓
- `git diff 883aecd~1 883aecd -- .github/workflows/ci.yml` confirms the comment rewrite intent: `# mage checkLive target` → `# Live integration target is not yet defined in the rebuild magefile.` + `# This job will be re-enabled when LLM-sensitive rebuild code lands.` — explains the `if: false` rationale clearly (attack #9 PASS). ✓
- `rg "^- \*\*State:\*\*" workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/PLAN.md` → 5 matches, all `done` (6.5.1, 6.5.2, 6.5.2.5, 6.5.3, 6.5.4 all `done`); cross-droplet integrity intact (attack #10 PASS). ✓
- `rg -i "hylla-next|next/"` sweep across forward-doc set (POLYGLOT_GDD_DESIGN_NOTES.md, AGENT_CASCADE_DESIGN.md, REFINEMENTS.md, HYLLA_FEEDBACK.md, workflow/drops/WORKFLOW.md, workflow/drops/_TEMPLATE/*.md) → all 0 matches. No collateral forward-doc residue. ✓
- `.goreleaser.yml` Read → uses `./cmd/hylla` (correct post-collapse path); `.golangci.yml` Read → no path refs. Both clean. ✓
- Historical `workflow/drops/DROP_3_REBUILD_SCAFFOLD/_BLOCKERS.toml` contains 2 `next/` matches — these are inside `reason = "..."` prose documenting planner reasoning at DROP_3's active time. Per project audit-trail rule (drops are git-tracked, every round stays in tree forever), this is correct preservation of historical drop content, NOT a forward-doc concern. Explicitly out of 6.5.4 scope. ✓

### Attempted Counterexamples

- **CE-1: CLAUDE.md case-variant residue (`Hylla-next`, `HYLLA-NEXT`, `_next/`, `/next` without slash).** REFUTED. `rg -i "next/"` = 0; `rg -i "hylla-next"` = 0; `rg "_next|/next\b"` = 0. All case variants swept clean. (Attack #1)
- **CE-2: SPEC.md `hylla-next` or `source_dir.*next` leftover.** REFUTED. `rg -i "hylla-next" SPEC.md` = 0; `rg "source_dir.*next" SPEC.md` = 0. All 5 known site lines (216, 226, 228, 1752, 1757) updated. (Attack #2)
- **CE-3: Historical drop rows in root PLAN.md modified.** REFUTED. `git diff 883aecd~1 883aecd -- PLAN.md` shows exactly 4 changed lines on the Branch Context + Hylla artifacts paragraphs (line 19 + line 25-area). Historical DROP_3/4/5/6 rows + Notes byte-identical. A6.5.4.3 holds. (Attack #3)
- **CE-4: ci.yml malformed YAML after orch-direct edits.** REFUTED via direct Read of lines 85-214. Every step properly indented under `steps:`; each `name:` paired with `run:` or `uses:`. The `if: false` + `run: echo "..."` stub form is YAML-valid (boolean literal as condition, single-line shell string as command). Note: I was permission-blocked from running a `python3 -c "yaml.safe_load(...)"` parse check; structural confirmation via Read is sufficient — the file is small enough that visual structural inspection covers indentation correctness. Mage check passing CI on this exact file is the downstream-verification proof. (Attack #4 — RESIDUAL UNCERTAINTY: full YAML parse not executed; downstream CI run will be the authoritative gate. Logged in Unknowns.)
- **CE-5: README.md is a boilerplate stub or low-quality.** REFUTED. 45-line substantive README: title, layout fenced block, prerequisites, common commands fenced block, no-raw-go warning, design docs list, branch history. Identifies module, build commands, key docs. The `next/` mention in §"Branch history note" is intentional historical context explaining the pre-collapse layout — REFUTED as stale-doc residue. (Attack #5)
- **CE-6: `mage check` regression.** REFUTED. Live run shows exit 0; 4 testable packages at 100% coverage; cmd/hylla 0.0% testless carve-out. Non-regression matches 6.5.3 + earlier baselines. (Attack #6)
- **CE-7: A `.go` file was edited (scope violation).** REFUTED. `git diff --name-only 883aecd~1 883aecd` shows 7 files: 5 markdown (CLAUDE.md, PLAN.md, README.md, SPEC.md, drop BUILDER_WORKLOG.md) + 1 markdown drop PLAN.md state-flip + 1 YAML (ci.yml). Zero `.go` files. A6.5.4.7 holds. (Attack #7)
- **CE-8: Hidden YAML/config-file regression.** REFUTED. Commit stat shows no other YAML / TOML / JSON files. `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/release.yml` confirmed clean of stale refs by Read + `rg`. (Attack #8)
- **CE-9: Comment-rewrite intent lost.** REFUTED. The replacement comment (`# Live integration target is not yet defined in the rebuild magefile. / # This job will be re-enabled when LLM-sensitive rebuild code lands.`) is clearer than the prior `# mage checkLive target` minimal comment — explains both the deferred state and the re-enable condition. Intent preserved + improved. (Attack #9)
- **CE-10: Cross-droplet integrity broken (some prior droplet's state reverted to `todo`).** REFUTED. `rg "^- \*\*State:\*\*" workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/PLAN.md` returns 5 matches, all `done`. 6.5.1, 6.5.2, 6.5.2.5, 6.5.3, 6.5.4 all done. (Attack #10)
- **CE-11: Cross-doc forward-content residue (POLYGLOT_GDD_DESIGN_NOTES.md / AGENT_CASCADE_DESIGN.md / REFINEMENTS.md / HYLLA_FEEDBACK.md / WORKFLOW.md / _TEMPLATE).** REFUTED. Per-file `rg -i "hylla-next|next/"` on each = 0 matches. (Bonus attack beyond original 10.)
- **CE-12: Historical `_BLOCKERS.toml` accidentally treated as in-scope.** REFUTED — this file is under `workflow/drops/DROP_3_REBUILD_SCAFFOLD/`, a sealed historical drop dir. Per the project's audit-trail rule, every closed drop's artifacts stay byte-identical forever. The `next/` matches inside `reason = "..."` prose document DROP_3's planning context at the time of authoring. Correctly out of 6.5.4 scope. Not a counterexample. (Bonus attack — defensive sanity check.)

### Trace / Cases

| Attack | Method | Result |
|---|---|---|
| 1. CLAUDE.md case-variant sweep | `rg -i "next/"`, `rg -i "hylla-next"`, `rg "_next\|/next\b"` | All 0 matches. REFUTED. |
| 2. SPEC.md residue + source_dir variant | `rg -i "next/"`, `rg -i "hylla-next"`, `rg "source_dir.*next"` | All 0. REFUTED. |
| 3. Root PLAN.md historical-row preservation | `git diff 883aecd~1 883aecd -- PLAN.md` | Exactly 4 lines changed on Branch Context + Hylla artifacts; historical drop rows + Notes byte-identical. REFUTED. |
| 4. ci.yml YAML well-formed | Direct Read lines 85-214 + commit-diff inspection | Indentation correct; every step name/run/uses paired; `if: false` stub is valid YAML. REFUTED (residual: live `yaml.safe_load` not executed — logged in Unknowns; downstream CI run will gate). |
| 5. README quality | Read of full 45-line file | Substantive rebuild project README (sections, fenced commands, design docs); single `next/` mention is intentional history. REFUTED. |
| 6. `mage check` non-regression | Live mage run | Exit 0, 4 packages at 100%, cmd/hylla 0.0% carve-out. REFUTED. |
| 7. Zero `.go` file edits | `git diff --name-only 883aecd~1 883aecd` | 7 files, zero `.go`. REFUTED. |
| 8. Hidden YAML/config regression | `git diff --stat` + Read of `.goreleaser.yml` + `.golangci.yml` + `release.yml` | Only ci.yml in YAML scope; others clean. REFUTED. |
| 9. Comment-rewrite intent preserved | `git diff -- ci.yml` | New comment is clearer than old (`# mage checkLive target` → 2-line explanation of deferral + re-enable condition). REFUTED. |
| 10. Cross-droplet state regression | `rg "^- \*\*State:\*\*" drop PLAN.md` | 5 matches, all `done`. REFUTED. |
| 11. Other forward-doc residue (bonus) | `rg -i` sweep of POLYGLOT_GDD / AGENT_CASCADE / REFINEMENTS / HYLLA_FEEDBACK / WORKFLOW / _TEMPLATE | All 0. REFUTED. |
| 12. Historical `_BLOCKERS.toml` (bonus defensive) | scope-check | Sealed audit-trail; correctly out of 6.5.4 scope. REFUTED (not a counterexample). |

### Conclusion

PASS — no counterexample. Every attack family attempted produced either a REFUTED counterexample backed by direct file Read, `rg` sweep, live `mage check` output, or `git diff`/`git show` evidence, or (in CE-12's case) a defensive sanity check confirming the file is correctly out of scope. The droplet's claim (forward-doc sweep across CLAUDE.md / SPEC.md / root PLAN.md / README.md complete; ci.yml `mage bootstrap` + `mage checkLive` removed via Option A `if: false` stub absorbing the planner-anchored cleanup orch-direct; zero `.go` file edits; mage check non-regression at 100% on 4 packages) survives adversarial review.

### Unknowns

- **CI YAML structural validation deferred to downstream CI**: I was permission-blocked from invoking `python3 -c "yaml.safe_load(...)"` directly to confirm the ci.yml parses cleanly. Direct file Read of the modified sections confirms indentation + step structure are well-formed by inspection, and the change pattern (`if: steps.secret.outputs.available == 'true'` → `if: false`, plus removal of `Install pinned Go tools` steps) is YAML-trivial. The authoritative gate is the next `gh run watch --exit-status` on push at drop-end (Phase 6 of WORKFLOW.md). Risk: low; verification mode: live CI run.

### Hylla Feedback

N/A — droplet 6.5.4 touched only non-Go files (markdown + YAML). Hylla MCP indexes Go-only files; falsification probed via `rg` / `Read` / `git diff` / live `mage check`. No Hylla queries needed or applicable.
