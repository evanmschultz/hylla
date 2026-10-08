//! Self-test for [`hylla_test_support::storage_contract_suite`].
//!
//! Per the workspace's real-backend-only test policy, the suite itself must
//! be proven correct against something before the real adapter
//! (`hylla-storage-sqlite`) trusts it. That "something" is a from-scratch,
//! fully-functional in-memory [`Storage`]
//! implementation built here — real forward-only/window-closing/pagination
//! logic operating on real `hylla-model` values, not a stub that fakes a
//! `Storage`-shaped API to make assertions trivially pass. If this file's
//! `InMemoryStorage` ever cheated (e.g. hard-coded `truncated: false`), the
//! suite would catch it exactly the way it must catch a real adapter bug.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroU32;
use std::sync::Mutex;

use async_trait::async_trait;
use futures::stream::{self, BoxStream, StreamExt};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ChangeSetError, Cursor, DriftFinding, Edge, EdgeFamily,
    EdgeQuery, EnrichmentStatus, Node, NodeError, NodeId, NodeQuery, Page, Scope, SearchHit,
    SearchQuery, Snapshot, SnapshotPredicate,
};
use hylla_storage::{
    ArtifactMeta, CasDriftCause, ClobberRemedy, GraphHead, REMEDY_MARKER, SnapshotVersion, Storage,
    StorageError, VectorIndex, error::WindowBound,
};

/// One stored row: a real `Node` plus the monotonic insertion sequence used
/// as this in-memory backend's cursor encoding.
///
/// Both open (HEAD) and closed (historical) rows are kept — that is what
/// makes an `at` (as_of) read able to resolve a closed window instead of only
/// ever seeing the latest state.
#[derive(Clone)]
struct StoredRow {
    seq: u64,
    node: Node,
}

/// One stored edge row — the edge counterpart of [`StoredRow`]. Both open and
/// closed edge windows are kept, exactly as nodes are, so an `as_of` edge read
/// could resolve a closed window (the double now writes edges through the SAME
/// close/upsert path as nodes, J4 — previously `cs.edges` was silently dropped).
#[derive(Clone)]
struct StoredEdge {
    seq: u64,
    edge: Edge,
}

/// Everything the in-memory backend owns, behind one lock. Every trait
/// method below locks, does purely synchronous work, and drops the guard
/// before returning — there is no `.await` inside a held lock.
#[derive(Default, Clone)]
struct Inner {
    artifacts: HashMap<ArtifactRef, ArtifactMeta>,
    rows: Vec<StoredRow>,
    /// Edge rows, kept as their own lineage store (J4). Shares `next_seq` with
    /// `rows` so cursor tokens stay globally unique.
    edges: Vec<StoredEdge>,
    next_seq: u64,
    /// Write-once snapshot↔version mapping, keyed by `(artifact, packed
    /// snapshot i64)` — the real PK the SQLite adapter enforces via
    /// `(artifact_id, branch, snapshot)` (branch lives inside `ArtifactRef`).
    snapshot_versions: HashMap<(ArtifactRef, i64), SnapshotVersion>,
}

/// A minimal, self-contained `Storage` adapter used ONLY to prove
/// [`hylla_test_support::storage_contract_suite`] itself is correct.
///
/// This is explicitly test-support-internal (see the crate's module docs):
/// it is real logic (forward-only rejection, real window-closing, real
/// cursor-drained pagination), not a behavioral mock standing in for a
/// specific adapter's API surface.
#[derive(Default)]
struct InMemoryStorage {
    inner: Mutex<Inner>,
}

/// A batch tried to upsert an identity (`scope` + `NodeId`) at a version
/// that is not strictly forward of the identity's current open version —
/// the same forward-only-ingest guard `hylla-storage-sqlite` must also
/// enforce (SPEC §3.1.13/§3.7).
#[derive(Debug)]
struct NotForwardError {
    id: NodeId,
    attempted: i64,
    current: i64,
}

impl std::fmt::Display for NotForwardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "identity {} is at version {} already; refusing non-forward apply at version {}",
            self.id, self.current, self.attempted
        )
    }
}

impl std::error::Error for NotForwardError {}

/// A node/edge declared a `scope` different from the `ChangeSet.scope` it was
/// applied under — the same single-scope invariant the SQLite adapter's
/// `validate_batch` enforces (apply.rs `ScopeMismatch`, checked for both `apply`
/// and `apply_cas`). Wrapped opaquely in [`StorageError::Backend`] at the port,
/// exactly as the adapter's `SqliteError::ScopeMismatch` maps (`other => Backend`
/// in its `From`), so the double is a FAITHFUL mirror (H3).
#[derive(Debug)]
struct ScopeMismatchError {
    id: NodeId,
}

impl std::fmt::Display for ScopeMismatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "item {} declares a scope different from the ChangeSet scope",
            self.id
        )
    }
}

impl std::error::Error for ScopeMismatchError {}

/// A `ChangeSet` carried `evict_file_paths` but no nodes/edges to establish the
/// version the eviction closes at — the same guard the SQLite adapter's
/// `validate_batch` raises as `SqliteError::EvictionRequiresVersion` (mapped to
/// `Backend`). Wrapped opaquely in [`StorageError::Backend`] so the double is a
/// FAITHFUL mirror (AF7(d) — the double previously DROPPED `evict_file_paths`
/// entirely, staging no eviction and never raising this).
#[derive(Debug)]
struct EvictionRequiresVersionError;

impl std::fmt::Display for EvictionRequiresVersionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "evict_file_paths is non-empty but the changeset has no nodes/edges to establish a write version"
        )
    }
}

impl std::error::Error for EvictionRequiresVersionError {}

/// First GDD working-band snapshot among `cs`'s EDGE window ends (AF7(c)):
/// edges have no working residue, so under the `Structural` CAS arm (which
/// exempts working-band NODES) a working-band EDGE is a LOUD reject. Mirrors the
/// adapter's `reject_working_band_edges`. A working band is `>= SCALE` and off a
/// committed `SCALE` boundary.
fn working_band_edge_offender(cs: &ChangeSet) -> Option<i64> {
    let is_wb = |s: Snapshot| s.value() >= Snapshot::SCALE && s.value() % Snapshot::SCALE != 0;
    cs.edges
        .iter()
        .flat_map(|e| std::iter::once(e.version.version_start).chain(e.version.version_end))
        .find(|s| is_wb(*s))
        .map(|s| s.value())
}

/// First NODE whose `version_end` is `Some` AND lands in a GDD working band
/// (W11-5e / DL-77 pre-closed-working-end door). Mirrors the adapter's
/// `reject_structural_pre_closed_working_end` (apply.rs:604): under the
/// `Structural` CAS arm — which EXEMPTS working-band node OPENs (the legit
/// first-edit mint, `version_end` None) — a caller-supplied working-band node
/// CLOSE is an ILLEGAL input class (working closes are minted only by the
/// coordinator's generated close legs / `advance_working_set`, never a caller
/// payload). Left open, it is the `sol_b` eviction-loss + `sol_d` resurrection
/// door. Returns the offending `NodeId` (CasDrift names it), not a snapshot —
/// the adapter surfaces `CasDrift`, distinct from the edge arm's
/// `WorkingBandApply`. A working band is `>= SCALE` and off a committed `SCALE`
/// boundary.
fn working_band_node_end_offender(cs: &ChangeSet) -> Option<NodeId> {
    let is_wb = |s: Snapshot| s.value() >= Snapshot::SCALE && s.value() % Snapshot::SCALE != 0;
    cs.nodes
        .iter()
        .find(|n| n.version.version_end.is_some_and(is_wb))
        .map(|n| n.core.id.clone())
}

