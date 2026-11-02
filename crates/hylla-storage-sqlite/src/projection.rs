//! A selected source point must agree with persisted bytes, not a live checkout.

use hylla_model::{
    ArtifactRef, GenerationId, HashHex, Locator, NodeId, NodeProjection, OwnContentFingerprint,
    PlacementError, PlacementSelection, PlacementSelector, PlacementWindow, Scope, Snapshot,
    SourceRevision, select_placement,
};
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

use crate::{SqliteError, SqliteStorage, source_reconstruction};

/// Identity-bearing failures distinguish absent history from non-addressability.
#[derive(Debug, Error)]
pub enum ProjectionError {
    #[error(transparent)]
    Storage(#[from] SqliteError),
    #[error(transparent)]
    Source(#[from] source_reconstruction::SourceReconstructionError),
    #[error("projection requires a committed snapshot, got {at:?}")]
    UncommittedSnapshot { at: Snapshot },
    #[error("projection point for {id} in {artifact:?} at {at:?} is awaiting publication")]
    PendingPublication {
        artifact: ArtifactRef,
        id: NodeId,
        at: Snapshot,
    },
    #[error("invalid projection history for {id} in {artifact:?} at {at:?}: {source}")]
    InvalidHistory {
        artifact: ArtifactRef,
        id: NodeId,
        at: Snapshot,
        source: PlacementError,
    },
    #[error(
        "missing or invalid {part} for {id} in {artifact:?} at {at:?}, generation {generation}"
    )]
    History {
        artifact: ArtifactRef,
        id: NodeId,
        at: Snapshot,
        generation: String,
        part: &'static str,
    },
}

type Result<T> = std::result::Result<T, ProjectionError>;

struct ReadPoint<'a> {
    conn: &'a Connection,
    artifact: &'a ArtifactRef,
    id: &'a NodeId,
    at: Snapshot,
}

