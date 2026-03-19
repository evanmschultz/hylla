# Test Fixture Repos (Setup + Workflow)

This document captures the fixture repo workflow for Hylla.

## Overview

- Fixture repos live in separate GitHub repositories.
- Local/CI tests clone them into `.test-fixtures/` (gitignored).
- A dedicated inspect graph can be built for UI inspection.
- `hylla-fixture-go` imports `hylla-fixture-go-2` to exercise cross-graph ID resolution.
- `hylla-fixture-go-2` is the canonical Go multi-module fixture source repo.

## Repository naming

- Go fixture repo: `hylla-fixture-go`
- Go cross-graph fixture repo: `hylla-fixture-go-2`
- Future language repos follow: `hylla-fixture-<lang>`

## Canonical Go fixture layout

`hylla-fixture-go-2` intentionally models one source repo with multiple Go
artifacts/modules:

- root module: `github.com/evanmschultz/hylla-fixture-go-2`
- nested module: `github.com/evanmschultz/hylla-fixture-go-2/codec`
- nested multi-segment module: `github.com/evanmschultz/hylla-fixture-go-2/x/clock`

`hylla-fixture-go` imports packages from all three modules so Hylla can verify:

- source-repo vs artifact/module identity,
- cross-repo dependency edges into multiple artifacts from one source repo,
- nested module discovery and ingest,
- multi-segment module path handling.

## Initial setup (one-time)

1) Create the GitHub repos (public): `hylla-fixture-go` and `hylla-fixture-go-2`.
2) Initialize it locally and push the fixture history.
3) Update `FIXTURE_GO_REPO` / `FIXTURE_GO2_REPO` in `Justfile` if the URLs change.

## Clone fixtures locally

```
just clone-test-repos
```

Fixtures are cloned into `.test-fixtures/` and will not affect the main repo's Git status.
The clone step also prefetches fixture dependencies for every discovered module
root so real third-party imports resolve without extra manual setup.

## Prefetch fixture dependencies

```
just fixture-deps hylla-fixture-go
just fixture-deps hylla-fixture-go-2
just fixture-deps-all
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
just fixture-test-all
just test-multimodule
```

`fixture-test` and `fixture-deps` are module-aware. They enumerate every
`go.mod` root in the fixture repo and run `go list` / `go test` from each
module root with `GOWORK=off`, so sibling-module correctness does not rely on a
single repo-root workspace invocation.

Use `just fixture-verify-layout` to fail fast when the canonical fixture module
layout changes but the Hylla harness/docs have not been updated.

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
- `just check` now explicitly runs `fixture-verify-layout`, `fixture-test-all`,
  and `test-multimodule` before the broader suite so GitHub Actions exercises
  the canonical multi-module Go fixture path.
- `just check-llm` runs the same deterministic fixture verification lane before
  the live MCP/LLM suite, so a fresh clone must satisfy the canonical fixture
  layout before any live provider work begins.
- Use `just inspect-graph` for UI inspection (it is separate from tests).
- Live LLM tests are opt-in: export the API key env vars referenced by your config, then run `just check-llm`.

## Future language parity

When Hylla adds fixture repos for other languages, they should follow the same
principle rather than copying Go module assumptions directly:

- Python fixtures should cover source repo vs distribution/package layout.
- JavaScript/TypeScript fixtures should cover workspace/monorepo package layout.
- Rust fixtures should cover workspace/crate layout.

Each language-specific fixture set should have:

- one canonical source repo that exercises that ecosystem's packaging model,
- explicit docs describing source vs artifact identity expectations,
- fixture recipes/tests that validate every artifact root directly instead of
  relying on a single repo-root invocation when the ecosystem does not work that
  way.
