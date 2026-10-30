//! The one form every Hylla database stores a time in: RFC 3339, UTC, with
//! milliseconds, always 24 characters, e.g. `2026-10-09T23:12:40.503Z`.
//!
//! One fixed width is what lets SQLite order and compare stored times as text:
//! for every year from 0000 to 9999, text order is time order. A time outside
//! those years has no such form and is refused, never widened.
//!
//! Rust writes through [`format()`],[`format_ms`] and [`now`]; SQL writes
//! through [`SQL_NOW`] and [`crate::utc_from_ms_sql`], which SQLite renders in the same
//! shape (a test holds the two together). Anything read back is checked by
//! [`parse`] or [`parse_ms`], which accept this exact shape and nothing else.

use ::time::format_description::BorrowedFormatItem;
use ::time::macros::format_description;
use ::time::{Duration, OffsetDateTime, UtcOffset};

/// The stored shape. `[year]` pads to four digits; the year range check in
/// [`format()`] keeps it from ever carrying a sign or a fifth digit.
const FORM: &[BorrowedFormatItem<'static>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");

/// The length of every stored time.
pub const LEN: usize = 24;

/// SQLite's own rendering of the current instant in the stored shape. `%f` is
/// seconds with three decimals.
pub const SQL_NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// The earliest storable instant, 0000-01-01T00:00:00.000Z, in epoch millis.
pub const MIN_MS: i64 = -62_167_219_200_000;

/// The latest storable instant, 9999-12-31T23:59:59.999Z, in epoch millis.
pub const MAX_MS: i64 = 253_402_300_799_999;

/// Why a time could not be stored or read back.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TimeError {
    /// The instant lies outside the years 0000 to 9999.
    #[error("{0} is outside the years 0000 to 9999, which is all a stored time can hold")]
    OutOfRange(String),
    /// Stored text that is not exactly the one stored shape.
    #[error(
        "stored time {0:?} is not RFC 3339 UTC with milliseconds \
         (like 2026-10-09T23:12:40.503Z)"
    )]
    NotStoredForm(String),
}

/// `at` in the stored shape, after converting it to UTC and dropping anything
/// finer than a millisecond.
///
/// # Errors
/// [`TimeError::OutOfRange`] outside the years 0000 to 9999.
pub fn format(at: OffsetDateTime) -> Result<String, TimeError> {
    // `checked_`: an instant late on 9999-12-31 at a negative offset lies in
    // year 10000 in UTC, which `to_offset` would panic on rather than refuse.
    let Some(utc) = at.checked_to_offset(UtcOffset::UTC) else {
        return Err(TimeError::OutOfRange(at.to_string()));
    };
    if !(0..=9999).contains(&utc.year()) {
        return Err(TimeError::OutOfRange(utc.to_string()));
    }
    utc.format(FORM)
        .map_err(|_| TimeError::OutOfRange(utc.to_string()))
}

/// `ms` milliseconds after the Unix epoch, in the stored shape.
///
/// # Errors
/// [`TimeError::OutOfRange`] outside [`MIN_MS`]..=[`MAX_MS`].
pub fn format_ms(ms: i64) -> Result<String, TimeError> {
    if !(MIN_MS..=MAX_MS).contains(&ms) {
        return Err(TimeError::OutOfRange(format!(
            "{ms} ms after the Unix epoch"
        )));
    }
    format(OffsetDateTime::UNIX_EPOCH + Duration::milliseconds(ms))
}

/// The current instant in the stored shape.
///
/// # Errors
/// [`TimeError::OutOfRange`] if the system clock reads outside the years
/// 0000 to 9999.
pub fn now() -> Result<String, TimeError> {
    format(OffsetDateTime::now_utc())
}

/// Reads a stored time.
///
/// # Errors
/// [`TimeError::NotStoredForm`] for anything but the exact stored shape.
pub fn parse(text: &str) -> Result<OffsetDateTime, TimeError> {
    let wrong = || TimeError::NotStoredForm(text.to_owned());
    if text.len() != LEN {
        return Err(wrong());
    }
    ::time::PrimitiveDateTime::parse(text, FORM)
        .map(|at| at.assume_utc())
        .map_err(|_| wrong())
}

/// Reads a stored time as milliseconds after the Unix epoch.
///
/// # Errors
/// [`TimeError::NotStoredForm`] for anything but the exact stored shape.
pub fn parse_ms(text: &str) -> Result<i64, TimeError> {
    let at = parse(text)?;
    // Four-digit years keep this inside i64 by many orders of magnitude.
    i64::try_from((at - OffsetDateTime::UNIX_EPOCH).whole_milliseconds())
        .map_err(|_| TimeError::NotStoredForm(text.to_owned()))
}

