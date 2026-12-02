//! What changed on a board after a cursor, for one reader, on both board-file
//! formats: which rows come, in what order, what each costs, that a commit
//! racing the read is never missed, and what every refusing store answers.
//! Real files; costs are the adapter's own read counters.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    BoardFormat, CasDriftCause, CasExpectation, Storage, StorageError, WorkAddressedRoute,
    WorkChange, WorkChanges, WorkReceiptRoute, WorkReceiptStage, WorkReceiptStamp,
};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::create_compact_at;
use hylla_test_support::fixtures::make_node;

const FORMATS: [BoardFormat; 2] = [BoardFormat::Legacy, BoardFormat::Compact];
const ALL: NonZeroU32 = NonZeroU32::MAX;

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

/// A board file of `format`, opened the way a board opens it.
async fn board(path: &Path, format: BoardFormat) -> SqliteStorage {
    if format == BoardFormat::Compact {
        create_compact_at(path).expect("compact file");
    }
    let store = open(path).await;
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    assert_eq!(store.board_format(), Some(format));
    store
}

/// A second handle on a file another handle opened, format read without DDL.
async fn second_handle(path: &Path) -> SqliteStorage {
    let store = open(path).await;
    store.load_board_format().await.expect("load format");
    store
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(segment).build()
}

fn committed(n: i64) -> Snapshot {
    Snapshot::committed(n).expect("committed")
}

fn item(kind: &str, name: &str, to: &[&str], at: Snapshot) -> Node {
    let mut node = make_node(&artifact(), &format!("{kind}/{name}"), at.value());
    node.core.kind = format!("work.{kind}").into();
    node.core.content =
        Some(serde_json::json!({"author": "writer", "to": to, "body": "a body"}).to_string());
    node
}

fn card(name: &str, to: &[&str], at: Snapshot) -> Node {
    item("card", name, to, at)
}

fn edge(from: &NodeId, relation: &str, to: &NodeId, at: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(relation.into()),
        scope: scope(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(at),
    }
}

fn receipt_id(item: &NodeId, who: &str, stage: &str) -> NodeId {
    let name = item.as_str().rsplit('/').next().unwrap_or("item");
    id(&format!("receipt/{name}/{who}/{stage}"))
}

/// A receipt node as the board writes one, with its `receipt_of` edge.
fn receipt(item: &NodeId, who: &str, stage: &str, at: Snapshot) -> (Node, Edge) {
    let rid = receipt_id(item, who, stage);
    let mut node = make_node(&artifact(), "unused", at.value());
    node.core.id = rid.clone();
    node.core.kind = "work.receipt".into();
    node.core.name = format!("{who}-{stage}").into();
    node.core.content = Some(
        serde_json::json!({
            "author": who,
            "body": stage,
            "receipt": {"to": who, "stage": stage, "at": format!("t{}", at.band())},
        })
        .to_string(),
    );
    let edge = edge(&rid, "receipt_of", item, at);
    (node, edge)
}

fn closed(node: &Node, at: Snapshot) -> Node {
    let mut node = node.clone();
    node.version = SnapshotWindow {
        snapshot_start: node.version.snapshot_start,
        snapshot_end: Some(at),
    };
    node
}

