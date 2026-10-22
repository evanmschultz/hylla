//! Output-mode parsers (unit H5): the three [`LineParser`] impls the spawn
//! engine (H4) folds a harness's raw stdout through, one line at a time.
//!
//! [`LineParser`]: crate::spawn::LineParser
//! [`RunOutcome`]: crate::outcome::RunOutcome
//!
//! One stateful parser per [`OutputMode`]:
//! - [`ClaudeJsonParser`] — Claude Code `--output-format stream-json` (NDJSON,
//!   one event object per line; its `system/init` line additionally exposes the
//!   loaded-MCP-server set = the runner's isolation-verification input, via
//!   [`ClaudeJsonParser::mcp_servers`]).
//! - [`CodexJsonlParser`] — Codex `exec --json` JSONL; tolerant of the `#15451`
//!   degraded stream (partial/garbled lines under active MCP).
//! - [`TextParser`] — unstructured plaintext: the whole stdout is ONE terminal
//!   [`RunEvent::Result`]; no per-event parsing.
//!
//! # Two roles, one type each
//! Each parser plays two roles off the SAME per-line logic (`push_line`):
//! - **Live (spawn engine).** As a [`LineParser`], `parse_line` folds one line
//!   and hands the engine the events it produced; the engine owns the
//!   [`RunOutcome`] (deriving usage/result_text from the stream, and the
//!   process-level status — `Killed`/`TimedOut`/`Cancelled` — which only it
//!   knows). Select one for a profile with [`parser_for_mode`].
//! - **Offline (replay / transcript verification).** Feed a captured
//!   `transcript.ndjson` with `push_line`, then `finalize` for a
//!   *content-level* [`RunOutcome`] whose status ∈ {`Success`, `Failed`,
//!   `SchemaInvalid`}, and (claude) read [`ClaudeJsonParser::mcp_servers`] to
//!   assert a clean seeded profile saw zero parent servers (the §14.1 isolation
//!   acceptance).
//!
//! # Two invariants, load-bearing
//! - **Never error on a line.** An unrecognized / malformed line is preserved as
//!   [`RunEvent::Raw`] and parsing continues — classify or preserve, never drop
//!   or abort.
//! - **`SchemaInvalid` is content-only and offline-only.** It means "structure
//!   was required but the stream yielded no terminal event" (the degraded /
//!   unparseable case) and is computed by [`finalize`](ClaudeJsonParser::finalize);
//!   the live engine reports process-level status instead.

pub mod claude_json;
pub mod codex_jsonl;
pub mod text;

use crate::outcome::{OutcomeStatus, RunEvent, Usage};
use crate::profile::OutputMode;
use crate::spawn::LineParser;

pub use claude_json::ClaudeJsonParser;
pub use codex_jsonl::CodexJsonlParser;
pub use text::TextParser;

/// The [`LineParser`] the spawn engine should fold a profile's stdout through,
/// selected by its [`OutputMode`]. Replaces the H4 placeholder
/// [`RawLineParser`](crate::spawn::RawLineParser) for structured harnesses.
#[must_use]
pub fn parser_for_mode(mode: OutputMode) -> Box<dyn LineParser> {
    match mode {
        OutputMode::ClaudeJson => Box::new(ClaudeJsonParser::default()),
        OutputMode::CodexJsonl => Box::new(CodexJsonlParser::default()),
        OutputMode::Text => Box::new(TextParser::default()),
    }
}

/// Shared content-status rule for the STRUCTURED parsers (claude / codex),
/// used by their offline [`finalize`](ClaudeJsonParser::finalize).
///
/// - a terminal result flagged errored ⇒ [`OutcomeStatus::Failed`];
/// - else `exit_code == Some(0)`: a well-formed terminal result ⇒
///   [`OutcomeStatus::Success`], otherwise [`OutcomeStatus::SchemaInvalid`]
///   (structure required but the stream never yielded a terminal event);
/// - else (non-zero or absent exit code) ⇒ [`OutcomeStatus::Failed`].
///
/// `exit_code == None` maps to `Failed`; the live spawn engine reports the true
/// signal/timeout/cancel disposition itself.
fn structured_status(
    exit_code: Option<i32>,
    saw_terminal: bool,
    terminal_is_error: bool,
) -> OutcomeStatus {
    if terminal_is_error {
        return OutcomeStatus::Failed;
    }
    match exit_code {
        Some(0) if saw_terminal => OutcomeStatus::Success,
        Some(0) => OutcomeStatus::SchemaInvalid,
        _ => OutcomeStatus::Failed,
    }
}

