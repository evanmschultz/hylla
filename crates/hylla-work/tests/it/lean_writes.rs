//! The board's writes on a Lean file: a new card, a comment, an edit of a
//! card's title or text and a move each take one write number and write the
//! rows the board design names, and nothing else. Real files, raw reads of
//! what SQLite stored; the board reads of a Lean file are not built yet.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{NodeId, Snapshot};
use hylla_storage::StorageError;
use hylla_test_support::board_format::{create_lean_at, prepare_board_file};
use hylla_work::line_patch::{Patch, apply};
use hylla_work::{
    Author, BoardChange, BoardFormat, CardChange, ChangeLine, DeclaredColumns, EntryMeta, NewCard,
    NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "doing"]).expect("columns")
}

/// A Lean board file at a new path, and the graph its writes go through.
async fn lean(dir: &tempfile::TempDir) -> (Utf8PathBuf, WorkGraph) {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    create_lean_at(path.as_std_path()).expect("lean file");
    let work = WorkGraph::open_lean_writes_at(&path, &cascade())
        .await
        .expect("open");
    assert_eq!(work.format(), BoardFormat::Lean);
    (path, work)
}

fn ann() -> Author {
    Author::new("ann").expect("author")
}

fn new_card(key: &str, title: &str, body: &str) -> NewCard {
    NewCard {
        key: key.into(),
        author: ann(),
        title: title.into(),
        column: "todo".into(),
        body: body.into(),
        to: Vec::new(),
    }
}

fn line(change: BoardChange) -> ChangeLine {
    ChangeLine {
        author: Author::new("bob").expect("author"),
        body: "words a reader builds from the change row".into(),
        change,
        to: vec!["cy".into()],
    }
}

fn moved(from: &str, to: &str) -> ChangeLine {
    line(BoardChange::Moved {
        from: from.into(),
        to: to.into(),
        position: None,
        revealed: false,
        concealed: false,
    })
}

fn edited() -> ChangeLine {
    line(BoardChange::Edited {
        title: true,
        body: true,
    })
}

fn raw(path: &Utf8PathBuf) -> rusqlite::Connection {
    rusqlite::Connection::open(path.as_std_path()).expect("raw")
}

fn scalar(path: &Utf8PathBuf, sql: &str) -> i64 {
    raw(path).query_row(sql, [], |row| row.get(0)).expect(sql)
}

/// What a write may add to the file, counted by raw reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counts {
    items: i64,
    places: i64,
    changes: i64,
    links: i64,
    text_bytes: i64,
    clock: i64,
}

fn counts(path: &Utf8PathBuf) -> Counts {
    Counts {
        items: scalar(path, "SELECT count(*) FROM nodes"),
        places: scalar(path, "SELECT count(*) FROM board_place"),
        changes: scalar(path, "SELECT count(*) FROM board_change"),
        links: scalar(path, "SELECT count(*) FROM edges"),
        text_bytes: scalar(path, "SELECT coalesce(sum(length(content)), 0) FROM nodes"),
        clock: scalar(path, "SELECT last FROM board_clock WHERE id = 1"),
    }
}

