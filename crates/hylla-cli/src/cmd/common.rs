//! Shared plumbing every subcommand needs: resolving the layered config
//! cascade and opening the one storage backend the CLI currently supports
//! (embedded libsql via `hylla-storage-libsql` — SPEC "embedded backend =
//! libsql now" ruling).
//!
//! Centralized here rather than duplicated per `cmd::*` module because
//! `serve`, `ingest`, `skill`, and `config show` all need the exact same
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
use hylla_config::{
    Cascade, DataDirs, Layer, PathProvenance, ResolvedPath, WEIGHTS_DEFAULTS_TOML, WeightsConfig,
    resolve_data_dirs, resolve_git_identity, resolve_weights_config,
};
use hylla_mcp::{CommitIdentity, TrustGate};
use hylla_settings::SettingsDb;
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

/// Builds the shared cascade every subcommand uses: built-in defaults (this
/// crate's [`DEFAULT_CONFIG_TOML`] + `hylla-config`'s [`WEIGHTS_DEFAULTS_TOML`],
/// disjoint keys, folded as ONE conceptual defaults layer) < an optional
/// `--config` TOML file < the process environment.
///
/// The weights defaults live IN this shared cascade (not a private one built at
/// resolve time) precisely so `--config`/env override the rerank tuning through
/// the exact same precedence as every other key — `hylla serve` reads the
/// operator's `[weights]` values, not silent compiled-in constants, and
/// `config show` reports them alongside everything else. `resolve_weights_config`
/// would otherwise fail-loud `MissingKey` since `DEFAULT_CONFIG_TOML` carries
/// only `gdd.wal_dir`.
pub fn build_cascade(config_path: Option<&Utf8Path>) -> anyhow::Result<Cascade> {
    let mut cascade = Cascade::new();
    cascade
        .push(Layer::defaults(DEFAULT_CONFIG_TOML).context("build the built-in defaults layer")?);
    cascade
        .push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).context("build the weights defaults layer")?);
    if let Some(path) = config_path {
        cascade.push(Layer::from_file(path).context("load the --config TOML layer")?);
    }
    cascade.push(Layer::from_env());
    Ok(cascade)
}

/// Resolves the five weighted-graph rerank tuning parameters (SPEC §14.4) from
/// the shared cascade, fail-loud + provenance-tracked (out-of-domain / missing /
/// non-numeric = typed `ConfigError`, never a silent clamp). `hylla serve`
/// injects the result into `HyllaServer::with_weights` so the served rank uses
/// the operator's tuning rather than the crate's compiled-in fallback.
pub fn resolve_weights(config_path: Option<&Utf8Path>) -> anyhow::Result<WeightsConfig> {
    let cascade = build_cascade(config_path)?;
    resolve_weights_config(&cascade).context("resolve weighted-graph rerank tuning")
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

/// Resolves the OPTIONAL git commit identity (`gdd.commit_name` /
/// `gdd.commit_email`) from the shared cascade, mapping it to the
/// [`CommitIdentity`] `hylla_gdd_commit` stamps promoted commits with. `None` =
/// neither key set: `hylla serve` skips `with_commit_identity`, so the boot
/// never blocks non-GDD usage and the commit leg alone fail-loud rejects
/// (`CommitIdentityUnset`) at call time — never an ambient-gitconfig read
/// (HYLLA.md §14.1). A partial/empty identity is a typed `ConfigError` raised
/// HERE, before serving a byte.
pub fn resolve_commit_identity(
    config_path: Option<&Utf8Path>,
) -> anyhow::Result<Option<CommitIdentity>> {
    let cascade = build_cascade(config_path)?;
    let identity = resolve_git_identity(&cascade).context("resolve git commit identity")?;
    Ok(identity.map(|id| CommitIdentity {
        name: id.name.value,
        email: id.email.value,
    }))
}

/// Opens the ONE production [`SettingsDb`] — the real `settings.db` under the
/// data-dir-resolved root (`settings.db`, NEVER moved by a `storage.db_path`
/// override) — creating its parent directory if absent (fresh install) so a
/// first `hylla serve` on a clean machine still opens a real, writable store.
///
/// Single-sourced so `hylla serve` can open the db ONCE and wire BOTH the
/// trust store ([`open_trust_gate`] → [`TrustGate`]) and the orch-only
/// settings-admin family ([`HyllaServer::with_settings`]) off the same handle —
/// two handles onto two independently-opened connections to the same file would
/// drift under WAL and waste an fd. Every caller routes through this so the
/// parent-create + resolved-location logic can never fork.
pub async fn open_settings_db(config_path: Option<&Utf8Path>) -> anyhow::Result<SettingsDb> {
    let dirs = resolve_dirs(config_path)?;
    let path = &dirs.settings_db.path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for settings db {path}"))?;
    }
    SettingsDb::open(path)
        .await
        .with_context(|| format!("open settings db at {path}"))
}

