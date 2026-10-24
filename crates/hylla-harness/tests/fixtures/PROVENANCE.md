# Fixture provenance (H5 output_mode parsers)

VERBATIM captured stdout of the REAL installed CLIs on a trivial prompt (never invented).
Captured 2026-07-12 on darwin/arm64. Re-capture to refresh; byte drift is expected across
CLI versions — bump the fixture + this header together.

| fixture | harness + version | exact capture command |
|---|---|---|
| `claude_stream_json_hi.jsonl` | Claude Code `2.1.207` | `claude -p "reply with the single word: hi" --output-format stream-json --verbose` |
| `codex_jsonl_hi.jsonl` | `codex-cli 0.144.1` | `codex exec --skip-git-repo-check --json "reply with the single word: hi"` |
| `codex_jsonl_tools.jsonl` | `codex-cli 0.153.4` | `codex exec --skip-git-repo-check --json <prompt: count the lines of probe.txt, then append a line to it>` — captured 2026-09-08 in a scratch dir; the prompt WORDING was not recorded, source artifact `docs/evidence/CODEX_JSONL/probe.jsonl` at commit 54510fe6e (byte-identical) |
| `text_omp_hi.txt` | `omp/16.3.12` | `omp -p --mode text --no-session --model openrouter/openai/gpt-4o-mini "say hi"` |
| `text_claude_hello.txt` | Claude Code `2.1.207` | `claude -p "reply with exactly: hello world" --output-format text` |

Notes:
- The claude stream-json `system/init` line carries a `mcp_servers[]` list reflecting the
  CAPTURE environment (not an isolated run) — its exact set is what the isolation-input
  extraction test asserts. In production the runner seeds a clean profile so this set is
  empty/only-hylla; the parser merely surfaces whatever names are present.
- codex `--json` was captured WITHOUT MCP active, so it is a clean (non-degraded) stream. The
  `#15451` degraded-stream tolerance (malformed/partial lines under active MCP) is exercised by
  synthetic-line unit tests in `codex_jsonl.rs`, not by a captured fixture (that failure mode
  cannot be reproduced headlessly without a provoking MCP config).
- `codex_jsonl_tools.jsonl` is a DIFFERENT stream from `codex_jsonl_hi.jsonl` (0.144.1, no tool
  items): it carries the `item.started`/`item.completed` lifecycle for one `command_execution`
  and one `file_change`, which is what the codex→audit tool-call mapping is proven against.
- omp direct-provider capture required an OpenRouter model (`--model openrouter/...`); the
  bare/subscription path returned a connection error in this environment.
