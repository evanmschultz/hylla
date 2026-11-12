//! Native rendering under a page-local layout IPC fault. This does not prove
//! that SQLite fails, nor that a socket update survives a process restart.
//! Screenshots and axe results need a human read before acceptance.
//! The inactive-window control reached the bell by trusted Tab but measured
//! documentFocused=false, focusVisible=false and shadow=none. This tier proves
//! named Tab reachability and activation, not a visible ring. It never activates
//! the window; a11y-exit-focus.spec.ts checks rings in a focused headless browser.

#![cfg(target_os = "macos")]

mod real_app;

use real_app::RealApp;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(30);
const FAULT: &str = "Isolated layout IPC failure: settings write refused";

async fn launch(name: &str) -> (RealApp, tempfile::TempDir, PathBuf) {
    let shots =
        PathBuf::from(std::env::var_os(real_app::SHOT_DIR_ENV).expect(
            "NOT RUN: set HYLLA_REALAPP_SHOT_DIR to an existing durable screenshot directory",
        ));
    assert!(shots.is_dir(), "screenshot directory must already exist");
    let data = tempfile::Builder::new()
        .prefix("exit-visual")
        .tempdir()
        .expect("isolated data");
    println!("{name}: launching isolated app");
    let app = RealApp::launch(&real_app::wdio_bin(name), data.path()).await;
    println!("{name}: waiting for quit listener and sidebar");
    app.until_ok(
        "the real page's quit listener and sidebar",
        WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: document.documentElement.dataset.quitGuard === 'armed'
           && !!document.querySelector('[aria-label=\"Workspace panels\"]') });",
    )
    .await;
    let installed = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
         const internals = window.__TAURI_INTERNALS__;
         const original = window.fetch.bind(window);
         const url = (cmd) => internals.convertFileSrc(cmd, 'ipc');
         window.__exitFault = { writes: 0, quits: 0, shown: 0, declined: 0, reject: null };
         const intercept = (input, options) => {
           const fault = window.__exitFault;
           if (input === url('hylla_ui_layout_set')) {
             fault.writes++;
             return new Promise((resolve) => {
               fault.reject = (error) => resolve(new Response(JSON.stringify(error), {
                 headers: { 'Content-Type': 'application/json', 'Tauri-Response': 'error' }
               }));
             });
           }
           if (input === url('app_quit')) fault.quits++;
           if (input === url('app_update_answer')) {
             const args = JSON.parse(options.body);
             if (args.answer === 'shown') fault.shown++;
             if (args.answer === 'declined') fault.declined++;
           }
           return original(input, options);
         };
         window.fetch = intercept;
         const descriptor = Object.getOwnPropertyDescriptor(internals, 'invoke');
         done({ ok: window.fetch === intercept, invokeWritable: descriptor?.writable,
           invokeConfigurable: descriptor?.configurable });",
            serde_json::json!([]),
        )
        .await;
    println!("{name}: fault boundary installed {installed}");
    assert_eq!(installed["ok"], true, "{installed}");
    // Tauri's invoke is read-only. A rejected fetch triggers its native fallback;
    // an IPC error response instead exercises its real callback and rejection path.
    let control = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
             const f = window.__exitFault;
             const wanted = arguments[0];
             window.__TAURI_INTERNALS__.invoke('hylla_ui_layout_set', {})
               .then(() => done({ ok: false, error: 'fault control resolved' }),
                 (e) => done({ ok: e === wanted, error: String(e), writes: f.writes }));
             if (!f.reject) { done({ ok: false, error: 'IPC did not reach fetch interception' }); return; }
             const reject = f.reject; f.reject = null;
             reject(wanted);",
            serde_json::json!([FAULT]),
        )
        .await;
    println!("{name}: real invoke fault control {control}");
    assert_eq!(control["ok"], true, "{control}");
    (app, data, shots)
}