/// Faithful mirror of the adapter's concept-CAS vocabulary guard. State
/// predicates run later under the single [`Inner`] lock.
fn validate_concept_mutation_batch(
    cs: &ChangeSet,
    gated_id: &NodeId,
    anchors: &BTreeMap<NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    retirements: &BTreeSet<NodeId>,
    mint: Option<&hylla_storage::traits::ConceptMint>,
) -> Result<(), StorageError> {
    let drift = |id: NodeId, detail: &str| StorageError::CasDrift {
        id,
        cause: CasDriftCause::MalformedIntent,
        detail: detail.to_string(),
    };
    if anchors.is_empty() {
        return Err(drift(
            gated_id.clone(),
            "ConceptMutation anchors map is empty",
        ));
    }
    if !anchors.contains_key(gated_id) {
        return Err(drift(
            gated_id.clone(),
            "ConceptMutation anchors map omits the gated node_id",
        ));
    }
    if let Some(id) = retirements.iter().find(|id| !anchors.contains_key(*id)) {
        return Err(drift(
            id.clone(),
            "ConceptMutation retirement is not an anchored exact concept",
        ));
    }
    if !cs.evict_file_paths.is_empty() {
        return Err(drift(
            gated_id.clone(),
            "ConceptMutation batch carries evict_file_paths",
        ));
    }
    if let Some(snapshot) =
        cs.nodes
            .iter()
            .flat_map(|n| std::iter::once(n.version.version_start).chain(n.version.version_end))
            .chain(cs.edges.iter().flat_map(|e| {
                std::iter::once(e.version.version_start).chain(e.version.version_end)
            }))
            .find(|snapshot| {
                snapshot.value() >= Snapshot::SCALE && snapshot.value() % Snapshot::SCALE != 0
            })
    {
        return Err(drift(
            gated_id.clone(),
            &format!(
                "ConceptMutation batch carries GDD working-band snapshot {}",
                snapshot.value()
            ),
        ));
    }
    if cs.nodes.is_empty() && cs.edges.is_empty() {
        return Err(drift(gated_id.clone(), "ConceptMutation batch is empty"));
    }
    if let Some(mint) = mint {
        let node = &mint.node;
        if !matches!(cs.scope, Scope::Artifact(_)) {
            return Err(drift(
                gated_id.clone(),
                "only an artifact-scoped ConceptMutation may carry a corpus mint",
            ));
        }
        if node.core.scope != Scope::Corpus {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint must be corpus-scoped",
            ));
        }
        if node.core.id != *gated_id {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint must be the gated node_id",
            ));
        }
        if !anchors.contains_key(&node.core.id) {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint is not an anchored exact concept",
            ));
        }
        if retirements.contains(&node.core.id) {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation cannot mint and retire one exact concept",
            ));
        }
        if node.core.kind.as_str() != "concept.Concept" {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint must carry concept.Concept",
            ));
        }
        if node.version.version_end.is_some() {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint payload must be open",
            ));
        }
        let start = node.version.version_start.value();
        if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint payload must use a committed version_start",
            ));
        }
        if node
            .core
            .content
            .as_deref()
            .is_none_or(|content| content.trim().is_empty())
        {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint content must be non-blank",
            ));
        }
        let anchor = anchors
            .get(&node.core.id)
            .expect("mint anchor presence was checked");
        if anchor.expected_version_start != node.version.version_start {
            return Err(drift(
                node.core.id.clone(),
                "ConceptMutation mint anchor lineage must equal the minted version_start",
            ));
        }
        if mint.expected == hylla_storage::traits::InitializeContentExpected::Missing
            && !anchor.expected_aliases.is_empty()
        {
            return Err(drift(
                node.core.id.clone(),
                "a Missing ConceptMutation mint cannot anchor live aliases",
            ));
        }
    }

    match &cs.scope {
        Scope::Artifact(_) => {
            if !retirements.is_empty() {
                return Err(drift(
                    gated_id.clone(),
                    "artifact-scoped ConceptMutation cannot retire corpus concepts",
                ));
            }
            if !cs.nodes.is_empty() {
                return Err(drift(
                    gated_id.clone(),
                    "artifact-scoped ConceptMutation must be edge-only",
                ));
            }
            for edge in &cs.edges {
                if edge.edge_family != EdgeFamily::DependsOn
                    || edge.relation_kind.as_deref() != Some("expresses")
                {
                    return Err(drift(
                        edge.from.clone(),
                        "artifact-scoped ConceptMutation may carry only depends_on/expresses edges",
                    ));
                }
                if !anchors.contains_key(&edge.to) {
                    return Err(drift(
                        edge.to.clone(),
                        "expresses edge targets an unanchored exact concept",
                    ));
                }
            }
        }
        Scope::Corpus => {
            let mut alias_owners = BTreeMap::<NodeId, NodeId>::new();
            for (target, anchor) in anchors {
                for alias in &anchor.expected_aliases {
                    if let Some(first) = alias_owners.insert(alias.clone(), target.clone())
                        && first != *target
                    {
                        return Err(drift(
                            alias.clone(),
                            "one expected live alias appears under multiple anchored targets",
                        ));
                    }
                }
            }
            let expected_aliases = alias_owners.keys().cloned().collect::<BTreeSet<_>>();
            for node in &cs.nodes {
                let retired = retirements.contains(&node.core.id);
                let expected_alias = expected_aliases.contains(&node.core.id);
                if node.core.kind.as_str() == "concept.ConceptAlias"
                    && node.version.version_end.is_none()
                    && retirements
                        .iter()
                        .any(|target| node.core.content.as_deref() == Some(target.as_str()))
                {
                    return Err(drift(
                        node.core.id.clone(),
                        "open concept alias cannot target a concept retiring in the same mutation",
                    ));
                }
                if !retired && !expected_alias {
                    return Err(drift(
                        node.core.id.clone(),
                        "corpus ConceptMutation carries an unanchored concept/alias node",
                    ));
                }
                if retired {
                    let closes_concept = node.core.kind.as_str() == "concept.Concept"
                        && node.version.version_end.is_some();
                    let replaces_with_alias = node.core.kind.as_str() == "concept.ConceptAlias"
                        && node.version.version_end.is_none();
                    if !closes_concept && !replaces_with_alias {
                        return Err(drift(
                            node.core.id.clone(),
                            "retirement row must close concept.Concept or replace it with an open concept.ConceptAlias",
                        ));
                    }
                    if replaces_with_alias {
                        let anchor = anchors
                            .get(&node.core.id)
                            .expect("retirement subset was validated");
                        if node.version.version_start <= anchor.expected_version_start {
                            return Err(drift(
                                node.core.id.clone(),
                                "canonical-to-alias replacement must advance version_start past the concept anchor",
                            ));
                        }
                    }
                } else if node.core.kind.as_str() != "concept.ConceptAlias" {
                    return Err(drift(
                        node.core.id.clone(),
                        "expected alias mutation must carry concept.ConceptAlias",
                    ));
                }
            }
            for retirement in retirements {
                if !cs.nodes.iter().any(|node| &node.core.id == retirement) {
                    return Err(drift(
                        retirement.clone(),
                        "ConceptMutation retirement has no matching corpus node mutation",
                    ));
                }
            }
            let allowed_alias_sources = expected_aliases
                .into_iter()
                .chain(retirements.iter().cloned())
                .collect::<BTreeSet<_>>();
            let batch_alias_nodes = cs
                .nodes
                .iter()
                .filter(|node| node.core.kind.as_str() == "concept.ConceptAlias")
                .map(|node| node.core.id.clone())
                .collect::<BTreeSet<_>>();
            for retirement in retirements {
                let anchor = anchors
                    .get(retirement)
                    .expect("retirement subset was validated");
                if let Some(unpaired) = anchor
                    .expected_aliases
                    .iter()
                    .find(|alias| !batch_alias_nodes.contains(*alias))
                {
                    return Err(drift(
                        unpaired.clone(),
                        "retiring a concept requires a paired mutation for every expected live alias",
                    ));
                }
            }
            for edge in &cs.edges {
                if edge.edge_family != EdgeFamily::DependsOn
                    || edge.relation_kind.as_deref() != Some("alias-of")
                {
                    return Err(drift(
                        edge.from.clone(),
                        "corpus ConceptMutation may carry only depends_on/alias-of edges",
                    ));
                }
                if !allowed_alias_sources.contains(&edge.from)
                    || !batch_alias_nodes.contains(&edge.from)
                    || !anchors.contains_key(&edge.to)
                {
                    return Err(drift(
                        edge.from.clone(),
                        "alias-of edge endpoints are outside the anchored concept/alias inventory or lack a paired alias node",
                    ));
                }
                if edge.version.version_end.is_none() && retirements.contains(&edge.to) {
                    return Err(drift(
                        edge.from.clone(),
                        "open alias-of edge cannot target a concept retiring in the same mutation",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// In-lock mirror of the adapter's exact alias-node/projection transition gate.
fn validate_alias_transitions_locked(
    inner: &Inner,
    anchors: &BTreeMap<NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    retirements: &BTreeSet<NodeId>,
    batch_nodes: &[Node],
    batch_edges: &[Edge],
) -> Result<(), StorageError> {
    let drift = |id: NodeId, detail: &str| StorageError::CasDrift {
        id,
        cause: CasDriftCause::MalformedIntent,
        detail: detail.to_string(),
    };
    let drifted = |id: NodeId, cause: CasDriftCause, detail: &str| StorageError::CasDrift {
        id,
        cause,
        detail: detail.to_string(),
    };
    let mut old_targets = BTreeMap::<NodeId, NodeId>::new();
    for (target, anchor) in anchors {
        for alias in &anchor.expected_aliases {
            if let Some(first) = old_targets.insert(alias.clone(), target.clone())
                && first != *target
            {
                return Err(drift(
                    alias.clone(),
                    "one expected live alias appears under multiple anchored targets",
                ));
            }
        }
    }

    for node in batch_nodes
        .iter()
        .filter(|node| node.core.kind.as_str() == "concept.ConceptAlias")
    {
        let source = &node.core.id;
        let Some(target) = node.core.content.as_deref().and_then(|content| {
            anchors
                .keys()
                .find(|candidate| candidate.as_str() == content)
        }) else {
            return Err(drift(
                source.clone(),
                "concept.ConceptAlias content must equal one exact anchored target id",
            ));
        };
        if source == target {
            return Err(drift(
                source.clone(),
                "concept.ConceptAlias cannot target itself",
            ));
        }
        if node.version.version_end.is_none() && retirements.contains(target) {
            return Err(drift(
                source.clone(),
                "open concept alias cannot target a concept retiring in the same mutation",
            ));
        }
        let open_batch = batch_edges
            .iter()
            .filter(|edge| edge.from == *source && edge.version.version_end.is_none())
            .collect::<Vec<_>>();
        let closed_batch = batch_edges
            .iter()
            .filter(|edge| edge.from == *source && edge.version.version_end.is_some())
            .collect::<Vec<_>>();
        let live = inner
            .edges
            .iter()
            .filter(|stored| {
                stored.edge.version.is_open()
                    && stored.edge.scope == Scope::Corpus
                    && stored.edge.from == *source
                    && stored.edge.edge_family == EdgeFamily::DependsOn
                    && stored.edge.relation_kind.as_deref() == Some("alias-of")
            })
            .map(|stored| (stored.edge.to.clone(), stored.edge.version.version_start))
            .collect::<Vec<_>>();

        if retirements.contains(source) {
            let anchor = anchors
                .get(source)
                .expect("retirement subset was validated");
            if node.version.version_start <= anchor.expected_version_start {
                return Err(drift(
                    source.clone(),
                    "canonical-to-alias replacement must advance version_start past the concept anchor",
                ));
            }
            const NO_OLD_PROJECTION: &str =
                "canonical-to-alias replacement cannot carry or inherit an old alias projection";
            if !closed_batch.is_empty() {
                return Err(drift(source.clone(), NO_OLD_PROJECTION));
            }
            if !live.is_empty() {
                return Err(drifted(
                    source.clone(),
                    CasDriftCause::AnchorDrift,
                    NO_OLD_PROJECTION,
                ));
            }
            if open_batch.len() != 1
                || open_batch[0].to != *target
                || open_batch[0].version.version_start != node.version.version_start
            {
                return Err(drift(
                    source.clone(),
                    "canonical-to-alias replacement must open exactly one paired alias-of projection at the replacement version",
                ));
            }
            continue;
        }

        let Some(old_target) = old_targets.get(source) else {
            return Err(drift(
                source.clone(),
                "alias mutation source is absent from the expected live alias inventory",
            ));
        };
        let mut current_matches = inner.rows.iter().filter(|stored| {
            stored.node.version.is_open()
                && stored.node.core.scope == Scope::Corpus
                && stored.node.core.id == *source
        });
        let Some(current) = current_matches.next().map(|stored| &stored.node) else {
            return Err(drifted(
                source.clone(),
                CasDriftCause::TargetAbsent,
                "no open row for exact corpus alias",
            ));
        };
        if current_matches.next().is_some() {
            return Err(drifted(
                source.clone(),
                CasDriftCause::CorruptHistory,
                "multiple open rows for alias identity",
            ));
        }
        if current.core.kind.as_str() != "concept.ConceptAlias"
            || current.core.content.as_deref() != Some(old_target.as_str())
        {
            return Err(drifted(
                source.clone(),
                CasDriftCause::AnchorDrift,
                "live alias node kind/content does not match its expected anchored target",
            ));
        }
        let every_live_closed_once = closed_batch.len() == live.len()
            && live.iter().all(|(to, start)| {
                closed_batch
                    .iter()
                    .filter(|edge| edge.to == *to && edge.version.version_start == *start)
                    .count()
                    == 1
            })
            && closed_batch.iter().all(|edge| {
                live.iter()
                    .any(|(to, start)| edge.to == *to && edge.version.version_start == *start)
            });
        if !every_live_closed_once {
            return Err(drifted(
                source.clone(),
                CasDriftCause::AnchorDrift,
                "alias retarget/close must close every old live alias-of projection exactly once",
            ));
        }

        if let Some(node_end) = node.version.version_end {
            const CLOSE_ONLY: &str = "close-only alias mutation must pair the exact live alias node and every old projection at one close version";
            if target != old_target
                || !open_batch.is_empty()
                || closed_batch
                    .iter()
                    .any(|edge| edge.version.version_end != Some(node_end))
            {
                return Err(drift(source.clone(), CLOSE_ONLY));
            }
            if node.version.version_start != current.version.version_start {
                return Err(drifted(
                    source.clone(),
                    CasDriftCause::AnchorDrift,
                    CLOSE_ONLY,
                ));
            }
        } else {
            const RETARGET: &str = "alias retarget must advance the alias node, close every old projection at that version, and open exactly one projection matching node content";
            if target == old_target
                || open_batch.len() != 1
                || open_batch[0].to != *target
                || open_batch[0].version.version_start != node.version.version_start
                || closed_batch
                    .iter()
                    .any(|edge| edge.version.version_end != Some(node.version.version_start))
            {
                return Err(drift(source.clone(), RETARGET));
            }
            if node.version.version_start <= current.version.version_start {
                return Err(drifted(
                    source.clone(),
                    CasDriftCause::AnchorDrift,
                    RETARGET,
                ));
            }
        }
    }
    Ok(())
}

/// MIRROR of the adapter's `INGEST_OWNED_OUTBOUND_KINDS` (apply.rs) — the
/// `(edge_family, relation_kind)` pairs a structural re-ingest re-emits from a
/// re-stated node, so the double's readded-open incident gate closes the SAME set the
/// SQLite backend does (DL-43 M4: faithful port mirror). `""` = the family's null
/// verb. Kept as a parallel literal because `hylla-test-support` cannot see the
/// adapter's private const; the D-group edge-owner column removes both copies (see
/// open_questions). `(DependsOn,"depends_on")` = within-corpus lockfile dep edges
/// (hylla-deps `nav.rs`, folded into the SAME evicting apply): a cargo-update
/// re-ingest re-states `deps.Package` X but drops X→Y-old (fixB4). MUST stay
/// byte-identical to the adapter const — the apply.rs rustdoc carries the exhaustive
/// IN/EXCLUDED classification + maintenance invariant.
const INGEST_OWNED_OUTBOUND_KINDS_MIRROR: &[(EdgeFamily, &str)] = &[
    (EdgeFamily::Contains, ""),
    (EdgeFamily::DependsOn, "imports"),
    (EdgeFamily::DependsOn, "references"),
    (EdgeFamily::DependsOn, "calls"),
    (EdgeFamily::DependsOn, "implements"),
    (EdgeFamily::DependsOn, "re-exports"),
    (EdgeFamily::DependsOn, "depends_on"),
];

/// True when `edge`'s kind is one the structural-ingest surface owns + re-emits —
/// the double's readded-open outbound ownership gate (fixB QA-MAJOR). A
/// cross-surface edge (concept `expresses`, retraction, rename alias) returns
/// `false` and survives a re-ingest of its `from` node.
fn ingest_owns_outbound_kind(edge: &Edge) -> bool {
    let rk = edge.relation_kind.as_deref().unwrap_or("");
    INGEST_OWNED_OUTBOUND_KINDS_MIRROR
        .iter()
        .any(|&(fam, kind)| fam == edge.edge_family && kind == rk)
}

/// Stages an eviction against the SCRATCH node/edge stores (AF7(a)/(b)/(e), WG1),
/// mirroring the SQLite adapter's `evict_paths` + `close_incident_edges`: closes
/// the open NODE windows under each evicted `file_path` AND the incident EDGE
/// windows anchored to those retired nodes. Per-row + forward-only-guarded (a
/// backward close is a TYPED `Backend`-wrapped reject, never a corrupt window); an
/// identity/edge the batch RE-ADDS is skipped (its own `stage_node`/`stage_edge`
/// owns the window close, so a heterogeneous batch never overlaps). A SAME-START
/// restatement (open row and restated row share `version_start`) also skips the
/// evict-close (M-D1 m1) — the in-place upsert owns it and a `close(c2)` on
/// `open(c2)` would false-reject the shape the no-evict path accepts. A node the
/// EVICTING batch RE-STATES OPEN (present at HEAD) seeds the incident-edge close
/// on its OUTBOUND endpoint ONLY — BY NODE IDENTITY, never by locator/file_path
/// presence (fixB P1a: locator-less `file.Source` nodes must seed too) — and ONLY
/// for edge kinds the structural-ingest surface owns
/// ([`ingest_owns_outbound_kind`], mirror of the adapter's
/// `INGEST_OWNED_OUTBOUND_KINDS` — fixB / sol-d1-1 + QA-MAJOR): its
/// DROPPED ingest-owned outbound edges close, while an inbound edge a sibling file
/// declares OR a cross-surface edge (concept `expresses`) survives. Returns the
/// window count closed.
fn stage_evictions(
    rows: &mut [StoredRow],
    edges: &mut [StoredEdge],
    cs: &ChangeSet,
    version: Snapshot,
) -> Result<u64, StorageError> {
    use std::collections::BTreeSet;

    let mut closed = 0u64;
    // OUTCOME-AWARE (F-D1-2 item 2): only a batch row RE-OPENING the identity (an
    // OPEN window) is `stage_node`'s to close; a pre-CLOSED-window row re-states
    // history without re-opening HEAD, so it must NOT suppress the evict-close of
    // the prior open window (mirror of the SQLite adapter's `evict_paths`).
    let readded_open: BTreeSet<&NodeId> = cs
        .nodes
        .iter()
        .filter(|n| n.version.version_end.is_none())
        .map(|n| &n.core.id)
        .collect();
    // DL-63 ruling 2: an identity the batch RE-STATES with a pre-closed window
    // closes its prior open window at THAT row's `version_start` (adjacent, never
    // overlapping), not the batch MAX; every other retired identity closes at MAX.
    // Ruling 1 rejects duplicate identities, so first-wins is unambiguous.
    let mut restated_close: std::collections::BTreeMap<&NodeId, Snapshot> =
        std::collections::BTreeMap::new();
    for n in &cs.nodes {
        if n.version.version_end.is_some() {
            restated_close
                .entry(&n.core.id)
                .or_insert(n.version.version_start);
        }
    }
    let mut evicted: BTreeSet<NodeId> = BTreeSet::new();
    // Identities the EVICTING batch re-states OPEN (present at HEAD) — seed the
    // OUTBOUND-only incident close BY NODE IDENTITY, never by locator/file_path
    // presence (fixB P1a, mirror of the adapter's `evict_paths`): production
    // `file.Source`/anchor/cross-file nodes are locator-less, so path-keyed
    // seeding never saw them and their dropped ingest-owned outbound edges
    // stayed open. Gated on the eviction declaration — a non-evicting batch is
    // an incremental write and must never retire non-restated edges.
    let readded_present: BTreeSet<NodeId> = if cs.evict_file_paths.is_empty() {
        BTreeSet::new()
    } else {
        readded_open.iter().map(|id| (*id).clone()).collect()
    };

    for path in &cs.evict_file_paths {
        for row in rows.iter_mut() {
            // Scope-FILTERED (F-D1 M4): mirror the adapter's
            // `scope_kind = ? AND artifact_id = ? AND branch = ?` WHERE clause
            // (apply.rs `evict_paths`). Without it, evicting a path under scope A
            // would close a same-`file_path` open row under scope B — a
            // cross-scope over-close the SQLite backend never performs.
            let is_under_path = row.node.version.is_open()
                && row.node.core.scope == cs.scope
                && row.node.core.locator.as_ref().map(|l| l.file_path.as_str())
                    == Some(path.as_str());
            if !is_under_path {
                continue;
            }
            let id = row.node.core.id.clone();
            if readded_open.contains(&id) {
                // `stage_node` owns closing its prior NODE window; its DROPPED
                // outbound edges close via the identity-seeded `readded_present`
                // probe (fixB P1a — seeded above from the batch, no path-keyed
                // insert here).
                continue;
            }
            let close_at = restated_close.get(&id).copied().unwrap_or(version);
            // Same-start restatement (M-D1 m1): open row and restated row share
            // `version_start`, so there is no forward window to close — `stage_node`'s
            // in-place upsert rewrites the row to its pre-closed shape. `close(c2)` on
            // `open(c2)` here would false-reject a shape the no-evict path accepts.
            // Skip the close but still mark the identity retired so its OTHER incident
            // edges close (mirror of the adapter's `evict_paths`).
            if close_at == row.node.version.version_start {
                evicted.insert(id);
                continue;
            }
            let closed_window = row.node.version.close(close_at).map_err(|_| {
                StorageError::Backend(Box::new(NotForwardError {
                    id: id.clone(),
                    attempted: close_at.value(),
                    current: row.node.version.version_start.value(),
                }))
            })?;
            row.node.version = closed_window;
            closed += 1;
            evicted.insert(id);
        }
    }

    if !evicted.is_empty() || !readded_present.is_empty() {
        for edge_row in edges.iter_mut() {
            // Scope-FILTERED (F-D1 M4): the adapter's `close_incident_edges` scopes
            // its open-edge lookup to the batch scope; the incident set already
            // comes from scope-filtered evicted nodes, but guard the edge scope too
            // so a cross-scope edge sharing an endpoint id can never be over-closed.
            if !edge_row.edge.version.is_open() || edge_row.edge.scope != cs.scope {
                continue;
            }
            // RETIRED (absent) node → incident on EITHER endpoint at ANY
            // provenance (every incident edge dangles); RE-ADDED (present) node →
            // incident on the OUTBOUND (`from`) endpoint ONLY, AND only for edge
            // kinds the structural-ingest surface OWNS (fixB QA-MAJOR ownership
            // gate, mirror of the adapter's `INGEST_OWNED_OUTBOUND_KINDS`): a
            // cross-surface edge (concept `expresses`) from a kept node is NOT a
            // drop and must survive; an inbound edge a sibling file declares
            // likewise survives.
            let retired_incident =
                evicted.contains(&edge_row.edge.from) || evicted.contains(&edge_row.edge.to);
            let readded_incident = readded_present.contains(&edge_row.edge.from)
                && ingest_owns_outbound_kind(&edge_row.edge);
            if !retired_incident && !readded_incident {
                continue;
            }
            // OUTCOME-AWARE (F-D1-2 item 2): only an OPEN-window batch edge
            // re-opens HEAD and owns its own close; a pre-CLOSED-window edge row
            // must not suppress the incident-edge evict-close.
            if cs
                .edges
                .iter()
                .any(|e| e.version.version_end.is_none() && edge_identity_eq(e, &edge_row.edge))
            {
                continue;
            }
            // DL-63 ruling 2: a pre-CLOSED-window edge restatement closes the stale
            // open incident edge at THAT row's `version_start` (adjacent, never
            // overlapping); every other incident edge closes at the batch MAX.
            let close_at = cs
                .edges
                .iter()
                .find(|e| e.version.version_end.is_some() && edge_identity_eq(e, &edge_row.edge))
                .map(|e| e.version.version_start)
                .unwrap_or(version);
            // Same-start edge restatement (M-D1 m1): `stage_edge`'s in-place upsert
            // owns the row; no forward window to close (would false-reject), mirror of
            // the adapter's `close_incident_edges` skip.
            if close_at == edge_row.edge.version.version_start {
                continue;
            }
            let closed_window = edge_row.edge.version.close(close_at).map_err(|_| {
                StorageError::Backend(Box::new(NotForwardError {
                    id: edge_row.edge.from.clone(),
                    attempted: close_at.value(),
                    current: edge_row.edge.version.version_start.value(),
                }))
            })?;
            edge_row.edge.version = closed_window;
            closed += 1;
        }
    }
    Ok(closed)
}

impl InMemoryStorage {
    fn new() -> Self {
        Self::default()
    }

    /// Encodes a row's `seq` as the opaque cursor token.
    fn cursor_for(seq: u64) -> Cursor {
        Cursor::new(seq.to_string())
    }

    /// Decodes a cursor produced by [`Self::cursor_for`] back into `seq`.
    ///
    /// # Panics
    /// Panics on a cursor this adapter did not produce — acceptable for a
    /// test-only in-memory backend where every caller is this crate's own
    /// suite, which never hands back a foreign token.
    fn seq_from_cursor(c: &Cursor) -> u64 {
        c.as_str()
            .parse()
            .expect("self-test cursor is always a decimal seq")
    }

    /// Rows in `q`'s result set, sorted by insertion order (the stable
    /// pagination order this backend guarantees).
    fn matching_rows(inner: &Inner, q: &NodeQuery) -> Vec<StoredRow> {
        let mut matched: Vec<StoredRow> = inner
            .rows
            .iter()
            .filter(|row| {
                if let Some(scope) = &q.scope
                    && &row.node.core.scope != scope
                {
                    return false;
                }
                if !q.kinds.is_empty() && !q.kinds.contains(&row.node.core.kind) {
                    return false;
                }
                // Mirror the real adapter's `push_snapshot_predicate`: HEAD =
                // open window; `At` = point-in-time containment; the four
                // inequalities compare the row's `version_start` birth clock AND
                // are restricted to COMMITTED-band rows (`version_start % SCALE
                // == 0`, `push_committed_only` in the SQLite adapter) so in-flight
                // GDD working-band edits never leak into a release-range/history
                // read. Only the EXACT `At(v)` skips the committed-only guard, so
                // a GDD session still reads its own working snapshot back.
                let committed_only = row.node.version.version_start.is_committed();
                match q.snapshot {
                    None => row.node.version.is_open(),
                    Some(SnapshotPredicate::At(v)) => row.node.version.contains(v),
                    Some(SnapshotPredicate::Before(v)) => {
                        committed_only && row.node.version.version_start < v
                    }
                    Some(SnapshotPredicate::AtOrBefore(v)) => {
                        committed_only && row.node.version.version_start <= v
                    }
                    Some(SnapshotPredicate::After(v)) => {
                        committed_only && row.node.version.version_start > v
                    }
                    Some(SnapshotPredicate::AtOrAfter(v)) => {
                        committed_only && row.node.version.version_start >= v
                    }
                }
            })
            .cloned()
            .collect();
        matched.sort_by_key(|row| row.seq);
        matched
    }

    /// Edge counterpart of [`Self::matching_rows`] (J4): applies `q`'s
    /// scope/endpoint/kind/snapshot filters with the SAME predicate semantics —
    /// HEAD = open window; `At` = point-in-time containment; the four
    /// inequalities compare `version_start` and are committed-band-only. Kind
    /// filters on the edge's semantic label ([`Edge::label`]), matching the
    /// adapter's `COALESCE(NULLIF(relation_kind,''), edge_family)`.
    fn matching_edges(inner: &Inner, q: &EdgeQuery) -> Vec<StoredEdge> {
        let mut matched: Vec<StoredEdge> = inner
            .edges
            .iter()
            .filter(|row| {
                if let Some(scope) = &q.scope
                    && &row.edge.scope != scope
                {
                    return false;
                }
                if let Some(from) = &q.from
                    && &row.edge.from != from
                {
                    return false;
                }
                if let Some(to) = &q.to
                    && &row.edge.to != to
                {
                    return false;
                }
                if !q.kinds.is_empty() && !q.kinds.iter().any(|k| k.as_str() == row.edge.label()) {
                    return false;
                }
                let committed_only = row.edge.version.version_start.is_committed();
                match q.snapshot {
                    None => row.edge.version.is_open(),
                    Some(SnapshotPredicate::At(v)) => row.edge.version.contains(v),
                    Some(SnapshotPredicate::Before(v)) => {
                        committed_only && row.edge.version.version_start < v
                    }
                    Some(SnapshotPredicate::AtOrBefore(v)) => {
                        committed_only && row.edge.version.version_start <= v
                    }
                    Some(SnapshotPredicate::After(v)) => {
                        committed_only && row.edge.version.version_start > v
                    }
                    Some(SnapshotPredicate::AtOrAfter(v)) => {
                        committed_only && row.edge.version.version_start >= v
                    }
                }
            })
            .cloned()
            .collect();
        matched.sort_by_key(|row| row.seq);
        matched
    }
}

/// The forward-only window-close write body shared by [`InMemoryStorage::apply`]
/// and [`InMemoryStorage::apply_cas`], run against an already-locked [`Inner`].
/// Extracting it lets `apply_cas` hold ONE guard across gate + graft + write
/// (DL-46.5 axis 3 — no TOCTOU window between the CAS check and the write that a
/// second lock-and-apply would reopen).
///
/// STAGED all-or-nothing (J3): every mutation lands in SCRATCH copies of the
/// node/edge stores; they are swapped back into `inner` ONLY after the whole
/// batch succeeds. On ANY typed reject (forward-only, scope) the scratch copies
/// are dropped and `inner` is byte-identical to the pre-call state — the atomic
/// `apply(ChangeSet)` contract the SQLite adapter gets for free from a rolled-back
/// transaction. Edges flow through the SAME close/upsert/forward-only path as
/// nodes (J4 — previously `cs.edges` was scope-checked then silently dropped, a
/// "FULL mirror" violation).
/// First GDD working-band snapshot among `cs`'s node/edge window ENDS (K1
/// probe5): scans `version_start` AND `version_end` of every node and edge,
/// returning the offending `i64` value. Byte-mirrors the SQLite adapter's
/// `reject_working_band` flatten — a committed `version_start` closed INTO the
/// working band (`version_end % SCALE != 0`) is the reconcile-RESURRECTION shape
/// the old `version_start`-only scan let slip. A working band is `>= SCALE` and
/// off a committed `SCALE` boundary (`% SCALE != 0`).
fn working_band_offender(cs: &ChangeSet) -> Option<i64> {
    let node_snaps = cs
        .nodes
        .iter()
        .flat_map(|n| std::iter::once(n.version.version_start).chain(n.version.version_end));
    let edge_snaps = cs
        .edges
        .iter()
        .flat_map(|e| std::iter::once(e.version.version_start).chain(e.version.version_end));
    node_snaps
        .chain(edge_snaps)
        .find(|s| is_gdd_working_band(*s))
        .map(|s| s.value())
}

/// The adapter's `is_gdd_working_band`: `>= SCALE` and off a committed `SCALE`
/// boundary. Factored so every arm of the double tests the SAME predicate —
/// a per-arm copy is how the two backends drift apart on which snapshots count.
fn is_gdd_working_band(s: Snapshot) -> bool {
    s.value() >= Snapshot::SCALE && s.value() % Snapshot::SCALE != 0
}

/// The adapter's `validate_create_group_batch`: every member open, committed,
/// non-blank and at the gated member's `version_start` with every edge; every
/// edge open and sourced at a member; the gated node among them; no eviction.
fn validate_create_group_batch(cs: &ChangeSet, gated: &NodeId) -> Result<(), StorageError> {
    let malformed = |detail: String| {
        Err(StorageError::CasDrift {
            id: gated.clone(),
            cause: CasDriftCause::MalformedIntent,
            detail,
        })
    };
    if !cs.evict_file_paths.is_empty() {
        return malformed("CreateGroup batch carries evict_file_paths".to_string());
    }
    let Some(created_at) = cs
        .nodes
        .iter()
        .find(|n| n.core.id == *gated)
        .map(|n| n.version.version_start)
    else {
        return malformed("CreateGroup batch does not contain the gated node".to_string());
    };
    if is_gdd_working_band(created_at) {
        return malformed("CreateGroup nodes must use a committed version_start".to_string());
    }
    for node in &cs.nodes {
        if node.version.version_start != created_at || node.version.version_end.is_some() {
            return malformed(format!(
                "CreateGroup node {} must be open at the group's version_start",
                node.core.id.as_str()
            ));
        }
        if node
            .core
            .content
            .as_deref()
            .is_none_or(|content| content.trim().is_empty())
        {
            return malformed(format!(
                "CreateGroup node {} content must be non-blank",
                node.core.id.as_str()
            ));
        }
    }
    if let Some(edge) = cs.edges.iter().find(|edge| {
        edge.version.version_end.is_some()
            || edge.version.version_start != created_at
            || !cs.nodes.iter().any(|n| n.core.id == edge.from)
    }) {
        return malformed(format!(
            "CreateGroup edge {} -> {} must be an open edge FROM a created node at its version_start",
            edge.from.as_str(),
            edge.to.as_str()
        ));
    }
    Ok(())
}

/// Scope-parity guard (H3, K2): every node/edge must declare the batch's scope,
/// the single-scope invariant the SQLite adapter's `validate_batch` enforces
/// (`SqliteError::ScopeMismatch`, mapped to `Backend`). Factored so BOTH the
/// plain `apply` (via `apply_locked`) AND `apply_cas` can run it in the SAME
/// pre-gate position the adapter does (validate_batch at apply.rs:153, before the
/// CAS gate) — a mixed-scope + stale-CAS batch must reject with the scope class,
/// not the gate's `CasDrift`, on BOTH backends.
fn check_scope_parity(cs: &ChangeSet) -> Result<(), StorageError> {
    for node in &cs.nodes {
        if node.core.scope != cs.scope {
            return Err(StorageError::Backend(Box::new(ScopeMismatchError {
                id: node.core.id.clone(),
            })));
        }
    }
    for edge in &cs.edges {
        if edge.scope != cs.scope {
            return Err(StorageError::Backend(Box::new(ScopeMismatchError {
                id: edge.from.clone(),
            })));
        }
    }
    Ok(())
}

fn apply_locked(inner: &mut Inner, cs: &ChangeSet) -> Result<ApplyReport, StorageError> {
    // Scope parity (H3): checked BEFORE any staging, wrapped in `Backend` exactly
    // as the adapter's `SqliteError::ScopeMismatch` maps. Kept here for the plain
    // `apply` path; `apply_cas` runs the same guard hoisted before its gate (K2).
    check_scope_parity(cs)?;

    // Stage: mutate COPIES so a mid-batch reject never leaves partial writes.
    let mut rows = inner.rows.clone();
    let mut edges = inner.edges.clone();
    let mut next_seq = inner.next_seq;
    let mut windows_closed = 0u64;

    // Eviction version = the batch's own MAX write version (AF7(d) — mirrors the
    // adapter's `validate_batch`): an eviction with no accompanying content has no
    // version to close prior windows at, a LOUD `EvictionRequiresVersion` analog.
    let batch_version = cs
        .nodes
        .iter()
        .map(|n| n.version.version_start)
        .chain(cs.edges.iter().map(|e| e.version.version_start))
        .max();
    if !cs.evict_file_paths.is_empty() && batch_version.is_none() {
        return Err(StorageError::Backend(Box::new(
            EvictionRequiresVersionError,
        )));
    }
    // Evictions stage FIRST (before this batch's own upserts), closing retired
    // node windows + their incident edge windows (WG1 / AF7(a)(b)(e)).
    if let Some(version) = batch_version {
        windows_closed += stage_evictions(&mut rows, &mut edges, cs, version)?;
    }

    for node in &cs.nodes {
        windows_closed += stage_node(&mut rows, &mut next_seq, node)?;
    }
    for edge in &cs.edges {
        windows_closed += stage_edge(&mut edges, &mut next_seq, edge)?;
    }

    // Full-batch success — commit the scratch stores atomically.
    inner.rows = rows;
    inner.edges = edges;
    inner.next_seq = next_seq;

    let mut report = ApplyReport::for_changeset(cs);
    report.windows_closed = windows_closed;
    Ok(report)
}

/// Stages one node into `rows`, mirroring the SQLite adapter's `apply_node`:
/// (1) close any still-open row of this identity whose `version_start` is
/// strictly earlier (forward-only via [`Snapshot::is_forward_from`]; a backward
/// write is a TYPED reject, never a panic that would poison the suite mutex);
/// (2) UPSERT at exactly this `version_start` — replacing IN PLACE any existing
/// row at that PK REGARDLESS of open/closed state (J5c: the adapter's
/// `ON CONFLICT (… version_start) DO UPDATE` keeps ONE row and re-opens a closed
/// one), else pushing a fresh row. Returns 1 if it closed a prior window, else 0.
fn stage_node(
    rows: &mut Vec<StoredRow>,
    next_seq: &mut u64,
    node: &Node,
) -> Result<u64, StorageError> {
    let mut closed = 0u64;
    // (1) close_open_node_window analog: the SINGLE open row for this identity.
    if let Some(idx) = rows.iter().position(|row| {
        row.node.version.is_open()
            && row.node.core.scope == node.core.scope
            && row.node.core.id == node.core.id
    }) {
        let open_start = rows[idx].node.version.version_start;
        let new_start = node.version.version_start;
        if new_start != open_start {
            // Same-version is the idempotent in-place upsert (handled in (2));
            // only a strictly-forward advance closes the prior window, a
            // backward write fails LOUD exactly like the adapter's
            // `SnapshotWindow::close` guard.
            let closed_window = rows[idx].node.version.close(new_start).map_err(|_| {
                StorageError::Backend(Box::new(NotForwardError {
                    id: node.core.id.clone(),
                    attempted: new_start.value(),
                    current: open_start.value(),
                }))
            })?;
            rows[idx].node.version = closed_window;
            closed = 1;
        } else if node.version.version_end.is_some() {
            // SAME `version_start` carrying a `version_end`: the (2) upsert closes
            // the open window in place — a real open→closed transition the count
            // must reflect (NO SILENT CAPS, fixB / sol-d1-8, mirror of the
            // adapter's `close_open_node_window`).
            closed = 1;
        }
    }
    // (2) UPSERT by (scope, id, version_start) regardless of open/closed — the
    // ON CONFLICT DO UPDATE that keeps a single row per PK and re-opens a closed
    // window in place when the incoming row is open (J5c).
    if let Some(idx) = rows.iter().position(|row| {
        row.node.core.scope == node.core.scope
            && row.node.core.id == node.core.id
            && row.node.version.version_start == node.version.version_start
    }) {
        rows[idx].node = node.clone();
    } else {
        let seq = *next_seq;
        *next_seq += 1;
        rows.push(StoredRow {
            seq,
            node: node.clone(),
        });
    }
    Ok(closed)
}

/// Edge counterpart of [`stage_node`] (J4) — identical close/upsert shape keyed
/// on the edge identity tuple `(scope, from, to, edge_family, relation_kind)`
/// instead of a node id, mirroring the adapter's `apply_edge` +
/// `close_open_edge_window`. Returns 1 if it closed a prior edge window, else 0.
fn stage_edge(
    edges: &mut Vec<StoredEdge>,
    next_seq: &mut u64,
    edge: &Edge,
) -> Result<u64, StorageError> {
    let mut closed = 0u64;
    if let Some(idx) = edges
        .iter()
        .position(|row| row.edge.version.is_open() && edge_identity_eq(&row.edge, edge))
    {
        let open_start = edges[idx].edge.version.version_start;
        let new_start = edge.version.version_start;
        if new_start != open_start {
            let closed_window = edges[idx].edge.version.close(new_start).map_err(|_| {
                StorageError::Backend(Box::new(NotForwardError {
                    id: edge.from.clone(),
                    attempted: new_start.value(),
                    current: open_start.value(),
                }))
            })?;
            edges[idx].edge.version = closed_window;
            closed = 1;
        } else if edge.version.version_end.is_some() {
            // SAME `version_start` carrying a `version_end`: the in-place upsert
            // closes the open window — counted (fixB / sol-d1-8, mirror of the
            // adapter's `close_open_edge_window`).
            closed = 1;
        }
    }
    if let Some(idx) = edges.iter().position(|row| {
        edge_identity_eq(&row.edge, edge)
            && row.edge.version.version_start == edge.version.version_start
    }) {
        edges[idx].edge = edge.clone();
    } else {
        let seq = *next_seq;
        *next_seq += 1;
        edges.push(StoredEdge {
            seq,
            edge: edge.clone(),
        });
    }
    Ok(closed)
}

/// `true` when two edges share the ON CONFLICT identity tuple MINUS
/// `version_start` — `(scope, from, to, edge_family, relation_kind)`, exactly the
/// key the SQLite adapter's edge PK collapses on.
fn edge_identity_eq(a: &Edge, b: &Edge) -> bool {
    a.scope == b.scope
        && a.from == b.from
        && a.to == b.to
        && a.edge_family == b.edge_family
        && a.relation_kind == b.relation_kind
}

/// Detects a batch carrying TWO+ rows for ONE node/edge identity (DL-63 ruling 1),
/// mirroring the SQLite adapter's `find_duplicate_identity`: the ordered in-place
/// upsert would clobber, and the `[open, closed]` shape slips the eviction re-add
/// filter (PROBE-D). Returns the first duplicate id (edge names its `from`), or
/// `None`. Both `apply` (→ `DuplicateBatchIdentity`) and `apply_cas`
/// (→ `CasDrift`, the CAS-surface variant callers already branch on) reject on it.
fn find_batch_duplicate(cs: &ChangeSet) -> Option<NodeId> {
    let mut seen = std::collections::BTreeSet::new();
    for node in &cs.nodes {
        if !seen.insert(node.core.id.clone()) {
            return Some(node.core.id.clone());
        }
    }
    let mut seen_edges = std::collections::BTreeSet::new();
    for edge in &cs.edges {
        let key = (
            edge.from.as_str().to_string(),
            edge.to.as_str().to_string(),
            edge.edge_family.as_str().to_string(),
            edge.relation_kind.as_deref().unwrap_or("").to_string(),
        );
        if !seen_edges.insert(key) {
            return Some(edge.from.clone());
        }
    }
    None
}

/// F1 mirror: validate an ArtifactRef-keyed durable-write key. An empty-field
/// `ArtifactRef` (pub-field / serde bypass of `ArtifactRef::new`) is a phantom
/// key; reject through the SAME typed validation path the SQLite adapter uses
/// (`StorageError::Validation` carrying the `ModelError` `new` returns) so a
/// contract case sees ONE typed variant on both backends.
fn validate_artifact_key(r: &ArtifactRef) -> Result<(), StorageError> {
    r.validate()
        .map_err(|e| StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e))))
}

#[async_trait]
impl Storage for InMemoryStorage {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        // Nothing to migrate for an in-process map — schema lifecycle is
        // real backends' concern (tables/FTS5 virtual tables/predicates).
        Ok(())
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        // F1 mirror (close-the-class): an empty-field `r` is a phantom durable
        // key — reject FIRST through the same typed validation path the adapter
        // uses, ZERO writes, so neither backend mints a `("", branch)` row.
        validate_artifact_key(r)?;
        self.inner
            .lock()
            .expect("self-test mutex is never poisoned")
            .artifacts
            .insert(r.clone(), m.clone());
        Ok(())
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.inner
            .lock()
            .expect("self-test mutex is never poisoned")
            .artifacts
            .get(r)
            .cloned()
            .ok_or_else(|| StorageError::ArtifactNotFound(r.clone()))
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        // F1 mirror (close-the-class): an empty-field `r` is a phantom durable key
        // — reject FIRST through the same typed validation path the adapter uses,
        // ZERO effect, so neither backend accepts a `("", branch)` delete.
        validate_artifact_key(r)?;
        self.inner
            .lock()
            .expect("self-test mutex is never poisoned")
            .artifacts
            .remove(r);
        Ok(())
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned")
            .artifacts
            .iter()
            .map(|(r, m)| (r.clone(), m.clone()))
            .collect())
    }

    async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        // DL-79 head-band unify (fork A) MIRROR NOTE: the SQLite adapter's
        // `promote_working` advances `latest_version` to `committed(N+1)` IN-TXN
        // using EXACTLY this monotone band-`CASE` (band compare, not raw MAX).
        // The double needs no `promote_working` override to stay faithful (DL-43
        // M4): it does not back the GDD working band, so it inherits the fail-loud
        // `WorkingAdvanceUnsupported` default and the port-contract promote cases
        // capability-skip it — the column-advance monotone semantics that DO run
        // (here) already match the adapter, so no divergence is introduced.
        //
        // F1 mirror (close-the-class): validate the ArtifactRef key BEFORE the
        // working-band guard, ZERO writes, byte-mirroring the adapter's pre-write
        // reject order so the two backends can never diverge on a phantom key.
        validate_artifact_key(r)?;
        // F-D1 M1: a working-band candidate is a caller bug on EVERY impl — a head
        // advance records committed identity only — rejected LOUD with the typed
        // variant, ZERO writes, byte-mirroring the adapter's pre-write reject so
        // the two backends can never diverge on it.
        let cv = candidate.value();
        if cv >= Snapshot::SCALE && cv % Snapshot::SCALE != 0 {
            return Err(StorageError::ArtifactAdvanceWorkingBand { candidate: cv });
        }
        // AF7(i): ONE lock across read+decision+write makes this atomic — no
        // TOCTOU window a concurrent structural band-advance regresses the head
        // through, faithfully mirroring the adapter's single-statement band-aware
        // upsert (band compare, NOT raw-value MAX — F-D1 M1).
        let mut inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let meta = match inner.artifacts.get(r) {
            Some(m) if m.latest_version.band() >= candidate.band() => m.clone(),
            Some(m) => ArtifactMeta {
                display_name: m.display_name.clone(),
                latest_version: candidate,
                split_label: m.split_label.clone(),
                structural_only: m.structural_only,
            },
            None => ArtifactMeta {
                display_name: r.artifact_id.to_string(),
                latest_version: candidate,
                split_label: None,
                structural_only: false,
            },
        };
        inner.artifacts.insert(r.clone(), meta.clone());
        Ok(meta)
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        // F1 mirror (close-the-class): validate the ArtifactRef key FIRST, ZERO
        // writes, so an empty-field ref never mints a phantom mapping row on
        // either backend.
        validate_artifact_key(r)?;
        // Real write-once semantics (not a stub): a `HashMap::insert` over an
        // existing key would silently overwrite, so occupancy is checked FIRST
        // and a duplicate key fails LOUD with the typed conflict — mirroring
        // the SQLite adapter's `ON CONFLICT DO NOTHING` + zero-affected reject.
        let mut inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let key = (r.clone(), mapping.snapshot.value());
        if inner.snapshot_versions.contains_key(&key) {
            return Err(StorageError::SnapshotVersionConflict {
                artifact: r.clone(),
                snapshot: mapping.snapshot.value(),
            });
        }
        inner.snapshot_versions.insert(key, mapping.clone());
        Ok(())
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let mut rows: Vec<SnapshotVersion> = inner
            .snapshot_versions
            .iter()
            .filter(|((artifact, _), _)| artifact == r)
            .map(|(_, rec)| rec.clone())
            .collect();
        // Ascending by snapshot, matching the SQLite adapter's ORDER BY.
        rows.sort_by_key(|rec| rec.snapshot.value());
        Ok(rows)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        cs.validate()?;
        // Scope parity FIRST (K2 ordering): the SQLite adapter's plain `apply`
        // runs `validate_batch` (which raises `ScopeMismatch`) BEFORE
        // `reject_working_band` (apply.rs:82-83), so a mixed-scope + working-band
        // batch must reject with the SCOPE class (`Backend`), never
        // `WorkingBandApply`, on BOTH backends. Hoisted here so the double byte-
        // mirrors that order — `apply_locked` re-runs the (idempotent) check for
        // the pure-scope path.
        check_scope_parity(&cs)?;
        // DL-63 ruling 1: a duplicate identity in ONE batch is a deterministic
        // caller bug — the ordered in-place upsert clobbers and its `[open,
        // closed]` shape slips the eviction re-add filter (PROBE-D). Reject LOUD
        // with the typed `DuplicateBatchIdentity`, ZERO writes, mirroring the
        // adapter's plain-apply reject (after validate/scope, before working-band,
        // exactly as `find_duplicate_identity` sits after `validate_batch` at
        // apply.rs; distinct from the CAS surface's CasDrift).
        if let Some(id) = find_batch_duplicate(&cs) {
            return Err(StorageError::DuplicateBatchIdentity {
                id,
                detail: "apply batch carries multiple rows for one identity".to_string(),
            });
        }
        // Working-band guard (H4 + K1 probe5): the general write unit must NOT
        // land a GDD working-band row — it is the residue `reconcile_working_band`
        // sweeps, so accepting it is silent data loss. Mirrors the SQLite adapter's
        // `reject_working_band` at apply.rs: scans BOTH window ends of every
        // node/edge, so a committed `version_start` closed INTO the working band
        // (`version_end % SCALE != 0`, the row reconcile RESURRECTS) rejects too.
        // Working-band writes go through `advance_working`, never `apply`.
        if let Some(bad) = working_band_offender(&cs) {
            return Err(StorageError::WorkingBandApply { version_start: bad });
        }
        let mut inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        apply_locked(&mut inner, &cs)
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        use hylla_storage::CasIntent;
        use hylla_storage::traits::InitializeContentExpected;

        let mut cs = cs;
        cs.validate()?;

        // Scope parity hoisted BEFORE the gate (K2): the adapter's `validate_batch`
        // (apply.rs:153) rejects a foreign-scope node/edge before any CAS gate, so a
        // mixed-scope + stale-CAS batch must reject with the scope class here too,
        // not the gate's `CasDrift`. `apply_locked` keeps its own copy for plain
        // `apply`; running it here matches the adapter's pre-gate ordering exactly.
        check_scope_parity(&cs)?;

        // DL-63 ruling 3 (error-precedence parity): the SQLite adapter's
        // `apply_cas` runs `validate_batch` FIRST (apply.rs:153), which raises
        // `EvictionRequiresVersion` for an empty-content eviction batch (evict
        // paths non-empty, zero nodes/edges) BEFORE the gate. The double gated
        // first and surfaced `CasDrift` (missing gated node) — a variant
        // divergence. Run the same check here, at validate order, wrapped in
        // `Backend` exactly as `EvictionRequiresVersion` maps at the port, so an
        // empty-content eviction CAS yields the SAME typed variant on both.
        let batch_version = cs
            .nodes
            .iter()
            .map(|n| n.version.version_start)
            .chain(cs.edges.iter().map(|e| e.version.version_start))
            .max();
        if !cs.evict_file_paths.is_empty() && batch_version.is_none() {
            return Err(StorageError::Backend(Box::new(
                EvictionRequiresVersionError,
            )));
        }

        // H1/J1 (runtime-proven BLOCKER): a CAS batch carrying TWO rows for one
        // node/edge identity is a caller bug — `apply_locked`'s ordered
        // same-`version_start` upsert would silently in-place clobber the
        // CAS-anchored row (the `[thing@v2 open, thing@v2 closed@v3]` counterexample
        // lands the identity dead). Reject BOTH intents up-front, mirroring the
        // adapter's `find_duplicate_identity` (surfaced as `CasDrift` on the CAS
        // surface), before any gate/graft/write.
        if let Some(id) = find_batch_duplicate(&cs) {
            return Err(StorageError::CasDrift {
                id,
                cause: CasDriftCause::MalformedIntent,
                detail: "apply_cas batch carries multiple rows for one identity".to_string(),
            });
        }

        if let CasIntent::InitializeContent { expected } = &expect.intent {
            if !cs.evict_file_paths.is_empty() {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent batch carries evict_file_paths".to_string(),
                });
            }
            if !cs.edges.is_empty() && *expected != InitializeContentExpected::Missing {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent carries edges only when creating (expected Missing)"
                        .to_string(),
                });
            }
            if cs.nodes.len() != 1 || cs.nodes[0].core.id != expect.node_id {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent batch must contain exactly the one CAS-target node"
                        .to_string(),
                });
            }
            if cs.nodes[0]
                .core
                .content
                .as_deref()
                .is_none_or(|content| content.trim().is_empty())
            {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent target content must be non-blank".to_string(),
                });
            }
            if cs.nodes[0].version.version_end.is_some() {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent target payload must be open".to_string(),
                });
            }
            let start = cs.nodes[0].version.version_start.value();
            if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent target payload must use a committed version_start"
                        .to_string(),
                });
            }
            let created_at = cs.nodes[0].version.version_start;
            if let Some(edge) = cs.edges.iter().find(|edge| {
                edge.from != expect.node_id
                    || edge.version.version_end.is_some()
                    || edge.version.version_start != created_at
            }) {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: format!(
                        "InitializeContent edge {} -> {} must be an open edge FROM the created node at its version_start",
                        edge.from.as_str(),
                        edge.to.as_str()
                    ),
                });
            }
        }

        if let CasIntent::CreateGroup = &expect.intent {
            validate_create_group_batch(&cs, &expect.node_id)?;
        }

        // Pre-transaction fail-loud guards mirroring the SQLite adapter (DL-46.5,
        // making this double a FULL mirror):
        if let CasIntent::VeracityWrite { anchors } = &expect.intent {
            // (0) anchor-map completeness (G1): an EMPTY map gates nothing, and a
            //     map OMITTING the gated root would leave its veracity ungated /
            //     silently grafted away — both LOUD rejects, mirroring the adapter.
            if anchors.is_empty() {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "VeracityWrite anchors map is empty".to_string(),
                });
            }
            if !anchors.contains_key(&expect.node_id) {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "VeracityWrite anchors map omits the gated node_id".to_string(),
                });
            }
            // J2: eviction is unanchored destructive re-ingest machinery — it has
            // no place in a veracity CAS. Reject LOUD, mirroring the adapter.
            if !cs.evict_file_paths.is_empty() {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "VeracityWrite batch carries evict_file_paths".to_string(),
                });
            }
            // (a) working-band reject — a VeracityWrite targets a COMMITTED paper
            //     root, so a working-band snapshot (N*SCALE + seq, seq>0) is a
            //     caller bug `reconcile` would destroy (MAJOR-2). Scans BOTH window
            //     ends of every node/edge like the adapter's reject_working_band
            //     (K1 probe5: a committed start closed into the working band is the
            //     reconcile-RESURRECTION shape), and raises the typed
            //     WorkingBandApply variant, not a Backend-wrapped stand-in (G2 —
            //     the double must match the adapter's typed reject exactly).
            if let Some(bad) = working_band_offender(&cs) {
                return Err(StorageError::WorkingBandApply { version_start: bad });
            }
            // (b) advance requirement (DL-46.3): every anchored node's batch row
            //     must strictly advance past its anchor, must be PRESENT, and must
            //     land OPEN at HEAD (G4 — a closed window is a silent eviction).
            for (id, anchor) in anchors {
                let Some(node) = cs.nodes.iter().find(|n| &n.core.id == id) else {
                    return Err(StorageError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::MalformedIntent,
                        detail: "veracity anchor names a node absent from the batch".to_string(),
                    });
                };
                if node.version.version_end.is_some() {
                    return Err(StorageError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::MalformedIntent,
                        detail: "veracity write batch row is closed but must land open at HEAD"
                            .to_string(),
                    });
                }
                if node.version.version_start <= anchor.expected_version_start {
                    return Err(StorageError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::MalformedIntent,
                        detail: "veracity write must advance version_start".to_string(),
                    });
                }
            }
        }
        if let CasIntent::ConceptMutation {
            anchors,
            retirements,
            mint,
        } = &expect.intent
        {
            validate_concept_mutation_batch(
                &cs,
                &expect.node_id,
                anchors,
                retirements,
                mint.as_deref(),
            )?;
        }
        // EnrichmentSubmit pre-transaction vocabulary + payload guards, mirroring
        // the adapter's `validate_enrichment_submit_batch` (E4C-1B1E unit A):
        // artifact-scoped, eviction-free, edge-free, exactly the one open
        // committed target IN PLACE at `expect.expected_version_start` with a
        // matching `content_fingerprint`, and an `Enriched`, non-`review_due`
        // enrichment whose `review_pass` is exactly one past the expected prior.
        if let CasIntent::EnrichmentSubmit {
            expected_content_fingerprint,
            expected_prior_enrichment,
            ..
        } = &expect.intent
        {
            let drift = |detail: &str| StorageError::CasDrift {
                id: expect.node_id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: detail.to_string(),
            };
            if !matches!(cs.scope, Scope::Artifact(_)) {
                return Err(drift("EnrichmentSubmit requires an artifact-scoped batch"));
            }
            if !cs.evict_file_paths.is_empty() {
                return Err(drift("EnrichmentSubmit batch carries evict_file_paths"));
            }
            if !cs.edges.is_empty() {
                return Err(drift("EnrichmentSubmit batch carries edges"));
            }
            if cs.nodes.len() != 1 || cs.nodes[0].core.id != expect.node_id {
                return Err(drift(
                    "EnrichmentSubmit batch must contain exactly the one CAS-target node",
                ));
            }
            let target = &cs.nodes[0];
            // BOTH window ends scanned (K1), and the offending bound is NAMED:
            // the detail sends its reader to a schema column, so labelling an
            // end offender with the START bound points at a column that did not
            // collide. A working stamp HERE is a CLOBBER, not a mis-routed
            // mint: a session moved the target under a submit already in
            // flight. The submitter holds no session authority and can act
            // only on the remedy, so the double renders the PORT's vocabulary —
            // remedy and bound label both — or it is not a faithful mirror. A
            // hand-written label would render the same bytes and PASS the
            // contract case; what forbids it is the source scan in
            // `clobber_details_take_their_bound_label_from_the_port`.
            for (end, snapshot) in
                std::iter::once((WindowBound::Start, target.version.version_start))
                    .chain(target.version.version_end.map(|s| (WindowBound::End, s)))
            {
                if is_gdd_working_band(snapshot) {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::WorkingBandClobber {
                            remedy: ClobberRemedy::EnrichmentSubmit,
                        },
                        detail: format!(
                            "enrichment submit payload would close a LIVE GDD working open row \
                             ({end} {}) into the committed band — a committed apply must not \
                             clobber an in-flight edit (advance_working/promote_working own the \
                             working band). {REMEDY_MARKER} {}.",
                            snapshot.value(),
                            ClobberRemedy::EnrichmentSubmit
                        ),
                    });
                }
            }
            if target.version.version_end.is_some() {
                return Err(drift(
                    "EnrichmentSubmit target payload must be an open window",
                ));
            }
            if target.version.version_start != expect.expected_version_start {
                return Err(drift(
                    "EnrichmentSubmit target payload must write in place at expect.expected_version_start",
                ));
            }
            if target.core.content_fingerprint() != *expected_content_fingerprint {
                return Err(drift(
                    "EnrichmentSubmit target payload content_fingerprint does not match the expected anchor",
                ));
            }
            let Some(enrichment) = target.enrichment.as_ref() else {
                return Err(drift(
                    "EnrichmentSubmit target must carry the submitted enrichment",
                ));
            };
            if enrichment.status != EnrichmentStatus::Enriched {
                return Err(drift(
                    "EnrichmentSubmit target enrichment must have status Enriched",
                ));
            }
            if enrichment.review_due {
                return Err(drift(
                    "EnrichmentSubmit target enrichment must not be review_due",
                ));
            }
            let prior_pass = expected_prior_enrichment
                .as_ref()
                .map_or(0, |p| p.review_pass);
            let Some(expected_pass) = prior_pass.checked_add(1) else {
                return Err(drift(
                    "EnrichmentSubmit review_pass would overflow past the prior pass",
                ));
            };
            if enrichment.review_pass != expected_pass {
                return Err(drift(
                    "EnrichmentSubmit review_pass must be exactly one past the expected prior pass",
                ));
            }
        }
        // Retire's batch shape, mirroring the adapter's `validate_retire_batch`.
        if let CasIntent::Retire { anchors } = &expect.intent {
            let malformed = |id: &NodeId, detail: &str| StorageError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: detail.to_string(),
            };
            if !anchors.contains_key(&expect.node_id) {
                return Err(malformed(
                    &expect.node_id,
                    "Retire anchors map omits the gated node_id",
                ));
            }
            if !cs.evict_file_paths.is_empty() {
                return Err(malformed(
                    &expect.node_id,
                    "Retire batch carries evict_file_paths",
                ));
            }
            if let Some(bad) = working_band_offender(&cs) {
                return Err(StorageError::WorkingBandApply { version_start: bad });
            }
            for node in &cs.nodes {
                let Some(anchor) = anchors.get(&node.core.id) else {
                    return Err(malformed(
                        &node.core.id,
                        "Retire batch carries a node it does not anchor",
                    ));
                };
                if node.version.version_end.is_none()
                    || node.version.version_start != anchor.expected_version_start
                {
                    return Err(malformed(
                        &node.core.id,
                        "Retire node row must close the anchored window",
                    ));
                }
            }
            if let Some(missing) = anchors
                .keys()
                .find(|id| !cs.nodes.iter().any(|n| &n.core.id == *id))
            {
                return Err(malformed(
                    missing,
                    "Retire batch omits an anchored node's close",
                ));
            }
            if cs.edges.iter().any(|edge| {
                edge.version.version_end.is_none()
                    || !(anchors.contains_key(&edge.from) || anchors.contains_key(&edge.to))
            }) {
                return Err(malformed(
                    &expect.node_id,
                    "Retire edge must be a close touching an anchored node",
                ));
            }
        }

        // AF7(c) + W11-5e (DL-77): the Structural arm exempts working-band node
        // OPENs (legit GDD first-edit mint) but rejects two illegal input classes,
        // in the SAME ORDER as the adapter (apply.rs:246-247) so the compound
        // offender's typed variant matches byte-for-byte:
        //   1. a caller-supplied working-band node CLOSE (`version_end` in a
        //      working band) — the sol_b eviction-loss / sol_d resurrection door;
        //      minted only by the coordinator's close legs, never a caller payload.
        //      Surfaced as `CasDrift` naming the node (adapter's
        //      `reject_structural_pre_closed_working_end`).
        //   2. a working-band EDGE (start OR end) — edges have no working residue,
        //      so one would strand forever (promote/reconcile touch only nodes).
        //      Surfaced as `WorkingBandApply` (adapter's `reject_working_band_edges`).
        // Node arm runs FIRST: a batch carrying BOTH a working-end node AND a
        // working-band edge yields `CasDrift` (guard order), never `WorkingBandApply`
        // — both reject zero-write either way (NIT, DL-78).
        if let CasIntent::Structural { .. } = &expect.intent {
            if let Some(id) = working_band_node_end_offender(&cs) {
                return Err(StorageError::CasDrift {
                    id,
                    cause: CasDriftCause::WorkingBandAuthority,
                    detail: "Structural CAS carries a caller NODE closed into a GDD working band \
                             — a working-band close is minted only by the coordinator's generated \
                             close legs or advance_working_set, never a caller payload (the sol_b \
                             eviction-loss / sol_d resurrection door)"
                        .to_string(),
                });
            }
            if let Some(bad) = working_band_edge_offender(&cs) {
                return Err(StorageError::WorkingBandApply { version_start: bad });
            }
        }

        // (c) batch-must-contain-gated-node (both intents).
        if !matches!(&expect.intent, CasIntent::ConceptMutation { .. })
            && !cs.nodes.iter().any(|n| n.core.id == expect.node_id)
        {
            return Err(StorageError::CasDrift {
                id: expect.node_id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: "changeset does not contain the CAS-expected node".to_string(),
            });
        }

        // ONE guard held across gate + graft + write (DL-46.5 axis 3): dropping
        // it and re-locking in a separate `apply` would reopen a TOCTOU window a
        // real single-writer transaction closes.
        let mut inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");

        // Gate — intent-selected, mirroring the SQLite adapter (M4). `Structural`
        // checks ONE node on version_start + `region_hash`; `VeracityWrite` checks
        // EVERY anchored node in the map on version_start + `content_fingerprint`
        // (DL-46.1), any drifted OR absent open row a LOUD `CasDrift`.
        //
        // The lookup is SCOPE-FILTERED (G3a — mirrors the adapter's open_cas_row
        // scope_kind/artifact_id/branch filter) and DUPLICATE-DETECTING (G3b — a
        // second open row for one identity is corrupt lineage, LOUD like the
        // adapter, never a CAS against an arbitrary one).
        let cs_scope = cs.scope.clone();
        let open_row_in =
            |inner: &Inner, scope: &Scope, id: &NodeId| -> Result<Option<Node>, StorageError> {
                let mut matches = inner.rows.iter().filter(|row| {
                    row.node.version.is_open()
                        && &row.node.core.scope == scope
                        && &row.node.core.id == id
                });
                let first = matches.next().map(|row| row.node.clone());
                if first.is_some() && matches.next().is_some() {
                    return Err(StorageError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::CorruptHistory,
                        detail: "multiple open rows for identity (corrupt version lineage)"
                            .to_string(),
                    });
                }
                Ok(first)
            };
        let open_row = |inner: &Inner, id: &NodeId| open_row_in(inner, &cs_scope, id);
        match &expect.intent {
            CasIntent::InitializeContent { expected } => {
                let mut physical_rows = 0_u64;
                let mut current_open: Option<Node> = None;
                for stored in inner.rows.iter().filter(|stored| {
                    stored.node.core.scope == cs_scope && stored.node.core.id == expect.node_id
                }) {
                    physical_rows += 1;
                    if stored.node.version.is_open() {
                        if current_open.is_some() {
                            return Err(StorageError::CasDrift {
                                id: expect.node_id.clone(),
                                cause: CasDriftCause::CorruptHistory,
                                detail: "multiple open rows for identity (corrupt version lineage)"
                                    .to_string(),
                            });
                        }
                        current_open = Some(stored.node.clone());
                    }
                }

                if *expected == InitializeContentExpected::Missing {
                    if physical_rows != 0 {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: format!(
                                "InitializeContent expected physical absence but found {physical_rows} physical row(s), including closed history"
                            ),
                        });
                    }
                    if !cs.edges.is_empty()
                        && inner.edges.iter().any(|stored| {
                            stored.edge.scope == cs_scope && stored.edge.from == expect.node_id
                        })
                    {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail:
                                "InitializeContent expected no edge sourced at the created node"
                                    .to_string(),
                        });
                    }
                    for edge in cs.edges.iter().filter(|edge| edge.to != expect.node_id) {
                        if open_row(&inner, &edge.to)?.is_none() {
                            return Err(StorageError::CasDrift {
                                id: edge.to.clone(),
                                cause: CasDriftCause::TargetAbsent,
                                detail: "InitializeContent edge targets a node with no open row"
                                    .to_string(),
                            });
                        }
                    }
                } else {
                    let Some(row) = current_open else {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::TargetAbsent,
                            detail: "InitializeContent expected a blank open row but found only closed history or physical absence".to_string(),
                        });
                    };
                    let start = row.version.version_start.value();
                    if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::WorkingBandClobber {
                                remedy: ClobberRemedy::ConceptSubmit,
                            },
                            detail: "open row is a GDD working band (live edit session)"
                                .to_string(),
                        });
                    }
                    if row.version.version_start != expect.expected_version_start {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "blank open row version_start drifted".to_string(),
                        });
                    }
                    if row
                        .core
                        .content
                        .as_deref()
                        .is_some_and(|content| !content.trim().is_empty())
                    {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "open row already has non-blank content".to_string(),
                        });
                    }
                }
            }
            CasIntent::CreateGroup => {
                // The `Missing` gate per member, mirroring the adapter's
                // `gate_create_group`: a member's links may point at siblings
                // the same write creates, so only links leaving the group are
                // read for an open target.
                for node in &cs.nodes {
                    let id = &node.core.id;
                    let physical = inner
                        .rows
                        .iter()
                        .filter(|stored| {
                            stored.node.core.scope == cs_scope && stored.node.core.id == *id
                        })
                        .count();
                    if physical != 0 {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: format!(
                                "CreateGroup expected physical absence but found {physical} physical row(s), including closed history"
                            ),
                        });
                    }
                    if cs.edges.iter().any(|edge| edge.from == *id)
                        && inner
                            .edges
                            .iter()
                            .any(|stored| stored.edge.scope == cs_scope && stored.edge.from == *id)
                    {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "CreateGroup expected no edge sourced at a created node"
                                .to_string(),
                        });
                    }
                }
                for edge in &cs.edges {
                    if cs.nodes.iter().any(|node| node.core.id == edge.to) {
                        continue;
                    }
                    if open_row(&inner, &edge.to)?.is_none() {
                        return Err(StorageError::CasDrift {
                            id: edge.to.clone(),
                            cause: CasDriftCause::TargetAbsent,
                            detail: "CreateGroup edge targets a node with no open row".to_string(),
                        });
                    }
                }
            }
            CasIntent::Structural {
                expected_region_hash,
            } => {
                let Some(row) = open_row(&inner, &expect.node_id)? else {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::TargetAbsent,
                        detail: "no open row for node identity".to_string(),
                    });
                };
                if row.version.version_start != expect.expected_version_start {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: "version_start drifted".to_string(),
                    });
                }
                let Some(locator) = row.core.locator.as_ref() else {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::MalformedIntent,
                        detail:
                            "open row has no locator (not byte-addressable) to anchor a CAS against"
                                .to_string(),
                    });
                };
                if locator.region_hash != *expected_region_hash {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: "region_hash drifted".to_string(),
                    });
                }
            }
            CasIntent::VeracityWrite { anchors } => {
                for (id, anchor) in anchors {
                    let Some(row) = open_row(&inner, id)? else {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::TargetAbsent,
                            detail: "no open row for node identity".to_string(),
                        });
                    };
                    // AF7(h): a concurrent advance_working may have moved this root
                    // into a GDD working band after the wire's phase-1 is_working
                    // check but before this gate; the equality anchor below could
                    // pass a working start, closing a LIVE working row committed.
                    // Reject the working open row in-lock, mirroring the adapter.
                    let start = row.version.version_start.value();
                    if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::WorkingBandClobber {
                                remedy: ClobberRemedy::Ingest,
                            },
                            detail: "open row is a GDD working band (live edit session) — a veracity write must target a committed root".to_string(),
                        });
                    }
                    if row.version.version_start != anchor.expected_version_start {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "version_start drifted".to_string(),
                        });
                    }
                    if row.core.content_fingerprint() != anchor.expected_content_hash {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "content_hash drifted".to_string(),
                        });
                    }
                }
                // AF7(h) CLASS close (F-D1 M3): the anchored loop rejects a live
                // working open row only for anchored ids. An UNNAMED batch sibling
                // still flows through `stage_node`, which would close its LIVE
                // working open row into the committed band. Reject a working open
                // row for EVERY batch node id, mirroring the adapter's batch-wide
                // sweep. A freshly-minted sibling (no open row) is fine.
                for node in &cs.nodes {
                    if anchors.contains_key(&node.core.id) {
                        continue;
                    }
                    if let Some(row) = open_row(&inner, &node.core.id)? {
                        let start = row.version.version_start.value();
                        if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
                            return Err(StorageError::CasDrift {
                                id: node.core.id.clone(),
                                cause: CasDriftCause::WorkingBandClobber {
                                    remedy: ClobberRemedy::Ingest,
                                },
                                detail: "unnamed batch sibling has a GDD working open row — a veracity write must not close a live working row into the committed band".to_string(),
                            });
                        }
                    }
                }
            }
            CasIntent::ConceptMutation {
                anchors,
                retirements,
                mint,
            } => {
                // A `Missing` mint has no live corpus row to anchor — this call
                // is what creates it — so the create-or-heal gate stands in for
                // the liveness check on exactly that id.
                let minted_missing = mint.as_deref().and_then(|mint| {
                    (mint.expected == InitializeContentExpected::Missing)
                        .then(|| mint.node.core.id.clone())
                });
                if let Some(mint) = mint.as_deref() {
                    let id = &mint.node.core.id;
                    let physical = inner
                        .rows
                        .iter()
                        .filter(|stored| {
                            stored.node.core.scope == Scope::Corpus && stored.node.core.id == *id
                        })
                        .count();
                    if mint.expected == InitializeContentExpected::Missing {
                        if physical != 0 {
                            return Err(StorageError::CasDrift {
                                id: id.clone(),
                                cause: CasDriftCause::AnchorDrift,
                                detail: format!(
                                    "InitializeContent expected physical absence but found {physical} physical row(s), including closed history"
                                ),
                            });
                        }
                    } else {
                        let Some(row) = open_row_in(&inner, &Scope::Corpus, id)? else {
                            return Err(StorageError::CasDrift {
                                id: id.clone(),
                                cause: CasDriftCause::TargetAbsent,
                                detail: "InitializeContent expected a blank open row but found only closed history or physical absence".to_string(),
                            });
                        };
                        if row
                            .core
                            .content
                            .as_deref()
                            .is_some_and(|content| !content.trim().is_empty())
                        {
                            return Err(StorageError::CasDrift {
                                id: id.clone(),
                                cause: CasDriftCause::AnchorDrift,
                                detail: "open row already has non-blank content".to_string(),
                            });
                        }
                    }
                }
                for (id, anchor) in anchors {
                    if minted_missing.as_ref() == Some(id) {
                        continue;
                    }
                    let Some(row) = open_row_in(&inner, &Scope::Corpus, id)? else {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::TargetAbsent,
                            detail: "no open row for exact corpus concept".to_string(),
                        });
                    };
                    if row.core.kind.as_str() != "concept.Concept" {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "exact concept target is not concept.Concept".to_string(),
                        });
                    }
                    if row.version.version_start != anchor.expected_version_start {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "concept version_start drifted".to_string(),
                        });
                    }
                    let actual_aliases = inner
                        .edges
                        .iter()
                        .filter(|stored| {
                            stored.edge.version.is_open()
                                && stored.edge.scope == Scope::Corpus
                                && stored.edge.to == *id
                                && stored.edge.edge_family == EdgeFamily::DependsOn
                                && stored.edge.relation_kind.as_deref() == Some("alias-of")
                        })
                        .map(|stored| stored.edge.from.clone())
                        .collect::<BTreeSet<_>>();
                    if actual_aliases != anchor.expected_aliases {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "live alias inventory drifted".to_string(),
                        });
                    }
                }
                validate_alias_transitions_locked(
                    &inner,
                    anchors,
                    retirements,
                    &cs.nodes,
                    &cs.edges,
                )?;
                for id in retirements {
                    if let Some(member) = inner.edges.iter().find_map(|stored| {
                        (stored.edge.version.is_open()
                            && stored.edge.to == *id
                            && stored.edge.edge_family == EdgeFamily::DependsOn
                            && stored.edge.relation_kind.as_deref() == Some("expresses"))
                        .then(|| stored.edge.from.clone())
                    }) {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: format!(
                                "cannot retire concept with live expresses membership from {member}"
                            ),
                        });
                    }
                }
            }
            CasIntent::EnrichmentSubmit {
                expected_content_fingerprint,
                expected_prior_enrichment,
                children,
            } => {
                // (1) TARGET: exactly one committed open row (`open_row` raises
                //     the duplicate-lineage drift), never a live working row.
                let Some(row) = open_row(&inner, &expect.node_id)? else {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::TargetAbsent,
                        detail: "no open row for node identity".to_string(),
                    });
                };
                let start = row.version.version_start.value();
                if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::WorkingBandClobber {
                            remedy: ClobberRemedy::EnrichmentSubmit,
                        },
                        detail: "open row is a GDD working band (live edit session)".to_string(),
                    });
                }
                if row.version.version_start != expect.expected_version_start {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: "version_start drifted".to_string(),
                    });
                }
                if row.core.content_fingerprint() != *expected_content_fingerprint {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: "content_hash drifted".to_string(),
                    });
                }
                // The in-place anchor: `version_start` cannot see a competing
                // submit, exact prior enrichment can.
                if row.enrichment != *expected_prior_enrichment {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail:
                            "prior enrichment drifted (a competing summary submit landed first)"
                                .to_string(),
                    });
                }

                // (2) FRONTIER: exact live containment children in this scope.
                let mut live_children = BTreeSet::<NodeId>::new();
                for stored in inner.edges.iter().filter(|stored| {
                    stored.edge.version.is_open()
                        && stored.edge.scope == cs_scope
                        && stored.edge.from == expect.node_id
                        && stored.edge.edge_family == EdgeFamily::Contains
                }) {
                    let edge_start = stored.edge.version.version_start.value();
                    if edge_start >= Snapshot::SCALE && edge_start % Snapshot::SCALE != 0 {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::FrontierMidEdit {
                                remedy: ClobberRemedy::EnrichmentSubmit,
                            },
                            detail: "target has a live GDD working-band contains edge — the grounding frontier is mid-edit"
                                .to_string(),
                        });
                    }
                    if !live_children.insert(stored.edge.to.clone()) {
                        // The double cannot construct duplicate edge identities
                        // through its public representation, but it must still
                        // mirror the adapter's fail-closed frontier semantics.
                        // Keep the detail content-free because callers surface it.
                        return Err(StorageError::CasDrift {
                            id: expect.node_id.clone(),
                            cause: CasDriftCause::CorruptHistory,
                            detail: "duplicate live contains child identity in containment frontier (corrupt edge lineage)"
                                .to_string(),
                        });
                    }
                }
                // Counts only: naming the unexpected live ids would leak graph
                // contents the caller was not authorized to read.
                let anchored: BTreeSet<&NodeId> = children.keys().collect();
                let live_ref: BTreeSet<&NodeId> = live_children.iter().collect();
                if anchored != live_ref {
                    let added = live_ref.difference(&anchored).count();
                    let removed = anchored.difference(&live_ref).count();
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: format!(
                            "containment child set drifted: {} anchored, {} live, {added} unanchored live child(ren), {removed} anchored child(ren) absent",
                            anchored.len(),
                            live_ref.len()
                        ),
                    });
                }

                // (3) Each anchored child still exactly as the summary was grounded.
                for (child_id, anchor) in children {
                    let Some(child) = open_row(&inner, child_id)? else {
                        return Err(StorageError::CasDrift {
                            id: child_id.clone(),
                            cause: CasDriftCause::TargetAbsent,
                            detail: "no open row for node identity".to_string(),
                        });
                    };
                    let child_start = child.version.version_start.value();
                    if child_start >= Snapshot::SCALE && child_start % Snapshot::SCALE != 0 {
                        return Err(StorageError::CasDrift {
                            id: child_id.clone(),
                            cause: CasDriftCause::WorkingBandClobber {
                                remedy: ClobberRemedy::EnrichmentSubmit,
                            },
                            detail: "child open row is a GDD working band (live edit session)"
                                .to_string(),
                        });
                    }
                    if child.version.version_start != anchor.expected_version_start {
                        return Err(StorageError::CasDrift {
                            id: child_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "child version_start drifted".to_string(),
                        });
                    }
                    if child.core.content_fingerprint() != anchor.expected_content_hash {
                        return Err(StorageError::CasDrift {
                            id: child_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "child content_hash drifted".to_string(),
                        });
                    }
                    if child.enrichment != anchor.expected_prior_enrichment {
                        return Err(StorageError::CasDrift {
                            id: child_id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "child enrichment drifted (the summary was grounded in a superseded child summary)"
                                .to_string(),
                        });
                    }
                }
            }
            CasIntent::Retire { anchors } => {
                for (id, anchor) in anchors {
                    let Some(row) = open_row(&inner, id)? else {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::TargetAbsent,
                            detail: "no open row for node identity".to_string(),
                        });
                    };
                    let start = row.version.version_start.value();
                    if start >= Snapshot::SCALE && start % Snapshot::SCALE != 0 {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::WorkingBandClobber {
                                remedy: ClobberRemedy::Ingest,
                            },
                            detail: "open row is a GDD working band (live edit session)"
                                .to_string(),
                        });
                    }
                    if row.version.version_start != anchor.expected_version_start {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "version_start drifted".to_string(),
                        });
                    }
                    if row.core.content_fingerprint() != anchor.expected_content_hash {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            cause: CasDriftCause::AnchorDrift,
                            detail: "content_hash drifted".to_string(),
                        });
                    }
                }
            }
        }

        // EnrichmentSubmit INVERTS the graft: the caller's enrichment is the ONLY
        // authoritative field and every other current field of the open row is
        // grafted onto the payload, so an in-place submit can never clobber a
        // concurrent structural/veracity/embed-reject write with a stale read.
        if let CasIntent::EnrichmentSubmit { .. } = &expect.intent {
            for node in &mut cs.nodes {
                if let Some(open) = open_row(&inner, &node.core.id)? {
                    let enrichment = node.enrichment.clone();
                    node.core = open.core.clone();
                    node.enrichment = enrichment;
                }
            }
            return apply_locked(&mut inner, &cs);
        }

        // Same-transaction graft (trait contract): a concurrent in-place summary
        // submit / veracity write is invisible to the gate above, so each batch
        // node's `enrichment` — and, EXCEPT for the VeracityWrite anchored nodes,
        // its `veracity` — is replaced by the identity's CURRENT open-row value.
        // Mirroring the adapter's veracity graft IS M4.
        for node in &mut cs.nodes {
            // Scope is already baked into `open_row` (G3a), so the graft reads the
            // same scoped open row the gate validated.
            if let Some(open) = open_row(&inner, &node.core.id)? {
                node.enrichment = open.enrichment.clone();
                node.core.embedding_rejected = open.core.embedding_rejected;
                let keep_caller_veracity = match &expect.intent {
                    CasIntent::VeracityWrite { anchors } => anchors.contains_key(&node.core.id),
                    // EnrichmentSubmit returned above; listed for exhaustiveness.
                    CasIntent::InitializeContent { .. }
                    | CasIntent::CreateGroup
                    | CasIntent::Structural { .. }
                    | CasIntent::ConceptMutation { .. }
                    | CasIntent::EnrichmentSubmit { .. }
                    | CasIntent::Retire { .. } => false,
                };
                if !keep_caller_veracity {
                    node.core.veracity = open.core.veracity;
                }
            }
        }

        // Staged against a copy: the dangling check reads the state AFTER the
        // batch, and a refusal must leave nothing behind.
        if let CasIntent::Retire { anchors } = &expect.intent {
            let mut staged = inner.clone();
            let report = apply_locked(&mut staged, &cs)?;
            if let Some(stored) = staged.edges.iter().find(|stored| {
                stored.edge.version.is_open()
                    && stored.edge.scope == cs_scope
                    && (anchors.contains_key(&stored.edge.from)
                        || anchors.contains_key(&stored.edge.to))
            }) {
                let id = if anchors.contains_key(&stored.edge.from) {
                    stored.edge.from.clone()
                } else {
                    stored.edge.to.clone()
                };
                return Err(StorageError::CasDrift {
                    id,
                    cause: CasDriftCause::AnchorDrift,
                    detail: "retiring the node would leave an open edge naming it".to_string(),
                });
            }
            *inner = staged;
            return Ok(report);
        }

        // The corpus leg of the concept substrate. Staged against a copy so the
        // membership edges and the sense they point at land together or not at
        // all: a half-applied multi-scope lowering is what the intent exists to
        // make unrepresentable.
        if let CasIntent::ConceptMutation {
            mint: Some(mint), ..
        } = &expect.intent
        {
            let mut minted = mint.node.clone();
            // A blank heal writes over a row that may already carry enrichment
            // and veracity the caller never read.
            if let Some(open) = open_row_in(&inner, &Scope::Corpus, &minted.core.id)? {
                minted.enrichment = open.enrichment.clone();
                minted.core.embedding_rejected = open.core.embedding_rejected;
                minted.core.veracity = open.core.veracity;
            }
            let mut staged = inner.clone();
            apply_locked(
                &mut staged,
                &ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![minted],
                    edges: Vec::new(),
                },
            )?;
            let report = apply_locked(&mut staged, &cs)?;
            *inner = staged;
            return Ok(report);
        }

        apply_locked(&mut inner, &cs)
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner
            .lock()
            .expect("self-test mutex is never poisoned")
            .rows
            .iter()
            .find(|row| {
                row.node.version.is_open()
                    && &row.node.core.scope == scope
                    && &row.node.core.id == id
            })
            .map(|row| row.node.clone())
            .ok_or_else(|| StorageError::NodeNotFound {
                scope: scope.clone(),
                id: id.clone(),
            })
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let rows = Self::matching_rows(&inner, &q);
        drop(inner);
        stream::iter(rows.into_iter().map(|row| Ok(row.node))).boxed()
    }

    // Overrides the trait default explicitly rather than inheriting it: the
    // double is a faithful port mirror, so the contract suite's id-vs-row
    // parity arm must exercise a real projection of THIS store's own matching
    // rows, not a default the double never runs.
    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let rows = Self::matching_rows(&inner, &q);
        drop(inner);
        stream::iter(rows.into_iter().map(|row| Ok(row.node.core.id))).boxed()
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let rows = Self::matching_rows(&inner, &q);
        drop(inner);

        let after_seq = after.as_ref().map(Self::seq_from_cursor);
        let remaining: Vec<StoredRow> = rows
            .into_iter()
            .filter(|row| after_seq.is_none_or(|a| row.seq > a))
            .collect();

        let limit = limit.get() as usize;
        if remaining.len() > limit {
            let last_seq = remaining[limit - 1].seq;
            let items = remaining
                .into_iter()
                .take(limit)
                .map(|row| row.node)
                .collect();
            Ok(Page::truncated(items, Self::cursor_for(last_seq)))
        } else {
            let items = remaining.into_iter().map(|row| row.node).collect();
            Ok(Page::complete(items))
        }
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        // Real edge reads now the double writes edges through the same
        // close/upsert path as nodes (J4) — the port suite's edge invariants
        // (forward-only, dup reject, post-reject state) read these back.
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let rows = Self::matching_edges(&inner, &q);
        drop(inner);
        stream::iter(rows.into_iter().map(|row| Ok(row.edge))).boxed()
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let rows = Self::matching_edges(&inner, &q);
        drop(inner);

        let after_seq = after.as_ref().map(Self::seq_from_cursor);
        let remaining: Vec<StoredEdge> = rows
            .into_iter()
            .filter(|row| after_seq.is_none_or(|a| row.seq > a))
            .collect();

        let limit = limit.get() as usize;
        if remaining.len() > limit {
            let last_seq = remaining[limit - 1].seq;
            let items = remaining
                .into_iter()
                .take(limit)
                .map(|row| row.edge)
                .collect();
            Ok(Page::truncated(items, Self::cursor_for(last_seq)))
        } else {
            let items = remaining.into_iter().map(|row| row.edge).collect();
            Ok(Page::complete(items))
        }
    }

    async fn dep_drift(&self, _r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        Ok(Vec::new())
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        let hits: Vec<SearchHit> = inner
            .rows
            .iter()
            .filter(|row| row.node.version.is_open())
            .filter(|row| {
                q.scope
                    .as_ref()
                    .is_none_or(|scope| &row.node.core.scope == scope)
            })
            .filter(|row| row.node.core.name.as_str().contains(q.query.as_str()))
            .map(|row| {
                // Mirrors the real adapter: a stored veracity outside its
                // domain refuses rather than reaching the rank blend.
                let veracity = row
                    .node
                    .core
                    .veracity
                    .map(hylla_model::Veracity::new)
                    .transpose()
                    .map_err(|refused| StorageError::Backend(Box::new(refused)))?;
                Ok(SearchHit {
                    id: row.node.core.id.clone(),
                    kind: row.node.core.kind.clone(),
                    name: row.node.core.name.clone(),
                    language: None,
                    score: 1.0,
                    veracity,
                    matched_facet: None,
                    approximate: None,
                    match_tier: hylla_model::MatchTier::Blended,
                    explored: None,
                })
            })
            .collect::<Result<_, StorageError>>()?;
        Ok(Page::complete(hits))
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        // Open (HEAD) rows only — the SAME `version.is_open()` HEAD predicate
        // every other read here uses, matching the SQLite adapter's
        // `version_end IS NULL`; a closed history row never inflates the marker.
        let mut node_count: u64 = 0;
        let mut max_snapshot: i64 = 0;
        for row in inner
            .rows
            .iter()
            .filter(|row| row.node.version.is_open())
            .filter(|row| scope.as_ref().is_none_or(|s| &row.node.core.scope == s))
        {
            node_count += 1;
            max_snapshot = max_snapshot.max(row.node.version.version_start.value());
        }
        // Open (HEAD) edge rows only — the same predicate as nodes (J4), so the
        // marker reflects the double's real edge state, never a fabricated 0.
        let mut edge_count: u64 = 0;
        for row in inner
            .edges
            .iter()
            .filter(|row| row.edge.version.is_open())
            .filter(|row| scope.as_ref().is_none_or(|s| &row.edge.scope == s))
        {
            edge_count += 1;
            max_snapshot = max_snapshot.max(row.edge.version.version_start.value());
        }
        Ok(GraphHead {
            node_count,
            edge_count,
            max_snapshot,
        })
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        // This in-memory backend backs no dedicated vector index — the
        // contract suite's vector check is a capability-probe smoke test
        // that must tolerate `None` (SPEC-open: "vector-index home").
        None
    }
}

