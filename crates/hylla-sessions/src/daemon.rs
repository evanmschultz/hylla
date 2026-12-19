//! The daemon: owns every session's PTY, so a shell keeps running while no
//! client is connected, and hands the next client what it missed.

use std::any::Any;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::ExitStatusExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::exits::{Board, ExitProbe, Probe, ProbeState};
use crate::ingest::{self, INGEST_UNREADABLE_CODE, INGEST_UNREADABLE_WORDS, IngestSlot};
use crate::proto::{
    self, AgentEndedAnswer, AgentEndedAsk, AgentLaunchAnswer, AgentLaunchAsk, AlreadyThere,
    AttachOnly, Attached, Dismiss, Exited, Handover, Hello, INGEST_BEAT, INGEST_FRAME_BOUND,
    Identity, IngestAsk, InputStalled, Listed, Mismatch, NOT_HOSTED_CODE, NoSession, Open, Own,
    Owner, PROTOCOL, ProtoError, Refused, Rename, ResetModes, Resize, Tag,
};
use crate::pty::{self, InputError, Wake, Woke};
use crate::ring::Ring;
use crate::serve::{EndedSlot, ExitSlot, LaunchSlot, TerminalStartSlot};
use crate::socket_state::{self, SocketState};

/// One line to stderr, never `eprintln!`: that panics when stderr cannot be
/// written, and stderr's reader (the app that launched the daemon) may have
/// quit. The panic would cost whichever thread logged: the accept loop, or a
/// session's only output reader.
macro_rules! log {
    ($($arg:tt)*) => {{
        $crate::daemon::log_line(&format!($($arg)*));
    }};
}
pub(crate) use log;

pub(crate) fn log_line(line: &str) {
    let mut line = line.to_owned();
    line.push('\n');
    // A log line that cannot be written has nowhere left to be reported.
    let _ = io::stderr().write_all(line.as_bytes());
}

pub struct Config {
    pub socket: PathBuf,
    /// A client that stops reading is dropped after this long, so one stuck
    /// window never stalls its session's output.
    pub client_write_timeout: Duration,
    /// A connection must deliver its whole `Open` frame within this long, so
    /// a peer that connects and says nothing cannot hold a descriptor and a
    /// thread for good.
    pub open_timeout: Duration,
    /// A shell that takes none of its pending input for this long ends the
    /// writing client's connection with [`Tag::InputStalled`], so no client
    /// waits on it for good. The session keeps running.
    pub input_timeout: Duration,
    /// The command line that starts this daemon's own executable as a
    /// daemon, up to its subcommand. `None` for a daemon served inside
    /// another program, which cannot hand its sessions over.
    pub relaunch: Option<Vec<OsString>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeouts {
    pub(crate) client_write: Duration,
    pub(crate) open: Duration,
    pub(crate) input: Duration,
}

impl Timeouts {
    pub(crate) fn checked(
        client_write: Duration,
        open: Duration,
        input: Duration,
    ) -> Result<Self, DaemonError> {
        if client_write.is_zero() {
            return Err(DaemonError::ZeroWriteTimeout);
        }
        if open.is_zero() {
            return Err(DaemonError::ZeroOpenTimeout);
        }
        if input.is_zero() {
            return Err(DaemonError::ZeroInputTimeout);
        }
        Ok(Self {
            client_write,
            open,
            input,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("a session daemon is already serving {0}")]
    AlreadyRunning(PathBuf),
    #[error("{0} exists and is not a socket; refusing to replace it")]
    NotASocket(PathBuf),
    #[error("the client write timeout must be above zero")]
    ZeroWriteTimeout,
    #[error("the open timeout must be above zero")]
    ZeroOpenTimeout,
    #[error("the input timeout must be above zero")]
    ZeroInputTimeout,
    #[error("cannot serve on {path}: {source}")]
    Socket { path: PathBuf, source: io::Error },
    #[error("cannot lock {path}: {source}")]
    Lock { path: PathBuf, source: io::Error },
    #[error(
        "cannot leave the launcher's session ({0}); a daemon that stays in it dies with the \
         launcher's terminal or process group. Start it as an ordinary child, not as a \
         process-group leader"
    )]
    Detach(io::Error),
    #[error(
        "cannot set SIGCHLD to its default ({0}); with it ignored the kernel reaps the shells \
         itself and their exit codes are lost"
    )]
    ChildReaping(io::Error),
    /// Taking the sessions over from the old daemon failed; it keeps them.
    #[error("taking the sessions over failed: {0}")]
    Import(String),
}

/// Makes the daemon its own session and process group, so a signal to the
/// app's group or a hangup of the app's terminal never reaches it or the
/// shells it holds. Process-wide, so it belongs to the binary's startup and
/// never to [`Daemon::bind`], which an in-process caller could use.
pub fn leave_launcher_session() -> Result<(), DaemonError> {
    // SAFETY: setsid, getsid and getpid take no pointers.
    unsafe {
        if libc::setsid() != -1 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        // EPERM also covers a process that already leads its own session,
        // which is the state this function exists to reach.
        if libc::getsid(0) == libc::getpid() {
            return Ok(());
        }
        Err(DaemonError::Detach(err))
    }
}

/// Sets SIGCHLD to its default action with no flags. A shell must stay an
/// un-reaped child until its waiter reaps it under the status lock: every
/// proof that a pid is still that shell's rests on it. An "ignore" or
/// `SA_NOCLDWAIT` from the launcher survives exec and makes the kernel reap
/// the shells itself, outside every lock, losing their exit codes.
/// Process-wide, so it belongs to the binary's startup like
/// [`leave_launcher_session`].
pub(crate) fn keep_children_for_the_waiter() -> Result<(), DaemonError> {
    // SAFETY: sigaction reads one zeroed local filled here and writes nothing.
    let rc = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    if rc == -1 {
        return Err(DaemonError::ChildReaping(io::Error::last_os_error()));
    }
    Ok(())
}

pub(crate) type Sessions = Mutex<HashMap<String, Arc<Session>>>;

/// The pause after a failed accept, so a condition that persists (out of
/// descriptors) costs a log line per pause, not a busy core.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// The test fault under which a debug daemon cannot read a request for the
/// closed terminals, as a daemon from before that request could not.
pub const NO_LIST_CLOSED_FAULT: &str = "no-list-closed";

/// The test fault under which a debug daemon cannot read a request that only
/// creates a session, as a daemon from before that request could not.
pub const NO_CREATE_FAULT: &str = "no-create";

/// The test fault under which a debug daemon cannot read a request to watch
/// for new sessions, as a daemon from before that request could not.
pub const NO_WATCH_FAULT: &str = "no-watch";

/// The test fault under which a debug daemon cannot read a request to launch an agent, as a
/// daemon from before that request could not.
pub const NO_AGENT_LAUNCH_FAULT: &str = "no-agent-launch";

/// The test fault under which a debug daemon that has just created a session
/// for its opener waits for a handover to count the sessions before it
/// attaches the opener: the moment a handover can fall between the two.
pub const OPEN_WAITS_FOR_HANDOVER_FAULT: &str = "open-waits-for-handover";

/// The test fault under which a debug daemon, right after it answers a watch,
/// waits for a new session to be made before it goes on: a watch registered
/// only after its answer would miss that session.
pub const WATCH_WAITS_AFTER_ANSWER_FAULT: &str = "watch-waits-after-answer";

/// A worker thread's gate: paused or held, it parks between units of work,
/// where nothing it has taken is half done; stopped, it ends there.
pub(crate) struct Gate {
    pub(crate) wake: Wake,
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Default)]
struct GateState {
    /// A handover is taking a consistent picture.
    paused: bool,
    /// Held for a moved client: nothing it has not seen may be read past
    /// until it attaches again.
    held: bool,
    stopped: bool,
    /// What the worker takes from will bring no more of its own: it takes
    /// what is already queued, then stops.
    ended: bool,
    parked: bool,
    finished: bool,
}

impl Gate {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            wake: Wake::new()?,
            state: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    /// The worker, between units: false once it must stop.
    pub(crate) fn checkpoint(&self) -> bool {
        let mut state = lock(&self.state);
        loop {
            if state.stopped {
                return false;
            }
            if !state.paused && !state.held {
                state.parked = false;
                return true;
            }
            if !state.parked {
                state.parked = true;
                self.changed.notify_all();
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(crate) fn finish(&self) {
        lock(&self.state).finished = true;
        self.changed.notify_all();
    }

    pub(crate) fn pause(&self) {
        lock(&self.state).paused = true;
        self.wake.ring();
    }

    /// Whether the worker is parked or gone, waiting until `deadline`.
    pub(crate) fn wait_parked(&self, deadline: Instant) -> bool {
        let mut state = lock(&self.state);
        loop {
            if state.parked || state.finished {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub(crate) fn resume(&self) {
        lock(&self.state).paused = false;
        self.changed.notify_all();
    }

    pub(crate) fn hold(&self) {
        lock(&self.state).held = true;
        self.wake.ring();
    }

    pub(crate) fn release(&self) {
        lock(&self.state).held = false;
        self.changed.notify_all();
    }

    pub(crate) fn held(&self) -> bool {
        lock(&self.state).held
    }

    pub(crate) fn stop(&self) {
        lock(&self.state).stopped = true;
        self.changed.notify_all();
        self.wake.ring();
    }

    pub(crate) fn end(&self) {
        lock(&self.state).ended = true;
        self.wake.ring();
    }

    pub(crate) fn ended(&self) -> bool {
        lock(&self.state).ended
    }
}

/// The file this daemon's executable was when it started.
#[derive(Debug, Clone)]
pub(crate) struct Exe {
    pub(crate) path: PathBuf,
    pub(crate) dev: u64,
    pub(crate) ino: u64,
}

impl Exe {
    pub(crate) fn current() -> Option<Self> {
        let path = std::env::current_exe().ok()?;
        let meta = fs::metadata(&path).ok()?;
        Some(Self {
            path,
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
}

/// What only a daemon serving its own socket has.
pub(crate) struct Host {
    pub(crate) socket: PathBuf,
    pub(crate) listener: UnixListener,
    /// Held for the daemon's whole life: only its holder may unlink or bind
    /// the socket, so a live daemon's socket is never replaced.
    pub(crate) lock: File,
    pub(crate) accept: Gate,
    pub(crate) relaunch: Option<Vec<OsString>>,
    pub(crate) exe: Option<Exe>,
}

pub(crate) struct Core {
    pub(crate) sessions: Sessions,
    pub(crate) timeouts: Timeouts,
    uid: libc::uid_t,
    /// Exit statuses of shells a handover brought in.
    pub(crate) board: Arc<Board>,
    /// Connections told their session is moving, until each has sent the
    /// rest of its input and closed its side.
    moving: Mutex<HashMap<u64, UnixStream>>,
    /// Moved connections cut off before they finished, until each lets go:
    /// their client still follows the session to the next daemon.
    cut_off: Mutex<HashSet<u64>>,
    moved: Condvar,
    pub(crate) handing_over: AtomicBool,
    /// Set by a handover once it has counted the sessions: nothing may open,
    /// end or attach to one until it is over, or the new daemon would not
    /// get it.
    pub(crate) frozen: AtomicBool,
    pub(crate) host: Option<Host>,
    /// Sessions a person closed in this daemon's life, so an app relaunched
    /// after the session is gone can tell a closed terminal, whose saved tab
    /// goes, from one whose shell ended some other way, whose tab stays and
    /// says so. Taken off again when a new session takes the name.
    pub(crate) closed: Mutex<BTreeSet<String>>,
    /// What the start-up hook gave this daemon to keep while it serves.
    kept: Mutex<Option<Box<dyn Any + Send>>>,
    /// The connections that asked to hear of each session as it becomes
    /// attachable.
    watchers: Mutex<Vec<Arc<Watcher>>>,
    /// The handler a launch ask goes to, once this daemon's host sets it. Each daemon makes its
    /// own, so no two daemons share one.
    pub(crate) launches: LaunchSlot,
    terminal_starts: TerminalStartSlot,
    /// The handler an ingest ask goes to, once this daemon's host sets it. Each daemon makes its
    /// own, so no two daemons share one.
    pub(crate) ingests: IngestSlot,
    /// The handler each session's seen end is told to, once this daemon's host sets it. Each
    /// daemon makes its own, so no two daemons share one.
    pub(crate) exits: ExitSlot,
    /// The handler an ended ask goes to, once this daemon's host sets it. Each daemon makes its
    /// own, so no two daemons share one.
    pub(crate) endeds: EndedSlot,
}

/// What a client asking for something a handover would miss is told.
const MOVING_WORDS: &str =
    "the terminal service is moving to a newer version; try again in a moment";

/// What a plain open, or an attach that does not resume, of a session made for
/// a space is told while its creator has not let go of it. It names nothing the
/// asker did not send.
const NOT_READY_WORDS: &str =
    "this terminal is not ready yet: its maker has not let go of it; try again once it is listed";

impl Core {
    pub(crate) fn new(timeouts: Timeouts, host: Option<Host>) -> Self {
        Self {
            sessions: Mutex::default(),
            timeouts,
            // SAFETY: geteuid takes no arguments and cannot fail.
            uid: unsafe { libc::geteuid() },
            board: Arc::default(),
            moving: Mutex::default(),
            cut_off: Mutex::default(),
            moved: Condvar::new(),
            handing_over: AtomicBool::new(false),
            frozen: AtomicBool::new(false),
            host,
            closed: Mutex::default(),
            kept: Mutex::default(),
            watchers: Mutex::default(),
            launches: LaunchSlot::default(),
            terminal_starts: TerminalStartSlot::default(),
            ingests: IngestSlot::default(),
            exits: ExitSlot::default(),
            endeds: EndedSlot::default(),
        }
    }

    /// Drops what the start-up hook gave this daemon to keep, once it serves
    /// no more. The drop runs on a thread of its own and is waited for at most
    /// [`crate::serve::KEPT_DROP_BOUND`]; a panic in it is logged, never passed
    /// on. The caller is on its way out and must still get there.
    pub(crate) fn release_kept(&self) {
        let kept = lock(&self.kept).take();
        if let Some(kept) = kept {
            crate::serve::drop_within(kept, crate::serve::KEPT_DROP_BOUND, log_line);
        }
    }

    fn frozen(&self) -> bool {
        self.frozen.load(Ordering::Acquire)
    }

    /// Tells `session`'s client, if any, that the session is moving, and
    /// holds its output until that client attaches again. Returns the offset
    /// it was told.
    pub(crate) fn move_client(&self, session: &Session, wait: Duration) -> Option<u64> {
        let mut sink = lock(&session.sink);
        let (id, mut stream) = sink.client.take()?;
        session.drop_client_end(id);
        let offset = sink.ring.written();
        let moving = proto::Moving {
            offset,
            wait_ms: u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
        };
        if let Err(e) = proto::write_json(&mut stream, Tag::Moving, &moving) {
            log!("hylla-sessions: client {id} dropped instead of moved: {e}");
            shutdown(&stream);
            return None;
        }
        // Its reading side sees the end now; the loop that serves it reads
        // on until the client closes its own side.
        if let Err(e) = stream.shutdown(Shutdown::Write)
            && e.kind() != io::ErrorKind::NotConnected
        {
            log!("hylla-sessions: client {id}: closing its reading side: {e}");
        }
        session.reader.hold();
        lock(&self.moving).insert(id, stream);
        Some(offset)
    }

    /// Waits until every moved connection has delivered the rest of its
    /// input, or `deadline`; any still open then is cut off.
    pub(crate) fn wait_moved(&self, deadline: Instant) {
        let mut moving = lock(&self.moving);
        while !moving.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let mut cut_off = lock(&self.cut_off);
                for (id, stream) in moving.drain() {
                    log!("hylla-sessions: client {id} did not finish moving in time; cut off");
                    cut_off.insert(id);
                    shutdown(&stream);
                }
                return;
            }
            moving = self
                .moved
                .wait_timeout(moving, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn done_moving(&self, id: u64) {
        if lock(&self.moving).remove(&id).is_some() {
            self.moved.notify_all();
        }
        lock(&self.cut_off).remove(&id);
    }

    /// Whether connection `id` was told its session is moving: its end is
    /// then no letting go. Asked once, as the connection ends.
    fn was_moved(&self, id: u64) -> bool {
        let moving = lock(&self.moving).contains_key(&id);
        // Taken off here, as the connection ends, so the set never grows.
        let cut_off = lock(&self.cut_off).remove(&id);
        moving || cut_off
    }

    /// Releases, at `deadline`, every session still held for a moved client
    /// that never came back, so a shell is never stopped for good. An assigned
    /// session nobody holds becomes attachable news: now, one no moved client
    /// is coming back to; at `deadline`, one whose client never came back.
    /// Only a daemon that rolled a handover back still holds such a session:
    /// one that took sessions over holds none hidden.
    pub(crate) fn release_held_at(self: &Arc<Self>, deadline: Instant) {
        self.ready_unheld();
        let core = Arc::downgrade(self);
        let spawned = thread::Builder::new()
            .name("hylla-sessions-release".into())
            .spawn(move || {
                thread::sleep(deadline.saturating_duration_since(Instant::now()));
                let Some(core) = core.upgrade() else { return };
                let held: Vec<(String, Arc<Session>)> = lock(&core.sessions)
                    .iter()
                    .map(|(n, s)| (n.clone(), s.clone()))
                    .collect();
                for (name, session) in held {
                    if session.reader.held() {
                        log!("hylla-sessions: {name}: its moved client never came back");
                        session.reader.release();
                    }
                }
                core.ready_unheld();
            });
        if let Err(e) = spawned {
            // Without the timer a held session would wait for its client
            // for good; letting it run now costs that client its resume.
            log!("hylla-sessions: cannot time the release of held sessions ({e}); released now");
            for session in lock(&self.sessions).values() {
                session.reader.release();
            }
            self.ready_unheld();
        }
    }

    /// Makes an assigned session attachable news, once: it takes its place at the end of its
    /// project and space, it is listed from now on, and every watcher hears of it. The place and
    /// the listing change under one hold of the registry lock, so no listing shows it without
    /// its place; the news goes out after that lock is let go.
    fn make_ready(&self, name: &str, session: &Arc<Session>) {
        let ready = {
            let map = lock(&self.sessions);
            let (ready, project, space) = {
                let mut about = lock(&session.about);
                let ready = std::mem::take(&mut about.pending);
                (ready, about.project.clone(), about.space.clone())
            };
            if ready && map.get(name).is_some_and(|s| Arc::ptr_eq(s, session)) {
                let place = {
                    let others = abouts(&map, Some(session));
                    let others: Vec<&About> = others.iter().map(|about| &**about).collect();
                    crate::place::new_tab(&others, name, project.as_deref(), space.as_deref())
                };
                lock(&session.about).set_place(place);
            }
            ready
        };
        if ready {
            self.announce(name, session);
        }
    }

    /// Makes attachable news of every assigned session nobody holds: no opener
    /// is still making or holding it, no client is attached, and none is
    /// coming back to it, so its opener has let go. An opener still in its
    /// create makes the session news itself, when it lets go.
    fn ready_unheld(&self) {
        let all: Vec<(String, Arc<Session>)> = lock(&self.sessions)
            .iter()
            .map(|(n, s)| (n.clone(), s.clone()))
            .collect();
        for (name, session) in all {
            let unheld = !session.reader.held()
                && !session.opening.load(Ordering::Acquire)
                && lock(&session.sink).client.is_none();
            if unheld {
                self.make_ready(&name, &session);
            }
        }
    }

    /// Tells every watcher of `session`, as a listing would show it now. One
    /// that is gone or not yet attachable is nobody's news.
    fn announce(&self, name: &str, session: &Arc<Session>) {
        let listed = {
            let map = lock(&self.sessions);
            let current = map.get(name).is_some_and(|s| Arc::ptr_eq(s, session));
            if !current {
                return;
            }
            entry(name, session)
        };
        let Some(listed) = listed else { return };
        let listed = with_foreground(listed, session);
        let body = match serde_json::to_vec(&listed) {
            Ok(body) => body,
            Err(e) => {
                log!("hylla-sessions: encoding the news of {name}: {e}");
                return;
            }
        };
        let frame: Arc<[u8]> = body.into();
        lock(&self.watchers).retain(|watcher| watcher.offer(&frame));
    }
}

pub struct Daemon {
    core: Arc<Core>,
}

impl Daemon {
    /// A socket file left by a daemon that died is replaced; one a live
    /// daemon answers on, or one whose `<socket>.lock` another daemon holds,
    /// is refused, so two daemons never split the sessions.
    pub fn bind(config: Config) -> Result<Self, DaemonError> {
        let Config {
            socket,
            client_write_timeout,
            open_timeout,
            input_timeout,
            relaunch,
        } = config;
        let timeouts = Timeouts::checked(client_write_timeout, open_timeout, input_timeout)?;
        let io_err = |source| DaemonError::Socket {
            path: socket.clone(),
            source,
        };
        // Check, unlink and bind are three steps; two daemons starting at once
        // can interleave them and each delete the other's live socket. Only
        // the lock's holder runs them, and the lock dies with its holder, so a
        // crashed daemon never blocks the next one.
        let lock_path = PathBuf::from({
            let mut p = OsString::from(socket.as_os_str());
            p.push(".lock");
            p
        });
        let lock_err = |source| DaemonError::Lock {
            path: lock_path.clone(),
            source,
        };
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
            .map_err(lock_err)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(DaemonError::AlreadyRunning(socket)),
            Err(TryLockError::Error(e)) => return Err(lock_err(e)),
        }
        match fs::symlink_metadata(&socket) {
            Ok(meta) if !meta.file_type().is_socket() => {
                return Err(DaemonError::NotASocket(socket));
            }
            Ok(_) => match UnixStream::connect(&socket) {
                Ok(_) => return Err(DaemonError::AlreadyRunning(socket)),
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(&socket).map_err(io_err)?;
                }
                Err(e) => return Err(io_err(e)),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_err(e)),
        }
        let listener = UnixListener::bind(&socket).map_err(io_err)?;
        // Whoever can connect can type into every shell.
        fs::set_permissions(&socket, Permissions::from_mode(0o600)).map_err(io_err)?;
        let host = Host::new(socket.clone(), listener, lock, relaunch).map_err(io_err)?;
        Ok(Self {
            core: Arc::new(Core::new(timeouts, Some(host))),
        })
    }

    /// A daemon a handover built: its sessions and socket came from the old one.
    pub(crate) fn from_core(core: Arc<Core>) -> Self {
        Self { core }
    }

    /// Runs until killed or handed over. A failure to accept or to start
    /// one connection's thread costs that one connection, never the daemon:
    /// exiting here would take every shell it holds down with it. What the
    /// start-up hook gave this daemon to keep is dropped as this returns,
    /// waited for at most [`crate::serve::KEPT_DROP_BOUND`].
    pub fn serve(self) -> Result<(), DaemonError> {
        let core = self.core;
        let served = accept(&core);
        core.release_kept();
        served
    }

    /// Holds `value` for as long as this daemon serves: dropped once
    /// [`Daemon::serve`] returns, or as a handover that worked ends this
    /// process, each drop waited for at most
    /// [`crate::serve::KEPT_DROP_BOUND`].
    pub(crate) fn keep(&self, value: Box<dyn Any + Send>) {
        *lock(&self.core.kept) = Some(value);
    }

    /// ", listener state …" with the kernel's flags of this daemon's
    /// listener, or nothing where the system gives none.
    pub(crate) fn listener_state_words(&self) -> String {
        self.core.host.as_ref().map_or_else(String::new, |h| {
            socket_state::words("listener state", h.listener.as_raw_fd())
        })
    }

    /// This daemon's own slot for the launch handler, shared with its core.
    pub(crate) fn launch_slot(&self) -> LaunchSlot {
        self.core.launches.clone()
    }

    pub(crate) fn terminal_start_slot(&self) -> TerminalStartSlot {
        self.core.terminal_starts.clone()
    }

    /// This daemon's own slot for the ingest handler, shared with its core.
    pub(crate) fn ingest_slot(&self) -> IngestSlot {
        self.core.ingests.clone()
    }

    /// This daemon's own slot for the exit handler, shared with its core.
    pub(crate) fn exit_slot(&self) -> ExitSlot {
        self.core.exits.clone()
    }

    /// This daemon's own slot for the ended handler, shared with its core.
    pub(crate) fn ended_slot(&self) -> EndedSlot {
        self.core.endeds.clone()
    }

    /// Stops the accept loop from another thread, so a test's
    /// [`Daemon::serve`] returns.
    #[cfg(test)]
    pub(crate) fn stopper(&self) -> impl FnOnce() + Send + use<> {
        let core = self.core.clone();
        move || {
            if let Some(host) = &core.host {
                host.accept.stop();
            }
        }
    }
}

/// The accept loop of [`Daemon::serve`]; it returns only once its gate stops.
fn accept(core: &Arc<Core>) -> Result<(), DaemonError> {
    let Some(host) = &core.host else {
        return Ok(());
    };
    let mut next_id: u64 = 1;
    loop {
        // Paused by a handover, connections wait in the kernel's queue
        // for whichever daemon serves next.
        if !host.accept.checkpoint() {
            return Ok(());
        }
        match pty::wait_output(host.listener.as_fd(), host.accept.wake.fd()) {
            Ok(Woke::Told) => {
                host.accept.wake.drain();
                continue;
            }
            Ok(Woke::Output) => {}
            Err(e) => {
                log!("hylla-sessions: waiting on {}: {e}", host.socket.display());
                thread::sleep(ACCEPT_BACKOFF);
                continue;
            }
        }
        let stream = match host.listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => {
                log!(
                    "hylla-sessions: accept on {} failed, sessions kept: {e}",
                    host.socket.display()
                );
                if !matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted
                ) {
                    thread::sleep(ACCEPT_BACKOFF);
                }
                continue;
            }
        };
        // The listener is non-blocking so a handover can wake this loop;
        // on macOS an accepted socket inherits that, and a client's
        // connection must block.
        if let Err(e) = stream.set_nonblocking(false) {
            log!("hylla-sessions: a connection could not be made blocking: {e}");
            continue;
        }
        let id = next_id;
        next_id += 1;
        let for_client = core.clone();
        let builder = thread::Builder::new().name(format!("hylla-sessions-conn-{id}"));
        spawn_or_refuse(
            id,
            stream,
            |job| builder.spawn(job).map(drop),
            move |stream| {
                if let Err(e) = serve_client(id, stream, &for_client) {
                    log!("hylla-sessions: client {id}: {}", error_words(&e));
                }
            },
        );
    }
}

impl Host {
    pub(crate) fn new(
        socket: PathBuf,
        listener: UnixListener,
        lock: File,
        relaunch: Option<Vec<OsString>>,
    ) -> io::Result<Self> {
        // So a handover can wake the accept loop; see `Daemon::serve`.
        listener.set_nonblocking(true)?;
        Ok(Self {
            socket,
            listener,
            lock,
            accept: Gate::new()?,
            exe: relaunch.as_ref().and_then(|_| Exe::current()),
            relaunch,
        })
    }
}

/// When the thread cannot start, its closure and the stream inside it are
/// dropped unseen; the stream waits in a slot instead, so the client is told
/// why rather than left to guess from a bare close.
fn spawn_or_refuse(
    id: u64,
    stream: UnixStream,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<()>,
    work: impl FnOnce(UnixStream) + Send + 'static,
) {
    let slot = Arc::new(Mutex::new(Some(stream)));
    let for_thread = slot.clone();
    let spawned = spawn(Box::new(move || {
        let taken = lock(&for_thread).take();
        if let Some(stream) = taken {
            work(stream);
        }
    }));
    if let Err(e) = spawned {
        log!("hylla-sessions: client {id}: cannot start its thread: {e}");
        let taken = lock(&slot).take();
        if let Some(stream) = taken {
            refuse(
                id,
                stream,
                format!("the session daemon cannot start a thread for this connection: {e}"),
            );
        }
    }
}

/// Never blocks the caller: a refusal is small enough for an empty socket
/// buffer, and a peer that cannot take it has already gone.
fn refuse(id: u64, mut stream: UnixStream, message: String) {
    if let Err(e) = stream.set_nonblocking(true) {
        log!("hylla-sessions: client {id}: refusing: {e}");
        return;
    }
    if let Err(e) = proto::write_json(&mut stream, Tag::Refused, &Refused { message }) {
        log!("hylla-sessions: client {id}: refusing: {e}");
    }
}

/// Reads from `stream` until `at`, however the bytes trickle in: a per-read
/// timeout alone lets a peer that sends one byte inside each timeout hold the
/// connection for good.
pub(crate) struct Deadline<'a> {
    pub(crate) stream: &'a UnixStream,
    pub(crate) at: Instant,
}

impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.at.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut stream = self.stream;
        proto::unless_peer_closed(self.stream.set_read_timeout(Some(left)))?;
        stream.read(buf)
    }
}

/// The effective uid of the process on the other end of `stream`.
fn peer_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let fd = stream.as_raw_fd();
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: getsockopt writes at most `len` bytes into a live local.
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut cred).cast(),
                &mut len,
            )
        };
        if rc == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(cred.uid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        let (mut uid, mut gid) = (0, 0);
        // SAFETY: both pointers are to live locals, as getpeereid(3) needs.
        if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(uid)
    }
}

