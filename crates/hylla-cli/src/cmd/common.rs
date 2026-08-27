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

use std::num::NonZeroU32;
use std::time::Duration;

use anyhow::Context;
use camino::Utf8Path;
use hylla_config::{
    Cascade, DataDirs, Layer, PathProvenance, Resolved, ResolvedPath, WEIGHTS_DEFAULTS_TOML,
    WeightsConfig, models, resolve_data_dirs, resolve_git_identity, resolve_provider_model,
    resolve_secret_from_env, resolve_weights_config,
};
use hylla_ingest::embedding::ContentEmbeddingRuntime;
use hylla_llm::{FallbackPolicy, GuardConfig, OpenAiCompat, TokenCounter};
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
/// override or the platform default (SPEC §14.3). The settings-db/`config show`
/// callers route their locations through this one call; the corpus-opening
/// callers use [`resolve_dirs_and_embedding_dim`], which resolves the SAME
/// `resolve_data_dirs` off one cascade alongside the vector width — so the
/// corpus opener and ingest cannot disagree about where state lives.
pub fn resolve_dirs(config_path: Option<&Utf8Path>) -> anyhow::Result<DataDirs> {
    let cascade = build_cascade(config_path)?;
    resolve_data_dirs(&cascade, None).context("resolve hylla data directories")
}

/// The ONE algorithm id whose configured vector width bootstraps the corpus
/// index. Content embeddings are the only algo the CLI opens storage for.
const EMBED_CONTENT_ALGO: &str = "embed_content";

/// The CLI's surface-specific vector-less diagnostic, built from the config
/// authority's OWN probe inventory ([`models::algo_probe_keys`] +
/// [`models::MODEL_ENTRY_LEAF_FIELDS`]) so the message can never claim a wider
/// or narrower probe set than was actually consulted (§1.1.22).
fn vectorless_diagnostic() -> anyhow::Result<String> {
    // Built (not probed) FIRST, purely to prove the id is canonical before it
    // is named in operator-facing text; the resolver gates it again.
    models::algo_probe_keys(EMBED_CONTENT_ALGO)
        .context("build the models.embed_content probe inventory")?;
    let bare = format!("models.{EMBED_CONTENT_ALGO}");
    Ok(format!(
        "hylla: no {bare} model/dimension key resolved from the CLI cascade (probed {bare} plus {}); settings.db model rows are not consulted by CLI startup; vector capability will not be configured",
        models::MODEL_ENTRY_LEAF_FIELDS.join(", ")
    ))
}

/// Resolves the corpus vector width from an INJECTED cascade: `Some` = a
/// configured `models.embed_content.embedding_dim` (value + provenance, kept
/// because E4C-1B1E/R consume it), `None` = genuinely unconfigured ⇒ the corpus
/// opens honestly vector-less.
///
/// A thin CLI-boundary wrapper over the SHARED
/// [`models::resolve_optional_embedding_dim`] (E4C-1B0F promotion): the shared
/// primitive owns the probe inventory, the ordering and the typed fail-loud
/// rules — including the Em5K empty-table/unknown-leaf limitation documented
/// once THERE — while this fn owns only the CLI's cascade AUTHORITY, its
/// stderr-safe absence diagnostic, and the `anyhow` context layered at the bin
/// edge (the typed `ConfigError` stays downcastable underneath).
///
/// AUTHORITY: the cascade alone — built-in defaults < optional `--config` TOML
/// < environment. **settings.db rows are NOT consulted** — the settings-aware
/// consumer cascade remains pending under DL-89 — so a width persisted only in
/// settings.db is invisible here today.
///
/// SCOPE: width ONLY. No provider, auth, secret, or network lookup happens at
/// bootstrap. A later provider resolution against the same model id can still
/// fail loud; opening a vector index at a configured width never claims
/// otherwise.
pub fn resolve_embed_content_dim(
    cascade: &Cascade,
) -> anyhow::Result<Option<Resolved<NonZeroU32>>> {
    let dim = models::resolve_optional_embedding_dim(cascade, EMBED_CONTENT_ALGO)
        .context("resolve models.embed_content for the corpus vector width")?;
    if dim.is_none() {
        // Stderr-safe diagnostic (tracing, never `eprintln`, never a failure):
        // vector-less is a legitimate state, so this REPORTS rather than caps
        // silently (§1.1.22).
        tracing::info!("{}", vectorless_diagnostic()?);
    }
    Ok(dim)
}

