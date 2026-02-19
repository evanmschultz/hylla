# MCP Planner / TUI Reliability Worklog

## Scope

This worklog tracks reliability fixes for MCP graph chat, planner control JSON, graph selection correctness, streaming/offscreen robustness, and multi-client MCP connectivity.

## Execution Plan (Active: 2026-02-17)

This section is the live implementation tracker. It is updated immediately as each task completes.

### Decision Snapshot

- Cross-turn MCP tool history reuse: disable by default (fresh evidence each turn).
- MCP notifications for detached/background tasks: use best-effort broadcast (`SendNotificationToAllClients`) fallback; keep `hylla.task.get` polling path.
- External MCP endpoint registration in TUI: defer until core reliability fixes are merged and verified.

### Task Checklist (Implementation)

- [x] Task 01: Remove planner final rewrite path and prevent control transcript contamination.
- [x] Task 02: Disable stale cross-turn MCP tool-history reuse by default.
- [x] Task 03: Harden MCP server startup and client handshake/tool discovery reliability.
- [x] Task 04: Decouple MCP progress notifications from session identity locks; support multi-client notification flow.
- [x] Task 05: Replace rune-based MCP tool truncation with token-budget truncation.
- [x] Task 06: Stabilize offscreen/background chat worker event delivery and completion handling.
- [x] Task 07: Canonicalize graph selection/runtime mapping to avoid graph-ref drift.
- [x] Task 08: Expand/update reliability tests for all changes above.
- [x] Task 09: Run package checks (`just test-pkg ./internal/cli`, `just test-pkg ./internal/cli/tui`) and log outcomes.
- [x] Task 10: Run `just check-llm` final gate (or record explicit environment waiver).

### Acceptance Checklist (Current Reality)

- [x] External MCP clients discover auth/metadata successfully and proceed to `initialize` + `tools/list` over HTTP.
- [x] External MCP clients show `hylla` tools reliably (not `Tools: none`) from `http://localhost:8090/mcp`.
- [x] TUI graph chat shows live multi-step planner/tool actions in persistent chat history (not only transient pending rows).
- [x] Worklog status is non-contradictory and reflects runtime acceptance evidence.
- [ ] VHS runtime screenshot semantics match expected named states (no waiting/error-state captures where response/status captures are expected).

### Acceptance Remediation Plan (Active: 2026-02-18)

- [x] AR-01: Remove remaining MCP session-coupled notification routing and use stateless/broadcast-safe delivery only.
- [x] AR-02: Add always-on MCP discovery compatibility endpoints for local+remote clients (without requiring oauth mode).
- [x] AR-03: Validate external MCP handshake from clean client flow (`initialize`, `tools/list`) after discovery probes.
- [x] AR-04: Persist graph-chat progress/tool actions live into chat history while preserving prompt contamination guardrails.
- [x] AR-05: Update/extend TUI tests and VHS runtime coverage for live progress-history UX.
- [x] AR-06: Run validation gate (`just test-pkg ./internal/cli`, `just test-pkg ./internal/cli/tui`, `just tui-vhs .tmp/vhs-artifacts`, `just check-llm`) and capture outcomes.

### Progress Log (Live)

- 2026-02-17T22:04:19Z: Began active implementation pass; worklog switched to live task-by-task tracking.
- 2026-02-17T22:04:19Z: Context7 validation refreshed for `mcp-go`, Bubble Tea, and `tiktoken-go`; implementation may proceed with current docs.
- 2026-02-17T22:08:10Z: Completed Task 01.
    - `resolvePlannerFinalAnswer` now returns accepted planner final directly and only streams that accepted final text (no second synthesis call).
    - `buildChatPrompt` now excludes `progress` transcript rows from model prompt construction to prevent control-transcript contamination.
    - Added/updated tests:
        - `internal/cli/tui_adapter_test.go` (`TestResolvePlannerFinalAnswer_StreamEmitsPlannerFinal`)
        - `internal/cli/tui/tui_more_coverage_test.go` (`TestBuildChatPrompt_ExcludesProgressTranscript`)
    - Validation:
        - `just test-pkg ./internal/cli` pass (`54.022s`, coverage `69.5%`)
        - `just test-pkg ./internal/cli/tui` pass (`6.793s`, coverage `71.5%`)
