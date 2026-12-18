//! Graphify-parity analytics: global degree/centrality ranking
//! ([`god_nodes()`]), [`shortest_path()`] lookup, one-call multi-hop
//! [`neighbourhood()`] subgraphs, the [`flow_view()`] columns of callers and
//! callees around one node, one typed and paged [`graph_step()`] up or down
//! from a set of nodes, [`node_source()`], the file and lines one node
//! opens at on this machine, whole-scope [`graph_stats`] and
//! [`enrichment_coverage`] counts, one scope's drawable [`graph_view()`],
//! concept groups
//! ([`get_concept_group`] — a concept plus its `expresses` members, NOT
//! topological detection), the weighted graph projection
//! ([`community_projection()`]) and the topological detection run over it
//! ([`communities()`]).
//!
//! The board reads ([`board()`], [`folder_groups`]) read named ids only: the
//! rows of a list of ids, or the edges incident to them, at one pin. Every
//! other submodule is a thin function over [`hylla_storage::Storage`]'s
//! cursor-drained `nodes`/`edges` streams; [`graph_stats`] and
//! [`enrichment_coverage`] read its row counts
//! ([`hylla_storage::Storage::node_counts`],
//! [`hylla_storage::Storage::edge_counts`]) instead, and [`graph_step()`]
//! reads its keyset edge pages ([`hylla_storage::Storage::edges_page`]).
//! None keeps a separate
//! analytics index, cache, or graph-database round-trip beyond what `Storage`
//! already exposes, consistent with this crate's "thin projection" design
//! documented at the crate root.

pub mod board;
pub mod communities;
pub mod community_projection;
pub mod concept_group;
#[cfg(test)]
pub(crate) mod counting_storage;
pub(crate) mod endpoint;
pub mod flow_view;
pub mod folders;
pub mod function_text;
pub mod god_nodes;
pub mod graph_view;
pub mod neighbourhood;
pub mod node_source;
#[cfg(test)]
pub(crate) mod scratch;
pub mod shortest_path;
pub mod stats;
pub mod step;

pub use board::{
    BOARD_USE_VERBS, Board, BoardBounds, BoardEdge, BoardItem, BoardReads, ContentsLevel, LeftOut,
    RELATED_LABELS, RelatedItem, board,
};
pub use communities::{Communities, Community, communities};
pub use community_projection::{
    CommunityError, CommunityProjection, DroppedRows, EdgeKindWeights, WeightedEdge,
    community_projection,
};
pub use concept_group::{ConceptGroup, get_concept_group, get_concept_group_bounded};
pub use flow_view::{
    DEFAULT_FLOW_EDGES_PER_NODE, DEFAULT_FLOW_HOPS, DEFAULT_FLOW_NODES, FlowBounds, FlowCappedHub,
    FlowEdge, FlowMode, FlowNode, FlowRequest, FlowSide, FlowTruncation, FlowView,
    MAX_FLOW_EDGES_PER_NODE, MAX_FLOW_HOPS, MAX_FLOW_NODES, MAX_FLOW_WALKS, flow_view,
    flow_view_at_head,
};
pub use folders::{
    FOLDER_CHIP_THRESHOLD, FilePlace, FolderChip, FolderGroups, chips, folder_groups, folder_level,
};
pub use god_nodes::{GodNodesResult, KindFilter, NodeRank, god_nodes, is_behavior_carrier};
pub use graph_view::{
    DECL_LEVEL_EXCLUDED_KINDS, GraphExclusions, GraphNode, GraphView, GraphViewEdge,
    GraphViewError, graph_view, left_out_by_default, passes_decl_level_filter,
};
pub use neighbourhood::{
    CappedHub, Direction, Subgraph, SubgraphNode, TraversalBounds, Truncation, WIDE_EDGE_CAP,
    neighbourhood, neighbourhood_kept,
};
pub use node_source::{ArtifactRoots, NoSourceReason, NodeSource, RootRead, node_source};
pub use shortest_path::shortest_path;
pub use stats::{
    EnrichmentCounts, GraphStats, enrichment_coverage, graph_stats, graph_stats_at_head,
};
pub use step::{
    DEFAULT_STEP_LIMIT, GraphStep, LeftOutVerb, MAX_STEP_LIMIT, MAX_STEP_STARTS, MissingEnd,
    StepDirection, StepItem, StepRelation, StepRequest, graph_step, graph_step_at_head,
};
