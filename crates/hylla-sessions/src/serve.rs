//! The daemon's command line, shared by this crate's own binary and by an app
//! that runs the daemon from its own executable, so one install carries it.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};

/// The first argument that turns an app's executable into the daemon; what
/// follows it is this crate's own command line.
pub const APP_ARG: &str = "sessions-daemon";

/// The daemon's own program, a file beside the app's executable. A process
/// is listed under the name of the file it runs, so a daemon run from the
/// app's executable reads as the app in `ps` and Activity Monitor, and a
/// person ending what looks like a stuck app ends every terminal with it.
pub const PROGRAM: &str = "hylla-sessions";

/// Where the daemon's own program sits for an app whose executable is `exe`.
pub fn program_beside(exe: &Path) -> Option<PathBuf> {
    exe.parent().map(|dir| dir.join(PROGRAM))
}

/// An app's entry for `argv`, its whole command line: `Some` with the exit
/// status when the app was started as the daemon ([`APP_ARG`] first), `None`
/// when it should go on as whatever else it is.
pub fn app_entry(argv: &[OsString]) -> Option<ExitCode> {
    if argv.get(1).is_some_and(|a| a == APP_ARG) {
        return Some(main_from(argv.iter().skip(1).cloned()));
    }
    None
}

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
    /// Print, as one JSON line, which daemon serves `socket`: its pid and the
    /// program it runs. Starts nothing.
    Identify {
        #[arg(long)]
        socket: PathBuf,
        #[arg(long)]
        timeout_ms: u64,
    },
    /// Print, as one JSON line, every session the daemon on `socket` holds.
    /// Starts nothing.
    List {
        #[arg(long)]
        socket: PathBuf,
        #[arg(long)]
        timeout_ms: u64,
    },
}

/// Parses `args`, the first being the program's name, and serves until
/// killed. An error is printed and becomes a failing exit status.
pub fn main_from(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    let args: Vec<OsString> = args.into_iter().collect();
    let relaunch = relaunch(&args);
    let own_program_args = args
        .first()
        .is_some_and(|a| a == APP_ARG)
        .then(|| args[1..].to_vec());
    match run(Cli::parse_from(args), relaunch, own_program_args) {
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

/// Replaces this process with the daemon's own program beside this executable,
/// given `args`. Returns only on failure, which the old daemon sees as the new
/// one exiting, and rolls back.
fn become_own_program(args: &[OsString]) -> anyhow::Error {
    use std::os::unix::process::CommandExt;
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return anyhow::anyhow!("this program's own path is unknown: {e}"),
    };
    let Some(program) = program_beside(&exe) else {
        return anyhow::anyhow!("{} has no folder to find {PROGRAM} in", exe.display());
    };
    if !program.is_file() {
        return anyhow::anyhow!(
            "the session daemon's own program {} is missing; the terminals stay with the daemon \
             that has them",
            program.display()
        );
    }
    let e = std::process::Command::new(&program).args(args).exec();
    anyhow::anyhow!("{} did not start: {e}", program.display())
}

/// What a daemon process does first on either way in, a fresh serve or an
/// import, before it can start or take over a single shell.
fn become_daemon() -> Result<(), crate::DaemonError> {
    crate::leave_launcher_session()?;
    crate::daemon::keep_children_for_the_waiter()
}

fn run(
    cli: Cli,
    relaunch: Option<Vec<OsString>>,
    own_program_args: Option<Vec<OsString>>,
) -> anyhow::Result<()> {
    match cli.command {
        Command::Serve { socket, bounds } => {
            become_daemon()?;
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
            // A daemon an older app ran from its own executable restarts that
            // executable to hand over. The new daemon becomes its own program
            // here, before reading a byte: exec keeps this pid, which the old
            // daemon is watching, and the channel, which is not close-on-exec.
            if let Some(args) = &own_program_args {
                return Err(become_own_program(args));
            }
            become_daemon()?;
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
        Command::Identify { socket, timeout_ms } => {
            let identity = crate::identify(&socket, Duration::from_millis(timeout_ms))?;
            writeln!(io::stdout(), "{}", serde_json::to_string(&identity)?)?;
        }
        Command::List { socket, timeout_ms } => {
            let listed = crate::list(&socket, Duration::from_millis(timeout_ms))?;
            writeln!(io::stdout(), "{}", serde_json::to_string(&listed)?)?;
        }
    }
    Ok(())
}
