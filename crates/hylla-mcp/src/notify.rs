//! Phone push when the orchestrator asks the developer a question.
//!
//! The sink is DECLARED ([`hylla_config::NotifyConfig`]); nothing here names a
//! host. Only the question's one-line title and an optional link leave the
//! machine: [`QuestionSummary`] has no field an explanation could ride in,
//! because a public relay such as ntfy.sh can read every message.
//!
//! Failure is loud: a typed [`NotifyError`], logged at WARN here. The question
//! is already on the board when this runs, so the caller reports the failure
//! and never rolls the write back.

use std::time::Duration;

use hylla_config::{ConfigError, NotifyConfig, NotifyKind, NotifySink, resolve_secret_from_env};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use thiserror::Error;
use url::Url;

/// The notification title every question push carries; the question itself is
/// the message line under it.
const NTFY_TITLE: &str = "Hylla has a question";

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

    /// The tap target, if any.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyReceipt {
    /// `notify.enabled = false`; no request was made.
    Disabled,
    /// The sink answered 2xx.
    Sent {
        /// The HTTP status the sink returned.
        status: u16,
    },
}

/// Every way a push can fail. None renders the sink URL or the token: an ntfy
/// topic name is itself a credential on a public server.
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
}

/// Pushes `question` to the declared sink.
///
/// Disabled sends nothing and says so in the receipt. Every error is also
/// logged at WARN, so a caller that only records the error still leaves a
/// trace in the log.
///
/// # Errors
/// See [`NotifyError`].
pub async fn notify_question(
    config: &NotifyConfig,
    question: &QuestionSummary,
) -> Result<NotifyReceipt, NotifyError> {
    let result = notify_push(config, NotifyHeading::Question, question).await;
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
}

impl NotifyHeading {
    fn text(self) -> &'static str {
        match self {
            Self::Question => NTFY_TITLE,
            Self::Comment => "New comment on a card",
            Self::Attention => "A terminal needs you",
            Self::LongCommand => "A command finished",
        }
    }
}

/// Pushes one notice to the declared sink under `heading`.
///
/// Disabled sends nothing and says so in the receipt. The caller logs a
/// failure: only it knows what the person still sees without the push.
///
/// # Errors
/// See [`NotifyError`].
pub async fn notify_push(
    config: &NotifyConfig,
    heading: NotifyHeading,
    push: &QuestionSummary,
) -> Result<NotifyReceipt, NotifyError> {
    let sink = match config {
        NotifyConfig::Disabled => return Ok(NotifyReceipt::Disabled),
        NotifyConfig::Enabled(sink) => sink,
    };
    match sink.kind.value {
        NotifyKind::Ntfy => send_ntfy(sink, heading, push).await,
    }
}

/// ntfy header publish: POST to the topic URL, message as the plain-text body,
/// `Title`/`Click` as headers, `Authorization: Bearer` for a token
/// (<https://docs.ntfy.sh/publish>). The body carries the one-line title, so
/// UTF-8 needs no RFC 2047 header encoding.
async fn send_ntfy(
    sink: &NotifySink,
    heading: NotifyHeading,
    question: &QuestionSummary,
) -> Result<NotifyReceipt, NotifyError> {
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

    let timeout_ms = sink.timeout_ms.value.get();
    let connect_timeout_ms = sink.connect_timeout_ms.value.get();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .connect_timeout(Duration::from_millis(connect_timeout_ms))
        .build()
        .map_err(|e| NotifyError::Client(e.without_url().to_string()))?;

    let response = client
        .post(sink.url.value.clone())
        .headers(headers)
        .body(question.title().to_owned())
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                NotifyError::Timeout {
                    timeout_ms,
                    connect_timeout_ms,
                }
            } else {
                NotifyError::Transport(e.without_url().to_string())
            }
        })?;

    let status = response.status();
    if !status.is_success() {
        return Err(NotifyError::Rejected {
            status: status.as_u16(),
        });
    }
    Ok(NotifyReceipt::Sent {
        status: status.as_u16(),
    })
}
