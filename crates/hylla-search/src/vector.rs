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

use hylla_model::{NodeId, Scope, SearchHit, Snapshot};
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

/// Writes `node_id`'s `embedding` through `storage`'s vector capability,
/// WINDOW-STAMPED at `snapshot` (WG6) — the consumer-facing embedding-write
/// path (E4C/EM2B) that turns the `Storage::vector()` probe-then-call dance into
/// one call, failing loudly ([`SearchError::VectorUnavailable`]) on a
/// vector-less adapter rather than silently no-op'ing.
///
/// A re-embed at a LATER `snapshot` closes the prior HEAD window and opens a new
/// one (no clobber); a same-or-earlier one overwrites in place. See
/// [`hylla_storage::VectorIndex::upsert_node_embedding`] for the full semantics.
///
/// # Errors
/// Returns [`SearchError::VectorUnavailable`] if `storage` backs no vector
/// index, or [`SearchError::Storage`] if the underlying write fails (dimension
/// mismatch, missing/unconfigured schema, driver error — the typed cause is
/// downcastable through the wrapped [`hylla_storage::StorageError`]).
pub async fn vector_upsert(
    storage: &dyn Storage,
    scope: &Scope,
    node_id: &NodeId,
    snapshot: Snapshot,
    embedding: &[f32],
) -> Result<(), SearchError> {
    let index = storage.vector().ok_or(SearchError::VectorUnavailable)?;
    index
        .upsert_node_embedding(scope, node_id, snapshot, embedding)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_storage_libsql::LibsqlStorage;

    use super::*;

    /// The vector width these tests configure — a PARAMETER, not a contract
    /// (dim-as-parameter ruling DL-88/89). Storage backs a vector index ONLY
    /// once a width is configured, so every vector test sets one first.
    const TEST_DIM: usize = 8;

    #[tokio::test]
    async fn vector_search_delegates_to_the_real_adapter_capability() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");

        let dyn_storage: &dyn Storage = &storage;
        let embedding = vec![0.0f32; TEST_DIM];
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
    async fn vector_search_probes_the_real_capability_as_present_once_configured() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;
        assert!(
            dyn_storage.vector().is_some(),
            "the libsql adapter backs a vector index once a width is configured \
             (capability-activation); `SearchError::VectorUnavailable` exists for \
             an adapter/store that backs none"
        );
    }

    /// The other side of capability-activation: an UNCONFIGURED store probes
    /// vector-less, so `vector_search` fails loud with `VectorUnavailable`
    /// rather than a guessed-width query.
    #[tokio::test]
    async fn vector_search_on_an_unconfigured_store_is_unavailable() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;
        let embedding = vec![0.0f32; TEST_DIM];
        let k = NonZeroU32::new(1).expect("1 is non-zero");
        let err = vector_search(dyn_storage, &embedding, k, None)
            .await
            .expect_err("unconfigured store must be vector-unavailable");
        assert!(matches!(err, SearchError::VectorUnavailable));
    }

    /// `vector_upsert` writes through the real adapter capability and the
    /// written HEAD vector is recalled by `vector_search`; a later re-embed
    /// supersedes it (HEAD-only, WG6), so the recall stays a single hit.
    #[tokio::test]
    async fn vector_upsert_then_search_round_trips_through_the_capability() {
        use hylla_model::{ArtifactRef, NodeIdBuilder, Snapshot};
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;

        let artifact = ArtifactRef::new("github.com/hylla-io/search-upsert", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        // V3 existence guard (AF8/`EmbeddingForUnknownNode`): a vector may only
        // be filed under a node the graph actually contains, so seed the exact
        // identity through the PUBLIC write path (real ChangeSet via
        // `Storage::apply`) before upserting its embedding.
        let node = make_node(&artifact, "thing", 1);
        assert_eq!(
            node.core.id.as_str(),
            id.as_str(),
            "fixture id == upsert target"
        );
        dyn_storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed node through apply");

        let mut embedding = vec![0.0f32; TEST_DIM];
        embedding[0] = 1.0;
        vector_upsert(
            dyn_storage,
            &scope,
            &id,
            Snapshot::committed(1).expect("committed(1)"),
            &embedding,
        )
        .await
        .expect("vector_upsert through the capability");

        let k = NonZeroU32::new(5).expect("5 is non-zero");
        let hits = vector_search(dyn_storage, &embedding, k, Some(&scope))
            .await
            .expect("vector_search recalls the upserted HEAD vector");
        assert!(hits.iter().any(|h| h.id == id));

        // Supersede at a later snapshot; recall stays single-hit (HEAD-only).
        let mut superseding = vec![0.0f32; TEST_DIM];
        superseding[TEST_DIM - 1] = 1.0;
        vector_upsert(
            dyn_storage,
            &scope,
            &id,
            Snapshot::committed(2).expect("committed(2)"),
            &superseding,
        )
        .await
        .expect("re-embed through the capability");
        let hits_after = vector_search(dyn_storage, &embedding, k, Some(&scope))
            .await
            .expect("vector_search after supersede");
        assert_eq!(hits_after.len(), 1, "HEAD-only recall after supersede");
        assert_eq!(hits_after[0].id, id);
    }
}