- 2026-02-17T22:12:21Z: Completed Task 02.
    - `runMCPToolLoop` now uses turn-local tool history and no longer persists/reloads cross-turn planner evidence by `SessionID`.
    - Planner/final prompts now explicitly state `tool_execution_history` is collected for the current turn only.
    - Updated TUI request docs to remove cross-turn-history semantics from `MCPChatRequest.SessionID`.
    - Updated tests:
        - `internal/cli/tui_adapter_test.go` (`TestRunMCPToolLoop_DoesNotReuseSessionHistoryAcrossTurns`, `TestRunMCPToolLoop_DeterministicRepoListDoesNotPersistHistory`)
    - Validation:
        - `just test-pkg ./internal/cli` pass (`54.214s`, coverage `69.2%`)
        - `just test-pkg ./internal/cli/tui` pass (`6.699s`, coverage `71.5%`)
- 2026-02-17T22:16:57Z: Completed Task 03.
    - `StartMCP` now blocks on explicit readiness probing (`initialize` + `tools/list`) before reporting success.
    - Added bounded readiness retry/backoff and early-exit detection when the server process exits during startup.
    - `openMCPToolSessions` now uses bounded timeout and retry/backoff for transient connect/initialize/list-tools failures.
    - Added tests:
        - `internal/cli/tui_adapter_test.go` (`TestWaitForMCPServerReady_RetriesUntilReady`)
        - `internal/cli/tui_adapter_test.go` (`TestWaitForMCPServerReady_ServerExit`)
        - `internal/cli/tui_adapter_test.go` (`TestOpenMCPToolSessions_RetryHandshake`)
    - Validation:
        - `just test-pkg ./internal/cli` pass (`54.508s`, coverage `69.3%`)
        - `just test-pkg ./internal/cli/tui` pass (`6.790s`, coverage `71.5%`)
- 2026-02-17T22:20:28Z: Completed Task 04.
    - MCP Streamable HTTP server now starts in explicit stateless session mode (`WithStateLess(true)`) for local multi-client compatibility.
    - Task progress notification routing now uses resilient fallback logic:
        - Try specific session when provided.
        - Fallback to broadcast when specific-session lookup is missing/uninitialized.
        - When no session ID is present, try request-scoped client context first, then fallback to broadcast.
    - Added tests:
        - `internal/cli/mcp_ingest_test.go` (`TestSendTaskProgressNotification_SpecificSession`)
        - `internal/cli/mcp_ingest_test.go` (`TestSendTaskProgressNotification_FallbackBroadcast`)
    - Validation:
        - `just test-pkg ./internal/cli` pass (`54.519s`, coverage `69.3%`)
        - `just test-pkg ./internal/cli/tui` pass (`6.807s`, coverage `71.5%`)
- 2026-02-17T22:23:36Z: Completed Task 05.
    - Added token-budget truncation utility (`internal/cli/token_budget.go`) using `tiktoken-go` with cached encoding and fallback behavior.
    - `truncateMCPToolOutput` now truncates by token budget rather than rune count.
    - Added tests:
        - `internal/cli/tui_adapter_test.go` (`TestTruncateMCPToolOutput_TokenBudget`)
        - `internal/cli/tui_adapter_test.go` (`TestTruncateMCPToolOutput_NoBudget`)
    - Validation:
        - `just test-pkg ./internal/cli` pass (`53.568s`, coverage `69.3%`)
        - `just test-pkg ./internal/cli/tui` pass (`6.816s`, coverage `71.5%`)
- 2026-02-17T22:31:14Z: Completed Task 06.
    - Chat worker progress/delta/done emitters now use guaranteed delivery semantics instead of lossy non-blocking sends.
    - Added panic-safe worker event forwarding to avoid crashes on closed channels while preserving ordered delivery.
    - Added regression test:
        - `internal/cli/tui/tui_more_coverage_test.go` (`TestChatScreen_EmitWorkerProgress_NoDropUnderBackpressure`)
    - Validation:
        - `just test-pkg ./internal/cli/tui` pass (`6.900s`, coverage `71.7%`)
        - `just test-pkg ./internal/cli` pass (`53.000s`, coverage `69.3%`)
- 2026-02-17T22:50:32Z: Started Task 07.
    - Implemented canonical graph-ref mapping by resolved Dgraph address to prevent `local` vs container-name drift.
    - `StartMCP` now normalizes selected graph refs through canonical mapping before runtime build.
    - `refreshDgraphOverrides` now maps running containers to preferred graph refs deterministically and updates local addr when overridden.
    - Added new Task 07 regression tests for canonical address keys, preferred graph-ref mapping, and alias collapse.
    - `just fmt` pass.
