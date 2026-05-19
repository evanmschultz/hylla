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
