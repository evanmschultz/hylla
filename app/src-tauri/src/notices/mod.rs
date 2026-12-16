//! Notices: a terminal that needs the person, a long command that ended, a
//! board question. The webview reports the event and what the person is
//! looking at; this module reads the declared choices (`settings` row
//! `notices`), decides where the notice goes, and sends it.
//!
//! The rules, from what comparable tools do:
//! - no desktop notice for what the person is already looking at in the
//!   focused window (iTerm2's "suppress alerts from active session", kitty's
//!   `notify_on_cmd_finish unfocused`, Warp: "only if you are using a different
//!   app");
//! - the phone gets a notice when the desktop is not in use — screen locked, or
//!   no input for the declared time (Slack's "when I'm not active on desktop") —
//!   or when a phone is on the link, which is where the person is working;
//! - a terminal that waits on the person always reaches them: unless they are
//!   looking at it, it is a system notice, never a toast, and the phone hears it
//!   even at the desk;
//! - a system notice macOS would not show is pushed to the phone instead; a
//!   run macOS gives no notification center (outside an app bundle) shows
//!   none at all, so it pushes none instead;
//! - a suppressed notice is never dropped: the webview still lists it in-app.
//!
//! A phone push goes to the declared `notify` sink, the one board questions use.
//! Board questions themselves are pushed by `hylla serve`, which writes them, so
//! the desktop never pushes one a second time.

mod apns_vars;

pub(crate) use apns_vars::app_then_terminal;
#[cfg(target_os = "macos")]
mod macos;

use std::sync::{Arc, LazyLock};

use hylla_config::{Cascade, EnvThenLoginShell, Layer, NotifyConfig};
use hylla_fe_api::WorkGraph;
use hylla_mcp::notify::apns::{ApnsEndpoints, ApnsSender};
use hylla_mcp::notify::{NotifyHeading, NotifyReceipt, QuestionSummary};
use hylla_settings::{NoticeKind, Notices, SettingsDb};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::hylla::HyllaState;

/// The event a tapped desktop notice arrives as, carrying its [`NoticeTarget`].
pub const NOTICE_OPEN_EVENT: &str = "hylla:notice-open";

/// What a tap on the notice opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoticeTarget {
    /// A terminal pane: the webview's tab and leaf, and the desktop session the
    /// phone mirrors it by.
    Terminal {
        #[serde(rename = "tabId")]
        tab_id: u64,
        #[serde(rename = "leafId")]
        leaf_id: u64,
        session: Option<u32>,
    },
    /// A board question.
    Question {
        #[serde(rename = "questionId")]
        question_id: String,
    },
}

/// One event the webview saw.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoticeRequest {
    pub kind: NoticeKind,
    /// One line naming what happened.
    pub title: String,
    /// One line of context: the tab, the command and how long it ran.
    pub body: String,
    /// How long the command ran; required for a long command, refused otherwise.
    pub duration_ms: Option<u64>,
    pub target: NoticeTarget,
    /// The Hylla window has keyboard focus.
    pub window_focused: bool,
    /// The person is looking at the target right now.
    pub looking: bool,
    /// The terminal is a private tab: its notice carries only fixed words and
    /// never reaches the phone.
    pub private: bool,
    /// A terminal's wait that is its agent's idle prompt: the turn ended and
    /// nothing was asked. Only a terminal's wait may be one.
    pub idle: bool,
}

/// The words a private tab's notice carries. One file the webview reads too,
/// so what it sends and what [`check`] admits cannot drift apart.
const PRIVATE_WORDS_JSON: &str = include_str!("../../../src/modules/notices/private-words.json");

#[derive(Debug, Deserialize)]
struct PrivateWords {
    attention: String,
    long_command: String,
}

static PRIVATE_WORDS: std::sync::LazyLock<Result<PrivateWords, String>> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(PRIVATE_WORDS_JSON).map_err(|e| e.to_string())
    });

/// The only words a private tab's notice may carry, by kind; `None` for a
/// board question, which is never private.
///
/// # Errors
/// [`NoticeRefusal::PrivateWords`] when the shipped words do not parse.
pub fn private_title(kind: NoticeKind) -> Result<Option<&'static str>, NoticeRefusal> {
    let words = PRIVATE_WORDS
        .as_ref()
        .map_err(|e| NoticeRefusal::PrivateWords(e.clone()))?;
    Ok(match kind {
        NoticeKind::Attention => Some(words.attention.as_str()),
        NoticeKind::LongCommand => Some(words.long_command.as_str()),
        NoticeKind::Question => None,
    })
}

/// Where the notice went on the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopRoute {
    /// A system notice: Hylla is not the focused window, or a terminal waits
    /// on the person and they are not looking at it.
    System,
    /// Hylla is focused but on something else, and nothing waits on the
    /// person: an in-app toast.
    InApp,
    /// The person is looking at it; listed in-app, already read.
    Seen,
    /// The desktop's choice for this kind is off; listed in-app only.
    Off,
    /// A command shorter than the desktop's declared time: not a notice.
    Short,
}

/// What happened on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneRoute {
    /// Pushed to the declared sink.
    Sent,
    /// The desktop is in use and no phone is on the link; for a terminal that
    /// waits on the person, they are also looking at it.
    DesktopInUse,
    /// The phone's choice for this kind is off.
    Off,
    /// A command shorter than the phone's declared time.
    Short,
    /// A board question: `hylla serve` pushes it when it is asked.
    ByBoard,
    /// The terminal sits at its idle prompt with a board question from it
    /// still open on the board, and that question's push already told the
    /// person.
    Covered,
    /// A private tab: nothing about it leaves this computer.
    Private,
    /// The `notify` sink is declared off.
    SinkOff,
    /// The push failed; `phone_error` says why.
    Failed,
}

