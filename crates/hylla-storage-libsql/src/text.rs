//! Byte-preserving reads for TEXT columns that may legally contain U+0000.
//!
//! SQLite stores TEXT as arbitrary bytes and imposes no NUL terminator, so a
//! source file using U+0000 as an in-band delimiter round-trips through the
//! database intact. `libsql`'s text path does not: it hydrates a TEXT value
//! through `CStr`, so everything from the first NUL onward is dropped and the
//! adapter hands callers a silently short `String`. The BLOB path is
//! length-based instead, so projecting such a column `CAST(<col> AS BLOB)` and
//! decoding it here is the byte-preserving route through the public API.

use libsql::Row;

use crate::LibsqlError;

/// Decodes a nullable column the statement projected as `CAST(<col> AS BLOB)`.
///
/// # Panics
/// `libsql`'s `FromValue` impls `unreachable!()` on a type mismatch rather
/// than returning an error, so this MUST only read a column the statement
/// casts to BLOB — such a column yields BLOB or NULL and nothing else. Point
/// it at an uncast column and a non-blob value aborts the process.
///
/// # Errors
/// [`LibsqlError::CorruptRow`] when the stored bytes are not UTF-8. This crate
/// is the only writer of these columns and writes `String`s, so a failure here
/// is real corruption, surfaced rather than lossily coerced.
pub(crate) fn blob_text(row: &Row, idx: i32, column: &str) -> Result<Option<String>, LibsqlError> {
    let Some(bytes) = row.get::<Option<Vec<u8>>>(idx)? else {
        return Ok(None);
    };
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| LibsqlError::CorruptRow(format!("{column} is not valid UTF-8: {e}")))
}
