//! `hylla data migrate` + the startup legacy-data warning (SPEC §14.3
//! "migration path for existing `.hylla/` dirs").
//!
//! The persistence rewrite moved Hylla's on-disk state off the old
//! cwd-relative `./.hylla/db.sqlite3` + `./.hylla/blobs/` layout and onto the
//! platform `app_data_dir` root resolved by `hylla-config` (see
//! [`crate::cmd::common::resolve_dirs`]). This module is the one-way bridge:
//!
//! - [`warn_if_legacy_present`] — every-command startup probe. Fires a single
//!   stderr warning EXACTLY when the 3-way condition holds (default corpus-db
//!   location, a legacy db present, the new target still absent); silent in
//!   every other case so a migrated / overridden / fresh install says nothing.
//! - [`run`] (`hylla data migrate`) — byte-identical copy of the legacy corpus
//!   db + blob tree into the resolved [`hylla_config::DataDirs`] locations. The
//!   source is left INTACT (copy, never move); a second run refuses loudly with
//!   a typed [`MigrateError::TargetExists`] and a non-zero exit rather than
//!   overwriting.
//!
//! No `thiserror` here (it is not a `hylla-cli` dependency and this crate is
//! the bin edge): [`MigrateError`] is hand-rolled `std::error::Error` so it
//! still round-trips through `anyhow` with a working `source()` chain and stays
//! `downcast_ref`-able by callers/tests.

use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::cmd::common;

/// The legacy directory name (relative to the process cwd) the pre-persistence
/// build wrote its state into.
const LEGACY_DIR: &str = ".hylla";
/// The legacy corpus-db filename inside [`LEGACY_DIR`].
const LEGACY_DB_FILE: &str = "db.sqlite3";
/// The legacy content-addressed blob subdirectory inside [`LEGACY_DIR`].
const LEGACY_BLOBS_DIR: &str = "blobs";

/// The `data` subcommand tree. A single-variant enum today (`migrate`) rather
/// than a bare struct — a future `data prune`/`data verify` action lands here
/// without reshaping the CLI surface.
#[derive(Debug, clap::Subcommand)]
pub enum DataAction {
    /// Copies a legacy `./.hylla/` corpus db + blob tree into the resolved
    /// platform data directory (source left intact; refuses if a target db
    /// already exists).
    Migrate,
}

/// `hylla data migrate`'s typed result: the exact source→target paths and the
/// byte/file counts copied, so a scripting harness can assert the move landed
/// (and `--json`-snapshot the shape).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct MigrateReport {
    /// Absolute legacy corpus-db path that was read (`./.hylla/db.sqlite3`).
    pub corpus_db_from: String,
    /// Resolved target corpus-db path it was copied to.
    pub corpus_db_to: String,
    /// Byte length of the copied corpus db (identical on both sides).
    pub corpus_db_bytes: u64,
    /// Absolute legacy blob-tree root that was read (`./.hylla/blobs`).
    pub blobs_from: String,
    /// Resolved target blob-tree root it was copied into.
    pub blobs_to: String,
    /// Number of blob files copied (0 when the legacy tree was absent/empty).
    pub blobs_copied: usize,
    /// Total bytes copied across all blob files.
    pub blob_bytes: u64,
}

