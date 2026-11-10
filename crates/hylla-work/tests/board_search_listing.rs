//! A board listing an agent can page: rows pinned to one write while other
//! writers go on, disjoint ranges of the same listing, counts without rows.
//! Real SQLite `work.db` files, with a second handle writing between pages, so
//! nothing here depends on one process's view.
//!
//! Requests and answers go through their wire form, because the wire is the
//! contract every surface shares.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, BoardSearchRefusal, BoardSearchRequest, DeclaredColumns, NewCard, NewQuestion,
    NewWorkNode, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};
use serde_json::{Value, json};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade()).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "running", "done"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn card(work: &WorkGraph, key: &str, column: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: orch(),
            title: format!("Title of {key}"),
            column: column.to_owned(),
            body: format!("Body of {key}"),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card")
}

async fn comment(work: &WorkGraph, key: &str, on: &WorkNode) {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: orch(),
            body: format!("Comment {key}"),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("comment");
}

async fn ask(work: &WorkGraph, key: &str, on: &WorkNode) -> WorkNode {
    work.ask(
        &on.id,
        NewQuestion {
            key: key.to_owned(),
            author: orch(),
            title: "Which route?".to_owned(),
            body: "Choose a route".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        },
        &WorkLimits::resolve(&cascade()).expect("limits"),
        &[],
    )
    .await
    .expect("question")
}

fn request(asked: Value) -> BoardSearchRequest {
    serde_json::from_value(asked).expect("a well-shaped request")
}

async fn try_search(
    work: &WorkGraph,
    asked: Value,
    private: &[&str],
) -> Result<Value, BoardSearchRefusal> {
    let answer = hylla_work::search_board_withholding(
        work,
        None,
        None,
        request(asked),
        private.iter().map(|c| (*c).to_owned()).collect(),
    )
    .await?;
    Ok(serde_json::to_value(answer).expect("wire"))
}

async fn search(work: &WorkGraph, asked: Value) -> Value {
    try_search(work, asked, &[]).await.expect("search")
}

/// Refused as a token or cursor that names nothing here, not by any other error.
fn assert_bad_cursor(result: &Result<Value, BoardSearchRefusal>, what: impl std::fmt::Display) {
    assert!(
        matches!(
            result,
            Err(BoardSearchRefusal::Work(e))
                if matches!(**e, hylla_work::WorkError::BadSearchCursor { .. })
        ),
        "{what}: {result:?}"
    );
}

/// Refused as paging parts that mean nothing together, not by any other error.
fn assert_bad_request(result: &Result<Value, BoardSearchRefusal>, what: impl std::fmt::Display) {
    assert!(
        matches!(
            result,
            Err(BoardSearchRefusal::Work(e))
                if matches!(**e, hylla_work::WorkError::BoardListingRequest { .. })
        ),
        "{what}: {result:?}"
    );
}

fn keys(answer: &Value) -> Vec<&str> {
    answer["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .map(|row| row["key"].as_str().expect("key"))
        .collect()
}

fn token(answer: &Value) -> Value {
    let token = answer["listing"]["token"].clone();
    assert!(token.is_string(), "a queryless answer names its listing");
    token
}

/// Agents split one listing by range: each range reads the pinned rows
/// whatever was written since, and together they hold each card once.
#[tokio::test]
async fn disjoint_ranges_of_one_listing_survive_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog").await;
    for key in ["b", "c", "d"] {
        card(&work, key, "backlog").await;
    }
    let first = search(&work, json!({"limit": 1})).await;
    assert_eq!(first["listing"]["positions"], 4);
    let listing = token(&first);

    let writer = open(&dir).await;
    card(&writer, "aa", "backlog").await;
    writer
        .move_card(&a, orch(), "done", &columns())
        .await
        .expect("move");

    let mut seen = Vec::new();
    for offset in [0, 2] {
        let page = search(
            &work,
            json!({"listing": listing, "offset": offset, "limit": 2}),
        )
        .await;
        assert_eq!(page["at_seq"], first["at_seq"]);
        for row in page["cards"].as_array().expect("cards") {
            assert_eq!(
                row["column"], "backlog",
                "a pinned row shows the column it had at the pin"
            );
        }
        seen.extend(keys(&page).into_iter().map(str::to_owned));
    }
    assert_eq!(seen, ["a", "b", "c", "d"]);
}

