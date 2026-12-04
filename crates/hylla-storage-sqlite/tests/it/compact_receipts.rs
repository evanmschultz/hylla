//! The receipt table a Compact board file keeps: where it exists, the first
//! time of each stage winning, the change number each write takes and how it
//! joins the high-water mark, the three reads, and what every other store
//! answers. Real files, raw reads of what SQLite stored.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use futures::TryStreamExt;
use hylla_model::{ArtifactRef, NodeId, NodeIdBuilder, Scope, Snapshot};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{
    CasDriftCause, CasExpectation, CasIntent, Storage, StorageError, WorkReceiptRow,
    WorkReceiptStage, WorkReceiptStamp, WorkReceiptStamped,
};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::create_compact_at;
use hylla_test_support::fixtures::{make_changeset, make_node};

async fn open(path: &Path, role: StoreRole) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, role)
        .await
        .expect("open store");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("declare contention");
    store
}

/// A Compact board file opened the ordinary way, both schema calls run.
async fn compact(path: &Path) -> SqliteStorage {
    create_compact_at(path).expect("compact file");
    let store = open(path, StoreRole::Work).await;
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store
}

/// A second handle on a file another handle opened, format read from the
/// stamp without DDL.
async fn second_handle(path: &Path) -> SqliteStorage {
    let store = open(path, StoreRole::Work).await;
    store.load_board_format().await.expect("load format");
    store
}

