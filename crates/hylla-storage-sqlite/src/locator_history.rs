//! Placement windows belong to exact node generations, not mutable file rows.

use crate::SqliteError;
use hylla_model::{Node, Snapshot, Validate};
use hylla_storage::RetainedNodeObservation;
use rusqlite::{Connection, OptionalExtension};

pub(crate) fn same_content(a: &Node, b: &Node) -> bool {
    let located = match (&a.core.locator, &b.core.locator) {
        (Some(a), Some(b)) => a.region_hash == b.region_hash,
        (None, None) => true,
        _ => false,
    };
    located
        && a.core.id == b.core.id
        && a.core.scope == b.core.scope
        && a.core.kind == b.core.kind
        && a.core.name == b.core.name
        && a.core.content == b.core.content
        && a.core.external_calls == b.core.external_calls
        && a.core.split_label == b.core.split_label
        && a.core.structural_only == b.core.structural_only
}

pub(crate) fn record(
    tx: &Connection,
    scope: (&str, &str, &str),
    observation: &RetainedNodeObservation,
    at: Snapshot,
) -> Result<(), SqliteError> {
    let (kind, artifact, branch) = scope;
    let node = &observation.node;
    node.validate().map_err(hylla_model::ChangeSetError::from)?;
    let owner: Option<(String, Option<i64>)> = tx.query_row(
        "SELECT uuid, version_end FROM nodes WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND node_id=?4 AND version_start=?5",
        rusqlite::params![kind, artifact, branch, node.core.id.as_str(), node.version.version_start.value()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    if owner != Some((observation.expected_uuid.clone(), None)) || at <= node.version.version_start
    {
        return Err(SqliteError::CorruptRow(
            "retained locator owner is missing or changed".into(),
        ));
    }
    let current = crate::reads::node_in_transaction(tx, &node.core.scope, &node.core.id)?;
    if !same_content(&current, node) {
        return Err(SqliteError::CorruptRow(
            "retained locator observation changes content".into(),
        ));
    }
    let serialized = node
        .core
        .locator
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    if current.core.locator == node.core.locator {
        return Ok(());
    }
    tx.execute(
        "UPDATE node_locators SET version_end=?6 WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND node_id=?4 AND generation_start=?5 AND version_end IS NULL",
        rusqlite::params![kind, artifact, branch, node.core.id.as_str(), node.version.version_start.value(), at.value()],
    )?;
    tx.execute(
        "INSERT INTO node_locators(scope_kind, artifact_id, branch, node_id, generation_start, generation_uuid, version_start, locator_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        rusqlite::params![kind, artifact, branch, node.core.id.as_str(), node.version.version_start.value(), observation.expected_uuid, at.value(), serialized],
    )?;
    Ok(())
}

pub(crate) fn selected(
    tx: &Connection,
    scope: (&str, &str, &str),
    id: &str,
    start: i64,
    at: Option<i64>,
    fallback: Option<String>,
) -> Result<Option<String>, SqliteError> {
    let (kind, artifact, branch) = scope;
    let mut statement = tx.prepare_cached(
        "SELECT placement.locator_json, placement.generation_uuid=nodes.uuid FROM node_locators placement JOIN nodes ON nodes.scope_kind=placement.scope_kind AND nodes.artifact_id=placement.artifact_id AND nodes.branch=placement.branch AND nodes.node_id=placement.node_id AND nodes.version_start=placement.generation_start WHERE placement.scope_kind=?1 AND placement.artifact_id=?2 AND placement.branch=?3 AND placement.node_id=?4 AND placement.generation_start=?5 AND ((?6 IS NULL AND placement.version_end IS NULL) OR (?6 IS NOT NULL AND placement.version_start<=?6 AND (placement.version_end IS NULL OR placement.version_end>?6)))",
    )?;
    let mut rows = statement.query(rusqlite::params![kind, artifact, branch, id, start, at])?;
    let found = match rows.next()? {
        Some(row) => {
            if !row.get::<_, bool>(1)? {
                return Err(SqliteError::CorruptRow(
                    "locator generation UUID differs from owner".into(),
                ));
            }
            let value: Option<String> = row.get(0)?;
            if rows.next()?.is_some() {
                return Err(SqliteError::CorruptRow("ambiguous locator window".into()));
            }
            Some(value)
        }
        None => None,
    };
    if let Some(found) = found {
        return Ok(found);
    }
    let _ = fallback;
    Err(SqliteError::CorruptRow(
        "missing selected locator window".into(),
    ))
}
