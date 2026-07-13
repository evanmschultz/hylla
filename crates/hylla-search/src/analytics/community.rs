//! [`get_community`] — lists corpus concept groups as communities, each with
//! its member nodes (graphify parity: `docs/RUST_REWRITE_LESSONS.md`'s
//! "get_community + summaries | concepts (semantic) but not
//! listable/summarized as groups" row — v1 could resolve individual concept
//! edges but never listed a concept's full membership as a group).
//!
//! A community IS a `concept.Concept` node (corpus-scoped, one per slug per
//! SPEC §1.1.18) plus every node with an `expresses` edge pointing at it —
//! the exact node/edge-kind convention `hylla-concept`'s submission handler
//! writes (`hylla-concept/src/handlers/submit.rs`). This module only reads
//! that shape back; it mints nothing.

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeId, NodeQuery, Scope};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;

/// The structural kind of a physical concept node (matches
/// `hylla-concept/src/handlers/submit.rs`'s literal).
const CONCEPT_NODE_KIND: &str = "concept.Concept";

/// The edge kind linking an artifact-local node to the concept it expresses
/// (matches `hylla-concept/src/handlers/submit.rs`'s literal).
const EXPRESSES_EDGE_KIND: &str = "expresses";

/// One concept group: the concept node plus every node that expresses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Community {
    /// The corpus-scoped `concept.Concept` node's id.
    pub concept_id: NodeId,
    /// The concept's stable slug (= its `NodeCore::name`, per
    /// `hylla-concept`'s submission handler).
    pub slug: String,
    /// A human-readable group label.
    ///
    /// The current graph model (`hylla-model::Node`) carries no free-text
    /// summary predicate on a node — `hylla_concept::Concept::summary` exists
    /// as a domain value but is not yet written to the graph itself (see
    /// `hylla-concept/src/handlers/submit.rs`, which only persists
    /// `id`/`scope`/`kind`/`name`). Until a summary predicate lands on the
    /// node, this is the concept's slug — the best available label, not a
    /// fabricated grounded summary.
    pub summary: String,
    /// Every node with an `expresses` edge pointing at this concept.
    pub members: Vec<NodeId>,
}

/// Lists every corpus concept as a [`Community`] with its full membership.
///
/// Both the concept listing and each concept's membership lookup drain their
/// respective `storage` streams to completion (SPEC §1.1.22 NO SILENT
/// CAPS) — a concept with a thousand members is never silently cut short.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from either stream.
pub async fn get_community(storage: &dyn Storage) -> Result<Vec<Community>, SearchError> {
    let mut concepts = storage.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![CONCEPT_NODE_KIND.into()],
        ..Default::default()
    });

    let mut communities = Vec::new();
    while let Some(concept) = concepts.next().await {
        let concept = concept?;
        let slug = concept.core.name.to_string();

        let mut members = Vec::new();
        let mut member_edges = storage.edges(EdgeQuery {
            scope: None,
            kinds: vec![EXPRESSES_EDGE_KIND.into()],
            to: Some(concept.core.id.clone()),
            ..Default::default()
        });
        while let Some(edge) = member_edges.next().await {
            members.push(edge?.from);
        }

        communities.push(Community {
            concept_id: concept.core.id,
            slug: slug.clone(),
            summary: slug,
            members,
        });
    }

    Ok(communities)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/community-fixture", "main").unwrap()
    }

    /// Corpus-concept `ArtifactRef` namespace — the single source of truth is
    /// `hylla_concept::handlers::corpus_concept_namespace()`
    /// (`hylla-concept/src/handlers/submit.rs`), imported via the U2
    /// `[dev-dependencies]` `hylla-concept` entry so this fixture can NEVER
    /// drift from prod's segment pairing (`__corpus__@concepts/<slug>`).
    fn concept_artifact() -> ArtifactRef {
        hylla_concept::handlers::corpus_concept_namespace()
    }

    fn concept_node(slug: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&concept_artifact())
                    .segment(slug)
                    .build(),
                scope: Scope::Corpus,
                kind: CONCEPT_NODE_KIND.into(),
                name: slug.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn member_node(artifact: &ArtifactRef, segment: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn expresses_edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(EXPRESSES_EDGE_KIND.into()),
            scope,
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn get_community_lists_a_concept_with_its_expressing_members() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let concept = concept_node("binary-search");
        let member_a = member_node(&artifact, "a.rs");
        let member_b = member_node(&artifact, "b.rs");

        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("concept apply");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![member_a.clone(), member_b.clone()],
                edges: vec![
                    expresses_edge(scope.clone(), &member_a, &concept),
                    expresses_edge(scope.clone(), &member_b, &concept),
                ],
            })
            .await
            .expect("expresses apply");

        let communities = get_community(&storage).await.expect("get_community");
        assert_eq!(communities.len(), 1);
        let group = &communities[0];
        assert_eq!(group.concept_id, concept.core.id);
        assert_eq!(group.slug, "binary-search");
        let mut members = group.members.clone();
        members.sort();
        let mut expected = vec![member_a.core.id, member_b.core.id];
        expected.sort();
        assert_eq!(members, expected);
    }

    #[tokio::test]
    async fn get_community_reports_an_empty_membership_for_an_unexpressed_concept() {
        let storage = store().await;
        let concept = concept_node("unused-concept");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let communities = get_community(&storage).await.expect("get_community");
        assert_eq!(communities.len(), 1);
        assert!(communities[0].members.is_empty());
    }

    #[tokio::test]
    async fn get_community_on_an_empty_store_returns_no_communities() {
        let storage = store().await;
        let communities = get_community(&storage).await.expect("get_community");
        assert!(communities.is_empty());
    }
}