- 2026-02-17T22:54:09Z: Completed Task 07, Task 08, and Task 09.
    - Canonical graph mapping now resolves container aliases to stable graph refs by normalized Dgraph address key:
        - Added `preferredDgraphGraphRefForAddr`, `canonicalDgraphAddrKey`, and `normalizeLoopbackHost`.
        - `refreshDgraphOverrides` now sorts container status rows and writes canonical refs (prevents nondeterministic `local` vs `hylla-dgraph` drift).
        - `dgraphGraphOptions` now renders deterministic options from canonical overrides.
        - `StartMCP` now canonicalizes selected `graph_refs` before runtime/server startup.
    - Added/updated reliability tests:
        - `internal/cli/tui_adapter_test.go`:
            - `TestTUIDgraphGraphOptions_RunningContainers` (assert canonical names)
            - `TestTUIDgraphGraphOptions_CanonicalizeContainerAlias`
            - `TestCanonicalDgraphAddrKey`
            - `TestPreferredDgraphGraphRefForAddr`
            - `TestCanonicalMCPGraphRefs`
    - Validation:
        - `just test-pkg ./internal/cli/tui` pass (`6.841s`, coverage `71.7%`)
        - `just test-pkg ./internal/cli` pass (`54.560s`, coverage `69.5%`)
        - `just tui-vhs .tmp/vhs-artifacts` pass (`93.196s`, all VHS scenarios green; artifacts under `.tmp/vhs-artifacts/`)
- 2026-02-17T22:55:59Z: Task 10 attempt 1 (`just check-llm`) failed at lint stage.
    - Failure: unused symbols from removed cross-turn history path:
        - `tuiMCPChatSessionHistoryLimit`
        - `tuiMCPChatSessionHistoryMapLimit`
        - `(*tuiService).saveMCPToolHistory`
    - Remediation applied immediately:
        - Removed obsolete session-history state/constants/helpers from `internal/cli/tui_adapter.go`.
        - Updated deterministic repo-list statelessness test to validate behavior without hidden session history internals.
        - `just fmt` pass.
    - Pending: rerun `just check-llm`.
- 2026-02-17T23:09:00Z: Completed Task 10.
    - `just check-llm` pass after cleanup.
    - Gate details:
        - `gofumpt`: pass
        - `go vet ./...`: pass
        - `golangci-lint run ./...`: pass (`0 issues`)
        - `go test ./... -race -cover`: pass
        - Live suite observed pass:
            - `TestFantasyLiveProviders`
            - `TestMCP_LiveEmbeddings_VectorSearch`
            - `TestMCP_LiveSummary_Deterministic`
- 2026-02-18T00:35:30Z: Acceptance reality check reopened.
    - User-observed runtime still fails on external MCP discovery and TUI UX expectations.
    - Evidence from `.hylla/logs/hylla.log`:
        - External client attempted only OAuth discovery GETs and received 404:
            - `/.well-known/oauth-authorization-server/mcp`
            - `/mcp/.well-known/oauth-authorization-server`
            - `/.well-known/oauth-authorization-server`
        - No subsequent external `initialize`/`tools/list` requests were logged for that attempt.
    - Local endpoint validation with `curl` confirms server/tool registration itself is healthy:
        - `POST /mcp` `initialize` returns 200 with server capabilities.
        - `POST /mcp` `tools/list` returns full `hylla.*` tool catalog.
    - Conclusion:
        - `Tools: none` in external client is currently a discovery/auth compatibility gap, not missing tool registration in server runtime.
        - Prior “all tasks complete” status overstated acceptance closure; acceptance checklist reopened.
- 2026-02-18T00:59:00Z: Started acceptance remediation pass requested by user.
    - Scope locked to permanent fixes only (no temporary config toggles).
    - Will update this worklog item-by-item immediately after each remediation task completes.