/// Whoever can connect can type into every shell, so only the daemon's own
/// user may; the socket's mode is the first guard and this is the second.
fn check_peer(stream: &UnixStream, allowed: libc::uid_t) -> Result<(), String> {
    match peer_uid(stream) {
        Ok(uid) if uid == allowed => Ok(()),
        Ok(uid) => Err(format!(
            "the session daemon serves only uid {allowed}; this connection is from uid {uid}"
        )),
        Err(e) => Err(format!(
            "the session daemon cannot tell who is connecting: {e}"
        )),
    }
}

/// Where a session's exit status comes from.
pub(crate) enum ExitSource {
    /// This daemon started the shell: its status as its waiter reads it.
    Child(ChildExit),
    /// A handover brought it in, and the kernel reports its exit to the
    /// board. With a probe, the import showed the shell is the instance the
    /// old daemon held, and the probe has watched that instance since.
    Watched(Option<ExitProbe>),
    /// A handover brought it in but the kernel refused to report its exit
    /// (it runs as another user): only the end of its output is known.
    Unwatched,
}

/// A shell this daemon started: its exit status, and its reap.
#[derive(Default)]
pub(crate) struct ChildExit {
    /// The status once known. It is read without the reap, so it is in as
    /// soon as the shell exits, even while a close holds the reap off.
    pub(crate) status: Mutex<Option<Exited>>,
    /// The shell's reap, which only its waiter makes.
    pub(crate) reaping: Arc<crate::Reaping>,
}

impl ChildExit {
    /// A shell already reaped, with `exited` its status.
    #[cfg(test)]
    pub(crate) fn reaped(exited: Exited) -> Self {
        let child = Self::default();
        *lock(&child.status) = Some(exited);
        child.reaping.reap(|| Some(()));
        child
    }
}

/// What a person reads in a list of sessions to tell them apart, which a
/// handover carries, and whether this daemon lists the session yet, which a
/// handover does not carry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct About {
    #[serde(default)]
    pub(crate) name: Option<String>,
    /// The device with control: the terminal's own state, so it outlives
    /// every app and link that draws it.
    #[serde(default)]
    pub(crate) owner: Option<Owner>,
    #[serde(default)]
    pub(crate) argv: Vec<String>,
    #[serde(default)]
    pub(crate) started_ms: Option<u64>,
    /// The space it was opened in; `None` for an ordinary terminal.
    #[serde(default)]
    pub(crate) space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) requested_space: Option<String>,
    /// The project it is nested in; `None` for this computer's one project.
    #[serde(default)]
    pub(crate) project: Option<String>,
    /// Its tab's id, its tab's place within its project and space, and its own place within its
    /// tab, as [`crate::place`] keeps them; `None` while it is hidden, or from a handover record
    /// that carried no places.
    #[serde(default)]
    pub(crate) tab: Option<String>,
    #[serde(default)]
    pub(crate) at: Option<u64>,
    #[serde(default)]
    pub(crate) pane: Option<u64>,
    /// Opened in a space, and its opener has not let go of it yet: it is not
    /// attachable news, so no listing shows it and no watcher hears of it, and
    /// a plain open or an attach that does not resume is refused as not ready.
    /// An attach that resumes goes on, as the daemon cannot tell another
    /// client's resume from its opener's own, and a dismiss, rename or own by
    /// name still reaches it.
    /// It stays hidden whatever the opener types; only the opener's end makes
    /// it news, or, for an opener told to move that never came back, the
    /// deadline that releases it. The daemon puts no bound of its own on an
    /// opener whose connection stays open. Never carried across a handover:
    /// every session a daemon takes over is listed there at once, typed into
    /// or not, and no watcher hears of it.
    #[serde(skip)]
    pub(crate) pending: bool,
}

/// Milliseconds since the Unix epoch: a time every client reads the same
/// way, whatever process it is.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A space ID is kept as supplied and must fit on one list or log line.
pub fn check_space(space: &str) -> Result<(), String> {
    if space.is_empty() || space.chars().any(char::is_control) {
        return Err("a terminal's space must not be empty or hold a control character".into());
    }
    Ok(())
}

/// A name a person can read in one line: something visible, nothing a
/// terminal would act on, nothing invisible that changes what it shows, and
/// no longer than the declared limit, so every list that shows it stays quick
/// and readable.
pub fn check_name(name: &str, max_chars: u64) -> Result<(), String> {
    let max = usize::try_from(max_chars).unwrap_or(usize::MAX);
    if name.chars().nth(max).is_some() {
        return Err(format!(
            "a terminal's name may be at most {max_chars} characters (`terminal.sessions` \
             `name_max_chars` in settings.db); this one has {}",
            name.chars().count()
        ));
    }
    if name.trim().is_empty() {
        return Err("a terminal's name must have something other than spaces in it".into());
    }
    if name.chars().any(char::is_control) {
        return Err(format!(
            "a terminal's name must be one line with no control characters: {name:?}"
        ));
    }
    if let Some(c) = name.chars().find(|c| is_format(*c)) {
        return Err(format!(
            "a terminal's name may not hold the invisible format character U+{:04X}: \
             it can make the name show different text from what is kept",
            u32::from(c)
        ));
    }
    Ok(())
}

/// Unicode general category Cf (Format): bidi overrides and isolates,
/// zero-width characters, the byte-order mark and tags. Each draws nothing,
/// and some reorder what is around them.
fn is_format(c: char) -> bool {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
    c.general_category() == GeneralCategory::Format
}

pub(crate) struct Session {
    pub(crate) pid: u32,
    pub(crate) about: Mutex<About>,
    /// When the shell last printed anything, as [`now_ms`]; 0 if never.
    pub(crate) output_ms: AtomicU64,
    pub(crate) input: Mutex<File>,
    /// The PTY for sizing only. Apart from `input`, so a write stalled on a
    /// shell that stopped reading never holds up a resize or an attach.
    pub(crate) control: File,
    /// The descriptors of `input` and `control`, both the PTY master, so a
    /// hang-up can let go of them; the reader drops its own copy as it stops.
    masters: [RawFd; 2],
    /// Held across every publish and every attach, so a client's replay and
    /// its first live chunk can neither overlap nor leave a gap.
    pub(crate) sink: Mutex<Sink>,
    /// The shell's exit, set under the registry lock as the exit waiter
    /// records it, before the sink's own copy: a listing and a dismissal hold
    /// the registry and read it here, so a write that holds the sink holds
    /// neither.
    exit_listed: OnceLock<Exited>,
    /// The ring's bound, fixed when the session opens.
    ring_bytes: usize,
    /// A second handle on the connection of the client the sink writes to,
    /// kept outside the sink, so an attach can end a write to that client
    /// that holds the sink.
    client_end: Mutex<Option<(u64, Arc<UnixStream>)>>,
    pub(crate) exit: ExitSource,
    /// A client asked for the shell to end, or dismissed it. Its exit is then
    /// nobody's news: the session goes when the shell does, even with no
    /// client to tell.
    pub(crate) closed: AtomicBool,
    hung_up: AtomicBool,
    /// Its opener's connection, in this daemon, has not ended yet. That
    /// connection makes the session news itself, so nothing else does.
    opening: AtomicBool,
    pub(crate) reader: Gate,
}

impl Session {
    pub(crate) fn new(
        pid: u32,
        about: About,
        master: File,
        ring: Ring,
        exit: ExitSource,
        exited: Option<Exited>,
    ) -> io::Result<(Arc<Self>, File)> {
        let input = master.try_clone()?;
        let control = master.try_clone()?;
        let masters = [input.as_raw_fd(), control.as_raw_fd()];
        let ring_bytes = ring.cap();
        let session = Arc::new(Self {
            pid,
            about: Mutex::new(about),
            output_ms: AtomicU64::new(0),
            input: Mutex::new(input),
            control,
            masters,
            sink: Mutex::new(Sink {
                ring,
                client: None,
                exited,
            }),
            exit_listed: exited.map_or_else(OnceLock::new, OnceLock::from),
            ring_bytes,
            client_end: Mutex::default(),
            exit,
            closed: AtomicBool::new(false),
            hung_up: AtomicBool::new(false),
            opening: AtomicBool::new(false),
            reader: Gate::new()?,
        });
        Ok((session, master))
    }

    /// Hangs the shell's terminal up, as closing a terminal window does: every
    /// descriptor this daemon holds on the PTY master lets go, so the kernel
    /// sends the shell SIGHUP. No pid is ever signalled, so no stranger that
    /// reused a reaped shell's pid can be reached.
    pub(crate) fn hang_up(&self) -> io::Result<()> {
        self.closed.store(true, Ordering::Release);
        if self.hung_up.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let [input, control] = self.masters;
        let result = pty::let_go_of_master(input).and(pty::let_go_of_master(control));
        // The reader drops its own copy as it stops.
        self.reader.stop();
        result
    }

    /// Keeps a handle on client `id`'s connection, the one the sink writes to
    /// from now on. Called under the sink lock, as the sink's client changes.
    fn keep_client_end(&self, id: u64, stream: &UnixStream) {
        let end = match stream.try_clone() {
            Ok(end) => Some((id, Arc::new(end))),
            Err(e) => {
                // Without it an attach to this session waits out a write to
                // this client that blocks: up to the client write bound.
                log!("hylla-sessions: client {id}: keeping a handle to end it by: {e}");
                None
            }
        };
        *lock(&self.client_end) = end;
    }

    /// The handle on the connection of the client the sink writes to, if any.
    fn client_end(&self) -> Option<(u64, Arc<UnixStream>)> {
        lock(&self.client_end).clone()
    }

    /// Lets go of client `id`'s handle as its connection ends; a newer
    /// client's handle stays.
    fn drop_client_end(&self, id: u64) {
        let mut end = lock(&self.client_end);
        if end.as_ref().is_some_and(|(held, _)| *held == id) {
            *end = None;
        }
    }

    /// Ends client `id`'s connection from outside the sink lock, if the sink
    /// still writes to it, so a write to it that blocks fails at once and
    /// lets the sink go. Says whether it ended it.
    fn cut_client(&self, id: u64) -> bool {
        let end = {
            let mut end = lock(&self.client_end);
            if !end.as_ref().is_some_and(|(held, _)| *held == id) {
                return false;
            }
            end.take()
        };
        if let Some((_, end)) = end {
            shutdown(&end);
        }
        true
    }

    /// The shell's exit status, if already known here.
    pub(crate) fn known_exit(&self, board: &Board) -> Option<Exited> {
        match &self.exit {
            ExitSource::Child(child) => *lock(&child.status),
            ExitSource::Watched(_) => board.get(self.pid),
            ExitSource::Unwatched => None,
        }
    }

    /// The token of the shell's instance for a handover to carry, only
    /// where this daemon can show `pid` still names its shell.
    ///
    /// A child: read under the lock its reap takes, while the shell is not
    /// reaped and its exit is not known. Its only reap is the waiter's,
    /// under that lock: every other wait here names another child, and the
    /// daemon sets SIGCHLD to its default at start
    /// ([`keep_children_for_the_waiter`]), so the kernel never reaps it. So
    /// the child holds its pid for the whole read. The lock is never waited
    /// on without bound: a close's capture holds it through one listing of
    /// the session's processes, so a busy lock is tried again
    /// [`TOKEN_READ_TRIES`] times, [`TOKEN_READ_PAUSE`] apart, before it
    /// reads as no token. A handover is held up at most that long.
    ///
    /// Adopted with a probe: read between two polls that find no exit. The
    /// probe watches the instance the import showed, so that instance held
    /// the pid through the read, whatever it has exec'd since.
    pub(crate) fn carried_token(&self) -> Option<[u32; 8]> {
        match &self.exit {
            ExitSource::Child(child) => retry_while_busy(|| {
                match child.reaping.try_while_unreaped(|| {
                    lock(&child.status)
                        .is_none()
                        .then(|| crate::process::token_words(self.pid))
                        .flatten()
                }) {
                    Some(token) => Some(token),
                    // Its exit is known: no token, and nothing to wait for.
                    None if lock(&child.status).is_some() => Some(None),
                    None => None,
                }
            })
            .flatten(),
            ExitSource::Watched(Some(probe)) => {
                if probe.poll() != ProbeState::Running {
                    return None;
                }
                let token = crate::process::token_words(self.pid);
                (probe.poll() == ProbeState::Running)
                    .then_some(token)
                    .flatten()
            }
            ExitSource::Watched(None) | ExitSource::Unwatched => None,
        }
    }
}

/// How often [`Session::carried_token`] tries a busy reap lock.
const TOKEN_READ_TRIES: u32 = 10;
/// The pause between two of those tries.
const TOKEN_READ_PAUSE: Duration = Duration::from_millis(1);

/// Runs `attempt` until it gives a value, at most [`TOKEN_READ_TRIES`]
/// times, [`TOKEN_READ_PAUSE`] apart. `None` from `attempt` means busy.
fn retry_while_busy<R>(mut attempt: impl FnMut() -> Option<R>) -> Option<R> {
    for tried in 1..=TOKEN_READ_TRIES {
        if let Some(read) = attempt() {
            return Some(read);
        }
        if tried < TOKEN_READ_TRIES {
            thread::sleep(TOKEN_READ_PAUSE);
        }
    }
    None
}

pub(crate) struct Sink {
    pub(crate) ring: Ring,
    pub(crate) client: Option<(u64, UnixStream)>,
    /// Set once the shell is gone, so a client that attached in the moment
    /// before the exit, or any time after it, still hears of it rather than
    /// waiting forever or finding the session gone without a word.
    pub(crate) exited: Option<Exited>,
}

/// What a connection asks for, after its `Hello`.
enum Request {
    Open(Open),
    Create(Open),
    Attach(AttachOnly),
    List,
    ListClosed,
    Dismiss(Dismiss),
    Rename(Rename),
    ResetModes(String),
    Own(Own),
    Watch,
    AgentLaunch(AgentLaunchAsk),
    /// An unreadable ask retains no parser error: it could quote the command.
    TerminalStart(Option<proto::TerminalStartAsk>),
    /// A launch ask whose body did not read. Kept apart from a parse error, so the parser's
    /// words, which can quote the prompt, reach no log line and no answer. `edit` is set when
    /// the body asks for a change to the start line, which no launch ask carries.
    UnreadableAsk {
        edit: bool,
    },
    Ingest(IngestAsk),
    /// An ingest ask whose body did not read, or is larger than its bound. The parser's words
    /// reach no answer: they could quote the ask.
    UnreadableIngest,
    AgentEnded(AgentEndedAsk),
}