/// Every schema object as SQLite stored it, in one stable order.
fn master(path: &Path) -> Vec<(String, String, Option<String>)> {
    let conn = rusqlite::Connection::open(path).expect("raw");
    let mut stmt = conn
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn names(path: &Path) -> BTreeSet<String> {
    master(path).into_iter().map(|(_, name, _)| name).collect()
}

fn set_stamp(path: &Path, version: i64) {
    rusqlite::Connection::open(path)
        .expect("raw")
        .execute_batch(&format!("PRAGMA user_version = {version}"))
        .expect("stamp");
}

fn raw(path: &Path, sql: &str) -> Result<usize, rusqlite::Error> {
    rusqlite::Connection::open(path)?.execute(sql, [])
}

fn scalar(path: &Path, sql: &str) -> i64 {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row(sql, [], |row| row.get(0))
        .expect("scalar")
}

/// The objects this table brings, by name.
const RECEIPT_OBJECTS: [&str; 8] = [
    "work_receipts",
    "idx_work_receipts_recipient",
    "idx_work_receipts_seq",
    "idx_work_receipts_recipient_seq",
    "work_receipts_first_wins",
    "work_receipts_removed_raise_floor",
    "work_change_floor",
    "work_change_floor_never_falls",
];

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn item(name: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(name).build()
}

fn stamp(name: &str, recipient: &str, stage: WorkReceiptStage, at: &str) -> WorkReceiptStamp {
    WorkReceiptStamp {
        item: item(name),
        recipient: recipient.to_owned(),
        stage,
        at: at.to_owned(),
    }
}

fn committed(n: i64) -> Snapshot {
    Snapshot::committed(n).expect("committed")
}

async fn stamp_all(store: &dyn Storage, stamps: &[WorkReceiptStamp]) -> WorkReceiptStamped {
    store
        .stamp_work_receipts(&scope(), stamps)
        .await
        .expect("stamp")
}

async fn of_items(store: &dyn Storage, items: &[NodeId]) -> Vec<WorkReceiptRow> {
    store
        .work_receipts_of_items(&scope(), items)
        .try_collect()
        .await
        .expect("read by item")
}

async fn of_recipients(store: &dyn Storage, recipients: &[&str]) -> Vec<WorkReceiptRow> {
    let recipients: Vec<String> = recipients.iter().map(|r| (*r).to_owned()).collect();
    store
        .work_receipts_of_recipients(&scope(), &recipients)
        .try_collect()
        .await
        .expect("read by recipient")
}

async fn changed_since(store: &dyn Storage, since: Snapshot) -> Vec<WorkReceiptRow> {
    store
        .work_receipts_changed_since(&scope(), since)
        .try_collect()
        .await
        .expect("read changed since")
}

/// Lands one node at `at` through the forward write, as a board write does.
async fn land_node(
    store: &SqliteStorage,
    name: &str,
    at: Snapshot,
) -> Result<hylla_model::ApplyReport, SqliteError> {
    let mut node = make_node(&artifact(), name, at.value());
    node.core.content = Some("a card body".into());
    let expect = CasExpectation {
        node_id: node.core.id.clone(),
        expected_snapshot_start: at,
        intent: CasIntent::InitializeContent {
            expected: InitializeContentExpected::Missing,
            requires_open: BTreeSet::new(),
        },
    };
    store
        .apply_cas_forward(make_changeset(scope(), vec![node]), expect)
        .await
}

fn is_stale(result: &Result<hylla_model::ApplyReport, SqliteError>) -> bool {
    matches!(
        result,
        Err(SqliteError::CasDrift {
            cause: CasDriftCause::StaleSnapshot,
            ..
        })
    )
}

/// Lands one node one band above the high-water mark, rebuilding above a
/// rival's commit as `land_forward` does. Returns where it landed.
async fn land_next(store: &SqliteStorage, name: &str) -> Snapshot {
    // A mark that leaves a number out refuses every try as stale, so the tries
    // are counted: the test fails, it never spins.
    const TRIES: usize = 200;
    let mut last = None;
    for _ in 0..TRIES {
        let high = store.high_water(&scope()).await.expect("high water");
        let at = committed(high.value() / Snapshot::SCALE + 1);
        let landed = land_node(store, name, at).await;
        if is_stale(&landed) {
            last = Some((high, at));
            continue;
        }
        landed.expect("node lands");
        return at;
    }
    panic!("{name}: {TRIES} tries all refused as stale; last (high water, refused band): {last:?}");
}

/// Calls all four receipt methods and returns each outcome's error.
async fn four_errors(store: &dyn Storage) -> Vec<StorageError> {
    let stamped = store
        .stamp_work_receipts(
            &scope(),
            &[stamp("a", "reader", WorkReceiptStage::Delivered, "t1")],
        )
        .await;
    let items: Result<Vec<_>, _> = store
        .work_receipts_of_items(&scope(), &[item("a")])
        .try_collect()
        .await;
    let recipients: Result<Vec<_>, _> = store
        .work_receipts_of_recipients(&scope(), &["reader".to_owned()])
        .try_collect()
        .await;
    let since: Result<Vec<_>, _> = store
        .work_receipts_changed_since(&scope(), Snapshot::new(0))
        .try_collect()
        .await;
    vec![
        stamped.expect_err("stamp refused"),
        items.expect_err("read by item refused"),
        recipients.expect_err("read by recipient refused"),
        since.expect_err("changed since refused"),
    ]
}

#[tokio::test]
async fn compact_board_gets_work_receipts_and_floor_and_legacy_and_corpus_never_do() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;
    let present = names(&path);
    for object in RECEIPT_OBJECTS {
        assert!(present.contains(object), "{object} missing: {present:?}");
    }
    let table: String = master(&path)
        .into_iter()
        .find(|(kind, name, _)| kind == "table" && name == "work_receipts")
        .and_then(|(_, _, sql)| sql)
        .expect("table sql");
    assert!(table.contains("WITHOUT ROWID"), "{table}");
    assert!(
        table.contains(&format!("seq % {} = 0", Snapshot::SCALE)),
        "{table}"
    );
    drop(store);

    // A second Compact open leaves every object as it was.
    let before = master(&path);
    let again = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&again).await.expect("reopen");
    Storage::ensure_work_receipt_schema(&again)
        .await
        .expect("work schema");
    assert_eq!(master(&path), before);
    drop(again);

    // A Legacy board file at each stamp, and a corpus file, hold none.
    for found in 0..=hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION {
        let legacy = dir.path().join(format!("legacy-{found}.db"));
        let first = open(&legacy, StoreRole::Work).await;
        Storage::ensure_schema(&first).await.expect("first open");
        drop(first);
        set_stamp(&legacy, found);
        let store = open(&legacy, StoreRole::Work).await;
        Storage::ensure_schema(&store).await.expect("legacy open");
        Storage::ensure_work_receipt_schema(&store)
            .await
            .expect("legacy work schema");
        let held = names(&legacy);
        for object in RECEIPT_OBJECTS {
            assert!(!held.contains(object), "stamp {found} holds {object}");
        }
    }
    let corpus = dir.path().join("hylla.db");
    let store = SqliteStorage::open_local(&corpus).await.expect("corpus");
    Storage::ensure_schema(&store).await.expect("corpus schema");
    let held = names(&corpus);
    for object in RECEIPT_OBJECTS {
        assert!(!held.contains(object), "the corpus holds {object}");
    }
}

#[tokio::test]
async fn legacy_board_schema_and_bytes_unchanged_by_the_receipt_methods() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    let shape = master(&path);
    let bytes = std::fs::read(&path).expect("bytes");
    let high = store.high_water(&scope()).await.expect("high water");

    for error in four_errors(&store).await {
        assert!(
            matches!(error, StorageError::CompactOnly { .. }),
            "{error:?}"
        );
    }
    assert_eq!(store.high_water(&scope()).await.expect("again"), high);
    drop(store);
    assert_eq!(master(&path), shape);
    assert_eq!(
        std::fs::read(&path).expect("bytes"),
        bytes,
        "file unchanged"
    );
}

