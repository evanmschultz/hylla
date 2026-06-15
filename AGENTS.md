# Repository Guidelines

You are a senior Go dev. YOU ALWAYS:

- ALWAYS automatically use context7 for code generation and library documentation before writing a single line of code to make sure the information you have is accurate.
- ALWAYS before any code edit after a test failure or error you run context7 to make sure you know exactly what the docs say!!!
- Write go idiomatic comments and docstrings on all things public and internal/private -- EVERYTHING (Including tests)
- Review the root `magefile.go` at startup to align on Mage targets, environment expectations, and cleanup patterns.
- For code understanding, follow this hierarchy: (1) graphify MCP (`mcp__graphify__*`) for committed code structure/relationships/concepts; (2) `git diff` + `Read` + `LSP` for uncommitted or changed-since-graphify code; (3) Context7 + `go doc` + `LSP` for external/library/language semantics.
- Hylla MCP is the PRODUCT being built — never a code-understanding source for the agents.
- Tracked automation uses Mage with a deliberately small public command surface rooted in `magefile.go`.
- Do not reintroduce `Justfile`; add or adjust Mage targets in `magefile.go` instead.
- Use `github.com/evanmschultz/laslig` for non-TUI CLI and task-runner output where structured human output helps; keep Bubble Tea/Lip Gloss concerns separate from `laslig`.
- Reach for code understanding in order: graphify MCP (`mcp__graphify__*`) for committed code, then `git diff` + `Read` + `LSP` for uncommitted/changed code, then Context7 + `go doc` + `LSP` for external/library semantics. Hylla MCP is the PRODUCT being built — never a code-understanding source.
- Run `mage check` for deterministic verification by default.
- Run `mage integration` when the change touches provider/config resolution, enrichment, embeddings, `llm-config`, or MCP live-enrichment behavior, or when the user explicitly asks for live coverage.
- Use `mage checkPkg <pkg>` for strict package-scoped verification when you need a narrower loop; it is still a verification target, not a fast raw `go test` shortcut.
- Run tests only via Mage targets. Do not run `go test` directly from the agent. If a needed test command does not exist in Mage, add one there instead of extending ad-hoc shell commands.
- If dependency updates require network access, ask the user to run `go get` instead of creating local forks or vendored patches without explicit approval.
- Never use dependency-fetch sandbox workarounds (for example `GOPROXY=direct`, `GOSUMDB=off`, or checksum bypass flags). If dependencies are missing or updates are required, ask the user to run the exact commands (`go get ...`, `go mod tidy`, and related module commands) directly in their own shell.
- Never delete files or directories without explicit user approval. If deletion appears necessary, record it in the active worklog and discuss after implementation.
- Before edits/tests/commits, always `cd` into the exact checkout path requested by the user. Never hard-code a lane name.

## Project Structure

- `cmd/hylla`: CLI entrypoint for the Hylla binary.
- `resources/`: example corpora/assets (e.g., `resources/arxiv/...`).

## Build & Run

- `mage dev`: Run with `.hylla/config.toml` and debug logging (starts local Dgraph when needed).
- `mage build` then `./hylla`: Run the built Hylla binary without the deprecated Mage run wrapper.
- `./hylla dgraph list`: List local Docker-backed Dgraph instances.
- `./hylla dgraph start --name <instance> --grpc-port <port> --http-port <port>`: Start or create one named local Dgraph instance.
- `./hylla dgraph stop --name <instance>`: Stop one named local Dgraph instance while preserving its volume.
- `./hylla dgraph destroy --name <instance>`: Remove one named local Dgraph instance and its volume.
- `./hylla dgraph logs --name <instance>`: Stream Docker logs for one named local Dgraph instance.
- `mage dgraph:clean`: Remove the checkout-local default Dgraph container and volume without recreating them.
- `mage dgraph:list|help`: Contributor-local discovery/help for the checkout-local Dgraph model.
- `mage build`: Build `hylla` from `./cmd/hylla`.
- `mage fix`: Apply `gofumpt` formatting.
- `mage check`: Deterministic repo verification.
- `mage checkPkg <pkg>`: Strict package-scoped verification with formatting checks, vet, lint, race, and coverage.
- `mage integration`: Live provider + MCP enrichment verification (opt-in and path-sensitive in CI).
- `mage inspect`: Run one local inspect pass against the primary fixture repo.
- `mage ui:golden|ui:vhs`: TUI structural and VHS coverage.

## Automation And CLI Output Direction

