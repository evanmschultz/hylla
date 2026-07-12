//! A thin wrapper over the storage adapter's capability-probed vector index.
//!
//! [`hylla_storage::Storage::vector`] is a capability probe
//! (`Option<&dyn VectorIndex>`) rather than a method every adapter must
//! implement (SPEC-open "vector-index home" question — not every backend
//! backs one). [`vector_search`] turns the probe-then-maybe-call dance into
//! one call that fails loudly ([`SearchError::VectorUnavailable`]) instead
//! of a caller forgetting to check the probe and getting a confusing
//! `None`-shaped no-op.

use std::num::NonZeroU32;

use hylla_model::{Scope, SearchHit};
use hylla_storage::Storage;

use crate::SearchError;

/// Returns the `k` nearest hits to `embedding` via `storage`'s vector
/// capability, optionally restricted to `scope`.
///
/// `k` is `NonZeroU32` (mirroring [`hylla_storage::VectorIndex::top_k`]) —
/// there is no default `k`, per the workspace's no-silent-cap discipline.
///
/// # Errors
/// Returns [`SearchError::VectorUnavailable`] if `storage` backs no vector
/// index, or [`SearchError::Storage`] if the underlying lookup fails.
pub async fn vector_search(
    storage: &dyn Storage,
    embedding: &[f32],
    k: NonZeroU32,
    scope: Option<&Scope>,
) -> Result<Vec<SearchHit>, SearchError> {
    let index = storage.vector().ok_or(SearchError::VectorUnavailable)?;
    let hits = index.top_k(embedding, k, scope).await?;
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_storage_libsql::LibsqlStorage;

    use super::*;

    #[tokio::test]
    async fn vector_search_delegates_to_the_real_adapter_capability() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_vector_schema()
            .await
            .expect("ensure_vector_schema");

        let dyn_storage: &dyn Storage = &storage;
        let embedding = vec![0.0f32; 8];
        let k = NonZeroU32::new(3).expect("3 is non-zero");
        // No embeddings have been written yet (write-side wiring is future
        // work per this module's `vector.rs` sibling in
        // `hylla-storage-libsql`) — this proves `vector_search` reaches the
        // real capability and gets a real (empty, not an error) answer
        // rather than silently failing to call it at all.
        let hits = vector_search(dyn_storage, &embedding, k, None)
            .await
            .expect("vector_search against an empty index must succeed with zero hits");
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn vector_search_probes_the_real_capability_as_present() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;
        assert!(
            dyn_storage.vector().is_some(),
            "the libsql adapter backs a vector index per Wave 1 U1.9 — \
             `SearchError::VectorUnavailable` exists for a future adapter \
             that does not"
        );
    }
}