/// SQL rendering the epoch-millisecond integer expression `$expr` (a string
/// literal) in the stored shape, for a migration converting a millisecond
/// column in place. SQLite rounds `expr / 1000.0` back to whole milliseconds,
/// so no millisecond is lost. It does NOT refuse a value outside
/// [`utc::MIN_MS`]..=[`utc::MAX_MS`] (year -1 renders as `-001-…`, still 24
/// characters), so a migration checks the range before it converts. A macro
/// so a frozen migration can carry it in a `concat!` constant.
///
/// [`utc::MIN_MS`]: crate::utc::MIN_MS
/// [`utc::MAX_MS`]: crate::utc::MAX_MS
#[macro_export]
macro_rules! utc_from_ms_sql {
    ($expr:literal) => {
        concat!(
            "strftime('%Y-%m-%dT%H:%M:%fZ', (",
            $expr,
            ") / 1000.0, 'unixepoch')"
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_stored_as_utc_with_three_fraction_digits() {
        let at = ::time::macros::datetime!(2026-10-09 23:12:40.503_987 +02:00);
        assert_eq!(format(at).unwrap(), "2026-10-09T21:12:40.503Z");
        assert_eq!(format_ms(0).unwrap(), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_ms(1).unwrap(), "1970-01-01T00:00:00.001Z");
        assert_eq!(format_ms(MIN_MS).unwrap(), "0000-01-01T00:00:00.000Z");
        assert_eq!(format_ms(MAX_MS).unwrap(), "9999-12-31T23:59:59.999Z");
        assert_eq!(now().unwrap().len(), LEN);
    }

    #[test]
    fn a_time_outside_four_digit_years_is_refused() {
        assert!(matches!(
            format_ms(MIN_MS - 1),
            Err(TimeError::OutOfRange(_))
        ));
        assert!(matches!(
            format_ms(MAX_MS + 1),
            Err(TimeError::OutOfRange(_))
        ));
        assert!(matches!(format_ms(i64::MIN), Err(TimeError::OutOfRange(_))));
    }

    /// `format`'s own year check, not `format_ms`'s: an instant handed in as a
    /// date, at the edges of the four-digit years and across them by offset.
    #[test]
    fn format_refuses_an_instant_outside_four_digit_years() {
        use ::time::macros::datetime;
        assert_eq!(
            format(datetime!(0000-01-01 00:00:00.000 UTC)).unwrap(),
            "0000-01-01T00:00:00.000Z"
        );
        assert_eq!(
            format(datetime!(9999-12-31 23:59:59.999 UTC)).unwrap(),
            "9999-12-31T23:59:59.999Z"
        );
        for outside in [
            datetime!(-0001-12-31 23:59:59.999 UTC),
            datetime!(-9999-01-01 00:00 UTC),
            // Year 0 locally, year -1 in UTC.
            datetime!(0000-01-01 00:30 +01:00),
            // Year 9999 locally, year 10000 in UTC.
            datetime!(9999-12-31 23:30 -01:00),
        ] {
            assert!(
                matches!(format(outside), Err(TimeError::OutOfRange(_))),
                "{outside} was formatted"
            );
        }
    }

    #[test]
    fn only_the_stored_shape_reads_back() {
        for ms in [MIN_MS, -1, 0, 1, 1_760_051_560_503, MAX_MS] {
            assert_eq!(parse_ms(&format_ms(ms).unwrap()).unwrap(), ms);
        }
        for bad in [
            "2026-10-09T23:12:40Z",
            "2026-10-09T23:12:40.5Z",
            "2026-10-09T23:12:40.503+00:00",
            "2026-10-09 23:12:40.503Z",
            "2026-10-09T23:12:40.503123Z",
            "2026-13-09T23:12:40.503Z",
            "1760051560503",
            "-001-12-31T23:59:59.999Z",
            "",
        ] {
            assert!(
                matches!(parse(bad), Err(TimeError::NotStoredForm(_))),
                "{bad:?} was accepted"
            );
        }
    }

    /// Text order is time order, which is what lets SQL compare stored times.
    #[test]
    fn text_order_is_time_order() {
        let ms = [
            MIN_MS,
            -86_400_001,
            -1,
            0,
            9,
            10,
            999,
            1_000,
            1_760_051_560_503,
            MAX_MS,
        ];
        let texts: Vec<String> = ms.iter().map(|&m| format_ms(m).unwrap()).collect();
        let mut sorted = texts.clone();
        sorted.sort();
        assert_eq!(sorted, texts);
    }

    /// SQLite renders the same shape as Rust, for the clock and for a
    /// millisecond column, so a time written from SQL reads back here.
    #[test]
    fn sqlite_writes_the_same_shape() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let sql_now: String = conn
            .query_row(&format!("SELECT {SQL_NOW}"), (), |row| row.get(0))
            .unwrap();
        parse(&sql_now).unwrap();
        let select = concat!("SELECT ", crate::utc_from_ms_sql!("?1"));
        for ms in [MIN_MS, -1, 0, 1, 7, 999, 1_001, 1_760_051_560_503, MAX_MS] {
            let from_sql: String = conn.query_row(select, [ms], |row| row.get(0)).unwrap();
            assert_eq!(from_sql, format_ms(ms).unwrap(), "{ms}");
        }
        // Why a migration checks the range first: SQLite renders year -1 in
        // 24 characters, so neither NULL nor a length CHECK would catch it.
        let below: String = conn
            .query_row(select, [MIN_MS - 1], |row| row.get(0))
            .unwrap();
        assert_eq!(below, "-001-12-31T23:59:59.999Z");
    }
}
