//! Through the real binary, over its real stdio transport: a compact board
//! listing that fits one reply, counts without rows, and one listing read from
//! several processes while the board changes. A write names a card by its whole
//! key; a read may give the start of one, and neither answers differently for
//! what is out of sight.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const ORCH: &str = "orchestrator";
const SEARCH: &str = "hylla_board_search";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    // The project serve works in, so a file attached here stays here and no
    // copy lands in the checkout the tests run from.
    std::fs::create_dir_all(dir.path().join(".git")).expect("a repository");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    Env {
        _dir: dir,
        data_dir,
    }
}

/// One call on its own serve session, as a separate process does it. Its input
/// stays open until the answer comes, as a real client's does: once input
/// closes, rmcp drains a call still running for only five seconds.
fn one(data_dir: &Path, name: &str, args: Value) -> Value {
    let mut child = settings_rows::hylla(data_dir)
        .arg("serve")
        .current_dir(
            data_dir
                .parent()
                .expect("the sandbox holds the data folder"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("stdin");
    let io = ServeIo::attach(&mut child);
    for line in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "board-listing-test", "version": "0.1.0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": name, "arguments": args}}),
    ] {
        send_line(&mut stdin, &line);
    }
    let answer = loop {
        let message = io.recv_response(&mut child, response_ceiling());
        if message["id"] == json!(2) {
            break message;
        }
    };
    drop(stdin);
    child.wait().expect("wait");
    answer
}

fn ok(data_dir: &Path, name: &str, args: Value) -> Value {
    let response = one(data_dir, name, args);
    assert!(response.get("error").is_none(), "{name}: {response}");
    assert_ne!(response["result"]["isError"], true, "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

fn refusal_code(response: &Value) -> &str {
    response["error"]["data"]["hylla_error"]
        .as_str()
        .unwrap_or_else(|| panic!("not a typed refusal: {response}"))
}

fn create(data_dir: &Path, key: &str, column: &str, body: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": column, "title": key, "body": body}),
    )
}

/// `hylla --json board search …`, its result.
fn cli_search(data_dir: &Path, args: &[&str]) -> Value {
    let output = settings_rows::hylla(data_dir)
        .args(["--json", "board", "search"])
        .args(args)
        .output()
        .expect("hylla board search");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    report["result"].clone()
}

fn set_private(data_dir: &Path, column: &str) {
    let output = settings_rows::hylla(data_dir)
        .args(["board", "column", "private", column, "true"])
        .output()
        .expect("hylla board column private");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn row_keys(row: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = row
        .as_object()
        .expect("row")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

/// With no `fields`, a row is what a listing needs and no match reasons; a
/// score comes only with a query that gives one.
#[test]
fn the_default_row_is_compact_on_mcp_and_cli() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "row-a", "backlog", "the heron flies");
    let listed = ok(dir, SEARCH, json!({}));
    assert_eq!(
        row_keys(&listed["cards"][0]),
        ["card_id", "column", "title", "updated_seq"]
    );
    let ranked = ok(dir, SEARCH, json!({"query": "heron"}));
    assert_eq!(
        row_keys(&ranked["cards"][0]),
        ["card_id", "column", "score", "title", "updated_seq"]
    );
    let cli = cli_search(dir, &[]);
    assert_eq!(cli["cards"], listed["cards"]);
}

/// Named fields return exactly those keys. An asked field with no value says
/// null, so "not asked" and "asked, and empty" differ. Reasons come when asked.
#[test]
fn named_fields_are_exact_and_an_unknown_one_refuses() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "row-a", "backlog", "the heron flies");
    let named = ok(dir, SEARCH, json!({"fields": ["card_id", "score"]}));
    assert_eq!(named["cards"], json!([{"card_id": "row-a", "score": null}]));

    let every = ok(
        dir,
        SEARCH,
        json!({"query": "heron", "fields": [
            "card_id", "node_id", "kind", "title", "column",
            "states", "score", "reasons", "updated_seq"
        ]}),
    );
    let row = &every["cards"][0];
    assert_eq!(row["kind"], "board");
    assert_eq!(row["states"], json!(["active"]));
    assert_eq!(row["reasons"][0]["via"], "keyword");
    assert_eq!(row["reasons"][0]["field"], "body");

    for field in ["owner", "updated", "not_a_field"] {
        let refused = one(dir, SEARCH, json!({"fields": [field]}));
        assert_eq!(refusal_code(&refused), "field-invalid", "{refused}");
    }
    let none = one(dir, SEARCH, json!({"fields": []}));
    assert_eq!(refusal_code(&none), "field-invalid", "{none}");
    let output = settings_rows::hylla(dir)
        .args(["--json", "board", "search", "--fields", "owner"])
        .output()
        .expect("hylla board search");
    assert!(!output.status.success(), "owner must refuse on the CLI too");

    let conflict = one(
        dir,
        SEARCH,
        json!({"fields": ["card_id"], "count_only": true}),
    );
    assert_eq!(
        refusal_code(&conflict),
        "listing-request-invalid",
        "{conflict}"
    );
}

