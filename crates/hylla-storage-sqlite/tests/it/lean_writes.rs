//! The write of a Lean board file at the adapter: one write number from the
//! board clock per write, rows edited in place, the place row, the change
//! row, the removal traces, the clock's guards, the refusals, and a wrapper
//! that does not forward the write. Real files, raw reads of what SQLite
//! stored.

use std::path::Path;

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{
    BoardFormat, CasExpectation, LeanBoardWrite, LeanChange, LeanChangeField, LeanOp, LeanPlace,
    LeanTrace, Storage, StorageError, WORK_FORMAT_LEAN, lean_link_trace_id,
};
use hylla_storage_sqlite::{SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::{create_lean_at, prepare_board_file};
use hylla_test_support::fixtures::make_node;

async fn open(path: &Path) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open store");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("declare contention");
    store
}

/// A Lean board file opened the ordinary way.
async fn lean(path: &Path) -> SqliteStorage {
    create_lean_at(path).expect("lean file");
    let store = open(path).await;
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(store.board_format(), Some(BoardFormat::Lean));
    store
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn committed(band: i64) -> Snapshot {
    Snapshot::committed(band).expect("committed")
}

fn card(key: &str, text: &str) -> Node {
    let mut node = make_node(&artifact(), key, 0);
    node.core.kind = "work.card".into();
    node.core.content = Some(format!("{{\"body\":\"{text}\"}}"));
    node
}

fn id(key: &str) -> NodeId {
    card(key, "").core.id
}

fn link(from: &str, to: &str) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("on".into()),
        scope: scope(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(Snapshot::new(0)),
        span: None,
    }
}

fn link_id(from: &str, to: &str) -> String {
    lean_link_trace_id(&id(from), &id(to), EdgeFamily::DependsOn, Some("on"))
}

/// The removal of the link `from -> to` that opened at `opened`.
fn unlink(from: &str, to: &str, opened: Snapshot) -> LeanOp {
    LeanOp::RemoveEdge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("on".into()),
        expected: opened,
        trace: trace("link"),
    }
}

fn make(key: &str, text: &str) -> LeanOp {
    LeanOp::MakeNode {
        node: card(key, text),
        maker: "ann".into(),
    }
}

fn place(key: &str, column: &str) -> LeanPlace {
    LeanPlace {
        card: id(key),
        column: column.into(),
        saved_rank: None,
        pinned: false,
        archived: false,
        colour: None,
        parent: None,
    }
}

fn trace(kind: &str) -> LeanTrace {
    LeanTrace {
        kind: kind.into(),
        card: None,
        column: None,
    }
}

fn change(key: &str, field: LeanChangeField) -> LeanChange {
    LeanChange {
        item: id(key),
        at: "2026-12-04T10:26:29.057Z".into(),
        author: "ann".into(),
        field,
        old_value: None,
        old_written_seq: None,
        patch: None,
        whole: false,
        text_hash: None,
        to_list: None,
    }
}

fn ops(ops: Vec<LeanOp>) -> LeanBoardWrite {
    LeanBoardWrite {
        ops,
        changes: Vec::new(),
    }
}

async fn write(store: &SqliteStorage, write: LeanBoardWrite) -> Result<Snapshot, StorageError> {
    Storage::lean_board_write(store, &scope(), &write)
        .await
        .map(|written| written.seq)
}

fn raw(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("raw")
}

fn scalar(path: &Path, sql: &str) -> i64 {
    raw(path).query_row(sql, [], |row| row.get(0)).expect(sql)
}

fn clock(path: &Path) -> i64 {
    scalar(path, "SELECT last FROM board_clock WHERE id = 1")
}

/// Every row of every Lean table, as text, in one stable order.
fn rows(path: &Path) -> Vec<String> {
    let conn = raw(path);
    let mut out = Vec::new();
    for table in [
        "nodes",
        "edges",
        "board_place",
        "board_clock",
        "board_change",
        "gone",
    ] {
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .expect("prepare");
        let width = stmt.column_count();
        let found: Vec<String> = stmt
            .query_map([], |row| {
                let values: Vec<String> = (0..width)
                    .map(|i| format!("{:?}", row.get_ref(i).expect("value")))
                    .collect();
                Ok(format!("{table}: {}", values.join(" | ")))
            })
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        out.extend(found);
    }
    out
}