/// One item row: (row, uuid, snapshot_start, changed_seq, maker, content).
fn item(path: &Utf8PathBuf, id: &NodeId) -> (i64, String, i64, i64, String, String) {
    raw(path)
        .query_row(
            "SELECT row, uuid, snapshot_start, changed_seq, maker, content FROM nodes WHERE node_id = ?1",
            [id.as_str()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .expect("item")
}

fn changed_seq(path: &Utf8PathBuf, id: &NodeId) -> Snapshot {
    Snapshot::new(item(path, id).3)
}

/// A card's place row: (column, saved_rank, pinned, archived, colour, parent).
type Place = (
    String,
    Option<String>,
    bool,
    bool,
    Option<String>,
    Option<String>,
);

fn place(path: &Utf8PathBuf, id: &NodeId) -> Place {
    raw(path)
        .query_row(
            "SELECT column, saved_rank, pinned, archived, colour, parent FROM board_place WHERE card = ?1",
            [id.as_str()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .expect("place")
}

/// One change row: (seq, field, old_value, old_written_seq, patch, whole, text_hash, to_list).
type Change = (
    i64,
    String,
    Option<String>,
    Option<i64>,
    Option<Vec<u8>>,
    bool,
    Option<Vec<u8>>,
    Option<String>,
);

fn changes(path: &Utf8PathBuf, id: &NodeId) -> Vec<Change> {
    let conn = raw(path);
    let mut stmt = conn
        .prepare(
            "SELECT seq, field, old_value, old_written_seq, patch, whole, text_hash, to_list
               FROM board_change WHERE item = ?1 ORDER BY seq, field",
        )
        .expect("prepare");
    stmt.query_map([id.as_str()], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
            row.get(6)?,
            row.get(7)?,
        ))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

/// The board design's red-first case: a move on a Lean board writes exactly
/// one place row and one change row, and not one byte of text.
#[tokio::test]
async fn a_move_writes_one_place_row_and_one_change_row_and_no_text() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "Its text.\n"), &columns())
        .await
        .expect("card")
        .id;
    let made = changed_seq(&path, &card);
    let before = counts(&path);
    let text_before = scalar(&path, "SELECT count(*) FROM board_text");

    let seq = work
        .lean_change_card(
            &card,
            made,
            CardChange {
                column: Some("doing".into()),
                ..CardChange::default()
            },
            moved("todo", "doing"),
            &columns(),
        )
        .await
        .expect("move");

    let after = counts(&path);
    assert_eq!(
        after,
        Counts {
            changes: before.changes + 1,
            clock: seq.value(),
            ..before
        },
        "one change row; the item, place and link rows and the text bytes stay"
    );
    assert_eq!(
        seq.value() - made.value(),
        Snapshot::SCALE,
        "one write number"
    );
    assert_eq!(
        scalar(&path, "SELECT count(*) FROM board_text"),
        text_before,
        "no text was indexed again"
    );
    assert_eq!(
        place(&path, &card),
        ("doing".into(), None, false, false, None, None),
        "the one place row holds the new column"
    );
    assert_eq!(changed_seq(&path, &card), seq, "the card is stamped");
    assert_eq!(
        changes(&path, &card),
        vec![(
            seq.value(),
            "column".into(),
            Some("todo".into()),
            Some(made.value()),
            None,
            false,
            None,
            Some("[\"cy\"]".into()),
        )],
        "the change row holds the older column and whom the line goes to, and no text"
    );
}

/// A new card is one item row and one place row in one write, with no change
/// row; it reads back through the storage's own node read. A parent is the
/// place row's, not a link.
#[tokio::test]
async fn a_new_card_is_one_item_row_and_one_place_row() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let before = counts(&path);
    let parent = work
        .create_card(new_card("p", "Parent", "The parent.\n"), &columns())
        .await
        .expect("parent");
    let after_parent = counts(&path);
    assert_eq!(
        (
            after_parent.items,
            after_parent.places,
            after_parent.changes,
            after_parent.links
        ),
        (
            before.items + 1,
            before.places + 1,
            before.changes,
            before.links
        )
    );
    assert_eq!(after_parent.clock - before.clock, Snapshot::SCALE);

    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let child = work
        .create_card_referencing(
            new_card("c", "Child", "Under the parent.\n"),
            &columns(),
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
    let after = counts(&path);
    assert_eq!(
        (after.items, after.places, after.changes, after.links),
        (
            after_parent.items + 1,
            after_parent.places + 1,
            after_parent.changes,
            after_parent.links
        ),
        "no child_of link: the parent is the place row's"
    );
    assert_eq!(
        place(&path, &child.id),
        (
            "todo".into(),
            None,
            false,
            false,
            None,
            Some(parent.id.as_str().to_owned())
        )
    );

    let read = work.node(&child.id).await.expect("read back");
    assert_eq!(read.kind, WorkNodeKind::Card);
    assert_eq!(read.title.as_deref(), Some("Child"));
    assert_eq!(read.body, "Under the parent.\n");
    assert_eq!(read.author.as_str(), "ann");
    assert_eq!(read.uuid, child.uuid);
    let (_, _, start, changed, maker, _) = item(&path, &child.id);
    assert_eq!(
        (start, changed, maker.as_str()),
        (after.clock, after.clock, "ann")
    );
}

/// An edit rewrites the card's row in place: it keeps its row, uuid, start
/// and maker, takes the edit's number, and its change rows give back the
/// older title and, through the patch, the older text.
#[tokio::test]
async fn an_edit_rewrites_the_card_in_place_and_keeps_the_older_text_in_change_rows() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let old_body: String = (0..30).map(|i| format!("line {i}\n")).collect();
    let new_body = old_body.replace("line 12\n", "line twelve\n");
    let card = work
        .create_card(new_card("a", "Old title", &old_body), &columns())
        .await
        .expect("card")
        .id;
    let made = changed_seq(&path, &card);
    let (row, uuid, start, _, maker, _) = item(&path, &card);
    let before = counts(&path);

    let seq = work
        .lean_change_card(
            &card,
            made,
            CardChange {
                title: Some("New title".into()),
                body: Some(new_body.clone()),
                ..CardChange::default()
            },
            edited(),
            &columns(),
        )
        .await
        .expect("edit");

    assert_eq!(
        seq.value() - made.value(),
        Snapshot::SCALE,
        "one write number"
    );
    let (row_after, uuid_after, start_after, changed, maker_after, _) = item(&path, &card);
    assert_eq!(
        (row_after, uuid_after, start_after, maker_after),
        (row, uuid, start, maker),
        "the row, its uuid, its start and its maker stay"
    );
    assert_eq!(changed, seq.value(), "changed_seq takes the edit's number");
    let after = counts(&path);
    assert_eq!(
        (after.items, after.places, after.links, after.changes),
        (
            before.items,
            before.places,
            before.links,
            before.changes + 2
        )
    );
    let read = work.node(&card).await.expect("read");
    assert_eq!(
        (read.title.as_deref(), read.body.as_str()),
        (Some("New title"), new_body.as_str())
    );

    let rows = changes(&path, &card);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let (text, title) = (&rows[0], &rows[1]);
    assert_eq!(
        (title.0, title.1.as_str(), title.2.as_deref(), title.3),
        (seq.value(), "title", Some("Old title"), Some(made.value()))
    );
    assert_eq!(
        (text.0, text.1.as_str(), text.5),
        (seq.value(), "text", false)
    );
    let patch = Patch::from_bytes(text.4.as_deref().expect("a patch")).expect("patch bytes");
    assert_eq!(apply(&patch, &new_body).expect("rebuild"), old_body);
    assert_eq!(
        text.6.as_deref(),
        Some(patch.old_hash().as_slice()),
        "the hash of the older text"
    );
    assert!(
        text.4.as_ref().expect("patch").len() < old_body.len(),
        "the patch holds only what changed"
    );
}

