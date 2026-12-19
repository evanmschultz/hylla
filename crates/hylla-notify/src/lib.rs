//! Phone push when the orchestrator asks the developer a question, or a
//! terminal needs them.
//!
//! The sinks are DECLARED ([`hylla_config::NotifyConfig`]); nothing here names
//! a host but Apple's own push service. One notifier, every declared sink: a
//! notice goes to ntfy and to Apple push alike while both are declared.
//!
//! What leaves the machine is bounded per sink. ntfy carries the one-line
//! title and an optional link: [`QuestionSummary`] has no field an explanation
//! could ride in, because a public relay such as ntfy.sh can read every
//! message. Apple push carries only fixed words and the tap link ([`apns`]),
//! since Apple reads every payload too.
//!
//! Failure is loud: a typed [`NotifyError`], logged at WARN here. The question
//! is already on the board when this runs, so the caller reports the failure
//! and never rolls the write back.

pub mod apns;

use std::time::Duration;

use hylla_config::{ConfigError, NotifyConfig, NtfySink, resolve_secret_from_env};
use hylla_settings::SettingsDb;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use thiserror::Error;
use url::Url;

use apns::{ApnsReason, ApnsSender};

/// The notification title every question push carries; the question itself is
/// the message line under it.
const QUESTION_HEADING: &str = "Hylla has a question";

/// What a push may carry: the one-line title and where a tap should go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionSummary {
    title: String,
    link: Option<Url>,
}

impl QuestionSummary {
    /// # Errors
    /// [`NotifyError::EmptyTitle`] for a blank title and
    /// [`NotifyError::MultiLineTitle`] for one holding a line break — a second
    /// line is how an explanation would leak into a push, and cutting it off
    /// would be a silent truncation.
    pub fn new(title: impl Into<String>, link: Option<Url>) -> Result<Self, NotifyError> {
        let title = title.into().trim().to_owned();
        if title.is_empty() {
            return Err(NotifyError::EmptyTitle);
        }
        if title.contains(['\n', '\r']) {
            return Err(NotifyError::MultiLineTitle);
        }
        Ok(Self { title, link })
    }

    /// The one-line title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The tap target, if any: the one thing an Apple push carries besides
    /// fixed words, so the phone opens the question or terminal and reads the
    /// rest over the link.
    #[must_use]
    pub fn link(&self) -> Option<&Url> {
        self.link.as_ref()
    }
}

/// The host part of every question link; the phone opens the question named
/// by the `id` query parameter (`app/src/mobile/questionLink.ts`).
const QUESTION_LINK_HOST: &str = "question";
/// The host part of every terminal link; the phone opens the desktop terminal
/// session named by the `id` and `pid` query parameters.
const TERMINAL_LINK_HOST: &str = "terminal";
/// The query parameter holding what the link opens.
const LINK_ID: &str = "id";
/// The query parameter naming the shell process the terminal ran: the shell
/// outlives a desktop app restart, and an id alone may be handed out again.
const LINK_PID: &str = "pid";

/// `<scheme>://question?id=<node id>`: the tap target opening `question` in the
/// phone app `link` names. The id rides percent-encoded in the query because a
/// node id holds `/` and `@`.
///
/// # Errors
/// [`NotifyError::Header`] naming `link` when the scheme cannot start a URL.
pub fn question_url(
    link: &hylla_settings::QuestionLink,
    question: &str,
) -> Result<Url, NotifyError> {
    tap_url(link, QUESTION_LINK_HOST, question)
}

/// `<scheme>://terminal?id=<session id>&pid=<shell pid>`: the tap target
/// opening terminal session `session`, while it still runs shell `shell_pid`,
/// in the phone app `link` names.
///
/// # Errors
/// [`NotifyError::Header`] naming `link` when the scheme cannot start a URL.
pub fn terminal_url(
    link: &hylla_settings::QuestionLink,
    session: u32,
    shell_pid: u32,
) -> Result<Url, NotifyError> {
    let mut url = tap_url(link, TERMINAL_LINK_HOST, &session.to_string())?;
    url.query_pairs_mut()
        .append_pair(LINK_PID, &shell_pid.to_string());
    Ok(url)
}

