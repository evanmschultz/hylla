//! Shared plumbing every subcommand needs: resolving the layered config
//! cascade and opening the one storage backend the CLI currently supports
//! (embedded SQLite via `hylla-storage-sqlite`).
//!
//! Centralized here rather than duplicated per `cmd::*` module because
//! `serve`, `ingest`, `skill`, and `config show` all need the exact same
//! "which data root, which db path" resolution — drift between them would
//! mean e.g. `hylla serve` and `hylla ingest` silently pointing at different
//! databases.
//!
//! Every setting comes from a `settings.db` row over the shipped definition;
//! the environment carries the data root, which `settings.db` lives under and
//! so cannot hold. No command reads a settings file.
//!
//! Every fallible step here returns `anyhow::Result` (this whole crate is
//! the bin edge — nothing outside `hylla-cli` consumes its error types —
//! per the project's "thiserror for libraries, anyhow at bin edges" rule):
//! `hylla_config::ConfigError`/`hylla_storage_sqlite::SqliteError` are already
//! typed at their own crate boundary, and `anyhow::Context` layers a
//! human-readable "what were we doing" string on top without discarding the
//! underlying typed error (still reachable via `anyhow::Error::downcast_ref`
//! for anything that needs to branch on it, e.g. this module's own tests).

use std::num::NonZeroU32;

use anyhow::Context;
use camino::Utf8Path;
use hylla_config::{
    Cascade, DataDirs, Layer, PathProvenance, Resolved, ResolvedPath, WeightsConfig, models,
    resolve_data_dirs, resolve_gdd_wal_root, resolve_git_identity,
    resolve_storage_write_contention, resolve_weights_config,
};
use hylla_mcp::{CommitIdentity, TrustGate};
use hylla_settings::{OpenLockBudget, SettingsDb};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;

/// This `hylla` binary, as the gate every agent it spawns launches: absolute, so the harness's
/// own cwd and `PATH` cannot pick another.
///
/// # Errors
/// The running executable cannot be located or its path is not UTF-8.
pub fn own_gate() -> anyhow::Result<hylla_harness::GateProgram> {
    Ok(hylla_harness::GateProgram::new(own_binary()?)?)
}

/// The real path of the running binary. A link onto `PATH` resolves to the binary it points
/// at, so what a minted entry launches is the build that minted it, and stays that build when
/// the link is moved to another.
///
/// # Errors
/// The running executable cannot be located or resolved, or its path is not UTF-8.
pub fn own_binary() -> anyhow::Result<camino::Utf8PathBuf> {
    let exe = std::env::current_exe().context("locate the running hylla binary")?;
    let exe = std::fs::canonicalize(&exe)
        .with_context(|| format!("resolve the running hylla binary {}", exe.display()))?;
    camino::Utf8PathBuf::from_path_buf(exe)
        .map_err(|p| anyhow::anyhow!("hylla binary path is not UTF-8: {}", p.display()))
}

/// The process environment as this invocation read it, once.
///
/// It carries the one thing a row cannot: where the data root is, since
/// `settings.db` lives under it. Held as a value rather than re-read so a test
/// names a root by injecting it, never by mutating the process environment
/// every sibling test reads.
#[derive(Debug, Clone)]
pub struct HostEnv(Layer);

impl HostEnv {
    /// This process's environment.
    #[must_use]
    pub fn from_process() -> Self {
        Self(Layer::from_env())
    }

    /// An environment of exactly `pairs`, translated as the process
    /// environment is.
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        Self(Layer::from_pairs(
            pairs.into_iter().map(|(k, v)| (k.into(), v.into())),
        ))
    }

    /// An environment naming only the data root.
    #[must_use]
    pub fn with_data_dir(root: &Utf8Path) -> Self {
        Self::from_pairs([(hylla_config::DATA_DIR_VAR, root.as_str())])
    }

    fn layer(&self) -> Layer {
        self.0.clone()
    }
}

/// The BOOTSTRAP cascade: shipped definitions < the environment, with no
/// `settings.db` rows.
///
/// Only what must be known before `settings.db` can be read resolves here —
/// where the data root is, and the policy that opens the file. Every other
/// read goes through [`build_cascade_with_settings`], so a row reaches it.
///
/// No path is defaulted here (`hylla-config` is the one path authority): every on-disk
/// location resolves under the data root through [`resolve_data_dirs`], never
/// the caller's cwd.
pub fn build_cascade(env: &HostEnv) -> anyhow::Result<Cascade> {
    let mut cascade = Cascade::new();
    push_shipped_defaults(&mut cascade)?;
    cascade.push(env.layer());
    Ok(cascade)
}

/// The folded shipped-definitions layer group, least specific in every cascade
/// this crate builds.
pub(crate) fn push_shipped_defaults(cascade: &mut Cascade) -> anyhow::Result<()> {
    hylla_config::push_shipped_defaults(cascade).context("build the shipped defaults layers")
}

/// The corpus write-contention policy `cascade` declares, as the adapter's
/// value type.
///
/// # Errors
/// The typed `hylla-config` refusal naming the key, or the adapter's refusal of
/// an incoherent policy.
pub fn resolve_write_contention(
    cascade: &Cascade,
) -> anyhow::Result<hylla_storage_sqlite::WriteContention> {
    let policy = hylla_settings::declared_lock_policy(cascade)
        .context("resolve the storage.write contention declaration")?;
    Ok(hylla_storage_sqlite::WriteContention::from(policy))
}

/// The ANN index `cascade`'s `search.vector` declaration calls for: none for
/// exact, the declared build parameters for approximate. Every CLI process
/// opening the corpus latches it, so ingest and serve converge the corpus to
/// the same declaration instead of undoing each other's index.
///
/// # Errors
/// The typed `hylla-config` refusal naming the offending key.
pub fn resolve_vector_index(
    cascade: &Cascade,
) -> anyhow::Result<hylla_storage_sqlite::VectorIndexDeclaration> {
    let declared = hylla_config::resolve_vector_search(cascade)
        .context("resolve the search.vector declaration")?;
    Ok(match declared.mode {
        hylla_config::VectorSearchDeclaration::Exact => {
            hylla_storage_sqlite::VectorIndexDeclaration::Exact
        }
        hylla_config::VectorSearchDeclaration::Approximate { index, .. } => {
            hylla_storage_sqlite::VectorIndexDeclaration::Approximate(index)
        }
    })
}

/// Opens the `settings.db` at `path` under the `storage.write.*` budget
/// `cascade` declares: the desktop app, `hylla serve` and a devserver may hold
/// the same file mid-write, and a CLI command meeting that is contention, not a
/// fault.
///
/// # Errors
/// The typed `hylla-config` refusal naming the key, or the open's failure —
/// [`hylla_settings::SettingsError::OpenLockContended`] when the lock outlasts
/// the budget.
pub async fn open_settings_at(cascade: &Cascade, path: &Utf8Path) -> anyhow::Result<SettingsDb> {
    let declared = resolve_storage_write_contention(cascade)
        .context("resolve the storage.write contention declaration")?;
    let budget = OpenLockBudget::from_declared(&declared)
        .context("build the declared settings.db open budget")?;
    SettingsDb::open_with_lock_budget(path, budget)
        .await
        .with_context(|| format!("open settings db at {path}"))
}

/// Opens the `audit.db` at `path` under the `storage.write.*` policy `cascade`
/// declares: agents starting together, the desktop app and `hylla serve` open
/// and write the same file, and meeting a rival's lock is contention to wait
/// out, not a fault.
///
/// # Errors
/// The typed `hylla-config` refusal naming the key, or the open's failure —
/// [`hylla_audit::AuditError::LockContended`] when the lock outlasts the
/// declared policy.
pub async fn open_audit_at(
    cascade: &Cascade,
    path: &Utf8Path,
) -> anyhow::Result<hylla_audit::AuditDb> {
    let policy = hylla_settings::declared_lock_policy(cascade)
        .context("resolve the storage.write contention declaration")?;
    hylla_audit::AuditDb::open(path, policy)
        .await
        .with_context(|| format!("open audit db at {path}"))
}

/// Every declaration the CLI resolves: shipped definitions < `settings.db`
/// rows < the environment.
///
/// The environment outranks the row so a bad stored value is still
/// correctable by an operator who cannot reach the db.
///
/// The `settings.db` LOCATION comes from the bootstrap cascade
/// ([`build_cascade`]): the db cannot supply the path to itself. An absent file
/// contributes an empty layer rather than being created: resolving config must
/// not mint state, and a file that does not exist provably holds no
/// declarations. A row that does not read as its declaration fails LOUD naming
/// the row — skipping it would silently restore the shipped behaviour it
/// exists to replace.
pub async fn build_cascade_with_settings(env: &HostEnv) -> anyhow::Result<Cascade> {
    let (cascade, _) = compose_with_settings(env, Unreadable::Refuse).await?;
    Ok(cascade)
}

/// [`build_cascade_with_settings`] with every unreadable `models.*` and
/// `providers.*` row left out rather than refused on: for a caller that
/// starts `hylla serve`, which names those rows at its own start.
///
/// # Errors
/// As [`build_cascade_with_settings`], less an unreadable model or provider
/// row.
pub async fn build_cascade_leaving_out_unreadable(env: &HostEnv) -> anyhow::Result<Cascade> {
    let (cascade, _) = compose_with_settings(env, Unreadable::LeaveOut).await?;
    Ok(cascade)
}

/// A `models.*` or `providers.*` settings.db row left out of a cascade because
/// it could not be read as a declaration, with the reader's error.
#[derive(Debug)]
pub struct UnreadableRow {
    /// The row key, e.g. `models.embed_content`.
    pub key: String,
    /// Why it could not be read, naming the row.
    pub error: anyhow::Error,
}

impl UnreadableRow {
    /// The reader's whole cause chain on one line.
    #[must_use]
    pub fn reason(&self) -> String {
        format!("{:#}", self.error)
    }
}

