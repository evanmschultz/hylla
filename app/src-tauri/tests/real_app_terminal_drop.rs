//! Drops files on a terminal in the REAL desktop app: their paths reach a
//! running `cat` as one line of shell words, each special character
//! backslash-escaped as Terminal.app does, so a shell and Claude Code both
//! read every path back. The real web view, Tauri's drop event, the page's
//! handler and the shell are all in the path.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Asked for, it runs or fails as NOT RUN, never passes unrun. The
//! drop travels on a private pasteboard; the system clipboard is never touched.
//!
//! The drop is handed to the web view through AppKit (`src/wdio_native.rs`):
//! WebDriver's own actions are page events, and a page event never reaches
//! the native drop Tauri listens to.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::Path;
use std::time::{Duration, Instant};

use real_app::{wdio_bin, RealApp};

/// Directory the screenshots land in.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

/// A page script with `ta` bound to the terminal's input, `key` and `type`
/// sending events to it, and `done` the WebDriver callback.
fn page(body: &str) -> String {
    format!(
        "const done = arguments[arguments.length - 1];
const ta = document.querySelector('.xterm-helper-textarea');
const key = (init) => {{
  const ev = new KeyboardEvent('keydown', {{ bubbles: true, cancelable: true, ...init }});
  ta.dispatchEvent(ev);
  ta.dispatchEvent(new KeyboardEvent('keyup', {{ bubbles: true, cancelable: true, ...init }}));
  return ev.defaultPrevented;
}};
const type = (data) => ta.dispatchEvent(
  new InputEvent('input', {{ data, inputType: 'insertText', bubbles: true, cancelable: true }}));
const enter = () => key({{ key: 'Enter', code: 'Enter', keyCode: 13 }});
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

async fn wait_for_file(path: &Path, what: &str, within: Duration, has: impl Fn(&str) -> bool) {
    let deadline = Instant::now() + within;
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if has(&text) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: {} holds {text:?}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_types_dropped_paths_into_a_terminal() {
    let bin = wdio_bin("real_app_types_dropped_paths_into_a_terminal");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    let data = tempfile::tempdir().expect("data dir");
    let out = data.path().join("cat-out.txt");
    let dropped = data.path().join("dropped");
    std::fs::create_dir(&dropped).expect("drop dir");
    // Finder hands over a resolved path (`/private/var/…`, never the `/var`
    // link), so the test drops what a person's drop carries.
    let dropped = std::fs::canonicalize(&dropped).expect("resolved drop dir");
    // Names a screenshot and a person's own file carry: spaces, an apostrophe.
    let files = [
        dropped.join("Screenshot 2026-10-02 at 1.37.12\u{202f}PM.png"),
        dropped.join("it's mine.png"),
    ];
    for f in &files {
        std::fs::write(f, b"not read").expect("dropped file");
    }
    let dir = dropped.display().to_string();
    assert!(
        dir.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)),
        "the expected line below assumes a plain temp dir: {dir}"
    );
    let expected = format!(
        "{dir}/Screenshot\\ 2026-10-02\\ at\\ 1.37.12\u{202f}PM.png {dir}/it\\'s\\ mine.png "
    );

    let app = RealApp::launch(&bin, data.path()).await;

    // A fresh data dir opens no terminal: the Terminals panel makes one. Its
    // rail button shows the panel, and a folded sidebar unfolds on a click.
    let opened = app
        .until_ok(
            "a terminal",
            Duration::from_secs(60),
            &page(
                "if (ta) { done({ ok: true }); return; }
                 const make = document.querySelector('button[aria-label=\"New terminal\"]');
                 const panel = [...document.querySelectorAll('[data-panel-id]')]
                   .find((b) => /terminal/i.test(b.dataset.panelId));
                 if (make) make.click();
                 else if (panel && panel.getAttribute('aria-pressed') !== 'true') panel.click();
                 else document.querySelector('aside[data-folded=\"true\"] > button')?.click();
                 done({ ok: false });",
            ),
        )
        .await;
    println!("terminal: {opened}");
    // The test's own directory, never whatever the new terminal opened in.
    let start = serde_json::to_string(&format!(
        "cd '{}' && cat > '{}'",
        data.path().display(),
        out.display()
    ))
    .expect("json");
    app.run_async(&page(&format!(
        "ta.focus(); type({start}); enter(); done({{ ok: true }});"
    )))
    .await;
    wait_for_file(&out, "cat started", Duration::from_secs(60), |_| {
        out.exists()
    })
    .await;

    let target = app
        .run_async(&page(
            "const leaf = document.querySelector('[data-pane-leaf]');
             if (!leaf) { done({ ok: false, error: 'no terminal pane on screen' }); return; }
             const r = leaf.getBoundingClientRect();
             done({ ok: true, x: r.left + r.width / 2, y: r.top + r.height / 2,
                    dpr: window.devicePixelRatio });",
        ))
        .await;
    assert_eq!(target["ok"], serde_json::Value::Bool(true), "{target}");
    let report = data.path().join("native-input.json");
    let paths: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    let answer = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "drop_files", "paths": paths,
                "x": target["x"], "y": target["y"], "device_pixel_ratio": target["dpr"] }),
        )
        .await;
    println!("drop through AppKit: {answer}");
    assert_eq!(
        answer["performed"],
        serde_json::Value::Bool(true),
        "the web view refused the drop: {answer}"
    );

    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(800)).await;
        app.screenshot(&dir.join("real-app-terminal-drop.png"))
            .await;
    }
    app.run_async(&page(
        "setTimeout(() => {
           enter();
           key({ key: 'd', code: 'KeyD', keyCode: 68, ctrlKey: true });
           done({ ok: true });
         }, 1000);",
    ))
    .await;
    wait_for_file(&out, "the dropped paths", Duration::from_secs(20), |t| {
        t.contains(expected.trim_end())
    })
    .await;
    let typed = std::fs::read_to_string(&out).expect("cat output");
    assert_eq!(typed, format!("{expected}\n"), "cat read {typed:?}");

    // A drag with no file path in it (text, or a picture not yet saved to a
    // file) types nothing, and the person is told why.
    let answer = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "drop_text", "text": "HYLLA-DROP-TEXT",
                "x": target["x"], "y": target["y"], "device_pixel_ratio": target["dpr"] }),
        )
        .await;
    println!("text drop through AppKit: {answer}");
    let alert = app
        .until_ok(
            "the drop alert",
            Duration::from_secs(10),
            &page(
                "const a = document.querySelector('[role=\"alert\"][data-tone=\"error\"]');
                 done({ ok: !!a && /Drop failed/.test(a.textContent), text: a?.textContent ?? null });",
            ),
        )
        .await;
    println!("alert: {alert}");
    let text = alert["text"].as_str().unwrap_or_default();
    assert!(text.contains("no file path"), "alert says {text:?}");
    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(400)).await;
        app.screenshot(&dir.join("real-app-terminal-drop-alert.png"))
            .await;
    }

    drop(app.end().await);
}
