pub mod app_store;
pub mod attachments;
pub mod bell;
pub mod cli_install;
pub mod desktop_settings;
pub mod file_drop;
pub mod focus;
pub mod hylla;
pub mod instance;
pub mod modules;
pub mod notices;
pub mod pair_approval;
pub mod phone_link;
pub mod quit_guard;
pub mod recovery;
pub mod refusal;
pub mod settings_cmds;
pub mod settings_groups;
#[cfg(unix)]
mod terminal_env;
#[cfg(test)]
mod test_dirs;
pub mod trust;
#[cfg(unix)]
pub mod update_now;
#[cfg(feature = "wdio")]
mod wdio_fault;
#[cfg(all(feature = "wdio", target_os = "macos"))]
mod wdio_native;

use modules::{agent, fonts, fs, git, history, lsp, pty, remote, shell, theme, workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
#[cfg(target_os = "macos")]
use tauri::{PhysicalPosition, WindowEvent};
use tauri_plugin_window_state::StateFlags;

/// Drained on first read so HMR / re-mounts can't replay the launch dir.
#[derive(Default)]
struct LaunchDir(Mutex<Option<String>>);

#[tauri::command]
fn get_launch_dir(state: State<'_, LaunchDir>) -> Option<String> {
    state.0.lock().expect("LaunchDir mutex poisoned").take()
}

/// The operating system this desktop runs on. A paired phone asks, because
/// which keys a keyboard has is the desktop's fact, never the phone's.
#[tauri::command]
fn desktop_platform() -> &'static str {
    std::env::consts::OS
}

/// This computer's own name, as its owner set it. A paired phone lists every
/// terminal under it, because a terminal runs here and never on the phone.
#[tauri::command]
fn desktop_name() -> String {
    owner_given_name().unwrap_or_else(|| computer_name(&tauri_plugin_os::hostname()))
}

/// The name the owner gave this Mac in System Settings. Its host name is not
/// that: a network hands one out, and it reads as `Mac-38.lan`.
#[cfg(target_os = "macos")]
fn owner_given_name() -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8(out.stdout).ok()?;
    let name = name.trim();
    (!name.is_empty() && !name.chars().any(char::is_control)).then(|| name.to_owned())
}

/// Elsewhere the host name is the name the owner set.
#[cfg(not(target_os = "macos"))]
fn owner_given_name() -> Option<String> {
    None
}

/// The host name without the `.local` a Mac adds for its own network: the
/// suffix names a lookup rule, not the machine.
fn computer_name(host: &str) -> String {
    let name = host.trim();
    name.strip_suffix(".local").unwrap_or(name).to_owned()
}

#[cfg(test)]
mod computer_name_tests {
    use super::computer_name;

    #[test]
    fn a_macs_local_suffix_is_dropped_and_any_other_name_is_kept_whole() {
        assert_eq!(
            computer_name("Evans-MacBook-Pro.local\n"),
            "Evans-MacBook-Pro"
        );
        assert_eq!(computer_name("build-box"), "build-box");
        assert_eq!(computer_name("host.example.com"), "host.example.com");
        assert_eq!(computer_name("local"), "local");
    }
}

fn parse_launch_dir() -> Option<String> {
    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&arg) else {
            continue;
        };
        if !canon.is_dir() {
            continue;
        }
        return Some(crate::modules::fs::to_canon(&canon));
    }
    None
}

#[tauri::command]
async fn open_settings_window(app: tauri::AppHandle, tab: Option<String>) -> Result<(), String> {
    let url_path = match tab.as_deref() {
        Some(t) if !t.is_empty() => format!("settings.html?tab={}", t),
        _ => "settings.html".to_string(),
    };

    if let Some(window) = app.get_webview_window("settings") {
        if let Err(e) = focus::float_over_main(&window) {
            log::error!("settings: the open window's level could not be set: {e}");
        }
        if let Err(e) = focus::bring_forward(&window) {
            log::error!("settings: the open window could not be brought forward: {e}");
        }
        if let Some(t) = tab.as_deref().filter(|s| !s.is_empty()) {
            // emit() serializes via JSON — no string-escape footgun, unlike
            // eval() with format!(). Frontend listens via Tauri event API.
            let _ = window.emit("hylla:settings-tab", t);
        }
        return Ok(());
    }

    let builder = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url_path.into()))
        .title("Settings")
        .inner_size(900.0, 700.0)
        .min_inner_size(820.0, 620.0)
        .resizable(true)
        .visible(false);

    // Tie lifecycle to the main window so settings minimizes/closes with it.
    // macOS: skip parent() — child + always_on_top leaves the settings webview
    // behind the main window except while the parent is being dragged (#33).
    #[cfg(not(target_os = "macos"))]
    let builder = if let Some(main) = app.get_webview_window("main") {
        builder.parent(&main).map_err(|e| e.to_string())?
    } else {
        builder
    };

    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    // On Linux/Windows we render our own titlebar, so drop native chrome
    // and make the window transparent.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let builder = builder.decorations(false).transparent(true);

    let window = builder.build().map_err(|e| e.to_string())?;
    // Kept above the main app window so it is not hidden when the user
    // clicks back into the editor or terminal (#33). Set before it is shown.
    focus::float_over_main(&window).map_err(|e| e.to_string())?;

    // Some Linux compositors (GNOME/Mutter with CSD-by-default) ignore the
    // builder-time decorations flag — re-assert it after realize.
    #[cfg(target_os = "linux")]
    {
        let _ = window.set_decorations(false);
    }

    #[cfg(target_os = "macos")]
    if let Some(main) = app.get_webview_window("main") {
        if let (Ok(main_pos), Ok(main_size), Ok(settings_size)) = (
            main.outer_position(),
            main.outer_size(),
            window.outer_size(),
        ) {
            let x = main_pos.x
                + ((main_size.width as i32).saturating_sub(settings_size.width as i32)) / 2;
            let y = main_pos.y
                + ((main_size.height as i32).saturating_sub(settings_size.height as i32)) / 2;
            let _ = window.set_position(PhysicalPosition::new(x, y));
        } else {
            let _ = window.center();
        }
    }

    Ok(())
}

/// The LAN server and the declaration it was built from.
struct RemoteHost<R: tauri::Runtime = tauri::Wry> {
    /// What the server's remote calls run against.
    app: tauri::AppHandle<R>,
    /// Where the phone link is declared; `None` for a host handed a cascade.
    settings: Option<Declared>,
    server: tokio::sync::Mutex<Slot>,
    /// Wakes the watcher on every apply, so a new declaration is served at
    /// once rather than at the old recheck.
    changed: tokio::sync::Notify,
    /// The fault last seen, for a window that opens after it was announced:
    /// the launch's own fault fires before any window listens.
    fault: std::sync::Mutex<Option<String>>,
    /// Labels of the windows showing a pairing code now. While any does, a
    /// pairing is in progress and the next pairing's networks are listened on.
    offering: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// Why the record of removed devices could not be read or saved, for
    /// Settings › Pairing to show: a device removed while offline is then not
    /// told so after a relaunch, which nobody would learn from a log.
    removed_fault: std::sync::Mutex<Option<String>>,
    /// Where this machine's addresses are read from.
    networks: Networks,
}

/// Where the host learns which addresses this machine holds, and on which
/// network each is.
enum Networks {
    /// The routing table and Tailscale, read at each look.
    System,
    /// A list a test edits, standing in for networks that come and go.
    #[cfg(test)]
    Fixed(std::sync::Arc<std::sync::Mutex<Vec<(std::net::SocketAddr, hylla_settings::Route)>>>),
}

/// A cheap look at this machine's networks: two looks differ when a network
/// was gained or lost in between. `None` when the look itself failed.
type NetworkMark = Option<Vec<Option<std::net::IpAddr>>>;

impl Networks {
    async fn mark(&self) -> NetworkMark {
        match self {
            Self::System => {
                match tauri::async_runtime::spawn_blocking(phone_link::route_mark).await {
                    Ok(Ok(sources)) => Some(
                        sources
                            .into_iter()
                            .map(|s| s.map(std::net::IpAddr::V4))
                            .collect(),
                    ),
                    Ok(Err(e)) => {
                        log::error!(
                            "remote terminal: this computer's networks can't be looked at: {e}"
                        );
                        None
                    }
                    Err(e) => {
                        log::error!("remote terminal: the network look did not finish: {e}");
                        None
                    }
                }
            }
            #[cfg(test)]
            Self::Fixed(fixed) => Some(
                fixed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .map(|(addr, _)| Some(addr.ip()))
                    .collect(),
            ),
        }
    }
}

/// A clock that ticks every `every` after the first wait, or never.
fn every_tick(every: Option<std::time::Duration>) -> Option<tokio::time::Interval> {
    every.map(|every| {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick
    })
}

async fn tick(clock: &mut Option<tokio::time::Interval>) {
    match clock {
        Some(clock) => {
            clock.tick().await;
        }
        None => std::future::pending().await,
    }
}

/// An address the link may listen on, and the network it is, if any.
type Candidate = (std::net::SocketAddr, Option<hylla_settings::Route>);

/// The candidates declared beside `listen`.
fn further(listen: std::net::SocketAddr, candidates: &[Candidate]) -> Vec<std::net::SocketAddr> {
    candidates
        .iter()
        .map(|(addr, _)| *addr)
        .filter(|addr| *addr != listen)
        .collect()
}

/// What the watcher last read from the phone-link row.
#[derive(Debug, PartialEq)]
enum Applied {
    /// `None` is no row: the link off.
    Row(Option<Box<hylla_settings::PhoneLink>>),
    /// The row could not be read; carries what the user is shown.
    Unreadable(String),
}

/// The settings.db the phone-link row lives in, and the data directory the
/// link keeps its key and paired phones under.
struct Declared {
    db: hylla_settings::SettingsDb,
    data_root: camino::Utf8PathBuf,
}

struct Slot {
    server: Option<remote::RemoteServer>,
    /// A rotation that did not land: until one does, the stored key and
    /// enrolled phones are the rotated-out ones and must never be served again.
    unrotated: bool,
    cascade: hylla_config::Cascade,
    /// `None` without a bind.
    recheck: Option<std::time::Duration>,
    /// What the row last read as, so the watcher applies an edit made
    /// elsewhere (MCP) exactly once. `None` until the first read.
    applied: Option<Applied>,
    /// Why the applied declaration serves nothing, kept so every later look
    /// shows it rather than reading as simply off.
    refused: Option<String>,
    /// How often the watcher reconciles while nothing is served: the row's
    /// own expiry recheck.
    poll: Option<std::time::Duration>,
    /// How often the watcher re-reads the row, so an edit made outside this
    /// app (MCP) takes effect promptly whether or not anything is served.
    settings_poll: Option<std::time::Duration>,
    /// A listener came up for the row now applied, so one that is gone has
    /// stopped rather than never started.
    listened: bool,
    /// Bumped on every row applied or taken down, so the watcher can tell
    /// every window of a change whether or not a fault came with it.
    applied_count: u64,
    /// The row's `listen`, while the link is on.
    listen: Option<std::net::SocketAddr>,
    /// Where the running server may listen, as last looked up; empty for a
    /// host handed a cascade, which listens where that declares.
    candidates: Vec<Candidate>,
    /// Why the declared address could not be listened on when something
    /// needed it; cleared once it is, or once nothing needs it.
    bind_fault: Option<String>,
    address_loss: Option<AddressLoss>,
}

impl Slot {
    fn serving(cascade: hylla_config::Cascade, recheck: Option<std::time::Duration>) -> Self {
        Self {
            server: None,
            unrotated: false,
            cascade,
            recheck,
            applied: None,
            refused: None,
            poll: None,
            settings_poll: None,
            listened: false,
            applied_count: 0,
            listen: None,
            candidates: Vec::new(),
            bind_fault: None,
            address_loss: None,
        }
    }

    /// Ready: a server is up, every listener it holds still answers, and the
    /// declared address took when something needed it. Holding no listener
    /// is ready, not a fault: no device and no code on screen wants one.
    fn listening(&self) -> bool {
        self.bind_fault.is_none()
            && self
                .server
                .as_ref()
                .is_some_and(remote::RemoteServer::is_listening)
    }
}

/// The shipped row's re-read interval. Used only where the user's own cannot
/// be used — no row, one that does not parse, or a raw 0 — since without any
/// re-read a row created or repaired outside the app would never be seen.
fn shipped_settings_poll() -> Option<std::time::Duration> {
    match hylla_settings::shipped_phone_link() {
        Ok(link) => Some(std::time::Duration::from_millis(
            link.tuning.settings_recheck_ms,
        )),
        Err(e) => {
            log::error!("remote terminal: the shipped phone link does not parse: {e}");
            None
        }
    }
}

/// The headline Settings › Pairing shows when the record of removed devices
/// cannot be read; the setting and its error follow on the next line.
const REMOVED_UNREAD: &str =
    "The list of removed devices can't be read. A device removed while it was off may not be told so.";
/// The same, when the record could not be written.
const REMOVED_UNSAVED: &str =
    "The list of removed devices was not saved. A device removed while it was off may not be told so after a restart.";

/// The app log rotates at this size: the plugin's 40 KB default holds only minutes of history.
const LOG_FILE_BYTES: u128 = 5_000_000;
/// Rotated log files kept: the plugin removes older ones, so the folder stays near 25 MB.
const LOG_FILES_KEPT: usize = 5;

/// Every remote-terminal fault the watcher sees, or `null` once it clears.
const REMOTE_FAULT_EVENT: &str = "hylla:remote-terminal-fault";
/// The whole live connection list, on every join and every leave.
const REMOTE_CONNECTIONS_EVENT: &str = "hylla:remote-connections";
const REMOTE_PAIR_REQUESTS_EVENT: &str = "hylla:remote-pair-requests";
/// Every hold that lands, so the indicator in one window is never showing the
/// opposite of what another window just did. `REMOTE_PAUSED_EVENT` in
/// `src/lib/remote/phoneLink.ts` is the twin.
const REMOTE_PAUSED_EVENT: &str = "hylla:remote-paused";
/// Who holds a terminal, on every change and on a renewal while one side keeps
/// typing. Both ends listen: a phone's `listen` rides this same desktop, so one
/// emit draws the cursor in both apps. `TERMINAL_OWNER_EVENT` in
/// `src/modules/terminal/lib/terminalOwner.ts` is the twin.
const TERMINAL_OWNER_EVENT: &str = "hylla:terminal-owner";

#[derive(Debug)]
enum HostError {
    Config(Box<hylla_config::ConfigError>),
    Link(Box<remote::LinkStoreError>),
    Pairing(Box<remote::PairingError>),
    Unrotated(Box<remote::LinkStoreError>),
    Remote(Box<remote::RemoteError>),
    /// The phone-link row refused at the point of use.
    Declaration(Vec<hylla_settings::InvalidPhoneLink>),
    /// settings.db could not be read.
    Settings(Box<hylla_settings::SettingsError>),
    /// The declaration last applied was refused; nothing is served until a
    /// new one is saved. Carries that refusal's text.
    Unserved(String),
    /// Something uses the link and the declared address is on no network it
    /// may be opened on now. A state: the network can come back.
    Unlistened(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Declaration(refused) => {
                let lines: Vec<String> = refused.iter().map(ToString::to_string).collect();
                write!(f, "Pairing settings refused: {}", lines.join("; "))
            }
            // Only a corrupt row is the user's to fix; a lock or disk fault
            // clears on its own, and saving would not help.
            Self::Settings(e) => match e.as_ref() {
                hylla_settings::SettingsError::CorruptRow(_) => write!(
                    f,
                    "Pairing is off: settings row `{}` cannot be read. Fix: save it again in Settings > Pairing. ({e})",
                    hylla_settings::PHONE_LINK_KEY
                ),
                _ => write!(
                    f,
                    "Pairing is off: settings could not be read (busy or disk error). It retries on its own."
                ),
            },
            Self::Unserved(refused) | Self::Unlistened(refused) => write!(f, "{refused}"),
            Self::Config(e) => write!(f, "Pairing settings unreadable: {e}"),
            Self::Link(e) => write!(f, "{e}"),
            Self::Pairing(e) => write!(f, "{e}"),
            Self::Unrotated(e) => write!(
                f,
                // First line for the panel; the rest names the file and cause.
                "The new key did not save. Pairing is off until it does.\n{e}"
            ),
            Self::Remote(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for HostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Config(e) => Some(e.as_ref()),
            Self::Link(e) | Self::Unrotated(e) => Some(e.as_ref()),
            Self::Pairing(e) => Some(e.as_ref()),
            Self::Remote(e) => Some(e.as_ref()),
            Self::Settings(e) => Some(e.as_ref()),
            Self::Declaration(_) | Self::Unserved(_) | Self::Unlistened(_) => None,
        }
    }
}

impl HostError {
    /// Disk or socket state, as against a declaration that is wrong.
    fn is_state(&self) -> bool {
        match self {
            Self::Config(_) | Self::Declaration(_) | Self::Unserved(_) => false,
            Self::Link(e) => e.is_state(),
            Self::Pairing(e) => e.is_state(),
            Self::Unrotated(_) | Self::Settings(_) | Self::Unlistened(_) => true,
            Self::Remote(e) => e.is_state(),
        }
    }

    /// Another listener still holds the address — the one this host just
    /// dropped, whose task has not yet been cancelled.
    fn is_address_in_use(&self) -> bool {
        matches!(
            self,
            Self::Remote(e) if matches!(
                e.as_ref(),
                remote::RemoteError::Bind { source, .. }
                    if source.kind() == std::io::ErrorKind::AddrInUse
            )
        )
    }
}

/// How long a restart waits for the listener it dropped to let go of the
/// address. A dropped server's task is cancelled asynchronously, so an
/// immediate rebind of the same address can meet it.
const REBIND_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const REBIND_RETRY: std::time::Duration = std::time::Duration::from_millis(25);

/// When the watcher must next look: the earliest offer or device expiry.
struct Serving {
    next_expiry: Option<std::time::SystemTime>,
}

impl<R: tauri::Runtime> RemoteHost<R> {
    /// A host over a cascade handed in whole, for driving the server directly.
    #[cfg(test)]
    fn new(cascade: hylla_config::Cascade, app: tauri::AppHandle<R>) -> Result<Self, HostError> {
        let recheck = remote::declared_expiry_recheck(&cascade)
            .map_err(|e| HostError::Remote(Box::new(e)))?;
        Ok(Self {
            app,
            settings: None,
            server: tokio::sync::Mutex::new(Slot::serving(cascade, recheck)),
            changed: tokio::sync::Notify::new(),
            fault: std::sync::Mutex::new(None),
            offering: std::sync::Mutex::default(),
            removed_fault: std::sync::Mutex::new(None),
            networks: Networks::System,
        })
    }

    /// Off until [`RemoteHost::load`] reads the row.
    fn declared(
        db: hylla_settings::SettingsDb,
        data_root: camino::Utf8PathBuf,
        app: tauri::AppHandle<R>,
    ) -> Self {
        Self {
            app,
            settings: Some(Declared { db, data_root }),
            server: tokio::sync::Mutex::new(Slot::serving(hylla_config::Cascade::new(), None)),
            changed: tokio::sync::Notify::new(),
            fault: std::sync::Mutex::new(None),
            offering: std::sync::Mutex::default(),
            removed_fault: std::sync::Mutex::new(None),
            networks: Networks::System,
        }
    }

    /// A declared host whose networks are `fixed`, which the test edits.
    #[cfg(test)]
    fn declared_on(
        db: hylla_settings::SettingsDb,
        data_root: camino::Utf8PathBuf,
        app: tauri::AppHandle<R>,
        fixed: std::sync::Arc<std::sync::Mutex<Vec<(std::net::SocketAddr, hylla_settings::Route)>>>,
    ) -> Self {
        Self {
            networks: Networks::Fixed(fixed),
            ..Self::declared(db, data_root, app)
        }
    }

