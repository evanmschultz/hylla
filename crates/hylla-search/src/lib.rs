//! Search-first projections over the storage capability (SPEC §5.9,
//! `docs/archive/RUST_REWRITE_EVALUATION.md` "mcp-surface" CHANGE item: search is
//! promoted to the FIRST tool, not an afterthought).
//!
//! `hylla-search` is deliberately thin: `hylla-storage-libsql` already bakes
//! FTS5 keyword ranking and a vector index into the adapter itself (per
//! `docs/MVP_BUILD_PLAN.md`'s "Decisions I made" note — libsql bundles both
//! unconditionally, so a separate `tantivy` index would duplicate storage).
//! What this crate owns is the SPEC-mandated behavior the raw
//! [`hylla_storage::Storage::search`] method does not and should not know
//! about on its own:
//!
//! - [`imports`] — the dedicated import-site reverse-lookup facet (SPEC
//!   §5.9: "find imports of glamour" must hit `imports` edges, never fall
//!   back to arbitrary substring content matching).
//! - [`rank`] — qualified-identifier tokenization (so `pkg.Foo` searches for
//!   the identifier `Foo`, not the literal punctuated string) plus a
//!   behavior-over-data-carrier ranking bias, the token-budget /
//!   reported-elision cut (SPEC §1.1.22 NO SILENT CAPS applied to a
//!   character/token budget, not just a row count), and the SPEC §14.4
//!   weighted-graph [`rank::blend`] (`score · g(veracity) · r(activation) +
//!   UCB`; Wt4) that reweights an already-ranked page by the durable + usage
//!   weight axes.
//! - [`vector`] — a thin wrapper over the storage adapter's capability-probed
//!   [`hylla_storage::VectorIndex`].
//! - [`keyword`] — the top-level [`keyword::search`] entry point that wires
//!   the above together over [`hylla_storage::Storage::search`].
//! - [`analytics`] — graphify-parity read-side analytics (`god_nodes`,
//!   `shortest_path`, `graph_stats`, `get_concept_group`) the Go MVP never had
//!   (`docs/archive/RUST_REWRITE_LESSONS.md`'s parity table).
//! - [`activation`] — the pure recency/usage decay curve over the NON-VERSIONED
//!   activation side-table (SPEC §14.4 layer 3, §1.1.27); the rerank blend
//!   (Wt4) multiplies rank scores by it, cold nodes floored (anti
//!   rich-get-richer), NEVER through `apply()`.

pub mod activation;
pub mod analytics;
pub mod imports;
pub mod keyword;
pub mod rank;
pub mod vector;

pub use activation::decayed;
pub use imports::imports_find;
pub use keyword::{search, search_weighted};
pub use rank::{BlendWeights, Budgeted, apply_token_budget, blend, rerank, tokenize_qualified};
pub use vector::vector_search;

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

    /// [`vector::vector_search`] was called against an adapter with no
    /// vector index (SPEC-open "vector-index home" — not every adapter
    /// backs one). Fail-loud rather than silently returning an empty
    /// result set, per the workspace's fail-loud discipline.
    #[error("this storage adapter has no vector index")]
    VectorUnavailable,

    /// [`analytics::shortest_path_bounded`] would need to visit more than
    /// `node_budget` distinct nodes to keep searching (SPEC §1.1.22 NO
    /// SILENT CAPS: an unbounded frontier BFS trades an OOM for this loud,
    /// reported truncation instead).
    #[error("shortest_path search exceeded its node_budget of {node_budget}")]
    NodeBudgetExceeded {
        /// The budget that was hit.
        node_budget: u32,
    },

    /// [`analytics::shortest_path_bounded`] still had unexplored frontier
    /// nodes after `max_depth` BFS rounds — see
    /// [`SearchError::NodeBudgetExceeded`]'s doc for the same no-silent-caps
    /// rationale applied to search depth instead of breadth.
    #[error("shortest_path search exceeded its max_depth of {max_depth}")]
    MaxDepthExceeded {
        /// The depth cap that was hit.
        max_depth: usize,
    },
}
