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

/// Everything the in-memory backend owns, behind one lock. Every trait
/// method below locks, does purely synchronous work, and drops the guard
/// before returning — there is no `.await` inside a held lock.
#[derive(Default)]
struct Inner {
    artifacts: HashMap<ArtifactRef, ArtifactMeta>,
    rows: Vec<StoredRow>,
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

        let mut inner = self
            .inner
            .lock()
            .expect("self-test mutex is never poisoned");

        // Pass 1: check every node's forward-only constraint against
        // current state WITHOUT mutating anything, so a single violation
        // rejects the whole batch (all-or-nothing) with zero writes.
        for node in &cs.nodes {
            if let Some(existing) = inner.rows.iter().find(|row| {
                row.node.version.is_open()
                    && row.node.core.scope == node.core.scope
                    && row.node.core.id == node.core.id
            }) && !node
                .version
                .version_start
                .is_forward_from(existing.node.version.version_start)
            {
                return Err(StorageError::Backend(Box::new(NotForwardError {
                    id: node.core.id.clone(),
                    attempted: node.version.version_start.value(),
                    current: existing.node.version.version_start.value(),
                })));
            }
        }

        // Pass 2: everything validated — perform the writes.
        let mut windows_closed = 0u64;
        for node in &cs.nodes {
            if let Some(existing_idx) = inner.rows.iter().position(|row| {
                row.node.version.is_open()
                    && row.node.core.scope == node.core.scope
                    && row.node.core.id == node.core.id
            }) {
                let closed = inner.rows[existing_idx]
                    .node
                    .version
                    .close(node.version.version_start)
                    .expect("forward-only already checked in pass 1");
                inner.rows[existing_idx].node.version = closed;
                windows_closed += 1;
            }
            let seq = inner.next_seq;
            inner.next_seq += 1;
            inner.rows.push(StoredRow {
                seq,
                node: node.clone(),
            });
        }

        let mut report = ApplyReport::for_changeset(&cs);
        report.windows_closed = windows_closed;
        Ok(report)
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        let mut cs = cs;
        // A real in-memory compare-and-set (SPEC §6.7.6.2), not a stub: the
        // edited node's open row must still match `expect` on BOTH
        // `version_start` (closes ABA) AND `region_hash` (content anchor), or
        // the write is refused LOUD with `CasDrift` — mirroring the libsql
        // adapter's gate so this harness double keeps the same contract.
        {
            let inner = self
                .inner
                .lock()
                .expect("self-test mutex is never poisoned");
            let open = inner
                .rows
                .iter()
                .find(|row| row.node.version.is_open() && row.node.core.id == expect.node_id);
            let Some(row) = open else {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    detail: "no open row for node identity".to_string(),
                });
            };
            if row.node.version.version_start != expect.expected_version_start {
                return Err(StorageError::CasDrift {
                    id: expect.node_id.clone(),
                    detail: "version_start drifted".to_string(),
                });
            }
            // Region anchor is a STRUCTURAL-only gate. A `VeracityWrite`
            // (§14.4) targets a locator-less paper root with no `region_hash`,
            // so it gates on `version_start` alone (checked above) — mirroring
            // the libsql adapter's intent branch so this double stays a faithful
            // contract mirror.
            if !matches!(expect.intent, hylla_storage::CasIntent::VeracityWrite) {
                let region = row.node.core.locator.as_ref().map(|l| &l.region_hash);
                if region != Some(&expect.expected_region_hash) {
                    return Err(StorageError::CasDrift {
                        id: expect.node_id.clone(),
                        detail: "region_hash drifted".to_string(),
                    });
                }
            }

            // Enrichment graft (trait contract): a concurrent in-place summary
            // submit is invisible to the gate above, so the batch's enrichment
            // is replaced by each identity's CURRENT open-row enrichment —
            // mirroring the libsql adapter's same-transaction graft.
            for node in &mut cs.nodes {
                if let Some(open) = inner.rows.iter().find(|row| {
                    row.node.version.is_open()
                        && row.node.core.scope == node.core.scope
                        && row.node.core.id == node.core.id
                }) {
                    node.enrichment = open.node.enrichment.clone();
                }
            }
        }
        self.apply(cs).await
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

    fn edges(&self, _q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        // The contract suite covers node semantics only (edge coverage is
        // each adapter's own responsibility, per `fixtures::make_changeset`
        // doc comment) — an always-empty stream still satisfies the trait
        // and object-safety without pretending to a behavior nothing here
        // exercises.
        stream::iter(std::iter::empty()).boxed()
    }

    async fn edges_page(
        &self,
        _q: EdgeQuery,
        _limit: NonZeroU32,
        _after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        Ok(Page::complete(Vec::new()))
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
        // This backend stores NO edges (see `edges`), so `edge_count` is a
        // truthful 0 for its own state — never a fabricated count.
        Ok(GraphHead {
            node_count,
            edge_count: 0,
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