impl ReadPoint<'_> {
    fn bad(&self, generation: impl Into<String>, part: &'static str) -> ProjectionError {
        ProjectionError::History {
            artifact: self.artifact.clone(),
            id: self.id.clone(),
            at: self.at,
            generation: generation.into(),
            part,
        }
    }

    fn model(&self, source: PlacementError) -> ProjectionError {
        ProjectionError::InvalidHistory {
            artifact: self.artifact.clone(),
            id: self.id.clone(),
            at: self.at,
            source,
        }
    }

    fn generation(&self, value: String) -> Result<GenerationId> {
        GenerationId::parse(value.clone()).map_err(|_| self.bad(value, "canonical UUID"))
    }

    fn read(&self) -> Result<NodeProjection> {
        let pending: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM ingest_checkpoints WHERE artifact_id=?1 AND branch=?2 AND state='applied' AND candidate_snapshot=?3)",
            params![self.artifact.artifact_id.as_str(), self.artifact.branch.as_str(), self.at.value()],
            |row| row.get(0),
        ).map_err(SqliteError::from)?;
        if pending {
            return Err(ProjectionError::PendingPublication {
                artifact: self.artifact.clone(),
                id: self.id.clone(),
                at: self.at,
            });
        }
        let node = crate::reads::node_at_on(
            self.conn,
            &Scope::Artifact(self.artifact.clone()),
            self.id,
            self.at,
        )?;
        let (selected_uuid, owner_start, local): (String, Option<i64>, Option<Vec<u8>>) = self.conn.query_row(
            "SELECT uuid, content_source_version, CAST(content AS BLOB) FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_start=?4",
            params![self.artifact.artifact_id.as_str(), self.artifact.branch.as_str(), self.id.as_str(), node.version.version_start.value()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).map_err(SqliteError::from)?;
        let selected_uuid = self.generation(selected_uuid)?;
        let owner_start = owner_start.unwrap_or(node.version.version_start.value());
        let owner: Option<(String, Option<String>, Option<i64>)> = self.conn.query_row(
            "SELECT uuid, locator_json, content_source_version FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_start=?4",
            params![self.artifact.artifact_id.as_str(), self.artifact.branch.as_str(), self.id.as_str(), owner_start],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional().map_err(SqliteError::from)?;
        let (owner_uuid, owner_locator, linked) =
            owner.ok_or_else(|| self.bad(selected_uuid.as_str(), "exact original byte owner"))?;
        let owner_uuid = self.generation(owner_uuid)?;
        if linked.is_some()
            || (owner_start != node.version.version_start.value() && local.is_some())
        {
            return Err(self.bad(owner_uuid.as_str(), "unlinked original byte ownership"));
        }
        let mut history =
            crate::placement::history_on(self.conn, self.artifact, self.id, &owner_uuid, true)?;
        let has_published_geometry = !history.is_empty();
        // Publication masking changes reported bounds, never explicit At membership.
        let mut membership = self.conn.prepare(
            "SELECT uuid FROM placement_geometry WHERE artifact_id=?1 AND branch=?2 AND node_id=?3 AND content_uuid=?4 AND snapshot_start<=?5 AND snapshot_end>?5 AND NOT EXISTS (SELECT 1 FROM ingest_checkpoints pending WHERE pending.artifact_id=placement_geometry.artifact_id AND pending.branch=placement_geometry.branch AND pending.state='applied' AND pending.candidate_snapshot=placement_geometry.snapshot_start)"
        ).map_err(SqliteError::from)?;
        let eligible = membership
            .query_map(
                params![
                    self.artifact.artifact_id.as_str(),
                    self.artifact.branch.as_str(),
                    self.id.as_str(),
                    owner_uuid.as_str(),
                    self.at.value()
                ],
                |r| r.get::<_, String>(0),
            )
            .map_err(SqliteError::from)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(SqliteError::from)?;
        history.retain(|entry| eligible.iter().any(|uuid| uuid == entry.uuid.as_str()));
        let Some(owner_locator) = owner_locator else {
            if node.core.locator.is_some() || has_published_geometry {
                return Err(self.bad(owner_uuid.as_str(), "original locator"));
            }
            return Ok(NodeProjection {
                node,
                placement: PlacementSelection::NonAddressable,
            });
        };
        let owner_locator: Locator =
            serde_json::from_str(&owner_locator).map_err(SqliteError::from)?;
        if history.is_empty() {
            return Err(self.bad(owner_uuid.as_str(), "addressable geometry"));
        }
        let placements = history.into_iter().map(|h| h.placement).collect::<Vec<_>>();
        let predicate = source_reconstruction::visible(
            "nodes",
            &["scope_kind", "artifact_id", "branch", "node_id"],
        );
        let sql = format!(
            "SELECT node_id, uuid FROM nodes WHERE scope_kind='artifact' AND artifact_id=:artifact AND branch=:branch AND kind='file.Source' AND {predicate}"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(SqliteError::from)?;
        let mut rows = stmt.query(rusqlite::named_params! {
            ":artifact": self.artifact.artifact_id.as_str(), ":branch": self.artifact.branch.as_str(),
            ":at": self.at.value(), ":scale": Snapshot::SCALE,
        }).map_err(SqliteError::from)?;
        let mut sources = Vec::new();
        let mut selected_source = None;
        for placement in &placements {
            if placement.geometry.content_generation != owner_uuid {
                return Err(self.bad(owner_uuid.as_str(), "geometry owner UUID"));
            }
        }
        while let Some(row) = rows.next().map_err(SqliteError::from)? {
            let source_id =
                crate::reads::parse_node_id(&row.get::<_, String>(0).map_err(SqliteError::from)?)?;
            let source_uuid = self.generation(row.get(1).map_err(SqliteError::from)?)?;
            let source_node = crate::reads::node_at_on(
                self.conn,
                &Scope::Artifact(self.artifact.clone()),
                &source_id,
                self.at,
            )?;
            let locator = source_node
                .core
                .locator
                .as_ref()
                .ok_or_else(|| self.bad(source_uuid.as_str(), "source locator"))?;
            if !placements.iter().any(|p| {
                p.geometry.file_path == locator.file_path
                    && p.valid_during.as_snapshot().contains(self.at)
            }) {
                continue;
            }
            if selected_source.is_some() {
                return Err(self.bad(source_uuid.as_str(), "unique source path revision"));
            }
            sources.push(SourceRevision {
                generation: source_uuid.clone(),
                file_path: locator.file_path.clone(),
                valid_during: PlacementWindow::snapshot(source_node.version)
                    .map_err(|e| self.model(e))?,
            });
            selected_source = Some((source_id, source_uuid, locator.clone()));
        }
        let placement = select_placement(
            owner_uuid.clone(),
            PlacementWindow::snapshot(node.version).map_err(|e| self.model(e))?,
            &placements,
            &sources,
            PlacementSelector::SnapshotAt(self.at),
        )
        .map_err(|e| self.model(e))?;
        let PlacementSelection::Selected(selected) = &placement else {
            return Err(self.bad(owner_uuid.as_str(), "joint geometry/source history"));
        };
        let (source_id, source_uuid, source_locator) =
            selected_source.ok_or_else(|| self.bad(owner_uuid.as_str(), "source generation"))?;
        if source_uuid != selected.source_generation {
            return Err(self.bad(source_uuid.as_str(), "selected source UUID"));
        }
        let source =
            source_reconstruction::reconstruct(self.conn, self.artifact, &source_id, self.at)?;
        if source.raw_hash != source_locator.file_raw_hash
            || normalized_hash(source.text.as_bytes()) != source_locator.file_norm_hash
        {
            return Err(self.bad(source_uuid.as_str(), "source hashes"));
        }
        let g = &selected.geometry;
        let start = usize::try_from(g.start_byte)
            .map_err(|_| self.bad(owner_uuid.as_str(), "byte bounds"))?;
        let end = usize::try_from(g.end_byte)
            .map_err(|_| self.bad(owner_uuid.as_str(), "byte bounds"))?;
        let region = source
            .text
            .get(start..end)
            .ok_or_else(|| self.bad(owner_uuid.as_str(), "byte bounds or UTF-8 boundary"))?;
        if position(&source.text, start) != (u64::from(g.start_line), u64::from(g.start_col))
            || position(&source.text, end) != (u64::from(g.end_line), u64::from(g.end_col))
        {
            return Err(self.bad(owner_uuid.as_str(), "byte line/column"));
        }
        if normalized_hash(region.as_bytes()) != owner_locator.region_hash {
            return Err(self.bad(owner_uuid.as_str(), "region hash"));
        }
        if let Some(content) = &node.core.content {
            if content.as_bytes() != region.as_bytes() {
                return Err(self.bad(owner_uuid.as_str(), "original region bytes"));
            }
        }
        Ok(NodeProjection { node, placement })
    }
}

/// Point-serving projection leaves raw hydration available to CAS and reconstruction.
pub(crate) fn point_node_on(
    conn: &Connection,
    mut node: hylla_model::Node,
    at: Option<Snapshot>,
) -> std::result::Result<hylla_model::Node, SqliteError> {
    let Some(artifact) = node.core.scope.artifact() else {
        return Ok(node);
    };
    if (!node.core.kind.as_str().starts_with("code.")
        && node.core.kind.as_str() != hylla_model::node::SOURCE_FILE_KIND)
        || !node.version.version_start.is_committed()
        || at.is_some_and(|pin| !pin.is_committed())
    {
        return Ok(node);
    }
    let file_path = node
        .core
        .locator
        .as_ref()
        .map(|locator| locator.file_path.as_str());
    let at = match at {
        Some(at) => at,
        None => Snapshot::new(conn.query_row(
            "SELECT MAX(point) FROM (SELECT version_start AS point FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND (version_start < ?3 OR version_start % ?3=0) AND NOT EXISTS (SELECT 1 FROM ingest_checkpoints p WHERE p.artifact_id=?1 AND p.branch=?2 AND p.state='applied' AND p.candidate_snapshot=nodes.version_start) UNION ALL SELECT snapshot_start AS point FROM placement_geometry g WHERE artifact_id=?1 AND branch=?2 AND NOT EXISTS (SELECT 1 FROM ingest_checkpoints p WHERE p.artifact_id=?1 AND p.branch=?2 AND p.state='applied' AND p.candidate_snapshot=g.snapshot_start))",
            params![artifact.artifact_id.as_str(), artifact.branch.as_str(), Snapshot::SCALE],
            |row| row.get(0),
        )?),
    };
    // Management belongs to the selected byte-owner generation. A source's
    // contract applies only to units born with that published source, not older
    // legacy units which happen to share its path.
    let managed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM nodes selected JOIN nodes owner
           ON owner.scope_kind=selected.scope_kind AND owner.artifact_id=selected.artifact_id
           AND owner.branch=selected.branch AND owner.node_id=selected.node_id
           AND owner.version_start=COALESCE(selected.content_source_version,selected.version_start)
         WHERE selected.scope_kind='artifact' AND selected.artifact_id=?1 AND selected.branch=?2
           AND selected.node_id=?3 AND selected.version_start=?4
           AND EXISTS(SELECT 1 FROM placement_geometry g
             WHERE g.artifact_id=owner.artifact_id AND g.branch=owner.branch
               AND (?6 IS NULL OR g.snapshot_start<=?5)
               AND NOT EXISTS(SELECT 1 FROM ingest_checkpoints p WHERE p.artifact_id=g.artifact_id
                 AND p.branch=g.branch AND p.state='applied' AND p.candidate_snapshot=g.snapshot_start)
               AND (g.content_uuid=owner.uuid OR EXISTS(SELECT 1 FROM nodes source
                 JOIN nodes bytes ON bytes.scope_kind=source.scope_kind
                   AND bytes.artifact_id=source.artifact_id AND bytes.branch=source.branch
                   AND bytes.node_id=source.node_id
                   AND bytes.version_start=COALESCE(source.content_source_version,source.version_start)
                 WHERE source.scope_kind='artifact' AND source.artifact_id=owner.artifact_id
                   AND source.branch=owner.branch AND source.kind='file.Source' AND source.file_path=?6
                   AND source.version_start<=owner.version_start
                   AND (source.version_end IS NULL OR source.version_end>owner.version_start)
                   AND (source.version_start < ?7 OR source.version_start % ?7=0)
                   AND bytes.uuid=g.content_uuid AND g.snapshot_start<=owner.version_start
                   AND g.snapshot_end>owner.version_start))))",
        params![artifact.artifact_id.as_str(), artifact.branch.as_str(), node.core.id.as_str(),
            node.version.version_start.value(), at.value(), file_path, Snapshot::SCALE],
        |row| row.get(0),
    )?;
    if !managed {
        return Ok(node);
    }
    if node.core.locator.is_none() {
        return Err(SqliteError::PlacementConflict(
            "managed point has no stored locator".into(),
        ));
    }
    let projection = ReadPoint {
        conn,
        artifact,
        id: &node.core.id,
        at,
    }
    .read()
    .map_err(|error| SqliteError::PlacementConflict(error.to_string()))?;
    let PlacementSelection::Selected(selected) = projection.placement else {
        return Err(SqliteError::PlacementConflict(
            "addressable point has no geometry".into(),
        ));
    };
    let source_locator: String = conn.query_row(
        "SELECT locator_json FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND uuid=?3 AND kind='file.Source'",
        params![artifact.artifact_id.as_str(), artifact.branch.as_str(), selected.source_generation.as_str()],
        |row| row.get(0),
    )?;
    let source_locator: Locator = serde_json::from_str(&source_locator)?;
    let locator = node.core.locator.as_mut().expect("addressable");
    let geometry = selected.geometry;
    locator.file_path = geometry.file_path;
    locator.start_byte = geometry.start_byte;
    locator.end_byte = geometry.end_byte;
    locator.start_line = geometry.start_line;
    locator.start_col = geometry.start_col;
    locator.end_line = geometry.end_line;
    locator.end_col = geometry.end_col;
    locator.file_raw_hash = source_locator.file_raw_hash;
    locator.file_norm_hash = source_locator.file_norm_hash;
    Ok(node)
}