/// What [`hylla_notice_post`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeOutcome {
    pub desktop: DesktopRoute,
    /// The system notice was due and could not be shown; the phone's route is
    /// decided and attempted all the same. Typed, so the webview says a
    /// standing refusal once and a failed post each time.
    pub desktop_error: Option<PostError>,
    pub phone: PhoneRoute,
    pub phone_error: Option<String>,
    /// The phone was due this wait, but whether a board question already
    /// covered it could not be read, so it was pushed without that check.
    pub board_unchecked: bool,
}

/// What the desktop knows about the person at the moment of the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presence {
    /// The screen is locked or there was no input for the declared time.
    pub away: bool,
    /// A phone is connected over the link.
    pub phone_live: bool,
}

impl Presence {
    /// Reads what the desktop measured: a locked screen is away at once, and
    /// so is `idle_ms` of no input reaching `away_after_ms`.
    #[must_use]
    pub fn read(locked: bool, idle_ms: u64, away_after_ms: u64, phones_on_link: usize) -> Self {
        Self {
            away: locked || idle_ms >= away_after_ms,
            phone_live: phones_on_link > 0,
        }
    }
}

/// Why a notice was refused before anything was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeRefusal {
    EmptyTitle,
    MultiLine { field: &'static str },
    NoDuration,
    StrayDuration,
    PrivateText,
    PrivateQuestion,
    PrivateWords(String),
    Missing,
    StrayIdle,
}

impl std::fmt::Display for NoticeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyTitle => write!(f, "a notice needs a title"),
            Self::MultiLine { field } => write!(f, "a notice's {field} must be one line"),
            Self::NoDuration => write!(f, "a long command notice needs how long the command ran"),
            Self::StrayDuration => write!(f, "only a long command notice carries a duration"),
            Self::PrivateText => write!(
                f,
                "a private tab's notice carries only its fixed words, never a command"
            ),
            Self::PrivateQuestion => write!(f, "a board question is never private"),
            Self::PrivateWords(e) => write!(f, "the private tab words do not parse: {e}"),
            Self::Missing => write!(
                f,
                "The Notices setting is missing. Set it again in Settings."
            ),
            Self::StrayIdle => write!(f, "only a terminal's wait can be its agent's idle prompt"),
        }
    }
}

impl std::error::Error for NoticeRefusal {}

fn one_line(field: &'static str, text: &str) -> Result<(), NoticeRefusal> {
    if text.contains(['\n', '\r']) {
        return Err(NoticeRefusal::MultiLine { field });
    }
    Ok(())
}

/// Refuses a request no route could send faithfully.
///
/// # Errors
/// The first [`NoticeRefusal`] that applies.
pub fn check(request: &NoticeRequest) -> Result<(), NoticeRefusal> {
    if request.title.trim().is_empty() {
        return Err(NoticeRefusal::EmptyTitle);
    }
    one_line("title", &request.title)?;
    one_line("body", &request.body)?;
    if request.idle
        && (request.kind != NoticeKind::Attention
            || !matches!(request.target, NoticeTarget::Terminal { .. }))
    {
        return Err(NoticeRefusal::StrayIdle);
    }
    if request.private {
        match private_title(request.kind)? {
            None => return Err(NoticeRefusal::PrivateQuestion),
            Some(fixed) if request.title != fixed || !request.body.is_empty() => {
                return Err(NoticeRefusal::PrivateText);
            }
            Some(_) => {}
        }
    }
    match (request.kind, request.duration_ms) {
        (NoticeKind::LongCommand, None) => Err(NoticeRefusal::NoDuration),
        (NoticeKind::LongCommand, Some(_)) | (_, None) => Ok(()),
        (_, Some(_)) => Err(NoticeRefusal::StrayDuration),
    }
}

/// A terminal that waits on the person: its agent asks for input or sits at
/// its idle prompt. Nothing goes on until they answer, so the notice must
/// reach them wherever they are.
fn is_blocking_wait(request: &NoticeRequest) -> bool {
    request.kind == NoticeKind::Attention && matches!(request.target, NoticeTarget::Terminal { .. })
}

fn long_enough(kind: NoticeKind, duration_ms: Option<u64>, threshold_ms: u64) -> bool {
    kind != NoticeKind::LongCommand || duration_ms.is_some_and(|d| d >= threshold_ms)
}

