//! A tapped push: iOS opens the app with `<scheme>://question?id=<node id>` or
//! `<scheme>://terminal?id=<desktop session>&pid=<its shell's process id>`
//! (`crates/hylla-mcp/src/notify.rs` builds both), or an Apple push carries one
//! of the two as its `link`, and the webview opens that question on the board
//! or that desktop terminal.
//!
//! The scheme is this BUILD's, read from its Tauri config (`plugins.hylla-link`)
//! — the same build config that registers it in the Info.plist — so a link under
//! any other scheme reads as unknown, never as a question.
//!
//! A link can arrive before the webview listens (a cold start), so the latest
//! one is held until the webview takes it, as well as announced.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use tauri::async_runtime::{channel, Receiver, Sender};

use hylla_remote_link::{camera, handshake::fingerprint, link::PairingLink};
use serde::Serialize;
use tauri::{Emitter, Manager, Runtime, State, Url};

/// The Tauri config entry holding this build's scheme.
pub const CONFIG_KEY: &str = "hylla-link";
/// The event a link opened while the webview was already listening arrives as.
pub const EVENT: &str = "hylla://question-link";

const QUESTION: &str = "question";
/// `terminal_url` in `crates/hylla-mcp/src/notify.rs`: a desktop terminal.
const TERMINAL: &str = "terminal";
const ID: &str = "id";
/// The shell process the terminal ran when the push was sent: it names the
/// terminal across a desktop app restart, where the id alone may not.
const PID: &str = "pid";

/// What an opened link asks for. The raw URL never reaches the webview: a
/// link it cannot use is only `unknown`.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpenedLink {
    /// Only the one-use reference and public details cross into the webview.
    Pair {
        handle: String,
        hosts: Vec<String>,
        fingerprint: String,
    },
    /// Open this work-graph question.
    Question { id: String },
    /// Open the desktop's terminal session `id`, running shell `pid`.
    Terminal { id: u32, pid: u32 },
    /// Remove a preview without reporting a malformed link.
    Cleared,
    /// Not a link this build opens.
    Unknown,
}

impl std::fmt::Debug for OpenedLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pair { .. } => "Pair(<redacted>)",
            Self::Terminal { .. } => "Terminal",
            Self::Question { .. } => "Question",
            Self::Cleared => "Cleared",
            Self::Unknown => "Unknown",
        })
    }
}

/// A plain decimal `u32`: digits only, so no sign, space or `+` gets through.
fn number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `url` read against this build's `scheme`: under the `question` host,
/// exactly one non-blank `id`; under the `terminal` host, exactly one `id` and
/// one `pid`, each a plain number; nothing else.
pub fn parse(url: &Url, scheme: &str) -> OpenedLink {
    if url.scheme() != scheme || !matches!(url.path(), "" | "/") || url.fragment().is_some() {
        return OpenedLink::Unknown;
    }
    let pairs: Vec<_> = url.query_pairs().collect();
    let one = |key: &str| {
        let mut found = pairs.iter().filter(|(k, _)| k == key).map(|(_, v)| v);
        match (found.next(), found.next()) {
            (Some(v), None) => Some(v.clone().into_owned()),
            _ => None,
        }
    };
    match url.host_str() {
        Some(QUESTION) if pairs.len() == 1 => match one(ID) {
            Some(id) if !id.trim().is_empty() => OpenedLink::Question { id },
            _ => OpenedLink::Unknown,
        },
        Some(TERMINAL) if pairs.len() == 2 => {
            match (
                one(ID).as_deref().and_then(number),
                one(PID).as_deref().and_then(number),
            ) {
                (Some(id), Some(pid)) => OpenedLink::Terminal { id, pid },
                _ => OpenedLink::Unknown,
            }
        }
        _ => OpenedLink::Unknown,
    }
}

/// This build's scheme, from its Tauri config; `None` when the build declares none.
pub fn scheme_of(config: &tauri::Config) -> Option<String> {
    config
        .plugins
        .0
        .get(CONFIG_KEY)?
        .get("scheme")?
        .as_str()
        .map(str::to_owned)
}

// Enabled separately after native delivery and phone consent have been verified.
const EXTERNAL_PAIRING_ENABLED: bool = false;

