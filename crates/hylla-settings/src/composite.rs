//! The `workflow_composites` repo: user-stored composite node definitions,
//! keyed by an OPAQUE user name.
//!
//! A composite is a node kind assembled from the five workflow primitives. The
//! ones Hylla ships are SEEDED here as ordinary rows; without a store there is
//! nowhere for a user's OWN composite to live, so adding one needs a recompile —
//! which HYLLA.md §1 forbids. The resolvable library is exactly these rows: a
//! user replaces a shipped composite by storing over its name, DELETES one by
//! removing its row, and the shipped set is a DEFAULT rather than a compiled
//! constant.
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

use crate::migrate::{begin_migration_tx, commit_migration_tx};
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
    /// revises a composite, shipped or their own.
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

    /// Seeds the shipped composites under the dpkg conffile rule, in ONE
    /// transaction.
    ///
    /// - A name never seeded is inserted, and the hash of what was written is
    ///   recorded.
    /// - A row whose current body still hashes to its record was never edited,
    ///   so a changed shipped body (a new schema version included) replaces it.
    ///   Without this a format bump leaves every unedited row unusable forever.
    /// - A row the user edited is KEPT and named in
    ///   [`CompositeSeedReport::edited_kept`] when the shipped body differs.
    /// - A recorded name whose row is gone was DELETED by the user and stays
    ///   deleted; insert-if-absent alone would resurrect it on every open.
    ///
    /// A row with no recorded hash (seeded before hashes were kept, or written
    /// before any seed) cannot be proven unedited, so it is kept unless it
    /// already equals the shipped body.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn composite_seed_shipped(
        &self,
        composites: &[(String, Json)],
    ) -> Result<CompositeSeedReport, SettingsError> {
        let now = util::now_rfc3339()?;
        let tx = begin_migration_tx(self.conn()).await?;
        let mut report = CompositeSeedReport::default();
        for (name, body) in composites {
            let shipped_text = serde_json::to_string(body)?;
            let shipped_hash = canonical_hash(body)?;
            let record = seed_record(&tx, name).await?;
            let current = current_body_hash(&tx, name).await?;
            match (record, current) {
                (None, None) => {
                    tx.execute(
                        "INSERT INTO workflow_composites (name, body, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?3)",
                        [
                            Value::Text(name.clone()),
                            Value::Text(shipped_text),
                            Value::Text(now.clone()),
                        ],
                    )
                    .await
                    .seal()?;
                    insert_record(&tx, name, Some(&shipped_hash), &now).await?;
                    report.inserted += 1;
                }
                (None, Some(current)) => {
                    let matches = current == shipped_hash;
                    let hash = matches.then_some(shipped_hash.as_str());
                    insert_record(&tx, name, hash, &now).await?;
                    if !matches {
                        report.edited_kept.push(name.clone());
                    }
                }
                (Some(_), None) => {}
                (Some(recorded), Some(current)) => {
                    if current == shipped_hash {
                        if recorded.as_deref() != Some(shipped_hash.as_str()) {
                            update_record(&tx, name, &shipped_hash, &now).await?;
                        }
                    } else if recorded.as_deref() == Some(current.as_str()) {
                        tx.execute(
                            "UPDATE workflow_composites SET body = ?2, updated_at = ?3
                             WHERE name = ?1",
                            [
                                Value::Text(name.clone()),
                                Value::Text(shipped_text),
                                Value::Text(now.clone()),
                            ],
                        )
                        .await
                        .seal()?;
                        update_record(&tx, name, &shipped_hash, &now).await?;
                        report.updated.push(name.clone());
                    } else {
                        report.edited_kept.push(name.clone());
                    }
                }
            }
        }
        commit_migration_tx(tx).await?;
        Ok(report)
    }

    /// Fetches one composite by name; miss = `Ok(None)`.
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

    /// Every stored composite name, sorted, and nothing else from the row.
    ///
    /// A reader that needs one composite must not be failed by another row it
    /// never uses, so this decodes no body and no timestamp.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn composite_names(&self) -> Result<Vec<String>, SettingsError> {
        let mut rows = self
            .conn()
            .query("SELECT name FROM workflow_composites ORDER BY name", ())
            .await
            .seal()?;
        let mut names = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            names.push(row.get::<String>(0).seal()?);
        }
        Ok(names)
    }

    /// Deletes a composite; returns `true` if a row was removed.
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

