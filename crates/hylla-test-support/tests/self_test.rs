//! Self-test for [`hylla_test_support::storage_contract_suite`].
//!
//! Per the workspace's real-backend-only test policy, the suite itself must
//! be proven correct against something before the real adapter
//! (`hylla-storage-libsql`) trusts it. That "something" is a from-scratch,
//! fully-functional in-memory [`Storage`]
//! implementation built here — real forward-only/window-closing/pagination
//! logic operating on real `hylla-model` values, not a stub that fakes a
//! `Storage`-shaped API to make assertions trivially pass. If this file's
//! `InMemoryStorage` ever cheated (e.g. hard-coded `truncated: false`), the
//! suite would catch it exactly the way it must catch a real adapter bug.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Mutex;

use async_trait::async_trait;
use futures::stream::{self, BoxStream, StreamExt};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot, SnapshotPredicate,
};
use hylla_storage::{ArtifactMeta, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex};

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
#[derive(Default)]
struct Inner {
    artifacts: HashMap<ArtifactRef, ArtifactMeta>,
    rows: Vec<StoredRow>,
    /// Edge rows, kept as their own lineage store (J4). Shares `next_seq` with
    /// `rows` so cursor tokens stay globally unique.
    edges: Vec<StoredEdge>,
    next_seq: u64,
    /// Write-once snapshot↔version mapping, keyed by `(artifact, packed
    /// snapshot i64)` — the real PK the libsql adapter enforces via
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
/// the same forward-only-ingest guard `hylla-storage-libsql` must also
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
/// applied under — the same single-scope invariant the libsql adapter's
/// `validate_batch` enforces (apply.rs `ScopeMismatch`, checked for both `apply`
/// and `apply_cas`). Wrapped opaquely in [`StorageError::Backend`] at the port,
/// exactly as the adapter's `LibsqlError::ScopeMismatch` maps (`other => Backend`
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
                // == 0`, `push_committed_only` in the libsql adapter) so in-flight
                // GDD working-band edits never leak into a release-range/history
                // read. Only the EXACT `At(v)` skips the committed-only guard, so
                // a GDD session still reads its own working snapshot back.
                let committed_only = row.node.version.version_start.value() % Snapshot::SCALE == 0;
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
                let committed_only = row.edge.version.version_start.value() % Snapshot::SCALE == 0;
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
/// `apply(ChangeSet)` contract the libsql adapter gets for free from a rolled-back
/// transaction. Edges flow through the SAME close/upsert/forward-only path as
/// nodes (J4 — previously `cs.edges` was scope-checked then silently dropped, a
/// "FULL mirror" violation).
/// First GDD working-band snapshot among `cs`'s node/edge window ENDS (K1
/// probe5): scans `version_start` AND `version_end` of every node and edge,
/// returning the offending `i64` value. Byte-mirrors the libsql adapter's
/// `reject_working_band` flatten — a committed `version_start` closed INTO the
/// working band (`version_end % SCALE != 0`) is the reconcile-RESURRECTION shape
/// the old `version_start`-only scan let slip. A working band is `>= SCALE` and
/// off a committed `SCALE` boundary (`% SCALE != 0`).
fn working_band_offender(cs: &ChangeSet) -> Option<i64> {
    let is_wb = |s: Snapshot| s.value() >= Snapshot::SCALE && s.value() % Snapshot::SCALE != 0;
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
        .find(|s| is_wb(*s))
        .map(|s| s.value())
}

/// Scope-parity guard (H3, K2): every node/edge must declare the batch's scope,
/// the single-scope invariant the libsql adapter's `validate_batch` enforces
/// (`LibsqlError::ScopeMismatch`, mapped to `Backend`). Factored so BOTH the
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
    // as the adapter's `LibsqlError::ScopeMismatch` maps. Kept here for the plain
    // `apply` path; `apply_cas` runs the same guard hoisted before its gate (K2).
    check_scope_parity(cs)?;