/// Lands one batch one band above the high-water mark through the forward
/// write, rebuilding above a rival's commit. Returns where it landed.
async fn land(
    store: &SqliteStorage,
    build: impl Fn(Snapshot) -> (Vec<Node>, Vec<Edge>),
) -> Snapshot {
    // A mark that leaves a number out refuses every try as stale, so the tries
    // are counted: the test fails, it never spins.
    const TRIES: usize = 200;
    for _ in 0..TRIES {
        let high = store.high_water(&scope()).await.expect("high water");
        let at = committed(high.band() + 1);
        let (nodes, edges) = build(at);
        let landed = store
            .apply_forward(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await;
        match landed {
            Err(SqliteError::CasDrift {
                cause: CasDriftCause::StaleSnapshot,
                ..
            }) => {}
            other => {
                other.expect("the batch lands");
                return at;
            }
        }
    }
    panic!("{TRIES} tries all refused as stale");
}

fn names(who: &[&str]) -> Vec<String> {
    who.iter().map(|w| (*w).to_owned()).collect()
}

async fn changes(store: &dyn Storage, who: &[&str], since: Snapshot) -> WorkChanges {
    store
        .work_changes_since(&scope(), &names(who), since, ALL)
        .await
        .expect("changes")
}

fn opened(id: NodeId, kind: &str, seq: Snapshot, addressed: bool) -> WorkChange {
    WorkChange::Node {
        id,
        kind: kind.to_owned(),
        seq,
        closed: false,
        addressed,
    }
}

fn closed_at(id: NodeId, kind: &str, seq: Snapshot) -> WorkChange {
    WorkChange::Node {
        id,
        kind: kind.to_owned(),
        seq,
        closed: true,
        addressed: false,
    }
}

/// Payload rows and VM steps one read cost, with what it returned.
async fn measured(store: &SqliteStorage, who: &[&str], since: Snapshot) -> (WorkChanges, u64, u64) {
    let (payload, steps) = (
        store.reader_payload_row_count(),
        store.reader_vm_step_count(),
    );
    let read = changes(store, who, since).await;
    (
        read,
        store.reader_payload_row_count() - payload,
        store.reader_vm_step_count() - steps,
    )
}

#[tokio::test]
async fn rows_above_the_cursor_come_in_number_order_and_receipts_only_as_receipts() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        let s1 = land(&store, |at| {
            (vec![card("a", &["R"], at), card("b", &["Q"], at)], vec![])
        })
        .await;
        let s2 = land(&store, |at| {
            (
                vec![item("comment", "c", &[], at)],
                vec![edge(&id("comment/c"), "on", &id("card/a"), at)],
            )
        })
        .await;
        let s3 = land(&store, |at| {
            let (node, edge) = receipt(&id("card/a"), "R", "delivered", at);
            (vec![node], vec![edge])
        })
        .await;
        let s4 = land(&store, |at| (vec![card("a", &["R"], at)], vec![])).await;
        let b = card("b", &["Q"], s1);
        let s5 = land(&store, |at| (vec![closed(&b, at)], vec![])).await;

        let all = changes(&store, &["R"], Snapshot::new(0)).await;
        assert_eq!(all.upto, s5, "{format:?}");
        assert_eq!(
            all.upto,
            store.high_water(&scope()).await.expect("high water")
        );
        assert!(!all.overflow);
        let expected = vec![
            opened(id("card/a"), "work.card", s1, true),
            opened(id("card/b"), "work.card", s1, false),
            opened(id("comment/c"), "work.comment", s2, false),
            WorkChange::Edge {
                from: id("comment/c"),
                to: id("card/a"),
                relation: Some("on".into()),
                seq: s2,
                closed: false,
            },
            WorkChange::Receipt {
                item: id("card/a"),
                recipient: "R".into(),
                stage: WorkReceiptStage::Delivered,
                at: format!("t{}", s3.band()),
                seq: s3,
            },
            opened(id("card/a"), "work.card", s4, true),
            closed_at(id("card/a"), "work.card", s4),
            closed_at(id("card/b"), "work.card", s5),
        ];
        assert_eq!(all.changes, expected, "{format:?}");

        // Only rows above the cursor; the same rows on a second read.
        let later = changes(&store, &["R"], s3).await;
        assert_eq!(later.changes, expected[5..].to_vec(), "{format:?}");
        assert_eq!(changes(&store, &["R"], s3).await, later);
        let none = changes(&store, &["R"], s5).await;
        assert_eq!((none.upto, none.changes), (s5, Vec::new()));

        // Another reader sees the same rows, addressed by its own names, and
        // no receipt of R's.
        let other = changes(&store, &["Q"], Snapshot::new(0)).await;
        assert_eq!(
            other.changes,
            vec![
                opened(id("card/a"), "work.card", s1, false),
                opened(id("card/b"), "work.card", s1, true),
                expected[2].clone(),
                expected[3].clone(),
                opened(id("card/a"), "work.card", s4, false),
                expected[6].clone(),
                expected[7].clone(),
            ],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn another_recipients_receipt_reads_zero_payload_rows() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        land(&store, |at| (vec![card("a", &["R", "B"], at)], vec![])).await;
        let cursor = store.high_water(&scope()).await.expect("cursor");
        land(&store, |at| {
            let (node, edge) = receipt(&id("card/a"), "B", "delivered", at);
            (vec![node], vec![edge])
        })
        .await;
        if format == BoardFormat::Compact {
            store
                .stamp_work_receipts(
                    &scope(),
                    &[WorkReceiptStamp {
                        item: id("card/a"),
                        recipient: "B".into(),
                        stage: WorkReceiptStage::Received,
                        at: "t".into(),
                    }],
                )
                .await
                .expect("stamp");
        }
        let (read, payload, steps) = measured(&store, &["R"], cursor).await;
        eprintln!(
            "WORK_CHANGES_COST {format:?} other_recipient_receipt payload_rows={payload} vm_steps={steps}"
        );
        assert_eq!(read.changes, Vec::new(), "{format:?}");
        assert_eq!(payload, 0, "{format:?}");
        assert!(read.upto > cursor);
        // The control: the receipt's own recipient reads it.
        let (theirs, payload, _) = measured(&store, &["B"], cursor).await;
        let stages: u64 = if format == BoardFormat::Compact { 2 } else { 1 };
        assert_eq!(
            u64::try_from(theirs.changes.len()).expect("small"),
            stages,
            "{format:?}: {theirs:?}"
        );
        assert_eq!(payload, stages, "{format:?}");
    }
}