    fn offering_now(&self) -> bool {
        !self
            .offering
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Window `label` shows a pairing code now, or stopped showing one. The
    /// next pairing's networks are listened on exactly while some window
    /// does; a phone already paired keeps its own either way.
    /// A code shown again answers again, so a window told once that nothing
    /// could listen is told again rather than met with silence.
    async fn set_offering(&self, label: &str, shown: bool) -> Result<(), String> {
        if !self.mark_offering(label, shown) && !shown {
            return Ok(());
        }
        self.relisten().await
    }

    /// Records whether window `label` shows a code; true when that changed.
    fn mark_offering(&self, label: &str, shown: bool) -> bool {
        let mut labels = self
            .offering
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = if shown {
            labels.insert(label.to_owned())
        } else {
            labels.remove(label)
        };
        // At once and under the same lock, so the code pairs nothing the moment the last window
        // stops showing it, before any listener closes.
        if let Some(book) = self.app.try_state::<phone_link::RouteBook>() {
            book.set_code_shown(!labels.is_empty());
        }
        changed
    }

    /// Listens where something uses the link now, and has the watcher tell
    /// every window what changed.
    async fn relisten(&self) -> Result<(), String> {
        let outcome = {
            let mut slot = self.server.lock().await;
            self.relisten_locked(&mut slot).await
        };
        self.record(&outcome);
        self.changed.notify_waiters();
        outcome.map_err(|e| e.to_string())
    }

    fn note_fault(&self, fault: Option<String>) {
        *self
            .fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = fault;
    }

    fn fault(&self) -> Option<String> {
        self.fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    async fn read_row(declared: &Declared) -> Applied {
        match declared.db.phone_link().await {
            Ok(link) => Applied::Row(link.map(Box::new)),
            Err(e) => {
                // The shown text names the kind of fault; the detail is for
                // whoever reads the log.
                log::warn!("remote terminal: reading settings row `phone_link`: {e}");
                Applied::Unreadable(HostError::Settings(Box::new(e)).to_string())
            }
        }
    }

    /// Whether the row now reads differently from what was last applied.
    async fn row_changed(&self) -> bool {
        let Some(declared) = &self.settings else {
            return false;
        };
        let read = Self::read_row(declared).await;
        self.server.lock().await.applied.as_ref() != Some(&read)
    }

    fn address_loss(&self, slot: &mut Slot, loss: Option<AddressLoss>) {
        if slot.address_loss != loss {
            slot.address_loss = loss;
            if let Err(e) = self.app.emit("hylla://phone-address-changed", ()) {
                log::warn!("phone link: could not announce address change: {e}");
            }
        }
    }

    /// Reads the row and applies it when it differs from what is served. An
    /// absent row is the link off; an unreadable one takes the link down.
    async fn load(&self) -> Result<(), HostError> {
        let Some(declared) = &self.settings else {
            return Ok(());
        };
        let read = Self::read_row(declared).await;
        if self.server.lock().await.applied.as_ref() == Some(&read) {
            return Ok(());
        }
        match read {
            Applied::Row(link) => self.apply(link.as_deref()).await,
            Applied::Unreadable(why) => self.take_down(why).await,
        }
    }

    /// Fails closed on a row that cannot be read: serving the last good row
    /// would keep a phone attached under settings nobody can see or check.
    async fn take_down(&self, why: String) -> Result<(), HostError> {
        if let Some(bounds) = self.app.try_state::<phone_link::FanoutBounds>() {
            bounds.follow(None);
        }
        {
            let mut slot = self.server.lock().await;
            slot.applied = Some(Applied::Unreadable(why.clone()));
            slot.server = None;
            slot.recheck = None;
            slot.poll = None;
            slot.cascade = hylla_config::Cascade::new();
            slot.refused = Some(why.clone());
            slot.listened = false;
            slot.listen = None;
            slot.candidates = Vec::new();
            slot.bind_fault = None;
            self.address_loss(&mut slot, None);
            slot.applied_count = slot.applied_count.wrapping_add(1);
            if slot.settings_poll.is_none() {
                slot.settings_poll = shipped_settings_poll();
            }
        }
        let outcome = Err(HostError::Unserved(why));
        self.record(&outcome);
        self.changed.notify_waiters();
        outcome
    }

    /// Serves `link` now: the running server stops and, when the link is on,
    /// a new one starts over the same key and paired phones. Nothing
    /// relaunches. `None` is no row: the link off.
    async fn apply(&self, link: Option<&hylla_settings::PhoneLink>) -> Result<(), HostError> {
        let outcome = self.apply_inner(link).await;
        self.record(&outcome);
        self.changed.notify_waiters();
        outcome
    }

    async fn apply_inner(&self, link: Option<&hylla_settings::PhoneLink>) -> Result<(), HostError> {
        let Some(declared) = &self.settings else {
            return Ok(());
        };
        // A host with no terminal state (a test's mock app) has no spawns to feed.
        if let Some(bounds) = self.app.try_state::<phone_link::FanoutBounds>() {
            bounds.follow(link);
        }
        let mut slot = self.server.lock().await;
        slot.applied = Some(Applied::Row(link.cloned().map(Box::new)));
        // A link still on is served again at once, so a phone on it is told
        // to dial back; one turned off is refused, as it always was.
        if let Some(running) = slot.server.take() {
            if link.is_some_and(|l| l.enabled) {
                running.stop_to_restart();
            }
        }
        slot.recheck = None;
        slot.refused = None;
        slot.listened = false;
        slot.listen = None;
        slot.candidates = Vec::new();
        slot.bind_fault = None;
        self.address_loss(&mut slot, None);
        slot.applied_count = slot.applied_count.wrapping_add(1);
        slot.cascade = hylla_config::Cascade::new();
        let Some(link) = link else {
            slot.poll = None;
            slot.settings_poll = shipped_settings_poll();
            return Ok(());
        };
        slot.poll = (link.tuning.expiry_recheck_secs > 0)
            .then(|| std::time::Duration::from_secs(link.tuning.expiry_recheck_secs));
        // A raw 0 slips past the save's refusal; the row must still be re-read,
        // or no repair made outside the app would ever be seen.
        slot.settings_poll = (link.tuning.settings_recheck_ms > 0)
            .then(|| std::time::Duration::from_millis(link.tuning.settings_recheck_ms))
            .or_else(shipped_settings_poll);
        let outcome = self
            .serve_locked(&mut slot, link, &declared.data_root)
            .await;
        if let Err(e) = &outcome {
            if !e.is_state() {
                self.address_loss(&mut slot, None);
                slot.server = None;
                slot.refused = Some(e.to_string());
            }
        }
        outcome
    }

    async fn serve_locked(
        &self,
        slot: &mut Slot,
        link: &hylla_settings::PhoneLink,
        data_root: &camino::Utf8Path,
    ) -> Result<(), HostError> {
        let mut cascade = phone_link::cascade(link, data_root).map_err(HostError::Declaration)?;
        let listen = link.listen.as_deref().and_then(|l| l.trim().parse().ok());
        if let (true, Some(listen)) = (link.enabled, listen) {
            let (candidates, _) = self.candidates(listen).await;
            phone_link::with_also_bind(&mut cascade, &further(listen, &candidates));
            slot.listen = Some(listen);
            slot.candidates = candidates;
        }
        slot.recheck = remote::declared_expiry_recheck(&cascade)
            .map_err(|e| HostError::Remote(Box::new(e)))?;
        slot.cascade = cascade;
        let deadline = tokio::time::Instant::now() + REBIND_WAIT;
        loop {
            match self.reconcile_locked(slot).await {
                Err(e) if e.is_address_in_use() && tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(REBIND_RETRY).await;
                }
                other => return other.map(drop),
            }
        }
    }

    /// Every address the link may listen on now, `listen` first, each with
    /// the network it is. Best effort: a lookup that fails offers `listen`
    /// alone on no network, and says so in the log. Loopback and public
    /// addresses skip the lookup.
    /// The flag is true only when a usable interface inventory confirms the stored address is absent.
    async fn candidates(&self, listen: std::net::SocketAddr) -> (Vec<Candidate>, bool) {
        match &self.networks {
            Networks::System => {}
            // The list is what this machine holds: a `listen` gone from it is not held.
            #[cfg(test)]
            Networks::Fixed(fixed) => {
                let fixed = fixed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let missing = !fixed.is_empty() && !fixed.iter().any(|(addr, _)| *addr == listen);
                return (
                    fixed
                        .iter()
                        .map(|(addr, route)| (*addr, Some(*route)))
                        .collect(),
                    missing,
                );
            }
        }
        let alone = (vec![(listen, None)], false);
        let std::net::IpAddr::V4(ip) = listen.ip() else {
            return alone;
        };
        if phone_link::address_kind(ip, &[]).is_none() {
            return alone;
        }
        let order = match self.address_order().await {
            Ok(order) => order,
            Err(e) => {
                log::warn!("remote terminal: {listen} alone, on no network: {e}");
                return alone;
            }
        };
        match tauri::async_runtime::spawn_blocking(move || {
            phone_link::address_choices(&order).map(|choices| {
                let missing = !choices.is_empty()
                    && !choices.iter().any(|choice| choice.ip == ip)
                    && phone_link::interface_holds(ip) == Some(false);
                (phone_link::candidates(listen, &choices), missing)
            })
        })
        .await
        {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => {
                log::warn!("remote terminal: {listen} alone, on no network: {e}");
                alone
            }
            Err(e) => {
                log::warn!(
                    "remote terminal: {listen} alone, on no network: the address lookup failed: {e}"
                );
                alone
            }
        }
    }

    /// Starts the declared server over the stored key and phones. A host
    /// backed by settings.db starts it listening nowhere: [`Self::relisten_locked`]
    /// opens each network once something uses it.
    async fn start_locked(&self, slot: &mut Slot) -> Result<(), HostError> {
        let link = if slot.unrotated {
            remote::LinkStore::replace(&slot.cascade)
                .map_err(|e| HostError::Unrotated(Box::new(e)))?
        } else {
            remote::LinkStore::load_or_create(&slot.cascade)
                .map_err(|e| HostError::Link(Box::new(e)))?
        };
        slot.unrotated = false;
        slot.server = if self.settings.is_some() {
            remote::start_unbound_if_declared(&slot.cascade, link, &self.app).await
        } else {
            remote::start_if_declared(&slot.cascade, link, &self.app).await
        }
        .map_err(|e| HostError::Remote(Box::new(e)))?;
        slot.listened |= slot.server.is_some();
        Ok(())
    }

    /// Listens exactly where something uses the link now: each network a
    /// paired device chose, and the next pairing's while a window shows its
    /// code. Nothing else is bound, the declared address included. Looks the
    /// networks up again first: one that changed (Wi-Fi rejoined, Tailscale
    /// started) serves the new set, and phones on the old one dial again.
    ///
    /// # Errors
    /// The declared address could not be listened on while something needs
    /// it, or it is on no network a device may use, needed or not.
    async fn relisten_locked(&self, slot: &mut Slot) -> Result<(), HostError> {
        let (Some(declared), Some(listen)) = (&self.settings, slot.listen) else {
            self.address_loss(slot, None);
            return Ok(());
        };
        if slot.server.is_none() {
            self.address_loss(slot, None);
            return Ok(());
        }
        let (fresh, missing) = self.candidates(listen).await;
        if fresh != slot.candidates {
            self.address_loss(slot, None);
            log::info!("remote terminal: this computer's networks changed; serving the new set");
            let Some(Applied::Row(Some(link))) = &slot.applied else {
                return Ok(());
            };
            let mut cascade =
                phone_link::cascade(link, &declared.data_root).map_err(HostError::Declaration)?;
            phone_link::with_also_bind(&mut cascade, &further(listen, &fresh));
            if let Some(running) = slot.server.take() {
                running.stop_to_restart();
            }
            slot.cascade = cascade;
            slot.candidates = fresh;
            self.start_locked(slot).await?;
        }
        let Some(server) = slot.server.as_ref() else {
            return Ok(());
        };
        let enrolled = server.enrolled_device_ids();
        let pairing = self.offering_now();
        let routes = match self.routes().await {
            Ok(routes) => Some(routes),
            Err(e) => {
                // No device's choice is assumed: nothing on a network is opened.
                log::error!("remote terminal: listening on no network: {e}");
                None
            }
        };
        let wanted = routes.as_ref().map_or_else(Vec::new, |r| {
            r.wanted(enrolled.iter().map(String::as_str), pairing)
        });
        if let Some(book) = self.app.try_state::<phone_link::RouteBook>() {
            book.set(
                slot.candidates
                    .iter()
                    .filter_map(|(addr, route)| Some((*addr, (*route)?)))
                    .collect(),
                routes,
            );
        }
        let in_use = pairing || !enrolled.is_empty();
        let listen_on = phone_link::listen_set(&slot.candidates, &wanted, in_use);
        let mut fault = None;
        for failed in server.listen_only(&listen_on).await {
            match &failed {
                remote::RemoteError::Bind { addr, .. } if *addr == listen => {
                    fault = Some(failed);
                }
                other => log::warn!("remote terminal: {other}; left out"),
            }
        }
        // The declared address is on no network a device may use and is not loopback: nothing
        // can ever reach it, so it is named now, with the act that fixes it, whether or not
        // anything uses the link yet. Left silent, the code's read would blame the networks.
        let unrouted = !listen.ip().is_loopback()
            && !slot
                .candidates
                .iter()
                .any(|(addr, route)| *addr == listen && route.is_some());
        let loss = missing.then(|| {
            let bound = server.bound();
            AddressLoss {
                address: listen,
                tailscale: slot.candidates.iter().any(|(addr, route)| {
                    *route == Some(hylla_settings::Route::Tailscale) && bound.contains(addr)
                }),
            }
        });
        self.address_loss(slot, loss);
        slot.bind_fault = None;
        let fault = match fault {
            Some(failed) => HostError::Remote(Box::new(failed)),
            None if unrouted => HostError::Unlistened(format!(
                "Can't listen on {listen}. It isn't this computer's home network or Tailscale address now. Choose Change address."
            )),
            None => return Ok(()),
        };
        slot.bind_fault = Some(fault.to_string());
        Err(fault)
    }

    /// How often to look whether this computer's networks changed: the declared
    /// network check, while a server runs on a declared address. `None` with
    /// nothing to look for, and when the row is missing or unreadable, which is
    /// logged: a gained or lost network is then seen at the next expiry recheck.
    async fn network_check(&self) -> Option<std::time::Duration> {
        {
            let slot = self.server.lock().await;
            if slot.server.is_none() || slot.listen.is_none() {
                return None;
            }
        }
        match self.network_check_read().await? {
            Ok(Some(every)) => Some(every),
            Ok(None) => {
                log::error!(
                    "remote terminal: settings `{}` is missing, so a network gained or lost is seen only at the next expiry recheck",
                    hylla_settings::PHONE_LINK_NETWORK_CHECK_KEY
                );
                None
            }
            Err(e) => {
                log::error!(
                    "remote terminal: a network gained or lost is seen only at the next expiry recheck: {e}"
                );
                None
            }
        }
    }

    /// The network check row as it reads now, unlogged, so the watcher can
    /// compare it on every row re-read: a value set outside this app (MCP)
    /// is then served as soon as an in-app save is. `None` with no settings.db.
    async fn network_check_read(&self) -> Option<Result<Option<std::time::Duration>, String>> {
        let declared = self.settings.as_ref()?;
        Some(
            declared
                .db
                .network_check()
                .await
                .map(|check| check.map(|c| c.every()))
                .map_err(|e| e.to_string()),
        )
    }

    /// The routes row. A missing row is a fault, never the shipped routes: the
    /// row is what the user edits.
    async fn routes(&self) -> Result<hylla_settings::PhoneLinkRoutes, String> {
        self.declared_db()
            .map_err(|e| e.errors.join("\n"))?
            .db
            .phone_link_routes()
            .await
            .map_err(|e| format!("The network choices for pairing can't be read.\n{e}"))?
            .ok_or_else(|| {
                format!(
                    "The network choices for pairing are missing.\nsettings `{}`",
                    hylla_settings::PHONE_LINK_ROUTES_KEY
                )
            })
    }

    /// Every enrolled device gets its own routes, the next pairing's at the
    /// moment it is first seen enrolled, and an unpaired one's row goes. Runs on
    /// every reconcile, as the push-token sweep does: an Allow, a revoke and an
    /// expiry each reconcile at once.
    async fn sync_device_routes(&self, server: &remote::RemoteServer) {
        let Some(declared) = &self.settings else {
            return;
        };
        let mut routes = match declared.db.phone_link_routes().await {
            Ok(Some(routes)) => routes,
            Ok(None) => return,
            Err(e) => {
                log::error!("remote terminal: the paired devices' networks could not be read: {e}");
                return;
            }
        };
        let enrolled = server.enrolled_device_ids();
        let before = routes.clone();
        routes.devices.retain(|id, _| enrolled.contains(id));
        for id in enrolled {
            routes
                .devices
                .entry(id)
                .or_insert_with(|| before.next.clone());
        }
        if routes != before {
            if let Err(e) = declared.db.phone_link_routes_set(&routes).await {
                log::error!("remote terminal: the paired devices' networks were not saved: {e}");
                return;
            }
        }
        if let Some(book) = self.app.try_state::<phone_link::RouteBook>() {
            book.set_routes(Some(routes));
        }
    }

    /// The devices unpaired here, kept in settings.db so a device offline when
    /// it was unpaired is told so after a relaunch. Read in once, then written
    /// from the app's book whenever it differs: a pairing, a revoke, an expiry
    /// and a new desktop key each change it. A record that cannot be read is
    /// left as it is and read again next time, so nothing on disk is lost.
    async fn sync_removed(&self, server: &remote::RemoteServer) {
        let Some(declared) = &self.settings else {
            return;
        };
        let Some(book) = self
            .app
            .try_state::<std::sync::Arc<remote::RemovedBook>>()
            .map(|b| b.inner().clone())
        else {
            return;
        };
        let stored = match declared.db.removed_devices().await {
            Ok(row) => row.unwrap_or_default(),
            Err(e) => {
                log::error!(
                    "remote terminal: the unpaired devices could not be read, so one dialling after a relaunch may not be told it was removed: {e}"
                );
                self.note_removed_fault(Some(format!(
                    "{REMOVED_UNREAD}\nsettings `{}`: {e}",
                    hylla_settings::PHONE_LINK_REMOVED_KEY
                )));
                return;
            }
        };
        if !book.loaded() {
            book.load(&stored.removed, &server.enrolled_keys());
        }
        let now = hylla_settings::RemovedDevices {
            removed: book.record(),
        };
        if now != stored {
            if let Err(e) = declared.db.removed_devices_set(&now).await {
                log::error!("remote terminal: the unpaired devices were not saved: {e}");
                self.note_removed_fault(Some(format!(
                    "{REMOVED_UNSAVED}\nsettings `{}`: {e}",
                    hylla_settings::PHONE_LINK_REMOVED_KEY
                )));
                return;
            }
        }
        self.note_removed_fault(None);
    }

    fn note_removed_fault(&self, fault: Option<String>) {
        *self
            .removed_fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = fault;
    }

    fn removed_fault(&self) -> Option<String> {
        self.removed_fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// A state error leaves the server off with its fault shown, so key
    /// rotation stays reachable to repair it. With settings.db behind it
    /// nothing here refuses the launch: a bad or unreadable row leaves the
    /// link off with its fault shown, and the rest of the app runs.
    async fn start(&self) -> Result<(), HostError> {
        if self.settings.is_some() {
            let loaded = self.load().await;
            self.note_fault(loaded.err().map(|e| e.to_string()));
            return Ok(());
        }
        match self.reconcile().await {
            Ok(_) => Ok(()),
            Err(e) if e.is_state() => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Brings the server in line with the link store under one lock: starts
    /// it over the stored key when it is off, finishes a rotation that had not
    /// landed, and drops expired phones and offers, ending their sessions.
    async fn reconcile(&self) -> Result<Option<Serving>, HostError> {
        let mut slot = self.server.lock().await;
        let outcome = self.reconcile_locked(&mut slot).await;
        self.record(&outcome);
        outcome
    }

    async fn reconcile_locked(&self, slot: &mut Slot) -> Result<Option<Serving>, HostError> {
        if let Some(refused) = &slot.refused {
            return Err(HostError::Unserved(refused.clone()));
        }
        let bind = slot
            .cascade
            .resolve_optional::<String>(remote::BIND_KEY)
            .map_err(|e| HostError::Config(Box::new(e)))?;
        if bind.is_none() {
            self.address_loss(slot, None);
            slot.server = None;
            return Ok(None);
        }
        if slot.server.is_none() {
            self.address_loss(slot, None);
            self.start_locked(slot).await?;
        }
        let Some(server) = slot.server.as_ref() else {
            return Ok(None);
        };
        let next_expiry = server
            .prune_expired(std::time::SystemTime::now())
            .map_err(|e| HostError::Link(Box::new(e)))?;
        self.forget_unpaired_push_tokens(server).await;
        self.sync_device_routes(server).await;
        self.sync_removed(server).await;
        // An Allow, a revoke and an expiry each change which networks are in use.
        self.relisten_locked(slot).await?;
        Ok(Some(Serving { next_expiry }))
    }

    /// Forgets the Apple push token of every phone no longer enrolled, so an
    /// unpaired phone is pushed nothing more. Runs on every reconcile: a
    /// revoke, a rotation and each expiry prune reconcile at once; a phone
    /// revoked for failed authentication is caught at the next one. Not a
    /// refusal: a token left behind is retried then, and the failure logged.
    async fn forget_unpaired_push_tokens(&self, server: &remote::RemoteServer) {
        let Some(declared) = &self.settings else {
            return;
        };
        let devices = match declared.db.apns_devices().await {
            Ok(devices) => devices,
            Err(e) => {
                log::error!("remote terminal: the phones' push tokens could not be read: {e}");
                return;
            }
        };
        let paired = server.enrolled_device_ids();
        for device in devices.iter().filter(|d| !paired.contains(&d.device_id)) {
            if let Err(e) = declared.db.apns_device_remove(&device.device_id).await {
                log::error!(
                    "remote terminal: the push token of unpaired phone {} was not forgotten: {e}",
                    device.device_id
                );
            }
        }
    }

    fn record<T>(&self, outcome: &Result<T, HostError>) {
        if let Err(e) = outcome {
            log::error!("remote terminal: {e}");
        }
    }

    /// The open offer's v2 link, minting one when none is open: showing the
    /// panel is what hands a phone its one-time secret.
    async fn view(&self) -> Result<PairingView, String> {
        let mut slot = self.server.lock().await;
        let outcome = self.reconcile_locked(&mut slot).await;
        self.record(&outcome);
        if outcome.map_err(|e| e.to_string())?.is_none() {
            return Ok(PairingView::Off);
        }
        // A code nobody can dial is worse than none.
        if !slot.listening() {
            return Err(self.fault().unwrap_or_else(|| STOPPED_FIX.to_owned()));
        }
        let server = slot
            .server
            .as_ref()
            .ok_or("Pairing is on but not running")?;
        let now = std::time::SystemTime::now();
        // The networks the next pairing offers, preferred first; showing the
        // code is what opens them. Loopback is offered as declared: no network
        // reaches it.
        let read = self.routes().await;
        let loopback = slot.listen.is_some_and(|l| l.ip().is_loopback());
        if let (Err(why), false, true) = (&read, loopback, self.settings.is_some()) {
            return Err(why.clone());
        }
        let routes = read.ok();
        let listed = match &routes {
            Some(routes) => phone_link::listing(
                &slot
                    .candidates
                    .iter()
                    .filter_map(|(addr, route)| Some((*addr, (*route)?)))
                    .collect::<Vec<_>>(),
                &routes.next,
            ),
            None => Vec::new(),
        };
        let pairing = if !listed.is_empty() {
            server.pairing_listing(&listed, now)
        } else if loopback || self.settings.is_none() {
            server.pairing(now)
        } else {
            Err(remote::PairingError::NoAddress)
        }
        .map_err(|e| HostError::Pairing(Box::new(e)));
        self.record(&pairing);
        let pairing = pairing.map_err(|e| e.to_string())?;
        Ok(PairingView::On {
            link: pairing.link(),
            qr_svg: pairing.qr_svg().to_owned(),
            camera: pairing.camera_qr(),
            expires_at_unix: unix_secs(pairing.expires_at())?,
            fingerprint: pairing.fingerprint().to_owned(),
            devices: pairing
                .devices()
                .iter()
                .map(|d| DeviceView::of(d, routes.as_ref()))
                .collect::<Result<_, _>>()?,
            auto_revoked: pairing
                .auto_revoked()
                .iter()
                .map(AutoRevokedView::of)
                .collect(),
            requests: remote::pair_requests(),
            removed_problem: self.removed_fault(),
        })
    }

    /// Holds every phone off, or lets them back. Pairing stands either way, so
    /// this is the desktop's "not now", never an unpairing. A server that is
    /// off has nothing to hold, and says so.
    async fn set_paused(&self, paused: bool) -> Result<bool, String> {
        let slot = self.server.lock().await;
        let server = slot
            .server
            .as_ref()
            .ok_or("Pairing is off, so there are no phones to hold off")?;
        server.set_paused(paused);
        Ok(server.paused())
    }

    async fn paused(&self) -> bool {
        self.server
            .lock()
            .await
            .server
            .as_ref()
            .is_some_and(remote::RemoteServer::paused)
    }

    /// The running server's record of each held phone's wait, so a test waits on the
    /// hold itself.
    #[cfg(test)]
    async fn park_seen(&self) -> remote::testing::ParkBook {
        self.server
            .lock()
            .await
            .server
            .as_ref()
            .map(remote::RemoteServer::park_seen)
            .expect("the server is running")
    }

    /// Unenrolls one phone and ends only its sessions; the desktop key, the
    /// open offer and every other phone stay.
    async fn revoke_device(&self, id: &str) -> Result<PairingView, String> {
        {
            let slot = self.server.lock().await;
            let server = slot
                .server
                .as_ref()
                .ok_or_else(|| format!("Pairing is off, so device {id} cannot be revoked"))?;
            let outcome = server.revoke(id).map_err(|e| HostError::Link(Box::new(e)));
            self.record(&outcome);
            outcome.map_err(|e| e.to_string())?;
        }
        self.view().await
    }

    /// A new desktop key: every phone paired so far, the link shown before and
    /// every open session end. A rotation that does not land stops the server
    /// and is retried before it serves again, so the old key never is.
    async fn rotate(&self) -> Result<PairingView, String> {
        {
            let mut slot = self.server.lock().await;
            let rotated = match slot.server.as_ref() {
                Some(server) => server.rotate(),
                None => {
                    slot.unrotated = true;
                    Ok(())
                }
            };
            let outcome = match rotated {
                Ok(()) => self.reconcile_locked(&mut slot).await.map(drop),
                Err(e) => {
                    slot.unrotated = true;
                    Err(HostError::Unrotated(Box::new(e)))
                }
            };
            if outcome.is_err() {
                self.address_loss(&mut slot, None);
                slot.server = None;
            }
            self.record(&outcome);
            outcome.map_err(|e| e.to_string())?;
        }
        self.view().await
    }
}

/// Prunes at each expiry and retries after any failure, handing every change
/// of fault to `report`; with a bind declared it never returns, so a fault can
/// never silently end expiry enforcement.
///
/// With settings.db behind it, it also re-reads the phone-link row every
/// `settings_recheck_ms`, so an edit made elsewhere is served without a
/// relaunch, and it never returns: turning the link on later needs no restart
/// of the watcher either.
async fn watch_expiry<R: tauri::Runtime>(
    host: &RemoteHost<R>,
    mut report: impl FnMut(Option<String>),
) {
    // What every window was last told: the fault, and which row with what
    // listener. A change to either is announced, since a save from another
    // window or MCP can flip the switch with no fault at all.
    // Starts fault-free: a fault present at launch is announced once more.
    let mut shown: (Option<String>, u64, bool) = {
        let slot = host.server.lock().await;
        (None, slot.applied_count, slot.listening())
    };
    loop {
        // Registered before the read, so an apply landing between the read
        // and the wait still wakes this loop.
        let changed = host.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        // Taken before the pass looks the networks up, so a change landing during
        // the pass still differs from it and is served by the next one.
        let mark = host.networks.mark().await;
        let loaded = host.load().await;
        let outcome = match loaded {
            Ok(()) => host.reconcile().await,
            Err(e) => Err(e),
        };
        let fault = outcome.as_ref().err().map(ToString::to_string);
        host.note_fault(fault.clone());
        let (recheck, poll, settings_poll, now) = {
            let slot = host.server.lock().await;
            (
                slot.recheck,
                slot.poll,
                slot.settings_poll,
                (fault.clone(), slot.applied_count, slot.listening()),
            )
        };
        if now != shown {
            report(fault.clone());
            shown = now;
        }
        let every = recheck.or(poll);
        if every.is_none() && host.settings.is_none() {
            return;
        }
        // tokio parks a deadline past its clock at its far future, so a long
        // declared lifetime cannot overflow the timer.
        let wait = every.map(|every| match outcome {
            Ok(Some(Serving {
                next_expiry: Some(at),
            })) => at
                .duration_since(std::time::SystemTime::now())
                .unwrap_or_default()
                .min(every),
            Ok(_) | Err(_) => every,
        });
        let due = sleep_or_never(wait);
        tokio::pin!(due);
        let mut settings_tick = every_tick(settings_poll);
        // Read before the clock is set from it, so a value written between the
        // two still differs at the next look.
        let checked = host.network_check_read().await;
        let mut network_tick = every_tick(host.network_check().await);
        // A device this desktop unpaired by itself is written down at once, so a
        // relaunch right after still tells it.
        let unpaired = removed_changed(&host.app);
        tokio::pin!(unpaired);
        // The row and the networks are each looked at on their own, shorter
        // clock and the full pass runs only when one changed, so a standing
        // fault is not re-logged each tick.
        loop {
            tokio::select! {
                () = &mut due => break,
                () = &mut changed => break,
                () = &mut unpaired => break,
                () = tick(&mut settings_tick) => {
                    // A listener that died says nothing on its own.
                    let lost = host.server.lock().await.listening() != shown.2;
                    // A network check set outside the app (MCP) wakes nothing, so it
                    // is looked at with the row.
                    if lost
                        || host.row_changed().await
                        || host.network_check_read().await != checked
                    {
                        break;
                    }
                }
                () = tick(&mut network_tick) => {
                    if host.networks.mark().await != mark {
                        log::info!("remote terminal: a network was gained or lost; looking again");
                        break;
                    }
                }
            }
        }
    }
}

/// Resolves when the app's book of unpaired devices changes; never in an app
/// that keeps none.
async fn removed_changed<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    match app.try_state::<std::sync::Arc<remote::RemovedBook>>() {
        Some(book) => book.inner().clone().changed().await,
        None => std::future::pending().await,
    }
}

async fn sleep_or_never(wait: Option<std::time::Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

#[derive(Debug, serde::Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum PairingView {
    On {
        link: String,
        expires_at_unix: u64,
        /// `link` as a QR code, SVG markup.
        qr_svg: String,
        camera: remote::CameraQr,
        /// The desktop key's fingerprint, as a paired phone shows it.
        fingerprint: String,
        devices: Vec<DeviceView>,
        /// Phones this desktop unpaired by itself. Empty is the ordinary case.
        auto_revoked: Vec<AutoRevokedView>,
        /// Phones that scanned the code and wait for Allow or Deny.
        requests: Vec<remote::PairRequest>,
        /// Why the record of removed devices failed, headline first; absent
        /// while it reads and saves.
        removed_problem: Option<String>,
    },
    /// The link is off in settings: a state, not a fault.
    Off,
}

/// One enrolled phone; both instants are unix seconds.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceView {
    has_resumed: Option<bool>,
    id: String,
    label: String,
    enrolled_at: u64,
    expires_at: u64,
    fingerprint: String,
    /// Why this phone's last attempt did not land; absent once it connects.
    last_fault: Option<FaultView>,
    /// The networks this phone reaches the desktop on, preferred first; empty
    /// while the routes row cannot be read.
    routes: Vec<hylla_settings::Route>,
}

/// The kind travels as a name, never as prose: the wording a user reads is the
/// panel's, where it can be written for the screen it appears on.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FaultView {
    kind: &'static str,
    at_unix: u64,
}

impl FaultView {
    fn of(fault: remote::DeviceFault) -> Result<Self, String> {
        Ok(Self {
            kind: fault.kind.name(),
            at_unix: unix_secs(fault.at)?,
        })
    }
}

/// One phone the desktop unpaired on its own, so the panel can say so rather
/// than let a row vanish.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AutoRevokedView {
    label: String,
    fingerprint: String,
    failures: usize,
}

