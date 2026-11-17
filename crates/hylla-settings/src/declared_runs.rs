//! The `declared_runs` repo: each row is one run a user or a workflow
//! declares by name: its command and its folder rule.
//!
//! Storage only: this module never runs an entry. Hylla makes the id when an entry
//! is created and never changes it. A refusal writes nothing.

use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::db::{Query, Row, Transaction, TransactionBehavior, Value};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry, count_returned_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// What a user or a workflow declares for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredRun {
    /// The name the run is found by: unique, not blank, not padded.
    pub name: String,
    /// The program, then its arguments. Never split by a shell: the list is
    /// the declaration. It is not empty and the program is not blank.
    pub argv: Vec<String>,
    /// The rule for the folder the run works in, stored as written. Ticket D2
    /// interprets it.
    pub folder_rule: String,
}

/// One stored declared run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredRunRow {
    /// The id Hylla made at create. It never changes.
    pub id: String,
    /// What was declared.
    pub declaration: DeclaredRun,
    /// When the row was created (UTC).
    pub created_at: OffsetDateTime,
    /// When the row was last written (UTC).
    pub updated_at: OffsetDateTime,
}

/// The `SELECT` column list, in the order [`row_to_declared_run`] reads.
const COLUMNS: &str = "uuid, name, argv, folder_rule, created_at, updated_at";

/// Binds [`declared_params`] as `?1..?3` and the time as `?4`. The caller
/// appends `RETURNING` [`COLUMNS`].
const INSERT_SQL: &str =
    "INSERT INTO declared_runs (name, argv, folder_rule, created_at, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?4)";

/// Binds [`declared_params`] as `?1..?3`, the time as `?4` and the id as `?5`.
/// The caller appends `RETURNING` [`COLUMNS`]; no row comes back when no entry
/// has the id.
const UPDATE_SQL: &str = "UPDATE declared_runs SET
        name = ?1, argv = ?2, folder_rule = ?3, updated_at = ?4
     WHERE uuid = ?5";

impl SettingsDb {
    /// Creates an entry when `id` is `None`, and makes its id. Otherwise
    /// replaces the entry `id` names, keeping its id and `created_at`.
    ///
    /// # Errors
    /// [`SettingsError::InvalidDeclaredRunName`] for a blank or padded name;
    /// [`SettingsError::InvalidDeclaredRunArgv`] for an empty argv or a blank
    /// program; [`SettingsError::DeclaredRunNameTaken`] when another entry has
    /// the name; [`SettingsError::DeclaredRunNotFound`] when no entry has `id`;
    /// JSON, timestamp, contention or driver failures. A refusal writes nothing.
    pub async fn declared_run_upsert(
        &self,
        id: Option<&str>,
        declaration: &DeclaredRun,
    ) -> Result<DeclaredRunRow, SettingsError> {
        check_name(&declaration.name)?;
        check_argv(&declaration.argv)?;
        let now = util::now_rfc3339()?;
        let id = id.map(str::to_owned);
        let declaration = declaration.clone();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                // The folder rule is stored as written: ticket D2 interprets it.
                let holder = holder_of(&tx, &declaration.name)?;
                if holder.is_some() && holder.as_deref() != id.as_deref() {
                    return Err(SettingsError::DeclaredRunNameTaken {
                        name: declaration.name.clone(),
                    });
                }
                let mut params = declared_params(&declaration)?;
                params.push(Value::Text(now));
                let sql = match &id {
                    Some(id) => {
                        params.push(Value::Text(id.clone()));
                        UPDATE_SQL
                    }
                    None => INSERT_SQL,
                };
                // The row comes back from the write itself, inside its
                // transaction: a read after the commit could miss a row that
                // another writer deleted in between.
                let mut rows = tx
                    .query(&format!("{sql} RETURNING {COLUMNS}"), params)
                    .seal()?;
                let Some(row) = rows.next() else {
                    // Only an update returns no row: an insert always writes one.
                    return Err(SettingsError::DeclaredRunNotFound {
                        id: id.unwrap_or_default(),
                    });
                };
                let written = row_to_declared_run(&row)?;
                commit_with_lock_retry(tx)?;
                Ok(written)
            })
            .await
    }

    /// The entry with id `id`; a miss is `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn declared_run_get(
        &self,
        id: &str,
    ) -> Result<Option<DeclaredRunRow>, SettingsError> {
        self.declared_run_where("uuid", id).await
    }

    /// The entry named `name`; a miss is `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn declared_run_get_by_name(
        &self,
        name: &str,
    ) -> Result<Option<DeclaredRunRow>, SettingsError> {
        self.declared_run_where("name", name).await
    }

    /// Lists entries ordered by name, drained, or truncated and reported.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn declared_run_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<DeclaredRunRow>, SettingsError> {
        list_drained(
            self.conn(),
            &format!("SELECT {COLUMNS} FROM declared_runs ORDER BY name"),
            limit,
            row_to_declared_run,
        )
        .await
    }

    /// Deletes the entry with id `id`; `Ok(false)` when none was stored.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn declared_run_delete(&self, id: &str) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(id.to_owned())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM declared_runs WHERE uuid = ?1 RETURNING uuid",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// The entry whose `column` equals `value`.
    async fn declared_run_where(
        &self,
        column: &'static str,
        value: &str,
    ) -> Result<Option<DeclaredRunRow>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {COLUMNS} FROM declared_runs WHERE {column} = ?1"),
                [Value::Text(value.to_owned())],
            )
            .await
            .seal()?;
        rows.next().map(|row| row_to_declared_run(&row)).transpose()
    }
}