#[tokio::test]
async fn one_new_item_among_many_costs_the_same_at_100_and_5000() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        let mut costs = Vec::new();
        let mut seeded = 0;
        for total in [100_usize, 5_000] {
            let from = seeded;
            land(&store, |at| {
                let cards = (from..total)
                    .map(|n| card(&format!("old{n:05}"), &["R"], at))
                    .collect();
                (cards, vec![])
            })
            .await;
            seeded = total;
            let cursor = store.high_water(&scope()).await.expect("cursor");
            let landed = land(&store, |at| {
                (vec![card(&format!("new{total}"), &["R"], at)], vec![])
            })
            .await;
            let (read, payload, steps) = measured(&store, &["R"], cursor).await;
            eprintln!(
                "WORK_CHANGES_COST {format:?} one_new_among={total} payload_rows={payload} vm_steps={steps}"
            );
            assert_eq!(
                read.changes,
                vec![opened(
                    id(&format!("card/new{total}")),
                    "work.card",
                    landed,
                    true
                )],
                "{format:?}"
            );
            assert_eq!(payload, 0, "{format:?}");
            costs.push(steps);
        }
        assert_eq!(
            costs[0], costs[1],
            "{format:?}: the read's VM work must not grow with the board"
        );
    }
}

fn closed_edge(edge: &Edge, at: Snapshot) -> Edge {
    let mut edge = edge.clone();
    edge.version = SnapshotWindow {
        snapshot_start: edge.version.snapshot_start,
        snapshot_end: Some(at),
    };
    edge
}

