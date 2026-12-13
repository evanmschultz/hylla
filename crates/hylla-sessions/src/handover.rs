//! Handing every session to a newer daemon, so updating the daemon never
//! ends a shell. The old daemon starts the new one from its own executable
//! with a copy of the listening socket placed in it, passes it every PTY
//! master and the lock over a private socket pair, and exits only once the
//! new one says it owns them.
//! The new daemon reads no terminal until the old one has let go, so the old
//! daemon can take everything back up to that point without losing a byte.
//! Once the new daemon holds the terminals, the old one's death leaves it
//! serving them: either daemon may die at any step and every shell that was
//! handed over lives on in one of them.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::mem::ManuallyDrop;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::daemon::{
    About, Core, Daemon, DaemonError, ExitSource, Host, Session, Timeouts, Waiter, lock, log,
    start_reader, start_waiter,
};
use crate::exits::{ExitProbe, Probe, ProbeState, Watcher};
use crate::launch::{DaemonChild, DaemonCommand};
use crate::modes::Modes;
use crate::proto::{self, Exited, Handover, HandoverResult, PROTOCOL, ProtoError, Tag};
use crate::ring::Ring;
use crate::socket_state::{self, SocketState};

/// The layout of what the old daemon sends. The new daemon names every
/// version it can read and the old one writes only this one, so a pair that
/// share none roll back rather than half-read each other. Version 3 places
/// the listening socket on [`LISTENER_FD`] when the new daemon starts and
/// sends no socket in a message; versions 2 and 1 send it first in the first
/// descriptor message. Versions 3 and 2 carry each session's project and
/// places, and, where the old daemon could show it, its shell's kernel token,
/// a field a reader without it ignores; version 1 carries none of them. A
/// daemon that reads only versions 2 and 1 is therefore never sent a record:
/// the handover rolls back and every session stays with the daemon that has
/// it.
pub const HANDOVER_VERSION: u32 = 3;

/// Every version this daemon reads. A version 1 record, from the build before
/// places, carries none: its sessions are placed as they arrive, each a tab of
/// its own, by the number each session id ends in.
pub const HANDOVER_READS: [u32; 3] = [HANDOVER_VERSION, 2, 1];

/// The first version whose listener is inherited on [`LISTENER_FD`], never
/// sent in a message. The kernel's collector of descriptors in flight marks a
/// listening socket whose only reference is a message not yet received
/// "cannot receive more", for good, and every connection made to it after
/// that reads the end of the file: an old daemon that dies after sending
/// leaves exactly that.
const LISTENER_INHERITED_FROM: u32 = 3;

/// A test fault: the old daemon writes version 1, as the build before places
/// did, so the new daemon's reading of it is tested on the real binary.
const WRITES_VERSION_1: &str = "old-writes-version-1";

/// A test fault: the new daemon receives no descriptor until the old daemon
/// has died and the kernel's collector of descriptors in flight has run, the
/// race a dead sender's message otherwise only sometimes loses.
const GC_BEFORE_FDS_RECV: &str = "gc-before-fds-recv";

/// Descriptors per message: well under the kernel's per-message cap (about
/// 250 on macOS and Linux), so no batch is ever cut short.
const FDS_PER_MESSAGE: usize = 64;

/// How long a closed channel waits for the new daemon's exit to become
/// readable: ample for a process that is ending, short enough that one that
/// closed its channel and lives on never holds the paused terminals long.
const EXIT_AFTER_CLOSE: Duration = Duration::from_millis(500);

/// The descriptor the new daemon finds its channel on.
pub const CHANNEL_FD: RawFd = 3;

/// The descriptor the new daemon finds the listening socket on, from handover
/// version 3. Above the test fixture's lifetime channel.
pub const LISTENER_FD: RawFd = 5;

/// The version this daemon writes: [`HANDOVER_VERSION`], or 1 under the
/// test fault that stands for the build before places.
fn written_version() -> u32 {
    if fault(WRITES_VERSION_1) {
        1
    } else {
        HANDOVER_VERSION
    }
}

/// How many descriptors of the daemon itself, the listener and the lock or
/// the lock alone, come before the terminals in the first message.
fn host_fds(version: u32) -> usize {
    if version >= LISTENER_INHERITED_FROM {
        1
    } else {
        2
    }
}

/// Makes the new daemon fail at a named point, so tests can watch every
/// rollback happen on the real binary. Passed from the old daemon's
/// environment to the new one's; debug builds only, so no shipped binary
/// reads it.
#[cfg(debug_assertions)]
pub const FAULT_ENV: &str = hylla_config::sessions_env::SESSIONS_TEST_FAULT_VAR;

/// Whether `point` is among the declared test faults, a comma-separated list.
#[cfg(debug_assertions)]
pub(crate) fn fault(point: &str) -> bool {
    hylla_config::sessions_env::sessions_test_fault(point)
}

#[cfg(not(debug_assertions))]
pub(crate) fn fault(_point: &str) -> bool {
    false
}

/// The test fault that panics the giving daemon while it carries its
/// sessions. It fires in the first handover only, so the next one in the
/// same daemon shows whether the panic left the daemon able to hand over.
const PANIC_ONCE: &str = "old-panics-once-while-carrying";

/// Set once [`PANIC_ONCE`] has fired in this process.
static PANICKED_ONCE: AtomicBool = AtomicBool::new(false);

/// Ends this process as a crash would, for a fault that stands for a death.
/// The kernel may let the calling thread run on for a moment after a signal
/// to its own process, so it blocks: a dead daemon takes no further step.
pub(crate) fn die() -> ! {
    // SAFETY: kill(2) on this process's own pid.
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

/// Why a step could not cross the channel.
#[derive(Debug)]
enum ChannelError {
    /// The other end is gone: closed, reset, or cut off partway through a
    /// frame. A daemon's end closes only when it exits, or, for the old
    /// daemon, once the new one has been let go or killed.
    Gone(String),
    /// Out of time, or something neither daemon could read.
    Failed(String),
}

impl From<ChannelError> for String {
    fn from(e: ChannelError) -> Self {
        match e {
            ChannelError::Gone(why) | ChannelError::Failed(why) => why,
        }
    }
}

/// Whether an I/O error on the channel means the other end has gone.
fn gone(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::NotConnected
    )
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
enum Step {
    /// New → old, first: what it can read.
    Ready {
        versions: Vec<u32>,
        protocol: u32,
        pid: u32,
    },
    /// Old → new: the version chosen, and every shell still running, to
    /// watch for its exit before anything else is sent.
    Watch {
        version: u32,
        pids: Vec<u32>,
    },
    /// New → old: the shells the kernel would not let it watch, with why.
    Watching {
        failed: Vec<(u32, i32)>,
    },
    /// Old → new: every session, then each ring's bytes in order.
    Manifest {
        socket: PathBuf,
        sessions: Vec<Carried>,
        /// The sessions a person closed. Absent from a daemon that kept none.
        #[serde(default)]
        closed: Vec<String>,
    },
    /// Old → new: the next message carries this many descriptors.
    Fds {
        count: usize,
    },
    /// New → old: built, and nothing touched yet.
    Restored,
    /// Old → new: the sessions are yours.
    Commit,
    /// New → old: it keeps every session from here, whatever becomes of the
    /// old daemon; it has read nothing from any terminal yet.
    Owned,
    /// Old → new: heard, and it will never roll back; the new daemon may
    /// start reading. The old daemon's end of the channel closing says the
    /// same.
    Released,
    Abort {
        reason: String,
    },
}

/// One session as the old daemon held it.
#[derive(Debug, Serialize, Deserialize)]
struct Carried {
    name: String,
    pid: u32,
    ring_cap: usize,
    truncated: bool,
    written: u64,
    ring_len: u64,
    /// The modes in force where the ring begins, as the header a client
    /// reads them from. Absent from a daemon that kept none.
    #[serde(default)]
    front: Vec<u8>,
    /// The exit the old daemon already recorded.
    exited: Option<Exited>,
    /// An exit the old daemon knows but has not recorded yet: the shell's
    /// last output may still be in its terminal.
    status: Option<Exited>,
    closed: bool,
    /// The offset its moved client had reached; its output is held until
    /// that client attaches again.
    moved: Option<u64>,
    /// Its name, command and start. Absent from a daemon that kept none.
    #[serde(default)]
    about: About,
    /// When it last printed anything; 0 if never.
    #[serde(default)]
    output_ms: u64,
    /// The sizes its kept output was drawn at. Absent from a daemon that
    /// kept none; its replay then parses at the size a client attaches at.
    #[serde(default)]
    sizes: Vec<crate::proto::SizeAt>,
    /// The kernel's token for the shell's instance, eight numbers, where the
    /// old daemon could show its pid still named its shell. Absent from a
    /// daemon that kept none. Kept as any JSON so a value that is not eight
    /// u32s reads as none and never fails the frame; see [`carried_words`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<serde_json::Value>,
}

/// The token's eight words, or why there are none to use.
fn carried_words(token: Option<&serde_json::Value>) -> Result<[u32; 8], &'static str> {
    let Some(token) = token else {
        return Err("the old daemon carried no token for it");
    };
    let unreadable = "the token the old daemon carried could not be read";
    let words: Vec<u32> = token
        .as_array()
        .ok_or(unreadable)?
        .iter()
        .map(|w| w.as_u64().and_then(|w| u32::try_from(w).ok()))
        .collect::<Option<_>>()
        .ok_or(unreadable)?;
    <[u32; 8]>::try_from(words).map_err(|_| unreadable)
}

