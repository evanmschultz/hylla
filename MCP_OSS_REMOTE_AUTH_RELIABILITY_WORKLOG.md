# MCP OSS + Remote Auth Reliability Worklog

## Objective

Fix MCP OSS-first local usability and TUI reliability regressions while keeping a clean extension path for remote authenticated deployments.

## Principles

- OSS local default must be zero-login and frictionless.
- Remote auth support must stay straightforward to enable without redesign.
- No MCP business behavior may depend on session identity coupling.
- VHS artifacts are acceptance evidence only after manual visual review.

## Task Tracker (Live)

- [x] T01: Create precise OSS-first auth/discovery contract (`auth_mode=none`) and implement it.
- [x] T02: Fix MCP request logging so discovery/auth diagnosis includes real HTTP status for GET paths.
- [x] T03: Remove TUI progress duplication while preserving planner step streaming/transcript evidence.
- [x] T04: Reduce planner meta/tool-catalog final-answer leakage and tighten final response acceptance.
- [x] T05: Stabilize graph selection defaults to avoid graph-ref drift in MCP/TUI flows.
- [x] T06: Stabilize runtime VHS scenario semantics and expected screenshots.
- [x] T07: Run package tests for touched code paths (`just test-pkg ./internal/cli`, `just test-pkg ./internal/cli/tui`).
- [x] T08: Run and review VHS artifacts (`just tui-vhs .tmp/vhs-artifacts`) and record semantic review outcomes.
- [x] T09: Run final gate (`just check-llm`) and log exact result.

## Regression Reopen Tracker (2026-02-18)

- [x] R01: Fix MCP tool schema compatibility so Codex `/mcp` can materialize Hylla tools (no schema-object `additionalProperties` in exposed tool properties).
- [x] R02: Restore full Codex tool allowlist coverage in repo config (`hylla.repo.list` missing).
- [x] R03: Keep live pending/planner status visible in TUI while progress rows are persisted (`PendingProgressLive` no longer hides spinner/status).
- [x] R04: Make MCP TUI default listen address deterministic (`:8090`) to prevent hidden port drift against fixed external clients.
- [ ] R05: Re-verify OSS-first auth/discovery behavior after regression fixes and ensure remote OAuth extension path remains intact.
- [ ] R06: Run targeted package tests for touched areas.
- [ ] R07: Re-run TUI VHS and manually review generated artifacts for semantics.
- [ ] R08: Run `just check-llm` final gate.
- [ ] R09: Reproduce Codex `/mcp` tool-materialization gap with direct compatibility probes and isolate whether failure is server schema vs client auth/handshake.
- [ ] R10: Normalize exposed MCP tool input schemas for strict client compatibility (no ambiguous object/number shapes that can break downstream schema conversion).
- [ ] R11: Add regression tests for exposed MCP tool schema compatibility and no-auth discovery behavior.
- [ ] R12: Re-verify OSS-first local/no-auth UX and remote-auth extension path after schema/auth fixes.
- [ ] R13: Re-run targeted package tests for touched paths via `just test-pkg`.
- [ ] R14: Re-run TUI VHS (`just tui-vhs .tmp/vhs-artifacts`) and manually review artifact semantics.
- [ ] R15: Run final quality gate (`just check-llm`).

## Live Log

- 2026-02-18T00:00:00Z: Worklog created. Implementation started.
- 2026-02-18T00:16:00Z: T01/T02/T03/T04/T05/T06 implementation pass in progress across `internal/cli/mcp.go`, `internal/cli/mcp_test.go`, `internal/cli/tui/chat.go`, `internal/cli/tui_adapter.go`, `internal/cli/tui_adapter_test.go`, and `internal/cli/tui/testdata/vhs/runtime_coverage.tape`.
- 2026-02-18T00:17:00Z: Context7 attempt blocked by monthly quota; continuing with primary-source MCP spec + mcp-go docs.
- 2026-02-18T05:10:00Z: Resumed reliability closure pass and cross-checked auth behavior against primary-source Codex MCP client code (`codex-rs/rmcp-client/src/auth_status.rs`).
- 2026-02-18T05:24:00Z: Diagnosed user-reported `Auth: Not logged in` root cause as stale running `hylla` binary. Live probe on old process showed `authorization_endpoint` + `token_endpoint` present even with `hylla_auth_mode=none`.
- 2026-02-18T05:28:00Z: Rebuilt binary from current source (`just build`) and re-verified no-auth discovery payload now omits OAuth endpoints while `initialize`/`tools/list` succeeds (`13` tools).
- 2026-02-18T05:44:00Z: Completed T07 package checks.
  - `just test-pkg ./internal/cli` pass (`54.584s`, coverage `70.2%`).
  - `just test-pkg ./internal/cli/tui` pass (`5.734s`, coverage `72.0%`).
- 2026-02-18T05:46:00Z: Ran `just tui-vhs .tmp/vhs-artifacts` full suite; all scenarios passed.
- 2026-02-18T05:49:00Z: Visual QA found one remaining runtime semantic mismatch: `runtime_coverage/shots/07-chat-graph-response.png` duplicated shortcuts modal content.
- 2026-02-18T05:50:00Z: Remediated runtime tape semantic drift by removing trailing `?` from graph-chat query in `internal/cli/tui/testdata/vhs/runtime_coverage.tape` to prevent modal-trigger collision.
- 2026-02-18T05:52:00Z: Re-ran `just tui-vhs .tmp/vhs-artifacts TestTUIVHS_RuntimeCoverage`; pass (`69.46s`).
- 2026-02-18T05:54:00Z: Completed T06/T08 after manual screenshot review.
  - Verified response-history capture:
    - `runtime_coverage/shots/07a-chat-graph-progress-history.png`
    - `runtime_coverage/shots/07-chat-graph-response.png`
  - Verified runtime process/status/log captures:
    - `runtime_coverage/shots/13-ingest-logs.png`
    - `runtime_coverage/shots/14-status-running.png`
    - `runtime_coverage/shots/16-status-ingest-logs.png`
