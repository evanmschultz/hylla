//! Every quit a person starts asks first, in the real app: Cmd-Q, the menu's
//! Quit, the Dock's Quit and closing the window. Each is sent the way AppKit
//! sends it (`src/wdio_native.rs`), and each must raise "Quit Hylla?" with the
//! app still running. Cancel keeps it running; Quit ends it and leaves the
//! terminal service and its shell running. An update's "update now" is the
//! one quit that does not ask (`real_app_update_keeps_shells.rs`).
//!
//! Opt-in, as every real-app suite is: it opens a window, and it needs a
//! binary that embeds the front end. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored` and no binary, it fails as NOT RUN.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use real_app::RealApp;

const ASK: Duration = Duration::from_secs(2);

/// What every quit question says first: it is what a quit does now.
const KEEP_RUNNING: [&str; 2] = [
    "Your terminals keep running in the background.",
    "They come back when you open Hylla again.",
];

fn short_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("tempdir")
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// What the page shows of the quit question now.
const QUESTION: &str = "const done = arguments[arguments.length - 1];
  const dialog = [...document.querySelectorAll('[role=\"alertdialog\"]')]
    .find((d) => d.querySelector('h2')?.textContent === 'Quit Hylla?');
  if (!dialog) { done({ ok: false }); return; }
  done({ ok: true,
    lines: [...(document.getElementById(dialog.getAttribute('aria-describedby'))
      ?.querySelectorAll('p') ?? [])].map((p) => p.textContent),
    buttons: [...dialog.querySelectorAll('button')].map((b) => b.textContent)
      .filter((t) => t) });";

/// Waits until the page holds every quit for its question: a quit sent
/// before then has nobody to ask, and goes through.
async fn armed(app: &RealApp) {
    app.until_ok(
        "the quit question to be armed",
        Duration::from_secs(60),
        "const done = arguments[arguments.length - 1];
         done({ ok: document.documentElement.dataset.quitGuard === 'armed' });",
    )
    .await;
}

/// Sends `input` through AppKit and does not wait for its report: a quit
/// that goes through ends the app inside the call, and its WebDriver with it,
/// which the caller reads from the pid.
async fn send(app: &RealApp, input: serde_json::Value, report: &Path) -> Result<(), String> {
    let asked = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
               { event: 'wdio-native-input', payload: { input: arguments[0], report: arguments[1] } })
               .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
            serde_json::json!([input, report.display().to_string()]),
        )
        .await?;
    if asked["ok"] == true {
        Ok(())
    } else {
        Err(format!("the input was not sent: {asked}"))
    }
}

