use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use hylla_sessions::Reaping;
#[cfg(any(not(unix), test))]
use portable_pty::native_pty_system;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use super::agent_detect::{AgentDetector, AgentNow, AgentNowSignal, AgentSignal};
use super::da_filter::DaFilter;
use super::fanout::{Fanout, FanoutLimits, ReplayRing};
use super::shell_init;
use crate::modules::workspace::WorkspaceEnv;

#[cfg(unix)]
use super::daemon;
use super::AGENT_EVENT;

/// Off unix no terminal session is captured on close: a job object ends the
/// shell's tree, so the reap needs no turn, and the killer ends the shell
/// through its process handle, never a bare pid.
#[cfg(not(unix))]
#[derive(Default)]
pub(super) struct Reaping;

#[cfg(not(unix))]
impl Reaping {
    fn while_unreaped<R>(&self, signal: impl FnOnce() -> R) -> Option<R> {
        Some(signal())
    }
}

// Flusher coalesces a short window after first-byte arrival so we send chunks,
// not single bytes. MAX_IDLE is only a safety net for missed signals.
const FLUSH_COALESCE: Duration = Duration::from_millis(4);
const FLUSH_MAX_IDLE: Duration = Duration::from_millis(50);
const READ_BUF: usize = 16 * 1024;
/// The shell marks a command starting just before it runs the program, so
/// the lists are told a moment later, when the program is the one in the
/// foreground; the desktop's own tab names wait the same.
const PROGRAM_SETTLE: Duration = Duration::from_millis(300);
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
    /// Counts the chunks the reader takes from the program, so a repaint can
    /// wait for output read after its resize call.
    pub(super) printed: Arc<Printed>,
    /// The host's `on_standing`, until [`Session::tell_replayed`] takes it.
    on_standing: Mutex<Option<OnStanding>>,
}

pub(super) type OnStanding = Box<dyn FnOnce(AgentNowSignal) + Send>;

/// The count a new session keeps of its program's output.
fn printed() -> Arc<Printed> {
    Arc::default()
}

/// How many chunks the reader has taken from the program, and a wake-up for
/// each. A repaint reads the count just after its resize call returns and
/// waits for it to rise, so a chunk counted before that read never ends the
/// wait.
#[derive(Default)]
pub(crate) struct Printed {
    chunks: AtomicU64,
    told: tokio::sync::Notify,
}

impl Printed {
    /// One more chunk, as soon as the reader has it. Wakes every waiter.
    pub(crate) fn mark(&self) {
        // SeqCst pairs with `past`: a waiter that reads the old count was
        // already registered, so this wake reaches it.
        self.chunks.fetch_add(1, Ordering::SeqCst);
        self.told.notify_waiters();
    }

    /// The chunks taken so far.
    pub(crate) fn count(&self) -> u64 {
        self.chunks.load(Ordering::SeqCst)
    }

    /// Once the count is past `seen`; at once when it already is.
    /// Cancel-safe: it holds nothing but its registration.
    pub(crate) async fn past(&self, seen: u64) {
        loop {
            // Registered when made, before the count is read: a mark after
            // that read wakes it even though it has not yet been polled.
            let told = self.told.notified();
            if self.count() > seen {
                return;
            }
            told.await;
        }
    }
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
        /// The shell's reap, which the exit waiter takes; a close captures
        /// the shell's session only before it.
        reaping: Arc<Reaping>,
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
fn lost_words(e: &hylla_sessions::ClientError, link: &daemon::Link, name: &str) -> Lost {
    let plain = |s: String| s.replace(|c: char| c.is_control(), " ");
    match link.running(name) {
        Ok(true) => Lost {
            words: format!(
                "This terminal lost its connection to its shell ({}). The shell is still \
                 running, and comes back as its own tab when Hylla next starts.",
                plain(e.to_string())
            ),
            stopped: false,
            unchecked: false,
        },
        Ok(false) => Lost {
            words: STOPPED_WORDS.to_owned(),
            stopped: true,
            unchecked: false,
        },
        // A paused service still holds the shell: never said to be ended.
        Err(why) => Lost {
            words: format!(
                "This terminal lost its connection to its shell, and the terminal service \
                 did not answer whether the shell still runs ({}).",
                plain(why)
            ),
            stopped: false,
            unchecked: true,
        },
    }
}

/// Said of a shell whose terminal service stopped under it.
pub(crate) const STOPPED_WORDS: &str = "The terminal service stopped, so this shell has ended.";

/// Said of a lost shell the terminal service, asked again, no longer runs.
pub(crate) const GONE_WORDS: &str =
    "The terminal service no longer runs this shell, so it has ended.";

/// A desktop shell lost without an exit: the words its page shows, and
/// whether its terminal service stopped. A stopped service took the shell
/// with it, so the window keeps the tab as ended rather than leaving
/// it to look live until a list drops it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lost {
    pub words: String,
    pub stopped: bool,
    /// The service could not say whether the shell runs: the window keeps
    /// the tab as "could not be checked", with Try again, never as ended.
    pub unchecked: bool,
}

