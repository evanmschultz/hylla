//! A tapped push: iOS opens the app with `<scheme>://question?id=<node id>` or
//! `<scheme>://terminal?id=<desktop session>&pid=<its shell's process id>`
//! (`crates/hylla-mcp/src/notify.rs` builds both), or an Apple push carries one
//! of the two as its `link`, and the webview opens that question on the board
//! or that desktop terminal.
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

const QUESTION: &str = "question";
/// `terminal_url` in `crates/hylla-mcp/src/notify.rs`: a desktop terminal.
const TERMINAL: &str = "terminal";
const ID: &str = "id";
/// The shell process the terminal ran when the push was sent: it names the
/// terminal across a desktop app restart, where the id alone may not.
const PID: &str = "pid";

/// What an opened link asks for. The raw URL never reaches the webview: a
/// link it cannot use is only `unknown`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpenedLink {
    /// Open this work-graph question.
    Question { id: String },
    /// Open the desktop's terminal session `id`, running shell `pid`.
    Terminal { id: u32, pid: u32 },
    /// Not a link this build opens.
    Unknown,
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

/// The link waiting for the webview to take it.
#[derive(Default)]
pub struct Pending(Mutex<Option<OpenedLink>>);

/// Reads every opened URL against this build's scheme, holds the latest, and
/// announces it. A build with no declared scheme reads every link as unknown.
pub fn on_opened<R: Runtime>(app: &tauri::AppHandle<R>, urls: &[Url]) {
    let Some(url) = urls.last() else { return };
    hold(app, read(app, url));
}

/// A tapped Apple push: the link it carried is read exactly as a link iOS
/// opened the app with, so both open the same question or terminal.
pub fn on_tapped<R: Runtime>(app: &tauri::AppHandle<R>, link: &str) {
    let opened = Url::parse(link).map_or(OpenedLink::Unknown, |url| read(app, &url));
    hold(app, opened);
}

fn read<R: Runtime>(app: &tauri::AppHandle<R>, url: &Url) -> OpenedLink {
    match scheme_of(app.config()) {
        Some(scheme) => parse(url, &scheme),
        None => OpenedLink::Unknown,
    }
}

fn hold<R: Runtime>(app: &tauri::AppHandle<R>, link: OpenedLink) {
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

    /// Exactly the form `terminal_url` in `crates/hylla-mcp/src/notify.rs`
    /// sends, for this build only.
    #[test]
    fn a_terminal_link_opens_that_desktop_session_on_its_own_build() {
        let sent = "hylla-dev://terminal?id=42&pid=81234";
        let opened = OpenedLink::Terminal { id: 42, pid: 81234 };
        assert_eq!(parse(&url(sent), "hylla-dev"), opened);
        assert_eq!(parse(&url(sent), "hylla"), OpenedLink::Unknown);
        // The order of the two parameters is not part of the link.
        let swapped = "hylla-dev://terminal?pid=81234&id=42";
        assert_eq!(parse(&url(swapped), "hylla-dev"), opened);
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
            serde_json::to_value(OpenedLink::Terminal { id: 7, pid: 70 }).unwrap(),
            serde_json::json!({"kind": "terminal", "id": 7, "pid": 70})
        );
        assert_eq!(
            serde_json::to_value(OpenedLink::Unknown).unwrap(),
            serde_json::json!({"kind": "unknown"})
        );
    }
}
