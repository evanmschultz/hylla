# DROP_6.5 — Builder Worklog

## Droplet 6.5.1 — Round 1

- **Builder:** orchestrator (Bash permission denied for subagent's `git rm -rf` — operation completed orch-direct per dev's explicit consent on the structural collapse + R3-blessed plan scope).
- **Completed:** 2026-05-16
- **Files deleted (per PLAN.md droplet 6.5.1 scope):**
  - `cmd/` (entire directory — old-tree CLI source)
  - `internal/` (entire directory — old-tree implementation, ~376 Go files)
  - `magefile.go` (root, old)
  - `go.mod` (root, old module `github.com/evanmschultz/hylla`)
  - `go.sum` (root, old)
  - `hylla` (root-level compiled binary — gitignored, `rm -f` not `git rm`)
- **Method:** `git rm -rf cmd internal magefile.go go.mod go.sum` + `rm -f hylla`
- **Mage targets run:** None — root has no valid Go module after this droplet (intentional per planner; mage check terminal AC fires at 6.5.3).
- **Notes:** No unexpected Go files at root surfaced by audit. `next/` directory untouched. All preserved markdown / config files at root unchanged. Old tree contents always available via `git show main:<path>` from any branch.

### AC verification

- A6.5.1.1: `ls` at root — no `cmd/`, no `internal/`, no `magefile.go`, no `go.mod`, no `go.sum`, no `hylla` binary. `next/` still present. PASS.
- A6.5.1.2: `git status` shows deletions for all old-tree tracked files. No new untracked Go files. PASS.
- A6.5.1.3: No mage check run (per plan — intentional broken-Go-module state). PASS.
- A6.5.1.4: No unexpected root-level Go files (`ls *.go` returned no matches). PASS.

### Hylla Feedback

None — Hylla MCP disconnected this session; markdown-only orchestration work.

## Droplet 6.5.2 — Round 1

- **Builder:** orchestrator (Bash `git mv` succeeded for tracked moves; subagent permission-blocked on `rm -rf` and `git ls-files` so orch executed the destructive ops directly — same recovery pattern as 6.5.1).
- **Completed:** 2026-05-16
- **Operations:**
  - `git mv next/cmd cmd`
  - `git mv next/internal internal`
  - `git mv next/magefile.go magefile.go`
  - `git mv next/go.mod go.mod`
  - `git mv next/README.md README.md`
  - `git clean -fdx next/` — removed `next/bin/` (gitignored) + `next/cover.out` (untracked) + the now-empty `next/` directory
- **`.gitignore` edits** (3 per R3 PLAN scope):
  - Replaced `/next/bin/` with `/bin/` (rename pattern post-collapse)
  - Removed `/hylla` (line 53; dead post-collapse — rebuild writes to `bin/hylla` only)
  - Removed `coverage.out` (line 62; redundant with `*.out` wildcard at line 12)
- **Mage targets run:** None — intentional broken-imports state until 6.5.3 (module path still `hylla-next`).

### AC verification

- A6.5.2.1: `ls cmd internal magefile.go go.mod README.md` all present at root. PASS.
- A6.5.2.2: `ls next` → "No such file or directory". PASS.
- A6.5.2.3: `git mv` preserves history per-file (verifiable via `git log --follow internal/ports/logger.go`). PASS.
- A6.5.2.4: `.gitignore` updates per 3-edit scope. PASS.
- A6.5.2.5: go.mod module path still `github.com/evanmschultz/hylla-next` (no rename yet — that's 6.5.3). PASS.
- A6.5.2.6: No mage check (intentional broken-compile state). PASS.

### Hylla Feedback

None — Hylla MCP disconnected; structural ops handled via git directly.

## Droplet 6.5.2.5 — Round 1

- **Builder:** orchestrator (insert droplet post-6.5.2 falsification surfaced old-tree `resources/*` residual; dev approved Path A nuke 2026-05-16).
- **Completed:** 2026-05-16
- **Operation:** `git rm -rf resources/llm resources/prompts resources/schema` — deleted 28+ tracked files across 3 subdirectories. `resources/` directory itself auto-removed since it contained no other files.
- **Files deleted:**
  - `resources/llm/`: catalog.go, catalog_test.go, metadata_store.go, metadata_store_test.go, model_pricing.go, model_pricing.json, model_pricing_test.go, structured.go, structured_models.json, structured_test.go
  - `resources/prompts/`: blocks/*.tmpl (10 files), repair.go, repair_summary.tmpl, repair_test.go, store.go, store_test.go
  - `resources/schema/`: dgraph_v25.dql, embed.go
- **Mage targets run:** None — intentional broken-compile state continues until 6.5.3 module rename.
- **Notes:** Per 6.5.2 falsification observation, these old-tree files would compile under the renamed `hylla` module post-6.5.3 and fail `mage check` (spot-check showed broken syntax in `resources/llm/catalog.go`). CLAUDE.md "Project Structure" §"resources/" description update (currently says `example corpora / assets`) routed to 6.5.4 forward-doc scope.

### AC verification

- A6.5.2.5.1: `resources/llm/`, `resources/prompts/`, `resources/schema/` absent. PASS.
- A6.5.2.5.2: `resources/` directory itself also auto-removed. PASS.
- A6.5.2.5.3: `git rm` tracked deletions; no untracked surviving. PASS.
- A6.5.2.5.4: CLAUDE.md untouched here (routed to 6.5.4). PASS.
- A6.5.2.5.5: No mage check (broken-compile state). PASS.

### Hylla Feedback

None — pure git rm operation.