/// The reads of closed rows seek the closes above the cursor. A read that
/// walked every closed row of the scope would return the same changes, so only
/// its work shows the difference.
#[tokio::test]
async fn one_new_close_among_many_closed_rows_costs_the_same_at_100_and_5000() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        land(&store, |at| (vec![card("anchor", &["R"], at)], vec![])).await;
        let anchor = id("card/anchor");
        let comment = |name: &str, at| item("comment", name, &[], at);
        let on_anchor = |name: &str, at| edge(&id(&format!("comment/{name}")), "on", &anchor, at);
        let mut costs = Vec::new();
        let mut seeded = 0;
        for total in [100_usize, 5_000] {
            let old: Vec<String> = (seeded..total).map(|n| format!("old{n:05}")).collect();
            let last = format!("last{total}");
            seeded = total;
            let opened_at = land(&store, |at| {
                let names = old.iter().chain([&last]);
                (
                    names.clone().map(|name| comment(name, at)).collect(),
                    names.map(|name| on_anchor(name, at)).collect(),
                )
            })
            .await;
            land(&store, |at| {
                (
                    old.iter()
                        .map(|name| closed(&comment(name, opened_at), at))
                        .collect(),
                    old.iter()
                        .map(|name| closed_edge(&on_anchor(name, opened_at), at))
                        .collect(),
                )
            })
            .await;
            let cursor = store.high_water(&scope()).await.expect("cursor");
            let closed_last = land(&store, |at| {
                (
                    vec![closed(&comment(&last, opened_at), at)],
                    vec![closed_edge(&on_anchor(&last, opened_at), at)],
                )
            })
            .await;
            let (read, _payload, steps) = measured(&store, &["R"], cursor).await;
            eprintln!(
                "WORK_CHANGES_COST {format:?} one_close_among={total} vm_steps={steps} changes={}",
                read.changes.len()
            );
            assert!(
                read.changes.contains(&closed_at(
                    id(&format!("comment/{last}")),
                    "work.comment",
                    closed_last
                )),
                "{format:?}: {:?}",
                read.changes
            );
            assert!(
                read.changes.contains(&WorkChange::Edge {
                    from: id(&format!("comment/{last}")),
                    to: anchor.clone(),
                    relation: Some("on".into()),
                    seq: closed_last,
                    closed: true,
                }),
                "{format:?}: {:?}",
                read.changes
            );
            costs.push((steps, read.changes.len()));
        }
        assert_eq!(
            costs[0], costs[1],
            "{format:?}: the read's VM work must not grow with the closed rows"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_row_committed_by_another_handle_during_reads_is_seen_exactly_once() {
    /// Writes the other handle makes, each its own commit.
    const WRITES: usize = 40;
    /// Reads are bounded: the test fails, it never spins.
    const ROUNDS: usize = 20_000;
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        let writer = Arc::new(board(&path, format).await);
        let reader = second_handle(&path).await;
        let task = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move {
                let mut cards = Vec::new();
                let mut stamped = Vec::new();
                for n in 0..WRITES {
                    let name = format!("w{n:03}");
                    land(&writer, |at| (vec![card(&name, &["R"], at)], vec![])).await;
                    cards.push(id(&format!("card/{name}")));
                    if format == BoardFormat::Compact && n % 2 == 0 {
                        writer
                            .stamp_work_receipts(
                                &scope(),
                                &[WorkReceiptStamp {
                                    item: id(&format!("card/{name}")),
                                    recipient: "R".into(),
                                    stage: WorkReceiptStage::Delivered,
                                    at: "t".into(),
                                }],
                            )
                            .await
                            .expect("stamp");
                        stamped.push(id(&format!("card/{name}")));
                    }
                }
                (cards, stamped)
            })
        };
        let mut cursor = Snapshot::new(0);
        let mut seen_cards: BTreeMap<NodeId, usize> = BTreeMap::new();
        let mut seen_receipts: BTreeMap<NodeId, usize> = BTreeMap::new();
        let mut reads = 0;
        let mut last = false;
        for _ in 0..ROUNDS {
            let finished = task.is_finished();
            let read = changes(&reader, &["R"], cursor).await;
            reads += 1;
            assert!(read.upto >= cursor, "the mark never falls");
            for change in read.changes {
                match change {
                    WorkChange::Node {
                        id, closed: false, ..
                    } => *seen_cards.entry(id).or_default() += 1,
                    WorkChange::Receipt { item, .. } => {
                        *seen_receipts.entry(item).or_default() += 1;
                    }
                    other => panic!("{format:?}: unexpected {other:?}"),
                }
            }
            cursor = read.upto;
            if last {
                break;
            }
            // One more read after the writer is done, so its last commit is in.
            last = finished;
        }
        assert!(
            last,
            "{format:?}: {ROUNDS} reads and the writer never finished"
        );
        let (cards, stamped) = task.await.expect("writer");
        eprintln!("WORK_CHANGES_RACE {format:?} reads={reads} writes={WRITES}");
        let expected: BTreeMap<NodeId, usize> = cards.into_iter().map(|c| (c, 1)).collect();
        assert_eq!(
            seen_cards, expected,
            "{format:?}: every card once, none missed"
        );
        let expected: BTreeMap<NodeId, usize> = stamped.into_iter().map(|c| (c, 1)).collect();
        assert_eq!(seen_receipts, expected, "{format:?}: every receipt once");
        assert_eq!(cursor, writer.high_water(&scope()).await.expect("mark"));
    }
}