/// One stored item row: (row, uuid, snapshot_start, changed_seq, maker, content).
fn item(path: &Path, key: &str) -> Option<(i64, String, i64, i64, String, String)> {
    use rusqlite::OptionalExtension;
    raw(path)
        .query_row(
            "SELECT row, uuid, snapshot_start, changed_seq, maker, content FROM nodes WHERE node_id = ?1",
            [id(key).as_str()],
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
        .optional()
        .expect("item")
}

fn traces(path: &Path) -> Vec<(String, i64, String)> {
    let conn = raw(path);
    let mut stmt = conn
        .prepare("SELECT id, seq, kind FROM gone ORDER BY id")
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// A new card takes the clock's next committed number as its start and its
/// `changed_seq`, and an edit rewrites the same row in place: the row, the
/// uuid, the start and the maker stay, `changed_seq` takes the edit's
/// number, and the clock rises one band per write.
#[tokio::test]
async fn a_new_item_takes_the_next_number_and_an_edit_keeps_its_row() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    assert_eq!(clock(&path), 0, "the clock is made at 0");

    let first = write(&store, ops(vec![make("a", "one")]))
        .await
        .expect("make");
    assert_eq!(first, committed(1));
    assert_eq!(clock(&path), first.value());
    let (row, uuid, start, changed, maker, _) = item(&path, "a").expect("made");
    assert_eq!(
        (start, changed, maker.as_str()),
        (first.value(), first.value(), "ann")
    );

    let mut edited = card("a", "two");
    edited.version = SnapshotWindow::open(Snapshot::new(77));
    let second = write(
        &store,
        LeanBoardWrite {
            ops: vec![LeanOp::UpdateNode {
                node: edited,
                expected: first,
            }],
            changes: vec![change("a", LeanChangeField::Text)],
        },
    )
    .await
    .expect("edit");
    assert_eq!(second, committed(2));
    assert_eq!(
        item(&path, "a"),
        Some((
            row,
            uuid,
            first.value(),
            second.value(),
            "ann".to_owned(),
            "{\"body\":\"two\"}".to_owned()
        ))
    );
    assert_eq!(
        scalar(&path, "SELECT count(*) FROM nodes"),
        1,
        "no second row"
    );
    assert_eq!(
        scalar(&path, "SELECT seq FROM board_change"),
        second.value(),
        "the change row is numbered with its write"
    );
    assert_eq!(clock(&path), second.value());
}

/// A place write sets the card's place row whole and stamps the card with
/// the write's number, so a reader of what changed sees the move; the next
/// place write with no saved order clears the key.
#[tokio::test]
async fn a_place_write_sets_the_place_row_and_stamps_the_card() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("p", "parent"),
            make("a", "one"),
            LeanOp::PutPlace {
                place: LeanPlace {
                    saved_rank: Some("a0".into()),
                    pinned: true,
                    colour: Some("red".into()),
                    parent: Some(id("p")),
                    ..place("a", "ready")
                },
                expected: None,
            },
        ]),
    )
    .await
    .expect("make and place");
    let stored = || {
        raw(&path)
            .query_row(
                "SELECT column, saved_rank, pinned, archived, colour, parent FROM board_place",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .expect("place")
    };
    assert_eq!(
        stored(),
        (
            "ready".into(),
            Some("a0".into()),
            true,
            false,
            Some("red".into()),
            Some(id("p").as_str().to_owned())
        )
    );
    let moved = write(
        &store,
        LeanBoardWrite {
            ops: vec![LeanOp::PutPlace {
                place: LeanPlace {
                    archived: true,
                    ..place("a", "done")
                },
                expected: Some(made),
            }],
            changes: vec![change("a", LeanChangeField::Column)],
        },
    )
    .await
    .expect("move");
    assert_eq!(
        stored(),
        ("done".into(), None, false, true, None, None),
        "the place row is written whole"
    );
    assert_eq!(item(&path, "a").expect("card").3, moved.value());
    assert_eq!(scalar(&path, "SELECT count(*) FROM board_place"), 1);
}

/// A removed item or link leaves one trace under its id at the removal's
/// number, a removed card's place row goes with it, and making the same
/// item or link again deletes its trace in that write.
#[tokio::test]
async fn a_removal_leaves_one_trace_and_making_it_again_clears_it() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            LeanOp::PutPlace {
                place: place("b", "ready"),
                expected: None,
            },
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
        ]),
    )
    .await
    .expect("make");
    assert_eq!(
        scalar(&path, "SELECT snapshot_start FROM edges"),
        made.value(),
        "a link opens at its write"
    );
    let unlinked = write(&store, ops(vec![unlink("a", "b", made)]))
        .await
        .expect("unlink");
    assert_eq!(
        traces(&path),
        vec![(link_id("a", "b"), unlinked.value(), "link".into())]
    );

    let relinked = write(
        &store,
        ops(vec![LeanOp::MakeEdge {
            edge: link("a", "b"),
        }]),
    )
    .await
    .expect("link again");
    assert_eq!(
        traces(&path),
        Vec::<(String, i64, String)>::new(),
        "the link exists again"
    );
    assert_eq!(
        scalar(&path, "SELECT snapshot_start FROM edges"),
        relinked.value()
    );

    let removed = write(
        &store,
        LeanBoardWrite {
            ops: vec![
                unlink("a", "b", relinked),
                LeanOp::RemoveNode {
                    id: id("b"),
                    expected: made,
                    trace: LeanTrace {
                        kind: "work.card".into(),
                        card: Some(id("b")),
                        column: Some("ready".into()),
                    },
                },
            ],
            changes: vec![LeanChange {
                old_value: Some("two".into()),
                whole: true,
                ..change("b", LeanChangeField::Delete)
            }],
        },
    )
    .await
    .expect("remove");
    let mut want = vec![
        (link_id("a", "b"), removed.value(), "link".to_owned()),
        (
            id("b").as_str().to_owned(),
            removed.value(),
            "work.card".to_owned(),
        ),
    ];
    want.sort();
    assert_eq!(traces(&path), want);
    assert_eq!(item(&path, "b"), None);
    assert_eq!(scalar(&path, "SELECT count(*) FROM board_place"), 0);
    assert_eq!(scalar(&path, "SELECT count(*) FROM edges"), 0);

    write(&store, ops(vec![make("b", "back")]))
        .await
        .expect("make again");
    assert_eq!(
        traces(&path),
        vec![(link_id("a", "b"), removed.value(), "link".to_owned())],
        "only the remade item's trace goes"
    );
}

