//! FE contract for the Hylla desktop app.
//!
//! Per `docs/archive/RUST_REWRITE_EVALUATION.md`'s `hylla-fe-api` sketch, this crate
//! is shared by two front ends over the same [`api::FeApi`] trait: the
//! `bin/devserver.rs` axum server (JSON, the Playwright e2e target,
//! since a "binding-less Vite dev server" was the exact v1 postmortem
//! failure this rebuild fixes) and, in a later wave, a thin
//! `#[tauri::command]` shim. Neither ever talks to `hylla-storage` through
//! a second, parallel path — both hold the same `Arc<dyn FeApi>`.

pub mod api;
pub mod dto;

pub use api::{FeApi, LiveFeApi};
pub use dto::{
    ArtifactSummary, DECL_LEVEL_EXCLUDED_KINDS, EnrichmentCoverage, FeError, GraphNode, GraphView,
    GraphViewQuery, IngestRequest, IngestSummary, NodeDetail, WorkflowEvent, WorkflowEventPage,
    parse_node_id, passes_decl_level_filter,
};
/// DL-163: the ONE path by which `app/src-tauri` reaches the shared
/// content-embedding resolver.
///
/// WHY A RE-EXPORT, NEVER A SECOND DEP EDGE: Tauri must NOT gain a `hylla-ingest`
/// dependency (falsifier: `rg -n "hylla-ingest" app/src-tauri/Cargo.toml` stays
/// ZERO). This crate is already the single seam both front ends hold, so the
/// resolver arrives with it; a private dep would let Tauri resolve embeddings on
/// its own path and drift from DL-161's identical-resolution-everywhere rule —
/// exactly the copy-paste divergence `EMBED_CONTENT_ALGO` was centralized to kill.
pub use hylla_ingest::{
    ContentRuntimeError, EMBED_CONTENT_ALGO, embedding::ContentEmbeddingRuntime,
    resolve_content_embedding_runtime,
};

#[cfg(feature = "test-doubles")]
pub use hylla_ingest::testing;

/// Floor that keeps a NO-SILENT-CAPS report visible.
///
/// The embeddings guard reports partitions and over-cap fallbacks at WARN;
/// `tracing_subscriber`'s own env-filter default admits ERROR only, so an unset
/// `RUST_LOG` would turn every reported cap into a silent one.
///
/// HARDCODES-NOTHING: a compiled fallback is legitimate only because it is the
/// floor an ABSENT declaration falls back to, and the operator overrides it
/// with `RUST_LOG`. It decides nothing the operator declared.
const DEFAULT_LOG_DIRECTIVE: &str = "info";

/// Whether the host claims the `log` crate's process-global logger.
///
/// Not a preference: on the desktop host `tauri-plugin-log` owns `log`, and a
/// second claim makes its plugin setup return `Err`, which Tauri turns into a
/// startup panic. The devserver owns `log` itself and wants `log` records in
/// its `tracing` stream.
pub enum LogBridge {
    /// Route `log` records into `tracing`; refuses if `log` is already taken.
    Capture,
    /// Leave `log` alone entirely.
    Leave,
}