/// An edit or a move anchored on a number the card no longer has is refused
/// as drift and writes nothing.
#[tokio::test]
async fn a_stale_edit_or_move_is_refused_as_drift_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    let made = changed_seq(&path, &card);
    let now = work
        .lean_change_card(
            &card,
            made,
            CardChange {
                body: Some("Two.\n".into()),
                ..CardChange::default()
            },
            edited(),
            &columns(),
        )
        .await
        .expect("first edit");
    let cases = [
        (
            "a stale edit",
            CardChange {
                body: Some("Three.\n".into()),
                ..CardChange::default()
            },
            edited(),
        ),
        (
            "a stale move",
            CardChange {
                column: Some("doing".into()),
                ..CardChange::default()
            },
            moved("todo", "doing"),
        ),
    ];
    let before = counts(&path);
    let content = item(&path, &card).5;
    for (case, change, line) in cases {
        let refused = work
            .lean_change_card(&card, made, change, line, &columns())
            .await;
        match refused {
            Err(WorkError::LeanDrift {
                item,
                expected,
                found,
            }) => assert_eq!(
                (item.as_str(), expected, found),
                (card.as_str(), Some(made.value()), Some(now.value())),
                "{case}"
            ),
            other => panic!("{case}: {other:?}"),
        }
        assert_eq!(counts(&path), before, "{case}: nothing landed");
        assert_eq!(item(&path, &card).5, content, "{case}");
    }
}

/// A comment is its own item with its `on` link to the card and no change
/// row; the card's row is not touched. On a card that holds a saved rank, the
/// comment's activity clears it in the same write.
#[tokio::test]
async fn a_comment_is_its_own_item_with_its_link_to_the_card() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    let card_seq = changed_seq(&path, &card);
    let before = counts(&path);
    let comment = |key: &str| NewWorkNode {
        kind: WorkNodeKind::Comment,
        key: key.into(),
        author: Author::new("bob").expect("author"),
        body: "A word on it.".into(),
        to: vec!["ann".into()],
    };
    let first = work
        .create_entry(
            comment("c1"),
            &[(WorkEdgeKind::On, card.clone())],
            EntryMeta::default(),
        )
        .await
        .expect("comment");
    let after = counts(&path);
    assert_eq!(
        (after.items, after.links, after.places, after.changes),
        (
            before.items + 1,
            before.links + 1,
            before.places,
            before.changes
        ),
        "one item row and one link; no place row and no change row"
    );
    assert_eq!(after.clock - before.clock, Snapshot::SCALE);
    let (_, _, start, changed, maker, _) = item(&path, &first.id);
    assert_eq!(
        (start, changed, maker.as_str()),
        (after.clock, after.clock, "bob")
    );
    let link: (String, String, String) = raw(&path)
        .query_row(
            "SELECT from_id, to_id, relation_kind FROM edges",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("link");
    assert_eq!(
        link,
        (
            first.id.as_str().to_owned(),
            card.as_str().to_owned(),
            "on".to_owned()
        )
    );
    assert_eq!(
        changed_seq(&path, &card),
        card_seq,
        "the card's row is not touched"
    );
    let read = work.node(&first.id).await.expect("read back");
    assert_eq!(
        (read.kind, read.body.as_str(), read.to.clone()),
        (
            WorkNodeKind::Comment,
            "A word on it.",
            vec!["ann".to_owned()]
        )
    );

    // A saved order, as a later ticket writes one, ends at the next comment.
    raw(&path)
        .execute(
            "UPDATE board_place SET saved_rank = 'a0' WHERE card = ?1",
            [card.as_str()],
        )
        .expect("a saved rank");
    let second = work
        .create_entry(
            comment("c2"),
            &[(WorkEdgeKind::On, card.clone())],
            EntryMeta::default(),
        )
        .await
        .expect("second comment");
    assert_eq!(place(&path, &card).1, None, "the saved rank is cleared");
    assert_eq!(
        changed_seq(&path, &card),
        changed_seq(&path, &second.id),
        "in the comment's own write"
    );
    assert_eq!(counts(&path).changes, before.changes, "still no change row");
}

