//! How a failed subcommand reaches the user: the full error chain on stderr
//! always, and under `--json` a typed error object on stdout as well.
//!
//! Stderr is written directly, never through the log seam: a `RUST_LOG`
//! filter that silences `error` must not silence the one line telling the user
//! why the command failed. Stdout carries the JSON because that is the stream
//! a `--json` caller already parses on success.

use hylla_ingest::{
    EditSessionOpen, LanguageServerMissing, TypeDoesNotCover, TypeSplitMismatch, Unparseable,
    UnsupportedLanguage,
};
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
    /// The walk found files Hylla cannot parse; carries every file by format.
    Unparseable(Unparseable),
    /// The walk found code in a language the settings do not declare; carries
    /// every file by language and the declared code languages.
    UnsupportedLanguage(UnsupportedLanguage),
    /// The walk found kinds the declared type does not cover.
    TypeDoesNotCover(TypeDoesNotCover),
    /// The ingest would split at a size the declared type does not declare.
    TypeSplitMismatch(TypeSplitMismatch),
    /// The artifact holds an open GDD edit session; carries the artifact, its
    /// band and the working rows it holds.
    EditSessionOpen(EditSessionOpen),
    /// No typed refusal in the chain.
    Other,
}

impl Failure {
    /// Classifies `err` by the first typed refusal anywhere in its chain.
    pub fn from_error(err: &anyhow::Error) -> Self {
        let error = err
            .chain()
            .find_map(|cause| {
                if let Some(missing) = cause.downcast_ref::<LanguageServerMissing>() {
                    Some(FailureKind::LanguageServerMissing(missing.clone()))
                } else if let Some(refusal) = cause.downcast_ref::<Unparseable>() {
                    Some(FailureKind::Unparseable(refusal.clone()))
                } else if let Some(refusal) = cause.downcast_ref::<UnsupportedLanguage>() {
                    Some(FailureKind::UnsupportedLanguage(refusal.clone()))
                } else if let Some(refusal) = cause.downcast_ref::<TypeSplitMismatch>() {
                    Some(FailureKind::TypeSplitMismatch(refusal.clone()))
                } else if let Some(refusal) = cause.downcast_ref::<EditSessionOpen>() {
                    Some(FailureKind::EditSessionOpen(refusal.clone()))
                } else {
                    cause
                        .downcast_ref::<TypeDoesNotCover>()
                        .map(|refusal| FailureKind::TypeDoesNotCover(refusal.clone()))
                }
            })
            .unwrap_or(FailureKind::Other);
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
    fn an_unparseable_refusal_is_serialized_with_every_file() {
        let refusal = Unparseable::from_files(&["solver.jl".into()], &[]).expect("refusal");
        let err = anyhow::Error::new(refusal).context("ingest /repo");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "unparseable");
        assert_eq!(json["error"]["formats"][0]["format"], "jl");
        assert_eq!(json["error"]["formats"][0]["files"][0], "solver.jl");
    }

    #[test]
    fn untyped_error_is_other_with_its_chain() {
        let err = anyhow::anyhow!("root cause").context("outer");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "other");
        assert_eq!(json["message"], "outer: root cause");
    }
}
