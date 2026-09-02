//! Plaintext output parser.
//!
//! No structure to parse: the WHOLE stdout is the run's answer. Every pushed
//! line is accumulated; [`finalize`](TextParser::finalize) joins them with `\n`
//! into a single terminal [`RunEvent::Result`] (`is_error` mirrors a non-zero
//! exit) and sets [`RunOutcome::result_text`]. No `Init`, `ToolCall`, or `Usage`
//! events exist for this mode, and `SchemaInvalid` is impossible — unstructured
//! output has no schema to violate.
//!
//! Line boundaries are normalized: inter-line separators become `\n` and a
//! trailing newline is dropped (the join is over `str::lines`-style segments the
//! spawn engine feeds). For a plaintext "final answer" that normalization is
//! immaterial.

use crate::outcome::{OutcomeStatus, RunEvent, RunOutcome};
use crate::spawn::LineParser;

/// Stateful accumulator for a plaintext stdout stream.
#[derive(Debug, Default)]
pub struct TextParser {
    lines: Vec<String>,
}

impl TextParser {
    /// Accumulate one raw stdout line (verbatim).
    pub fn push_line(&mut self, line: &str) {
        self.lines.push(line.to_string());
    }

    /// Fold accumulated lines into a single terminal [`RunOutcome`].
    /// `Success` on a zero exit, `Failed` otherwise; the joined text is both the
    /// [`RunEvent::Result`] payload and [`RunOutcome::result_text`]. Empty output
    /// yields `result_text = None` and an empty events vector.
    #[must_use]
    pub fn finalize(self, exit_code: Option<i32>, duration_ms: u64) -> RunOutcome {
        let is_error = exit_code != Some(0);
        let status = if is_error {
            OutcomeStatus::Failed
        } else {
            OutcomeStatus::Success
        };
        let (events, result_text) = if self.lines.is_empty() {
            (Vec::new(), None)
        } else {
            let text = self.lines.join("\n");
            (
                vec![RunEvent::Result {
                    text: Some(text.clone()),
                    is_error,
                }],
                Some(text),
            )
        };
        RunOutcome {
            status,
            exit_code,
            events,
            usage: None,
            result_text,
            duration_ms,
            // Offline fold over a captured stdout stream — no live child, so
            // there is no stderr to attribute to one.
            stderr: crate::outcome::CapturedStderr::default(),
        }
    }

    /// The single terminal [`RunEvent::Result`] for the accumulated text (or
    /// `None` if nothing was written). Shared by the live [`LineParser::finish`]
    /// and offline [`Self::finalize`]. `is_error` is left `false` here — in the
    /// live path the spawn engine's exit-derived [`RunOutcome::status`] is the
    /// status authority; offline callers get the exit-accurate flag via
    /// `finalize`.
    fn terminal_event(&self) -> Option<RunEvent> {
        (!self.lines.is_empty()).then(|| RunEvent::Result {
            text: Some(self.lines.join("\n")),
            is_error: false,
        })
    }
}

impl LineParser for TextParser {
    /// Live path: buffer the line; plaintext has no per-line events. The single
    /// terminal result is emitted at EOF by [`Self::finish`].
    fn parse_line(&mut self, line: &str) -> Vec<RunEvent> {
        self.push_line(line);
        Vec::new()
    }

    /// EOF flush: the whole stdout as one [`RunEvent::Result`].
    fn finish(&mut self) -> Vec<RunEvent> {
        self.terminal_event().into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn parse(fixture: &str) -> RunOutcome {
        let mut p = TextParser::default();
        // Emulate the spawn engine reading stdout line by line.
        for line in fixture.lines() {
            p.push_line(line);
        }
        p.finalize(Some(0), 42)
    }

    #[test]
    fn omp_fixture_becomes_single_result() {
        let outcome = parse(include_str!("../../tests/fixtures/text_omp_hi.txt"));
        assert_eq!(outcome.status, OutcomeStatus::Success);
        assert_eq!(
            outcome.result_text.as_deref(),
            Some("Hi! How can I assist you today?")
        );
        assert_eq!(
            outcome.events,
            vec![RunEvent::Result {
                text: Some("Hi! How can I assist you today?".to_string()),
                is_error: false,
            }]
        );
        assert_eq!(outcome.usage, None);
    }

    #[test]
    fn claude_text_fixture_becomes_single_result() {
        let outcome = parse(include_str!("../../tests/fixtures/text_claude_hello.txt"));
        assert_eq!(outcome.result_text.as_deref(), Some("hello world"));
    }

    #[test]
    fn multiline_joins_with_newline() {
        let mut p = TextParser::default();
        p.push_line("line one");
        p.push_line("line two");
        let outcome = p.finalize(Some(0), 1);
        assert_eq!(outcome.result_text.as_deref(), Some("line one\nline two"));
    }

    #[test]
    fn non_zero_exit_finalizes_failed_and_flags_result_error() {
        let mut p = TextParser::default();
        p.push_line("partial output");
        let outcome = p.finalize(Some(1), 1);
        assert_eq!(outcome.status, OutcomeStatus::Failed);
        assert_eq!(
            outcome.events,
            vec![RunEvent::Result {
                text: Some("partial output".to_string()),
                is_error: true,
            }]
        );
    }

    #[test]
    fn empty_output_yields_no_events_and_no_result_text() {
        let outcome = TextParser::default().finalize(Some(0), 1);
        assert!(outcome.events.is_empty());
        assert_eq!(outcome.result_text, None);
    }
}