/// Runs the full suite against a fresh `InMemoryStorage` per assertion
/// group, proving the suite's own logic (not any specific adapter).
#[tokio::test]
async fn storage_contract_suite_passes_against_a_real_in_memory_storage() {
    hylla_test_support::storage_contract_suite(|| async { InMemoryStorage::new() }).await;
}

/// F2: an adapter that does not override the working-band advance inherits the
/// trait DEFAULT, which fails LOUD with
/// [`StorageError::WorkingAdvanceUnsupported`] for BOTH the single- and
/// set-node methods — never a silent success. `InMemoryStorage` (no override)
/// is exactly such a minimal double.
#[tokio::test]
async fn default_advance_working_impls_are_unsupported() {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, HashHex, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage::traits::{WorkingEdgeClose, WorkingEdgeOpen};
    use hylla_storage::{WorkingAdvance, WorkingSetOp};

    let store: &dyn Storage = &InMemoryStorage::new();
    let artifact = ArtifactRef::new("github.com/hylla-io/f2", "main").expect("ref");
    let req = || WorkingAdvance {
        node: hylla_model::Node {
            core: hylla_model::NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("n").build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: "n".into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(2).expect("committed(2)")),
            enrichment: None,
        },
        expected_snapshot: Snapshot::committed(2).expect("committed(2)"),
        expected_region_hash: HashHex::parse("ef46db3751d8e999").expect("hex"),
    };

    assert!(matches!(
        store.advance_working(req()).await,
        Err(StorageError::WorkingAdvanceUnsupported)
    ));
    assert!(matches!(
        store
            .advance_working_set(vec![WorkingSetOp::Advance(req())])
            .await,
        Err(StorageError::WorkingAdvanceUnsupported)
    ));

    // D3s-1a faithful mirror: the working-band-less double rejects the EDGE
    // legs LOUD too (never a silent success), exactly as it does node legs.
    let from = NodeIdBuilder::new(&artifact).segment("f").build();
    let to = NodeIdBuilder::new(&artifact).segment("t").build();
    let edge = Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: Scope::Artifact(artifact.clone()),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::working(2, 1).expect("working(2,1)")),
    };
    assert!(matches!(
        store
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge })])
            .await,
        Err(StorageError::WorkingAdvanceUnsupported)
    ));
    assert!(matches!(
        store
            .advance_working_set(vec![WorkingSetOp::EdgeClose(WorkingEdgeClose {
                scope: Scope::Artifact(artifact.clone()),
                from,
                to,
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some("calls".to_string()),
                expected_snapshot: Snapshot::working(2, 1).expect("working(2,1)"),
                expected_content_hash: HashHex::parse("ef46db3751d8e999").expect("hex"),
            })])
            .await,
        Err(StorageError::WorkingAdvanceUnsupported)
    ));
}