#[tokio::test]
async fn on_compact_a_later_stage_raises_the_number_and_all_stages_come_again() {
    let dir = tempfile::tempdir().expect("dir");
    let store = board(&dir.path().join("work.db"), BoardFormat::Compact).await;
    let stamp = |stage, at: &str| WorkReceiptStamp {
        item: id("card/a"),
        recipient: "R".into(),
        stage,
        at: at.into(),
    };
    let first = store
        .stamp_work_receipts(&scope(), &[stamp(WorkReceiptStage::Delivered, "t1")])
        .await
        .expect("stamp")
        .seq
        .expect("written");
    let read = changes(&store, &["R"], Snapshot::new(0)).await;
    assert_eq!(
        read.changes,
        vec![WorkChange::Receipt {
            item: id("card/a"),
            recipient: "R".into(),
            stage: WorkReceiptStage::Delivered,
            at: "t1".into(),
            seq: first,
        }]
    );
    let later = store
        .stamp_work_receipts(&scope(), &[stamp(WorkReceiptStage::Received, "t2")])
        .await
        .expect("stamp")
        .seq
        .expect("written");
    assert!(later > first);
    let again = changes(&store, &["R"], read.upto).await;
    let fact = |stage, at: &str| WorkChange::Receipt {
        item: id("card/a"),
        recipient: "R".into(),
        stage,
        at: at.into(),
        seq: later,
    };
    assert_eq!(
        again.changes,
        vec![
            fact(WorkReceiptStage::Delivered, "t1"),
            fact(WorkReceiptStage::Received, "t2")
        ]
    );
    assert_eq!(
        changes(&store, &["Q"], Snapshot::new(0)).await.changes,
        Vec::new()
    );
}

#[tokio::test]
async fn a_legacy_projection_answers_while_ready_and_the_json_still_filters_once_not() {
    let dir = tempfile::tempdir().expect("dir");
    let store = board(&dir.path().join("work.db"), BoardFormat::Legacy).await;
    let s1 = land(&store, |at| (vec![card("p", &["Q"], at)], vec![])).await;
    let s2 = land(&store, |at| {
        let (node, edge) = receipt(&id("card/p"), "Q", "delivered", at);
        (vec![node], vec![edge])
    })
    .await;
    // Routes that disagree with the JSON on purpose, so the answer shows which
    // one was read.
    let addressed = Storage::work_addressed_projection_state(&store, &scope())
        .await
        .expect("addressed state");
    assert!(!addressed.ready);
    assert!(
        Storage::publish_work_addressed_routes(
            &store,
            &scope(),
            addressed.generation,
            &[WorkAddressedRoute {
                node_id: id("card/p"),
                snapshot_start: s1,
                validation_content: "{}".into(),
                recipients: vec!["R".into()],
            }],
        )
        .await
        .expect("publish addressed")
    );
    let receipts = Storage::work_receipt_projection_state(&store, &scope())
        .await
        .expect("receipt state");
    assert!(
        Storage::publish_work_receipt_routes(
            &store,
            &scope(),
            receipts.generation,
            &[WorkReceiptRoute {
                node_id: receipt_id(&id("card/p"), "Q", "delivered"),
                snapshot_start: s2,
                recipient: "R".into(),
            }],
        )
        .await
        .expect("publish receipts")
    );
    let receipt_for = |who: &str| WorkChange::Receipt {
        item: id("card/p"),
        recipient: who.into(),
        stage: WorkReceiptStage::Delivered,
        at: format!("t{}", s2.band()),
        seq: s2,
    };
    let ready = changes(&store, &["R"], Snapshot::new(0)).await;
    assert_eq!(
        ready.changes,
        vec![
            opened(id("card/p"), "work.card", s1, true),
            receipt_for("R")
        ],
        "both projections ready: the routes answer"
    );

    // A write outside the projection doors leaves both not ready.
    let s3 = land(&store, |at| {
        let (node, edge) = receipt(&id("card/z"), "Q", "delivered", at);
        (vec![card("z", &["Q"], at), node], vec![edge])
    })
    .await;
    assert!(
        !Storage::work_addressed_projection_state(&store, &scope())
            .await
            .expect("state")
            .ready
    );
    assert!(
        !Storage::work_receipt_projection_state(&store, &scope())
            .await
            .expect("state")
            .ready
    );
    let fallback = changes(&store, &["R"], Snapshot::new(0)).await;
    assert_eq!(
        fallback.changes,
        vec![
            opened(id("card/p"), "work.card", s1, false),
            opened(id("card/z"), "work.card", s3, false),
        ],
        "not ready: the JSON answers and still filters"
    );
    let theirs = changes(&store, &["Q"], Snapshot::new(0)).await;
    assert_eq!(
        theirs.changes,
        vec![
            opened(id("card/p"), "work.card", s1, true),
            receipt_for("Q"),
            opened(id("card/z"), "work.card", s3, true),
            WorkChange::Receipt {
                item: id("card/z"),
                recipient: "Q".into(),
                stage: WorkReceiptStage::Delivered,
                at: format!("t{}", s3.band()),
                seq: s3,
            },
        ]
    );
}