/// The probe that shows an adopted shell is the instance the old daemon
/// held: the carried token names the carried pid, the pid names that token
/// before the watch is set and again after it, and the watch finds no exit.
/// The watch is bound to the process one lookup found while it was set, and
/// that process held the token's instance on both sides, so it is that
/// instance. Any mismatch is an error, never a fresh identity read from the
/// pid: a number alone proves nothing.
fn owned_probe<P: Probe>(
    pid: u32,
    carried: [u32; 8],
    token_of: &dyn Fn(u32) -> Option<[u32; 8]>,
    watch: &dyn Fn(u32) -> P,
) -> Result<P, String> {
    if carried[5] != pid {
        return Err(format!(
            "the token the old daemon carried names pid {}",
            carried[5]
        ));
    }
    if token_of(pid) != Some(carried) {
        return Err("its pid no longer names the instance the old daemon held".into());
    }
    let probe = watch(pid);
    match probe.poll() {
        ProbeState::Running => {}
        ProbeState::Exited => return Err("its shell exited before its exit watch was set".into()),
        ProbeState::Unknown(why) => return Err(format!("its exit watch could not be set: {why}")),
    }
    if token_of(pid) != Some(carried) {
        return Err("its pid named another instance once its exit watch was set".into());
    }
    Ok(probe)
}

/// The probe for a carried running shell, or `None` with the reason logged
/// once: then a close of its terminal ends the shell alone, as it always did
/// for an adopted one.
fn owner_of(carried: &Carried) -> Option<ExitProbe> {
    let owned = carried_words(carried.token.as_ref())
        .map_err(str::to_owned)
        .and_then(|words| {
            owned_probe::<ExitProbe>(
                carried.pid,
                words,
                &crate::process::token_words,
                &ExitProbe::watch,
            )
        });
    match owned {
        Ok(probe) => Some(probe),
        Err(why) => {
            log!(
                "hylla-sessions: {}: adopted with no proof that pid {} is still its shell ({why}); \
                 a close ends nothing left in its session",
                carried.name,
                carried.pid
            );
            None
        }
    }
}

fn failed(reason: impl Into<String>) -> HandoverResult {
    HandoverResult {
        new_pid: None,
        failed: Some(reason.into()),
    }
}

/// The old daemon's side, run on the connection that asked for it. A panic
/// in the give is a failed handover: the asker hears that it panicked, and the
/// daemon serves on and may hand over again. The catch holds only in a build whose
/// panics unwind.
pub(crate) fn give(core: &Arc<Core>, request: &Handover) -> HandoverResult {
    if core.handing_over.swap(true, Ordering::AcqRel) {
        return failed("another handover is already running");
    }
    let mut turn = Turn { core, kept: false };
    // Unwind safe: a panic drops the give's `Handing` unkept, which starts
    // again all it stopped, and every lock of the core is taken whether or
    // not a panic poisoned it.
    let given = panic::catch_unwind(AssertUnwindSafe(|| give_to_new(core, request)))
        // The asker hears fixed words: a panic's message may hold what no other
        // process should read. The message itself is in this daemon's log, where
        // the panic hook wrote it.
        .unwrap_or_else(|_| Err("the handover panicked".to_owned()));
    match given {
        Ok(pid) => {
            // This daemon exits now; the claim stays so no other handover
            // starts meanwhile.
            turn.kept = true;
            HandoverResult {
                new_pid: Some(pid),
                failed: None,
            }
        }
        Err(reason) => {
            log!("hylla-sessions: handover failed, every session stays here: {reason}");
            failed(reason)
        }
    }
}

/// One handover's claim on [`Core::handing_over`]. Dropped unkept, on a
/// failure or a panic alike, it lets the next handover run; a claim left in
/// place would refuse every later one, and no update could take the
/// terminals over again.
struct Turn<'a> {
    core: &'a Core,
    kept: bool,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.core.handing_over.store(false, Ordering::Release);
        }
    }
}

fn give_to_new(core: &Arc<Core>, request: &Handover) -> Result<u32, String> {
    let host = core.host.as_ref().ok_or(
        "this terminal service runs inside another program and cannot hand its terminals over",
    )?;
    let relaunch = host.relaunch.as_ref().ok_or(
        "this terminal service runs inside another program and cannot hand its terminals over",
    )?;
    let own = host
        .exe
        .as_ref()
        .ok_or("this terminal service cannot tell which program it started from")?;
    if !same_file(Path::new(&request.exe), &own.path) {
        return Err(format!(
            "{} is not the program this terminal service started from ({}), so it will not \
             start it",
            request.exe,
            own.path.display()
        ));
    }
    if request.timeout_ms == 0 {
        return Err("the handover timeout must be above zero".into());
    }
    let timeout = Duration::from_millis(request.timeout_ms);
    let deadline = Instant::now() + timeout;
    let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
    let bounds = [
        request
            .client_write_timeout_ms
            .unwrap_or(ms(core.timeouts.client_write)),
        request.open_timeout_ms.unwrap_or(ms(core.timeouts.open)),
        request.input_timeout_ms.unwrap_or(ms(core.timeouts.input)),
    ];
    let placed = (written_version() >= LISTENER_INHERITED_FROM).then_some(&host.listener);
    let (channel, child) = spawn_new(relaunch, request.timeout_ms, bounds, placed)
        .map_err(|e| format!("the new terminal service did not start: {e}"))?;
    log!("hylla-sessions: handing over to pid {}", child.id());
    let mut handing = Handing {
        core,
        host,
        timeout,
        channel: ManuallyDrop::new(channel),
        child,
        paused: Paused::default(),
        kept: false,
    };
    // An error, or a panic, drops `handing` unkept, which rolls back.
    let pid = run_give(core, host, &mut handing, deadline, timeout)?;
    handing.kept = true;
    Ok(pid)
}

/// A handover this daemon can still take back. Dropped unkept, on an error
/// or a panic alike, it kills the new daemon and starts again whatever this
/// one stopped. The new daemon never read a terminal, accepted a connection
/// or signalled anything before this one let go, and this one still holds
/// every master: ending it loses no shell.
struct Handing<'a> {
    core: &'a Arc<Core>,
    host: &'a Host,
    timeout: Duration,
    /// Closed only once the new daemon is known dead or has been let go: the
    /// new daemon reads this end closing as this daemon's death and adopts
    /// every session it holds, so it must never see it while this daemon
    /// still serves them.
    channel: ManuallyDrop<UnixStream>,
    child: DaemonChild,
    paused: Paused,
    kept: bool,
}

impl Drop for Handing<'_> {
    fn drop(&mut self) {
        let closable = self.kept
            || match self.child.kill() {
                // Only a reaped child is past running another instruction.
                Ok(()) => match self.child.wait() {
                    Ok(_) => true,
                    Err(e) => {
                        log!("hylla-sessions: reaping the new daemon: {e}");
                        false
                    }
                },
                // Not waited on: a child still running would never end.
                Err(e) => {
                    log!("hylla-sessions: stopping the new daemon: {e}");
                    false
                }
            };
        if closable {
            // SAFETY: dropped once, here, and never used after.
            unsafe { ManuallyDrop::drop(&mut self.channel) };
        } else {
            // A new daemon that may still run keeps waiting on an open
            // channel, and times out or waits on its own; a closed one would
            // tell it to adopt sessions this daemon goes on serving.
            log!(
                "hylla-sessions: pid {} may still be running; its channel stays open",
                self.child.id()
            );
        }
        if !self.kept {
            self.paused.undo(self.core, self.host, self.timeout);
        }
    }
}

/// What the old daemon stopped, so a rollback starts exactly that again.
#[derive(Default)]
struct Paused {
    accept: bool,
    frozen: bool,
    readers: Vec<Arc<Session>>,
    moved: bool,
}

impl Paused {
    fn undo(&mut self, core: &Arc<Core>, host: &Host, timeout: Duration) {
        if self.moved {
            // A moved client reattaches here; its session stays held until
            // it does, so it resumes with nothing missing.
            core.release_held_at(Instant::now() + timeout);
        }
        for session in self.readers.drain(..) {
            session.reader.resume();
        }
        if self.frozen {
            core.frozen.store(false, Ordering::Release);
        }
        if self.accept {
            host.accept.resume();
        }
    }
}

