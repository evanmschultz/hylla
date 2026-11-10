//! `hylla_enrichment_context` — the store-backed read that pulls a node plus
//! its EXACT containment children (never a full-artifact scan) and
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
//! implements it. `hylla_storage_sqlite::SqliteStorage` satisfies this port's
//! shape with its inherent `get_node`/`nodes`/`edges`/`apply` methods
//! (matching signatures — see that crate's module doc), which is how this
//! unit's fast integration tests exercise a REAL store.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ChangeSet, Edge, EdgeFamily, EdgeQuery, Enrichment, EnrichmentStatus, HashHex,
    Node, NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use smol_str::SmolStr;
use thiserror::Error;

use crate::gate::GateError;
use crate::plan::PlanError;
use crate::policy::{Eligibility, EligibilityError, EligibilityPolicy, IneligibleReason};

/// The minimal store port every `hylla-enrich::handlers` function needs:
/// read one node, cursor-drain nodes/edges (SPEC §1.1.22 NO SILENT CAPS —
/// these mirror `hylla_storage::Storage`'s own unbounded stream shape), and
/// the sole atomic write primitive.
///
/// `Error` is an associated type (not a shared enum) so a concrete adapter's
/// own typed error (e.g. `hylla_storage_sqlite::SqliteError`) flows through
/// unwrapped rather than this crate inventing a duplicate error hierarchy the
/// port would otherwise have to know about.
#[async_trait]
pub trait EnrichmentStore: Send + Sync {
    /// The adapter's own typed error.
    type Error: std::error::Error + Send + Sync + 'static;

    /// The declared kind boundary for dependency grounding; None is unrestricted.
    fn dependency_kinds(
        &self,
    ) -> Option<(
        Option<std::collections::BTreeSet<String>>,
        std::collections::BTreeSet<String>,
    )> {
        None
    }

    /// Reads one node by id within `scope` at HEAD.
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error>;

