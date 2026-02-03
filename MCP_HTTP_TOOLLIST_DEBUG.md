# MCP HTTP Tool List Debug Log

Start time: 2026-02-02

## Scope / Constraints
- HTTP-only MCP (no stdio/SSE).
- Only touch MCP-related code.
- Track all actions here before/after each step.
- No FINDINGS.md work until MCP tool list works in Codex.

## Hypotheses
1) Codex expects standard HTTP endpoints (`/mcp/initialize`, `/mcp/tools/list`, etc.), but mcp-go streamable HTTP only
   serves `/mcp` JSON-RPC.
2) Session or stateless mismatch causes Codex to fail tool discovery.
3) MCP protocol version mismatch or missing capabilities in initialize response.

## Plan
1) Stop all running Hylla/Dgraph services and clean state.
2) Research mcp-go docs/issues + MCP spec for HTTP endpoint expectations.
3) Inspect Hylla MCP wiring for transport behavior.
4) Implement MCP-only fix (HTTP endpoints / stateless / capabilities) while staying HTTP-only.
5) Run `just check` to verify.
6) Restart services, verify Codex tool discovery.
7) Only then proceed with FINDINGS.md exploration.

## Action Log
- [x] Stopped Hylla MCP process (no listener on :8090)
- [x] Stopped Dgraph + Ratel containers
- [x] Cleaned Dgraph state
- [x] Researched mcp-go + MCP spec HTTP endpoints
- [x] Inspected Hylla MCP code paths
- [x] Implemented MCP HTTP tool discovery fix (remove stateless mode to return session ID)
- [x] Added MCP HTTP request logging (trace initialize/tools/list hits)
- [x] Added OAuth discovery endpoints to satisfy Codex handshake
- [x] Added OAuth discovery prefix handlers for `/.well-known/oauth-authorization-server/*` paths
- [x] Gated OAuth discovery behind `mcp.auth_mode` (default none for OSS)
- [x] Added JSON-RPC method logging for MCP HTTP POST requests
- [x] Limited response recording to POST requests to avoid GET streaming failures
- [x] Added MCP server hooks to log request lifecycle (before/success/error)
- [x] `just check-llm` passes
- [ ] Verified Codex `/mcp` shows tools
- [ ] Proceed to FINDINGS.md

## Notes (Research)
- mcp-go streamable HTTP returns `Mcp-Session-Id` header only when the session ID is non-empty.
- `WithStateLess(true)` uses `StatelessSessionIdManager`, which generates **empty** session IDs, so no
  `Mcp-Session-Id` header is returned on initialize.
- Codex likely expects a session ID and won’t proceed to tools/list without one.
- mcp-go default is `StatelessGeneratingSessionIdManager` (generates IDs, no server state). That should satisfy Codex
  while keeping HTTP-only.
- If Codex still fails to send `initialize`, likely causes are environment-level:
  - IPv4/IPv6 mismatch for `localhost`.
  - HTTP proxy env variables intercepting `localhost`.
  - Codex handshake cache (needs restart after MCP comes up).
- Added HTTP request logs to verify whether Codex is reaching `/mcp` at all.
