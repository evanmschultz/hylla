//! Store-backed `hylla_concept_extract_ready` + `hylla_concept_extract_mark_done`
//! — the per-artifact gate + close-the-loop marker for the concept EXTRACT
//! phase. An unmarked artifact is ready once every summary enrichment can
//! produce at the pin is current. Unfinished work blocked by a dangling edge
//! cannot run at this pin and does not hold extraction.
//!
//! [`mark_extract_done`] writes that durable marker through a plain `apply()`
//! [`ChangeSet`] (no SQLite schema change — the marker is an ordinary graph
//! node) so a restarted process re-emits ONLY unmarked artifacts: presence of
//! the marker, not any in-memory flag, is the durable "extraction complete"
//! record.
//!
//! **Why the marker is a CORPUS node, not an artifact node.** The marker MUST
//! NOT enter the per-artifact ENRICHMENT frontier: no declaration classes
//! `concept.ExtractDone`, so an artifact-scoped marker would stop that
//! artifact's frontier with an undeclared-kind error. Living at [`Scope::Corpus`] (like the concept nodes
//! themselves) keeps it structurally invisible to every artifact-scoped
//! enrichment read, and its id encodes the artifact so it stays per-artifact.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use futures::TryStreamExt;
use futures::stream::BoxStream;
use hylla_enrich::{
    Eligibility, EligibilityError, EligibilityPolicy, EnrichmentStore, HandlerError,
    handlers::ready::enrichment_ready_snapshot,
};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Edge, EdgeQuery, EnrichmentStatus, HashHex, Node,
    NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, SnapshotPredicate, SnapshotWindow,
    content_fingerprint, corpus_concept_namespace,
};
use hylla_storage::{Storage, StorageError};
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;

use crate::handlers::submit::CONCEPT_VERSION;
use crate::handlers::submit_sequence::{ConceptHost, ConceptSubmitError, prefilter_declaration};

/// The structural kind of an extract-done marker node. A dedicated
/// `concept.*` kind (distinct from `concept.Concept`) so a kind-filtered
/// concept query never mistakes a marker for a real concept node.
pub const EXTRACT_DONE_KIND: &str = "concept.ExtractDone";

/// The fixed first id segment every extract-done marker sits under, keeping
/// markers namespaced away from concept slugs within the corpus id space.
const EXTRACT_DONE_SEGMENT: &str = "__extract_done__";

/// The deterministic corpus-scope [`NodeId`] of `artifact`'s extract-done
/// marker: `__corpus__@concepts/__extract_done__/<artifact_id>@<branch>`. Built
/// under [`corpus_concept_namespace`] so [`hylla_model::NodeCore::validate`](hylla_model::Validate::validate)'s
/// AF8 id↔scope check passes for the [`Scope::Corpus`] marker, with the
/// artifact ref rendered as a trailing segment to keep the marker per-artifact.
#[must_use]
pub fn extract_done_marker_id(artifact: &ArtifactRef) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(EXTRACT_DONE_SEGMENT)
        .segment(artifact.to_string())
        .build()
}

/// Errors from the extract-phase gate/marker handlers.
#[derive(Debug, Error)]
pub enum ExtractReadyError {
    /// A direct storage read/write (marker lookup or marker write) failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Computing the summary frontier via `hylla-enrich` failed (a
    /// plan-construction error or a propagated store error).
    #[error(transparent)]
    Enrich(#[from] HandlerError<StorageError>),
    /// C4 (SOL MINOR): a node exists at the deterministic extract-done marker id
    /// but its `kind` is NOT [`EXTRACT_DONE_KIND`] — a drifted or foreign node
    /// squatting the marker id. Fail LOUD (never treat it as "extraction done":
    /// that would silently suppress the artifact's extraction forever) so the
    /// corruption surfaces instead of a silent skip.
    #[error("corrupt extract-done marker at `{id}`: expected kind `{expected}`, found `{found}`")]
    CorruptMarker {
        /// The marker node id whose occupant has the wrong kind.
        id: String,
        /// The kind a real marker must carry ([`EXTRACT_DONE_KIND`]).
        expected: &'static str,
        /// The kind actually found at the marker id.
        found: String,
    },
    /// A node's kind is not classed by the declared unit rules, so whether it
    /// is a container cannot be decided.
    #[error(transparent)]
    Eligibility(#[from] EligibilityError),
    /// The node asked to be marked is not live in the artifact.
    #[error("node `{node_id}` is not live in artifact {artifact}")]
    NotInArtifact {
        /// The node named.
        node_id: NodeId,
        /// The artifact it must be live in.
        artifact: ArtifactRef,
    },
    /// The node asked to be marked is live but is not a container, so no
    /// extract agent was ever offered it.
    #[error("node `{node_id}` (kind `{kind}`) is not a container")]
    NotAContainer {
        /// The node named.
        node_id: NodeId,
        /// Its stored kind.
        kind: SmolStr,
    },
}

/// The structural kind of a per-container extract-done marker.
pub const CONTAINER_EXTRACT_DONE_KIND: &str = "concept.ContainerExtractDone";

/// A segment distinct from the per-artifact one: a container id and an
/// artifact id can spell the same string (a branch may contain `/`).
const CONTAINER_EXTRACT_DONE_SEGMENT: &str = "__container_extract_done__";

/// The corpus id of `container`'s extract-done marker. The container id
/// carries its artifact and branch, so the marker is per branch.
#[must_use]
pub fn container_extract_marker_id(container: &NodeId) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(CONTAINER_EXTRACT_DONE_SEGMENT)
        .segment(container.as_str())
        .build()
}

/// One artifact's concept-extract work, one item per container.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContainerFrontier {
    /// Containers ready for an extract agent now, in id order. Empty while
    /// any summary the caller may see is owed.
    pub ready: Vec<NodeId>,
    /// The containers in the artifact the caller may see.
    pub containers: u64,
    /// Containers extracted from the grounding they hold now.
    pub done: u64,
    /// Containers extracted once whose grounding has changed since, so they
    /// are owed an extract again.
    pub changed: u64,
    /// Analogy pairs the declared prefilter budget cut, summed over the
    /// extractions still current. Never queued, so never judged.
    pub pairs_cut: u64,
    /// Visible nodes in the artifact still owed a summary.
    pub summary_frontier_remaining: u64,
}

