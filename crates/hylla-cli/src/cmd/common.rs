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
use hylla_config::{Cascade, DataDirs, PathProvenance, ResolvedPath, resolve_data_dirs};
use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;

/// Built-in defaults, least-specific layer of every cascade this crate
/// builds. Deliberately MINIMAL — only `gdd.wal_dir`.
///
/// No `storage.db_path` default (persistence ruling, SPEC §14.3): every
/// on-disk corpus/settings/blob location resolves through
/// [`resolve_data_dirs`], rooted at the platform `app_data_dir` (or a
/// `data_dir`/`HYLLA_DATA_DIR` override), never the caller's cwd — an explicit
/// `storage.db_path` override still wins for the corpus db, but there is no
/// baked-in `.hylla/…` fallback silently created under `pwd`.
///
/// `gdd.wal_dir` stays here (SPEC §6.7.6): it is the durable home the
/// server-owned GDD edit-session WAL recovers from on startup and [`Cascade`]
/// requires a defaulted key (missing = fail-loud). It is resolved lazily by
/// [`resolve_gdd_wal_dir`] and materialized only on first WAL append, so the
/// cwd-relative default never touches disk on a fresh install that never
/// edits. Keeping just this one key is the smallest integration consistent
/// with the empty-storage-default model.
const DEFAULT_CONFIG_TOML: &str = "[gdd]\nwal_dir = \".hylla/gdd-wal\"\n";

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

/// Resolves the full [`DataDirs`] set (corpus db, settings db, blob root)
/// from `config_path`'s cascade, feeding NO Tauri base (`None`) — the CLI is
/// the non-Tauri edge, so the root is an explicit `data_dir`/`HYLLA_DATA_DIR`
/// override or the platform default (SPEC §14.3). Every subcommand routes
/// its locations through this one call, so `serve`/`ingest`/`debrief`/
/// `config show` can never disagree about where state lives.
pub fn resolve_dirs(config_path: Option<&Utf8Path>) -> anyhow::Result<DataDirs> {
    let cascade = build_cascade(config_path)?;
    resolve_data_dirs(&cascade, None).context("resolve hylla data directories")
}

/// Opens a [`LibsqlStorage`] against an already-resolved corpus-db path,
/// creating the schema if this is a fresh database. The `:memory:` sentinel
/// ([`PathProvenance::Memory`]) opens the no-Docker in-process tier; any
/// other value opens (creating if absent) that on-disk path, first ensuring
/// its parent directory exists.
pub async fn open_corpus_storage(corpus: &ResolvedPath) -> anyhow::Result<LibsqlStorage> {
    let storage = if corpus.provenance == PathProvenance::Memory {
        LibsqlStorage::open_in_memory()
            .await
            .context("open in-memory libsql storage")?
    } else {
        if let Some(parent) = corpus.path.parent()
            && !parent.as_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create parent directory for db path {}", corpus.path))?;
        }
        LibsqlStorage::open_local(corpus.path.as_str())
            .await
            .with_context(|| format!("open libsql storage at {}", corpus.path))?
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

/// Convenience for subcommands that need only the corpus store (`serve`,
/// `debrief`): resolves [`DataDirs`] from `config_path` and opens its
/// corpus db. `ingest` instead calls [`resolve_dirs`] +
/// [`open_corpus_storage`] directly so it can also reach `blobs`.
pub async fn open_storage(config_path: Option<&Utf8Path>) -> anyhow::Result<LibsqlStorage> {
    let dirs = resolve_dirs(config_path)?;
    open_corpus_storage(&dirs.corpus_db).await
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