/// What [`compose_with_settings`] does with a `models.*` or `providers.*` row
/// that does not read.
#[derive(Clone, Copy)]
enum Unreadable {
    /// Refuse the whole cascade, naming the row.
    Refuse,
    /// Leave the row out and hand it back.
    LeaveOut,
}

/// The cascade every settings-reading command resolves through, with the
/// `models.*`/`providers.*` rows `unreadable` left out.
async fn compose_with_settings(
    env: &HostEnv,
    unreadable: Unreadable,
) -> anyhow::Result<(Cascade, Vec<UnreadableRow>)> {
    let bootstrap = build_cascade(env)?;
    let dirs = resolve_data_dirs(&bootstrap, None).context("resolve hylla data directories")?;
    let path = &dirs.settings_db.path;
    let policy = hylla_config::resolve_root_admission(&bootstrap)
        .context("resolve the root admission bootstrap declaration")?;
    let wait = std::time::Duration::from_millis(policy.wait_ms.value);
    let retry = std::time::Duration::from_millis(policy.retry_ms.value);
    // An absent root has no participating stores; do not mint one for a read.
    let admitted = if dirs.root.path.try_exists()? {
        let root = hylla_sqlite::admission::RootAdmission::open(&dirs.root.path)?;
        let permit = root.operation(wait, retry).await?;
        Some((root, permit))
    } else {
        None
    };

    let (rows, left_out) = if let Some((root, permit)) = &admitted
        && path.is_file()
    {
        let declared = resolve_storage_write_contention(&bootstrap)?;
        let budget = OpenLockBudget::from_declared(&declared)?;
        let db = SettingsDb::open_admitted(path, budget, root.clone(), wait, retry, Some(permit))
            .await
            .with_context(|| format!("open settings db at {path}"))?;
        let read = match unreadable {
            Unreadable::Refuse => db
                .declared_layer_admitted(permit)
                .await
                .map(|layer| (layer, Vec::new())),
            Unreadable::LeaveOut => {
                db.declared_layer_leaving_out_unreadable_admitted(permit)
                    .await
            }
        };
        read.map_err(
            |e| match hylla_settings::BrokenRow::from_error(&dirs.root.path, &e) {
                Some(row) => anyhow::Error::new(BrokenRow(row)),
                None => anyhow::Error::new(e)
                    .context("project settings.db rows onto their config keypaths"),
            },
        )?
    } else {
        (Layer::default(), Vec::new())
    };

    let mut cascade = Cascade::new();
    push_shipped_defaults(&mut cascade)?;
    cascade.push(rows);
    cascade.push(env.layer());
    let left_out = left_out
        .into_iter()
        .map(|row| UnreadableRow {
            key: row.key,
            error: anyhow::Error::new(row.error),
        })
        .collect();
    Ok((cascade, left_out))
}

/// A stored row the command cannot read, refused with the steps every host
/// gives for one. It carries no source: the reason is in the steps once, and a
/// chained source would print it again.
#[derive(Debug)]
pub struct BrokenRow(pub hylla_settings::BrokenRow);

impl std::fmt::Display for BrokenRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.refusal("Run the command again."))
    }
}

impl std::error::Error for BrokenRow {}

/// Resolves the weighted-graph rerank tuning parameters from
/// `cascade`, fail-loud + provenance-tracked (out-of-domain / missing /
/// non-numeric = typed `ConfigError`, never a silent clamp). `hylla serve`
/// injects the result into `HyllaServer::with_weights` so the served rank uses
/// the operator's `weights` row rather than the crate's compiled-in fallback.
pub fn resolve_weights(cascade: &Cascade) -> anyhow::Result<WeightsConfig> {
    resolve_weights_config(cascade).context("resolve weighted-graph rerank tuning")
}

/// Resolves the durable ROOT the GDD edit-session WAL lives under: a declared
/// `gdd.wal_dir` verbatim, else `gdd-wal/` under the data root. Never a path
/// under the working dir, which is whatever checkout the process was started
/// from.
///
/// Every serve on one data dir resolves the same root, so none writes into it
/// directly: each claims its own locked directory under it
/// (`HyllaServer::claiming_gdd_wal`), and startup recovery replays only the
/// directories whose owners are gone. Nothing is created here.
///
/// # Errors
/// A malformed or blank declaration, or an unresolvable data root.
pub fn resolve_gdd_wal_dir(cascade: &Cascade) -> anyhow::Result<String> {
    let dirs = resolve_data_dirs(cascade, None).context("resolve hylla data directories")?;
    Ok(resolve_gdd_wal_root(cascade, &dirs)
        .context("resolve gdd.wal_dir")?
        .into_string())
}

/// Resolves the OPTIONAL git commit identity (`gdd.commit_name` /
/// `gdd.commit_email`) from `cascade`, mapping it to the [`CommitIdentity`]
/// `hylla_gdd_commit` stamps promoted commits with. `None` = neither key set:
/// `hylla serve` skips `with_commit_identity`, so the boot never blocks non-GDD
/// usage and the commit leg alone fail-loud rejects (`CommitIdentityUnset`) at
/// call time — never an ambient-gitconfig read (the agent-isolation rule). A
/// partial/empty identity is a typed `ConfigError` raised HERE, before serving
/// a byte.
pub fn resolve_commit_identity(cascade: &Cascade) -> anyhow::Result<Option<CommitIdentity>> {
    let identity = resolve_git_identity(cascade).context("resolve git commit identity")?;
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
/// settings-admin family ([`HyllaServer::with_settings`](hylla_mcp::HyllaServer::with_settings)) off the same handle —
/// two handles would each keep their own write and read connections to the
/// same file, so their turns and change tokens would not be shared, and they
/// would waste fds. Every caller routes through this so the
/// parent-create + resolved-location logic can never fork.
pub async fn open_settings_db(env: &HostEnv) -> anyhow::Result<SettingsDb> {
    let cascade = build_cascade(env)?;
    let dirs = resolve_data_dirs(&cascade, None).context("resolve hylla data directories")?;
    let path = &dirs.settings_db.path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for settings db {path}"))?;
    }
    let db = open_settings_at(&cascade, path).await?;
    // Seeded here, not per command: every CLI path that reads unit rules or
    // server declarations opens through this function, so a fresh data dir can
    // never be read empty. A user's edit survives, and is named at WARN: it may be holding
    // back a fix the new default carries.
    let seeded = db
        .seed_default_ingest_declarations()
        .await
        .with_context(|| format!("seed the shipped unit rules and language servers into {path}"))?;
    for id in &seeded.edited_kept {
        tracing::warn!("{}", hylla_settings::kept_edit_warning(id));
    }
    // From the root's flavor, not this binary's: a debug `hylla` writing to the
    // installed app's root still sends links that open the stable phone app.
    db.seed_question_link(dirs.flavor())
        .await
        .with_context(|| format!("seed the question link into {path}"))?;
    // Insert-if-absent: attaching a file refuses without a declared size limit.
    db.seed_default_attachment_limits()
        .await
        .with_context(|| format!("seed the attachment size limit into {path}"))?;
    // Insert-if-absent: an agent's file from outside the project is copied
    // into the folder this declares, and without it nothing is copied.
    db.seed_default_attachment_folder()
        .await
        .with_context(|| format!("seed the attachments folder into {path}"))?;
    // Insert-if-absent: a marked copy is saved only where its keep is declared.
    db.seed_default_unsent_upload_keep()
        .await
        .with_context(|| format!("seed the keep for unsent marked copies into {path}"))?;
    // Insert-if-absent: board embeddings ship off, and a user's choice survives.
    db.seed_default_board_search()
        .await
        .with_context(|| format!("seed the board search setting into {path}"))?;
    db.seed_default_board_catchup()
        .await
        .with_context(|| format!("seed the board catch-up bounds into {path}"))?;
    // Insert-if-absent: the board embedding worker reads its limits and never
    // writes them, so it does not start without this row.
    db.seed_default_board_embed()
        .await
        .with_context(|| format!("seed the board embedding worker's limits into {path}"))?;
    db.seed_default_board_delivery()
        .await
        .with_context(|| format!("seed the board delivery exclusions into {path}"))?;
    // Insert-if-absent: an edit that leaves out a link to a card is refused without it.
    db.seed_default_board_settled()
        .await
        .with_context(|| format!("seed the board's settled columns into {path}"))?;
    // Insert-if-absent: older board names that still reach their session.
    db.seed_default_board_aliases()
        .await
        .with_context(|| format!("seed the board aliases into {path}"))?;
    // Insert-if-absent: what the person writes starts addressed to these.
    db.seed_default_board_recipients()
        .await
        .with_context(|| format!("seed the default board recipients into {path}"))?;
    // Insert-if-absent, as the desktop app seeds it: a board view refuses to
    // keep up without it.
    db.seed_default_board_sync()
        .await
        .with_context(|| format!("seed the board sync setting into {path}"))?;
    db.seed_default_archive_purge()
        .await
        .with_context(|| format!("seed the archive purge declaration into {path}"))?;
    let colours = db
        .seed_default_board_column_colours()
        .await
        .with_context(|| format!("seed the board column colours into {path}"))?;
    for (column, reason) in colours.skipped {
        tracing::warn!(
            "board column colour {column} not seeded: {reason}; offer the colour again or set the column colour by hand"
        );
    }
    // Insert-if-absent: how long a session stays in the recipient picker.
    db.seed_default_board_sessions()
        .await
        .with_context(|| format!("seed the board sessions window into {path}"))?;
    // Insert-if-absent: whether an agent whose work is done ends or is kept.
    db.seed_default_board_fresh_or_kept()
        .await
        .with_context(|| format!("seed the board's fresh or kept switch into {path}"))?;
    // Insert-if-absent: how the board queues and hands out work.
    db.seed_default_board_queue()
        .await
        .with_context(|| format!("seed the board queue into {path}"))?;
    // Insert-if-absent, as the desktop app seeds it: the terminal tools reach
    // the desktop's terminals under these bounds, whichever host opens first.
    db.seed_default_terminal_sessions()
        .await
        .with_context(|| format!("seed the terminal session bounds into {path}"))?;
    Ok(db)
}

