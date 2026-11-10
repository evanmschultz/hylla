//! The changes-since reads over a `work.db` on disk, each change made through
//! the calls the desktop and the phone make. The oracle throughout: the board
//! a reader built from changes alone equals the board read whole now, texts
//! withheld alike.

use std::collections::BTreeMap;

use hylla_settings::SettingsDb;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkNodeKind};
use pretty_assertions::assert_eq;

use super::*;
use crate::dto::{CardEditRequest, KanbanBoard, KanbanColumn};
use crate::work_board::{
    kanban_board, kanban_card, kanban_card_archive, kanban_card_delete, kanban_card_move,
};

async fn work_on_disk(dir: &std::path::Path) -> WorkGraph {
    let storage = SqliteStorage::open_local(dir.join("work.db"))
        .await
        .expect("work.db");
    WorkGraph::from_storage(std::sync::Arc::new(storage))
        .await
        .expect("schema")
}

async fn work_on_disk_with_file_read_diagnostics(dir: &std::path::Path) -> WorkGraph {
    let path = camino::Utf8PathBuf::from_path_buf(dir.join("work.db")).expect("utf8 path");
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
            .expect("write policy"),
    );
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
            .expect("work limits"),
    );
    WorkGraph::open_at(&path, &cascade)
        .await
        .expect("file work graph")
}

async fn graph_rows(work: &WorkGraph) -> (Vec<String>, Vec<String>) {
    use futures::TryStreamExt;
    use hylla_model::{EdgeQuery, NodeQuery, Snapshot, SnapshotPredicate};

    let mut nodes: Vec<String> = work
        .storage()
        .nodes(NodeQuery {
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..NodeQuery::default()
        })
        .map_ok(|row| serde_json::to_string(&row).unwrap())
        .try_collect()
        .await
        .unwrap();
    let mut edges: Vec<String> = work
        .storage()
        .edges(EdgeQuery {
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..EdgeQuery::default()
        })
        .map_ok(|row| serde_json::to_string(&row).unwrap())
        .try_collect()
        .await
        .unwrap();
    nodes.sort();
    edges.sort();
    (nodes, edges)
}

async fn settings() -> SettingsDb {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings.vocab_column_declare("todo", 1000).await.unwrap();
    settings.vocab_column_declare("done", 1010).await.unwrap();
    settings
}

#[tokio::test]
async fn board_sync_decl_returns_the_edited_comment_timeout() {
    let settings = settings().await;
    settings.seed_default_board_sync().await.expect("seed");
    for timeout in [73_000, 1, 91_234] {
        let mut declared = settings
            .board_sync()
            .await
            .expect("read")
            .expect("declaration");
        declared.comment_timeout_ms = std::num::NonZeroU64::new(timeout).expect("positive");
        settings.board_sync_set(&declared).await.expect("edit");
        let actual = board_sync_decl(&settings)
            .await
            .expect("frontend declaration");
        assert_eq!(actual.comment_timeout_ms, timeout);
    }
}

fn evan() -> Author {
    Author::new("evan").expect("author")
}

fn new_card(key: &str) -> hylla_work::NewCard {
    hylla_work::NewCard {
        key: key.into(),
        author: Author::new("orch").unwrap(),
        title: key.into(),
        column: "todo".into(),
        body: format!("{key} body"),
        to: Vec::new(),
    }
}

#[tokio::test]
async fn receipt_only_sync_keeps_graph_clock_and_carries_exact_current_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let card = work
        .create_card(new_card("receipt-sync"), &columns)
        .await
        .unwrap();
    let mut addressed = comment("receipt-sync-item", "Read these words");
    addressed.to = vec!["developer".into()];
    let item = work
        .create(addressed, &[(WorkEdgeKind::On, card.id.clone())])
        .await
        .unwrap();
    let first = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .unwrap();
    let graph = work.high_water().await.unwrap();
    let rows_before = graph_rows(&work).await;
    assert!(!rows_before.0.is_empty() && !rows_before.1.is_empty());
    let revision = work.metadata_revision().await.unwrap();
    let mark = crate::work_board::kanban_board_mark(&work, &settings)
        .await
        .unwrap();
    crate::work_board::kanban_card_viewed(
        &work,
        &crate::work_board::CardViewedRequest {
            card_id: card.id.to_string(),
            item_ids: vec![item.id.to_string()],
        },
        &Author::new("developer").unwrap(),
    )
    .await
    .unwrap();
    let request = KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id),
        held: first.held,
    };
    let next = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert_eq!(work.high_water().await.unwrap(), graph);
    assert_eq!(graph_rows(&work).await, rows_before);
    assert_eq!(next.at, first.at);
    assert_eq!(next.ids_digest, first.ids_digest);
    assert!(next.cards.is_empty() && next.free_cards.is_empty());
    assert_eq!(next.held.metadata_revision, Some(revision + 1));
    assert_ne!(
        crate::work_board::kanban_board_mark(&work, &settings)
            .await
            .unwrap()
            .mark,
        mark.mark
    );
    let receipts = next.receipt_metadata.as_ref().unwrap();
    assert_eq!(receipts.len(), 1);
    let actual = &receipts[item.id.as_str()];
    assert_eq!(actual.len(), 1);
    assert_eq!(actual[0].to, "developer");
    assert_eq!(actual[0].stage, "received");
    assert_eq!(
        actual[0].at,
        work.receipts_of(std::slice::from_ref(&item.id))
            .await
            .unwrap()[&item.id][0]
            .at
    );
    let unchanged = kanban_board_since(
        &work,
        &settings,
        None,
        &KanbanBoardSinceRequest {
            held: next.held,
            ..request
        },
    )
    .await
    .unwrap();
    assert!(unchanged.receipt_metadata.is_none());
}

#[derive(Clone, Copy)]
enum MissingReceiptIdentity {
    Root,
    All,
    Thread,
}

async fn metadata_only_sync_recovers_receipt_identities(missing: MissingReceiptIdentity) {
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let mut declared = new_card("receipt-identity-recovery");
    declared.to = vec!["developer".into()];
    let card = work.create_card(declared, &columns).await.unwrap();
    let mut addressed = comment("receipt-identity-thread", "Read this item");
    addressed.to = vec!["developer".into()];
    let item = work
        .create(addressed, &[(WorkEdgeKind::On, card.id.clone())])
        .await
        .unwrap();
    let first = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .unwrap();
    let expected_ids = std::collections::BTreeSet::from([card.id.to_string(), item.id.to_string()]);
    assert_eq!(
        first
            .held
            .receipt_items
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        expected_ids
    );
    let mut request = KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id.clone()),
        held: first.held.clone(),
    };
    let changed_id = match missing {
        MissingReceiptIdentity::Root => {
            assert!(
                request
                    .held
                    .receipt_items
                    .remove(card.id.as_str())
                    .is_some()
            );
            &card.id
        }
        MissingReceiptIdentity::All => {
            request.held.receipt_items = Default::default();
            &item.id
        }
        MissingReceiptIdentity::Thread => {
            assert!(
                request
                    .held
                    .receipt_items
                    .remove(item.id.as_str())
                    .is_some()
            );
            assert!(request.held.receipt_items.contains_key(card.id.as_str()));
            &item.id
        }
    };
    let omitted_ids: std::collections::BTreeSet<_> = expected_ids
        .iter()
        .filter(|id| !request.held.receipt_items.contains_key(*id))
        .cloned()
        .collect();
    let graph = work.high_water().await.unwrap();
    let rows_before = graph_rows(&work).await;
    let revision = work.metadata_revision().await.unwrap();
    crate::work_board::kanban_card_viewed(
        &work,
        &crate::work_board::CardViewedRequest {
            card_id: card.id.to_string(),
            item_ids: vec![changed_id.to_string()],
        },
        &Author::new("developer").unwrap(),
    )
    .await
    .unwrap();
    let stored = work
        .receipts_of(std::slice::from_ref(changed_id))
        .await
        .unwrap();
    let stored = &stored[changed_id];
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].to, "developer");
    assert_eq!(stored[0].stage, ReceiptStage::Received);
    assert_eq!(work.metadata_revision().await.unwrap(), revision + 1);
    assert_eq!(work.high_water().await.unwrap(), graph);
    assert_eq!(graph_rows(&work).await, rows_before);

    let next = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert_eq!(
        next.since, first.at,
        "recover identities in a delta, not a reload"
    );
    assert_eq!(next.at, first.at);
    assert_eq!(next.store_id, first.store_id);
    assert_eq!(next.ids_digest, first.ids_digest);
    assert!(next.cards.is_empty() && next.free_cards.is_empty());
    assert!(next.removed.is_empty() && next.archived.is_empty());
    assert_eq!(next.held.metadata_revision, Some(revision + 1));
    let receipts = next
        .receipt_metadata
        .as_ref()
        .expect("recovered receipt metadata");
    assert_eq!(
        receipts
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        omitted_ids,
        "each missing identity needs current metadata, including empty receipts"
    );
    let actual = &receipts[changed_id.as_str()];
    assert_eq!(actual.len(), 1);
    assert_eq!(actual[0].to, stored[0].to);
    assert_eq!(actual[0].stage, "received");
    assert_eq!(actual[0].at, stored[0].at);
    for (id, rows) in receipts {
        if id != changed_id.as_str() {
            assert!(rows.is_empty(), "the other item has no receipt");
        }
    }
    assert_eq!(
        next.held
            .receipt_items
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        expected_ids
    );
    let whole = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .unwrap();
    assert_eq!(
        next.held.receipt_items, whole.held.receipt_items,
        "recovered tokens must match canonical current receipt identities"
    );
    request.held = next.held;
    let unchanged = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert!(unchanged.receipt_metadata.is_none());
    assert_eq!(unchanged.held.receipt_items, whole.held.receipt_items);
    assert_eq!(unchanged.held.receipt_cards, whole.held.receipt_cards);
    assert_eq!(work.high_water().await.unwrap(), graph);
    assert_eq!(graph_rows(&work).await, rows_before);
}

