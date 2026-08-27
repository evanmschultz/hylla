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
use hylla_mcp::{
    AuthorityBinding, HyllaServer, McpError, ScopeBinding, ShadowSessionIdentity, TrustGate,
    VersionPin, VersionRange,
};

use crate::cmd::common;

/// The per-spawn AUTHORITY tuple `hylla serve` may bind (SPEC §3.1.3,
/// HYLLA.md §14.1). ATOMIC: supply all of `--artifact-id` + `--branch` +
/// `--version-pin` to serve a BOUND surface, or none to serve UNRESTRICTED — a
/// partial subset fails LOUD before storage/server startup (see [`run`]). This
/// is what W9-spawned upstreams pass; manual unrestricted serving stays the
/// default when the tuple is omitted. `--session-id`/`--shadow-id` optionally
/// pin the bound surface to one exact GDD identity; either requires the full
/// authority tuple.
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
    /// Fixed GDD edit-session id. Requires the full authority tuple. Blank or
    /// whitespace-only values are absent and cannot satisfy the write-identity
    /// gate.
    #[arg(long)]
    pub session_id: Option<String>,
    /// Fixed shadow-workspace id. Requires the full authority tuple. May be
    /// supplied with `--session-id`; the pair is one full-equality identity.
    #[arg(long)]
    pub shadow_id: Option<String>,
}

