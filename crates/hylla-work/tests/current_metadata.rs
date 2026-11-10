//! Current receipt and bell state must not change the board graph or its clock.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{Edge, EdgeQuery, Node, NodeId, NodeQuery, Snapshot};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewNotice, NoticeKind, NoticeSource, ReceiptStage, WorkGraph,
    WorkNodeKind,
};
use uuid::Uuid;

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade)
        .await
        .expect("work db")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

async fn card(work: &WorkGraph, key: &str) -> NodeId {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("developer").expect("author"),
            title: key.to_owned(),
            column: "todo".to_owned(),
            body: "receipt target".to_owned(),
            to: vec!["orch".to_owned(), "orchestrator".to_owned()],
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
    .id
}

#[tokio::test]
async fn concurrent_openers_share_current_revision_without_changing_graph_clock() {
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = open(&dir).await;
    let item = card(&work, "revision").await;
    let graph_mark = work.high_water().await.expect("graph mark");
    let revision = work.metadata_revision().await.expect("revision");
    let (left, right) = tokio::join!(open(&dir), open(&dir));
    let recipient = Author::new("orch").expect("recipient");
    let (a, b) = tokio::join!(
        left.record_receipt(&item, &recipient, ReceiptStage::Received),
        right.record_receipt(&item, &recipient, ReceiptStage::Received),
    );
    let a = a.expect("left write");
    let b = b.expect("right write");
    assert_ne!(a.written, b.written, "exactly one insert");
    assert_eq!(a.node.uuid, b.node.uuid, "duplicate keeps first identity");
    assert_eq!(
        work.metadata_revision().await.expect("shared revision"),
        revision + 1
    );
    assert_eq!(
        work.high_water().await.expect("graph unchanged"),
        graph_mark
    );
    let reopened = open(&dir).await;
    assert_eq!(
        reopened
            .metadata_revision()
            .await
            .expect("durable revision"),
        revision + 1
    );
    assert_eq!(
        reopened
            .receipts_of(std::slice::from_ref(&item))
            .await
            .expect("current receipts")[&item]
            .len(),
        1
    );
}

#[derive(Debug, Clone, PartialEq)]
struct GraphState {
    mark: Snapshot,
    nodes: BTreeMap<NodeId, Node>,
    edges: Vec<Edge>,
}

async fn graph_state(work: &WorkGraph) -> GraphState {
    let nodes: Vec<Node> = work
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("graph nodes");
    let mut edges: Vec<Edge> = work
        .storage()
        .edges(EdgeQuery::default())
        .try_collect()
        .await
        .expect("graph edges");
    edges.sort_by(|a, b| {
        (&a.from, &a.to, &a.relation_kind).cmp(&(&b.from, &b.to, &b.relation_kind))
    });
    GraphState {
        mark: work.high_water().await.expect("graph mark"),
        nodes: nodes
            .into_iter()
            .map(|node| (node.core.id.clone(), node))
            .collect(),
        edges,
    }
}

