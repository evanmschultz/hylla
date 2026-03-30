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
2) Initialize them locally and push the fixture history.
3) Update the fixture repo constants in `magefiles/magefile.go` if the URLs change.

## Hydrate fixtures locally

```
mage check
mage checkPkg ./internal/core
```

Mage-backed inspection and verification hydrate `.test-fixtures/`
automatically and keep those clones out of the main repo's Git status. The same
setup also prefetches fixture dependencies for every discovered module root so
real third-party imports resolve without extra manual setup.

## Prefetch fixture dependencies

There is no separate public fixture-prefetch target anymore. `mage check`,
`mage checkPkg`, and `mage inspect` prefetch fixture dependencies as part of
their normal setup.

## Update fixture content

```
git -C .test-fixtures/hylla-fixture-go commit -am "feat: add rename case"
git -C .test-fixtures/hylla-fixture-go push
git -C .test-fixtures/hylla-fixture-go-2 commit -am "feat: add ping fixture"
git -C .test-fixtures/hylla-fixture-go-2 push
```

## Run fixture tests

```
mage check
mage checkPkg ./internal/ingest/structural
```

Mage fixture setup is module-aware. It enumerates every `go.mod` root in the
fixture repo and runs dependency/test work from each module root with
`GOWORK=off`, so sibling-module correctness does not rely on a single repo-root
workspace invocation.

`mage check` also verifies the canonical fixture layout so module-shape drift
fails fast when the Hylla harness/docs have not been updated.

## Refresh fixtures

Run `mage check` again to force a fresh fixture-backed verification lane, or
remove `.test-fixtures/` locally before the next Mage run if you want a clean
reclone.

## Inspect a clean graph

Build a single, clean graph for UI inspection:

```
mage inspect
```

This runs an enriched ingest (summaries + embeddings) against the primary
fixture repo. It requires the provider API keys referenced by your config to be
exported.

To override the summary provider (uses provider_ref from config by default):

```
HYLLA_SUMMARY_PROVIDER=openrouter \
HYLLA_INSPECT_ENRICHMENT_MODE=full_enrichment \
mage inspect
```

## Cleanup

`mage inspect` and `mage check*` clean up temporary fixture clones and the test
Dgraph container automatically unless retention env vars are set.

If you intentionally retain that state, clean it manually:

```
docker rm -f hylla-dgraph-test
rm -rf .test-fixtures
```

## Notes

- Use `mage check` in CI and normal development. It clones fixtures, verifies
  their layout, runs fixture repo tests, and cleans up unless retention env vars
  are set.
- `mage checkLive` keeps live MCP/LLM coverage opt-in and separate from the
  deterministic gate. Run it when provider/config/enrichment/MCP live behavior
  changed.
- Use `mage inspect` for local graph inspection (it is separate from tests).
- Live LLM tests are opt-in: export the API key env vars referenced by your
  config, then run `mage checkLive`.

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
