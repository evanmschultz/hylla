//! [`get_concept_group`] — lists every corpus concept with the nodes that
//! express it (graphify parity: a concept's full membership listed as a
//! group, not only its individual edges).
//!
//! A concept group IS a `concept.Concept` node (corpus-scoped, one per slug per
//! SPEC §1.1.18) plus every node with an `expresses` edge pointing at it — the
//! exact node/edge-kind convention `hylla-concept`'s submission handler writes
//! (`hylla-concept/src/handlers/submit.rs`). This module only reads that shape
//! back; it mints nothing.
//!
//! WHAT THE MEMBERSHIP EDGES ACTUALLY CARRY, because a read-back must not claim
//! more than its input holds: every production mint stamps
//! `algo_provenance = "human-curated"` and takes the member list FROM ITS
//! CALLER — `submit_concepts` writes the `node_ids` it is handed, and the refine
//! lowering re-points edges a refine op named. So the SHAPE and the identity
//! rules are the product's, and the DECISION is whatever the caller supplied:
//! an agent through `hylla_submit_concepts`, or a declaration file through the
//! devserver's `--seed-concepts`. No path in this workspace runs an embeddings
//! prefilter or an LLM pairwise verdict before minting one. That is the
//! designed provenance for a group (SPEC §4.3.2) and the standard these edges
//! are owed — it is not a property a reader may assume of the rows here.
//!
//! This is NOT the network-science construct whose name this module vacated
//! (SPEC §4.20.1) — that term denotes a vertex subset more densely connected
//! internally than externally, decided by TOPOLOGY ALONE, with no semantics.
//! A concept group is the opposite: its members may share no edges with one
//! another at all. Two different objects wearing one name, hence the rename.
//! Nothing here DETECTS anything — it reads back already-minted `expresses`
//! edges. Topological detection lives in [`communities`](mod@super::communities) (the
//! hierarchical map equation over the corpus graph), a separate read that
//! shares nothing with this one.

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeId, NodeQuery, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::{SearchError, analytics::endpoint::open_node_ids};

/// The structural kind of a physical concept node (matches
/// `hylla-concept/src/handlers/submit.rs`'s literal).
const CONCEPT_NODE_KIND: &str = "concept.Concept";

/// The edge kind linking an artifact-local node to the concept it expresses
/// (matches `hylla-concept/src/handlers/submit.rs`'s literal).
pub(crate) const EXPRESSES_EDGE_KIND: &str = "expresses";

/// One concept group: the concept node plus every node that expresses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConceptGroup {
    /// The corpus-scoped `concept.Concept` node's id.
    pub concept_id: NodeId,
    /// The concept's stable slug (= its `NodeCore::name`, per
    /// `hylla-concept`'s submission handler).
    pub slug: String,
    /// The concept's grounded summary: the sense node's `content`, which `hylla-concept`'s mint
    /// writes and refuses to leave blank. Never the slug, never empty: a sense node without one
    /// fails the read with [`SearchError::ConceptWithoutSummary`].
    pub summary: String,
    /// Every node with an `expresses` edge pointing at this concept.
    pub members: Vec<NodeId>,
}

/// Lists every corpus concept as a [`ConceptGroup`] with its GLOBAL membership
/// (every `expresses` edge across every artifact/branch at HEAD). The
/// authority-unbounded projection the FE graph view consumes (whole-corpus
/// concept overlay); the MCP tool surface funnels through
/// [`get_concept_group_bounded`] instead, which pins membership to one
/// artifact+branch+snapshot.
///
/// # Errors
/// As [`get_concept_group_bounded`].
pub async fn get_concept_group(storage: &dyn Storage) -> Result<Vec<ConceptGroup>, SearchError> {
    get_concept_group_bounded(storage, None, None).await
}