fn run_give(
    core: &Arc<Core>,
    host: &Host,
    handing: &mut Handing<'_>,
    deadline: Instant,
    timeout: Duration,
) -> Result<u32, String> {
    let channel: &UnixStream = &handing.channel;
    let child = &mut handing.child;
    let paused = &mut handing.paused;
    let ready = read_step(channel, deadline, child)?;
    let Step::Ready { versions, pid, .. } = ready else {
        return Err(unexpected("ready", &ready));
    };
    let version = written_version();
    let writes_version_1 = version == 1;
    if !versions.contains(&version) {
        let reason = format!(
            "the new terminal service reads handover versions {versions:?}; this one writes \
             only {version}"
        );
        send(
            channel,
            &Step::Abort {
                reason: reason.clone(),
            },
            deadline,
        )?;
        return Err(reason);
    }

    // Connections from here on wait in the kernel's queue for whichever
    // daemon serves next; none is lost.
    host.accept.pause();
    paused.accept = true;
    if !host.accept.wait_parked(deadline) {
        return Err("the old terminal service did not stop taking connections in time".into());
    }
    // No terminal opens or closes past this point without being carried.
    {
        let _map = lock(&core.sessions);
        core.frozen.store(true, Ordering::Release);
        paused.frozen = true;
    }
    let sessions: Vec<(String, Arc<Session>)> = {
        let mut all: Vec<_> = lock(&core.sessions)
            .iter()
            .map(|(n, s)| (n.clone(), s.clone()))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    // Watched before the readers pause: a shell that ends while its output
    // is not being read cannot finish ending, since the kernel drains a
    // session leader's terminal first. So every exit before the watch
    // completes here and is known, and every one after it reaches the new
    // daemon.
    let running: Vec<u32> = sessions
        .iter()
        .filter(|(_, s)| lock(&s.sink).exited.is_none())
        .map(|(_, s)| s.pid)
        .collect();
    send(
        channel,
        &Step::Watch {
            version,
            pids: running,
        },
        deadline,
    )?;
    let watching = read_step(channel, deadline, child)?;
    let Step::Watching { failed } = watching else {
        return Err(unexpected("watching", &watching));
    };
    // Gone before the new daemon could watch it: its status must travel with
    // it, and the waiter here posts it promptly.
    for (pid, errno) in &failed {
        if *errno != libc::ESRCH {
            log!(
                "hylla-sessions: the new daemon cannot watch pid {pid} (errno {errno}); its \
                 exit will have no code"
            );
            continue;
        }
        if let Some((_, session)) = sessions.iter().find(|(_, s)| s.pid == *pid) {
            while session.known_exit(&core.board).is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
        }
    }

    for (_, session) in &sessions {
        session.reader.pause();
        paused.readers.push(session.clone());
    }
    for (name, session) in &sessions {
        if !session.reader.wait_parked(deadline) {
            return Err(format!("{name}'s output reader did not pause in time"));
        }
    }
    let mut moved = HashMap::new();
    for (name, session) in &sessions {
        let wait = deadline.saturating_duration_since(Instant::now()) + timeout;
        if let Some(offset) = core.move_client(session, wait) {
            moved.insert(name.clone(), offset);
            paused.moved = true;
        }
    }
    // A client too busy to answer within the write bound is cut off like any
    // client that stops reading; it follows on its next read, from the
    // `Moving` already in its queue.
    core.wait_moved(deadline.min(Instant::now() + core.timeouts.client_write));

    let mut carried = Vec::with_capacity(sessions.len());
    let mut rings = Vec::with_capacity(sessions.len());
    for (name, session) in &sessions {
        let mut sink = lock(&session.sink);
        if fault(PANIC_ONCE) && !PANICKED_ONCE.swap(true, Ordering::AcqRel) {
            // Every terminal is paused and every client told to move, and the
            // panic poisons this session's lock: the rollback must undo it all.
            panic!("a test fault panicked the handover while it carried {name}");
        }
        let bytes = sink.ring.contents().to_vec();
        carried.push(Carried {
            name: name.clone(),
            pid: session.pid,
            ring_cap: sink.ring.cap(),
            truncated: sink.ring.truncated(),
            written: sink.ring.written(),
            ring_len: bytes.len() as u64,
            front: sink.ring.front().header(),
            exited: sink.exited,
            status: sink
                .exited
                .is_none()
                .then(|| session.known_exit(&core.board))
                .flatten(),
            closed: session.closed.load(Ordering::Acquire),
            moved: moved.get(name).copied(),
            about: {
                let mut about = lock(&session.about).clone();
                if writes_version_1 {
                    about.unplace();
                }
                about
            },
            output_ms: session.output_ms.load(Ordering::Relaxed),
            sizes: sink.ring.sizes(),
            // Read last, as close to the manifest as it can be.
            token: session
                .carried_token()
                .map(|words| serde_json::Value::from(words.to_vec())),
        });
        rings.push(bytes);
    }
    send(
        channel,
        &Step::Manifest {
            socket: host.socket.clone(),
            sessions: carried,
            closed: lock(&core.closed).iter().cloned().collect(),
        },
        deadline,
    )?;
    for ring in &rings {
        for chunk in ring.chunks(proto::REPLAY_CHUNK) {
            write(channel, Tag::Replay, chunk, deadline)?;
        }
    }
    drop(rings);
    if fault("old-dies-before-fds") {
        die();
    }
    // From version 3 the listener is already in the new daemon: a socket in
    // a message this daemon may die before it is received is one the kernel
    // can mark unable to receive.
    let mut fds = if version >= LISTENER_INHERITED_FROM {
        vec![host.lock.as_raw_fd()]
    } else {
        vec![host.listener.as_raw_fd(), host.lock.as_raw_fd()]
    };
    fds.extend(sessions.iter().map(|(_, s)| s.control.as_raw_fd()));
    for (i, batch) in fds.chunks(FDS_PER_MESSAGE).enumerate() {
        if i == 1 && fault("old-dies-between-fd-batches") {
            die();
        }
        send(channel, &Step::Fds { count: batch.len() }, deadline)?;
        send_fds(channel, batch, deadline)
            .map_err(|e| format!("passing terminals to the new terminal service: {e}"))?;
    }
    if fault("old-dies-after-fds") {
        die();
    }
    let restored = read_step(channel, deadline, child)?;
    if !matches!(restored, Step::Restored) {
        return Err(unexpected("restored", &restored));
    }
    if fault("old-dies-after-restored") {
        die();
    }
    send(channel, &Step::Commit, deadline)?;
    if fault("old-dies-after-commit") {
        die();
    }
    // Until the new daemon says it owns everything, this one keeps its
    // copies: a new daemon that dies here is rolled back, not trusted. It has
    // read no terminal yet, so the rollback loses no output.
    let owned = read_step(channel, deadline, child)?;
    if !matches!(owned, Step::Owned) {
        return Err(unexpected("owned", &owned));
    }
    if fault("old-dies-after-owned") {
        die();
    }
    if fault("old-rolls-back-after-owned") {
        // Long enough for a new daemon that read before it was let go to
        // take output this rollback would then lose.
        thread::sleep(Duration::from_millis(300));
        return Err("a test fault rolled back after the new daemon owned everything".into());
    }
    if fault("old-rolls-back-past-the-deadline") {
        // Past the new daemon's own deadline, which comes a moment after
        // this one's: it must go on waiting rather than start reading.
        thread::sleep(deadline.saturating_duration_since(Instant::now()) + Duration::from_secs(1));
        return Err("a test fault rolled back past the handover's deadline".into());
    }
    if fault("wait-before-released") {
        thread::sleep(Duration::from_millis(300));
    }
    // Its own bound: an answer that came at the deadline still needs this.
    // The new daemon holds its end open until it hears this, unless it dies,
    // so a send that fails means it is dead and read nothing; exiting now as
    // if it had worked would take every shell down with both daemons, while
    // rolling back loses nothing.
    send(channel, &Step::Released, Instant::now() + timeout).map_err(|e| {
        format!(
            "the new terminal service died before it could start reading ({}); every \
             session stays here",
            String::from(e)
        )
    })?;
    // The new daemon reads every terminal from here, and a rollback would
    // kill it and lose what it read: nothing after this send may fail or
    // panic.
    if fault("old-dies-after-released") {
        die();
    }
    log!("hylla-sessions: pid {pid} owns every session now");
    Ok(pid)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn unexpected(wanted: &str, got: &Step) -> String {
    match got {
        Step::Abort { reason } => format!("the new terminal service gave up: {reason}"),
        other => format!("the new terminal service sent {other:?} where {wanted} was due"),
    }
}

/// Starts `relaunch import` with the child end of a fresh socket pair on
/// [`CHANNEL_FD`], a copy of `listener` on [`LISTENER_FD`] when given, an
/// empty environment, and this daemon's stderr, through the one daemon start,
/// so on macOS it answers for itself.
fn spawn_new(
    relaunch: &[std::ffi::OsString],
    timeout_ms: u64,
    [client_write, open, input]: [u64; 3],
    listener: Option<&UnixListener>,
) -> io::Result<(UnixStream, DaemonChild)> {
    let (program, prefix) = relaunch
        .split_first()
        .ok_or_else(|| io::Error::other("no program to start"))?;
    let (ours, theirs) = {
        let _opening = crate::pty::opening();
        let (ours, theirs) = UnixStream::pair()?;
        crate::pty::close_on_exec(&ours)?;
        crate::pty::close_on_exec(&theirs)?;
        (ours, theirs)
    };
    let mut cmd = DaemonCommand::new(program)
        .args(prefix)
        .arg("import")
        .args(["--channel-fd", &CHANNEL_FD.to_string()])
        .args(["--timeout-ms", &timeout_ms.to_string()])
        .args(["--client-write-timeout-ms", &client_write.to_string()])
        .args(["--open-timeout-ms", &open.to_string()])
        .args(["--input-timeout-ms", &input.to_string()])
        .env_clear()
        .place(theirs, CHANNEL_FD);
    if let Some(listener) = listener {
        // A close-on-exec copy, so no other child of this daemon gets it; the
        // start places it open across the new daemon's exec.
        cmd = cmd.place(listener.try_clone()?, LISTENER_FD);
    }
    // An instrumented build's successor writes its coverage where this one
    // does, never into its working directory.
    if let Some(profile) = hylla_config::sessions_env::llvm_profile_file() {
        cmd = cmd.env(hylla_config::sessions_env::LLVM_PROFILE_FILE, profile);
    }
    #[cfg(debug_assertions)]
    if let Some(point) = hylla_config::sessions_env::sessions_test_faults() {
        cmd = cmd.env(FAULT_ENV, point);
    }
    // A debug build that holds a test's lifetime channel hands it on.
    #[cfg(debug_assertions)]
    if crate::fixture::adopted() {
        cmd = cmd.place(crate::fixture::lifetime()?, crate::fixture::LIFETIME_FD);
    }
    let child = cmd.spawn()?;
    if let Some(why) = child.not_disclaimed() {
        log!(
            "hylla-sessions: pid {} and the programs in its terminals answer to this daemon's responsible process: {why}",
            child.id()
        );
    }
    Ok((ours, child))
}

#[cfg(debug_assertions)]
fn mark_step(action: &str, step: &Step) {
    let name = match step {
        Step::Ready { .. } => "Ready",
        Step::Watch { .. } => "Watch",
        Step::Watching { .. } => "Watching",
        Step::Manifest { .. } => "Manifest",
        Step::Fds { .. } => "Fds",
        Step::Restored => "Restored",
        Step::Commit => "Commit",
        Step::Owned => "Owned",
        Step::Released => "Released",
        Step::Abort { .. } => "Abort",
    };
    crate::fixture::mark(&format!("{action} {name}"));
}

fn send(channel: &UnixStream, step: &Step, deadline: Instant) -> Result<(), ChannelError> {
    #[cfg(debug_assertions)]
    mark_step("sending", step);
    let body = serde_json::to_vec(step)
        .map_err(|e| ChannelError::Failed(format!("encoding {step:?}: {e}")))?;
    write(channel, Tag::Step, &body, deadline)
}

fn write(
    channel: &UnixStream,
    tag: Tag,
    payload: &[u8],
    deadline: Instant,
) -> Result<(), ChannelError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ChannelError::Failed("the handover ran out of time".into()));
    }
    let mut stream = channel;
    proto::unless_peer_closed(stream.set_write_timeout(Some(left)))
        .map_err(|e| ChannelError::Failed(format!("the handover channel: {e}")))?;
    proto::write_frame(&mut stream, tag, payload).map_err(|e| {
        let why = format!("writing to the other terminal service: {e}");
        match e {
            ProtoError::Io(e) if gone(&e) => ChannelError::Gone(why),
            _ => ChannelError::Failed(why),
        }
    })
}