/// Refuses a name that is blank, or not identical to its trimmed form: a
/// padded name would be an entry nobody finds by the name they wrote.
fn check_name(name: &str) -> Result<(), SettingsError> {
    if name.trim().is_empty() {
        return Err(SettingsError::InvalidDeclaredRunName { reason: "blank" });
    }
    if name != name.trim() {
        return Err(SettingsError::InvalidDeclaredRunName {
            reason: "leading or trailing whitespace",
        });
    }
    Ok(())
}

/// Refuses an argv with nothing to run: no items, or a blank program. Later
/// arguments may be blank, since a program can take an empty argument.
fn check_argv(argv: &[String]) -> Result<(), SettingsError> {
    match argv.first() {
        None => Err(SettingsError::InvalidDeclaredRunArgv { reason: "empty" }),
        Some(program) if program.trim().is_empty() => Err(SettingsError::InvalidDeclaredRunArgv {
            reason: "blank program",
        }),
        Some(_) => Ok(()),
    }
}

/// The id of the entry that has `name`, read in the writer's transaction.
fn holder_of(tx: &Transaction, name: &str) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT uuid FROM declared_runs WHERE name = ?1",
            [Value::Text(name.to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(Some(row.get::<String>(0).seal()?)),
        None => Ok(None),
    }
}

/// The declared columns as `?1..?3`, in the order of [`INSERT_SQL`].
fn declared_params(d: &DeclaredRun) -> Result<Vec<Value>, SettingsError> {
    Ok(vec![
        Value::Text(d.name.clone()),
        Value::Text(serde_json::to_string(&d.argv)?),
        Value::Text(d.folder_rule.clone()),
    ])
}

/// Reconstructs a [`DeclaredRunRow`] from a [`COLUMNS`]-shaped row.
fn row_to_declared_run(row: &Row) -> Result<DeclaredRunRow, SettingsError> {
    let id: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let argv: String = row.get(2).seal()?;
    let folder_rule: String = row.get(3).seal()?;
    let created_at: String = row.get(4).seal()?;
    let updated_at: String = row.get(5).seal()?;
    Ok(DeclaredRunRow {
        declaration: DeclaredRun {
            argv: argv_items(&argv, &id)?,
            name,
            folder_rule,
        },
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
        id,
    })
}

