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

use hylla_model::{Scope, SearchHit, VectorSearchMode};
use hylla_storage::{EmbeddingApplyReport, EmbeddingWrite, Storage};

use crate::SearchError;

/// Returns the `k` nearest hits to `embedding` via `storage`'s vector
/// capability under the declared `mode`, optionally restricted to `scope`.
///
/// `k` is `NonZeroU32` (mirroring [`hylla_storage::VectorIndex::top_k`]) —
/// there is no default `k`, per the workspace's no-silent-cap discipline.
/// `mode` is the caller's resolved declaration; an undeclared caller passes
/// [`VectorSearchMode::Exact`].
///
/// # Errors
/// Returns [`SearchError::VectorUnavailable`] if `storage` backs no vector
/// index, or [`SearchError::Storage`] if the underlying lookup fails.
pub async fn vector_search(
    storage: &dyn Storage,
    embedding: &[f32],
    k: NonZeroU32,
    scope: Option<&Scope>,
    mode: VectorSearchMode,
) -> Result<Vec<SearchHit>, SearchError> {
    let index = storage.vector().ok_or(SearchError::VectorUnavailable)?;
    let hits = index.top_k_in(embedding, k, scope, mode).await?;
    Ok(hits)
}

/// Persists one exact embedding-completion batch through `storage`'s vector
/// capability, failing loudly on a vector-less adapter.
///
/// # Errors
/// Returns [`SearchError::VectorUnavailable`] if `storage` backs no vector
/// index, or [`SearchError::Storage`] if any target/dimension/schema/write
/// precondition fails. The underlying batch is all-or-none.
pub async fn apply_embedding_outcomes(
    storage: &dyn Storage,
    scope: &Scope,
    writes: Vec<EmbeddingWrite>,
) -> Result<EmbeddingApplyReport, SearchError> {
    let index = storage.vector().ok_or(SearchError::VectorUnavailable)?;
    Ok(index.apply_embedding_outcomes(scope, writes).await?)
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
        // No embeddings have been written in this test. Completion outcomes
        // already wire through `apply_embedding_outcomes`; this proves
        // `vector_search` reaches the real capability and gets a real (empty,
        // not an error) answer rather than silently failing to call it at all.
        let hits = vector_search(dyn_storage, &embedding, k, None, VectorSearchMode::Exact)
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
        let err = vector_search(dyn_storage, &embedding, k, None, VectorSearchMode::Exact)
            .await
            .expect_err("unconfigured store must be vector-unavailable");
        assert!(matches!(err, SearchError::VectorUnavailable));
    }

    /// `apply_embedding_outcomes` writes through the real adapter capability and the
    /// written HEAD vector is recalled by `vector_search`; a later re-embed
    /// supersedes it (HEAD-only, WG6), so the recall stays a single hit.
    #[tokio::test]
    async fn embedding_outcomes_then_search_round_trip_through_the_capability() {
        use hylla_model::{ArtifactRef, NodeIdBuilder};
        use hylla_storage::{EmbeddingFacet, EmbeddingOutcome};
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure_embedding_dim");
        let n = |v| NonZeroU32::new(v).expect("> 0");
        storage
            .configure_vector_index(hylla_storage_libsql::VectorIndexDeclaration::Approximate(
                hylla_model::AnnIndexParams::new(
                    n(200),
                    n(70),
                    n(24),
                    1.2,
                    hylla_model::NeighborCompression::Float32,
                )
                .expect("valid index parameters"),
            ))
            .expect("declare the index the approximate leg reads");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;

        let artifact = ArtifactRef::new("github.com/hylla-io/search-upsert", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        // V3 existence guard (AF8/`EmbeddingForUnknownNode`): a vector may only
        // be filed under a node the graph actually contains, so seed the exact
        // identity through the PUBLIC write path (real ChangeSet via
        // `Storage::apply`) before upserting its embedding.
        let mut node = make_node(&artifact, "thing", 1);
        node.core.content = Some("eligible search embedding content".to_string());
        assert_eq!(
            node.core.id.as_str(),
            id.as_str(),
            "fixture id == upsert target"
        );
        let fingerprint = node.core.content_fingerprint();
        let snapshot = node.version.version_start;
        dyn_storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed node through apply");

        let mut embedding = vec![0.0f32; TEST_DIM];
        embedding[0] = 1.0;
        let report = apply_embedding_outcomes(
            dyn_storage,
            &scope,
            vec![EmbeddingWrite {
                node_id: id.clone(),
                facet: EmbeddingFacet::Content,
                expected_version_start: snapshot,
                expected_content_fingerprint: fingerprint,
                outcome: EmbeddingOutcome::Embedded(embedding.clone()),
            }],
        )
        .await
        .expect("embedding outcome through the capability");
        assert_eq!(report.embedded, 1);
        assert_eq!(report.rejected_over_cap, 0);

        let k = NonZeroU32::new(5).expect("5 is non-zero");
        let hits = vector_search(
            dyn_storage,
            &embedding,
            k,
            Some(&scope),
            VectorSearchMode::Exact,
        )
        .await
        .expect("vector_search recalls the upserted HEAD vector");
        assert!(hits.iter().any(|h| h.id == id));
        assert!(hits.iter().all(|h| h.approximate == Some(false)));

        let approximate = vector_search(
            dyn_storage,
            &embedding,
            k,
            Some(&scope),
            VectorSearchMode::Approximate {
                candidates: NonZeroU32::new(8).expect("8"),
            },
        )
        .await
        .expect("declared approximate vector_search");
        assert!(approximate.iter().any(|h| h.id == id));
        assert!(
            approximate.iter().all(|h| h.approximate == Some(true)),
            "the declared mode must reach the index: {approximate:?}"
        );

        // Supersede at a later snapshot; recall stays single-hit (HEAD-only).
        let mut superseding = vec![0.0f32; TEST_DIM];
        superseding[TEST_DIM - 1] = 1.0;
        let mut node_v2 = make_node(&artifact, "thing", 2);
        node_v2.core.content = Some("eligible search embedding content v2".to_string());
        let fingerprint_v2 = node_v2.core.content_fingerprint();
        let snapshot_v2 = node_v2.version.version_start;
        dyn_storage
            .apply(make_changeset(scope.clone(), vec![node_v2]))
            .await
            .expect("advance node to snapshot 2");
        apply_embedding_outcomes(
            dyn_storage,
            &scope,
            vec![EmbeddingWrite {
                node_id: id.clone(),
                facet: EmbeddingFacet::Content,
                expected_version_start: snapshot_v2,
                expected_content_fingerprint: fingerprint_v2,
                outcome: EmbeddingOutcome::Embedded(superseding),
            }],
        )
        .await
        .expect("same-node re-embed through the capability");
        let hits_after = vector_search(
            dyn_storage,
            &embedding,
            k,
            Some(&scope),
            VectorSearchMode::Exact,
        )
        .await
        .expect("vector_search after supersede");
        assert_eq!(hits_after.len(), 1, "HEAD-only recall after supersede");
        assert_eq!(hits_after[0].id, id);
    }
}
