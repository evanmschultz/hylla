VERDICT: SUPPORTED — research question resolved with a reproducible handshake capture (supported = the determination exists and is evidenced; it is NOT a positive model-delivery claim).

# KL-R — live MCP delivery contract (claude-code 2.1.270 x hylla serve / rmcp 2.1.0)

Access date for all web sources: 2026-09-14. Graphify calls: 3 (2x `graphify query`, 1x `graphify explain HyllaServer`). Pre-/post-run `git status --short` identical (pre-existing 3 M + 6 ?? paths, none mine). No production edit. No socket bound by me.

## 1. Pairing (versioned)
- Harness: `/Users/evanschultz/.local/bin/claude`, `claude --version` -> "2.1.270 (Claude Code)". Initialize `clientInfo.version` = "2.1.270".
- Auth: `claude auth status --json` (identifying fields stripped) -> "authMethod": "claude.ai", "apiProvider": "firstParty", "subscriptionType": "max". stream-json init `apiKeySource` = "none". No ANTHROPIC_API_KEY / ANTHROPIC_AUTH_TOKEN in env (rg count 0); also `env -u ANTHROPIC_API_KEY` in the invocation.
- SDK: `Cargo.lock:4319-4320` `name = "rmcp"` / `version = "2.1.0"`; workspace `Cargo.toml:69` `rmcp = { version = "2.1", features = ["server", "transport-io"] }`.
- Server binary: `/private/tmp/hylla-gate/release/hylla` (target/release/hylla symlink, `hylla 0.1.0`, mtime Sep 6). CAVEAT (MINOR): built before the current dirty tree (`crates/hylla-mcp/src/lib.rs` M); the response below is from that binary, not current bytes. Current bytes `crates/hylla-mcp/src/lib.rs:707-759` override only `call_tool`/`list_tools` (no `get_info`), consistent with the observed default `serverInfo` {"name":"rmcp","version":"2.1.0"}.
- MCP_PROTOCOL_NEGOTIATION / MCP_SDK_GENERATION: unset (env name scan shows only CLAUDECODE, CLAUDE_CODE_ENTRYPOINT, both unset in the invocation).

## 2. ORACLE — literal initialize capture
Instrument: pipe-only pass-through shim `scratchpad/klrx/shim.py` between the REAL harness and the REAL `hylla serve` (not an echo peer; it forwards bytes and logs each newline frame by direction). Recogniser: `scratchpad/klrx/parse.py` — JSON parse per frame, select the single client->server `method=="initialize"`, correlate server->client response by equal JSON-RPC `id`, exact JSON-pointer lookup, prints `<MISSING>` for absent keys and python type for present ones; exits 0 only for exactly 1 request + exactly 1 id-matched response.

Exact invocation (run 2026-09-15T00:08Z, S=/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/klrx; mcp2.json = one stdio server "hylla": `python3 -B $S/shim.py <log> /private/tmp/hylla-gate/release/hylla --config /Users/evanschultz/Developer/hylla/hylla/main/.codex/hylla-researcher.toml serve`, env HYLLA_DATA_DIR=$S/data):

```
S=/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/klrx; cd $S && env -u CLAUDECODE -u CLAUDE_CODE_ENTRYPOINT -u ANTHROPIC_API_KEY claude -p --output-format stream-json --verbose --max-turns 1 --mcp-config "$(jq -c --arg w "$S/wire3.jsonl" '.mcpServers.hylla.args[2]=$w' $S/mcp2.json)" --strict-mcp-config "Reply with exactly the word ACK and nothing else." | jq -c 'select(.type=="result" or .subtype=="init") | {type,subtype,session_id,mcp_servers,result}'; echo "EXIT=${pipestatus[1]}"; python3 -B $S/parse.py $S/wire3.jsonl; echo "PARSE_EXIT=$?"
```
The log path must be fresh (shim appends). Results: claude EXIT=0; init `mcp_servers` [{"name":"hylla","status":"connected"}]; session_id 00ab1a6e-4073-4e4c-b351-7f9a2ec15260; result "ACK"; PARSE_EXIT=0; `initialize_requests=1`, `matching_responses_by_id=1 id=0`; raw log sha256 9bee3ce383d03f5634cfe8e983df206cecdddd9684b7a58b666c5a01d8e2d816 (retained at $S/wire3.jsonl). An identical earlier run (wire2.jsonl, session a34297c5-...) gave the same values. A first run without `--config` failed server-side (`corpus was opened vector-less; declare models.embed_content.embedding_dim`, status "failed") — not counted.

