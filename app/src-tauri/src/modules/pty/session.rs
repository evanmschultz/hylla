use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(any(not(unix), test))]
use portable_pty::native_pty_system;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use super::agent_detect::{AgentDetector, AgentNow, AgentNowSignal, AgentSignal};
use super::da_filter::DaFilter;
use super::fanout::{Fanout, FanoutLimits, ReplayRing};
use super::shell_init;
use super::Owner;
use crate::modules::workspace::WorkspaceEnv;

#[cfg(unix)]
use super::daemon;
use super::AGENT_EVENT;

// Flusher coalesces a short window after first-byte arrival so we send chunks,
// not single bytes. MAX_IDLE is only a safety net for missed signals.
const FLUSH_COALESCE: Duration = Duration::from_millis(4);
const FLUSH_MAX_IDLE: Duration = Duration::from_millis(50);
const READ_BUF: usize = 16 * 1024;
/// A ring of `cap` bytes replays everything written while that fits, and
/// otherwise its newest bytes up to the last one written, less at most 1 KiB
/// at the front skipped to open on a line start. At this floor that is at
/// least 15 KiB, several full screens. `REPLAY_RING_MIN` in
/// `app/src/modules/settings/replayRing.ts` must match.
pub(crate) const MIN_RELOAD_RING_BYTES: usize = 16 * 1024;
// Cap on buffered-but-not-yet-flushed bytes. On overflow we discard the
// entire pending buffer and emit an SGR-reset + notice in its place.
// Dropping a partial prefix would slice a CSI sequence in half and corrupt
// xterm's screen state. 4 MiB is ~1000 full 80x24 screens.
const MAX_PENDING: usize = 4 * 1024 * 1024;
// Hard reset (ESC c) + dim notice. Written verbatim into the stream when
// we're forced to discard backlog.
const OVERFLOW_NOTICE: &[u8] =
    b"\x1bc\x1b[2m[hylla: dropped output due to backpressure]\x1b[0m\r\n";

pub struct Session {
    // Field drop order is intentional. Rust drops fields top-to-bottom:
    //   1. `_job` — on Windows, closing the Job HANDLE fires
    //      KILL_ON_JOB_CLOSE, terminating the pwsh tree before the master
    //      pipe drops. Without this, ClosePseudoConsole in `master`'s Drop
    //      can block waiting for conhost to drain pending output, freezing
    //      the Tauri worker thread that triggered the close.
    //   2. `writer` — closes the input side of the master pipe.
    //   3. `control` — the killer, then the master last; ClosePseudoConsole
    //      on Windows. By now the child is dead (Drop killed it) and conhost
    //      has nothing left to drain.
    #[cfg(windows)]
    _job: Option<crate::modules::proc::job::ProcessJob>,
    /// PID of the shell process. 0 means unknown; callers must skip checks when 0.
    pub shell_pid: u32,
    pub writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pub(super) control: Control,
    // Set by the waiter once the child exits, so pty_open can reap a shell
    // that died before it was registered.
    pub(super) exited: Arc<AtomicBool>,
    /// Set when a person typed into this terminal, taken by the output
    /// reader: an agent that asks again after it is a new wait, not a repeat.
    pub(super) answered: Arc<AtomicBool>,
    /// `None` when no fanout bound is declared.
    pub fanout: Option<Arc<Fanout>>,
    pub(super) owner: Owner,
    /// The page this session's output goes to. Every delivery holds the lock
    /// across publish and send, so a reattach's replay and its first live
    /// chunk can neither overlap nor leave a gap.
    pub(super) sink: Arc<Mutex<Sink>>,
    /// Every resize takes this turn, so one that reads the size to choose the
    /// next can hold it across both and no other resize lands in between.
    resizing: Mutex<()>,
    /// Where this terminal's agent stands. Each signal is reported while it
    /// is held, so one read under it falls wholly before or after a signal.
    agent: Arc<Mutex<Option<AgentNow>>>,
}

/// A turn at sizing one terminal: while it is held no other resize lands, so a
/// size read through it is still the size when its own resize lands.
pub(super) struct Sizing<'a> {
    session: &'a Session,
    _turn: std::sync::MutexGuard<'a, ()>,
}

impl Sizing<'_> {
    pub(super) fn size(&self) -> Option<(u16, u16)> {
        self.session.size()
    }

    pub(super) fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.session.apply_size(cols, rows)
    }
}

/// Who holds the shell's terminal.
pub(super) enum Control {
    /// This process: the shell dies with the app. On unix every terminal the
    /// app opens goes to the daemon, so only the tests build this one there,
    /// for what every session shares.
    #[cfg_attr(all(unix, not(test)), allow(dead_code))]
    Local {
        killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
        master: Mutex<Box<dyn MasterPty + Send>>,
    },
    /// The session daemon: the shell outlives the app, which holds only a
    /// connection to it.
    #[cfg(unix)]
    Daemon {
        conn: Arc<Mutex<hylla_sessions::client::Writer>>,
        /// The daemon does not report later resizes, so the last one sent
        /// is the size.
        size: Mutex<(u16, u16)>,
        /// Set before this process disconnects on purpose, so the reader
        /// takes the close for what it is and not for a lost daemon.
        let_go: Arc<AtomicBool>,
        link: &'static daemon::Link,
        name: String,
    },
    /// A shell that had already ended when this app found it: only its
    /// replay and exit code are left, and the daemon keeps it listed until
    /// the user closes it.
    #[cfg(unix)]
    Ended {
        size: (u16, u16),
        link: &'static daemon::Link,
        name: String,
    },
}

/// Why a desktop shell is gone while its session is kept for a page to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Gone {
    /// The shell exited with this code.
    Exit(i32),
    /// This terminal lost its shell without an exit, in plain words for the
    /// page to show: no exit code exists, and a made-up one would read as
    /// the shell's own.
    Lost(String),
}

/// Plain words for a desktop terminal whose daemon connection ended without
/// the shell's exit. A bare close reads the same whether the daemon died or
/// dropped this one client, so the daemon is asked whether it still runs
/// the shell.
#[cfg(unix)]
fn lost_words(e: &hylla_sessions::ClientError, link: &daemon::Link, name: &str) -> String {
    if link.running(name) {
        format!(
            "This terminal lost its connection to its shell ({}). The shell is still running, \
             and comes back as its own tab when Hylla next starts.",
            e.to_string().replace(|c: char| c.is_control(), " ")
        )
    } else {
        "The terminal service stopped, so this shell has ended.".to_owned()
    }
}

impl Session {
    /// Ends the shell, wherever it runs. For a daemon session this is the
    /// user closing it: an ended one is forgotten in the daemon too.
    pub(super) fn kill(&self) -> Result<(), String> {
        match &self.control {
            Control::Local { killer, .. } => lock(killer).kill().map_err(|e| e.to_string()),
            // By name, not over this session's own connection, which the
            // daemon may already have ended (a takeover, a stalled input)
            // without a write to it failing. A connection still attached
            // hears the exit.
            #[cfg(unix)]
            Control::Daemon { link, name, .. } | Control::Ended { link, name, .. } => {
                link.dismiss(name)
            }
        }
    }

