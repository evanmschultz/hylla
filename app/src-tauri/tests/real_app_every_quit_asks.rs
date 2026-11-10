//! Every quit a person starts asks first, in the real app: Cmd-Q, the menu's
//! Quit, the Dock's Quit, closing the window, and the Mac's own shutdown,
//! restart and logout. Each is sent the way AppKit
//! sends it (`src/wdio_native.rs`), and each must raise "Quit Hylla?" with the
//! app still running. Cancel keeps it running; Quit ends it and leaves the
//! terminal service and its shell running. A quit sent while the main window
//! is minimised behind Settings brings that window back to ask. An update's "update now" is the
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

/// Waits until the question has finished appearing: a picture taken while it
/// still fades in shows it half see-through over the page.
async fn settled(app: &RealApp) {
    app.until_ok(
        "the question to finish appearing",
        Duration::from_secs(10),
        "const done = arguments[arguments.length - 1];
         const dialog = document.querySelector('[role=\"alertdialog\"]');
         const moving = document.getAnimations().filter((a) => a.playState === 'running');
         done({ ok: !!dialog && moving.length === 0
                && getComputedStyle(dialog).opacity === '1',
                moving: moving.length, opacity: dialog && getComputedStyle(dialog).opacity });",
    )
    .await;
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
    asks_and_cancels_logging(what, input, None, KEEP_RUNNING[0]).await;
}

