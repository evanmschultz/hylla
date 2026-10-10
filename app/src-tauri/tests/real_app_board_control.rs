//! The person's board control through the REAL desktop app's IPC: each of the
//! commands the front end's Tauri arm calls (`app/src/lib/hylla/client.ts`),
//! invoked from the real web view with the request that arm sends, lands on
//! the real stores. Playwright reaches only the devserver's HTTP arm, so this
//! is the one place the Tauri arm and its commands meet.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Asked for, it runs or fails as NOT RUN, never passes unrun. The
//! app runs on its own fresh data dir, never the developer's.

#![cfg(target_os = "macos")]

mod real_app;

use std::path::Path;

use camino::Utf8PathBuf;
use hylla_config::Cascade;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};
use real_app::{wdio_bin, RealApp};
use serde_json::{json, Value};

const TITLE: &str = "Board control spike";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
    cascade
}

async fn work(data: &Path) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db")
}

/// Every board-control command, in the order a person would use them, each
/// with the request the client's Tauri arm sends; the answers come back by
/// step. A refusal ends the run and names the step.
const CONTROL: &str = r"
const [card, column, colour, done] =
  [arguments[0], arguments[1], arguments[2], arguments[arguments.length - 1]];
const call = (name, args) => window.__TAURI_INTERNALS__.invoke(name, args);
const out = {};
let step = 'start';
const run = async (name, args) => { step = name; return call(name, args); };
(async () => {
  const board = await run('hylla_kanban_board', {});
  const seeded = board.free_cards.find((c) => c.id === card);
  if (!seeded) throw new Error(`no card ${card} on the board`);
  out.moved = await run('hylla_card_move', { request:
    { card_id: card, card_version: seeded.version, column: 'ready', position: 0 } });
  out.pinned = await run('hylla_card_pin', { request:
    { card_id: card, card_version: out.moved.version, pinned: true } });
  out.edited = await run('hylla_card_edit', { request:
    { card_id: card, card_version: out.pinned.version, title: 'Sharper spike' } });
  out.styled = await run('hylla_card_style', { request:
    { card_id: card, card_version: out.edited.version, kind: 'note', colour: 'teal' } });
  out.history = await run('hylla_card_history', { cardId: card });
  out.archived = await run('hylla_card_archive', { request:
    { card_id: card, card_version: out.styled.version } });
  out.restored = await run('hylla_card_restore', { request:
    { card_id: card, card_version: out.archived.version } });
  out.lane = await run('hylla_board_archived_lane', { request: { shown: true } });
  out.added = await run('hylla_board_column', { request:
    { op: 'add', name: column, label: 'Checking' } });
  const names = out.added.map((c) => c.name);
  out.reordered = await run('hylla_board_column', { request:
    { op: 'reorder', names: [column, ...names.filter((n) => n !== column)] } });
  out.hidden = await run('hylla_board_column', { request:
    { op: 'hide', name: column, hidden: true } });
  out.colourAdded = await run('hylla_board_tag', { request: { op: 'add_colour', name: colour } });
  out.coloured = await run('hylla_board_column', { request:
    { op: 'colour', name: column, colour } });
  step = 'refused';
  out.refused = await call('hylla_board_column', { request: { op: 'remove', name: 'ready' } })
    .then(() => null, (e) => String(e));
  out.removed = await run('hylla_board_column', { request: { op: 'remove', name: column } });
  done({ ok: true, out });
})().catch((e) => done({ ok: false, step, error: String(e), out }));
";

fn column<'a>(columns: &'a Value, name: &str) -> Option<&'a Value> {
    columns
        .as_array()
        .unwrap_or_else(|| panic!("not a column list: {columns}"))
        .iter()
        .find(|c| c["name"] == json!(name))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_board_control_reaches_the_stores_over_ipc() {
    let bin = wdio_bin("real_app_board_control_reaches_the_stores_over_ipc");
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("data dir");
    let seeded = work(data.path())
        .await
        .create_card(
            NewCard {
                key: "realapp-board-control".into(),
                author: Author::new("orchestrator").expect("author"),
                title: TITLE.into(),
                column: "backlog".into(),
                body: "Plain text.".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("seed the card");
    let card = seeded.id.to_string();
    let (new_column, colour) = ("checking", "mint");

    let app = RealApp::launch(&bin, data.path()).await;
    let answer = app
        .run_async_with(CONTROL, json!([card, new_column, colour]))
        .await;
    drop(app.end().await);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let out = &answer["out"];

    assert_eq!(out["moved"]["column"], json!("ready"), "{out}");
    assert_eq!(out["pinned"]["pinned"], json!(true), "{out}");
    assert_eq!(out["edited"]["title"], json!("Sharper spike"), "{out}");
    assert_eq!(out["styled"]["kind"], json!("note"), "{out}");
    assert_eq!(out["styled"]["colour"], json!("teal"), "{out}");
    let history = out["history"].as_array().expect("history");
    assert_eq!(history[0]["title"], json!(TITLE), "the first title stays");
    assert_eq!(
        history.last().expect("a version")["title"],
        json!("Sharper spike")
    );
    assert_eq!(out["archived"]["archived"], json!(true), "{out}");
    assert_eq!(out["restored"]["archived"], json!(false), "{out}");
    assert_eq!(out["restored"]["column"], json!("ready"), "{out}");
    assert_eq!(out["lane"], json!({"shown": true}), "{out}");
    assert_eq!(
        column(&out["added"], new_column).expect("added")["label"],
        json!("Checking")
    );
    assert_eq!(
        out["reordered"][0]["name"],
        json!(new_column),
        "first now: {out}"
    );
    assert_eq!(
        column(&out["hidden"], new_column).expect("hidden")["hidden"],
        json!(true)
    );
    assert!(out["colourAdded"].is_null(), "{out}");
    assert_eq!(
        column(&out["coloured"], new_column).expect("coloured")["colour"],
        json!(colour)
    );
    assert!(
        out["refused"]
            .as_str()
            .is_some_and(|e| e.contains(TITLE) || e.contains("Sharper spike")),
        "a column holding a card is refused, naming it: {out}"
    );
    assert!(column(&out["removed"], new_column).is_none(), "{out}");

    // The stores hold what the answers said, read by a separate handle.
    let after = work(data.path())
        .await
        .node(&seeded.id)
        .await
        .expect("card");
    assert_eq!(after.column.as_deref(), Some("ready"));
    assert!(after.pinned && !after.archived);
    assert_eq!(after.title.as_deref(), Some("Sharper spike"));
    assert_eq!(after.card_kind.as_deref(), Some("note"));
    let settings_db =
        Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("utf8 path");
    let settings = hylla_settings::SettingsDb::open(&settings_db)
        .await
        .expect("settings.db");
    assert!(settings.board_archived_lane().await.expect("lane").shown);
    assert!(settings
        .board_colours()
        .await
        .expect("colours")
        .iter()
        .any(|c| c.name == colour));
    let columns = hylla_work::board_columns(&settings).await.expect("columns");
    assert!(columns.get(new_column).is_err(), "removed");
}
