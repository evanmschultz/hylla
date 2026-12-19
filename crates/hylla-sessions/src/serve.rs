//! The daemon's command line, shared by this crate's own binary and by an app
//! that runs the daemon from its own executable, so one install carries it.

use std::any::Any;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::ingest::IngestSlot;
use crate::proto::{
    AgentEndedAnswer, AgentEndedAsk, AgentLaunchAnswer, AgentLaunchAsk, Exited,
    TerminalStartAnswer, TerminalStartAsk,
};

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
/// [`ServeHook`]. It runs only on `serve`: on `import` this process becomes
/// the daemon's own program before the hook could run, so `hook` never runs
/// on that path. A host for a take-over is wired in the daemon's own program.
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

/// What a [`ServeHook`] is told about the daemon process it runs in. What it
/// points to lives for as long as the hook runs, even past [`HOOK_BOUND`].
pub struct HookContext<'a> {
    socket: &'a Path,
    start: Start,
    launches: LaunchSlot,
    terminal_starts: TerminalStartSlot,
    ingests: IngestSlot,
    exits: ExitSlot,
    endeds: EndedSlot,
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

    /// This daemon's slot for the launch handler; see [`LaunchSlot`].
    pub fn launch_slot(&self) -> LaunchSlot {
        self.launches.clone()
    }

    /// This daemon's host for named terminal starts.
    pub fn terminal_start_slot(&self) -> TerminalStartSlot {
        self.terminal_starts.clone()
    }

    /// This daemon's slot for the ingest handler; see [`IngestSlot`].
    pub fn ingest_slot(&self) -> IngestSlot {
        self.ingests.clone()
    }

    /// This daemon's slot for the exit handler; see [`ExitSlot`].
    pub fn exit_slot(&self) -> ExitSlot {
        self.exits.clone()
    }

    /// This daemon's slot for the ended handler; see [`EndedSlot`].
    pub fn ended_slot(&self) -> EndedSlot {
        self.endeds.clone()
    }
}

/// What answers a [`crate::proto::Tag::AgentLaunch`]. It runs on the asking
/// connection's own thread, with no lock of the daemon held, so it may block
/// up to [`crate::proto::AGENT_LAUNCH_BOUND`] and a panic in it costs only
/// that ask.
pub type LaunchHandler = Box<dyn Fn(AgentLaunchAsk) -> AgentLaunchAnswer + Send + Sync>;

/// One daemon's launch handler, set at most once. Each daemon has its own
/// slot, so two daemons in one process never answer with each other's
/// handler. A clone shares the slot. While no handler is set, every ask is
/// refused before anything is made.
#[derive(Clone, Default)]
pub struct LaunchSlot(Arc<OnceLock<LaunchHandler>>);

impl LaunchSlot {
    /// Sets the handler. A slot already set keeps the handler it has, and
    /// `handler` comes back as the error.
    pub fn answer_with(&self, handler: LaunchHandler) -> Result<(), LaunchHandler> {
        self.0.set(handler)
    }

    /// The handler, once one is set.
    pub(crate) fn get(&self) -> Option<&LaunchHandler> {
        self.0.get()
    }
}

/// What answers a [`crate::proto::Tag::AgentEnded`]. It runs on the asking connection's own
/// thread, with no lock of the daemon held. It must answer at once, handing the board step to
/// work of its own; a panic in it costs only that ask.
pub type EndedHandler = Box<dyn Fn(AgentEndedAsk) -> AgentEndedAnswer + Send + Sync>;

/// One daemon's ended handler, set at most once. Each daemon has its own slot, so two daemons
/// in one process never answer with each other's handler. A clone shares the slot. While no
/// handler is set, every ask is refused.
#[derive(Clone, Default)]
pub struct EndedSlot(Arc<OnceLock<EndedHandler>>);

impl EndedSlot {
    /// Sets the handler. A slot already set keeps the handler it has, and `handler` comes back
    /// as the error.
    pub fn answer_with(&self, handler: EndedHandler) -> Result<(), EndedHandler> {
        self.0.set(handler)
    }

    /// The handler, once one is set.
    pub(crate) fn get(&self) -> Option<&EndedHandler> {
        self.0.get()
    }
}