async fn receipts_preserve_graph(batch: bool) {
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = open(&dir).await;
    let items = [card(&work, "first").await, card(&work, "second").await];
    let reader = open(&dir).await;
    let before = graph_state(&reader).await;
    for (name, provenance) in [("orch", Some("session-id")), ("orchestrator", None)] {
        let mut recipient = Author::new(name).expect("literal recipient");
        if let Some(id) = provenance {
            recipient = recipient.with_id(id);
        }
        for stage in [
            ReceiptStage::Delivered,
            ReceiptStage::Received,
            ReceiptStage::Pushed,
        ] {
            let first = if batch {
                work.record_receipts(&items, &recipient, stage)
                    .await
                    .expect("batch")
            } else {
                vec![
                    work.record_receipt(&items[0], &recipient, stage)
                        .await
                        .expect("single"),
                ]
            };
            assert!(first.iter().all(|receipt| receipt.written));
            for receipt in &first {
                let record = receipt.node.receipt.as_ref().expect("metadata record");
                assert_eq!(record.to, name);
                assert_eq!(record.stage, stage);
                assert_eq!(receipt.node.author.as_str(), name);
                assert_eq!(receipt.node.author.id(), provenance);
                assert!(
                    time::OffsetDateTime::parse(
                        &record.at,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .is_ok()
                );
            }
            let repeated = if batch {
                work.record_receipts(&items, &recipient, stage)
                    .await
                    .expect("repeat batch")
            } else {
                vec![
                    work.record_receipt(&items[0], &recipient, stage)
                        .await
                        .expect("repeat single"),
                ]
            };
            assert!(repeated.iter().all(|receipt| !receipt.written));
            for (first, repeated) in first.iter().zip(&repeated) {
                assert_eq!(
                    first.node, repeated.node,
                    "duplicate keeps identity, provenance and first time"
                );
            }
        }
    }
    let receipts = reader.receipts_of(&items).await.expect("current receipts");
    for item in &items[..if batch { 2 } else { 1 }] {
        let mut actual: Vec<_> = receipts[item]
            .iter()
            .map(|receipt| (receipt.to.as_str(), receipt.stage.as_str()))
            .collect();
        actual.sort();
        let mut expected = vec![
            ("orch", "delivered"),
            ("orch", "received"),
            ("orch", "pushed"),
            ("orchestrator", "delivered"),
            ("orchestrator", "received"),
            ("orchestrator", "pushed"),
        ];
        expected.sort();
        assert_eq!(
            actual, expected,
            "literal recipient keys and all three stages survive"
        );
    }
    if !batch {
        assert!(
            receipts[&items[1]].is_empty(),
            "unwritten target stays empty"
        );
    }
    assert!(
        reader
            .nodes_of(WorkNodeKind::Receipt)
            .await
            .expect("graph receipts")
            .is_empty(),
        "receipt metadata must not be graph nodes"
    );
    assert_eq!(
        graph_state(&reader).await,
        before,
        "receipt writes must not change graph rows or high_water"
    );
    assert_eq!(
        graph_state(&open(&dir).await).await,
        before,
        "reopen keeps the graph clock"
    );
}

#[tokio::test]
async fn invalid_receipt_batch_is_atomic_and_old_pins_refuse_current_metadata() {
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    let pin = work.high_water().await.expect("pin");
    let second = card(&work, "second").await;
    let reader = Author::new("orch").expect("recipient");
    let missing =
        serde_json::from_value(serde_json::json!("hylla.work@main/comment/missing")).expect("id");
    let revision = work.metadata_revision().await.expect("revision");
    assert!(
        work.record_receipts(&[first.clone(), missing], &reader, ReceiptStage::Received)
            .await
            .is_err()
    );
    assert!(
        work.receipts_of(std::slice::from_ref(&first))
            .await
            .expect("receipts")[&first]
            .is_empty()
    );
    assert_eq!(work.metadata_revision().await.expect("revision"), revision);
    work.record_receipt(&first, &reader, ReceiptStage::Received)
        .await
        .expect("ack");
    assert!(matches!(
        work.head_at(pin)
            .await
            .expect("historical graph")
            .receipts_of(&first),
        Err(hylla_work::WorkError::CurrentMetadataUnavailable { .. })
    ));
    let at = work.high_water().await.expect("current pin");
    let pending = work
        .recipient_ids_at(&["orch".to_owned()], at)
        .await
        .expect("pending");
    assert!(!pending.contains(&first));
    assert!(pending.contains(&second));
}

#[tokio::test]
async fn corrupt_metadata_does_not_block_graph_reads_but_explicit_receipts_refuse() {
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = open(&dir).await;
    let first = card(&work, "corrupt-metadata").await;
    let historical = work.high_water().await.expect("old pin");
    let other = card(&work, "unrelated").await;
    work.record_receipt(
        &first,
        &Author::new("orch").expect("recipient"),
        ReceiptStage::Received,
    )
    .await
    .expect("receipt control");
    let current = work.high_water().await.expect("current pin");
    let control = work.head_at(current).await.expect("accepted graph");
    assert_eq!(
        control
            .receipts_of(&first)
            .expect("accepted metadata")
            .len(),
        1
    );
    let conn =
        rusqlite::Connection::open(dir.path().join("work.db")).expect("owned fixture connection");
    conn.execute(
        "UPDATE work_current_receipts SET at='not-a-time' WHERE item=?",
        [first.as_str()],
    )
    .expect("corrupt owned receipt");
    let head = work
        .head_at(current)
        .await
        .expect("graph independent of metadata");
    assert_eq!(head.node(&other).expect("unrelated graph node").id, other);
    assert!(matches!(
        head.receipts_of(&first),
        Err(hylla_work::WorkError::MetadataRead { .. })
    ));
    assert!(
        work.receipts_of(std::slice::from_ref(&first))
            .await
            .is_err()
    );
    let head = work
        .head_at(historical)
        .await
        .expect("historical graph independent of metadata");
    assert_eq!(head.node(&first).expect("historical node").id, first);
    assert!(matches!(
        head.receipts_of(&first),
        Err(hylla_work::WorkError::CurrentMetadataUnavailable { .. })
    ));
}

#[tokio::test]
async fn recipient_heads_do_not_hydrate_foreign_receipt_payloads() {
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = open(&dir).await;
    let item = card(&work, "foreign-metadata").await;
    work.record_receipt(
        &item,
        &Author::new("foreign").expect("recipient"),
        ReceiptStage::Received,
    )
    .await
    .expect("foreign control");
    work.record_receipt(
        &item,
        &Author::new("orch").expect("recipient"),
        ReceiptStage::Delivered,
    )
    .await
    .expect("own delivered control");
    let full = work
        .receipts_of(std::slice::from_ref(&item))
        .await
        .expect("accepted full read");
    assert_eq!(full[&item].len(), 2);
    let at = work.high_water().await.expect("pin");
    let (control, _, _) = work
        .recipient_head_timed_at(&["orch".to_owned()], at)
        .await
        .expect("accepted scoped read");
    let own = control.receipts_of(&item).expect("own metadata");
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].to, "orch");
    assert_eq!(own[0].stage, ReceiptStage::Delivered);
    let revision = work.metadata_revision().await.expect("revision");
    let conn =
        rusqlite::Connection::open(dir.path().join("work.db")).expect("owned fixture connection");
    conn.execute(
        "UPDATE work_current_receipts SET at='not-a-time' WHERE recipient='foreign'",
        [],
    )
    .expect("corrupt foreign metadata");
    let at = work.high_water().await.expect("pin");
    let (head, _, _) = work
        .recipient_head_timed_at(&["orch".to_owned()], at)
        .await
        .expect("foreign corruption is outside recipient read boundary");
    assert_eq!(head.node(&item).expect("addressed item").id, item);
    assert_eq!(head.receipts_of(&item).expect("only own metadata"), own);
    assert!(
        work.receipts_of(std::slice::from_ref(&item)).await.is_err(),
        "an explicit all-recipient read must detect foreign corruption"
    );
    assert_eq!(
        work.metadata_revision().await.expect("read-only revision"),
        revision
    );
    assert_eq!(work.high_water().await.expect("read-only graph mark"), at);
    conn.execute(
        "UPDATE work_current_receipts SET at='not-a-time' WHERE recipient='orch'",
        [],
    )
    .expect("corrupt own metadata");
    assert!(
        work.recipient_head_timed_at(&["orch".to_owned()], at)
            .await
            .is_err(),
        "recipient-scoped reads must reject their own malformed payload"
    );
}

