//! The `hylla` binary: parses the CLI, installs the shared log seam on stderr
//! (never stdout — see [`hylla_cli::cmd::serve`]'s doc), and dispatches through
//! [`hylla_cli::cmd::run`].

use clap::Parser;
use hylla_cli::cmd::{Cli, Commands, run};
use hylla_cli::failure::Failure;
use hylla_log::{LogBridge, LogSink, init_logging_to};

fn main() -> std::process::ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("hylla: start the async runtime: {err}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(hylla_main());
    // Everything this process owes is done once `hylla_main` returns. A read of stdin cannot be
    // cancelled and a runtime drop waits on it, so a serve that failed would otherwise live on
    // until its client closed stdin.
    runtime.shutdown_background();
    code
}

async fn hylla_main() -> std::process::ExitCode {
    // First, before logging or clap: a spawned agent's MCP entry launched this binary as its
    // lagom gate, and stdout is that agent's JSON-RPC channel from the first byte. Absent from
    // `--help` because it is Hylla's own plumbing, not a command anyone types.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(invocation) = hylla_harness::gate_invocation(&argv) {
        let served = match invocation {
            Ok(invocation) => hylla_harness::serve_gate(invocation).await,
            Err(e) => Err(e),
        };
        return match served {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hylla gate: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }

    // STDERR is load-bearing: every `tracing::*!` call in this binary and its
    // dependencies must stay off the stdout `rmcp`'s stdio transport owns.
    // `Capture` because nothing else in this process claims the `log` logger,
    // and a dependency's `log` record dropped on the floor is a silent cap.
    if let Err(refusal) = init_logging_to(LogBridge::Capture, LogSink::Stderr) {
        // Printed, not logged: the seam refused, so there is no subscriber to
        // carry it — and stderr is the only stream this host may use.
        eprintln!("{refusal}");
        return std::process::ExitCode::FAILURE;
    }
    let cli = Cli::parse();
    let json = cli.json;
    // `serve` owns stdout for JSON-RPC, so even its failure object stays off it.
    let json_failure = json && !matches!(cli.command, Commands::Serve(_));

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
            Failure::from_error(&err).print(json_failure);
            std::process::ExitCode::FAILURE
        }
    }
}
