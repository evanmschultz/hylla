# DROP_6.5 — STRUCTURAL_COLLAPSE

**State:** done
**Blocked by:** —
**Paths (expected):** `cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `README.md`, `.gitignore`, `CLAUDE.md`, `SPEC.md`, `next/` (full subtree — moved to root)
**Packages (expected):** `github.com/evanmschultz/hylla-next/internal/core`, `github.com/evanmschultz/hylla-next/internal/ports`, `github.com/evanmschultz/hylla-next/internal/adapters/log/noop`, `github.com/evanmschultz/hylla-next/internal/adapters/log/slog`, `github.com/evanmschultz/hylla-next/cmd/hylla` (all renamed → `github.com/evanmschultz/hylla/...`)
**PLAN.md ref:** `PLAN.md` → `DROP_6.5_STRUCTURAL_COLLAPSE` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-18
**Closed:** 2026-05-18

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
- `CLAUDE.md` — ≥6 occurrences of `next/` across 3 forward-looking sections: Branch Context § (line 69 ×3 + line 75 ×1), CLI subcommand test gate § (line 206 ×2). The `rg "next/" CLAUDE.md` AC backstop (A6.5.4.1) catches all of them. CLAUDE.md line 78 also contains `hylla-next` and `source_dir="next"` (no trailing slash — not matched by `next/` pattern); A6.5.4.1's additional backstops cover these.
- `SPEC.md` — 3 occurrences at lines 216/226/228 (logger port section; file path examples now at root)
- `SPEC.md` lines 1752/1757 — references to `next/desktop/` are Hylla rebuild's own `next/` (Wails desktop app wiring in DROP_8F/9F context, NOT a stil-solid project path). Change `next/desktop/` → `desktop/` in both lines. These ARE in scope for 6.5.4.
- `README.md` — will be `git mv`'d from `next/README.md`; content needs rewrite (old content describes `next/` subdirectory rationale which no longer applies post-collapse)
- `.gitignore` — three changes: (1) `/next/bin/` entry → `/bin/`; (2) remove dead `/hylla` entry (old-tree binary, never created by rebuild magefile); (3) remove redundant `coverage.out` entry (already covered by `*.out` wildcard at line 12). `cover.out` (rebuild magefile's coverage artifact) is also already covered by `*.out`; no new entry needed.

**CI YAML:** Uses `go-version-file: go.mod` (root) and `mage check` (root) — both correct post-collapse. However, `ci.yml` line 99 invokes `mage bootstrap` and lines 207/305 invoke `mage checkLive`; neither target exists in the rebuild's magefile (`Build`, `Check`, `CheckPkg`, `Fix` only). These old-tree CI scaffolding steps must be removed in 6.5.4 to prevent CI hard-failure on push.

**`.goreleaser.yml` / `.golangci.yml`:** Tiny config files (287B / 263B). Builder checks in 6.5.4 AC for stale path references; expected low risk.

---

### Droplet 6.5.1 — Delete old tree at root

- **State:** done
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

- **State:** done
- **Paths:**
  - `next/cmd/` → `cmd/` (git mv)
  - `next/internal/` → `internal/` (git mv)
  - `next/magefile.go` → `magefile.go` (git mv)
  - `next/go.mod` → `go.mod` (git mv)
  - `next/README.md` → `README.md` (git mv)
  - `next/cover.out` → `cover.out` (git mv only if `git ls-files next/cover.out` confirms it is tracked; if not tracked, plain `mv` or `rm` — file must leave `next/` either way so `next/` can be deleted)
  - `next/bin/hylla` — gitignored; delete via `rm -rf next/bin/` (not git-tracked)
  - `next/` — directory should be empty after moves; delete if empty
  - `.gitignore` — three edits: (1) `/next/bin/` entry → `/bin/`; (2) remove dead `/hylla` entry (line 53); (3) remove redundant `coverage.out` entry (line 62 — already covered by `*.out` wildcard at line 12)
- **Packages:** None — no import changes yet; Go files are moved but module path still `hylla-next` (broken compile until 6.5.3). Builder does NOT run `mage check` at end of this droplet.
- **Acceptance:**
  - A6.5.2.1: `git status` shows renames (not copies) for all moved files: `next/cmd/hylla/main.go` → `cmd/hylla/main.go`, `next/internal/...` → `internal/...`, `next/magefile.go` → `magefile.go`, `next/go.mod` → `go.mod`, `next/README.md` → `README.md`.
  - A6.5.2.2: `ls` at root confirms: `cmd/`, `internal/`, `magefile.go`, `go.mod`, `README.md` present. No `next/` directory present.
  - A6.5.2.3: `git ls-files next/cover.out` was checked; if tracked, `cover.out` appears at root in `git status` as a rename; if untracked, file was moved or removed so `next/` is clean.
  - A6.5.2.4: `.gitignore` has three edits: (1) `/next/bin/` → `/bin/`; (2) `/hylla` entry removed; (3) redundant `coverage.out` line removed. `rg "^/next/bin/" .gitignore` — zero matches; `rg "^/hylla$" .gitignore` — zero matches; `rg "^coverage\.out$" .gitignore` — zero matches. The `*.out` wildcard (line 12) already covers `cover.out` and `coverage.out`; no additional entry needed.
  - A6.5.2.5: No `mage check` — module path is still `hylla-next` post-move; compile is intentionally broken until 6.5.3.
- **Blocked by:** 6.5.1

---

### Droplet 6.5.2.5 — Nuke old-tree `resources/` contents (dev-approved Path A 2026-05-16)

- **State:** done
- **Paths:**
  - `resources/llm/` (5 .go + 4 _test.go + 2 .json — entire subdirectory)
  - `resources/prompts/` (2 .go + 1 _test.go + 11 .tmpl — entire subdirectory)
  - `resources/schema/` (1 .go + 1 .dql — entire subdirectory)
- **Packages:** N/A (old-tree leftovers, never imported by rebuild).
- **Scope:** Per 6.5.2 build-QA falsification observation: `resources/` contained 16 old-tree `.go` files (broken syntax per spot-check at `resources/llm/catalog.go`) + their data files. CLAUDE.md "Project Structure" §"resources/" describes `example corpora / assets (resources/arxiv/...)` — aspirational; actual contents are old-tree implementation. Planner audit conflated description with reality. Post-collapse with module renamed to `hylla` (6.5.3), `go build ./...` would compile these and fail. Per dev decision 2026-05-16 (Path A) + `[[always-lean-clean-consistent]]`: nuke all `resources/*` so the clean-collapse end state contains zero old-tree filesystem residual. If data is needed later, re-add intentionally in a future drop.
- **Acceptance:**
  - A6.5.2.5.1: `resources/llm/`, `resources/prompts/`, `resources/schema/` do not exist.
  - A6.5.2.5.2: If `resources/` directory itself still exists, it's empty (rmdir candidate). If absent, also acceptable.
  - A6.5.2.5.3: `git status` shows deletions for tracked resources files; no new untracked.
  - A6.5.2.5.4: CLAUDE.md "Project Structure" §"resources/" description update routed to 6.5.4 forward-doc scope (do NOT touch CLAUDE.md here).
  - A6.5.2.5.5: No `mage check` — module path still `hylla-next` (broken-compile state continues until 6.5.3).
- **Blocked by:** 6.5.2

---

### Droplet 6.5.3 — Module rename: go.mod + all Go import paths + stale magefile strings

- **State:** done
- **Paths:**
  - `go.mod` — change module declaration from `github.com/evanmschultz/hylla-next` to `github.com/evanmschultz/hylla`
  - `internal/core/artifact_ref.go` — update line 27 godoc example string from `"github.com/evanmschultz/hylla-next"` to `"github.com/evanmschultz/hylla"` (godoc, not test data; NOT exempt)
  - `internal/core/artifact_ref_test.go` — rename import path (NOT the string literals in test data)
  - `internal/core/enrichment_mode_test.go` — rename import path
  - `internal/adapters/log/noop/adapter.go` — rename import path
  - `internal/adapters/log/noop/adapter_test.go` — rename 2 import paths
  - `internal/adapters/log/slog/adapter.go` — rename import path
  - `internal/adapters/log/slog/adapter_test.go` — rename 2 import paths
  - `internal/ports/logger_test.go` — rename import path
  - `internal/ports/ports_test.go` — rename import path
  - `magefile.go` — update stale `next/` references in docstrings (package-level comment line 3: `"Mage targets for the rebuild tree under next/."`, binDir comment referencing `next/bin/hylla`, CheckPkg error message `"must be inside next/"`, any other `next/`-prefixed strings in comments); also update line 215 comment `github.com/evanmschultz/hylla-next/cmd/hylla` → `github.com/evanmschultz/hylla/cmd/hylla` (coverage-profile example in comment; caught by A6.5.3.1 `rg "hylla-next" magefile.go` gate)
- **Packages:** `github.com/evanmschultz/hylla/internal/core`, `github.com/evanmschultz/hylla/internal/ports`, `github.com/evanmschultz/hylla/internal/adapters/log/noop`, `github.com/evanmschultz/hylla/internal/adapters/log/slog`, `github.com/evanmschultz/hylla/cmd/hylla`
- **Acceptance:**
  - A6.5.3.1: `rg "hylla-next" go.mod internal/ cmd/ magefile.go` — zero matches in import paths and module declarations. (String literals in `artifact_ref_test.go` test data are exempt and may still contain `"github.com/evanmschultz/hylla-next"` — those are expected and intentional.)
  - A6.5.3.2: `mage check` PASS from worktree root. All packages build and all tests pass. Coverage gate holds (≥70% per package with tests).
  - A6.5.3.3: `rg "next/" magefile.go` — zero matches (all stale docstring references removed).
  - A6.5.3.4: Per-file edit approach used (NOT global sed). Each file edited individually via the `Edit` tool for audit clarity.
- **Blocked by:** 6.5.2

---

### Droplet 6.5.4 — Forward-looking doc updates (CLAUDE.md, SPEC.md, README.md)

- **State:** done
- **Paths:**
  - `CLAUDE.md` — all `next/` references in forward-looking sections updated (≥6 occurrences across 3 sections):
    1. Branch Context section (line 69 area): remove `next/` framing; describe single-tree structure post-collapse
    2. CLI subcommand test gate § (line 206 area): `next/cmd/hylla/` → `cmd/hylla/`
    3. Hylla Self-Ingest section (lines 75/78 area): update `source_dir` / `next/` references; `github.com/evanmschultz/hylla-next` artifact ref → `github.com/evanmschultz/hylla` (rebuild artifact is now same as main artifact post-collapse)
  - `SPEC.md` — 5 `next/` references updated:
    - Lines 216/226/228 (logger section): `next/internal/ports/logger.go` → `internal/ports/logger.go`, `next/internal/adapters/log/slog/` → `internal/adapters/log/slog/`, `next/internal/adapters/log/noop/` → `internal/adapters/log/noop/`
    - Line 1752: `next/desktop/` → `desktop/` (Hylla rebuild's own Wails wiring path; not stil-solid)
    - Line 1757: `next/desktop/` → `desktop/` (same — DROP_9F graph view wiring path)
  - `PLAN.md` (project root) — forward-looking lines only:
    - Line 19 area: `next/` reference in Branch Context row → remove `next/` framing post-collapse
    - Line 25 area: `next/` reference in Hylla Self-Ingest row → update to root-relative path
    - Lines 40/41/49: historical drop rows — DO NOT TOUCH
  - `.github/workflows/ci.yml` — remove old-tree CI scaffolding that references undefined rebuild targets:
    - Drop `mage bootstrap` step (line 99 area) and associated "Install pinned Go tools" / "Show pinned tool versions" steps (rebuild magefile has no `Bootstrap` target)
    - Drop or stub `mage checkLive` invocations in `llm-provider-live` (line 207) and `llm-mcp-live` (line 305) jobs (rebuild magefile has no `CheckLive` target; these jobs will be rebuilt when LLM-sensitive code is added)
  - `README.md` — full content rewrite: remove `next/` rationale (subdirectory context no longer applies); replace with forward-facing description of the Hylla rebuild's current tree shape and how to work in the now-collapsed structure
  - `.golangci.yml` — check for stale path references (expected: none; builder verifies and updates if found)
  - `.goreleaser.yml` — check for stale path references (expected: none; builder verifies and updates if found)
- **Packages:** N/A — markdown/config only. No `mage check` required.
- **Acceptance:**
  - A6.5.4.1: `rg "next/" CLAUDE.md` — zero matches. All ≥6 forward-looking occurrences updated (3 sections: Branch Context, CLI subcommand test gate, Hylla Self-Ingest). Additionally: `rg "hylla-next" CLAUDE.md` — zero matches (lines 75+78 artifact ref updated); `rg "source_dir.*next" CLAUDE.md` — zero matches (line 78 ingest invocation hint updated). These backstops close strings not matched by the `next/` pattern (no trailing slash).
  - A6.5.4.2: `rg "next/" SPEC.md` — zero matches. Logger section lines 216/226/228 show root-relative paths; lines 1752/1757 updated from `next/desktop/` to `desktop/`.
  - A6.5.4.3: `git diff HEAD PLAN.md` (project root) shows changes ONLY in the Branch Context row (line 19 area) and Hylla Self-Ingest row (line 25 area); DROP_3/DROP_4/DROP_5/DROP_6 historical rows (lines 40/41/49 and surrounding) and Notes bullets are byte-identical before and after. Historical rows retain `next/` correctly (they are historical truth); only the two forward-looking rows change.
  - A6.5.4.4: `rg "mage bootstrap" .github/workflows/ci.yml` — zero matches; `rg "mage checkLive" .github/workflows/ci.yml` — zero matches. CI no longer references undefined rebuild targets.
  - A6.5.4.5: `README.md` describes the post-collapse tree accurately: no mention of `next/` subdirectory structure.
  - A6.5.4.6: `.golangci.yml` and `.goreleaser.yml` confirmed to have no stale `next/`-prefixed path references (or updated if found).
  - A6.5.4.7: `git diff --stat HEAD` (or equivalent) for this droplet's commit shows zero `.go` files in the diff. Markdown/YAML/config only. Phase 6 L1-close `mage check` is the compilation gate.
- **Blocked by:** 6.5.3

---

## Notes

**CI YAML path-glob patterns (underfire — safe, flagged for follow-up):** `ci.yml`'s LLM-sensitive file detection patterns reference old-tree paths (`internal/core/config.go`, `internal/cli/...`, `internal/adapters/enrich/...`, etc.). Post-collapse these patterns will be stale — the rebuild uses different internal package paths and does not yet have LLM-sensitive code. This means the LLM-triggered live CI jobs (`llm-provider-live`, `llm-mcp-live`) will underfire rather than overfire (stale patterns miss real changes). This is the safer failure mode and does not block this drop. A follow-up drop (or the first drop that adds LLM-sensitive rebuild code) should update these patterns. Flagged in `REFINEMENTS.md` at drop close. Note: the `mage checkLive` invocations inside those jobs are removed in 6.5.4 (rebuild magefile has no `CheckLive` target); the jobs will need both pattern globs AND new mage targets when LLM-sensitive rebuild code lands.

**Rebuild artifact ref change:** After collapse, the rebuild IS the main tree on this branch. The Hylla Self-Ingest artifact ref for rebuild code (`github.com/evanmschultz/hylla-next@polyglot-foundation`) will need updating to `github.com/evanmschultz/hylla@polyglot-foundation` in CLAUDE.md and for any future ingest calls. This is captured in droplet 6.5.4's CLAUDE.md update scope.

**`cover.out` tracking decision:** `git ls-files next/cover.out` returns empty — file is untracked. Builder moves or removes it in 6.5.2 so `next/` is empty (A6.5.2.2). `cover.out` (rebuild magefile's coverage output) is already gitignored by the `*.out` wildcard at `.gitignore:12` — no explicit entry needed. The pre-existing `coverage.out` line 62 is likewise redundant with `*.out`; 6.5.2 removes both the `/hylla` dead entry and the `coverage.out` redundant entry as a clean tidying pass.

**`next/README.md` rewrite scope (6.5.4):** The content that explains WHY there was a `next/` subdirectory is now historical. The new README.md should describe the current tree shape (post-collapse rebuild at root, cascade workflow under `workflow/drops/`, spec at SPEC.md) — essentially a forward-facing project README. Keep it concise; the detailed project guide lives in CLAUDE.md.

**Droplet ordering is strictly sequential:** 6.5.1 → 6.5.2 → 6.5.3 → 6.5.4. No parallelization possible because each droplet's output is another's precondition. Root has no valid Go module between 6.5.1 close and 6.5.3 close — builder must not attempt `mage check` during 6.5.2.
