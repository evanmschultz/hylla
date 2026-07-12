//! `hylla_enrichment_context` — the store-backed read that pulls a node plus
//! its EXACT containment children (never a full-artifact scan — see
//! `docs/RUST_REWRITE_EVALUATION.md` "Kill the O(artifact) gate read") and
//! each child's current summarization/eligibility state, so an agent (or the
//! optional server-driven fast path) has everything [`crate::gate::containment_complete`]
//! needs without re-deriving it itself.
//!
//! This module also defines [`EnrichmentStore`] — the narrow store port
//! `hylla-enrich`'s handlers depend on, rather than the much wider
//! `hylla_storage::Storage` (which also carries search/vector/artifact-CRUD
//! surface no enrichment handler touches). Per the hexagonal "smallest
//! concrete design" rule, a domain crate defines exactly the port it needs;
//! a storage adapter (or a thin wrapper over `hylla_storage::Storage`)
//! implements it. `hylla_storage_libsql::LibsqlStorage` satisfies this port's
//! shape with its inherent `get_node`/`nodes`/`edges`/`apply` methods
//! (matching signatures — see that crate's module doc), which is how this
//! unit's fast integration tests exercise a REAL store.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ChangeSet, Edge, EdgeQuery, Enrichment, EnrichmentStatus, Node, NodeId, NodeQuery,
    Scope,
};
use smol_str::SmolStr;
use thiserror::Error;

use crate::gate::GateError;
use crate::plan::PlanError;
use crate::policy::{Eligibility, EligibilityPolicy};

/// The minimal store port every `hylla-enrich::handlers` function needs:
/// read one node, cursor-drain nodes/edges (SPEC §1.1.22 NO SILENT CAPS —
/// these mirror `hylla_storage::Storage`'s own unbounded stream shape), and
/// the sole atomic write primitive.
///
/// `Error` is an associated type (not a shared enum) so a concrete adapter's
/// own typed error (e.g. `hylla_storage_libsql::LibsqlError`) flows through
/// unwrapped rather than this crate inventing a duplicate error hierarchy the
/// port would otherwise have to know about.
#[async_trait]
pub trait EnrichmentStore: Send + Sync {
    /// The adapter's own typed error.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Reads one node by id within `scope` at HEAD.
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error>;

    /// Streams every node matching `q`, cursor-drained — the default,
    /// unbounded read shape.
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>>;

    /// Streams every edge matching `q`, cursor-drained.
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>>;

    /// The sole atomic write primitive.
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error>;
}

/// Errors any `hylla-enrich::handlers` function can fail with.
///
/// `Store`'s inner error is NOT wired via `#[from]`: a generic blanket
/// `impl<E> From<E> for HandlerError<E>` would collide with the concrete
/// `#[from] GateError`/`#[from] PlanError` impls the moment `E` is
/// instantiated to one of those types (a genuine Rust coherence conflict,
/// not just a style choice) — callers use `.map_err(HandlerError::Store)`
/// at the point a store call fails instead.
#[derive(Debug, Error)]
pub enum HandlerError<E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    /// The underlying store adapter failed.
    #[error("store error: {0}")]
    Store(E),
    /// The containment-completeness gate rejected a submission.
    #[error(transparent)]
    Gate(#[from] GateError),
    /// Building the dep-leveled plan failed.
    #[error(transparent)]
    Plan(#[from] PlanError),
}

/// The ONE canonical containment edge kind every producer (the code and doc
/// builders in `hylla-ingest`, the fe-api graph-view seam) writes at ingest
/// time — see `docs/RUST_REWRITE_EVALUATION.md` "EDGES AT INGEST" and
/// `hylla_graph_stats`'s real `edges_by_kind` output, which shows the flat
/// `"contains"` string, never a domain-prefixed `"code.contains"`/
/// `"doc.contains"` variant. This crate previously matched on a
/// `".contains"` SUFFIX (to stay agnostic across a domain-prefixed scheme
/// that was never actually adopted); since `"contains".ends_with(".contains")`
/// is false (the suffix is longer than the whole string it's supposedly a
/// suffix of), that suffix check silently matched NOTHING against real
/// ingest output — `containment_children` was always empty and the
/// child-completeness gate accepted every submission unconditionally. Exact
/// string equality against the one value ingest actually writes is both
/// correct and the smallest fix; if a second containment kind is ever
/// introduced, widen this match explicitly rather than reintroducing a
/// suffix guess.
pub(crate) const CONTAINS_KIND: &str = "contains";

/// Whether `kind` is the containment edge kind.
pub(crate) fn is_containment_kind(kind: &str) -> bool {
    kind == CONTAINS_KIND
}

/// Reads the EXACT containment children of `parent` — one filtered edge
/// stream keyed on `from = parent`, never a full-scope node scan (the O(n)
/// gate-read defect this rebuild fixes by construction).
pub async fn containment_children<S: EnrichmentStore>(
    store: &S,
    scope: &Scope,
    parent: &NodeId,
) -> Result<Vec<NodeId>, HandlerError<S::Error>> {
    let mut stream = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        from: Some(parent.clone()),
        ..Default::default()
    });
    let mut children = Vec::new();
    while let Some(edge) = stream.next().await {
        let edge = edge.map_err(HandlerError::Store)?;
        if is_containment_kind(edge.kind.as_str()) {
            children.push(edge.to);
        }
    }
    Ok(children)
}

