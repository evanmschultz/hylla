//! Run invalidation must track the displayed run projection across temporal bands.

#![cfg(feature = "work-board")]

use std::sync::Arc;

use hylla_fe_api::work_board::kanban_board;
use hylla_fe_api::{board_sync::kanban_board_headers, dto::KanbanBoardHeadersRequest};
use hylla_model::{ArtifactRef, ChangeSet, Scope};
use hylla_settings::SettingsDb;
use hylla_storage::WorkingAdvance;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, NewWorkNode, WorkGraph, WorkNodeKind};

#[tokio::test]
async fn dedicated_run_revision_detects_same_window_run_workflow_rewrite() {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("real SQLite"));
    let work = WorkGraph::from_sqlite(storage)
        .await
        .expect("work schema")
        .with_author_ids(settings.clone())
        .await
        .expect("paired work and settings");
    let artifact = ArtifactRef::new("hylla.work", "main").expect("work artifact");
    let scope = Scope::Artifact(artifact.clone());
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "same-window-run".into(),
                author: Author::new("run-epoch-test").expect("author"),
                body: "workflow-before".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let before = kanban_board(&work, &settings, None)
        .await
        .expect("public board before rewrite");
    assert_eq!(before.runs.len(), 1);
    assert_eq!(before.runs[0].id, run.id.as_str());
    assert_eq!(before.runs[0].workflow, "workflow-before");
    let initial = kanban_board_headers(
        &work,
        &settings,
        None,
        &KanbanBoardHeadersRequest::default(),
    )
    .await
    .expect("initial run replacement");
    assert_eq!(initial.runs.as_ref().unwrap(), &before.runs);
    let held = KanbanBoardHeadersRequest {
        cursor: Some(initial.cursor.clone()),
    };
    let unchanged = kanban_board_headers(&work, &settings, None, &held)
        .await
        .unwrap();
    assert!(unchanged.runs.is_none());
    let graph_before = work.high_water().await.expect("graph token before rewrite");
    let epoch_before = work
        .storage()
        .artifact_mutation_epoch(&artifact)
        .await
        .expect("mutation epoch before rewrite");
    let original = work
        .storage()
        .get_node(&scope, &run.id)
        .await
        .expect("current committed run row");
    assert_eq!(original.core.kind.as_str(), "work.run");

    // Preserve the real payload's identity and optional fields: only the workflow changes.
    let mut rewritten = original.clone();
    let mut payload: serde_json::Value = serde_json::from_str(
        original
            .core
            .content
            .as_deref()
            .expect("stored run payload"),
    )
    .expect("valid work payload");
    assert_eq!(payload["body"], "workflow-before");
    payload["body"] = serde_json::json!("workflow-after");
    rewritten.core.content = Some(serde_json::to_string(&payload).expect("rewritten payload"));
    assert_eq!(rewritten.version, original.version);
    let report = work
        .storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![rewritten],
            edges: Vec::new(),
        })
        .await
        .expect("same-window committed rewrite is accepted");
    assert_eq!(report.nodes_written, 1);
    let stored = work
        .storage()
        .get_node(&scope, &run.id)
        .await
        .expect("rewritten committed row");
    assert_eq!(stored.version, original.version);
    assert_ne!(stored.core.content, original.core.content);

    let after = kanban_board(&work, &settings, None)
        .await
        .expect("public board after rewrite");
    assert_eq!(after.runs.len(), 1);
    assert_eq!(after.runs[0].id, before.runs[0].id);
    assert_eq!(after.runs[0].run_id, before.runs[0].run_id);
    assert_eq!(after.runs[0].workflow, "workflow-after");
    assert_ne!(after.runs[0].workflow, before.runs[0].workflow);
    let graph_after = work.high_water().await.expect("graph token after rewrite");
    let epoch_after = work
        .storage()
        .artifact_mutation_epoch(&artifact)
        .await
        .expect("mutation epoch after rewrite");
    assert_eq!(graph_after, graph_before, "same-window high-water control");
    assert!(
        epoch_after > epoch_before,
        "accepted run rewrite must advance the artifact mutation epoch"
    );
    eprintln!(
        "same-window run controls: workflow={:?}->{:?}, high_water={graph_before:?}->{graph_after:?}, mutation_epoch={epoch_before}->{epoch_after}",
        before.runs[0].workflow, after.runs[0].workflow
    );

    let delta = kanban_board_headers(&work, &settings, None, &held)
        .await
        .unwrap();
    assert!(delta.cursor.runs_revision > initial.cursor.runs_revision);
    assert_eq!(delta.runs.as_ref().unwrap(), &after.runs);
    let mut legacy = delta.cursor.clone();
    legacy.runs_revision = None;
    let legacy = kanban_board_headers(
        &work,
        &settings,
        None,
        &KanbanBoardHeadersRequest {
            cursor: Some(legacy),
        },
    )
    .await
    .unwrap();
    assert_eq!(legacy.runs, delta.runs);
    let mut foreign = delta.cursor.clone();
    foreign.store_id = "foreign-store".into();
    let reset = kanban_board_headers(
        &work,
        &settings,
        None,
        &KanbanBoardHeadersRequest {
            cursor: Some(foreign),
        },
    )
    .await
    .unwrap();
    assert!(reset.reset);
    assert_eq!(reset.runs, delta.runs);

    let author = Author::new("run-epoch-test").unwrap();
    let card = work
        .create_card(
            hylla_work::NewCard {
                key: "unrelated-card".into(),
                author: author.clone(),
                title: "Control".into(),
                column: "ready".into(),
                body: String::new(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["ready"]).unwrap(),
        )
        .await
        .unwrap();
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "unrelated-comment".into(),
                author,
                body: "No run changed".into(),
                to: vec!["reader".into()],
            },
            &[(hylla_work::WorkEdgeKind::On, card.id)],
        )
        .await
        .unwrap();
    let held = KanbanBoardHeadersRequest {
        cursor: Some(delta.cursor.clone()),
    };
    let comment_reply = kanban_board_headers(&work, &settings, None, &held)
        .await
        .unwrap();
    assert_eq!(
        comment_reply.cursor.runs_revision,
        delta.cursor.runs_revision
    );
    assert!(comment_reply.runs.is_none());
    work.record_receipt(
        &comment.id,
        &Author::new("reader").unwrap(),
        hylla_work::ReceiptStage::Received,
    )
    .await
    .unwrap();
    let receipt_reply = kanban_board_headers(&work, &settings, None, &held)
        .await
        .unwrap();
    assert_eq!(
        receipt_reply.cursor.runs_revision,
        delta.cursor.runs_revision
    );
    assert!(receipt_reply.runs.is_none());
}

