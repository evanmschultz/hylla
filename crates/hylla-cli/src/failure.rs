//! How a failed subcommand reaches the user: the full error chain on stderr
//! always, and under `--json` a typed error object on stdout as well.
//!
//! Stderr is written directly, never through the log seam: a `RUST_LOG`
//! filter that silences `error` must not silence the one line telling the user
//! why the command failed. Stdout carries the JSON because that is the stream
//! a `--json` caller already parses on success.

use hylla_ingest::LanguageServerMissing;
use serde::Serialize;

/// A failed run, tagged `kind: "Error"` so it shares the `--json` envelope
/// [`crate::report::Report`] uses for successes.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename = "Error")]
pub struct Failure {
    /// The whole error chain, outermost first, as stderr prints it.
    pub message: String,
    /// The refusal as data, when it is one a caller acts on.
    pub error: FailureKind,
}

/// The refusals a caller can branch on. Anything else is [`FailureKind::Other`],
/// whose detail is `message`.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FailureKind {
    /// A walked code language's declared server cannot run; carries every
    /// candidate tried with its install hint.
    LanguageServerMissing(LanguageServerMissing),
    /// No typed refusal in the chain.
    Other,
}

impl Failure {
    /// Classifies `err` by the first typed refusal anywhere in its chain.
    pub fn from_error(err: &anyhow::Error) -> Self {
        let error = err
            .chain()
            .find_map(|cause| cause.downcast_ref::<LanguageServerMissing>())
            .map_or(FailureKind::Other, |missing| {
                FailureKind::LanguageServerMissing(missing.clone())
            });
        Self {
            message: format!("{err:#}"),
            error,
        }
    }

    /// Stderr line always; the JSON object on stdout only under `json`.
    pub fn print(&self, json: bool) {
        eprintln!("error: {}", self.message);
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(self).expect("Failure always serializes")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use hylla_ingest::UnrunnableServer;

    use super::*;

    fn missing() -> LanguageServerMissing {
        LanguageServerMissing {
            language: "rust".into(),
            expected: vec![UnrunnableServer {
                command: "absent-ra".into(),
                install_hint: Some("rustup component add rust-analyzer".into()),
                cause: "No such file or directory (os error 2)".into(),
            }],
        }
    }

    #[test]
    fn refusal_under_context_is_found_and_serialized_typed() {
        let err = anyhow::Error::new(missing()).context("ingest /repo");
        let failure = Failure::from_error(&err);
        let json = serde_json::to_value(&failure).expect("serialize");
        assert_eq!(json["kind"], "Error");
        assert_eq!(json["error"]["type"], "language_server_missing");
        assert_eq!(json["error"]["language"], "rust");
        assert_eq!(
            json["error"]["expected"][0]["install_hint"],
            "rustup component add rust-analyzer"
        );
        assert!(
            failure.message.starts_with("ingest /repo: "),
            "{}",
            failure.message
        );
        assert!(
            failure
                .message
                .contains("rustup component add rust-analyzer")
        );
    }

    #[test]
    fn untyped_error_is_other_with_its_chain() {
        let err = anyhow::anyhow!("root cause").context("outer");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "other");
        assert_eq!(json["message"], "outer: root cause");
    }
}
