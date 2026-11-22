//! A caller-owned record of one chat call at the HTTP boundary.
//!
//! The recorder is bound per call, not per client: one client serves many
//! items at once, so who the call belongs to (run, item, attempt, round)
//! travels in the caller's recorder value. Nothing here names that identity,
//! and this crate depends on no store.
//!
//! The adapter scrubs its own API key out of both bodies before a recorder
//! sees them, and hands over no headers at all, only the status code.

use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;

use crate::openai_compat::Usage;

/// Replaces the client's API key wherever it appears in a recorded body.
pub const REDACTED_API_KEY: &str = "[redacted api key]";

/// What one chat call is about to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelCallStart<'a> {
    /// The model the client is bound to.
    pub model: &'a str,
    /// The URL the request is posted to, scrubbed like the body, with no user
    /// name, password, query or fragment.
    pub endpoint: &'a str,
    /// The serialized request body, byte for byte what is posted, except that
    /// every occurrence of an API key of eight bytes or more is replaced by
    /// [`REDACTED_API_KEY`].
    pub request_body: &'a [u8],
}

/// How one chat call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCallOutcome {
    /// A success status and a response the adapter accepted.
    Completed,
    /// The endpoint answered with a non-success status.
    Status,
    /// The declared timeout fired, before or during the response.
    Timeout,
    /// The exchange failed before a complete response arrived.
    Transport,
    /// A success status whose body is not a chat completion.
    Decode,
    /// A decoded completion the adapter refused: no choices, a repeated tool
    /// call id, or a call to a tool the request did not declare.
    Rejected,
}

/// What one chat call got back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelCallEnd<'a> {
    /// `None` when no response headers arrived.
    pub status: Option<u16>,
    /// The response body as the adapter decoded and parsed it, scrubbed like
    /// the request. This is the decoded text, not the raw wire bytes: the
    /// declared charset is applied, a byte-order mark is dropped and invalid
    /// UTF-8 is replaced. The scrub needs text, since a key in a non-UTF-8
    /// charset would not match as bytes. `None` when no complete body arrived.
    pub response_body: Option<&'a [u8]>,
    /// Provider-reported usage; `None` when the body carried none or did not
    /// decode. A missing cost inside it is unknown, never zero.
    pub usage: Option<&'a Usage>,
    /// How the call ended.
    pub outcome: ModelCallOutcome,
    /// Monotonic time from the send to the end of response handling.
    pub elapsed: Duration,
}

/// A recorder's own failure. The message must not carry a body or a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct RecordError {
    /// Why the record could not be written.
    pub reason: String,
}

impl RecordError {
    /// A failure with its reason.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

/// Which recorder step failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStage {
    /// Before the send: nothing was sent.
    Begin,
    /// After the response: the request was spent.
    Finish,
}

impl fmt::Display for RecordStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Begin => "begin",
            Self::Finish => "finish",
        })
    }
}

