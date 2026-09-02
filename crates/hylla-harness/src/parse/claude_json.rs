//! Claude Code `--output-format stream-json` parser.
//!
//! Wire form: newline-delimited JSON, one event object per line, each externally
//! tagged by a top-level `type`. Recognized types → normalized
//! [`RunEvent`]s:
//! - `system` / `subtype:"init"` → [`RunEvent::Init`] (`session_id`, `model`) and
//!   captures `mcp_servers[].name` as the isolation-verification set (see
//!   [`ClaudeJsonParser::mcp_servers`]).
//! - `assistant` → one event per `message.content[]` block: `text` →
//!   [`RunEvent::AssistantText`], `tool_use` → [`RunEvent::ToolCall`]; any other
//!   block kind (e.g. `thinking`) is preserved as [`RunEvent::Raw`] (never
//!   dropped).
//! - `user` → `tool_result` blocks → [`RunEvent::ToolResult`]; other user
//!   content → [`RunEvent::Raw`].
//! - `result` → [`RunEvent::Result`] (`result` text + `is_error`) and, when a
//!   `usage` object is present, a [`RunEvent::Usage`]; marks the terminal event.
//!
//! Anything unrecognized — an unknown `type`, a malformed field, a non-JSON
//! line — is preserved verbatim as [`RunEvent::Raw`] and parsing continues.

use serde_json::Value;

use super::{fold_usage, raw_event, structured_status};
use crate::outcome::{RunEvent, RunOutcome, Usage};
use crate::spawn::LineParser;

/// Stateful accumulator for a claude stream-json stdout stream. Construct with
/// [`Default`], drive with [`Self::push_line`], consume with [`Self::finalize`].
#[derive(Debug, Default)]
pub struct ClaudeJsonParser {
    events: Vec<RunEvent>,
    /// Rolled-up usage (from the terminal `result` line's `usage`).
    usage: Option<Usage>,
    /// Loaded-MCP-server names from the `system/init` line.
    mcp_servers: Vec<String>,
    /// Final `result` text, when the terminal line carried one.
    result_text: Option<String>,
    /// A terminal `result` line was seen.
    saw_result: bool,
    /// The terminal `result` line was flagged errored.
    result_is_error: bool,
}

impl ClaudeJsonParser {
    /// Loaded-MCP-server names announced by the `system/init` line, in wire
    /// order — the runner's isolation-verification input. Empty until an init
    /// line is seen (or if it carried no `mcp_servers`).
    #[must_use]
    pub fn mcp_servers(&self) -> &[String] {
        &self.mcp_servers
    }