async fn emit(app: &RealApp, event: &str, payload: &str) {
    println!("exit visual: emitting {event}");
    let sent = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
           { event: arguments[0], payload: arguments[1] })
           .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
            serde_json::json!([event, payload]),
        )
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
}

async fn key(app: &RealApp, report: &Path, chars: &str, code: u16) {
    println!("exit visual: native key {code}");
    app.native_input(
        report,
        serde_json::json!({ "kind": "key", "chars": chars, "key_code": code, "window": "main" }),
    )
    .await;
}

async fn focus_diagnostics(app: &RealApp) -> serde_json::Value {
    app.run_async(
        "const done = arguments[arguments.length - 1];
         const el = document.activeElement;
         const s = getComputedStyle(el);
         const focusVisible = el.matches(':focus-visible');
         const focusRing = el.hasAttribute('data-focus-ring');
         done({ ok: focusVisible &&
           ((s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) > 0)
             || s.boxShadow !== 'none'), focusVisible, focusRing,
           documentFocused: document.hasFocus(), visibility: document.visibilityState,
           element: el.outerHTML, outline: s.outline,
           outlineStyle: s.outlineStyle, outlineWidth: s.outlineWidth,
           outlineColor: s.outlineColor, shadow: s.boxShadow,
           ring: s.getPropertyValue('--ring'),
           ringColor: s.getPropertyValue('--tw-ring-color'),
           ringShadow: s.getPropertyValue('--tw-ring-shadow'),
           shadowVariable: s.getPropertyValue('--tw-shadow') });",
    )
    .await
}

// The bell's rendered keyboard ring is asserted in
// app/tests/e2e/board-way-back.spec.ts, “by keyboard, ‹ on a card a bell row
// opened puts focus on the bell with its ring shown”. NotificationBell uses
// the shipped Button default, not a test element or an injected stylesheet.
async fn keyboard_focus_control(app: &RealApp, report: &Path, shots: &Path) -> serde_json::Value {
    let count = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             done(document.querySelectorAll('button,input,a,[tabindex]').length);",
        )
        .await
        .as_u64()
        .expect("control focus candidate count");
    let mut result = serde_json::json!({
        "ok": false, "reachable": false,
        "reason": "native Tab did not reach the established notification bell control"
    });
    for _ in 0..=count {
        key(app, report, "\t", 48).await;
        let reached = app
            .run_async(
                "const done = arguments[arguments.length - 1];
                 done(document.activeElement?.matches(
                   'button[aria-label^=\"Agent notifications\"]') === true);",
            )
            .await;
        if reached == true {
            result = focus_diagnostics(app).await;
            result["reachable"] = serde_json::json!(true);
            break;
        }
    }
    println!("exit visual: native Tab positive control {result}");
    std::fs::write(
        shots.join("keyboard-focus-control.json"),
        serde_json::to_vec_pretty(&result).expect("focus control JSON"),
    )
    .expect("focus control evidence");
    app.screenshot(&shots.join("keyboard-focus-control.png"))
        .await;
    assert_eq!(result["reachable"], true, "native Tab control: {result}");
    result
}