fn fill(dir: &Path, cards: usize, title_chars: usize) {
    for chunk in (0..cards).collect::<Vec<_>>().chunks(100) {
        let items: Vec<Value> = chunk
            .iter()
            .map(|n| {
                let key = format!("{n:04}0000-1111-4222-8333-444455556666");
                let title = format!("{n:04} {}", "t".repeat(title_chars - 5));
                json!({"op": "create", "card_key": key, "column": "backlog",
                    "title": title, "body": "Body text that must not be in a listing."})
            })
            .collect();
        ok(
            dir,
            "hylla_board_batch",
            json!({"author": ORCH, "items": items}),
        );
    }
}

/// DL-710, "Broken if: a 500-card listing with fields overflows one reply". The text
/// is what a real board's keys and titles make. Narrow rows stay under the figure held
/// on card 67d51015 on both routes, the whole read and one range, so that a client
/// shows the reply whole and no agent has to parse board data outside the MCP. The
/// sizes of the wider rows are printed, because they decide what a page should hold.
#[test]
fn five_hundred_card_listing_fits_one_real_stdio_reply() {
    let env = env();
    let dir = env.data_dir.as_path();
    fill(dir, 500, 90);

    let size = |args: Value| {
        let response = one(dir, SEARCH, args);
        assert!(response.get("error").is_none(), "{response}");
        let rows = response["result"]["structuredContent"]["cards"]
            .as_array()
            .expect("rows")
            .len();
        let text: usize = response["result"]["content"]
            .as_array()
            .expect("content")
            .iter()
            .filter_map(|c| c["text"].as_str())
            .map(str::len)
            .sum();
        (rows, text, response.to_string().len())
    };
    let narrow = size(json!({"fields": ["card_id", "column"]}));
    let narrow_range = size(json!({"fields": ["card_id", "column"], "limit": 500}));
    let titled = size(json!({"fields": ["card_id", "title"]}));
    let default = size(json!({}));
    let page = size(json!({"limit": 200}));
    println!(
        "NARROW_500={narrow:?} NARROW_RANGE_500={narrow_range:?} TITLED_500={titled:?} \
         DEFAULT_500={default:?} DEFAULT_200={page:?}"
    );
    assert_eq!(narrow.0, 500);
    // A tripwire on what these rows measure, so a row that grows shows. No ruling holds it.
    assert!(narrow.1 < 45_000, "narrow rows, as text: {narrow:?}");
    assert_eq!(narrow_range.0, 500);
    assert!(
        narrow_range.1 < 45_000,
        "narrow rows in one range, as text: {narrow_range:?}"
    );
    assert_eq!(page.0, 200);
    assert!(page.1 < 45_000, "a default page of 200, as text: {page:?}");
    assert!(
        default.1 < 95_170,
        "the default row at 500 cards, as text: {default:?}"
    );
}

/// One listing, read by separate processes on two surfaces with a write
/// between: positions hold, the rows are the pin's, and counts agree.
#[test]
fn one_listing_crosses_processes_and_surfaces() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "list-a", "backlog", "first");
    create(dir, "list-b", "backlog", "second");
    let first = ok(dir, SEARCH, json!({"fields": ["card_id"], "limit": 1}));
    assert_eq!(first["cards"], json!([{"card_id": "list-a"}]));
    assert_eq!(first["listing"]["positions"], 2);
    let listing = first["listing"]["token"]
        .as_str()
        .expect("token")
        .to_owned();

    create(dir, "list-aa", "done", "written between pages");

    let next = ok(
        dir,
        SEARCH,
        json!({"fields": ["card_id"], "limit": 1, "cursor": first["next_cursor"]}),
    );
    assert_eq!(next["at_seq"], first["at_seq"]);
    assert_eq!(next["cards"], json!([{"card_id": "list-b"}]));

    let cli = cli_search(
        dir,
        &[
            "--fields",
            "card_id",
            "--listing",
            &listing,
            "--offset",
            "1",
            "--limit",
            "1",
        ],
    );
    assert_eq!(cli["cards"], next["cards"]);
    assert_eq!(cli["at_seq"], first["at_seq"]);

    let counted = ok(dir, SEARCH, json!({"count_only": true}));
    assert_eq!(counted["cards"], json!([]));
    assert_eq!(counted["matched"], 3);
    assert_eq!(
        counted["counts"]["columns"],
        json!({"backlog": 2, "done": 1})
    );
    assert_eq!(counted["counts"]["states"], json!({"active": 3}));
    let cli_counted = cli_search(dir, &["--count-only"]);
    assert_eq!(cli_counted["counts"], counted["counts"]);
    assert_eq!(cli_counted["matched"], counted["matched"]);
}

