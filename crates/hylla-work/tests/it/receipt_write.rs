//! Recording a receipt on either board-file format. A Legacy file writes a
//! receipt node; a Compact one stamps its receipt table and writes no node.
//! Both answer alike: the same id, the first time, and the same `written`
//! flags, and every receipt read sees what was recorded.

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, NodeId, Scope};
use hylla_storage::{StorageError, WorkReceiptRow, WorkReceiptStage, WorkReceiptStamp};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkError,
    WorkGraph, WorkNode, WorkNodeKind,
};

const READER: &str = "orchestrator";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"))
}

async fn open_as(dir: &tempfile::TempDir, format: BoardFormat) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph");
    assert_eq!(work.format(), format);
    work
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: who("developer"),
            title: format!("card {key}"),
            column: "todo".to_owned(),
            body: "body".to_owned(),
            to: vec![READER.to_owned()],
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn comment(work: &WorkGraph, on: &WorkNode, key: &str) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: who("developer"),
            body: "a remark".to_owned(),
            to: vec![READER.to_owned()],
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("comment")
}

/// The id a receipt for `(item, recipient, stage)` has: the receipt kind and
/// the escaped key the board makes for the triple. Built here by the same
/// rule, so an id made any other way fails on both formats.
fn derived_id(work: &WorkGraph, item: &NodeId, recipient: &str, stage: ReceiptStage) -> NodeId {
    let part = |s: &str| {
        s.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    let key = format!(
        "{}.{}.{}",
        part(item.as_str()),
        part(recipient),
        part(stage.as_str())
    );
    work.id_for(WorkNodeKind::Receipt, &key)
        .expect("receipt id")
}

/// The receipt table rows of `items` on a Compact file.
async fn table_rows(work: &WorkGraph, items: &[NodeId]) -> Vec<WorkReceiptRow> {
    work.storage()
        .work_receipts_of_items(&scope(), items)
        .try_collect()
        .await
        .expect("table rows")
}

fn is_rfc3339_utc(at: &str) -> bool {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
        .is_ok_and(|t| t.offset().is_utc())
}

/// A second record of the same stage writes nothing and answers with the
/// first id and time. On Legacy that is a receipt node; on Compact the
/// table row holds the time and no node is written.
#[tokio::test]
async fn a_stage_is_recorded_once_with_one_id_and_its_first_time() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let on = card(&work, "c").await;
        let said = comment(&work, &on, "c1").await;

        let first = work
            .record_receipt(&said.id, &who(READER), ReceiptStage::Delivered)
            .await
            .expect("first");
        let again = work
            .record_receipt(&said.id, &who(READER), ReceiptStage::Delivered)
            .await
            .expect("again");
        assert!(first.written, "{format}: the first call records it");
        assert!(!again.written, "{format}: the second writes nothing");
        assert_eq!(again.id, first.id, "{format}: one id");
        assert_eq!(again.at, first.at, "{format}: the first time stays");
        assert!(is_rfc3339_utc(&first.at), "{format}: {}", first.at);
        assert_eq!(
            first.id,
            derived_id(&work, &said.id, READER, ReceiptStage::Delivered),
            "{format}: the id is the derived one"
        );
        assert_eq!(
            (&first.item, first.recipient.as_str(), first.stage),
            (&said.id, READER, ReceiptStage::Delivered),
            "{format}"
        );

        let stored = work.storage().get_node(&scope(), &first.id).await;
        match format {
            BoardFormat::Legacy => {
                let node = work.node(&first.id).await.expect("the receipt node");
                let record = node.receipt.expect("a receipt record");
                assert_eq!(record.at, first.at, "{format}: the node holds the time");
                assert_eq!(record.to, READER, "{format}");
                assert!(stored.is_ok(), "{format}: {stored:?}");
            }
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => {
                assert!(
                    matches!(stored, Err(StorageError::NodeNotFound { .. })),
                    "{format}: no receipt node: {stored:?}"
                );
                let rows = table_rows(&work, std::slice::from_ref(&said.id)).await;
                let [row] = rows.as_slice() else {
                    panic!("{format}: one row: {rows:?}");
                };
                assert_eq!(row.recipient, READER, "{format}");
                assert_eq!(
                    row.delivered_at.as_deref(),
                    Some(first.at.as_str()),
                    "{format}: the row holds the stage time"
                );
                assert_eq!(row.received_at, None, "{format}");
                assert_eq!(row.pushed_at, None, "{format}");
            }
        }
    }
}

