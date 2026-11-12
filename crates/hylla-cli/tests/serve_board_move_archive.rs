//! Integration test: through the real binary, the orchestrator moves a card
//! between declared columns, archives, unarchives and deletes it, and creates a
//! card under a parent. A card-pinned agent serve reaches none of the board
//! writes, not even for its own card, and is never offered one.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

mod person;
mod settings_approval;
mod settings_rows;

const ORCH: &str = "orchestrator";
const BOARD_STATE_WRITES: [&str; 10] = [
    "hylla_card_move",
    "hylla_card_archive",
    "hylla_card_unarchive",
    "hylla_card_delete",
    "hylla_card_pin",
    "hylla_card_edit",
    "hylla_card_patch",
    "hylla_card_style",
    "hylla_card_reparent",
    "hylla_board_column_change",
];

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

/// A data root declared through `hylla settings set` alone.
fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    // No call here embeds, so nothing is declared: the board serves without.
    Env {
        _dir: dir,
        data_dir,
    }
}

/// One serve session running `calls` in order; returns each response.
fn serve(data_dir: &Path, pin: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = settings_rows::hylla(data_dir)
        .arg("serve")
        .args(pin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "board-move-archive-test", "version": "0.1.0"}}})
        )
        .expect("initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("initialized");
        for (i, (name, args)) in calls.iter().enumerate() {
            let method = if *name == "tools/list" {
                json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/list", "params": {}})
            } else {
                json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call",
                    "params": {"name": name, "arguments": args}})
            };
            writeln!(stdin, "{method}").expect("call");
        }
    }
    let output = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    (0..calls.len())
        .map(|i| {
            stdout
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v.get("id") == Some(&json!(i + 2)))
                .unwrap_or_else(|| {
                    panic!(
                        "no answer to call {i}; stderr: {}",
                        String::from_utf8_lossy(&output.stderr)
                    )
                })
        })
        .collect()
}

/// One call on its own unpinned serve, which must succeed.
fn ok(data_dir: &Path, name: &str, args: Value) -> Value {
    let response = serve(data_dir, &[], &[(name, args)]).remove(0);
    assert!(response.get("error").is_none(), "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

fn refused(response: &Value, code: &str) {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused with {code}: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!(code), "{error}");
}

fn board(data_dir: &Path, include_archived: bool) -> Vec<Value> {
    ok(
        data_dir,
        "hylla_board_get",
        json!({"include_archived": include_archived}),
    )["cards"]
        .as_array()
        .expect("cards")
        .clone()
}

fn card<'a>(cards: &'a [Value], key: &str) -> Option<&'a Value> {
    cards.iter().find(|c| c["card_id"] == json!(key))
}

/// `hylla_card_delete` arguments naming the card and its thread as a board
/// read returns them now.
fn delete_args(data_dir: &Path, key: &str) -> Value {
    let cards = board(data_dir, true);
    let read = card(&cards, key).unwrap_or_else(|| panic!("{key} on the board"));
    let ids = |field: &str| {
        read[field]
            .as_array()
            .expect("thread entries")
            .iter()
            .map(|entry| entry["node_id"].clone())
            .collect::<Vec<_>>()
    };
    let mut thread = ids("comments");
    thread.extend(ids("outcomes"));
    for question in read["questions"].as_array().expect("questions") {
        thread.push(question["node_id"].clone());
        for answer in question["answers"].as_array().expect("answers") {
            thread.push(answer["node_id"].clone());
        }
    }
    json!({"card_key": key, "version": read["version"], "thread": thread})
}

fn create(data_dir: &Path, key: &str, parent: Option<&str>) -> Value {
    let mut args = json!({
        "card_id": key, "author": ORCH, "column": "backlog", "title": key, "body": "b",
    });
    if let Some(parent) = parent {
        args["parent_card_id"] = json!(parent);
    }
    ok(data_dir, "hylla_card_create", args)
}

#[tokio::test(flavor = "multi_thread")]
async fn move_replies_distinguish_the_actor_from_the_card_version_writer() {
    for (writer, mover) in [(ORCH, "planner"), ("planner", ORCH)] {
        let env = env();
        for key in ["target", "peer"] {
            ok(
                &env.data_dir,
                "hylla_card_create",
                json!({
                    "card_id": key, "author": writer, "column": "backlog",
                    "title": key, "body": "b"
                }),
            );
        }
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("defaults"),
        );
        cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            env.data_dir.to_str().expect("utf8").to_owned(),
        ))));
        let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("dirs");
        let work = hylla_work::WorkGraph::open(&dirs, &cascade)
            .await
            .expect("work.db");
        let id = work
            .id_for(hylla_work::WorkNodeKind::Card, "target")
            .expect("id");
        let mut version = work.node(&id).await.expect("card").uuid;
        let mut version_writer = writer;
        for (column, position, changed, versions) in [
            ("backlog", Some(0), true, false),
            ("backlog", Some(0), false, false),
            ("ready", None, true, true),
            ("backlog", Some(1), true, true),
            ("backlog", Some(0), true, false),
            ("backlog", Some(0), false, false),
            ("backlog", None, false, false),
        ] {
            let before = work.head().await.expect("before");
            let out = ok(
                &env.data_dir,
                "hylla_card_move",
                json!({
                    "card_key": "target", "author": mover, "column": column, "position": position
                }),
            );
            assert_eq!(out["actor"], json!(mover), "{out}");
            assert_eq!(out["changed"], json!(changed), "{out}");
            let head = work.head().await.expect("after");
            let card = head.node(&id).expect("card");
            assert_eq!(out["author"], json!(card.author.as_str()), "{out}");
            assert_eq!(out["version"], json!(card.uuid.to_string()), "{out}");
            if versions {
                version_writer = mover;
            }
            assert_eq!(card.author.as_str(), version_writer);
            assert_eq!(
                card.uuid != version,
                versions,
                "only a column change versions the card"
            );
            version = card.uuid;
            if !changed {
                assert_eq!(before.at(), head.at(), "a true no-op writes no work rows");
            }
            let settings = hylla_settings::SettingsDb::open(&dirs.settings_db.path)
                .await
                .expect("settings.db");
            let names = settings.board_names().await.expect("names");
            let mover = names.current(mover);
            let stored_writer = names.current(version_writer);
            let mover_id = match settings.board_identity(mover).await.expect("identity") {
                Some(identity) => identity.uuid,
                None => settings
                    .setting_get(&format!(
                        "{}{mover}",
                        hylla_settings::BOARD_AUTHOR_KEY_PREFIX
                    ))
                    .await
                    .expect("read mover")
                    .expect("registered mover")
                    .value["uuid"]
                    .as_str()
                    .expect("mover uuid")
                    .to_owned(),
            };
            let author_id = mover_id.as_str();
            let writer_id = match settings
                .board_identity(stored_writer)
                .await
                .expect("identity")
            {
                Some(identity) => identity.uuid,
                None => settings
                    .setting_get(&format!(
                        "{}{stored_writer}",
                        hylla_settings::BOARD_AUTHOR_KEY_PREFIX
                    ))
                    .await
                    .expect("read writer")
                    .expect("registered writer")
                    .value["uuid"]
                    .as_str()
                    .expect("writer uuid")
                    .to_owned(),
            };
            assert_eq!(card.author.id(), Some(writer_id.as_str()));
            let lines: Vec<_> = head
                .sources_into(&id, hylla_work::WorkEdgeKind::On)
                .into_iter()
                .map(|id| head.node(&id).expect("entry"))
                .filter(|n| n.change.is_some())
                .collect();
            for line in lines {
                assert_eq!(
                    (names.current(line.author.as_str()), line.author.id()),
                    (mover, Some(author_id))
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn archived_same_column_moves_ignore_positions_without_writes() {
    let env = env();
    create(&env.data_dir, "archived", None);
    create(&env.data_dir, "peer", None);
    let archived = ok(
        &env.data_dir,
        "hylla_card_archive",
        json!({"card_key": "archived", "author": ORCH}),
    );
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).expect("defaults"),
    );
    cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        env.data_dir.to_str().expect("utf8").to_owned(),
    ))));
    let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("dirs");
    let work = hylla_work::WorkGraph::open(&dirs, &cascade)
        .await
        .expect("work.db");
    let before = work.high_water().await.expect("before");
    let stored = board(&env.data_dir, true);
    for position in [None, Some(0), Some(1), Some(999)] {
        let out = ok(
            &env.data_dir,
            "hylla_card_move",
            json!({"card_key": "archived", "author": "planner",
                "column": "backlog", "position": position}),
        );
        assert_eq!(out["actor"], json!("planner"), "{out}");
        assert_eq!(out["changed"], json!(false), "{out}");
        assert_eq!(out["author"], archived["author"], "{out}");
        assert_eq!(out["version"], archived["version"], "{out}");
        assert_eq!(out["archived"], json!(true), "{out}");
        assert_eq!(work.high_water().await.expect("after"), before);
        assert_eq!(board(&env.data_dir, true), stored);
    }
}

/// `tool`'s listed description is its generated doc; a tool that takes a
/// column adds the person's columns as they are now (DL-574 item 5), and
/// nothing else.
fn assert_generated_doc(name: &str, tool: &Value) {
    let spec = hylla_mcp::registry::find(name).expect("registered");
    let listed = tool["description"].as_str().expect("description");
    if !hylla_mcp::board_columns::COLUMN_TOOLS.contains(&name) {
        assert_eq!(listed, spec.summary, "{name}");
        return;
    }
    let rest = listed
        .strip_prefix(spec.summary)
        .unwrap_or_else(|| panic!("{name} does not lead with its doc: {listed}"));
    assert!(
        rest.starts_with(" The person's columns now, in order: Backlog (backlog),")
            && rest.ends_with(" This list is read again whenever the columns change."),
        "{name}: {rest}"
    );
}

