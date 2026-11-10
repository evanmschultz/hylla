//! Exact source reads require one historical partition, not today's checkout.

use std::collections::HashSet;
use std::ops::Range;

use hylla_model::{
    ArtifactRef, HashHex, Locator, NodeId, OwnContentFingerprint, Snapshot, SnapshotWindow,
};
use rusqlite::{Connection, OptionalExtension};
use thiserror::Error;

use crate::{SqliteError, SqliteStorage};

/// Stored file identity and the source bytes verified against its raw digest.
#[derive(Debug)]
pub struct ReconstructedCodeSource {
    pub text: String,
    pub holder: NodeId,
    pub window: SnapshotWindow,
    pub extent: Range<u64>,
    pub raw_hash: HashHex,
}

/// A corrupt partition must not become plausible but incomplete source.
#[derive(Debug, Error)]
pub enum SourceReconstructionError {
    #[error(transparent)]
    Storage(#[from] SqliteError),
    #[error("source reconstruction requires a committed snapshot, got {0:?}")]
    UncommittedSnapshot(Snapshot),
    #[error("no published row for {id} at {at:?}")]
    MissingNode { id: NodeId, at: Snapshot },
    #[error("multiple published rows for {id} at {at:?}")]
    AmbiguousNode { id: NodeId, at: Snapshot },
    #[error("holder {id} has kind {kind}, not file.Source")]
    WrongHolderKind { id: NodeId, kind: String },
    #[error("missing locator for {id}")]
    MissingLocator { id: NodeId },
    #[error("invalid locator for {id}: {reason}")]
    InvalidLocator { id: NodeId, reason: String },
    #[error("source piece {id} addresses {actual}, expected {expected}")]
    WrongFile {
        id: NodeId,
        expected: String,
        actual: String,
    },
    #[error("holder {id} starts at {start}, not zero")]
    HolderStart { id: NodeId, start: u64 },
    #[error("malformed containment span {parent} -> {child}: {columns:?}")]
    MalformedSpan {
        parent: NodeId,
        child: NodeId,
        columns: [Option<i64>; 3],
    },
    #[error("piece {child} in {parent} has ordinal {actual}, expected {expected}")]
    Ordinal {
        parent: NodeId,
        child: NodeId,
        expected: usize,
        actual: i64,
    },
    #[error("piece {child} has reversed extent {extent:?}")]
    Reversed { child: NodeId, extent: Range<u64> },
    #[error("piece {child} extent {extent:?} is outside {parent} extent {parent_extent:?}")]
    Outside {
        parent: NodeId,
        child: NodeId,
        extent: Range<u64>,
        parent_extent: Range<u64>,
    },
    #[error("piece {child} leaves a gap in {parent}: {extent:?}")]
    Gap {
        parent: NodeId,
        child: NodeId,
        extent: Range<u64>,
    },
    #[error("piece {child} overlaps in {parent}: {extent:?}")]
    Overlap {
        parent: NodeId,
        child: NodeId,
        extent: Range<u64>,
    },
    #[error("container {id} has an uncovered tail {extent:?}")]
    UncoveredTail { id: NodeId, extent: Range<u64> },
    #[error("cycle at {id} with extent {extent:?}")]
    Cycle { id: NodeId, extent: Range<u64> },
    #[error("container {id} duplicates content at {extent:?}")]
    ContainerContent { id: NodeId, extent: Range<u64> },
    #[error("piece {id} has local content and owner {owner:?} at {extent:?}")]
    ConflictingContentOwnership {
        id: NodeId,
        owner: Snapshot,
        extent: Range<u64>,
    },
    #[error("missing content owner {owner:?} for {id}")]
    MissingOwner { id: NodeId, owner: Snapshot },
    #[error("leaf {id} has no content at {extent:?}")]
    MissingContent { id: NodeId, extent: Range<u64> },
    #[error("leaf {id} has {actual} bytes, expected extent {extent:?}")]
    LeafLength {
        id: NodeId,
        extent: Range<u64>,
        actual: usize,
    },
    #[error("invalid UTF-8 for {id} at extent {extent:?}, byte {valid_up_to}")]
    InvalidUtf8 {
        id: NodeId,
        extent: Range<u64>,
        valid_up_to: usize,
    },
    #[error("file {id} has {actual} bytes, expected extent {extent:?}")]
    FileLength {
        id: NodeId,
        extent: Range<u64>,
        actual: usize,
    },
    #[error("raw hash mismatch for {id}: expected {expected:?}, got {actual:?}")]
    RawHash {
        id: NodeId,
        expected: HashHex,
        actual: HashHex,
    },
}

type Result<T> = std::result::Result<T, SourceReconstructionError>;

impl SqliteStorage {
    /// Recover source only from the published rows at an explicit committed pin.
    ///
    /// Valid recursive partitions are supported; malformed split geometry is refused.
    /// No locator offset on a retained child overrides its incoming selected span.
    ///
    /// # Errors
    /// Returns the offending identity and geometry when stored source is incomplete.
    pub async fn reconstruct_code_source_at(
        &self,
        artifact: &ArtifactRef,
        file_id: &NodeId,
        at: Snapshot,
    ) -> Result<ReconstructedCodeSource> {
        if !at.is_committed() {
            return Err(SourceReconstructionError::UncommittedSnapshot(at));
        }
        let artifact = artifact.clone();
        let file_id = file_id.clone();
        // Validation errors are values inside the read closure so it can close its
        // transaction without sealing the specific reconstruction diagnosis.
        self.conn
            .with_read(move |conn| Ok(reconstruct(conn, &artifact, &file_id, at)))
            .await?
    }
}

// These unaliased predicates mirror reads.rs's committed At selection, including
// working-close residue and applied-but-unpublished candidate visibility.
pub(crate) fn visible(table: &str, identity: &[&str]) -> String {
    let correlate = identity
        .iter()
        .map(|c| format!("succ.{c} = {table}.{c}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    format!(
        "NOT EXISTS (SELECT 1 FROM ingest_checkpoints pending WHERE {table}.scope_kind='artifact' \
         AND pending.artifact_id={table}.artifact_id AND pending.branch={table}.branch \
         AND pending.state='applied' AND pending.candidate_snapshot={table}.version_start) \
         AND version_start <= :at AND (version_start < :scale OR version_start % :scale = 0) \
         AND (version_end IS NULL OR (version_end > :at AND version_end % :scale = 0) \
         OR (version_end >= :scale AND version_end % :scale <> 0 AND NOT EXISTS \
         (SELECT 1 FROM {table} succ WHERE {correlate} AND succ.version_start % :scale = 0 \
         AND succ.version_start > {table}.version_start AND succ.version_start <= :at)))"
    )
}

const NODE_IDENTITY: &[&str] = &["scope_kind", "artifact_id", "branch", "node_id"];
const EDGE_IDENTITY: &[&str] = &[
    "scope_kind",
    "artifact_id",
    "branch",
    "from_id",
    "to_id",
    "edge_family",
    "relation_kind",
];

struct StoredNode {
    kind: String,
    locator: Locator,
    window: SnapshotWindow,
    local: Option<Vec<u8>>,
    owner: Option<Snapshot>,
}

struct Reader<'a> {
    conn: &'a Connection,
    artifact: &'a ArtifactRef,
    at: Snapshot,
    file: String,
    active: HashSet<NodeId>,
}

impl Reader<'_> {
    fn node(&self, id: &NodeId) -> Result<StoredNode> {
        let sql = format!(
            "SELECT CAST(kind AS BLOB), locator_json, version_start, \
             CASE WHEN EXISTS (SELECT 1 FROM ingest_checkpoints pending WHERE pending.artifact_id=nodes.artifact_id \
             AND pending.branch=nodes.branch AND pending.state='applied' AND pending.candidate_snapshot=nodes.version_end) \
             THEN NULL ELSE version_end END, CAST(content AS BLOB), content_source_version \
             FROM nodes WHERE scope_kind='artifact' AND artifact_id=:artifact AND branch=:branch AND node_id=:id AND {}",
            visible("nodes", NODE_IDENTITY)
        );
        let mut stmt = self.conn.prepare(&sql).map_err(SqliteError::from)?;
        let mut rows = stmt.query(rusqlite::named_params! {
            ":artifact": self.artifact.artifact_id.as_str(), ":branch": self.artifact.branch.as_str(),
            ":id": id.as_str(), ":at": self.at.value(), ":scale": Snapshot::SCALE,
        }).map_err(SqliteError::from)?;
        let row = rows.next().map_err(SqliteError::from)?.ok_or_else(|| {
            SourceReconstructionError::MissingNode {
                id: id.clone(),
                at: self.at,
            }
        })?;
        let kind: Vec<u8> = row.get(0).map_err(SqliteError::from)?;
        let locator: Option<String> = row.get(1).map_err(SqliteError::from)?;
        let start: i64 = row.get(2).map_err(SqliteError::from)?;
        let end: Option<i64> = row.get(3).map_err(SqliteError::from)?;
        let local = row.get(4).map_err(SqliteError::from)?;
        let owner: Option<i64> = row.get(5).map_err(SqliteError::from)?;
        if rows.next().map_err(SqliteError::from)?.is_some() {
            return Err(SourceReconstructionError::AmbiguousNode {
                id: id.clone(),
                at: self.at,
            });
        }
        let locator: Locator = serde_json::from_str(
            &locator.ok_or_else(|| SourceReconstructionError::MissingLocator { id: id.clone() })?,
        )
        .map_err(|e| SourceReconstructionError::InvalidLocator {
            id: id.clone(),
            reason: e.to_string(),
        })?;
        let kind = String::from_utf8(kind).map_err(|e| SourceReconstructionError::InvalidUtf8 {
            id: id.clone(),
            extent: locator.start_byte..locator.end_byte,
            valid_up_to: e.utf8_error().valid_up_to(),
        })?;
        Ok(StoredNode {
            kind,
            locator,
            window: SnapshotWindow {
                version_start: Snapshot::new(start),
                version_end: end.map(Snapshot::new),
            },
            local,
            owner: owner.map(Snapshot::new),
        })
    }

