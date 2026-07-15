//! FE contract for the Hylla desktop app.
//!
//! Per `docs/RUST_REWRITE_EVALUATION.md`'s `hylla-fe-api` sketch, this crate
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
