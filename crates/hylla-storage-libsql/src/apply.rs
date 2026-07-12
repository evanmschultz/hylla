//! `LibsqlStorage::apply` — the sole write primitive, with real
//! window-closing.
//!
//! Every node/edge write goes through the same two-step identity-triple
//! upsert: (1) close any still-open row sharing this identity but an
//! earlier `version_start` (an `UPDATE ... SET version_end = ...` that never
//! deletes the row — the closed row physically remains, which is what makes
//! `as_of_version` reads possible later), then (2) insert the new row (or,
//! if a row already exists at exactly this `version_start`, update it in
//! place — a re-apply of the same version is idempotent, not a new history
//! entry). Both steps for every node/edge in the batch, plus any
//! `evict_file_paths` closes, run inside ONE libsql transaction so the whole
//! `ChangeSet` lands atomically or not at all (SPEC "the sole atomic write
//! primitive" ruling).

use hylla_model::{
    ApplyReport, ChangeSet, ConfidenceTier, Edge, EnrichmentStatus, Node, Version, VersionWindow,
};
use libsql::TransactionBehavior;

use crate::{LibsqlError, LibsqlStorage, scope_columns};

/// Renders a [`ConfidenceTier`] as the string stored in the `edges.
/// confidence_tier` column — matches the wire form
/// [`ConfidenceTier`]'s own `SCREAMING_SNAKE_CASE` serde rename, so a value
/// read back and JSON-serialized elsewhere is byte-identical to what is
/// stored here.
fn confidence_tier_str(tier: ConfidenceTier) -> &'static str {
    match tier {
        ConfidenceTier::Extracted => "EXTRACTED",
        ConfidenceTier::Inferred => "INFERRED",
        ConfidenceTier::Ambiguous => "AMBIGUOUS",
    }
}

/// Renders an [`EnrichmentStatus`] as the string stored in the promoted
/// `nodes.enrichment_status` column — byte-identical to the value's own
/// `snake_case` serde rename inside `enrichment_json`, so the queryable
/// column and the lossless blob never disagree on the wire spelling.
fn enrichment_status_str(status: EnrichmentStatus) -> &'static str {
    match status {
        EnrichmentStatus::Enriched => "enriched",
        EnrichmentStatus::EnrichmentIneligible => "enrichment_ineligible",
    }
}

impl LibsqlStorage {
    /// Applies `cs` atomically: every node/edge upsert and every file
    /// eviction in the batch lands, or none of it does.
    ///
    /// # Errors
    /// - [`LibsqlError::Validation`] if any node/edge in `cs` fails its own
    ///   validation (checked BEFORE any write, so a failure here guarantees
    ///   zero writes happened).
    /// - [`LibsqlError::ScopeMismatch`] if a node/edge declares a `scope`
    ///   different from `cs.scope`.
    /// - [`LibsqlError::EvictionRequiresVersion`] if `evict_file_paths` is
    ///   non-empty but the batch carries no nodes/edges to derive a write
    ///   version from.
    /// - [`LibsqlError::Backend`]/[`LibsqlError::Json`] on a libsql or
    ///   locator/enrichment serialization failure — the transaction is
    ///   dropped without committing, rolling back any partial work.
    pub async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, LibsqlError> {
        cs.validate()?;

        for node in &cs.nodes {
            if node.core.scope != cs.scope {
                return Err(LibsqlError::ScopeMismatch {
                    expected: cs.scope.clone(),
                    actual: node.core.scope.clone(),
                });
            }
        }
        for edge in &cs.edges {
            if edge.scope != cs.scope {
                return Err(LibsqlError::ScopeMismatch {
                    expected: cs.scope.clone(),
                    actual: edge.scope.clone(),
                });
            }
        }

        // The version this batch writes at, derived from its own content —
        // an eviction with no accompanying nodes/edges has no version to
        // close prior windows at, so it is rejected rather than guessed.
        let batch_version: Option<Version> = cs
            .nodes
            .iter()
            .map(|n| n.version.version_start)
            .chain(cs.edges.iter().map(|e| e.version.version_start))
            .max();

        if !cs.evict_file_paths.is_empty() && batch_version.is_none() {
            return Err(LibsqlError::EvictionRequiresVersion);
        }

        let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        let mut windows_closed: u64 = 0;

        // Evictions run first: closing every still-open node under an
        // evicted path before any of this batch's own nodes are inserted,
        // so a re-ingest that both evicts and re-adds nodes for the same
        // path never has its own new rows swept up by the eviction.
        if let Some(version) = batch_version {
            for path in &cs.evict_file_paths {
                let closed = tx
                    .execute(
                        "UPDATE nodes SET version_end = ?1
                         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                           AND file_path = ?5 AND version_end IS NULL",
                        (
                            version.value(),
                            scope_kind,
                            artifact_id,
                            branch,
                            path.as_str(),
                        ),
                    )
                    .await?;
                windows_closed += closed;
            }
        }

        for node in &cs.nodes {
            windows_closed += apply_node(&tx, scope_kind, artifact_id, branch, node).await?;
        }
        for edge in &cs.edges {
            windows_closed += apply_edge(&tx, scope_kind, artifact_id, branch, edge).await?;
        }

        let mut report = ApplyReport::for_changeset(&cs);
        report.windows_closed = windows_closed;

        tx.commit().await?;
        Ok(report)
    }
}