/// A token that names no write this board has reached, or that is not a token,
/// never returns a board.
#[tokio::test]
async fn a_listing_token_from_nowhere_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    let first = search(&work, json!({})).await;
    let listing = token(&first);
    let listing = listing.as_str().expect("text");
    let at = hylla_model::Snapshot::committed(first["at_seq"].as_i64().expect("seq"))
        .expect("snapshot")
        .value();
    let ahead = hylla_model::Snapshot::committed(first["at_seq"].as_i64().expect("seq") + 100)
        .expect("snapshot")
        .value();
    let future = listing.replacen(&at.to_string(), &ahead.to_string(), 1);
    assert_ne!(future, listing, "the token carries its write");
    for bad in [
        future.as_str(),
        "",
        "board-listing",
        "board-listing:x:y:z",
        "board-search:1:2:3:4",
    ] {
        assert_bad_cursor(&try_search(&work, json!({"listing": bad}), &[]).await, bad);
    }
}

/// `listing` and `offset` belong to a queryless listing, and a cursor already
/// says where it is.
#[tokio::test]
async fn listing_parameters_refuse_what_they_cannot_mean() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "backlog").await;
    let first = search(&work, json!({"limit": 1})).await;
    let listing = token(&first);
    for bad in [
        json!({"offset": 1}),
        json!({"listing": listing, "query": "title"}),
        json!({"listing": listing, "cursor": first["next_cursor"]}),
        json!({"cursor": first["next_cursor"], "offset": 1}),
        json!({"query": "title", "offset": 1}),
    ] {
        assert_bad_request(&try_search(&work, bad.clone(), &[]).await, &bad);
    }
}

/// The cursor of a queryless page goes on working after another handle writes
/// and this one reopens.
#[tokio::test]
async fn a_queryless_cursor_survives_writes_and_a_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "running").await;
    let whole = search(&work, json!({})).await;
    let first = search(&work, json!({"limit": 1})).await;

    let writer = open(&dir).await;
    card(&writer, "aa", "done").await;
    drop(work);
    let reopened = open(&dir).await;
    let second = search(
        &reopened,
        json!({"limit": 1, "cursor": first["next_cursor"]}),
    )
    .await;
    assert_eq!(second["at_seq"], whole["at_seq"]);
    assert_eq!(second["cards"][0], whole["cards"][1]);

    let fresh = search(&reopened, json!({})).await;
    assert_eq!(keys(&fresh), ["a", "aa", "b"]);
}

/// Edits, moves, archives, deletes and new threads after the pin change none
/// of the pinned rows, and a fresh read shows every one of them.
#[tokio::test]
async fn a_pinned_listing_freezes_every_kind_of_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog").await;
    let b = card(&work, "b", "running").await;
    let c = card(&work, "c", "done").await;
    let d = card(&work, "d", "backlog").await;
    let whole = search(&work, json!({})).await;
    let first = search(&work, json!({"limit": 1})).await;

    let writer = open(&dir).await;
    writer
        .revise(&a, orch(), "changed body")
        .await
        .expect("edit");
    writer
        .move_card(&b, orch(), "done", &columns())
        .await
        .expect("move");
    writer.archive_card(&c, orch()).await.expect("archive");
    writer.delete_card(&d).await.expect("delete");
    ask(&writer, "b-q", &b).await;

    let old = search(&work, json!({"cursor": first["next_cursor"]})).await;
    assert_eq!(old["at_seq"], whole["at_seq"]);
    assert_eq!(old["matched"], whole["matched"]);
    assert_eq!(old["cards"].as_array().expect("rows").len(), 3);
    for (row, want) in old["cards"]
        .as_array()
        .expect("rows")
        .iter()
        .zip(whole["cards"].as_array().expect("rows").iter().skip(1))
    {
        assert_eq!(row, want);
    }

    let fresh = search(&work, json!({})).await;
    assert_eq!(keys(&fresh), ["a", "b", "c"]);
    assert_eq!(fresh["cards"][1]["column"], "done");
    assert_eq!(fresh["cards"][1]["states"], json!(["active", "waiting"]));
    assert_eq!(fresh["cards"][2]["states"], json!(["archived"]));
}