/// What [`SettingsDb::composite_seed_shipped`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompositeSeedReport {
    /// Names inserted for the first time.
    pub inserted: usize,
    /// Unedited rows moved to a changed shipped body.
    pub updated: Vec<String>,
    /// Rows the user edited, kept although the shipped body differs.
    pub edited_kept: Vec<String>,
}

const SEED_SET: &str = "workflow_composites";

/// FNV-1a 64 over a JSON text. Change detection against the user's
/// own edits, not an adversary, so a non-cryptographic hash is enough; the
/// prefix names the algorithm so a later change of it reads as "unknown",
/// never as an edit.
fn body_hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a64:{h:016x}")
}

/// `None` = never seeded; `Some(None)` = seeded with no recorded hash.
async fn seed_record(
    tx: &libsql::Transaction,
    name: &str,
) -> Result<Option<Option<String>>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT seeded_hash FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
            [Value::Text(SEED_SET.into()), Value::Text(name.to_string())],
        )
        .await
        .seal()?;
    match rows.next().await.seal()? {
        Some(row) => Ok(Some(row.get::<Option<String>>(0).seal()?)),
        None => Ok(None),
    }
}

/// `v` with every object's keys in sorted order, at every depth. `serde_json`
/// keeps insertion order here, so without this a row re-saved with the same
/// content in another key order would hash as an edit.
fn canonical(v: &Json) -> Json {
    match v {
        Json::Object(map) => {
            let mut entries: Vec<(&String, &Json)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            Json::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.clone(), canonical(v)))
                    .collect(),
            )
        }
        Json::Array(items) => Json::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// The hash of `body`'s canonical form: key order and whitespace do not
/// change it; any change to a key or value does, `1` vs `1.0` included.
fn canonical_hash(body: &Json) -> Result<String, SettingsError> {
    Ok(body_hash(&serde_json::to_string(&canonical(body))?))
}

/// The [`canonical_hash`] of the row's current body.
async fn current_body_hash(
    tx: &libsql::Transaction,
    name: &str,
) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT body FROM workflow_composites WHERE name = ?1",
            [Value::Text(name.to_string())],
        )
        .await
        .seal()?;
    match rows.next().await.seal()? {
        Some(row) => {
            let text: String = row.get(0).seal()?;
            let body: Json = serde_json::from_str(&text)?;
            Ok(Some(canonical_hash(&body)?))
        }
        None => Ok(None),
    }
}

async fn insert_record(
    tx: &libsql::Transaction,
    name: &str,
    hash: Option<&str>,
    now: &str,
) -> Result<(), SettingsError> {
    let hash = hash.map_or(Value::Null, |h| Value::Text(h.to_string()));
    tx.execute(
        "INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at, seeded_hash)
         VALUES (?1, ?2, ?3, ?4)",
        [
            Value::Text(SEED_SET.into()),
            Value::Text(name.to_string()),
            Value::Text(now.to_string()),
            hash,
        ],
    )
    .await
    .seal()?;
    Ok(())
}

