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
use hylla_mcp::{AuthorityBinding, HyllaServer, ScopeBinding, VersionPin, VersionRange};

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
    let server = HyllaServer::with_gdd_wal(scope, Arc::new(storage), wal_dir).with_weights(weights);
    // Startup crash-recovery: converge any edit-session intent a prior
    // process left dangling BEFORE serving (SPEC §6.7.6 step 5). Fail loud —
    // a WAL that cannot be recovered must not be silently served over.
    server
        .recover_gdd()
        .context("recover GDD edit-session WAL on startup")?;

    tracing::info!("hylla: serving MCP over stdio");
    hylla_mcp::serve_stdio(server)
        .await
        .context("serve MCP over stdio")?;
    tracing::info!("hylla: stdio client disconnected, server stopped");
    Ok(())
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
}
