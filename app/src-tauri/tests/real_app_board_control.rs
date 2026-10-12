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

/// The rest of the client's Tauri arm, each command called with the request
/// that arm sends (`client.ts`), in the order a person meets them: the board's
/// change mark and one card, an answer and its refusal when given twice, a new
/// card and comment with recipients, a delete refused for a version moved
/// since and then made, a model setting and a harness profile created, read
/// and removed, the event log, a new file sent in two parts, a linked file's
/// facts, held-back read, trust and bytes, and an ingest refused. A step that
/// should refuse records the refusal; any other refusal ends the run and
/// names its step.
const CLIENT: &str = r"
const [card, question, repo, loose, linked, algo, harness] = arguments;
const done = arguments[arguments.length - 1];
const call = (name, args) => window.__TAURI_INTERNALS__.invoke(name, args);
const raw = (name, bytes, headers) =>
  window.__TAURI_INTERNALS__.invoke(name, bytes, { headers });
const words = (e) => (typeof e === 'string' ? e : JSON.stringify(e));
const refused = (p) => p.then((ok) => ({ ok }), (e) => ({ err: words(e) }));
const out = {};
let step = 'start';
const run = async (name, args) => { step = name; return call(name, args); };
(async () => {
  out.mark = await run('hylla_kanban_board_mark', undefined);
  // The lazy board: how often to ask, the light list whole, then only what
  // changed since it.
  out.sync = await run('hylla_board_sync_settings', undefined);
  out.whole = await run('hylla_kanban_board_since', { request: { since: 0, store_id: null } });
  out.read = await run('hylla_kanban_card', { cardId: card });
  const answer = { card_id: card, question_id: question, to: ['orchestrator'] };
  out.answer = await run('hylla_card_answer', { request: { ...answer, text: 'Yes, go ahead.' } });
  out.twice = await refused(call('hylla_card_answer', { request: { ...answer, text: 'Again.' } }));
  out.answered = await run('hylla_kanban_card', { cardId: card });

  out.made = await run('hylla_card_create', { request:
    { key: 'realapp-made', title: 'Made here', body: '', column: 'backlog', to: ['orchestrator'] } });
  out.comment = await run('hylla_card_comment', { request:
    { card_id: out.made.node_id, key: 'realapp-note', text: 'A note.', to: ['orchestrator'] } });
  const shown = (await run('hylla_kanban_card', { cardId: out.made.node_id })).free_card;
  out.shown = shown;
  out.moved = await run('hylla_card_move', { request:
    { card_id: out.made.node_id, card_version: shown.version, column: 'ready' } });
  out.staleDelete = await refused(call('hylla_card_delete', { request:
    { card_id: out.made.node_id, card_version: shown.version, thread: [out.comment.node_id] } }));
  const now = (await run('hylla_kanban_card', { cardId: out.made.node_id })).free_card;
  out.deleted = await run('hylla_card_delete', { request:
    { card_id: out.made.node_id, card_version: out.moved.version, thread: now.comments.map((c) => c.id) } });
  out.gone = await run('hylla_kanban_card', { cardId: out.made.node_id });
  out.since = await run('hylla_kanban_board_since', { request:
    { since: out.whole.at, store_id: out.whole.store_id, held: out.whole.held } });
  out.archivedPage = await run('hylla_kanban_archived', { request: {} });

  const setting = { algo_id: algo, setting: { model: 'openai/realapp', reasoning_effort: 'low',
    max_input_tokens: 32768, embedding_dim: 1024, tokenizer: 'http_exact',
    fallback_policy: 'resummarize', margin: 128 }, updated_at: 0 };
  await run('hylla_model_settings_upsert', { setting, createOnly: true });
  out.setting = (await run('hylla_model_settings_list', undefined)).find((r) => r.algo_id === algo);
  out.conflict = await refused(call('hylla_model_settings_upsert', { setting, createOnly: true }));
  out.settingRemoved = await run('hylla_model_settings_delete', { algoId: algo });
  const profile = { name: harness, argv: ['sh', '-c', 'two words'], env: {}, env_names: ['PATH'],
    cwd: null, config_dir: 'cfg', mcp_seed: { mcpServers: {} }, output_mode: 'json',
    timeout_ms: 120000, api_auth_mode: 'subscription', api_key_env_var: null,
    api_base_url: null, updated_at: 0 };
  await run('hylla_harness_upsert', { profile });
  out.profile = (await run('hylla_harness_list', undefined)).find((p) => p.name === harness);
  out.profileRemoved = await run('hylla_harness_delete', { name: harness });
  out.events = await run('hylla_workflow_events', { after: undefined, runId: 'run-realapp', limit: 1 });

  // Both folders opened, as the person opens one in the app.
  await run('workspace_authorize', { path: repo });
  await run('workspace_authorize', { path: loose });
  const PART = 2 * 1024 * 1024;
  const total = PART + 10;
  const big = new Uint8Array(total).map((_, i) => i % 251);
  const header = (upload, dir, name, offset, total) =>
    ({ 'x-hylla-part': JSON.stringify({ upload, dir, name, offset, total }) });
  out.nowhere = await refused(raw('hylla_attachment_save', new Uint8Array([1]),
    header('0123456789abcdef0123456789abcdef', loose, 'a.bin', 0, 1)));
  step = 'hylla_attachment_save';
  const upload = 'fedcba9876543210fedcba9876543210';
  out.first = await raw('hylla_attachment_save', big.slice(0, PART), header(upload, repo, 'big.bin', 0, total));
  out.second = await raw('hylla_attachment_save', big.slice(PART), header(upload, repo, 'big.bin', PART, total));

  out.attached = await run('hylla_card_attach', { request: { card_id: card, paths: [linked] } });
  const id = out.attached[0].attachment_id;
  // A file the person attached from this computer is theirs, so trusted;
  // with that answer taken back it is asked about again.
  out.own = await run('hylla_attachment_trust', { attachmentId: id });
  out.untrusted = await run('hylla_file_trust_revoke', { path: out.own.path });
  out.facts = await run('hylla_attachment_trust', { attachmentId: id });
  out.held = await refused(call('hylla_attachment_read', { attachmentId: id, offset: 0 }));
  out.trusted = await run('hylla_attachment_trust_set', { attachmentId: id, decision: 'trusted' });
  const bytes = await run('hylla_attachment_read', { attachmentId: id, offset: 0 });
  out.text = new TextDecoder().decode(new Uint8Array(bytes));
  out.decisions = await run('hylla_file_trust_list', undefined);
  out.revoked = await run('hylla_file_trust_revoke', { path: out.facts.path });
  out.again = await run('hylla_file_trust_revoke', { path: out.facts.path });
  out.ingest = await refused(call('hylla_ingest_start', { request: { repo: loose + '/absent',
    artifact: { artifact_id: 'realapp/absent', branch: 'main' }, version: '0.0.1',
    artifact_type: 'code', prompt_profile: 'default', ignore: [] } }));
  done({ ok: true, out });
})().catch((e) => done({ ok: false, step, error: words(e), out }));
";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_client_commands_reach_the_stores_over_ipc() {
    let bin = wdio_bin("real_app_client_commands_reach_the_stores_over_ipc");
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("root");
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).expect("repo");
    let loose = root.path().join("loose");
    std::fs::create_dir_all(&loose).expect("loose folder");
    let linked = repo.join("notes.md");
    std::fs::write(&linked, "# Notes\n\nLinked on the real app.\n").expect("linked file");
    let (repo, loose, linked) = (
        repo.canonicalize().expect("repo path"),
        loose.canonicalize().expect("loose path"),
        linked.canonicalize().expect("linked path"),
    );

    let graph = work(&data).await;
    let seeded = graph
        .create_card(
            NewCard {
                key: "realapp-client".into(),
                author: Author::new("orchestrator").expect("author"),
                title: "Client commands".into(),
                column: "backlog".into(),
                body: "Plain text.".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("seed the card");
    let limits = hylla_work::WorkLimits::resolve(&cascade()).expect("limits");
    let asked = graph
        .ask(
            &seeded.id,
            hylla_work::NewQuestion {
                key: "realapp-question".into(),
                author: Author::new("orchestrator").expect("author"),
                title: "May I go ahead?".into(),
                body: "One question.".into(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits,
            &[],
        )
        .await
        .expect("seed the question");
    drop(graph);

    let app = RealApp::launch(&bin, &data).await;
    let answer = app
        .run_async_with(
            CLIENT,
            json!([
                seeded.id.to_string(),
                asked.id.to_string(),
                repo.display().to_string(),
                loose.display().to_string(),
                linked.display().to_string(),
                "realapp_client_commands",
                "realapp-client-harness",
            ]),
        )
        .await;
    drop(app.end().await);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let out = &answer["out"];

    assert!(out["mark"]["mark"].is_string(), "{out}");
    assert!(out["sync"]["mark_poll_ms"].as_u64() > Some(0), "{out}");
    // The light list carries the card, its thread's texts left for the read
    // of the card itself.
    let listed = &out["whole"]["free_cards"][0];
    assert_eq!(
        (
            out["whole"]["since"].clone(),
            listed["title"].clone(),
            listed["thread_held"].clone(),
            listed["questions"][0]["body"].clone(),
        ),
        (json!(0), json!("Client commands"), json!(false), json!("")),
        "{out}"
    );
    // Since the whole list: the answered card changed, the made card came
    // and went, and only the changes crossed.
    let changed: Vec<&str> = out["since"]["free_cards"]
        .as_array()
        .expect("changed cards")
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(changed, vec![seeded.id.as_str()], "{out}");
    assert_eq!(
        out["since"]["removed"],
        json!([out["made"]["node_id"]]),
        "{out}"
    );
    assert_eq!(out["since"]["since"], out["whole"]["at"], "{out}");
    assert_eq!(out["archivedPage"]["total"], json!(0), "{out}");
    assert_eq!(out["read"]["free_card"]["title"], json!("Client commands"));
    assert!(out["answer"]["answer_id"].is_string(), "{out}");
    assert!(
        out["twice"]["err"].is_string(),
        "a second answer is refused: {out}"
    );
    let q = &out["answered"]["free_card"]["questions"][0];
    assert_eq!(q["answers"][0]["body"], json!("Yes, go ahead."), "{out}");
    assert_eq!(q["answers"][0]["to"], json!(["orchestrator"]), "{out}");

    assert_eq!(out["shown"]["to"], json!(["orchestrator"]), "{out}");
    assert_eq!(out["shown"]["comments"][0]["to"], json!(["orchestrator"]));
    let stale = out["staleDelete"]["err"].as_str().unwrap_or_default();
    assert!(
        stale.contains("moved it to ready") && stale.contains("was not deleted"),
        "the refusal names what changed: {out}"
    );
    assert!(out["deleted"]["nodes_closed"].as_u64() >= Some(2), "{out}");
    assert_eq!(out["gone"], json!({"card": null, "free_card": null}));

    assert_eq!(out["setting"]["setting"]["model"], json!("openai/realapp"));
    assert!(
        out["conflict"]["err"].is_string(),
        "a second create is refused: {out}"
    );
    assert_eq!(out["settingRemoved"], json!(true), "{out}");
    assert_eq!(out["profile"]["argv"], json!(["sh", "-c", "two words"]));
    assert_eq!(out["profileRemoved"], json!(true), "{out}");
    assert!(out["events"]["items"].is_array(), "{out}");
    assert!(out["events"]["truncated"].is_boolean(), "{out}");

    let nowhere = out["nowhere"]["err"].as_str().unwrap_or_default();
    let nowhere: Value = serde_json::from_str(nowhere).unwrap_or_else(|_| json!(nowhere));
    assert_eq!(
        nowhere["choose_folder_for"],
        json!(loose.display().to_string()),
        "{out}"
    );
    assert_eq!(out["first"]["state"], json!("receiving"), "{out}");
    assert_eq!(out["first"]["received"], json!(2 * 1024 * 1024));
    let saved = &out["second"]["saved"];
    assert_eq!(saved["size"], json!(2 * 1024 * 1024 + 10), "{out}");
    let on_disk = std::fs::read(saved["path"].as_str().expect("saved path")).expect("saved file");
    assert!(on_disk
        .iter()
        .enumerate()
        .all(|(i, b)| usize::from(*b) == i % 251));
    assert!(
        saved["path"]
            .as_str()
            .is_some_and(|p| p.starts_with(&repo.join(".hylla").display().to_string())),
        "{out}"
    );

    assert_eq!(out["own"]["state"], json!("trusted"), "{out}");
    assert_eq!(out["own"]["attached_by"], json!("developer"), "{out}");
    assert_eq!(out["untrusted"], json!(true), "{out}");
    assert_eq!(out["facts"]["state"], json!("unknown"), "{out}");
    assert_eq!(out["facts"]["path"], json!(linked.display().to_string()));
    let held = out["held"]["err"].as_str().unwrap_or_default();
    assert!(
        held.contains("notes.md"),
        "an unknown file is held back: {out}"
    );
    assert_eq!(out["trusted"]["state"], json!("trusted"), "{out}");
    assert_eq!(
        out["text"],
        json!(std::fs::read_to_string(&linked).expect("linked"))
    );
    assert!(
        out["decisions"]
            .as_array()
            .expect("decisions")
            .iter()
            .any(|d| d["path"] == out["facts"]["path"] && d["decision"] == json!("trusted")),
        "{out}"
    );
    assert_eq!(out["revoked"], json!(true));
    assert_eq!(out["again"], json!(false));
    assert!(
        out["ingest"]["err"].is_string(),
        "an absent repo is refused: {out}"
    );
}