/// Every operation that finds its row other than the writer read it is
/// refused as drift, and nothing of the write lands: not its rows, not the
/// clock.
#[tokio::test]
async fn a_row_other_than_read_refuses_the_whole_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
        ]),
    )
    .await
    .expect("make");
    let stale = committed(9);
    let cases: Vec<(&str, LeanOp)> = vec![
        ("make an item that exists", make("a", "again")),
        (
            "edit at a stale number",
            LeanOp::UpdateNode {
                node: card("a", "two"),
                expected: stale,
            },
        ),
        (
            "edit an item that does not exist",
            LeanOp::UpdateNode {
                node: card("z", "two"),
                expected: made,
            },
        ),
        (
            "remove at a stale number",
            LeanOp::RemoveNode {
                id: id("a"),
                expected: stale,
                trace: trace("work.card"),
            },
        ),
        (
            "place at a stale number",
            LeanOp::PutPlace {
                place: place("a", "done"),
                expected: Some(stale),
            },
        ),
    ];
    let before = rows(&path);
    for (case, op) in cases {
        // A good first operation: the refusal must roll it back too.
        let outcome = write(&store, ops(vec![make("fresh", "x"), op])).await;
        assert!(
            matches!(outcome, Err(StorageError::LeanWriteDrift { .. })),
            "{case}: {outcome:?}"
        );
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }
    // A link's drift names the numbers it opened at, never a made-up one.
    let link_cases: Vec<(&str, LeanOp, Option<i64>, Option<i64>)> = vec![
        (
            "make a link that exists",
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
            None,
            Some(made.value()),
        ),
        (
            "remove a link at a stale number",
            unlink("a", "b", stale),
            Some(stale.value()),
            Some(made.value()),
        ),
        (
            "remove a link that does not exist",
            unlink("b", "a", made),
            Some(made.value()),
            None,
        ),
    ];
    for (case, op, want_expected, want_found) in link_cases {
        let outcome = write(&store, ops(vec![make("fresh", "x"), op])).await;
        match &outcome {
            Err(StorageError::LeanLinkDrift {
                expected, found, ..
            }) => assert_eq!((*expected, *found), (want_expected, want_found), "{case}"),
            other => panic!("{case}: {other:?}"),
        }
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }
}

/// A write that breaks its own rules is refused before the lock, and writes
/// nothing.
#[tokio::test]
async fn a_write_that_breaks_its_own_rules_is_refused_whole() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
        ]),
    )
    .await
    .expect("make");
    let closed = {
        let mut node = card("c", "x");
        node.version = SnapshotWindow::open(Snapshot::new(0))
            .close(committed(1))
            .expect("close");
        node
    };
    let with_change = |change| LeanBoardWrite {
        ops: vec![],
        changes: vec![change],
    };
    let cases: Vec<(&str, Scope, LeanBoardWrite)> = vec![
        ("an empty write", scope(), ops(vec![])),
        ("the corpus scope", Scope::Corpus, ops(vec![make("c", "x")])),
        (
            "no maker",
            scope(),
            ops(vec![LeanOp::MakeNode {
                node: card("c", "x"),
                maker: String::new(),
            }]),
        ),
        (
            "a closed window",
            scope(),
            ops(vec![LeanOp::MakeNode {
                node: closed,
                maker: "ann".into(),
            }]),
        ),
        (
            "no column",
            scope(),
            ops(vec![LeanOp::PutPlace {
                place: place("a", ""),
                expected: None,
            }]),
        ),
        (
            "a place for no card",
            scope(),
            ops(vec![LeanOp::PutPlace {
                place: place("z", "ready"),
                expected: None,
            }]),
        ),
        (
            "two change rows for one item and field",
            scope(),
            LeanBoardWrite {
                ops: vec![],
                changes: vec![
                    change("a", LeanChangeField::Title),
                    LeanChange {
                        old_value: Some("other".into()),
                        ..change("a", LeanChangeField::Title)
                    },
                ],
            },
        ),
        (
            "a trace with no kind",
            scope(),
            ops(vec![LeanOp::RemoveNode {
                id: id("a"),
                expected: made,
                trace: trace(""),
            }]),
        ),
        (
            "an item a link still names",
            scope(),
            ops(vec![LeanOp::RemoveNode {
                id: id("b"),
                expected: made,
                trace: trace("work.card"),
            }]),
        ),
        (
            "a change with no author",
            scope(),
            with_change(LeanChange {
                author: String::new(),
                ..change("a", LeanChangeField::Title)
            }),
        ),
        (
            "a change time shorter than RFC 3339",
            scope(),
            with_change(LeanChange {
                at: "2026-12-04".into(),
                ..change("a", LeanChangeField::Title)
            }),
        ),
    ];
    let before = rows(&path);
    for (case, scope, lean_write) in cases {
        let outcome = Storage::lean_board_write(&store, &scope, &lean_write).await;
        assert!(
            matches!(outcome, Err(StorageError::LeanWriteInvalid { .. })),
            "{case}: {outcome:?}"
        );
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }
}

/// Each change field lands under its own stored name, with the bytes the
/// writer gave, at its own write's number.
#[tokio::test]
async fn every_change_field_lands_with_its_bytes() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    write(&store, ops(vec![make("a", "one")]))
        .await
        .expect("make");
    for field in LeanChangeField::ALL {
        let seq = write(
            &store,
            LeanBoardWrite {
                ops: vec![],
                changes: vec![LeanChange {
                    old_value: Some("old".into()),
                    old_written_seq: Some(committed(1)),
                    patch: Some(vec![0, 1, 255]),
                    whole: true,
                    text_hash: Some([7; 8]),
                    to_list: Some("[\"bob\"]".into()),
                    ..change("a", field)
                }],
            },
        )
        .await
        .expect("change");
        let stored = raw(&path)
            .query_row(
                "SELECT item, at, author, field, old_value, old_written_seq, patch, whole, text_hash, to_list
                 FROM board_change WHERE seq = ?1",
                [seq.value()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, Vec<u8>>(6)?,
                        row.get::<_, bool>(7)?,
                        row.get::<_, Vec<u8>>(8)?,
                        row.get::<_, String>(9)?,
                    ))
                },
            )
            .expect("change row");
        assert_eq!(
            stored,
            (
                id("a").as_str().to_owned(),
                "2026-12-04T10:26:29.057Z".to_owned(),
                "ann".to_owned(),
                field.as_str().to_owned(),
                "old".to_owned(),
                committed(1).value(),
                vec![0, 1, 255],
                true,
                vec![7; 8],
                "[\"bob\"]".to_owned()
            ),
            "{}",
            field.as_str()
        );
    }
    assert_eq!(
        scalar(&path, "SELECT count(*) FROM board_change"),
        i64::try_from(LeanChangeField::ALL.len()).expect("count")
    );
}