    fn content(&self, id: &NodeId, node: &StoredNode) -> Result<Option<Vec<u8>>> {
        let Some(owner) = node.owner else {
            return Ok(node.local.clone());
        };
        // A closed original is the byte owner, not an alternate temporal answer.
        let content: Option<Option<Vec<u8>>> = self.conn.query_row(
            "SELECT CAST(content AS BLOB) FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_start=?4",
            rusqlite::params![self.artifact.artifact_id.as_str(), self.artifact.branch.as_str(), id.as_str(), owner.value()],
            |row| row.get(0),
        ).optional().map_err(SqliteError::from)?;
        content.ok_or_else(|| SourceReconstructionError::MissingOwner {
            id: id.clone(),
            owner,
        })
    }

    fn pieces(&self, id: &NodeId) -> Result<Vec<(NodeId, i64, Range<u64>)>> {
        let sql = format!(
            "SELECT to_id, span_ordinal, span_start, span_end FROM edges WHERE scope_kind='artifact' AND artifact_id=:artifact AND branch=:branch AND from_id=:id AND edge_family='contains' AND {} ORDER BY span_ordinal, to_id",
            visible("edges", EDGE_IDENTITY)
        );
        let mut stmt = self.conn.prepare(&sql).map_err(SqliteError::from)?;
        let mut rows = stmt.query(rusqlite::named_params! {
            ":artifact": self.artifact.artifact_id.as_str(), ":branch": self.artifact.branch.as_str(),
            ":id": id.as_str(), ":at": self.at.value(), ":scale": Snapshot::SCALE,
        }).map_err(SqliteError::from)?;
        let mut pieces = Vec::new();
        while let Some(row) = rows.next().map_err(SqliteError::from)? {
            let child: String = row.get(0).map_err(SqliteError::from)?;
            let child = crate::reads::parse_node_id(&child)?;
            let columns: [Option<i64>; 3] = [
                row.get(1).map_err(SqliteError::from)?,
                row.get(2).map_err(SqliteError::from)?,
                row.get(3).map_err(SqliteError::from)?,
            ];
            match columns {
                [None, None, None] => {}
                [Some(ordinal), Some(start), Some(end)]
                    if ordinal >= 0 && start >= 0 && end >= 0 =>
                {
                    pieces.push((child, ordinal, start as u64..end as u64))
                }
                _ => {
                    return Err(SourceReconstructionError::MalformedSpan {
                        parent: id.clone(),
                        child,
                        columns,
                    });
                }
            }
        }
        Ok(pieces)
    }