#[tokio::test]
async fn run_header_feed_matches_working_run_at_high_water() {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("real SQLite"));
    let work = WorkGraph::from_sqlite(storage)
        .await
        .expect("work schema")
        .with_author_ids(settings.clone())
        .await
        .expect("paired work and settings");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "working-run".into(),
                author: Author::new("run-epoch-test").unwrap(),
                body: "workflow-committed".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("committed run");
    let before = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(before.runs.len(), 1);
    assert_eq!(before.runs[0].workflow, "workflow-committed");
    let initial = kanban_board_headers(
        &work,
        &settings,
        None,
        &KanbanBoardHeadersRequest::default(),
    )
    .await
    .expect("committed run headers");
    assert_eq!(initial.runs.as_ref().unwrap(), &before.runs);
    let held = KanbanBoardHeadersRequest {
        cursor: Some(initial.cursor.clone()),
    };
    assert!(
        kanban_board_headers(&work, &settings, None, &held)
            .await
            .unwrap()
            .runs
            .is_none()
    );

    let original = work.storage().get_node(&scope, &run.id).await.unwrap();
    assert!(
        original.core.locator.is_none(),
        "run uses the content-hash CAS"
    );
    let mut rewritten = original.clone();
    let mut payload: serde_json::Value = serde_json::from_str(
        original
            .core
            .content
            .as_deref()
            .expect("stored run payload"),
    )
    .unwrap();
    payload["body"] = serde_json::json!("workflow-working");
    rewritten.core.content = Some(serde_json::to_string(&payload).unwrap());
    let report = work
        .storage()
        .advance_working(WorkingAdvance {
            node: rewritten,
            expected_snapshot: original.version.version_start,
            expected_region_hash: original.core.content_fingerprint(),
        })
        .await
        .expect("public committed-to-working advance");
    assert!(report.first_edit);

    let at = work
        .high_water()
        .await
        .expect("high water after working advance");
    assert_eq!(at, report.new_snapshot);
    // The existing temporal reader is independent of the header feed's row selection.
    let current = work
        .runs_head_at(at)
        .await
        .expect("existing runs reader at high water");
    assert_eq!(current.node(&run.id).unwrap().body, "workflow-working");
    let after = kanban_board(&work, &settings, None)
        .await
        .expect("public board with working run");
    assert_eq!(after.runs.len(), 1);
    assert_eq!(after.runs[0].id, before.runs[0].id);
    assert_eq!(after.runs[0].run_id, before.runs[0].run_id);
    assert_eq!(after.runs[0].workflow, "workflow-working");

    let delta = kanban_board_headers(&work, &settings, None, &held)
        .await
        .unwrap();
    assert_eq!(
        delta.runs.as_ref(),
        Some(&after.runs),
        "header feed must display the current working workflow"
    );
    assert!(delta.cursor.runs_revision > initial.cursor.runs_revision);
    let held = KanbanBoardHeadersRequest {
        cursor: Some(delta.cursor),
    };
    assert!(
        kanban_board_headers(&work, &settings, None, &held)
            .await
            .unwrap()
            .runs
            .is_none()
    );
}

