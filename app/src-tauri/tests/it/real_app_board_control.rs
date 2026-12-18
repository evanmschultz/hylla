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

use crate::real_app;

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
const [card, column, colour, agents, done] =
  [arguments[0], arguments[1], arguments[2], arguments[3], arguments[arguments.length - 1]];
const call = (name, args) => window.__TAURI_INTERNALS__.invoke(name, args);
const out = {};
let step = 'start';
const run = async (name, args) => { step = name; return call(name, args); };
(async () => {
  const board = await run('hylla_kanban_board', {});
  const seeded = board.free_cards.find((c) => c.id === card);
  if (!seeded) throw new Error(`no card ${card} on the board`);
  const theirs = board.free_cards.find((c) => c.id === agents);
  if (!theirs) throw new Error(`no card ${agents} on the board`);
  step = 'notTheirs';
  out.notTheirs = await call('hylla_card_edit', { request:
    { card_id: agents, card_version: theirs.version, title: 'Taken over' } })
    .then(() => null, (e) => String(e));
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
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("data dir");
    let graph = work(data.path()).await;
    let backlog = DeclaredColumns::new(["backlog"]).expect("columns");
    // The person edits the title and text of their own card only; an
    // agent's card stays in its maker's words.
    let seeded = graph
        .create_card(
            NewCard {
                key: "realapp-board-control".into(),
                author: Author::new(hylla_work::DEVELOPER).expect("author"),
                title: TITLE.into(),
                column: "backlog".into(),
                body: "Plain text.".into(),
                to: Vec::new(),
            },
            &backlog,
        )
        .await
        .expect("seed the card");
    let agents = graph
        .create_card(
            NewCard {
                key: "realapp-agents-card".into(),
                author: Author::new("orchestrator").expect("author"),
                title: "An agent's words".into(),
                column: "backlog".into(),
                body: "Theirs.".into(),
                to: Vec::new(),
            },
            &backlog,
        )
        .await
        .expect("seed the agent's card");
    drop(graph);
    let card = seeded.id.to_string();
    let (new_column, colour) = ("checking", "mint");

    let app = RealApp::launch(&bin, data.path()).await;
    let answer = app
        .run_async_with(
            CONTROL,
            json!([card, new_column, colour, agents.id.to_string()]),
        )
        .await;
    drop(app.end().await);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let out = &answer["out"];

    let current = hylla_settings::BoardNames::new(
        hylla_settings::shipped_board_aliases().expect("shipped aliases"),
        Vec::new(),
    )
    .current("orchestrator")
    .to_owned();
    assert!(
        out["notTheirs"]
            .as_str()
            .is_some_and(|e| e.contains(&format!(
                "Only {current}, who made this card, can change its title or text"
            ))),
        "an agent's card is refused to the person, naming its maker: {out}"
    );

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
  // A yes trusts the file's folder, not the one file: the folder is on the
  // trusted-folders list, the file reads as trusted from it, and taking the
  // folder back asks about the file again.
  out.trusted = await run('hylla_attachment_trust_set', { attachmentId: id, decision: 'trusted' });
  const bytes = await run('hylla_attachment_read', { attachmentId: id, offset: 0 });
  out.text = new TextDecoder().decode(new Uint8Array(bytes));
  out.decisions = await run('hylla_file_trust_list', undefined);
  out.folders = await run('hylla_trust_list', {});
  out.inside = await run('hylla_attachment_trust', { attachmentId: id });
  out.fileRevoked = await run('hylla_file_trust_revoke', { path: out.facts.path });
  out.revoked = await run('hylla_trust_revoke', { path: out.trusted.folder });
  out.again = await run('hylla_trust_revoke', { path: out.trusted.folder });
  out.after = await run('hylla_attachment_trust', { attachmentId: id });
  out.ingest = await refused(call('hylla_ingest_start', { request: { repo: loose + '/absent',
    artifact: { artifact_id: 'realapp/absent' }, version: '0.0.1',
    artifact_type: 'code', prompt_profile: 'default', ignore: [] } }));
  done({ ok: true, out });
})().catch((e) => done({ ok: false, step, error: words(e), out }));
";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_client_commands_reach_the_stores_over_ipc() {
    let bin = wdio_bin("real_app_client_commands_reach_the_stores_over_ipc");
    let root = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("root");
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
    // The client names the old alias; the store keeps the one name it currently goes by.
    let current = hylla_settings::BoardNames::new(
        hylla_settings::shipped_board_aliases().expect("shipped aliases"),
        Vec::new(),
    )
    .current("orchestrator")
    .to_owned();
    assert_ne!(current, "orchestrator", "the shipped aliases rename it");
    assert_eq!(q["answers"][0]["to"], json!([current]), "{out}");

    assert_eq!(out["shown"]["to"], json!([current]), "{out}");
    assert_eq!(out["shown"]["comments"][0]["to"], json!([current]));
    let stale = out["staleDelete"]["err"].as_str().unwrap_or_default();
    assert_eq!(
        stale,
        "This card changed while it was being deleted (someone moved it to ready), so it is \
         still here. Nothing was lost. Delete it again.",
        "the refusal names what changed, in the person's words: {out}"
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
    // The yes trusted the folder the file lives in, and nothing for the file
    // alone: the folder is on the trusted-folders list, no per-file decision
    // is kept, and the file reads as trusted from inside that folder.
    let folder = json!(repo.display().to_string());
    assert_eq!(out["trusted"]["state"], json!("trusted"), "{out}");
    assert_eq!(out["trusted"]["folder"], folder, "{out}");
    assert_eq!(out["trusted"]["trusted_folder"], folder, "{out}");
    assert_eq!(
        out["text"],
        json!(std::fs::read_to_string(&linked).expect("linked"))
    );
    assert!(
        out["folders"]["items"]
            .as_array()
            .expect("trusted folders")
            .iter()
            .any(|d| d["path"] == folder
                && d["kind"] == json!("dir")
                && d["decision"] == json!("trusted")),
        "{out}"
    );
    assert!(
        !out["decisions"]
            .as_array()
            .expect("decisions")
            .iter()
            .any(|d| d["path"] == out["facts"]["path"]),
        "{out}"
    );
    assert_eq!(out["inside"]["state"], json!("trusted"), "{out}");
    assert_eq!(out["inside"]["trusted_folder"], folder, "{out}");
    assert_eq!(out["fileRevoked"], json!(false), "{out}");
    // Taking the folder back is the undo: once, then nothing left to take,
    // and the file is asked about again.
    assert_eq!(out["revoked"], json!(true), "{out}");
    assert_eq!(out["again"], json!(false), "{out}");
    assert_eq!(out["after"]["state"], json!("unknown"), "{out}");
    assert_eq!(out["after"]["trusted_folder"], Value::Null, "{out}");
    assert!(
        out["ingest"]["err"].is_string(),
        "an absent repo is refused: {out}"
    );
}

