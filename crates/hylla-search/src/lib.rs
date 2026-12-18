//! Search-first projections over the storage capability: search is the FIRST
//! tool, not an afterthought.
//!
//! `hylla-search` is deliberately thin: `hylla-storage-sqlite` already bakes
//! FTS5 keyword ranking and vector search into the adapter itself, so a
//! separate `tantivy` index would duplicate storage.
//! What this crate owns is the behavior the raw
//! [`hylla_storage::Storage::search`] method does not and should not know
//! about on its own:
//!
//! - [`imports`] — the dedicated import-site reverse-lookup facet: "find
//!   imports of glamour" must hit `imports` edges, never fall back to
//!   arbitrary substring content matching.
//! - [`rank`] — qualified-identifier tokenization (so `pkg.Foo` searches for
//!   the identifier `Foo`, not the literal punctuated string) plus a
//!   behavior-over-data-carrier ranking bias, the token-budget /
//!   reported-elision cut (NO SILENT CAPS applied to a character/token
//!   budget, not just a row count), and the ranking pipeline — normalise each
//!   leg against a DECLARED bound, fuse, [`rank::blend`]
//!   (`fused · g(veracity) · r(activation)`), then [`rank::explore`] as its own
//!   stage and [`rank::truncate`] last.
//! - [`vector`] — a thin wrapper over the storage adapter's capability-probed
//!   [`hylla_storage::VectorIndex`].
//! - [`keyword`] — the top-level [`keyword::search`] entry point that wires
//!   the above together over [`hylla_storage::Storage::search`].
//! - [`meaning`] — search by meaning and the mixed search; a meaning search
//!   that cannot run answers with keyword hits marked [`Limited`].
//! - [`query`] — ONE composable query mixing keyword, vector and graph
//!   neighbourhood legs under declared weights.
//! - [`analytics`] — graphify-parity read-side analytics (`god_nodes`,
//!   `shortest_path`, `graph_stats`, `get_concept_group`).
//! - [`activation`] — the pure recency/usage decay curve over the NON-VERSIONED
//!   activation side-table; the rerank blend multiplies rank scores by it,
//!   cold nodes floored (anti rich-get-richer), NEVER through `apply()`.

pub mod activation;
pub mod analytics;
pub mod compact_graph;
pub mod imports;
pub mod keyword;
pub mod meaning;
pub mod query;
pub mod rank;
pub mod vector;

pub use activation::decayed;
pub use imports::imports_find;
pub use keyword::{search, search_weighted};
pub use meaning::{
    EmbedFailure, Limited, LimitedKind, LimitedReason, MatchReason, MatchVia, MeaningAnswer,
    MeaningHalf, MixedAnswer, MixedPage, MixedRequest, ModeRequest, ModelCall, ModelRoute,
    PlanError, QueryEmbedder, RankedHit, SearchModeName, SearchPlan, meaning_search, mixed_page,
    mixed_search,
};
pub use query::{
    FusedHit, FusionWeights, GraphLeg, GraphSeeds, HybridQuery, HybridResult, KeywordLeg,
    LegReport, LegScores, VectorLeg, hybrid,
};
pub use rank::{
    BlendWeights, Budgeted, Normalized, Ranked, apply_token_budget, blend, explore, fuse,
    normalize_cosine, normalize_relevance, rerank, tokenize_qualified, truncate,
};
pub use vector::{vector_search, vector_search_weighted};

use hylla_storage::StorageError;
use thiserror::Error;

/// Errors this crate's projections can fail with.
///
/// Thin wrapper over [`StorageError`] (this crate never invents its own
/// storage-failure taxonomy — it is a projection, not a second source of
/// truth) plus one variant for a capability this crate itself probes:
/// [`SearchError::VectorUnavailable`] when [`hylla_storage::Storage::vector`]
/// returns `None`.
#[derive(Debug, Error)]
pub enum SearchError {
    /// The underlying storage call failed; never string-matched, callers
    /// branch on the wrapped [`StorageError`] variant.
    #[error(transparent)]
    Storage(#[from] StorageError),

    /// A continuation cannot be used for the requested node or snapshot.
    #[error("invalid cursor for this node or snapshot; restart without the cursor")]
    InvalidSourceCursor,

    /// The stored pieces cannot supply the requested source safely.
    #[error("cannot reconstruct function text: {0}")]
    IncompleteSource(String),

    /// [`vector::vector_search`] was called against an adapter with no
    /// vector index (not every adapter backs one). Fail-loud rather than
    /// silently returning an empty result set, per the workspace's fail-loud
    /// discipline.
    #[error("this storage adapter has no vector index")]
    VectorUnavailable,

    /// The directed search still has links to examine after its work limit.
    #[error("search stopped at the limit of {limit} links examined")]
    LinkBudgetExceeded {
        /// Number of edges examined, including revisits.
        limit: usize,
    },

    /// [`analytics::shortest_path::shortest_path_bounded`] would need to visit more than
    /// `node_budget` distinct nodes to keep searching (NO SILENT CAPS: an
    /// unbounded frontier BFS trades an OOM for this loud, reported
    /// truncation instead).
    #[error("shortest_path search exceeded its node_budget of {node_budget}")]
    NodeBudgetExceeded {
        /// The budget that was hit.
        node_budget: u32,
    },

    /// [`analytics::shortest_path::shortest_path_bounded`] still had unexplored frontier
    /// nodes after `max_depth` BFS rounds — see
    /// [`SearchError::NodeBudgetExceeded`]'s doc for the same no-silent-caps
    /// rationale applied to search depth instead of breadth.
    #[error("shortest_path search exceeded its max_depth of {max_depth}")]
    MaxDepthExceeded {
        /// The depth cap that was hit.
        max_depth: usize,
    },

    /// A [`query::hybrid`] call asked for no leg at all: there is nothing to
    /// retrieve and no order to return.
    #[error("the query asks for no part: name at least one of keyword, vector or graph")]
    EmptyQuery,

    /// Every leg the query asked for weighs zero, so no leg can rank anything.
    #[error("every asked query part has weight 0; at least one must weigh more")]
    NoWeightedLeg,

    /// The graph leg seeds from the top text hits, but no text leg was asked.
    #[error("the graph part seeds from the top text hits, but no keyword or vector part was asked")]
    GraphSeedsNeedTextLeg,

    /// A keyword input the fused keyword leg cannot honour; dropping it would leave
    /// the caller believing it applied.
    #[error("the keyword part cannot honour `{input}`")]
    UnsupportedKeywordInput {
        /// The refused input.
        input: &'static str,
    },

    /// The host's record of where an artifact's checkout is on this machine
    /// could not be read, or holds a root that is not an absolute UTF-8 path
    /// ([`analytics::node_source()`]).
    #[error("read the checkout this artifact's paths are relative to: {0}")]
    ArtifactRoot(#[source] Box<dyn std::error::Error + Send + Sync>),

    /// A [`analytics::graph_step()`] request it cannot honour: more starts than
    /// it takes, or a cursor it did not make. Refused, so a bad cursor never
    /// reads as a first page.
    #[error("graph step: {0}")]
    InvalidStep(String),
}
