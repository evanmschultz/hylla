mod agent_detect;
mod da_filter;
#[cfg(unix)]
pub(crate) mod daemon;
pub mod fanout;
pub(crate) mod ids;
#[cfg(unix)]
mod news;
mod session;
pub(crate) mod shell_init;

#[cfg(test)]
pub(crate) use session::exported_terminal_name;
pub(crate) use session::Printed;

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock, Weak};
use std::thread;

use tauri::ipc::{Channel, Response};

use crate::modules::workspace::{user_spawn_cwd_or_home, WorkspaceEnv, WorkspaceRegistry};
pub(crate) use agent_detect::AgentNowSignal;
use fanout::{Replay, Subscriber};
use session::Session;

type Sessions = Arc<RwLock<HashMap<u32, Arc<Session>>>>;

/// The terminal map, read or written even after a panic elsewhere poisoned
/// its lock. Each write changes the map in one step, so a poisoned map still
/// holds only whole sessions.
trait SessionMap {
    fn read_map(&self) -> std::sync::RwLockReadGuard<'_, HashMap<u32, Arc<Session>>>;
    fn write_map(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<u32, Arc<Session>>>;
}

impl SessionMap for RwLock<HashMap<u32, Arc<Session>>> {
    fn read_map(&self) -> std::sync::RwLockReadGuard<'_, HashMap<u32, Arc<Session>>> {
        self.read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write_map(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<u32, Arc<Session>>> {
        self.write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Process-wide: the LAN server is started without a handle to Tauri's
/// managed state, and one desktop owns every PTY this process spawns.
static LIVE: LazyLock<Sessions> = LazyLock::new(Sessions::default);

/// The terminals this process is opening, by id, until each is in its map.
/// The service announces each terminal as it opens, and an adoption of one
/// would take it from its own opener.
static OPENING: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Mutex::default);

fn opening() -> std::sync::MutexGuard<'static, std::collections::HashSet<u32>> {
    OPENING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Terminal `id` is being opened here while this lives.
struct Opening(u32);

impl Opening {
    fn new(id: u32) -> Self {
        opening().insert(id);
        Self(id)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        opening().remove(&self.0);
    }
}

/// The terminals a person closed in this process. Each is marked before it
/// leaves the map, so it is never held by neither the map nor a close: the
/// service lists a closed terminal until its shell is gone, and its own
/// record of the close lands only once the close reaches it.
static CLOSED: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Mutex::default);

fn closed_here() -> std::sync::MutexGuard<'static, std::collections::HashSet<u32>> {
    CLOSED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Takes terminal `id` out of `sessions` because a person closed it.
fn take_closed(sessions: &Sessions, id: u32) -> Option<Arc<Session>> {
    closed_here().insert(id);
    sessions.write_map().remove(&id)
}

/// Held by every adoption, so no two take the same terminal: the second
/// attach would take it over from the first.
#[cfg(unix)]
static ADOPTING: Mutex<()> = Mutex::new(());

#[cfg(unix)]
fn adopting() -> std::sync::MutexGuard<'static, ()> {
    ADOPTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct PtyState {
    sessions: Sessions,
    // Starts at 1 so freshly-handed-out ids are never 0, which the frontend
    // sometimes treats as "unset". Increments monotonically; never reused,
    // including across launches: it starts above every id this data
    // directory ever handed out and every id the session daemon holds.
    next_id: Arc<AtomicU32>,
    /// Held while the daemon's sessions are brought into this process, and
    /// true once that has run, so no id is handed out before it.
    adopted: Arc<Mutex<bool>>,
}

impl Default for PtyState {
    fn default() -> Self {
        Self {
            sessions: LIVE.clone(),
            next_id: Arc::new(AtomicU32::new(1)),
            adopted: Arc::new(Mutex::new(false)),
        }
    }
}

impl PtyState {
    pub(super) fn take(&self, id: u32) -> Option<Arc<Session>> {
        self.sessions.write_map().remove(&id)
    }
}

/// `pty_open`'s arguments. Every terminal is the desktop's, wherever it was
/// started: the phone never owns one.
pub(crate) struct OpenRequest {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<String>,
    pub workspace: Option<WorkspaceEnv>,
    pub blocks: Option<bool>,
    pub shell: Option<String>,
    /// Bytes kept for whoever binds the terminal next, such as a reloaded
    /// desktop page.
    pub replay_ring_bytes: Option<usize>,
    /// The window that asked, which hears the output and the exit. `None`
    /// when no window asked, as for a terminal a phone starts: every window
    /// hears [`OPENED_EVENT`], and the main window alone binds it.
    pub page: Option<session::Page>,
    /// The kept tab this shell is started in place of; see [`Opened::replaces`].
    pub replaces: Option<u32>,
    /// How the device that asked, when no window did, holds the terminal it
    /// opened. Run with the new id before any window or list hears of it, so
    /// no other device can see the terminal before its opener holds it.
    pub hold_first: Option<HoldFirst>,
}

/// Records who opened terminal `id` as its holder; see
/// [`OpenRequest::hold_first`].
pub(crate) type HoldFirst = Box<dyn FnOnce(u32) + Send>;

/// What every window, and every paired phone, hears of an agent in a
/// terminal. `app/src/modules/agents/lib/types.ts` reads its payload.
pub(crate) const AGENT_EVENT: &str = "hylla:agent-signal";

/// What every desktop window hears when a terminal opens that no window asked
/// for, as one a phone starts: the main window alone gives it a tab, as it
/// does every terminal found running at launch, since a second window binding
/// it would take the first's output. `OPENED_EVENT` in
/// `src/modules/terminal/lib/openedElsewhere.ts` must match.
pub(crate) const OPENED_EVENT: &str = "hylla:pty-opened";

/// A terminal that opened: [`OPENED_EVENT`]'s payload, and what a phone's
/// `pty_open` answers, so it can attach knowing which shell it reaches.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Opened {
    pub id: u32,
    pub shell_pid: u32,
    /// The destination the launch asked for. Without one the window uses its active space.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The kept tab this shell was started in place of: from a phone's "Start
    /// a new shell", the desktop window puts it in that tab, not a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<u32>,
}

/// Why a kept tab's shell is gone, in the words the desktop window uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeptWhy {
    /// The computer restarted.
    Restart,
    /// The terminal service stopped.
    Stopped,
    /// The window could not read which shells are running.
    Unread,
}

/// A desktop tab whose shell is gone though nobody closed it. Only
/// the window knows its tabs, so it hands them here, and every paired phone
/// lists them as the desktop shows them: one truth on both devices.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeptTab {
    /// The terminal's number, which is never handed out again.
    pub id: u32,
    /// The tab's name on the desktop.
    pub name: String,
    pub why: KeptWhy,
}

static KEPT: LazyLock<Mutex<Vec<KeptTab>>> = LazyLock::new(Mutex::default);

fn kept_tabs() -> Vec<KeptTab> {
    KEPT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The tabs as a phone may show them: each named, the name one plain line.
fn checked_kept(tabs: Vec<KeptTab>) -> Result<Vec<KeptTab>, String> {
    tabs.into_iter()
        .map(|tab| {
            // Window text a phone draws: control bytes go, so none can drive
            // a terminal's grid or break the row's one line.
            let name: String = tab
                .name
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            let name = name.trim().to_owned();
            if name.is_empty() {
                return Err(format!("pty_kept_set: tab {} has no name", tab.id));
            }
            Ok(KeptTab { name, ..tab })
        })
        .collect()
}

/// The desktop window's kept tabs, replacing the last it gave. Every list on
/// every device hears of a change at once.
#[tauri::command]
pub fn pty_kept_set(app: tauri::AppHandle, tabs: Vec<KeptTab>) -> Result<(), String> {
    let tabs = checked_kept(tabs)?;
    let changed = {
        let mut kept = KEPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = *kept != tabs;
        *kept = tabs;
        changed
    };
    if changed {
        tell_kept(&app);
    }
    Ok(())
}

/// Terminals started in a kept tab's place, by their number, each with the
/// kept tab's terminal it took the place of. Read into every phone's list so
/// a phone showing that tab follows it; gone with the terminal.
static REPLACED: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Mutex::default);

fn replaced() -> std::sync::MutexGuard<'static, HashMap<u32, u32>> {
    REPLACED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What every desktop window hears when a phone asks, through the computer,
/// to read again which shells still run, as the window's own Try again does.
/// `READ_AGAIN_EVENT` in `src/modules/terminal/lib/reattach.ts` must match.
pub(crate) const READ_AGAIN_EVENT: &str = "hylla:pty-read-again";

/// What `remote_sessions` answers: every live terminal a phone can attach,
/// each naming the kept tab it took the place of when it did, then each kept
/// tab no live terminal holds the number of or took the place of, ended,
/// with its name.
pub(crate) fn phone_listing(
    live: &[RemoteSessionInfo],
    kept: &[KeptTab],
    replaced: &HashMap<u32, u32>,
) -> serde_json::Value {
    let mut out: Vec<serde_json::Value> = live
        .iter()
        .map(|s| {
            let mut entry = serde_json::json!({
                "id": s.id, "cols": s.cols, "rows": s.rows, "shell_pid": s.shell_pid,
            });
            if let Some(old) = replaced.get(&s.id) {
                entry["replaces"] = serde_json::json!(old);
            }
            entry
        })
        .collect();
    for tab in kept {
        let filled = live
            .iter()
            .any(|s| s.id == tab.id || replaced.get(&s.id) == Some(&tab.id));
        if filled {
            continue;
        }
        // No shell, so no size and no pid: the phone attaches nothing to it.
        out.push(serde_json::json!({
            "id": tab.id, "cols": 0, "rows": 0, "shell_pid": 0,
            "kept": { "name": tab.name, "why": tab.why },
        }));
    }
    serde_json::Value::Array(out)
}

/// [`phone_listing`] as this desktop stands now.
pub(crate) fn phone_sessions() -> serde_json::Value {
    let replaced = replaced().clone();
    phone_listing(&desktop_sessions(), &kept_tabs(), &replaced)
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
    replaces: Option<u32>,
) -> Result<u32, String> {
    let request = OpenRequest {
        cols,
        rows,
        cwd,
        workspace,
        blocks,
        shell,
        replay_ring_bytes: Some(replay_ring_bytes),
        page: Some((on_data, on_exit)),
        replaces,
        hold_first: None,
    };
    open(app, &state, &registry, request)
        .await
        .map(|opened| opened.id)
}

pub(crate) async fn open<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: &PtyState,
    registry: &WorkspaceRegistry,
    request: OpenRequest,
) -> Result<Opened, String> {
    use tauri::Emitter;
    let OpenRequest {
        cols,
        rows,
        cwd,
        workspace,
        blocks,
        shell,
        replay_ring_bytes,
        page,
        replaces,
        hold_first,
    } = request;
    let asked_by_a_window = page.is_some();
    let workspace = WorkspaceEnv::from_option(workspace);
    let blocks = blocks.unwrap_or(false);
    let cwd = user_spawn_cwd_or_home(registry, cwd.as_deref(), &workspace);
    let sessions = state.sessions.clone();
    let next_id = state.next_id.clone();
    let adopted = state.adopted.clone();
    let told = app.clone();
    let (id, session, opening) = tauri::async_runtime::spawn_blocking(move || {
        // Before an id is chosen: it must clear every id the daemon holds.
        // A failure is left for the open below to report: the daemon may
        // simply not be reachable yet.
        if let Err(e) = adopt_once(&app, &sessions, &next_id, &adopted) {
            log::error!("terminal sessions: restoring the daemon's sessions: {e}");
        }
        let id = ids::store().and_then(|store| ids::allocate(&next_id, store))?;
        let opening = Opening::new(id);
        session::spawn(
            id,
            app,
            cols,
            rows,
            cwd,
            workspace,
            blocks,
            shell,
            replay_ring_bytes,
            page,
        )
        .map(|(s, _)| (id, s, opening))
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
    let opened = Opened {
        id,
        shell_pid: session.shell_pid,
        space: None,
        replaces,
    };
    state.sessions.write_map().insert(id, session);
    drop(opening);
    if let Some(old) = replaces {
        // Before any list hears of it, so none shows the tab it filled as
        // ended. A terminal gone since takes its word with it.
        let held: Vec<u32> = state.sessions.read_map().keys().copied().collect();
        let mut map = replaced();
        map.retain(|id, _| held.contains(id));
        map.insert(id, old);
    }
    // The shell can exit before this insert (instant failure, `exit` in an rc
    // file); the waiter's reap then ran with the id absent. Re-check and reap
    // so the pseudoconsole isn't stranded. A shell kept as ended waits for
    // its pane to close it instead.
    let exited = state
        .sessions
        .read_map()
        .get(&id)
        .map(|s| s.exited.load(Ordering::Acquire) && session::lock_sink(&s.sink).ended.is_none())
        .unwrap_or(false);
    if exited {
        if let Some(s) = state.take(id) {
            thread::Builder::new()
                .name(format!("hylla-pty-drop-{id}"))
                .spawn(move || session::drop_session(s))
                .expect("spawn pty drop thread");
        }
    }
    // Opening a terminal is using it: whichever device opened
    // it holds control first, before any window, list or phone hears of it,
    // so no other device can type into it before that hold stands.
    let opener: Option<HoldFirst> = if asked_by_a_window {
        Some(Box::new(crate::modules::remote::opened_locally))
    } else {
        hold_first
    };
    if let Some(hold) = opener {
        hold_opened(&state.sessions, id, hold);
    }
    log::info!("pty opened id={id} cols={cols} rows={rows} by a window: {asked_by_a_window}");
    tell_listed(&told, id);
    // After the insert, so a window that hears it can bind the terminal.
    if !asked_by_a_window {
        if let Err(e) = told.emit(OPENED_EVENT, &opened) {
            log::warn!("pty {id}: telling the windows it opened: {e}");
        }
    }
    Ok(opened)
}

/// The device that opened terminal `id` holds it, as `hold` records. A shell
/// already gone, reaped or kept as ended, has nothing to hold, and no end is
/// told of it.
fn hold_opened(sessions: &Sessions, id: u32, hold: HoldFirst) {
    let running = sessions
        .read_map()
        .get(&id)
        .is_some_and(|s| !s.exited.load(Ordering::Acquire));
    if running {
        hold(id);
    }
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
    let session = sessions.read_map().get(&id).cloned().ok_or_else(|| {
        log::warn!("pty_write: unknown id={id}");
        "no session".to_string()
    })?;
    // Recorded, so a phone attached to this session never interleaves into the
    // burst. Never delayed by a phone's typing; refused only inside a phone's
    // opener hold, which binds every device alike.
    let typed = crate::modules::remote::is_interaction(bytes);
    if typed {
        crate::modules::remote::typed_locally(id)?;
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
    // A lost shell's connection can still take bytes into its socket buffer:
    // typing there would look sent and reach nobody.
    if session::is_lost(session) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "this terminal's shell has ended; typing reaches nothing",
        ));
    }
    if typed {
        session
            .answered
            .store(true, std::sync::atomic::Ordering::Release);
    }
    // Bind to a local so the MutexGuard temporary drops before `session` —
    // see rustc note on tail-expression temporary drop order.
    let result = session
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .write_all(bytes);
    result
}

fn size_of(session: &Session) -> Option<(u16, u16)> {
    session.size()
}

/// Brings the daemon's sessions into this process once per launch, before
/// the first id is handed out, then hears of every session it opens after.
/// A failure is tried again at the next call.
fn adopt_once<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    sessions: &Sessions,
    next_id: &Arc<AtomicU32>,
    adopted: &Mutex<bool>,
) -> Result<(), String> {
    let mut done = adopted
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *done {
        return Ok(());
    }
    #[cfg(unix)]
    daemon::link().and_then(|link| {
        adopt_from(link, sessions, next_id, |found| {
            session::adopt(app, link, found)
        })
    })?;
    #[cfg(not(unix))]
    let _ = (app, sessions, next_id);
    *done = true;
    // A test's terminals live in a service many tests share: a follower
    // there would take every other test's terminals.
    #[cfg(all(unix, not(test)))]
    hear_new_terminals(app, sessions, next_id);
    Ok(())
}

/// How the follower of the service's news waits: a service that went away
/// is heard again within 2 s, and one that stays away is asked at most once
/// a minute.
#[cfg(all(unix, not(test)))]
const NEWS_PACE: news::Pace = news::Pace {
    listen: std::time::Duration::from_secs(60),
    first_retry: std::time::Duration::from_secs(2),
    longest_retry: std::time::Duration::from_secs(60),
    lasted: std::time::Duration::from_secs(60),
};

/// Gives every terminal of this computer's one project that the service
/// opens from now on a tab, whoever opened it, for the life of this process:
/// nothing runs in a terminal the person cannot see.
#[cfg(all(unix, not(test)))]
fn hear_new_terminals<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    sessions: &Sessions,
    next_id: &Arc<AtomicU32>,
) {
    let link = match daemon::link() {
        Ok(link) => link,
        Err(e) => {
            log::error!("terminal sessions: new terminals get no tab until Hylla restarts: {e}");
            return;
        }
    };
    let (app, sessions, next_id) = (app.clone(), sessions.clone(), next_id.clone());
    let spawned = thread::Builder::new()
        .name("hylla-pty-news".into())
        .spawn(move || {
            news::follow(
                &mut news::Service::new(link),
                &mut news::Wall,
                None,
                NEWS_PACE,
                &|id| {
                    sessions.read_map().contains_key(&id)
                        || opening().contains(&id)
                        || closed_here().contains(&id)
                },
                &mut |_, found| take_news(&app, link, &sessions, &next_id, found),
                &|| false,
            );
        });
    if let Err(e) = spawned {
        log::error!("terminal sessions: new terminals get no tab until Hylla restarts: {e}");
    }
}

/// Takes in terminal `found` the service announced, and gives it a tab as
/// one a phone starts gets: every window hears [`OPENED_EVENT`].
#[cfg(all(unix, not(test)))]
fn take_news<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    link: &'static daemon::Link,
    sessions: &Sessions,
    next_id: &AtomicU32,
    found: &hylla_sessions::Listed,
) {
    use tauri::Emitter;
    let taken = {
        let _one = adopting();
        adopt_listed(link, sessions, next_id, found, |found| {
            session::adopt(app, link, found)
        })
    };
    let id = match taken {
        Ok(Some(id)) => id,
        Ok(None) => return,
        Err(e) => {
            log::error!(
                "terminal sessions: {} opened and gets no tab: {e}",
                found.session
            );
            return;
        }
    };
    let Some(shell_pid) = sessions.read_map().get(&id).map(|s| s.shell_pid) else {
        return;
    };
    tell_listed(app, id);
    let opened = Opened {
        id,
        shell_pid,
        space: found.requested_space.clone(),
        replaces: None,
    };
    if let Err(e) = app.emit(OPENED_EVENT, opened) {
        log::warn!("pty {id}: telling the windows it opened: {e}");
    }
}

/// Every session the daemon holds that this process does not, taken in,
/// ended or not, and never closed here, for a page to reattach, wherever it
/// was started. Also lifts `next_id` above every id the
/// daemon holds.
#[cfg(unix)]
fn adopt_from(
    link: &'static daemon::Link,
    sessions: &Sessions,
    next_id: &AtomicU32,
    adopt: impl Fn(session::Adoptee) -> Result<Arc<Session>, String>,
) -> Result<(), String> {
    let _one = adopting();
    adopt_all(link, sessions, next_id, adopt)
}

/// [`adopt_from`], with the caller holding [`adopting`].
#[cfg(unix)]
fn adopt_all(
    link: &'static daemon::Link,
    sessions: &Sessions,
    next_id: &AtomicU32,
    adopt: impl Fn(session::Adoptee) -> Result<Arc<Session>, String>,
) -> Result<(), String> {
    for listed in link.list()? {
        adopt_listed(link, sessions, next_id, &listed, &adopt)?;
    }
    Ok(())
}

