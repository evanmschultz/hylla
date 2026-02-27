# MCP Client Config Research (Hylla)

## Scope
This document tracks what Hylla needs to configure/support so MCP works cleanly across:
- Codex (OpenAI)
- Claude Code
- Gemini CLI
- Claude Desktop
- Cursor
- VS Code

Date of research pass: 2026-02-21.

## Research Goal
Define:
1. The minimum client config required to connect to Hylla MCP endpoints.
2. How tool selection/filtering works per client (for context-window control).
3. What this implies for Hylla docs/adoption strategy.

---

## Codex (OpenAI)

### What we need to support
- MCP server config in Codex client config (`mcp_servers.<id>...`).
- Per-server tool gating using:
  - `enabled_tools`
  - `disabled_tools`
- Auth/header injection without exposing secrets in prompts, using:
  - `bearer_token_env_var`
  - `env_http_headers`

### How it is used
- Users define one or more Hylla MCP servers in Codex config.
- For lightweight/default usage, they should allow only query tools.
- For dev-heavy usage, they can define a second server profile with broader tools.
- API keys should be passed through env var references (not hardcoded in config files or prompts).

### Practical Hylla doc implication
- Provide two copy-paste Codex examples:
  - `hylla-remote-query` (minimal tools)
  - `hylla-local-dev` (expanded tools)
- Explicitly document env vars expected by Hylla auth middleware.

Sources:
- https://developers.openai.com/codex/config-reference
- https://developers.openai.com/api/docs/guides/tools-connectors-mcp
- https://github.com/openai/codex/pull/9539

---

## Claude Code

### What we need to support
- MCP server registration through Claude Code MCP config flow (`claude mcp add ...`).
- Scope-aware setup (`local`, `project`, `user`) so teams can share or isolate Hylla endpoints.
- Optional tool-search behavior for large MCP toolsets (documented as beta in Claude Code docs).

### How it is used
- Teams can commit project-scoped MCP config (for consistent onboarding).
- Individual developers can keep personal/local variants for different Hylla profiles.
- For large tool catalogs, users can enable:
  - `ENABLE_TOOL_SEARCH=1`
- Claude Code can then discover tools as needed instead of relying on one large static tool list.

### Practical Hylla doc implication
- Provide a Claude Code setup page with:
  - project-scoped query-only server example,
  - user-scoped full local-dev server example,
  - optional tool-search toggle guidance for large installations.
- Document recommended pattern: use multiple Hylla MCP endpoints instead of one all-tools endpoint.

Sources:
- https://docs.anthropic.com/en/docs/claude-code/mcp

---

## Gemini CLI

### What we need to support
- MCP definitions in Gemini CLI `settings.json` under `mcpServers`.
- Both stdio and HTTP MCP transports.
- Tool filtering at:
  - server level: `includeTools`, `excludeTools`
  - global level: `tools.include`, `tools.exclude`
- Auth configuration for remote MCP endpoints (header/API key and OAuth fields where supported by Gemini CLI).

### How it is used
- Users can create one `hylla-remote` server with query-only tools.
- Users can create a separate `hylla-local-dev` server with broader tools.
- Gemini CLI can restrict which tools are visible per server to reduce tool/context noise.
- If include/exclude is not set, Gemini may expose all tools from a server, which increases context load.

### Practical Hylla doc implication
- Provide a first-class Gemini CLI page with:
  - minimal remote query profile example,
  - local-dev profile example,
  - explicit include/exclude tool snippets.
- Strongly recommend profile split + tool filters as default, not optional.

Sources:
- https://github.com/google-gemini/gemini-cli/blob/main/docs/tools/mcp-server.md

---

## Claude Desktop

### What we need to support
- Local MCP setup via `claude_desktop_config.json` (`mcpServers` entries for command/args/env).
- Remote MCP connectors configured in Claude Desktop settings UI (for hosted MCP servers).
- Clear server naming, since users typically choose tools by connector/server identity in UI flows.

### How it is used
- Local development users can run Hylla MCP as a local stdio server.
- Non-dev/hosted users can connect to a remote Hylla MCP endpoint through the Desktop connector flow.
- Since Desktop tooling is UI-driven, clear separation between:
  - `hylla-remote-query`
  - `hylla-local-dev`
  is important for reducing accidental overexposure of tools.

### Practical Hylla doc implication
- Provide two Claude Desktop paths in docs:
  - local config-file setup (developers),
  - remote connector setup (hosted users).
- Include troubleshooting steps for reconnect/restart after config edits.

Sources:
- https://modelcontextprotocol.io/quickstart/user
- https://support.anthropic.com/en/articles/10949351-getting-started-with-local-mcp-servers-in-claude-desktop

---

## Cursor

### What we need to support
- Cursor MCP server registration via workspace/global MCP config (documented in MCP quickstart and Cursor docs).
- Both local stdio and remote URL MCP endpoint patterns.
- Tool visibility control primarily through Cursor’s MCP/tool UI controls (and server separation strategy).