#[test]
fn the_board_writes_are_listed_with_their_generated_docs() {
    let env = env();
    let listed = serve(&env.data_dir, &[], &[("tools/list", json!({}))]).remove(0);
    let tools = listed["result"]["tools"].as_array().expect("tools");
    for name in BOARD_STATE_WRITES {
        let tool = tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name} not listed"));
        assert_generated_doc(name, tool);
        if name == "hylla_card_move" {
            let schema = &tool["outputSchema"];
            for field in ["actor", "changed", "author", "version"] {
                assert!(
                    schema["required"]
                        .as_array()
                        .expect("required")
                        .contains(&json!(field)),
                    "{schema}"
                );
            }
            assert_eq!(schema["properties"]["actor"]["type"], json!("string"));
            assert_eq!(schema["properties"]["changed"]["type"], json!("boolean"));
        }
        let props = tool["inputSchema"]["properties"]
            .as_object()
            .expect("props");
        assert!(
            !props.contains_key("card_id"),
            "{name} declares no card_id, so a lagom ceiling keeps it with no card pin"
        );
        // A column change is the board's, not a card's.
        assert!(
            props.contains_key("card_key") || name == "hylla_board_column_change",
            "{name} names its card card_key"
        );
    }
}

#[test]
fn generated_batch_schema_requires_move_metadata_but_keeps_archive_compatible() {
    let env = env();
    create(&env.data_dir, "schema-card", None);
    let listed = serve(&env.data_dir, &[], &[("tools/list", json!({}))]).remove(0);
    let tool = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == json!("hylla_board_batch"))
        .expect("batch listed");
    let schema = &tool["outputSchema"];
    let resolve = |node: &Value| {
        if let Some(reference) = node["$ref"].as_str() {
            schema
                .pointer(reference.strip_prefix('#').expect("local ref"))
                .expect("schema reference")
                .clone()
        } else {
            node.clone()
        }
    };
    let outcome = resolve(&schema["properties"]["items"]["items"]);
    let result = resolve(&outcome["properties"]["result"]);
    let arms: Vec<Value> = result["anyOf"]
        .as_array()
        .expect("untagged result alternatives")
        .iter()
        .map(resolve)
        .flat_map(|arm| {
            if let Some(nested) = arm["anyOf"].as_array() {
                nested.iter().map(resolve).collect::<Vec<_>>()
            } else {
                vec![arm]
            }
        })
        .collect();
    let move_arm = arms
        .iter()
        .find(|arm| arm["properties"].get("actor").is_some())
        .unwrap_or_else(|| panic!("move result arm: {arms:?}"));
    for field in ["actor", "changed", "author", "version"] {
        assert!(
            move_arm["required"]
                .as_array()
                .expect("required")
                .contains(&json!(field)),
            "{move_arm}"
        );
    }
    assert_eq!(move_arm["properties"]["actor"]["type"], json!("string"));
    assert_eq!(move_arm["properties"]["changed"]["type"], json!("boolean"));
    let archive_arm = arms
        .iter()
        .find(|arm| {
            arm["properties"].get("archived").is_some() && arm["properties"].get("actor").is_none()
        })
        .expect("archive retains its state result arm");
    let out = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [{"op": "archive", "card_key": "schema-card"}]}),
    );
    let archived = &out["items"][0]["result"];
    assert_eq!(out["items"][0]["status"], json!("landed"));
    assert_eq!(archived["archived"], json!(true));
    assert!(archived.get("actor").is_none());
    assert!(archived.get("changed").is_none());
    for field in archive_arm["required"].as_array().expect("required") {
        let field = field.as_str().expect("field name");
        assert!(archived.get(field).is_some(), "missing {field}: {out}");
    }
}

#[test]
fn a_card_moves_only_to_a_declared_column() {
    let env = env();
    create(&env.data_dir, "mv", None);
    let moved = ok(
        &env.data_dir,
        "hylla_card_move",
        json!({"card_key": "mv", "author": ORCH, "column": "ready"}),
    );
    assert_eq!(moved["column"], json!("ready"), "{moved}");
    assert_eq!(moved["archived"], json!(false), "{moved}");

    let bad = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_move",
            json!({"card_key": "mv", "author": ORCH, "column": "nowhere"}),
        )],
    );
    refused(&bad[0], "column-undeclared");
    let missing = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_move",
            json!({"card_key": "ghost", "author": ORCH, "column": "ready"}),
        )],
    );
    refused(&missing[0], "card-not-found");
    let cards = board(&env.data_dir, false);
    assert_eq!(
        card(&cards, "mv").expect("mv")["column"],
        json!("ready"),
        "a refused move writes nothing"
    );
}

#[test]
fn archive_hides_a_card_keeps_its_thread_and_unarchive_brings_it_back() {
    let env = env();
    create(&env.data_dir, "old", None);
    ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "old", "author": ORCH, "title": "Still needed?", "body": "b"}),
    );
    let archived = ok(
        &env.data_dir,
        "hylla_card_archive",
        json!({"card_key": "old", "author": ORCH}),
    );
    assert_eq!(archived["archived"], json!(true), "{archived}");

    assert!(
        card(&board(&env.data_dir, false), "old").is_none(),
        "default read hides it"
    );
    let all = board(&env.data_dir, true);
    let kept = card(&all, "old").expect("still stored");
    assert_eq!(kept["archived"], json!(true), "{kept}");
    assert_eq!(
        kept["questions"][0]["title"],
        json!("Still needed?"),
        "{kept}"
    );

    let back = ok(
        &env.data_dir,
        "hylla_card_unarchive",
        json!({"card_key": "old", "author": ORCH}),
    );
    assert_eq!(back["archived"], json!(false), "{back}");
    let restored = board(&env.data_dir, false);
    assert_eq!(
        card(&restored, "old").expect("back")["archived"],
        json!(false)
    );
}

#[test]
fn delete_takes_a_card_and_its_thread_off_every_board_read() {
    let env = env();
    create(&env.data_dir, "gone", None);
    create(&env.data_dir, "stays", None);
    ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "gone", "author": ORCH, "title": "Still needed?", "body": "b"}),
    );
    let read = delete_args(&env.data_dir, "gone");
    let unread = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_delete",
            json!({"card_key": "gone", "version": read["version"], "thread": []}),
        )],
    );
    refused(&unread[0], "thread-not-as-read");
    let deleted = ok(&env.data_dir, "hylla_card_delete", read.clone());
    assert_eq!(deleted["card_id"], json!("gone"), "{deleted}");
    assert_eq!(
        deleted["nodes_closed"].as_array().map(Vec::len),
        Some(2),
        "the card and its question: {deleted}"
    );

    let all = board(&env.data_dir, true);
    assert!(
        card(&all, "gone").is_none(),
        "gone from every read: {all:?}"
    );
    assert!(card(&all, "stays").is_some(), "the other card stays");

    let again = serve(&env.data_dir, &[], &[("hylla_card_delete", read)]);
    refused(&again[0], "card-not-found");
}

#[test]
fn delete_refuses_a_parent_with_a_child_and_writes_nothing() {
    let env = env();
    create(&env.data_dir, "decision", None);
    create(&env.data_dir, "lane", Some("decision"));
    let refusal = serve(
        &env.data_dir,
        &[],
        &[("hylla_card_delete", delete_args(&env.data_dir, "decision"))],
    );
    refused(&refusal[0], "still-referenced");
    let cards = board(&env.data_dir, false);
    assert!(
        card(&cards, "decision").is_some(),
        "a refusal closes nothing"
    );
    assert_eq!(
        card(&cards, "lane").expect("lane")["parent_card_id"],
        json!("decision")
    );
}

#[test]
fn a_card_names_its_parent_and_an_unknown_parent_is_refused() {
    let env = env();
    create(&env.data_dir, "decision", None);
    create(&env.data_dir, "lane", Some("decision"));
    let cards = board(&env.data_dir, false);
    assert_eq!(
        card(&cards, "lane").expect("lane")["parent_card_id"],
        json!("decision")
    );
    assert!(card(&cards, "decision").expect("decision")["parent_card_id"].is_null());

    let orphan = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_create",
            json!({"card_id": "orphan", "author": ORCH, "column": "backlog",
                "title": "t", "body": "b", "parent_card_id": "nobody"}),
        )],
    );
    refused(&orphan[0], "parent-not-found");
    assert!(
        card(&board(&env.data_dir, true), "orphan").is_none(),
        "writes nothing"
    );
}

#[test]
fn a_card_pinned_agent_cannot_move_archive_or_delete_even_its_own_card() {
    let env = env();
    create(&env.data_dir, "mine", None);
    let delete = delete_args(&env.data_dir, "mine");
    let pinned = serve(
        &env.data_dir,
        &["--card-id", "mine", "--agent-id", "builder"],
        &[
            (
                "hylla_card_archive",
                json!({"card_key": "mine", "author": "builder"}),
            ),
            (
                "hylla_card_move",
                json!({"card_key": "mine", "author": "builder", "column": "done"}),
            ),
            (
                "hylla_card_unarchive",
                json!({"card_key": "mine", "author": "builder"}),
            ),
            ("hylla_card_delete", delete),
            (
                "hylla_card_reparent",
                json!({"card_key": "mine", "author": "builder", "parent_card_key": ""}),
            ),
        ],
    );
    for response in &pinned {
        refused(response, "board-write-forbidden");
    }
    let cards = board(&env.data_dir, true);
    let mine = card(&cards, "mine").expect("mine");
    assert_eq!(mine["archived"], json!(false), "{mine}");
    assert_eq!(mine["column"], json!("backlog"), "{mine}");
}

