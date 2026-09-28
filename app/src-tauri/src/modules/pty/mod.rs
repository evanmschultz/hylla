mod agent_detect;
mod da_filter;
pub mod fanout;
mod session;
pub(crate) mod shell_init;

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, RwLock, Weak};
use std::thread;

use portable_pty::PtySize;
use tauri::ipc::{Channel, Response};

use crate::modules::workspace::{user_spawn_cwd_or_home, WorkspaceEnv, WorkspaceRegistry};
use fanout::{Replay, Subscriber};
use session::Session;

type Sessions = Arc<RwLock<HashMap<u32, Arc<Session>>>>;

/// Process-wide: the LAN server is started without a handle to Tauri's
/// managed state, and one desktop owns every PTY this process spawns.
static LIVE: LazyLock<Sessions> = LazyLock::new(Sessions::default);

pub struct PtyState {
    sessions: Sessions,
    // Starts at 1 so freshly-handed-out ids are never 0, which the frontend
    // sometimes treats as "unset". Increments monotonically; never reused.
    next_id: AtomicU32,
}

impl Default for PtyState {
    fn default() -> Self {
        Self {
            sessions: LIVE.clone(),
            next_id: AtomicU32::new(1),
        }
    }
}

impl PtyState {
    pub(super) fn take(&self, id: u32) -> Option<Arc<Session>> {
        self.sessions.write().unwrap().remove(&id)
    }
}

/// Who opened a PTY. A phone may drive only what it opened: a desktop session
/// reaches it through the attach path, which keeps its lease and sanitizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Desktop,
    Remote,
}

/// `pty_open`'s arguments, as the desktop UI sends them.
pub(crate) struct OpenRequest {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<String>,
    pub workspace: Option<WorkspaceEnv>,
    pub blocks: Option<bool>,
    pub shell: Option<String>,
    /// Bytes kept for a reloaded page. `None` for a phone's own terminal,
    /// which no desktop page ever reattaches.
    pub replay_ring_bytes: Option<usize>,
    pub on_data: Channel<Response>,
    pub on_exit: Channel<i32>,
}

/// The desktop preference `pty_open`'s `replayRingBytes` carries.
pub(crate) const RELOAD_RING_KEY: &str = "terminal.replay_ring_bytes";

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn pty_open(
    app: tauri::AppHandle,
    state: tauri::State<'_, PtyState>,
    registry: tauri::State<'_, WorkspaceRegistry>,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    workspace: Option<WorkspaceEnv>,
    blocks: Option<bool>,
    shell: Option<String>,
    replay_ring_bytes: usize,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<u32, String> {
    let request = OpenRequest {
        cols,
        rows,
        cwd,
        workspace,
        blocks,
        shell,
        replay_ring_bytes: Some(replay_ring_bytes),
        on_data,
        on_exit,
    };
    open(app, &state, &registry, Owner::Desktop, request).await
}

pub(crate) async fn open<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: &PtyState,
    registry: &WorkspaceRegistry,
    owner: Owner,
    request: OpenRequest,
) -> Result<u32, String> {
    let OpenRequest {
        cols,
        rows,
        cwd,
        workspace,
        blocks,
        shell,
        replay_ring_bytes,
        on_data,
        on_exit,
    } = request;
    let workspace = WorkspaceEnv::from_option(workspace);
    let blocks = blocks.unwrap_or(false);
    let cwd = user_spawn_cwd_or_home(registry, cwd.as_deref(), &workspace);
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let session = tauri::async_runtime::spawn_blocking(move || {
        session::spawn(
            id,
            app,
            owner,
            cols,
            rows,
            cwd,
            workspace,
            blocks,
            shell,
            replay_ring_bytes,
            on_data,
            on_exit,
        )
        .map(|(s, _)| s)
    })
    .await
    .map_err(|e| {
        log::error!("pty_open join failed: {e}");
        e.to_string()
    })?
    .map_err(|e| {
        log::error!("pty_open failed: {e}");
        e
    })?;
    state.sessions.write().unwrap().insert(id, session);
    // The shell can exit before this insert (instant failure, `exit` in an rc
    // file); the waiter's reap then ran with the id absent. Re-check and reap
    // so the pseudoconsole isn't stranded.
    let exited = state
        .sessions
        .read()
        .unwrap()
        .get(&id)
        .map(|s| s.exited.load(Ordering::Acquire))
        .unwrap_or(false);
    if exited {
        if let Some(s) = state.take(id) {
            thread::Builder::new()
                .name(format!("hylla-pty-drop-{id}"))
                .spawn(move || session::drop_session(s))
                .expect("spawn pty drop thread");
        }
    }
    log::info!("pty opened id={id} cols={cols} rows={rows} owner={owner:?}");
    Ok(id)
}