/// Where `request` goes under `notices`, given what the desktop knows about
/// the person. `covered` is the caller's word that a board question from the
/// request's terminal already reached the phone (see `covered_by_board`);
/// this function trusts it and only decides what it means. Pure: every rule
/// the module doc names is decided here, but for the phone push that stands
/// in for a system notice macOS would not show, which [`deliver`] makes.
/// The person's own choices (a kind switched off, a short command, a private
/// tab, a wait a board question already covered) are read first and win.
#[must_use]
pub fn decide(
    notices: &Notices,
    request: &NoticeRequest,
    presence: Presence,
    covered: bool,
) -> (DesktopRoute, PhoneRoute) {
    let kind = request.kind;
    let seen = request.window_focused && request.looking;
    let blocking = is_blocking_wait(request);
    let desktop = if !long_enough(
        kind,
        request.duration_ms,
        notices.desktop.long_command_ms.get(),
    ) {
        DesktopRoute::Short
    } else if !notices.desktop.wants(kind) {
        DesktopRoute::Off
    } else if seen {
        DesktopRoute::Seen
    } else if request.window_focused && !blocking {
        DesktopRoute::InApp
    } else {
        DesktopRoute::System
    };
    let phone = if kind == NoticeKind::Question {
        PhoneRoute::ByBoard
    } else if request.private {
        PhoneRoute::Private
    } else if !long_enough(
        kind,
        request.duration_ms,
        notices.phone.long_command_ms.get(),
    ) {
        PhoneRoute::Short
    } else if !notices.phone.wants(kind) {
        PhoneRoute::Off
    } else if !(presence.away || presence.phone_live) && (seen || !blocking) {
        PhoneRoute::DesktopInUse
    } else if kind == NoticeKind::Attention && request.idle && covered {
        // The ask behind this wait went out as the board question's push.
        PhoneRoute::Covered
    } else {
        PhoneRoute::Sent
    };
    (desktop, phone)
}

/// The `notify` sink as `hylla serve` resolves it: the shipped definition, the
/// `settings.db` row, then this process's environment.
async fn notify_config(settings: &SettingsDb) -> Result<NotifyConfig, String> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(hylla_config::NOTIFY_DEFAULTS_TOML).map_err(|e| e.to_string())?);
    if let Some(row) = settings
        .setting_get(hylla_config::NOTIFY_ROW)
        .await
        .map_err(|e| e.to_string())?
    {
        cascade.push(
            hylla_config::component_layer([(hylla_config::NOTIFY_ROW.to_owned(), row.value)])
                .map_err(|e| e.to_string())?,
        );
    }
    cascade.push(Layer::from_env());
    hylla_config::resolve_notify_config(&cascade).map_err(|e| e.to_string())
}

/// Logs once, at launch, that the declared ntfy sink is deprecated, so nobody
/// sets it up anew. A sink that does not resolve is left to the first notice,
/// which reports it where the person sees it.
pub async fn warn_if_ntfy_declared(settings: SettingsDb) {
    if notify_config(&settings)
        .await
        .is_ok_and(|config| config.declares_ntfy())
    {
        log::warn!("notices: {}", hylla_config::NTFY_DEPRECATED_WARNING);
    }
}

/// The app's one sender to Apple's hosts, so every notice reuses its provider
/// token. It reads the declared variables from this app's environment, else a
/// new terminal's: opened from Finder or the Dock, the app has none of them.
static APPLE: LazyLock<Arc<ApnsSender>> = LazyLock::new(|| {
    Arc::new(desktop_sender(
        ApnsEndpoints::apple(),
        apns_vars::app_then_terminal(),
    ))
});

/// A sender to `endpoints` that reads the declared variables from this app's environment, else
/// from `vars`'s terminal. The app's sender and the tests build theirs here, so the tests prove the
/// lookup the app sends with.
#[must_use]
pub(crate) fn desktop_sender(endpoints: ApnsEndpoints, vars: EnvThenLoginShell) -> ApnsSender {
    ApnsSender::new(endpoints).with_vars(Arc::new(vars))
}

/// Sends one push to the phone and says what happened. The text is the
/// request's title and body on one line; the tap opens the terminal on the
/// phone when this root declares a phone app and `shell_pid` still finds the
/// shell the session runs. Without it the push goes with no tap target: the
/// phone could not open that terminal anyway.
pub async fn push_to_phone(
    settings: &SettingsDb,
    request: &NoticeRequest,
    shell_pid: impl FnOnce(u32) -> Option<u32>,
) -> (PhoneRoute, Option<String>) {
    push_to_phone_via(&APPLE, settings, request, shell_pid).await
}

/// [`push_to_phone`] with Apple push sent through `apns`, so a test can point
/// it at a stand-in for Apple's host. `settings` is also where Apple push
/// reads the phones' tokens.
pub async fn push_to_phone_via(
    apns: &ApnsSender,
    settings: &SettingsDb,
    request: &NoticeRequest,
    shell_pid: impl FnOnce(u32) -> Option<u32>,
) -> (PhoneRoute, Option<String>) {
    let heading = match request.kind {
        NoticeKind::Attention => NotifyHeading::Attention,
        NoticeKind::LongCommand => NotifyHeading::LongCommand,
        NoticeKind::Question => return (PhoneRoute::ByBoard, None),
    };
    let failed = |e: String| {
        log::error!("phone notice: {e}");
        (PhoneRoute::Failed, Some(e))
    };
    let config = match notify_config(settings).await {
        Ok(config) => config,
        Err(e) => return failed(e),
    };
    let link = match settings.question_link().await {
        Ok(link) => link,
        Err(e) => return failed(e.to_string()),
    };
    let url = match (&request.target, link) {
        (
            NoticeTarget::Terminal {
                session: Some(session),
                ..
            },
            Some(link),
        ) => match shell_pid(*session) {
            Some(pid) => match hylla_mcp::notify::terminal_url(&link, *session, pid) {
                Ok(url) => Some(url),
                Err(e) => return failed(e.to_string()),
            },
            None => {
                log::info!(
                    "phone notice: session {session} is closed or not shared; sent with no tap target"
                );
                None
            }
        },
        _ => None,
    };
    let text = if request.body.trim().is_empty() {
        request.title.clone()
    } else {
        format!("{} · {}", request.title, request.body)
    };
    let push = match QuestionSummary::new(text, url) {
        Ok(push) => push,
        Err(e) => return failed(e.to_string()),
    };
    match hylla_mcp::notify::notify_push_via(apns, &config, Some(settings), heading, &push).await {
        Ok(NotifyReceipt::Sent { .. }) => (PhoneRoute::Sent, None),
        Ok(NotifyReceipt::Disabled) => (PhoneRoute::SinkOff, None),
        Err(e) => failed(e.to_string()),
    }
}

