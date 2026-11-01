//! Payload-free graph counts shared by storage and its consumers.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Exhaustive counts under one scope and snapshot predicate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphStats {
    pub node_count: u64,
    pub edge_count: u64,
    pub nodes_by_kind: BTreeMap<String, u64>,
    pub edges_by_kind: BTreeMap<String, u64>,
    /// Confidence tier wire labels, not Rust variant names.
    pub edges_by_confidence_tier: BTreeMap<String, u64>,
}