// Input is the latency-critical path: raw body + id header skips JSON
// serialization of every keystroke on both sides of the IPC boundary.
#[tauri::command]
pub fn pty_write(
    state: tauri::State<PtyState>,
    request: tauri::ipc::Request,
) -> Result<(), String> {
    let id: u32 = request
        .headers()
        .get("x-pty-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "pty_write: missing x-pty-id header".to_string())?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("pty_write: expected raw body".to_string());
    };
    write_by_id(&state.sessions, id, bytes)
}

fn write_by_id(sessions: &Sessions, id: u32, bytes: &[u8]) -> Result<(), String> {
    let session = sessions.read().unwrap().get(&id).cloned().ok_or_else(|| {
        log::warn!("pty_write: unknown id={id}");
        "no session".to_string()
    })?;
    // Recorded, never checked: a phone attached to this session must not
    // interleave into the burst, and nothing may delay the keyboard the user
    // is sitting at.
    let typed = crate::modules::remote::is_interaction(bytes);
    if typed {
        crate::modules::remote::typed_locally(id);
    }
    write_input(&session, bytes, typed).map_err(|e| {
        // EPIPE is expected if the child already exited.
        log::debug!("pty_write id={id} failed: {e}");
        e.to_string()
    })
}

/// The ONE input path into a PTY: the desktop and a remote typist both land
/// here, so the two can never diverge in how bytes reach the shell.
/// `typed`: the bytes hold something a person entered, not only a terminal's
/// own replies.
fn write_input(session: &Session, bytes: &[u8], typed: bool) -> std::io::Result<()> {
    if typed {
        session
            .answered
            .store(true, std::sync::atomic::Ordering::Release);
    }
    // Bind to a local so the MutexGuard temporary drops before `session` —
    // see rustc note on tail-expression temporary drop order.
    let result = session.writer.lock().unwrap().write_all(bytes);
    result
}

fn size_of(session: &Session) -> Option<(u16, u16)> {
    let size = session.master.lock().ok()?.get_size().ok()?;
    Some((size.cols, size.rows))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RemoteSessionInfo {
    pub id: u32,
    pub cols: u16,
    pub rows: u16,
    pub shell_pid: u32,
}

/// Sessions a remote viewer can attach to, sorted by id. One without a
/// fanout has no second consumer to serve a viewer from, so it is withheld
/// and the missing declaration named in the log.
pub(crate) fn remote_sessions() -> Vec<RemoteSessionInfo> {
    sessions_where(|_| true)
}

/// The desktop's own sessions only: a phone's PTY is already its own to drive.
pub(crate) fn desktop_sessions() -> Vec<RemoteSessionInfo> {
    sessions_where(|owner| owner == Owner::Desktop)
}

fn sessions_where(keep: impl Fn(Owner) -> bool) -> Vec<RemoteSessionInfo> {
    let mut out: Vec<RemoteSessionInfo> = Vec::new();
    let mut unshared = 0usize;
    for (&id, session) in LIVE.read().unwrap().iter() {
        if !keep(session.owner) {
            continue;
        }
        if session.fanout.is_none() {
            unshared += 1;
            continue;
        }
        let Some((cols, rows)) = size_of(session) else {
            log::warn!("remote: session id={id} withheld, its size is unreadable");
            continue;
        };
        out.push(RemoteSessionInfo {
            id,
            cols,
            rows,
            shell_pid: session.shell_pid,
        });
    }
    if unshared > 0 {
        log::warn!(
            "remote: {unshared} session(s) withheld from the phone: declare {} and {} before opening a terminal to share it",
            fanout::RING_BYTES_KEY,
            fanout::BROADCAST_CHUNKS_KEY
        );
    }
    out.sort_by_key(|s| s.id);
    out
}

/// A remote viewer's hold on a session. Weak, so a phone that stays attached
/// never keeps a closed desktop session (and its child) alive.
#[derive(Clone)]
pub(crate) struct RemoteSession {
    id: u32,
    session: Weak<Session>,
}

#[derive(Debug)]
pub(crate) enum RemoteWriteError {
    Gone,
    Io(std::io::Error),
}

impl std::fmt::Display for RemoteWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gone => f.write_str("session closed"),
            Self::Io(e) => write!(f, "pty write failed: {e}"),
        }
    }
}

impl RemoteSession {
    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    /// Blocking: the PTY writer is a std Mutex over a file descriptor.
    pub(crate) fn write(&self, bytes: &[u8]) -> Result<(), RemoteWriteError> {
        let session = self.session.upgrade().ok_or(RemoteWriteError::Gone)?;
        let typed = crate::modules::remote::is_interaction(bytes);
        write_input(&session, bytes, typed).map_err(RemoteWriteError::Io)
    }

    pub(crate) fn size(&self) -> Option<(u16, u16)> {
        let session = self.session.upgrade()?;
        size_of(&session)
    }
}

