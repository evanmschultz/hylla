//! A card's text is selected and copied in the REAL desktop app, as a person
//! does it: select the text in the card's panel, press Cmd+C, and the
//! clipboard holds it; Paste then puts it in the card's answer box. The real
//! window, web view, stylesheet and pasteboard are all in the path; jsdom
//! computes no selection and Playwright reaches no pasteboard.
//!
//! It copies twice: with Cmd+C, and with Copy from the two-finger-click menu.
//!
//! The clipboard is the app's private pasteboard (`src/wdio_native.rs`): the
//! system clipboard is never written, and the test fails if its change count
//! moved.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Asked for, it runs or fails as NOT RUN, never passes unrun.
//!
//! Cmd+C and the click are AppKit events (`src/wdio_native.rs`): a page event
//! never reaches WebKit's copy or its menu, so a test built on one would pass
//! whatever the selection is.

#![cfg(target_os = "macos")]

mod real_app;

use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph, WorkLimits};
use real_app::clipboard::SystemClipboard;
use real_app::{RealApp, wdio_bin};

/// Directory the screenshots land in.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

const TEST: &str = "real_app_copies_a_cards_text";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

/// A page script: `body` runs with `card` bound to the card id, `sel` to its
/// board button selector, `panel()` to the open card panel, `select(el)` to a
/// selection of everything in `el` that returns what was selected, and `done`
/// to the WebDriver callback.
fn page(card: &str, body: &str) -> String {
    let card = serde_json::to_string(card).expect("json");
    format!(
        "const done = arguments[arguments.length - 1];
const card = {card};
const sel = `[data-board-card-id=\"${{card}}\"]`;
const panel = () => document.querySelector('[data-testid=\"kanban-card-detail\"]');
const select = (el) => {{
  const s = getSelection();
  s.removeAllRanges();
  const r = document.createRange();
  r.selectNodeContents(el);
  s.addRange(r);
  return s.toString();
}};
const userSelect = (el) => getComputedStyle(el).webkitUserSelect;
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_copies_a_cards_text() {
    let _workspace = real_app::WorkspaceGuard::begin("real_app_copies_a_cards_text");
    let bin = wdio_bin(TEST);
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    let data = tempfile::tempdir().expect("data dir");
    let nonce = std::process::id();
    let title = format!("Copy card {nonce}");
    let body = format!("HYLLA-CARD-BODY-{nonce} is text to copy.");
    let before = format!("HYLLA-NOT-COPIED-{nonce}");

    let path = Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db");
    let author = Author::new("orchestrator").expect("author");
    let seeded = work
        .create_card(
            NewCard {
                key: "realapp-copy".into(),
                author: author.clone(),
                title: title.clone(),
                column: "backlog".into(),
                body: body.clone(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("seed the card");
    // A question on the card gives it an answer box to paste into.
    work.ask_about_card(
        &seeded,
        author,
        &WorkLimits::resolve(&cascade()).expect("limits"),
        None,
    )
    .await
    .expect("seed the card's question");
    let card = seeded.id.to_string();
    drop(work);

    let app = RealApp::launch(&bin, data.path()).await;
    let report = data.path().join("native-input.json");
    let system = SystemClipboard::note(&app, &report).await;

    // The board is a pane of the one window; its rail button shows it. A fresh
    // data dir may start its sidebar folded to an edge, which unfolds on a click.
    app.until_ok(
        "the seeded card on the real board",
        Duration::from_secs(60),
        &page(
            &card,
            "if (!document.querySelector(sel)) {
               const board = document.querySelector('[data-panel-id=\"board\"]');
               if (!board) document.querySelector('aside[data-folded=\"true\"] > button')?.click();
               else if (board.getAttribute('aria-pressed') === 'false') board.click();
               done({ ok: false });
             } else { done({ ok: true }); }",
        ),
    )
    .await;

    // The body sits under "About this card", closed until asked for.
    let opened = app
        .until_ok(
            "the card's body in its panel",
            Duration::from_secs(20),
            &page(
                &card,
                "const p = panel();
                 if (!p) { document.querySelector(sel).click(); done({ ok: false }); return; }
                 const about = [...p.querySelectorAll('details')]
                   .find((d) => d.querySelector('summary')?.textContent.trim() === 'About this card');
                 if (!about) { done({ ok: false, error: 'no About this card' }); return; }
                 about.open = true;
                 // Done sliding in: a screenshot mid-fade shows the board through it.
                 done({ ok: p.getAnimations({ subtree: true })
                   .every((a) => a.playState === 'finished') });",
            ),
        )
        .await;
    println!("panel: {opened}");

    let selected = app
        .run_async(&page(
            &card,
            "const p = panel();
             const about = [...p.querySelectorAll('details')]
               .find((d) => d.querySelector('summary')?.textContent.trim() === 'About this card');
             const title = p.querySelector('[data-slot=\"sheet-title\"]');
             const summary = about.querySelector('summary');
             const text = about.querySelector(':scope > div');
             const out = {
               ok: true,
               title: select(title),
               body: select(text),
               user_select: { title: userSelect(title), body: userSelect(text),
                              summary: userSelect(summary),
                              close: userSelect(p.querySelector('[data-sheet-close]')) },
             };
             // Left selected for the Cmd+C below.
             select(text);
             done(out);",
        ))
        .await;
    println!("selected: {selected}");
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-card-text-selected.png"))
            .await;
    }

    app.put_text(&report, &before).await;
    // Cmd+C (kVK_ANSI_C) as AppKit hands it on: the window's key equivalents
    // (the web view, which offers it to the page), then the menu item bound
    // to Cmd+C, whose action goes to the window's first responder. Behind
    // other windows the app is inactive and has no key window, so the menu
    // step is sent to that responder by itself.
    let by_window = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "command_key", "chars": "c", "key_code": 8 }),
        )
        .await;
    let by_menu = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "menu_item", "chars": "c" }),
        )
        .await;
    let copied = serde_json::json!({ "window": by_window, "menu": by_menu });
    println!("Cmd+C through AppKit: {copied}");
    let clip = clipboard_text_with(&app, &report, &body).await;

    // The two-finger click on the still-selected body, answered with Copy
    // from WebKit's own menu. The page guard decides whether that menu opens.
    app.put_text(&report, &before).await;
    let at = app
        .run_async(&page(
            &card,
            "const s = getSelection();
             const r = s.rangeCount ? s.getRangeAt(0).getClientRects()[0] : null;
             if (!r) { done({ ok: false, error: 'nothing selected', text: s.toString() }); return; }
             done({ ok: true, x: r.left + Math.min(20, r.width / 2), y: r.top + r.height / 2,
                    dpr: window.devicePixelRatio, text: s.toString() });",
        ))
        .await;
    assert_eq!(at["ok"], serde_json::Value::Bool(true), "{at}");
    let menu_report = data.path().join("native-menu.json");
    let clicked = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "context_menu", "x": at["x"], "y": at["y"],
                "device_pixel_ratio": at["dpr"], "choose": "Copy",
                "menu_report": menu_report.display().to_string() }),
        )
        .await;
    println!("two-finger click through AppKit: {clicked}");
    let deadline = Instant::now() + Duration::from_secs(10);
    let menu = loop {
        if let Ok(text) = std::fs::read_to_string(&menu_report) {
            break serde_json::from_str::<serde_json::Value>(&text).expect("menu report json");
        }
        if Instant::now() >= deadline {
            break serde_json::json!({ "error": "no native menu opened" });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    println!("native menu: {menu}");
    let by_menu_clip = clipboard_text_with(&app, &report, &body).await;

    // Paste from the menu into the card's answer box: `paste:` to the
    // window's first responder, as Edit > Paste and Cmd+V send it.
    let boxed = app
        .run_async(&page(
            &card,
            "const box = panel()?.querySelector('[data-testid=\"kanban-answer-form\"] textarea');
             if (!box) { done({ ok: false, error: 'the card has no answer box' }); return; }
             box.focus();
             box.setSelectionRange(box.value.length, box.value.length);
             done({ ok: document.activeElement === box, before: box.value });",
        ))
        .await;
    assert_eq!(boxed["ok"], serde_json::Value::Bool(true), "{boxed}");
    let pasted_by = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "menu_item", "chars": "v" }),
        )
        .await;
    println!("Paste through AppKit: {pasted_by}");
    let pasted = app
        .until_ok(
            "the copied text in the answer box",
            Duration::from_secs(10),
            &page(
                &card,
                &format!(
                    "const box = panel().querySelector('[data-testid=\"kanban-answer-form\"] textarea');
                     done({{ ok: box.value.includes({body}), value: box.value }});",
                    body = serde_json::to_string(&body).expect("json"),
                ),
            ),
        )
        .await;
    println!("answer box: {pasted}");
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-card-text-pasted.png"))
            .await;
    }

    let alerts = app
        .run_async(&page(
            &card,
            "done({ ok: true, alerts: [...document.querySelectorAll('[role=\"alert\"]')]
               .map((a) => a.textContent) });",
        ))
        .await;
    system.assert_untouched(&app, &report).await;
    drop(app.end().await);

    // The clipboard is reported only by whether it holds this test's markers.
    let ours = if clip.contains(&body) {
        "the card's body"
    } else if clip == before {
        "the marker put there before Cmd+C (nothing was copied)"
    } else {
        "neither marker"
    };
    assert_eq!(
        (&by_menu["action"], &by_menu["sent"]),
        (&serde_json::json!("copy:"), &serde_json::json!(true)),
        "the app's Cmd+C menu item did not send copy: {copied}"
    );
    assert!(
        clip.contains(&body),
        "Cmd+C left the clipboard holding {ours}; selection {selected}; Cmd+C report {copied}"
    );
    let titles = menu["titles"].as_array().cloned().unwrap_or_default();
    assert!(
        titles.contains(&serde_json::json!("Copy")) && menu["performed"] == "Copy",
        "a two-finger click on the selected body did not offer Copy: {menu}"
    );
    // The selection's menu, never the page's: Reload would drop unsaved state.
    assert!(
        !titles.contains(&serde_json::json!("Reload")),
        "the page menu opened on selected text: {menu}"
    );
    let ours_by_menu = if by_menu_clip.contains(&body) {
        "the card's body"
    } else if by_menu_clip == before {
        "the marker put there before the click (nothing was copied)"
    } else {
        "neither marker"
    };
    assert!(
        by_menu_clip.contains(&body),
        "Copy from the menu left the clipboard holding {ours_by_menu}; menu {menu}"
    );
    assert_eq!(selected["body"], serde_json::json!(body), "{selected}");
    assert_eq!(selected["title"], serde_json::json!(title), "{selected}");
    // A control's label stays a control: a drag across it moves, never selects.
    for control in ["summary", "close"] {
        assert_eq!(
            selected["user_select"][control],
            serde_json::json!("none"),
            "{selected}"
        );
    }
    assert_eq!(
        (&pasted_by["action"], &pasted_by["sent"]),
        (&serde_json::json!("paste:"), &serde_json::json!(true)),
        "the app's Cmd+V menu item did not send paste: {pasted_by}"
    );
    assert_eq!(alerts["alerts"], serde_json::json!([]), "{alerts}");
}

/// The private pasteboard's text once it holds `want`, or what it holds when
/// ten seconds have passed.
async fn clipboard_text_with(app: &RealApp, report: &std::path::Path, want: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = app.pasteboard(report).await.text.unwrap_or_default();
        if text.contains(want) || Instant::now() >= deadline {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