/// What a container's marker records: the grounding the extract read, and
/// what the prefilter could not queue from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContainerMark {
    grounding: String,
    pairs_cut: u64,
}

/// Every container of one artifact at a pin, with the digest of the
/// grounding an extract agent is given for each: its own summary and every
/// summarized child's. A re-summary anywhere below changes that grounding, so
/// the digest is what a marker is held to.
struct Containers {
    live: BTreeMap<NodeId, SmolStr>,
    grounding: BTreeMap<NodeId, HashHex>,
}

fn summary_hash(node: &Node) -> Option<HashHex> {
    node.enrichment
        .as_ref()
        .filter(|e| e.status == EnrichmentStatus::Enriched)
        .map(|e| content_fingerprint("summary", "", Some(&e.summary), None))
}

// The digest also covers children the caller may not see. A rare edge, left
// as it is: card e55382ea-104c-4940-b5aa-5fce40d3832c.
async fn containers_at(
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    at: SnapshotPredicate,
) -> Result<Containers, ExtractReadyError> {
    let scope = Scope::Artifact(artifact.clone());
    let mut live = BTreeMap::new();
    let mut summaries: BTreeMap<NodeId, Option<HashHex>> = BTreeMap::new();
    let mut containers = BTreeSet::new();
    let mut nodes = store.nodes(NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(node) = nodes.try_next().await? {
        // A pinned read never sees another session's in-flight edit.
        if node.version.snapshot_start.is_working() {
            continue;
        }
        if policy.classify(&node.core)? == Eligibility::Summarizable {
            summaries.insert(node.core.id.clone(), summary_hash(&node));
        }
        if policy.is_container(&node.core)? {
            containers.insert(node.core.id.clone());
        }
        live.insert(node.core.id, node.core.kind);
    }
    drop(nodes);

    let mut children: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
    let mut contains = store.edges(EdgeQuery {
        scope: Some(scope),
        kinds: vec![SmolStr::from("contains")],
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(edge) = contains.try_next().await? {
        if containers.contains(&edge.from) && summaries.contains_key(&edge.to) {
            children.entry(edge.from).or_default().insert(edge.to);
        }
    }
    drop(contains);

    let hex = |h: &Option<HashHex>| h.as_ref().map_or("-", HashHex::as_str).to_owned();
    let grounding = containers
        .into_iter()
        .map(|container| {
            let mut text = hex(summaries.get(&container).unwrap_or(&None));
            for child in children.get(&container).into_iter().flatten() {
                text.push('\n');
                text.push_str(child.as_str());
                text.push('\t');
                text.push_str(&hex(&summaries[child]));
            }
            let digest = content_fingerprint(CONTAINER_EXTRACT_DONE_KIND, "", Some(&text), None);
            (container, digest)
        })
        .collect();
    Ok(Containers { live, grounding })
}

/// Every container marker, by the container id it names.
async fn container_marks(
    store: &dyn Storage,
) -> Result<BTreeMap<NodeId, ContainerMark>, ExtractReadyError> {
    let mut out = BTreeMap::new();
    let mut markers = store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from(CONTAINER_EXTRACT_DONE_KIND)],
        ..Default::default()
    });
    while let Some(node) = markers.try_next().await? {
        out.insert(node.core.id.clone(), parse_mark(&node)?);
    }
    Ok(out)
}

fn parse_mark(node: &Node) -> Result<ContainerMark, ExtractReadyError> {
    node.core
        .content
        .as_deref()
        .and_then(|c| serde_json::from_str(c).ok())
        .ok_or_else(|| ExtractReadyError::CorruptMarker {
            id: node.core.id.to_string(),
            expected: CONTAINER_EXTRACT_DONE_KIND,
            found: format!("unreadable content {:?}", node.core.content),
        })
}