impl AutoRevokedView {
    fn of(revoked: &remote::AutoRevoked) -> Self {
        Self {
            label: revoked.label.clone(),
            fingerprint: revoked.fingerprint.clone(),
            failures: revoked.failures,
        }
    }
}

impl DeviceView {
    fn of(
        device: &remote::PairedDevice,
        routes: Option<&hylla_settings::PhoneLinkRoutes>,
    ) -> Result<Self, String> {
        Ok(Self {
            id: device.id.clone(),
            label: device.label.clone(),
            has_resumed: device.has_resumed,
            enrolled_at: unix_secs(device.enrolled_at)?,
            expires_at: unix_secs(device.expires_at)?,
            fingerprint: device.fingerprint.clone(),
            last_fault: device.last_fault.map(FaultView::of).transpose()?,
            routes: routes
                .map(|r| r.of(&device.id).to_vec())
                .unwrap_or_default(),
        })
    }
}

fn unix_secs(at: std::time::SystemTime) -> Result<u64, String> {
    at.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn remote_pairing_show(host: State<'_, RemoteHost>) -> Result<PairingView, String> {
    host.view().await
}

#[tauri::command]
async fn remote_device_revoke(
    host: State<'_, RemoteHost>,
    id: String,
) -> Result<PairingView, String> {
    host.revoke_device(&id).await
}

#[tauri::command]
async fn remote_link_rotate(host: State<'_, RemoteHost>) -> Result<PairingView, String> {
    host.rotate().await
}

/// The owner's Allow or Deny for a phone that scanned the code. Never on the
/// phone's allowlist: a phone may not let another phone in.
#[tauri::command]
async fn remote_pairing_decide(
    host: State<'_, RemoteHost>,
    id: String,
    allow: bool,
) -> Result<PairingView, String> {
    use remote::PairDecided;
    match remote::decide_pair_request(&id, allow)
        .await
        .map_err(|e| e.to_string())?
    {
        PairDecided::Paired | PairDecided::Denied => host.view().await,
        PairDecided::NotPaired => Err("That code no longer works. Scan the new one.".to_owned()),
        PairDecided::PhoneLeft => {
            Err("Your phone left before it was allowed. Scan the code again.".to_owned())
        }
        PairDecided::DeniedCodeStillWorks => Err(
            "Denied, but the code could not be replaced and still works. Turn Pairing off and on."
                .to_owned(),
        ),
    }
}

/// Phones waiting for Allow or Deny, for the main window's cue. Reads only:
/// no code is minted, unlike `remote_pairing_show`.
#[tauri::command]
fn remote_pair_requests() -> Vec<remote::PairRequest> {
    remote::pair_requests()
}

/// The calling window's pairing panel mounted or unmounted: while it is on screen, a scan is
/// answered there and the main window stays quiet.
/// A panel that goes shows no code either, so its networks close with it.
#[tauri::command]
async fn remote_pairing_panel(
    window: tauri::WebviewWindow,
    panels: State<'_, pair_approval::PairingPanels>,
    host: State<'_, RemoteHost>,
    shown: bool,
) -> Result<(), String> {
    panels.set(window.label(), shown);
    if shown {
        return Ok(());
    }
    host.set_offering(window.label(), false).await
}

/// The page in window `label` is gone: whatever pairing panel or code it
/// showed is not on screen any more.
fn forget_pairing_page<R: tauri::Runtime>(app: &tauri::AppHandle<R>, label: &str) {
    if let Some(panels) = app.try_state::<pair_approval::PairingPanels>() {
        panels.set(label, false);
    }
    // Marked at once, before the next page can say it shows a code; only the
    // listening that follows is left to a task.
    let Some(host) = app.try_state::<RemoteHost<R>>() else {
        return;
    };
    if !host.mark_offering(label, false) {
        return;
    }
    let (app, label) = (app.clone(), label.to_owned());
    tauri::async_runtime::spawn(async move {
        if let Some(host) = app.try_state::<RemoteHost<R>>() {
            if let Err(e) = host.relisten().await {
                log::error!("remote terminal: closing {label}'s pairing code: {e}");
            }
        }
    });
}

/// The calling window shows the pairing code now, or stopped. While any window
/// does, a pairing is in progress: the networks the next pairing offers are
/// listened on, and only then.
#[tauri::command]
async fn remote_pairing_offering<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    host: State<'_, RemoteHost<R>>,
    shown: bool,
) -> Result<bool, String> {
    let changed = host.mark_offering(window.label(), shown);
    let was_shown = if shown { !changed } else { changed };
    if changed || shown {
        if let Err(error) = host.relisten().await {
            host.mark_offering(window.label(), was_shown);
            return Err(match host.relisten().await {
                Ok(()) => format!("{error}; prior pairing-offering state restored"),
                Err(restore) => format!(
                    "{error}; prior pairing-offering mark restored, but restoring listeners failed: {restore}"
                ),
            });
        }
    }
    Ok(was_shown)
}

/// Whether a window on screen answers a scan in its place, for the main window's dialog.
#[tauri::command]
fn remote_pair_answered_in(
    app: tauri::AppHandle,
    panels: State<'_, pair_approval::PairingPanels>,
) -> pair_approval::AnsweredIn {
    // A state that cannot be read counts as off screen: the main window then asks, so the owner
    // is never left with no prompt at all.
    panels.answered_in(|label| {
        app.get_webview_window(label).map(|w| pair_approval::Seen {
            visible: w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(true),
            focused: w.is_focused().unwrap_or(false),
        })
    })
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
struct AddressLoss {
    address: std::net::SocketAddr,
    tailscale: bool,
}

/// The phone link as settings.db holds it, and the choices the panel offers.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PhoneLinkSettingsView {
    /// `None` when no row exists, or it cannot be read: the link is off until
    /// one is saved.
    settings: Option<hylla_settings::PhoneLink>,
    /// Why the stored row cannot be read. The panel then starts from
    /// `shipped`, so a save replaces the bad row rather than the panel being
    /// locked out by it.
    unreadable: Option<String>,
    /// A listener is up now. `settings.enabled` says only what was asked for;
    /// the switch shows this, so it never reads on while nothing listens.
    listening: bool,
    /// A listener came up for this row and is gone: it stopped, rather than
    /// never started.
    stopped: bool,
    address_loss: Option<AddressLoss>,
    /// Why a link that is on is not listening, in words for the switch's line.
    problem: Option<String>,
    /// What the shipped row holds, for a panel with no row to start from.
    shipped: hylla_settings::PhoneLink,
    /// Every command the desktop app itself uses: one choice, never applied
    /// unless picked.
    full_app_commands: Vec<String>,
    /// The shipped commands the saved list leaves out. Empty while the phone
    /// may start nothing, which is the shipped choice, and for the whole app.
    missing_shipped: Vec<String>,
    /// The port an address choice carries when none is typed yet.
    suggested_port: u16,
    /// What a paired phone may do whatever `commands` holds.
    always_allowed: Vec<&'static str>,
}

/// Under the switch when a listener that was up is gone with no fault named.
const STOPPED_FIX: &str = "Turn Pairing off and on again to restart it.";
/// Under the switch while a link that is on has not come up yet.
const NOT_YET: &str = "Pairing is on but not listening yet.";

/// Why a save was refused: one line per problem, nothing written.
#[derive(Debug, serde::Serialize)]
struct SaveRefused {
    errors: Vec<String>,
}

impl SaveRefused {
    fn one(message: impl std::fmt::Display) -> Self {
        Self {
            errors: vec![message.to_string()],
        }
    }
}

impl<R: tauri::Runtime> RemoteHost<R> {
    fn declared_db(&self) -> Result<&Declared, SaveRefused> {
        self.settings
            .as_ref()
            .ok_or_else(|| SaveRefused::one("Pairing settings are not backed by settings.db"))
    }

    /// The declared address order. A missing row is a fault, never the
    /// shipped order: the row is what the user edits.
    async fn address_order(&self) -> Result<hylla_settings::AddressOrder, String> {
        self.declared_db()
            .map_err(|e| e.errors.join("\n"))?
            .db
            .address_order()
            .await
            .map_err(|e| format!("The address order setting can't be read.\n{e}"))?
            .ok_or_else(|| {
                format!(
                    "The address order setting is missing.\nsettings `{}`",
                    hylla_settings::PHONE_LINK_ADDRESS_ORDER_KEY
                )
            })
    }

    async fn settings_view(&self) -> Result<PhoneLinkSettingsView, SaveRefused> {
        let declared = self.declared_db()?;
        let (settings, unreadable) = match declared.db.phone_link().await {
            Ok(settings) => (settings, None),
            Err(e @ hylla_settings::SettingsError::CorruptRow(_)) => {
                (None, Some(HostError::Settings(Box::new(e)).to_string()))
            }
            Err(e) => return Err(SaveRefused::one(e)),
        };
        let (listening, listened, bind_fault, address_loss) = {
            let slot = self.server.lock().await;
            (
                slot.listening(),
                slot.listened,
                slot.bind_fault.clone(),
                slot.address_loss.as_ref().map(|loss| AddressLoss {
                    address: loss.address,
                    tailscale: slot.server.as_ref().is_some_and(|server| {
                        server.bound().iter().any(|addr| {
                            slot.candidates
                                .contains(&(*addr, Some(hylla_settings::Route::Tailscale)))
                        })
                    }),
                }),
            )
        };
        let asked = settings.as_ref().is_some_and(|s| s.enabled);
        let stopped = asked && listened && !listening && bind_fault.is_none();
        let problem = (asked && !listening).then(|| {
            bind_fault
                .or_else(|| self.fault())
                .unwrap_or_else(|| if stopped { STOPPED_FIX } else { NOT_YET }.to_owned())
        });
        let missing_shipped = match &settings {
            Some(s) => hylla_settings::full_app_missing(&s.commands).map_err(SaveRefused::one)?,
            None => Vec::new(),
        };
        Ok(PhoneLinkSettingsView {
            settings,
            missing_shipped,
            address_loss,
            unreadable,
            listening,
            stopped,
            problem,
            shipped: hylla_settings::shipped_phone_link().map_err(SaveRefused::one)?,
            full_app_commands: hylla_settings::shipped_full_app_commands()
                .map_err(SaveRefused::one)?,
            suggested_port: hylla_settings::shipped_suggested_port().map_err(SaveRefused::one)?,
            always_allowed: phone_link::VIEW_AND_TYPE.to_vec(),
        })
    }

    /// Writes the row, then serves it at once. A refused row writes nothing;
    /// a saved row the link cannot serve stays saved, and the answer carries
    /// `listening: false` with the reason.
    async fn save_settings(
        &self,
        link: hylla_settings::PhoneLink,
    ) -> Result<PhoneLinkSettingsView, SaveRefused> {
        let declared = self.declared_db()?;
        declared
            .db
            .phone_link_set(&link)
            .await
            .map_err(|e| match e {
                hylla_settings::PhoneLinkError::Invalid(refused) => SaveRefused {
                    errors: refused.iter().map(ToString::to_string).collect(),
                },
                other @ hylla_settings::PhoneLinkError::Settings(_) => SaveRefused::one(other),
            })?;
        let served = self.apply(Some(&link)).await;
        self.note_fault(served.err().map(|e| e.to_string()));
        self.settings_view().await
    }
}

#[tauri::command]
async fn remote_link_settings_show<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
) -> Result<PhoneLinkSettingsView, SaveRefused> {
    host.settings_view().await
}

#[tauri::command]
async fn remote_link_settings_save<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
    settings: hylla_settings::PhoneLink,
) -> Result<PhoneLinkSettingsView, SaveRefused> {
    host.save_settings(settings).await
}

/// Addresses the Pairing panel offers as one-click choices, in the order
/// settings.db declares. Blocking only for a routing-table lookup, so it stays
/// off the async runtime's worker.
#[tauri::command]
async fn remote_link_addresses(
    host: State<'_, RemoteHost>,
) -> Result<Vec<phone_link::AddressChoice>, String> {
    let order = host.address_order().await?;
    tauri::async_runtime::spawn_blocking(move || phone_link::address_choices(&order))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("The Tailscale lookup settings are broken: {e}"))
}

/// The networks pairing offers and each paired device uses, and which of them
/// this computer is on now.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RoutesView {
    routes: hylla_settings::PhoneLinkRoutes,
    shipped: hylla_settings::PhoneLinkRoutes,
    /// Routes this computer holds an address on right now, so a choice with
    /// nothing behind it can say so.
    on_this_computer: Vec<hylla_settings::Route>,
}

impl<R: tauri::Runtime> RemoteHost<R> {
    async fn routes_view(&self) -> Result<RoutesView, SaveRefused> {
        let routes = self.routes().await.map_err(SaveRefused::one)?;
        let order = self.address_order().await.map_err(SaveRefused::one)?;
        let choices =
            tauri::async_runtime::spawn_blocking(move || phone_link::address_choices(&order))
                .await
                .map_err(SaveRefused::one)?
                .map_err(SaveRefused::one)?;
        let mut on_this_computer = Vec::new();
        for route in choices.iter().filter_map(|c| phone_link::route_of(c.kind)) {
            if !on_this_computer.contains(&route) {
                on_this_computer.push(route);
            }
        }
        Ok(RoutesView {
            routes,
            shipped: hylla_settings::shipped_phone_link_routes().map_err(SaveRefused::one)?,
            on_this_computer,
        })
    }

    /// Writes the row, then listens on the new set at once: a network nobody
    /// uses any more stops listening and a new one starts, with no restart.
    /// A phone whose link runs on a network it no longer uses is told to dial
    /// again, and lands on one it does.
    async fn save_routes(
        &self,
        routes: hylla_settings::PhoneLinkRoutes,
    ) -> Result<RoutesView, SaveRefused> {
        let declared = self.declared_db()?;
        declared
            .db
            .phone_link_routes_set(&routes)
            .await
            .map_err(|e| match e {
                hylla_settings::RoutesError::Invalid(refused) => SaveRefused {
                    errors: refused.iter().map(ToString::to_string).collect(),
                },
                other @ hylla_settings::RoutesError::Settings(_) => SaveRefused::one(other),
            })?;
        let outcome = {
            let mut slot = self.server.lock().await;
            let outcome = self.reconcile_locked(&mut slot).await;
            if let Some(server) = slot.server.as_ref() {
                server.routes_changed();
            }
            outcome
        };
        self.record(&outcome);
        self.changed.notify_waiters();
        self.routes_view().await
    }
}

#[tauri::command]
async fn remote_link_routes_show<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
) -> Result<RoutesView, SaveRefused> {
    host.routes_view().await
}

#[tauri::command]
async fn remote_link_routes_save<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
    routes: hylla_settings::PhoneLinkRoutes,
) -> Result<RoutesView, SaveRefused> {
    host.save_routes(routes).await
}

/// How often the desktop looks whether its networks changed, as Settings ›
/// Pairing shows it.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct NetworkCheckView {
    /// `null` when the row is missing or cannot be read; `problem` says which.
    every_ms: Option<u64>,
    /// What a fresh install holds.
    shipped_ms: u64,
    /// Why the row cannot be used. The link then sees a network gained or lost
    /// only at its next expiry recheck.
    problem: Option<String>,
}

impl<R: tauri::Runtime> RemoteHost<R> {
    async fn network_check_view(&self) -> Result<NetworkCheckView, SaveRefused> {
        let declared = self.declared_db()?;
        let key = hylla_settings::PHONE_LINK_NETWORK_CHECK_KEY;
        let (every_ms, problem) = match declared.db.network_check().await {
            Ok(Some(check)) => (Some(check.every_ms.get()), None),
            Ok(None) => (
                None,
                Some(format!(
                    "The network check is missing, so a network change is seen late.\nsettings `{key}` has no row. Save a value to add it."
                )),
            ),
            Err(e) => (
                None,
                Some(format!(
                    "The network check can't be read, so a network change is seen late.\n{e}"
                )),
            ),
        };
        Ok(NetworkCheckView {
            every_ms,
            shipped_ms: hylla_settings::shipped_network_check()
                .map_err(SaveRefused::one)?
                .every_ms
                .get(),
            problem,
        })
    }

    /// Writes the row; the watcher looks again at once, on the new clock.
    async fn save_network_check(&self, every_ms: u64) -> Result<NetworkCheckView, SaveRefused> {
        let declared = self.declared_db()?;
        let every_ms = std::num::NonZeroU64::new(every_ms).ok_or_else(|| SaveRefused {
            errors: vec!["Check every: 0 ms would never look. Use 1 or more.".to_owned()],
        })?;
        declared
            .db
            .network_check_set(hylla_settings::NetworkCheck { every_ms })
            .await
            .map_err(SaveRefused::one)?;
        self.changed.notify_waiters();
        self.network_check_view().await
    }
}

#[tauri::command]
async fn remote_link_network_check_show<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
) -> Result<NetworkCheckView, SaveRefused> {
    host.network_check_view().await
}

#[tauri::command]
async fn remote_link_network_check_save<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
    every_ms: u64,
) -> Result<NetworkCheckView, SaveRefused> {
    host.save_network_check(every_ms).await
}

/// The main page's answer to an update that asked to quit the app. The quit
/// waits for it: "shown" lets it go on, "held" with the count of drafts the
/// page could not keep makes it wait for the person's choice, "declined"
/// calls it off.
#[tauri::command]
fn app_update_answer(
    app: tauri::AppHandle,
    answer: String,
    unsaved: Option<u32>,
) -> Result<(), String> {
    #[cfg(unix)]
    {
        use update_now::PageAnswer;
        let answer = match (answer.as_str(), unsaved) {
            ("shown", None) => PageAnswer::Shown,
            ("held", Some(n)) if n > 0 => PageAnswer::Held(n),
            ("declined", None) => PageAnswer::Declined,
            _ => {
                return Err(format!(
                    "app_update_answer: {answer:?} with unsaved {unsaved:?} is no answer; it is \
                     \"shown\", \"held\" with a count above zero, or \"declined\""
                ))
            }
        };
        let page = app
            .try_state::<std::sync::Arc<update_now::Page>>()
            .ok_or("app_update_answer: nothing is listening for an update")?;
        page.answer(answer);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        // Read only where an update socket exists.
        let _ = (app, answer, unsaved);
        Err("app_update_answer: this system has no update socket".to_owned())
    }
}

/// The page in this window saves before every quit from now on; until it
/// says so, a quit goes through at once, as no page holds anything to save.
#[tauri::command]
fn app_quit_guard_ready(window: tauri::Window) {
    quit_guard::listening(window.label());
}

/// The page has saved what it could before a quit: the app ends now.
/// `not_saved` names what it could not save; the page ends with the app, so
/// the app's log is where that stays readable.
#[tauri::command]
fn app_quit(app: tauri::AppHandle, not_saved: Option<String>) {
    if let Some(left) = not_saved {
        log::error!("quit: not saved: {left}");
    }
    quit_guard::quit_now(&app);
}

/// What the window-state store saves and restores. Not VISIBLE: the front end
/// shows the window after first paint, so the user never sees a transparent
/// window-shadow flash on Windows/Linux.
const WINDOW_STATE_FLAGS: StateFlags = StateFlags::all().difference(StateFlags::VISIBLE);

/// Why the phone link is not working right now, or `null`. The launch's own
/// fault is announced before any window listens, so a window reads it here.
#[tauri::command]
fn remote_link_fault(host: State<'_, RemoteHost>) -> Option<String> {
    host.fault()
}

/// Who is on the link right now. Enrolment says who MAY connect and never who
/// IS connected, so the indicator reads this and not the paired list.
#[tauri::command]
fn remote_connections() -> Vec<remote::LiveConnection> {
    remote::live_connections()
}

/// Who holds terminal `id` right now, read on mount so a view does not have to
/// wait for a keystroke to learn where it stands. `null` means nobody: either
/// side may type with no wait.
#[tauri::command]
fn terminal_owner(id: u32) -> Option<remote::Ownership> {
    remote::terminal_owner(id)
}

/// The desktop takes its own terminal by pointer. Refused only inside another
/// device's hold on a terminal it just opened, with the
/// `session_held:` words a phone's tap gets there, which the cover shows.
#[tauri::command]
fn terminal_take(id: u32) -> Result<(), String> {
    remote::terminal_take(id)
}

/// Holds every paired phone off, or lets them back; answers the state that
/// actually landed, never the one asked for, and tells every window what did.
#[tauri::command]
async fn remote_set_paused<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
    paused: bool,
) -> Result<bool, String> {
    let landed = host.set_paused(paused).await?;
    if let Err(e) = app.emit(REMOTE_PAUSED_EVENT, landed) {
        log::error!("remote terminal: a window was not told the link is held: {e}");
    }
    Ok(landed)
}

/// `_app` pins which runtime's host this reads: a `State` type alone leaves the
/// command's runtime unconstrained and nothing else here mentions it.
#[tauri::command]
async fn remote_paused<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
    host: State<'_, RemoteHost<R>>,
) -> Result<bool, String> {
    Ok(host.paused().await)
}

/// Beside the settings db, so the operator finds it where the rest of Hylla's
/// state lives.
const LOG_REFUSAL_FILE: &str = "log-refusal.txt";
const SETTINGS_REFUSAL_FILE: &str = "desktop-settings-refusal.txt";
const STARTUP_REFUSAL_FILE: &str = "startup-refusal.txt";
const INSTANCE_REFUSAL_FILE: &str = "instance-refusal.txt";

/// This app's claim on its data directory, held until the process exits.
static INSTANCE: std::sync::OnceLock<instance::Claim> = std::sync::OnceLock::new();

/// Only the environment can say where the data directory is: settings.db
/// lives inside it.
fn locating_cascade() -> hylla_config::Cascade {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::from_env());
    cascade
}

/// Delivers a launch refusal to stderr, to `file` beneath the data root where
/// it resolves, and to the declared dialog, then exits 1.
fn refuse_launch(rendered: &str, file: &str) -> ! {
    let (text, mode) = announce_refusal(rendered, file);
    match mode {
        refusal::DialogMode::Native => show_windowless(text),
        other => {
            refusal::present_headless(&other, &text);
            std::process::exit(1);
        }
    }
}

/// stderr and the refusal file; returns the dialog's text and mode. A malformed
/// dialog declaration is reported beside the refusal and never hides it: the
/// native dialog still shows, since only it reaches a Finder launch, except in
/// a test process, where nobody is there to dismiss it, and in a build that
/// runs unseen, whose dialog would come in front of the developer's work.
fn announce_refusal(rendered: &str, file: &str) -> (String, refusal::DialogMode) {
    let root = hylla_config::resolve_data_dirs(&locating_cascade(), None)
        .map(|dirs| dirs.root.path.into_std_path_buf())
        .map_err(|why| why.to_string());
    let delivered = root
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|root| deliver_refusal(rendered, root, file).map_err(|why| why.to_string()));
    match delivered {
        Ok(path) => eprintln!("{rendered}\nrefusal written to {}", path.display()),
        Err(why) => eprintln!("{rendered}\nno durable copy written: {why}"),
    }
    let identifier = focus::launch_identity(&app_context().config().identifier);
    refusal::presentation(
        rendered,
        &identifier,
        root.as_deref().ok(),
        &locating_cascade(),
    )
}

/// One expansion: the macro embeds the frontend assets, and a second copy would
/// double them in the binary.
fn app_context() -> tauri::Context<tauri::Wry> {
    #[cfg_attr(not(dev), allow(unused_mut))]
    let mut context = tauri::generate_context!();
    #[cfg(dev)]
    {
        let declared = locating_cascade()
            .resolve_optional::<String>(LANE_DEV_URL_KEY)
            .map_err(|why| why.to_string())
            .and_then(|r| lane_dev_url(r.map(|r| r.value).as_deref()));
        match declared {
            Ok(Some(url)) => context.config_mut().build.dev_url = Some(url),
            Ok(None) => {}
            // Not `refuse_launch`: its dialog builds this context again.
            Err(why) => {
                eprintln!("{why}");
                std::process::exit(1);
            }
        }
    }
    context
}

/// `HYLLA_LANE__DEV_URL`: where a dev build loads its front end from.
///
/// A dev build embeds no front end, so a shared binary can load each test's own
/// server without recompiling Rust. A build that embeds its front end
/// (`custom-protocol`, every shipped one) never reads it.
const LANE_DEV_URL_KEY: &str = "lane.dev_url";

/// The declared dev URL, refused unless it is plain http on loopback with a port:
/// the page gets the app's whole IPC surface.
#[cfg_attr(not(dev), allow(dead_code))]
fn lane_dev_url(raw: Option<&str>) -> Result<Option<tauri::Url>, String> {
    let Some(raw) = raw else { return Ok(None) };
    let refused = |why: &str| format!("{LANE_DEV_URL_KEY} = {raw:?} refused: {why}");
    let url = tauri::Url::parse(raw).map_err(|e| refused(&e.to_string()))?;
    if url.scheme() != "http" {
        return Err(refused("not http"));
    }
    if !matches!(url.host_str(), Some("localhost" | "127.0.0.1")) {
        return Err(refused("not loopback"));
    }
    if url.port().is_none() {
        return Err(refused("no port"));
    }
    Ok(Some(url))
}