    // Stage: mutate COPIES so a mid-batch reject never leaves partial writes.
    let mut rows = inner.rows.clone();
    let mut edges = inner.edges.clone();
    let mut next_seq = inner.next_seq;
    let mut windows_closed = 0u64;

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

/// Stages one node into `rows`, mirroring the libsql adapter's `apply_node`:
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
/// key the libsql adapter's edge PK collapses on.
fn edge_identity_eq(a: &Edge, b: &Edge) -> bool {
    a.scope == b.scope
        && a.from == b.from
        && a.to == b.to
        && a.edge_family == b.edge_family
        && a.relation_kind == b.relation_kind
}

#[async_trait]
impl Storage for InMemoryStorage {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        // Nothing to migrate for an in-process map — schema lifecycle is
        // real backends' concern (tables/FTS5 virtual tables/predicates).
        Ok(())
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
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

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        // Real write-once semantics (not a stub): a `HashMap::insert` over an
        // existing key would silently overwrite, so occupancy is checked FIRST
        // and a duplicate key fails LOUD with the typed conflict — mirroring
        // the libsql adapter's `ON CONFLICT DO NOTHING` + zero-affected reject.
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
        // Ascending by snapshot, matching the libsql adapter's ORDER BY.
        rows.sort_by_key(|rec| rec.snapshot.value());
        Ok(rows)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        cs.validate()?;
        // Scope parity FIRST (K2 ordering): the libsql adapter's plain `apply`
        // runs `validate_batch` (which raises `ScopeMismatch`) BEFORE
        // `reject_working_band` (apply.rs:82-83), so a mixed-scope + working-band
        // batch must reject with the SCOPE class (`Backend`), never
        // `WorkingBandApply`, on BOTH backends. Hoisted here so the double byte-
        // mirrors that order — `apply_locked` re-runs the (idempotent) check for
        // the pure-scope path.
        check_scope_parity(&cs)?;
        // Working-band guard (H4 + K1 probe5): the general write unit must NOT
        // land a GDD working-band row — it is the residue `reconcile_working_band`
        // sweeps, so accepting it is silent data loss. Mirrors the libsql adapter's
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

        let mut cs = cs;
        cs.validate()?;

        // Scope parity hoisted BEFORE the gate (K2): the adapter's `validate_batch`
        // (apply.rs:153) rejects a foreign-scope node/edge before any CAS gate, so a
        // mixed-scope + stale-CAS batch must reject with the scope class here too,
        // not the gate's `CasDrift`. `apply_locked` keeps its own copy for plain
        // `apply`; running it here matches the adapter's pre-gate ordering exactly.
        check_scope_parity(&cs)?;

        // H1 (runtime-proven BLOCKER): a CAS batch carrying TWO rows for one node
        // identity is a caller bug — `apply_locked`'s ordered same-`version_start`
        // upsert would silently in-place clobber the CAS-anchored row (the
        // `[thing@v2 open, thing@v2 closed@v3]` counterexample lands the identity
        // dead). Reject BOTH intents up-front, mirroring the adapter's
        // `reject_duplicate_cas_identity`, before any gate/graft/write.
        {
            let mut seen = std::collections::BTreeSet::new();
            for node in &cs.nodes {
                if !seen.insert(node.core.id.clone()) {
                    return Err(StorageError::CasDrift {
                        id: node.core.id.clone(),
                        detail: "apply_cas batch carries multiple rows for one node identity"
                            .to_string(),
                    });
                }
            }
            // J1: the SAME clobber hazard on EDGES — a batch
            // `[E@v2 open, E@v2 closed-at-v3]` would land the edge with NO open
            // row (HEAD edge count 0) yet return Ok. Key on the ON CONFLICT tuple
            // MINUS version_start (scope uniform per batch), mirroring the
            // adapter's `reject_duplicate_cas_identity` edge arm.
            let mut seen_edges = std::collections::BTreeSet::new();
            for edge in &cs.edges {
                let key = (
                    edge.from.as_str().to_string(),
                    edge.to.as_str().to_string(),
                    edge.edge_family.as_str().to_string(),
                    edge.relation_kind.as_deref().unwrap_or("").to_string(),
                );
                if !seen_edges.insert(key) {
                    return Err(StorageError::CasDrift {
                        id: edge.from.clone(),
                        detail: "apply_cas batch carries multiple rows for one edge identity"
                            .to_string(),
                    });
                }
            }
        }