/// The desktop's own read of whether the person is at it.
fn presence(notices: &Notices) -> Presence {
    let (locked, idle_ms) = locked_and_idle();
    Presence::read(
        locked,
        idle_ms,
        notices.away_after_ms.get(),
        crate::modules::remote::live_connections().len(),
    )
}

#[cfg(target_os = "macos")]
fn locked_and_idle() -> (bool, u64) {
    (macos::screen_locked(), macos::idle_ms())
}

/// Only macOS is an MVP desktop; elsewhere the desktop always counts as in use,
/// so the phone hears only while a phone is on the link.
#[cfg(not(target_os = "macos"))]
fn locked_and_idle() -> (bool, u64) {
    (false, 0)
}

/// This run of the app, named in every notice it posts: macOS keeps notices
/// across a restart, and a click must tell an earlier run's from this one's.
static LAUNCH: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| uuid::Uuid::new_v4().to_string());

/// This run of the app's name; see [`notice_id`].
#[must_use]
pub fn launch() -> &'static str {
    &LAUNCH
}

/// A posted notice's identifier: this launch, then a fresh id. macOS keeps
/// notices across a restart, so a click that finds no target can tell one from
/// an earlier launch from one this launch let go.
#[must_use]
pub fn notice_id(launch: &str) -> String {
    format!("{launch}.{}", uuid::Uuid::new_v4())
}

/// Why a clicked notice has nothing left to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LostReason {
    /// Posted by an earlier run of the app.
    EarlierLaunch,
    /// One of the oldest, let go past the cap of notices kept.
    TooOld,
}

/// The event a click on a notice with nothing left to open arrives as,
/// carrying its [`LostReason`], so the person is told rather than left
/// wondering why nothing opened.
pub const NOTICE_LOST_EVENT: &str = "hylla:notice-lost";

/// Why a clicked notice `id` has no target left.
#[must_use]
pub fn why_no_target(id: &str, launch: &str) -> LostReason {
    match id.strip_prefix(launch) {
        Some(rest) if rest.starts_with('.') => LostReason::TooOld,
        _ => LostReason::EarlierLaunch,
    }
}

/// The shell desktop session `session` runs, when a phone can mirror that
/// session: the phone's tap names both, so an id handed to another shell since
/// is refused on the phone rather than opened.
pub(crate) fn shell_pid_of(session: u32) -> Option<u32> {
    crate::modules::pty::desktop_sessions()
        .into_iter()
        .find(|s| s.id == session)
        .map(|s| s.shell_pid)
        .filter(|&pid| pid != 0)
}

/// Posted desktop notices a click can still reach, oldest first, so a click
/// opens its own target and the map stays bounded. A notice with no target
/// (`None`) only brings the app forward.
#[derive(Debug)]
pub struct Targets {
    entries: std::collections::VecDeque<Posted>,
    cap: usize,
}

#[derive(Debug)]
struct Posted {
    id: String,
    target: Option<NoticeTarget>,
    /// macOS said it reached Notification Center.
    delivered: bool,
}

impl Targets {
    #[must_use]
    pub const fn new(cap: usize) -> Self {
        Self {
            entries: std::collections::VecDeque::new(),
            cap,
        }
    }

    /// Remembers `id`; past the cap the oldest goes, and the count evicted is
    /// returned so the caller can say so.
    pub fn insert(&mut self, id: String, target: Option<NoticeTarget>) -> usize {
        self.entries.push_back(Posted {
            id,
            target,
            delivered: false,
        });
        let over = self.entries.len().saturating_sub(self.cap);
        self.entries.drain(..over);
        over
    }

    pub fn mark_delivered(&mut self, id: &str) {
        if let Some(p) = self.entries.iter_mut().find(|p| p.id == id) {
            p.delivered = true;
        }
    }

    /// The target of a clicked notice, forgotten once taken: `None` when this
    /// run never posted `id` or let it go, `Some(None)` for a notice that only
    /// brings the app forward.
    pub fn take(&mut self, id: &str) -> Option<Option<NoticeTarget>> {
        let at = self.entries.iter().position(|p| p.id == id)?;
        self.entries.remove(at).map(|p| p.target)
    }

