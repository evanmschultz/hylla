//! The `hylla` binary's whole run, as a library call, so a host that names its own executable as
//! its agents' MCP server answers `serve` exactly as `hylla` does, and a host launched under the
//! command's own name is the whole CLI.

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use hylla_log::{HeldTarget, LogBridge, LogSink, init_logging_held};
/// The run refuses a `{hylla}` route not starting with this, so what a host claims and what a
/// route may ask of it are one constant.
pub use hylla_runtime::serve_binding::SERVE_SUBCOMMAND;

use crate::cmd::{Cli, Commands, run};
use crate::failure::Failure;

/// rmcp writes every request it receives and every response it sends whole at DEBUG, and every
/// event at TRACE: a tool call's arguments, a launch's prompt among them. No declaration lifts it
/// above INFO in this host.
const RMCP_HELD: HeldTarget = HeldTarget {
    target: "rmcp",
    at_most: tracing::Level::INFO,
    because: "rmcp's request and response records carry tool arguments whole",
};

/// The name a shell runs. A host linked onto PATH under it answers as this CLI.
pub const COMMAND_NAME: &str = "hylla";

/// Whether `args` (program first) was launched under [`COMMAND_NAME`], as through a link on PATH.
///
/// The file name is compared exactly, byte for byte: macOS volumes are case-insensitive by
/// default, and the desktop app's own `Hylla` binary must stay the app when opened from Finder.
#[must_use]
pub fn invoked_as_command(args: &[OsString]) -> bool {
    args.first()
        .and_then(|program| Path::new(program).file_name())
        .is_some_and(|name| name == COMMAND_NAME)
}

/// `None` unless `args` (program first) asks for [`SERVE_SUBCOMMAND`]; otherwise the served
/// process's exit. Only `serve` is claimed here; the rest of the CLI answers only under
/// [`COMMAND_NAME`] (see [`invoked_as_command`]).
#[must_use]
pub fn serve_main(args: Vec<OsString>) -> Option<ExitCode> {
    if args.get(1).is_none_or(|a| a != SERVE_SUBCOMMAND) {
        return None;
    }
    Some(main_with(args))
}

/// Parses `args` (program first) as the `hylla` command line and runs it to its exit.
#[must_use]
pub fn main_with(args: Vec<OsString>) -> ExitCode {
    // A host program, never a test: an embedding key this process lacks is read from a new
    // terminal (card 82aac4a9-1203-46f7-8272-88dd3d0837ad).
    hylla_ingest::content_runtime::read_keys_from_terminal(
        hylla_config::EnvThenLoginShell::login_shell(),
        hylla_sessions::fork_lock(),
    );
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("hylla: start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(hylla_main(args));
    // Everything this process owes is done once `hylla_main` returns. A read of stdin cannot be
    // cancelled and a runtime drop waits on it, so a serve that failed would otherwise live on
    // until its client closed stdin.
    runtime.shutdown_background();
    code
}

async fn hylla_main(args: Vec<OsString>) -> ExitCode {
    // First, before logging or clap: a spawned agent's MCP entry launched this binary as its
    // lagom gate, and stdout is that agent's JSON-RPC channel from the first byte. Absent from
    // `--help` because it is Hylla's own plumbing, not a command anyone types.
    if let Some(invocation) = hylla_harness::gate_invocation(&args) {
        let served = match invocation {
            Ok(invocation) => hylla_harness::serve_gate(invocation).await,
            Err(e) => Err(e),
        };
        return match served {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hylla gate: {e}");
                ExitCode::FAILURE
            }
        };
    }

    // STDERR is load-bearing: every `tracing::*!` call in this binary and its
    // dependencies must stay off the stdout `rmcp`'s stdio transport owns.
    // `Capture` because nothing else in this process claims the `log` logger,
    // and a dependency's `log` record dropped on the floor is a silent cap.
    // rmcp is held at INFO (see `RMCP_HELD`), and the seam says so when RUST_LOG asks for more.
    if let Err(refusal) = init_logging_held(LogBridge::Capture, LogSink::Stderr, &[RMCP_HELD]) {
        // Printed, not logged: the seam refused, so there is no subscriber to
        // carry it — and stderr is the only stream this host may use.
        eprintln!("{refusal}");
        return ExitCode::FAILURE;
    }
    let cli = Cli::parse_from(args);
    let json = cli.json;
    // `serve` owns stdout for JSON-RPC, so even its failure object stays off it.
    let json_failure = json && !matches!(cli.command, Commands::Serve(_));

    match run(cli).await {
        Ok(Some(report)) => {
            // Print first (the committed report stays visible even on a
            // reported-not-fatal failure), then let the report decide the exit
            // status — a `--doi` bind failure prints its counts yet exits
            // non-zero.
            report.print(json);
            report.exit_code()
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(err) => {
            Failure::from_error(&err).print(json_failure);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(tokens: &[&str]) -> Vec<OsString> {
        tokens.iter().map(OsString::from).collect()
    }

    /// Everything but `serve` in first place is left to the host: a gate argv, another command,
    /// a flag ahead of `serve`, and no argument at all.
    #[test]
    fn only_serve_in_first_place_is_claimed() {
        for tokens in [
            &["app"][..],
            &["app", "ingest", "repo", "."],
            &["app", "--json", "serve"],
            &["app", "lagom-gate", "refire", "--record", "/m"],
            &["app", "serves"],
        ] {
            assert!(serve_main(argv(tokens)).is_none(), "{tokens:?}");
        }
    }

    /// A link named `hylla` on PATH makes the host the CLI; the app's own binary, however it is
    /// spelled or wherever it sits, stays the app.
    #[test]
    fn only_the_exact_command_name_is_the_cli() {
        for program in [
            "hylla",
            "/Users/me/.local/bin/hylla",
            "./hylla",
            "/Applications/Hylla.app/Contents/MacOS/../../../../usr/bin/hylla",
        ] {
            assert!(invoked_as_command(&argv(&[program, "--help"])), "{program}");
        }
        for program in [
            "/Applications/Hylla.app/Contents/MacOS/Hylla",
            "HYLLA",
            "hylla-app",
            "hylla.exe",
            "",
        ] {
            assert!(!invoked_as_command(&argv(&[program])), "{program}");
        }
        assert!(!invoked_as_command(&[]));
    }
}
