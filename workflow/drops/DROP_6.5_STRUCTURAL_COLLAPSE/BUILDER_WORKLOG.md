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

## Droplet 6.5.3 — Round 1

- **Builder:** go-builder-agent (subagent)
- **Completed:** 2026-05-18
- **Files edited (per PLAN.md droplet 6.5.3 scope, per-file Edit discipline):**
  - `go.mod` — module declaration `github.com/evanmschultz/hylla-next` → `github.com/evanmschultz/hylla`
  - `internal/core/artifact_ref.go` — godoc string at line 27 renamed (NOT exempt)
  - `internal/core/artifact_ref_test.go` — import at line 11 renamed; test data string literals at lines 33/34/38/39 left intact (EXEMPT per PLAN.md)
  - `internal/core/enrichment_mode_test.go` — import renamed
  - `internal/adapters/log/noop/adapter.go` — import renamed
  - `internal/adapters/log/noop/adapter_test.go` — 2 imports renamed
  - `internal/adapters/log/slog/adapter.go` — import renamed
  - `internal/adapters/log/slog/adapter_test.go` — 2 imports renamed
  - `internal/ports/logger_test.go` — import renamed
  - `internal/ports/ports_test.go` — import renamed
  - `magefile.go` — package doc comment (line 3), binDir godoc (lines 39-44), Build godoc (line 47), CheckPkg godoc (lines 98-103), CheckPkg inline comment (line 125), error message (line 113), coverageGate comment example (line 215)
- **Mage targets run:** `mage check` — PASS
  - `github.com/evanmschultz/hylla/internal/adapters/log/noop`: 100.0% coverage
  - `github.com/evanmschultz/hylla/internal/adapters/log/slog`: 100.0% coverage
  - `github.com/evanmschultz/hylla/internal/core`: 100.0% coverage
  - `github.com/evanmschultz/hylla/internal/ports`: 100.0% coverage
  - `github.com/evanmschultz/hylla/cmd/hylla`: testless package, coverage gate no-op (correct)
- **Method:** All edits via Edit tool (per-file, surgical); no global sed.

### AC verification

- A6.5.3.1: All `hylla-next` import path occurrences removed from `go.mod`, `internal/`, `cmd/`, `magefile.go`. `artifact_ref_test.go` test data string literals still contain `"github.com/evanmschultz/hylla-next"` as intended (exempt). PASS.
- A6.5.3.2: `mage check` PASS from worktree root. All 4 packages with tests at 100% coverage. PASS.
- A6.5.3.3: All `next/` references removed from magefile (package doc, binDir comment, Build godoc, CheckPkg godoc + inline comment + error message, coverageGate comment example). PASS.
- A6.5.3.4: Per-file Edit approach used exclusively. PASS.

### Hylla Feedback

N/A — task touched only non-Go imports (all edits were string renames within existing Go files; no new symbols, no structural queries needed). Hylla is Go-code semantics only; import path renaming across committed files is a text replacement with no benefit from graph-walk or vector search.

## Droplet 6.5.4 — Round 1

- **Builder:** go-builder-agent (subagent)
- **Completed:** 2026-05-18
- **Files edited (all markdown/YAML — no Go files):**
  - `CLAUDE.md` — Branch Context section rewritten (single-tree post-collapse); Hylla Self-Ingest section rewritten (one artifact, `hylla@polyglot-foundation`; `source_dir="next"` removed); `resources/` bullet removed from Project Structure (directory absent post-6.5.2.5); CLI test gate § `next/cmd/hylla/` → `cmd/hylla/`; schema gotchas note updated with dual artifact ref.
  - `SPEC.md` — logger section: `next/internal/ports/logger.go` → `internal/ports/logger.go` (line 216); `next/internal/adapters/log/slog/` → `internal/adapters/log/slog/` (line 226); `next/internal/adapters/log/noop/` → `internal/adapters/log/noop/` (line 228). Track 2: `next/desktop/` → `desktop/` at lines 1752+1757.
  - `README.md` — full rewrite: forward-facing rebuild project README describing post-collapse tree, build commands, design docs.
  - `PLAN.md` (root) — Branch Context row updated (single-tree statement; old tree removed); Hylla artifacts row updated (`hylla-next@polyglot-foundation` → `hylla@polyglot-foundation`, `next/` removed). Historical drop rows and Notes untouched.
  - `.github/workflows/ci.yml` — removed `mage bootstrap` steps and associated "Install pinned Go tools" + "Show pinned tool versions" steps from `check` job; removed `mage bootstrap` steps from `llm-provider-live` and `llm-mcp-live` jobs; replaced `mage checkLive` calls with `if: false` stub steps and explanatory comments.
  - `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/PLAN.md` — droplet 6.5.4 state `todo` → `done`.
- **Mage targets run:** None — markdown/YAML only. No Go files touched (A6.5.4.7).
- **`.golangci.yml`**: confirmed no `next/` or `hylla-next` references. No edit needed.
- **`.goreleaser.yml`**: confirmed no `next/` or `hylla-next` references. No edit needed.

### AC verification

- A6.5.4.1: `next/` — zero occurrences in CLAUDE.md (Branch Context, Self-Ingest, Project Structure, CLI test gate all updated). `hylla-next` — zero occurrences (artifact ref updated). `source_dir.*next` — zero occurrences (ingest hint updated). PASS.
- A6.5.4.2: `next/` — zero occurrences in SPEC.md (lines 216, 226, 228, 1752, 1757 all updated). PASS.
- A6.5.4.3: PLAN.md changes limited to Branch Context (line 19) and Hylla artifacts (lines 25–26). Historical DROP_3/4/5/6 rows (lines 40–43) and Notes (lines 45–49) byte-identical. PASS.
- A6.5.4.4: `mage bootstrap` — zero occurrences in ci.yml. `mage checkLive` — zero occurrences in ci.yml (replaced with `if: false` stubs). PASS.
- A6.5.4.5: README.md exists at root; describes post-collapse tree, build commands, design docs. No mention of `next/` subdirectory structure. PASS.
- A6.5.4.6: `.golangci.yml` and `.goreleaser.yml` confirmed — no stale `next/`-prefixed or `hylla-next` references. PASS.
- A6.5.4.7: Zero `.go` files in this droplet's diff. Markdown + YAML only. PASS.

### Hylla Feedback

N/A — task touched only non-Go files (markdown, YAML). Hylla is Go-code only; no Hylla queries needed or applicable.