/// The recipient picker's sessions and their window used the careless ways:
/// windows no person means (none, negative, a fraction, past `u32`, a string,
/// null, an unknown field), ten windows set at once, a session removed that
/// does not exist, one still connected, and one removed twice at once. Each
/// answer comes back by step; a refusal is kept as its words.
const SESSIONS: &str = r"
const [fresh, live, stale, done] =
  [arguments[0], arguments[1], arguments[2], arguments[arguments.length - 1]];
const call = (name, args) => window.__TAURI_INTERNALS__.invoke(name, args);
const kept = (p) => p.then((ok) => ({ ok }), (e) => ({ err: String(e) }));
const set = (sessions) => kept(call('hylla_board_sessions_set', { sessions }));
const out = {};
(async () => {
  out.window = await call('hylla_board_sessions_get', {});
  out.before = (await call('hylla_kanban_board', {})).sessions;
  out.bad = {};
  for (const [what, days] of [['none', 0], ['negative', -1], ['fraction', 1.5],
      ['past_u32', 4294967296], ['string', '7'], ['null', null]])
    out.bad[what] = await set({ shown_days: days });
  out.bad.unknown_field = await set({ shown_days: 3, extra: 1 });
  out.afterBad = await call('hylla_board_sessions_get', {});
  out.burst = await Promise.all(
    [1, 3, 7, 14, 30, 90, 2, 5, 60, 365].map((d) => set({ shown_days: d })));
  out.afterBurst = await call('hylla_board_sessions_get', {});
  out.wide = await set({ shown_days: 36500 });
  out.widened = (await call('hylla_kanban_board', {})).sessions;
  const remove = (name) => kept(call('hylla_board_session_remove', { request: { name } }));
  out.unknown = await remove('nobody-here');
  out.connected = await remove(live);
  out.twice = await Promise.all([remove(stale), remove(stale)]);
  out.made = await call('hylla_card_create', { request:
    { key: 'sessions-before', title: 'Before relaunch', body: '', column: 'backlog', to: [fresh] } });
  out.after = (await call('hylla_kanban_board', {})).sessions;
  done({ ok: true, out });
})().catch((e) => done({ ok: false, error: typeof e === 'string' ? e : JSON.stringify(e), out }));
";