#[tokio::test]
async fn corpus_and_in_memory_stores_refuse_compact_receipts_typed() {
    let dir = tempfile::tempdir().expect("dir");
    let corpus = SqliteStorage::open_local(&dir.path().join("hylla.db"))
        .await
        .expect("corpus");
    Storage::ensure_schema(&corpus).await.expect("schema");
    // Corpus role on purpose until its role is ruled: card e1baca34-58f9-4f38-adb7-635f66a2a117.
    let memory = SqliteStorage::open_in_memory().await.expect("memory");
    Storage::ensure_schema(&memory).await.expect("schema");
    Storage::ensure_work_receipt_schema(&memory)
        .await
        .expect("work schema");
    for store in [&corpus, &memory] {
        for error in four_errors(store).await {
            assert!(
                matches!(error, StorageError::CompactOnly { .. }),
                "{error:?}"
            );
        }
    }

    // A Compact file whose format no open has read yet.
    let path = dir.path().join("work.db");
    create_compact_at(&path).expect("compact file");
    let unread = open(&path, StoreRole::Work).await;
    assert_eq!(unread.board_format(), None);
    for error in four_errors(&unread).await {
        assert!(
            matches!(error, StorageError::BoardFormatUnreported),
            "{error:?}"
        );
    }

    // The board is one artifact scope; the corpus scope has no receipts.
    let board = compact(&dir.path().join("board.db")).await;
    let refused = board
        .stamp_work_receipts(
            &Scope::Corpus,
            &[stamp("a", "reader", WorkReceiptStage::Delivered, "t1")],
        )
        .await;
    assert!(
        matches!(refused, Err(SqliteError::WorkReceiptsNeedArtifactScope)),
        "{refused:?}"
    );
    let refused: Result<Vec<_>, _> = board
        .work_receipts_changed_since(&Scope::Corpus, Snapshot::new(0))
        .try_collect()
        .await;
    assert!(
        matches!(refused, Err(SqliteError::WorkReceiptsNeedArtifactScope)),
        "{refused:?}"
    );

    // A stamp with no recipient or no time is refused before any write.
    for (bad, field) in [
        (
            stamp("a", "", WorkReceiptStage::Delivered, "t1"),
            "recipient",
        ),
        (stamp("a", "reader", WorkReceiptStage::Delivered, ""), "at"),
    ] {
        let refused = Storage::stamp_work_receipts(
            &board,
            &scope(),
            &[stamp("b", "reader", WorkReceiptStage::Delivered, "t1"), bad],
        )
        .await;
        assert!(
            matches!(
                refused,
                Err(StorageError::WorkReceiptStampInvalid { index: 1, field: f }) if f == field
            ),
            "{refused:?}"
        );
    }
    assert_eq!(of_items(&board, &[item("a"), item("b")]).await, Vec::new());
}

#[tokio::test]
async fn first_time_of_each_stage_wins() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;

    let first = stamp_all(
        &store,
        &[stamp("a", "reader", WorkReceiptStage::Delivered, "t1")],
    )
    .await;
    assert_eq!(first.written, vec![true]);
    let seq = first.seq.expect("a write takes a number");
    let high = store.high_water(&scope()).await.expect("high water");
    assert_eq!(high, seq);

    let again = stamp_all(
        &store,
        &[stamp("a", "reader", WorkReceiptStage::Delivered, "t2")],
    )
    .await;
    assert_eq!(
        again,
        WorkReceiptStamped {
            seq: None,
            written: vec![false]
        }
    );
    assert_eq!(
        store.high_water(&scope()).await.expect("unmoved"),
        high,
        "a stage already written uses no number"
    );

    let received = stamp_all(
        &store,
        &[stamp("a", "reader", WorkReceiptStage::Received, "t3")],
    )
    .await;
    assert_eq!(received.written, vec![true]);
    let later = received.seq.expect("a new stage takes a number");
    assert!(later > seq);

    let rows = of_items(&store, &[item("a")]).await;
    assert_eq!(
        rows,
        vec![WorkReceiptRow {
            item: item("a"),
            recipient: "reader".into(),
            delivered_at: Some("t1".into()),
            received_at: Some("t3".into()),
            pushed_at: None,
            seq: later,
        }]
    );

    // The rule holds for any write path, not only the adapter's upsert.
    let refused =
        raw(&path, "UPDATE work_receipts SET delivered_at = 'x'").expect_err("the trigger refuses");
    assert!(
        refused
            .to_string()
            .contains("a receipt stage keeps its first time"),
        "{refused}"
    );
    let refused = raw(
        &path,
        &format!("UPDATE work_receipts SET seq = seq - {}", Snapshot::SCALE),
    )
    .expect_err("a number never falls");
    assert!(
        refused
            .to_string()
            .contains("a receipt stage keeps its first time"),
        "{refused}"
    );
    assert_eq!(of_items(&store, &[item("a")]).await, rows);
}