/// A refused reset of `id`. A name nothing ships is its own whole sentence; any other refusal
/// is told it wrote nothing.
pub fn reset_refusal(e: hylla_settings::SettingsError, id: &str) -> anyhow::Error {
    match e {
        e @ hylla_settings::SettingsError::NotShipped { .. } => anyhow::Error::new(e),
        e => anyhow::Error::new(e).context(format!("refused to reset `{id}`; nothing was written")),
    }
}

/// Whether the production `settings.db` exists yet. A root without one reads
/// the shipped definitions, which its first open seeds.
///
/// # Errors
/// An unreadable config or an unresolvable data directory.
pub fn settings_db_exists(env: &HostEnv) -> anyhow::Result<bool> {
    let cascade = build_cascade(env)?;
    let dirs = resolve_data_dirs(&cascade, None).context("resolve hylla data directories")?;
    Ok(dirs.settings_db.path.is_file())
}

/// The production `settings.db` for a READ, opened only when it exists. With no file there, an
/// empty in-memory store stands in, so a read resolves exactly what a fresh install resolves —
/// shipped definitions — and mints no state.
///
/// # Errors
/// As [`open_settings_at`].
pub async fn settings_for_read(env: &HostEnv) -> anyhow::Result<SettingsDb> {
    let cascade = build_cascade(env)?;
    let dirs = resolve_data_dirs(&cascade, None).context("resolve hylla data directories")?;
    let path = &dirs.settings_db.path;
    if path.is_file() {
        open_settings_at(&cascade, path).await
    } else {
        SettingsDb::open_in_memory()
            .await
            .context("open an empty in-memory settings store")
    }
}

/// Opens the persisted-trust store — the real settings.db `trusted_paths`
/// table — as a [`TrustGate`] over [`open_settings_db`].
///
/// This is the ONLY production trust source: there is exactly one trust store,
/// so `hylla serve` wires it unconditionally (a read-only client simply never
/// hits a GDD leg). GDD/edit legs then consult it before touching disk; an
/// untrusted path is refused, never silently allowed. `hylla serve` itself
/// opens the db via [`open_settings_db`] and constructs the gate inline so the
/// SAME handle also feeds `with_settings`; this wrapper stays for callers that
/// need only the trust surface.
pub async fn open_trust_gate(env: &HostEnv) -> anyhow::Result<TrustGate> {
    Ok(TrustGate::new(open_settings_db(env).await?))
}

/// Resolves the full [`DataDirs`] set (corpus db, settings db, blob root)
/// through every declaration, feeding NO Tauri base (`None`) — the CLI is the
/// non-Tauri edge, so the root is `HYLLA_DATA_DIR` or the platform
/// default, and the corpus moves only by a `storage` row. The corpus-opening
/// callers use [`resolve_dirs_and_embedding_dim`], which resolves the SAME
/// `resolve_data_dirs` off one cascade alongside the vector width — so the
/// corpus opener and ingest cannot disagree about where state lives.
pub async fn resolve_dirs(env: &HostEnv) -> anyhow::Result<DataDirs> {
    let cascade = build_cascade_with_settings(env).await?;
    resolve_data_dirs(&cascade, None).context("resolve hylla data directories")
}

/// The data root and the files under it, read before any row: for a command
/// that touches only `settings.db`, so a broken row elsewhere never stops the
/// command that would fix it. Its corpus location ignores a `storage` row, so
/// no corpus is ever opened from it; that goes through [`resolve_dirs`].
pub fn root_dirs(env: &HostEnv) -> anyhow::Result<DataDirs> {
    resolve_data_dirs(&build_cascade(env)?, None).context("resolve hylla data directories")
}

/// The ONE algorithm id whose configured vector width bootstraps the corpus
/// index. Content embeddings are the only algo the CLI opens storage for.
const EMBED_CONTENT_ALGO: &str = "embed_content";

