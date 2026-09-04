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
const DEFAULT_LOG_DIRECTIVE: &str = "info";

fn default_log_filter() -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(DEFAULT_LOG_DIRECTIVE))
}

/// Install the process-wide subscriber for every host that is not the CLI.
///
/// WHY IT LIVES HERE: `app/src-tauri` takes no `tracing-subscriber` dependency
/// and reaches it only through this crate, and a per-host filter drifts —
/// one host would keep dropping the warnings another shows.
///
/// Panics if a global subscriber is already installed: a second, disagreeing
/// filter must fail loud rather than be discarded.
pub fn init_logging() {
    tracing_subscriber::fmt()
        .with_env_filter(default_log_filter())
        .init();
}

#[cfg(test)]
mod logging_tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn default_filter_admits_a_guard_warn_and_rejects_debug() {
        let subscriber = tracing_subscriber::registry().with(default_log_filter());
        tracing::subscriber::with_default(subscriber, || {
            assert!(
                tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                "default filter drops the embeddings guard's partition report: a silent cap"
            );
            assert!(
                !tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::DEBUG),
                "default filter admits DEBUG"
            );
        });
    }
}
