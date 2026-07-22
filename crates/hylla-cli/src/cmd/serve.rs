//! `hylla serve` — serves the Hylla MCP surface over stdio.
//!
//! **STDOUT PROTOCOL PURITY** (this build unit's acceptance criterion):
//! while serving, stdout must carry ONLY the MCP JSON-RPC stream `rmcp`'s
//! stdio transport writes — every diagnostic goes to stderr via
//! `tracing`'s `stderr` writer (`main.rs`'s `init_tracing`). This is why
//! [`run`] returns `Result<(), anyhow::Error>` rather than a
//! [`crate::report::Report`]: `cmd::run`'s dispatcher (see its doc) never
//! calls `Report::print` for `serve`, so nothing this crate writes can ever
//! land on stdout during (or after) a serve session.

use std::sync::Arc;

use anyhow::Context;
use camino::Utf8Path;
use clap::Args;
use hylla_mcp::{AuthorityBinding, HyllaServer, ScopeBinding, TrustGate, VersionPin, VersionRange};

use crate::cmd::common;

/// The per-spawn AUTHORITY tuple `hylla serve` may bind (SPEC §3.1.3,
/// HYLLA.md §14.1). ATOMIC: supply all of `--artifact-id` + `--branch` +
/// `--version-pin` to serve a BOUND surface, or none to serve UNRESTRICTED — a
/// partial subset fails LOUD before storage/server startup (see [`run`]). This
/// is what W9-spawned upstreams pass; manual unrestricted serving stays the
/// default when the tuple is omitted.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Pinned artifact id (e.g. `github.com/me/foo`). Part of the required
    /// authority tuple — all-or-none with `--branch`/`--version-pin`.
    #[arg(long)]
    pub artifact_id: Option<String>,
    /// Pinned branch. Part of the required authority tuple.
    #[arg(long)]
    pub branch: Option<String>,
    /// Version pin: `@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` |
    /// `git_hash:<hash>`. Part of the required authority tuple; `@LATEST`
    /// resolves to a concrete snapshot at bind time.
    #[arg(long)]
    pub version_pin: Option<VersionPin>,
    /// Optional fixed version window for diff reads: `<lower>..<upper>` (either
    /// side omissible). Only meaningful alongside the full required tuple.
    #[arg(long)]
    pub version_range: Option<VersionRange>,
}

/// Serves the Hylla MCP surface over stdio until the client disconnects
/// (stdin EOF).
///
/// Builds the [`ScopeBinding`] FIRST — an invalid/partial authority tuple is a
/// typed failure raised BEFORE storage or the server is touched (AC5), so a
/// misconfigured lagom spawn never opens a db or serves a byte. With no tuple
/// the binding is unrestricted (manual full-surface serving); per-kind/language/
/// tool narrowing remains a later `.mcp.json`/lagom concern.
pub async fn run(config_path: Option<&Utf8Path>, args: &ServeArgs) -> anyhow::Result<()> {
    let server = build_server(config_path, args).await?;
    tracing::info!("hylla: serving MCP over stdio");
    hylla_mcp::serve_stdio(server)
        .await
        .context("serve MCP over stdio")?;
    tracing::info!("hylla: stdio client disconnected, server stopped");
    Ok(())
}