- tracked automation lives in the root `magefile.go`
- keep the public task surface small and obvious; prefer a few clear entrypoints over many overlapping commands
- for non-TUI CLI and task-runner output, prefer `github.com/evanmschultz/laslig`
- for non-TUI product CLI output, default to `github.com/evanmschultz/laslig` for final summaries, metadata tables, run-history views, and other durable human-facing rendering
- local Dgraph lifecycle is a product CLI concern first; prefer `./hylla dgraph ...` for start/stop/destroy/logs/list and keep Mage Dgraph helpers limited to checkout-local contributor convenience
- keep interactive TUI rendering on the existing Bubble Tea/Lip Gloss path unless the work is explicitly about replacing a non-interactive output surface
- deterministic verification belongs in `mage check`; live provider/enrichment coverage belongs in `mage integration`
- package-scoped verification belongs in `mage checkPkg <pkg>`; do not treat it like a raw unit-test shortcut
- every command and subcommand must keep complete Fang/Cobra help coverage:
  - write meaningful `Long` descriptions and realistic `Example` blocks,
  - keep usage/error guidance readable in both styled and plain terminals,
  - and verify `h`, `help`, `-h`, and `--help` for every affected command path
- when adding new artifact/run/history CLI or MCP surfaces, make sure final verification also checks:
  - graph explorer metadata rendering for the surfaced cost/history fields,
  - compact TUI log visibility for the same run-level cost data when applicable,
  - and the corresponding MCP tool/docs coverage

## Tech Stack

- Go 1.26+; Docker; DGraph v25.3.5 with `dgo`; `testcontainers-go`; simple TOML config.

## Product Architecture Constraints

- **Hylla is a deterministic PROVIDER, not an agent harness.** Its MCP debriefs return a graph-group + findings + `suggested_next` + UNKNOWNS — never a verdict or a decision. The agent-harness layer (skills, planning, judgement) lives outside Hylla.
- **The graph-pull MCP primitive is a `debrief` (plural `debriefs`).** The word `skill` is reserved for the agent-harness layer and must not name a Hylla pull primitive. This is a STAGED rename (internal pkg → MCP wire names `hylla_skill_*` → `hylla_debrief_*` → config path → SPEC/docs). The internal `Recipe` / `RecipeClass` type names are UNCHANGED.
- **`bage` parses 20 grammars + a text fallback — NOT 21 languages.** PHP, Swift, and Kotlin are absent. Config and vulnerability surfaces yield ZERO structured nodes (they are not grammar-parsed). Known bugs: CSS false-positive and TS arrow-const extraction.
- **Q1 — cross-domain concept groups link DISPARATE sources via LLM-judged analogy, not slug-match** (embeddings are a later refinement).
- **Q2 — concept identity is ONE global physical concept node per slug at corpus scope** (supersedes SPEC sec 4.10 / 1.1.18).

## Core Coding Paradigms (from CLAUDE.md)

- Architecture: hexagonal (ports/adapters), interface‑first design, dependency inversion with injected deps.
- Iteration: ship small, testable increments; avoid premature optimization; focus on MVP.
- TDD: Godoc → tests → implementation with a 90% coverage goal.
- Go idioms: idiomatic naming; wrap errors (`fmt.Errorf("...: %w", err)`); import order std→third‑party→local; godoc every export explaining why, not how.
- Concurrency: propagate/cancel contexts, `defer` cleanup; use directional channels; document what each mutex protects.
- Dependencies & performance: add deps sparingly; measure before optimizing; minimize allocations; consider `sync.Pool` for hot paths.

## Testing Guidelines

- Tests co‑located as `*_test.go`; name `TestFunc_State_Expected`.
- Prefer table‑driven tests and real integrations: `testcontainers-go` (real DGraph v25.3.5), real `bage`, and real-data fixtures. NO in-memory mock/fake test doubles — a fake is permitted ONLY as a real-data provider (it serves real data, never simulates behavior). The LLM seam = Ollama + Haiku opt-in (`mage integration`), never a fake model. Fixture repos are external and cloned into `.test-fixtures/`.
- Fixture repos are cloned into `.test-fixtures/` (gitignored) by Mage verification targets.
- Before running broad verification, use `mage check`. It clones fixtures, verifies their layout, runs fixture repo tests, runs repo verification, and cleans up unless retention env vars are set.
- Live LLM tests are opt-in: use `mage integration` with provider API keys referenced by your config.
- In CI, hosted live LLM jobs should run only when the relevant provider/enrichment/MCP path set changed; deterministic `mage check` remains the always-on gate.
- For UI inspection, use `mage inspect` for one local ingest pass against the primary fixture repo.
- TUI VHS coverage is defined in tracked repo paths under `internal/cli/tui/testdata/vhs/` and exercised by `internal/cli/tui/vhs_test.go`.
- Run TUI VHS scenarios with `mage ui:vhs` and override `HYLLA_TUI_VHS_ARTIFACT_DIR` / `HYLLA_TUI_VHS_RUN` when needed.
- VHS artifacts are outputs only; they must go to a `.tmp/...` artifact directory and never be used as source-of-truth test logic.
- VHS artifacts (PNGs/GIFs) are produced specifically for human visual review and analysis; after `mage ui:vhs`, inspect the generated images/GIF timeline and validate that the captured UX matches expected behavior before claiming completion.
- For TUI changes that affect visible layout, copy, focus, help text, pane composition, or modal structure, add or update golden coverage and inspect the resulting golden snapshots as part of validation.
- For any TUI edit that changes explorer panes, list rendering, borders, viewport sizing, pane headers, or other visible terminal layout, add or update the relevant golden coverage before claiming the work is complete.
- Treat TUI goldens as structural/layout validation only; they are not a substitute for true visual review because ANSI styling is normalized out of the tracked snapshots.
- For TUI changes that affect styling, markdown/code rendering, scrolling, filtering, or multi-step interaction flows, also run the relevant VHS coverage and inspect the generated artifacts before claiming completion.
- Do not claim TUI work complete from automated assertions alone; review the relevant golden snapshots and VHS output whenever the user-facing terminal experience changed.
- Run `mage check` locally before pushing code.
- Coverage below 70% is a failure; stop and fix coverage before continuing work.
- Agent rule: all test execution must go through Mage targets (`mage check`, `mage checkPkg`, `mage integration`, `mage ui:vhs`, `mage ui:golden`, etc.). Avoid direct `go test` invocations.

