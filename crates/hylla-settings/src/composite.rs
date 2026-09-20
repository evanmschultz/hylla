//! The `workflow_composites` repo: user-stored composite node definitions,
//! keyed by an OPAQUE user name.
//!
//! A composite is a node kind assembled from the five workflow primitives. The
//! ones Hylla ships are packaging assets; without a store there is nowhere for a
//! user's OWN composite to live, so adding one needs a recompile — which
//! HYLLA.md §1 forbids. This table is that home, and it is what lets the
//! resolvable library be `shipped ∪ stored` with STORED WINNING ON NAME: a user
//! overrides a shipped composite by storing one under the same name, which turns
//! the shipped set from a compiled constant into an overridable DEFAULT.
//!
//! Deliberately NOT `workflow_defs`: that table's key is a workflow `id` and its
//! columns are a workflow ENVELOPE, so filing composites there would collide a
//! composite name with a workflow id and force a name into a slot that does not
//! mean the same thing.
//!
//! Like [`workflow`], this repo is `Value`-typed and stays UNAWARE of the DAG
//! shape (dep direction: `hylla-settings` cannot see `hylla-workflow`).
//! `body` is JSON gated by `CHECK(json_valid(body))`, so a malformed raw insert
//! is refused loudly; the semantic gate — that the body expands to primitives —
//! lives one layer up.
//!
//! [`workflow`]: crate::workflow

use libsql::{Row, Value};
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One `workflow_composites` row.
///
/// `created_at` is set once at first insert and preserved across updates;
/// `updated_at` is refreshed on every upsert.
#[derive(Debug, Clone, PartialEq)]
pub struct CompositeRow {
    /// Primary key: the OPAQUE user-declared composite name. Hylla enumerates
    /// no vocabulary here — see [`crate::SCHEMA_VERSION`]'s v17 step.
    pub name: String,
    /// The composite's declarative body (JSON; DB-gated `CHECK(json_valid)`).
    pub body: Json,
    /// First-insert time (UTC), preserved across updates.
    pub created_at: OffsetDateTime,
    /// Last-write time (UTC).
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Upserts a composite under `name`. On first insert `created_at =
    /// updated_at = now()`; on update `created_at` is preserved and only
    /// `updated_at` advances.
    ///
    /// Upsert rather than insert-only BY DESIGN: re-storing a name is how a user
    /// revises their own composite, and how the stored side keeps winning over a
    /// shipped default of the same name.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures (including
    /// the `CHECK(json_valid)` constraint — unreachable via this typed path
    /// since `body` is a valid [`Json`]).
    pub async fn composite_upsert(&self, name: &str, body: &Json) -> Result<(), SettingsError> {
        let body_text = serde_json::to_string(body)?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(name.to_string()),
            Value::Text(body_text),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_composites (name, body, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?3)
                     ON CONFLICT(name) DO UPDATE SET
                        body = excluded.body, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Fetches one composite by name; miss = `Ok(None)`.
    ///
    /// A miss is NOT an error: the resolver's next move on a miss is to fall
    /// back to the shipped set, which is the precedence this store exists to
    /// express.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn composite_get(&self, name: &str) -> Result<Option<CompositeRow>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT name, body, created_at, updated_at
                 FROM workflow_composites WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(Some(row_to_composite(&row)?)),
            None => Ok(None),
        }
    }

    /// Deletes a composite; returns `true` if a row was removed.
    ///
    /// Removing a stored composite that shadowed a shipped name un-shadows it —
    /// the shipped default becomes resolvable again rather than the name
    /// becoming unresolvable.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn composite_delete(&self, name: &str) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(name.to_string())];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM workflow_composites WHERE name = ?1",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists stored composites ordered by name (drain / reported-truncation per
    /// SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn composite_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<CompositeRow>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT name, body, created_at, updated_at \
             FROM workflow_composites ORDER BY name",
            limit,
            row_to_composite,
        )
        .await
    }
}

