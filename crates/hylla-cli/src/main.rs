//! The `hylla` binary: parses the CLI, initializes tracing to stderr (never
//! stdout — see [`hylla_cli::cmd::serve`]'s doc), and dispatches through
//! [`hylla_cli::cmd::run`].

use clap::Parser;
use hylla_cli::cmd::{Cli, run};

/// Initializes the global tracing subscriber writing exclusively to
/// stderr. This is the load-bearing half of `serve`'s stdout protocol
/// purity guarantee: every `tracing::*!` call anywhere in this binary or
/// its dependencies lands on stderr, never mixing with the MCP JSON-RPC
/// stream `rmcp`'s stdio transport writes to stdout.
fn init_tracing() {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    init_tracing();
    let cli = Cli::parse();
    let json = cli.json;

    match run(cli).await {
        Ok(Some(report)) => {
            // Print first (the committed report stays visible even on a
            // reported-not-fatal failure), then let the report decide the exit
            // status — a `--doi` bind failure prints its counts yet exits
            // non-zero (DL-46).
            report.print(json);
            report.exit_code()
        }
        Ok(None) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
