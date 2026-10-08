//! Drops files from Finder on an open board card in the REAL desktop app: on
//! the comment box, and on the card's thread away from any box. Each file
//! joins the files waiting to go with the comment, and a copy of it is saved
//! in the project's attachments folder. While the drag is over the card, the
//! card says what a drop does. The real web view, the app's drop catcher,
//! Tauri's drop event, the page's handler and the desktop's copy-in are all in
//! the path.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Asked for, it runs or fails as NOT RUN, never passes unrun. The
//! drag travels on a private pasteboard; the system clipboard is never touched.
//!
//! The drop is handed to the web view through AppKit (`src/wdio_native.rs`):
//! WebDriver's own actions are page events, and a page event never reaches
//! the native drop Tauri listens to.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::Path;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};
use real_app::{wdio_bin, RealApp};

/// Directory the screenshots land in.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

/// What the card says while files are dragged over it.
const SIGN: &str = "Drop files to send with your comment";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

/// A card on the board of the app whose data dir is `data`.
async fn seed_card(data: &Path) -> String {
    let path = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db");
    work.create_card(
        NewCard {
            key: "realapp-card-drop".into(),
            author: Author::new("orchestrator").expect("author"),
            title: "Screenshots for the layout".into(),
            column: "backlog".into(),
            body: "Drop the screenshots here.".into(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("seed the card")
    .id
    .to_string()
}

/// A page script: `body` runs with `card` bound to the card id, `detail` to
/// a function returning the open card, and `done` to the WebDriver callback.
fn page(card: &str, body: &str) -> String {
    let card = serde_json::to_string(card).expect("json");
    format!(
        "const done = arguments[arguments.length - 1];
const card = {card};
const detail = () => document.querySelector('[data-testid=\"kanban-card-detail\"]');
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_adds_files_dropped_on_a_card() {
    let bin = wdio_bin("real_app_adds_files_dropped_on_a_card");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("data dir");
    // Outside the system's temporary folders, as a person's own files are,
    // and outside the app's data folder, whose files it never attaches.
    let person = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("person's dir");
    let finder = std::fs::canonicalize(person.path())
        .expect("resolved person's dir")
        .join("Desktop");
    std::fs::create_dir(&finder).expect("finder folder");
    let on_box = finder.join("on the box.png");
    let on_body = finder.join("on the card.md");
    std::fs::write(&on_box, b"\x89PNG\r\n\x1a\nbox").expect("file for the box");
    std::fs::write(&on_body, b"# dropped on the card\n").expect("file for the card");

    let card = seed_card(data.path()).await;
    let app = RealApp::launch(&bin, data.path()).await;
    // The app opens on its own launch folder, which is its working folder;
    // made a repository, its new files go in its own `.hylla/attachments`.
    let workspace =
        std::fs::canonicalize(app.app.home().join("workspace")).expect("the app's launch folder");
    std::fs::create_dir_all(workspace.join(".git")).expect("a repository");
    let saved = workspace.join(".hylla/attachments");

    open_card(&app, &card).await;
    let place = app
        .until_ok(
            "the comment box says where files go",
            Duration::from_secs(20),
            &page(
                &card,
                "const form = detail()?.querySelector('[data-testid=\"kanban-comment-form\"]');
                 const place = form?.querySelector('[data-testid=\"add-files-place\"]')?.textContent ?? '';
                 done({ ok: place.startsWith('Saves to'), place });",
            ),
        )
        .await;
    println!("place: {place}");
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-card-drop-open.png"))
            .await;
    }

    let report = data.path().join("native-input.json");
    let input = |kind: &str, file: &Path, at: &serde_json::Value| {
        serde_json::json!({ "kind": kind, "paths": [file.display().to_string()],
            "x": at["x"], "y": at["y"], "device_pixel_ratio": at["dpr"] })
    };

    // (a) On the comment box.
    let comment_box = middle_of(
        &app,
        &card,
        "[data-testid=\"kanban-comment-form\"] textarea",
    )
    .await;
    let answer = app
        .native_input(&report, input("drop_files", &on_box, &comment_box))
        .await;
    println!("drop on the comment box: {answer}");
    assert_eq!(
        answer["performed"],
        serde_json::Value::Bool(true),
        "{answer}"
    );
    waiting(&app, &card, &["on the box.png"]).await;

    // (b) On the card's thread, away from any box: first held over it, so the
    // card's sign can be seen, then let go elsewhere, then dropped.
    let thread = middle_of(&app, &card, "[data-testid=\"kanban-card-body\"]").await;
    let answer = app
        .native_input(&report, input("hover_files", &on_body, &thread))
        .await;
    println!("held over the card: {answer}");
    let sign = app
        .until_ok(
            "the card's sign while files are over it",
            Duration::from_secs(10),
            &page(
                &card,
                &format!(
                    "const sign = detail()?.querySelector('[data-drop-overlay]');
                     done({{ ok: sign?.textContent === {}, text: sign?.textContent ?? null }});",
                    serde_json::to_string(SIGN).expect("json")
                ),
            ),
        )
        .await;
    println!("sign: {sign}");
    if let Some(dir) = &shots {
        tokio::time::sleep(Duration::from_millis(400)).await;
        app.screenshot(&dir.join("real-app-card-drop-over.png"))
            .await;
    }
    let answer = app
        .native_input(&report, serde_json::json!({ "kind": "end_drag" }))
        .await;
    println!("drag left: {answer}");
    app.until_ok(
        "the sign gone once the drag leaves",
        Duration::from_secs(10),
        &page(
            &card,
            "done({ ok: !detail()?.querySelector('[data-drop-overlay]') });",
        ),
    )
    .await;

    let answer = app
        .native_input(&report, input("drop_files", &on_body, &thread))
        .await;
    println!("drop on the card: {answer}");
    assert_eq!(
        answer["performed"],
        serde_json::Value::Bool(true),
        "{answer}"
    );
    waiting(&app, &card, &["on the box.png", "on the card.md"]).await;
    if let Some(dir) = &shots {
        app.run_async(&page(
            &card,
            "detail()?.querySelector('[data-testid=\"kanban-comment-files\"]')
               ?.scrollIntoView({ block: 'nearest' });
             done({ ok: true });",
        ))
        .await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        app.screenshot(&dir.join("real-app-card-drop-waiting.png"))
            .await;
    }

    assert_eq!(
        std::fs::read(saved.join("on the box.png")).expect("the box's copy"),
        b"\x89PNG\r\n\x1a\nbox"
    );
    assert_eq!(
        std::fs::read(saved.join("on the card.md")).expect("the card's copy"),
        b"# dropped on the card\n"
    );
    assert!(
        on_box.exists() && on_body.exists(),
        "the dropped files stay where they were"
    );

    drop(app.end().await);
}

/// Shows the board and opens `card` on it.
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

/// The middle of what shows of the element `selector` names inside the open
/// card, brought into view first, in CSS pixels, with the page's device pixel
/// ratio. A point the page itself does not find on the element is refused:
/// a drop there would land on something else.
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
                 done({{ ok: !!hit && el.contains(hit), x, y, dpr: window.devicePixelRatio,
                         hit: hit ? hit.tagName + '.' + hit.className : null }});"
            ),
        ),
    )
    .await
}

/// Waits until the comment's list of files waiting to go names `names`, in
/// order, and nothing else.
async fn waiting(app: &RealApp, card: &str, names: &[&str]) {
    let want = serde_json::to_string(names).expect("json");
    let got = app
        .until_ok(
            "the dropped files waiting to go with the comment",
            Duration::from_secs(20),
            &page(
                card,
                &format!(
                    "const list = detail()?.querySelector('[data-testid=\"kanban-comment-files\"]');
                     const names = [...(list?.querySelectorAll('li') ?? [])]
                       .map((li) => li.querySelector('.truncate')?.textContent ?? '');
                     const alert = detail()?.querySelector('[role=\"alert\"]')?.textContent ?? null;
                     done({{ ok: JSON.stringify(names) === JSON.stringify({want}), names, alert }});"
                ),
            ),
        )
        .await;
    println!("waiting: {got}");
}