#[test]
fn a_card_pinned_serve_does_not_list_the_board_writes() {
    let env = env();
    create(&env.data_dir, "mine", None);
    let listed = serve(
        &env.data_dir,
        &["--card-id", "mine", "--agent-id", "builder"],
        &[("tools/list", json!({}))],
    )
    .remove(0);
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(
        names.contains(&"hylla_card_comment"),
        "the pinned serve still lists its own card tools: {names:?}"
    );
    for name in BOARD_STATE_WRITES {
        assert!(!names.contains(&name), "{name} offered to an agent");
    }
}

/// `hylla --json board <args>`: the person's own surface. Returns the
/// report's `result`, or the refusal's text when `ok` is false.
fn cli(data_dir: &Path, args: &[&str], ok: bool) -> Value {
    let out = settings_rows::hylla(data_dir)
        .arg("--json")
        .arg("board")
        .args(args)
        .output()
        .expect("run hylla board");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !ok {
        assert!(!out.status.success(), "board {args:?} must refuse");
        return json!(stderr);
    }
    assert!(out.status.success(), "board {args:?}: {stderr}");
    let report: Value = serde_json::from_slice(&out.stdout).expect("json report");
    assert_eq!(report["kind"], json!("Board"), "{report}");
    report["result"].clone()
}

/// A card change made from the command line stores its writer's id beside
/// the name (DL-438 item 5): the card's new version and its thread line both
/// carry the id the writer's name keeps in settings.db, read straight from
/// the rows through a handle that looks no id up.
#[test]
fn a_card_change_from_the_command_line_stores_its_writers_id() {
    let env = env();
    create(&env.data_dir, "pinned", None);
    cli(
        &env.data_dir,
        &["card", "pin", "pinned", "--author", "planner"],
        true,
    );
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("shipped definition"),
        );
        cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            env.data_dir.to_str().expect("utf8").to_owned(),
        ))));
        let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
        let kept = hylla_settings::SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("settings.db")
            .setting_get(&format!(
                "{}planner",
                hylla_settings::BOARD_AUTHOR_KEY_PREFIX
            ))
            .await
            .expect("read")
            .expect("the writer's id is kept")
            .value["uuid"]
            .as_str()
            .expect("an id")
            .to_owned();
        let work = hylla_work::WorkGraph::open(&dirs, &cascade)
            .await
            .expect("work.db");
        let card_id = work
            .id_for(hylla_work::WorkNodeKind::Card, "pinned")
            .expect("card id");
        let card = work.node(&card_id).await.expect("the card");
        assert_eq!(
            (card.author.as_str(), card.author.id()),
            ("planner", Some(kept.as_str()))
        );
        let head = work.head().await.expect("head");
        let line = head
            .sources_into(&card_id, hylla_work::WorkEdgeKind::On)
            .into_iter()
            .map(|id| head.node(&id).expect("entry").clone())
            .find(|n| n.change.is_some())
            .expect("the pin's thread line");
        assert_eq!(
            (line.author.as_str(), line.author.id()),
            ("planner", Some(kept.as_str()))
        );
    });
}

/// The command line takes an author name only from the declared characters:
/// one that looks like the person's through a look-alike or an invisible
/// character is refused before anything is written, naming the character.
#[test]
fn the_command_line_refuses_an_author_name_outside_the_declared_characters() {
    let env = env();
    create(&env.data_dir, "mine", None);
    for (name, code) in [
        ("d\u{0435}veloper", "U+0435"),
        ("developer\u{200b}", "U+200B"),
        ("Developer", "U+0044"),
    ] {
        let refused = cli(
            &env.data_dir,
            &["card", "pin", "mine", "--author", name],
            false,
        );
        let said = refused.as_str().expect("refusal text");
        assert!(said.contains(code), "{name:?}: {said}");
    }
    let cards = board(&env.data_dir, true);
    assert_eq!(
        card(&cards, "mine").expect("mine")["pinned"],
        json!(false),
        "a refused author wrote nothing"
    );
    let pinned = cli(
        &env.data_dir,
        &["card", "pin", "mine", "--author", "builder-2"],
        true,
    );
    assert_eq!(pinned["pinned"], json!(true), "{pinned}");
}

/// The board-change lines in a card's thread, as an agent reads them.
fn changes(read: &Value) -> Vec<Value> {
    read["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .filter(|c| c["kind"] == json!("board_change"))
        .cloned()
        .collect()
}

/// The person adds, renames, orders, hides, shows and removes columns from
/// the command line; a column holding a card cannot be removed, and the
/// refusal names the card.
#[test]
fn the_person_controls_the_columns_from_the_command_line() {
    let env = env();
    let added = cli(
        &env.data_dir,
        &["column", "add", "review", "--label", "In review"],
        true,
    );
    assert_eq!(added["label"], json!("In review"));
    cli(
        &env.data_dir,
        &["column", "rename", "review", "--label", "Checking"],
        true,
    );
    let names: Vec<String> = cli(&env.data_dir, &["columns"], true)["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .map(|c| c["name"].as_str().expect("name").to_owned())
        .rev()
        .collect();
    let mut order = vec!["column", "order"];
    order.extend(names.iter().map(String::as_str));
    let reordered = cli(&env.data_dir, &order, true);
    assert_eq!(reordered[0]["name"], json!(names[0]));
    cli(&env.data_dir, &["column", "hide", "review"], true);
    let read = cli(&env.data_dir, &["columns"], true);
    let review = read["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .find(|c| c["name"] == json!("review"))
        .expect("review")
        .clone();
    assert_eq!(review["hidden"], json!(true));
    assert_eq!(review["label"], json!("Checking"));
    assert_eq!(
        read["archived_lane_shown"],
        json!(false),
        "Archived ships hidden"
    );
    let drafts = read["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .find(|c| c["name"] == json!("drafts"))
        .expect("Drafts ships")
        .clone();
    assert_eq!(drafts["private"], json!(true));
    cli(&env.data_dir, &["column", "show", "review"], true);
    cli(&env.data_dir, &["archived", "show"], true);
    assert_eq!(
        cli(&env.data_dir, &["columns"], true)["archived_lane_shown"],
        json!(true)
    );

    ok(
        &env.data_dir,
        "hylla_card_create",
        json!({"card_id": "held", "author": ORCH, "column": "review", "title": "Held here", "body": "b"}),
    );
    let refused = cli(&env.data_dir, &["column", "remove", "review"], false);
    assert!(
        refused.as_str().is_some_and(|s| s.contains("“Held here”")),
        "{refused}"
    );
    let unknown = cli(&env.data_dir, &["column", "rename", "nowhere"], false);
    assert!(
        unknown
            .as_str()
            .is_some_and(|s| s.contains("Waiting on you")),
        "the refusal lists the columns in the user's words: {unknown}"
    );
    cli(&env.data_dir, &["card", "move", "held", "backlog"], true);
    cli(&env.data_dir, &["column", "remove", "review"], true);
}

/// Marks `column` in `data_dir`'s work.db as a removal does before it takes
/// the column out of settings.db: the state a removal that stopped there
/// leaves behind.
fn interrupted_removal(data_dir: &Path, column: &str) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("shipped definition"),
        );
        cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            data_dir.to_str().expect("utf8").to_owned(),
        ))));
        let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
        let settings = hylla_settings::SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("settings.db");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .get(column)
            .expect("declared")
            .uuid
            .clone();
        let work = hylla_work::WorkGraph::open(&dirs, &cascade)
            .await
            .expect("work.db");
        work.mark_column_removal(
            column,
            &declared,
            &hylla_work::Author::new("developer").expect("author"),
        )
        .await
        .expect("mark");
    });
}

/// A removal that stopped after marking its column leaves the column
/// refusing cards with its own error on the command line and over MCP: the
/// column by name, that a removal is running or was interrupted, and how to
/// finish it; never "not declared", which it still is. Running the removal
/// again from the command line finishes it.
#[test]
fn an_interrupted_column_removal_says_so_and_running_it_again_finishes_it() {
    let env = env();
    cli(&env.data_dir, &["column", "add", "spare"], true);
    create(&env.data_dir, "mover", None);
    interrupted_removal(&env.data_dir, "spare");

    let out = settings_rows::hylla(&env.data_dir)
        .args(["--json", "board", "card", "move", "mover", "spare"])
        .output()
        .expect("run hylla board");
    assert!(!out.status.success(), "the move must refuse");
    let failure: Value = serde_json::from_slice(&out.stdout).expect("json failure");
    assert_eq!(
        failure["error"],
        json!({"type": "column_being_removed", "column": "spare"}),
        "{failure}"
    );
    let mcp = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_create",
            json!({"card_id": "arrival", "author": ORCH, "column": "spare",
                   "title": "The arrival", "body": "b"}),
        )],
    )
    .remove(0);
    refused(&mcp, "column-being-removed");
    assert_eq!(mcp["error"]["data"]["column"], json!("spare"), "{mcp}");
    for said in [
        failure["message"].as_str().expect("message"),
        mcp["error"]["message"].as_str().expect("message"),
    ] {
        for words in [
            "spare",
            "being removed",
            "interrupted",
            "remove the column again",
        ] {
            assert!(said.contains(words), "{words:?} in {said}");
        }
    }
    let cards = board(&env.data_dir, true);
    assert_eq!(
        card(&cards, "mover").expect("mover")["column"],
        json!("backlog"),
        "the refused move wrote nothing"
    );
    assert!(
        card(&cards, "arrival").is_none(),
        "the refused create wrote nothing"
    );

    cli(&env.data_dir, &["column", "remove", "spare"], true);
    let names = cli(&env.data_dir, &["columns"], true)["columns"].clone();
    assert!(
        !names
            .as_array()
            .expect("columns")
            .iter()
            .any(|c| c["name"] == json!("spare")),
        "the removal finished: {names}"
    );
}