/// F-D1 M1 (double mirror): the double's `advance_artifact_latest_version`
/// rejects a working-band candidate LOUD with the typed variant, ZERO writes —
/// byte-mirroring the adapter's pre-write reject so the backends never diverge.
/// FAILS on the pre-fix double (which band-compared but never rejected a
/// working-band candidate, silently no-oping a `3_000_007`-vs-`3_000_000` case
/// a raw-`MAX` upsert would have ADVANCED).
#[tokio::test]
async fn double_advance_rejects_working_band_candidate() {
    use hylla_model::Snapshot;
    let store = InMemoryStorage::new();
    let artifact = ArtifactRef::new("github.com/hylla-io/fd1-m1", "main").expect("ref");

    // Seed a committed head at band 3.
    store
        .advance_artifact_latest_version(&artifact, Snapshot::committed(3).expect("c3"))
        .await
        .expect("seed committed band-3 head");

    // A working-band candidate (band 3, off boundary) must reject, not advance.
    let working = Snapshot::new(Snapshot::committed(3).expect("c3").value() + 7);
    let err = store
        .advance_artifact_latest_version(&artifact, working)
        .await
        .expect_err("working-band candidate must be rejected");
    assert!(matches!(
        err,
        StorageError::ArtifactAdvanceWorkingBand { candidate } if candidate == working.value()
    ));
    let head = store.get_artifact(&artifact).await.expect("head survives");
    assert_eq!(head.latest_version, Snapshot::committed(3).expect("c3"));
}