fn tap_url(link: &hylla_settings::QuestionLink, host: &str, id: &str) -> Result<Url, NotifyError> {
    let mut url = Url::parse(&format!("{}://{host}", link.scheme()))
        .map_err(|_| NotifyError::Header { what: "link" })?;
    url.query_pairs_mut().append_pair(LINK_ID, id);
    Ok(url)
}

/// What a notify attempt did when it did not fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyReceipt {
    /// `notify.enabled = false`; no request was made.
    Disabled,
    /// Every declared sink took the notice.
    Sent {
        /// One entry per declared sink, in the order they were sent.
        sinks: Vec<SinkReceipt>,
    },
}

/// What one sink did with the notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkReceipt {
    /// The ntfy server answered 2xx.
    Ntfy {
        /// The HTTP status it returned.
        status: u16,
    },
    /// Apple accepted the notice for every registered phone.
    Apns {
        /// How many phones it was sent to.
        phones: usize,
    },
}

/// One phone Apple push did not reach.
#[derive(Debug)]
pub struct PhoneFailure {
    /// The paired phone's id.
    pub device_id: String,
    /// Why.
    pub error: NotifyError,
    /// Apple said the token is dead, so it was forgotten; the phone must
    /// register again.
    pub token_dropped: bool,
}

/// Every way a push can fail. None renders an ntfy URL, a token, a key or a
/// key path: an ntfy topic name is itself a credential on a public server.
#[derive(Debug, Error)]
pub enum NotifyError {
    /// The question has no title to send.
    #[error("question title is empty; nothing to notify")]
    EmptyTitle,
    /// The title spans lines.
    #[error("question title has a line break; a push carries only a one-line title")]
    MultiLineTitle,
    /// The declared token variable is unset or blank.
    #[error("notify token unavailable: {0}")]
    Token(#[source] ConfigError),
    /// A header could not carry the value (a token or link with bytes HTTP
    /// forbids). `what` names the header only.
    #[error("notify {what} is not a valid HTTP header value")]
    Header { what: &'static str },
    /// The bounded client could not be built.
    #[error("notify client could not be built: {0}")]
    Client(String),
    /// The sink did not answer inside the declared bounds.
    #[error(
        "notify sink did not answer in time (timeout_ms {timeout_ms}, \
         connect_timeout_ms {connect_timeout_ms})"
    )]
    Timeout {
        timeout_ms: u64,
        connect_timeout_ms: u64,
    },
    /// The request failed before any response.
    #[error("notify request failed: {0}")]
    Transport(String),
    /// The sink answered, but not 2xx.
    #[error("notify sink refused the push: HTTP {status}")]
    Rejected { status: u16 },
    /// Apple push is declared, but this host holds no `settings.db` to read
    /// the phones' tokens from.
    #[error("Apple push is declared, but this host has no settings store holding phone tokens")]
    NoDeviceStore,
    /// The phones' tokens could not be read.
    #[error("the Apple push phone tokens could not be read: {0}")]
    DeviceStore(#[source] hylla_settings::SettingsError),
    /// Apple push is declared, but no paired phone has sent a token yet.
    #[error("Apple push is declared, but no paired phone has registered a push token")]
    NoApnsDevice,
    /// A declared APNs variable (team id, key id or key path) is unset.
    #[error("Apple push credential unavailable: {0}")]
    ApnsCredential(#[source] ConfigError),
    /// A declared APNs variable has no value in any place the sender looked.
    /// `looked_in` names those places; the value is never rendered.
    #[error(
        "Apple push credential unavailable: `{var}` is unset or blank in {looked_in}; \
         export it in your shell's startup file (its value is never logged, stored, \
         or placed in an error)"
    )]
    ApnsCredentialAbsent {
        var: String,
        looked_in: &'static str,
    },
    /// The signing key could not be read or used. `var` names the variable
    /// holding its path; the path and the key are never rendered.
    #[error("the Apple push signing key named by `{var}` cannot be used: {reason}")]
    ApnsKey { var: String, reason: &'static str },
    /// Apple answered, but refused the notice.
    #[error("Apple refused the push: HTTP {status} {reason}")]
    ApnsRejected { status: u16, reason: ApnsReason },
    /// Apple push failed for some of the registered phones.
    #[error("Apple push failed for {} of {total} phones: {}", failures.len(), describe_phones(failures))]
    Phones {
        /// Phones it was sent to.
        total: usize,
        /// The ones it did not reach.
        failures: Vec<PhoneFailure>,
    },
    /// Several sinks were declared and at least one failed. Sinks in
    /// `delivered` did take the notice.
    #[error("{} of the declared notify sinks failed (delivered: {}): {}", failures.len(), describe_receipts(delivered), describe_errors(failures))]
    Sinks {
        delivered: Vec<SinkReceipt>,
        failures: Vec<NotifyError>,
    },
}

fn describe_phones(failures: &[PhoneFailure]) -> String {
    failures
        .iter()
        .map(|f| {
            let dropped = if f.token_dropped {
                " (token dropped)"
            } else {
                ""
            };
            format!("phone {}: {}{dropped}", f.device_id, f.error)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn describe_receipts(receipts: &[SinkReceipt]) -> String {
    if receipts.is_empty() {
        return "none".to_owned();
    }
    receipts
        .iter()
        .map(|r| match r {
            SinkReceipt::Ntfy { .. } => "ntfy",
            SinkReceipt::Apns { .. } => "apns",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe_errors(errors: &[NotifyError]) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// Pushes `question` to every declared sink, Apple push through `apns`
/// ([`ApnsSender::apple`] outside tests).
///
/// Disabled sends nothing and says so in the receipt. Every error is also
/// logged at WARN, so a caller that only records the error still leaves a
/// trace in the log. `devices` is where Apple push finds the phones' tokens.
///
/// # Errors
/// See [`NotifyError`].
pub async fn notify_question(
    apns: &ApnsSender,
    config: &NotifyConfig,
    devices: Option<&SettingsDb>,
    question: &QuestionSummary,
) -> Result<NotifyReceipt, NotifyError> {
    let result = notify_push_via(apns, config, devices, NotifyHeading::Question, question).await;
    if let Err(err) = &result {
        tracing::warn!(error = %err, "question push failed; the question is still on the board");
    }
    result
}

/// The fixed line a push shows above its one-line title. A closed set, so no
/// caller can put free text where a relay reads it as a header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyHeading {
    /// A board question waits.
    Question,
    /// Someone else commented on a board card.
    Comment,
    /// A terminal waits for the person.
    Attention,
    /// A long command ended.
    LongCommand,
    /// One agent lost its board server.
    BoardLost,
    /// Several agents lost their board servers together.
    BoardsLost,
}

impl NotifyHeading {
    fn text(self) -> &'static str {
        match self {
            Self::Question => QUESTION_HEADING,
            Self::Comment => "New comment on a card",
            Self::Attention => "A terminal needs you",
            Self::LongCommand => "A command finished",
            Self::BoardLost => "An agent has had no board for 10 minutes",
            Self::BoardsLost => "Several agents have had no board for 10 minutes",
        }
    }

    /// The whole of what Apple push shows: fixed words, never the notice's
    /// own text, which Apple could read.
    fn apns_body(self) -> &'static str {
        match self {
            Self::Question => "A card needs you",
            Self::Comment
            | Self::Attention
            | Self::LongCommand
            | Self::BoardLost
            | Self::BoardsLost => self.text(),
        }
    }
}

/// Pushes one notice to every declared sink under `heading`, Apple push
/// through `apns` ([`ApnsSender::apple`] outside tests). Every declared sink
/// is tried, so one sink failing never keeps the notice from the other.
///
/// Disabled sends nothing and says so in the receipt. The caller logs a
/// failure: only it knows what the person still sees without the push.
///
/// # Errors
/// The one sink's own error when it was the only one declared, else
/// [`NotifyError::Sinks`].
pub async fn notify_push_via(
    apns: &ApnsSender,
    config: &NotifyConfig,
    devices: Option<&SettingsDb>,
    heading: NotifyHeading,
    push: &QuestionSummary,
) -> Result<NotifyReceipt, NotifyError> {
    let sink = match config {
        NotifyConfig::Disabled => return Ok(NotifyReceipt::Disabled),
        NotifyConfig::Enabled(sink) => sink,
    };
    let timeouts = Timeouts {
        timeout_ms: sink.timeout_ms.value.get(),
        connect_timeout_ms: sink.connect_timeout_ms.value.get(),
    };
    let mut delivered = Vec::new();
    let mut failures = Vec::new();
    if let Some(ntfy) = &sink.ntfy {
        // WHY allow: ntfy keeps sending beside Apple push until its gates pass.
        #[allow(deprecated)]
        let sent = send_ntfy(ntfy, timeouts, heading, push).await;
        match sent {
            Ok(receipt) => delivered.push(receipt),
            Err(e) => failures.push(e),
        }
    }
    if let Some(declared) = &sink.apns {
        let sent = match devices {
            Some(devices) => apns.send(declared, timeouts, devices, heading, push).await,
            None => Err(NotifyError::NoDeviceStore),
        };
        match sent {
            Ok(receipt) => delivered.push(receipt),
            Err(e) => failures.push(e),
        }
    }
    match (failures.len(), delivered.is_empty()) {
        (0, _) => Ok(NotifyReceipt::Sent { sinks: delivered }),
        (1, true) => Err(failures.remove(0)),
        _ => Err(NotifyError::Sinks {
            delivered,
            failures,
        }),
    }
}

/// The declared bounds every sink's requests run under.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeouts {
    pub(crate) timeout_ms: u64,
    pub(crate) connect_timeout_ms: u64,
}

impl Timeouts {
    fn client(self) -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .timeout(Duration::from_millis(self.timeout_ms))
            .connect_timeout(Duration::from_millis(self.connect_timeout_ms))
    }

    fn sent_error(self, e: &reqwest::Error) -> NotifyError {
        if e.is_timeout() {
            NotifyError::Timeout {
                timeout_ms: self.timeout_ms,
                connect_timeout_ms: self.connect_timeout_ms,
            }
        } else {
            NotifyError::Transport(sanitized(e))
        }
    }
}

/// The error's text with every URL stripped, walking its sources: reqwest's
/// own `Display` stops at "error sending request".
fn sanitized(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    if let Some(url) = e.url() {
        text = text.replace(url.as_str(), "<url>");
    }
    let mut source = std::error::Error::source(e);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// ntfy header publish: POST to the topic URL, message as the plain-text body,
/// `Title`/`Click` as headers, `Authorization: Bearer` for a token
/// (<https://docs.ntfy.sh/publish>). The body carries the one-line title, so
/// UTF-8 needs no RFC 2047 header encoding.
#[deprecated(note = "ntfy is deprecated: Apple push replaces it")]
async fn send_ntfy(
    sink: &NtfySink,
    timeouts: Timeouts,
    heading: NotifyHeading,
    question: &QuestionSummary,
) -> Result<SinkReceipt, NotifyError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert("Title", HeaderValue::from_static(heading.text()));
    if let Some(link) = question.link() {
        let value = HeaderValue::from_str(link.as_str())
            .map_err(|_| NotifyError::Header { what: "link" })?;
        headers.insert("Click", value);
    }
    if let Some(name) = &sink.token_env_var {
        let token = resolve_secret_from_env(&name.value).map_err(NotifyError::Token)?;
        let mut value = HeaderValue::from_str(&format!("Bearer {}", token.trim()))
            .map_err(|_| NotifyError::Header { what: "token" })?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    }

    let client = timeouts
        .client()
        .build()
        .map_err(|e| NotifyError::Client(e.without_url().to_string()))?;

    let response = client
        .post(sink.url.value.clone())
        .headers(headers)
        .body(question.title().to_owned())
        .send()
        .await
        .map_err(|e| timeouts.sent_error(&e.without_url()))?;

    let status = response.status();
    if !status.is_success() {
        return Err(NotifyError::Rejected {
            status: status.as_u16(),
        });
    }
    Ok(SinkReceipt::Ntfy {
        status: status.as_u16(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_outage_apple_payload_has_no_names_count_or_link() {
        for (heading, title, body) in [
            (
                NotifyHeading::BoardLost,
                "ashoka2 has had no board for 10 minutes",
                "An agent has had no board for 10 minutes",
            ),
            (
                NotifyHeading::BoardsLost,
                "2 agents have had no board for 10 minutes: ashoka2, aurelius3",
                "Several agents have had no board for 10 minutes",
            ),
        ] {
            let summary = QuestionSummary::new(title, None).expect("one line");
            let bytes = apns::payload(heading, &summary);
            let wire: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
            assert_eq!(
                wire,
                serde_json::json!({"aps":{"alert":{"title":"Hylla","body":body}}})
            );
        }
    }
}
