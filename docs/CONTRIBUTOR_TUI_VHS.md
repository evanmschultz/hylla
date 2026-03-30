# Contributor: TUI VHS Coverage

This is a contributor-facing guide for the TUI VHS screenshot coverage harness.
It documents how to reproduce the scripted terminal screenshots used for TUI UX debugging.

## Scope

The VHS test logic is tracked in-repo:

- `internal/cli/tui/vhs_test.go`
- `internal/cli/tui/testdata/vhs/menu_coverage.tape`
- `internal/cli/tui/testdata/vhs/runtime_coverage.tape`

Do not put test logic in `.tmp/`. `.tmp/` is only for generated artifacts.

## Prerequisites

- `vhs` installed and available on `PATH`.
- Docker running (required for `TestTUIVHS_RuntimeCoverage`).
- Go toolchain matching the repo (`go 1.26+`).

## Recipes

Run all VHS scenarios:

```bash
mage ui:vhs
```

Run a specific VHS scenario:

```bash
HYLLA_TUI_VHS_ARTIFACT_DIR=.tmp/vhs-artifacts \
HYLLA_TUI_VHS_RUN=TestTUIVHS_MenuCoverage \
mage ui:vhs
HYLLA_TUI_VHS_ARTIFACT_DIR=.tmp/vhs-artifacts \
HYLLA_TUI_VHS_RUN=TestTUIVHS_RuntimeCoverage \
mage ui:vhs
```

Equivalent direct `go test` command:

```bash
HYLLA_TUI_VHS=1 \
HYLLA_TUI_VHS_ARTIFACT_DIR=.tmp/vhs-artifacts \
go test ./internal/cli/tui -run TestTUIVHS_ -count=1 -v
```

## Artifact Layout

Each scenario writes to its own subdirectory:

- `.tmp/vhs-artifacts/menu_coverage/`
- `.tmp/vhs-artifacts/runtime_coverage/`

Each subdirectory contains:

- `<scenario>.gif` (animated recording)
- `shots/*.png` (expected screenshot checkpoints)
- `work/` (built binary and generated config used by the run)

## What Each Scenario Covers

- `TestTUIVHS_MenuCoverage`
  - Main menu, chat/provider/model, MCP-required modal, env screen, inspect form, MCP form, Dgraph form, status, quit modal.

- `TestTUIVHS_RuntimeCoverage`
  - Starts a temporary Docker Dgraph container.
  - Starts MCP from TUI and captures MCP log viewport.
  - Validates chat-with-graph MCP server selection screen.
  - Runs local ingest and captures ingest log viewport.
  - Captures running instances screen while MCP/ingest are active.

## Runtime Notes

- Runtime coverage starts a temporary Docker container named `hylla-vhs-<timestamp>` and removes it in test cleanup.
- If Docker is unavailable or startup fails, `TestTUIVHS_RuntimeCoverage` is skipped.
- These tests are intentionally slower than normal unit tests and should be run when validating TUI UX flows.

## Troubleshooting

- `vhs binary not found`:
  - Install VHS and re-run.
- Runtime scenario skipped:
  - Verify Docker daemon is running and accessible from your shell.
- Missing screenshots:
  - Inspect `<artifact_dir>/<scenario>/work/` and `<artifact_dir>/<scenario>/shots/`.
  - Re-run one scenario with `HYLLA_TUI_VHS_RUN=TestTUIVHS_<Name> mage ui:vhs`.
