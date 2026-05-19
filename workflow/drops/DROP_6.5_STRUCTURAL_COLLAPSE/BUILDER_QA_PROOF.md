# DROP_6.5 — Builder QA Proof

## Droplet 6.5.1 — Round 1 (Proof)

**Reviewer:** go-qa-proof-agent (opus)
**Date:** 2026-05-18
**Commit reviewed:** `5adf924 feat(structural): drop 6.5.1 delete old tree at root`
**Verdict:** PASS

### Premises

- Droplet 6.5.1's claim: the old tree at worktree root (`cmd/`, `internal/`, root `magefile.go`, root `go.mod`, root `go.sum`, root `hylla` binary) is deleted; `next/` is untouched; no new untracked Go files at root; no `mage check` run (intentional broken-module state until 6.5.3); preserved root markdown / config files unchanged.
- Acceptance criteria A6.5.1.1–A6.5.1.4 (per PLAN.md droplet rows 80–83) must each hold.
- Spawn-task additional checks: preserved-at-root spot check (CLAUDE.md, SPEC.md, PLAN.md, REFINEMENTS.md, POLYGLOT_GDD_DESIGN_NOTES.md, AGENT_CASCADE_DESIGN.md, HYLLA_FEEDBACK.md, workflow/, .github/, .gitignore); `next/` Go module intact; PLAN.md droplet 6.5.1 `state: done`; BUILDER_WORKLOG.md `## Droplet 6.5.1 — Round 1` heading present.

### Evidence

- **`ls -1` at worktree root**: confirms absence of `cmd`, `internal`, `magefile.go`, `go.mod`, `go.sum`, `hylla`. Confirms presence of `next`, `CLAUDE.md`, `SPEC.md`, `PLAN.md`, `REFINEMENTS.md`, `POLYGLOT_GDD_DESIGN_NOTES.md`, `AGENT_CASCADE_DESIGN.md`, `HYLLA_FEEDBACK.md`, `workflow`, `.github`, `.gitignore`, `.golangci.yml`, `.goreleaser.yml`, `resources`, `docs`.
- **`ls next/`**: shows `cmd/`, `internal/`, `go.mod`, `magefile.go`, `bin/`, `README.md`, `cover.out` — full rebuild Go module still intact.
- **`ls next/cmd next/internal next/go.mod next/magefile.go`**: all four present.
- **`git log -1 --stat`** (commit 5adf924):
  - Author: Evan Schultz, AuthorDate 2026-05-18.
  - Subject: `feat(structural): drop 6.5.1 delete old tree at root` — conventional-commit style consistent with project rule.
  - Total: **404 files changed, 22 insertions(+), 145661 deletions(-)**.
  - Stat output explicitly lists root-level deletions: `cmd/hylla/main.go` (-38), `cmd/hylla/run.go` (-189), `cmd/hylla/run_test.go` (-357), `go.mod` (-212), `go.sum` (-544), `magefile.go` (-2112), plus the entire `internal/` subtree (storage/dgraph, cli, adapters, service/scope, testutil, update, etc.).
- **`git show --numstat HEAD | tail -10`**: only two files with non-zero insertions are `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/BUILDER_WORKLOG.md` (21 +/9 −) and `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/PLAN.md` (1 +/1 −). Every other entry is `0\tN\t<path>` — pure deletion.
- **`git show --numstat HEAD | head -5` + tail**: zero `next/` paths appear anywhere in the changed-file list. The commit does not touch the rebuild tree.
- **`git status`**: `clean — nothing to commit`. Working tree matches HEAD; no stragglers, no untracked `.go` files at root.
- **`ls *.go`** at worktree root: `zsh: no matches found: *.go` — zero Go files at root level.
- **PLAN.md line 70**: `- **State:** done` for droplet 6.5.1.
- **BUILDER_WORKLOG.md lines 1-27**: `# DROP_6.5 — Builder Worklog` header followed by `## Droplet 6.5.1 — Round 1` section with builder, completed date, deleted-files list, method (`git rm -rf cmd internal magefile.go go.mod go.sum` + `rm -f hylla`), explicit "Mage targets run: None" rationale, and per-AC PASS verification lines.