/// AF32 mirror: InitializeContent accepts a trim-blank open row exactly once,
/// grafts independently-owned metadata, then rejects a second non-blank writer.
#[tokio::test]
async fn double_initialize_content_heals_blank_once_and_grafts_metadata() {
    use hylla_model::{
        Enrichment, EnrichmentStatus, NodeCore, NodeIdBuilder, SnapshotWindow,
        corpus_concept_namespace,
    };
    use hylla_storage::traits::InitializeContentExpected;
    use hylla_storage::{CasExpectation, CasIntent};

    let store = InMemoryStorage::new();
    let scope = Scope::Corpus;
    let id = NodeIdBuilder::new(&corpus_concept_namespace())
        .segment("initialize-content")
        .build();
    let version = Snapshot::committed(1).expect("c1");
    let enrichment = Enrichment {
        algo_provenance: "summary@test".into(),
        algo_version: "v1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: 1,
        status: EnrichmentStatus::Enriched,
        summary: "existing enrichment".to_string(),
    };
    let node = |content: &str| Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "concept.Concept".into(),
            name: "initialize-content".into(),
            locator: None,
            content: Some(content.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    };
    let changeset = |node| ChangeSet {
        scope: scope.clone(),
        evict_file_paths: Vec::new(),
        nodes: vec![node],
        edges: Vec::new(),
    };
    let expectation = || CasExpectation {
        node_id: id.clone(),
        expected_version_start: version,
        intent: CasIntent::InitializeContent {
            expected: InitializeContentExpected::Blank,
        },
    };

    let mut blank = node(" \n");
    blank.core.veracity = Some(0.75);
    blank.core.embedding_rejected = true;
    blank.enrichment = Some(enrichment.clone());
    store.apply(changeset(blank)).await.expect("seed blank");

    store
        .apply_cas(changeset(node("winner")), expectation())
        .await
        .expect("blank heal wins");
    let head = store.get_node(&scope, &id).await.expect("head");
    assert_eq!(head.core.content.as_deref(), Some("winner"));
    assert_eq!(head.enrichment, Some(enrichment));
    assert_eq!(head.core.veracity, Some(0.75));
    assert!(head.core.embedding_rejected);

    let err = store
        .apply_cas(changeset(node("loser")), expectation())
        .await
        .expect_err("non-blank content rejects a second initializer");
    assert!(matches!(err, StorageError::CasDrift { .. }), "{err:?}");
    assert_eq!(
        store
            .get_node(&scope, &id)
            .await
            .expect("winner survives")
            .core
            .content
            .as_deref(),
        Some("winner")
    );
}

