//! Shared plumbing every subcommand needs: resolving the layered config
//! cascade and opening the one storage backend the CLI currently supports
//! (embedded libsql via `hylla-storage-libsql` — SPEC "embedded backend =
//! libsql now" ruling).
//!
//! Centralized here rather than duplicated per `cmd::*` module because
//! `serve`, `ingest`, `debrief`, and `config show` all need the exact same
//! "which config file, which db path" resolution — drift between them would
//! mean e.g. `hylla serve` and `hylla ingest` silently pointing at different
//! databases.
//!
//! Every fallible step here returns `anyhow::Result` (this whole crate is
//! the bin edge — nothing outside `hylla-cli` consumes its error types —
//! per the project's "thiserror for libraries, anyhow at bin edges" rule):
//! `hylla_config::ConfigError`/`hylla_storage_libsql::LibsqlError` are already
//! typed at their own crate boundary, and `anyhow::Context` layers a
//! human-readable "what were we doing" string on top without discarding the
//! underlying typed error (still reachable via `anyhow::Error::downcast_ref`
//! for anything that needs to branch on it, e.g. this module's own tests).

use anyhow::Context;
use camino::Utf8Path;
use hylla_config::Cascade;
use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;

/// Built-in defaults, least-specific layer of every cascade this crate
/// builds. `storage.db_path` (`":memory:"` = the no-Docker, nothing-persisted
/// fast tier tests use) and `gdd.wal_dir` (the durable home the server-owned
/// GDD edit-session WAL recovers from on startup, SPEC §6.7.6) are the keys
/// the CLI reads.
const DEFAULT_CONFIG_TOML: &str =
    "[storage]\ndb_path = \".hylla/db.sqlite3\"\n[gdd]\nwal_dir = \".hylla/gdd-wal\"\n";

/// Builds the standard three-layer cascade (built-in defaults < an optional
/// `--config` TOML file < the process environment) every subcommand shares.
pub fn build_cascade(config_path: Option<&Utf8Path>) -> anyhow::Result<Cascade> {
    Cascade::standard(DEFAULT_CONFIG_TOML, config_path).context("resolve hylla config cascade")
}

/// Resolves `gdd.wal_dir` — the durable home the server-owned GDD
/// edit-session WAL lives in and recovers from on startup (SPEC §6.7.6). The
/// directory is NOT created here: bage creates it lazily on first WAL append
/// and `HyllaServer::recover_gdd` tolerates its absence, so a fresh install
/// that never edits never materializes it.
pub fn resolve_gdd_wal_dir(config_path: Option<&Utf8Path>) -> anyhow::Result<String> {
    let cascade = build_cascade(config_path)?;
    let wal_dir: hylla_config::Resolved<String> = cascade
        .resolve("gdd.wal_dir")
        .context("resolve gdd.wal_dir")?;
    Ok(wal_dir.value)
}

/// Resolves `storage.db_path` from `config_path`'s cascade and opens a
/// [`LibsqlStorage`] against it, creating the schema if this is a fresh
/// database. `":memory:"` opens the no-Docker in-process tier; any other
/// value opens (creating if absent) that on-disk path, first ensuring its
/// parent directory exists (the default `.hylla/db.sqlite3` path is
/// relative to a directory the CLI does not otherwise guarantee exists).
pub async fn open_storage(config_path: Option<&Utf8Path>) -> anyhow::Result<LibsqlStorage> {
    let cascade = build_cascade(config_path)?;
    let db_path: hylla_config::Resolved<String> = cascade
        .resolve("storage.db_path")
        .context("resolve storage.db_path")?;

    let storage = if db_path.value == ":memory:" {
        LibsqlStorage::open_in_memory()
            .await
            .context("open in-memory libsql storage")?
    } else {
        if let Some(parent) = std::path::Path::new(&db_path.value).parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("create parent directory for db path {}", db_path.value)
            })?;
        }
        LibsqlStorage::open_local(&db_path.value)
            .await
            .with_context(|| format!("open libsql storage at {}", db_path.value))?
    };
    // Fully-qualified `Storage::ensure_schema` (not `storage.ensure_schema()`)
    // so this always resolves to the `hylla_storage::Storage` trait method
    // rather than risking a future inherent method of the same name on a
    // different backend silently shadowing it — the exact ambiguity that
    // once left this call site's `nodes_fts` table uncreated (see
    // `hylla_storage_libsql::schema`'s `ensure_schema` doc comment for the
    // full history). `LibsqlStorage`'s own inherent `ensure_schema` now runs
    // the identical DDL, so this is defense-in-depth rather than the sole
    // fix.
    Storage::ensure_schema(&storage)
        .await
        .context("ensure storage schema")?;
    Ok(storage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn opens_an_in_memory_storage_when_db_path_is_the_memory_sentinel() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[storage]\ndb_path = \":memory:\"\n").unwrap();

        // Opening + ensure_schema succeeding is the load-bearing proof: an
        // in-memory db was created and its schema initialized.
        open_storage(Some(&path))
            .await
            .expect("open in-memory storage");
    }

    #[tokio::test]
    async fn opens_an_on_disk_storage_creating_its_parent_directory() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config_path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(
            &config_path,
            format!(
                "[storage]\ndb_path = {:?}\n",
                db_path.to_str().expect("utf8 tempdir path")
            ),
        )
        .unwrap();

        open_storage(Some(&config_path))
            .await
            .expect("open on-disk storage, creating its parent dir");
        assert!(db_path.parent().unwrap().is_dir());
    }
}