/// Decodes the stored argv, naming only the column and the id on failure, so
/// no stored value renders into an error.
fn argv_items(raw: &str, id: &str) -> Result<Vec<String>, SettingsError> {
    let Ok(Json::Array(items)) = serde_json::from_str::<Json>(raw) else {
        return Err(SettingsError::CorruptRow(format!(
            "declared_runs.argv is not a JSON array for declared run {id:?}"
        )));
    };
    items
        .into_iter()
        .map(|item| match item {
            Json::String(s) => Ok(s),
            _ => Err(SettingsError::CorruptRow(format!(
                "declared_runs.argv holds a non-string element for declared run {id:?}"
            ))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry whose every field holds a distinct value, so a read that
    /// crossed two fields shows.
    fn every_field(name: &str) -> DeclaredRun {
        DeclaredRun {
            name: name.to_owned(),
            argv: vec![
                "cargo".to_owned(),
                "test".to_owned(),
                "-p".to_owned(),
                "hylla-settings".to_owned(),
            ],
            folder_rule: "the asked folder".to_owned(),
        }
    }

    /// Every field survives create, both reads, the list and an update; an
    /// update keeps the id and `created_at`; a delete leaves nothing to read,
    /// and a second delete is `Ok(false)`.
    #[tokio::test]
    async fn a_declared_run_with_every_field_round_trips() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declared = every_field("settings-tests");
        let created = db
            .declared_run_upsert(None, &declared)
            .await
            .expect("create");
        assert_eq!(created.declaration, declared);
        assert_eq!(created.id.len(), 36, "a uuid: {}", created.id);
        assert_eq!(
            db.declared_run_get(&created.id).await.expect("get"),
            Some(created.clone())
        );
        assert_eq!(
            db.declared_run_get_by_name("settings-tests")
                .await
                .expect("get by name"),
            Some(created.clone())
        );
        let listed = db.declared_run_list(None).await.expect("list");
        assert_eq!(listed.items, vec![created.clone()]);
        assert!(!listed.truncated);

        let mut changed = every_field("settings-tests-renamed");
        changed.argv = vec!["cargo".to_owned(), "check".to_owned()];
        changed.folder_rule = "lanes/wt-{name}".to_owned();
        let updated = db
            .declared_run_upsert(Some(&created.id), &changed)
            .await
            .expect("update");
        assert_eq!(updated.id, created.id, "an update keeps the id");
        assert_eq!(updated.created_at, created.created_at);
        assert_eq!(updated.declaration, changed);
        assert_eq!(
            db.declared_run_get(&created.id).await.expect("get"),
            Some(updated.clone())
        );
        assert_eq!(
            db.declared_run_get_by_name("settings-tests")
                .await
                .expect("get by old name"),
            None
        );

        assert!(db.declared_run_delete(&created.id).await.expect("delete"));
        assert_eq!(db.declared_run_get(&created.id).await.expect("get"), None);
        assert!(
            !db.declared_run_delete(&created.id)
                .await
                .expect("second delete"),
            "absence is Ok(false)"
        );
        assert!(
            db.declared_run_list(None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
    }

    /// A taken name, a blank or padded name and an unknown id are each refused
    /// with their own typed error, and none writes a row. An update that keeps
    /// its own name is the control for the taken-name rule.
    #[tokio::test]
    async fn a_taken_name_a_blank_name_and_an_unknown_id_are_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let first = db
            .declared_run_upsert(None, &every_field("settings-tests"))
            .await
            .expect("first");
        let other = db
            .declared_run_upsert(None, &every_field("other-tests"))
            .await
            .expect("second");

        let err = db
            .declared_run_upsert(None, &every_field("settings-tests"))
            .await
            .expect_err("a second create with a taken name must refuse");
        assert!(
            matches!(&err, SettingsError::DeclaredRunNameTaken { name } if name == "settings-tests"),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        let err = db
            .declared_run_upsert(Some(&other.id), &every_field("settings-tests"))
            .await
            .expect_err("a rename onto a taken name must refuse");
        assert!(
            matches!(&err, SettingsError::DeclaredRunNameTaken { .. }),
            "{err:?}"
        );
        db.declared_run_upsert(Some(&first.id), &every_field("settings-tests"))
            .await
            .expect("an update keeping its own name is no clash");

        for bad in ["", " ", "\t", " padded", "padded\n"] {
            let err = db
                .declared_run_upsert(None, &every_field(bad))
                .await
                .expect_err("must refuse");
            assert!(
                matches!(err, SettingsError::InvalidDeclaredRunName { .. }),
                "{bad:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
        }

        let unknown = "00000000-0000-4000-8000-000000000000";
        let err = db
            .declared_run_upsert(Some(unknown), &every_field("fresh-name"))
            .await
            .expect_err("an unknown id must refuse");
        assert!(
            matches!(&err, SettingsError::DeclaredRunNotFound { id } if id == unknown),
            "{err:?}"
        );
        assert!(!err.is_declaration_refusal(), "a miss: {err:?}");

        let listed = db.declared_run_list(None).await.expect("list");
        let names: Vec<&str> = listed
            .items
            .iter()
            .map(|row| row.declaration.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["other-tests", "settings-tests"],
            "a refusal wrote a row"
        );
    }

    /// An empty argv and a blank program are each refused as the caller's own
    /// declaration, on create and on update, and write nothing. An argv whose
    /// later arguments are blank is the control: only the program must be given.
    #[tokio::test]
    async fn an_empty_argv_is_refused_and_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (argv, reason) in [
            (Vec::new(), "empty"),
            (vec![String::new()], "blank program"),
            (vec![" ".to_owned(), "test".to_owned()], "blank program"),
        ] {
            let mut declared = every_field("settings-tests");
            declared.argv = argv.clone();
            let err = db
                .declared_run_upsert(None, &declared)
                .await
                .expect_err("must refuse");
            assert!(
                matches!(&err, SettingsError::InvalidDeclaredRunArgv { reason: got } if *got == reason),
                "{argv:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
        }
        assert!(
            db.declared_run_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        let created = db
            .declared_run_upsert(None, &every_field("settings-tests"))
            .await
            .expect("create");
        let mut emptied = every_field("settings-tests");
        emptied.argv = Vec::new();
        let err = db
            .declared_run_upsert(Some(&created.id), &emptied)
            .await
            .expect_err("an update to an empty argv must refuse");
        assert!(
            matches!(&err, SettingsError::InvalidDeclaredRunArgv { .. }),
            "{err:?}"
        );
        assert_eq!(
            db.declared_run_get(&created.id).await.expect("get"),
            Some(created),
            "a refused update wrote"
        );

        let mut control = every_field("blank-arguments");
        control.argv = vec!["echo".to_owned(), String::new()];
        let row = db
            .declared_run_upsert(None, &control)
            .await
            .expect("control: a blank argument after the program is stored");
        assert_eq!(row.declaration.argv, ["echo", ""]);
    }

    /// A limit returns the first entries by name and reports the cut; a limit
    /// that covers every entry reports none.
    #[tokio::test]
    async fn a_limited_list_is_truncated_and_says_so() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for name in ["c-run", "a-run", "b-run"] {
            db.declared_run_upsert(None, &every_field(name))
                .await
                .expect("create");
        }
        let cut = db.declared_run_list(Some(2)).await.expect("list");
        let names: Vec<&str> = cut
            .items
            .iter()
            .map(|row| row.declaration.name.as_str())
            .collect();
        assert_eq!(names, ["a-run", "b-run"]);
        assert!(cut.truncated, "a limit that cut rows must say so");

        let whole = db.declared_run_list(Some(3)).await.expect("list");
        assert_eq!(whole.items.len(), 3);
        assert!(!whole.truncated, "a limit that cut nothing must not say so");
    }

    /// An argv is stored item by item and never split: spaces, quotes,
    /// shell signs and non-ASCII text inside one item read back unchanged.
    #[tokio::test]
    async fn an_argv_is_stored_item_by_item() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut declared = every_field("odd-argv");
        declared.argv = vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "a b; \"c\" $HOME \\ é".to_owned(),
        ];
        let row = db
            .declared_run_upsert(None, &declared)
            .await
            .expect("create");
        assert_eq!(row.declaration.argv, declared.argv);
        assert_eq!(
            db.declared_run_get(&row.id)
                .await
                .expect("get")
                .map(|row| row.declaration.argv),
            Some(declared.argv)
        );
    }

    /// A stored argv with a non-string item reads as a corrupt row that names
    /// the column and the id, never the stored value.
    #[tokio::test]
    async fn a_stored_argv_with_a_non_string_item_is_a_corrupt_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO declared_runs (uuid, name, argv, folder_rule, created_at, updated_at)
                 VALUES ('bad-row', 'bad', '[\"cargo\", 1]', '',
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("the table check lets a non-string item in");
        let err = db
            .declared_run_get("bad-row")
            .await
            .expect_err("a non-string item must not read as an argv");
        assert!(
            matches!(&err, SettingsError::CorruptRow(msg)
                if msg.contains("declared_runs.argv") && msg.contains("bad-row") && !msg.contains("cargo")),
            "{err:?}"
        );
    }

    /// The folder rule is stored as written, with no check: an odd value
    /// reads back byte for byte.
    #[tokio::test]
    async fn the_folder_rule_is_stored_as_written() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut declared = every_field("odd-rule");
        declared.folder_rule = "  ../{anything} at all\n".to_owned();
        let row = db
            .declared_run_upsert(None, &declared)
            .await
            .expect("an unchecked rule is stored");
        assert_eq!(row.declaration, declared);
    }

    /// A database opened fresh has the table, empty.
    #[tokio::test]
    async fn a_fresh_database_has_the_table() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut rows = db
            .conn()
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'declared_runs'",
                (),
            )
            .await
            .expect("query");
        assert!(rows.next().is_some(), "declared_runs was not created");
        assert!(
            db.declared_run_list(None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
    }
}