#[tokio::test]
async fn metadata_only_root_receipt_restores_omitted_root_identity() {
    metadata_only_sync_recovers_receipt_identities(MissingReceiptIdentity::Root).await;
}

#[tokio::test]
async fn metadata_only_thread_receipt_recovers_default_receipt_identities() {
    metadata_only_sync_recovers_receipt_identities(MissingReceiptIdentity::All).await;
}

#[tokio::test]
async fn metadata_only_thread_receipt_restores_identity_when_root_is_held() {
    metadata_only_sync_recovers_receipt_identities(MissingReceiptIdentity::Thread).await;
}

#[tokio::test]
async fn unchanged_receipt_poll_checks_membership_without_thread_payload_reads() {
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_disk_with_file_read_diagnostics(dir.path()).await;
    let settings = settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let card = work
        .create_card(new_card("membership-poll"), &columns)
        .await
        .unwrap();
    let mut expected = std::collections::BTreeSet::from([card.id.to_string()]);
    for i in 0..96 {
        let entry = work
            .create(
                comment(&format!("membership-entry-{i}"), "unchanged discussion"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        expected.insert(entry.id.to_string());
    }
    let first = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .unwrap();
    assert_eq!(
        first
            .held
            .receipt_items
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
    let request = KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id),
        held: first.held,
    };
    let without_held = KanbanBoardSinceRequest {
        since: request.since,
        store_id: request.store_id.clone(),
        held: KanbanBoardHeld::default(),
    };
    // Full Edge rows distinguish thread discovery from identity-only membership
    // checks. This observer does not measure SQL rows scanned or node payloads.
    let before = work.reader_edge_row_count().expect("real observer");
    let control = kanban_board_since(&work, &settings, None, &without_held)
        .await
        .unwrap();
    let control_rows = work.reader_edge_row_count().unwrap() - before;
    assert!(control.cards.is_empty() && control.free_cards.is_empty());
    let before = work.reader_edge_row_count().unwrap();
    let unchanged = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    let held_rows = work.reader_edge_row_count().unwrap() - before;
    assert!(
        held_rows < control_rows,
        "complete tokens must avoid the necessary default-token discovery"
    );
    assert!(unchanged.cards.is_empty() && unchanged.free_cards.is_empty());
    assert!(unchanged.receipt_metadata.is_none());
    assert_eq!(
        unchanged
            .held
            .receipt_items
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
}

#[tokio::test]
async fn receipt_identity_recovery_batches_all_incomplete_cards_once() {
    use std::collections::BTreeSet;

    for count in [1, 8] {
        let dir = tempfile::tempdir().unwrap();
        let work = work_on_disk(dir.path()).await;
        let settings = settings().await;
        let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let mut expected_cards = BTreeMap::new();
        let mut missing = Vec::new();
        for i in 0..count {
            let card = work
                .create_card(new_card(&format!("batch-{i}")), &columns)
                .await
                .unwrap();
            let entry = work
                .create(
                    comment(&format!("unrelated-name-{i}"), "discussion"),
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .unwrap();
            let question = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Question,
                        key: format!("separate-question-{i}"),
                        author: evan(),
                        body: "Which way?".into(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .unwrap();
            let answer = work.answer(&question, evan(), "This way.").await.unwrap();
            let expected = BTreeSet::from([
                card.id.to_string(),
                entry.id.to_string(),
                question.id.to_string(),
                answer.id.to_string(),
            ]);
            expected_cards.insert(
                card.id.to_string(),
                board_digest(expected.iter().map(|id| (id.as_str(), 0))),
            );
            missing.push(entry.id.to_string());
        }
        let mut calls = 0;
        let first = kanban_board_since_observed(
            &work,
            &settings,
            None,
            &KanbanBoardSinceRequest::default(),
            || calls += 1,
        )
        .await
        .unwrap();
        assert_eq!(calls, 1, "all newly hydrated cards share discovery");
        assert_eq!(first.held.receipt_cards, expected_cards);
        let request = KanbanBoardSinceRequest {
            since: first.at,
            store_id: Some(first.store_id.clone()),
            held: first.held.clone(),
        };
        for mode in 0..3 {
            let mut damaged = request.clone();
            match mode {
                0 => damaged.held = KanbanBoardHeld::default(),
                1 => {
                    for id in &missing {
                        damaged.held.receipt_items.remove(id);
                    }
                }
                _ => damaged.held.receipt_cards.clear(),
            }
            calls = 0;
            let recovered =
                kanban_board_since_observed(&work, &settings, None, &damaged, || calls += 1)
                    .await
                    .unwrap();
            assert_eq!(
                calls, 1,
                "{count} incomplete cards need one discovery, mode {mode}"
            );
            assert!(recovered.cards.is_empty() && recovered.free_cards.is_empty());
            assert_eq!(recovered.at, first.at);
            assert_eq!(recovered.held, first.held);
        }
        calls = 0;
        let unchanged =
            kanban_board_since_observed(&work, &settings, None, &request, || calls += 1)
                .await
                .unwrap();
        assert_eq!(calls, 0, "complete unchanged cards need no discovery");
        assert!(unchanged.cards.is_empty() && unchanged.free_cards.is_empty());
        assert!(unchanged.receipt_metadata.is_none());
        assert_eq!(unchanged.held, first.held);
    }
}

#[tokio::test]
async fn receipt_identity_recovery_discovers_only_the_incomplete_card() {
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_disk_with_file_read_diagnostics(dir.path()).await;
    let settings = settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let affected = work
        .create_card(new_card("affected"), &columns)
        .await
        .unwrap();
    let intact = work
        .create_card(new_card("intact"), &columns)
        .await
        .unwrap();
    let lost = work
        .create(
            comment("lost", "missing identity"),
            &[(WorkEdgeKind::On, affected.id.clone())],
        )
        .await
        .unwrap();
    let mut costs = Vec::new();
    for size in [8, 96] {
        for i in 0..size {
            work.create(
                comment(&format!("intact-{size}-{i}"), "unrelated discussion"),
                &[(WorkEdgeKind::On, intact.id.clone())],
            )
            .await
            .unwrap();
        }
        let first = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
            .await
            .unwrap();
        let mut request = KanbanBoardSinceRequest {
            since: first.at,
            store_id: Some(first.store_id),
            held: first.held.clone(),
        };
        // Compare full Edge materialization, not identity projection rows or SQL
        // scan work, so unrelated thread discovery cannot hide behind payload-free reads.
        let before = work.reader_edge_row_count().unwrap();
        let complete = kanban_board_since(&work, &settings, None, &request)
            .await
            .unwrap();
        let normal_rows = work.reader_edge_row_count().unwrap() - before;
        assert!(complete.receipt_metadata.is_none());
        assert!(
            request
                .held
                .receipt_items
                .remove(lost.id.as_str())
                .is_some()
        );
        let graph = work.high_water().await.unwrap();
        let rows = graph_rows(&work).await;
        let before = work.reader_edge_row_count().unwrap();
        let recovered = kanban_board_since(&work, &settings, None, &request)
            .await
            .unwrap();
        let recovery_rows = work.reader_edge_row_count().unwrap() - before;
        assert!(
            recovery_rows > normal_rows,
            "the missing identity requires discovery"
        );
        costs.push(recovery_rows - normal_rows);
        assert!(recovered.cards.is_empty() && recovered.free_cards.is_empty());
        assert_eq!(recovered.at, first.at);
        assert_eq!(recovered.held, first.held);
        assert_eq!(
            recovered
                .receipt_metadata
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            vec![lost.id.to_string()]
        );
        request.held = recovered.held;
        let before = work.reader_edge_row_count().unwrap();
        let unchanged = kanban_board_since(&work, &settings, None, &request)
            .await
            .unwrap();
        assert_eq!(work.reader_edge_row_count().unwrap() - before, normal_rows);
        assert!(unchanged.receipt_metadata.is_none());
        assert_eq!(work.high_water().await.unwrap(), graph);
        assert_eq!(graph_rows(&work).await, rows);
    }
    assert_eq!(
        costs[0], costs[1],
        "the intact card's growing discussion must not be rediscovered"
    );
}

#[tokio::test]
async fn receipt_sync_bounds_history_prunes_tokens_and_refreshes_new_items() {
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_disk_with_file_read_diagnostics(dir.path()).await;
    let settings = settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let card = work
        .create_card(new_card("held-receipts"), &columns)
        .await
        .unwrap();
    let mut addressed = comment("held-item", "held words");
    addressed.to = vec!["developer".into()];
    let item = work
        .create(addressed, &[(WorkEdgeKind::On, card.id.clone())])
        .await
        .unwrap();
    let first = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .unwrap();
    let held_len = first.held.receipt_items.len();
    let diagnostics = work.read_diagnostics().unwrap();
    diagnostics.enable(true);
    let mut request = KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id),
        held: first.held,
    };
    // A forged item is neither a selection nor a retained token entry.
    request
        .held
        .receipt_items
        .insert("hylla.work@main/card/forged".into(), "forged".into());
    let before = diagnostics.total(ReadEvent::MetadataReceipt);
    let unchanged = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert_eq!(diagnostics.total(ReadEvent::MetadataReceipt), before);
    assert!(unchanged.receipt_metadata.is_none());
    assert_eq!(unchanged.held.receipt_items.len(), held_len);
    request.held = unchanged.held;
    for i in 0..128 {
        let other = work
            .create_card(new_card(&format!("unrelated-{i}")), &columns)
            .await
            .unwrap();
        let mut message = comment(&format!("unrelated-item-{i}"), "unrelated words");
        message.to = vec!["developer".into()];
        let message = work
            .create(message, &[(WorkEdgeKind::On, other.id.clone())])
            .await
            .unwrap();
        crate::work_board::kanban_card_viewed(
            &work,
            &crate::work_board::CardViewedRequest {
                card_id: other.id.to_string(),
                item_ids: vec![message.id.to_string()],
            },
            &Author::new("developer").unwrap(),
        )
        .await
        .unwrap();
        let shown = work.node(&other.id).await.unwrap().uuid.to_string();
        kanban_card_archive(&work, &settings, other.id.as_str(), &shown, true, evan())
            .await
            .unwrap();
    }
    let before = diagnostics.total(ReadEvent::MetadataReceipt);
    let unrelated = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert_eq!(diagnostics.total(ReadEvent::MetadataReceipt), before);
    assert!(unrelated.receipt_metadata.is_none());
    assert_eq!(unrelated.held.receipt_items.len(), held_len);
    request.since = unrelated.at;
    request.held = unrelated.held;
    crate::work_board::kanban_card_viewed(
        &work,
        &crate::work_board::CardViewedRequest {
            card_id: card.id.to_string(),
            item_ids: vec![item.id.to_string()],
        },
        &Author::new("developer").unwrap(),
    )
    .await
    .unwrap();
    let before = diagnostics.total(ReadEvent::MetadataReceipt);
    let changed = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert_eq!(diagnostics.total(ReadEvent::MetadataReceipt) - before, 1);
    assert_eq!(changed.receipt_metadata.as_ref().unwrap().len(), 1);
    assert_eq!(
        changed.receipt_metadata.as_ref().unwrap()[item.id.as_str()][0].stage,
        "received"
    );
    assert!(serde_json::to_vec(&changed.receipt_metadata).unwrap().len() < 1024);
    assert_eq!(changed.held.receipt_items.len(), held_len);
    request.since = changed.at;
    request.held = changed.held;
    let revision = request.held.metadata_revision;
    let added = work
        .create(
            comment("new-held-item", "new words"),
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .unwrap();
    let new_item = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert_eq!(new_item.held.metadata_revision, revision);
    assert_eq!(new_item.receipt_metadata.as_ref().unwrap().len(), 1);
    assert!(new_item.receipt_metadata.as_ref().unwrap()[added.id.as_str()].is_empty());
    assert!(new_item.held.receipt_items.contains_key(item.id.as_str()));
    request.since = new_item.at;
    request.held = new_item.held;
    let shown = work.node(&card.id).await.unwrap().uuid.to_string();
    kanban_card_archive(&work, &settings, card.id.as_str(), &shown, true, evan())
        .await
        .unwrap();
    let removed = kanban_board_since(&work, &settings, None, &request)
        .await
        .unwrap();
    assert!(removed.held.receipt_items.is_empty());
    assert!(serde_json::to_vec(&removed.held).unwrap().len() < 2048);
}

#[tokio::test]
async fn fetching_a_card_never_acknowledges_the_persons_items() {
    let dir = tempfile::tempdir().expect("owned work fixture");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let mut declared = new_card("prefetch-is-not-viewed");
    declared.to = vec!["developer".to_owned()];
    let card = work
        .create_card(
            declared,
            &hylla_work::DeclaredColumns::new(["todo"]).unwrap(),
        )
        .await
        .expect("card");
    let mut addressed = comment("unviewed-comment", "Not shown to the person yet");
    addressed.to = vec!["developer".to_owned()];
    let entry = work
        .create(addressed, &[(WorkEdgeKind::On, card.id.clone())])
        .await
        .expect("comment");
    let items = [card.id.clone(), entry.id.clone()];
    let mark = work.high_water().await.expect("graph mark");
    let revision = work.metadata_revision().await.expect("metadata revision");
    for _ in 0..2 {
        crate::work_board::kanban_card_now(&work, &settings, card.id.as_str())
            .await
            .expect("whole card prefetch");
        kanban_card(&work, card.id.as_str())
            .await
            .expect("card read");
    }
    assert_eq!(work.high_water().await.expect("unchanged mark"), mark);
    assert_eq!(
        work.metadata_revision().await.expect("unchanged metadata"),
        revision
    );
    let receipts = work
        .receipts_of(&items)
        .await
        .expect("actual metadata rows");
    assert!(
        receipts.values().all(Vec::is_empty),
        "a fetch is not a view: {receipts:?}"
    );
}

#[tokio::test]
async fn viewed_items_are_atomic_addressed_current_metadata() {
    use crate::work_board::{CardViewedRequest, kanban_card_viewed};
    let dir = tempfile::tempdir().expect("owned fixture");
    let work = work_on_disk(dir.path()).await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let card = work.create_card(new_card("shown"), &columns).await.unwrap();
    let other = work
        .create_card(new_card("foreign"), &columns)
        .await
        .unwrap();
    let person = Author::new("developer").unwrap();
    let mut addressed = comment("shown-item", "exposed body");
    addressed.to = vec!["developer".into()];
    let item = work
        .create(addressed.clone(), &[(WorkEdgeKind::On, card.id.clone())])
        .await
        .unwrap();
    addressed.key = "foreign-item".into();
    let foreign = work
        .create(addressed, &[(WorkEdgeKind::On, other.id.clone())])
        .await
        .unwrap();
    let agent = work
        .create(
            comment("agent-only", "not addressed"),
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .unwrap();
    let mark = work.high_water().await.unwrap();
    let revision = work.metadata_revision().await.unwrap();
    let request = |ids: Vec<String>| CardViewedRequest {
        card_id: card.id.to_string(),
        item_ids: ids,
    };
    let mut errors = Vec::new();
    for offender in [
        foreign.id.to_string(),
        agent.id.to_string(),
        "hylla.work@main/comment/missing".into(),
        "another.artifact@main/comment/foreign".into(),
    ] {
        errors.push(
            kanban_card_viewed(
                &work,
                &request(vec![item.id.to_string(), offender]),
                &person,
            )
            .await
            .unwrap_err()
            .to_string(),
        );
        assert_eq!(work.metadata_revision().await.unwrap(), revision);
        assert!(
            work.receipts_of(std::slice::from_ref(&item.id))
                .await
                .unwrap()[&item.id]
                .is_empty()
        );
    }
    assert!(
        errors.windows(2).all(|pair| pair[0] == pair[1]),
        "sealed refusal: {errors:?}"
    );
    let wrong_card = CardViewedRequest {
        card_id: other.id.to_string(),
        item_ids: vec![item.id.to_string()],
    };
    assert!(
        kanban_card_viewed(&work, &wrong_card, &person)
            .await
            .is_err()
    );
    assert_eq!(work.metadata_revision().await.unwrap(), revision);
    let read = kanban_card_viewed(
        &work,
        &request(vec![item.id.to_string(), item.id.to_string()]),
        &person,
    )
    .await
    .unwrap();
    assert_eq!(read.received, vec![item.id.to_string()]);
    let first = work
        .receipts_of(std::slice::from_ref(&item.id))
        .await
        .unwrap()[&item.id][0]
        .clone();
    kanban_card_viewed(&work, &request(vec![item.id.to_string()]), &person)
        .await
        .unwrap();
    let second = work
        .receipts_of(std::slice::from_ref(&item.id))
        .await
        .unwrap()[&item.id][0]
        .clone();
    assert_eq!(first.at, second.at);
    assert_eq!(first.to, "developer");
    assert_eq!(first.stage, ReceiptStage::Received);
    assert_eq!(work.metadata_revision().await.unwrap(), revision + 1);
    assert_eq!(work.high_water().await.unwrap(), mark);
    let private_columns = hylla_work::DeclaredColumns::new(["drafts"]).unwrap();
    let mut private = new_card("person-private");
    private.column = "drafts".into();
    private.to = vec!["developer".into()];
    let private = work.create_card(private, &private_columns).await.unwrap();
    let own_private = CardViewedRequest {
        card_id: private.id.to_string(),
        item_ids: vec![private.id.to_string()],
    };
    kanban_card_viewed(&work, &own_private, &person)
        .await
        .expect("the trusted person sees private columns");
    assert!(
        serde_json::from_value::<CardViewedRequest>(serde_json::json!({
            "card_id": card.id, "item_ids": [item.id], "recipient": "orch", "stage": "delivered"
        }))
        .is_err()
    );
}

fn comment(key: &str, body: &str) -> NewWorkNode {
    NewWorkNode {
        kind: WorkNodeKind::Comment,
        key: key.to_owned(),
        author: Author::new("orch").unwrap(),
        body: body.to_owned(),
        to: Vec::new(),
    }
}

/// What a reader keeps: the board built from change sets alone.
#[derive(Debug, Default)]
struct Reader {
    since: i64,
    store_id: Option<String>,
    held: KanbanBoardHeld,
    free: BTreeMap<String, KanbanFreeCard>,
    runs_cards: BTreeMap<String, KanbanCard>,
    columns: Vec<KanbanColumn>,
    orders: BTreeMap<String, Vec<String>>,
    runs: Vec<KanbanRun>,
    recipients: Vec<String>,
    looks: KanbanBoardLooks,
    people: KanbanBoardPeople,
    archived_count: usize,
}

impl Reader {
    fn ask(&self) -> KanbanBoardSinceRequest {
        KanbanBoardSinceRequest {
            since: self.since,
            store_id: self.store_id.clone(),
            held: self.held.clone(),
        }
    }

    /// The digest of the cards this reader holds, as every reader computes it.
    fn digest(&self) -> String {
        board_digest(
            self.free
                .values()
                .map(|c| (c.id.as_str(), c.touched_seq))
                .chain(
                    self.runs_cards
                        .values()
                        .map(|c| (c.id.as_str(), c.touched_seq)),
                ),
        )
    }

    /// Applies an answer and says whether the copy now matches the desktop.
    fn apply(&mut self, changes: KanbanBoardChanges) -> bool {
        if changes.since == 0 {
            // Answered whole: what was held is dropped, never merged.
            *self = Reader::default();
        }
        assert_eq!(changes.since, self.since, "an answer to this reader's ask");
        for id in changes.removed.iter().chain(&changes.archived) {
            self.free.remove(id);
            self.runs_cards.remove(id);
        }
        for card in changes.free_cards {
            self.free.insert(card.id.clone(), card);
        }
        for card in changes.cards {
            self.runs_cards.insert(card.id.clone(), card);
        }
        if let Some(columns) = changes.columns {
            self.columns = columns;
        }
        self.orders.extend(changes.orders);
        if let Some(runs) = changes.runs {
            self.runs = runs;
        }
        if let Some(recipients) = changes.recipients_default {
            self.recipients = recipients;
        }
        if let Some(looks) = changes.looks {
            self.looks = looks;
        }
        if let Some(people) = changes.people {
            self.people = people;
        }
        self.archived_count = changes.archived_count;
        self.held = changes.held;
        self.since = changes.at;
        self.store_id = Some(changes.store_id);
        self.digest() == changes.ids_digest
    }

    /// The live board this reader shows, positions read off the orders.
    fn board(&self) -> KanbanBoard {
        let position = |column: &str, id: &str| {
            self.orders
                .get(column)
                .and_then(|ids| ids.iter().position(|o| o == id))
        };
        let mut free_cards: Vec<KanbanFreeCard> = self.free.values().cloned().collect();
        for card in &mut free_cards {
            card.position = position(&card.column, &card.id);
        }
        let mut cards: Vec<KanbanCard> = self.runs_cards.values().cloned().collect();
        for card in &mut cards {
            card.position = position(&card.column, &card.id);
        }
        cards.sort_by(|a, b| (&a.run_id, &a.step_key).cmp(&(&b.run_id, &b.step_key)));
        let columns = self
            .columns
            .iter()
            .cloned()
            .map(|mut c| {
                c.order = self.orders.get(&c.name).cloned().unwrap_or_default();
                c
            })
            .collect();
        KanbanBoard {
            columns,
            runs: self.runs.clone(),
            cards,
            free_cards,
            person: None,
            recipients_default: self.recipients.clone(),
            participants: self.people.participants.clone(),
            sessions: self.people.sessions.clone(),
            aliases: self.people.aliases.clone(),
            archived_cards: Vec::new(),
            archived_count: self.archived_count,
            archived_lane_shown: self.looks.archived_lane_shown,
            sub_cards_separate: self.looks.sub_cards_separate,
            card_kinds: self.looks.card_kinds.clone(),
            entry_labels: self.looks.entry_labels.clone(),
            colours: self.looks.colours.clone(),
        }
    }
}

/// The board read whole now, as a reader of changes holds it: texts withheld,
/// the Archived lane's cards left to their own read.
async fn whole_now(work: &WorkGraph, settings: &SettingsDb) -> KanbanBoard {
    let mut board = kanban_board(work, settings, None).await.expect("board");
    for card in &mut board.free_cards {
        withhold_free(card);
    }
    for card in &mut board.cards {
        withhold_run(card);
    }
    board.archived_cards = Vec::new();
    board
}

async fn sync(reader: &mut Reader, work: &WorkGraph, settings: &SettingsDb) -> KanbanBoardChanges {
    let changes = kanban_board_since(work, settings, None, &reader.ask())
        .await
        .expect("changes");
    assert!(reader.apply(changes.clone()), "the digests agree");
    assert_eq!(
        without_receipts(reader.board()),
        without_receipts(whole_now(work, settings).await),
        "the board built from changes is the board now"
    );
    changes
}

/// Receipts are left out of the comparison because a receipt never touches a
/// card, so a receipt alone sends nothing; receipts reach a reader by their
/// own route (card receipts-notices-out-of-graph-2026-11-05).
fn without_receipts(mut board: KanbanBoard) -> KanbanBoard {
    fn entries(entries: &mut [crate::dto::KanbanEntry]) {
        for entry in entries {
            entry.receipts.clear();
            entry.receipts_unavailable = false;
        }
    }
    fn questions(questions: &mut [crate::dto::KanbanQuestion]) {
        for question in questions {
            question.receipts.clear();
            question.receipts_unavailable = false;
            entries(&mut question.answers);
        }
    }
    for card in &mut board.free_cards {
        card.receipts.clear();
        card.receipts_unavailable = false;
        entries(&mut card.comments);
        entries(&mut card.outcomes);
        questions(&mut card.questions);
    }
    for card in &mut board.cards {
        entries(&mut card.comments);
        entries(&mut card.outcomes);
        questions(&mut card.questions);
    }
    board
}

fn ids(cards: &[KanbanFreeCard]) -> Vec<&str> {
    cards.iter().map(|c| c.id.as_str()).collect()
}

/// Every entry of a card's thread by id, as a person deleting it was shown.
async fn thread_ids(work: &WorkGraph, card: &str) -> Vec<String> {
    let read = kanban_card(work, card).await.expect("read");
    let card = read.free_card.expect("a free card");
    card.comments
        .iter()
        .chain(&card.outcomes)
        .map(|e| e.id.clone())
        .chain(card.questions.iter().map(|q| q.id.clone()))
        .collect()
}

/// Putting a card under another, or taking it out, sends the moved card
/// alone, carrying its parent: never the parent, whose own fields did not
/// change. Switching the sub-card view sends the looks and no card.
#[tokio::test]
async fn a_re_parent_sends_the_moved_card_alone_and_the_view_switch_its_looks() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let p = work.create_card(new_card("p"), &cols).await.unwrap();
    let c = work.create_card(new_card("c"), &cols).await.unwrap();
    let mut reader = Reader::default();
    sync(&mut reader, &work, &settings).await;

    let attached = crate::board_control::kanban_card_reparent(
        &work,
        &settings,
        crate::dto::CardReparentRequest {
            card_id: c.id.as_str().to_owned(),
            card_version: c.uuid.to_string(),
            parent_id: Some(p.id.as_str().to_owned()),
        },
        evan(),
    )
    .await
    .expect("attach");
    let changes = sync(&mut reader, &work, &settings).await;
    assert_eq!(ids(&changes.free_cards), [c.id.as_str()]);
    assert_eq!(changes.free_cards[0].parent.as_deref(), Some(p.id.as_str()));
    assert!(changes.looks.is_none());

    crate::board_control::kanban_card_reparent(
        &work,
        &settings,
        crate::dto::CardReparentRequest {
            card_id: c.id.as_str().to_owned(),
            card_version: attached.version,
            parent_id: None,
        },
        evan(),
    )
    .await
    .expect("detach");
    let changes = sync(&mut reader, &work, &settings).await;
    assert_eq!(ids(&changes.free_cards), [c.id.as_str()]);
    assert_eq!(changes.free_cards[0].parent, None);

    for separate in [true, false] {
        crate::board_control::board_sub_cards_set(
            &settings,
            crate::dto::SubCardsRequest { separate },
        )
        .await
        .expect("switch");
        let changes = sync(&mut reader, &work, &settings).await;
        assert!(changes.free_cards.is_empty());
        assert_eq!(
            changes.looks.map(|l| l.sub_cards_separate),
            Some(separate),
            "the switch rides the looks"
        );
    }
}

/// Every kind of change after a sync point arrives, and only it: a card no
/// change touched is never in the answer, a declaration the reader holds is
/// never resent, and the board built from the answers is always the board
/// read whole.
#[tokio::test]
async fn only_what_changed_since_arrives_and_rebuilds_the_board() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    // The person's own card: only a card's maker edits its words.
    let a = work
        .create_card(
            hylla_work::NewCard {
                author: evan(),
                ..new_card("a")
            },
            &cols,
        )
        .await
        .unwrap();
    let b = work.create_card(new_card("b"), &cols).await.unwrap();
    let c = work.create_card(new_card("c"), &cols).await.unwrap();
    let said = work
        .create(
            comment("c-1", "first words"),
            &[(WorkEdgeKind::On, c.id.clone())],
        )
        .await
        .unwrap();

    let mut reader = Reader::default();
    let first = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        ids(&first.free_cards),
        [a.id.as_str(), b.id.as_str(), c.id.as_str()]
    );
    let c_first = first
        .free_cards
        .iter()
        .find(|x| x.id == c.id.as_str())
        .unwrap();
    assert!(!c_first.thread_held);
    assert_eq!(
        c_first
            .comments
            .iter()
            .map(|e| (e.id.as_str(), e.body.as_str()))
            .collect::<Vec<_>>(),
        [(said.id.as_str(), "")],
        "the comment is there, its text is not"
    );
    assert!(first.columns.is_some() && first.looks.is_some() && first.runs.is_some());
    assert!(first.removed.is_empty());

    // Nothing written: nothing comes, not even a declaration.
    let quiet = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        (
            quiet.free_cards.len(),
            quiet.cards.len(),
            quiet.removed.len(),
            quiet.archived.len(),
            quiet.columns.is_none(),
            quiet.orders.len(),
            quiet.runs.is_none(),
            quiet.recipients_default.is_none(),
            quiet.looks.is_none(),
            quiet.people.is_none(),
        ),
        (0, 0, 0, 0, true, 0, true, true, true, true)
    );

    // An edit: that card alone.
    // The version the reader was shown, as the phone sends it with a change.
    fn shown(reader: &Reader, id: &str) -> String {
        reader.free[id].version.clone()
    }
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut c = hylla_config::Cascade::new();
        c.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"),
        );
        c
    })
    .unwrap();
    crate::board_control::kanban_card_edit(
        &work,
        &settings,
        &limits,
        CardEditRequest {
            card_id: a.id.as_str().to_owned(),
            card_version: shown(&reader, a.id.as_str()),
            title: Some("a, retitled".into()),
            body: None,
            links: None,
            to: None,
            editors: None,
        },
        evan(),
    )
    .await
    .expect("edit");
    let edited = sync(&mut reader, &work, &settings).await;
    assert_eq!(ids(&edited.free_cards), [a.id.as_str()]);

    // A move: that card, and the orders of the two columns it changed.
    kanban_card_move(
        &work,
        &settings,
        b.id.as_str(),
        &shown(&reader, b.id.as_str()),
        "done",
        None,
        evan(),
    )
    .await
    .expect("move");
    let moved = sync(&mut reader, &work, &settings).await;
    assert_eq!(ids(&moved.free_cards), [b.id.as_str()]);
    assert_eq!(
        moved.orders.keys().map(String::as_str).collect::<Vec<_>>(),
        ["done", "todo"]
    );
    assert!(moved.columns.is_none(), "a move never resends the columns");

    // A comment sends its card; a receipt on it sends nothing, because reading
    // a card never touches it.
    work.create(
        comment("c-2", "more words"),
        &[(WorkEdgeKind::On, c.id.clone())],
    )
    .await
    .unwrap();
    let commented = sync(&mut reader, &work, &settings).await;
    assert_eq!(ids(&commented.free_cards), [c.id.as_str()]);
    work.record_receipt(&said.id, &evan(), ReceiptStage::Delivered)
        .await
        .unwrap();
    let received = sync(&mut reader, &work, &settings).await;
    assert!(
        received.free_cards.is_empty(),
        "a receipt never touches a card: {:?}",
        ids(&received.free_cards)
    );

    // Archive, then restore: off the board by id, back whole.
    kanban_card_archive(
        &work,
        &settings,
        a.id.as_str(),
        &shown(&reader, a.id.as_str()),
        true,
        evan(),
    )
    .await
    .expect("archive");
    let archived = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        (
            archived.archived.clone(),
            archived.free_cards.len(),
            archived.archived_count
        ),
        (vec![a.id.as_str().to_owned()], 0, 1)
    );
    let now = work.node(&a.id).await.unwrap().uuid.to_string();
    kanban_card_archive(&work, &settings, a.id.as_str(), &now, false, evan())
        .await
        .expect("restore");
    let restored = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        (ids(&restored.free_cards), restored.archived_count),
        (vec![a.id.as_str()], 0)
    );

    // A delete: by id, gone.
    let b_now = work.node(&b.id).await.unwrap().uuid.to_string();
    kanban_card_delete(
        &work,
        b.id.as_str(),
        &b_now,
        &thread_ids(&work, b.id.as_str()).await,
    )
    .await
    .expect("delete");
    let deleted = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        (deleted.removed.clone(), deleted.free_cards.len()),
        (vec![b.id.as_str().to_owned()], 0)
    );

    // A declaration change: that declaration alone.
    settings.board_archived_lane_set(true).await.unwrap();
    let looked = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        (
            looked.looks.as_ref().map(|l| l.archived_lane_shown),
            looked.free_cards.len(),
            looked.columns.is_none()
        ),
        (Some(true), 0, true)
    );

    // A session joining the board: who the pickers offer, and nothing else.
    settings.seed_default_board_sessions().await.unwrap();
    settings
        .board_identity_bind("planner", "u-planner")
        .await
        .expect("bind");
    let joined = sync(&mut reader, &work, &settings).await;
    assert_eq!(
        (
            joined.people.as_ref().map(|p| p.sessions.clone()),
            joined.looks.is_none(),
            joined.free_cards.len(),
        ),
        (Some(vec!["planner".to_owned()]), true, 0)
    );
    assert!(
        reader.board().participants.contains(&"planner".to_owned()),
        "the reader's pickers offer the new session"
    );
    let still = sync(&mut reader, &work, &settings).await;
    assert!(still.people.is_none(), "a held list is never resent");
}