/// The clock's guards hold against a raw writer: it never falls, never takes
/// a second row (`INSERT OR REPLACE` included), is never deleted and holds
/// only committed numbers.
#[tokio::test]
async fn the_board_clock_never_falls_keeps_one_row_and_holds_committed_numbers() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    write(&store, ops(vec![make("a", "one")]))
        .await
        .expect("make");
    write(&store, ops(vec![make("b", "two")]))
        .await
        .expect("make");
    let last = clock(&path);
    assert_eq!(last, committed(2).value());
    let cases = [
        ("a fall", "UPDATE board_clock SET last = 1000000"),
        (
            "a replace",
            "INSERT OR REPLACE INTO board_clock (id, last) VALUES (1, 0)",
        ),
        (
            "an ignored insert",
            "INSERT OR IGNORE INTO board_clock (id, last) VALUES (1, 0)",
        ),
        ("a delete", "DELETE FROM board_clock"),
        ("a working number", "UPDATE board_clock SET last = 3000001"),
    ];
    for (case, sql) in cases {
        let refused = raw(&path).execute(sql, []);
        assert!(refused.is_err(), "{case}: {refused:?}");
        assert_eq!(clock(&path), last, "{case}");
        assert_eq!(
            scalar(&path, "SELECT count(*) FROM board_clock"),
            1,
            "{case}"
        );
    }
    // The control: a rise is a plain update.
    raw(&path)
        .execute("UPDATE board_clock SET last = 5000000", [])
        .expect("a rise");
    assert_eq!(
        write(&store, ops(vec![make("c", "three")]))
            .await
            .expect("make"),
        committed(6),
        "the next write takes the band after the clock"
    );
}

/// The Lean write refuses a file that is not Lean: a Legacy or Compact one,
/// and a Lean one restamped under its open handle, read again under the
/// write lock.
#[tokio::test]
async fn the_lean_write_refuses_every_file_that_is_not_lean() {
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        prepare_board_file(&path, format).expect("board file");
        let store = open(&path).await;
        Storage::ensure_schema(&store).await.expect("schema");
        let outcome = write(&store, ops(vec![make("a", "one")])).await;
        assert!(
            matches!(outcome, Err(StorageError::LeanOnly { .. })),
            "{format}: {outcome:?}"
        );
    }
    let cases = [
        ("restamped legacy", 4, "lean only"),
        ("restamped newer", WORK_FORMAT_LEAN + 1, "too new"),
    ];
    for (case, stamp, want) in cases {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        let store = lean(&path).await;
        raw(&path)
            .execute_batch(&format!("PRAGMA user_version = {stamp}"))
            .expect("restamp");
        let outcome = write(&store, ops(vec![make("a", "one")])).await;
        let got = match &outcome {
            Err(StorageError::LeanOnly { .. }) => "lean only",
            Err(StorageError::SchemaTooNew { .. }) => "too new",
            _ => "other",
        };
        assert_eq!(got, want, "{case}: {outcome:?}");
        assert_eq!(clock(&path), 0, "{case}: nothing landed");
    }
}

/// An in-place edit is seen by another connection that was open before it:
/// the row changes under its key, with no new row to find.
#[tokio::test]
async fn another_connection_sees_an_in_place_edit() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(&store, ops(vec![make("a", "one")]))
        .await
        .expect("make");
    let other = raw(&path);
    let read = |conn: &rusqlite::Connection| -> (String, i64) {
        conn.query_row(
            "SELECT content, changed_seq FROM nodes WHERE node_id = ?1",
            [id("a").as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read")
    };
    assert_eq!(read(&other), ("{\"body\":\"one\"}".into(), made.value()));
    let edited = write(
        &store,
        ops(vec![LeanOp::UpdateNode {
            node: card("a", "two"),
            expected: made,
        }]),
    )
    .await
    .expect("edit");
    assert_eq!(read(&other), ("{\"body\":\"two\"}".into(), edited.value()));
}

/// Forwards only what the trait requires: the Lean write is left to its
/// default.
struct Unforwarded(SqliteStorage);

#[async_trait::async_trait]
impl Storage for Unforwarded {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        Storage::ensure_schema(&self.0).await
    }
    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        Storage::board_format(&self.0)
    }
    async fn upsert_artifact(
        &self,
        r: &ArtifactRef,
        m: &hylla_storage::ArtifactMeta,
    ) -> Result<(), StorageError> {
        Storage::upsert_artifact(&self.0, r, m).await
    }
    async fn get_artifact(
        &self,
        r: &ArtifactRef,
    ) -> Result<hylla_storage::ArtifactMeta, StorageError> {
        Storage::get_artifact(&self.0, r).await
    }
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        Storage::delete_artifact(&self.0, r).await
    }
    async fn list_artifacts(
        &self,
    ) -> Result<Vec<(ArtifactRef, hylla_storage::ArtifactMeta)>, StorageError> {
        Storage::list_artifacts(&self.0).await
    }
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        v: &hylla_storage::SnapshotVersion,
    ) -> Result<(), StorageError> {
        Storage::record_snapshot_version(&self.0, r, v).await
    }
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, StorageError> {
        Storage::snapshot_versions(&self.0, r).await
    }
    async fn apply(
        &self,
        cs: hylla_model::ChangeSet,
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        Storage::apply(&self.0, cs).await
    }
    async fn apply_cas(
        &self,
        cs: hylla_model::ChangeSet,
        expect: CasExpectation,
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        Storage::apply_cas(&self.0, cs, expect).await
    }
    async fn get_node(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<hylla_model::Node, StorageError> {
        Storage::get_node(&self.0, scope, id).await
    }
    fn nodes(
        &self,
        q: hylla_model::NodeQuery,
    ) -> futures::stream::BoxStream<'_, Result<hylla_model::Node, StorageError>> {
        Storage::nodes(&self.0, q)
    }
    async fn nodes_page(
        &self,
        q: hylla_model::NodeQuery,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<hylla_model::Node>, StorageError> {
        Storage::nodes_page(&self.0, q, limit, after).await
    }
    fn edges(
        &self,
        q: hylla_model::EdgeQuery,
    ) -> futures::stream::BoxStream<'_, Result<hylla_model::Edge, StorageError>> {
        Storage::edges(&self.0, q)
    }
    async fn edges_page(
        &self,
        q: hylla_model::EdgeQuery,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<hylla_model::Edge>, StorageError> {
        Storage::edges_page(&self.0, q, limit, after).await
    }
    async fn dep_drift(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_model::DriftFinding>, StorageError> {
        Storage::dep_drift(&self.0, r).await
    }
    async fn search(
        &self,
        q: hylla_model::SearchQuery,
    ) -> Result<hylla_model::Page<hylla_model::SearchHit>, StorageError> {
        Storage::search(&self.0, q).await
    }
    async fn graph_head(
        &self,
        scope: Option<Scope>,
    ) -> Result<hylla_storage::GraphHead, StorageError> {
        Storage::graph_head(&self.0, scope).await
    }
    fn vector(&self) -> Option<&dyn hylla_storage::VectorIndex> {
        Storage::vector(&self.0)
    }
}

/// A wrapper that does not forward the Lean write refuses it by name and
/// writes nothing; the store under it answers.
#[tokio::test]
async fn a_wrapper_that_does_not_forward_the_lean_write_refuses_it() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let wrapper = Unforwarded(store.clone());
    let refused = Storage::lean_board_write(&wrapper, &scope(), &ops(vec![make("a", "one")])).await;
    assert!(
        matches!(
            refused,
            Err(StorageError::LeanWritesUnsupported {
                method: "lean_board_write"
            })
        ),
        "{refused:?}"
    );
    assert_eq!(clock(&path), 0);
    assert_eq!(scalar(&path, "SELECT count(*) FROM nodes"), 0);
    // The control: the store itself writes.
    assert_eq!(
        write(&store, ops(vec![make("a", "one")]))
            .await
            .expect("write"),
        committed(1)
    );
}