#[tokio::test]
async fn a_batch_shares_one_seq_and_duplicates_in_a_batch_write_once() {
    let dir = tempfile::tempdir().expect("dir");
    let store = compact(&dir.path().join("work.db")).await;
    let stamped = stamp_all(
        &store,
        &[
            stamp("a", "reader", WorkReceiptStage::Delivered, "t1"),
            stamp("b", "reader", WorkReceiptStage::Delivered, "t1"),
            stamp("a", "reader", WorkReceiptStage::Delivered, "t2"),
        ],
    )
    .await;
    assert_eq!(stamped.written, vec![true, true, false]);
    let seq = stamped.seq.expect("one number");
    let rows = of_recipients(&store, &["reader"]).await;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.seq == seq), "{rows:?}");
    assert_eq!(rows[0].delivered_at.as_deref(), Some("t1"));

    // Two stages of one row in one batch share the batch's number.
    let both = stamp_all(
        &store,
        &[
            stamp("c", "reader", WorkReceiptStage::Delivered, "t4"),
            stamp("c", "reader", WorkReceiptStage::Received, "t5"),
        ],
    )
    .await;
    assert_eq!(both.written, vec![true, true]);
    let row = &of_items(&store, &[item("c")]).await[0];
    assert_eq!(
        (row.delivered_at.as_deref(), row.received_at.as_deref()),
        (Some("t4"), Some("t5"))
    );
    assert_eq!(Some(row.seq), both.seq);
    assert_eq!(stamp_all(&store, &[]).await.seq, None);
}

#[tokio::test]
async fn receipt_seq_is_a_committed_band_above_the_high_water_and_moves_it() {
    let dir = tempfile::tempdir().expect("dir");
    let store = compact(&dir.path().join("work.db")).await;
    let landed = land_next(&store, "n1").await;
    land_next(&store, "n2").await;
    let high = store.high_water(&scope()).await.expect("high water");
    assert!(high > landed);

    let seq = stamp_all(
        &store,
        &[stamp("n1", "reader", WorkReceiptStage::Delivered, "t1")],
    )
    .await
    .seq
    .expect("written");
    assert_eq!(seq, committed(high.value() / Snapshot::SCALE + 1));
    assert!(seq.is_committed());
    assert_eq!(store.high_water(&scope()).await.expect("moved"), seq);

    // A node write at or below the receipt's number is refused stale.
    for at in [high, seq] {
        let refused = land_node(&store, &format!("stale-{}", at.value()), at).await;
        assert!(is_stale(&refused), "{at:?}: {refused:?}");
    }
    let above = committed(seq.value() / Snapshot::SCALE + 1);
    land_node(&store, "above", above)
        .await
        .expect("one band higher lands");
    assert_eq!(store.high_water(&scope()).await.expect("node"), above);
    let next = stamp_all(
        &store,
        &[stamp("above", "reader", WorkReceiptStage::Delivered, "t2")],
    )
    .await
    .seq
    .expect("written");
    assert_eq!(next, committed(above.value() / Snapshot::SCALE + 1));
}

#[tokio::test]
async fn seq_strictly_rises_across_writes_and_never_falls_below_the_floor() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;
    raw(
        &path,
        &format!(
            "INSERT INTO work_change_floor (id, floor) VALUES (1, {})",
            committed(50).value()
        ),
    )
    .expect("seed the floor");
    assert_eq!(
        store.high_water(&scope()).await.expect("floor"),
        committed(50)
    );
    let first = stamp_all(
        &store,
        &[stamp("a", "reader", WorkReceiptStage::Delivered, "t1")],
    )
    .await
    .seq
    .expect("written");
    assert_eq!(first, committed(51));
    let second = stamp_all(
        &store,
        &[stamp("b", "reader", WorkReceiptStage::Delivered, "t1")],
    )
    .await
    .seq
    .expect("written");
    assert_eq!(second, committed(52));

    // Removing the row that holds the highest number keeps that number used.
    raw(
        &path,
        &format!("DELETE FROM work_receipts WHERE seq = {}", second.value()),
    )
    .expect("delete");
    assert_eq!(
        store.high_water(&scope()).await.expect("after delete"),
        second
    );
    let third = stamp_all(
        &store,
        &[stamp("b", "reader", WorkReceiptStage::Delivered, "t2")],
    )
    .await
    .seq
    .expect("written");
    assert_eq!(third, committed(53), "no number is handed out twice");

    let refused = raw(
        &path,
        &format!(
            "UPDATE work_change_floor SET floor = {}",
            committed(1).value()
        ),
    )
    .expect_err("the floor never falls");
    assert!(
        refused.to_string().contains("the change floor never falls"),
        "{refused}"
    );
    assert_eq!(
        scalar(&path, "SELECT floor FROM work_change_floor"),
        second.value()
    );
}

