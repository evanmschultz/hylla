//! How a failed subcommand reaches the user: the full error chain on stderr
//! always, and under `--json` a typed error object on stdout as well.
//!
//! Stderr is written directly, never through the log seam: a `RUST_LOG`
//! filter that silences `error` must not silence the one line telling the user
//! why the command failed. Stdout carries the JSON because that is the stream
//! a `--json` caller already parses on success.

use hylla_config::ConfigError;
use hylla_ingest::lsp::calls::{CallEdgeError, ImportsOutsideProject, ServerTimedOut};
use hylla_ingest::{
    EditSessionOpen, LanguageServerMissing, TypeDoesNotCover, TypeSplitMismatch, Unparseable,
    UnsupportedLanguage,
};
use hylla_settings::SettingsError;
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
    /// A language server did not answer within a declared session bound;
    /// carries the server, the file, the bound by its settings name and its
    /// value. Waiting longer can cure it.
    ServerTimedOut(ServerTimedOut),
    /// A language server cannot be shown ready because every imported name is
    /// from outside the project and it followed none out of its file; carries
    /// every use asked. No wait can cure it.
    ImportsOutsideProject(ImportsOutsideProject),
    /// A stored settings row is not a value its reader accepts; `detail`
    /// names the row and what is wrong with it.
    CorruptSettingsRow {
        /// The reader's refusal, verbatim.
        detail: String,
    },
    /// A value given for a settings row was refused before anything was
    /// written; carries the row and why.
    InvalidSetting {
        /// The row the value was for.
        key: String,
        /// The refusal, naming the field where there is one.
        detail: String,
    },
    /// No typed refusal in the chain.
    Other,
}

/// The typed refusal `cause` is, if it is one of those a caller branches on.
fn kind_of(cause: &(dyn std::error::Error + 'static)) -> Option<FailureKind> {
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
    } else if let Some(refusal) = cause.downcast_ref::<TypeDoesNotCover>() {
        Some(FailureKind::TypeDoesNotCover(refusal.clone()))
    } else if let Some(refusal) = cause.downcast_ref::<CallEdgeError>() {
        // Both refusals are transparent variants, so the box they hold is never
        // a chain element of its own.
        match refusal {
            CallEdgeError::TimedOut(timed) => Some(FailureKind::ServerTimedOut((**timed).clone())),
            CallEdgeError::ImportsOutsideProject(outside) => {
                Some(FailureKind::ImportsOutsideProject((**outside).clone()))
            }
            _ => None,
        }
    } else if let Some(SettingsError::CorruptRow(detail)) = cause.downcast_ref::<SettingsError>() {
        Some(FailureKind::CorruptSettingsRow {
            detail: detail.clone(),
        })
    } else if let Some(ConfigError::InvalidSettingsRow { key, detail }) =
        cause.downcast_ref::<ConfigError>()
    {
        Some(FailureKind::InvalidSetting {
            key: key.clone(),
            detail: detail.clone(),
        })
    } else {
        None
    }
}

impl Failure {
    /// Classifies `err` by the first typed refusal anywhere in its chain.
    pub fn from_error(err: &anyhow::Error) -> Self {
        let error = err.chain().find_map(kind_of).unwrap_or(FailureKind::Other);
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

    /// The refusals `hylla ingest` raises inside `IngestError`, wrapped as it
    /// wraps them.
    fn from_ingest(refusal: CallEdgeError) -> anyhow::Error {
        anyhow::Error::new(hylla_ingest::IngestError::<hylla_doc::DocLoadError>::CallEdges(refusal))
            .context("ingest /repo")
    }

    #[test]
    fn a_declared_bound_running_out_is_typed_with_the_bound_and_its_value() {
        let err = from_ingest(CallEdgeError::TimedOut(Box::new(ServerTimedOut {
            language: "tsx".into(),
            command: "tsc".into(),
            path: "web/counter.tsx".into(),
            request: "the readiness probe".into(),
            bound: "ready_deadline_ms",
            after: std::time::Duration::from_secs(120),
            per_attempt: None,
            cause: "lsp: not ready".into(),
        })));
        let failure = Failure::from_error(&err);
        let json = serde_json::to_value(&failure).expect("serialize");
        assert_eq!(json["error"]["type"], "server_timed_out");
        assert_eq!(json["error"]["bound"], "ready_deadline_ms");
        assert_eq!(json["error"]["after_ms"], 120_000);
        assert_eq!(json["error"]["per_attempt_ms"], serde_json::Value::Null);
        assert_eq!(json["error"]["path"], "web/counter.tsx");
        assert!(
            failure
                .message
                .contains("hylla settings set lsp.session_bounds '{\"ready_deadline_ms\": <ms>}'"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn imports_from_outside_the_project_are_typed_with_every_use_asked() {
        let err = from_ingest(CallEdgeError::ImportsOutsideProject(Box::new(
            ImportsOutsideProject {
                language: "tsx".into(),
                command: "tsc".into(),
                probes: vec![hylla_ingest::lsp::calls::ProbeInOwnFile {
                    path: "web/counter.tsx".into(),
                    line: 1,
                    name: "useState".into(),
                    locations: 1,
                }],
            },
        )));
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "imports_outside_project");
        assert_eq!(json["error"]["language"], "tsx");
        assert_eq!(json["error"]["probes"][0]["name"], "useState");
        assert_eq!(json["error"]["probes"][0]["path"], "web/counter.tsx");
    }

    #[test]
    fn a_corrupt_settings_row_is_typed_with_its_detail() {
        let err = anyhow::Error::new(SettingsError::CorruptRow(
            "settings `lsp.session_pool`: missing field `query_in_flight`".into(),
        ))
        .context("read the declared language servers ingest detects");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "corrupt_settings_row");
        assert_eq!(
            json["error"]["detail"],
            "settings `lsp.session_pool`: missing field `query_in_flight`"
        );
    }

    #[test]
    fn a_refused_settings_value_is_typed_with_its_row_and_detail() {
        let err = anyhow::Error::new(ConfigError::InvalidSettingsRow {
            key: "lsp.session_bounds".into(),
            detail: "`call_timeout_ms` is 0".into(),
        })
        .context("refused `lsp.session_bounds`; nothing was written");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "invalid_setting");
        assert_eq!(json["error"]["key"], "lsp.session_bounds");
        assert_eq!(json["error"]["detail"], "`call_timeout_ms` is 0");
    }

    #[test]
    fn untyped_error_is_other_with_its_chain() {
        let err = anyhow::anyhow!("root cause").context("outer");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "other");
        assert_eq!(json["message"], "outer: root cause");
    }
}