    /// Exact committed point reads must be supplied by the real adapter.
    fn get_node_at<'a>(
        &'a self,
        scope: &'a Scope,
        id: &'a NodeId,
        at: Snapshot,
    ) -> Option<BoxFuture<'a, Result<Node, Self::Error>>> {
        let _ = (scope, id, at);
        None
    }

    /// Distinguishes absence from transport or storage failure without text matching.
    fn node_missing(_error: &Self::Error) -> bool {
        false
    }

    /// Streams every node matching `q`, cursor-drained — the default,
    /// unbounded read shape.
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>>;

    /// Streams every edge matching `q`, cursor-drained.
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>>;

    /// Pending accepted prose cannot satisfy fresh summary grounding.
    async fn summary_replacement_due(
        &self,
        scope: &Scope,
        id: &NodeId,
        version: hylla_model::Snapshot,
        at: hylla_model::Snapshot,
    ) -> Result<bool, Self::Error>;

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
    /// The adapter cannot provide exact graph-local evidence.
    #[error("enrichment adapter requires committed point reads")]
    PointReadUnsupported,
    /// Grounding requires one graph instant, not a range of generations.
    #[error("enrichment requires an exact snapshot pin")]
    ExactSnapshotRequired,
    /// Accepted predecessor prose is visible but cannot supply fresh grounding.
    #[error("summary replacement is pending for `{id}`; refresh grounding after publication")]
    SummaryReplacementPending { id: NodeId },
    /// Eligible dependency grounding must contain accepted prose.
    #[error("dependency `{id}` has no accepted summary")]
    DependencySummaryMissing { id: NodeId },
    /// The underlying store adapter failed.
    #[error("store error: {0}")]
    Store(E),
    /// The containment-completeness gate rejected a submission.
    #[error(transparent)]
    Gate(#[from] GateError),
    /// Building the dep-leveled plan failed.
    #[error(transparent)]
    Plan(#[from] PlanError),
    /// The accepted summary produced no vector, so nothing was written. A
    /// summary is always embedded; there is no continue-without.
    #[error(transparent)]
    SummaryEmbed(#[from] crate::summary_embed::SummaryEmbedError),
    /// A node's kind has no declared class, so whether to summarize it cannot
    /// be decided — refused, never defaulted.
    #[error(transparent)]
    Eligibility(#[from] EligibilityError),
    /// A pinned point read found no committed row in this scope and branch.
    /// Missing evidence cannot become an empty grounding success.
    #[error("node `{id}` not found at the pinned snapshot")]
    NotFound {
        /// The id that resolved to nothing at the pin.
        id: NodeId,
    },
    /// The TARGET node itself is not a valid enrichment target (DL-124) —
    /// distinct from [`HandlerError::Gate`], which is about the target's
    /// CHILDREN. Fail-loud on the write path for every ineligible reason (a
    /// summary on a bookkeeping/stub/substrate row is ungroundable noise); on
    /// the read path only the exact-kind `Bookkeeping` target refuses, since
    /// every other ineligible kind still has an informative context view.
    #[error("node `{id}` is not a valid enrichment target: {reason}")]
    TargetIneligible {
        /// The rejected target.
        id: NodeId,
        /// Its stable typed reason (see [`IneligibleReason::tag`]).
        reason: IneligibleReason,
    },
    /// Completing the next enrichment review pass would overflow this target's
    /// monotonic `u32` counter. Refuse before constructing a write so callers
    /// never observe a wrapped pass number.
    #[error("node `{id}` review pass would overflow")]
    ReviewPassOverflow {
        /// The target whose prior pass was `u32::MAX`.
        id: NodeId,
    },
}

/// Whether `edge` is a structural containment edge — the sole
/// [`EdgeFamily::Contains`] family (§4.1:672). Family-typed, so no string
/// match: a `depends_on` verb can never be mistaken for containment.
pub(crate) fn is_containment_edge(edge: &Edge) -> bool {
    edge.edge_family == EdgeFamily::Contains
}

/// Whether `edge` makes `to` a dependency of `from` — the second edge class
/// the ready frontier gates on: `from` cannot enrich until `to` is satisfied.
/// Delegates to [`Edge::is_dependency_ordering`] so the frontier and ingest's
/// summary carry-over read ONE definition of a dependency.
pub(crate) fn is_dependency_edge(edge: &Edge) -> bool {
    edge.is_dependency_ordering()
}

/// Reads the EXACT containment children of `parent` at HEAD — one filtered
/// edge stream keyed on `from = parent`, never a full-scope node scan (the
/// O(n) gate-read defect this rebuild fixes by construction). The write path
/// ([`crate::submit_summaries`]) gates on HEAD; the snapshot-bounded read path
/// ([`enrichment_context`]) uses [`containment_children_bounded`] instead.
pub async fn containment_children<S: EnrichmentStore>(
    store: &S,
    scope: &Scope,
    parent: &NodeId,
) -> Result<Vec<NodeId>, HandlerError<S::Error>> {
    containment_children_bounded(store, scope, parent, None).await
}

/// The snapshot-aware core of [`containment_children`]: `at = None` reads HEAD
/// (the write-path gate), `at = Some(pred)` bounds the edge stream to the pin
/// so a containment edge minted at a LATER band is invisible under a bounded
/// read (pin-N-cannot-see-N+1 applies to edges as well as nodes).
pub async fn containment_children_bounded<S: EnrichmentStore>(
    store: &S,
    scope: &Scope,
    parent: &NodeId,
    at: Option<SnapshotPredicate>,
) -> Result<Vec<NodeId>, HandlerError<S::Error>> {
    let mut stream = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        from: Some(parent.clone()),
        snapshot: at,
        ..Default::default()
    });
    let mut children = Vec::new();
    while let Some(edge) = stream.next().await {
        let edge = edge.map_err(HandlerError::Store)?;
        if is_containment_edge(&edge) {
            children.push(edge.to);
        }
    }
    Ok(children)
}

/// The two dependency classes the ready frontier gates on, read from ONE
/// `from = node` edge stream at `at`: containment children and
/// [`is_dependency_edge`] targets. Bounded by the node's out-degree exactly as
/// [`containment_children_bounded`] is — the frontier already waited on this
/// same set, so reading it costs no edge query the context path did not
/// already spend.
struct FrontierDeps {
    contains: Vec<NodeId>,
    /// Piece position of each spanned containment child — the only order in
    /// which a container's bytes reassemble.
    piece_ordinals: HashMap<NodeId, u32>,
    depends_on: Vec<NodeId>,
}

async fn frontier_deps_bounded<S: EnrichmentStore>(
    store: &S,
    scope: &Scope,
    node: &NodeId,
    at: SnapshotPredicate,
) -> Result<FrontierDeps, HandlerError<S::Error>> {
    let mut stream = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        from: Some(node.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    let mut deps = FrontierDeps {
        contains: Vec::new(),
        piece_ordinals: HashMap::new(),
        depends_on: Vec::new(),
    };
    while let Some(edge) = stream.next().await {
        let edge = edge.map_err(HandlerError::Store)?;
        if is_containment_edge(&edge) {
            if let Some(span) = edge.span {
                deps.piece_ordinals.insert(edge.to.clone(), span.ordinal);
            }
            deps.contains.push(edge.to);
        } else if is_dependency_edge(&edge) {
            deps.depends_on.push(edge.to);
        }
    }
    Ok(deps)
}

pub(super) async fn scc_readiness<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    target: &Node,
    at: Option<SnapshotPredicate>,
) -> Result<Option<hylla_storage::traits::EnrichmentSccReadiness>, HandlerError<S::Error>> {
    use hylla_storage::traits::{EnrichmentChildAnchor, EnrichmentSccNode, EnrichmentSccReadiness};
    use std::collections::{BTreeMap, BTreeSet};
    let snapshot = match at {
        Some(SnapshotPredicate::At(snapshot)) => snapshot,
        None => Snapshot::new(i64::MAX),
        _ => return Err(HandlerError::ExactSnapshotRequired),
    };
    // Reverse reachability is graph-local too: unrelated downstream subgraphs
    // need neither payload reads nor repeated searches for each direct peer.
    let mut members = BTreeSet::new();
    let mut pending = vec![target.core.id.clone()];
    while let Some(id) = pending.pop() {
        if !members.insert(id.clone()) {
            continue;
        }
        let mut incoming = store.edges(EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(id),
            snapshot: at,
            ..Default::default()
        });
        while let Some(edge) = incoming.next().await {
            let edge = edge.map_err(HandlerError::Store)?;
            if is_containment_edge(&edge) || is_dependency_edge(&edge) {
                pending.push(edge.from);
            }
        }
    }
    let ancestors = members;
    let mut members = BTreeSet::new();
    let mut ordering = BTreeMap::new();
    let mut topology = BTreeMap::new();
    let mut pending = vec![target.core.id.clone()];
    while let Some(id) = pending.pop() {
        if !members.insert(id.clone()) {
            continue;
        }
        let mut edges = store.edges(EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(id.clone()),
            snapshot: at,
            ..Default::default()
        });
        let mut exits = BTreeSet::new();
        let mut edge_anchors = BTreeSet::new();
        while let Some(edge) = edges.next().await {
            let edge = edge.map_err(HandlerError::Store)?;
            if is_containment_edge(&edge) || is_dependency_edge(&edge) {
                let family = if is_containment_edge(&edge) {
                    "contains"
                } else {
                    "depends_on"
                };
                edge_anchors.insert((
                    edge.to.clone(),
                    family.to_string(),
                    edge.relation_kind
                        .as_ref()
                        .map_or_else(String::new, ToString::to_string),
                    edge.version.version_start.value(),
                ));
                exits.insert(edge.to);
            }
        }
        pending.extend(exits.iter().filter(|id| ancestors.contains(*id)).cloned());
        topology.insert(id.clone(), edge_anchors);
        ordering.insert(id, exits);
    }
    if members.len() == 1 && !ordering[&target.core.id].contains(&target.core.id) {
        return Ok(None);
    }
    let external_ids: BTreeSet<_> = ordering
        .values()
        .flatten()
        .filter(|id| !members.contains(*id))
        .cloned()
        .collect();
    let mut member_anchors = BTreeMap::new();
    let mut external = BTreeMap::new();
    for id in members.iter().chain(external_ids.iter()) {
        let node = if *id == target.core.id {
            target.clone()
        } else if let Some(pin) = at {
            read_node_at(store, scope, id, pin).await?
        } else {
            store
                .get_node(scope, id)
                .await
                .map_err(HandlerError::Store)?
        };
        if node.version.version_start.is_working() {
            return Err(HandlerError::NotFound { id: id.clone() });
        }
        let requires_summary = matches!(policy.classify(&node.core)?, Eligibility::Summarizable);
        if external_ids.contains(id) && requires_summary {
            if !node.enrichment.as_ref().is_some_and(|e| {
                e.status == EnrichmentStatus::Enriched && !e.summary.trim().is_empty()
            }) {
                return Err(HandlerError::DependencySummaryMissing { id: id.clone() });
            }
            if store
                .summary_replacement_due(scope, id, node.version.version_start, snapshot)
                .await
                .map_err(HandlerError::Store)?
            {
                return Err(HandlerError::SummaryReplacementPending { id: id.clone() });
            }
        }
        let evidence = EnrichmentSccNode {
            kind: node.core.kind.to_string(),
            anchor: EnrichmentChildAnchor {
                expected_version_start: node.version.version_start,
                expected_content_hash: node.core.content_fingerprint(),
                expected_prior_enrichment: node.enrichment,
                requires_summary,
            },
        };
        if members.contains(id) {
            member_anchors.insert(id.clone(), evidence);
        } else {
            external.insert(id.clone(), evidence);
        }
    }
    Ok(Some(EnrichmentSccReadiness {
        members: member_anchors,
        ordering,
        topology,
        external,
    }))
}

