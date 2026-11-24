//! Writes one shipped-default set so a user's removal or edit survives every
//! later open, while a key a newer release adds still lands.
//!
//! Each key written is recorded in `shipped_seed_rows`. [`seed_set`] never
//! writes a recorded key again, whatever became of its row;
//! [`conffile_verdict`] also records the hash of what it wrote, so an UNEDITED
//! row can move to a newer shipped body while an edited one is kept. One
//! transaction per set: the rows and their records land together, and an open
//! pays one commit rather than one per row.
//!
//! Every open runs every seed, and on a seeded file none has anything to
//! write. So each seed decides first in a read-only pass that takes no write
//! lock ([`seed_read_first`]), and only a seed with something to write waits
//! for the lock.

use std::sync::Arc;

use serde_json::Value as Json;

use crate::db::{Connection, Query, Transaction, TransactionBehavior, Value};
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::{SealDriverError, SettingsError};

#[cfg(test)]
#[path = "seed_warm_tests.rs"]
mod warm_tests;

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
pub(crate) fn seed_record(
    tx: &Transaction,
    set: &str,
    key: &str,
) -> Result<Option<Option<String>>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT seeded_hash FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
            [Value::Text(set.to_string()), Value::Text(key.to_string())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(Some(row.get::<Option<String>>(0).seal()?)),
        None => Ok(None),
    }
}

/// Records `key` of `set` as seeded, with the hash of what was written when one is known.
pub(crate) fn insert_record(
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
    .seal()?;
    Ok(())
}

/// Moves `key`'s record to the hash of the body now written.
pub(crate) fn update_record(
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
    .seal()?;
    Ok(())
}

