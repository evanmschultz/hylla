//! The one door a change of a stored format goes through.
//!
//! A store states each upgrade as a pair: a probe that only reads and says
//! whether the file needs the upgrade, and an apply that writes. The apply
//! takes an [`UpgradeLeave`], and in a build without the `raw` feature only
//! [`guarded`] makes one, so a function that asks for it runs only inside a
//! [`guarded`] call, after that call's probe. The leave does not prove which probe ran: a store
//! passes its own.

use std::ops::Deref;

use rusqlite::Connection;

/// What a probe read. A probe writes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe<D> {
    /// The file is in this build's format; nothing is to be written.
    Current,
    /// The file needs the apply, which is handed what the probe found.
    Due(D),
}

/// Leave to change a stored format, lent to one apply for one call.
///
/// The field is private and the type is neither `Clone` nor `Default`, so a
/// store can only receive one from [`guarded`].
#[derive(Debug)]
pub struct UpgradeLeave {
    _made_by_the_guard: (),
}

impl UpgradeLeave {
    /// A leave for a test that runs one step alone, on a file it made itself.
    /// It exists only in this crate's tests and in a build with the `raw`
    /// feature, which only dev-dependencies switch on.
    #[cfg(any(test, feature = "raw"))]
    #[doc(hidden)]
    #[must_use]
    pub fn for_test() -> Self {
        Self {
            _made_by_the_guard: (),
        }
    }
}

/// Runs `probe` on `conn`, and `apply` only when it answers [`Probe::Due`].
///
/// A file the probe finds current is left exactly as it was: no statement but
/// the probe's own reads runs on it here.
///
/// # Errors
/// Whatever `probe` or `apply` fails with, unchanged. A failed probe runs no
/// apply.
pub fn guarded<C, D, E>(
    conn: C,
    probe: impl FnOnce(&Connection) -> Result<Probe<D>, E>,
    apply: impl FnOnce(C, D, &UpgradeLeave) -> Result<(), E>,
) -> Result<(), E>
where
    C: Deref<Target = Connection>,
{
    match probe(&conn)? {
        Probe::Current => Ok(()),
        Probe::Due(found) => apply(
            conn,
            found,
            &UpgradeLeave {
                _made_by_the_guard: (),
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA user_version", (), |row| row.get(0))
            .expect("the version")
    }

    fn probe_below_two(conn: &Connection) -> Result<Probe<i64>, rusqlite::Error> {
        let found = version(conn);
        Ok(if found < 2 {
            Probe::Due(found)
        } else {
            Probe::Current
        })
    }

    #[test]
    fn a_due_file_gets_the_apply_with_what_the_probe_found() {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch("PRAGMA user_version = 1")
            .expect("stamp");
        guarded(&conn, probe_below_two, |conn, found, _leave| {
            assert_eq!(found, 1);
            conn.execute_batch("PRAGMA user_version = 2")
        })
        .expect("upgrade");
        assert_eq!(version(&conn), 2);
    }

    #[test]
    fn a_current_file_never_reaches_the_apply() {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch("PRAGMA user_version = 2")
            .expect("stamp");
        guarded(&conn, probe_below_two, |_, _, _| {
            panic!("the apply ran on a current file")
        })
        .expect("nothing to do");
        assert_eq!(version(&conn), 2);
    }

    #[test]
    fn a_failed_probe_runs_no_apply() {
        let conn = Connection::open_in_memory().expect("open");
        let refused = guarded(
            &conn,
            |_| Err::<Probe<()>, _>(rusqlite::Error::InvalidQuery),
            |_, (), _| panic!("the apply ran after a failed probe"),
        );
        assert!(matches!(refused, Err(rusqlite::Error::InvalidQuery)));
    }
}