/// The person's card changes from the command line and the orchestrator's
/// over MCP each write a line in the card's thread with who and when; the
/// person's lines are addressed to the orchestrator, an agent's to no one.
/// Order, pins, kind and colour read back through the board.
#[test]
fn every_card_change_is_a_line_in_its_thread_on_every_surface() {
    let env = env();
    for key in ["a", "b", "c"] {
        create(&env.data_dir, key, None);
    }
    cli(
        &env.data_dir,
        &["card", "move", "a", "backlog", "--position", "2"],
        true,
    );
    cli(&env.data_dir, &["card", "pin", "c"], true);
    // Only a card's maker changes its words: the orchestrator made it.
    cli(
        &env.data_dir,
        &["card", "edit", "b", "--title", "Sharper", "--author", ORCH],
        true,
    );
    cli(
        &env.data_dir,
        &[
            "card", "style", "b", "--kind", "question", "--colour", "teal",
        ],
        true,
    );
    let moved = ok(
        &env.data_dir,
        "hylla_card_move",
        json!({"card_key": "b", "author": ORCH, "column": "backlog", "position": 0}),
    );
    assert_eq!(moved["kind"], json!("question"), "{moved}");

    let cards = board(&env.data_dir, false);
    let place = |key: &str| card(&cards, key).expect("card")["position"].clone();
    assert_eq!(place("c"), json!(0), "pinned on top");
    assert_eq!(place("b"), json!(1));
    assert_eq!(place("a"), json!(2));
    let b = card(&cards, "b").expect("b");
    assert_eq!(b["title"], json!("Sharper"));
    assert_eq!(b["colour"], json!("teal"));
    let lines = changes(b);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0]["author"], json!(ORCH));
    assert!(
        lines[0].get("to").is_none(),
        "an agent's edit reaches no one"
    );
    assert_eq!(lines[0]["change"]["action"], json!("edited"));
    assert_eq!(lines[1]["author"], json!("developer"));
    assert_eq!(lines[1]["to"], json!(["orchestrator"]));
    assert_eq!(lines[1]["change"]["action"], json!("styled"));
    assert!(lines[1]["sent_at"].is_string(), "when");
    assert_eq!(lines[2]["author"], json!(ORCH));
    assert!(
        lines[2].get("to").is_none(),
        "an agent's move reaches no one"
    );
    assert_eq!(lines[2]["change"]["action"], json!("reordered"));

    let history = ok(
        &env.data_dir,
        "hylla_card_history",
        json!({"card_key": "b"}),
    );
    let titles: Vec<&Value> = history["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|v| &v["title"])
        .collect();
    assert_eq!(titles.first(), Some(&&json!("b")), "the first title stays");
    let stale = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_edit",
            json!({"card_key": "b", "author": ORCH, "version": history["versions"][0]["version"], "body": "x"}),
        )],
    );
    refused(&stale[0], "drift");
    let bad_kind = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_style",
            json!({"card_key": "b", "author": ORCH, "kind": "bug"}),
        )],
    );
    refused(&bad_kind[0], "declaration-undeclared");
    assert_eq!(bad_kind[0]["error"]["data"]["kind"], json!("bug"));

    cli(&env.data_dir, &["card", "archive", "a"], true);
    let restored = cli(&env.data_dir, &["card", "restore", "a"], true);
    assert_eq!(restored["archived"], json!(false));
    // A restore is activity, so `a` comes back on top of the unpinned cards
    // (DL-619 item 2), under the pin.
    let order = cli(&env.data_dir, &["order"], true);
    assert_eq!(order["columns"]["backlog"], json!(["c", "a", "b"]));
}

/// Drafts are the person's alone: no agent lists, reads, searches, writes on
/// or puts a card in a card there, and nothing counts it.
#[test]
fn an_agent_never_sees_or_writes_a_draft() {
    let env = env();
    create(&env.data_dir, "secret", None);
    create(&env.data_dir, "open", None);
    cli(&env.data_dir, &["card", "move", "secret", "drafts"], true);
    let listed = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_archived": true}),
    );
    assert!(card(listed["cards"].as_array().expect("cards"), "secret").is_none());
    assert_eq!(listed["filtered"]["on_board"], json!(1), "{listed}");
    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_get", json!({"card_id": "secret"})),
            (
                "hylla_card_move",
                json!({"card_key": "open", "author": ORCH, "column": "drafts"}),
            ),
            (
                "hylla_card_create",
                json!({"card_id": "new", "author": ORCH, "column": "drafts", "title": "t", "body": "b"}),
            ),
            (
                "hylla_card_pin",
                json!({"card_key": "secret", "author": ORCH, "pinned": true}),
            ),
            ("hylla_board_search", json!({"query": "secret"})),
            (
                "hylla_card_edit",
                json!({"card_key": "secret", "author": ORCH, "title": "read it"}),
            ),
            (
                "hylla_card_comment",
                json!({"card_key": "open", "author": ORCH, "body": "see [it](./ref/s)",
                    "links": [{"key": "s", "target": {"kind": "card", "card_id": "secret"}}]}),
            ),
            ("hylla_card_history", json!({"card_key": "secret"})),
        ],
    );
    refused(&calls[0], "card-not-found");
    refused(&calls[1], "column-private");
    refused(&calls[2], "column-private");
    refused(&calls[3], "card-not-found");
    let found = &calls[4]["result"]["structuredContent"];
    assert_eq!(found["cards"], json!([]), "{found}");
    assert_eq!(found["filtered"]["on_board"], json!(1), "{found}");
    refused(&calls[5], "card-not-found");
    // A link to a draft names a card no agent can find.
    refused(&calls[6], "card-not-found");
    assert_eq!(calls[6]["error"]["data"]["card_id"], json!("secret"));
    refused(&calls[7], "card-not-found");
}

/// A draft the person saves for no one, straight into Drafts, is as private
/// as one moved there: no agent lists, reads, searches or links it, and no
/// session is sent a line about it.
#[test]
fn a_draft_saved_for_no_one_reaches_no_agent() {
    let env = env();
    create(&env.data_dir, "open", None);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("shipped definition"),
        );
        cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            env.data_dir.to_str().expect("utf8").to_owned(),
        ))));
        let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
        let settings = hylla_settings::SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("settings.db");
        let work = hylla_work::WorkGraph::open(&dirs, &cascade)
            .await
            .expect("work.db");
        // Saved as the desktop's Save draft saves it: the person, Drafts, no one.
        hylla_fe_api::card_write::card_create(
            &work,
            &settings,
            &hylla_work::Author::new(hylla_work::DEVELOPER).expect("author"),
            hylla_fe_api::dto::CardCreateRequest {
                key: "idea".to_owned(),
                title: "idea for later".to_owned(),
                body: String::new(),
                column: "drafts".to_owned(),
                to: Some(Vec::new()),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("a draft for no one is saved");
        let id = work
            .id_for(hylla_work::WorkNodeKind::Card, "idea")
            .expect("card id");
        assert!(work.node(&id).await.expect("the draft").to.is_empty());
    });
    let listed = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_archived": true}),
    );
    assert!(card(listed["cards"].as_array().expect("cards"), "idea").is_none());
    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_get", json!({"card_id": "idea"})),
            ("hylla_board_search", json!({"query": "later"})),
            (
                "hylla_card_comment",
                json!({"card_key": "open", "author": ORCH, "body": "see [it](./ref/s)",
                    "links": [{"key": "s", "target": {"kind": "card", "card_id": "idea"}}]}),
            ),
        ],
    );
    refused(&calls[0], "card-not-found");
    let found = &calls[1]["result"]["structuredContent"];
    assert_eq!(found["cards"], json!([]), "{found}");
    refused(&calls[2], "card-not-found");
    assert_eq!(calls[2]["error"]["data"]["card_id"], json!("idea"));
}

/// A data dir holding a work.db and no settings.db, as one carried over from
/// another machine is: a real serve opens or makes settings.db before any
/// board read, and a new one declares Drafts private, so an agent still finds
/// nothing of a draft. Card sight-without-settings-db-no-private-2026-11-08.
#[test]
fn a_serve_without_settings_db_still_hides_drafts_from_agents() {
    let env = env();
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let settings_db = runtime.block_on(async {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("shipped definition"),
        );
        cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            env.data_dir.to_str().expect("utf8").to_owned(),
        ))));
        let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
        let work = hylla_work::WorkGraph::open(&dirs, &cascade)
            .await
            .expect("work.db");
        // Written past settings.db, since none exists to declare the columns.
        let columns = hylla_work::DeclaredColumns::new(["drafts", "backlog"]).expect("columns");
        for (key, column) in [("secret", "drafts"), ("open", "backlog")] {
            work.create_card(
                hylla_work::NewCard {
                    key: key.to_owned(),
                    author: hylla_work::Author::new(hylla_work::DEVELOPER).expect("author"),
                    title: format!("the heron {key}"),
                    column: column.to_owned(),
                    body: "the heron card".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        }
        dirs.settings_db.path.clone()
    });
    drop(runtime);
    assert!(
        !settings_db.as_std_path().exists(),
        "the serve must start with no settings.db: {settings_db}"
    );

    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_get", json!({"card_id": "secret"})),
            ("hylla_board_get", json!({"include_archived": true})),
            ("hylla_board_search", json!({"query": "heron"})),
        ],
    );
    assert!(
        settings_db.as_std_path().exists(),
        "the serve made settings.db before it read the board"
    );
    refused(&calls[0], "card-not-found");
    let listed = &calls[1]["result"]["structuredContent"];
    let cards = listed["cards"].as_array().expect("cards");
    assert!(card(cards, "secret").is_none(), "{listed}");
    assert!(
        card(cards, "open").is_some(),
        "the open card still reads: {listed}"
    );
    assert_eq!(listed["filtered"]["on_board"], json!(1), "{listed}");
    let found = &calls[2]["result"]["structuredContent"];
    let hits: Vec<&Value> = found["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .map(|c| &c["card_id"])
        .collect();
    assert_eq!(hits, vec![&json!("open")], "{found}");
}