pub(crate) struct RemoteAttach {
    pub owner: Owner,
    pub session: RemoteSession,
    pub size: (u16, u16),
    pub replay: Replay,
    pub subscriber: Subscriber,
}

/// `None` for an id that is not live, not shared, or whose size is unreadable.
pub(crate) fn remote_attach(id: u32) -> Option<RemoteAttach> {
    let session = LIVE.read().unwrap().get(&id).cloned()?;
    let (replay, subscriber) = session.fanout.as_ref()?.attach();
    let size = size_of(&session)?;
    Some(RemoteAttach {
        owner: session.owner,
        session: RemoteSession {
            id,
            session: Arc::downgrade(&session),
        },
        size,
        replay,
        subscriber,
    })
}

/// The phone's own session `id`. A desktop session is refused by name, never
/// reported absent, so the phone learns to attach instead.
fn remote_owned(sessions: &Sessions, cmd: &str, id: u32) -> Result<Arc<Session>, String> {
    let session = sessions.read().unwrap().get(&id).cloned().ok_or_else(|| {
        log::warn!("{cmd}: unknown id={id}");
        "no session".to_string()
    })?;
    refuse_unowned(&session, cmd, id)?;
    Ok(session)
}

fn refuse_unowned(session: &Session, cmd: &str, id: u32) -> Result<(), String> {
    match session.owner {
        Owner::Remote => Ok(()),
        Owner::Desktop => Err(format!(
            "{cmd}: pty {id} belongs to the desktop; a phone reaches it only by attaching"
        )),
    }
}

pub(crate) fn remote_write(state: &PtyState, id: u32, bytes: &[u8]) -> Result<(), String> {
    let session = remote_owned(&state.sessions, "pty_write", id)?;
    let typed = crate::modules::remote::is_interaction(bytes);
    write_input(&session, bytes, typed).map_err(|e| {
        log::debug!("pty_write id={id} failed: {e}");
        e.to_string()
    })
}

pub(crate) fn remote_resize(state: &PtyState, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let session = remote_owned(&state.sessions, "pty_resize", id)?;
    resize(&session, id, cols, rows)
}

/// An id no longer live answers Ok, as the desktop's own close does.
pub(crate) fn remote_close(state: &PtyState, id: u32) -> Result<(), String> {
    let session = {
        let mut sessions = state.sessions.write().unwrap();
        match sessions.get(&id) {
            Some(s) => refuse_unowned(s, "pty_close", id)?,
            None => {
                log::debug!("pty_close: unknown id={id}");
                return Ok(());
            }
        }
        sessions.remove(&id)
    };
    if let Some(s) = session {
        close_session(id, s);
    }
    Ok(())
}

#[tauri::command]
pub fn pty_resize(
    state: tauri::State<PtyState>,
    id: u32,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let session = state
        .sessions
        .read()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| {
            log::warn!("pty_resize: unknown id={id}");
            "no session".to_string()
        })?;
    // A phone that took the terminal sizes it; the desktop's own size is kept
    // for the moment control comes back, not applied over the phone's.
    if crate::modules::remote::desktop_resize_held(id, cols, rows) {
        return Ok(());
    }
    resize(&session, id, cols, rows)
}

/// The live size of any session, desktop or phone.
pub(crate) fn live_size(id: u32) -> Option<(u16, u16)> {
    let session = LIVE.read().unwrap().get(&id).cloned()?;
    size_of(&session)
}

/// Resizes whichever session `id` is, for the one path that decides who a
/// shared terminal's size belongs to. An id no longer live has nothing to size.
pub(crate) fn resize_live(id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let Some(session) = LIVE.read().unwrap().get(&id).cloned() else {
        return Ok(());
    };
    resize(&session, id, cols, rows)
}

/// Zero is not a size: a pty at zero columns or rows has nowhere to put a
/// character, and whoever it is sized for would be kept there until someone
/// typed again. Refused HERE, at the one write, rather than at a caller: the RPC
/// surface, the desktop's own command and the size that follows a take all land
/// on this function, and a guard at one of them leaves the others open.
fn resize(session: &Session, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    if cols == 0 || rows == 0 {
        let refusal = format!("pty_resize id={id}: {cols}x{rows} needs at least 1 cell each way");
        log::warn!("{refusal}");
        return Err(refusal);
    }
    let result = session
        .master
        .lock()
        .unwrap()
        .resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| {
            log::warn!("pty_resize id={id} failed: {e}");
            e.to_string()
        });
    result
}

#[tauri::command]
pub fn pty_close(state: tauri::State<PtyState>, id: u32) -> Result<(), String> {
    let session = state.sessions.write().unwrap().remove(&id);
    if let Some(s) = session {
        close_session(id, s);
    } else {
        log::debug!("pty_close: unknown id={id}");
    }
    Ok(())
}

