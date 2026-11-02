//! Geometry history shares candidate atomicity, not node locator storage.

use hylla_model::{
    ArtifactRef, GenerationId, NodeId, Placement, PlacementWindow, Snapshot, SnapshotWindow,
};
use hylla_storage::{CandidatePlacementTarget, IngestCandidateApply, StoredPlacement};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{SqliteError, SqliteStorage};

fn invalid(detail: impl Into<String>) -> SqliteError {
    SqliteError::PlacementConflict(detail.into())
}

fn generation(raw: String) -> Result<GenerationId, SqliteError> {
    GenerationId::parse(raw).map_err(|error| invalid(error.to_string()))
}

fn window(start: i64, end: i64) -> Result<PlacementWindow, SqliteError> {
    PlacementWindow::snapshot(SnapshotWindow {
        version_start: Snapshot::new(start),
        version_end: (end != i64::MAX).then(|| Snapshot::new(end)),
    })
    .map_err(|error| invalid(error.to_string()))
}

pub(crate) fn history_on(
    conn: &Connection,
    artifact: &ArtifactRef,
    node: &NodeId,
    content: &GenerationId,
    published: bool,
) -> Result<Vec<StoredPlacement>, SqliteError> {
    let pending: Option<i64> = if published {
        conn.query_row("SELECT candidate_snapshot FROM ingest_checkpoints WHERE artifact_id=?1 AND branch=?2 AND state='applied'",
            params![artifact.artifact_id.as_str(), artifact.branch.as_str()], |row| row.get(0)).optional()?
    } else {
        None
    };
    let mut stmt = conn.prepare("SELECT uuid, file_path, start_byte, end_byte, start_line, start_col, end_line, end_col, snapshot_start, snapshot_end FROM placement_geometry WHERE artifact_id=?1 AND branch=?2 AND node_id=?3 AND content_uuid=?4 ORDER BY snapshot_start")?;
    let mut rows = stmt.query(params![
        artifact.artifact_id.as_str(),
        artifact.branch.as_str(),
        node.as_str(),
        content.as_str()
    ])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let start: i64 = row.get(8)?;
        let mut end: i64 = row.get(9)?;
        if pending == Some(start) {
            continue;
        }
        if pending == Some(end) {
            end = i64::MAX;
        }
        let geometry = hylla_model::PlacementGeometry {
            content_generation: content.clone(),
            file_path: row.get::<_, String>(1)?.into(),
            start_byte: u64::try_from(row.get::<_, i64>(2)?)
                .map_err(|_| invalid("negative stored placement start byte"))?,
            end_byte: u64::try_from(row.get::<_, i64>(3)?)
                .map_err(|_| invalid("negative stored placement end byte"))?,
            start_line: row.get(4)?,
            start_col: row.get(5)?,
            end_line: row.get(6)?,
            end_col: row.get(7)?,
        };
        geometry
            .validate()
            .map_err(|error| invalid(error.to_string()))?;
        result.push(StoredPlacement {
            uuid: generation(row.get(0)?)?,
            node_id: node.clone(),
            placement: Placement {
                geometry,
                valid_during: window(start, end)?,
            },
        });
    }
    for pair in result.windows(2) {
        if pair[0]
            .placement
            .valid_during
            .intersection(pair[1].placement.valid_during)
            .is_some()
        {
            return Err(invalid("overlapping geometry history"));
        }
    }
    Ok(result)
}

impl SqliteStorage {
    /// Drains published history for one exact content generation and scope.
    /// Source holders remain metadata; this does not validate region bytes.
    pub async fn placement_history(
        &self,
        artifact: &ArtifactRef,
        node: &NodeId,
        content: &GenerationId,
    ) -> Result<Vec<StoredPlacement>, SqliteError> {
        artifact
            .validate()
            .map_err(|error| invalid(error.to_string()))?;
        let (artifact, node, content) = (artifact.clone(), node.clone(), content.clone());
        self.conn.with_read(move |conn| {
            let owns: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND uuid=?4 AND content_source_version IS NULL)",
                params![artifact.artifact_id.as_str(), artifact.branch.as_str(), node.as_str(), content.as_str()], |row| row.get(0))?;
            if !owns { return Err(invalid("content generation absent, foreign or linked")); }
            history_on(conn, &artifact, &node, &content, true)
        }).await
    }
}