impl Sink {
    /// Writes a frame to the client while the caller holds the sink. The
    /// write blocks while the client reads slowly, so a slow window slows its
    /// shell; a client that takes nothing for the client write bound is
    /// dropped, and the ring still has the output for its next attach. Until
    /// then the session's output waits, and so does anything else that waits
    /// on the sink; an attach does not: it ends such a client's connection
    /// from outside ([`attach_sink`]). Gives the id of a client it dropped,
    /// whose handle the caller lets go of with `Session::drop_client_end`.
    #[must_use = "a dropped client's handle must be let go of"]
    fn send(&mut self, tag: Tag, payload: &[u8]) -> Option<u64> {
        if let Some((id, stream)) = &mut self.client
            && let Err(e) = proto::write_frame(stream, tag, payload)
        {
            let id = *id;
            log!("hylla-sessions: client {id} dropped: {e}");
            shutdown(stream);
            self.client = None;
            return Some(id);
        }
        None
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn shutdown(stream: &UnixStream) {
    // NotConnected here means the peer already went, which is the goal.
    if let Err(e) = stream.shutdown(Shutdown::Both)
        && e.kind() != io::ErrorKind::NotConnected
    {
        log!("hylla-sessions: shutting a client down: {e}");
    }
}

/// Ends a connection with a frame that says why, and says whether the frame
/// went out. The caller has already taken the stream out of the sink, so no
/// output frame can interleave.
fn end_with(id: u64, mut stream: UnixStream, tag: Tag, payload: &[u8]) -> bool {
    let sent = proto::write_frame(&mut stream, tag, payload);
    if let Err(e) = &sent {
        log!("hylla-sessions: client {id}: telling it {tag:?}: {e}");
    }
    shutdown(&stream);
    sent.is_ok()
}

/// How long an attach waits for the attached client to take a write while
/// the sink is busy. A client that reads makes room in far less, so it stays
/// attached until the attach tells it it was taken over; one that makes no
/// room this long has stopped reading, and the new client must not wait out
/// the client write bound behind a write to it.
const ATTACH_SINK_WAIT: Duration = Duration::from_millis(250);

/// How often an attach tries a sink that is busy with a client that reads.
const ATTACH_SINK_TRY: Duration = Duration::from_millis(5);

/// How many times an attach tries a sink that is busy with a client that
/// reads, about 50 ms of `ATTACH_SINK_TRY`, before it waits its turn on the
/// sink: under a steady flood the output reader holds the sink almost always,
/// and a client that reads holds the attach only as long as a write to it.
const ATTACH_SINK_TRIES: u32 = 10;

/// What the client the sink writes to does, as an attach waiting on a busy
/// sink sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Peer {
    /// It made room for a write: a write to it ends soon.
    Reading,
    /// It made none within `ATTACH_SINK_WAIT`: client `id` stopped reading.
    Stuck(u64),
    /// No client, no handle on it, a handover runs, or the attach will be
    /// refused: nothing to end.
    Unknown,
}

/// Tries `try_take` until it gives something. Between tries it asks `peer`:
/// a client that reads is waited on, `pause` at a time, for `tries` turns,
/// and then `take` waits; a stuck one is `cut` and then `take` waits for
/// the thing; otherwise `take` waits.
fn take_or_cut<T>(
    pause: Duration,
    tries: u32,
    mut try_take: impl FnMut() -> Option<T>,
    mut peer: impl FnMut() -> Peer,
    cut: impl FnOnce(u64),
    take: impl FnOnce() -> T,
) -> T {
    let mut reading = 0;
    loop {
        if let Some(taken) = try_take() {
            return taken;
        }
        match peer() {
            Peer::Reading if reading < tries => {
                reading += 1;
                thread::sleep(pause);
            }
            Peer::Stuck(id) => {
                cut(id);
                return take();
            }
            Peer::Reading | Peer::Unknown => return take(),
        }
    }
}

/// Whether `stream` makes room for a write within `wait`. A peer that is gone
/// counts as room: a write to it fails at once.
fn makes_room(stream: &UnixStream, wait: Duration) -> io::Result<bool> {
    let ms = libc::c_int::try_from(wait.as_millis()).unwrap_or(libc::c_int::MAX);
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: one pollfd in a live local, as poll(2) takes, counted as one.
    match unsafe { libc::poll(&raw mut fd, 1, ms) } {
        -1 => {
            let e = io::Error::last_os_error();
            // Interrupted: asked again on the next turn.
            if e.kind() == io::ErrorKind::Interrupted {
                Ok(true)
            } else {
                Err(e)
            }
        }
        0 => Ok(false),
        _ => Ok(true),
    }
}

/// The sink, for client `id`'s attach. While a write holds the sink and the
/// client it writes to makes no room within `ATTACH_SINK_WAIT`, that
/// client's connection is ended from outside the sink, so the write fails at
/// once and lets the sink go. That client is told nothing more: whatever is
/// written to it waits behind what it did not read. Nothing is ended while a
/// handover runs, since the client may be moving to the next daemon, nor
/// while `refused` says the attach will be refused: such an attach waits its
/// turn on the sink and is refused under it.
fn attach_sink<'a>(
    id: u64,
    session: &'a Session,
    core: &Core,
    refused: impl Fn() -> bool,
) -> MutexGuard<'a, Sink> {
    take_or_cut(
        ATTACH_SINK_TRY,
        ATTACH_SINK_TRIES,
        || match session.sink.try_lock() {
            Ok(sink) => Some(sink),
            Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        },
        || {
            if core.frozen() || refused() {
                return Peer::Unknown;
            }
            let Some((held, end)) = session.client_end() else {
                return Peer::Unknown;
            };
            match makes_room(&end, ATTACH_SINK_WAIT) {
                Ok(true) => Peer::Reading,
                Ok(false) => Peer::Stuck(held),
                Err(e) => {
                    log!("hylla-sessions: client {id}: asking whether client {held} reads: {e}");
                    Peer::Unknown
                }
            }
        },
        |stuck| {
            if cut_if_allowed(core, session, stuck, &refused) {
                log!(
                    "hylla-sessions: client {stuck} cut off: it took nothing for {} ms while \
                     its session's output waited on it, and client {id} takes the session over",
                    ATTACH_SINK_WAIT.as_millis()
                );
            }
        },
        || lock(&session.sink),
    )
}

/// Ends stuck client `stuck`'s connection unless a handover froze the daemon
/// while the attach waited on it, or `refused` says the attach will be
/// refused; says whether it ended it. Under the registry, the lock a handover
/// freezes under: a freeze either comes first and is seen here, or comes
/// after the cut, and the handover then finds no client to move. The
/// registry goes before the about and the client's handle, as in a listing.
fn cut_if_allowed(core: &Core, session: &Session, stuck: u64, refused: impl Fn() -> bool) -> bool {
    let _map = lock(&core.sessions);
    if core.frozen() || refused() {
        return false;
    }
    session.cut_client(stuck)
}

/// Tells a client that another took its session over, and ends its
/// connection; says whether the frame went out. The frame is a few bytes, so a
/// client that reads takes it at once; one that stopped reading is waited on
/// only [`ATTACH_SINK_WAIT`], not the client write bound, since the new
/// client's input is not read until this returns.
fn tell_taken_over(id: u64, stream: UnixStream) -> bool {
    if let Err(e) = stream.set_write_timeout(Some(ATTACH_SINK_WAIT))
        && e.kind() != io::ErrorKind::NotConnected
    {
        log!("hylla-sessions: client {id}: bounding its farewell: {e}");
    }
    end_with(id, stream, Tag::TakenOver, &[])
}

/// The first frame of a connection.
enum Greeting {
    Hello(Hello),
    Identify,
    Handover(Handover),
}

fn serve_client(id: u64, stream: UnixStream, core: &Arc<Core>) -> Result<(), ProtoError> {
    let served = serve_connection(id, stream, core);
    // However the loop ended, a moved connection has now sent all it will.
    core.done_moving(id);
    served
}

fn serve_connection(id: u64, mut stream: UnixStream, core: &Arc<Core>) -> Result<(), ProtoError> {
    // Named on the attach and end lines, so one descriptor in two roles shows.
    let conn_fd = stream.as_raw_fd();
    // Before a single byte is read: another user's request is never parsed.
    if let Err(message) = check_peer(&stream, core.uid) {
        log!("hylla-sessions: client {id}: refused: {message}");
        refuse(id, stream, message);
        return Ok(());
    }
    let timeouts = core.timeouts;
    // One deadline for the whole handshake, however its frames trickle in.
    let mut handshake = Deadline {
        stream: &stream,
        at: Instant::now() + timeouts.open,
    };
    let greeting = proto::read_frame(&mut handshake).and_then(|frame| match frame {
        None => Ok(None),
        Some((Tag::Hello, body)) => proto::parse::<Hello>(Tag::Hello, &body)
            .map(Greeting::Hello)
            .map(Some),
        Some((Tag::Identify, _)) => Ok(Some(Greeting::Identify)),
        Some((Tag::Handover, body)) => proto::parse::<Handover>(Tag::Handover, &body)
            .map(Greeting::Handover)
            .map(Some),
        Some((got, _)) => Err(ProtoError::Unexpected {
            expected: Tag::Hello,
            got,
        }),
    });
    match greeting {
        Ok(Some(Greeting::Hello(hello))) if hello.protocol == PROTOCOL => {}
        Ok(Some(Greeting::Hello(hello))) => {
            log!(
                "hylla-sessions: client {id} speaks protocol {}, this daemon {PROTOCOL}; \
                 nothing more is read from it",
                hello.protocol
            );
            mismatch(id, stream);
            return Ok(());
        }
        Ok(Some(Greeting::Identify)) => {
            proto::unless_peer_closed(stream.set_write_timeout(Some(timeouts.client_write)))?;
            return proto::write_json(&mut stream, Tag::Identity, &identity(core));
        }
        Ok(Some(Greeting::Handover(request))) => {
            // An asker that already left must not stop the handover.
            proto::unless_peer_closed(stream.set_write_timeout(Some(timeouts.client_write)))?;
            let result = crate::handover::give(core, &request);
            if result.new_pid.is_some() {
                // The new daemon holds the socket now: this one's kept value
                // goes before a slow asker can hold it alive any longer. Its
                // drop is waited for only so long: a drop that blocks must not
                // keep this daemon from answering and exiting.
                core.release_kept();
                log!("hylla-sessions: the handover worked; telling the asker");
            }
            let told = proto::write_json(&mut stream, Tag::HandoverResult, &result);
            if let Some(pid) = result.new_pid {
                // Every session now lives in the new daemon, which owns the
                // socket. Whether or not the asker is still there to hear it,
                // this one must go: the copies of the terminals it still holds
                // would keep a shell the new daemon closes from ever ending.
                if let Err(e) = &told {
                    log!("hylla-sessions: telling the asker the handover worked: {e}");
                }
                log!("hylla-sessions: handed over to pid {pid}; exiting");
                std::process::exit(0);
            }
            return told;
        }
        Ok(None) => return Ok(()),
        Err(e) => {
            if unreadable(&e) {
                refuse(id, stream, cannot_read(&e));
            }
            return Err(e);
        }
    }
    let request = proto::read_frame(&mut handshake).and_then(|frame| match frame {
        None => Ok(None),
        Some((Tag::Open, body)) => proto::parse::<Open>(Tag::Open, &body)
            .map(Request::Open)
            .map(Some),
        Some((Tag::Attach, body)) => proto::parse::<AttachOnly>(Tag::Attach, &body)
            .map(Request::Attach)
            .map(Some),
        Some((Tag::List, _)) => Ok(Some(Request::List)),
        // A test fault: answered as a daemon from before the request that only
        // creates, so a client's tests meet that daemon for real.
        Some((Tag::Create, _)) if crate::handover::fault(NO_CREATE_FAULT) => {
            Err(ProtoError::UnknownTag(Tag::Create as u8))
        }
        Some((Tag::Create, body)) => proto::parse::<Open>(Tag::Create, &body)
            .map(Request::Create)
            .map(Some),
        // A test fault: answered as a daemon from before the closed record
        // reads it, so the app's tests meet that daemon for real.
        Some((Tag::ListClosed, _)) if crate::handover::fault(NO_LIST_CLOSED_FAULT) => {
            Err(ProtoError::UnknownTag(Tag::ListClosed as u8))
        }
        Some((Tag::ListClosed, _)) => Ok(Some(Request::ListClosed)),
        Some((Tag::Dismiss, body)) => proto::parse::<Dismiss>(Tag::Dismiss, &body)
            .map(Request::Dismiss)
            .map(Some),
        Some((Tag::Rename, body)) => proto::parse::<Rename>(Tag::Rename, &body)
            .map(Request::Rename)
            .map(Some),
        Some((Tag::ResetModes, body)) => proto::parse::<ResetModes>(Tag::ResetModes, &body)
            .map(|r| Request::ResetModes(r.session))
            .map(Some),
        Some((Tag::Own, body)) => proto::parse::<Own>(Tag::Own, &body)
            .map(Request::Own)
            .map(Some),
        // A test fault: answered as a daemon from before the watch, so a
        // client's tests meet that daemon for real.
        Some((Tag::Watch, _)) if crate::handover::fault(NO_WATCH_FAULT) => {
            Err(ProtoError::UnknownTag(Tag::Watch as u8))
        }
        Some((Tag::Watch, _)) => Ok(Some(Request::Watch)),
        // A test fault: answered as a daemon from before the launch, so a client's tests meet
        // that daemon for real.
        Some((Tag::AgentLaunch, _)) if crate::handover::fault(NO_AGENT_LAUNCH_FAULT) => {
            Err(ProtoError::UnknownTag(Tag::AgentLaunch as u8))
        }
        Some((Tag::AgentLaunch, body)) => {
            let ask = proto::parse::<AgentLaunchAsk>(Tag::AgentLaunch, &body);
            Ok(Some(ask.map_or_else(
                |_| Request::UnreadableAsk {
                    edit: proto::asks_a_launch_edit(&body),
                },
                Request::AgentLaunch,
            )))
        }
        Some((Tag::TerminalStart, body)) => Ok(Some(Request::TerminalStart(
            proto::parse(Tag::TerminalStart, &body).ok(),
        ))),
        Some((Tag::IngestAsk, body)) if body.len() > INGEST_FRAME_BOUND => {
            Ok(Some(Request::UnreadableIngest))
        }
        Some((Tag::IngestAsk, body)) => Ok(Some(
            proto::parse::<IngestAsk>(Tag::IngestAsk, &body)
                .map_or(Request::UnreadableIngest, Request::Ingest),
        )),
        Some((Tag::AgentEnded, body)) => proto::parse::<AgentEndedAsk>(Tag::AgentEnded, &body)
            .map(Request::AgentEnded)
            .map(Some),
        Some((got, _)) => Err(ProtoError::Unexpected {
            expected: Tag::Open,
            got,
        }),
    });
    let request = match request {
        Ok(Some(request)) => request,
        Ok(None) => return Ok(()),
        Err(e) => {
            if unreadable(&e) {
                refuse(id, stream, cannot_read(&e));
            }
            return Err(e);
        }
    };
    // An attached window may type nothing for hours; only the handshake is
    // on a clock. A client that sent its request and left at once must not
    // stop it: only the answer has nobody to go to.
    proto::unless_peer_closed(stream.set_read_timeout(None))?;
    proto::unless_peer_closed(stream.set_write_timeout(Some(timeouts.client_write)))?;
    let mut from = None;
    // The session this connection attaches to, for a close sent over it.
    let mut held_name = String::new();
    // Read once here, before the request can attach, and once more at a clean
    // end; never per frame, and never for a request that holds no session.
    let accepted = matches!(
        request,
        Request::Open(_) | Request::Create(_) | Request::Attach(_)
    )
    .then(|| Accepted::read(conn_fd));
    let found = match request {
        Request::List => {
            return proto::write_json(&mut stream, Tag::Listing, &listing(&core.sessions));
        }
        Request::UnreadableAsk { edit } => {
            // A board launch may pick a start profile and a model only, so a change to the
            // start line is refused by the rule's own words, before any handler sees the ask.
            let (code, words) = if edit {
                (
                    proto::LAUNCH_EDIT_REFUSED_CODE,
                    proto::LAUNCH_EDIT_REFUSED_WORDS,
                )
            } else {
                (ASK_UNREADABLE_CODE, ASK_UNREADABLE_WORDS)
            };
            let refused = AgentLaunchAnswer::Refused {
                code: code.to_owned(),
                words: words.to_owned(),
            };
            return proto::write_json(&mut stream, Tag::AgentLaunched, &refused);
        }
        Request::AgentLaunch(ask) => {
            // No answer: the handler panicked, and closing tells the asker it may have started.
            let Some(answer) = answer_launch(id, &core.launches, ask) else {
                return Ok(());
            };
            return proto::write_json(&mut stream, Tag::AgentLaunched, &answer);
        }
        Request::TerminalStart(ask) => {
            let answer = match ask {
                Some(ask) => match panic::catch_unwind(AssertUnwindSafe(|| core.terminal_starts.answer(ask))) {
                    Ok(answer) => answer,
                    Err(_) => {
                        log!("hylla-sessions: client {id}: the terminal start host panicked; its ask gets no answer");
                        return Ok(());
                    }
                },
                None => proto::TerminalStartAnswer::Refused {
                    code: ASK_UNREADABLE_CODE.to_owned(),
                    words: "the session daemon cannot read this terminal start ask; nothing was started".to_owned(),
                },
            };
            return proto::write_json(&mut stream, Tag::TerminalStarted, &answer);
        }
        Request::UnreadableIngest => {
            return ingest::write_answer(
                &mut stream,
                ingest::refusal(INGEST_UNREADABLE_CODE, INGEST_UNREADABLE_WORDS),
            );
        }
        Request::Ingest(ask) => {
            return ingest::answer_ingest(id, stream, &core.ingests, ask, INGEST_BEAT);
        }
        Request::AgentEnded(ask) => {
            // With no answer, the asker cannot know whether the core took the ask.
            let Some(answer) = answer_ended(id, &core.endeds, ask) else {
                return Ok(());
            };
            return proto::write_json(&mut stream, Tag::AgentEndAnswer, &answer);
        }
        Request::ListClosed => {
            let closed: Vec<String> = lock(&core.closed).iter().cloned().collect();
            return proto::write_json(&mut stream, Tag::ClosedListing, &closed);
        }
        Request::Watch => return watch(id, stream, core),
        Request::Dismiss(Dismiss {
            session: name,
            grace_ms,
        }) => {
            return match dismiss(core, &name, grace_ms.map(Duration::from_millis)) {
                None => {
                    let message = MOVING_WORDS.to_owned();
                    proto::write_json(&mut stream, Tag::Refused, &Refused { message })
                }
                Some(true) => proto::write_frame(&mut stream, Tag::Dismissed, &[]),
                Some(false) => {
                    proto::write_json(&mut stream, Tag::NoSession, &NoSession { session: name })
                }
            };
        }
        Request::Rename(rename) => {
            if let Some(Err(message)) = rename
                .name
                .as_deref()
                .map(|name| check_name(name, rename.max_chars))
            {
                return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
            }
            let held = lock(&core.sessions).get(&rename.session).cloned();
            return match held {
                Some(session) => {
                    // Under the sink lock, as a reset is: a handover's picture
                    // carries the new name, or the rename is refused.
                    let sink = lock(&session.sink);
                    if core.frozen() {
                        drop(sink);
                        let message = MOVING_WORDS.to_owned();
                        return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
                    }
                    lock(&session.about).name = rename.name;
                    drop(sink);
                    proto::write_frame(&mut stream, Tag::Done, &[])
                }
                None => proto::write_json(
                    &mut stream,
                    Tag::NoSession,
                    &NoSession {
                        session: rename.session,
                    },
                ),
            };
        }
        Request::Own(own) => {
            let unreadable =
                |text: &str| text.trim().is_empty() || text.chars().any(char::is_control);
            if let Some(owner) = &own.owner
                && (unreadable(&owner.device) || unreadable(&owner.label))
            {
                let message = format!(
                    "the device with control of a terminal must be named, on one line with no \
                     control characters: {owner:?}"
                );
                return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
            }
            let held = lock(&core.sessions).get(&own.session).cloned();
            return match held {
                Some(session) => {
                    // Under the sink lock, as a rename is: a handover's picture
                    // carries who has control, or the change is refused.
                    let sink = lock(&session.sink);
                    if core.frozen() {
                        drop(sink);
                        let message = MOVING_WORDS.to_owned();
                        return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
                    }
                    lock(&session.about).owner = own.owner;
                    drop(sink);
                    proto::write_frame(&mut stream, Tag::Done, &[])
                }
                None => proto::write_json(
                    &mut stream,
                    Tag::NoSession,
                    &NoSession {
                        session: own.session,
                    },
                ),
            };
        }
        Request::ResetModes(name) => {
            let held = lock(&core.sessions).get(&name).cloned();
            let Some(session) = held else {
                return proto::write_json(
                    &mut stream,
                    Tag::NoSession,
                    &NoSession { session: name },
                );
            };
            let mut sink = lock(&session.sink);
            // Under the sink lock, which a handover takes for its picture of
            // the ring: the reset lands before it and is carried, or is
            // refused.
            if core.frozen() {
                drop(sink);
                let message = MOVING_WORDS.to_owned();
                return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
            }
            sink.ring.push(crate::modes::PROMPT_RESET);
            if let Some(gone) = sink.send(Tag::Output, crate::modes::PROMPT_RESET) {
                session.drop_client_end(gone);
            }
            drop(sink);
            return proto::write_frame(&mut stream, Tag::Done, &[]);
        }
        Request::Open(open) => {
            held_name.clone_from(&open.session);
            open_session(core, &open)
        }
        Request::Create(open) => {
            held_name.clone_from(&open.session);
            match open_session(core, &open) {
                // Left as it is: nobody attaches, and its client keeps it.
                Ok((_, false)) => {
                    let there = AlreadyThere {
                        session: open.session,
                    };
                    return proto::write_json(&mut stream, Tag::AlreadyThere, &there);
                }
                found => found,
            }
        }
        Request::Attach(attach) => {
            from = attach.from;
            held_name.clone_from(&attach.session);
            let held = lock(&core.sessions).get(&attach.session).cloned();
            match held {
                Some(session) => Ok((session, false)),
                None => {
                    return proto::write_json(
                        &mut stream,
                        Tag::NoSession,
                        &NoSession {
                            session: attach.session,
                        },
                    );
                }
            }
        }
    };
    let (session, created) = match found {
        Ok(found) => found,
        Err(message) => {
            return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
        }
    };
    let mut let_go = LetGo {
        id,
        name: held_name.clone(),
        session: session.clone(),
        core,
        opened: created,
        holds: created,
    };
    if created && crate::handover::fault(OPEN_WAITS_FOR_HANDOVER_FAULT) {
        wait_for_count(core, Instant::now() + timeouts.open);
    }
    let (cols, rows) = pty::get_size(&session.control).unwrap_or_else(|e| {
        // An ended or hung-up session's terminal may no longer answer; its
        // replay then parses at the client's own size.
        log!(
            "hylla-sessions: client {id}: size of pid {}: {e}",
            session.pid
        );
        (0, 0)
    });
    let (previous, resumed) = {
        // The not-ready refusal below, asked before a stuck client is cut off
        // too, so an attach that is refused cuts nobody off.
        let not_ready = || !created && from.is_none() && lock(&session.about).pending;
        let mut sink = attach_sink(id, &session, core, not_ready);
        // Under the sink lock, which a handover takes to move this session's
        // client: an attach either lands before and is moved, or is refused.
        if core.frozen() {
            drop(sink);
            // Refused before it attached: an opener lets go now, before its
            // refusal is read.
            drop(let_go);
            let message = MOVING_WORDS.to_owned();
            return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
        }
        // Under the sink lock, as every attach: a plain open or a fresh attach
        // of a session its creator has not let go of is refused. A resume goes
        // on: it is a client moving its own connection, such as an opener
        // coming back after a move, and refusing it would cut that opener off
        // from its session. The daemon cannot tell whose resume it is.
        if not_ready() {
            drop(sink);
            let message = NOT_READY_WORDS.to_owned();
            return proto::write_json(&mut stream, Tag::Refused, &Refused { message });
        }
        let truncated = sink.ring.truncated();
        let offset = sink.ring.written();
        let resumed = from.and_then(|from| sink.ring.since(from)).is_some();
        // A resumed client already holds the modes; anyone else reads the
        // ones in force where the ring begins before the ring itself.
        let header = if resumed {
            Vec::new()
        } else {
            sink.ring.front().header()
        };
        let replay_from = match from {
            Some(from) if resumed => from,
            _ => sink.ring.start(),
        };
        let sizes = crate::ring::behind(sink.ring.sizes_from(replay_from), header.len());
        let replay = match from {
            Some(from) if resumed => sink.ring.since(from).unwrap_or_default(),
            _ => sink.ring.contents(),
        };
        let attached = Attached {
            pid: session.pid,
            created,
            truncated,
            replay_bytes: (header.len() + replay.len()) as u64,
            cols,
            rows,
            offset,
            resumed,
            sizes,
            input_timeout_ms: Some(u64::try_from(timeouts.input.as_millis()).unwrap_or(u64::MAX)),
            space: lock(&session.about).space.clone(),
        };
        if let Err(e) = send_attached(&mut stream, &attached, &header, replay) {
            drop(sink);
            log_attach(id, conn_fd, &held_name, created, from, resumed, false);
            log_end(
                id,
                conn_fd,
                &held_name,
                &attach_failed_words("sending its attach", &e),
            );
            return Err(e);
        }
        // Nothing was read past this client's offset while it was away, so
        // the session may run on now that it holds it.
        session.reader.release();
        let_go.holds = true;
        // Told, and still kept: a client that hears this may go away before
        // its user sees it, so only a dismissal ends an ended session.
        if let Some(exit) = sink.exited {
            let told = proto::write_json(&mut stream, Tag::Exit, &exit);
            // The log lines wait for the sink lock: stderr can block.
            drop(sink);
            log_attach(id, conn_fd, &held_name, created, from, resumed, true);
            log_end(id, conn_fd, &held_name, &already_ended_words(&told));
            return told;
        }
        // One client per session: a second window takes the session over.
        let kept = match stream.try_clone() {
            Ok(kept) => kept,
            Err(e) => {
                drop(sink);
                let e = ProtoError::from(e);
                log_attach(id, conn_fd, &held_name, created, from, resumed, true);
                log_end(
                    id,
                    conn_fd,
                    &held_name,
                    &attach_failed_words("keeping its connection", &e),
                );
                return Err(e);
            }
        };
        session.keep_client_end(id, &kept);
        (sink.client.replace((id, kept)), resumed)
    };
    log_attach(id, conn_fd, &held_name, created, from, resumed, true);
    // Outside the sink lock, so the session's output never waits on it.
    if let Some((previous_id, previous)) = previous {
        tell_taken_over(previous_id, previous);
    }
    let mut told_terminal_closed = false;
    let (ended, ending) = loop {
        match proto::read_frame(&mut stream) {
            Ok(Some((Tag::Input, bytes))) => {
                // Input leaves an assigned session hidden: it is news only once
                // its opener lets go.
                let written = pty::write_input(&mut lock(&session.input), &bytes, timeouts.input);
                match written {
                    Ok(()) => {}
                    Err(InputError::Stalled { undelivered }) => {
                        let sent = end_stalled(id, &session, undelivered, timeouts.input);
                        break (Ok(()), Ending::told(Tag::InputStalled, sent));
                    }
                    Err(InputError::Io(e)) => {
                        if let Some(ending) = terminal_failed(id, &session, "writing input to", &e)
                        {
                            break (Ok(()), ending);
                        }
                        if !told_terminal_closed {
                            told_terminal_closed = true;
                            log!(
                                "hylla-sessions: client {id}: input for pid {} discarded: its \
                                 terminal has closed, and the exit goes to this client",
                                session.pid
                            );
                        }
                    }
                }
            }
            Ok(Some((Tag::Close, _))) => {
                lock(&core.closed).insert(held_name.clone());
                if let Err(e) = session.hang_up()
                    && let Some(ending) = terminal_failed(id, &session, "hanging up", &e)
                {
                    break (Ok(()), ending);
                }
            }
            Ok(Some((Tag::Resize, body))) => {
                let size: Resize = match proto::parse(Tag::Resize, &body) {
                    Ok(size) => size,
                    Err(e) => break end_on_frame(id, &session, e),
                };
                match pty::set_size(&session.control, size.cols, size.rows) {
                    // Output the reader has not yet taken is counted at the
                    // new size; a shell redraws for the new size once told.
                    Ok(()) => lock(&session.sink).ring.resized(size.cols, size.rows),
                    Err(e) => {
                        if let Some(ending) = terminal_failed(id, &session, "resizing", &e) {
                            break (Ok(()), ending);
                        }
                    }
                }
            }
            Ok(Some((got, _))) => {
                let e = ProtoError::Unexpected {
                    expected: Tag::Input,
                    got,
                };
                break end_on_frame(id, &session, e);
            }
            Ok(None) => break (Ok(()), Ending::End),
            Err(e) => break end_on_frame(id, &session, e),
        }
    };
    // Detach only if this client still holds the session; the session keeps
    // running either way.
    let mut sink = lock(&session.sink);
    let holder = sink.client.as_ref().map(|(held, _)| *held);
    let kept = if holder == Some(id) {
        sink.client.take().map(|(_, kept)| kept)
    } else {
        None
    };
    let exited = sink.exited.is_some();
    drop(sink);
    session.drop_client_end(id);
    let holder = Holder::read(core, id, holder, exited);
    let mut how = ending_words(&ending, &holder);
    // A clean end while this connection held the session: say what the socket was.
    if let (Ending::End, Holder::This, Some(kept), Some(accepted)) =
        (&ending, &holder, &kept, &accepted)
    {
        let listener = core.host.as_ref().map(|h| h.listener.as_raw_fd());
        how.push_str(
            &EndFacts::read(accepted, conn_fd, kept.as_raw_fd(), listener).words(accepted),
        );
    }
    drop(kept);
    log_end(id, conn_fd, &held_name, &how);
    ended
}

