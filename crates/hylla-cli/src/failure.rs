//! How a failed subcommand reaches the user: the full error chain on stderr
//! always, and under `--json` a typed error object on stdout as well.
//!
//! Stderr is written directly, never through the log seam: a `RUST_LOG`
//! filter that silences `error` must not silence the one line telling the user
//! why the command failed. Stdout carries the JSON because that is the stream
//! a `--json` caller already parses on success.

use hylla_config::ConfigError;

use crate::cmd::common::BrokenRow;
use hylla_ingest::lsp::bodies::DeclaredBodyError;
use hylla_ingest::lsp::calls::{CallEdgeError, ServerNotReady, ServerTimedOut};
use hylla_ingest::lsp::implements::ImplementsEdgeError;
use hylla_ingest::lsp::imports::ImportEdgeError;
use hylla_ingest::lsp::re_exports::ReExportError;
use hylla_ingest::{
    EditSessionOpen, LanguageServerMissing, TypeDoesNotCover, TypeSplitMismatch, Unparseable,
    UnsupportedLanguage,
};
use hylla_settings::SettingsError;
use hylla_work::{BoardControlError, WorkError};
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
    /// A running server cannot load its required toolchain.
    MissingServerExecutable(hylla_ingest::MissingServerExecutable),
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
    /// value.
    ServerTimedOut(ServerTimedOut),
    /// A language server stopped saying it was ready and did not say so
    /// again, with an answer, within the declared query bound; carries the
    /// server, the file, the signal that did not hold, how often it was
    /// withdrawn, and the bound by its settings name and its value.
    ServerNotReady(ServerNotReady),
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
    /// `settings import-toml` refused before writing anything; carries the
    /// file and every key that stopped it, each with its row and why.
    SettingsImportRefused(crate::cmd::settings::ImportRefused),
    /// A card was written into a column a removal marked: one running, or
    /// one that stopped before it finished. `message` says how to finish it.
    ColumnBeingRemoved {
        /// The column.
        column: String,
    },
    /// No typed refusal in the chain.
    Other,
}

/// The typed refusal `cause` is, if it is one of those a caller branches on.
fn kind_of(cause: &(dyn std::error::Error + 'static)) -> Option<FailureKind> {
    if let Some(missing) = pass_missing_executable(cause) {
        Some(FailureKind::MissingServerExecutable(missing.clone()))
    } else if let Some(missing) = cause.downcast_ref::<LanguageServerMissing>() {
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
        // A transparent variant, so the box it holds is never a chain element
        // of its own.
        match refusal {
            CallEdgeError::TimedOut(timed) => Some(FailureKind::ServerTimedOut((**timed).clone())),
            CallEdgeError::NotReady(not_ready) => {
                Some(FailureKind::ServerNotReady((**not_ready).clone()))
            }
            _ => None,
        }
    } else if let Some(not_ready) = pass_not_ready(cause) {
        Some(FailureKind::ServerNotReady(not_ready.clone()))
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
    } else if let Some(refused) = cause.downcast_ref::<crate::cmd::settings::ImportRefused>() {
        Some(FailureKind::SettingsImportRefused(refused.clone()))
    } else if let Some(BrokenRow(row)) = cause.downcast_ref::<BrokenRow>() {
        Some(FailureKind::InvalidSetting {
            key: row.row.clone(),
            detail: row.detail.clone(),
        })
    } else {
        column_going(cause).map(|column| FailureKind::ColumnBeingRemoved { column })
    }
}

fn pass_missing_executable<'a>(
    cause: &'a (dyn std::error::Error + 'static),
) -> Option<&'a hylla_ingest::MissingServerExecutable> {
    if let Some(missing) = cause.downcast_ref::<hylla_ingest::MissingServerExecutable>() {
        Some(missing)
    } else if let Some(CallEdgeError::MissingExecutable(missing)) = cause.downcast_ref() {
        Some(missing)
    } else if let Some(ImportEdgeError::MissingExecutable(missing)) = cause.downcast_ref() {
        Some(missing)
    } else if let Some(ImplementsEdgeError::MissingExecutable(missing)) = cause.downcast_ref() {
        Some(missing)
    } else if let Some(DeclaredBodyError::MissingExecutable(missing)) = cause.downcast_ref() {
        Some(missing)
    } else if let Some(ReExportError::MissingExecutable(missing)) = cause.downcast_ref() {
        Some(missing)
    } else {
        None
    }
}

/// The server-not-ready refusal of an LSP pass other than calls, whose
/// transparent variant is never a chain element of its own.
fn pass_not_ready<'a>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a ServerNotReady> {
    if let Some(ImportEdgeError::NotReady(not_ready)) = cause.downcast_ref() {
        Some(not_ready)
    } else if let Some(ImplementsEdgeError::NotReady(not_ready)) = cause.downcast_ref() {
        Some(not_ready)
    } else if let Some(DeclaredBodyError::NotReady(not_ready)) = cause.downcast_ref() {
        Some(not_ready)
    } else if let Some(ReExportError::NotReady(not_ready)) = cause.downcast_ref() {
        Some(not_ready)
    } else {
        None
    }
}