/// The selected generation is the concurrency guard; its original row owns bytes.
pub(crate) fn selected_owner_on(
    conn: &Connection,
    artifact: &ArtifactRef,
    guard: &hylla_storage::CandidateGenerationGuard,
) -> Result<GenerationId, SqliteError> {
    let selected: Option<(Option<i64>, Option<Vec<u8>>)> = conn.query_row(
        "SELECT content_source_version, CAST(content AS BLOB) FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND uuid=?4 AND version_start=?5 AND version_end IS NULL",
        params![artifact.artifact_id.as_str(), artifact.branch.as_str(), guard.node_id.as_str(), guard.expected_uuid, guard.expected_version_start.value()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    let (owner_start, local) =
        selected.ok_or_else(|| invalid("selected geometry generation drifted"))?;
    let Some(owner_start) = owner_start else {
        return generation(guard.expected_uuid.clone());
    };
    if local.is_some() || owner_start >= guard.expected_version_start.value() {
        return Err(invalid("invalid original geometry ownership"));
    }
    let owner: Option<String> = conn.query_row(
        "SELECT uuid FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_start=?4 AND content_source_version IS NULL",
        params![artifact.artifact_id.as_str(), artifact.branch.as_str(), guard.node_id.as_str(), owner_start],
        |row| row.get(0),
    ).optional()?;
    generation(owner.ok_or_else(|| invalid("original geometry owner absent or linked"))?)
}

impl SqliteStorage {
    /// Reads geometry through an exact live selected-generation guard.
    ///
    /// # Errors
    /// Refuses stale generations, linked owners and inconsistent geometry history.
    pub async fn candidate_placement(
        &self,
        artifact: &ArtifactRef,
        guard: &hylla_storage::CandidateGenerationGuard,
    ) -> Result<Option<StoredPlacement>, SqliteError> {
        let (artifact, guard) = (artifact.clone(), guard.clone());
        self.conn
            .with_read(move |conn| {
                let owner = selected_owner_on(conn, &artifact, &guard)?;
                Ok(history_on(conn, &artifact, &guard.node_id, &owner, true)?
                    .into_iter()
                    .find(|row| {
                        row.placement
                            .valid_during
                            .as_snapshot()
                            .version_end
                            .is_none()
                    }))
            })
            .await
    }
}

/// Guards run before any candidate effect, including summary invalidations.
pub(crate) fn validate(
    conn: &Connection,
    request: &IngestCandidateApply,
) -> Result<(), SqliteError> {
    let mut seen = std::collections::HashSet::new();
    for effect in &request.geometry_effects {
        let id = effect.target.node_id();
        if !seen.insert(id) {
            return Err(invalid("duplicate geometry target"));
        }
        let bounds = effect.valid_during.as_snapshot();
        if bounds.version_start != request.candidate || bounds.version_end.is_some() {
            return Err(invalid("geometry effect requires open candidate window"));
        }
        i64::try_from(effect.coordinates.start_byte)
            .map_err(|_| invalid("start byte exceeds SQLite integer"))?;
        i64::try_from(effect.coordinates.end_byte)
            .map_err(|_| invalid("end byte exceeds SQLite integer"))?;
        let content = match &effect.target {
            CandidatePlacementTarget::CandidateNew(_) => {
                if effect.expected.is_some()
                    || !request.changes.nodes.iter().any(|node| {
                        node.core.id == *id
                            && node.version.version_start == request.candidate
                            && node.version.version_end.is_none()
                    })
                {
                    return Err(invalid("new geometry target is not an open candidate node"));
                }
                // Validation needs an identity, but insertion resolves the actual UUID.
                GenerationId::parse("00000000-0000-0000-0000-000000000000")
                    .map_err(|error| invalid(error.to_string()))?
            }
            CandidatePlacementTarget::Existing(guard) => {
                if request
                    .expected_base
                    .is_none_or(|base| guard.expected_version_start > base)
                    || guard.expected_version_start >= request.candidate
                    || request.changes.nodes.iter().any(|node| node.core.id == *id)
                {
                    return Err(invalid("invalid existing geometry generation guard"));
                }
                let content = selected_owner_on(conn, &request.artifact, guard)?;
                let path: Option<String> = conn.query_row(
                    "SELECT file_path FROM nodes WHERE uuid=?1",
                    [guard.expected_uuid.as_str()],
                    |row| row.get(0),
                )?;
                let retired = request.changes.evict_file_paths.iter().any(|evict| {
                    crate::ingest_checkpoint::candidate_file_contains(
                        request,
                        evict.as_str(),
                        id,
                        path.as_deref(),
                    )
                });
                if retired
                    && !request
                        .retained_nodes
                        .iter()
                        .any(|keep| keep.generation == *guard)
                {
                    return Err(invalid("existing geometry target will be retired"));
                }
                let observed = history_on(conn, &request.artifact, id, &content, false)?;
                let open = observed.into_iter().find(|row| {
                    row.placement
                        .valid_during
                        .as_snapshot()
                        .version_end
                        .is_none()
                });
                if open != effect.expected {
                    return Err(invalid("geometry UUID, window or coordinates drifted"));
                }
                if effect.expected.as_ref().is_some_and(|row| {
                    row.placement.valid_during.as_snapshot().version_start >= request.candidate
                }) {
                    return Err(invalid("geometry replacement is not forward"));
                }
                content
            }
        };
        effect
            .coordinates
            .for_generation(content)
            .validate()
            .map_err(|error| invalid(error.to_string()))?;
    }
    Ok(())
}

// Geometry must drive the join so unrelated scope nodes add no owner probes.
// CROSS JOIN fixes loop order; the partial index excludes closed geometry.
const OPEN_GEOMETRY_OWNERS_SQL: &str = "SELECT n.uuid, n.version_start, g.snapshot_start
         FROM placement_geometry g INDEXED BY idx_placement_geometry_open
         CROSS JOIN nodes n
         WHERE g.artifact_id=?1 AND g.branch=?2
           AND g.snapshot_end=9223372036854775807
           AND n.uuid=g.content_uuid
           AND n.artifact_id=g.artifact_id AND n.branch=g.branch
           AND n.scope_kind='artifact' AND n.artifact_id=?1 AND n.branch=?2
           AND n.content_source_version IS NULL
           AND EXISTS (SELECT 1 FROM nodes live
               WHERE live.scope_kind=n.scope_kind AND live.artifact_id=n.artifact_id
                 AND live.branch=n.branch AND live.node_id=n.node_id
                 AND live.version_end IS NULL
                 AND (live.version_start < ?3 OR live.version_start % ?3=0)
                 AND COALESCE(live.content_source_version, live.version_start)=n.version_start)";

/// Only owners open before this batch can contribute a new retirement.
pub(crate) fn open_geometry_owners(
    conn: &Connection,
    scope_kind: &str,
    artifact: &str,
    branch: &str,
) -> Result<Vec<String>, SqliteError> {
    if scope_kind != "artifact" {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(OPEN_GEOMETRY_OWNERS_SQL)?;
    let mut rows = stmt.query(params![artifact, branch, Snapshot::SCALE])?;
    let mut owners = Vec::new();
    while let Some(row) = rows.next()? {
        let owner_start = Snapshot::new(row.get(1)?);
        let geometry_start = Snapshot::new(row.get(2)?);
        if !crate::apply::is_gdd_working_band(owner_start)
            && !crate::apply::is_gdd_working_band(geometry_start)
        {
            owners.push(row.get(0)?);
        }
    }
    Ok(owners)
}

/// Summary-linked content has a separate lifetime from its owning node window.
pub(crate) fn close_newly_retired_geometry(
    conn: &Connection,
    artifact: &str,
    branch: &str,
    owners: &[String],
) -> Result<(), SqliteError> {
    for owner in owners {
        let end: Option<i64> = conn
            .query_row(
                "SELECT selected.version_end FROM nodes n
             JOIN nodes selected ON selected.scope_kind=n.scope_kind
               AND selected.artifact_id=n.artifact_id AND selected.branch=n.branch
               AND selected.node_id=n.node_id
               AND COALESCE(selected.content_source_version, selected.version_start)=n.version_start
             WHERE n.scope_kind='artifact' AND n.artifact_id=?1 AND n.branch=?2
               AND n.uuid=?3 AND n.content_source_version IS NULL
               AND (selected.version_start < ?4 OR selected.version_start % ?4=0)
               AND NOT EXISTS (SELECT 1 FROM nodes live
                   WHERE live.scope_kind=n.scope_kind AND live.artifact_id=n.artifact_id
                     AND live.branch=n.branch AND live.node_id=n.node_id
                     AND COALESCE(live.content_source_version, live.version_start)=n.version_start
                     AND live.version_end IS NULL
                     AND (live.version_start < ?4 OR live.version_start % ?4=0))
             ORDER BY selected.version_start DESC LIMIT 1",
                params![artifact, branch, owner, Snapshot::SCALE],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let Some(end) = end else {
            continue;
        };
        if end == i64::MAX || crate::apply::is_gdd_working_band(Snapshot::new(end)) {
            continue;
        }
        let start: i64 = conn.query_row(
            "SELECT snapshot_start FROM placement_geometry
             WHERE artifact_id=?1 AND branch=?2 AND content_uuid=?3
               AND snapshot_end=9223372036854775807",
            params![artifact, branch, owner],
            |row| row.get(0),
        )?;
        if end <= start {
            return Err(invalid("geometry retirement is not forward"));
        }
        conn.execute(
            "UPDATE placement_geometry SET snapshot_end=?4
             WHERE artifact_id=?1 AND branch=?2 AND content_uuid=?3
               AND snapshot_end=9223372036854775807 AND snapshot_start < ?4",
            params![artifact, branch, owner, end],
        )?;
    }
    Ok(())
}

pub(crate) fn write(conn: &Connection, request: &IngestCandidateApply) -> Result<(), SqliteError> {
    let artifact = request.artifact.artifact_id.as_str();
    let branch = request.artifact.branch.as_str();
    let candidate = request.candidate.value();
    for effect in &request.geometry_effects {
        let id = effect.target.node_id();
        let content = match &effect.target {
            CandidatePlacementTarget::CandidateNew(_) => generation(conn.query_row("SELECT uuid FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_start=?4 AND version_end IS NULL AND content_source_version IS NULL",
                params![artifact, branch, id.as_str(), candidate], |row| row.get(0))?)?,
            CandidatePlacementTarget::Existing(guard) => selected_owner_on(conn, &request.artifact, guard)?,
        };
        let alive: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_end IS NULL AND (uuid=?4 OR content_source_version=(SELECT version_start FROM nodes owner WHERE owner.uuid=?4 AND owner.scope_kind='artifact' AND owner.artifact_id=?1 AND owner.branch=?2 AND owner.node_id=?3 AND owner.content_source_version IS NULL)))", params![artifact, branch, id.as_str(), content.as_str()], |row| row.get(0))?;
        if !alive {
            return Err(invalid("geometry target retired by candidate"));
        }
        let geometry = effect.coordinates.for_generation(content.clone());
        if effect
            .expected
            .as_ref()
            .is_some_and(|old| old.placement.geometry == geometry)
        {
            continue;
        }
        if let Some(old) = &effect.expected {
            let changed = conn.execute("UPDATE placement_geometry SET snapshot_end=?1 WHERE uuid=?2 AND artifact_id=?3 AND branch=?4 AND content_uuid=?5 AND snapshot_end=9223372036854775807",
                params![candidate, old.uuid.as_str(), artifact, branch, content.as_str()])?;
            if changed != 1 {
                return Err(invalid("geometry close lost expected row"));
            }
        }
        conn.execute("INSERT INTO placement_geometry(artifact_id,branch,node_id,content_uuid,file_path,start_byte,end_byte,start_line,start_col,end_line,end_col,snapshot_start,snapshot_end) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,9223372036854775807)",
            params![artifact, branch, id.as_str(), content.as_str(), effect.coordinates.file_path,
                i64::try_from(geometry.start_byte).map_err(|_| invalid("start byte overflow"))?,
                i64::try_from(geometry.end_byte).map_err(|_| invalid("end byte overflow"))?,
                geometry.start_line, geometry.start_col, geometry.end_line, geometry.end_col, candidate])?;
    }
    Ok(())
}

pub(crate) fn invert(conn: &Connection, scoped: (&str, &str, i64)) -> Result<(), SqliteError> {
    conn.execute(
        "DELETE FROM placement_geometry WHERE artifact_id=?1 AND branch=?2 AND snapshot_start=?3",
        scoped,
    )?;
    conn.execute("UPDATE placement_geometry SET snapshot_end=9223372036854775807 WHERE artifact_id=?1 AND branch=?2 AND snapshot_end=?3", scoped)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use hylla_model::{ChangeSet, Node, Scope};
    use hylla_storage::{
        CandidatePlacementEffect, INGEST_RECEIPT_PAYLOAD_VERSION, IngestDigest,
        PlacementCoordinates, Storage,
    };
    use hylla_test_support::fixtures::make_node;
    use rusqlite::StatementStatus;

    use super::*;

    fn work_node(artifact: &ArtifactRef, pair: usize, kind: &str) -> Node {
        let mut node = make_node(artifact, &format!("{kind}-{pair:05}"), 1);
        node.core.kind = format!("work.{kind}").into();
        node.core.content = Some(format!(r#"{{"kind":"{kind}","pair":{pair}}}"#));
        node
    }

    async fn seed_geometry(storage: &SqliteStorage, artifact: &ArtifactRef) -> String {
        let at = Snapshot::new(2);
        let node = make_node(artifact, "geometry-control", at.value());
        let id = node.core.id.clone();
        let request_digest = IngestDigest::new("a".repeat(64)).expect("digest");
        // Ordinary work rows have no ingest publication head. Seed the control
        // through typed apply and the real geometry writer, not candidate publication.
        Storage::apply(
            storage,
            ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                nodes: vec![node.clone()],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            },
        )
        .await
        .expect("typed control node");
        let request = IngestCandidateApply {
            artifact: artifact.clone(),
            expected_base: None,
            expected_mutation_epoch: Storage::artifact_mutation_epoch(storage, artifact)
                .await
                .expect("scope epoch"),
            candidate: at,
            publication_mapping: None,
            request_digest: request_digest.clone(),
            write_digest: IngestDigest::new("b".repeat(64)).expect("digest"),
            changes: ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                nodes: vec![node],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            },
            retained_nodes: Vec::new(),
            geometry_effects: vec![CandidatePlacementEffect {
                target: CandidatePlacementTarget::CandidateNew(id.clone()),
                expected: None,
                coordinates: PlacementCoordinates {
                    file_path: "control.rs".into(),
                    start_byte: 0,
                    end_byte: 1,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 1,
                },
                valid_during: PlacementWindow::snapshot(SnapshotWindow::open(at))
                    .expect("geometry window"),
            }],
            authoritative_outbound_sources: Vec::new(),
            retained_summary_invalidations: Vec::new(),
            embeddings: Vec::new(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        };
        let conn = storage.conn.connection().await;
        write(&conn, &request).expect("real geometry writer control");
        conn.query_row(
            "SELECT uuid FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1
             AND branch=?2 AND node_id=?3 AND version_end IS NULL",
            params![
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                id.as_str()
            ],
            |row| row.get(0),
        )
        .expect("the control's actual content UUID")
    }

    struct OwnerMeasurement {
        pairs: usize,
        node_count: i64,
        expected_nodes: usize,
        expected: Vec<String>,
        raw_owners: Vec<String>,
        owners: Vec<String>,
        global_owners: Vec<String>,
        runs: i32,
        vm_steps: i32,
        fullscan_steps: i32,
    }

    fn measure_owners(
        conn: &Connection,
        artifact: &ArtifactRef,
        pairs: usize,
        expected_nodes: usize,
        expected: &[String],
    ) -> OwnerMeasurement {
        let artifact_id = artifact.artifact_id.as_str();
        let branch = artifact.branch.as_str();
        let node_count: i64 = conn
            .query_row(
                "SELECT count(node_id) FROM nodes WHERE scope_kind='artifact'
                 AND artifact_id=?1 AND branch=?2 AND version_end IS NULL",
                params![artifact_id, branch],
                |row| row.get(0),
            )
            .expect("actual scope size");
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {OPEN_GEOMETRY_OWNERS_SQL}"))
            .expect("query plan")
            .query_map(params![artifact_id, branch, Snapshot::SCALE], |row| {
                row.get(3)
            })
            .expect("plan rows")
            .collect::<Result<_, _>>()
            .expect("drain plan");

        // A fresh statement gives counters for exactly one fully drained run.
        let mut statement = conn
            .prepare(OPEN_GEOMETRY_OWNERS_SQL)
            .expect("production SQL");
        let started = Instant::now();
        let observed: Vec<(String, i64, i64)> = statement
            .query_map(params![artifact_id, branch, Snapshot::SCALE], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("owners")
            .collect::<Result<_, _>>()
            .expect("drain owners");
        let statement_elapsed = started.elapsed();
        let vm_steps = statement.get_status(StatementStatus::VmStep);
        let fullscan_steps = statement.get_status(StatementStatus::FullscanStep);
        let runs = statement.get_status(StatementStatus::Run);
        let mut raw_owners: Vec<String> = observed.into_iter().map(|row| row.0).collect();
        raw_owners.sort();

        let started = Instant::now();
        let mut owners = open_geometry_owners(conn, "artifact", artifact_id, branch)
            .expect("production owner reader");
        let reader_elapsed = started.elapsed();
        owners.sort();
        let global_owners =
            open_geometry_owners(conn, "global", artifact_id, branch).expect("non-artifact scope");
        eprintln!(
            "open_geometry_owners diagnostic pairs={pairs} scope_nodes={node_count} \
             returned={} runs={runs} vm_steps={vm_steps} fullscan_steps={fullscan_steps} \
             statement_elapsed_us={} reader_elapsed_us={} plan={plan:?}",
            owners.len(),
            statement_elapsed.as_micros(),
            reader_elapsed.as_micros(),
        );
        OwnerMeasurement {
            pairs,
            node_count,
            expected_nodes,
            expected: expected.to_vec(),
            raw_owners,
            owners,
            global_owners,
            runs,
            vm_steps,
            fullscan_steps,
        }
    }

    // Bulk typed setup isolates statement work; this is not WorkGraph route latency.
    #[tokio::test]
    async fn open_geometry_owners_statement_work_is_bounded_across_work_scope_sizes() {
        // Zero or one scoped geometry row needs one indexed range and at most one
        // owner lookup. A fixed 1,000-instruction ceiling allows statement overhead,
        // but not work proportional to unrelated work nodes. It is not a latency SLA.
        const MAX_VM_STEPS: i32 = 1_000;
        let mut measurements = Vec::new();
        for pairs in [300, 1_200, 2_100] {
            let dir = tempfile::tempdir().expect("isolated statement fixture");
            let storage = SqliteStorage::open_local(dir.path().join("work.db"))
                .await
                .expect("real SQLite adapter");
            storage.ensure_schema().await.expect("schema");
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            let artifact = ArtifactRef::new("geometry-write-cost", "main").expect("artifact");
            let foreign =
                ArtifactRef::new("geometry-write-cost-foreign", "main").expect("artifact");
            let other_branch = ArtifactRef::new("geometry-write-cost", "other").expect("branch");
            let foreign_owner = seed_geometry(&storage, &foreign).await;
            let branch_owner = seed_geometry(&storage, &other_branch).await;
            let nodes = (0..pairs)
                .flat_map(|pair| {
                    [
                        work_node(&artifact, pair, "card"),
                        work_node(&artifact, pair, "column"),
                    ]
                })
                .collect();
            Storage::apply(
                &storage,
                ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    nodes,
                    edges: Vec::new(),
                    evict_file_paths: Vec::new(),
                },
            )
            .await
            .expect("bulk typed work-scope setup");
            {
                let conn = storage.conn.connection().await;
                measurements.push(measure_owners(&conn, &foreign, pairs, 1, &[foreign_owner]));
                measurements.push(measure_owners(
                    &conn,
                    &other_branch,
                    pairs,
                    1,
                    &[branch_owner],
                ));
                measurements.push(measure_owners(&conn, &artifact, pairs, 2 * pairs, &[]));
            }
            let owner = seed_geometry(&storage, &artifact).await;
            let conn = storage.conn.connection().await;
            measurements.push(measure_owners(
                &conn,
                &artifact,
                pairs,
                2 * pairs + 1,
                &[owner],
            ));
        }

        // Emit every size and scope control before a regression can stop the test.
        assert_eq!(measurements.len(), 12);
        for measurement in measurements {
            let OwnerMeasurement {
                pairs,
                node_count,
                expected_nodes,
                expected,
                raw_owners,
                owners,
                global_owners,
                runs,
                vm_steps,
                fullscan_steps,
            } = measurement;
            assert_eq!(
                usize::try_from(node_count).expect("nonnegative scope size fits usize"),
                expected_nodes,
                "pairs={pairs}: actual scope size",
            );
            assert_eq!(
                runs, 1,
                "pairs={pairs}: measure one complete statement execution"
            );
            assert!(
                vm_steps > 0,
                "pairs={pairs}: an empty answer must still execute the query"
            );
            assert_eq!(raw_owners, expected, "pairs={pairs}: scope-exact SQL rows");
            assert_eq!(
                owners, expected,
                "pairs={pairs}: production reader agrees with exact SQL"
            );
            assert!(
                global_owners.is_empty(),
                "pairs={pairs}: non-artifact scope"
            );
            assert_eq!(fullscan_steps, 0, "pairs={pairs} scope_nodes={node_count}");
            assert!(
                vm_steps <= MAX_VM_STEPS,
                "pairs={pairs} scope_nodes={node_count} returned={}: \
                 vm_steps={vm_steps} exceeds fixed ceiling {MAX_VM_STEPS}; \
                 unrelated work nodes must not drive geometry-owner capture",
                owners.len(),
            );
        }
    }
}