#[tokio::test]
async fn reads_by_item_by_recipient_and_changed_since() {
    let dir = tempfile::tempdir().expect("dir");
    let store = compact(&dir.path().join("work.db")).await;
    let s1 = stamp_all(
        &store,
        &[
            stamp("a", "ann", WorkReceiptStage::Delivered, "t1"),
            stamp("a", "bob", WorkReceiptStage::Delivered, "t1"),
            stamp("b", "ann", WorkReceiptStage::Delivered, "t1"),
        ],
    )
    .await
    .seq
    .expect("s1");
    let s2 = stamp_all(&store, &[stamp("c", "bob", WorkReceiptStage::Pushed, "t2")])
        .await
        .seq
        .expect("s2");
    let s3 = stamp_all(
        &store,
        &[stamp("a", "ann", WorkReceiptStage::Received, "t3")],
    )
    .await
    .seq
    .expect("s3");

    let keys = |rows: &[WorkReceiptRow]| -> Vec<(String, String, Snapshot)> {
        rows.iter()
            .map(|row| (row.item.as_str().to_owned(), row.recipient.clone(), row.seq))
            .collect()
    };
    let id = |name: &str| item(name).as_str().to_owned();
    assert_eq!(
        keys(&of_items(&store, &[item("a"), item("missing")]).await),
        vec![(id("a"), "ann".into(), s3), (id("a"), "bob".into(), s1)]
    );
    assert_eq!(
        keys(&of_recipients(&store, &["bob"]).await),
        vec![(id("a"), "bob".into(), s1), (id("c"), "bob".into(), s2)]
    );
    assert_eq!(
        keys(&changed_since(&store, Snapshot::new(0)).await),
        vec![
            (id("a"), "bob".into(), s1),
            (id("b"), "ann".into(), s1),
            (id("c"), "bob".into(), s2),
            (id("a"), "ann".into(), s3),
        ],
        "ordered by number"
    );
    assert_eq!(
        keys(&changed_since(&store, s1).await),
        vec![(id("c"), "bob".into(), s2), (id("a"), "ann".into(), s3)]
    );
    assert_eq!(changed_since(&store, s3).await, Vec::new());
    assert_eq!(of_items(&store, &[]).await, Vec::new());
    assert_eq!(of_recipients(&store, &[]).await, Vec::new());

    // Lists and results longer than one statement's window return every row.
    let many: Vec<WorkReceiptStamp> = (0..700)
        .map(|n| {
            stamp(
                &format!("m{n:04}"),
                "many",
                WorkReceiptStage::Delivered,
                "t9",
            )
        })
        .collect();
    stamp_all(&store, &many).await;
    let mut asked: Vec<NodeId> = (0..700).map(|n| item(&format!("m{n:04}"))).collect();
    asked.push(item("absent"));
    asked.reverse();
    let rows = of_items(&store, &asked).await;
    assert_eq!(rows.len(), 700);
    let distinct: BTreeSet<_> = rows.iter().map(|row| row.item.clone()).collect();
    assert_eq!(distinct.len(), 700);
    assert_eq!(of_recipients(&store, &["many", "nobody"]).await.len(), 700);
    assert_eq!(changed_since(&store, s3).await.len(), 700);
    assert_eq!(changed_since(&store, Snapshot::new(0)).await.len(), 704);
}

#[tokio::test]
async fn concurrent_writers_never_share_or_lower_a_number() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let first = Arc::new(compact(&path).await);
    let second = Arc::new(second_handle(&path).await);

    let mut tasks = Vec::new();
    for (writer, store) in [(0, Arc::clone(&first)), (1, Arc::clone(&second))] {
        tasks.push(tokio::spawn(async move {
            let mut numbers = Vec::new();
            for round in 0..12 {
                let name = format!("w{writer}-{round}");
                if round % 2 == 0 {
                    let stamped = store
                        .stamp_work_receipts(
                            &scope(),
                            &[stamp(&name, "reader", WorkReceiptStage::Delivered, "t")],
                        )
                        .await
                        .expect("stamp");
                    numbers.push(stamped.seq.expect("a new row is written"));
                } else {
                    numbers.push(land_next(&store, &name).await);
                }
            }
            numbers
        }));
    }
    let mut all = Vec::new();
    for task in tasks {
        let numbers = task.await.expect("writer");
        assert!(
            numbers.windows(2).all(|pair| pair[0] < pair[1]),
            "one writer's numbers rise in commit order: {numbers:?}"
        );
        all.extend(numbers);
    }
    let distinct: BTreeSet<_> = all.iter().copied().collect();
    assert_eq!(distinct.len(), all.len(), "no number shared: {all:?}");
    assert!(all.iter().all(|n| n.is_committed()));
    let max = *distinct.last().expect("numbers");
    assert_eq!(first.high_water(&scope()).await.expect("high"), max);
    assert_eq!(second.high_water(&scope()).await.expect("high"), max);

    // The same stage raced from both handles is written exactly once.
    let race = |store: Arc<SqliteStorage>, at: &'static str| {
        tokio::spawn(async move {
            store
                .stamp_work_receipts(
                    &scope(),
                    &[stamp("raced", "reader", WorkReceiptStage::Received, at)],
                )
                .await
                .expect("race")
        })
    };
    let (a, b) = (
        race(Arc::clone(&first), "ta"),
        race(Arc::clone(&second), "tb"),
    );
    let (a, b) = (a.await.expect("a"), b.await.expect("b"));
    assert_eq!(
        [a.written[0], b.written[0]].iter().filter(|w| **w).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(a.seq.is_some(), a.written[0]);
    assert_eq!(b.seq.is_some(), b.written[0]);
    let rows = of_items(first.as_ref(), &[item("raced")]).await;
    assert_eq!(rows.len(), 1);
    let won = if a.written[0] { "ta" } else { "tb" };
    assert_eq!(rows[0].received_at.as_deref(), Some(won));
}