/// A write that lands while the changes are being read is above the write
/// the read is pinned at, so it is not half in this answer and arrives,
/// whole, in the next.
#[tokio::test]
async fn a_write_landing_during_the_read_arrives_on_the_next_ask() {
    let dir = tempfile::tempdir().expect("dir");
    let (work, spy) = crate::work_board::scale::counted_work(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let early = work.create_card(new_card("early"), &cols).await.unwrap();
    let mut reader = Reader::default();
    sync(&mut reader, &work, &settings).await;

    // The awaited hook keeps the other handle's commit above the request's
    // captured high-water pin and before any response hydration.
    let pinned_at = reader.since;
    let writer = work_on_disk(dir.path()).await;
    let (landed, mut committed) = tokio::sync::oneshot::channel();
    let mut pin_receipt = spy.after_next_high_water(Box::pin(async move {
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
        let card = writer.create_card(new_card("racing"), &cols).await.unwrap();
        assert!(
            landed.send(card).is_ok(),
            "the reader awaits the committed card"
        );
    }));
    let during = kanban_board_since(&work, &settings, None, &reader.ask())
        .await
        .expect("changes");
    let captured = pin_receipt
        .try_recv()
        .expect("the ask reached Storage::high_water and captured its pin");
    assert_eq!(write_number(captured), pinned_at);
    let racing = committed
        .try_recv()
        .expect("the write landed during this ask");
    let current = work.node(&racing.id).await.expect("committed card at HEAD");
    assert_eq!(current.uuid, racing.uuid);
    assert_eq!(current.body, racing.body);
    let landed_at = write_number(work.high_water().await.expect("committed write"));
    assert!(
        landed_at > pinned_at,
        "the writer landed above the read pin"
    );
    assert_eq!(during.at, pinned_at);
    assert_eq!(during.since, pinned_at);
    assert!(
        during.free_cards.is_empty(),
        "{:?}",
        ids(&during.free_cards)
    );
    assert!(
        reader.apply(during),
        "the pinned answer is whole at its own write"
    );
    let after = sync(&mut reader, &work, &settings).await;
    assert_eq!(after.since, pinned_at);
    assert_eq!(after.at, landed_at);
    assert_eq!(ids(&after.free_cards), [racing.id.as_str()]);
    assert_eq!(after.free_cards[0].version, racing.uuid.to_string());
    assert_eq!(after.free_cards[0].touched_seq, landed_at);
    assert_eq!(
        after
            .free_cards
            .iter()
            .map(|c| c.title.as_str())
            .collect::<Vec<_>>(),
        ["racing"]
    );
}

/// The light list carries no thread text; opening the card reads it whole,
/// texts and all, and an archived card still reads, flagged.
#[tokio::test]
async fn the_list_is_light_and_opening_a_card_reads_its_thread_whole() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let card = work.create_card(new_card("t"), &cols).await.unwrap();
    let one = work
        .create(
            comment("t-1", "one"),
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .unwrap();

    let mut reader = Reader::default();
    let first = sync(&mut reader, &work, &settings).await;
    let listed = &first.free_cards[0];
    assert_eq!(
        (listed.thread_held, listed.comments[0].body.as_str()),
        (false, "")
    );
    let opened = kanban_card(&work, card.id.as_str()).await.expect("read");
    let held = opened.free_card.expect("the card");
    assert_eq!(
        (
            held.thread_held,
            held.comments[0].id.as_str(),
            held.comments[0].body.as_str()
        ),
        (true, one.id.as_str(), "one")
    );

    let shown = work.node(&card.id).await.unwrap().uuid.to_string();
    kanban_card_archive(&work, &settings, card.id.as_str(), &shown, true, evan())
        .await
        .expect("archive");
    let archived = kanban_card(&work, card.id.as_str()).await.expect("read");
    assert!(archived.free_card.as_ref().is_some_and(|c| c.archived));
}

/// A link rides the board copy as data beside the text, and the file it
/// names never does: the light list carries each entry's links, and not one
/// byte of the linked file.
#[tokio::test]
async fn links_ride_the_board_copy_and_the_linked_bytes_never_do() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    settings
        .seed_default_attachment_limits()
        .await
        .expect("limits");
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let card = work.create_card(new_card("t"), &cols).await.unwrap();
    let folder = std::fs::canonicalize(dir.path())
        .expect("canonical")
        .join("notes");
    std::fs::create_dir(&folder).expect("folder");
    const PAYLOAD: &str = "linked-bytes-7d1e0c55\n";
    let file = folder.join("notes.md");
    std::fs::write(&file, PAYLOAD.repeat(4)).expect("notes");
    let pinned = hylla_work::pin_file(
        &work,
        &settings,
        folder.to_str().expect("utf8"),
        file.to_str().expect("utf8"),
        Some(hylla_work::LineRange::new(2, 3).expect("range")),
        None,
    )
    .await
    .expect("pinned by its bytes");
    let (said, added) = work
        .entry_with_links(
            comment("t-1", "see [two lines](./ref/r1)"),
            &card.id,
            Vec::new(),
            hylla_work::EntryMeta::default(),
            hylla_work::ItemLinks {
                links: vec![hylla_work::NewLink {
                    key: "r1".into(),
                    target: hylla_work::NewLinkTarget::File {
                        pinned: Box::new(pinned),
                        lines: Some(hylla_work::LineRange::new(2, 3).expect("range")),
                    },
                }],
                names: hylla_settings::BoardNames::default(),
            },
        )
        .await
        .expect("a comment with a link");

    let mut reader = Reader::default();
    let first = sync(&mut reader, &work, &settings).await;
    let listed = &first.free_cards[0].comments[0];
    assert_eq!(listed.id, said.id.as_str());
    assert_eq!(
        listed.links,
        vec![crate::dto::KanbanLink {
            key: "r1".into(),
            target: crate::dto::KanbanLinkTarget::File {
                attachment_id: added[0].id.as_str().to_owned(),
                lines: Some(crate::dto::LinkLines { start: 2, end: 3 }),
            },
        }],
        "the link rides the light list"
    );
    let wire = serde_json::to_string(&first).expect("json");
    assert!(
        !wire.contains(PAYLOAD.trim_end()),
        "no byte of the linked file is in the board copy"
    );
}