/// A column declared private after the listing began refuses that listing as
/// its own typed error; a new listing leaves the column's cards out.
#[test]
fn listing_token_refuses_after_private_columns_change() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "keep-a", "backlog", "first");
    create(dir, "hide-b", "done", "second");
    let first = ok(dir, SEARCH, json!({"limit": 1}));
    let token = first["listing"]["token"].clone();

    set_private(dir, "done");

    for later in [
        json!({"listing": token, "offset": 1}),
        json!({"cursor": first["next_cursor"]}),
    ] {
        let refused = one(dir, SEARCH, later);
        assert_eq!(
            refusal_code(&refused),
            "listing-privacy-changed",
            "{refused}"
        );
        assert!(
            !refused.to_string().contains("hide-b"),
            "the refusal names no private card: {refused}"
        );
    }
    let fresh = ok(dir, SEARCH, json!({"fields": ["card_id"]}));
    assert_eq!(fresh["cards"], json!([{"card_id": "keep-a"}]));
    let cli = cli_search(dir, &["--fields", "card_id"]);
    assert_eq!(cli["cards"], fresh["cards"], "the CLI withholds it too");
    let counted = cli_search(dir, &["--count-only"]);
    assert_eq!(counted["matched"], 1, "and does not count it");
}

/// A malformed token and a cursor from another request have their own codes,
/// as a request that cannot mean anything does.
#[test]
fn listing_refusals_are_typed_on_the_wire() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "a", "backlog", "first");
    create(dir, "b", "backlog", "second");
    let bad = one(dir, SEARCH, json!({"listing": "not-a-listing"}));
    assert_eq!(refusal_code(&bad), "cursor-invalid", "{bad}");
    let meaningless = one(dir, SEARCH, json!({"offset": 1}));
    assert_eq!(
        refusal_code(&meaningless),
        "listing-request-invalid",
        "{meaningless}"
    );
    assert_eq!(
        meaningless["error"]["code"],
        json!(-32602),
        "the caller's error"
    );
}

/// The one refusal a write gives a name that is only the start of keys it can see.
fn assert_not_whole(response: &Value, matches: &[&str]) {
    assert_eq!(refusal_code(response), "card-key-not-whole", "{response}");
    assert_eq!(
        response["error"]["data"]["matches"],
        json!(matches),
        "{response}"
    );
}

/// Every stored row of the work graph, read without the adapter: a line, a receipt
/// and a delivery are all rows, and a board read would not show every one of them.
fn work_rows(dir: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open_with_flags(
        dir.join("work.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open work.db");
    let mut rows = Vec::new();
    for table in ["nodes", "edges"] {
        let mut statement = conn
            .prepare(&format!("SELECT * FROM {table}"))
            .expect("read the table");
        let columns = statement.column_count();
        let read: Vec<String> = statement
            .query_map([], |row| {
                let values = (0..columns)
                    .map(|n| row.get_ref(n).map(|value| format!("{value:?}")))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{table} {values:?}"))
            })
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("values");
        rows.extend(read);
    }
    rows.sort();
    rows
}

/// Every write route takes a whole key: a start names the keys it fits, even when
/// it fits one, and writes nothing, so the caller repeats with the whole key.
#[test]
fn the_first_write_routes_refuse_a_start_and_name_the_whole_key() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "prefix-1234-first", "backlog", "first");
    create(dir, "prefix-5678-second", "backlog", "second");
    let before = ok(dir, "hylla_board_get", json!({"include_archived": true}));

    for (tool, args) in [
        ("hylla_card_move", json!({"column": "done"})),
        (
            "hylla_card_comment",
            json!({"body": "noted", "notify": false}),
        ),
        ("hylla_card_archive", json!({})),
    ] {
        let mut named = args;
        named["card_key"] = json!("prefix-1234");
        named["author"] = json!(ORCH);
        assert_not_whole(&one(dir, tool, named), &["prefix-1234-first"]);
    }
    let batch = one(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "move", "card_key": "prefix-5678", "column": "done"}
        ]}),
    );
    assert_not_whole(&batch, &["prefix-5678-second"]);
    assert_eq!(batch["error"]["data"]["batch_index"], 0, "{batch}");
    assert_eq!(
        ok(dir, "hylla_board_get", json!({"include_archived": true})),
        before,
        "nothing written"
    );

    // The control: the same writes by the whole key land.
    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "prefix-1234-first", "author": ORCH, "column": "done"}),
    );
    assert_eq!(moved["card_id"], "prefix-1234-first");
    let done = ok(
        dir,
        SEARCH,
        json!({"columns": ["done"], "count_only": true}),
    );
    assert_eq!(done["matched"], 1);
}