    /// The daemon session this terminal is held under, and the link to it:
    /// a phone's terminal has a name of its own. `None` for a shell this
    /// process holds itself.
    #[cfg(unix)]
    pub(super) fn held(&self) -> Option<(&'static daemon::Link, &str)> {
        match &self.control {
            Control::Local { .. } => None,
            Control::Daemon { link, name, .. } | Control::Ended { link, name, .. } => {
                Some((link, name))
            }
        }
    }

    /// Whether the shell keeps running once this process lets go of it.
    pub(super) fn outlives_app(&self) -> bool {
        match &self.control {
            Control::Local { .. } => false,
            #[cfg(unix)]
            Control::Daemon { .. } | Control::Ended { .. } => true,
        }
    }

    /// Ends this process's hold on the session. A local shell dies; a daemon
    /// session keeps running for the next launch to find.
    pub(super) fn release(&self) {
        match &self.control {
            Control::Local { killer, .. } => {
                // The child may already have exited; nothing is left to end.
                let _ = lock(killer).kill();
            }
            #[cfg(unix)]
            Control::Daemon { conn, let_go, .. } => {
                let_go.store(true, Ordering::Release);
                if let Err(e) = lock(conn).disconnect() {
                    log::debug!("pty release: disconnecting pid {}: {e}", self.shell_pid);
                }
            }
            #[cfg(unix)]
            Control::Ended { .. } => {}
        }
    }

    pub(super) fn size(&self) -> Option<(u16, u16)> {
        match &self.control {
            Control::Local { master, .. } => {
                let size = master.lock().ok()?.get_size().ok()?;
                Some((size.cols, size.rows))
            }
            #[cfg(unix)]
            Control::Daemon { size, .. } => Some(*lock(size)),
            #[cfg(unix)]
            Control::Ended { size, .. } => Some(*size),
        }
    }

    /// Hands `tell` where terminal `id`'s agent stands. No signal is reported
    /// meanwhile, so a listener added before this call misses none after it.
    pub(super) fn tell_agent(&self, id: u32, tell: impl FnOnce(AgentNowSignal)) {
        let now = lock(&self.agent);
        tell(AgentNowSignal::of(id, now.as_ref()));
    }

    /// The only way to resize: wait for the turn, then size through it.
    pub(super) fn sizing(&self) -> Sizing<'_> {
        Sizing {
            session: self,
            _turn: lock(&self.resizing),
        }
    }

    fn apply_size(&self, cols: u16, rows: u16) -> Result<(), String> {
        match &self.control {
            Control::Local { master, .. } => lock(master)
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| e.to_string()),
            #[cfg(unix)]
            Control::Daemon { conn, size, .. } => {
                lock(conn).resize(cols, rows).map_err(|e| e.to_string())?;
                *lock(size) = (cols, rows);
                Ok(())
            }
            #[cfg(unix)]
            Control::Ended { .. } => Err("the shell has ended".into()),
        }
    }

    /// The process group that owns the terminal's foreground, when known.
    #[cfg(unix)]
    pub(super) fn foreground_group(&self) -> Option<i32> {
        match &self.control {
            Control::Local { master, .. } => lock(master).process_group_leader(),
            Control::Daemon { .. } => foreground_group_of(self.shell_pid),
            Control::Ended { .. } => None,
        }
    }
}

/// The terminal foreground group of `pid`'s controlling terminal, as `ps`
/// reports it: the daemon holds the terminal, so this process cannot ask it.
#[cfg(unix)]
fn foreground_group_of(pid: u32) -> Option<i32> {
    let out = std::process::Command::new("ps")
        .args(["-o", "tpgid=", "-p", &pid.to_string()])
        .output()
        .map_err(|e| log::debug!("ps for pid {pid}: {e}"))
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Input for a daemon session: each write is one input frame.
#[cfg(unix)]
struct DaemonInput(Arc<Mutex<hylla_sessions::client::Writer>>);

#[cfg(unix)]
impl Write for DaemonInput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        lock(&self.0).send(buf).map_err(io::Error::other)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Input for a shell that has ended: every write fails as a closed pipe does.
#[cfg(unix)]
struct EndedInput;

#[cfg(unix)]
impl Write for EndedInput {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A page's two channels, plus what a reloaded page gets back. The channels
/// are `None` while no page holds the session: a reloaded page's channel ids
/// mean nothing to its successor, and a send into them queues payload for a
/// fetch nobody will make.
#[derive(Default)]
pub(crate) struct Sink {
    pub data: Option<Channel<Response>>,
    pub exit: Option<Channel<i32>>,
    /// The terminal's own replay, apart from the phone link's fanout, so a
    /// reload restores the screen whether or not a phone was ever paired.
    pub reload: Option<ReplayRing>,
    /// Why a desktop shell is gone, when no page heard it go. The session
    /// stays until the user closes it, so a shell never vanishes without a
    /// word.
    pub ended: Option<Gone>,
}

impl Sink {
    pub(super) fn bind(&mut self, data: Channel<Response>, exit: Channel<i32>) {
        self.data = Some(data);
        self.exit = Some(exit);
    }

    /// Keeps the replay: it is what the next page gets back.
    pub(super) fn detach(&mut self) {
        self.data = None;
        self.exit = None;
    }

    /// A refused send detaches the page instead of stopping the flusher: the
    /// session keeps running, and the ring keeps its output for a reattach.
    fn send(&mut self, chunk: Vec<u8>) {
        if let Some(reload) = &mut self.reload {
            reload.push(&chunk);
        }
        let Some(data) = &self.data else { return };
        if let Err(e) = data.send(Response::new(chunk)) {
            log::debug!("pty sink detached, channel refused: {e}");
            self.data = None;
        }
    }
}

pub(super) fn lock_sink(sink: &Mutex<Sink>) -> std::sync::MutexGuard<'_, Sink> {
    sink.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Drop for Session {
    fn drop(&mut self) {
        // If the session Arc is dropped without an explicit pty_close (e.g.
        // frontend disconnected, window crashed, dev HMR), the reader/flusher
        // threads would otherwise stay alive forever holding the child. A
        // local child is killed so the reader hits EOF; a daemon session is
        // only disconnected, since outliving this process is its purpose.
        self.release();
    }
}
// Serializes ConPTY create and close: overlapping pseudoconsole lifecycle
// calls corrupt the new console so its shell never pumps output (issue #356).
#[cfg(windows)]
static CONPTY_LIFECYCLE_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn drop_session(session: Arc<Session>) {
    #[cfg(windows)]
    let _guard = CONPTY_LIFECYCLE_LOCK.lock().unwrap();
    drop(session);
}

#[cfg(any(not(unix), test))]
struct ChildKillGuard {
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
}

#[cfg(any(not(unix), test))]
impl ChildKillGuard {
    fn new(killer: Box<dyn ChildKiller + Send + Sync>) -> Self {
        Self {
            killer: Some(killer),
        }
    }

    fn disarm(&mut self) {
        self.killer = None;
    }
}

#[cfg(any(not(unix), test))]
impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        if let Some(mut k) = self.killer.take() {
            let _ = k.kill();
        }
    }
}