/// After the relaunch: the window, the sessions and the To list as the person
/// sees it, and a second card written.
const SESSIONS_AGAIN: &str = r"
const done = arguments[arguments.length - 1];
const call = (name, args) => window.__TAURI_INTERNALS__.invoke(name, args);
const out = {};
let step = 'start';
(async () => {
  step = 'window';
  out.window = await call('hylla_board_sessions_get', {});
  step = 'board';
  out.sessions = (await call('hylla_kanban_board', {})).sessions;
  step = 'card';
  out.made = await call('hylla_card_create', { request:
    { key: 'sessions-after', title: 'After relaunch', body: '', column: 'backlog', to: [arguments[0]] } });
  done({ ok: true, out });
})().catch((e) => done({ ok: false, step, error: typeof e === 'string' ? e : JSON.stringify(e), out }));
";

/// Opens the board's New card form and its To list, and answers the names
/// the list offers once it is open.
const PICKER: &str = r#"
const done = arguments[arguments.length - 1];
const menu = document.querySelector('[role="menu"]');
if (menu) {
  done({ ok: true, offered: [...menu.querySelectorAll('[role^="menuitem"]')].map((i) => i.textContent.trim()) });
  return;
}
const form = document.querySelector('[data-testid="kanban-new-card-form"]');
if (form) {
  const add = form.querySelector('[data-testid="composer-to-add"], [data-testid="composer-to-folded"]');
  add?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, button: 0, pointerType: 'mouse' }));
  done({ ok: false });
  return;
}
const open = document.querySelector('[data-testid="kanban-new-card-open"]');
if (open) { open.click(); done({ ok: false }); return; }
const board = document.querySelector('[data-panel-id="board"]');
if (!board) document.querySelector('aside[data-folded="true"] > button')?.click();
else if (board.getAttribute('aria-pressed') === 'false') board.click();
done({ ok: false });
"#;

fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap_or_else(|| panic!("not a list: {v}"))
        .iter()
        .map(|n| n.as_str().expect("a name").to_owned())
        .collect()
}

async fn author_id(data: &Path, node: &Value) -> Option<String> {
    let id: hylla_model::NodeId =
        serde_json::from_value(node["node_id"].clone()).expect("a node id");
    work(data)
        .await
        .node(&id)
        .await
        .expect("written")
        .author
        .id()
        .map(str::to_owned)
}