/// The CLI's surface-specific vector-less diagnostic, built from the config
/// authority's OWN probe inventory ([`models::algo_probe_keys`] +
/// [`models::MODEL_ENTRY_LEAF_FIELDS`]) so the message can never claim a wider
/// or narrower probe set than was actually consulted (no silent caps).
fn vectorless_diagnostic() -> anyhow::Result<String> {
    // Built (not probed) FIRST, purely to prove the id is canonical before it
    // is named in operator-facing text; the resolver gates it again.
    models::algo_probe_keys(EMBED_CONTENT_ALGO)
        .context("build the models.embed_content probe inventory")?;
    let bare = format!("models.{EMBED_CONTENT_ALGO}");
    Ok(format!(
        "hylla: no {bare} model/dimension key resolved from the CLI cascade (probed {bare} plus {}); no settings.db row or environment layer declared it; vector capability will not be configured",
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
/// AUTHORITY: the INJECTED cascade alone. The startup paths inject
/// [`build_cascade_with_settings`], so a width declared through any settings
/// surface resolves here; a caller injecting the bootstrap-only
/// [`build_cascade`] deliberately sees file + environment only.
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
        // silently.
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
///
/// The cascade is HANDED BACK, mirroring [`open_corpus_with_cascade`], so the
/// caller resolves its embedding runtime against the SAME layer stack the
/// corpus width came from instead of rebuilding a rival one.
pub async fn resolve_dirs_and_embedding_dim(
    env: &HostEnv,
) -> anyhow::Result<(DataDirs, Cascade, Option<Resolved<NonZeroU32>>)> {
    let cascade = build_cascade_with_settings(env).await?;
    let dirs = resolve_data_dirs(&cascade, None).context("resolve hylla data directories")?;
    let embedding_dim = resolve_embed_content_dim(&cascade)?;
    Ok((dirs, cascade, embedding_dim))
}

/// Opens a [`SqliteStorage`] against an already-resolved corpus-db path AT an
/// already-resolved vector width, creating the schema if this is a fresh
/// database. The `:memory:` sentinel ([`PathProvenance::Memory`]) opens the
/// no-Docker in-process tier; any other value opens (creating if absent) that
/// on-disk path, first ensuring its parent directory exists.
///
/// DIMENSION-FIRST: `embedding_dim` is configured BEFORE `ensure_schema`
/// renders the vector table's DDL, so the table is built at the operator's width
/// (never a hardcoded constant) and reopening a corpus at the WRONG
/// width fails loud (`SqliteError::VectorDimMismatch`) before `node_embeddings`
/// could be rewritten. `None` = honestly vector-less: no `node_embeddings`
/// table, `Storage::vector` probes `None`. The width arrives ALREADY resolved
/// (see [`resolve_dirs_and_embedding_dim`]) so this fn creates nothing on a
/// config that could not produce one; its provenance rides along for the
/// fail-loud message.
///
/// `write_contention` arrives resolved for the same reason: an incoherent
/// declaration refuses before any directory or file exists, and the store never
/// writes under a policy nobody declared. So does `vector_index`, latched
/// before `ensure_schema` converges the ANN index to it.
pub async fn open_corpus_storage_at_dim(
    corpus: &ResolvedPath,
    embedding_dim: Option<&Resolved<NonZeroU32>>,
    write_contention: hylla_storage_sqlite::WriteContention,
    vector_index: hylla_storage_sqlite::VectorIndexDeclaration,
) -> anyhow::Result<SqliteStorage> {
    // The contention policy is declared before `ensure_schema`, whose DDL is
    // itself a write a rival process can contend with.
    let storage = if corpus.provenance == PathProvenance::Memory {
        let storage = SqliteStorage::open_in_memory()
            .await
            .context("open in-memory SQLite storage")?;
        storage
            .configure_write_contention(write_contention)
            .await
            .context("configure the declared storage.write contention policy")?;
        storage
    } else {
        if let Some(parent) = corpus.path.parent()
            && !parent.as_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create parent directory for db path {}", corpus.path))?;
        }
        let (storage, kept) =
            SqliteStorage::open_corpus_file(corpus.path.as_str(), write_contention)
                .await
                .with_context(|| format!("open SQLite storage at {}", corpus.path))?;
        if let Some(why) = kept {
            tracing::warn!("{why}");
        }
        storage
    };
    storage
        .configure_vector_index(vector_index)
        .context("configure the declared search.vector index")?;
    // Width BEFORE schema: `ensure_vector_schema` (run by `ensure_schema`
    // below) renders the vector table from the configured width, so
    // configuring after it would leave the store in the typed
    // configure-after-ensure footgun state instead of a built table.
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
    // Fully-qualified `Storage::ensure_schema` (not `storage.ensure_schema()`):
    // an inherent method of the same name wins method resolution over the
    // trait, so the qualified call is what reaches the trait's whole schema
    // (base tables, `nodes_fts`, vectors) on any backend.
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
/// ONE cascade build, not two: a second cascade built after a mid-run env
/// edit could resolve a different `models.embed_content.embedding_dim` than the
/// corpus index was created at, and a runtime built at that divergent width
/// would write vectors the index rejects. Returning the cascade makes the
/// divergence unrepresentable rather than merely detected.
///
/// `None` width = honestly vector-less corpus (see
/// [`resolve_embed_content_dim`]); the cascade is returned regardless so the
/// caller can fail loud on its own declaration terms.
pub async fn open_corpus_with_cascade(
    env: &HostEnv,
) -> anyhow::Result<(SqliteStorage, Cascade, Option<Resolved<NonZeroU32>>)> {
    let cascade = build_cascade_with_settings(env).await?;
    let embedding_dim = resolve_embed_content_dim(&cascade)?;
    let storage = open_corpus_from(&cascade, embedding_dim.as_ref()).await?;
    Ok((storage, cascade, embedding_dim))
}

/// Opens the corpus `cascade` locates, at `embedding_dim`, under the write and
/// index declarations `cascade` makes: the one shape both the strict and the
/// serve openers share, so neither can drift from the other.
async fn open_corpus_from(
    cascade: &Cascade,
    embedding_dim: Option<&Resolved<NonZeroU32>>,
) -> anyhow::Result<SqliteStorage> {
    let dirs = resolve_data_dirs(cascade, None).context("resolve hylla data directories")?;
    let write_contention = resolve_write_contention(cascade)?;
    let vector_index = resolve_vector_index(cascade)?;
    open_corpus_storage_at_dim(
        &dirs.corpus_db,
        embedding_dim,
        write_contention,
        vector_index,
    )
    .await
}

/// What `hylla serve` opens: the corpus, the cascade it was opened from, and
/// every embedding declaration that did not resolve, held rather than raised.
pub struct ServeCorpus {
    /// The corpus, vector-less unless [`Self::width`] holds a width.
    pub storage: SqliteStorage,
    /// The cascade, with every row in [`Self::unreadable`] left out.
    pub cascade: Cascade,
    /// The width the corpus's vectors are opened at, or the typed reason the
    /// corpus opened without them: undeclared, declared but broken, or
    /// declared at a width the corpus's vectors are not.
    pub width: Result<Resolved<NonZeroU32>, hylla_ingest::ContentRuntimeError>,
    /// Each `models.*` and `providers.*` row left out, keyed by row.
    pub unreadable: Vec<UnreadableRow>,
}

/// [`open_corpus_with_cascade`] for `hylla serve`, which starts whatever the
/// embedding declaration's state: an unreadable `models.*` or
/// `providers.*` row is left out and handed back, and a width that does not
/// resolve, or that the corpus's existing vectors are not, opens the corpus
/// vector-less and is handed back as its typed reason. A vector-less open
/// keeps the vectors the corpus holds, and still closes a retired node's
/// embedding windows. Every other failure still refuses, as it does for
/// every verb.
///
/// # Errors
/// As [`open_corpus_with_cascade`], less the reasons held above.
pub async fn open_corpus_for_serve(
    env: &HostEnv,
    published_graph: bool,
) -> anyhow::Result<ServeCorpus> {
    let started = std::time::Instant::now();
    let (cascade, unreadable) = compose_with_settings(env, Unreadable::LeaveOut).await?;
    tracing::debug!(
        elapsed_ms = started.elapsed().as_millis() as u64,
        "serve startup: settings composed; resolving corpus"
    );
    let declared = match models::resolve_optional_embedding_dim(&cascade, EMBED_CONTENT_ALGO) {
        Ok(Some(dim)) => Ok(dim),
        Ok(None) => {
            tracing::info!("{}", vectorless_diagnostic()?);
            Err(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved)
        }
        Err(source) => Err(hylla_ingest::ContentRuntimeError::CorpusWidthInvalid {
            source: Box::new(source),
        }),
    };
    if published_graph {
        // Only the ingest writer may prepare the graph or sweep embedding windows.
        let dirs = resolve_data_dirs(&cascade, None)?;
        let contention = resolve_write_contention(&cascade)?;
        let storage = SqliteStorage::open_read_only(dirs.corpus_db.path).await?;
        storage.configure_write_contention(contention).await?;
        storage.check_graph_reader_schema().await?;
        storage.configure_vector_index(resolve_vector_index(&cascade)?)?;
        let width = match declared {
            Ok(dim) => match storage.stored_vector_width().await? {
                Some(existing) if existing != dim.value.get() as usize => {
                    Err(hylla_ingest::ContentRuntimeError::CorpusWidthDisagrees {
                        existing,
                        declared: dim.value,
                        provenance: dim.provenance,
                    })
                }
                Some(_) => {
                    storage.configure_embedding_dim(dim.value)?;
                    Ok(dim)
                }
                None => Err(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved),
            },
            Err(reason) => Err(reason),
        };
        return Ok(ServeCorpus {
            storage,
            cascade,
            width,
            unreadable,
        });
    }
    let (storage, width) = match declared {
        Ok(dim) => match open_corpus_from(&cascade, Some(&dim)).await {
            Ok(storage) => (storage, Ok(dim)),
            Err(err) => match corpus_width_of(&err) {
                Some(existing) => (
                    open_corpus_from(&cascade, None).await?,
                    Err(hylla_ingest::ContentRuntimeError::CorpusWidthDisagrees {
                        existing,
                        declared: dim.value,
                        provenance: dim.provenance,
                    }),
                ),
                None => return Err(err),
            },
        },
        Err(why) => (open_corpus_from(&cascade, None).await?, Err(why)),
    };
    Ok(ServeCorpus {
        storage,
        cascade,
        width,
        unreadable,
    })
}

/// The width an existing corpus's vectors hold, when `err` is the refusal to
/// open them at another one.
fn corpus_width_of(err: &anyhow::Error) -> Option<usize> {
    err.chain().find_map(|cause| {
        let adapter = match cause.downcast_ref::<hylla_storage::StorageError>() {
            Some(hylla_storage::StorageError::Backend(source)) => {
                source.downcast_ref::<hylla_storage_sqlite::SqliteError>()
            }
            _ => cause.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
        }?;
        match adapter {
            hylla_storage_sqlite::SqliteError::VectorDimMismatch { existing, .. } => {
                Some(*existing)
            }
            _ => None,
        }
    })
}

/// Convenience for subcommands that need only the corpus store (`skill`,
/// `retraction`): [`open_corpus_with_cascade`] minus the resolution context.
/// `ingest` instead calls [`resolve_dirs_and_embedding_dim`] plus the
/// dimension-first opener directly so it can also reach `blobs` off the SAME
/// resolved set. Public signature unchanged, so every existing caller inherits
/// the dimension-first behavior.
pub async fn open_storage(env: &HostEnv) -> anyhow::Result<SqliteStorage> {
    // Cascade + width dropped, not lost: this caller shape resolves nothing
    // further, and re-deriving them later is the divergence hazard above.
    let (storage, _cascade, _embedding_dim) = open_corpus_with_cascade(env).await?;
    Ok(storage)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use hylla_config::Provenance;
    use hylla_storage_sqlite::SqliteError;

    use super::*;

    /// The vectorless payload [`resolve_embed_content_dim`] emits: WORDING
    /// spelled out (that is what must not drift), probe inventory taken from the
    /// config authority. A hand-copied leaf list here would lock a set the
    /// resolver no longer probes.
    fn expected_vectorless_diagnostic() -> String {
        format!(
            "hylla: no models.embed_content model/dimension key resolved from the CLI cascade (probed models.embed_content plus {}); no settings.db row or environment layer declared it; vector capability will not be configured",
            models::MODEL_ENTRY_LEAF_FIELDS.join(", ")
        )
    }

    /// Path overrides that would redirect the corpus/settings db out of the
    /// test's sandbox and into ambient state.
    const HERMETIC_PATH_ENV_NAMES: [&str; 2] = ["HYLLA_DATA_DIR", "HYLLA_STORAGE__DB_PATH"];

    /// Env names that could break a real-cascade test's hermeticity: every
    /// `models.embed_content` probe the config authority actually reads — any
    /// one of them injects a REAL declaration and falsifies an "absent" width —
    /// plus [`HERMETIC_PATH_ENV_NAMES`]. Derived through `Layer::from_env`'s own
    /// projection so a widened leaf inventory widens this lock with it.
    fn hermetic_env_names() -> Vec<String> {
        models::algo_probe_keys(EMBED_CONTENT_ALGO)
            .expect("the algo id is canonical")
            .into_iter()
            .map(|key| {
                format!(
                    "{}{}",
                    hylla_config::layers::ENV_PREFIX,
                    key.to_ascii_uppercase().replace('.', "__")
                )
            })
            .chain(
                HERMETIC_PATH_ENV_NAMES
                    .iter()
                    .map(|name| (*name).to_owned()),
            )
            .collect()
    }

    /// Asserted unset rather than forced — no test ever mutates the process env.
    fn assert_hermetic_env_unset() {
        for name in hermetic_env_names() {
            assert!(
                std::env::var_os(&name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
    }

    /// The data root a test under `dir` resolves: inside the sandbox, never the
    /// platform app_data_dir, never cwd.
    fn sandbox_root(dir: &std::path::Path) -> camino::Utf8PathBuf {
        camino::Utf8PathBuf::from_path_buf(dir.join("state")).expect("utf8 tempdir path")
    }

    /// Writes `rows` into the REAL `settings.db` under [`sandbox_root`], through
    /// the same keyed write every settings surface uses, and returns the
    /// environment naming that root.
    async fn root_with_rows(dir: &std::path::Path, rows: &[(&str, serde_json::Value)]) -> HostEnv {
        let root = sandbox_root(dir);
        std::fs::create_dir_all(&root).expect("create the data root");
        let db = SettingsDb::open(&root.join("settings.db"))
            .await
            .expect("open real settings.db");
        for (key, value) in rows {
            db.setting_set(key, value).await.expect("write the row");
        }
        HostEnv::with_data_dir(&root)
    }

    /// [`root_with_rows`] plus the `storage` row pinning the corpus at
    /// `db_path`, inside the sandbox.
    async fn pinned_root(
        dir: &std::path::Path,
        db_path: &std::path::Path,
        rows: &[(&str, serde_json::Value)],
    ) -> HostEnv {
        let storage = (
            hylla_config::STORAGE_ROW,
            serde_json::json!({"db_path": db_path.to_str().expect("utf8 tempdir path")}),
        );
        let mut all = vec![storage];
        all.extend(rows.iter().cloned());
        root_with_rows(dir, &all).await
    }

    /// The `models.embed_content` row declaring `dim`.
    fn width_row(dim: u32) -> (&'static str, serde_json::Value) {
        (
            "models.embed_content",
            serde_json::json!({"model": "openai/text-embedding-3-small", "embedding_dim": dim}),
        )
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

    /// A cascade with real keys but NOT one of the `models.embed_content`
    /// probes.
    fn unrelated_cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults("[storage]\nbackend = \"sqlite\"\n").unwrap());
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

    /// TRUE whole-inventory absence (a hand-built cascade, no process env
    /// involved) resolves to `None` — vectorless is a legitimate, non-error
    /// state.
    #[test]
    fn embed_content_absent_from_every_probe_resolves_to_none() {
        let dim = resolve_embed_content_dim(&unrelated_cascade()).expect("absence is not an error");
        assert!(dim.is_none(), "no probe hit ⇒ vectorless, got {dim:?}");
    }

    /// The emitted diagnostic is byte-identical to the expected wording, and
    /// names every key the shared resolver probes — so the message can never
    /// claim a wider or narrower inventory than was consulted.
    #[test]
    fn derived_vectorless_diagnostic_matches_the_verbatim_payload() {
        let emitted = vectorless_diagnostic().unwrap();
        assert_eq!(emitted, expected_vectorless_diagnostic());
        let keys = models::algo_probe_keys(EMBED_CONTENT_ALGO).unwrap();
        assert_eq!(keys.len(), 1 + models::MODEL_ENTRY_LEAF_FIELDS.len());
        assert_eq!(keys[0], "models.embed_content");
        for key in &keys {
            assert!(
                emitted.contains(key.trim_start_matches("models.embed_content.")),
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
            out.contains(&expected_vectorless_diagnostic()),
            "diagnostic carries the exact provable payload: {out:?}"
        );
    }

    /// Writes `algo_id`'s model declaration into a REAL settings.db at the
    /// data-dir-resolved location, through the SAME canonical key + serialized
    /// `AlgoModelSetting` value every shipped write surface uses
    /// (`hylla_settings_model_set`, `POST /model_settings`, the Tauri command).
    /// Nothing here is a test-only storage shape.
    async fn declare_model_in_settings_db(
        root: &std::path::Path,
        algo_id: &str,
        setting: &models::AlgoModelSetting,
    ) {
        std::fs::create_dir_all(root).expect("create the data root");
        let path = camino::Utf8PathBuf::from_path_buf(root.join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path)
            .await
            .expect("open real settings.db");
        db.setting_set(
            &hylla_settings::model_setting_key(algo_id),
            &serde_json::to_value(setting).expect("serialize the write DTO"),
        )
        .await
        .expect("write the model declaration");
    }

    fn embed_content_setting(model: &str, dim: i64) -> models::AlgoModelSetting {
        models::AlgoModelSetting {
            model: model.to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: Some(dim),
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        }
    }

    /// THE ACCEPTANCE: a model declaration written through the existing
    /// settings write path is HONOURED at startup — the corpus opens at that
    /// width — with no model env var set.
    ///
    /// The environment carries ONLY the data root, which is exactly the split
    /// the cascade requires: settings.db cannot supply the path to itself.
    /// Provenance is asserted, so a width that happened to arrive from any
    /// other layer fails this test rather than passing it.
    #[tokio::test]
    async fn a_settings_db_model_row_is_honoured_at_startup_with_no_env_declaration() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(dir.path(), &db_path, &[]).await;
        declare_model_in_settings_db(
            &root,
            "embed_content",
            &embed_content_setting("openai/text-embedding-3-small", 8),
        )
        .await;

        let (storage, _cascade, embedding_dim) = open_corpus_with_cascade(&config)
            .await
            .expect("startup resolves the declared width");
        let resolved = embedding_dim.expect("the settings.db row supplies a width");
        assert_eq!(resolved.value, NonZeroU32::new(8).unwrap());
        assert_eq!(
            resolved.provenance,
            Provenance::Settings("models.embed_content".to_owned()),
            "the width came from the settings.db row, not the env layer"
        );
        assert_eq!(
            Storage::vector(&storage)
                .expect("a declared width backs a real vector index")
                .dim(),
            NonZeroU32::new(8).unwrap()
        );
        assert!(
            on_disk_schema_declares(&db_path, "length(embedding) = 4 * 8)"),
            "the corpus index was built at the declared width"
        );
    }

    /// POSITIVE CONTROL on the precedence: with the SAME settings.db row
    /// present, an environment declaration WINS. Without this, a db layer
    /// wired above the operator layers would satisfy the acceptance above while
    /// closing the escape hatch.
    ///
    /// Also pins the free-form `model` leaf, whose settings-sourced value must
    /// survive as a string — the type-skew `to_layer_pairs` pins against.
    #[tokio::test]
    async fn an_env_declaration_still_overrides_the_settings_db_row() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        declare_model_in_settings_db(
            &root,
            "embed_content",
            &embed_content_setting("openai/text-embedding-3-small", 8),
        )
        .await;

        let env_var = "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM";
        let env = HostEnv::from_pairs([
            (
                hylla_config::DATA_DIR_VAR,
                sandbox_root(dir.path()).as_str(),
            ),
            (env_var, "16"),
        ]);
        let cascade = build_cascade_with_settings(&env)
            .await
            .expect("the cascade composes with both layers present");

        let dim = resolve_embed_content_dim(&cascade)
            .expect("resolves")
            .expect("declared");
        assert_eq!(
            dim.value,
            NonZeroU32::new(16).unwrap(),
            "env must outrank the stored row"
        );
        assert_eq!(dim.provenance, Provenance::Env(env_var.to_owned()));

        // The leaf the env layer did NOT declare still comes from the row, so
        // this is a precedence result and not a wholesale layer swap.
        let entry = models::resolve_algo_model(&cascade, "embed_content")
            .expect("the merged cascade resolves the whole table");
        assert_eq!(entry.model.value, "openai/text-embedding-3-small");
        assert_eq!(
            entry.model.provenance,
            Provenance::Settings("models.embed_content".to_owned())
        );
    }

    /// THE OTHER HALF OF THE ACCEPTANCE: a PROVIDER row written through the
    /// settings write path is reachable by `resolve_provider` at startup, with
    /// no provider env var set.
    ///
    /// Without the provider rows in the startup cascade, a model row declared
    /// in the app names a provider table that exists nowhere — invisible to
    /// every model-layer test above.
    #[tokio::test]
    async fn a_settings_db_provider_row_resolves_through_the_startup_cascade() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let provider_key = hylla_settings::provider_setting_key("openrouter");
        let config = root_with_rows(
            dir.path(),
            &[(
                provider_key.as_str(),
                serde_json::json!({
                    "base_url": "https://openrouter.ai/api/v1",
                    "auth_mode": "api_key",
                    "key_env_var": "OPENROUTER_API_KEY",
                    "timeout_ms": 30_000,
                    "connect_timeout_ms": 5_000,
                }),
            )],
        )
        .await;

        let cascade = build_cascade_with_settings(&config)
            .await
            .expect("the cascade composes over the provider row");
        let provider = hylla_config::resolve_provider(
            &cascade,
            &hylla_config::ProviderRef::parse("openrouter").unwrap(),
        )
        .expect("the stored row resolves as a provider table");

        assert_eq!(
            provider.base_url.value.as_str(),
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(
            provider.base_url.provenance,
            Provenance::Settings("providers.openrouter".to_owned()),
            "the endpoint came from the settings.db row, not the env layer"
        );
        assert_eq!(
            provider
                .key_env_var
                .expect("a NAME is declared")
                .value
                .as_str(),
            "OPENROUTER_API_KEY"
        );
        assert_eq!(provider.timeout_ms.value.get(), 30_000);
        assert_eq!(provider.connect_timeout_ms.value.get(), 5_000);
    }

    /// The question link `hylla serve` wires, opened through the one settings
    /// path every CLI host takes, under the root the environment names.
    async fn served_link(dir: &std::path::Path, leaf: &str) -> Option<String> {
        let root = camino::Utf8PathBuf::from_path_buf(dir.join(leaf)).expect("utf8 tempdir path");
        let db = open_settings_db(&HostEnv::with_data_dir(&root))
            .await
            .expect("open settings");
        let link = db.question_link().await.expect("read")?;
        Some(
            hylla_mcp::notify::question_url(&link, "hylla-work@main/question/q1")
                .expect("link")
                .to_string(),
        )
    }

    /// Whichever build this binary is, the installed app's root sends stable
    /// links and a `-dev` root sends none, so a debug or test host never opens
    /// the real phone app. Under a debug test build the stable half is the one
    /// a binary-keyed rule would get wrong.
    #[tokio::test]
    async fn a_stable_root_sends_stable_links_and_a_dev_root_sends_none() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();

        let stable = "hylla://question?id=hylla-work%40main%2Fquestion%2Fq1";
        let stable = Some(stable.to_owned());
        assert_eq!(served_link(dir.path(), "io.hylla.app").await, stable);
        assert_eq!(served_link(dir.path(), "io.hylla.app-dev").await, None);

        // A second open of each root, by any binary, leaves it as it was.
        assert_eq!(served_link(dir.path(), "io.hylla.app").await, stable);
        assert_eq!(served_link(dir.path(), "io.hylla.app-dev").await, None);
    }

    /// The board embedding worker only reads its limits, so the one settings
    /// path every CLI host takes must leave them declared on a fresh root.
    #[tokio::test]
    async fn a_fresh_root_holds_the_board_embedding_workers_limits() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let root = camino::Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app-dev"))
            .expect("utf8 tempdir path");

        let db = open_settings_db(&HostEnv::with_data_dir(&root))
            .await
            .expect("open settings");

        assert_eq!(
            db.board_embed().await.expect("read"),
            Some(hylla_settings::shipped_board_embed().expect("shipped"))
        );
    }

    /// A component row sits above the shipped definition and below env: the row
    /// turns notify on, and an env declaration of one field still wins it.
    #[tokio::test]
    async fn a_component_row_beats_shipped_and_loses_to_env() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        root_with_rows(
            dir.path(),
            &[(
                hylla_config::NOTIFY_ROW,
                serde_json::json!({"enabled": true, "kind": "ntfy",
                    "url": "https://ntfy.example/t", "timeout_ms": 5000, "connect_timeout_ms": 3000}),
            )],
        )
        .await;

        let env_var = "HYLLA_NOTIFY__TIMEOUT_MS";
        let env = HostEnv::from_pairs([
            (
                hylla_config::DATA_DIR_VAR,
                sandbox_root(dir.path()).as_str(),
            ),
            (env_var, "7"),
        ]);
        let cascade = build_cascade_with_settings(&env).await.expect("composes");
        let hylla_config::NotifyConfig::Enabled(sink) =
            hylla_config::resolve_notify_config(&cascade).expect("resolves")
        else {
            panic!("the row turned notify on");
        };
        assert_eq!(
            sink.ntfy
                .as_ref()
                .expect("the row declared ntfy")
                .url
                .provenance,
            Provenance::Settings("notify".to_owned())
        );
        assert_eq!(sink.timeout_ms.value.get(), 7, "env must outrank the row");
        assert_eq!(
            sink.timeout_ms.provenance,
            Provenance::Env(env_var.to_owned())
        );
    }

    /// A component row that cannot be read back fails startup naming the row.
    #[tokio::test]
    async fn a_malformed_component_row_fails_loud_naming_the_row() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let config = root_with_rows(
            dir.path(),
            &[(
                hylla_config::BOARD_CHANNEL_ROW,
                serde_json::json!({"enabled": true}),
            )],
        )
        .await;
        let err = build_cascade_with_settings(&config)
            .await
            .expect_err("a malformed row must refuse");
        assert!(format!("{err:#}").contains("board.channel"), "{err:#}");
    }

    /// A stored row that cannot be read back FAILS LOUD naming the row —
    /// never a silent skip that restores the unconfigured behaviour the
    /// declaration exists to replace.
    #[tokio::test]
    async fn a_malformed_settings_db_model_row_fails_loud_naming_the_row() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        // `deny_unknown_fields` on the write DTO: a stale/typo'd key.
        let config = root_with_rows(
            dir.path(),
            &[(
                "models.embed_content",
                serde_json::json!({ "model": "openai/x", "embeddingdim": 8 }),
            )],
        )
        .await;

        let err = build_cascade_with_settings(&config)
            .await
            .expect_err("a broken declaration is not silently dropped");
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains("models.embed_content"),
            "the failure names the offending row: {rendered}"
        );
    }

    /// An absent settings.db contributes an empty layer and creates nothing:
    /// resolving config must not mint state.
    #[tokio::test]
    async fn an_absent_settings_db_is_an_empty_layer_and_is_not_created() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        let config = HostEnv::with_data_dir(&sandbox_root(dir.path()));

        let cascade = build_cascade_with_settings(&config)
            .await
            .expect("composes with no settings.db present");
        assert!(
            resolve_embed_content_dim(&cascade)
                .expect("absence is not an error")
                .is_none()
        );
        assert!(
            !root.join("settings.db").exists(),
            "building a cascade must not create settings.db"
        );
    }

    /// Dimension-FIRST bootstrap at width A: the corpus opens with a live
    /// vector capability at exactly A, the on-disk schema checks every stored
    /// vector for width A, and an empty-index `top_k` at width A succeeds.
    #[tokio::test]
    async fn configured_width_opens_a_real_vector_index_at_that_width() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(dir.path(), &db_path, &[width_row(8)]).await;

        let storage = open_storage(&config)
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
            on_disk_schema_declares(&db_path, "length(embedding) = 4 * 8)"),
            "the on-disk sqlite_master schema declares the configured width"
        );
    }

    const STORAGE_WRITE_ENV_NAMES: [&str; 4] = [
        "HYLLA_STORAGE__WRITE__BUSY_TIMEOUT_MS",
        "HYLLA_STORAGE__WRITE__MAX_ATTEMPTS",
        "HYLLA_STORAGE__WRITE__BASE_BACKOFF_MS",
        "HYLLA_STORAGE__WRITE__MAX_BACKOFF_MS",
    ];

    fn assert_storage_write_env_unset() {
        for name in STORAGE_WRITE_ENV_NAMES {
            assert!(
                std::env::var_os(name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
    }

    /// The shipped `storage.write.*` definition reaches the opened corpus: a
    /// CLI that never folded it in would write with no contention policy.
    #[tokio::test]
    async fn the_opened_corpus_carries_the_shipped_write_contention_definition() {
        assert_hermetic_env_unset();
        assert_storage_write_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(dir.path(), &db_path, &[]).await;

        let storage = open_storage(&config).await.expect("the corpus opens");

        let mut shipped = Cascade::new();
        shipped.push(Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).unwrap());
        let definition = resolve_storage_write_contention(&shipped).unwrap();
        let expected = hylla_storage_sqlite::WriteContention::from_millis(
            definition.busy_timeout_ms.value,
            definition.max_attempts.value,
            definition.base_backoff_ms.value,
            definition.max_backoff_ms.value,
        )
        .unwrap();
        assert_eq!(storage.write_contention(), Some(expected));
    }

    /// An operator's `storage.write` row outranks the shipped definition and is
    /// what the store latches.
    #[tokio::test]
    async fn a_write_contention_row_reaches_the_store() {
        assert_hermetic_env_unset();
        assert_storage_write_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(
            dir.path(),
            &db_path,
            &[(
                hylla_config::STORAGE_WRITE_ROW,
                serde_json::json!({"busy_timeout_ms": 1234, "max_attempts": 3,
                    "base_backoff_ms": 7, "max_backoff_ms": 70}),
            )],
        )
        .await;

        let storage = open_storage(&config).await.expect("the corpus opens");
        assert_eq!(
            storage.write_contention(),
            Some(hylla_storage_sqlite::WriteContention::from_millis(1234, 3, 7, 70).unwrap())
        );
        let graph = open_corpus_for_serve(&config, true).await.unwrap();
        assert_eq!(graph.storage.write_contention(), storage.write_contention());
    }

    #[tokio::test]
    async fn serve_upgrades_head_counts_before_the_published_reader_polls() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite3");
        let config = pinned_root(dir.path(), &path, &[]).await;
        let writer = open_storage(&config).await.unwrap();
        let artifact = hylla_test_support::fixtures::test_artifact();
        let node = hylla_test_support::fixtures::make_node(&artifact, "before", 7);
        Storage::apply(
            &writer,
            hylla_test_support::fixtures::make_changeset(
                hylla_model::Scope::Artifact(artifact),
                vec![node],
            ),
        )
        .await
        .unwrap();
        drop(writer);
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE IF EXISTS corpus_head_counts")
            .unwrap();
        let early = SqliteStorage::open_read_only(&path).await.unwrap();
        let err = early
            .graph_head(None)
            .await
            .expect_err("no counts before writer upgrade");
        assert!(
            err.to_string().contains("hylla search <word> --limit 1"),
            "{err}"
        );
        drop(early);
        let _daemon = open_corpus_for_serve(&config, false).await.unwrap();
        let reader = open_corpus_for_serve(&config, true).await.unwrap();
        let head = reader.storage.graph_head(None).await.unwrap();
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (1, 0, 7)
        );
    }

    /// An incoherent declaration refuses BEFORE the corpus file exists.
    #[tokio::test]
    async fn an_invalid_write_contention_declaration_refuses_before_opening() {
        assert_hermetic_env_unset();
        assert_storage_write_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(
            dir.path(),
            &db_path,
            &[(
                hylla_config::STORAGE_WRITE_ROW,
                serde_json::json!({"max_attempts": 0}),
            )],
        )
        .await;

        let err = match open_storage(&config).await {
            Ok(_) => panic!("zero attempts is not a policy"),
            Err(err) => err,
        };
        assert!(
            format!("{err:#}").contains("storage.write.max_attempts"),
            "names the key: {err:#}"
        );
        assert!(!db_path.exists(), "no corpus file created");
    }

    /// Single-cascade agreement: the [`Cascade`] handed back beside the storage
    /// re-resolves the IDENTICAL width — value AND provenance — the corpus index
    /// was created at.
    ///
    /// The stored row is REWRITTEN to a different width between the open and
    /// the re-resolve, so returned-cascade and rebuilt-cascade answers DIVERGE
    /// and the assertion can fail: a host that quietly rebuilt its own cascade
    /// would read the new width and disagree with the live index. Over an
    /// unchanged row both answers coincide and nothing is observed. The row
    /// lives in this test's tempdir; no process env is touched.
    #[tokio::test]
    async fn returned_cascade_re_resolves_the_width_the_corpus_opened_at() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(dir.path(), &db_path, &[width_row(8)]).await;

        let (storage, cascade, embedding_dim) = open_corpus_with_cascade(&config)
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

        drop(storage);
        root_with_rows(dir.path(), &[width_row(16)]).await;

        let re_resolved = resolve_embed_content_dim(&cascade)
            .expect("the returned cascade resolves the same key")
            .expect("width is declared in that cascade");
        assert_eq!(
            re_resolved, opened_at,
            "value and provenance both survive: {re_resolved:?} vs {opened_at:?}"
        );
        assert_eq!(
            re_resolved.provenance,
            Provenance::Settings("models.embed_content".to_owned()),
            "the width came from the stored row, not the environment"
        );

        let rebuilt = resolve_embed_content_dim(
            &build_cascade_with_settings(&config)
                .await
                .expect("a fresh cascade reads the rewritten row"),
        )
        .expect("the rewritten width resolves")
        .expect("width is declared in the rewritten row");
        assert_eq!(
            rebuilt.value,
            NonZeroU32::new(16).unwrap(),
            "a rebuilt cascade answers from the rewritten row"
        );
        assert_ne!(
            rebuilt.value, opened_at.value,
            "the two cascades disagree, so the agreement assertion above is observable"
        );
    }

    /// A width-A corpus reopened under width B fails LOUD with the two-hop
    /// `StorageError::Backend` → `SqliteError::VectorDimMismatch` chain BEFORE
    /// `node_embeddings` is rewritten: the on-disk schema still declares A and
    /// a fresh width-A open still succeeds.
    #[tokio::test]
    async fn width_a_corpus_reopened_at_width_b_fails_typed_and_keeps_width_a() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite3");
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let config_a = pinned_root(dir_a.path(), &db_path, &[width_row(8)]).await;
        let config_b = pinned_root(dir_b.path(), &db_path, &[width_row(16)]).await;

        drop(
            open_storage(&config_a)
                .await
                .expect("width-A corpus created"),
        );

        // Explicit match, not `expect_err`: the success type `SqliteStorage` is
        // deliberately not `Debug` (an open db handle has no meaningful debug
        // rendering), so the failure path is asserted without demanding one.
        let err = match open_storage(&config_b).await {
            Err(err) => err,
            Ok(_) => panic!("a width-B reopen of a width-A corpus is refused"),
        };
        let storage_err = err
            .downcast_ref::<hylla_storage::StorageError>()
            .expect("typed StorageError survives anyhow context");
        let hylla_storage::StorageError::Backend(source) = storage_err else {
            panic!("expected an opaque Backend wrapper, got {storage_err:?}");
        };
        let adapter_err = source
            .downcast_ref::<SqliteError>()
            .expect("the adapter's typed cause survives the Backend box");
        assert!(
            matches!(
                adapter_err,
                SqliteError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                }
            ),
            "got {adapter_err:?}"
        );
        // The typed cause names the two widths; the anyhow context names WHICH
        // config layer supplied the rejected one.
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains("settings:models.embed_content"),
            "the schema-failure context carries width-B's exact provenance: {rendered}"
        );

        assert!(
            on_disk_schema_declares(&db_path, "length(embedding) = 4 * 8)"),
            "node_embeddings was NOT rebuilt at the rejected width"
        );
        assert!(
            !on_disk_schema_declares(&db_path, "length(embedding) = 4 * 16)"),
            "the rejected width was never rendered"
        );
        let reopened = open_storage(&config_a)
            .await
            .expect("the width-A corpus is still usable");
        assert_eq!(
            Storage::vector(&reopened).expect("vector capability").dim(),
            NonZeroU32::new(8).unwrap()
        );
    }

    /// What every verb refuses, `serve` holds: a width-A corpus opened for
    /// serve under width B opens without vectors, holds the typed disagreement
    /// naming both widths and the layer that declared B, and leaves the
    /// width-A table exactly as it was.
    #[tokio::test]
    async fn serve_opens_a_corpus_of_another_width_without_vectors_and_holds_why() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite3");
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let config_a = pinned_root(dir_a.path(), &db_path, &[width_row(8)]).await;
        let config_b = pinned_root(dir_b.path(), &db_path, &[width_row(16)]).await;
        // One located node with a width-A vector, so a later eviction has a
        // window to close.
        let artifact = hylla_test_support::fixtures::test_artifact();
        let scope = hylla_model::Scope::Artifact(artifact.clone());
        let c1 = hylla_model::Snapshot::committed(1).expect("committed 1");
        let c2 = hylla_model::Snapshot::committed(2).expect("committed 2");
        let victim = hylla_test_support::fixtures::make_located_node(
            &artifact,
            "victim",
            c1.value(),
            "aaaaaaaaaaaaaaaa",
        );
        let width_a = open_storage(&config_a)
            .await
            .expect("width-A corpus created");
        Storage::apply(
            &width_a,
            hylla_test_support::fixtures::make_changeset(scope.clone(), vec![victim.clone()]),
        )
        .await
        .expect("seed the node");
        let mut vector = vec![0.0_f32; 8];
        vector[0] = 1.0;
        Storage::vector(&width_a)
            .expect("width-A vectors")
            .apply_embedding_outcomes(
                &scope,
                vec![hylla_storage::EmbeddingWrite {
                    node_id: victim.core.id.clone(),
                    facet: hylla_storage::EmbeddingFacet::Content,
                    expected_snapshot_start: victim.version.snapshot_start,
                    expected_content_fingerprint: victim.core.content_fingerprint(),
                    outcome: hylla_storage::EmbeddingOutcome::Embedded(vector.clone()),
                }],
            )
            .await
            .expect("seed its vector");
        drop(width_a);

        // The read-only graph may search the existing index only at its stored width.
        {
            let graph = open_corpus_for_serve(&config_a, true).await.unwrap();
            assert_eq!(graph.width.unwrap().value.get(), 8);
            let hits = Storage::vector(&graph.storage)
                .expect("matching graph width enables vector search")
                .top_k(&vector, NonZeroU32::new(1).unwrap(), None)
                .await
                .expect("the read-only graph can search its stored vector");
            assert_eq!(hits.len(), 1);
        }
        {
            let graph = open_corpus_for_serve(&config_b, true).await.unwrap();
            assert!(Storage::vector(&graph.storage).is_none());
            assert!(matches!(
                graph.width,
                Err(hylla_ingest::ContentRuntimeError::CorpusWidthDisagrees {
                    existing: 8,
                    declared,
                    ..
                }) if declared.get() == 16
            ));
        }

        let served = match open_corpus_for_serve(&config_b, false).await {
            Ok(served) => served,
            Err(e) => panic!("serve opens a corpus of another width: {e:#}"),
        };
        assert!(
            Storage::vector(&served.storage).is_none(),
            "the corpus opened without vectors"
        );
        match &served.width {
            Err(hylla_ingest::ContentRuntimeError::CorpusWidthDisagrees {
                existing,
                declared,
                provenance,
            }) => {
                assert_eq!(*existing, 8);
                assert_eq!(declared.get(), 16);
                assert_eq!(
                    *provenance,
                    Provenance::Settings("models.embed_content".into())
                );
            }
            other => panic!("expected the held width disagreement, got {other:?}"),
        }
        // A delete through the vector-less open still closes the retired
        // node's embedding window, so no vector outlives its node.
        Storage::apply(
            &served.storage,
            hylla_model::ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec!["src/lib.rs".into()],
                nodes: vec![hylla_test_support::fixtures::make_node(
                    &artifact,
                    "eviction-marker",
                    c2.value(),
                )],
                edges: Vec::new(),
            },
        )
        .await
        .expect("evict through the vector-less open");
        drop(served);
        let windows: Vec<(i64, Option<i64>)> = rusqlite::Connection::open(&db_path)
            .expect("open the corpus")
            .prepare(
                "SELECT snapshot_start, snapshot_end FROM node_embeddings
                 WHERE node_id = ?1 ORDER BY snapshot_start",
            )
            .expect("window query")
            .query_map([victim.core.id.as_str()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("window rows")
            .collect::<Result<_, _>>()
            .expect("window row");
        assert_eq!(
            windows,
            vec![(c1.value(), Some(c2.value()))],
            "the vector is kept and its window closed with its node"
        );
        assert!(
            on_disk_schema_declares(&db_path, "length(embedding) = 4 * 8)"),
            "node_embeddings kept its own width"
        );
        assert!(
            !on_disk_schema_declares(&db_path, "length(embedding) = 4 * 16)"),
            "the declared width was never rendered"
        );
    }

    /// A configured model with NO width fails BEFORE any corpus parent/file is
    /// created — dimension resolution precedes storage creation.
    #[tokio::test]
    async fn missing_dimension_fails_before_creating_the_corpus_file() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested").join("db.sqlite3");
        let config = pinned_root(
            dir.path(),
            &db_path,
            &[(
                "models.embed_content",
                serde_json::json!({"model": "openai/text-embedding-3-small"}),
            )],
        )
        .await;

        // Explicit match rather than `expect_err`: `SqliteStorage` is not
        // `Debug` (see the width-mismatch test).
        let err = match open_storage(&config).await {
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
    /// [`open_corpus_from`] (behind [`open_storage`] and
    /// [`open_corpus_for_serve`]), `cmd::ingest::run` and `cmd::ingest::abandon`. A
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

        let src_root =
            std::path::Path::new(hylla_config::source_root::test_package_dir_str()).join("src");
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
        // The sentinel keeps the corpus off disk; the data root keeps every
        // other resolved location out of the platform app_data_dir.
        let path = root_with_rows(
            dir.path(),
            &[(
                hylla_config::STORAGE_ROW,
                serde_json::json!({"db_path": ":memory:"}),
            )],
        )
        .await;

        // Opening + ensure_schema succeeding is the load-bearing proof: an
        // in-memory db was created and its schema initialized.
        let storage = open_storage(&path).await.expect("open in-memory storage");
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
        let config = pinned_root(dir.path(), &db_path, &[]).await;

        open_storage(&config)
            .await
            .expect("open on-disk storage, creating its parent dir");
        assert!(db_path.parent().unwrap().is_dir());
    }

    /// An environment holding nothing, so a bootstrap cascade over it is the
    /// shipped definitions alone.
    fn no_env() -> HostEnv {
        HostEnv::from_pairs(std::iter::empty::<(&str, &str)>())
    }

    /// The shipped definitions with `rows` stored over them, exactly as
    /// [`build_cascade_with_settings`] stacks them.
    fn over_rows(rows: &[(&str, serde_json::Value)]) -> Cascade {
        let mut cascade = build_cascade(&no_env()).expect("shipped");
        cascade.push(
            hylla_config::settings_row_layer(
                rows.iter().map(|(k, v)| ((*k).to_owned(), v.clone())),
            )
            .expect("rows project"),
        );
        cascade
    }

    /// With no row, the CLI's cascade still resolves every weights key from the
    /// folded shipped definition — proving the serve path never fails-loud
    /// `MissingKey` on a fresh install.
    #[test]
    fn resolve_weights_resolves_the_shipped_defaults_with_no_row() {
        let w = resolve_weights(&build_cascade(&no_env()).unwrap())
            .expect("weights resolve from defaults alone");
        assert_eq!(w.veracity_weight.value.get(), 1.0);
        assert_eq!(w.activation_weight.value.get(), 0.5);
        assert_eq!(w.decay_floor.value.get(), 0.1);
    }

    /// Both arms of the run-bounds contract, over the cascade the shipped binary
    /// itself builds rather than a hand-assembled one — a definition const that
    /// reached no binary would pass a private cascade and fail here.
    ///
    /// One observable serves both: the resolved bounds plus the layer each came
    /// from. This is the NO-FILE arm: the definition must answer and must report
    /// ITSELF as the layer that did.
    ///
    /// Split from the override arm deliberately. The two arms discriminate only
    /// when one of them can survive an unfolded definition, and an operator file
    /// declaring every key does — so a definition that reached no binary reddens
    /// exactly this test and nothing else.
    #[test]
    fn workflow_run_bounds_resolve_from_the_shipped_definition_with_no_row() {
        let shipped = hylla_config::resolve_workflow_run_bounds(&build_cascade(&no_env()).unwrap())
            .expect("the folded definition answers on a fresh install");

        assert_eq!(shipped.spawn_concurrency.value, 4);
        assert_eq!(shipped.step_concurrency.value, 8);
        assert_eq!(shipped.emitter_capacity.value, 1024);
        assert_eq!(shipped.max_retries.value, 0);
        assert_eq!(shipped.base_backoff_ms.value, 50);
        assert_eq!(shipped.max_backoff_ms.value, 5000);

        assert_eq!(
            shipped.step_concurrency.provenance,
            hylla_config::Provenance::Default
        );
        assert_eq!(
            shipped.max_backoff_ms.provenance,
            hylla_config::Provenance::Default
        );
    }

    /// The OVERRIDE arm, over the same observable: an operator row declaring
    /// every key supplies every value and is reported as their provenance.
    ///
    /// It declares all six on purpose — leaning on the definition for the rest
    /// would make this arm fail whenever the no-row arm does, and the pair would
    /// stop discriminating.
    #[test]
    fn an_operator_row_overrides_every_shipped_run_bound_and_reports_its_row() {
        let declared = hylla_config::resolve_workflow_run_bounds(&over_rows(&[(
            hylla_config::WORKFLOW_RUN_ROW,
            serde_json::json!({"spawn_concurrency": 2, "step_concurrency": 3,
                "emitter_capacity": 16, "max_retries": 5, "base_backoff_ms": 7,
                "max_backoff_ms": 77}),
        )]))
        .expect("the operator row answers");

        assert_eq!(declared.spawn_concurrency.value, 2);
        assert_eq!(declared.step_concurrency.value, 3);
        assert_eq!(declared.emitter_capacity.value, 16);
        assert_eq!(declared.max_retries.value, 5);
        assert_eq!(declared.base_backoff_ms.value, 7);
        assert_eq!(declared.max_backoff_ms.value, 77);

        let row = Provenance::Settings(hylla_config::WORKFLOW_RUN_ROW.to_owned());
        assert_eq!(declared.step_concurrency.provenance, row);
        assert_eq!(declared.max_retries.provenance, row);
    }

    /// A zero bound in the OPERATOR's own row is refused by name, through the
    /// binary's cascade — the refusal is not a property of the definition layer.
    ///
    /// Declares all six keys so the refusal is provably about the zero and not
    /// about a key the row happened to omit.
    #[test]
    fn a_zero_run_bound_in_the_operator_row_is_refused_by_name() {
        let err = hylla_config::resolve_workflow_run_bounds(&over_rows(&[(
            hylla_config::WORKFLOW_RUN_ROW,
            serde_json::json!({"spawn_concurrency": 2, "step_concurrency": 0,
                "emitter_capacity": 16, "max_retries": 5, "base_backoff_ms": 7,
                "max_backoff_ms": 77}),
        )]))
        .expect_err("zero schedules nothing; it is never `unlimited`");
        assert!(
            matches!(err, hylla_config::ConfigError::InvalidCap { key, value }
                if key == hylla_config::STEP_CONCURRENCY_KEY && value == 0)
        );
    }

    /// A `weights` row beats the compiled-in default through the exact
    /// shared-cascade precedence — the operator's rerank tuning is what
    /// `hylla serve` injects, not a silent constant.
    #[test]
    fn resolve_weights_row_overrides_a_default_key() {
        let w = resolve_weights(&over_rows(&[(
            hylla_config::WEIGHTS_ROW,
            serde_json::json!({"activation_weight": 0.75}),
        )]))
        .expect("weights resolve with a row override");
        assert_eq!(
            w.activation_weight.value.get(),
            0.75,
            "the row must beat the folded default"
        );
        // Unspecified keys still fall through to the shipped defaults.
        assert_eq!(w.veracity_weight.value.get(), 1.0);
    }

    /// An out-of-domain `weights` value is a typed fail-loud
    /// [`hylla_config::ConfigError::WeightOutOfDomain`] surfaced BEFORE serving —
    /// never a silent clamp.
    #[test]
    fn resolve_weights_out_of_domain_value_fails_loud() {
        let err = resolve_weights(&over_rows(&[(
            hylla_config::WEIGHTS_ROW,
            serde_json::json!({"activation_weight": 2.0}),
        )]))
        .expect_err("2.0 is out of [0.0, 1.0]");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::WeightOutOfDomain { .. }),
            "an out-of-domain weight must be a typed WeightOutOfDomain, got {cfg:?}"
        );
    }

    /// The binary's own cascade ships no `search.vector` definition: with
    /// nothing declared the corpus keeps no ANN index, and only a
    /// `search.vector` row names one, with exactly its declared parameters.
    #[test]
    fn resolve_vector_index_is_exact_until_declared() {
        let undeclared = resolve_vector_index(&build_cascade(&no_env()).unwrap())
            .expect("resolves with nothing declared");
        assert_eq!(
            undeclared,
            hylla_storage_sqlite::VectorIndexDeclaration::Exact
        );

        let declared = resolve_vector_index(&over_rows(&[(
            hylla_config::VECTOR_SEARCH_ROW,
            serde_json::json!({"mode": "approximate", "candidates": 128, "search_l": 300,
                "insert_l": 90, "max_neighbors": 40, "alpha": 1.3,
                "compress_neighbors": "float1bit"}),
        )]))
        .expect("declared approximate");
        let n = |v| NonZeroU32::new(v).unwrap();
        assert_eq!(
            declared,
            hylla_storage_sqlite::VectorIndexDeclaration::Approximate(
                hylla_model::AnnIndexParams::new(
                    n(300),
                    n(90),
                    n(40),
                    1.3,
                    hylla_model::NeighborCompression::Float1bit,
                )
                .unwrap()
            )
        );
    }

    /// A `gdd` row's commit identity resolves to a mapped [`CommitIdentity`] —
    /// exactly what `hylla serve` injects into
    /// `HyllaServer::with_commit_identity`.
    #[test]
    fn resolve_commit_identity_maps_configured_keys() {
        let id = resolve_commit_identity(&over_rows(&[(
            hylla_config::GDD_ROW,
            serde_json::json!({"commit_name": "Hylla Bot", "commit_email": "bot@hylla.io"}),
        )]))
        .expect("resolves")
        .expect("identity is configured");
        assert_eq!(id.name, "Hylla Bot");
        assert_eq!(id.email, "bot@hylla.io");
    }

    /// No identity keys resolve to `None` — serve skips `with_commit_identity`,
    /// boot never blocks, the commit leg alone rejects at call time.
    #[test]
    fn resolve_commit_identity_is_none_when_unset() {
        let id = resolve_commit_identity(&build_cascade(&no_env()).unwrap())
            .expect("resolves with nothing declared");
        assert!(id.is_none(), "unset identity must be None, got {id:?}");
    }

    /// A partial identity (name only) fails LOUD as a typed
    /// [`hylla_config::ConfigError::PartialGitIdentity`], never a half-signature.
    #[test]
    fn resolve_commit_identity_partial_fails_loud() {
        let err = resolve_commit_identity(&over_rows(&[(
            hylla_config::GDD_ROW,
            serde_json::json!({"commit_name": "Only Name"}),
        )]))
        .expect_err("partial identity rejected");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::PartialGitIdentity { .. }),
            "partial identity must be a typed PartialGitIdentity, got {cfg:?}"
        );
    }

    /// The CLI's own stack over a data root holding `rows`, built the way
    /// every command builds it.
    async fn cascade_over_root(
        dir: &std::path::Path,
        rows: &[(&str, serde_json::Value)],
    ) -> Cascade {
        let env = root_with_rows(dir, rows).await;
        build_cascade_with_settings(&env).await.expect("composes")
    }

    /// Undeclared, the GDD log lives under the data root: an absolute path
    /// the working dir cannot move, so a server started from a checkout never
    /// writes into it.
    #[tokio::test]
    async fn the_gdd_wal_defaults_under_the_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let wal = resolve_gdd_wal_dir(&cascade_over_root(dir.path(), &[]).await).expect("resolves");
        let state = dir.path().join("state");
        assert_eq!(std::path::Path::new(&wal), state.join("gdd-wal"));
        assert!(std::path::Path::new(&wal).is_absolute(), "{wal}");
    }

    /// A declared `gdd.wal_dir` is used as written.
    #[tokio::test]
    async fn a_declared_gdd_wal_dir_wins() {
        let dir = tempfile::tempdir().unwrap();
        let cascade = cascade_over_root(
            dir.path(),
            &[(
                hylla_config::GDD_ROW,
                serde_json::json!({"wal_dir": "/declared/wal"}),
            )],
        )
        .await;
        assert_eq!(resolve_gdd_wal_dir(&cascade).unwrap(), "/declared/wal");
    }

    /// A blank declaration would resolve against the working dir, so it is
    /// refused by name rather than used.
    #[test]
    fn a_blank_gdd_wal_dir_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut cascade =
            over_rows(&[(hylla_config::GDD_ROW, serde_json::json!({"wal_dir": "  "}))]);
        cascade.push(HostEnv::with_data_dir(&sandbox_root(dir.path())).layer());
        let err = resolve_gdd_wal_dir(&cascade).expect_err("blank refused");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::EmptyPathValue { key } if key == "gdd.wal_dir"),
            "{cfg:?}"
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
        let config = HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(root.clone()).expect("utf8 tempdir path"),
        );

        // Constructing the gate is the load-bearing proof: it opened + migrated
        // a real settings.db under the resolved root (parent created for us).
        open_trust_gate(&config)
            .await
            .expect("open real settings.db trust store");
        assert!(root.join("settings.db").is_file());
    }
}