    /// Forgets every notice macOS delivered that Notification Center no longer
    /// shows: the person dismissed it, so no click can come. One not yet
    /// delivered stays, since its absence says nothing. Returns the count.
    pub fn prune(&mut self, still_shown: &std::collections::HashSet<String>) -> usize {
        let before = self.entries.len();
        self.entries
            .retain(|p| !p.delivered || still_shown.contains(&p.id));
        before - self.entries.len()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Whether `request` is a terminal's idle prompt that a board question asked
/// from that terminal already told the person about: unanswered, on a card
/// still on the board, and pushed to the phone
/// ([`WorkGraph::questions_covering`]). `terminal_name` names a desktop
/// session as its shell's environment does.
///
/// # Errors
/// The terminal could not be named or `work.db` could not be read.
async fn covered_by_board(
    work: &WorkGraph,
    request: &NoticeRequest,
    terminal_name: impl FnOnce(u32) -> Result<String, String>,
) -> Result<bool, String> {
    let NoticeTarget::Terminal {
        session: Some(session),
        ..
    } = request.target
    else {
        return Ok(false);
    };
    if !request.idle {
        return Ok(false);
    }
    let name = terminal_name(session)?;
    let open = work
        .questions_covering(&name)
        .await
        .map_err(|e| format!("could not tell whether a board question covers this wait: {e}"))?;
    Ok(!open.is_empty())
}

/// Decides where `request` goes, shows it on the desktop when that is the
/// route, and pushes it to the phone when that is. `show` is the desktop's
/// system notice; `shell_pid` finds the shell a session runs, for the phone's
/// tap target; `work` and `terminal_name` tell whether a board question from
/// the request's terminal already covers its wait. When that cannot be told,
/// a wait the phone is due is pushed anyway and the outcome says so. A system
/// notice that could not be shown never keeps the phone from hearing: each
/// device is attempted, and the outcome carries each one's failure. A phone
/// that is due starts its push at once, beside the desktop post, which can
/// wait a minute on macOS's first ask. When the phone was not due only
/// because the person is at the desk, it waits for the desktop's answer and
/// is pushed instead when the post failed, so the notice is never lost.
///
/// # Errors
/// A refused request, or a missing or unreadable Notices row.
#[allow(clippy::too_many_arguments)]
pub async fn deliver<Shown>(
    settings: &SettingsDb,
    work: &WorkGraph,
    request: &NoticeRequest,
    presence: impl FnOnce(&Notices) -> Presence,
    show: impl FnOnce(&NoticeRequest) -> Shown,
    shell_pid: impl FnOnce(u32) -> Option<u32>,
    terminal_name: impl FnOnce(u32) -> Result<String, String>,
) -> Result<NoticeOutcome, String>
where
    Shown: std::future::Future<Output = Result<(), PostError>>,
{
    check(request).map_err(|e| e.to_string())?;
    let notices = settings
        .notices()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| NoticeRefusal::Missing.to_string())?;
    let covered = covered_by_board(work, request, terminal_name).await;
    let (desktop, phone) = decide(
        &notices,
        request,
        presence(&notices),
        covered.as_ref().is_ok_and(|c| *c),
    );
    let showing = async {
        if desktop == DesktopRoute::System {
            show(request)
                .await
                .err()
                .inspect(|e| log::error!("desktop notice: {e}"))
        } else {
            None
        }
    };
    let (desktop_error, pushed) = if phone == PhoneRoute::Sent {
        let (shown, pushed) =
            futures_util::future::join(showing, push_to_phone(settings, request, shell_pid)).await;
        (shown, Some(pushed))
    } else {
        let shown = showing.await;
        // The phone held back only because the desktop would show it; the
        // desktop did not, so the phone is the one place left that can. A run
        // with no notification center shows nothing ever, and is no reason.
        let instead = phone == PhoneRoute::DesktopInUse
            && shown.as_ref().is_some_and(|e| *e != PostError::NoCentre);
        let pushed = if instead {
            log::warn!("notices: the system notice did not show, so the phone is told instead");
            Some(push_to_phone(settings, request, shell_pid).await)
        } else {
            None
        };
        (shown, pushed)
    };
    let board_unchecked = pushed.is_some() && covered.is_err();
    match (&covered, pushed.is_some()) {
        // Unknown whether the person already heard: telling them twice beats
        // telling them nothing. The reason is technical, so it goes to the
        // log; the outcome only says the board went unchecked.
        (Err(e), true) => log::error!("phone notice: {e}; pushed without checking the board"),
        (Err(e), false) => log::warn!("notices: {e}; the phone was not due a push anyway"),
        (Ok(_), _) => {}
    }
    let (phone, phone_error) = pushed.unwrap_or((phone, None));
    // Kinds and routes only: the text can name a command or a path.
    log::info!(
        "notices: {:?} went to desktop {desktop:?}, phone {phone:?}",
        request.kind
    );
    Ok(NoticeOutcome {
        desktop,
        desktop_error,
        phone,
        phone_error,
        board_unchecked,
    })
}

fn show_on_desktop(app: &tauri::AppHandle, request: &NoticeRequest) -> Result<(), PostError> {
    system_notice(
        app,
        &request.title,
        &request.body,
        Some(request.target.clone()),
    )
}

/// The prefix of every bundle identifier a build an agent drives runs as: a
/// lane's slot (`app.hylla.test.slot<k>`), the shared front-end build
/// (`app.hylla.test.shared`) and a test suite's background launch
/// (`app.hylla.test.bg-…`). One prefix, so a test build never needs a list
/// of its kinds to be told from the developer's own app.
const TEST_BUILD_PREFIX: &str = "app.hylla.test.";

/// Whether `identifier` names a lane's test build.
#[must_use]
pub fn is_test_build(identifier: &str) -> bool {
    identifier.starts_with(TEST_BUILD_PREFIX)
}

/// Whether this build runs unseen, behind the developer's own work: a lane's
/// test build, or any build carrying the in-app WebDriver. Such a build puts
/// nothing in front of them. Its system notice would read exactly as the real
/// app's, and a click on it would bring the test window over their work.
#[must_use]
pub fn runs_unseen(identifier: &str) -> bool {
    cfg!(feature = "wdio") || is_test_build(identifier)
}

/// One system notice; a click opens `target`, or only brings the app forward.
/// A build that [`runs_unseen`] shows none: the webview still lists the
/// notice in-app.
fn system_notice(
    app: &tauri::AppHandle,
    title: &str,
    body: &str,
    target: Option<NoticeTarget>,
) -> Result<(), PostError> {
    post_unless_unseen(&app.config().identifier, || {
        post_system_notice(app, title, body, target)
    })
}

/// Runs `post` unless the build named `identifier` [`runs_unseen`]. Apart
/// from [`system_notice`] so a test can watch whether `post` runs: a test
/// process has no notification center to read back.
fn post_unless_unseen(
    identifier: &str,
    post: impl FnOnce() -> Result<(), PostError>,
) -> Result<(), PostError> {
    if runs_unseen(identifier) {
        log::info!("notices: a build that runs unseen shows no system notice");
        return Ok(());
    }
    post()
}

/// What a click on a system notice does: brings the main window forward with
/// `raise`, unless the build named `identifier` [`runs_unseen`], then tells
/// the webview what to open with `tell`. A notice an earlier test run left in
/// Notification Center reads as the real app's, so a click on it must not put
/// the test window over the developer's work.
#[cfg(any(target_os = "macos", test))]
fn answer_click(
    identifier: &str,
    raise: impl FnOnce() -> Result<(), String>,
    tell: impl FnOnce() -> Result<(), String>,
) {
    if runs_unseen(identifier) {
        log::info!("notices: a build that runs unseen stays behind on a click");
    } else if let Err(e) = raise() {
        log::error!("notices: could not bring the window forward: {e}");
    }
    if let Err(e) = tell() {
        log::error!("notices: the window was not told what the click was for: {e}");
    }
}

/// Clears with `clear` every notice an earlier build left, when the build
/// named `identifier` [`runs_unseen`]. A click on a notice makes macOS itself
/// bring the app that posted it to the front, before any code here runs. A
/// test build posts none, so any it finds are an earlier build's, and none is
/// left that reads as the real app's. Returns whether it cleared.
#[cfg(any(target_os = "macos", test))]
fn clear_earlier_if_unseen(identifier: &str, clear: impl FnOnce()) -> bool {
    if !runs_unseen(identifier) {
        return false;
    }
    clear();
    log::info!("notices: a build that runs unseen cleared its earlier notices");
    true
}

/// On macOS every system notice the app shows goes through here, never the
/// notification plugin: both post to one `NSUserNotificationCenter`, which
/// holds one delegate, and the plugin's own would take the clicks meant for
/// ours.
#[cfg(target_os = "macos")]
fn post_system_notice(
    app: &tauri::AppHandle,
    title: &str,
    body: &str,
    target: Option<NoticeTarget>,
) -> Result<(), PostError> {
    macos::post(app, title, body, target)
}

/// Hears clicks on this app's system notices from launch, including notices an
/// earlier run left in Notification Center. Call from app setup.
#[cfg(target_os = "macos")]
pub fn install(app: &tauri::AppHandle) {
    macos::install(app);
}

/// Elsewhere the notification plugin posts, and a click only brings the app
/// forward, so there is nothing to hear.
#[cfg(not(target_os = "macos"))]
pub fn install(_app: &tauri::AppHandle) {}

#[cfg(not(target_os = "macos"))]
fn post_system_notice(
    app: &tauri::AppHandle,
    title: &str,
    body: &str,
    _target: Option<NoticeTarget>,
) -> Result<(), PostError> {
    use tauri_plugin_notification::NotificationExt;
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| PostError::Failed(e.to_string()))
}