/// The person's comment draft on an agent's card, naming the agent, is the
/// person's alone (DL-738 item 1): the card read, a search for its words, an
/// entry read by its id and a link to it all find nothing, and the agent's
/// own comment beside it still reads.
#[test]
fn a_comment_draft_reaches_no_agent() {
    let env = env();
    create(&env.data_dir, "open", None);
    let draft_id = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(
                hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                    .expect("shipped definition"),
            );
            cascade.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits definition"),
            );
            cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
                "HYLLA_DATA_DIR".to_owned(),
                env.data_dir.to_str().expect("utf8").to_owned(),
            ))));
            let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
            let work = hylla_work::WorkGraph::open(&dirs, &cascade)
                .await
                .expect("work.db");
            let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
            let card = work
                .id_for(hylla_work::WorkNodeKind::Card, "open")
                .expect("card id");
            // Saved as the desktop saves it as the person types.
            let saved = hylla_fe_api::drafts::kanban_draft_save(
                &work,
                &limits,
                hylla_fe_api::drafts::DraftSaveRequest {
                    target: hylla_fe_api::drafts::DraftTargetRequest {
                        card_id: card.to_string(),
                        question_id: None,
                    },
                    text: "zebraquill unsent words".to_owned(),
                    to: vec![ORCH.to_owned()],
                    links: Vec::new(),
                    base: None,
                },
            )
            .await
            .expect("saved");
            assert!(
                matches!(saved, hylla_fe_api::drafts::DraftSaveOutcome::Saved { .. }),
                "{saved:?}"
            );
            work.nodes_of(hylla_work::WorkNodeKind::Draft)
                .await
                .expect("drafts")
                .pop()
                .expect("the draft")
                .id
                .to_string()
        });
    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_get", json!({"card_id": "open"})),
            ("hylla_board_search", json!({"query": "zebraquill"})),
            ("hylla_board_entry_get", json!({"entry_id": draft_id})),
            (
                "hylla_card_comment",
                json!({"card_key": "open", "author": ORCH, "body": "see [it](./ref/d)",
                    "links": [{"key": "d", "target": {"kind": "comment", "node_id": draft_id}}]}),
            ),
        ],
    );
    let read = &calls[0]["result"]["structuredContent"];
    assert!(
        !read.to_string().contains("zebraquill"),
        "the card read carries the draft: {read}"
    );
    let found = &calls[1]["result"]["structuredContent"];
    assert_eq!(found["cards"], json!([]), "{found}");
    refused(&calls[2], "entry-not-found");
    assert!(
        calls[3].get("error").is_some(),
        "a link to the draft is refused: {}",
        calls[3]
    );
    // The control: the agent's own comment, written after, reads.
    ok(
        &env.data_dir,
        "hylla_card_comment",
        json!({"card_key": "open", "author": ORCH, "body": "the agent's own"}),
    );
    let after = ok(&env.data_dir, "hylla_card_get", json!({"card_id": "open"}));
    assert!(!after.to_string().contains("zebraquill"), "{after}");
    let comments = after["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 1, "{after}");
    assert_eq!(comments[0]["body"], json!("the agent's own"));
}

/// The board's declarations as an agent reads them, and the new tools listed
/// with their generated docs.
#[test]
fn an_agent_reads_the_board_declarations() {
    let env = env();
    let read = ok(&env.data_dir, "hylla_board_columns", json!({}));
    let names: Vec<&str> = read["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert!(names.contains(&"drafts") && names.contains(&"waiting_on_human"));
    assert!(read["card_kinds"].as_array().is_some_and(|k| !k.is_empty()));
    assert!(
        read["entry_labels"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
    );
    assert!(read["colours"].as_array().is_some_and(|c| !c.is_empty()));
    let listed = serve(&env.data_dir, &[], &[("tools/list", json!({}))]).remove(0);
    for name in ["hylla_board_columns", "hylla_card_history"] {
        let tool = listed["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name} not listed"))
            .clone();
        assert_generated_doc(name, &tool);
    }
}

#[test]
fn constitution_and_skill_are_declared_card_kinds() {
    let env = env();
    for kind in ["constitution", "skill"] {
        create(&env.data_dir, kind, None);
        let styled = ok(
            &env.data_dir,
            "hylla_card_style",
            json!({"card_key": kind, "author": ORCH, "kind": kind}),
        );
        assert_eq!(styled["kind"], json!(kind), "{styled}");
        let read = ok(&env.data_dir, "hylla_card_get", json!({"card_id": kind}));
        assert_eq!(read["kind"], json!(kind), "{read}");
    }
    for tool in ["hylla_board_get", "hylla_board_search"] {
        for kind in ["constitution", "skill"] {
            let found = ok(&env.data_dir, tool, json!({"kinds": [kind]}));
            let cards = found["cards"].as_array().expect("cards");
            assert_eq!(cards.len(), 1, "{found}");
            assert_eq!(cards[0]["card_id"], json!(kind), "{found}");
        }
    }
}

#[test]
fn undeclared_kind_filters_refuse_on_reads_and_search() {
    let env = env();
    create(&env.data_dir, "plain", None);
    for tool in ["hylla_board_get", "hylla_board_search"] {
        for kind in ["Skill", " skill", "run_step", "removed-kind"] {
            let answers = serve(&env.data_dir, &[], &[(tool, json!({"kinds": [kind]}))]);
            refused(&answers[0], "declaration-undeclared");
            assert_eq!(answers[0]["error"]["code"], json!(-32602), "{}", answers[0]);
        }
    }
}

#[test]
fn board_reads_and_search_filter_declared_kinds_before_the_cap() {
    let env = env();
    for (key, kind) in [("a-note", "note"), ("b-question", "question")] {
        create(&env.data_dir, key, None);
        ok(
            &env.data_dir,
            "hylla_card_style",
            json!({"card_key": key, "author": ORCH, "kind": kind}),
        );
    }
    create(&env.data_dir, "c-untagged", None);
    for tool in ["hylla_board_get", "hylla_board_search"] {
        let matched = ok(
            &env.data_dir,
            tool,
            json!({"kinds": ["question"], "limit": 1}),
        );
        let cards = matched["cards"].as_array().expect("cards");
        assert_eq!(cards.len(), 1, "{matched}");
        assert_eq!(cards[0]["card_id"], json!("b-question"), "{matched}");
        assert_eq!(matched["filtered"]["not_in_kinds"], json!(2), "{matched}");
        let empty = ok(&env.data_dir, tool, json!({"kinds": []}));
        assert_eq!(empty["cards"], json!([]), "{empty}");
        let both = ok(&env.data_dir, tool, json!({"kinds": ["question", "note"]}));
        assert_eq!(both["cards"].as_array().expect("cards").len(), 2, "{both}");
        let all = ok(&env.data_dir, tool, json!({}));
        assert_eq!(all["cards"].as_array().expect("cards").len(), 3, "{all}");
    }
}

/// A comment carries its own label and notify flag; an undeclared label is
/// refused and writes nothing.
#[test]
fn a_comment_carries_its_label_and_notify_flag() {
    let env = env();
    create(&env.data_dir, "talk", None);
    let written = ok(
        &env.data_dir,
        "hylla_card_comment",
        json!({"card_key": "talk", "author": ORCH, "body": "fyi", "label": "note", "notify": false}),
    );
    assert!(
        written.get("notify").is_none(),
        "notifies no one: {written}"
    );
    let bad = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_comment",
            json!({"card_key": "talk", "author": ORCH, "body": "x", "label": "nope"}),
        )],
    );
    refused(&bad[0], "declaration-undeclared");
    let cards = board(&env.data_dir, false);
    let comments = card(&cards, "talk").expect("talk")["comments"]
        .as_array()
        .expect("comments")
        .clone();
    assert_eq!(comments.len(), 1, "{comments:?}");
    assert_eq!(comments[0]["label"], json!("note"));
    assert_eq!(comments[0]["notify"], json!(false));
    assert_eq!(comments[0]["kind"], json!("comment"));
}

#[test]
fn a_blank_comment_is_refused_and_writes_nothing() {
    let env = env();
    create(&env.data_dir, "quiet", None);
    let responses = serve(
        &env.data_dir,
        &["--card-id", "quiet", "--agent-id", "builder"],
        &[
            (
                "hylla_card_comment",
                json!({"card_id": "quiet", "agent_id": "builder", "body": ""}),
            ),
            (
                "hylla_card_comment",
                json!({"card_id": "quiet", "agent_id": "builder", "body": " \n\t "}),
            ),
        ],
    );
    for response in &responses {
        refused(response, "body-empty");
    }
    let cards = board(&env.data_dir, false);
    let quiet = card(&cards, "quiet").expect("quiet");
    assert!(
        quiet["comments"].as_array().is_none_or(Vec::is_empty),
        "{quiet}"
    );
}

