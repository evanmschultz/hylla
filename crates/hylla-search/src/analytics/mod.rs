//! Graphify-parity analytics: global degree/centrality ranking
//! ([`god_nodes`]), [`shortest_path`] lookup, whole-scope [`graph_stats`],
//! and concept-group communities ([`get_community`]) — the four analytics
//! rows `docs/RUST_REWRITE_LESSONS.md` marks `none` in the v1 (Go) MVP
//! (`query_graph`/`shortest_path`/`god_nodes`/`get_community`/`graph_stats`),
//! promoted here to standalone read-side functions (`docs/MVP_BUILD_PLAN.md`
//! U4.2).
//!
//! Each submodule is a thin function over
//! [`hylla_storage::Storage`]'s already-cursor-drained `nodes`/`edges`
//! streams — no separate analytics index, cache, or graph-database
//! round-trip beyond what `Storage` already exposes, consistent with this
//! crate's "thin projection" design documented at the crate root.

pub mod community;
pub mod god_nodes;
pub mod shortest_path;
pub mod stats;

pub use community::{Community, get_community, get_community_bounded};
pub use god_nodes::{GodNodesResult, KindFilter, NodeRank, god_nodes, is_behavior_carrier};
pub use shortest_path::shortest_path;
pub use stats::{GraphStats, graph_stats};