/// A system notice outside the Notices choices: an agent's finished turn, a
/// phone asking to pair. A click opens `target` when there is one. Async, so
/// the wait for macOS's answer never holds the main thread.
#[tauri::command]
pub async fn hylla_system_notice(
    app: tauri::AppHandle,
    title: String,
    body: String,
    target: Option<NoticeTarget>,
) -> Result<(), PostError> {
    if title.trim().is_empty() {
        return Err(PostError::Failed(NoticeRefusal::EmptyTitle.to_string()));
    }
    off_the_runtime(move || system_notice(&app, &title, &body, target)).await
}

/// Runs a system notice's post on a thread kept for blocking work: the post
/// waits for macOS's answers, and no async worker may wait.
async fn off_the_runtime(
    post: impl FnOnce() -> Result<(), PostError> + Send + 'static,
) -> Result<(), PostError> {
    tauri::async_runtime::spawn_blocking(post)
        .await
        .map_err(|e| PostError::Failed(format!("the system notice's thread failed: {e}")))?
}

/// Why a system notice did not show. The webview reads `kind` to tell a
/// standing refusal, which it says once, from a failure of this one post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostError {
    /// macOS gives this process no notification center: it runs outside an
    /// app bundle, so no notice of it can ever show.
    NoCentre,
    /// The person turned Hylla's notices off, or said no when asked.
    Refused,
    /// The notice was not confirmed as shown in time. Either the main thread
    /// never took it and it was cancelled, or it took it and did not confirm
    /// within the bound, so it may still show late.
    TimedOut,
    /// macOS is still asking the person whether Hylla may show notices, and
    /// this post's wait for the answer ran out.
    Asking,
    /// Anything else, in words the person can read.
    Failed(String),
}

impl PostError {
    /// The name the webview tells the reasons apart by.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NoCentre => "no_centre",
            Self::Refused => "refused",
            Self::TimedOut => "timed_out",
            Self::Asking => "asking",
            Self::Failed(_) => "failed",
        }
    }
}