#[derive(PartialEq, Eq)]
enum Source {
    Opened,
    Push,
    Event,
}

const LIFETIME: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
pub(crate) struct Moment {
    wall: SystemTime,
    monotonic: Instant,
}

impl Moment {
    pub(crate) fn now() -> Self {
        Self::new(SystemTime::now(), Instant::now())
    }

    pub(crate) fn new(wall: SystemTime, monotonic: Instant) -> Self {
        Self { wall, monotonic }
    }

    pub(crate) fn remaining_since(self, opened: Self) -> Duration {
        // Once consent is given, a backward clock correction leaves the
        // monotonic deadline in force instead of cancelling a healthy wait.
        let wall = self.wall.duration_since(opened.wall).unwrap_or_default();
        LIFETIME.saturating_sub(wall.max(self.monotonic.duration_since(opened.monotonic)))
    }

    fn within_lifetime(self, opened: Self) -> bool {
        self.wall >= opened.wall && !self.remaining_since(opened).is_zero()
    }
}

struct Offer {
    link: PairingLink,
    opened: Moment,
    answer: Option<Sender<(PairingLink, Moment)>>,
}

#[derive(Default)]
struct Inbox {
    message: Option<OpenedLink>,
    id: u64,
    offer: Option<Offer>,
}

impl Inbox {
    fn accept(
        &mut self,
        raw: &str,
        scheme: &str,
        source: Source,
        enabled: bool,
        now: Moment,
    ) -> Option<u64> {
        self.message = Some(OpenedLink::Unknown);
        if raw.len() > camera::MAX_QR_BYTES {
            return None;
        }
        if source == Source::Opened && enabled {
            if let Some(pair) = camera::opened(raw, scheme) {
                let id = self.id.checked_add(1)?;
                self.id = id;
                self.message = Some(OpenedLink::Pair {
                    handle: id.to_string(),
                    hosts: pair.addrs().map(|a| a.to_string()).collect(),
                    fingerprint: fingerprint(pair.desktop_key()).ok()?,
                });
                self.offer = Some(Offer {
                    link: pair,
                    opened: now,
                    answer: None,
                });
                return Some(id);
            }
        }
        if let Ok(url) = Url::parse(raw) {
            self.message = Some(parse(&url, scheme));
        }
        None
    }

    fn clear(&mut self) -> Option<Offer> {
        let offer = self.offer.take()?;
        self.message = Some(OpenedLink::Cleared);
        Some(offer)
    }
}

/// The webview can request a prompt, never approve one.
#[derive(Default)]
pub struct Pending(Mutex<Inbox>);

struct Prompt {
    id: u64,
    text: String,
}

impl Pending {
    fn receive(
        &self,
        raw: &str,
        scheme: &str,
        source: Source,
        enabled: bool,
        now: Moment,
    ) -> (Option<u64>, Option<u64>) {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let dismiss = inbox.offer.take().map(|_| inbox.id);
        let timer = inbox.accept(raw, scheme, source, enabled, now);
        (dismiss, timer)
    }

    fn ask(&self, handle: &str, now: Moment) -> Option<(Prompt, Receiver<(PairingLink, Moment)>)> {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = inbox.id;
        if handle != id.to_string() {
            return None;
        }
        let offer = inbox.offer.as_mut()?;
        if !now.within_lifetime(offer.opened) {
            inbox.clear();
            return None;
        }
        if offer.answer.is_some() {
            return None;
        }
        let hosts = offer
            .link
            .addrs()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let key = fingerprint(offer.link.desktop_key()).ok()?;
        let (tx, rx) = channel(1);
        offer.answer = Some(tx);
        Some((Prompt {id, text: format!("{hosts}\n\nKey fingerprint\n{key}\n\nCheck these against your computer before pairing.")}, rx))
    }

    #[cfg(any(target_os = "ios", test))]
    fn background(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear()
            .is_some()
    }

    fn decide(&self, id: u64, approved: bool, now: Moment) -> bool {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inbox.id != id {
            return false;
        }
        let Some(offer) = inbox.clear() else {
            return false;
        };
        if approved && now.within_lifetime(offer.opened) {
            if let Some(answer) = offer.answer {
                let _ = answer.try_send((offer.link, offer.opened));
            }
        }
        true
    }