/// A card already in a private column at the pin is not part of the listing:
/// no position, no count, no withheld line.
#[tokio::test]
async fn a_private_card_at_the_pin_takes_no_position_and_no_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "done").await;
    card(&work, "c", "backlog").await;
    let private = ["done"];
    let page = try_search(&work, json!({"limit": 2}), &private)
        .await
        .expect("page");
    assert_eq!(keys(&page), ["a", "c"]);
    assert_eq!(page["listing"]["positions"], 2);
    assert_eq!(page["matched"], 2);
    assert_eq!(page["filtered"]["withheld"], 0);
    assert_eq!(page["truncated"], false);

    let counted = try_search(&work, json!({"count_only": true}), &private)
        .await
        .expect("counts");
    assert_eq!(counted["counts"]["columns"], json!({"backlog": 2}));
    assert_eq!(counted["counts"]["states"], json!({"active": 2}));
    assert_eq!(counted["filtered"]["withheld"], 0);
}

/// A card moved into a private column after the pin keeps its position, so no
/// other card shifts, is left out of the rows, and is counted as withheld: on
/// the page that holds it, and in the listing's totals.
#[tokio::test]
async fn a_card_gone_private_since_the_pin_is_withheld_and_counted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    let b = card(&work, "b", "running").await;
    card(&work, "c", "backlog").await;
    let private = ["done"];
    let first = try_search(&work, json!({"limit": 1}), &private)
        .await
        .expect("first");
    let listing = token(&first);

    let writer = open(&dir).await;
    writer
        .move_card(&b, orch(), "done", &columns())
        .await
        .expect("goes private");

    let holding = try_search(
        &work,
        json!({"listing": listing, "offset": 1, "limit": 1}),
        &private,
    )
    .await
    .expect("the page holding it");
    assert!(holding["cards"].as_array().expect("rows").is_empty());
    assert_eq!(holding["filtered"]["withheld"], 1);
    assert_eq!(holding["truncated"], true, "position 2 still follows");
    assert_eq!(holding["listing"]["positions"], 3);
    assert_eq!(holding["matched"], 2);

    let next = try_search(
        &work,
        json!({"cursor": holding["next_cursor"], "limit": 1}),
        &private,
    )
    .await
    .expect("the page after it");
    assert_eq!(keys(&next), ["c"]);
    assert_eq!(next["filtered"]["withheld"], 0);

    let counted = try_search(
        &work,
        json!({"listing": listing, "count_only": true}),
        &private,
    )
    .await
    .expect("counts at the pin");
    assert_eq!(counted["filtered"]["withheld"], 1);
    assert_eq!(counted["counts"]["columns"], json!({"backlog": 2}));
}

/// A card gone private since the pin and then deleted is still withheld: its
/// content was revoked before it went.
#[tokio::test]
async fn a_card_gone_private_then_deleted_is_still_withheld() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    let b = card(&work, "b", "running").await;
    let private = ["done"];
    let first = try_search(&work, json!({"limit": 1}), &private)
        .await
        .expect("first");

    let writer = open(&dir).await;
    let moved = writer
        .move_card(&b, orch(), "done", &columns())
        .await
        .expect("goes private");
    writer.delete_card(&moved).await.expect("delete");

    let page = try_search(&work, json!({"cursor": first["next_cursor"]}), &private)
        .await
        .expect("page");
    assert!(page["cards"].as_array().expect("rows").is_empty());
    assert_eq!(page["filtered"]["withheld"], 1);
}

/// A column newly declared private would shift every position after its cards,
/// so a listing made under the old declaration refuses, naming that, instead.
#[tokio::test]
async fn a_change_to_the_private_columns_refuses_the_listing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "running").await;
    card(&work, "c", "backlog").await;
    let first = try_search(&work, json!({"limit": 1}), &[])
        .await
        .expect("first");
    for later in [
        json!({"listing": token(&first), "offset": 1}),
        json!({"cursor": first["next_cursor"]}),
    ] {
        let refused = try_search(&work, later.clone(), &["running"])
            .await
            .expect_err("the listing no longer holds");
        assert!(
            matches!(
                &refused,
                BoardSearchRefusal::Work(e)
                    if matches!(**e, hylla_work::WorkError::ListingPrivacyChanged)
            ),
            "{later}: {refused:?}"
        );
    }
}