/// A reader that missed writes while away comes back to exactly the board
/// now: a delete and an archive made while the Archived lane is hidden both
/// arrive, the digests agree, and a copy that drifted is caught by the digest
/// rather than trusted. A copy from another store, or from ahead of this
/// store's latest write, is answered whole.
#[tokio::test]
async fn a_reader_coming_back_reconciles_and_a_drifted_copy_is_caught() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let mut made = Vec::new();
    for key in ["k1", "k2", "k3", "k4"] {
        made.push(work.create_card(new_card(key), &cols).await.unwrap());
    }
    let mut reader = Reader::default();
    sync(&mut reader, &work, &settings).await;
    let away_at = reader.since;

    // Away: a delete, an archive with the lane hidden, an edit, a new card.
    let now = |id: &hylla_model::NodeId| {
        let work = &work;
        let id = id.clone();
        async move { work.node(&id).await.unwrap().uuid.to_string() }
    };
    kanban_card_delete(
        &work,
        made[0].id.as_str(),
        &now(&made[0].id).await,
        &thread_ids(&work, made[0].id.as_str()).await,
    )
    .await
    .expect("delete");
    assert!(!settings.board_archived_lane().await.unwrap().shown);
    kanban_card_archive(
        &work,
        &settings,
        made[1].id.as_str(),
        &now(&made[1].id).await,
        true,
        evan(),
    )
    .await
    .expect("archive");
    work.create(
        comment("k3-c", "while away"),
        &[(WorkEdgeKind::On, made[2].id.clone())],
    )
    .await
    .unwrap();
    work.create_card(new_card("k5"), &cols).await.unwrap();

    let back = sync(&mut reader, &work, &settings).await;
    assert_eq!(back.since, away_at, "a delta, not a reload");
    assert_eq!(back.removed, vec![made[0].id.as_str().to_owned()]);
    assert_eq!(back.archived, vec![made[1].id.as_str().to_owned()]);
    assert_eq!(back.open_count, 3);

    // Positive control on the digest: one cached seq off by one is caught.
    let drifted = reader.free.keys().next().cloned().expect("a card");
    reader.free.get_mut(&drifted).expect("held").touched_seq -= 1;
    let quiet = kanban_board_since(&work, &settings, None, &reader.ask())
        .await
        .expect("changes");
    assert!(!reader.apply(quiet), "a drifted copy never matches");
    // What a reader does on a mismatch: read whole, and match again.
    reader.since = 0;
    sync(&mut reader, &work, &settings).await;

    // Another store's copy, and a copy from ahead of this store, read whole.
    for ask in [
        KanbanBoardSinceRequest {
            store_id: Some("another-store".into()),
            ..reader.ask()
        },
        KanbanBoardSinceRequest {
            since: reader.since + 1000,
            ..reader.ask()
        },
    ] {
        let whole = kanban_board_since(&work, &settings, None, &ask)
            .await
            .expect("whole");
        assert_eq!(
            (whole.since, whole.free_cards.len(), whole.columns.is_some()),
            (0, 3, true),
            "{ask:?}"
        );
    }
    assert!(matches!(
        kanban_board_since(
            &work,
            &settings,
            None,
            &KanbanBoardSinceRequest {
                since: -1,
                ..reader.ask()
            }
        )
        .await,
        Err(KanbanBoardError::BadSince { since: -1 })
    ));
}

