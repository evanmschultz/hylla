//! Surgical card edits as a served session runs them: `hylla_card_outline` names each leaf
//! unit of a card's Markdown text by its lines and region hash, and `hylla_card_patch`
//! changes units by that address under the card's version, and links change by key. A link
//! dropped to a card whose work is still open refuses the edit on every route that can drop
//! one. `hylla_board_batch` carries the same patch as `edit`, and `ack`.
//!
//! Every call goes by its wire name through a real rmcp session, so a tool or op the serve
//! does not know fails as the agent would see it. Real `work.db` and `settings.db`, real
//! files in a real project folder.

use std::path::PathBuf;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use rmcp::RoleServer;
use rmcp::service::RunningService;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, DuplexStream};

use super::big_board;
use super::*;
use crate::ScopeBinding;

const ORCH: &str = "orchestrator";
/// The board channel's own name.
const SESSION: &str = "orch";
const BUILDER: &str = "6c1f2d3e-4b5a-4978-8a6b-5c4d3e2f1a0b";
const COLUMNS: [&str; 5] = ["backlog", "ready", "done", "deferred", "shipped"];
/// Only a backstop for a serve that never answers.
const BACKSTOP: Duration = Duration::from_secs(120);

/// Which columns settle a card is the board's own declaration.
async fn declare_settled(settings: &hylla_settings::SettingsDb, columns: &[&str]) {
    settings
        .board_settled_set(&hylla_settings::BoardSettled {
            settled_columns: columns.iter().map(|c| (*c).to_owned()).collect(),
        })
        .await
        .expect("settled columns declared");
}

/// Successful card writes the file has committed: "one card write" is this moving by one.
fn commits(work: &WorkGraph) -> u64 {
    work.cas_commit_count().expect("the file's commit counter")
}

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn send(writes: &mut DuplexStream, message: &Value) {
    writes
        .write_all(format!("{message}\n").as_bytes())
        .await
        .expect("send");
    writes.flush().await.expect("flush");
}

async fn line(reads: &mut BufReader<DuplexStream>) -> Value {
    let mut raw = String::new();
    let read = tokio::time::timeout(BACKSTOP, reads.read_line(&mut raw))
        .await
        .expect("the serve answers")
        .expect("read");
    assert!(read > 0, "the serve closed its end");
    serde_json::from_str(&raw).expect("one JSON-RPC line")
}

/// A served session past its handshake. `server` is a clone of the one serving, so a test
/// reads the same `work.db` handle, and its counters, that the tools use.
struct Wire {
    server: HyllaServer,
    _running: RunningService<RoleServer, HyllaServer>,
    writes: DuplexStream,
    reads: BufReader<DuplexStream>,
    next_id: u64,
}

impl Wire {
    async fn over(server: HyllaServer) -> Self {
        use rmcp::ServiceExt as _;
        let (mut writes, server_reads) = tokio::io::duplex(1 << 20);
        let (server_writes, client_reads) = tokio::io::duplex(1 << 20);
        let mut reads = BufReader::new(client_reads);
        let served = server.clone();
        let (running, ()) = tokio::join!(served.serve((server_reads, server_writes)), async {
            send(
                &mut writes,
                &json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": "card-patch-test", "version": "0.1.0"},
                    },
                }),
            )
            .await;
            let init = line(&mut reads).await;
            assert_eq!(init["id"], json!(1), "{init}");
            send(
                &mut writes,
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            )
            .await;
        });
        Self {
            server,
            _running: running.expect("handshake"),
            writes,
            reads,
            next_id: 2,
        }
    }

    /// The tool's structured reply, or its refusal as the agent receives it.
    async fn call(&mut self, name: &str, arguments: Value) -> Result<Value, Value> {
        let id = self.next_id;
        self.next_id += 1;
        send(
            &mut self.writes,
            &json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            }),
        )
        .await;
        let reply = loop {
            let next = line(&mut self.reads).await;
            if next["id"] == json!(id) {
                break next;
            }
        };
        if let Some(error) = reply.get("error") {
            return Err(error.clone());
        }
        let result = &reply["result"];
        if result["isError"] == json!(true) {
            return Err(result.clone());
        }
        Ok(result["structuredContent"].clone())
    }

    async fn ok(&mut self, name: &str, arguments: Value) -> Value {
        match self.call(name, arguments).await {
            Ok(reply) => reply,
            Err(refusal) => panic!("{name} must succeed: {refusal}"),
        }
    }

    async fn refused(&mut self, name: &str, arguments: Value) -> Value {
        match self.call(name, arguments).await {
            Ok(reply) => panic!("{name} must be refused: {reply}"),
            Err(refusal) => refusal,
        }
    }

    fn work(&self) -> &WorkGraph {
        self.server.work_for("test").expect("work.db")
    }

    async fn card(&mut self, key: &str) -> Value {
        self.ok(
            "hylla_card_get",
            json!({"card_id": key, "include_threads": false}),
        )
        .await
    }

    async fn version(&mut self, key: &str) -> String {
        self.card(key).await["version"]
            .as_str()
            .expect("a version")
            .to_owned()
    }

    async fn body(&mut self, key: &str) -> String {
        self.card(key).await["body"]
            .as_str()
            .expect("a body")
            .to_owned()
    }

    /// The links the card holds as stored: what an edit must leave byte for byte.
    async fn stored_links(&self, key: &str) -> Vec<hylla_work::Link> {
        let id = self
            .work()
            .id_for(WorkNodeKind::Card, key)
            .expect("card id");
        self.work().node(&id).await.expect("card").links
    }

    /// The address of the unit of `kind` starting on `line`, as `hylla_card_outline` gives
    /// it: what an op names to change it.
    async fn unit(&mut self, key: &str, kind: &str, line: usize) -> Value {
        let outline = self
            .ok("hylla_card_outline", json!({"card_key": key}))
            .await;
        let units = outline["units"].as_array().expect("units");
        // A hash the tool computes its own way would let a patch match bytes bage never
        // anchored; each one must be bage's over exactly that unit's byte span, which can
        // hold its trailing break or start after a list marker, so whole lines would not do.
        let body = self.body(key).await;
        for u in units {
            let start =
                usize::try_from(u["start_byte"].as_u64().expect("a start byte")).expect("a byte");
            let end =
                usize::try_from(u["end_byte"].as_u64().expect("an end byte")).expect("a byte");
            assert!(
                start <= end && end <= body.len(),
                "a span inside the text: {u}"
            );
            assert_eq!(
                u["region_hash"],
                json!(hylla_gdd::text_units::hash_region(
                    body.as_bytes(),
                    start,
                    end
                )),
                "bage's hash of bytes {start}..{end}: {u}"
            );
        }
        let found = units
            .iter()
            .find(|u| u["kind"] == json!(kind) && u["start_line"] == json!(line))
            .unwrap_or_else(|| panic!("no {kind} at line {line}: {outline}"));
        let hash = found["region_hash"].as_str().expect("a region hash");
        assert_eq!(hash.len(), 16, "an xxHash64 in hex: {found}");
        json!({
            "region_hash": hash,
            "lines": {"start": found["start_line"], "end": found["end_line"]},
        })
    }

    async fn patch(&mut self, key: &str, version: &str, ops: Value) -> Result<Value, Value> {
        self.call(
            "hylla_card_patch",
            json!({"card_key": key, "author": ORCH, "version": version, "ops": ops}),
        )
        .await
    }
}