fn close_session(id: u32, s: Arc<Session>) {
    if let Err(e) = s.killer.lock().unwrap().kill() {
        // Non-fatal: the child may already have exited on its own (e.g. the
        // user ran `exit`). Log so this isn't invisible during debugging.
        log::debug!("pty_close: kill id={id} returned {e}");
    }
    log::info!("pty closed id={id}");
    // Detached: on Windows `ClosePseudoConsole` can block until conhost
    // drains, which would freeze this Tauri worker thread and stall IPC.
    thread::Builder::new()
        .name(format!("hylla-pty-drop-{id}"))
        .spawn(move || {
            let t0 = std::time::Instant::now();
            session::drop_session(s);
            log::info!(
                "pty session id={id} dropped in {}ms",
                t0.elapsed().as_millis()
            );
        })
        .expect("spawn pty drop thread");
}

#[tauri::command]
pub fn pty_has_foreground_process(state: tauri::State<PtyState>, id: u32) -> Result<bool, String> {
    let sessions = state.sessions.read().unwrap();
    let session = sessions.get(&id).ok_or_else(|| {
        log::warn!("pty_has_foreground_process: unknown session id={id}");
        "no session".to_string()
    })?;
    let shell_pid = session.shell_pid;
    if shell_pid == 0 {
        return Ok(false);
    }
    Ok(shell_has_children(shell_pid))
}

// Foreground-only check for the renderer hibernation path: true while a job
// owns the tty (tcgetpgrp != shell pgid). Stricter and cheaper than
// pty_has_foreground_process, which counts background children too.
#[tauri::command]
pub fn pty_has_foreground_job(state: tauri::State<PtyState>, id: u32) -> Result<bool, String> {
    let sessions = state.sessions.read().unwrap();
    let session = sessions.get(&id).ok_or_else(|| {
        log::warn!("pty_has_foreground_job: unknown session id={id}");
        "no session".to_string()
    })?;
    Ok(foreground_job(session))
}

fn foreground_job(session: &Session) -> bool {
    let shell_pid = session.shell_pid;
    if shell_pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let leader = session.master.lock().unwrap().process_group_leader();
        matches!(leader, Some(pid) if pid > 0 && pid as u32 != shell_pid)
    }
    #[cfg(windows)]
    {
        shell_has_children(shell_pid)
    }
}

/// True when no terminal, desktop or phone, has a job in the foreground: the
/// moment `updates.apply = when_idle` may restart the app without killing work.
#[tauri::command]
pub fn pty_idle(state: tauri::State<PtyState>) -> bool {
    idle(&state.sessions)
}

fn idle(sessions: &Sessions) -> bool {
    let live: Vec<Arc<Session>> = sessions.read().unwrap().values().cloned().collect();
    !live.iter().any(|s| foreground_job(s))
}