#[tokio::test]
async fn a_poll_gate_sees_a_receipt_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let writer = compact(&path).await;
    let poller = second_handle(&path).await;
    let token = poller.data_version().await.expect("token");
    assert!(token.is_some(), "a split file store has a change token");
    let high = poller.high_water(&scope()).await.expect("high water");

    let seq = stamp_all(
        &writer,
        &[stamp("a", "reader", WorkReceiptStage::Delivered, "t1")],
    )
    .await
    .seq
    .expect("written");
    assert_ne!(poller.data_version().await.expect("token"), token);
    let moved = poller.high_water(&scope()).await.expect("moved");
    assert!(moved > high);
    assert_eq!(moved, seq);
}

/// Forwards only what the trait requires: every receipt method is left to
/// its default.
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

#[tokio::test]
async fn a_wrapper_that_does_not_forward_refuses_compact_receipts() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;
    let high = store.high_water(&scope()).await.expect("high water");
    let wrapper = Unforwarded(store.clone());
    let shape = master(&path);
    let methods: Vec<&str> = four_errors(&wrapper)
        .await
        .into_iter()
        .map(|error| match error {
            StorageError::CompactReceiptsUnsupported { method } => method,
            other => panic!("not the wrapper refusal: {other:?}"),
        })
        .collect();
    assert_eq!(
        methods,
        vec![
            "stamp_work_receipts",
            "work_receipts_of_items",
            "work_receipts_of_recipients",
            "work_receipts_changed_since",
        ]
    );
    assert_eq!(master(&path), shape);
    assert_eq!(scalar(&path, "SELECT count(*) FROM work_receipts"), 0);
    assert_eq!(store.high_water(&scope()).await.expect("unmoved"), high);
    // The control: the store itself answers.
    assert_eq!(
        stamp_all(
            &store,
            &[stamp("a", "reader", WorkReceiptStage::Delivered, "t1")]
        )
        .await
        .written,
        vec![true]
    );
}

#[tokio::test]
async fn compact_receipt_tables_carry_a_uuid_per_row() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;
    stamp_all(
        &store,
        &[
            stamp("a", "ann", WorkReceiptStage::Delivered, "t1"),
            stamp("b", "ann", WorkReceiptStage::Delivered, "t1"),
        ],
    )
    .await;
    stamp_all(
        &store,
        &[stamp("a", "ann", WorkReceiptStage::Received, "t2")],
    )
    .await;
    // The floor gains its row when a receipt row is removed.
    raw(&path, "DELETE FROM work_receipts WHERE item LIKE '%/b'").expect("delete");
    drop(store);

    let conn = rusqlite::Connection::open(&path).expect("raw");
    // The keyword index (`board_text` and its shadow tables) is left out: it
    // is derived from `nodes` rows, which carry the uuid, and holds no row of
    // record of its own.
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table'
               AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
               AND name NOT LIKE 'board\\_text%' ESCAPE '\\' ORDER BY name",
        )
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("tables")
        .collect::<Result<_, _>>()
        .expect("table");
    let mut rows_of = std::collections::BTreeMap::new();
    for table in &tables {
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .expect("columns")
            .query_map([], |row| row.get(0))
            .expect("columns")
            .collect::<Result<_, _>>()
            .expect("column");
        assert!(columns.iter().any(|c| c == "uuid"), "{table}: {columns:?}");
        let (all, distinct, shaped): (i64, i64, i64) = conn
            .query_row(
                &format!(
                    "SELECT count(*), count(DISTINCT uuid),
                            count(*) FILTER (WHERE length(uuid) = 36
                                AND substr(uuid, 15, 1) = '4'
                                AND uuid NOT GLOB '*[^0-9a-f-]*')
                     FROM {table}"
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("uuid counts");
        assert_eq!((distinct, shaped), (all, all), "{table}");
        rows_of.insert(table.clone(), all);
    }
    assert_eq!(rows_of.get("work_receipts"), Some(&1));
    assert_eq!(rows_of.get("work_change_floor"), Some(&1));
    // Rewriting a row's stage keeps its uuid: one row, one identity.
    let unique: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index'
               AND tbl_name IN ('work_receipts', 'work_change_floor') AND sql LIKE '%UNIQUE%'",
            [],
            |row| row.get(0),
        )
        .expect("indexes");
    assert_eq!(unique, 0, "no UNIQUE index on uuid");
}

/// The Legacy high-water read stays two statements; a Compact one adds the
/// receipt number and the floor.
#[tokio::test]
async fn the_legacy_high_water_read_is_unchanged_and_compact_adds_two_seeks() {
    let dir = tempfile::tempdir().expect("dir");
    let legacy = open(&dir.path().join("legacy.db"), StoreRole::Work).await;
    Storage::ensure_schema(&legacy).await.expect("schema");
    Storage::ensure_work_receipt_schema(&legacy)
        .await
        .expect("work schema");
    let before = legacy.reader_high_water_query_count();
    legacy.high_water(&scope()).await.expect("high water");
    assert_eq!(legacy.reader_high_water_query_count() - before, 2);

    let board = compact(&dir.path().join("work.db")).await;
    let before = board.reader_high_water_query_count();
    board.high_water(&scope()).await.expect("high water");
    assert_eq!(board.reader_high_water_query_count() - before, 4);
}