REQUEST_RAW (client = harness):
`{"id": 0, "jsonrpc": "2.0", "method": "initialize", "params": {"capabilities": {"elicitation": {}, "roots": {"listChanged": true}}, "clientInfo": {"description": "Anthropic's agentic coding tool", "name": "claude-code", "title": "Claude Code", "version": "2.1.270", "websiteUrl": "https://claude.com/claude-code"}, "protocolVersion": "2025-11-25"}}`
- /params/protocolVersion = "2025-11-25" (str)
- /params/capabilities = {"elicitation": {}, "roots": {"listChanged": true}} (dict)
- /params/capabilities/experimental = <MISSING>
- /params/capabilities/sampling = <MISSING>

RESPONSE_RAW (server = hylla/rmcp):
`{"id": 0, "jsonrpc": "2.0", "result": {"capabilities": {"tools": {}}, "protocolVersion": "2025-11-25", "serverInfo": {"name": "rmcp", "version": "2.1.0"}}}`
- /result/protocolVersion = "2025-11-25" (str)
- /result/capabilities = {"tools": {}} (dict)
- /result/capabilities/experimental = <MISSING>
- /result/capabilities/experimental/claude~1channel = <MISSING>
Following frames: client `notifications/initialized`, client `tools/list` id 1, server response id 1.

### Compatibility determination
Candidate exchange: Claude Code "channels" — server->client JSON-RPC notification `notifications/claude/channel`.
- Endpoint that must SUPPORT it: the CLIENT (Claude Code) must consume the notification and inject it into the model turn. The harness advertises NO client capability for this in initialize (`/params/capabilities/experimental` MISSING). Per primary docs (below) the listener is registered by the SERVER's declaration plus a per-session CLI opt-in, not by a client capability key — so client support is not observable from the handshake and is NOT claimed; that is KL-P's measurement.
- Server-side precondition: docs require server `capabilities.experimental['claude/channel']` = `{}`. Current hylla response: MISSING. => With the tested pairing as built, the harness would not register hylla as a channel; the candidate exchange is NOT currently registrable. Server advertisement (even once added) is not harness-support evidence.
- Protocol revision: negotiated "2025-11-25", i.e. not 2026-07-28, which docs say cannot carry channel messages. rmcp 2.1.0 `src/model.rs:162` `pub const V_2026_07_28` exists and `:167` `pub const LATEST: Self = Self::V_2025_11_25;` — KL-P must keep MCP_PROTOCOL_NEGOTIATION unset (or `legacy`).
- SDK expressibility (compile-surface only, not behaviour): rmcp 2.1.0 `src/model/capabilities.rs:339` `pub struct ServerCapabilities {` with `:341` `pub experimental: Option<ExperimentalCapabilities>,` (`:10` `pub type ExperimentalCapabilities = BTreeMap<String, JsonObject>;`); `src/model.rs:3657-3667` `ServerNotification` union ends `| CustomNotification;`, `:748-750` `pub struct CustomNotification { pub method: String, pub params: Option<Value>,`; `src/service.rs:592` `pub async fn send_notification(&self, notification: R::Not)`.
- Sampling (server->client request) is NOT a candidate for this pairing: `/params/capabilities/sampling` MISSING in this capture (scoped to this version/invocation; not a universal absence claim).