fn code(refusal: &Value) -> &str {
    refusal["data"]["hylla_error"].as_str().unwrap_or_default()
}

/// A board on real files with a project holding `notes.md`, the shipped columns plus the
/// user's `deferred` and `shipped`, `done` and `deferred` declared settled, and `builder`
/// known to the board.
struct World {
    _dir: tempfile::TempDir,
    project: PathBuf,
    settings: hylla_settings::SettingsDb,
    work_db: Utf8PathBuf,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("real");
        let project = base.join("project");
        std::fs::create_dir(&project).expect("project");
        std::fs::write(
            project.join("notes.md"),
            b"line 1\nline 2\nline 3\nline 4\nline 5\n",
        )
        .expect("notes");
        // Apart from the project: nothing in Hylla's own data folder is ever attached.
        let data = base.join("data");
        std::fs::create_dir(&data).expect("data");
        let work_db = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8");
        let settings = hylla_settings::SettingsDb::open(work_db.with_file_name("settings.db"))
            .await
            .expect("settings.db");
        hylla_work::board_columns(&settings).await.expect("columns");
        settings
            .board_column_add("deferred", Some("Deferred"))
            .await
            .expect("deferred");
        settings
            .board_column_add("shipped", Some("Shipped"))
            .await
            .expect("shipped");
        // Which columns settle a card is the board's declaration; these are the user's own.
        declare_settled(&settings, &["done", "deferred"]).await;
        // `hylla_board_pending` refuses a board with no declared delivery policy.
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        settings
            .board_identity_bind("builder", BUILDER)
            .await
            .expect("builder bound");
        Self {
            _dir: dir,
            project,
            settings,
            work_db,
        }
    }

    async fn work(&self) -> WorkGraph {
        WorkGraph::open_at(&self.work_db, &cascade())
            .await
            .expect("work.db")
    }

    async fn wire(&self) -> Wire {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("storage");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_work(self.work().await)
            .with_work_limits(WorkLimits::resolve(&cascade()).expect("limits"))
            .with_settings(self.settings.clone())
            .with_working_dir(&self.project)
            .with_board_channel(crate::board_channel::BoardChannel::new(
                Duration::from_millis(1),
                Author::new(SESSION).expect("author"),
                None,
            ));
        Wire::over(server).await
    }

    async fn card(&self, key: &str, column: &str, body: &str) -> WorkNode {
        self.work()
            .await
            .create_card(
                NewCard {
                    key: key.into(),
                    author: Author::new(ORCH).expect("author"),
                    title: key.into(),
                    column: column.into(),
                    body: body.into(),
                    to: vec!["builder".into()],
                },
                &hylla_work::DeclaredColumns::new(COLUMNS).expect("columns"),
            )
            .await
            .expect("card")
    }

    fn notes(&self) -> String {
        self.project.join("notes.md").display().to_string()
    }
}

fn joined(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn owned(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|l| (*l).to_owned()).collect()
}

fn card_link(key: &str, card: &str) -> Value {
    json!({"key": key, "target": {"kind": "card", "card_id": card}})
}

/// A small card: a heading, a three-row table and a two-item list. Lines are 1-based.
fn small_table() -> Vec<String> {
    owned(&[
        "# Plan",
        "",
        "| key | state |",
        "| --- | --- |",
        "| a | open |",
        "| b | open |",
        "| c | open |",
        "",
        "- one",
        "- two",
    ])
}

/// A PROGRESS-sized text: a heading, a paragraph naming the file and the person links, a
/// table of `rows` rows each linking one of `keys`, and a notes section. Row `r` sits on
/// line `ROW0 + r`.
fn progress_lines(rows: usize, keys: &[String]) -> Vec<String> {
    let mut lines = owned(&[
        "# Progress",
        "",
        "Where each lane stands. See [notes](./ref/notes), over to [builder](./ref/who).",
        "",
        "| lane | state | card |",
        "| --- | --- | --- |",
    ]);
    for row in 0..rows {
        let key = &keys[row % keys.len()];
        lines.push(format!(
            "| lane-{row:03} | running | [{key}](./ref/{key}) |"
        ));
    }
    lines.push(String::new());
    lines.push("## Notes".to_owned());
    lines.push(String::new());
    for row in 0..12 {
        lines.push(format!("- note {row}: kept as written"));
    }
    lines
}
const ROW0: usize = 7;

/// The done-when test. A patch on a PROGRESS-sized card, a table of 150 rows and 102
/// links, changes one row: read back, every other byte of the text and every link is as
/// it was, including a file link whose file changed since it was pinned.
#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread")]
async fn a_patch_on_a_progress_sized_card_changes_one_row_and_nothing_else() {
    let w = World::new().await;
    let keys: Vec<String> = (0..100).map(|i| format!("t-{i:03}")).collect();
    for key in &keys {
        w.card(key, "backlog", "target").await;
    }
    let lines = progress_lines(150, &keys);
    w.card("progress", "backlog", "initial").await;
    let mut wire = w.wire().await;
    let mut links: Vec<Value> = keys.iter().map(|k| card_link(k, k)).collect();
    links.push(json!({"key": "notes", "target": {"kind": "file", "path": w.notes(), "lines": {"start": 2, "end": 3}}}));
    links.push(json!({"key": "who", "target": {"kind": "person", "name": "builder"}}));
    let version = wire.version("progress").await;
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "progress", "author": ORCH, "version": version, "body":joined(&lines), "links": links}),
    )
    .await;
    // A link resent now would pin these bytes, not the ones it was made on.
    std::fs::write(
        w.project.join("notes.md"),
        b"line 1\nmoved 2\nmoved 3\nline 4\n",
    )
    .expect("the file changes");

    let before = wire.card("progress").await;
    let stored = wire.stored_links("progress").await;
    assert_eq!(stored.len(), 102, "the control holds every link");
    let row = 42;
    let unit = wire.unit("progress", "pipe_table_row", ROW0 + row).await;
    let version = before["version"].as_str().expect("version").to_owned();
    let new_row = "| lane-042 | done | [t-042](./ref/t-042) |";
    let committed = commits(wire.work());
    wire.patch(
        "progress",
        &version,
        json!([{"op": "replace", "unit": unit, "text": new_row}]),
    )
    .await
    .expect("the patch lands");
    assert_eq!(
        commits(wire.work()),
        committed + 1,
        "a patch is one card write"
    );

    let after = wire.card("progress").await;
    let mut expected = lines.clone();
    expected[ROW0 + row - 1] = new_row.to_owned();
    assert_eq!(
        after["body"],
        json!(joined(&expected)),
        "only the one row moved"
    );
    assert_ne!(after["version"], before["version"], "a new version");
    assert_eq!(
        after["links"], before["links"],
        "every link reads as it did"
    );
    assert_eq!(
        after["attachments"], before["attachments"],
        "no file pinned again"
    );
    assert_eq!(
        wire.stored_links("progress").await,
        stored,
        "every stored link is byte for byte the one made"
    );
}