/// Bytes one receipt costs: 50 items for one recipient, Delivered and then
/// Received, measured as `board_size_budget` measures (`dbstat` after a full
/// checkpoint). Held as a ratchet: a change that makes a receipt dearer fails.
#[tokio::test]
async fn measure_the_bytes_a_receipt_write_costs() {
    const ITEMS: i64 = 50;
    /// Payload bytes per receipt row in the table and both indexes, as
    /// measured: a new row, then one more stage time on it.
    const DELIVERED_PAYLOAD_PER_ROW: i64 = 198;
    const RECEIVED_PAYLOAD_PER_ROW: i64 = 27;
    /// Used pages, as bytes, for the 50 rows at each stage: two pages for the
    /// new rows, and the second stage fits in the pages they already use. The
    /// second is held at one page, the granularity of the measure.
    const DELIVERED_USED_BYTES: i64 = 2 * 4096;
    const RECEIVED_USED_BYTES: i64 = 4096;

    fn stats(path: &Path) -> (i64, i64) {
        let conn = rusqlite::Connection::open(path).expect("raw");
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .expect("checkpoint");
        assert_eq!(busy, 0, "a full checkpoint");
        let pragma = |name: &str| -> i64 {
            conn.query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
                .expect("pragma")
        };
        let used = (pragma("page_count") - pragma("freelist_count")) * pragma("page_size");
        let payload: i64 = conn
            .query_row(
                "SELECT COALESCE(sum(payload), 0) FROM dbstat WHERE name IN
                   ('work_receipts', 'idx_work_receipts_recipient', 'idx_work_receipts_seq')",
                [],
                |row| row.get(0),
            )
            .expect("dbstat");
        (used, payload)
    }

    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;
    // The first write also makes the scope's epoch row; pay for it first.
    stamp_all(
        &store,
        &[stamp("warm", "warm", WorkReceiptStage::Delivered, "t0")],
    )
    .await;
    let at = "2026-11-12T10:00:00.000000Z";
    let base = stats(&path);
    let delivered: Vec<_> = (0..ITEMS)
        .map(|n| {
            stamp(
                &format!("card/c{n:04}"),
                "orchestrator",
                WorkReceiptStage::Delivered,
                at,
            )
        })
        .collect();
    stamp_all(&store, &delivered).await;
    let after_delivered = stats(&path);
    let received: Vec<_> = (0..ITEMS)
        .map(|n| {
            stamp(
                &format!("card/c{n:04}"),
                "orchestrator",
                WorkReceiptStage::Received,
                at,
            )
        })
        .collect();
    stamp_all(&store, &received).await;
    let after_received = stats(&path);

    let delivered_used = after_delivered.0 - base.0;
    let delivered_payload = (after_delivered.1 - base.1) / ITEMS;
    let received_used = after_received.0 - after_delivered.0;
    let received_payload = (after_received.1 - after_delivered.1) / ITEMS;
    eprintln!(
        "RECEIPT_WRITE_COST items={ITEMS} delivered: used_bytes={delivered_used} \
         ({} per receipt) payload_per_row={delivered_payload}; received: \
         used_bytes={received_used} ({} per receipt) payload_per_row={received_payload}",
        delivered_used / ITEMS,
        received_used / ITEMS
    );
    assert!(
        delivered_payload <= DELIVERED_PAYLOAD_PER_ROW,
        "{delivered_payload}"
    );
    assert!(
        received_payload <= RECEIVED_PAYLOAD_PER_ROW,
        "{received_payload}"
    );
    assert!(delivered_used <= DELIVERED_USED_BYTES, "{delivered_used}");
    assert!(received_used <= RECEIVED_USED_BYTES, "{received_used}");
}

/// Closes `row` in one Retire write one band above the high-water mark,
/// anchored at its window and at `hash`.
async fn retire(
    store: &SqliteStorage,
    row: &hylla_model::Node,
    hash: hylla_model::HashHex,
) -> Result<hylla_model::ApplyReport, SqliteError> {
    let high = store.high_water(&scope()).await.expect("high water");
    let at = committed(high.value() / Snapshot::SCALE + 1);
    let closed = hylla_model::Node {
        version: row.version.close(at).expect("close"),
        ..row.clone()
    };
    let expect = CasExpectation {
        node_id: row.core.id.clone(),
        expected_snapshot_start: row.version.snapshot_start,
        intent: CasIntent::Retire {
            anchors: std::collections::BTreeMap::from([(
                row.core.id.clone(),
                hylla_storage::RetireAnchor {
                    expected_snapshot_start: row.version.snapshot_start,
                    expected_content_hash: hash,
                },
            )]),
            absent: BTreeSet::new(),
            creates: BTreeSet::new(),
        },
    };
    store
        .apply_cas_forward(make_changeset(scope(), vec![closed]), expect)
        .await
}

