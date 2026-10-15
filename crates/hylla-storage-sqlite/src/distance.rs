//! `hylla_vec_cos_distance(a, b)`: the cosine distance exact vector search
//! ranks by, registered on every connection a store opens.
//!
//! Stock SQLite has no vector type, so an embedding is a BLOB of its
//! components' little-endian `f32` bytes and the distance is this function.

use rusqlite::Connection;
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::ValueRef;
use thiserror::Error;

/// The SQL name of the distance function.
pub(crate) const COS_DISTANCE_FN: &str = "hylla_vec_cos_distance";

/// Why the distance function refused its arguments.
///
/// Every one of these is a malformed vector. Answering NULL instead would
/// rank the row last and return it, so a corrupt embedding would look like a
/// poor match rather than stop the search.
///
/// SQLite carries a function's failure to the statement as text only, so a
/// caller of the statement sees this rendered inside the driver's error and
/// cannot match on the variant.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum CosDistanceError {
    /// An argument was not a BLOB.
    #[error("{COS_DISTANCE_FN} argument {argument} is {found}, not a BLOB of f32 components")]
    NotABlob {
        /// Zero-based argument position.
        argument: usize,
        /// The SQLite storage class it carried instead.
        found: &'static str,
    },
    /// A BLOB whose length is not a whole number of `f32` components.
    #[error(
        "{COS_DISTANCE_FN} argument {argument} is {bytes} bytes, not a whole number of 4-byte \
         f32 components"
    )]
    Ragged {
        /// Zero-based argument position.
        argument: usize,
        /// The BLOB's length.
        bytes: usize,
    },
    /// The two vectors have different widths.
    #[error("{COS_DISTANCE_FN} was given vectors of {left} and {right} components")]
    WidthMismatch {
        /// Components in the first argument.
        left: usize,
        /// Components in the second argument.
        right: usize,
    },
}

/// Registers [`COS_DISTANCE_FN`] on `conn`.
///
/// Direct-only: SQLite then refuses the function inside an index, view,
/// trigger, CHECK or generated column, so no schema can come to depend on a
/// function only this adapter registers. A database whose schema named one
/// would be unreadable, or misread, by every other SQLite.
///
/// # Errors
/// The driver's error if SQLite refuses the registration.
pub(crate) fn register(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        COS_DISTANCE_FN,
        2,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_DIRECTONLY,
        |ctx| {
            let left = blob_argument(ctx, 0)?;
            let right = blob_argument(ctx, 1)?;
            cos_distance(left, right).map_err(user_error)
        },
    )
}

fn blob_argument<'a>(ctx: &'a Context<'_>, argument: usize) -> rusqlite::Result<&'a [u8]> {
    let found = match ctx.get_raw(argument) {
        ValueRef::Blob(bytes) => return Ok(bytes),
        ValueRef::Null => "NULL",
        ValueRef::Integer(_) => "an INTEGER",
        ValueRef::Real(_) => "a REAL",
        ValueRef::Text(_) => "TEXT",
    };
    Err(user_error(CosDistanceError::NotABlob { argument, found }))
}

fn user_error(error: CosDistanceError) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(Box::new(error))
}

/// Cosine distance, `1 - cos(angle)`, between two vectors stored as
/// little-endian `f32` bytes: `0` for the same direction, `1` for orthogonal,
/// `2` for opposite.
///
/// `None` when either vector has zero magnitude: cosine needs a direction on
/// both sides, and a number here would rank a vector that has none.
///
/// Components widen to `f64` before they are multiplied. An `f32` product
/// underflows to zero for components near `1e-23`, which would give a vector
/// that does have a direction a zero magnitude.
///
/// # Errors
/// [`CosDistanceError::Ragged`] for a BLOB that is not whole components;
/// [`CosDistanceError::WidthMismatch`] for vectors of different widths.
pub(crate) fn cos_distance(left: &[u8], right: &[u8]) -> Result<Option<f64>, CosDistanceError> {
    let left = components(0, left)?;
    let right = components(1, right)?;
    if left.len() != right.len() {
        return Err(CosDistanceError::WidthMismatch {
            left: left.len(),
            right: right.len(),
        });
    }

    Ok(distance(left.iter().zip(right).map(|(l, r)| {
        (f32::from_le_bytes(*l), f32::from_le_bytes(*r))
    })))
}