// Tab and Enter go through AppKit, not an untrusted dispatchEvent or click.
async fn keyboard_focus_button(
    app: &RealApp,
    report: &Path,
    scope: &str,
    name: &str,
    control: &serde_json::Value,
) {
    let count = app
        .run_async(
            "const done = arguments[arguments.length - 1];
         done(document.querySelectorAll('button,input,a,[tabindex]').length);",
        )
        .await
        .as_u64()
        .expect("focus candidate count");
    for _ in 0..=count {
        key(app, report, "\t", 48).await;
        let focused = app
            .run_async_with(
                "const done = arguments[arguments.length - 1];
             const el = document.activeElement;
             const name = el?.hasAttribute('aria-labelledby')
               ? el.getAttribute('aria-labelledby').split(/\\s+/).map(
                   (id) => document.getElementById(id)?.textContent ?? '').join(' ').trim()
               : (el?.getAttribute('aria-label') ?? el?.textContent ?? '').trim();
             done({ ok: !!el && el.matches('button:not(:disabled)')
               && el.closest(arguments[0]) !== null && name === arguments[1],
               name, element: el?.outerHTML });",
                serde_json::json!([scope, name]),
            )
            .await;
        if focused["ok"] == true {
            let visible_focus = focus_diagnostics(app).await;
            println!("exit visual: keyboard focus on {name:?} in {scope}: {visible_focus}");
            assert_eq!(
                control["reachable"], true,
                "native Tab did not reach its bell control: {control}"
            );
            return;
        }
    }
    assert_eq!(
        control["reachable"], true,
        "native Tab control was not reachable: {control}; target: {name:?} in {scope}"
    );
    panic!("{name:?} was not keyboard reachable in {scope}; positive control: {control}");
}

async fn keyboard_button(
    app: &RealApp,
    report: &Path,
    scope: &str,
    name: &str,
    control: &serde_json::Value,
) {
    keyboard_focus_button(app, report, scope, name, control).await;
    println!("exit visual: activating {name:?} in {scope}");
    key(app, report, "\r", 36).await;
}

async fn pending(app: &RealApp) {
    println!("exit visual: waiting for deferred layout IPC");
    let state = app
        .until_ok(
            "the real flush to reach the deferred external IPC boundary",
            WAIT,
            "const done = arguments[arguments.length - 1];
         const f = window.__exitFault;
         done({ ok: !!f.reject && f.quits === 0 && f.shown === 0,
           writes: f.writes, quits: f.quits, shown: f.shown, declined: f.declined });",
        )
        .await;
    println!("exit visual: deferred layout IPC {state}");
}

async fn reject(app: &RealApp) {
    println!("exit visual: rejecting deferred layout IPC");
    let rejected = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
         const f = window.__exitFault;
         if (!f.reject) { done({ ok: false }); return; }
         const reject = f.reject; f.reject = null;
         reject(arguments[0]); done({ ok: true });",
            serde_json::json!([FAULT]),
        )
        .await;
    assert_eq!(rejected["ok"], true, "{rejected}");
}