/// A comment: an item that is not a card.
fn comment(key: &str) -> Node {
    let mut node = card(key, "said");
    node.core.kind = "work.comment".into();
    node
}

/// A write that would leave a row naming an item with no row, or a place
/// row on an item that is not a card, is refused whole.
#[tokio::test]
async fn a_write_that_leaves_a_dangling_reference_is_refused_whole() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            make("c", "three"),
            LeanOp::MakeNode {
                node: comment("m"),
                maker: "ann".into(),
            },
            LeanOp::PutPlace {
                place: place("c", "ready"),
                expected: None,
            },
            LeanOp::PutPlace {
                place: LeanPlace {
                    parent: Some(id("c")),
                    ..place("b", "ready")
                },
                expected: None,
            },
        ]),
    )
    .await
    .expect("make");
    let cases: Vec<(&str, LeanBoardWrite)> = vec![
        (
            "a link to an item removed earlier in the write",
            ops(vec![
                LeanOp::RemoveNode {
                    id: id("a"),
                    expected: made,
                    trace: trace("work.card"),
                },
                LeanOp::MakeEdge {
                    edge: link("b", "a"),
                },
            ]),
        ),
        (
            "a link to an item that never existed",
            ops(vec![LeanOp::MakeEdge {
                edge: link("a", "z"),
            }]),
        ),
        (
            "a link from an item that never existed",
            ops(vec![LeanOp::MakeEdge {
                edge: link("z", "a"),
            }]),
        ),
        (
            "the removal of a card another card's place names as parent",
            ops(vec![LeanOp::RemoveNode {
                id: id("c"),
                expected: made,
                trace: trace("work.card"),
            }]),
        ),
        (
            "a place under a parent with no row",
            ops(vec![LeanOp::PutPlace {
                place: LeanPlace {
                    parent: Some(id("z")),
                    ..place("a", "ready")
                },
                expected: None,
            }]),
        ),
        (
            "a place for an item that is not a card",
            ops(vec![LeanOp::PutPlace {
                place: place("m", "ready"),
                expected: None,
            }]),
        ),
        (
            "a change row for an item that never existed",
            LeanBoardWrite {
                ops: vec![],
                changes: vec![change("z", LeanChangeField::Title)],
            },
        ),
    ];
    let before = rows(&path);
    for (case, lean_write) in cases {
        let outcome = write(&store, lean_write).await;
        assert!(
            matches!(outcome, Err(StorageError::LeanWriteInvalid { .. })),
            "{case}: {outcome:?}"
        );
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }
}

/// A link removal by a writer whose read is stale is drift: another writer
/// removed the link and made it again since, so the link the writer read is
/// gone and the new one stays.
#[tokio::test]
async fn a_stale_link_removal_is_refused_as_drift() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
        ]),
    )
    .await
    .expect("make");
    write(&store, ops(vec![unlink("a", "b", made)]))
        .await
        .expect("unlink");
    let relinked = write(
        &store,
        ops(vec![LeanOp::MakeEdge {
            edge: link("a", "b"),
        }]),
    )
    .await
    .expect("link again");
    let before = rows(&path);
    // The stale writer read the link the first write made.
    let outcome = write(&store, ops(vec![unlink("a", "b", made)])).await;
    assert!(
        matches!(
            outcome,
            Err(StorageError::LeanLinkDrift { expected: Some(e), found: Some(f), .. })
                if e == made.value() && f == relinked.value()
        ),
        "{outcome:?}"
    );
    assert_eq!(rows(&path), before, "the new link stays");
}

