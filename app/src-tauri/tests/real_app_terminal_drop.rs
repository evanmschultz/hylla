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
    // The person's own files live outside the system's temporary folders: a
    // file in one is copied at the drop, and its typed path is the copy's.
    let own = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("own dir");
    let dropped = own.path().join("dropped");
    std::fs::create_dir(&dropped).expect("drop dir");
    // Finder hands over a resolved path, so the test drops what a person's
    // drop carries.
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
    let target = terminal_running_cat(&app, data.path(), &out).await;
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
    end_cat(&app).await;
    wait_for_file(&out, "the dropped paths", Duration::from_secs(20), |t| {
        t.contains(expected.trim_end())
    })
    .await;
    let typed = std::fs::read_to_string(&out).expect("cat output");
    assert_eq!(typed, format!("{expected}\n"), "cat read {typed:?}");

    // A drag with no file path in it (text) types nothing, and the person is
    // told why.
    let answer = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "drop_text", "text": "HYLLA-DROP-TEXT",
                "x": target["x"], "y": target["y"], "device_pixel_ratio": target["dpr"] }),
        )
        .await;
    println!("text drop through AppKit: {answer}");
    let text = drop_alert(&app, "no file path").await;
    assert!(text.contains("no file path"), "alert says {text:?}");
    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(400)).await;
        app.screenshot(&dir.join("real-app-terminal-drop-alert.png"))
            .await;
    }

    drop(app.end().await);
}

/// A 1x1 PNG: what a picture dragged out of a web page carries as bytes.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// What a drag offers only while it is being dropped is kept by the app and
/// typed as a path that still exists: a screenshot thumbnail's staging file,
/// deleted the moment the drop ends (the developer's recording), and picture
/// bytes with no file. A promised file the app cannot receive is said, not
/// dropped silently.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_keeps_what_a_drag_would_lose() {
    let bin = wdio_bin("real_app_keeps_what_a_drag_would_lose");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    // In the system's temporary folders, as the screenshot thumbnail's file is.
    let data = tempfile::tempdir().expect("data dir");
    let out = data.path().join("cat-out.txt");
    let staging = data
        .path()
        .join("TemporaryItems/NSIRD_screencaptureui_HyllaTest");
    std::fs::create_dir_all(&staging).expect("staging dir");
    let staging = std::fs::canonicalize(&staging).expect("resolved staging dir");
    let shot = staging.join("Screenshot thumb.png");
    std::fs::write(&shot, PNG_1X1).expect("staged screenshot");
    let picture = data.path().join("picture.png");
    std::fs::write(&picture, PNG_1X1).expect("picture");
    let drops = data.path().join("drops");

    let app = RealApp::launch(&bin, data.path()).await;
    let target = terminal_running_cat(&app, data.path(), &out).await;
    let at = |kind: &str| {
        serde_json::json!({ "kind": kind,
            "x": target["x"], "y": target["y"], "device_pixel_ratio": target["dpr"] })
    };
    let report = data.path().join("native-input.json");

    let mut thumbnail = at("drop_files");
    thumbnail["paths"] = serde_json::json!([shot.display().to_string()]);
    thumbnail["removed_on_drop"] = serde_json::Value::Bool(true);
    let answer = app.native_input(&report, thumbnail).await;
    println!("thumbnail drop through AppKit: {answer}");
    assert!(
        !shot.exists(),
        "the staging file outlived the drop: {answer}"
    );
    let kept_shot = wait_for_kept(&drops, "Screenshot thumb.png").await;
    app.run_async(&page("enter(); done({ ok: true });")).await;

    let mut bytes = at("drop_picture");
    bytes["png"] = serde_json::json!(picture.display().to_string());
    let answer = app.native_input(&report, bytes).await;
    println!("picture drop through AppKit: {answer}");
    let kept_picture = wait_for_kept(&drops, "Dropped picture.png").await;
    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(800)).await;
        app.screenshot(&dir.join("real-app-terminal-drop-kept.png"))
            .await;
    }
    end_cat(&app).await;

    assert_eq!(std::fs::read(&kept_shot).expect("kept screenshot"), PNG_1X1);
    assert_eq!(
        std::fs::read(&kept_picture).expect("kept picture")[..8],
        PNG_1X1[..8],
        "the picture was written as a PNG"
    );
    let escaped = |p: &Path| p.display().to_string().replace(' ', "\\ ");
    let expected = format!("{} \n{} \n", escaped(&kept_shot), escaped(&kept_picture));
    wait_for_file(&out, "the kept paths", Duration::from_secs(20), |t| {
        t == expected
    })
    .await;

    let answer = app.native_input(&report, at("drop_promise")).await;
    println!("promise drop through AppKit: {answer}");
    let text = drop_alert(&app, "cannot receive files").await;
    assert!(text.contains("Save the file first"), "alert says {text:?}");
    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(400)).await;
        app.screenshot(&dir.join("real-app-terminal-drop-promise.png"))
            .await;
    }

    drop(app.end().await);
}

/// The one file named `name` in one drop's folder under `drops`, once written.
async fn wait_for_kept(drops: &Path, name: &str) -> std::path::PathBuf {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let found: Vec<_> = std::fs::read_dir(drops)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join(name))
            .filter(|p| p.is_file())
            .collect();
        if let [one] = found.as_slice() {
            return one.clone();
        }
        assert!(
            found.len() <= 1 && Instant::now() < deadline,
            "{name} under {}: {found:?}",
            drops.display()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Ends the line, then the input, so `cat` writes what it read and exits.
async fn end_cat(app: &RealApp) {
    app.run_async(&page(
        "setTimeout(() => {
           enter();
           key({ key: 'd', code: 'KeyD', keyCode: 68, ctrlKey: true });
           done({ ok: true });
         }, 1000);",
    ))
    .await;
}

/// The drop failure's text, once it says `says`.
async fn drop_alert(app: &RealApp, says: &str) -> String {
    let says = serde_json::to_string(says).expect("json");
    let alert = app
        .until_ok(
            "the drop alert",
            Duration::from_secs(10),
            &page(&format!(
                "const a = document.querySelector('[role=\"alert\"][data-tone=\"error\"]');
                 const text = a?.textContent ?? null;
                 done({{ ok: !!text && /Drop failed/.test(text) && text.includes({says}), text }});"
            )),
        )
        .await;
    println!("alert: {alert}");
    alert["text"].as_str().unwrap_or_default().to_owned()
}

/// Opens a terminal running `cat > out` in `dir`, and returns the middle of its
/// pane in CSS pixels with the page's device pixel ratio.
async fn terminal_running_cat(app: &RealApp, dir: &Path, out: &Path) -> serde_json::Value {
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
        dir.display(),
        out.display()
    ))
    .expect("json");
    app.run_async(&page(&format!(
        "ta.focus(); type({start}); enter(); done({{ ok: true }});"
    )))
    .await;
    wait_for_file(out, "cat started", Duration::from_secs(60), |_| {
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
    target
}
