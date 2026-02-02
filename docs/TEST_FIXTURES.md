# Test Fixture Repos (Setup + Workflow)

This document captures the fixture repo workflow for Hylla.

## Overview

- Fixture repos live in separate GitHub repositories.
- Local/CI tests clone them into `.test-fixtures/` (gitignored).
- A dedicated inspect graph can be built for UI inspection.
- `hylla-fixture-go` imports `hylla-fixture-go-2` to exercise cross-graph ID resolution.

## Repository naming

- Go fixture repo: `hylla-fixture-go`
- Go cross-graph fixture repo: `hylla-fixture-go-2`
- Future language repos follow: `hylla-fixture-<lang>`

## Initial setup (one-time)

1) Create the GitHub repos (public): `hylla-fixture-go` and `hylla-fixture-go-2`.
2) Initialize it locally and push the fixture history.
3) Update `FIXTURE_GO_REPO` / `FIXTURE_GO2_REPO` in `Justfile` if the URLs change.

## Clone fixtures locally

```
just clone-test-repos
```

Fixtures are cloned into `.test-fixtures/` and will not affect the main repo's Git status.
The clone step also prefetches fixture dependencies with `go list -test ./...`
so real third-party imports resolve without extra manual setup.

## Prefetch fixture dependencies

```
just fixture-deps hylla-fixture-go
just fixture-deps hylla-fixture-go-2
```

Use this after updating fixture dependencies.

## Update fixture content

```
just fixture-commit hylla-fixture-go "feat: add rename case"
just fixture-push hylla-fixture-go
just fixture-commit hylla-fixture-go-2 "feat: add ping fixture"
just fixture-push hylla-fixture-go-2
```

## Run fixture tests

```
just fixture-test hylla-fixture-go
just fixture-test hylla-fixture-go-2
```

## Refresh fixtures

```
just refresh-test-repos
```

## Inspect a clean graph

Build a single, clean graph for UI inspection:

```
just inspect-graph
```

This runs an enriched ingest (summaries + embeddings) against the primary
fixture repo and leaves the test Dgraph container running for Ratel inspection.
It requires the provider API keys referenced by your config to be exported.

To override the summary provider (uses provider_ref from config by default):

```
just inspect-graph-llm summary_provider=openrouter
```

## Cleanup

```
just dgraph-test-clean
just remove-test-repos
```

## Notes

- Use `just check` in CI and normal development. It clones fixtures and cleans up.
- Use `just inspect-graph` for UI inspection (it is separate from tests).
- Live LLM tests are opt-in: export the API key env vars referenced by your config, then run `just check-llm`.
