//! `link_send`'s pace header through the real command: absent is a keystroke, `quiet` a frame
//! that starts no burst, and any other value is refused before anything is sent.

use serde_json::{json, Value};
use tauri::http::HeaderValue;

use super::*;
use crate::link_commands::LinkCommandError;
use crate::link_pace::{BadPace, LINK_PACE_HEADER, QUIET};

/// An unlocked phone with one open link, and the desktop's end of it.
struct Opened {
    _app: tauri::App<MockRuntime>,
    webview: WebviewWindow<MockRuntime>,
    _frames: mpsc::Receiver<InvokeResponseBody>,
    _desktop: InProcessDesktop,
    link_id: Value,
    live: Admitted,
}

fn opened() -> Opened {
    let (app, webview, frames) = link_app(Arc::new(MemoryStore::default()), shipped_lock());
    let mut desktop = owner_allows(block_on(InProcessDesktop::start(
        PATH,
        declared_bounds(),
        Some(PSK),
    )));
    pair(&webview, &desktop);
    block_on(desktop.next_admitted());
    invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
    let link = json_of(invoke(&webview, "link_open", open_body()).expect("link_open"));
    let live = block_on(desktop.next_admitted());
    Opened {
        _app: app,
        webview,
        _frames: frames,
        _desktop: desktop,
        link_id: link["link_id"].clone(),
        live,
    }
}

/// A send naming the open link, with `pace` as its pace header, or none.
fn send_paced(
    opened: &Opened,
    pace: Option<&str>,
    frame: &[u8],
) -> Result<InvokeResponseBody, Value> {
    let mut headers = link_id_headers(&opened.link_id);
    if let Some(pace) = pace {
        let value = HeaderValue::from_str(pace).expect("a legal header value");
        headers.insert(LINK_PACE_HEADER, value);
    }
    invoke_with_headers(
        &opened.webview,
        "link_send",
        InvokeBody::Raw(frame.to_vec()),
        headers,
    )
}

/// The pace reaches the link: with no burst running, a quiet frame is one record of the smallest
/// bucket that holds it, under one paced record; a send with no header is a keystroke, which
/// leaves as a paced record. The desktop's socket is left unread, so its queue is exactly what
/// the phone wrote.
#[test]
fn a_quiet_send_leaves_as_one_small_record_and_an_unmarked_send_as_a_paced_one() {
    let mut o = opened();
    let paced = declared_bounds().keystrokes.record();

    block_on(o.live.link.stop_reading());
    send_paced(&o, Some(QUIET), b"board check").expect("a quiet send");
    let quiet = block_on(o.live.link.unread_bytes());
    assert!(
        quiet > 0 && quiet < paced,
        "a quiet send queued {quiet} bytes; one paced record is {paced}"
    );
    o.live.link.read_again();
    assert_eq!(
        block_on(o.live.link.next()),
        Some(Inbound::Frame(b"board check".to_vec()))
    );

    // Control: the same measure sees a keystroke's paced record.
    block_on(o.live.link.stop_reading());
    send_paced(&o, None, b"k").expect("a typed send");
    let typed = block_on(o.live.link.unread_bytes());
    assert!(
        typed >= paced,
        "a typed send queued {typed} bytes; one paced record is {paced}"
    );
    o.live.link.read_again();
    assert_eq!(
        block_on(o.live.link.next()),
        Some(Inbound::Frame(b"k".to_vec()))
    );
}

#[test]
fn a_send_with_an_unknown_pace_is_refused_and_nothing_reaches_the_desktop() {
    let mut o = opened();
    for bad in ["loud", "Quiet", "quiet ", ""] {
        let refused =
            send_paced(&o, Some(bad), b"never sent").expect_err("an unknown pace was accepted");
        let words = LinkCommandError::BadPace(BadPace(bad.to_owned())).to_string();
        assert_eq!(
            refused,
            json!({"kind": "bad-pace", "message": words}),
            "{bad:?}"
        );
    }
    send_paced(&o, None, b"after the refusals").expect("a typed send");
    assert_eq!(
        block_on(o.live.link.next()),
        Some(Inbound::Frame(b"after the refusals".to_vec())),
        "a refused send reached the desktop"
    );
}