/// A cursor belongs to its own request and its own board.
#[tokio::test]
async fn a_cursor_refuses_another_request_or_another_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "running").await;
    let other_dir = tempfile::tempdir().expect("tempdir");
    let other = open(&other_dir).await;
    card(&other, "a", "backlog").await;
    card(&other, "b", "running").await;

    let listed = search(&work, json!({"limit": 1})).await;
    let ranked = search(&work, json!({"query": "title", "limit": 1})).await;
    assert!(
        listed["next_cursor"].is_string() && ranked["next_cursor"].is_string(),
        "both pages have more: {listed} {ranked}"
    );
    for changed in [
        json!({"cursor": listed["next_cursor"], "columns": ["backlog"]}),
        json!({"cursor": listed["next_cursor"], "states": ["active"]}),
        json!({"cursor": listed["next_cursor"], "query": "title"}),
        json!({"cursor": ranked["next_cursor"], "query": "body"}),
        json!({"cursor": ranked["next_cursor"], "query": "title", "columns": ["backlog"]}),
        json!({"cursor": ranked["next_cursor"], "query": "title", "every_word": true}),
        json!({"cursor": ranked["next_cursor"]}),
    ] {
        assert_bad_cursor(&try_search(&work, changed.clone(), &[]).await, &changed);
    }
    assert_bad_cursor(
        &try_search(&other, json!({"cursor": listed["next_cursor"]}), &[]).await,
        "another board's cursor",
    );
    assert!(
        !listed["next_cursor"]
            .as_str()
            .expect("text")
            .contains(dir.path().to_str().expect("utf8")),
        "a cursor carries no path"
    );
}

/// A ranked cursor still refuses on any change: its ranking cannot be re-read
/// at the pin.
#[tokio::test]
async fn a_ranked_cursor_still_refuses_a_changed_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "backlog").await;
    let first = search(&work, json!({"query": "title", "limit": 1})).await;
    card(&work, "c", "backlog").await;
    let refused = try_search(
        &work,
        json!({"query": "title", "cursor": first["next_cursor"]}),
        &[],
    )
    .await
    .expect_err("stale");
    assert!(
        matches!(
            &refused,
            BoardSearchRefusal::Work(e)
                if matches!(**e, hylla_work::WorkError::SearchCursorStale { .. })
        ),
        "{refused:?}"
    );
}

/// Counts come after the filters and before any paging, and a card waiting on
/// an answer counts in both of its states.
#[tokio::test]
async fn counts_follow_the_filters_and_state_buckets_overlap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog").await;
    ask(&work, "a-q", &a).await;
    card(&work, "b", "backlog").await;
    card(&work, "c", "done").await;
    let counted = search(&work, json!({"columns": ["backlog"], "count_only": true})).await;
    assert_eq!(counted["matched"], 2);
    assert_eq!(counted["cards"], json!([]));
    assert_eq!(counted["truncated"], false);
    assert_eq!(counted["counts"]["columns"], json!({"backlog": 2}));
    assert_eq!(counted["counts"]["states"]["active"], 2);
    assert_eq!(counted["counts"]["states"]["waiting"], 1);

    let whole = search(&work, json!({"count_only": true})).await;
    assert_eq!(whole["counts"]["columns"], json!({"backlog": 2, "done": 1}));

    let ranked = search(&work, json!({"query": "Title", "count_only": true})).await;
    assert_eq!(ranked["matched"], 3);
    assert_eq!(ranked["counts"]["columns"]["done"], 1);
}

/// Counts read at a pin stay the pin's.
#[tokio::test]
async fn counts_at_a_listing_read_the_pinned_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    let first = search(&work, json!({})).await;
    let writer = open(&dir).await;
    card(&writer, "b", "backlog").await;
    let counted = search(&work, json!({"listing": token(&first), "count_only": true})).await;
    assert_eq!(counted["at_seq"], first["at_seq"]);
    assert_eq!(counted["counts"]["columns"]["backlog"], 1);
}

#[tokio::test]
async fn count_only_refuses_paging_parameters() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    card(&work, "b", "backlog").await;
    let first = search(&work, json!({"limit": 1})).await;
    for bad in [
        json!({"count_only": true, "limit": 1}),
        json!({"count_only": true, "offset": 1, "listing": token(&first)}),
        json!({"count_only": true, "cursor": first["next_cursor"]}),
    ] {
        assert_bad_request(&try_search(&work, bad.clone(), &[]).await, &bad);
    }
}

