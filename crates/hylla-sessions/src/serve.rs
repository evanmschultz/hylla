//! The daemon's command line, shared by this crate's own binary and by an app
//! that runs the daemon from its own executable, so one install carries it.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};

/// The first argument that turns an app's executable into the daemon; what
/// follows it is this crate's own command line.
pub const APP_ARG: &str = "sessions-daemon";

#[derive(Parser)]
#[command(
    name = "hylla-sessions",
    about = "Owns terminal sessions so they outlive the app"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct Bounds {
    /// A client that stops reading for this long is dropped.
    #[arg(long)]
    client_write_timeout_ms: u64,
    /// A connection that has not sent its whole first frame within
    /// this long is dropped.
    #[arg(long)]
    open_timeout_ms: u64,
    /// A shell that takes none of its pending input for this long ends
    /// the writing client's connection; the session keeps running.
    #[arg(long)]
    input_timeout_ms: u64,
}

#[derive(Subcommand)]
enum Command {
    /// Serve sessions on a unix socket until killed.
    Serve {
        #[arg(long)]
        socket: PathBuf,
        #[command(flatten)]
        bounds: Bounds,
    },
    /// Take every session over from the daemon that started this one, then
    /// serve them. Started by a handover, never by hand.
    #[command(hide = true)]
    Import {
        #[arg(long)]
        channel_fd: i32,
        #[arg(long)]
        timeout_ms: u64,
        #[command(flatten)]
        bounds: Bounds,
    },
    /// Ask the daemon on `socket` to hand every session to a new daemon
    /// started from its own executable, which must be `exe`. Prints the new
    /// daemon's pid; on failure the old daemon still serves everything.
    Handover {
        #[arg(long)]
        socket: PathBuf,
        #[arg(long)]
        exe: PathBuf,
        /// The whole handover's bound.
        #[arg(long)]
        timeout_ms: u64,
        /// How long to wait for the answer.
        #[arg(long)]
        reply_timeout_ms: u64,
    },
}

/// Parses `args`, the first being the program's name, and serves until
/// killed. An error is printed and becomes a failing exit status.
pub fn main_from(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    let args: Vec<OsString> = args.into_iter().collect();
    let relaunch = relaunch(&args);
    match run(Cli::parse_from(args), relaunch) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Not `eprintln!`, which panics when stderr's reader has gone.
            let _ = writeln!(io::stderr(), "hylla-sessions: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// How to start this same executable as a daemon again: an app runs it
/// behind [`APP_ARG`], this crate's own binary directly.
fn relaunch(args: &[OsString]) -> Option<Vec<OsString>> {
    let exe = std::env::current_exe().ok()?;
    let mut prefix = vec![exe.into_os_string()];
    if args.first().is_some_and(|a| a == APP_ARG) {
        prefix.push(APP_ARG.into());
    }
    Some(prefix)
}

fn run(cli: Cli, relaunch: Option<Vec<OsString>>) -> anyhow::Result<()> {
    match cli.command {
        Command::Serve { socket, bounds } => {
            crate::leave_launcher_session()?;
            let daemon = crate::Daemon::bind(crate::Config {
                socket: socket.clone(),
                client_write_timeout: Duration::from_millis(bounds.client_write_timeout_ms),
                open_timeout: Duration::from_millis(bounds.open_timeout_ms),
                input_timeout: Duration::from_millis(bounds.input_timeout_ms),
                relaunch,
            })?;
            // A daemon already bound must go on to serve whether or not this
            // line can be written.
            let _ = writeln!(io::stderr(), "hylla-sessions: serving {}", socket.display());
            daemon.serve()?;
        }
        Command::Import {
            channel_fd,
            timeout_ms,
            bounds,
        } => {
            crate::leave_launcher_session()?;
            // SAFETY: the old daemon placed the channel on this descriptor
            // for this process alone, and nothing else here opened it.
            let channel = unsafe { OwnedFd::from_raw_fd(channel_fd) };
            let relaunch =
                relaunch.ok_or_else(|| anyhow::anyhow!("this program's own path is unknown"))?;
            let (daemon, socket) = crate::handover::take(crate::handover::Import {
                channel,
                timeout: Duration::from_millis(timeout_ms),
                client_write_timeout: Duration::from_millis(bounds.client_write_timeout_ms),
                open_timeout: Duration::from_millis(bounds.open_timeout_ms),
                input_timeout: Duration::from_millis(bounds.input_timeout_ms),
                relaunch,
            })?;
            let _ = writeln!(
                io::stderr(),
                "hylla-sessions: serving {} (taken over)",
                socket.display()
            );
            daemon.serve()?;
        }
        Command::Handover {
            socket,
            exe,
            timeout_ms,
            reply_timeout_ms,
        } => {
            let request = crate::proto::Handover {
                exe: exe.display().to_string(),
                timeout_ms,
                client_write_timeout_ms: None,
                open_timeout_ms: None,
                input_timeout_ms: None,
            };
            let pid = crate::client::handover(
                &socket,
                &request,
                Duration::from_millis(reply_timeout_ms),
            )?;
            let _ = writeln!(io::stdout(), "{pid}");
        }
    }
    Ok(())
}