impl std::fmt::Display for PostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoCentre => "macOS gives this process no notification center (it is not an app bundle); nothing was shown",
            Self::Refused => "macOS does not let Hylla show notices: System Settings > Notifications > Hylla",
            Self::TimedOut => "the notice was not confirmed as shown in time; it may still show late",
            Self::Asking => "macOS is asking whether Hylla may show notices; answer it, and the next notice shows",
            Self::Failed(why) => why,
        })
    }
}

impl std::error::Error for PostError {}

/// On the wire: `{ "kind": "refused", "message": "…" }`.
impl Serialize for PostError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut wire = serializer.serialize_struct("PostError", 2)?;
        wire.serialize_field("kind", self.kind())?;
        wire.serialize_field("message", &self.to_string())?;
        wire.end()
    }
}

/// Who acts on a notice handed to the main thread: the main thread, which
/// shows it, or the poster, which stopped waiting. Exactly one wins, so a
/// notice reported as not shown never shows late.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Default)]
struct Handover(Arc<std::sync::atomic::AtomicU8>);

#[cfg(any(target_os = "macos", test))]
impl Handover {
    const WAITING: u8 = 0;
    const TAKEN: u8 = 1;
    const CANCELLED: u8 = 2;

    fn claim(&self, to: u8) -> bool {
        use std::sync::atomic::Ordering;
        self.0
            .compare_exchange(Self::WAITING, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// The main thread's claim: whether it may show the notice.
    fn take(&self) -> bool {
        self.claim(Self::TAKEN)
    }

    /// The poster's claim once its wait ran out: whether the notice is
    /// cancelled. False when the main thread already took it.
    fn cancel(&self) -> bool {
        self.claim(Self::CANCELLED)
    }
}

/// The main thread's word on a notice handed to it. Past `wait` the poster
/// cancels it; when the main thread took it first, its answer gets one more
/// `wait`, and past that the post is reported as timed out, so a main thread
/// that hangs never holds the poster.
#[cfg(any(target_os = "macos", test))]
fn handed_answer(
    handed: &std::sync::mpsc::Receiver<Result<(), PostError>>,
    handover: &Handover,
    wait: std::time::Duration,
) -> Result<(), PostError> {
    use std::sync::mpsc::RecvTimeoutError;
    let dropped =
        || PostError::Failed("the main thread dropped the notice before macOS had it".to_owned());
    match handed.recv_timeout(wait) {
        Ok(shown) => shown,
        Err(RecvTimeoutError::Timeout) if handover.cancel() => Err(PostError::TimedOut),
        // The main thread took it as the wait ran out; its answer is moments away.
        Err(RecvTimeoutError::Timeout) => match handed.recv_timeout(wait) {
            Ok(shown) => shown,
            Err(RecvTimeoutError::Timeout) => Err(PostError::TimedOut),
            Err(RecvTimeoutError::Disconnected) => Err(dropped()),
        },
        Err(RecvTimeoutError::Disconnected) => Err(dropped()),
    }
}

/// Hands the person's answer to the ask that is out; called once.
#[cfg(any(target_os = "macos", test))]
type AskAnswer = Box<dyn FnOnce(Result<bool, PostError>) + Send>;

/// One ask of the person at a time. macOS shows one prompt, so every post
/// made while it is out waits on that same answer instead of asking again.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Default)]
struct OneAsk(Arc<(std::sync::Mutex<AskRounds>, std::sync::Condvar)>);

#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
struct AskRounds {
    /// How many asks were started.
    started: u64,
    /// The ask still waiting on the person, by its number, and when it
    /// started.
    out: Option<(u64, std::time::Instant)>,
    /// The newest answer, with the number of its ask.
    answered: Option<(u64, Result<bool, PostError>)>,
    /// How many posts wait on an answer now.
    waiting: usize,
}

#[cfg(any(target_os = "macos", test))]
impl OneAsk {
    fn rounds(&self) -> std::sync::MutexGuard<'_, AskRounds> {
        let (rounds, _) = &*self.0;
        rounds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The person's answer: from the ask that is out, or from a new one that
    /// `start` makes and hands the given [`AskAnswer`]. Waits up to `bound`.
    /// An ask out longer than `stale` is given up and a new one started, so
    /// an ask macOS never answers holds no later post.
    ///
    /// # Errors
    /// [`PostError::Asking`] when the person has not answered within `bound`;
    /// otherwise what the ask answered.
    fn answer(
        &self,
        start: impl FnOnce(AskAnswer),
        bound: std::time::Duration,
        stale: std::time::Duration,
    ) -> Result<bool, PostError> {
        let mut rounds = self.rounds();
        let mine = if let Some((out, _)) = rounds.out.filter(|(_, at)| at.elapsed() < stale) {
            out
        } else {
            rounds.started += 1;
            let mine = rounds.started;
            rounds.out = Some((mine, std::time::Instant::now()));
            drop(rounds);
            let me = self.clone();
            start(Box::new(move |said| me.settle(mine, said)));
            rounds = self.rounds();
            mine
        };
        rounds.waiting += 1;
        let (_, answered) = &*self.0;
        let (mut rounds, _) = answered
            .wait_timeout_while(
                rounds,
                bound,
                |r| !matches!(&r.answered, Some((n, _)) if *n >= mine),
            )
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rounds.waiting -= 1;
        match &rounds.answered {
            Some((n, said)) if *n >= mine => said.clone(),
            _ => Err(PostError::Asking),
        }
    }

    fn settle(&self, round: u64, said: Result<bool, PostError>) {
        let mut rounds = self.rounds();
        if rounds.out.is_some_and(|(n, _)| n == round) {
            rounds.out = None;
        }
        if rounds.answered.as_ref().is_none_or(|(n, _)| *n < round) {
            rounds.answered = Some((round, said));
        }
        drop(rounds);
        let (_, answered) = &*self.0;
        answered.notify_all();
    }

    /// How many posts wait on an answer now.
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.rounds().waiting
    }
}

/// What macOS says about Hylla's notices
/// (`UNAuthorizationStatus`), as [`post_verdict`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authorization {
    /// The person was never asked.
    NotDetermined,
    /// The person turned Hylla's notices off.
    Denied,
    /// Notices show: authorized, provisional or ephemeral.
    Allowed,
    /// A status this build does not know.
    Unknown(isize),
}