/// A patch names the version it read, and always must: a card changed since, even only
/// moved, refuses the whole patch as drift; a patch naming no version is refused. Nothing
/// is written either way.
#[tokio::test(flavor = "multi_thread")]
async fn a_patch_on_a_card_changed_since_it_was_read_is_refused_as_drift() {
    let w = World::new().await;
    w.card("plan", "backlog", &joined(&small_table())).await;
    let mut wire = w.wire().await;
    let read = wire.version("plan").await;
    let unit = wire.unit("plan", "pipe_table_row", 5).await;
    wire.ok(
        "hylla_card_move",
        json!({"card_key": "plan", "author": ORCH, "column": "ready"}),
    )
    .await;
    let moved = wire.version("plan").await;
    assert_ne!(read, moved, "the control: a move makes a version");

    let committed = commits(wire.work());
    let refusal = wire
        .patch(
            "plan",
            &read,
            json!([{"op": "replace", "unit": unit, "text": "| a | done |"}]),
        )
        .await
        .expect_err("a stale version");
    assert_eq!(code(&refusal), "drift", "{refusal}");
    assert_eq!(commits(wire.work()), committed, "a refusal commits nothing");
    assert_eq!(wire.body("plan").await, joined(&small_table()));
    assert_eq!(wire.version("plan").await, moved, "nothing written");

    let unanchored = wire
        .refused(
            "hylla_card_patch",
            json!({"card_key": "plan", "author": ORCH,
                   "ops": [{"op": "replace", "unit": unit, "text": "| a | done |"}]}),
        )
        .await;
    // Refused by the argument shape itself, before any read or write, so an agent sees
    // which field it left out: rmcp answers a parameter its serde parse refuses as a tool
    // error whose text names the missing field.
    assert_eq!(
        unanchored["isError"],
        json!(true),
        "a tool error: {unanchored}"
    );
    assert!(
        unanchored["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("missing field `version`"),
        "a patch must name its version: {unanchored}"
    );
    assert_eq!(commits(wire.work()), committed, "a refusal commits nothing");
    assert_eq!(wire.version("plan").await, moved, "nothing written");
}

/// A unit whose text changed since its hash was read refuses the whole patch, naming that
/// unit, though the version is current; the patch's other, sound op is not written.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_unit_hash_refuses_the_whole_patch_naming_the_unit() {
    let w = World::new().await;
    w.card("plan", "backlog", &joined(&small_table())).await;
    let mut wire = w.wire().await;
    let sound = wire.unit("plan", "pipe_table_row", 5).await;
    let stale = wire.unit("plan", "pipe_table_row", 6).await;
    let mut rewritten = small_table();
    rewritten[5] = "| b | taken |".to_owned();
    let version = wire.version("plan").await;
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "plan", "author": ORCH, "version": version, "body": joined(&rewritten)}),
    )
    .await;
    let current = wire.version("plan").await;

    let refusal = wire
        .patch(
            "plan",
            &current,
            json!([
                {"op": "replace", "unit": sound, "text": "| a | done |"},
                {"op": "replace", "unit": stale, "text": "| b | done |"},
            ]),
        )
        .await
        .expect_err("a unit changed since");
    assert_eq!(code(&refusal), "unit-conflict", "{refusal}");
    let hash = stale["region_hash"].as_str().expect("hash");
    assert!(
        refusal.to_string().contains(hash),
        "names the unit: {refusal}"
    );
    assert_eq!(
        wire.body("plan").await,
        joined(&rewritten),
        "the sound op is not written"
    );
    assert_eq!(wire.version("plan").await, current, "nothing written");
}

/// Two units with the same text share a hash. Named by hash alone, the patch refuses
/// rather than guess; named with its lines, it changes that unit only.
#[tokio::test(flavor = "multi_thread")]
async fn an_ambiguous_unit_is_refused_and_its_lines_settle_it() {
    let w = World::new().await;
    let twins = owned(&[
        "| key | n |",
        "| --- | --- |",
        "| same | 1 |",
        "| same | 1 |",
        "| other | 2 |",
    ]);
    w.card("twins", "backlog", &joined(&twins)).await;
    let mut wire = w.wire().await;
    let first = wire.unit("twins", "pipe_table_row", 3).await;
    let second = wire.unit("twins", "pipe_table_row", 4).await;
    assert_eq!(
        first["region_hash"], second["region_hash"],
        "the control: twins hash alike"
    );
    let version = wire.version("twins").await;

    let refusal = wire
        .patch(
            "twins",
            &version,
            json!([{"op": "replace", "unit": {"region_hash": second["region_hash"]}, "text": "| same | 9 |"}]),
        )
        .await
        .expect_err("two units hold this hash");
    assert_eq!(code(&refusal), "unit-ambiguous", "{refusal}");
    assert_eq!(wire.body("twins").await, joined(&twins));
    assert_eq!(wire.version("twins").await, version, "nothing written");

    wire.patch(
        "twins",
        &version,
        json!([{"op": "replace", "unit": second, "text": "| same | 9 |"}]),
    )
    .await
    .expect("its lines settle which");
    let mut expected = twins.clone();
    expected[3] = "| same | 9 |".to_owned();
    assert_eq!(wire.body("twins").await, joined(&expected));
}

/// Each op kind changes its unit and no other byte: `replace` its text, `insert_after`
/// and `insert_before` a new line beside it, `remove` its line. Each patch reads afresh.
#[tokio::test(flavor = "multi_thread")]
async fn each_op_kind_changes_only_its_unit() {
    let w = World::new().await;
    w.card("plan", "backlog", &joined(&small_table())).await;
    let mut wire = w.wire().await;
    let mut expected = small_table();

    for (op, line, text) in [
        ("replace", 5, Some("| a | done |")),
        ("insert_after", 6, Some("| b2 | new |")),
        ("insert_before", 8, Some("| bc | new |")),
        ("remove", 6, None),
    ] {
        let unit = wire.unit("plan", "pipe_table_row", line).await;
        let version = wire.version("plan").await;
        let mut item = json!({"op": op, "unit": unit});
        if let Some(text) = text {
            item["text"] = json!(text);
        }
        wire.patch("plan", &version, json!([item]))
            .await
            .unwrap_or_else(|refusal| panic!("{op}: {refusal}"));
        let at = line - 1;
        match (op, text) {
            ("replace", Some(text)) => expected[at] = text.to_owned(),
            ("insert_after", Some(text)) => expected.insert(at + 1, text.to_owned()),
            ("insert_before", Some(text)) => expected.insert(at, text.to_owned()),
            ("remove", None) => {
                expected.remove(at);
            }
            other => unreachable!("{other:?}"),
        }
        assert_eq!(wire.body("plan").await, joined(&expected), "after {op}");
    }
    assert_eq!(
        expected[4..8],
        owned(&[
            "| a | done |",
            "| b2 | new |",
            "| bc | new |",
            "| c | open |"
        ])[..],
        "the control: the four ops did what they say"
    );
}

