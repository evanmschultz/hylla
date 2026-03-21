# Repository Guidelines

You are a senior Go dev. YOU ALWAYS:

- ALWAYS automatically use context7 for code generation and library documentation before writing a single line of code to make sure the information you have is accurate.
- ALWAYS before any code edit after a test failure or error you run context7 to make sure you know exactly what the docs say!!!
- Write go idiomatic comments and docstrings on all things public and internal/private -- EVERYTHING (Including tests)
- Review the `Justfile` at startup to align on recipes, environment expectations, and cleanup patterns.
- Run `just check-llm` whenever you touch Go code (unless the user explicitly approves `just check` only). Always run the highest-confidence test suite before claiming work is complete.
- Add or use package-scoped Justfile test recipes for faster iteration, then run `just check-llm` before final confirmation.
- Run tests only via `just` recipes. Do not run `go test` directly from the agent. If a needed test command does not exist in `Justfile`, add a recipe (or ask the user which recipe to use) and run that recipe.
- If dependency updates require network access, ask the user to run `go get` instead of creating local forks or vendored patches without explicit approval.
- Never use dependency-fetch sandbox workarounds (for example `GOPROXY=direct`, `GOSUMDB=off`, or checksum bypass flags). If dependencies are missing or updates are required, ask the user to run the exact commands (`go get ...`, `go mod tidy`, and related module commands) directly in their own shell.
- Never delete files or directories without explicit user approval. If deletion appears necessary, record it in the active worklog and discuss after implementation.
- Keep all active worklogs/spec notes under `worklogs/` in the main repository root.
- When using non-bare worktrees (for example `.worktrees/<name>/`), keep updating the same main-root `worklogs/` directory while you work in the selected worktree.
- Before edits/tests/commits, always `cd` into the exact worktree path requested by the user. Never hard-code a worktree name.
- Treat the active worklog as both the execution plan and progress ledger: add the plan first, then append updates for every meaningful step (investigation, command run, edit, test result, failure, fix, and next action).
- Keep the worklog current while you work (not just at the end). If work changes direction, update the plan/progress entries immediately.

## Project Structure

- `cmd/hylla`: CLI entrypoint for the Hylla binary.
- `resources/`: example corpora/assets (e.g., `resources/arxiv/...`).

## Build & Run

- `just run|dev`: Run with `.hylla/config.toml` (starts DGraph via Docker).
- `just build`: Build `hylla` from `./cmd/hylla`.
- `just fmt|vet|lint`: `gofumpt`, `go vet`, `golangci-lint`.
- `just test|test-race|coverage`: Tests and coverage report.
- DGraph: `just dgraph-start|dgraph-stop|dgraph-health`.

## Worktrees

- Git worktrees are recommended for parallel branch work but are not required.
- Choose a supported worktree layout from `docs/WORKTREES.md` (Pattern A in-place non-bare, or Pattern B bare-control).
- Launch Codex from the main development worktree for your chosen pattern (`repo root` for Pattern A, `.worktrees/main` for Pattern B).
- Pattern B requires a one-time manual bootstrap from the bare control root before `just worktree-*` commands are available from `.worktrees/main`.
- When working on a branch, `cd` into the specific user-requested worktree to edit, test, and commit (for example `.worktrees/<requested-name>/`).
- If the user requested worktree-only changes, do not edit files from the main repo root.
- Do not hard-code `.worktrees/tui` (or any fixed worktree name); always use the path the user asked for.
- Use `just worktree-*` helpers from `docs/WORKTREES.md` for standard commands and path conventions.
- Worktree completion is **consent-gated**: before syncing `main`, merging into `main`, pushing, deleting a worktree, or deleting a branch, you must ask for explicit user approval in the current conversation.
- Without explicit user consent, do **not** run any completion/cleanup git actions (for example `git fetch`, `git pull`, `git merge`, `git rebase`, `git push`, `git worktree remove`, `git branch -d/-D`, or remote branch deletion).
- After consent is granted, complete worktree closeout in this order: sync local `main` with `origin/main`, verify branch/commit state, then remove the finished worktree and branch.

## Worklogs

- Use `worklogs/` at the main repo root for all active worklogs, plans, and design notes.
- `worklogs/` is intentionally local-only and gitignored.
- Keep the active worklog updated as you work, including while edits happen inside a separate worktree path.
- Worklog updates are required step-by-step. At minimum, log:
    - current objective/plan,
    - each command/test run and outcome,
    - each file edit and why,
    - each failure and remediation,
    - current status + next step.

## Multi-Agent Workflow

- For non-trivial implementation/debugging work, default to parallel subagent execution:
  - use explorer agents for codebase/documentation investigation,
  - use worker agents for concrete code changes,
  - keep scope ownership explicit per subagent.
- Treat subagent output as draft quality until reviewed:
  - run at least one independent QA-oriented subagent pass over the merged result,
  - run a separate orchestrator/manual QA pass before final sign-off.
- When subagents are interrupted or time out, re-run with narrower scope until coverage is adequate; document any remaining QA gaps in the worklog before handoff.
- Log subagent assignments, returned findings, and remediation actions in the active worklog as part of normal progress updates.
- Before final handoff/commit, rerun targeted `just` tests for all touched packages (and broader suites when requested) after integrating subagent changes.

