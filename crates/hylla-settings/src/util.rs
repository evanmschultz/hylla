//! Shared repo helpers: RFC 3339 timestamps + the cursor-drain read primitive.

use libsql::{Connection, Value};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::SettingsError;

/// Current UTC time formatted RFC 3339 — the on-disk form of every
/// `updated_at`/`created_at` column. UTC-only keeps the text total-orderable.
pub(crate) fn now_rfc3339() -> Result<String, SettingsError> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(SettingsError::time_format)
}

/// Parses a stored RFC 3339 timestamp back to [`OffsetDateTime`].
pub(crate) fn parse_rfc3339(raw: &str) -> Result<OffsetDateTime, SettingsError> {
    OffsetDateTime::parse(raw, &Rfc3339).map_err(SettingsError::time_parse)
}

/// The result of a list read: the rows plus whether an explicit `limit`
/// truncated the full set.
///
/// SPEC §1.1.22 (NO SILENT CAPS): a default (limit-less) list drains the
/// cursor fully and always reports `truncated = false`; an explicit `limit`
/// is the ONLY thing that may truncate, and when it does `truncated = true`
/// tells the caller more rows exist. The flag is never silently swallowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing<T> {
    /// The rows returned, in `ORDER BY` order, honoring any `limit`.
    pub items: Vec<T>,
    /// `true` iff an explicit `limit` cut off rows that otherwise exist.
    /// Always `false` for a limit-less (fully drained) read.
    pub truncated: bool,
}

/// Runs a list `SELECT`, cursor-draining every row (limit-less) or fetching
/// `limit + 1` and reporting truncation (explicit limit).
///
/// `base_sql` MUST end after its `ORDER BY`; this appends the `LIMIT` clause.
/// `row_to` reconstructs one domain value per row.
///
/// # Errors
/// Driver failures, or any `row_to` reconstruction error.
pub(crate) async fn list_drained<T, F>(
    conn: &Connection,
    base_sql: &str,
    limit: Option<usize>,
    mut row_to: F,
) -> Result<Listing<T>, SettingsError>
where
    F: FnMut(&libsql::Row) -> Result<T, SettingsError>,
{
    match limit {
        // Explicit limit: fetch one extra row purely as a truncation probe;
        // if it materializes, real rows were cut off — report it and drop the
        // probe so `items.len() == limit`.
        Some(n) => {
            let probe = n.saturating_add(1);
            let sql = format!("{base_sql} LIMIT ?1");
            let mut rows = conn.query(&sql, [Value::Integer(probe as i64)]).await?;
            let mut items = Vec::with_capacity(n);
            let mut count = 0usize;
            while let Some(row) = rows.next().await? {
                count += 1;
                if count <= n {
                    items.push(row_to(&row)?);
                }
            }
            Ok(Listing {
                items,
                truncated: count > n,
            })
        }
        // No limit: drain the whole cursor; truncation is impossible.
        None => {
            let mut rows = conn.query(base_sql, ()).await?;
            let mut items = Vec::new();
            while let Some(row) = rows.next().await? {
                items.push(row_to(&row)?);
            }
            Ok(Listing {
                items,
                truncated: false,
            })
        }
    }
}
