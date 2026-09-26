//! Writes one shipped-default set so a user's removal or edit survives every
//! later open, while a key a newer release adds still lands.
//!
//! Each key written is recorded in `shipped_seed_rows`; a recorded key is never
//! written again, whatever became of its row. One transaction per set: the
//! rows and their records land together, and an open pays one commit rather
//! than one per row.

use libsql::{Transaction, Value};

use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::{SealDriverError, SettingsError};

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