/// The one cosine formula every score is worked by: in SQL through
/// [`cos_distance`], and in hand through [`vector_score`], so a vector scored
/// before it is saved scores exactly as the scan will score it.
fn distance(pairs: impl Iterator<Item = (f32, f32)>) -> Option<f64> {
    let (mut dot, mut left_norm, mut right_norm) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (l, r) in pairs {
        let (l, r) = (f64::from(l), f64::from(r));
        dot += l * r;
        left_norm += l * l;
        right_norm += r * r;
    }
    if left_norm == 0.0 || right_norm == 0.0 {
        return None;
    }
    Some(1.0 - dot / (left_norm * right_norm).sqrt())
}

/// A hit's score from its distance: cosine similarity, so score order and
/// distance order agree. No distance (a vector with no direction) scores
/// worst.
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn score_of(distance: Option<f64>) -> f32 {
    distance.map_or(0.0, |d| (1.0 - d) as f32)
}

/// The score an exact vector scan gives `piece` against `query`, worked
/// without the store, bit for bit as the scan works it.
///
/// # Errors
/// [`SqliteError::EmbeddingDimensionMismatch`](crate::SqliteError::EmbeddingDimensionMismatch)
/// when the widths differ, as the scan refuses them.
pub fn vector_score(query: &[f32], piece: &[f32]) -> Result<f32, crate::SqliteError> {
    if query.len() != piece.len() {
        return Err(crate::SqliteError::EmbeddingDimensionMismatch {
            expected: query.len(),
            actual: piece.len(),
        });
    }
    Ok(score_of(distance(
        query.iter().copied().zip(piece.iter().copied()),
    )))
}