/// The core that answers terminal starts on the asking connection's thread.
pub trait TerminalStartHost: Send + Sync {
    fn terminal_start(&self, ask: TerminalStartAsk) -> TerminalStartAnswer;
}

/// A daemon with no terminal host refuses the ask before doing any work.
#[derive(Clone, Default)]
pub struct TerminalStartSlot(Arc<OnceLock<Box<dyn TerminalStartHost>>>);

impl TerminalStartSlot {
    pub fn answer_with(
        &self,
        host: Box<dyn TerminalStartHost>,
    ) -> Result<(), Box<dyn TerminalStartHost>> {
        self.0.set(host)
    }

    pub(crate) fn answer(&self, ask: TerminalStartAsk) -> TerminalStartAnswer {
        match self.0.get() {
            Some(host) => host.terminal_start(ask),
            None => TerminalStartAnswer::Refused {
                code: crate::proto::NOT_HOSTED_CODE.to_owned(),
                words: "this terminal service hosts no core; nothing was started".to_owned(),
            },
        }
    }
}

/// What hears of each session's end that was seen: the session's name and how its shell ended.
/// It is called once per such session, on that session's own waiter thread after its clients
/// were told and with no lock of the daemon held, or, for an end told before it was set, on the
/// thread that sets it. It must return at once, handing any longer work to a thread of its own.
/// A panic in it is caught and logged.
pub type ExitHandler = Box<dyn Fn(&str, Exited) + Send + Sync>;

/// One daemon's exit handler, set at most once. Each daemon has its own slot, so two daemons in
/// one process never tell each other's handler. A clone shares the slot. The core sets the
/// handler only once its host's start has settled, and sessions end before then: the daemon
/// already serves, and a handover has started the waiters of the sessions it took. So the slot
/// keeps the ends told before the handler is set, up to 256 with the oldest dropped first, and
/// hands them over when it is set.
#[derive(Clone, Default)]
pub struct ExitSlot(Arc<Mutex<Exits>>);

/// The most ends an [`ExitSlot`] keeps while no handler is set; past it the oldest goes.
const EARLY_ENDS_KEPT: usize = 256;

/// An end told before the handler was set, with the log its teller gave.
type EarlyEnd = (String, Exited, fn(&str));

#[derive(Default)]
struct Exits {
    /// Set once every end told before it has been handed to it.
    handler: Option<Arc<ExitHandler>>,
    /// Whether a handler was given; a second is refused.
    given: bool,
    early: VecDeque<EarlyEnd>,
}

impl ExitSlot {
    /// Sets the handler and hands it, in order and once each, the ends told before. A slot
    /// already given a handler keeps it, and `handler` comes back as the error.
    pub fn answer_with(&self, handler: ExitHandler) -> Result<(), ExitHandler> {
        {
            let mut exits = self.exits();
            if exits.given {
                return Err(handler);
            }
            exits.given = true;
        }
        let handler = Arc::new(handler);
        // Without the lock while the handler runs; an end told meanwhile joins the queue and
        // is handed over on the next turn, so the handler is set only once the queue is empty.
        loop {
            let early = {
                let mut exits = self.exits();
                if exits.early.is_empty() {
                    exits.handler = Some(handler);
                    return Ok(());
                }
                std::mem::take(&mut exits.early)
            };
            for (name, exited, log) in early {
                call(&handler, &name, exited, log);
            }
        }
    }

    /// Tells the handler that the session `name` ended as `exited`, or keeps the end, with one
    /// line to `log`, until a handler is set. A panic in the handler goes to `log`. The daemon's
    /// waiters call it; it is public only so the core's tests can tell an end through a real slot.
    #[doc(hidden)]
    pub fn tell(&self, name: &str, exited: Exited, log: fn(&str)) {
        let handler = {
            let mut exits = self.exits();
            if let Some(handler) = &exits.handler {
                Arc::clone(handler)
            } else {
                if exits.early.len() >= EARLY_ENDS_KEPT
                    && let Some((oldest, ..)) = exits.early.pop_front()
                {
                    log(&format!(
                        "hylla-sessions: the end of session {oldest} is dropped: more than \
                         {EARLY_ENDS_KEPT} ends came before the exit handler was set"
                    ));
                }
                exits.early.push_back((name.to_owned(), exited, log));
                log(&format!(
                    "hylla-sessions: session {name} ended before the exit handler was set; its \
                     end is kept for the handler"
                ));
                return;
            }
        };
        call(&handler, name, exited, log);
    }

