# DROP_6.5 — STRUCTURAL_COLLAPSE

**State:** planning
**Blocked by:** —
**Paths (expected):** `cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `README.md`, `.gitignore`, `CLAUDE.md`, `SPEC.md`, `next/` (full subtree — moved to root)
**Packages (expected):** `github.com/evanmschultz/hylla-next/internal/core`, `github.com/evanmschultz/hylla-next/internal/ports`, `github.com/evanmschultz/hylla-next/internal/adapters/log/noop`, `github.com/evanmschultz/hylla-next/internal/adapters/log/slog`, `github.com/evanmschultz/hylla-next/cmd/hylla` (all renamed → `github.com/evanmschultz/hylla/...`)
**PLAN.md ref:** `PLAN.md` → `DROP_6.5_STRUCTURAL_COLLAPSE` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-18
**Closed:** —

## Scope

Collapse the `next/` subdirectory into the worktree root, eliminating the dual-tree structure that existed while the rebuild progressed alongside the reference-only old tree. The old tree (`cmd/`, `internal/`, root `magefile.go`, root `go.mod`, root `go.sum`) is deleted first; the rebuild tree (`next/cmd/`, `next/internal/`, `next/magefile.go`, `next/go.mod`) is then moved to root via `git mv` (preserving git history). The module path is renamed from `github.com/evanmschultz/hylla-next` to `github.com/evanmschultz/hylla` in `go.mod` and all Go import statements. Forward-looking docs (CLAUDE.md, SPEC.md logger section, README.md) are updated to remove stale `next/` path references. End state: branch root looks like the `main` branch target post-merge — single Go module at root, no `next/` subdirectory.

## Planner

### Audit Summary (Phase 1 evidence)

**Old tree at root (to delete in 6.5.1):**
- `cmd/hylla/` — 3 Go files (main.go, run.go, run_test.go)
- `internal/` — 376 Go files across adapters, cli, core, ingest, lang, ports, projectpath, service, testutil, update
- `magefile.go` — 66.7K old-tree magefile
- `go.mod` — module `github.com/evanmschultz/hylla`, 10.1K with full dependency list
- `go.sum` — 50.0K
- `hylla` — 72.5M compiled binary on disk (gitignored via `/hylla`)

**Rebuild tree under `next/` (to move in 6.5.2):**
- `next/cmd/hylla/main.go` — stdlib only, no hylla-next imports
- `next/internal/core/` — 4 Go files; 2 test files import `github.com/evanmschultz/hylla-next/internal/core`
- `next/internal/ports/` — 7 Go files; 3 files import `github.com/evanmschultz/hylla-next/internal/ports`
- `next/internal/adapters/log/noop/` — 2 Go files; both import `github.com/evanmschultz/hylla-next/internal/...`
- `next/internal/adapters/log/slog/` — 2 Go files; both import `github.com/evanmschultz/hylla-next/internal/...`
- `next/magefile.go` — stdlib only, no module imports; contains stale `next/` references in docstrings + one error message
- `next/go.mod` — module `github.com/evanmschultz/hylla-next`, `go 1.26.1`, no dependencies
- `next/go.sum` — does NOT exist (rebuild has no dependencies yet)
- `next/cover.out` — generated coverage artifact; gitignore has `coverage.out` (not `cover.out`), so may be tracked; builder must verify via `git ls-files next/cover.out`
- `next/README.md` — describes `next/` rationale; becomes root README.md (content rewrite needed)
- `next/bin/hylla` — compiled binary, gitignored via `/next/bin/`; not moved via git mv

**Import sites requiring rename (10 occurrences across 8 files + go.mod):**
1. `next/internal/core/artifact_ref_test.go` — import `github.com/evanmschultz/hylla-next/internal/core`
2. `next/internal/core/enrichment_mode_test.go` — import `github.com/evanmschultz/hylla-next/internal/core`
3. `next/internal/adapters/log/noop/adapter.go` — import `github.com/evanmschultz/hylla-next/internal/ports`
4. `next/internal/adapters/log/noop/adapter_test.go` — imports `hylla-next/internal/adapters/log/noop` + `hylla-next/internal/ports`
5. `next/internal/adapters/log/slog/adapter.go` — import `github.com/evanmschultz/hylla-next/internal/ports`
6. `next/internal/adapters/log/slog/adapter_test.go` — imports `hylla-next/internal/adapters/log/slog` + `hylla-next/internal/ports`
7. `next/internal/ports/logger_test.go` — import `github.com/evanmschultz/hylla-next/internal/ports`
8. `next/internal/ports/ports_test.go` — import `github.com/evanmschultz/hylla-next/internal/ports`
- Plus `next/go.mod` module declaration

**String literals NOT renamed:** `artifact_ref_test.go` contains test-data strings `"github.com/evanmschultz/hylla-next"` and `"github.com/evanmschultz/hylla-next@polyglot-foundation"` — these are parser test inputs exercising `ArtifactRef.Parse` against a specific artifact ID form. The parser handles arbitrary artifact IDs; these test cases remain valid regardless of the current module's name.

**Forward-looking docs requiring update:**
- `CLAUDE.md` — 3 occurrences of `next/` in forward-looking sections (Branch Context §, CLI subcommand test gate §, Hylla Self-Ingest §)
- `SPEC.md` — 3 occurrences at lines 216/226/228 (logger port section; file path examples now at root)
- `SPEC.md` lines 1752/1757 — references to `next/desktop/` in stil-solid Track 2 context; these are a DIFFERENT `next/` (future Tauri desktop app in the stil-solid project); do NOT update
- `README.md` — will be `git mv`'d from `next/README.md`; content needs rewrite (old content describes `next/` subdirectory rationale which no longer applies post-collapse)
- `.gitignore` — `/next/bin/` entry must become `/bin/` (rebuild's magefile writes binary to `bin/` at module root)

**CI YAML:** No `next/` references. Uses `go-version-file: go.mod` (root) and `mage check` (root) — both correct post-collapse. No YAML changes needed.

**`.goreleaser.yml` / `.golangci.yml`:** Tiny config files (287B / 263B). Builder checks in 6.5.4 AC for stale path references; expected low risk.

---

### Droplet 6.5.1 — Delete old tree at root

- **State:** todo
- **Paths:**
  - `cmd/` (delete entire directory)
  - `internal/` (delete entire directory)
  - `magefile.go` (delete root-level old magefile)
  - `go.mod` (delete root-level old go.mod)
  - `go.sum` (delete root-level old go.sum)
  - `hylla` (delete root-level compiled binary if present on disk; gitignored so no `git rm`)
- **Packages:** N/A — deleting old tree, not modifying Go packages. No `mage check` at end (root has no valid Go module after deletion).
- **Acceptance:**
  - A6.5.1.1: `ls` at worktree root shows no `cmd/`, no `internal/`, no `magefile.go`, no `go.mod`, no `go.sum`, no `hylla` binary. Root-level `next/` directory still present.
  - A6.5.1.2: `git status` shows deletions for all old-tree tracked files. No new untracked Go files.
  - A6.5.1.3: No `mage check` — root has no valid Go module between 6.5.1 and 6.5.3. This is expected and correct.
  - A6.5.1.4: Fail loudly if any unexpected Go files remain at root that are not inside `next/`. Surface for re-planning; do not silently continue.
- **Blocked by:** —

---

### Droplet 6.5.2 — Move rebuild tree from `next/` to root + update .gitignore

- **State:** todo
- **Paths:**
  - `next/cmd/` → `cmd/` (git mv)
  - `next/internal/` → `internal/` (git mv)
  - `next/magefile.go` → `magefile.go` (git mv)
  - `next/go.mod` → `go.mod` (git mv)
  - `next/README.md` → `README.md` (git mv)
  - `next/cover.out` → `cover.out` (git mv only if `git ls-files next/cover.out` confirms it is tracked; if not tracked, plain `mv` or skip)
  - `next/bin/hylla` — gitignored; delete via `rm -rf next/bin/` (not git-tracked)
  - `next/` — directory should be empty after moves; delete if empty
  - `.gitignore` — update `/next/bin/` → `/bin/`
- **Packages:** None — no import changes yet; Go files are moved but module path still `hylla-next` (broken compile until 6.5.3). Builder does NOT run `mage check` at end of this droplet.
- **Acceptance:**
  - A6.5.2.1: `git status` shows renames (not copies) for all moved files: `next/cmd/hylla/main.go` → `cmd/hylla/main.go`, `next/internal/...` → `internal/...`, `next/magefile.go` → `magefile.go`, `next/go.mod` → `go.mod`, `next/README.md` → `README.md`.
  - A6.5.2.2: `ls` at root confirms: `cmd/`, `internal/`, `magefile.go`, `go.mod`, `README.md` present. No `next/` directory present.
  - A6.5.2.3: `git ls-files next/cover.out` was checked; if tracked, `cover.out` appears at root in `git status` as a rename.
  - A6.5.2.4: `.gitignore` updated: `/next/bin/` entry replaced with `/bin/`.
  - A6.5.2.5: No `mage check` — module path is still `hylla-next` post-move; compile is intentionally broken until 6.5.3.
- **Blocked by:** 6.5.1

---

### Droplet 6.5.3 — Module rename: go.mod + all Go import paths + stale magefile strings

- **State:** todo
- **Paths:**
  - `go.mod` — change module declaration from `github.com/evanmschultz/hylla-next` to `github.com/evanmschultz/hylla`
  - `internal/core/artifact_ref_test.go` — rename import path (NOT the string literals in test data)
  - `internal/core/enrichment_mode_test.go` — rename import path
  - `internal/adapters/log/noop/adapter.go` — rename import path
  - `internal/adapters/log/noop/adapter_test.go` — rename 2 import paths
  - `internal/adapters/log/slog/adapter.go` — rename import path
  - `internal/adapters/log/slog/adapter_test.go` — rename 2 import paths
  - `internal/ports/logger_test.go` — rename import path
  - `internal/ports/ports_test.go` — rename import path
  - `magefile.go` — update stale `next/` references in docstrings (package-level comment line 3: `"Mage targets for the rebuild tree under next/."`, binDir comment referencing `next/bin/hylla`, CheckPkg error message `"must be inside next/"`, any other `next/`-prefixed strings in comments)
- **Packages:** `github.com/evanmschultz/hylla/internal/core`, `github.com/evanmschultz/hylla/internal/ports`, `github.com/evanmschultz/hylla/internal/adapters/log/noop`, `github.com/evanmschultz/hylla/internal/adapters/log/slog`, `github.com/evanmschultz/hylla/cmd/hylla`
- **Acceptance:**
  - A6.5.3.1: `rg "hylla-next" go.mod internal/ cmd/ magefile.go` — zero matches in import paths and module declarations. (String literals in `artifact_ref_test.go` test data are exempt and may still contain `"github.com/evanmschultz/hylla-next"` — those are expected and intentional.)
  - A6.5.3.2: `mage check` PASS from worktree root. All packages build and all tests pass. Coverage gate holds (≥70% per package with tests).
  - A6.5.3.3: `rg "next/" magefile.go` — zero matches (all stale docstring references removed).
  - A6.5.3.4: Per-file edit approach used (NOT global sed). Each file edited individually via the `Edit` tool for audit clarity.
- **Blocked by:** 6.5.2

---

### Droplet 6.5.4 — Forward-looking doc updates (CLAUDE.md, SPEC.md, README.md)

- **State:** todo
- **Paths:**
  - `CLAUDE.md` — 3 `next/` references updated:
    1. Branch Context section: remove `next/` framing; describe single-tree structure post-collapse
    2. CLI subcommand test gate §: `next/cmd/hylla/` → `cmd/hylla/`
    3. Hylla Self-Ingest section: update `source_dir` / `next/` references; `github.com/evanmschultz/hylla-next` artifact ref → `github.com/evanmschultz/hylla` (or note rebuild artifact is now same as main artifact)
  - `SPEC.md` — 3 `next/` references updated (lines 216/226/228 in logger section):
    - `next/internal/ports/logger.go` → `internal/ports/logger.go`
    - `next/internal/adapters/log/slog/` → `internal/adapters/log/slog/`
    - `next/internal/adapters/log/noop/` → `internal/adapters/log/noop/`
    - Lines 1752/1757 (`next/desktop/` in stil-solid Track 2 context) — DO NOT TOUCH
  - `README.md` — full content rewrite: remove `next/` rationale (subdirectory context no longer applies); replace with forward-facing description of the Hylla rebuild's current tree shape and how to work in the now-collapsed structure
  - `.golangci.yml` — check for stale path references (expected: none; builder verifies and updates if found)
  - `.goreleaser.yml` — check for stale path references (expected: none; builder verifies and updates if found)
- **Packages:** N/A — markdown/config only. No `mage check` required.
- **Acceptance:**
  - A6.5.4.1: `rg "next/" CLAUDE.md` — zero matches in forward-looking contexts. (Historical sections that describe the drop-N-M cascade record are acceptable if present; newly added text has zero `next/` references.)
  - A6.5.4.2: `rg "next/" SPEC.md` — only lines 1752/1757 (stil-solid Track 2 context, NOT this drop's concern) remain; logger section lines 216/226/228 show root-relative paths.
  - A6.5.4.3: `README.md` describes the post-collapse tree accurately: no mention of `next/` subdirectory structure.
  - A6.5.4.4: `.golangci.yml` and `.goreleaser.yml` confirmed to have no stale `next/`-prefixed path references (or updated if found).
  - A6.5.4.5: `mage check` PASS — markdown-only droplet, but builder confirms no Go compilation regression from doc edits (no accidental edits to `.go` files).
- **Blocked by:** 6.5.3

---

## Notes

**CI YAML path-glob patterns (out of scope — flagged for follow-up):** `ci.yml`'s LLM-sensitive file detection patterns reference old-tree paths (`internal/core/config.go`, `internal/cli/...`, `internal/adapters/enrich/...`, etc.). Post-collapse these patterns will be stale — the rebuild uses different internal package paths and does not yet have LLM-sensitive code. This means the LLM-triggered live CI jobs (`llm-provider-live`, `llm-mcp-live`) will underfire rather than overfire (stale patterns miss real changes). This is the safer failure mode and does not block this drop. A follow-up drop (or the first drop that adds LLM-sensitive rebuild code) should update these patterns. Flagged in `REFINEMENTS.md` at drop close.

**Rebuild artifact ref change:** After collapse, the rebuild IS the main tree on this branch. The Hylla Self-Ingest artifact ref for rebuild code (`github.com/evanmschultz/hylla-next@polyglot-foundation`) will need updating to `github.com/evanmschultz/hylla@polyglot-foundation` in CLAUDE.md and for any future ingest calls. This is captured in droplet 6.5.4's CLAUDE.md update scope.

**`cover.out` tracking decision:** Git's `cover.out` tracking status is runtime-determined by the builder in 6.5.2 via `git ls-files next/cover.out`. If tracked: `git mv`. If not: plain `mv` or leave behind. The gitignore pattern `coverage.out` does NOT cover `cover.out` — builder adds `cover.out` to the gitignore if it should not be tracked (standard practice: generated coverage files are not committed). If the file was previously committed by mistake, the `git rm` in 6.5.2 corrects it.

**`next/README.md` rewrite scope (6.5.4):** The content that explains WHY there was a `next/` subdirectory is now historical. The new README.md should describe the current tree shape (post-collapse rebuild at root, cascade workflow under `workflow/drops/`, spec at SPEC.md) — essentially a forward-facing project README. Keep it concise; the detailed project guide lives in CLAUDE.md.

**Droplet ordering is strictly sequential:** 6.5.1 → 6.5.2 → 6.5.3 → 6.5.4. No parallelization possible because each droplet's output is another's precondition. Root has no valid Go module between 6.5.1 close and 6.5.3 close — builder must not attempt `mage check` during 6.5.2.
