//! Writes one shipped-default set so a user's removal or edit survives every
//! later open, while a key a newer release adds still lands.
//!
//! Each key written is recorded in `shipped_seed_rows`. [`seed_set`] never
//! writes a recorded key again, whatever became of its row;
//! [`conffile_verdict`] also records the hash of what it wrote, so an UNEDITED
//! row can move to a newer shipped body while an edited one is kept. One
//! transaction per set: the rows and their records land together, and an open
//! pays one commit rather than one per row.

use libsql::{Transaction, Value};
use serde_json::Value as Json;

use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::{SealDriverError, SettingsError};

/// FNV-1a 64 over a JSON text. Change detection against the user's own edits, not an adversary,
/// so a non-cryptographic hash is enough; the prefix names the algorithm so a later change of it
/// reads as "unknown", never as an edit.
fn body_hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a64:{h:016x}")
}

/// `v` with every object's keys in sorted order, at every depth. `serde_json` keeps insertion
/// order here, so without this a row re-saved with the same content in another key order would
/// hash as an edit.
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

/// The hash of `body`'s canonical form: key order and whitespace do not change it; any change to
/// a key or value does, `1` vs `1.0` included.
pub(crate) fn canonical_hash(body: &Json) -> Result<String, SettingsError> {
    Ok(body_hash(&serde_json::to_string(&canonical(body))?))
}

/// `None` = never seeded; `Some(None)` = seeded with no recorded hash.
pub(crate) async fn seed_record(
    tx: &Transaction,
    set: &str,
    key: &str,
) -> Result<Option<Option<String>>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT seeded_hash FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
            [Value::Text(set.to_string()), Value::Text(key.to_string())],
        )
        .await
        .seal()?;
    match rows.next().await.seal()? {
        Some(row) => Ok(Some(row.get::<Option<String>>(0).seal()?)),
        None => Ok(None),
    }
}

/// Records `key` of `set` as seeded, with the hash of what was written when one is known.
pub(crate) async fn insert_record(
    tx: &Transaction,
    set: &str,
    key: &str,
    hash: Option<&str>,
    now: &str,
) -> Result<(), SettingsError> {
    let hash = hash.map_or(Value::Null, |h| Value::Text(h.to_string()));
    tx.execute(
        "INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at, seeded_hash)
         VALUES (?1, ?2, ?3, ?4)",
        [
            Value::Text(set.to_string()),
            Value::Text(key.to_string()),
            Value::Text(now.to_string()),
            hash,
        ],
    )
    .await
    .seal()?;
    Ok(())
}

/// Moves `key`'s record to the hash of the body now written.
pub(crate) async fn update_record(
    tx: &Transaction,
    set: &str,
    key: &str,
    hash: &str,
    now: &str,
) -> Result<(), SettingsError> {
    tx.execute(
        "UPDATE shipped_seed_rows SET seeded_hash = ?3, seeded_at = ?4
         WHERE seed_set = ?1 AND seed_key = ?2",
        [
            Value::Text(set.to_string()),
            Value::Text(key.to_string()),
            Value::Text(hash.to_string()),
            Value::Text(now.to_string()),
        ],
    )
    .await
    .seal()?;
    Ok(())
}

/// Forgets that `key` of `set` was ever seeded. For a key this release withdrew: kept, the record
/// would read a later release shipping the key again as "the user deleted it" and never insert it.
pub(crate) async fn delete_record(
    tx: &Transaction,
    set: &str,
    key: &str,
) -> Result<(), SettingsError> {
    tx.execute(
        "DELETE FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
        [Value::Text(set.to_string()), Value::Text(key.to_string())],
    )
    .await
    .seal()?;
    Ok(())
}

/// Records `key` of `set` as holding the shipped body `hash`, whether or not it was seeded
/// before, so every later seed reads the row as unedited and moves it with the next release.
pub(crate) async fn record_shipped(
    tx: &Transaction,
    set: &str,
    key: &str,
    hash: &str,
    now: &str,
) -> Result<(), SettingsError> {
    match seed_record(tx, set, key).await? {
        Some(_) => update_record(tx, set, key, hash, now).await,
        None => insert_record(tx, set, key, Some(hash), now).await,
    }
}

/// The one name a seeded row goes by in a seed report, a WARN line, a review and a reset.
pub fn shipped_row_id(set: &str, key: &str) -> String {
    format!("{set}/{key}")
}

/// The line every host logs at WARN for a row kept as the user's edit: what happened, then the
/// two commands that act on it, so no host words it differently.
pub fn kept_edit_warning(id: &str) -> String {
    format!(
        "{id} keeps your edit; this release ships a different default. \
         Compare: `hylla settings review`. Take the default: `hylla settings reset {id}`"
    )
}

