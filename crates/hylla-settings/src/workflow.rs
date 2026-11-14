//! The `workflow_defs` repo: declarative typed-DAG workflow envelopes.
//! `definition` is stored as JSON gated by
//! `CHECK(json_valid(definition))`; the typed API round-trips a
//! [`serde_json::Value`], and the DB `CHECK` rejects any malformed raw insert
//! loudly (acceptance (f)) — no silently-stored garbage envelope.
//!
//! This repo is intentionally `Value`-typed and stays UNAWARE of the workflow
//! DAG shape (dep direction: `hylla-settings` cannot see `hylla-workflow`). The
//! FAIL-LOUD semantic gate — static validation, `schema_version` acceptance, and
//! envelope↔body consistency — lives ONE layer up in
//! `hylla_workflow::WorkflowDefinition::{persist,load}`; this layer only
//! guarantees the bytes are well-formed JSON.

use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::db::{Row, Value};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One `workflow_defs` row.
///
/// `created_at` is set once at first insert and preserved across updates;
/// `updated_at` is refreshed on every upsert.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowDef {
    /// Primary key: stable workflow id.
    pub id: String,
    /// Human-facing name.
    pub name: String,
    /// Definition-format schema version (the DAG skeleton's own versioning).
    pub schema_version: i64,
    /// The declarative DAG definition (JSON; DB-gated `CHECK(json_valid)`).
    pub definition: Json,
    /// First-insert time (UTC), preserved across updates.
    pub created_at: OffsetDateTime,
    /// Last-write time (UTC).
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Upserts a workflow definition. On first insert `created_at = updated_at
    /// = now()`; on update `created_at` is preserved and only `updated_at`
    /// advances.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures (including
    /// the `CHECK(json_valid)` constraint — unreachable via this typed path
    /// since `definition` is a valid [`Json`]).
    pub async fn workflow_upsert(
        &self,
        id: &str,
        name: &str,
        schema_version: i64,
        definition: &Json,
    ) -> Result<(), SettingsError> {
        let def_text = serde_json::to_string(definition)?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(id.to_string()),
            Value::Text(name.to_string()),
            Value::Integer(schema_version),
            Value::Text(def_text),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_defs (id, name, schema_version, definition, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name, schema_version = excluded.schema_version,
                    definition = excluded.definition, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Inserts a workflow definition only when no row holds `id`; returns `true`
    /// when a row was written.
    ///
    /// The seeding write: an existing row — shipped or user-edited — is left
    /// byte-identical, so re-seeding can never revert a user's edit. Presence
    /// is read first, on the reader, so a seeded file takes no write lock; a
    /// failed read leaves the decision to the insert's own conflict arm.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn workflow_insert_if_absent(
        &self,
        id: &str,
        name: &str,
        schema_version: i64,
        definition: &Json,
    ) -> Result<bool, SettingsError> {
        let def_text = serde_json::to_string(definition)?;
        let now = util::now_rfc3339()?;
        let present = self
            .conn()
            .read(
                "SELECT 1 FROM workflow_defs WHERE id = ?1",
                [Value::Text(id.to_string())],
            )
            .await;
        if present.is_ok_and(|mut rows| rows.next().is_some()) {
            return Ok(false);
        }
        let params = vec![
            Value::Text(id.to_string()),
            Value::Text(name.to_string()),
            Value::Integer(schema_version),
            Value::Text(def_text),
            Value::Text(now),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "INSERT INTO workflow_defs (id, name, schema_version, definition, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT(id) DO NOTHING
                 RETURNING id",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Fetches one workflow definition by id; miss = `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn workflow_get(&self, id: &str) -> Result<Option<WorkflowDef>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT id, name, schema_version, definition, created_at, updated_at
                 FROM workflow_defs WHERE id = ?1",
                [Value::Text(id.to_string())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(row_to_workflow(&row)?)),
            None => Ok(None),
        }
    }

    /// Deletes a workflow definition; returns `true` if a row was removed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn workflow_delete(&self, id: &str) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(id.to_string())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM workflow_defs WHERE id = ?1 RETURNING id",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists workflow definitions ordered by id, drained, or truncated and
    /// reported.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn workflow_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<WorkflowDef>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT id, name, schema_version, definition, created_at, updated_at \
             FROM workflow_defs ORDER BY id",
            limit,
            row_to_workflow,
        )
        .await
    }
}

