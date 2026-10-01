# Harness declarations — what Hylla captures, and where it gets weaker

A harness is an external headless CLI agent Hylla launches: `claude -p`,
`codex exec`, `omp -p`, or your own. **Claude Code is the only harness MVP
supports; the `codex_jsonl` and `text` paths below are parsers tested on captured
streams, unproven end to end, and not support.** A declaration
([`HarnessProfile`](../../crates/hylla-harness/src/profile.rs)) describes the
command, its timeout, its auth, and its **output mode** — which of Hylla's
stdout parsers normalizes the run into events.

**Read this as a description of the library, not of a shipped end-to-end
feature.** The spawn path
([`run_admitted`](../../crates/hylla-runtime/src/lib.rs)) is exercised only by
its own tests today; `hylla workflow` validates a definition and spawns
nothing. Everything below is what happens *when a caller drives that path* —
wiring it to a user-facing command is in progress, not done.

**A harness whose stdout format Hylla ships no parser for is designed to still
run; none is proven end to end.** Declare
`output_mode = "text"` and the run spawns, is bounded by its timeout, is
cancelled and reaped the same way, and lands an audit row like any other. You
do not need a parser to use a harness.

**Its transcript is weaker, and this is the tradeoff to understand before you
declare one.** In `text` mode the whole stdout is folded into ONE terminal
result — every line accumulated and joined, with no `Init`, no per-tool-call,
no per-tool-result and no token-usage events
([`parse/text.rs`](../../crates/hylla-harness/src/parse/text.rs)).

**The structured modes are not equivalent to each other.** Only
`claude_json` normalizes tool activity: its `tool_use` and `tool_result`
content blocks become per-call events
([`parse/claude_json.rs`](../../crates/hylla-harness/src/parse/claude_json.rs)).
`codex_jsonl` normalizes `thread.started`, agent messages, usage and the
terminal turn only — a codex `item.completed` of kind `command_execution`,
`mcp_tool_call` or `file_change` is preserved verbatim in the transcript as a
raw event and is never broken out into a call
([`parse/codex_jsonl.rs`](../../crates/hylla-harness/src/parse/codex_jsonl.rs)).
**So for per-call capture the gradient is `claude_json`, then `codex_jsonl` and
`text` together: neither of the latter two tells you which tools that agent
called.**

## What is captured for audit

Every terminal run — success *and* failure — is promoted to `audit.db` before
its isolated run directory is deleted, under a crash-safe pending marker
([`promote.rs`](../../crates/hylla-harness/src/promote.rs)). What lands:

| Where | What | `claude_json` | `codex_jsonl` | `text` |
|---|---|---|---|---|
| `runs` row | run/workflow/agent id, run kind, step key, harness, model, start + end ms, outcome, usage JSON | present | present | present; `usage_json` is `{}` (no usage events) |
| `runs.transcript_xxh64` | xxHash64 of the raw stdout transcript bytes, taken before promotion | present | present | present |
| `tool_calls` rows | one per tool call: name, args JSON, result **digest** and byte length, error flag | one row per `tool_use` block | **empty — tool activity stays raw, never a `ToolCall` event** | **empty — no tool-call events exist** |

Two limits apply in **every** mode. Tool *results* are stored as a digest plus
a byte count, never the payload. And the run directory holding the verbatim
`transcript.ndjson` is removed once promotion succeeds, so the hash is what
survives — it fingerprints a transcript, it does not reproduce it. Both digests
are non-cryptographic (xxHash64 for the transcript, SipHash for tool results):
they detect accidental change and support dedup, and they are **not**
tamper-evidence against someone who can edit the stored value.

Three declared fields do not survive the spawn path as written: `cwd`,
`mcp_seed` and `config_dir` are overwritten before use — cwd resolves to the
seeded workspace, and the minted lagom seed and per-run config directory
replace whatever the declaration named. Declare them if you like; they are not
honoured.

## Builtin tools and the server-boundary record

Hylla's MCP server can only see what is asked of it, and a harness's
**builtin** file, shell and search tools never reach it. There is no durable
server-boundary record of tool calls today at all: the MCP server's audit
surface is read-only query tools over rows written by run promotion, and a
server-side write of its own call stream is planned work. So a per-call record
of builtin activity can come only from the harness's own stdout — which
`codex_jsonl` and `text` do not break out. Keeping an agent's authority narrow
(see [`../lagom/`](../lagom/)) is therefore the control that holds regardless
of transcript quality.

## Roadmap

Exposing the capture surface — so a user can *describe* a new harness's stdout
and get a structured stream from it, rather than choosing between a shipped
parser and `text` — is roadmap work, well after MVP. Until then: a parser is
never a precondition for running a harness, and `text` is the honest floor.