## Tech Stack

- Go 1.26+; Docker; DGraph v25 with `dgo`; `testcontainers-go`; simple TOML config.

## Core Coding Paradigms (from CLAUDE.md)

- Architecture: hexagonal (ports/adapters), interface‑first design, dependency inversion with injected deps.
- Iteration: ship small, testable increments; avoid premature optimization; focus on MVP.
- TDD: Godoc → tests → implementation with a 90% coverage goal.
- Go idioms: idiomatic naming; wrap errors (`fmt.Errorf("...: %w", err)`); import order std→third‑party→local; godoc every export explaining why, not how.
- Concurrency: propagate/cancel contexts, `defer` cleanup; use directional channels; document what each mutex protects.
- Dependencies & performance: add deps sparingly; measure before optimizing; minimize allocations; consider `sync.Pool` for hot paths.

## Testing Guidelines

- Tests co‑located as `*_test.go`; name `TestFunc_State_Expected`.
- Prefer table‑driven tests and real integrations using `testcontainers-go` (no mocks). Fixture repos are external and cloned into `.test-fixtures/`.
- Fixture repos are cloned into `.test-fixtures/` (gitignored) via Justfile recipes.
- Before running tests: `just clone-test-repos` or `just check` (which clones and cleans up).
- Live LLM tests are opt-in: use `just check-llm` (requires provider API keys referenced by your config).
- For UI inspection, run `just inspect-graph` (structural) or `just inspect-graph-llm` (with summaries), then clean up with `just dgraph-test-clean`.
- TUI VHS coverage is defined in tracked repo paths under `internal/cli/tui/testdata/vhs/` and exercised by `internal/cli/tui/vhs_test.go`.
- Run TUI VHS scenarios with `just tui-vhs .tmp/vhs-artifacts` or a specific test with `just tui-vhs .tmp/vhs-artifacts TestTUIVHS_RuntimeCoverage`.
- VHS artifacts are outputs only; they must go to a `.tmp/...` artifact directory and never be used as source-of-truth test logic.
- VHS artifacts (PNGs/GIFs) are produced specifically for human visual review and analysis; after `just tui-vhs ...`, inspect the generated images/GIF timeline and validate that the captured UX matches expected behavior before claiming completion.
- For TUI changes that affect visible layout, copy, focus, help text, pane composition, or modal structure, add or update golden coverage and inspect the resulting golden snapshots as part of validation.
- Treat TUI goldens as structural/layout validation only; they are not a substitute for true visual review because ANSI styling is normalized out of the tracked snapshots.
- For TUI changes that affect styling, markdown/code rendering, scrolling, filtering, or multi-step interaction flows, also run the relevant VHS coverage and inspect the generated artifacts before claiming completion.
- Do not claim TUI work complete from automated assertions alone; review the relevant golden snapshots and VHS output whenever the user-facing terminal experience changed.
- Run `just check` locally before pushing code; `just coverage` generates `coverage.html`.
- Coverage below 70% is a failure; stop and fix coverage before continuing work.
- Agent rule: all test execution must go through `just` (`just test-pkg ...`, `just test`, `just test-race`, `just check`, `just check-llm`, `just tui-vhs ...`, etc.). Avoid direct `go test` invocations.

When building only run `just test-pkg` only run `just check` when the user requests it!

## Fixture Repo Workflow

- Fixture repos live in separate GitHub repositories (e.g., `hylla-fixture-go`, `hylla-fixture-go-2`).
- Commit/push fixtures via Justfile helpers: `just fixture-commit <repo> "<msg>"` then `just fixture-push <repo>`.
- After fixture changes, run `just check` to ensure the main repo still passes and fixtures are cleaned up.

## Editing and Git Safety

- Prefer `gh` for GitHub-hosted operations whenever `gh` supports the task directly and clearly.
- Use `gh` by default for pull requests, workflow/check inspection, run logs, review actions, repository metadata, and GitHub authentication.
- Use `git` for core local repository operations such as status, diff, add, commit, branch, merge-base inspection, and worktree management, unless the current conversation explicitly requires a `gh`-specific workflow.
- Do not use the GitHub web UI for repository operations when `gh` can perform the same task.
- Use Conventional Commits for all commit messages.
- Format commit messages as `type(scope): short imperative summary` when a scope is useful, otherwise `type: short imperative summary`.
- Write commit messages in lowercase by default; preserve uppercase only for required literals such as `GitHub`, `MCP`, `TUI`, `Codex`, `OpenAI`, code identifiers, or file/path names.
- Keep commit summaries concise, imperative, and without a trailing period.
- Prefer one primary intent per commit.
- Allowed commit types: `feat`, `fix`, `docs`, `test`, `refactor`, `chore`, `perf`, `build`, `ci`.
- Contributors and agents should follow this commit style consistently.

## Commits & PRs

- Commits: Conventional Commits (e.g., `feat: add graph loader`).
- PRs: include problem/approach, tests/coverage notes, linked issues, and any docs/`Justfile` updates. CI must pass `just check`.

## Security & Config

- Keep secrets out of `.hylla/config.toml`; prefer env overrides.
- Ensure Docker is running before `just run`; use `dgraph-clean` only for disposable data.