/// Resolves BOTH the [`DataDirs`] set and the corpus vector width from ONE
/// shared [`Cascade`], WITHOUT opening storage.
///
/// Single-sourced so `serve`/`skill`/`retraction` (via [`open_storage`]) and
/// `ingest` (which also needs `blobs`) resolve the identical locations AND the
/// identical width from the identical layer stack — two independently-built
/// cascades could disagree after an env change mid-run. Resolving before any
/// open is what makes the bootstrap dimension-FIRST: a missing/invalid width
/// fails loud before a corpus parent directory or file is created.
pub fn resolve_dirs_and_embedding_dim(
    config_path: Option<&Utf8Path>,
) -> anyhow::Result<(DataDirs, Option<Resolved<NonZeroU32>>)> {
    let cascade = build_cascade(config_path)?;
    let dirs = resolve_data_dirs(&cascade, None).context("resolve hylla data directories")?;
    let embedding_dim = resolve_embed_content_dim(&cascade)?;
    Ok((dirs, embedding_dim))
}

/// Builds the content-embedding runtime `ingest` attaches to its pipeline, or
/// `None` when `models.embed_content` is genuinely unconfigured.
///
/// ABSENCE MIRRORS THE CORPUS WIDTH: `embedding_dim` is the ALREADY-resolved
/// width [`resolve_dirs_and_embedding_dim`] opened storage at. `None` there means
/// the algo table is absent ([`models::resolve_optional_embedding_dim`]), the
/// corpus is honestly vector-less, and embedding here would have nowhere to land
/// — so this returns `None` and ingest proceeds exactly as before. Any OTHER
/// missing/invalid piece of a PRESENT table (cap, tokenizer, fallback, provider,
/// key) is fail-loud, never a silent downgrade to no-embeddings (§1.1.22).
///
/// DIMENSION AGREEMENT: the runtime width is re-read from the model entry and
/// asserted byte-equal to the width storage was opened at — a divergence (a
/// cascade that changed under a mid-run env edit) is a loud error, never a
/// coercion to either side.
///
/// AUTH = THE DECLARATION: `auth_mode = "api_key"` resolves the value of the
/// variable NAMED by `key_env_var` at THIS call and bearer-auths the client;
/// `auth_mode = "none"` builds the authless client (a local Ollama endpoint).
/// The resolved value is used only to construct [`OpenAiCompat`] — never logged,
/// never placed in an error, never persisted; an unset/blank variable is an
/// error naming the VARIABLE only.
///
/// WIRE MODEL, NOT PREFIXED ID: [`ContentEmbeddingRuntime::new`] requires the
/// model string be byte-identical to `Embedder::model_id()`, and the adapter
/// echoes back the string it was constructed with — so both get `route.wire_model`
/// (`text-embedding-3-small`), never the `provider/…`-prefixed config value.
pub fn resolve_content_embedding_runtime(
    config_path: Option<&Utf8Path>,
    embedding_dim: Option<&Resolved<NonZeroU32>>,
) -> anyhow::Result<Option<ContentEmbeddingRuntime>> {
    let Some(dim) = embedding_dim else {
        return Ok(None);
    };
    let cascade = build_cascade(config_path)?;
    let resolved = resolve_provider_model(&cascade, EMBED_CONTENT_ALGO)
        .context("resolve models.embed_content provider route")?;
    let entry = &resolved.model;
    let entry_dim = entry.require_embedding_dim(EMBED_CONTENT_ALGO)?;
    anyhow::ensure!(
        entry_dim.value == dim.value,
        "models.embed_content.embedding_dim {} (from {}) disagrees with the width the corpus was opened at, {} (from {})",
        entry_dim.value,
        entry_dim.provenance,
        dim.value,
        dim.provenance
    );
    let wire = resolved.route.wire_model.as_str();
    let base_url = resolved.provider.base_url.value.as_str();
    let api_key = match &resolved.provider.key_env_var {
        Some(name) => {
            // Through `hylla-config`, never `std::env` here: that crate is the
            // SOLE env reader (SPEC §14.3, `cargo xtask env-guard`). The typed
            // error names the VARIABLE only; the value goes straight into the
            // client and is never logged, stored, or re-rendered.
            Some(
                resolve_secret_from_env(&name.value)
                    .context("read the embedding API key named by providers.<p>.key_env_var")?,
            )
        }
        None => None,
    };
    // Timeouts are DECLARED, never defaulted here: both are required
    // `Resolved<NonZeroU64>` on the provider, and `bounded` is the only ctor
    // that mints the `BoundedEmbedder` the runtime demands (HYLLA §8).
    let embedder = OpenAiCompat::bounded(
        base_url,
        wire,
        api_key,
        Duration::from_millis(resolved.provider.timeout_ms.value.get()),
        Duration::from_millis(resolved.provider.connect_timeout_ms.value.get()),
    )
    .context("build the timeout-bounded embedding client for models.embed_content")?;
    let tokenizer = entry
        .tokenizer
        .as_ref()
        .context("models.embed_content.tokenizer is required to count embedding input tokens")?;
    let counter = TokenCounter::resolve(&tokenizer.value)?;
    let cap = entry.require_max_input_tokens(EMBED_CONTENT_ALGO)?;
    let guard = GuardConfig {
        max_input_tokens: usize::try_from(cap.value)
            .context("models.embed_content.max_input_tokens exceeds this platform's usize")?,
        margin: usize::try_from(entry.margin_tokens())
            .context("models.embed_content.margin exceeds this platform's usize")?,
    };
    let fallback = entry
        .fallback_policy
        .as_ref()
        .context("models.embed_content.fallback_policy is required (split|reject for content)")?;
    // Two distinct enums bridged by the SHARED canonical token, per
    // `hylla_llm::fallback`'s own contract — never a hand-written variant map
    // that could silently drift as either domain grows.
    let fallback = FallbackPolicy::from_token(fallback.value.as_str())
        .context("map models.embed_content.fallback_policy onto the embedding fallback domain")?;
    let runtime =
        ContentEmbeddingRuntime::new(embedder, guard, counter, wire, dim.value, fallback)?;
    Ok(Some(runtime))
}