/// Through the real serve, the orchestrator changes one of the person's
/// columns only with the person's yes to that exact change, written in the
/// app; it cannot answer for them, and one yes approves one change
/// (DL-574 item 6).
#[test]
fn a_column_changes_only_with_the_persons_yes() {
    let env = env();
    create(&env.data_dir, "tidy", None);
    let asked = ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "tidy", "author": ORCH,
               "title": "May I rename the column backlog to Later?", "body": "Shorter."}),
    );
    let question = asked["node_id"].as_str().expect("question id").to_owned();
    let rename = |approved_by: &str| {
        json!({"change": {"action": "rename", "name": "backlog", "label": "Later"},
               "approved_by": approved_by, "author": ORCH})
    };
    let tries = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_board_column_change", rename(&question)),
            (
                "hylla_question_answer",
                json!({"question_id": question, "author": "developer", "body": "yes"}),
            ),
        ],
    );
    refused(&tries[0], "not-approved");
    refused(&tries[1], "author-is-the-person");

    let no = person::answer(&env.data_dir, &question, "no: I search for it by name");
    let denied = serve(
        &env.data_dir,
        &[],
        &[("hylla_board_column_change", rename(&no))],
    );
    refused(&denied[0], "not-approved");
    assert!(
        denied[0]["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("I search for it by name")),
        "the person's reason goes back: {}",
        denied[0]
    );

    let asked = ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "tidy", "author": ORCH,
               "title": "Then may I rename the column backlog to Later?", "body": "Shorter."}),
    );
    let yes = person::answer(
        &env.data_dir,
        asked["node_id"].as_str().expect("question id"),
        "Yes",
    );
    let changed = ok(&env.data_dir, "hylla_board_column_change", rename(&yes));
    let backlog = |columns: &Value| {
        columns["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .find(|c| c["name"] == json!("backlog"))
            .expect("backlog")
            .clone()
    };
    assert_eq!(backlog(&changed)["label"], json!("Later"));
    let read = ok(&env.data_dir, "hylla_board_columns", json!({}));
    assert_eq!(backlog(&read)["label"], json!("Later"));
    let card = ok(&env.data_dir, "hylla_card_get", json!({"card_id": "tidy"}));
    let note = card["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .find(|entry| {
            entry["body"]
                .as_str()
                .is_some_and(|body| body.contains("./ref/approval"))
        })
        .expect("approval note");
    assert_eq!(note["links"].as_array().expect("links").len(), 1);
    assert_eq!(note["links"][0]["key"], json!("approval"));
    assert_eq!(note["links"][0]["target"]["kind"], json!("comment"));
    assert_eq!(note["links"][0]["target"]["node_id"], json!(yes));
    assert_eq!(note["links"][0]["target"]["card_id"], json!("tidy"));
    assert!(!note["body"].as_str().expect("body").contains("hylla.work@"));
    let again = serve(
        &env.data_dir,
        &[],
        &[("hylla_board_column_change", rename(&yes))],
    );
    refused(&again[0], "approval-used");
}

fn reparent_args(card: &str, parent: &str) -> Value {
    json!({"card_key": card, "author": ORCH, "parent_card_key": parent})
}

fn children_of(data_dir: &Path, key: &str) -> Vec<Value> {
    ok(data_dir, "hylla_card_children", json!({"card_key": key}))["children"]
        .as_array()
        .expect("children")
        .iter()
        .map(|c| c["card_id"].clone())
        .collect()
}

/// The orchestrator puts a card under another, moves it to a third and takes
/// it out again over MCP (DL-665 item 3). Each time only the parent link
/// changes: the card keeps its key, column and thread, a line records it, and
/// every read of the parent and its children follows. A stale version, a
/// card under itself and a loop are refused and write nothing.
#[test]
fn the_orchestrator_re_parents_a_card_and_every_read_follows() {
    let env = env();
    for key in ["p", "q", "c"] {
        create(&env.data_dir, key, None);
    }
    ok(
        &env.data_dir,
        "hylla_card_comment",
        json!({"card_key": "c", "author": ORCH, "body": "kept", "notify": false}),
    );
    let before = card(&board(&env.data_dir, false), "c").expect("c").clone();

    let attached = ok(
        &env.data_dir,
        "hylla_card_reparent",
        reparent_args("c", "p"),
    );
    assert_eq!(attached["card_id"], json!("c"));
    assert_eq!(attached["column"], json!("backlog"), "it keeps its column");
    assert_ne!(attached["version"], before["version"]);
    let cards = board(&env.data_dir, false);
    let c = card(&cards, "c").expect("c");
    assert_eq!(c["parent_card_id"], json!("p"));
    assert_eq!(c["node_id"], before["node_id"], "it keeps its id");
    assert_eq!(c["title"], before["title"]);
    assert_eq!(children_of(&env.data_dir, "p"), vec![json!("c")]);
    let lines = changes(c);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["author"], json!(ORCH));
    assert_eq!(lines[0]["change"]["action"], json!("reparented"));
    assert_eq!(
        lines[0]["change"]["to"],
        card(&cards, "p").expect("p")["node_id"]
    );
    assert!(lines[0]["change"].get("from").is_none());
    assert!(
        c["comments"]
            .as_array()
            .expect("comments")
            .iter()
            .any(|e| e["body"] == json!("kept")),
        "its thread stays"
    );

    // From a stale version: drift, and nothing written.
    let stale = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_reparent",
            json!({"card_key": "c", "author": ORCH, "parent_card_key": "q", "version": before["version"]}),
        )],
    );
    refused(&stale[0], "drift");
    assert_eq!(children_of(&env.data_dir, "p"), vec![json!("c")]);

    let moved = ok(
        &env.data_dir,
        "hylla_card_reparent",
        json!({"card_key": "c", "author": ORCH, "parent_card_key": "q", "version": attached["version"]}),
    );
    assert_eq!(moved["card_id"], json!("c"));
    assert!(children_of(&env.data_dir, "p").is_empty());
    assert_eq!(children_of(&env.data_dir, "q"), vec![json!("c")]);

    // A loop and a card under itself: refused, nothing written.
    let refusals = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_reparent", reparent_args("q", "c")),
            ("hylla_card_reparent", reparent_args("c", "c")),
            ("hylla_card_reparent", reparent_args("c", "nobody")),
        ],
    );
    refused(&refusals[0], "parent-loop");
    // The loop refusal names no card: one on the way may be private (DL-684
    // item 7).
    let said = refusals[0]["error"].to_string();
    assert!(
        refusals[0]["error"]["data"].get("parent").is_none(),
        "{said}"
    );
    for key in ["p", "q", "c"] {
        let id = card(&board(&env.data_dir, false), key).expect(key)["node_id"]
            .as_str()
            .expect("id")
            .to_owned();
        assert!(!said.contains(&id), "{said}");
    }
    refused(&refusals[1], "parent-self");
    refused(&refusals[2], "card-not-found");
    let cards = board(&env.data_dir, false);
    assert!(card(&cards, "q").expect("q")["parent_card_id"].is_null());
    assert!(changes(card(&cards, "q").expect("q")).is_empty());
    assert_eq!(changes(card(&cards, "c").expect("c")).len(), 2);

    ok(&env.data_dir, "hylla_card_reparent", reparent_args("c", ""));
    let cards = board(&env.data_dir, false);
    assert!(card(&cards, "c").expect("c")["parent_card_id"].is_null());
    assert!(children_of(&env.data_dir, "q").is_empty());
    let last = changes(card(&cards, "c").expect("c")).pop().expect("line");
    assert_eq!(
        last["change"]["from"],
        card(&cards, "q").expect("q")["node_id"]
    );
    assert!(last["change"].get("to").is_none());
    // The old parent, free of its child, can go.
    ok(
        &env.data_dir,
        "hylla_card_delete",
        delete_args(&env.data_dir, "q"),
    );
}

/// A parent in the person's own columns is never there to an agent: it
/// cannot be named as a destination, a child under it reads as under none,
/// and no line hands its id or title to an agent.
#[test]
fn a_private_parent_never_reaches_an_agent() {
    let env = env();
    for key in ["secret", "kid", "other"] {
        create(&env.data_dir, key, None);
    }
    cli(&env.data_dir, &["card", "move", "other", "drafts"], true);
    let into_private = serve(
        &env.data_dir,
        &[],
        &[("hylla_card_reparent", reparent_args("kid", "other"))],
    );
    refused(&into_private[0], "card-not-found");
    let kid = card(&board(&env.data_dir, false), "kid")
        .expect("kid")
        .clone();
    assert!(changes(&kid).is_empty(), "a refusal writes nothing");
    assert!(kid["parent_card_id"].is_null());

    // Put under a public card, which the person then makes private.
    let secret_id = card(&board(&env.data_dir, false), "secret").expect("secret")["node_id"]
        .as_str()
        .expect("id")
        .to_owned();
    ok(
        &env.data_dir,
        "hylla_card_reparent",
        reparent_args("kid", "secret"),
    );
    cli(&env.data_dir, &["card", "move", "secret", "drafts"], true);
    let kid = card(&board(&env.data_dir, false), "kid")
        .expect("kid")
        .clone();
    assert!(kid["parent_card_id"].is_null(), "{kid}");
    let read = ok(&env.data_dir, "hylla_card_get", json!({"card_id": "kid"}));
    assert!(read["parent_card_id"].is_null(), "{read}");
    let line = changes(&kid).pop().expect("line");
    assert!(line["change"].get("to").is_none(), "{line}");
    assert_eq!(line["change"]["hidden"], json!(["to"]));
    // Written while the parent was public, read now it is private: the text
    // names it only as a private card (DL-684 item 3).
    assert_eq!(line["body"], json!("Put under a private card."), "{line}");
    for said in [line.to_string(), read.to_string()] {
        assert!(!said.contains("“secret”"), "{said}");
        assert!(!said.contains(&secret_id), "{said}");
    }
    let entry = ok(
        &env.data_dir,
        "hylla_board_entry_get",
        json!({"entry_id": line["node_id"]}),
    );
    assert_eq!(entry["entry"]["change"], line["change"], "{entry}");
    assert_eq!(entry["entry"]["body"], line["body"], "{entry}");

    // Taken out from under it: the line names it only as a private card.
    ok(
        &env.data_dir,
        "hylla_card_reparent",
        reparent_args("kid", ""),
    );
    let kid = card(&board(&env.data_dir, false), "kid")
        .expect("kid")
        .clone();
    let line = changes(&kid).pop().expect("line");
    assert_eq!(line["body"], json!("Taken out from under a private card."));
    assert_eq!(line["change"]["hidden"], json!(["from"]));
    assert!(line["change"].get("from").is_none(), "{line}");
}

