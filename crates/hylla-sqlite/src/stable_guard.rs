//! Refuse a foreign build's migration before a writable database open.

use std::path::{Path, PathBuf};

/// Installed-build marker, beside the stable databases.
pub const MARKER_NAME: &str = ".hylla-stable-build";

/// Identity is supplied by the compiler, never by the process environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildIdentity {
    pub commit: String,
    pub profile: String,
    pub dirty: bool,
}

impl BuildIdentity {
    pub fn compiled() -> Self {
        Self {
            commit: env!("HYLLA_BUILD_COMMIT").to_owned(),
            profile: env!("HYLLA_BUILD_PROFILE").to_owned(),
            dirty: env!("HYLLA_BUILD_DIRTY") != "clean",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let lines: Vec<_> = text.lines().collect();
        if lines.len() != 4
            || lines[0] != "hylla-stable-build-v1"
            || lines[1].is_empty()
            || lines[2].is_empty()
        {
            return None;
        }
        let dirty = match lines[3] {
            "clean" => false,
            "dirty" => true,
            _ => return None,
        };
        Some(Self {
            commit: lines[1].to_owned(),
            profile: lines[2].to_owned(),
            dirty,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GuardError {
    #[error("cannot inspect stable migration marker {path}: {source}")]
    MarkerIo {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid stable migration marker {path}; refusing database open")]
    InvalidMarker { path: PathBuf },
    #[error("cannot inspect database {path} before migration: {source}")]
    Database {
        path: PathBuf,
        source: rusqlite::Error,
    },
    #[error(
        "database {database} needs migration from schema {found} to {supported}, but installed-build marker {marker} names {installed_commit} ({installed_profile}); this build has no migration permission"
    )]
    MigrationRefused {
        database: PathBuf,
        marker: PathBuf,
        found: i64,
        supported: i64,
        installed_commit: String,
        installed_profile: String,
    },
}

/// Check the resolved database location, including a symlinked file's real parent.
/// Unmarked folders keep their existing migration policy.
pub fn preflight(database: &Path, supported: i64) -> Result<(), GuardError> {
    preflight_as(database, supported, &BuildIdentity::compiled())
}

fn preflight_as(database: &Path, supported: i64, build: &BuildIdentity) -> Result<(), GuardError> {
    let resolved = match std::fs::canonicalize(database) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => database.to_path_buf(),
        Err(source) => {
            return Err(GuardError::MarkerIo {
                path: database.to_path_buf(),
                source,
            });
        }
    };
    let marker = resolved
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(MARKER_NAME);
    let text = match std::fs::read_to_string(&marker) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(GuardError::MarkerIo {
                path: marker,
                source,
            });
        }
    };
    let installed = BuildIdentity::parse(&text).ok_or_else(|| GuardError::InvalidMarker {
        path: marker.clone(),
    })?;
    let found = if resolved.exists() {
        let conn = rusqlite::Connection::open_with_flags(
            &resolved,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|source| GuardError::Database {
            path: resolved.clone(),
            source,
        })?;
        conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .map_err(|source| GuardError::Database {
                path: resolved.clone(),
                source,
            })?
    } else {
        0
    };
    if found < supported && (build.dirty || installed.dirty || *build != installed) {
        return Err(GuardError::MigrationRefused {
            database: resolved,
            marker,
            found,
            supported,
            installed_commit: installed.commit,
            installed_profile: installed.profile,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_foreign_build_can_use_a_current_schema_without_changing_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("audit.db");
        let conn = rusqlite::Connection::open(&database).unwrap();
        conn.execute_batch("PRAGMA user_version = 7;").unwrap();
        drop(conn);
        std::fs::write(
            dir.path().join(MARKER_NAME),
            "hylla-stable-build-v1\ninstalled\nrelease\nclean\n",
        ).unwrap();
        let before = std::fs::read(&database).unwrap();
        let foreign = BuildIdentity { commit: "foreign".into(), profile: "debug".into(), dirty: true };
        preflight_as(&database, 7, &foreign).unwrap();
        assert_eq!(std::fs::read(&database).unwrap(), before);
    }

    #[test]
    fn an_unmarked_folder_keeps_existing_migration_permission() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("audit.db");
        let foreign = BuildIdentity { commit: "foreign".into(), profile: "debug".into(), dirty: true };
        preflight_as(&database, 7, &foreign).unwrap();
        assert!(!database.exists());
    }

    #[test]
    fn dirty_same_commit_cannot_migrate_but_clean_match_can() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("audit.db");
        std::fs::write(
            dir.path().join(MARKER_NAME),
            "hylla-stable-build-v1\ncommit\nrelease\nclean\n",
        )
        .unwrap();
        let mut identity = BuildIdentity {
            commit: "commit".into(),
            profile: "release".into(),
            dirty: true,
        };
        assert!(matches!(
            preflight_as(&database, 1, &identity),
            Err(GuardError::MigrationRefused { .. })
        ));
        assert!(!database.exists());
        identity.dirty = false;
        preflight_as(&database, 1, &identity).unwrap();
    }
}
