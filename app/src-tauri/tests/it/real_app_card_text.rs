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

mod activation;

use crate::real_app;

use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph, WorkLimits};
use real_app::clipboard::SystemClipboardUntouched;
use real_app::{wdio_bin, RealApp};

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
  // Text endpoints exclude a block's structural newline, not any of its words.
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const first = walker.nextNode();
  if (!first) return '';
  let last = first;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) last = node;
  r.setStart(first, 0);
  r.setEnd(last, last.length);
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
    let system = SystemClipboardUntouched::note(&app, &report).await;
    // Read before this test sends any mouse event: an app already active here
    // was made active by its launch, not by a drag.
    let at_launch = app
        .native_input(&report, serde_json::json!({ "kind": "window_state" }))
        .await;
    println!("window state at launch: {at_launch}");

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

    // The body's Details fold must be open before its text can be selected.
    let opened = app
        .until_ok(
            "the card's body in its panel",
            Duration::from_secs(20),
            &page(
                &card,
                "const p = panel();
                 if (!p) { document.querySelector(sel).click(); done({ ok: false }); return; }
                 const details = p.querySelector('[data-testid=\"kanban-card-details\"]');
                 const press = details?.querySelector('[data-fold-press]');
                 const text = details?.querySelector('[data-fold-body]');
                 if (!press || !text) { done({ ok: false, error: 'no Details fold' }); return; }
                 if (press.getAttribute('aria-expanded') === 'false') {
                   press.click(); done({ ok: false }); return;
                 }
                 // Done sliding in: a screenshot mid-fade shows the board through it.
                 done({ ok: press.getAttribute('aria-expanded') === 'true'
                   && !text.hidden && text.getClientRects().length > 0
                   && p.getAnimations({ subtree: true })
                     .every((a) => a.playState === 'finished') });",
            ),
        )
        .await;
    println!("panel: {opened}");

    // A narrow sidebar can clip the title. Use the view's own Expand, not
    // a test-only width, so the native drag reaches every character.
    let title_at = app
        .until_ok(
            "the whole title in view for a native drag",
            Duration::from_secs(10),
            &page(
                &card,
                "const p = panel();
                 const toggle = p?.querySelector('[data-card-head-toggle]');
                 if (!toggle) { done({ ok: false, error: 'no title toggle' }); return; }
                 if (toggle.getAttribute('aria-expanded') === 'false') {
                   toggle.click(); done({ ok: false }); return;
                 }
                 const expand = p.querySelector('button[aria-label=\"Expand board\"]');
                 if (expand) { expand.click(); done({ ok: false }); return; }
                 if (p.getAnimations({ subtree: true }).some((a) => a.playState !== 'finished')) {
                   done({ ok: false }); return;
                 }
                 const walker = document.createTreeWalker(toggle, NodeFilter.SHOW_TEXT);
                 const first = walker.nextNode();
                 if (!first) { done({ ok: false, error: 'title has no text' }); return; }
                 let last = first;
                 for (let n = walker.nextNode(); n; n = walker.nextNode()) last = n;
                 // Ranges measure only; WebKit must create the selection from the mouse.
                 const start = document.createRange();
                 start.setStart(first, 0); start.setEnd(first, 1);
                 const end = document.createRange();
                 end.setStart(last, last.length - 1); end.setEnd(last, last.length);
                 const a = start.getBoundingClientRect(), b = end.getBoundingClientRect();
                 const box = toggle.getBoundingClientRect();
                 const controls = toggle.getAttribute('aria-controls');
                 getSelection().removeAllRanges();
                 done({ ok: a.width > 0 && b.width > 0 && a.left >= box.left
                     && b.right <= box.right && a.top >= 0 && b.bottom <= innerHeight,
                   start: { x: a.left, y: a.top + a.height / 2 },
                   end: { x: b.right, y: b.top + b.height / 2 },
                   dpr: devicePixelRatio, expanded: toggle.getAttribute('aria-expanded'),
                   name: toggle.getAttribute('aria-label') ?? toggle.textContent.trim(),
                   controls, controlled: controls !== null && controls.split(/\\s+/)
                     .every((id) => document.getElementById(id) !== null) });",
            ),
        )
        .await;
    let body_at = app
        .run_async(&page(
            &card,
            "const text = panel().querySelector('[data-testid=\"kanban-card-details\"] [data-fold-body]');
             text.scrollIntoView({ block: 'nearest' });
             const walker = document.createTreeWalker(text, NodeFilter.SHOW_TEXT);
             const node = walker.nextNode();
             const start = document.createRange(), end = document.createRange();
             start.setStart(node, 0); start.setEnd(node, 1);
             end.setStart(node, node.length - 1); end.setEnd(node, node.length);
             const a = start.getBoundingClientRect(), b = end.getBoundingClientRect();
             getSelection().removeAllRanges();
             const first = { x: a.left, y: a.top + a.height / 2 };
             const last = { x: b.right, y: b.top + b.height / 2 };
             done({ start: first, end: last, dpr: devicePixelRatio,
               hit: text.contains(document.elementFromPoint(first.x, first.y))
                 && text.contains(document.elementFromPoint(last.x, last.y)) });",
        ))
        .await;
    assert_eq!(body_at["hit"], serde_json::json!(true), "{body_at}");
    let expect_active = activation::activate_for_drag(
        std::env::var("GITHUB_ACTIONS").ok().as_deref(),
        std::env::var("RUNNER_ENVIRONMENT").ok().as_deref(),
    );
    if expect_active {
        // The hosted desktop can activate on mouse down. Give that click to
        // the far end of the text, away from the measured drag's first click.
        for phase in ["down", "up"] {
            app.native_input(
                &report,
                serde_json::json!({ "kind": "left_mouse", "phase": phase,
                    "x": body_at["end"]["x"], "y": body_at["end"]["y"],
                    "device_pixel_ratio": body_at["dpr"] }),
            )
            .await;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = app
                .native_input(&report, serde_json::json!({ "kind": "window_state" }))
                .await;
            if state["app_active"].as_bool() == Some(true) {
                break;
            }
            if Instant::now() >= deadline {
                real_app::bound_expired(&format!("card window inactive after click: {state}"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    for step in 0..=10 {
        let fraction = f64::from(step.min(9)) / 9.0;
        let x = body_at["start"]["x"].as_f64().unwrap()
            + (body_at["end"]["x"].as_f64().unwrap() - body_at["start"]["x"].as_f64().unwrap())
                * fraction;
        let y = body_at["start"]["y"].as_f64().unwrap()
            + (body_at["end"]["y"].as_f64().unwrap() - body_at["start"]["y"].as_f64().unwrap())
                * fraction;
        let phase = if step == 0 {
            "down"
        } else if step == 10 {
            "up"
        } else {
            "drag"
        };
        let sent = app
            .native_input(
                &report,
                serde_json::json!({
                    "kind": "left_mouse", "phase": phase, "x": x, "y": y,
                    "device_pixel_ratio": body_at["dpr"]
                }),
            )
            .await;
        assert_eq!(
            sent["app_active"], expect_active,
            "{phase}: {sent}; at launch: {at_launch}"
        );
    }
    let body_control = app
        .run_async(&page(
            &card,
            "done({ selected: getSelection().toString() });",
        ))
        .await;
    system.assert_untouched(&app, &report).await;
    assert_eq!(body_control["selected"], serde_json::json!(body),
        "native body drag positive control failed; title drag is not interpretable: {body_control}; {body_at}");

    let controls_at = app
        .run_async(&page(
            &card,
            "const fixture = document.createElement('div');
             fixture.id = 'native-selection-controls';
             fixture.style.cssText = 'all:initial;position:fixed;left:20px;top:80px;z-index:2147483647;background:white;color:black;padding:16px;display:flex;gap:32px';
             for (const tag of ['span', 'button']) {
               const el = document.createElement(tag);
               if (tag === 'button') el.type = 'button';
               el.textContent = 'Native selection fixture';
               el.style.cssText = 'all:initial;display:inline-block;font:16px monospace;color:black;user-select:text;-webkit-user-select:text;white-space:nowrap';
               fixture.append(el);
             }
             document.body.append(fixture);
             const points = (el) => {
               const node = el.firstChild;
               const start = document.createRange(), end = document.createRange();
               start.setStart(node, 0); start.setEnd(node, 1);
               end.setStart(node, node.length - 1); end.setEnd(node, node.length);
               const a = start.getBoundingClientRect(), b = end.getBoundingClientRect();
               const first = { x: a.left + 0.1, y: a.top + a.height / 2 };
               const last = { x: b.right - 0.1, y: b.top + b.height / 2 };
               return { start: first, end: last, dpr: devicePixelRatio,
                 hit: document.elementFromPoint(first.x, first.y) === el
                   && document.elementFromPoint(last.x, last.y) === el,
                 user_select: getComputedStyle(el).userSelect,
                 webkit_user_select: userSelect(el), expected: el.textContent };
             };
             done({ plain: points(fixture.children[0]), button: points(fixture.children[1]) });",
        ))
        .await;
    let mut control_results = serde_json::json!({});
    for kind in ["plain", "button"] {
        let at = &controls_at[kind];
        app.run_async(&page(
            &card,
            "getSelection().removeAllRanges(); done({ ok: true });",
        ))
        .await;
        if at["hit"] == serde_json::json!(true) {
            for step in 0..=10 {
                let fraction = f64::from(step.min(9)) / 9.0;
                let x = at["start"]["x"].as_f64().unwrap()
                    + (at["end"]["x"].as_f64().unwrap() - at["start"]["x"].as_f64().unwrap())
                        * fraction;
                let y = at["start"]["y"].as_f64().unwrap()
                    + (at["end"]["y"].as_f64().unwrap() - at["start"]["y"].as_f64().unwrap())
                        * fraction;
                let phase = if step == 0 {
                    "down"
                } else if step == 10 {
                    "up"
                } else {
                    "drag"
                };
                let sent = app
                    .native_input(
                        &report,
                        serde_json::json!({ "kind": "left_mouse", "phase": phase,
                            "x": x, "y": y, "device_pixel_ratio": at["dpr"] }),
                    )
                    .await;
                assert_eq!(sent["app_active"], expect_active, "{kind} {phase}: {sent}");
            }
        }
        let result = app
            .run_async(&page(
                &card,
                "done({ selected: getSelection().toString() });",
            ))
            .await;
        control_results[kind] = serde_json::json!({ "geometry": at,
            "selected": result["selected"],
            "exact": result["selected"] == at["expected"] });
    }
    app.run_async(&page(
        &card,
        "getSelection().removeAllRanges();
         document.getElementById('native-selection-controls').remove(); done({ ok: true });",
    ))
    .await;
    println!("native selection controls: {control_results}");
    system.assert_untouched(&app, &report).await;
    for kind in ["plain", "button"] {
        assert_eq!(
            controls_at[kind]["hit"],
            serde_json::json!(true),
            "{control_results}"
        );
    }
    assert_eq!(control_results["plain"]["exact"], serde_json::json!(true),
        "native plain-text positive control failed; button comparison is not interpretable: {control_results}");

    app.run_async(&page(
        &card,
        &format!(
            "const at = {title_at};
             getSelection().removeAllRanges();
             const toggle = panel().querySelector('[data-card-head-toggle]');
             const name = (el) => el instanceof Element
               ? {{ tag: el.tagName, id: el.id, testid: el.getAttribute('data-testid'),
                   slot: el.getAttribute('data-slot'), title: el === toggle,
                   user_select: userSelect(el) }} : {{ node: el?.nodeName ?? null }};
             const selection = () => {{
               const s = getSelection();
               return {{ text: s.toString(), collapsed: s.isCollapsed,
                 anchor: name(s.anchorNode), anchor_offset: s.anchorOffset,
                 focus: name(s.focusNode), focus_offset: s.focusOffset }};
             }};
             const hit = (p) => name(document.elementFromPoint(p.x, p.y));
             const trace = {{ before: selection(), events: [],
               start_hit: hit(at.start), end_hit: hit(at.end),
               url: location.href, dpr: devicePixelRatio,
               viewport: {{ width: innerWidth, height: innerHeight }},
               ancestors: [] }};
             for (let el = toggle; el; el = el.parentElement) trace.ancestors.push(name(el));
             const types = ['pointerdown', 'pointermove', 'pointerup',
               'mousedown', 'mousemove', 'mouseup', 'click', 'selectstart'];
             const record = (e) => {{
               const entry = {{ type: e.type, trusted: e.isTrusted, detail: e.detail,
                 x: e.clientX, y: e.clientY,
                 button: e.button, buttons: e.buttons, pointer_type: e.pointerType,
                 target: e.target?.nodeName,
                 default_prevented_capture: e.defaultPrevented }};
               trace.events.push(entry);
               // Observe cancellation even when an ancestor stops propagation.
               queueMicrotask(() => {{
                 entry.default_prevented_after = e.defaultPrevented;
                 entry.selected = getSelection().toString();
               }});
             }};
             for (const type of types) window.addEventListener(type, record, true);
             window.__cardTitleDragDiagnostics = {{ trace, selection,
               finish: () => {{
                 for (const type of types) window.removeEventListener(type, record, true);
                 trace.after = selection();
                 trace.start_hit_after = hit(at.start); trace.end_hit_after = hit(at.end);
                 return trace;
               }} }};
             done({{ ok: true }});"
        ),
    ))
    .await;
    let start_x = title_at["start"]["x"].as_f64().expect("start x");
    let start_y = title_at["start"]["y"].as_f64().expect("start y");
    let end_x = title_at["end"]["x"].as_f64().expect("end x");
    let end_y = title_at["end"]["y"].as_f64().expect("end y");
    // Match board-control's working native drag: eight moves, not one jump.
    // This changes only the test gesture; WebKit still creates the selection.
    let mut gesture = vec![("down", title_at["start"].clone())];
    for step in 1..=8 {
        let fraction = f64::from(step) / 8.0;
        gesture.push((
            "drag",
            serde_json::json!({ "x": start_x + (end_x - start_x) * fraction,
                "y": start_y + (end_y - start_y) * fraction }),
        ));
    }
    gesture.push(("up", title_at["end"].clone()));
    let mut native_title = Vec::new();
    for (phase, at) in gesture {
        let sent = app
            .native_input(
                &report,
                serde_json::json!({ "kind": "left_mouse", "phase": phase,
                    "x": at["x"], "y": at["y"], "device_pixel_ratio": title_at["dpr"] }),
            )
            .await;
        native_title.push(serde_json::json!({ "phase": phase, "at": at, "report": sent }));
    }
    let title_drag = app
        .run_async(&page(
            &card,
            "const toggle = panel().querySelector('[data-card-head-toggle]');
             const diagnostics = window.__cardTitleDragDiagnostics.finish();
             delete window.__cardTitleDragDiagnostics;
             done({ selected: getSelection().toString(), expanded: toggle.getAttribute('aria-expanded'),
               user_select: userSelect(toggle), diagnostics });",
        ))
        .await;
    let activation_held = native_title
        .iter()
        .all(|step| step["report"]["app_active"] == expect_active);
    if title_drag["selected"] != serde_json::json!(title)
        || title_drag["expanded"] != title_at["expanded"]
        || !activation_held
    {
        eprintln!("native title drag failure: {title_drag}; input path {native_title:?}; coordinates {title_at}");
    }
    assert!(
        activation_held,
        "expected app_active={expect_active} throughout the title gesture: {native_title:?}"
    );
    // Check selection first: the red must name the missing native selection,
    // not mistake the title's current CSS for a setup requirement.
    system.assert_untouched(&app, &report).await;
    assert_eq!(
        title_drag["selected"],
        serde_json::json!(title),
        "native title drag did not select the exact title: {title_drag}; coordinates {title_at}"
    );
    assert_eq!(
        title_drag["expanded"], title_at["expanded"],
        "selecting the title toggled its header: {title_drag}"
    );
    assert_eq!(
        title_at["expanded"],
        serde_json::json!("true"),
        "the title activations start from an open header: {title_at}"
    );
    assert_eq!(title_at["name"], serde_json::json!(title), "{title_at}");
    assert_eq!(
        title_at["controlled"],
        serde_json::json!(true),
        "{title_at}"
    );
    app.put_text(&report, &before).await;
    let title_copy = app
        .native_input(
            &report,
            serde_json::json!({ "kind": "menu_item", "chars": "c" }),
        )
        .await;
    let copied_title = clipboard_text_with(&app, &report, &title).await;
    system.assert_untouched(&app, &report).await;
    assert_eq!(
        (&title_copy["action"], &title_copy["sent"]),
        (&serde_json::json!("copy:"), &serde_json::json!(true)),
        "title Copy did not reach the responder: {title_copy}"
    );
    assert_eq!(
        copied_title, title,
        "native title Copy did not copy the exact title"
    );

    app.run_async(&page(
        &card,
        "const toggle = panel().querySelector('[data-card-head-toggle]');
         toggle.dataset.testClicks = '0';
         toggle.addEventListener('click', () => {
           toggle.dataset.testClicks = String(Number(toggle.dataset.testClicks) + 1);
         });
         done({ ok: true });",
    ))
    .await;
    // Each input is sent once. Poll only its observable result, never retry it.
    for (index, (activation, expanded)) in [
        ("click", false),
        ("click", true),
        ("Enter", false),
        ("Space", true),
    ]
    .into_iter()
    .enumerate()
    {
        if activation == "click" {
            let typing = app
                .until_ok(
                    "the reply field focused before an ordinary title click",
                    Duration::from_secs(10),
                    &page(
                        &card,
                        "const form = panel().querySelector('[data-testid=\"kanban-answer-form\"]');
                         const press = form?.querySelector('[data-testid=\"composer-fold\"]');
                         const box = form?.querySelector('textarea');
                         if (!press || !box) { done({ ok: false, error: 'no reply field' }); return; }
                         if (press.getAttribute('aria-expanded') === 'false') {
                           press.click(); done({ ok: false }); return;
                         }
                         if (!box.getClientRects().length || form.getAnimations({ subtree: true })
                           .some((a) => a.playState !== 'finished')) { done({ ok: false }); return; }
                         box.focus({ preventScroll: true });
                         done({ ok: document.activeElement === box });",
                    ),
                )
                .await;
            assert_eq!(typing["ok"], serde_json::json!(true), "{typing}");
            let at = app
                .run_async(&page(
                    &card,
                    "const r = panel().querySelector('[data-card-head-toggle]').getBoundingClientRect();
                     done({ x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: devicePixelRatio });",
                ))
                .await;
            for phase in ["down", "up"] {
                app.native_input(
                    &report,
                    serde_json::json!({ "kind": "left_mouse", "phase": phase,
                        "x": at["x"], "y": at["y"], "device_pixel_ratio": at["dpr"] }),
                )
                .await;
            }
            let focus = app
                .run_async(&page(
                    &card,
                    "const box = panel().querySelector('[data-testid=\"kanban-answer-form\"] textarea');
                     done({ focused: box !== null && document.activeElement === box });",
                ))
                .await;
            assert_eq!(
                focus["focused"],
                serde_json::json!(true),
                "ordinary title click took focus from typing: {focus}"
            );
        } else {
            if activation == "Enter" {
                // Start just before the title in the page's tab order; native
                // Tab, not a script focus, moves it on.
                let back = app
                    .run_async(&page(
                        &card,
                        "const back = panel().querySelector('[data-testid=\"kanban-card-back\"]');
                         back.focus();
                         done({ focused: document.activeElement === back });",
                    ))
                    .await;
                assert_eq!(back["focused"], serde_json::json!(true), "{back}");
                app.native_input(
                    &report,
                    serde_json::json!({ "kind": "key", "chars": "\t", "key_code": 48, "window": "main" }),
                )
                .await;
            }
            let focus = app
                .run_async(&page(
                    &card,
                    "const toggle = panel().querySelector('[data-card-head-toggle]');
                     const s = getComputedStyle(toggle);
                     done({ focused: document.activeElement === toggle,
                       visible: toggle.matches(':focus-visible'), style: s.outlineStyle,
                       width: parseFloat(s.outlineWidth), color: s.outlineColor,
                       document_focused: document.hasFocus() });",
                ))
                .await;
            assert_eq!(focus["focused"], serde_json::json!(true), "{focus}");
            // Outside hosted CI the window stays in the background to protect
            // the person's keyboard. There WebKit matches no :focus-visible
            // (document.hasFocus() is false, as in real_app_exit_failure_visual).
            // The ring is judged in a focused browser instead: board-fold-keys.spec.ts,
            // "Tab to the card's title draws its ring, and Enter toggles the
            // header". A focused window is
            // still held to it here.
            if focus["document_focused"] == serde_json::json!(true) {
                assert_eq!(focus["visible"], serde_json::json!(true), "{focus}");
                assert_eq!(focus["style"], serde_json::json!("solid"), "{focus}");
                assert!(focus["width"].as_f64().is_some_and(|w| w >= 2.0), "{focus}");
                assert_ne!(
                    focus["color"],
                    serde_json::json!("rgba(0, 0, 0, 0)"),
                    "{focus}"
                );
            } else {
                println!("title focus ring not judged in a background window: {focus}");
            }
            let (chars, key_code) = if activation == "Enter" {
                ("\r", 36)
            } else {
                (" ", 49)
            };
            app.native_input(
                &report,
                serde_json::json!({ "kind": "key", "chars": chars, "key_code": key_code, "window": "main" }),
            )
            .await;
        }
        let toggled = app
            .until_ok(
                "the title activation changes its header once",
                Duration::from_secs(10),
                &page(
                    &card,
                    &format!(
                        "const toggle = panel().querySelector('[data-card-head-toggle]');
                         const controls = toggle.getAttribute('aria-controls');
                         const extra = controls.split(/\\s+/).map((id) => document.getElementById(id));
                         done({{ ok: toggle.getAttribute('aria-expanded') === '{expanded}'
                             && extra.every((el) => el !== null && el.hidden === {hidden})
                             && panel().getAnimations({{ subtree: true }})
                               .every((a) => a.playState === 'finished'),
                           clicks: Number(toggle.dataset.testClicks),
                           name: toggle.getAttribute('aria-label') ?? toggle.textContent.trim(), controls }});",
                        hidden = !expanded,
                    ),
                ),
            )
            .await;
        assert_eq!(
            toggled["clicks"],
            serde_json::json!(index + 1),
            "{activation}: {toggled}"
        );
        assert_eq!(toggled["name"], title_at["name"], "{activation}: {toggled}");
        assert_eq!(
            toggled["controls"], title_at["controls"],
            "{activation}: {toggled}"
        );
    }

    for expanded in [false, true] {
        let details = app
            .until_ok(
                "Details toggled to the requested visible state",
                Duration::from_secs(10),
                &page(
                    &card,
                    &format!(
                        "const details = panel().querySelector('[data-testid=\"kanban-card-details\"]');
                         const press = details.querySelector('[data-fold-press]');
                         const text = details.querySelector('[data-fold-body]');
                         if (press.getAttribute('aria-expanded') !== '{expanded}') {{
                           press.click(); done({{ ok: false }}); return;
                         }}
                         done({{ ok: text.hidden === {collapsed}
                           && (text.getClientRects().length > 0) === {expanded}
                           && panel().getAnimations({{ subtree: true }})
                             .every((a) => a.playState === 'finished') }});",
                        collapsed = !expanded,
                    ),
                ),
            )
            .await;
        assert_eq!(details["ok"], serde_json::json!(true), "{details}");
    }

    let selected = app
        .run_async(&page(
            &card,
            "const p = panel();
             const details = p.querySelector('[data-testid=\"kanban-card-details\"]');
             const title = p.querySelector('[data-slot=\"card-title\"]');
             const summary = details.querySelector('[data-fold-press]');
             const text = details.querySelector('[data-fold-body]');
             const out = {
               ok: true,
               title: select(title),
               body: select(text),
               user_select: { title: userSelect(title), body: userSelect(text),
                              summary: userSelect(summary),
                              close: userSelect(p.querySelector('[data-testid=\"kanban-card-back\"]')) },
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
        .until_ok(
            "the visible reply box open and focused for native Paste",
            Duration::from_secs(10),
            &page(
                &card,
                "const form = panel()?.querySelector('[data-testid=\"kanban-answer-form\"]');
                 const press = form?.querySelector('[data-testid=\"composer-fold\"]');
                 const box = form?.querySelector('textarea');
                 if (!press || !box || !press.getClientRects().length) {
                   done({ ok: false, error: 'the card has no visible reply toggle' }); return;
                 }
                 if (press.getAttribute('aria-expanded') === 'false') {
                   press.click(); done({ ok: false }); return;
                 }
                 const body = form.querySelector('[data-composer-body]');
                 if (press.getAttribute('aria-expanded') !== 'true' || body.hidden
                   || !box.getClientRects().length || getComputedStyle(box).visibility !== 'visible'
                   || form.getAnimations({ subtree: true })
                     .some((a) => a.playState !== 'finished')) {
                   done({ ok: false }); return;
                 }
                 box.scrollIntoView({ block: 'nearest' });
                 box.focus();
                 box.setSelectionRange(box.value.length, box.value.length);
                 done({ ok: document.activeElement === box, before: box.value });",
            ),
        )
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