/// A Retire write removes the table rows of the item it closes in the same
/// write, and only those: an item that stays open keeps its rows, the mark
/// does not fall, and a Retire that fails, by drift or by any statement of
/// its write, removes nothing. Fails while a Retire leaves the closed item's
/// rows in the table: the failing write lands, and the rows stay.
#[tokio::test]
async fn a_retire_removes_the_rows_of_the_items_it_closes_in_its_own_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact(&path).await;
    land_next(&store, "gone").await;
    land_next(&store, "kept").await;
    let stamped = stamp_all(
        &store,
        &[
            stamp("gone", "reader", WorkReceiptStage::Delivered, "t1"),
            stamp("gone", "planner", WorkReceiptStage::Received, "t1"),
            stamp("kept", "reader", WorkReceiptStage::Delivered, "t1"),
        ],
    )
    .await;
    let removed_seq = stamped.seq.expect("written");
    let both = [item("gone"), item("kept")];
    assert_eq!(
        of_items(&store, &both).await.len(),
        3,
        "control: three rows"
    );
    let gone = store
        .get_node(&scope(), &item("gone"))
        .await
        .expect("gone row");
    let kept = store
        .get_node(&scope(), &item("kept"))
        .await
        .expect("kept row");

    // Drift: the anchor names another row's content, and nothing changes.
    let before = store.high_water(&scope()).await.expect("mark");
    let drifted = retire(&store, &gone, kept.core.content_fingerprint()).await;
    assert!(
        matches!(drifted, Err(SqliteError::CasDrift { .. })),
        "{drifted:?}"
    );
    assert_eq!(
        of_items(&store, &both).await.len(),
        3,
        "drift removes nothing"
    );

    // The removal's own floor write fails: the delete runs inside the Retire's
    // write, and its failure rolls back the whole write.
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch(
            "CREATE TRIGGER refuse_floor_insert BEFORE INSERT ON work_change_floor
                 BEGIN SELECT RAISE(ABORT, 'floor refused'); END;
             CREATE TRIGGER refuse_floor_update BEFORE UPDATE ON work_change_floor
                 BEGIN SELECT RAISE(ABORT, 'floor refused'); END;",
        )
        .expect("inject");
    let refused = retire(&store, &gone, gone.core.content_fingerprint()).await;
    assert!(
        matches!(refused, Err(SqliteError::Backend(_))),
        "the removal runs inside the Retire write: {refused:?}"
    );
    assert_eq!(
        of_items(&store, &both).await.len(),
        3,
        "a rolled-back Retire removes nothing"
    );
    assert!(
        store.get_node(&scope(), &item("gone")).await.is_ok(),
        "a rolled-back Retire closes nothing"
    );
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("DROP TRIGGER refuse_floor_insert; DROP TRIGGER refuse_floor_update;")
        .expect("restore");

    // A later statement of the same write fails once the delete is done: the
    // epoch write refuses only when the closed item's rows are already gone.
    // The write fails, so the delete ran first, and the rows come back.
    let gone_id = item("gone");
    let only_after_the_delete =
        format!("WHEN NOT EXISTS (SELECT 1 FROM work_receipts WHERE item = '{gone_id}')");
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch(&format!(
            "CREATE TRIGGER refuse_epoch_insert BEFORE INSERT ON artifact_mutation_epochs
                 {only_after_the_delete} BEGIN SELECT RAISE(ABORT, 'epoch refused'); END;
             CREATE TRIGGER refuse_epoch_update BEFORE UPDATE ON artifact_mutation_epochs
                 {only_after_the_delete} BEGIN SELECT RAISE(ABORT, 'epoch refused'); END;"
        ))
        .expect("inject");
    let refused = retire(&store, &gone, gone.core.content_fingerprint()).await;
    assert!(
        matches!(refused, Err(SqliteError::Backend(_))),
        "the epoch write after the delete fails the Retire: {refused:?}"
    );
    assert_eq!(
        of_items(&store, &both).await.len(),
        3,
        "a delete already done rolls back with the write"
    );
    assert!(
        store.get_node(&scope(), &item("gone")).await.is_ok(),
        "a rolled-back Retire closes nothing"
    );
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("DROP TRIGGER refuse_epoch_insert; DROP TRIGGER refuse_epoch_update;")
        .expect("restore");
    assert_eq!(
        store.high_water(&scope()).await.expect("mark"),
        before,
        "control: no failed write moved the mark"
    );

    retire(&store, &gone, gone.core.content_fingerprint())
        .await
        .expect("retire");
    let left = of_items(&store, &both).await;
    assert!(
        left.iter().all(|row| row.item == item("kept")) && left.len() == 1,
        "only the open item's row stays: {left:?}"
    );
    let after = store.high_water(&scope()).await.expect("mark after");
    assert!(
        after > before,
        "the mark does not fall: {before:?} -> {after:?}"
    );
    assert!(
        scalar(&path, "SELECT floor FROM work_change_floor") >= removed_seq.value(),
        "the floor holds the removed rows' number"
    );
    assert!(
        changed_since(&store, Snapshot::new(0))
            .await
            .iter()
            .all(|row| row.item == item("kept")),
        "no read hands out a removed row"
    );
}