/// A committed point read prevents dependency grounding from scanning unrelated
/// payloads. An adapter without this capability refuses rather than falling back
/// to a whole-scope stream.
pub async fn read_node_at<S: EnrichmentStore>(
    store: &S,
    scope: &Scope,
    id: &NodeId,
    at: SnapshotPredicate,
) -> Result<Node, HandlerError<S::Error>> {
    let SnapshotPredicate::At(snapshot) = at else {
        return Err(HandlerError::ExactSnapshotRequired);
    };
    let node = store
        .get_node_at(scope, id, snapshot)
        .ok_or(HandlerError::PointReadUnsupported)?
        .await
        .map_err(|error| {
            if S::node_missing(&error) {
                HandlerError::NotFound { id: id.clone() }
            } else {
                HandlerError::Store(error)
            }
        })?;
    if node.core.id != *id
        || node.core.scope != *scope
        || node.version.version_start.is_working()
        || node.version.version_start > snapshot
        || node.version.version_end.is_some_and(|end| end <= snapshot)
    {
        return Err(HandlerError::NotFound { id: id.clone() });
    }
    Ok(node)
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
    /// The exact pinned row's `version_start`, retained for a subsequent
    /// [`hylla_storage::traits::EnrichmentChildAnchor`] without rereading HEAD.
    pub version_start: Snapshot,
    /// The exact pinned row's content anchor, retained for a subsequent
    /// [`hylla_storage::traits::EnrichmentChildAnchor`] without rereading HEAD.
    pub content_fingerprint: HashHex,
    /// Whether the child is a valid enrichment target at all (SPEC §4.14).
    pub eligibility: Eligibility,
    /// The child's current enrichment state, if any.
    pub enrichment: Option<Enrichment>,
    /// True when recursive grounding uses this exact accepted predecessor.
    pub accepted_predecessor: bool,
}