/// Why a migration refused to proceed, or which copy step failed.
///
/// Hand-rolled (no `thiserror` dep at this bin edge) but a full
/// `std::error::Error`: [`MigrateError::Copy`] exposes its underlying
/// [`std::io::Error`] via [`Error::source`], and every variant survives an
/// `anyhow` wrap `downcast_ref`-able (see the module tests).
#[derive(Debug)]
pub enum MigrateError {
    /// The target corpus db already exists — migration is one-way and never
    /// overwrites, so this is the loud refusal a *second* `data migrate` hits.
    TargetExists {
        /// The resolved target path that already exists.
        target: Utf8PathBuf,
    },
    /// No legacy database was found at the expected `./.hylla/db.sqlite3`, so
    /// there is nothing to migrate (distinct from "already migrated").
    NothingToMigrate {
        /// The legacy path that was probed and found absent.
        legacy: Utf8PathBuf,
    },
    /// The resolved corpus db is the `:memory:` sentinel — an ephemeral
    /// in-process db has no on-disk location to migrate into.
    MemoryTarget,
    /// A filesystem copy step failed; carries which artifact + both paths.
    Copy {
        /// Human tag for the artifact being copied (`corpus db` / `blob`).
        what: &'static str,
        /// Source path of the failed copy.
        from: Utf8PathBuf,
        /// Destination path of the failed copy.
        to: Utf8PathBuf,
        /// The underlying I/O failure (kept as the error `source`).
        source: std::io::Error,
    },
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrateError::TargetExists { target } => write!(
                f,
                "target corpus db `{target}` already exists; refusing to overwrite \
                 (migration is one-way, the legacy source is left intact)"
            ),
            MigrateError::NothingToMigrate { legacy } => {
                write!(
                    f,
                    "no legacy database found at `{legacy}`; nothing to migrate"
                )
            }
            MigrateError::MemoryTarget => write!(
                f,
                "resolved corpus db is the in-memory `:memory:` sentinel; \
                 there is no on-disk target to migrate into"
            ),
            MigrateError::Copy { what, from, to, .. } => {
                write!(f, "copying {what} from `{from}` to `{to}` failed")
            }
        }
    }
}

