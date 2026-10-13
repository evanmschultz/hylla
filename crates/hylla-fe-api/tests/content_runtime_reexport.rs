//! DL-163 re-export lock: all four content-runtime names must resolve through
//! `hylla_fe_api::` from OUTSIDE the crate — an integration target is the only
//! place that path is real (an in-crate `#[cfg(test)]` mod can only say `crate::`).

use hylla_config::Cascade;
use hylla_fe_api::{
    ContentEmbeddingRuntime, ContentRuntimeError, EMBED_CONTENT_ALGO,
    resolve_content_embedding_runtime,
};
use hylla_ingest::embedding::ContentEmbeddingRuntime as IngestRuntime;

/// Exercises every re-exported name through the `hylla_fe_api::` path, so a
/// dropped `pub use` fails to COMPILE rather than silently pushing Tauri back
/// onto a private `hylla-ingest` dep.
#[test]
fn tauri_reaches_the_content_runtime_seam_through_hylla_fe_api() {
    assert_eq!(EMBED_CONTENT_ALGO, hylla_ingest::EMBED_CONTENT_ALGO);
    // Type-identity, not merely name presence: the re-export must BE the ingest item.
    fn _same_type(r: ContentEmbeddingRuntime) -> IngestRuntime {
        r
    }
    let corpus_dim = hylla_config::Resolved {
        value: std::num::NonZeroU32::new(8).expect("nonzero fixture width"),
        provenance: hylla_config::Provenance::Default,
    };
    // Empty cascade = no declared route; fails before any env/network touch.
    let outcome: Result<ContentEmbeddingRuntime, ContentRuntimeError> =
        resolve_content_embedding_runtime(&Cascade::new(), &corpus_dim);
    assert!(matches!(
        outcome,
        Err(ContentRuntimeError::ProviderRouteUnresolved { .. })
    ));
}