/// The routes [`the_first_write_routes_refuse_a_start_and_name_the_whole_key`]
/// leaves out, each refusing a card named only by its start and writing nothing,
/// and each landing on that card by its whole key. The reads keep the start.
#[test]
fn the_other_write_routes_refuse_a_start_and_land_by_the_whole_key() {
    let env = env();
    let dir = env.data_dir.as_path();
    settings_rows::settings_set(
        dir,
        hylla_settings::ATTACHMENT_LIMITS_KEY,
        &json!({"max_bytes": 1024 * 1024}).to_string(),
    );
    let file = dir.parent().expect("sandbox").join("attached.png");
    std::fs::write(&file, b"\x89PNG\r\n\x1a\nbody").expect("file");
    let file = file.to_str().expect("utf8");

    create(dir, "solo-1234-first", "backlog", "first");
    create(dir, "above-5678-second", "backlog", "second");
    create(dir, "child-9", "backlog", "child");
    let before = ok(dir, "hylla_board_get", json!({"include_archived": true}));
    let shown = ok(dir, "hylla_card_get", json!({"card_id": "child-9"}));

    let routes = [
        ("hylla_card_pin", json!({"pinned": true})),
        ("hylla_card_edit", json!({"body": "edited"})),
        ("hylla_card_style", json!({"kind": ""})),
        (
            "hylla_card_reparent",
            json!({"parent_card_key": "above-5678-second"}),
        ),
        ("hylla_card_outcome", json!({"body": "landed"})),
        ("hylla_card_attach", json!({"paths": [file]})),
    ];
    for (tool, args) in &routes {
        let mut named = args.clone();
        named["card_key"] = json!("solo-1234");
        named["author"] = json!(ORCH);
        assert_not_whole(&one(dir, tool, named), &["solo-1234-first"]);
    }
    let under_a_start = one(
        dir,
        "hylla_card_reparent",
        json!({"card_key": "solo-1234-first", "author": ORCH, "parent_card_key": "above-5678"}),
    );
    assert_not_whole(&under_a_start, &["above-5678-second"]);
    assert_not_whole(
        &one(
            dir,
            "hylla_board_batch",
            json!({"author": ORCH, "items": [
                {"op": "ask", "card_key": "solo-1234", "title": "Which?", "body": "Pick one."}
            ]}),
        ),
        &["solo-1234-first"],
    );
    assert_not_whole(
        &one(
            dir,
            "hylla_card_create",
            json!({"card_id": "child-10", "author": ORCH, "column": "backlog", "title": "child",
                "body": "under", "parent_card_id": "above-5678"}),
        ),
        &["above-5678-second"],
    );
    for tool in ["hylla_card_archive", "hylla_card_unarchive"] {
        assert_not_whole(
            &one(dir, tool, json!({"card_key": "child", "author": ORCH})),
            &["child-9"],
        );
    }
    assert_not_whole(
        &one(
            dir,
            "hylla_card_delete",
            json!({"card_key": "child", "version": shown["version"], "thread": []}),
        ),
        &["child-9"],
    );
    assert_eq!(
        ok(dir, "hylla_board_get", json!({"include_archived": true})),
        before,
        "no refusal wrote"
    );

    for (tool, args) in routes {
        let mut named = args;
        named["card_key"] = json!("solo-1234-first");
        named["author"] = json!(ORCH);
        let answer = ok(dir, tool, named);
        assert_eq!(answer["card_id"], "solo-1234-first", "{tool}: {answer}");
    }
    let edited = ok(dir, "hylla_card_get", json!({"card_id": "solo-1234"}));
    assert_eq!(edited["card_id"], "solo-1234-first", "a read takes a start");
    assert_eq!(edited["body"], "edited");
    assert_eq!(edited["pinned"], true);
    assert_eq!(edited["parent_card_id"], "above-5678-second");
    assert_eq!(edited["counts"]["outcomes"], 1);
    assert_eq!(edited["attachments"].as_array().expect("files").len(), 1);

    let history = ok(dir, "hylla_card_history", json!({"card_key": "solo-1234"}));
    assert_eq!(history["card_id"], "solo-1234-first", "{history}");
    let children = ok(
        dir,
        "hylla_card_children",
        json!({"card_key": "above-5678"}),
    );
    assert_eq!(children["card_id"], "above-5678-second", "{children}");

    let deleted = ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "child-9", "version": shown["version"], "thread": []}),
    );
    assert_eq!(deleted["card_id"], "child-9", "{deleted}");
}