/// Projects one already-resolved child row into the precise state a context
/// view and a later atomic summary submit both need. In particular, keep the
/// row-derived CAS anchors alongside the exact prior enrichment that the
/// parent may quote; a later HEAD reread could observe a different child.
fn child_status(
    policy: &dyn EligibilityPolicy,
    node: Node,
) -> Result<ChildStatus, EligibilityError> {
    Ok(ChildStatus {
        id: node.core.id.clone(),
        name: node.core.name.clone(),
        kind: node.core.kind.clone(),
        version_start: node.version.version_start,
        content_fingerprint: node.core.content_fingerprint(),
        eligibility: policy.classify(&node.core)?,
        enrichment: node.enrichment,
        accepted_predecessor: false,
    })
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
        out.push(child_status(policy, node)?);
    }
    Ok(out)
}

/// Resolves each id in `children` to its full [`ChildStatus`] AS OF `at` — the
/// snapshot-bounded analogue of [`resolve_children`], one [`read_node_at`] per
/// id so each child row is read at the SAME pin as its parent (a child minted
/// at a later band, or only present as a working row, is invisible). A child
/// edge that exists at the pin but whose target node does not resolve at the
/// pin is a fail-loud [`HandlerError::NotFound`], never a silently-dropped
/// child.
pub async fn resolve_children_at<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    children: &[NodeId],
    at: SnapshotPredicate,
) -> Result<Vec<ChildStatus>, HandlerError<S::Error>> {
    let SnapshotPredicate::At(snapshot) = at else {
        return Err(HandlerError::ExactSnapshotRequired);
    };
    let mut out = Vec::with_capacity(children.len());
    for id in children {
        let node = read_node_at(store, scope, id, at).await?;
        if store
            .summary_replacement_due(scope, id, node.version.version_start, snapshot)
            .await
            .map_err(HandlerError::Store)?
        {
            return Err(HandlerError::SummaryReplacementPending { id: id.clone() });
        }
        out.push(child_status(policy, node)?);
    }
    Ok(out)
}

/// The target's own raw bytes: its stored content, or — for a container, which
/// stores none because every byte lives in exactly one piece — its
/// content-bearing pieces that no child summary stands for, in piece order.
///
/// A summarizable piece is left out: its summary is its grounding, and
/// inlining its bytes too would hand the agent the chain below it. An
/// ineligible piece (the runs between units: imports, module docs, an `impl`
/// header) has no summary, so without it here those bytes reach no agent.
fn own_content(target: &Node, mut pieces: Vec<(u32, String)>) -> Option<String> {
    if let Some(content) = &target.core.content {
        return Some(content.clone());
    }
    pieces.sort_by_key(|(ordinal, _)| *ordinal);
    let joined: String = pieces.into_iter().map(|(_, bytes)| bytes).collect();
    (!joined.is_empty()).then_some(joined)
}

/// A graph-only piece's raw text. A graph-only piece can itself be a container
/// (a struct-shaped enum variant, a class body) whose bytes live in its own
/// pieces; nothing summarises it, so its text is rebuilt here, dropping any
/// summarizable piece below it exactly as [`own_content`] does.
fn piece_text<'a, S: EnrichmentStore>(
    store: &'a S,
    policy: &'a dyn EligibilityPolicy,
    scope: &'a Scope,
    node: Node,
    at: SnapshotPredicate,
) -> BoxFuture<'a, Result<String, HandlerError<S::Error>>> {
    Box::pin(async move {
        if let Some(content) = node.core.content {
            return Ok(content);
        }
        let mut pieces = Vec::new();
        let mut stream = store.edges(EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(node.core.id.clone()),
            snapshot: Some(at),
            ..Default::default()
        });
        while let Some(edge) = stream.next().await {
            let edge = edge.map_err(HandlerError::Store)?;
            if let (true, Some(span)) = (is_containment_edge(&edge), edge.span) {
                pieces.push((span.ordinal, edge.to));
            }
        }
        drop(stream);
        pieces.sort_by_key(|(ordinal, _)| *ordinal);
        let mut text = String::new();
        for (_, id) in pieces {
            let piece = read_node_at(store, scope, &id, at).await?;
            if let Eligibility::Ineligible(_) = policy.classify(&piece.core)? {
                text.push_str(&piece_text(store, policy, scope, piece, at).await?);
            }
        }
        Ok(text)
    })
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
// `Eq` not derived: embeds `Node`, now `PartialEq`-only (its `NodeCore`
// carries `veracity: Option<f32>`).
#[derive(Debug, Clone, PartialEq)]
pub struct EnrichmentContext {
    /// The node being asked about.
    pub node: Node,
    /// The TARGET's own classification — so an agent sees "may I summarize
    /// THIS node at all", not only its children's state (DL-124). A
    /// `Bookkeeping` target never reaches here (it is a fail-loud
    /// [`HandlerError::TargetIneligible`]); other ineligible kinds do, with
    /// their reason, keeping the view informative.
    pub target_eligibility: Eligibility,
    /// Its direct containment children, each with resolved eligibility +
    /// enrichment state.
    pub children: Vec<ChildStatus>,
    /// Its direct [`is_dependency_edge`] dependencies — every
    /// [`hylla_model::DEPENDENCY_VERBS`] verb — resolved at the same pin. The ready frontier holds this
    /// target back until each of these is satisfied, so withholding their
    /// summaries here would spend the wait and deliver nothing. Kept SEPARATE
    /// from `children`: [`gate_inputs`] feeds the containment-completeness
    /// gate, whose acceptance is containment-only, and folding dependencies in
    /// would silently widen what a submit demands.
    pub dependencies: Vec<ChildStatus>,
    /// The raw text this target is summarised from alongside the summaries
    /// above. Kept apart from `node`, whose stored content stays the CAS
    /// anchor a submit compares against; a container stores none, so its
    /// grounding is reassembled from its own pieces here.
    pub own_content: Option<String>,
    /// Transactional recursive readiness, never flattened into agent prose.
    pub scc_readiness: Option<hylla_storage::traits::EnrichmentSccReadiness>,
}

