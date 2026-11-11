//! A thin wrapper over the storage adapter's capability-probed vector index.
//!
//! [`hylla_storage::Storage::vector`] is a capability probe
//! (`Option<&dyn VectorIndex>`) rather than a method every adapter must
//! implement (SPEC-open "vector-index home" question — not every backend
//! backs one). [`vector_search`] turns the probe-then-maybe-call dance into
//! one call that fails loudly ([`SearchError::VectorUnavailable`]) instead
//! of a caller forgetting to check the probe and getting a confusing
//! `None`-shaped no-op. [`vector_search_weighted`] is the serving path: every
//! ranking path shares one blend, so a surface never ranks vector hits raw.

use std::collections::HashMap;
use std::num::NonZeroU32;

use hylla_model::{NodeId, Page, Scope, SearchHit, Snapshot, VectorSearchMode};
use hylla_storage::{Activation, EmbeddingApplyReport, EmbeddingWrite, Storage};

use crate::SearchError;
use crate::rank::{self, BlendWeights};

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

/// [`vector_search`] run through the whole ranking pipeline, so a refuted node
/// stays on the page but is demoted by rank.
///
/// Retrieves at the DECLARED depth `k · retrieve_depth` and truncates to `k`
/// LAST, reporting the cut on the returned [`Page`]: exploration needs
/// candidates the relevance order did not already serve, and a page cut before
/// ranking cannot supply them. `next_cursor` is `None` — the vector index mints
/// no cursor, so the deeper candidates are not walkable and `truncated` says
/// only that the pipeline saw more than it served.
///
/// Reads activations, never records them — reinforcement stays with the caller
/// that knows what was served. `now` is the recency origin the activation decay
/// measures from.
///
/// # Errors
/// As [`vector_search`], plus [`SearchError::Storage`] when the adapter cannot
/// read activations or the corpus-wide UCB trial count — a page is never ranked
/// with the exploration stage silently dropped.
pub async fn vector_search_weighted(
    storage: &dyn Storage,
    embedding: &[f32],
    k: NonZeroU32,
    scope: Option<&Scope>,
    mode: VectorSearchMode,
    weights: &BlendWeights,
    now: Snapshot,
) -> Result<Page<SearchHit>, SearchError> {
    let hits = vector_search(storage, embedding, retrieval_depth(k, weights), scope, mode).await?;
    if hits.is_empty() {
        return Ok(Page::complete(hits));
    }
    let ids: Vec<NodeId> = hits.iter().map(|hit| hit.id.clone()).collect();
    let activations = storage.activations(&ids).await?;
    let total_retrievals = storage.total_retrievals().await?;
    let ranked = rank_vector_hits(
        hits,
        k.get() as usize,
        &activations,
        total_retrievals,
        weights,
        now,
    );
    let cut = rank::truncate(ranked, k.get() as usize);
    Ok(Page {
        items: cut.items,
        next_cursor: None,
        truncated: cut.elided > 0,
    })
}

/// The caller's `k` WIDENED by the declared `retrieve_depth`, saturating at
/// `u32::MAX` so a host declaring an enormous depth is bounded by the index's
/// own `k` type rather than wrapping.
///
/// **NEVER BELOW `k`.** The depth is a [`hylla_model::DepthMultiple`], whose
/// domain is `>= 1.0`, and that is what makes it true: a depth below one would
/// ask the index for fewer rows than the caller named, and `Page` has no field
/// that can report being served less than was asked for — `truncated` says the
/// pipeline saw MORE than it served.
pub(crate) fn retrieval_depth(k: NonZeroU32, weights: &BlendWeights) -> NonZeroU32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let widened =
        (f64::from(k.get()) * weights.retrieve_depth.get()).min(f64::from(u32::MAX)) as u32;
    NonZeroU32::new(widened).unwrap_or(k)
}

