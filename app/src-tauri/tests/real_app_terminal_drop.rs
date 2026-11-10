//! Drops files on a terminal in the REAL desktop app: their paths reach a
//! running `cat` as one line of shell words, each special character
//! backslash-escaped as Terminal.app does, so a shell and Claude Code both
//! read every path back. A file macOS removes once the drag ends (a
//! screenshot thumbnail's) is typed as the copy the app kept at the drop, in
//! the project's `.hylla/drops/`. The real web view, the app's drop catcher,
//! Tauri's drop event, the page's handler and the shell are all in the path.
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

use real_app::{RealApp, wdio_bin};

/// Directory the screenshots land in.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

/// A 1x1 PNG: what a screenshot thumbnail's file holds, in miniature.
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_types_dropped_paths_into_a_terminal");
    let bin = wdio_bin("real_app_types_dropped_paths_into_a_terminal");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    // Outside the system's temporary folders, as a person's own files are: a
    // file there is copied at the drop, never typed where it is.
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("data dir");
    // The terminal's folder, so its project is this one: no git root above it.
    let project = std::fs::canonicalize(data.path()).expect("resolved data dir");
    let out = project.join("cat-out.txt");
    let dropped = project.join("dropped");
    std::fs::create_dir(&dropped).expect("drop dir");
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
    // A staged file as a screenshot's floating thumbnail stages its own: in a
    // system temporary folder macOS empties, under a resolved path as Finder
    // hands over. WHY `/private/tmp` and not this process's `$TMPDIR`: macOS
    // refuses the app a read of a file another app made there (EPERM); a real
    // drag hands the app access to the file it carries.
    let temporary = tempfile::tempdir_in("/private/tmp").expect("temporary dir");
    let staging = std::fs::canonicalize(temporary.path())
        .expect("resolved temporary dir")
        .join("TemporaryItems/NSIRD_screencaptureui_HyllaTest");
    std::fs::create_dir_all(&staging).expect("staging dir");
    let shot = staging.join("Screenshot 2026-10-05 at 19.21.34.png");
    std::fs::write(&shot, PNG_1X1).expect("staged screenshot");
    let kept_shot = project.join(".hylla/drops/Screenshot 2026-10-05 at 19.21.34.png");
    let thumbnail_line = format!("{} ", escaped(&kept_shot));
    let zoomed = dropped.join("zoomed drop.png");
    std::fs::write(&zoomed, b"not read").expect("zoomed file");
    let zoomed_line = format!("{} ", escaped(&zoomed));

    let app = RealApp::launch(&bin, data.path()).await;
    let target = terminal_running_cat(&app, &project, &out).await;
    let report = project.join("native-input.json");
    let drop_files = |paths: &[&Path], target: &serde_json::Value| {
        let paths: Vec<String> = paths.iter().map(|f| f.display().to_string()).collect();
        serde_json::json!({ "kind": "drop_files", "paths": paths,
            "x": target["x"], "y": target["y"], "device_pixel_ratio": target["dpr"] })
    };

    let answer = app
        .native_input(&report, drop_files(&[&files[0], &files[1]], &target))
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

    // The staged file, removed the moment the drop returns, as macOS removes
    // it once the drag ends: only a copy made inside the drop can be typed.
    let answer = app
        .native_input(&report, drop_files(&[&shot], &target))
        .await;
    std::fs::remove_dir_all(&staging).expect("the drag ended");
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
        .native_input(&report, drop_files(&[&zoomed], &zoomed_target))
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
        std::fs::read(&kept_shot).expect("the typed path reads the screenshot"),
        PNG_1X1,
        "the kept copy holds the screenshot's bytes"
    );
    // The app held its copy in its data dir's `drops/` (here the same folder)
    // and moved it: nothing is left behind for a later start to sweep.
    let holding = project.join("drops");
    assert!(
        holding.is_dir(),
        "the copy was held in {}",
        holding.display()
    );
    let left: Vec<_> = std::fs::read_dir(&holding)
        .expect("holding folder")
        .flatten()
        .map(|e| e.path())
        .collect();
    assert!(left.is_empty(), "the held copy was left behind: {left:?}");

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
    // Its prompt reports it (OSC 7) before `cat` starts, so a kept file goes
    // into this folder's `.hylla/drops/`, never the developer's home.
    let cd = serde_json::to_string(&format!("cd '{}'", dir.display())).expect("json");
    app.run_async(&page(&format!(
        "ta.focus(); type({cd}); enter(); done({{ ok: true }});"
    )))
    .await;
    let name = serde_json::to_string(
        &dir.file_name()
            .expect("a named dir")
            .to_string_lossy()
            .into_owned(),
    )
    .expect("json");
    let title = app
        .until_ok(
            "the terminal reported its folder",
            Duration::from_secs(30),
            &format!(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('plugin:window|title', {{ label: 'main' }})
                   .then((t) => done({{ ok: t.includes({name}), title: t }}),
                         (e) => done({{ ok: false, error: String(e) }}));"
            ),
        )
        .await;
    println!("window title: {title}");
    let start = serde_json::to_string(&format!("cat > '{}'", out.display())).expect("json");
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