/// A stored vector as its 4-byte components, refusing a trailing part of one.
fn components(argument: usize, blob: &[u8]) -> Result<&[[u8; 4]], CosDistanceError> {
    match blob.as_chunks::<4>() {
        (whole, []) => Ok(whole),
        _ => Err(CosDistanceError::Ragged {
            argument,
            bytes: blob.len(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(vector: &[f32]) -> Vec<u8> {
        vector.iter().flat_map(|c| c.to_le_bytes()).collect()
    }

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open");
        register(&conn).expect("register");
        conn
    }

    fn sql_distance(conn: &Connection, left: &[f32], right: &[f32]) -> Option<f64> {
        conn.query_row(
            &format!("SELECT {COS_DISTANCE_FN}(?1, ?2)"),
            (bytes(left), bytes(right)),
            |row| row.get(0),
        )
        .expect("distance")
    }

    #[test]
    fn known_angles_give_their_distances() {
        let conn = conn();
        let d =
            |l: &[f32], r: &[f32]| sql_distance(&conn, l, r).expect("a direction on both sides");
        assert!(d(&[1.0, 0.0], &[3.0, 0.0]).abs() < 1e-12, "same direction");
        assert!(
            (d(&[1.0, 0.0], &[0.0, 5.0]) - 1.0).abs() < 1e-12,
            "orthogonal"
        );
        assert!(
            (d(&[1.0, 0.0], &[-2.0, 0.0]) - 2.0).abs() < 1e-12,
            "opposite"
        );
        let diagonal = d(&[1.0, 0.0], &[1.0, 1.0]);
        assert!(
            (diagonal - (1.0 - std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-12,
            "45 degrees: {diagonal}"
        );
    }

    /// A zero-magnitude operand on either side is NULL, never a number that
    /// would rank the row.
    #[test]
    fn a_zero_magnitude_operand_is_null_on_either_side() {
        let conn = conn();
        assert_eq!(sql_distance(&conn, &[0.0, 0.0], &[1.0, 0.0]), None);
        assert_eq!(sql_distance(&conn, &[1.0, 0.0], &[0.0, 0.0]), None);
        assert_eq!(sql_distance(&conn, &[0.0, -0.0], &[-0.0, 0.0]), None);
        // The control: the same call with a direction on both sides is a number.
        assert!(sql_distance(&conn, &[1.0, 0.0], &[1.0, 0.0]).is_some());

        // SQLite also stores a NaN result as NULL, so the SQL reads above pass
        // whether the rule exists or the division merely produced NaN. The
        // function itself is asked, where the two differ.
        let zero = bytes(&[0.0, 0.0]);
        let unit = bytes(&[1.0, 0.0]);
        assert_eq!(cos_distance(&zero, &unit), Ok(None));
        assert_eq!(cos_distance(&unit, &zero), Ok(None));
        assert_eq!(cos_distance(&zero, &zero), Ok(None));
    }

    /// Components small enough that an `f32` product is zero still have a
    /// direction, and so a distance.
    #[test]
    fn a_tiny_vector_keeps_its_direction() {
        let tiny = 1.0e-30_f32;
        assert_eq!(tiny * tiny, 0.0, "precondition: the f32 product underflows");
        let conn = conn();
        let same = sql_distance(&conn, &[tiny, 0.0], &[tiny, 0.0]).expect("a direction");
        assert!(same.abs() < 1e-12, "{same}");
        let orthogonal = sql_distance(&conn, &[tiny, 0.0], &[0.0, tiny]).expect("a direction");
        assert!((orthogonal - 1.0).abs() < 1e-12, "{orthogonal}");
    }

    /// Cosine worked wholly in `f32`: the formula a second, drifting copy
    /// would most likely be. It exists so the test below can show its inputs
    /// tell such a copy apart from the store's own.
    #[allow(clippy::cast_possible_truncation)]
    fn f32_score(query: &[f32], piece: &[f32]) -> f32 {
        let (mut dot, mut left, mut right) = (0.0_f32, 0.0_f32, 0.0_f32);
        for (l, r) in query.iter().zip(piece) {
            dot += l * r;
            left += l * l;
            right += r * r;
        }
        dot / (left.sqrt() * right.sqrt())
    }

    /// A score worked in hand is the scan's own, bit for bit, on vectors whose
    /// cosine comes out differently in `f32` arithmetic: a second formula that
    /// drifted from the store's would fail here.
    #[test]
    fn a_score_in_hand_is_the_scans_own_bit_for_bit() {
        let conn = conn();
        for (query, piece) in [
            (vec![0.0_f32, 0.0, 1.0], vec![1.0_f32, 1.0, 2.0]),
            (vec![0.0_f32, 0.0, 1.0], vec![2.0_f32, 1.0, 1.0]),
            (vec![1.0_f32, 1.0, 1.0, 0.0], vec![0.0_f32, 2.0, 1.0, 1.0]),
        ] {
            let scan = score_of(sql_distance(&conn, &query, &piece));
            let in_hand = vector_score(&query, &piece).expect("one width");
            assert_ne!(
                f32_score(&query, &piece).to_bits(),
                scan.to_bits(),
                "precondition: {query:?} and {piece:?} score differently in f32 arithmetic"
            );
            assert_eq!(
                in_hand.to_bits(),
                scan.to_bits(),
                "{query:?} against {piece:?}: in hand {in_hand}, scan {scan}"
            );
        }
    }

    #[test]
    fn a_malformed_vector_is_refused_by_type() {
        let one = bytes(&[1.0]);
        let two = bytes(&[1.0, 0.0]);
        assert_eq!(
            cos_distance(&one, &two),
            Err(CosDistanceError::WidthMismatch { left: 1, right: 2 })
        );
        assert_eq!(
            cos_distance(&one[..3], &one),
            Err(CosDistanceError::Ragged {
                argument: 0,
                bytes: 3
            })
        );
        assert_eq!(
            cos_distance(&one, &[0, 0, 128, 63, 0]),
            Err(CosDistanceError::Ragged {
                argument: 1,
                bytes: 5
            })
        );
        // The control: whole vectors of one width are answered.
        assert_eq!(cos_distance(&one, &one), Ok(Some(0.0)));
    }

    /// Through SQL a malformed operand fails the statement; it is never
    /// answered NULL. SQLite carries a function's failure as text only, so
    /// the statement's error is checked against the refusal's own rendering.
    #[test]
    fn a_malformed_operand_fails_the_statement_and_names_the_refusal() {
        let conn = conn();
        let one = "X'0000803F'";
        let two = "X'0000803F00000000'";

        for (sql, wanted) in [
            (
                format!("SELECT {COS_DISTANCE_FN}(NULL, {one})"),
                CosDistanceError::NotABlob {
                    argument: 0,
                    found: "NULL",
                },
            ),
            (
                format!("SELECT {COS_DISTANCE_FN}({one}, '[1.0]')"),
                CosDistanceError::NotABlob {
                    argument: 1,
                    found: "TEXT",
                },
            ),
            (
                format!("SELECT {COS_DISTANCE_FN}({one}, 1.0)"),
                CosDistanceError::NotABlob {
                    argument: 1,
                    found: "a REAL",
                },
            ),
            (
                format!("SELECT {COS_DISTANCE_FN}(1, {one})"),
                CosDistanceError::NotABlob {
                    argument: 0,
                    found: "an INTEGER",
                },
            ),
            (
                format!("SELECT {COS_DISTANCE_FN}({one}, X'0000803F00')"),
                CosDistanceError::Ragged {
                    argument: 1,
                    bytes: 5,
                },
            ),
            (
                format!("SELECT {COS_DISTANCE_FN}({one}, {two})"),
                CosDistanceError::WidthMismatch { left: 1, right: 2 },
            ),
        ] {
            let error = conn
                .query_row(&sql, [], |row| row.get::<_, Option<f64>>(0))
                .expect_err("a malformed operand is refused");
            let rendered = error.to_string();
            assert!(
                rendered.contains(&wanted.to_string()),
                "{sql}: {rendered:?} does not carry {wanted}"
            );
        }
    }

    /// No schema object can name the function, so no database can come to need
    /// this adapter in order to be read.
    #[test]
    fn the_function_is_refused_inside_a_schema() {
        let conn = conn();
        conn.execute_batch("CREATE TABLE t (v BLOB NOT NULL)")
            .expect("table");
        for ddl in [
            format!("CREATE INDEX t_idx ON t ({COS_DISTANCE_FN}(v, X'0000803F'))"),
            format!(
                "CREATE TABLE u (v BLOB CHECK ({COS_DISTANCE_FN}(v, X'0000803F') < 1)); \
                 INSERT INTO u VALUES (X'0000803F')"
            ),
            format!(
                "CREATE VIEW w AS SELECT {COS_DISTANCE_FN}(v, X'0000803F') AS d FROM t; \
                 SELECT d FROM w"
            ),
        ] {
            assert!(
                conn.execute_batch(&ddl).is_err(),
                "SQLite accepted the function in a schema: {ddl}"
            );
        }
        // The control: the same expression at the top level runs.
        conn.execute_batch(&format!(
            "INSERT INTO t VALUES (X'0000803F'); SELECT {COS_DISTANCE_FN}(v, X'0000803F') FROM t"
        ))
        .expect("top-level use is allowed");
    }

    /// A store that did not register the function has none: nothing else in
    /// the engine answers to the name.
    #[test]
    fn an_unregistered_connection_has_no_such_function() {
        let conn = Connection::open_in_memory().expect("open");
        assert!(
            conn.query_row(
                &format!("SELECT {COS_DISTANCE_FN}(X'0000803F', X'0000803F')"),
                [],
                |row| row.get::<_, Option<f64>>(0),
            )
            .is_err()
        );
    }
}