impl std::error::Error for MigrateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MigrateError::Copy { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Runs a `data` action against the cascade rooted at `config_path`.
///
/// `Migrate` resolves the [`hylla_config::DataDirs`] (the sole path authority),
/// derives the legacy `./.hylla/` root from the process cwd, and delegates to
/// [`migrate_from`]. The typed [`MigrateError`] is widened into `anyhow` while
/// staying `downcast_ref`-able; any resulting `Err` propagates to `main.rs`'s
/// non-zero exit.
///
/// # Errors
/// Config-cascade / data-dir resolution failures, cwd read failure, or any
/// [`MigrateError`] (target exists, nothing to migrate, `:memory:` target, or
/// a copy I/O failure).
pub fn run(config_path: Option<&Utf8Path>, action: DataAction) -> anyhow::Result<MigrateReport> {
    match action {
        DataAction::Migrate => {
            let dirs = common::resolve_dirs(config_path)?;
            let legacy_root = cwd_legacy_root()?;
            Ok(migrate_from(&legacy_root, &dirs)?)
        }
    }
}

/// Copies the legacy corpus db + blob tree under `legacy_root` into the
/// resolved `dirs`, byte-for-byte, leaving the source untouched.
///
/// Refusal precedence (all fail-loud, none overwrite): `:memory:` target →
/// [`MigrateError::MemoryTarget`]; missing legacy db →
/// [`MigrateError::NothingToMigrate`]; pre-existing target db →
/// [`MigrateError::TargetExists`]. Target parent dirs are created as needed. A
/// legacy blob tree that is absent copies zero files (not an error) — a db
/// without blobs is valid.
///
/// Split from [`run`] so the migration logic is drivable in tests against
/// tempdir roots without touching the real cwd or platform data dir.
fn migrate_from(
    legacy_root: &Utf8Path,
    dirs: &hylla_config::DataDirs,
) -> Result<MigrateReport, MigrateError> {
    // `:memory:` has no on-disk destination — refuse before touching the fs.
    if dirs.corpus_db.provenance == hylla_config::PathProvenance::Memory {
        return Err(MigrateError::MemoryTarget);
    }

    let legacy_db = legacy_root.join(LEGACY_DB_FILE);
    let legacy_blobs = legacy_root.join(LEGACY_BLOBS_DIR);
    let target_db = &dirs.corpus_db.path;
    let target_blobs = &dirs.blobs.path;

    if !legacy_db.is_file() {
        return Err(MigrateError::NothingToMigrate { legacy: legacy_db });
    }
    // Second-run guard: an existing target is never clobbered.
    if target_db.exists() {
        return Err(MigrateError::TargetExists {
            target: target_db.clone(),
        });
    }

    // Corpus db: ensure the target parent exists, then a byte-identical copy.
    if let Some(parent) = target_db.parent()
        && !parent.as_str().is_empty()
    {
        create_dir_all(parent, "corpus db", &legacy_db, target_db)?;
    }
    let corpus_db_bytes =
        std::fs::copy(&legacy_db, target_db).map_err(|source| MigrateError::Copy {
            what: "corpus db",
            from: legacy_db.clone(),
            to: target_db.clone(),
            source,
        })?;

    // Blob tree: recursive byte-identical copy; absent legacy tree = 0 files.
    let mut blobs_copied = 0usize;
    let mut blob_bytes = 0u64;
    if legacy_blobs.is_dir() {
        create_dir_all(target_blobs, "blob", &legacy_blobs, target_blobs)?;
        copy_tree(
            &legacy_blobs,
            target_blobs,
            &mut blobs_copied,
            &mut blob_bytes,
        )?;
    }

    Ok(MigrateReport {
        corpus_db_from: legacy_db.to_string(),
        corpus_db_to: target_db.to_string(),
        corpus_db_bytes,
        blobs_from: legacy_blobs.to_string(),
        blobs_to: target_blobs.to_string(),
        blobs_copied,
        blob_bytes,
    })
}

/// `create_dir_all` wrapped into a typed [`MigrateError::Copy`] on failure.
fn create_dir_all(
    dir: &Utf8Path,
    what: &'static str,
    from: &Utf8Path,
    to: &Utf8Path,
) -> Result<(), MigrateError> {
    std::fs::create_dir_all(dir).map_err(|source| MigrateError::Copy {
        what,
        from: from.to_owned(),
        to: to.to_owned(),
        source,
    })
}

/// Recursively copies every file under `from` into `to` (byte-identical),
/// accumulating the file count and total bytes. Subdirectories are recreated;
/// files are `fs::copy`d. Any I/O failure surfaces as [`MigrateError::Copy`].
fn copy_tree(
    from: &Utf8Path,
    to: &Utf8Path,
    count: &mut usize,
    bytes: &mut u64,
) -> Result<(), MigrateError> {
    let entries = from.read_dir_utf8().map_err(|source| MigrateError::Copy {
        what: "blob",
        from: from.to_owned(),
        to: to.to_owned(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| MigrateError::Copy {
            what: "blob",
            from: from.to_owned(),
            to: to.to_owned(),
            source,
        })?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let file_type = entry.file_type().map_err(|source| MigrateError::Copy {
            what: "blob",
            from: src.to_owned(),
            to: dst.clone(),
            source,
        })?;
        if file_type.is_dir() {
            create_dir_all(&dst, "blob", src, &dst)?;
            copy_tree(src, &dst, count, bytes)?;
        } else {
            let n = std::fs::copy(src, &dst).map_err(|source| MigrateError::Copy {
                what: "blob",
                from: src.to_owned(),
                to: dst.clone(),
                source,
            })?;
            *count += 1;
            *bytes += n;
        }
    }
    Ok(())
}

/// The absolute `./.hylla` root under the process cwd, as UTF-8.
///
/// # Errors
/// A cwd read failure, or a non-UTF-8 cwd (Hylla paths are `camino`/UTF-8 end
/// to end — a lossy conversion would be a silent path corruption).
fn cwd_legacy_root() -> anyhow::Result<Utf8PathBuf> {
    let cwd = std::env::current_dir()?;
    let cwd = Utf8PathBuf::from_path_buf(cwd)
        .map_err(|p| anyhow::anyhow!("current directory is not valid UTF-8: {}", p.display()))?;
    Ok(cwd.join(LEGACY_DIR))
}

/// Startup probe: emits ONE stderr warning naming both the legacy path and the
/// resolved target (plus the `hylla data migrate` hint) EXACTLY when the 3-way
/// condition holds, and is silent otherwise (SPEC §14.3).
///
/// The three conjuncts (see [`legacy_warning`]): the corpus db resolved to its
/// DEFAULT under-root location (no `storage.db_path` override / `:memory:`), a
/// legacy `./.hylla/db.sqlite3` is present, and the resolved target db is still
/// absent. Called for every subcommand from [`crate::cmd::run`].
///
/// Best-effort and non-fatal: this is advisory only, so a data-dir resolution
/// failure or a non-UTF-8 cwd returns silently — the actual subcommand still
/// surfaces that same failure loudly through its own path, so swallowing it
/// here neither hides nor duplicates the real error. Writes to stderr only,
/// preserving `serve`'s stdout protocol purity.
pub fn warn_if_legacy_present(config_path: Option<&Utf8Path>) {
    // Advisory probe: resolution failures belong to the real command, not here.
    let Ok(dirs) = common::resolve_dirs(config_path) else {
        return;
    };
    let Ok(legacy_root) = cwd_legacy_root() else {
        return;
    };
    if let Some(msg) = legacy_warning(&dirs, &legacy_root) {
        eprintln!("{msg}");
    }
}

/// Pure predicate behind [`warn_if_legacy_present`]: returns the warning text
/// when the 3-way migration condition holds, else `None`.
///
/// Conjuncts: (1) `dirs.corpus_db` is the default under-root location
/// ([`hylla_config::PathProvenance::UnderRoot`] — an explicit `storage.db_path`
/// override or the `:memory:` sentinel opts OUT); (2) a legacy
/// `<legacy_root>/db.sqlite3` file exists; (3) the resolved target db does not
/// yet exist. Filesystem-driven but injectable (`legacy_root` + the resolved
/// `dirs`) so the exact 3-way behavior is unit-testable without a real cwd.
fn legacy_warning(dirs: &hylla_config::DataDirs, legacy_root: &Utf8Path) -> Option<String> {
    if dirs.corpus_db.provenance != hylla_config::PathProvenance::UnderRoot {
        return None;
    }
    let legacy_db = legacy_root.join(LEGACY_DB_FILE);
    if !legacy_db.is_file() {
        return None;
    }
    if dirs.corpus_db.path.exists() {
        return None;
    }
    Some(format!(
        "warning: legacy Hylla data found at `{legacy_db}` but the current data location \
         `{target}` is empty; run `hylla data migrate` to copy it across \
         (the legacy source is left intact)",
        target = dirs.corpus_db.path,
    ))
}

#[cfg(test)]
mod tests {
    use hylla_config::{DataDirs, PathProvenance, ResolvedPath};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Build a [`DataDirs`] rooted at `root` with the DEFAULT under-root corpus
    /// db (the provenance the 3-way warning and migration target both key on).
    fn dirs_under(root: &Utf8Path) -> DataDirs {
        let under = |p: Utf8PathBuf| ResolvedPath {
            path: p,
            provenance: PathProvenance::UnderRoot,
        };
        DataDirs {
            root: under(root.to_owned()),
            corpus_db: under(root.join("hylla.db")),
            settings_db: under(root.join("settings.db")),
            blobs: under(root.join("blobs")),
        }
    }

    /// Materialize a legacy `.hylla/` fixture: `db.sqlite3` with `db_bytes`,
    /// plus `blobs/<name>` for each `(name, bytes)`. Returns the legacy root.
    fn legacy_fixture(base: &Utf8Path, db_bytes: &[u8], blobs: &[(&str, &[u8])]) -> Utf8PathBuf {
        let root = base.join(LEGACY_DIR);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(LEGACY_DB_FILE), db_bytes).unwrap();
        if !blobs.is_empty() {
            let blob_dir = root.join(LEGACY_BLOBS_DIR);
            std::fs::create_dir_all(&blob_dir).unwrap();
            for (name, bytes) in blobs {
                std::fs::write(blob_dir.join(name), bytes).unwrap();
            }
        }
        root
    }

    fn utf8_tmp() -> (tempfile::TempDir, Utf8PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
        (tmp, base)
    }

    /// (a) A fixture `.hylla/` migrates to a byte-identical db copy + full blob
    /// tree; the legacy source is left INTACT (copy, not move).
    #[test]
    fn migrate_copies_db_and_blobs_byte_identical_source_intact() {
        let (_l, legacy_base) = utf8_tmp();
        let (_t, target_base) = utf8_tmp();
        let db_bytes: &[u8] = b"SQLite format 3\0legacy-corpus-payload";
        let legacy_root = legacy_fixture(
            &legacy_base,
            db_bytes,
            &[("aaaa", b"blob-one"), ("bbbb", b"blob-two-longer")],
        );
        let dirs = dirs_under(&target_base.join("io.hylla.app-dev"));

        let report = migrate_from(&legacy_root, &dirs).expect("migrate");

        // Target db is byte-identical to the source.
        let copied = std::fs::read(&dirs.corpus_db.path).unwrap();
        assert_eq!(copied, db_bytes);
        assert_eq!(report.corpus_db_bytes, db_bytes.len() as u64);
        // Blob tree copied byte-identical.
        assert_eq!(report.blobs_copied, 2);
        assert_eq!(
            report.blob_bytes,
            (b"blob-one".len() + b"blob-two-longer".len()) as u64
        );
        assert_eq!(
            std::fs::read(dirs.blobs.path.join("aaaa")).unwrap(),
            b"blob-one"
        );
        assert_eq!(
            std::fs::read(dirs.blobs.path.join("bbbb")).unwrap(),
            b"blob-two-longer"
        );
        // Source untouched.
        assert!(legacy_root.join(LEGACY_DB_FILE).is_file());
        assert_eq!(
            std::fs::read(legacy_root.join(LEGACY_DB_FILE)).unwrap(),
            db_bytes
        );
        assert!(legacy_root.join(LEGACY_BLOBS_DIR).join("aaaa").is_file());
    }

    /// A missing legacy blob tree copies zero files (a db without blobs is
    /// valid), and nested blob subdirectories are copied recursively.
    #[test]
    fn migrate_handles_absent_and_nested_blob_trees() {
        // Absent blob tree.
        let (_l, legacy_base) = utf8_tmp();
        let (_t, target_base) = utf8_tmp();
        let legacy_root = legacy_fixture(&legacy_base, b"db", &[]);
        let dirs = dirs_under(&target_base.join("root"));
        let report = migrate_from(&legacy_root, &dirs).expect("migrate no blobs");
        assert_eq!(report.blobs_copied, 0);
        assert_eq!(report.blob_bytes, 0);

        // Nested blob subdirectory.
        let (_l2, legacy_base2) = utf8_tmp();
        let (_t2, target_base2) = utf8_tmp();
        let legacy_root2 = legacy_base2.join(LEGACY_DIR);
        std::fs::create_dir_all(legacy_root2.join(LEGACY_BLOBS_DIR).join("ab")).unwrap();
        std::fs::write(legacy_root2.join(LEGACY_DB_FILE), b"db2").unwrap();
        std::fs::write(
            legacy_root2.join(LEGACY_BLOBS_DIR).join("ab").join("cd"),
            b"nested",
        )
        .unwrap();
        let dirs2 = dirs_under(&target_base2.join("root"));
        let report2 = migrate_from(&legacy_root2, &dirs2).expect("migrate nested");
        assert_eq!(report2.blobs_copied, 1);
        assert_eq!(
            std::fs::read(dirs2.blobs.path.join("ab").join("cd")).unwrap(),
            b"nested"
        );
    }

    /// (b) A second migrate refuses with the typed [`MigrateError::TargetExists`]
    /// (a real run would exit non-zero) and leaves the first copy untouched.
    #[test]
    fn second_migrate_refuses_typed_without_clobbering() {
        let (_l, legacy_base) = utf8_tmp();
        let (_t, target_base) = utf8_tmp();
        let legacy_root = legacy_fixture(&legacy_base, b"first-payload", &[]);
        let dirs = dirs_under(&target_base.join("root"));

        migrate_from(&legacy_root, &dirs).expect("first migrate");
        // Mutate the legacy db so a (wrongful) overwrite would be observable.
        std::fs::write(
            legacy_root.join(LEGACY_DB_FILE),
            b"second-payload-DIFFERENT",
        )
        .unwrap();

        let err = migrate_from(&legacy_root, &dirs).expect_err("second migrate refuses");
        assert!(
            matches!(err, MigrateError::TargetExists { ref target } if *target == dirs.corpus_db.path)
        );
        // Target still holds the first payload — no clobber.
        assert_eq!(
            std::fs::read(&dirs.corpus_db.path).unwrap(),
            b"first-payload"
        );
    }

    /// The typed refuse error survives an `anyhow` wrap `downcast_ref`-able
    /// (what `run` returns to `main.rs`).
    #[test]
    fn target_exists_error_is_downcastable_through_anyhow() {
        let err: anyhow::Error = MigrateError::TargetExists {
            target: Utf8PathBuf::from("/x/hylla.db"),
        }
        .into();
        assert!(err.downcast_ref::<MigrateError>().is_some());
    }

    /// A migrate with no legacy db is a typed `NothingToMigrate`, not a silent
    /// empty success.
    #[test]
    fn migrate_without_legacy_db_is_nothing_to_migrate() {
        let (_l, legacy_base) = utf8_tmp();
        let (_t, target_base) = utf8_tmp();
        let legacy_root = legacy_base.join(LEGACY_DIR); // never created
        let dirs = dirs_under(&target_base.join("root"));
        let err = migrate_from(&legacy_root, &dirs).expect_err("nothing to migrate");
        assert!(matches!(err, MigrateError::NothingToMigrate { .. }));
    }

    /// A `:memory:` corpus target has no on-disk destination — refuse loudly.
    #[test]
    fn migrate_into_memory_sentinel_refuses() {
        let (_l, legacy_base) = utf8_tmp();
        let legacy_root = legacy_fixture(&legacy_base, b"db", &[]);
        let mut dirs = dirs_under(Utf8Path::new("/root"));
        dirs.corpus_db = ResolvedPath {
            path: Utf8PathBuf::from(":memory:"),
            provenance: PathProvenance::Memory,
        };
        let err = migrate_from(&legacy_root, &dirs).expect_err("memory refuses");
        assert!(matches!(err, MigrateError::MemoryTarget));
    }

    /// (c) The startup warning fires EXACTLY on the 3-way condition: default
    /// under-root provenance ∧ legacy db present ∧ target absent.
    #[test]
    fn warning_fires_only_on_the_three_way_condition() {
        let (_l, legacy_base) = utf8_tmp();
        let (_t, target_base) = utf8_tmp();
        let legacy_root = legacy_fixture(&legacy_base, b"db", &[]);
        let dirs = dirs_under(&target_base.join("root")); // target does not exist yet

        // All three hold → warning naming both paths + the hint.
        let msg = legacy_warning(&dirs, &legacy_root).expect("3-way holds → warns");
        assert!(msg.contains(legacy_root.join(LEGACY_DB_FILE).as_str()));
        assert!(msg.contains(dirs.corpus_db.path.as_str()));
        assert!(msg.contains("hylla data migrate"));
    }

    /// Each conjunct individually falsified → silent (no warning).
    #[test]
    fn warning_is_silent_when_any_conjunct_fails() {
        let (_l, legacy_base) = utf8_tmp();
        let (_t, target_base) = utf8_tmp();
        let legacy_root = legacy_fixture(&legacy_base, b"db", &[]);

        // (1) Non-default provenance (storage.db_path override) → silent.
        let mut overridden = dirs_under(&target_base.join("root"));
        overridden.corpus_db.provenance =
            PathProvenance::DbPathOverride(hylla_config::Provenance::Default);
        assert!(legacy_warning(&overridden, &legacy_root).is_none());

        // (2) No legacy db present → silent.
        let (_e, empty_base) = utf8_tmp();
        let empty_legacy = empty_base.join(LEGACY_DIR);
        let dirs = dirs_under(&target_base.join("root"));
        assert!(legacy_warning(&dirs, &empty_legacy).is_none());

        // (3) Target already exists → silent (already migrated).
        let (_t2, target_base2) = utf8_tmp();
        let dirs2 = dirs_under(&target_base2.join("root"));
        std::fs::create_dir_all(dirs2.corpus_db.path.parent().unwrap()).unwrap();
        std::fs::write(&dirs2.corpus_db.path, b"already-here").unwrap();
        assert!(legacy_warning(&dirs2, &legacy_root).is_none());
    }
}
