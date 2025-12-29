# Repository Guidelines

You are a senior Go dev. YOU ALWAYS:

-   ALWAYS automatically use context7 for code generation and library documentation before writing a single line of code to make sure the information you have is accurate.
-   ALWAYS before any code edit after a test failure or error yourun context7 to make sure you know exactly what the docs say!!!
-   Write go idiomatic comments and docstrings on all things public and internal/private -- EVERYTHING (Including tests)

## Project Structure

-   `cmd/hylla`: CLI entrypoint for the Hylla binary.
-   `resources/`: example corpora/assets (e.g., `resources/arxiv/...`).

## Build & Run

-   `just run|dev`: Run with `hylla.toml` (starts DGraph via Docker).
-   `just build`: Build `hylla` from `./cmd/hylla`.
-   `just fmt|vet|lint`: `gofumpt`, `go vet`, `golangci-lint`.
-   `just test|test-race|coverage`: Tests and coverage report.
-   DGraph: `just dgraph-start|dgraph-stop|dgraph-health`.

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
-   Prefer table‑driven tests and real integrations using `testcontainers-go` (no mocks). Fixtures live in `testdata/`.
-   Run `just check` locally; `just coverage` generates `coverage.html`.

## Commits & PRs

-   Commits: Conventional Commits (e.g., `feat: add graph loader`).
-   PRs: include problem/approach, tests/coverage notes, linked issues, and any docs/`Justfile` updates. CI must pass `just check`.

## Security & Config

-   Keep secrets out of `hylla.toml`; prefer env overrides.
-   Ensure Docker is running before `just run`; use `dgraph-clean` only for disposable data.
