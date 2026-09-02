//! Normalized run events + terminal outcome (SPEC §14.1).
//!
//! The output parsers (H5) fold each harness's raw stdout — claude
//! stream-json / codex JSONL / plaintext — into a single harness-agnostic
//! [`RunEvent`] stream; the spawn engine (H4) wraps that stream plus process
//! exit info into a [`RunOutcome`]. Downstream (workflow fusion, audit) reasons
//! over these normalized shapes only, never per-harness wire formats.
//!
//! Fail-loud principle: an unrecognized line is preserved as
//! [`RunEvent::Raw`], never silently dropped.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Token-accounting snapshot emitted by a harness (and rolled up on
/// [`RunOutcome`]). Cache fields are `Option` — absent for harnesses/providers
/// that do not report prompt caching.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    /// Prompt (input) tokens consumed.
    pub input_tokens: u64,
    /// Completion (output) tokens produced.
    pub output_tokens: u64,
    /// Tokens served from prompt cache, if the provider reports it.
    pub cache_read_tokens: Option<u64>,
    /// Tokens written to prompt cache, if the provider reports it.
    pub cache_write_tokens: Option<u64>,
}

/// One normalized event in a harness run, harness-agnostic.
///
/// Externally tagged (`{"type": …}`), `snake_case`, so the wire form is stable
/// and self-describing across the claude/codex/text parsers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunEvent {
    /// Session handshake: the harness announced its session id and (optionally)
    /// the resolved model.
    Init {
        /// Harness-assigned session identifier.
        session_id: String,
        /// Resolved model id, when the harness reports it.
        model: Option<String>,
    },
    /// A chunk of assistant-visible text.
    AssistantText {
        /// The text content.
        text: String,
    },
    /// The agent invoked a tool.
    ToolCall {
        /// Harness-assigned call id, paired with a later [`Self::ToolResult`].
        id: String,
        /// Tool name.
        name: String,
        /// Tool input arguments, verbatim.
        input: Value,
    },
    /// A tool returned a result for a prior [`Self::ToolCall`].
    ToolResult {
        /// The `id` of the originating [`Self::ToolCall`].
        id: String,
        /// Tool output, verbatim.
        output: Value,
        /// Whether the tool reported an error.
        is_error: bool,
    },
    /// A token-accounting update.
    Usage {
        /// The usage snapshot.
        usage: Usage,
    },
    /// Terminal result payload: the run's final answer and status.
    Result {
        /// Final assistant text, when present.
        text: Option<String>,
        /// Whether the harness reported the run as errored.
        is_error: bool,
    },
    /// An unrecognized line, preserved verbatim rather than dropped
    /// (fail-loud). The parser never discards output it cannot classify.
    Raw {
        /// The raw parsed JSON (or `{"line": "<text>"}` for plaintext).
        value: Value,
    },
}

/// Terminal disposition of a harness run.
///
/// Distinguishes clean success from every failure mode the runner must report
/// distinctly (SPEC §14.1). Wire form is `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeStatus {
    /// The harness exited 0 and produced a well-formed terminal result.
    Success,
    /// The harness exited non-zero, or its terminal result was an error.
    Failed,
    /// Output did not conform to the declared `output_mode` schema
    /// (unparseable stream where structure was required).
    SchemaInvalid,
    /// The clean MCP-seed injection failed, so isolation could not be
    /// guaranteed — the run was aborted rather than risk parent inheritance.
    McpInjectionFailed,
    /// The run exceeded [`crate::profile::HarnessProfile::timeout_ms`] and was
    /// terminated.
    TimedOut,
    /// The process was killed by a signal (external SIGKILL/SIGTERM), distinct
    /// from a timeout the runner itself enforced.
    Killed,
    /// The run was cancelled cooperatively via its cancellation token before
    /// completion.
    Cancelled,
}

/// The child's own stderr, bounded.
///
/// WHY it is a separate carrier rather than transcript bytes or a synthesized
/// [`RunEvent`]: a non-zero exit is an `Ok` [`RunOutcome`], never an error, so a
/// failing agent's only diagnostic would otherwise be destroyed at the source.
/// The transcript is stdout VERBATIM and the event stream is the harness's own
/// claims — putting stderr in either would corrupt an audit surface.
///
/// Bounded because a looping agent must not exhaust memory. `truncated_bytes`
/// is ALWAYS populated, so truncation is read off the value, never inferred
/// from a suspiciously round length (SPEC §1.1.22 NO SILENT CAPS).
///
/// Carries the child's stream ONLY — never the resolved env a spawn was handed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapturedStderr {
    /// TAIL of the child's stderr, lossily decoded. Tail, because a failing
    /// process states its cause last.
    pub text: String,
    /// Bytes dropped off the FRONT to hold the bound. `0` = the text is whole.
    pub truncated_bytes: u64,
}