/// The containers of `artifact` owed a concept-extract agent, AS OF `at`.
///
/// A container is what [`EligibilityPolicy::is_container`] says: a file, a
/// grouping above files, or a kind the declared unit rules class
/// `container` — never a unit, however much it holds. A container is owed an
/// extract until a marker records the grounding it holds now. Nothing is
/// ready until every summary in the artifact is in place.
///
/// # Errors
/// [`ExtractReadyError::Enrich`] if the summary frontier cannot be computed;
/// [`ExtractReadyError::Eligibility`] for a kind the rules do not class;
/// [`ExtractReadyError::CorruptMarker`] for an unreadable marker; a storage
/// failure.
pub async fn extract_containers(
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    at: SnapshotPredicate,
) -> Result<ContainerFrontier, ExtractReadyError> {
    visible_containers(store, policy, artifact, at, &|_| true).await
}

/// [`extract_containers`] over the containers whose kind `visible` admits. A
/// container it refuses is neither offered nor counted, and neither are the
/// pairs its extract cut. Visible unfinished work holds the feed back even
/// before it is ready, unless quarantine prevents dispatch at this pin.
async fn visible_containers(
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    at: SnapshotPredicate,
    visible: &(dyn Fn(&str) -> bool + Sync),
) -> Result<ContainerFrontier, ExtractReadyError> {
    let scope = Scope::Artifact(artifact.clone());
    let adapter = EnrichAdapter(store);
    let owed = enrichment_ready_snapshot(&adapter, policy, &scope, at).await?;
    let remaining = owed
        .unsatisfied
        .iter()
        .filter(|id| {
            owed.node_cores
                .get(*id)
                .is_some_and(|core| visible(core.kind.as_str()))
        })
        .count() as u64;
    let found = containers_at(store, policy, artifact, at).await?;
    let marks = container_marks(store).await?;

    let mut frontier = ContainerFrontier {
        summary_frontier_remaining: remaining,
        ..ContainerFrontier::default()
    };
    for (container, grounding) in found.grounding {
        if !found.live.get(&container).is_some_and(|kind| visible(kind)) {
            continue;
        }
        frontier.containers += 1;
        match marks.get(&container_extract_marker_id(&container)) {
            Some(mark) if mark.grounding == grounding.as_str() => {
                frontier.done += 1;
                frontier.pairs_cut += mark.pairs_cut;
                continue;
            }
            Some(_) => frontier.changed += 1,
            None => {}
        }
        if remaining == 0 {
            frontier.ready.push(container);
        }
    }
    Ok(frontier)
}