// Uses the same installed axe source and WCAG tags as update-waits.test.ts.
// API evidence: https://github.com/dequelabs/axe-core/blob/v4.13.0/doc/API.md
async fn capture(app: &RealApp, shots: &Path, name: &str, selector: &str) {
    app.until_ok(
        "finite page animations at rest before visual evidence",
        WAIT,
        "const done = arguments[arguments.length - 1];
         requestAnimationFrame(() => requestAnimationFrame(() => {
           const running = document.getAnimations().filter((a) =>
             (a.playState === 'running' || a.pending) &&
             Number.isFinite(a.effect?.getComputedTiming().endTime ?? Infinity));
           done({ ok: running.length === 0, running: running.map((a) =>
             ({ state: a.playState, timing: a.effect?.getComputedTiming() })) });
         }));",
    )
    .await;
    let source = std::fs::read_to_string(
        real_app::manifest_dir().join("../node_modules/axe-core/axe.min.js"),
    )
    .expect("installed axe-core 4.13.0; no downloaded or substituted scanner");
    let injected = app
        .run(&format!(
            "{source}; return window.axe?.version === '4.13.0';"
        ))
        .await;
    assert_eq!(injected, true, "{injected}");
    let hit_areas = app.run_async_with(
        "const done = arguments[arguments.length - 1];
         const root = document.querySelector('[data-testid=\"quit-ask\"]')
           ?? document.querySelector(arguments[0]);
         if (!root) { done({ ok: false, error: 'missing recovery surface' }); return; }
         const label = (el) => el.hasAttribute('aria-labelledby')
           ? el.getAttribute('aria-labelledby').split(/\\s+/).map(
               (id) => document.getElementById(id)?.textContent ?? '').join(' ').trim()
           : (el.getAttribute('aria-label') ?? el.textContent ?? '').trim();
         const allButtons = [...root.querySelectorAll('button')];
         // Radix's zero-sized focus guards are not recovery actions. A hidden
         // or unnamed real action still fails the exact expected action set.
         const buttons = allButtons.filter((el) => {
           const r = el.getBoundingClientRect();
           const s = getComputedStyle(el);
           return label(el) && r.width > 0 && r.height > 0
             && s.visibility === 'visible' && s.display !== 'none';
         });
         // Told what it did not save, the question's Quit quits anyway.
         const expected = root.matches('[data-testid=quit-ask]')
           ? ['Cancel', root.querySelector('[data-testid=quit-not-saved]') ? 'Quit anyway' : 'Quit']
           : root.matches('[data-testid=update-waiting]') ? ['Retry', 'Not now'] : ['Not now'];
         const names = buttons.map(label);
         const areas = buttons.map((el) => {
           const r = el.getBoundingClientRect();
           const owns = (x, y) => { const hit = document.elementFromPoint(x, y);
             return hit === el || el.contains(hit); };
           let clear = r.width >= 24 && r.height >= 24 && r.left >= 0 && r.top >= 0
             && r.right <= innerWidth && r.bottom <= innerHeight && !el.disabled;
           const center = owns(r.left + r.width / 2, r.top + r.height / 2);
           // Inset the rounded border; test every CSS pixel of the usable rectangle.
           for (let y = r.top + 4; clear && y < r.bottom - 4; y++)
             for (let x = r.left + 4; clear && x < r.right - 4; x++) clear = owns(x, y);
           return { name: label(el), center, clear,
             rect: { x: r.x, y: r.y, width: r.width, height: r.height } };
         });
         const duplicateToasts = [...document.querySelectorAll('[data-sonner-toast]')]
           .filter((el) => /Layout not saved|Hylla did not update/.test(el.textContent))
           .map((el) => el.textContent);
         done({ ok: JSON.stringify(names) === JSON.stringify(expected)
           && areas.every((a) => a.center && a.clear)
           && duplicateToasts.length === 0, names, expected, areas, duplicateToasts,
           excluded: allButtons.filter((el) => !buttons.includes(el)).map((el) => el.outerHTML) });",
        serde_json::json!([selector]),
    ).await;
    std::fs::write(
        shots.join(format!("{name}-hit-areas.json")),
        serde_json::to_vec_pretty(&hit_areas).expect("hit area JSON"),
    )
    .expect("hit area evidence");
    app.screenshot(&shots.join(format!("{name}.png"))).await;
    assert_eq!(
        hit_areas["ok"], true,
        "obscured or unreachable action: {hit_areas}"
    );
    let result = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
         const context = document.querySelector(arguments[0]);
         if (!context) { done({ ok: false, error: 'missing axe context' }); return; }
         window.axe.run(context, { runOnly: { type: 'tag',
           values: ['wcag2a','wcag2aa','wcag21a','wcag21aa','wcag22aa'] } })
           .then((r) => {
             // Only the known alert overlap uncertainty has a second instrument.
             // Keep the original incomplete result beside the measured verdict.
             const color = window.axe.commons.color;
             const measurements = r.incomplete.filter((rule) => rule.id === 'color-contrast')
               .flatMap((rule) => rule.nodes.map((node) => {
                 const checks = [...node.any, ...node.all, ...node.none];
                 const el = node.target.length === 1 && typeof node.target[0] === 'string'
                   ? document.querySelector(node.target[0]) : null;
                 // An alert's own text, or a line of a list inside one.
                 if (!el?.closest('[role=alert]') || !el.closest(
                   '[data-testid=quit-ask],[data-testid=update-waiting]')
                   || !checks.some((c) => c.data?.messageKey === 'elmPartiallyObscuring'))
                   return { ok: false, target: node.target, reason: 'unreviewed contrast uncertainty' };
                 const styles = [];
                 let background = new color.Color(0, 0, 0, 0);
                 let simple = true;
                 for (let a = el; a; a = a.parentElement) {
                   const s = getComputedStyle(a);
                   styles.push({ tag: a.tagName, background: s.backgroundColor,
                     opacity: s.opacity, filter: s.filter, blend: s.mixBlendMode });
                   simple &&= Number(s.opacity) === 1 && s.filter === 'none'
                     && s.backdropFilter === 'none' && s.mixBlendMode === 'normal'
                     && s.backgroundImage === 'none';
                   if (background.alpha < 1) background = color.flattenColors(
                     background, new color.Color().parseString(s.backgroundColor));
                 }
                 const s = getComputedStyle(el);
                 simple &&= s.textShadow === 'none'
                   && parseFloat(s.getPropertyValue('-webkit-text-stroke-width') || '0') === 0;
                 const foreground = color.flattenColors(new color.Color().parseString(
                   s.getPropertyValue('-webkit-text-fill-color') || s.color), background);
                 const ratio = color.getContrast(background, foreground);
                 // A same-colour control must fail the very same ratio oracle.
                 const control = color.getContrast(background, background);
                 const rects = [];
                 let clear = true;
                 const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
                 for (let text = walker.nextNode(); text; text = walker.nextNode()) {
                   // A child's text counts only when it is drawn as the line is.
                   const own = text.parentElement;
                   if (own !== el && getComputedStyle(own).color !== s.color) { simple = false; continue; }
                   for (let i = 0; i < text.length; i++) {
                     if (!text.textContent[i].trim()) continue;
                     const range = document.createRange();
                     range.setStart(text, i); range.setEnd(text, i + 1);
                     for (const rect of range.getClientRects()) {
                       rects.push({ x: rect.x, y: rect.y, width: rect.width, height: rect.height });
                       clear &&= rect.width > 0 && rect.height > 0 && rect.left >= 0
                         && rect.top >= 0 && rect.right <= innerWidth && rect.bottom <= innerHeight;
                       // Sample each CSS pixel of every glyph range, not the
                       // paragraph box whose empty area caused axe uncertainty.
                       for (let y = rect.top + 0.5; clear && y < rect.bottom; y++)
                         for (let x = rect.left + 0.5; clear && x < rect.right; x++)
                           clear &&= el.contains(document.elementFromPoint(x, y));
                     }
                   }
                 }
                 return { ok: simple && background.alpha === 1 && rects.length > 0
                   && clear && Number.isFinite(ratio) && ratio >= 4.5 && control === 1,
                   target: node.target, text: el.textContent, styles, simple, clear, rects,
                   computedForeground: s.color, foreground, background, ratio, required: 4.5, control };
               }));
             done({ ok: true, violations: r.violations, incomplete: r.incomplete,
               passes: r.passes.length, contrastMeasurements: measurements });
           })
           .catch((e) => done({ ok: false, error: String(e) }));",
            serde_json::json!([selector]),
        )
        .await;
    std::fs::write(
        shots.join(format!("{name}-axe.json")),
        serde_json::to_vec_pretty(&result).expect("axe JSON"),
    )
    .expect("axe evidence");
    println!("{name}: axe {result}");
    assert_eq!(result["ok"], true, "axe did not run: {result}");
    assert!(
        result["passes"].as_u64().is_some_and(|n| n > 0),
        "axe tested nothing: {result}"
    );
    assert_eq!(result["violations"], serde_json::json!([]), "{result}");
    let measurements = result["contrastMeasurements"]
        .as_array()
        .expect("contrast measurements");
    assert!(
        measurements
            .iter()
            .all(|measurement| measurement["ok"] == true),
        "contrast still needs review; overlap is not a pass: {result}"
    );
    // aria-hidden-focus stays in the evidence. The native Tab cycle below
    // checks containment without pretending this inactive window draws rings.
}