/// Normalise → fuse → blend → explore, over one leg's candidates.
///
/// The cosine base is normalised onto the shared range BEFORE the gate sees it
/// (see [`rank::Normalized::from_cosine`]): the adapter's base is raw cosine in
/// `[-1, 1]`, and a multiplicative gate applied to a negative base makes it
/// LESS negative, so veracity would promote a poor hit.
///
/// Fusion is this leg's own normalised score and no cross-leg arithmetic happens
/// before it; [`crate::query`] is where legs fuse.
fn rank_vector_hits(
    hits: Vec<SearchHit>,
    k: usize,
    activations: &HashMap<NodeId, Activation>,
    total_retrievals: u64,
    weights: &BlendWeights,
    now: Snapshot,
) -> Vec<SearchHit> {
    let staged = rank::Normalized::from_cosine(hits, weights.base_scale);
    let blended = rank::blend(staged, activations, weights, now);
    rank::explore(blended, k, activations, total_retrievals, weights)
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

    use hylla_storage_sqlite::SqliteStorage;

    use super::*;

    /// The vector width these tests configure — a PARAMETER, not a contract
    /// (dim-as-parameter ruling DL-88/89). Storage backs a vector index ONLY
    /// once a width is configured, so every vector test sets one first.
    const TEST_DIM: usize = 8;

    #[tokio::test]
    async fn vector_search_delegates_to_the_real_adapter_capability() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;
        assert!(
            dyn_storage.vector().is_some(),
            "the SQLite adapter backs a vector index once a width is configured \
             (capability-activation); `SearchError::VectorUnavailable` exists for \
             an adapter/store that backs none"
        );
    }

    /// The other side of capability-activation: an UNCONFIGURED store probes
    /// vector-less, so `vector_search` fails loud with `VectorUnavailable`
    /// rather than a guessed-width query.
    #[tokio::test]
    async fn vector_search_on_an_unconfigured_store_is_unavailable() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let dyn_storage: &dyn Storage = &storage;
        let embedding = vec![0.0f32; TEST_DIM];
        let k = NonZeroU32::new(1).expect("1 is non-zero");
        let err = vector_search(dyn_storage, &embedding, k, None, VectorSearchMode::Exact)
            .await
            .expect_err("unconfigured store must be vector-unavailable");
        assert!(matches!(err, SearchError::VectorUnavailable));
    }

    use crate::rank::shipped_default_weights as w;

    /// Seeds one node through `apply` and files `vector` as its content
    /// embedding, so the index holds exactly what the test declares.
    async fn seed(
        storage: &dyn Storage,
        artifact: &hylla_model::ArtifactRef,
        segment: &str,
        veracity: Option<f32>,
        vector: Vec<f32>,
    ) -> NodeId {
        use hylla_storage::{EmbeddingFacet, EmbeddingOutcome};
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(artifact, segment, 1);
        node.core.content = Some(format!("content of {segment}"));
        node.core.veracity = veracity;
        let id = node.core.id.clone();
        let fingerprint = node.core.content_fingerprint();
        let version_start = node.version.version_start;
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed node");
        apply_embedding_outcomes(
            storage,
            &scope,
            vec![EmbeddingWrite {
                node_id: id.clone(),
                facet: EmbeddingFacet::Content,
                expected_version_start: version_start,
                expected_content_fingerprint: fingerprint,
                outcome: EmbeddingOutcome::Embedded(vector),
            }],
        )
        .await
        .expect("seed embedding");
        id
    }

    async fn vector_store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    /// Equal distance, so veracity is the only difference. The index's own
    /// tie-break puts the refuted node first; the blend must demote it, and
    /// must keep it on the page.
    #[tokio::test]
    async fn weighted_vector_search_demotes_a_refuted_node_below_an_equal_distance_clean_one() {
        let storage = vector_store().await;
        let dyn_storage: &dyn Storage = &storage;
        let artifact =
            hylla_model::ArtifactRef::new("github.com/hylla-io/vector-blend", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let mut same = vec![0.0f32; TEST_DIM];
        same[0] = 1.0;
        let refuted = seed(dyn_storage, &artifact, "a_refuted", Some(0.0), same.clone()).await;
        let clean = seed(dyn_storage, &artifact, "b_clean", None, same.clone()).await;
        let k = NonZeroU32::new(8).unwrap();

        let raw = vector_search(dyn_storage, &same, k, Some(&scope), VectorSearchMode::Exact)
            .await
            .expect("raw");
        assert_eq!(
            raw.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec![refuted.clone(), clean.clone()],
            "control: unblended, the tie-break serves the refuted node first"
        );
        assert_eq!(raw[0].score, raw[1].score, "control: equal distance");

        let ranked = vector_search_weighted(
            dyn_storage,
            &same,
            k,
            Some(&scope),
            VectorSearchMode::Exact,
            &w(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("weighted");
        assert_eq!(
            ranked
                .items
                .iter()
                .map(|h| h.id.clone())
                .collect::<Vec<_>>(),
            vec![clean, refuted],
            "the refuted node is demoted by rank and stays served"
        );
        assert!(ranked.items[1].score < ranked.items[0].score);
    }

    /// The negative twin of the test above. Fully opposed vectors sit at the
    /// bottom of the cosine range, so both land on the gate's zero base and
    /// every blended score is equal — the one case where suppression rests
    /// entirely on the tie-break rather than on arithmetic.
    #[tokio::test]
    async fn weighted_vector_search_demotes_a_refuted_node_at_equal_negative_similarity() {
        let storage = vector_store().await;
        let dyn_storage: &dyn Storage = &storage;
        let artifact =
            hylla_model::ArtifactRef::new("github.com/hylla-io/vector-blend-neg", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let mut query = vec![0.0f32; TEST_DIM];
        query[0] = 1.0;
        let mut opposed = vec![0.0f32; TEST_DIM];
        opposed[0] = -1.0;
        let refuted = seed(
            dyn_storage,
            &artifact,
            "a_refuted",
            Some(0.0),
            opposed.clone(),
        )
        .await;
        let clean = seed(dyn_storage, &artifact, "b_clean", None, opposed.clone()).await;
        let k = NonZeroU32::new(8).unwrap();

        let raw = vector_search(
            dyn_storage,
            &query,
            k,
            Some(&scope),
            VectorSearchMode::Exact,
        )
        .await
        .expect("raw");
        assert!(
            raw[0].score < 0.0,
            "control: opposed vectors score below zero, got {}",
            raw[0].score
        );
        assert_eq!(raw[0].score, raw[1].score, "control: equal distance");
        assert_eq!(
            raw.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec![refuted.clone(), clean.clone()],
            "control: unblended, the tie-break serves the refuted node first"
        );

        let ranked = vector_search_weighted(
            dyn_storage,
            &query,
            k,
            Some(&scope),
            VectorSearchMode::Exact,
            &w(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("weighted");
        assert_eq!(
            ranked
                .items
                .iter()
                .map(|h| h.id.clone())
                .collect::<Vec<_>>(),
            vec![clean, refuted],
            "the refuted node is demoted by rank and stays served"
        );
    }

    /// Widening `k` may ADD hits; it may never REORDER the ones both pages
    /// already had, and a node's blended score must be the same in both pages.
    /// Anything the blend derives from the PAGE — a base rescaled to its
    /// extremes, a UCB trial count summed over its rows — makes the served
    /// order a function of `k`, so the shared pair swaps when a third, further
    /// node joins.
    #[tokio::test]
    async fn widening_k_never_reorders_the_hits_both_pages_share() {
        let storage = vector_store().await;
        let dyn_storage: &dyn Storage = &storage;
        let artifact =
            hylla_model::ArtifactRef::new("github.com/hylla-io/vector-k-stable", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let mut query = vec![0.0f32; TEST_DIM];
        query[0] = 1.0;

        // cos 0.9 / 0.4 / -1.0 against `query`: the near pair is what both
        // pages share, the opposed one is what only the wider page adds.
        let unit = |x: f32| {
            let mut v = vec![0.0f32; TEST_DIM];
            v[0] = x;
            v[1] = (1.0 - x * x).max(0.0).sqrt();
            v
        };
        // Partial veracity, so the gate's per-hit factor differs across the
        // shared pair — the condition under which an added constant reorders.
        let partial = seed(dyn_storage, &artifact, "a_partial", Some(0.9), unit(0.9)).await;
        let clean = seed(dyn_storage, &artifact, "b_clean", None, unit(0.4)).await;
        let far = seed(dyn_storage, &artifact, "c_far", None, unit(-1.0)).await;
        // The one recorded trial sits on the node ONLY the wider page holds: a
        // trial count summed from the page is zero on one page and non-zero on
        // the other, so every UCB bonus moves with `k`.
        dyn_storage
            .record_activation(std::slice::from_ref(&far), Snapshot::committed(1).unwrap())
            .await
            .expect("seed the corpus trial");

        async fn page(
            storage: &dyn Storage,
            query: &[f32],
            scope: &Scope,
            k: u32,
        ) -> Vec<SearchHit> {
            vector_search_weighted(
                storage,
                query,
                NonZeroU32::new(k).unwrap(),
                Some(scope),
                VectorSearchMode::Exact,
                &w(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("weighted")
            .items
        }

        let narrow = page(dyn_storage, &query, &scope, 2).await;
        let wide = page(dyn_storage, &query, &scope, 3).await;
        let ids = |hits: &[SearchHit]| hits.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        let narrow_ids = ids(&narrow);
        let wide_ids = ids(&wide);
        assert_eq!(
            narrow_ids.len(),
            2,
            "control: the narrow page is the near pair"
        );
        assert!(narrow_ids.contains(&partial) && narrow_ids.contains(&clean));
        assert_eq!(wide_ids.len(), 3, "control: the wider page really widened");
        assert_eq!(
            dyn_storage.total_retrievals().await.expect("trial count"),
            1,
            "control: the corpus really carries the trial the bonus reads"
        );
        let shared: Vec<NodeId> = wide_ids
            .iter()
            .filter(|id| narrow_ids.contains(id))
            .cloned()
            .collect();
        assert_eq!(
            shared, narrow_ids,
            "the order of the shared hits must not depend on k"
        );

        // The corpus property under the ordering: one node, two queries that
        // return it, ONE blended score. An ordering can agree by luck; a score
        // that moved says the bonus was read off the page.
        for id in &narrow_ids {
            let in_narrow = narrow.iter().find(|h| &h.id == id).expect("in narrow");
            let in_wide = wide.iter().find(|h| &h.id == id).expect("in wide");
            assert_eq!(
                in_narrow.score, in_wide.score,
                "{id} carries a different bonus on a wider page"
            );
        }
    }

    #[tokio::test]
    async fn weighted_vector_search_records_no_activation() {
        let storage = vector_store().await;
        let dyn_storage: &dyn Storage = &storage;
        let artifact =
            hylla_model::ArtifactRef::new("github.com/hylla-io/vector-blend-ro", "main").unwrap();
        let mut v = vec![0.0f32; TEST_DIM];
        v[1] = 1.0;
        let id = seed(dyn_storage, &artifact, "only", None, v.clone()).await;
        let hits = vector_search_weighted(
            dyn_storage,
            &v,
            NonZeroU32::new(4).unwrap(),
            None,
            VectorSearchMode::Exact,
            &w(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("weighted");
        assert_eq!(hits.items.len(), 1);
        let acts = dyn_storage
            .activations(std::slice::from_ref(&id))
            .await
            .expect("activations");
        assert!(acts.is_empty(), "ranking must never reinforce: {acts:?}");
    }

    fn scored(name: &str, score: f32, veracity: Option<f32>) -> SearchHit {
        let artifact = hylla_model::ArtifactRef::new("github.com/me/foo", "main").unwrap();
        SearchHit {
            id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment(name)
                .build(),
            kind: "code.Function".into(),
            name: name.into(),
            language: None,
            score,
            veracity: veracity.map(|v| hylla_model::Veracity::new(v).unwrap()),
            matched_facet: None,
            approximate: Some(false),
            match_tier: hylla_model::MatchTier::Blended,
            explored: None,
        }
    }

    /// Veracity may never PROMOTE. The adapter's base is RAW cosine, and a
    /// negative one multiplied by a veracity gate gets LESS negative, so the
    /// normalisation onto a non-negative range is what makes the gate demote.
    ///
    /// The refuted hit here is the NEARER of the two, and it must still lose:
    /// `-0.3 · 0` is `0` and beats a clean `-0.8`, whereas on the normalised
    /// range `3.5 · 0` is `0` and loses to a clean `1.0`.
    #[test]
    fn a_negative_similarity_never_lets_the_gate_promote_a_refuted_node() {
        let refuted = scored("refuted", -0.3, Some(0.0));
        let clean = scored("clean", -0.8, None);
        assert!(
            f64::from(refuted.score) * 0.0 > f64::from(clean.score),
            "control: on the RAW base the gate promotes the refuted hit"
        );
        let ranked = rank_vector_hits(
            vec![refuted, clean],
            2,
            &HashMap::new(),
            0,
            &w(),
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(ranked[0].name.as_str(), "clean");
        assert_eq!(ranked[1].name.as_str(), "refuted");
        assert!(
            ranked.iter().all(|h| h.score >= 0.0),
            "no hit may reach the gate on a negative base: {ranked:?}"
        );
    }

    /// A hit's blended score reads that hit alone: adding a further-away
    /// neighbour to the page must not move it. A bound taken from the returned
    /// page is the published failure this replaces.
    #[test]
    fn a_hits_blended_score_does_not_move_when_the_page_gains_a_worse_hit() {
        let rank = |hits: Vec<SearchHit>| {
            let k = hits.len();
            rank_vector_hits(
                hits,
                k,
                &HashMap::new(),
                7,
                &w(),
                Snapshot::committed(1).unwrap(),
            )
        };
        let alone = rank(vec![scored("x", 0.4, None)]);
        let paired = rank(vec![scored("x", 0.4, None), scored("far", -0.9, None)]);
        assert_eq!(alone[0].score, paired[0].score);
    }

    /// SIMILARITY decides vector order however large the corpus-wide trial
    /// count grows. Run at a scale where an additive exploration term inverts
    /// it: a cosine `-1.0` never-served node against a cosine `1.0` node served
    /// 2000 times.
    #[tokio::test]
    async fn similarity_decides_the_order_at_a_trial_count_far_past_the_inversion_point() {
        let storage = vector_store().await;
        let dyn_storage: &dyn Storage = &storage;
        let artifact =
            hylla_model::ArtifactRef::new("github.com/hylla-io/vector-scale", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let unit = |x: f32| {
            let mut v = vec![0.0f32; TEST_DIM];
            v[0] = x;
            v[1] = (1.0 - x * x).max(0.0).sqrt();
            v
        };
        // The measured inversion: a cosine -1.0 never-served node beat a cosine
        // 1.0 served-once node once N passed ~340.
        let near = seed(dyn_storage, &artifact, "a_near", None, unit(1.0)).await;
        let opposed = seed(dyn_storage, &artifact, "b_opposed", None, unit(-1.0)).await;
        dyn_storage
            .record_activation(&vec![near.clone(); 2_000], Snapshot::committed(1).unwrap())
            .await
            .expect("record_activation");
        let trials = dyn_storage.total_retrievals().await.expect("trials");
        assert!(
            trials > 340,
            "precondition: past the measured inversion point, got {trials}"
        );

        let ranked = vector_search_weighted(
            dyn_storage,
            &unit(1.0),
            NonZeroU32::new(2).unwrap(),
            Some(&scope),
            VectorSearchMode::Exact,
            &w(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("weighted");
        assert_eq!(
            ranked
                .items
                .iter()
                .map(|h| h.id.clone())
                .collect::<Vec<_>>(),
            vec![near, opposed],
            "the nearest hit must stay first however many trials the corpus has recorded"
        );
    }

    /// The vector leg retrieves at its DECLARED depth and truncates to the
    /// caller's `k` LAST, saying so — a page cut before ranking could not have
    /// fed the exploration stage, and a silent cut reads as a complete answer.
    #[tokio::test]
    async fn the_vector_leg_retrieves_past_k_and_reports_the_truncation() {
        let storage = vector_store().await;
        let dyn_storage: &dyn Storage = &storage;
        let artifact =
            hylla_model::ArtifactRef::new("github.com/hylla-io/vector-truncate", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let unit = |x: f32| {
            let mut v = vec![0.0f32; TEST_DIM];
            v[0] = x;
            v[1] = (1.0 - x * x).max(0.0).sqrt();
            v
        };
        for i in 0..12u32 {
            seed(
                dyn_storage,
                &artifact,
                &format!("n{i:02}"),
                None,
                unit(1.0 - f32::from(u16::try_from(i).unwrap()) / 12.0),
            )
            .await;
        }

        let k = NonZeroU32::new(4).unwrap();
        let ranked = vector_search_weighted(
            dyn_storage,
            &unit(1.0),
            k,
            Some(&scope),
            VectorSearchMode::Exact,
            &w(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("weighted");
        assert_eq!(ranked.items.len(), 4, "the caller's k is what is served");
        assert!(
            ranked.truncated,
            "the leg saw more than it served and must say so"
        );
        assert_eq!(
            ranked.next_cursor, None,
            "the vector index mints no cursor, so none may be claimed"
        );

        // A `k` wider than the corpus cuts nothing, and must not claim it did.
        let whole = vector_search_weighted(
            dyn_storage,
            &unit(1.0),
            NonZeroU32::new(64).unwrap(),
            Some(&scope),
            VectorSearchMode::Exact,
            &w(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("weighted");
        assert_eq!(whole.items.len(), 12);
        assert!(!whole.truncated);
    }

    /// The under-serve the `retrieve_depth >= 1.0` domain exists to stop: a
    /// depth of `0.5` turns a `k` of 8 into a retrieval of 4, and the page then
    /// reports `truncated: false` — asked for 8, served 4, told nothing was
    /// cut. Over every depth the domain admits, the widened `k` is never below
    /// the caller's own.
    #[test]
    fn a_declared_depth_never_asks_the_index_for_less_than_the_caller_did() {
        for depth in [1.0, 1.000_000_000_000_000_2, 1.5, 2.0, 3.0, 1e9, f64::MAX] {
            let weights = BlendWeights {
                retrieve_depth: hylla_model::DepthMultiple::new(depth).unwrap(),
                ..w()
            };
            for k in [1u32, 2, 7, 8, 1_000, u32::MAX] {
                let k = NonZeroU32::new(k).unwrap();
                assert!(
                    retrieval_depth(k, &weights) >= k,
                    "depth {depth} narrowed k {k} to {}",
                    retrieval_depth(k, &weights)
                );
            }
        }
    }

    /// The whole reason the depth is widened: at `k = 4` over a 12-node corpus
    /// the leg retrieves 12, so the exploration stage has candidates relevance
    /// never served — and at depth `1.0` it has exactly the served window.
    #[test]
    fn the_declared_depth_is_what_widens_the_candidate_pool() {
        let k = NonZeroU32::new(4).unwrap();
        assert_eq!(
            retrieval_depth(k, &w()).get(),
            12,
            "the shipped depth is 3x"
        );
        let narrow = BlendWeights {
            retrieve_depth: hylla_model::DepthMultiple::new(1.0).unwrap(),
            ..w()
        };
        assert_eq!(
            retrieval_depth(k, &narrow).get(),
            4,
            "a declared 1.0 narrows exploration to the served window"
        );
    }

    /// `apply_embedding_outcomes` writes through the real adapter capability and the
    /// written HEAD vector is recalled by `vector_search`; a later re-embed
    /// supersedes it (HEAD-only, WG6), so the recall stays a single hit. The
    /// approximate mode reaches the adapter as declared and comes back as the
    /// adapter's typed refusal, never as exact hits under its name.
    #[tokio::test]
    async fn embedding_outcomes_then_search_round_trip_through_the_capability() {
        use hylla_model::{ArtifactRef, NodeIdBuilder};
        use hylla_storage::{EmbeddingFacet, EmbeddingOutcome};
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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

        let refused = vector_search(
            dyn_storage,
            &embedding,
            k,
            Some(&scope),
            VectorSearchMode::Approximate {
                candidates: NonZeroU32::new(8).expect("8"),
            },
        )
        .await
        .expect_err("this store answers exact search only");
        let SearchError::Storage(hylla_storage::StorageError::Backend(cause)) = &refused else {
            panic!("the declared mode must reach the adapter: {refused:?}");
        };
        assert!(
            matches!(
                cause.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
                Some(hylla_storage_sqlite::SqliteError::ApproximateSearchUnavailable)
            ),
            "{cause:?}"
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