#[tokio::test]
async fn single_receipt_and_duplicates_are_current_metadata_not_graph_writes() {
    receipts_preserve_graph(false).await;
}

#[tokio::test]
async fn receipt_batches_and_duplicates_are_current_metadata_not_graph_writes() {
    receipts_preserve_graph(true).await;
}

fn notice(kind: NoticeKind) -> NewNotice {
    NewNotice {
        key: Uuid::new_v4(),
        source: NoticeSource::Terminal,
        agent: "literal-agent".to_owned(),
        kind,
        tab_id: 3,
        leaf_id: 7,
        session: Some(41),
        shell_pid: Some(9001),
        title: Some("notice payload".to_owned()),
        question_id: kind
            .is_board()
            .then(|| "hylla.work@main/comment/target".to_owned()),
        origin: Some("page-a".to_owned()),
        read: false,
    }
}

async fn notices_preserve_graph(operation: &str) {
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = open(&dir).await;
    card(&work, "unrelated").await;
    let reader = open(&dir).await;
    let initial = graph_state(&reader).await;
    for kind in [
        NoticeKind::Attention,
        NoticeKind::Finished,
        NoticeKind::Error,
        NoticeKind::Command,
        NoticeKind::Question,
        NoticeKind::Comment,
    ] {
        let new = notice(kind);
        let added = work.notice_add(new.clone()).await.expect("add");
        assert_eq!(added.key, new.key);
        assert_eq!(added.record.source, new.source);
        assert_eq!(added.record.agent, new.agent);
        assert_eq!(added.record.kind, new.kind);
        assert_eq!(added.record.tab_id, new.tab_id);
        assert_eq!(added.record.leaf_id, new.leaf_id);
        assert_eq!(added.record.session, new.session);
        assert_eq!(added.record.shell_pid, new.shell_pid);
        assert_eq!(added.record.title, new.title);
        assert_eq!(added.record.question_id, new.question_id);
        assert_eq!(added.record.origin, new.origin);
        assert!(!added.record.read);
        let before = if operation == "add" {
            None
        } else {
            Some(graph_state(&reader).await)
        };
        match operation {
            "add" => {
                assert_eq!(
                    reader.notices().await.expect("read current"),
                    vec![added.clone()]
                );
            }
            "read" => {
                assert_eq!(
                    work.notices_read(&[new.key, new.key])
                        .await
                        .expect("mark read"),
                    1
                );
                assert_eq!(work.notices_read(&[new.key]).await.expect("read twice"), 0);
                let current = reader.notices().await.expect("read current");
                assert_eq!(current.len(), 1);
                assert_eq!(current[0].key, added.key);
                assert_eq!(current[0].id, added.id);
                let mut expected = added.record.clone();
                expected.read = true;
                assert_eq!(
                    current[0].record, expected,
                    "read preserves payload and first timestamp"
                );
            }
            "clear" => {
                assert_eq!(
                    work.notices_clear(&[new.key, new.key])
                        .await
                        .expect("clear"),
                    1
                );
                assert_eq!(
                    work.notices_clear(&[new.key]).await.expect("clear twice"),
                    0
                );
                assert!(
                    open(&dir)
                        .await
                        .notices()
                        .await
                        .expect("reopen cleared")
                        .is_empty()
                );
            }
            _ => unreachable!("test operation"),
        }
        assert_eq!(
            graph_state(&reader).await,
            before.unwrap_or_else(|| initial.clone()),
            "notice {operation} must not change graph rows or high_water"
        );
        if operation != "clear" {
            work.notices_clear(&[new.key])
                .await
                .expect("clear fixture notice");
        }
    }
}

#[tokio::test]
async fn adding_notices_is_current_metadata_not_a_graph_write() {
    notices_preserve_graph("add").await;
}

#[tokio::test]
async fn reading_notices_changes_no_graph_rows_or_high_water() {
    notices_preserve_graph("read").await;
}

#[tokio::test]
async fn clearing_notices_changes_no_graph_rows_or_high_water() {
    notices_preserve_graph("clear").await;
}