    pub(crate) async fn confirm(&self, handle: &str) -> Option<(PairingLink, Moment)> {
        let (prompt, mut result) = self.ask(handle, Moment::now())?;
        #[cfg(target_os = "ios")]
        {
            let text = std::ffi::CString::new(prompt.text).ok()?;
            // SAFETY: main.mm copies this string before returning.
            unsafe { hylla_prompt_pair(prompt.id, text.as_ptr()) };
        }
        #[cfg(not(target_os = "ios"))]
        {
            drop(prompt.text);
            self.decide(prompt.id, false, Moment::now());
        }
        result.recv().await
    }

    pub(crate) fn dismiss(&self, handle: &str) {
        if let Ok(id) = handle.parse() {
            if self.decide(id, false, Moment::now()) {
                dismiss_prompt(id);
            }
        }
    }

    fn take(&self) -> Option<OpenedLink> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .message
            .take()
    }
}

pub(crate) fn page_allowed(url: &Url, scheme: Option<&str>) -> bool {
    !scheme.is_some_and(|name| url.scheme().eq_ignore_ascii_case(name))
}

#[cfg(target_os = "ios")]
extern "C" {
    fn hylla_prompt_pair(id: u64, text: *const std::ffi::c_char);
    fn hylla_dismiss_pair(id: u64);
    fn hylla_expire_pair(id: u64, seconds: u64);
}

#[cfg(target_os = "ios")]
pub(crate) fn install_scene_urls(app: &tauri::AppHandle<tauri::Wry>) {
    use std::ffi::{c_char, CString};
    static APP: std::sync::OnceLock<tauri::AppHandle<tauri::Wry>> = std::sync::OnceLock::new();
    extern "C" {
        fn hylla_install_scene_urls(
            name: *const c_char,
            deliver: extern "C" fn(*const c_char, usize),
            decide: extern "C" fn(u64, bool),
            background: extern "C" fn(),
        );
    }
    extern "C" fn background() {
        let _ = std::panic::catch_unwind(|| {
            if let Some(app) = APP.get() {
                if app.state::<Pending>().background() {
                    let _ = app.emit(EVENT, ());
                }
            }
        });
    }
    extern "C" fn decide(id: u64, approved: bool) {
        let _ = std::panic::catch_unwind(|| {
            if let Some(app) = APP.get() {
                if app.state::<Pending>().decide(id, approved, Moment::now()) {
                    let _ = app.emit(EVENT, ());
                }
            }
        });
    }
    extern "C" fn deliver(ptr: *const c_char, len: usize) {
        let _ = std::panic::catch_unwind(|| {
            if ptr.is_null() || len > camera::MAX_QR_BYTES {
                return;
            }
            // SAFETY: main.mm passes the NSString's UTF-8 bytes synchronously.
            // No borrow survives this callback.
            let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
            if let (Some(app), Ok(raw)) = (APP.get(), std::str::from_utf8(bytes)) {
                receive(app, raw, Source::Opened);
            }
        });
    }
    let Some(scheme) = scheme_of(app.config()).and_then(|s| CString::new(s).ok()) else {
        eprintln!("Camera pairing disabled: missing scheme");
        return;
    };
    if APP.set(app.clone()).is_ok() {
        // SAFETY: the hook copies the scheme and retains a static function.
        unsafe { hylla_install_scene_urls(scheme.as_ptr(), deliver, decide, background) };
    }
}

pub fn on_opened<R: Runtime>(app: &tauri::AppHandle<R>, urls: &[Url]) {
    // Only the scene callback may offer pairing on iOS. If the delegate
    // changes, this fallback still delivers questions and terminals.
    if let Some(url) = urls.last() {
        receive(app, url.as_str(), Source::Event);
    }
}

pub fn on_tapped<R: Runtime>(app: &tauri::AppHandle<R>, link: &str) {
    receive(app, link, Source::Push);
}

fn dismiss_prompt(id: u64) {
    #[cfg(target_os = "ios")]
    // SAFETY: only the superseded id crosses to the main queue.
    unsafe {
        hylla_dismiss_pair(id)
    };
    #[cfg(not(target_os = "ios"))]
    let _ = id;
}

