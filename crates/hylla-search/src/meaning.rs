//! Search by meaning, and the mixed search that runs keyword and meaning side by side.
//!
//! A meaning search that cannot run never comes back empty for that reason.
//! Meaning search answers with keyword hits, and mixed search with its keyword
//! half; each answer carries a [`Limited`] mark, a field every client can show.
//! The mark names the kind of the cause ([`LimitedKind`]), the cause in words,
//! and, where the store counts it cheaply, how many nodes have no vector yet.
//!
//! A store without a vector index is checked before the query is embedded, so that
//! answer does not depend on whether the model is up. An artifact ingested
//! structural-only and a storage failure stay errors: those are not a model
//! that is down.
//!
//! [`ModelRoute`] is the one adapter from a client's declared model route to
//! [`QueryEmbedder`]: the client hands it the model call, or why it has none.

use std::fmt::Display;
use std::future::Future;
use std::num::NonZeroU32;

use hylla_model::weights::UnitWeight;
use hylla_model::{
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot, SnapshotPredicate, VectorSearchMode,
};
use hylla_storage::Storage;
use serde::Serialize;

use crate::query::{FusionWeights, HybridQuery, HybridResult, KeywordLeg, VectorLeg, hybrid};
use crate::rank::BlendWeights;
use crate::{SearchError, keyword, vector};

/// Turns a query's text into its embedding. A client puts its model route
/// behind this, so the search logic stays here and a test uses a small fake.
pub trait QueryEmbedder {
    /// The query's embedding, or why it could not be made.
    fn embed_query(
        &self,
        text: &str,
    ) -> impl Future<Output = Result<Vec<f32>, EmbedFailure>> + Send;
}

/// Why a query could not be embedded: the kind of the cause, and the cause in
/// words a caller can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedFailure {
    /// What kind of cause it is.
    pub kind: LimitedKind,
    /// The cause, as the model route named it.
    pub cause: String,
}

impl EmbedFailure {
    /// The model server could not be reached, refused, or answered no vector.
    #[must_use]
    pub fn model_unreachable(cause: impl Into<String>) -> Self {
        Self {
            kind: LimitedKind::ModelUnreachable,
            cause: cause.into(),
        }
    }

    /// No usable embedding declaration: none is declared, or it cannot be
    /// resolved.
    #[must_use]
    pub fn declaration_broken(cause: impl Into<String>) -> Self {
        Self {
            kind: LimitedKind::DeclarationBroken,
            cause: cause.into(),
        }
    }
}

/// One model call: the vectors for the inputs, one per input, or the
/// client's error.
pub type ModelCall<'a, E> =
    std::pin::Pin<Box<dyn Future<Output = Result<Vec<Vec<f32>>, E>> + Send + 'a>>;

/// A client's declared model route as a [`QueryEmbedder`]: the model call, or
/// why there is none. A route that is missing or broken fails as
/// [`LimitedKind::DeclarationBroken`]; a model call that fails, or answers no
/// vector, fails as [`LimitedKind::ModelUnreachable`].
///
/// The call takes the query's text and answers one vector per input, as an
/// embedding client does.
pub struct ModelRoute<F>(Result<F, String>);

impl<F> ModelRoute<F> {
    /// `route` is the model call, or why this host has none.
    #[must_use]
    pub fn new(route: Result<F, String>) -> Self {
        Self(route)
    }
}

impl<F, Fut, E> QueryEmbedder for ModelRoute<F>
where
    F: Fn(String) -> Fut + Sync,
    Fut: Future<Output = Result<Vec<Vec<f32>>, E>> + Send,
    E: Display,
{
    fn embed_query(
        &self,
        text: &str,
    ) -> impl Future<Output = Result<Vec<f32>, EmbedFailure>> + Send {
        let call = match &self.0 {
            Ok(call) => Ok(call(text.to_owned())),
            Err(why) => Err(EmbedFailure::declaration_broken(why.clone())),
        };
        async move {
            let answer = call?
                .await
                .map_err(|error| EmbedFailure::model_unreachable(error.to_string()))?;
            answer.into_iter().next().ok_or_else(|| {
                EmbedFailure::model_unreachable("the model answered no vector for the query")
            })
        }
    }
}

/// Why an answer is limited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitedReason {
    /// The meaning search did not run, so the hits are keyword hits.
    MeaningSearchFailed,
}

impl LimitedReason {
    /// The wire tag, as serde writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MeaningSearchFailed => "meaning-search-failed",
        }
    }
}

/// The kind of cause behind a [`Limited`] answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitedKind {
    /// The model server could not be reached, refused, or answered no vector.
    ModelUnreachable,
    /// No usable embedding declaration: none is declared, or it cannot be
    /// resolved.
    DeclarationBroken,
    /// The store serves no vectors: none were made, or it was opened without
    /// them. Nothing can be searched by meaning.
    NoVectors,
}

