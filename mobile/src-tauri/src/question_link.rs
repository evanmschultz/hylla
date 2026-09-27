//! A tapped question push: iOS opens the app with `<scheme>://question?id=<node id>`
//! (`crates/hylla-mcp/src/notify.rs` builds it), and the webview opens that
//! question on the board.
//!
//! The scheme is this BUILD's, read from its Tauri config (`plugins.hylla-link`,
//! overridden by `tauri.dev.conf.json`) — the same build config that registers it
//! in the Info.plist — so a stable phone app reads a dev link as unknown and the
//! reverse, never as a question.
//!
//! A link can arrive before the webview listens (a cold start), so the latest
//! one is held until the webview takes it, as well as announced.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{Emitter, Manager, Runtime, State, Url};

/// The Tauri config entry holding this build's scheme.
pub const CONFIG_KEY: &str = "hylla-link";
/// The event a link opened while the webview was already listening arrives as.
pub const EVENT: &str = "hylla://question-link";

const HOST: &str = "question";
const ID: &str = "id";

/// What an opened link asks for. The raw URL never reaches the webview: a
/// link it cannot use is only `unknown`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpenedLink {
    /// Open this work-graph question.
    Question { id: String },
    /// Not a question link for this build.
    Unknown,
}

/// `url` read against this build's `scheme`: exactly one non-blank `id` under
/// the `question` host, and nothing else.
pub fn parse(url: &Url, scheme: &str) -> OpenedLink {
    if url.scheme() != scheme
        || url.host_str() != Some(HOST)
        || !matches!(url.path(), "" | "/")
        || url.fragment().is_some()
    {
        return OpenedLink::Unknown;
    }
    let mut pairs = url.query_pairs();
    match (pairs.next(), pairs.next()) {
        (Some((key, id)), None) if key == ID && !id.trim().is_empty() => OpenedLink::Question {
            id: id.into_owned(),
        },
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

/// The link waiting for the webview to take it.
#[derive(Default)]
pub struct Pending(Mutex<Option<OpenedLink>>);

/// Reads every opened URL against this build's scheme, holds the latest, and
/// announces it. A build with no declared scheme reads every link as unknown.
pub fn on_opened<R: Runtime>(app: &tauri::AppHandle<R>, urls: &[Url]) {
    let Some(url) = urls.last() else { return };
    let link = match scheme_of(app.config()) {
        Some(scheme) => parse(url, &scheme),
        None => OpenedLink::Unknown,
    };
    *app.state::<Pending>()
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(link.clone());
    if let Err(e) = app.emit(EVENT, link) {
        // The link stays pending, so the webview's next take still gets it.
        eprintln!("question link: announcing an opened link failed: {e}");
    }
}

/// The link opened since the last take, cleared by taking it.
#[tauri::command]
pub fn question_link_take(pending: State<'_, Pending>) -> Option<OpenedLink> {
    pending
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID_TEXT: &str = "hylla-work@main/question/9f1c a&b=c";

    fn url(s: &str) -> Url {
        s.parse().expect("test url parses")
    }

    /// Exactly the form `question_url` in `crates/hylla-mcp/src/notify.rs` sends.
    fn sent(scheme: &str) -> Url {
        url(&format!(
            "{scheme}://question?id=hylla-work%40main%2Fquestion%2F9f1c+a%26b%3Dc"
        ))
    }

    #[test]
    fn each_build_opens_its_own_link_and_reads_the_others_as_unknown() {
        for (own, other) in [("hylla", "hylla-dev"), ("hylla-dev", "hylla")] {
            assert_eq!(
                parse(&sent(own), own),
                OpenedLink::Question { id: ID_TEXT.into() },
                "{own}"
            );
            assert_eq!(parse(&sent(other), own), OpenedLink::Unknown, "{own}");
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

    #[test]
    fn the_scheme_is_read_from_the_build_config() {
        let mut config = tauri::Config::default();
        assert_eq!(scheme_of(&config), None);
        config.plugins.0.insert(
            CONFIG_KEY.into(),
            serde_json::json!({"scheme": "hylla-dev"}),
        );
        assert_eq!(scheme_of(&config).as_deref(), Some("hylla-dev"));
    }

    /// The webview names the variants; renaming one silently breaks it.
    #[test]
    fn the_wire_shape_is_what_the_webview_reads() {
        assert_eq!(
            serde_json::to_value(OpenedLink::Question { id: "x".into() }).unwrap(),
            serde_json::json!({"kind": "question", "id": "x"})
        );
        assert_eq!(
            serde_json::to_value(OpenedLink::Unknown).unwrap(),
            serde_json::json!({"kind": "unknown"})
        );
    }
}
