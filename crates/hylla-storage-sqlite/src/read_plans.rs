//! Opt-in synthetic plan evidence; no callback runs while an adapter lock is held.

use super::*;
use hylla_model::SearchQuery;
use std::cell::RefCell;

thread_local! {
    // One synchronous stream construction, not a trace of operations or payloads.
    static CAPTURE: RefCell<Option<Vec<KeysetRead>>> = const { RefCell::new(None) };
}

pub(super) fn observe(read: &KeysetRead) {
    CAPTURE.with(|slot| {
        if let Some(reads) = slot.borrow_mut().as_mut() {
            assert!(
                reads.is_empty(),
                "plan capture permits exactly one stream constructor"
            );
            reads.push(read.clone());
        }
    });
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        CAPTURE.with(|slot| {
            slot.replace(None);
        });
    }
}

fn capture(make: impl FnOnce()) -> KeysetRead {
    CAPTURE.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "nested plan capture is not supported"
        );
        slot.replace(Some(Vec::with_capacity(1)));
    });
    let _reset = Reset;
    make();
    CAPTURE.with(|slot| {
        let mut reads = slot.borrow_mut().take().expect("active capture");
        assert_eq!(
            reads.len(),
            1,
            "expected one nonempty production stream constructor"
        );
        reads.pop().expect("captured read")
    })
}

/// Complete statements and typed binds, produced by the real builders.
/// This finite slice is not a claim to cover the adapter's entire query domain.
pub struct ReadPlan {
    pub family: String,
    pub sql: String,
    pub binds: Vec<Value>,
    keys: Vec<&'static str>,
    resume: Option<KeysetRead>,
}

impl ReadPlan {
    fn direct(family: &str, statement: (String, Vec<Value>)) -> Self {
        Self {
            family: family.into(),
            sql: statement.0,
            binds: statement.1,
            keys: Vec::new(),
            resume: None,
        }
    }

    fn chunk(family: &str, read: KeysetRead) -> Result<Self, SqliteError> {
        let statement = read.chunk_sql(None, 256)?;
        Ok(Self {
            family: family.into(),
            sql: statement.0,
            binds: statement.1,
            keys: read.keys.clone(),
            resume: Some(read),
        })
    }

    /// Runs outside adapter operations, on an owned synthetic connection only.
    /// Returns every EQP column and actual execution counters, not estimated work.
    pub fn measure(&self, conn: &rusqlite::Connection) -> Result<serde_json::Value, SqliteError> {
        let mut explain = conn.prepare(&format!("EXPLAIN QUERY PLAN {}", self.sql))?;
        let eqp = explain
            .query_map(rusqlite::params_from_iter(&self.binds), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut statement = conn.prepare(&self.sql)?;
        assert!(
            statement.readonly(),
            "plan collector refuses a mutating statement"
        );
        let mut count = 0_u64;
        {
            let mut rows = statement.query(rusqlite::params_from_iter(&self.binds))?;
            while rows.next()?.is_some() {
                count += 1;
            }
        }
        let indexes: std::collections::BTreeSet<_> = eqp
            .iter()
            .flat_map(|(_, _, _, detail)| detail.split(|c: char| !c.is_alphanumeric() && c != '_'))
            .filter(|word| word.starts_with("idx_"))
            .collect();
        let binds: Vec<_> = self
            .binds
            .iter()
            .map(|value| match value {
                Value::Null => serde_json::json!({"type":"null"}),
                Value::Integer(v) => serde_json::json!({"type":"integer","value":v}),
                Value::Real(v) => serde_json::json!({"type":"real","value":v}),
                Value::Text(v) => serde_json::json!({"type":"text","value":v}),
                Value::Blob(v) => serde_json::json!({"type":"blob","value":v}),
            })
            .collect();
        Ok(
            serde_json::json!({"family":self.family,"sql":self.sql,"binds":binds,
            "eqp_columns":["id","parent","notused","detail"],"eqp":eqp,
            "selected_secondary_indexes":indexes,"returned_rows":count,
            "vm_steps":statement.get_status(rusqlite::StatementStatus::VmStep),
            "fullscan_steps":statement.get_status(rusqlite::StatementStatus::FullscanStep),
            "sorts":statement.get_status(rusqlite::StatementStatus::Sort),
            "automatic_index_rows":statement.get_status(rusqlite::StatementStatus::AutoIndex)}),
        )
    }

    /// Uses the actual last key of the first chunk, never a made-up continuation.
    pub fn resumed(&self, conn: &rusqlite::Connection) -> Result<Self, SqliteError> {
        let read = self.resume.as_ref().expect("only chunked reads resume");
        let mut statement = conn.prepare(&self.sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(&self.binds))?;
        let mut key = None;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            key = Some(chunk_row_key(row, &self.keys, self.keys.len())?);
        }
        assert_eq!(
            count, 256,
            "{} needs at least a full chunk in the base fixture",
            self.family
        );
        Ok(Self::direct(
            &format!("{}.resumed", self.family),
            read.chunk_sql(Some(&key.expect("nonempty chunk")), 256)?,
        ))
    }
}