/// The recipient picker's sessions (card 28e9f4e5): the window and
/// the remove action abused over the real IPC, then the app stopped and
/// started on the same data. What was refused wrote nothing; what was kept
/// survives the relaunch; the person's kept id is the same on both sides of
/// it; and the To list the person sees afterwards offers, of the sessions the
/// window and the removals leave, only the one whose name is held now.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_board_sessions_survive_abuse_and_a_relaunch() {
    let bin = wdio_bin("real_app_board_sessions_survive_abuse_and_a_relaunch");
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("data dir");
    let (fresh, live, stale) = ("realapp-fresh", "realapp-live", "realapp-stale");
    {
        let settings_db =
            Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("utf8 path");
        let settings = hylla_settings::SettingsDb::open(&settings_db)
            .await
            .expect("settings.db");
        for (name, uuid) in [(fresh, "u-fresh"), (live, "u-live")] {
            settings
                .board_identity_bind(name, uuid)
                .await
                .expect("bind");
        }
        // Last connected long before any window short of decades.
        settings
            .setting_set(
                &format!("{}{stale}", hylla_settings::BOARD_IDENTITY_KEY_PREFIX),
                &json!({"uuid": "u-stale", "bound_at": "2020-01-01T00:00:00Z",
                        "last_seen": "2020-01-01T00:00:00Z"}),
            )
            .await
            .expect("an old session");
    }
    // Held for the whole run, as a live `hylla serve` holds its name.
    let _connected = hylla_settings::claim_board_name(&data.path().join("board-sessions"), live)
        .expect("hold the live session's name");

    let app = RealApp::launch(&bin, data.path()).await;
    let answer = app
        .run_async_with(SESSIONS, json!([fresh, live, stale]))
        .await;
    drop(app.end().await);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let out = &answer["out"];

    assert_eq!(
        out["window"],
        json!({"shown_days": 7}),
        "the shipped window"
    );
    assert_eq!(names(&out["before"]), [fresh, live], "{out}");
    for (what, refused) in out["bad"].as_object().expect("bad windows") {
        assert!(
            refused["err"].is_string(),
            "a window of {what} is refused: {out}"
        );
    }
    assert_eq!(out["afterBad"], json!({"shown_days": 7}), "nothing written");
    let burst: Vec<&Value> = out["burst"]
        .as_array()
        .expect("burst")
        .iter()
        .map(|r| &r["ok"]["shown_days"])
        .collect();
    assert!(burst.iter().all(|d| d.is_u64()), "every set landed: {out}");
    assert!(
        burst.contains(&&out["afterBurst"]["shown_days"]),
        "the window kept is one that was set: {out}"
    );
    assert_eq!(out["wide"]["ok"], json!({"shown_days": 36500}), "{out}");
    assert_eq!(names(&out["widened"]), [fresh, live, stale], "{out}");
    assert!(
        out["unknown"]["err"]
            .as_str()
            .is_some_and(|e| e.contains("nobody-here")),
        "{out}"
    );
    assert!(
        out["connected"]["err"]
            .as_str()
            .is_some_and(|e| e.contains(live) && e.contains("connected")),
        "a connected session stays: {out}"
    );
    let twice = out["twice"].as_array().expect("twice");
    let removed = twice.iter().filter(|r| r["ok"].is_object()).count();
    let refused = twice.iter().filter(|r| r["err"].is_string()).count();
    assert_eq!(
        (removed, refused),
        (1, 1),
        "one removal lands, the other is told it is gone: {out}"
    );
    assert_eq!(names(&out["after"]), [fresh, live], "{out}");
    let person = author_id(data.path(), &out["made"])
        .await
        .expect("the person's card stores the person's id");

    // Stopped and started again on the same data.
    let app = RealApp::launch(&bin, data.path()).await;
    let again = app.run_async_with(SESSIONS_AGAIN, json!([fresh])).await;
    assert_eq!(again["ok"], json!(true), "{again}");
    let picker = app
        .until_ok(
            "the New card form's To list open",
            std::time::Duration::from_secs(60),
            PICKER,
        )
        .await;
    if let Ok(dir) = std::env::var(real_app::SHOT_DIR_ENV) {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        app.screenshot(&std::path::PathBuf::from(dir).join("sessions-relaunched-picker.png"))
            .await;
    }
    drop(app.end().await);
    let again = &again["out"];
    assert_eq!(again["window"], json!({"shown_days": 36500}), "{again}");
    assert_eq!(names(&again["sessions"]), [fresh, live], "{again}");
    let offered = names(&picker["offered"]);
    assert!(
        offered.iter().any(|n| n == live),
        "the To list offers the session whose name is held: {offered:?}"
    );
    // Bound and within the window, so the person may still remove it, but
    // nothing holds its name now.
    assert!(
        !offered.iter().any(|n| n == fresh),
        "a session no one holds now is not offered: {offered:?}"
    );
    assert!(
        !offered.iter().any(|n| n == stale),
        "the removed session is not offered: {offered:?}"
    );
    assert_eq!(
        author_id(data.path(), &again["made"]).await,
        Some(person),
        "the person writes under the same id after the relaunch"
    );
    let settings_db =
        Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("utf8 path");
    let settings = hylla_settings::SettingsDb::open(&settings_db)
        .await
        .expect("settings.db");
    let kept: Vec<(String, String)> = settings
        .board_identities()
        .await
        .expect("identities")
        .into_iter()
        .map(|i| (i.name, i.uuid))
        .collect();
    assert_eq!(
        kept,
        [
            (fresh.to_owned(), "u-fresh".to_owned()),
            (live.to_owned(), "u-live".to_owned())
        ],
        "the sessions left keep their ids"
    );
}