fn identity(core: &Core) -> Identity {
    let exe = core.host.as_ref().and_then(|h| h.exe.clone());
    Identity {
        protocol: PROTOCOL,
        pid: std::process::id(),
        exe: exe.as_ref().map(|e| e.path.display().to_string()),
        exe_dev: exe.as_ref().map(|e| e.dev),
        exe_ino: exe.as_ref().map(|e| e.ino),
        can_hand_over: core.host.as_ref().is_some_and(|h| h.relaunch.is_some()),
    }
}

/// Ends this client's connection with a frame that says why, if it still
/// holds the session; a client already taken over has been told that instead.
/// Says whether the frame went out.
fn end_mine<T: serde::Serialize>(id: u64, session: &Session, tag: Tag, why: &T) -> bool {
    let mine = {
        let mut sink = lock(&session.sink);
        if sink.client.as_ref().is_some_and(|(held, _)| *held == id) {
            session.drop_client_end(id);
            sink.client.take()
        } else {
            None
        }
    };
    let Some((_, stream)) = mine else {
        return false;
    };
    match serde_json::to_vec(why) {
        Ok(body) => end_with(id, stream, tag, &body),
        Err(e) => {
            log!("hylla-sessions: client {id}: encoding a {tag:?} notice: {e}");
            shutdown(&stream);
            false
        }
    }
}

/// [`end_mine`] with an `InputStalled`; says whether it went out.
fn end_stalled(id: u64, session: &Session, undelivered: usize, waited: Duration) -> bool {
    let stalled = InputStalled {
        undelivered: undelivered as u64,
        waited_ms: u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
    };
    end_mine(id, session, Tag::InputStalled, &stalled)
}

/// Whether a failed call on the session's terminal ends this client. EIO is
/// the terminal's last slave closing: the shell is gone or going, and the
/// waiter's `Exit` must still reach this client, so it stays attached. Any
/// other failure ends it with a `Refused` naming the error, never a bare
/// close, which the app reads as a dead daemon; the session keeps running.
/// `None` while it stays attached, else how it ended.
fn terminal_failed(id: u64, session: &Session, doing: &str, e: &io::Error) -> Option<Ending> {
    if e.raw_os_error() == Some(libc::EIO) {
        return None;
    }
    let message = format!(
        "{doing} the terminal of pid {} failed: {e}; the session is still running",
        session.pid
    );
    log!("hylla-sessions: client {id}: {message}");
    let sent = end_mine(id, session, Tag::Refused, &Refused { message });
    Some(Ending::told(Tag::Refused, sent))
}

/// The daemon outlives the app by design, so a frame it cannot read most
/// often comes from an app updated past it. A bare close would read as a dead
/// daemon, so a client still attached is told which frame and why. Says
/// whether that frame went out.
fn refuse_frame(id: u64, session: &Session, e: &ProtoError) -> bool {
    if !unreadable(e) {
        return false;
    }
    let message = cannot_read(e);
    end_mine(id, session, Tag::Refused, &Refused { message })
}

/// [`refuse_frame`], with how it ended the connection, for its last log line.
fn end_on_frame(id: u64, session: &Session, e: ProtoError) -> (Result<(), ProtoError>, Ending) {
    let sent = refuse_frame(id, session, &e);
    let ending = Ending::of(&e, sent);
    (Err(e), ending)
}

/// Writes an attach's `Attached` and its replay.
fn send_attached(
    stream: &mut UnixStream,
    attached: &Attached,
    header: &[u8],
    replay: &[u8],
) -> Result<(), ProtoError> {
    proto::write_json(stream, Tag::Attached, attached)?;
    // The client reads frames until the declared length, so an empty ring
    // after a header sends no frame of its own.
    if !header.is_empty() {
        proto::write_frame(stream, Tag::Replay, header)?;
    }
    if header.is_empty() || !replay.is_empty() {
        proto::write_replay(stream, replay)?;
    }
    Ok(())
}

/// Logs a client's attach with this daemon's pid and the connection's
/// descriptor: the daemons of a handover share one stderr, and each attach is
/// read against its connection's end. Ids and offsets only, never terminal
/// content. `sent` says whether its `Attached` and replay went out: one
/// whose write failed never attached.
fn log_attach(
    id: u64,
    fd: RawFd,
    name: &str,
    created: bool,
    from: Option<u64>,
    resumed: bool,
    sent: bool,
) {
    log_line(&attach_words(id, fd, name, created, from, resumed, sent));
}

fn attach_words(
    id: u64,
    fd: RawFd,
    name: &str,
    created: bool,
    from: Option<u64>,
    resumed: bool,
    sent: bool,
) -> String {
    let how = match from {
        _ if created => "it made the session".to_owned(),
        Some(from) if resumed => format!("following a move, from byte {from}"),
        Some(from) => format!("following a move; byte {from} is gone, so all was replayed"),
        None => "a fresh attach".to_owned(),
    };
    let did = if sent {
        "attached to"
    } else {
        "was not attached to"
    };
    let what_went_out = if sent {
        ""
    } else {
        "; its attach did not go out"
    };
    format!(
        "hylla-sessions: client {id} {did} {name:?} in pid {}, descriptor {fd}: \
         {how}{what_went_out}",
        std::process::id()
    )
}

/// Logs how an attached connection ended, so no end goes unaccounted for:
/// a bare close reads to the client as a dead daemon.
fn log_end(id: u64, fd: RawFd, name: &str, how: &str) {
    log_line(&end_words(id, fd, name, how));
}

fn end_words(id: u64, fd: RawFd, name: &str, how: &str) -> String {
    format!(
        "hylla-sessions: client {id} of {name:?} ended in pid {}, descriptor {fd}: {how}",
        std::process::id()
    )
}

/// The end words of an attach to a session that had already ended: the
/// `Exit` it was told, or the write's error.
fn already_ended_words(told: &Result<(), ProtoError>) -> String {
    match told {
        Ok(()) => "its session had already ended; told Exit".to_owned(),
        Err(e) => format!("its session had already ended; telling it Exit failed: {e}"),
    }
}

/// The end words of an attach that failed after its `Attached` may have
/// reached the client.
fn attach_failed_words(doing: &str, e: &ProtoError) -> String {
    format!("{doing} failed: {e}")
}

/// How an attached connection's read loop ended.
#[derive(Debug, PartialEq)]
enum Ending {
    /// Its read reached the connection's end, or this daemon's frame to end
    /// it did not go out.
    End,
    /// Its read failed; the error's kind and, for a body that is not valid
    /// JSON, where in it the parse stopped: never what was read.
    ReadFailed(String),
    /// This daemon ended it with this frame, sent while the connection still
    /// held its session.
    Told(Tag),
}

impl Ending {
    /// `Told(tag)` when the frame went out. Otherwise the connection had
    /// already lost its session, or the write failed, and the holder's words
    /// say which.
    fn told(tag: Tag, sent: bool) -> Self {
        if sent { Self::Told(tag) } else { Self::End }
    }

    /// A read's error, and whether this daemon's `Refused` for it went out.
    fn of(e: &ProtoError, sent: bool) -> Self {
        if sent {
            return Self::Told(Tag::Refused);
        }
        match e {
            ProtoError::Io(io) => Self::ReadFailed(format!("{:?}", io.kind())),
            other => Self::ReadFailed(error_words(other)),
        }
    }
}

/// A protocol error as a log line may carry it: never what the client sent.
fn error_words(e: &ProtoError) -> String {
    match e {
        // serde's own words can quote the client's bytes.
        ProtoError::Json { tag, source } => format!(
            "{tag:?} frame is not valid JSON: {:?} error at line {}, column {}",
            source.classify(),
            source.line(),
            source.column()
        ),
        // The rest carry tags, counts and the system's words only.
        other => other.to_string(),
    }
}

/// Where the session's connection stood as an attached one's loop ended,
/// which says who ended it when its read alone cannot.
#[derive(Debug)]
enum Holder {
    /// This connection still held the session.
    This,
    /// It was told its session is moving.
    Moved,
    /// It was told so, and cut off at the move's deadline.
    CutOff,
    /// Another client took the session over.
    Other(u64),
    /// Nobody holds it, and the session has ended.
    Exited,
    /// Nobody holds it, and the session runs on.
    Nobody,
}

impl Holder {
    /// `holder` and `exited` as read under the sink lock. A move is looked
    /// for before a cut-off: the deadline moves an id from one to the other.
    fn read(core: &Core, id: u64, holder: Option<u64>, exited: bool) -> Self {
        if holder == Some(id) {
            return Self::This;
        }
        if lock(&core.moving).contains_key(&id) {
            return Self::Moved;
        }
        if lock(&core.cut_off).contains(&id) {
            return Self::CutOff;
        }
        match holder {
            Some(other) => Self::Other(other),
            None if exited => Self::Exited,
            None => Self::Nobody,
        }
    }
}

/// An end with no frame of its own while nobody holds the session.
const DROPPED_WORDS: &str = "dropped with no frame: a write to it failed, as the line before \
                             says, or the client that took it over is gone too";

fn ending_words(ending: &Ending, holder: &Holder) -> String {
    let failed = match ending {
        Ending::Told(tag) => return format!("this daemon ended it with {tag:?}"),
        Ending::End => None,
        Ending::ReadFailed(kind) => Some(kind),
    };
    let what = match holder {
        Holder::This => {
            return match failed {
                None => "the client closed it".to_owned(),
                Some(kind) => format!("a read failed: {kind}"),
            };
        }
        Holder::Moved => "told Moving; it left to follow its session".to_owned(),
        Holder::CutOff => "told Moving, then cut off at the move's deadline".to_owned(),
        Holder::Other(other) => format!("client {other} now holds it"),
        Holder::Exited => "its session has ended".to_owned(),
        Holder::Nobody => DROPPED_WORDS.to_owned(),
    };
    match failed {
        None => what,
        Some(kind) => format!("{what}; then a read failed: {kind}"),
    }
}

/// What a connection's descriptor named when it was accepted, so its end can
/// tell a socket the system ended from a descriptor number another file took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Accepted {
    socket: Result<FdIdentity, i32>,
    peer: Result<libc::pid_t, i32>,
}

impl Accepted {
    fn read(fd: RawFd) -> Self {
        Self {
            socket: fd_identity(fd),
            peer: peer_pid(fd),
        }
    }
}

/// The file a descriptor names: its device, its inode and its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FdIdentity {
    dev: u64,
    ino: u64,
    kind: u32,
}

/// What a clean end of file left behind, read once as the connection ends,
/// never per frame. Each fact that did not read holds its errno.
#[derive(Debug)]
struct EndFacts {
    /// The connection's descriptor number, read again now.
    now: Result<FdIdentity, i32>,
    /// The clone the sink kept of the connection.
    kept: Result<FdIdentity, i32>,
    /// A peek on the kept clone: the bytes waiting, at most `PEEK_CAP`; 0 is
    /// its end.
    peek: Result<usize, i32>,
    /// The peer's pid, read again from the kept clone.
    peer_now: Result<libc::pid_t, i32>,
    /// Whether the pid read at accept (or, failing that, now) still runs. A
    /// pid can be reused between accept and end, so this reads the pid only.
    alive: Liveness,
    /// The kernel's flags of the kept clone; `None` where the system gives none.
    state: Option<Result<SocketState, i32>>,
    /// The kernel's flags of the daemon's listener, which accepted sockets
    /// copy; `None` where the system gives none or no listener is held.
    listener: Option<Result<SocketState, i32>>,
}

impl EndFacts {
    fn read(accepted: &Accepted, fd: RawFd, kept: RawFd, listener: Option<RawFd>) -> Self {
        let peer_now = peer_pid(kept);
        let alive = accepted
            .peer
            .or(peer_now)
            .map_or(Liveness::Unknown, pid_liveness);
        Self {
            now: fd_identity(fd),
            kept: fd_identity(kept),
            peek: peek_len(kept),
            peer_now,
            alive,
            state: socket_state::read(kept),
            listener: listener.and_then(socket_state::read),
        }
    }

    /// A short suffix for the end line. "socket" and "kept" say whether the
    /// descriptor number and the kept clone still name the file accepted;
    /// "peek" says what a read would get now; "peer" names the pid read at
    /// accept and whether a process runs under that pid; "state" and
    /// "listener state" give the kernel's flags where the system has them.
    fn words(&self, accepted: &Accepted) -> String {
        let same = |now: &Result<FdIdentity, i32>| match (accepted.socket, now) {
            (_, Err(e)) => errno_words(*e),
            (Err(e), Ok(_)) => format!("unknown, unreadable at accept (errno {e})"),
            (Ok(was), Ok(now)) if was == *now => "same".to_owned(),
            (Ok(_), Ok(now)) => format!("changed (now {})", kind_words(now.kind)),
        };
        let peek = match self.peek {
            Ok(0) => "end".to_owned(),
            Ok(n) if n >= PEEK_CAP => format!("{PEEK_CAP} or more bytes"),
            Ok(n) => format!("{n} bytes"),
            Err(e) if e == libc::EAGAIN || e == libc::EWOULDBLOCK => {
                "open, nothing to read".to_owned()
            }
            Err(e) => errno_words(e),
        };
        let peer = match (accepted.peer, self.peer_now) {
            (Err(e), Err(_)) => format!("peer {}", errno_words(e)),
            (Ok(pid), now) | (Err(_), now @ Ok(pid)) => {
                let alive = match self.alive {
                    Liveness::Alive => "alive (by pid)".to_owned(),
                    Liveness::Zombie => "zombie (by pid)".to_owned(),
                    Liveness::Gone => "gone".to_owned(),
                    Liveness::Unreadable(e) => format!("liveness {}", errno_words(e)),
                    Liveness::Unknown => "liveness unknown".to_owned(),
                };
                let now = match now {
                    Ok(now) if now == pid => String::new(),
                    Ok(now) => format!(", now {now}"),
                    Err(e) => format!(", now {}", errno_words(e)),
                };
                format!("peer {pid} {alive}{now}")
            }
        };
        format!(
            " [socket {}, kept {}, peek {peek}, {peer}{}{}]",
            same(&self.now),
            same(&self.kept),
            socket_state::fact_words("state", self.state),
            socket_state::fact_words("listener state", self.listener),
        )
    }
}

fn errno_words(errno: i32) -> String {
    format!("unreadable (errno {errno})")
}

// mode_t is 16 bits wide on macOS and 32 on Linux.
#[allow(clippy::useless_conversion)]
fn kind_words(kind: u32) -> String {
    let named = [
        (libc::S_IFSOCK, "socket"),
        (libc::S_IFREG, "file"),
        (libc::S_IFIFO, "pipe"),
        (libc::S_IFCHR, "character device"),
        (libc::S_IFDIR, "directory"),
        (libc::S_IFLNK, "link"),
        (libc::S_IFBLK, "block device"),
    ];
    named
        .iter()
        .find(|(mode, _)| u32::from(*mode) == kind)
        .map_or_else(|| format!("kind {kind:o}"), |(_, name)| (*name).to_owned())
}