When narrowing a loop, prefer `mage checkPkg <pkg>`. Only run broader repo verification when the user asks for it or the task needs it.

## Fixture Repo Workflow

- Fixture repos live in separate GitHub repositories (e.g., `hylla-fixture-go`, `hylla-fixture-go-2`).
- Commit/push fixtures with ordinary `git -C .test-fixtures/<repo> ...` commands from the local checkout when needed.
- After fixture changes, run `mage check` to ensure the main repo still passes and fixtures are cleaned up.

## Editing and Git Safety

- Prefer `gh` for GitHub-hosted operations whenever `gh` supports the task directly and clearly.
- Use `gh` by default for pull requests, workflow/check inspection, run logs, review actions, repository metadata, and GitHub authentication.
- Use `git` for core local repository operations such as status, diff, add, commit, branch, merge-base inspection, and checkout management, unless the current conversation explicitly requires a `gh`-specific workflow.
- Do not use the GitHub web UI for repository operations when `gh` can perform the same task.
- Use Conventional Commits for all commit messages.
- Format commit messages as `type(scope): short imperative summary` when a scope is useful, otherwise `type: short imperative summary`.
- Write commit messages in lowercase by default; preserve uppercase only for required literals such as `GitHub`, `MCP`, `TUI`, `Codex`, `OpenAI`, code identifiers, or file/path names.
- Keep commit summaries concise, imperative, and without a trailing period.
- Prefer one primary intent per commit.
- Allowed commit types: `feat`, `fix`, `docs`, `test`, `refactor`, `chore`, `perf`, `build`, `ci`.
- Contributors and agents should follow this commit style consistently.

## Dependency Update Policy

- Check direct dependencies in `go.mod` regularly and raise likely useful update batches proactively.
- Only initiate dependency updates from direct dependencies declared in `go.mod`.
- Do not manually bump indirect dependencies just because `go list -m -u all` reports newer versions; let indirects move only as a consequence of direct dependency updates or an explicit bug/security reason.
- For Docker-backed Dgraph specifically, also check official upstream release signals regularly. Prefer the newest stable upstream Dgraph release instead of lingering on older pinned test images, but treat that upgrade as a deliberate final verification step rather than an incidental mid-slice change.
- When a slice already touched Dgraph-backed storage, schema, or integration behavior, defer the Dgraph image/version bump to the end of the slice, then run full-repo Mage verification (`mage check`, and broader verification the slice requires) before sign-off.
- `charm.land/fantasy` has been DROPPED (2026-06-15). The LLM seam is now Hylla-owned `ports.ChatModel`/`ports.Embedder`: an MCP-sampling adapter (token-free path) + a stdlib OpenAI-compatible client (`internal/adapters/llm/openaicompat`) for the API-key/Ollama path. Do NOT re-introduce fantasy or any heavyweight LLM SDK; any OpenAI-compatible endpoint is reached via the stdlib client by base-URL+key+model.

## Commits & PRs

- Commits: Conventional Commits (e.g., `feat: add graph loader`).
- PRs: include problem/approach, tests/coverage notes, linked issues, and any docs/Mage updates. CI must pass `mage check`, with conditional live LLM lanes when relevant files changed.

## Security & Config

- Keep secrets out of `.hylla/config.toml`; prefer env overrides.
- Ensure Docker is running before `mage dev`; live and inspect flows also rely on Docker/testcontainers.