/// Opens a [`LibsqlStorage`] against an already-resolved corpus-db path AT an
/// already-resolved vector width, creating the schema if this is a fresh
/// database. The `:memory:` sentinel ([`PathProvenance::Memory`]) opens the
/// no-Docker in-process tier; any other value opens (creating if absent) that
/// on-disk path, first ensuring its parent directory exists.
///
/// DIMENSION-FIRST: `embedding_dim` is configured BEFORE `ensure_schema`
/// renders the `F32_BLOB(n)` DDL, so the index is built at the operator's width
/// (never a hardcoded constant, DL-88/89) and reopening a corpus at the WRONG
/// width fails loud (`LibsqlError::VectorDimMismatch`) before `node_embeddings`
/// could be rewritten. `None` = honestly vector-less: no `node_embeddings`
/// table, `Storage::vector` probes `None`. The width arrives ALREADY resolved
/// (see [`resolve_dirs_and_embedding_dim`]) so this fn creates nothing on a
/// config that could not produce one; its provenance rides along for the
/// fail-loud message.
pub async fn open_corpus_storage_at_dim(
    corpus: &ResolvedPath,
    embedding_dim: Option<&Resolved<NonZeroU32>>,
) -> anyhow::Result<LibsqlStorage> {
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
    // Width BEFORE schema: `ensure_vector_schema` (run by `ensure_schema`
    // below) renders `F32_BLOB(dim)` from the configured width, so configuring
    // after it would leave the store in the typed configure-after-ensure
    // footgun state instead of a built index.
    if let Some(dim) = embedding_dim {
        storage
            .configure_embedding_dim(dim.value)
            .with_context(|| {
                format!(
                    "configure corpus vector width {} (from {}) before schema",
                    dim.value, dim.provenance
                )
            })?;
    }
    // Fully-qualified `Storage::ensure_schema` (not `storage.ensure_schema()`)
    // so this always resolves to the `hylla_storage::Storage` trait method
    // rather than risking a future inherent method of the same name on a
    // different backend silently shadowing it — the exact ambiguity that
    // once left this call site's `nodes_fts` table uncreated (see
    // `hylla_storage_libsql::schema`'s `ensure_schema` doc comment for the
    // full history). `LibsqlStorage`'s own inherent `ensure_schema` now runs
    // the identical DDL, so this is defense-in-depth rather than the sole
    // fix.
    //
    // The context carries the CONFIGURED width + its exact provenance: the
    // width-mismatch reject surfaces from inside `ensure_schema`, so without
    // it the operator sees which corpus disagreed but not which layer supplied
    // the width they are being rejected for.
    match embedding_dim {
        Some(dim) => Storage::ensure_schema(&storage).await.with_context(|| {
            format!(
                "ensure storage schema at corpus vector width {} (from {})",
                dim.value, dim.provenance
            )
        })?,
        None => Storage::ensure_schema(&storage)
            .await
            .context("ensure storage schema (no configured vector width)")?,
    }
    Ok(storage)
}

/// Opens the corpus AND hands back the exact [`Cascade`] and width it was
/// opened from, for callers that must resolve further declarations against the
/// SAME layer stack — `serve` resolving the content-embedding runtime is the
/// motivating one.
///
/// ONE `build_cascade`, not two: a second cascade built after a mid-run env
/// edit could resolve a different `models.embed_content.embedding_dim` than the
/// corpus index was created at, and a runtime built at that divergent width
/// would write vectors the index rejects. Returning the cascade makes the
/// divergence unrepresentable rather than merely detected.
///
/// `None` width = honestly vector-less corpus (see
/// [`resolve_embed_content_dim`]); the cascade is returned regardless so the
/// caller can fail loud on its own declaration terms.
pub async fn open_corpus_with_cascade(
    config_path: Option<&Utf8Path>,
) -> anyhow::Result<(LibsqlStorage, Cascade, Option<Resolved<NonZeroU32>>)> {
    let cascade = build_cascade(config_path)?;
    let dirs = resolve_data_dirs(&cascade, None).context("resolve hylla data directories")?;
    let embedding_dim = resolve_embed_content_dim(&cascade)?;
    let storage = open_corpus_storage_at_dim(&dirs.corpus_db, embedding_dim.as_ref()).await?;
    Ok((storage, cascade, embedding_dim))
}