/// The real serve process moves a card while this test process holds
/// `work.db`'s write lock, and changes the destination's privacy during that
/// wait through its own settings connection, or not at all for the control.
/// Which order is right is a ruling this test does not make: it prints what
/// landed. A landing shows the move went past its check; a refusal alone shows
/// nothing, because nothing here proves the serve had passed its check by then.
fn move_under_a_rival_lock(make_private: bool) -> (Value, String) {
    let env = env();
    create(&env.data_dir, "target", None);
    cli(&env.data_dir, &["column", "add", "secret"], true);
    let rival = rusqlite::Connection::open(env.data_dir.join("work.db")).expect("rival connection");
    rival.execute_batch("BEGIN IMMEDIATE").expect("rival lock");
    let data_dir = env.data_dir.clone();
    let mover = std::thread::spawn(move || {
        serve(
            &data_dir,
            &[],
            &[(
                "hylla_card_move",
                json!({"card_key": "target", "author": ORCH, "column": "secret"}),
            )],
        )
        .remove(0)
    });
    // Time for the serve to reach the lock. The declared wait is far longer.
    std::thread::sleep(std::time::Duration::from_secs(3));
    if make_private {
        // Through the settings writer on its own connection: the board command
        // opens `work.db` first, so it would wait on the rival's lock too.
        let settings_db =
            camino::Utf8PathBuf::from_path_buf(env.data_dir.join("settings.db")).expect("utf8");
        tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(async {
                hylla_settings::SettingsDb::open(settings_db)
                    .await
                    .expect("settings.db")
                    .board_column_set_private("secret", true)
                    .await
                    .expect("the privacy change lands");
            });
    }
    rival.execute_batch("ROLLBACK").expect("rival release");
    let answer = mover.join().expect("the serve thread");
    // Read through the graph, which no privacy rule filters, not a board read
    // that would hide a card now in a private column.
    let rows = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(
                hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                    .expect("shipped definition"),
            );
            let path =
                camino::Utf8PathBuf::from_path_buf(env.data_dir.join("work.db")).expect("utf8");
            let work = hylla_work::WorkGraph::open_at(&path, &cascade)
                .await
                .expect("work.db");
            let id = work
                .id_for(hylla_work::WorkNodeKind::Card, "target")
                .expect("card id");
            let columns: Vec<_> = work
                .history(&id)
                .await
                .expect("history")
                .into_iter()
                .map(|version| version.node.column)
                .collect();
            format!("{columns:?}")
        });
    (answer, rows)
}

#[test]
fn move_under_a_rival_lock_control_lands() {
    let (answer, column) = move_under_a_rival_lock(false);
    eprintln!("OBS witness-control: answered {answer}\nOBS witness-control: column {column}");
    assert!(answer.get("error").is_none(), "{answer}");
}

#[test]
fn move_under_a_rival_lock_with_the_destination_made_private_meanwhile() {
    let (answer, column) = move_under_a_rival_lock(true);
    eprintln!("OBS witness: answered {answer}\nOBS witness: column {column}");
}

/// The person's words, which must never reach an agent from a private card.
const HIS_WORD: &str = "SECRETWORD";
/// An answer no question ever had: what a private answer has to read like.
const NEVER_ANSWERED: &str = "hylla.work@main/answer/never-answered";

fn rename_backlog(approved_by: &str) -> Value {
    json!({"change": {"action": "rename", "name": "backlog", "label": "Later"},
           "approved_by": approved_by, "author": ORCH})
}

fn node_id_of(reply: &Value) -> String {
    reply["node_id"].as_str().expect("a node id").to_owned()
}

fn asked_about_backlog(data_dir: &Path, key: &str) -> String {
    node_id_of(&ok(
        data_dir,
        "hylla_question_ask",
        json!({"card_id": key, "author": ORCH,
               "title": "May I rename the column backlog to Later?", "body": "Shorter."}),
    ))
}

/// The whole error an agent is sent, less the id it named itself, so that two
/// replies compare in full.
fn said_of(response: &Value, named: &str) -> String {
    response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused: {response}"))
        .to_string()
        .replace(named, "<named>")
}

/// What the person's answer left in the store, read beside the route's reply.
struct AnsweredInTheApp {
    id: String,
    body: String,
    card_column: Option<String>,
}

/// The person answers through the runner every host answers through, as the
/// desktop opens it on the same data root.
fn answered_in_the_app(
    data_dir: &Path,
    card: &str,
    question: &str,
    text: &str,
) -> AnsweredInTheApp {
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let declared = || {
                let mut cascade = hylla_config::Cascade::new();
                cascade.push(
                    hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                        .expect("shipped definition"),
                );
                cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
                    "HYLLA_DATA_DIR".to_owned(),
                    data_dir.to_str().expect("utf8").to_owned(),
                ))));
                cascade
            };
            let cascade = declared();
            let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
            let runner = hylla_fe_api::card_answer::CardAnswerRunner::open(
                hylla_settings::SettingsDb::open(&dirs.settings_db.path)
                    .await
                    .expect("settings.db"),
                hylla_audit::AuditDb::open(
                    &dirs.audit_db().path,
                    hylla_test_support::shipped_lock_policy(),
                )
                .await
                .expect("audit.db"),
                hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs"),
                declared(),
                hylla_work::Author::new(hylla_work::DEVELOPER).expect("the person"),
                hylla_fe_api::GateProgram::new(env!("CARGO_BIN_EXE_hylla")).expect("absolute"),
            )
            .await
            .expect("the runner opens the host's stores");
            let outcome = runner
                .answer(card, question, text)
                .await
                .expect("the person's answer lands");
            runner.caught_up().await;
            let work = hylla_work::WorkGraph::open(&dirs, &cascade)
                .await
                .expect("work.db");
            let stored = work
                .node(&hylla_fe_api::parse_node_id(&outcome.answer_id).expect("answer id"))
                .await
                .expect("the answer");
            let on = work
                .node(&hylla_fe_api::parse_node_id(card).expect("card id"))
                .await
                .expect("the card");
            AnsweredInTheApp {
                id: outcome.answer_id,
                body: stored.body,
                card_column: on.column,
            }
        })
}

/// The person answers on a card already in their own column, and an agent names
/// that answer by the one thing it could have seen: the question's id, from when
/// the card was public. The reply must be the reply for an answer that never was.
#[test]
fn write_route_person_answer_on_a_private_card_reaches_no_agent() {
    let env = env();
    let card = node_id_of(&create(&env.data_dir, "asked", None));
    let question = asked_about_backlog(&env.data_dir, "asked");
    cli(&env.data_dir, &["card", "move", "asked", "drafts"], true);
    let words = format!("no: {HIS_WORD} stays in the backlog");

    let stored = answered_in_the_app(&env.data_dir, &card, &question, &words);
    assert_eq!(stored.card_column.as_deref(), Some("drafts"));
    assert_eq!(stored.body, words, "the answer landed on the private card");
    let guessed = question.replace("/question/", "/answer/");
    assert_eq!(
        stored.id, guessed,
        "an answer's id follows from its question's"
    );

    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_board_column_change", rename_backlog(&guessed)),
            ("hylla_board_column_change", rename_backlog(NEVER_ANSWERED)),
            ("hylla_board_entry_get", json!({"entry_id": guessed})),
        ],
    );
    eprintln!("OBS private answer on the wire: {}", calls[0]);
    refused(&calls[2], "entry-not-found");
    assert!(
        !calls[0].to_string().contains(HIS_WORD),
        "his words reached an agent: {}",
        calls[0]
    );
    assert_eq!(
        said_of(&calls[0], &guessed),
        said_of(&calls[1], NEVER_ANSWERED)
    );
}

/// On a card agents can see, the same route still carries the person's reason
/// back, so the test above cannot pass by the route going quiet.
#[test]
fn write_route_control_person_answer_on_a_public_card_is_quoted() {
    let env = env();
    let card = node_id_of(&create(&env.data_dir, "asked", None));
    let question = asked_about_backlog(&env.data_dir, "asked");
    let stored = answered_in_the_app(&env.data_dir, &card, &question, HIS_WORD);
    assert_eq!(stored.card_column.as_deref(), Some("backlog"));
    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_board_column_change", rename_backlog(&stored.id)),
            ("hylla_board_column_change", rename_backlog(NEVER_ANSWERED)),
        ],
    );
    refused(&calls[0], "not-approved");
    assert!(calls[0].to_string().contains(HIS_WORD), "{}", calls[0]);
    assert_ne!(
        said_of(&calls[0], &stored.id),
        said_of(&calls[1], NEVER_ANSWERED)
    );
}

