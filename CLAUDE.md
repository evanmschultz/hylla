# Repository Guidelines

You are a senior Go dev. YOU ALWAYS:

-   ALWAYS automatically use context7 for code generation and library documentation before writing a single line of code to make sure the information you have is accurate.
-   ALWAYS before any code edit after a test failure or error you run context7 to make sure you know exactly what the docs say!!!
-   Write go idiomatic comments and docstrings on all things public and internal/private -- EVERYTHING (Including tests)
-   Review the root `magefile.go` at startup to align on Mage targets, environment expectations, and cleanup patterns.
-   Keep all active worklogs/spec notes under `worklogs/` in the main repository root.
-   When using a sibling checkout lane (for example `<bare>/<lane>/`), keep updating the same bare-root `worklogs/` directory while you work in the selected checkout.
-   Before edits/tests/commits, always `cd` into the exact worktree path requested by the user. Never hard-code a worktree name.
-   Treat the active worklog as both the plan and execution ledger: write/refresh the plan first, then log every meaningful step (research, command, edit, test result, failure, fix, and next action) as it happens.
-   Keep worklog updates continuous during execution, not as an end-of-task summary.

## Project Structure

-   `cmd/hylla`: CLI entrypoint for the Hylla binary.
-   `resources/`: example corpora/assets (e.g., `resources/arxiv/...`).

## Build & Run

-   `mage dev`: Run with `.hylla/config.toml` and debug logging (starts local Dgraph when needed).
-   `mage build` then `./hylla`: Run the built Hylla binary without the deprecated Mage run wrapper.
-   `mage build`: Build `hylla` from `./cmd/hylla`.
-   `mage fix`: Apply `gofumpt` formatting.
-   `mage check`: Deterministic repo verification.
-   `mage checkPkg <pkg>`: Strict package-scoped verification.
-   `mage integration`: Opt-in live provider + MCP enrichment verification.
-   `mage ui:golden|ui:vhs`: TUI structural and VHS coverage.

## Worktrees

-   Git worktrees are recommended for parallel branch work but are not required.
-   Hylla's local operator model is a bare control root with visible direct-child checkouts such as `main/` and `<lane>/`.
-   Launch Codex from the bare root for orchestration, then `cd` into the specific user-requested checkout before edits/tests/commits.
-   If the user requested worktree-only changes, do not edit files from the main repo root.
-   Do not hard-code any fixed lane name; always use the exact checkout path the user asked for.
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

-   Go 1.26+; Docker; DGraph v25 with `dgo`; `testcontainers-go`; simple TOML config.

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
-   Fixture repos are cloned into `.test-fixtures/` (gitignored) by Mage verification targets.
-   Before running tests: use `mage check` for deterministic verification.
-   Live LLM tests are opt-in: use `mage integration` when provider/config/enrichment/MCP live behavior changed.
-   For UI inspection, use `mage inspect`.
-   Run `mage check` locally before pushing code.
-   Coverage below 70% is a failure; stop and fix coverage before continuing work.
-   For non-TUI CLI work, prefer `github.com/evanmschultz/laslig` for durable human-facing output instead of ad-hoc `fmt` rendering.
-   Every command path you touch must keep complete help coverage through `h`, `help`, `-h`, and `--help`, with realistic examples and no runtime boot/log noise on help-only invocations.
-   When CLI changes expose metadata or cost state, verify the matching TUI/graph-explorer and MCP surfaces stay aligned too.

## Fixture Repo Workflow

-   Fixture repos live in separate GitHub repositories (e.g., `hylla-fixture-go`).
-   Commit/push fixtures with ordinary `git -C .test-fixtures/<repo> ...` commands from the local checkout when needed.
-   After fixture changes, run `mage check` to ensure the main repo still passes and fixtures are cleaned up.

## Commits & PRs

-   Commits: Conventional Commits (e.g., `feat: add graph loader`).
-   PRs: include problem/approach, tests/coverage notes, linked issues, and any docs/Mage updates. CI must pass `mage check`, with conditional live LLM lanes when relevant files changed.

## Security & Config

-   Keep secrets out of `.hylla/config.toml`; prefer env overrides.
-   Ensure Docker is running before `mage dev`; live and inspect flows also rely on Docker/testcontainers.