/// A key an earlier item of the batch creates counts as whole, even with a longer
/// key on the board beginning with it. A start is still a start: planned keys count
/// among those it names, in key order whichever list they came from, and the
/// refusal writes nothing, the items before it included.
#[test]
fn a_batch_takes_a_planned_whole_key_and_refuses_a_start_of_one() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "fresh-abcd-longer", "backlog", "on the board");
    ok(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "fresh-abcd", "column": "backlog", "title": "t", "body": "b"},
            {"op": "move", "card_key": "fresh-abcd", "column": "done"}
        ]}),
    );
    let fresh = ok(dir, "hylla_card_get", json!({"card_id": "fresh-abcd"}));
    assert_eq!(fresh["column"], "done");
    let longer = ok(
        dir,
        "hylla_card_get",
        json!({"card_id": "fresh-abcd-longer"}),
    );
    assert_eq!(longer["column"], "backlog", "the longer key is left alone");

    let before = ok(dir, "hylla_board_get", json!({"include_archived": true}));
    let one_planned = one(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "elsewhere", "column": "backlog", "title": "t", "body": "b"},
            {"op": "create", "card_key": "lone-abcd", "column": "backlog", "title": "t", "body": "b"},
            {"op": "move", "card_key": "lone-a", "column": "done"}
        ]}),
    );
    assert_not_whole(&one_planned, &["lone-abcd"]);
    assert_eq!(
        one_planned["error"]["data"]["batch_index"], 2,
        "{one_planned}"
    );
    assert_eq!(
        ok(dir, "hylla_board_get", json!({"include_archived": true})),
        before,
        "the card it planned was not made"
    );

    create(dir, "mixed-board", "backlog", "on the board");
    let before_mixed = ok(dir, "hylla_board_get", json!({"include_archived": true}));
    let batch = one(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "mixed-planned", "column": "backlog", "title": "t", "body": "b"},
            {"op": "move", "card_key": "mixed-", "column": "done"}
        ]}),
    );
    assert_not_whole(&batch, &["mixed-board", "mixed-planned"]);
    assert_eq!(
        ok(dir, "hylla_board_get", json!({"include_archived": true})),
        before_mixed,
        "nothing written"
    );
}

/// A start in a batch refuses the whole batch and writes nothing, including the
/// items before it, and a start several keys share names them all.
#[test]
fn a_batch_refuses_a_start_atomically_and_names_the_keys() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "prefix-1234-first", "backlog", "first");
    create(dir, "prefix-5678-second", "backlog", "second");
    let before = ok(dir, "hylla_board_get", json!({"include_archived": true}));

    assert_not_whole(
        &one(
            dir,
            "hylla_card_move",
            json!({"card_key": "prefix-", "author": ORCH, "column": "done"}),
        ),
        &["prefix-1234-first", "prefix-5678-second"],
    );
    let batch = one(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "move", "card_key": "prefix-1234-first", "column": "done"},
            {"op": "move", "card_key": "prefix-", "column": "done"}
        ]}),
    );
    assert_not_whole(&batch, &["prefix-1234-first", "prefix-5678-second"]);
    assert_eq!(batch["error"]["data"]["batch_index"], 1, "{batch}");
    assert_eq!(
        ok(dir, "hylla_board_get", json!({"include_archived": true})),
        before,
        "nothing moved, the first item included"
    );
}

/// A key in a private column never counts for a start and never appears in any
/// refusal: to an agent it is not there.
#[test]
fn a_prefix_shared_with_a_private_card_names_no_private_key() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "shared-public", "backlog", "public");
    create(dir, "shared-secret", "done", "private");
    create(dir, "other-secret", "done", "private");
    set_private(dir, "done");

    let shared = one(
        dir,
        "hylla_card_move",
        json!({"card_key": "shared-", "author": ORCH, "column": "running"}),
    );
    assert_not_whole(&shared, &["shared-public"]);
    assert!(!shared.to_string().contains("shared-secret"), "{shared}");

    let missing = one(
        dir,
        "hylla_card_move",
        json!({"card_key": "other-", "author": ORCH, "column": "running"}),
    );
    assert_eq!(refusal_code(&missing), "card-not-found", "{missing}");
    assert!(!missing.to_string().contains("other-secret"), "{missing}");

    let read = ok(dir, "hylla_card_get", json!({"card_id": "shared-"}));
    assert_eq!(read["card_id"], "shared-public", "a read takes the start");
}

/// A board holding `private` in a private column, beside `public` in an open one.
/// Each world makes the same number of writes in the same order, so what differs
/// between two of them is only what is out of sight.
fn world(private: &str, public: &[&str]) -> Env {
    let env = env();
    let dir = env.data_dir.as_path();
    for key in public {
        create(dir, key, "backlog", "public");
    }
    create(dir, private, "done", "private");
    set_private(dir, "done");
    env
}

/// `value` with what the clock and a fresh id put in it taken out. Nothing else is:
/// a seq, a count or a key that differed would say what is out of sight.
fn without_clock(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(field, _)| !matches!(field.as_str(), "version" | "sent_at"))
                .map(|(field, value)| (field.clone(), without_clock(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_clock).collect()),
        other => other.clone(),
    }
}

/// The whole JSON-RPC message as two worlds can compare it. A success carries its data
/// again as a JSON string in `content[].text`, clock fields inside, so that text is read
/// as what it holds. It stays in the comparison, and a text that is not JSON stays as sent.
fn comparable(reply: &Value) -> Value {
    let mut reply = reply.clone();
    if let Some(items) = reply
        .pointer_mut("/result/content")
        .and_then(Value::as_array_mut)
    {
        for item in items {
            let parsed = item
                .get("text")
                .and_then(Value::as_str)
                .and_then(|text| serde_json::from_str::<Value>(text).ok());
            if let Some(parsed) = parsed {
                item["text"] = parsed;
            }
        }
    }
    without_clock(&reply)
}