/// A log seam refusal. Never a fallback — the operator's declaration is either
/// honoured or the process fails.
#[derive(Debug, thiserror::Error)]
pub enum LogInitError {
    /// `RUST_LOG` is present but unreadable.
    #[error("RUST_LOG could not be read: {0}")]
    Declaration(#[from] hylla_config::ConfigError),
    /// `RUST_LOG` parsed to nothing usable; the parse error is carried so the
    /// operator can see WHICH directive they mistyped.
    #[error("RUST_LOG is not a valid tracing filter: {0}")]
    Directive(String),
    /// Something already owns the slot this host needs.
    #[error("a global logger is already installed, so the declared filter would be discarded: {0}")]
    AlreadyInstalled(String),
}

/// Filter plus whether the declaration was present-but-blank.
#[derive(Debug)]
struct ResolvedFilter {
    filter: tracing_subscriber::EnvFilter,
    declared_blank: bool,
}

/// A declaration carrying no directive at all.
///
/// Split on `','` exactly as `EnvFilter` does, so this classification cannot
/// diverge from the parser: a declaration whose every segment is blank yields
/// ZERO directives, and a zero-directive filter injects no default and drops
/// every event.
fn declaration_is_blank(declared: &str) -> bool {
    !declared
        .split(',')
        .any(|segment| !segment.trim().is_empty())
}

/// Builds the filter from an EXPLICIT declaration, so every arm is reachable
/// without touching process env.
///
/// A declaration yielding ZERO directives drops every event — the silent cap
/// this seam exists to prevent — so it falls back to the compiled default and
/// is reported. That is `""`, whitespace, and equally `","` or `" , "`, which
/// the parser accepts and empties.
///
/// NOT CAUGHT, and deliberately: a syntactically valid directive naming a
/// target nothing emits (`RUST_LOG=garbage` parses as that target at TRACE)
/// installs a filter that drops everything else. It is indistinguishable from
/// a correct declaration for a target that is merely quiet, so it is the
/// operator's declaration and is enforced as declared.
fn default_log_filter_from(declared: Option<&str>) -> Result<ResolvedFilter, LogInitError> {
    let blank = |declared_blank| ResolvedFilter {
        filter: tracing_subscriber::EnvFilter::new(DEFAULT_LOG_DIRECTIVE),
        declared_blank,
    };
    match declared {
        None => Ok(blank(false)),
        Some(v) if declaration_is_blank(v) => Ok(blank(true)),
        Some(v) => tracing_subscriber::EnvFilter::try_new(v)
            .map(|filter| ResolvedFilter {
                filter,
                declared_blank: false,
            })
            .map_err(|e| LogInitError::Directive(e.to_string())),
    }
}

fn init_logging_with(declared: Option<&str>, bridge: LogBridge) -> Result<(), LogInitError> {
    use tracing_subscriber::util::SubscriberInitExt;

    let resolved = default_log_filter_from(declared)?;
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(resolved.filter)
        .finish();
    match bridge {
        // `try_init` runs `LogTracer::init` FIRST, so a taken `log` logger
        // refuses here before any subscriber is installed.
        LogBridge::Capture => subscriber
            .try_init()
            .map_err(|e| LogInitError::AlreadyInstalled(e.to_string()))?,
        LogBridge::Leave => tracing::subscriber::set_global_default(subscriber)
            .map_err(|e| LogInitError::AlreadyInstalled(e.to_string()))?,
    }
    if resolved.declared_blank {
        // After install, so it is the operator's own filter that decides
        // whether they see it.
        tracing::warn!("RUST_LOG is set but blank; using the compiled default");
    }
    Ok(())
}

/// Install the process-wide subscriber for every host that is not the CLI.
///
/// WHY IT LIVES HERE: `app/src-tauri` takes no `tracing-subscriber` dependency
/// and reaches it only through this crate, and a per-host filter drifts —
/// one host would keep dropping the warnings another shows.
///
/// WHY `RUST_LOG` AND NOT A CASCADE KEY: it is the declaration every Rust
/// logging stack already reads, and it must be usable BEFORE any layer stack
/// is built — the devserver resolves its cascade after this call, so a
/// `logging.directive` key could not configure the logging of its own
/// resolution. A cascade key layered ABOVE `RUST_LOG` is owed once a host
/// wants a persisted, per-profile filter; it is DEFERRED, not designed away,
/// and nothing here forecloses it.
///
/// RESIDUAL: no writer is selected, so a bundled `.app` launched without a
/// terminal formats these records to a stdout no user reads. Routing the
/// desktop host to a durable target is not fixed here.
pub fn init_logging(bridge: LogBridge) -> Result<(), LogInitError> {
    init_logging_with(hylla_config::resolve_log_directive()?.as_deref(), bridge)
}

#[cfg(test)]
mod logging_tests {
    use super::*;

