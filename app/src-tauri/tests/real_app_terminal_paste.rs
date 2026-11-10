//! Pastes into a terminal in the REAL desktop app: a marker put on the
//! clipboard reaches a running `cat` through Cmd+V and through the terminal's
//! right-click Paste. The real window, web view, clipboard plugin and shell are
//! all in the path; Playwright reaches none of them.
//!
//! The clipboard is the app's private pasteboard (`src/wdio_native.rs`): the
//! system clipboard is never written, and each test fails if its change count
//! moved.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Asked for, it runs or fails as NOT RUN, never passes unrun.
//!
//! The Cmd+V and the right-click are AppKit events (`src/wdio_native.rs`),
//! handed to the window as `NSApplication` hands an active app's: WebDriver's
//! own actions are page events, which never reach WebKit's key-equivalent
//! handling or the menu, so a test built on them passes or fails whatever a
//! person's Cmd+V does.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::Path;
use std::time::{Duration, Instant};

use real_app::clipboard::SystemClipboardUntouched;
use real_app::{RealApp, wdio_bin};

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
const alerts = () => [...document.querySelectorAll('[role=\"alert\"]')].map((a) => a.textContent);
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

async fn native(app: &RealApp, report: &Path, input: serde_json::Value) -> serde_json::Value {
    app.native_input(report, input).await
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
async fn real_app_pastes_the_clipboard_into_a_terminal() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_pastes_the_clipboard_into_a_terminal");
    let bin = wdio_bin("real_app_pastes_the_clipboard_into_a_terminal");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    let data = tempfile::tempdir().expect("data dir");
    let out = data.path().join("cat-out.txt");
    let nonce = std::process::id();
    let by_key = format!("HYLLA-CMD-V-{nonce}");
    let by_menu = format!("HYLLA-MENU-PASTE-{nonce}");

    let app = RealApp::launch(&bin, data.path()).await;
    let report = data.path().join("native-input.json");
    let system = SystemClipboardUntouched::note(&app, &report).await;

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
                 done({ ok: false, panels: [...document.querySelectorAll('[data-panel-id]')]
                   .map((b) => b.dataset.panelId) });",
            ),
        )
        .await;
    println!("terminal: {opened}");
    // `cat` writes the file once the shell runs it; until then the shell is
    // still starting and the typed line waits in the terminal.
    let start = serde_json::to_string(&format!("cat > '{}'", out.display())).expect("json");
    app.run_async(&page(&format!(
        "ta.focus(); type({start}); enter(); done({{ ok: true }});"
    )))
    .await;
    wait_for_file(&out, "cat started", Duration::from_secs(60), |_| {
        out.exists()
    })
    .await;

    app.put_text(&report, &by_key).await;
    // A real Cmd+V reaches the page as a key event before any menu sees it:
    // WebKit takes it as a key equivalent and hands the page a trusted
    // keydown, which is where the terminal reads the clipboard itself.
    app.run_async(&page(
        "window.__nativeKeys = [];
         window.addEventListener('keydown', (e) => window.__nativeKeys.push(
           { trusted: e.isTrusted, key: e.key, meta: e.metaKey }), true);
         done({ ok: true });",
    ))
    .await;
    // kVK_ANSI_V.
    let routed = native(
        &app,
        &report,
        serde_json::json!({ "kind": "command_key", "chars": "v", "key_code": 9 }),
    )
    .await;
    println!("Cmd+V through AppKit: {routed}");
    assert_eq!(
        routed["taken_by"],
        serde_json::json!(["window key equivalent"]),
        "the web view did not take Cmd+V before the menu: {routed}"
    );
    let seen = app
        .until_ok(
            "the page's keydown for the AppKit Cmd+V",
            Duration::from_secs(10),
            &page("done({ ok: window.__nativeKeys.length > 0, keys: window.__nativeKeys });"),
        )
        .await;
    assert_eq!(
        seen["keys"],
        serde_json::json!([{ "trusted": true, "key": "v", "meta": true }]),
        "{seen}"
    );
    // Behind other windows the app is never active, so WebKit's page has no
    // focus and that keydown lands on the body, not the terminal. The
    // terminal's own handling of it is driven at the terminal's input.
    let pressed = app
        .run_async(&page(
            "ta.focus();
             const prevented = key({ key: 'v', code: 'KeyV', keyCode: 86, metaKey: true });
             setTimeout(() => { enter(); done({ ok: true, prevented, alerts: alerts() }); }, 1500);",
        ))
        .await;
    assert_eq!(pressed["alerts"], serde_json::json!([]), "{pressed}");
    wait_for_file(&out, "the Cmd+V marker", Duration::from_secs(20), |t| {
        t.contains(&by_key)
    })
    .await;

    app.put_text(&report, &by_menu).await;
    // WebKit's own page menu is modal and would open over whatever is in front
    // of this window, so the click is sent only where the terminal answers it.
    // The click goes to the menu around the terminal `cat` runs in: more than
    // one terminal can be open, and a hidden one's grid is parked off the page,
    // so its menu holds no screen to click.
    let target = app
        .run_async(&page(
            "const triggers = document.querySelectorAll('[data-testid=\"terminal-clipboard-trigger\"]');
             const trigger = ta.closest('[data-testid=\"terminal-clipboard-trigger\"]');
             const screen = trigger && trigger.querySelector('.xterm-screen');
             if (!screen) {
               const up = [];
               for (let n = ta; n && n !== document.body; n = n.parentElement)
                 up.push(n.tagName + (n.dataset.testid ? '#' + n.dataset.testid : '')
                   + (n.hasAttribute('data-hylla-slot') ? '[slot]' : '')
                   + (n.hasAttribute('data-hylla-recycler') ? '[recycler]' : ''));
               done({ ok: false, error: 'the terminal typed into has no menu of its own',
                 triggers: triggers.length, up });
               return;
             }
             const r = screen.getBoundingClientRect();
             done({ ok: true, x: r.left + 40, y: r.top + 40, dpr: window.devicePixelRatio,
               triggers: triggers.length });",
        ))
        .await;
    println!("right-click target: {target}");
    assert_eq!(target["ok"], serde_json::Value::Bool(true), "{target}");
    let clicked = native(
        &app,
        &report,
        serde_json::json!({ "kind": "right_click", "x": target["x"], "y": target["y"],
            "device_pixel_ratio": target["dpr"] }),
    )
    .await;
    println!("right-click through AppKit: {clicked}");
    app.until_ok(
        "the terminal's own Paste on a right-click",
        Duration::from_secs(20),
        &page(
            "const menu = document.querySelector('[data-testid=\"terminal-clipboard-menu\"]');
             const paste = menu && [...menu.querySelectorAll('[role=\"menuitem\"]')]
               .find((i) => i.textContent.trim() === 'Paste');
             if (paste) paste.click();
             done({ ok: !!paste });",
        ),
    )
    .await;
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-terminal-paste.png"))
            .await;
    }
    let after = app
        .run_async(&page(
            "setTimeout(() => {
               enter();
               key({ key: 'd', code: 'KeyD', keyCode: 68, ctrlKey: true });
               done({ ok: true, alerts: alerts() });
             }, 1500);",
        ))
        .await;
    assert_eq!(after["alerts"], serde_json::json!([]), "{after}");
    wait_for_file(
        &out,
        "the menu Paste marker",
        Duration::from_secs(20),
        |t| t.contains(&by_menu),
    )
    .await;

    system.assert_untouched(&app, &report).await;
    drop(app.end().await);
}