/// Records `key` of `set` as holding the shipped body `hash`, whether or not it was seeded
/// before, so every later seed reads the row as unedited and moves it with the next release.
pub(crate) fn record_shipped(
    tx: &Transaction,
    set: &str,
    key: &str,
    hash: &str,
    now: &str,
) -> Result<(), SettingsError> {
    match seed_record(tx, set, key)? {
        Some(_) => update_record(tx, set, key, hash, now),
        None => insert_record(tx, set, key, Some(hash), now),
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
/// A row whose record holds a hash is UNEDITED only when its current hash equals the recorded one:
/// that hash is the baseline, so a row the user set back to an earlier shipped body is an edit and
/// is kept. A row with no record, or with a record that holds no hash, is unedited when it equals
/// one of `previously_shipped` — the bodies earlier releases wrote before any hash was recorded.
/// Without that list, a row seeded by a release that kept no record could never be proven
/// unedited, so every install that predates the record would keep a stale default forever.
///
/// # Errors
/// Driver failures; in the read-only pass, the stop for a record to write.
pub(crate) fn conffile_verdict(
    s: &Seeding<'_>,
    set: &str,
    key: &str,
    shipped: &str,
    previously_shipped: &[String],
    current: Option<&str>,
    now: &str,
) -> Result<Conffile, Stop> {
    let old_default = |cur: &str| previously_shipped.iter().any(|p| p == cur);
    let record = seed_record(s.tx(), set, key)?;
    Ok(match (record, current) {
        (None, None) => {
            insert_record(s.write()?, set, key, Some(shipped), now)?;
            Conffile::Insert
        }
        (None, Some(cur)) if cur == shipped => {
            insert_record(s.write()?, set, key, Some(shipped), now)?;
            Conffile::Current
        }
        (None, Some(cur)) if old_default(cur) => {
            insert_record(s.write()?, set, key, Some(shipped), now)?;
            Conffile::Replace
        }
        (None, Some(_)) => {
            // Rare edge, card edge-a-row-first-met-edited-then-set-to-an-old-shipped-body-is-replaced-at-reseed-2026-11-24:
            // this record holds no hash, so a row first met edited and later set to an earlier
            // shipped body reads as never edited at the next seed.
            insert_record(s.write()?, set, key, None, now)?;
            Conffile::EditedKept
        }
        (Some(_), None) => Conffile::Deleted,
        (Some(recorded), Some(cur)) if cur == shipped => {
            if recorded.as_deref() != Some(shipped) {
                update_record(s.write()?, set, key, shipped, now)?;
            }
            Conffile::Current
        }
        (Some(recorded), Some(cur))
            if recorded.as_deref() == Some(cur) || (recorded.is_none() && old_default(cur)) =>
        {
            update_record(s.write()?, set, key, shipped, now)?;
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
}

impl ShippedSeedReport {
    /// Rows written: inserted plus moved to a newer shipped body.
    pub fn written(&self) -> usize {
        self.inserted.len() + self.updated.len()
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
    }
}

/// One shipped row: its stable key within the set, and the insert's bound
/// parameters.
pub(crate) struct SeedRow {
    pub(crate) key: String,
    pub(crate) params: Vec<Value>,
}

/// Why one pass of a seed stopped before its end: a failure, or — only in the
/// read-only pass — `None`, for a write the seed reached. Built with `None`
/// only by [`Seeding::write`], so the write pass can never stop that way.
#[derive(Debug)]
pub(crate) struct Stop(Option<SettingsError>);

impl<E> From<E> for Stop
where
    SettingsError: From<E>,
{
    fn from(error: E) -> Self {
        Self(Some(SettingsError::from(error)))
    }
}

impl Stop {
    /// The failure the write pass stopped with.
    fn into_error(self) -> SettingsError {
        self.0
            .unwrap_or_else(|| unreachable!("only the read-only pass is refused a write"))
    }
}

/// One pass of a seed over its transaction: the read-only pass or the write
/// pass. A seed reads through [`Seeding::tx`] and writes only through
/// [`Seeding::write`].
pub(crate) struct Seeding<'a> {
    tx: &'a Transaction<'a>,
    writes: bool,
}

impl<'a> Seeding<'a> {
    /// The pass's transaction, for the reads a seed decides by.
    pub(crate) fn tx(&self) -> &'a Transaction<'a> {
        self.tx
    }

    /// The transaction to write through. In the read-only pass, the stop that
    /// sends the seed to its write pass.
    ///
    /// # Errors
    /// In the read-only pass, always.
    pub(crate) fn write(&self) -> Result<&'a Transaction<'a>, Stop> {
        if self.writes {
            Ok(self.tx)
        } else {
            Err(Stop(None))
        }
    }
}

/// Runs the seed `pass` read-only first, and in a write transaction only when
/// the read-only pass did not settle it.
///
/// A seeded file has nothing to write, so its open takes no write lock and
/// never queues behind a rival's. The read-only pass runs in one deferred
/// snapshot on the handle's reader. It settles the seed only when it ran to its
/// end without asking for a write and without changing a row; its answer is
/// then the one the write pass would give on that snapshot. Anything else, a
/// failure included, goes to the write pass, where `pass` decides again under
/// the lock: a rival that seeded meanwhile is seen there, and every error is
/// the write pass's own.
///
/// # Errors
/// The write pass's failures, or [`SettingsError::LockRetryExhausted`] when it
/// meets a held lock.
pub(crate) async fn seed_read_first<T, F>(conn: &Connection, pass: F) -> Result<T, SettingsError>
where
    F: Fn(&Seeding<'_>) -> Result<T, Stop> + Send + Sync + 'static,
    T: Send + 'static,
{
    let pass = Arc::new(pass);
    let probe = Arc::clone(&pass);
    let settled = conn
        .with_read(move |conn| {
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
            let before = conn.total_changes();
            let found = probe(&Seeding {
                tx: &tx,
                writes: false,
            });
            let unchanged = conn.total_changes() == before;
            tx.rollback().seal()?;
            Ok::<_, SettingsError>(found.ok().filter(|_| unchanged))
        })
        .await;
    if let Ok(Some(found)) = settled {
        return Ok(found);
    }
    conn.with_conn(move |conn| {
        let tx = begin_migration_tx(conn)?;
        let found = pass(&Seeding {
            tx: &tx,
            writes: true,
        })
        .map_err(Stop::into_error)?;
        commit_migration_tx(tx)?;
        Ok(found)
    })
    .await
}

/// Inserts every row of `set` whose key was never seeded, through
/// `insert_sql` (whose conflict arm must never overwrite a declared value, so
/// a row present from before the record existed keeps what it holds), and
/// records each key. Returns the count of rows actually written.
///
/// # Errors
/// Driver failures, or [`SettingsError::LockRetryExhausted`] under a held lock
/// when a key is still to seed.
pub(crate) async fn seed_set(
    conn: &Connection,
    set: &str,
    insert_sql: &str,
    rows: Vec<SeedRow>,
    now: &str,
) -> Result<usize, SettingsError> {
    let (set, insert_sql, now) = (set.to_owned(), insert_sql.to_owned(), now.to_owned());
    seed_read_first(conn, move |s| seed_rows(s, &set, &insert_sql, &rows, &now)).await
}

/// [`seed_set`] inside a pass the caller owns, so a seed whose rows depend on
/// other reads makes those reads in the same transaction.
///
/// # Errors
/// Driver failures; in the read-only pass, the stop for a key to seed.
pub(crate) fn seed_rows(
    s: &Seeding<'_>,
    set: &str,
    insert_sql: &str,
    rows: &[SeedRow],
    now: &str,
) -> Result<usize, Stop> {
    let mut inserted = 0usize;
    for row in rows {
        if recorded(s.tx(), set, &row.key)? {
            continue;
        }
        let tx = s.write()?;
        // Counted from the rows the insert itself returns, never from the
        // connection's change counter.
        inserted += tx
            .query(&format!("{insert_sql}\n RETURNING 1"), row.params.clone())
            .seal()?
            .len();
        tx.execute(
            "INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at) VALUES (?1, ?2, ?3)",
            [
                Value::Text(set.to_string()),
                Value::Text(row.key.clone()),
                Value::Text(now.to_string()),
            ],
        )
        .seal()?;
    }
    Ok(inserted)
}

/// Whether `key` of `set` was ever seeded.
///
/// # Errors
/// Driver failures.
pub(crate) fn recorded(tx: &Transaction, set: &str, key: &str) -> Result<bool, SettingsError> {
    let mut seen = tx
        .query(
            "SELECT 1 FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
            [Value::Text(set.to_string()), Value::Text(key.to_string())],
        )
        .seal()?;
    Ok(seen.next().is_some())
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
        db.conn()
            .with_conn(|conn| {
                let tx = begin_migration_tx(conn)?;
                let s = Seeding {
                    tx: &tx,
                    writes: true,
                };
                let old = vec!["h-old".to_owned()];
                let v = |key: &'static str, cur: Option<&'static str>| {
                    conffile_verdict(&s, "t", key, "h-new", &old, cur, "now").expect("verdict")
                };
                assert_eq!(v("absent", None), Conffile::Insert);
                assert_eq!(v("absent", None), Conffile::Deleted);
                assert_eq!(v("same", Some("h-new")), Conffile::Current);
                assert_eq!(v("prior", Some("h-old")), Conffile::Replace);
                assert_eq!(v("prior", Some("h-new")), Conffile::Current);
                assert_eq!(v("edited", Some("h-user")), Conffile::EditedKept);
                assert_eq!(v("edited", Some("h-user")), Conffile::EditedKept);
                assert_eq!(
                    seed_record(&tx, "t", "edited").expect("read"),
                    Some(None),
                    "an unproven row records no hash, so no later seed can mistake it for unedited"
                );
                assert_eq!(v("recorded", None), Conffile::Insert);
                assert_eq!(v("recorded", Some("h-new")), Conffile::Current);
                Ok::<_, SettingsError>(())
            })
            .await
            .expect("the transaction opens and rolls back");
    }
}
