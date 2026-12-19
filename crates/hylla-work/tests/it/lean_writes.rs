//! The board's writes on a Lean file: a new card, a comment, an edit of a
//! card's title or text, a move, a pin, an archive, a colour, a parent, an
//! assignment and an answer each take one write number and write the rows
//! the board design names, and nothing else. Real files, raw reads of what
//! SQLite stored; the board reads of a Lean file are not built yet.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{LeanBoardWrite, LeanOp, StorageError};
use hylla_test_support::board_format::{create_lean_at, prepare_board_file};
use hylla_work::line_patch::{Patch, apply};
use hylla_work::{
    AssignmentRecord, Author, BoardChange, BoardFormat, CardChange, ChangeLine, DeclaredColumns,
    EntryMeta, NewCard, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNodeKind,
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

    // The card is given a saved rank by hand, as no Lean write sets one, so
    // the next comment has a saved order to end.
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

/// A change that changes nothing writes nothing; a change the board design
/// names no rows for on Lean (a kind, recipients, editors, a place within a
/// column), a column the board does not declare and a padded colour are
/// refused before anything is written.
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
            "a kind",
            CardChange {
                card_kind: Some(Some("bug".into())),
                ..CardChange::default()
            },
            edited(),
            true,
        ),
        (
            "recipients",
            CardChange {
                to: Some(vec!["dee".into()]),
                ..CardChange::default()
            },
            edited(),
            true,
        ),
        (
            "editors",
            CardChange {
                editors: Some(vec!["dee".into()]),
                ..CardChange::default()
            },
            edited(),
            true,
        ),
        (
            "a place within its column",
            CardChange::default(),
            line(BoardChange::Reordered {
                column: "todo".into(),
                position: 1,
            }),
            true,
        ),
        (
            "a move to a place in another column",
            CardChange {
                column: Some("doing".into()),
                ..CardChange::default()
            },
            line(BoardChange::Moved {
                from: "todo".into(),
                to: "doing".into(),
                position: Some(0),
                revealed: false,
                concealed: false,
            }),
            true,
        ),
        (
            "an undeclared column",
            CardChange {
                column: Some("nowhere".into()),
                ..CardChange::default()
            },
            edited(),
            false,
        ),
        (
            "a colour no reader could tell apart",
            CardChange {
                colour: Some(Some(" red".into())),
                ..CardChange::default()
            },
            edited(),
            false,
        ),
    ];
    for (case, change, line, not_built) in cases {
        let refused = work
            .lean_change_card(&card, made, change, line, &columns())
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

/// One step of the place changes below: a card change with its line, or a
/// new parent by its key.
#[derive(Clone)]
enum Step {
    Change(Box<(CardChange, BoardChange)>),
    Parent(Option<&'static str>),
}

/// A card change and the line that records it, as one step.
fn step(change: CardChange, said: BoardChange) -> Step {
    Step::Change(Box::new((change, said)))
}

/// The place a step leaves: pinned, archived, its colour, its parent's key.
type Placed = (bool, bool, Option<&'static str>, Option<&'static str>);

/// One case: its name, its step, the change row's field and older value,
/// and the place it leaves.
type PlaceCase = (&'static str, Step, &'static str, Option<String>, Placed);

/// Pin, archive, colour and parent each write one place row and one change
/// row holding the older value, with no text, in one write number; each
/// ends a saved order; each refuses a stale number as drift and writes
/// nothing.
#[tokio::test]
async fn a_pin_archive_colour_or_parent_writes_one_place_row_and_one_change_row() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let parent = work
        .create_card(new_card("p", "Parent", "The parent.\n"), &columns())
        .await
        .expect("parent")
        .id;
    let card = work
        .create_card(new_card("a", "A card", "Its text.\n"), &columns())
        .await
        .expect("card")
        .id;
    let card_id = |key: &str| {
        if key == "p" {
            parent.clone()
        } else {
            card.clone()
        }
    };
    let flag = |pinned: Option<bool>, archived: Option<bool>| CardChange {
        pinned,
        archived,
        ..CardChange::default()
    };
    let colour = |colour: Option<&str>| CardChange {
        colour: Some(colour.map(str::to_owned)),
        ..CardChange::default()
    };
    let styled = |colour: Option<&str>| BoardChange::Styled {
        kind: None,
        colour: colour.map(str::to_owned),
    };
    // (case, step, field, older value, place after: pinned, archived, colour, parent)
    let cases: Vec<PlaceCase> = vec![
        (
            "a pin",
            step(flag(Some(true), None), BoardChange::Pinned),
            "pin",
            Some("false".into()),
            (true, false, None, None),
        ),
        (
            "an unpin",
            step(flag(Some(false), None), BoardChange::Unpinned),
            "pin",
            Some("true".into()),
            (false, false, None, None),
        ),
        (
            "an archive",
            step(flag(None, Some(true)), BoardChange::Archived),
            "archive",
            Some("false".into()),
            (false, true, None, None),
        ),
        (
            "a restore",
            step(flag(None, Some(false)), BoardChange::Restored),
            "archive",
            Some("true".into()),
            (false, false, None, None),
        ),
        (
            "a colour",
            step(colour(Some("red")), styled(Some("red"))),
            "colour",
            None,
            (false, false, Some("red"), None),
        ),
        (
            "a colour cleared",
            step(colour(None), styled(None)),
            "colour",
            Some("red".into()),
            (false, false, None, None),
        ),
        (
            "a parent",
            Step::Parent(Some("p")),
            "parent",
            None,
            (false, false, None, Some("p")),
        ),
        (
            "a parent cleared",
            Step::Parent(None),
            "parent",
            Some(parent.as_str().to_owned()),
            (false, false, None, None),
        ),
    ];
    for (case, step, field, old, (pinned, archived, colour, under)) in cases {
        // Each card is given a saved rank by hand, as no Lean write sets one,
        // so each change has a saved order to end.
        raw(&path)
            .execute(
                "UPDATE board_place SET saved_rank = 'a0' WHERE card = ?1",
                [card.as_str()],
            )
            .expect("a saved rank");
        let expected = changed_seq(&path, &card);
        let before = counts(&path);
        let text_before = scalar(&path, "SELECT count(*) FROM board_text");
        let place_rows = || {
            let conn = raw(&path);
            let mut stmt = conn
                .prepare("SELECT card, column, saved_rank, pinned, archived, colour, parent FROM board_place ORDER BY card")
                .expect("prepare");
            stmt.query_map([], |row| {
                Ok(format!(
                    "{:?}",
                    (
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, bool>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                    )
                ))
            })
            .expect("query")
            .collect::<Result<Vec<_>, _>>()
            .expect("rows")
        };
        let places_before = place_rows();
        let run = |at: Snapshot| {
            let work = &work;
            let card = card.clone();
            let step = step.clone();
            let to = match &step {
                Step::Parent(to) => to.map(card_id),
                Step::Change(..) => None,
            };
            async move {
                match step {
                    Step::Change(boxed) => {
                        let (change, said) = *boxed;
                        work.lean_change_card(&card, at, change, line(said), &columns())
                            .await
                    }
                    Step::Parent(_) => {
                        work.lean_reparent_card(
                            &card,
                            at,
                            to.as_ref(),
                            line(BoardChange::Reparented {
                                from: None,
                                to: to.clone(),
                            }),
                        )
                        .await
                    }
                }
            }
        };
        let seq = run(expected).await.expect(case);

        let after = counts(&path);
        assert_eq!(
            after,
            Counts {
                changes: before.changes + 1,
                clock: seq.value(),
                ..before
            },
            "{case}: one change row; the item, place and link counts and the text bytes stay"
        );
        assert_eq!(
            seq.value() - expected.value(),
            Snapshot::SCALE,
            "{case}: one write number"
        );
        assert_eq!(
            scalar(&path, "SELECT count(*) FROM board_text"),
            text_before,
            "{case}: no text was indexed again"
        );
        let places_after = place_rows();
        let changed: Vec<_> = places_after
            .iter()
            .zip(&places_before)
            .filter(|(now, was)| now != was)
            .collect();
        assert_eq!(
            changed.len(),
            1,
            "{case}: one place row changed: {changed:?}"
        );
        assert_eq!(
            place(&path, &card),
            (
                "todo".into(),
                None,
                pinned,
                archived,
                colour.map(str::to_owned),
                under.map(|key| card_id(key).as_str().to_owned()),
            ),
            "{case}: the place row holds the change, and the saved rank is gone"
        );
        assert_eq!(
            changed_seq(&path, &card),
            seq,
            "{case}: the card is stamped"
        );
        let rows = changes(&path, &card);
        assert_eq!(
            rows.last(),
            Some(&(
                seq.value(),
                field.to_owned(),
                old,
                Some(expected.value()),
                None,
                false,
                None,
                Some("[\"cy\"]".into()),
            )),
            "{case}: the change row holds the older value and whom the line goes to"
        );

        let stale = run(expected).await;
        match stale {
            Err(WorkError::LeanDrift {
                item,
                expected: said,
                found,
            }) => assert_eq!(
                (item.as_str(), said, found),
                (card.as_str(), Some(expected.value()), Some(seq.value())),
                "{case}: stale"
            ),
            other => panic!("{case}: stale: {other:?}"),
        }
        assert_eq!(
            counts(&path),
            after,
            "{case}: the stale write wrote nothing"
        );
    }
}

/// A card cannot go under itself or under a card below it, nor under a card
/// that does not exist; each refusal writes nothing. Asking for the parent it
/// has writes nothing and answers the number it was asked at.
#[tokio::test]
async fn a_parent_that_would_loop_or_is_missing_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let top = work
        .create_card(new_card("top", "Top", "Top.\n"), &columns())
        .await
        .expect("top")
        .id;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let below = work
        .create_card_referencing(
            new_card("below", "Below", "Below.\n"),
            &columns(),
            &limits,
            Vec::new(),
            &[],
            Some(&top),
        )
        .await
        .expect("below")
        .id;
    let missing = work.id_for(WorkNodeKind::Card, "missing").expect("id");
    let reparent = |to: Option<NodeId>| line(BoardChange::Reparented { from: None, to });
    let before = counts(&path);
    let at = changed_seq(&path, &top);

    let refused = work
        .lean_reparent_card(&top, at, Some(&top), reparent(Some(top.clone())))
        .await;
    assert!(
        matches!(refused, Err(WorkError::SelfParent { .. })),
        "{refused:?}"
    );
    let refused = work
        .lean_reparent_card(&top, at, Some(&below), reparent(Some(below.clone())))
        .await;
    assert!(
        matches!(
            refused,
            Err(WorkError::Storage(StorageError::LeanWriteInvalid { .. }))
        ),
        "a loop: {refused:?}"
    );
    let refused = work
        .lean_reparent_card(&top, at, Some(&missing), reparent(Some(missing.clone())))
        .await;
    assert!(
        matches!(refused, Err(WorkError::UnknownParent { .. })),
        "{refused:?}"
    );
    assert_eq!(counts(&path), before, "nothing written");

    let below_at = changed_seq(&path, &below);
    let same = work
        .lean_reparent_card(&below, below_at, Some(&top), reparent(Some(top.clone())))
        .await
        .expect("the parent it has");
    assert_eq!(same, below_at);
    assert_eq!(counts(&path), before, "nothing written");
}