/// [`asks_and_cancels`], also checking the app wrote `logged`: the proof a
/// system quit's reason reached the app, so the question it raised was not
/// asked for want of reading it. `first` is the question's first line.
async fn asks_and_cancels_logging(
    what: &str,
    input: serde_json::Value,
    logged: Option<&str>,
    first: &str,
) {
    let bin = real_app::wdio_bin(what);
    let data = short_dir("qa");
    println!("{what}: fresh launch starting");
    let app = RealApp::launch(&bin, data.path()).await;
    let pid = app.app.pid.expect("the app's pid");
    armed(&app).await;
    let report = data.path().join("native-input.json");
    let seen = asked(&app, pid, what, input, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(seen["lines"][0], first, "{what}: {seen}");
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
    let reaped = app.end().await;
    if let Some(logged) = logged {
        let out = reaped.output();
        assert!(
            out.contains(logged),
            "{what}: the app never wrote {logged:?}:\n{out}"
        );
    }
    drop(reaped);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_menus_quit_asks_first() {
    let _workspace = real_app::WorkspaceGuard::begin("real_app_the_menus_quit_asks_first");
    asks_and_cancels(
        "real_app_the_menus_quit_asks_first",
        serde_json::json!({ "kind": "quit_menu_item" }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_docks_quit_asks_first() {
    let _workspace = real_app::WorkspaceGuard::begin("real_app_the_docks_quit_asks_first");
    asks_and_cancels(
        "real_app_the_docks_quit_asks_first",
        serde_json::json!({ "kind": "quit_apple_event" }),
    )
    .await;
}

/// Shutting down, restarting or logging out of the Mac asks, as any terminal
/// app does (DL-645 item 3): the system's quit, carrying its reason, raises
/// the question, and Cancel keeps Hylla running. There macOS ends the terminal
/// service too, so the question says the terminals end (DL-653 item 2). The
/// quit is sent to this app alone; the Mac is never shut down.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_shutting_down_restarting_or_logging_out_asks_first() {
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_shutting_down_restarting_or_logging_out_asks_first",
    );
    for (code, reason, first) in [
        ("shut", "Shutdown", "Shutting down ends your terminals."),
        ("rsdn", "Shutdown", "Shutting down ends your terminals."),
        ("rest", "Restart", "Restarting ends your terminals."),
        ("rrst", "Restart", "Restarting ends your terminals."),
        ("logo", "Logout", "Logging out ends your terminals."),
        ("rlgo", "Logout", "Logging out ends your terminals."),
    ] {
        asks_and_cancels_logging(
            &format!("real_app_shutting_down_restarting_or_logging_out_asks_first ({code})"),
            serde_json::json!({ "kind": "quit_apple_event", "reason": code }),
            Some(&format!("the system asks Hylla to quit for a {reason}")),
            first,
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_closing_the_window_asks_first() {
    let _workspace = real_app::WorkspaceGuard::begin("real_app_closing_the_window_asks_first");
    asks_and_cancels(
        "real_app_closing_the_window_asks_first",
        serde_json::json!({ "kind": "close_window" }),
    )
    .await;
}

/// What AppKit says of the app's windows now (`wdio_native`'s `window_state`).
async fn windows(app: &RealApp, report: &Path) -> serde_json::Value {
    app.native_input(report, serde_json::json!({ "kind": "window_state" }))
        .await
}

/// The window `label` in a [`windows`] answer, and its place front to back.
fn window<'a>(state: &'a serde_json::Value, label: &str) -> (usize, &'a serde_json::Value) {
    state["windows"]
        .as_array()
        .and_then(|all| all.iter().enumerate().find(|(_, w)| w["label"] == label))
        .unwrap_or_else(|| panic!("no window {label:?}: {state}"))
}

/// The question shows only in the main window. Minimised, and behind
/// Settings, it would hold the quit where nobody sees it and Cmd-Q would look
/// dead, so asking brings it back: out of the Dock, shown, and in front of
/// Settings. This build runs unseen, so it never makes itself the active app
/// to do it, and that is checked too. With `HYLLA_REALAPP_SHOT_DIR` set, the
/// window's pixels are kept there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_a_quit_brings_a_minimised_window_back_to_ask() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_a_quit_brings_a_minimised_window_back_to_ask");
    let what = "real_app_a_quit_brings_a_minimised_window_back_to_ask";
    let bin = real_app::wdio_bin(what);
    let data = short_dir("qm");
    let app = RealApp::launch(&bin, data.path()).await;
    let pid = app.app.pid.expect("the app's pid");
    armed(&app).await;
    let report = data.path().join("native-input.json");
    let opened = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('open_settings_window', { tab: null })
               .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
        )
        .await;
    assert_eq!(opened["ok"], true, "{opened}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let state = windows(&app, &report).await;
        let has = |l: &str| {
            state["windows"]
                .as_array()
                .is_some_and(|all| all.iter().any(|w| w["label"] == l && w["visible"] == true))
        };
        if has("settings") {
            break;
        }
        assert!(Instant::now() < deadline, "Settings never showed: {state}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let minimised = app
        .native_input(&report, serde_json::json!({ "kind": "minimize_window" }))
        .await;
    assert_eq!(minimised["miniaturized"], true, "{minimised}");
    let before = windows(&app, &report).await;
    let (_, main) = window(&before, "main");
    assert_eq!(main["miniaturized"], true, "{before}");

    let cmd_q = serde_json::json!({ "kind": "command_key", "chars": "q", "key_code": 12 });
    let seen = asked(&app, pid, what, cmd_q, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(seen["lines"][0], KEEP_RUNNING[0], "{seen}");
    let deadline = Instant::now() + Duration::from_secs(20);
    let after = loop {
        let state = windows(&app, &report).await;
        let (place, main) = window(&state, "main");
        if main["miniaturized"] == false && main["visible"] == true && place == 0 {
            break state;
        }
        assert!(
            Instant::now() < deadline,
            "the question opened but its window did not come back in front: before {before}, \
             now {state}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let (main_at, _) = window(&after, "main");
    let (settings_at, _) = window(&after, "settings");
    assert!(
        main_at < settings_at,
        "Settings is still over the question: {after}"
    );
    assert_eq!(
        after["app_active"], false,
        "a build that runs unseen made itself the active app: {after}"
    );
    if let Some(dir) = std::env::var_os(real_app::SHOT_DIR_ENV) {
        settled(&app).await;
        app.screenshot(&PathBuf::from(dir).join("real-app-quit-question-brought-back.png"))
            .await;
    }
    press(&app, "Cancel").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(alive(pid), "{what}: Cancel quit the app");
    println!("{what}: minimised behind Settings {before}; asked {seen}; brought back {after}");
    drop(app.end().await);
}

/// The main window's frame, as AppKit keeps it, minimised or not.
async fn main_frame(app: &RealApp, report: &Path) -> serde_json::Value {
    let state = windows(app, report).await;
    window(&state, "main").1["frame"].clone()
}

/// A quit asked from a minimised window brings it back to ask, and that must
/// not change the window: the app saves, for its next launch, the size the
/// person left it at, not whatever size something outside the app gave it
/// while the question showed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_a_quit_from_a_minimised_window_keeps_its_frame() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_a_quit_from_a_minimised_window_keeps_its_frame");
    let what = "real_app_a_quit_from_a_minimised_window_keeps_its_frame";
    let bin = real_app::wdio_bin(what);
    let data = short_dir("qf");
    let report = data.path().join("native-input.json");
    let app = RealApp::launch(&bin, data.path()).await;
    let pid = app.app.pid.expect("the app's pid");
    armed(&app).await;
    // The person's own frame, not the one a first launch opens at: a relaunch
    // that read nothing saved would open at that one, and pass.
    let opened = main_frame(&app, &report).await;
    let first = |i: usize| opened[i].as_f64().expect("a frame number");
    app.native_input(
        &report,
        serde_json::json!({
            "kind": "set_frame",
            "x": first(0) + 40.0, "y": first(1) + 30.0, "w": first(2) - 60.0, "h": first(3) - 40.0,
        }),
    )
    .await;
    let before = main_frame(&app, &report).await;
    assert_ne!(before, opened, "the window kept the frame it opened at");
    let minimised = app
        .native_input(&report, serde_json::json!({ "kind": "minimize_window" }))
        .await;
    assert_eq!(minimised["miniaturized"], true, "{minimised}");
    let cmd_q = serde_json::json!({ "kind": "command_key", "chars": "q", "key_code": 12 });
    asked(&app, pid, what, cmd_q, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    // What a tiling window manager does to a window back from the Dock: it
    // gives it a tile's frame while the question shows.
    let at = |i: usize| before[i].as_f64().expect("a frame number");
    let tiled = app
        .native_input(
            &report,
            serde_json::json!({
                "kind": "set_frame",
                "x": at(0), "y": at(1), "w": at(2) - 120.0, "h": at(3) + 90.0,
            }),
        )
        .await;
    let asking = main_frame(&app, &report).await;
    assert_ne!(asking, before, "the window took no tile's frame: {tiled}");
    let scale = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1]; done(window.devicePixelRatio);",
            serde_json::json!([]),
        )
        .await
        .ok()
        .and_then(|s| s.as_f64())
        .expect("the page's pixel ratio");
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
    // What the app saved at exit is what the next launch opens at. Read from
    // the store rather than from a relaunched window: a window manager may
    // tile a window as it opens, and that frame is the manager's, not the
    // app's. Under the app's configured identifier, whatever bundle id it ran
    // as, in the home this launch had.
    let reaped = app.end().await;
    let stores: Vec<serde_json::Value> =
        std::fs::read_dir(reaped.home().join("Library/Application Support"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|d| std::fs::read(d.path().join(".window-state.json")).ok())
            .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
            .collect();
    let [store] = stores.as_slice() else {
        panic!("not one window-state store in the app's home: {stores:?}");
    };
    let saved = (
        store["main"]["width"].as_f64(),
        store["main"]["height"].as_f64(),
    );
    // What the app said of the frames it kept, for a failure to be read by.
    let said: Vec<String> = std::fs::read_dir(reaped.home().join("Library/Logs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| std::fs::read_to_string(d.path().join("Hylla.log")).ok())
        .flat_map(|log| {
            log.lines()
                .filter(|l| l.contains("quit:"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    println!(
        "{what}: before {before}; asking {asking}; saved at exit {store}; the app said {said:?}"
    );
    assert_eq!(
        saved,
        (Some(at(2) * scale), Some(at(3) * scale)),
        "the size saved at exit is the one the question showed at, not the person's"
    );
}

/// Cmd-Q, sent as the key a person presses, asks; Quit then ends the app,
/// and the terminal service and the shell it holds keep running. With
/// `HYLLA_REALAPP_SHOT_DIR` set, the question's pixels are kept there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_cmd_q_asks_and_quit_keeps_the_shells() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_cmd_q_asks_and_quit_keeps_the_shells");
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
        settled(&app).await;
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_quit_keeps_a_sidebar_choice_before_its_debounce");
    let bin = real_app::wdio_bin("real_app_quit_keeps_a_sidebar_choice_before_its_debounce");
    let data = short_dir("layout-quit");
    let home = short_dir("layout-home");
    let app = RealApp::launch_in_home(&bin, data.path(), home.path()).await;
    files_baseline(&app).await;
    let chose = app.run_async(CHOOSE_BEFORE_SAVE).await;
    assert_eq!(chose["ok"], true, "{chose}");
    assert_eq!(saved_layout(&app).await["active"]["primary"], "explorer");
    let pid = app.app.pid.expect("app pid");
    asked(
        &app,
        pid,
        "quit after a sidebar choice",
        serde_json::json!({ "kind": "quit_menu_item" }),
        &data.path().join("quit.json"),
    )
    .await
    .unwrap_or_else(|why| panic!("{why}"));
    let pressed = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1];
             const button = [...document.querySelectorAll('[role=\"alertdialog\"] button')]
               .find((b) => b.textContent === 'Quit');
             if (!button) { done({ ok: false }); return; }
             button.click(); done({ ok: true });",
            serde_json::json!([]),
        )
        .await;
    if let Ok(answer) = pressed {
        assert_eq!(answer["ok"], true, "{answer}");
    }
    until("the confirmed quit", Duration::from_secs(30), || {
        (!alive(pid)).then_some(())
    });
    let mut before = app.end().await;
    before.pid = None;
    let again = RealApp::relaunch(&bin, data.path(), before).await;
    armed(&again).await;
    assert_eq!(
        saved_layout(&again).await["active"]["primary"],
        "terminals",
        "Quit discarded the last sidebar choice"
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