/// A refusal before the app is built has no event loop to show a dialog on, so
/// it gets one of its own with no window: a webview would boot the frontend
/// over state that did not open.
fn show_windowless(text: String) -> ! {
    let mut context = app_context();
    context.config_mut().app.windows.clear();
    let identifier = focus::launch_identity(&context.config().identifier);
    let held = identifier.clone();
    let built = focus::at_launch(tauri::Builder::default(), &identifier)
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            focus::release_after_launch(&*app, &held, end_unreleased)?;
            let handle = app.handle().clone();
            refusal::present(
                app.handle(),
                &refusal::DialogMode::Native,
                &text,
                move || handle.exit(1),
            );
            Ok(())
        })
        .build(context);
    match built {
        Ok(mut app) => {
            focus::hold_at_launch(&mut app, &identifier);
            app.run(move |app, event| {
                if let tauri::RunEvent::Ready = event {
                    focus::observe_ready(&identifier);
                }
                if let tauri::RunEvent::Exit = event {
                    exit_refused(app);
                }
            });
        }
        Err(e) => eprintln!("the refusal dialog could not open: {e}"),
    }
    std::process::exit(1);
}

/// Set once a launch is refused inside setup: the window teardown's exit
/// request then waits for the dialog, and the process ends with status 1.
static LAUNCH_REFUSED: AtomicBool = AtomicBool::new(false);

/// Ends a held app that never became regular with status 1, through the app's
/// own exit so `RunEvent::Exit` cleanup runs, as for a refusal.
fn end_unreleased<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    LAUNCH_REFUSED.store(true, Ordering::SeqCst);
    app.exit(1);
}

/// The runtime drops `AppHandle::exit`'s code and ends with 0, and a Dock or
/// Cmd-Q quit ends the process from `applicationWillTerminate` without ever
/// returning from the loop. `RunEvent::Exit` fires on both, so the refusal's
/// status is set here, after the cleanup the runtime would have run.
fn exit_refused<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> ! {
    app.cleanup_before_exit();
    std::process::exit(1);
}

/// A refusal inside setup: the event loop exists, so the dialog shows on it and
/// the exit goes through the app's own path, running `RunEvent::Exit` cleanup
/// and every destructor `process::exit` would skip.
fn refuse_running(app: &tauri::App, rendered: &str) {
    let (text, mode) = announce_refusal(rendered, STARTUP_REFUSAL_FILE);
    LAUNCH_REFUSED.store(true, Ordering::SeqCst);
    // Config windows exist before setup; left alive, the frontend would show
    // itself over a host that never started.
    for window in app.webview_windows().into_values() {
        if let Err(e) = window.destroy() {
            eprintln!("window {} not closed: {e}", window.label());
        }
    }
    let handle = app.handle().clone();
    refusal::present(app.handle(), &mode, &text, move || handle.exit(1));
}

/// Puts a launch refusal somewhere a windowless launch can still read it.
///
/// A bundled launch has no console: on Windows `main.rs` sets
/// `windows_subsystem = "windows"` in release, and an app opened from the
/// Finder has none. So a panic would
/// leave the operator a crash report or a line nobody reads, never the
/// operator's own typo. The file outlives the dialog, which the operator may
/// dismiss unread.
///
/// Returns the file written so the caller can name it on stderr.
fn deliver_refusal(rendered: &str, data_root: &Path, file: &str) -> std::io::Result<PathBuf> {
    // A fresh install has no data root yet.
    std::fs::create_dir_all(data_root)?;
    let path = data_root.join(file);
    std::fs::write(&path, rendered)?;
    Ok(path)
}

/// Names each row the startup seed kept as the user's edit, at WARN. Called once the log plugin
/// is up, since the seed runs before it.
fn log_kept_edits(rows: &[String]) {
    for row in rows {
        log::warn!("hylla: {}", hylla_settings::kept_edit_warning(row));
    }
}

fn log_skipped_column_colours(rows: &[(String, String)]) {
    for (column, reason) in rows {
        log::warn!("hylla: board column colour {column} not seeded: {reason}; offer the colour again or set the column colour by hand");
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        // An older build's hook may still invoke this exe under the old argument
        // until startup rewrites it; treating that as a launch would open a window
        // per agent event.
        if args
            .get(1)
            .is_some_and(|a| a == agent::NOTIFY_ARG || a == agent::LEGACY_NOTIFY_ARG)
        {
            if let (Some(agent), Some(event)) = (args.get(2), args.get(3)) {
                agent::emit_conout_marker(agent, event);
            }
            use std::io::Write;
            let mut out = std::io::stdout();
            let _ = out.write_all(b"{}");
            let _ = out.flush();
            std::process::exit(0);
        }
    }

    #[cfg(all(feature = "wdio", target_os = "macos"))]
    wdio_native::use_private_pasteboard();

    // `tauri_plugin_log` below is a `log` backend, not a `tracing` subscriber:
    // without this the graph backend's events reach `NoSubscriber` and vanish.
    // It keeps `log`; contesting it makes plugin setup fail and Tauri panic.
    // Not a panic: a windowless launch never shows the operator a panic's
    // text. The declaration is refused, never replaced by a compiled filter.
    if let Err(refusal) = hylla_fe_api::init_logging(hylla_fe_api::LogBridge::Leave) {
        refuse_launch(&refusal.to_string(), LOG_REFUSAL_FILE);
    }
    // An embedding key this app lacks is read from a new terminal, found as its terminals find
    // it (card 82aac4a9-1203-46f7-8272-88dd3d0837ad). It starts no shell here.
    hylla_fe_api::read_keys_from_terminal(
        notices::app_then_terminal(),
        hylla_sessions::fork_lock(),
    );

    // Before anything reads or writes the data directory: a second app on it
    // would take the first one's terminals and share its databases.
    let data_root = match hylla_config::resolve_data_dirs(&locating_cascade(), None) {
        Ok(dirs) => dirs.root.path,
        Err(refusal) => refuse_launch(&refusal.to_string(), STARTUP_REFUSAL_FILE),
    };
    let claim = match instance::claim(data_root.as_std_path()) {
        Ok(claim) => claim,
        Err(refusal) => refuse_launch(&refusal, INSTANCE_REFUSAL_FILE),
    };

    #[cfg(target_os = "macos")]
    if let Err(error) = hylla_core::keeper::register(data_root.as_std_path()) {
        log::warn!("hylla: crash keeper registration failed: {error}");
    }

    let retired = match desktop_settings::refuse_a_declaring_file(&data_root, SETTINGS_REFUSAL_FILE)
    {
        Ok(retired) => retired,
        Err(refusal) => refuse_launch(&refusal, SETTINGS_REFUSAL_FILE),
    };
    let launch = match hylla::launch_cascade() {
        Ok(cascade) => cascade,
        Err(refusal) => refuse_launch(&refusal.to_string(), STARTUP_REFUSAL_FILE),
    };
    match fs::protected::ProtectedSet::from_cascade(&launch, &fs::protected::homes()) {
        Ok(set) => fs::protected::install(set),
        Err(refusal) => refuse_launch(&refusal, SETTINGS_REFUSAL_FILE),
    }

    let cli_dir = parse_launch_dir();
    workspace::init_launch_cwd(cli_dir.as_deref());

    let hylla_state = match hylla::init_state(&claim) {
        Ok(state) => state,
        Err(refusal) => refuse_launch(&refusal.to_string(), STARTUP_REFUSAL_FILE),
    };
    let remote_settings = hylla_state.settings().clone();
    let notify_settings = remote_settings.clone();
    let kept_edits = hylla_state.kept_edits().to_vec();
    let skipped_column_colours = hylla_state.skipped_column_colours().to_vec();
    let data_dirs = match hylla_config::resolve_data_dirs(&locating_cascade(), None) {
        Ok(dirs) => dirs,
        Err(refusal) => refuse_launch(&refusal.to_string(), STARTUP_REFUSAL_FILE),
    };
    let remote_root = data_dirs.root.path.clone();
    let drops = remote_root.as_std_path().join("drops");
    let holding = file_drop::Holding(drops.clone());
    let recovery = recovery::RecoveryState::open(remote_root.as_std_path());
    if let Err(e) = &recovery.0 {
        log::error!("recovery store: not opened, so no box keeps its words: {e}");
    }
    pty::ids::install(remote_root.as_std_path());
    pty::shell_init::install(data_dirs.shell_integration().path.as_std_path());
    // Not a refusal: the app runs without it, and each terminal says why it
    // cannot open.
    #[cfg(unix)]
    let session_bounds = tauri::async_runtime::block_on(hylla_state.settings().terminal_sessions())
        .map_err(|e| e.to_string());
    #[cfg(unix)]
    pty::daemon::install(&claim, remote_root.as_std_path(), session_bounds.clone());
    // The declared bound on a local socket's peer, which the update listener
    // holds an asker to as the session link holds the daemon.
    #[cfg(unix)]
    let update_io = session_bounds.and_then(|b| {
        b.map(|b| std::time::Duration::from_millis(b.connect_timeout_ms.get()))
            .ok_or_else(|| "settings.db declares no terminal-session bounds".to_owned())
    });
    #[cfg(unix)]
    let update_root = remote_root.clone();
    if INSTANCE.set(claim).is_err() {
        log::error!("hylla: the data directory was claimed twice; the first claim is kept");
    }

    let context = app_context();
    let identifier = focus::launch_identity(&context.config().identifier);
    let builder = focus::at_launch(tauri::Builder::default(), &identifier);
    let launch_line = focus::launch_line(&identifier);
    let held = identifier.clone();
    // Serves W3C WebDriver over HTTP against the real WKWebView, which is the
    // only way a test reaches this app's real `invoke()` path on macOS. Behind
    // an off-by-default feature so it cannot reach a shipped binary.
    #[cfg(feature = "wdio")]
    let builder = builder.plugin(tauri_plugin_wdio_webdriver::init());
    let mut app = builder
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_process::init())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(WINDOW_STATE_FLAGS)
                .build(),
        )
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(tauri_plugin_log::log::LevelFilter::Info)
                // Its Trace records carry every WebSocket payload, including
                // the remote terminal's AUTH secret.
                .level_for("tungstenite", tauri_plugin_log::log::LevelFilter::Debug)
                .max_file_size(LOG_FILE_BYTES)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(LOG_FILES_KEPT))
                .build(),
        )
        // After the log plugin, so what it moved is logged.
        .plugin(app_store::plugin(remote_settings.clone()))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |_app| {
            focus::release_after_launch(&*_app, &held, end_unreleased)?;
            log::info!("{launch_line}");
            #[cfg(feature = "wdio")]
            wdio_fault::install(_app.handle());
            #[cfg(all(feature = "wdio", target_os = "macos"))]
            wdio_native::install(_app.handle());
            // Here, after the log plugin, so each removal is logged; before
            // the catcher, so no drop of this run is ever old enough to go.
            #[cfg(target_os = "macos")]
            file_drop::sweep_held(&drops, file_drop::HELD_FOR);
            // Before the page loads, so no drop reaches it uncaught.
            #[cfg(target_os = "macos")]
            file_drop::macos::install(_app.handle(), drops);
            // Here, not in the seed: the seed runs before the log plugin exists.
            log_kept_edits(&kept_edits);
            log_skipped_column_colours(&skipped_column_colours);
            // Here for the same reason: the file is found before the plugin.
            if let desktop_settings::Retired::CommentsOnly(path) = &retired {
                log::info!("{path} holds only comments; nothing reads it, and it may be deleted");
            }
            tauri::async_runtime::spawn(notices::warn_if_ntfy_declared(notify_settings));
            // Not a refusal: without it the app runs, and an install tool
            // asking it to update hears that nothing listens.
            #[cfg(unix)]
            {
                let page = std::sync::Arc::new(update_now::Page::default());
                _app.manage(page.clone());
                if let Err(e) = update_io.and_then(|io| {
                    update_now::install(_app.handle(), update_root.as_std_path(), io, page)
                }) {
                    log::error!("update now: nothing can ask this app to update: {e}");
                }
            }
            // Not a refusal: the hooks live in the agents' own config files, and
            // one that stays unconverted shows as off in the notifications panel,
            // where enabling it again rewrites it.
            for failure in
                agent::migrate_legacy_hooks(&_app.config().identifier, dirs::home_dir().as_deref())
            {
                log::error!("agent notifications: {failure}");
            }
            notices::install(_app.handle());
            // Not a refusal: without it the window's close still waits for
            // the page's saves, and the log says Cmd-Q and the Dock's Quit
            // do not.
            #[cfg(target_os = "macos")]
            if let Err(e) = quit_guard::install(_app.handle()) {
                log::error!(
                    "quit: Cmd-Q, the menu's Quit and the Dock's Quit will not wait for the \
                     page's saves: {e}"
                );
            }
            // productName is the one source: a test build's config renames the
            // build, a compiled title would not follow it.
            if let Some(main) = _app.get_webview_window("main") {
                main.set_title(&_app.package_info().name)?;
            }
            // macOS skips parent() for the settings window, so tie its lifecycle
            // to the main window here instead. Other platforms keep parent().
            #[cfg(target_os = "macos")]
            if let Some(main) = _app.get_webview_window("main") {
                let handle = _app.handle().clone();
                main.on_window_event(move |event| {
                    if matches!(
                        event,
                        WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                    ) {
                        if let Some(settings) = handle.get_webview_window("settings") {
                            let _ = settings.close();
                        }
                    }
                });
            }
            // A link turned off, or a phone-link row that cannot be read, leaves
            // the server off with no socket and the rest of the app running. A
            // setup `Err` becomes Tauri's own panic, so a refusal returns `Ok`
            // having scheduled the exit.
            let host = RemoteHost::declared(
                remote_settings.clone(),
                remote_root.clone(),
                _app.handle().clone(),
            );
            if let Err(e) = tauri::async_runtime::block_on(host.start()) {
                refuse_running(_app, &format!("Hylla could not start: {e}"));
                return Ok(());
            }
            _app.manage(host);
            announce_connections(_app.handle().clone());
            announce_pair_requests(_app.handle().clone());
            announce_terminal_owner(_app.handle().clone());
            let handle = _app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let emitter = handle.clone();
                watch_expiry(&handle.state::<RemoteHost>(), move |fault| {
                    if let Err(e) = emitter.emit(REMOTE_FAULT_EVENT, fault) {
                        log::error!("remote terminal: the pairing panel was not told: {e}");
                    }
                })
                .await;
            });
            Ok(())
        })
        .manage(pty::PtyState::default())
        .manage(phone_link::FanoutBounds::default())
        .manage(phone_link::RouteBook::default())
        .manage(std::sync::Arc::new(remote::RemovedBook::default()))
        .manage(pair_approval::PairingPanels::default())
        // A window closed, or a page reloaded or navigated away, runs no
        // unmount: it shows no code and no panel either, and the next
        // pairing's networks close with it.
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::Destroyed) {
                forget_pairing_page(window.app_handle(), window.label());
                quit_guard::page_gone(window.label());
            }
        })
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                forget_pairing_page(webview.app_handle(), webview.label());
                quit_guard::page_gone(webview.label());
                // A test build's parked windows, each one, stay visible to
                // their pages; a page left hidden would run no spec right.
                #[cfg(all(feature = "wdio", target_os = "macos"))]
                if let Err(e) = wdio_native::keep_parked_page_visible(webview) {
                    panic!("{e}");
                }
            }
        })
        .manage(shell::ShellState::default())
        .manage(recovery)
        .manage(fs::watch::FsWatchState::default())
        .manage(history::HistoryState::default())
        .manage(lsp::LspState::default())
        .manage(fs::grep::ContentSearchState::default())
        .manage(theme::ThemeAuthorityState::default())
        .manage({
            let registry = workspace::WorkspaceRegistry::default();
            workspace::bootstrap_registry(&registry);
            if let Some(ref launch_dir) = cli_dir {
                let _ = registry.authorize(launch_dir);
            }
            registry
        })
        .manage(LaunchDir(Mutex::new(cli_dir)))
        .manage(holding)
        // Hylla graph backend: one real SQLite-backed `FeApi`, built once,
        // alongside the shell's own managed states, which it leaves alone.
        .manage(hylla_state)
        .invoke_handler(hylla_invoke_handler())
        .build(context)
        // Plugin initialisation reads per-user state files; its failure is the
        // operator's to fix, so it gets the same refusal as ours.
        .unwrap_or_else(|e| {
            refuse_launch(&format!("Hylla could not start: {e}"), STARTUP_REFUSAL_FILE)
        });
    focus::hold_at_launch(&mut app, &identifier);
    app.run(move |app, event| {
        if let tauri::RunEvent::Ready = event {
            focus::observe_ready(&identifier);
        }
        // Servers exit on stdin EOF, but destructors are not guaranteed
        // on process exit; kill explicitly.
        match event {
            tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } if LAUNCH_REFUSED.load(Ordering::SeqCst) => api.prevent_exit(),
            #[cfg(target_os = "macos")]
            tauri::RunEvent::ExitRequested { .. } => hylla_core::keeper::quitting(),
            tauri::RunEvent::Exit => {
                #[cfg(target_os = "macos")]
                hylla_core::keeper::quitting();
                if let Some(state) = app.try_state::<lsp::LspState>() {
                    state.kill_all();
                }
                // Desktop terminals live in the session daemon and outlive
                // the quit; the next launch reattaches them.
                pty::quit_sessions();
                if LAUNCH_REFUSED.load(Ordering::SeqCst) {
                    exit_refused(app);
                }
            }
            _ => {}
        }
    });
}

/// Points presence at this app's windows. Named for the same reason the
/// handler above is: nothing fails to compile when a surface is wired to no
/// emitter, so a test drives THIS wiring.
fn announce_connections<R: tauri::Runtime>(emitter: tauri::AppHandle<R>) {
    remote::on_connections_change(Box::new(move |live| {
        if let Err(e) = emitter.emit(REMOTE_CONNECTIONS_EVENT, live.to_vec()) {
            log::error!("remote terminal: the pairing panel was not told who is on: {e}");
        }
    }));
}

/// Points pairing requests at this app's windows, so the panel asks the moment
/// a phone waits. Named for the same reason `announce_connections` is.
fn announce_pair_requests<R: tauri::Runtime>(emitter: tauri::AppHandle<R>) {
    remote::on_pair_requests_change(Box::new(move |waiting| {
        if let Err(e) = emitter.emit(REMOTE_PAIR_REQUESTS_EVENT, waiting.to_vec()) {
            log::error!("remote terminal: the pairing panel was not told a phone waits: {e}");
        }
    }));
}

/// Points the ownership cursor at this app's windows. Named for the same reason
/// `announce_connections` is: nothing fails to compile when a surface is wired
/// to no emitter, so a test drives THIS wiring.
fn announce_terminal_owner<R: tauri::Runtime>(emitter: tauri::AppHandle<R>) {
    remote::on_terminal_owner_change(Box::new(move |owner| {
        if let Err(e) = emitter.emit(TERMINAL_OWNER_EVENT, owner) {
            log::error!("remote terminal: neither end was told who holds it: {e}");
        }
    }));
}

/// The command surface the shipped app registers, in one named place rather
/// than inline in the builder. `Wry` and not a runtime parameter: commands
/// of the vendored shell take a concrete `AppHandle`, which pins the whole list
/// to the real runtime and is why no mock-runtime test can drive it.
///
/// The app declares no ACL manifest, so this list IS the allowlist: a command
/// named here is one `invoke` away from every webview.
fn hylla_invoke_handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static
{
    tauri::generate_handler![
        pty::pty_open,
        pty::pty_write,
        pty::pty_resize,
        pty::pty_close,
        pty::pty_end,
        pty::pty_detach_all,
        pty::pty_shells_read,
        pty::pty_service_notice,
        pty::pty_reattach,
        pty::pty_idle,
        pty::pty_agent_standings,
        pty::pty_has_foreground_process,
        pty::pty_has_foreground_job,
        pty::pty_cwd,
        pty::pty_sessions,
        pty::pty_kept_set,
        pty::pty_rename,
        pty::pty_reset_modes,
        pty::pty_shell_name,
        pty::pty_list_shells,
        fonts::installed_font_family,
        fonts::installed_font_face,
        fs::tree::list_subdirs,
        fs::tree::fs_read_dir,
        fs::file::fs_read_file,
        fs::file::fs_write_file,
        fs::file::fs_stat,
        fs::file::fs_canonicalize,
        fs::mutate::fs_create_file,
        fs::mutate::fs_create_dir,
        fs::mutate::fs_rename,
        fs::mutate::fs_delete,
        fs::mutate::fs_copy,
        fs::watch::fs_watch_add,
        fs::watch::fs_watch_remove,
        theme::theme_authority_snapshot,
        theme::theme_authority_mutate,
        lsp::lsp_detect,
        lsp::lsp_host_pid,
        lsp::lsp_resolve_root,
        lsp::lsp_spawn,
        lsp::lsp_send,
        lsp::lsp_kill,
        fs::search::fs_search,
        fs::search::fs_list_files,
        fs::grep::fs_grep,
        fs::grep::fs_grep_interactive,
        fs::grep::fs_glob,
        git::commands::git_resolve_repo,
        git::commands::git_panel_snapshot,
        git::commands::git_status,
        git::commands::git_diff,
        git::commands::git_diff_content,
        git::commands::git_stage,
        git::commands::git_unstage,
        git::commands::git_discard,
        git::commands::git_commit,
        git::commands::git_fetch,
        git::commands::git_pull_ff_only,
        git::commands::git_push,
        git::commands::git_log,
        git::commands::git_show_commit,
        git::commands::git_commit_files,
        git::commands::git_commit_file_diff,
        git::commands::git_remote_url,
        git::commands::git_list_branches,
        git::commands::git_checkout_branch,
        shell::shell_run_command,
        shell::shell_session_open,
        shell::shell_session_run,
        shell::shell_session_close,
        workspace::wsl_list_distros,
        workspace::wsl_default_distro,
        workspace::wsl_home,
        workspace::workspace_authorize,
        workspace::workspace_current_dir,
        get_launch_dir,
        desktop_platform,
        desktop_name,
        open_settings_window,
        focus::focus_this_window,
        focus::call_attention_to_window,
        remote_pairing_show,
        remote_device_revoke,
        remote_link_rotate,
        remote_pairing_decide,
        remote_pair_requests,
        remote_pairing_panel,
        remote_pairing_offering,
        remote_pair_answered_in,
        remote_link_settings_show,
        remote_link_settings_save,
        remote_link_addresses,
        remote_link_routes_show,
        remote_link_routes_save,
        remote_link_network_check_show,
        remote_link_network_check_save,
        remote_link_fault,
        app_update_answer,
        app_quit_guard_ready,
        app_quit,
        remote_connections,
        terminal_owner,
        terminal_take,
        remote_set_paused,
        remote_paused,
        agent::agent_enable_hooks,
        agent::agent_hooks_status,
        history::history_suggest,
        history::history_commands,
        history::history_record,
        history::history_list,
        hylla::hylla_list_artifacts,
        hylla::hylla_graph_view,
        hylla::hylla_graph_published,
        hylla::hylla_graph_open,
        hylla::hylla_graph_part,
        hylla::hylla_flow_view,
        hylla::hylla_graph_step,
        hylla::hylla_search,
        hylla::hylla_node_detail,
        hylla::hylla_node_source,
        hylla::hylla_graph_stats,
        hylla::hylla_graph_head,
        hylla::hylla_ingest_start,
        hylla::hylla_ingest_choices,
        hylla::hylla_ingest_type_default_set,
        hylla::hylla_enrichment_coverage,
        hylla::hylla_card_answer,
        hylla::hylla_workflow_run,
        trust::hylla_trust_check,
        trust::hylla_trust_set,
        trust::hylla_trust_list,
        trust::hylla_trust_revoke,
        trust::hylla_trust_requests,
        trust::hylla_trust_request_clear,
        settings_cmds::hylla_harness_list,
        settings_cmds::hylla_harness_upsert,
        settings_cmds::hylla_harness_delete,
        settings_cmds::hylla_prompt_list,
        settings_cmds::hylla_prompt_upsert,
        settings_cmds::hylla_prompt_get,
        settings_cmds::hylla_prompt_delete,
        settings_groups::hylla_group_create,
        settings_groups::hylla_group_get,
        settings_groups::hylla_group_list,
        settings_groups::hylla_group_delete,
        settings_cmds::hylla_model_settings_list,
        settings_cmds::hylla_model_settings_upsert,
        settings_cmds::hylla_model_settings_delete,
        settings_cmds::hylla_concept_analogy_policy_get,
        settings_cmds::hylla_concept_analogy_policy_set,
        settings_cmds::hylla_provider_settings_list,
        settings_cmds::hylla_provider_settings_upsert,
        settings_cmds::hylla_provider_settings_delete,
        app_store::hylla_app_store_entries,
        app_store::hylla_app_store_get,
        app_store::hylla_app_store_set,
        app_store::hylla_app_store_delete,
        recovery::hylla_recovery_load,
        recovery::hylla_recovery_write,
        recovery::hylla_recovery_delete,
        settings_cmds::hylla_ui_layout_get,
        settings_cmds::hylla_ui_layout_set,
        settings_cmds::hylla_ui_layout_reset,
        settings_cmds::hylla_workflow_events,
        settings_cmds::hylla_kanban_board,
        settings_cmds::hylla_kanban_board_mark,
        settings_cmds::hylla_kanban_card,
        settings_cmds::hylla_kanban_card_graph,
        settings_cmds::hylla_kanban_board_graph,
        settings_cmds::hylla_kanban_board_since,
        settings_cmds::hylla_kanban_archived,
        settings_cmds::hylla_board_sync_settings,
        settings_cmds::hylla_board_columns,
        settings_cmds::hylla_board_search,
        settings_cmds::hylla_board_search_retry,
        settings_cmds::hylla_board_search_settings_get,
        settings_cmds::hylla_board_search_settings_set,
        settings_cmds::hylla_board_delivery_settings_get,
        settings_cmds::hylla_board_delivery_settings_set,
        attachments::hylla_attachment_read,
        attachments::hylla_link_read,
        attachments::hylla_link_probe,
        attachments::hylla_link_candidates,
        attachments::hylla_link_status,
        attachments::hylla_attachment_trust,
        attachments::hylla_attachment_trust_set,
        attachments::hylla_file_trust_list,
        attachments::hylla_file_trust_revoke,
        attachments::hylla_attachment_limits_get,
        attachments::hylla_attachment_limits_set,
        attachments::hylla_attachment_place,
        attachments::hylla_attachment_place_choose,
        attachments::hylla_open_project,
        attachments::hylla_open_project_set,
        attachments::hylla_attachment_save,
        attachments::hylla_attachment_copy_in,
        attachments::hylla_card_attach,
        attachments::hylla_card_create,
        attachments::hylla_card_comment,
        attachments::hylla_markup_copy,
        attachments::hylla_markup_copy_now,
        attachments::hylla_markup_open_elsewhere,
        settings_cmds::hylla_card_delete,
        settings_cmds::hylla_card_move,
        settings_cmds::hylla_card_archive,
        settings_cmds::hylla_card_restore,
        settings_cmds::hylla_card_pin,
        settings_cmds::hylla_card_edit,
        settings_cmds::hylla_draft_get,
        settings_cmds::hylla_draft_save,
        settings_cmds::hylla_draft_clear,
        settings_cmds::hylla_card_style,
        settings_cmds::hylla_card_reparent,
        settings_cmds::hylla_card_history,
        settings_cmds::hylla_board_column,
        settings_cmds::hylla_board_archived_lane,
        settings_cmds::hylla_board_sub_cards,
        settings_cmds::hylla_board_session_remove,
        settings_cmds::hylla_board_sessions_get,
        settings_cmds::hylla_board_sessions_set,
        settings_cmds::hylla_board_tag,
        settings_cmds::hylla_workflow_upsert,
        settings_cmds::hylla_workflow_list,
        settings_cmds::hylla_workflow_get,
        settings_cmds::hylla_routes_set,
        settings_cmds::hylla_routes_list,
        settings_cmds::hylla_shipped_differences,
        settings_cmds::hylla_shipped_reset,
        settings_cmds::hylla_enrichment_claim_policy_get,
        settings_cmds::hylla_enrichment_claim_policy_set,
        cli_install::hylla_cli_status,
        cli_install::hylla_cli_install,
        notices::hylla_notices_get,
        notices::hylla_notices_set,
        notices::hylla_notice_read_sync_get,
        notices::hylla_notice_read_sync_set,
        notices::hylla_notice_post,
        notices::hylla_system_notice,
        bell::hylla_bell_list,
        bell::hylla_bell_add,
        bell::hylla_bell_read,
        bell::hylla_bell_clear,
        file_drop::file_drop_kept,
    ]
}