/// Lists every corpus concept as a [`ConceptGroup`] whose membership is FILTERED
/// to the nodes reachable at a pinned authority.
///
/// Concept METADATA stays global — a `concept.Concept` node is corpus-scoped
/// (ONE per slug, SPEC §1.1.18) and is listed regardless of `member_scope`, so
/// the concept catalogue never varies by who is asking. Only the MEMBERSHIP is
/// pinned: `member_scope` (`Some(Scope::Artifact(..))` for a bound read, `None`
/// = every artifact) bounds each `expresses` lookup to one artifact+branch, and
/// `member_at` (`Some(SnapshotPredicate::At(pin))`, `None` = HEAD) bounds it to
/// the pinned snapshot — so a concept linked from two branches returns only the
/// pinned branch's members, and a member whose `expresses` edge is minted at a
/// later band is invisible at an earlier pin (pin-N-cannot-see-N+1).
///
/// STORAGE OWNS THE BAND RULE on both streams — this projection holds no
/// predicate of its own, so there is one definition of "working" rather than a
/// Rust copy that can drift from it. A COMMITTED `At` pin routes through
/// `push_exclude_working_band` (`hylla-storage-sqlite/src/reads.rs`), which
/// excludes the scaled in-flight overlay (`version_start >= SCALE` off a
/// boundary) while deliberately KEEPING legacy band-0 raw committed content
/// (`version_start` below `SCALE`) — a Rust-side band test cannot express that,
/// because `Snapshot`'s modulo reports such a raw row as in-flight. A WORKING
/// `At` pin resolves that session's own overlay as a plain half-open window.
/// Every inequality comparator excludes the working band via
/// `push_committed_only`. HEAD is open windows only.
///
/// An `expresses` edge outlives its source node — storage closes node and edge
/// windows independently and declines to guarantee otherwise — so membership is
/// filtered through [`open_node_ids`], one drain shared by every concept.
///
/// Both streams are drained to completion (SPEC §1.1.22 NO SILENT CAPS) — a
/// concept with a thousand members is never silently cut short.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from any stream, and refuses the whole read
/// with [`SearchError::ConceptWithoutSummary`] at the first sense node with no grounded summary.
pub async fn get_concept_group_bounded(
    storage: &dyn Storage,
    member_scope: Option<Scope>,
    member_at: Option<SnapshotPredicate>,
) -> Result<Vec<ConceptGroup>, SearchError> {
    get_concept_group_read(storage, member_scope, member_at, None).await
}

pub async fn get_concept_group_with_context(
    storage: &dyn Storage,
    context: hylla_storage::ReadContext,
) -> Result<Vec<ConceptGroup>, SearchError> {
    get_concept_group_read(storage, None, None, Some(context)).await
}