/// Reconstructs a [`CompositeRow`] from a full-column row.
fn row_to_composite(row: &Row) -> Result<CompositeRow, SettingsError> {
    let name: String = row.get(0).seal()?;
    let body: String = row.get(1).seal()?;
    let created_at: String = row.get(2).seal()?;
    let updated_at: String = row.get(3).seal()?;
    Ok(CompositeRow {
        name,
        body: serde_json::from_str(&body)?,
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SCHEMA_VERSION;
    use serde_json::json;

    /// A name no compiled vocabulary would ever anticipate. Held apart from the
    /// oracle's `judge` so a `CHECK (name IN (...))` regression reddens the
    /// no-CHECK guard alone and leaves the roundtrip oracle to speak for itself.
    const UNANTICIPATED_NAME: &str = "ᚦorbjörn's tri-fold review ⚙ 2";

    async fn user_version(db: &SettingsDb) -> i64 {
        let mut rows = db
            .conn()
            .query("PRAGMA user_version", ())
            .await
            .expect("pragma");
        rows.next()
            .await
            .expect("row")
            .expect("some")
            .get(0)
            .expect("i64")
    }

    /// THE ORACLE: a body stored under a name comes back byte-identical from a
    /// db carried up by the REAL migration chain.
    ///
    /// `open_in_memory` runs `migrate` exactly as `open` does, so the table's
    /// existence is a PRECONDITION of the call succeeding — never a second
    /// claim asserted alongside the body.
    #[tokio::test]
    async fn composite_row_survives_the_real_migration_chain() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let body = json!({
            "nodes": [
                { "kind": "parallel", "id": "fan" },
                { "kind": "agent", "id": "grade" }
            ]
        });

        db.composite_upsert("judge", &body).await.expect("upsert");
        let got = db.composite_get("judge").await.expect("get").expect("some");

        assert_eq!(got.body, body, "the stored body must round-trip exactly");
        assert_eq!(got.name, "judge");
        assert_eq!(
            user_version(&db).await,
            SCHEMA_VERSION,
            "the chain must land on the version this build produces"
        );
    }

    /// GUARD: the v17 `name` column enumerates nothing and defaults to nothing,
    /// so a name Hylla never anticipated stores.
    ///
    /// STATED COVERAGE LIMIT: this observes the shipped DDL as the migrated
    /// connection reports it. It cannot see a vocabulary a CALLER imposes above
    /// this layer.
    #[tokio::test]
    async fn opaque_name_stores_and_the_column_defaults_to_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");

        db.composite_upsert(UNANTICIPATED_NAME, &json!({ "kind": "pipeline" }))
            .await
            .expect("an unanticipated name must store");
        let got = db
            .composite_get(UNANTICIPATED_NAME)
            .await
            .expect("get")
            .expect("some");
        assert_eq!(got.name, UNANTICIPATED_NAME);

        let mut rows = db
            .conn()
            .query("PRAGMA table_info(workflow_composites)", ())
            .await
            .expect("table_info");
        let mut saw_name = false;
        while let Some(row) = rows.next().await.expect("next") {
            // table_info columns: (cid, name, type, notnull, dflt_value, pk).
            let column: String = row.get(1).expect("column name");
            let default: libsql::Value = row.get_value(4).expect("dflt_value");
            assert!(
                matches!(default, libsql::Value::Null),
                "{column} carries a SQL DEFAULT, minting a value nobody declared"
            );
            saw_name |= column == "name";
        }
        assert!(saw_name, "the probe must have reached the name column");
    }

    /// GUARD: `composite_list` drains by default; a caller-supplied limit is
    /// REPORTED as truncation.
    ///
    /// STATED COVERAGE LIMIT: this observes the repo's own listing only. It says
    /// nothing about any consumer honouring the reported flag.
    #[tokio::test]
    async fn list_drains_and_reports_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..3 {
            db.composite_upsert(&format!("c{i}"), &json!({}))
                .await
                .expect("upsert");
        }

        let all = db.composite_list(None).await.expect("all");
        assert_eq!(all.items.len(), 3);
        assert!(!all.truncated, "a limit-less read never truncates");

        let capped = db.composite_list(Some(1)).await.expect("capped");
        assert_eq!(capped.items.len(), 1);
        assert!(capped.truncated, "cut rows must be reported");
    }

    /// Re-storing a name is a revision, not a new row: `created_at` survives.
    #[tokio::test]
    async fn upsert_preserves_created_at() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.composite_upsert("fusion", &json!({ "v": 1 }))
            .await
            .expect("insert");
        let first = db.composite_get("fusion").await.expect("g").expect("s");

        db.composite_upsert("fusion", &json!({ "v": 2 }))
            .await
            .expect("update");
        let second = db.composite_get("fusion").await.expect("g").expect("s");

        assert_eq!(second.created_at, first.created_at);
        assert_eq!(second.body, json!({ "v": 2 }));
    }

    /// Deleting a stored composite un-shadows the name; a miss deletes nothing.
    #[tokio::test]
    async fn delete_reports_whether_a_row_went() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.composite_upsert("judge", &json!({})).await.expect("up");

        assert!(db.composite_delete("judge").await.expect("del"));
        assert!(db.composite_get("judge").await.expect("get").is_none());
        assert!(!db.composite_delete("judge").await.expect("del again"));
    }

    /// The DB `CHECK(json_valid(body))` refuses a malformed raw insert loudly —
    /// the typed path above cannot produce one.
    #[tokio::test]
    async fn invalid_json_body_rejected_by_check() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let outcome = db
            .conn()
            .execute(
                "INSERT INTO workflow_composites (name, body, created_at, updated_at)
                 VALUES ('bad', '{not valid', 'now', 'now')",
                (),
            )
            .await;
        assert!(
            outcome.is_err(),
            "CHECK(json_valid) must reject a malformed body"
        );
    }
}