/// One write takes one number and may hold several change rows, one per
/// item and field: a title and a body edited together, and a delete of two
/// items, all under that number.
#[tokio::test]
async fn one_write_holds_several_change_rows_under_its_one_number() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(&store, ops(vec![make("a", "one"), make("b", "two")]))
        .await
        .expect("make");
    let edited = write(
        &store,
        LeanBoardWrite {
            ops: vec![LeanOp::UpdateNode {
                node: card("a", "new"),
                expected: made,
            }],
            changes: vec![
                change("a", LeanChangeField::Title),
                change("a", LeanChangeField::Text),
            ],
        },
    )
    .await
    .expect("edit");
    let removed = write(
        &store,
        LeanBoardWrite {
            ops: vec![
                LeanOp::RemoveNode {
                    id: id("a"),
                    expected: edited,
                    trace: trace("work.card"),
                },
                LeanOp::RemoveNode {
                    id: id("b"),
                    expected: made,
                    trace: trace("work.card"),
                },
            ],
            changes: vec![
                change("a", LeanChangeField::Delete),
                change("b", LeanChangeField::Delete),
            ],
        },
    )
    .await
    .expect("remove");
    assert_eq!(
        removed.value() - edited.value(),
        Snapshot::SCALE,
        "one number per write"
    );
    let conn = raw(&path);
    let mut stmt = conn
        .prepare("SELECT seq, item, field FROM board_change ORDER BY seq, item, field")
        .expect("prepare");
    let stored: Vec<(i64, String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    let a = id("a").as_str().to_owned();
    let b = id("b").as_str().to_owned();
    assert_eq!(
        stored,
        vec![
            (edited.value(), a.clone(), "text".to_owned()),
            (edited.value(), a.clone(), "title".to_owned()),
            (removed.value(), a, "delete".to_owned()),
            (removed.value(), b, "delete".to_owned()),
        ]
    );
    // A write with operations and no change row adds none.
    write(&store, ops(vec![make("c", "three")]))
        .await
        .expect("make");
    assert_eq!(scalar(&path, "SELECT count(*) FROM board_change"), 4);
}

/// The storage builds every trace id: an item's is its node id, a link's
/// one that no node id can equal, even a node id holding the separator. So
/// making an item never clears a link's trace, and the reverse.
#[tokio::test]
async fn an_item_trace_and_a_link_trace_never_share_an_id() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let odd = "x\u{1f}link\u{1f}";
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            make(odd, "odd"),
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
        ]),
    )
    .await
    .expect("make");
    let removed = write(
        &store,
        ops(vec![
            unlink("a", "b", made),
            LeanOp::RemoveNode {
                id: id(odd),
                expected: made,
                trace: trace("work.card"),
            },
        ]),
    )
    .await
    .expect("remove");
    let mut want = vec![
        (link_id("a", "b"), removed.value(), "link".to_owned()),
        (
            id(odd).as_str().to_owned(),
            removed.value(),
            "work.card".to_owned(),
        ),
    ];
    want.sort();
    assert_eq!(traces(&path), want);
    write(&store, ops(vec![make(odd, "back")]))
        .await
        .expect("make again");
    assert_eq!(
        traces(&path),
        vec![(link_id("a", "b"), removed.value(), "link".to_owned())],
        "the link's trace stays"
    );
}

fn of_kind(key: &str, kind: &str) -> Node {
    let mut node = card(key, "x");
    node.core.kind = kind.into();
    node
}

fn under(key: &str, parent: &str) -> LeanOp {
    LeanOp::PutPlace {
        place: LeanPlace {
            parent: Some(id(parent)),
            ..place(key, "ready")
        },
        expected: None,
    }
}

/// A card is never placed under itself, under a card that sits below it at
/// any depth, or under an item that is not a card; a deep chain of cards is
/// taken. Each refusal writes nothing.
#[tokio::test]
async fn a_place_under_itself_a_loop_or_a_non_card_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            make("c", "three"),
            LeanOp::MakeNode {
                node: of_kind("n", "work.comment"),
                maker: "ann".into(),
            },
            LeanOp::PutPlace {
                place: place("a", "ready"),
                expected: None,
            },
            under("b", "a"),
            under("c", "b"),
        ]),
    )
    .await
    .expect("make");
    let cases = [
        ("under itself", under("a", "a")),
        ("a loop of two cards", under("a", "b")),
        ("a loop of three cards", under("a", "c")),
        ("under an item that is not a card", under("a", "n")),
    ];
    let before = rows(&path);
    for (case, op) in cases {
        let outcome = write(&store, ops(vec![op])).await;
        assert!(
            matches!(outcome, Err(StorageError::LeanWriteInvalid { .. })),
            "{case}: {outcome:?}"
        );
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }

    // A chain 50 cards deep is no loop.
    let keys: Vec<String> = (0..50).map(|i| format!("d{i:02}")).collect();
    let mut chain: Vec<LeanOp> = keys.iter().map(|key| make(key, "deep")).collect();
    chain.push(LeanOp::PutPlace {
        place: place(&keys[0], "ready"),
        expected: None,
    });
    for pair in keys.windows(2) {
        chain.push(under(&pair[1], &pair[0]));
    }
    write(&store, ops(chain)).await.expect("a deep chain");
    write(&store, ops(vec![under("a", &keys[49])]))
        .await
        .expect("a card under the deepest card of another chain");
}

/// A file whose stored parents already loop, as no write here makes, ends
/// the parent walk and refuses the place instead of walking for ever.
#[tokio::test]
async fn a_stored_parent_loop_ends_the_walk_with_a_refusal() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    write(
        &store,
        ops(vec![make("x", "one"), make("y", "two"), make("z", "three")]),
    )
    .await
    .expect("make");
    let conn = raw(&path);
    for (card, parent) in [("x", "y"), ("y", "x")] {
        conn.execute(
            "INSERT INTO board_place (card, column, parent) VALUES (?1, 'ready', ?2)",
            [id(card).as_str(), id(parent).as_str()],
        )
        .expect("a looped place row");
    }
    drop(conn);
    let before = rows(&path);
    let outcome = write(&store, ops(vec![under("z", "x")])).await;
    assert!(
        matches!(outcome, Err(StorageError::LeanWriteInvalid { .. })),
        "{outcome:?}"
    );
    assert_eq!(rows(&path), before, "nothing landed");
}