impl Authorization {
    /// Reads `UNAuthorizationStatus`'s raw value.
    #[must_use]
    pub fn from_raw(status: isize) -> Self {
        match status {
            0 => Self::NotDetermined,
            1 => Self::Denied,
            2..=4 => Self::Allowed,
            other => Self::Unknown(other),
        }
    }
}

/// Whether a system notice may be posted, from what macOS said: `status` is
/// the read of Hylla's notice settings, or why it could not be read. A person
/// never asked is asked once with `ask`, which answers whether they allowed
/// it. Apart from the platform calls, so a test can prove it: a test process
/// has no notification center.
///
/// # Errors
/// macOS refuses Hylla's notices, the person said no or has not answered yet,
/// or macOS could not be asked.
pub fn post_verdict(
    status: Result<Authorization, PostError>,
    ask: impl FnOnce() -> Result<bool, PostError>,
) -> Result<(), PostError> {
    match status? {
        Authorization::Allowed => Ok(()),
        Authorization::Denied => Err(PostError::Refused),
        Authorization::NotDetermined => {
            if ask()? {
                Ok(())
            } else {
                Err(PostError::Refused)
            }
        }
        Authorization::Unknown(raw) => {
            // A newer status than this build knows; posting shows whether it
            // lets notices through, and the log says what it was.
            log::warn!(
                "notices: macOS gave an authorization status this build does not know: {raw}"
            );
            Ok(())
        }
    }
}

/// The declared choices and what ships, so the settings page can show a
/// missing row and offer the shipped one.
#[derive(Debug, Serialize)]
pub struct NoticesView {
    pub notices: Option<Notices>,
    pub shipped: Notices,
}

#[tauri::command]
pub async fn hylla_notices_get(state: State<'_, HyllaState>) -> Result<NoticesView, String> {
    Ok(NoticesView {
        notices: state
            .settings()
            .notices()
            .await
            .map_err(|e| e.to_string())?,
        shipped: hylla_settings::shipped_notices().map_err(|e| e.to_string())?,
    })
}

#[derive(Debug, Serialize)]
pub struct NoticeReadSyncView {
    pub preference: Option<hylla_settings::NoticeReadSync>,
}

#[tauri::command]
pub async fn hylla_notice_read_sync_get(
    state: State<'_, HyllaState>,
) -> Result<NoticeReadSyncView, String> {
    Ok(NoticeReadSyncView {
        preference: state
            .settings()
            .notice_read_sync()
            .await
            .map_err(|e| e.to_string())?,
    })
}

#[tauri::command]
pub async fn hylla_notice_read_sync_set(
    app: tauri::AppHandle,
    state: State<'_, HyllaState>,
    preference: hylla_settings::NoticeReadSync,
) -> Result<(), String> {
    notice_read_sync_set_told(&app, state.settings(), &preference).await
}

pub(crate) async fn notice_read_sync_set_told<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    settings: &hylla_settings::SettingsDb,
    preference: &hylla_settings::NoticeReadSync,
) -> Result<(), String> {
    settings
        .notice_read_sync_set(preference)
        .await
        .map_err(|e| e.to_string())?;
    use tauri::Emitter;
    app.emit(NOTICES_CHANGED_EVENT, ())
        .map_err(|e| format!("Read sync was saved, but the windows were not told: {e}"))
}

/// The event every window hears after the choices change, so the main window
/// re-reads them without a reload.
pub const NOTICES_CHANGED_EVENT: &str = "hylla:notices-changed";

#[tauri::command]
pub async fn hylla_notices_set(
    app: tauri::AppHandle,
    state: State<'_, HyllaState>,
    notices: Notices,
) -> Result<(), String> {
    state
        .settings()
        .notices_set(&notices)
        .await
        .map_err(|e| e.to_string())?;
    use tauri::Emitter;
    if let Err(e) = app.emit(NOTICES_CHANGED_EVENT, ()) {
        log::error!("notices: saved, but the windows were not told: {e}");
    }
    Ok(())
}

#[tauri::command]
pub async fn hylla_notice_post(
    app: tauri::AppHandle,
    state: State<'_, HyllaState>,
    request: NoticeRequest,
) -> Result<NoticeOutcome, String> {
    deliver(
        state.settings(),
        state.work(),
        &request,
        presence,
        |r| {
            let (app, r) = (app.clone(), r.clone());
            off_the_runtime(move || show_on_desktop(&app, &r))
        },
        shell_pid_of,
        crate::modules::pty::ids::identity,
    )
    .await
}

#[cfg(test)]
mod tests;