/// Each action is one write: the board clock rises by exactly one band.
#[tokio::test]
async fn each_action_takes_one_write_number() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let mut card: Option<NodeId> = None;
    for action in ["create", "comment", "edit", "move", "edit and move"] {
        let before = counts(&path).clock;
        match action {
            "create" => {
                card = Some(
                    work.create_card(new_card("a", "A card", "One.\n"), &columns())
                        .await
                        .expect(action)
                        .id,
                );
            }
            "comment" => {
                let on = card.clone().expect("card");
                work.create_entry(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: "c".into(),
                        author: ann(),
                        body: "A word.".into(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, on)],
                    EntryMeta::default(),
                )
                .await
                .expect(action);
            }
            _ => {
                let id = card.clone().expect("card");
                let change = match action {
                    "edit" => CardChange {
                        title: Some("Another title".into()),
                        ..CardChange::default()
                    },
                    "move" => CardChange {
                        column: Some("doing".into()),
                        ..CardChange::default()
                    },
                    _ => CardChange {
                        column: Some("todo".into()),
                        body: Some("Two.\n".into()),
                        ..CardChange::default()
                    },
                };
                work.lean_change_card(&id, changed_seq(&path, &id), change, edited(), &columns())
                    .await
                    .expect(action);
            }
        }
        assert_eq!(counts(&path).clock - before, Snapshot::SCALE, "{action}");
    }
}

/// A change that changes nothing writes nothing; a change this ticket does
/// not build on Lean, and a column the board does not declare, are refused
/// before anything is written.
#[tokio::test]
async fn a_change_of_nothing_writes_nothing_and_an_unbuilt_change_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    let made = changed_seq(&path, &card);
    let before = counts(&path);
    let same = work
        .lean_change_card(
            &card,
            made,
            CardChange {
                column: Some("todo".into()),
                title: Some("A card".into()),
                body: Some("One.\n".into()),
                ..CardChange::default()
            },
            edited(),
            &columns(),
        )
        .await
        .expect("no change");
    assert_eq!(same, made);
    assert_eq!(counts(&path), before, "nothing written");

    let cases = [
        (
            "a pin",
            CardChange {
                pinned: Some(true),
                ..CardChange::default()
            },
            true,
        ),
        (
            "an archive",
            CardChange {
                archived: Some(true),
                ..CardChange::default()
            },
            true,
        ),
        (
            "a colour",
            CardChange {
                colour: Some(Some("red".into())),
                ..CardChange::default()
            },
            true,
        ),
        (
            "an undeclared column",
            CardChange {
                column: Some("nowhere".into()),
                ..CardChange::default()
            },
            false,
        ),
    ];
    for (case, change, not_built) in cases {
        let refused = work
            .lean_change_card(&card, made, change, edited(), &columns())
            .await;
        let is_not_built = matches!(
            refused,
            Err(WorkError::Storage(StorageError::NotBuiltForLean { .. }))
        );
        assert!(refused.is_err(), "{case}");
        assert_eq!(is_not_built, not_built, "{case}: {refused:?}");
        assert_eq!(counts(&path), before, "{case}: nothing written");
    }
}

/// The Lean writes open only a Lean file: a Legacy or Compact one is refused
/// and keeps its stamp.
#[tokio::test]
async fn the_lean_writes_open_only_a_lean_file() {
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let dir = tempfile::tempdir().expect("dir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        prepare_board_file(path.as_std_path(), format).expect("board file");
        let stamp = || scalar(&path, "PRAGMA user_version");
        let before = stamp();
        let refused = WorkGraph::open_lean_writes_at(&path, &cascade()).await;
        assert!(
            matches!(
                refused,
                Err(WorkError::Storage(StorageError::LeanOnly { .. }))
            ),
            "{format:?}: {:?}",
            refused.err()
        );
        assert_eq!(stamp(), before, "{format:?}");
    }
}