#[tokio::test]
async fn run_revision_ignores_non_display_payload_rewrite() {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("real SQLite"));
    let work = WorkGraph::from_sqlite(storage)
        .await
        .expect("work schema")
        .with_author_ids(settings.clone())
        .await
        .expect("paired work and settings");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "non-display-run".into(),
                author: Author::new("run-epoch-test").unwrap(),
                body: "unchanged-workflow".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let before = kanban_board(&work, &settings, None).await.unwrap();
    let initial = kanban_board_headers(
        &work,
        &settings,
        None,
        &KanbanBoardHeadersRequest::default(),
    )
    .await
    .unwrap();
    assert_eq!(initial.runs.as_ref().unwrap(), &before.runs);
    let original = work.storage().get_node(&scope, &run.id).await.unwrap();
    let mut rewritten = original.clone();
    let mut payload: serde_json::Value = serde_json::from_str(
        original
            .core
            .content
            .as_deref()
            .expect("stored run payload"),
    )
    .unwrap();
    // The author is not part of the displayed (id, run_id, workflow) projection.
    payload["author"] = serde_json::json!("another-writer");
    rewritten.core.content = Some(serde_json::to_string(&payload).unwrap());
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![rewritten],
            edges: Vec::new(),
        })
        .await
        .expect("same-window author rewrite");
    let stored = work.storage().get_node(&scope, &run.id).await.unwrap();
    assert_eq!(stored.version, original.version);
    assert_ne!(stored.core.content, original.core.content);
    let at = work.high_water().await.unwrap();
    let current = work.runs_head_at(at).await.unwrap();
    assert_eq!(
        current.node(&run.id).unwrap().author.as_str(),
        "another-writer"
    );
    let after = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(after.runs, before.runs, "the displayed run is unchanged");

    let held = KanbanBoardHeadersRequest {
        cursor: Some(initial.cursor.clone()),
    };
    let delta = kanban_board_headers(&work, &settings, None, &held)
        .await
        .unwrap();
    assert_eq!(
        delta.cursor.runs_revision, initial.cursor.runs_revision,
        "non-display payload must not invalidate runs"
    );
    assert!(
        delta.runs.is_none(),
        "unchanged runs need no replacement payload"
    );
}
