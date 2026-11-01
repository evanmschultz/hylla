//! Through the real binary, over its real stdio transport: a compact board
//! listing that fits one reply, counts without rows, and one listing read from
//! several processes while the board changes. Every card key an agent names,
//! on any write route, may be the start of one key.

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

/// Every write route takes the start of one key, as the reads do.
#[test]
fn every_write_route_resolves_a_unique_prefix() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "prefix-1234-first", "backlog", "first");
    create(dir, "prefix-5678-second", "backlog", "second");
    create(dir, "prefix-9abc-third", "backlog", "third");

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "prefix-1234", "author": ORCH, "column": "done"}),
    );
    assert_eq!(moved["card_id"], "prefix-1234-first");
    let commented = ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "prefix-1234", "author": ORCH, "body": "noted", "notify": false}),
    );
    assert_eq!(commented["card_id"], "prefix-1234-first");
    let archived = ok(
        dir,
        "hylla_card_archive",
        json!({"card_key": "prefix-9abc", "author": ORCH}),
    );
    assert_eq!(archived["card_id"], "prefix-9abc-third");

    ok(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "move", "card_key": "prefix-5678", "column": "done"}
        ]}),
    );
    let done = ok(
        dir,
        SEARCH,
        json!({"columns": ["done"], "count_only": true}),
    );
    assert_eq!(done["matched"], 2);
}

/// The routes [`every_write_route_resolves_a_unique_prefix`] leaves out, each on
/// a card named only by its prefix, and each landing on that card.
#[test]
fn the_other_write_routes_resolve_a_unique_prefix_too() {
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

    for (tool, args) in [
        ("hylla_card_pin", json!({"pinned": true})),
        ("hylla_card_edit", json!({"body": "edited"})),
        ("hylla_card_style", json!({"kind": ""})),
        (
            "hylla_card_reparent",
            json!({"parent_card_key": "above-5678"}),
        ),
        ("hylla_card_outcome", json!({"body": "landed"})),
        ("hylla_card_attach", json!({"paths": [file]})),
    ] {
        let mut named = args;
        named["card_key"] = json!("solo-1234");
        named["author"] = json!(ORCH);
        let answer = ok(dir, tool, named);
        assert_eq!(answer["card_id"], "solo-1234-first", "{tool}: {answer}");
    }
    let edited = ok(dir, "hylla_card_get", json!({"card_id": "solo-1234-first"}));
    assert_eq!(edited["body"], "edited");
    assert_eq!(edited["pinned"], true);
    assert_eq!(edited["parent_card_id"], "above-5678-second");
    assert_eq!(edited["counts"]["outcomes"], 1);
    assert_eq!(edited["attachments"].as_array().expect("files").len(), 1);

    let history = ok(dir, "hylla_card_history", json!({"card_key": "solo-1234"}));
    assert_eq!(history["card_id"], "solo-1234-first", "{history}");

    ok(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "ask", "card_key": "solo-1234", "title": "Which?", "body": "Pick one."}
        ]}),
    );
    let asked = ok(dir, "hylla_card_get", json!({"card_id": "solo-1234-first"}));
    assert_eq!(asked["counts"]["questions"], 1);

    let child = ok(
        dir,
        "hylla_card_create",
        json!({"card_id": "child-9", "author": ORCH, "column": "backlog", "title": "child",
            "body": "under", "parent_card_id": "above-5678"}),
    );
    assert_eq!(child["card_id"], "child-9");
    let read = ok(dir, "hylla_card_get", json!({"card_id": "child-9"}));
    assert_eq!(read["parent_card_id"], "above-5678-second");

    let archived = ok(
        dir,
        "hylla_card_archive",
        json!({"card_key": "child", "author": ORCH}),
    );
    assert_eq!(archived["archived"], true);
    let restored = ok(
        dir,
        "hylla_card_unarchive",
        json!({"card_key": "child", "author": ORCH}),
    );
    assert_eq!(restored["card_id"], "child-9");
    assert_eq!(restored["archived"], false);
    let shown = ok(dir, "hylla_card_get", json!({"card_id": "child-9"}));
    let thread: Vec<&Value> = shown["comments"]
        .as_array()
        .expect("the archive and unarchive lines")
        .iter()
        .map(|line| &line["node_id"])
        .collect();
    let deleted = ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "child", "version": shown["version"], "thread": thread}),
    );
    assert_eq!(deleted["card_id"], "child-9", "{deleted}");
}

