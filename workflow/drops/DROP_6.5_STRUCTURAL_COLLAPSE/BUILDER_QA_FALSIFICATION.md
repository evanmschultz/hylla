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