/// Builds the fully-wired, crash-recovered [`HyllaServer`] `run` serves — the
/// testable seam (`run` adds only the blocking stdio transport on top, which a
/// unit test cannot exercise without a live client). EVERY fallible resolution
/// runs HERE, before a byte is served: the authority tuple, storage, WAL home,
/// weights, the real settings.db (wired to BOTH the trust store and the
/// orch-only settings-admin family), and the git commit identity — so
/// any misconfiguration (partial authority, out-of-domain weight, partial/empty
/// identity, unrecoverable WAL) fails LOUD at construction, never mid-serve.
async fn build_server(
    config_path: Option<&Utf8Path>,
    args: &ServeArgs,
) -> anyhow::Result<HyllaServer> {
    let authority = AuthorityBinding::from_optional_parts(
        args.artifact_id.clone(),
        args.branch.clone(),
        args.version_pin.clone(),
        args.version_range.clone(),
        None,
    )
    .context("bind the per-spawn authority tuple")?;
    let scope = ScopeBinding::unrestricted().with_authority(authority);

    let storage = common::open_storage(config_path).await?;
    // The durable, config-resolved WAL home the GDD edit-session recovers
    // from — one home for the whole process, unlike the retired per-call
    // scratch dir (SPEC §6.7.6, G2).
    let wal_dir = common::resolve_gdd_wal_dir(config_path)?;
    // Resolve the weighted-graph rerank tuning (SPEC §14.4) through the ONE
    // config cascade and inject it — WITHOUT this the served rank silently
    // falls back to `HyllaServer`'s compiled-in defaults and the operator's
    // `[weights]` config is dead. Fail-loud here (before serving a byte) on any
    // out-of-domain/missing/non-numeric value per weights.rs validation.
    let weights = common::resolve_weights(config_path)?;
    // The ONE production settings.db handle, opened ONCE and wired to BOTH
    // surfaces it feeds (below): the trust store (DL-1/DL-10/DL-12) every
    // GDD/edit leg consults before touching disk, AND the orch-only
    // `hylla_settings_model_*` admin family (EM4B/DL-89). Two independently
    // opened handles onto the same file would drift under WAL and waste an fd,
    // so `with_trust` gets a `TrustGate` over a CLONE (SettingsDb is Clone —
    // shared connection) and `with_settings` gets the original.
    let settings = common::open_settings_db(config_path).await?;
    // The config-resolved git commit identity (`gdd.commit_name`/`_email`).
    // `None` = unset: skip injection so boot never blocks non-GDD usage — the
    // GDD-commit leg ALONE then fail-loud rejects (`CommitIdentityUnset`) at call
    // time rather than reading the ambient gitconfig (HYLLA.md §14.1). A
    // partial/empty identity already failed LOUD inside `resolve_commit_identity`
    // (before serving a byte), never a silent half-signature.
    let commit_identity = common::resolve_commit_identity(config_path)?;
    let server = HyllaServer::with_gdd_wal(scope, Arc::new(storage), wal_dir)
        .with_weights(weights)
        .with_trust(TrustGate::new(settings.clone()))
        // Wire the orch-only settings-admin family (EM4B/DL-89) so the
        // `hylla_settings_model_*` tools this surface ADVERTISES actually reach
        // a real store rather than fail-loud `SettingsNotConfigured`. Only an
        // UNBOUND (orchestrator) serve passes `enforce_orch_only`; a lagom-bound
        // spawn is structurally refused regardless, so wiring it unconditionally
        // is safe.
        .with_settings(settings);
    let server = match commit_identity {
        Some(identity) => server.with_commit_identity(identity),
        None => server,
    };
    // Startup crash-recovery: converge any edit-session intent a prior
    // process left dangling BEFORE serving (SPEC §6.7.6 step 5). Fail loud —
    // a WAL that cannot be recovered must not be silently served over.
    //
    // `recover_gdd` converges the WAL edit INTENT only; the working GRAPH rows a
    // crashed session left in the corpus db survive untouched. The SESSION half
    // of crash-recovery is lazy + first-write-gated, NOT a boot sweep: this fresh
    // process's `gdd_adopted_bands` starts EMPTY, so the first GDD edit against a
    // stranded band is refused (`StaleWorkingBand` → resume|abandon) rather than
    // silently continued (HYLLA.md universal crash-recovery).
    server
        .recover_gdd()
        .context("recover GDD edit-session WAL on startup")?;
    Ok(server)
}

#[cfg(test)]
mod tests {
    use hylla_mcp::McpError;

    use super::*;

    /// AC5: a PARTIAL authority tuple (`--artifact-id` without `--branch`/
    /// `--version-pin`) fails LOUD from [`run`] with the typed
    /// `authority-missing` condition BEFORE any storage/server is opened — the
    /// build happens first, so no db is touched. `config_path` is irrelevant
    /// because control never reaches `open_storage`.
    #[tokio::test]
    async fn partial_authority_tuple_fails_before_startup() {
        let args = ServeArgs {
            artifact_id: Some("github.com/me/foo".into()),
            branch: None,
            version_pin: None,
            version_range: None,
        };
        let err = run(None, &args).await.expect_err("partial tuple rejected");
        let mcp = err
            .downcast_ref::<McpError>()
            .expect("typed McpError survives the anyhow context");
        assert!(matches!(mcp, McpError::AuthorityMissing { .. }));
    }