/// Two boards for one comparison: `private` is there or it is not. The absent world holds
/// a private card no name here starts, so both make the same writes in the same order.
fn both_worlds(private: &str, public: &[&str]) -> (Env, Env) {
    (world(private, public), world("unrelated-private", public))
}

/// The reply `tool` gives in each of the two worlds, which must be the same reply in whole.
fn same_reply(present: &Env, absent: &Env, tool: &str, args: &Value) -> Value {
    let there = one(present.data_dir.as_path(), tool, args.clone());
    let not_there = one(absent.data_dir.as_path(), tool, args.clone());
    assert_eq!(
        comparable(&there),
        comparable(&not_there),
        "{tool} says what is out of sight"
    );
    there
}

/// [`same_reply`] on two new worlds.
fn same_in_both_worlds(private: &str, public: &[&str], tool: &str, args: &Value) -> Value {
    let (present, absent) = both_worlds(private, public);
    same_reply(&present, &absent, tool, args)
}

/// [`same_reply`], where the write must leave every row of both boards as it was: nothing
/// reached the public card beside the name, nor anything else.
fn refused_alike_writing_nothing(present: &Env, absent: &Env, tool: &str, args: &Value) -> Value {
    let rows = |env: &Env| work_rows(env.data_dir.as_path());
    let (before_there, before_absent) = (rows(present), rows(absent));
    let reply = same_reply(present, absent, tool, args);
    assert_eq!(rows(present), before_there, "{tool} wrote: {reply}");
    assert_eq!(rows(absent), before_absent, "{tool} wrote: {reply}");
    reply
}

/// Every write route naming `abc`, with a private `abc` there or not beside a public
/// `abc-other`: one whole reply, the public key named, and nothing written. One pair of
/// worlds serves them all, because a route that wrote fails its own case.
#[test]
fn every_write_route_answers_alike_and_writes_nothing_beside_a_private_exact_key() {
    let (present, absent) = both_worlds("abc", &["abc-other", "zzz-open"]);
    for env in [&present, &absent] {
        settings_rows::settings_set(
            env.data_dir.as_path(),
            hylla_settings::ATTACHMENT_LIMITS_KEY,
            &json!({"max_bytes": 1024 * 1024}).to_string(),
        );
    }
    let outside = tempfile::tempdir().expect("tempdir");
    let file = outside.path().join("attached.png");
    std::fs::write(&file, b"\x89PNG\r\n\x1a\nbody").expect("file");
    let file = file.to_str().expect("utf8");
    let nil = "00000000-0000-0000-0000-000000000000";

    let named = |extra: Value| {
        let mut args = json!({"card_key": "abc", "author": ORCH});
        for (field, value) in extra.as_object().expect("fields") {
            args[field] = value.clone();
        }
        args
    };
    let cases = [
        ("hylla_card_pin", named(json!({"pinned": true}))),
        ("hylla_card_edit", named(json!({"body": "edited"}))),
        ("hylla_card_style", named(json!({"kind": ""}))),
        ("hylla_card_archive", named(json!({}))),
        ("hylla_card_unarchive", named(json!({}))),
        (
            "hylla_card_delete",
            json!({"card_key": "abc", "version": nil, "thread": []}),
        ),
        ("hylla_card_attach", named(json!({"paths": [file]}))),
        (
            "hylla_question_ask",
            json!({"card_id": "abc", "author": ORCH, "title": "Which?", "body": "Pick one."}),
        ),
        (
            "hylla_board_batch",
            json!({"author": ORCH, "items": [
                {"op": "ask", "card_key": "abc", "title": "Which?", "body": "Pick one."}
            ]}),
        ),
        ("hylla_card_outcome", named(json!({"body": "landed"}))),
        (
            "hylla_card_reparent",
            named(json!({"parent_card_key": "zzz-open"})),
        ),
        (
            "hylla_card_reparent",
            json!({"card_key": "zzz-open", "author": ORCH, "parent_card_key": "abc"}),
        ),
        (
            "hylla_card_create",
            json!({"card_id": "under-abc", "author": ORCH, "column": "backlog", "title": "t",
                "body": "b", "parent_card_id": "abc"}),
        ),
    ];
    for (tool, args) in &cases {
        let reply = refused_alike_writing_nothing(&present, &absent, tool, args);
        assert_not_whole(&reply, &["abc-other"]);
    }
}

