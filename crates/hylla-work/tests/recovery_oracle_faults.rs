#[path = "../../../app/src-tauri/tests/real_app/recovery_oracle.rs"]
mod recovery_oracle;

use hylla_work::{
    Author, NewNotice, NewWorkNode, NoticeKind, NoticeSource, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind,
};
use uuid::Uuid;

async fn fixture() -> (tempfile::TempDir, WorkGraph, WorkNode, WorkNode) {
    let dir = tempfile::tempdir().unwrap();
    let mut declaration = hylla_config::Cascade::new();
    declaration
        .push(hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).unwrap());
    declaration
        .push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
    let graph = WorkGraph::open_at(&path, &declaration).await.unwrap();
    let card = add(&graph, WorkNodeKind::Card, "fixture-card", &[]).await;
    let comment = add(
        &graph,
        WorkNodeKind::Comment,
        "fixture-comment",
        &[(WorkEdgeKind::On, card.id.clone())],
    )
    .await;
    (dir, graph, card, comment)
}

async fn add(
    graph: &WorkGraph,
    kind: WorkNodeKind,
    key: &str,
    links: &[(WorkEdgeKind, hylla_model::NodeId)],
) -> WorkNode {
    graph
        .create(
            NewWorkNode {
                kind,
                key: key.into(),
                author: Author::new("oracle-fixture").unwrap(),
                body: key.into(),
                to: vec![],
            },
            links,
        )
        .await
        .unwrap()
}

async fn band(graph: &WorkGraph) -> i64 {
    graph.high_water().await.unwrap().value() / hylla_model::Snapshot::SCALE
}

fn evidence(first: i64, last: i64, comment: &WorkNode) -> serde_json::Value {
    serde_json::json!({"failure": first, "recovery": last, "comments": [comment.id.as_str()]})
}

fn notice(comment: &str) -> NewNotice {
    NewNotice {
        key: Uuid::new_v4(),
        source: NoticeSource::Terminal,
        agent: "oracle-fixture".into(),
        kind: NoticeKind::Question,
        tab_id: 0,
        leaf_id: 0,
        session: None,
        shell_pid: None,
        title: Some("fixture notice".into()),
        question_id: Some(comment.into()),
        origin: Some("oracle".into()),
        read: false,
    }
}

#[tokio::test]
async fn recovery_control_mark_equal_and_after_band_write() {
    let (_dir, graph, _card, comment) = fixture().await;
    let first = band(&graph).await;
    let captured = evidence(first, first, &comment);
    recovery_oracle::check_recovery(&graph, &captured).await;
    add(&graph, WorkNodeKind::Card, "after-recovery", &[]).await;
    assert!(band(&graph).await > first);
    recovery_oracle::check_recovery(&graph, &captured).await;
}

#[tokio::test]
async fn recovery_control_fixture_notice_creation_and_retirement() {
    let (_dir, graph, _card, comment) = fixture().await;
    let first = band(&graph).await;
    let new = notice(comment.id.as_str());
    let key = new.key;
    graph.notice_add(new).await.unwrap();
    let added = band(&graph).await;
    assert!(added > first);
    recovery_oracle::check_recovery(&graph, &evidence(first, added, &comment)).await;
    graph.notices_clear(&[key]).await.unwrap();
    let retired = band(&graph).await;
    assert!(retired > added);
    recovery_oracle::check_recovery(&graph, &evidence(first, retired, &comment)).await;
}

#[tokio::test]
#[should_panic(expected = "non-Notice added during recovery")]
async fn recovery_fault_second_comment_inside_interval() {
    let (_dir, graph, card, comment) = fixture().await;
    let first = band(&graph).await;
    add(
        &graph,
        WorkNodeKind::Comment,
        "second-comment",
        &[(WorkEdgeKind::On, card.id)],
    )
    .await;
    let last = band(&graph).await;
    assert!(last > first, "fixture must advance inside interval");
    recovery_oracle::check_recovery(&graph, &evidence(first, last, &comment)).await;
}

#[tokio::test]
#[should_panic(expected = "non-Notice added during recovery")]
async fn recovery_fault_non_notice_inside_interval() {
    let (_dir, graph, _card, comment) = fixture().await;
    let first = band(&graph).await;
    add(&graph, WorkNodeKind::Card, "foreign-card", &[]).await;
    let last = band(&graph).await;
    assert!(last > first, "fixture must advance inside interval");
    recovery_oracle::check_recovery(&graph, &evidence(first, last, &comment)).await;
}

#[tokio::test]
#[should_panic(expected = "non-fixture-Notice row removed during recovery")]
async fn recovery_fault_foreign_notice_retirement_inside_interval() {
    let (_dir, graph, _card, comment) = fixture().await;
    let foreign = notice("hylla.work@main/comment/foreign");
    let key = foreign.key;
    graph.notice_add(foreign).await.unwrap();
    let first = band(&graph).await;
    graph.notices_clear(&[key]).await.unwrap();
    let last = band(&graph).await;
    assert!(last > first, "fixture must advance inside interval");
    recovery_oracle::check_recovery(&graph, &evidence(first, last, &comment)).await;
}