/// Records what a program that asked for bracketed paste receives: it writes
/// `<out>.ready` once the terminal is in that mode, then every byte until two
/// pastes have ended.
const PASTE_RECORDER: &str = r#"import os, sys, termios, tty
out = sys.argv[1]
saved = termios.tcgetattr(0)
tty.setraw(0)
os.write(1, b"\x1b[?2004h")
open(out + ".ready", "w").close()
got = b""
try:
    while got.count(b"\x1b[201~") < 2:
        got += os.read(0, 4096)
finally:
    os.write(1, b"\x1b[?2004l")
    termios.tcsetattr(0, termios.TCSADRAIN, saved)
with open(out, "wb") as f:
    f.write(got)
"#;

/// A 2x1 PNG, red then blue: a picture, not an icon.
const PICTURE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x7b, 0x40, 0xe8,
    0xdd, 0x00, 0x00, 0x00, 0x0f, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xb8, 0xa0, 0xa0, 0xa0,
    0xe0, 0x70, 0x01, 0x00, 0x07, 0xb7, 0x02, 0x41, 0x8f, 0x9a, 0x2f, 0x98, 0x00, 0x00, 0x00, 0x00,
    0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// What Claude Code needs from a terminal's Cmd+V to attach a picture: a file
/// copied in Finder arrives as the file's name, which Claude Code matches to
/// the clipboard's file and reads; a picture copied with no file arrives as an
/// empty paste, which tells Claude Code to read the clipboard's picture. An
/// empty paste for the copied FILE is what made Claude Code attach the file's
/// generic icon instead of the picture.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_pastes_a_copied_file_by_name_and_a_copied_picture_empty() {
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_pastes_a_copied_file_by_name_and_a_copied_picture_empty",
    );
    const TEST: &str = "real_app_pastes_a_copied_file_by_name_and_a_copied_picture_empty";
    let bin = wdio_bin(TEST);
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    let data = tempfile::tempdir().expect("data dir");
    let work = std::fs::canonicalize(data.path()).expect("resolved data dir");
    let out = work.join("pasted.bin");
    let ready = work.join("pasted.bin.ready");
    let recorder = work.join("recorder.py");
    std::fs::write(&recorder, PASTE_RECORDER).expect("recorder");
    let picture = work.join("known-picture.png");
    std::fs::write(&picture, PICTURE_PNG).expect("picture");

    let app = RealApp::launch(&bin, data.path()).await;
    let report = work.join("native-input.json");
    let system = SystemClipboardUntouched::note(&app, &report).await;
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
        "cd '{}' && python3 '{}' '{}'",
        work.display(),
        recorder.display(),
        out.display()
    ))
    .expect("json");
    app.run_async(&page(&format!(
        "ta.focus(); type({start}); enter(); done({{ ok: true }});"
    )))
    .await;
    wait_for_file(
        &ready,
        "the recorder started",
        Duration::from_secs(60),
        |_| ready.exists(),
    )
    .await;
    // The terminal learns of bracketed paste from the program's output.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Cmd+V at the terminal's input: the AppKit route to that keydown is
    // proven by `real_app_pastes_the_clipboard_into_a_terminal`.
    let cmd_v = "ta.focus();
         key({ key: 'v', code: 'KeyV', keyCode: 86, metaKey: true });
         setTimeout(() => done({ ok: true, alerts: alerts() }), 1500);";
    app.put_file_copy(&report, &picture).await;
    let pressed = app.run_async(&page(cmd_v)).await;
    assert_eq!(
        pressed["alerts"],
        serde_json::json!([]),
        "copied file: {pressed}"
    );
    app.put_picture(&report, &picture).await;
    let pressed = app.run_async(&page(cmd_v)).await;
    assert_eq!(
        pressed["alerts"],
        serde_json::json!([]),
        "copied picture: {pressed}"
    );

    let deadline = Instant::now() + Duration::from_secs(20);
    while !out.exists() {
        assert!(
            Instant::now() < deadline,
            "the program never saw both pastes end; it saw {:?}",
            std::fs::read(&out).unwrap_or_default()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let got = std::fs::read(&out).expect("pasted bytes");
    assert_eq!(
        String::from_utf8_lossy(&got),
        "\x1b[200~known-picture.png\x1b[201~\x1b[200~\x1b[201~",
        "what the program received"
    );
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-terminal-paste-image.png"))
            .await;
    }

    system.assert_untouched(&app, &report).await;
    drop(app.end().await);
}