## 3. GUARD — wire direction, identity, addressing, reply (PRIMARY docs, unpinned live pages)
Sources (PRIMARY, Anthropic): https://code.claude.com/docs/en/channels-reference "Channels reference"; https://code.claude.com/docs/en/channels "Push events into a running session with channels"; https://code.claude.com/docs/en/mcp "Push messages with channels"/"MCP client runtimes". MAJOR limitation: these are current live pages, not version-pinned to 2.1.270; they cite gates (v2.1.232 runtime, v2.1.234 relay) that 2.1.270 postdates. Behavioural truth for 2.1.270 is routed to KL-P.
- Direction/method: "Emit `notifications/claude/channel` events when something happens"; "Your server emits `notifications/claude/channel` with two params" — `content` string, `meta` Record<string,string>, "Keys must be identifiers: letters, digits, and underscores only. Keys containing hyphens or other characters are silently dropped."
- Transport: "Connect over [stdio transport]"; "Connect to Claude Code over stdio (Claude Code spawns this process)".
- Capability: "`capabilities.experimental['claude/channel']` | `object` | Required. Always `{}`. Presence registers the notification listener."
- Opt-in: "Being in `.mcp.json` isn't enough to push messages: a server also has to be named in `--channels`." "During the research preview, custom channels aren't on the approved allowlist. Use `--dangerously-load-development-channels` to test locally." Example: "claude --dangerously-load-development-channels server:webhook". "Neither `--channels` nor `--dangerously-load-development-channels` appears in `claude --help` while the feature is in preview." (Observed: `claude --help | rg -i channel` no hits; a `-p` run with `--dangerously-load-development-channels server:hylla` exited 0, server "connected", result "ACK" — flag accepted; registration NOT observed and not expected since server lacks the capability.)
- Auth/plan: "They require Anthropic authentication through claude.ai or a Console API key"; "Pro and Max users without an organization skip these checks entirely". (Account is claude.ai max; org membership not inspected -> channelsEnabled applicability UNVERIFIED.)
- Session identity: "the event arrives in the session you already have open"; "Events only arrive while the session is open". Identity = the single stdio pipe between one claude process and the `hylla serve` child it spawned (observed child_pid in shim META, session_id in stream-json init).
- Addressing: no per-message recipient field in the protocol; addressing is by WHICH server process writes. `<channel source="...">` — "The `source` attribute is set automatically from your server's configured name"; routing context via `meta` attributes. So the board must route to the specific `hylla serve` process bound to the target session.
- Delivery semantics: "Claude Code doesn't acknowledge notifications. ... If the session hasn't loaded your server as a channel, or the organization policy blocks it, Claude Code drops the events silently and returns no error to your server." "If several notifications arrive while Claude is busy, they're delivered together on the next turn". => transport write success is not delivery (supports KL-P ORACLE design).
- Reply: "expose a standard MCP tool that Claude can call to send messages back. Nothing about the tool registration is channel-specific." i.e. client->server `tools/call`; hylla already advertises `tools: {}`.
- Print mode: "When you run channels in non-interactive mode with `-p`, tools that need terminal input ... are disabled".
- Runtime: "On Claude Code v2.1.232 or later, Claude Code uses the v2 runtime." "Doesn't register a channel server that connects on the newer revision, because that revision can't carry channel messages." "It asks stdio servers only if you set `MCP_PROTOCOL_NEGOTIATION` to `auto`".