/// AF32 mirror lineage/history parity: Blank anchors the observed open version,
/// while Missing means no physical row, including closed history.
#[tokio::test]
async fn double_initialize_content_enforces_lineage_and_closed_history() {
    use hylla_model::{NodeCore, NodeIdBuilder, SnapshotWindow, corpus_concept_namespace};
    use hylla_storage::traits::InitializeContentExpected;
    use hylla_storage::{CasExpectation, CasIntent};

    let scope = Scope::Corpus;
    let id = NodeIdBuilder::new(&corpus_concept_namespace())
        .segment("initialize-lineage")
        .build();
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let node = |content: &str, version| Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "concept.Concept".into(),
            name: "initialize-lineage".into(),
            locator: None,
            content: Some(content.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version,
        enrichment: None,
    };
    let changeset = |node| ChangeSet {
        scope: scope.clone(),
        evict_file_paths: Vec::new(),
        nodes: vec![node],
        edges: Vec::new(),
    };
    let physical = |store: &InMemoryStorage| {
        store
            .inner
            .lock()
            .expect("mutex")
            .rows
            .iter()
            .filter(|row| row.node.core.id == id && row.node.core.scope == scope)
            .map(|row| {
                (
                    row.node.version.version_start,
                    row.node.version.version_end,
                    row.node.core.content.clone(),
                )
            })
            .collect::<Vec<_>>()
    };

    let stale = InMemoryStorage::new();
    stale
        .apply(changeset(node(" ", SnapshotWindow::open(c1))))
        .await
        .expect("blank v1");
    stale
        .apply(changeset(node("\n", SnapshotWindow::open(c2))))
        .await
        .expect("blank v2");
    let before = physical(&stale);
    let err = stale
        .apply_cas(
            changeset(node("must not land", SnapshotWindow::open(c2))),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: c1,
                intent: CasIntent::InitializeContent {
                    expected: InitializeContentExpected::Blank,
                },
            },
        )
        .await
        .expect_err("stale blank lineage rejects");
    assert!(matches!(err, StorageError::CasDrift { .. }), "{err:?}");
    assert_eq!(physical(&stale), before);

    let closed = InMemoryStorage::new();
    let closed_window = SnapshotWindow::open(c1).close(c2).expect("closed");
    closed
        .apply(changeset(node("closed", closed_window)))
        .await
        .expect("closed history");
    let before = physical(&closed);
    let err = closed
        .apply_cas(
            changeset(node("must not reopen", SnapshotWindow::open(c1))),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: c1,
                intent: CasIntent::InitializeContent {
                    expected: InitializeContentExpected::Missing,
                },
            },
        )
        .await
        .expect_err("Missing rejects closed history");
    assert!(matches!(err, StorageError::CasDrift { .. }), "{err:?}");
    assert_eq!(physical(&closed), before);

    let positive = InMemoryStorage::new();
    positive
        .apply(changeset(node("historical", SnapshotWindow::open(c1))))
        .await
        .expect("v1");
    positive
        .apply(changeset(node(" \n", SnapshotWindow::open(c2))))
        .await
        .expect("blank v2");
    let before = physical(&positive);
    positive
        .apply_cas(
            changeset(node("grounded", SnapshotWindow::open(c2))),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: c2,
                intent: CasIntent::InitializeContent {
                    expected: InitializeContentExpected::Blank,
                },
            },
        )
        .await
        .expect("exact later blank lineage heals");
    let after = physical(&positive);
    assert_eq!(after.len(), 2, "heal remints no history row");
    assert_eq!(after[0], before[0], "closed history remains unchanged");
    assert_eq!(after[1].0, c2);
    assert_eq!(after[1].1, None);
    assert_eq!(after[1].2.as_deref(), Some("grounded"));
}