impl LimitedKind {
    /// The wire tag, as serde writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModelUnreachable => "model-unreachable",
            Self::DeclarationBroken => "declaration-broken",
            Self::NoVectors => "no-vectors",
        }
    }
}

/// The mark on an answer whose meaning search could not run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Limited {
    /// Why the answer is limited.
    pub reason: LimitedReason,
    /// The kind of the cause.
    pub kind: LimitedKind,
    /// The cause, in words.
    pub cause: String,
    /// One sentence a person reads: what failed, why, what the hits are, and
    /// the count when there is one.
    pub message: String,
    /// How many nodes have no vector to search by, where the store counts it
    /// cheaply: a store that serves no vectors counts every node in the scope.
    /// Omitted where the store does not count it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_embedded_yet: Option<u64>,
}

/// Which search the mark is on: it changes only the sentence.
#[derive(Debug, Clone, Copy)]
enum Search {
    Meaning,
    Mixed,
}

impl Limited {
    fn new(search: Search, failure: EmbedFailure, not_embedded_yet: Option<u64>) -> Self {
        let EmbedFailure { kind, cause } = failure;
        let mut message = match search {
            Search::Meaning => {
                format!("The meaning search could not run ({cause}). These are keyword hits.")
            }
            Search::Mixed => format!(
                "The meaning half of this mixed search could not run ({cause}). These are keyword hits only."
            ),
        };
        if let Some(count) = not_embedded_yet {
            let nodes = if count == 1 { "node has" } else { "nodes have" };
            message.push_str(&format!(" {count} {nodes} no vector to search by."));
        }
        Self {
            reason: LimitedReason::MeaningSearchFailed,
            kind,
            cause,
            message,
            not_embedded_yet,
        }
    }
}

fn no_vectors(cause: &str, missing: u64) -> (EmbedFailure, Option<u64>) {
    (
        EmbedFailure {
            kind: LimitedKind::NoVectors,
            cause: cause.to_owned(),
        },
        Some(missing),
    )
}

/// A store without an index cannot embed for search. With an index, report a
/// model failure first, or a vectorless scope when the model answers.
async fn embed_unless_vectorless<E: QueryEmbedder + Sync + ?Sized>(
    storage: &dyn Storage,
    embedder: &E,
    scope: Option<&Scope>,
    text: &str,
) -> Result<Result<Vec<f32>, (EmbedFailure, Option<u64>)>, SearchError> {
    let Some(index) = storage.vector() else {
        let counts = storage
            .node_counts(NodeQuery {
                scope: scope.cloned(),
                ..Default::default()
            })
            .await?;
        return Ok(Err(no_vectors(
            "this store serves no vectors",
            counts.iter().map(|c| c.nodes).sum(),
        )));
    };
    // A configured index reports route failures even when its scope is empty.
    let embedding = match embedder.embed_query(text).await {
        Ok(vector) => vector,
        Err(failure) => return Ok(Err((failure, None))),
    };
    if let Some(missing) = index.vectorless_node_count(scope).await? {
        return Ok(Err(no_vectors("the search scope has no vectors", missing)));
    }
    // A model response of the wrong width remains a loud storage error in either
    // search mode, not a limited page (card 0f26d5ab-136e-4dc8-b7f5-9787e07c87b2).
    Ok(Ok(embedding))
}

/// A meaning search's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct MeaningAnswer {
    /// The hits: nearest neighbours, or keyword hits when [`Self::limited`] is set.
    pub page: Page<SearchHit>,
    /// Set when the meaning search could not run.
    pub limited: Option<Limited>,
}

/// A mixed search's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct MixedAnswer {
    /// The fused hits. With [`Self::limited`] set, only the keyword half ran.
    pub result: HybridResult,
    /// Set when the meaning half could not run.
    pub limited: Option<Limited>,
}

/// Search by meaning: embed `query.query`, then the weighted nearest-neighbour
/// search over `query.scope`, cut to `k`.
///
/// With a configured index, a vectorless scope and an unavailable model report
/// the model failure. When meaning search cannot run, it answers with the keyword hits the same
/// `query` finds, at most `k` rows, and marks the answer [`Limited`]. That
/// page hands out no cursor: the same request, a meaning search, takes none.
///
/// # Errors
/// As [`vector::vector_search_weighted`] and [`keyword::search_weighted`]: a
/// storage failure.
pub async fn meaning_search<E: QueryEmbedder + Sync + ?Sized>(
    storage: &dyn Storage,
    embedder: &E,
    query: SearchQuery,
    k: NonZeroU32,
    mode: VectorSearchMode,
    weights: &BlendWeights,
    now: Snapshot,
) -> Result<MeaningAnswer, SearchError> {
    match embed_unless_vectorless(storage, embedder, query.scope.as_ref(), &query.query).await? {
        Ok(embedding) => {
            let page = vector::vector_search_weighted(
                storage,
                &embedding,
                k,
                query.scope.as_ref(),
                mode,
                weights,
                now,
            )
            .await?;
            Ok(MeaningAnswer {
                page,
                limited: None,
            })
        }
        Err((failure, not_embedded_yet)) => {
            let query = SearchQuery {
                page_rows: Some(k),
                ..query
            };
            let page = keyword::search_weighted(storage, query, weights, now).await?;
            Ok(MeaningAnswer {
                page: Page {
                    next_cursor: None,
                    ..page
                },
                limited: Some(Limited::new(Search::Meaning, failure, not_embedded_yet)),
            })
        }
    }
}

