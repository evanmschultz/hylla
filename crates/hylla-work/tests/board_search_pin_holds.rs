//! A listing token reads the same rows forever only because committed work rows
//! are never removed. The first test holds that contract against a realistic run
//! of board writes. The second removes rows by hand, so the first one is known to
//! be able to fail, and shows what a read does if the contract ever breaks.
//!
//! Real SQLite `work.db` files. The damage goes through a plain connection because
//! no board write does it.

use std::collections::BTreeMap;
use std::path::Path;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, BoardSearchRefusal, BoardSearchRequest, DeclaredColumns, NewCard, NewQuestion,
    NewWorkNode, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};
use rusqlite::types::Value as Stored;
use serde_json::{Value, json};

/// Offsets that together cover the six cards of the pinned board.
const PAGE_OFFSETS: [usize; 3] = [0, 2, 4];

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn work_path(dir: &Path) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.join("work.db")).expect("utf8 path")
}

async fn open(dir: &Path) -> WorkGraph {
    let path = work_path(dir);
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

async fn comment(work: &WorkGraph, key: &str, on: &WorkNode) -> WorkNode {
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
    .expect("comment")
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

async fn try_search(work: &WorkGraph, asked: Value) -> Result<Value, BoardSearchRefusal> {
    let request: BoardSearchRequest = serde_json::from_value(asked).expect("well-shaped request");
    let answer =
        hylla_work::search_board_withholding(work, None, None, request, Default::default()).await?;
    Ok(serde_json::to_value(answer).expect("wire"))
}

async fn search(work: &WorkGraph, asked: Value) -> Value {
    try_search(work, asked).await.expect("search")
}

/// What a reader relies on. The cost report is left out: what a read costs may
/// change with the writes since its pin, and what it returns may not.
fn answer_of(page: &Value) -> Value {
    json!({
        "at_seq": page["at_seq"],
        "cards": page["cards"],
        "matched": page["matched"],
        "truncated": page["truncated"],
        "next_cursor": page["next_cursor"],
        "listing": page["listing"],
    })
}

fn keys(answer: &Value) -> Vec<String> {
    answer["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .map(|row| row["key"].as_str().expect("key").to_owned())
        .collect()
}

fn row<'a>(answer: &'a Value, key: &str) -> &'a Value {
    answer["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|row| row["key"] == key)
        .unwrap_or_else(|| panic!("no row {key} in {answer}"))
}

/// Reads the whole listing at its pin, one range at a time, as agents splitting
/// one listing would.
async fn pages_at(work: &WorkGraph, token: &Value) -> Vec<Value> {
    let mut pages = Vec::new();
    for offset in PAGE_OFFSETS {
        let page = search(
            work,
            json!({"listing": token, "offset": offset, "limit": 2}),
        )
        .await;
        pages.push(answer_of(&page));
    }
    pages
}

async fn counts_at(work: &WorkGraph, token: &Value) -> Value {
    let counted = search(work, json!({"listing": token, "count_only": true})).await;
    json!({"counts": counted["counts"], "matched": counted["matched"]})
}

/// One stored version: a table's row identity and the version it opened at.
type RowKey = (String, i64);
/// What that version holds, and when it closed.
type RowValue = (Stored, Option<i64>);

/// Every version of every node and edge, read from the file itself, so the
/// contract is held at the rows and not only through the read built on them.
fn stored_rows(dir: &Path) -> BTreeMap<RowKey, RowValue> {
    let plain = rusqlite::Connection::open(dir.join("work.db")).expect("plain connection");
    let mut rows = BTreeMap::new();
    for sql in [
        "SELECT 'node:' || node_id, version_start, content, version_end FROM nodes",
        "SELECT 'edge:' || from_id || '>' || to_id || '>' || edge_family || '>'
                || COALESCE(relation_kind, ''),
                version_start, NULL, version_end
         FROM edges",
    ] {
        let mut stmt = plain.prepare(sql).expect("prepare");
        let read = stmt
            .query_map((), |row| {
                Ok((
                    (row.get::<_, String>(0)?, row.get::<_, i64>(1)?),
                    (row.get::<_, Stored>(2)?, row.get::<_, Option<i64>>(3)?),
                ))
            })
            .expect("query");
        for entry in read {
            let (key, value) = entry.expect("row");
            rows.insert(key, value);
        }
    }
    rows
}

/// Removes every stored version of one node, and says how many went, so a control
/// that removed nothing cannot pass as one that did.
fn remove_node_rows(dir: &Path, id: &str) -> usize {
    let plain = rusqlite::Connection::open(dir.join("work.db")).expect("plain connection");
    plain
        .execute("DELETE FROM nodes WHERE node_id = ?1", [id])
        .expect("raw delete")
}

/// A board and a listing token, with what that listing reads before anything is
/// written after it.
struct Pinned {
    work: WorkGraph,
    token: Value,
    pages: Vec<Value>,
    counts: Value,
    a: WorkNode,
    a_note: WorkNode,
    b: WorkNode,
    c: WorkNode,
    d: WorkNode,
    e_question: WorkNode,
    f: WorkNode,
}

impl Pinned {
    async fn new(dir: &Path) -> Self {
        let work = open(dir).await;
        let a = card(&work, "a", "backlog").await;
        let a_note = comment(&work, "a-note", &a).await;
        let b = card(&work, "b", "running").await;
        let c = card(&work, "c", "backlog").await;
        let d = card(&work, "d", "backlog").await;
        comment(&work, "d-note", &d).await;
        ask(&work, "d-question", &d).await;
        let e = card(&work, "e", "backlog").await;
        let e_question = ask(&work, "e-question", &e).await;
        let f = card(&work, "f", "done").await;

        let first = search(&work, json!({"limit": 2})).await;
        assert_eq!(first["listing"]["positions"], 6);
        let token = first["listing"]["token"].clone();
        assert!(token.is_string(), "a queryless answer names its listing");
        let pages = pages_at(&work, &token).await;
        let counts = counts_at(&work, &token).await;
        Self {
            work,
            token,
            pages,
            counts,
            a,
            a_note,
            b,
            c,
            d,
            e_question,
            f,
        }
    }

    /// Everything a working board does after a listing was taken, from a second
    /// handle, as another session would. A new key that sorts early is among them,
    /// so a read that ignored its pin would shift every later position.
    async fn write_after_the_pin(&self, dir: &Path) {
        let writer = open(dir).await;
        let revised = writer
            .revise(&self.a, orch(), "changed body")
            .await
            .expect("edit");
        comment(&writer, "a-later", &revised).await;
        writer
            .move_card(&self.b, orch(), "done", &columns())
            .await
            .expect("move");
        let archived = writer.archive_card(&self.c, orch()).await.expect("archive");
        writer
            .unarchive_card(&archived, orch())
            .await
            .expect("restore");
        comment(&writer, "d-later", &self.d).await;
        writer.delete_card(&self.d).await.expect("delete");
        writer
            .answer(&self.e_question, orch(), "this one")
            .await
            .expect("answer");
        writer
            .archive_card(&self.f, orch())
            .await
            .expect("archive stays");
        card(&writer, "aa", "backlog").await;
    }
}

/// Every write a board makes leaves each row of a pinned listing as it was, the
/// deleted card's included, while a fresh read shows every one of those writes.
#[tokio::test]
async fn a_listing_token_reads_its_pin_after_every_kind_of_board_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pinned = Pinned::new(dir.path()).await;
    let at_pin = stored_rows(dir.path());
    let pin = hylla_model::Snapshot::committed(pinned.pages[0]["at_seq"].as_i64().expect("seq"))
        .expect("snapshot")
        .value();

    pinned.write_after_the_pin(dir.path()).await;

    // The rows themselves: a removed or rewritten one fails here even where the
    // read above them could not tell.
    let now = stored_rows(dir.path());
    let mut closed_since = 0;
    for (key, (content, end)) in &at_pin {
        let (now_content, now_end) = now
            .get(key)
            .unwrap_or_else(|| panic!("committed row {key:?} is gone"));
        assert_eq!(now_content, content, "committed row {key:?} was rewritten");
        match end {
            Some(_) => assert_eq!(now_end, end, "closed row {key:?} moved its end"),
            None => {
                if let Some(closed) = now_end {
                    assert!(*closed > pin, "row {key:?} closed at or below the pin");
                    closed_since += 1;
                }
            }
        }
    }
    assert!(
        closed_since > 0,
        "the writes closed no row, so proved nothing"
    );
    assert!(now.len() > at_pin.len(), "the writes added no row");

    // The same handle and a fresh one: no answer may rest on one process's memory.
    let reopened = open(dir.path()).await;
    for reader in [&pinned.work, &reopened] {
        assert_eq!(pages_at(reader, &pinned.token).await, pinned.pages);
        assert_eq!(counts_at(reader, &pinned.token).await, pinned.counts);
    }

    let by_cursor = search(
        &reopened,
        json!({"cursor": pinned.pages[0]["next_cursor"], "limit": 2}),
    )
    .await;
    assert_eq!(answer_of(&by_cursor), pinned.pages[1]);

    // Named rows, so a board that never held these states cannot pass by staying
    // equal to itself.
    let middle = &pinned.pages[1];
    assert_eq!(keys(middle), ["c", "d"]);
    assert_eq!(row(middle, "c")["states"], json!(["active"]));
    assert_eq!(row(middle, "d")["column"], "backlog");
    assert_eq!(row(middle, "d")["title"], "Title of d");
    assert_eq!(row(middle, "d")["states"], json!(["active", "waiting"]));
    let last = &pinned.pages[2];
    assert_eq!(keys(last), ["e", "f"]);
    assert_eq!(row(last, "e")["states"], json!(["active", "waiting"]));
    assert_eq!(row(last, "f")["states"], json!(["active"]));

    let fresh = search(&reopened, json!({})).await;
    assert_eq!(keys(&fresh), ["a", "aa", "b", "c", "e", "f"]);
    assert!(fresh["at_seq"].as_i64() > pinned.pages[0]["at_seq"].as_i64());
    assert!(
        row(&fresh, "a")["updated_seq"].as_i64()
            > row(&pinned.pages[0], "a")["updated_seq"].as_i64(),
        "the edit and the later comment reach a fresh read"
    );
    assert_eq!(row(&fresh, "b")["column"], "done");
    assert_eq!(row(&fresh, "c")["states"], json!(["active"]));
    assert_eq!(row(&fresh, "e")["states"], json!(["active"]));
    assert_eq!(row(&fresh, "f")["states"], json!(["archived"]));
}

/// Remove committed rows by hand and the same read no longer holds, so the test
/// above can fail. A card's row going is silent: the listing is one shorter and
/// every later card moves up a position, which is why the contract must hold and
/// nothing downstream catches it. A thread row going is a refusal on the page that
/// holds its card.
#[tokio::test]
async fn removing_a_committed_row_breaks_the_same_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pinned = Pinned::new(dir.path()).await;
    pinned.write_after_the_pin(dir.path()).await;

    // The same read holds up to the moment of damage, so what changes below is
    // the damage and nothing the shared setup did.
    assert_eq!(pages_at(&pinned.work, &pinned.token).await, pinned.pages);
    assert_eq!(counts_at(&pinned.work, &pinned.token).await, pinned.counts);

    let removed = remove_node_rows(dir.path(), &pinned.d.id.to_string());
    assert!(removed > 0, "the control removed no row");

    let damaged = pages_at(&pinned.work, &pinned.token).await;
    assert_ne!(damaged, pinned.pages, "the same read must change");
    assert_eq!(damaged[0]["listing"]["positions"], 5);
    assert_eq!(keys(&damaged[1]), ["c", "e"], "later cards moved up");
    assert_eq!(keys(&damaged[2]), ["f"]);
    assert_ne!(
        counts_at(&pinned.work, &pinned.token).await,
        pinned.counts,
        "the counts at the pin must change"
    );

    let removed = remove_node_rows(dir.path(), &pinned.a_note.id.to_string());
    assert!(removed > 0, "the control removed no row");

    let refused = try_search(
        &pinned.work,
        json!({"listing": pinned.token, "offset": 0, "limit": 2}),
    )
    .await;
    assert!(
        matches!(
            &refused,
            Err(BoardSearchRefusal::Work(e))
                if matches!(**e, hylla_work::WorkError::Corrupt { .. })
        ),
        "the page holding the card refuses: {refused:?}"
    );
    let other = search(
        &pinned.work,
        json!({"listing": pinned.token, "offset": 2, "limit": 2}),
    )
    .await;
    assert_eq!(
        answer_of(&other),
        damaged[1],
        "a page without it still reads"
    );
}
