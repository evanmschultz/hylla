//! The daemon's command line, shared by this crate's own binary and by an app
//! that runs the daemon from its own executable, so one install carries it.

use std::any::Any;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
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
    app_entry_with(argv, None)
}

/// [`app_entry`], with `hook` run inside the daemon before it serves; see
/// [`ServeHook`].
pub fn app_entry_with(argv: &[OsString], hook: Option<ServeHook>) -> Option<ExitCode> {
    if argv.get(1).is_some_and(|a| a == APP_ARG) {
        return Some(main_from_with(argv.iter().skip(1).cloned(), hook));
    }
    None
}

/// How a daemon process came to hold its socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// It bound the socket itself.
    Serve,
    /// It took the socket and every terminal over from an older daemon.
    Import,
}

/// What a [`ServeHook`] is told about the daemon process it runs in.
pub struct HookContext<'a> {
    socket: &'a Path,
    start: Start,
}

impl HookContext<'_> {
    /// The socket this daemon serves. A daemon that took over has an empty
    /// environment, so a host finds its own files from this path, never from
    /// the environment.
    pub fn socket(&self) -> &Path {
        self.socket
    }

    /// Whether this daemon bound its socket or took it over.
    pub fn start(&self) -> Start {
        self.start
    }

    /// The lock every fork in this daemon holds; see [`crate::fork_lock`].
    pub fn fork_lock(&self) -> &'static Mutex<()> {
        crate::fork_lock()
    }

    /// Writes one line to the daemon's log, as the daemon writes its own: a
    /// line that cannot be written is dropped, and nothing panics. A plain
    /// function, so a thread the hook starts can keep it.
    pub fn log_sink(&self) -> fn(&str) {
        crate::daemon::log_line
    }
}

/// What a [`ServeHook`] gives the daemon to keep while it serves.
pub type Kept = Box<dyn Any + Send>;

/// Code run inside the daemon's process, once, after the daemon holds its
/// socket and before it answers any client: after the bind on `serve`, after
/// the take-over on `import`. A process that only re-executes the daemon's
/// own program, and every client command, never runs it.
///
/// It is called on the thread that goes on to serve, so serving waits for it:
/// it must return at once, starting a thread for any longer work.
///
/// What it returns is kept for as long as the daemon serves. It is dropped
/// when [`crate::Daemon::serve`] returns, before the entry returns. A daemon
/// serving its own socket never returns from `serve`: it serves until a
/// signal ends the process, which drops nothing, or until a handover to a
/// newer daemon works. Then the value is dropped on the thread that ran the
/// handover, before the asker is told and before this process exits with
/// status 0. By then the newer daemon holds the socket and may already have
/// run its own hook, so a host must bear a second host for that moment. A
/// handover that fails keeps the value, and this daemon serves on. Its drop
/// must not block or join: it signals the host and returns, since this
/// daemon's copies of the terminals keep every shell open until it exits. A
/// drop that panics is logged and the exit goes on.
///
/// A hook that fails says so through [`HookContext::log_sink`] and returns
/// `None`. A hook that panics is caught, logged as one line, and the daemon
/// serves without it: the terminals come first. A build with
/// `panic = "abort"` cannot catch the panic, and it ends the daemon.
pub struct ServeHook(HookFn);