/// A batch answers once per item asked for, in the order each was first
/// asked, and says which it recorded.
#[tokio::test]
async fn a_batch_answers_each_unique_item_in_first_order() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let on = card(&work, "c").await;
        let a = comment(&work, &on, "a").await;
        let b = comment(&work, &on, "b").await;
        let c = comment(&work, &on, "c").await;
        let earlier = work
            .record_receipt(&c.id, &who(READER), ReceiptStage::Received)
            .await
            .expect("earlier");

        let batch = work
            .record_receipts(
                &[c.id.clone(), a.id.clone(), b.id.clone(), a.id.clone()],
                &who(READER),
                ReceiptStage::Received,
            )
            .await
            .expect("batch");
        let got: Vec<(NodeId, bool)> = batch
            .iter()
            .map(|receipt| (receipt.item.clone(), receipt.written))
            .collect();
        assert_eq!(
            got,
            vec![
                (c.id.clone(), false),
                (a.id.clone(), true),
                (b.id.clone(), true),
            ],
            "{format}"
        );
        assert_eq!(batch[0].id, earlier.id, "{format}");
        assert_eq!(
            batch[0].at, earlier.at,
            "{format}: the kept one's first time"
        );
        for receipt in &batch {
            assert_eq!(
                receipt.id,
                derived_id(&work, &receipt.item, READER, ReceiptStage::Received),
                "{format}"
            );
        }

        // `-` sorts before `.`, so this name's receipt id sorts before the
        // reader's although its name sorts after.
        let second = format!("{READER}-2");
        work.record_receipt(&c.id, &who(&second), ReceiptStage::Received)
            .await
            .expect("second recipient");
        let listed: Vec<NodeId> = work
            .receipts_of(std::slice::from_ref(&c.id))
            .await
            .expect("receipts")[&c.id]
            .iter()
            .map(|receipt| receipt.id.clone())
            .collect();
        assert_eq!(
            listed,
            vec![
                derived_id(&work, &c.id, &second, ReceiptStage::Received),
                earlier.id.clone(),
            ],
            "{format}: the graph read lists an item's receipts in id order"
        );
    }
}

/// A stage several recipients hold on one item answers a repeated record
/// with the recorder's own first time. The reader's row sits between the
/// others by name and by change, so no single other row stands in for it.
#[tokio::test]
async fn a_repeated_stage_answers_its_own_recipients_first_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, BoardFormat::Compact).await;
    let on = card(&work, "c").await;
    let said = comment(&work, &on, "c1").await;
    let other = |recipient: &str, at: &str| WorkReceiptStamp {
        item: said.id.clone(),
        recipient: recipient.to_owned(),
        stage: WorkReceiptStage::Delivered,
        at: at.to_owned(),
    };
    let before = work
        .storage()
        .stamp_work_receipts(&scope(), &[other("alpha", "2001-01-01T00:00:00Z")])
        .await
        .expect("alpha's stamp");
    assert_eq!(
        before.written,
        vec![true],
        "control: alpha's stage is stamped"
    );
    let first = work
        .record_receipt(&said.id, &who(READER), ReceiptStage::Delivered)
        .await
        .expect("first");
    let after = work
        .storage()
        .stamp_work_receipts(&scope(), &[other("zulu", "2002-02-02T00:00:00Z")])
        .await
        .expect("zulu's stamp");
    assert_eq!(
        after.written,
        vec![true],
        "control: zulu's stage is stamped"
    );
    let rows = table_rows(&work, std::slice::from_ref(&said.id)).await;
    assert_eq!(rows.len(), 3, "control: three recipients' rows: {rows:?}");

    let again = work
        .record_receipt(&said.id, &who(READER), ReceiptStage::Delivered)
        .await
        .expect("again");
    assert!(!again.written, "the second writes nothing");
    assert_eq!(
        again.at, first.at,
        "the reader's own first time, not another's"
    );
}