/// One seeded row whose stored body is not the body this release ships.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShippedDifference {
    /// `<set>/<key>`, as [`shipped_row_id`] spells it.
    pub id: String,
    /// The table the row lives in.
    pub set: String,
    /// The row's key within `set`.
    pub key: String,
    /// What the row holds now. A row no declaration admits reads as
    /// `{"unreadable": <reason>}`, so one bad row cannot hide the rest.
    pub yours: Json,
    /// What this release ships for the row.
    pub shipped: Json,
}

impl ShippedDifference {
    pub(crate) fn new(set: &str, key: &str, yours: Json, shipped: Json) -> Self {
        Self {
            id: shipped_row_id(set, key),
            set: set.to_owned(),
            key: key.to_owned(),
            yours,
            shipped,
        }
    }
}

/// The stored side of a difference for a row that failed to read.
pub(crate) fn unreadable(e: &SettingsError) -> Json {
    serde_json::json!({ "unreadable": e.to_string() })
}

/// What the dpkg conffile rule decided for one shipped key. The caller writes the row; the
/// record is already written by [`conffile_verdict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Conffile {
    /// Never seeded and absent: write the shipped row.
    Insert,
    /// Present and unedited, but an older shipped body: overwrite with the shipped row.
    Replace,
    /// Already the shipped body.
    Current,
    /// The user edited it: keep it, and say so.
    EditedKept,
    /// Seeded once and since deleted by the user: stays deleted.
    Deleted,
}

/// Decides one shipped key under the dpkg conffile rule and writes its record.
///
/// A row is UNEDITED when its current hash equals the hash recorded when it was seeded, or equals
/// one of `previously_shipped` — the bodies earlier releases wrote before any hash was recorded.
/// Without that list, a row seeded by a release that kept no record could never be proven
/// unedited, so every install that predates the record would keep a stale default forever.
///
/// # Errors
/// Driver failures.
pub(crate) async fn conffile_verdict(
    tx: &Transaction,
    set: &str,
    key: &str,
    shipped: &str,
    previously_shipped: &[String],
    current: Option<&str>,
    now: &str,
) -> Result<Conffile, SettingsError> {
    let old_default = |cur: &str| previously_shipped.iter().any(|p| p == cur);
    let record = seed_record(tx, set, key).await?;
    Ok(match (record, current) {
        (None, None) => {
            insert_record(tx, set, key, Some(shipped), now).await?;
            Conffile::Insert
        }
        (None, Some(cur)) if cur == shipped => {
            insert_record(tx, set, key, Some(shipped), now).await?;
            Conffile::Current
        }
        (None, Some(cur)) if old_default(cur) => {
            insert_record(tx, set, key, Some(shipped), now).await?;
            Conffile::Replace
        }
        (None, Some(_)) => {
            insert_record(tx, set, key, None, now).await?;
            Conffile::EditedKept
        }
        (Some(_), None) => Conffile::Deleted,
        (Some(recorded), Some(cur)) if cur == shipped => {
            if recorded.as_deref() != Some(shipped) {
                update_record(tx, set, key, shipped, now).await?;
            }
            Conffile::Current
        }
        (Some(recorded), Some(cur)) if recorded.as_deref() == Some(cur) || old_default(cur) => {
            update_record(tx, set, key, shipped, now).await?;
            Conffile::Replace
        }
        (Some(_), Some(_)) => Conffile::EditedKept,
    })
}

/// What a conffile-rule seed did, per key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShippedSeedReport {
    /// Keys written for the first time.
    pub inserted: Vec<String>,
    /// Unedited rows moved to a changed shipped body.
    pub updated: Vec<String>,
    /// Rows the user edited, kept although the shipped body differs.
    pub edited_kept: Vec<String>,
    /// Unedited rows removed because this release withdrew their key.
    pub withdrawn: Vec<String>,
}

impl ShippedSeedReport {
    /// Rows written: inserted, moved to a newer shipped body, or withdrawn.
    pub fn written(&self) -> usize {
        self.inserted.len() + self.updated.len() + self.withdrawn.len()
    }

    /// Files `key` under `verdict`.
    pub(crate) fn note(&mut self, key: String, verdict: Conffile) {
        match verdict {
            Conffile::Insert => self.inserted.push(key),
            Conffile::Replace => self.updated.push(key),
            Conffile::EditedKept => self.edited_kept.push(key),
            Conffile::Current | Conffile::Deleted => {}
        }
    }