/// The board read's two name lists: whom the pickers offer, and the sessions
/// the person may remove.
const PEOPLE: &str = r"
const done = arguments[arguments.length - 1];
window.__TAURI_INTERNALS__.invoke('hylla_kanban_board', {})
  .then((b) => done({ ok: true, participants: b.participants, sessions: b.sessions }),
    (e) => done({ ok: false, error: typeof e === 'string' ? e : JSON.stringify(e) }));
";

/// Reads the open To list (`PICKER`) until `wanted` holds for the names it
/// offers, and answers them. The list follows the board's mark, so it changes
/// while the app runs. A list that opened and never changed is a wrong value,
/// not a slow one.
async fn offered_until(
    app: &RealApp,
    what: &str,
    wanted: impl Fn(&[String]) -> bool,
) -> Vec<String> {
    let within = std::time::Duration::from_secs(30);
    let deadline = std::time::Instant::now() + within;
    loop {
        let seen = app.run_async(PICKER).await;
        let open = seen["ok"] == json!(true);
        if open {
            let offered = names(&seen["offered"]);
            if wanted(offered.as_slice()) {
                return offered;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what}: not within {within:?}; the To list offers {offered:?}"
            );
        } else if std::time::Instant::now() >= deadline {
            real_app::until_ok_expired(
                &format!("the New card form's To list open: not within {within:?}"),
                &seen,
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// The To list offers a session only while an agent holds its name: offered
/// while its board-name lock is held, gone once the hold ends, and back when
/// the name is taken again, all in one run of the app with its list open. The
/// person may remove the session the whole time.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_to_list_offers_a_session_only_while_its_name_is_held() {
    let bin = wdio_bin("real_app_to_list_offers_a_session_only_while_its_name_is_held");
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("data dir");
    let name = "realapp-held";
    {
        let settings_db =
            Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("utf8 path");
        hylla_settings::SettingsDb::open(&settings_db)
            .await
            .expect("settings.db")
            .board_identity_bind(name, "u-held")
            .await
            .expect("bind");
    }
    let locks = data.path().join("board-sessions");
    // As a live `hylla serve` holds its name.
    let held = hylla_settings::claim_board_name(&locks, name).expect("hold the name");

    let app = RealApp::launch(&bin, data.path()).await;
    app.until_ok(
        "the New card form's To list open",
        std::time::Duration::from_secs(60),
        PICKER,
    )
    .await;
    // The list may open before the first board read lands.
    offered_until(&app, "a held name is offered", |o| {
        o.iter().any(|n| n == name)
    })
    .await;

    drop(held);
    offered_until(&app, "the To list drops the name once its hold ends", |o| {
        !o.iter().any(|n| n == name)
    })
    .await;
    let people = app.run_async(PEOPLE).await;
    assert_eq!(people["ok"], json!(true), "{people}");
    assert!(
        !names(&people["participants"]).iter().any(|n| n == name),
        "the board read offers it no more: {people}"
    );
    assert_eq!(
        names(&people["sessions"]),
        [name],
        "the person may still remove it: {people}"
    );

    let again = hylla_settings::claim_board_name(&locks, name).expect("take the name again");
    let back = offered_until(&app, "the To list offers the name again", |o| {
        o.iter().any(|n| n == name)
    })
    .await;
    if let Ok(dir) = std::env::var(real_app::SHOT_DIR_ENV) {
        app.screenshot(&std::path::PathBuf::from(dir).join("held-name-back-in-picker.png"))
            .await;
    }
    drop(app.end().await);
    drop(again);
    assert_eq!(
        back.iter().filter(|n| *n == name).count(),
        1,
        "offered once: {back:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_removes_a_stored_session_only_after_its_name_is_released() {
    let bin = wdio_bin("real_app_removes_a_stored_session_only_after_its_name_is_released");
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("data dir");
    let shots = std::env::var_os(real_app::SHOT_DIR_ENV)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| data.path().to_owned());
    let name = "realapp-removal";
    let other = "realapp-kept";
    {
        let path = Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("utf8 path");
        let settings = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("settings");
        for (n, id) in [(name, "u-removal"), (other, "u-kept")] {
            settings.board_identity_bind(n, id).await.expect("bind");
        }
    }
    let locks = data.path().join("board-sessions");
    let held = hylla_settings::claim_board_name(&locks, name).expect("hold the name");
    let app = RealApp::launch(&bin, data.path()).await;
    let within = std::time::Duration::from_secs(30);
    app.until_ok(
        "open the To list",
        std::time::Duration::from_secs(60),
        PICKER,
    )
    .await;
    offered_until(&app, "held name offered", |o| o.iter().any(|n| n == name)).await;
    drop(held);
    offered_until(&app, "released name not offered", |o| {
        !o.iter().any(|n| n == name)
    })
    .await;
    let stored = app.run_async(PEOPLE).await;
    assert!(
        names(&stored["sessions"]).iter().any(|n| n == name),
        "{stored}"
    );

    // Hit-test the visible control before activation. Never click through an overlay.
    async fn control(app: &RealApp, selector: &str, click: bool) {
        let script = format!(
            r#"
          const done = arguments[arguments.length - 1];
          const el = document.querySelector({selector});
          const r = el?.getBoundingClientRect();
          const hit = r && document.elementFromPoint(r.x + r.width/2, r.y + r.height/2);
          const ok = !!(hit && el.contains(hit) && el.checkVisibility({{checkOpacity:true, checkVisibilityCSS:true}}));
          if (ok && {click}) el.click();
          done({{ok}});"#,
            selector = json!(selector)
        );
        app.until_ok(selector, std::time::Duration::from_secs(30), &script)
            .await;
    }
    let manage = "[role=menu] [data-session-remove-open]";
    let row = format!("[role=menu] [aria-label='Take {name} off the list']");
    control(&app, manage, true).await;
    control(&app, &row, false).await;
    app.screenshot(&shots.join("native-removal-row.png")).await;
    let reclaimed = hylla_settings::claim_board_name(&locks, name).expect("reclaim the name");
    control(&app, &row, true).await;

    async fn notice(app: &RealApp, role: &str, text: &str) {
        let script = format!(
            r#"
          const done = arguments[arguments.length - 1];
          const nodes = [...document.querySelectorAll('[data-testid="kanban-new-card-form"] [role="{role}"]')];
          done({{ok: nodes.some(n => {{
            const r = n.getBoundingClientRect();
            const hit = document.elementFromPoint(r.x + r.width/2, r.y + r.height/2);
            return hit && n.contains(hit) && n.innerText.trim() === {text} && n.checkVisibility({{checkOpacity:true, checkVisibilityCSS:true}});
          }}),
                 seen: nodes.map(n => n.innerText)}});"#,
            text = json!(text)
        );
        app.until_ok(text, std::time::Duration::from_secs(30), &script)
            .await;
    }
    notice(
        &app,
        "alert",
        &format!("{name} is connected now, so it stays on the list. Close that session first."),
    )
    .await;
    let retained = app.run_async(PEOPLE).await;
    assert!(
        names(&retained["sessions"]).iter().any(|n| n == name),
        "{retained}"
    );
    app.screenshot(&shots.join("native-removal-refusal.png"))
        .await;
    drop(reclaimed);
    app.until_ok("reopen the To list", within, PICKER).await;
    control(&app, manage, true).await;
    control(&app, &row, true).await;
    notice(
        &app,
        "status",
        &format!("Took {name} off the list. It comes back when it connects again."),
    )
    .await;

    assert_eq!(app.run("document.documentElement.dataset.beforeRemovalReload = 'yes'; setTimeout(() => location.reload(), 0); return true;").await, json!(true));
    app.until_ok("a new board document", within, "arguments[arguments.length-1]({ok: !document.documentElement.dataset.beforeRemovalReload && document.readyState === 'complete'});").await;
    let after = app.run_async(PEOPLE).await;
    assert_eq!(names(&after["sessions"]), [other], "{after}");
    app.until_ok("open the reloaded To list", within, PICKER)
        .await;
    control(&app, manage, true).await;
    control(
        &app,
        &format!("[role=menu] [aria-label='Take {other} off the list']"),
        false,
    )
    .await;
    assert_eq!(
        app.run(&format!(
            "return document.querySelector({}) === null;",
            json!(row)
        ))
        .await,
        json!(true)
    );
    drop(app.end().await);
}

/// The concept-link thresholds row driven the way the Settings panel's Tauri
/// arm sends it (`client.ts`: `hylla_concept_analogy_policy_get`, and `_set`
/// with `{ policy, expected }`), then the careless ways: scores outside 0 to
/// 1, a score sent as text, a zero or past-`u32` budget, a blank, padded or
/// tab-holding model id, an unknown field, no budget, no policy at all, no
/// row named as read, and ten rows set at once from one read. Each answer
/// comes back by step; a refusal is kept as its words and its fields.
const THRESHOLDS: &str = r"
const done = arguments[arguments.length - 1];
const call = (name, args) => window.__TAURI_INTERNALS__.invoke(name, args);
const kept = (p) => p.then((ok) => ({ ok }), (e) => ({ err: e }));
const set = (policy, expected) =>
  kept(call('hylla_concept_analogy_policy_set', { policy, expected }));
const row = (embed, judge, budget) => ({ thresholds: { 'realapp-model': { embed, judge } }, budget });
const out = {};
(async () => {
  out.before = await call('hylla_concept_analogy_policy_get', {});
  out.stored = await set(row(0.25, 0.75, 4), null);
  out.read = await call('hylla_concept_analogy_policy_get', {});
  out.bad = {};
  for (const [what, policy] of [
    ['embed_above_1', row(1.5, 0.75, 4)],
    ['judge_below_0', row(0.25, -0.1, 4)],
    ['score_as_text', row('0.5', 0.75, 4)],
    ['zero_budget', row(0.25, 0.75, 0)],
    ['budget_past_u32', row(0.25, 0.75, 4294967296)],
    ['fraction_budget', row(0.25, 0.75, 1.5)],
    ['blank_model', { thresholds: { '': { embed: 0.1, judge: 0.1 } }, budget: 4 }],
    ['padded_model', { thresholds: { ' m': { embed: 0.1, judge: 0.1 } }, budget: 4 }],
    ['tab_in_model', { thresholds: { 'm\tx': { embed: 0.1, judge: 0.1 } }, budget: 4 }],
    ['unknown_field', { ...row(0.25, 0.75, 4), judge_agent_type: 'j' }],
    ['no_budget', { thresholds: {} }],
    ['null', null],
  ]) out.bad[what] = await set(policy, out.read);
  out.bad.no_read_named = await kept(
    call('hylla_concept_analogy_policy_set', { policy: row(0.5, 0.5, 4) }));
  out.bad.stale_read = await set(row(0.5, 0.5, 4), null);
  out.afterBad = await call('hylla_concept_analogy_policy_get', {});
  out.burst = await Promise.all(
    [1, 2, 3, 5, 8, 13, 21, 34, 55, 89].map((b) => set(row(0.5, 0.5, b), out.read)));
  out.afterBurst = await call('hylla_concept_analogy_policy_get', {});
  done({ ok: true, out });
})().catch((e) => done({ ok: false, error: typeof e === 'string' ? e : JSON.stringify(e), out }));
";

/// The thresholds row over the real IPC: absent until set, the row set is the
/// row read back and the row the corpus linker reads from settings.db, every
/// careless value refused with nothing written, ten writes from one read
/// leaving exactly one landed and nine refused as changed elsewhere, and the
/// kept row the same after the app is stopped and started again on the same
/// data.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_concept_thresholds_reach_the_settings_row_over_ipc() {
    let bin = wdio_bin("real_app_concept_thresholds_reach_the_settings_row_over_ipc");
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("data dir");
    let app = RealApp::launch(&bin, data.path()).await;
    let answer = app.run_async_with(THRESHOLDS, json!([])).await;
    drop(app.end().await);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let out = &answer["out"];

    let declared =
        json!({"thresholds": {"realapp-model": {"embed": 0.25, "judge": 0.75}}, "budget": 4});
    assert_eq!(
        out["before"],
        Value::Null,
        "Hylla ships no thresholds: {out}"
    );
    assert_eq!(out["stored"]["ok"], declared, "{out}");
    assert_eq!(out["read"], declared, "{out}");
    // A refusal's words, whether it crossed as a string or as a body.
    let words = |refused: &Value| {
        refused["err"]["error"]
            .as_str()
            .or(refused["err"].as_str())
            .map(str::to_owned)
    };
    for (what, refused) in out["bad"].as_object().expect("bad rows") {
        assert!(words(refused).is_some(), "{what} is refused: {out}");
    }
    assert!(
        words(&out["bad"]["embed_above_1"])
            .is_some_and(|e| e.contains("embed") && e.contains("from 0 to 1")),
        "the refusal names the field and the range: {out}"
    );
    assert!(
        words(&out["bad"]["tab_in_model"]).is_some_and(|e| e.contains("control character")),
        "{out}"
    );
    assert_eq!(
        out["bad"]["stale_read"]["err"]["changed_elsewhere"],
        json!(true),
        "a write on an older read says so by field: {out}"
    );
    assert_eq!(out["afterBad"], declared, "nothing refused was written");
    let burst = out["burst"].as_array().expect("burst");
    let landed: Vec<&Value> = burst.iter().filter_map(|r| r.get("ok")).collect();
    assert_eq!(
        landed.len(),
        1,
        "exactly one write from one read lands: {out}"
    );
    for refused in burst.iter().filter(|r| r.get("ok").is_none()) {
        assert_eq!(
            refused["err"]["changed_elsewhere"],
            json!(true),
            "every other is refused, visibly: {out}"
        );
    }
    assert_eq!(
        landed[0], &out["afterBurst"],
        "the row kept is the one that landed: {out}"
    );

    // The row the linker reads, through a separate handle on the same file.
    let settings_db =
        Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("utf8 path");
    let linker_row = hylla_settings::SettingsDb::open(&settings_db)
        .await
        .expect("settings.db")
        .concept_analogy_policy()
        .await
        .expect("a readable row")
        .expect("declared");
    assert_eq!(
        serde_json::to_value(&linker_row).expect("serializes"),
        out["afterBurst"],
        "{out}"
    );

    // Stopped and started again on the same data.
    let app = RealApp::launch(&bin, data.path()).await;
    let again = app
        .run_async_with(
            r"
const done = arguments[arguments.length - 1];
window.__TAURI_INTERNALS__.invoke('hylla_concept_analogy_policy_get', {})
  .then((row) => done({ ok: true, row }), (e) => done({ ok: false, error: String(e) }));
",
            json!([]),
        )
        .await;
    drop(app.end().await);
    assert_eq!(again["ok"], json!(true), "{again}");
    assert_eq!(again["row"], out["afterBurst"], "kept across the relaunch");
}
