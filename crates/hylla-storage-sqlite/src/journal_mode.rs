//! Why an open left a corpus file in its old journal mode.
//!
//! The corpus opener switches the file to write-ahead-log mode, and the
//! switch writes the file's header. Three things can stop it without making
//! the file unusable: a rival's lock, a file or folder this process may not
//! write, and SQLite keeping another mode. Each leaves an open that worked
//! before the opener switched, so the open goes on and reports the reason.

use rusqlite::ffi::{SQLITE_CANTOPEN, SQLITE_READONLY, SQLITE_READONLY_DIRECTORY};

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
///
/// Only three exact codes mean this process may not write the file or its
/// folder: plain `SQLITE_READONLY` for a file whose bits refuse a write,
/// `SQLITE_READONLY_DIRECTORY` for a folder that refuses the side file, and
/// plain `SQLITE_CANTOPEN` for a side file that cannot be made, as on a
/// read-only mount. The rest of both families (a moved or recovering file, a
/// lock that cannot be taken, a path that is a folder) are faults.
pub(crate) fn sort_switch(
    outcome: Result<(), SqliteError>,
) -> Result<Option<SwitchMissed>, SqliteError> {
    match outcome {
        Ok(()) => Ok(None),
        Err(SqliteError::WriteContentionUndeclared { source, .. }) => {
            Ok(Some(SwitchMissed::Locked(source)))
        }
        Err(SqliteError::Backend(source))
            if source.code().is_some_and(|code| {
                matches!(
                    code.extended,
                    SQLITE_READONLY | SQLITE_READONLY_DIRECTORY | SQLITE_CANTOPEN
                )
            }) =>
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
        let cases: [(&str, Attempt, &str, Option<&str>); 18] = [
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
                "a side file that cannot be made",
                || Err(SqliteError::Backend(backend(14))),
                "truncate",
                Some("CannotWrite"),
            ),
            (
                "a file being recovered (READONLY_RECOVERY)",
                || Err(SqliteError::Backend(backend(264))),
                "delete",
                Some("Err"),
            ),
            (
                "a lock that cannot be taken (READONLY_CANTLOCK)",
                || Err(SqliteError::Backend(backend(520))),
                "delete",
                Some("Err"),
            ),
            (
                "a hot journal left behind (READONLY_ROLLBACK)",
                || Err(SqliteError::Backend(backend(776))),
                "delete",
                Some("Err"),
            ),
            (
                "a file moved while open (READONLY_DBMOVED)",
                || Err(SqliteError::Backend(backend(1032))),
                "delete",
                Some("Err"),
            ),
            (
                "no temporary folder (CANTOPEN_NOTEMPDIR)",
                || Err(SqliteError::Backend(backend(270))),
                "delete",
                Some("Err"),
            ),
            (
                "a path that is a folder (CANTOPEN_ISDIR)",
                || Err(SqliteError::Backend(backend(526))),
                "delete",
                Some("Err"),
            ),
            (
                "a path with no full form (CANTOPEN_FULLPATH)",
                || Err(SqliteError::Backend(backend(782))),
                "delete",
                Some("Err"),
            ),
            (
                "a log left unclean (CANTOPEN_DIRTYWAL)",
                || Err(SqliteError::Backend(backend(1294))),
                "delete",
                Some("Err"),
            ),
            (
                "a link where a file must be (CANTOPEN_SYMLINK)",
                || Err(SqliteError::Backend(backend(1550))),
                "delete",
                Some("Err"),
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