async fn update_record(
    tx: &libsql::Transaction,
    name: &str,
    hash: &str,
    now: &str,
) -> Result<(), SettingsError> {
    tx.execute(
        "UPDATE shipped_seed_rows SET seeded_hash = ?3, seeded_at = ?4
         WHERE seed_set = ?1 AND seed_key = ?2",
        [
            Value::Text(SEED_SET.into()),
            Value::Text(name.to_string()),
            Value::Text(hash.to_string()),
            Value::Text(now.to_string()),
        ],
    )
    .await
    .seal()?;
    Ok(())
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

    /// The seeding write is once per NAME: an edit survives byte-identical, a
    /// DELETION stays deleted, and a name a later release adds still lands.
    #[tokio::test]
    async fn seeding_respects_an_edit_and_a_deletion_and_still_adds_a_new_name() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let first = vec![
            ("judge".to_string(), json!({ "v": 1 })),
            ("fusion".to_string(), json!({ "v": 1 })),
        ];
        assert_eq!(
            db.composite_seed_shipped(&first)
                .await
                .expect("first seed")
                .inserted,
            2
        );

        db.composite_upsert("judge", &json!({ "v": "edited" }))
            .await
            .expect("edit");
        assert!(db.composite_delete("fusion").await.expect("delete"));

        assert_eq!(
            db.composite_seed_shipped(&first).await.expect("re-seed"),
            CompositeSeedReport {
                inserted: 0,
                updated: vec![],
                edited_kept: vec!["judge".into()],
            },
            "a seeded name is never inserted twice, and the kept edit is reported"
        );
        assert_eq!(
            db.composite_get("judge").await.expect("g").expect("s").body,
            json!({ "v": "edited" })
        );
        assert!(
            db.composite_get("fusion").await.expect("g").is_none(),
            "a deleted composite must stay deleted"
        );

        // A name a later release adds is not blocked by the record of the others.
        let mut grown = first;
        grown.push(("triage".to_string(), json!({ "v": 1 })));
        assert_eq!(
            db.composite_seed_shipped(&grown)
                .await
                .expect("grown seed")
                .inserted,
            1
        );
        assert!(db.composite_get("triage").await.expect("g").is_some());
    }

    /// THE CONFFILE RULE. After the shipped bodies change: the row nobody
    /// edited takes the new body, the edited row keeps its edit and is
    /// reported, and the deleted row stays deleted — all from one seed pass.
    #[tokio::test]
    async fn a_changed_shipped_body_replaces_only_the_unedited_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let v1 = vec![
            ("pristine".to_string(), json!({ "v": 1 })),
            ("edited".to_string(), json!({ "v": 1 })),
            ("deleted".to_string(), json!({ "v": 1 })),
        ];
        db.composite_seed_shipped(&v1).await.expect("seed v1");
        db.composite_upsert("edited", &json!({ "v": "mine" }))
            .await
            .expect("edit");
        assert!(db.composite_delete("deleted").await.expect("delete"));

        let v2: Vec<(String, Json)> = v1
            .iter()
            .map(|(n, _)| (n.clone(), json!({ "v": 2 })))
            .collect();
        let report = db.composite_seed_shipped(&v2).await.expect("seed v2");
        assert_eq!(
            report,
            CompositeSeedReport {
                inserted: 0,
                updated: vec!["pristine".into()],
                edited_kept: vec!["edited".into()],
            }
        );
        let body = |n: &'static str| {
            let db = &db;
            async move { db.composite_get(n).await.expect("get").map(|r| r.body) }
        };
        assert_eq!(body("pristine").await, Some(json!({ "v": 2 })));
        assert_eq!(body("edited").await, Some(json!({ "v": "mine" })));
        assert_eq!(body("deleted").await, None, "a deletion must survive");

        // The replaced row's record moved with it: a third release replaces
        // it again, rather than mistaking the v2 body for a user edit.
        let v3: Vec<(String, Json)> = v1
            .iter()
            .map(|(n, _)| (n.clone(), json!({ "v": 3 })))
            .collect();
        let report = db.composite_seed_shipped(&v3).await.expect("seed v3");
        assert_eq!(report.updated, vec!["pristine".to_string()]);
        assert_eq!(body("pristine").await, Some(json!({ "v": 3 })));
    }

    /// A key seeded before hashes were recorded cannot be proven unedited, so
    /// a differing row is KEPT and reported, never overwritten.
    #[tokio::test]
    async fn a_row_with_no_recorded_hash_is_kept() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.composite_seed_shipped(&[("judge".to_string(), json!({ "v": 1 }))])
            .await
            .expect("seed");
        db.conn()
            .execute(
                "UPDATE shipped_seed_rows SET seeded_hash = NULL WHERE seed_key = 'judge'",
                (),
            )
            .await
            .expect("forget the hash");

        let report = db
            .composite_seed_shipped(&[("judge".to_string(), json!({ "v": 2 }))])
            .await
            .expect("re-seed");
        assert_eq!(report.edited_kept, vec!["judge".to_string()]);
        assert!(report.updated.is_empty(), "{report:?}");
        assert_eq!(
            db.composite_get("judge").await.expect("g").expect("s").body,
            json!({ "v": 1 })
        );
    }

    /// Published FNV-1a 64 vectors: a stored hash must mean the same thing on
    /// every build that reads it.
    #[test]
    fn body_hash_is_fnv1a_64() {
        assert_eq!(body_hash(""), "fnv1a64:cbf29ce484222325");
        assert_eq!(body_hash("a"), "fnv1a64:af63dc4c8601ec8c");
    }

    async fn recorded_hash(db: &SettingsDb, name: &str) -> Option<Option<String>> {
        let mut rows = db
            .conn()
            .query(
                "SELECT seeded_hash FROM shipped_seed_rows
                 WHERE seed_set = 'workflow_composites' AND seed_key = ?1",
                [name],
            )
            .await
            .expect("query");
        rows.next()
            .await
            .expect("row")
            .map(|r| r.get::<Option<String>>(0).expect("hash"))
    }

    /// A USER ROW FROM BEFORE ANY SEED, on a file from before the hash column.
    /// The migration and the next seed keep it, record NO hash (nothing proves
    /// it unedited), report it, and keep it again when a newer shipped body
    /// arrives.
    #[tokio::test]
    async fn a_pre_seed_user_row_from_before_the_hash_step_survives_every_later_seed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db"))
            .expect("utf8 tempdir");
        {
            let db = SettingsDb::open(&path).await.expect("open");
            db.conn()
                .execute_batch(&format!(
                    "ALTER TABLE shipped_seed_rows DROP COLUMN seeded_hash;
                         PRAGMA user_version = {};",
                    crate::migrate::SEEDED_HASH_STEP - 1
                ))
                .await
                .expect("rewind to the version before the step");
            db.composite_upsert("judge", &json!({ "v": "mine" }))
                .await
                .expect("the user's own row");
        }

        let db = SettingsDb::open(&path).await.expect("migrate to v31");
        assert_eq!(user_version(&db).await, SCHEMA_VERSION);
        let first = db
            .composite_seed_shipped(&[("judge".to_string(), json!({ "v": 1 }))])
            .await
            .expect("first seed");
        assert_eq!(first.edited_kept, vec!["judge".to_string()], "{first:?}");
        assert_eq!(
            recorded_hash(&db, "judge").await,
            Some(None),
            "recorded, with no hash"
        );

        let second = db
            .composite_seed_shipped(&[("judge".to_string(), json!({ "v": 2 }))])
            .await
            .expect("newer shipped body");
        assert_eq!(second.edited_kept, vec!["judge".to_string()], "{second:?}");
        assert!(second.updated.is_empty(), "{second:?}");
        assert_eq!(
            db.composite_get("judge").await.expect("g").expect("s").body,
            json!({ "v": "mine" })
        );
    }

    /// Key order and whitespace are not edits: an unedited row re-saved that way
    /// still takes the next shipped body. A value change still counts.
    #[tokio::test]
    async fn key_order_and_whitespace_are_not_edits() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let v1 = json!({ "a": 1, "b": { "x": 1, "y": [ { "p": 1, "q": 2 } ] } });
        db.composite_seed_shipped(&[("c".to_string(), v1)])
            .await
            .expect("seed");
        db.conn()
            .execute(
                "UPDATE workflow_composites SET body =
                   '{ \"b\" : { \"y\" : [ { \"q\" : 2 , \"p\" : 1 } ] , \"x\" : 1 } ,\n \"a\" : 1 }'
                 WHERE name = 'c'",
                (),
            )
            .await
            .expect("re-save reordered");

        let report = db
            .composite_seed_shipped(&[("c".to_string(), json!({ "v": 2 }))])
            .await
            .expect("re-seed");
        assert_eq!(report.updated, vec!["c".to_string()], "{report:?}");

        db.composite_upsert("c", &json!({ "v": 3 }))
            .await
            .expect("a real edit");
        let report = db
            .composite_seed_shipped(&[("c".to_string(), json!({ "v": 4 }))])
            .await
            .expect("re-seed");
        assert_eq!(report.edited_kept, vec!["c".to_string()], "{report:?}");
    }

    /// Concurrent seeders on ONE file: each name lands once and is counted once.
    /// Without an up-front write lock two seeders both see "never seeded" and
    /// the second insert fails or double-counts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 6)]
    async fn concurrent_seeders_insert_each_name_exactly_once() {
        const SEEDERS: usize = 6;
        const NAMES: usize = 50;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db"))
            .expect("utf8 tempdir");
        let shipped: Vec<(String, Json)> = (0..NAMES)
            .map(|i| (format!("c{i:02}"), json!({ "v": i })))
            .collect();
        let mut dbs = Vec::new();
        for _ in 0..SEEDERS {
            dbs.push(SettingsDb::open(&path).await.expect("open"));
        }

        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(SEEDERS));
        let tasks: Vec<_> = dbs
            .into_iter()
            .map(|db| {
                let shipped = shipped.clone();
                let barrier = barrier.clone();
                tokio::spawn(async move {
                    barrier.wait().await;
                    db.composite_seed_shipped(&shipped).await
                })
            })
            .collect();
        let mut inserted = 0;
        for t in tasks {
            inserted += t.await.expect("join").expect("seed").inserted;
        }
        assert_eq!(inserted, NAMES, "each name inserted exactly once");

        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(db.composite_names().await.expect("names").len(), NAMES);
        for (name, _) in &shipped {
            assert!(
                matches!(recorded_hash(&db, name).await, Some(Some(_))),
                "{name} has no hashed record"
            );
        }
    }

    /// Deleting a stored composite removes the row; a miss deletes nothing.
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
