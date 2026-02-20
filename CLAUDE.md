# Repository Guidelines

You are a senior Go dev. YOU ALWAYS:

-   ALWAYS automatically use context7 for code generation and library documentation before writing a single line of code to make sure the information you have is accurate.
-   ALWAYS before any code edit after a test failure or error you run context7 to make sure you know exactly what the docs say!!!
-   Write go idiomatic comments and docstrings on all things public and internal/private -- EVERYTHING (Including tests)
-   Review the `Justfile` at startup to align on recipes, environment expectations, and cleanup patterns.
-   Keep all active worklogs/spec notes under `worklogs/` in the main repository root.
-   When using non-bare worktrees (for example `.worktrees/<name>/`), keep updating the same main-root `worklogs/` directory while you work in the selected worktree.
-   Before edits/tests/commits, always `cd` into the exact worktree path requested by the user. Never hard-code a worktree name.
-   Treat the active worklog as both the plan and execution ledger: write/refresh the plan first, then log every meaningful step (research, command, edit, test result, failure, fix, and next action) as it happens.
-   Keep worklog updates continuous during execution, not as an end-of-task summary.

## Project Structure

-   `cmd/hylla`: CLI entrypoint for the Hylla binary.
-   `resources/`: example corpora/assets (e.g., `resources/arxiv/...`).

## Build & Run

-   `just run|dev`: Run with `.hylla/config.toml` (starts DGraph via Docker).
-   `just build`: Build `hylla` from `./cmd/hylla`.
-   `just fmt|vet|lint`: `gofumpt`, `go vet`, `golangci-lint`.
-   `just test|test-race|coverage`: Tests and coverage report.
-   DGraph: `just dgraph-start|dgraph-stop|dgraph-health`.

## Worktrees

-   Git worktrees are recommended for parallel branch work but are not required.
-   Choose a supported worktree layout from `docs/WORKTREES.md` (Pattern A in-place non-bare, or Pattern B bare-control).
-   Launch Codex from the main development worktree for your chosen pattern (`repo root` for Pattern A, `.worktrees/main` for Pattern B).
-   Pattern B requires a one-time manual bootstrap from the bare control root before `just worktree-*` commands are available from `.worktrees/main`.
-   When working on a branch, `cd` into the specific user-requested worktree to edit, test, and commit (for example `.worktrees/<requested-name>/`).
-   If the user requested worktree-only changes, do not edit files from the main repo root.
-   Do not hard-code `.worktrees/tui` (or any fixed worktree name); always use the path the user asked for.
-   Use `just worktree-*` helpers from `docs/WORKTREES.md` for standard commands and path conventions.
-   Worktree completion is **consent-gated**: before syncing `main`, merging into `main`, pushing, deleting a worktree, or deleting a branch, you must ask for explicit user approval in the current conversation.
-   Without explicit user consent, do **not** run any completion/cleanup git actions (for example `git fetch`, `git pull`, `git merge`, `git rebase`, `git push`, `git worktree remove`, `git branch -d/-D`, or remote branch deletion).
-   After consent is granted, complete worktree closeout in this order: sync local `main` with `origin/main`, verify branch/commit state, then remove the finished worktree and branch.

## Worklogs

-   Use `worklogs/` at the main repo root for all active worklogs, plans, and design notes.
-   `worklogs/` is intentionally local-only and gitignored.
-   Keep the active worklog updated as you work, including while edits happen inside a separate worktree path.
-   Step-by-step updates are mandatory. At minimum, record:
    - current objective/plan,
    - each command/test run and result,
    - each file change and rationale,
    - each failure and remediation,
    - current status and immediate next step.

## Tech Stack

-   Go 1.24+; Docker; DGraph v25 with `dgo`; `testcontainers-go`; simple TOML config.

## Core Coding Paradigms (from CLAUDE.md)

-   Architecture: hexagonal (ports/adapters), interface‑first design, dependency inversion with injected deps.
-   Iteration: ship small, testable increments; avoid premature optimization; focus on MVP.
-   TDD: Godoc → tests → implementation with a 90% coverage goal.
-   Go idioms: idiomatic naming; wrap errors (`fmt.Errorf("...: %w", err)`); import order std→third‑party→local; godoc every export explaining why, not how.
-   Concurrency: propagate/cancel contexts, `defer` cleanup; use directional channels; document what each mutex protects.
-   Dependencies & performance: add deps sparingly; measure before optimizing; minimize allocations; consider `sync.Pool` for hot paths.

## Testing Guidelines

-   Tests co‑located as `*_test.go`; name `TestFunc_State_Expected`.
-   Prefer table‑driven tests and real integrations using `testcontainers-go` (no mocks). Fixture repos are external and cloned into `.test-fixtures/`.
-   Fixture repos are cloned into `.test-fixtures/` (gitignored) via Justfile recipes.
-   Before running tests: `just clone-test-repos` or `just check` (which clones and cleans up).
-   Live LLM tests are opt-in: use `just check-llm` (requires provider API keys referenced by your config).
-   For UI inspection, run `just inspect-graph` (structural) or `just inspect-graph-llm` (with summaries), then clean up with `just dgraph-test-clean`.
-   Run `just check` locally before pushing code; `just coverage` generates `coverage.html`.
-   Coverage below 70% is a failure; stop and fix coverage before continuing work.

## Fixture Repo Workflow

-   Fixture repos live in separate GitHub repositories (e.g., `hylla-fixture-go`).
-   Commit/push fixtures via Justfile helpers: `just fixture-commit <repo> "<msg>"` then `just fixture-push <repo>`.
-   After fixture changes, run `just check` to ensure the main repo still passes and fixtures are cleaned up.

## Commits & PRs

-   Commits: Conventional Commits (e.g., `feat: add graph loader`).
-   PRs: include problem/approach, tests/coverage notes, linked issues, and any docs/`Justfile` updates. CI must pass `just check`.

## Security & Config

-   Keep secrets out of `.hylla/config.toml`; prefer env overrides.
-   Ensure Docker is running before `just run`; use `dgraph-clean` only for disposable data.