/// Converts the two loose CLI identity axes into the exact domain identity.
///
/// A supplied blank axis is semantically absent, matching
/// [`ShadowSessionIdentity::is_hollow`]. The fact that an identity flag was
/// supplied is preserved by returning `Some` even when BOTH values normalize
/// to `None`: `AuthorityBinding::from_optional_parts` can then enforce that the
/// full artifact tuple accompanies it, and [`build_server`] rejects the hollow
/// result before touching storage.
fn requested_identity(args: &ServeArgs) -> Option<ShadowSessionIdentity> {
    if args.session_id.is_none() && args.shadow_id.is_none() {
        return None;
    }
    let non_blank = |value: &Option<String>| {
        value
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .cloned()
    };
    Some(ShadowSessionIdentity {
        session_id: non_blank(&args.session_id),
        shadow_id: non_blank(&args.shadow_id),
    })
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
/// orch-only settings-admin family), the git commit identity, and the
/// content-embedding runtime — so any misconfiguration (partial authority,
/// out-of-domain weight, partial/empty identity, unrecoverable WAL, undeclared
/// or vector-less embedding) fails LOUD at construction, never mid-serve.
async fn build_server(
    config_path: Option<&Utf8Path>,
    args: &ServeArgs,
) -> anyhow::Result<HyllaServer> {
    let authority = AuthorityBinding::from_optional_parts(
        args.artifact_id.clone(),
        args.branch.clone(),
        args.version_pin.clone(),
        args.version_range.clone(),
        requested_identity(args),
    )
    .context("bind the per-spawn authority tuple")?;
    if authority
        .as_ref()
        .and_then(|binding| binding.identity.as_ref())
        .is_some_and(ShadowSessionIdentity::is_hollow)
    {
        return Err(McpError::WriteIdentityRequired.into());
    }
    let scope = ScopeBinding::unrestricted().with_authority(authority);

    // ONE cascade for BOTH the corpus width and the embedding declaration
    // resolved against it: a second cascade could answer differently after a
    // mid-run env edit and mint a runtime whose width the open index rejects.
    let (storage, cascade, embedding_dim) = common::open_corpus_with_cascade(config_path).await?;
    // EMBEDDINGS REQUIRED at the serve surface: a vector-less corpus
    // has nowhere for an embedding to land, so serving one is refused HERE,
    // before a byte is served or a corpus row is touched — never downgraded to a
    // warn-and-continue.
    let corpus_dim = embedding_dim
        .as_ref()
        .ok_or(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved)?;
    let content_embedding =
        hylla_ingest::resolve_content_embedding_runtime(&cascade, corpus_dim)
            .context("resolve the content-embedding runtime the served surface ingests through")?;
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
    let server = HyllaServer::with_gdd_wal(scope, Arc::new(storage), wal_dir, content_embedding)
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
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct ServeParser {
        #[command(flatten)]
        args: ServeArgs,
    }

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
            session_id: None,
            shadow_id: None,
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

    /// The public CLI spellings preserve both nonblank identity axes exactly.
    /// They are NOT mutually exclusive: settings binds their full pair and
    /// rejects a later divergent pair.
    #[test]
    fn parses_the_full_shadow_session_identity_pair() {
        let parsed = ServeParser::parse_from([
            "serve",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "main",
            "--version-pin",
            "@LATEST",
            "--session-id",
            "session exact",
            "--shadow-id",
            "shadow exact",
        ]);
        assert_eq!(parsed.args.session_id.as_deref(), Some("session exact"));
        assert_eq!(parsed.args.shadow_id.as_deref(), Some("shadow exact"));
    }

    /// Route the fixture embedding declaration names. Never dialled: serve
    /// RESOLVES the declaration, and only an ingest would issue a request.
    const FIXTURE_EMBED_BASE_URL: &str = "http://127.0.0.1:1/v1";

    /// Writes a serve config under a fresh tmp `data_dir` (so `settings.db` and
    /// the WAL land in the sandbox, never the cwd), with an in-memory corpus and
    /// the complete embedding declaration serve now requires. Optional
    /// `[gdd] commit_*` lines are appended verbatim.
    fn write_serve_config(dir: &std::path::Path, identity_lines: &str) -> camino::Utf8PathBuf {
        write_config_body(
            dir,
            identity_lines,
            &hylla_test_support::embed_content_declaration(FIXTURE_EMBED_BASE_URL),
        )
    }

    /// [`write_serve_config`] with the embedding declaration under the caller's
    /// control, so the undeclared arm is written from the SAME body the declared
    /// arm uses and differs in exactly that one block.
    fn write_config_body(
        dir: &std::path::Path,
        identity_lines: &str,
        embed_lines: &str,
    ) -> camino::Utf8PathBuf {
        write_config_at_db(dir, ":memory:", identity_lines, embed_lines)
    }

    /// [`write_config_body`] with `storage.db_path` under the caller's control,
    /// so the on-disk corpus route differs from the `:memory:` route in exactly
    /// that one key and nothing else.
    fn write_config_at_db(
        dir: &std::path::Path,
        db_path: &str,
        identity_lines: &str,
        embed_lines: &str,
    ) -> camino::Utf8PathBuf {
        let root = dir.join("state");
        let wal = dir.join("gdd-wal");
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("hylla.toml")).unwrap();
        let body = format!(
            "data_dir = {root:?}\n\n[storage]\ndb_path = {db_path:?}\n\n[gdd]\nwal_dir = {wal:?}\n{identity_lines}\n{embed_lines}",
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
            session_id: None,
            shadow_id: None,
        }
    }

    fn bound_args(session_id: Option<&str>, shadow_id: Option<&str>) -> ServeArgs {
        ServeArgs {
            artifact_id: Some("github.com/me/foo".into()),
            branch: Some("main".into()),
            version_pin: Some(VersionPin::Latest),
            version_range: None,
            session_id: session_id.map(str::to_owned),
            shadow_id: shadow_id.map(str::to_owned),
        }
    }

    /// WFAUTH-1: real serve construction carries the exact full identity pair
    /// into the lifetime-bound server scope. The real in-memory libsql corpus,
    /// on-disk settings.db, and startup recovery all run.
    #[tokio::test]
    async fn full_authority_binds_the_exact_shadow_session_identity() {
        let dir = tempfile::tempdir().unwrap();
        let config = write_serve_config(dir.path(), "");
        let server = build_server(
            Some(&config),
            &bound_args(Some("session exact"), Some("shadow exact")),
        )
        .await
        .expect("full authority and identity build");

        let identity = server
            .scope()
            .authority
            .as_ref()
            .and_then(|binding| binding.identity.as_ref())
            .expect("serve scope carries identity");
        assert_eq!(identity.session_id.as_deref(), Some("session exact"));
        assert_eq!(identity.shadow_id.as_deref(), Some("shadow exact"));
        assert!(dir.path().join("state").join("settings.db").is_file());
    }

    /// Identity is an authority extra: it never creates a free-floating bound
    /// writer. An impossible config path proves the typed tuple rejection wins
    /// before config resolution or storage startup.
    #[tokio::test]
    async fn identity_without_authority_fails_before_startup() {
        let dir = tempfile::tempdir().unwrap();
        let missing_config =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("missing.toml")).unwrap();
        let args = ServeArgs {
            session_id: Some("session-1".into()),
            ..unrestricted_args()
        };

        let err = build_server(Some(&missing_config), &args)
            .await
            .expect_err("identity without authority rejected");
        assert!(matches!(
            err.downcast_ref::<McpError>(),
            Some(McpError::AuthorityMissing { .. })
        ));
        assert!(!dir.path().join("state").exists());
    }

    /// A syntactically supplied but hollow identity pins no band. Even with a
    /// complete authority tuple it fails typed and before the impossible config
    /// path can be read.
    #[tokio::test]
    async fn blank_identity_fails_before_startup() {
        let dir = tempfile::tempdir().unwrap();
        let missing_config =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("missing.toml")).unwrap();
        let args = bound_args(Some("   "), Some(""));

        let err = build_server(Some(&missing_config), &args)
            .await
            .expect_err("hollow identity rejected");
        assert!(matches!(
            err.downcast_ref::<McpError>(),
            Some(McpError::WriteIdentityRequired)
        ));
        assert!(!dir.path().join("state").exists());
    }

    /// A blank axis is absent rather than a distinct equality value; the other
    /// nonblank axis remains the exact identity.
    #[tokio::test]
    async fn blank_axis_normalizes_to_absent_beside_a_nonblank_axis() {
        let dir = tempfile::tempdir().unwrap();
        let config = write_serve_config(dir.path(), "");
        let server = build_server(Some(&config), &bound_args(Some(" \t"), Some("shadow-1")))
            .await
            .expect("one nonblank axis is a valid identity");

        let identity = server
            .scope()
            .authority
            .as_ref()
            .and_then(|binding| binding.identity.as_ref())
            .expect("serve scope carries identity");
        assert_eq!(identity.session_id, None);
        assert_eq!(identity.shadow_id.as_deref(), Some("shadow-1"));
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

    /// EMBEDDINGS REQUIRED at the serve surface: an otherwise-complete config
    /// with NO `models.embed_content` is refused with the typed
    /// [`hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved`] — never
    /// downgraded to a vector-less serve. Driven through [`run`], so the refusal
    /// also proves control never reaches `serve_stdio` and no byte is served.
    /// The absent `settings.db` is the no-mutation half: every later wiring step
    /// that would touch durable state is downstream of this reject.
    #[tokio::test]
    async fn undeclared_embed_content_refuses_to_serve() {
        let dir = tempfile::tempdir().unwrap();
        let config = write_config_body(dir.path(), "", "");

        let err = run(Some(&config), &unrestricted_args())
            .await
            .expect_err("a vector-less corpus must not be served");
        assert!(
            matches!(
                err.downcast_ref::<hylla_ingest::ContentRuntimeError>(),
                Some(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved)
            ),
            "got {err:#}"
        );
        assert!(
            !dir.path().join("state").join("settings.db").exists(),
            "the reject precedes every durable-state step"
        );
    }

    /// The same refusal on the DEFAULT on-disk corpus route, where the
    /// `:memory:` arm above cannot see the filesystem at all. MEASURED
    /// behaviour, locked as measured: the opener's `create_dir_all` +
    /// `open_local` + `ensure_schema` all run BEFORE the reject, so the refusal
    /// leaves a real, fully schema'd, ROW-LESS, vector-less corpus behind that
    /// no error or report names. Reading a page back through the residue is the
    /// schema proof — a bare file would surface a missing-table
    /// [`hylla_storage::StorageError`] instead of an empty page. `settings.db`
    /// still never appears, so the reject's placement relative to every OTHER
    /// durable-state step is unchanged by the route.
    #[tokio::test]
    async fn undeclared_embed_content_refuses_to_serve_on_an_on_disk_corpus() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = dir.path().join("corpus").join("hylla.db");
        let config = write_config_at_db(dir.path(), corpus.to_str().unwrap(), "", "");

        let err = run(Some(&config), &unrestricted_args())
            .await
            .expect_err("a vector-less corpus must not be served");
        assert!(
            matches!(
                err.downcast_ref::<hylla_ingest::ContentRuntimeError>(),
                Some(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved)
            ),
            "got {err:#}"
        );
        assert!(
            corpus.is_file(),
            "the corpus file the opener creates before the reject survives it"
        );
        let residue = hylla_storage_libsql::LibsqlStorage::open_local(corpus.to_str().unwrap())
            .await
            .expect("the residue reopens");
        let page = residue
            .nodes_page(
                hylla_model::NodeQuery::default(),
                std::num::NonZeroU32::new(8).unwrap(),
                None,
            )
            .await
            .expect("the residue carries the full schema, not an empty file");
        assert!(page.items.is_empty(), "the reject writes no corpus rows");
        assert!(
            !dir.path().join("state").join("settings.db").exists(),
            "the reject still precedes every durable-state step but the corpus open"
        );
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