/// An in-place update never changes an item's kind: a placed card stays a
/// card, and nothing else becomes one. The same kind updates as before.
#[tokio::test]
async fn an_update_never_changes_an_items_kind() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            LeanOp::MakeNode {
                node: of_kind("n", "work.comment"),
                maker: "ann".into(),
            },
            LeanOp::PutPlace {
                place: place("a", "ready"),
                expected: None,
            },
        ]),
    )
    .await
    .expect("make");
    let cases = [
        ("a placed card made a comment", of_kind("a", "work.comment")),
        ("a comment made a card", of_kind("n", "work.card")),
    ];
    let before = rows(&path);
    for (case, node) in cases {
        let outcome = write(
            &store,
            ops(vec![LeanOp::UpdateNode {
                node,
                expected: made,
            }]),
        )
        .await;
        assert!(
            matches!(outcome, Err(StorageError::LeanWriteInvalid { .. })),
            "{case}: {outcome:?}"
        );
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }
    write(
        &store,
        ops(vec![LeanOp::UpdateNode {
            node: card("a", "two"),
            expected: made,
        }]),
    )
    .await
    .expect("the same kind updates");
}

/// The indexes the link check and the parent walk read by.
const LEAN_READ_INDEXES: [&str; 2] = ["idx_edges_to", "idx_board_place_parent"];

fn indexes_present(path: &Path) -> usize {
    LEAN_READ_INDEXES
        .iter()
        .filter(|name| {
            raw(path)
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
                    [**name],
                    |row| row.get::<_, bool>(0),
                )
                .expect("index")
        })
        .count()
}

/// A Lean file made before the read indexes existed gets them at its next
/// open, and keeps every row.
#[tokio::test]
async fn a_lean_file_without_the_read_indexes_gets_them_at_its_next_open() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    write(
        &store,
        ops(vec![
            make("a", "one"),
            make("b", "two"),
            LeanOp::PutPlace {
                place: place("a", "ready"),
                expected: None,
            },
            under("b", "a"),
            LeanOp::MakeEdge {
                edge: link("a", "b"),
            },
        ]),
    )
    .await
    .expect("make");
    assert_eq!(
        indexes_present(&path),
        LEAN_READ_INDEXES.len(),
        "a new file has them"
    );
    drop(store);
    for name in LEAN_READ_INDEXES {
        raw(&path)
            .execute_batch(&format!("DROP INDEX {name}"))
            .expect("drop");
    }
    assert_eq!(indexes_present(&path), 0);
    let before = rows(&path);

    let store = open(&path).await;
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(store.board_format(), Some(BoardFormat::Lean));
    assert_eq!(indexes_present(&path), LEAN_READ_INDEXES.len());
    assert_eq!(rows(&path), before, "every row stays");
}

/// A writer's read of one item: its `changed_seq`, its place row whole, and
/// its count of text change rows; `None` for an id with no row.
#[tokio::test]
async fn the_write_state_read_gives_the_number_the_place_and_the_text_count() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("p", "parent"),
            make("a", "one"),
            LeanOp::PutPlace {
                place: LeanPlace {
                    saved_rank: Some("a0".into()),
                    pinned: true,
                    colour: Some("red".into()),
                    parent: Some(id("p")),
                    ..place("a", "ready")
                },
                expected: None,
            },
        ]),
    )
    .await
    .expect("make");
    let edited = write(
        &store,
        LeanBoardWrite {
            ops: vec![LeanOp::UpdateNode {
                node: card("a", "two"),
                expected: made,
            }],
            changes: vec![
                change("a", LeanChangeField::Text),
                change("a", LeanChangeField::Title),
            ],
        },
    )
    .await
    .expect("edit");
    let state = store
        .lean_item_state(&scope(), &id("a"))
        .await
        .expect("state")
        .expect("a row");
    assert_eq!(state.changed_seq, edited);
    assert_eq!(
        state.place,
        Some(LeanPlace {
            saved_rank: Some("a0".into()),
            pinned: true,
            colour: Some("red".into()),
            parent: Some(id("p")),
            ..place("a", "ready")
        })
    );
    assert_eq!(state.text_changes, 1, "the title row is no text row");
    let unplaced = store
        .lean_item_state(&scope(), &id("p"))
        .await
        .expect("state")
        .expect("a row");
    assert_eq!((unplaced.changed_seq, unplaced.place), (made, None));
    assert_eq!(
        store
            .lean_item_state(&scope(), &id("none"))
            .await
            .expect("state"),
        None
    );
}

/// A card of another scope: its artifact is `artifact_id` on `main`.
fn foreign(artifact_id: &str, key: &str) -> Node {
    let other = ArtifactRef::new(artifact_id, "main").expect("artifact");
    let mut node = make_node(&other, key, 0);
    node.core.kind = "work.card".into();
    node.core.content = Some("{\"body\":\"x\"}".into());
    node
}

/// A Lean file holds one scope: once it holds rows of one, a write of any
/// other scope is refused under the lock, whether that scope sorts before or
/// after the stored one, and writes nothing, the clock too. The control: a
/// write of the stored scope still lands.
#[tokio::test]
async fn a_lean_file_holds_one_scope() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            LeanOp::PutPlace {
                place: place("a", "ready"),
                expected: None,
            },
        ]),
    )
    .await
    .expect("the first scope");
    // "a.below" sorts before "hylla.work", and "z.above" after it.
    for other in ["a.below", "z.above"] {
        let theirs = Scope::Artifact(ArtifactRef::new(other, "main").expect("artifact"));
        let node = foreign(other, "x");
        let cases: Vec<(&str, LeanBoardWrite)> = vec![
            (
                "a new item",
                ops(vec![LeanOp::MakeNode {
                    node: node.clone(),
                    maker: "ann".into(),
                }]),
            ),
            (
                "an update",
                ops(vec![LeanOp::UpdateNode {
                    node: node.clone(),
                    expected: made,
                }]),
            ),
            (
                "a place",
                ops(vec![LeanOp::PutPlace {
                    place: LeanPlace {
                        card: node.core.id.clone(),
                        ..place("a", "ready")
                    },
                    expected: None,
                }]),
            ),
            (
                "a removal",
                ops(vec![LeanOp::RemoveNode {
                    id: node.core.id.clone(),
                    expected: made,
                    trace: trace("work.card"),
                }]),
            ),
            (
                "a change row alone",
                LeanBoardWrite {
                    ops: vec![],
                    changes: vec![LeanChange {
                        item: node.core.id.clone(),
                        ..change("a", LeanChangeField::Title)
                    }],
                },
            ),
        ];
        let before = rows(&path);
        for (case, lean_write) in cases {
            let outcome = Storage::lean_board_write(&store, &theirs, &lean_write).await;
            assert!(
                matches!(&outcome, Err(StorageError::LeanWriteInvalid { reason })
                    if reason.contains("one scope") && reason.contains(&format!("artifact {other}@main"))),
                "{other}, {case}: {outcome:?}"
            );
            assert_eq!(rows(&path), before, "{other}, {case}: nothing landed");
            assert_eq!(
                clock(&path),
                made.value(),
                "{other}, {case}: the clock stays"
            );
        }
    }
    let next = write(&store, ops(vec![make("b", "two")]))
        .await
        .expect("the same scope still lands");
    assert_eq!(next.value() - made.value(), Snapshot::SCALE);
}