fn declared_fanout(cascade: &hylla_config::Cascade) -> Result<Option<Arc<Fanout>>, String> {
    let limits = FanoutLimits::declared(cascade).map_err(|e| e.to_string())?;
    Ok(limits.map(|l| Arc::new(Fanout::new(l))))
}

/// Where a session's threads report back to the app; the spawn path needs no
/// `AppHandle` of its own, so it runs unchanged without a Tauri app.
pub(super) struct SessionHost {
    pub on_agent: Box<dyn Fn(AgentSignal) + Send>,
    /// Runs once the child has exited and its last output is delivered.
    pub on_reaped: Box<dyn FnOnce() + Send>,
    /// Runs with plain words when a desktop shell whose page is bound was
    /// lost without an exit: the page keeps the pane and says so, where an
    /// exit would close it.
    pub on_lost: Box<dyn FnOnce(String) + Send>,
}

/// What the page hears when its shell was lost without an exit.
pub(crate) const LOST_EVENT: &str = "hylla:pty-lost";

/// [`LOST_EVENT`]'s payload.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct LostShell {
    pub id: u32,
    pub message: String,
}

type Pending = (Mutex<Vec<u8>>, Condvar);

// Fanout first: a viewer attaching later must find every chunk the desktop
// was handed, in the order it was handed.
fn deliver(fanout: Option<&Fanout>, chunk: Vec<u8>, sink: impl FnOnce(Vec<u8>) -> bool) -> bool {
    if let Some(fanout) = fanout {
        fanout.publish(&chunk);
    }
    sink(chunk)
}

/// The prompt reset for a shell this process holds itself, delivered as its
/// output is: the page, the phone's fanout and the reload ring read it in
/// order. A daemon's shell is reset in the daemon instead, where its ring is.
#[cfg(any(not(unix), test))]
pub(super) fn reset_local(session: &Session) {
    let mut sink = lock_sink(&session.sink);
    deliver(
        session.fanout.as_deref(),
        hylla_sessions::modes::PROMPT_RESET.to_vec(),
        |chunk| {
            sink.send(chunk);
            true
        },
    );
}