/// Two pins from one read: one lands, the other is refused as drift and is
/// not tried again.
#[tokio::test]
async fn of_two_pins_from_one_read_one_lands_and_one_drifts() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    let made = changed_seq(&path, &card);
    let before = counts(&path);
    let pin = || CardChange {
        pinned: Some(true),
        ..CardChange::default()
    };
    let declared = columns();
    let (first, second) = tokio::join!(
        work.lean_change_card(&card, made, pin(), line(BoardChange::Pinned), &declared),
        work.lean_change_card(&card, made, pin(), line(BoardChange::Pinned), &declared),
    );
    let (landed, drifted) = match (first, second) {
        (Ok(seq), Err(drift)) | (Err(drift), Ok(seq)) => (seq, drift),
        other => panic!("one lands and one drifts: {other:?}"),
    };
    assert!(
        matches!(drifted, WorkError::LeanDrift { .. }),
        "{drifted:?}"
    );
    let after = counts(&path);
    assert_eq!(
        (after.changes, after.clock),
        (before.changes + 1, landed.value()),
        "one change row and one write number"
    );
}

/// The work scope every Lean test file holds.
fn work_scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"))
}

/// A question on `card`, seeded as its own item row and `on` link: a Lean
/// board makes no question yet.
async fn seed_question(work: &WorkGraph, card: &NodeId, key: &str) -> NodeId {
    let id = work.id_for(WorkNodeKind::Question, key).expect("id");
    let payload = serde_json::json!({
        "uuid": uuid::Uuid::new_v4(),
        "author": "ann",
        "title": "Which way?",
        "body": "Left or right?",
        "to": ["bob"],
    });
    let open = SnapshotWindow::open(Snapshot::new(0));
    let node = Node {
        core: NodeCore {
            id: id.clone(),
            scope: work_scope(),
            kind: "work.question".into(),
            name: key.into(),
            locator: None,
            content: Some(payload.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: open,
        enrichment: None,
        position: None,
    };
    let edge = Edge {
        from: id.clone(),
        to: card.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(WorkEdgeKind::On.as_str().into()),
        scope: work_scope(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: open,
    };
    work.storage()
        .lean_board_write(
            &work_scope(),
            &LeanBoardWrite {
                ops: vec![
                    LeanOp::MakeNode {
                        node,
                        maker: "ann".into(),
                    },
                    LeanOp::MakeEdge { edge },
                ],
                changes: Vec::new(),
            },
        )
        .await
        .expect("seed the question");
    id
}

/// An answer is its own item row and its `answers` link to the question,
/// with one `settle` change row on the question, in one write number. A
/// second answer is refused as already answered and writes nothing.
#[tokio::test]
async fn an_answer_is_its_item_its_link_and_one_settle_row() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    let question = seed_question(&work, &card, "q1").await;
    let asked = changed_seq(&path, &question);
    let before = counts(&path);

    let answer = work
        .lean_answer(
            &question,
            Author::new("bob").expect("author"),
            "Left.".into(),
            vec!["ann".into()],
        )
        .await
        .expect("answer");
    let after = counts(&path);
    assert_eq!(
        (after.items, after.links, after.places, after.changes),
        (
            before.items + 1,
            before.links + 1,
            before.places,
            before.changes + 1
        ),
        "the answer's row, its link and one change row"
    );
    assert_eq!(
        changed_seq(&path, &question).value(),
        after.clock,
        "the settle stamps the question's row"
    );
    assert_eq!(
        after.clock - before.clock,
        Snapshot::SCALE,
        "one write number"
    );
    assert_eq!(answer.kind, WorkNodeKind::Answer);
    let (_, _, start, changed, maker, _) = item(&path, &answer.id);
    assert_eq!(
        (start, changed, maker.as_str()),
        (after.clock, after.clock, "bob")
    );
    let link: (String, String) = raw(&path)
        .query_row(
            "SELECT from_id, to_id FROM edges WHERE relation_kind = 'answers'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("the answers link");
    assert_eq!(
        link,
        (answer.id.as_str().to_owned(), question.as_str().to_owned())
    );
    assert_eq!(
        changes(&path, &question),
        vec![(
            after.clock,
            "settle".into(),
            None,
            Some(asked.value()),
            None,
            false,
            None,
            Some("[\"ann\"]".into()),
        )],
        "one settle row on the question"
    );
    let read = work.node(&answer.id).await.expect("read back");
    assert_eq!(
        (read.body.as_str(), read.to.clone()),
        ("Left.", vec!["ann".to_owned()])
    );

    let again = work
        .lean_answer(&question, ann(), "Right.".into(), Vec::new())
        .await;
    match again {
        Err(WorkError::AlreadyAnswered {
            question: asked_again,
            answer: kept,
        }) => assert_eq!((asked_again, kept), (question.clone(), answer.id.clone())),
        other => panic!("a second answer: {other:?}"),
    }
    assert_eq!(counts(&path), after, "the second answer wrote nothing");
}

/// An answer ends the saved order of the card its question sits on, in its
/// own write. A question on an item with no column is refused as no board
/// card, and one already answered under another id as already answered;
/// neither writes anything.
#[tokio::test]
async fn an_answer_ends_the_cards_saved_order_and_keeps_the_two_guards() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    // The card is given a saved rank by hand, as no Lean write sets one, so
    // the answer has a saved order to end.
    raw(&path)
        .execute(
            "UPDATE board_place SET saved_rank = 'a0' WHERE card = ?1",
            [card.as_str()],
        )
        .expect("a saved rank");
    let question = seed_question(&work, &card, "q1").await;
    let answer = work
        .lean_answer(&question, ann(), "Left.".into(), Vec::new())
        .await
        .expect("answer");
    assert_eq!(place(&path, &card).1, None, "the saved rank is cleared");
    assert_eq!(
        changed_seq(&path, &card),
        changed_seq(&path, &answer.id),
        "in the answer's own write"
    );

    let comment = work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "c".into(),
                author: ann(),
                body: "A word.".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.clone())],
            EntryMeta::default(),
        )
        .await
        .expect("comment")
        .id;
    let off_board = seed_question(&work, &comment, "q2").await;
    let answered = seed_question(&work, &card, "q3").await;
    let earlier = work.id_for(WorkNodeKind::Answer, "earlier").expect("id");
    let open = SnapshotWindow::open(Snapshot::new(0));
    work.storage()
        .lean_board_write(
            &work_scope(),
            &LeanBoardWrite {
                ops: vec![
                    LeanOp::MakeNode {
                        node: Node {
                            core: NodeCore {
                                id: earlier.clone(),
                                scope: work_scope(),
                                kind: "work.answer".into(),
                                name: "earlier".into(),
                                locator: None,
                                content: Some(
                                    serde_json::json!({
                                        "uuid": uuid::Uuid::new_v4(),
                                        "author": "bob",
                                        "body": "Right.",
                                    })
                                    .to_string(),
                                ),
                                veracity: None,
                                embedding_rejected: false,
                                external_calls: Vec::new(),
                                split_label: None,
                                structural_only: false,
                            },
                            version: open,
                            enrichment: None,
                            position: None,
                        },
                        maker: "bob".into(),
                    },
                    LeanOp::MakeEdge {
                        edge: Edge {
                            from: earlier.clone(),
                            to: answered.clone(),
                            edge_family: EdgeFamily::DependsOn,
                            relation_kind: Some(WorkEdgeKind::Answers.as_str().into()),
                            scope: work_scope(),
                            algo_provenance: "human-curated".into(),
                            confidence: 1.0,
                            confidence_tier: ConfidenceTier::Extracted,
                            veracity: None,
                            span: None,
                            version: open,
                        },
                    },
                ],
                changes: Vec::new(),
            },
        )
        .await
        .expect("an answer under another id");

    let before = counts(&path);
    match work
        .lean_answer(&off_board, ann(), "Left.".into(), Vec::new())
        .await
    {
        Err(WorkError::NotABoardCard { id }) => assert_eq!(id, comment),
        other => panic!("a question off the board: {other:?}"),
    }
    assert_eq!(counts(&path), before, "the refusal wrote nothing");
    match work
        .lean_answer(&answered, ann(), "Left.".into(), Vec::new())
        .await
    {
        Err(WorkError::AlreadyAnswered {
            question: asked,
            answer,
        }) => assert_eq!((asked, answer), (answered.clone(), earlier.clone())),
        other => panic!("a question answered under another id: {other:?}"),
    }
    assert_eq!(counts(&path), before, "the refusal wrote nothing");
}