/// Closes any open prior window for `node`'s identity, then upserts its row
/// at its own `version_start`. Returns how many rows the close step
/// affected (0 or 1 — an identity has at most one open row at a time).
async fn apply_node(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node: &Node,
) -> Result<u64, LibsqlError> {
    let node_id = node.core.id.as_str();
    let new_start = node.version.version_start.value();

    let closed =
        close_open_node_window(tx, scope_kind, artifact_id, branch, node_id, new_start).await?;

    let file_path = node
        .core
        .locator
        .as_ref()
        .map(|l| l.file_path.as_str().to_string());
    let locator_json = node
        .core
        .locator
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let enrichment_json = node
        .enrichment
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    // Promoted queryable projections of the enrichment record — written from
    // the same `Option<Enrichment>` as `enrichment_json` (their source of
    // truth) so a filter over these columns can never disagree with the blob.
    let enrichment_status = node
        .enrichment
        .as_ref()
        .map(|e| enrichment_status_str(e.status));
    let review_due = node.enrichment.as_ref().map(|e| i64::from(e.review_due));
    let review_pass = node.enrichment.as_ref().map(|e| i64::from(e.review_pass));
    let version_end = node.version.version_end.map(Version::value);
    let content = node.core.content.clone();

    tx.execute(
        "INSERT INTO nodes
            (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
             locator_json, version_start, version_end, enrichment_json,
             enrichment_status, review_due, review_pass, content)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (scope_kind, artifact_id, branch, node_id, version_start) DO UPDATE SET
            kind = excluded.kind,
            name = excluded.name,
            file_path = excluded.file_path,
            locator_json = excluded.locator_json,
            version_end = excluded.version_end,
            enrichment_json = excluded.enrichment_json,
            enrichment_status = excluded.enrichment_status,
            review_due = excluded.review_due,
            review_pass = excluded.review_pass,
            content = excluded.content",
        (
            scope_kind,
            artifact_id,
            branch,
            node_id,
            node.core.kind.as_str(),
            node.core.name.as_str(),
            file_path,
            locator_json,
            new_start,
            version_end,
            enrichment_json,
            enrichment_status,
            review_due,
            review_pass,
            content,
        ),
    )
    .await?;

    Ok(closed)
}

/// Closes any open prior window for `edge`'s identity, then upserts its row
/// at its own `version_start`. See [`apply_node`] for the shared shape.
async fn apply_edge(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
) -> Result<u64, LibsqlError> {
    let from_id = edge.from.as_str();
    let to_id = edge.to.as_str();
    let edge_family = edge.edge_family.as_str();
    // Empty-string sentinel encodes `relation_kind = None` (contains /
    // defines_value_of). Stored NOT NULL so it participates in the identity
    // PRIMARY KEY — a NULL there would be treated as distinct per row by
    // SQLite and break forward-only window-closing for non-depends_on edges.
    let relation_kind = edge.relation_kind.as_deref().unwrap_or("");
    let new_start = edge.version.version_start.value();

    let closed = close_open_edge_window(
        tx,
        scope_kind,
        artifact_id,
        branch,
        from_id,
        to_id,
        edge_family,
        relation_kind,
        new_start,
    )
    .await?;

    let version_end = edge.version.version_end.map(Version::value);

    tx.execute(
        "INSERT INTO edges
            (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
             algo_provenance, confidence, confidence_tier, version_start, version_end)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
         DO UPDATE SET
            algo_provenance = excluded.algo_provenance,
            confidence = excluded.confidence,
            confidence_tier = excluded.confidence_tier,
            version_end = excluded.version_end",
        (
            scope_kind,
            artifact_id,
            branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
            edge.algo_provenance.as_str(),
            f64::from(edge.confidence),
            confidence_tier_str(edge.confidence_tier),
            new_start,
            version_end,
        ),
    )
    .await?;

    Ok(closed)
}