/// The digest every reader computes, pinned so the TypeScript reader
/// (`app/src/lib/boardSync.test.ts`) is held to the same bytes.
#[test]
fn the_board_digest_is_pinned_and_order_free() {
    assert_eq!(board_digest([]), "cbf29ce484222325");
    let pinned = board_digest([("work:card/b", 7), ("work:card/a", 12)]);
    assert_eq!(
        pinned,
        board_digest([("work:card/a", 12), ("work:card/b", 7)])
    );
    assert_eq!(pinned, "839b32a2c69d4898");
    assert_ne!(
        pinned,
        board_digest([("work:card/a", 12), ("work:card/b", 8)])
    );
}

/// Where the app's test desktop is held to the real one: one real board read
/// whole (`kanban_board`) beside the real first changes answer for it
/// (`kanban_board_since` from 0). `app/src/lib/boardSync.test.ts` feeds the
/// board to the test desktop's `wholeChanges` and requires this answer back,
/// so the stand-in the kanban specs rest on cannot drift from the desktop.
fn board_sync_vectors() -> String {
    hylla_config::source_root::test_workspace_root()
        .expect("runtime workspace")
        .join("app/src/lib/board-sync-vectors.json")
        .to_str()
        .expect("UTF-8 workspace")
        .to_owned()
}