fn last_errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

// mode_t is 16 bits wide on macOS and 32 on Linux.
#[allow(clippy::useless_conversion)]
fn fd_identity(fd: RawFd) -> Result<FdIdentity, i32> {
    // SAFETY: an all-zero stat is a valid value of a plain C struct.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fstat writes only into the live local it is given; a closed
    // descriptor number gives EBADF.
    if unsafe { libc::fstat(fd, &mut stat) } == -1 {
        return Err(last_errno());
    }
    // st_dev is signed on macOS and unsigned on Linux, and st_ino is narrower
    // on some targets; only equality is used.
    #[allow(clippy::unnecessary_cast)]
    let (dev, ino) = (stat.st_dev as u64, stat.st_ino as u64);
    Ok(FdIdentity {
        dev,
        ino,
        kind: u32::from(stat.st_mode & libc::S_IFMT),
    })
}

/// The bytes waiting on a socket, without taking them and without waiting.
fn peek_len(fd: RawFd) -> Result<usize, i32> {
    let mut buf = [0u8; PEEK_CAP];
    // SAFETY: recv writes at most `buf.len()` bytes into a live local; MSG_PEEK
    // leaves them on the socket and MSG_DONTWAIT never blocks.
    let n = unsafe {
        libc::recv(
            fd,
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    usize::try_from(n).map_err(|_| last_errno())
}

/// The pid of the process on the other end of a socket.
fn peer_pid(fd: RawFd) -> Result<libc::pid_t, i32> {
    #[cfg(target_vendor = "apple")]
    {
        let mut pid: libc::pid_t = 0;
        let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: getsockopt writes at most `len` bytes into a live local.
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&raw mut pid).cast(),
                &mut len,
            )
        };
        if rc == -1 {
            return Err(last_errno());
        }
        Ok(pid)
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: getsockopt writes at most `len` bytes into a live local.
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut cred).cast(),
                &mut len,
            )
        };
        if rc == -1 {
            return Err(last_errno());
        }
        Ok(cred.pid)
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    {
        let _ = fd;
        Err(libc::ENOTSUP)
    }
}

/// What a process under a pid is now, read without any signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Liveness {
    Alive,
    Zombie,
    Gone,
    Unreadable(i32),
    Unknown,
}

/// The most bytes a peek reads.
const PEEK_CAP: usize = 512;

/// The process state `<sys/proc.h>` gives a zombie.
#[cfg(target_vendor = "apple")]
const SZOMB: u32 = 5;

/// What runs under `pid` now, by the system's process table; never a signal.
fn pid_liveness(pid: libc::pid_t) -> Liveness {
    // 0 and below name a process group, never one process.
    if pid <= 0 {
        return Liveness::Unknown;
    }
    #[cfg(target_vendor = "apple")]
    {
        let Ok(size) = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()) else {
            return Liveness::Unknown;
        };
        // SAFETY: an all-zero proc_bsdinfo is a valid value of a C struct of
        // integers and byte arrays.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        // SAFETY: the buffer is live, writable and exactly `size` bytes long.
        let got = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size)
        };
        if got == size {
            return if info.pbi_status == SZOMB {
                Liveness::Zombie
            } else {
                Liveness::Alive
            };
        }
        match last_errno() {
            libc::ESRCH => Liveness::Gone,
            e => Liveness::Unreadable(e),
        }
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => match stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.trim_start().chars().next())
            {
                Some('Z') => Liveness::Zombie,
                Some(_) => Liveness::Alive,
                None => Liveness::Unknown,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Liveness::Gone,
            Err(e) => Liveness::Unreadable(e.raw_os_error().unwrap_or(0)),
        }
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    {
        Liveness::Unknown
    }
}

/// The code of the answer to a launch ask whose body did not read.
const ASK_UNREADABLE_CODE: &str = "ask-unreadable";

/// The words of that answer. Fixed, so nothing the asker sent comes back in them.
const ASK_UNREADABLE_WORDS: &str =
    "the session daemon cannot read this launch ask; nothing was started";

/// Answers a launch ask on the asking connection's own thread, with no lock of this daemon held,
/// so a slow launch holds up no other client. With no handler set, nothing is made, and the
/// answer says so. A handler that panics may already have started the agent, so that ask gets
/// no answer at all: the connection closes, which the asker reads as "may have started", never
/// as a refusal. The panic costs only this ask. This daemon's own line names no payload, but
/// the process's panic hook prints the panic's message to the log, so a handler never panics
/// with ask words.
fn answer_launch(id: u64, launches: &LaunchSlot, ask: AgentLaunchAsk) -> Option<AgentLaunchAnswer> {
    let Some(handler) = launches.get() else {
        return Some(AgentLaunchAnswer::Refused {
            code: NOT_HOSTED_CODE.to_owned(),
            words: "this terminal service hosts no core; nothing was started".to_owned(),
        });
    };
    match panic::catch_unwind(AssertUnwindSafe(|| handler(ask))) {
        Ok(answer) => Some(answer),
        Err(_) => {
            log!(
                "hylla-sessions: client {id}: the launch handler panicked; its ask gets no answer"
            );
            None
        }
    }
}

/// Answers an ended ask on the asking connection's own thread, with no lock of this daemon held.
/// With no handler set, the answer says no core is hosted. A handler that panics gets no answer:
/// the connection closes, and the panic costs only this ask.
fn answer_ended(id: u64, endeds: &EndedSlot, ask: AgentEndedAsk) -> Option<AgentEndedAnswer> {
    let Some(handler) = endeds.get() else {
        return Some(AgentEndedAnswer::Refused {
            code: NOT_HOSTED_CODE.to_owned(),
            words: "this terminal service hosts no core".to_owned(),
        });
    };
    match panic::catch_unwind(AssertUnwindSafe(|| handler(ask))) {
        Ok(answer) => Some(answer),
        Err(_) => {
            log!("hylla-sessions: client {id}: the ended handler panicked; its ask gets no answer");
            None
        }
    }
}

/// Whether the peer is still there and sent something this daemon cannot
/// read. A socket that failed or closed partway through a frame has nobody
/// left to tell. Exhaustive, so a new error decides which side it is on.
fn unreadable(e: &ProtoError) -> bool {
    match e {
        ProtoError::UnknownTag(_)
        | ProtoError::TooLarge(_)
        | ProtoError::Json { .. }
        | ProtoError::Unexpected { .. } => true,
        ProtoError::Io(_) | ProtoError::Truncated | ProtoError::ReplayOverrun { .. } => false,
    }
}

fn cannot_read(e: &ProtoError) -> String {
    format!(
        "the session daemon cannot read a frame on this connection: {e}; any session keeps \
         running"
    )
}

/// Read under one hold of the registry, the lock that an exit, a place and a
/// session becoming news each change under, so a listing never shows half of
/// one of them. It takes no sink lock: a write that blocks on a client that
/// stopped reading holds up no listing, and no request that waits on the
/// registry behind one. A session that is not yet attachable news is left
/// out. Sorted by project, then space,
/// each absent first and then by its id's text, as the daemon holds no order of
/// projects or spaces; then by the tab's place, then by the shell's place in its
/// tab. Places are whole, so no two sessions tie.
fn listing(sessions: &Sessions) -> Vec<Listed> {
    let held: Vec<(Listed, Arc<Session>)> = lock(sessions)
        .iter()
        .filter_map(|(name, session)| entry(name, session).map(|l| (l, session.clone())))
        .collect();
    let mut listed: Vec<Listed> = held
        .into_iter()
        .map(|(listed, session)| with_foreground(listed, &session))
        .collect();
    listed.sort_by(|a, b| {
        let (a, b) = (listed_order(a), listed_order(b));
        a.cmp(&b)
    });
    listed
}

/// Where a session goes in a listing; the session id last, though places never tie.
fn listed_order(l: &Listed) -> (Option<&str>, Option<&str>, Option<u64>, Option<u64>, &str) {
    let (project, space) = (l.project.as_deref(), l.space.as_deref());
    (project, space, l.at, l.pane, l.session.as_str())
}

/// One session's entry as the daemon keeps it, or `None` while it is not yet
/// attachable news. The caller holds the registry, under which the exit is
/// recorded, so the exit is read without the sink.
fn entry(name: &str, session: &Session) -> Option<Listed> {
    let about = {
        let about = lock(&session.about);
        if about.pending {
            return None;
        }
        about.clone()
    };
    let output_ms = session.output_ms.load(Ordering::Relaxed);
    Some(Listed {
        session: name.to_owned(),
        pid: session.pid,
        ring_bytes: session.ring_bytes,
        exited: session.exit_listed.get().copied(),
        name: about.name,
        space: about.space,
        requested_space: about.requested_space,
        project: about.project,
        tab: about.tab,
        at: about.at,
        pane: about.pane,
        owner: about.owner,
        argv: about.argv,
        command: None,
        folder: None,
        started_ms: about.started_ms,
        output_ms: (output_ms > 0).then_some(output_ms),
    })
}

/// `listed` with what is in its terminal's foreground now. Called outside
/// every lock: the system is asked, and output keeps flowing meanwhile. A
/// shell that has ended has no foreground, and its pid may already name some
/// other process.
fn with_foreground(mut listed: Listed, session: &Session) -> Listed {
    let running = listed.exited.is_none() && !session.hung_up.load(Ordering::Acquire);
    if running {
        let foreground = crate::process::foreground(session.control.as_raw_fd());
        listed.command = foreground.and_then(crate::process::command);
        // The shell's own folder where the program's is not readable (one run
        // as another user): the terminal still answered, so the shell is still
        // the one this session started.
        listed.folder = foreground.and_then(|group| {
            crate::process::folder(group).or_else(|| crate::process::folder(session.pid))
        });
    }
    listed
}

/// Makes the session a connection is attached to attachable news once that
/// connection lets go of it, however it ends. A connection told its session
/// is moving is not letting go: its client follows the session to the next
/// daemon, which lists the session at once. Its opener's end still makes news
/// of a session no one holds any more.
struct LetGo<'a> {
    id: u64,
    name: String,
    session: Arc<Session>,
    core: &'a Core,
    /// This connection made the session: its end ends the opening.
    opened: bool,
    /// This connection made the session, or was attached to it: its end lets
    /// go. One refused before it attached never held it.
    holds: bool,
}

impl Drop for LetGo<'_> {
    fn drop(&mut self) {
        if self.opened {
            self.session.opening.store(false, Ordering::Release);
        }
        let moved = self.core.was_moved(self.id);
        if self.holds && !moved {
            self.core.make_ready(&self.name, &self.session);
        } else if self.opened && moved {
            // An opener cut off after a rolled-back move can end after the
            // release deadline, which passed its session over as still opening.
            self.core.ready_unheld();
        }
    }
}

/// The backlog, in bytes of news waiting in a watcher's queue, past which the
/// watcher is dropped as one that stopped reading. It bounds the backlog, not
/// the memory: an entry is refused only when others wait and it would take the
/// queue past this, so an empty queue takes one entry of any size, and the
/// entry being written has left the queue and is not counted.
const WATCH_QUEUE_BYTES: usize = 1024 * 1024;

/// A connection that asked to hear of each session as it becomes attachable.
/// Its own thread writes the news, so a watcher that stops reading stalls only
/// that thread; once its backlog passes [`WATCH_QUEUE_BYTES`] it is dropped,
/// and never holds the daemon or another client.
struct Watcher {
    id: u64,
    queue: Mutex<WatchQueue>,
    wake: Wake,
    /// Ended from outside when the watcher is dropped, so a write its thread
    /// is stuck in fails at once.
    stream: UnixStream,
}

#[derive(Default)]
struct WatchQueue {
    frames: VecDeque<Arc<[u8]>>,
    bytes: usize,
    dropped: bool,
}

impl Watcher {
    /// Queues one announcement; false once the watcher is dropped.
    fn offer(&self, frame: &Arc<[u8]>) -> bool {
        let mut queue = lock(&self.queue);
        if !queue.frames.is_empty() && queue.bytes + frame.len() > WATCH_QUEUE_BYTES {
            queue.dropped = true;
            drop(queue);
            log!(
                "hylla-sessions: watcher {} dropped: it stopped reading",
                self.id
            );
            shutdown(&self.stream);
            self.wake.ring();
            return false;
        }
        queue.bytes += frame.len();
        queue.frames.push_back(frame.clone());
        drop(queue);
        self.wake.ring();
        true
    }

    /// The next announcement to write, or `None` when none waits; an error
    /// once the watcher is dropped.
    fn take(&self) -> Result<Option<Arc<[u8]>>, ProtoError> {
        let mut queue = lock(&self.queue);
        if queue.dropped {
            let gone = io::Error::other("the watcher stopped reading and was dropped");
            return Err(ProtoError::Io(gone));
        }
        let frame = queue.frames.pop_front();
        if let Some(frame) = &frame {
            queue.bytes -= frame.len();
        }
        Ok(frame)
    }
}

/// Serves a [`Tag::Watch`]: answers [`Tag::Watching`], then writes each
/// announcement until its client closes the connection, sends anything at
/// all, or stops reading.
fn watch(id: u64, mut stream: UnixStream, core: &Core) -> Result<(), ProtoError> {
    let watcher = Arc::new(Watcher {
        id,
        queue: Mutex::default(),
        wake: Wake::new()?,
        stream: stream.try_clone()?,
    });
    // Registered before the answer: every session made news after the client
    // reads it is queued here, and goes out after the answer.
    lock(&core.watchers).push(watcher.clone());
    let served = serve_watch(&mut stream, &watcher, core);
    lock(&core.watchers).retain(|w| w.id != id);
    shutdown(&stream);
    served
}

fn serve_watch(stream: &mut UnixStream, watcher: &Watcher, core: &Core) -> Result<(), ProtoError> {
    let made = lock(&core.sessions).len();
    proto::write_frame(stream, Tag::Watching, &[])?;
    if crate::handover::fault(WATCH_WAITS_AFTER_ANSWER_FAULT) {
        wait_for_more(core, made, Instant::now() + core.timeouts.open);
    }
    loop {
        match pty::wait_output(stream.as_fd(), watcher.wake.fd())? {
            Woke::Told => watcher.wake.drain(),
            // Its client sent something or closed: either ends the watch.
            Woke::Output => return Ok(()),
        }
        // Each write is bounded by the client write timeout.
        while let Some(frame) = watcher.take()? {
            proto::write_frame(stream, Tag::Opened, &frame)?;
        }
    }
}

/// Under [`OPEN_WAITS_FOR_HANDOVER_FAULT`]: waits, at most until `deadline`,
/// for a handover to count the sessions.
fn wait_for_count(core: &Core, deadline: Instant) {
    while !core.frozen() {
        if Instant::now() >= deadline {
            log!("hylla-sessions: no handover counted the sessions within the open's bound");
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Under [`WATCH_WAITS_AFTER_ANSWER_FAULT`]: waits, at most until
/// `deadline`, for the registry to hold more than `made` sessions.
fn wait_for_more(core: &Core, made: usize, deadline: Instant) {
    while lock(&core.sessions).len() <= made {
        if Instant::now() >= deadline {
            log!("hylla-sessions: no session was made within the watch's bound");
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Never blocks the caller, as [`refuse`]; the frame is the same in every
/// version, so whatever speaks to this daemon can read it.
fn mismatch(id: u64, mut stream: UnixStream) {
    let ours = Mismatch {
        protocol: PROTOCOL,
        pid: std::process::id(),
    };
    if let Err(e) = stream
        .set_nonblocking(true)
        .map_err(ProtoError::from)
        .and_then(|()| proto::write_json(&mut stream, Tag::Mismatch, &ours))
    {
        log!("hylla-sessions: client {id}: telling it the protocols differ: {e}");
    }
}

/// Every session's about in the registry `map` but `except`'s, locked. Registry before about,
/// as everywhere: only a caller that holds the registry holds more than one about at once.
fn abouts<'a>(
    map: &'a HashMap<String, Arc<Session>>,
    except: Option<&Arc<Session>>,
) -> Vec<MutexGuard<'a, About>> {
    map.values()
        .filter(|s| !except.is_some_and(|except| Arc::ptr_eq(s, except)))
        .map(|s| lock(&s.about))
        .collect()
}

/// Takes `name` out of the registry `map` while it is still `session`, and closes the gap its
/// place leaves in the same step, under the same lock.
fn forget(map: &mut HashMap<String, Arc<Session>>, name: &str, session: &Arc<Session>) {
    if !map.get(name).is_some_and(|s| Arc::ptr_eq(s, session)) {
        return;
    }
    map.remove(name);
    let gone = lock(&session.about).clone();
    let mut rest = abouts(map, None);
    let mut rest: Vec<&mut About> = rest.iter_mut().map(|about| &mut **about).collect();
    crate::place::close_gap(&mut rest, &gone);
}

/// Makes every place in `sessions` whole and places every session that has none, as
/// [`crate::place::settle`] does: for the sessions a handover brought in together.
pub(crate) fn settle_places(sessions: &Sessions) {
    let map = lock(sessions);
    let mut held: Vec<(&str, MutexGuard<'_, About>)> = map
        .iter()
        .map(|(name, session)| (name.as_str(), lock(&session.about)))
        .collect();
    let mut seats: Vec<(&str, &mut About)> = held
        .iter_mut()
        .map(|(name, about)| (*name, &mut **about))
        .collect();
    crate::place::settle(&mut seats);
}

/// Ends `name` for good: an ended session is forgotten now, a running one is
/// hung up and forgotten when its shell goes, and with a `grace`, whatever is
/// still running in its session that long after the hang-up is killed. A
/// person closed it, even where it was already gone, so the daemon remembers
/// the name: a saved tab on it must not come back. False when no such session;
/// `None`, with nothing done, while a handover runs. The check, the marks and
/// the removal share one hold of the registry, the lock a handover freezes
/// under, so a handover never carries a picture that a removal changed halfway.
fn dismiss(core: &Core, name: &str, grace: Option<Duration>) -> Option<bool> {
    let session = {
        let mut map = lock(&core.sessions);
        if core.frozen() {
            return None;
        }
        lock(&core.closed).insert(name.to_owned());
        let Some(session) = map.get(name).cloned() else {
            return Some(false);
        };
        // The exit waiter marks the exit and reads this mark under one hold
        // of the registry too: whichever of the two sees the other's mark
        // removes the session. The exit is read without the sink, so a write
        // that holds the sink holds up no dismissal.
        session.closed.store(true, Ordering::Release);
        let ended = session.exit_listed.get().is_some();
        if ended {
            forget(&mut map, name, &session);
            return Some(true);
        }
        session
    };
    // Outside the registry hold, since its capture lists every process, too
    // slow to hold every other request behind, and before the hang-up, which
    // ends the shell.
    let closing = closing_of(&session);
    if let Err(e) = session.hang_up() {
        log!(
            "hylla-sessions: dismissing {name}: hanging up pid {}: {e}",
            session.pid
        );
    }
    if let Some(grace) = grace
        && let Err(e) = closing.end_after(name, grace)
    {
        log!("hylla-sessions: {name}: cannot end what its hang-up left running: {e}");
    }
    Some(true)
}

/// What a close may end: the members of the shell's session, captured only
/// while this daemon can show the number `session.pid` is still the shell's.
///
/// A shell this daemon started is its child. Until it is reaped its pid,
/// and so its session id, names nobody else, so the capture runs under the
/// lock the reap takes, and only while the shell is not reaped. It then
/// holds the reap off until the close's rounds end, so a job that exec'd in
/// the grace is still shown to be in the terminal's session. Its exit is
/// read and told without the reap, so the hold never delays it.
///
/// An adopted shell is not this daemon's child, and its exit reaches the
/// board only after it happened. With the probe its import set on the
/// instance the old daemon held, the capture runs between two polls that
/// find no exit. Without one, nothing shows its number was not freed and
/// reused: nothing is captured.
fn closing_of(session: &Arc<Session>) -> crate::ClosingSession {
    match &session.exit {
        ExitSource::Child(child) => child.reaping.capture(session.pid),
        ExitSource::Watched(Some(probe)) => {
            crate::ClosingSession::capture_watched(session.pid, probe)
        }
        ExitSource::Watched(None) | ExitSource::Unwatched => crate::ClosingSession::unowned(
            session.pid,
            "a handover brought its shell in with no proof that the session number is still \
             the shell's",
        ),
    }
}

fn open_session(core: &Arc<Core>, open: &Open) -> Result<(Arc<Session>, bool), String> {
    let mut map = lock(&core.sessions);
    if core.frozen() {
        return Err(MOVING_WORDS.to_owned());
    }
    if let Some(found) = map.get(&open.session) {
        return Ok((found.clone(), false));
    }
    if open.ring_bytes == 0 {
        return Err("ring_bytes must be above zero".into());
    }
    if let Some(name) = &open.name {
        let Some(max_chars) = open.name_max_chars else {
            return Err(
                "a terminal's name must come with its declared limit (`name_max_chars`)".into(),
            );
        };
        check_name(name, max_chars)?;
    }
    if let Some(space) = &open.space {
        check_space(space)?;
    }
    // An ordinary session is listed at once, so it takes its place now, under the registry lock
    // held from here to its insert. One made for a space takes it once it is ready.
    let place = if open.space.is_none() {
        let others = abouts(&map, None);
        let others: Vec<&About> = others.iter().map(|about| &**about).collect();
        Some(crate::place::new_place(
            &others,
            &open.session,
            None,
            None,
            None,
        )?)
    } else {
        None
    };
    let pty::Pty { master, mut child } =
        pty::spawn(open).map_err(|e| format!("cannot start {:?}: {e}", open.argv))?;
    let mut about = About {
        name: open.name.clone(),
        owner: None,
        argv: open.argv.clone(),
        started_ms: Some(now_ms()),
        space: open.space.clone(),
        requested_space: open.requested_space.clone(),
        pending: open.space.is_some(),
        ..About::default()
    };
    if let Some(place) = place {
        about.set_place(place);
    }
    let mut ring = Ring::new(open.ring_bytes);
    ring.resized(open.cols, open.rows);
    let (session, output) = match Session::new(
        child.id(),
        about,
        master,
        ring,
        ExitSource::Child(ChildExit::default()),
        None,
    ) {
        Ok(made) => made,
        Err(e) => {
            kill(&mut child);
            return Err(format!("cannot set up the PTY: {e}"));
        }
    };
    let reader = match start_reader(&session, output) {
        Ok(r) => r,
        Err(e) => {
            kill(&mut child);
            return Err(format!("cannot start the output reader: {e}"));
        }
    };
    if let Err((e, waiter)) =
        start_waiter(core, &open.session, &session, reader, Waiter::Child(child))
    {
        // Still unreaped, so its pid is still this shell's: kill it and reap it.
        if let Some(Waiter::Child(mut child)) = waiter {
            kill(&mut child);
        }
        return Err(format!("cannot start the exit waiter: {e}"));
    }
    // Ended by its opener's connection, which the caller holds from here on.
    session.opening.store(true, Ordering::Release);
    map.insert(open.session.clone(), session.clone());
    lock(&core.closed).remove(&open.session);
    drop(map);
    // An ordinary session is news at once; one made for a space once its
    // opener lets go of it.
    if open.space.is_none() {
        core.announce(&open.session, &session);
    }
    Ok((session, true))
}

/// How much a reader still takes once its shell is gone. The queue is first in,
/// first out and a PTY queues far less than this (measured: about 18 KiB on
/// Linux, 1 KiB on macOS), so every byte the shell wrote is taken before it
/// runs out; the bound only stops a job the shell left running from holding
/// the exit back for as long as it keeps printing.
const AFTER_EXIT_READ: usize = 1024 * 1024;

/// Reads the shell's output into the ring and to the attached client, until
/// the terminal closes, the session is hung up, or the shell is gone and what
/// it left queued is read. Parks between reads while paused or held, so a
/// handover sees every byte read in the ring.
///
/// The end of output alone cannot mark the shell's end: macOS revokes the
/// terminal when the shell exits, but Linux leaves it open for as long as a
/// job the shell started in the background holds it.
pub(crate) fn start_reader(session: &Arc<Session>, mut output: File) -> io::Result<JoinHandle<()>> {
    let session = session.clone();
    thread::Builder::new()
        .name(format!("hylla-sessions-read-{}", session.pid))
        .spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            let mut after_exit = 0;
            loop {
                if !session.reader.checkpoint() {
                    break;
                }
                // Read before the wait, so an end told during it is seen on
                // the next turn; once ended, the master's non-blocking read
                // says when the queue is empty.
                let ended = session.reader.ended();
                if !ended {
                    match pty::wait_output(output.as_fd(), session.reader.wake.fd()) {
                        Ok(Woke::Told) => {
                            session.reader.wake.drain();
                            continue;
                        }
                        Ok(Woke::Output) => {}
                        Err(e) => {
                            log!("hylla-sessions: reading pid {}: {e}", session.pid);
                            break;
                        }
                    }
                }
                match output.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        session.output_ms.store(now_ms(), Ordering::Relaxed);
                        let mut sink = lock(&session.sink);
                        sink.ring.push(&buf[..n]);
                        if let Some(gone) = sink.send(Tag::Output, &buf[..n]) {
                            session.drop_client_end(gone);
                        }
                        drop(sink);
                        if ended {
                            after_exit += n;
                            if after_exit >= AFTER_EXIT_READ {
                                break;
                            }
                        }
                    }
                    Err(e) if ended && e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                        ) => {}
                    // EIO is how the last slave closing is reported.
                    Err(e) if e.raw_os_error() == Some(libc::EIO) => break,
                    Err(e) => {
                        log!("hylla-sessions: reading pid {}: {e}", session.pid);
                        break;
                    }
                }
            }
            session.reader.finish();
        })
}