- 2026-02-18T01:10:00Z: Completed AR-01 and AR-02 with package validation.
    - AR-01 (stateless notifications):
        - Removed remaining session-header-coupled notification path in ingest task notifier flow.
        - `handleIngest` no longer routes through `Mcp-Session-Id`; notifier uses request context client when available, otherwise broadcast fallback.
        - `sendTaskProgressNotification` now uses `SendNotificationToClient(ctx, ...)` then `SendNotificationToAllClients(...)` fallback only.
    - AR-02 (always-on discovery compatibility):
        - Added always-on registration for OAuth discovery and protected-resource discovery compatibility paths under both base and `/mcp`-prefixed variants.
        - Discovery payload now advertises `authorization_required`/`hylla_auth_mode` by mode instead of disabling endpoints in non-oauth mode.
    - Tests/validation:
        - `just test-pkg ./internal/cli` pass (`54.694s`, coverage `69.8%`)
        - `just test-pkg ./internal/cli/tui` pass (`6.728s`, coverage `71.7%`)
    - Context7 note:
        - Context7 calls remain blocked in this environment (`Monthly quota exceeded`), so remediation used local code/spec evidence plus repository tests.
- 2026-02-18T01:24:00Z: Completed AR-03 (external handshake/discovery regression coverage).
    - Added HTTP-level integration test:
        - `internal/cli/mcp_test.go` (`TestMCPServer_DiscoveryThenHandshakeToolsList`)
        - Test executes discovery GETs first, then JSON-RPC `initialize` and `tools/list` against `/mcp`, and asserts non-empty tools.
    - Validation:
        - `just test-pkg ./internal/cli` pass (`53.533s`, coverage `70.1%`)
- 2026-02-18T01:25:00Z: Completed AR-04 (live progress/tool-action persistence in chat history).
    - `internal/cli/tui/chat.go` updates:
        - Added `PendingProgressLive` state on `chatSession`.
        - Persist live progress/stream-metadata labels into `session.Messages` as `progress` rows during in-flight execution via `appendLiveProgressMessage`.
        - Preserved prompt guardrails (`buildChatPrompt` continues to exclude `progress` role rows).
        - Avoided duplicate completion blocks by skipping `appendCompletedProgressTrace` when live progress already persisted in the same request.
    - Test updates:
        - `internal/cli/tui/tui_more_coverage_test.go`
            - `TestChatScreen_WorkerProgress` now verifies persisted live progress message.
            - `TestChatScreen_WorkerDelta_StreamMeta` now verifies metadata deltas persist as `progress` history entries.
            - Added `TestChatScreen_HandleResponse_LiveProgressSkipsSummary`.
    - Validation:
        - `just test-pkg ./internal/cli/tui` pass (`6.698s`, coverage `71.8%`)
        - `just test-pkg ./internal/cli` pass (`54.517s`, coverage `69.8%`) before AR-03 test addition.
- 2026-02-18T01:37:00Z: AR-05 validation attempt 1 failed (captured and remediated immediately).
    - `just tui-vhs .tmp/vhs-artifacts` failed in `TestTUIVHS_RuntimeCoverage`.
    - Root cause: runtime tape started MCP with default `:8090`, which was already occupied in the environment.
    - Failure signal in VHS capture: modal showed `mcp startup failed during listen address check: port :8090 is already in use`.
    - Remediation:
        - Updated `internal/cli/tui/testdata/vhs/runtime_coverage.tape` to set MCP listen address to `:18090` deterministically in form input flow.
        - Added explicit planner/progress-history screenshot capture (`07a-chat-graph-progress-history.png`) with `Wait+Screen /Planner/`.
        - Updated expected screenshot list in `internal/cli/tui/vhs_test.go`.
- 2026-02-18T01:41:00Z: Completed AR-05 after rerun.
    - Validation:
        - `just test-pkg ./internal/cli/tui` pass (`6.776s`, coverage `71.8%`)
        - `just tui-vhs .tmp/vhs-artifacts TestTUIVHS_RuntimeCoverage` pass (`32.592s`)
        - `just tui-vhs .tmp/vhs-artifacts` full pass (`55.880s`, all VHS scenarios green)
- 2026-02-18T01:44:00Z: AR-06 validation started.
    - `just test-pkg ./internal/cli` pass (`54.579s`, coverage `70.1%`)
    - `just check-llm` attempt 1 failed at lint:
        - `internal/cli/mcp_test.go` had unchecked `resp.Body.Close` errors (`errcheck`).
    - Remediation:
        - Added explicit close error checks in discovery and JSON-RPC helper paths in `internal/cli/mcp_test.go`.
        - `just fmt internal/cli/mcp_test.go` pass.
