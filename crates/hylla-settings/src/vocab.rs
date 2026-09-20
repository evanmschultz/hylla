//! The workflow event VOCABULARY repo: `workflow_board_columns` and
//! `workflow_event_names`, the open registries of kanban columns and event
//! names a user declares.
//!
//! Storage half only, like [`event_log`]: names, scopes and column references
//! are opaque strings here, because `hylla-settings` cannot see
//! `hylla-workflow`, which owns their typed meaning and refuses an undeclared
//! name. What this layer guarantees is referential: an event can only name a
//! column that is declared (foreign key), and a column still named by an event
//! cannot be retired.
//!
//! [`event_log`]: crate::event_log

use libsql::{Row, Value};

use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One declared kanban column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardColumnDecl {
    /// Primary key: the column name as the board renders it.
    pub name: String,
    /// Display order, ascending.
    pub position: i64,
    /// Row identity, minted by the store.
    pub uuid: String,
}

/// One declared workflow event name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventNameDecl {
    /// Primary key: the event's wire name.
    pub name: String,
    /// The event's coarse scope (typed one layer up).
    pub scope: String,
    /// The column a step moves to when this event targets it; `None` moves
    /// nothing.
    pub board_column: Option<String>,
    /// Row identity, minted by the store.
    pub uuid: String,
}

impl SettingsDb {
    /// Declares (or re-positions) a kanban column.
    ///
    /// # Errors
    /// Driver failures, including the `CHECK` refusing an empty name.
    pub async fn vocab_column_declare(
        &self,
        name: &str,
        position: i64,
    ) -> Result<(), SettingsError> {
        let params = vec![Value::Text(name.to_string()), Value::Integer(position)];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_board_columns (name, position) VALUES (?1, ?2)
                     ON CONFLICT(name) DO UPDATE SET position = excluded.position",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Declares (or redeclares) an event name. Redeclaring keeps the row's
    /// uuid and replaces scope and column: the declaration, not the first
    /// write, is what the engine honours.
    ///
    /// # Errors
    /// Driver failures, including the foreign key refusing a `board_column`
    /// that is not declared and the `CHECK`s refusing an empty name or scope.
    pub async fn vocab_event_declare(
        &self,
        name: &str,
        scope: &str,
        board_column: Option<&str>,
    ) -> Result<(), SettingsError> {
        let params = vec![
            Value::Text(name.to_string()),
            Value::Text(scope.to_string()),
            board_column.map_or(Value::Null, |c| Value::Text(c.to_string())),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_event_names (name, scope, board_column)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(name) DO UPDATE SET
                        scope = excluded.scope, board_column = excluded.board_column",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Retires an event name; returns `true` if a row was removed. Past log
    /// rows naming it then fail replay loudly one layer up.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn vocab_event_retire(&self, name: &str) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(name.to_string())];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM workflow_event_names WHERE name = ?1",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Fetches one declared event; miss = `Ok(None)`, which the caller turns
    /// into a loud refusal naming the undeclared name.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn vocab_event_get(
        &self,
        name: &str,
    ) -> Result<Option<EventNameDecl>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT name, scope, board_column, uuid FROM workflow_event_names WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(Some(row_to_event_decl(&row)?)),
            None => Ok(None),
        }
    }

    /// Lists declared events ordered by name (drain / reported truncation per
    /// SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn vocab_event_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<EventNameDecl>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT name, scope, board_column, uuid FROM workflow_event_names ORDER BY name",
            limit,
            row_to_event_decl,
        )
        .await
    }

    /// Lists declared columns in display order (drain / reported truncation
    /// per SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn vocab_column_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<BoardColumnDecl>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT name, position, uuid FROM workflow_board_columns ORDER BY position, name",
            limit,
            row_to_column_decl,
        )
        .await
    }
}

fn row_to_event_decl(row: &Row) -> Result<EventNameDecl, SettingsError> {
    Ok(EventNameDecl {
        name: row.get(0).seal()?,
        scope: row.get(1).seal()?,
        board_column: row.get::<Option<String>>(2).seal()?,
        uuid: row.get(3).seal()?,
    })
}

fn row_to_column_decl(row: &Row) -> Result<BoardColumnDecl, SettingsError> {
    Ok(BoardColumnDecl {
        name: row.get(0).seal()?,
        position: row.get(1).seal()?,
        uuid: row.get(2).seal()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The migration seeds the shipped default vocabulary, every row with a
    /// distinct v4-shaped uuid.
    #[tokio::test]
    async fn seeded_vocabulary_carries_defaults_and_uuids() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let events = db.vocab_event_list(None).await.expect("events").items;
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        assert_eq!(events.len(), 21);
        assert_eq!(columns.len(), 8);
        let waiting = db
            .vocab_event_get("human_gate_waiting")
            .await
            .expect("get")
            .expect("seeded");
        assert_eq!(waiting.scope, "gate");
        assert_eq!(waiting.board_column.as_deref(), Some("waiting_on_human"));
        let mut uuids: Vec<&str> = events
            .iter()
            .map(|e| e.uuid.as_str())
            .chain(columns.iter().map(|c| c.uuid.as_str()))
            .collect();
        for u in &uuids {
            assert_eq!(u.len(), 36, "{u}");
            assert_eq!(&u[14..15], "4", "{u}");
            assert!(matches!(&u[19..20], "8" | "9" | "a" | "b"), "{u}");
        }
        uuids.sort_unstable();
        uuids.dedup();
        assert_eq!(uuids.len(), 29);
    }

    /// An event naming an undeclared column is refused by the store, and a
    /// column an event still names cannot be retired.
    #[tokio::test]
    async fn event_column_reference_is_enforced() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .vocab_event_declare("question_asked", "gate", Some("Needs Evan"))
            .await
            .expect_err("undeclared column must be refused");
        assert!(matches!(err, SettingsError::Backend(_)), "{err:?}");

        db.vocab_column_declare("Needs Evan", 8)
            .await
            .expect("column");
        db.vocab_event_declare("question_asked", "gate", Some("Needs Evan"))
            .await
            .expect("declare");
        let got = db
            .vocab_event_get("question_asked")
            .await
            .expect("get")
            .expect("declared");
        assert_eq!(got.board_column.as_deref(), Some("Needs Evan"));

        let refused = db
            .conn()
            .execute(
                "DELETE FROM workflow_board_columns WHERE name = ?1",
                [Value::Text("Needs Evan".into())],
            )
            .await;
        assert!(refused.is_err(), "a referenced column must not be retired");

        assert!(
            db.vocab_event_retire("question_asked")
                .await
                .expect("retire")
        );
        assert!(
            db.vocab_event_get("question_asked")
                .await
                .expect("get")
                .is_none()
        );
    }
}