/// Convenience for subcommands that need only the corpus store (`skill`,
/// `retraction`): [`open_corpus_with_cascade`] minus the resolution context.
/// `ingest` instead calls [`resolve_dirs_and_embedding_dim`] plus the
/// dimension-first opener directly so it can also reach `blobs` off the SAME
/// resolved set. Public signature unchanged, so every existing caller inherits
/// the dimension-first behavior.
pub async fn open_storage(config_path: Option<&Utf8Path>) -> anyhow::Result<LibsqlStorage> {
    // Cascade + width dropped, not lost: this caller shape resolves nothing
    // further, and re-deriving them later is the divergence hazard above.
    let (storage, _cascade, _embedding_dim) = open_corpus_with_cascade(config_path).await?;
    Ok(storage)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use hylla_config::Provenance;
    use hylla_storage_libsql::LibsqlError;

    use super::*;

    /// The EXACT vectorless diagnostic payload [`resolve_embed_content_dim`]
    /// emits. Asserted verbatim so the message can never drift into a vaguer
    /// claim than the probe set it actually consulted (§1.1.22).
    const VECTORLESS_DIAGNOSTIC: &str = "hylla: no models.embed_content model/dimension key resolved from the CLI cascade (probed models.embed_content plus model, reasoning_effort, max_input_tokens, embedding_dim, tokenizer, fallback_policy, margin); settings.db model rows are not consulted by CLI startup; vector capability will not be configured";

    /// The EXACT env names that could break a real-cascade test's hermeticity:
    /// the eight `models.embed_content` leaves (a false "absent" width) PLUS
    /// the two path overrides that would redirect the corpus/settings db out of
    /// the test's sandbox and into ambient state. Asserted unset rather than
    /// forced — no test ever mutates the process env.
    const HERMETIC_ENV_NAMES: [&str; 10] = [
        "HYLLA_MODELS__EMBED_CONTENT",
        "HYLLA_MODELS__EMBED_CONTENT__MODEL",
        "HYLLA_MODELS__EMBED_CONTENT__REASONING_EFFORT",
        "HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS",
        "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM",
        "HYLLA_MODELS__EMBED_CONTENT__TOKENIZER",
        "HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY",
        "HYLLA_MODELS__EMBED_CONTENT__MARGIN",
        "HYLLA_DATA_DIR",
        "HYLLA_STORAGE__DB_PATH",
    ];

    fn assert_hermetic_env_unset() {
        for name in HERMETIC_ENV_NAMES {
            assert!(
                std::env::var_os(name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
    }

    /// Writes a `hylla.toml` pinning BOTH `data_dir` and `storage.db_path` into
    /// the sandbox (never the platform app_data_dir, never cwd), then appends
    /// `extra` verbatim.
    fn write_pinned_config(
        dir: &std::path::Path,
        db_path: &std::path::Path,
        extra: &str,
    ) -> camino::Utf8PathBuf {
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("hylla.toml")).unwrap();
        std::fs::write(
            &path,
            format!(
                "data_dir = {:?}\n[storage]\ndb_path = {:?}\n{extra}",
                dir.join("state").to_str().expect("utf8 tempdir path"),
                db_path.to_str().expect("utf8 tempdir path"),
            ),
        )
        .unwrap();
        path
    }

    /// CORROBORATING ONLY, never authoritative: a raw byte scan of the db file
    /// (plus its WAL) for `needle`. `sqlite_master` stores schema text
    /// verbatim, but a substring hit cannot prove the declaration is LIVE
    /// rather than superseded/journal residue. The load-bearing proof that a
    /// rejected reopen left width A intact is reopening at width A through
    /// `verify_on_disk_width`; these assertions only corroborate it.
    fn on_disk_schema_declares(db_path: &std::path::Path, needle: &str) -> bool {
        let mut bytes = std::fs::read(db_path).expect("corpus db file exists");
        let mut wal = db_path.as_os_str().to_owned();
        wal.push("-wal");
        if let Ok(extra) = std::fs::read(std::path::PathBuf::from(wal)) {
            bytes.extend_from_slice(&extra);
        }
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    /// A cascade with real keys but NOT one of the eight `models.embed_content`
    /// probes.
    fn unrelated_cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults("[storage]\nbackend = \"libsql\"\n").unwrap());
        cascade
    }

    fn cascade_from_toml(toml: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(toml).unwrap());
        cascade
    }

    fn config_error(err: &anyhow::Error) -> &hylla_config::ConfigError {
        err.downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context")
    }

    /// TRUE eight-key absence (a hand-built cascade, no process env involved)
    /// resolves to `None` — vectorless is a legitimate, non-error state.
    #[test]
    fn embed_content_absent_from_all_eight_probes_resolves_to_none() {
        let dim = resolve_embed_content_dim(&unrelated_cascade()).expect("absence is not an error");
        assert!(dim.is_none(), "no probe hit ⇒ vectorless, got {dim:?}");
    }

    /// The diagnostic DERIVED from the config authority's probe inventory is
    /// byte-identical to the verbatim payload — locking that the promoted
    /// inventory (E4C-1B0F) reports exactly the eight keys the shared resolver
    /// probes, with no drift in wording or key set.
    #[test]
    fn derived_vectorless_diagnostic_matches_the_verbatim_payload() {
        assert_eq!(vectorless_diagnostic().unwrap(), VECTORLESS_DIAGNOSTIC);
        let keys = hylla_config::models::algo_probe_keys("embed_content").unwrap();
        assert_eq!(keys.len(), 8);
        assert_eq!(keys[0], "models.embed_content");
        for key in &keys {
            assert!(
                VECTORLESS_DIAGNOSTIC.contains(key.trim_start_matches("models.embed_content.")),
                "the diagnostic names every probed key: {key}"
            );
        }
    }

    /// A complete model + dimension resolves the exact width AND its exact
    /// provenance (retained for E4C-1B1E/R).
    #[test]
    fn complete_model_and_dimension_resolve_value_and_exact_provenance() {
        let cascade = cascade_from_toml(
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\nembedding_dim = 8\n",
        );
        let dim = resolve_embed_content_dim(&cascade)
            .expect("a complete entry resolves")
            .expect("a configured width is Some");
        assert_eq!(dim.value, NonZeroU32::new(8).unwrap());
        assert_eq!(dim.provenance, Provenance::Default);
    }

    /// A MORE-SPECIFIC injected layer wins through the standard cascade
    /// precedence — proved with `Layer::from_pairs`, never a process-env
    /// mutation.
    #[test]
    fn a_more_specific_injected_layer_wins_for_the_width() {
        let mut cascade = cascade_from_toml(
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\nembedding_dim = 8\n",
        );
        cascade.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned(),
                "16".to_owned(),
            )]
            .into_iter(),
        ));

        let dim = resolve_embed_content_dim(&cascade)
            .expect("resolves")
            .expect("configured");
        assert_eq!(dim.value, NonZeroU32::new(16).unwrap());
        assert_eq!(
            dim.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned()),
            "the winning layer's provenance is what is retained"
        );
    }

    /// A legacy BARE scalar is a loud typed migrate error — never read as the
    /// `.model` leaf, never collapsed into absence.
    #[test]
    fn bare_scalar_model_fails_with_a_downcastable_config_error() {
        let cascade = cascade_from_toml("[models]\nembed_content = \"openai/legacy\"\n");
        let err = resolve_embed_content_dim(&cascade).expect_err("bare scalar rejected");
        assert!(
            matches!(
                config_error(&err),
                hylla_config::ConfigError::BareScalarModel { .. }
            ),
            "got {:?}",
            config_error(&err)
        );
    }

    /// A PARTIAL entry (a dimension leaf but no `model`) is a loud typed
    /// `MissingKey` — a probe hit means "configured", so absence of the
    /// mandatory leaf can never silently degrade to vectorless.
    #[test]
    fn partial_entry_missing_model_fails_with_a_downcastable_config_error() {
        let cascade = cascade_from_toml("[models.embed_content]\nembedding_dim = 8\n");
        let err = resolve_embed_content_dim(&cascade).expect_err("missing model rejected");
        assert!(
            matches!(config_error(&err), hylla_config::ConfigError::MissingKey(key)
                if key.as_str() == "models.embed_content.model"),
            "got {:?}",
            config_error(&err)
        );
    }

    /// A configured model with NO `embedding_dim` is the typed
    /// `MissingEmbeddingDim` — never a guessed default width.
    #[test]
    fn configured_model_without_dimension_fails_with_a_downcastable_config_error() {
        let cascade = cascade_from_toml(
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\n",
        );
        let err = resolve_embed_content_dim(&cascade).expect_err("missing dimension rejected");
        assert!(
            matches!(
                config_error(&err),
                hylla_config::ConfigError::MissingEmbeddingDim { algo_id } if algo_id.as_str() == "embed_content"
            ),
            "got {:?}",
            config_error(&err)
        );
    }

    /// An out-of-domain width (`0`) is the typed `InvalidEmbeddingDim`, raised
    /// in the config authority — never a silent clamp to a usable width.
    #[test]
    fn invalid_dimension_fails_with_a_downcastable_config_error() {
        let cascade = cascade_from_toml(
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\nembedding_dim = 0\n",
        );
        let err = resolve_embed_content_dim(&cascade).expect_err("dim 0 rejected");
        assert!(
            matches!(
                config_error(&err),
                hylla_config::ConfigError::InvalidEmbeddingDim { value, .. } if *value == 0
            ),
            "got {:?}",
            config_error(&err)
        );
    }

    /// The vectorless path emits EXACTLY ONE `tracing` diagnostic carrying the
    /// three facts it is allowed to state — captured off a real subscriber
    /// (stderr-safe: never `eprintln`, never a failure).
    #[test]
    fn vectorless_bootstrap_emits_exactly_one_diagnostic() {
        #[derive(Clone)]
        struct CaptureWriter(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for CaptureWriter {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0
                    .lock()
                    .expect("capture buffer")
                    .extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriter {
            type Writer = Self;
            fn make_writer(&'a self) -> Self::Writer {
                self.clone()
            }
        }

        let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(CaptureWriter(Arc::clone(&buf)))
            .with_ansi(false)
            .finish();
        let cascade = unrelated_cascade();
        let dim =
            tracing::subscriber::with_default(subscriber, || resolve_embed_content_dim(&cascade))
                .expect("absence is not an error");
        assert!(dim.is_none());

        let out = String::from_utf8(buf.lock().expect("capture buffer").clone()).unwrap();
        assert_eq!(
            out.lines().count(),
            1,
            "exactly one diagnostic, got: {out:?}"
        );
        // Exact payload; only tracing's own timestamp/level/target framing may
        // surround it.
        assert!(
            out.contains(VECTORLESS_DIAGNOSTIC),
            "diagnostic carries the exact provable payload: {out:?}"
        );
    }

    /// Dimension-FIRST bootstrap at width A: the corpus opens with a live
    /// vector capability at exactly A, the on-disk schema declares
    /// `F32_BLOB(A)`, and an empty-index `top_k` at width A succeeds.
    #[tokio::test]
    async fn configured_width_opens_a_real_vector_index_at_that_width() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = write_pinned_config(
            dir.path(),
            &db_path,
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\nembedding_dim = 8\n",
        );

        let storage = open_storage(Some(&config))
            .await
            .expect("dimension-first bootstrap opens the corpus");
        let index = Storage::vector(&storage).expect("a configured width backs a vector index");
        assert_eq!(index.dim(), NonZeroU32::new(8).unwrap());
        let probe = vec![0.0_f32; 8];
        let hits = index
            .top_k(&probe, NonZeroU32::new(1).unwrap(), None)
            .await
            .expect("an empty index answers a width-A query");
        assert!(hits.is_empty(), "a fresh index holds no embeddings");
        assert!(
            on_disk_schema_declares(&db_path, "F32_BLOB(8)"),
            "the on-disk sqlite_master schema declares the configured width"
        );
    }

    /// Single-cascade agreement: the [`Cascade`] handed back beside the storage
    /// re-resolves the IDENTICAL width — value AND provenance — the corpus index
    /// was created at. A second, independently built cascade could disagree
    /// after a mid-run env edit; that divergence is what returning the cascade
    /// exists to make unrepresentable.
    #[tokio::test]
    async fn returned_cascade_re_resolves_the_width_the_corpus_opened_at() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = write_pinned_config(
            dir.path(),
            &db_path,
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\nembedding_dim = 8\n",
        );

        let (storage, cascade, embedding_dim) = open_corpus_with_cascade(Some(&config))
            .await
            .expect("dimension-first bootstrap opens the corpus");
        let opened_at = embedding_dim.expect("a declared width rides back with the storage");
        assert_eq!(
            Storage::vector(&storage)
                .expect("a configured width backs a vector index")
                .dim(),
            opened_at.value,
            "the live index width is the width handed back"
        );

        let re_resolved = resolve_embed_content_dim(&cascade)
            .expect("the returned cascade resolves the same key")
            .expect("width is declared in that cascade");
        assert_eq!(
            re_resolved, opened_at,
            "value and provenance both survive: {re_resolved:?} vs {opened_at:?}"
        );
        assert_eq!(
            re_resolved.provenance,
            Provenance::File(config.clone()),
            "the width came from the pinned --config layer, not the environment"
        );
    }

    /// A width-A corpus reopened under width B fails LOUD with the two-hop
    /// `StorageError::Backend` → `LibsqlError::VectorDimMismatch` chain BEFORE
    /// `node_embeddings` is rewritten: the on-disk schema still declares A and
    /// a fresh width-A open still succeeds.
    #[tokio::test]
    async fn width_a_corpus_reopened_at_width_b_fails_typed_and_keeps_width_a() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite3");
        let entry = |dim: u32| {
            format!(
                "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\nembedding_dim = {dim}\n"
            )
        };
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let config_a = write_pinned_config(dir_a.path(), &db_path, &entry(8));
        let config_b = write_pinned_config(dir_b.path(), &db_path, &entry(16));

        drop(
            open_storage(Some(&config_a))
                .await
                .expect("width-A corpus created"),
        );

        // Explicit match, not `expect_err`: the success type `LibsqlStorage` is
        // deliberately not `Debug` (an open db handle has no meaningful debug
        // rendering), so the failure path is asserted without demanding one.
        let err = match open_storage(Some(&config_b)).await {
            Err(err) => err,
            Ok(_) => panic!("a width-B reopen of a width-A corpus is refused"),
        };
        let storage_err = err
            .downcast_ref::<hylla_storage::StorageError>()
            .expect("typed StorageError survives anyhow context");
        let hylla_storage::StorageError::Backend(source) = storage_err else {
            panic!("expected an opaque Backend wrapper, got {storage_err:?}");
        };
        let libsql_err = source
            .downcast_ref::<LibsqlError>()
            .expect("the adapter's typed cause survives the Backend box");
        assert!(
            matches!(
                libsql_err,
                LibsqlError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                }
            ),
            "got {libsql_err:?}"
        );
        // The typed cause names the two widths; the anyhow context names WHICH
        // config layer supplied the rejected one.
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains(&format!("file:{config_b}")),
            "the schema-failure context carries width-B's exact provenance: {rendered}"
        );

        assert!(
            on_disk_schema_declares(&db_path, "F32_BLOB(8)"),
            "node_embeddings was NOT rebuilt at the rejected width"
        );
        assert!(
            !on_disk_schema_declares(&db_path, "F32_BLOB(16)"),
            "the rejected width was never rendered"
        );
        let reopened = open_storage(Some(&config_a))
            .await
            .expect("the width-A corpus is still usable");
        assert_eq!(
            Storage::vector(&reopened).expect("vector capability").dim(),
            NonZeroU32::new(8).unwrap()
        );
    }

    /// A configured model with NO width fails BEFORE any corpus parent/file is
    /// created — dimension resolution precedes storage creation.
    #[tokio::test]
    async fn missing_dimension_fails_before_creating_the_corpus_file() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = write_pinned_config(
            dir.path(),
            &db_path,
            "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\n",
        );

        // Explicit match rather than `expect_err`: `LibsqlStorage` is not
        // `Debug` (see the width-mismatch test).
        let err = match open_storage(Some(&config)).await {
            Err(err) => err,
            Ok(_) => panic!("a configured model without a width is refused"),
        };
        assert!(
            matches!(
                config_error(&err),
                hylla_config::ConfigError::MissingEmbeddingDim { .. }
            ),
            "got {:?}",
            config_error(&err)
        );
        assert!(!db_path.exists(), "no corpus file was created");
        assert!(
            !db_path.parent().unwrap().exists(),
            "no corpus parent directory was created"
        );
    }

    /// Structural lock: [`open_corpus_storage_at_dim`] is the ONLY corpus
    /// opener and has exactly THREE non-test callers in this crate —
    /// [`open_storage`], `cmd::ingest::run` and `cmd::ingest::abandon`. A
    /// fourth (or a resurrected dimension-less opener) would reintroduce a
    /// vectorless bootstrap path.
    #[test]
    fn replacement_opener_has_exactly_three_non_test_callers() {
        // At most ONE split point per file: a second `#[cfg(test)]` module
        // would put real production code AFTER the cut, where this scan can no
        // longer see a resurrected opener call site.
        fn production_half(src: &str) -> &str {
            assert!(
                src.matches("\n#[cfg(test)]").count() <= 1,
                "a second #[cfg(test)] split point would hide production code from this scan"
            );
            src.split("\n#[cfg(test)]").next().unwrap_or(src)
        }
        fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).expect("read hylla-cli src dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push((
                        path.display().to_string(),
                        std::fs::read_to_string(&path).expect("read source file"),
                    ));
                }
            }
        }

        let src_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sources = Vec::new();
        walk(&src_root, &mut sources);
        assert!(sources.len() > 1, "the source walk found real files");

        let mut sites: Vec<&str> = Vec::new();
        for (path, src) in &sources {
            let hits = production_half(src)
                .matches("open_corpus_storage_at_dim(")
                .count();
            sites.extend(std::iter::repeat_n(path.as_str(), hits));
        }
        assert_eq!(
            sites.len(),
            4,
            "the definition plus exactly three production call sites: {sites:?}"
        );
        assert_eq!(
            sites.iter().filter(|p| p.ends_with("common.rs")).count(),
            2,
            "common.rs holds the definition and the open_storage call: {sites:?}"
        );
        assert_eq!(
            sites.iter().filter(|p| p.ends_with("ingest.rs")).count(),
            2,
            "ingest.rs holds the repo-ingest and abandon callers: {sites:?}"
        );
        assert!(
            sources
                .iter()
                .all(|(_, src)| !production_half(src).contains("open_corpus_storage(")),
            "no dimension-less public opener survives"
        );
    }

    #[tokio::test]
    async fn opens_an_in_memory_storage_when_db_path_is_the_memory_sentinel() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        // Both `data_dir` and `storage.db_path` pinned into the sandbox: the
        // sentinel keeps the corpus off disk, `data_dir` keeps every other
        // resolved location out of the platform app_data_dir.
        std::fs::write(
            &path,
            format!(
                "data_dir = {:?}\n[storage]\ndb_path = \":memory:\"\n",
                dir.path().join("state").to_str().unwrap()
            ),
        )
        .unwrap();

        // Opening + ensure_schema succeeding is the load-bearing proof: an
        // in-memory db was created and its schema initialized.
        let storage = open_storage(Some(&path))
            .await
            .expect("open in-memory storage");
        assert!(
            Storage::vector(&storage).is_none(),
            "no configured width ⇒ honestly vector-less"
        );
    }

    #[tokio::test]
    async fn opens_an_on_disk_storage_creating_its_parent_directory() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config_path = write_pinned_config(dir.path(), &db_path, "");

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
        assert_hermetic_env_unset();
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

    /// Writes a bare `hylla.toml` carrying only `extra` — the embedding-runtime
    /// tests need the cascade, never a data dir.
    fn write_embed_config(dir: &std::path::Path, extra: &str) -> camino::Utf8PathBuf {
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("embed.toml")).unwrap();
        std::fs::write(&path, extra).unwrap();
        path
    }

    fn embed_dim(value: u32) -> Resolved<NonZeroU32> {
        Resolved {
            value: NonZeroU32::new(value).unwrap(),
            provenance: Provenance::Default,
        }
    }

    /// REGRESSION GUARD for [`ContentEmbeddingRuntime`]'s byte-identical model
    /// check: the runtime and the adapter must both carry the WIRE model, so a
    /// future refactor passing the `provider/…`-prefixed config value would
    /// `ModelMismatch` here instead of at the operator's first ingest. Also
    /// locks the no-width ⇒ no-embeddings arm, matching the vector-less corpus.
    #[test]
    fn wire_model_reaches_the_runtime_and_absent_width_yields_no_runtime() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let config = write_embed_config(
            dir.path(),
            "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nfallback_policy = \"split\"\n\n[providers.ollama]\nbase_url = \"http://127.0.0.1:11434/v1\"\nauth_mode = \"none\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n",
        );

        let runtime = resolve_content_embedding_runtime(Some(&config), Some(&embed_dim(8)))
            .expect("a complete embed_content table builds a runtime")
            .expect("a configured width attaches a runtime");
        assert_eq!(runtime.model(), "nomic-embed-text");
        assert_eq!(runtime.embedder().model_id(), "nomic-embed-text");
        assert_eq!(runtime.dimension().get(), 8);

        assert!(
            resolve_content_embedding_runtime(Some(&config), None)
                .expect("no configured width is not an error")
                .is_none(),
            "a vector-less corpus attaches no embedding runtime"
        );
    }

    /// An `api_key` provider whose named variable is unset fails LOUD and names
    /// the VARIABLE (never a value, never a silent authless downgrade — the
    /// exact production defect on the concept path).
    #[test]
    fn missing_api_key_variable_fails_loud_naming_only_the_variable() {
        const ABSENT: &str = "CASCADE_TEST_ABSENT_EMBED_KEY";
        assert!(std::env::var_os(ABSENT).is_none(), "{ABSENT} must be unset");
        let dir = tempfile::tempdir().unwrap();
        let config = write_embed_config(
            dir.path(),
            &format!(
                "[models.embed_content]\nmodel = \"openrouter/openai/text-embedding-3-small\"\nembedding_dim = 1536\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nfallback_policy = \"split\"\n\n[providers.openrouter]\nbase_url = \"https://openrouter.ai/api/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"{ABSENT}\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n"
            ),
        );

        let err = resolve_content_embedding_runtime(Some(&config), Some(&embed_dim(1536)))
            .expect_err("an unset key variable must not silently build an authless client");
        assert!(
            format!("{err:#}").contains(ABSENT),
            "the error names the variable: {err:#}"
        );
    }

    /// The RESOLVED secret value never reaches an error surface: `PATH` stands
    /// in for a SET key variable (read before the tokenizer step), and the
    /// subsequent fail-loud unknown-tokenizer error must carry neither its
    /// `Display` nor its `Debug` form.
    #[test]
    fn a_resolved_key_value_never_appears_in_an_error_display_or_debug() {
        let secret = std::env::var("PATH").expect("PATH is set in every test process");
        assert!(!secret.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let config = write_embed_config(
            dir.path(),
            "[models.embed_content]\nmodel = \"openrouter/openai/text-embedding-3-small\"\nembedding_dim = 1536\nmax_input_tokens = 8192\ntokenizer = \"o200k_base\"\nfallback_policy = \"split\"\n\n[providers.openrouter]\nbase_url = \"https://openrouter.ai/api/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"PATH\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n",
        );

        let err = resolve_content_embedding_runtime(Some(&config), Some(&embed_dim(1536)))
            .expect_err("an unwired tokenizer is fail-loud, never a silent wrong BPE");
        let rendered = format!("{err:#} {err:?}");
        assert!(rendered.contains("o200k_base"), "real cause: {rendered}");
        assert!(
            !rendered.contains(&secret),
            "a resolved key value must never survive into an error"
        );
    }
}