/// The meaning half of a mixed search: the text it embeds, and the index mode.
#[derive(Debug, Clone)]
pub struct MeaningHalf {
    /// The text to embed.
    pub text: String,
    /// Exact unless the operator declared the approximate index.
    pub mode: VectorSearchMode,
}

/// Mixed search: `query` with a meaning leg on `meaning.text`, fused by
/// [`hybrid`]. The meaning leg is built here, so `query.vector` is replaced.
///
/// When the meaning half cannot run, the same cause is reported as for
/// [`meaning_search`]. The rest of `query` runs alone and
/// the answer is marked [`Limited`]. A query with no keyword leg then gets one
/// on `meaning.text`, weighed as the meaning leg was, so no search comes back
/// empty because a model is down.
///
/// # Errors
/// As [`hybrid`].
pub async fn mixed_search<E: QueryEmbedder + Sync + ?Sized>(
    storage: &dyn Storage,
    embedder: &E,
    mut query: HybridQuery,
    meaning: MeaningHalf,
    blend: &BlendWeights,
    admit: impl Fn(&SearchHit) -> bool,
) -> Result<MixedAnswer, SearchError> {
    let scope = query.scope.clone();
    let limited =
        match embed_unless_vectorless(storage, embedder, Some(&scope), &meaning.text).await? {
            Ok(embedding) => {
                query.vector = Some(VectorLeg {
                    embedding,
                    mode: meaning.mode,
                });
                None
            }
            Err((failure, not_embedded_yet)) => {
                query.vector = None;
                if query.keyword.is_none() {
                    query.keyword = Some(KeywordLeg {
                        query: SearchQuery {
                            query: meaning.text,
                            ..Default::default()
                        },
                    });
                    query.fusion.keyword = query.fusion.vector;
                }
                Some(Limited::new(Search::Mixed, failure, not_embedded_yet))
            }
        };
    let result = hybrid(storage, query, blend, admit).await?;
    Ok(MixedAnswer { result, limited })
}

/// How a hit was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchVia {
    /// A query word matched; `score` is the keyword half's.
    Keyword,
    /// It is near the query in meaning; `score` is the meaning half's.
    Vector,
}

/// One reason a hit was found, as the board's mixed search names it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct MatchReason {
    /// Keyword or vector.
    pub via: MatchVia,
    /// That half's score for the hit, before fusion.
    pub score: f32,
}

/// One served hit, and which halves found it. `reasons` is empty for a
/// single-mode search, and then not written.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RankedHit {
    /// The hit.
    #[serde(flatten)]
    pub hit: SearchHit,
    /// Which halves found it: keyword, vector, or one of each for both.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<MatchReason>,
}

impl From<SearchHit> for RankedHit {
    fn from(hit: SearchHit) -> Self {
        Self {
            hit,
            reasons: Vec::new(),
        }
    }
}

/// A mixed search's ranked page.
#[derive(Debug, Clone, PartialEq)]
pub struct MixedPage {
    /// The hits, best first. Never a cursor: a top-`k` has no next page.
    /// `truncated` is true when candidates past `k` were cut, or a half
    /// retrieved to its depth and may have more.
    pub page: Page<RankedHit>,
    /// Set when the meaning half could not run.
    pub limited: Option<Limited>,
    /// True when the declared approximate vector index answered.
    pub approximate: bool,
}

/// A search mode by name, as the board's search names its modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchModeName {
    /// Keyword retrieval, paged.
    Keyword,
    /// Nearest neighbours by meaning.
    Vector,
    /// Keyword and meaning side by side, fused into one ranked page.
    Mixed,
}

/// The mode a caller asked for: a name, or the older `{k}` form, which means
/// vector with `k` inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeRequest {
    /// A mode by name; vector and mixed take `k` beside it.
    Named(SearchModeName),
    /// Vector search for this many hits.
    VectorK(u32),
}

/// What one search runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchPlan {
    /// Keyword retrieval, paged.
    Keyword,
    /// [`meaning_search`] for this many hits.
    Meaning(NonZeroU32),
    /// [`mixed_page`] for this many hits.
    Mixed(NonZeroU32),
}

/// Why a mode and a `k` name no search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// `k` is zero.
    #[error("`{field}` must be greater than zero")]
    ZeroK {
        /// Where the caller wrote it: `k` or `mode.k`.
        field: &'static str,
    },
    /// The two do not fit together; the text says what to change.
    #[error("{0}")]
    Unfit(&'static str),
}