/// Records one chat call in two steps.
///
/// `begin` runs before the send; its failure sends nothing and fails the call.
/// `finish` runs on every path that ends after the send, success or failure;
/// its failure fails the call after the response arrived. A call whose future
/// is dropped between the two never reaches `finish`, so a begun call with no
/// finish is an abandoned request that may still have been billed.
///
/// Only the two bodies and the endpoint are scrubbed. The error the call
/// returns is not: `LlmError::Status` carries the reply body as it arrived,
/// echoed key included, and `LlmError::Recorder` keeps that error as its
/// source. Never store an error's text or debug form beside a record.
#[async_trait]
pub trait ModelCallRecorder: Send + Sync {
    /// Records the request about to be sent.
    async fn begin(&self, call: &ModelCallStart<'_>) -> Result<(), RecordError>;

    /// Records how the call ended.
    async fn finish(&self, call: &ModelCallEnd<'_>) -> Result<(), RecordError>;
}

/// The least length, in bytes, of an API key that is searched for, in a
/// `request_extra` declaration and in recorded text. A shorter value is the
/// placeholder of a local gateway, not a secret: it sits inside ordinary words,
/// so a search for it refuses honest declarations and damages recorded bodies.
pub(crate) const MIN_SEARCHED_KEY_LEN: usize = 8;

/// The key, when it is long enough to be searched for.
pub(crate) fn searched_key(key: Option<&str>) -> Option<&str> {
    key.filter(|key| key.len() >= MIN_SEARCHED_KEY_LEN)
}

/// Replaces an API key's value in recorded text. A key under
/// [`MIN_SEARCHED_KEY_LEN`] bytes is left as it is.
///
/// Matches the key as written and as JSON escapes it, so a key with a quote,
/// backslash or control character is found inside a JSON string too. Other
/// spellings are not found: a `\uXXXX` or `\/` escape the provider chose, a
/// key split across fields, or an encoded one such as base64.
pub(crate) struct KeyScrub {
    needles: Vec<String>,
}

impl KeyScrub {
    pub(crate) fn new(key: Option<&str>) -> Self {
        let mut needles = Vec::new();
        if let Some(key) = searched_key(key) {
            // The escaped spelling goes first: it is never shorter, and the raw
            // key can be its prefix (`x\` escapes to `x\\`), so replacing the raw
            // key first would leave a stray escape behind.
            let escaped = json_escaped(key);
            if escaped != key {
                needles.push(escaped);
            }
            needles.push(key.to_owned());
        }
        Self { needles }
    }

    pub(crate) fn text<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut out = Cow::Borrowed(text);
        for needle in &self.needles {
            if out.contains(needle.as_str()) {
                out = Cow::Owned(out.replace(needle.as_str(), REDACTED_API_KEY));
            }
        }
        out
    }
}

/// Stands in for an endpoint that does not parse as a URL.
pub(crate) const UNPARSEABLE_ENDPOINT: &str = "[unparseable endpoint]";

/// The endpoint as a recorder sees it: the key scrubbed, then the user name,
/// password, query and fragment dropped, since each can carry a secret other
/// than the API key (a basic-auth password, a gateway key in the query).
pub(crate) fn recorded_endpoint(url: &str, scrub: &KeyScrub) -> String {
    let Ok(mut parsed) = reqwest::Url::parse(&scrub.text(url)) else {
        return UNPARSEABLE_ENDPOINT.to_owned();
    };
    // Both fail only on a URL that cannot hold credentials, so there is
    // nothing to drop.
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.into()
}

/// The key as it appears inside a JSON string, without the quotes.
fn json_escaped(key: &str) -> String {
    let quoted = serde_json::Value::String(key.to_owned()).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_replaces_the_raw_and_the_json_escaped_key() {
        let scrub = KeyScrub::new(Some(r#"long-k"e\y"#));
        let text = r#"raw long-k"e\y and json "long-k\"e\\y""#;
        let out = scrub.text(text);
        assert!(!out.contains(r#"k"e\y"#), "{out}");
        assert!(!out.contains(r#"k\"e\\y"#), "{out}");
        assert_eq!(out.matches(REDACTED_API_KEY).count(), 2, "{out}");
    }

    #[test]
    fn scrub_leaves_no_stray_escape_when_the_key_prefixes_its_escaped_form() {
        let scrub = KeyScrub::new(Some(r"longer-x\"));
        let body = serde_json::json!({ "content": r"longer-x\", "next": "y" }).to_string();
        let out = scrub.text(&body);
        assert!(!out.contains(r"x\"), "{out}");
        serde_json::from_str::<serde_json::Value>(&out).expect("still valid JSON");
    }

    #[test]
    fn recorded_endpoint_drops_credentials_query_and_fragment() {
        let scrub = KeyScrub::new(Some("sk-path-key"));
        let out = recorded_endpoint(
            "http://user:pw-secret@127.0.0.1:8080/v1/sk-path-key/chat/completions?key=q-secret#f",
            &scrub,
        );
        assert!(out.starts_with("http://127.0.0.1:8080/v1/"), "{out}");
        assert!(out.ends_with("/chat/completions"), "{out}");
        for secret in ["user", "pw-secret", "sk-path-key", "q-secret", "?", "#"] {
            assert!(!out.contains(secret), "{secret} in {out}");
        }
        assert_eq!(recorded_endpoint("not a url", &scrub), UNPARSEABLE_ENDPOINT);
    }

    #[test]
    fn a_key_too_short_to_be_a_secret_leaves_recorded_text_whole() {
        for key in ["a", "x\\", "1234567"] {
            let out = KeyScrub::new(Some(key)).text("a banana x\\ 1234567");
            assert!(matches!(out, Cow::Borrowed(_)), "{key}: {out}");
        }
        let out = KeyScrub::new(Some("12345678")).text("seed 12345678");
        assert_eq!(out, format!("seed {REDACTED_API_KEY}"));
    }

    #[test]
    fn scrub_without_a_key_borrows_unchanged() {
        for key in [None, Some("")] {
            let out = KeyScrub::new(key).text("body");
            assert!(matches!(out, Cow::Borrowed("body")));
        }
    }
}