async fn get_concept_group_read(
    storage: &dyn Storage,
    member_scope: Option<Scope>,
    member_at: Option<SnapshotPredicate>,
    context: Option<hylla_storage::ReadContext>,
) -> Result<Vec<ConceptGroup>, SearchError> {
    let query = NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![CONCEPT_NODE_KIND.into()],
        ..Default::default()
    };
    let mut concepts = match &context {
        Some(context) => storage.nodes_with_context(query, context.clone()),
        None => storage.nodes(query),
    };

    let Some(first_concept) = concepts.next().await.transpose()? else {
        return Ok(Vec::new());
    };
    let present = if let Some(context) = &context {
        let mut stream = storage.node_ids_with_context(
            NodeQuery {
                scope: member_scope.clone(),
                snapshot: member_at,
                ..Default::default()
            },
            context.clone(),
        );
        let mut present = std::collections::HashSet::new();
        while let Some(id) = stream.next().await {
            present.insert(id?);
        }
        present
    } else {
        open_node_ids(storage, member_scope.clone(), member_at).await?
    };
    let mut concepts = Box::pin(futures::stream::once(async { Ok(first_concept) }).chain(concepts));
    let mut groups = Vec::new();
    while let Some(concept) = concepts.next().await {
        let concept = concept?;
        let slug = concept.core.name.to_string();
        // Only sense nodes are read here: an alias's `content` is its canonical target's id.
        let Some(summary) = concept
            .core
            .content
            .clone()
            .filter(|content| !content.trim().is_empty())
        else {
            return Err(SearchError::ConceptWithoutSummary {
                concept_id: concept.core.id,
            });
        };

        let mut members = Vec::new();
        let query = EdgeQuery {
            scope: member_scope.clone(),
            kinds: vec![EXPRESSES_EDGE_KIND.into()],
            to: Some(concept.core.id.clone()),
            snapshot: member_at,
            ..Default::default()
        };
        let mut member_edges = match &context {
            Some(context) => storage.edges_with_context(query, context.clone()),
            None => storage.edges(query),
        };
        while let Some(edge) = member_edges.next().await {
            let edge = edge?;
            if !present.contains(&edge.from) {
                continue;
            }
            members.push(edge.from);
        }

        groups.push(ConceptGroup {
            concept_id: concept.core.id,
            slug,
            summary,
            members,
        });
    }

    Ok(groups)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage::{WorkingEdgeOpen, WorkingOpen, WorkingSetOp};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/concept-group-fixture", "main").unwrap()
    }

    /// Corpus-concept `ArtifactRef` namespace — the single source of truth is
    /// `hylla_concept::handlers::corpus_concept_namespace()`
    /// (`hylla-concept/src/handlers/submit.rs`), imported via the U2
    /// `[dev-dependencies]` `hylla-concept` entry so this fixture can NEVER
    /// drift from prod's segment pairing (`__corpus__@concepts/<slug>`).
    fn concept_artifact() -> ArtifactRef {
        hylla_concept::handlers::corpus_concept_namespace()
    }

    /// The grounded summary a fixture concept carries, as mint writes it into `content`.
    fn grounded(slug: &str) -> String {
        format!("what every node expressing {slug} has in common")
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
                content: Some(grounded(slug)),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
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
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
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
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn get_concept_group_lists_a_concept_with_its_expressing_members() {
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

        let groups = get_concept_group(&storage)
            .await
            .expect("get_concept_group");
        assert_eq!(groups.len(), 1);
        let group = &groups[0];
        assert_eq!(group.concept_id, concept.core.id);
        assert_eq!(group.slug, "binary-search");
        let mut members = group.members.clone();
        members.sort();
        let mut expected = vec![member_a.core.id, member_b.core.id];
        expected.sort();
        assert_eq!(members, expected);
    }

    /// `summary` is the sense node's grounded summary, which mint writes into `content`, and never
    /// the slug that sits beside it.
    #[tokio::test]
    async fn a_group_carries_its_concept_sense_nodes_grounded_summary() {
        let storage = store().await;
        let concept = concept_node("binary-search");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let groups = get_concept_group(&storage)
            .await
            .expect("get_concept_group");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].slug, "binary-search");
        assert_eq!(groups[0].summary, grounded("binary-search"));
        assert_ne!(groups[0].summary, groups[0].slug);
    }

    /// Mint never writes a blank summary, so a sense node without one is bad data: the read
    /// refuses it by its id rather than showing the slug, an empty string or nothing.
    #[tokio::test]
    async fn a_concept_with_no_grounded_summary_is_refused_naming_it() {
        for content in [None, Some(String::new()), Some(" \n\t ".to_owned())] {
            let storage = store().await;
            let mut concept = concept_node("ungrounded");
            concept.core.content = content.clone();
            storage
                .apply(ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![concept.clone()],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");

            let err = get_concept_group(&storage)
                .await
                .expect_err("a concept with no grounded summary must be refused");
            match err {
                SearchError::ConceptWithoutSummary { concept_id } => {
                    assert_eq!(concept_id, concept.core.id, "content {content:?}");
                }
                other => panic!("content {content:?}: wrong refusal {other:?}"),
            }
        }
    }

    /// An alias node's `content` is the canonical sense's id, not a summary. The group lists the
    /// sense once, with the sense's own summary, and the alias is no group's source.
    #[tokio::test]
    async fn an_alias_node_is_never_a_group_or_its_summary() {
        let storage = store().await;
        let sense = concept_node("binary-search");
        let alias = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&concept_artifact())
                    .segment("bisection")
                    .build(),
                kind: "concept.ConceptAlias".into(),
                name: "bisection".into(),
                content: Some(sense.core.id.to_string()),
                ..sense.core.clone()
            },
            ..sense.clone()
        };
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![sense.clone(), alias.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let groups = get_concept_group(&storage)
            .await
            .expect("get_concept_group");
        assert_eq!(
            groups.iter().map(|g| &g.concept_id).collect::<Vec<_>>(),
            vec![&sense.core.id],
            "only the sense is a group"
        );
        assert_eq!(groups[0].summary, grounded("binary-search"));
        assert!(
            groups
                .iter()
                .all(|g| g.summary != sense.core.id.to_string()),
            "no group shows an alias's redirect as its summary"
        );
    }

    #[tokio::test]
    async fn get_concept_group_reports_an_empty_membership_for_an_unexpressed_concept() {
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

        let groups = get_concept_group(&storage)
            .await
            .expect("get_concept_group");
        assert_eq!(groups.len(), 1);
        assert!(groups[0].members.is_empty());
    }

    #[tokio::test]
    async fn get_concept_group_on_an_empty_store_returns_no_groups() {
        let storage = store().await;
        let groups = get_concept_group(&storage)
            .await
            .expect("get_concept_group");
        assert!(groups.is_empty());
    }

    async fn large_payload_members(storage: &SqliteStorage) -> Vec<Node> {
        let artifact = artifact();
        let mut nodes: Vec<_> = (0..513)
            .map(|index| {
                let mut node = member_node(&artifact, &format!("member-{index:04}"));
                node.core.content = Some("large member payload\n".repeat(1024));
                node
            })
            .collect();
        nodes[1].version = nodes[1]
            .version
            .close(Snapshot::committed(2).unwrap())
            .expect("closed member window");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges: Vec::new(),
            })
            .await
            .expect("large payload members");
        nodes
    }

    #[tokio::test]
    async fn context_empty_concept_catalogue_skips_membership_id_statements() {
        let storage = store().await;
        let nodes = large_payload_members(&storage).await;
        assert!(nodes.len() > 256);
        let id_statements = storage.reader_node_id_statement_count();
        let payload_rows = storage.reader_payload_row_count();

        let groups =
            get_concept_group_with_context(&storage, hylla_storage::ReadContext::default())
                .await
                .expect("empty concept catalogue");

        assert!(groups.is_empty(), "ordinary nodes are not concept groups");
        assert_eq!(
            storage.reader_node_id_statement_count() - id_statements,
            0,
            "an empty concept catalogue must not scan membership IDs"
        );
        assert_eq!(
            storage.reader_payload_row_count() - payload_rows,
            0,
            "an empty catalogue must not decode ordinary node payloads"
        );
    }

    #[tokio::test]
    async fn context_concept_catalogue_keeps_global_live_members_across_id_chunks() {
        let storage = store().await;
        let nodes = large_payload_members(&storage).await;
        let concept = concept_node("global-live-members");
        let foreign_artifact =
            ArtifactRef::new("github.com/hylla-io/concept-group-other-fixture", "dev").unwrap();
        let foreign = member_node(&foreign_artifact, "foreign");
        let scope = Scope::Artifact(artifact());
        let mut closed_edge = expresses_edge(scope.clone(), &nodes[2], &concept);
        closed_edge.version = closed_edge
            .version
            .close(Snapshot::committed(2).unwrap())
            .expect("closed edge window");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("corpus concept");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![
                    expresses_edge(scope.clone(), &nodes[0], &concept),
                    expresses_edge(scope.clone(), &nodes[512], &concept),
                    expresses_edge(scope, &nodes[1], &concept),
                    closed_edge,
                ],
            })
            .await
            .expect("live and closed memberships");
        let foreign_scope = Scope::Artifact(foreign_artifact);
        storage
            .apply(ChangeSet {
                scope: foreign_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![foreign.clone()],
                edges: vec![expresses_edge(foreign_scope, &foreign, &concept)],
            })
            .await
            .expect("membership in another artifact and branch");
        let id_statements = storage.reader_node_id_statement_count();
        let payload_rows = storage.reader_payload_row_count();

        let groups =
            get_concept_group_with_context(&storage, hylla_storage::ReadContext::default())
                .await
                .expect("global concept groups");

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].concept_id, concept.core.id);
        assert_eq!(groups[0].summary, grounded("global-live-members"));
        let mut actual = groups[0].members.clone();
        actual.sort();
        let mut expected = vec![
            nodes[0].core.id.clone(),
            nodes[512].core.id.clone(),
            foreign.core.id,
        ];
        expected.sort();
        assert_eq!(
            actual, expected,
            "closed nodes and closed edges are not members"
        );
        assert!(
            storage.reader_node_id_statement_count() - id_statements > 1,
            "the real ID projection must cross a chunk boundary"
        );
        assert_eq!(
            storage.reader_payload_row_count() - payload_rows,
            1,
            "only the corpus concept needs its payload decoded"
        );
    }

    /// The dangling-endpoint defence: a member whose NODE window closed while
    /// its `expresses` edge stayed OPEN is not membership, and the surviving
    /// sibling proves the filter drops only the dangling endpoint.
    #[tokio::test]
    async fn a_member_whose_node_window_closed_leaves_the_group_while_its_edge_stays_open() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let concept = concept_node("closed-endpoint");
        let gone = member_node(&artifact, "gone.rs");
        let live = member_node(&artifact, "live.rs");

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
                nodes: vec![gone.clone(), live.clone()],
                edges: vec![
                    expresses_edge(scope.clone(), &gone, &concept),
                    expresses_edge(scope.clone(), &live, &concept),
                ],
            })
            .await
            .expect("member apply");

        // Node-only retirement: a pre-closed window with NO eviction, so nothing
        // touches the incident edges (`close_incident_edges` runs on eviction).
        let mut closed = gone.clone();
        closed.version = SnapshotWindow::open(Snapshot::committed(2).unwrap())
            .close(Snapshot::committed(3).unwrap())
            .expect("close window");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed],
                edges: Vec::new(),
            })
            .await
            .expect("close apply");

        let mut open_edge_sources = Vec::new();
        let mut edges = storage.edges(EdgeQuery {
            kinds: vec![EXPRESSES_EDGE_KIND.into()],
            to: Some(concept.core.id.clone()),
            ..Default::default()
        });
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge row");
            assert!(edge.version.is_open(), "the expresses edges stay open");
            open_edge_sources.push(edge.from);
        }
        assert!(
            open_edge_sources.contains(&gone.core.id),
            "the retired member's expresses edge is still open — the exclusion \
             must come from the node read, not from a closed edge"
        );

        let groups = get_concept_group(&storage)
            .await
            .expect("get_concept_group");
        assert_eq!(
            groups[0].members,
            vec![live.core.id],
            "the closed-node member is gone; the open-node member remains"
        );
    }

    /// Pin semantics mirror `get_node` / `hylla-skill`'s `node_exists_at`: a
    /// working-band row is in-flight session state at a committed pin, and
    /// present at HEAD.
    #[tokio::test]
    async fn a_working_band_member_counts_at_head_but_not_at_a_committed_pin() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let concept = concept_node("in-flight-endpoint");
        let mut wip = member_node(&artifact, "wip.rs");
        wip.version = SnapshotWindow::open(Snapshot::working(1, 1).unwrap());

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
                nodes: Vec::new(),
                edges: vec![expresses_edge(scope.clone(), &wip, &concept)],
            })
            .await
            .expect("edge apply");
        storage
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node: wip.clone() })])
            .await
            .expect("working open");

        let head = get_concept_group(&storage).await.expect("head");
        assert_eq!(
            head[0].members,
            vec![wip.core.id.clone()],
            "HEAD counts the working-band row as present"
        );

        let pinned = get_concept_group_bounded(
            &storage,
            Some(scope),
            Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
        )
        .await
        .expect("pinned");
        assert_eq!(pinned.len(), 1, "the corpus concept is still listed");
        assert!(
            pinned[0].members.is_empty(),
            "a committed pin never counts another session's working row as present"
        );
    }

    /// AC2/AC4: a concept expressed from BOTH branches — a bound membership
    /// read returns ONLY the pinned branch's member, while the concept itself
    /// (corpus metadata) is still listed for either pin.
    #[tokio::test]
    async fn get_concept_group_bounded_to_a_branch_returns_only_that_branchs_members() {
        let storage = store().await;
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/concept-group-fixture", "dev").unwrap();
        let main_scope = Scope::Artifact(main.clone());
        let dev_scope = Scope::Artifact(dev.clone());
        let concept = concept_node("shared-concept");
        let on_main = member_node(&main, "m.rs");
        let on_dev = member_node(&dev, "d.rs");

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
                scope: main_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![on_main.clone()],
                edges: vec![expresses_edge(main_scope.clone(), &on_main, &concept)],
            })
            .await
            .expect("main apply");
        storage
            .apply(ChangeSet {
                scope: dev_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![on_dev.clone()],
                edges: vec![expresses_edge(dev_scope.clone(), &on_dev, &concept)],
            })
            .await
            .expect("dev apply");

        let bound_main = get_concept_group_bounded(
            &storage,
            Some(main_scope),
            Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
        )
        .await
        .expect("bounded main");
        assert_eq!(bound_main.len(), 1, "the corpus concept is still listed");
        assert_eq!(
            bound_main[0].members,
            vec![on_main.core.id.clone()],
            "a main-bound read returns only the main member, never the dev member"
        );

        let bound_dev = get_concept_group_bounded(
            &storage,
            Some(dev_scope),
            Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
        )
        .await
        .expect("bounded dev");
        assert_eq!(
            bound_dev[0].members,
            vec![on_dev.core.id],
            "a dev-bound read returns only the dev member"
        );

        // The unbounded projection (FE overlay) still sees both.
        let global = get_concept_group(&storage).await.expect("global");
        assert_eq!(
            global[0].members.len(),
            2,
            "the global projection is unchanged"
        );
    }

    /// The node and edge axes move INDEPENDENTLY here: the member node stays OPEN
    /// throughout while its `expresses` edge CLOSES at band 2, so the retirement
    /// is visible only through the edge pin. Streaming the member edges at HEAD
    /// would drop the membership at BOTH pins, since a closed edge has no open
    /// window — the band-1 arm is what catches it.
    #[tokio::test]
    async fn a_member_whose_expresses_edge_closed_before_the_pin_is_not_membership() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();

        let concept = concept_node("retired-membership");
        let member = member_node(&artifact, "member.rs");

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
                nodes: vec![member.clone()],
                edges: vec![expresses_edge(scope.clone(), &member, &concept)],
            })
            .await
            .expect("member apply");

        let mut retired = expresses_edge(scope.clone(), &member, &concept);
        retired.version = SnapshotWindow::open(c1).close(c2).expect("close window");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![retired],
            })
            .await
            .expect("edge close apply");

        assert!(
            open_node_ids(
                &storage,
                Some(scope.clone()),
                Some(SnapshotPredicate::at(c2))
            )
            .await
            .expect("node read")
            .contains(&member.core.id),
            "the member NODE is still present at band 2 — only its edge retired"
        );

        assert_eq!(
            bounded_members(&storage, &scope, Some(SnapshotPredicate::at(c1))).await,
            vec![member.core.id.clone()],
            "the edge was open at band 1, so the pin lists the member"
        );
        assert!(
            bounded_members(&storage, &scope, Some(SnapshotPredicate::at(c2)))
                .await
                .is_empty(),
            "the edge closed at band 2, so a band-2 pin drops the membership"
        );
    }

    /// The answer the STORAGE reads alone yield at `pin`: every `expresses`
    /// source the edge stream returns at that pin whose node the node stream
    /// also returns there. The oracle [`get_concept_group_bounded`] must equal —
    /// the projection owes no band rule of its own.
    async fn storage_members(
        storage: &SqliteStorage,
        scope: &Scope,
        concept: &NodeId,
        pin: Option<SnapshotPredicate>,
    ) -> Vec<NodeId> {
        let present = open_node_ids(storage, Some(scope.clone()), pin)
            .await
            .expect("node read");
        let mut members = Vec::new();
        let mut edges = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec![EXPRESSES_EDGE_KIND.into()],
            to: Some(concept.clone()),
            snapshot: pin,
            ..Default::default()
        });
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge row");
            if present.contains(&edge.from) {
                members.push(edge.from);
            }
        }
        members.sort();
        members
    }

    async fn bounded_members(
        storage: &SqliteStorage,
        scope: &Scope,
        pin: Option<SnapshotPredicate>,
    ) -> Vec<NodeId> {
        let groups = get_concept_group_bounded(storage, Some(scope.clone()), pin)
            .await
            .expect("get_concept_group_bounded");
        assert_eq!(groups.len(), 1, "the corpus concept is listed at every pin");
        let mut members = groups[0].members.clone();
        members.sort();
        members
    }

    /// Membership answers exactly what storage answers, on all three pin shapes
    /// that differ. A WORKING `At` pin resolves the session's own overlay edge,
    /// so dropping it would hide membership storage returns. A COMMITTED pin is
    /// another caller's question and never sees that overlay. A legacy band-0
    /// RAW edge (`version_start` below `SCALE`) reads as in-flight by the modulo
    /// yet is committed content storage deliberately KEEPS at a committed pin —
    /// the arm a Rust-side band predicate gets wrong.
    #[tokio::test]
    async fn membership_equals_the_storage_reads_at_a_working_pin_a_committed_pin_and_head() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let legacy_raw = Snapshot::new(7);
        let working = Snapshot::working(1, 1).unwrap();

        let concept = concept_node("band-rule");
        let mut legacy = member_node(&artifact, "legacy.rs");
        legacy.version = SnapshotWindow::open(legacy_raw);
        let mut legacy_edge = expresses_edge(scope.clone(), &legacy, &concept);
        legacy_edge.version = SnapshotWindow::open(legacy_raw);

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
                nodes: vec![legacy.clone()],
                edges: vec![legacy_edge],
            })
            .await
            .expect("legacy apply");

        let mut wip = member_node(&artifact, "wip.rs");
        wip.version = SnapshotWindow::open(working);
        let mut wip_edge = expresses_edge(scope.clone(), &wip, &concept);
        wip_edge.version = SnapshotWindow::open(working);
        storage
            .advance_working_set(vec![
                WorkingSetOp::Open(WorkingOpen { node: wip.clone() }),
                WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge: wip_edge }),
            ])
            .await
            .expect("working open");

        let mut both = vec![legacy.core.id.clone(), wip.core.id.clone()];
        both.sort();
        let concept_id = concept.core.id.clone();

        let at_working = Some(SnapshotPredicate::at(working));
        assert_eq!(
            storage_members(&storage, &scope, &concept_id, at_working).await,
            both,
            "storage resolves the session's own overlay alongside the legacy edge"
        );
        assert_eq!(
            bounded_members(&storage, &scope, at_working).await,
            storage_members(&storage, &scope, &concept_id, at_working).await,
            "membership is the storage read at a working pin"
        );

        let at_committed = Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap()));
        assert_eq!(
            storage_members(&storage, &scope, &concept_id, at_committed).await,
            vec![legacy.core.id.clone()],
            "storage keeps legacy band-0 raw committed content and drops the overlay"
        );
        assert_eq!(
            bounded_members(&storage, &scope, at_committed).await,
            storage_members(&storage, &scope, &concept_id, at_committed).await,
            "membership is the storage read at a committed pin"
        );

        assert_eq!(
            storage_members(&storage, &scope, &concept_id, None).await,
            both,
            "HEAD is every open window"
        );
        assert_eq!(
            bounded_members(&storage, &scope, None).await,
            storage_members(&storage, &scope, &concept_id, None).await,
            "membership is the storage read at HEAD"
        );
    }
}
