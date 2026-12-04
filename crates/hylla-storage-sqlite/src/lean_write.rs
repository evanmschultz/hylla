//! The write of a Lean board file: one immediate transaction that raises the
//! board clock once and stamps every row it touches with the new number.
//!
//! A Lean file keeps one current row per item, edited in place. A removed
//! item or link is deleted and leaves a trace in `gone`, upserted on its id
//! so a reader of what changed since a write sees the newest removal; making
//! the item or link again deletes that trace in the same write. An item's
//! trace id is its node id, a link's is [`lean_link_trace_id`]: the storage
//! builds both, so no caller's id can reach another's trace. A Lean file
//! has no embedding table, so a deleted row has no embedding window to
//! retire.
//!
//! A place's parent is another card, never the card itself, and never a card
//! that sits below it at any depth: the write walks the stored parents up
//! from the new one, a bounded number of steps. An update never changes an
//! item's kind.

use hylla_model::{Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, Validate};
use hylla_storage::{
    LeanBoardWrite, LeanBoardWritten, LeanChange, LeanChangeField, LeanOp, LeanPlace, LeanTrace,
    lean_link_trace_id,
};
use rusqlite::{Connection, OptionalExtension};

use crate::apply::{edge_row, node_row};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// The newest write number the clock gave out.
const READ_CLOCK_SQL: &str = "SELECT last FROM board_clock WHERE id = 1";

/// Raises the clock to the write's number; its triggers refuse a fall.
const RAISE_CLOCK_SQL: &str = "UPDATE board_clock SET last = ?1 WHERE id = 1";

/// The stored kind of a card: hylla-work's `WorkNodeKind::Card` token. A
/// place row is kept for a card alone.
const CARD_KIND: &str = "work.card";

/// An item row's `changed_seq`, by its identity in the scope.
const CHANGED_SEQ_SQL: &str = "SELECT changed_seq FROM nodes
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4";

/// A new item row: the Legacy row's 20 columns, then `changed_seq` and `maker`.
const MAKE_NODE_SQL: &str = "INSERT INTO nodes
            (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
             locator_json, snapshot_start, snapshot_end, enrichment_json,
             enrichment_status, review_due, review_pass, content, veracity,
             embedding_rejected, external_calls_json, split_label_json, structural_only,
             changed_seq, maker)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
             ?19, ?20, ?21, ?22)";

/// An item row rewritten in place. The row's identity, start, end and maker
/// stay; the WHERE holds the `changed_seq` the write checked, so a row that
/// moved under it is not written.
const UPDATE_NODE_SQL: &str = "UPDATE nodes SET
            kind = ?5, name = ?6, file_path = ?7, locator_json = ?8, enrichment_json = ?9,
            enrichment_status = ?10, review_due = ?11, review_pass = ?12, content = ?13,
            veracity = ?14, embedding_rejected = ?15, external_calls_json = ?16,
            split_label_json = ?17, structural_only = ?18, changed_seq = ?19
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
           AND changed_seq = ?20";

/// Stamps a card's row with the write's number when its place changes.
const STAMP_NODE_SQL: &str = "UPDATE nodes SET changed_seq = ?5
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4";

/// Deletes an item row at the `changed_seq` the write checked.
const REMOVE_NODE_SQL: &str = "DELETE FROM nodes
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
       AND changed_seq = ?5";

/// An item row's kind, by its identity in the scope.
const ITEM_KIND_SQL: &str = "SELECT kind FROM nodes
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4";

/// Whether a place row names an item as its parent.
const PARENT_OF_SQL: &str = "SELECT EXISTS(SELECT 1 FROM board_place WHERE parent = ?1)";

/// A card's parent in its place row; no row, or a NULL parent, is none.
const PARENT_SQL: &str = "SELECT parent FROM board_place WHERE card = ?1";

/// How many parents the walk from a new parent up to the top reads before it
/// refuses: a deeper chain is no board a person makes, and a file whose
/// stored parents loop, as no write here makes, ends the walk.
const PARENT_WALK_LIMIT: usize = 1_000;