#[cfg(test)]
mod lane_dev_url_tests {
    use super::lane_dev_url;

    #[test]
    fn only_a_loopback_http_url_with_a_port_is_taken() {
        assert_eq!(lane_dev_url(None), Ok(None));
        let got = lane_dev_url(Some("http://localhost:5199"))
            .unwrap()
            .unwrap();
        assert_eq!(got.as_str(), "http://localhost:5199/");
        assert!(lane_dev_url(Some("http://127.0.0.1:5199"))
            .unwrap()
            .is_some());
        for bad in [
            "https://localhost:5199",
            "http://example.com:5199",
            "http://localhost",
            "file:///tmp/index.html",
            "not a url",
        ] {
            let why = lane_dev_url(Some(bad)).expect_err(bad);
            assert!(why.contains("lane.dev_url"), "{bad}: {why}");
        }
    }
}

#[cfg(test)]
mod remote_host_tests {
    use std::net::SocketAddr;
    use std::time::Duration;

    use hylla_remote_link::handshake::StaticKeypair;
    use hylla_remote_link::link::PairingLink;

    use super::*;
    use remote::testing::Phone;

    const ORIGIN: &str = "tauri://localhost";

    const RECHECK_ENV: &str = "HYLLA_REMOTE_TERMINAL__EXPIRY_RECHECK_SECS";

    fn declaration(
        dir: &Path,
        ttl_secs: &str,
        recheck_secs: Option<&str>,
    ) -> hylla_config::Cascade {
        let data_dir = dir.to_str().expect("a utf-8 temp dir").to_owned();
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(hylla_config::Layer::from_pairs(
            [
                ("HYLLA_DATA_DIR", data_dir.as_str()),
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN),
                ("HYLLA_REMOTE_TERMINAL__PAIRING_TTL_SECS", ttl_secs),
                ("HYLLA_REMOTE_TERMINAL__DEVICE_TTL_SECS", "86400"),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "2000"),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
                ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", "4194304"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", "262144"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES", "67108864"),
                ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "60000"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "60000"),
                ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
                ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
                ("HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE", "3"),
                ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
            ]
            .into_iter()
            .chain(recheck_secs.map(|v| (RECHECK_ENV, v)))
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade
    }

    type Host = RemoteHost<tauri::test::MockRuntime>;

    fn host(dir: &Path, ttl_secs: &str) -> Host {
        Host::new(
            declaration(dir, ttl_secs, Some("1")),
            remote::mock_app_handle(),
        )
        .expect("a valid declaration")
    }

    fn link(view: PairingView) -> String {
        match view {
            PairingView::On { link, .. } => link,
            off => panic!("the server is off: {off:?}"),
        }
    }

    fn parsed(view: &PairingView) -> PairingLink {
        let PairingView::On { link, .. } = view else {
            panic!("the server is off: {view:?}");
        };
        PairingLink::parse(link).expect("a v2 link")
    }

    async fn addr(host: &Host) -> SocketAddr {
        host.server
            .lock()
            .await
            .server
            .as_ref()
            .map(remote::RemoteServer::addr)
            .expect("the server is running")
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Auth {
        Admitted,
        Refused,
        /// Proven, held while the desktop was paused, and told so at the bound.
        Paused,
        /// Proven a key this desktop unpaired, and told so.
        Removed,
    }

    async fn next_frame(phone: &mut Phone) -> Result<Vec<u8>, remote::testing::Ended> {
        tokio::time::timeout(Duration::from_secs(10), phone.recv())
            .await
            .unwrap_or_else(|_| Err((0, "nothing within 10 s".to_owned())))
    }

    /// SESSIONS is the first frame an admitted `/ws` link carries.
    async fn verdict(attempt: Result<Phone, remote::testing::Ended>) -> (Option<Phone>, Auth) {
        match attempt {
            Ok(mut phone) => match next_frame(&mut phone).await {
                Ok(first) if first.first() == Some(&0x03) => (Some(phone), Auth::Admitted),
                other => panic!("admitted without SESSIONS: {other:?}"),
            },
            Err((4000, _)) => (None, Auth::Refused),
            Err((4006, reason)) if reason == "desktop_paused" => (None, Auth::Paused),
            Err((4011, reason)) if reason == "device_removed" => (None, Auth::Removed),
            Err(other) => panic!("neither admitted nor the uniform refusal: {other:?}"),
        }
    }

    async fn pair(link: &PairingLink) -> (Option<Phone>, Auth) {
        let key = StaticKeypair::generate().expect("a phone key");
        verdict(Phone::try_pair(link, key, "/ws").await).await
    }

    async fn resume(addr: SocketAddr, desktop: &[u8; 32], key: &StaticKeypair) -> Auth {
        verdict(Phone::try_resume(addr, desktop, key.clone(), "/ws").await)
            .await
            .1
    }

    fn cut(frame: &Result<Vec<u8>, remote::testing::Ended>) -> bool {
        matches!(frame, Err((4000, reason)) if reason == "rejected")
    }

    /// A phone unpaired while on the link is told it was removed, never the 4000
    /// a stranger gets.
    fn cut_as_removed(frame: &Result<Vec<u8>, remote::testing::Ended>) -> bool {
        matches!(frame, Err((4011, reason)) if reason == "device_removed")
    }

    /// A pause leaves the phone enrolled, so it must never read as the 4000
    /// every unenrolled and unadmitted connection gets.
    fn cut_as_paused(frame: &Result<Vec<u8>, remote::testing::Ended>) -> bool {
        matches!(frame, Err((4006, reason)) if reason == "desktop_paused")
    }

    const LINK_FILE: &str = "remote-link.json";

    fn shown(view: &PairingView) -> (&str, &[DeviceView]) {
        let PairingView::On {
            fingerprint,
            devices,
            ..
        } = view
        else {
            panic!("the server is off: {view:?}");
        };
        (fingerprint, devices)
    }

    fn fingerprint(key: &[u8; 32]) -> String {
        hylla_remote_link::handshake::fingerprint(key).expect("a fingerprint")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn showing_the_pairing_mints_a_one_time_v2_offer_and_showing_again_after_enrollment_mints_a_fresh_one(
    ) {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let first_view = host.view().await.expect("a pairing");
        let first = parsed(&first_view);
        let again = parsed(&host.view().await.expect("the same pairing"));
        let (open, admitted) = pair(&first).await;
        let phone = open.expect("the pairing admits").key.clone();
        let after_view = host.view().await.expect("a fresh pairing");
        let after = parsed(&after_view);
        let replayed = pair(&first).await.1;
        let fresh = pair(&after).await.1;

        let (desktop_fp, before_devices) = shown(&first_view);
        let (after_fp, after_devices) = shown(&after_view);
        assert_eq!(
            (
                link(host.view().await.expect("a pairing")).contains("#v=2&k="),
                again.secret().as_bytes() == first.secret().as_bytes(),
                desktop_fp == fingerprint(first.desktop_key()),
                before_devices.len(),
                admitted,
                after.secret().as_bytes() != first.secret().as_bytes(),
                after.desktop_key() == first.desktop_key(),
                after_fp == desktop_fp,
                after_devices
                    .iter()
                    .map(|d| (
                        d.label.as_str(),
                        d.fingerprint.clone(),
                        d.expires_at - d.enrolled_at
                    ))
                    .collect::<Vec<_>>(),
                replayed,
                fresh,
            ),
            (
                true,
                true,
                true,
                0,
                Auth::Admitted,
                true,
                true,
                true,
                vec![("test phone", fingerprint(phone.public()), 86400)],
                Auth::Refused,
                Auth::Admitted,
            ),
        );
    }

    /// Reads the panel's QR back from the SVG it ships, not from the encoder,
    /// so the oracle sees exactly what a camera would.
    fn scanned(view: &PairingView) -> String {
        let PairingView::On {
            qr_svg,
            camera: remote::CameraQr::Address,
            ..
        } = view
        else {
            panic!("loopback offers only the HTTP code");
        };
        decode_svg(qr_svg)
    }

    fn decode_svg(qr_svg: &str) -> String {
        let attr = |name: &str| -> usize {
            let at = qr_svg.find(name).expect("the attribute") + name.len();
            qr_svg[at..]
                .split('"')
                .next()
                .and_then(|v| v.parse().ok())
                .expect("a whole-module size")
        };
        let side = attr("width=\"");
        let path = qr_svg
            .split("d=\"")
            .nth(1)
            .and_then(|d| d.split('"').next())
            .expect("the module path");
        let mut dark = vec![false; side * side];
        for rect in path.split('M').filter(|r| !r.is_empty()) {
            let (origin, rest) = rect.split_once('h').expect("M x yhW");
            let (left, top) = origin.split_once(' ').expect("M x y");
            let (w, rest) = rest.split_once('v').expect("hWvH");
            let h = rest.split_once('H').expect("vHH").0;
            let [left, top, w, h] =
                [left, top, w, h].map(|n| n.parse::<usize>().expect("a module count"));
            for y in top..top + h {
                for x in left..left + w {
                    dark[y * side + x] = true;
                }
            }
        }
        // Several pixels per module, as a camera frame of the panel has.
        const SCALE: usize = 4;
        let mut image =
            rqrr::PreparedImage::prepare_from_bitmap(side * SCALE, side * SCALE, |x, y| {
                dark[(y / SCALE) * side + x / SCALE]
            });
        let grids = image.detect_grids();
        assert_eq!(grids.len(), 1, "exactly one code in the panel's QR");
        grids[0].decode().expect("the QR decodes").1
    }

    // This server listens on loopback. Advertise a private address for the
    // same offer without binding a real interface or dialing that address.
    async fn camera_offer(host: &Host, view: &PairingView) -> PairingLink {
        let PairingView::On {
            expires_at_unix, ..
        } = view
        else {
            panic!("off")
        };
        let slot = host.server.lock().await;
        let server = slot.server.as_ref().unwrap();
        let offer = server.test_listing(
            "10.0.0.1:4953".parse().unwrap(),
            &["[fd00::1]:4953".parse().unwrap()],
        );
        let remote::CameraQr::Ready { svg } = offer.camera_qr() else {
            panic!("missing Camera QR")
        };
        let private = "10.0.0.1:4953".parse().unwrap();
        let mixed = server.test_listing(private, &["203.0.113.1:4953".parse().unwrap()]);
        assert!(matches!(mixed.camera_qr(), remote::CameraQr::Address));
        assert!(decode_svg(mixed.qr_svg()) == mixed.link());
        let many: Vec<SocketAddr> = (1..=42)
            .map(|i| {
                format!("[fd00:abcd:abcd:abcd:abcd:abcd:abcd:{i}]:4953")
                    .parse()
                    .unwrap()
            })
            .collect();
        // This fits the transport, but not the panel's module budget.
        let dense = server.test_listing(private, &many[..8]);
        let dense_link = PairingLink::parse(&dense.link()).unwrap();
        assert!(hylla_remote_link::camera::encode(&dense_link, "hylla").is_some());
        assert!(matches!(dense.camera_qr(), remote::CameraQr::TooLong));
        assert!(decode_svg(dense.qr_svg()) == dense.link());
        let long = server.test_listing(private, &many);
        assert!(matches!(long.camera_qr(), remote::CameraQr::TooLong));
        assert!(!long.qr_svg().is_empty());
        let wrapped = decode_svg(&svg);
        let opened = hylla_remote_link::camera::opened(&wrapped, "hylla").expect("Camera opens it");
        assert!(opened.to_link_string() == offer.link());
        assert!(decode_svg(offer.qr_svg()) == offer.link());
        assert_eq!(unix_secs(offer.expires_at()).unwrap(), *expires_at_unix);
        let local = parsed(view);
        assert!(opened.secret().as_bytes() == local.secret().as_bytes());
        assert_eq!(opened.desktop_key(), local.desktop_key());
        // Exercise the decoded credentials only against the test listener.
        PairingLink::new(
            local.addr(),
            *opened.desktop_key(),
            opened.secret().clone(),
            opened.handshake_timeout(),
        )
        .unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_pairing_qr_decodes_to_exactly_the_link_the_panel_shows() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let first_view = host.view().await.expect("a pairing");
        let first_scan = scanned(&first_view);
        let first_camera = camera_offer(&host, &first_view).await;
        let (open, _) = pair(&parsed(&first_view)).await;
        open.expect("the pairing admits");
        let after_view = host.view().await.expect("a fresh pairing");
        assert_eq!(pair(&first_camera).await.1, Auth::Refused);
        let after_scan = scanned(&after_view);
        let after_camera = camera_offer(&host, &after_view).await;
        host.rotate().await.expect("rotate the temporary identity");
        assert_eq!(pair(&parsed(&after_view)).await.1, Auth::Refused);
        assert_eq!(pair(&after_camera).await.1, Auth::Refused);
        let first_link = link(first_view);
        let after_link = link(after_view);

        assert!(first_link.starts_with("http://"));
        assert!(first_scan == first_link);
        assert!(after_scan == after_link);
        assert!(after_scan != first_scan);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn revoking_one_device_ends_only_its_sessions() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let (a, _) = pair(&parsed(&host.view().await.expect("a pairing"))).await;
        let mut a = a.expect("phone a admits");
        let (b, _) = pair(&parsed(&host.view().await.expect("a pairing"))).await;
        let mut b = b.expect("phone b admits");
        let (a_key, b_key) = (a.key.clone(), b.key.clone());
        let before = host.view().await.expect("a pairing");
        let desktop = *parsed(&before).desktop_key();
        let a_id = shown(&before)
            .1
            .iter()
            .find(|d| d.fingerprint == fingerprint(a_key.public()))
            .expect("phone a is listed")
            .id
            .clone();

        let after = host.revoke_device(&a_id).await.expect("a revoke");
        let a_frame = next_frame(&mut a).await;
        let b_still_open = tokio::time::timeout(Duration::from_millis(500), b.recv())
            .await
            .is_err();
        let at = addr(&host).await;
        let again = host.revoke_device(&a_id).await;

        assert_eq!(
            (
                cut_as_removed(&a_frame),
                b_still_open,
                resume(at, &desktop, &a_key).await,
                resume(at, &desktop, &b_key).await,
                shown(&after)
                    .1
                    .iter()
                    .map(|d| d.fingerprint.clone())
                    .collect::<Vec<_>>(),
                *parsed(&after).desktop_key() == desktop,
                again.is_err_and(|e| e.contains(&a_id)),
            ),
            (
                true,
                true,
                Auth::Removed,
                Auth::Admitted,
                vec![fingerprint(b_key.public())],
                true,
                true,
            ),
            "phone a saw {a_frame:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_expired_offer_is_refused_and_viewing_mints_a_fresh_one() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        // Stored expiry is whole seconds, so a 2 s lifetime leaves at least 1 s.
        let host = host(dir.path(), "2");
        host.start().await.expect("the server starts");
        let first = parsed(&host.view().await.expect("a pairing"));
        let shown_again = parsed(&host.view().await.expect("the same pairing"));

        tokio::time::sleep(Duration::from_millis(3100)).await;
        let expired_before_view = pair(&first).await.1;
        let second = parsed(&host.view().await.expect("a re-minted pairing"));

        assert_eq!(
            (
                shown_again.secret().as_bytes() == first.secret().as_bytes(),
                expired_before_view,
                second.secret().as_bytes() != first.secret().as_bytes(),
                pair(&first).await.1,
                pair(&second).await.1,
            ),
            (true, Auth::Refused, true, Auth::Refused, Auth::Admitted),
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rotating_closes_an_already_admitted_connection() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let old = parsed(&host.view().await.expect("a pairing"));
        let (open, admitted) = pair(&old).await;
        let mut open = open.expect("the pairing admits");
        let phone_key = open.key.clone();

        let rotated = host.rotate().await.expect("a rotation");
        let new = parsed(&rotated);
        let listed = shown(&rotated).1.len();
        let cut_frame = next_frame(&mut open).await;
        let at = addr(&host).await;

        assert_eq!(
            (
                admitted,
                // A new key unpairs every phone; the one on the link proved it was paired.
                cut_as_removed(&cut_frame),
                listed,
                resume(at, old.desktop_key(), &phone_key).await,
                resume(at, new.desktop_key(), &phone_key).await,
                pair(&old).await.1,
                pair(&new).await.1,
            ),
            (
                Auth::Admitted,
                true,
                0,
                Auth::Refused,
                Auth::Refused,
                Auth::Refused,
                Auth::Admitted
            ),
            "the open link saw {cut_frame:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn expiry_watcher_survives_a_failed_reconcile_and_reports_it() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join(LINK_FILE);
        std::fs::write(&file, b"{not json").expect("a corrupt link file");
        let host = std::sync::Arc::new(host(dir.path(), "3600"));
        host.start().await.expect("a state fault still launches");
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move { watch_expiry(&host, |_| {}).await })
        };

        tokio::time::sleep(Duration::from_millis(300)).await;
        let reported = host.view().await.map(link);
        let alive_through_failures = !watcher.is_finished();

        // Removing the file stands in for a repair made outside the app: the
        // watcher, not a request, must bring the server back in line.
        std::fs::remove_file(&file).expect("the repair");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !file.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the watcher never restarted the server after the repair"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let after = parsed(&host.view().await.expect("a repaired pairing"));

        assert_eq!(
            (
                reported.unwrap_err().contains("unreadable"),
                alive_through_failures,
                !watcher.is_finished(),
                pair(&after).await.1,
            ),
            (true, true, true, Auth::Admitted),
        );
        watcher.abort();
    }

    #[test]
    fn the_expiry_recheck_is_declared_and_an_invalid_one_refuses_the_launch() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let recheck_of = |host: Host| host.server.try_lock().expect("uncontended").recheck;
        let refusal = |recheck: Option<&str>| match Host::new(
            declaration(dir.path(), "3600", recheck),
            remote::mock_app_handle(),
        ) {
            Ok(host) => format!("accepted {:?}", recheck_of(host)),
            Err(e) => e.to_string(),
        };
        let mut undeclared_bind = hylla_config::Cascade::new();
        undeclared_bind.push(hylla_config::Layer::from_pairs(std::iter::empty()));

        let names_key = |text: &str| text.contains(remote::EXPIRY_RECHECK_KEY);
        let (missing, zero, garbage) = (refusal(None), refusal(Some("0")), refusal(Some("soon")));
        assert_eq!(
            (
                names_key(&missing),
                names_key(&zero),
                names_key(&garbage),
                Host::new(
                    declaration(dir.path(), "3600", Some("7")),
                    remote::mock_app_handle(),
                )
                .map(recheck_of)
                .ok(),
                Host::new(undeclared_bind, remote::mock_app_handle())
                    .map(recheck_of)
                    .ok(),
            ),
            (
                true,
                true,
                true,
                Some(Some(Duration::from_secs(7))),
                Some(None)
            ),
            "{missing}\n{zero}\n{garbage}"
        );
    }

    /// Every kept edit reaches the log at WARN with the command that takes the default.
    #[test]
    fn each_kept_edit_is_logged_at_warn() {
        remote::log_capture::install();
        let _ = remote::log_capture::take();
        let rows = [
            "lsp_servers/rust".to_owned(),
            "workflow_composites/judge".to_owned(),
        ];
        log_kept_edits(&rows);
        let logged = remote::log_capture::take();
        for row in &rows {
            let line = hylla_settings::kept_edit_warning(row);
            assert!(
                logged
                    .iter()
                    .any(|l| l.starts_with("WARN") && l.contains(&line)),
                "{row} not logged: {logged:?}"
            );
        }
    }

    /// Current-thread, so the watcher's log lines land on this test's thread
    /// where the capture reads them.
    #[tokio::test]
    async fn the_watcher_pushes_each_fault_and_its_recovery_to_the_panel_and_the_log() {
        let _fresh = crate::modules::remote::testing::fresh();
        remote::log_capture::install();
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join(LINK_FILE);
        std::fs::write(&file, b"{not json").expect("a corrupt link file");
        let host = std::sync::Arc::new(host(dir.path(), "3600"));
        host.start().await.expect("a state fault still launches");
        let _ = remote::log_capture::take();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move {
                watch_expiry(&host, move |fault| {
                    tx.send(fault).expect("the test still listens");
                })
                .await
            })
        };
        let fault = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
        std::fs::remove_file(&file).expect("the repair");
        let recovery = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
        watcher.abort();
        let logged = remote::log_capture::take();

        assert_eq!(
            (
                matches!(&fault, Ok(Some(Some(m))) if m.contains("unreadable")),
                matches!(recovery, Ok(Some(None))),
                logged
                    .iter()
                    .filter(|l| l.starts_with("ERROR")
                        && l.contains("remote terminal: remote link file")
                        && l.contains("unreadable"))
                    .count()
                    >= 1,
            ),
            (true, true, true),
            "fault {fault:?}\nrecovery {recovery:?}\nlog {logged:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_rotation_keeps_the_old_pairing_out_of_service_until_a_rotation_lands() {
        let _fresh = crate::modules::remote::testing::fresh();
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let old = parsed(&host.view().await.expect("a pairing"));
        let (open, admitted) = pair(&old).await;
        let mut open = open.expect("the pairing admits");
        let phone_key = open.key.clone();
        let chmod = |mode| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode))
                .expect("chmod the data dir")
        };

        chmod(0o500);
        let rotated = host.rotate().await.map(link);
        let cut_frame = next_frame(&mut open).await;
        let viewed = host.view().await.map(link);
        let reconciled = host.reconcile().await.map(|p| p.is_some());
        let running_while_stuck = host.server.lock().await.server.is_some();

        chmod(0o700);
        let new = parsed(&host.view().await.expect("the rotation lands once writable"));
        let at = addr(&host).await;

        assert_eq!(
            (
                admitted,
                rotated.as_ref().is_err_and(|e| e.contains(LINK_FILE)),
                cut(&cut_frame),
                viewed.is_err(),
                reconciled.is_err(),
                running_while_stuck,
                new.desktop_key() != old.desktop_key(),
                resume(at, old.desktop_key(), &phone_key).await,
                pair(&new).await.1,
            ),
            (
                Auth::Admitted,
                true,
                true,
                true,
                true,
                false,
                true,
                Auth::Refused,
                Auth::Admitted
            ),
            "rotate {rotated:?}; view {viewed:?}; reconcile {reconciled:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_corrupt_link_file_leaves_the_app_launchable_and_rotation_recovers() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join(LINK_FILE), b"{not json").expect("a corrupt link file");
        let host = host(dir.path(), "3600");

        let launched = host.start().await.map_err(|e| e.to_string());
        let viewed = host.view().await;
        let recovered = host.rotate().await.expect("rotation recovers");

        assert_eq!(
            (
                launched,
                viewed.map(link).unwrap_err().contains("unreadable"),
                pair(&parsed(&recovered)).await.1,
            ),
            (Ok(()), true, Auth::Admitted),
        );
    }

    /// The desktop half of the indicator's Pause: the phone stays paired and
    /// comes straight back, so this is never a revocation wearing another name.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pausing_cuts_the_live_phone_and_holds_a_new_one_off_until_it_resumes() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let view = host.view().await.expect("a pairing view");
        let at = addr(&host).await;
        let key = StaticKeypair::generate().expect("a phone key");
        let (phone, admitted) =
            verdict(Phone::try_pair(&parsed(&view), key.clone(), "/ws").await).await;
        let mut phone = phone.expect("an admitted phone");
        let stranger = StaticKeypair::generate().expect("an unpaired key");

        let held = host.set_paused(true).await;
        let cut_frame = next_frame(&mut phone).await;
        let started = std::time::Instant::now();
        let while_paused = resume(at, parsed(&view).desktop_key(), &key).await;
        let held_for = started.elapsed();
        let unpaired_while_paused = resume(at, parsed(&view).desktop_key(), &stranger).await;
        let released = host.set_paused(false).await;
        let after = resume(at, parsed(&view).desktop_key(), &key).await;

        assert_eq!(
            (
                admitted,
                held,
                cut_as_paused(&cut_frame),
                while_paused,
                unpaired_while_paused,
                released,
                after,
            ),
            (
                Auth::Admitted,
                Ok(true),
                true,
                Auth::Paused,
                Auth::Refused,
                Ok(false),
                Auth::Admitted,
            ),
            "cut {cut_frame:?}"
        );
        // Held unadmitted for the park bound, never past the bound the phone was handed.
        assert!(
            held_for >= remote::AUTH_TIMEOUT / 2 && held_for < remote::AUTH_TIMEOUT,
            "a paused resume was held {held_for:?}"
        );
    }

    /// The desktop's Resume reaches a phone by itself: the dial held by the paused desktop
    /// is let in by the lift, before the park bound runs out, with nothing tapped on the
    /// phone and no second dial. No time is asserted; the desktop's own record says which
    /// of the two ended the wait.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn resuming_on_the_desktop_admits_the_waiting_phone_at_once() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = std::sync::Arc::new(host(dir.path(), "3600"));
        host.start().await.expect("the server starts");
        let view = host.view().await.expect("a pairing view");
        let at = addr(&host).await;
        let desktop = *parsed(&view).desktop_key();
        let key = StaticKeypair::generate().expect("a phone key");
        let (phone, _) = verdict(Phone::try_pair(&parsed(&view), key.clone(), "/ws").await).await;
        drop(phone.expect("an admitted phone"));

        let mut seen = host.park_seen().await;

        host.set_paused(true).await.expect("paused");
        let mut dial = tokio::spawn({
            let key = key.clone();
            async move { resume(at, &desktop, &key).await }
        });
        remote::testing::held_by_the_pause(&mut seen, key.public(), &mut dial).await;
        host.set_paused(false).await.expect("resumed");
        let outcome = dial.await.expect("the dial ends");

        // The held dial itself is let in, woken by the Resume: the bound never ran out,
        // and no second dial was made.
        let let_in = seen.latest(key.public());
        assert_eq!(
            (outcome, let_in),
            (Auth::Admitted, Some(remote::ParkSeen::LetInByResume))
        );
    }

    /// Enrolment says who MAY connect; only this says who IS connected. Driven
    /// through Tauri's own IPC and the registered event, because the panel
    /// reads both and neither is exercised by calling the function directly.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn remote_connections_answers_the_live_phone_over_ipc_and_on_its_event() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");
        let view = host.view().await.expect("a pairing view");

        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![remote_connections])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds");
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the main window");
        let ask = || {
            let response = tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: "remote_connections".to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: ORIGIN.parse().expect("the app origin"),
                    body: tauri::ipc::InvokeBody::Json(serde_json::json!({})),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            );
            response
                .expect("remote_connections answers")
                .deserialize::<serde_json::Value>()
                .expect("a json list")
        };

        let announced: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> =
            std::sync::Arc::default();
        announce_connections(app.handle().clone());
        let heard = announced.clone();
        // The literal name, not the constant: the listener in
        // `src/lib/remote/phoneLink.ts` asserts the same string on its side,
        // and renaming one end silences the other with nothing to notice.
        tauri::Listener::listen(app.handle(), "hylla:remote-connections", move |event| {
            heard
                .lock()
                .expect("the recorder")
                .push(serde_json::from_str(event.payload()).expect("a json payload"));
        });

        let before = ask();
        let phone = Phone::try_pair(
            &parsed(&view),
            StaticKeypair::generate().expect("a phone key"),
            "/rpc",
        )
        .await
        .expect("the phone is admitted on /rpc");
        // Bounded, so a list that never changes fails with what it held rather
        // than spinning until the runner gives up.
        let settles = async |want_rows: bool| {
            let until = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let now = ask();
                if now.as_array().is_some_and(|r| r.is_empty() != want_rows)
                    || std::time::Instant::now() >= until
                {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let during = settles(true).await;
        drop(phone);
        let after = settles(false).await;

        let row = during.get(0).cloned().unwrap_or(serde_json::Value::Null);
        let last = announced.lock().expect("the recorder").last().cloned();
        assert_eq!(
            (
                before,
                row["deviceId"].as_str().is_some_and(|id| !id.is_empty()),
                row["connection"].as_u64().is_some(),
                row.get("label").is_some(),
                after,
                last,
            ),
            (
                serde_json::json!([]),
                true,
                true,
                true,
                serde_json::json!([]),
                Some(serde_json::json!([])),
            ),
            "{during}"
        );
    }

    /// The desktop shows this indicator in more than one window, so a pause is
    /// only honest if it is announced. Driven over the SHIPPED handler and read
    /// off the literal event name the phone-side listener uses.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn holding_the_link_answers_what_landed_and_announces_it_to_every_window() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let host = host(dir.path(), "3600");
        host.start().await.expect("the server starts");

        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![remote_set_paused, remote_paused])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds");
        app.manage(host);
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the main window");
        let call = |cmd: &str, body: serde_json::Value| {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: cmd.to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: ORIGIN.parse().expect("the app origin"),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .unwrap_or_else(|e| panic!("{cmd} answers: {e}"))
            .deserialize::<serde_json::Value>()
            .expect("a json answer")
        };

        let announced: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> =
            std::sync::Arc::default();
        let heard = announced.clone();
        tauri::Listener::listen(app.handle(), "hylla:remote-paused", move |event| {
            heard
                .lock()
                .expect("the recorder")
                .push(serde_json::from_str(event.payload()).expect("a json payload"));
        });

        let before = call("remote_paused", serde_json::json!({}));
        let held = call("remote_set_paused", serde_json::json!({ "paused": true }));
        let while_held = call("remote_paused", serde_json::json!({}));
        let released = call("remote_set_paused", serde_json::json!({ "paused": false }));

        assert_eq!(
            (
                before,
                held,
                while_held,
                released,
                announced.lock().expect("the recorder").clone(),
            ),
            (
                serde_json::json!(false),
                serde_json::json!(true),
                serde_json::json!(true),
                serde_json::json!(false),
                vec![serde_json::json!(true), serde_json::json!(false)],
            ),
        );
    }
}

