//! Codex `exec --json` JSONL parser.
//!
//! Wire form: JSONL, one event object per line, externally tagged by `type`.
//! Recognized types → normalized [`RunEvent`]s:
//! - `thread.started` → [`RunEvent::Init`] (`session_id` = `thread_id`; codex
//!   reports no model on this line, so `model = None`).
//! - `item.completed` with `item.type == "agent_message"` →
//!   [`RunEvent::AssistantText`] (its `text` is also the running result text).
//!   Any other `item.type` (`reasoning`, `command_execution`, `mcp_tool_call`,
//!   `file_change`, …) is preserved as [`RunEvent::Raw`].
//! - `turn.completed` → [`RunEvent::Usage`] (`cached_input_tokens` →
//!   `cache_read_tokens`) + a terminal [`RunEvent::Result`]; marks success.
//! - `turn.failed` / `error` → terminal [`RunEvent::Result`] flagged errored.
//! - `turn.started` and any other control line → [`RunEvent::Raw`] (preserved).
//!
//! # `#15451` degraded-stream tolerance
//! Under active MCP, codex `--json` (+`--output-schema`) can emit partial or
//! garbled lines and may DROP the `turn.completed` terminal event. This parser
//! never errors on such input: a non-JSON / malformed line becomes
//! [`RunEvent::Raw`], and a stream that produced an `agent_message` but no
//! `turn.completed` still finalizes as [`OutcomeStatus::Success`](crate::outcome::OutcomeStatus::Success)
//! (the agent answer is the terminal signal). Only a stream with NO usable
//! terminal signal at all falls through to `SchemaInvalid`.

use serde_json::Value;

use super::{fold_usage, raw_event, structured_status};
use crate::outcome::{RunEvent, RunOutcome, Usage};
use crate::spawn::LineParser;

/// Stateful accumulator for a codex JSONL stdout stream.
#[derive(Debug, Default)]
pub struct CodexJsonlParser {
    events: Vec<RunEvent>,
    usage: Option<Usage>,
    /// Text of the most recent `agent_message` — the run's result text.
    result_text: Option<String>,
    /// A `turn.completed` / `turn.failed` terminal line was seen.
    saw_turn_end: bool,
    /// At least one `agent_message` was seen (degraded-stream terminal signal).
    saw_agent_message: bool,
    /// A `turn.failed` / `error` event was seen.
    is_error: bool,
}