## 4. GUARD — harness executable + subscription invocation for KL-P
- Executable: `/Users/evanschultz/.local/bin/claude` 2.1.270, claude.ai subscription (apiKeySource "none"); production default `crates/hylla-harness/src/defaults.rs:85-93` `cmd: "claude"`, headless_cmd `-p --output-format stream-json --verbose`, `:105` `auth_mode: AuthMode::Subscription`; adapter `crates/hylla-harness/src/adapters/claude.rs:94-108` appends `--settings <run>/claude/settings.json --mcp-config <run>/claude/mcp.json --strict-mcp-config`, user args, prompt last.
- Production-shaped subscription invocation VERIFIED (section 2 command). For a still-running multi-exchange session KL-P needs the process to outlive one result: candidate `env -u CLAUDECODE -u CLAUDE_CODE_ENTRYPOINT -u ANTHROPIC_API_KEY claude -p --input-format stream-json --output-format stream-json --verbose --mcp-config <cfg> --strict-mcp-config --dangerously-load-development-channels server:hylla` (help: `--input-format` "stream-json" (realtime streaming input)). UNVERIFIED — this stream-json-input variant was NOT executed here.
- Gotcha (MINOR): `--mcp-config <configs...>` is variadic; a prompt placed directly after it is consumed as a config path (observed: "MCP config file not found: .../Reply with exactly the word ACK and nothing else."). Put `--strict-mcp-config` (or another flag) between it and the prompt — the production adapter already does.

## 5. Findings
- BLOCKING (for KL-P, fork to orchestrator): KL-P cannot measure delivery with the production server as built — `/result/capabilities/experimental/claude~1channel` is MISSING and hylla has no seam emitting `notifications/claude/channel`. KL-P forbids production edits and standalone server frameworks, and its unknowns say to stop and have the parent plan the real change. Orchestrator must choose: (a) plan a minimal production seam (declare experimental capability + send CustomNotification + reply tool) under the repo gate before KL-P, or (b) authorize a scratch rmcp 2.1.0 server for the capability measurement only.
- MAJOR: Primary docs are unpinned live pages; no 2.1.270-pinned text exists that I could retrieve. Channels are "research preview" — "the `--channels` flag syntax and protocol contract may change".
- MAJOR: Production adapter shape (`-p` + prompt argv, single result then exit) does not keep a running session for multiple board exchanges; the long-lived invocation above is unverified.
- MINOR: Captured server binary predates the dirty tree (see §1).
- MINOR: `organization` / `channelsEnabled` applicability not inspected (identifying fields deliberately not read).
- MINOR (process): shared scratch dir `scratchpad/klr/` held a prior, outcome-less KL-R attempt; my first Write overwrote its `klr/shim.py` before I noticed. I then worked only in `scratchpad/klrx/` and did not use that prior attempt's artifacts or verdict. Also: the harness itself reported `messaging_socket_path` "/tmp/cc-socks/<pid>.sock" (a Unix socket Claude Code creates); I bound nothing.
- No mid-session instruction to prefer shell over built-in tools was received.

## 6. SELF-AUDIT
| Claim | Backing call |
|---|---|
| claude 2.1.270 at ~/.local/bin | `which -a claude; claude --version` |
| subscription auth, no API key env | `claude auth status --json`/jq; `env | rg -c`; init apiKeySource |
| rmcp 2.1.0 lock | Read Cargo.lock:4312-4336; rg Cargo.toml |
| request/response values, exit codes, sha | capture run wire3 + parse.py output |
| first run server failure reason | direct `hylla serve` stderr run |
| rmcp LATEST / V_2026_07_28 / experimental / CustomNotification / send_notification | rg over rmcp-2.1.0 src (two calls) |
| hylla has no get_info override | Read lib.rs:705-809 |
| adapter argv / defaults | Read claude.rs:1-160; Read defaults.rs:83-106 |
| channels doc quotes | WebFetch channels-reference (+Read saved output 40-99, 192-271, rg), WebFetch channels, WebFetch mcp |
| flags hidden from help; --input-format text | `claude --help | rg` (two calls) |
| dev flag accepted in -p | run B output EXIT=0 |
| variadic --mcp-config gotcha | failed run output |
| git status unchanged | `git status --short` before and after |
| org channelsEnabled applicability | UNVERIFIED |
| stream-json input long-lived invocation works | UNVERIFIED |
| client-side delivery to model | NOT CLAIMED -> KL-P |