    fn exits(&self) -> MutexGuard<'_, Exits> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Tells `handler` that `name` ended as `exited`, catching its panic into `log`.
fn call(handler: &ExitHandler, name: &str, exited: Exited, log: fn(&str)) {
    if panic::catch_unwind(AssertUnwindSafe(|| handler(name, exited))).is_err() {
        log("hylla-sessions: the exit handler panicked; the session's end is told no further");
    }
}

/// What a [`ServeHook`] gives the daemon to keep while it serves.
pub type Kept = Box<dyn Any + Send>;

/// How long the serving thread waits for the start-up hook before it serves
/// without it. Until then no client is answered. On a take-over the timer
/// that releases each moved client's held session is already running, so
/// there the wait is also at most a quarter of the handover's timeout.
pub const HOOK_BOUND: Duration = Duration::from_secs(2);

/// How long a daemon that serves no more waits for the drop of what the
/// start-up hook gave it to keep. Past it the drop runs on alone: after a
/// handover this daemon must still tell the asker and exit, since its copies
/// of the terminals keep every shell open until it does.
pub const KEPT_DROP_BOUND: Duration = Duration::from_secs(1);

/// Code run inside the daemon's process, once, after the daemon holds its
/// socket and before it answers any client: after the bind on `serve`, after
/// the take-over on `import`. A process that only re-executes the daemon's
/// own program, and every client command, never runs it. So a host is wired
/// in the daemon's own program: a hook given to [`app_entry_with`] never runs
/// on the take-over of a daemon an app ran from its own executable.
///
/// It runs on a thread of its own, and the serving thread waits for it at
/// most [`HOOK_BOUND`]. Past that the daemon logs one line and serves without
/// it, so a hook must return at once, starting a thread for any longer work.
/// A hook still running then runs on to its end. What it returns after the
/// bound is dropped on its own thread, never kept.
///
/// On `import` the timer that releases each moved client's held session is
/// already running when the hook is called. It runs for the handover's own
/// timeout from the take, and a moved client that has not come back by then
/// loses its resume (its shell goes on). The wait for the hook spends at most
/// [`HOOK_BOUND`] of it, and never more than a quarter of that timeout.
///
/// A hook, and any thread it starts, keeps [`crate::fork_lock`]'s limits. A
/// hook still running past its bound must not hold that lock: every session
/// open and every handover waits on it.
///
/// A hook, and any thread it starts, must not set SIGCHLD to be ignored, set
/// `SA_NOCLDWAIT`, or reap with a wildcard wait (`waitpid(-1)` or a
/// process-group wait). A handler for SIGCHLD that reaps only its own
/// children by pid is allowed. The daemon sets SIGCHLD to its default so that
/// a shell stays unreaped until its own waiter reaps it, and a close trusts a
/// shell's pid only while it does.
///
/// What it returns is kept for as long as the daemon serves. It is dropped
/// when [`crate::Daemon::serve`] returns, before the entry returns. A daemon
/// serving its own socket never returns from `serve`: it serves until a
/// signal ends the process, which drops nothing, or until a handover to a
/// newer daemon works. Then the drop starts on a thread of its own before the
/// asker is told. By then the newer daemon holds the socket and may already
/// have run its own hook, so a host must bear a second host for that moment.
/// A handover that fails keeps the value, and this daemon serves on.
///
/// Either way the drop is waited for at most [`KEPT_DROP_BOUND`]; then the
/// daemon goes on, and after a handover tells the asker and exits with status
/// 0, which ends a drop still running. Its drop must not block or join: it
/// signals the host and returns, since this daemon's copies of the terminals
/// keep every shell open until it exits. A drop that panics is logged and the
/// exit goes on.
///
/// A hook that fails says so through [`HookContext::log_sink`] and returns
/// `None`. A hook that panics is caught, logged in one line of the daemon's
/// own, and the daemon serves without it: the terminals come first. The
/// standard panic hook also writes its own lines. These catches hold only in a
/// build whose panics unwind, as every build of the desktop app does, and its
/// daemon program refuses to compile otherwise. A build with `panic = "abort"`,
/// as the root workspace's release profile sets, cannot catch a panic in the
/// hook or in the kept value's drop, and it ends the daemon with every terminal.
pub struct ServeHook(HookFn);

/// The function a [`ServeHook`] holds.
type HookFn = Box<dyn FnOnce(&HookContext<'_>) -> Option<Kept> + Send>;

impl ServeHook {
    /// A hook from `hook`; see [`ServeHook`] for when it runs.
    pub fn new(hook: impl FnOnce(&HookContext<'_>) -> Option<Kept> + Send + 'static) -> Self {
        Self(Box::new(hook))
    }

    /// Runs the hook; a panic is logged to `log` and leaves nothing to keep.
    /// The catch holds only in a build whose panics unwind.
    fn call(self, context: &HookContext<'_>, log: fn(&str)) -> Option<Kept> {
        match panic::catch_unwind(AssertUnwindSafe(|| (self.0)(context))) {
            Ok(kept) => kept,
            Err(payload) => {
                let why = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("no message");
                log(&format!(
                    "hylla-sessions: the start-up hook panicked; serving without it: {why}"
                ));
                None
            }
        }
    }
}

/// How long serving waits for the start-up hook, and where the lines about
/// that wait go.
#[derive(Clone, Copy)]
struct HookWait {
    bound: Duration,
    log: fn(&str),
}

/// Runs `hook` on a thread of its own, waits for it at most `wait.bound`,
/// and returns what it gave to keep. A hook that returns later has its value
/// dropped on its own thread.
fn run_hook(
    hook: ServeHook,
    socket: &Path,
    start: Start,
    wait: HookWait,
    (launches, terminal_starts, ingests, exits, endeds): (
        LaunchSlot,
        TerminalStartSlot,
        IngestSlot,
        ExitSlot,
        EndedSlot,
    ),
) -> Option<Kept> {
    let log = wait.log;
    // No room in the channel: once the wait has given up, the hook's send
    // fails and hands its value back, so nothing is left in a buffer here.
    let (answer, answered) = mpsc::sync_channel::<Option<Kept>>(0);
    let socket = socket.to_owned();
    let spawned = thread::Builder::new()
        .name("hylla-sessions-hook".into())
        .spawn(move || {
            let kept = hook.call(
                &HookContext {
                    socket: &socket,
                    start,
                    launches,
                    terminal_starts,
                    ingests,
                    exits,
                    endeds,
                },
                log,
            );
            if let Err(mpsc::SendError(late)) = answer.send(kept) {
                log(
                    "hylla-sessions: the start-up hook returned after serving began; \
                     what it gave is dropped",
                );
                if let Some(late) = late {
                    drop_logged(late, log);
                }
            }
        });
    if let Err(e) = spawned {
        log(&format!(
            "hylla-sessions: cannot start the start-up hook's thread ({e}); serving without it"
        ));
        return None;
    }
    match answered.recv_timeout(wait.bound) {
        Ok(kept) => kept,
        Err(RecvTimeoutError::Timeout) => {
            log(&format!(
                "hylla-sessions: the start-up hook did not return within {:?}; serving without it",
                wait.bound
            ));
            None
        }
        Err(RecvTimeoutError::Disconnected) => {
            log(
                "hylla-sessions: the start-up hook's thread ended without an answer; serving \
                 without it",
            );
            None
        }
    }
}

/// Drops `kept`, logging a panic in its drop to `log` instead of passing it
/// on. The catch holds only in a build whose panics unwind.
fn drop_logged(kept: Kept, log: fn(&str)) {
    if panic::catch_unwind(AssertUnwindSafe(|| drop(kept))).is_err() {
        log("hylla-sessions: what the start-up hook left to keep panicked as it was dropped");
    }
}

/// Drops `kept` on a thread of its own and waits for that drop at most
/// `bound`. A drop still running then runs on alone, and the caller goes on.
pub(crate) fn drop_within(kept: Kept, bound: Duration, log: fn(&str)) {
    let (give, take) = mpsc::channel::<Kept>();
    let (done, finished) = mpsc::channel::<()>();
    let spawned = thread::Builder::new()
        .name("hylla-sessions-kept".into())
        .spawn(move || {
            if let Ok(kept) = take.recv() {
                drop_logged(kept, log);
            }
            // The waiter is gone only once its bound has passed.
            let _ = done.send(());
        });
    if let Err(e) = spawned {
        // Dropping it here could block this daemon without limit.
        log(&format!(
            "hylla-sessions: cannot start a thread to drop what the start-up hook left to keep \
             ({e}); it is left undropped"
        ));
        std::mem::forget(kept);
        return;
    }
    if let Err(mpsc::SendError(kept)) = give.send(kept) {
        // The thread is gone before it took the value.
        log(
            "hylla-sessions: the thread to drop what the start-up hook left to keep ended \
             before it took it; it is left undropped",
        );
        std::mem::forget(kept);
        return;
    }
    if matches!(finished.recv_timeout(bound), Err(RecvTimeoutError::Timeout)) {
        log(&format!(
            "hylla-sessions: what the start-up hook left to keep was still dropping after \
             {bound:?}; going on"
        ));
    }
}

/// Runs `hook` on `daemon`, which holds `socket`, keeps what it returns, and
/// serves; see [`ServeHook`]. The entries call this; it is public so that a
/// test can serve a daemon it bound itself, with its own relaunch line.
#[doc(hidden)]
pub fn serve_with(
    daemon: crate::Daemon,
    socket: &Path,
    start: Start,
    hook: Option<ServeHook>,
) -> Result<(), crate::DaemonError> {
    let wait = HookWait {
        bound: HOOK_BOUND,
        log: crate::daemon::log_line,
    };
    serve_waiting(daemon, socket, start, hook, wait)
}

/// The wait for the hook on a take-over whose handover timeout is `timeout`:
/// [`HOOK_BOUND`], or a quarter of `timeout` when that is less, so the hook
/// spends at most a quarter of the time each moved client has to come back.
fn import_hook_bound(timeout: Duration) -> Duration {
    HOOK_BOUND.min(timeout / 4)
}

/// [`serve_with`], waiting for the hook as `wait` says.
fn serve_waiting(
    daemon: crate::Daemon,
    socket: &Path,
    start: Start,
    hook: Option<ServeHook>,
    wait: HookWait,
) -> Result<(), crate::DaemonError> {
    if let Some(hook) = hook
        && let Some(kept) = run_hook(
            hook,
            socket,
            start,
            wait,
            (
                daemon.launch_slot(),
                daemon.terminal_start_slot(),
                daemon.ingest_slot(),
                daemon.exit_slot(),
                daemon.ended_slot(),
            ),
        )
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
            crate::daemon::log_line(&format!("hylla-sessions: {e:#}"));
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
    hook: Option<ServeHook>,
) -> anyhow::Result<()> {
    match cli.command {
        Command::Serve { socket, bounds } => {
            become_daemon()?;
            #[cfg(debug_assertions)]
            crate::fixture::adopt()?;
            let daemon = crate::Daemon::bind(crate::Config {
                socket: socket.clone(),
                client_write_timeout: Duration::from_millis(bounds.client_write_timeout_ms),
                open_timeout: Duration::from_millis(bounds.open_timeout_ms),
                input_timeout: Duration::from_millis(bounds.input_timeout_ms),
                relaunch,
            })?;
            // A daemon already bound must go on to serve whether or not this
            // line can be written.
            crate::daemon::log_line(&format!("hylla-sessions: serving {}", socket.display()));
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
            #[cfg(debug_assertions)]
            crate::fixture::adopt()?;
            become_daemon()?;
            // SAFETY: the old daemon placed the channel on this descriptor
            // for this process alone, and nothing else here opened it.
            let channel = unsafe { OwnedFd::from_raw_fd(channel_fd) };
            let relaunch =
                relaunch.ok_or_else(|| anyhow::anyhow!("this program's own path is unknown"))?;
            let timeout = Duration::from_millis(timeout_ms);
            let (daemon, socket) = crate::handover::take(crate::handover::Import {
                channel,
                timeout,
                client_write_timeout: Duration::from_millis(bounds.client_write_timeout_ms),
                open_timeout: Duration::from_millis(bounds.open_timeout_ms),
                input_timeout: Duration::from_millis(bounds.input_timeout_ms),
                relaunch,
            })?;
            // One write for the whole line: the daemon that started this one shares its
            // stderr, and a line sent in parts is cut by the other's lines.
            crate::daemon::log_line(&format!(
                "hylla-sessions: serving {} (taken over)",
                socket.display()
            ));
            // Its own line, so the take-over line stays the same everywhere.
            let flags = daemon.listener_state_words();
            if !flags.is_empty() {
                crate::daemon::log_line(&format!("hylla-sessions: after the take-over{flags}"));
            }
            let wait = HookWait {
                bound: import_hook_bound(timeout),
                log: crate::daemon::log_line,
            };
            serve_waiting(daemon, &socket, Start::Import, hook, wait)?;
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
    use std::sync::{Arc, PoisonError, mpsc};
    use std::thread;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(5);
    /// How long the hook's own client waits on the bound daemon, where no
    /// answer may come before the hook returns.
    const UNANSWERED: Duration = Duration::from_millis(300);
    /// The hook's bound in the check that lets a hook run past it.
    const SHORT: Duration = Duration::from_millis(200);
    /// The bound on a hook or a drop a check holds, so a failed check still
    /// lets it go.
    const HELD: Duration = Duration::from_secs(30);
    /// The start of the daemon's line for a hook past its bound.
    const PAST_LINE: &str = "hylla-sessions: the start-up hook did not return within";
    /// The start of the daemon's line for a hook that returned past its bound.
    const LATE_LINE: &str = "hylla-sessions: the start-up hook returned after serving began";

    /// Every line [`captured`] was given, for the one check that logs there.
    static CAPTURED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// A log sink a check reads back.
    fn captured(line: &str) {
        CAPTURED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line.to_owned());
    }

    /// How many captured lines start with `start`.
    fn captured_count(start: &str) -> usize {
        CAPTURED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|l| l.starts_with(start))
            .count()
    }

    #[derive(Debug)]
    enum Seen {
        Hook {
            socket: PathBuf,
            start: Start,
            bound: bool,
            answered: bool,
            own_lock: bool,
        },
        Dropping,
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

    /// Says when its drop starts, blocks until the check lets it go, then
    /// says its drop ended.
    struct Stuck {
        seen: mpsc::Sender<Seen>,
        release: mpsc::Receiver<()>,
    }

    impl Drop for Stuck {
        fn drop(&mut self) {
            // WHY: the receiver is gone only once the test has already failed.
            let _ = self.seen.send(Seen::Dropping);
            // A check that failed drops its sender, which lets this go too.
            let _ = self.release.recv_timeout(HELD);
            let _ = self.seen.send(Seen::Dropped);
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

    /// On a take-over the hook's wait is [`HOOK_BOUND`] or a quarter of the
    /// handover's timeout, whichever is less.
    #[test]
    fn the_hook_waits_on_a_take_over_at_most_a_quarter_of_the_handover_timeout() {
        assert_eq!(import_hook_bound(Duration::from_secs(15)), HOOK_BOUND);
        assert_eq!(import_hook_bound(HOOK_BOUND * 4), HOOK_BOUND);
        assert_eq!(
            import_hook_bound(Duration::from_secs(4)),
            Duration::from_secs(1)
        );
        assert_eq!(
            import_hook_bound(Duration::from_millis(1)),
            Duration::from_micros(250)
        );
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

    mod real_wait {
        use super::*;

        /// For both labels `serve_with` passes on: the hook runs once, on the
        /// bound daemon, before it answers anyone; it is told the socket,
        /// the way in and the daemon's own fork lock; and what it returns lives
        /// while the daemon serves and is dropped as `serve` returns, not before.
        #[test]
        fn the_hook_runs_once_before_the_first_answer_and_its_value_lives_while_serving() {
            // Both runs bind the daemon: this checks the label the hook is told.
            // `tests/it/serve_hook.rs` drives `run`'s take-over arm in a real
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
        /// as usual once stopped. This holds only where panics unwind, as in a
        /// test build; a build with `panic = "abort"` ends the daemon.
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
        /// exit after a handover must. This holds only where panics unwind, as in
        /// a test build; a build with `panic = "abort"` ends the daemon.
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

        /// A hook that blocks past its bound costs only that wait: the daemon
        /// answers a client while the hook still runs, one line says it serves
        /// without the hook, and what the hook returns once let go is dropped at
        /// once on the hook's own thread, never kept.
        #[test]
        fn a_hook_that_blocks_past_its_bound_leaves_the_daemon_serving() {
            let dir = socket_dir();
            let (daemon, socket) = bound(dir.path());
            let stop = daemon.stopper();
            let (tx, seen) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let hook = {
                let tx = tx.clone();
                ServeHook::new(move |_| {
                    // A check that failed drops its sender, which lets this go too.
                    let _ = released.recv_timeout(HELD);
                    let kept: Kept = Box::new(Held(tx));
                    Some(kept)
                })
            };
            let server = {
                let socket = socket.clone();
                thread::spawn(move || {
                    let wait = HookWait {
                        bound: SHORT,
                        log: captured,
                    };
                    let served = serve_waiting(daemon, &socket, Start::Import, Some(hook), wait);
                    // WHY: the receiver is gone only once the test has already failed.
                    let _ = tx.send(Seen::Returned(served.map_err(|e| e.to_string())));
                })
            };
            crate::identify(&socket, TIMEOUT).expect("serving while the hook still runs");
            assert_eq!(
                captured_count(PAST_LINE),
                1,
                "one line for the hook past its bound"
            );
            assert!(
                matches!(seen.try_recv(), Err(mpsc::TryRecvError::Empty)),
                "something happened before the hook was let go"
            );
            release.send(()).expect("the hook still runs");
            assert!(
                matches!(seen.recv_timeout(TIMEOUT), Ok(Seen::Dropped)),
                "the late value was not dropped as the hook returned"
            );
            assert_eq!(captured_count(LATE_LINE), 1, "one line for the late return");
            crate::identify(&socket, TIMEOUT).expect("serving after the late return");
            stop();
            assert!(
                matches!(seen.recv_timeout(TIMEOUT), Ok(Seen::Returned(Ok(())))),
                "the late value was kept, or serve did not return"
            );
            server.join().expect("the serving thread");
            assert_eq!(captured_count(PAST_LINE), 1);
        }

        /// A kept value whose drop blocks holds the end of serving no longer than
        /// the drop's bound: `serve_with` returns while the drop still runs, and
        /// the drop ends on its own thread once let go.
        #[test]
        fn a_kept_value_whose_drop_blocks_does_not_hold_serve_past_its_bound() {
            let dir = socket_dir();
            let (daemon, socket) = bound(dir.path());
            let stop = daemon.stopper();
            let (tx, seen) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let hook = {
                let tx = tx.clone();
                ServeHook::new(move |_| {
                    let kept: Kept = Box::new(Stuck {
                        seen: tx,
                        release: released,
                    });
                    Some(kept)
                })
            };
            let server = serving(daemon, &socket, Start::Serve, hook, tx);
            crate::identify(&socket, TIMEOUT).expect("serving");
            stop();
            assert!(
                matches!(seen.recv_timeout(TIMEOUT), Ok(Seen::Dropping)),
                "the kept value's drop did not start as serving ended"
            );
            assert!(
                matches!(
                    seen.recv_timeout(KEPT_DROP_BOUND + TIMEOUT),
                    Ok(Seen::Returned(Ok(())))
                ),
                "serve waited on a drop that blocks"
            );
            release.send(()).expect("the drop still runs");
            assert!(
                matches!(seen.recv_timeout(TIMEOUT), Ok(Seen::Dropped)),
                "the drop did not end once let go"
            );
            server.join().expect("the serving thread");
        }
    }

    thread_local! {
        /// The lines [`exit_log`] was given on this thread.
        static EXIT_LOG: std::cell::RefCell<Vec<String>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The exit slot's log sink in [`a_panicking_exit_handler_is_logged_and_told_again`].
    fn exit_log(line: &str) {
        EXIT_LOG.with(|lines| lines.borrow_mut().push(line.to_owned()));
    }

    /// A handler that panics at a session's end is caught: the end's teller returns, one line
    /// says so, and the next end still reaches the handler. Fails when the panic escapes into
    /// the session's waiter thread, when it goes unlogged, or when it stops later ends.
    #[test]
    fn a_panicking_exit_handler_is_logged_and_told_again() {
        let told = Arc::new(Mutex::new(Vec::new()));
        let slot = ExitSlot::default();
        let heard = Arc::clone(&told);
        let set = slot.answer_with(Box::new(move |name: &str, _exited: Exited| {
            heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name.to_owned());
            assert_ne!(name, "panics", "the handler's own panic");
        }));
        assert!(set.is_ok(), "an empty slot takes a handler");
        let exited = Exited {
            code: None,
            signal: Some(1),
        };
        let teller = thread::spawn(move || {
            slot.tell("panics", exited, exit_log);
            let after_panic = EXIT_LOG.with(|lines| lines.borrow().clone());
            slot.tell("calm", exited, exit_log);
            let after_calm = EXIT_LOG.with(|lines| lines.borrow().clone());
            (after_panic, after_calm)
        });
        let (after_panic, after_calm) = teller.join().expect("the panic escaped the teller");
        assert_eq!(after_panic.len(), 1, "{after_panic:?}");
        assert!(
            after_panic[0].contains("the exit handler panicked"),
            "{after_panic:?}"
        );
        assert_eq!(after_calm, after_panic, "a calm end logged a line");
        assert_eq!(
            *told.lock().unwrap_or_else(PoisonError::into_inner),
            ["panics", "calm"],
            "each end reaches the handler once"
        );
    }

    /// A slot with a handler that keeps each session it is told of.
    fn hearing(slot: &ExitSlot) -> Arc<Mutex<Vec<String>>> {
        let told = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&told);
        let set = slot.answer_with(Box::new(move |name: &str, _exited: Exited| {
            heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name.to_owned());
        }));
        assert!(set.is_ok(), "an empty slot takes a handler");
        told
    }

    /// Ends told before the handler is set reach it when it is set, once each and in order,
    /// and each such tell writes one line; a later end reaches it directly. Fails when an end
    /// in the gap between a handover's waiters and the core's handler is lost, told twice,
    /// told out of order, or kept without a line.
    #[test]
    fn ends_told_before_the_handler_is_set_reach_it_once_in_order() {
        let exited = Exited {
            code: Some(0),
            signal: None,
        };
        let slot = ExitSlot::default();
        let teller = slot.clone();
        let (told, early_lines, late_lines) = thread::spawn(move || {
            teller.tell("first", exited, exit_log);
            teller.tell("second", exited, exit_log);
            let early_lines = EXIT_LOG.with(|lines| lines.borrow().clone());
            let told = hearing(&teller);
            teller.tell("third", exited, exit_log);
            let late_lines = EXIT_LOG.with(|lines| lines.borrow().clone());
            (told, early_lines, late_lines)
        })
        .join()
        .expect("the teller");
        assert_eq!(early_lines.len(), 2, "{early_lines:?}");
        for (line, name) in early_lines.iter().zip(["first", "second"]) {
            assert!(line.contains(name), "{early_lines:?}");
        }
        assert_eq!(late_lines, early_lines, "a told end logged a line");
        assert_eq!(
            *told.lock().unwrap_or_else(PoisonError::into_inner),
            ["first", "second", "third"]
        );
    }

    /// The ends kept while no handler is set are bounded: past the bound the oldest goes,
    /// with one line naming it. Fails when the kept ends grow without bound in a daemon whose
    /// host never sets a handler, or when one is dropped silently.
    #[test]
    fn the_ends_kept_before_a_handler_drop_the_oldest_past_the_bound() {
        let exited = Exited {
            code: Some(0),
            signal: None,
        };
        let slot = ExitSlot::default();
        let teller = slot.clone();
        let (told, lines) = thread::spawn(move || {
            for n in 0..=EARLY_ENDS_KEPT {
                teller.tell(&format!("s{n}"), exited, exit_log);
            }
            let lines = EXIT_LOG.with(|lines| lines.borrow().clone());
            (hearing(&teller), lines)
        })
        .join()
        .expect("the teller");
        let dropped: Vec<&String> = lines.iter().filter(|l| l.contains("dropped")).collect();
        assert_eq!(dropped.len(), 1, "{dropped:?}");
        assert!(dropped[0].contains("s0"), "{dropped:?}");
        let told = told.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let wanted: Vec<String> = (1..=EARLY_ENDS_KEPT).map(|n| format!("s{n}")).collect();
        assert_eq!(told, wanted);
    }
}