/// How a session's waiter learns its shell's exit.
pub(crate) enum Waiter {
    Child(std::process::Child),
    /// A shell a handover brought in: the board, or only the end of its
    /// output when it cannot be watched.
    Adopted,
}

/// Starts the thread that learns the shell's exit and records it. When the
/// thread cannot start, the waiter comes back with the error, so a caller that
/// holds the shell as its child can still end and reap it itself.
pub(crate) fn start_waiter(
    core: &Arc<Core>,
    name: &str,
    session: &Arc<Session>,
    reader: JoinHandle<()>,
    waiter: Waiter,
) -> Result<(), (io::Error, Option<Waiter>)> {
    let for_waiter = session.clone();
    let core = core.clone();
    let name = name.to_owned();
    // The thread takes the waiter out of this slot. A spawn that fails drops
    // its closure unrun, so the waiter is still here for the caller.
    let slot = Arc::new(Mutex::new(Some(waiter)));
    let for_thread = slot.clone();
    let spawned = thread::Builder::new()
        .name(format!("hylla-sessions-wait-{}", session.pid))
        .spawn(move || {
            let pid = for_waiter.pid;
            let Some(waiter) = lock(&for_thread).take() else {
                return;
            };
            // A child read without its reap, reaped once its exit is told.
            let mut unreaped = None;
            let exited = match (waiter, &for_waiter.exit) {
                (Waiter::Child(mut child), ExitSource::Child(state)) => {
                    // Read without the reap, so a close that holds the reap
                    // off through its grace never delays the exit.
                    let known = crate::process::wait_exit_unreaped(pid);
                    if crate::handover::fault("slow-reap") {
                        // Gone but not reaped: no one can watch it, and its
                        // status is read but not stored yet.
                        thread::sleep(Duration::from_secs(2));
                    }
                    let exited = match known {
                        Some(exited) => {
                            unreaped = Some(child);
                            exited
                        }
                        // Only the reap can give the status.
                        None => reap_child(&state.reaping, &mut child),
                    };
                    *lock(&state.status) = Some(exited);
                    if crate::handover::fault("slow-record") {
                        // Known but not yet recorded: the state a handover
                        // must carry the status across.
                        thread::sleep(Duration::from_secs(1));
                    }
                    exited
                }
                (_, ExitSource::Watched(_)) => core.board.wait(pid, None).unwrap_or(Exited {
                    code: None,
                    signal: None,
                }),
                _ => {
                    if reader.join().is_err() {
                        log!("hylla-sessions: reader for pid {pid} panicked");
                    }
                    log!("hylla-sessions: pid {pid} ended; its exit code cannot be known here");
                    record_exit(&core, &name, &for_waiter, ShellEnd::guessed());
                    return;
                }
            };
            // The last output reaches the client before the exit does.
            for_waiter.reader.end();
            if reader.join().is_err() {
                log!("hylla-sessions: reader for pid {pid} panicked");
            }
            record_exit(&core, &name, &for_waiter, ShellEnd::observed(exited));
            if let (Some(mut child), ExitSource::Child(state)) = (unreaped, &for_waiter.exit) {
                let reaped = reap_child(&state.reaping, &mut child);
                if reaped != exited {
                    log!(
                        "hylla-sessions: pid {pid} read as {exited:?} before its reap and as \
                         {reaped:?} at it"
                    );
                }
            }
        });
    match spawned {
        Ok(_) => Ok(()),
        Err(e) => Err((e, lock(&slot).take())),
    }
}

/// A shell's end as its waiter learned it.
#[derive(Clone, Copy, Debug)]
struct ShellEnd {
    exited: Exited,
    /// Whether the end was seen: the shell's reap, or the board that watches it. An adopted
    /// shell that nothing watches is guessed ended when its output ends, and its output also
    /// ends on a read error while the shell lives on.
    observed: bool,
}

impl ShellEnd {
    /// An end that was seen, as `exited`.
    fn observed(exited: Exited) -> Self {
        Self {
            exited,
            observed: true,
        }
    }

    /// An end guessed from the end of the shell's output, with no exit known.
    fn guessed() -> Self {
        Self {
            exited: Exited {
                code: None,
                signal: None,
            },
            observed: false,
        }
    }
}

/// Records the end of session `name`: the listing marks it, its client hears it, and, only
/// when the end was seen, the exit handler is told, as it ends the record of the agent that
/// held the terminal.
fn record_exit(core: &Core, name: &str, session: &Arc<Session>, end: ShellEnd) {
    let exited = end.exited;
    // The exit's mark and the read of a dismissal's mark share one hold of
    // the registry, as a dismissal's do, so exactly one of the two sees the
    // other's mark. A listing reads the mark under the registry too. The
    // session stays, listed as ended, until it is dismissed: a client told of
    // the exit may go away before its user sees it. One dismissed while
    // running goes now.
    {
        let mut map = lock(&core.sessions);
        let _ = session.exit_listed.set(exited); // set once: a shell exits once
        if session.closed.load(Ordering::Acquire) {
            forget(&mut map, name, session);
        }
    }
    // With the registry let go: a client that stopped reading holds this
    // write for up to the client write bound, and no request that takes the
    // registry waits on it.
    let mut sink = lock(&session.sink);
    match serde_json::to_vec(&exited) {
        Ok(body) => {
            if let Some(gone) = sink.send(Tag::Exit, &body) {
                session.drop_client_end(gone);
            }
        }
        Err(e) => log!("hylla-sessions: encoding exit of {}: {e}", session.pid),
    }
    sink.exited = Some(exited);
    if let Some((id, stream)) = sink.client.take() {
        session.drop_client_end(id);
        shutdown(&stream);
    }
    drop(sink);
    if end.observed {
        core.exits.tell(name, exited, log_line);
    }
}

/// Reaps child shell `child` once no close holds its reap, and gives its
/// status.
fn reap_child(reaping: &crate::Reaping, child: &mut std::process::Child) -> Exited {
    let pid = child.id();
    match reaping.reap(|| child.try_wait().transpose()) {
        Ok(status) => Exited {
            code: status.code(),
            signal: status.signal(),
        },
        Err(e) => {
            log!("hylla-sessions: reaping pid {pid}: {e}");
            Exited {
                code: None,
                signal: None,
            }
        }
    }
}