/// Whether a link still names an item, from either end.
const LINKED_SQL: &str = "SELECT EXISTS(SELECT 1 FROM edges
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND (from_id = ?4 OR to_id = ?4))";

/// A card's place row, written whole.
const PUT_PLACE_SQL: &str = "INSERT INTO board_place
            (card, column, saved_rank, pinned, archived, colour, parent)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (card) DO UPDATE SET
            column = excluded.column, saved_rank = excluded.saved_rank,
            pinned = excluded.pinned, archived = excluded.archived,
            colour = excluded.colour, parent = excluded.parent";

/// Deletes a removed card's place row.
const REMOVE_PLACE_SQL: &str = "DELETE FROM board_place WHERE card = ?1";

/// A new link row, open from the write's number: the Legacy row's 16 columns.
const MAKE_EDGE_SQL: &str = "INSERT INTO edges
            (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
             algo_provenance, confidence, confidence_tier, veracity, snapshot_start, snapshot_end,
             span_ordinal, span_start, span_end)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)";

/// The write number a link row opened at, by its key.
const EDGE_START_SQL: &str = "SELECT snapshot_start FROM edges
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7";

/// Deletes a link row by its key at the opening number the write checked, so
/// a link removed and made again since the writer read it is not deleted.
const REMOVE_EDGE_SQL: &str = "DELETE FROM edges
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
       AND snapshot_start = ?8";

/// A removal trace, one per id: a later removal of the same id moves it up,
/// and inside one write, where both share the number, the later one wins.
const TRACE_SQL: &str = "INSERT INTO gone (id, seq, kind, card, column)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET
            seq = excluded.seq, kind = excluded.kind, card = excluded.card,
            column = excluded.column
         WHERE excluded.seq >= gone.seq";

/// Deletes the trace of an id that exists again.
const CLEAR_TRACE_SQL: &str = "DELETE FROM gone WHERE id = ?1";

/// One change row of the write.
const APPEND_CHANGE_SQL: &str = "INSERT INTO board_change
            (seq, item, at, author, field, old_value, old_written_seq, patch, whole,
             text_hash, to_list)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";

/// What a writer reads of one item before it writes: its `changed_seq`, its
/// place row, and how many of its text change rows the file holds.
const ITEM_STATE_SQL: &str = "SELECT n.changed_seq, p.column, p.saved_rank, p.pinned, p.archived,
            p.colour, p.parent,
            (SELECT count(*) FROM board_change c WHERE c.item = n.node_id AND c.field = ?5)
       FROM nodes n LEFT JOIN board_place p ON p.card = n.node_id
      WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3 AND n.node_id = ?4";

/// The shortest RFC 3339 time: `YYYY-MM-DDTHH:MM:SSZ`.
const SHORTEST_TIME: usize = 20;

/// The scope's three key columns, owned so the write can move into the
/// connection's closure.
struct ScopeKey {
    kind: &'static str,
    artifact_id: String,
    branch: String,
}

impl ScopeKey {
    fn of(scope: &Scope) -> Self {
        let (kind, artifact_id, branch) = scope_columns(scope);
        Self {
            kind,
            artifact_id: artifact_id.to_owned(),
            branch: branch.to_owned(),
        }
    }
}

/// One item of a Lean file as its writer reads it before a write: the
/// number the write must name as `expected`, the card's place, and the count
/// a text change needs to know whether it stores the older text whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeanItemState {
    /// The item's `changed_seq`: the last write that touched its row.
    pub changed_seq: Snapshot,
    /// Its place row; `None` for an item that is not a placed card.
    pub place: Option<LeanPlace>,
    /// How many `text` change rows the file holds for it.
    pub text_changes: u64,
}