impl SearchPlan {
    /// The search `mode` and `k` name together. No mode is keyword search.
    ///
    /// # Errors
    /// [`PlanError`] naming what to change: a `k` for keyword search, which
    /// pages instead; a `k` given twice; vector or mixed with no `k`; a zero
    /// `k`.
    pub fn of(mode: Option<ModeRequest>, k: Option<u32>) -> Result<Self, PlanError> {
        let positive =
            |k: u32, field: &'static str| NonZeroU32::new(k).ok_or(PlanError::ZeroK { field });
        match (mode, k) {
            (None | Some(ModeRequest::Named(SearchModeName::Keyword)), None) => Ok(Self::Keyword),
            (None | Some(ModeRequest::Named(SearchModeName::Keyword)), Some(_)) => Err(
                PlanError::Unfit("`k` is for mode vector or mixed; keyword search pages instead"),
            ),
            (Some(ModeRequest::VectorK(k)), None) => positive(k, "mode.k").map(Self::Meaning),
            (Some(ModeRequest::VectorK(_)), Some(_)) => Err(PlanError::Unfit(
                "give `k` once: inside `mode` or beside it",
            )),
            (Some(ModeRequest::Named(SearchModeName::Vector)), Some(k)) => {
                positive(k, "k").map(Self::Meaning)
            }
            (Some(ModeRequest::Named(SearchModeName::Mixed)), Some(k)) => {
                positive(k, "k").map(Self::Mixed)
            }
            (Some(ModeRequest::Named(SearchModeName::Vector | SearchModeName::Mixed)), None) => {
                Err(PlanError::Unfit(
                    "mode vector or mixed needs `k`, the number of hits",
                ))
            }
        }
    }
}

/// A mixed search for one ranked page.
#[derive(Debug, Clone)]
pub struct MixedRequest {
    /// The one scope both halves read.
    pub scope: Scope,
    /// The text, and the keyword half's filters. Its `scope` and `snapshot`
    /// are replaced by [`Self::scope`] and HEAD.
    pub query: SearchQuery,
    /// Hits served.
    pub k: NonZeroU32,
    /// Exact unless the operator declared the approximate index.
    pub mode: VectorSearchMode,
    /// HEAD: the snapshot both halves read, and the recency origin.
    pub now: Snapshot,
}