    /// Stands in for `tauri-plugin-log`: only its OWNERSHIP of the `log`
    /// logger matters here, never what it does with a record.
    struct NoopLogger;

    impl log::Log for NoopLogger {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            false
        }
        fn log(&self, _: &log::Record<'_>) {}
        fn flush(&self) {}
    }

    fn claim_the_log_logger() {
        log::set_boxed_logger(Box::new(NoopLogger))
            .expect("nextest gives each test its own process, so `log` is free here");
    }

    #[test]
    fn the_tauri_seam_installs_over_an_already_claimed_log_logger() {
        claim_the_log_logger();

        init_logging_with(None, LogBridge::Leave)
            .expect("the desktop host must never contest tauri-plugin-log for `log`");

        assert!(
            tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
            "the installed filter drops the embeddings guard's partition report: a silent cap"
        );
    }

    #[test]
    fn the_devserver_seam_refuses_when_the_log_logger_is_already_claimed() {
        claim_the_log_logger();

        let err = init_logging_with(None, LogBridge::Capture)
            .expect_err("the bridge cannot claim a logger something else owns");

        assert!(
            matches!(err, LogInitError::AlreadyInstalled(_)),
            "the devserver seam must refuse by type, not by silent fallback: {err}"
        );
    }

    #[test]
    fn a_blank_declaration_falls_back_and_is_recorded_while_an_invalid_one_fails_loud() {
        use tracing_subscriber::layer::SubscriberExt;

        let blank = default_log_filter_from(Some(""))
            .expect("a blank declaration falls back, it never fails");
        assert!(
            blank.declared_blank,
            "a blank RUST_LOG must be recorded, or the operator is never told their declaration was ignored"
        );
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(blank.filter),
            || {
                assert!(
                    tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                    "a blank RUST_LOG yielded a filter that drops WARN: a silent cap"
                );
            },
        );

        let err = default_log_filter_from(Some("hylla_llm::guard=offf"))
            .expect_err("a mistyped directive must never be indistinguishable from a working one");
        let LogInitError::Directive(text) = &err else {
            panic!("an invalid directive must be typed as such: {err}");
        };
        assert!(
            !text.is_empty(),
            "the refusal must carry the parse error so the operator can see what they mistyped"
        );

        let whitespace = default_log_filter_from(Some("   "))
            .expect("a whitespace-only declaration falls back, it never fails");
        assert!(
            whitespace.declared_blank,
            "a whitespace-only RUST_LOG must be recorded, or the operator is never told their declaration was ignored"
        );

        let unset = default_log_filter_from(None).expect("the compiled default always parses");
        assert!(
            !unset.declared_blank,
            "an absent variable is not a blank one"
        );
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(unset.filter),
            || {
                assert!(
                    tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                    "the default filter drops the embeddings guard's partition report: a silent cap"
                );
                assert!(
                    !tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::DEBUG),
                    "the default filter admits DEBUG"
                );
            },
        );
    }

    #[test]
    fn a_declaration_of_only_separators_falls_back_like_an_empty_one() {
        use tracing_subscriber::layer::SubscriberExt;

        for declared in [",", ",,", " , "] {
            let resolved = default_log_filter_from(Some(declared)).unwrap_or_else(|e| {
                panic!("a declaration carrying no directive falls back, it never fails: {declared:?}: {e}")
            });
            assert!(
                resolved.declared_blank,
                "{declared:?} parses to zero directives, so it must be recorded as blank"
            );
            tracing::subscriber::with_default(
                tracing_subscriber::registry().with(resolved.filter),
                || {
                    assert!(
                        tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                        "{declared:?} yielded a filter that drops WARN: a silent cap"
                    );
                },
            );
        }

        let declared = default_log_filter_from(Some("info"))
            .expect("a directive among the separators is a real declaration");
        assert!(
            !declared.declared_blank,
            "a parseable directive must never be classified blank, or the operator's declaration is discarded"
        );
    }
}