/// Why the extract feed handed out no work.
#[derive(Debug, Error)]
pub enum ExtractFeedError<E> {
    /// The analogy policy, the declared embedder or the embed threshold for
    /// its model is missing, so the submit of an extract would be refused.
    #[error(transparent)]
    Declaration(#[from] ConceptSubmitError<E>),
    /// The containers owed an extract could not be read.
    #[error(transparent)]
    Extract(#[from] ExtractReadyError),
}

/// The extract feed: the containers of `artifact` owed an extract agent, AS
/// OF `at`, once the prefilter's declaration reads back. Only a container
/// whose kind `visible` admits is offered or counted, and only summaries owed
/// on kinds it admits hold the feed back: the caller is never handed an item
/// it may not read, nor held behind one.
///
/// Every concept an extract agent submits is compared against the corpus
/// with the host's embedder, under the threshold the analogy policy declares
/// for that embedder's model, and the submit refuses without them. So the
/// feed asks the submit's own question first: no agent spends tokens on an
/// extract whose result would be refused. A judge's threshold is read when
/// its verdict comes in, since only then is the judging model known.
///
/// # Errors
/// [`ExtractFeedError::Declaration`] when the policy row is absent,
/// unparsable or unreadable, the host cannot embed, or the policy holds no
/// thresholds for the embedder's model; [`ExtractFeedError::Extract`] as
/// [`extract_containers`].
pub async fn extract_feed<H: ConceptHost>(
    host: &H,
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    at: SnapshotPredicate,
    visible: &(dyn Fn(&str) -> bool + Sync),
) -> Result<ContainerFrontier, ExtractFeedError<H::Error>> {
    prefilter_declaration(host).await?;
    Ok(visible_containers(store, policy, artifact, at, visible).await?)
}

/// One container and the grounding it holds at a pin — what an extract of it
/// read, and what its marker is held to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerGrounding {
    container: NodeId,
    digest: HashHex,
}

impl ContainerGrounding {
    /// The container.
    #[must_use]
    pub fn container(&self) -> &NodeId {
        &self.container
    }
}

/// Reads `container`'s grounding AS OF `at`, refusing a node that is not a
/// live container of `artifact` — before any extract result is written. A
/// node whose kind `visible` refuses is refused as one not live, so a caller
/// never tells a hidden node from a missing one.
///
/// # Errors
/// [`ExtractReadyError::NotInArtifact`] when `container` is not live in
/// `artifact` at `at`, or its kind is not visible;
/// [`ExtractReadyError::NotAContainer`] when it is live and not a container;
/// a kind the rules do not class; a storage failure.
pub async fn container_grounding(
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    container: &NodeId,
    at: SnapshotPredicate,
    visible: &(dyn Fn(&str) -> bool + Sync),
) -> Result<ContainerGrounding, ExtractReadyError> {
    let found = containers_at(store, policy, artifact, at).await?;
    let seen = found
        .live
        .get(container)
        .filter(|kind| visible(kind.as_str()));
    match (seen, found.grounding.get(container)) {
        (Some(_), Some(digest)) => Ok(ContainerGrounding {
            container: container.clone(),
            digest: digest.clone(),
        }),
        (Some(kind), None) => Err(ExtractReadyError::NotAContainer {
            node_id: container.clone(),
            kind: kind.clone(),
        }),
        (None, _) => Err(ExtractReadyError::NotInArtifact {
            node_id: container.clone(),
            artifact: artifact.clone(),
        }),
    }
}

/// Marks a container extracted from `grounding`, so [`extract_containers`]
/// stops offering it until that grounding changes. `pairs_cut` is what the
/// prefilter budget left unqueued for this extract, kept so the feed can
/// report it. Returns `true` when this call found no marker for that
/// grounding.
///
/// # Errors
/// [`ExtractReadyError::CorruptMarker`] when a wrong-kind or unreadable node
/// holds the marker id; a storage failure.
pub async fn mark_container_extracted(
    store: &dyn Storage,
    grounding: &ContainerGrounding,
    pairs_cut: u64,
) -> Result<bool, ExtractReadyError> {
    let container = &grounding.container;
    let marker_id = container_extract_marker_id(container);
    let prior = container_marker(store, &marker_id).await?;
    let newly = prior
        .as_ref()
        .is_none_or(|m| m.grounding != grounding.digest.as_str());
    let mark = ContainerMark {
        grounding: grounding.digest.as_str().to_owned(),
        pairs_cut,
    };
    let content = serde_json::to_string(&mark).expect("a marker serializes");
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: marker_id.clone(),
                    scope: Scope::Corpus,
                    kind: SmolStr::from(CONTAINER_EXTRACT_DONE_KIND),
                    name: SmolStr::from(container.as_str()),
                    locator: None,
                    content: Some(content),
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(CONCEPT_VERSION),
                enrichment: None,
                position: None,
            }],
            edges: Vec::new(),
        })
        .await?;
    if container_marker(store, &marker_id).await?.as_ref() != Some(&mark) {
        return Err(ExtractReadyError::CorruptMarker {
            id: marker_id.to_string(),
            expected: CONTAINER_EXTRACT_DONE_KIND,
            found: "<not the marker just written>".to_string(),
        });
    }
    Ok(newly)
}

/// The container marker at `id`, if any; a wrong-kind occupant or an
/// unreadable one is corruption, never "done".
async fn container_marker(
    store: &dyn Storage,
    id: &NodeId,
) -> Result<Option<ContainerMark>, ExtractReadyError> {
    match store.get_node(&Scope::Corpus, id).await {
        Ok(node) if node.core.kind == CONTAINER_EXTRACT_DONE_KIND => parse_mark(&node).map(Some),
        Ok(node) => Err(ExtractReadyError::CorruptMarker {
            id: node.core.id.to_string(),
            expected: CONTAINER_EXTRACT_DONE_KIND,
            found: node.core.kind.to_string(),
        }),
        Err(StorageError::NodeNotFound { .. }) => Ok(None),
        Err(e) => Err(ExtractReadyError::Storage(e)),
    }
}

/// One artifact's extract-phase readiness, as reported by [`extract_ready`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractReadyStatus {
    /// `true` iff the artifact is ready to run the concept extract phase NOW:
    /// its summary frontier is empty AND it is not already marked done.
    pub ready: bool,
    /// Number of unfinished nodes that still hold the extract phase at this pin.
    pub summary_frontier_remaining: u64,
    /// `true` iff an extract-done marker already exists for the artifact — the
    /// durable "extraction complete" record a restart re-reads.
    pub already_marked: bool,
}

/// The outcome of [`mark_extract_done`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkExtractDoneOutcome {
    /// The marker node's corpus id.
    pub marker_id: NodeId,
    /// `true` if this call minted the marker, `false` if it already existed
    /// (an idempotent re-mark — the write is an in-place upsert either way).
    pub newly_marked: bool,
}

/// Adapts `&dyn Storage` to [`hylla_enrich::EnrichmentStore`] so the
/// enrichment frontier logic runs against this crate's storage port without
/// coupling to the full `Storage` surface (mirrors `hylla-mcp`'s own adapter;
/// `dyn Storage` cannot itself carry the port's associated `Error`).
struct EnrichAdapter<'a>(&'a dyn Storage);