/// Looks up the single open row (if any) for a node identity and, when the
/// new write is strictly forward of it, closes it. Returns 0/1 closed rows.
///
/// This performs the forward-only check EXPLICITLY (via
/// [`VersionWindow::close`], the domain model's own guard) rather than
/// relying on a `WHERE version_start < ?1` filter on the `UPDATE` — that
/// filter alone silently no-ops (0 rows affected, no error) on a backward or
/// duplicate write, leaving the stale row open and letting the unconditional
/// `INSERT` that follows create a SECOND open row for the same identity,
/// which corrupts the crate's own "at most one open row per identity"
/// invariant that real `as_of_version` reads depend on. Looking the open row
/// up first lets a backward write fail loudly with [`LibsqlError::Version`]
/// instead.
///
/// # Errors
/// [`LibsqlError::Version`] if an open row exists whose `version_start` is
/// not strictly less than `new_start` (i.e. the write is backward or, if
/// truly a duplicate of the SAME `version_start`, is left untouched here and
/// handled by the caller's `ON CONFLICT` upsert instead of being treated as
/// a window close).
#[allow(clippy::too_many_arguments)]
async fn close_open_node_window(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &str,
    new_start: i64,
) -> Result<u64, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT version_start FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND version_end IS NULL",
            (scope_kind, artifact_id, branch, node_id),
        )
        .await?;

    let Some(row) = rows.next().await? else {
        // No prior open row for this identity — nothing to close.
        return Ok(0);
    };
    let open_start: i64 = row.get(0)?;

    if open_start == new_start {
        // A re-apply of the SAME version is idempotent in-place via the
        // caller's `ON CONFLICT` upsert, not a window close.
        return Ok(0);
    }

    // Enforce forward-only via the domain model's own guard — never a raw
    // comparison re-derived here.
    VersionWindow::open(Version::new(open_start)).close(Version::new(new_start))?;

    tx.execute(
        "UPDATE nodes SET version_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
           AND version_start = ?6 AND version_end IS NULL",
        (
            new_start,
            scope_kind,
            artifact_id,
            branch,
            node_id,
            open_start,
        ),
    )
    .await?;

    Ok(1)
}