/// Captures the production stream constructor, including projection-ready branches.
/// It does not poll the stream, issue SQL, or retain a global query log.
pub fn delivery_plans(
    store: &SqliteStorage,
    scope: &Scope,
    at: Snapshot,
    ids: &[NodeId],
    recipients: &[String],
) -> Result<Vec<ReadPlan>, SqliteError> {
    Ok(vec![
        ReadPlan::chunk(
            "addressed",
            capture(|| {
                drop(store.work_addressed_ids(scope.clone(), at, recipients.to_vec()));
            }),
        )?,
        ReadPlan::chunk(
            "receipts",
            capture(|| {
                drop(store.work_receipt_edges_at(scope, ids, recipients, at));
            }),
        )?,
        ReadPlan::chunk(
            "compact-validation",
            capture(|| {
                drop(store.work_validation_nodes_at(scope, ids, at));
            }),
        )?,
        ReadPlan::chunk(
            "pending",
            capture(|| {
                drop(store.work_pending_request_ids(scope.clone(), at));
            }),
        )?,
    ])
}

pub fn fixed_plans(
    scope: &Scope,
    at: Snapshot,
    hot: &NodeId,
    ordinary: &NodeId,
) -> Result<Vec<ReadPlan>, SqliteError> {
    let mut plans = Vec::new();
    for (family, driver, value) in [
        ("facts.hot", CardFactsDriver::OneId, hot.to_string()),
        (
            "facts.ordinary",
            CardFactsDriver::OneId,
            ordinary.to_string(),
        ),
        (
            "facts.backlog",
            CardFactsDriver::OneColumn,
            "backlog".into(),
        ),
        ("facts.ready", CardFactsDriver::OneColumn, "ready".into()),
    ] {
        let (sql, mut binds) =
            SqliteStorage::work_card_facts_query_with_metadata(scope, at, true, driver);
        binds.push(Value::Text(value));
        plans.push(ReadPlan::direct(family, (sql, binds)));
    }
    let (kind, artifact, branch) = scope_columns(scope);
    let binds = vec![
        Value::Text(kind.into()),
        Value::Text(artifact.into()),
        Value::Text(branch.into()),
    ];
    for (family, sql) in ["highwater.nodes", "highwater.edges"]
        .into_iter()
        .zip(HIGH_WATER_SQL)
    {
        plans.push(ReadPlan::direct(family, (sql.into(), binds.clone())));
    }
    let mut cas = binds;
    cas.push(Value::Text(hot.to_string()));
    plans.push(ReadPlan::direct(
        "cas.open-row",
        (crate::apply::OPEN_CAS_ROW_SQL.into(), cas),
    ));
    plans.push(ReadPlan::chunk(
        "nodes.first",
        node_keyset_read(
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
            NODE_COLUMNS,
        ),
    )?);
    plans.push(ReadPlan::chunk(
        "incoming.first",
        edge_keyset_read(&EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(hot.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..Default::default()
        }),
    )?);
    for (suffix, predicate) in [
        ("opened", SnapshotPredicate::After(Snapshot::new(0))),
        ("closed", SnapshotPredicate::ClosedAfter(Snapshot::new(0))),
    ] {
        plans.push(ReadPlan::chunk(
            &format!("delta.nodes.{suffix}"),
            node_keyset_read(
                &NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(predicate),
                    ..Default::default()
                },
                NODE_COLUMNS,
            ),
        )?);
        plans.push(ReadPlan::chunk(
            &format!("delta.edges.{suffix}"),
            edge_keyset_read(&EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(predicate),
                ..Default::default()
            }),
        )?);
    }
    for (family, token) in [
        ("fts.common", "body"),
        ("fts.missing", "hyllanonexistentplanwordzz"),
    ] {
        plans.push(ReadPlan::direct(
            family,
            crate::search::plan_statement(&SearchQuery {
                query: token.into(),
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            }),
        ));
    }
    Ok(plans)
}