/// Takes in the one session `listed`, as [`adopt_from`] takes each, with the
/// caller holding [`adopting`]: its id when it was taken in now. One this
/// process holds or is opening is left to its holder. One a person closed
/// here stays closed: its caller may have checked it before the close, and
/// the service lists it until its shell is gone.
#[cfg(unix)]
fn adopt_listed(
    link: &'static daemon::Link,
    sessions: &Sessions,
    next_id: &AtomicU32,
    listed: &hylla_sessions::Listed,
    adopt: impl Fn(session::Adoptee) -> Result<Arc<Session>, String>,
) -> Result<Option<u32>, String> {
    let Some(id) = daemon::parse_name(&listed.session) else {
        log::warn!(
            "terminal sessions: {:?} is not a name this app gives; left running",
            listed.session
        );
        return Ok(None);
    };
    next_id.fetch_max(id.saturating_add(1), Ordering::Relaxed);
    if opening().contains(&id)
        || closed_here().contains(&id)
        || sessions.read_map().contains_key(&id)
    {
        return Ok(None);
    }
    // Gone between the listing and now: nothing left to restore.
    let Some(mut client) = link.attach(&listed.session)? else {
        return Ok(None);
    };
    let session = match listed.exited {
        Some(_) => {
            let code = match client.next_event() {
                Ok(hylla_sessions::Event::Exit(exit)) => session::exit_code(exit),
                other => {
                    return Err(format!(
                        "terminal sessions: {} was listed as ended but answered {other:?}",
                        listed.session
                    ))
                }
            };
            session::ended(
                link,
                listed.session.clone(),
                client,
                code,
                listed.ring_bytes,
            )
        }
        None => adopt(session::Adoptee {
            id,
            name: listed.session.clone(),
            client,
            ring_bytes: listed.ring_bytes,
        })?,
    };
    sessions.write_map().insert(id, session.clone());
    session.tell_replayed(id);
    // Control is the terminal's, kept by the daemon: a launch starts from
    // it rather than handing every terminal back to this computer.
    if let Some(owner) = &listed.owner {
        crate::modules::remote::restore_terminal_owner(id, &owner.device, &owner.label);
    }
    log::info!("pty adopted id={id} as a desktop terminal from the session daemon");
    Ok(Some(id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RemoteSessionInfo {
    pub id: u32,
    pub cols: u16,
    pub rows: u16,
    pub shell_pid: u32,
}

/// Hands `tell` where the agent stands in each terminal, one terminal at a
/// time and never while that terminal reports a signal.
pub(crate) fn tell_agents(mut tell: impl FnMut(AgentNowSignal)) {
    let live: Vec<(u32, Arc<Session>)> = LIVE
        .read_map()
        .iter()
        .map(|(&id, s)| (id, s.clone()))
        .collect();
    for (id, session) in live {
        session.tell_agent(id, &mut tell);
    }
}

/// Every terminal a phone can attach a viewer to, sorted by id: the phone
/// never owns one, so every phone sees them all. One without a fanout has no
/// second consumer to serve a viewer from, so it is withheld and the missing
/// declaration named in the log.
pub(crate) fn desktop_sessions() -> Vec<RemoteSessionInfo> {
    desktop_sessions_in(&LIVE)
}

fn desktop_sessions_in(map: &Sessions) -> Vec<RemoteSessionInfo> {
    let mut out: Vec<RemoteSessionInfo> = Vec::new();
    let mut unshared = 0usize;
    for (&id, session) in map.read_map().iter() {
        if session.fanout.is_none() {
            unshared += 1;
            continue;
        }
        // No shell is behind it: the window lists it as a kept tab instead,
        // under its own name, ended.
        if session::is_lost(session) {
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
    /// A view whose session has already closed.
    #[cfg(test)]
    pub(crate) fn closed(id: u32) -> Self {
        Self {
            id,
            session: Weak::new(),
        }
    }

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

    /// The first half of making the program draw its whole screen again: one
    /// row taller (one shorter at the largest size). A program hears of a
    /// resize only when the size changes, so the same size twice would tell it
    /// nothing. The size is read and grown in one sizing turn, so a resize
    /// landing between the two can neither be grown over nor restored over.
    /// Blocking, as every resize is.
    ///
    /// The output count and the clock are both read just after the resize
    /// call returns, still in the turn. A chunk counted later was counted
    /// after that baseline, no more: the reader may have read it before the
    /// call and not yet counted it, or it may have been printed at the old
    /// size and have waited in the terminal's buffer. For a session the session daemon
    /// holds, the call returns once the resize message is written to the
    /// daemon, not once the daemon has applied it, so output the daemon read
    /// before it applied the resize, and output still on its way, is counted
    /// later too. A chunk counted between the resize call and the count read
    /// is in the count, so it never counts as later.
    pub(crate) fn grow(&self) -> Result<Grown, String> {
        let session = self.session.upgrade().ok_or("session closed")?;
        let turn = session.sizing();
        let (cols, rows) = turn
            .size()
            .ok_or_else(|| format!("pty {}: size unreadable", self.id))?;
        let taller = (cols, rows.checked_add(1).unwrap_or(rows - 1));
        #[cfg(all(test, unix))]
        held_before_grow_resize(self.id);
        resize_in(&turn, self.id, taller.0, taller.1)?;
        let printed = session.printed.count();
        let at = std::time::Instant::now();
        Ok(Grown {
            was: (cols, rows),
            taller,
            printed,
            at,
        })
    }

    /// The count of chunks the reader has read from the program; bytes handed
    /// straight to the viewers are not counted. `None` once the session has
    /// closed. Holding it keeps neither the session nor any output alive.
    pub(crate) fn output(&self) -> Option<Arc<Printed>> {
        Some(self.session.upgrade()?.printed.clone())
    }

    /// The second half: back to the size before [`Self::grow`]. A terminal
    /// sized by someone else meanwhile keeps their size, which is the one it
    /// should have and which told the program already. Read and put back in
    /// one sizing turn, for the same reason [`Self::grow`] is. Blocking.
    pub(crate) fn restore(&self, grown: Grown) -> Result<(), String> {
        let session = self.session.upgrade().ok_or("session closed")?;
        let turn = session.sizing();
        if turn.size() != Some(grown.taller) {
            return Ok(());
        }
        resize_in(&turn, self.id, grown.was.0, grown.was.1)
    }
}

/// What a test runs inside a grow's sizing turn, just before its resize call.
#[cfg(all(test, unix))]
type HeldGrow = Box<dyn FnOnce() + Send>;

/// Keyed by pty id, and each test uses its own ids, so a hold set by one test
/// never runs in another's grow.
#[cfg(all(test, unix))]
static GROW_HELD: Mutex<std::collections::BTreeMap<u32, HeldGrow>> =
    Mutex::new(std::collections::BTreeMap::new());

/// Runs `held` in the next [`RemoteSession::grow`] of terminal `id`, inside
/// its sizing turn, just before its resize call. Once.
#[cfg(all(test, unix))]
pub(crate) fn hold_next_grow(id: u32, held: impl FnOnce() + Send + 'static) {
    GROW_HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, Box::new(held));
}

/// Taken out before it runs, so a hold that blocks keeps no other test waiting.
#[cfg(all(test, unix))]
fn held_before_grow_resize(id: u32) {
    let held = GROW_HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id);
    if let Some(held) = held {
        held();
    }
}

/// A terminal made a row taller to have its program redraw.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Grown {
    was: (u16, u16),
    taller: (u16, u16),
    printed: u64,
    at: std::time::Instant,
}

impl Grown {
    /// The output count read just after the resize call returned. Every
    /// chunk counted by then is in it; only a chunk counted past it was read
    /// after the call. See [`RemoteSession::grow`] for what such a chunk can be.
    pub(crate) fn printed(&self) -> u64 {
        self.printed
    }

    /// Read just after the resize call returned.
    pub(crate) fn at(&self) -> std::time::Instant {
        self.at
    }
}

pub(crate) struct RemoteAttach {
    pub session: RemoteSession,
    pub size: (u16, u16),
    pub replay: Replay,
    pub subscriber: Subscriber,
}

/// `None` for an id that is not live, not shared, or whose size is unreadable.
pub(crate) fn remote_attach(id: u32) -> Option<RemoteAttach> {
    remote_attach_in(&LIVE, id)
}

fn remote_attach_in(sessions: &Sessions, id: u32) -> Option<RemoteAttach> {
    let session = sessions.read_map().get(&id).cloned()?;
    let (replay, subscriber) = session.fanout.as_ref()?.attach();
    let size = size_of(&session)?;
    Some(RemoteAttach {
        session: RemoteSession {
            id,
            session: Arc::downgrade(&session),
        },
        size,
        replay,
        subscriber,
    })
}

/// `pty-gone:` leads the words so the phone can tell a terminal that ended
/// from a write that failed; `PTY_GONE` in `src/lib/remote/ptyGone.ts` must match.
fn gone(cmd: &str, id: u32) -> String {
    format!("pty-gone: {cmd}: terminal {id} is gone; the desktop no longer has it")
}

/// Why a phone's `cmd` on terminal `id` is refused when its connection has
/// not attached it: a phone types into and sizes a terminal only through the
/// attach path, which keeps the typing floor and the sanitizing. A terminal
/// no longer live is said to be gone, since ids never repeat.
pub(crate) fn unattached(cmd: &str, id: u32) -> String {
    if LIVE.read_map().contains_key(&id) {
        format!("{cmd}: terminal {id} is not attached on this link; a phone reaches a terminal by attaching it")
    } else {
        log::warn!("{cmd}: unknown id={id}");
        gone(cmd, id)
    }
}

/// Closing from a phone ends the terminal, as the desktop's own
/// Settings and MCP may: ended, not dropped, so the desktop's page hears the
/// exit as it hears any shell's and closes its pane. An id no longer live
/// answers Ok, as the desktop's own close does. Every list is told at once:
/// an ended terminal's close only forgets it, so no exit follows to tell them.
pub(crate) fn remote_close<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &PtyState,
    id: u32,
) -> Result<(), String> {
    let Some(s) = state.sessions.read_map().get(&id).cloned() else {
        log::debug!("pty_close: unknown id={id}");
        return Ok(());
    };
    log::info!("pty_close: pty {id} closed from a phone");
    let closed = dismiss(&state.sessions, id, &s);
    tell_closed(app, id);
    closed
}

#[tauri::command]
pub fn pty_resize(
    state: tauri::State<PtyState>,
    id: u32,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    resize_desktop(&state.sessions, id, cols, rows)
}

fn resize_desktop(sessions: &Sessions, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let session = sessions.read_map().get(&id).cloned().ok_or_else(|| {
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
    let session = LIVE.read_map().get(&id).cloned()?;
    size_of(&session)
}

/// Resizes whichever session `id` is, for the one path that decides who a
/// shared terminal's size belongs to. An id no longer live has nothing to size.
pub(crate) fn resize_live(id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let Some(session) = LIVE.read_map().get(&id).cloned() else {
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
    resize_in(&session.sizing(), id, cols, rows)
}

/// [`resize`] for a caller already holding the session's sizing turn.
fn resize_in(turn: &session::Sizing<'_>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    if cols == 0 || rows == 0 {
        let refusal = format!("pty_resize id={id}: {cols}x{rows} needs at least 1 cell each way");
        log::warn!("{refusal}");
        return Err(refusal);
    }
    turn.resize(cols, rows).map_err(|e| {
        log::warn!("pty_resize id={id} failed: {e}");
        e
    })
}

/// Ends terminal `id` from outside its pane — Settings, the phone, MCP — as
/// its window closing would: its shell and everything in it are hung up, and
/// what ignores that is killed after the declared grace. The session stays
/// registered while a page shows it, so that page hears the exit as it hears
/// any shell's and closes the pane; that close then lets it go. With no page
/// to hear it, it is forgotten here as soon as it ends.
fn end(sessions: &Sessions, id: u32) -> Result<(), String> {
    let session = sessions
        .read_map()
        .get(&id)
        .cloned()
        .ok_or_else(|| gone("pty_end", id))?;
    log::info!("pty {id} ended from outside its pane");
    dismiss(sessions, id, &session)
}

/// A person closing terminal `id`. One that already ended with no page to
/// hear it will never end again, so it is let go of now.
fn dismiss(sessions: &Sessions, id: u32, session: &Session) -> Result<(), String> {
    let unheard = {
        let mut sink = session::lock_sink(&session.sink);
        sink.dismissed = true;
        sink.exit.is_none() && sink.ended.is_some()
    };
    session.kill()?;
    if unheard {
        // Out of the map before the close, so a close that panics or waits
        // on the daemon holds no other terminal command.
        let removed = take_closed(sessions, id);
        if let Some(s) = removed {
            close_session(id, s);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn pty_end(state: tauri::State<'_, PtyState>, id: u32) -> Result<(), String> {
    let sessions = state.sessions.clone();
    tauri::async_runtime::spawn_blocking(move || end(&sessions, id))
        .await
        .map_err(|e| format!("pty_end: {e}"))?
}

/// [`pty_end`] for a phone, over its link.
pub(crate) fn remote_end(id: u32) -> Result<(), String> {
    end(&LIVE, id)
}

#[tauri::command]
pub fn pty_close<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: tauri::State<PtyState>,
    id: u32,
) -> Result<(), String> {
    let session = take_closed(&state.sessions, id);
    if let Some(s) = session {
        close_session(id, s);
        tell_closed(&app, id);
    } else {
        log::debug!("pty_close: unknown id={id}");
    }
    Ok(())
}

/// A shell that ended by itself, with `exit`, is a terminal the person closed:
/// it leaves every list and the terminal service now, so no
/// tab keeps it as ended and no launch brings it back. A page bound to it
/// has already heard the exit and closes its pane.
fn close_exited<R: tauri::Runtime>(app: &tauri::AppHandle<R>, id: u32) {
    let session = take_closed(&LIVE, id);
    if let Some(s) = session {
        log::info!("pty {id}: its shell ended, so the terminal is closed");
        close_session(id, s);
    }
    tell_closed(app, id);
}

fn close_session(id: u32, s: Arc<Session>) {
    #[cfg(all(test, unix))]
    test_support::panic_if_told(id);
    if let Err(e) = s.kill() {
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
    let sessions = state.sessions.read_map();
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
    let sessions = state.sessions.read_map();
    let session = sessions.get(&id).ok_or_else(|| {
        log::warn!("pty_has_foreground_job: unknown session id={id}");
        "no session".to_string()
    })?;
    Ok(foreground_job(session))
}

/// The folder session `id`'s shell is in now, read from the system rather
/// than from what the shell printed: a phone's mirror of the terminal never
/// receives the shell's folder reports. `None` when it cannot be read.
#[tauri::command]
pub fn pty_cwd(state: tauri::State<PtyState>, id: u32) -> Result<Option<String>, String> {
    let sessions = state.sessions.read_map();
    let session = sessions.get(&id).ok_or_else(|| {
        log::warn!("pty_cwd: unknown session id={id}");
        "no session".to_string()
    })?;
    let shell_pid = session.shell_pid;
    if shell_pid == 0 {
        return Ok(None);
    }
    Ok(process_cwd(shell_pid))
}

/// One terminal, as every surface that lists them shows it: the desktop's
/// Settings, the phone and MCP. The FE's `TerminalSession` reads these names.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSession {
    pub id: u32,
    pub shell_pid: u32,
    /// The person's own name for it, when they gave one.
    pub name: Option<String>,
    /// The program in its foreground now, as typed: the shell at a prompt.
    pub command: Option<String>,
    /// The folder that program is in now.
    pub folder: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub started_ms: Option<u64>,
    /// When it last printed anything, in the same units.
    pub output_ms: Option<u64>,
    /// The exit code of a shell that has ended and is kept until closed.
    pub ended: Option<i32>,
    /// The terminal service holding it: one per data directory, so two Hylla
    /// apps on one machine never list each other's terminals.
    pub service: String,
    /// This computer's own id ([`ids::computer`]), the same on every list it
    /// gives. Numbers repeat across computers, so a device paired with more
    /// than one matches a terminal by both.
    pub computer: String,
}

/// Every terminal the terminal service holds for this app, by id.
pub(crate) fn terminal_sessions() -> Result<Vec<TerminalSession>, String> {
    #[cfg(unix)]
    {
        sessions_in(daemon::link()?)
    }
    #[cfg(not(unix))]
    {
        let computer = ids::computer()?;
        let mut out: Vec<TerminalSession> = LIVE
            .read_map()
            .iter()
            .map(|(&id, s)| TerminalSession {
                id,
                shell_pid: s.shell_pid,
                name: None,
                command: None,
                folder: (s.shell_pid != 0)
                    .then(|| process_cwd(s.shell_pid))
                    .flatten(),
                started_ms: None,
                output_ms: None,
                ended: None,
                service: "this app".to_owned(),
                computer: computer.clone(),
            })
            .collect();
        out.sort_by_key(|s| s.id);
        Ok(out)
    }
}

#[cfg(unix)]
fn sessions_in(link: &daemon::Link) -> Result<Vec<TerminalSession>, String> {
    let service = link.service().display().to_string();
    let computer = ids::computer()?;
    let mut out = Vec::new();
    for listed in link.list()? {
        let Some(id) = daemon::parse_name(&listed.session) else {
            log::warn!(
                "terminal sessions: {:?} is not a name this app gives; not listed",
                listed.session
            );
            continue;
        };
        out.push(TerminalSession {
            id,
            shell_pid: listed.pid,
            name: listed.name,
            command: listed.command,
            folder: listed.folder,
            started_ms: listed.started_ms,
            output_ms: listed.output_ms,
            ended: listed.exited.map(session::exit_code),
            service: service.clone(),
            computer: computer.clone(),
        });
    }
    out.sort_by_key(|s| s.id);
    Ok(out)
}

#[tauri::command]
pub async fn pty_sessions() -> Result<Vec<TerminalSession>, String> {
    tauri::async_runtime::spawn_blocking(terminal_sessions)
        .await
        .map_err(|e| format!("pty_sessions: {e}"))?
}

/// What every window, and every phone listening, hears when a terminal opens,
/// ends, closes or runs another program, so every list of terminals shows it
/// at once.
pub(crate) const SESSIONS_EVENT: &str = "hylla:pty-sessions";

#[derive(Debug, Clone, Copy, serde::Serialize)]
struct Listed {
    id: u32,
    /// A person closed it, here, on a phone or with `exit`: a phone showing it
    /// says so in plain words, not as a terminal it lost. Left out otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    closed: bool,
}

fn tell_listed<R: tauri::Runtime>(app: &tauri::AppHandle<R>, id: u32) {
    tell(app, Listed { id, closed: false });
}

fn tell_closed<R: tauri::Runtime>(app: &tauri::AppHandle<R>, id: u32) {
    tell(app, Listed { id, closed: true });
}

fn tell<R: tauri::Runtime>(app: &tauri::AppHandle<R>, listed: Listed) {
    use tauri::Emitter;
    if let Err(e) = app.emit(SESSIONS_EVENT, listed) {
        log::warn!(
            "pty {}: telling the windows and phones its list entry changed: {e}",
            listed.id
        );
    }
}

/// The kept tabs changed: every list reads them again. No one number moved,
/// so the word names none.
fn tell_kept<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    use tauri::Emitter;
    if let Err(e) = app.emit(SESSIONS_EVENT, serde_json::Value::Null) {
        log::warn!("kept tabs: telling the windows and phones the list changed: {e}");
    }
}

/// What every window, and every phone listening, hears when a terminal is
/// renamed.
pub(crate) const RENAMED_EVENT: &str = "hylla:pty-renamed";

#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct Renamed {
    pub id: u32,
    pub name: Option<String>,
}

/// Gives terminal `id` the person's own name, kept with the session, or takes
/// it away with `None` or a blank name, from the desktop or any paired phone.
/// Blocking: it asks the daemon.
pub(crate) fn rename<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    id: u32,
    name: Option<String>,
) -> Result<(), String> {
    use tauri::Emitter;
    let name = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    keep_name(&LIVE, id, name.as_deref())?;
    log::info!("pty {id} renamed");
    if let Err(e) = app.emit(RENAMED_EVENT, Renamed { id, name }) {
        log::warn!("pty {id}: telling the windows it was renamed: {e}");
    }
    Ok(())
}

/// The daemon session terminal `id` is held under, and its link: a live
/// terminal by its own name, which may be one an older build gave it; one
/// this app does not hold, as when a listing raced its close, by this app's
/// name for that number.
#[cfg(unix)]
fn daemon_session(sessions: &Sessions, id: u32) -> Result<(&'static daemon::Link, String), String> {
    let live = sessions.read_map().get(&id).cloned();
    match live.as_deref().and_then(Session::held) {
        Some((link, name)) => Ok((link, name.to_owned())),
        None => Ok((daemon::link()?, daemon::session_name(id))),
    }
}

#[cfg(unix)]
fn keep_name(sessions: &Sessions, id: u32, name: Option<&str>) -> Result<(), String> {
    let (link, session) = daemon_session(sessions, id)?;
    if link.rename(&session, name)? {
        Ok(())
    } else {
        Err(gone("pty_rename", id))
    }
}

/// Keeps who has control of terminal `id` with its session in the daemon:
/// `key` is what the device is known by across links, `label` what a person
/// reads for it. Blocking: it asks the daemon.
#[cfg(unix)]
pub(crate) fn keep_owner(id: u32, key: &str, label: &str) -> Result<(), String> {
    keep_owner_in(&LIVE, id, key, label)
}

#[cfg(unix)]
fn keep_owner_in(sessions: &Sessions, id: u32, key: &str, label: &str) -> Result<(), String> {
    let (link, session) = daemon_session(sessions, id)?;
    let owner = hylla_sessions::Owner {
        device: key.to_owned(),
        label: label.to_owned(),
    };
    if link.set_owner(&session, &owner)? {
        Ok(())
    } else {
        Err(gone("terminal control", id))
    }
}

/// Without the daemon a terminal ends with the app, and its control with it.
#[cfg(not(unix))]
pub(crate) fn keep_owner(_id: u32, _key: &str, _label: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(not(unix))]
fn keep_name(_sessions: &Sessions, _id: u32, _name: Option<&str>) -> Result<(), String> {
    Err("a terminal's name is kept by the terminal service, which this system does not run".into())
}

#[tauri::command]
pub async fn pty_rename(
    app: tauri::AppHandle,
    id: u32,
    name: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || rename(&app, id, name))
        .await
        .map_err(|e| format!("pty_rename: {e}"))?
}

/// Turns off what a killed full-screen program left on — the mouse, focus
/// reports, the alternate screen, the hidden cursor — by writing the prompt's
/// own reset into the terminal's output, so every viewer and every later
/// replay agrees. Blocking: it asks the daemon.
pub(crate) fn reset_modes(id: u32) -> Result<(), String> {
    reset_in(&LIVE, id)
}

fn reset_in(sessions: &Sessions, id: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        let (link, session) = daemon_session(sessions, id)?;
        if !link.reset_modes(&session)? {
            return Err(gone("pty_reset_modes", id));
        }
        log::info!("pty {id}: terminal modes reset");
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let session = sessions
            .read_map()
            .get(&id)
            .cloned()
            .ok_or_else(|| gone("pty_reset_modes", id))?;
        session::reset_local(&session);
        Ok(())
    }
}