### How it is used
- Teams can check in workspace-level MCP config for shared Hylla defaults.
- Users can keep a personal/global Cursor MCP config for private servers or keys.
- Cursor has introduced dynamic context/discovery behavior, so clean server metadata and descriptions matter.

### Practical Hylla doc implication
- Provide Cursor examples using:
  - `hylla-remote-query`
  - `hylla-local-dev`
- Add a note that Cursor schema/UI evolves quickly and exact field names should be re-validated at implementation time.
- Keep Hylla docs focused on stable concepts:
  - profile split,
  - env-based auth,
  - least-tool default.

Sources:
- https://modelcontextprotocol.io/quickstart/user
- https://cursor.com/changelog/dynamic-context-discovery
- https://cursor.com/docs/context/mcp

---

## VS Code

### What we need to support
- MCP config in `.vscode/mcp.json` (workspace) or user/profile-level MCP configuration.
- MCP transport definitions for stdio and HTTP/SSE servers.
- Input/env injection patterns for secrets and per-user values.
- Tool management through MCP view + chat tool picker, with practical limits when many tools are enabled.

### How it is used
- Repos can commit `.vscode/mcp.json` for a default Hylla setup.
- Individual users can layer profile/user MCP settings for personal endpoints or secrets.
- VS Code can prompt for inputs and map them to env vars, which is useful for API key flow without embedding secrets in source-controlled files.
- Tool visibility can be controlled through config choices and UI tool enablement.

### Practical Hylla doc implication
- Provide a checked-in `.vscode/mcp.json` example for query-only profile.
- Provide an optional user-level full local-dev profile.
- Add a “large toolset” note with guidance to split endpoints by purpose (query vs dev ingest).

Sources:
- https://code.visualstudio.com/docs/copilot/chat/mcp-servers

---

## Cross-Client Adoption Snapshot

| Client | Local MCP | Remote MCP | Tool Filtering Controls | Dynamic Tool Discovery Posture |
|---|---|---|---|---|
| Codex | Yes | Yes | `enabled_tools` / `disabled_tools`; API `allowed_tools` | Moving toward dynamic tool handling in v2-era tooling; re-check at implementation |
| Claude Code | Yes | Yes | Profile/scope strategy + tool search beta option | Strong support direction (`ENABLE_TOOL_SEARCH=1`) |
| Gemini CLI | Yes | Yes | `includeTools` / `excludeTools`, global include/exclude | Strong explicit controls in config model |
| Claude Desktop | Yes | Yes (connector model) | Mostly via connector/server separation + UI selection | UI-centric; less config-granular than CLI clients |
| Cursor | Yes | Yes | Server split + UI controls (schema evolving) | Actively investing in dynamic context/discovery |
| VS Code | Yes | Yes | Config + UI tool management; workspace/user layering | Mature MCP integration, practical tool-count considerations |

### Main conclusion for Hylla adoption
- A profile-scoped multi-endpoint strategy is portable across all six clients now.
- Fine-grained “dynamic load exactly when needed” behavior exists but is not uniform enough yet to be the only strategy.
- Docs should treat dynamic/deferred discovery as optimization, not baseline.

---

## Recommended Hylla Documentation Structure

### 1. Core Concept Page
- Explain Hylla MCP profiles:
  - `query` (default/minimal)
  - `dev` (expanded local tooling)
- Explain why multiple endpoints reduce context load and mistakes.

### 2. Security + Auth Page
- Show env-var based auth patterns per client.
- Explicitly avoid hardcoded API keys in repo files/prompts.

### 3. Client Setup Pages (one page each)
- `Codex`
- `Claude Code`
- `Gemini CLI`
- `Claude Desktop`
- `Cursor`
- `VS Code`

Each page should include:
- Minimal remote query-only example.
- Optional local-dev expanded example.
- Tool-filtering guidance for that client.
- Troubleshooting checklist.

### 4. “Large Toolset” Guidance Page
- Recommend multiple MCP endpoints/servers instead of one giant endpoint.
- Recommend purpose-based tool groups:
  - retrieval
  - local ingest/dev
  - admin/maintenance (if enabled)

### 5. Compatibility Matrix Page
- Keep a living matrix for:
  - transport support (stdio/http/sse),
  - auth patterns,
  - tool filtering capabilities,
  - known caveats by client version.

---

## Implementation-Time Re-Validation Items

Before shipping this feature, re-check:
1. Cursor MCP schema field names and current tool-filter capabilities (docs evolve quickly).
2. Codex dynamic tool behavior/support details for the then-current release channel.
3. Claude Code tool-search beta status and default behavior.
4. VS Code MCP schema/tool limits for the then-current version.

---

## Additional Reference
- MCP tools discovery/update model:
  - https://modelcontextprotocol.io/legacy/concepts/tools#tool-discovery-and-updates
  - https://modelcontextprotocol.io/specification/2025-06-18/server/tools