/// A tick box is its list item's own text: ticking one item through the served tool
/// changes that line alone, and the other items, ticked or not, keep their bytes.
#[tokio::test(flavor = "multi_thread")]
async fn ticking_one_checkbox_changes_only_its_line() {
    let w = World::new().await;
    let tasks = owned(&["# Tasks", "", "- [ ] one", "- [x] two", "- [ ] three"]);
    w.card("tasks", "backlog", &joined(&tasks)).await;
    let mut wire = w.wire().await;
    let unit = wire.unit("tasks", "list_item", 5).await;
    let version = wire.version("tasks").await;
    wire.patch(
        "tasks",
        &version,
        json!([{"op": "replace", "unit": unit, "text": "- [x] three"}]),
    )
    .await
    .expect("the tick lands");
    let mut expected = tasks.clone();
    expected[4] = "- [x] three".to_owned();
    assert_eq!(wire.body("tasks").await, joined(&expected));
}

/// Only the card's author, or an editor it names, changes its text: a patch by anyone else
/// is refused and writes nothing. The control: the same patch by the author lands.
#[tokio::test(flavor = "multi_thread")]
async fn a_patch_by_someone_not_the_author_is_refused() {
    let w = World::new().await;
    w.card("plan", "backlog", &joined(&small_table())).await;
    let mut wire = w.wire().await;
    let unit = wire.unit("plan", "pipe_table_row", 5).await;
    let version = wire.version("plan").await;
    let refusal = wire
        .refused(
            "hylla_card_patch",
            json!({"card_key": "plan", "author": "nobody-on-this-board", "version": version,
                   "ops": [{"op": "replace", "unit": unit, "text": "| a | done |"}]}),
        )
        .await;
    assert_eq!(
        wire.version("plan").await,
        version,
        "nothing written: {refusal}"
    );
    wire.patch(
        "plan",
        &version,
        json!([{"op": "replace", "unit": unit, "text": "| a | done |"}]),
    )
    .await
    .expect("the control: the author's patch lands");
}

/// A card holding a file link pinned to bytes since changed, a card link and a person
/// link, and the stored links as made.
async fn linked_card(w: &World, wire: &mut Wire) -> Vec<hylla_work::Link> {
    w.card("other", "backlog", "other").await;
    w.card("added", "backlog", "added").await;
    w.card("linked", "backlog", "initial").await;
    let version = wire.version("linked").await;
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "linked", "author": ORCH, "version": version, "body":"[notes](./ref/f), [other](./ref/c), [builder](./ref/p)\n", "links": [
            {"key": "f", "target": {"kind": "file", "path": w.notes(), "lines": {"start": 2, "end": 3}}},
            card_link("c", "other"),
            {"key": "p", "target": {"kind": "person", "name": "builder"}},
        ]}),
    )
    .await;
    std::fs::write(w.project.join("notes.md"), b"rewritten\n").expect("the file changes");
    let stored = wire.stored_links("linked").await;
    assert_eq!(stored.len(), 3, "the control holds all three");
    stored
}

/// `links_add` adds by key and leaves every stored link byte for byte: the file keeps its
/// pin though its bytes changed, the person their id. A patch that names no links leaves
/// them all.
#[tokio::test(flavor = "multi_thread")]
async fn links_add_keeps_every_other_link_byte_for_byte() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    let stored = linked_card(&w, &mut wire).await;
    let attachments = wire.card("linked").await["attachments"].clone();

    let version = wire.version("linked").await;
    let unit = wire.unit("linked", "paragraph", 1).await;
    wire.ok(
        "hylla_card_patch",
        json!({"card_key": "linked", "author": ORCH, "version": version, "ops": [{"op":"replace","unit":unit,"text":"[notes](./ref/f), [other](./ref/c), [builder](./ref/p) [added](./ref/n)"}],
               "links_add": [card_link("n", "added")]}),
    )
    .await;
    let now = wire.stored_links("linked").await;
    assert_eq!(now.len(), 4, "{now:?}");
    assert_eq!(now[..3], stored[..], "the three made stay as made");
    assert_eq!(now[3].key, "n");
    assert_eq!(
        wire.card("linked").await["attachments"],
        attachments,
        "no file pinned again"
    );

    let unit = wire.unit("linked", "paragraph", 1).await;
    let version = wire.version("linked").await;
    wire.patch(
        "linked",
        &version,
        json!([{"op": "replace", "unit": unit, "text": "[notes](./ref/f) and [other](./ref/c) [builder](./ref/p) [added](./ref/n)"}]),
    )
    .await
    .expect("a text-only patch");
    assert_eq!(
        wire.stored_links("linked").await,
        now,
        "omitted links: no change"
    );
}

/// `links_remove` takes out the named key and no other; a key the card does not hold is
/// refused, and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn links_remove_takes_out_only_the_named_key() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    let stored = linked_card(&w, &mut wire).await;

    let version = wire.version("linked").await;
    let unit = wire.unit("linked", "paragraph", 1).await;
    wire.ok(
        "hylla_card_patch",
        json!({"card_key": "linked", "author": ORCH, "version": version, "ops": [{"op":"replace","unit":unit,"text":"[notes](./ref/f) [builder](./ref/p)"}],
               "links_remove": ["c"]}),
    )
    .await;
    let now = wire.stored_links("linked").await;
    assert_eq!(now, vec![stored[0].clone(), stored[2].clone()]);

    let version = wire.version("linked").await;
    let refusal = wire
        .refused(
            "hylla_card_patch",
            json!({"card_key": "linked", "author": ORCH, "version": version, "ops": [],
                   "links_remove": ["nope"]}),
        )
        .await;
    assert_eq!(code(&refusal), "link-key-unknown", "{refusal}");
    assert!(refusal.to_string().contains("nope"), "{refusal}");
    assert_eq!(wire.version("linked").await, version, "nothing written");
}