/// The column of a [`WorkError::ColumnGoing`] `cause` is, bare or inside a
/// [`BoardControlError`], whose transparent variant is never a chain element
/// of its own.
fn column_going(cause: &(dyn std::error::Error + 'static)) -> Option<String> {
    let work = match cause.downcast_ref::<BoardControlError>() {
        Some(BoardControlError::Work(work)) => Some(&**work),
        Some(_) => None,
        None => cause.downcast_ref::<WorkError>(),
    };
    match work {
        Some(WorkError::ColumnGoing { column }) => Some(column.clone()),
        _ => None,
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

    #[test]
    fn silent_import_interrupted_conflict_prints_a_runnable_abandon_line() {
        use crate::cmd::{Cli, Commands, ingest::IngestAction};
        use clap::Parser;
        use hylla_storage::{IngestDigest, StorageError};

        let artifact = hylla_model::ArtifactRef::new("github.com/me/foo", "dev").unwrap();
        let candidate = 3_000_000;
        let conflict = hylla_ingest::IngestError::<hylla_doc::DocLoadError>::InterruptedConflict {
            remedy: hylla_storage::error::abandon_ingest_remedy(&artifact, candidate),
            source: StorageError::IngestDigestConflict {
                artifact,
                candidate,
                expected_digest: IngestDigest::new("a".repeat(64)).unwrap(),
                actual_digest: IngestDigest::new("b".repeat(64)).unwrap(),
            },
        };
        let failure = Failure::from_error(&anyhow::Error::new(conflict).context("ingest /repo"));
        let line = failure
            .message
            .lines()
            .find(|line| line.starts_with("hylla "))
            .unwrap_or_else(|| panic!("missing command line: {}", failure.message));
        let cli = Cli::try_parse_from(line.split_whitespace())
            .unwrap_or_else(|err| panic!("invalid command {line:?}: {err}"));
        let Commands::Ingest {
            action: IngestAction::Abandon(args),
        } = cli.command
        else {
            panic!("expected ingest abandon: {line}");
        };
        assert_eq!(args.artifact_id, "github.com/me/foo");
        assert_eq!(args.branch, "dev");
        assert_eq!(args.candidate, candidate);
    }

    #[test]
    fn combined_request_trace_failure_keeps_cli_primary_classification() {
        let primary = || {
            hylla_ingest::IngestError::<hylla_doc::DocLoadError>::EditSessionOpen(
                hylla_ingest::EditSessionOpen {
                    artifact: hylla_model::ArtifactRef::new("trace-primary", "main").unwrap(),
                    band: 1,
                    row_count: 1,
                    edge_row_count: 0,
                },
            )
        };
        let direct = Failure::from_error(&anyhow::Error::new(primary()));
        let combined = Failure::from_error(&anyhow::Error::new(
            hylla_ingest::IngestError::IngestAndRequestTrace {
                primary: Box::new(primary()),
                trace: hylla_ingest::lsp::trace::TraceError {
                    path: "trace.jsonl".into(),
                    kind: hylla_ingest::lsp::trace::TraceFailureKind::Write,
                    cause: "disk write refused".into(),
                },
            },
        ));
        assert_eq!(
            serde_json::to_value(&combined).unwrap()["error"],
            serde_json::to_value(&direct).unwrap()["error"]
        );
        assert!(combined.message.contains("disk write refused"));
    }

    /// Transparent pass variants must retain structured details in CLI JSON.
    #[test]
    fn missing_tool_in_each_pass_serializes_with_server_and_hint() {
        let missing = hylla_ingest::MissingServerExecutable {
            language: "go".into(),
            command: "gopls".into(),
            executable: "go".into(),
            install_hint: Some("install-gopls".into()),
            remedy: "server hint".into(),
            message: "missing go".into(),
        };
        let errors: Vec<anyhow::Error> = vec![
            CallEdgeError::MissingExecutable(Box::new(missing.clone())).into(),
            ImportEdgeError::MissingExecutable(Box::new(missing.clone())).into(),
            ImplementsEdgeError::MissingExecutable(Box::new(missing.clone())).into(),
            DeclaredBodyError::MissingExecutable(Box::new(missing.clone())).into(),
            ReExportError::MissingExecutable(Box::new(missing)).into(),
        ];
        for error in errors {
            let value =
                serde_json::to_value(Failure::from_error(&error.context("ingest"))).expect("json");
            assert_eq!(value["error"]["type"], "missing_server_executable");
            assert_eq!(value["error"]["command"], "gopls");
            assert_eq!(value["error"]["executable"], "go");
            assert_eq!(value["error"]["install_hint"], "install-gopls");
        }
    }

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
            asked_at: hylla_ingest::lsp::calls::AskedAt::Unnamed,
            bound: "ready_deadline_ms",
            after: std::time::Duration::from_secs(120),
            per_attempt: None,
            still_loading: false,
            own_bound: false,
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
        // A readiness deadline is most often a project the server never
        // loaded, which no machine load explains and no wait cures.
        assert!(
            failure.message.contains("not told to load"),
            "{}",
            failure.message
        );
        assert!(
            !failure.message.contains("time limit on this system"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn a_server_not_ready_by_the_query_bound_is_typed_with_its_signal_and_bound() {
        let err = from_ingest(CallEdgeError::NotReady(Box::new(ServerNotReady {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            path: "src/lib.rs".into(),
            request: "`textDocument/prepareCallHierarchy`".into(),
            signal: Some(r#"`experimental/serverStatus` {"quiescent":true}"#.into()),
            latest: Some(r#"{"quiescent":false}"#.into()),
            withdrawals: 2,
            bound: "query_deadline_ms",
            after: std::time::Duration::from_secs(45),
            own_bound: false,
            cause: "lsp: never answered while ready".into(),
        })));
        let failure = Failure::from_error(&err);
        let json = serde_json::to_value(&failure).expect("serialize");
        assert_eq!(json["error"]["type"], "server_not_ready");
        assert_eq!(json["error"]["bound"], "query_deadline_ms");
        assert_eq!(json["error"]["after_ms"], 45_000);
        assert_eq!(json["error"]["withdrawals"], 2);
        assert_eq!(
            json["error"]["signal"],
            r#"`experimental/serverStatus` {"quiescent":true}"#
        );
        assert!(
            failure
                .message
                .contains("hylla settings set lsp.session_bounds '{\"query_deadline_ms\": <ms>}'"),
            "{}",
            failure.message
        );
    }

    /// Every LSP pass's not-ready refusal, wrapped as `hylla ingest` wraps it,
    /// reaches `--json` as the one `server_not_ready` type, naming the method,
    /// file, signal, withdrawals and the setting with the command to raise it.
    #[test]
    fn every_pass_not_ready_is_the_one_typed_refusal() {
        type Ingest = hylla_ingest::IngestError<hylla_doc::DocLoadError>;
        let not_ready = || {
            Box::new(ServerNotReady {
                language: "go".into(),
                command: "gopls".into(),
                path: "pkg/a.go".into(),
                request: "`textDocument/definition`".into(),
                signal: Some(
                    r#"`window/showMessage` {"message":"Finished loading packages."}"#.into(),
                ),
                latest: Some(r#"{"message":"other"}"#.into()),
                withdrawals: 1,
                bound: "query_deadline_ms",
                after: std::time::Duration::from_secs(45),
                own_bound: false,
                cause: "lsp: never answered while ready".into(),
            })
        };
        let passes: [(&str, Ingest); 5] = [
            (
                "calls",
                Ingest::CallEdges(CallEdgeError::NotReady(not_ready())),
            ),
            (
                "imports",
                Ingest::ImportEdges(ImportEdgeError::NotReady(not_ready())),
            ),
            (
                "implements",
                Ingest::ImplementsEdges(ImplementsEdgeError::NotReady(not_ready())),
            ),
            (
                "bodies",
                Ingest::DeclaredBodyEdges(DeclaredBodyError::NotReady(not_ready())),
            ),
            (
                "re-exports",
                Ingest::ReExportEdges(ReExportError::NotReady(not_ready())),
            ),
        ];
        for (pass, error) in passes {
            let failure = Failure::from_error(&anyhow::Error::new(error).context("ingest /repo"));
            let json = serde_json::to_value(&failure).expect("serialize");
            assert_eq!(json["error"]["type"], "server_not_ready", "{pass}");
            assert_eq!(
                json["error"]["request"], "`textDocument/definition`",
                "{pass}"
            );
            assert_eq!(json["error"]["path"], "pkg/a.go", "{pass}");
            assert_eq!(json["error"]["withdrawals"], 1, "{pass}");
            assert_eq!(json["error"]["bound"], "query_deadline_ms", "{pass}");
            assert!(
                json["error"]["signal"]
                    .as_str()
                    .is_some_and(|s| s.contains("Finished loading packages.")),
                "{pass}: {json}"
            );
            assert!(
                failure.message.contains(
                    "hylla settings set lsp.session_bounds '{\"query_deadline_ms\": <ms>}'"
                ),
                "{pass}: {}",
                failure.message
            );
        }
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
    fn a_column_being_removed_is_typed_with_its_column_bare_or_from_the_board() {
        let going = || WorkError::ColumnGoing {
            column: "spare".into(),
        };
        for err in [
            anyhow::Error::new(going()).context("move"),
            anyhow::Error::new(BoardControlError::Work(Box::new(going()))).context("move"),
        ] {
            let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
            assert_eq!(
                json["error"],
                serde_json::json!({"type": "column_being_removed", "column": "spare"})
            );
        }
    }

    #[test]
    fn untyped_error_is_other_with_its_chain() {
        let err = anyhow::anyhow!("root cause").context("outer");
        let json = serde_json::to_value(Failure::from_error(&err)).expect("serialize");
        assert_eq!(json["error"]["type"], "other");
        assert_eq!(json["message"], "outer: root cause");
    }
}