/// With nothing visible starting the name, a parent is refused as no parent, and in
/// words that say nothing of a private card holding that key.
#[test]
fn a_parent_named_for_a_private_key_is_no_parent_with_it_present_or_absent() {
    let (present, absent) = both_worlds("abc", &["zzz-open"]);
    let create = json!({"card_id": "under-abc", "author": ORCH, "column": "backlog", "title": "t",
        "body": "b", "parent_card_id": "abc"});
    let reply = refused_alike_writing_nothing(&present, &absent, "hylla_card_create", &create);
    assert_eq!(refusal_code(&reply), "parent-not-found", "{reply}");
    let reparent = json!({"card_key": "zzz-open", "author": ORCH, "parent_card_key": "abc"});
    let reply = refused_alike_writing_nothing(&present, &absent, "hylla_card_reparent", &reparent);
    assert_eq!(refusal_code(&reply), "card-not-found", "{reply}");
}

/// A write naming `abc`: a card keyed `abc` out of sight changes nothing, so no write
/// can land on `abc-other` and no reply says which world this is.
#[test]
fn a_write_answers_alike_with_a_private_exact_key_present_or_absent() {
    let comment = json!({"card_key": "abc", "author": ORCH, "body": "noted", "notify": false});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_card_comment", &comment);
    assert_not_whole(&reply, &["abc-other"]);
    let moved = json!({"card_key": "abc", "author": ORCH, "column": "running"});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_card_move", &moved);
    assert_not_whole(&reply, &["abc-other"]);
    let batch = json!({"author": ORCH, "items": [
        {"op": "comment", "card_key": "abc", "body": "noted", "notify": false}
    ]});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_board_batch", &batch);
    assert_not_whole(&reply, &["abc-other"]);
}

/// With nothing visible starting that way, every world says the card is not found.
#[test]
fn a_write_finds_no_card_alike_with_a_private_key_present_or_absent() {
    let comment = json!({"card_key": "abc", "author": ORCH, "body": "noted", "notify": false});
    for private in ["abc", "abc-x"] {
        let reply = same_in_both_worlds(private, &["zzz-open"], "hylla_card_comment", &comment);
        assert_eq!(refusal_code(&reply), "card-not-found", "{reply}");
        assert_eq!(reply["error"]["data"]["card_id"], "abc", "{reply}");
    }
}

/// A private `abc-x` beside the public keys starting `abc`: it is neither named nor
/// counted, whether one public key starts that way or two, and the order is the keys'
/// own, not the order they were made in.
#[test]
fn a_write_names_only_visible_keys_with_a_private_longer_key_present_or_absent() {
    let comment = json!({"card_key": "abc", "author": ORCH, "body": "noted", "notify": false});
    let reply = same_in_both_worlds("abc-x", &["abc-y"], "hylla_card_comment", &comment);
    assert_not_whole(&reply, &["abc-y"]);
    let reply = same_in_both_worlds("abc-x", &["abc-z", "abc-y"], "hylla_card_comment", &comment);
    assert_not_whole(&reply, &["abc-y", "abc-z"]);
}

/// A read naming `abc` resolves over what it sees: a card keyed `abc` out of sight
/// changes nothing, and the reply says which card it read.
#[test]
fn a_read_answers_alike_with_a_private_exact_key_present_or_absent() {
    let get = json!({"card_id": "abc"});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_card_get", &get);
    assert_eq!(
        reply["result"]["structuredContent"]["card_id"], "abc-other",
        "{reply}"
    );
    let children = json!({"card_key": "abc"});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_card_children", &children);
    assert_eq!(
        reply["result"]["structuredContent"]["card_id"], "abc-other",
        "{reply}"
    );
    let history = json!({"card_key": "abc"});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_card_history", &history);
    assert_eq!(
        reply["result"]["structuredContent"]["card_id"], "abc-other",
        "{reply}"
    );
    let named = json!({"card_ids": ["abc"]});
    let reply = same_in_both_worlds("abc", &["abc-other"], "hylla_board_get", &named);
    assert_eq!(
        reply["result"]["structuredContent"]["cards"][0]["card_id"], "abc-other",
        "{reply}"
    );
}

/// A private `abc-x` beside the public keys starting `abc`: one public key still
/// resolves, and two are refused naming those two and no third.
#[test]
fn a_read_counts_only_visible_keys_with_a_private_longer_key_present_or_absent() {
    let get = json!({"card_id": "abc"});
    let reply = same_in_both_worlds("abc-x", &["abc-y"], "hylla_card_get", &get);
    assert_eq!(
        reply["result"]["structuredContent"]["card_id"], "abc-y",
        "{reply}"
    );
    let reply = same_in_both_worlds("abc-x", &["abc-z", "abc-y"], "hylla_card_get", &get);
    assert_eq!(refusal_code(&reply), "card-key-ambiguous", "{reply}");
    assert_eq!(
        reply["error"]["data"]["matches"],
        json!(["abc-y", "abc-z"]),
        "{reply}"
    );
    assert!(
        reply["error"]["message"]
            .as_str()
            .expect("message")
            .contains(" 2 card keys"),
        "the count is of keys in sight: {reply}"
    );
}