// pgrep -P exits 0 when shell_pid has at least one child, 1 when none.
#[cfg(unix)]
fn shell_has_children(shell_pid: u32) -> bool {
    std::process::Command::new("pgrep")
        .args(["-P", &shell_pid.to_string()])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn shell_has_children(shell_pid: u32) -> bool {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32First, Process32Next, PROCESSENTRY32, TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32 = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32>() as u32;
        let mut found = false;
        if Process32First(snapshot, &mut entry) != 0 {
            loop {
                if entry.th32ParentProcessID == shell_pid {
                    found = true;
                    break;
                }
                if Process32Next(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        found
    }
}

/// A page loading: every desktop session it may re-bind, each detached from
/// the page that went away. Their shells keep running and their output keeps
/// filling the replay ring until a tab reattaches or the page reaps them.
#[tauri::command]
pub fn pty_detach_all(state: tauri::State<PtyState>) -> Vec<u32> {
    detach_all(&state.sessions)
}

fn detach_all(sessions: &Sessions) -> Vec<u32> {
    let live: Vec<(u32, Arc<Session>)> = sessions
        .read()
        .unwrap()
        .iter()
        .filter(|(_, s)| s.owner == Owner::Desktop)
        .map(|(&id, s)| (id, s.clone()))
        .collect();
    let mut ids = Vec::with_capacity(live.len());
    for (id, s) in live {
        session::lock_sink(&s.sink).detach();
        ids.push(id);
    }
    ids.sort_unstable();
    ids
}

/// How much of a session's past a reattach handed back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Replayed {
    Full,
    /// The ring evicted older output.
    Truncated,
    /// The terminal was opened with no replay ring, so nothing was kept.
    None,
}

/// The FE reads these names; `reattached_is_the_shape_the_page_reads` locks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reattached {
    /// The size the replay was recorded at, so the page parses it there.
    pub cols: u16,
    pub rows: u16,
    pub replayed: Replayed,
    /// Nonzero: `on_data`'s first message is the replay, this long. The page
    /// cannot otherwise tell it from live output, and must not answer the
    /// terminal queries inside it.
    pub replay_bytes: usize,
}

/// Binds a live desktop session to the page's channels. The replay goes down
/// `on_data` first, as one message, then live output, with nothing lost or
/// repeated between.
#[tauri::command]
pub fn pty_reattach(
    state: tauri::State<PtyState>,
    id: u32,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<Reattached, String> {
    reattach(&state.sessions, id, on_data, on_exit)
}

fn reattach(
    sessions: &Sessions,
    id: u32,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<Reattached, String> {
    let session = sessions
        .read()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("pty_reattach: no session {id}"))?;
    if session.owner != Owner::Desktop {
        return Err(format!(
            "pty_reattach: pty {id} belongs to a phone; the desktop reaches it only by attaching"
        ));
    }
    let (cols, rows) =
        size_of(&session).ok_or_else(|| format!("pty_reattach: pty {id} size unreadable"))?;
    let mut sink = session::lock_sink(&session.sink);
    if session.exited.load(Ordering::Acquire) {
        return Err(format!("pty_reattach: pty {id} has exited"));
    }
    let (replayed, replay_bytes) = match sink.reload.as_ref().map(|r| r.snapshot()) {
        None => (Replayed::None, 0),
        Some(replay) => {
            let replayed = if replay.truncated {
                Replayed::Truncated
            } else {
                Replayed::Full
            };
            let len = replay.bytes.len();
            if len > 0 {
                on_data
                    .send(Response::new(replay.bytes))
                    .map_err(|e| format!("pty_reattach: replay to pty {id} failed: {e}"))?;
            }
            (replayed, len)
        }
    };
    sink.bind(on_data, on_exit);
    log::info!("pty reattached id={id} replayed={replayed:?} bytes={replay_bytes}");
    Ok(Reattached {
        cols,
        rows,
        replayed,
        replay_bytes,
    })
}

/// Kills every desktop session the loaded page did not claim. Ids are never
/// reused within a process, so a claim can only name the session it meant.
#[tauri::command]
pub fn pty_reap_unclaimed(state: tauri::State<PtyState>, keep: Vec<u32>) -> usize {
    reap_unclaimed(&state.sessions, &keep)
}

fn reap_unclaimed(sessions: &Sessions, keep: &[u32]) -> usize {
    let drained: Vec<(u32, Arc<Session>)> = {
        let mut sessions = sessions.write().unwrap();
        sessions
            .extract_if(|id, s| s.owner == Owner::Desktop && !keep.contains(id))
            .collect()
    };
    let count = drained.len();
    for (id, s) in drained {
        if let Err(e) = s.killer.lock().unwrap().kill() {
            log::debug!("pty reap: kill id={id} returned {e}");
        }
        thread::Builder::new()
            .name(format!("hylla-pty-drop-{id}"))
            .spawn(move || session::drop_session(s))
            .expect("spawn pty drop thread");
    }
    if count > 0 {
        log::info!("pty reap: closed {count} unclaimed session(s)");
    }
    count
}

/// Quitting ends every shell, phone-owned included: nothing outlives the app.
pub fn close_every_session() -> usize {
    close_every(&LIVE)
}

fn close_every(sessions: &Sessions) -> usize {
    let drained: Vec<(u32, Arc<Session>)> = sessions.write().unwrap().drain().collect();
    let count = drained.len();
    for (id, s) in drained {
        if let Err(e) = s.killer.lock().unwrap().kill() {
            log::debug!("pty quit: kill id={id} returned {e}");
        }
    }
    count
}

/// Spawns through the production `spawn_command` and registers the session
/// where `pty_open` does, so a remote viewer reads what the real reader and
/// flusher produced. Only the Tauri shell around it is left out.
#[cfg(all(test, unix))]
pub(crate) mod test_support {
    use portable_pty::CommandBuilder;

    use super::session::{spawn_command, SessionHost};
    use super::*;

    /// Unregisters and kills the child when dropped.
    pub(crate) struct Spawned {
        id: u32,
        session: Arc<Session>,
        map: Sessions,
    }

    impl Spawned {
        pub(crate) fn alive(&self) -> bool {
            !self.session.exited.load(Ordering::Acquire)
        }

        /// The window between the waiter recording an exit and the reap
        /// unregistering the session.
        pub(crate) fn mark_exited(&self) {
            self.session.exited.store(true, Ordering::Release);
        }

        pub(crate) fn has_phone_fanout(&self) -> bool {
            self.session.fanout.is_some()
        }
    }

    impl Drop for Spawned {
        fn drop(&mut self) {
            self.map.write().unwrap().remove(&self.id);
            // An already-exited child has nothing left to kill.
            let _ = self.session.killer.lock().unwrap().kill();
        }
    }

    pub(crate) fn spawn(id: u32, cmd: CommandBuilder, on_data: Channel<Response>) -> Spawned {
        spawn_in(
            LIVE.clone(),
            id,
            Owner::Desktop,
            cmd,
            on_data,
            Channel::new(|_| Ok(())),
        )
    }

    /// Registers into `map` rather than `LIVE`, so a test that reaps a whole
    /// map never kills a sibling test's sessions.
    pub(crate) fn spawn_in(
        map: Sessions,
        id: u32,
        owner: Owner,
        cmd: CommandBuilder,
        on_data: Channel<Response>,
        on_exit: Channel<i32>,
    ) -> Spawned {
        spawn_rings(map, id, owner, cmd, on_data, on_exit, true, Some(1 << 20))
    }

    /// `phone_link`: whether a phone-link row declares the fanout bounds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_rings(
        map: Sessions,
        id: u32,
        owner: Owner,
        cmd: CommandBuilder,
        on_data: Channel<Response>,
        on_exit: Channel<i32>,
        phone_link: bool,
        reload_ring_bytes: Option<usize>,
    ) -> Spawned {
        let mut cascade = hylla_config::Cascade::new();
        if phone_link {
            cascade.push(hylla_config::Layer::from_pairs(
                [
                    ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "1048576"),
                    ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "256"),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned())),
            ));
        }
        let reaped = map.clone();
        let host = SessionHost {
            on_agent: Box::new(|_| {}),
            on_reaped: Box::new(move || {
                reaped.write().unwrap().remove(&id);
            }),
        };
        let (session, _) = spawn_command(
            id,
            &cascade,
            cmd,
            owner,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            reload_ring_bytes,
            on_data,
            on_exit,
        )
        .expect("the production spawn");
        map.write().unwrap().insert(id, session.clone());
        Spawned { id, session, map }
    }

    pub(crate) fn desktop_write(id: u32, bytes: &[u8]) -> Result<(), String> {
        write_by_id(&LIVE, id, bytes)
    }
}