fn receive<R: Runtime>(app: &tauri::AppHandle<R>, raw: &str, source: Source) {
    let scheme = scheme_of(app.config()).unwrap_or_default();
    let (dismiss, timer) = app.state::<Pending>().receive(
        raw,
        &scheme,
        source,
        EXTERNAL_PAIRING_ENABLED,
        Moment::now(),
    );
    if let Some(id) = dismiss {
        dismiss_prompt(id);
    }
    #[cfg(target_os = "ios")]
    if let Some(id) = timer {
        // SAFETY: only integers passed, callback registered before delivery.
        unsafe { hylla_expire_pair(id, LIFETIME.as_secs()) };
    }
    #[cfg(not(target_os = "ios"))]
    let _ = timer;
    if app.emit(EVENT, ()).is_err() {
        eprintln!("question link: announcing an opened link failed");
    }
}

#[tauri::command]
pub fn question_link_take(pending: State<'_, Pending>) -> Option<OpenedLink> {
    pending.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID_TEXT: &str = "hylla-work@main/question/9f1c a&b=c";

    fn url(s: &str) -> Url {
        s.parse().expect("test url parses")
    }

    #[test]
    fn even_a_valid_external_pairing_offer_is_unknown() {
        let http = format!(
            "http://192.168.1.20:4953/#v=2&k={}&p={}&h=5000",
            "a".repeat(64),
            "b".repeat(64)
        );
        let raw = url(&format!("hylla://pair#{http}"));
        let read = parse(&raw, "hylla");
        assert_eq!(read, OpenedLink::Unknown);
        assert_eq!(parse(&raw, "other"), OpenedLink::Unknown);
        assert_eq!(
            parse(&url("hylla://pair#invalid"), "hylla"),
            OpenedLink::Unknown
        );
    }

    #[test]
    fn only_an_opened_url_can_issue_one_use_consent_for_the_shown_offer() {
        let http = format!(
            "http://10.0.0.1:4953/#v=2&k={}&p={}&h=5000&a=[fd00::1]:4953",
            "a".repeat(64),
            "b".repeat(64)
        );
        let link = PairingLink::parse(&http).unwrap();
        let raw = camera::encode(&link, "hylla").unwrap();
        let pending = Pending::default();
        let now = Moment {
            wall: SystemTime::UNIX_EPOCH + Duration::from_secs(1000),
            monotonic: Instant::now(),
        };
        pending.receive(&raw, "hylla", Source::Opened, EXTERNAL_PAIRING_ENABLED, now);
        assert_eq!(pending.take(), Some(OpenedLink::Unknown));
        for source in [Source::Event, Source::Push] {
            pending.receive(&raw, "hylla", source, true, now);
            assert_eq!(pending.take(), Some(OpenedLink::Unknown));
        }
        let open = || {
            pending.receive(&raw, "hylla", Source::Opened, true, now);
            let first = pending.take().unwrap();
            assert_eq!(pending.take(), None);
            let OpenedLink::Pair { handle, .. } = &first else {
                panic!("missing offer")
            };
            assert_eq!(
                serde_json::to_value(&first).unwrap(),
                serde_json::json!({"kind":"pair", "handle":handle, "hosts":["10.0.0.1:4953", "[fd00::1]:4953"], "fingerprint":fingerprint(link.desktop_key()).unwrap()})
            );
            assert_eq!(format!("{first:?}"), "Pair(<redacted>)");
            handle.clone()
        };
        let first = open();
        let (prompt, mut answer) = pending.ask(&first, now).unwrap();
        assert!(prompt.text.contains("[fd00::1]:4953"));
        assert!(!prompt.text.contains(&"b".repeat(64)));
        assert!(answer.try_recv().is_err());
        assert!(pending.ask(&first, now).is_none());
        let second = open();
        pending.decide(prompt.id, true, now);
        assert!(answer.try_recv().is_err());
        assert!(pending.ask(&first, now).is_none());
        let (prompt, mut answer) = pending.ask(&second, now).unwrap();
        pending.decide(prompt.id, false, now);
        assert!(pending.ask(&second, now).is_none());
        assert!(answer.try_recv().is_err());
        let (prompt, mut answer) = pending.ask(&open(), now).unwrap();
        pending.decide(
            prompt.id,
            true,
            Moment {
                wall: now.wall + LIFETIME,
                ..now
            },
        );
        assert!(answer.try_recv().is_err());
        assert_eq!(pending.take(), Some(OpenedLink::Cleared));
        let backgrounded = open();
        let (prompt, mut answer) = pending.ask(&backgrounded, now).unwrap();
        assert!(pending.background());
        assert_eq!(pending.take(), Some(OpenedLink::Cleared));
        pending.decide(prompt.id, true, now);
        assert!(answer.try_recv().is_err());
        assert!(pending.ask(&backgrounded, now).is_none());
        let stale = open();
        assert!(pending
            .ask(
                &stale,
                Moment {
                    wall: now.wall + Duration::from_secs(86400),
                    ..now
                }
            )
            .is_none());
        assert!(pending
            .ask(
                &open(),
                Moment {
                    wall: now.wall - Duration::from_secs(1),
                    ..now
                }
            )
            .is_none());
        let corrected = Moment {
            wall: now.wall - Duration::from_millis(1),
            monotonic: now.monotonic + Duration::from_secs(2),
        };
        // A correction cannot grant consent, but need not abort an approved tap.
        assert!(pending.ask(&open(), corrected).is_none());
        let (prompt, mut answer) = pending.ask(&open(), now).unwrap();
        pending.decide(prompt.id, true, corrected);
        assert!(answer.try_recv().is_err());
        assert_eq!(corrected.remaining_since(now), Duration::from_secs(598));
        let monotonic_limit = Moment {
            wall: now.wall + Duration::from_secs(550),
            monotonic: now.monotonic + LIFETIME,
        };
        assert!(pending.ask(&open(), monotonic_limit).is_none());
        let (prompt, mut answer) = pending.ask(&open(), now).unwrap();
        pending.decide(prompt.id, true, monotonic_limit);
        assert!(answer.try_recv().is_err());
        for source in [Source::Push, Source::Event] {
            let (prompt, mut answer) = pending.ask(&open(), now).unwrap();
            let (dismiss, timer) = pending.receive(&raw, "hylla", source, true, now);
            assert_eq!(dismiss, Some(prompt.id));
            assert_eq!(timer, None);
            assert!(!pending.decide(prompt.id, true, now));
            assert!(answer.try_recv().is_err());
        }
        let last = open();
        let (prompt, mut answer) = pending.ask(&last, now).unwrap();
        pending.decide(
            prompt.id,
            true,
            Moment {
                wall: now.wall + Duration::from_secs(599),
                monotonic: now.monotonic + Duration::from_secs(599),
            },
        );
        let (link, opened) = answer.try_recv().unwrap();
        assert_eq!(link.to_link_string(), http);
        assert_eq!(monotonic_limit.remaining_since(opened), Duration::ZERO);
        let late = Moment {
            wall: now.wall + Duration::from_secs(599),
            ..now
        };
        assert_eq!(late.remaining_since(opened), Duration::from_secs(1));
        assert!(pending.ask(&last, now).is_none());
    }

    #[test]
    fn a_page_cannot_navigate_to_the_builds_own_scheme() {
        assert!(!page_allowed(&url("HYLLA://pair#bad"), Some("hylla")));
        assert!(!page_allowed(
            &url("private://question?id=x"),
            Some("private")
        ));
        assert!(page_allowed(
            &url("tauri://localhost/mobile.html"),
            Some("hylla")
        ));
    }

    /// Exactly the form `question_url` in `crates/hylla-mcp/src/notify.rs` sends.
    fn sent(scheme: &str) -> Url {
        url(&format!(
            "{scheme}://question?id=hylla-work%40main%2Fquestion%2F9f1c+a%26b%3Dc"
        ))
    }

    /// A link under any other scheme, such as one an older `-dev` root
    /// seeded, is unknown to this build.
    #[test]
    fn the_build_opens_its_own_link_and_reads_another_scheme_as_unknown() {
        assert_eq!(
            parse(&sent("hylla"), "hylla"),
            OpenedLink::Question { id: ID_TEXT.into() }
        );
        for other in ["hylla-dev", "other"] {
            assert_eq!(parse(&sent(other), "hylla"), OpenedLink::Unknown, "{other}");
        }
    }

    #[test]
    fn a_malformed_link_is_unknown() {
        for bad in [
            "hylla://question",
            "hylla://question?id=",
            "hylla://question?id=%20",
            "hylla://question?q=x",
            "hylla://question?id=a&id=b",
            "hylla://question?id=a&x=1",
            "hylla://question/extra?id=a",
            "hylla://question?id=a#frag",
            "hylla://card?id=a",
            "hylla:question?id=a",
            "https://question?id=a",
        ] {
            assert_eq!(parse(&url(bad), "hylla"), OpenedLink::Unknown, "{bad}");
        }
    }

    /// Exactly the form `terminal_url` in `crates/hylla-mcp/src/notify.rs`
    /// sends, for this build only.
    #[test]
    fn a_terminal_link_opens_that_desktop_session_on_its_own_build() {
        let sent = "hylla://terminal?id=42&pid=81234";
        let opened = OpenedLink::Terminal { id: 42, pid: 81234 };
        assert_eq!(parse(&url(sent), "hylla"), opened);
        assert_eq!(parse(&url(sent), "other"), OpenedLink::Unknown);
        // The order of the two parameters is not part of the link.
        let swapped = "hylla://terminal?pid=81234&id=42";
        assert_eq!(parse(&url(swapped), "hylla"), opened);
        assert_eq!(
            parse(
                &url("hylla://terminal?id=4294967295&pid=4294967295"),
                "hylla"
            ),
            OpenedLink::Terminal {
                id: u32::MAX,
                pid: u32::MAX
            }
        );
    }

    #[test]
    fn a_malformed_terminal_link_is_unknown() {
        for bad in [
            "hylla://terminal",
            "hylla://terminal?id=",
            "hylla://terminal?id=&pid=5",
            "hylla://terminal?id=-1&pid=5",
            "hylla://terminal?id=%2B1&pid=5",
            "hylla://terminal?id=1.5&pid=5",
            "hylla://terminal?id=x&pid=5",
            "hylla://terminal?id=4294967296&pid=5",
            "hylla://terminal?id=1&id=2&pid=5",
            "hylla://terminal?id=1&pid=5&x=1",
            "hylla://terminal/extra?id=1&pid=5",
            "hylla://terminal?id=1&pid=5#frag",
            // A link without its shell could open whichever terminal holds
            // that id after the desktop restarted.
            "hylla://terminal?id=1",
            "hylla://terminal?id=1&pid=",
            "hylla://terminal?id=1&pid=5&pid=5",
            "hylla://terminal?id=1&pid=-5",
            "hylla://terminal?id=1&pid=+5",
            "hylla://terminal?id=1&pid=%205",
            "hylla://terminal?id=1&pid=5x",
            "hylla://terminal?id=1&pid=4294967296",
            "hylla://terminal?id=1&launch=5",
        ] {
            assert_eq!(parse(&url(bad), "hylla"), OpenedLink::Unknown, "{bad}");
        }
    }

    #[test]
    fn the_scheme_is_read_from_the_build_config() {
        let mut config = tauri::Config::default();
        assert_eq!(scheme_of(&config), None);
        config
            .plugins
            .0
            .insert(CONFIG_KEY.into(), serde_json::json!({"scheme": "my-hylla"}));
        assert_eq!(scheme_of(&config).as_deref(), Some("my-hylla"));
    }

    /// The webview names the variants; renaming one silently breaks it.
    #[test]
    fn the_wire_shape_is_what_the_webview_reads() {
        assert_eq!(
            serde_json::to_value(OpenedLink::Question { id: "x".into() }).unwrap(),
            serde_json::json!({"kind": "question", "id": "x"})
        );
        assert_eq!(
            serde_json::to_value(OpenedLink::Terminal { id: 7, pid: 70 }).unwrap(),
            serde_json::json!({"kind": "terminal", "id": 7, "pid": 70})
        );
        assert_eq!(
            serde_json::to_value(OpenedLink::Unknown).unwrap(),
            serde_json::json!({"kind": "unknown"})
        );
    }
}
