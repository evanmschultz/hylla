//! Drops files on an open board card the careless ways a person does, in the
//! REAL desktop app: many at once, a folder, a very large file, the same file
//! over and over, a drop while a comment is sending, and a drag whose card is
//! closed under it. Then the app is stopped and started again on the same data
//! and the card is read back.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Each step prints what the app showed, for the check's report.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::Path;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};
use real_app::{wdio_bin, RealApp};

const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn seed_card(data: &Path) -> String {
    let path = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db");
    work.create_card(
        NewCard {
            key: "realapp-card-drop-entropy".into(),
            author: Author::new("orchestrator").expect("author"),
            title: "Entropy on a card".into(),
            column: "backlog".into(),
            body: "Drop things here.".into(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("seed the card")
    .id
    .to_string()
}

fn page(card: &str, body: &str) -> String {
    let card = serde_json::to_string(card).expect("json");
    format!(
        "const done = arguments[arguments.length - 1];
const card = {card};
const detail = () => document.querySelector('[data-testid=\"kanban-card-detail\"]');
const form = () => detail()?.querySelector('[data-testid=\"kanban-comment-form\"]');
const waitingNames = () => [...(detail()?.querySelector('[data-testid=\"kanban-comment-files\"]')?.querySelectorAll('li') ?? [])]
  .map((li) => li.querySelector('.truncate')?.textContent ?? '');
const alerts = () => [...document.querySelectorAll('[role=\"alert\"],[data-tone=\"error\"]')].map((a) => a.textContent).filter(Boolean);
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

/// What the open card shows now: files waiting, alerts, the drop sign, the
/// thread's text, and whether Send is held while sending.
async fn state(app: &RealApp, card: &str) -> serde_json::Value {
    app.run_async(&page(
        card,
        "done({ ok: true, open: detail()?.dataset.cardId === card, waiting: waitingNames(),
                alerts: alerts(),
                overlays: document.querySelectorAll('[data-drop-overlay]').length,
                thread: detail()?.querySelector('[data-testid=\"kanban-thread\"]')?.textContent ?? null,
                sendDisabled: form()?.querySelector('button[type=\"submit\"]')?.disabled ?? null });",
    ))
    .await
}

async fn open_card(app: &RealApp, card: &str) {
    app.until_ok(
        "the card open on the real board",
        Duration::from_secs(60),
        &page(
            card,
            "if (detail()?.dataset.cardId === card) { done({ ok: true }); return; }
             const button = document.querySelector(`[data-board-card-id=\"${card}\"]`);
             if (button) { button.click(); done({ ok: false }); return; }
             const board = document.querySelector('[data-panel-id=\"board\"]');
             if (!board) document.querySelector('aside[data-folded=\"true\"] > button')?.click();
             else if (board.getAttribute('aria-pressed') === 'false') board.click();
             done({ ok: false });",
        ),
    )
    .await;
}

async fn middle_of(app: &RealApp, card: &str, selector: &str) -> serde_json::Value {
    let selector = serde_json::to_string(selector).expect("json");
    app.until_ok(
        "a point on the element, in view",
        Duration::from_secs(10),
        &page(
            card,
            &format!(
                "const el = detail()?.querySelector({selector});
                 if (!el) {{ done({{ ok: false, error: 'not on the card' }}); return; }}
                 el.scrollIntoView({{ block: 'nearest' }});
                 const r = el.getBoundingClientRect();
                 const top = Math.max(r.top, 0);
                 const bottom = Math.min(r.bottom, window.innerHeight);
                 const x = r.left + r.width / 2;
                 const y = (top + bottom) / 2;
                 const hit = document.elementFromPoint(x, y);
                 done({{ ok: !!hit && el.contains(hit), x, y, dpr: window.devicePixelRatio }});"
            ),
        ),
    )
    .await
}

fn input(kind: &str, files: &[&Path], at: &serde_json::Value) -> serde_json::Value {
    let paths: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    serde_json::json!({ "kind": kind, "paths": paths,
        "x": at["x"], "y": at["y"], "device_pixel_ratio": at["dpr"] })
}

/// Polls the card until `pred` holds on its state, or returns the last state
/// with `ok: false` once `within` passes.
async fn until_state(
    app: &RealApp,
    card: &str,
    within: Duration,
    pred: impl Fn(&serde_json::Value) -> bool,
) -> (bool, serde_json::Value, Duration) {
    let start = Instant::now();
    loop {
        let s = state(app, card).await;
        if pred(&s) {
            return (true, s, start.elapsed());
        }
        if start.elapsed() > within {
            return (false, s, start.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn waiting(s: &serde_json::Value) -> Vec<String> {
    s["waiting"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

async fn type_comment(app: &RealApp, card: &str, text: &str) {
    let text = serde_json::to_string(text).expect("json");
    let typed = app
        .run_async(&page(
            card,
            &format!(
                "const ta = form()?.querySelector('textarea');
                 if (!ta) {{ done({{ ok: false, error: 'no box' }}); return; }}
                 const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
                 set.call(ta, {text});
                 ta.dispatchEvent(new Event('input', {{ bubbles: true }}));
                 done({{ ok: true }});"
            ),
        ))
        .await;
    assert_eq!(typed["ok"], serde_json::Value::Bool(true), "{typed}");
}

async fn send(app: &RealApp, card: &str) {
    let sent = app
        .run_async(&page(
            card,
            "const b = form()?.querySelector('button[type=\"submit\"]');
             if (!b || b.disabled) { done({ ok: false, error: 'send held', disabled: b?.disabled }); return; }
             b.click(); done({ ok: true });",
        ))
        .await;
    assert_eq!(sent["ok"], serde_json::Value::Bool(true), "{sent}");
}

async fn shot(app: &RealApp, name: &str) {
    if let Some(dir) = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from)
    {
        tokio::time::sleep(Duration::from_millis(400)).await;
        app.screenshot(&dir.join(name)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_card_drop_entropy() {
    let bin = wdio_bin("real_app_card_drop_entropy");
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("data dir");
    let person = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("person's dir");
    let finder = std::fs::canonicalize(person.path())
        .expect("resolved")
        .join("Desktop");
    std::fs::create_dir(&finder).expect("finder");

    let many: Vec<_> = (0..40)
        .map(|i| {
            let p = finder.join(format!("many-{i:02}.txt"));
            std::fs::write(&p, format!("file {i}\n")).expect("many");
            p
        })
        .collect();
    let folder = finder.join("a folder");
    std::fs::create_dir(&folder).expect("folder");
    std::fs::write(folder.join("inside.txt"), b"inside\n").expect("inside");
    let big = finder.join("big.bin");
    {
        let chunk = vec![0xA5u8; 1024 * 1024];
        let mut all = Vec::with_capacity(100 * chunk.len());
        for _ in 0..100 {
            all.extend_from_slice(&chunk);
        }
        std::fs::write(&big, &all).expect("big");
    }
    let same = finder.join("same.txt");
    std::fs::write(&same, b"same\n").expect("same");
    let during = finder.join("during-send.txt");
    std::fs::write(&during, b"during\n").expect("during");
    let mid = finder.join("mid-close.txt");
    std::fs::write(&mid, b"mid\n").expect("mid");
    let after = finder.join("after-relaunch.txt");
    std::fs::write(&after, b"after\n").expect("after");

    let card = seed_card(data.path()).await;
    let app = RealApp::launch(&bin, data.path()).await;
    let workspace = std::fs::canonicalize(app.app.home().join("workspace")).expect("launch folder");
    std::fs::create_dir_all(workspace.join(".git")).expect("repo");
    let saved = workspace.join(".hylla/attachments");
    open_card(&app, &card).await;
    app.until_ok(
        "the comment box says where files go",
        Duration::from_secs(20),
        &page(
            &card,
            "const place = form()?.querySelector('[data-testid=\"add-files-place\"]')?.textContent ?? '';
             done({ ok: place.startsWith('Saves to'), place });",
        ),
    )
    .await;
    let report = data.path().join("native-input.json");

    // E1: forty files in one drop on the comment box.
    let boxpt = middle_of(
        &app,
        &card,
        "[data-testid=\"kanban-comment-form\"] textarea",
    )
    .await;
    let refs: Vec<&Path> = many.iter().map(|p| p.as_path()).collect();
    let a = app
        .native_input(&report, input("drop_files", &refs, &boxpt))
        .await;
    println!("E1 drop 40: {a}");
    let (ok, s, took) = until_state(&app, &card, Duration::from_secs(60), |s| {
        waiting(s).len() >= 40 || !s["alerts"].as_array().is_none_or(|a| a.is_empty())
    })
    .await;
    let w = waiting(&s);
    println!(
        "E1 result ok={ok} in {took:?}: {} waiting, alerts {}",
        w.len(),
        s["alerts"]
    );
    shot(&app, "entropy-e1-forty.png").await;
    let mut unique = w.clone();
    unique.sort();
    unique.dedup();
    println!("E1 unique names {}", unique.len());

    // E2: the same file five times, as fast as the inputs go.
    let thread = middle_of(&app, &card, "[data-testid=\"kanban-card-body\"]").await;
    for i in 0..5 {
        let a = app
            .native_input(&report, input("drop_files", &[&same], &thread))
            .await;
        println!("E2 drop same #{i}: {a}");
    }
    let (_, s, _) = until_state(&app, &card, Duration::from_secs(20), |s| {
        waiting(s).iter().filter(|n| n.starts_with("same")).count() >= 5
    })
    .await;
    let sames: Vec<_> = waiting(&s)
        .into_iter()
        .filter(|n| n.starts_with("same"))
        .collect();
    println!("E2 same names waiting: {sames:?}; alerts {}", s["alerts"]);

    // Send all of it, so the relaunch has something to read back.
    type_comment(&app, &card, "entropy forty and same").await;
    send(&app, &card).await;
    let (ok, s, took) = until_state(&app, &card, Duration::from_secs(60), |s| {
        waiting(s).is_empty()
            && s["thread"]
                .as_str()
                .is_some_and(|t| t.contains("entropy forty and same"))
    })
    .await;
    println!(
        "E1/E2 sent ok={ok} in {took:?}; alerts {}; thread has many-39: {}",
        s["alerts"],
        s["thread"]
            .as_str()
            .is_some_and(|t| t.contains("many-39.txt"))
    );
    shot(&app, "entropy-e1-sent.png").await;

    // E3: a folder dropped on the card.
    let thread = middle_of(&app, &card, "[data-testid=\"kanban-card-body\"]").await;
    let a = app
        .native_input(&report, input("drop_files", &[&folder], &thread))
        .await;
    println!("E3 drop folder: {a}");
    let (ok, s, took) = until_state(&app, &card, Duration::from_secs(20), |s| {
        !waiting(s).is_empty() || !s["alerts"].as_array().is_none_or(|a| a.is_empty())
    })
    .await;
    println!(
        "E3 result said-something={ok} in {took:?}: waiting {:?}, alerts {}",
        waiting(&s),
        s["alerts"]
    );
    shot(&app, "entropy-e3-folder.png").await;

    // E4: a 100 MB file on the comment box.
    let boxpt = middle_of(
        &app,
        &card,
        "[data-testid=\"kanban-comment-form\"] textarea",
    )
    .await;
    let a = app
        .native_input(&report, input("drop_files", &[&big], &boxpt))
        .await;
    println!("E4 drop 100 MB: {a}");
    let (ok, s, took) = until_state(&app, &card, Duration::from_secs(180), |s| {
        waiting(s).iter().any(|n| n.starts_with("big"))
            || s["alerts"].to_string().contains("big.bin")
    })
    .await;
    assert!(ok, "a 100 MB drop said nothing: {s}");
    println!(
        "E4 result said-something={ok} in {took:?}: waiting {:?}, alerts {}",
        waiting(&s),
        s["alerts"]
    );
    if let Ok(meta) = std::fs::metadata(saved.join("big.bin")) {
        println!("E4 copy on disk: {} bytes", meta.len());
    } else {
        println!("E4 copy on disk: none");
    }
    shot(&app, "entropy-e4-big.png").await;

    // E5: a drop that lands while the comment is sending. The page's own
    // listener on Tauri's drop event says when the drop arrived and whether
    // Send was held at that moment.
    type_comment(&app, &card, "entropy sent while dropping").await;
    let boxpt = middle_of(
        &app,
        &card,
        "[data-testid=\"kanban-comment-form\"] textarea",
    )
    .await;
    let _ = std::fs::remove_file(&report);
    let race = app
        .run_async_with(
            &page(
                &card,
                "const T = window.__TAURI_INTERNALS__;
                 window.__entropy = [];
                 const cb = T.transformCallback((e) => {
                   const b = form()?.querySelector('button[type=\"submit\"]');
                   window.__entropy.push({ at: performance.now(), type: e.payload?.type, sendDisabled: b?.disabled ?? null });
                 });
                 T.invoke('plugin:event|listen', { event: 'tauri://drag-drop', target: { kind: 'Any' }, handler: cb })
                  .then(() => {
                    const b = form()?.querySelector('button[type=\"submit\"]');
                    window.__entropy.push({ at: performance.now(), type: 'click', sendDisabled: b?.disabled ?? null });
                    b.click();
                    return T.invoke('plugin:event|emit', { event: 'wdio-native-input', payload: { input: arguments[0], report: arguments[1] } });
                  })
                  .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
            ),
            serde_json::json!([input("drop_files", &[&during], &boxpt), report.display().to_string()]),
        )
        .await;
    println!("E5 race started: {race}");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let log = app
        .run_async("const d = arguments[arguments.length - 1]; d({ ok: true, log: window.__entropy ?? null });")
        .await;
    let s = state(&app, &card).await;
    println!(
        "E5 drop-event log {}; after: waiting {:?}, alerts {}, sent comment holds during-send: {}",
        log["log"],
        waiting(&s),
        s["alerts"],
        s["thread"]
            .as_str()
            .is_some_and(|t| t.contains("during-send.txt"))
    );
    shot(&app, "entropy-e5-during-send.png").await;
    let arrived_while_sending = log["log"].as_array().is_some_and(|l| {
        l.iter()
            .any(|e| e["type"].is_null() && e["sendDisabled"] == true)
    });
    let kept = waiting(&s).iter().any(|n| n.starts_with("during-send"))
        || s["thread"]
            .as_str()
            .is_some_and(|t| t.contains("during-send.txt"))
        || s["alerts"].to_string().contains("during-send");
    assert!(
        !arrived_while_sending || kept,
        "a drop that landed while the comment was sending went nowhere and said nothing: {s}"
    );

    // E6: a drag held over the card, the card closed under it, then dropped.
    let thread = middle_of(&app, &card, "[data-testid=\"kanban-card-body\"]").await;
    let a = app
        .native_input(&report, input("hover_files", &[&mid], &thread))
        .await;
    println!("E6 hover: {a}");
    let (shown, _, _) =
        until_state(&app, &card, Duration::from_secs(10), |s| s["overlays"] == 1).await;
    println!("E6 sign shown while held: {shown}");
    let back = app
        .run_async(&page(
            &card,
            "const b = detail()?.querySelector('[data-testid=\"kanban-card-back\"]');
             if (!b) { done({ ok: false, error: 'no back' }); return; } b.click(); done({ ok: true });",
        ))
        .await;
    println!("E6 closed the card: {back}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let s = state(&app, &card).await;
    println!(
        "E6 after close, still held: open {} overlays {}",
        s["open"], s["overlays"]
    );
    let a = app
        .native_input(&report, input("drop_files", &[&mid], &thread))
        .await;
    println!("E6 drop after close: {a}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let s = state(&app, &card).await;
    println!(
        "E6 after drop: open {} overlays {} alerts {}",
        s["open"], s["overlays"], s["alerts"]
    );
    shot(&app, "entropy-e6-closed.png").await;
    open_card(&app, &card).await;
    let s = state(&app, &card).await;
    println!(
        "E6 reopened: waiting {:?}, overlays {}, alerts {}",
        waiting(&s),
        s["overlays"],
        s["alerts"]
    );
    shot(&app, "entropy-e6-reopened.png").await;

    let copied_many = (0..40)
        .filter(|i| {
            std::fs::read(saved.join(format!("many-{i:02}.txt"))).ok()
                == Some(format!("file {i}\n").into_bytes())
        })
        .count();
    println!("before relaunch: {copied_many} of 40 copies match their source");
    let thread_before = state(&app, &card).await["thread"].clone();

    // E7: stop the app and start it again on the same data.
    drop(app.end().await);
    let app = RealApp::launch(&bin, data.path()).await;
    let workspace = std::fs::canonicalize(app.app.home().join("workspace")).expect("launch folder");
    std::fs::create_dir_all(workspace.join(".git")).expect("repo");
    open_card(&app, &card).await;
    let (ok, s, _) = until_state(&app, &card, Duration::from_secs(30), |s| {
        s["thread"]
            .as_str()
            .is_some_and(|t| t.contains("entropy forty and same"))
    })
    .await;
    println!(
        "E7 relaunched: first comment back {ok}; second back {}; thread equal to before {}; alerts {}",
        s["thread"].as_str().is_some_and(|t| t.contains("entropy sent while dropping")),
        s["thread"] == thread_before,
        s["alerts"]
    );
    shot(&app, "entropy-e7-relaunched.png").await;
    let boxpt = middle_of(
        &app,
        &card,
        "[data-testid=\"kanban-comment-form\"] textarea",
    )
    .await;
    let a = app
        .native_input(&report, input("drop_files", &[&after], &boxpt))
        .await;
    println!("E7 drop after relaunch: {a}");
    let (ok, s, _) = until_state(&app, &card, Duration::from_secs(20), |s| {
        waiting(s) == vec!["after-relaunch.txt".to_owned()]
    })
    .await;
    println!(
        "E7 drop works after relaunch: {ok}; waiting {:?}",
        waiting(&s)
    );
    shot(&app, "entropy-e7-drop.png").await;
    drop(app.end().await);
}