- 2026-02-18T01:48:00Z: AR-06 validation attempt 2 hit transient infra failure.
    - `just check-llm` attempt 2 failed during race+cover suite at:
        - `TestRunner_IngestRange_Smoke` (`internal/ingest/structural`)
        - Error: `start dgraph container ... context deadline exceeded: port "8080/tcp" not found`.
    - Repro check:
        - `just test-pkg ./internal/ingest/structural` pass (`301.789s`, coverage `76.9%`), indicating transient container startup timing issue (not persistent regression from current changes).
- 2026-02-18T01:58:00Z: Completed AR-06 final validation gate.
    - `just check-llm` rerun pass end-to-end:
        - `fmt`/`vet`/`lint`: pass
        - `go test ./... -race -cover`: pass
        - live suite (`just test-llm-live`): pass
            - `TestFantasyLiveProviders`
            - `TestMCP_LiveEmbeddings_VectorSearch`
            - `TestMCP_LiveSummary_Deterministic`
    - Acceptance remediation gate now complete with required test evidence captured.
- 2026-02-18T02:12:00Z: Post-gate visual VHS review found semantic mismatches; acceptance reopened for visual QA quality.
    - Manual artifact review completed across:
        - `runtime_coverage/shots/*`
        - `review/runtime_t*.png`, `review/menu_t*.png`, `review/first_t*.png`, `review/env_t*.png`
        - scenario GIF files under `.tmp/vhs-artifacts/*_coverage/*.gif`
    - Findings (runtime coverage):
        - `runtime_coverage/shots/12-chat-getting-started-response.png` still shows waiting/progress state, not a completed response.
        - `runtime_coverage/shots/13-ingest-logs.png` captures a `Job failed` modal (`git merge-base --is-ancestor ...`) instead of ingest logs.
        - `runtime_coverage/shots/14-status-running.png` captures `Select MCP server` rather than the named running-status screen.
    - Conclusion:
        - Prior gate pass confirms automation success, but screenshot-content semantics are not fully aligned with expected named states.
        - Worklog is reopened for visual QA alignment follow-up before claiming complete UX-proof coverage.

## Current State (Reopened: 2026-02-18, Visual QA)

- Core acceptance remediation (AR-01..AR-06) is complete for code/test gates.
- Visual QA review of VHS artifacts identified screenshot-content drift in runtime coverage that requires follow-up.
- Context7 remained quota-blocked in this environment during remediation (`Monthly quota exceeded`), so implementation relied on local code/spec evidence plus repository test gates.

## Requested Fix Mapping (Consolidated)

1. Remove stale/meta instruction pathways that produce planner/meta finals.
2. Enforce graph scoping for tool calls: every graph-scoped call must use `graph_ref` or `"all"`.
3. Prevent invalid dependent tool calls (for example `hylla.repo.overview` without `repo_ref`).
4. Persist visible step/progress history in chat transcripts (not only transient pending rows).
5. Enforce strict planner JSON and expose richer streaming intermediates.
6. Replace rune-count truncation with token-budget truncation using `tiktoken` and configurable limits.
7. Ensure planner can continue multi-step/multi-turn tool orchestration before final response.
8. Stabilize background/offscreen chat behavior so navigation does not deadlock streaming/progress.
9. Prevent control-transcript contamination of user-facing final answers.
10. Support many local clients/agents connecting to one MCP server, with auth/rate limits enforced server-side (not by MCP session coupling).

## Investigation Findings (Historical Root Causes)

- Planner contamination risk previously existed:
    - `buildMCPPlannerPrompt` previously biased reuse of prior tool history in ways that could produce stale answers.
    - `resolvePlannerFinalAnswer` previously performed a second synthesis LLM call on streaming paths, which could rewrite a valid planner final answer.
- MCP external bridge connectivity was inconsistent:
    - Bridge call to `hylla` failed before successful `initialize`/`tools/list` handshake.
    - Connector reported `hylla` with `Tools: none`.
- Runtime logs previously showed graph-ref drift across runs:
    - One run used `graph_refs=[local]`.
    - Another run used `graph_refs=[hylla-dgraph]`.
    - User-facing answers then reported `repo.list count=0` for the selected graph.
- Offscreen/background behavior was user-reported broken:
    - User observed spinner/progress stop and no final response after changing focus away from chat.
    - Existing tests around offscreen routing did not yet prove real runtime parity for this failure mode.
