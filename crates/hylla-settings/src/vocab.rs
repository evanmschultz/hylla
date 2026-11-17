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

use crate::db::{Row, Value};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One declared kanban column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardColumnDecl {
    /// Primary key: the id cards and events store.
    pub name: String,
    /// The words a board shows for the column; `None` shows the name.
    pub label: Option<String>,
    /// Display order, ascending.
    pub position: i64,
    /// Whether a board card entering this column asks the developer: a phone
    /// push and a question he can answer, as a question to him gets.
    pub needs_human: bool,
    /// Whether the board hides the column until the person shows it again.
    pub hidden: bool,
    /// Whether the column's cards are the person's alone: no agent reads them,
    /// and nothing in it reaches anyone until the person sends it.
    pub private: bool,
    /// One of the board's declared colours; `None` for none.
    pub colour: Option<String>,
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

    /// Declares whether a board card entering column `name` asks the developer.
    /// Returns `false`, writing nothing, when no such column is declared.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn vocab_column_set_needs_human(
        &self,
        name: &str,
        needs_human: bool,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(name.to_string()),
            Value::Integer(i64::from(needs_human)),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE workflow_board_columns SET needs_human = ?2 WHERE name = ?1
                     RETURNING name",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Declares the words a board shows for column `name`; `None` clears them,
    /// so the board shows the name. Returns `false`, writing nothing, when no
    /// such column is declared.
    ///
    /// # Errors
    /// Driver failures, including the `CHECK` refusing a blank label.
    pub async fn vocab_column_set_label(
        &self,
        name: &str,
        label: Option<&str>,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(name.to_string()),
            label.map_or(Value::Null, |l| Value::Text(l.to_string())),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE workflow_board_columns SET label = ?2 WHERE name = ?1
                     RETURNING name",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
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
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM workflow_event_names WHERE name = ?1 RETURNING name",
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
            .read(
                "SELECT name, scope, board_column, uuid FROM workflow_event_names WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(row_to_event_decl(&row)?)),
            None => Ok(None),
        }
    }

    /// Lists declared events ordered by name. Drains by default; an explicit
    /// limit truncates and reports it (no silent caps).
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

    /// Lists declared columns in display order. Drains by default; an explicit
    /// limit truncates and reports it (no silent caps).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn vocab_column_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<BoardColumnDecl>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT name, position, needs_human, uuid, label, hidden, private, colour \
             FROM workflow_board_columns ORDER BY position, name",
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

pub(crate) fn row_to_column_decl(row: &Row) -> Result<BoardColumnDecl, SettingsError> {
    let flag = |index: usize| -> Result<bool, SettingsError> {
        let raw: i64 = row.get(index).seal()?;
        Ok(raw != 0)
    };
    Ok(BoardColumnDecl {
        name: row.get(0).seal()?,
        label: row.get::<Option<String>>(4).seal()?,
        position: row.get(1).seal()?,
        needs_human: flag(2)?,
        hidden: flag(5)?,
        private: flag(6)?,
        colour: row.get::<Option<String>>(7).seal()?,
        uuid: row.get(3).seal()?,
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
        assert_eq!(columns.len(), 9);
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
        assert_eq!(uuids.len(), 30);
    }

    /// Only the shipped "needs you" column asks the developer; the choice is the
    /// user's to change, survives a redeclare, and a new column asks nobody.
    #[tokio::test]
    async fn needs_human_is_seeded_on_waiting_on_human_only_and_editable() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let asking = |cols: &[BoardColumnDecl]| {
            cols.iter()
                .filter(|c| c.needs_human)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        let columns = db.vocab_column_list(None).await.expect("list").items;
        assert_eq!(asking(&columns), ["waiting_on_human"]);

        db.vocab_column_declare("Needs Evan", 9)
            .await
            .expect("declare");
        assert!(
            db.vocab_column_set_needs_human("Needs Evan", true)
                .await
                .expect("set")
        );
        assert!(
            db.vocab_column_set_needs_human("waiting_on_human", false)
                .await
                .expect("set")
        );
        db.vocab_column_declare("Needs Evan", 10)
            .await
            .expect("re-position");
        let columns = db.vocab_column_list(None).await.expect("list").items;
        assert_eq!(asking(&columns), ["Needs Evan"], "a redeclare keeps it");
        assert!(
            !db.vocab_column_set_needs_human("no-such-column", true)
                .await
                .expect("set"),
            "an undeclared column is reported, never created"
        );
    }

    /// A file from before the step gains the column with the shipped seed; a
    /// replay over a file that has it keeps the user's choice.
    #[tokio::test]
    async fn the_needs_human_step_seeds_an_old_file_and_keeps_a_choice_on_replay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.conn()
            .execute_batch(
                "ALTER TABLE workflow_board_columns DROP COLUMN needs_human; \
                 PRAGMA user_version = 42;",
            )
            .await
            .expect("an old file");
        drop(db);
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("upgrade");
        let seeded: Vec<String> = db
            .vocab_column_list(None)
            .await
            .expect("list")
            .items
            .into_iter()
            .filter(|c| c.needs_human)
            .map(|c| c.name)
            .collect();
        assert_eq!(seeded, ["waiting_on_human"]);

        db.vocab_column_set_needs_human("waiting_on_human", false)
            .await
            .expect("off");
        db.conn()
            .execute_batch("PRAGMA user_version = 42;")
            .await
            .expect("rewind");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("replay");
        assert!(
            db.vocab_column_list(None)
                .await
                .expect("list")
                .items
                .iter()
                .all(|c| !c.needs_human),
            "a replay must not turn the user's choice back on"
        );
    }

    /// Every shipped column carries plain words; a column the user declares
    /// carries none until they give it some, and a blank label is refused.
    #[tokio::test]
    async fn labels_are_seeded_on_the_shipped_columns_and_editable() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let labels = |cols: Vec<BoardColumnDecl>| {
            cols.into_iter()
                .map(|c| (c.name, c.label))
                .collect::<Vec<_>>()
        };
        let seeded = labels(db.vocab_column_list(None).await.expect("list").items);
        let expected = [
            ("backlog", "Backlog"),
            ("ready", "Ready"),
            ("running", "Running"),
            ("blocked", "Blocked"),
            ("waiting_on_human", "Waiting on you"),
            ("failed", "Failed"),
            ("skipped", "Skipped"),
            ("done", "Done"),
            ("drafts", "Drafts"),
        ]
        .map(|(n, l)| (n.to_owned(), Some(l.to_owned())));
        assert_eq!(seeded, expected);

        db.vocab_column_declare("Needs Evan", 9)
            .await
            .expect("declare");
        let own = |cols: Vec<BoardColumnDecl>| {
            cols.into_iter()
                .find(|c| c.name == "Needs Evan")
                .expect("declared")
                .label
        };
        assert_eq!(
            own(db.vocab_column_list(None).await.expect("list").items),
            None
        );
        assert!(
            db.vocab_column_set_label("Needs Evan", Some("For Evan"))
                .await
                .expect("set")
        );
        db.vocab_column_declare("Needs Evan", 10)
            .await
            .expect("re-position");
        assert_eq!(
            own(db.vocab_column_list(None).await.expect("list").items).as_deref(),
            Some("For Evan"),
            "a redeclare keeps it"
        );
        assert!(
            db.vocab_column_set_label("Needs Evan", Some("  "))
                .await
                .is_err(),
            "a blank label is refused"
        );
        assert!(
            db.vocab_column_set_label("Needs Evan", None)
                .await
                .expect("clear")
        );
        assert_eq!(
            own(db.vocab_column_list(None).await.expect("list").items),
            None
        );
        assert!(
            !db.vocab_column_set_label("no-such-column", Some("X"))
                .await
                .expect("set"),
            "an undeclared column is reported, never created"
        );
    }

    /// A file from before the step gains the column with the shipped labels,
    /// and a column the user declared gains none; a replay over a file that has
    /// the column keeps a label the user reworded or cleared.
    #[tokio::test]
    async fn the_label_step_seeds_an_old_file_and_keeps_a_choice_on_replay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.vocab_column_declare("Needs Evan", 9)
            .await
            .expect("declare");
        db.conn()
            .execute_batch(
                "ALTER TABLE workflow_board_columns DROP COLUMN label; \
                 PRAGMA user_version = 45;",
            )
            .await
            .expect("an old file");
        drop(db);
        let label_of = |cols: &[BoardColumnDecl], name: &str| {
            cols.iter()
                .find(|c| c.name == name)
                .expect("declared")
                .label
                .clone()
        };
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("upgrade");
        let cols = db.vocab_column_list(None).await.expect("list").items;
        assert_eq!(
            label_of(&cols, "waiting_on_human").as_deref(),
            Some("Waiting on you")
        );
        assert_eq!(label_of(&cols, "Needs Evan"), None);

        db.vocab_column_set_label("waiting_on_human", Some("Needs me"))
            .await
            .expect("reword");
        db.vocab_column_set_label("done", None)
            .await
            .expect("clear");
        db.conn()
            .execute_batch("PRAGMA user_version = 45;")
            .await
            .expect("rewind");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("replay");
        let cols = db.vocab_column_list(None).await.expect("list").items;
        assert_eq!(
            label_of(&cols, "waiting_on_human").as_deref(),
            Some("Needs me")
        );
        assert_eq!(
            label_of(&cols, "done"),
            None,
            "a replay must not put back a label the user cleared"
        );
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