    /// Appends `other`'s keys, each prefixed with `set/` so two sets' keys stay apart.
    pub(crate) fn absorb(&mut self, set: &str, other: ShippedSeedReport) {
        let tag = |keys: Vec<String>| keys.into_iter().map(move |k| format!("{set}/{k}"));
        self.inserted.extend(tag(other.inserted));
        self.updated.extend(tag(other.updated));
        self.edited_kept.extend(tag(other.edited_kept));
        self.withdrawn.extend(tag(other.withdrawn));
    }
}

/// One shipped row: its stable key within the set, and the insert's bound
/// parameters.
pub(crate) struct SeedRow {
    pub(crate) key: String,
    pub(crate) params: Vec<Value>,
}

/// Inserts every row of `set` whose key was never seeded, through
/// `insert_sql` (whose conflict arm must never overwrite a declared value, so
/// a row present from before the record existed keeps what it holds), and
/// records each key. Returns the count of rows actually written.
///
/// # Errors
/// Driver failures, or [`SettingsError::LockRetryExhausted`] under a held lock.
pub(crate) async fn seed_set(
    conn: &libsql::Connection,
    set: &str,
    insert_sql: &str,
    rows: Vec<SeedRow>,
    now: &str,
) -> Result<usize, SettingsError> {
    let tx = begin_migration_tx(conn).await?;
    let inserted = seed_rows(&tx, set, insert_sql, rows, now).await?;
    commit_migration_tx(tx).await?;
    Ok(inserted)
}

/// [`seed_set`] inside a transaction the caller owns, so a seed whose rows
/// depend on other reads makes those reads in the same transaction.
///
/// # Errors
/// Driver failures.
pub(crate) async fn seed_rows(
    tx: &Transaction,
    set: &str,
    insert_sql: &str,
    rows: Vec<SeedRow>,
    now: &str,
) -> Result<usize, SettingsError> {
    let mut inserted = 0usize;
    for row in rows {
        if recorded(tx, set, &row.key).await? {
            continue;
        }
        let affected = tx.execute(insert_sql, row.params).await.seal()?;
        inserted += usize::try_from(affected).unwrap_or(0);
        tx.execute(
            "INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at) VALUES (?1, ?2, ?3)",
            [
                Value::Text(set.to_string()),
                Value::Text(row.key),
                Value::Text(now.to_string()),
            ],
        )
        .await
        .seal()?;
    }
    Ok(inserted)
}

/// Whether `key` of `set` was ever seeded.
///
/// # Errors
/// Driver failures.
pub(crate) async fn recorded(
    tx: &Transaction,
    set: &str,
    key: &str,
) -> Result<bool, SettingsError> {
    let mut seen = tx
        .query(
            "SELECT 1 FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
            [Value::Text(set.to_string()), Value::Text(key.to_string())],
        )
        .await
        .seal()?;
    // The cursor drops on return: an open one locks the caller's next write.
    Ok(seen.next().await.seal()?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SettingsDb;

    /// Published FNV-1a 64 vectors: a stored hash must mean the same thing on
    /// every build that reads it.
    #[test]
    fn body_hash_is_fnv1a_64() {
        assert_eq!(body_hash(""), "fnv1a64:cbf29ce484222325");
        assert_eq!(body_hash("a"), "fnv1a64:af63dc4c8601ec8c");
    }

    /// Every arm of the rule, each against a fresh key so no arm can pass on
    /// state another left behind.
    #[tokio::test]
    async fn the_conffile_rule_decides_every_arm() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let tx = begin_migration_tx(db.conn()).await.expect("tx");
        let old = vec!["h-old".to_owned()];
        let v = |key: &'static str, cur: Option<&'static str>| {
            let tx = &tx;
            let old = &old;
            async move {
                conffile_verdict(tx, "t", key, "h-new", old, cur, "now")
                    .await
                    .expect("verdict")
            }
        };
        assert_eq!(v("absent", None).await, Conffile::Insert);
        assert_eq!(v("absent", None).await, Conffile::Deleted);
        assert_eq!(v("same", Some("h-new")).await, Conffile::Current);
        assert_eq!(v("prior", Some("h-old")).await, Conffile::Replace);
        assert_eq!(v("prior", Some("h-new")).await, Conffile::Current);
        assert_eq!(v("edited", Some("h-user")).await, Conffile::EditedKept);
        assert_eq!(v("edited", Some("h-user")).await, Conffile::EditedKept);
        assert_eq!(
            seed_record(&tx, "t", "edited").await.expect("read"),
            Some(None),
            "an unproven row records no hash, so no later seed can mistake it for unedited"
        );
        assert_eq!(v("recorded", None).await, Conffile::Insert);
        assert_eq!(v("recorded", Some("h-new")).await, Conffile::Current);
    }
}