/// Sum two optional cache counters, preserving `None` only when BOTH are absent
/// (so a rollup never fabricates a `0` for a provider that never reported the
/// field).
fn add_opt(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (None, None) => None,
        (x, y) => Some(x.unwrap_or(0) + y.unwrap_or(0)),
    }
}

/// Fold a per-event [`Usage`] into a running rollup (`None` + first = first).
fn fold_usage(acc: &mut Option<Usage>, next: &Usage) {
    match acc {
        None => *acc = Some(next.clone()),
        Some(cur) => {
            cur.input_tokens += next.input_tokens;
            cur.output_tokens += next.output_tokens;
            cur.cache_read_tokens = add_opt(cur.cache_read_tokens, next.cache_read_tokens);
            cur.cache_write_tokens = add_opt(cur.cache_write_tokens, next.cache_write_tokens);
        }
    }
}

/// The Raw fallback: wrap an unparseable/plaintext line so nothing is dropped.
/// A line that IS valid JSON is preserved as that JSON value; a non-JSON line is
/// wrapped `{"line": "<text>"}`.
fn raw_event(line: &str) -> RunEvent {
    let value = serde_json::from_str::<serde_json::Value>(line)
        .unwrap_or_else(|_| serde_json::json!({ "line": line }));
    RunEvent::Raw { value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn structured_status_covers_the_status_lattice() {
        assert_eq!(
            structured_status(Some(0), true, false),
            OutcomeStatus::Success
        );
        assert_eq!(
            structured_status(Some(0), false, false),
            OutcomeStatus::SchemaInvalid
        );
        assert_eq!(
            structured_status(Some(1), true, false),
            OutcomeStatus::Failed
        );
        assert_eq!(structured_status(None, true, false), OutcomeStatus::Failed);
        assert_eq!(
            structured_status(Some(0), true, true),
            OutcomeStatus::Failed
        );
    }

    #[test]
    fn add_opt_keeps_none_only_when_both_absent() {
        assert_eq!(add_opt(None, None), None);
        assert_eq!(add_opt(Some(3), None), Some(3));
        assert_eq!(add_opt(None, Some(4)), Some(4));
        assert_eq!(add_opt(Some(3), Some(4)), Some(7));
    }

    #[test]
    fn raw_event_preserves_json_and_wraps_plaintext() {
        assert_eq!(
            raw_event(r#"{"a":1}"#),
            RunEvent::Raw {
                value: serde_json::json!({ "a": 1 })
            }
        );
        assert_eq!(
            raw_event("not json"),
            RunEvent::Raw {
                value: serde_json::json!({ "line": "not json" })
            }
        );
    }

    #[test]
    fn parser_for_mode_selects_the_matching_parser() {
        // Fold a claude init line through the boxed parser for ClaudeJson and
        // assert it produced an Init (i.e. the right concrete parser was built).
        let mut p = parser_for_mode(OutputMode::ClaudeJson);
        let evs = p.parse_line(
            r#"{"type":"system","subtype":"init","session_id":"s","model":"m","mcp_servers":[]}"#,
        );
        assert!(matches!(evs.as_slice(), [RunEvent::Init { .. }]));

        // Text mode buffers until finish/EOF, so a line yields nothing yet.
        let mut t = parser_for_mode(OutputMode::Text);
        assert!(t.parse_line("hello").is_empty());
        assert!(matches!(t.finish().as_slice(), [RunEvent::Result { .. }]));
    }
}