impl CodexJsonlParser {
    /// Feed one raw stdout line; append the normalized event(s) it maps to.
    pub fn push_line(&mut self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            // #15451 degraded stream: garbled line — preserve, never abort.
            self.events.push(raw_event(line));
            return;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("thread.started") => {
                let session_id = v
                    .get("thread_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.events.push(RunEvent::Init {
                    session_id,
                    model: None,
                });
            }
            Some("item.completed") => self.push_item(&v),
            Some("turn.completed") => self.push_turn_completed(&v),
            Some("turn.failed") | Some("error") => {
                self.saw_turn_end = true;
                self.is_error = true;
                self.events.push(RunEvent::Result {
                    text: self.result_text.clone(),
                    is_error: true,
                });
            }
            // `turn.started` and any other control/unknown line: preserved.
            _ => self.events.push(RunEvent::Raw { value: v }),
        }
    }

    /// `item.completed`: only `agent_message` items normalize to assistant text;
    /// every other item kind is preserved as Raw.
    fn push_item(&mut self, v: &Value) {
        let item = v.get("item");
        let item_type = item.and_then(|i| i.get("type")).and_then(Value::as_str);
        if item_type == Some("agent_message") {
            let text = item
                .and_then(|i| i.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            self.saw_agent_message = true;
            self.result_text = Some(text.clone());
            self.events.push(RunEvent::AssistantText { text });
        } else {
            self.events.push(RunEvent::Raw { value: v.clone() });
        }
    }

    /// `turn.completed`: emit usage + a terminal result.
    fn push_turn_completed(&mut self, v: &Value) {
        self.saw_turn_end = true;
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
                cache_read_tokens: usage.get("cached_input_tokens").and_then(Value::as_u64),
                cache_write_tokens: None,
            };
            fold_usage(&mut self.usage, &u);
            self.events.push(RunEvent::Usage { usage: u });
        }
        self.events.push(RunEvent::Result {
            text: self.result_text.clone(),
            is_error: false,
        });
    }

    /// Fold into a terminal [`RunOutcome`] (offline path). A usable terminal
    /// signal = a `turn.*` end OR any `agent_message` (degraded-stream tolerant).
    #[must_use]
    pub fn finalize(self, exit_code: Option<i32>, duration_ms: u64) -> RunOutcome {
        let saw_terminal = self.saw_turn_end || self.saw_agent_message;
        let status = structured_status(exit_code, saw_terminal, self.is_error);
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

impl LineParser for CodexJsonlParser {
    /// Live path: fold one line, returning only the events it produced (drained
    /// from the buffer so the spawn engine owns them). Terminal
    /// [`RunEvent::Result`]/[`RunEvent::Usage`] are emitted inline on
    /// `turn.completed`/`turn.failed`, so `finish` flushes nothing.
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

    const FIXTURE: &str = include_str!("../../tests/fixtures/codex_jsonl_hi.jsonl");

    fn parse_fixture() -> CodexJsonlParser {
        let mut p = CodexJsonlParser::default();
        for line in FIXTURE.lines() {
            p.push_line(line);
        }
        p
    }

    #[test]
    fn fixture_parses_to_expected_typed_events() {
        let outcome = parse_fixture().finalize(Some(0), 100);
        assert_eq!(
            outcome.events[0],
            RunEvent::Init {
                session_id: "019f5892-6b10-7e42-b470-66716c800e13".to_string(),
                model: None,
            }
        );
        // turn.started → Raw
        assert!(matches!(outcome.events[1], RunEvent::Raw { .. }));
        assert_eq!(
            outcome.events[2],
            RunEvent::AssistantText {
                text: "hi".to_string()
            }
        );
        assert!(matches!(outcome.events[3], RunEvent::Usage { .. }));
        assert_eq!(
            outcome.events[4],
            RunEvent::Result {
                text: Some("hi".to_string()),
                is_error: false,
            }
        );
    }

    #[test]
    fn fixture_finalizes_success_with_usage() {
        let outcome = parse_fixture().finalize(Some(0), 100);
        assert_eq!(outcome.status, OutcomeStatus::Success);
        assert_eq!(outcome.result_text.as_deref(), Some("hi"));
        let u = outcome.usage.expect("usage from turn.completed");
        assert_eq!(u.input_tokens, 12118);
        assert_eq!(u.output_tokens, 5);
        assert_eq!(u.cache_read_tokens, Some(9984));
        assert_eq!(u.cache_write_tokens, None);
    }

    #[test]
    fn degraded_stream_without_turn_completed_still_succeeds() {
        // #15451: agent_message arrives but the terminal turn.completed is
        // dropped, and a garbled line appears — parser tolerates both.
        let mut p = CodexJsonlParser::default();
        p.push_line(r#"{"type":"thread.started","thread_id":"t"}"#);
        p.push_line(r#"{"type":"item.completed","item":{"type":"agent_message","text":"answer"}}"#);
        p.push_line("<<garbled non-json under MCP>>");
        let outcome = p.finalize(Some(0), 1);
        assert!(matches!(outcome.events[2], RunEvent::Raw { .. }));
        assert_eq!(outcome.status, OutcomeStatus::Success);
        assert_eq!(outcome.result_text.as_deref(), Some("answer"));
    }

    #[test]
    fn empty_structured_stream_is_schema_invalid() {
        let mut p = CodexJsonlParser::default();
        p.push_line(r#"{"type":"thread.started","thread_id":"t"}"#);
        let outcome = p.finalize(Some(0), 1);
        assert_eq!(outcome.status, OutcomeStatus::SchemaInvalid);
    }

    #[test]
    fn turn_failed_finalizes_failed() {
        let mut p = CodexJsonlParser::default();
        p.push_line(r#"{"type":"thread.started","thread_id":"t"}"#);
        p.push_line(r#"{"type":"turn.failed","error":{"message":"boom"}}"#);
        let outcome = p.finalize(Some(0), 1);
        assert_eq!(outcome.status, OutcomeStatus::Failed);
    }

    #[test]
    fn non_agent_item_is_preserved_as_raw() {
        let mut p = CodexJsonlParser::default();
        p.push_line(r#"{"type":"item.completed","item":{"type":"reasoning","text":"thinking"}}"#);
        let outcome = p.finalize(Some(0), 1);
        assert!(matches!(outcome.events[0], RunEvent::Raw { .. }));
    }
}
