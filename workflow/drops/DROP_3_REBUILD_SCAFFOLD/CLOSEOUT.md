# DROP_3 — Closeout

- **Closed:** 2026-05-12
- **Final commit:** `docs(drop-3): closeout, advance plan` (this commit)
- **CI run:** N/A — branch's `.github/workflows/ci.yml` runs the old-tree magefile at worktree root, not the rebuild's `next/` magefile. Watching it tests reference-state, not rebuild correctness. Release-flow cutover drop (future) will repoint CI to `next/`.

Hylla currently runs **lean closeout** (single orch, only two aggregations: refinements + Hylla feedback). Ledger and wiki rollups are deferred.

**Failures retention.** Every QA round, every builder round, every plan revision stays in tree. Nothing `git rm`-d.

## What the drop produced

- **`next/` rebuild scaffolding** — separate Go module rooted at `github.com/evanmschultz/hylla-next`. Four files:
  - `next/go.mod` — module declaration, `go 1.26.1`, zero `require` block (stdlib-only).
  - `next/magefile.go` — four mage targets (`Build` / `Check` / `CheckPkg` / `Fix`), `var Default = Check`, per-package coverage gate with `*_test.go`-presence carve-out, R2-hardened `CheckPkg` path guard (`filepath.IsLocal`), R2-hardened coverage-gate zero-rows check.
  - `next/cmd/hylla/main.go` — help stub printing byte-exact `hylla CLI\n` for any invocation.
  - `next/internal/core/artifact_ref.go` + `_test.go` — `ArtifactRef` (2-field foundation key per SPEC §3.1.1), `Version` separate struct (per SKETCH §5.1 R3 pre-lock + SPEC §3.1.2 `version_*` schema invariant + SPEC §3.1.13 forward-only ingest), `OpenVersionEnd = int64(^uint64(0) >> 1)` sentinel, `String()` method with empty-branch elision. Table-driven tests at 100% coverage.
- **Worktree-root scaffolding** — `.audit-allow.txt` (audit sentinel allow-list, per R3 M14/M15), `.gitignore` updated for `next/bin/` build artifact.
- **Drop dir** — SKETCH (draft 3 after R2 reconciliation + R3 polish); PLAN (R2 tightened per plan-QA findings); two sketch-QA rounds (R1+R2 proof + falsification); one plan-QA round (R1 proof + falsification); two build-QA rounds on droplet 3.1 (R1 + R2 fixing C30 path-escape + C31 placeholder-test bypass); one build-QA round on droplet 3.2 (R1 clean, zero counterexamples).

## How the drop went

Workflow shakedown success: full Phase 1-7 cycle exercised on the rebuild branch. Two droplets, both QA-green:

- **3.1 — module bootstrap** — R1 proof `pass`, falsification `pass-with-mitigations` (C30 + C31). R2 builder landed both fixes (~40 LOC magefile patch). R2 proof + falsification both `pass`; one new low-severity finding **C36** (coverage-gate zero-rows error message misleads for legitimate constants-only packages) accepted-deferred per dev decision.
- **3.2 — `ArtifactRef` + `Version`** — R1 builder used TDD-RED-GREEN, 100% coverage, every acceptance bullet (3.2.A1 / A1b / A2 / A3 / A4 / A5 / A6 / A7 / A8) satisfied. R1 build-QA: proof `pass`, falsification `pass-no-counterexamples` (16 attacks refuted). No R2 needed.

Phase 6 verify: `mage check` from `next/` exit 0; `internal/core` 100% coverage; testless-carve-out on `cmd/hylla` honored; tree shape sentinel (4 `.go` files) holds; goreleaser deferral sentinel clean.

## Hylla Feedback Aggregation

Minimal this drop — the rebuild's `next/` code is uncommitted-to-Hylla (parallel module, not the ingested old-tree artifact), and most QA work was source-level Read against committed files in this worktree. Hylla MCP was used sparingly but consistently surfaced relevant results when queried.

- **Positive data point — `OpenVersionEnd` keyword lookup worked first-try.** `hylla_search_keyword(query="OpenVersionEnd", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content"])` returned the old-tree const + its docstring on rank 1. By-exact-symbol-name lookups have been a documented weak axis in prior drops (DROP_2 HYLLA_FEEDBACK.md entries 1/4/6); this round it worked cleanly. Worth tracking whether this is the workflow's better query discipline (concept-shaped queries + narrow fields per `CLAUDE.md` § Hylla Query Hygiene) or improved Hylla ranking.
- **No new misses.** Zero `## Hylla Feedback` fallback notes in any builder/QA worklog this drop.

## Refinements

Two findings worth revisiting, neither blocking DROP_3:

- **C36 — Coverage-gate zero-rows error message misleads for legitimate constants-only / types-only packages.** A package whose production code generates zero coverage statements (e.g. `package codes` with only `const OK = 1`) plus a real `*_test.go` with `TestX` functions trips the new R2 zero-rows check at `next/magefile.go:268-289` with `"no test functions ran (placeholder-test? excluded by build tag?)"` — factually wrong: tests DID run; the package just has no statements to instrument. No current trigger in DROP_3 (`internal/core` has multiple statements; gate behaves correctly). Mitigation options for a future magefile-hardening drop: (a) refine error message to distinguish "zero coverage rows = no test functions ran" from "zero coverage rows = no statements to instrument"; (b) replace coverage-rows heuristic with AST-grep for `func TestX(` in `packagesWithTests()` — the original C31 option (b) deferred from droplet 3.1 R2.
- **Audit allow-list pattern adopted.** `.audit-allow.txt` at worktree root with initial entries (GoReleaser v2, golangci-lint v2, Dgraph v25, Bubble Tea v2.x, dgraph/standalone:v25, tree-sitter v0.20/v0.21). Replaces the per-drop-dir allow-list approach that sketch-QA R2 falsification (C8/C14/C15) rejected. Future drops' sentinel greps over rebuild content read this file; orchestrator appends entries when a new third-party version reference crops up. Worth a process note in WORKFLOW.md or CLAUDE.md when the next hygiene drop lands — for now, the SKETCH §8.4 reference is the canonical pointer.

## Hylla Self-Reingest

- **Triggered:** Skipped this drop. Rationale: DROP_3 commits live on `polyglot-foundation`, not `main` — so reingesting `github.com/evanmschultz/hylla@main` does NOT pick up DROP_3 content. The rebuild artifact would be `github.com/evanmschultz/hylla-next@polyglot-foundation` ingested from `next/` via `source_dir` + `artifact_id` override, but `next/` is small enough (4 `.go` files, ~340 LOC total) that semantic search adds little value over direct `Read` for the foreseeable next several drops. A clean reingest pattern for the rebuild branch lands when there's a CI integration or release branching that warrants it.
- **Mode:** N/A
- **Source:** N/A
- **Result:** N/A — deferred per orch+dev decision 2026-05-12.

When the rebuild branch's reingest pattern matures, the invocation hint is in worktree `CLAUDE.md` § "Hylla Self-Ingest Baseline" (the `hylla_ingest(source_url=..., source_dir="next", artifact_id="github.com/evanmschultz/hylla-next", ...)` form).