### Trace or cases

**A6.5.1.1 — `ls` confirms deletions + `next/` preserved.** `ls -1` at root shows none of the six deleted entries (`cmd`, `internal`, `magefile.go`, `go.mod`, `go.sum`, `hylla`), and `next` is listed. `ls next/` shows `cmd/`, `internal/`, `go.mod`, `magefile.go`. **Holds.**

**A6.5.1.2 — `git status` shows deletions for tracked files; no untracked Go.** `git status` is clean (commit already landed); `git show --stat HEAD` enumerates 402 pure-deletion entries (everything from `cmd/hylla/main.go` through `magefile.go`). `git show --numstat HEAD` shows only BUILDER_WORKLOG.md and PLAN.md with insertion counts — both markdown, both inside the drop's own workflow directory. **Holds.**

**A6.5.1.3 — No `mage check` run; module intentionally broken between 6.5.1 and 6.5.3.** BUILDER_WORKLOG.md line 15 explicitly states "Mage targets run: None — root has no valid Go module after this droplet". Root has no `go.mod`; any `mage check` would fail and was correctly skipped per planner's intentional-broken-window scope. **Holds.**

**A6.5.1.4 — Fail loudly if unexpected Go files remain at root.** `ls *.go` at root returns the zsh "no matches found" error — zero Go files present at root level. The only Go files in the worktree now live inside `next/`. **Holds.**

**Spawn additional check 5 (preserved-at-root spot check).** From `ls -1` output: CLAUDE.md (27.9K), SPEC.md (196.9K), PLAN.md (5.1K), REFINEMENTS.md (33.7K), POLYGLOT_GDD_DESIGN_NOTES.md (124.1K), AGENT_CASCADE_DESIGN.md (23.5K), HYLLA_FEEDBACK.md (9.2K), `workflow/`, `.github/`, `.gitignore` (1009B), `.golangci.yml`, `.goreleaser.yml` — all present. README.md is absent at root — but the planner does not require root README.md until droplet 6.5.2 (which `git mv`s `next/README.md` → `README.md`); the spawn-task line includes `README.md (if existed)` carve-out, and it did not exist at root pre-6.5.1. **Holds.**

**Spawn additional check 6 (`next/` untouched).** `ls next/` shows the full module tree; `git show --numstat HEAD` enumeration contains zero entries with `next/` prefix. **Holds.**

**Spawn additional check 7 (PLAN.md droplet 6.5.1 state = done).** PLAN.md line 70 (inside `### Droplet 6.5.1 — Delete old tree at root`): `- **State:** done`. **Holds.**

**Spawn additional check 8 (BUILDER_WORKLOG.md round heading).** Line 3: `## Droplet 6.5.1 — Round 1`. **Holds.**

### Conclusion

**PASS.** Droplet 6.5.1 R1 build implements its declared scope exactly: 402 pure deletions removing the old tree at root (`cmd/`, `internal/`, root `magefile.go`, root `go.mod`, root `go.sum`, root binary), zero Go files added, zero `next/` files touched, all preserved root markdown / config files left intact, PLAN.md state flipped to `done`, BUILDER_WORKLOG.md round section present. The intentional broken-Go-module window between 6.5.1 and 6.5.3 is explicit in planner scope and worklog. All four ACs (A6.5.1.1–A6.5.1.4) and all four spawn additional checks (preserved-root, next/untouched, PLAN state, worklog heading) hold.

### Unknowns

None affecting the verdict.

### Findings

None.

### Hylla Feedback

N/A — droplet 6.5.1 touched zero Go files (pure root-level deletions); Hylla MCP is not in scope for this verification. Markdown / `git show` / `ls` evidence covers every claim.