/// A batch's later item names by prefix a card an earlier item creates, as it
/// does a card on the board. A prefix fitting a planned card and a board card
/// is ambiguous, and refuses naming both, so nothing is written.
#[test]
fn a_batch_prefix_sees_the_cards_it_plans() {
    let env = env();
    let dir = env.data_dir.as_path();
    ok(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "fresh-abcd", "column": "backlog", "title": "t", "body": "b"},
            {"op": "move", "card_key": "fresh-a", "column": "done"}
        ]}),
    );
    let fresh = ok(dir, "hylla_card_get", json!({"card_id": "fresh-abcd"}));
    assert_eq!(fresh["column"], "done");

    create(dir, "mixed-board", "backlog", "on the board");
    let before = ok(dir, SEARCH, json!({"count_only": true}));
    let batch = one(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "mixed-planned", "column": "backlog", "title": "t", "body": "b"},
            {"op": "move", "card_key": "mixed-", "column": "done"}
        ]}),
    );
    let said = batch["error"].to_string();
    assert!(
        said.contains("mixed-board") && said.contains("mixed-planned"),
        "{batch}"
    );
    let after = ok(dir, SEARCH, json!({"count_only": true}));
    assert_eq!(after["counts"], before["counts"], "nothing written");
    assert_eq!(after["matched"], before["matched"], "nothing created");
}

/// An ambiguous prefix refuses naming the matches and, in a batch, writes
/// nothing, including the items before it.
#[test]
fn an_ambiguous_prefix_refuses_and_a_batch_writes_nothing() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "prefix-1234-first", "backlog", "first");
    create(dir, "prefix-5678-second", "backlog", "second");
    let columns_before = ok(dir, SEARCH, json!({"count_only": true}));

    let single = one(
        dir,
        "hylla_card_move",
        json!({"card_key": "prefix-", "author": ORCH, "column": "done"}),
    );
    let said = single["error"].to_string();
    assert!(
        said.contains("prefix-1234-first") && said.contains("prefix-5678-second"),
        "{single}"
    );

    let batch = one(
        dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "move", "card_key": "prefix-1234", "column": "done"},
            {"op": "move", "card_key": "prefix-", "column": "done"}
        ]}),
    );
    let said = batch["error"].to_string();
    assert!(
        said.contains("prefix-1234-first") && said.contains("prefix-5678-second"),
        "the ambiguous item must be refused naming both: {batch}"
    );
    let columns_after = ok(dir, SEARCH, json!({"count_only": true}));
    assert_eq!(
        columns_after["counts"], columns_before["counts"],
        "nothing moved"
    );
}

/// A key in a private column neither makes a prefix ambiguous nor appears in
/// any refusal: to an agent it is not there.
#[test]
fn a_prefix_shared_with_a_private_card_names_no_private_key() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "shared-public", "backlog", "public");
    create(dir, "shared-secret", "done", "private");
    create(dir, "other-secret", "done", "private");
    set_private(dir, "done");

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "shared-", "author": ORCH, "column": "running"}),
    );
    assert_eq!(moved["card_id"], "shared-public");

    let missing = one(
        dir,
        "hylla_card_move",
        json!({"card_key": "other-", "author": ORCH, "column": "running"}),
    );
    assert!(
        missing.get("error").is_some() || missing["result"]["isError"] == true,
        "{missing}"
    );
    assert!(!missing.to_string().contains("other-secret"), "{missing}");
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