/// The question `input` raised, or why there is none: the app quit without
/// asking, or neither asked nor quit.
async fn asked(
    app: &RealApp,
    pid: u32,
    what: &str,
    input: serde_json::Value,
    report: &Path,
) -> Result<serde_json::Value, String> {
    // A report left from an earlier input would be read as this one's.
    let _ = std::fs::remove_file(report);
    let sent = send(app, input, report).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        // Read from the pid: a WebDriver that stopped answering says nothing
        // on its own about whether the app ended.
        if !alive(pid) {
            return Err(format!("{what}: the app quit without asking"));
        }
        let seen = app
            .try_run_async_with(QUESTION, serde_json::json!([]))
            .await;
        if let Ok(seen) = &seen {
            if seen["ok"] == true {
                return Ok(seen.clone());
            }
        }
        if Instant::now() >= deadline {
            let said = std::fs::read_to_string(report).unwrap_or_else(|e| format!("<{e}>"));
            return Err(format!(
                "{what}: no question within 20s and the app still runs; sending said {sent:?}, \
                 the page said {seen:?}, AppKit said {said}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Presses the question's button named `name`.
async fn press(app: &RealApp, name: &str) {
    let pressed = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
             const dialog = document.querySelector('[role=\"alertdialog\"]');
             const button = [...(dialog?.querySelectorAll('button') ?? [])]
               .find((b) => b.textContent === arguments[0]);
             if (!button) { done({ ok: false }); return; }
             button.click();
             done({ ok: true });",
            serde_json::json!([name]),
        )
        .await;
    assert_eq!(pressed["ok"], true, "no {name:?} button: {pressed}");
}

/// Asks with `input`, checks the words, cancels, and checks the app runs on
/// with the question gone.
async fn asks_and_cancels(what: &str, input: serde_json::Value) {
    let bin = real_app::wdio_bin(what);
    let data = short_dir("qa");
    let app = RealApp::launch(&bin, data.path()).await;
    let pid = app.app.pid.expect("the app's pid");
    armed(&app).await;
    let report = data.path().join("native-input.json");
    let seen = asked(&app, pid, what, input, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(seen["lines"][0], KEEP_RUNNING[0], "{what}: {seen}");
    assert_eq!(
        seen["buttons"],
        serde_json::json!(["Cancel", "Quit"]),
        "{seen}"
    );
    press(&app, "Cancel").await;
    app.until_ok(
        "the question to close",
        Duration::from_secs(10),
        "const done = arguments[arguments.length - 1];
         done({ ok: !document.querySelector('[role=\"alertdialog\"]') });",
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(alive(pid), "{what}: Cancel quit the app");
    println!("{what}: asked {seen}, cancelled, still running");
    drop(app.end().await);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_menus_quit_asks_first() {
    asks_and_cancels(
        "real_app_the_menus_quit_asks_first",
        serde_json::json!({ "kind": "quit_menu_item" }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_docks_quit_asks_first() {
    asks_and_cancels(
        "real_app_the_docks_quit_asks_first",
        serde_json::json!({ "kind": "quit_apple_event" }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_closing_the_window_asks_first() {
    asks_and_cancels(
        "real_app_closing_the_window_asks_first",
        serde_json::json!({ "kind": "close_window" }),
    )
    .await;
}

/// Cmd-Q, sent as the key a person presses, asks; Quit then ends the app,
/// and the terminal service and the shell it holds keep running. With
/// `HYLLA_REALAPP_SHOT_DIR` set, the question's pixels are kept there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_cmd_q_asks_and_quit_keeps_the_shells() {
    let what = "real_app_cmd_q_asks_and_quit_keeps_the_shells";
    let bin = real_app::wdio_bin(what);
    let data = short_dir("qq");
    let socket = data.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    let app = RealApp::launch(&bin, data.path()).await;
    let pid = app.app.pid.expect("the app's pid");
    open_terminal(&app).await;
    let shell = until("a desktop shell", Duration::from_secs(90), || {
        hylla_sessions::list(&socket, ASK).ok().and_then(|listed| {
            listed
                .into_iter()
                .find(|l| l.session.starts_with("desktop-") && l.exited.is_none())
        })
    });
    let daemon = hylla_sessions::identify(&socket, ASK).expect("the daemon");
    armed(&app).await;
    let report = data.path().join("native-input.json");
    let cmd_q = serde_json::json!({ "kind": "command_key", "chars": "q", "key_code": 12 });
    let seen = asked(&app, pid, what, cmd_q, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    if let Some(dir) = std::env::var_os(real_app::SHOT_DIR_ENV) {
        app.screenshot(&PathBuf::from(dir).join("real-app-quit-question.png"))
            .await;
    }
    // A desktop terminal, nothing unsaved: only what the quit keeps is said.
    assert_eq!(seen["lines"], serde_json::json!(KEEP_RUNNING), "{seen}");
    // The app ends while it answers, so the press may hear nothing back.
    let pressed = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1];
             const button = [...document.querySelectorAll('[role=\"alertdialog\"] button')]
               .find((b) => b.textContent === 'Quit');
             if (!button) { done({ ok: false }); return; }
             button.click();
             done({ ok: true });",
            serde_json::json!([]),
        )
        .await;
    if let Ok(answer) = &pressed {
        assert_eq!(answer["ok"], true, "no Quit button: {answer}");
    }
    until("the app to quit", Duration::from_secs(30), || {
        (!alive(pid)).then_some(())
    });
    let mut reaped = app.end().await;
    // Gone: nothing may signal its pid again, which the system may reuse.
    reaped.pid = None;
    assert!(alive(daemon.pid), "the quit ended the terminal service");
    assert!(alive(shell.pid), "the quit ended the shell");
    let held = hylla_sessions::list(&socket, ASK).expect("the listing");
    assert!(
        held.iter()
            .any(|l| l.session == shell.session && l.pid == shell.pid && l.exited.is_none()),
        "the shell is not held after the quit: {held:?}"
    );
    println!(
        "Cmd-Q asked {seen}; Quit ended pid {pid}; shell {} (pid {}) runs on in daemon pid {}",
        shell.session, shell.pid, daemon.pid
    );
    drop(reaped);
}

fn until<T>(what: &str, within: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + within;
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}: not within {within:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Opens a terminal the way a person does: the Terminals panel's "New
/// terminal".
async fn open_terminal(app: &RealApp) {
    app.until_ok(
        "a terminal",
        Duration::from_secs(60),
        "const done = arguments[arguments.length - 1];
         if (document.querySelector('.xterm')) { done({ ok: true }); return; }
         const make = document.querySelector('button[aria-label=\"New terminal\"]');
         const panel = [...document.querySelectorAll('[data-panel-id]')]
           .find((b) => /terminal/i.test(b.dataset.panelId));
         if (make) make.click();
         else if (panel && panel.getAttribute('aria-pressed') !== 'true') panel.click();
         else document.querySelector('aside[data-folded=\"true\"] > button')?.click();
         done({ ok: false });",
    )
    .await;
}