/// The next step, within `deadline`. With `child`, a new daemon that exits
/// is reported as that, not as a silent channel.
fn read_step(
    channel: &UnixStream,
    deadline: Instant,
    child: &mut DaemonChild,
) -> Result<Step, String> {
    match read_step_raw(channel, deadline) {
        Ok(step) => Ok(step),
        Err(e) => {
            // A process's descriptors close a moment before its exit can be
            // read, so a channel that closed waits briefly for the exit that
            // closed it: the reason names how it ended. Only briefly: a child
            // that closed its channel yet lives sends nothing more, and every
            // terminal here stays paused while this waits.
            if matches!(e, ChannelError::Gone(_)) {
                let until = deadline.min(Instant::now() + EXIT_AFTER_CLOSE);
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
                    thread::sleep(Duration::from_millis(2));
                }
            }
            let e = String::from(e);
            match child.try_wait() {
                Ok(Some(status)) => Err(format!("the new terminal service exited ({status}): {e}")),
                _ => Err(e),
            }
        }
    }
}

fn read_step_raw(channel: &UnixStream, deadline: Instant) -> Result<Step, ChannelError> {
    let mut reader = crate::daemon::Deadline {
        stream: channel,
        at: deadline,
    };
    let failed = ChannelError::Failed;
    #[cfg(debug_assertions)]
    crate::fixture::mark("waiting for peer step");
    match proto::read_frame(&mut reader) {
        Ok(Some((Tag::Step, body))) => {
            let step = proto::parse(Tag::Step, &body).map_err(|e| failed(e.to_string()))?;
            #[cfg(debug_assertions)]
            mark_step("received", &step);
            Ok(step)
        }
        Ok(Some((tag, _))) => Err(failed(format!(
            "a {tag:?} frame where a handover step was due"
        ))),
        Ok(None) => Err(ChannelError::Gone(
            "the other terminal service closed the channel".into(),
        )),
        Err(ProtoError::Io(e))
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            Err(failed("the handover ran out of time".into()))
        }
        Err(e) => {
            let why = format!("reading from the other terminal service: {e}");
            match e {
                ProtoError::Truncated => Err(ChannelError::Gone(why)),
                ProtoError::Io(e) if gone(&e) => Err(ChannelError::Gone(why)),
                _ => Err(failed(why)),
            }
        }
    }
}

/// One message carrying `fds`, with a single byte of payload.
pub(crate) fn send_fds(channel: &UnixStream, fds: &[RawFd], deadline: Instant) -> io::Result<()> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    proto::unless_peer_closed(channel.set_write_timeout(Some(left)))?;
    let bytes = std::mem::size_of_val(fds);
    // SAFETY: CMSG_SPACE and CMSG_LEN only compute sizes.
    let (space, len) = unsafe {
        (
            libc::CMSG_SPACE(bytes as libc::c_uint) as usize,
            libc::CMSG_LEN(bytes as libc::c_uint),
        )
    };
    // u64 words, so the control buffer is aligned for a cmsghdr.
    let mut control = vec![0u64; space.div_ceil(8)];
    let payload = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: payload.as_ptr().cast_mut().cast(),
        iov_len: 1,
    };
    // SAFETY: an all-zero msghdr is valid; every pointer set below is to a
    // live local that outlives the sendmsg call.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = len as _;
        std::ptr::copy_nonoverlapping(
            fds.as_ptr(),
            libc::CMSG_DATA(cmsg).cast::<RawFd>(),
            fds.len(),
        );
        loop {
            let n = libc::sendmsg(channel.as_raw_fd(), &msg, 0);
            if n == 1 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            if n == -1 && e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(if n == -1 {
                e
            } else {
                io::Error::other("the descriptors were not sent")
            });
        }
    }
}

/// Exactly `count` descriptors from one message, each close-on-exec at
/// once. A message the kernel had to cut short (`MSG_CTRUNC`) is refused
/// whole: its missing descriptors were closed, and a short set would carry
/// terminals with nothing behind them.
pub(crate) fn recv_fds(
    channel: &UnixStream,
    count: usize,
    deadline: Instant,
) -> io::Result<Vec<OwnedFd>> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    // The descriptors are read even from a channel whose sender has since
    // closed it: they arrived before the close.
    proto::unless_peer_closed(channel.set_read_timeout(Some(left)))?;
    let bytes = count * std::mem::size_of::<RawFd>();
    // SAFETY: CMSG_SPACE only computes a size.
    let space = unsafe { libc::CMSG_SPACE(bytes as libc::c_uint) } as usize;
    let mut control = vec![0u64; space.div_ceil(8)];
    let mut payload = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: payload.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let _opening = crate::pty::opening();
    let mut got = Vec::with_capacity(count);
    // SAFETY: an all-zero msghdr is valid; every pointer is to a live local
    // that outlives the recvmsg call, and each descriptor the kernel hands
    // over is owned from here on.
    let flags = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        let n = loop {
            let n = libc::recvmsg(channel.as_raw_fd(), &mut msg, 0);
            if n == -1 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break n;
        };
        if n == -1 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the channel closed before the descriptors came",
            ));
        }
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(cmsg).cast::<RawFd>();
                let header = libc::CMSG_LEN(0) as usize;
                let n = ((*cmsg).cmsg_len as usize).saturating_sub(header)
                    / std::mem::size_of::<RawFd>();
                for i in 0..n {
                    got.push(OwnedFd::from_raw_fd(data.add(i).read_unaligned()));
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
        msg.msg_flags
    };
    for fd in &got {
        crate::pty::close_on_exec(fd)?;
    }
    if flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::other(
            "the kernel cut the descriptor message short",
        ));
    }
    if got.len() != count {
        return Err(io::Error::other(format!(
            "{} descriptors arrived where {count} were sent",
            got.len()
        )));
    }
    Ok(got)
}