/// A key already on the card is refused on add, with nothing written, so an add never
/// replaces a link in passing.
#[tokio::test(flavor = "multi_thread")]
async fn links_add_with_a_taken_key_is_refused() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    let stored = linked_card(&w, &mut wire).await;
    let version = wire.version("linked").await;
    let refusal = wire
        .refused(
            "hylla_card_patch",
            json!({"card_key": "linked", "author": ORCH, "version": version, "ops": [],
                   "links_add": [card_link("f", "added")]}),
        )
        .await;
    assert_eq!(code(&refusal), "link-key-taken", "{refusal}");
    let said = refusal["message"].as_str().unwrap_or_default();
    assert!(
        said.contains("`f`") || said.contains("\"f\""),
        "names the key: {refusal}"
    );
    assert_eq!(wire.stored_links("linked").await, stored);
    assert_eq!(wire.version("linked").await, version, "nothing written");
}

/// A comment on `card` addressed to this serve's session, so it can be acked.
async fn addressed_comment(w: &World, card: &WorkNode, key: &str) -> String {
    w.work()
        .await
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.into(),
                author: Author::new("builder").expect("author"),
                body: "for orch".into(),
                to: vec![SESSION.into()],
            },
            &[(hylla_work::WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment")
        .id
        .to_string()
}

async fn unread(wire: &mut Wire, item: &str) -> bool {
    wire.ok("hylla_board_pending", json!({})).await["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|i| i["item_id"] == json!(item) && i["received"] == json!(false))
}

/// `hylla_board_batch` takes `edit` and `ack`: one batch renames a card, patches a row,
/// adds a link and acks a comment, each landed.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_edits_and_acks_together() {
    let w = World::new().await;
    w.card("added", "backlog", "added").await;
    let card = w.card("plan", "backlog", &joined(&small_table())).await;
    let item = addressed_comment(&w, &card, "for-orch").await;
    let mut wire = w.wire().await;
    assert!(unread(&mut wire, &item).await, "the control: unread");
    let unit = wire.unit("plan", "pipe_table_row", 5).await;
    let version = wire.version("plan").await;

    let out = wire
        .ok(
            "hylla_board_batch",
            json!({"author": ORCH, "items": [
                {"op": "edit", "card_key": "plan", "version": version, "title": "Plan, renamed",
                 "patch": [{"op": "replace", "unit": unit, "text": "| [a](./ref/n) | done |"}],
                 "links_add": [card_link("n", "added")]},
                {"op": "ack", "card_key": "plan", "item_id": item},
            ]}),
        )
        .await;
    for landed in out["items"].as_array().expect("items") {
        assert_eq!(landed["status"], json!("landed"), "{landed}");
    }
    let read = wire.card("plan").await;
    assert_eq!(read["title"], json!("Plan, renamed"));
    let mut expected = small_table();
    expected[4] = "| [a](./ref/n) | done |".to_owned();
    assert_eq!(read["body"], json!(joined(&expected)));
    assert_eq!(read["links"][0]["key"], json!("n"));
    assert!(!unread(&mut wire, &item).await, "acked");
}

/// Every batch item is checked before any is written: an edit whose unit is stale, or an
/// ack of an item not on its card, refuses the batch at its index, and the items before it
/// are not written.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_with_one_bad_edit_or_ack_writes_nothing() {
    let w = World::new().await;
    let card = w.card("plan", "backlog", &joined(&small_table())).await;
    let elsewhere = w.card("elsewhere", "backlog", "elsewhere").await;
    let foreign = addressed_comment(&w, &elsewhere, "on-elsewhere").await;
    let mine = addressed_comment(&w, &card, "on-plan").await;
    let mut wire = w.wire().await;
    let unit = wire.unit("plan", "pipe_table_row", 5).await;
    let version = wire.version("plan").await;
    let mut stale = unit.clone();
    stale["region_hash"] = json!("0000000000000000");

    let edit = |unit: &Value| {
        json!({"op": "edit", "card_key": "plan", "version": version,
               "patch": [{"op": "replace", "unit": unit, "text": "| a | done |"}]})
    };
    for (items, bad, expected) in [
        (
            json!([
                {"op": "create", "card_key": "fresh", "column": "backlog", "title": "Fresh", "body": "fresh"},
                edit(&stale),
            ]),
            "a stale unit",
            "unit-conflict",
        ),
        (
            json!([edit(&unit), {"op": "ack", "card_key": "plan", "item_id": foreign}]),
            "an ack of an item on another card",
            "item-not-on-card",
        ),
        (
            json!([{"op": "ack", "card_key": "plan", "item_id": mine},
                   {"op": "edit", "card_key": "plan", "version": "00000000-0000-4000-8000-000000000000",
                    "patch": [{"op": "replace", "unit": unit, "text": "| a | done |"}]}]),
            "an edit of a version never read",
            "version-unknown",
        ),
    ] {
        let committed = commits(wire.work());
        let refusal = wire
            .refused("hylla_board_batch", json!({"author": ORCH, "items": items}))
            .await;
        assert_eq!(refusal["data"]["batch_index"], json!(1), "{bad}: {refusal}");
        // The item's own refusal, so the agent knows what to fix, not only where.
        assert_eq!(code(&refusal), expected, "{bad}: {refusal}");
        assert_eq!(
            commits(wire.work()),
            committed,
            "{bad}: a refused batch commits nothing"
        );
        assert_eq!(
            wire.version("plan").await,
            version,
            "{bad}: nothing written"
        );
        assert_eq!(wire.body("plan").await, joined(&small_table()), "{bad}");
        assert!(unread(&mut wire, &mine).await, "{bad}: no ack written");
        let fresh = wire
            .call("hylla_card_get", json!({"card_id": "fresh"}))
            .await;
        assert!(fresh.is_err(), "{bad}: no card made: {fresh:?}");
    }
}

/// An edit of a card an earlier item in the same batch names would land on a version that
/// item made stale, so it is refused before anything is written. The control: the same edit
/// first, then the comment, lands.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_edit_after_another_item_on_its_card_is_refused() {
    let w = World::new().await;
    w.card("plan", "backlog", &joined(&small_table())).await;
    let mut wire = w.wire().await;
    let unit = wire.unit("plan", "pipe_table_row", 5).await;
    let version = wire.version("plan").await;
    let edit = json!({"op": "edit", "card_key": "plan", "version": version,
                      "patch": [{"op": "replace", "unit": unit, "text": "| a | done |"}]});
    let comment = json!({"op": "comment", "card_key": "plan", "body": "noted", "notify": false});

    let committed = commits(wire.work());
    let refusal = wire
        .refused(
            "hylla_board_batch",
            json!({"author": ORCH, "items": [comment, edit]}),
        )
        .await;
    assert_eq!(code(&refusal), "edit-after-batch-item", "{refusal}");
    assert_eq!(commits(wire.work()), committed, "nothing written");

    wire.ok(
        "hylla_board_batch",
        json!({"author": ORCH, "items": [edit, comment]}),
    )
    .await;
    let mut expected = small_table();
    expected[4] = "| a | done |".to_owned();
    assert_eq!(wire.body("plan").await, joined(&expected));
}