impl SqliteStorage {
    /// Read one explicit committed point without a stored-locator or HEAD fallback.
    ///
    /// The returned node retains its stored locator. Only `placement` describes the
    /// independently selected source geometry. Missing addressable history is an error.
    ///
    /// # Errors
    /// Refuses uncommitted pins, missing history and inconsistent persisted source.
    pub async fn node_projection_at(
        &self,
        artifact: &ArtifactRef,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<NodeProjection> {
        if !at.is_committed() || at.value() == i64::MAX {
            return Err(ProjectionError::UncommittedSnapshot { at });
        }
        artifact
            .validate()
            .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
        let (artifact, id) = (artifact.clone(), id.clone());
        self.conn
            .with_read(move |conn| {
                Ok(ReadPoint {
                    conn,
                    artifact: &artifact,
                    id: &id,
                    at,
                }
                .read())
            })
            .await?
    }
}

pub(super) fn position(text: &str, offset: usize) -> (u64, u64) {
    let prefix = &text.as_bytes()[..offset];
    let line = prefix.iter().filter(|&&b| b == b'\n').count() as u64 + 1;
    let col = prefix
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(offset, |i| offset - i - 1);
    (line, col as u64)
}

// The normalized locator anchor differs from the raw own-content fingerprint.
// Båge's pinned node contract requires CR removal, per-line trailing horizontal
// whitespace removal, then removal of all leading BOMs, in that order.
pub(super) fn normalized_hash(bytes: &[u8]) -> HashHex {
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut spaces = Vec::new();
    for &byte in bytes {
        match byte {
            b'\r' => {}
            b' ' | b'\t' => spaces.push(byte),
            b'\n' => {
                spaces.clear();
                normalized.push(byte);
            }
            _ => {
                normalized.append(&mut spaces);
                normalized.push(byte);
            }
        }
    }
    let mut start = 0;
    while normalized[start..].starts_with(b"\xef\xbb\xbf") {
        start += 3;
    }
    OwnContentFingerprint::from_unit_bytes(&normalized[start..])
        .as_hash()
        .clone()
}