/// Returns once `done` is set with nothing pending, or when `emit` refuses.
fn run_flusher(pending: &Pending, done: &AtomicBool, mut emit: impl FnMut(Vec<u8>) -> bool) {
    let (lock, cv) = pending;
    loop {
        {
            let mut g = lock.lock().unwrap();
            while g.is_empty() {
                if done.load(Ordering::Acquire) {
                    return;
                }
                let (next, _) = cv.wait_timeout(g, FLUSH_MAX_IDLE).unwrap();
                g = next;
            }
        }
        // Coalesce a short window so a burst flushes as one chunk.
        thread::sleep(FLUSH_COALESCE);
        let chunk = std::mem::take(&mut *lock.lock().unwrap());
        if chunk.is_empty() {
            continue;
        }
        if !emit(chunk) {
            return;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn<R: Runtime>(
    id: u32,
    app: AppHandle<R>,
    owner: Owner,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
    reload_ring_bytes: Option<usize>,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<(Arc<Session>, PtySize), String> {
    let cascade = fanout_cascade(&app)?;
    let cmd = terminal_command(id, cwd, workspace, blocks, shell)?;
    let host = app_host(app, id, owner);
    let size = PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    };
    #[cfg(unix)]
    {
        let link = daemon::link()?;
        let session = spawn_daemon(
            link,
            id,
            &cascade,
            &cmd,
            owner,
            size,
            host,
            reload_ring_bytes,
            on_data,
            on_exit,
        )?;
        Ok((session, size))
    }
    #[cfg(not(unix))]
    spawn_command(
        id,
        &cascade,
        cmd,
        owner,
        size,
        host,
        reload_ring_bytes,
        on_data,
        on_exit,
    )
}

/// The shell terminal `id` runs, named in its environment: an agent there,
/// and the `hylla serve` it starts, inherit the name, so a question raised
/// from this terminal names it.
fn terminal_command(
    id: u32,
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
) -> Result<CommandBuilder, String> {
    let mut cmd = shell_init::build_command(cwd, workspace, blocks, shell)?;
    cmd.env(
        hylla_config::TERMINAL_IDENTITY_VAR,
        super::ids::identity(id)?,
    );
    Ok(cmd)
}

/// The name terminal `id`'s shell is started with, read off the real command,
/// so a test elsewhere can ask a question exactly as that shell's `hylla serve`
/// would name it.
#[cfg(test)]
pub(crate) fn exported_terminal_name(id: u32) -> Result<String, String> {
    let cmd = terminal_command(id, None, WorkspaceEnv::from_option(None), false, None)?;
    cmd.get_env(hylla_config::TERMINAL_IDENTITY_VAR)
        .and_then(|v| v.to_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("terminal {id}'s shell carries no name"))
}

/// Per spawn, so a phone-link edit reaches the next terminal opened.
fn fanout_cascade<R: Runtime>(app: &AppHandle<R>) -> Result<hylla_config::Cascade, String> {
    Ok(app
        .try_state::<crate::phone_link::FanoutBounds>()
        .ok_or("phone link settings are not loaded")?
        .cascade())
}

/// An agent signal as the app's event carries it: with whose terminal it is,
/// which the phone link reads to choose who hears it.
#[derive(Clone, serde::Serialize)]
struct Emitted {
    #[serde(flatten)]
    signal: AgentSignal,
    opener: Option<[u8; 32]>,
}

fn app_host<R: Runtime>(app: AppHandle<R>, id: u32, owner: Owner) -> SessionHost {
    let app_agent = app.clone();
    let app_lost = app.clone();
    SessionHost {
        // Emit fails only once the app is shutting down; nothing listens then.
        on_agent: Box::new(move |signal| {
            let emitted = Emitted {
                signal,
                opener: owner.opener(),
            };
            let _ = app_agent.emit(AGENT_EVENT, emitted);
        }),
        on_lost: Box::new(move |message| {
            if let Err(e) = app_lost.emit(LOST_EVENT, LostShell { id, message }) {
                log::warn!("pty id={id}: telling the page its terminal service stopped: {e}");
            }
        }),
        on_reaped: Box::new(move || {
            if let Some(state) = app.try_state::<super::PtyState>() {
                if let Some(s) = state.take(id) {
                    drop_session(s);
                }
            }
        }),
    }
}

/// The reload ring a terminal keeps. A phone's own terminal comes back to the
/// phone through it when the link returns, so it keeps at least the declared
/// replay; the desktop page's ring is the page's own preference.
fn reload_ring_for(
    owner: Owner,
    reload_ring_bytes: Option<usize>,
    fanout: Option<&Fanout>,
) -> Option<usize> {
    match (owner, fanout) {
        (Owner::Remote(_), Some(fanout)) => {
            Some(reload_ring_bytes.map_or(fanout.ring_bytes(), |r| r.max(fanout.ring_bytes())))
        }
        _ => reload_ring_bytes,
    }
}

/// What the daemon keeps of a terminal: as much as any ring it seeds after a
/// relaunch, so the phone's replay is never cut by a smaller ring behind it.
/// Without a declared ring it still keeps the least any terminal may.
#[cfg(unix)]
fn daemon_ring_for(reload_ring_bytes: Option<usize>, fanout: Option<&Fanout>) -> usize {
    let reload = reload_ring_bytes.unwrap_or(MIN_RELOAD_RING_BYTES);
    fanout.map_or(reload, |fanout| reload.max(fanout.ring_bytes()))
}

fn ring_floor(reload_ring_bytes: Option<usize>) -> Result<(), String> {
    match reload_ring_bytes.filter(|&n| n < MIN_RELOAD_RING_BYTES) {
        Some(n) => Err(format!(
            "{} = {n} is too small; it must be at least {MIN_RELOAD_RING_BYTES}",
            super::RELOAD_RING_KEY
        )),
        None => Ok(()),
    }
}

/// Starts the shell in the session daemon, so it outlives this app.
#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_daemon(
    link: &'static daemon::Link,
    id: u32,
    cascade: &hylla_config::Cascade,
    cmd: &CommandBuilder,
    owner: Owner,
    size: PtySize,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<Arc<Session>, String> {
    // Before the shell exists, so a malformed declaration starts nothing.
    let fanout = declared_fanout(cascade)?;
    ring_floor(reload_ring_bytes)?;
    let reload_ring_bytes = reload_ring_for(owner, reload_ring_bytes, fanout.as_deref());
    let name = daemon::session_name(owner, id);
    let ring = daemon_ring_for(reload_ring_bytes, fanout.as_deref());
    let open = daemon::open_request(name.clone(), cmd, size.cols, size.rows, ring)?;
    let client = link.open(&open)?;
    if !client.attached().created {
        // Attaching already took it over; saying so is all that is left.
        return Err(format!(
            "terminal sessions: {name} was already running in the daemon; ids must never repeat"
        ));
    }
    start_daemon_session(
        link,
        name,
        id,
        client,
        owner,
        fanout,
        host,
        reload_ring_bytes,
        Some((on_data, on_exit)),
    )
}

/// A daemon session a previous launch of this app left running, as the next
/// launch takes it back: a desktop terminal, wherever it was opened
/// (DL-653 item 1).
#[cfg(unix)]
pub(super) struct Adoptee {
    pub id: u32,
    /// Its name in the daemon, kept as found.
    pub name: String,
    pub client: hylla_sessions::Client,
    pub ring_bytes: usize,
}

/// Takes over a session a previous launch of this app left in the daemon,
/// with nobody bound yet: a desktop page that restores it reattaches, and a
/// phone reaches it by attaching, as it does any desktop terminal.
#[cfg(unix)]
pub(super) fn adopt<R: Runtime>(
    app: &AppHandle<R>,
    link: &'static daemon::Link,
    found: Adoptee,
) -> Result<Arc<Session>, String> {
    let fanout = declared_fanout(&fanout_cascade(app)?)?;
    let host = app_host(app.clone(), found.id, Owner::Desktop);
    adopt_with(link, found, fanout, host)
}

#[cfg(unix)]
pub(super) fn adopt_with(
    link: &'static daemon::Link,
    found: Adoptee,
    fanout: Option<Arc<Fanout>>,
    host: SessionHost,
) -> Result<Arc<Session>, String> {
    let Adoptee {
        id,
        name,
        client,
        ring_bytes,
    } = found;
    start_daemon_session(
        link,
        name,
        id,
        client,
        Owner::Desktop,
        fanout,
        host,
        Some(ring_bytes),
        None,
    )
}

/// A session whose shell ended while no app held it: its replay and exit
/// code, kept until the user closes it.
#[cfg(unix)]
pub(super) fn ended(
    link: &'static daemon::Link,
    name: String,
    client: hylla_sessions::Client,
    code: i32,
    ring_bytes: usize,
) -> Arc<Session> {
    let attached = client.attached();
    let mut reload = ReplayRing::new(ring_bytes);
    reload.seed(client.replay(), attached.truncated);
    Arc::new(Session {
        shell_pid: attached.pid,
        writer: Arc::new(Mutex::new(Box::new(EndedInput))),
        control: Control::Ended {
            size: (attached.cols, attached.rows),
            link,
            name,
        },
        exited: Arc::new(AtomicBool::new(true)),
        answered: Arc::new(AtomicBool::new(false)),
        fanout: None,
        owner: Owner::Desktop,
        sink: Arc::new(Mutex::new(Sink {
            reload: Some(reload),
            ended: Some(Gone::Exit(code)),
            ..Sink::default()
        })),
        resizing: Mutex::default(),
        agent: Arc::default(),
    })
}

/// A daemon exit as the page's exit code: a shell a signal ended reports
/// 128 plus the signal, as shells do.
#[cfg(unix)]
pub(super) fn exit_code(exit: hylla_sessions::Exited) -> i32 {
    exit.code
        .or(exit.signal.map(|signal| 128 + signal))
        .unwrap_or(-1)
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn start_daemon_session(
    link: &'static daemon::Link,
    name: String,
    id: u32,
    client: hylla_sessions::Client,
    owner: Owner,
    fanout: Option<Arc<Fanout>>,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    page: Option<(Channel<Response>, Channel<i32>)>,
) -> Result<Arc<Session>, String> {
    let hylla_sessions::Parts {
        attached,
        replay,
        reader,
        writer,
    } = client.into_parts().map_err(|e| e.to_string())?;
    let mut reload = reload_ring_bytes.map(ReplayRing::new);
    if let Some(ring) = &mut reload {
        ring.seed(&replay, attached.truncated);
    }
    if let Some(fanout) = &fanout {
        fanout.seed(&replay, attached.truncated);
    }
    let (data, exit) = match page {
        Some((data, exit)) => (Some(data), Some(exit)),
        None => (None, None),
    };
    let conn = Arc::new(Mutex::new(writer));
    let input: Arc<Mutex<Box<dyn Write + Send>>> =
        Arc::new(Mutex::new(Box::new(DaemonInput(conn.clone()))));
    let let_go = Arc::new(AtomicBool::new(false));
    let forget_name = name.clone();
    let feed_name = name.clone();
    // Once the page heard the exit, or once a phone's shell exited, which its
    // phone hears at once: the daemon keeps every other ended session for
    // the user.
    let forget: Forget = Box::new(move || {
        if let Err(e) = link.dismiss(&forget_name) {
            log::warn!("pty: {forget_name} ended but the daemon still lists it: {e}");
        }
    });
    let session = Arc::new(Session {
        shell_pid: attached.pid,
        writer: input,
        control: Control::Daemon {
            conn,
            size: Mutex::new((attached.cols, attached.rows)),
            let_go: let_go.clone(),
            link,
            name,
        },
        exited: Arc::new(AtomicBool::new(false)),
        answered: Arc::new(AtomicBool::new(false)),
        fanout,
        owner,
        sink: Arc::new(Mutex::new(Sink {
            data,
            exit,
            reload,
            ended: None,
        })),
        resizing: Mutex::default(),
        agent: Arc::default(),
    });
    start_threads(
        id,
        &session,
        host,
        Feed::Daemon {
            reader,
            let_go,
            link,
            name: feed_name,
        },
        Exit::Daemon(forget),
    );
    Ok(session)
}

/// Where a session's output comes from.
enum Feed {
    /// This process's own PTY; on unix, the tests' only.
    #[cfg_attr(all(unix, not(test)), allow(dead_code))]
    Local(Box<dyn Read + Send>),
    /// The daemon's connection; the shell's exit arrives on it.
    #[cfg(unix)]
    Daemon {
        reader: hylla_sessions::client::Reader,
        /// The session's `let_go`.
        let_go: Arc<AtomicBool>,
        link: &'static daemon::Link,
        name: String,
    },
}

/// What ends a session in the daemon once nobody needs it kept.
type Forget = Box<dyn FnOnce() + Send>;

/// How a session's feed ended.
enum Ended {
    /// The shell exited with this code.
    Exit(i32),
    /// The feed closed with no code of its own, so it carries the one the
    /// page is told: a local PTY's EOF, whose real code the child wait gives.
    Closed(i32),
    /// A phone's daemon connection lost without the exit, with the code the
    /// phone is told. The shell may still run in the daemon, so it is never
    /// ended for this: the next launch takes it back.
    #[cfg_attr(not(unix), allow(dead_code))]
    Dropped(i32),
    /// This process let go of a daemon session on purpose; the shell runs
    /// on, so nobody is told of an exit.
    LetGo,
    /// A desktop shell's daemon connection ended without its exit, in plain
    /// words for its page.
    Lost(String),
}

/// Where a session's exit comes from, and what follows it.
enum Exit {
    /// This process's own shell, waited on here.
    #[cfg_attr(all(unix, not(test)), allow(dead_code))]
    Child(Box<dyn portable_pty::Child + Send + Sync>),
    /// The daemon's: the exit arrives on the feed, and the session is ended
    /// in the daemon too once nobody needs it kept.
    #[cfg(unix)]
    Daemon(Forget),
}

/// Notice written into a phone's terminal whose daemon connection ended
/// without the shell's exit: the reader must know why this terminal stopped.
#[cfg(unix)]
fn lost_notice(e: &hylla_sessions::ClientError) -> Vec<u8> {
    let why = e.to_string().replace(|c: char| c.is_control(), " ");
    format!("\r\n\x1b[31m[hylla] this terminal lost its session: {why}\x1b[0m\r\n").into_bytes()
}

/// A shell on this process's own PTY: Windows' path, since the daemon serves
/// a unix socket, and the tests' on unix.
#[cfg(any(not(unix), test))]
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_command(
    id: u32,
    cascade: &hylla_config::Cascade,
    cmd: CommandBuilder,
    owner: Owner,
    size: PtySize,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<(Arc<Session>, PtySize), String> {
    // Before the child exists, so a malformed declaration spawns nothing.
    let fanout = declared_fanout(cascade)?;
    ring_floor(reload_ring_bytes)?;
    let reload_ring_bytes = reload_ring_for(owner, reload_ring_bytes, fanout.as_deref());

    #[cfg(windows)]
    let _spawn_guard = CONPTY_LIFECYCLE_LOCK.lock().unwrap();

    let pty_system = native_pty_system();
    let pair = pty_system.openpty(size).map_err(|e| e.to_string())?;

    let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    drop(pair.slave);

    // Kill the child if any of the pipe setup below fails so the spawned shell
    // can't outlive an aborted pty_open.
    let mut guard = ChildKillGuard::new(child.clone_killer());
    let killer = child.clone_killer();
    let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(
        pair.master.take_writer().map_err(|e| e.to_string())?,
    ));
    guard.disarm();

    let shell_pid = child.process_id().unwrap_or(0);

    #[cfg(windows)]
    let job = match child.process_id() {
        Some(pid) => match crate::modules::proc::job::ProcessJob::create_for(pid) {
            Ok(j) => Some(j),
            Err(e) => {
                log::warn!("pty job-object setup failed for pid={pid}: {e}");
                None
            }
        },
        None => None,
    };

    let session = Arc::new(Session {
        #[cfg(windows)]
        _job: job,
        shell_pid,
        writer,
        control: Control::Local {
            killer: Mutex::new(killer),
            master: Mutex::new(pair.master),
        },
        exited: Arc::new(AtomicBool::new(false)),
        answered: Arc::new(AtomicBool::new(false)),
        fanout,
        owner,
        sink: Arc::new(Mutex::new(Sink {
            data: Some(on_data),
            exit: Some(on_exit),
            reload: reload_ring_bytes.map(ReplayRing::new),
            ended: None,
        })),
        resizing: Mutex::default(),
        agent: Arc::default(),
    });
    start_threads(id, &session, host, Feed::Local(reader), Exit::Child(child));
    Ok((session, size))
}

/// The reader, flusher and exit waiter every session runs, whoever holds
/// its terminal.
fn start_threads(id: u32, session: &Arc<Session>, host: SessionHost, mut feed: Feed, exit: Exit) {
    let sink = session.sink.clone();
    let exited = session.exited.clone();
    let answered = session.answered.clone();
    let fanout = session.fanout.clone();
    let writer = session.writer.clone();
    let owner = session.owner;

    let pending: Arc<Pending> =
        Arc::new((Mutex::new(Vec::with_capacity(READ_BUF)), Condvar::new()));
    let done = Arc::new(AtomicBool::new(false));
    let spawn_at = Instant::now();

    let first_byte = Arc::new(AtomicBool::new(false));

    let pending_r = pending.clone();
    let writer_for_da = writer;
    let SessionHost {
        on_agent: report,
        on_reaped,
        on_lost,
    } = host;
    let agent_now = session.agent.clone();
    let on_agent = move |signal: AgentSignal| {
        let mut now = lock(&agent_now);
        *now = AgentNow::after(now.take(), &signal);
        report(signal);
    };
    let first_byte_r = first_byte;
    let reader_thread = thread::Builder::new()
        .name("hylla-pty-reader".into())
        .spawn(move || -> Ended {
            let mut filtered: Vec<u8> = Vec::with_capacity(READ_BUF);
            let mut da_filter = DaFilter::new();
            let mut agent_detect = AgentDetector::new();
            let mut dropped_bytes: u64 = 0;
            let mut take = |bytes: &[u8]| {
                if !first_byte_r.load(Ordering::Relaxed) {
                    first_byte_r.store(true, Ordering::Release);
                    log::debug!("pty first byte after {}ms", spawn_at.elapsed().as_millis());
                }
                // Taken after the read returns: an answer that caused this
                // output was written before it, so it is seen.
                if answered.swap(false, Ordering::AcqRel) {
                    agent_detect.person_answered();
                }
                agent_detect.process(bytes, |t| on_agent(t.into_signal(id)));
                filtered.clear();
                da_filter.process(bytes, &mut filtered, |reply| {
                    if let Ok(mut w) = writer_for_da.lock() {
                        let _ = w.write_all(reply);
                    }
                });
                if filtered.is_empty() {
                    return;
                }
                let (lock, cv) = &*pending_r;
                let mut g = lock.lock().unwrap();
                if g.len() + filtered.len() > MAX_PENDING {
                    dropped_bytes += g.len() as u64;
                    g.clear();
                    g.extend_from_slice(OVERFLOW_NOTICE);
                }
                g.extend_from_slice(&filtered);
                cv.notify_one();
            };
            let ended = match &mut feed {
                Feed::Local(reader) => {
                    let mut buf = [0u8; READ_BUF];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break Ended::Closed(-1),
                            Ok(n) => take(&buf[..n]),
                            Err(e) => {
                                log::debug!("pty reader ended: {e}");
                                break Ended::Closed(-1);
                            }
                        }
                    }
                }
                #[cfg(unix)]
                Feed::Daemon {
                    reader,
                    let_go,
                    link,
                    name,
                } => loop {
                    match reader.next_event() {
                        Ok(hylla_sessions::Event::Output(bytes)) => take(&bytes),
                        Ok(hylla_sessions::Event::Exit(exit)) => {
                            break Ended::Exit(exit_code(exit));
                        }
                        Err(e) if let_go.load(Ordering::Acquire) => {
                            log::debug!("pty id={id}: let go of its session: {e}");
                            break Ended::LetGo;
                        }
                        // The page says so in its own words and keeps the pane.
                        Err(e) if owner == Owner::Desktop => {
                            log::warn!("pty id={id}: the session connection ended: {e}");
                            break Ended::Lost(lost_words(&e, link, name));
                        }
                        Err(e) => {
                            log::warn!("pty id={id}: the session connection ended: {e}");
                            // Straight to the phone, past the terminal-reply
                            // filter: this text is ours, not the shell's.
                            let (lock, cv) = &*pending_r;
                            lock.lock().unwrap().extend_from_slice(&lost_notice(&e));
                            cv.notify_one();
                            break Ended::Dropped(-1);
                        }
                    }
                },
            };
            agent_detect.finish(|t| on_agent(t.into_signal(id)));
            pending_r.1.notify_one();
            if dropped_bytes > 0 {
                log::warn!("pty backpressure: dropped {dropped_bytes} bytes (cap {MAX_PENDING})");
            }
            ended
        })
        .expect("spawn pty reader thread");

    let sink_f = sink.clone();
    let pending_f = pending.clone();
    let done_f = done.clone();
    let fanout_f = fanout.clone();
    thread::Builder::new()
        .name("hylla-pty-flusher".into())
        .spawn(move || {
            run_flusher(&pending_f, &done_f, |chunk| {
                let mut sink = lock_sink(&sink_f);
                deliver(fanout_f.as_deref(), chunk, |chunk| {
                    sink.send(chunk);
                    true
                })
            });
        })
        .expect("spawn pty flusher thread");

    let sink_e = sink;
    let pending_e = pending;
    let done_e = done;
    let fanout_e = fanout;
    let exited_w = exited;
    thread::Builder::new()
        .name("hylla-pty-waiter".into())
        .spawn(move || {
            let (ended, forget) = match exit {
                Exit::Child(mut child) => {
                    let code = match child.wait() {
                        Ok(status) => status.exit_code() as i32,
                        Err(e) => {
                            log::warn!("pty child wait failed: {e}");
                            -1
                        }
                    };
                    exited_w.store(true, Ordering::Release);
                    // Wait for the reader to hit EOF before taking a final snapshot of
                    // `pending`, so the last line of output never races the Exit event.
                    #[cfg(windows)]
                    {
                        let deadline = Instant::now() + Duration::from_millis(50);
                        while Instant::now() < deadline && !reader_thread.is_finished() {
                            thread::sleep(Duration::from_millis(5));
                        }
                    }
                    #[cfg(not(windows))]
                    if let Err(e) = reader_thread.join() {
                        log::error!("pty reader thread panicked: {e:?}");
                    }
                    (Ended::Exit(code), None)
                }
                // The feed carries the exit, after the last output.
                #[cfg(unix)]
                Exit::Daemon(forget) => {
                    let ended = reader_thread.join().unwrap_or_else(|e| {
                        log::error!("pty reader thread panicked: {e:?}");
                        Ended::Closed(-1)
                    });
                    exited_w.store(true, Ordering::Release);
                    (ended, Some(forget))
                }
            };
            // A session let go of, or whose phone connection dropped, may
            // still run: it is the next launch's, never forgotten.
            let keep = matches!(ended, Ended::LetGo | Ended::Dropped(_));
            let (lock, cv) = &*pending_e;
            let (reaped, lost) = {
                let mut sink = lock_sink(&sink_e);
                let tail = std::mem::take(&mut *lock.lock().unwrap());
                if !tail.is_empty() {
                    deliver(fanout_e.as_deref(), tail, |tail| {
                        sink.send(tail);
                        true
                    });
                }
                done_e.store(true, Ordering::Release);
                cv.notify_all();
                match ended {
                    // Let go of, the shell runs on in the daemon: no exit to tell.
                    Ended::LetGo => (true, None),
                    // Kept, with the words, until the user closes the pane: the
                    // page never hears an exit, which would close it.
                    Ended::Lost(words) => {
                        let bound = sink.exit.is_some();
                        sink.ended = Some(Gone::Lost(words.clone()));
                        (false, bound.then_some(words))
                    }
                    Ended::Dropped(code) => {
                        if let Some(Err(e)) = sink.exit.as_ref().map(|exit| exit.send(code)) {
                            log::debug!("pty exit send failed (channel closed): {e}");
                        }
                        (true, None)
                    }
                    Ended::Exit(code) | Ended::Closed(code) => {
                        if let Some(Err(e)) = sink.exit.as_ref().map(|exit| exit.send(code)) {
                            log::debug!("pty exit send failed (channel closed): {e}");
                        }
                        // A desktop shell stays, ended, until the user closes
                        // its pane: a page that heard the exit may keep the
                        // pane for a tab in the background, and one that did
                        // not hear it tells the next page. A phone's has
                        // nobody coming.
                        if owner == Owner::Desktop {
                            sink.ended = Some(Gone::Exit(code));
                            (false, None)
                        } else {
                            (true, None)
                        }
                    }
                }
            };
            if reaped {
                if let (Some(forget), false) = (forget, keep) {
                    forget();
                }
                on_reaped();
            }
            if let Some(words) = lost {
                on_lost(words);
            }
        })
        .expect("spawn pty waiter thread");
}

#[cfg(test)]
mod ring_tests {
    use super::*;

    #[test]
    fn reload_ring_keeps_the_newest_bytes_of_a_burst_larger_than_itself() {
        let mut sink = Sink {
            reload: Some(ReplayRing::new(MIN_RELOAD_RING_BYTES)),
            ..Sink::default()
        };
        sink.send(b"before".to_vec());
        let line = b"\x1b[32mok\x1b[0m build step \xe2\x9c\x93\n";
        let big: Vec<u8> = line.iter().copied().cycle().take(MAX_PENDING).collect();
        sink.send(big.clone());
        let prompt = b"\x1b[1;32m~\x1b[0m $ ";
        sink.send(prompt.to_vec());
        let got = sink.reload.as_ref().expect("ring").snapshot();
        assert!(got.truncated);
        assert!(!got.bytes.is_empty() && got.bytes.len() <= MIN_RELOAD_RING_BYTES);
        assert!([&big[..], &prompt[..]].concat().ends_with(&got.bytes));
        assert!(got.bytes.starts_with(b"\x1b[32mok"), "cut at a line start");
        assert!(MIN_RELOAD_RING_BYTES - got.bytes.len() < line.len());
    }

    #[test]
    fn reload_ring_replays_match_the_model_after_every_send() {
        use super::super::fanout::model;
        let mut rng = model::Seeded::new(0x5EED_0002);
        for cap in [MIN_RELOAD_RING_BYTES, 32 * 1024, 1024 * 1024] {
            for lf in model::LF_DENSITIES {
                let mut sink = Sink {
                    reload: Some(ReplayRing::new(cap)),
                    ..Sink::default()
                };
                let mut written = Vec::new();
                let pushes = if cap >= 1024 * 1024 { 6 } else { 14 };
                for step in 0..pushes {
                    let len = rng.chunk_len(cap);
                    let chunk = rng.bytes(len, lf);
                    written.extend_from_slice(&chunk);
                    sink.send(chunk);
                    let at = format!("cap {cap} lf 1/{lf} step {step}");
                    let got = sink.reload.as_ref().expect("ring").snapshot();
                    model::assert_bounds(&got, &written, cap, &at);
                    assert_eq!(got, model::replay(&written, cap), "{at}");
                }
            }
        }
    }

    #[test]
    fn reload_ring_at_the_default_size_looks_for_a_line_start_in_the_first_kib() {
        use super::super::fanout::model;
        let cap = 1024 * 1024;
        for lf in [1023, 1024] {
            let mut sink = Sink {
                reload: Some(ReplayRing::new(cap)),
                ..Sink::default()
            };
            let mut burst = vec![b'x'; cap];
            burst[lf] = b'\n';
            sink.send(b"older".to_vec());
            sink.send(burst.clone());
            let got = sink.reload.as_ref().expect("ring").snapshot();
            let want = if lf == 1023 {
                &burst[1024..]
            } else {
                &burst[..]
            };
            assert_eq!(got.bytes, want, "lf at {lf}");
            assert_eq!(got, model::replay(&[&b"older"[..], &burst].concat(), cap));
        }
    }

    /// A page listening under another name would never hear its shell was
    /// lost, and would sit on a dead pane saying nothing.
    #[test]
    fn ts_lost_event_matches_the_rust_name() {
        let src = include_str!("../../../../src/modules/terminal/lib/useTerminalSession.ts");
        let declared = src
            .lines()
            .find_map(|l| l.strip_prefix("export const PTY_LOST_EVENT = "))
            .expect("PTY_LOST_EVENT declared in useTerminalSession.ts");
        assert_eq!(
            declared.trim().trim_end_matches(';'),
            format!("{LOST_EVENT:?}")
        );
    }

    /// The settings page refuses what the desktop would refuse at spawn only
    /// while both sides agree on the floor.
    #[test]
    fn ts_replay_ring_min_matches_the_rust_floor() {
        let src = include_str!("../../../../src/modules/settings/replayRing.ts");
        let expr = src
            .lines()
            .find_map(|l| l.strip_prefix("export const REPLAY_RING_MIN ="))
            .expect("REPLAY_RING_MIN declared in replayRing.ts");
        let value: usize = expr
            .trim()
            .trim_end_matches(';')
            .split('*')
            .map(|f| f.trim().parse::<usize>().expect("an integer product"))
            .product();
        assert_eq!(value, MIN_RELOAD_RING_BYTES);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use portable_pty::CommandBuilder;

    #[test]
    fn drop_kills_child_process() {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size).expect("openpty");

        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg("sleep 30");
        let mut child = pair.slave.spawn_command(cmd).expect("spawn");
        drop(pair.slave);

        let killer = child.clone_killer();
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));

        let session = Arc::new(Session {
            shell_pid: child.process_id().unwrap_or(0),
            writer,
            control: Control::Local {
                killer: Mutex::new(killer),
                master: Mutex::new(pair.master),
            },
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            owner: Owner::Desktop,
            sink: Default::default(),
            resizing: Mutex::default(),
            agent: Arc::default(),
        });

        assert!(
            child.try_wait().unwrap().is_none(),
            "child must be alive before drop",
        );

        drop(session);

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut exited = false;
        while Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                exited = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(exited, "child still running 2s after Session drop");
    }

    #[test]
    fn drop_session_succeeds_after_child_already_exited() {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size).expect("openpty");

        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg("exit 0");
        let mut child = pair.slave.spawn_command(cmd).expect("spawn");
        drop(pair.slave);
        let _ = child.wait();

        let killer = child.clone_killer();
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));

        let session = Arc::new(Session {
            shell_pid: 0,
            writer,
            control: Control::Local {
                killer: Mutex::new(killer),
                master: Mutex::new(pair.master),
            },
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            owner: Owner::Desktop,
            sink: Default::default(),
            resizing: Mutex::default(),
            agent: Arc::default(),
        });

        drop_session(session);
    }

    use super::super::fanout::{Delivery, Replay, Subscriber};

    /// Through the production spawn: the flusher the desktop reads from must
    /// publish into the very fanout the session hands a viewer.
    #[test]
    fn spawned_session_output_reaches_a_fanout_subscriber() {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(hylla_config::Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "1048576"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "256"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        let desktop = Arc::new(Mutex::new(Vec::new()));
        let into = desktop.clone();
        let on_data = Channel::<Response>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        let on_exit = Channel::<i32>::new(|_| Ok(()));
        let host = SessionHost {
            on_agent: Box::new(|_| {}),
            on_reaped: Box::new(|| {}),
            on_lost: Box::new(|_| {}),
        };
        let (session, _) = spawn_command(
            7001,
            &cascade,
            CommandBuilder::new("/bin/cat"),
            Owner::Desktop,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            on_data,
            on_exit,
        )
        .expect("spawn");
        let (replay, mut sub) = session
            .fanout
            .as_ref()
            .expect("a declared fanout on the spawned session")
            .attach();

        session
            .writer
            .lock()
            .unwrap()
            .write_all(b"fanout-probe\n")
            .expect("write");
        wait_until("desktop echo", || {
            occurrences(&desktop.lock().unwrap(), b"fanout-probe") >= 2
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let events = rt.block_on(async {
            let mut events = Vec::new();
            while let Ok(Some(event)) =
                tokio::time::timeout(Duration::from_millis(300), sub.recv()).await
            {
                events.push(event);
            }
            events
        });
        let viewer = rendered(&replay, &events);
        let desktop = desktop.lock().unwrap().clone();
        drop(session);

        assert_eq!(
            (occurrences(&viewer, b"fanout-probe"), viewer == desktop),
            (2, true),
            "viewer {:?}\ndesktop {:?}",
            String::from_utf8_lossy(&viewer),
            String::from_utf8_lossy(&desktop)
        );
    }

    /// Every terminal's shell carries the terminal's own name, the one the
    /// app looks a covered wait up by, and two terminals never share one.
    #[test]
    fn a_terminals_shell_carries_its_own_name() {
        let name_of = |id: u32| {
            let cmd = super::terminal_command(
                id,
                None,
                WorkspaceEnv::from_option(None),
                false,
                Some("/bin/sh".to_owned()),
            )
            .expect("command");
            cmd.get_env(hylla_config::TERMINAL_IDENTITY_VAR)
                .and_then(|v| v.to_str())
                .map(str::to_owned)
        };
        let first = name_of(7101).expect("the shell is named");
        assert_eq!(
            Some(first.as_str()),
            super::super::ids::identity(7101).ok().as_deref()
        );
        assert_ne!(name_of(7102), Some(first));
    }

    /// Each approval prompt in one agent turn is its own wait. The person
    /// answering the first one, from the desktop or the phone, is what tells
    /// the second apart from a repeat of the first.
    #[test]
    fn an_answered_wait_then_a_new_one_reads_as_working_in_between() {
        let signals = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let into = signals.clone();
        let host = SessionHost {
            on_agent: Box::new(move |s| into.lock().unwrap().push(s.kind)),
            on_reaped: Box::new(|| {}),
            on_lost: Box::new(|_| {}),
        };
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg(
            "m='\\033]777;notify;Hylla;attention\\007'; \
             printf \"$m\"; printf \"$m\"; read _; printf \"$m\"; sleep 5",
        );
        let (session, _) = spawn_command(
            7002,
            &hylla_config::Cascade::new(),
            cmd,
            Owner::Desktop,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            Channel::<Response>::new(|_| Ok(())),
            Channel::<i32>::new(|_| Ok(())),
        )
        .expect("spawn");

        wait_until("the first two marks", || signals.lock().unwrap().len() >= 3);
        super::super::write_input(&session, b"y\r", true).expect("answer");
        wait_until("the mark after the answer", || {
            signals.lock().unwrap().len() >= 5
        });
        drop(session);

        assert_eq!(
            signals.lock().unwrap()[..5],
            ["started", "attention", "attention", "working", "attention"]
        );
    }

    fn rendered(initial: &Replay, events: &[Delivery]) -> Vec<u8> {
        let mut screen = initial.bytes.clone();
        for event in events {
            match event {
                Delivery::Output(chunk) => screen.extend_from_slice(chunk),
                Delivery::Resync(replay) => screen = replay.bytes.clone(),
            }
        }
        screen
    }

    fn occurrences(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    async fn collect(mut sub: Subscriber) -> Vec<Delivery> {
        let mut events = Vec::new();
        while let Some(event) = sub.recv().await {
            events.push(event);
        }
        events
    }

    #[test]
    fn fanout_real_pty_every_subscriber_renders_exactly_the_desktop_bytes() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("runtime");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let mut child = pair
            .slave
            .spawn_command(CommandBuilder::new("/bin/cat"))
            .expect("spawn");
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().expect("reader");
        let mut writer = pair.master.take_writer().expect("writer");

        let pending: Arc<Pending> = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let done = Arc::new(AtomicBool::new(false));
        let (pending_r, done_r) = (pending.clone(), done.clone());
        let reader_thread = thread::spawn(move || {
            let mut buf = [0u8; READ_BUF];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                let (lock, cv) = &*pending_r;
                lock.lock().unwrap().extend_from_slice(&buf[..n]);
                cv.notify_one();
            }
            done_r.store(true, Ordering::Release);
            pending_r.1.notify_all();
        });

        // Two broadcast slots against a dozen chunks: an idle subscriber must lag.
        let fanout = Arc::new(Fanout::new(FanoutLimits {
            ring_bytes: 1 << 20,
            broadcast_chunks: 2,
        }));
        let (replay_a, sub_a) = fanout.attach();
        let (replay_l, mut sub_l) = fanout.attach();
        let a_task = rt.spawn(collect(sub_a));

        let sink = Arc::new(Mutex::new(Vec::new()));
        let (sink_f, fanout_f, pending_f, done_f) =
            (sink.clone(), fanout.clone(), pending.clone(), done.clone());
        let flusher = thread::spawn(move || {
            run_flusher(&pending_f, &done_f, |chunk| {
                deliver(Some(&fanout_f), chunk, |chunk| {
                    sink_f.lock().unwrap().extend_from_slice(&chunk);
                    true
                })
            });
        });

        let mut midstream = None;
        for i in 0..12 {
            let line = format!("alpha{i}\n");
            writer.write_all(line.as_bytes()).expect("write");
            writer.flush().expect("flush");
            // Line-discipline echo plus cat's own copy.
            wait_until(&line, || {
                occurrences(&sink.lock().unwrap(), line.trim_end().as_bytes()) >= 2
            });
            if i == 5 {
                let (replay_b, sub_b) = fanout.attach();
                midstream = Some((replay_b, rt.spawn(collect(sub_b))));
            }
        }
        let (replay_b, b_task) = midstream.expect("mid-stream attach");

        let mut l_events = rt.block_on(async {
            let mut events = Vec::new();
            while let Ok(Some(event)) =
                tokio::time::timeout(Duration::from_millis(300), sub_l.recv()).await
            {
                events.push(event);
            }
            events
        });
        let l_resynced = l_events
            .iter()
            .any(|e| matches!(e, Delivery::Resync(r) if !r.truncated));
        let l_caught_up = rendered(&replay_l, &l_events) == *sink.lock().unwrap();

        writer.write_all(b"\x04").expect("eof");
        writer.flush().expect("flush");
        reader_thread.join().expect("reader");
        flusher.join().expect("flusher");
        drop(fanout);
        let _ = child.wait();

        l_events.extend(rt.block_on(collect(sub_l)));
        let a_events = rt.block_on(a_task).expect("a");
        let b_events = rt.block_on(b_task).expect("b");
        let sink = sink.lock().unwrap().clone();

        let chunk_x = a_events.iter().find_map(|e| match e {
            Delivery::Output(c) if occurrences(c, b"alpha11") > 0 => Some(c.clone()),
            _ => None,
        });
        let x_in_both = chunk_x.is_some_and(|x| b_events.contains(&Delivery::Output(x)));
        let b_midstream = !replay_b.truncated
            && !replay_b.bytes.is_empty()
            && replay_b.bytes.len() < sink.len()
            && sink.starts_with(&replay_b.bytes);

        assert_eq!(
            (
                rendered(&replay_a, &a_events) == sink,
                rendered(&replay_b, &b_events) == sink,
                b_midstream,
                x_in_both,
                l_resynced,
                l_caught_up,
                rendered(&replay_l, &l_events) == sink,
            ),
            (true, true, true, true, true, true, true),
            "sink {} bytes; a {:?}; b replay {} bytes, events {}; l events {:?}",
            sink.len(),
            a_events.len(),
            replay_b.bytes.len(),
            b_events.len(),
            l_events
                .iter()
                .map(|e| match e {
                    Delivery::Output(c) => format!("out{}", c.len()),
                    Delivery::Resync(r) => format!("resync{}", r.bytes.len()),
                })
                .collect::<Vec<_>>(),
        );
    }
}