/// The function a [`ServeHook`] holds.
type HookFn = Box<dyn FnOnce(&HookContext<'_>) -> Option<Kept> + Send>;

impl ServeHook {
    /// A hook from `hook`; see [`ServeHook`] for when it runs.
    pub fn new(hook: impl FnOnce(&HookContext<'_>) -> Option<Kept> + Send + 'static) -> Self {
        Self(Box::new(hook))
    }

    /// Runs the hook; a panic is logged and leaves nothing to keep.
    fn call(self, context: &HookContext<'_>) -> Option<Kept> {
        match panic::catch_unwind(AssertUnwindSafe(|| (self.0)(context))) {
            Ok(kept) => kept,
            Err(payload) => {
                let why = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("no message");
                crate::daemon::log_line(&format!(
                    "hylla-sessions: the start-up hook panicked; serving without it: {why}"
                ));
                None
            }
        }
    }
}

/// Runs `hook` on `daemon`, which holds `socket`, keeps what it returns, and
/// serves.
fn serve_with(
    daemon: crate::Daemon,
    socket: &Path,
    start: Start,
    hook: Option<ServeHook>,
) -> Result<(), crate::DaemonError> {
    if let Some(hook) = hook
        && let Some(kept) = hook.call(&HookContext { socket, start })
    {
        daemon.keep(kept);
    }
    daemon.serve()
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
    main_from_with(args, None)
}

/// [`main_from`], with `hook` run inside the daemon before it serves; see
/// [`ServeHook`].
pub fn main_from_with(
    args: impl IntoIterator<Item = OsString>,
    hook: Option<ServeHook>,
) -> ExitCode {
    let args: Vec<OsString> = args.into_iter().collect();
    let relaunch = relaunch(&args);
    let own_program_args = args
        .first()
        .is_some_and(|a| a == APP_ARG)
        .then(|| args[1..].to_vec());
    match run(Cli::parse_from(args), relaunch, own_program_args, hook) {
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

fn run(
    cli: Cli,
    relaunch: Option<Vec<OsString>>,
    own_program_args: Option<Vec<OsString>>,
    hook: Option<ServeHook>,
) -> anyhow::Result<()> {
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
            serve_with(daemon, &socket, Start::Serve, hook)?;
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
            serve_with(daemon, &socket, Start::Import, hook)?;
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

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(5);
    /// How long the hook's own client waits on the bound daemon, where no
    /// answer may come before the hook returns.
    const UNANSWERED: Duration = Duration::from_millis(300);

    #[derive(Debug)]
    enum Seen {
        Hook {
            socket: PathBuf,
            start: Start,
            bound: bool,
            answered: bool,
            own_lock: bool,
        },
        Dropped,
        Returned(Result<(), String>),
    }

    /// Says when it is dropped.
    struct Held(mpsc::Sender<Seen>);

    impl Drop for Held {
        fn drop(&mut self) {
            // WHY: the receiver is gone only once the test has already failed.
            let _ = self.0.send(Seen::Dropped);
        }
    }

    /// Panics as it is dropped.
    struct Bad;

    impl Drop for Bad {
        fn drop(&mut self) {
            panic!("the kept value's own panic");
        }
    }

    /// A daemon bound on a socket in `dir`, in this process.
    fn bound(dir: &Path) -> (crate::Daemon, PathBuf) {
        let socket = dir.join("s.sock");
        let daemon = crate::Daemon::bind(crate::Config {
            socket: socket.clone(),
            client_write_timeout: TIMEOUT,
            open_timeout: TIMEOUT,
            input_timeout: TIMEOUT,
            relaunch: None,
        })
        .expect("bind");
        (daemon, socket)
    }

    fn socket_dir() -> tempfile::TempDir {
        // Short: a unix socket path is capped near 104 bytes on macOS.
        tempfile::Builder::new()
            .prefix("hk")
            .tempdir()
            .expect("tempdir")
    }

    /// Serves `daemon` with `hook` on a thread of its own, saying on `seen`
    /// when `serve_with` returned.
    fn serving(
        daemon: crate::Daemon,
        socket: &Path,
        start: Start,
        hook: ServeHook,
        seen: mpsc::Sender<Seen>,
    ) -> thread::JoinHandle<()> {
        let socket = socket.to_owned();
        thread::spawn(move || {
            let served = serve_with(daemon, &socket, start, Some(hook));
            // WHY: the receiver is gone only once the test has already failed.
            let _ = seen.send(Seen::Returned(served.map_err(|e| e.to_string())));
        })
    }

    /// For both labels `serve_with` passes on: the hook runs once, on the
    /// bound daemon, before it answers anyone; it is told the socket,
    /// the way in and the daemon's own fork lock; and what it returns lives
    /// while the daemon serves and is dropped as `serve` returns, not before.
    #[test]
    fn the_hook_runs_once_before_the_first_answer_and_its_value_lives_while_serving() {
        // Both runs bind the daemon: this checks the label the hook is told.
        // `tests/serve_hook.rs` drives `run`'s take-over arm in a real
        // handover.
        for start in [Start::Serve, Start::Import] {
            let dir = socket_dir();
            let (daemon, socket) = bound(dir.path());
            let stop = daemon.stopper();
            let calls = Arc::new(AtomicUsize::new(0));
            let (tx, seen) = mpsc::channel();
            let hook = {
                let (tx, calls) = (tx.clone(), calls.clone());
                ServeHook::new(move |context| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let socket = context.socket();
                    let own_lock = std::ptr::eq(context.fork_lock(), crate::fork_lock())
                        && std::ptr::eq(context.fork_lock(), &crate::pty::OPENING);
                    // WHY: the receiver is gone only once the test has already failed.
                    let _ = tx.send(Seen::Hook {
                        socket: socket.to_owned(),
                        start: context.start(),
                        bound: UnixStream::connect(socket).is_ok(),
                        answered: crate::identify(socket, UNANSWERED).is_ok(),
                        own_lock,
                    });
                    let kept: Kept = Box::new(Held(tx));
                    Some(kept)
                })
            };
            let server = serving(daemon, &socket, start, hook, tx);
            match seen.recv_timeout(TIMEOUT) {
                Ok(Seen::Hook {
                    socket: told,
                    start: told_start,
                    bound,
                    answered,
                    own_lock,
                }) => {
                    assert_eq!(told, socket, "{start:?}");
                    assert_eq!(told_start, start);
                    assert!(bound, "{start:?}: the hook ran before the bind");
                    assert!(
                        !answered,
                        "{start:?}: a client was answered before the hook returned"
                    );
                    assert!(own_lock, "{start:?}: the hook was given another lock");
                }
                other => panic!("{start:?}: the hook did not run: {other:?}"),
            }
            let identity = crate::identify(&socket, TIMEOUT)
                .unwrap_or_else(|e| panic!("{start:?}: not serving after the hook: {e}"));
            assert_eq!(identity.pid, std::process::id());
            assert!(
                matches!(seen.try_recv(), Err(mpsc::TryRecvError::Empty)),
                "{start:?}: something happened while serving"
            );
            stop();
            assert!(
                matches!(seen.recv_timeout(TIMEOUT), Ok(Seen::Dropped)),
                "{start:?}: the kept value was not dropped as serving ended"
            );
            assert!(
                matches!(seen.recv_timeout(TIMEOUT), Ok(Seen::Returned(Ok(())))),
                "{start:?}: serve did not return after the kept value was dropped"
            );
            server.join().expect("the serving thread");
            assert_eq!(calls.load(Ordering::SeqCst), 1, "{start:?}");
        }
    }

    /// A hook that panics costs only itself: the daemon serves, and returns
    /// as usual once stopped.
    #[test]
    fn a_hook_that_panics_leaves_the_daemon_serving() {
        let dir = socket_dir();
        let (daemon, socket) = bound(dir.path());
        let stop = daemon.stopper();
        let (tx, seen) = mpsc::channel();
        let hook = ServeHook::new(|_| panic!("the hook's own panic"));
        let server = serving(daemon, &socket, Start::Serve, hook, tx);
        crate::identify(&socket, TIMEOUT).expect("serving after the hook panicked");
        stop();
        assert!(matches!(
            seen.recv_timeout(TIMEOUT),
            Ok(Seen::Returned(Ok(())))
        ));
        server.join().expect("the serving thread");
    }

    /// A kept value whose drop panics still lets serving end as usual, as the
    /// exit after a handover must.
    #[test]
    fn a_kept_value_that_panics_as_it_drops_still_lets_serve_return() {
        let dir = socket_dir();
        let (daemon, socket) = bound(dir.path());
        let stop = daemon.stopper();
        let (tx, seen) = mpsc::channel();
        let hook = ServeHook::new(|_| {
            let kept: Kept = Box::new(Bad);
            Some(kept)
        });
        let server = serving(daemon, &socket, Start::Serve, hook, tx);
        crate::identify(&socket, TIMEOUT).expect("serving");
        stop();
        assert!(matches!(
            seen.recv_timeout(TIMEOUT),
            Ok(Seen::Returned(Ok(())))
        ));
        server.join().expect("the serving thread");
    }
}