/// One containment child's identity, kind, eligibility classification, and
/// current enrichment state — everything [`crate::gate::containment_complete`]
/// and an agent's context view both need about a single child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildStatus {
    /// The child's id.
    pub id: NodeId,
    /// The child's display name.
    pub name: SmolStr,
    /// The child's structural kind.
    pub kind: SmolStr,
    /// Whether the child is a valid enrichment target at all (SPEC §4.14).
    pub eligibility: Eligibility,
    /// The child's current enrichment state, if any.
    pub enrichment: Option<Enrichment>,
}

/// Resolves each id in `children` to its full [`ChildStatus`], one
/// `get_node` per id — `hylla_storage::Storage` has no batch-by-ids read
/// (only single `get_node` plus unbounded streams), so this is the smallest
/// correct implementation over what the port actually exposes today.
pub async fn resolve_children<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    children: &[NodeId],
) -> Result<Vec<ChildStatus>, HandlerError<S::Error>> {
    let mut out = Vec::with_capacity(children.len());
    for id in children {
        let node = store
            .get_node(scope, id)
            .await
            .map_err(HandlerError::Store)?;
        out.push(ChildStatus {
            id: node.core.id.clone(),
            name: node.core.name.clone(),
            kind: node.core.kind.clone(),
            eligibility: policy.classify(&node.core),
            enrichment: node.enrichment.clone(),
        });
    }
    Ok(out)
}

/// Derives [`crate::gate::containment_complete`]'s three arguments
/// (`children`, `summaries`, `ineligible`) from resolved [`ChildStatus`]es:
/// a child counts as summarized only once it is BOTH eligible AND actually
/// stamped `Enriched`; a child ineligible by policy, or explicitly stamped
/// `EnrichmentIneligible`, goes into the ineligible set instead (SPEC §4.14
/// "ineligible counts as satisfied" — see [`Eligibility::satisfies_containment`]).
pub fn gate_inputs(
    children: &[ChildStatus],
) -> (Vec<NodeId>, HashMap<NodeId, &str>, HashSet<NodeId>) {
    let ids = children.iter().map(|c| c.id.clone()).collect();
    let mut summaries = HashMap::new();
    let mut ineligible = HashSet::new();

    for child in children {
        if matches!(child.eligibility, Eligibility::Ineligible(_)) {
            ineligible.insert(child.id.clone());
            continue;
        }
        match child.enrichment.as_ref() {
            Some(e) if e.status == EnrichmentStatus::Enriched => {
                // The gate itself only checks presence (`GateError`'s
                // signature is `&HashMap<NodeId, &str>`), but an agent-facing
                // context view needs the actual prose — carrying the real
                // `summary` text here (rather than the historical "" filler)
                // is what lets `hylla_enrichment_context` show a parent
                // "what did my child say", not just "did my child say
                // something".
                summaries.insert(child.id.clone(), e.summary.as_str());
            }
            Some(e) if e.status == EnrichmentStatus::EnrichmentIneligible => {
                ineligible.insert(child.id.clone());
            }
            _ => {}
        }
    }

    (ids, summaries, ineligible)
}

/// The full store-backed answer to `hylla_enrichment_context`: the target
/// node itself plus its containment children's resolved status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrichmentContext {
    /// The node being asked about.
    pub node: Node,
    /// Its direct containment children, each with resolved eligibility +
    /// enrichment state.
    pub children: Vec<ChildStatus>,
}

