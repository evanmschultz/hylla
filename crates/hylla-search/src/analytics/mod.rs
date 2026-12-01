//! Graphify-parity analytics: global degree/centrality ranking
//! ([`god_nodes()`]), [`shortest_path()`] lookup, one-call multi-hop
//! [`neighbourhood()`] subgraphs, whole-scope [`graph_stats`] and
//! [`enrichment_coverage`] counts, one scope's drawable [`graph_view()`],
//! concept groups
//! ([`get_concept_group`] — a concept plus its `expresses` members, NOT
//! topological detection), the weighted graph projection
//! ([`community_projection()`]) and the topological detection run over it
//! ([`communities()`]).
//!
//! Each submodule is a thin function over [`hylla_storage::Storage`]'s
//! reads — its cursor-drained `nodes`/`edges` streams and its row counts — with
//! no separate analytics index, cache, or graph-database round-trip beyond
//! what `Storage` already exposes, consistent with this crate's "thin
//! projection" design documented at the crate root.

pub mod communities;
pub mod community_projection;
pub mod concept_group;
pub(crate) mod endpoint;
pub mod god_nodes;
pub mod graph_view;
pub mod neighbourhood;
pub mod shortest_path;
pub mod stats;

pub use communities::{Communities, Community, communities};
pub use community_projection::{
    CommunityError, CommunityProjection, DroppedRows, EdgeKindWeights, WeightedEdge,
    community_projection,
};
pub use concept_group::{ConceptGroup, get_concept_group, get_concept_group_bounded};
pub use god_nodes::{GodNodesResult, KindFilter, NodeRank, god_nodes, is_behavior_carrier};
pub use graph_view::{
    DECL_LEVEL_EXCLUDED_KINDS, GraphExclusions, GraphNode, GraphView, GraphViewEdge,
    GraphViewError, graph_view, passes_decl_level_filter,
};
pub use neighbourhood::{
    Direction, Subgraph, SubgraphNode, TraversalBounds, Truncation, neighbourhood,
};
pub use shortest_path::shortest_path;
pub use stats::{EnrichmentCounts, GraphStats, enrichment_coverage, graph_stats};