fn kill(child: &mut std::process::Child) {
    if let Err(e) = child.kill() {
        log!("hylla-sessions: killing pid {}: {e}", child.id());
    }
    if let Err(e) = child.wait() {
        log!("hylla-sessions: reaping pid {}: {e}", child.id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unicode 16.0's Cf (DerivedGeneralCategory 16.0.0): 170 code points.
    /// The crate's check refuses exactly these, so no character a name could
    /// hide behind slipped out when the hand-kept table went.
    const UNICODE_16_CF: &[(u32, u32)] = &[
        (0x00AD, 0x00AD),
        (0x0600, 0x0605),
        (0x061C, 0x061C),
        (0x06DD, 0x06DD),
        (0x070F, 0x070F),
        (0x0890, 0x0891),
        (0x08E2, 0x08E2),
        (0x180E, 0x180E),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x2064),
        (0x2066, 0x206F),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0001, 0xE0001),
        (0xE0020, 0xE007F),
    ];

    #[test]
    fn the_cf_check_matches_unicode_16s_cf_on_every_code_point() {
        let count: u32 = UNICODE_16_CF.iter().map(|(lo, hi)| hi - lo + 1).sum();
        assert_eq!(count, 170);
        let in_set = |n: u32| UNICODE_16_CF.iter().any(|&(lo, hi)| (lo..=hi).contains(&n));
        let differ: Vec<u32> = (0..=0x10_FFFFu32)
            .filter_map(|n| char::from_u32(n).map(|c| (n, c)))
            .filter(|&(n, c)| is_format(c) != in_set(n))
            .map(|(n, _)| n)
            .collect();
        assert!(differ.is_empty(), "{differ:x?}");
    }

    fn hello(stream: &mut UnixStream) {
        proto::write_json(stream, Tag::Hello, &Hello { protocol: PROTOCOL }).unwrap();
    }

    fn second() -> Timeouts {
        Timeouts {
            client_write: Duration::from_secs(1),
            open: Duration::from_secs(1),
            input: Duration::from_secs(1),
        }
    }

    /// A core with one session, "s", whose "terminal" is `/dev/null` opened
    /// for reading only: every write fails with EBADF and every resize with
    /// ENOTTY, terminal errors that are not EIO. No socket of its own.
    fn null_session() -> (Arc<Core>, Arc<Session>) {
        let core = Arc::new(Core::new(second(), None));
        let (session, _output) = Session::new(
            0,
            About::default(),
            File::open("/dev/null").unwrap(),
            Ring::new(1024),
            ExitSource::Child(ChildExit::default()),
            None,
        )
        .unwrap();
        lock(&core.sessions).insert("s".into(), session.clone());
        (core, session)
    }

    fn open_s() -> Open {
        Open {
            session: "s".into(),
            argv: vec!["/bin/sh".into()],
            cwd: None,
            env: vec![],
            cols: 80,
            rows: 24,
            ring_bytes: 1024,
            space: None,
            name: None,
            name_max_chars: None,
            requested_space: None,
        }
    }

    /// A zero open timeout drops every connection before its first byte, and a
    /// zero input timeout ends a client at the first full input queue; both
    /// are refused before anything is bound.
    #[test]
    fn a_zero_timeout_of_any_kind_is_refused_before_binding() {
        let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let second = Duration::from_secs(1);
        let config = |write, open, input| Config {
            socket: socket.clone(),
            client_write_timeout: write,
            open_timeout: open,
            input_timeout: input,
            relaunch: None,
        };
        assert!(matches!(
            Daemon::bind(config(Duration::ZERO, second, second)),
            Err(DaemonError::ZeroWriteTimeout)
        ));
        assert!(matches!(
            Daemon::bind(config(second, Duration::ZERO, second)),
            Err(DaemonError::ZeroOpenTimeout)
        ));
        assert!(matches!(
            Daemon::bind(config(second, second, Duration::ZERO)),
            Err(DaemonError::ZeroInputTimeout)
        ));
        assert!(!socket.exists(), "a refused config still bound {socket:?}");
    }

    /// A handover whose asker closed before the daemon read its request still
    /// runs: macOS refuses to configure a socket its peer closed, and that
    /// refusal must not drop the handover. Only the answer cannot go out.
    #[test]
    fn a_handover_whose_asker_already_left_still_runs() {
        let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
        let request = Handover {
            exe: "/nonexistent".into(),
            timeout_ms: 1000,
            client_write_timeout_ms: None,
            open_timeout_ms: None,
            input_timeout_ms: None,
        };
        proto::write_json(&mut client_end, Tag::Handover, &request).unwrap();
        drop(client_end);
        // No host: the handover itself fails at once, and nothing moves.
        let core = Arc::new(Core::new(second(), None));
        match serve_client(1, daemon_end, &core) {
            Err(ProtoError::Io(e)) => assert_eq!(
                e.kind(),
                io::ErrorKind::BrokenPipe,
                "the handover never ran: {e}"
            ),
            other => panic!("only the answer was meant to fail: {other:?}"),
        }
    }

    /// Where in a connection a bad frame arrives.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Stage {
        /// As the first frame, in place of `Hello`.
        Hello,
        /// After `Hello`, in place of the request.
        Request,
        /// After `Hello` and an `Open` that attached.
        Attached,
    }

    /// Serves one connection that sends `bad` at `stage`, and returns the
    /// frames it got before the refusal that ended it.
    fn refused_for(stage: Stage, bad: &[u8]) -> (Vec<Tag>, Refused, Arc<Session>) {
        let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
        // Before the daemon end closes: macOS refuses setsockopt after that.
        client_end
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (core, session) = null_session();
        if stage != Stage::Hello {
            hello(&mut client_end);
        }
        if stage == Stage::Attached {
            proto::write_json(&mut client_end, Tag::Open, &open_s()).unwrap();
        }
        client_end.write_all(bad).unwrap();
        let server = thread::spawn(move || serve_client(1, daemon_end, &core));
        let mut tags = Vec::new();
        let refused = loop {
            match proto::read_frame(&mut client_end).unwrap() {
                Some((Tag::Refused, body)) => {
                    break proto::parse::<Refused>(Tag::Refused, &body).unwrap();
                }
                Some((tag, _)) => tags.push(tag),
                None => panic!("a bare close after {tags:?} for {bad:?}"),
            }
        };
        // The daemon still logs what it could not read.
        assert!(server.join().unwrap().is_err(), "{refused:?}");
        (tags, refused, session)
    }

    fn frame(tag: Tag, payload: &[u8]) -> Vec<u8> {
        let mut wire = Vec::new();
        proto::write_frame(&mut wire, tag, payload).unwrap();
        wire
    }

    #[test]
    fn a_peer_is_served_only_when_it_runs_as_the_daemons_own_user() {
        let (daemon_end, _client_end) = UnixStream::pair().unwrap();
        // SAFETY: geteuid takes no arguments and cannot fail.
        let own = unsafe { libc::geteuid() };
        assert_eq!(peer_uid(&daemon_end).unwrap(), own);
        assert_eq!(check_peer(&daemon_end, own), Ok(()));
        let other = own.wrapping_add(1);
        let refused = check_peer(&daemon_end, other).unwrap_err();
        assert!(
            refused.contains(&format!("serves only uid {other}"))
                && refused.contains(&format!("from uid {own}")),
            "{refused}"
        );
    }

    /// `/bin/sh -c script` leading a session of its own, returned once
    /// `ready` holds for its pid. The caller kills and reaps it.
    fn leader(script: &str, ready: impl Fn(u32) -> bool) -> std::process::Child {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", script]);
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready(child.id()) {
            if Instant::now() >= deadline {
                let _ = child.kill(); // ends the stand-in that never got ready
                let _ = child.wait(); // reaps it; nothing to report either way
                panic!("pid {} never got ready", child.id());
            }
            thread::sleep(Duration::from_millis(10));
        }
        child
    }

    /// Ready once `pid` runs `sleep` itself: each exec before it gives the
    /// process a new instance, which a capture made earlier would not pin.
    fn sleeping(pid: u32) -> bool {
        crate::process::name(pid).as_deref() == Some("sleep")
    }

    /// Ready once the leader itself runs `sleep` and its job runs `sleep`
    /// beside it in its session: the job is forked before the leader's exec,
    /// so both instances are settled.
    fn with_job(pid: u32) -> bool {
        sleeping(pid)
            && crate::process::session_members(pid)
                .into_iter()
                .any(|p| p != pid && sleeping(p))
    }

    /// A session for shell `pid`, its terminal `/dev/null`, with no reader
    /// or waiter.
    fn session_for(pid: u32, exit: ExitSource) -> Arc<Session> {
        let master = File::open("/dev/null").unwrap();
        Session::new(pid, About::default(), master, Ring::new(1024), exit, None)
            .unwrap()
            .0
    }

    /// What a session's waiter showed of its shell's exit while a close held
    /// the reap, and whether the reap came once the hold went.
    struct UnderHold {
        known: Option<Exited>,
        told: Option<Exited>,
        unreaped: Option<Exited>,
        reaped_while_held: bool,
        reaped_after: bool,
    }

    /// A close captures a shell and holds its reap; the shell is then
    /// killed, and its waiter started. Read once the exit is told, or after
    /// five seconds.
    fn exit_under_a_held_close() -> UnderHold {
        let mut shell = leader("exec /bin/sleep 30", sleeping);
        let pid = shell.id();
        let core = Arc::new(Core::new(second(), None));
        let session = session_for(pid, ExitSource::Child(ChildExit::default()));
        lock(&core.sessions).insert("s".to_owned(), session.clone());
        let ExitSource::Child(child) = &session.exit else {
            unreachable!("made as a child")
        };
        let hold = closing_of(&session);
        assert_eq!(hold.captured().1, None);
        // Our own child, unreaped: the hold keeps its pid ours.
        shell.kill().unwrap();
        let reader = thread::spawn(|| {});
        if start_waiter(&core, "s", &session, reader, Waiter::Child(shell)).is_err() {
            panic!("the waiter did not start");
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&session.sink).exited.is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let seen = UnderHold {
            known: session.known_exit(&core.board),
            told: lock(&session.sink).exited,
            unreaped: crate::pty::exited_unreaped(pid),
            reaped_while_held: child.reaping.is_reaped(),
            reaped_after: false,
        };
        drop(hold);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !child.reaping.is_reaped() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        UnderHold {
            reaped_after: child.reaping.is_reaped(),
            ..seen
        }
    }

    const KILLED: Exited = Exited {
        code: None,
        signal: Some(libc::SIGKILL),
    };

    mod real_program {
        use super::*;

        /// The shell was reaped and its exit not yet recorded when the close came,
        /// and its number now leads a stranger's session: the close ends nothing,
        /// and the stranger runs on well past the grace. Catches: a close that
        /// scans the saved pid without holding the shell unreaped.
        #[test]
        fn a_close_after_the_reap_ends_nothing_in_a_session_that_took_the_number() {
            let mut stranger = leader("exec /bin/sleep 30", sleeping);
            let reaped = Exited {
                code: Some(0),
                signal: None,
            };
            let session = session_for(stranger.id(), ExitSource::Child(ChildExit::reaped(reaped)));
            let core = Core::new(second(), None);
            lock(&core.sessions).insert("s".to_owned(), session);
            assert_eq!(
                dismiss(&core, "s", Some(Duration::from_millis(20))),
                Some(true)
            );
            thread::sleep(Duration::from_millis(500));
            let survived = stranger.try_wait().unwrap().is_none();
            let _ = stranger.kill(); // ends the stranger; already gone is the failure
            let _ = stranger.wait(); // reaps it; nothing to report either way
            assert!(survived, "a close ended the session that took its number");
        }

        /// A shell this daemon holds unreaped is captured with its job; one whose
        /// status is in, or whose reap holds the lock, captures nothing and says
        /// why. Catches: a check that refuses a live shell's own session, or one
        /// that lets a reaped or reaping shell's number be scanned.
        #[test]
        fn a_close_captures_only_while_its_shell_is_held_unreaped() {
            // The leader execs a sleep of its own, so it ends only by the close's
            // kill: a shell that waits on its job exits by itself when the job is
            // killed before it, and then carries no signal.
            let mut shell = leader("/bin/sleep 30 & exec /bin/sleep 31", with_job);
            let pid = shell.id();
            let listed = crate::process::session_members(pid).len();
            let reaped = Exited {
                code: Some(0),
                signal: None,
            };
            let gone = session_for(pid, ExitSource::Child(ChildExit::reaped(reaped)));
            let gone = closing_of(&gone).captured();
            let held = session_for(pid, ExitSource::Child(ChildExit::default()));
            let ExitSource::Child(child) = &held.exit else {
                unreachable!("made as a child")
            };
            let reaping = child.reaping.reap_lock();
            let busy = closing_of(&held).captured();
            drop(reaping);
            let live = closing_of(&held);
            let captured = live.captured();
            // Ends the shell and its job through the captured instances.
            live.end_after("held-unreaped", Duration::ZERO).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let ended = loop {
                if let Some(status) = shell.try_wait().unwrap() {
                    break Some(status);
                }
                if Instant::now() >= deadline {
                    let _ = shell.kill(); // the close did not end it
                    let _ = shell.wait(); // reaps it; nothing to report either way
                    break None;
                }
                thread::sleep(Duration::from_millis(5));
            };
            let deadline = Instant::now() + Duration::from_secs(5);
            while !crate::process::session_members(pid).is_empty() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(gone, (0, Some("its shell was already reaped")));
            assert_eq!(busy, (0, Some("the lock its shell's reap takes was busy")));
            assert!(listed >= 2, "{listed}");
            assert_eq!(captured, (listed, None));
            assert_eq!(
                ended.and_then(|s| s.signal()),
                Some(libc::SIGKILL),
                "the shell's exit: {ended:?}"
            );
            assert_eq!(crate::process::session_members(pid), Vec::<u32>::new());
        }

        /// A shell a handover brought in with no probe is not this daemon's
        /// child, so nothing shows its number is still its own: the close
        /// captures nothing, though the shell runs and no exit was posted.
        /// Catches: an adopted close that scans the bare number.
        #[test]
        fn a_close_of_an_adopted_shell_captures_nothing() {
            let mut shell = leader("exec /bin/sleep 30", sleeping);
            let pid = shell.id();
            let watched = session_for(pid, ExitSource::Watched(None));
            let unwatched = session_for(pid, ExitSource::Unwatched);
            let captured = [
                closing_of(&watched).captured(),
                closing_of(&unwatched).captured(),
            ];
            let _ = shell.kill(); // ends the stand-in shell
            let _ = shell.wait(); // reaps it; nothing to report either way
            for (members, why) in captured {
                assert_eq!(members, 0);
                assert!(why.is_some_and(|w| w.contains("handover")), "{why:?}");
            }
        }

        /// An adopted shell whose probe has seen its exit captures nothing, with
        /// that reason, while it is still unreaped; the same shell, its probe
        /// finding no exit, is captured. Catches: a probe that misses a real
        /// exit, or one that refuses a live shell's own session.
        #[cfg(target_os = "macos")]
        #[test]
        fn a_close_of_an_adopted_shell_captures_only_while_its_probe_finds_no_exit() {
            let mut shell = leader("exec /bin/sleep 30", sleeping);
            let pid = shell.id();
            let live = session_for(pid, ExitSource::Watched(Some(ExitProbe::watch(pid))));
            let watching = session_for(pid, ExitSource::Watched(Some(ExitProbe::watch(pid))));
            let ExitSource::Watched(Some(probe)) = &watching.exit else {
                unreachable!("made with a probe")
            };
            let captured = closing_of(&live).captured();
            // Ends our own child through its handle; it stays unreaped below.
            let _ = shell.kill();
            let deadline = Instant::now() + Duration::from_secs(5);
            while probe.poll() == ProbeState::Running && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            let gone = closing_of(&watching).captured();
            let _ = shell.wait(); // reaps it; nothing to report either way
            assert_eq!(captured, (1, None));
            assert_eq!(gone, (0, Some(crate::process::SHELL_EXITED)));
        }

        /// A close holds the reap through its grace, and the shell exits: its
        /// exit is recorded and told while the hold lasts and the shell is still
        /// unreaped, and the reap follows once the hold goes. Catches: an exit
        /// that waits behind a close's grace and kill rounds, which shows every
        /// closed terminal as running for that long.
        #[test]
        fn an_exit_is_told_while_a_close_still_holds_the_reap() {
            let seen = exit_under_a_held_close();
            assert_eq!(seen.told, Some(KILLED));
            assert!(
                !seen.reaped_while_held,
                "the reap did not wait for the hold"
            );
            assert_eq!(seen.unreaped, Some(KILLED));
            assert!(seen.reaped_after, "the reap never came after the hold");
        }

        /// The same: the status a handover reads is in while the reap is held,
        /// so its wait for a shell gone before the new daemon could watch it
        /// ends at once and carries the code. Catches: a status known only at
        /// the reap, which stalls the handover and can lose the code.
        #[test]
        fn an_exit_is_known_to_a_handover_while_a_close_still_holds_the_reap() {
            let seen = exit_under_a_held_close();
            assert_eq!(seen.known, Some(KILLED));
            assert!(
                !seen.reaped_while_held,
                "the reap did not wait for the hold"
            );
        }

        /// A reap under way holds the lock a handover's token read takes: the
        /// read tries again a few times, then gives no token, rather than waiting
        /// on. A lock freed within those tries gives the token, and so does a
        /// free one. Catches: a blocking read, which hangs a handover for the life
        /// of a shell whose waiter is stuck in its reap; and a read that gives up
        /// at once, which loses the exit of a shell handed over during a close's
        /// listing.
        #[cfg(target_os = "macos")]
        #[test]
        fn a_busy_reap_carries_no_token_and_never_waits() {
            let mut shell = leader("exec /bin/sleep 30", sleeping);
            let session = session_for(shell.id(), ExitSource::Child(ChildExit::default()));
            let ExitSource::Child(child) = &session.exit else {
                unreachable!("made as a child")
            };
            let free = session.carried_token();
            let busy = {
                let _reaping = child.reaping.reap_lock();
                let asking = session.clone();
                let (sent, got) = std::sync::mpsc::channel();
                thread::spawn(move || {
                    let _ = sent.send(asking.carried_token()); // the test may have stopped waiting
                });
                got.recv_timeout(Duration::from_secs(5))
            };
            let freed = {
                let reaping = child.reaping.reap_lock();
                let asking = session.clone();
                let (started, asked) = std::sync::mpsc::channel();
                let reader = thread::spawn(move || {
                    let _ = started.send(()); // the test may have stopped waiting
                    asking.carried_token()
                });
                let _ = asked.recv_timeout(Duration::from_secs(5));
                drop(reaping);
                reader.join().expect("the token reader panicked")
            };
            let _ = shell.kill(); // ends the stand-in shell
            let _ = shell.wait(); // reaps it; nothing to report either way
            assert!(free.is_some(), "a free, unreaped shell gave no token");
            assert_eq!(busy, Ok(None));
            assert_eq!(
                freed, free,
                "a reap lock freed during the tries gave no token"
            );
            // The tries themselves, by count: busy twice then free gives the
            // value on the third try; always busy gives up after every try.
            let mut tries = 0;
            let late = retry_while_busy(|| {
                tries += 1;
                (tries == 3).then_some("read")
            });
            assert_eq!((late, tries), (Some("read"), 3));
            let mut tries = 0;
            let never: Option<()> = retry_while_busy(|| {
                tries += 1;
                None
            });
            assert_eq!((never, tries), (None, TOKEN_READ_TRIES));
        }
    }

    /// Each way an attached connection ends reads as its own words, naming
    /// the frame this daemon sent, the client that took over, or the read's
    /// error kind. Catches: two ends that read alike, which leaves a bare
    /// close with no account in the log.
    #[test]
    fn each_way_an_attached_connection_ends_has_its_own_words() {
        let reset = || {
            Ending::of(
                &ProtoError::Io(io::ErrorKind::ConnectionReset.into()),
                false,
            )
        };
        let unknown = || Ending::of(&ProtoError::UnknownTag(200), false);
        // A frame that did not go out is never told: the holder's words say
        // what happened instead.
        let made = [
            (
                "a reset read",
                reset(),
                Ending::ReadFailed("ConnectionReset".into()),
            ),
            (
                "an unknown tag, refused",
                Ending::of(&ProtoError::UnknownTag(200), true),
                Ending::Told(Tag::Refused),
            ),
            (
                "an unknown tag, not refused",
                unknown(),
                Ending::ReadFailed("unknown frame tag 200".into()),
            ),
            (
                "a stall, told",
                Ending::told(Tag::InputStalled, true),
                Ending::Told(Tag::InputStalled),
            ),
            (
                "a stall, not told",
                Ending::told(Tag::InputStalled, false),
                Ending::End,
            ),
            (
                "a refusal, not told",
                Ending::told(Tag::Refused, false),
                Ending::End,
            ),
        ];
        for (case, got, want) in made {
            assert_eq!(got, want, "{case}");
        }
        let endings = [
            Ending::End,
            reset(),
            unknown(),
            Ending::Told(Tag::InputStalled),
            Ending::Told(Tag::Refused),
        ];
        let holders = [
            Holder::This,
            Holder::Moved,
            Holder::CutOff,
            Holder::Other(7),
            Holder::Exited,
            Holder::Nobody,
        ];
        let words: HashSet<String> = endings
            .iter()
            .flat_map(|ending| holders.iter().map(|holder| ending_words(ending, holder)))
            .collect();
        // A frame this daemon sent names the end whoever holds the session;
        // a read's end or failure reads apart for each holder.
        assert_eq!(words.len(), 2 + 3 * holders.len(), "{words:#?}");
        // Only a frame that went out reads as told.
        for (ending, holder) in endings[..3]
            .iter()
            .flat_map(|ending| holders.iter().map(move |holder| (ending, holder)))
        {
            let said = ending_words(ending, holder);
            for told in ["ended it with", "told TakenOver", "told Exit"] {
                assert!(!said.contains(told), "{said}");
            }
        }
        // (ending, holder, the words, whether they are the whole line)
        let said = [
            (
                &endings[2],
                Holder::Other(7),
                "unknown frame tag 200",
                false,
            ),
            (&Ending::End, Holder::Exited, "its session has ended", true),
            (&Ending::End, Holder::This, "the client closed it", true),
            (&endings[1], Holder::This, "ConnectionReset", false),
            (
                &Ending::End,
                Holder::Other(7),
                "client 7 now holds it",
                true,
            ),
            (&endings[3], Holder::This, "InputStalled", false),
        ];
        for (ending, holder, want, whole) in said {
            let got = ending_words(ending, &holder);
            if whole {
                assert_eq!(got, want, "{ending:?} {holder:?}");
            } else {
                assert!(got.contains(want), "{ending:?} {holder:?}: {got}");
            }
        }
    }

    /// A body that is not valid JSON is logged by where its parse stopped,
    /// never by serde's words, which can quote what the client sent: on the
    /// end line, and on the accept loop's line for a handshake that failed.
    /// Catches: a log line that carries a client's bytes.
    #[test]
    fn an_unreadable_body_is_logged_without_what_the_client_sent() {
        let cases: [(&str, &[u8]); 3] = [
            ("a wrong type", br#"{"cols":"secret words","rows":24}"#),
            ("a broken body", br#"{"cols":80,"rows":"secret words"#),
            ("not json", b"secret words"),
        ];
        for (case, body) in cases {
            let e = proto::parse::<Resize>(Tag::Resize, body).unwrap_err();
            let Ending::ReadFailed(said) = Ending::of(&e, false) else {
                panic!("{case}: not a failed read");
            };
            assert!(!said.contains("secret"), "{case}: {said}");
            assert!(
                said.starts_with("Resize frame is not valid JSON: "),
                "{case}: {said}"
            );
            assert!(said.contains("at line 1, column "), "{case}: {said}");
        }
        let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
        proto::write_frame(
            &mut client_end,
            Tag::Hello,
            br#"{"protocol":"secret words"}"#,
        )
        .unwrap();
        let core = Arc::new(Core::new(second(), None));
        let e = serve_client(1, daemon_end, &core).unwrap_err();
        let said = error_words(&e);
        assert!(!said.contains("secret"), "a handshake: {said}");
        assert!(
            said.starts_with("Hello frame is not valid JSON: "),
            "a handshake: {said}"
        );
    }

    const SOCKET: FdIdentity = FdIdentity {
        dev: 1,
        ino: 2,
        kind: 0o140_000,
    };

    /// The facts a clean end reads, from real descriptors: a client that
    /// closed, one still open, one with bytes waiting, and a descriptor number
    /// that names another file than the one accepted. Catches: a probe that
    /// cannot tell a reused number from a socket the system ended, or one
    /// that names the wrong peer.
    #[test]
    fn a_clean_end_says_what_the_socket_was() {
        let pid = std::process::id();
        let other = tempfile::tempfile().unwrap();
        // (case, what the client sends, whether it then closes, whether the
        // number names another file, the words wanted)
        let cases: [(&str, &[u8], bool, bool, &str); 4] = [
            (
                "a client that closed",
                b"",
                true,
                false,
                "[socket same, kept same, peek end, ",
            ),
            (
                "a client still open",
                b"",
                false,
                false,
                "[socket same, kept same, peek open, nothing to read, ",
            ),
            (
                "bytes waiting",
                b"abc",
                false,
                false,
                "[socket same, kept same, peek 3 bytes, ",
            ),
            (
                "a number another file took",
                b"",
                false,
                true,
                "[socket changed (now file), kept same, peek open, nothing to read, ",
            ),
        ];
        for (case, sent, close, reused, want) in cases {
            let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
            let accepted = Accepted::read(daemon_end.as_raw_fd());
            let kept = daemon_end.try_clone().unwrap();
            client_end.write_all(sent).unwrap();
            if close {
                drop(client_end);
            }
            let fd = if reused {
                other.as_raw_fd()
            } else {
                daemon_end.as_raw_fd()
            };
            let said = EndFacts::read(&accepted, fd, kept.as_raw_fd(), None).words(&accepted);
            assert!(said.starts_with(&format!(" {want}")), "{case}: {said}");
            assert!(
                said.contains(&format!("peer {pid} alive (by pid)")),
                "{case}: {said}"
            );
        }
    }

    /// A pid that names no single process is never read, and this process
    /// reads alive. Catches: a probe that reads a process group as one
    /// process, or one that cannot read a live pid.
    #[test]
    fn a_pid_of_zero_or_below_reads_unknown() {
        for pid in [0, -1] {
            assert_eq!(pid_liveness(pid), Liveness::Unknown, "{pid}");
        }
        let own = libc::pid_t::try_from(std::process::id()).unwrap();
        assert_eq!(pid_liveness(own), Liveness::Alive);
    }

    /// The attach and end lines name the daemon's pid and the connection's
    /// descriptor beside the client's id, and an attach whose write failed
    /// never reads as attached. Catches: a line that drops the descriptor,
    /// so one descriptor in two roles cannot be seen, or one that claims an
    /// attach that did not go out.
    #[test]
    fn the_attach_and_end_lines_name_the_connections_descriptor() {
        let pid = std::process::id();
        let cases = [
            (
                "an attach",
                attach_words(1, 12, "count", false, Some(1904), true, true),
                format!(
                    "hylla-sessions: client 1 attached to \"count\" in pid {pid}, descriptor 12: \
                     following a move, from byte 1904"
                ),
            ),
            (
                "an attach that did not go out",
                attach_words(1, 12, "count", true, None, false, false),
                format!(
                    "hylla-sessions: client 1 was not attached to \"count\" in pid {pid}, \
                     descriptor 12: it made the session; its attach did not go out"
                ),
            ),
            (
                "an end",
                end_words(1, 12, "count", "the client closed it"),
                format!(
                    "hylla-sessions: client 1 of \"count\" ended in pid {pid}, descriptor 12: \
                     the client closed it"
                ),
            ),
            (
                "an end with what the socket was",
                end_words(
                    1,
                    12,
                    "count",
                    &format!(
                        "the client closed it{}",
                        EndFacts {
                            now: Ok(SOCKET),
                            kept: Ok(SOCKET),
                            peek: Ok(0),
                            peer_now: Err(libc::ENOTCONN),
                            alive: Liveness::Alive,
                            state: None,
                            listener: None,
                        }
                        .words(&Accepted {
                            socket: Ok(SOCKET),
                            peer: Ok(1234),
                        })
                    ),
                ),
                format!(
                    "hylla-sessions: client 1 of \"count\" ended in pid {pid}, descriptor 12: \
                     the client closed it [socket same, kept same, peek end, peer 1234 alive (by pid), \
                     now unreadable (errno {})]",
                    libc::ENOTCONN
                ),
            ),
        ];
        for (case, got, want) in cases {
            assert_eq!(got, want, "{case}");
        }
    }

    /// An attach that ends before its read loop reads as what happened: the
    /// `Exit` it was told, or which write failed and how. Catches: a line
    /// that claims a frame went out when its write failed, or two failed
    /// attaches that read alike.
    #[test]
    fn an_attach_that_ends_early_says_what_went_out() {
        let failed = || ProtoError::Io(io::ErrorKind::BrokenPipe.into());
        // (case, its words, what they start with, a phrase they never hold)
        let cases = [
            (
                "told",
                already_ended_words(&Ok(())),
                "its session had already ended; told Exit",
                "failed",
            ),
            (
                "not told",
                already_ended_words(&Err(failed())),
                "its session had already ended; telling it Exit failed: ",
                "told Exit",
            ),
            (
                "sending",
                attach_failed_words("sending its attach", &failed()),
                "sending its attach failed: ",
                "told Exit",
            ),
            (
                "keeping",
                attach_failed_words("keeping its connection", &failed()),
                "keeping its connection failed: ",
                "told Exit",
            ),
        ];
        for (case, said, starts, never) in &cases {
            assert!(said.starts_with(starts), "{case}: {said}");
            assert!(!said.contains(never), "{case}: {said}");
        }
        let words: HashSet<&String> = cases.iter().map(|(_, said, ..)| said).collect();
        assert_eq!(words.len(), cases.len(), "{words:#?}");
    }

    /// The pure wait of an attach on a busy sink. Catches: a stuck client left
    /// to hold the attach, or one that reads, or one nobody can see, cut off.
    #[test]
    fn an_attach_cuts_off_only_a_client_that_makes_no_room() {
        use std::cell::{Cell, RefCell};
        // Turns a client that reads is waited on before the attach waits its
        // turn.
        const TRIES: u32 = 3;
        // (case, tries that find the sink busy, what each busy try hears,
        // the client cut, what the attach got, times the peer was asked)
        type Case = (&'static str, usize, Peer, Option<u64>, &'static str, usize);
        let cases: [Case; 5] = [
            ("free at once", 0, Peer::Reading, None, "tried", 0),
            (
                "busy while its client reads",
                3,
                Peer::Reading,
                None,
                "tried",
                3,
            ),
            (
                "busy past the tries while its client reads",
                100,
                Peer::Reading,
                None,
                "waited",
                4,
            ),
            (
                "busy behind a stuck client",
                1,
                Peer::Stuck(7),
                Some(7),
                "waited",
                1,
            ),
            (
                "busy with nothing to end",
                1,
                Peer::Unknown,
                None,
                "waited",
                1,
            ),
        ];
        for (case, busy, heard, cut_off, got, expect_asked) in cases {
            let tries = Cell::new(0);
            let asked = Cell::new(0);
            let cut = RefCell::new(None);
            let taken = take_or_cut(
                Duration::ZERO,
                TRIES,
                || {
                    tries.set(tries.get() + 1);
                    (tries.get() > busy).then_some("tried")
                },
                || {
                    asked.set(asked.get() + 1);
                    heard
                },
                |id| *cut.borrow_mut() = Some(id),
                || "waited",
            );
            assert_eq!(taken, got, "{case}");
            assert_eq!(*cut.borrow(), cut_off, "{case}");
            assert_eq!(asked.get(), expect_asked, "{case}");
        }
    }

    /// Wherever the sink lets its client go, the handle an attach would cut
    /// it by goes too. Catches: a handle that points at a client the sink no
    /// longer writes to, which a later attach would cut instead of waiting.
    #[test]
    fn the_handle_goes_with_the_client_the_sink_lets_go() {
        const EXITED: Exited = Exited {
            code: Some(0),
            signal: None,
        };
        // (case, the client is gone, what lets it go)
        type LetsGo = fn(&Arc<Core>, &Arc<Session>);
        let cases: [(&str, bool, LetsGo); 4] = [
            ("the exit's write fails", true, |core, session| {
                record_exit(core, "s", session, ShellEnd::observed(EXITED));
            }),
            ("the exit ends the client", false, |core, session| {
                record_exit(core, "s", session, ShellEnd::observed(EXITED));
            }),
            ("its input stalled", false, |_, session| {
                assert!(end_stalled(7, session, 0, Duration::ZERO));
            }),
            ("a handover moves it", false, |core, session| {
                assert!(core.move_client(session, Duration::ZERO).is_some());
            }),
        ];
        for (case, gone, lets_go) in cases {
            let (core, session) = null_session();
            let (daemon_end, peer) = UnixStream::pair().unwrap();
            session.keep_client_end(7, &daemon_end);
            lock(&session.sink).client = Some((7, daemon_end));
            let _peer = (!gone).then_some(peer);
            lets_go(&core, &session);
            assert!(lock(&session.sink).client.is_none(), "{case}");
            assert!(session.client_end().is_none(), "{case}");
        }
    }

    /// What the exit handler of
    /// [`a_sessions_end_is_told_once_after_its_client_heard_it_with_no_lock_held`] saw at a
    /// call: the session, its exit, whether the registry and the sink were free, whether the
    /// sink had the exit and had let its client go, and the frame the client had by then.
    type ToldAt = (String, Exited, bool, bool, Option<Tag>);

    /// Only a seen end reaches the exit handler; a guessed one (an adopted shell nothing
    /// watches, whose output ended) still marks the listing. Fails when a guessed end tells
    /// the core, which would end the record of an agent whose shell lives on, or when a seen
    /// end is not told once, or when either end leaves the listing unmarked.
    #[test]
    fn only_a_seen_end_is_told_and_every_end_is_listed() {
        let seen = Exited {
            code: Some(0),
            signal: None,
        };
        for (case, end, told_times) in [
            ("a guessed end", ShellEnd::guessed(), 0),
            ("a seen end", ShellEnd::observed(seen), 1),
        ] {
            let (core, session) = null_session();
            let told = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = told.clone();
            let set = core.exits.answer_with(Box::new(move |_: &str, _: Exited| {
                counter.fetch_add(1, Ordering::SeqCst);
            }));
            assert!(set.is_ok(), "{case}: an empty slot takes a handler");
            record_exit(&core, "s", &session, end);
            assert_eq!(
                session.exit_listed.get(),
                Some(&end.exited),
                "{case}: the listing"
            );
            assert_eq!(told.load(Ordering::SeqCst), told_times, "{case}: told");
        }
    }

    mod real_wait {
        use super::*;

        /// A terminal failure that is not the shell going away ends the client
        /// with the reason; a bare close would read as a dead daemon.
        #[test]
        fn a_terminal_write_that_fails_ends_the_client_with_the_reason_not_a_bare_close() {
            let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
            // Before the daemon end closes: macOS refuses setsockopt after that.
            client_end
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            // Opened for reading only, so every write fails with EBADF: a
            // terminal error that is not EIO.
            let (core, session) = null_session();
            hello(&mut client_end);
            proto::write_json(&mut client_end, Tag::Open, &open_s()).unwrap();
            proto::write_frame(&mut client_end, Tag::Input, b"x").unwrap();
            let server = thread::spawn(move || serve_client(1, daemon_end, &core));
            let mut tags = Vec::new();
            let refused = loop {
                match proto::read_frame(&mut client_end).unwrap() {
                    Some((Tag::Refused, body)) => {
                        break proto::parse::<Refused>(Tag::Refused, &body).unwrap();
                    }
                    Some((tag, _)) => tags.push(tag),
                    None => panic!("a bare close after {tags:?}"),
                }
            };
            assert_eq!(tags, [Tag::Attached, Tag::Replay]);
            assert!(
                refused
                    .message
                    .contains("writing input to the terminal of pid 0"),
                "{refused:?}"
            );
            server.join().unwrap().unwrap();
            assert!(
                lock(&session.sink).client.is_none(),
                "the client still holds the session"
            );
        }

        /// The resize path's own terminal failure takes the same route as input:
        /// a reason, never a bare close.
        #[test]
        fn a_terminal_resize_that_fails_ends_the_client_with_the_reason_not_a_bare_close() {
            let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
            // Before the daemon end closes: macOS refuses setsockopt after that.
            client_end
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            // Not a terminal, so TIOCSWINSZ fails with ENOTTY: not EIO.
            let (core, session) = null_session();
            hello(&mut client_end);
            proto::write_json(&mut client_end, Tag::Open, &open_s()).unwrap();
            proto::write_json(&mut client_end, Tag::Resize, &Resize { cols: 90, rows: 30 })
                .unwrap();
            let server = thread::spawn(move || serve_client(1, daemon_end, &core));
            let mut tags = Vec::new();
            let refused = loop {
                match proto::read_frame(&mut client_end).unwrap() {
                    Some((Tag::Refused, body)) => {
                        break proto::parse::<Refused>(Tag::Refused, &body).unwrap();
                    }
                    Some((tag, _)) => tags.push(tag),
                    None => panic!("a bare close after {tags:?}"),
                }
            };
            assert_eq!(tags, [Tag::Attached, Tag::Replay]);
            assert!(
                refused.message.contains("resizing the terminal of pid 0"),
                "{refused:?}"
            );
            server.join().unwrap().unwrap();
            assert!(
                lock(&session.sink).client.is_none(),
                "the client still holds the session"
            );
        }

        /// The daemon outlives the app, so a newer app's frames reach an older
        /// daemon; each way a frame can be unreadable ends with the reason.
        #[test]
        fn a_frame_the_daemon_cannot_read_is_refused_with_the_reason_before_and_after_attaching() {
            let too_large = [Tag::Input as u8, 0xff, 0xff, 0xff, 0xff];
            let attached = [
                (vec![4, 0, 0, 0, 0], "unknown frame tag 4"),
                (frame(Tag::Open, b"{}"), "expected a Input frame, got Open"),
                (frame(Tag::Resize, b"{"), "Resize frame is not valid JSON"),
                (too_large.to_vec(), "exceeds the"),
            ];
            for (bad, why) in attached {
                let (tags, refused, session) = refused_for(Stage::Attached, &bad);
                assert_eq!(tags, [Tag::Attached, Tag::Replay], "{why}");
                assert!(
                    refused.message.contains(why) && refused.message.contains("keeps running"),
                    "{why}: {refused:?}"
                );
                assert!(
                    lock(&session.sink).client.is_none(),
                    "{why}: the client still holds the session"
                );
            }
            let request = [
                (vec![4, 0, 0, 0, 0], "unknown frame tag 4"),
                (frame(Tag::Input, b"x"), "expected a Open frame, got Input"),
                (frame(Tag::Open, b"{"), "Open frame is not valid JSON"),
                (frame(Tag::Dismiss, b"{"), "Dismiss frame is not valid JSON"),
                (too_large.to_vec(), "exceeds the"),
            ];
            for (bad, why) in request {
                let (tags, refused, _) = refused_for(Stage::Request, &bad);
                assert_eq!(tags, [], "{why}");
                assert!(refused.message.contains(why), "{why}: {refused:?}");
            }
            let greeting = [
                (vec![4, 0, 0, 0, 0], "unknown frame tag 4"),
                (frame(Tag::Open, b"{}"), "expected a Hello frame, got Open"),
                (frame(Tag::Hello, b"{"), "Hello frame is not valid JSON"),
                (too_large.to_vec(), "exceeds the"),
            ];
            for (bad, why) in greeting {
                let (tags, refused, _) = refused_for(Stage::Hello, &bad);
                assert_eq!(tags, [], "{why}");
                assert!(refused.message.contains(why), "{why}: {refused:?}");
            }
        }

        /// A client of another protocol is told the daemon's own and its pid,
        /// and nothing it sends after its `Hello` is read: a request whose shape
        /// changed between versions must never be half understood.
        #[test]
        fn a_client_of_another_protocol_gets_a_mismatch_and_nothing_else_is_read() {
            let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
            // Before the daemon end closes: macOS refuses setsockopt after that.
            client_end
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            proto::write_json(
                &mut client_end,
                Tag::Hello,
                &Hello {
                    protocol: PROTOCOL + 1,
                },
            )
            .unwrap();
            proto::write_json(&mut client_end, Tag::Open, &open_s()).unwrap();
            // A daemon that wrongly served this request waits for input once
            // attached; the end of input ends its loop instead.
            client_end.shutdown(Shutdown::Write).unwrap();
            let core = Arc::new(Core::new(second(), None));
            serve_client(1, daemon_end, &core).unwrap();
            assert!(
                lock(&core.sessions).is_empty(),
                "the request after it was read"
            );
            let (tag, body) = proto::read_frame(&mut client_end).unwrap().unwrap();
            assert_eq!(tag, Tag::Mismatch);
            let theirs: Mismatch = proto::parse(tag, &body).unwrap();
            assert_eq!(
                theirs,
                Mismatch {
                    protocol: PROTOCOL,
                    pid: std::process::id(),
                }
            );
            // Nothing follows the mismatch. Linux reports a socket closed with a
            // request still unread in it as a reset rather than an end, so there
            // the reset is itself the proof the `Open` was never read.
            let after = proto::read_frame(&mut client_end);
            #[cfg(target_os = "linux")]
            assert!(
                matches!(&after, Err(ProtoError::Io(e)) if e.kind() == io::ErrorKind::ConnectionReset),
                "{after:?}"
            );
            #[cfg(not(target_os = "linux"))]
            assert!(matches!(after, Ok(None)), "{after:?}");
        }

        #[test]
        fn a_thread_that_cannot_start_refuses_its_one_client_by_name() {
            let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
            // Before the daemon end closes: macOS refuses setsockopt after that.
            client_end
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            // What std does when the OS will not start a thread: the job is
            // dropped unrun and the error comes back.
            spawn_or_refuse(
                7,
                daemon_end,
                |job| {
                    drop(job);
                    Err(io::Error::from_raw_os_error(libc::EAGAIN))
                },
                |_| panic!("the work was not supposed to run"),
            );
            let (tag, body) = proto::read_frame(&mut client_end).unwrap().unwrap();
            assert_eq!(tag, Tag::Refused);
            let refused: Refused = proto::parse(tag, &body).unwrap();
            assert!(
                refused.message.contains("cannot start a thread"),
                "{refused:?}"
            );
        }

        #[test]
        fn another_users_connection_gets_a_refusal_and_its_request_is_never_read() {
            let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
            // Before the daemon end closes: macOS refuses setsockopt after that.
            client_end
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            // A daemon that wrongly serves this peer then waits for input; the
            // timeout turns that into a failure instead of a hang.
            daemon_end
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            proto::write_json(&mut client_end, Tag::Open, &open_s()).unwrap();
            // A daemon that wrongly served this peer clears the read timeout once
            // attached; the end of input ends its loop instead.
            client_end.shutdown(Shutdown::Write).unwrap();
            let mut core = Core::new(second(), None);
            core.uid = core.uid.wrapping_add(1);
            let core = Arc::new(core);
            serve_client(1, daemon_end, &core).unwrap();
            assert!(lock(&core.sessions).is_empty(), "a session was opened");
            let (tag, _) = proto::read_frame(&mut client_end).unwrap().unwrap();
            assert_eq!(tag, Tag::Refused);
        }

        /// A client that writes its request and closes at once still has it
        /// done, as on Linux: macOS refuses to set a timeout on a socket whose
        /// peer has closed, and that refusal must not drop the request. Only its
        /// answer has nobody to go to. Catches: a timeout's setting that returns
        /// before the request runs.
        #[test]
        fn a_request_whose_client_already_left_is_still_done() {
            fn json(value: &impl serde::Serialize) -> Vec<u8> {
                serde_json::to_vec(value).unwrap()
            }
            type Done = fn(&Core, &Session) -> bool;
            let cases: [(&str, Tag, Vec<u8>, Done); 5] = [
                (
                    "dismiss",
                    Tag::Dismiss,
                    json(&Dismiss {
                        session: "s".into(),
                        grace_ms: None,
                    }),
                    |core, _| !lock(&core.sessions).contains_key("s"),
                ),
                (
                    "rename",
                    Tag::Rename,
                    json(&Rename {
                        session: "s".into(),
                        name: Some("renamed".into()),
                        max_chars: 64,
                    }),
                    |_, s| lock(&s.about).name.as_deref() == Some("renamed"),
                ),
                (
                    "own",
                    Tag::Own,
                    json(&Own {
                        session: "s".into(),
                        owner: Some(Owner {
                            device: "phone".into(),
                            label: "Phone".into(),
                        }),
                    }),
                    |_, s| {
                        lock(&s.about)
                            .owner
                            .as_ref()
                            .is_some_and(|o| o.device == "phone")
                    },
                ),
                (
                    "reset modes",
                    Tag::ResetModes,
                    json(&ResetModes {
                        session: "s".into(),
                    }),
                    |_, s| {
                        lock(&s.sink)
                            .ring
                            .contents()
                            .ends_with(crate::modes::PROMPT_RESET)
                    },
                ),
                (
                    "open",
                    Tag::Open,
                    // A shell that ends at once, so nothing is left running.
                    json(&Open {
                        session: "t".into(),
                        argv: vec!["/bin/sh".into(), "-c".into(), "exit 0".into()],
                        ..open_s()
                    }),
                    |core, _| lock(&core.sessions).contains_key("t"),
                ),
            ];
            for (case, tag, body, done) in cases {
                let (core, session) = null_session();
                // Ended already, so a dismissal forgets it with no hang-up.
                let ended = Exited {
                    code: Some(0),
                    signal: None,
                };
                lock(&session.sink).exited = Some(ended);
                session.exit_listed.set(ended).unwrap();
                let (daemon_end, mut client_end) = UnixStream::pair().unwrap();
                hello(&mut client_end);
                client_end.write_all(&frame(tag, &body)).unwrap();
                drop(client_end);
                let served = serve_client(1, daemon_end, &core);
                assert!(
                    done(&core, &session),
                    "{case}: the request was not done: {served:?}"
                );
            }
        }

        /// A listing and the news of a session read under the registry only, so
        /// a write that holds a session's sink holds up neither, and the exit the
        /// waiter recorded still shows. Catches: a listing that waits on the sink.
        #[test]
        fn a_listing_and_its_news_wait_on_no_sink() {
            let (core, session) = null_session();
            let exited = Exited {
                code: Some(3),
                signal: None,
            };
            record_exit(&core, "s", &session, ShellEnd::observed(exited));
            let held = lock(&session.sink);
            let (tx, rx) = std::sync::mpsc::channel();
            {
                let (core, session) = (core.clone(), session.clone());
                thread::spawn(move || {
                    core.announce("s", &session);
                    // The receiver is gone only once the test has failed.
                    let _ = tx.send(listing(&core.sessions));
                });
            }
            // A hang guard: only a listing that waits on the held sink takes long.
            let listed = rx.recv_timeout(Duration::from_secs(30));
            drop(held);
            let listed = listed.expect("the listing waited on the held sink");
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!(listed[0].exited, Some(exited));
            assert_eq!(listed[0].ring_bytes, 1024);
        }

        /// A write holds the sink, as the output reader's does, while an attach
        /// waits for it. Its client is cut off only if it makes no room, no
        /// handover runs, not even one that froze the daemon while the attach
        /// waited on the client, and the attach will not be refused. Catches: an
        /// attach that waits out a stuck client's write bound, or one that cuts
        /// off a client that reads, one that is moving, or one for an attach
        /// that is refused.
        #[test]
        fn an_attach_ends_a_write_to_a_stuck_client_from_outside_the_sink() {
            use std::cell::Cell;
            // What the attach's refusal check says.
            #[derive(Clone, Copy)]
            enum Asked {
                Allowed,
                Refused,
                // A handover freezes the daemon as the attach first asks, so
                // the freeze lands while it waits on the client.
                FreezesOnFirstAsk,
            }
            // (case, the client reads, a handover runs, the refusal check, the
            // client is cut off)
            let cases = [
                ("a stuck client", false, false, Asked::Allowed, true),
                ("a client that reads", true, false, Asked::Allowed, false),
                (
                    "a stuck client while a handover runs",
                    false,
                    true,
                    Asked::Allowed,
                    false,
                ),
                (
                    "a stuck client, the attach refused as not ready",
                    false,
                    false,
                    Asked::Refused,
                    false,
                ),
                (
                    "a stuck client, a handover freezing while the attach waits",
                    false,
                    false,
                    Asked::FreezesOnFirstAsk,
                    false,
                ),
            ];
            for (case, reads, frozen, asked, cut_off) in cases {
                let (core, session) = null_session();
                core.frozen.store(frozen, Ordering::Release);
                let (daemon_end, mut peer) = UnixStream::pair().unwrap();
                // Only a cut ends the stuck write early; with no cut the write
                // bound ends it.
                let bound = if reads || cut_off {
                    Duration::from_secs(60)
                } else {
                    Duration::from_millis(500)
                };
                daemon_end.set_write_timeout(Some(bound)).unwrap();
                session.keep_client_end(7, &daemon_end);
                const SENT: usize = 1 << 20;
                // A stuck client keeps its end open and reads nothing.
                let (peer_thread, _stuck) = if reads {
                    let reading = thread::spawn(move || {
                        let mut got = vec![0; SENT];
                        peer.read_exact(&mut got)
                    });
                    (Some(reading), None)
                } else {
                    (None, Some(peer))
                };
                let (holds, held) = std::sync::mpsc::channel();
                let writer = {
                    let session = session.clone();
                    let mut out = daemon_end.try_clone().unwrap();
                    thread::spawn(move || {
                        let _sink = lock(&session.sink);
                        holds.send(()).unwrap();
                        out.write_all(&vec![0; SENT])
                    })
                };
                held.recv().unwrap();
                let asks = Cell::new(0);
                let refused = || {
                    asks.set(asks.get() + 1);
                    match asked {
                        Asked::Allowed => false,
                        Asked::Refused => true,
                        Asked::FreezesOnFirstAsk => {
                            if asks.get() == 1 {
                                core.frozen.store(true, Ordering::Release);
                            }
                            false
                        }
                    }
                };
                let start = Instant::now();
                drop(attach_sink(8, &session, &core, refused));
                let took = start.elapsed();
                let wrote = writer.join().unwrap();
                if let Some(peer_thread) = peer_thread {
                    let read = peer_thread.join().unwrap();
                    read.unwrap_or_else(|e| panic!("{case}: the reading client: {e}"));
                }
                assert!(took < Duration::from_secs(30), "{case}: waited {took:?}");
                assert_eq!(wrote.is_ok(), reads, "{case}: {wrote:?}");
                assert_eq!(session.client_end().is_none(), cut_off, "{case}");
            }
        }

        /// The exit waiter writes the exit to a client that stopped reading
        /// after it lets the registry go, and a dismissal reads the exit without
        /// the sink, so neither a listing nor a dismissal waits on that write.
        /// Catches: an exit recorded with the registry held across its write, or
        /// a dismissal that takes the sink under the registry.
        #[test]
        fn an_exit_written_to_a_stuck_client_holds_up_no_listing_and_no_dismissal() {
            let (core, session) = null_session();
            let (daemon_end, _stuck) = UnixStream::pair().unwrap();
            daemon_end.set_nonblocking(true).unwrap();
            while (&daemon_end).write(&[0; 4096]).is_ok() {}
            daemon_end.set_nonblocking(false).unwrap();
            let bound = Duration::from_secs(1);
            daemon_end.set_write_timeout(Some(bound)).unwrap();
            session.keep_client_end(7, &daemon_end);
            lock(&session.sink).client = Some((7, daemon_end));
            let exited = Exited {
                code: Some(0),
                signal: None,
            };
            let recorder = {
                let (core, session) = (core.clone(), session.clone());
                thread::spawn(move || record_exit(&core, "s", &session, ShellEnd::observed(exited)))
            };
            // Into the write, which blocks for the whole bound.
            thread::sleep(Duration::from_millis(200));
            let start = Instant::now();
            let listed = listing(&core.sessions);
            let t_list = start.elapsed();
            assert_eq!(session.exit_listed.get(), Some(&exited));
            let start = Instant::now();
            let dismissed = dismiss(&core, "s", None);
            let t_dismiss = start.elapsed();
            recorder.join().unwrap();
            for (what, took) in [("the listing", t_list), ("the dismissal", t_dismiss)] {
                assert!(took < bound / 2, "{what} waited {took:?} on the write");
            }
            assert!(listed.len() <= 1, "{listed:?}");
            assert_eq!(dismissed, Some(true));
            assert!(lock(&core.sessions).is_empty(), "the ended session stayed");
            let sink = lock(&session.sink);
            assert_eq!(sink.exited, Some(exited));
            assert!(sink.client.is_none());
            drop(sink);
            assert!(session.client_end().is_none());
        }

        /// A session's end is told to the exit handler once, after its client was sent the exit
        /// and let go, and with neither the registry nor the sink held. Fails when the handler is
        /// told twice or not at all, before the client heard the exit, or under a lock a handler
        /// that takes its time would hold up.
        #[test]
        fn a_sessions_end_is_told_once_after_its_client_heard_it_with_no_lock_held() {
            let (core, session) = null_session();
            let (daemon_end, peer) = UnixStream::pair().unwrap();
            // Only a frame not sent yet waits this long.
            peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            session.keep_client_end(7, &daemon_end);
            lock(&session.sink).client = Some((7, daemon_end));
            let told: Arc<Mutex<Vec<ToldAt>>> = Arc::default();
            {
                // Weak: the core keeps the handler, so a strong core here would never be freed.
                let (core, session, told) = (
                    Arc::downgrade(&core),
                    Arc::downgrade(&session),
                    told.clone(),
                );
                let peer = Mutex::new(peer);
                let set = core
                    .upgrade()
                    .expect("the core")
                    .exits
                    .answer_with(Box::new(move |name: &str, exited: Exited| {
                        let (core, session) = (
                            core.upgrade().expect("the core"),
                            session.upgrade().expect("the session"),
                        );
                        let registry_free = core.sessions.try_lock().is_ok();
                        let (sink_free, sink_done) = match session.sink.try_lock() {
                            Ok(sink) => {
                                (true, sink.exited == Some(exited) && sink.client.is_none())
                            }
                            Err(_) => (false, false),
                        };
                        let heard = proto::read_frame(&mut *lock(&peer))
                            .ok()
                            .flatten()
                            .map(|(tag, _)| tag);
                        lock(&told).push((
                            name.to_owned(),
                            exited,
                            registry_free && sink_free,
                            sink_done,
                            heard,
                        ));
                    }));
                assert!(set.is_ok(), "an empty slot takes a handler");
            }
            let exited = Exited {
                code: None,
                signal: Some(1),
            };
            record_exit(&core, "s", &session, ShellEnd::observed(exited));
            assert_eq!(
                *lock(&told),
                [("s".to_owned(), exited, true, true, Some(Tag::Exit))]
            );
        }

        /// The farewell to a client that was taken over waits only a moment on
        /// one that stopped reading, and reaches one that reads. Catches: a
        /// farewell that holds the new client's input for the whole write bound.
        #[test]
        fn a_taken_over_client_is_told_so_unless_it_stopped_reading() {
            for (case, stuck) in [("a client that reads", false), ("a stuck client", true)] {
                let (daemon_end, mut peer) = UnixStream::pair().unwrap();
                if stuck {
                    daemon_end.set_nonblocking(true).unwrap();
                    while (&daemon_end).write(&[0; 4096]).is_ok() {}
                    daemon_end.set_nonblocking(false).unwrap();
                }
                daemon_end
                    .set_write_timeout(Some(Duration::from_secs(60)))
                    .unwrap();
                let start = Instant::now();
                let told = tell_taken_over(7, daemon_end);
                let took = start.elapsed();
                assert!(took < Duration::from_secs(30), "{case}: waited {took:?}");
                assert_eq!(told, !stuck, "{case}");
                if !stuck {
                    let (tag, _) = proto::read_frame(&mut peer).unwrap().unwrap();
                    assert_eq!(tag, Tag::TakenOver, "{case}");
                }
            }
        }
    }
}