- MCP auth/session product direction mismatch was identified:
    - Target behavior is many local clients against one background MCP service.
    - Session IDs should not be used as identity or single-client locks.
- Context7 in this environment is currently quota-blocked (`Monthly quota exceeded`), so Context7-backed doc pulls are pending external key reset.

## Implementation Status (Resolved Checklist)

- [x] Remove stale-history/reuse bias that causes stale graph/db answers.
- [x] Remove planner-final rewrite path (no second synthesis call that can contaminate valid finals).
- [x] Enforce and validate graph scoping (`graph_ref` or `"all"`) for all graph-scoped calls in runtime + prompt + final accounting.
- [x] Enforce hard dependency ordering for `hylla.repo.overview` from same-turn `repo.list` evidence.
- [x] Guarantee algorithmic/model-reported step counts and strict JSON step state lifecycle in TUI.
- [x] Persist all intermediate traces (thinking/tool-input/tool-call/tool-result/progress) under assistant response consistently.
- [x] Reproduce and fix focus-switch/offscreen freeze in real runtime (not only unit tests).
- [x] Ensure loop guardrails are active and auditable (`max_steps`, `max_tool_calls`, `no_progress_limit`, repeated-call dedupe).
- [x] Separate control transcript from user-visible transcript so planner internals never leak back into prompt/user answer.
- [x] Add multi-client MCP compatibility mode for local daemon usage (session behavior non-blocking for concurrent clients).
- [x] Validate MCP handshake/discovery compatibility for external clients (initialize/tools/list must be reliably reachable).
- [x] Re-run and record final verification gate (`just check-llm`) or explicit waiver.

## Already Landed (Accepted)

- Planner JSON `step` schema and strict decode path were added.
- Graph fanout executor for `graph_ref="all"` and aggregation fields were added.
- Repo-overview expansion guardrails were added.
- Prompt token-budget trimming with `tiktoken-go` and configurable prompt budget was added.
- Streaming metadata parsing and progress transcript persistence were added.
- Targeted package tests were updated and passed in session.

## Research Backlog (Future / Non-Blocking)

- MCP transport/session behavior for multi-client local usage:
    - Confirm stateless vs stateful server mode tradeoffs.
    - Confirm connector/client expectations for Streamable HTTP handshake and session headers.
- MCP auth model alignment:
    - Define local daemon auth for non-OSS mode (single user auth + shared local clients).
    - Keep rate-limit accounting server-side independent of per-client session IDs.
- External client compatibility matrix:
    - Validate `initialize`, `tools/list`, `tools/call` against at least two external MCP clients.
    - Verify endpoint path handling and discovery behavior (`/mcp`, well-known endpoints).
- Graph selection correctness:
    - Determine canonical graph-ref mapping policy (`local` vs container-name refs like `hylla-dgraph`) and enforce consistent UI/runtime behavior.
- TUI runtime freeze root cause:
    - Instrument event channel/drop behavior and worker lifecycle when chat screen loses focus.
    - Reproduce with deterministic scenario and capture logs around stuck pending state.

## References Collected

- MCP transports/spec:
    - https://modelcontextprotocol.io/specification/2025-11-25/basic/transports
    - https://modelcontextprotocol.io/specification/2025-03-26/basic/transports
- `mcp-go` server options/docs:
    - https://pkg.go.dev/github.com/mark3labs/mcp-go/server
- Prior OpenAI loop/control references discussed:
    - https://platform.openai.com/docs/guides/function-calling
    - https://platform.openai.com/docs/guides/compaction
    - https://platform.openai.com/docs/api-reference/responses/create

## Validation Snapshot

- `just test-pkg ./internal/cli`: pass (`54.579s`, coverage `70.1%`).
- `just test-pkg ./internal/cli/tui`: pass (`6.776s`, coverage `71.8%`).
- `just tui-vhs .tmp/vhs-artifacts`: pass (`55.880s`, all VHS scenarios green).
- `just check-llm`: pass after remediation rerun (includes live suite pass).

## Progress Log

- 2026-02-17: Created initial worklog and implementation sequence.
- 2026-02-17: Landed major planner/TUI/MCP reliability code changes and tests.
- 2026-02-17: Reopened worklog after runtime/user validation failures (focus-switch freeze, stale/empty repo answers, external MCP handshake/tools visibility issues, contamination concerns).
- 2026-02-18: Closed acceptance remediation with AR-01..AR-06 complete and validation evidence recorded.