/// Store-backed logic for `hylla_enrichment_context`: read `node_id` plus its
/// containment children's summarization state AS OF `at`, without ever scanning
/// the whole scope. The target node, its containment edges, AND each child are
/// ALL read at the same pin (`at`), so the whole context view is a single
/// consistent snapshot — a later-band node/edge/child never leaks into a
/// bounded read (INV-201: a policy pins the bounds as fixed tool arguments the
/// spawn cannot vary, so a pinned spawn reads only its pin).
///
/// # Errors
/// [`HandlerError::NotFound`] if the target (or a child edge's target) does not
/// resolve at `at`; [`HandlerError::TargetIneligible`] if the target is an
/// exact-kind bookkeeping row; otherwise the underlying [`EnrichmentStore`]
/// error.
pub async fn enrichment_context<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    node_id: &NodeId,
    at: SnapshotPredicate,
) -> Result<EnrichmentContext, HandlerError<S::Error>> {
    let node = read_node_at(store, scope, node_id, at).await?;
    enrichment_context_from_pinned_target(store, policy, scope, node, at).await
}

/// Builds an enrichment context from an already-read target at `at`, without a
/// second target read. MCP uses this after visibility has been checked against
/// the exact pinned row, ensuring both visibility and context describe the
/// same target even if HEAD subsequently changes.
///
/// The target is classified before any containment edge scan, preserving the
/// typed bookkeeping-target refusal's precedence over a malformed/dangling
/// child frontier.
pub async fn enrichment_context_from_pinned_target<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    node: Node,
    at: SnapshotPredicate,
) -> Result<EnrichmentContext, HandlerError<S::Error>> {
    // Classify the pinned target IMMEDIATELY, before any child query: a
    // bookkeeping row is refused without spending an edge scan on it, and the
    // verdict every later field reports is the one read at the same pin.
    let target_eligibility = policy.classify(&node.core)?;
    if let Eligibility::Ineligible(reason @ IneligibleReason::Bookkeeping) = target_eligibility {
        return Err(HandlerError::TargetIneligible {
            id: node.core.id.clone(),
            reason,
        });
    }
    let SnapshotPredicate::At(snapshot) = at else {
        return Err(HandlerError::ExactSnapshotRequired);
    };
    let deps = frontier_deps_bounded(store, scope, &node.core.id, at).await?;
    let mut children = Vec::with_capacity(deps.contains.len());
    let mut pieces = Vec::new();
    for id in &deps.contains {
        let child = read_node_at(store, scope, id, at).await?;
        if store
            .summary_replacement_due(scope, id, child.version.version_start, snapshot)
            .await
            .map_err(HandlerError::Store)?
        {
            return Err(HandlerError::SummaryReplacementPending { id: id.clone() });
        }
        let status = child_status(policy, child.clone())?;
        if let (Some(ordinal), Eligibility::Ineligible(_)) =
            (deps.piece_ordinals.get(id), status.eligibility)
        {
            pieces.push((*ordinal, piece_text(store, policy, scope, child, at).await?));
        }
        children.push(status);
    }
    let own_content = own_content(&node, pieces);
    // A dependency edge whose target does not resolve at the pin is fail-loud
    // here for the same reason a dangling containment edge is: the frontier
    // quarantines such a node rather than dispatching it, so a context read of
    // one is already off-frontier and must not be answered with silently
    // incomplete grounding.
    let SnapshotPredicate::At(snapshot) = at else {
        return Err(HandlerError::ExactSnapshotRequired);
    };
    let scc_readiness = if deps.depends_on.is_empty() && deps.contains.is_empty() {
        None
    } else {
        scc_readiness(store, policy, scope, &node, Some(at)).await?
    };
    let mut dependencies = Vec::new();
    for id in &deps.depends_on {
        let dependency = read_node_at(store, scope, id, at).await?;
        if let Some((allow, deny)) = store.dependency_kinds()
            && (allow
                .as_ref()
                .is_some_and(|kinds| !kinds.contains(dependency.core.kind.as_str()))
                || deny.contains(dependency.core.kind.as_str()))
        {
            continue;
        }
        let missing_summary = matches!(
            policy.classify(&dependency.core)?,
            Eligibility::Summarizable
        ) && !dependency.enrichment.as_ref().is_some_and(|summary| {
            summary.status == hylla_model::EnrichmentStatus::Enriched
                && !summary.summary.trim().is_empty()
        });
        let pending = matches!(
            policy.classify(&dependency.core)?,
            Eligibility::Summarizable
        ) && store
            .summary_replacement_due(scope, id, dependency.version.version_start, snapshot)
            .await
            .map_err(HandlerError::Store)?;
        // An SCC must admit its first summary without inventing peer prose.
        let same_scc = scc_readiness
            .as_ref()
            .is_some_and(|scc| scc.members.contains_key(id));
        if missing_summary && !same_scc {
            return Err(HandlerError::DependencySummaryMissing { id: id.clone() });
        }
        let accepted_predecessor = pending
            && dependency
                .enrichment
                .as_ref()
                .is_some_and(|summary| summary.status == hylla_model::EnrichmentStatus::Enriched)
            && same_scc;
        if pending && !accepted_predecessor {
            return Err(HandlerError::SummaryReplacementPending { id: id.clone() });
        }
        let mut status = child_status(policy, dependency)?;
        status.accepted_predecessor = accepted_predecessor;
        dependencies.push(status);
    }
    Ok(EnrichmentContext {
        node,
        target_eligibility,
        children,
        dependencies,
        own_content,
        scc_readiness,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::policy::fixture_policy;

    /// `SqliteStorage`'s inherent `get_node`/`nodes`/`edges`/`apply` methods
    /// already match this port's shape byte-for-byte (see that crate's
    /// module doc); this impl is `#[cfg(test)]`-only glue exercising a REAL
    /// SQLite-backed store for this crate's fast integration tests, per the
    /// house rule against behavioral mocks.
    #[async_trait]
    impl EnrichmentStore for SqliteStorage {
        type Error = hylla_storage_sqlite::SqliteError;

        fn node_missing(error: &Self::Error) -> bool {
            matches!(
                error,
                hylla_storage_sqlite::SqliteError::NodeNotFound { .. }
            )
        }

        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
            SqliteStorage::get_node(self, scope, id).await
        }

        fn get_node_at<'a>(
            &'a self,
            scope: &'a Scope,
            id: &'a NodeId,
            at: Snapshot,
        ) -> Option<BoxFuture<'a, Result<Node, Self::Error>>> {
            Some(Box::pin(SqliteStorage::get_node_at(self, scope, id, at)))
        }

        fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
            SqliteStorage::nodes(self, q)
        }

        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
            SqliteStorage::edges(self, q)
        }

        async fn summary_replacement_due(
            &self,
            scope: &Scope,
            id: &NodeId,
            version: hylla_model::Snapshot,
            at: hylla_model::Snapshot,
        ) -> Result<bool, Self::Error> {
            SqliteStorage::summary_replacement_due(self, scope, id, version, at).await
        }

        async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
            SqliteStorage::apply(self, cs).await
        }
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[test]
    fn review_pass_overflow_is_a_typed_handler_error() {
        let id = NodeIdBuilder::new(&test_artifact())
            .segment("overflow")
            .build();
        let error: HandlerError<hylla_storage_sqlite::SqliteError> =
            HandlerError::ReviewPassOverflow { id: id.clone() };

        assert!(matches!(error, HandlerError::ReviewPassOverflow { id: ref got } if got == &id));
        assert!(error.to_string().contains("review pass would overflow"));
    }

    /// A thin real-store wrapper which records only the read classes relevant
    /// to the supplied-target seam. It keeps the integration tests backed by
    /// SQLite while proving the handler does not issue a second target query.
    struct ReadRecorder {
        inner: SqliteStorage,
        node_queries: AtomicUsize,
        edge_queries: AtomicUsize,
    }

    impl ReadRecorder {
        fn new(inner: SqliteStorage) -> Self {
            Self {
                inner,
                node_queries: AtomicUsize::new(0),
                edge_queries: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl EnrichmentStore for ReadRecorder {
        type Error = hylla_storage_sqlite::SqliteError;

        fn node_missing(error: &Self::Error) -> bool {
            matches!(
                error,
                hylla_storage_sqlite::SqliteError::NodeNotFound { .. }
            )
        }

        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
            SqliteStorage::get_node(&self.inner, scope, id).await
        }

        fn get_node_at<'a>(
            &'a self,
            scope: &'a Scope,
            id: &'a NodeId,
            at: Snapshot,
        ) -> Option<BoxFuture<'a, Result<Node, Self::Error>>> {
            self.node_queries.fetch_add(1, Ordering::SeqCst);
            Some(Box::pin(SqliteStorage::get_node_at(
                &self.inner,
                scope,
                id,
                at,
            )))
        }

        fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
            self.node_queries.fetch_add(1, Ordering::SeqCst);
            SqliteStorage::nodes(&self.inner, q)
        }

        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
            self.edge_queries.fetch_add(1, Ordering::SeqCst);
            SqliteStorage::edges(&self.inner, q)
        }

        async fn summary_replacement_due(
            &self,
            scope: &Scope,
            id: &NodeId,
            version: hylla_model::Snapshot,
            at: hylla_model::Snapshot,
        ) -> Result<bool, Self::Error> {
            SqliteStorage::summary_replacement_due(&self.inner, scope, id, version, at).await
        }

        async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
            SqliteStorage::apply(&self.inner, cs).await
        }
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
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            // Committed band (`% SCALE == 0`): a raw `Snapshot::new(1)` reads as
            // WORKING (`is_working()`), which the snapshot-bounded `read_node_at`
            // skips — bounded-read fixtures must use committed bands.
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
            enrichment: None,
        }
    }

    fn contains_edge(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
        }
    }

    fn import_edge(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "hylla-ingest.xfile_imports@0.2.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
        }
    }

    fn enriched(summary: &str) -> Enrichment {
        Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: summary.to_string(),
        }
    }

    /// The pin every bounded-read test in this module reads AS OF — the single
    /// committed band the fixtures land at.
    fn pin1() -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(1).unwrap())
    }

    /// The frontier holds an importer back until its imported dependency is
    /// summarized, so a context omitting that summary makes the agent wait for
    /// prose it never receives — the whole point of the wait is the grounding.
    #[tokio::test]
    async fn enrichment_context_carries_the_import_dependency_the_frontier_waited_on() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let importer = node(&artifact, "importer", "code.Function", 1);
        let mut imported = node(&artifact, "imported", "code.Function", 1);
        imported.enrichment = Some(enriched("imported parses the declared config"));

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), imported.clone()],
                edges: vec![import_edge(&artifact, "importer", "imported", 1)],
            })
            .await
            .expect("apply");

        let ctx = enrichment_context(&storage, &policy, &scope, &importer.core.id, pin1())
            .await
            .expect("enrichment_context");

        let grounding: Vec<&str> = ctx
            .children
            .iter()
            .chain(ctx.dependencies.iter())
            .filter_map(|c| c.enrichment.as_ref())
            .map(|e| e.summary.as_str())
            .collect();
        assert!(
            grounding.contains(&"imported parses the declared config"),
            "context must carry the imported dependency's summary; got {grounding:?}"
        );

        // Guard: widening the grounding must not widen what a submit demands.
        assert!(
            ctx.children.is_empty(),
            "an imports dep is never a containment child"
        );
        let (gate_ids, gate_summaries, _) = gate_inputs(&ctx.children);
        assert!(gate_ids.is_empty() && gate_summaries.is_empty());
    }

    /// What a type implements and what a barrel re-exports are waited on, so
    /// their summaries are handed over as grounding (DL-398).
    #[tokio::test]
    async fn enrichment_context_carries_what_is_implemented_and_re_exported() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let square = node(&artifact, "Square", "code.Function", 1);
        let mut shape = node(&artifact, "Shape", "code.Function", 1);
        shape.enrichment = Some(enriched("Shape is anything with an area"));
        let barrel = node(&artifact, "index", "code.Function", 1);
        let mut area = node(&artifact, "area", "code.Function", 1);
        area.enrichment = Some(enriched("area multiplies width by height"));
        let verb = |from: &str, to: &str, verb: &str| Edge {
            relation_kind: Some(verb.into()),
            ..import_edge(&artifact, from, to, 1)
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![square.clone(), shape, barrel.clone(), area],
                edges: vec![
                    verb("Square", "Shape", "implements"),
                    verb("index", "area", "re-exports"),
                ],
            })
            .await
            .expect("apply");

        for (target, expected) in [
            (&square, "Shape is anything with an area"),
            (&barrel, "area multiplies width by height"),
        ] {
            let ctx = enrichment_context(&storage, &policy, &scope, &target.core.id, pin1())
                .await
                .expect("enrichment_context");
            let grounding: Vec<&str> = ctx
                .dependencies
                .iter()
                .filter_map(|d| d.enrichment.as_ref())
                .map(|e| e.summary.as_str())
                .collect();
            assert_eq!(grounding, [expected], "{}", target.core.id);
            assert!(ctx.children.is_empty(), "never a containment child");
        }
    }

    #[tokio::test]
    async fn enrichment_context_reports_children_and_their_summarized_state() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let parent = node(&artifact, "parent", "file.Source", 1);
        let mut summarized_child = node(&artifact, "child_a", "code.Function", 1);
        summarized_child.core.content = Some("the child source this summary grounded".into());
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

        let ctx = enrichment_context(&storage, &policy, &scope, &parent.core.id, pin1())
            .await
            .expect("enrichment_context");

        assert_eq!(ctx.node.core.id, parent.core.id);
        assert_eq!(ctx.children.len(), 2);
        let by_id: HashMap<NodeId, &ChildStatus> =
            ctx.children.iter().map(|c| (c.id.clone(), c)).collect();
        assert!(by_id[&summarized_child.core.id].enrichment.is_some());
        assert!(by_id[&unsummarized_child.core.id].enrichment.is_none());
        assert_eq!(
            by_id[&summarized_child.core.id].version_start,
            summarized_child.version.version_start
        );
        assert_eq!(
            by_id[&summarized_child.core.id].content_fingerprint,
            summarized_child.core.content_fingerprint()
        );
        assert_eq!(
            by_id[&summarized_child.core.id].enrichment,
            summarized_child.enrichment
        );
        assert_eq!(
            by_id[&summarized_child.core.id].eligibility,
            Eligibility::Summarizable
        );
    }

    /// The MCP visibility pre-check supplies this exact pinned target to the
    /// constructor, so building the context must only read its children — not
    /// re-read the target through the bounded node stream.
    #[tokio::test]
    async fn supplied_pinned_target_is_reused_without_a_second_target_read() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let parent = node(&artifact, "parent", "file.Source", 1);
        let child = node(&artifact, "child", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child],
                edges: vec![contains_edge(&artifact, "parent", "child", 1)],
            })
            .await
            .expect("apply");

        let pinned_target = read_node_at(&storage, &scope, &parent.core.id, pin1())
            .await
            .expect("pinned target");
        let recorder = ReadRecorder::new(storage);
        let ctx = enrichment_context_from_pinned_target(
            &recorder,
            &policy,
            &scope,
            pinned_target,
            pin1(),
        )
        .await
        .expect("context from supplied target");

        assert_eq!(ctx.node.core.id, parent.core.id);
        assert_eq!(recorder.node_queries.load(Ordering::SeqCst), 1);
        assert_eq!(recorder.edge_queries.load(Ordering::SeqCst), 3);
    }

    /// A bookkeeping target's typed refusal takes precedence over a dangling
    /// containment edge: no edge scan may happen before target classification.
    #[tokio::test]
    async fn ineligible_target_wins_before_a_dangling_child_scan() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let anchor = node(&artifact, "anchor", hylla_model::node::SLOT_ANCHOR_KIND, 1);
        let ghost = NodeIdBuilder::new(&artifact)
            .segment("missing-child")
            .build();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![anchor.clone()],
                edges: vec![Edge {
                    to: ghost,
                    ..contains_edge(&artifact, "anchor", "placeholder", 1)
                }],
            })
            .await
            .expect("apply dangling containment edge");
        let recorder = ReadRecorder::new(storage);

        let err = enrichment_context_from_pinned_target(&recorder, &policy, &scope, anchor, pin1())
            .await
            .expect_err("bookkeeping target must refuse before reading its dangling child");
        assert!(matches!(
            err,
            HandlerError::TargetIneligible {
                reason: IneligibleReason::Bookkeeping,
                ..
            }
        ));
        assert_eq!(recorder.edge_queries.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn enrichment_context_carries_the_targets_own_stored_content() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let mut page = node(&artifact, "doc.pdf/0", "doc.Page", 1);
        page.core.content = Some("layer2 extracted page text".to_string());

        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![page.clone()],
            edges: Vec::new(),
        };
        storage.apply(cs).await.expect("apply");

        let ctx = enrichment_context(&storage, &policy, &scope, &page.core.id, pin1())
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
        let policy = fixture_policy();

        let parent = node(&artifact, "parent", "file.Source", 1);
        let anon_block = node(&artifact, "block_0", "code.Block", 1);

        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![parent.clone(), anon_block.clone()],
            edges: vec![contains_edge(&artifact, "parent", "block_0", 1)],
        };
        storage.apply(cs).await.expect("apply");

        let ctx = enrichment_context(&storage, &policy, &scope, &parent.core.id, pin1())
            .await
            .expect("enrichment_context");
        let (ids, summaries, ineligible) = gate_inputs(&ctx.children);

        assert_eq!(ids, vec![anon_block.core.id.clone()]);
        assert!(summaries.is_empty());
        assert!(ineligible.contains(&anon_block.core.id));
    }

    /// A target absent at the pin is a fail-loud [`HandlerError::NotFound`] —
    /// the snapshot-bounded `read_node_at` yields nothing (never a zero-value
    /// node), distinct from the old HEAD `get_node`'s adapter-typed error.
    #[tokio::test]
    async fn enrichment_context_on_unknown_node_is_not_found() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let ghost = NodeIdBuilder::new(&artifact).segment("ghost").build();

        let err = enrichment_context(&storage, &policy, &scope, &ghost, pin1())
            .await
            .unwrap_err();
        assert!(matches!(err, HandlerError::NotFound { .. }));
    }

    /// DL-124: a `registry.SlotAnchor` TARGET is a fail-loud typed refusal
    /// (never an empty-looking context view), while a legitimate contentless
    /// `doc.Doc` root at the same pin still resolves and reports itself
    /// `Summarizable`.
    #[tokio::test]
    async fn bookkeeping_target_refuses_while_contentless_doc_root_resolves() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let anchor = node(&artifact, "anchor", hylla_model::node::SLOT_ANCHOR_KIND, 1);
        let doc_root = node(&artifact, "book.pdf", "doc.Doc", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![anchor.clone(), doc_root.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let err = enrichment_context(&storage, &policy, &scope, &anchor.core.id, pin1())
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            HandlerError::TargetIneligible {
                reason: crate::policy::IneligibleReason::Bookkeeping,
                ..
            }
        ));

        let ctx = enrichment_context(&storage, &policy, &scope, &doc_root.core.id, pin1())
            .await
            .expect("a contentless doc root is a legitimate bottom-up target");
        assert_eq!(ctx.target_eligibility, Eligibility::Summarizable);
        assert!(ctx.node.core.content.is_none());
    }

    /// pin-N-cannot-see-N+1: a node minted at a LATER committed band is
    /// invisible to a read pinned at the earlier band.
    #[tokio::test]
    async fn enrichment_context_pin_n_cannot_see_n_plus_1() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        // Band 1 then band 2 (forward-only, own changesets).
        let n1 = node(&artifact, "one", "code.Function", 1);
        let n2 = node(&artifact, "two", "code.Function", 2);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n1],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 1");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n2.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 2");

        // Pinned at band 1: the band-2 node is invisible.
        let err = enrichment_context(&storage, &policy, &scope, &n2.core.id, pin1())
            .await
            .unwrap_err();
        assert!(matches!(err, HandlerError::NotFound { .. }));

        // Pinned at band 2: it resolves.
        let ok = enrichment_context(
            &storage,
            &policy,
            &scope,
            &n2.core.id,
            SnapshotPredicate::at(Snapshot::committed(2).unwrap()),
        )
        .await
        .expect("band-2 node resolves at a band-2 pin");
        assert_eq!(ok.node.core.id, n2.core.id);
    }
}
