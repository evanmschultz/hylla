//! What a head holds of a Compact file's receipt table: two reads of one row
//! fold into one, a receipt node on the file is never read as a receipt, and
//! a row whose item the head does not hold is never handed out, a head moved
//! past a delete drops the rows of the items it drops, and a head moved past a
//! move, an edit or an archive keeps them.

use std::collections::BTreeMap;

use hylla_model::{ChangeSet, NodeId, Snapshot, SnapshotWindow};
use hylla_storage::{CasExpectation, CasIntent, WorkReceiptRow};
use hylla_test_support::board_format::BoardFormat;

use super::{OTHER, READER, stores, who};
use crate::{
    ReceiptRecord, ReceiptStage, WorkEdgeKind, WorkGraph, WorkHead, WorkNode, WorkNodeKind,
    receipt_key,
};

fn row(item: &NodeId, times: [Option<&str>; 3], seq: i64) -> WorkReceiptRow {
    let [delivered, received, pushed] = times.map(|at| at.map(str::to_owned));
    WorkReceiptRow {
        item: item.clone(),
        recipient: READER.to_owned(),
        delivered_at: delivered,
        received_at: received,
        pushed_at: pushed,
        seq: Snapshot::new(seq),
    }
}

/// `head`'s held receipts on `item` as (stage, time) pairs, earliest first.
fn held(head: &WorkHead, item: &NodeId) -> Vec<(ReceiptStage, String)> {
    head.table_receipts_of(item)
        .expect("a Compact head")
        .into_iter()
        .map(|receipt| (receipt.stage, receipt.at))
        .collect()
}

/// Two reads of one row, in one call or against a held row, keep each stage's
/// first time, fill a stage the earlier read lacked, and keep the larger
/// change number.
#[tokio::test]
async fn reads_of_one_row_fold_to_first_times_and_the_larger_change() {
    let s = stores(BoardFormat::Compact).await;
    let (_, said) = s.card_with_comment().await;
    let mut head = s.work.head().await.expect("head");
    assert!(
        head.at() >= Snapshot::new(30),
        "control: the pin is above the rows"
    );
    let t1 = "2026-01-01T00:00:01Z";
    let t2 = "2026-01-01T00:00:02Z";
    let t3 = "2026-01-01T00:00:03Z";
    let t4 = "2026-01-01T00:00:04Z";
    let t5 = "2026-01-01T00:00:05Z";

    let staged = head
        .receipts
        .stage(
            &s.work,
            vec![
                row(&said.id, [Some(t1), None, None], 20),
                row(&said.id, [Some(t2), Some(t3), None], 10),
            ],
        )
        .expect("stage");
    head.receipts.commit(staged);
    assert_eq!(
        held(&head, &said.id),
        vec![
            (ReceiptStage::Delivered, t1.to_owned()),
            (ReceiptStage::Received, t3.to_owned()),
        ],
        "one call: the first delivery time stays and the receipt is filled"
    );
    assert_eq!(
        head.table_touched(&said.id),
        Some(Snapshot::new(20)),
        "one call: the larger change number"
    );

    let staged = head
        .receipts
        .stage(&s.work, vec![row(&said.id, [Some(t4), None, Some(t5)], 30)])
        .expect("stage");
    head.receipts.commit(staged);
    assert_eq!(
        held(&head, &said.id),
        vec![
            (ReceiptStage::Delivered, t1.to_owned()),
            (ReceiptStage::Received, t3.to_owned()),
            (ReceiptStage::Pushed, t5.to_owned()),
        ],
        "against the held row: held times stay and the push is filled"
    );
    assert_eq!(
        head.table_touched(&said.id),
        Some(Snapshot::new(30)),
        "against the held row: the larger change number"
    );
}