/// Mixed search as one ranked page: the keyword hits of the query and the
/// meaning hits of its text, at HEAD, cut to `k`. The two halves weigh the
/// same. Each hit says which half found it. The vector index answers at HEAD
/// only, so the caller refuses an older pin first.
///
/// # Errors
/// As [`mixed_search`].
pub async fn mixed_page<E: QueryEmbedder + Sync + ?Sized>(
    storage: &dyn Storage,
    embedder: &E,
    request: MixedRequest,
    blend: &BlendWeights,
    admit: impl Fn(&SearchHit) -> bool,
) -> Result<MixedPage, SearchError> {
    let MixedRequest {
        scope,
        query,
        k,
        mode,
        now,
    } = request;
    let even = UnitWeight::new(1.0).expect("1 is a unit weight");
    let meaning = MeaningHalf {
        text: query.query.clone(),
        mode,
    };
    let hybrid_query = HybridQuery {
        scope,
        at: SnapshotPredicate::At(now),
        now,
        keyword: Some(KeywordLeg { query }),
        vector: None,
        graph: None,
        fusion: FusionWeights {
            keyword: even,
            vector: even,
            graph: even,
            graph_hop_decay: even,
        },
        k,
        min_score: None,
    };
    let MixedAnswer { result, limited } =
        mixed_search(storage, embedder, hybrid_query, meaning, blend, admit).await?;
    let leg_truncated = [result.keyword, result.vector]
        .into_iter()
        .flatten()
        .any(|leg| leg.truncated);
    let items = result
        .hits
        .into_iter()
        .map(|fused| {
            let reasons = [
                fused.legs.keyword.map(|score| MatchReason {
                    via: MatchVia::Keyword,
                    score,
                }),
                fused.legs.vector.map(|score| MatchReason {
                    via: MatchVia::Vector,
                    score,
                }),
            ]
            .into_iter()
            .flatten()
            .collect();
            RankedHit {
                hit: fused.hit,
                reasons,
            }
        })
        .collect();
    Ok(MixedPage {
        page: Page {
            items,
            next_cursor: None,
            truncated: result.elided > 0 || leg_truncated,
        },
        limited,
        approximate: result.approximate,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hylla_model::weights::UnitWeight;
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, SnapshotPredicate,
        SnapshotWindow,
    };
    use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::query::{FusionWeights, KeywordLeg};
    use crate::rank::shipped_default_weights;

    /// A model route that answers with one fixed vector, or fails naming why,
    /// and counts the calls it got.
    struct Fake {
        answer: Result<Vec<f32>, EmbedFailure>,
        calls: AtomicUsize,
    }

    impl Fake {
        fn works(vector: Vec<f32>) -> Self {
            Self {
                answer: Ok(vector),
                calls: AtomicUsize::new(0),
            }
        }

        fn fails(failure: EmbedFailure) -> Self {
            Self {
                answer: Err(failure),
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl QueryEmbedder for Fake {
        fn embed_query(
            &self,
            _text: &str,
        ) -> impl Future<Output = Result<Vec<f32>, EmbedFailure>> + Send {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::future::ready(self.answer.clone())
        }
    }

    const DOWN: &str = "llm transport error: connection refused";

    fn down() -> Fake {
        Fake::fails(EmbedFailure::model_unreachable(DOWN))
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/meaning-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn now() -> Snapshot {
        Snapshot::committed(1).unwrap()
    }

    fn node(segment: &str, name: &str, content: &str) -> Node {
        let a = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&a).segment(segment).build(),
                scope: Scope::Artifact(a),
                kind: "code.Function".into(),
                name: name.into(),
                locator: None,
                content: Some(content.into()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(now()),
            enrichment: None,
            position: None,
        }
    }

    /// A store holding `nodes`; with `vectors`, a vector index holding one
    /// vector per node, in order.
    async fn store(nodes: Vec<Node>, vectors: Option<Vec<Vec<f32>>>) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        if vectors.is_some() {
            storage
                .configure_embedding_dim(NonZeroU32::new(4).unwrap())
                .expect("vector width");
        }
        storage.ensure_schema().await.expect("schema");
        storage.ensure_search_schema().await.expect("search schema");
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        if let Some(vectors) = vectors {
            let writes = nodes
                .iter()
                .zip(vectors)
                .map(|(node, embedding)| EmbeddingWrite {
                    node_id: node.core.id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_snapshot_start: node.version.snapshot_start,
                    expected_content_fingerprint: node.core.content_fingerprint(),
                    outcome: EmbeddingOutcome::Embedded(embedding),
                })
                .collect();
            vector::apply_embedding_outcomes(&storage, &scope(), writes)
                .await
                .expect("plant the vectors");
        }
        storage
    }

    /// `tokenizer` matches the query's words; `lexer` shares no word with it
    /// and is found only by its vector, which is the working fake's answer.
    fn two_nodes() -> Vec<Node> {
        vec![
            node("tokenizer.rs", "tokenizer", "split tokenizer input"),
            node("lexer.rs", "lexer", "advance one character"),
        ]
    }

    async fn fixture() -> SqliteStorage {
        store(
            two_nodes(),
            Some(vec![vec![0.0, 0.0, 1.0, 0.0], vec![0.0, 1.0, 0.0, 0.0]]),
        )
        .await
    }

    fn works() -> Fake {
        Fake::works(vec![0.0, 1.0, 0.0, 0.0])
    }

    fn keyword_query() -> SearchQuery {
        SearchQuery {
            query: "tokenizer".into(),
            scope: Some(scope()),
            snapshot: Some(SnapshotPredicate::At(now())),
            ..Default::default()
        }
    }

    fn mixed_query() -> HybridQuery {
        let weight = UnitWeight::new(1.0).unwrap();
        HybridQuery {
            scope: scope(),
            at: SnapshotPredicate::At(now()),
            now: now(),
            keyword: Some(KeywordLeg {
                query: keyword_query(),
            }),
            vector: None,
            graph: None,
            fusion: FusionWeights {
                keyword: weight,
                vector: weight,
                graph: weight,
                graph_hop_decay: UnitWeight::new(0.5).unwrap(),
            },
            k: NonZeroU32::new(10).unwrap(),
            min_score: None,
        }
    }

    fn meaning_half() -> MeaningHalf {
        MeaningHalf {
            text: "tokenizer".into(),
            mode: VectorSearchMode::Exact,
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum Mode {
        Meaning,
        Mixed,
    }

    async fn meaning(storage: &SqliteStorage, embedder: &Fake, k: u32) -> MeaningAnswer {
        meaning_search(
            storage,
            embedder,
            keyword_query(),
            NonZeroU32::new(k).unwrap(),
            VectorSearchMode::Exact,
            &shipped_default_weights(),
            now(),
        )
        .await
        .expect("meaning search answers")
    }

    /// What one search served: the hit names, sorted, and the mark.
    async fn run(
        storage: &SqliteStorage,
        mode: Mode,
        embedder: &Fake,
    ) -> (Vec<String>, Option<Limited>) {
        let (mut names, limited): (Vec<String>, _) = match mode {
            Mode::Meaning => {
                let answer = meaning(storage, embedder, 1).await;
                let names = answer
                    .page
                    .items
                    .iter()
                    .map(|h| h.name.to_string())
                    .collect();
                (names, answer.limited)
            }
            Mode::Mixed => {
                let answer = mixed_search(
                    storage,
                    embedder,
                    mixed_query(),
                    meaning_half(),
                    &shipped_default_weights(),
                    |_| true,
                )
                .await
                .expect("mixed search answers");
                assert_eq!(
                    answer.result.vector.is_some(),
                    answer.limited.is_none(),
                    "the meaning half ran exactly when the answer is not limited"
                );
                let names = answer
                    .result
                    .hits
                    .iter()
                    .map(|h| h.hit.name.to_string())
                    .collect();
                (names, answer.limited)
            }
        };
        names.sort();
        (names, limited)
    }

    /// A model that cannot embed never empties a search: meaning answers with
    /// keyword hits and mixed with its keyword half, each marked with the kind
    /// and the cause. A working model serves the meaning hits, and mixed serves
    /// both halves.
    #[tokio::test]
    async fn a_failed_embed_answers_with_keyword_hits_marked_limited() {
        let storage = fixture().await;
        type Case = (
            &'static str,
            Mode,
            fn() -> Fake,
            &'static [&'static str],
            bool,
        );
        let cases: [Case; 4] = [
            (
                "meaning, model works",
                Mode::Meaning,
                works,
                &["lexer"],
                false,
            ),
            (
                "meaning, model down",
                Mode::Meaning,
                down,
                &["tokenizer"],
                true,
            ),
            (
                "mixed, model works",
                Mode::Mixed,
                works,
                &["lexer", "tokenizer"],
                false,
            ),
            ("mixed, model down", Mode::Mixed, down, &["tokenizer"], true),
        ];
        for (why, mode, embedder, expected, limited) in cases {
            let (names, mark) = run(&storage, mode, &embedder()).await;
            assert_eq!(names, expected, "{why}");
            match (limited, mark) {
                (false, None) => {}
                (true, Some(mark)) => {
                    assert_eq!(mark.reason, LimitedReason::MeaningSearchFailed, "{why}");
                    assert_eq!(mark.kind, LimitedKind::ModelUnreachable, "{why}");
                    assert_eq!(mark.cause, DOWN, "{why}");
                    assert_eq!(mark.not_embedded_yet, None, "{why}: a store with vectors");
                    assert!(mark.message.contains(DOWN), "{why}: {}", mark.message);
                    assert!(
                        mark.message.contains("keyword hits"),
                        "{why}: {}",
                        mark.message
                    );
                }
                (want, got) => panic!("{why}: limited {want}, got {got:?}"),
            }
        }
    }

    /// The fallback's hits are the keyword hits: the same page keyword search
    /// serves for the same query at the same page size.
    #[tokio::test]
    async fn the_fallback_serves_what_keyword_search_serves() {
        let storage = fixture().await;
        let k = NonZeroU32::new(1).unwrap();
        let keyword = keyword::search_weighted(
            &storage,
            SearchQuery {
                page_rows: Some(k),
                ..keyword_query()
            },
            &shipped_default_weights(),
            now(),
        )
        .await
        .expect("keyword search");
        let answer = meaning(&storage, &down(), 1).await;
        assert_eq!(answer.page.items, keyword.items);
    }

    /// A limited page hands out no cursor: the same request, a meaning search,
    /// takes none. The cut is still told.
    #[tokio::test]
    async fn a_limited_page_says_it_was_cut_and_hands_out_no_cursor() {
        let storage = store(
            vec![
                node("tokenizer.rs", "tokenizer", "split tokenizer input"),
                node("tokens.rs", "tokens", "tokenizer helpers"),
            ],
            Some(vec![vec![0.0, 0.0, 1.0, 0.0], vec![0.0, 1.0, 0.0, 0.0]]),
        )
        .await;
        let answer = meaning(&storage, &down(), 1).await;
        assert!(answer.limited.is_some(), "the meaning search did not run");
        assert_eq!(answer.page.items.len(), 1, "one row of two");
        assert!(answer.page.truncated, "the cut is told");
        assert_eq!(answer.page.next_cursor, None);
    }

    /// A store that holds no vectors is found before the query is embedded:
    /// the answer is the same whether the model is up or down, the model is
    /// never called, and the mark counts every node as missing its vector.
    #[tokio::test]
    async fn a_store_with_no_vectors_is_limited_before_the_model_is_asked() {
        let storage = store(two_nodes(), None).await;
        let other = ArtifactRef::new("github.com/hylla-io/meaning-fixture", "other").unwrap();
        let mut outside = node("outside", "outside", "not in the search scope");
        outside.core.id = NodeIdBuilder::new(&other).segment("outside").build();
        outside.core.scope = Scope::Artifact(other);
        storage
            .apply(ChangeSet {
                scope: outside.core.scope.clone(),
                nodes: vec![outside],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("seed one node outside the counted scope");
        let mut answers = Vec::new();
        for (case, embedder) in [("model works", works()), ("model down", down())] {
            let meaning = meaning(&storage, &embedder, 4).await;
            let mixed = mixed_search(
                &storage,
                &embedder,
                mixed_query(),
                meaning_half(),
                &shipped_default_weights(),
                |_| true,
            )
            .await
            .expect("mixed search answers");
            assert_eq!(embedder.calls(), 0, "{case}: the model was asked");
            for (search, mark) in [("meaning", &meaning.limited), ("mixed", &mixed.limited)] {
                let mark = mark.as_ref().expect("limited");
                assert_eq!(mark.kind, LimitedKind::NoVectors, "{case}, {search}");
                assert_eq!(mark.not_embedded_yet, Some(2), "{case}, {search}");
                assert!(
                    mark.message.contains("2 nodes have no vector to search by"),
                    "{case}, {search}: {}",
                    mark.message
                );
            }
            answers.push((meaning, mixed.limited));
        }
        assert_eq!(
            answers[0], answers[1],
            "the model's state changed the answer"
        );
    }

    #[tokio::test]
    async fn vectors_in_another_scope_do_not_hide_missing_embeddings() {
        let storage = fixture().await;
        let branch = ArtifactRef::new("github.com/hylla-io/meaning-fixture", "pending").unwrap();
        let pending = Scope::Artifact(branch.clone());
        let mut nodes = two_nodes();
        for node in &mut nodes {
            node.core.id = NodeIdBuilder::new(&branch)
                .segment(node.core.name.as_str())
                .build();
            node.core.scope = pending.clone();
        }
        storage
            .apply(ChangeSet {
                scope: pending.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await
            .expect("seed branch without embeddings");
        let query = SearchQuery {
            scope: Some(pending.clone()),
            ..keyword_query()
        };
        let blend = shipped_default_weights();
        let model = works();
        let k = NonZeroU32::new(4).unwrap();
        let mode = VectorSearchMode::Exact;
        let meaning = meaning_search(&storage, &model, query.clone(), k, mode, &blend, now())
            .await
            .expect("meaning search");
        let mixed = mixed_page(
            &storage,
            &model,
            MixedRequest {
                scope: pending,
                query,
                k,
                mode,
                now: now(),
            },
            &blend,
            |_| true,
        )
        .await
        .expect("mixed search");
        for mark in [meaning.limited, mixed.limited] {
            let mark = mark.expect("branch without embeddings needs a limited mark");
            assert_eq!(mark.kind, LimitedKind::NoVectors);
            assert_eq!(mark.not_embedded_yet, Some(2));
        }
        assert_eq!(meaning.page.items.len(), 1);
        assert_eq!(meaning.page.items[0].name.as_str(), "tokenizer");
        assert_eq!(mixed.page.items.len(), 1);
        assert_eq!(mixed.page.items[0].hit.name.as_str(), "tokenizer");
    }

    /// The one adapter names the kind of each failure: no route is a broken
    /// declaration; a failed call and an empty answer are a model that cannot
    /// be reached.
    #[tokio::test]
    async fn the_model_route_names_the_kind_of_each_failure() {
        type Call = fn(String) -> std::future::Ready<Result<Vec<Vec<f32>>, String>>;
        let answers: Call = |_| std::future::ready(Ok(vec![vec![1.0, 0.0, 0.0, 0.0]]));
        let refuses: Call = |_| std::future::ready(Err(DOWN.to_owned()));
        let empty: Call = |_| std::future::ready(Ok(Vec::new()));
        type Case = (
            &'static str,
            Result<Call, String>,
            Result<Vec<f32>, LimitedKind>,
        );
        let cases: [Case; 4] = [
            (
                "the model answers",
                Ok(answers),
                Ok(vec![1.0, 0.0, 0.0, 0.0]),
            ),
            (
                "no route",
                Err("no embedding declaration".to_owned()),
                Err(LimitedKind::DeclarationBroken),
            ),
            (
                "the call fails",
                Ok(refuses),
                Err(LimitedKind::ModelUnreachable),
            ),
            (
                "no vector back",
                Ok(empty),
                Err(LimitedKind::ModelUnreachable),
            ),
        ];
        for (case, route, expected) in cases {
            let got = ModelRoute::new(route)
                .embed_query("tokenizer")
                .await
                .map_err(|failure| {
                    assert!(!failure.cause.is_empty(), "{case}: an unnamed cause");
                    failure.kind
                });
            assert_eq!(got, expected, "{case}");
        }
    }

    /// A mixed page says which half found each hit, as the board names it:
    /// `lexer` only by meaning, `tokenizer` by keyword at least. With the
    /// meaning half down, every hit is a keyword hit.
    #[tokio::test]
    async fn each_mixed_hit_says_which_half_found_it() {
        let storage = fixture().await;
        for (case, embedder, lexer) in [
            ("model works", works(), Some(vec![MatchVia::Vector])),
            ("model down", down(), None),
        ] {
            let page = mixed_page(
                &storage,
                &embedder,
                MixedRequest {
                    scope: scope(),
                    query: keyword_query(),
                    k: NonZeroU32::new(10).unwrap(),
                    mode: VectorSearchMode::Exact,
                    now: now(),
                },
                &shipped_default_weights(),
                |_| true,
            )
            .await
            .expect("mixed page");
            assert_eq!(page.limited.is_some(), lexer.is_none(), "{case}");
            assert_eq!(
                page.page.next_cursor, None,
                "{case}: a top-k has no next page"
            );
            let vias = |name: &str| {
                page.page
                    .items
                    .iter()
                    .find(|ranked| ranked.hit.name == name)
                    .map(|ranked| ranked.reasons.iter().map(|r| r.via).collect::<Vec<_>>())
            };
            assert_eq!(vias("lexer"), lexer, "{case}");
            let tokenizer = vias("tokenizer").expect("tokenizer is a keyword hit");
            assert!(
                tokenizer.contains(&MatchVia::Keyword),
                "{case}: {tokenizer:?}"
            );
            if lexer.is_none() {
                assert_eq!(tokenizer, vec![MatchVia::Keyword], "{case}");
            }
            let wire = serde_json::to_value(&page.page.items[0]).expect("json");
            assert!(wire["id"].is_string(), "the hit is flattened: {wire}");
            assert!(wire["reasons"][0]["via"].is_string(), "{case}: {wire}");
        }
    }

    /// A query whose only text part is meaning still answers when the model is
    /// down: the text becomes a keyword half.
    #[tokio::test]
    async fn a_meaning_only_query_falls_back_to_a_keyword_half_on_its_text() {
        let storage = fixture().await;
        let answer = mixed_search(
            &storage,
            &down(),
            HybridQuery {
                keyword: None,
                ..mixed_query()
            },
            meaning_half(),
            &shipped_default_weights(),
            |_| true,
        )
        .await
        .expect("never refused for the model");
        let names: Vec<&str> = answer
            .result
            .hits
            .iter()
            .map(|h| h.hit.name.as_str())
            .collect();
        assert_eq!(names, vec!["tokenizer"]);
        assert_eq!(
            answer.limited.map(|mark| mark.kind),
            Some(LimitedKind::ModelUnreachable)
        );
    }

    /// A mode and a `k` name one search together, or say what to change.
    #[test]
    fn a_mode_and_a_k_name_one_search() {
        use ModeRequest::{Named, VectorK};
        use SearchModeName::{Keyword, Mixed, Vector};
        let five = NonZeroU32::new(5).unwrap();
        type Case = (
            &'static str,
            Option<ModeRequest>,
            Option<u32>,
            Result<SearchPlan, &'static str>,
        );
        let cases: [Case; 10] = [
            ("no mode", None, None, Ok(SearchPlan::Keyword)),
            (
                "keyword",
                Some(Named(Keyword)),
                None,
                Ok(SearchPlan::Keyword),
            ),
            (
                "vector",
                Some(Named(Vector)),
                Some(5),
                Ok(SearchPlan::Meaning(five)),
            ),
            (
                "the older vector form",
                Some(VectorK(5)),
                None,
                Ok(SearchPlan::Meaning(five)),
            ),
            (
                "mixed",
                Some(Named(Mixed)),
                Some(5),
                Ok(SearchPlan::Mixed(five)),
            ),
            (
                "mixed with no k",
                Some(Named(Mixed)),
                None,
                Err("needs `k`"),
            ),
            ("keyword with k", None, Some(5), Err("pages instead")),
            ("k twice", Some(VectorK(5)), Some(5), Err("give `k` once")),
            (
                "k zero",
                Some(Named(Mixed)),
                Some(0),
                Err("`k` must be greater than zero"),
            ),
            (
                "mode.k zero",
                Some(VectorK(0)),
                None,
                Err("`mode.k` must be"),
            ),
        ];
        for (case, mode, k, expected) in cases {
            match (SearchPlan::of(mode, k), expected) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "{case}"),
                (Err(got), Err(want)) => assert!(got.to_string().contains(want), "{case}: {got}"),
                (got, want) => panic!("{case}: got {got:?}, want {want:?}"),
            }
        }
    }

    /// The mark reaches a wire as its tags, its cause, its sentence and, when
    /// there is one, its count.
    #[test]
    fn the_mark_serializes_with_its_tags_and_count() {
        let cases = [
            (EmbedFailure::model_unreachable(DOWN), None),
            (EmbedFailure::declaration_broken("no route"), None),
            (
                EmbedFailure {
                    kind: LimitedKind::NoVectors,
                    cause: "this store serves no vectors".to_owned(),
                },
                Some(7),
            ),
        ];
        for (failure, count) in cases {
            let kind = failure.kind;
            let cause = failure.cause.clone();
            let wire =
                serde_json::to_value(Limited::new(Search::Meaning, failure, count)).expect("json");
            assert_eq!(wire["reason"], LimitedReason::MeaningSearchFailed.as_str());
            assert_eq!(wire["kind"], kind.as_str(), "{wire}");
            assert_eq!(wire["cause"], cause.as_str(), "{wire}");
            match count {
                Some(n) => assert_eq!(wire["not_embedded_yet"], n, "{wire}"),
                None => assert!(wire.get("not_embedded_yet").is_none(), "{wire}"),
            }
        }
    }
}