#[tauri::command]
pub fn pty_shell_name() -> String {
    shell_init::detect_shell_name()
}

#[tauri::command]
pub fn pty_list_shells() -> Vec<shell_init::ShellInfo> {
    shell_init::list_shells()
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use portable_pty::CommandBuilder;

    use super::test_support::{spawn_in, spawn_rings};
    use super::*;

    fn cat() -> CommandBuilder {
        CommandBuilder::new("cat")
    }

    fn quiet() -> (Channel<Response>, Channel<i32>) {
        (Channel::new(|_| Ok(())), Channel::new(|_| Ok(())))
    }

    type Seen = Arc<std::sync::Mutex<Vec<u8>>>;

    fn recording() -> (Seen, Channel<Response>) {
        let seen: Seen = Default::default();
        let into = seen.clone();
        let channel = Channel::<Response>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        (seen, channel)
    }

    fn exits() -> (Arc<std::sync::Mutex<Vec<i32>>>, Channel<i32>) {
        let seen: Arc<std::sync::Mutex<Vec<i32>>> = Default::default();
        let into = seen.clone();
        let channel = Channel::<i32>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                into.lock()
                    .unwrap()
                    .push(json.parse().expect("an exit code"));
            }
            Ok(())
        });
        (seen, channel)
    }

    fn has(seen: &Seen, needle: &str) -> bool {
        let bytes = seen.lock().unwrap();
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn type_into(map: &Sessions, id: u32, text: &str) {
        write_by_id(map, id, text.as_bytes()).expect("write");
    }

    #[test]
    fn a_reload_reattaches_a_live_shell_with_its_screen_and_its_exit() {
        let map = Sessions::default();
        let (old_page, old_data) = recording();
        let (old_exits, old_exit) = exits();
        let shell = spawn_in(map.clone(), 11, Owner::Desktop, cat(), old_data, old_exit);
        type_into(&map, 11, "before-reload\n");
        wait_for("the first page's echo", || has(&old_page, "before-reload"));

        assert_eq!(detach_all(&map), vec![11]);
        type_into(&map, 11, "while-reloading\n");
        thread::sleep(Duration::from_millis(200));
        assert!(
            !has(&old_page, "while-reloading"),
            "a detached page gets nothing"
        );

        let (new_page, new_data) = recording();
        let (new_exits, new_exit) = exits();
        let got = reattach(&map, 11, new_data, new_exit).expect("reattach");
        assert_eq!((got.cols, got.rows, got.replayed), (80, 24, Replayed::Full));
        assert!(
            has(&new_page, "before-reload"),
            "the replay holds the old screen"
        );
        assert!(has(&new_page, "while-reloading"), "and what ran meanwhile");

        type_into(&map, 11, "after-reload\n");
        wait_for("the new page's echo", || has(&new_page, "after-reload"));
        assert!(!has(&old_page, "after-reload"));
        assert!(shell.alive(), "a reload kills nothing");

        type_into(&map, 11, "\x04");
        wait_for("the shell's exit", || !new_exits.lock().unwrap().is_empty());
        assert!(
            old_exits.lock().unwrap().is_empty(),
            "the exit reaches only the new page"
        );
    }

    type Messages = Arc<std::sync::Mutex<Vec<Vec<u8>>>>;

    fn messages() -> (Messages, Channel<Response>) {
        let seen: Messages = Default::default();
        let into = seen.clone();
        let channel = Channel::<Response>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().push(bytes);
            }
            Ok(())
        });
        (seen, channel)
    }

    #[test]
    fn a_reload_replays_from_the_terminals_own_ring_with_no_phone_link() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let shell = spawn_rings(
            map.clone(),
            71,
            Owner::Desktop,
            cat(),
            data,
            exit,
            false,
            Some(1 << 20),
        );
        assert!(!shell.has_phone_fanout(), "no phone-link row, no fanout");
        type_into(&map, 71, "unpaired-screen\n");
        thread::sleep(Duration::from_millis(200));
        detach_all(&map);

        let (page, data) = messages();
        let (_, exit) = quiet();
        let got = reattach(&map, 71, data, exit).expect("reattach");
        let page = page.lock().unwrap();
        let first = page.first().expect("the replay message");
        assert_eq!(
            (got.replayed, got.replay_bytes),
            (Replayed::Full, first.len())
        );
        assert!(first.windows(15).any(|w| w == b"unpaired-screen"));
    }

    #[test]
    fn a_ring_that_evicted_output_reattaches_as_truncated() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _shell = spawn_rings(
            map.clone(),
            74,
            Owner::Desktop,
            cat(),
            data,
            exit,
            false,
            Some(session::MIN_RELOAD_RING_BYTES),
        );
        // One short line per write stays under the tty's input limits; echo
        // plus cat's copy overflows the ring.
        let line = format!("{}\n", "x".repeat(500));
        for _ in 0..40 {
            type_into(&map, 74, &line);
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(200));
        type_into(&map, 74, "tail-kept\n");
        thread::sleep(Duration::from_millis(200));
        detach_all(&map);

        let (page, data) = messages();
        let (_, exit) = quiet();
        let got = reattach(&map, 74, data, exit).expect("reattach");
        assert_eq!(got.replayed, Replayed::Truncated);
        let page = page.lock().unwrap();
        let first = page.first().expect("the replay message");
        assert!(
            first.len() <= session::MIN_RELOAD_RING_BYTES,
            "the ring keeps only its size"
        );
        assert!(first.windows(9).any(|w| w == b"tail-kept"));
    }

    #[test]
    fn a_terminal_opened_without_a_reload_ring_reattaches_with_nothing_kept() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _shell = spawn_rings(
            map.clone(),
            72,
            Owner::Desktop,
            cat(),
            data,
            exit,
            true,
            None,
        );
        type_into(&map, 72, "phone-ring-only\n");
        thread::sleep(Duration::from_millis(200));
        let (page, data) = messages();
        let (_, exit) = quiet();
        let got = reattach(&map, 72, data, exit).expect("reattach");
        assert_eq!((got.replayed, got.replay_bytes), (Replayed::None, 0));
        assert!(page.lock().unwrap().is_empty(), "nothing replayed");
    }

    #[test]
    fn a_reload_ring_below_the_minimum_is_refused_naming_its_key_and_minimum() {
        let min = session::MIN_RELOAD_RING_BYTES;
        for bytes in [0, 1, min - 1] {
            let host = session::SessionHost {
                on_agent: Box::new(|_| {}),
                on_reaped: Box::new(|| {}),
            };
            let (data, exit) = quiet();
            let err = match session::spawn_command(
                73,
                &hylla_config::Cascade::new(),
                cat(),
                Owner::Desktop,
                PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                host,
                Some(bytes),
                data,
                exit,
            ) {
                Err(e) => e,
                Ok(_) => panic!("a {bytes}-byte ring spawned a shell"),
            };
            assert!(err.contains(RELOAD_RING_KEY), "{err}");
            assert!(err.contains(&min.to_string()), "{err}");
        }
    }

    /// A desktop reload must never silence a phone's own terminal: its output
    /// goes to the phone's channel, which no page reload replaces.
    #[test]
    fn a_reload_detaches_desktop_shells_only() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _desktop = spawn_in(map.clone(), 74, Owner::Desktop, cat(), data, exit);
        let (phone_page, phone_data) = recording();
        let (_, exit) = quiet();
        let _phone = spawn_in(map.clone(), 75, Owner::Remote, cat(), phone_data, exit);

        assert_eq!(detach_all(&map), vec![74]);
        type_into(&map, 75, "phone-still-hears\n");
        wait_for("the phone's echo", || has(&phone_page, "phone-still-hears"));
    }

    /// Between the waiter recording an exit and the reap unregistering it, a
    /// shell is still in the map; binding a page to it would wait forever for
    /// an exit already sent to nobody.
    #[test]
    fn a_reattach_refuses_a_shell_that_has_exited() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let shell = spawn_in(map.clone(), 76, Owner::Desktop, cat(), data, exit);
        shell.mark_exited();
        let (data, exit) = quiet();
        let err = reattach(&map, 76, data, exit).expect_err("an exited shell");
        assert!(err.contains("has exited"), "{err}");
    }

    #[test]
    fn reattached_is_the_shape_the_page_reads() {
        let shape = |replayed| {
            serde_json::to_value(Reattached {
                cols: 80,
                rows: 24,
                replayed,
                replay_bytes: 5,
            })
            .expect("serializes")
        };
        assert_eq!(
            [Replayed::Full, Replayed::Truncated, Replayed::None].map(shape),
            ["full", "truncated", "none"].map(|word| serde_json::json!({
                "cols": 80,
                "rows": 24,
                "replayed": word,
                "replayBytes": 5,
            }))
        );
    }

    #[test]
    fn a_page_that_refuses_output_leaves_the_shell_reattachable() {
        let map = Sessions::default();
        let refusing =
            Channel::<Response>::new(|_| Err(tauri::Error::AssetNotFound("gone page".into())));
        let (_, exit) = quiet();
        let _shell = spawn_in(map.clone(), 61, Owner::Desktop, cat(), refusing, exit);
        type_into(&map, 61, "into-the-void\n");
        thread::sleep(Duration::from_millis(200));

        let (page, data) = recording();
        let (_, exit) = quiet();
        reattach(&map, 61, data, exit).expect("reattach");
        type_into(&map, 61, "after-refusal\n");
        wait_for("output after a refused send", || {
            has(&page, "after-refusal")
        });
        assert!(
            has(&page, "into-the-void"),
            "the ring kept what the page refused"
        );
    }

    #[test]
    fn a_reattach_refuses_a_phone_session_and_an_unknown_id() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _phone = spawn_in(map.clone(), 21, Owner::Remote, cat(), data, exit);
        let (data, exit) = quiet();
        let err = reattach(&map, 21, data, exit).expect_err("a phone's pty");
        assert!(err.contains("belongs to a phone"), "{err}");
        let (data, exit) = quiet();
        let err = reattach(&map, 99, data, exit).expect_err("no such pty");
        assert!(err.contains("no session 99"), "{err}");
    }

    #[test]
    fn reaping_after_a_reload_keeps_claimed_shells_and_phone_shells() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let claimed = spawn_in(map.clone(), 31, Owner::Desktop, cat(), data, exit);
        let (data, exit) = quiet();
        let orphan = spawn_in(map.clone(), 32, Owner::Desktop, cat(), data, exit);
        let (data, exit) = quiet();
        let phone = spawn_in(map.clone(), 33, Owner::Remote, cat(), data, exit);

        assert_eq!(reap_unclaimed(&map, &[31]), 1);
        let mut live: Vec<u32> = map.read().unwrap().keys().copied().collect();
        live.sort_unstable();
        assert_eq!(live, vec![31, 33]);
        wait_for("the orphan's death", || !orphan.alive());
        assert!(claimed.alive() && phone.alive());
    }

    #[test]
    fn quitting_ends_every_shell_desktop_and_phone() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let desktop = spawn_in(map.clone(), 51, Owner::Desktop, cat(), data, exit);
        let (data, exit) = quiet();
        let phone = spawn_in(map.clone(), 52, Owner::Remote, cat(), data, exit);
        assert_eq!(close_every(&map), 2);
        wait_for("both shells to end", || !desktop.alive() && !phone.alive());
    }

    #[test]
    fn idle_is_false_while_a_job_holds_the_foreground() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let mut sh = CommandBuilder::new("/bin/sh");
        sh.arg("-i");
        let _shell = spawn_in(map.clone(), 41, Owner::Desktop, sh, data, exit);
        wait_for("an idle prompt", || idle(&map));
        type_into(&map, 41, "sleep 30\n");
        wait_for("a foreground job", || !idle(&map));
    }

    #[test]
    fn reaping_with_no_claims_ends_desktop_shells_but_not_phone_ones() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let desktop = spawn_in(map.clone(), 1, Owner::Desktop, cat(), data, exit);
        let (data, exit) = quiet();
        let remote = spawn_in(map.clone(), 2, Owner::Remote, cat(), data, exit);

        assert_eq!(
            reap_unclaimed(&map, &[]),
            1,
            "only the desktop session is reaped"
        );

        let live: Vec<u32> = map.read().unwrap().keys().copied().collect();
        assert_eq!(live, vec![2], "the phone's session stays registered");
        let deadline = Instant::now() + Duration::from_secs(10);
        while desktop.alive() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!desktop.alive(), "the desktop child was killed");
        assert!(remote.alive(), "the phone's child still runs");
    }
}
