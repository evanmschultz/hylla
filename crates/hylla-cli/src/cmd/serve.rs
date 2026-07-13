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
use hylla_mcp::{HyllaServer, ScopeBinding};

use crate::cmd::common;

/// Serves the Hylla MCP surface over stdio until the client disconnects
/// (stdin EOF).
///
/// Binds an unrestricted [`ScopeBinding`] — per-consumer scope narrowing
/// (allow/deny kinds, languages, tool sets) is a later build unit's `.mcp.json`/
/// lagom-projection concern (see `docs/MVP_BUILD_PLAN.md`'s Lagom integration
/// note), not this command's; this CLI serves the full surface directly.
pub async fn run(config_path: Option<&Utf8Path>) -> anyhow::Result<()> {
    let storage = common::open_storage(config_path).await?;
    // The durable, config-resolved WAL home the GDD edit-session recovers
    // from — one home for the whole process, unlike the retired per-call
    // scratch dir (SPEC §6.7.6, G2).
    let wal_dir = common::resolve_gdd_wal_dir(config_path)?;
    let server =
        HyllaServer::with_gdd_wal(ScopeBinding::unrestricted(), Arc::new(storage), wal_dir);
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