/// Four target cards, one per way a card's work can stand, and a card linking each.
async fn guarded_card(w: &World, wire: &mut Wire) {
    w.card("open-card", "backlog", "open").await;
    w.card("done-card", "done", "done").await;
    w.card("archived-card", "backlog", "archived").await;
    w.card("deferred-card", "deferred", "deferred").await;
    wire.ok(
        "hylla_card_archive",
        json!({"card_key": "archived-card", "author": ORCH}),
    )
    .await;
    w.card("source", "backlog", "initial").await;
    let version = wire.version("source").await;
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "source", "author": ORCH, "version": version, "body":"[o](./ref/k-open) [d](./ref/k-done) [a](./ref/k-archived) [f](./ref/k-deferred)\n", "links": all_four()}),
    )
    .await;
    assert_eq!(wire.stored_links("source").await.len(), 4, "the control");
}

fn all_four() -> Value {
    json!([
        card_link("k-open", "open-card"),
        card_link("k-done", "done-card"),
        card_link("k-archived", "archived-card"),
        card_link("k-deferred", "deferred-card"),
    ])
}

/// An edit that resends the text and every link but one, the one to a card still open, is
/// refused naming that card, as is one clearing every link; nothing is written. Dropping
/// the links to the Done, Archived and Deferred cards passes.
#[tokio::test(flavor = "multi_thread")]
async fn a_resent_edit_dropping_a_link_to_an_open_card_is_refused_naming_it() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    guarded_card(&w, &mut wire).await;
    let stored = wire.stored_links("source").await;
    let version = wire.version("source").await;

    for (links, what) in [
        (
            json!([
                card_link("k-done", "done-card"),
                card_link("k-archived", "archived-card"),
                card_link("k-deferred", "deferred-card"),
            ]),
            "every link but the open one",
        ),
        (json!([]), "no links at all"),
    ] {
        let refusal = wire
            .refused(
                "hylla_card_edit",
                json!({"card_key": "source", "author": ORCH, "version": version,
                       "body": "[o](./ref/k-open), resent\n", "links": links}),
            )
            .await;
        let said = refusal.to_string();
        assert_eq!(code(&refusal), "link-drop-open", "{what}: {refusal}");
        assert!(said.contains("open-card"), "{what}: names the card: {said}");
        for settled in ["done-card", "archived-card", "deferred-card"] {
            assert!(
                !said.contains(settled),
                "{what}: names only open cards: {said}"
            );
        }
        assert_eq!(
            wire.version("source").await,
            version,
            "{what}: nothing written"
        );
        assert_eq!(wire.stored_links("source").await, stored, "{what}");
    }

    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "source", "author": ORCH, "version": version,
               "body": "[o](./ref/k-open), resent\n",
               "links": [card_link("k-open", "open-card")]}),
    )
    .await;
    assert_eq!(
        wire.stored_links("source").await,
        vec![stored[0].clone()],
        "the settled cards' links dropped"
    );
}

/// The one way to drop a link to an open card is to name it: `links_remove` does, on the
/// patch tool and on a batch edit alike.
#[tokio::test(flavor = "multi_thread")]
async fn an_explicit_links_remove_of_an_open_card_passes() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    guarded_card(&w, &mut wire).await;
    let stored = wire.stored_links("source").await;

    let version = wire.version("source").await;
    let committed = commits(wire.work());
    let unit = wire.unit("source", "paragraph", 1).await;
    wire.ok(
        "hylla_card_patch",
        json!({"card_key": "source", "author": ORCH, "version": version, "ops": [{"op":"replace","unit":unit,"text":"[d](./ref/k-done) [a](./ref/k-archived) [f](./ref/k-deferred)"}],
               "links_remove": ["k-open"]}),
    )
    .await;
    assert_eq!(commits(wire.work()), committed + 1, "one card write");
    assert_eq!(wire.stored_links("source").await, stored[1..].to_vec());

    let version = wire.version("source").await;
    let committed = commits(wire.work());
    let unit = wire.unit("source", "paragraph", 1).await;
    wire.ok(
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "edit", "card_key": "source", "version": version, "patch": [{"op":"replace","unit":unit,"text":"[a](./ref/k-archived) [f](./ref/k-deferred)"}], "links_remove": ["k-done"]},
        ]}),
    )
    .await;
    assert_eq!(
        commits(wire.work()),
        committed + 1,
        "a batch edit is one card write"
    );
    assert_eq!(wire.stored_links("source").await, stored[2..].to_vec());
}

/// Only a declared column settles a card: one in a column the board holds but never
/// declared settled is open, so dropping its link is refused naming it. Declaring the
/// column settled is what lets the same drop pass.
#[tokio::test(flavor = "multi_thread")]
async fn a_column_not_declared_settled_does_not_let_a_drop_pass() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    w.card("shipped-card", "shipped", "shipped").await;
    w.card("source", "backlog", "initial").await;
    let version = wire.version("source").await;
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "source", "author": ORCH, "version": version,
               "body":"[s](./ref/k-shipped)\n", "links": [card_link("k-shipped", "shipped-card")]}),
    )
    .await;
    let version = wire.version("source").await;
    let committed = commits(wire.work());
    let drop_it = json!({"card_key": "source", "author": ORCH, "version": version,
                         "body": "resent\n", "links": []});

    let refusal = wire.refused("hylla_card_edit", drop_it.clone()).await;
    assert_eq!(code(&refusal), "link-drop-open", "{refusal}");
    assert!(
        refusal.to_string().contains("shipped-card"),
        "names the card: {refusal}"
    );
    assert_eq!(commits(wire.work()), committed, "nothing written");

    declare_settled(&w.settings, &["done", "deferred", "shipped"]).await;
    wire.ok("hylla_card_edit", drop_it).await;
    assert!(
        wire.stored_links("source").await.is_empty(),
        "the control: declared settled, the same drop passes"
    );
}

/// The most rows one card's text edit or patch may read, whatever the board's size.
const ONE_CARD_EDIT_ROWS: u64 = 20;

/// A card's key on the big board, as the fixture mints it.
fn big_board_key(index: usize) -> String {
    format!("{:-<36}", format!("{index:06}"))
}

