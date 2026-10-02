//! Byte-preserving reads for TEXT columns that may legally contain U+0000.
//!
//! SQLite stores TEXT as arbitrary bytes and imposes no NUL terminator, so a
//! source file using U+0000 as an in-band delimiter round-trips through the
//! database intact. A statement projects such a column `CAST(<col> AS BLOB)`
//! and decodes it here, so whether a NUL survives never rests on how a driver
//! reads TEXT: a BLOB is read by length.

use rusqlite::Row;

use crate::SqliteError;

/// Decodes a nullable column the statement projected as `CAST(<col> AS BLOB)`.
///
/// # Errors
/// [`SqliteError::Backend`] when the column holds anything but a BLOB or NULL,
/// which only a statement that forgot the cast produces.
/// [`SqliteError::CorruptRow`] when the stored bytes are not UTF-8. This crate
/// is the only writer of these columns and writes `String`s, so a failure here
/// is real corruption, surfaced rather than lossily coerced.
pub(crate) fn blob_text(
    row: &Row<'_>,
    idx: usize,
    column: &str,
) -> Result<Option<String>, SqliteError> {
    let Some(bytes) = row.get::<_, Option<Vec<u8>>>(idx)? else {
        return Ok(None);
    };
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| SqliteError::CorruptRow(format!("{column} is not valid UTF-8: {e}")))
}
