//! Native topology checks — degree-based structural checks that need no
//! external scanner (SPEC §6.12: "god-object/fan-in-out topology").
//!
//! Unlike [`crate::sarif_ingest`] (which lands ALREADY-KNOWN external
//! findings onto the graph), a [`GraphCheck`] like [`GodObjectCheck`]
//! computes its own findings straight from graph queries — this is the
//! "Hylla-implemented" half of §6.12's check pipeline, never shelling out to
//! a linter or test runner (§1.1.14).

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use futures::StreamExt;
use hylla_findings::{Finding, Severity, SourceLocation};
use hylla_model::{ArtifactRef, EdgeQuery, Node, NodeId, NodeQuery, Scope};
use hylla_storage::Storage;

use crate::graphcheck::{CheckError, GraphCheck};

/// The scanner name stamped on findings this check produces — matches the
/// `hylla_findings::Finding::tool_name` convention SARIF-sourced findings
/// use, so a consumer filtering by tool sees Hylla's own native checks
/// alongside wrapped external scanners uniformly.
const TOOL_NAME: &str = "hylla-checks";

/// Flags nodes whose combined fan-in + fan-out edge count exceeds a
/// configured threshold — a coarse, degree-based god-object signal.
///
/// The threshold is a required constructor argument, never a hardcoded
/// constant: what counts as "too many" edges is corpus- and
/// language-dependent, and a silently-baked-in number would be exactly the
/// kind of universal-constant this rebuild's per-model/per-check threshold
/// discipline exists to avoid.
pub struct GodObjectCheck {
    fan_threshold: usize,
}

impl GodObjectCheck {
    /// Builds a check that flags any node whose `fan_in + fan_out` strictly
    /// exceeds `fan_threshold`.
    pub fn new(fan_threshold: usize) -> Self {
        Self { fan_threshold }
    }
}

#[async_trait]
impl GraphCheck for GodObjectCheck {
    fn name(&self) -> &str {
        "topology.god-object"
    }

    fn doc(&self) -> &str {
        "Flags nodes whose combined fan-in + fan-out edge count exceeds the configured threshold."
    }

    async fn run(
        &self,
        store: &dyn Storage,
        artifact: &ArtifactRef,
    ) -> Result<Vec<Finding>, CheckError> {
        let scope = Scope::Artifact(artifact.clone());

        // Nodes are collected first (keyed by id) so a flagged node's
        // locator can be looked up for the finding's `source_location`
        // without a second round-trip per flagged id.
        let mut nodes_by_id: BTreeMap<NodeId, Node> = BTreeMap::new();
        let mut node_stream = store.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = node_stream.next().await {
            let node = node?;
            nodes_by_id.insert(node.core.id.clone(), node);
        }
        drop(node_stream);

        let mut fan_in: BTreeMap<NodeId, usize> = BTreeMap::new();
        let mut fan_out: BTreeMap<NodeId, usize> = BTreeMap::new();
        let mut edge_stream = store.edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(edge) = edge_stream.next().await {
            let edge = edge?;
            *fan_out.entry(edge.from).or_insert(0) += 1;
            *fan_in.entry(edge.to).or_insert(0) += 1;
        }
        drop(edge_stream);

        let touched: BTreeSet<NodeId> = fan_in.keys().chain(fan_out.keys()).cloned().collect();

        let mut findings = Vec::new();
        for id in touched {
            let in_count = fan_in.get(&id).copied().unwrap_or(0);
            let out_count = fan_out.get(&id).copied().unwrap_or(0);
            let total = in_count + out_count;
            if total <= self.fan_threshold {
                continue;
            }

            let file_path = nodes_by_id
                .get(&id)
                .and_then(|n| n.core.locator.as_ref())
                .map(|l| l.file_path.clone())
                .unwrap_or_default();

            findings.push(Finding {
                tool_name: TOOL_NAME.to_string(),
                rule_id: "topology/god-object".to_string(),
                level: Severity::Warning,
                reasons: vec![format!(
                    "node {id} has {total} total edges (fan-in={in_count}, fan-out={out_count}), \
                     exceeding the configured god-object threshold of {threshold}",
                    threshold = self.fan_threshold
                )],
                source_location: Some(SourceLocation {
                    file_path,
                    start_line: None,
                    start_column: None,
                }),
            });
        }

        Ok(findings)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn name_and_doc_are_stable_and_non_empty() {
        let check = GodObjectCheck::new(5);
        assert_eq!(check.name(), "topology.god-object");
        assert!(!check.doc().is_empty());
    }
}