/// What a patch and the link guard read on a board of real size: a PROGRESS-sized card of
/// 100 links among the fixture's cards and comments. The count is the file reader's own: it
/// leaves out each write's own reads through the writer connection.
///
/// The control is a whole head. A plain text edit of the same card is the baseline a patch
/// is held to; the edit resending all 100 links is the baseline the guard is held to, as it
/// looks up only the keys dropped.
#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread")]
async fn a_patch_and_the_link_guard_read_what_they_name_on_a_big_board() {
    let big_board::SettledBoard {
        path,
        work,
        dir: _dir,
        ..
    } = big_board::settled_board().await;
    let settings = hylla_settings::SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    hylla_work::board_columns(&settings).await.expect("columns");
    // This board holds no `deferred`, so `done` is the one settled column it can declare.
    declare_settled(&settings, &["done"]).await;
    // Indexes 4.. sit in backlog, running, blocked and done in turn: one in four is settled.
    let keys: Vec<String> = (4..104).map(big_board_key).collect();
    let lines = progress_lines(150, &keys);
    let body = joined(&lines).replace(
        " See [notes](./ref/notes), over to [builder](./ref/who).",
        "",
    );
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("storage");
    let server = HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_work(work)
        .with_work_limits(WorkLimits::resolve(&cascade()).expect("limits"))
        .with_settings(settings);
    let mut wire = Wire::over(server).await;
    let links: Vec<Value> = keys.iter().map(|k| card_link(k, k)).collect();
    wire.ok(
        "hylla_card_create",
        json!({"card_id": "progress", "author": ORCH, "column": "backlog",
               "title": "Progress", "body": body, "links": links}),
    )
    .await;
    let rows = |wire: &Wire| {
        wire.work()
            .reader_payload_row_count()
            .expect("the file's counter")
    };
    let whole_board = (big_board::CARDS + big_board::COMMENTS) as u64;

    let before = rows(&wire);
    wire.work().head().await.expect("the control");
    let whole = rows(&wire) - before;
    assert!(whole >= whole_board, "the counter sees a head: {whole}");

    let version = wire.version("progress").await;
    let before = rows(&wire);
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "progress", "author": ORCH, "version": version,
               "body": format!("{body}\nA plain edit.\n")}),
    )
    .await;
    let text_edit = rows(&wire) - before;
    eprintln!("hylla_card_edit text only payload_rows={text_edit}");

    let unit = wire.unit("progress", "pipe_table_row", ROW0 + 10).await;
    let version = wire.version("progress").await;
    let before = rows(&wire);
    wire.patch(
        "progress",
        &version,
        json!([{"op": "replace", "unit": unit, "text": "| lane-010 | done | x |"}]),
    )
    .await
    .expect("the patch lands");
    let patch = rows(&wire) - before;
    eprintln!("hylla_card_patch one row payload_rows={patch}");
    assert!(
        patch <= text_edit + 4,
        "a patch read {patch} rows, a text edit {text_edit}"
    );
    // One card's edit reads that card, never the board: none of its reads grows with the
    // board, so a bound far below its card count catches a read of every card.
    for (what, cost) in [("a text edit", text_edit), ("a one-row patch", patch)] {
        assert!(
            cost <= ONE_CARD_EDIT_ROWS,
            "{what} read {cost} rows on a {} card board",
            big_board::CARDS
        );
    }

    let version = wire.version("progress").await;
    let before = rows(&wire);
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "progress", "author": ORCH, "version": version, "links": links}),
    )
    .await;
    let resend = rows(&wire) - before;
    eprintln!("hylla_card_edit resending every link payload_rows={resend}");

    // Index 7 (keys[3]) is in done; index 4 (keys[0]) is in backlog.
    let version = wire.version("progress").await;
    let without = |gone: &str| -> Vec<Value> {
        links
            .iter()
            .filter(|l| l["key"] != json!(gone))
            .cloned()
            .collect()
    };
    let before = rows(&wire);
    wire.ok(
        "hylla_card_edit",
        json!({"card_key": "progress", "author": ORCH, "version": version,
               "body":body.replace(&format!("[{}](./ref/{})", keys[3], keys[3]), "done"), "links": without(&keys[3])}),
    )
    .await;
    let settled_drop = rows(&wire) - before;
    eprintln!("hylla_card_edit dropping a done card's link payload_rows={settled_drop}");
    assert!(
        settled_drop <= resend + 4,
        "the guard read {settled_drop} rows for one drop, a resend {resend}"
    );

    let version = wire.version("progress").await;
    let before = rows(&wire);
    let refusal = wire
        .refused(
            "hylla_card_edit",
            json!({"card_key": "progress", "author": ORCH, "version": version,
                   "links": without(&keys[0])}),
        )
        .await;
    let open_drop = rows(&wire) - before;
    eprintln!("hylla_card_edit refused dropping an open card's link payload_rows={open_drop}");
    assert_eq!(code(&refusal), "link-drop-open", "{refusal}");
    assert!(
        open_drop <= resend + 4,
        "the guard read {open_drop} rows for one drop, a resend {resend}"
    );

    // A link change by key reads the card and the one target it names, never the board.
    let version = wire.version("progress").await;
    let unit = wire.unit("progress", "paragraph", 3).await;
    let before = rows(&wire);
    wire.ok(
        "hylla_card_patch",
        json!({"card_key": "progress", "author": ORCH, "version": version, "ops": [{"op":"replace", "unit":unit, "text":"[added](./ref/added)"}],
               "links_add": [card_link("added", &big_board_key(200))]}),
    )
    .await;
    let add = rows(&wire) - before;
    eprintln!("hylla_card_patch links_add payload_rows={add}");
    assert!(
        add <= patch + 4,
        "a links_add read {add} rows, a patch {patch}"
    );

    // Index 5 (keys[1]) is in running: open, and named, so the remove passes.
    let version = wire.version("progress").await;
    let unit = wire.unit("progress", "pipe_table_row", ROW0 + 1).await;
    let other = wire.unit("progress", "pipe_table_row", ROW0 + 101).await;
    let before = rows(&wire);
    wire.ok(
        "hylla_card_patch",
        json!({"card_key": "progress", "author": ORCH, "version": version, "ops": [{"op":"replace", "unit":unit, "text":"| lane-001 | done | x |"},{"op":"replace", "unit":other, "text":"| lane-101 | done | x |"}],
               "links_remove": [keys[1]]}),
    )
    .await;
    let remove = rows(&wire) - before;
    eprintln!("hylla_card_patch links_remove payload_rows={remove}");
    assert!(
        remove <= patch + 4,
        "a links_remove read {remove} rows, a patch {patch}"
    );

    for cost in [patch, settled_drop, open_drop, add, remove] {
        assert!(cost < whole_board / 10, "{cost} rows is a board scan");
    }
}

