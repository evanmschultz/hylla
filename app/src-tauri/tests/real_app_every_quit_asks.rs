//! No quit asks the person anything, in the real app: Cmd-Q, the menu's Quit,
//! the Dock's Quit, closing the window, and the Mac's own shutdown, restart
//! and logout. Each is sent the way AppKit sends it (`src/wdio_native.rs`),
//! and each must end the app with no dialog shown, leaving the terminal
//! service and its shell running. The page saves before a person's quit: a
//! sidebar choice made the moment before is there at the next launch. The
//! Mac's own quit waits for no page.
//!
//! The file keeps the name the gate's filters know it by.
//!
//! Opt-in, as every real-app suite is: it opens a window, and it needs a
//! binary that embeds the front end. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored` and no binary, it fails as NOT RUN.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::Path;
use std::time::{Duration, Instant};

use real_app::RealApp;

const ASK: Duration = Duration::from_secs(2);

/// Longer than the page may take over its saves before it quits anyway.
const QUIT_WITHIN: Duration = Duration::from_secs(30);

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

/// Any dialog the page shows now that asks the person something.
const DIALOG: &str = "const done = arguments[arguments.length - 1];
  const dialog = document.querySelector('[role=\"alertdialog\"]');
  done({ asked: !!dialog, says: dialog?.textContent ?? null });";

/// Waits until the page holds every quit for its saves: a quit sent before
/// then goes through with nothing saved, and proves nothing of the page.
async fn armed(app: &RealApp) {
    app.until_ok(
        "the page to hold a quit for its saves",
        Duration::from_secs(60),
        "const done = arguments[arguments.length - 1];
         done({ ok: document.documentElement.dataset.quitGuard === 'armed' });",
    )
    .await;
}

/// Sends `input` through AppKit and does not wait for its report: a quit
/// ends the app, and its WebDriver with it, which the caller reads from the
/// pid.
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