/// What a person's search reads stays as it was, match reasons included. The
/// one new row key, `updated_seq`, is named here so a further one fails.
#[tokio::test]
async fn a_plain_front_end_answer_keeps_its_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog").await;
    let answer = search(&work, json!({"query": "title", "every_word": true})).await;
    let names = |value: &Value| -> BTreeSet<String> {
        value.as_object().expect("object").keys().cloned().collect()
    };
    assert_eq!(
        names(&answer),
        [
            "at_seq",
            "cards",
            "matched",
            "truncated",
            "next_cursor",
            "filtered",
            "modes",
        ]
        .map(str::to_owned)
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        names(&answer["cards"][0]),
        [
            "id",
            "key",
            "kind",
            "title",
            "column",
            "states",
            "score",
            "reasons",
            "updated_seq",
        ]
        .map(str::to_owned)
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    assert!(
        !answer["cards"][0]["reasons"]
            .as_array()
            .expect("reasons")
            .is_empty()
    );
}

/// `updated_seq` moves for activity on the thread, not only on the card.
#[tokio::test]
async fn updated_seq_counts_thread_activity() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog").await;
    let before = search(&work, json!({})).await;
    comment(&work, "a-c", &a).await;
    let after = search(&work, json!({})).await;
    let was = before["cards"][0]["updated_seq"].as_i64().expect("before");
    let now = after["cards"][0]["updated_seq"].as_i64().expect("after");
    assert!(now > was, "{was} -> {now}");
    assert_eq!(after["cards"][0]["updated_seq"], after["at_seq"]);
}

/// A listing's cost does not grow with the threads under its cards: a whole
/// listing decodes each card once and no comment at all, and a range decodes only
/// the cards it returns.
#[tokio::test]
async fn a_queryless_listing_decodes_no_thread_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    for key in ["a", "b", "c"] {
        let on = card(&work, key, "backlog").await;
        for n in 0..5 {
            comment(&work, &format!("{key}-{n}"), &on).await;
        }
    }
    let whole = search(&work, json!({})).await;
    assert_eq!(whole["filtered"]["board_nodes_decoded"], 3);
    let range = search(&work, json!({"limit": 1})).await;
    assert_eq!(range["filtered"]["board_nodes_decoded"], 1);
}

/// `waiting` still comes through on a listing that reads no thread text.
#[tokio::test]
async fn a_queryless_listing_still_says_waiting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog").await;
    ask(&work, "a-q", &a).await;
    card(&work, "b", "backlog").await;
    let c = card(&work, "c", "backlog").await;
    let answered = ask(&work, "c-q", &c).await;
    work.answer(&answered, orch(), "this one")
        .await
        .expect("answer");
    let waiting = search(&work, json!({"states": ["waiting"], "limit": 5})).await;
    assert_eq!(keys(&waiting), ["a"], "not the one answered");
    assert_eq!(waiting["cards"][0]["states"], json!(["active", "waiting"]));
    let all = search(&work, json!({"limit": 5})).await;
    assert_eq!(all["cards"][0]["states"], json!(["active", "waiting"]));
    assert_eq!(all["cards"][2]["states"], json!(["active"]));
}

/// A row on a page says when its thread last moved, as the whole read does, though
/// placing the cards read no thread.
#[tokio::test]
async fn a_row_on_a_page_says_when_its_thread_last_moved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog").await;
    card(&work, "b", "backlog").await;
    comment(&work, "a-note", &a).await;
    let whole = search(&work, json!({})).await;
    let page = search(&work, json!({"limit": 5})).await;
    assert_eq!(
        page["filtered"]["board_nodes_decoded"], 2,
        "a range: {page}"
    );
    assert_eq!(page["cards"], whole["cards"]);
    assert!(
        page["cards"][0]["updated_seq"].as_i64() > page["cards"][1]["updated_seq"].as_i64(),
        "the comment came after both cards: {page}"
    );
}

/// A deleted card's column is read along its own versions. The payload rows read
/// are the deleted cards' closed rows, each card's row at the pin, and the page's
/// own rows: nothing of the cards that did not change, and nothing of the thread
/// under `a`. A read past a card's last version finds no row, so it maps none.
#[tokio::test]
async fn a_deleted_card_reads_one_row_per_closed_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let kept = card(&work, "a", "backlog").await;
    for n in 0..5 {
        comment(&work, &format!("a-{n}"), &kept).await;
    }
    let doomed = [
        card(&work, "b", "backlog").await,
        card(&work, "c", "backlog").await,
        card(&work, "d", "backlog").await,
    ];
    let private = ["done"];
    let first = try_search(&work, json!({"limit": 1}), &private)
        .await
        .expect("first");
    for one in &doomed {
        work.delete_card(one).await.expect("delete");
    }
    let before = work.reader_payload_row_count().expect("counter");
    let page = try_search(&work, json!({"cursor": first["next_cursor"]}), &private)
        .await
        .expect("page");
    assert_eq!(keys(&page), ["b", "c", "d"]);
    assert_eq!(
        work.reader_payload_row_count().expect("counter") - before,
        3 + 3 + 3,
        "closed rows, the pinned rows, the page"
    );
}