/// Whether `session`'s shell was lost without an exit: nothing typed reaches
/// it, and no phone may list it as a terminal to show.
pub(crate) fn is_lost(session: &Session) -> bool {
    matches!(lock_sink(&session.sink).ended, Some(Gone::Lost(_)))
}

impl Session {
    /// Ends the shell, wherever it runs. For a daemon session this is the
    /// user closing it: an ended one is forgotten in the daemon too.
    pub(super) fn kill(&self) -> Result<(), String> {
        match &self.control {
            Control::Local {
                killer, reaping, ..
            } => {
                #[cfg(unix)]
                let closing = if self.shell_pid > 1 && !self.exited.load(Ordering::Acquire) {
                    let bounds =
                        hylla_settings::shipped_terminal_sessions().map_err(|e| e.to_string())?;
                    // Before the hang-up, and only while the shell is not
                    // reaped: then its pid, and so its session id, is ours.
                    Some((
                        reaping.capture(self.shell_pid),
                        Duration::from_millis(bounds.close_grace_ms.get()),
                    ))
                } else {
                    None
                };
                // The killer signals the shell's pid number, which names the
                // shell only until its reap; once it is reaped nothing is sent.
                let hung_up = reaping
                    .while_unreaped(|| lock(killer).kill().map_err(|e| e.to_string()))
                    .unwrap_or(Ok(()));
                #[cfg(unix)]
                if let Some((closing, grace)) = closing {
                    closing
                        .end_after(&format!("local-{}", self.shell_pid), grace)
                        .map_err(|e| e.to_string())?;
                }
                hung_up
            }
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
    /// one found running at launch keeps the name it was found under. `None`
    /// for a shell this process holds itself.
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
            Control::Local {
                killer, reaping, ..
            } => {
                // Only while the shell is unreaped does its pid name it; once
                // it is reaped nothing is left to end, and nothing is sent.
                let _ = reaping.while_unreaped(|| lock(killer).kill());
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

    /// How long a write the daemon will not take waits for its word that the
    /// input stalled; `None` for a shell held by no daemon connection.
    #[cfg(test)]
    pub(super) fn stall_wait(&self) -> Option<std::time::Duration> {
        match &self.control {
            #[cfg(unix)]
            Control::Daemon { conn, .. } => lock(conn).stall_wait(),
            _ => None,
        }
    }

    /// Hands `tell` where terminal `id`'s agent stands. No signal is reported
    /// meanwhile, so a listener added before this call misses none after it.
    pub(super) fn tell_agent(&self, id: u32, tell: impl FnOnce(AgentNowSignal)) {
        let now = lock(&self.agent);
        tell(AgentNowSignal::of(id, now.as_ref()));
    }

    /// Where terminal `id`'s agent stands for a page, marked `replayed`
    /// while that is where the attached history left it.
    pub(super) fn standing(&self, id: u32) -> AgentNowSignal {
        AgentNowSignal::standing(id, lock(&self.agent).as_ref())
    }

    /// Tells the host, once, where the attached history left terminal `id`'s
    /// agent. Called once the session is in the map, so a page that listens
    /// hears it and one that asks after reads it. A live signal since then
    /// was told itself and ends the replayed standing, so nothing is told.
    /// The host is told under the agent's lock, as each live signal is, so
    /// no live signal falls between the read and the tell. The host only
    /// emits an event, so the reader is not held.
    pub(super) fn tell_replayed(&self, id: u32) {
        let Some(tell) = lock(&self.on_standing).take() else {
            return;
        };
        let now = lock(&self.agent);
        let told = AgentNowSignal::standing(id, now.as_ref());
        if !told.replayed {
            return;
        }
        log::info!(
            "pty id={id}: agent now {}{} (replayed)",
            told.state.unwrap_or("none"),
            if told.idle { ", idle" } else { "" }
        );
        tell(told);
    }

    /// The only way to resize: wait for the turn, then size through it.
    pub(super) fn sizing(&self) -> Sizing<'_> {
        Sizing {
            session: self,
            _turn: lock(&self.resizing),
        }
    }

    fn apply_size(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.resize_terminal(cols, rows)?;
        // A replay read at one size erases the rows a shell wrapped at
        // another, so every ring says from where each size holds.
        if let Some(reload) = &mut lock_sink(&self.sink).reload {
            reload.resized(cols, rows);
        }
        if let Some(fanout) = &self.fanout {
            fanout.resized(cols, rows);
        }
        Ok(())
    }

    fn resize_terminal(&self, cols: u16, rows: u16) -> Result<(), String> {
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
    /// A person closed it from outside its pane. Ending with no page to hear
    /// it, it is forgotten rather than kept ended: no pane is left to close
    /// it, and a closed terminal never comes back on any list.
    pub dismissed: bool,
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
        // Armed only before any waiter exists, so nothing has reaped the
        // child and its pid still names it.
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
    /// Runs at most once, from [`Session::tell_replayed`], with where the
    /// agent stood when the history the terminal was attached with ended;
    /// never when no agent stood there or a live signal came first. A wait
    /// that began before this app attached is told so.
    pub on_standing: OnStanding,
    /// Runs once the child has exited and its last output is delivered.
    pub on_reaped: Box<dyn FnOnce() + Send>,
    /// Runs once when the shell exits by itself or is ended, after the page
    /// is told: every list of terminals shows it ended at once.
    pub on_exited: Box<dyn FnOnce() + Send>,
    /// Runs when the shell marks a command starting or ending, the marks the
    /// desktop's own tab names follow: the program in the foreground changed.
    pub on_program: Box<dyn Fn() + Send>,
    /// Runs with plain words when a desktop shell whose page is bound was
    /// lost without an exit: the page keeps the pane and says so, where an
    /// exit would close it.
    pub on_lost: Box<dyn FnOnce(Lost) + Send>,
    /// Runs each time the shell took no input for the declared input timeout,
    /// so typing was dropped while the terminal itself carried on.
    pub on_input_dropped: Box<dyn Fn(InputDropped) + Send>,
}

/// What the page hears when typing was dropped because the program in the
/// terminal took none of it for the declared input timeout.
pub(crate) const INPUT_DROPPED_EVENT: &str = "hylla:pty-input-dropped";

/// [`INPUT_DROPPED_EVENT`]'s payload.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct InputDropped {
    pub id: u32,
    /// Bytes of the input being written when it stalled; everything typed
    /// after them until the terminal was reached again is dropped too.
    pub undelivered: u64,
    pub waited_ms: u64,
}

/// What the page hears when its shell was lost without an exit.
pub(crate) const LOST_EVENT: &str = "hylla:pty-lost";

/// [`LOST_EVENT`]'s payload.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct LostShell {
    pub id: u32,
    pub message: String,
    /// The terminal service stopped: the window marks the tab ended at once.
    pub stopped: bool,
    /// The service could not say whether the shell runs: the window keeps
    /// the tab as "could not be checked", never ended.
    pub unchecked: bool,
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

/// A page's two channels: its output, then its exit.
pub(crate) type Page = (Channel<Response>, Channel<i32>);

/// `page` is `None` for a terminal no window asked for, as one a phone
/// starts: its output waits in the replay ring for the tab that binds it.
#[allow(clippy::too_many_arguments)]
pub fn spawn<R: Runtime>(
    id: u32,
    app: AppHandle<R>,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
    reload_ring_bytes: Option<usize>,
    page: Option<Page>,
) -> Result<(Arc<Session>, PtySize), String> {
    let cascade = fanout_cascade(&app)?;
    let cmd = terminal_command(id, cwd, workspace, blocks, shell)?;
    let host = app_host(app, id);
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
            size,
            host,
            reload_ring_bytes,
            page,
        )?;
        Ok((session, size))
    }
    #[cfg(not(unix))]
    spawn_command(id, &cascade, cmd, size, host, reload_ring_bytes, page)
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

fn app_host<R: Runtime>(app: AppHandle<R>, id: u32) -> SessionHost {
    let app_agent = app.clone();
    let app_standing = app.clone();
    let app_lost = app.clone();
    let app_exited = app.clone();
    let app_program = app.clone();
    let app_dropped = app.clone();
    let settling = Arc::new(AtomicBool::new(false));
    SessionHost {
        on_input_dropped: Box::new(move |dropped| {
            if let Err(e) = app_dropped.emit(INPUT_DROPPED_EVENT, dropped) {
                log::warn!("pty id={id}: telling the page its typing was dropped: {e}");
            }
        }),
        on_exited: Box::new(move || {
            crate::modules::remote::terminal_ended(id);
            super::close_exited(&app_exited, id);
        }),
        // One telling per settle, however many marks arrive in it, so a burst
        // of commands costs one read of the list, not one per mark.
        on_program: Box::new(move || {
            if settling.swap(true, Ordering::AcqRel) {
                return;
            }
            let app = app_program.clone();
            let settled = settling.clone();
            let told = thread::Builder::new()
                .name(format!("hylla-pty-program-{id}"))
                .spawn(move || {
                    thread::sleep(PROGRAM_SETTLE);
                    settled.store(false, Ordering::Release);
                    super::tell_listed(&app, id);
                });
            if let Err(e) = told {
                settling.store(false, Ordering::Release);
                log::warn!("pty id={id}: telling the lists its program changed: {e}");
            }
        }),
        // Emit fails only once the app is shutting down; nothing listens then.
        on_agent: Box::new(move |signal| {
            let _ = app_agent.emit(AGENT_EVENT, signal);
        }),
        on_standing: Box::new(move |standing| {
            let _ = app_standing.emit(AGENT_EVENT, standing);
        }),
        on_lost: Box::new(move |lost| {
            let shell = LostShell {
                id,
                message: lost.words,
                stopped: lost.stopped,
                unchecked: lost.unchecked,
            };
            if let Err(e) = app_lost.emit(LOST_EVENT, shell) {
                log::warn!("pty id={id}: telling the page its terminal service stopped: {e}");
            }
            // Every phone's list reads again now: the terminal is no longer
            // one to show, and the window's kept tab takes its place there.
            super::tell_listed(&app_lost, id);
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
    size: PtySize,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    page: Option<Page>,
) -> Result<Arc<Session>, String> {
    // Before the shell exists, so a malformed declaration starts nothing.
    let fanout = declared_fanout(cascade)?;
    ring_floor(reload_ring_bytes)?;
    let name = daemon::session_name(id);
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
        fanout,
        host,
        reload_ring_bytes,
        page,
    )
}

/// A daemon session a previous launch of this app left running, as the next
/// launch takes it back.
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
    let host = app_host(app.clone(), found.id);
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
    start_daemon_session(link, name, id, client, fanout, host, Some(ring_bytes), None)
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
    reload.seed(client.replay(), attached.truncated, &drawn_at(&attached));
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
        sink: Arc::new(Mutex::new(Sink {
            reload: Some(reload),
            ended: Some(Gone::Exit(code)),
            ..Sink::default()
        })),
        resizing: Mutex::default(),
        agent: Arc::default(),
        printed: printed(),
        on_standing: Mutex::default(),
    })
}