/// F-D1 M3 (double mirror): a `VeracityWrite` whose batch carries an UNNAMED
/// sibling sitting on a LIVE GDD working open row must reject LOUD (`CasDrift`
/// naming the sibling), ZERO writes — never close the live working row into the
/// committed band. FAILS on the pre-fix double, whose anchors-only gate never
/// checked the unnamed sibling, letting `stage_node` close its working row.
#[tokio::test]
async fn double_veracity_write_rejects_unnamed_working_sibling() {
    use hylla_model::{Snapshot, SnapshotWindow};
    use hylla_storage::{CasExpectation, CasIntent, VeracityAnchor};

    let store = InMemoryStorage::new();
    let artifact = ArtifactRef::new("github.com/hylla-io/fd1-m3", "main").expect("ref");
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2");

    // A committed paper root + a committed sibling (locator-less paper shapes).
    let root = hylla_test_support::fixtures::make_node(&artifact, "root", committed.value());
    let sib = hylla_test_support::fixtures::make_node(&artifact, "sib", committed.value());
    let root_id = root.core.id.clone();
    let sib_id = sib.core.id.clone();
    let root_hash = root.core.content_fingerprint();
    store
        .apply(hylla_test_support::fixtures::make_changeset(
            scope.clone(),
            vec![root, sib],
        ))
        .await
        .expect("seed committed root + sibling");

    // Inject a LIVE working open row for the sibling (the double has no
    // advance_working; this is the crashed-into-working-band residue shape).
    {
        let mut inner = store.inner.lock().expect("mutex");
        let row = inner
            .rows
            .iter_mut()
            .find(|r| r.node.version.is_open() && r.node.core.id == sib_id)
            .expect("open sibling row");
        row.node.version = SnapshotWindow::open(Snapshot::working(2, 1).expect("working(2,1)"));
    }

    // VeracityWrite anchored ONLY on the committed root; the batch carries the
    // unnamed sibling forward at a COMMITTED snapshot (v3).
    let mut root3 = hylla_test_support::fixtures::make_node(
        &artifact,
        "root",
        Snapshot::committed(3).expect("c3").value(),
    );
    root3.core.veracity = Some(0.7);
    let sib3 = hylla_test_support::fixtures::make_node(
        &artifact,
        "sib",
        Snapshot::committed(3).expect("c3").value(),
    );
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        root_id.clone(),
        VeracityAnchor {
            expected_version_start: committed,
            expected_content_hash: root_hash,
        },
    );
    let expect = CasExpectation {
        node_id: root_id.clone(),
        expected_version_start: committed,
        intent: CasIntent::VeracityWrite { anchors },
    };
    let err = store
        .apply_cas(
            hylla_test_support::fixtures::make_changeset(scope.clone(), vec![root3, sib3]),
            expect,
        )
        .await
        .expect_err("unnamed working sibling must reject");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &sib_id),
        "reject must be CasDrift naming the sibling, got {err:?}"
    );

    // ZERO writes: the sibling's working row is untouched, root veracity unset.
    let sib_head = store.get_node(&scope, &sib_id).await.expect("sib HEAD");
    assert!(
        sib_head.version.version_start.is_working(),
        "the live working sibling row must not be closed into the committed band"
    );
    let root_head = store.get_node(&scope, &root_id).await.expect("root HEAD");
    assert_eq!(
        root_head.core.veracity, None,
        "rejected write set no veracity"
    );
}