/// The complete result of one harness run: disposition, process exit info,
/// the normalized event stream, rolled-up usage, final text, and duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunOutcome {
    /// Terminal disposition.
    pub status: OutcomeStatus,
    /// Process exit code, when the process exited normally (`None` if killed by
    /// signal or never spawned).
    pub exit_code: Option<i32>,
    /// The full normalized event stream, in emission order.
    pub events: Vec<RunEvent>,
    /// Rolled-up token usage for the run, when any was reported.
    pub usage: Option<Usage>,
    /// The final assistant text extracted from the terminal result, if any.
    pub result_text: Option<String>,
    /// Wall-clock duration of the run in milliseconds.
    pub duration_ms: u64,
    /// The child's own stderr, bounded. Empty on paths with no live child
    /// (offline parse of a captured stream, a run cancelled while queued).
    #[serde(default)]
    pub stderr: CapturedStderr,
}

/// Errors constructing/interpreting run outcomes.
///
/// Typed variants (never string-matched) per the workspace error policy. Kept
/// minimal in H1; parser/spawn units (H4/H5) extend the runner's error surface
/// in their own modules.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum OutcomeError {
    /// A [`RunEvent::ToolResult`] referenced a `id` with no preceding
    /// [`RunEvent::ToolCall`] — a malformed stream the parser must surface.
    #[error("tool_result references unknown tool_call id: {0}")]
    DanglingToolResult(String),
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn outcome() -> RunOutcome {
        RunOutcome {
            status: OutcomeStatus::Success,
            exit_code: Some(0),
            events: vec![
                RunEvent::Init {
                    session_id: "sess-1".to_string(),
                    model: Some("claude-sonnet".to_string()),
                },
                RunEvent::AssistantText {
                    text: "hello".to_string(),
                },
                RunEvent::ToolCall {
                    id: "t1".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({ "path": "a.rs" }),
                },
                RunEvent::ToolResult {
                    id: "t1".to_string(),
                    output: serde_json::json!({ "bytes": 12 }),
                    is_error: false,
                },
                RunEvent::Usage {
                    usage: Usage {
                        input_tokens: 100,
                        output_tokens: 20,
                        cache_read_tokens: Some(80),
                        cache_write_tokens: None,
                    },
                },
                RunEvent::Result {
                    text: Some("done".to_string()),
                    is_error: false,
                },
                RunEvent::Raw {
                    value: serde_json::json!({ "line": "unclassified" }),
                },
            ],
            usage: Some(Usage {
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: Some(80),
                cache_write_tokens: None,
            }),
            result_text: Some("done".to_string()),
            duration_ms: 4200,
            stderr: CapturedStderr {
                text: "warn: slow tool\n".to_string(),
                truncated_bytes: 12,
            },
        }
    }

    #[test]
    fn captured_stderr_truncation_count_survives_the_wire() {
        let json = serde_json::to_string(&outcome()).unwrap();
        let back: RunOutcome = serde_json::from_str(&json).unwrap();
        assert_eq!(back.stderr.truncated_bytes, 12);
        assert_eq!(back.stderr.text, "warn: slow tool\n");
    }

    #[test]
    fn outcome_round_trip_is_byte_stable() {
        let o = outcome();
        let json = serde_json::to_string(&o).unwrap();
        let back: RunOutcome = serde_json::from_str(&json).unwrap();
        assert_eq!(back, o);
        let json2 = serde_json::to_string(&back).unwrap();
        assert_eq!(json, json2);
    }

    #[test]
    fn run_event_is_externally_tagged_snake_case() {
        let ev = RunEvent::AssistantText {
            text: "hi".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&ev).unwrap(),
            r#"{"type":"assistant_text","text":"hi"}"#
        );
    }

    #[test]
    fn outcome_status_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&OutcomeStatus::McpInjectionFailed).unwrap(),
            "\"mcp_injection_failed\""
        );
        assert_eq!(
            serde_json::to_string(&OutcomeStatus::TimedOut).unwrap(),
            "\"timed_out\""
        );
        assert_eq!(
            serde_json::to_string(&OutcomeStatus::Cancelled).unwrap(),
            "\"cancelled\""
        );
    }

    #[test]
    fn unrecognized_line_is_preserved_as_raw() {
        let ev = RunEvent::Raw {
            value: serde_json::json!({ "line": "???" }),
        };
        let json = serde_json::to_string(&ev).unwrap();
        let back: RunEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ev);
    }
}