/// Edge counterpart of [`close_open_node_window`] — identical shape, keyed
/// on the edge identity tuple `(from_id, to_id, edge_family, relation_kind)`
/// instead of a single `node_id`. See that function's doc comment for why the
/// open row is looked up and validated explicitly rather than relying on a
/// raw `<` filter.
///
/// # Errors
/// [`LibsqlError::Version`] under the same condition as
/// [`close_open_node_window`].
#[allow(clippy::too_many_arguments)]
async fn close_open_edge_window(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    from_id: &str,
    to_id: &str,
    edge_family: &str,
    relation_kind: &str,
    new_start: i64,
) -> Result<u64, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT version_start FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND version_end IS NULL",
            (
                scope_kind,
                artifact_id,
                branch,
                from_id,
                to_id,
                edge_family,
                relation_kind,
            ),
        )
        .await?;

    let Some(row) = rows.next().await? else {
        return Ok(0);
    };
    let open_start: i64 = row.get(0)?;

    if open_start == new_start {
        return Ok(0);
    }

    VersionWindow::open(Version::new(open_start)).close(Version::new(new_start))?;

    tx.execute(
        "UPDATE edges SET version_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
           AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
           AND version_start = ?9 AND version_end IS NULL",
        (
            new_start,
            scope_kind,
            artifact_id,
            branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
            open_start,
        ),
    )
    .await?;

    Ok(1)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, Enrichment, EnrichmentStatus, NodeCore, NodeIdBuilder, Scope, VersionWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node_at(version_start: i64) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("thing").build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: "thing".into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(version_start)),
            enrichment: None,
        }
    }

    fn changeset_with(nodes: Vec<Node>) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        }
    }

    /// The acceptance test this unit exists for: apply twice at increasing
    /// versions for the same node identity, and confirm BOTH rows are
    /// physically present afterward — the first with a closed window, the
    /// second still open. This is what "real time-travel, not a Go-MVP-style
    /// version_end column nobody ever writes" means concretely.
    #[tokio::test]
    async fn second_apply_closes_the_first_rows_window_and_both_rows_survive() {
        let storage = store().await;

        let report1 = storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("first apply");
        assert_eq!(report1.nodes_written, 1);
        assert_eq!(report1.windows_closed, 0);

        let report2 = storage
            .apply(changeset_with(vec![node_at(2)]))
            .await
            .expect("second apply");
        assert_eq!(report2.nodes_written, 1);
        assert_eq!(report2.windows_closed, 1);

        let mut rows = storage
            .conn
            .query(
                "SELECT version_start, version_end FROM nodes
                 WHERE node_id = ?1 ORDER BY version_start",
                [NodeIdBuilder::new(&artifact())
                    .segment("thing")
                    .build()
                    .as_str()],
            )
            .await
            .expect("query rows");

        let first = rows.next().await.unwrap().expect("first row present");
        let first_start: i64 = first.get(0).unwrap();
        let first_end: Option<i64> = first.get(1).unwrap();
        assert_eq!(first_start, 1);
        assert_eq!(
            first_end,
            Some(2),
            "first row's window must be closed at v2"
        );

        let second = rows.next().await.unwrap().expect("second row present");
        let second_start: i64 = second.get(0).unwrap();
        let second_end: Option<i64> = second.get(1).unwrap();
        assert_eq!(second_start, 2);
        assert_eq!(second_end, None, "second row must still be open (HEAD)");

        assert!(
            rows.next().await.unwrap().is_none(),
            "exactly two rows total"
        );
    }

    #[tokio::test]
    async fn reapplying_the_same_version_updates_in_place_not_a_new_row() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .unwrap();

        let mut repeat = node_at(1);
        repeat.core.name = "renamed".into();
        let report = storage
            .apply(changeset_with(vec![repeat]))
            .await
            .expect("re-apply same version");
        assert_eq!(
            report.windows_closed, 0,
            "same version_start is not a prior window"
        );

        let mut rows = storage
            .conn
            .query("SELECT name FROM nodes", ())
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("one row");
        let name: String = row.get(0).unwrap();
        assert_eq!(name, "renamed");
        assert!(
            rows.next().await.unwrap().is_none(),
            "still exactly one row"
        );
    }

    /// Regression test for the adversarial-QA finding: applying a node at
    /// `version_start=5` (opening a row), then applying the SAME identity at
    /// `version_start=2` (backward) must be REJECTED with
    /// `LibsqlError::Version`, and must leave exactly the original open row
    /// in place — never a second, simultaneously-open row for one identity.
    #[tokio::test]
    async fn backward_version_write_is_rejected_and_does_not_open_a_second_row() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![node_at(5)]))
            .await
            .expect("first apply opens v5");

        let err = storage
            .apply(changeset_with(vec![node_at(2)]))
            .await
            .expect_err("backward write must be rejected");
        assert!(
            matches!(err, LibsqlError::Version(_)),
            "expected LibsqlError::Version, got {err:?}"
        );

        let mut rows = storage
            .conn
            .query(
                "SELECT version_start, version_end FROM nodes WHERE node_id = ?1",
                [NodeIdBuilder::new(&artifact())
                    .segment("thing")
                    .build()
                    .as_str()],
            )
            .await
            .expect("query rows");

        let only = rows
            .next()
            .await
            .unwrap()
            .expect("exactly one row survives");
        let start: i64 = only.get(0).unwrap();
        let end: Option<i64> = only.get(1).unwrap();
        assert_eq!(start, 5, "the original v5 row must be untouched");
        assert_eq!(end, None, "the original v5 row must still be open");
        assert!(
            rows.next().await.unwrap().is_none(),
            "no second row was created by the rejected backward write"
        );

        // A subsequent FORWARD write still succeeds and closes v5 normally —
        // proving the rejection above did not corrupt state for later valid
        // writes.
        let report = storage
            .apply(changeset_with(vec![node_at(10)]))
            .await
            .expect("forward apply after a rejected backward write");
        assert_eq!(report.windows_closed, 1);
    }

    #[tokio::test]
    async fn scope_mismatch_between_node_and_changeset_is_rejected() {
        let storage = store().await;
        let other = ArtifactRef::new("github.com/me/other", "main").unwrap();
        let mut node = node_at(1);
        node.core.scope = Scope::Artifact(other);

        let err = storage.apply(changeset_with(vec![node])).await.unwrap_err();
        assert!(matches!(err, LibsqlError::ScopeMismatch { .. }));
    }

    #[tokio::test]
    async fn eviction_without_any_content_is_rejected() {
        let storage = store().await;
        let mut cs = changeset_with(vec![]);
        cs.evict_file_paths.push("src/old.rs".into());

        let err = storage.apply(cs).await.unwrap_err();
        assert!(matches!(err, LibsqlError::EvictionRequiresVersion));
    }

    #[tokio::test]
    async fn invalid_node_fails_validation_before_any_write() {
        let storage = store().await;
        let mut bad = node_at(1);
        bad.core.name = Default::default();

        let err = storage.apply(changeset_with(vec![bad])).await.unwrap_err();
        assert!(matches!(err, LibsqlError::Validation(_)));

        let mut rows = storage.conn.query("SELECT * FROM nodes", ()).await.unwrap();
        assert!(
            rows.next().await.unwrap().is_none(),
            "zero writes on validation failure"
        );
    }

    /// Builds an enriched node under a distinct identity `segment`, carrying a
    /// fully-populated [`Enrichment`] record for round-trip / filter proofs.
    fn enriched_node(segment: &str, status: EnrichmentStatus, review_pass: u32) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(1)),
            enrichment: Some(Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: matches!(status, EnrichmentStatus::Enriched),
                last_reviewed_at: None,
                review_pass,
                status,
                summary: format!("grounded summary for {segment}"),
            }),
        }
    }

    /// ACCEPTANCE (U3): the promoted `enrichment_status` column filters at the
    /// storage layer — `WHERE enrichment_status = 'enriched'` returns ONLY the
    /// enriched node, never the ineligible one, without deserializing any
    /// blob. Proves the column is real, populated by `apply`, and selective.
    #[tokio::test]
    async fn where_enrichment_status_filters_correctly() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![
                enriched_node("enriched_fn", EnrichmentStatus::Enriched, 2),
                enriched_node("stub_fn", EnrichmentStatus::EnrichmentIneligible, 0),
            ]))
            .await
            .expect("apply two enriched nodes");

        let mut rows = storage
            .conn
            .query(
                "SELECT node_id, review_due, review_pass FROM nodes
                 WHERE enrichment_status = ?1",
                ["enriched"],
            )
            .await
            .expect("filter by enrichment_status");

        let row = rows
            .next()
            .await
            .unwrap()
            .expect("one enriched row matches");
        let node_id: String = row.get(0).unwrap();
        let review_due: i64 = row.get(1).unwrap();
        let review_pass: i64 = row.get(2).unwrap();
        assert!(
            node_id.ends_with("enriched_fn"),
            "matched the enriched node, got {node_id}"
        );
        assert_eq!(review_due, 1, "promoted review_due mirrors the record");
        assert_eq!(review_pass, 2, "promoted review_pass mirrors the record");
        assert!(
            rows.next().await.unwrap().is_none(),
            "the ineligible node must NOT match enrichment_status = 'enriched'"
        );

        // Symmetric proof the other bucket is also selectable.
        let mut ineligible = storage
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE enrichment_status = ?1",
                ["enrichment_ineligible"],
            )
            .await
            .expect("filter ineligible");
        let count: i64 = ineligible.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 1, "exactly the one ineligible node");
    }

    /// The full [`Enrichment`] struct survives an `apply` → `get_node` round
    /// trip byte-for-byte — the promoted columns are a redundant query
    /// surface, NOT a replacement, so hydration still comes losslessly from
    /// `enrichment_json` (summary prose, provenance, timestamps intact).
    #[tokio::test]
    async fn enrichment_round_trips_losslessly_through_storage() {
        let storage = store().await;
        let node = enriched_node("round_trip_fn", EnrichmentStatus::Enriched, 7);
        let expected = node.enrichment.clone();

        storage
            .apply(changeset_with(vec![node]))
            .await
            .expect("apply enriched node");

        let back = storage
            .get_node(
                &Scope::Artifact(artifact()),
                &NodeIdBuilder::new(&artifact())
                    .segment("round_trip_fn")
                    .build(),
            )
            .await
            .expect("read enriched node back");

        assert_eq!(
            back.enrichment, expected,
            "the whole Enrichment record must round-trip losslessly via enrichment_json"
        );
    }
}