/// Every uuid and timestamp in `value` replaced by a stable name in order of
/// first sight, so two runs over the same writes print the same bytes.
fn steady(value: &mut serde_json::Value, names: &mut BTreeMap<String, String>) {
    fn is_uuid(s: &[u8]) -> bool {
        s.len() == 36
            && s.iter().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    *b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    }
    fn is_time(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() >= 20 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && s.ends_with('Z')
    }
    fn name(raw: &str, names: &mut BTreeMap<String, String>, kind: &str) -> String {
        let n = names.len();
        names
            .entry(raw.to_owned())
            .or_insert_with(|| format!("{kind}-{n}"))
            .clone()
    }
    match value {
        serde_json::Value::String(s) => {
            if is_time(s) {
                *s = name(s, names, "time");
                return;
            }
            let mut out = String::new();
            let mut rest = s.as_str();
            while rest.len() >= 36 {
                match (0..=rest.len() - 36).find(|&i| {
                    rest.is_char_boundary(i)
                        && rest.is_char_boundary(i + 36)
                        && is_uuid(&rest.as_bytes()[i..i + 36])
                }) {
                    Some(i) => {
                        out.push_str(&rest[..i]);
                        out.push_str(&name(&rest[i..i + 36], names, "uuid"));
                        rest = &rest[i + 36..];
                    }
                    None => break,
                }
            }
            out.push_str(rest);
            *s = out;
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| steady(v, names)),
        serde_json::Value::Object(map) => map.values_mut().for_each(|v| steady(v, names)),
        _ => {}
    }
}

