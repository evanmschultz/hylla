//! Why an open left a corpus file in its old journal mode.
//!
//! The corpus opener switches the file to write-ahead-log mode, and the
//! switch writes the file's header. Three things can stop it without making
//! the file unusable: a rival's lock, a file or folder this process may not
//! write, and SQLite keeping another mode. Each leaves an open that worked
//! before the opener switched, so the open goes on and reports the reason.

use rusqlite::ffi::{SQLITE_CANTOPEN, SQLITE_READONLY};

use crate::{BackendError, SqliteError};

/// Why an open left the file in its old journal mode. The open itself
/// worked; the next open tries the switch again.
#[derive(Debug, thiserror::Error)]
pub enum JournalModeKept {
    /// Another process held a lock on the file, and the switch needs the file
    /// to itself for a moment.
    #[error(
        "another process holds a lock on {database}, so it stays in its {mode} journal mode \
         until a later open: {source}"
    )]
    Locked {
        /// The database file.
        database: String,
        /// The journal mode the file kept.
        mode: String,
        /// The lock failure SQLite reported.
        #[source]
        source: BackendError,
    },
    /// This process may not write the file or its folder, so it cannot change
    /// the file's mode; reads go on as before.
    #[error(
        "{database} or its folder cannot be written by this process, so it stays in its {mode} \
         journal mode: {source}"
    )]
    CannotWrite {
        /// The database file.
        database: String,
        /// The journal mode the file kept.
        mode: String,
        /// The failure SQLite reported.
        #[source]
        source: BackendError,
    },
    /// SQLite kept another mode when asked for write-ahead logging.
    #[error("SQLite kept {database} in its {mode} journal mode instead of write-ahead logging")]
    Refused {
        /// The database file.
        database: String,
        /// The journal mode the file kept.
        mode: String,
    },
}

/// What stopped a switch that the open may go on without.
#[derive(Debug)]
pub(crate) enum SwitchMissed {
    Locked(BackendError),
    CannotWrite(BackendError),
    Refused,
}

/// Sorts the switch's outcome: `Ok(None)` it ran, `Ok(Some)` the open may
/// go on in the old mode, `Err` fails the open (a file a newer build wrote,
/// among others).
pub(crate) fn sort_switch(
    outcome: Result<(), SqliteError>,
) -> Result<Option<SwitchMissed>, SqliteError> {
    match outcome {
        Ok(()) => Ok(None),
        Err(SqliteError::WriteContentionUndeclared { source, .. }) => {
            Ok(Some(SwitchMissed::Locked(source)))
        }
        Err(SqliteError::Backend(source))
            if source
                .code()
                .is_some_and(|code| matches!(code.primary, SQLITE_READONLY | SQLITE_CANTOPEN)) =>
        {
            Ok(Some(SwitchMissed::CannotWrite(source)))
        }
        Err(SqliteError::WriteAheadLogRefused { .. }) => Ok(Some(SwitchMissed::Refused)),
        Err(other) => Err(other),
    }
}

/// What the open reports once the file's `mode` is read back after the
/// switch: nothing while the file is in write-ahead-log mode, whatever the
/// attempt met, else why it is not.
pub(crate) fn kept(
    missed: Option<SwitchMissed>,
    database: &str,
    mode: String,
) -> Option<JournalModeKept> {
    if mode == "wal" {
        return None;
    }
    let database = database.to_owned();
    Some(match missed {
        Some(SwitchMissed::Locked(source)) => JournalModeKept::Locked {
            database,
            mode,
            source,
        },
        Some(SwitchMissed::CannotWrite(source)) => JournalModeKept::CannotWrite {
            database,
            mode,
            source,
        },
        Some(SwitchMissed::Refused) | None => JournalModeKept::Refused { database, mode },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(code: i32) -> BackendError {
        let SqliteError::Backend(source) = SqliteError::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            None,
        )) else {
            panic!("a driver failure seals as a backend error");
        };
        source
    }

    fn locked() -> SqliteError {
        SqliteError::WriteContentionUndeclared {
            database: "hylla.db".to_owned(),
            source: backend(5),
        }
    }

    /// The report follows the mode the file is in after the attempt, never the
    /// attempt alone: a file in write-ahead-log mode is never reported kept.
    #[test]
    fn the_report_follows_the_mode_read_back() {
        type Attempt = fn() -> Result<(), SqliteError>;
        let cases: [(&str, Attempt, &str, Option<&str>); 9] = [
            ("switched", || Ok(()), "wal", None),
            (
                "a lock, yet the file is in wal",
                || Err(locked()),
                "wal",
                None,
            ),
            ("a lock", || Err(locked()), "delete", Some("Locked")),
            (
                "a read-only file",
                || Err(SqliteError::Backend(backend(8))),
                "delete",
                Some("CannotWrite"),
            ),
            (
                "a read-only folder",
                || Err(SqliteError::Backend(backend(1544))),
                "delete",
                Some("CannotWrite"),
            ),
            (
                "no side file",
                || Err(SqliteError::Backend(backend(14))),
                "truncate",
                Some("CannotWrite"),
            ),
            (
                "refused",
                || {
                    Err(SqliteError::WriteAheadLogRefused {
                        database: "hylla.db".to_owned(),
                        kept: "delete".to_owned(),
                    })
                },
                "delete",
                Some("Refused"),
            ),
            (
                "switched, yet the file reads otherwise",
                || Ok(()),
                "delete",
                Some("Refused"),
            ),
            (
                "a refusal of the file itself",
                || Err(SqliteError::Backend(backend(11))),
                "delete",
                Some("Err"),
            ),
        ];
        for (case, attempt, mode, want) in cases {
            let got = match sort_switch(attempt()) {
                Err(_) => Some("Err"),
                Ok(missed) => kept(missed, "hylla.db", mode.to_owned()).map(|kept| match kept {
                    JournalModeKept::Locked { .. } => "Locked",
                    JournalModeKept::CannotWrite { .. } => "CannotWrite",
                    JournalModeKept::Refused { .. } => "Refused",
                }),
            };
            assert_eq!(got, want, "{case}");
        }
    }

    /// A lock's report names the rival's lock and the mode kept, never an
    /// undeclared policy.
    #[test]
    fn a_kept_mode_names_the_lock_not_the_policy() {
        let report = kept(
            sort_switch(Err(locked())).expect("a lock is kept"),
            "hylla.db",
            "delete".to_owned(),
        )
        .expect("kept")
        .to_string();
        assert!(
            report.contains("another process holds a lock on hylla.db"),
            "{report}"
        );
        assert!(report.contains("delete journal mode"), "{report}");
        assert!(!report.contains("configure_write_contention"), "{report}");
    }
}