#[cfg(test)]
mod phone_link_host_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use hylla_settings::{PhoneLink, SettingsDb, PHONE_LINK_KEY};

    use super::*;

    type Host = RemoteHost<tauri::test::MockRuntime>;

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("a free port")
            .port()
    }

    fn link(enabled: bool, port: u16, recheck_secs: u64) -> PhoneLink {
        let mut link = hylla_settings::shipped_phone_link().expect("the seed parses");
        link.enabled = enabled;
        link.listen = Some(format!("127.0.0.1:{port}"));
        link.tuning.expiry_recheck_secs = recheck_secs;
        link
    }

    /// Re-reads the row every `ms`, with an expiry recheck far longer than
    /// any bound below, so only the row re-read can meet those bounds.
    fn polled(enabled: bool, port: u16, ms: u64) -> PhoneLink {
        let mut link = link(enabled, port, 3600);
        link.tuning.settings_recheck_ms = ms;
        link
    }

    fn utf8(dir: &Path) -> camino::Utf8PathBuf {
        camino::Utf8PathBuf::from_path_buf(dir.to_owned()).expect("utf-8")
    }

    async fn host_on(db: SettingsDb, dir: &Path) -> Arc<Host> {
        let host = Host::declared(db, utf8(dir), remote::mock_app_handle());
        host.start().await.expect("the host starts");
        Arc::new(host)
    }

    async fn host(dir: &Path, row: Option<&PhoneLink>) -> (Arc<Host>, SettingsDb) {
        let db = SettingsDb::open_in_memory().await.expect("settings.db");
        if let Some(row) = row {
            db.phone_link_set(row).await.expect("a valid row");
        }
        (host_on(db.clone(), dir).await, db)
    }

    /// The window label a test's pairing code is shown in.
    const PANEL: &str = "settings";

    /// A phone paired from the panel's link and admitted, as the panel does it:
    /// the code shows, the phone scans and is allowed, and the code goes.
    /// SESSIONS is the first frame an admitted link carries.
    async fn paired_phone(host: &Host) -> remote::testing::Phone {
        let Ok(PairingView::On { link, .. }) = host.view().await else {
            panic!("the link is not on");
        };
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let link = hylla_remote_link::link::PairingLink::parse(&link).expect("a v2 link");
        let key = hylla_remote_link::handshake::StaticKeypair::generate().expect("a phone key");
        let mut phone = remote::testing::Phone::try_pair(&link, key, "/ws")
            .await
            .expect("the pairing admits");
        let first = tokio::time::timeout(Duration::from_secs(10), phone.recv())
            .await
            .expect("a first frame within 10 s")
            .expect("an open link");
        assert_eq!(first.first(), Some(&0x03), "SESSIONS first");
        host.set_offering(PANEL, false)
            .await
            .expect("the code goes");
        phone
    }

    fn device_routes(view: &PairingView) -> Vec<(String, Vec<hylla_settings::Route>)> {
        let PairingView::On { devices, .. } = view else {
            panic!("the server is off: {view:?}");
        };
        devices
            .iter()
            .map(|d| (d.id.clone(), d.routes.clone()))
            .collect()
    }

    /// A device is given the next pairing's routes once it is enrolled, keeps its own when the
    /// next pairing's change, and loses its row when it is unpaired.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn each_paired_device_keeps_its_own_routes_and_an_unpaired_one_loses_them() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route;
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let db = SettingsDb::open_in_memory().await.expect("settings.db");
        db.phone_link_set(&link(true, port, 3600))
            .await
            .expect("row");
        db.seed_default_address_order().await.expect("order");
        db.seed_default_phone_link_routes().await.expect("routes");
        let host = host_on(db.clone(), dir.path()).await;

        let _first = paired_phone(&host).await;
        let after_first = host.view().await.expect("a view");
        let mut routes = db.phone_link_routes().await.expect("read").expect("row");
        routes.next = vec![Route::Tailscale];
        db.phone_link_routes_set(&routes)
            .await
            .expect("next changes");
        let _second = paired_phone(&host).await;
        let after_second = host.view().await.expect("a view");
        let listed = device_routes(&after_second);
        let first_id = device_routes(&after_first)[0].0.clone();
        let second_id = listed
            .iter()
            .find(|(id, _)| *id != first_id)
            .expect("the second device")
            .0
            .clone();
        host.revoke_device(&first_id).await.expect("revoke");
        let row = db.phone_link_routes().await.expect("read").expect("row");

        assert_eq!(
            (
                device_routes(&after_first)
                    .into_iter()
                    .map(|(_, r)| r)
                    .collect::<Vec<_>>(),
                listed
                    .iter()
                    .find(|(id, _)| *id == first_id)
                    .map(|(_, r)| r.clone()),
                listed
                    .iter()
                    .find(|(id, _)| *id == second_id)
                    .map(|(_, r)| r.clone()),
                row.devices.keys().cloned().collect::<Vec<_>>(),
            ),
            (
                vec![vec![Route::Lan, Route::Tailscale]],
                Some(vec![Route::Lan, Route::Tailscale]),
                Some(vec![Route::Tailscale]),
                vec![second_id],
            )
        );
    }

    /// The next pairing names only addresses this desktop listens on, in the order asked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pairing_listing_names_only_served_addresses_in_the_order_asked() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), Some(&link(true, port, 3600))).await;
        host.view().await.expect("a view");
        let slot = host.server.lock().await;
        let server = slot.server.as_ref().expect("serving");
        let served = server.addr();
        let stray: std::net::SocketAddr = "192.0.2.7:4960".parse().expect("addr");
        let now = std::time::SystemTime::now();
        let shown = server.pairing_listing(&[served], now).map(|p| {
            hylla_remote_link::link::PairingLink::parse(&p.link())
                .expect("v2")
                .addr()
        });

        assert_eq!(
            (
                shown.ok(),
                matches!(
                    server.pairing_listing(&[served, stray], now),
                    Err(remote::PairingError::NotServed(a)) if a == stray
                ),
                matches!(
                    server.pairing_listing(&[], now),
                    Err(remote::PairingError::NoAddress)
                ),
            ),
            (Some(served), true, true)
        );
    }

    /// A desktop on two networks, the home network on `127.0.0.1` (the row's
    /// listen) and Tailscale on `::1`: loopback addresses each standing in
    /// for a network, so the routes are real binds and real dials with
    /// nothing opened beyond this machine. `networks` is what this machine
    /// holds; a test edits it to drop or restore a network.
    struct Routed {
        host: Arc<Host>,
        db: SettingsDb,
        lan: std::net::SocketAddr,
        tailnet: std::net::SocketAddr,
        networks: Arc<std::sync::Mutex<Vec<(std::net::SocketAddr, hylla_settings::Route)>>>,
        app: tauri::AppHandle<tauri::test::MockRuntime>,
        dir: tempfile::TempDir,
    }

    fn free_v6_port() -> u16 {
        std::net::TcpListener::bind("[::1]:0")
            .and_then(|l| l.local_addr())
            .expect("a free IPv6 loopback port")
            .port()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn offering_prior_value_is_scoped_to_the_invoking_window_over_ipc() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("test data");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![remote_pairing_offering])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("app");
        let db = SettingsDb::open_in_memory().await.expect("settings");
        let host = Host::declared(db, utf8(dir.path()), app.handle().clone());
        app.manage(host);
        let first = tauri::WebviewWindowBuilder::new(&app, "first", Default::default())
            .build()
            .expect("first window");
        let second = tauri::WebviewWindowBuilder::new(&app, "second", Default::default())
            .build()
            .expect("second window");
        let ask = |window, shown| {
            tauri::test::get_ipc_response(
                window,
                tauri::webview::InvokeRequest {
                    cmd: "remote_pairing_offering".to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("app origin"),
                    body: tauri::ipc::InvokeBody::Json(serde_json::json!({"shown": shown})),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .expect("IPC answer")
            .deserialize::<bool>()
            .expect("prior boolean")
        };
        assert!(!ask(&first, true));
        assert!(
            !ask(&second, true),
            "another window's mark is not this window's prior"
        );
        assert!(ask(&first, false));
        assert!(ask(&second, false));
        assert!(!ask(&first, false));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn last_window_hiding_over_ipc_closes_its_offering_only_listener() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("test data");
        let port = free_port();
        let addr = format!("127.0.0.1:{port}").parse().expect("loopback");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![remote_pairing_offering])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("app");
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.phone_link_set(&link(true, port, 3600))
            .await
            .expect("declaration");
        db.seed_default_phone_link_routes().await.expect("routes");
        let host = Host::declared(db, utf8(dir.path()), app.handle().clone());
        host.start().await.expect("host starts");
        assert!(!host.offering_now());
        assert!(host
            .server
            .lock()
            .await
            .server
            .as_ref()
            .expect("server")
            .enrolled_device_ids()
            .is_empty());
        app.manage(host);
        let window = tauri::WebviewWindowBuilder::new(&app, "offering-only", Default::default())
            .build()
            .expect("window");
        let ask = |shown| {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: "remote_pairing_offering".to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("origin"),
                    body: tauri::ipc::InvokeBody::Json(serde_json::json!({"shown": shown})),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .expect("IPC answer")
            .deserialize::<bool>()
            .expect("prior state")
        };
        assert!(
            settles_at(addr, false).await,
            "unused endpoint must start closed"
        );
        assert!(!ask(true));
        assert!(
            settles_at(addr, true).await,
            "shown code must open its listener"
        );
        assert!(ask(false));
        assert!(
            settles_at(addr, false).await,
            "last hidden code left its offering-only listener reachable"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn repeated_show_over_ipc_retries_an_inherited_offering_listener() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("test data");
        let occupied = std::net::TcpListener::bind("127.0.0.1:0").expect("occupied port");
        let addr = occupied.local_addr().expect("address");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![remote_pairing_offering])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("app");
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.phone_link_set(&link(true, addr.port(), 3600))
            .await
            .expect("declaration");
        db.seed_default_phone_link_routes().await.expect("routes");
        let host = Host::declared(db, utf8(dir.path()), app.handle().clone());
        host.start().await.expect("unused host starts");
        // Fixture setup: an inherited shown mark can need its listener retried.
        assert!(host.mark_offering("inherited", true));
        app.manage(host);
        let window = tauri::WebviewWindowBuilder::new(&app, "inherited", Default::default())
            .build()
            .expect("window");
        let ask = || {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: "remote_pairing_offering".to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("origin"),
                    body: tauri::ipc::InvokeBody::Json(serde_json::json!({"shown": true})),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
        };
        let rejected = app.state::<Host>().relisten().await;
        assert!(rejected.is_err(), "occupied offering listener must reject");
        assert!(
            app.state::<Host>().offering_now(),
            "inherited mark must survive rejection"
        );
        drop(occupied);
        assert!(
            settles_at(addr, false).await,
            "external socket must be released"
        );
        let prior = ask()
            .expect("repeated show succeeds")
            .deserialize::<bool>()
            .expect("prior");
        assert!(prior);
        assert!(
            settles_at(addr, true).await,
            "repeated show did not retry the inherited offering listener"
        );
    }

    fn routed_app() -> tauri::AppHandle<tauri::test::MockRuntime> {
        tauri::test::mock_builder()
            .manage(phone_link::RouteBook::default())
            .manage(Arc::new(remote::RemovedBook::default()))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds")
            .handle()
            .clone()
    }

    async fn routed_host() -> Routed {
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let lan: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().expect("addr");
        let tailnet: std::net::SocketAddr =
            format!("[::1]:{}", free_v6_port()).parse().expect("addr");
        let db = SettingsDb::open_in_memory().await.expect("settings.db");
        db.phone_link_set(&link(true, port, 3600))
            .await
            .expect("row");
        db.seed_default_address_order().await.expect("order");
        db.seed_default_phone_link_routes().await.expect("routes");
        let networks = Arc::new(std::sync::Mutex::new(vec![
            (lan, hylla_settings::Route::Lan),
            (tailnet, hylla_settings::Route::Tailscale),
        ]));
        let app = routed_app();
        let host = Host::declared_on(db.clone(), utf8(dir.path()), app.clone(), networks.clone());
        host.start().await.expect("the host starts");
        Routed {
            host: Arc::new(host),
            db,
            lan,
            tailnet,
            networks,
            app,
            dir,
        }
    }

    async fn listening_at(addr: std::net::SocketAddr) -> bool {
        tokio::net::TcpStream::connect(addr).await.is_ok()
    }

    /// Polls: a listener let go of is closed asynchronously.
    async fn settles_at(addr: std::net::SocketAddr, want: bool) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if listening_at(addr).await == want {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        false
    }

    /// Which of the two networks are listened on, once both have settled.
    async fn bound(r: &Routed, want: (bool, bool)) -> (bool, bool) {
        let settled = |addr, want| async move {
            if settles_at(addr, want).await {
                want
            } else {
                !want
            }
        };
        (
            settled(r.lan, want.0).await,
            settled(r.tailnet, want.1).await,
        )
    }

    fn desktop_key(view: &PairingView) -> [u8; 32] {
        let PairingView::On { link, .. } = view else {
            panic!("the server is off: {view:?}");
        };
        *hylla_remote_link::link::PairingLink::parse(link)
            .expect("v2")
            .desktop_key()
    }

    /// The one paired device's id, and the key it proved.
    async fn pair_one(r: &Routed) -> (String, hylla_remote_link::handshake::StaticKeypair) {
        let before: Vec<String> = device_routes(&r.host.view().await.expect("a view"))
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let phone = paired_phone(&r.host).await;
        let key = phone.key.clone();
        drop(phone);
        let id = device_routes(&r.host.view().await.expect("a view"))
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| !before.contains(id))
            .expect("the new device");
        (id, key)
    }

    async fn set_device_routes(r: &Routed, id: &str, routes: &[hylla_settings::Route]) {
        let mut row = r.db.phone_link_routes().await.expect("read").expect("row");
        row.devices.insert(id.to_owned(), routes.to_vec());
        r.host
            .save_routes(row)
            .await
            .map_err(|e| e.errors)
            .expect("the routes save");
    }

    /// How a RESUME to `at` ended: admitted (SESSIONS first), or the close.
    async fn resume_at(
        at: std::net::SocketAddr,
        desktop: &[u8; 32],
        key: &hylla_remote_link::handshake::StaticKeypair,
    ) -> Result<remote::testing::Phone, remote::testing::Ended> {
        let mut phone = remote::testing::Phone::try_resume(at, desktop, key.clone(), "/ws").await?;
        match tokio::time::timeout(Duration::from_secs(10), phone.recv()).await {
            Ok(Ok(first)) if first.first() == Some(&0x03) => Ok(phone),
            Ok(Ok(other)) => panic!("admitted without SESSIONS: {other:?}"),
            Ok(Err(ended)) => Err(ended),
            Err(_) => Err((0, "nothing within 10 s".to_owned())),
        }
    }

    /// The ruling: a network is listened on only while a paired device uses
    /// it or a pairing code is on screen for the next pairing's networks, the
    /// declared listen no exception. On at launch with no device listens on
    /// nothing; minting a code is not showing one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_network_is_listened_on_only_while_a_device_or_a_shown_code_uses_it() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::{Lan, Tailscale};
        let r = routed_host().await;
        let at_launch = bound(&r, (false, false)).await;
        r.host.view().await.expect("a code is minted");
        let minted = bound(&r, (false, false)).await;
        r.host
            .set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let shown = bound(&r, (true, true)).await;
        r.host
            .set_offering(PANEL, false)
            .await
            .expect("the code goes");
        let hidden = bound(&r, (false, false)).await;

        let (id, _key) = pair_one(&r).await;
        let paired_both = bound(&r, (true, true)).await;
        set_device_routes(&r, &id, &[Tailscale]).await;
        let tailnet_only = bound(&r, (false, true)).await;
        set_device_routes(&r, &id, &[Lan]).await;
        let lan_only = bound(&r, (true, false)).await;
        r.host.revoke_device(&id).await.expect("revoked");
        let unpaired = bound(&r, (false, false)).await;

        assert_eq!(
            [
                at_launch,
                minted,
                shown,
                hidden,
                paired_both,
                tailnet_only,
                lan_only,
                unpaired
            ],
            [
                (false, false),
                (false, false),
                (true, true),
                (false, false),
                (true, true),
                (false, true),
                (true, false),
                (false, false),
            ]
        );
    }

    /// The ruling: a device is admitted only on the networks it chose. Dialled
    /// on another, it gets exactly the refusal an unpaired stranger gets, and
    /// the desktop logs a typed reason naming the device and the network.
    /// Both directions, and a pairing held to the next pairing's networks.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_device_is_admitted_only_on_its_own_networks_and_refused_uniformly_elsewhere() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::{Lan, Tailscale};
        remote::log_capture::install();
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let view = r.host.view().await.expect("a view");
        let desktop = desktop_key(&view);
        let stranger =
            hylla_remote_link::handshake::StaticKeypair::generate().expect("an unpaired key");
        // A code on screen keeps both networks open, so each refusal is the
        // route check's and never a closed port.
        r.host
            .set_offering(PANEL, true)
            .await
            .expect("the code shows");

        set_device_routes(&r, &id, &[Tailscale]).await;
        let tailnet_ok = resume_at(r.tailnet, &desktop, &key).await.map(drop);
        let lan_refused = resume_at(r.lan, &desktop, &key).await.map(drop);
        let stranger_refused = resume_at(r.lan, &desktop, &stranger).await.map(drop);
        let typed_lan = r
            .app
            .state::<phone_link::RouteBook>()
            .admits(r.lan, Some(&id));

        set_device_routes(&r, &id, &[Lan]).await;
        let lan_ok = resume_at(r.lan, &desktop, &key).await.map(drop);
        let tailnet_refused = resume_at(r.tailnet, &desktop, &key).await.map(drop);
        let typed_tailnet = r
            .app
            .state::<phone_link::RouteBook>()
            .admits(r.tailnet, Some(&id));
        let logged = remote::log_capture::take_containing(&format!("device {id}"));

        // The next pairing offers the home network only: a scan reaching the
        // tailnet, still open for this device's own use, is refused.
        set_device_routes(&r, &id, &[Tailscale]).await;
        let mut next = r.db.phone_link_routes().await.expect("read").expect("row");
        next.next = vec![Lan];
        r.host
            .save_routes(next)
            .await
            .map_err(|e| e.errors)
            .expect("saved");
        let PairingView::On { link, .. } = r.host.view().await.expect("a view") else {
            panic!("off");
        };
        let shown = hylla_remote_link::link::PairingLink::parse(&link).expect("v2");
        let via = |addr| {
            hylla_remote_link::link::PairingLink::new(
                addr,
                *shown.desktop_key(),
                shown.secret().clone(),
                shown.handshake_timeout(),
            )
            .expect("a link")
        };
        let new_key = || hylla_remote_link::handshake::StaticKeypair::generate().expect("key");
        let pair_tailnet = remote::testing::Phone::try_ask(&via(r.tailnet), new_key(), "/ws")
            .await
            .map(drop);
        let pair_lan = remote::testing::Phone::try_ask(&via(r.lan), new_key(), "/ws")
            .await
            .map(drop);

        let uniform = Err((4000, "rejected".to_owned()));
        assert_eq!(
            (
                tailnet_ok,
                lan_refused,
                stranger_refused.clone(),
                lan_ok,
                tailnet_refused,
                pair_tailnet,
                pair_lan,
            ),
            (
                Ok(()),
                uniform.clone(),
                uniform.clone(),
                Ok(()),
                uniform.clone(),
                uniform,
                Ok(()),
            )
        );
        assert_eq!(
            (typed_lan, typed_tailnet),
            (
                Err(phone_link::OffRoute::NotChosen {
                    device: Some(id.clone()),
                    route: Lan,
                    arrived: r.lan
                }),
                Err(phone_link::OffRoute::NotChosen {
                    device: Some(id.clone()),
                    route: Tailscale,
                    arrived: r.tailnet
                }),
            )
        );
        let says = |addr: std::net::SocketAddr| {
            logged.iter().any(|l| {
                l.starts_with("WARN") && l.contains("off route") && l.contains(&addr.to_string())
            })
        };
        assert_eq!((says(r.lan), says(r.tailnet)), (true, true), "{logged:#?}");
    }

    /// A route taken away while a phone is on it: the phone is told to dial
    /// again (never refused), and lands on the network it still uses. Its
    /// pairing and the routes row stand.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_route_taken_away_mid_link_sends_the_phone_to_one_it_still_uses() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::Tailscale;
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let mut on_lan = resume_at(r.lan, &desktop, &key)
            .await
            .expect("admitted on the LAN");

        set_device_routes(&r, &id, &[Tailscale]).await;
        let ended = closed_within(&mut on_lan, CLOSE_BOUND).await;
        let moved = resume_at(r.tailnet, &desktop, &key).await.map(drop);
        let row = r.db.phone_link_routes().await.expect("read").expect("row");

        assert_eq!(
            (
                ended,
                moved,
                row.devices.get(&id).cloned(),
                r.host.view().await.map(|v| device_routes(&v).len()).ok()
            ),
            (
                Some((4010, "desktop_restarting".to_owned())),
                Ok(()),
                Some(vec![Tailscale]),
                Some(1)
            )
        );
    }

    /// A network that drops out and comes back: the desktop stops listening
    /// on it, sends the phone on it to dial again, serves the other, and
    /// opens it again when it returns. Nothing paired or saved is lost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_network_that_drops_and_returns_is_closed_then_served_again_with_nothing_lost() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::{Lan, Tailscale};
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let mut on_lan = resume_at(r.lan, &desktop, &key)
            .await
            .expect("admitted on the LAN");
        let routes_before = r.db.phone_link_routes().await.expect("read");
        let link_before = r.db.phone_link().await.expect("read");

        r.networks
            .lock()
            .expect("networks")
            .retain(|(_, route)| *route != Lan);
        r.host.reconcile().await.expect("the drop is seen");
        let notice = r
            .host
            .settings_view()
            .await
            .expect("read settings")
            .address_loss;
        assert!(notice.is_some_and(|loss| loss.address == r.lan && loss.tailscale));
        let dropped = (
            closed_within(&mut on_lan, CLOSE_BOUND).await,
            bound(&r, (false, true)).await,
            resume_at(r.tailnet, &desktop, &key).await.map(drop),
        );

        r.networks.lock().expect("networks").insert(0, (r.lan, Lan));
        r.host.reconcile().await.expect("the return is seen");
        assert!(r
            .host
            .settings_view()
            .await
            .expect("read settings")
            .address_loss
            .is_none());
        let back = (
            bound(&r, (true, true)).await,
            resume_at(r.lan, &desktop, &key).await.map(drop),
        );

        assert_eq!(
            (
                dropped,
                back,
                r.db.phone_link_routes().await.expect("read") == routes_before,
                r.db.phone_link().await.expect("read") == link_before,
                r.host.view().await.map(|v| device_routes(&v)).ok(),
            ),
            (
                (
                    Some((4010, "desktop_restarting".to_owned())),
                    (false, true),
                    Ok(())
                ),
                ((true, true), Ok(())),
                true,
                true,
                Some(vec![(id, vec![Lan, Tailscale])]),
            )
        );
    }

    const REMOVED: (u16, &str) = (4011, "device_removed");

    fn removed() -> remote::testing::Ended {
        (REMOVED.0, REMOVED.1.to_owned())
    }

    /// The ruling: a phone that proved its key and is then unpaired is told so
    /// with its own close — on the link it is on, and on every dial after — so
    /// it stops dialling and asks to pair again. A stranger still gets the
    /// uniform refusal.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unpaired_phone_is_told_it_was_removed_and_a_stranger_still_is_not() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let mut live = resume_at(r.lan, &desktop, &key)
            .await
            .expect("admitted on the LAN");

        r.host.revoke_device(&id).await.expect("unpaired");
        let on_link = closed_within(&mut live, CLOSE_BOUND).await;
        // Unpaired, nothing uses the networks; a code on screen opens them for the dials below.
        r.host
            .set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let redial = resume_at(r.lan, &desktop, &key).await.map(drop);
        let again = resume_at(r.tailnet, &desktop, &key).await.map(drop);
        let stranger = resume_at(
            r.lan,
            &desktop,
            &hylla_remote_link::handshake::StaticKeypair::generate().expect("a key"),
        )
        .await
        .map(drop);
        r.host.set_offering(PANEL, false).await.expect("hidden");

        assert_eq!(
            (on_link, redial, again, stranger),
            (
                Some(removed()),
                Err(removed()),
                Err(removed()),
                Err((4000, "rejected".to_owned())),
            )
        );
    }

    /// The ruling: a device unpaired while it was offline is still told it was
    /// removed after the desktop relaunches, from the record in settings.db
    /// with the time of the unpair; pairing it again drops the record.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_device_unpaired_while_offline_is_told_so_after_a_relaunch_until_it_pairs_again() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let before = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_secs();
        r.host.revoke_device(&id).await.expect("unpaired");
        let hex: String = key.public().iter().map(|b| format!("{b:02x}")).collect();
        let at =
            r.db.removed_devices()
                .await
                .expect("read")
                .and_then(|row| row.removed.get(&hex).copied());
        let Routed {
            host,
            db,
            lan,
            networks,
            dir,
            ..
        } = r;
        // The relaunch: a new app, so nothing unpaired is remembered but the record.
        drop(host);
        let again = Host::declared_on(db.clone(), utf8(dir.path()), routed_app(), networks);
        again.start().await.expect("the host starts again");
        let PairingView::On { link, .. } = again.view().await.expect("a view") else {
            panic!("off");
        };
        again
            .set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let told = resume_at(lan, &desktop, &key).await.map(drop);
        let link = hylla_remote_link::link::PairingLink::parse(&link).expect("a v2 link");
        let repaired = remote::testing::Phone::try_pair(&link, key.clone(), "/ws")
            .await
            .map(drop);
        again.view().await.expect("a view");
        let kept = db.removed_devices().await.expect("read");
        again
            .set_offering(PANEL, false)
            .await
            .expect("the code goes");

        assert_eq!(
            (
                at.is_some_and(|at| at >= before),
                told,
                repaired,
                kept.map(|row| row.removed),
            ),
            (true, Err(removed()), Ok(()), Some(Default::default()))
        );
    }

    /// The ruling: a minted code pairs only while some window shows it. With a
    /// device keeping the networks open, a scan of the very code the panel holds
    /// is refused uniformly before it is shown and after it goes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pairing_code_pairs_only_while_a_window_shows_it() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let _device = pair_one(&r).await;
        let PairingView::On { link, .. } = r.host.view().await.expect("a code") else {
            panic!("off");
        };
        let code = hylla_remote_link::link::PairingLink::parse(&link).expect("v2");
        let via_lan = hylla_remote_link::link::PairingLink::new(
            r.lan,
            *code.desktop_key(),
            code.secret().clone(),
            code.handshake_timeout(),
        )
        .expect("a link");
        let ask = || async {
            let key = hylla_remote_link::handshake::StaticKeypair::generate().expect("a key");
            remote::testing::Phone::try_ask(&via_lan, key, "/ws")
                .await
                .map(drop)
        };

        let unshown = ask().await;
        r.host.set_offering(PANEL, true).await.expect("shown");
        let shown = ask().await;
        r.host.set_offering(PANEL, false).await.expect("hidden");
        let hidden = ask().await;

        let uniform = Err((4000, "rejected".to_owned()));
        assert_eq!((unshown, shown, hidden), (uniform.clone(), Ok(()), uniform));
    }

    /// Polls for at most `bound`: a listener let go of is closed asynchronously.
    async fn settles_within(addr: std::net::SocketAddr, want: bool, bound: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + bound;
        while tokio::time::Instant::now() < deadline {
            if listening_at(addr).await == want {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    /// The ruling: a network gained or lost on the desktop is acted on within
    /// the declared network check, with nothing else to prompt it — no expiry
    /// recheck (an hour here), no save, no code shown. Both directions, and the
    /// declared value is what bounds it: declared long, the same drop goes
    /// unseen for as long.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_network_gained_or_lost_is_served_within_the_declared_network_check() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::Lan;
        let r = routed_host().await;
        let declare = |ms: u64| {
            let db = r.db.clone();
            async move {
                db.setting_set(
                    hylla_settings::PHONE_LINK_NETWORK_CHECK_KEY,
                    &serde_json::json!({ "every_ms": ms }),
                )
                .await
                .expect("declared");
            }
        };
        declare(100).await;
        let _device = pair_one(&r).await;
        let both = bound(&r, (true, true)).await;
        let watcher = watching(&r.host);
        // The watcher's first pass looks the networks up; the change comes after it.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = std::time::Instant::now();
        r.networks
            .lock()
            .expect("networks")
            .retain(|(_, route)| *route != Lan);
        let dropped = settles_within(r.lan, false, Duration::from_millis(1500)).await;
        let drop_took = started.elapsed();
        let started = std::time::Instant::now();
        r.networks.lock().expect("networks").insert(0, (r.lan, Lan));
        let back = settles_within(r.lan, true, Duration::from_millis(1500)).await;
        let back_took = started.elapsed();
        watcher.abort();
        eprintln!("MEASURED network lost to closed: {drop_took:?}; gained to open: {back_took:?}");

        declare(60_000).await;
        let watcher = watching(&r.host);
        tokio::time::sleep(Duration::from_millis(300)).await;
        r.networks
            .lock()
            .expect("networks")
            .retain(|(_, route)| *route != Lan);
        let unseen = !settles_within(r.lan, false, Duration::from_millis(1500)).await;
        watcher.abort();

        assert_eq!(
            (both, dropped, back, unseen),
            ((true, true), true, true, true)
        );
    }

    /// The ruling: the network check is changed in Settings › Pairing. A
    /// missing row is named, never filled in; 0 is refused with nothing
    /// written; a save reaches the running watcher at once, with no relaunch.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_network_check_is_shown_and_saved_from_settings_and_a_save_is_served_at_once() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::Lan;
        let r = routed_host().await;
        let missing = r.host.network_check_view().await.map_err(|e| e.errors);
        let zero = r
            .host
            .save_network_check(0)
            .await
            .map(|v| v.every_ms)
            .map_err(|e| e.errors);
        let still_missing = r.db.network_check().await.expect("read");
        r.host
            .save_network_check(60_000)
            .await
            .map_err(|e| e.errors)
            .expect("saved");
        let _device = pair_one(&r).await;
        let both = bound(&r, (true, true)).await;
        let watcher = watching(&r.host);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let saved = r
            .host
            .save_network_check(100)
            .await
            .map(|v| (v.every_ms, v.problem))
            .map_err(|e| e.errors);
        tokio::time::sleep(Duration::from_millis(300)).await;
        r.networks
            .lock()
            .expect("networks")
            .retain(|(_, route)| *route != Lan);
        let dropped = settles_within(r.lan, false, Duration::from_millis(1500)).await;
        watcher.abort();

        let missing = missing.expect("a view");
        assert_eq!(
            (
                missing.every_ms,
                missing.shipped_ms,
                missing.problem.as_deref().map(|p| p.lines().next()),
                zero,
                still_missing,
                both,
                saved,
                dropped,
            ),
            (
                None,
                1000,
                Some(Some(
                    "The network check is missing, so a network change is seen late."
                )),
                Err(vec![
                    "Check every: 0 ms would never look. Use 1 or more.".to_owned()
                ]),
                None,
                (true, true),
                Ok((Some(100), None)),
                true,
            )
        );
    }

    /// The ruling: a network check set over MCP — the same row written from
    /// outside this app, with nothing to wake the watcher — is served as an
    /// in-app save is, within the row re-read, with no relaunch.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_network_check_set_over_mcp_is_served_without_a_relaunch() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::Route::Lan;
        let r = routed_host().await;
        let declare = |ms: u64| {
            let db = r.db.clone();
            async move {
                db.network_check_set(hylla_settings::NetworkCheck {
                    every_ms: std::num::NonZeroU64::new(ms).expect("not 0"),
                })
                .await
                .expect("declared");
            }
        };
        declare(60_000).await;
        let _device = pair_one(&r).await;
        let both = bound(&r, (true, true)).await;
        let watcher = watching(&r.host);
        tokio::time::sleep(Duration::from_millis(300)).await;
        // What hylla_admin_phone_link_network_check_set writes, from its own process.
        declare(100).await;
        // The shipped row re-read is 1000 ms.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        r.networks
            .lock()
            .expect("networks")
            .retain(|(_, route)| *route != Lan);
        let dropped = settles_within(r.lan, false, Duration::from_millis(1500)).await;
        watcher.abort();

        assert_eq!((both, dropped), ((true, true), true));
    }

    /// The ruling: a device the desktop unpairs by itself, for failed proofs,
    /// is written down at once with nothing else to prompt it — no expiry
    /// recheck (an hour here), no save, no code shown — so a relaunch right
    /// after still tells it it was removed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_device_the_desktop_unpairs_by_itself_is_saved_before_a_relaunch() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let (_, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let watcher = watching(&r.host);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let failures =
            r.db.phone_link()
                .await
                .expect("read")
                .expect("row")
                .tuning
                .failed_auths_before_revoke;
        for _ in 0..failures {
            remote::testing::resume_then_bad_confirm(r.lan, "/ws", &key, &desktop).await;
        }
        let hex: String = key.public().iter().map(|b| format!("{b:02x}")).collect();
        let deadline = tokio::time::Instant::now() + CLOSE_BOUND;
        let mut saved = false;
        while !saved && tokio::time::Instant::now() < deadline {
            saved =
                r.db.removed_devices()
                    .await
                    .expect("read")
                    .is_some_and(|row| row.removed.contains_key(&hex));
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        watcher.abort();
        let Routed {
            host,
            db,
            lan,
            networks,
            dir,
            ..
        } = r;
        // The relaunch: a new app, so nothing unpaired is remembered but the record.
        drop(host);
        let again = Host::declared_on(db, utf8(dir.path()), routed_app(), networks);
        again.start().await.expect("the host starts again");
        again.view().await.expect("a view");
        again
            .set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let told = resume_at(lan, &desktop, &key).await.map(drop);
        again
            .set_offering(PANEL, false)
            .await
            .expect("the code goes");

        assert_eq!((saved, told), (true, Err(removed())));
    }

    /// The ruling: a record of removed devices that cannot be read is shown in
    /// Settings › Pairing, headline first, never only logged; once it reads
    /// again, the line goes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_corrupt_removed_record_is_shown_in_settings_until_it_reads() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let problem = |view: PairingView| match view {
            PairingView::On {
                removed_problem, ..
            } => removed_problem,
            PairingView::Off => panic!("off"),
        };
        let clean = problem(r.host.view().await.expect("a view"));
        r.db.setting_set(
            hylla_settings::PHONE_LINK_REMOVED_KEY,
            &serde_json::json!({ "removed": { "not-a-key": 1 } }),
        )
        .await
        .expect("written");
        let corrupt = problem(r.host.view().await.expect("a view"));
        r.db.setting_set(
            hylla_settings::PHONE_LINK_REMOVED_KEY,
            &serde_json::json!({ "removed": {} }),
        )
        .await
        .expect("written");
        let repaired = problem(r.host.view().await.expect("a view"));

        assert_eq!(
            (
                clean,
                corrupt.as_deref().and_then(|p| p.lines().next()),
                corrupt
                    .as_deref()
                    .is_some_and(|p| p.contains("phone_link_removed")),
                repaired,
            ),
            (None, Some(REMOVED_UNREAD), true, None)
        );
    }

    /// A page reloaded or navigated away, or its window closed, runs no
    /// unmount, so it never says its code went: the app's own hooks forget it,
    /// and the next pairing's networks close. A code another window still
    /// shows keeps them open.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_that_goes_without_unmounting_closes_its_codes_networks() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let lan: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().expect("addr");
        let db = SettingsDb::open_in_memory().await.expect("settings.db");
        db.phone_link_set(&link(true, port, 3600))
            .await
            .expect("row");
        db.seed_default_phone_link_routes().await.expect("routes");
        let app = routed_app();
        let networks = Arc::new(std::sync::Mutex::new(vec![(
            lan,
            hylla_settings::Route::Lan,
        )]));
        let host = Host::declared_on(db, utf8(dir.path()), app.clone(), networks);
        host.start().await.expect("the host starts");
        app.manage(host);
        app.manage(pair_approval::PairingPanels::default());
        let host = app.state::<Host>();

        host.set_offering(PANEL, true).await.expect("shown");
        host.set_offering("main", true).await.expect("shown");
        let both = settles_at(lan, true).await;
        forget_pairing_page(&app, PANEL);
        let one_left = !settles_at(lan, false).await;
        forget_pairing_page(&app, "main");
        let none_left = settles_at(lan, false).await;

        assert_eq!((both, one_left, none_left), (true, true, true));
    }

    /// Careless use: pairing and unpairing over and over, and the code shown
    /// and hidden from two windows at once. When it settles, nothing a device
    /// does not use is listened on, no row is left for a device that is gone,
    /// and the link row is untouched.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pair_and_unpair_spam_and_code_toggling_settle_with_nothing_left_open() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let link_before = r.db.phone_link().await.expect("read");
        for _ in 0..4 {
            let (id, _) = pair_one(&r).await;
            r.host.revoke_device(&id).await.expect("revoked");
        }
        let toggles = (0..24).map(|i| {
            let host = r.host.clone();
            tokio::spawn(async move {
                let label = if i % 2 == 0 { PANEL } else { "main" };
                host.set_offering(label, i % 3 != 0).await
            })
        });
        for toggle in toggles.collect::<Vec<_>>() {
            toggle.await.expect("joined").expect("toggled");
        }
        r.host.set_offering(PANEL, false).await.expect("hidden");
        r.host.set_offering("main", false).await.expect("hidden");
        let settled = bound(&r, (false, false)).await;
        let (kept, _) = pair_one(&r).await;

        let row = r.db.phone_link_routes().await.expect("read").expect("row");
        assert_eq!(
            (
                settled,
                row.devices.keys().cloned().collect::<Vec<_>>(),
                bound(&r, (true, true)).await,
                r.db.phone_link().await.expect("read") == link_before,
            ),
            ((false, false), vec![kept], (true, true), true)
        );
    }

    /// The desktop going away while a phone is mid-dial (held by a pause, so
    /// the dial is certainly in flight), then starting again on the same
    /// data: the dial ends, the phone's next dial is admitted, and the
    /// pairing and every settings row are as they were.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_desktop_relaunched_mid_dial_admits_the_phone_again_with_its_data_intact() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let routes_before = r.db.phone_link_routes().await.expect("read");
        let link_before = r.db.phone_link().await.expect("read");
        r.host.set_paused(true).await.expect("paused");
        let dial = tokio::spawn({
            let key = key.clone();
            let lan = r.lan;
            async move { resume_at(lan, &desktop, &key).await.map(drop) }
        });
        tokio::time::sleep(Duration::from_millis(400)).await;
        let Routed {
            host,
            db,
            lan,
            networks,
            app,
            dir,
            ..
        } = r;
        // The relaunch: the running host goes, a new one starts on the same data.
        drop(host);
        let cut = dial.await.expect("the dial ends");
        let again = Host::declared_on(db.clone(), utf8(dir.path()), app, networks);
        again.start().await.expect("the host starts again");
        let relaunched = Arc::new(again);
        let admitted = resume_at(lan, &desktop, &key).await.map(drop);

        assert_eq!(
            (
                cut.is_err(),
                admitted,
                db.phone_link_routes().await.expect("read") == routes_before,
                db.phone_link().await.expect("read") == link_before,
                relaunched
                    .view()
                    .await
                    .map(|v| device_routes(&v)
                        .into_iter()
                        .map(|(d, _)| d)
                        .collect::<Vec<_>>())
                    .ok(),
            ),
            (true, Ok(()), true, true, Some(vec![id]))
        );
    }

    /// The pause, proved by what the desktop did: a key-proven phone dialling a
    /// paused desktop is held until the park bound runs out and told "paused";
    /// dialling again at once, as the phone does, it is held again, so one dial
    /// is always waiting. Resume lets the waiting dial in by itself, before the
    /// bound; unpairing ends the waiting dial by telling the phone it was
    /// removed, which the phone's paused loop does not redial.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_paused_desktop_holds_each_redial_for_the_park_bound_until_resume_or_unpair() {
        let _fresh = crate::modules::remote::testing::fresh();
        let r = routed_host().await;
        let (id, key) = pair_one(&r).await;
        let desktop = desktop_key(&r.host.view().await.expect("a view"));
        let mut seen = r.host.park_seen().await;
        let saw = |seen: &remote::testing::ParkBook| seen.latest(key.public());
        r.host.set_paused(true).await.expect("paused");
        let dial = || {
            let key = key.clone();
            let lan = r.lan;
            tokio::spawn(async move { resume_at(lan, &desktop, &key).await.map(drop) })
        };
        // Each cycle is seen waiting before its own end is read, so the record the cycle
        // before left can never stand in for this one's.
        let mut cycles = Vec::new();
        for _ in 0..2 {
            let started = std::time::Instant::now();
            let mut redial = dial();
            remote::testing::held_by_the_pause(&mut seen, key.public(), &mut redial).await;
            let outcome = redial.await.expect("joined");
            cycles.push((outcome, saw(&seen), started.elapsed()));
        }
        let mut waiting = dial();
        remote::testing::held_by_the_pause(&mut seen, key.public(), &mut waiting).await;
        r.host.set_paused(false).await.expect("resumed");
        let on_resume = waiting.await.expect("joined");
        let let_in = saw(&seen);

        r.host.set_paused(true).await.expect("paused again");
        let mut held = dial();
        remote::testing::held_by_the_pause(&mut seen, key.public(), &mut held).await;
        r.host.revoke_device(&id).await.expect("unpaired");
        let on_unpair = held.await.expect("joined");
        let unpaired = saw(&seen);

        // Each redial, seen waiting, ran its hold to the bound before the next; the waiting
        // dial was let in by the Resume and the held one ended by the unpair.
        let paused = Err((4006, "desktop_paused".to_owned()));
        let to_the_bound = Some(remote::ParkSeen::HeldToTheBound);
        assert_eq!(
            (
                cycles
                    .iter()
                    .map(|(o, s, _)| (o.clone(), *s))
                    .collect::<Vec<_>>(),
                (on_resume, let_in),
                (on_unpair, unpaired),
            ),
            (
                vec![(paused.clone(), to_the_bound), (paused, to_the_bound)],
                (Ok(()), Some(remote::ParkSeen::LetInByResume)),
                (Err(removed()), Some(remote::ParkSeen::Removed)),
            )
        );
        // The record says the bound's timer ended each hold; only the clock says that timer
        // was set to the park bound. A lower bound, so a loaded host cannot fail it.
        let bound = remote::AUTH_TIMEOUT * 2 / 3;
        assert!(
            cycles.iter().all(|(_, _, took)| *took >= bound),
            "each hold lasts the park bound {bound:?}: {cycles:?}"
        );
    }

    /// How the phone's link ended within `bound`, skipping frames; `None` if
    /// it was still open.
    async fn closed_within(
        phone: &mut remote::testing::Phone,
        bound: Duration,
    ) -> Option<remote::testing::Ended> {
        let deadline = tokio::time::Instant::now() + bound;
        loop {
            match tokio::time::timeout_at(deadline, phone.recv()).await {
                Ok(Ok(_frame)) => {}
                Ok(Err(ended)) => return Some(ended),
                Err(_) => return None,
            }
        }
    }

    fn rejected() -> Option<remote::testing::Ended> {
        Some((4000, "rejected".to_owned()))
    }

    /// Well-formed JSON no save could have written: every bound is missing.
    async fn write_unreadable_row(db: &SettingsDb) {
        db.setting_set(PHONE_LINK_KEY, &serde_json::json!({ "enabled": true }))
            .await
            .expect("the raw row is written");
    }

    const CLOSE_BOUND: Duration = Duration::from_secs(3);

    /// How long a change made outside the app may take when the row falls back
    /// to the shipped re-read (1000 ms), with room for a loaded host.
    const SHIPPED_REREAD_BOUND: Duration = Duration::from_secs(5);

    /// The shipped `storage.write.*` budget: 8 attempts, 10 ms doubling to a
    /// 500 ms cap — about 1.1 s of backoff.
    fn shipped_lock_budget() -> hylla_settings::OpenLockBudget {
        hylla_settings::OpenLockBudget::new(
            std::num::NonZeroU32::new(8).expect("nonzero"),
            Duration::from_millis(10),
            Duration::from_millis(500),
        )
    }

    /// A host over an on-disk settings.db opened as the app opens it, and the
    /// file's path for a second, outside handle.
    async fn disk_host(dir: &Path, row: Option<&PhoneLink>) -> (Arc<Host>, camino::Utf8PathBuf) {
        let path = utf8(&dir.join("settings.db"));
        let db = SettingsDb::open_with_lock_budget(&path, shipped_lock_budget())
            .await
            .expect("settings.db");
        if let Some(row) = row {
            db.phone_link_set(row).await.expect("a valid row");
        }
        (host_on(db, dir).await, path)
    }

    /// [`disk_host`] on a settings.db left in the rollback journal. WAL readers
    /// do not block on a rival's lock; this path is reached by any lock error,
    /// so the test forces one.
    async fn rollback_journal_disk_host(
        dir: &Path,
        row: &PhoneLink,
    ) -> (Arc<Host>, camino::Utf8PathBuf) {
        let path = utf8(&dir.join("settings.db"));
        let db = SettingsDb::open_rollback_journal_with_lock_budget(&path, shipped_lock_budget())
            .await
            .expect("settings.db");
        db.phone_link_set(row).await.expect("a valid row");
        (host_on(db, dir).await, path)
    }

    fn watching(host: &Arc<Host>) -> tokio::task::JoinHandle<()> {
        let host = host.clone();
        tokio::spawn(async move { watch_expiry(&host, |_| {}).await })
    }

    /// Holds SQLite's EXCLUSIVE lock on `path` for `held`, as another writer
    /// would; readers are refused for the whole span.
    async fn hold_exclusive(path: &camino::Utf8Path, held: Duration) {
        let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw open");
        // The driver's own lock wait would park this runtime thread; the loop
        // below is the wait, and it yields between tries.
        conn.busy_timeout(Duration::ZERO).expect("no lock wait");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Err(e) = conn.execute_batch("BEGIN EXCLUSIVE") {
            assert!(tokio::time::Instant::now() < deadline, "no lock: {e}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(held).await;
        conn.execute_batch("COMMIT").expect("release");
    }

    /// The ids of the phones holding an Apple push token.
    async fn push_registered(db: &SettingsDb) -> Vec<String> {
        db.apns_devices()
            .await
            .expect("the tokens read")
            .into_iter()
            .map(|d| d.device_id)
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unpairing_a_phone_forgets_its_push_token_and_keeps_the_paired_ones() {
        let _fresh = crate::modules::remote::testing::fresh();
        use hylla_settings::ApnsEnvironment;
        let dir = tempfile::tempdir().expect("a temp dir");
        let (host, db) = host(dir.path(), Some(&link(true, free_port(), 3600))).await;
        let _a = paired_phone(&host).await;
        let _b = paired_phone(&host).await;
        let Ok(PairingView::On { devices, .. }) = host.view().await else {
            panic!("the link is not on");
        };
        let mut ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
        ids.sort();
        for (id, hex) in ids.iter().zip(["a", "b"]) {
            db.apns_device_set(id, &hex.repeat(64), ApnsEnvironment::Sandbox, None)
                .await
                .expect("a token");
        }
        db.apns_device_set(
            "never-paired",
            &"c".repeat(64),
            ApnsEnvironment::Production,
            None,
        )
        .await
        .expect("a stray token");

        host.view().await.expect("a reconcile");
        let after_view = push_registered(&db).await;
        host.revoke_device(&ids[0]).await.expect("a revoke");
        let after_revoke = push_registered(&db).await;
        host.rotate().await.expect("a rotation");
        let after_rotate = push_registered(&db).await;

        assert_eq!(
            (ids.len(), after_view, after_revoke, after_rotate),
            (2, ids.clone(), vec![ids[1].clone()], Vec::<String>::new())
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_brief_lock_on_settings_leaves_a_connected_phone_attached() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, path) = rollback_journal_disk_host(dir.path(), &polled(true, port, 50)).await;
        let watcher = watching(&host);
        let mut phone = paired_phone(&host).await;

        hold_exclusive(&path, Duration::from_millis(300)).await;
        let ended = closed_within(&mut phone, Duration::from_millis(1500)).await;
        let fault = host.fault();
        watcher.abort();

        assert_eq!((ended, fault, listening(port).await), (None, None, true));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lock_past_the_budget_takes_the_link_down_and_says_it_retries() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, path) = rollback_journal_disk_host(dir.path(), &polled(true, port, 50)).await;
        let watcher = watching(&host);
        let mut phone = paired_phone(&host).await;

        let holder = tokio::spawn(async move {
            hold_exclusive(&path, Duration::from_secs(8)).await;
        });
        let ended = closed_within(&mut phone, Duration::from_secs(6)).await;
        let fault = host.fault().unwrap_or_default();
        holder.abort();
        watcher.abort();

        assert_eq!(
            (
                ended,
                fault.contains("busy or disk error") && fault.contains("retries on its own"),
                fault.contains("save it again"),
            ),
            (rejected(), true, false),
            "{fault}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_raw_zero_re_read_still_sees_a_repair_made_outside_the_app() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let path = utf8(&dir.path().join("settings.db"));
        let db = SettingsDb::open(&path).await.expect("settings.db");
        let zero = polled(false, port, 0);
        db.setting_set(PHONE_LINK_KEY, &serde_json::to_value(&zero).expect("json"))
            .await
            .expect("a raw zero row");
        let host = host_on(db, dir.path()).await;
        // A code on screen is what makes the link listen at all.
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let watcher = watching(&host);

        let outside = SettingsDb::open(&path).await.expect("a second handle");
        outside
            .phone_link_set(&polled(true, port, 100))
            .await
            .expect("the repair");
        let on = becomes_within(port, true, SHIPPED_REREAD_BOUND).await;
        watcher.abort();

        assert!(on, "the repair was not picked up");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unreadable_row_repaired_outside_the_app_brings_the_link_back() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, path) = disk_host(dir.path(), Some(&polled(true, port, 100))).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let watcher = watching(&host);
        let outside = SettingsDb::open(&path).await.expect("a second handle");

        write_unreadable_row(&outside).await;
        let down = becomes_within(port, false, CLOSE_BOUND).await;
        outside
            .phone_link_set(&polled(true, port, 100))
            .await
            .expect("the repair");
        let back = becomes_within(port, true, SHIPPED_REREAD_BOUND).await;
        watcher.abort();

        assert_eq!((down, back), (true, true));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn with_no_row_a_link_turned_on_outside_the_app_is_served() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, path) = disk_host(dir.path(), None).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let watcher = watching(&host);

        SettingsDb::open(&path)
            .await
            .expect("a second handle")
            .phone_link_set(&polled(true, port, 100))
            .await
            .expect("on");
        let on = becomes_within(port, true, SHIPPED_REREAD_BOUND).await;
        watcher.abort();

        assert!(on, "a link turned on with no prior row was not served");
    }

    /// MCP writes from another process, so the write here comes through a
    /// second handle on the same file, never the host's own path.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn off_written_outside_the_app_closes_a_connected_phone_within_the_row_re_read() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = utf8(&dir.path().join("settings.db"));
        let port = free_port();
        let db = SettingsDb::open(&path).await.expect("settings.db");
        db.phone_link_set(&polled(true, port, 100))
            .await
            .expect("on");
        let host = host_on(db, dir.path()).await;
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move { watch_expiry(&host, |_| {}).await })
        };
        let mut phone = paired_phone(&host).await;

        let outside = SettingsDb::open(&path).await.expect("a second handle");
        outside
            .phone_link_set(&polled(false, port, 100))
            .await
            .expect("off");
        let ended = closed_within(&mut phone, CLOSE_BOUND).await;
        let released = becomes(port, false).await;
        watcher.abort();

        assert_eq!((ended, released), (rejected(), true));
    }

    /// Allowing the whole app saves the settings right after the owner lets a
    /// phone in. The listener restarts under it; the phone is still paired, so
    /// it is told to dial again, never that it was refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saving_with_the_link_on_tells_a_connected_phone_to_dial_again() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), Some(&link(true, port, 3600))).await;
        let mut phone = paired_phone(&host).await;

        host.save_settings(link(true, port, 7200))
            .await
            .expect("saved");
        let ended = closed_within(&mut phone, CLOSE_BOUND).await;

        assert_eq!(
            (ended, state(&host.view().await)),
            (
                Some((4010, "desktop_restarting".to_owned())),
                "on".to_owned()
            )
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saving_off_in_the_app_closes_a_connected_phone() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), Some(&link(true, port, 3600))).await;
        let mut phone = paired_phone(&host).await;

        host.save_settings(link(false, port, 3600))
            .await
            .expect("saved");
        let ended = closed_within(&mut phone, CLOSE_BOUND).await;

        assert_eq!(
            (ended, state(&host.view().await)),
            (rejected(), "off".to_owned())
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unreadable_row_takes_the_running_link_down_and_names_the_row() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, db) = host(dir.path(), Some(&polled(true, port, 100))).await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move {
                watch_expiry(&host, move |fault| {
                    tx.send(fault).expect("the test still listens");
                })
                .await
            })
        };
        let mut phone = paired_phone(&host).await;

        write_unreadable_row(&db).await;
        let ended = closed_within(&mut phone, CLOSE_BOUND).await;
        let released = becomes(port, false).await;
        let reported = tokio::time::timeout(CLOSE_BOUND, rx.recv()).await;
        let viewed = state(&host.view().await);
        let held = host.fault();
        watcher.abort();

        let names = |text: &str| {
            text.contains(&format!("`{PHONE_LINK_KEY}`")) && text.contains("Settings > Pairing")
        };
        assert_eq!(
            (
                ended,
                released,
                matches!(&reported, Ok(Some(Some(f))) if names(f)),
                names(&viewed),
                held.as_deref().is_some_and(names),
            ),
            (rejected(), true, true, true, true),
            "reported {reported:?}\nview {viewed}\nheld {held:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_row_unreadable_at_launch_starts_off_with_its_fault_shown_and_a_save_repairs_it() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let db = SettingsDb::open_in_memory().await.expect("settings.db");
        write_unreadable_row(&db).await;

        let host = Host::declared(db.clone(), utf8(dir.path()), remote::mock_app_handle());
        let launched = host.start().await.map_err(|e| e.to_string());
        let fault = host.fault().unwrap_or_default();
        let viewed = state(&host.view().await);
        let panel = host.settings_view().await.map_err(|r| r.errors);
        let panel = panel
            .as_ref()
            .map(|v| (v.settings.is_none(), v.unreadable.clone()));

        host.save_settings(link(true, port, 3600))
            .await
            .expect("the panel's save replaces the bad row");
        let repaired = state(&host.view().await);

        assert_eq!(
            (
                launched,
                fault.contains(PHONE_LINK_KEY),
                viewed.contains(PHONE_LINK_KEY),
                panel,
                repaired,
            ),
            (
                Ok(()),
                true,
                true,
                Ok((true, Some(fault.clone()))),
                "on".to_owned()
            ),
            "fault {fault}\nview {viewed}"
        );
    }

    async fn listening(port: u16) -> bool {
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
    }

    /// Polls, because a dropped server lets go of its socket asynchronously
    /// and a watcher applies an edit on its own clock.
    async fn becomes(port: u16, want: bool) -> bool {
        becomes_within(port, want, Duration::from_secs(15)).await
    }

    async fn becomes_within(port: u16, want: bool, bound: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + bound;
        while tokio::time::Instant::now() < deadline {
            if listening(port).await == want {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    fn state(view: &Result<PairingView, String>) -> String {
        match view {
            Ok(view) => serde_json::to_value(view).expect("json")["state"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            Err(e) => format!("error: {e}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saving_on_and_off_in_settings_binds_and_unbinds_with_no_relaunch() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), Some(&link(false, port, 60))).await;
        let before = (state(&host.view().await), listening(port).await);

        host.save_settings(link(true, port, 60))
            .await
            .expect("saved");
        let on = host.view().await;
        let key = match &on {
            Ok(PairingView::On {
                link, fingerprint, ..
            }) => {
                assert!(
                    link.starts_with(&format!("http://127.0.0.1:{port}/")),
                    "{link}"
                );
                fingerprint.clone()
            }
            other => panic!("not on: {other:?}"),
        };
        // On with no device paired and no code on screen listens nowhere.
        let unused = listening(port).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let bound = becomes(port, true).await;

        host.save_settings(link(false, port, 60))
            .await
            .expect("saved");
        let released = becomes(port, false).await;
        let off = state(&host.view().await);

        host.save_settings(link(true, port, 60))
            .await
            .expect("saved");
        let again = match host.view().await {
            Ok(PairingView::On { fingerprint, .. }) => fingerprint == key,
            other => panic!("not on again: {other:?}"),
        };

        assert_eq!(
            (before, unused, bound, released, off, again),
            (
                ("off".to_owned(), false),
                false,
                true,
                true,
                "off".to_owned(),
                true
            )
        );
    }

    /// The switch reads `settings.enabled` from what the save answers, so the
    /// answer itself must say on, and a reopened panel must read it back. On
    /// is ready, not listening: with no device paired and no code on screen,
    /// nothing is bound, the declared address included. Showing the code binds
    /// it; hiding it lets it go.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_saves_own_answer_says_on_and_nothing_listens_until_a_code_is_shown() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), None).await;

        let on = |v: PhoneLinkSettingsView| (v.settings.map(|s| s.enabled), v.listening, v.problem);
        let answered = host.save_settings(link(true, port, 60)).await.map(on);
        let reopened = host.settings_view().await.map(on);
        // Long enough for a listener that would come up to have come up.
        let unused =
            !becomes_within(port, false, Duration::from_millis(500)).await || listening(port).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let shown = becomes(port, true).await;
        host.set_offering(PANEL, false)
            .await
            .expect("the code goes");
        let hidden = becomes(port, false).await;

        assert_eq!(
            (
                answered.map_err(|r| r.errors),
                reopened.map_err(|r| r.errors),
                unused,
                shown,
                hidden,
            ),
            (
                Ok((Some(true), true, None)),
                Ok((Some(true), true, None)),
                false,
                true,
                true,
            )
        );
    }

    /// The panel's "Allow them" notice is this list and nothing else: empty,
    /// the user is never told a list they wrote leaves a shipped screen
    /// refused on the phone. Empty is right only for a phone that may start
    /// nothing and for the whole app.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_panel_is_told_which_shipped_commands_a_saved_list_leaves_out() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), None).await;
        let full = hylla_settings::shipped_full_app_commands().expect("list");
        let mut fewer = full.clone();
        fewer.retain(|c| c != "hylla_attachment_read" && c != "fs_delete");
        let saved = |commands: Vec<String>| {
            let mut row = link(false, port, 60);
            row.commands = commands;
            row
        };
        let read = || async {
            host.settings_view()
                .await
                .map(|v| v.missing_shipped)
                .map_err(|r| r.errors)
        };

        let no_row = read().await;
        let nothing = host.save_settings(saved(Vec::new())).await;
        let nothing = (nothing.map(|v| v.missing_shipped).ok(), read().await);
        let cut = host.save_settings(saved(fewer)).await;
        // The order the names come in is not what this locks.
        let sort = |mut names: Vec<String>| {
            names.sort();
            names
        };
        let cut = (
            cut.map(|v| sort(v.missing_shipped)).ok(),
            read().await.map(sort),
        );
        let whole = host.save_settings(saved(full)).await;
        let whole = (whole.map(|v| v.missing_shipped).ok(), read().await);

        let none = || Vec::<String>::new();
        let left_out = vec!["fs_delete".to_owned(), "hylla_attachment_read".to_owned()];
        assert_eq!(
            (no_row, nothing, cut, whole),
            (
                Ok(none()),
                (Some(none()), Ok(none())),
                (Some(left_out.clone()), Ok(left_out)),
                (Some(none()), Ok(none())),
            )
        );
    }

    /// The ruling: a mistyped or stale address, on no network this computer
    /// holds and not loopback, is named at once with the act that fixes it —
    /// whether or not a code is on screen — and never as "Join Wi-Fi". Driven
    /// through the panel's own call sequence: the switch's save, the form's
    /// read, the code's read with nothing shown yet, then the code shown and
    /// both read again. Nothing listens on it at any point.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_address_this_machine_lacks_is_named_with_change_address_whether_or_not_a_code_shows(
    ) {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, db) = host(dir.path(), None).await;
        // The rows the app seeds at launch, so the code's read gets as far as it does there.
        db.seed_default_address_order().await.expect("order");
        db.seed_default_phone_link_routes().await.expect("routes");
        let mut on = link(true, port, 60);
        // TEST-NET-1: documentation-only, never assigned to a real interface.
        on.listen = Some(format!("192.0.2.1:{port}"));

        let answered = host
            .save_settings(on)
            .await
            .map_err(|r| r.errors)
            .expect("saved");
        let form = host
            .settings_view()
            .await
            .map_err(|r| r.errors)
            .expect("read");
        assert!(
            form.address_loss.is_none(),
            "an unsupported public address is not a confirmed network change"
        );
        let code_unshown = host.view().await.map(|v| format!("{v:?}"));
        let shown = host.set_offering(PANEL, true).await;
        let code_shown = host.view().await.map(|v| format!("{v:?}"));
        let reopened = host
            .settings_view()
            .await
            .map_err(|r| r.errors)
            .expect("read");
        host.set_offering(PANEL, false).await.ok();

        let want = format!(
            "Can't listen on 192.0.2.1:{port}. It isn't this computer's home network or Tailscale address now. Choose Change address."
        );
        let said = [
            answered.problem.clone(),
            form.problem.clone(),
            code_unshown.clone().err(),
            shown.clone().err(),
            code_shown.clone().err(),
            reopened.problem.clone(),
        ];
        assert!(
            !said.iter().flatten().any(|s| s.contains("Wi-Fi")),
            "{said:#?}"
        );
        assert_eq!(
            (
                answered.settings.map(|s| s.enabled),
                (answered.listening, answered.problem),
                (form.listening, form.problem),
                code_unshown,
                shown,
                code_shown,
                (reopened.listening, reopened.problem),
                listening(port).await,
            ),
            (
                Some(true),
                (false, Some(want.clone())),
                (false, Some(want.clone())),
                Err(want.clone()),
                Err(want.clone()),
                Err(want.clone()),
                (false, Some(want)),
                false,
            )
        );
    }

    /// The panel's order is the row's, edits included; a removed row is a
    /// fault named by its key, never a quiet fall back to the shipped order.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_address_order_is_read_from_settings_db_and_a_missing_row_says_so() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let (host, db) = host(dir.path(), None).await;
        let missing = host.address_order().await;
        db.seed_default_address_order().await.expect("seed");
        let shipped = host.address_order().await;
        db.setting_set(
            hylla_settings::PHONE_LINK_ADDRESS_ORDER_KEY,
            &serde_json::json!(["lan"]),
        )
        .await
        .expect("edit");
        let edited = host.address_order().await;

        use hylla_settings::AddressPreference::{Lan, Tailscale};
        assert_eq!(
            (
                missing.map_err(|e| e.contains(hylla_settings::PHONE_LINK_ADDRESS_ORDER_KEY)),
                shipped,
                edited
            ),
            (Err(true), Ok(vec![Tailscale, Lan]), Ok(vec![Lan]))
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn on_with_no_address_is_refused_with_one_line_and_nothing_written() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, db) = host(dir.path(), None).await;

        let mut bare = link(true, port, 60);
        bare.listen = None;
        let refused = host
            .save_settings(bare)
            .await
            .map(drop)
            .map_err(|r| r.errors);

        assert_eq!(
            (refused, db.phone_link().await.expect("read")),
            (
                Err(vec![
                    "listen: set an address before turning the link on".to_owned()
                ]),
                None
            )
        );
    }

    /// Another window or MCP turning Pairing off raises no fault, yet every
    /// open panel must hear of it, or its switch and Save still say on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_outside_turn_off_is_announced_though_no_fault_comes_with_it() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, db) = host(dir.path(), Some(&polled(true, port, 100))).await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move {
                watch_expiry(&host, move |fault| {
                    tx.send(fault).expect("the test still listens");
                })
                .await
            })
        };

        db.phone_link_set(&polled(false, port, 100))
            .await
            .expect("the outside write");
        let reported = tokio::time::timeout(SHIPPED_REREAD_BOUND, rx.recv()).await;
        let view = host
            .settings_view()
            .await
            .map_err(|r| r.errors)
            .expect("read");
        watcher.abort();

        assert_eq!(
            (
                reported.ok(),
                view.settings.map(|s| s.enabled),
                view.listening
            ),
            (Some(Some(None)), Some(false), false)
        );
    }

    /// A listener that dies changes no row and raises nothing, so the watcher
    /// must notice it on its own clock, or open panels keep saying on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_listener_that_dies_is_announced_with_no_row_change() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), Some(&polled(true, port, 100))).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move {
                watch_expiry(&host, move |fault| {
                    tx.send(fault).expect("the test still listens");
                })
                .await
            })
        };
        // Several re-reads pass with nothing to announce.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let quiet = rx.try_recv().is_err();

        host.server
            .lock()
            .await
            .server
            .as_ref()
            .expect("serving")
            .kill_listener();
        let reported = tokio::time::timeout(SHIPPED_REREAD_BOUND, rx.recv()).await;
        watcher.abort();

        assert_eq!((quiet, reported.is_ok_and(|r| r.is_some())), (true, true));
    }

    /// A server value whose serve task ended answers nobody: the view must
    /// say it stopped, and no pairing code is handed out for it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_listener_whose_task_ended_reads_stopped_not_listening() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), Some(&link(true, port, 3600))).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let before = host
            .settings_view()
            .await
            .map_err(|r| r.errors)
            .expect("read");

        host.server
            .lock()
            .await
            .server
            .as_ref()
            .expect("serving")
            .kill_listener();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while host.server.lock().await.listening() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let after = host
            .settings_view()
            .await
            .map_err(|r| r.errors)
            .expect("read");
        let code = host.view().await.map(|_| "a code");

        assert_eq!(
            (
                (before.listening, before.stopped, before.problem),
                (after.listening, after.stopped, after.problem),
                code,
            ),
            (
                (true, false, None),
                (false, true, Some(STOPPED_FIX.to_owned())),
                Err(STOPPED_FIX.to_owned()),
            )
        );
    }

    /// Binding a real interface address raises the macOS firewall prompt on
    /// every rebuild, so it runs only when asked for.
    const REAL_ADDRESSES_OPT_IN: &str = "HYLLA_TEST_REAL_ADDRESSES";

    /// Machine-dependent, opt-in: an address this machine offers can be served
    /// on. The default suite proves classification and binding on loopback.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_offered_address_is_one_this_machine_can_serve_on() {
        let _fresh = crate::modules::remote::testing::fresh();
        if std::env::var_os(REAL_ADDRESSES_OPT_IN).as_deref() != Some("1".as_ref()) {
            eprintln!("OPTED OUT: real-address bind not tested (set {REAL_ADDRESSES_OPT_IN}=1)");
            return;
        }
        let order = hylla_settings::shipped_address_order().expect("the seed parses");
        let choice = phone_link::address_choices(&order)
            .expect("the seed parses")
            .into_iter()
            .next()
            .expect("opted in, so this machine must offer a private or tailnet address");
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, _db) = host(dir.path(), None).await;
        let mut on = link(true, port, 60);
        on.listen = Some(format!("{}:{port}", choice.ip));

        host.save_settings(on)
            .await
            .map_err(|r| r.errors)
            .expect("saved");
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        let mut bound = false;
        while !bound && tokio::time::Instant::now() < deadline {
            bound = tokio::net::TcpStream::connect((choice.ip, port))
                .await
                .is_ok();
            if !bound {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        assert!(bound, "{choice:?} was offered but not served");
    }

    /// MCP writes the row from another process; the running app must pick it
    /// up on its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_edit_written_elsewhere_is_served_by_the_watcher_with_no_relaunch() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, db) = host(dir.path(), Some(&link(false, port, 1))).await;
        host.set_offering(PANEL, true)
            .await
            .expect("the code shows");
        let watcher = {
            let host = host.clone();
            tokio::spawn(async move { watch_expiry(&host, |_| {}).await })
        };

        db.phone_link_set(&link(true, port, 1)).await.expect("on");
        let on = becomes(port, true).await;
        db.phone_link_set(&link(false, port, 1)).await.expect("off");
        let off = becomes(port, false).await;
        watcher.abort();

        assert_eq!((on, off), (true, true));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_every_network_address_is_refused_by_the_save_and_again_at_the_point_of_use() {
        let _fresh = crate::modules::remote::testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let (host, db) = host(dir.path(), Some(&link(false, port, 60))).await;

        let mut every = link(true, port, 60);
        every.listen = Some(format!("0.0.0.0:{port}"));
        let saved = host.save_settings(every.clone()).await;
        let row_after_save = db.phone_link().await.expect("read");

        // Written around the validation, as an outside editor of settings.db could.
        db.setting_set(PHONE_LINK_KEY, &serde_json::to_value(&every).expect("json"))
            .await
            .expect("raw write");
        let loaded = host.load().await.map_err(|e| e.to_string());
        let view = state(&host.view().await);

        assert_eq!(
            (
                saved
                    .map(drop)
                    .map_err(|r| r.errors.join("\n").contains("every network")),
                row_after_save,
                loaded.is_err_and(|e| e.contains("every network")),
                view.contains("every network"),
                listening(port).await,
            ),
            (Err(true), Some(link(false, port, 60)), true, true, false)
        );
    }
}

#[cfg(test)]
mod log_refusal_tests {
    use super::*;

    /// `run` renders the refusal and exits; with no console the file is the only
    /// thing left to read, so it must carry the whole `Display` verbatim.
    #[test]
    fn a_refused_log_declaration_lands_in_the_data_root_verbatim() {
        let base = tempfile::tempdir().expect("a temp dir");
        let root = base.path().join("io.hylla.app-dev");
        // Real padding and a real newline: a writer that trims or re-renders
        // loses exactly the characters the operator cannot see.
        let rendered =
            "  RUST_LOG=\" hylla_llm::guard=offf ,\" is not a valid tracing filter:\nprobe  ";

        assert!(
            !root.exists(),
            "the data root already holds state, so a file found after the call could predate it"
        );

        let written =
            deliver_refusal(rendered, &root, LOG_REFUSAL_FILE).expect("the refusal is written");

        assert_eq!(
            written,
            root.join("log-refusal.txt"),
            "the returned path is not the file written, so the stderr line names the wrong place"
        );
        assert_eq!(
            std::fs::read_to_string(&written).expect("the refusal file is readable"),
            rendered,
            "the file does not carry the refusal verbatim, so the operator cannot see what was refused"
        );
    }
}
