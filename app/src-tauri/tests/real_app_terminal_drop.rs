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

/// A 1x1 PNG: what a screenshot thumbnail's staged file holds, in miniature.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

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

/// The path as the terminal types it: each space backslash-escaped.
fn escaped(p: &Path) -> String {
    p.display().to_string().replace(' ', "\\ ")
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
    let finder_line = format!(
        "{dir}/Screenshot\\ 2026-10-02\\ at\\ 1.37.12\u{202f}PM.png {dir}/it\\'s\\ mine.png "
    );
    // Where a screenshot's floating thumbnail stages its file while it is
    // dragged; the file stays there after the drop, so its own path is typed.
    let staging = dropped.join("TemporaryItems/NSIRD_screencaptureui_HyllaTest");
    std::fs::create_dir_all(&staging).expect("staging dir");
    let shot = staging.join("Screenshot 2026-10-05 at 19.21.34.png");
    std::fs::write(&shot, PNG_1X1).expect("staged screenshot");
    let thumbnail_line = format!("{} ", escaped(&shot));
    let zoomed = dropped.join("zoomed drop.png");
    std::fs::write(&zoomed, b"not read").expect("zoomed file");
    let zoomed_line = format!("{} ", escaped(&zoomed));

    let app = RealApp::launch(&bin, data.path()).await;
    let target = terminal_running_cat(&app, data.path(), &out).await;
    let report = data.path().join("native-input.json");
    let drop_files = |paths: &[&Path], target: &serde_json::Value, thumbnail: bool| {
        let paths: Vec<String> = paths.iter().map(|f| f.display().to_string()).collect();
        serde_json::json!({ "kind": "drop_files", "paths": paths,
            "screenshot_thumbnail": thumbnail,
            "x": target["x"], "y": target["y"], "device_pixel_ratio": target["dpr"] })
    };

    let answer = app
        .native_input(&report, drop_files(&[&files[0], &files[1]], &target, false))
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
    next_line(&app).await;

    // The item a screenshot thumbnail drags: its staged file's URL beside a
    // file promise and the PNG. Tauri reads the file URL, so the staged
    // file's own path is typed, as terax types it.
    let answer = app
        .native_input(&report, drop_files(&[&shot], &target, true))
        .await;
    println!("thumbnail drop through AppKit: {answer}");
    assert_eq!(
        answer["performed"],
        serde_json::Value::Bool(true),
        "{answer}"
    );
    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(800)).await;
        app.screenshot(&dir.join("real-app-terminal-drop-thumbnail.png"))
            .await;
    }
    next_line(&app).await;

    // Zoomed in, a drop near the pane's edge still lands on the terminal.
    let zoom = app
        .until_ok(
            "the page zoomed in",
            Duration::from_secs(10),
            &page(
                "const z = Number.parseFloat(
                   document.documentElement.style.getPropertyValue('--app-zoom')) || 1;
                 if (z > 1) { done({ ok: true, zoom: z }); return; }
                 window.dispatchEvent(new KeyboardEvent('keydown',
                   { key: '=', code: 'Equal', keyCode: 187, metaKey: true,
                     bubbles: true, cancelable: true }));
                 done({ ok: false, zoom: z });",
            ),
        )
        .await;
    println!("zoom: {zoom}");
    let zoomed_target = pane_corner(&app).await;
    let answer = app
        .native_input(&report, drop_files(&[&zoomed], &zoomed_target, false))
        .await;
    println!("zoomed drop through AppKit: {answer}");
    assert_eq!(
        answer["performed"],
        serde_json::Value::Bool(true),
        "{answer}"
    );

    end_cat(&app).await;
    let expected = format!("{finder_line}\n{thumbnail_line}\n{zoomed_line}\n");
    wait_for_file(&out, "the dropped paths", Duration::from_secs(20), |t| {
        t == expected
    })
    .await;
    assert_eq!(
        std::fs::read(&shot).expect("the staged screenshot is still there"),
        PNG_1X1,
        "the drop left the staged screenshot as it was"
    );

    // A drag with no file path in it (text, or a picture not yet saved to a
    // file) types nothing, and the person is told why.
    let answer = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "drop_text", "text": "HYLLA-DROP-TEXT",
                "x": zoomed_target["x"], "y": zoomed_target["y"],
                "device_pixel_ratio": zoomed_target["dpr"] }),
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

/// Ends the typed line, so the next drop starts a line of its own.
async fn next_line(app: &RealApp) {
    app.run_async(&page(
        "setTimeout(() => { enter(); done({ ok: true }); }, 500);",
    ))
    .await;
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

/// The middle of the terminal pane in CSS pixels, with the page's device pixel
/// ratio.
async fn pane_middle(app: &RealApp) -> serde_json::Value {
    pane_point(app, "r.left + r.width / 2", "r.top + r.height / 2").await
}

/// Just inside the terminal pane's bottom-right corner: a drop point read
/// without the page's zoom lands past the pane there.
async fn pane_corner(app: &RealApp) -> serde_json::Value {
    pane_point(app, "r.right - 8", "r.bottom - 8").await
}

/// A point of the terminal pane's box `r`, in CSS pixels, with the page's
/// device pixel ratio.
async fn pane_point(app: &RealApp, x: &str, y: &str) -> serde_json::Value {
    let target = app
        .run_async(&page(&format!(
            "const leaf = document.querySelector('[data-pane-leaf]');
             if (!leaf) {{ done({{ ok: false, error: 'no terminal pane on screen' }}); return; }}
             const r = leaf.getBoundingClientRect();
             done({{ ok: true, x: {x}, y: {y}, dpr: window.devicePixelRatio }});"
        )))
        .await;
    assert_eq!(target["ok"], serde_json::Value::Bool(true), "{target}");
    target
}

/// Opens a terminal running `cat > out` in `dir`, and returns the middle of its
/// pane.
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
    pane_middle(app).await
}
