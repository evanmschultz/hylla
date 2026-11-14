//! Search by meaning learns which comments are board-change lines from the
//! Compact file's index of them, never from their rows. That read must name
//! exactly what the search reads from the rows where a file keeps no index: at
//! committed and working pins, over more ids than one window of the read holds,
//! on a board with lines, plain comments, a `change` of JSON null, edited lines,
//! a line written after a pin, a closed line, a line written in a working band,
//! cards and an id that names nothing.
//!
//! A pin sees a row when the row opened at or before it and is still open there.
//! A committed pin never sees a row a working band wrote, even one that opened
//! below it; a working pin sees every row open at its number, its own band's
//! included, so a later working pin of the same band sees what an earlier one
//! wrote.

#[path = "support/seeded_board.rs"]
mod seeded_board;

use std::collections::BTreeSet;

use camino::Utf8Path;
use futures::TryStreamExt;
use hylla_model::{ArtifactRef, Node, NodeId, Scope, Snapshot};
use hylla_storage::Storage;
use hylla_storage_sqlite::{SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::BoardFormat;
use hylla_work::{WorkGraph, WorkNodeKind};

const CARDS: usize = 260;

/// A second handle on the board's file, after its full schema step, as the
/// board graph holds its own.
async fn file_of(path: &Utf8Path) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work)
        .await
        .expect("open");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("contention");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store
}

fn comment(work: &WorkGraph, key: &str) -> NodeId {
    work.id_for(WorkNodeKind::Comment, key).expect("comment id")
}

fn plain(work: &WorkGraph, card: usize, n: usize) -> NodeId {
    comment(work, &seeded_board::plain_key(card, n))
}

fn committed(band: i64) -> Snapshot {
    Snapshot::committed(band).expect("pin")
}

/// The lines among `ids` at `at` as the search reads them from the rows: the
/// pinned read by ids the search makes where its file keeps no index, each row
/// decoded by the board and asked whether it is a board-change line. The
/// board's decoder is reached through its view at `at`, which reads under the
/// same pin; each row's window is held equal there, so the row decoded is the
/// row read.
async fn rows_say(
    file: &SqliteStorage,
    work: &WorkGraph,
    scope: &Scope,
    ids: &[NodeId],
    at: Snapshot,
) -> BTreeSet<NodeId> {
    let rows: Vec<Node> = Storage::nodes_by_ids_at(file, scope, ids, at)
        .try_collect()
        .await
        .expect("the rows");
    let view = work.head_at(at).await.expect("the board at the pin");
    let mut lines = BTreeSet::new();
    for row in &rows {
        let held = view.version(&row.core.id).expect("the decoded row");
        assert_eq!(held.window, row.version, "{} at {at:?}", row.core.id);
        if held.node.is_board_change() {
            lines.insert(row.core.id.clone());
        }
    }
    lines
}

#[tokio::test]
async fn the_change_lines_index_answers_as_the_rows_at_every_pin() {
    let board = seeded_board::seed_in_bulk_as(
        &seeded_board::BoardShape {
            columns: vec![("backlog".to_owned(), CARDS)],
            plain_comments: 2,
            addressed_comments: 0,
        },
        BoardFormat::Compact,
    )
    .await;
    // Each card and comment of the seed is its own write, so the seed ends at
    // band 450; every edit below lands after it.
    let ids = &board.work;
    let (null_change, made_line, made_plain, closed) = (
        plain(ids, 1, 0),
        plain(ids, 2, 0),
        plain(ids, 3, 1),
        plain(ids, 6, 1),
    );
    let (after, working, template) = (
        comment(ids, "written-after"),
        comment(ids, "written-working"),
        plain(ids, 0, 0),
    );
    let line = r#"json('{"action":"pinned"}')"#;
    let board = seeded_board::edited(board, |conn| {
        conn.execute_batch(&format!(
            "UPDATE nodes SET content = json_set(content, '$.change', {line})
               WHERE kind = 'work.comment' AND name LIKE '%-p1'
               AND CAST(substr(name, 6, 5) AS INTEGER) % 3 = 0;
             UPDATE nodes SET content = json_set(content, '$.change', json('null'))
               WHERE node_id = '{null_change}';
             UPDATE nodes SET version_end = 500000000
               WHERE node_id IN ('{made_line}', '{made_plain}') AND version_end IS NULL;
             INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
               SELECT scope_kind, artifact_id, branch, node_id, kind, name, 500000000, NULL,
                      CASE WHEN node_id = '{made_line}' THEN json_set(content, '$.change', {line})
                           ELSE json_remove(content, '$.change') END
               FROM nodes WHERE node_id IN ('{made_line}', '{made_plain}') AND version_end = 500000000;
             UPDATE nodes SET version_end = 550000000
               WHERE node_id = '{closed}' AND version_end IS NULL;
             INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
               SELECT scope_kind, artifact_id, branch, '{after}', kind, 'written-after', 600000000, NULL,
                      json_set(content, '$.change', {line})
               FROM nodes WHERE node_id = '{template}';
             INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
               SELECT scope_kind, artifact_id, branch, '{working}', kind, 'written-working', 700000001, NULL,
                      json_set(content, '$.change', {line})
               FROM nodes WHERE node_id = '{template}';"
        ))
        .expect("the edits");
    })
    .await;
    let work = &board.work;
    let mut asked: Vec<NodeId> = (0..CARDS)
        .flat_map(|card| [plain(work, card, 0), plain(work, card, 1)])
        .collect();
    asked.extend([
        after.clone(),
        working.clone(),
        comment(work, "never-written"),
    ]);
    asked.extend(board.cards.iter().take(10).cloned());
    assert!(asked.len() > 2 * 256, "more ids than two windows hold");

    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    let file = file_of(&board.path).await;
    let working_at = |base, seq| Snapshot::working(base, seq).expect("pin");
    let pins = [
        committed(100),
        committed(450),
        committed(520),
        committed(650),
        committed(750),
        working_at(650, 1),
        working_at(700, 1),
        working_at(700, 2),
    ];
    let mut answers = Vec::new();
    for at in pins {
        let read: BTreeSet<NodeId> = file
            .work_change_lines_among_at(&scope, &asked, at)
            .await
            .expect("the indexed read")
            .expect("a Compact file answers")
            .into_iter()
            .collect();
        assert_eq!(
            read,
            rows_say(&file, work, &scope, &asked, at).await,
            "{at:?}"
        );
        assert!(!read.is_empty(), "{at:?}");
        answers.push(read);
    }

    // What each named row is at each pin, in the order of `pins`: `L` a line.
    // The working band's line opens at `working(700, 1)`: no committed pin sees
    // it, 750 included, nor the earlier `working(650, 1)`; both pins of its band
    // do.
    for (id, wanted, what) in [
        (plain(work, 0, 1), "LLLLLLLL", "a line"),
        (plain(work, 0, 0), "........", "a plain comment"),
        (null_change, "........", "a change of JSON null"),
        (made_line, "..LLLLLL", "made a line at 500"),
        (made_plain, "LL......", "made plain at 500"),
        (closed, "LLL.....", "closed at 550"),
        (after, "...LLLLL", "written at 600"),
        (working, "......LL", "written in a working band"),
        (board.cards[0].clone(), "........", "a card"),
    ] {
        let found: String = answers
            .iter()
            .map(|lines| if lines.contains(&id) { 'L' } else { '.' })
            .collect();
        assert_eq!(found, wanted, "{what}: {id}");
    }
}