/// Writes a Delivered receipt node for `name` on `item` and its `receipt_of`
/// edge, as a Legacy file keeps a receipt. Returns the node's id and the
/// write's mark.
async fn seed_receipt_node(work: &WorkGraph, item: &NodeId, name: &str) -> (NodeId, Snapshot) {
    let stage = ReceiptStage::Delivered;
    let key = receipt_key(item.as_str(), name, stage);
    let id = work
        .id_for(WorkNodeKind::Receipt, &key)
        .expect("receipt id");
    let mut node = WorkNode::fresh(
        id.clone(),
        WorkNodeKind::Receipt,
        who(name),
        stage.as_str().to_owned(),
    );
    node.receipt = Some(ReceiptRecord {
        to: name.to_owned(),
        stage,
        at: "2026-01-01T00:00:00Z".to_owned(),
    });
    work.identify(&mut node).await.expect("identify");
    let (at, landed) = work
        .land_forward(|at| {
            let window = SnapshotWindow::open(at);
            Ok((
                ChangeSet {
                    scope: work.scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![work.row(&node, &key, window)?],
                    edges: vec![work.edge(&id, WorkEdgeKind::ReceiptOf, item, window)],
                },
                CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: at,
                    intent: CasIntent::CreateGroup {
                        anchors: BTreeMap::new(),
                        moves: BTreeMap::new(),
                    },
                },
            ))
        })
        .await
        .expect("land");
    landed.expect("the receipt node landed");
    (id, at)
}

/// A receipt node and its edge on a Compact file are not receipts: a support
/// head reads neither, every head lists only the table's receipts, and the
/// item's mark ignores the node.
#[tokio::test]
async fn a_receipt_node_on_a_compact_file_is_never_read_as_a_receipt() {
    let s = stores(BoardFormat::Compact).await;
    let (card, said) = s.card_with_comment().await;
    let stamped = s
        .work
        .record_receipt(&said.id, &who(READER), ReceiptStage::Delivered)
        .await
        .expect("delivered");
    let (node, node_at) = seed_receipt_node(&s.work, &said.id, OTHER).await;
    let at = s.work.high_water().await.expect("mark");
    let want = vec![(ReceiptStage::Delivered, stamped.at.clone())];

    let full = s.work.head().await.expect("full head");
    assert!(full.ids_contains(&node), "control: the node is on the file");
    let (to_other, _, _) = s
        .work
        .recipient_head_cached_at(&[OTHER.to_owned()], at, None)
        .await
        .expect("recipient head");
    let thread = s
        .work
        .card_thread_head_at(&card.id, at)
        .await
        .expect("thread head");
    for (name, head) in [
        ("full", &full),
        ("recipient", &to_other),
        ("thread", &thread),
    ] {
        let listed: Vec<(ReceiptStage, String)> = head
            .receipts_of(&said.id)
            .expect("receipts")
            .into_iter()
            .map(|receipt| (receipt.stage, receipt.at))
            .collect();
        assert_eq!(listed, want, "{name}: only the table's receipt");
        let own = head.own_touched(&said.id).expect("own mark");
        assert!(own < node_at, "{name}: the mark {own:?} counts the node");
        assert_eq!(
            Some(own),
            head.table_touched(&said.id),
            "{name}: the mark is the table row's"
        );
    }
    for (name, head) in [("recipient", &to_other), ("thread", &thread)] {
        assert!(
            !head.rows.contains_key(&node),
            "{name}: a support head reads no receipt node"
        );
        assert!(
            head.sources_into(&said.id, WorkEdgeKind::ReceiptOf)
                .is_empty(),
            "{name}: a support head reads no receipt_of edge"
        );
    }
}

/// A head that holds a table row on an item it does not hold hands out only
/// the receipts on items it holds. A delete removes its items' rows, so the
/// row is staged into the head by hand.
#[tokio::test]
async fn a_held_row_on_an_item_the_head_does_not_hold_is_never_handed_out() {
    let s = stores(BoardFormat::Compact).await;
    let (card, said) = s.card_with_comment().await;
    s.work.delete_card(&card).await.expect("delete");

    let mut head = s.work.head().await.expect("head");
    assert!(!head.ids_contains(&said.id), "control: the comment is gone");
    let staged = head
        .receipts
        .stage(
            &s.work,
            vec![row(
                &said.id,
                [Some("2026-01-01T00:00:01Z"), None, None],
                10,
            )],
        )
        .expect("stage");
    head.receipts.commit(staged);
    assert!(
        head.table_receipts()
            .is_some_and(|every| every.iter().any(|receipt| receipt.item == said.id)),
        "control: the head holds a row on the deleted comment"
    );
    let mut visited = Vec::new();
    head.each_receipt(|id, _| {
        visited.push(id.clone());
        Ok(())
    })
    .expect("each receipt");
    assert!(
        visited.is_empty(),
        "receipts on an item not held: {visited:?}"
    );
}