    /// A version-pin spelling clap can't parse is rejected at ARG-parse time
    /// (typed `AuthorityParseError` Display), never silently coerced.
    #[test]
    fn version_pin_arg_rejects_unknown_scheme() {
        let err = "bogus".parse::<VersionPin>().unwrap_err();
        assert!(err.to_string().contains("invalid version_pin"));
    }

    /// Writes a serve config under a fresh tmp `data_dir` (so `settings.db` and
    /// the WAL land in the sandbox, never the cwd), with an in-memory corpus.
    /// Optional `[gdd] commit_*` lines are appended verbatim.
    fn write_serve_config(dir: &std::path::Path, identity_lines: &str) -> camino::Utf8PathBuf {
        let root = dir.join("state");
        let wal = dir.join("gdd-wal");
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("hylla.toml")).unwrap();
        let body = format!(
            "data_dir = {root:?}\n\n[storage]\ndb_path = \":memory:\"\n\n[gdd]\nwal_dir = {wal:?}\n{identity_lines}",
            root = root.to_str().unwrap(),
            wal = wal.to_str().unwrap(),
        );
        std::fs::write(&path, body).unwrap();
        path
    }

    fn unrestricted_args() -> ServeArgs {
        ServeArgs {
            artifact_id: None,
            branch: None,
            version_pin: None,
            version_range: None,
        }
    }

    /// End-to-end serve construction: a full config (real tmp `data_dir` +
    /// in-memory corpus + `[gdd]` commit identity) resolves the identity, opens
    /// the REAL settings.db trust store, wires both into a [`HyllaServer`], and
    /// runs crash-recovery — all without serving a byte. Proves the identity +
    /// trust seams `run` depends on are reachable through `hylla serve` wiring,
    /// and that a first serve on a fresh machine creates its settings.db.
    #[tokio::test]
    async fn full_identity_config_builds_a_wired_server() {
        let dir = tempfile::tempdir().unwrap();
        let config = write_serve_config(
            dir.path(),
            "commit_name = \"Hylla Bot\"\ncommit_email = \"bot@hylla.io\"\n",
        );

        let server = build_server(Some(&config), &unrestricted_args())
            .await
            .expect("full config builds a wired server");
        // Unrestricted manual-serve surface: every committed tool is visible
        // (proves the built server is live, not a stub).
        assert!(server.scope().allows_tool("hylla_gdd_commit"));
        // The trust store the build wired is the REAL on-disk settings.db.
        assert!(dir.path().join("state").join("settings.db").is_file());
    }

    /// A serve config with an in-memory corpus + no commit identity still
    /// builds: boot never blocks non-GDD usage (the commit leg alone rejects at
    /// call time). The real trust store is wired regardless.
    #[tokio::test]
    async fn config_without_identity_still_builds() {
        let dir = tempfile::tempdir().unwrap();
        let config = write_serve_config(dir.path(), "");
        build_server(Some(&config), &unrestricted_args())
            .await
            .expect("no-identity config still builds");
        assert!(dir.path().join("state").join("settings.db").is_file());
    }

    /// A PARTIAL commit identity (`commit_name` without `commit_email`) fails
    /// LOUD at serve construction with the typed
    /// [`hylla_config::ConfigError::PartialGitIdentity`] — never a silent
    /// half-signature, never a byte served.
    #[tokio::test]
    async fn partial_identity_config_fails_loud_before_serving() {
        let dir = tempfile::tempdir().unwrap();
        let config = write_serve_config(dir.path(), "commit_name = \"Only Name\"\n");

        let err = build_server(Some(&config), &unrestricted_args())
            .await
            .expect_err("partial identity rejected");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::PartialGitIdentity { .. }),
            "partial identity must be a typed PartialGitIdentity, got {cfg:?}"
        );
    }
}