#[tokio::test]
async fn a_receipt_that_cannot_be_read_is_unreadable_whoever_it_is_for() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        land(&store, |at| (vec![card("a", &["R"], at)], vec![])).await;
        let cursor = store.high_water(&scope()).await.expect("cursor");
        let a = id("card/a");
        let at = land(&store, |at| {
            let (mut not_json, not_json_edge) = receipt(&a, "Q", "delivered", at);
            not_json.core.content = Some("{".into());
            let (no_edge, _) = receipt(&a, "Q", "received", at);
            let (mut bad_stage, bad_stage_edge) = receipt(&a, "Q", "pushed", at);
            bad_stage.core.content = Some(
                serde_json::json!({"author": "Q", "body": "x",
                    "receipt": {"to": "Q", "stage": "seen", "at": "t"}})
                .to_string(),
            );
            let not_a_receipt = card("x", &[], at);
            let stray = edge(&not_a_receipt.core.id, "receipt_of", &a, at);
            (
                vec![not_json, no_edge, bad_stage, not_a_receipt],
                vec![not_json_edge, bad_stage_edge, stray],
            )
        })
        .await;
        let read = changes(&store, &["R"], cursor).await;
        let unreadable: BTreeSet<NodeId> = read
            .changes
            .iter()
            .filter_map(|change| match change {
                WorkChange::Unreadable { id, seq } => {
                    assert_eq!(*seq, at);
                    Some(id.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            unreadable,
            BTreeSet::from([
                receipt_id(&a, "Q", "delivered"),
                receipt_id(&a, "Q", "received"),
                receipt_id(&a, "Q", "pushed"),
                id("card/x"),
            ]),
            "{format:?}: {read:?}"
        );
        assert!(
            read.changes
                .iter()
                .all(|c| !matches!(c, WorkChange::Receipt { .. })),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn the_legacy_file_schema_and_bytes_are_unchanged_by_the_read() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = board(&path, BoardFormat::Legacy).await;
    land(&store, |at| {
        let (node, edge) = receipt(&id("card/a"), "R", "delivered", at);
        (vec![card("a", &["R"], at), node], vec![edge])
    })
    .await;
    let master = |path: &Path| -> Vec<(String, String, Option<String>)> {
        let conn = rusqlite::Connection::open(path).expect("raw");
        let mut stmt = conn
            .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
            .expect("prepare");
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    };
    let wal = dir.path().join("work.db-wal");
    let bytes = |path: &Path| std::fs::read(path).ok();
    let shape = master(&path);
    let (main, log) = (bytes(&path), bytes(&wal));
    assert!(
        !shape
            .iter()
            .any(|(_, name, _)| name == "idx_work_receipts_recipient_seq"),
        "the Compact index never reaches a Legacy file"
    );
    for since in [Snapshot::new(0), committed(1), committed(5)] {
        changes(&store, &["R"], since).await;
        changes(&store, &["Q"], since).await;
    }
    assert_eq!(master(&path), shape);
    assert_eq!(bytes(&path), main, "the file is unchanged");
    assert_eq!(bytes(&wal), log, "the log is unchanged");
}

#[tokio::test]
async fn more_changes_than_the_limit_overflow_and_return_none() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        let at = land(&store, |at| {
            (
                (0..5).map(|n| card(&format!("c{n}"), &["R"], at)).collect(),
                vec![],
            )
        })
        .await;
        let limited = |n: u32| {
            let store = &store;
            async move {
                Storage::work_changes_since(
                    store,
                    &scope(),
                    &names(&["R"]),
                    Snapshot::new(0),
                    NonZeroU32::new(n).expect("nonzero"),
                )
                .await
                .expect("changes")
            }
        };
        let over = limited(4).await;
        assert!(over.overflow, "{format:?}");
        assert_eq!((over.upto, over.changes), (at, Vec::new()));
        let fits = limited(5).await;
        assert!(!fits.overflow, "{format:?}");
        assert_eq!(fits.changes.len(), 5);
    }
}

/// Forwards only what the trait requires: `work_changes_since` is left to its
/// default.
struct Unforwarded(SqliteStorage);

#[async_trait::async_trait]
impl Storage for Unforwarded {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        Storage::ensure_schema(&self.0).await
    }
    fn board_format(&self) -> Option<BoardFormat> {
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
    async fn apply(&self, cs: ChangeSet) -> Result<hylla_model::ApplyReport, StorageError> {
        Storage::apply(&self.0, cs).await
    }
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        Storage::apply_cas(&self.0, cs, expect).await
    }
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        Storage::get_node(&self.0, scope, id).await
    }
    fn nodes(
        &self,
        q: hylla_model::NodeQuery,
    ) -> futures::stream::BoxStream<'_, Result<Node, StorageError>> {
        Storage::nodes(&self.0, q)
    }
    async fn nodes_page(
        &self,
        q: hylla_model::NodeQuery,
        limit: NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<Node>, StorageError> {
        Storage::nodes_page(&self.0, q, limit, after).await
    }
    fn edges(
        &self,
        q: hylla_model::EdgeQuery,
    ) -> futures::stream::BoxStream<'_, Result<Edge, StorageError>> {
        Storage::edges(&self.0, q)
    }
    async fn edges_page(
        &self,
        q: hylla_model::EdgeQuery,
        limit: NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<Edge>, StorageError> {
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
async fn wrappers_and_unready_stores_refuse_typed() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = board(&path, BoardFormat::Compact).await;
    let refused = changes_result(&Unforwarded(store.clone()), &scope()).await;
    assert!(
        matches!(
            refused,
            Err(StorageError::WorkChangesUnsupported {
                method: "work_changes_since"
            })
        ),
        "{refused:?}"
    );
    let refused = changes_result(&store, &Scope::Corpus).await;
    assert!(
        matches!(refused, Err(StorageError::WorkReceiptsNeedArtifactScope)),
        "{refused:?}"
    );
    // A store whose format no open has read yet takes neither format's read.
    let unread_path = dir.path().join("unread.db");
    create_compact_at(&unread_path).expect("compact file");
    let unread = open(&unread_path).await;
    let refused = changes_result(&unread, &scope()).await;
    assert!(
        matches!(refused, Err(StorageError::BoardFormatUnreported)),
        "{refused:?}"
    );
    // The control: the store itself answers.
    assert!(changes_result(&store, &scope()).await.is_ok());
}

async fn changes_result(store: &dyn Storage, scope: &Scope) -> Result<WorkChanges, StorageError> {
    store
        .work_changes_since(scope, &names(&["R"]), Snapshot::new(0), ALL)
        .await
}