/// The link access check reads each target's own rows, not the board, and still keeps a card
/// in a column that is the person's alone out of an agent's reach: `links_add` to that card,
/// or to a comment on it, is refused exactly as a key or id that names nothing, on the patch
/// tool and on a batch `edit`, and nothing is written. A link to an open card is the control.
#[tokio::test(flavor = "multi_thread")]
async fn links_add_never_reaches_a_private_card_or_its_comments() {
    let w = World::new().await;
    w.settings
        .board_column_add("mine", None)
        .await
        .expect("a column");
    let secret = w
        .work()
        .await
        .create_card(
            NewCard {
                key: "secret-card".into(),
                author: Author::new("developer").expect("author"),
                title: "Mine".into(),
                column: "mine".into(),
                body: "b".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["mine"]).expect("columns"),
        )
        .await
        .expect("a card in it");
    let said = w
        .work()
        .await
        .create_entry(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "secret-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "mine".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, secret.id.clone())],
            hylla_work::EntryMeta::default(),
        )
        .await
        .expect("a comment on it");
    w.settings
        .board_column_set_private("mine", true)
        .await
        .expect("private");
    w.card("host", "backlog", "host").await;
    w.card("open", "backlog", "open").await;
    let mut wire = w.wire().await;
    let version = wire.version("host").await;
    let stored = wire.stored_links("host").await;
    let nil = "00000000-0000-7000-8000-000000000000";
    let comment_link = |id: &str| json!({"key": "m", "target": {"kind": "comment", "node_id": id}});

    // Each refusal as the agent reads it, with the name it was given blanked, so the
    // private target and one that names nothing can be compared word for word.
    let said = said.id.to_string();
    let unit = wire.unit("host", "paragraph", 1).await;
    let mut answers = Vec::new();
    for (named, link) in [
        ("secret-card", card_link("c", "secret-card")),
        ("no-such-card", card_link("c", "no-such-card")),
        (said.as_str(), comment_link(&said)),
        (nil, comment_link(nil)),
    ] {
        let ops = json!([{"op":"replace", "unit":unit, "text":format!("[target](./ref/{})", link["key"].as_str().unwrap())}]);
        let on_patch = wire
            .refused(
                "hylla_card_patch",
                json!({"card_key": "host", "author": ORCH, "version": version, "ops": ops,
                       "links_add": [link.clone()]}),
            )
            .await;
        let in_batch = wire
            .refused(
                "hylla_board_batch",
                json!({"author": ORCH, "items": [
                    {"op": "edit", "card_key": "host", "version": version,
                     "patch":ops, "links_add": [link]},
                ]}),
            )
            .await;
        for refusal in [on_patch, in_batch] {
            let words = refusal["message"]
                .as_str()
                .unwrap_or_default()
                .replace(named, "<name>");
            assert!(
                !words.contains("secret"),
                "names the private card: {refusal}"
            );
            assert!(
                !words.contains("Mine"),
                "names the private title: {refusal}"
            );
            answers.push((code(&refusal).to_owned(), words));
        }
    }
    let [
        card_patch,
        card_batch,
        gone_patch,
        gone_batch,
        cmt_patch,
        cmt_batch,
        nil_patch,
        nil_batch,
    ] = <[_; 8]>::try_from(answers).expect("eight answers");
    assert_eq!(card_patch.0, "card-not-found", "{card_patch:?}");
    assert_eq!(card_patch, gone_patch, "a private card reads as no card");
    assert_eq!(
        card_batch, gone_batch,
        "a private card reads as no card in a batch"
    );
    assert_eq!(cmt_patch.0, "link-invalid", "{cmt_patch:?}");
    assert_eq!(cmt_patch, nil_patch, "its comment reads as no comment");
    assert_eq!(
        cmt_batch, nil_batch,
        "its comment reads as no comment in a batch"
    );
    assert_eq!(wire.stored_links("host").await, stored);
    assert_eq!(wire.version("host").await, version, "nothing written");

    // The control: the same add to a card an agent sees lands.
    let unit = wire.unit("host", "paragraph", 1).await;
    wire.ok(
        "hylla_card_patch",
        json!({"card_key": "host", "author": ORCH, "version": version, "ops": [{"op":"replace","unit":unit,"text":"[open](./ref/c)"}],
               "links_add": [card_link("c", "open")]}),
    )
    .await;
    assert_eq!(wire.stored_links("host").await.len(), stored.len() + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_patch_checks_the_final_keys_before_a_batch_can_mint_a_person() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    let stored = linked_card(&w, &mut wire).await;
    let version = wire.version("linked").await;
    let unit = wire.unit("linked", "paragraph", 1).await;
    let err = wire
        .patch(
            "linked",
            &version,
            json!([{"op":"replace", "unit":unit, "text":"plain"}]),
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("Missing from text: c, f, p."),
        "{err}"
    );
    let err = wire.refused("hylla_card_patch", json!({"card_key":"linked", "author":ORCH, "version":version, "ops":[], "links_add":[card_link("n", "added")]})).await;
    assert!(err.to_string().contains("Missing from text: n."), "{err}");
    assert_eq!(
        w.settings.board_names().await.unwrap().id_of("developer"),
        None
    );
    let err = wire.refused("hylla_board_batch", json!({"author":ORCH,"items":[
        {"op":"comment", "card_key":"other", "body":"[person](./ref/d)", "to":["developer"], "links":[{"key":"d", "target":{"kind":"person","name":"developer"}}]},
        {"op":"edit", "card_key":"linked", "version":version, "patch":[], "links_remove":["f"]}
    ]})).await;
    let message = err.to_string();
    assert!(
        message.contains("item 1") && message.contains("Missing from links: f."),
        "{message}"
    );
    assert_eq!(
        w.settings.board_names().await.unwrap().id_of("developer"),
        None
    );
    assert_eq!(wire.version("linked").await, version);
    assert_eq!(wire.stored_links("linked").await, stored);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_question_with_a_missing_link_leaves_no_request_card() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    let before = wire.work().high_water().await.unwrap();
    let err = wire.refused("hylla_settings_request", json!({"calls":[{"tool":"hylla_settings_board_sessions_set", "arguments":{"shown_days":17}}],"reason":"[why](./ref/k)"})).await;
    assert_eq!(wire.work().high_water().await.unwrap(), before, "{err}");
    assert!(err.to_string().contains("Missing from links: k."), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_edit_can_resend_an_unchanged_mention_on_an_old_card() {
    let w = World::new().await;
    let mut wire = w.wire().await;
    let card = w.card("plan", "backlog", "plain").await;
    let mention = json!([{"key":"p","target":{"kind":"person","name":"builder"}}]);
    let version = wire.version("plan").await;
    wire.ok("hylla_card_edit", json!({"card_key":"plan","author":ORCH,"version":version,"body":"[builder](./ref/p)","links":mention})).await;
    let card = wire.work().node(&card.id).await.unwrap();
    let old = wire
        .work()
        .revise(&card, Author::new("developer").unwrap(), "plain")
        .await
        .unwrap();
    let version = wire.version("plan").await;
    wire.ok("hylla_card_edit", json!({"card_key":"plan","author":ORCH,"version":version,"title":"Renamed","links":mention})).await;
    let read = wire.work().node(&old.id).await.unwrap();
    assert_eq!(read.title.as_deref(), Some("Renamed"));
    assert_eq!(read.links, old.links);
}
