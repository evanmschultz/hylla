# Harness declarations — what Hylla captures, and where it gets weaker

A harness is an external headless CLI agent Hylla launches: `claude -p`,
`codex exec`, `omp -p`, or your own. A declaration
([`HarnessProfile`](../../crates/hylla-harness/src/profile.rs)) describes the
command, its isolation seed, its timeout, its auth, and its **output mode** —
which of Hylla's stdout parsers normalizes the run into events.

**A harness whose stdout format Hylla ships no parser for still runs.** Declare
`output_mode = "text"` and the run spawns, is bounded by its timeout, is
cancelled and reaped the same way, and lands an audit row like any other. You
do not need a parser to use a harness.

**Its transcript is weaker, and this is the tradeoff to understand before you
declare one.** In `text` mode the whole stdout is folded into ONE terminal
result — every line accumulated and joined, with no `Init`, no per-tool-call,
no per-tool-result and no token-usage events
([`parse/text.rs`](../../crates/hylla-harness/src/parse/text.rs)). The
structured modes (`claude_json`, `codex_jsonl`) emit one event per line, so
they yield a per-call audit stream; `text` yields a single blob and a
success/failure verdict derived from the exit code. **Nothing tells you which
tools that agent called.**

## What is captured for audit

Every terminal run — success *and* failure — is promoted to `audit.db` before
its isolated run directory is deleted, under a crash-safe pending marker
([`promote.rs`](../../crates/hylla-harness/src/promote.rs)). What lands:

| Where | What | `text` mode |
|---|---|---|
| `runs` row | run/workflow/agent id, run kind, step key, harness, model, start + end ms, outcome, usage JSON | present; `usage_json` is `{}` (no usage events) |
| `runs.transcript_xxh64` | xxHash64 of the raw stdout transcript bytes, taken before promotion | present |
| `tool_calls` rows | one per tool call in the stream: name, args JSON, result **digest** and byte length, error flag | **empty — no tool-call events exist** |

Two limits apply in **every** mode. Tool *results* are stored as a digest plus
a byte count, never the payload. And the run directory holding the verbatim
`transcript.ndjson` is removed once promotion succeeds, so the hash is what
survives — it proves a transcript's bytes, it does not reproduce them.

## Builtin tools are invisible to the server-boundary record

Hylla's MCP server can only record what is asked of it. A harness's **builtin**
file, shell and search tools never reach that server, so they leave no
server-side row — whatever harness you declare and whatever output mode it
uses. A per-call record of builtin activity can come only from the harness's
own stdout, which is exactly what `text` mode does not break out. Keeping an
agent's authority narrow (see [`../lagom/`](../lagom/)) is therefore the
control that holds regardless of transcript quality.

## Roadmap

Exposing the capture surface — so a user can *describe* a new harness's stdout
and get a structured stream from it, rather than choosing between a shipped
parser and `text` — is roadmap work, well after MVP. Until then: a parser is
never a precondition for running a harness, and `text` is the honest floor.