/// Reconstructs a [`WorkflowDef`] from a full-column row.
fn row_to_workflow(row: &Row) -> Result<WorkflowDef, SettingsError> {
    let id: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let schema_version: i64 = row.get(2).seal()?;
    let definition: String = row.get(3).seal()?;
    let created_at: String = row.get(4).seal()?;
    let updated_at: String = row.get(5).seal()?;
    Ok(WorkflowDef {
        id,
        name,
        schema_version,
        definition: serde_json::from_str(&definition)?,
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn upsert_get_roundtrip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let def = json!({ "nodes": [{ "kind": "agent", "id": "a" }] });
        db.workflow_upsert("wf1", "First", 1, &def)
            .await
            .expect("upsert");
        let got = db.workflow_get("wf1").await.expect("get").expect("some");
        assert_eq!(got.name, "First");
        assert_eq!(got.schema_version, 1);
        assert_eq!(got.definition, def);
    }

    /// A seeding insert writes an absent row once and never overwrites a row
    /// that already exists, whatever its bytes.
    #[tokio::test]
    async fn insert_if_absent_never_overwrites() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.workflow_insert_if_absent("wf", "shipped", 1, &json!({ "v": 1 }))
                .await
                .expect("first insert")
        );
        db.workflow_upsert("wf", "edited", 1, &json!({ "v": 2 }))
            .await
            .expect("user edit");
        assert!(
            !db.workflow_insert_if_absent("wf", "shipped", 1, &json!({ "v": 1 }))
                .await
                .expect("re-seed")
        );
        let got = db.workflow_get("wf").await.expect("get").expect("some");
        assert_eq!(got.name, "edited");
        assert_eq!(got.definition, json!({ "v": 2 }));
    }

    /// `created_at` survives an update; `updated_at` advances.
    #[tokio::test]
    async fn update_preserves_created_at() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.workflow_upsert("wf", "n", 1, &json!({}))
            .await
            .expect("insert");
        let first = db.workflow_get("wf").await.expect("g").expect("s");
        db.workflow_upsert("wf", "n2", 2, &json!({ "x": 1 }))
            .await
            .expect("update");
        let second = db.workflow_get("wf").await.expect("g").expect("s");
        assert_eq!(second.created_at, first.created_at);
        assert_eq!(second.name, "n2");
        assert_eq!(second.schema_version, 2);
    }

    /// Acceptance (f): the DB `CHECK(json_valid(definition))` rejects a raw
    /// malformed-JSON insert loudly (the typed path cannot produce one).
    #[tokio::test]
    async fn invalid_json_definition_rejected_by_check() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .conn()
            .execute(
                "INSERT INTO workflow_defs (id, name, schema_version, definition, created_at, updated_at)
                 VALUES ('bad', 'n', 1, '{not valid', 'now', 'now')",
                (),
            )
            .await;
        assert!(err.is_err(), "CHECK(json_valid) must reject malformed JSON");
    }

    #[tokio::test]
    async fn list_drain_and_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..3 {
            db.workflow_upsert(&format!("wf{i}"), "n", 1, &json!({}))
                .await
                .expect("upsert");
        }
        let all = db.workflow_list(None).await.expect("all");
        assert_eq!(all.items.len(), 3);
        assert!(!all.truncated);
        let capped = db.workflow_list(Some(1)).await.expect("capped");
        assert_eq!(capped.items.len(), 1);
        assert!(capped.truncated);
    }
}