/// A head read before a card delete and moved past it holds no row of the
/// card or its comment, as a head read after the delete holds none. Fails
/// while a head moved forward keeps the rows of the items it drops.
#[tokio::test]
async fn a_head_moved_past_a_delete_holds_no_row_of_the_deleted_items() {
    let s = stores(BoardFormat::Compact).await;
    let (card, said) = s.card_with_comment().await;
    for item in [&card.id, &said.id] {
        s.work
            .record_receipt(item, &who(READER), ReceiptStage::Delivered)
            .await
            .expect("delivered");
    }
    let mut early = s.work.head().await.expect("head before the delete");
    for item in [&card.id, &said.id] {
        assert_eq!(held(&early, item).len(), 1, "control: the row is held");
    }

    s.work.delete_card(&card).await.expect("delete");
    let at = s.work.high_water().await.expect("mark");
    early.refresh(&s.work, at).await.expect("refresh");

    assert_eq!(early.at(), at, "control: the head moved past the delete");
    for item in [&card.id, &said.id] {
        assert!(!early.ids_contains(item), "control: {item} is gone");
        assert!(
            held(&early, item).is_empty(),
            "{item}: the moved head still holds its row"
        );
        assert_eq!(early.table_touched(item), None, "{item}: no row to count");
    }
    assert_eq!(
        early.table_receipts().map(|every| every.len()),
        Some(0),
        "the moved head holds no row at all"
    );
    let fresh = s.work.head().await.expect("head after the delete");
    assert_eq!(
        fresh.table_receipts().map(|every| every.len()),
        Some(0),
        "a head read after the delete holds no row"
    );
}

/// A move, an edit and an archive each close the card's version and open the
/// next in one write. A head moved past each still lists every receipt of the
/// card and its comment, and the reader owes neither, on either format.
/// Fails while a head moved forward forgets the rows of an item it opens
/// again in the same move.
#[tokio::test]
async fn a_head_moved_past_a_move_an_edit_and_an_archive_keeps_every_receipt() {
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let s = stores(format).await;
        let (card, said) = s.card_with_comment().await;
        for item in [&card.id, &said.id] {
            for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
                s.work
                    .record_receipt(item, &who(READER), stage)
                    .await
                    .expect("receipt");
            }
        }
        let mut early = s.work.head().await.expect("head before the writes");
        let want: Vec<_> = [&card.id, &said.id]
            .map(|item| early.receipts_of(item).expect("receipts"))
            .into();
        for (item, list) in [&card.id, &said.id].iter().zip(&want) {
            assert_eq!(list.len(), 2, "{format}: control: {item} has two receipts");
            assert!(
                !s.owes(READER, item).await,
                "{format}: control: the reader received {item}"
            );
        }

        let author = who(crate::DEVELOPER);
        let mut current = card.clone();
        for step in ["move", "edit", "archive"] {
            current = match step {
                "move" => s
                    .work
                    .move_card(&current, author.clone(), "done", &s.columns)
                    .await
                    .expect("move"),
                "edit" => s
                    .work
                    .revise(&current, author.clone(), "new words")
                    .await
                    .expect("edit"),
                _ => s
                    .work
                    .archive_card(&current, author.clone())
                    .await
                    .expect("archive"),
            };
            let at = s.work.high_water().await.expect("mark");
            early.refresh(&s.work, at).await.expect("refresh");
            assert_eq!(early.at(), at, "{format} {step}: control: the head moved");
            assert!(
                early.ids_contains(&card.id),
                "{format} {step}: control: the card is held"
            );
            for (item, list) in [&card.id, &said.id].iter().zip(&want) {
                assert_eq!(
                    &early.receipts_of(item).expect("receipts"),
                    list,
                    "{format} {step}: the moved head lost receipts of {item}"
                );
                assert!(
                    !s.owes(READER, item).await,
                    "{format} {step}: the reader owes {item} again"
                );
            }
        }
    }
}