async fn quit_focus_stays_inside(app: &RealApp, report: &Path) {
    let count = app
        .run_async(
            "const done = arguments[arguments.length - 1];
         done(document.querySelectorAll('[data-testid=\"quit-ask\"] button').length);",
        )
        .await
        .as_u64()
        .expect("quit action count");
    assert!(count >= 2, "quit dialog has no complete action set");
    for _ in 0..(count * 2 + 2) {
        key(app, report, "\t", 48).await;
        let focused = app
            .run_async(
                "const done = arguments[arguments.length - 1];
             const el = document.activeElement;
             done({ ok: !!el?.closest('[data-testid=\"quit-ask\"]')
               && !el.closest('[aria-hidden=\"true\"]'), text: el?.outerHTML });",
            )
            .await;
        assert_eq!(
            focused["ok"], true,
            "focus escaped into the hidden shell: {focused}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "native visual diagnostic: needs wdio binary and existing HYLLA_REALAPP_SHOT_DIR"]
async fn real_app_quit_layout_ipc_failure_is_said_and_quit_anyway_ends_the_app() {
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_quit_layout_ipc_failure_is_said_and_quit_anyway_ends_the_app",
    );
    let (app, data, shots) = launch("quit_layout_ipc_failure_visual").await;
    let report = data.path().join("key.json");
    let control = keyboard_focus_control(&app, &report, &shots).await;
    println!("exit visual: requesting native menu quit");
    app.native_input(&report, serde_json::json!({ "kind": "quit_menu_item" }))
        .await;
    app.until_ok(
        "Quit question",
        WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: !!document.querySelector('[data-testid=\"quit-ask\"]') });",
    )
    .await;
    keyboard_button(
        &app,
        &report,
        "[data-testid=\"quit-ask\"]",
        "Quit",
        &control,
    )
    .await;
    pending(&app).await;
    reject(&app).await;
    app.until_ok(
        "visible quit error while the question remains",
        WAIT,
        "const done = arguments[arguments.length - 1];
         const error = document.querySelector('[data-testid=\"quit-ask\"] [role=\"alert\"][data-tone=\"error\"]');
         done({ ok: !!error && error.getBoundingClientRect().height > 0
           && error.textContent.includes('Hylla did not quit')
           && error.textContent.includes('Isolated layout IPC failure')
           && !!document.querySelector('[data-testid=\"quit-ask\"]')
           && window.__exitFault.quits === 0 });",
    )
    .await;
    capture(&app, &shots, "quit-layout-ipc-failed", "body").await;
    quit_focus_stays_inside(&app, &report).await;
    // Cancel keeps the app; nothing quit.
    keyboard_button(
        &app,
        &report,
        "[data-testid=\"quit-ask\"]",
        "Cancel",
        &control,
    )
    .await;
    app.until_ok(
        "Cancel clears the question and quits nothing",
        WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: !document.querySelector('[data-testid=\"quit-ask\"]')
           && window.__exitFault.quits === 0 });",
    )
    .await;
    // Asked again, a layout write that never answers holds the quit only
    // for its bound, then is said, and Quit anyway ends the app.
    app.native_input(&report, serde_json::json!({ "kind": "quit_menu_item" }))
        .await;
    app.until_ok(
        "Quit question, asked again",
        WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: !!document.querySelector('[data-testid=\"quit-ask\"]')
           && !document.querySelector('[data-testid=\"quit-not-saved\"]') });",
    )
    .await;
    keyboard_button(
        &app,
        &report,
        "[data-testid=\"quit-ask\"]",
        "Quit",
        &control,
    )
    .await;
    pending(&app).await;
    app.until_ok(
        "the unanswered layout write said once the bound passes",
        WAIT,
        "const done = arguments[arguments.length - 1];
         const error = document.querySelector('[data-testid=\"quit-not-saved\"]');
         done({ ok: !!error && error.getAttribute('role') === 'alert'
           && error.textContent.includes('The window layout. No answer within 5 s.')
           && window.__exitFault.quits === 0 });",
    )
    .await;
    capture(&app, &shots, "quit-layout-ipc-unanswered", "body").await;
    keyboard_focus_button(
        &app,
        &report,
        "[data-testid=\"quit-ask\"]",
        "Quit anyway",
        &control,
    )
    .await;
    // Return ends this WebView, so its invoke callback may never arrive.
    // The owned app's exit below, not that callback, proves activation.
    let sent = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
               { event: 'wdio-native-input', payload: { input: arguments[0], report: arguments[1] } })
               .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
            serde_json::json!([
                { "kind": "key", "chars": "\r", "key_code": 36, "window": "main" },
                report.display().to_string()
            ]),
        )
        .await;
    if let Ok(answer) = &sent {
        assert_eq!(answer["ok"], true, "native Return: {answer}");
    }
    println!("exit visual: final native Return acknowledgement: {sent:?}");
    let mut app = app.end().await;
    let deadline = std::time::Instant::now() + WAIT;
    while app.alive() {
        assert!(
            std::time::Instant::now() < deadline,
            "Quit anyway did not end the app within {WAIT:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "native visual diagnostic: needs wdio binary and existing HYLLA_REALAPP_SHOT_DIR"]
async fn real_app_update_layout_ipc_pending_and_failure_allow_keyboard_not_now() {
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_update_layout_ipc_pending_and_failure_allow_keyboard_not_now",
    );
    let (app, data, shots) = launch("update_layout_ipc_failure_visual").await;
    let report = data.path().join("key.json");
    let control = keyboard_focus_control(&app, &report, &shots).await;
    emit(&app, "hylla:updating", "isolated visual diagnostic").await;
    pending(&app).await;
    capture(
        &app,
        &shots,
        "update-layout-ipc-pending",
        "[data-testid=\"updating-notice\"]",
    )
    .await;
    keyboard_button(
        &app,
        &report,
        "[data-testid=\"updating-notice\"]",
        "Not now",
        &control,
    )
    .await;
    reject(&app).await;
    app.until_ok(
        "pending update cancelled",
        WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: !document.querySelector('[data-testid=\"updating-notice\"]')
           && window.__exitFault.declined === 1 && window.__exitFault.shown === 0 });",
    )
    .await;
    emit(&app, "hylla:updating", "isolated visual diagnostic").await;
    pending(&app).await;
    reject(&app).await;
    app.until_ok(
        "update failure alert",
        WAIT,
        "const done = arguments[arguments.length - 1];
         const alert = document.querySelector('[data-testid=\"update-waiting\"] [role=\"alert\"]');
         done({ ok: !!alert && alert.getBoundingClientRect().height > 0
           && alert.textContent.includes('Isolated layout IPC failure') });",
    )
    .await;
    capture(
        &app,
        &shots,
        "update-layout-ipc-failed",
        "[data-testid=\"update-waiting\"]",
    )
    .await;
    keyboard_button(
        &app,
        &report,
        "[data-testid=\"update-waiting\"]",
        "Retry",
        &control,
    )
    .await;
    pending(&app).await;
    reject(&app).await;
    app.until_ok("retry fails visibly too", WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: !!document.querySelector('[data-testid=\"update-waiting\"] [role=\"alert\"]') });").await;
    keyboard_button(
        &app,
        &report,
        "[data-testid=\"update-waiting\"]",
        "Not now",
        &control,
    )
    .await;
    app.until_ok(
        "failed update cancelled",
        WAIT,
        "const done = arguments[arguments.length - 1];
         done({ ok: !document.querySelector('[data-testid=\"update-waiting\"]')
           && window.__exitFault.declined === 2 && window.__exitFault.shown === 0 });",
    )
    .await;
    drop(app.end().await);
}