        // Pre-transaction fail-loud guards mirroring the libsql adapter (DL-46.5,
        // making this double a FULL mirror):
        if let CasIntent::VeracityWrite { anchors } = &expect.intent {
            // (0) anchor-map completeness (G1): an EMPTY map gates nothing, and a
            //     map OMITTING the gated root would leave its veracity ungated /
            //     silently grafted away — both LOUD rejects, mirroring the adapter.
            if anchors.is_empty() {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    detail: "VeracityWrite anchors map is empty".to_string(),
                });
            }
            if !anchors.contains_key(&expect.node_id) {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    detail: "VeracityWrite anchors map omits the gated node_id".to_string(),
                });
            }
            // J2: eviction is unanchored destructive re-ingest machinery — it has
            // no place in a veracity CAS. Reject LOUD, mirroring the adapter.
            if !cs.evict_file_paths.is_empty() {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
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
                        detail: "veracity anchor names a node absent from the batch".to_string(),
                    });
                };
                if node.version.version_end.is_some() {
                    return Err(StorageError::CasDrift {
                        id: id.clone(),
                        detail: "veracity write batch row is closed but must land open at HEAD"
                            .to_string(),
                    });
                }
                if node.version.version_start <= anchor.expected_version_start {
                    return Err(StorageError::CasDrift {
                        id: id.clone(),
                        detail: "veracity write must advance version_start".to_string(),
                    });
                }
            }
        }
        // (c) batch-must-contain-gated-node (both intents).
        if !cs.nodes.iter().any(|n| n.core.id == expect.node_id) {
            return Err(StorageError::CasDrift {
                id: expect.node_id.clone(),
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

        // Gate — intent-selected, mirroring the libsql adapter (M4). `Structural`
        // checks ONE node on version_start + `region_hash`; `VeracityWrite` checks
        // EVERY anchored node in the map on version_start + `content_fingerprint`
        // (DL-46.1), any drifted OR absent open row a LOUD `CasDrift`.
        //
        // The lookup is SCOPE-FILTERED (G3a — mirrors the adapter's open_cas_row
        // scope_kind/artifact_id/branch filter) and DUPLICATE-DETECTING (G3b — a
        // second open row for one identity is corrupt lineage, LOUD like the
        // adapter, never a CAS against an arbitrary one).
        let cs_scope = cs.scope.clone();
        let open_row = |inner: &Inner, id: &NodeId| -> Result<Option<Node>, StorageError> {
            let mut matches = inner.rows.iter().filter(|row| {
                row.node.version.is_open()
                    && row.node.core.scope == cs_scope
                    && &row.node.core.id == id
            });
            let first = matches.next().map(|row| row.node.clone());
            if first.is_some() && matches.next().is_some() {
                return Err(StorageError::CasDrift {
                    id: id.clone(),
                    detail: "multiple open rows for identity (corrupt version lineage)".to_string(),
                });
            }
            Ok(first)
        };
        match &expect.intent {
            CasIntent::Structural {
                expected_region_hash,
            } => {
                let Some(row) = open_row(&inner, &expect.node_id)? else {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        detail: "no open row for node identity".to_string(),
                    });
                };
                if row.version.version_start != expect.expected_version_start {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        detail: "version_start drifted".to_string(),
                    });
                }
                let region = row.core.locator.as_ref().map(|l| &l.region_hash);
                if region != Some(expected_region_hash) {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        detail: "region_hash drifted".to_string(),
                    });
                }
            }
            CasIntent::VeracityWrite { anchors } => {
                for (id, anchor) in anchors {
                    let Some(row) = open_row(&inner, id)? else {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            detail: "no open row for node identity".to_string(),
                        });
                    };
                    if row.version.version_start != anchor.expected_version_start {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            detail: "version_start drifted".to_string(),
                        });
                    }
                    if row.core.content_fingerprint() != anchor.expected_content_hash {
                        return Err(StorageError::CasDrift {
                            id: id.clone(),
                            detail: "content_hash drifted".to_string(),
                        });
                    }
                }
            }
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
                let keep_caller_veracity = match &expect.intent {
                    CasIntent::VeracityWrite { anchors } => anchors.contains_key(&node.core.id),
                    CasIntent::Structural { .. } => false,
                };
                if !keep_caller_veracity {
                    node.core.veracity = open.core.veracity;
                }
            }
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
            .map(|row| SearchHit {
                id: row.node.core.id.clone(),
                kind: row.node.core.kind.clone(),
                name: row.node.core.name.clone(),
                language: None,
                score: 1.0,
                veracity: row.node.core.veracity,
            })
            .collect();
        Ok(Page::complete(hits))
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        let inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");
        // Open (HEAD) rows only — the SAME `version.is_open()` HEAD predicate
        // every other read here uses, matching the libsql adapter's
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
    use hylla_model::{ArtifactRef, HashHex, NodeIdBuilder, Scope, Snapshot, SnapshotWindow};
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
}