/// A target that is not an item, and a recipient name a reader could not
/// tell from another, are refused alike on both formats, and nothing lands.
#[tokio::test]
async fn a_refused_receipt_writes_nothing_on_either_format() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let on = card(&work, "c").await;
        let said = comment(&work, &on, "c1").await;
        let outcome = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Outcome,
                    key: "o".to_owned(),
                    author: who("builder"),
                    body: "done".to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, on.id.clone())],
            )
            .await
            .expect("outcome");
        let before = work.high_water().await.expect("mark");

        let not_item = work
            .record_receipts(
                &[said.id.clone(), outcome.id.clone()],
                &who(READER),
                ReceiptStage::Delivered,
            )
            .await;
        assert!(
            matches!(
                not_item,
                Err(WorkError::IllegalEdge {
                    edge: WorkEdgeKind::ReceiptOf,
                    ..
                })
            ),
            "{format}: {not_item:?}"
        );
        let padded = work
            .record_receipt(&said.id, &who("orchestrator "), ReceiptStage::Delivered)
            .await;
        assert!(
            matches!(padded, Err(WorkError::BadRecipient { .. })),
            "{format}: {padded:?}"
        );

        assert_eq!(
            work.high_water().await.expect("mark"),
            before,
            "{format}: nothing landed"
        );
        let listed = work
            .receipts_of(std::slice::from_ref(&said.id))
            .await
            .expect("receipts");
        assert!(listed[&said.id].is_empty(), "{format}: {listed:?}");
        if format == BoardFormat::Compact {
            let rows = table_rows(&work, &[said.id.clone(), outcome.id.clone()]).await;
            assert!(rows.is_empty(), "{format}: {rows:?}");
        }
    }
}

/// What was recorded is what every receipt read sees: the graph read and a
/// fresh head list it, and the reader no longer has the item to receive.
#[tokio::test]
async fn a_recorded_receipt_is_what_the_reads_see() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let on = card(&work, "c").await;
        let said = comment(&work, &on, "c1").await;
        let at = work.high_water().await.expect("mark");
        let owed = work
            .recipient_ids_at(&[READER.to_owned()], at)
            .await
            .expect("addressed");
        assert!(owed.contains(&said.id), "{format}: control: {owed:?}");

        let written = work
            .record_receipt(&said.id, &who(READER), ReceiptStage::Received)
            .await
            .expect("received");

        let listed = work
            .receipts_of(std::slice::from_ref(&said.id))
            .await
            .expect("receipts");
        let seen: Vec<(NodeId, String, ReceiptStage, String)> = listed[&said.id]
            .iter()
            .map(|r| (r.id.clone(), r.to.clone(), r.stage, r.at.clone()))
            .collect();
        let want = vec![(
            written.id.clone(),
            READER.to_owned(),
            ReceiptStage::Received,
            written.at.clone(),
        )];
        assert_eq!(seen, want, "{format}: the graph read");
        let head = work.head().await.expect("head");
        let held: Vec<(NodeId, String, ReceiptStage, String)> = head
            .receipts_of(&said.id)
            .expect("head receipts")
            .into_iter()
            .map(|r| (r.id, r.to, r.stage, r.at))
            .collect();
        assert_eq!(held, want, "{format}: a fresh head");

        let at = work.high_water().await.expect("mark");
        let owed = work
            .recipient_ids_at(&[READER.to_owned()], at)
            .await
            .expect("addressed after");
        assert!(!owed.contains(&said.id), "{format}: received: {owed:?}");
    }
}