    fn walk(
        &mut self,
        id: &NodeId,
        node: StoredNode,
        extent: Range<u64>,
        out: &mut String,
    ) -> Result<()> {
        if !self.active.insert(id.clone()) {
            return Err(SourceReconstructionError::Cycle {
                id: id.clone(),
                extent,
            });
        }
        if node.locator.file_path.as_str() != self.file {
            return Err(SourceReconstructionError::WrongFile {
                id: id.clone(),
                expected: self.file.clone(),
                actual: node.locator.file_path.to_string(),
            });
        }
        let pieces = self.pieces(id)?;
        if let Some(owner) = node.owner {
            if node.local.is_some() {
                // Containers retain their partition-specific duplicate diagnosis.
                return Err(if pieces.is_empty() {
                    SourceReconstructionError::ConflictingContentOwnership {
                        id: id.clone(),
                        owner,
                        extent,
                    }
                } else {
                    SourceReconstructionError::ContainerContent {
                        id: id.clone(),
                        extent,
                    }
                });
            }
        }
        let content = self.content(id, &node)?;
        if pieces.is_empty() {
            let bytes = content.ok_or_else(|| SourceReconstructionError::MissingContent {
                id: id.clone(),
                extent: extent.clone(),
            })?;
            if bytes.len() as u64 != extent.end - extent.start {
                return Err(SourceReconstructionError::LeafLength {
                    id: id.clone(),
                    extent,
                    actual: bytes.len(),
                });
            }
            let text = std::str::from_utf8(&bytes).map_err(|e| {
                SourceReconstructionError::InvalidUtf8 {
                    id: id.clone(),
                    extent: extent.clone(),
                    valid_up_to: e.valid_up_to(),
                }
            })?;
            out.push_str(text);
        } else {
            if node.local.is_some() || content.is_some() {
                return Err(SourceReconstructionError::ContainerContent {
                    id: id.clone(),
                    extent,
                });
            }
            let mut cursor = extent.start;
            for (expected, (child, ordinal, range)) in pieces.into_iter().enumerate() {
                if ordinal != expected as i64 {
                    return Err(SourceReconstructionError::Ordinal {
                        parent: id.clone(),
                        child,
                        expected,
                        actual: ordinal,
                    });
                }
                if range.end < range.start {
                    return Err(SourceReconstructionError::Reversed {
                        child,
                        extent: range,
                    });
                }
                if range.start < extent.start || range.end > extent.end {
                    return Err(SourceReconstructionError::Outside {
                        parent: id.clone(),
                        child,
                        extent: range,
                        parent_extent: extent,
                    });
                }
                if range.start > cursor {
                    return Err(SourceReconstructionError::Gap {
                        parent: id.clone(),
                        child,
                        extent: cursor..range.start,
                    });
                }
                if range.start < cursor {
                    return Err(SourceReconstructionError::Overlap {
                        parent: id.clone(),
                        child,
                        extent: range.start..cursor,
                    });
                }
                cursor = range.end;
                let selected = self.node(&child)?;
                self.walk(&child, selected, range, out)?;
            }
            if cursor != extent.end {
                return Err(SourceReconstructionError::UncoveredTail {
                    id: id.clone(),
                    extent: cursor..extent.end,
                });
            }
        }
        self.active.remove(id);
        Ok(())
    }
}