fn record(card: &NodeId, assignee: &str) -> AssignmentRecord {
    AssignmentRecord {
        card: card.clone(),
        duty: None,
        owner: Some("orch".into()),
        assignee: Some(assignee.into()),
        rank: Some(1),
        state: "ready".into(),
        blocked_by: Vec::new(),
        note: None,
        held_by: None,
        started_by: None,
        offer: None,
        holder_ended: None,
        at: "2026-12-04T10:26:29Z".into(),
    }
}

/// An assignment's first write is its item row and its `duty_of` link, with
/// no change row; a later write rewrites the row in place, keeps its start,
/// takes the write's number and adds one `owner` change row holding the
/// older holder. A change of rank, state, note or blocker alone keeps the
/// holder and adds no change row. A scope text over the limit, or empty, is
/// refused, and a stale number is refused as drift; neither writes anything.
#[tokio::test]
async fn an_assignment_is_made_once_and_then_rewritten_in_place_with_one_owner_row() {
    let dir = tempfile::tempdir().expect("dir");
    let (path, work) = lean(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let card = work
        .create_card(new_card("a", "A card", "One.\n"), &columns())
        .await
        .expect("card")
        .id;
    let before = counts(&path);
    let (duty, made) = work
        .lean_assign(
            record(&card, "bob"),
            "The whole card.".into(),
            ann(),
            None,
            &limits,
        )
        .await
        .expect("first write");
    let after_made = counts(&path);
    assert_eq!(
        (
            after_made.items,
            after_made.links,
            after_made.places,
            after_made.changes
        ),
        (
            before.items + 1,
            before.links + 1,
            before.places,
            before.changes
        ),
        "its row and its link; no change row"
    );
    assert_eq!(after_made.clock, made.value());
    assert_eq!(made.value() - before.clock, Snapshot::SCALE);
    let duty_link: String = raw(&path)
        .query_row(
            "SELECT to_id FROM edges WHERE relation_kind = 'duty_of' AND from_id = ?1",
            [duty.as_str()],
            |row| row.get(0),
        )
        .expect("the duty_of link");
    assert_eq!(duty_link, card.as_str());
    let (row, uuid, start, _, maker, _) = item(&path, &duty);

    let moved_on = work
        .lean_assign(
            record(&card, "cy"),
            "The whole card.".into(),
            ann(),
            Some(made),
            &limits,
        )
        .await
        .expect("a new holder")
        .1;
    let after = counts(&path);
    assert_eq!(
        (after.items, after.links, after.places, after.changes),
        (
            after_made.items,
            after_made.links,
            after_made.places,
            after_made.changes + 1
        ),
        "one change row, nothing else added"
    );
    assert_eq!(
        moved_on.value() - made.value(),
        Snapshot::SCALE,
        "one write number"
    );
    let (row_after, uuid_after, start_after, changed, maker_after, _) = item(&path, &duty);
    assert_eq!(
        (row_after, uuid_after, start_after, maker_after),
        (row, uuid, start, maker),
        "the row, its uuid, its start and its maker stay"
    );
    assert_eq!(
        changed,
        moved_on.value(),
        "changed_seq takes the write's number"
    );
    assert_eq!(
        changes(&path, &duty),
        vec![(
            moved_on.value(),
            "owner".into(),
            Some("bob".into()),
            Some(made.value()),
            None,
            false,
            None,
            None,
        )],
        "one owner row holding the older holder"
    );
    let read = work.node(&duty).await.expect("read back");
    assert_eq!(
        read.assignment.and_then(|now| now.assignee).as_deref(),
        Some("cy")
    );

    // A change that keeps the holder is the in-place rewrite alone: one
    // write number, no change row.
    let held = record(&card, "cy");
    let cases = [
        (
            "a rank",
            AssignmentRecord {
                rank: Some(2),
                ..held.clone()
            },
        ),
        (
            "a state",
            AssignmentRecord {
                state: "doing".into(),
                ..held.clone()
            },
        ),
        (
            "a note",
            AssignmentRecord {
                note: Some("After the review.".into()),
                ..held.clone()
            },
        ),
        (
            "a blocker",
            AssignmentRecord {
                blocked_by: vec![card.clone()],
                ..held.clone()
            },
        ),
    ];
    let mut at = moved_on;
    for (case, next) in cases {
        let before = counts(&path);
        let written = work
            .lean_assign(
                next.clone(),
                "The whole card.".into(),
                ann(),
                Some(at),
                &limits,
            )
            .await
            .expect(case)
            .1;
        assert_eq!(written.value() - at.value(), Snapshot::SCALE, "{case}");
        assert_eq!(
            counts(&path).changes,
            before.changes,
            "{case}: no change row"
        );
        assert_eq!(
            changed_seq(&path, &duty),
            written,
            "{case}: the row is stamped"
        );
        let read = work.node(&duty).await.expect("read back");
        assert_eq!(read.assignment, Some(next), "{case}: the record is written");
        at = written;
    }
    let after = counts(&path);

    // A scope text is held to the body limit, on a first write and on a
    // later one that changes it.
    let long = "x".repeat(20_001);
    let other = record(&card, "cy");
    let refusals = [
        ("an empty first scope", "", None),
        ("a long first scope", long.as_str(), None),
        ("a long new scope", long.as_str(), Some(at)),
    ];
    for (case, scope_text, expected) in refusals {
        let record = if expected.is_none() {
            AssignmentRecord {
                duty: Some("review".into()),
                ..other.clone()
            }
        } else {
            other.clone()
        };
        let refused = work
            .lean_assign(record, scope_text.into(), ann(), expected, &limits)
            .await;
        assert!(
            matches!(
                refused,
                Err(WorkError::EmptyBody { field: "scope" }
                    | WorkError::TooLong { field: "scope", .. })
            ),
            "{case}: {refused:?}"
        );
        assert_eq!(counts(&path), after, "{case}: nothing written");
    }

    let stale = work
        .lean_assign(
            record(&card, "dee"),
            "The whole card.".into(),
            ann(),
            Some(made),
            &limits,
        )
        .await;
    assert!(
        matches!(stale, Err(WorkError::LeanDrift { .. })),
        "{stale:?}"
    );
    assert_eq!(counts(&path), after, "the stale write wrote nothing");
}

#[tokio::test]
async fn lean_refuses_missing_keys_before_changing_the_card_or_answering() {
    let dir = tempfile::tempdir().unwrap();
    let (path, work) = lean(&dir).await;
    let card = work
        .create_card(new_card("a", "A", "First"), &columns())
        .await
        .unwrap()
        .id;
    let made = changed_seq(&path, &card);
    let body = "[missing](./ref/key)";
    let error = work
        .lean_change_card(
            &card,
            made,
            CardChange {
                body: Some(body.into()),
                ..Default::default()
            },
            edited(),
            &columns(),
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Missing from links: key."),
        "{error}"
    );
    let question = seed_question(&work, &card, "q1").await;
    let error = work
        .lean_answer(&question, ann(), body.into(), vec![])
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Missing from links: key."),
        "{error}"
    );
    work.lean_answer(&question, ann(), "Fixed".into(), vec![])
        .await
        .expect("still open");
}
