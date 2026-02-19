# MCP Automation + Endpoint Reliability Execution Worklog

Last updated: 2026-02-19T17:17:15Z
Owner: Codex (in-session)
Scope: OSS-first MCP reliability, automatic endpoint alignment, multi-instance-safe behavior, TUI UX visibility.

## Goals

- Make local OSS usage zero-auth and frictionless by default.
- Keep MCP endpoints configurable while making the default path idiot-proof.
- Support multiple MCP + Dgraph instances without endpoint drift or hidden state assumptions.
- Ensure TUI and external MCP clients (Codex `/mcp`) observe the same active server endpoints/tools.

## Execution Checklist

- [ ] W01 Create durable MCP runtime registry persisted in `.hylla/runtime/mcp_instances.json`. (implemented; verification pending)
- [ ] W02 Wire TUI `StartMCP`/`StopMCP` to registry (cross-process visibility, stale cleanup). (implemented; verification pending)
- [ ] W03 Add automatic Codex MCP config sync for local Hylla entries (`.codex/config.toml`) with deterministic server keys per endpoint. (implemented; verification pending)
- [ ] W04 Keep endpoint configurable while preserving deterministic defaults (`:8090`, `/mcp`) and safe multi-instance behavior.
- [ ] W05 Improve TUI diagnostics when endpoint mismatch occurs (include active endpoint hints).
- [ ] W06 Ensure no OAuth requirement in OSS local mode messaging/metadata.
- [ ] W07 Update docs/worklogs to reflect the new behavior and migration path.
- [x] W08 Update/extend unit tests for registry + sync + TUI start/stop behavior.
- [ ] W09 Update VHS tapes impacted by UX and review generated artifacts.
- [ ] W10 Run required `just` recipes and summarize remaining risks.

## Task Log (updated as work progresses)

- 2026-02-19T00:00:00Z: Created new execution worklog and committed to step-by-step tracking model.
- 2026-02-19T00:00:00Z: Completed Context7 refresh for:
  - `/mark3labs/mcp-go` StreamableHTTP endpoint + stateless server options.
  - `/burntsushi/toml` decode/encode patterns for deterministic TOML updates.
- 2026-02-19T00:00:00Z: Starting W01 (runtime registry) implementation.
- 2026-02-19T00:00:00Z: Implemented runtime + Codex sync helpers in `internal/cli/mcp_runtime_sync.go`:
  - Runtime registry persisted to `.hylla/runtime/mcp_instances.json`.
  - Automatic `.codex/config.toml` local endpoint sync with deterministic per-endpoint keys (`hylla_local_*`).
  - Primary local alias behavior for `[mcp_servers.hylla]` when local/empty.
- 2026-02-19T00:00:00Z: Wired TUI lifecycle hooks in `internal/cli/tui_adapter.go`:
  - Sync after successful `StartMCP`.
  - Sync after `StopMCP`.
- 2026-02-19T00:00:00Z: Added regression tests in `internal/cli/mcp_runtime_sync_test.go`:
  - local alias + managed Codex entry sync behavior.
  - remote `hylla` alias preservation behavior.
  - runtime registry stop-state reconciliation behavior.
- 2026-02-19T00:00:00Z: Ran `just tui-vhs .tmp/vhs-artifacts`; runtime coverage failed due fixed `:18090` listen collision in the tape.
- 2026-02-19T00:00:00Z: Added dynamic runtime MCP listen address injection for VHS:
  - `internal/cli/tui/vhs_test.go`: reserve per-run free TCP port and inject `__MCP_LISTEN_ADDR__`.
  - `internal/cli/tui/testdata/vhs/runtime_coverage.tape`: replaced fixed `:18090` with `__MCP_LISTEN_ADDR__` placeholder.
- 2026-02-19T17:17:15Z: Verification checkpoint:
  - Ran `just test-pkg ./internal/cli` (pass, coverage 70.4%).
  - Ran `just build` (pass).
  - Moving to W09/W10 runtime VHS validation + artifact review, then external MCP tool discovery diagnosis.
- 2026-02-19T17:19:00Z: Ran `just tui-vhs .tmp/vhs-artifacts`:
  - `TestTUIVHS_MenuCoverage`, `TestTUIVHS_FirstRunCoverage`, `TestTUIVHS_EnvCoverage`, `TestTUIVHS_RuntimeCoverage` all passed.
  - Began visual review of generated runtime/menu/env/first-run screenshots.
- 2026-02-19T17:26:00Z: Artifact review found a real side-effect defect:
  - Runtime MCP auto-sync wrote to repo-root `.codex/config.toml` during VHS runs.
  - Root cause: project-root inference fell back to current working directory when config path was not under `.hylla/`.
  - Next action: fix project-root resolution so sync targets the active config workspace directory (or parent of `.hylla`), then rerun impacted tests/VHS.

## Notes

- Existing worktree is dirty; this pass will not revert unrelated user changes.
- All test execution will run through `just` recipes per repo policy.