/// An operation whose own item or link names another scope than its write's
/// is refused before the lock, on an empty file too, and writes nothing.
#[tokio::test]
async fn an_operation_naming_another_scope_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let node = foreign("z.above", "x");
    let mut edge = link("a", "b");
    edge.scope = node.core.scope.clone();
    let cases: Vec<(&str, LeanOp)> = vec![
        (
            "a new item of another scope",
            LeanOp::MakeNode {
                node: node.clone(),
                maker: "ann".into(),
            },
        ),
        (
            "an update of another scope",
            LeanOp::UpdateNode {
                node: node.clone(),
                expected: committed(1),
            },
        ),
        ("a link of another scope", LeanOp::MakeEdge { edge }),
    ];
    for (case, op) in cases {
        let before = rows(&path);
        let outcome = write(&store, ops(vec![make("a", "one"), make("b", "two"), op])).await;
        assert!(
            matches!(&outcome, Err(StorageError::LeanWriteInvalid { reason }) if reason.contains("another scope")),
            "{case}: {outcome:?}"
        );
        assert_eq!(rows(&path), before, "{case}: nothing landed");
    }
}

/// Ending a saved order names no number: a move that landed since the
/// writer read the card keeps its column, only the saved rank goes, and the
/// card is stamped with the write's number. A card that holds no saved
/// rank keeps its row as it is, its number too. A card with no place row is
/// refused and nothing is written.
#[tokio::test]
async fn a_saved_rank_clear_keeps_a_move_that_landed_meanwhile() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("p", "no place"),
            make("a", "one"),
            LeanOp::PutPlace {
                place: LeanPlace {
                    saved_rank: Some("a0".into()),
                    ..place("a", "ready")
                },
                expected: None,
            },
        ]),
    )
    .await
    .expect("make");
    let moved = write(
        &store,
        ops(vec![LeanOp::PutPlace {
            place: LeanPlace {
                saved_rank: Some("a0".into()),
                pinned: true,
                ..place("a", "doing")
            },
            expected: Some(made),
        }]),
    )
    .await
    .expect("a move the clearer did not read");
    let cleared = write(&store, ops(vec![LeanOp::ClearSavedRank { card: id("a") }]))
        .await
        .expect("clear");
    assert_eq!(cleared.value() - moved.value(), Snapshot::SCALE);
    let state = store
        .lean_item_state(&scope(), &id("a"))
        .await
        .expect("state")
        .expect("a row");
    assert_eq!(state.changed_seq, cleared, "the card is stamped");
    assert_eq!(
        state.place,
        Some(LeanPlace {
            pinned: true,
            ..place("a", "doing")
        }),
        "the moved column and pin stay; the saved rank is gone"
    );

    write(&store, ops(vec![LeanOp::ClearSavedRank { card: id("a") }]))
        .await
        .expect("a clear of no saved rank");
    let kept = store
        .lean_item_state(&scope(), &id("a"))
        .await
        .expect("state")
        .expect("a row");
    assert_eq!(kept, state, "no saved rank: nothing is stamped or changed");

    let before = rows(&path);
    let outcome = write(&store, ops(vec![LeanOp::ClearSavedRank { card: id("p") }])).await;
    assert!(
        matches!(outcome, Err(StorageError::LeanWriteInvalid { .. })),
        "{outcome:?}"
    );
    assert_eq!(rows(&path), before, "nothing landed");
}

/// A writer that rewrites an item reads its row and its write state in one
/// statement: the content and the number are of the same write, and the
/// state equals the state read alone; `None` for an id with no row.
#[tokio::test]
async fn the_item_read_gives_the_row_and_its_state_of_one_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = lean(&path).await;
    let made = write(
        &store,
        ops(vec![
            make("a", "one"),
            LeanOp::PutPlace {
                place: place("a", "ready"),
                expected: None,
            },
        ]),
    )
    .await
    .expect("make");
    let edited = write(
        &store,
        LeanBoardWrite {
            ops: vec![LeanOp::UpdateNode {
                node: card("a", "two"),
                expected: made,
            }],
            changes: vec![change("a", LeanChangeField::Text)],
        },
    )
    .await
    .expect("edit");
    let read = store
        .lean_item(&scope(), &id("a"))
        .await
        .expect("read")
        .expect("a row");
    assert_eq!(read.node.core.id, id("a"));
    assert_eq!(
        read.node.core.content.as_deref(),
        Some("{\"body\":\"two\"}")
    );
    assert_eq!(read.node.version.snapshot_start, made, "its start stays");
    assert_eq!(read.state.changed_seq, edited);
    assert_eq!(
        Some(read.state),
        store
            .lean_item_state(&scope(), &id("a"))
            .await
            .expect("state")
    );
    assert_eq!(
        store.lean_item(&scope(), &id("none")).await.expect("read"),
        None
    );
}
