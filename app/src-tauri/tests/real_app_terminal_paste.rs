//! Pastes into a terminal in the REAL desktop app: a marker put on the system
//! clipboard reaches a running `cat` through Cmd+V and through the terminal's
//! right-click Paste. The real window, web view, clipboard plugin and shell are
//! all in the path; Playwright reaches none of them.
//!
//! Opt-in: it opens a window and writes the system clipboard, so it is
//! `#[ignore]`d and a default run reports it SKIPPED. Asked for, it runs or
//! fails as NOT RUN, never passes unrun. The clipboard's text is saved first
//! and put back however the test ends; a clipboard holding more than text is
//! never overwritten.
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

use real_app::clipboard::{set_clipboard, types_a_text_restore_loses, SavedClipboard};
use real_app::{wdio_bin, RealApp};

/// Directory the screenshots land in.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

#[test]
fn a_text_restore_refuses_a_clipboard_holding_more_than_text() {
    assert_eq!(
        types_a_text_restore_loses(
            "«class utf8», 54, «class ut16», 110, string, 54, Unicode text, 108\n"
        ),
        Vec::<String>::new()
    );
    assert_eq!(types_a_text_restore_loses(""), Vec::<String>::new());
    assert_eq!(
        types_a_text_restore_loses("«class PNGf», 40018, «class 8BPS», 9000, TIFF picture, 70000"),
        ["«class PNGf»", "«class 8BPS»", "TIFF picture"]
    );
    assert_eq!(
        types_a_text_restore_loses("«class RTF », 300, «class utf8», 5, string, 5"),
        ["«class RTF »"]
    );
}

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
#[ignore = "opens the real app and writes the system clipboard: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_pastes_the_clipboard_into_a_terminal() {
    let bin = wdio_bin("real_app_pastes_the_clipboard_into_a_terminal");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    let data = tempfile::tempdir().expect("data dir");
    let out = data.path().join("cat-out.txt");
    let nonce = std::process::id();
    let by_key = format!("HYLLA-CMD-V-{nonce}");
    let by_menu = format!("HYLLA-MENU-PASTE-{nonce}");

    let _saved = SavedClipboard::take("real_app_pastes_the_clipboard_into_a_terminal");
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

    let report = data.path().join("native-input.json");
    set_clipboard(by_key.as_bytes());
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

    set_clipboard(by_menu.as_bytes());
    // WebKit's own page menu is modal and would open over whatever is in front
    // of this window, so the click is sent only where the terminal answers it.
    let target = app
        .run_async(&page(
            "const trigger = document.querySelector('[data-testid=\"terminal-clipboard-trigger\"]');
             if (!trigger) { done({ ok: false, error: 'the terminal has no menu of its own' }); return; }
             const r = trigger.querySelector('.xterm-screen').getBoundingClientRect();
             done({ ok: true, x: r.left + 40, y: r.top + 40, dpr: window.devicePixelRatio });",
        ))
        .await;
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

/// Puts on the system clipboard what Finder's Copy of `file` puts there: its
/// file URL, its name as text, and its icon as a picture.
fn copy_file_as_finder_does(file: &Path) {
    jxa(&format!(
        "const p = {path};
         const item = $.NSPasteboardItem.alloc.init;
         item.setStringForType($.NSURL.fileURLWithPath(p).absoluteString, 'public.file-url');
         item.setStringForType($(p).lastPathComponent, 'public.utf8-plain-text');
         const icon = $.NSWorkspace.sharedWorkspace.iconForFile(p);
         icon.setSize($.NSMakeSize(1024, 1024));
         item.setDataForType(icon.TIFFRepresentation, 'public.tiff');
         pb.writeObjects($([item]));",
        path = serde_json::to_string(&file.display().to_string()).expect("json"),
    ));
}

/// Puts the picture in `png` on the system clipboard, with no file: what a
/// screenshot taken to the clipboard leaves there.
fn copy_picture(png: &Path) {
    jxa(&format!(
        "const data = $.NSData.dataWithContentsOfFile({path});
         pb.setDataForType($.NSImage.alloc.initWithData(data).TIFFRepresentation, 'public.tiff');
         pb.setDataForType(data, 'public.png');",
        path = serde_json::to_string(&png.display().to_string()).expect("json"),
    ));
}

/// Runs `body` with `pb` bound to the cleared general pasteboard.
fn jxa(body: &str) {
    let script = format!(
        "ObjC.import('AppKit');
         const pb = $.NSPasteboard.generalPasteboard;
         pb.clearContents;
         {body}
         'ok';"
    );
    let out = std::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", &script])
        .output()
        .expect("run osascript");
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "ok",
        "clipboard write failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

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
#[ignore = "opens the real app and writes the system clipboard: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_pastes_a_copied_file_by_name_and_a_copied_picture_empty() {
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

    let _saved = SavedClipboard::take(TEST);
    let app = RealApp::launch(&bin, data.path()).await;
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
    copy_file_as_finder_does(&picture);
    let pressed = app.run_async(&page(cmd_v)).await;
    assert_eq!(
        pressed["alerts"],
        serde_json::json!([]),
        "copied file: {pressed}"
    );
    copy_picture(&picture);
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

    drop(app.end().await);
}