/// What the new daemon is started with.
pub struct Import {
    pub channel: OwnedFd,
    pub timeout: Duration,
    pub client_write_timeout: Duration,
    pub open_timeout: Duration,
    pub input_timeout: Duration,
    pub relaunch: Vec<std::ffi::OsString>,
}

/// The new daemon's side: takes every session over, then returns the daemon
/// to serve them. A failure while the old daemon lives returns having read
/// no terminal, and the old daemon keeps everything; the old daemon's death
/// once terminals have arrived leaves this one serving them.
pub fn take(import: Import) -> Result<(Daemon, PathBuf), DaemonError> {
    let Import {
        channel,
        timeout,
        client_write_timeout,
        open_timeout,
        input_timeout,
        relaunch,
    } = import;
    let timeouts = Timeouts::checked(client_write_timeout, open_timeout, input_timeout)?;
    let channel = UnixStream::from(channel);
    let deadline = Instant::now() + timeout;
    fn fail(e: impl Into<String>) -> DaemonError {
        DaemonError::Import(e.into())
    }
    if fault("exit-at-start") {
        std::process::exit(3);
    }
    // SAFETY: getppid takes no arguments and cannot fail.
    let parent = unsafe { libc::getppid() };
    let versions = if fault("unknown-version") {
        vec![HANDOVER_VERSION + 1000]
    } else if fault("reads-only-version-1") {
        // Stands in for the build before places, which reads nothing newer.
        vec![1]
    } else if fault("reads-up-to-version-2") {
        // Stands in for the build before the inherited listener.
        vec![2, 1]
    } else {
        HANDOVER_READS.to_vec()
    };
    let watcher = match Watcher::new() {
        Ok(w) => w,
        Err(e) => {
            let reason = format!("this system cannot watch adopted shells: {e}");
            // The old daemon rolls back on this or on the channel closing.
            let _ = send(
                &channel,
                &Step::Abort {
                    reason: reason.clone(),
                },
                deadline,
            );
            return Err(fail(reason));
        }
    };
    send(
        &channel,
        &Step::Ready {
            versions,
            protocol: PROTOCOL,
            pid: std::process::id(),
        },
        deadline,
    )
    .map_err(fail)?;
    if fault("hang-after-ready") {
        loop {
            thread::sleep(Duration::from_secs(3600));
        }
    }
    let watch = read_step_raw(&channel, deadline).map_err(fail)?;
    let Step::Watch { version, pids } = watch else {
        return Err(fail(unexpected("watch", &watch)));
    };
    if !HANDOVER_READS.contains(&version) {
        return Err(fail(format!("asked to read handover version {version}")));
    }
    // Taken before anything in this process can fork, so no shell inherits it.
    let inherited = if version >= LISTENER_INHERITED_FROM {
        Some(inherited_listener().map_err(|e| {
            fail(format!(
                "the listening socket the old daemon placed on descriptor {LISTENER_FD}: {e}"
            ))
        })?)
    } else {
        None
    };
    let host_count = host_fds(version);
    if fault("slow-watch") {
        // Room for a shell to exit between the old daemon's count and the
        // watch, the window its status must still cross.
        thread::sleep(Duration::from_millis(600));
    }
    if fault("watch-once-gone") {
        // Watches only once the kernel reports each shell gone, so every
        // watch meets a shell that ended and is not yet reaped.
        for &pid in &pids {
            while Instant::now() < deadline
                && Watcher::new().is_ok_and(|probe| probe.watch(pid) != Err(libc::ESRCH))
            {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
    let failed: Vec<(u32, i32)> = pids
        .iter()
        .filter_map(|&pid| watcher.watch(pid).err().map(|errno| (pid, errno)))
        .collect();
    send(
        &channel,
        &Step::Watching {
            failed: failed.clone(),
        },
        deadline,
    )
    .map_err(fail)?;
    let manifest = read_step_raw(&channel, deadline).map_err(fail)?;
    let Step::Manifest {
        socket,
        sessions,
        closed,
    } = manifest
    else {
        return Err(fail(unexpected("manifest", &manifest)));
    };
    let mut rings = Vec::with_capacity(sessions.len());
    for carried in &sessions {
        rings.push(read_ring(&channel, carried.ring_len, deadline).map_err(fail)?);
    }
    // WHY the new daemon adopts on the old one's death from the first batch
    // of descriptors on, and never before: the old daemon closes its end of
    // the channel only by dying, by letting this daemon go, or by rolling
    // back, and it kills this daemon, and reaps it, before a rollback closes
    // anything. So a channel that closes while this daemon lives means the
    // old daemon is dead and can serve nothing again. From the first batch,
    // this daemon holds the socket's lock and terminals; exiting then
    // would hang up every shell whose master arrived, with nobody left to
    // hold them. Before it, it holds no terminal and only its copy of the
    // listener, which the old daemon held too: the old daemon's death ends
    // its shells exactly as it would with no handover under way, and this
    // daemon exits. A death between batches leaves the
    // shells whose masters had not arrived already hung up, so only the
    // arrived ones are kept.
    if fault(GC_BEFORE_FDS_RECV) {
        collect_once_parent_died(parent, deadline);
    }
    let mut old_gone: Option<String> = None;
    let want = host_count + sessions.len();
    let mut fds: Vec<OwnedFd> = Vec::with_capacity(want);
    while fds.len() < want {
        let step = match read_step_raw(&channel, deadline) {
            Ok(step) => step,
            Err(ChannelError::Gone(why)) if fds.len() >= host_count => {
                old_gone = Some(why);
                break;
            }
            Err(e) => return Err(fail(e)),
        };
        let Step::Fds { count } = step else {
            return Err(fail(unexpected("fds", &step)));
        };
        if count == 0 || fds.len() + count > want {
            return Err(fail(format!("a batch of {count} descriptors does not fit")));
        }
        // Room for one fewer than sent makes the kernel cut the message.
        let room = if fault("cut-fds") { count - 1 } else { count };
        match recv_fds(&channel, room, deadline) {
            Ok(batch) => fds.extend(batch),
            Err(e) if gone(&e) && fds.len() >= host_count => {
                old_gone = Some(e.to_string());
                break;
            }
            Err(e) => return Err(fail(e.to_string())),
        }
    }
    let mut fds = fds.into_iter();
    let listener = inherited.or_else(|| fds.next());
    let (Some(listener), Some(lock_fd)) = (listener, fds.next()) else {
        return Err(fail("the socket and its lock did not arrive"));
    };
    let mut listener = UnixListener::from(listener);
    // WHY a marked listener is always bound anew, never refused: the kernel
    // marks one only when no process outside a message holds it, so the old
    // daemon is dead or dying, and its listener is this same socket. Exiting
    // here would hang up every terminal that arrived, with nobody to serve.
    match judge_listener(listener.as_raw_fd(), &socket_state::read) {
        Listening::Serve => {}
        Listening::BindAnew(why) => {
            log!("hylla-sessions: {why}; binding {} anew", socket.display());
            match bind_anew(&socket) {
                Ok(fresh) => listener = fresh,
                Err(e) => log!(
                    "hylla-sessions: binding {} anew failed ({e}); this daemon has no \
                     socket a client can reach, and keeps every session handed over",
                    socket.display()
                ),
            }
        }
    }
    let host = Host::new(
        socket.clone(),
        listener,
        File::from(lock_fd),
        Some(relaunch),
    )
    .map_err(|e| fail(format!("the socket that arrived: {e}")))?;
    let core = Arc::new(Core::new(timeouts, Some(host)));
    lock(&core.closed).extend(closed);
    let unwatched: HashMap<u32, i32> = failed.into_iter().collect();
    let mut built = Vec::with_capacity(sessions.len());
    for (carried, ring) in sessions.into_iter().zip(rings) {
        let Some(master) = fds.next() else {
            log!(
                "hylla-sessions: {}: the old daemon died before its terminal arrived; pid {} \
                 was hung up with it",
                carried.name,
                carried.pid
            );
            continue;
        };
        // A probe made here is moved into its session at once, so an import
        // that fails after it drops it with the session, closing its queue.
        let source = match (carried.status, unwatched.get(&carried.pid)) {
            (Some(status), _) => {
                core.board.post(carried.pid, status);
                ExitSource::Watched(None)
            }
            (None, Some(_)) if carried.exited.is_none() => ExitSource::Unwatched,
            (None, _) if carried.exited.is_none() => ExitSource::Watched(owner_of(&carried)),
            _ => ExitSource::Watched(None),
        };
        let mut front = Modes::default();
        front.feed(&carried.front);
        let mut ring = Ring::restore(
            carried.ring_cap,
            carried.truncated,
            carried.written,
            ring,
            front,
        );
        ring.restore_sizes(carried.sizes);
        let (session, output) = Session::new(
            carried.pid,
            carried.about,
            File::from(master),
            ring,
            source,
            carried.exited,
        )
        .map_err(|e| fail(format!("{}: {e}", carried.name)))?;
        session.closed.store(carried.closed, Ordering::Release);
        session
            .output_ms
            .store(carried.output_ms, Ordering::Relaxed);
        if carried.moved.is_some() {
            session.reader.hold();
        }
        lock(&core.sessions).insert(carried.name.clone(), session.clone());
        built.push((carried.name, session, output));
    }
    // Before any client is served: a version 1 record placed nothing, and a session its
    // old daemon still kept hidden has no place yet. Every one is listed at once here.
    crate::daemon::settle_places(&core.sessions);
    if fault("slow-before-restored") {
        // Long enough for an old daemon that dies after the descriptors to
        // be gone before this one next touches the channel.
        thread::sleep(Duration::from_millis(300));
    }
    if old_gone.is_none() {
        match send(&channel, &Step::Restored, deadline) {
            Ok(()) => {}
            Err(ChannelError::Gone(why)) => old_gone = Some(why),
            Err(e) => return Err(fail(e)),
        }
    }
    if fault("exit-after-restored") {
        std::process::exit(3);
    }
    if old_gone.is_none() {
        match read_step_raw(&channel, deadline) {
            Ok(Step::Commit) => {}
            Ok(other) => return Err(fail(unexpected("commit", &other))),
            Err(ChannelError::Gone(why)) => old_gone = Some(why),
            Err(e) => return Err(fail(e)),
        }
    }
    if let Some(why) = old_gone {
        log!(
            "hylla-sessions: the old daemon died mid-handover ({why}); keeping every session \
             it handed over"
        );
    } else {
        if fault("exit-after-commit") {
            std::process::exit(3);
        }
        if fault("exit-before-owned") {
            // Where the output a shell prints meanwhile would be lost, had
            // this daemon started reading before the old one let go.
            thread::sleep(Duration::from_millis(300));
            std::process::exit(3);
        }
        if fault("wait-before-owned") {
            thread::sleep(Duration::from_millis(300));
        }
        // Committed. The order below keeps both deaths safe: the old daemon
        // rolls back if it never hears `Owned`, and a rollback kills this
        // daemon, so any byte this one had read from a terminal by then would
        // be lost with it. So it reads nothing until the old one has heard
        // `Owned` and said so, or is gone, which is final either way. An
        // `Owned` it cannot deliver means the old daemon died, and exiting
        // too would hang up every shell.
        if let Err(e) = send(&channel, &Step::Owned, deadline) {
            log!(
                "hylla-sessions: telling the old daemon every session is here: {}; carrying on",
                String::from(e)
            );
        }
        if fault("new-dies-after-owned") {
            die();
        }
        await_release(&channel, deadline, timeout).map_err(fail)?;
    }
    let board = core.board.clone();
    if let Err(e) = watcher.run(board) {
        log!("hylla-sessions: cannot watch adopted shells: {e}; their exits will have no code");
    }
    for (name, session, output) in built {
        if lock(&session.sink).exited.is_some() {
            continue;
        }
        match start_reader(&session, output) {
            Ok(reader) => {
                if let Err((e, _)) = start_waiter(&core, &name, &session, reader, Waiter::Adopted) {
                    log!("hylla-sessions: {name}: cannot start its exit waiter: {e}");
                }
            }
            Err(e) => log!("hylla-sessions: {name}: cannot start its output reader: {e}"),
        }
    }
    core.release_held_at(Instant::now() + timeout);
    if fault("slow-accept") {
        // Output keeps coming while moved clients wait to be served.
        thread::sleep(Duration::from_millis(500));
    }
    Ok((Daemon::from_core(core), socket))
}

/// The listening socket the old daemon placed on [`LISTENER_FD`], made
/// close-on-exec at once. Refused, and left alone, when that descriptor is
/// not an open socket.
fn inherited_listener() -> io::Result<OwnedFd> {
    // SAFETY: an all-zero stat is a valid value of a plain C struct.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fstat writes only into the live local it is given.
    if unsafe { libc::fstat(LISTENER_FD, &mut stat) } == -1 {
        return Err(io::Error::last_os_error());
    }
    if stat.st_mode & libc::S_IFMT != libc::S_IFSOCK {
        return Err(io::Error::other("it is not a socket"));
    }
    // SAFETY: the old daemon placed this socket on this descriptor for this
    // process alone, and nothing here opened or owns it.
    let fd = unsafe { OwnedFd::from_raw_fd(LISTENER_FD) };
    crate::pty::close_on_exec(&fd)?;
    Ok(fd)
}

/// What a take-over does with the listener it holds.
#[derive(Debug, PartialEq, Eq)]
enum Listening {
    Serve,
    /// Unable to receive: no process outside a message held it, so the old
    /// daemon is gone or going, and this daemon, holding the socket's lock,
    /// binds the socket again.
    BindAnew(String),
}

/// Judges the listener on `fd` by its kernel state, as `read` gives it. A
/// listener marked "cannot receive more" passes that mark to every
/// connection made to it, which then reads the end of the file at once. A
/// state the system does not give, or cannot read, is served as before.
fn judge_listener(
    fd: RawFd,
    read: &dyn Fn(RawFd) -> Option<Result<SocketState, i32>>,
) -> Listening {
    let Some(Ok(state)) = read(fd) else {
        return Listening::Serve;
    };
    if state.state & socket_state::CANT_RECEIVE == 0 {
        return Listening::Serve;
    }
    Listening::BindAnew(format!(
        "the listening socket arrived unable to receive (state {})",
        state.words()
    ))
}

/// A fresh listener on `socket` in place of the socket there, readable and
/// writable by this user alone, as [`Daemon::bind`] makes one. Refused, and
/// the file left alone, when `socket` names something other than a socket.
/// Only the holder of the socket's lock may call it.
fn bind_anew(socket: &Path) -> io::Result<UnixListener> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    match std::fs::symlink_metadata(socket) {
        Ok(meta) if !meta.file_type().is_socket() => {
            return Err(io::Error::other(
                DaemonError::NotASocket(socket.to_path_buf()).to_string(),
            ));
        }
        Ok(_) => std::fs::remove_file(socket)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// For [`GC_BEFORE_FDS_RECV`]: waits until `parent`, the old daemon, has
/// died, then until the kernel's collector of descriptors in flight has run,
/// before any descriptor is received. A probe listener whose only reference
/// is in flight reads marked once a pass has run, and that pass marked the
/// listener in flight to this daemon too. Where the system gives no state,
/// the collector is given a fixed time instead.
fn collect_once_parent_died(parent: libc::pid_t, deadline: Instant) {
    // A hang guard, far above the few milliseconds a pass takes.
    const HANG_GUARD: Duration = Duration::from_secs(30);
    // SAFETY: getppid takes no arguments and cannot fail.
    while unsafe { libc::getppid() } == parent && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    let marked = |fd: &OwnedFd| match socket_state::read(fd.as_raw_fd()) {
        Some(Ok(state)) => Some(state.state & socket_state::CANT_RECEIVE != 0),
        _ => None,
    };
    let probe = || -> io::Result<(OwnedFd, UnixStream, UnixStream)> {
        let path = std::env::temp_dir().join(format!("hylla-gc-probe-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::fs::remove_file(&path)?;
        let (sender, receiver) = UnixStream::pair()?;
        Ok((OwnedFd::from(listener), sender, receiver))
    };
    let probed = probe().ok().filter(|(held, ..)| marked(held).is_some());
    let Some((mut held, sender, receiver)) = probed else {
        // Closing a unix socket queues the collector.
        drop(UnixStream::pair());
        thread::sleep(Duration::from_millis(200));
        return;
    };
    let guard = Instant::now() + HANG_GUARD;
    loop {
        if marked(&held) != Some(false) {
            return;
        }
        if Instant::now() > guard {
            log!("hylla-sessions: the collector never marked the probe listener");
            return;
        }
        if send_fds(&sender, &[held.as_raw_fd()], guard).is_err() {
            return;
        }
        drop(held);
        // Closing a unix socket queues the collector.
        drop(UnixStream::pair());
        thread::sleep(Duration::from_millis(5));
        held = match recv_fds(&receiver, 1, guard) {
            Ok(mut got) if got.len() == 1 => got.remove(0),
            _ => return,
        };
    }
}

/// Returns once the old daemon can no longer roll back: it said `Released`,
/// or its end of the channel closed, which it does only once it has decided,
/// having killed this daemon first if it rolls back. Past `deadline` it keeps
/// waiting: the old daemon's own deadline came first, so it is deciding now,
/// and reading before it has would risk the very loss this wait prevents.
fn await_release(channel: &UnixStream, deadline: Instant, timeout: Duration) -> Result<(), String> {
    let mut at = deadline;
    loop {
        let mut reader = crate::daemon::Deadline {
            stream: channel,
            at,
        };
        match proto::read_frame(&mut reader) {
            Ok(Some((Tag::Step, body))) => {
                return match proto::parse::<Step>(Tag::Step, &body) {
                    Ok(Step::Released) => Ok(()),
                    Ok(other) => Err(unexpected("released", &other)),
                    Err(e) => Err(e.to_string()),
                };
            }
            Ok(Some((tag, _))) => {
                return Err(format!("a {tag:?} frame where a handover step was due"));
            }
            Err(ProtoError::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                log!("hylla-sessions: the old daemon has not let go yet; still waiting");
                at = Instant::now() + timeout;
            }
            // Ended, cut off mid-frame or reset: the old daemon is gone.
            Ok(None) | Err(ProtoError::Io(_) | ProtoError::Truncated) => return Ok(()),
            Err(e) => return Err(format!("reading from the old terminal service: {e}")),
        }
    }
}

fn read_ring(channel: &UnixStream, len: u64, deadline: Instant) -> Result<Vec<u8>, String> {
    let mut ring = Vec::new();
    while (ring.len() as u64) < len {
        let mut reader = crate::daemon::Deadline {
            stream: channel,
            at: deadline,
        };
        match proto::read_frame(&mut reader) {
            Ok(Some((Tag::Replay, bytes))) => ring.extend(bytes),
            Ok(Some((tag, _))) => return Err(format!("a {tag:?} frame inside a ring")),
            Ok(None) => return Err("the channel closed inside a ring".into()),
            Err(e) => return Err(format!("reading a ring: {e}")),
        }
        if ring.len() as u64 > len {
            return Err(format!("a ring of {len} bytes arrived as {}", ring.len()));
        }
    }
    Ok(ring)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It fails when a session an older daemon hands over, which says
    /// nothing of a space, no longer reads, or when a space is lost on the
    /// way to the new daemon.
    #[test]
    fn a_carried_session_reads_with_or_without_its_space() {
        let older = br#"{"name":"s","pid":7,"ring_cap":1024,"truncated":false,"written":0,"ring_len":0,"exited":null,"status":null,"closed":false,"moved":null,"about":{"name":"main","argv":["/bin/sh"]}}"#;
        let carried: Carried = serde_json::from_slice(older).expect("an older session reads");
        assert_eq!(carried.about.name.as_deref(), Some("main"));
        assert_eq!(carried.about.space, None);

        let mut spaced = carried;
        spaced.about.space = Some("work".into());
        let sent = serde_json::to_vec(&spaced).expect("a session writes");
        let read: Carried = serde_json::from_slice(&sent).expect("it reads back");
        assert_eq!(read.about.space.as_deref(), Some("work"));
        assert_eq!(read.about.name.as_deref(), Some("main"));
    }

    /// It fails when this daemon stops reading version 2 or 1, the records the builds before
    /// write, or writes a version a daemon reading only those would take: such a daemon would
    /// look for the listener in a message that no longer carries it.
    #[test]
    fn this_daemon_writes_version_3_and_reads_3_2_and_1() {
        assert_eq!(HANDOVER_VERSION, 3);
        assert_eq!(HANDOVER_READS, [3, 2, 1]);
        let layouts: Vec<(u32, usize)> = HANDOVER_READS.iter().map(|&v| (v, host_fds(v))).collect();
        assert_eq!(
            layouts,
            [(3, 1), (2, 2), (1, 2)],
            "the descriptors before the terminals"
        );
    }

    /// A listener the kernel marked unable to receive is never served as it is, and never
    /// ends the take-over: the socket is bound anew. Any other state, or none the system
    /// gives, is served. Catches: a take-over that serves a listener whose every new
    /// connection reads the end of the file at once, or that exits holding every terminal.
    #[test]
    fn a_listener_unable_to_receive_is_bound_anew() {
        let state = |state| {
            Some(Ok(SocketState {
                state,
                options: 0x0002,
            }))
        };
        type Read = Option<Result<SocketState, i32>>;
        let cases: [(&str, Read, &str); 5] = [
            ("fresh", state(0x0100), "serve"),
            ("marked", state(0x0120), "bind anew"),
            ("only cannot send", state(0x0110), "serve"),
            ("no state on this system", None, "serve"),
            ("unreadable", Some(Err(libc::EBADF)), "serve"),
        ];
        for (case, read, want) in cases {
            let asked = std::cell::Cell::new(None);
            let fake = |fd: RawFd| {
                asked.set(Some(fd));
                read
            };
            let got = judge_listener(7, &fake);
            assert_eq!(
                asked.get(),
                Some(7),
                "{case}: the listener's descriptor is read"
            );
            let (name, why) = match &got {
                Listening::Serve => ("serve", None),
                Listening::BindAnew(why) => ("bind anew", Some(why)),
            };
            assert_eq!(name, want, "{case}: {got:?}");
            if let Some(why) = why {
                assert!(
                    why.contains("0x0120 (cannot receive more, non-blocking)"),
                    "{case}: {why}"
                );
            }
        }
    }

    /// It fails when a version 1 record, which carries no places, no longer reads, or when its
    /// sessions are not each placed as a tab of their own in the order of the number their id
    /// ends in, whatever order they came in.
    #[test]
    fn a_version_1_record_reads_and_its_sessions_are_placed_by_their_ids_number() {
        let record = |name: &str| {
            format!(
                r#"{{"name":"{name}","pid":7,"ring_cap":1024,"truncated":false,"written":0,"ring_len":0,"front":[],"exited":null,"status":null,"closed":false,"moved":null,"about":{{"name":null,"owner":null,"argv":["/bin/sh"],"started_ms":1700000000000,"space":null}},"output_ms":0,"sizes":[{{"at":0,"cols":80,"rows":24}}]}}"#
            )
        };
        let mut carried: Vec<Carried> = ["desktop-10", "desktop-2", "phone-1", "desktop-3"]
            .into_iter()
            .map(|name| serde_json::from_str(&record(name)).expect("a version 1 record reads"))
            .collect();
        assert!(carried.iter().all(|c| c.about.place().is_none()));
        let mut seats: Vec<(&str, &mut About)> = carried
            .iter_mut()
            .map(|Carried { name, about, .. }| (name.as_str(), about))
            .collect();
        crate::place::settle(&mut seats);
        type Placed<'a> = (&'a str, Option<&'a str>, Option<u64>, Option<u64>);
        let placed: Vec<Placed<'_>> = carried
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.about.tab.as_deref(),
                    c.about.at,
                    c.about.pane,
                )
            })
            .collect();
        assert_eq!(
            placed,
            [
                ("desktop-10", Some("desktop-10"), Some(2), Some(0)),
                ("desktop-2", Some("desktop-2"), Some(0), Some(0)),
                ("phone-1", Some("phone-1"), Some(3), Some(0)),
                ("desktop-3", Some("desktop-3"), Some(1), Some(0)),
            ]
        );
    }

    /// It fails when a version 2 record loses a session's project or places on the way to the
    /// new daemon, or writes them under other keys.
    #[test]
    fn a_version_2_record_round_trips_the_project_and_places() {
        let older = br#"{"name":"s","pid":7,"ring_cap":1024,"truncated":false,"written":0,"ring_len":0,"exited":null,"status":null,"closed":false,"moved":null,"about":{"name":"main","argv":["/bin/sh"]}}"#;
        let mut carried: Carried = serde_json::from_slice(older).expect("a session reads");
        carried.about.project = Some("hylla".into());
        carried.about.space = Some("work".into());
        carried.about.set_place(crate::place::Place {
            tab: "desktop-2".into(),
            at: 3,
            pane: 1,
        });
        let sent = serde_json::to_string(&carried).expect("a session writes");
        for key in [
            r#""project":"hylla""#,
            r#""tab":"desktop-2""#,
            r#""at":3"#,
            r#""pane":1"#,
        ] {
            assert!(sent.contains(key), "{sent}");
        }
        let read: Carried = serde_json::from_str(&sent).expect("it reads back");
        assert_eq!(read.about.project.as_deref(), Some("hylla"));
        assert_eq!(read.about.place(), carried.about.place());
        let mut unplaced = read.about;
        unplaced.unplace();
        assert_eq!(
            (unplaced.project.as_deref(), unplaced.place()),
            (None, None),
            "a version 1 record carries no project and no place"
        );
    }

    /// A new daemon that closes its channel yet goes on running must not
    /// hold the old one, every terminal paused, until the whole handover
    /// deadline: the old daemon cannot serve anyone while it waits.
    #[test]
    fn a_closed_channel_ends_the_wait_while_the_child_lives() {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair");
        let mut child = DaemonCommand::new("/bin/sleep")
            .arg("30")
            .spawn()
            .expect("a child that keeps running");
        drop(theirs);
        let started = Instant::now();
        let got = read_step(&ours, started + Duration::from_secs(20), &mut child);
        let waited = started.elapsed();
        let _ = child.kill(); // ends the stand-in; already gone is fine
        let _ = child.wait(); // reaps it; nothing to report either way
        let e = got.expect_err("a closed channel is a failed step");
        assert!(e.contains("closed the channel"), "{e}");
        assert!(
            waited < Duration::from_secs(5),
            "a closed channel held the handover for {waited:?}"
        );
    }

    const PID: u32 = 4242;

    /// A token as the kernel lays one out: the pid in word 5, the version
    /// in word 7.
    fn token(pid: u32, version: u32) -> [u32; 8] {
        let mut words = [0; 8];
        words[5] = pid;
        words[7] = version;
        words
    }

    fn carried_with(token: Option<serde_json::Value>) -> Carried {
        Carried {
            name: "s".into(),
            pid: PID,
            ring_cap: 1024,
            truncated: false,
            written: 0,
            ring_len: 0,
            front: Vec::new(),
            exited: None,
            status: None,
            closed: false,
            moved: None,
            about: About::default(),
            output_ms: 0,
            sizes: Vec::new(),
            token,
        }
    }

    /// The manifest frame's body, as the old daemon sends it.
    fn manifest(sessions: Vec<Carried>) -> Vec<u8> {
        serde_json::to_vec(&Step::Manifest {
            socket: "/s".into(),
            sessions,
            closed: Vec::new(),
        })
        .unwrap()
    }

    /// The sessions a new daemon reads from a manifest frame's body.
    fn read(body: &[u8]) -> Vec<Carried> {
        match proto::parse::<Step>(Tag::Step, body).expect("the frame parses") {
            Step::Manifest { sessions, .. } => sessions,
            other => panic!("{other:?}"),
        }
    }

    /// One session as a daemon from before the token reads it: the record of
    /// version 2 field for field, with no token.
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Before {
        name: String,
        pid: u32,
        ring_cap: usize,
        truncated: bool,
        written: u64,
        ring_len: u64,
        #[serde(default)]
        front: Vec<u8>,
        exited: Option<Exited>,
        status: Option<Exited>,
        closed: bool,
        moved: Option<u64>,
        #[serde(default)]
        about: About,
        #[serde(default)]
        output_ms: u64,
        #[serde(default)]
        sizes: Vec<crate::proto::SizeAt>,
    }

    /// The manifest step as a daemon from before the token reads it.
    #[derive(Debug, Deserialize)]
    #[serde(tag = "step", rename_all = "snake_case")]
    enum BeforeStep {
        Manifest {
            #[allow(dead_code)]
            socket: PathBuf,
            sessions: Vec<Before>,
            #[serde(default)]
            #[allow(dead_code)]
            closed: Vec<String>,
        },
    }

    /// A manifest from a daemon that carries no token reads as none, and a
    /// daemon with no token writes none. Catches: a new field that fails an
    /// old daemon's frame, which would roll back every update.
    #[test]
    fn a_manifest_without_a_token_reads_as_none() {
        let body = manifest(vec![carried_with(None)]);
        let text = String::from_utf8(body.clone()).unwrap();
        assert!(!text.contains("\"token\""), "{text}");
        let sessions = read(&body);
        assert_eq!(sessions.len(), 1);
        assert!(carried_words(sessions[0].token.as_ref()).is_err());
    }

    /// A manifest with a token reads in a daemon from before it, and in one
    /// that keeps it, word for word. Catches: a field an older daemon cannot
    /// read, or a token changed on its way across.
    #[test]
    fn a_manifest_with_a_token_reads_in_old_and_new_daemons() {
        let words = token(PID, 9);
        let body = manifest(vec![carried_with(Some(serde_json::Value::from(
            words.to_vec(),
        )))]);
        let BeforeStep::Manifest { sessions, .. } =
            serde_json::from_slice::<BeforeStep>(&body).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!((sessions[0].name.as_str(), sessions[0].pid), ("s", PID));
        let sessions = read(&body);
        assert_eq!(carried_words(sessions[0].token.as_ref()), Ok(words));
    }

    /// A token that is not exactly eight u32s reads as none, and the frame
    /// still parses with the session in it. Catches: a malformed token that
    /// fails the whole manifest, or one read as a partial identity.
    #[test]
    fn a_malformed_token_reads_as_none_and_the_frame_still_parses() {
        let mut negative = vec![serde_json::json!(1); 8];
        negative[5] = serde_json::json!(-1);
        let mut too_big = vec![serde_json::json!(1); 8];
        too_big[7] = serde_json::json!(u64::from(u32::MAX) + 1);
        let rows = [
            serde_json::json!("x"),
            serde_json::json!([1, 2, 3, 4, 5, 6, 7]),
            serde_json::json!([1, 2, 3, 4, 5, 6, 7, 8, 9]),
            serde_json::Value::Array(negative),
            serde_json::Value::Array(too_big),
            serde_json::json!([1, 2, 3, 4, 5, 6, 7, "8"]),
            serde_json::Value::Null,
        ];
        for row in rows {
            let body = manifest(vec![carried_with(Some(row.clone()))]);
            let sessions = read(&body);
            assert_eq!(sessions.len(), 1, "{row}");
            assert_eq!(sessions[0].pid, PID, "{row}");
            assert!(
                carried_words(sessions[0].token.as_ref()).is_err(),
                "{row} read as a token"
            );
        }
    }

    /// A probe that always gives one answer.
    struct Fixed(ProbeState);

    impl Probe for Fixed {
        fn poll(&self) -> ProbeState {
            self.0.clone()
        }
    }

    /// `owned_probe` for `carried` with the pid's token read from `reads`
    /// in turn and the watch answering `probe`: whether it owns the shell,
    /// with why not, and how many tokens and watches it asked for.
    fn import(
        carried: [u32; 8],
        reads: &[Option<[u32; 8]>],
        probe: ProbeState,
    ) -> (Result<(), String>, usize, usize) {
        let asked = std::cell::Cell::new(0);
        let watched = std::cell::Cell::new(0);
        let token_of = |pid: u32| {
            assert_eq!(pid, PID);
            let n = asked.get();
            asked.set(n + 1);
            reads.get(n).copied().flatten()
        };
        let watch = |pid: u32| {
            assert_eq!(pid, PID);
            watched.set(watched.get() + 1);
            Fixed(probe.clone())
        };
        let got = owned_probe::<Fixed>(PID, carried, &token_of, &watch).map(drop);
        (got, asked.get(), watched.get())
    }

    /// Every way an adopted shell's identity can fail to match gives no
    /// ownership, and the pid is never read a third time for a fresh
    /// identity; only a token naming the pid, read the same before and after
    /// a watch that finds no exit, gives it. Catches: a carried token not
    /// checked against the carried pid, a live token not compared, an exec
    /// during the import missed, an exit before the watch missed, or a
    /// mismatch answered by trusting what the pid names now.
    #[test]
    fn an_adopted_shell_is_owned_only_when_its_token_holds_around_the_watch() {
        let held = token(PID, 1);
        let execd = token(PID, 2);
        let running = ProbeState::Running;
        // (tokens read, watches set) each refusal stops at.
        let refused = |row: &str,
                       carried: [u32; 8],
                       reads: &[Option<[u32; 8]>],
                       probe: ProbeState,
                       stops: (usize, usize)| {
            let (got, asked, watched) = import(carried, reads, probe);
            assert!(got.is_err(), "{row} was owned");
            assert_eq!((asked, watched), stops, "{row}");
        };
        refused(
            "another pid's token",
            token(PID + 1, 1),
            &[],
            running.clone(),
            (0, 0),
        );
        refused(
            "another instance now",
            held,
            &[Some(execd)],
            running.clone(),
            (1, 0),
        );
        refused("a zombie, no token", held, &[None], running.clone(), (1, 0));
        // The third read is there to be refused: it must never be asked for.
        let execs = [Some(held), Some(execd), Some(execd)];
        refused(
            "an exec during the import",
            held,
            &execs,
            running.clone(),
            (2, 1),
        );
        let same = [Some(held), Some(held)];
        refused(
            "an exit before the watch",
            held,
            &same,
            ProbeState::Exited,
            (1, 1),
        );
        let broken = ProbeState::Unknown("broken".into());
        refused("a watch that failed", held, &same, broken, (1, 1));
        // The control.
        let (got, asked, watched) = import(held, &same, running);
        assert_eq!(got, Ok(()));
        assert_eq!((asked, watched), (2, 1));
    }

    /// The real system: an owned child's own token, read the same around a
    /// real watch, owns it; a token with its version bumped does not, and
    /// once the child has exited, unreaped, its true token does not either.
    /// Catches: token words or a pid word the import reads from the wrong
    /// place, or a zombie owned.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_childs_own_token_owns_it_and_no_other_does() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .spawn()
            .expect("a child");
        let pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(5);
        while crate::process::name(pid).as_deref() != Some("sleep") && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let words = crate::process::token_words(pid).expect("a token for our own child");
        let mut bumped = words;
        bumped[7] = bumped[7].wrapping_add(1);
        let own = |carried: [u32; 8]| {
            owned_probe::<ExitProbe>(
                pid,
                carried,
                &crate::process::token_words,
                &ExitProbe::watch,
            )
            .is_ok()
        };
        let refused = own(bumped);
        let owned = own(words);
        // Ends our own child through its handle; it stays unreaped below.
        let _ = child.kill();
        let _ = crate::pty::wait_exited(pid);
        let exited = own(words);
        let _ = child.wait(); // reaps it; nothing to report either way
        assert!(!refused, "a bumped token owned the child");
        assert!(owned, "the child's own token did not own it");
        assert!(!exited, "an exited child was owned");
    }
}