/// The real desktop's whole board and its first changes answer, written once
/// as vectors for the app's test desktop to be held to. A drift fails here
/// with the bytes the desktop answers now; `HYLLA_BOARD_SYNC_BLESS=1`
/// rewrites the file after a change the app's side has been brought to.
#[tokio::test]
async fn the_test_desktops_whole_answer_is_held_to_the_real_one() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let orch = || Author::new("orch").unwrap();
    let first = work.create_card(new_card("v-first"), &cols).await.unwrap();
    work.create(
        comment("v-first-c", "a comment"),
        &[(WorkEdgeKind::On, first.id.clone())],
    )
    .await
    .unwrap();
    let asked = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "v-first-q".into(),
                author: orch(),
                body: "Which way?".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, first.id.clone())],
        )
        .await
        .unwrap();
    work.answer(&asked, evan(), "This way.").await.unwrap();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Outcome,
            key: "v-first-o".into(),
            author: orch(),
            body: "Done.".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, first.id.clone())],
    )
    .await
    .unwrap();
    let moved = work.create_card(new_card("v-moved"), &cols).await.unwrap();
    work.move_card(&moved, orch(), "done", &cols).await.unwrap();
    // A sub-card, so the vectors hold a card's parent.
    let child = work.create_card(new_card("v-child"), &cols).await.unwrap();
    work.reparent_card(
        &child,
        Some(&first.id),
        hylla_work::ChangeLine {
            author: evan(),
            // The store writes the line's text and change itself.
            body: String::new(),
            change: hylla_work::BoardChange::Pinned,
            to: Vec::new(),
        },
    )
    .await
    .unwrap();
    let gone = work
        .create_card(new_card("v-archived"), &cols)
        .await
        .unwrap();
    work.archive_card(&gone, evan()).await.unwrap();
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "v-run".into(),
                author: orch(),
                body: "wf-vectors".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .unwrap();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Card,
            key: "v-run:step%3A0".into(),
            author: orch(),
            body: "todo".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::StepOf, run.id.clone())],
    )
    .await
    .unwrap();

    let board = kanban_board(&work, &settings, None).await.expect("board");
    let changes = kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .expect("changes");
    assert!(!changes.free_cards.is_empty() && !changes.cards.is_empty());
    let mut both = serde_json::json!({ "board": board, "changes": changes });
    // Receipt map keys contain random identities too; normalize them against
    // the canonical card entries without changing the naming of card values.
    let receipt_metadata = both["changes"]["receipt_metadata"].take();
    let receipt_items = both["changes"]["held"]["receipt_items"].take();
    let mut receipt_cards = both["changes"]["held"]["receipt_cards"].take();
    for half in ["free_cards", "cards"] {
        for card in both["changes"][half].as_array().unwrap() {
            let id = card["id"].as_str().unwrap();
            let mut ids = BTreeSet::from([id]);
            for field in ["comments", "outcomes", "questions"] {
                for item in card[field].as_array().unwrap() {
                    ids.insert(item["id"].as_str().unwrap());
                    if let Some(answers) = item.get("answers").and_then(|v| v.as_array()) {
                        ids.extend(answers.iter().map(|answer| answer["id"].as_str().unwrap()));
                    }
                }
            }
            assert_eq!(
                receipt_cards[id],
                board_digest(ids.into_iter().map(|id| (id, 0)))
            );
            receipt_cards[id] = serde_json::Value::String(format!("identities:{id}"));
        }
    }
    let mut names = BTreeMap::new();
    steady(&mut both, &mut names);
    let mut normalize_keys = |map: serde_json::Value| {
        let mut normalized = serde_json::Map::new();
        for (id, rows) in map.as_object().expect("receipt map") {
            let mut id = serde_json::Value::String(id.clone());
            steady(&mut id, &mut names);
            normalized.insert(id.as_str().unwrap().to_owned(), rows.clone());
        }
        serde_json::Value::Object(normalized)
    };
    both["changes"]["receipt_metadata"] = normalize_keys(receipt_metadata);
    both["changes"]["held"]["receipt_items"] = normalize_keys(receipt_items);
    both["changes"]["held"]["receipt_cards"] = normalize_keys(receipt_cards);
    // The digest over the steady ids, so the vectors hold one board, not two;
    // the digest's own bytes are pinned on both sides on their own.
    let pairs: Vec<(String, i64)> = ["free_cards", "cards"]
        .iter()
        .flat_map(|half| {
            both["changes"][half]
                .as_array()
                .expect("cards")
                .iter()
                .map(|c| {
                    (
                        c["id"].as_str().expect("id").to_owned(),
                        c["touched_seq"].as_i64().expect("seq"),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    both["changes"]["ids_digest"] =
        serde_json::Value::String(board_digest(pairs.iter().map(|(id, s)| (id.as_str(), *s))));
    let now = format!(
        "{}\n",
        serde_json::to_string_pretty(&both).expect("vectors print")
    );
    let board_sync_vectors = board_sync_vectors();
    if std::env::var_os("HYLLA_BOARD_SYNC_BLESS").is_some() {
        std::fs::write(&board_sync_vectors, &now).expect("write vectors");
        return;
    }
    let held = std::fs::read_to_string(&board_sync_vectors).unwrap_or_else(|e| {
        panic!("{board_sync_vectors}: {e} (write with HYLLA_BOARD_SYNC_BLESS=1)")
    });
    assert_eq!(
        held, now,
        "the desktop's board answers drifted from {board_sync_vectors}: bring the app's test \
         desktop (`boardSync.test-support.ts`) to the new answer, then rewrite the file with \
         HYLLA_BOARD_SYNC_BLESS=1"
    );
}

/// THE NUMBERS for the light list at the developer's own board's shape
/// (1006 cards on it, about eight comments each, card texts of a page or so,
/// read 2026-10-12): what the first changes answer weighs beside the board
/// read whole, and how many parts of the shipped part size it takes. The list
/// keeps every entry's id, author, files and receipts, which the board's
/// unseen marks, notices, recipients and links read, so its size grows with
/// thread length; this measures by how much.
///
/// A quarter of the cards are written, each alike, so the run stays inside
/// the test time bound on a loaded machine; every size here is linear in the
/// card count, and the line printed scales each to the whole board.
#[tokio::test(flavor = "multi_thread")]
async fn the_light_list_at_a_working_boards_size() {
    const BOARD: usize = 1006;
    const CARDS: usize = BOARD / 4;
    const COMMENTS: usize = 8;
    let part_bytes = hylla_settings::shipped_phone_link()
        .expect("shipped phone link")
        .tuning
        .reply_part_bytes;
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let card_text = "A card's text as the orchestrator writes one: what changed, what \
                     is next, and a question or two. "
        .repeat(16);
    let comment_text = "A comment of a few lines, as the agents leave them on a card. ".repeat(10);
    for n in 0..CARDS {
        let card = work
            .create_card(
                hylla_work::NewCard {
                    body: card_text.clone(),
                    ..new_card(&format!("w-{n}"))
                },
                &cols,
            )
            .await
            .unwrap();
        for c in 0..COMMENTS {
            work.create(
                comment(&format!("w-{n}-{c}"), &comment_text),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        }
    }
    let whole = serde_json::to_vec(&kanban_board(&work, &settings, None).await.unwrap())
        .unwrap()
        .len();
    let mut changes =
        kanban_board_since(&work, &settings, None, &KanbanBoardSinceRequest::default())
            .await
            .unwrap();
    let size = |c: &KanbanBoardChanges| serde_json::to_vec(c).unwrap().len();
    let light = size(&changes);
    // What the list would weigh without each card's own text, and then
    // without its thread's entries too: the two lighter shapes on offer.
    for card in &mut changes.free_cards {
        card.body.clear();
    }
    let no_text = size(&changes);
    for card in &mut changes.free_cards {
        card.comments.clear();
        card.questions.clear();
        card.outcomes.clear();
    }
    let no_entries = size(&changes);
    let part = usize::try_from(part_bytes).unwrap();
    let board = |bytes: usize| bytes * BOARD / CARDS;
    eprintln!(
        "LIGHT_LIST measured_cards={CARDS} scaled_to={BOARD} comments_each={COMMENTS} \
         whole_bytes={} light_bytes={} per_card_light={} parts_at_{part}={} \
         without_card_text={} without_card_text_or_entries={}",
        board(whole),
        board(light),
        light / CARDS,
        board(light).div_ceil(part),
        board(no_text),
        board(no_entries),
    );
    assert!(
        light < whole,
        "the list is lighter than the board read whole"
    );
}

/// An archived card whose settings request `settings.db` has decided, while
/// the board's rows still ask, reads decided in the Archived lane as on the
/// board: the outcome as its body, the decided column, the request answered.
/// The card's own rows are untouched.
#[tokio::test]
async fn the_archived_lane_shows_a_decision_settings_db_holds() {
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let columns = hylla_work::board_columns(&settings).await.expect("columns");
    let waiting = columns
        .list()
        .iter()
        .find(|c| c.needs_human)
        .expect("a column asks the person")
        .name
        .clone();
    let done = hylla_work::settings_request::decided_column(&settings)
        .await
        .expect("declared");
    let card = work
        .create_card(
            hylla_work::NewCard {
                key: "archived-ask".into(),
                author: Author::new("orch").unwrap(),
                title: "Change setting: Probe".into(),
                column: waiting.clone(),
                body: "orch asks to change settings.".into(),
                to: Vec::new(),
            },
            &columns.declared().expect("declared"),
        )
        .await
        .expect("card");
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.archived", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"),
        );
        cascade
    })
    .expect("limits");
    let question = work
        .ask_settings(
            &card.id,
            hylla_work::NewQuestion {
                key: "archived-ask".into(),
                author: Author::new("orch").unwrap(),
                title: "Approve changing Probe?".into(),
                body: "One setting.".into(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            hylla_work::AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits,
        )
        .await
        .expect("ask");
    let shown = work.node(&card.id).await.unwrap().uuid.to_string();
    kanban_card_archive(&work, &settings, card.id.as_str(), &shown, true, evan())
        .await
        .expect("archive");
    let page = kanban_archived_page(&work, &settings, None, usize::MAX)
        .await
        .expect("page");
    assert_eq!(page.cards[0].column, waiting, "asks before deciding");

    settings
        .settings_request_decide(
            question.id.as_str(),
            hylla_settings::SettingsDecision::Approve,
            &changes,
        )
        .await
        .expect("record only");
    let rows_before = work.history(&card.id).await.expect("history");
    let page = kanban_archived_page(&work, &settings, None, usize::MAX)
        .await
        .expect("page");
    assert_eq!(page.cards.len(), 1);
    let decided = &page.cards[0];
    assert_eq!(decided.id, card.id.as_str());
    assert!(decided.archived);
    assert_eq!(
        decided.column, done,
        "in the column its answer will leave it"
    );
    assert_eq!(decided.body, "Approved: 1 change applied.");
    assert_eq!(decided.position, None, "an archived card has no place");
    assert_eq!(
        work.history(&card.id).await.expect("history"),
        rows_before,
        "the record is the rows; reading wrote nothing"
    );
}

#[tokio::test]
async fn opening_a_card_keeps_other_cards_decision_moves_in_its_order() {
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_disk(dir.path()).await;
    let settings = SettingsDb::open_in_memory().await.unwrap();
    let columns = hylla_work::board_columns(&settings).await.unwrap();
    let declared = columns.declared().unwrap();
    let waiting = columns
        .list()
        .iter()
        .find(|c| c.needs_human)
        .unwrap()
        .name
        .clone();
    let done = hylla_work::settings_request::decided_column(&settings)
        .await
        .unwrap();
    let mut existing = new_card("existing-done");
    existing.column = done;
    let existing = work.create_card(existing, &declared).await.unwrap();
    let mut asking = new_card("decision-ahead");
    asking.column = waiting;
    let asking = work.create_card(asking, &declared).await.unwrap();
    let copy = settings.scratch_copy().await.unwrap();
    copy.db()
        .setting_set("probe.open-order", &serde_json::json!(true))
        .await
        .unwrap();
    let changes = copy.changes().await.unwrap();
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
    let limits = hylla_work::WorkLimits::resolve(&cascade).unwrap();
    let question = work
        .ask_settings(
            &asking.id,
            hylla_work::NewQuestion {
                key: "decision-ahead".into(),
                author: Author::new("orch").unwrap(),
                title: "Approve?".into(),
                body: "One setting.".into(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            hylla_work::AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits,
        )
        .await
        .unwrap();
    let before = crate::work_board::kanban_card_now(&work, &settings, existing.id.as_str())
        .await
        .unwrap();
    assert_eq!(before.free_card.unwrap().position, Some(0));
    settings
        .settings_request_decide(
            question.id.as_str(),
            hylla_settings::SettingsDecision::Approve,
            &changes,
        )
        .await
        .unwrap();
    let pin = work.high_water().await.unwrap();
    let board = kanban_board(&work, &settings, None).await.unwrap();
    let expected = board
        .free_cards
        .iter()
        .find(|c| c.id == existing.id.as_str())
        .unwrap();
    assert_eq!(
        expected.position,
        Some(1),
        "the incoming decision moves ahead of this card"
    );
    let opened = crate::work_board::kanban_card_now(&work, &settings, existing.id.as_str())
        .await
        .unwrap();
    assert_eq!(
        opened.free_card.as_ref(),
        Some(expected),
        "opening must keep the board's global decision order"
    );
    assert_eq!(work.high_water().await.unwrap(), pin, "reads do not write");
    let opened_asking = crate::work_board::kanban_card_now(&work, &settings, asking.id.as_str())
        .await
        .unwrap();
    assert_eq!(
        opened_asking.free_card.as_ref(),
        board.free_cards.iter().find(|c| c.id == asking.id.as_str())
    );
    hylla_work::Board::new(&work, &settings)
        .pin(&work.node(&existing.id).await.unwrap(), &evan(), true)
        .await
        .unwrap();
    let pinned_board = kanban_board(&work, &settings, None).await.unwrap();
    let pinned_open = crate::work_board::kanban_card_now(&work, &settings, existing.id.as_str())
        .await
        .unwrap();
    let pinned_expected = pinned_board
        .free_cards
        .iter()
        .find(|c| c.id == existing.id.as_str())
        .unwrap();
    assert!(pinned_expected.pinned);
    assert_eq!(pinned_expected.position, Some(0));
    assert_eq!(pinned_open.free_card.as_ref(), Some(pinned_expected));
    hylla_work::settings_request::finish_decided(&work, &settings, &evan())
        .await
        .unwrap();
    let settled_board = kanban_board(&work, &settings, None).await.unwrap();
    for id in [&existing.id, &asking.id] {
        let opened = crate::work_board::kanban_card_now(&work, &settings, id.as_str())
            .await
            .unwrap();
        assert_eq!(
            opened.free_card.as_ref(),
            settled_board
                .free_cards
                .iter()
                .find(|c| c.id == id.as_str())
        );
    }
}

/// The Archived lane reads page by page, newest archived first, every card
/// once, each page within the budget unless one card alone is larger, and
/// says where the next page starts and how many the lane holds.
#[tokio::test]
async fn the_archived_lane_pages_every_card_once_within_the_budget() {
    const ARCHIVED: usize = 40;
    let dir = tempfile::tempdir().expect("dir");
    let work = work_on_disk(dir.path()).await;
    let settings = settings().await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
    let mut archived_order = Vec::new();
    for n in 0..ARCHIVED {
        let card = work
            .create_card(new_card(&format!("ar-{n:02}")), &cols)
            .await
            .unwrap();
        let shown = work.node(&card.id).await.unwrap().uuid.to_string();
        kanban_card_archive(&work, &settings, card.id.as_str(), &shown, true, evan())
            .await
            .expect("archive");
        archived_order.push(card.id.as_str().to_owned());
    }
    archived_order.reverse();
    let one = kanban_archived_page(&work, &settings, None, 1)
        .await
        .expect("one card");
    assert_eq!(one.cards.len(), 1, "a page always holds one card");
    let budget = serde_json::to_vec(&one.cards[0]).unwrap().len() * 7;
    let mut read = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let page = kanban_archived_page(&work, &settings, cursor.as_deref(), budget)
            .await
            .expect("page");
        assert_eq!(page.total, ARCHIVED);
        let used: usize = page
            .cards
            .iter()
            .map(|c| serde_json::to_vec(c).unwrap().len())
            .sum();
        assert!(used <= budget, "{used} > {budget}");
        assert!(page.cards.iter().all(|c| c.archived && !c.thread_held));
        read.extend(page.cards.into_iter().map(|c| c.id));
        pages += 1;
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(read, archived_order, "every card once, newest first");
    assert!(pages > 1, "the budget split the lane");
    assert!(matches!(
        kanban_archived_page(&work, &settings, Some("not a cursor"), budget).await,
        Err(KanbanBoardError::BadCursor { .. })
    ));

    // Through the declaration: refused while `board.sync` is undeclared,
    // then paged at the size it declares.
    assert!(matches!(
        kanban_archived(&work, &settings, None).await,
        Err(KanbanBoardError::BoardSyncUndeclared)
    ));
    settings
        .board_sync_set(&hylla_settings::BoardSync {
            mark_poll_ms: std::num::NonZeroU64::new(1000).unwrap(),
            archived_page_bytes: std::num::NonZeroU64::new(u64::try_from(budget).unwrap()).unwrap(),
            comment_timeout_ms: std::num::NonZeroU64::new(60_000).unwrap(),
        })
        .await
        .unwrap();
    let declared = kanban_archived(&work, &settings, None).await.expect("page");
    assert_eq!(
        declared,
        kanban_archived_page(&work, &settings, None, budget)
            .await
            .expect("page")
    );
}