/// The sizes a daemon's replay was drawn at. A daemon that kept none drew
/// it, as far as anyone knows, at the size it has now.
#[cfg(unix)]
fn drawn_at(attached: &hylla_sessions::Attached) -> Vec<hylla_sessions::SizeAt> {
    if !attached.sizes.is_empty() || attached.cols == 0 || attached.rows == 0 {
        return attached.sizes.clone();
    }
    vec![hylla_sessions::SizeAt {
        at: 0,
        cols: attached.cols,
        rows: attached.rows,
    }]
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
    fanout: Option<Arc<Fanout>>,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    page: Option<Page>,
) -> Result<Arc<Session>, String> {
    let hylla_sessions::Parts {
        attached,
        replay,
        reader,
        writer,
    } = client.into_parts().map_err(|e| e.to_string())?;
    let (mut reader, mut writer) = (reader, writer);
    link.bound_stall_wait(&mut writer, attached.input_timeout_ms);
    link.bound_liveness(&mut reader);
    let sizes = drawn_at(&attached);
    let mut reload = reload_ring_bytes.map(ReplayRing::new);
    if let Some(ring) = &mut reload {
        ring.seed(&replay, attached.truncated, &sizes);
    }
    if let Some(fanout) = &fanout {
        fanout.seed(&replay, attached.truncated, &sizes);
    }
    let (agent_detect, standing) = AgentDetector::from_replay(&replay, id);
    let (data, exit) = page.unzip();
    let conn = Arc::new(Mutex::new(writer));
    let input: Arc<Mutex<Box<dyn Write + Send>>> =
        Arc::new(Mutex::new(Box::new(DaemonInput(conn.clone()))));
    let let_go = Arc::new(AtomicBool::new(false));
    let feed_name = name.clone();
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
        sink: Arc::new(Mutex::new(Sink {
            data,
            exit,
            reload,
            ended: None,
            dismissed: false,
        })),
        resizing: Mutex::default(),
        agent: Arc::new(Mutex::new(standing.clone())),
        printed: printed(),
        on_standing: Mutex::default(),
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
        Exit::Daemon,
        (agent_detect, standing),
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

/// How a session's feed ended.
enum Ended {
    /// The shell exited with this code.
    Exit(i32),
    /// The feed closed with no code of its own, so it carries the one the
    /// page is told: a local PTY's EOF, whose real code the child wait gives.
    Closed(i32),
    /// This process let go of a daemon session on purpose; the shell runs
    /// on, so nobody is told of an exit.
    LetGo,
    /// The daemon connection ended without the shell's exit, in plain words
    /// for its page.
    #[cfg_attr(not(unix), allow(dead_code))]
    Lost(Lost),
}

/// Where a session's exit comes from, and what follows it.
enum Exit {
    /// This process's own shell, waited on here and reaped under its
    /// `Reaping`.
    #[cfg_attr(all(unix, not(test)), allow(dead_code))]
    Child(Box<dyn portable_pty::Child + Send + Sync>, Arc<Reaping>),
    /// The daemon's: the exit arrives on the feed. The daemon keeps an ended
    /// session until the user closes its pane, so a relaunch still shows it.
    #[cfg(unix)]
    Daemon,
}

/// Waits for child `pid` to exit and reads its code without reaping it, as
/// portable_pty's reap would give it: a killing signal reads as 1. `None`
/// when it cannot be read so; the reap then gives it.
#[cfg(unix)]
fn exit_unreaped(pid: u32) -> Option<i32> {
    hylla_sessions::wait_exit_unreaped(pid).map(|exited| exited.code.unwrap_or(1))
}

/// Off unix the exit is read at the reap, which no close holds off.
#[cfg(not(unix))]
fn exit_unreaped(_pid: u32) -> Option<i32> {
    None
}

/// Reaps the shell once no close holds its reap, and gives its exit code.
fn reap_code(reaping: &Reaping, child: &mut (dyn portable_pty::Child + Send + Sync)) -> i32 {
    #[cfg(unix)]
    let status = reaping.reap(|| child.try_wait().transpose());
    #[cfg(not(unix))]
    let status = {
        let _ = reaping;
        child.wait()
    };
    match status {
        Ok(status) => status.exit_code() as i32,
        Err(e) => {
            log::warn!("pty child wait failed: {e}");
            -1
        }
    }
}

/// A shell on this process's own PTY: Windows' path, since the daemon serves
/// a unix socket, and the tests' on unix.
#[cfg(any(not(unix), test))]
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_command(
    id: u32,
    cascade: &hylla_config::Cascade,
    cmd: CommandBuilder,
    size: PtySize,
    host: SessionHost,
    reload_ring_bytes: Option<usize>,
    page: Option<Page>,
) -> Result<(Arc<Session>, PtySize), String> {
    // Before the child exists, so a malformed declaration spawns nothing.
    let fanout = declared_fanout(cascade)?;
    if let Some(fanout) = &fanout {
        fanout.resized(size.cols, size.rows);
    }
    ring_floor(reload_ring_bytes)?;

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
    let (data, exit) = page.unzip();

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

    let reaping = Arc::new(Reaping::default());
    let session = Arc::new(Session {
        #[cfg(windows)]
        _job: job,
        shell_pid,
        writer,
        control: Control::Local {
            killer: Mutex::new(killer),
            master: Mutex::new(pair.master),
            reaping: reaping.clone(),
        },
        exited: Arc::new(AtomicBool::new(false)),
        answered: Arc::new(AtomicBool::new(false)),
        fanout,
        sink: Arc::new(Mutex::new(Sink {
            data,
            exit,
            reload: reload_ring_bytes.map(|cap| {
                let mut ring = ReplayRing::new(cap);
                ring.resized(size.cols, size.rows);
                ring
            }),
            ended: None,
            dismissed: false,
        })),
        resizing: Mutex::default(),
        agent: Arc::default(),
        printed: printed(),
        on_standing: Mutex::default(),
    });
    let exit = Exit::Child(child, reaping);
    let agent = (AgentDetector::new(), None);
    start_threads(id, &session, host, Feed::Local(reader), exit, agent);
    Ok((session, size))
}

/// The reader, flusher and exit waiter every session runs, whoever holds
/// its terminal. `agent` is the detector the live feed goes on with and
/// where the agent stood when the terminal's history ended, if anywhere.
fn start_threads(
    id: u32,
    session: &Arc<Session>,
    host: SessionHost,
    mut feed: Feed,
    exit: Exit,
    agent: (AgentDetector, Option<AgentNow>),
) {
    let sink = session.sink.clone();
    let exited = session.exited.clone();
    let answered = session.answered.clone();
    let fanout = session.fanout.clone();
    let writer = session.writer.clone();
    let printed = session.printed.clone();

    let pending: Arc<Pending> =
        Arc::new((Mutex::new(Vec::with_capacity(READ_BUF)), Condvar::new()));
    let done = Arc::new(AtomicBool::new(false));
    let spawn_at = Instant::now();

    let first_byte = Arc::new(AtomicBool::new(false));

    let pending_r = pending.clone();
    let writer_for_da = writer;
    let SessionHost {
        on_agent: report,
        on_standing,
        on_reaped,
        on_lost,
        on_exited,
        on_program,
        on_input_dropped,
    } = host;
    let agent_now = session.agent.clone();
    let (mut agent_detect, standing) = agent;
    let standing = AgentNowSignal::standing(id, standing.as_ref());
    if standing.replayed {
        *lock(&session.on_standing) = Some(on_standing);
    }
    // One line per change, so a live check shows where a wait stops without
    // a line for every tool the agent runs.
    let last = std::cell::Cell::new(standing.state.map(|state| (state, standing.idle)));
    let on_agent = move |signal: AgentSignal| {
        let state = (signal.kind, signal.idle);
        if last.replace(Some(state)) != Some(state) {
            log::info!(
                "pty id={id}: agent {}{} (live)",
                signal.kind,
                if signal.idle { ", idle" } else { "" }
            );
        }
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
            let mut dropped_bytes: u64 = 0;
            let mut take = |bytes: &[u8]| {
                // Counted as soon as its read returns, before any filtering,
                // so a count read later holds it.
                if !bytes.is_empty() {
                    printed.mark();
                }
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
                if agent_detect.take_program_change() {
                    on_program();
                }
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
                        // The connection is back; only the typing is gone.
                        Ok(hylla_sessions::Event::InputDropped {
                            undelivered,
                            waited,
                        }) => {
                            log::warn!(
                                "pty id={id}: its program took no input for {waited:?}; \
                                 {undelivered} bytes and the input after them were dropped"
                            );
                            on_input_dropped(InputDropped {
                                id,
                                undelivered,
                                waited_ms: u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                            });
                        }
                        Err(e) if let_go.load(Ordering::Acquire) => {
                            log::debug!("pty id={id}: let go of its session: {e}");
                            break Ended::LetGo;
                        }
                        // The page says so in its own words and keeps the pane.
                        Err(e) => {
                            log::warn!("pty id={id}: the session connection ended: {e}");
                            break Ended::Lost(lost_words(&e, link, name));
                        }
                    }
                },
            };
            agent_detect.finish(|t| on_agent(t.into_signal(id)));
            // Nothing more will be read, so a repaint waiting for output
            // stops at its hold rather than at its limit.
            printed.mark();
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
            // A child whose exit was read without its reap, reaped once the
            // exit is told.
            let mut unreaped = None;
            let ended = match exit {
                Exit::Child(mut child, reaping) => {
                    let pid = child.process_id().unwrap_or(0);
                    // Read without the reap, so a close that holds the reap
                    // off through its grace never delays the exit.
                    let code = match exit_unreaped(pid) {
                        Some(code) => {
                            unreaped = Some((child, reaping));
                            code
                        }
                        None => reap_code(&reaping, child.as_mut()),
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
                    Ended::Exit(code)
                }
                // The feed carries the exit, after the last output.
                #[cfg(unix)]
                Exit::Daemon => {
                    let ended = reader_thread.join().unwrap_or_else(|e| {
                        log::error!("pty reader thread panicked: {e:?}");
                        Ended::Closed(-1)
                    });
                    exited_w.store(true, Ordering::Release);
                    ended
                }
            };
            let (lock, cv) = &*pending_e;
            let (reaped, lost, exited) = {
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
                    Ended::LetGo => (true, None, false),
                    // Kept, with the words, until the user closes the pane: the
                    // page never hears an exit, which would close it.
                    Ended::Lost(lost) => {
                        let bound = sink.exit.is_some();
                        sink.ended = Some(Gone::Lost(lost.words.clone()));
                        // A stopped service is told even with no page bound:
                        // a tab restored and not yet shown must be kept too.
                        let tell = bound || lost.stopped || lost.unchecked;
                        (false, tell.then_some(lost), false)
                    }
                    Ended::Exit(_) | Ended::Closed(_) if sink.dismissed && sink.exit.is_none() => {
                        (true, None, true)
                    }
                    Ended::Exit(code) | Ended::Closed(code) => {
                        if let Some(Err(e)) = sink.exit.as_ref().map(|exit| exit.send(code)) {
                            log::debug!("pty exit send failed (channel closed): {e}");
                        }
                        // The shell stays, ended, until the user closes its
                        // pane: a page that heard the exit may keep the pane
                        // for a tab in the background, and one that did not
                        // hear it tells the next page.
                        sink.ended = Some(Gone::Exit(code));
                        (false, None, true)
                    }
                }
            };
            // After the sink is let go: a list read on hearing it may ask
            // this session again.
            if exited {
                on_exited();
            }
            if let Some((mut child, reaping)) = unreaped {
                reap_code(&reaping, child.as_mut());
            }
            if reaped {
                on_reaped();
            }
            if let Some(lost) = lost {
                on_lost(lost);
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

#[cfg(all(test, target_os = "macos"))]
#[path = "local_close_tests.rs"]
mod local_close_tests;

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
                reaping: Arc::default(),
            },
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            sink: Default::default(),
            resizing: Mutex::default(),
            agent: Arc::default(),
            printed: printed(),
            on_standing: Mutex::default(),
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
                reaping: Arc::default(),
            },
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            sink: Default::default(),
            resizing: Mutex::default(),
            agent: Arc::default(),
            printed: printed(),
            on_standing: Mutex::default(),
        });

        drop_session(session);
    }

    /// Counts the kills sent through it, and sends none.
    #[cfg(unix)]
    #[derive(Debug, Clone, Default)]
    struct Counting(Arc<AtomicU64>);

    #[cfg(unix)]
    impl ChildKiller for Counting {
        fn kill(&mut self) -> io::Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(self.clone())
        }
    }

    /// A local session whose killer is `killer` and whose shell's reap is
    /// `reaping`. No shell runs behind it.
    #[cfg(unix)]
    fn local_with(killer: Counting, reaping: Arc<Reaping>) -> Session {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));
        Session {
            shell_pid: 0,
            writer,
            control: Control::Local {
                killer: Mutex::new(Box::new(killer)),
                master: Mutex::new(pair.master),
                reaping,
            },
            exited: Arc::new(AtomicBool::new(false)),
            answered: Arc::new(AtomicBool::new(false)),
            fanout: None,
            sink: Default::default(),
            resizing: Mutex::default(),
            agent: Arc::default(),
            printed: printed(),
            on_standing: Mutex::default(),
        }
    }

    /// Once the shell is reaped its pid may name a stranger, so closing,
    /// releasing or dropping its session sends nothing through the killer,
    /// which signals that number. Unreaped, each one does. Catches: a hang-up
    /// sent to a pid the shell no longer holds.
    #[cfg(unix)]
    #[test]
    fn a_reaped_shell_is_sent_no_signal() {
        let reaped = Arc::new(Reaping::default());
        reaped.reap(|| Some(()));
        let after = Counting::default();
        let session = local_with(after.clone(), reaped);
        let closed = session.kill();
        session.release();
        drop(session);

        let before = Counting::default();
        let session = local_with(before.clone(), Arc::default());
        let live = session.kill();
        session.release();
        drop(session);

        assert_eq!(closed, Ok(()));
        assert_eq!(after.0.load(Ordering::SeqCst), 0);
        assert_eq!(live, Ok(()));
        // The close, the release and the drop's own release.
        assert_eq!(before.0.load(Ordering::SeqCst), 3);
    }

    /// A replayed wait is told once, and never after a live signal: the
    /// live signal ends it. It is told with the agent's lock held, as each
    /// live signal is, so none can come between the read and the tell and
    /// land before it. Catches: a stale wait told after a live `working`.
    #[cfg(unix)]
    #[test]
    fn a_replayed_wait_is_never_told_after_a_live_signal() {
        let mark = format!("\x1b]777;{}attention\x07", crate::modules::agent::MARKER);
        for (case, live_first, want) in [
            ("no live signal", false, vec![(Some("attention"), true)]),
            ("a live signal first", true, vec![]),
        ] {
            let session = local_with(Counting::default(), Arc::default());
            let (_, now) = AgentDetector::from_replay(mark.as_bytes(), 7);
            *lock(&session.agent) = now;
            if live_first {
                let working = AgentSignal {
                    id: 7,
                    kind: "working",
                    agent: None,
                    idle: false,
                };
                let mut now = lock(&session.agent);
                *now = AgentNow::after(now.take(), &working);
            }
            let agent = session.agent.clone();
            let told = Arc::new(Mutex::new(Vec::new()));
            let into = told.clone();
            *lock(&session.on_standing) = Some(Box::new(move |s: AgentNowSignal| {
                lock(&into).push((s.state, agent.try_lock().is_err()));
            }));

            session.tell_replayed(7);
            session.tell_replayed(7);

            assert_eq!(*lock(&told), want, "{case}");
        }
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
            on_standing: Box::new(|_| {}),
            on_reaped: Box::new(|| {}),
            on_lost: Box::new(|_| {}),
            on_exited: Box::new(|| {}),
            on_program: Box::new(|| {}),
            on_input_dropped: Box::new(|_| {}),
        };
        let (session, _) = spawn_command(
            7001,
            &cascade,
            CommandBuilder::new("/bin/cat"),
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            Some((on_data, on_exit)),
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
            on_standing: Box::new(|_| {}),
            on_reaped: Box::new(|| {}),
            on_lost: Box::new(|_| {}),
            on_exited: Box::new(|| {}),
            on_program: Box::new(|| {}),
            on_input_dropped: Box::new(|_| {}),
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
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            Some((
                Channel::<Response>::new(|_| Ok(())),
                Channel::<i32>::new(|_| Ok(())),
            )),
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