/// Sends `input` and waits for the app to end by itself. An error says why
/// it did not: the page showed a dialog, or the app still runs.
async fn quits_unasked(
    app: &RealApp,
    pid: u32,
    what: &str,
    input: serde_json::Value,
    report: &Path,
) -> Result<(), String> {
    // A report left from an earlier input would be read as this one's.
    let _ = std::fs::remove_file(report);
    let sent = send(app, input, report).await;
    let deadline = Instant::now() + QUIT_WITHIN;
    loop {
        // Read from the pid: a WebDriver that stopped answering says nothing
        // on its own about whether the app ended.
        if !alive(pid) {
            return Ok(());
        }
        // A page on its way out may not answer; only a dialog it shows counts.
        let seen = app.try_run_async_with(DIALOG, serde_json::json!([])).await;
        if let Ok(seen) = &seen {
            if seen["asked"] == true {
                return Err(format!("{what}: the quit showed a dialog: {seen}"));
            }
        }
        if Instant::now() >= deadline {
            let said = std::fs::read_to_string(report).unwrap_or_else(|e| format!("<{e}>"));
            return Err(format!(
                "{what}: the app still runs {QUIT_WITHIN:?} after the quit; sending said \
                 {sent:?}, the page said {seen:?}, AppKit said {said}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Keeps the page's own quit (`app_quit`) from ever reaching the app, at the
/// page's IPC. A quit the app holds for the page then never ends the app, as
/// this build has no bound on the hold; only a quit that waits for no page
/// does. The control: a call sent through the same IPC is counted, so a page
/// whose calls go another way fails here and not by passing.
const PAGE_NEVER_QUITS: &str = "const done = arguments[arguments.length - 1];
  const internals = window.__TAURI_INTERNALS__;
  const original = window.fetch.bind(window);
  const url = (cmd) => internals.convertFileSrc(cmd, 'ipc');
  window.__quitHeld = { seen: 0, quits: 0 };
  window.fetch = (input, options) => {
    if (input === url('app_quit_guard_ready')) window.__quitHeld.seen++;
    if (input === url('app_quit')) {
      window.__quitHeld.quits++;
      return new Promise(() => {});
    }
    return original(input, options);
  };
  internals.invoke('app_quit_guard_ready').then(
    () => done({ ok: window.__quitHeld.seen === 1, seen: window.__quitHeld.seen }),
    (e) => done({ ok: false, error: String(e) }));";

/// Opens a terminal, quits with `input`, and needs the app gone with no
/// dialog shown and the terminal service and its shell still running.
async fn quits_keeping_the_shells(what: &str, input: serde_json::Value) {
    quits_keeping_the_shells_with(what, input, None).await;
}

/// [`quits_keeping_the_shells`], running `before` in the page just before
/// the quit is sent; it must answer `ok`.
async fn quits_keeping_the_shells_with(what: &str, input: serde_json::Value, before: Option<&str>) {
    let bin = real_app::wdio_bin(what);
    let data = short_dir("qa");
    let socket = data.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    println!("{what}: fresh launch starting");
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
    if let Some(before) = before {
        let ran = app.run_async(before).await;
        assert_eq!(ran["ok"], true, "{what}: {ran}");
    }
    let report = data.path().join("native-input.json");
    quits_unasked(&app, pid, what, input, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    let mut reaped = app.end().await;
    // Gone: nothing may signal its pid again, which the system may reuse.
    reaped.pid = None;
    assert!(
        alive(daemon.pid),
        "{what}: the quit ended the terminal service"
    );
    assert!(alive(shell.pid), "{what}: the quit ended the shell");
    let held = hylla_sessions::list(&socket, ASK).expect("the listing");
    assert!(
        held.iter()
            .any(|l| l.session == shell.session && l.pid == shell.pid && l.exited.is_none()),
        "{what}: the shell is not held after the quit: {held:?}"
    );
    println!(
        "{what}: pid {pid} quit unasked; shell {} (pid {}) runs on in daemon pid {}",
        shell.session, shell.pid, daemon.pid
    );
    drop(reaped);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_menus_quit_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_the_menus_quit_ends_the_app_unasked",
        serde_json::json!({ "kind": "quit_menu_item" }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_docks_quit_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_the_docks_quit_ends_the_app_unasked",
        serde_json::json!({ "kind": "quit_apple_event" }),
    )
    .await;
}

/// Shutting down, restarting or logging out of the Mac: the system's quit,
/// carrying its reason, ends Hylla at once, with no dialog and without
/// waiting for the page, since a quit the app holds calls the Mac's shutdown
/// off. The page here can never quit the app itself ([`PAGE_NEVER_QUITS`]),
/// so the app ends only if it held nothing. The quit is sent to this app
/// alone; the Mac is never shut down, so the terminal service is still there
/// to be checked, and whether the Mac's own shutdown then goes on is not
/// shown here.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_shutting_down_restarting_or_logging_out_ends_the_app_unheld() {
    for code in ["shut", "rest", "logo"] {
        quits_keeping_the_shells_with(
            &format!(
                "real_app_shutting_down_restarting_or_logging_out_ends_the_app_unheld ({code})"
            ),
            serde_json::json!({ "kind": "quit_apple_event", "reason": code }),
            Some(PAGE_NEVER_QUITS),
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_closing_the_window_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_closing_the_window_ends_the_app_unasked",
        serde_json::json!({ "kind": "close_window" }),
    )
    .await;
}

/// Cmd-Q, sent as the key a person presses.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_cmd_q_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_cmd_q_ends_the_app_unasked",
        serde_json::json!({ "kind": "command_key", "chars": "q", "key_code": 12 }),
    )
    .await;
}

/// A paused debounce makes the page-exit edge independent of WebDriver speed.
/// The real click, IPC, database and next boot are not replaced.
const CHOOSE_BEFORE_SAVE: &str = "const done = arguments[arguments.length - 1];
  const button = document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"terminals\"]');
  if (!button) { done({ ok: false, error: 'no Terminals button' }); return; }
  const timeout = window.setTimeout.bind(window);
  window.__heldLayoutTimers = 0;
  window.setTimeout = (callback, delay, ...args) => {
    if (delay === 300) {
      window.__heldLayoutTimers++;
      return timeout(callback, 2147483647, ...args);
    }
    return timeout(callback, delay, ...args);
  };
  button.click();
  timeout(() => done({ ok: button.getAttribute('aria-pressed') === 'true'
    && window.__heldLayoutTimers > 0, held: window.__heldLayoutTimers }), 0);";

async fn saved_layout(app: &RealApp) -> serde_json::Value {
    let answer = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_ui_layout_get')
               .then((row) => done({ ok: true, row }),
                 (e) => done({ ok: false, error: String(e) }));",
        )
        .await;
    assert_eq!(answer["ok"], true, "{answer}");
    answer["row"].clone()
}

async fn files_baseline(app: &RealApp) {
    armed(app).await;
    // Files showing already, a press on it folds the sidebar, and the fold
    // then takes the rail away: a second press on the same button, landing
    // after that, reaches nothing. Switching to another panel and back never
    // folds, and each press finds its button afresh once the last one drew.
    let shown = app
        .run_async(&press_panel("explorer", "source-control"))
        .await;
    assert_eq!(shown["ok"], true, "{shown}");
    if shown["pressed"] == "source-control" {
        app.until_ok(
            "Source control shown before Files is chosen again",
            Duration::from_secs(30),
            &panel_pressed("source-control"),
        )
        .await;
        let back = app.run_async(&press_panel("explorer", "explorer")).await;
        assert_eq!(back["ok"], true, "{back}");
    }
    // Only the baseline waits for a save. The choice under test never does.
    app.until_ok(
        "Files saved before the choice under test",
        Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('hylla_ui_layout_get')
           .then((row) => done({ ok: row?.active.primary === 'explorer', row }));",
    )
    .await;
}

/// Presses the Workspace rail's `view` button, or `instead` when `view` is
/// showing already, and says which it pressed.
fn press_panel(view: &str, instead: &str) -> String {
    format!(
        "const done = arguments[arguments.length - 1];
         const rail = (id) => document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"' + id + '\"]');
         const shown = rail('{view}')?.getAttribute('aria-pressed') === 'true';
         const id = shown ? '{instead}' : '{view}';
         const button = rail(id);
         if (!button) {{ done({{ ok: false, error: 'no ' + id + ' button' }}); return; }}
         button.click();
         done({{ ok: true, pressed: id }});"
    )
}

/// Answers `ok` once the Workspace rail shows `view` pressed.
fn panel_pressed(view: &str) -> String {
    format!(
        "const done = arguments[arguments.length - 1];
         done({{ ok: document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"{view}\"]')
           ?.getAttribute('aria-pressed') === 'true' }});"
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_keeps_a_sidebar_choice_before_its_debounce() {
    let bin = real_app::wdio_bin("real_app_quit_keeps_a_sidebar_choice_before_its_debounce");
    let data = short_dir("layout-quit");
    let home = short_dir("layout-home");
    let app = RealApp::launch_in_home(&bin, data.path(), home.path()).await;
    files_baseline(&app).await;
    let chose = app.run_async(CHOOSE_BEFORE_SAVE).await;
    assert_eq!(chose["ok"], true, "{chose}");
    assert_eq!(saved_layout(&app).await["active"]["primary"], "explorer");
    let pid = app.app.pid.expect("app pid");
    quits_unasked(
        &app,
        pid,
        "quit after a sidebar choice",
        serde_json::json!({ "kind": "quit_menu_item" }),
        &data.path().join("quit.json"),
    )
    .await
    .unwrap_or_else(|why| panic!("{why}"));
    let mut before = app.end().await;
    before.pid = None;
    let again = RealApp::relaunch(&bin, data.path(), before).await;
    armed(&again).await;
    assert_eq!(
        saved_layout(&again).await["active"]["primary"],
        "terminals",
        "the quit discarded the last sidebar choice"
    );
    again.until_ok(
        "the relaunched sidebar shows Terminals",
        Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         done({ ok: document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"terminals\"]')
           ?.getAttribute('aria-pressed') === 'true' });",
    )
    .await;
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