impl SqliteStorage {
    /// The write state of `id` in a Lean file, `None` when it has no row:
    /// what a writer reads before it builds its [`LeanBoardWrite`]. The
    /// write checks the number again under its lock, so a read that went
    /// stale is refused there as drift.
    ///
    /// # Errors
    /// [`SqliteError::LeanOnly`] or [`SqliteError::BoardFormatUnread`]
    /// before any statement; [`SqliteError::CorruptRow`] for a stored parent
    /// that is no node id; [`SqliteError::Backend`] on a SQLite failure.
    pub async fn lean_item_state(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Option<LeanItemState>, SqliteError> {
        self.require_lean("a Lean item's write state")?;
        let key = ScopeKey::of(scope);
        let id = id.clone();
        self.conn
            .with_read(move |conn| {
                let found = conn
                    .prepare_cached(ITEM_STATE_SQL)?
                    .query_row(
                        (
                            key.kind,
                            key.artifact_id.as_str(),
                            key.branch.as_str(),
                            id.as_str(),
                            LeanChangeField::Text.as_str(),
                        ),
                        |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, Option<String>>(1)?,
                                row.get::<_, Option<String>>(2)?,
                                row.get::<_, Option<bool>>(3)?,
                                row.get::<_, Option<bool>>(4)?,
                                row.get::<_, Option<String>>(5)?,
                                row.get::<_, Option<String>>(6)?,
                                row.get::<_, i64>(7)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((changed, column, saved_rank, pinned, archived, colour, parent, texts)) =
                    found
                else {
                    return Ok(None);
                };
                let place = match column {
                    Some(column) => Some(LeanPlace {
                        card: id.clone(),
                        column,
                        saved_rank,
                        pinned: pinned.unwrap_or(false),
                        archived: archived.unwrap_or(false),
                        colour,
                        parent: parent
                            .as_deref()
                            .map(crate::reads::parse_node_id)
                            .transpose()?,
                    }),
                    None => None,
                };
                Ok(Some(LeanItemState {
                    changed_seq: Snapshot::new(changed),
                    place,
                    text_changes: u64::try_from(texts).unwrap_or(0),
                }))
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::lean_board_write`]. One `BEGIN
    /// IMMEDIATE` transaction reads the stamp, raises the board clock to the
    /// next committed band, applies each operation in order at that number,
    /// appends each change row under it, and commits. Any refusal rolls the
    /// whole write back, the clock too.
    ///
    /// # Errors
    /// [`SqliteError::LeanOnly`] or [`SqliteError::BoardFormatUnread`] before
    /// any statement, and [`SqliteError::LeanOnly`] again for a file
    /// restamped since the open, read under the write lock;
    /// [`SqliteError::LeanWriteInvalid`] for a write that breaks its own
    /// rules; [`SqliteError::LeanWriteDrift`] for an item other than the
    /// writer read, [`SqliteError::LeanLinkDrift`] for a link; [`SqliteError::CorruptRow`] for a file with no clock row;
    /// [`SqliteError::SchemaTooNew`] for a stamp this build does not know;
    /// [`SqliteError::Backend`] on a SQLite failure.
    pub async fn lean_board_write(
        &self,
        scope: &Scope,
        write: &LeanBoardWrite,
    ) -> Result<LeanBoardWritten, SqliteError> {
        self.require_lean("a Lean board write")?;
        check_write(scope, write)?;
        let key = ScopeKey::of(scope);
        let write = write.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let tx = crate::schema::begin_lean_write(conn, role)?;
                let seq = raise_clock(&tx)?;
                for op in &write.ops {
                    apply_op(&tx, &key, seq, op)?;
                }
                for change in &write.changes {
                    require_change_item(&tx, &key, &write.ops, &change.item)?;
                    append_change(&tx, seq, change)?;
                }
                tx.commit()?;
                Ok(LeanBoardWritten { seq })
            })
            .await
    }
}

fn invalid(reason: impl Into<String>) -> SqliteError {
    SqliteError::LeanWriteInvalid {
        reason: reason.into(),
    }
}

/// The write's own rules, checked before the lock is taken.
fn check_write(scope: &Scope, write: &LeanBoardWrite) -> Result<(), SqliteError> {
    if !matches!(scope, Scope::Artifact(_)) {
        return Err(invalid("a Lean board lives in an artifact scope"));
    }
    if write.ops.is_empty() && write.changes.is_empty() {
        return Err(invalid("the write holds no operation and no change row"));
    }
    for (index, op) in write.ops.iter().enumerate() {
        check_op(scope, op).map_err(|reason| invalid(format!("operation {index}: {reason}")))?;
    }
    let mut seen = std::collections::HashSet::new();
    for (index, change) in write.changes.iter().enumerate() {
        if change.author.is_empty() {
            return Err(invalid(format!("change row {index} has no author")));
        }
        if change.at.chars().count() < SHORTEST_TIME {
            return Err(invalid(format!(
                "change row {index}'s time {:?} is shorter than RFC 3339",
                change.at
            )));
        }
        if !seen.insert((&change.item, change.field)) {
            return Err(invalid(format!(
                "change row {index} repeats item {} and field {}",
                change.item,
                change.field.as_str()
            )));
        }
    }
    Ok(())
}

fn check_op(scope: &Scope, op: &LeanOp) -> Result<(), String> {
    match op {
        LeanOp::MakeNode { node, maker } => {
            if maker.is_empty() {
                return Err("the item has no maker".into());
            }
            check_node(scope, node)
        }
        LeanOp::UpdateNode { node, .. } => check_node(scope, node),
        LeanOp::RemoveNode { trace, .. } => check_trace(trace),
        LeanOp::PutPlace { place, .. } => {
            if place.column.is_empty() {
                return Err("the place has no column".into());
            }
            Ok(())
        }
        LeanOp::MakeEdge { edge } => check_edge(scope, edge),
        LeanOp::RemoveEdge { trace, .. } => check_trace(trace),
    }
}

fn check_node(scope: &Scope, node: &Node) -> Result<(), String> {
    if &node.core.scope != scope {
        return Err(format!("item {} lives in another scope", node.core.id));
    }
    if node.version.snapshot_end.is_some() {
        return Err(format!("item {} carries a closed window", node.core.id));
    }
    node.validate().map_err(|error| error.to_string())
}

fn check_edge(scope: &Scope, edge: &Edge) -> Result<(), String> {
    if &edge.scope != scope {
        return Err(format!(
            "link {} -> {} lives in another scope",
            edge.from, edge.to
        ));
    }
    if edge.version.snapshot_end.is_some() {
        return Err(format!(
            "link {} -> {} carries a closed window",
            edge.from, edge.to
        ));
    }
    edge.validate().map_err(|error| error.to_string())
}

fn check_trace(trace: &LeanTrace) -> Result<(), String> {
    if trace.kind.is_empty() {
        return Err("the removal trace has no kind".into());
    }
    Ok(())
}

/// Raises the board clock to the committed band after its value and returns
/// the new number. A file with no clock row is refused as corrupt, never
/// counted from zero.
fn raise_clock(tx: &Connection) -> Result<Snapshot, SqliteError> {
    let last: Option<i64> = tx
        .query_row(READ_CLOCK_SQL, (), |row| row.get(0))
        .optional()?;
    let last = last.ok_or_else(|| {
        SqliteError::CorruptRow("a Lean board file has no board clock row".into())
    })?;
    let seq = Snapshot::new(last).next_committed()?;
    tx.execute(RAISE_CLOCK_SQL, [seq.value()])?;
    Ok(seq)
}

fn changed_seq(tx: &Connection, key: &ScopeKey, id: &NodeId) -> Result<Option<i64>, SqliteError> {
    Ok(tx
        .prepare_cached(CHANGED_SEQ_SQL)?
        .query_row(
            (
                key.kind,
                key.artifact_id.as_str(),
                key.branch.as_str(),
                id.as_str(),
            ),
            |row| row.get(0),
        )
        .optional()?)
}

fn item_kind(tx: &Connection, key: &ScopeKey, id: &NodeId) -> Result<Option<String>, SqliteError> {
    Ok(tx
        .prepare_cached(ITEM_KIND_SQL)?
        .query_row(
            (
                key.kind,
                key.artifact_id.as_str(),
                key.branch.as_str(),
                id.as_str(),
            ),
            |row| row.get(0),
        )
        .optional()?)
}

/// Refuses unless `id` has an item row in the scope; `what` names its role.
fn require_item(
    tx: &Connection,
    key: &ScopeKey,
    id: &NodeId,
    what: &str,
) -> Result<(), SqliteError> {
    if changed_seq(tx, key, id)?.is_none() {
        return Err(invalid(format!("{what} {id} has no row")));
    }
    Ok(())
}

/// Refuses a change row whose item has no row after the write's operations,
/// unless an operation of this write removed it.
fn require_change_item(
    tx: &Connection,
    key: &ScopeKey,
    ops: &[LeanOp],
    item: &NodeId,
) -> Result<(), SqliteError> {
    let removed_here = ops
        .iter()
        .any(|op| matches!(op, LeanOp::RemoveNode { id, .. } if id == item));
    if removed_here {
        return Ok(());
    }
    require_item(tx, key, item, "the change row's item")
}

/// A link's identity in the scope, as its key columns.
struct LinkKey<'a> {
    from: &'a NodeId,
    to: &'a NodeId,
    family: EdgeFamily,
    relation: &'a str,
}

impl LinkKey<'_> {
    fn trace_id(&self) -> String {
        let relation = (!self.relation.is_empty()).then_some(self.relation);
        lean_link_trace_id(self.from, self.to, self.family, relation)
    }

    /// The write number the link opened at, or `None` when it has no row.
    fn start(&self, tx: &Connection, key: &ScopeKey) -> Result<Option<i64>, SqliteError> {
        Ok(tx
            .prepare_cached(EDGE_START_SQL)?
            .query_row(
                (
                    key.kind,
                    key.artifact_id.as_str(),
                    key.branch.as_str(),
                    self.from.as_str(),
                    self.to.as_str(),
                    self.family.as_str(),
                    self.relation,
                ),
                |row| row.get(0),
            )
            .optional()?)
    }

    fn drift(&self, expected: Option<i64>, found: Option<i64>) -> SqliteError {
        SqliteError::LeanLinkDrift {
            link: format!(
                "{} -> {} ({}, relation {:?})",
                self.from,
                self.to,
                self.family.as_str(),
                self.relation
            ),
            expected,
            found,
        }
    }
}

/// Refuses unless the stored `changed_seq` of `id` is `expected`.
fn require_changed_seq(
    tx: &Connection,
    key: &ScopeKey,
    id: &NodeId,
    expected: Option<Snapshot>,
) -> Result<(), SqliteError> {
    let found = changed_seq(tx, key, id)?;
    let expected = expected.map(Snapshot::value);
    if found == expected {
        return Ok(());
    }
    Err(SqliteError::LeanWriteDrift {
        item: id.as_str().to_owned(),
        expected,
        found,
    })
}

fn apply_op(
    tx: &Connection,
    key: &ScopeKey,
    seq: Snapshot,
    op: &LeanOp,
) -> Result<(), SqliteError> {
    match op {
        LeanOp::MakeNode { node, maker } => make_node(tx, key, seq, node, maker),
        LeanOp::UpdateNode { node, expected } => update_node(tx, key, seq, node, *expected),
        LeanOp::RemoveNode {
            id,
            expected,
            trace,
        } => remove_node(tx, key, seq, id, *expected, trace),
        LeanOp::PutPlace { place, expected } => put_place(tx, key, seq, place, *expected),
        LeanOp::MakeEdge { edge } => make_edge(tx, key, seq, edge),
        LeanOp::RemoveEdge {
            from,
            to,
            edge_family,
            relation_kind,
            expected,
            trace,
        } => {
            let link = LinkKey {
                from,
                to,
                family: *edge_family,
                relation: relation_kind.as_deref().unwrap_or(""),
            };
            let removed = tx.prepare_cached(REMOVE_EDGE_SQL)?.execute((
                key.kind,
                key.artifact_id.as_str(),
                key.branch.as_str(),
                from.as_str(),
                to.as_str(),
                edge_family.as_str(),
                link.relation,
                expected.value(),
            ))?;
            if removed != 1 {
                return Err(link.drift(Some(expected.value()), link.start(tx, key)?));
            }
            write_trace(tx, &link.trace_id(), seq, trace)
        }
    }
}

fn make_node(
    tx: &Connection,
    key: &ScopeKey,
    seq: Snapshot,
    node: &Node,
    maker: &str,
) -> Result<(), SqliteError> {
    require_changed_seq(tx, key, &node.core.id, None)?;
    let mut row = node_row(key.kind, &key.artifact_id, &key.branch, node)?.to_vec();
    row[8] = rusqlite::types::Value::Integer(seq.value());
    row[9] = rusqlite::types::Value::Null;
    row.push(rusqlite::types::Value::Integer(seq.value()));
    row.push(rusqlite::types::Value::Text(maker.to_owned()));
    tx.prepare_cached(MAKE_NODE_SQL)?
        .execute(rusqlite::params_from_iter(row))?;
    tx.prepare_cached(CLEAR_TRACE_SQL)?
        .execute([node.core.id.as_str()])?;
    Ok(())
}

fn update_node(
    tx: &Connection,
    key: &ScopeKey,
    seq: Snapshot,
    node: &Node,
    expected: Snapshot,
) -> Result<(), SqliteError> {
    require_changed_seq(tx, key, &node.core.id, Some(expected))?;
    // The id is made from the kind, and a place row is kept for a card
    // alone, so an item keeps the kind it was made with.
    let stored = item_kind(tx, key, &node.core.id)?;
    if stored.as_deref() != Some(node.core.kind.as_str()) {
        return Err(invalid(format!(
            "item {} is a {}; an update never changes its kind to {}",
            node.core.id,
            stored.unwrap_or_default(),
            node.core.kind
        )));
    }
    let row = node_row(key.kind, &key.artifact_id, &key.branch, node)?;
    // The identity (0-3) and the payload (4-7, 10-19); the window (8, 9) stays.
    let mut params: Vec<rusqlite::types::Value> = row[..8].to_vec();
    params.extend_from_slice(&row[10..]);
    params.push(rusqlite::types::Value::Integer(seq.value()));
    params.push(rusqlite::types::Value::Integer(expected.value()));
    let written = tx
        .prepare_cached(UPDATE_NODE_SQL)?
        .execute(rusqlite::params_from_iter(params))?;
    if written != 1 {
        return Err(SqliteError::CorruptRow(format!(
            "the in-place write of {} wrote {written} rows",
            node.core.id
        )));
    }
    Ok(())
}

fn remove_node(
    tx: &Connection,
    key: &ScopeKey,
    seq: Snapshot,
    id: &NodeId,
    expected: Snapshot,
    trace: &LeanTrace,
) -> Result<(), SqliteError> {
    require_changed_seq(tx, key, id, Some(expected))?;
    let linked: bool = tx.prepare_cached(LINKED_SQL)?.query_row(
        (
            key.kind,
            key.artifact_id.as_str(),
            key.branch.as_str(),
            id.as_str(),
        ),
        |row| row.get(0),
    )?;
    if linked {
        return Err(invalid(format!(
            "item {id} is still named by a link; remove its links first"
        )));
    }
    let parent: bool = tx
        .prepare_cached(PARENT_OF_SQL)?
        .query_row([id.as_str()], |row| row.get(0))?;
    if parent {
        return Err(invalid(format!(
            "item {id} is the parent in a place row; move its children first"
        )));
    }
    tx.prepare_cached(REMOVE_NODE_SQL)?.execute((
        key.kind,
        key.artifact_id.as_str(),
        key.branch.as_str(),
        id.as_str(),
        expected.value(),
    ))?;
    tx.prepare_cached(REMOVE_PLACE_SQL)?
        .execute([id.as_str()])?;
    write_trace(tx, id.as_str(), seq, trace)
}

fn put_place(
    tx: &Connection,
    key: &ScopeKey,
    seq: Snapshot,
    place: &LeanPlace,
    expected: Option<Snapshot>,
) -> Result<(), SqliteError> {
    match expected {
        Some(expected) => require_changed_seq(tx, key, &place.card, Some(expected))?,
        None => require_item(tx, key, &place.card, "card")?,
    }
    let kind = item_kind(tx, key, &place.card)?;
    if kind.as_deref() != Some(CARD_KIND) {
        return Err(invalid(format!(
            "item {} is a {}, not a card; only a card has a place",
            place.card,
            kind.unwrap_or_default()
        )));
    }
    if let Some(parent) = &place.parent {
        require_parent(tx, key, &place.card, parent)?;
    }
    tx.prepare_cached(STAMP_NODE_SQL)?.execute((
        key.kind,
        key.artifact_id.as_str(),
        key.branch.as_str(),
        place.card.as_str(),
        seq.value(),
    ))?;
    tx.prepare_cached(PUT_PLACE_SQL)?.execute((
        place.card.as_str(),
        place.column.as_str(),
        place.saved_rank.as_deref(),
        place.pinned,
        place.archived,
        place.colour.as_deref(),
        place.parent.as_ref().map(NodeId::as_str),
    ))?;
    Ok(())
}

/// Refuses `parent` for `card` unless it is another card with a row and
/// the chain of parents above it never reaches `card`.
fn require_parent(
    tx: &Connection,
    key: &ScopeKey,
    card: &NodeId,
    parent: &NodeId,
) -> Result<(), SqliteError> {
    require_item(tx, key, parent, "the parent")?;
    if parent == card {
        return Err(invalid(format!("card {card} cannot be its own parent")));
    }
    let kind = item_kind(tx, key, parent)?;
    if kind.as_deref() != Some(CARD_KIND) {
        return Err(invalid(format!(
            "the parent {parent} is a {}, not a card",
            kind.unwrap_or_default()
        )));
    }
    let mut above: String = parent.as_str().to_owned();
    for _ in 0..PARENT_WALK_LIMIT {
        let next: Option<Option<String>> = tx
            .prepare_cached(PARENT_SQL)?
            .query_row([above.as_str()], |row| row.get(0))
            .optional()?;
        let Some(next) = next.flatten() else {
            return Ok(());
        };
        if next == card.as_str() {
            return Err(invalid(format!(
                "putting card {card} under {parent} makes a loop: {parent} sits below it"
            )));
        }
        above = next;
    }
    Err(invalid(format!(
        "the parents above {parent} pass {PARENT_WALK_LIMIT} cards or loop; card {card} is not put under it"
    )))
}

fn make_edge(
    tx: &Connection,
    key: &ScopeKey,
    seq: Snapshot,
    edge: &Edge,
) -> Result<(), SqliteError> {
    require_item(tx, key, &edge.from, "the link's source")?;
    require_item(tx, key, &edge.to, "the link's target")?;
    let link = LinkKey {
        from: &edge.from,
        to: &edge.to,
        family: edge.edge_family,
        relation: edge.relation_kind.as_deref().unwrap_or(""),
    };
    if let Some(found) = link.start(tx, key)? {
        return Err(link.drift(None, Some(found)));
    }
    let mut row = edge_row(key.kind, &key.artifact_id, &key.branch, edge)?;
    row[11] = rusqlite::types::Value::Integer(seq.value());
    row[12] = rusqlite::types::Value::Null;
    tx.prepare_cached(MAKE_EDGE_SQL)?
        .execute(rusqlite::params_from_iter(row))?;
    tx.prepare_cached(CLEAR_TRACE_SQL)?
        .execute([link.trace_id()])?;
    Ok(())
}

fn write_trace(
    tx: &Connection,
    id: &str,
    seq: Snapshot,
    trace: &LeanTrace,
) -> Result<(), SqliteError> {
    tx.prepare_cached(TRACE_SQL)?.execute((
        id,
        seq.value(),
        trace.kind.as_str(),
        trace.card.as_ref().map(NodeId::as_str),
        trace.column.as_deref(),
    ))?;
    Ok(())
}

fn append_change(tx: &Connection, seq: Snapshot, change: &LeanChange) -> Result<(), SqliteError> {
    tx.prepare_cached(APPEND_CHANGE_SQL)?.execute((
        seq.value(),
        change.item.as_str(),
        change.at.as_str(),
        change.author.as_str(),
        change.field.as_str(),
        change.old_value.as_deref(),
        change.old_written_seq.map(Snapshot::value),
        change.patch.as_deref(),
        change.whole,
        change.text_hash.as_ref().map(<[u8; 8]>::as_slice),
        change.to_list.as_deref(),
    ))?;
    Ok(())
}