/// The control for every world above: a whole visible key lands on that card, and on
/// no longer one, and a private key beside it changes nothing.
#[test]
fn a_whole_visible_key_lands_on_that_card_alone() {
    let env = world("abc-private", &["abc", "abc-long"]);
    let dir = env.data_dir.as_path();
    let written = ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "abc", "author": ORCH, "body": "noted", "notify": false}),
    );
    assert_eq!(written["card_id"], "abc", "{written}");
    let abc = ok(dir, "hylla_card_get", json!({"card_id": "abc"}));
    assert_eq!(abc["card_id"], "abc", "a whole key wins over a longer one");
    assert_eq!(abc["counts"]["comments"], 1, "{abc}");
    let long = ok(dir, "hylla_card_get", json!({"card_id": "abc-long"}));
    assert_eq!(long["counts"]["comments"], 0, "{long}");
}

/// A refusal has no effect at all: not on the card named, not on the card it might
/// have meant, and no line or receipt for anyone it addressed.
#[test]
fn a_refused_write_writes_no_line_and_no_receipt() {
    let env = world("abc", &["abc-other", "abc-next"]);
    let dir = env.data_dir.as_path();
    let before = work_rows(dir);
    assert!(!before.is_empty(), "the control: this read sees the rows");
    for (tool, args) in [
        (
            "hylla_card_comment",
            json!({"body": "should land nowhere", "to": [ORCH]}),
        ),
        ("hylla_card_outcome", json!({"body": "should land nowhere"})),
        ("hylla_card_move", json!({"column": "running"})),
        ("hylla_card_pin", json!({"pinned": true})),
        ("hylla_card_archive", json!({})),
    ] {
        let mut named = args;
        named["card_key"] = json!("abc");
        named["author"] = json!(ORCH);
        assert_not_whole(&one(dir, tool, named), &["abc-next", "abc-other"]);
        assert_eq!(work_rows(dir), before, "{tool} left a mark");
    }
    // The control: the same comment by a whole key does add rows.
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "abc-other", "author": ORCH, "body": "lands", "notify": false}),
    );
    assert_ne!(work_rows(dir), before, "this read would see a line");
}

/// The batch tool returns an entry's bare key, so a read takes it as it takes
/// the full node id. An entry on a card out of sight refuses the same way for
/// both forms.
#[test]
fn entry_get_takes_the_bare_key() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "seen", "backlog", "public");
    create(dir, "unseen", "done", "private");
    let comment = |card: &str, body: &str| {
        ok(
            dir,
            "hylla_card_comment",
            json!({"card_key": card, "author": ORCH, "body": body, "notify": false}),
        )
    };
    let seen = comment("seen", "a public comment");
    let unseen = comment("unseen", "a private comment");
    set_private(dir, "done");

    for form in [&seen["key"], &seen["node_id"]] {
        let read = ok(dir, "hylla_board_entry_get", json!({"entry_id": form}));
        assert_eq!(read["entry"]["body"], "a public comment");
    }
    ok(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "ask", "card_key": "seen", "title": "Which?", "body": "the question"}
        ]}),
    );
    let thread = ok(dir, "hylla_card_get", json!({"card_id": "seen"}));
    let asked = thread["questions"][0]["node_id"]
        .as_str()
        .expect("question");
    let bare = asked.rsplit_once('/').expect("a node id").1;
    let question = ok(dir, "hylla_board_entry_get", json!({"entry_id": bare}));
    assert_eq!(question["entry"]["kind"], "question", "{question}");
    let by_key = one(
        dir,
        "hylla_board_entry_get",
        json!({"entry_id": unseen["key"]}),
    );
    let by_id = one(
        dir,
        "hylla_board_entry_get",
        json!({"entry_id": unseen["node_id"]}),
    );
    assert_eq!(refusal_code(&by_key), refusal_code(&by_id));
    assert!(
        !by_key.to_string().contains("a private comment"),
        "{by_key}"
    );
}

/// An answer shares its question's key, by construction. The bare key names the
/// question, and the question names the answer, so nothing is left to guess.
#[test]
fn a_bare_key_on_an_answered_question_reads_the_question_and_names_the_answer() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "asked", "backlog", "public");
    ok(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "ask", "card_key": "asked", "title": "Which?", "body": "the question"}
        ]}),
    );
    let thread = ok(dir, "hylla_card_get", json!({"card_id": "asked"}));
    let question = thread["questions"][0]["node_id"]
        .as_str()
        .expect("question");
    let answered = ok(
        dir,
        "hylla_question_answer",
        json!({"question_id": question, "author": ORCH, "body": "this one"}),
    );
    let bare = question.rsplit_once('/').expect("a node id").1;
    let read = ok(dir, "hylla_board_entry_get", json!({"entry_id": bare}));
    assert_eq!(read["entry"]["kind"], "question", "{read}");
    assert_eq!(
        read["entry"]["answer_ids"],
        json!([answered["node_id"]]),
        "the question names its answer: {read}"
    );
}