#[tauri::command]
pub async fn pty_reset_modes(id: u32) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || reset_modes(id))
        .await
        .map_err(|e| format!("pty_reset_modes: {e}"))?
}

#[cfg(target_os = "macos")]
fn process_cwd(pid: u32) -> Option<String> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: an all-zero proc_vnodepathinfo is a valid value of a C struct
    // of integers and byte arrays; proc_pidinfo fills at most `size` bytes.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is live, writable and exactly `size` bytes long.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    if got != size {
        return None;
    }
    let path = info.pvi_cdir.vip_path.as_flattened();
    let end = path.iter().position(|c| *c == 0)?;
    let bytes: Vec<u8> = path[..end].iter().map(|c| c.to_ne_bytes()[0]).collect();
    String::from_utf8(bytes).ok().filter(|p| !p.is_empty())
}

#[cfg(target_os = "linux")]
fn process_cwd(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()?
        .to_str()
        .map(str::to_owned)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn process_cwd(_pid: u32) -> Option<String> {
    None
}

fn foreground_job(session: &Session) -> bool {
    let shell_pid = session.shell_pid;
    if shell_pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let leader = session.foreground_group();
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

/// Where the agent stands in every live terminal, by id: a page that mounts
/// after a standing was told reads it here. One the attached history left
/// and no live signal has moved since says `replayed`.
#[tauri::command]
pub fn pty_agent_standings(state: tauri::State<PtyState>) -> Vec<AgentNowSignal> {
    standings(&state.sessions)
}

fn standings(sessions: &Sessions) -> Vec<AgentNowSignal> {
    let mut live: Vec<(u32, Arc<Session>)> = sessions
        .read_map()
        .iter()
        .map(|(&id, s)| (id, s.clone()))
        .collect();
    live.sort_unstable_by_key(|(id, _)| *id);
    live.iter().map(|(id, s)| s.standing(*id)).collect()
}

fn idle(sessions: &Sessions) -> bool {
    let live: Vec<Arc<Session>> = sessions.read_map().values().cloned().collect();
    !live.iter().any(|s| foreground_job(s))
}

// pgrep -P exits 0 when shell_pid has at least one child, 1 when none.
#[cfg(unix)]
fn shell_has_children(shell_pid: u32) -> bool {
    children_probe(std::process::Command::new("pgrep").args(["-P", &shell_pid.to_string()]))
}

#[cfg(unix)]
fn children_probe(command: &mut std::process::Command) -> bool {
    match command.output() {
        Ok(output) => match output.status.code() {
            Some(0) => true,
            Some(1) => false,
            _ => {
                log::warn!(
                    "could not check terminal children: probe ended with {}",
                    output.status
                );
                true
            }
        },
        Err(error) => {
            log::warn!("could not check terminal children: {error}");
            true
        }
    }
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
/// filling the replay ring until a tab reattaches; the page gives any that no
/// saved tab claims a tab of its own, and closes none. On a fresh launch
/// these are the sessions the daemon kept from the last one. Fails when the
/// daemon cannot say which shells live: the page then changes no saved tab.
/// A daemon too old to say which a person closed names none,
/// so no saved tab goes.
#[tauri::command]
pub async fn pty_detach_all(
    app: tauri::AppHandle,
    state: tauri::State<'_, PtyState>,
) -> Result<Detached, String> {
    let sessions = state.sessions.clone();
    let next_id = state.next_id.clone();
    let adopted = state.adopted.clone();
    tauri::async_runtime::spawn_blocking(move || {
        adopt_once(&app, &sessions, &next_id, &adopted)?;
        let live = detach_all(&sessions);
        let (closed, ended) = closed_and_ended()?;
        Ok(Detached {
            live,
            closed,
            ended,
        })
    })
    .await
    .map_err(|e| format!("pty_detach_all: {e}"))?
}

/// The same answer as [`pty_detach_all`], asked again by a page whose first
/// read failed, while other tabs show their shells: it cuts
/// none of them off. A shell an old tab names may still be running.
#[tauri::command]
pub async fn pty_shells_read(
    app: tauri::AppHandle,
    state: tauri::State<'_, PtyState>,
) -> Result<Detached, String> {
    #[cfg(feature = "wdio")]
    if crate::wdio_fault::shells_read_fails() {
        return Err("pty_shells_read: failed once by a wdio test fault".to_owned());
    }
    shells_read(app, &state).await
}

async fn shells_read<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: &PtyState,
) -> Result<Detached, String> {
    let sessions = state.sessions.clone();
    let next_id = state.next_id.clone();
    let adopted = state.adopted.clone();
    tauri::async_runtime::spawn_blocking(move || {
        adopt_once(&app, &sessions, &next_id, &adopted)?;
        #[cfg(unix)]
        {
            let link = daemon::link()?;
            retake_lost(link, &sessions, &next_id, |found| {
                session::adopt(&app, link, found)
            })?;
        }
        let live = held_ids(&sessions);
        let (closed, ended) = closed_and_ended()?;
        Ok(Detached {
            live,
            closed,
            ended,
        })
    })
    .await
    .map_err(|e| format!("pty_shells_read: {e}"))?
}

/// Every terminal this process holds whose shell it lost without an exit,
/// asked of the terminal service again: lost to a paused service, the shell
/// may run on, and a read that only re-listed it would bind the pane to the
/// lost connection and say "lost" again. A shell the service still runs is
/// taken back on a new connection, live; one it no longer runs says so; a
/// service that still does not answer fails the read, so no tab changes.
/// A shell let go of here and not taken back is kept as it
/// was, lost, so no tab is left holding nothing while the shell runs on.
#[cfg(unix)]
fn retake_lost(
    link: &'static daemon::Link,
    sessions: &Sessions,
    next_id: &AtomicU32,
    adopt: impl Fn(session::Adoptee) -> Result<Arc<Session>, String>,
) -> Result<(), String> {
    let lost: Vec<(u32, Arc<Session>)> = sessions
        .read_map()
        .iter()
        .filter(|(_, s)| session::is_lost(s))
        .map(|(&id, s)| (id, s.clone()))
        .collect();
    // Every answer first: a service that fails one question changes nothing.
    let mut answered = Vec::with_capacity(lost.len());
    for (id, s) in lost {
        let Some((_, name)) = s.held() else {
            continue;
        };
        let runs = link.running(name).map_err(|why| {
            format!("the terminal service did not answer whether terminal {id}'s shell runs: {why}")
        })?;
        answered.push((id, s, runs));
    }
    // From the let-go to the taking back: no other adoption takes a shell
    // let go of here in between.
    let _one = adopting();
    let mut let_go = Vec::new();
    for (id, s, runs) in answered {
        if runs {
            // Let go of here, so the adoption below takes it in afresh.
            sessions.write_map().remove(&id);
            let_go.push((id, s));
        } else {
            session::lock_sink(&s.sink).ended =
                Some(session::Gone::Lost(session::GONE_WORDS.to_owned()));
        }
    }
    if let_go.is_empty() {
        return Ok(());
    }
    let taken = adopt_all(link, sessions, next_id, adopt);
    let mut map = sessions.write_map();
    for (id, s) in let_go {
        map.entry(id).or_insert(s);
    }
    taken
}

/// The terminals a person closed, and why any other saved shell is gone.
fn closed_and_ended() -> Result<(Vec<u32>, ShellsEnded), String> {
    #[cfg(unix)]
    {
        let link = daemon::link()?;
        Ok((closed_ids(link)?, link.ended()))
    }
    #[cfg(not(unix))]
    Ok((Vec::new(), ShellsEnded::Stopped))
}

/// Every session this process holds, ended or not, left bound as it is.
fn held_ids(sessions: &Sessions) -> Vec<u32> {
    let mut ids: Vec<u32> = sessions.read_map().keys().copied().collect();
    ids.sort_unstable();
    ids
}

/// A notice about the terminal service, as the window shows it once: a title
/// that says what is true and what the person may do, then the detail.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ServiceNotice {
    pub title: &'static str,
    pub words: String,
}

/// Plain words about the terminal service the person should read once, such
/// as a move to this version's service that did not happen.
#[tauri::command]
pub fn pty_service_notice() -> Option<ServiceNotice> {
    #[cfg(unix)]
    {
        daemon::link()
            .ok()
            .and_then(daemon::Link::take_service_notice)
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Why a saved terminal's shell is gone when no person closed it, in the
/// words the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellsEnded {
    /// The computer started again since the service holding it began.
    Restart,
    /// The service holding it stopped, or a launch cannot tell when.
    Stopped,
}

/// What a loading page learns about the shells its saved tabs name. The FE
/// reads these names; `detached_is_the_shape_the_page_reads` locks them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detached {
    /// Every desktop session it may re-bind, ended or not.
    pub live: Vec<u32>,
    /// Terminals a person closed: their saved tabs go.
    pub closed: Vec<u32>,
    /// Why any other saved shell is gone.
    pub ended: ShellsEnded,
}

/// The terminals a person closed while the running daemon has served.
#[cfg(unix)]
fn closed_ids(link: &daemon::Link) -> Result<Vec<u32>, String> {
    let mut ids: Vec<u32> = link
        .closed()?
        .iter()
        .filter_map(|name| daemon::parse_name(name))
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

fn detach_all(sessions: &Sessions) -> Vec<u32> {
    let live: Vec<(u32, Arc<Session>)> = sessions
        .read_map()
        .iter()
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
    /// The ring evicted older output that the screen or its history still
    /// held: see [`fanout::Replay::history_cut`].
    Truncated,
    /// The terminal was opened with no replay ring, so nothing was kept.
    None,
}

/// The FE reads these names; `reattached_is_the_shape_the_page_reads` locks them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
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
    /// The exit code of a shell that ended while no page held it. The page
    /// shows the replay and says the shell ended; no exit is sent, since the
    /// page did not see it happen.
    pub exited: Option<i32>,
    /// Plain words for a shell lost without an exit, such as when the
    /// terminal service stopped. Shown in place of an exit code.
    pub lost: Option<String>,
    /// The size each part of the replay was drawn at, `at` counted in its
    /// bytes. A part read at another width loses the rows a shell wrapped;
    /// empty when no size is known, and the page then reads it at `cols`.
    pub sizes: Vec<hylla_sessions::ring::SizeAt>,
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
    #[cfg(feature = "wdio")]
    if crate::wdio_fault::reattach_fails() {
        return Err(format!(
            "pty_reattach: pty {id}: failed once by a wdio test fault"
        ));
    }
    reattach(&state.sessions, id, on_data, on_exit)
}

fn reattach(
    sessions: &Sessions,
    id: u32,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<Reattached, String> {
    let session = sessions
        .read_map()
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("pty_reattach: no session {id}"))?;
    bind("pty_reattach", &session, id, on_data, on_exit)
}

/// Sends the replay down `on_data` as one message, then binds both channels,
/// all under the sink's lock, so nothing is lost or repeated between.
fn bind(
    cmd: &str,
    session: &Session,
    id: u32,
    on_data: Channel<Response>,
    on_exit: Channel<i32>,
) -> Result<Reattached, String> {
    let (cols, rows) =
        size_of(session).ok_or_else(|| format!("{cmd}: pty {id} size unreadable"))?;
    let mut sink = session::lock_sink(&session.sink);
    let (replayed, replay_bytes, sizes) = match sink.reload.as_ref().map(|r| r.snapshot()) {
        None => (Replayed::None, 0, Vec::new()),
        Some(replay) => {
            let replayed = if replay.history_cut() {
                Replayed::Truncated
            } else {
                Replayed::Full
            };
            let len = replay.bytes.len();
            if len > 0 {
                on_data
                    .send(Response::new(replay.bytes))
                    .map_err(|e| format!("{cmd}: replay to pty {id} failed: {e}"))?;
            }
            (replayed, len, replay.sizes)
        }
    };
    // Gone with nobody to tell: this page is told now, and the session stays
    // until the user closes it, so a page that goes away before its user
    // sees it leaves it for the next. A shell still ending when the page
    // binds tells it through `on_exit`.
    if let Some(gone) = sink.ended.clone() {
        drop(sink);
        let (exited, lost) = match gone {
            session::Gone::Exit(code) => (Some(code), None),
            session::Gone::Lost(words) => (None, Some(words)),
        };
        log::info!("{cmd}: pty {id} reattached as ended: exit {exited:?}, lost {lost:?}");
        return Ok(Reattached {
            cols,
            rows,
            replayed,
            replay_bytes,
            exited,
            lost,
            sizes,
        });
    }
    sink.bind(on_data, on_exit);
    log::info!("{cmd}: pty {id} reattached, replayed={replayed:?} bytes={replay_bytes}");
    Ok(Reattached {
        cols,
        rows,
        replayed,
        replay_bytes,
        exited: None,
        lost: None,
        sizes,
    })
}

/// Quitting keeps every terminal the daemon holds running for the next
/// launch, wherever it was opened, and ends only a shell this
/// process holds itself, which cannot outlive it. Returns how many ended.
pub fn quit_sessions() -> usize {
    quit(&LIVE)
}

/// A terminal the daemon holds lives on into the next launch, wherever it
/// was started.
fn kept_on_quit(s: &Session) -> bool {
    s.outlives_app()
}

fn quit(sessions: &Sessions) -> usize {
    let drained: Vec<(u32, Arc<Session>)> = sessions.write_map().drain().collect();
    let mut ended = 0;
    for (id, s) in drained {
        if kept_on_quit(&s) {
            s.release();
            continue;
        }
        ended += 1;
        if let Err(e) = s.kill() {
            log::debug!("pty quit: kill id={id} returned {e}");
        }
    }
    ended
}

/// Spawns through the production `spawn_command` and registers the session
/// where `pty_open` does, so a remote viewer reads what the real reader and
/// flusher produced. Only the Tauri shell around it is left out.
#[cfg(all(test, unix))]
pub(crate) mod test_support {
    use portable_pty::{CommandBuilder, PtySize};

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

        /// Hands the session's viewers more than the 1 MiB its fanout keeps,
        /// in thousands of chunks and without yielding, as a program printing
        /// faster than they read: a viewer of a narrow fanout falls behind and
        /// is resynced from a cut replay.
        pub(crate) fn outrun_viewers(&self) {
            let fanout = self.session.fanout.as_ref().expect("a shared session");
            let lines = b"history line\r\n".repeat(36);
            for _ in 0..4096 {
                fanout.publish(&lines);
            }
        }

        /// Hands the session's viewers `chunk` as if the program printed it.
        pub(crate) fn tell_viewers(&self, chunk: &[u8]) {
            let fanout = self.session.fanout.as_ref().expect("a shared session");
            fanout.publish(chunk);
        }

        /// The program's process id: this test's own child.
        pub(crate) fn pid(&self) -> u32 {
            self.session.shell_pid
        }

        /// The session's sizing turn, as a resize under way holds it.
        pub(super) fn sizing(&self) -> session::Sizing<'_> {
            self.session.sizing()
        }
    }

    impl Drop for Spawned {
        fn drop(&mut self) {
            self.map.write().unwrap().remove(&self.id);
            // An already-exited child has nothing left to kill.
            let _ = self.session.kill();
        }
    }

    pub(crate) fn spawn(id: u32, cmd: CommandBuilder, on_data: Channel<Response>) -> Spawned {
        spawn_in(LIVE.clone(), id, cmd, on_data, Channel::new(|_| Ok(())))
    }

    /// Registers into `map` rather than `LIVE`, so a test that reaps a whole
    /// map never kills a sibling test's sessions.
    pub(crate) fn spawn_in(
        map: Sessions,
        id: u32,
        cmd: CommandBuilder,
        on_data: Channel<Response>,
        on_exit: Channel<i32>,
    ) -> Spawned {
        spawn_rings(map, id, cmd, on_data, on_exit, true, Some(1 << 20))
    }

    /// `phone_link`: whether a phone-link row declares the fanout bounds.
    pub(crate) fn spawn_rings(
        map: Sessions,
        id: u32,
        cmd: CommandBuilder,
        on_data: Channel<Response>,
        on_exit: Channel<i32>,
        phone_link: bool,
        reload_ring_bytes: Option<usize>,
    ) -> Spawned {
        spawn_declared(
            map,
            id,
            cmd,
            on_data,
            on_exit,
            phone_link.then_some("256"),
            reload_ring_bytes,
        )
    }

    /// What `tests/fixtures/resize_listener.mjs` prints once Node reports the
    /// terminal back at the size it was opened at: the program redrew at it.
    pub(crate) const REDRAWN_AT_ITS_SIZE: &[u8] = b"resized-80x24";

    pub(crate) enum Flood {
        /// Prints past the 1 MiB the fanout keeps before it says it is ready.
        AtStart,
        Never,
    }

    /// `tests/fixtures/resize_listener.mjs` on a desktop terminal: a real
    /// Node program, which redraws only when Node reports a resize, as ink and
    /// so Claude Code do. Its fanout holds two unread chunks per viewer, so
    /// [`Spawned::outrun_viewers`] makes a viewer fall behind.
    pub(crate) fn resize_listener(id: u32, flood: Flood, on_data: Channel<Response>) -> Spawned {
        let mut program = CommandBuilder::new("node");
        program.arg(
            std::path::Path::new(hylla_config::source_root::test_package_dir_str())
                .join("tests/fixtures/resize_listener.mjs"),
        );
        if matches!(flood, Flood::AtStart) {
            program.arg("flood");
        }
        spawn_declared(
            LIVE.clone(),
            id,
            program,
            on_data,
            Channel::new(|_| Ok(())),
            Some("2"),
            Some(1 << 20),
        )
    }

    /// `broadcast_chunks`: `None` when no phone-link row declares the fanout.
    fn spawn_declared(
        map: Sessions,
        id: u32,
        cmd: CommandBuilder,
        on_data: Channel<Response>,
        on_exit: Channel<i32>,
        broadcast_chunks: Option<&str>,
        reload_ring_bytes: Option<usize>,
    ) -> Spawned {
        let mut cascade = hylla_config::Cascade::new();
        if let Some(chunks) = broadcast_chunks {
            cascade.push(hylla_config::Layer::from_pairs(
                [
                    ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "1048576"),
                    ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", chunks),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned())),
            ));
        }
        let reaped = map.clone();
        let host = SessionHost {
            on_agent: Box::new(|_| {}),
            on_standing: Box::new(|_| {}),
            on_reaped: Box::new(move || {
                reaped.write().unwrap().remove(&id);
            }),
            on_lost: Box::new(|_| {}),
            on_exited: Box::new(|| {}),
            on_program: Box::new(|| {}),
            on_input_dropped: Box::new(|_| {}),
        };
        let (session, _) = spawn_command(
            id,
            &cascade,
            cmd,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            reload_ring_bytes,
            Some((on_data, on_exit)),
        )
        .expect("the production spawn");
        map.write().unwrap().insert(id, session.clone());
        Spawned { id, session, map }
    }

    pub(crate) fn desktop_write(id: u32, bytes: &[u8]) -> Result<(), String> {
        write_by_id(&LIVE, id, bytes)
    }

    /// What quitting the app does to terminal `id`, through the production
    /// quit, on a map holding it alone so a sibling test's terminals are
    /// untouched. Returns once this launch has let go of it, so a relaunch
    /// in the same process is not undone by this launch's late cleanup.
    pub(crate) fn quit_one(id: u32) -> usize {
        let one = Sessions::default();
        let Some(held) = LIVE.write().unwrap().remove(&id) else {
            return 0;
        };
        one.write().unwrap().insert(id, held.clone());
        let ended = quit(&one);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !held.exited.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "pty {id} never let go"
            );
            thread::sleep(std::time::Duration::from_millis(10));
        }
        // The reap after the flag is a few locks; it runs well inside this.
        thread::sleep(std::time::Duration::from_millis(200));
        ended
    }

    /// The next launch taking back what the daemon holds into `LIVE`, by the
    /// production adoption.
    pub(crate) fn relaunch<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<(), String> {
        use tauri::Manager;
        let state = app.state::<PtyState>();
        let link = daemon::link()?;
        adopt_from(link, &LIVE, &state.next_id, |found| {
            session::adopt(app, link, found)
        })
    }

    /// The terminals a desktop page loading now gives tabs, as
    /// `pty_detach_all` answers it.
    pub(crate) fn desktop_tabs() -> Vec<u32> {
        detach_all(&LIVE)
    }

    /// The desktop window handing over its kept tabs, as `pty_kept_set` does
    /// on a real window's handle, which a mock app has none of.
    pub(crate) fn keep(tabs: Vec<KeptTab>) -> Result<(), String> {
        *KEPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = checked_kept(tabs)?;
        Ok(())
    }

    /// A desktop tab binding terminal `id`, as `pty_reattach` does.
    pub(crate) fn desktop_reattach(
        id: u32,
        on_data: Channel<Response>,
    ) -> Result<Reattached, String> {
        reattach(&LIVE, id, on_data, Channel::new(|_| Ok(())))
    }

    /// The desktop window resizing its terminal, as `pty_resize` does.
    pub(crate) fn desktop_resize(id: u32, cols: u16, rows: u16) -> Result<(), String> {
        resize_desktop(&LIVE, id, cols, rows)
    }

    thread_local! {
        static CLOSE_PANICS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    }

    /// While held, closing terminal `id` on this thread panics, as a close
    /// that fails inside the terminal's own code would.
    pub(crate) struct ClosePanics;

    impl Drop for ClosePanics {
        fn drop(&mut self) {
            CLOSE_PANICS.with(|told| told.set(None));
        }
    }

    pub(crate) fn close_panics(id: u32) -> ClosePanics {
        CLOSE_PANICS.with(|told| told.set(Some(id)));
        ClosePanics
    }

    /// Called first in every close: panics only for the terminal that
    /// `close_panics` named on this thread.
    pub(super) fn panic_if_told(id: u32) {
        if CLOSE_PANICS.with(std::cell::Cell::get) == Some(id) {
            panic!("pty {id}: this test's close panics");
        }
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

    use portable_pty::{CommandBuilder, PtySize};

    use super::test_support::{spawn_in, spawn_rings};
    use super::*;

    #[test]
    fn an_unavailable_children_probe_requires_close_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let mut command = std::process::Command::new(directory.path().join("missing-pgrep"));
        assert!(children_probe(&mut command));
    }

    #[test]
    fn a_failed_or_interrupted_children_probe_requires_close_confirmation() {
        for script in ["exit 2", "exit 3", "kill -TERM $$"] {
            let mut command = std::process::Command::new("/bin/sh");
            command.args(["-c", script]);
            assert!(children_probe(&mut command), "probe: {script}");
        }
    }

    #[test]
    fn only_a_no_children_probe_result_allows_close_without_confirmation() {
        for (code, children) in [(0, true), (1, false)] {
            let mut command = std::process::Command::new("/bin/sh");
            command.args(["-c", &format!("exit {code}")]);
            assert_eq!(children_probe(&mut command), children);
        }
    }

    fn kept(id: u32, name: &str, why: KeptWhy) -> KeptTab {
        KeptTab {
            id,
            name: name.to_owned(),
            why,
        }
    }

    /// A desktop tab whose shell ended with nobody closing it is still one of
    /// the desktop's terminals, so a phone lists it, ended, under the
    /// tab's own name. A live terminal holding the number is that terminal.
    #[test]
    fn a_phone_lists_the_desktops_kept_tabs_beside_its_live_terminals() {
        let live = vec![RemoteSessionInfo {
            id: 4,
            cols: 80,
            rows: 24,
            shell_pid: 900,
        }];
        let listed = phone_listing(
            &live,
            &[
                kept(7, "workspace", KeptWhy::Stopped),
                kept(4, "stale", KeptWhy::Restart),
            ],
            &HashMap::new(),
        );
        assert_eq!(
            listed,
            serde_json::json!([
                { "id": 4, "cols": 80, "rows": 24, "shell_pid": 900 },
                {
                    "id": 7, "cols": 0, "rows": 0, "shell_pid": 0,
                    "kept": { "name": "workspace", "why": "stopped" }
                },
            ])
        );
    }

    /// A new shell started in a kept tab's place, from the desktop's own tab or
    /// a phone's, says which tab it took the place of, so every phone showing
    /// that tab follows it there; the tab it filled is no longer kept.
    #[test]
    fn a_shell_started_in_a_kept_tabs_place_names_it_and_the_tab_is_not_listed_ended() {
        let live = vec![RemoteSessionInfo {
            id: 9,
            cols: 80,
            rows: 24,
            shell_pid: 900,
        }];
        let listed = phone_listing(
            &live,
            &[kept(7, "workspace", KeptWhy::Restart)],
            &HashMap::from([(9, 7), (11, 3)]),
        );
        assert_eq!(
            listed,
            serde_json::json!([
                { "id": 9, "cols": 80, "rows": 24, "shell_pid": 900, "replaces": 7 },
            ])
        );
    }

    /// A page listening for another name would never read again when a phone
    /// asks it to.
    #[test]
    fn ts_read_again_event_matches_the_rust_name() {
        let src = include_str!("../../../../src/modules/terminal/lib/reattach.ts");
        let declared = src
            .lines()
            .find_map(|l| l.strip_prefix("export const READ_AGAIN_EVENT = "))
            .expect("READ_AGAIN_EVENT declared in reattach.ts");
        assert_eq!(
            declared.trim().trim_end_matches(';'),
            format!("{READ_AGAIN_EVENT:?}")
        );
    }

    /// The window says why each tab's shell ended in words this side knows;
    /// anything else is refused whole, so no list carries a reason nobody can
    /// say, and a nameless tab would be a row nobody can find.
    #[test]
    fn a_kept_tab_names_itself_and_gives_a_known_reason() {
        let unknown = serde_json::from_value::<KeptTab>(
            serde_json::json!({ "id": 7, "name": "workspace", "why": "later" }),
        );
        assert!(unknown.is_err(), "{unknown:?}");
        assert_eq!(
            checked_kept(vec![kept(7, " \u{7}", KeptWhy::Unread)]),
            Err("pty_kept_set: tab 7 has no name".to_owned())
        );
        assert_eq!(
            checked_kept(vec![kept(7, "a\u{1b}[2Jb", KeptWhy::Restart)]),
            Ok(vec![kept(7, "a [2Jb", KeptWhy::Restart)])
        );
    }

    /// A shell started in a kept tab's place says which tab it fills, so the
    /// desktop puts it there instead of in a new tab.
    #[test]
    fn an_opened_terminal_names_the_kept_tab_it_replaces() {
        let fills = Opened {
            id: 9,
            shell_pid: 1,
            space: None,
            replaces: Some(7),
        };
        let fresh = Opened {
            space: Some("work".into()),
            replaces: None,
            ..fills
        };
        assert_eq!(
            [
                serde_json::to_value(fills).expect("json"),
                serde_json::to_value(fresh).expect("json"),
            ],
            [
                serde_json::json!({ "id": 9, "shellPid": 1, "replaces": 7 }),
                serde_json::json!({ "id": 9, "shellPid": 1, "space": "work" }),
            ]
        );
    }

    /// A process's folder is read from the system, by its real path; a pid
    /// with no process reads as unknown, never as some other folder.
    #[test]
    fn a_process_folder_is_read_from_the_system() {
        let here = std::env::current_dir()
            .and_then(std::fs::canonicalize)
            .expect("this test's folder");
        let read = process_cwd(std::process::id()).expect("readable");
        assert_eq!(
            std::fs::canonicalize(&read).expect("a real folder"),
            here,
            "{read}"
        );
        assert_eq!(process_cwd(u32::try_from(i32::MAX).expect("fits")), None);
    }

    fn cat() -> CommandBuilder {
        CommandBuilder::new("cat")
    }

    fn sh() -> CommandBuilder {
        let mut sh = CommandBuilder::new("/bin/sh");
        sh.env("PS1", "$ ");
        sh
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

    /// Every live terminal's standing, by id: a page that mounts late reads a
    /// wait it missed, and a terminal with no agent reads as none. A shell
    /// this process started has no history, so none is replayed.
    #[cfg(unix)]
    #[test]
    fn the_standings_name_every_live_terminal_by_id() {
        let map = Sessions::default();
        let (page, data) = recording();
        let (_, exit) = quiet();
        let _waiting = spawn_in(map.clone(), 46, sh(), data, exit);
        let (_, data) = recording();
        let (_, exit) = quiet();
        let _plain = spawn_in(map.clone(), 45, sh(), data, exit);
        type_into(
            &map,
            46,
            "printf '\\033]777;notify;Hylla;attention\\007'; echo as$((1+1))ked\n",
        );
        wait_for("the wait's mark", || has(&page, "as2ked"));

        let mut waiting = AgentNowSignal::of(46, None);
        (waiting.agent, waiting.state) = (Some("claude".into()), Some("attention"));
        assert_eq!(standings(&map), vec![AgentNowSignal::of(45, None), waiting]);
    }

    /// A shell this process holds itself, as on Windows: the reset goes out
    /// as its output does, to the page and into what a reload replays.
    #[test]
    fn a_local_shells_reset_reaches_the_page_and_the_reload() {
        use hylla_sessions::modes::PROMPT_RESET;
        let map = Sessions::default();
        let (page, data) = recording();
        let (_, exit) = quiet();
        let _shell = spawn_in(map.clone(), 33, cat(), data, exit);
        let session = map.read().unwrap()[&33].clone();
        session::reset_local(&session);
        let seen = |bytes: &[u8]| bytes.windows(PROMPT_RESET.len()).any(|w| w == PROMPT_RESET);
        wait_for("the reset on the page", || seen(&page.lock().unwrap()));
        let replay = session::lock_sink(&session.sink)
            .reload
            .as_ref()
            .expect("a reload ring")
            .snapshot();
        assert!(seen(&replay.bytes), "a reload would not replay the reset");
    }

    #[test]
    fn a_reload_reattaches_a_live_shell_with_its_screen_and_its_exit() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (old_page, old_data) = recording();
        let (old_exits, old_exit) = exits();
        let shell = spawn_in(map.clone(), 11, cat(), old_data, old_exit);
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

    /// "Try again" on a tab whose shells could not be read asks again while
    /// other tabs show their shells: the read must cut none of them off.
    #[test]
    fn reading_the_shells_again_names_every_one_and_cuts_no_page_off() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (page, data) = recording();
        let (_, exit) = exits();
        let shell = spawn_in(map.clone(), 12, cat(), data, exit);
        type_into(&map, 12, "before-read\n");
        wait_for("the page's echo", || has(&page, "before-read"));

        assert_eq!(held_ids(&map), vec![12]);
        type_into(&map, 12, "after-read\n");
        wait_for("the page still hears its shell", || {
            has(&page, "after-read")
        });
        assert!(shell.alive(), "a read kills nothing");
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
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (data, exit) = quiet();
        let shell = spawn_rings(map.clone(), 71, cat(), data, exit, false, Some(1 << 20));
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
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _shell = spawn_rings(
            map.clone(),
            74,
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

    /// A ring that evicted output, then saw the screen and its history
    /// cleared: nothing older is anywhere, so the page is not told it was
    /// trimmed. The same lines with no clear still say so.
    #[test]
    fn a_cut_ring_after_a_clear_reattaches_as_full() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let overflow = "i=0; while [ $i -lt 400 ]; do echo xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; i=$((i+1)); done\n";
        let mut got = Vec::new();
        for (id, clear) in [(75, true), (76, false)] {
            let (first, data) = recording();
            let (_, exit) = quiet();
            let _shell = spawn_rings(
                map.clone(),
                id,
                sh(),
                data,
                exit,
                false,
                Some(session::MIN_RELOAD_RING_BYTES),
            );
            type_into(&map, id, overflow);
            if clear {
                type_into(&map, id, "printf '\\033[H\\033[2J\\033[3J'\n");
            }
            type_into(&map, id, "echo af$((1+1))ter\n");
            wait_for("the tail on the first page", || has(&first, "af2ter"));
            let (page, data) = recording();
            let (_, exit) = quiet();
            detach_all(&map);
            let reattached = reattach(&map, id, data, exit).expect("reattach");
            assert!(has(&page, "af2ter"), "id {id}: the replay holds the tail");
            got.push(reattached.replayed);
        }
        assert_eq!(got, [Replayed::Full, Replayed::Truncated]);
    }

    #[test]
    fn a_terminal_opened_without_a_reload_ring_reattaches_with_nothing_kept() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _shell = spawn_rings(map.clone(), 72, cat(), data, exit, true, None);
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
                on_standing: Box::new(|_| {}),
                on_reaped: Box::new(|| {}),
                on_lost: Box::new(|_| {}),
                on_exited: Box::new(|| {}),
                on_program: Box::new(|| {}),
                on_input_dropped: Box::new(|_| {}),
            };
            let (data, exit) = quiet();
            let err = match session::spawn_command(
                73,
                &hylla_config::Cascade::new(),
                cat(),
                PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                host,
                Some(bytes),
                Some((data, exit)),
            ) {
                Err(e) => e,
                Ok(_) => panic!("a {bytes}-byte ring spawned a shell"),
            };
            assert!(err.contains(RELOAD_RING_KEY), "{err}");
            assert!(err.contains(&min.to_string()), "{err}");
        }
    }

    /// The host hears each command the shell marks starting or ending, so
    /// the lists naming the running program follow it, and hears the shell's
    /// own exit once, so the lists show it ended.
    #[test]
    fn a_shells_command_marks_and_its_own_exit_reach_its_host() {
        let _fresh = crate::modules::remote::testing::fresh();
        use std::sync::atomic::AtomicUsize;
        const ID: u32 = 4174;
        let map = Sessions::default();
        let changes = Arc::new(AtomicUsize::new(0));
        let exits = Arc::new(AtomicUsize::new(0));
        let (changed, exited) = (changes.clone(), exits.clone());
        let host = session::SessionHost {
            on_agent: Box::new(|_| {}),
            on_standing: Box::new(|_| {}),
            on_reaped: Box::new(|| {}),
            on_lost: Box::new(|_| {}),
            on_exited: Box::new(move || {
                exited.fetch_add(1, Ordering::SeqCst);
            }),
            on_program: Box::new(move || {
                changed.fetch_add(1, Ordering::SeqCst);
            }),
            on_input_dropped: Box::new(|_| {}),
        };
        let (data, exit) = quiet();
        let (shell, _) = session::spawn_command(
            ID,
            &hylla_config::Cascade::new(),
            sh(),
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            host,
            None,
            Some((data, exit)),
        )
        .expect("the production spawn");
        map.write().unwrap().insert(ID, shell);
        // The typed line echoes backslashes, never an escape, so only the
        // printed marks count. A real command runs between its two marks, so
        // they arrive in separate reads; marks sharing one read are one change.
        type_into(
            &map,
            ID,
            "printf '\\033]133;C;sleep 1\\007'; sleep 1; printf '\\033]133;D;0\\007'\n",
        );
        let marked = std::panic::catch_unwind(|| {
            wait_for("both marks", || changes.load(Ordering::SeqCst) >= 2)
        })
        .is_ok();
        let before_exit = exits.load(Ordering::SeqCst);
        type_into(&map, ID, "exit 3\n");
        let ended =
            std::panic::catch_unwind(|| wait_for("the exit", || exits.load(Ordering::SeqCst) >= 1))
                .is_ok();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            (
                marked,
                changes.load(Ordering::SeqCst),
                before_exit,
                ended,
                exits.load(Ordering::SeqCst)
            ),
            (true, 2, 0, true, 1)
        );
        let held = map.write().unwrap().remove(&ID);
        if let Some(s) = held {
            session::drop_session(s);
        }
    }

    /// A shell that ended during a reload, with no page to tell, stays until
    /// the user closes it: every page that reattaches gets its screen and its
    /// exit code, never a silent new shell in its place.
    #[test]
    fn a_shell_that_ended_with_no_page_is_reported_ended_until_it_is_closed() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (data, exit) = quiet();
        let _shell = spawn_in(map.clone(), 76, sh(), data, exit);
        type_into(&map, 76, "echo bye-$((6*7))\n");
        thread::sleep(Duration::from_millis(300));
        detach_all(&map);
        type_into(&map, 76, "exit 5\n");
        wait_for("the shell to be held as ended", || {
            map.read()
                .unwrap()
                .get(&76)
                .is_some_and(|s| session::lock_sink(&s.sink).ended.is_some())
        });

        // A page that saw it and then went away (a reload, a quit) leaves it
        // for the next.
        for page_no in 0..2 {
            let (page, data) = recording();
            let (exits, exit) = exits();
            let got = reattach(&map, 76, data, exit).expect("reattach");
            assert_eq!(
                (got.exited, got.lost.as_deref()),
                (Some(5), None),
                "page {page_no}"
            );
            assert!(
                has(&page, "bye-42"),
                "page {page_no}: the screen comes back"
            );
            assert!(
                exits.lock().unwrap().is_empty(),
                "page {page_no}: no exit the page never saw"
            );
            assert_eq!(detach_all(&map), vec![76], "page {page_no}: it went");
        }
    }

    /// A shell ending while its page is being bound tells that page through
    /// its exit channel; either order ends in the page hearing it once.
    #[test]
    fn a_page_bound_as_the_shell_ends_hears_the_exit() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (data, exit) = quiet();
        let shell = spawn_in(map.clone(), 77, cat(), data, exit);
        detach_all(&map);
        shell.mark_exited();
        let (_, data) = recording();
        let (exits, exit) = exits();
        let got = reattach(&map, 77, data, exit).expect("reattach");
        assert_eq!(got.exited, None, "not ended yet, so bound");
        type_into(&map, 77, "\x04");
        wait_for("the exit", || !exits.lock().unwrap().is_empty());
    }

    /// The window's command hands over what the app's link says, once: a
    /// second ask has nothing new, so the window shows it one time.
    #[cfg(unix)]
    #[test]
    fn the_service_notice_command_says_the_links_notice_once() {
        let link = daemon::link().expect("the test link");
        daemon::test_support::tell_ended(link, "terminal 9 ended in the move");
        let told = pty_service_notice().expect("the command says the notice");
        assert_eq!(
            told.title,
            "Some terminals may have ended in the update. Check your tabs."
        );
        assert!(
            told.words.contains("terminal 9 ended in the move"),
            "{told:?}"
        );
        assert_eq!(pty_service_notice(), None, "a notice is said once");
    }

    #[test]
    fn detached_is_the_shape_the_page_reads() {
        let shape = |ended| {
            serde_json::to_value(Detached {
                live: vec![4, 7],
                closed: vec![3],
                ended,
            })
            .expect("serializes")
        };
        assert_eq!(
            [ShellsEnded::Restart, ShellsEnded::Stopped].map(shape),
            ["restart", "stopped"].map(|word| {
                serde_json::json!({ "live": [4, 7], "closed": [3], "ended": word })
            })
        );
    }

    #[test]
    fn reattached_is_the_shape_the_page_reads() {
        let shape = |(replayed, exited, lost): (Replayed, Option<i32>, Option<&str>)| {
            serde_json::to_value(Reattached {
                cols: 80,
                rows: 24,
                replayed,
                replay_bytes: 5,
                exited,
                lost: lost.map(str::to_owned),
                sizes: vec![hylla_sessions::ring::SizeAt {
                    at: 2,
                    cols: 30,
                    rows: 20,
                }],
            })
            .expect("serializes")
        };
        assert_eq!(
            [
                (Replayed::Full, None, None),
                (Replayed::Truncated, None, Some("gone")),
                (Replayed::None, Some(3), None),
            ]
            .map(shape),
            [
                ("full", None, None),
                ("truncated", None, Some("gone")),
                ("none", Some(3), None)
            ]
            .map(|(word, exited, lost)| {
                serde_json::json!({
                    "cols": 80,
                    "rows": 24,
                    "replayed": word,
                    "replayBytes": 5,
                    "exited": exited,
                    "lost": lost,
                    "sizes": [{ "at": 2, "cols": 30, "rows": 20 }],
                })
            })
        );
    }

    #[test]
    fn a_page_that_refuses_output_leaves_the_shell_reattachable() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let refusing =
            Channel::<Response>::new(|_| Err(tauri::Error::AssetNotFound("gone page".into())));
        let (_, exit) = quiet();
        let _shell = spawn_in(map.clone(), 61, cat(), refusing, exit);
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
    fn a_reattach_refuses_an_unknown_id() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let err = reattach(&map, 99, data, exit).expect_err("no such pty");
        assert!(err.contains("no session 99"), "{err}");
    }

    /// A page listening for another name would never give a terminal a phone
    /// started a tab.
    #[test]
    fn ts_opened_event_matches_the_rust_name() {
        let src = include_str!("../../../../src/modules/terminal/lib/openedElsewhere.ts");
        let declared = src
            .lines()
            .find_map(|l| l.strip_prefix("export const OPENED_EVENT = "))
            .expect("OPENED_EVENT declared in openedElsewhere.ts");
        assert_eq!(
            declared.trim().trim_end_matches(';'),
            format!("{OPENED_EVENT:?}")
        );
    }

    #[test]
    fn ts_sessions_and_renamed_events_match_the_rust_names() {
        let src = include_str!("../../../../src/modules/terminal/lib/terminalNames.ts");
        let declared = |name: &str| {
            let prefix = format!("export const {name} = ");
            src.lines()
                .find_map(|l| l.strip_prefix(prefix.as_str()))
                .map(|v| v.trim().trim_end_matches(';').to_owned())
        };
        assert_eq!(
            (declared("SESSIONS_EVENT"), declared("RENAMED_EVENT")),
            (
                Some(format!("{SESSIONS_EVENT:?}")),
                Some(format!("{RENAMED_EVENT:?}"))
            )
        );
    }

    /// Shells this process holds itself die with it.
    #[test]
    fn quitting_ends_every_shell_this_process_holds_itself() {
        let map = Sessions::default();
        let (data, exit) = quiet();
        let first = spawn_in(map.clone(), 51, cat(), data, exit);
        let (data, exit) = quiet();
        let second = spawn_in(map.clone(), 52, cat(), data, exit);
        assert_eq!(quit(&map), 2);
        wait_for("both shells to end", || !first.alive() && !second.alive());
    }

    #[test]
    fn a_background_job_requires_close_confirmation_without_holding_the_foreground() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (page, data) = recording();
        let (_, exit) = quiet();
        let mut command = CommandBuilder::new("/bin/sh");
        command.arg("-i");
        let shell = spawn_in(map.clone(), 42, command, data, exit);
        wait_for("an idle prompt", || idle(&map));
        let pid = map.read().unwrap().get(&42).expect("open shell").shell_pid;
        assert!(!shell_has_children(pid));
        type_into(&map, 42, "sleep 30 & echo bg-$((1+1)) $!\n");
        let mut job = None;
        wait_for("the background job's identity", || {
            let seen = String::from_utf8_lossy(&page.lock().unwrap()).into_owned();
            job = seen
                .rsplit("bg-2 ")
                .next()
                .filter(|_| seen.contains("bg-2 "))
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|n| n.parse::<u32>().ok());
            job.is_some()
        });
        let job = job.expect("the shell named its child");
        let discovered = std::process::Command::new("pgrep")
            .args(["-P", &pid.to_string()])
            .output()
            .expect("pgrep runs");
        assert!(discovered.status.success(), "pgrep discovered a child");
        assert!(String::from_utf8_lossy(&discovered.stdout)
            .lines()
            .any(|line| line.parse::<u32>().ok() == Some(job)));
        assert!(shell_has_children(pid));
        assert!(idle(&map), "a background job does not own the tty");
        let closed = map.write().unwrap().remove(&42).expect("open shell");
        drop(shell);
        close_session(42, closed);
    }

    #[test]
    fn idle_is_false_while_a_job_holds_the_foreground() {
        let _fresh = crate::modules::remote::testing::fresh();
        let map = Sessions::default();
        let (data, exit) = quiet();
        let mut sh = CommandBuilder::new("/bin/sh");
        sh.arg("-i");
        let _shell = spawn_in(map.clone(), 41, sh, data, exit);
        wait_for("an idle prompt", || idle(&map));
        type_into(&map, 41, "sleep 30\n");
        wait_for("a foreground job", || !idle(&map));
    }

    /// A resize already under way when a repaint reads the size is never lost:
    /// the repaint grows from it, and a resize under way as the repaint ends is
    /// the size it ends at. Each in-flight resize holds the session's sizing
    /// turn, as every resize does, while the repaint is sent in.
    #[test]
    fn a_resize_under_way_as_a_repaint_reads_the_size_is_kept() {
        const ID: u32 = 7711;
        let (data, _exit) = quiet();
        let spawned = test_support::spawn(ID, cat(), data);
        let remote = remote_attach(ID).expect("a shared session").session;
        let in_flight = |cols, rows, then: Box<dyn FnOnce() + Send>| {
            let turn = spawned.sizing();
            then();
            // Long enough for a repaint that reads outside the turn to read.
            thread::sleep(Duration::from_millis(200));
            turn.resize(cols, rows).expect("the in-flight resize");
        };

        let grower = remote.clone();
        let (grown_tx, grown_rx) = std::sync::mpsc::channel();
        in_flight(
            100,
            30,
            Box::new(move || {
                thread::spawn(move || grown_tx.send(grower.grow()).expect("the test listens"));
            }),
        );
        let grown = grown_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the grow finishes")
            .expect("grown");
        let mid_hold = live_size(ID);

        let restorer = remote.clone();
        let (restored_tx, restored_rx) = std::sync::mpsc::channel();
        in_flight(
            120,
            40,
            Box::new(move || {
                thread::spawn(move || {
                    restored_tx
                        .send(restorer.restore(grown))
                        .expect("the test listens")
                });
            }),
        );
        let restored = restored_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the restore finishes");

        assert_eq!(
            (mid_hold, restored, live_size(ID)),
            (Some((100, 31)), Ok(()), Some((120, 40)))
        );
    }

    /// The reader counts each chunk it reads from the program, and a grow
    /// reports a count read after its resize call: every chunk counted before
    /// the grow is in it, and nothing counted after the grow returned.
    #[test]
    fn the_output_count_rises_as_the_program_prints_and_a_grow_reports_it() {
        const ID: u32 = 7712;
        let (data, _exit) = quiet();
        let _spawned = test_support::spawn(ID, cat(), data);
        let remote = remote_attach(ID).expect("a shared session").session;
        let output = remote.output().expect("a live session");
        let before = output.count();
        remote.write(b"printed\n").expect("typed");
        wait_for("the program's output counted", || output.count() > before);
        let risen = output.count();
        let grown = remote.grow().expect("grown");
        let after = output.count();
        assert!(
            (risen..=after).contains(&grown.printed()),
            "{risen} <= {} <= {after}",
            grown.printed()
        );
        remote.restore(grown).expect("restored");
    }

    /// A real session daemon, served from this process on a socket of the
    /// test's own, driven the way a launch, a quit and the next launch do.
    mod daemon_backed {
        use super::*;
        use crate::modules::pty::daemon::test_support::private;
        use crate::modules::pty::daemon::Link;

        fn host(map: &Sessions, id: u32) -> session::SessionHost {
            host_telling(map, id, Arc::default())
        }

        type Lost = Arc<std::sync::Mutex<Vec<session::Lost>>>;

        /// A host whose lost-shell words land in `lost`, as the page's would.
        fn host_telling(map: &Sessions, id: u32, lost: Lost) -> session::SessionHost {
            let reaped = map.clone();
            session::SessionHost {
                on_agent: Box::new(|_| {}),
                on_standing: Box::new(|_| {}),
                on_reaped: Box::new(move || {
                    reaped.write().unwrap().remove(&id);
                }),
                on_lost: Box::new(move |words| lost.lock().unwrap().push(words)),
                on_exited: Box::new(|| {}),
                on_program: Box::new(|| {}),
                on_input_dropped: Box::new(|_| {}),
            }
        }

        fn open_in(
            link: &'static Link,
            map: &Sessions,
            id: u32,
            data: Channel<Response>,
            exit: Channel<i32>,
        ) -> Arc<Session> {
            try_open(link, map, id, &sh(), Some((data, exit)), Lost::default())
                .expect("the daemon starts the shell")
        }

        /// A desktop terminal whose lost-shell words land in `lost`.
        fn open_telling(
            link: &'static Link,
            map: &Sessions,
            id: u32,
            data: Channel<Response>,
            exit: Channel<i32>,
            lost: Lost,
        ) -> Arc<Session> {
            try_open(link, map, id, &sh(), Some((data, exit)), lost)
                .expect("the daemon starts the shell")
        }

        /// `page`: `None` for a terminal no window asked for, as a phone's.
        fn try_open(
            link: &'static Link,
            map: &Sessions,
            id: u32,
            cmd: &CommandBuilder,
            page: Option<session::Page>,
            lost: Lost,
        ) -> Result<Arc<Session>, String> {
            try_open_with(
                link,
                map,
                id,
                cmd,
                page,
                lost,
                &hylla_config::Cascade::new(),
            )
        }

        /// A phone can list it only with a declared fanout to serve from.
        fn shared() -> hylla_config::Cascade {
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(hylla_config::Layer::from_pairs(
                [
                    (
                        "HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES".to_owned(),
                        "65536".to_owned(),
                    ),
                    (
                        "HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS".to_owned(),
                        "16".to_owned(),
                    ),
                ]
                .into_iter(),
            ));
            cascade
        }

        fn try_open_with(
            link: &'static Link,
            map: &Sessions,
            id: u32,
            cmd: &CommandBuilder,
            page: Option<session::Page>,
            lost: Lost,
            cascade: &hylla_config::Cascade,
        ) -> Result<Arc<Session>, String> {
            let session = session::spawn_daemon(
                link,
                id,
                cascade,
                cmd,
                portable_pty::PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                host_telling(map, id, lost),
                Some(1 << 20),
                page,
            )?;
            map.write().unwrap().insert(id, session.clone());
            Ok(session)
        }

        /// The next launch: a fresh map and id counter, filled from the daemon.
        fn relaunch(link: &'static Link) -> (Sessions, AtomicU32) {
            let map = Sessions::default();
            let next = AtomicU32::new(1);
            adopt_from(link, &map, &next, |found| {
                let id = found.id;
                session::adopt_with(link, found, None, host(&map, id))
            })
            .expect("adoption");
            (map, next)
        }

        /// The service announces a terminal as this process opens it, before
        /// the opener holds it in its map: an adoption then would take the
        /// terminal from its opener. Once the open is over, it is adoptable.
        ///
        /// Red: drop the `opening()` check in `adopt_listed`.
        #[test]
        fn a_terminal_this_process_is_opening_is_never_adopted_from_under_it() {
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 41, data, exit);
            drop(session);
            quit(&map);

            let held = Opening::new(41);
            let (while_opening, _) = relaunch(link);
            let taken_while_opening = while_opening.read().unwrap().contains_key(&41);
            drop(held);
            let (after, _) = relaunch(link);
            let taken_after = after.read().unwrap().contains_key(&41);
            if let Some(s) = after.read().unwrap().get(&41) {
                s.kill().expect("end the shell");
            }

            assert_eq!((taken_while_opening, taken_after), (false, true));
        }

        /// The follower checks a terminal before it waits its turn to adopt:
        /// another adoption may take the terminal in, and the person close
        /// it, in between. The service still lists a closed terminal until
        /// its shell is gone, so the adoption must not bring its tab back.
        /// A terminal that only ended, and was never closed, is still taken.
        ///
        /// Red: drop the `closed_here()` check in `adopt_listed`.
        #[test]
        fn a_terminal_closed_after_the_followers_check_is_never_adopted() {
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let ended = open_in(link, &map, 92, data, exit);
            // It ends once no app holds it, as one ends while Hylla is shut.
            type_into(&map, 92, "sleep 0.3; exit 3\n");
            drop(ended);
            let (_, data) = recording();
            let (_, exit) = quiet();
            let live = open_in(link, &map, 91, data, exit);
            drop(live);
            quit(&map);
            wait_for("the shell of 92 to end", || {
                link.list()
                    .expect("list")
                    .iter()
                    .any(|l| l.session == daemon::session_name(92) && l.exited.is_some())
            });
            let listed = |id: u32| {
                link.list()
                    .expect("list")
                    .into_iter()
                    .find(|l| l.session == daemon::session_name(id))
                    .expect("listed")
            };
            let held = |id: u32| {
                map.read().unwrap().contains_key(&id)
                    || opening().contains(&id)
                    || closed_here().contains(&id)
            };
            let next = AtomicU32::new(1);
            let take = |id: u32| {
                let _one = adopting();
                adopt_listed(link, &map, &next, &listed(id), |found| {
                    let id = found.id;
                    session::adopt_with(link, found, None, host(&map, id))
                })
                .expect("adoption")
            };

            // The follower's check: neither is held here.
            assert!(!held(91) && !held(92));
            // Another adoption takes 91 in, and the person closes it.
            assert_eq!(take(91), Some(91));
            let closed = take_closed(&map, 91).expect("held until closed");
            // The follower's turn.
            let closed_taken = take(91);
            let ended_taken = take(92);
            let back = map.read().unwrap().get(&91).cloned();

            if let Some(s) = back {
                s.kill().expect("end the shell");
            }
            closed.kill().expect("end the shell");
            assert_eq!((closed_taken, ended_taken), (None, Some(92)));
        }

        /// The real service's news reaches the follower: a terminal already
        /// open by the listing, and one opened while it listens by the news.
        #[test]
        fn the_follower_hears_the_real_service_list_and_announce() {
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let before = open_in(link, &map, 51, data, exit);
            let taken: Arc<Mutex<Vec<u32>>> = Arc::default();
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let follower = {
                let (taken, stop) = (taken.clone(), stop.clone());
                thread::spawn(move || {
                    news::follow(
                        &mut news::Service::new(link),
                        &mut news::Wall,
                        None,
                        news::Pace {
                            listen: Duration::from_millis(20),
                            first_retry: Duration::from_millis(20),
                            longest_retry: Duration::from_millis(20),
                            lasted: Duration::from_millis(20),
                        },
                        &|_| false,
                        &mut |id, _| taken.lock().unwrap().push(id),
                        &|| stop.load(Ordering::Acquire),
                    );
                })
            };
            wait_for("the listing", || taken.lock().unwrap().contains(&51));
            let (_, data) = recording();
            let (_, exit) = quiet();
            let after = open_in(link, &map, 52, data, exit);
            wait_for("the news", || taken.lock().unwrap().contains(&52));
            stop.store(true, Ordering::Release);
            follower.join().expect("the follower ends");
            for s in [before, after] {
                s.kill().expect("end the shell");
            }
        }

        /// A board launch opens its terminal in a space, and the real
        /// service keeps such a terminal out of its listing and its news
        /// until the opener lets go, so the follower never attaches before
        /// the launch has typed its line. A plain terminal opened after it
        /// is heard first; the launch's is heard once its opener lets go.
        #[test]
        fn the_follower_hears_a_launch_only_once_its_opener_lets_go() {
            let (link, _dir) = private();
            let launch = daemon::session_name(61);
            let opener = hylla_sessions::Client::open(
                link.socket(),
                &hylla_sessions::Open {
                    session: launch.clone(),
                    argv: vec!["/bin/sh".into()],
                    cwd: None,
                    env: Vec::new(),
                    cols: 80,
                    rows: 24,
                    ring_bytes: 64 * 1024,
                    space: Some("default".into()),
                    name: None,
                    name_max_chars: None,
                    requested_space: None,
                },
                link.timeout(),
            )
            .expect("the launch's open");
            let taken: Arc<Mutex<Vec<u32>>> = Arc::default();
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let follower = {
                let (taken, stop) = (taken.clone(), stop.clone());
                thread::spawn(move || {
                    news::follow(
                        &mut news::Service::new(link),
                        &mut news::Wall,
                        None,
                        news::Pace {
                            listen: Duration::from_millis(20),
                            first_retry: Duration::from_millis(20),
                            longest_retry: Duration::from_millis(20),
                            lasted: Duration::from_millis(20),
                        },
                        &|_| false,
                        &mut |id, _| taken.lock().unwrap().push(id),
                        &|| stop.load(Ordering::Acquire),
                    );
                })
            };
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let plain = open_in(link, &map, 62, data, exit);
            wait_for("the plain terminal", || taken.lock().unwrap().contains(&62));
            let early = taken.lock().unwrap().contains(&61);
            drop(opener);
            wait_for("the launch, let go", || taken.lock().unwrap().contains(&61));
            stop.store(true, Ordering::Release);
            follower.join().expect("the follower ends");
            plain.kill().expect("end the shell");
            link.dismiss(&launch).expect("end the launch's shell");
            assert!(!early, "the launch was heard while its opener held it");
        }

        fn alive(pid: u32) -> bool {
            // SAFETY: signal 0 only asks whether the pid exists.
            unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
        }

        fn names(link: &Link) -> Vec<String> {
            link.list()
                .expect("list")
                .into_iter()
                .map(|l| l.session)
                .collect()
        }

        fn count_ticks(seen: &Seen) -> usize {
            let bytes = seen.lock().unwrap();
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|l| l.starts_with("tick-"))
                .count()
        }

        #[test]
        fn an_ended_open_does_not_read_another_tests_typing_holder() {
            a_relaunch_replays_each_part_at_the_size_it_was_drawn_at();
            a_shell_gone_by_the_end_of_its_open_is_held_by_nobody();
        }

        /// A window that opens a terminal holds it, but a
        /// shell already gone when the open ends has nothing to hold: no end
        /// may be told the desktop holds, or types into, a terminal that ended.
        #[test]
        fn a_shell_gone_by_the_end_of_its_open_is_held_by_nobody() {
            let _fresh = crate::modules::remote::testing::fresh();
            use crate::modules::remote::{control_of, forget_control};
            // Private daemon maps still share the process-wide typing registry.
            static NEXT: AtomicU32 = AtomicU32::new(1_000_000);
            let ended_id = NEXT.fetch_add(2, Ordering::Relaxed);
            let live_id = ended_id + 1;
            struct Keys([u32; 2]);
            impl Drop for Keys {
                fn drop(&mut self) {
                    for id in self.0 {
                        forget_control(id);
                    }
                }
            }
            let _keys = Keys([ended_id, live_id]);
            let (link, _dir) = private();
            let map = Sessions::default();
            let mut ends = CommandBuilder::new("/bin/sh");
            ends.args(["-c", "exit 3"]);
            let (_, exit) = exits();
            let (_, data) = recording();
            let gone = try_open(
                link,
                &map,
                ended_id,
                &ends,
                Some((data, exit)),
                Lost::default(),
            )
            .expect("the daemon starts the shell");
            wait_for("the shell to end", || gone.exited.load(Ordering::Acquire));
            let window = || -> HoldFirst { Box::new(crate::modules::remote::opened_locally) };
            hold_opened(&map, ended_id, window());
            let (_, data) = recording();
            let (_, exit) = quiet();
            let live = open_in(link, &map, live_id, data, exit);
            hold_opened(&map, live_id, window());
            let held = (
                control_of(ended_id),
                control_of(live_id).map(|h| h.connection),
            );
            live.kill().expect("end the shell");
            assert_eq!(held, (None, Some(0)));
            for id in [ended_id, live_id] {
                if let Some(s) = map.write().unwrap().remove(&id) {
                    close_session(id, s);
                }
            }
        }

        /// The list every surface reads: each terminal by id, with what is in
        /// its foreground and where, from the real daemon. A name given to one
        /// is kept by the daemon, so the next launch, and any other app or
        /// device that lists it, shows it.
        #[test]
        fn the_list_shows_each_terminals_program_and_folder_and_keeps_a_given_name() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 31, data, exit);
            let pid = session.shell_pid;
            type_into(&map, 31, "echo re$((2+2))dy\n");
            wait_for("the prompt", || has(&page, "re4dy"));

            let listed = sessions_in(link).expect("the list");
            assert_eq!(listed.len(), 1, "{listed:?}");
            let one = &listed[0];
            assert_eq!(
                (one.id, one.shell_pid, one.command.as_deref(), one.ended),
                (31, pid, Some("sh"), None)
            );
            // A command with no folder of its own starts at home.
            let home = dirs::home_dir().unwrap().canonicalize().unwrap();
            assert_eq!(
                one.folder.as_deref().map(std::path::Path::new),
                Some(&*home)
            );
            assert_eq!(one.service, link.service().display().to_string());
            assert_eq!(one.name, None);

            assert_eq!(
                link.rename(&daemon::session_name(31), Some("HYLLA - MAIN")),
                Ok(true)
            );
            drop(session);
            quit(&map);
            let (map, _) = relaunch(link);
            let listed = sessions_in(link).expect("the list");
            assert_eq!(listed[0].name.as_deref(), Some("HYLLA - MAIN"));
            assert_eq!(
                link.rename("desktop-999", Some("x")),
                Ok(false),
                "a terminal that is gone was named"
            );
            map.read().unwrap()[&31].kill().expect("end the shell");
        }

        /// Control is the terminal's state, kept by the real daemon:
        /// after the app relaunches, a phone that had control still has it,
        /// named while it is away and on no connection the desktop could
        /// mistake for its own; once the phone attaches on its new link, it
        /// has control on that connection.
        #[test]
        fn control_a_phone_had_outlives_a_relaunch_and_follows_its_new_link() {
            let _fresh = crate::modules::remote::testing::fresh();
            use crate::modules::remote::{control_of, forget_control, phone_attached};
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 41, data, exit);
            keep_owner_in(&map, 41, "phone-7f3a", "iPhone").expect("the daemon keeps it");
            drop(session);
            quit(&map);
            forget_control(41);

            let (map, _) = relaunch(link);
            let away = control_of(41).expect("control came back with the terminal");
            assert_eq!(away.device, "iPhone");
            assert_ne!(
                away.connection, 0,
                "the relaunch handed control to the desktop"
            );

            phone_attached(41, 12, "phone-7f3a");
            assert_eq!(control_of(41).map(|h| h.connection), Some(12));
            assert_eq!(
                keep_owner_in(&map, 4100, "phone-7f3a", "iPhone"),
                Err(gone("terminal control", 4100)),
                "a terminal that is gone kept an owner"
            );
            map.read().unwrap()[&41].kill().expect("end the shell");
        }

        /// A terminal an older build let a phone start runs on in the daemon
        /// under the name that build gave it. The next launch takes it back
        /// as a terminal like any other: named, reset and ended by its
        /// number. A name past the declared limit is refused, naming it.
        #[test]
        fn a_terminal_an_older_build_named_for_a_phone_is_named_reset_and_ended_by_its_number() {
            let _fresh = crate::modules::remote::testing::fresh();
            use hylla_sessions::modes::PROMPT_RESET;
            let (link, _dir) = private();
            let older = format!("phone-36-{}", "07".repeat(32));
            let open =
                daemon::open_request(older.clone(), &sh(), 80, 24, 1 << 20).expect("the request");
            let client = link.open(&open).expect("the older build's terminal");
            let pid = client.attached().pid;
            drop(client);

            let (map, next) = relaunch(link);
            assert!(next.load(Ordering::Relaxed) > 36, "a new id would reuse 36");
            let (page, data) = recording();
            let (_, exit) = quiet();
            reattach(&map, 36, data, exit).expect("the desktop binds it");
            type_into(&map, 36, "echo re$((2+2))dy\n");
            wait_for("the prompt", || has(&page, "re4dy"));

            keep_name(&map, 36, Some("FROM BEFORE")).expect("the desktop names it");
            let named = |id: u32| {
                sessions_in(link)
                    .expect("the list")
                    .into_iter()
                    .find(|s| s.id == id)
                    .and_then(|s| s.name)
            };
            assert_eq!(named(36).as_deref(), Some("FROM BEFORE"));
            reset_in(&map, 36).expect("the desktop resets it");
            wait_for("the reset on the page", || {
                let seen = page.lock().unwrap();
                seen.windows(PROMPT_RESET.len()).any(|w| w == PROMPT_RESET)
            });
            let long = "x".repeat(121);
            let refused = keep_name(&map, 36, Some(&long)).expect_err("too long");
            assert!(refused.contains("at most 120 characters"), "{refused}");
            assert_eq!(named(36).as_deref(), Some("FROM BEFORE"));
            assert_eq!(
                names(link),
                [older],
                "held under the name it was found under"
            );
            end(&map, 36).expect("ended by its number");
            wait_for("the shell to go", || !alive(pid));
        }

        /// Closing a tab ends everything in its terminal: a job
        /// started with `nohup` ignores the hang-up, and is killed once the
        /// declared grace has passed. zsh, the shell most terminals run, is
        /// the one that leaves such a job running after its own hang-up.
        #[test]
        fn closing_a_tab_ends_a_nohup_job_in_its_terminal() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let mut cmd = if std::path::Path::new("/bin/zsh").is_file() {
                let mut zsh = CommandBuilder::new("/bin/zsh");
                zsh.arg("-f");
                zsh
            } else {
                CommandBuilder::new("/bin/sh")
            };
            cmd.env("PS1", "$ ");
            let session = try_open(link, &map, 37, &cmd, Some((data, exit)), Lost::default())
                .expect("the daemon starts the shell");
            let pid = session.shell_pid;
            drop(session);
            type_into(
                &map,
                37,
                "nohup sleep 913 >/dev/null 2>&1 & echo bg-$((1+1)) $!\n",
            );
            let job = {
                let mut job = None;
                wait_for("the job's pid", || {
                    let seen = String::from_utf8_lossy(&page.lock().unwrap()).into_owned();
                    job = seen
                        .rsplit("bg-2 ")
                        .next()
                        .filter(|_| seen.contains("bg-2 "))
                        .and_then(|rest| rest.split_whitespace().next())
                        .and_then(|n| n.parse::<u32>().ok());
                    job.is_some()
                });
                job.expect("a pid")
            };

            let closed = map.write().unwrap().remove(&37).expect("open");
            close_session(37, closed);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while alive(pid) || alive(job) {
                if std::time::Instant::now() >= deadline {
                    let (shell, left) = (alive(pid), alive(job));
                    // SAFETY: kill(2) on the job this test started, so it
                    // never outlives a failed run.
                    unsafe { libc::kill(job as libc::pid_t, libc::SIGKILL) };
                    panic!("after the tab closed: shell alive {shell}, nohup job alive {left}");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }

        /// Ended from outside its pane (Settings, the phone): the page hears
        /// the exit as it hears any shell's, and the terminal stays, ended,
        /// until that pane closes it. Let go of instead, the page would never
        /// hear and its tab would sit on a dead prompt.
        #[test]
        fn a_terminal_ended_from_outside_its_pane_tells_the_page_and_waits_for_it() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (exits, exit) = exits();
            let session = open_in(link, &map, 34, data, exit);
            let pid = session.shell_pid;
            drop(session);
            type_into(&map, 34, "echo re$((2+2))dy\n");
            wait_for("the prompt", || has(&page, "re4dy"));

            end(&map, 34).expect("end");
            wait_for("the page hearing the exit", || {
                !exits.lock().unwrap().is_empty()
            });
            assert_eq!(*exits.lock().unwrap(), [128 + libc::SIGHUP]);
            wait_for("the shell to go", || !alive(pid));
            assert!(
                map.read().unwrap().contains_key(&34),
                "let go of before its pane closed"
            );
            assert!(end(&map, 999).is_err(), "a terminal that is gone was ended");
            let closed = map.write().unwrap().remove(&34).expect("kept");
            close_session(34, closed);
        }

        /// Closed from the phone while no page holds it, as a tab restored
        /// and never shown: no pane is left to close it, so it is forgotten
        /// at once, here and in the daemon, and neither a reload nor a
        /// relaunch brings it back.
        #[test]
        fn a_terminal_ended_from_outside_with_no_page_is_forgotten_everywhere() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 37, data, exit);
            let pid = session.shell_pid;
            drop(session);
            type_into(&map, 37, "echo re$((2+3))dy\n");
            wait_for("the prompt", || has(&page, "re5dy"));
            // The page goes, as a reload or a quit leaves it.
            assert_eq!(detach_all(&map), vec![37]);

            end(&map, 37).expect("end");
            wait_for("the shell to go", || !alive(pid));
            wait_for("this app to forget it", || {
                !map.read().unwrap().contains_key(&37)
            });
            assert_eq!(
                detach_all(&map),
                Vec::<u32>::new(),
                "a reload takes it back"
            );
            wait_for("the daemon to forget it", || names(link).is_empty());
            let (next, _) = relaunch(link);
            assert_eq!(
                detach_all(&next),
                Vec::<u32>::new(),
                "a relaunch takes it back"
            );
        }

        /// A shell that ended while no page held it, then closed by a person
        /// (Settings, the phone): it will never end again, so nothing else
        /// would ever let it go. Kept instead, it would sit in every list as
        /// a terminal nobody can close.
        #[test]
        fn a_terminal_that_ended_with_no_page_is_let_go_of_when_a_person_closes_it() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (exits, exit) = exits();
            let session = open_in(link, &map, 38, data, exit);
            drop(session);
            type_into(&map, 38, "echo re$((3+3))dy\n");
            wait_for("the prompt", || has(&page, "re6dy"));
            assert_eq!(detach_all(&map), vec![38]);

            type_into(&map, 38, "exit 7\n");
            wait_for("the session to be held as ended", || {
                map.read().unwrap().get(&38).is_some_and(|s| {
                    session::lock_sink(&s.sink).ended == Some(session::Gone::Exit(7))
                })
            });
            assert!(exits.lock().unwrap().is_empty(), "a gone page heard it");
            assert_eq!(names(link), ["desktop-38"], "the daemon forgot it");

            end(&map, 38).expect("a person closes it");
            assert!(
                !map.read().unwrap().contains_key(&38),
                "an ended terminal nobody heard was kept after a person closed it"
            );
            wait_for("the daemon to forget it", || names(link).is_empty());
            assert_eq!(
                detach_all(&map),
                Vec::<u32>::new(),
                "a reload takes it back"
            );
        }

        /// A full-screen program killed with SIGKILL leaves the mouse on.
        /// "Reset terminal" writes the prompt's reset through the daemon, so
        /// the page sees it now and the next launch's replay ends with the
        /// mouse off as well.
        #[test]
        fn reset_terminal_turns_the_mouse_off_now_and_in_the_next_launchs_replay() {
            let _fresh = crate::modules::remote::testing::fresh();
            use hylla_sessions::modes::{Modes, PROMPT_RESET};
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 32, data, exit);
            type_into(
                &map,
                32,
                "sh -c 'printf \"\\033[?1049h\\033[?1002h\\033[?1006h\\033[?25lMOUSE-%s\" ON; kill -9 $$'\n",
            );
            wait_for("the program's output", || has(&page, "MOUSE-ON"));
            let modes_of = |bytes: &[u8]| {
                let mut modes = Modes::default();
                modes.feed(bytes);
                String::from_utf8(modes.header()).unwrap()
            };
            // Positive control: /bin/sh resets nothing at its prompt.
            wait_for("the next prompt", || {
                let seen = page.lock().unwrap();
                let at = seen.windows(8).position(|w| w == b"MOUSE-ON");
                at.is_some_and(|at| seen[at..].windows(2).any(|w| w == b"$ "))
            });
            assert!(
                modes_of(&page.lock().unwrap()).contains("1002h"),
                "the program's mouse never reached the page"
            );

            assert_eq!(link.reset_modes(&daemon::session_name(32)), Ok(true));
            wait_for("the reset on the page", || {
                let seen = page.lock().unwrap();
                seen.windows(PROMPT_RESET.len()).any(|w| w == PROMPT_RESET)
            });
            assert_eq!(modes_of(&page.lock().unwrap()), "");

            drop(session);
            quit(&map);
            let (map, _) = relaunch(link);
            let (next_page, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&map, 32, data, exit).expect("reattach");
            assert!(got.replay_bytes > 0);
            assert_eq!(modes_of(&next_page.lock().unwrap()), "");
            assert_eq!(
                link.reset_modes("desktop-999"),
                Ok(false),
                "a terminal that is gone was reset"
            );
            map.read().unwrap()[&32].kill().expect("end the shell");
        }

        #[test]
        fn a_quit_leaves_the_shell_running_and_the_next_launch_reattaches_it() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (first_exits, exit) = exits();
            let session = open_in(link, &map, 3, data, exit);
            let pid = session.shell_pid;
            type_into(&map, 3, "echo be$((1+1))fore\n");
            wait_for("the first page's output", || has(&page, "be2fore"));
            type_into(
                &map,
                3,
                "i=0; while [ $i -lt 400 ]; do i=$((i+1)); echo tick-$i; sleep 0.02; done\n",
            );
            wait_for("the counter", || has(&page, "tick-3"));
            drop(session);

            assert_eq!(quit(&map), 0, "a desktop daemon shell is kept, not ended");
            assert!(map.read().unwrap().is_empty());
            let ticks_before = count_ticks(&page);
            thread::sleep(Duration::from_millis(400));
            assert!(alive(pid), "the shell died with the app");
            // Letting go on purpose is no lost session and no exit.
            assert!(
                !has(&page, "lost its session"),
                "a quit read as a lost daemon"
            );
            assert!(
                first_exits.lock().unwrap().is_empty(),
                "a quit told an exit"
            );

            let (map, next) = relaunch(link);
            assert!(next.load(Ordering::Relaxed) > 3, "a new id would reuse 3");
            assert_eq!(detach_all(&map), vec![3]);
            let (page, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&map, 3, data, exit).expect("reattach");
            assert_eq!(got.exited, None);
            assert!(has(&page, "be2fore"), "the old screen comes back");
            wait_for("ticks the first page never saw", || {
                count_ticks(&page) > ticks_before + 5
            });
            let seen = count_ticks(&page);
            wait_for("the counter still counting live", || {
                count_ticks(&page) > seen
            });
            assert_eq!(map.read().unwrap()[&3].shell_pid, pid, "the same shell");
            map.read().unwrap()[&3].kill().expect("end the shell");
        }

        #[test]
        fn a_shell_that_ends_while_no_app_holds_it_comes_back_ended() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 4, data, exit);
            type_into(&map, 4, "sleep 0.3; echo la$((2+3))st; exit 9\n");
            drop(session);
            quit(&map);
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !link
                .list()
                .expect("list")
                .iter()
                .any(|l| l.exited.is_some())
            {
                assert!(std::time::Instant::now() < deadline, "never ended");
                thread::sleep(Duration::from_millis(20));
            }

            let (map, _) = relaunch(link);
            let (page, data) = recording();
            let (exits, exit) = exits();
            let got = reattach(&map, 4, data, exit).expect("reattach");
            assert_eq!(got.exited, Some(9));
            assert!(has(&page, "la5st"), "its last output comes back");
            assert!(exits.lock().unwrap().is_empty());
            // Told a page, which may still go away before its user sees it.
            assert_eq!(names(link), ["desktop-4"], "told, and the daemon forgot it");
            let closed = map.write().unwrap().remove(&4).expect("held until closed");
            close_session(4, closed);
            wait_for("the user's close to reach the daemon", || {
                names(link).is_empty()
            });
        }

        /// A page that hears its shell end may hold it in a tab out of
        /// sight: the session stays, ended, through a relaunch, until the
        /// pane closes it.
        #[test]
        fn a_shell_that_ends_under_a_bound_page_is_kept_ended_until_its_pane_closes() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (page_exits, exit) = exits();
            let session = open_in(link, &map, 18, data, exit);
            type_into(&map, 18, "echo ba$((3+3))ck; exit 6\n");
            wait_for("the page to hear the exit", || {
                *page_exits.lock().unwrap() == [6]
            });
            drop(session);
            wait_for("the session to be held as ended", || {
                map.read().unwrap().get(&18).is_some_and(|s| {
                    session::lock_sink(&s.sink).ended == Some(session::Gone::Exit(6))
                })
            });
            assert_eq!(names(link), ["desktop-18"], "the daemon forgot it");

            quit(&map);
            let (map, _) = relaunch(link);
            let (page, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&map, 18, data, exit).expect("kept through a relaunch");
            assert_eq!(got.exited, Some(6));
            assert!(has(&page, "ba6ck"));
            let closed = map.write().unwrap().remove(&18).expect("held until closed");
            close_session(18, closed);
            wait_for("the pane's close to reach the daemon", || {
                names(link).is_empty()
            });
        }

        /// A phone narrows the terminal, the desktop widens it, and the app
        /// quits: the next launch's replay says which part was drawn at
        /// which width, so the page reads the narrow part narrow and the
        /// rows its shell wrapped there are not erased.
        #[test]
        fn a_relaunch_replays_each_part_at_the_size_it_was_drawn_at() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 36, data, exit);
            resize(&session, 36, 30, 24).expect("narrow");
            type_into(&map, 36, "echo nar$((1+1))row\n");
            wait_for("the narrow output", || has(&page, "nar2row"));
            resize(&session, 36, 120, 24).expect("wide");
            type_into(&map, 36, "echo wi$((1+2))de\n");
            wait_for("the wide output", || has(&page, "wi3de"));
            drop(session);

            quit(&map);
            let (map, _) = relaunch(link);
            let (next_page, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&map, 36, data, exit).expect("reattach");
            let replay = next_page.lock().unwrap()[..got.replay_bytes].to_vec();
            let part = |cols: u16| {
                let i = got.sizes.iter().rposition(|s| s.cols == cols)?;
                let from = got.sizes[i].at as usize;
                let to = got.sizes.get(i + 1).map_or(replay.len(), |s| s.at as usize);
                Some(String::from_utf8_lossy(&replay[from..to]).into_owned())
            };
            let narrow = part(30).unwrap_or_default();
            let wide = part(120).unwrap_or_default();
            assert_eq!(
                (
                    got.sizes.last().map(|s| s.cols),
                    narrow.contains("nar2row"),
                    narrow.contains("wi3de"),
                    wide.contains("wi3de"),
                ),
                (Some(120), true, false, true),
                "sizes {:?}",
                got.sizes
            );
            map.read().unwrap()[&36].kill().expect("end the shell");
        }

        #[test]
        fn a_resize_reaches_the_daemon_shell() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 5, data, exit);
            resize(&session, 5, 100, 33).expect("resize");
            assert_eq!(size_of(&session), Some((100, 33)));
            type_into(&map, 5, "stty size\n");
            wait_for("the new size", || has(&page, "33 100"));
            session.kill().expect("end the shell");
        }

        #[test]
        fn closing_a_terminal_ends_its_shell_and_the_daemon_forgets_it() {
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 6, data, exit);
            let pid = session.shell_pid;
            drop(session);
            let taken = map.write().unwrap().remove(&6).expect("registered");
            close_session(6, taken);
            wait_for("the shell to end", || !alive(pid));
            wait_for("the daemon to forget it", || names(link).is_empty());
        }

        /// The phone never owns a terminal: one it starts is
        /// opened with no window, and lives in the daemon like the desktop's
        /// own. A desktop tab binds it at once with all it printed so far; a
        /// quit ends nothing; the next launch brings it back with the output
        /// from before the quit, typed into from the desktop and the phone.
        #[test]
        fn a_terminal_no_window_asked_for_is_a_desktop_tab_before_and_after_a_quit() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let desktop = open_in(link, &map, 7, data, exit);
            let phone = try_open(link, &map, 8, &sh(), None, Lost::default())
                .expect("the daemon starts the shell");
            let (desktop_pid, phone_pid) = (desktop.shell_pid, phone.shell_pid);
            drop((desktop, phone));
            type_into(&map, 8, "echo be$((1+1))fore\n");
            thread::sleep(Duration::from_millis(300));
            let (tab, data) = recording();
            let (first_exits, exit) = exits();
            let bound = reattach(&map, 8, data, exit).expect("a desktop tab binds it at once");
            assert_eq!((bound.exited, bound.replayed), (None, Replayed::Full));
            assert!(has(&tab, "be2fore"), "the tab shows what it printed before");

            assert_eq!(quit(&map), 0, "a quit ends no terminal");
            thread::sleep(Duration::from_millis(400));
            assert!(alive(phone_pid), "the phone's shell died with the app");
            assert!(alive(desktop_pid), "the desktop's shell died with the app");
            assert!(
                first_exits.lock().unwrap().is_empty(),
                "a quit told the tab an exit"
            );

            let (map, next) = relaunch_sharing(link);
            assert!(next.load(Ordering::Relaxed) > 8, "a new id would reuse 8");
            assert_eq!(detach_all(&map), vec![7, 8], "a terminal is missing a tab");
            let (desk, data) = recording();
            let (desk_exits, exit) = exits();
            let got = reattach(&map, 8, data, exit).expect("the desktop reattaches it");
            assert_eq!((got.exited, got.replayed), (None, Replayed::Full));
            assert_eq!(
                map.read().unwrap()[&8].shell_pid,
                phone_pid,
                "the same shell"
            );
            assert!(
                has(&desk, "be2fore"),
                "the output from before the quit comes back"
            );
            type_into(&map, 8, "echo af$((2+2))ter\n");
            wait_for("the desktop's typing in it", || has(&desk, "af4ter"));

            // Any paired phone drives it by attaching, under the shared typing
            // floor, as it drives every terminal.
            let view = remote_attach_in(&map, 8).expect("the phone attaches to it");
            assert!(
                String::from_utf8_lossy(&view.replay.bytes).contains("be2fore"),
                "the phone's replay lacks the output from before the quit"
            );
            view.session
                .write(b"echo ph$((3+3))one\n")
                .expect("the phone types into it");
            wait_for("the phone's typing on the desktop", || has(&desk, "ph6one"));
            assert!(
                desk_exits.lock().unwrap().is_empty(),
                "the phone's typing ended it"
            );
            for id in [7, 8] {
                map.read().unwrap()[&id].kill().expect("end the shell");
            }
        }

        /// F8: typing on the desktop, one key at a time as a person types,
        /// reaches a daemon shell once per key, whether or not a phone is
        /// watching it: a viewer reads the terminal and never writes for the
        /// page. A doubled key would reach the shell as `eecchhoo`, and the
        /// command would never run.
        #[test]
        fn each_key_typed_on_the_desktop_reaches_the_shell_once_with_a_phone_watching() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let declared = phone_link_declaring(1 << 20);
            let session = open_declared(link, &map, 41, 1 << 20, &declared, data);
            let viewer = remote_attach_in(&map, 41).expect("a phone watches it");
            type_into(&map, 41, "stty -echo; PS1='$ '\n");
            thread::sleep(Duration::from_millis(300));
            for key in "echo on$((1+1))ce\n".chars() {
                type_into(&map, 41, &key.to_string());
            }
            wait_for("the command's output", || has(&page, "on2ce"));
            thread::sleep(Duration::from_millis(300));
            let seen = String::from_utf8_lossy(&page.lock().unwrap()).into_owned();
            // The control: each key sent twice is seen as doubled.
            for key in "echo twice\n".chars() {
                type_into(&map, 41, &key.to_string());
                type_into(&map, 41, &key.to_string());
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            while !has(&page, "eecchhoo") {
                assert!(
                    Instant::now() < deadline,
                    "the doubled control was not seen: {:?}",
                    String::from_utf8_lossy(&page.lock().unwrap())
                );
                thread::sleep(Duration::from_millis(20));
            }
            drop(viewer);
            session.kill().expect("end the shell");
            assert_eq!(
                (seen.matches("on2ce").count(), seen.contains("eecchhoo")),
                (1, false),
                "{seen:?}"
            );
        }

        /// [`relaunch`], with the phone link declared, so a phone can attach.
        fn relaunch_sharing(link: &'static Link) -> (Sessions, AtomicU32) {
            let map = Sessions::default();
            let next = AtomicU32::new(1);
            adopt_from(link, &map, &next, |found| {
                let id = found.id;
                let fanout = Arc::new(fanout::Fanout::new(fanout::FanoutLimits {
                    ring_bytes: 1 << 20,
                    broadcast_chunks: 64,
                }));
                session::adopt_with(link, found, Some(fanout), host(&map, id))
            })
            .expect("adoption");
            (map, next)
        }

        /// A crash runs no quit: a terminal no window held, as a phone's, is
        /// found at the next launch and taken back, never ended.
        #[test]
        fn a_terminal_left_by_a_crash_is_taken_back_at_the_next_launch() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let phone = try_open(link, &map, 9, &sh(), None, Lost::default())
                .expect("the daemon starts the shell");
            let pid = phone.shell_pid;
            drop(phone);
            // What a crash leaves: the connection gone, nothing else done.
            let held = map.write().unwrap().remove(&9).expect("registered");
            held.release();
            drop(held);

            let (map, next) = relaunch(link);
            assert!(next.load(Ordering::Relaxed) > 9, "its id is never reused");
            thread::sleep(Duration::from_millis(400));
            assert!(alive(pid), "the phone's shell was ended");
            let taken = map.read().unwrap().get(&9).cloned().expect("taken back");
            assert_eq!(taken.shell_pid, pid);
            taken.kill().expect("end the shell");
        }

        const TWO_MIB: usize = 2 * 1024 * 1024;

        /// 24576 lines of 63 bytes, 64 once the terminal adds each carriage
        /// return: 1.5 MiB, more than the desktop's shipped 1 MiB and less than
        /// the phone's declared 2 MiB.
        const PRINT_ONE_AND_A_HALF_MIB: &str = "awk 'BEGIN { for (i = 0; i < 24576; i++) printf \"line-%06d %050d\\n\", i, 0 }'; echo do$((1+1))ne\n";

        /// The phone link's declaration, as `FanoutBounds` hands it to a spawn.
        fn phone_link_declaring(replay: usize) -> hylla_config::Cascade {
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(hylla_config::Layer::from_pairs(
                [
                    (
                        "HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES".to_owned(),
                        replay.to_string(),
                    ),
                    (
                        "HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS".to_owned(),
                        "256".to_owned(),
                    ),
                ]
                .into_iter(),
            ));
            cascade
        }

        /// A terminal opened as `pty_open` opens it: `reload` is the opening
        /// page's own preference, `cascade` the phone link's declaration.
        fn open_declared(
            link: &'static Link,
            map: &Sessions,
            id: u32,
            reload: usize,
            cascade: &hylla_config::Cascade,
            data: Channel<Response>,
        ) -> Arc<Session> {
            let (_, exit) = quiet();
            let session = session::spawn_daemon(
                link,
                id,
                cascade,
                &sh(),
                portable_pty::PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                host(map, id),
                Some(reload),
                Some((data, exit)),
            )
            .expect("the daemon starts the shell");
            map.write().unwrap().insert(id, session.clone());
            session
        }

        fn daemon_ring(link: &Link, name: &str) -> Option<usize> {
            link.list()
                .expect("list")
                .into_iter()
                .find(|l| l.session == name)
                .map(|l| l.ring_bytes)
        }

        /// Whole: not cut, and holding the first and the last line printed.
        fn whole(replay: &fanout::Replay) -> bool {
            let text = String::from_utf8_lossy(&replay.bytes);
            !replay.truncated && text.contains("line-000000 ") && text.contains("line-024575 ")
        }

        /// The phone's 2 MiB is not cut by a smaller ring behind it.
        /// The desktop page keeps its shipped 1 MiB; the daemon keeps as much
        /// as the phone, so a relaunch still hands the phone the whole replay.
        #[test]
        fn a_one_and_a_half_mib_replay_reaches_the_phone_whole_live_and_after_a_relaunch() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let declared = phone_link_declaring(TWO_MIB);
            let session = open_declared(link, &map, 31, 1 << 20, &declared, data);
            type_into(&map, 31, PRINT_ONE_AND_A_HALF_MIB);
            wait_for("the whole print on the page", || has(&page, "do2ne"));
            let live = session.fanout.as_ref().expect("declared").attach().0;
            let kept = daemon_ring(link, "desktop-31");
            drop(session);
            quit(&map);

            let map = Sessions::default();
            let next = AtomicU32::new(1);
            let fanout = Arc::new(fanout::Fanout::new(fanout::FanoutLimits {
                ring_bytes: TWO_MIB,
                broadcast_chunks: 64,
            }));
            adopt_from(link, &map, &next, |found| {
                let id = found.id;
                session::adopt_with(link, found, Some(fanout.clone()), host(&map, id))
            })
            .expect("adoption");
            let relaunched = fanout.attach().0;
            map.read().unwrap()[&31].kill().expect("end the shell");

            assert_eq!(
                (
                    whole(&live),
                    kept.is_some_and(|k| k >= TWO_MIB),
                    whole(&relaunched),
                ),
                (true, true, true),
                "daemon ring {kept:?}; relaunched replay {} bytes, cut {}",
                relaunched.bytes.len(),
                relaunched.truncated,
            );
        }

        /// The phone mirrors a desktop terminal through its fanout, so a
        /// terminal the next launch adopts must hand the phone its history
        /// and then its live output.
        #[test]
        fn an_adopted_terminal_feeds_the_phone_mirror_its_history_and_live_output() {
            let _fresh = crate::modules::remote::testing::fresh();
            use crate::modules::pty::fanout::{Delivery, Fanout, FanoutLimits};
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 11, data, exit);
            type_into(&map, 11, "echo mi$((2+3))rror\n");
            wait_for("the first launch's output", || has(&page, "mi5rror"));
            drop(session);
            quit(&map);

            let map = Sessions::default();
            let next = AtomicU32::new(1);
            let fanout = Arc::new(Fanout::new(FanoutLimits {
                ring_bytes: 1 << 20,
                broadcast_chunks: 64,
            }));
            adopt_from(link, &map, &next, |found| {
                let id = found.id;
                session::adopt_with(link, found, Some(fanout.clone()), host(&map, id))
            })
            .expect("adoption");
            let (replay, mut sub) = fanout.attach();
            assert!(
                String::from_utf8_lossy(&replay.bytes).contains("mi5rror"),
                "the phone's replay lacks the history"
            );
            type_into(&map, 11, "echo li$((3+4))ve\n");
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("runtime");
            let live = rt.block_on(async {
                let mut seen = Vec::new();
                while let Ok(Some(delivery)) =
                    tokio::time::timeout(Duration::from_secs(10), sub.recv()).await
                {
                    if let Delivery::Output(chunk) = delivery {
                        seen.extend_from_slice(&chunk);
                        if String::from_utf8_lossy(&seen).contains("li7ve") {
                            return true;
                        }
                    }
                }
                false
            });
            assert!(live, "the phone never saw live output");
            map.read().unwrap()[&11].kill().expect("end the shell");
        }

        /// A wait that began before this launch attached is in the history
        /// the daemon hands back: the adopted terminal tells it once, as
        /// replayed, only once it is in the map, so a page that asks as it is
        /// told reads it too; the phone hears it, and a page that mounts
        /// later reads it, replayed, in the standings.
        #[test]
        fn an_adopted_terminal_tells_a_wait_that_began_before_it_attached() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 12, data, exit);
            type_into(
                &map,
                12,
                "printf '\\033]777;notify;Hylla;attention\\007'; echo as$((1+1))ked\n",
            );
            wait_for("the wait's mark", || has(&page, "as2ked"));
            drop(session);
            quit(&map);

            let map = Sessions::default();
            let next = AtomicU32::new(1);
            let told = Arc::new(std::sync::Mutex::new(Vec::new()));
            adopt_from(link, &map, &next, |found| {
                let id = found.id;
                let into = told.clone();
                let listed = map.clone();
                let mut host = host(&map, id);
                host.on_standing = Box::new(move |now| {
                    let in_map = listed.read().unwrap().contains_key(&id);
                    into.lock().unwrap().push((now, in_map));
                });
                session::adopt_with(link, found, None, host)
            })
            .expect("adoption");
            wait_for("the replayed standing", || !told.lock().unwrap().is_empty());
            let mut phone = Vec::new();
            map.read().unwrap()[&12].tell_agent(12, |now| phone.push(now));
            let listed = standings(&map);
            map.read().unwrap()[&12].kill().expect("end the shell");

            let mut want = AgentNowSignal::of(12, None);
            (want.agent, want.state) = (Some("claude".into()), Some("attention"));
            let replayed = AgentNowSignal {
                replayed: true,
                ..want.clone()
            };
            assert_eq!(
                (told.lock().unwrap().clone(), phone, listed),
                (vec![(replayed.clone(), true)], vec![want], vec![replayed])
            );
        }

        /// A relaunch reads which terminals a person closed from the
        /// daemon, so only their saved tabs go; a terminal still running is
        /// not among them.
        #[test]
        fn a_relaunch_reads_which_terminals_a_person_closed() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let closed = open_in(link, &map, 51, data, exit);
            let (_, data) = recording();
            let (_, exit) = quiet();
            let kept = open_in(link, &map, 52, data, exit);
            map.read().unwrap()[&51].kill().expect("close it");
            drop(closed);
            drop(kept);
            quit(&map);

            assert_eq!(closed_ids(link).expect("the closed record"), vec![51]);
            let map = Sessions::default();
            let next = AtomicU32::new(1);
            adopt_from(link, &map, &next, |found| {
                let id = found.id;
                session::adopt_with(link, found, None, host(&map, id))
            })
            .expect("adoption");
            assert!(map.read().unwrap().contains_key(&52));
            map.read().unwrap()[&52].kill().expect("end the shell");
        }

        /// Why a saved terminal's shell is gone when no person closed it: a
        /// service bound before the computer last started died with it.
        #[test]
        fn a_service_started_before_the_last_boot_ended_with_a_restart() {
            let at = |s: u64| Some(std::time::UNIX_EPOCH + Duration::from_secs(s));
            assert_eq!(daemon::ended_by(at(100), at(200)), ShellsEnded::Restart);
            assert_eq!(daemon::ended_by(at(300), at(200)), ShellsEnded::Stopped);
            assert_eq!(daemon::ended_by(None, at(200)), ShellsEnded::Stopped);
            assert_eq!(daemon::ended_by(at(100), None), ShellsEnded::Stopped);
            assert_eq!(
                serde_json::to_value(ShellsEnded::Restart).unwrap(),
                serde_json::json!("restart")
            );
        }

        #[test]
        fn a_foreground_job_in_a_daemon_shell_is_seen() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 10, data, exit);
            wait_for("an idle prompt", || idle(&map));
            type_into(&map, 10, "sleep 30\n");
            wait_for("a foreground job", || !idle(&map));
            session.kill().expect("end the shell");
        }

        /// A shell that ended while no app held it must still come back
        /// ended after a launch that never showed its tab quits again: the
        /// tab is only restored once its page reattaches.
        #[test]
        fn an_ended_shell_is_still_reported_after_a_second_relaunch() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = open_in(link, &map, 12, data, exit);
            type_into(&map, 12, "sleep 0.3; echo gone-$((4+4)); exit 4\n");
            drop(session);
            quit(&map);
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !link
                .list()
                .expect("list")
                .iter()
                .any(|l| l.exited.is_some())
            {
                assert!(std::time::Instant::now() < deadline, "never ended");
                thread::sleep(Duration::from_millis(20));
            }

            // A launch whose page never shows that tab, then quits.
            let (second, _) = relaunch(link);
            quit(&second);

            let (third, _) = relaunch(link);
            let (page, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&third, 12, data, exit)
                .expect("the ended shell vanished before any page was told");
            assert_eq!(got.exited, Some(4));
            assert!(has(&page, "gone-8"), "its last output comes back");

            // A page was told this time, and its launch quit before its user
            // closed the pane: the next launch still has it.
            quit(&third);
            let (fourth, _) = relaunch(link);
            let (page, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&fourth, 12, data, exit)
                .expect("the ended shell vanished once a page had been told");
            assert_eq!(got.exited, Some(4));
            assert!(has(&page, "gone-8"), "its last output comes back again");
        }

        /// A second app process on the same data directory reaches the same
        /// daemon; starting it must never take a live terminal from the
        /// first, whose page would lose its shell. The data directory's claim
        /// is what stops it, so the second process goes only as far as that
        /// claim lets it.
        #[test]
        fn a_second_app_process_never_takes_the_first_ones_live_terminal() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, dir) = private();
            let _first_app = crate::instance::claim(dir.path()).expect("the first app");
            let map = Sessions::default();
            let (page, data) = recording();
            let (first_exits, exit) = exits();
            let lost = Lost::default();
            let session = open_telling(link, &map, 13, data, exit, lost.clone());
            type_into(&map, 13, "echo mi$((1+1))ne\n");
            wait_for("the first process's output", || has(&page, "mi2ne"));

            match crate::instance::claim(dir.path()) {
                // What a second app that got past the claim would do.
                Ok(_second_app) => drop(relaunch(link)),
                Err(refusal) => assert!(refusal.contains("already running"), "{refusal}"),
            }
            thread::sleep(Duration::from_millis(500));
            assert!(
                first_exits.lock().unwrap().is_empty(),
                "the first process's terminal ended when a second one started"
            );
            assert_eq!(
                *lost.lock().unwrap(),
                Vec::<session::Lost>::new(),
                "the first process's terminal lost its shell to a second one"
            );
            type_into(&map, 13, "echo st$((2+2))ill\n");
            wait_for("the first process to keep its terminal", || {
                has(&page, "st4ill")
            });
            session.kill().expect("end the shell");
        }

        /// Ids never repeat, so an open that finds its name already running
        /// is a fault elsewhere: it is refused, never bound to that shell as
        /// though it were new.
        #[test]
        fn an_open_whose_name_is_already_running_is_refused_not_bound() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (first_page, data) = recording();
            let (_, exit) = quiet();
            let first = open_in(link, &map, 14, data, exit);
            type_into(&map, 14, "echo fi$((2+3))rst\n");
            wait_for("the first shell", || has(&first_page, "fi5rst"));

            let other = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            match try_open(link, &other, 14, &sh(), Some((data, exit)), Lost::default()) {
                Err(e) => assert!(e.contains("already running"), "{e}"),
                Ok(bound) => panic!(
                    "a new terminal was bound to the running shell {} (the first is {})",
                    bound.shell_pid, first.shell_pid
                ),
            }
            assert!(other.read().unwrap().is_empty(), "a refused open was kept");
            // The refusal took the session over; the user's close still ends it.
            first.kill().expect("end the shell");
            wait_for("the daemon to forget it", || names(link).is_empty());
        }

        /// Stands in for a daemon that serves one terminal and then dies:
        /// it answers the app's check and its open, and when told, removes
        /// its socket and closes, as a killed daemon's kernel does.
        fn dying_daemon() -> (
            &'static Link,
            tempfile::TempDir,
            std::sync::mpsc::Sender<()>,
            thread::JoinHandle<()>,
        ) {
            stand_in_daemon(Ending::Dies)
        }

        /// How the stand-in daemon stops serving its terminal.
        enum Ending {
            /// Removes its socket and closes, as a killed daemon's kernel does.
            Dies,
            /// Drops the terminal's connection and answers nothing more while
            /// its socket stays, as a paused (SIGSTOP) daemon is seen: a new
            /// connection lands and hears nothing. A second word ends it.
            Pauses,
        }

        fn stand_in_daemon(
            ending: Ending,
        ) -> (
            &'static Link,
            tempfile::TempDir,
            std::sync::mpsc::Sender<()>,
            thread::JoinHandle<()>,
        ) {
            use hylla_sessions::proto::{self, Tag};
            use hylla_sessions::Listed;
            use std::os::unix::net::UnixListener;
            let dir = tempfile::Builder::new()
                .prefix("hl")
                .tempdir()
                .expect("a socket dir");
            let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
            let link: &'static Link = Box::leak(Box::new(
                crate::modules::pty::daemon::test_support::starting(
                    dir.path(),
                    bounds,
                    "/nonexistent".into(),
                    "/nonexistent".into(),
                ),
            ));
            let socket = link.socket().to_owned();
            let listener = UnixListener::bind(&socket).expect("bind");
            let (die, dying) = std::sync::mpsc::channel::<()>();
            let serving = thread::spawn(move || loop {
                let (mut stream, _) = listener.accept().expect("accept");
                let (tag, _) = proto::read_frame(&mut stream).unwrap().unwrap();
                if tag == Tag::Identify {
                    let identity = hylla_sessions::Identity {
                        protocol: hylla_sessions::PROTOCOL,
                        pid: 0,
                        exe: None,
                        exe_dev: None,
                        exe_ino: None,
                        can_hand_over: false,
                    };
                    proto::write_json(&mut stream, Tag::Identity, &identity).unwrap();
                    continue;
                }
                assert_eq!(tag, Tag::Hello);
                match proto::read_frame(&mut stream).unwrap().unwrap() {
                    (Tag::List, _) => {
                        proto::write_json(&mut stream, Tag::Listing, &Vec::<Listed>::new())
                            .unwrap();
                    }
                    (Tag::Open, _) => {
                        let attached = hylla_sessions::Attached {
                            pid: 0,
                            created: true,
                            truncated: false,
                            replay_bytes: 0,
                            cols: 80,
                            rows: 24,
                            offset: 0,
                            resumed: false,
                            sizes: Vec::new(),
                            input_timeout_ms: None,
                            space: None,
                        };
                        proto::write_json(&mut stream, Tag::Attached, &attached).unwrap();
                        proto::write_replay(&mut stream, b"").unwrap();
                        let _ = dying.recv();
                        if let Ending::Pauses = ending {
                            drop(stream);
                            // Never accepts again: a connection waits unheard.
                            let _ = dying.recv();
                            return;
                        }
                        std::fs::remove_file(&socket).expect("the socket goes with it");
                        drop(listener);
                        drop(stream);
                        return;
                    }
                    (other, _) => panic!("the stand-in daemon got {other:?}"),
                }
            });
            (link, dir, die, serving)
        }

        /// The terminal service dying under a shown terminal keeps its pane:
        /// the page hears plain words, never an exit, which would close it,
        /// and a page reattached later hears the same.
        #[test]
        fn a_terminal_whose_service_died_keeps_its_pane_and_says_so() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir, die, serving) = dying_daemon();
            let map = Sessions::default();
            let (_, data) = recording();
            let (page_exits, exit) = exits();
            let lost = Lost::default();
            let session = open_telling(link, &map, 16, data, exit, lost.clone());
            die.send(()).expect("kill the daemon");
            serving.join().expect("the stand-in daemon");
            wait_for("the page to be told", || !lost.lock().unwrap().is_empty());
            let told = lost.lock().unwrap().clone();
            // Stopped, so the window keeps the tab ended at once.
            assert_eq!(
                told,
                [session::Lost {
                    words: "The terminal service stopped, so this shell has ended.".into(),
                    stopped: true,
                    unchecked: false,
                }],
                "{told:?}"
            );
            let words: Vec<String> = told.into_iter().map(|l| l.words).collect();
            // Nothing typed may look sent into a shell that is gone, from the
            // desktop or a phone, and no phone lists it as a live terminal.
            assert!(session::is_lost(&session), "the session is not marked lost");
            assert!(
                write_by_id(&map, 16, b"echo into nothing\r").is_err(),
                "typing into a stopped service's shell was taken"
            );
            thread::sleep(Duration::from_millis(200));
            assert!(
                page_exits.lock().unwrap().is_empty(),
                "an exit closes the pane"
            );
            assert!(
                map.read().unwrap().contains_key(&16),
                "the terminal was dropped before its user closed it"
            );
            drop(session);

            assert_eq!(detach_all(&map), vec![16]);
            let (_, data) = recording();
            let (later_exits, exit) = exits();
            let got = reattach(&map, 16, data, exit).expect("reattach");
            assert_eq!(
                (got.exited, got.lost.as_deref()),
                (None, Some(words[0].as_str()))
            );
            assert!(later_exits.lock().unwrap().is_empty());
            let closed = map.write().unwrap().remove(&16).expect("held until closed");
            close_session(16, closed);
        }

        /// A paused service (SIGSTOP) still holds every shell: it answers
        /// nothing, so whether a shell runs is unknown, never "ended". Only no
        /// service listening at all says the shell is gone.
        #[test]
        fn a_paused_service_cannot_say_a_shell_ended() {
            use std::os::unix::net::UnixListener;
            let dir = tempfile::Builder::new()
                .prefix("hl")
                .tempdir()
                .expect("a socket dir");
            let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
            let link = crate::modules::pty::daemon::test_support::starting(
                dir.path(),
                bounds,
                "/nonexistent".into(),
                "/nonexistent".into(),
            );
            assert_eq!(link.running("desktop-1"), Ok(false), "no service listening");
            // Bound and never served: a connection lands and hears nothing.
            let _paused = UnixListener::bind(link.socket()).expect("bind");
            let said = link.running("desktop-1");
            assert!(said.is_err(), "a paused service was read as {said:?}");
        }

        /// A stopped service under a terminal no page shows yet, as a tab
        /// restored and never opened: the window is still told, so it keeps
        /// the tab ended, and no phone lists the gone shell as one to show.
        #[test]
        fn a_stopped_service_under_an_unshown_terminal_is_told_and_unlisted() {
            let (link, _dir, die, serving) = dying_daemon();
            let map = Sessions::default();
            let lost = Lost::default();
            let (_, data) = recording();
            let (_, exit) = exits();
            let session = try_open_with(
                link,
                &map,
                18,
                &sh(),
                Some((data, exit)),
                lost.clone(),
                &shared(),
            )
            .expect("the daemon starts the shell");
            // Listed while its shell lives: the check below reads the list.
            assert_eq!(
                desktop_sessions_in(&map)
                    .iter()
                    .map(|s| s.id)
                    .collect::<Vec<_>>(),
                vec![18]
            );
            // The page goes, as at a reload: no page is bound when it stops.
            assert_eq!(detach_all(&map), vec![18]);
            die.send(()).expect("kill the daemon");
            serving.join().expect("the stand-in daemon");
            wait_for("the window to be told", || !lost.lock().unwrap().is_empty());
            let told = lost.lock().unwrap().clone();
            assert!(
                told.len() == 1 && told[0].stopped,
                "an unshown terminal's stopped service went untold: {told:?}"
            );
            assert!(session::is_lost(&session));
            assert!(
                desktop_sessions_in(&map).is_empty(),
                "a phone lists a shell whose service stopped as one to show"
            );
            drop(session);
            let closed = map.write().unwrap().remove(&18).expect("held until closed");
            close_session(18, closed);
        }

        /// A paused service under a terminal no page shows yet: whether its
        /// shell runs is unknown, so the window is still told, keeps the tab
        /// as "could not be checked" with Try again, and never as ended.
        #[test]
        fn a_paused_service_under_an_unshown_terminal_is_told_unchecked() {
            let (link, _dir, pause, serving) = stand_in_daemon(Ending::Pauses);
            let map = Sessions::default();
            let lost = Lost::default();
            let (_, data) = recording();
            let (_, exit) = exits();
            let session = try_open_with(
                link,
                &map,
                28,
                &sh(),
                Some((data, exit)),
                lost.clone(),
                &shared(),
            )
            .expect("the stand-in starts the shell");
            // The page goes, as at a reload: no page is bound when it pauses.
            assert_eq!(detach_all(&map), vec![28]);
            pause.send(()).expect("pause the daemon");
            wait_for("the window to be told", || !lost.lock().unwrap().is_empty());
            let told = lost.lock().unwrap().clone();
            pause.send(()).expect("end the stand-in");
            serving.join().expect("the stand-in daemon");
            assert!(
                told.len() == 1 && told[0].unchecked && !told[0].stopped,
                "an unshown terminal's paused service went untold: {told:?}"
            );
            drop(session);
            let closed = map.write().unwrap().remove(&28).expect("held until closed");
            close_session(28, closed);
        }

        /// Terminal numbers repeat across computers, so every list names its
        /// computer by the data directory's own uuid: the same on every list
        /// and every terminal, never the service's socket path, which moves
        /// with the data folder.
        #[test]
        fn every_terminal_listed_names_its_computer_by_a_stable_id() {
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let first = open_in(link, &map, 29, data, exit);
            let (_, data) = recording();
            let (_, exit) = quiet();
            let second = open_in(link, &map, 30, data, exit);
            let once = sessions_in(link).expect("the service lists");
            let again = sessions_in(link).expect("the service lists");
            let computers: std::collections::BTreeSet<String> = once
                .iter()
                .chain(&again)
                .map(|t| t.computer.clone())
                .collect();
            let ours = ids::computer().expect("this computer's id");
            first.kill().expect("end the shell");
            second.kill().expect("end the shell");
            assert_eq!(
                (
                    once.len(),
                    computers.into_iter().collect::<Vec<_>>(),
                    uuid::Uuid::parse_str(&ours).is_ok(),
                    once.iter().any(|t| t.computer == t.service),
                ),
                (2, vec![ours], true, false),
            );
        }

        /// The shells read again, as a pane's Try again reads them, through
        /// the production read on `link`.
        fn read_again(link: &'static Link, map: &Sessions) -> Result<(), String> {
            let next = AtomicU32::new(1);
            retake_lost(link, map, &next, |found| {
                let id = found.id;
                session::adopt_with(link, found, None, host(map, id))
            })
        }

        /// Loses terminal `id`'s connection while the service still runs its
        /// shell, as a paused service that comes back leaves it.
        fn lose_connection(link: &'static Link, id: u32, lost: &Lost) {
            let taker = link
                .attach(&format!("desktop-{id}"))
                .expect("attach")
                .expect("the session");
            wait_for("the loss", || !lost.lock().unwrap().is_empty());
            // A dropped connection leaves the shell running in the service.
            drop(taker);
        }

        /// Proof 5 (K2): a paused service came back, and Try again said
        /// "lost" again: the read re-listed the lost terminal, and the pane
        /// bound to its dead connection. Read again, a shell the service
        /// still runs comes back live, and typing reaches it.
        #[test]
        fn reading_the_shells_again_takes_back_a_lost_shell_that_still_runs() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let lost = Lost::default();
            let _first = open_telling(link, &map, 24, data, exit, lost.clone());
            type_into(&map, 24, "echo be$((1+1))fore\n");
            wait_for("the shell", || has(&page, "be2fore"));
            lose_connection(link, 24, &lost);

            read_again(link, &map).expect("the service answers");
            let (again, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&map, 24, data, exit).expect("reattach");
            let typed = write_by_id(&map, 24, b"echo ba$((1+2))ck\n");
            wait_for("typing to reach the shell again", || has(&again, "ba3ck"));
            assert_eq!((got.exited, got.lost, typed), (None, None, Ok(())));
            let closed = map.write().unwrap().remove(&24).expect("held");
            close_session(24, closed);
        }

        /// The setting changed while the terminal service ran on with the
        /// bound it started with: a shell this app opens waits on the
        /// service's bound when a paste stalls, never on the new setting.
        #[test]
        fn a_shell_opened_waits_on_the_input_bound_the_running_service_started_with() {
            let shipped = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
            let ms = |n| std::num::NonZeroU64::new(n).expect("nonzero");
            let (link, _dir) = crate::modules::pty::daemon::test_support::private_changed(
                hylla_settings::TerminalSessionBounds {
                    input_timeout_ms: ms(4333),
                    ..shipped
                },
                hylla_settings::TerminalSessionBounds {
                    input_timeout_ms: ms(60_000),
                    connect_timeout_ms: ms(700),
                    ..shipped
                },
            );
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let session = session::spawn_daemon(
                link,
                42,
                &hylla_config::Cascade::new(),
                &sh(),
                portable_pty::PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                host_telling(&map, 42, Lost::default()),
                Some(1 << 20),
                Some((data, exit)),
            )
            .expect("the daemon starts the shell");
            assert_eq!(
                session.stall_wait(),
                Some(Duration::from_millis(4333 + 700))
            );
        }

        /// A program busy past the input timeout costs the typing sent while
        /// it was busy, never the terminal: the page is told once what was
        /// dropped, the shell is never said to be lost, and typing after the
        /// program reads again reaches it.
        #[test]
        fn a_stalled_input_is_said_once_and_the_terminal_stays_live() {
            let _fresh = crate::modules::remote::testing::fresh();
            let input = Duration::from_millis(1000);
            let bounds = hylla_settings::TerminalSessionBounds {
                input_timeout_ms: std::num::NonZeroU64::new(1000).expect("nonzero"),
                ..hylla_settings::shipped_terminal_sessions().expect("the shipped bounds")
            };
            let (link, _dir) = crate::modules::pty::daemon::test_support::private_with(bounds);
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            let lost = Lost::default();
            let dropped: Arc<std::sync::Mutex<Vec<session::InputDropped>>> = Arc::default();
            let mut host = host_telling(&map, 41, lost.clone());
            let into = dropped.clone();
            host.on_input_dropped = Box::new(move |d| into.lock().unwrap().push(d));
            let session = session::spawn_daemon(
                link,
                41,
                &hylla_config::Cascade::new(),
                &sh(),
                portable_pty::PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                host,
                Some(1 << 20),
                Some((data, exit)),
            )
            .expect("the daemon starts the shell");
            map.write().unwrap().insert(41, session);
            // Busy past the input timeout, then reading every byte typed.
            let busy = input * 3;
            type_into(
                &map,
                41,
                &format!(
                    "stty raw -echo; echo ra$((1+1))w; sleep {}; \
                     cat | (grep -a -m1 -q zq9x && echo got$((1+1))it)\n",
                    busy.as_secs()
                ),
            );
            wait_for("the shell", || has(&page, "ra2w"));
            // A paste the busy program cannot take; refused once the stall
            // ends the connection is fine, the page says so either way.
            let _ = write_by_id(&map, 41, &[b'a'; 64 * 1024]);
            wait_for("the page to be told its typing was dropped", || {
                !dropped.lock().unwrap().is_empty()
            });
            let told = dropped.lock().unwrap()[0].clone();
            assert_eq!((told.id, told.waited_ms), (41, 1000));
            assert!(told.undelivered > 0, "{told:?}");
            thread::sleep(busy);
            type_into(&map, 41, "zq9x\n");
            wait_for("typing after the stall to reach the program", || {
                has(&page, "got2it")
            });
            assert!(
                lost.lock().unwrap().is_empty(),
                "{:?}",
                lost.lock().unwrap()
            );
            assert_eq!(dropped.lock().unwrap().len(), 1);
            let closed = map.write().unwrap().remove(&41).expect("held");
            close_session(41, closed);
        }

        /// The service, asked again, no longer runs the lost shell: the
        /// pane says it ended, never that the service did not answer.
        #[test]
        fn reading_again_a_lost_shell_the_service_no_longer_runs_says_it_ended() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let lost = Lost::default();
            let _first = open_telling(link, &map, 26, data, exit, lost.clone());
            let mut taker = link
                .attach("desktop-26")
                .expect("attach")
                .expect("the session");
            wait_for("the loss", || !lost.lock().unwrap().is_empty());
            taker.close().expect("end the shell");
            wait_for("the daemon to forget it", || names(link).is_empty());

            read_again(link, &map).expect("the service answers");
            let (_, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&map, 26, data, exit).expect("reattach");
            assert_eq!(got.lost.as_deref(), Some(session::GONE_WORDS));
            let closed = map.write().unwrap().remove(&26).expect("held");
            close_session(26, closed);
        }

        /// A service that still does not answer fails the read: no tab may
        /// change on a guess.
        #[test]
        fn reading_again_while_the_service_is_still_paused_fails() {
            let _fresh = crate::modules::remote::testing::fresh();
            use std::os::unix::net::UnixListener;
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (_, exit) = quiet();
            let lost = Lost::default();
            let _first = open_telling(link, &map, 27, data, exit, lost.clone());
            lose_connection(link, 27, &lost);
            // A service bound and answering nothing, as a paused one is.
            let dir = tempfile::Builder::new()
                .prefix("hl")
                .tempdir()
                .expect("a socket dir");
            let bounds = hylla_settings::shipped_terminal_sessions().expect("the shipped bounds");
            let paused: &'static Link = Box::leak(Box::new(
                crate::modules::pty::daemon::test_support::starting(
                    dir.path(),
                    bounds,
                    "/nonexistent".into(),
                    "/nonexistent".into(),
                ),
            ));
            let _silent = UnixListener::bind(paused.socket()).expect("bind");
            let said = read_again(paused, &map);
            let held = map.read().unwrap().contains_key(&27);
            assert!(
                said.as_ref().is_err_and(|e| e.contains("terminal 27")) && held,
                "{said:?}, held {held}"
            );
            let closed = map.write().unwrap().remove(&27).expect("held");
            close_session(27, closed);
        }

        /// A desktop app as the read sees one: its terminals, and, when
        /// `fanout`, the phone link's settings, which taking a shell in reads.
        fn desktop_app(fanout: bool) -> tauri::App<tauri::test::MockRuntime> {
            let mut builder = tauri::test::mock_builder().manage(PtyState::default());
            if fanout {
                let link = hylla_settings::shipped_phone_link().expect("the seed parses");
                let bounds = crate::phone_link::FanoutBounds::default();
                bounds.follow(Some(&link));
                builder = builder.manage(bounds);
            }
            builder
                .build(tauri::test::mock_context(tauri::test::noop_assets()))
                .expect("the mock app builds")
        }

        /// A terminal of `app`'s on the app's own service whose connection is
        /// lost while its shell runs on, after it has shown `before`.
        fn lost_but_running(app: &tauri::App<tauri::test::MockRuntime>, id: u32) -> Arc<Session> {
            use tauri::Manager as _;
            let link = daemon::link().expect("the app's service");
            let state = app.state::<PtyState>();
            // The launch's own adoption has run, as it has by any Try again.
            *state.adopted.lock().unwrap() = true;
            let (page, data) = recording();
            let (_, exit) = quiet();
            let lost = Lost::default();
            let first = open_telling(link, &state.sessions, id, data, exit, lost.clone());
            type_into(&state.sessions, id, "echo be$((1+1))fore\n");
            wait_for("the shell", || has(&page, "be2fore"));
            lose_connection(link, id, &lost);
            first
        }

        /// Item K2 through the read a pane's Try again runs (the command's
        /// own body): a lost shell the service still runs comes back live,
        /// and typing reaches it.
        #[test]
        fn try_again_through_the_pages_read_takes_back_a_lost_shell() {
            let _fresh = crate::modules::remote::testing::fresh();
            use tauri::Manager as _;
            const ID: u32 = 4_100_001;
            let app = desktop_app(true);
            let _first = lost_but_running(&app, ID);
            let state = app.state::<PtyState>();
            let read = tauri::async_runtime::block_on(shells_read(app.handle().clone(), &state));
            let (again, data) = recording();
            let (_, exit) = quiet();
            let got = reattach(&state.sessions, ID, data, exit).expect("reattach");
            let typed = write_by_id(&state.sessions, ID, b"echo ba$((1+2))ck\n");
            wait_for("typing to reach the shell again", || has(&again, "ba3ck"));
            assert_eq!(
                (
                    read.map(|d| d.live.contains(&ID)),
                    got.exited,
                    got.lost,
                    typed
                ),
                (Ok(true), None, None, Ok(())),
            );
            let closed = state.sessions.write().unwrap().remove(&ID).expect("held");
            close_session(ID, closed);
        }

        /// A read that lets go of a lost shell to take it back, and then
        /// cannot, must not leave it held by nobody: its tab would lose the
        /// shell the service still runs. It keeps it as it was, lost, says
        /// why, and the next Try again asks again.
        #[test]
        fn a_read_that_cannot_take_a_lost_shell_back_keeps_it() {
            let _fresh = crate::modules::remote::testing::fresh();
            use tauri::Manager as _;
            const ID: u32 = 4_100_002;
            // No phone link settings: taking the shell in fails, as it would
            // with them unreadable.
            let app = desktop_app(false);
            let _first = lost_but_running(&app, ID);
            let state = app.state::<PtyState>();
            let read = tauri::async_runtime::block_on(shells_read(app.handle().clone(), &state));
            let held = state
                .sessions
                .read()
                .unwrap()
                .get(&ID)
                .map(|s| session::is_lost(s));
            let runs = daemon::link()
                .expect("the app's service")
                .running(&daemon::session_name(ID));
            assert!(
                read.as_ref()
                    .is_err_and(|e| e.contains("phone link settings"))
                    && held == Some(true)
                    && runs == Ok(true),
                "read {read:?}, held {held:?}, runs {runs:?}"
            );
            let closed = state.sessions.write().unwrap().remove(&ID).expect("held");
            close_session(ID, closed);
        }

        /// A connection dropped while the daemon still runs the shell is not
        /// a stopped service: the words say the shell still runs.
        #[test]
        fn a_terminal_that_lost_only_its_connection_says_the_shell_still_runs() {
            let (link, _dir) = private();
            let map = Sessions::default();
            let (_, data) = recording();
            let (page_exits, exit) = exits();
            let lost = Lost::default();
            let _session = open_telling(link, &map, 17, data, exit, lost.clone());
            let mut taker = link
                .attach("desktop-17")
                .expect("attach")
                .expect("the session");
            wait_for("the page to be told", || !lost.lock().unwrap().is_empty());
            let words = lost.lock().unwrap().clone();
            assert!(
                words.len() == 1 && words[0].words.contains("still running") && !words[0].stopped,
                "{words:?}"
            );
            assert!(
                page_exits.lock().unwrap().is_empty(),
                "an exit closes the pane"
            );
            taker.close().expect("end the shell");
            wait_for("the daemon to forget it", || names(link).is_empty());
        }

        /// A person closes a terminal that ended with no page, and the close
        /// panics. The map is let go of before the close, so the panic
        /// poisons nothing: the closed terminal is gone from the map, and the
        /// next terminal is typed into and closed as before.
        #[test]
        fn a_close_that_panics_leaves_the_terminal_map_whole_and_free() {
            let _fresh = crate::modules::remote::testing::fresh();
            let (link, _dir) = private();
            let map = Sessions::default();
            let (page, data) = recording();
            let (_, exit) = quiet();
            drop(open_in(link, &map, 93, data, exit));
            type_into(&map, 93, "echo re$((4+3))dy\n");
            wait_for("the prompt", || has(&page, "re7dy"));
            assert_eq!(detach_all(&map), vec![93]);
            type_into(&map, 93, "exit 8\n");
            wait_for("the session to be held as ended", || {
                map.read().unwrap().get(&93).is_some_and(|s| {
                    session::lock_sink(&s.sink).ended == Some(session::Gone::Exit(8))
                })
            });

            let closed = {
                let _panics = test_support::close_panics(93);
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| end(&map, 93)))
            };
            assert!(closed.is_err(), "the close did not panic");
            assert!(
                !map.is_poisoned(),
                "the terminal map was held through the close"
            );
            assert!(
                !map.read().unwrap().contains_key(&93),
                "the closed terminal is still held"
            );

            let (page, data) = recording();
            let (_, exit) = quiet();
            drop(open_in(link, &map, 94, data, exit));
            type_into(&map, 94, "echo af$((5+5))ter\n");
            wait_for("the next prompt", || has(&page, "af10ter"));
            assert_eq!(held_ids(&map), vec![94]);
            assert_eq!(detach_all(&map), vec![94]);
            end(&map, 94).expect("end the next terminal");
            wait_for("this app to forget it", || {
                !map.read().unwrap().contains_key(&94)
            });
            wait_for("the daemon to forget both", || names(link).is_empty());
        }

        /// A panic elsewhere while the terminal map is written leaves its lock
        /// poisoned; every command that reads or writes the map still answers.
        #[test]
        fn a_poisoned_terminal_map_still_answers_every_command() {
            let map = Sessions::default();
            let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _held = map.write_map();
                panic!("a panic while the terminal map is written");
            }));
            assert!(poisoned.is_err() && map.is_poisoned());
            let state = PtyState {
                sessions: map.clone(),
                next_id: Arc::new(AtomicU32::new(1)),
                adopted: Arc::default(),
            };
            assert!(state.take(7).is_none());
            assert!(write_by_id(&map, 7, b"x").is_err());
            assert!(resize_desktop(&map, 7, 80, 24).is_err());
            assert!(remote_attach_in(&map, 7).is_none());
            assert!(end(&map, 7).is_err());
            let (data, exit) = quiet();
            assert!(reattach(&map, 7, data, exit).is_err());
            assert!(held_ids(&map).is_empty());
            assert!(detach_all(&map).is_empty());
            assert!(desktop_sessions_in(&map).is_empty());
            assert!(idle(&map));
            assert_eq!(quit(&map), 0);
        }
    }
}