#[async_trait]
impl EnrichmentStore for EnrichAdapter<'_> {
    type Error = StorageError;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.0.get_node(scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.nodes(q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.edges(q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.0.apply(cs).await
    }
}

/// Whether `artifact`'s extract-done marker already exists. A `NodeNotFound`
/// is the normal "not yet marked" answer (mapped to `false`), never an error.
///
/// C4 (SOL MINOR): a node found at the deterministic marker id is a real marker
/// ONLY if its `kind` is [`EXTRACT_DONE_KIND`]. A node of any OTHER kind squatting
/// that id (a drift/foreign write) is NOT completion — treating it as "done" would
/// silently suppress the artifact's extraction. The kind is verified here and a
/// mismatch is a fail-loud [`ExtractReadyError::CorruptMarker`], never a silent
/// `true`.
async fn marker_exists(
    store: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<bool, ExtractReadyError> {
    match store
        .get_node(&Scope::Corpus, &extract_done_marker_id(artifact))
        .await
    {
        Ok(node) if node.core.kind == EXTRACT_DONE_KIND => Ok(true),
        Ok(node) => Err(ExtractReadyError::CorruptMarker {
            id: node.core.id.to_string(),
            expected: EXTRACT_DONE_KIND,
            found: node.core.kind.to_string(),
        }),
        Err(StorageError::NodeNotFound { .. }) => Ok(false),
        Err(e) => Err(ExtractReadyError::Storage(e)),
    }
}

/// Reports whether `artifact` is ready for the concept extract phase AS OF `at`:
/// no unfinished node can still receive a summary at the pin, and the artifact
/// carries no extract-done marker.
///
/// An artifact with zero eligible nodes has a vacuously-empty frontier — it
/// reports ready (an extract pass over it simply finds no concepts, then marks
/// done), which is the fail-safe direction (never a stuck queue).
///
/// `policy` is the declared eligibility the summary frontier was built under,
/// so "every eligible node is summarized" means the same thing here as there.
///
/// # Errors
/// [`ExtractReadyError::Storage`] on a marker-lookup failure;
/// [`ExtractReadyError::Enrich`] if the frontier computation fails, including
/// a node kind the declaration does not class.
pub async fn extract_ready(
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    at: SnapshotPredicate,
) -> Result<ExtractReadyStatus, ExtractReadyError> {
    let already_marked = marker_exists(store, artifact).await?;

    let adapter = EnrichAdapter(store);
    let scope = Scope::Artifact(artifact.clone());
    let snapshot = enrichment_ready_snapshot(&adapter, policy, &scope, at).await?;
    let summary_frontier_remaining = snapshot.unsatisfied.len() as u64;

    Ok(ExtractReadyStatus {
        ready: summary_frontier_remaining == 0 && !already_marked,
        summary_frontier_remaining,
        already_marked,
    })
}

/// Writes `artifact`'s durable extract-done marker through a plain `apply()`
/// [`ChangeSet`] — the close-the-loop primitive an extract agent calls once it
/// has processed the artifact, so [`extract_ready`] stops re-emitting it (and a
/// restarted process re-emits ONLY still-unmarked artifacts).
///
/// Idempotent: the marker is written at the fixed committed [`CONCEPT_VERSION`]
/// band under a deterministic id, so a re-mark is a byte-identical in-place
/// upsert, never a forward-only rejection or a duplicate history row (the same
/// BC1 committed-band contract every concept node uses — never a working-looking
/// band a GDD/reconcile sweep would treat as residue).
///
/// `newly_marked` reflects the marker's ABSENCE at the pre-write check: `true`
/// means no marker existed when this call looked, `false` means one already did.
/// C3 (SOL MINOR) honesty caveat: `apply` exposes no insert-vs-update signal for
/// an equal-band idempotent upsert, so under a CONCURRENT first-mark race both
/// callers can observe absence and both report `newly_marked=true`. This flag is
/// therefore ADVISORY under concurrency — the marker's idempotency means
/// suppression stays correct regardless of which flag each caller sees; only the
/// informational count races. After the write a post-apply re-read CONFIRMS the
/// marker is durably present (fail-loud on a silently-lost write), so a `false`
/// from a corrupt-kind occupant surfaces as [`ExtractReadyError::CorruptMarker`]
/// rather than a spurious success.
///
/// # Errors
/// [`ExtractReadyError::Storage`] on the marker read or write;
/// [`ExtractReadyError::CorruptMarker`] if a wrong-kind node squats the marker id.
pub async fn mark_extract_done(
    store: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<MarkExtractDoneOutcome, ExtractReadyError> {
    let marker_id = extract_done_marker_id(artifact);
    let newly_marked = !marker_exists(store, artifact).await?;

    let marker = Node {
        core: NodeCore {
            id: marker_id.clone(),
            scope: Scope::Corpus,
            kind: SmolStr::from(EXTRACT_DONE_KIND),
            name: SmolStr::from(artifact.to_string()),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(CONCEPT_VERSION),
        enrichment: None,
        position: None,
    };
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![marker],
            edges: Vec::new(),
        })
        .await?;

    // C3 (SOL MINOR) post-apply re-read: a successful `apply` MUST leave the
    // marker durably present. A `false` here would mean the write was silently
    // lost or a wrong-kind node squats the id — either way fail loud rather than
    // report a bogus success (the re-read also re-runs the C4 kind check).
    if !marker_exists(store, artifact).await? {
        return Err(ExtractReadyError::CorruptMarker {
            id: marker_id.to_string(),
            expected: EXTRACT_DONE_KIND,
            found: "<absent after write>".to_string(),
        });
    }

    Ok(MarkExtractDoneOutcome {
        marker_id,
        newly_marked,
    })
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::num::NonZeroUsize;
    use std::sync::Mutex;

    use hylla_enrich::DeclaredEligibilityPolicy;
    use hylla_llm::{BatchLimits, CL100K_BASE, FallbackPolicy, GuardConfig, TokenCounter};
    use hylla_model::{ConfidenceTier, EdgeFamily, Enrichment, Snapshot, UnitClass, UnitRules};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analogy::AnalogyError;
    use crate::handlers::submit_sequence::PrefilterEmbedding;
    use crate::handlers::verdict::AnalogyQueueError;
    use crate::policy::{
        AnalogyPolicyError, CONCEPT_ANALOGY_POLICY_KEY, SettingRows, undeclared_policy_message,
    };

    fn eligibility() -> DeclaredEligibilityPolicy {
        let rules =
            UnitRules::new("fixture", [("function".to_string(), UnitClass::Unit)]).expect("rules");
        DeclaredEligibilityPolicy::new([rules], |_| Some("fixture")).expect("one language")
    }

    fn pin() -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(1).expect("snapshot"))
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            enrichment: Some(Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 1,
                status: EnrichmentStatus::Enriched,
                summary: "a grounded summary".to_string(),
            }),
            position: None,
        }
    }

    /// One summarized file holding one summarized function: the file is owed
    /// an extract.
    async fn one_ready_file(artifact: &ArtifactRef) -> SqliteStorage {
        file_with_child(artifact, FileSummary::Current, true, false).await
    }

    enum FileSummary {
        Current,
        Missing,
        DueForReview,
    }

    async fn file_with_child(
        artifact: &ArtifactRef,
        file_summary: FileSummary,
        child_summarized: bool,
        cycle: bool,
    ) -> SqliteStorage {
        let store = SqliteStorage::open_in_memory().await.expect("open");
        store.ensure_schema().await.expect("schema");
        let mut file = node(artifact, "f.rs", "file.Source");
        let mut function = node(artifact, "f.rs/f", "code.function");
        match file_summary {
            FileSummary::Current => {}
            FileSummary::Missing => file.enrichment = None,
            FileSummary::DueForReview => {
                file.enrichment
                    .as_mut()
                    .expect("carried summary")
                    .review_due = true;
            }
        }
        if !child_summarized {
            function.enrichment = None;
        }
        let contains = Edge {
            from: file.core.id.clone(),
            to: function.core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
        };
        let mut edges = vec![contains];
        if cycle {
            edges.push(Edge {
                from: function.core.id.clone(),
                to: file.core.id.clone(),
                ..edges[0].clone()
            });
        }
        store
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![file, function],
                edges,
            })
            .await
            .expect("seed");
        store
    }

    async fn corpus_nodes(store: &SqliteStorage) -> Vec<Node> {
        store
            .nodes(NodeQuery {
                scope: Some(Scope::Corpus),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("corpus nodes")
    }

    /// The embedder's model the fake host declares.
    const EMBED_MODEL: &str = "the-embedder";

    /// An embedder the feed must never call: it names its model and refuses
    /// every input.
    struct NamedEmbedder;

    #[async_trait]
    impl hylla_llm::Embedder for NamedEmbedder {
        async fn embed(&self, _inputs: &[&str]) -> Result<Vec<Vec<f32>>, hylla_llm::LlmError> {
            Err(hylla_llm::LlmError::Transport(
                "the extract feed never embeds".into(),
            ))
        }

        fn model_id(&self) -> &str {
            EMBED_MODEL
        }
    }

    /// A concept host whose settings rows are held in memory, every key read
    /// recorded, and whose declared embedder is [`NamedEmbedder`].
    struct FakeHost {
        policy: Option<serde_json::Value>,
        read: Mutex<Vec<String>>,
        eligibility: DeclaredEligibilityPolicy,
    }

    impl FakeHost {
        fn new(policy: Option<serde_json::Value>) -> Self {
            Self {
                policy,
                read: Mutex::new(Vec::new()),
                eligibility: eligibility(),
            }
        }
    }

    #[async_trait]
    impl SettingRows for FakeHost {
        type Error = Infallible;

        async fn setting_value(&self, key: &str) -> Result<Option<serde_json::Value>, Infallible> {
            self.read.lock().expect("lock").push(key.to_owned());
            Ok((key == CONCEPT_ANALOGY_POLICY_KEY)
                .then(|| self.policy.clone())
                .flatten())
        }
    }

    impl ConceptHost for FakeHost {
        fn eligibility(&self) -> Result<&dyn EligibilityPolicy, Infallible> {
            Ok(&self.eligibility)
        }

        async fn prefilter_embedding(&self) -> Result<PrefilterEmbedding<'_>, Infallible> {
            Ok(PrefilterEmbedding {
                embedder: &NamedEmbedder,
                model: EMBED_MODEL,
                guard: GuardConfig {
                    max_input_tokens: 8_192,
                    margin: 0,
                    batch: BatchLimits {
                        max_batch_tokens: NonZeroUsize::new(8_192).expect("non-zero"),
                        max_batch_items: None,
                        max_batch_bytes: None,
                    },
                },
                counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
                fallback: FallbackPolicy::Reject,
            })
        }
    }

    /// What one feed case must end in.
    enum Expect {
        /// The refusal for an absent policy, in its shared text.
        Undeclared,
        /// The refusal for a row that is not a policy.
        Corrupt,
        /// The refusal the submit gives for the embedder's model having no
        /// thresholds, in the submit's own text.
        NoThreshold,
        /// The ready file is handed out.
        Ready,
    }

    /// The feed refuses whatever the submit of an extract would refuse for
    /// its declaration, before any work is handed out, in the submit's words;
    /// with the embedder's model's thresholds declared it hands out the
    /// ready file.
    #[tokio::test]
    async fn the_feed_refuses_what_the_submit_would_refuse() {
        let thresholds = serde_json::json!({"embed": 0.5, "judge": 0.5});
        let cases = [
            ("no row", None, Expect::Undeclared),
            (
                "a row that does not parse",
                Some(serde_json::json!({"budget": 4})),
                Expect::Corrupt,
            ),
            (
                "a row with thresholds for another model only",
                Some(serde_json::json!({
                    "thresholds": {"another-model": thresholds.clone()},
                    "budget": 4,
                })),
                Expect::NoThreshold,
            ),
            (
                "a row with the embedder's model's thresholds",
                Some(serde_json::json!({
                    "thresholds": {EMBED_MODEL: thresholds.clone()},
                    "budget": 4,
                })),
                Expect::Ready,
            ),
        ];

        for (case, policy, expect) in cases {
            let artifact = ArtifactRef::new("github.com/me/feed", "main").expect("artifact");
            let store = one_ready_file(&artifact).await;
            let host = FakeHost::new(policy);

            let got =
                extract_feed(&host, &store, &eligibility(), &artifact, pin(), &|_| true).await;

            assert_eq!(
                *host.read.lock().expect("lock"),
                vec![CONCEPT_ANALOGY_POLICY_KEY.to_owned()],
                "{case}: the feed reads the policy row once"
            );
            assert!(
                corpus_nodes(&store).await.is_empty(),
                "{case}: the feed writes nothing"
            );
            let err = match (expect, got) {
                (Expect::Ready, Ok(frontier)) => {
                    assert_eq!(
                        frontier.ready,
                        vec![NodeIdBuilder::new(&artifact).segment("f.rs").build()],
                        "{case}"
                    );
                    assert_eq!(frontier.summary_frontier_remaining, 0, "{case}");
                    continue;
                }
                (Expect::Ready, Err(err)) => panic!("{case}: refused: {err:?}"),
                (_, Ok(frontier)) => panic!("{case}: handed out {:?}", frontier.ready),
                (expect, Err(err)) => (expect, err),
            };
            match err {
                (
                    Expect::Undeclared,
                    err @ ExtractFeedError::Declaration(ConceptSubmitError::Policy(
                        AnalogyPolicyError::Undeclared {
                            key: CONCEPT_ANALOGY_POLICY_KEY,
                        },
                    )),
                ) => {
                    let text = err.to_string();
                    assert_eq!(
                        text,
                        undeclared_policy_message(CONCEPT_ANALOGY_POLICY_KEY),
                        "{case}"
                    );
                    assert!(text.contains("`concepts.analogy_policy`"), "{case}: {text}");
                    assert!(
                        text.contains("Settings > Models > Concept link thresholds"),
                        "{case}: {text}"
                    );
                }
                (
                    Expect::Corrupt,
                    ExtractFeedError::Declaration(ConceptSubmitError::Policy(
                        AnalogyPolicyError::Corrupt { .. },
                    )),
                ) => {}
                (
                    Expect::NoThreshold,
                    err @ ExtractFeedError::Declaration(ConceptSubmitError::Queue(
                        AnalogyQueueError::Prefilter(AnalogyError::Config(
                            hylla_config::ConfigError::MissingModelThresholds(_),
                        )),
                    )),
                ) => assert_eq!(
                    err.to_string(),
                    hylla_config::ConfigError::MissingModelThresholds(EMBED_MODEL.to_owned())
                        .to_string(),
                    "{case}"
                ),
                (_, err) => panic!("{case}: wrong refusal: {err:?}"),
            }
        }
    }

    /// A container whose kind the caller may not see is neither offered nor
    /// counted; a visible one is both.
    #[tokio::test]
    async fn the_feed_offers_and_counts_only_kinds_the_caller_sees() {
        let artifact = ArtifactRef::new("github.com/me/feed", "main").expect("artifact");
        let file = NodeIdBuilder::new(&artifact).segment("f.rs").build();
        for (case, hidden, offered) in [
            ("another kind is hidden", "code.Other", vec![file]),
            ("the file's kind is hidden", "file.Source", Vec::new()),
        ] {
            let store = one_ready_file(&artifact).await;
            let host = FakeHost::new(Some(serde_json::json!({
                "thresholds": {EMBED_MODEL: {"embed": 0.5, "judge": 0.5}},
                "budget": 4,
            })));
            let frontier = extract_feed(&host, &store, &eligibility(), &artifact, pin(), &|kind| {
                kind != hidden
            })
            .await
            .expect(case);
            assert_eq!(frontier.containers, offered.len() as u64, "{case}");
            assert_eq!(frontier.ready, offered, "{case}");
        }
    }

    #[tokio::test]
    async fn a_dangling_dependency_does_not_hold_extracts_forever() {
        let artifact = ArtifactRef::new("github.com/me/feed", "main").expect("artifact");
        let store = file_with_child(&artifact, FileSummary::Missing, false, false).await;
        let id = |name: &str| NodeIdBuilder::new(&artifact).segment(name).build();
        let edge = Edge {
            from: id("f.rs/f"),
            to: id("missing"),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
        };
        store
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![edge],
            })
            .await
            .expect("seed dangling dependency");
        let host = FakeHost::new(Some(serde_json::json!({
            "thresholds": {EMBED_MODEL: {"embed": 0.5, "judge": 0.5}},
            "budget": 4,
        })));
        let frontier = extract_feed(&host, &store, &eligibility(), &artifact, pin(), &|_| true)
            .await
            .expect("feed");
        assert_eq!(frontier.summary_frontier_remaining, 0);
        assert_eq!(frontier.ready, vec![id("f.rs")]);
    }

    #[tokio::test]
    async fn artifact_status_counts_owed_nodes_not_ready_units() {
        let artifact = ArtifactRef::new("github.com/me/feed", "main").expect("artifact");
        let store = file_with_child(&artifact, FileSummary::Missing, false, false).await;
        let status = extract_ready(&store, &eligibility(), &artifact, pin())
            .await
            .expect("artifact status");
        assert_eq!(status.summary_frontier_remaining, 2);
        assert!(!status.ready);
    }

    #[tokio::test]
    async fn visible_file_debt_holds_the_scoped_feed() {
        let artifact = ArtifactRef::new("github.com/me/feed", "main").expect("artifact");
        let host = FakeHost::new(Some(serde_json::json!({
            "thresholds": {EMBED_MODEL: {"embed": 0.5, "judge": 0.5}},
            "budget": 4,
        })));
        for (case, summary, child_summarized, cycle) in [
            (
                "cycle with a summarized hidden member",
                FileSummary::Missing,
                true,
                true,
            ),
            (
                "visible file waiting on a hidden child",
                FileSummary::Missing,
                false,
                false,
            ),
            (
                "carried file summary awaiting review",
                FileSummary::DueForReview,
                false,
                false,
            ),
        ] {
            let store = file_with_child(&artifact, summary, child_summarized, cycle).await;
            let frontier = extract_feed(&host, &store, &eligibility(), &artifact, pin(), &|kind| {
                kind != "code.function"
            })
            .await
            .expect(case);
            assert_eq!(frontier.summary_frontier_remaining, 1, "{case}");
            assert!(frontier.ready.is_empty(), "{case}");
        }
    }

    /// A summary the caller may not see neither holds the feed back nor shows
    /// in its count; one it may see still does both.
    #[tokio::test]
    async fn only_a_visible_owed_summary_holds_the_feed_back() {
        let artifact = ArtifactRef::new("github.com/me/feed", "main").expect("artifact");
        let file = NodeIdBuilder::new(&artifact).segment("f.rs").build();
        for (case, hidden, owed, offered) in [
            (
                "the owed summary's kind is hidden",
                "code.function",
                0,
                vec![file.clone()],
            ),
            (
                "the owed summary's kind is visible",
                "code.Other",
                1,
                Vec::new(),
            ),
        ] {
            let store = one_ready_file(&artifact).await;
            let mut unsummarized = node(&artifact, "f.rs/g", "code.function");
            unsummarized.enrichment = None;
            let contains = Edge {
                from: file.clone(),
                to: unsummarized.core.id.clone(),
                edge_family: EdgeFamily::Contains,
                relation_kind: None,
                scope: Scope::Artifact(artifact.clone()),
                algo_provenance: "structural-ingest@v1".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            };
            store
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: vec![unsummarized],
                    edges: vec![contains],
                })
                .await
                .expect("seed the owed summary");
            let host = FakeHost::new(Some(serde_json::json!({
                "thresholds": {EMBED_MODEL: {"embed": 0.5, "judge": 0.5}},
                "budget": 4,
            })));
            let frontier = extract_feed(&host, &store, &eligibility(), &artifact, pin(), &|kind| {
                kind != hidden
            })
            .await
            .expect(case);
            assert_eq!(frontier.summary_frontier_remaining, owed, "{case}");
            assert_eq!(frontier.ready, offered, "{case}");
        }
    }
}