/// The submit payload's OFFENDING bound is `version_end`, so the refusal must
/// name `version_end`. A detail naming a column sends its reader there to look;
/// naming the bound that did NOT collide sends them to a row that is fine, and
/// the enrichment agent — which holds no session authority — has nothing left to
/// check. FAILS on a double that renders a fixed `version_start` label.
#[tokio::test]
async fn double_enrichment_submit_clobber_names_the_colliding_window_end() {
    use hylla_model::SnapshotWindow;
    use hylla_storage::{CasExpectation, CasIntent};

    let store = InMemoryStorage::new();
    let artifact = ArtifactRef::new("github.com/hylla-io/md27p", "main").expect("ref");
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(1).expect("c1");
    let working = Snapshot::working(1, 1).expect("working(1,1)");

    let seed = hylla_test_support::fixtures::make_node(&artifact, "target", committed.value());
    let id = seed.core.id.clone();
    let expected_content_fingerprint = seed.core.content_fingerprint();
    store
        .apply(hylla_test_support::fixtures::make_changeset(
            scope.clone(),
            vec![seed.clone()],
        ))
        .await
        .expect("seed the committed submit target");

    // The race: a session closed the pinned committed row AT the working
    // snapshot, so the resubmitted payload carries a committed start and a
    // WORKING end.
    let mut pinned = seed;
    pinned.version = SnapshotWindow::open(committed)
        .close(working)
        .expect("the working close is forward of the committed start");

    let err = store
        .apply_cas(
            hylla_test_support::fixtures::make_changeset(scope.clone(), vec![pinned]),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: committed,
                intent: CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint,
                    expected_prior_enrichment: None,
                    children: BTreeMap::new(),
                },
            },
        )
        .await
        .expect_err("a working-stamped submit payload must fail loud");

    let StorageError::CasDrift { ref detail, .. } = err else {
        panic!("the clobber producer's typed CasDrift, got {err:?}");
    };
    assert!(
        detail.contains(&format!("{} {}", WindowBound::End, working.value())),
        "the refusal names the END that collided, got {detail}"
    );
    assert!(
        !detail.contains(&WindowBound::Start.to_string()),
        "the bound that did not collide must not be named, got {detail}"
    );
}

/// Contents of each Rust string literal in `src`, with comments skipped.
///
/// Hand-rolled because the property needs only the bytes between quotes, and a
/// `///` line naming a port item must not read as rendered text. Raw strings,
/// char literals and block comments are consumed whole so an unpaired quote
/// inside one does not swallow the literal that follows it.
fn string_literals(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                let mut depth = 1usize;
                i += 2;
                while i < c.len() && depth > 0 {
                    if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            'r' => {
                let mut h = i + 1;
                while c.get(h) == Some(&'#') {
                    h += 1;
                }
                if c.get(h) == Some(&'"') {
                    let hashes = h - i - 1;
                    let mut j = h + 1;
                    let mut lit = String::new();
                    while j < c.len() {
                        if c[j] == '"' && c[j + 1..].iter().take(hashes).all(|h| *h == '#') {
                            j += 1 + hashes;
                            break;
                        }
                        lit.push(c[j]);
                        j += 1;
                    }
                    out.push(lit);
                    i = j;
                } else {
                    i += 1;
                }
            }
            '\'' => {
                // A char literal owns its closing quote; a LIFETIME has none, so
                // consuming one that is not there would swallow the next string.
                if c.get(i + 1) == Some(&'\\') {
                    i += 3;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                    i += 1;
                } else if c.get(i + 2) == Some(&'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            '"' => {
                let mut j = i + 1;
                let mut lit = String::new();
                while j < c.len() && c[j] != '"' {
                    if c[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    lit.push(c[j]);
                    j += 1;
                }
                out.push(lit);
                i = j + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// The string literals in `src` that render a clobber refusal's detail,
/// recognised by the PORT's remedy marker — interpolated by name, or written as
/// the marker's own bytes. Recognising renderers by a port-owned anchor is what
/// makes this a range rather than a list of the sites that exist today.
///
/// Two shapes are dropped so the scan does not count references to the marker as
/// renderings of a detail: the interpolation name is taken with `stringify!`
/// rather than typed, so this filter line does not match when the scan walks its
/// own file; and a literal that is the anchor by itself is what an assertion
/// checking for the tail spells, so it carries no detail to inspect.
fn clobber_detail_literals(src: &str) -> Vec<String> {
    let name = stringify!(REMEDY_MARKER);
    string_literals(src)
        .into_iter()
        .filter(|lit| {
            let anchored = lit.contains(name) || lit.contains(REMEDY_MARKER);
            let bare = lit.trim() == name || lit.trim() == REMEDY_MARKER;
            anchored && !bare
        })
        .collect()
}

/// The first window-bound label `lit` spells out by hand, if it spells one.
fn hand_written_bound(lit: &str) -> Option<WindowBound> {
    WindowBound::ALL
        .into_iter()
        .find(|bound| lit.contains(&bound.to_string()))
}

fn rust_sources(root: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(root).expect("readable source directory") {
        let path = entry.expect("readable directory entry").path();
        if path.is_dir() {
            rust_sources(&path, into);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            into.push(path);
        }
    }
}

/// A clobber detail's bound label reaches the text through [`WindowBound`], in
/// the adapter and in the double alike, so the two backends have ONE spelling
/// between them rather than two that agree by hand.
///
/// This is a fact about the SOURCE TREE, which is why it is read from source. The
/// shared contract case cannot supply it: that case builds its needle from
/// [`WindowBound`] too, so a backend hand-writing the identical bytes renders a
/// byte-identical detail and PASSES there — it catches a hand-DIFFERING spelling
/// only.
///
/// WHAT IT SEES: string literals under the adapter's `src` and this crate's
/// `src` and `tests`, that carry the port's remedy marker, in files reached by
/// walking those directories — so a clobber renderer added to a NEW file under
/// them is covered.
///
/// WHAT IT DOES NOT SEE, so the floor below is PER BACKEND rather than a bare
/// total: a total is satisfied by whichever side still matches, leaving the
/// other side unexamined while the number stays healthy. That floor closes the
/// WHOLE-backend case and only that one — a backend every one of whose
/// renderers goes unrecognised contributes nothing and is named. It says
/// nothing about the PARTIAL case: ONE renderer going unrecognised while a
/// sibling keeps that backend's count above zero leaves the floor satisfied and
/// that renderer unexamined, so the floor is not a claim that the recogniser
/// reaches everything a backend owns. Beyond that: other
/// crates; refusals of a DIFFERENT family, which carry no remedy marker — the
/// surviving hand-written bound labels on the working-band apply refusal and the
/// concurrent-write refusals sit outside this range and are owed their own work;
/// and four label shapes that evade recognition — a label assembled from pieces
/// or reached through a second constant, a label split across a line
/// continuation (which reconstructs here with the indentation the compiler
/// strips, and both adapter renderers are already shaped like that), an
/// escape-encoded label, and a label handed to `format!` as a SEPARATE
/// POSITIONAL ARGUMENT, which carries no marker and is filtered out before the
/// bound check — the most reachable of the four, since
/// `reject_working_frontier` already writes its bound that way. It is also
/// OVER-red by design: a format argument NAMED for a bound column reddens it,
/// which costs a false failure rather than a false pass. And the reference-shape
/// filter is narrow: an assertion spelling the marker WITH extra prose around it
/// still counts toward the floor below, so the floor is a weaker claim than the
/// per-literal check above it.
///
/// RESIDUAL: the marker is a convention a renderer adopts, so a future clobber
/// renderer that omits it stays outside this range.
#[test]
fn clobber_details_take_their_bound_label_from_the_port() {
    let crate_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates_dir = crate_root.parent().expect("the crates directory");
    // Grouped by the BACKEND that owns the source, because the claim under test
    // is that the two backends share one spelling: a group contributing nothing
    // leaves that backend's renderers unread.
    let backends = [
        (
            "adapter",
            vec![crates_dir.join("hylla-storage-sqlite").join("src")],
        ),
        (
            "double",
            vec![crate_root.join("src"), crate_root.join("tests")],
        ),
    ];

    for (backend, roots) in &backends {
        let mut sources = Vec::new();
        for root in roots {
            rust_sources(root, &mut sources);
        }
        let mut details = 0usize;
        for path in &sources {
            let src = std::fs::read_to_string(path).expect("readable source");
            for lit in clobber_detail_literals(&src) {
                details += 1;
                assert!(
                    hand_written_bound(&lit).is_none(),
                    "{} renders a clobber detail spelling a bound column by hand; \
                     render it through the port's WindowBound instead: {lit}",
                    path.display()
                );
            }
        }
        assert!(
            details > 0,
            "the {backend} scan read {} files and matched {details} clobber details — \
             a zero here means its renderers went unrecognised, so the assertion \
             above said nothing about that backend",
            sources.len()
        );
    }
}

/// One fixture line rendering a clobber detail: the marker reaches the fixture
/// at RUNTIME, so the scan above does not read this control as evidence that it
/// recognised a renderer.
fn fixture_detail_line(name: &str, body: &str) -> String {
    format!("let s = \"x {{{name}}} {body}\";\n")
}

/// The positive control on the scan above: the real tree is clean, so that test
/// passes identically if the recogniser stops recognising. This one makes it
/// FIRE, and separates a rendered label from one QUOTED inside a comment, which
/// is the live hazard — a doc comment showing an example detail.
#[test]
fn the_clobber_detail_scan_fires_on_a_rendered_label_and_not_on_a_comment() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let quoted_in_comment = format!(
        "// {}{}",
        fixture_detail_line(name, &format!("({label} 7)")),
        fixture_detail_line(name, "y")
    );
    let seen = clobber_detail_literals(&quoted_in_comment);
    assert_eq!(
        seen.len(),
        1,
        "a detail quoted inside a comment must not read as a rendered one"
    );
    assert_eq!(hand_written_bound(&seen[0]), None);

    let rendered = fixture_detail_line(name, &format!("({label} 7)"));
    let seen = clobber_detail_literals(&rendered);
    assert_eq!(seen.len(), 1);
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));

    // The marker's own bytes are the filter's second arm; the name arm above is
    // the shape the real renderers use.
    let marker = REMEDY_MARKER;
    let by_bytes = format!("let s = \"x {marker} ({label} 7)\";\n");
    assert_eq!(
        hand_written_bound(&clobber_detail_literals(&by_bytes)[0]),
        Some(WindowBound::Start)
    );
}

/// A block comment holding a quoted detail is skipped. Deleting the lexer's
/// block-comment arm hands that detail to the scan as rendered text.
#[test]
fn the_clobber_detail_scan_skips_a_detail_quoted_in_a_block_comment() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "/* {} */\n{}",
        fixture_detail_line(name, &format!("({label} 7)")),
        fixture_detail_line(name, "y")
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "a detail quoted inside a block comment must not read as a rendered one"
    );
    assert_eq!(hand_written_bound(&seen[0]), None);
}

/// A raw string carrying an unpaired quote is consumed whole. Deleting the
/// lexer's raw-string arm desynchronises it on that quote, and the detail on the
/// following line goes unread.
#[test]
fn the_clobber_detail_scan_consumes_a_raw_string_before_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "let r = r#\"quote \" inside\"#;\n{}",
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "the raw string must be consumed whole so the detail after it is read"
    );
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));
}

/// A char literal holding a quote is consumed whole. Deleting the lexer's char
/// arm desynchronises it on that quote, and the detail on the following line
/// goes unread.
#[test]
fn the_clobber_detail_scan_consumes_a_quote_char_literal_before_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "let c = '\"';\n{}",
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "the char literal must be consumed whole so the detail after it is read"
    );
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));
}

/// An escaped quote inside a string ends no literal. Losing the string arm's
/// escape branch closes the literal on that quote and reopens on its real
/// terminator, so every quote after it pairs off by one and the next detail is
/// swallowed as ordinary text rather than read.
#[test]
fn the_clobber_detail_scan_reads_past_an_escaped_quote_to_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "{}{}",
        fixture_detail_line(name, "quote \\\" here"),
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        2,
        "the escaped quote must not terminate its literal, so BOTH details are read"
    );
    assert_eq!(hand_written_bound(&seen[0]), None);
    assert_eq!(hand_written_bound(&seen[1]), Some(WindowBound::Start));
}

/// A char literal spelling an ESCAPED double quote is consumed whole. That shape
/// never reaches the string arm, so only the char arm's own escape branch spares
/// it: without that branch the three-character test misses, the scan steps onto
/// the double quote and opens a string there, and the detail after it goes
/// unread.
#[test]
fn the_clobber_detail_scan_consumes_an_escaped_quote_char_literal_before_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "let c = '\\\"';\n{}",
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "the escaped-quote char literal must be consumed whole so the detail after it is read"
    );
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));
}

/// F-D1 M4 (double mirror): `stage_evictions` is SCOPE-FILTERED — evicting a
/// `file_path` under scope A must NOT close a same-`file_path` open row under
/// scope B. FAILS on the pre-fix double, whose eviction matched on `file_path`
/// alone (scope-blind) and over-closed the unrelated scope-B row — a
/// cross-scope over-close the SQLite backend's `scope_kind/artifact_id/branch`
/// WHERE clause never performs.
#[tokio::test]
async fn double_eviction_is_scope_filtered() {
    use hylla_model::Snapshot;

    const REGION: &str = "ef46db3751d8e999";
    let store = InMemoryStorage::new();
    let a = ArtifactRef::new("github.com/hylla-io/fd1-m4-a", "main").expect("ref-a");
    let b = ArtifactRef::new("github.com/hylla-io/fd1-m4-b", "main").expect("ref-b");
    let scope_a = Scope::Artifact(a.clone());
    let scope_b = Scope::Artifact(b.clone());
    let committed = Snapshot::committed(2).expect("c2");

    // Both artifacts carry a located node at the SAME file_path (make_located_node
    // uses "src/lib.rs" for both), under DIFFERENT scopes.
    let na = hylla_test_support::fixtures::make_located_node(&a, "na", committed.value(), REGION);
    let na_id = na.core.id.clone();
    let nb = hylla_test_support::fixtures::make_located_node(&b, "nb", committed.value(), REGION);
    let nb2 = hylla_test_support::fixtures::make_node(&b, "nb2", committed.value());
    let nb_id = nb.core.id.clone();
    store
        .apply(hylla_test_support::fixtures::make_changeset(
            scope_a.clone(),
            vec![na],
        ))
        .await
        .expect("seed scope-A node");
    // Scope-B carries a node at the SAME file_path AND an incident edge whose
    // `from` is the EVICTED scope-A id `na_id` (DL-63 ruling 4: endpoint scope is
    // unvalidated by the model, so a scope-B edge referencing a scope-A endpoint id
    // is constructible). The scope-A eviction retires `na_id`, so this edge WOULD
    // be "incident" scope-blind — only the `stage_evictions` edge-scope clause
    // (`edge.scope != cs.scope`) spares it. Deleting that clause closes this edge,
    // failing the survival assertion below — the assert is now DISCRIMINATING.
    let mut seed_b =
        hylla_test_support::fixtures::make_changeset(scope_b.clone(), vec![nb, nb2.clone()]);
    seed_b.edges.push(hylla_model::Edge {
        from: na_id.clone(),
        to: nb2.core.id.clone(),
        edge_family: hylla_model::EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope_b.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: hylla_model::ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: hylla_model::SnapshotWindow::open(committed),
    });
    store.apply(seed_b).await.expect("seed scope-B node + edge");

    // Evict "src/lib.rs" under scope A (with a fresh A node to establish the
    // eviction version).
    let mut evict = hylla_test_support::fixtures::make_changeset(
        scope_a.clone(),
        vec![hylla_test_support::fixtures::make_node(
            &a,
            "fresh",
            Snapshot::committed(3).expect("c3").value(),
        )],
    );
    evict.evict_file_paths.push("src/lib.rs".into());
    store.apply(evict).await.expect("scope-A eviction applies");

    // The scope-B row at the SAME file_path must SURVIVE (still open at HEAD).
    let b_head = store
        .get_node(&scope_b, &nb_id)
        .await
        .expect("the scope-B row must survive a scope-A eviction");
    assert_eq!(
        b_head.version.version_start, committed,
        "a scope-A eviction must not close a same-path row under scope B"
    );

    // The scope-B EDGE must ALSO survive open at HEAD — a scope-A eviction's
    // incident-edge close is scope-filtered, never reaching a scope-B edge.
    let b_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope_b.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("scope-B edge stream item"))
        .collect()
        .await;
    assert_eq!(
        b_edges.len(),
        1,
        "the scope-B edge must survive a scope-A eviction (open at HEAD), found {b_edges:?}"
    );
}