- 2026-02-18T06:09:00Z: Completed T09 final gate.
  - `just check-llm` pass.
  - Core gate passed (`gofumpt`, `go vet`, `golangci-lint`, `go test ./... -race -cover`, `go build -o hylla ./cmd/hylla`).
  - Live gate passed (`just test-llm-live`):
    - `TestFantasyLiveProviders` PASS
    - `TestMCP_LiveEmbeddings_VectorSearch` PASS
    - `TestMCP_LiveSummary_Deterministic` PASS
    - `ok github.com/evanmschultz/hylla/internal/cli 103.958s`
- 2026-02-18T09:12:00Z: Reopened work due user-reported active regressions:
  - Codex `/mcp` still shows Hylla `Tools: (none)`.
  - TUI can appear stalled after first planner row when live progress is persisted.
  - MCP start defaults can drift from `:8090`, breaking fixed-url external clients.
- 2026-02-18T09:15:00Z: Completed R01.
  - Updated `internal/cli/mcp_tools.go` `hylla.dql.query.vars` schema to remove object-valued `additionalProperties` (Codex-compatible schema conversion path).
- 2026-02-18T09:16:00Z: Completed R02.
  - Added missing `hylla.repo.list` to `.codex/config.toml` enabled MCP tools.
- 2026-02-18T09:20:00Z: Completed R03.
  - Updated `internal/cli/tui/chat.go` rendering/layout logic so pending status remains visible during live progress persistence.
  - Added regression test `TestChatScreen_RenderChat_LiveProgressKeepsStatus` in `internal/cli/tui/tui_more_coverage_test.go`.
- 2026-02-18T09:21:00Z: Completed R04.
  - Updated `internal/cli/tui/mcp_screen.go` default MCP listen address policy to deterministic `:8090`.
  - Updated coverage tests for deterministic listen behavior in `internal/cli/tui/tui_more_coverage_test.go`.
- 2026-02-18T09:24:00Z: VHS regression encountered while validating R04.
  - `just tui-vhs .tmp/vhs-artifacts` runtime coverage failed because local port `:8090` was already in use in the executing environment.
  - Mitigation implemented without changing OSS default:
    - Added test/runtime override env var support in `internal/cli/tui/mcp_screen.go` (`HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR`).
    - Updated runtime VHS tape to set deterministic non-default test port (`:18090`) for isolation.
- 2026-02-18T10:19:00Z: Started new recovery pass for active user-reported regressions.
  - Confirmed directly against live `http://localhost:8090/mcp`:
    - `initialize` returns protocol `2025-06-18` and tool capability.
    - `tools/list` returns 13 tools even without `Mcp-Session-Id`.
  - Implication: server is reachable and serving tools; remaining `/mcp` “Tools: (none)” is likely strict client compatibility/auth-classification behavior, stale binary/process drift, or both.
- 2026-02-19T01:40:09Z: Reopened implementation closure from latest user repro.
  - Reconfirmed open tasks are `R05`-`R15`.
  - Context7 + Codex-source doc pass completed before code edits:
    - `mark3labs/mcp-go` StreamableHTTP discovery/initialize/tools-list behavior validated.
    - Codex auth classification (`codex-rs/rmcp-client/src/auth_status.rs`) reconfirmed: MCP metadata with OAuth endpoints is treated as logged-in/not-logged-in OAuth; no OAuth endpoints maps to `Unsupported`.
    - Codex tool schema conversion (`codex-rs/core/src/tools/spec.rs`) reconfirmed strict conversion behavior around JSON Schema structure.
  - Next implementation steps:
    - Isolate remaining schema/discovery mismatch causing Codex `/mcp` `Tools: (none)` despite successful direct probes.
    - Patch schema/discovery surfaces and add regression tests.
- 2026-02-19T02:16:03Z: Build blocker identified during closure pass.
  - User repro confirmed current branch fails local build:
    - `go build -o hylla ./cmd/hylla`
    - `internal/adapters/enrich/fantasy/client.go:4:9: missing import path`
  - Action: repair compile blocker first, then continue MCP tool-materialization diagnosis/fixes.
- 2026-02-19T02:18:20Z: Context7 verification completed before compile fix edit.
  - Source: `/websites/go_dev_doc` (`go_spec`) import grammar reconfirmed:
    - `ImportDecl = "import" ( ImportSpec | "(" { ImportSpec ";" } ")" )`.
  - Action: patch malformed grouped import token in `internal/adapters/enrich/fantasy/client.go`.
- 2026-02-19T02:20:02Z: Compile blocker fixed and rebuild verified.
  - Patched `internal/adapters/enrich/fantasy/client.go` import declaration (`import (]` -> `import (`).
  - Verification: `just build` passes (`go build -o hylla ./cmd/hylla`).
  - Next: resume MCP tool-materialization diagnosis (`R09`/`R10`) and matching tests.
- 2026-02-19T02:41:13Z: User-reported compile failure reconfirmed resolved; `just build` succeeds after import fix in `internal/adapters/enrich/fantasy/client.go`.
- 2026-02-19T16:16:03Z: Diagnosed TUI start failure on `:8090` as active bind collision (existing `hylla` PID 66812 already listening). Verified existing MCP endpoint healthy: initialize OK, tools/list=13, auth_mode=none at `http://localhost:8090/mcp`.