/// Store-backed logic for `hylla_enrichment_context`: read `node_id` plus
/// its containment children's summarization state, without ever scanning
/// the whole scope.
///
/// # Errors
/// Propagates the underlying [`EnrichmentStore`] error (e.g. the target node
/// itself does not exist).
pub async fn enrichment_context<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    node_id: &NodeId,
) -> Result<EnrichmentContext, HandlerError<S::Error>> {
    let node = store
        .get_node(scope, node_id)
        .await
        .map_err(HandlerError::Store)?;
    let child_ids = containment_children(store, scope, node_id).await?;
    let children = resolve_children(store, policy, scope, &child_ids).await?;
    Ok(EnrichmentContext { node, children })
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, NodeCore, NodeIdBuilder, Version, VersionWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::policy::DefaultEligibilityPolicy;

    /// `LibsqlStorage`'s inherent `get_node`/`nodes`/`edges`/`apply` methods
    /// already match this port's shape byte-for-byte (see that crate's
    /// module doc); this impl is `#[cfg(test)]`-only glue exercising a REAL
    /// libsql-backed store for this crate's fast integration tests, per the
    /// house rule against behavioral mocks.
    #[async_trait]
    impl EnrichmentStore for LibsqlStorage {
        type Error = hylla_storage_libsql::LibsqlError;

        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
            LibsqlStorage::get_node(self, scope, id).await
        }

        fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
            LibsqlStorage::nodes(self, q)
        }

        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
            LibsqlStorage::edges(self, q)
        }

        async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
            LibsqlStorage::apply(self, cs).await
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, version: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(version)),
            enrichment: None,
        }
    }

    fn contains_edge(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            kind: CONTAINS_KIND.into(),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(version)),
        }
    }

    #[tokio::test]
    async fn enrichment_context_reports_children_and_their_summarized_state() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let parent = node(&artifact, "parent", "code.File", 1);
        let mut summarized_child = node(&artifact, "child_a", "code.Function", 1);
        summarized_child.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "child_a does the thing".to_string(),
        });
        let unsummarized_child = node(&artifact, "child_b", "code.Function", 1);

        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![
                parent.clone(),
                summarized_child.clone(),
                unsummarized_child.clone(),
            ],
            edges: vec![
                contains_edge(&artifact, "parent", "child_a", 1),
                contains_edge(&artifact, "parent", "child_b", 1),
            ],
        };
        storage.apply(cs).await.expect("apply");

        let ctx = enrichment_context(&storage, &policy, &scope, &parent.core.id)
            .await
            .expect("enrichment_context");

        assert_eq!(ctx.node.core.id, parent.core.id);
        assert_eq!(ctx.children.len(), 2);
        let by_id: HashMap<NodeId, &ChildStatus> =
            ctx.children.iter().map(|c| (c.id.clone(), c)).collect();
        assert!(by_id[&summarized_child.core.id].enrichment.is_some());
        assert!(by_id[&unsummarized_child.core.id].enrichment.is_none());
        assert_eq!(
            by_id[&summarized_child.core.id].eligibility,
            Eligibility::Summarizable
        );
    }

    #[tokio::test]
    async fn enrichment_context_carries_the_targets_own_stored_content() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let mut page = node(&artifact, "doc.pdf/0", "doc.Page", 1);
        page.core.content = Some("layer2 extracted page text".to_string());

        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![page.clone()],
            edges: Vec::new(),
        };
        storage.apply(cs).await.expect("apply");

        let ctx = enrichment_context(&storage, &policy, &scope, &page.core.id)
            .await
            .expect("enrichment_context");

        assert_eq!(
            ctx.node.core.content.as_deref(),
            Some("layer2 extracted page text")
        );
    }

    #[tokio::test]
    async fn gate_inputs_treats_anonymous_block_children_as_ineligible() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let parent = node(&artifact, "parent", "code.File", 1);
        let anon_block = node(&artifact, "block_0", "code.Block", 1);

        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![parent.clone(), anon_block.clone()],
            edges: vec![contains_edge(&artifact, "parent", "block_0", 1)],
        };
        storage.apply(cs).await.expect("apply");

        let ctx = enrichment_context(&storage, &policy, &scope, &parent.core.id)
            .await
            .expect("enrichment_context");
        let (ids, summaries, ineligible) = gate_inputs(&ctx.children);

        assert_eq!(ids, vec![anon_block.core.id.clone()]);
        assert!(summaries.is_empty());
        assert!(ineligible.contains(&anon_block.core.id));
    }

    #[tokio::test]
    async fn enrichment_context_on_unknown_node_propagates_store_error() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;
        let ghost = NodeIdBuilder::new(&artifact).segment("ghost").build();

        let err = enrichment_context(&storage, &policy, &scope, &ghost)
            .await
            .unwrap_err();
        assert!(matches!(err, HandlerError::Store(_)));
    }
}
