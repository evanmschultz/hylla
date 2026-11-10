//! Deletes a board card by hand in the REAL desktop app: its panel, the
//! confirming question, the notice, and the row closed in `work.db` — through
//! the real window, webview and `invoke()`, which Playwright never reaches.
//!
//! Opt-in: it opens a window, so it reports a named SKIP rather than a silent
//! pass when the wdio binary is not declared. The app runs on its own fresh
//! data dir, never the developer's.

mod real_app;

use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_storage::StorageError;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkError, WorkGraph};
use real_app::{BIN_ENV, RealApp};

/// Directory the screenshots of each step land in.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

const TITLE: &str = "Old spike";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn work(data_dir: &std::path::Path) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db")
}

/// A page script: `body` runs with `card` bound to the card id, `sel` to its
/// board button selector, and `done` to the WebDriver callback.
fn page(card: &str, body: &str) -> String {
    let card = serde_json::to_string(card).expect("json");
    format!(
        "const done = arguments[arguments.length - 1];
const card = {card};
const sel = `[data-board-card-id=\"${{card}}\"]`;
const byText = (root, text) => [...root.querySelectorAll('button')]
  .find((b) => b.textContent.trim() === text);
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn real_app_deletes_a_board_card_from_its_panel() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_deletes_a_board_card_from_its_panel");
    let Ok(bin) = std::env::var(BIN_ENV) else {
        println!("SKIP real_app_deletes_a_board_card_from_its_panel: set {BIN_ENV}");
        return;
    };
    let data = tempfile::tempdir().expect("data dir");
    let shots = std::env::var(SHOT_DIR_ENV)
        .ok()
        .map(std::path::PathBuf::from);

    let seeded = work(data.path())
        .await
        .create_card(
            NewCard {
                key: "realapp-delete".into(),
                author: Author::new("orchestrator").expect("author"),
                title: TITLE.into(),
                column: "backlog".into(),
                body: "A spike that is no longer needed.".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("seed the card");
    let card = seeded.id.to_string();

    let app = RealApp::launch(&bin, data.path()).await;

    // The board is a pane of the one window; its rail button shows it. A fresh
    // data dir may start its sidebar folded to an edge, which unfolds on a click.
    app.until_ok(
        "the seeded card on the real board",
        Duration::from_secs(60),
        &page(
            &card,
            "if (!document.querySelector(sel)) {
               const board = document.querySelector('[data-panel-id=\"board\"]');
               if (!board) {
                 document.querySelector('aside[data-folded=\"true\"] > button')?.click();
               } else if (board.getAttribute('aria-pressed') === 'false') {
                 board.click();
               }
               done({ ok: false, panels: [...document.querySelectorAll('[data-panel-id]')]
                 .map((b) => b.dataset.panelId),
                 folded: [...document.querySelectorAll('aside[data-folded=\"true\"]')]
                 .map((a) => a.getAttribute('aria-label')) });
             } else { done({ ok: true }); }",
        ),
    )
    .await;
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-board-before.png")).await;
    }

    app.until_ok(
        "the card's panel",
        Duration::from_secs(20),
        &page(
            &card,
            "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
             if (!panel) { document.querySelector(sel).click(); done({ ok: false }); }
             else { done({ ok: !!panel.querySelector('[data-testid=kanban-card-actions-open]') }); }",
        ),
    )
    .await;
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-board-panel.png")).await;
    }

    let ask = app
        .until_ok(
            "the confirming question",
            Duration::from_secs(20),
            &page(
                &card,
                "const ask = document.querySelector('[role=\"alertdialog\"]');
                 if (!ask) {
                   const menu = document.querySelector('[role=menu]');
                   if (menu) {
                     [...menu.querySelectorAll('[role=menuitem]')]
                       .find((item) => item.textContent.trim() === 'Delete…')?.click();
                   } else {
                     document.querySelector('[data-testid=kanban-card-actions-open]')
                       ?.dispatchEvent(new PointerEvent('pointerdown', {
                         bubbles: true, cancelable: true, button: 0, pointerType: 'mouse'
                       }));
                   }
                   done({ ok: false });
                 } else {
                   done({ ok: document.activeElement?.textContent.trim() === 'Cancel',
                          text: ask.textContent });
                 }",
            ),
        )
        .await;
    let asked = ask["text"].as_str().unwrap_or_default();
    assert!(asked.contains(&format!("Delete “{TITLE}”?")), "{asked}");
    assert!(asked.contains("This can't be undone."), "{asked}");
    assert!(asked.contains("On it now: none of these."), "{asked}");
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-board-delete-ask.png"))
            .await;
    }

    app.until_ok(
        "the notice after the delete",
        Duration::from_secs(20),
        &page(
            &card,
            "const ask = document.querySelector('[role=\"alertdialog\"]');
             if (ask) { byText(ask, 'Delete card')?.click(); done({ ok: false }); return; }
             const notice = document.querySelector('[data-testid=\"kanban-notice\"]');
             done({ ok: notice?.textContent === 'Deleted “Old spike”.'
                      && !document.querySelector(sel)
                      && !document.querySelector('[role=\"alert\"]'),
                    notice: notice?.textContent ?? null });",
        ),
    )
    .await;
    if let Some(dir) = &shots {
        app.screenshot(&dir.join("real-app-board-delete-done.png"))
            .await;
    }

    // The real IPC arm answers the board without it.
    let board = app
        .until_ok(
            "the board read over IPC",
            Duration::from_secs(20),
            &page(
                &card,
                "window.__TAURI_INTERNALS__.invoke('hylla_kanban_board')
                   .then((b) => done({ ok: true, ids: b.free_cards.map((c) => c.id) }))
                   .catch((e) => done({ ok: false, error: String(e) }));",
            ),
        )
        .await;
    assert_eq!(board["ids"], serde_json::json!([]), "{board}");

    drop(app.end().await);
    let after = work(data.path()).await.node(&seeded.id).await;
    assert!(
        matches!(
            after,
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
        ),
        "the card is closed in work.db: {after:?}"
    );
}