/// A private column holds on every read of a listing: a range, a cursor, counts at
/// the pin, and a read with no paging. An archived card in it is private too.
#[tokio::test]
async fn a_private_column_holds_on_every_read_of_a_listing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let private = ["done"];
    card(&work, "a", "backlog").await;
    card(&work, "secret-open", "done").await;
    let archived = card(&work, "secret-archived", "done").await;
    work.archive_card(&archived, orch()).await.expect("archive");
    card(&work, "z", "backlog").await;

    let first = try_search(&work, json!({"limit": 1}), &private)
        .await
        .expect("first");
    assert_eq!(keys(&first), ["a"]);
    assert_eq!(first["listing"]["positions"], 2);
    // One row decoded: the whole-board read decodes every card, and passes the rest.
    assert_eq!(first["filtered"]["board_nodes_decoded"], 1, "{first}");
    let listing = token(&first);

    let ranged = try_search(
        &work,
        json!({"listing": listing, "offset": 1, "limit": 1}),
        &private,
    )
    .await
    .expect("a range");
    let cursored = try_search(&work, json!({"cursor": first["next_cursor"]}), &private)
        .await
        .expect("the next page");
    assert_eq!(ranged["cards"], cursored["cards"]);
    assert_eq!(keys(&ranged), ["z"]);
    assert_eq!(ranged["filtered"]["board_nodes_decoded"], 1, "{ranged}");
    assert_eq!(cursored["filtered"]["board_nodes_decoded"], 1, "{cursored}");

    let pinned_counts = try_search(
        &work,
        json!({"listing": listing, "count_only": true}),
        &private,
    )
    .await
    .expect("counts at the pin");
    assert_eq!(pinned_counts["counts"]["columns"], json!({"backlog": 2}));
    assert_eq!(pinned_counts["counts"]["states"], json!({"active": 2}));
    assert_eq!(pinned_counts["matched"], 2);
    assert_eq!(pinned_counts["filtered"]["on_board"], 2);

    let whole = try_search(&work, json!({}), &private).await.expect("whole");
    assert_eq!(keys(&whole), ["a", "z"]);
    for answer in [&first, &ranged, &cursored, &pinned_counts, &whole] {
        assert!(!answer.to_string().contains("secret"), "{answer}");
    }
}

/// A card gone private is not on the reader's board at all, so no filter
/// reports leaving it out, as one private at the pin never was.
#[tokio::test]
async fn a_card_gone_private_counts_under_no_filter() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let private = ["running"];
    card(&work, "a", "backlog").await;
    let by_column = card(&work, "b", "done").await;
    let by_state = card(&work, "c", "done").await;
    work.archive_card(&by_state, orch()).await.expect("archive");

    let columns_first = try_search(&work, json!({"columns": ["backlog"], "limit": 5}), &private)
        .await
        .expect("first");
    assert_eq!(columns_first["filtered"]["on_board"], 3);
    assert_eq!(columns_first["filtered"]["not_in_columns"], 2);
    let states_first = try_search(&work, json!({"states": ["archived"], "limit": 5}), &private)
        .await
        .expect("first");
    assert_eq!(states_first["filtered"]["not_in_states"], 2);

    work.move_card(&by_column, orch(), "running", &columns())
        .await
        .expect("move");

    let columns_page = try_search(
        &work,
        json!({"columns": ["backlog"], "listing": token(&columns_first)}),
        &private,
    )
    .await
    .expect("page");
    assert_eq!(keys(&columns_page), ["a"]);
    assert_eq!(columns_page["filtered"]["on_board"], 2);
    assert_eq!(columns_page["filtered"]["not_in_columns"], 1);
    assert_eq!(columns_page["filtered"]["withheld"], 0);

    let states_page = try_search(
        &work,
        json!({"states": ["archived"], "listing": token(&states_first)}),
        &private,
    )
    .await
    .expect("page");
    assert_eq!(states_page["filtered"]["on_board"], 2);
    assert_eq!(states_page["filtered"]["not_in_states"], 1);
}