/// A yes the person gave inside their own column is no yes an agent can spend:
/// it would write a line on a card the agent cannot see and change their columns
/// on the strength of words the agent was never shown.
#[test]
fn write_route_private_yes_approves_nothing() {
    let env = env();
    let card = node_id_of(&create(&env.data_dir, "asked", None));
    let question = asked_about_backlog(&env.data_dir, "asked");
    cli(&env.data_dir, &["card", "move", "asked", "drafts"], true);
    let stored = answered_in_the_app(&env.data_dir, &card, &question, "yes");
    let calls = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_board_column_change", rename_backlog(&stored.id)),
            ("hylla_board_column_change", rename_backlog(NEVER_ANSWERED)),
        ],
    );
    eprintln!("OBS private yes on the wire: {}", calls[0]);
    let columns = ok(&env.data_dir, "hylla_board_columns", json!({}));
    let backlog = columns["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .find(|c| c["name"] == json!("backlog"))
        .expect("backlog");
    assert_ne!(backlog["label"], json!("Later"), "the change was made");
    assert_eq!(
        said_of(&calls[0], &stored.id),
        said_of(&calls[1], NEVER_ANSWERED)
    );
}

/// A word the person writes in their own column is not yet given to agents, and
/// it is not lost either: refused there, it is unspent, and once the card leaves
/// that column the same yes makes the change, once.
#[test]
fn write_route_private_yes_works_once_the_card_leaves_the_column() {
    let env = env();
    let card = node_id_of(&create_going_to_the_person(&env.data_dir, "asked"));
    let question = asked_about_backlog(&env.data_dir, "asked");
    cli(&env.data_dir, &["card", "move", "asked", "drafts"], true);
    let stored = answered_in_the_app(&env.data_dir, &card, &question, "yes");
    refused_unspent_then_works_after_leaving(&env.data_dir, "asked", &stored.id);
}

/// A yes given while the card was public is no different once the card has gone
/// private: the agent cannot see it, nothing spends it, and it works when the card
/// comes back out.
#[test]
fn write_route_public_yes_moved_private_stays_unspent_and_works_once_it_leaves() {
    let env = env();
    let card = node_id_of(&create_going_to_the_person(&env.data_dir, "asked"));
    let question = asked_about_backlog(&env.data_dir, "asked");
    let stored = answered_in_the_app(&env.data_dir, &card, &question, "yes");
    assert_eq!(stored.card_column.as_deref(), Some("backlog"));
    cli(&env.data_dir, &["card", "move", "asked", "drafts"], true);
    refused_unspent_then_works_after_leaving(&env.data_dir, "asked", &stored.id);
}

/// A card that can leave the person's column, which needs someone to go to. The
/// person is the one name a board with no sessions holds.
fn create_going_to_the_person(data_dir: &Path, key: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": "backlog", "title": key,
               "body": "b", "to": [hylla_work::DEVELOPER]}),
    )
}

/// With `key` in a private column, `yes` reads as an id that never was and changes
/// nothing. Once `key` is out, that same yes makes the change, which only an unspent
/// yes could, and it makes it once.
fn refused_unspent_then_works_after_leaving(data_dir: &Path, key: &str, yes: &str) {
    let label = || {
        ok(data_dir, "hylla_board_columns", json!({}))["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .find(|c| c["name"] == json!("backlog"))
            .expect("backlog")["label"]
            .clone()
    };
    let in_private = serve(
        data_dir,
        &[],
        &[
            ("hylla_board_column_change", rename_backlog(yes)),
            ("hylla_board_column_change", rename_backlog(NEVER_ANSWERED)),
        ],
    );
    refused(&in_private[0], "not-approved");
    assert_eq!(
        said_of(&in_private[0], yes),
        said_of(&in_private[1], NEVER_ANSWERED)
    );
    assert_ne!(label(), json!("Later"), "the change was made");

    cli(data_dir, &["card", "move", key, "ready"], true);
    ok(data_dir, "hylla_board_column_change", rename_backlog(yes));
    assert_eq!(label(), json!("Later"), "the same yes made the change");
    let again = serve(
        data_dir,
        &[],
        &[("hylla_board_column_change", rename_backlog(yes))],
    )
    .remove(0);
    refused(&again, "approval-used");
}

/// The person's decision on a settings request whose card they took into their own
/// columns: nothing refuses that move or that decision. The real serve asks, the
/// real command line moves, the runner the app answers through decides, and the real
/// serve reads. The line it reads says where the card went and nothing of where it
/// was.
#[test]
fn write_route_settle_line_from_a_private_column_names_no_column_on_the_real_route() {
    const HUSHED: &str = "hushedheron";
    const HUSHED_LABEL: &str = "Hushedlabel";
    let env = env();
    settings_rows::settings_set(&env.data_dir, "board.channel", r#"{"poll_interval_ms":50}"#);
    cli(
        &env.data_dir,
        &["column", "add", HUSHED, "--label", HUSHED_LABEL],
        true,
    );
    cli(&env.data_dir, &["column", "private", HUSHED, "true"], true);
    let asked = serve(
        &env.data_dir,
        &["--board-channel", ORCH],
        &[(
            "hylla_settings_board_sessions_set",
            json!({"shown_days": 9}),
        )],
    )
    .remove(0);
    let request = settings_approval::waiting(&asked);
    let key = request.body["card_id"]
        .as_str()
        .expect("card id")
        .to_owned();
    cli(
        &env.data_dir,
        &["card", "move", key.as_str(), "drafts"],
        true,
    );
    cli(&env.data_dir, &["card", "move", key.as_str(), HUSHED], true);

    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let runner = settings_approval::runner(&env.data_dir).await;
            runner
                .answer_request(hylla_fe_api::CardAnswerRequest {
                    card_id: request.card.clone(),
                    question_id: request.question.clone(),
                    text: String::new(),
                    to: None,
                    attachments: Vec::new(),
                    decision: Some(hylla_fe_api::CardDecision::Deny),
                    links: Vec::new(),
                })
                .await
                .expect("the person decides on a card in their own column");
            runner.caught_up().await;
        });

    let read = ok(&env.data_dir, "hylla_card_get", json!({"card_id": key}));
    let lines = changes(&read);
    let settled: Vec<&Value> = lines
        .iter()
        .filter(|line| {
            line["body"]
                .as_str()
                .is_some_and(|body| body.starts_with(hylla_work::PRIVATE_SETTLE_WORDS))
        })
        .collect();
    let [settled] = settled.as_slice() else {
        panic!("one settle line in the marked words: {lines:?}");
    };
    assert!(
        settled["change"].get("to").is_some_and(Value::is_string),
        "{settled}"
    );
    assert!(settled["change"].get("from").is_none(), "{settled}");
    assert_eq!(settled["change"]["hidden"], json!(["from"]), "{settled}");
    let said = read.to_string();
    for word in [HUSHED, HUSHED_LABEL] {
        assert!(!said.contains(word), "{word} in {said}");
    }
    let entry = ok(
        &env.data_dir,
        "hylla_board_entry_get",
        json!({"entry_id": settled["node_id"]}),
    );
    assert_eq!(entry["entry"]["change"], settled["change"], "{entry}");
}

/// Every way `approved_by` can answer differently says something of the row it
/// read: its kind, its author, its words, that it was spent. While the card is
/// public each must differ from a missing id, or this test reaches none of them;
/// once it is private, each must read as a missing id.
#[test]
fn write_route_approved_by_answers_alike_for_every_private_id() {
    let env = env();
    let card = node_id_of(&create(&env.data_dir, "arms", None));
    let on_arms = |title: &str| {
        node_id_of(&ok(
            &env.data_dir,
            "hylla_question_ask",
            json!({"card_id": "arms", "author": ORCH, "title": title, "body": "b"}),
        ))
    };
    let comment = node_id_of(&ok(
        &env.data_dir,
        "hylla_card_comment",
        json!({"card_key": "arms", "author": ORCH, "body": "a note", "notify": false}),
    ));
    let asked = on_arms("Which way?");
    let by_an_agent = node_id_of(&ok(
        &env.data_dir,
        "hylla_question_answer",
        json!({"question_id": asked, "author": "planner", "body": "yes"}),
    ));
    let unnamed = on_arms("Anything else?");
    let unnamed = answered_in_the_app(&env.data_dir, &card, &unnamed, "yes").id;
    let refused_by_him = asked_about_backlog(&env.data_dir, "arms");
    let refused_by_him = answered_in_the_app(&env.data_dir, &card, &refused_by_him, HIS_WORD).id;
    let spent = asked_about_backlog(&env.data_dir, "arms");
    let spent = answered_in_the_app(&env.data_dir, &card, &spent, "yes").id;
    ok(
        &env.data_dir,
        "hylla_board_column_change",
        rename_backlog(&spent),
    );

    let arms = [
        ("the card", card.clone()),
        ("a comment", comment),
        ("a question", asked),
        ("an agent's answer", by_an_agent),
        ("a yes to something else", unnamed),
        ("his no", refused_by_him),
        ("a spent yes", spent),
    ];
    let walk = || {
        let mut calls: Vec<(&str, Value)> = arms
            .iter()
            .map(|(_, id)| ("hylla_board_column_change", rename_backlog(id)))
            .collect();
        calls.push(("hylla_board_column_change", rename_backlog(NEVER_ANSWERED)));
        let mut replies = serve(&env.data_dir, &[], &calls);
        let never = said_of(&replies.pop().expect("the missing id"), NEVER_ANSWERED);
        let said: Vec<(&str, String)> = arms
            .iter()
            .zip(&replies)
            .map(|((arm, id), reply)| (*arm, said_of(reply, id)))
            .collect();
        (said, never)
    };

    let (public, never) = walk();
    for (arm, said) in &public {
        assert_ne!(said, &never, "{arm} never reached its own reply");
    }

    cli(&env.data_dir, &["card", "move", "arms", "drafts"], true);
    let (private, never) = walk();
    let told: Vec<String> = private
        .iter()
        .filter(|(_, said)| *said != never)
        .map(|(arm, said)| format!("{arm}: {said}"))
        .collect();
    assert!(
        told.is_empty(),
        "these differ from {never}:\n{}",
        told.join("\n")
    );
}