pub(crate) fn reconstruct(
    conn: &Connection,
    artifact: &ArtifactRef,
    id: &NodeId,
    at: Snapshot,
) -> Result<ReconstructedCodeSource> {
    let mut reader = Reader {
        conn,
        artifact,
        at,
        file: String::new(),
        active: HashSet::new(),
    };
    let holder = reader.node(id)?;
    if holder.kind != "file.Source" {
        return Err(SourceReconstructionError::WrongHolderKind {
            id: id.clone(),
            kind: holder.kind,
        });
    }
    if holder.locator.start_byte != 0 {
        return Err(SourceReconstructionError::HolderStart {
            id: id.clone(),
            start: holder.locator.start_byte,
        });
    }
    let extent = 0..holder.locator.end_byte;
    let window = holder.window;
    let raw_hash = holder.locator.file_raw_hash.clone();
    reader.file = holder.locator.file_path.to_string();
    let mut text = String::new();
    reader.walk(id, holder, extent.clone(), &mut text)?;
    if text.len() as u64 != extent.end {
        return Err(SourceReconstructionError::FileLength {
            id: id.clone(),
            extent,
            actual: text.len(),
        });
    }
    let actual = OwnContentFingerprint::from_unit_bytes(text.as_bytes())
        .as_hash()
        .clone();
    if actual != raw_hash {
        return Err(SourceReconstructionError::RawHash {
            id: id.clone(),
            expected: raw_hash,
            actual,
        });
    }
    Ok(ReconstructedCodeSource {
        text,
        holder: id.clone(),
        window,
        extent,
        raw_hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::{ChangeSet, ConfidenceTier, ContainsSpan, Edge, EdgeFamily, Node, Scope};
    use hylla_test_support::fixtures::make_located_node;

    fn at(n: u32) -> Snapshot {
        Snapshot::committed(n.into()).unwrap()
    }
    fn artifact() -> ArtifactRef {
        ArtifactRef::new("source-reconstruction", "main").unwrap()
    }
    fn id(name: &str) -> NodeId {
        hylla_model::NodeIdBuilder::new(&artifact())
            .segment(name)
            .build()
    }
    fn hash(text: &str) -> HashHex {
        OwnContentFingerprint::from_unit_bytes(text.as_bytes())
            .as_hash()
            .clone()
    }

    fn node(
        name: &str,
        text: Option<&str>,
        range: Range<u64>,
        source: &str,
        snapshot: Snapshot,
    ) -> Node {
        let mut n = make_located_node(&artifact(), name, snapshot.value(), "0000000000000000");
        if name == "file" {
            n.core.kind = "file.Source".into();
        }
        n.core.content = text.map(str::to_owned);
        let locator = n.core.locator.as_mut().unwrap();
        locator.start_byte = range.start;
        locator.end_byte = range.end;
        locator.file_raw_hash = hash(source);
        n
    }

    fn edge(
        parent: &str,
        child: &str,
        ordinal: u32,
        range: Range<u64>,
        snapshot: Snapshot,
    ) -> Edge {
        Edge {
            from: id(parent),
            to: id(child),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact()),
            algo_provenance: "source-test@1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(snapshot),
            span: Some(ContainsSpan {
                ordinal,
                start: range.start,
                end: range.end,
            }),
        }
    }

    async fn store() -> SqliteStorage {
        let s = SqliteStorage::open_in_memory().await.unwrap();
        s.ensure_schema().await.unwrap();
        s
    }

    fn simple(snapshot: Snapshot) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            nodes: vec![
                node("file", None, 0..4, "abcd", snapshot),
                node("a", Some("ab"), 0..2, "abcd", snapshot),
                node("b", Some("cd"), 2..4, "abcd", snapshot),
            ],
            edges: vec![
                edge("file", "a", 0, 0..2, snapshot),
                edge("file", "b", 1, 2..4, snapshot),
            ],
            evict_file_paths: vec![],
        }
    }

    async fn seeded() -> SqliteStorage {
        let s = store().await;
        s.apply(simple(at(1))).await.unwrap();
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        s
    }

    async fn corrupt(s: &SqliteStorage, sql: &'static str) {
        // Only this owned in-memory fixture is exposed to malformed raw rows.
        s.conn
            .with_conn(move |c| {
                c.execute_batch(sql)?;
                Ok(())
            })
            .await
            .unwrap();
    }

    async fn fault(sql: &'static str) -> SourceReconstructionError {
        let s = seeded().await;
        corrupt(&s, sql).await;
        s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn nested_literal_history_survives_all_writes_and_stale_child_coordinates() {
        let s = store().await;
        let sources = ["[é\r\n\0]", "[ø\r\n\0]", "[// λ\r\né\r\n\0]"];
        for (i, source) in sources.iter().enumerate() {
            let snapshot = at(i as u32 + 1);
            let end = source.len() as u64;
            let interior = &source[1..source.len() - 1];
            let mut middle = node("middle", None, 1..end - 1, source, snapshot);
            // Selected incoming edges, not retained locators, place this container.
            middle.core.locator.as_mut().unwrap().start_byte = 90;
            middle.core.locator.as_mut().unwrap().end_byte = 91;
            s.apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                nodes: vec![
                    node("file", None, 0..end, source, snapshot),
                    node("prefix", Some("["), 0..1, source, snapshot),
                    middle,
                    node("body", Some(interior), 1..end - 1, source, snapshot),
                    node("suffix", Some("]"), end - 1..end, source, snapshot),
                ],
                edges: vec![
                    edge("file", "prefix", 0, 0..1, snapshot),
                    edge("file", "middle", 1, 1..end - 1, snapshot),
                    edge("file", "suffix", 2, end - 1..end, snapshot),
                    edge("middle", "body", 0, 1..end - 1, snapshot),
                ],
                evict_file_paths: vec![],
            })
            .await
            .unwrap();
        }
        for (i, source) in sources.iter().enumerate() {
            let result = s
                .reconstruct_code_source_at(&artifact(), &id("file"), at(i as u32 + 1))
                .await
                .unwrap();
            assert_eq!(result.text.as_bytes(), source.as_bytes());
            assert_eq!(result.holder, id("file"));
            assert_eq!(result.extent, 0..source.len() as u64);
            assert_eq!(result.raw_hash, hash(source));
            assert_eq!(result.window.version_start, at(i as u32 + 1));
        }
    }

    #[tokio::test]
    async fn empty_content_is_not_missing_content() {
        let s = store().await;
        s.apply(ChangeSet {
            scope: Scope::Artifact(artifact()),
            nodes: vec![node("file", Some(""), 0..0, "", at(1))],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            ""
        );
        corrupt(&s, "UPDATE nodes SET content=NULL").await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await, Err(SourceReconstructionError::MissingContent { id: bad, extent }) if bad == id("file") && extent == (0..0))
        );
    }

    #[tokio::test]
    async fn unspanned_containment_is_persisted_but_not_source() {
        let s = store().await;
        let mut changes = simple(at(1));
        changes.nodes.push(node(
            "semantic",
            Some("not source bytes"),
            0..4,
            "abcd",
            at(1),
        ));
        let mut semantic = edge("file", "semantic", 0, 0..4, at(1));
        semantic.span = None;
        changes.edges.push(semantic);
        s.apply(changes).await.unwrap();
        let semantic = s
            .get_node(&Scope::Artifact(artifact()), &id("semantic"))
            .await
            .unwrap();
        assert_eq!(semantic.core.content.as_deref(), Some("not source bytes"));
        s.conn.with_read(|c| {
            let columns = c.query_row(
                "SELECT span_ordinal, span_start, span_end FROM edges WHERE scope_kind='artifact' AND artifact_id='source-reconstruction' AND branch='main' AND from_id='source-reconstruction@main/file' AND to_id='source-reconstruction@main/semantic' AND edge_family='contains' AND version_end IS NULL",
                [], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?)),
            )?;
            assert_eq!(columns, (None, None, None));
            Ok(())
        }).await.unwrap();
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
    }

    #[tokio::test]
    async fn adjacent_nonempty_pieces_reconstruct_exact_source() {
        let s = store().await;
        s.apply(simple(at(1))).await.unwrap();
        let result = s
            .reconstruct_code_source_at(&artifact(), &id("file"), at(1))
            .await
            .unwrap();
        assert_eq!(result.text.as_bytes(), b"abcd");
        assert_eq!(result.extent, 0..4);
        assert_eq!(result.raw_hash, hash("abcd"));
    }

    #[tokio::test]
    async fn empty_piece_at_adjacent_boundary_is_not_reversed_or_overlapping() {
        let s = store().await;
        let mut changes = simple(at(1));
        changes
            .nodes
            .push(node("empty", Some(""), 2..2, "abcd", at(1)));
        changes.edges[1].span.as_mut().unwrap().ordinal = 2;
        changes.edges.push(edge("file", "empty", 1, 2..2, at(1)));
        s.apply(changes).await.unwrap();
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
    }

    async fn seeded_nested_bounds() -> SqliteStorage {
        let s = store().await;
        let mut changes = simple(at(1));
        changes.nodes[2].core.content = None;
        changes
            .nodes
            .push(node("body", Some("cd"), 2..4, "abcd", at(1)));
        changes.edges.push(edge("b", "body", 0, 2..4, at(1)));
        s.apply(changes).await.unwrap();
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        s
    }

    #[tokio::test]
    async fn nested_child_below_parent_start_is_outside_not_overlap() {
        let s = seeded_nested_bounds().await;
        corrupt(&s, "UPDATE edges SET span_start=1 WHERE from_id='source-reconstruction@main/b' AND to_id='source-reconstruction@main/body'").await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await,
            Err(SourceReconstructionError::Outside { parent, child, extent, parent_extent })
                if parent == id("b") && child == id("body") && extent == (1..4) && parent_extent == (2..4))
        );
    }

    #[tokio::test]
    async fn nested_child_above_parent_end_is_outside_not_leaf_length() {
        let s = seeded_nested_bounds().await;
        corrupt(&s, "UPDATE edges SET span_end=5 WHERE from_id='source-reconstruction@main/b' AND to_id='source-reconstruction@main/body'").await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await,
            Err(SourceReconstructionError::Outside { parent, child, extent, parent_extent })
                if parent == id("b") && child == id("body") && extent == (2..5) && parent_extent == (2..4))
        );
    }

    #[tokio::test]
    async fn gap_has_its_own_diagnosis() {
        assert!(
            matches!(fault("UPDATE edges SET span_start=3 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::Gap { child, extent, .. } if child == id("b") && extent == (2..3))
        );
    }
    #[tokio::test]
    async fn overlap_has_its_own_diagnosis() {
        assert!(
            matches!(fault("UPDATE edges SET span_start=1 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::Overlap { child, extent, .. } if child == id("b") && extent == (1..2))
        );
    }
    #[tokio::test]
    async fn reversed_range_has_its_own_diagnosis() {
        assert!(
            matches!(fault("PRAGMA ignore_check_constraints=ON; UPDATE edges SET span_end=1 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::Reversed { child, extent } if child == id("b") && extent == (2..1))
        );
    }
    #[tokio::test]
    async fn split_straddle_is_refused_not_clipped() {
        assert!(
            matches!(fault("UPDATE edges SET span_end=5 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::Outside { child, extent, parent_extent, .. } if child == id("b") && extent == (2..5) && parent_extent == (0..4))
        );
    }
    #[tokio::test]
    async fn tail_has_its_own_diagnosis() {
        assert!(
            matches!(fault("DELETE FROM edges WHERE to_id LIKE '%/b'").await, SourceReconstructionError::UncoveredTail { id: bad, extent } if bad == id("file") && extent == (2..4))
        );
    }
    #[tokio::test]
    async fn duplicate_ordinal_is_not_a_hash_failure() {
        assert!(
            matches!(fault("UPDATE edges SET span_ordinal=0 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::Ordinal { child, expected: 1, actual: 0, .. } if child == id("b"))
        );
    }
    #[tokio::test]
    async fn noncontiguous_ordinal_is_not_a_hash_failure() {
        assert!(
            matches!(fault("UPDATE edges SET span_ordinal=3 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::Ordinal { child, expected: 1, actual: 3, .. } if child == id("b"))
        );
    }
    #[tokio::test]
    async fn partially_null_span_is_not_filtered_away() {
        assert!(
            matches!(fault("PRAGMA ignore_check_constraints=ON; UPDATE edges SET span_start=NULL WHERE to_id LIKE '%/b'").await, SourceReconstructionError::MalformedSpan { child, columns: [Some(1), None, Some(4)], .. } if child == id("b"))
        );
    }
    #[tokio::test]
    async fn missing_ordinal_is_not_an_unspanned_edge() {
        assert!(
            matches!(fault("PRAGMA ignore_check_constraints=ON; UPDATE edges SET span_ordinal=NULL WHERE to_id LIKE '%/b'").await, SourceReconstructionError::MalformedSpan { child, .. } if child == id("b"))
        );
    }
    #[tokio::test]
    async fn missing_leaf_content_is_not_empty() {
        assert!(
            matches!(fault("UPDATE nodes SET content=NULL WHERE node_id LIKE '%/b'").await, SourceReconstructionError::MissingContent { id: bad, extent } if bad == id("b") && extent == (2..4))
        );
    }
    #[tokio::test]
    async fn leaf_length_is_checked_before_file_hash() {
        assert!(
            matches!(fault("UPDATE nodes SET content='c' WHERE node_id LIKE '%/b'").await, SourceReconstructionError::LeafLength { id: bad, extent, actual: 1 } if bad == id("b") && extent == (2..4))
        );
    }
    #[tokio::test]
    async fn strict_utf8_refuses_split_multibyte_fragments() {
        assert!(
            matches!(fault("UPDATE nodes SET content=CAST(x'C3FF' AS TEXT) WHERE node_id LIKE '%/b'").await, SourceReconstructionError::InvalidUtf8 { id: bad, extent, valid_up_to: 0 } if bad == id("b") && extent == (2..4))
        );
    }
    #[tokio::test]
    async fn container_duplicate_is_not_silently_ignored() {
        assert!(
            matches!(fault("UPDATE nodes SET content='abcd' WHERE node_id LIKE '%/file'").await, SourceReconstructionError::ContainerContent { id: bad, extent } if bad == id("file") && extent == (0..4))
        );
    }
    #[tokio::test]
    async fn container_content_from_closed_owner_is_not_silently_ignored() {
        let s = seeded().await;
        corrupt(&s, "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,version_start,version_end,content) SELECT scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,0,version_start,NULL FROM nodes WHERE node_id='source-reconstruction@main/file'; UPDATE nodes SET content_source_version=0 WHERE node_id='source-reconstruction@main/file' AND version_start>0").await;
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        // The selected container has no local bytes; only its closed owner duplicates the partition.
        corrupt(&s, "UPDATE nodes SET content='abcd' WHERE node_id='source-reconstruction@main/file' AND version_start=0").await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await,
            Err(SourceReconstructionError::ContainerContent { id: bad, extent })
                if bad == id("file") && extent == (0..4))
        );
    }

    #[tokio::test]
    async fn hidden_successor_local_container_content_is_refused() {
        assert!(
            matches!(fault("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,version_start,version_end,content) SELECT scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,0,version_start,NULL FROM nodes WHERE node_id LIKE '%/file'; UPDATE nodes SET content_source_version=0, content='abcd' WHERE node_id LIKE '%/file' AND version_start>0").await, SourceReconstructionError::ContainerContent { id: bad, .. } if bad == id("file"))
        );
    }
    async fn seeded_closed_leaf_owner() -> SqliteStorage {
        let s = seeded().await;
        corrupt(&s, "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,version_start,version_end,content) SELECT scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,0,version_start,content FROM nodes WHERE node_id LIKE '%/b'; UPDATE nodes SET content_source_version=0, content=NULL WHERE node_id LIKE '%/b' AND version_start>0").await;
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        s
    }

    #[tokio::test]
    async fn leaf_local_payload_cannot_hide_behind_valid_closed_owner() {
        let s = seeded_closed_leaf_owner().await;
        // Both byte choices satisfy the file hash; ownership must reject the row.
        corrupt(
            &s,
            "UPDATE nodes SET content='cd' WHERE node_id LIKE '%/b' AND version_start>0",
        )
        .await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await, Err(SourceReconstructionError::ConflictingContentOwnership { id: bad, owner, extent }) if bad == id("b") && owner == Snapshot::new(0) && extent == (2..4))
        );
        corrupt(
            &s,
            "UPDATE nodes SET content='' WHERE node_id LIKE '%/b' AND version_start>0",
        )
        .await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await, Err(SourceReconstructionError::ConflictingContentOwnership { id: bad, owner, extent }) if bad == id("b") && owner == Snapshot::new(0) && extent == (2..4))
        );
    }

    #[tokio::test]
    async fn closed_owner_lookup_is_branch_scoped() {
        let s = seeded_closed_leaf_owner().await;
        corrupt(&s, "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,file_path,locator_json,version_start,version_end,content) SELECT scope_kind,artifact_id,'other',node_id,kind,name,file_path,locator_json,version_start,version_end,'XX' FROM nodes WHERE node_id LIKE '%/b' AND version_start=0").await;
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        corrupt(
            &s,
            "DELETE FROM nodes WHERE branch='main' AND node_id LIKE '%/b' AND version_start=0",
        )
        .await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await, Err(SourceReconstructionError::MissingOwner { id: bad, owner }) if bad == id("b") && owner == Snapshot::new(0))
        );
    }

    #[tokio::test]
    async fn selected_span_overrides_stale_leaf_locator_offsets() {
        let s = seeded_closed_leaf_owner().await;
        corrupt(&s, "UPDATE nodes SET locator_json=json_set(locator_json,'$.start_byte',90,'$.end_byte',91) WHERE node_id LIKE '%/b' AND version_start>0").await;
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
    }

    #[tokio::test]
    async fn hash_is_checked_after_valid_partition() {
        assert!(
            matches!(fault("UPDATE nodes SET content='ce' WHERE node_id LIKE '%/b'").await, SourceReconstructionError::RawHash { id: bad, expected, actual } if bad == id("file") && expected == hash("abcd") && actual == hash("abce"))
        );
    }
    #[tokio::test]
    async fn historical_missing_child_never_uses_head() {
        let s = seeded().await;
        let mut successor = node("b", Some("cd"), 2..4, "abcd", at(2));
        successor.core.name = "new name".into();
        s.apply(ChangeSet {
            scope: Scope::Artifact(artifact()),
            nodes: vec![successor],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        corrupt(
            &s,
            "DELETE FROM nodes WHERE node_id LIKE '%/b' AND version_end IS NOT NULL",
        )
        .await;
        assert!(
            s.get_node(&Scope::Artifact(artifact()), &id("b"))
                .await
                .is_ok()
        );
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await, Err(SourceReconstructionError::MissingNode { id: bad, at: pin }) if bad == id("b") && pin == at(1))
        );
    }

    #[tokio::test]
    async fn overlapping_child_windows_are_not_first_row_wins() {
        let s = seeded().await;
        let mut successor = node("b", Some("ce"), 2..4, "abce", at(2));
        successor.core.name = "successor".into();
        s.apply(ChangeSet {
            scope: Scope::Artifact(artifact()),
            nodes: vec![successor],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        corrupt(
            &s,
            "UPDATE nodes SET version_end=NULL WHERE node_id LIKE '%/b'",
        )
        .await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(2)).await, Err(SourceReconstructionError::AmbiguousNode { id: bad, at: pin }) if bad == id("b") && pin == at(2))
        );
    }

    #[tokio::test]
    async fn overlapping_holders_are_not_first_row_wins() {
        let s = seeded().await;
        let mut successor = node("file", None, 0..4, "abce", at(2));
        successor.core.name = "successor file".into();
        s.apply(ChangeSet {
            scope: Scope::Artifact(artifact()),
            nodes: vec![successor],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        corrupt(
            &s,
            "UPDATE nodes SET version_end=NULL WHERE node_id LIKE '%/file'",
        )
        .await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(2)).await, Err(SourceReconstructionError::AmbiguousNode { id: bad, at: pin }) if bad == id("file") && pin == at(2))
        );
    }

    #[tokio::test]
    async fn negative_span_is_malformed_not_wrapped() {
        assert!(
            matches!(fault("PRAGMA ignore_check_constraints=ON; UPDATE edges SET span_start=-1 WHERE to_id LIKE '%/b'").await, SourceReconstructionError::MalformedSpan { child, columns: [Some(1), Some(-1), Some(4)], .. } if child == id("b"))
        );
    }

    #[tokio::test]
    async fn working_pin_is_refused_before_reading() {
        let s = seeded().await;
        let pin = Snapshot::new(at(1).value() + 1);
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), pin).await, Err(SourceReconstructionError::UncommittedSnapshot(actual)) if actual == pin)
        );
    }

    #[tokio::test]
    async fn branch_is_part_of_every_lookup() {
        let s = seeded().await;
        let other = ArtifactRef::new("source-reconstruction", "other").unwrap();
        assert!(
            matches!(s.reconstruct_code_source_at(&other, &id("file"), at(1)).await, Err(SourceReconstructionError::MissingNode { id: bad, .. }) if bad == id("file"))
        );
    }

    #[tokio::test]
    async fn owner_missing_is_distinct_from_owner_content_missing() {
        assert!(
            matches!(fault("UPDATE nodes SET content=NULL, content_source_version=9000000 WHERE node_id LIKE '%/b'").await, SourceReconstructionError::MissingOwner { id: bad, owner } if bad == id("b") && owner == at(9))
        );
        assert!(
            matches!(fault("UPDATE nodes SET content=NULL, content_source_version=version_start WHERE node_id LIKE '%/b'").await, SourceReconstructionError::MissingContent { id: bad, .. } if bad == id("b"))
        );
    }

    #[tokio::test]
    async fn holder_and_file_metadata_have_specific_errors() {
        assert!(
            matches!(fault("UPDATE nodes SET kind='code.Function' WHERE node_id LIKE '%/file'").await, SourceReconstructionError::WrongHolderKind { id: bad, .. } if bad == id("file"))
        );
        assert!(
            matches!(fault("UPDATE nodes SET locator_json=NULL WHERE node_id LIKE '%/b'").await, SourceReconstructionError::MissingLocator { id: bad } if bad == id("b"))
        );
        assert!(
            matches!(fault("UPDATE nodes SET locator_json='{}' WHERE node_id LIKE '%/b'").await, SourceReconstructionError::InvalidLocator { id: bad, .. } if bad == id("b"))
        );
        assert!(
            matches!(fault("UPDATE nodes SET locator_json=json_set(locator_json,'$.file_path','other.rs') WHERE node_id LIKE '%/b'").await, SourceReconstructionError::WrongFile { id: bad, actual, .. } if bad == id("b") && actual == "other.rs")
        );
        assert!(
            matches!(fault("UPDATE nodes SET locator_json=json_set(locator_json,'$.start_byte',1) WHERE node_id LIKE '%/file'").await, SourceReconstructionError::HolderStart { id: bad, start: 1 } if bad == id("file"))
        );
    }

    fn digest(c: char) -> hylla_storage::IngestDigest {
        hylla_storage::IngestDigest::new(c.to_string().repeat(64)).unwrap()
    }

    async fn candidate(
        s: &SqliteStorage,
        base: Option<Snapshot>,
        pin: Snapshot,
        changes: ChangeSet,
    ) -> hylla_storage::IngestCandidateApply {
        hylla_storage::IngestCandidateApply {
            artifact: artifact(),
            expected_base: base,
            expected_mutation_epoch: s.artifact_mutation_epoch(&artifact()).await.unwrap(),
            candidate: pin,
            publication_mapping: None,
            request_digest: digest('a'),
            write_digest: digest('b'),
            changes,
            retained_nodes: vec![],
            geometry_effects: vec![],
            authoritative_outbound_sources: vec![],
            retained_summary_invalidations: vec![],
            embeddings: vec![],
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        }
    }

    /// The durable row UUID of `node`'s open generation: an invalidation names
    /// the exact row, since a path id alone cannot tell generations apart.
    async fn open_row_uuid(s: &SqliteStorage, node: &Node) -> String {
        let mut rows = s
            .conn
            .query(
                "SELECT uuid FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 \
                 AND branch=?2 AND node_id=?3 AND version_start=?4 AND version_end IS NULL",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    node.core.id.as_str(),
                    node.version.version_start.value(),
                ),
            )
            .await
            .unwrap();
        rows.next()
            .await
            .unwrap()
            .expect("an open row")
            .get(0)
            .unwrap()
    }

    async fn finalize(s: &SqliteStorage, pin: Snapshot) {
        s.finalize_ingest_candidate(hylla_storage::IngestFinalize {
            artifact: artifact(),
            candidate: pin,
            publication_mapping: None,
            request_digest: digest('a'),
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![2],
            split_label: None,
            structural_only: true,
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn applied_candidate_is_hidden_at_its_pin_and_old_history_still_reads() {
        let s = store().await;
        let first = candidate(&s, None, at(1), simple(at(1))).await;
        s.apply_ingest_candidate(first).await.unwrap();
        finalize(&s, at(1)).await;
        let mut changed = simple(at(2));
        changed.nodes[0]
            .core
            .locator
            .as_mut()
            .unwrap()
            .file_raw_hash = hash("abce");
        changed.nodes[2].core.content = Some("ce".into());
        changed.evict_file_paths = vec!["src/lib.rs".into()];
        let pending = candidate(&s, Some(at(1)), at(2), changed).await;
        s.apply_ingest_candidate(pending).await.unwrap();
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(2)).await, Err(SourceReconstructionError::MissingNode { id: bad, at: pin }) if bad == id("file") && pin == at(2))
        );
        finalize(&s, at(2)).await;
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(1))
                .await
                .unwrap()
                .text,
            "abcd"
        );
        assert_eq!(
            s.reconstruct_code_source_at(&artifact(), &id("file"), at(2))
                .await
                .unwrap()
                .text,
            "abce"
        );
    }

    async fn submit_summary(s: &SqliteStorage, prior: &Node) {
        let mut completed = prior.clone();
        completed.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "source-test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: prior.enrichment.as_ref().map_or(1, |e| e.review_pass + 1),
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "exact leaf source".into(),
        });
        s.apply_enrichment_submit(
            ChangeSet {
                scope: Scope::Artifact(artifact()),
                nodes: vec![completed],
                edges: vec![],
                evict_file_paths: vec![],
            },
            hylla_storage::CasExpectation {
                node_id: prior.core.id.clone(),
                expected_version_start: prior.version.version_start,
                intent: hylla_storage::CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint: prior.core.content_fingerprint(),
                    expected_prior_enrichment: prior.enrichment.clone(),
                    children: Default::default(),
                },
            },
            vec![0.8, 0.1, 0.2],
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn repeated_real_summary_successors_reference_original_closed_byte_owner() {
        let s = SqliteStorage::open_in_memory().await.unwrap();
        s.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
            .unwrap();
        s.ensure_schema().await.unwrap();
        let first = candidate(&s, None, at(1), simple(at(1))).await;
        s.apply_ingest_candidate(first).await.unwrap();
        finalize(&s, at(1)).await;
        let scope = Scope::Artifact(artifact());
        let original = s.get_node(&scope, &id("b")).await.unwrap();
        submit_summary(&s, &original).await;
        let mut pins = vec![at(1)];
        for _ in 0..2 {
            let prior = s.get_node(&scope, &id("b")).await.unwrap();
            let base = s.get_artifact(&artifact()).await.unwrap().latest_version;
            let pin = Snapshot::committed(base.value() / Snapshot::SCALE + 1).unwrap();
            let empty = ChangeSet {
                scope: scope.clone(),
                nodes: vec![],
                edges: vec![],
                evict_file_paths: vec![],
            };
            let mut request = candidate(&s, Some(base), pin, empty).await;
            request.retained_summary_invalidations.push(
                hylla_storage::RetainedSummaryInvalidation {
                    node_id: prior.core.id.clone(),
                    expected_uuid: open_row_uuid(&s, &prior).await,
                    expected_version_start: prior.version.version_start,
                    expected_content_fingerprint: prior.core.content_fingerprint(),
                },
            );
            s.apply_ingest_candidate(request).await.unwrap();
            finalize(&s, pin).await;
            let pending = s.get_node(&scope, &id("b")).await.unwrap();
            submit_summary(&s, &pending).await;
            pins.push(pin);
            pins.push(s.get_artifact(&artifact()).await.unwrap().latest_version);
        }
        for pin in pins {
            assert_eq!(
                s.reconstruct_code_source_at(&artifact(), &id("file"), pin)
                    .await
                    .unwrap()
                    .text,
                "abcd"
            );
        }
        s.conn.with_read(|c| {
            let mut statement = c.prepare("SELECT version_start, version_end, CAST(content AS BLOB), content_source_version FROM nodes WHERE node_id='source-reconstruction@main/b' ORDER BY version_start")?;
            let rows = statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<Vec<u8>>>(2)?, r.get::<_, Option<i64>>(3)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].2.as_deref(), Some(b"cd".as_slice()));
            assert!(rows[0].1.is_some());
            for row in &rows[1..] {
                assert_eq!(row.2, None);
                assert_eq!(row.3, Some(at(1).value()));
            }
            Ok(())
        }).await.unwrap();
    }

    mod projection_tests {
        include!("projection_tests.rs");
    }

    #[tokio::test]
    async fn cycle_has_its_own_diagnosis() {
        let s = seeded().await;
        corrupt(&s, "UPDATE nodes SET content=NULL WHERE node_id LIKE '%/a'; UPDATE edges SET to_id='source-reconstruction@main/file', span_end=4 WHERE to_id LIKE '%/a'; DELETE FROM edges WHERE to_id LIKE '%/b'").await;
        assert!(
            matches!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await, Err(SourceReconstructionError::Cycle { id: bad, extent }) if bad == id("file") && extent == (0..4))
        );
    }
}