    /// Feed one raw stdout line; append the normalized event(s) it maps to.
    pub fn push_line(&mut self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            self.events.push(raw_event(line));
            return;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("init") => {
                self.push_init(&v);
            }
            Some("assistant") => self.push_message_content(&v, /* is_user */ false),
            Some("user") => self.push_message_content(&v, /* is_user */ true),
            Some("result") => self.push_result(&v),
            // Recognized transport but no normalized mapping (`system` non-init,
            // future types): preserve verbatim rather than guess.
            _ => self.events.push(RunEvent::Raw { value: v }),
        }
    }

    /// `system/init`: emit [`RunEvent::Init`] and capture the MCP-server set.
    fn push_init(&mut self, v: &Value) {
        let session_id = v
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let model = v.get("model").and_then(Value::as_str).map(str::to_string);
        if let Some(servers) = v.get("mcp_servers").and_then(Value::as_array) {
            self.mcp_servers = servers
                .iter()
                .filter_map(|s| s.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
        }
        self.events.push(RunEvent::Init { session_id, model });
    }

    /// `assistant`/`user` message: fan out `message.content[]` blocks.
    fn push_message_content(&mut self, v: &Value, is_user: bool) {
        let Some(blocks) = v
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            // No content array (unexpected shape) — preserve the whole line.
            self.events.push(RunEvent::Raw { value: v.clone() });
            return;
        };
        for block in blocks {
            self.push_block(block, is_user);
        }
    }

    /// One content block → its normalized event (or Raw).
    fn push_block(&mut self, block: &Value, is_user: bool) {
        match block.get("type").and_then(Value::as_str) {
            Some("text") if !is_user => {
                let text = block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.events.push(RunEvent::AssistantText { text });
            }
            Some("tool_use") if !is_user => {
                self.events.push(RunEvent::ToolCall {
                    id: block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    name: block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    input: block.get("input").cloned().unwrap_or(Value::Null),
                });
            }
            Some("tool_result") if is_user => {
                self.events.push(RunEvent::ToolResult {
                    id: block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    output: block.get("content").cloned().unwrap_or(Value::Null),
                    is_error: block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                });
            }
            // `thinking`, `redacted_thinking`, or a block in the "wrong"
            // role — preserve verbatim (fail-loud, never dropped).
            _ => self.events.push(RunEvent::Raw {
                value: block.clone(),
            }),
        }
    }

    /// Terminal `result` line: emit [`RunEvent::Result`] (+ [`RunEvent::Usage`])
    /// and record terminal state for status computation.
    fn push_result(&mut self, v: &Value) {
        self.saw_result = true;
        self.result_is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        self.result_text = v.get("result").and_then(Value::as_str).map(str::to_string);
        if let Some(usage) = v.get("usage").and_then(Value::as_object) {
            let u = Usage {
                input_tokens: usage
                    .get("input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                output_tokens: usage
                    .get("output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                cache_read_tokens: usage.get("cache_read_input_tokens").and_then(Value::as_u64),
                cache_write_tokens: usage
                    .get("cache_creation_input_tokens")
                    .and_then(Value::as_u64),
            };
            fold_usage(&mut self.usage, &u);
            self.events.push(RunEvent::Usage { usage: u });
        }
        self.events.push(RunEvent::Result {
            text: self.result_text.clone(),
            is_error: self.result_is_error,
        });
    }

    /// Fold into a terminal [`RunOutcome`] (offline path; content-level status).
    #[must_use]
    pub fn finalize(self, exit_code: Option<i32>, duration_ms: u64) -> RunOutcome {
        let status = structured_status(exit_code, self.saw_result, self.result_is_error);
        RunOutcome {
            status,
            exit_code,
            events: self.events,
            usage: self.usage,
            result_text: self.result_text,
            duration_ms,
            // Offline fold over a captured stdout stream — no live child, so
            // there is no stderr to attribute to one.
            stderr: crate::outcome::CapturedStderr::default(),
        }
    }
}

impl LineParser for ClaudeJsonParser {
    /// Live path: fold one line and return only the events it produced (drained
    /// out of the internal buffer, so the spawn engine owns them without
    /// duplication). The terminal [`RunEvent::Result`]/[`RunEvent::Usage`] are
    /// emitted inline on the `result` line, so `finish` has nothing to flush.
    fn parse_line(&mut self, line: &str) -> Vec<RunEvent> {
        let before = self.events.len();
        self.push_line(line);
        self.events.split_off(before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::OutcomeStatus;
    use pretty_assertions::assert_eq;

    const FIXTURE: &str = include_str!("../../tests/fixtures/claude_stream_json_hi.jsonl");

    /// Drive the real captured claude stream-json fixture through a fresh parser.
    fn parse_fixture() -> ClaudeJsonParser {
        let mut p = ClaudeJsonParser::default();
        for line in FIXTURE.lines() {
            p.push_line(line);
        }
        p
    }

    #[test]
    fn fixture_init_yields_exact_mcp_server_set() {
        let p = parse_fixture();
        assert_eq!(
            p.mcp_servers(),
            &[
                "plugin:context7:context7".to_string(),
                "plugin:playwright:playwright".to_string(),
                "hylla".to_string(),
                "graphify".to_string(),
            ]
        );
    }

    #[test]
    fn fixture_parses_to_expected_typed_events() {
        let live = parse_fixture();
        // init, (thinking→Raw), assistant text "hi", usage, result.
        let evs = &live.events;
        assert!(matches!(evs[0], RunEvent::Init { .. }));
        match &evs[0] {
            RunEvent::Init { session_id, model } => {
                assert_eq!(session_id, "a3aa9250-5a8e-4091-8e32-7e2f3264fb1f");
                assert_eq!(model.as_deref(), Some("claude-fable-5"));
            }
            other => panic!("expected Init, got {other:?}"),
        }
        // The empty `thinking` block is preserved as Raw, not dropped.
        assert!(evs.iter().any(|e| matches!(e, RunEvent::Raw { .. })));
        assert!(evs.iter().any(|e| matches!(
            e,
            RunEvent::AssistantText { text } if text == "hi"
        )));
        assert!(evs.iter().any(|e| matches!(e, RunEvent::Usage { .. })));
        assert!(matches!(
            evs.last(),
            Some(RunEvent::Result { text: Some(t), is_error: false }) if t == "hi"
        ));
    }

    #[test]
    fn fixture_finalizes_success_with_rolled_up_usage() {
        let outcome = parse_fixture().finalize(Some(0), 4832);
        assert_eq!(outcome.status, OutcomeStatus::Success);
        assert_eq!(outcome.exit_code, Some(0));
        assert_eq!(outcome.result_text.as_deref(), Some("hi"));
        let u = outcome.usage.expect("usage rolled up from result line");
        assert_eq!(u.input_tokens, 2);
        assert_eq!(u.output_tokens, 14);
        assert_eq!(u.cache_read_tokens, Some(0));
        assert_eq!(u.cache_write_tokens, Some(39172));
    }

    #[test]
    fn malformed_line_becomes_raw_and_parsing_continues() {
        let mut p = ClaudeJsonParser::default();
        p.push_line("{ this is not json");
        p.push_line(r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#);
        let outcome = p.finalize(Some(0), 1);
        assert!(matches!(outcome.events[0], RunEvent::Raw { .. }));
        assert_eq!(outcome.status, OutcomeStatus::Success);
        assert_eq!(outcome.result_text.as_deref(), Some("ok"));
    }

    #[test]
    fn unknown_type_is_preserved_as_raw() {
        let mut p = ClaudeJsonParser::default();
        p.push_line(r#"{"type":"stream_event","x":1}"#);
        let outcome = p.finalize(Some(0), 1);
        assert_eq!(
            outcome.events[0],
            RunEvent::Raw {
                value: serde_json::json!({ "type": "stream_event", "x": 1 })
            }
        );
        // No terminal result ⇒ structure required but absent ⇒ SchemaInvalid.
        assert_eq!(outcome.status, OutcomeStatus::SchemaInvalid);
    }

    /// Synthetic (NOT a captured fixture) minimal lines exercising the tool_use
    /// / tool_result mapping the "hi" fixture never triggers — the shapes are
    /// the documented claude stream-json protocol.
    #[test]
    fn synthetic_tool_use_and_tool_result_map_to_typed_events() {
        let mut p = ClaudeJsonParser::default();
        p.push_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"path":"a.rs"}}]}}"#,
        );
        p.push_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"bytes","is_error":false}]}}"#,
        );
        let outcome = p.finalize(Some(0), 1);
        assert_eq!(
            outcome.events[0],
            RunEvent::ToolCall {
                id: "t1".to_string(),
                name: "Read".to_string(),
                input: serde_json::json!({ "path": "a.rs" }),
            }
        );
        assert_eq!(
            outcome.events[1],
            RunEvent::ToolResult {
                id: "t1".to_string(),
                output: serde_json::json!("bytes"),
                is_error: false,
            }
        );
    }

    #[test]
    fn errored_result_finalizes_failed() {
        let mut p = ClaudeJsonParser::default();
        p.push_line(r#"{"type":"result","subtype":"error","is_error":true,"result":"boom"}"#);
        let outcome = p.finalize(Some(0), 1);
        assert_eq!(outcome.status, OutcomeStatus::Failed);
    }
}