/// Opens the persisted-trust store — the real settings.db `trusted_paths`
/// table (DL-1/DL-10/DL-12) — as a [`TrustGate`] over [`open_settings_db`].
///
/// This is the ONLY production trust source: there is exactly one trust store,
/// so `hylla serve` wires it unconditionally (a read-only client simply never
/// hits a GDD leg). GDD/edit legs then consult it before touching disk; an
/// untrusted path is refused, never silently allowed. `hylla serve` itself
/// opens the db via [`open_settings_db`] and constructs the gate inline so the
/// SAME handle also feeds `with_settings`; this wrapper stays for callers that
/// need only the trust surface.
pub async fn open_trust_gate(config_path: Option<&Utf8Path>) -> anyhow::Result<TrustGate> {
    Ok(TrustGate::new(open_settings_db(config_path).await?))
}

/// Resolves the full [`DataDirs`] set (corpus db, settings db, blob root)
/// from `config_path`'s cascade, feeding NO Tauri base (`None`) — the CLI is
/// the non-Tauri edge, so the root is an explicit `data_dir`/`HYLLA_DATA_DIR`
/// override or the platform default (SPEC §14.3). Every subcommand routes
/// its locations through this one call, so `serve`/`ingest`/`skill`/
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
/// `skill`): resolves [`DataDirs`] from `config_path` and opens its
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

    /// With no `--config`, the shared cascade still resolves all five weights
    /// keys from the folded `WEIGHTS_DEFAULTS_TOML` defaults layer — proving the
    /// serve path never fails-loud `MissingKey` on a fresh install.
    #[test]
    fn resolve_weights_resolves_the_shipped_defaults_with_no_config() {
        let w = resolve_weights(None).expect("weights resolve from defaults alone");
        assert_eq!(w.veracity_weight.value, 1.0);
        assert_eq!(w.activation_weight.value, 0.5);
        assert_eq!(w.decay_floor.value, 0.1);
    }

    /// A `[weights]` override in the `--config` TOML beats the compiled-in
    /// default through the exact shared-cascade precedence — the operator's
    /// rerank tuning is what `hylla serve` would inject, not a silent constant.
    #[test]
    fn resolve_weights_config_file_overrides_a_default_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[weights]\nactivation_weight = 0.75\n").unwrap();

        let w = resolve_weights(Some(&path)).expect("weights resolve with file override");
        assert_eq!(
            w.activation_weight.value, 0.75,
            "the file layer must beat the folded default"
        );
        // Unspecified keys still fall through to the shipped defaults.
        assert_eq!(w.veracity_weight.value, 1.0);
    }

    /// An out-of-domain `[weights]` value is a typed fail-loud
    /// [`hylla_config::ConfigError::WeightOutOfDomain`] surfaced BEFORE serving —
    /// never a silent clamp (SPEC §1.1.22).
    #[test]
    fn resolve_weights_out_of_domain_value_fails_loud() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[weights]\nactivation_weight = 2.0\n").unwrap();

        let err = resolve_weights(Some(&path)).expect_err("2.0 is out of [0.0, 1.0]");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::WeightOutOfDomain { .. }),
            "an out-of-domain weight must be a typed WeightOutOfDomain, got {cfg:?}"
        );
    }

    /// A `[gdd]` commit identity in `--config` resolves to a mapped
    /// [`CommitIdentity`] — exactly what `hylla serve` injects into
    /// `HyllaServer::with_commit_identity`.
    #[test]
    fn resolve_commit_identity_maps_configured_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(
            &path,
            "[gdd]\ncommit_name = \"Hylla Bot\"\ncommit_email = \"bot@hylla.io\"\n",
        )
        .unwrap();

        let id = resolve_commit_identity(Some(&path))
            .expect("resolves")
            .expect("identity is configured");
        assert_eq!(id.name, "Hylla Bot");
        assert_eq!(id.email, "bot@hylla.io");
    }

    /// No identity keys resolve to `None` — serve skips `with_commit_identity`,
    /// boot never blocks, the commit leg alone rejects at call time.
    #[test]
    fn resolve_commit_identity_is_none_when_unset() {
        let id = resolve_commit_identity(None).expect("resolves with no config");
        assert!(id.is_none(), "unset identity must be None, got {id:?}");
    }

    /// A partial identity (name only) fails LOUD as a typed
    /// [`hylla_config::ConfigError::PartialGitIdentity`], never a half-signature.
    #[test]
    fn resolve_commit_identity_partial_fails_loud() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[gdd]\ncommit_name = \"Only Name\"\n").unwrap();

        let err = resolve_commit_identity(Some(&path)).expect_err("partial identity rejected");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::PartialGitIdentity { .. }),
            "partial identity must be a typed PartialGitIdentity, got {cfg:?}"
        );
    }

    /// [`open_trust_gate`] opens the REAL settings.db `trusted_paths` store at
    /// the data-dir-resolved location, creating its parent dir on a fresh
    /// install — proving `hylla serve` wires the one production trust source,
    /// not a fabricated parallel store.
    #[tokio::test]
    async fn open_trust_gate_opens_real_settings_db_creating_parent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("nested").join("state");
        let config = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(
            &config,
            format!("data_dir = {:?}\n", root.to_str().unwrap()),
        )
        .unwrap();

        // Constructing the gate is the load-bearing proof: it opened + migrated
        // a real settings.db under the resolved root (parent created for us).
        open_trust_gate(Some(&config))
            .await
            .expect("open real settings.db trust store");
        assert!(root.join("settings.db").is_file());
    }
}
