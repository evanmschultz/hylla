use std::collections::{BTreeMap, HashSet};

pub async fn check_recovery(graph: &hylla_work::WorkGraph, evidence: &serde_json::Value) {
    let first = evidence["failure"].as_i64().expect("failure band");
    let band = evidence["recovery"].as_i64().expect("recovery band");
    assert!(band >= first, "recovery mark regressed");
    assert!(
        band - first <= 32,
        "recovery evidence exceeds 32 committed bands; not inspected"
    );
    let comments: HashSet<String> = evidence["comments"]
        .as_array()
        .expect("fixture comments")
        .iter()
        .map(|id| id.as_str().expect("comment id").to_owned())
        .collect();
    let mut previous_edges = None;
    let mut previous = BTreeMap::new();
    let mut previous_fixture_notices = HashSet::new();
    for ordinal in first..=band {
        let head = graph
            .head_at(hylla_model::Snapshot::committed(ordinal).expect("diagnostic committed band"))
            .await
            .expect("diagnostic snapshot");
        // Notice creation and clearing write no edges, so even fixture notices
        // grant no exception to edge conservation. Read independently of node kinds.
        let mut edges = graph.storage().edges(hylla_model::EdgeQuery {
            scope: Some(hylla_model::Scope::Artifact(
                hylla_model::ArtifactRef::new("hylla.work", "main").expect("work scope"),
            )),
            snapshot: Some(hylla_model::SnapshotPredicate::At(head.at())),
            ..hylla_model::EdgeQuery::default()
        });
        let mut current_edges = Vec::new();
        while let Some(edge) = std::future::poll_fn(|cx| edges.as_mut().poll_next(cx)).await {
            let edge = edge.expect("diagnostic decoded storage edge");
            current_edges.push(serde_json::to_string(&edge).expect("complete edge payload"));
        }
        current_edges.sort();
        let mut current = BTreeMap::new();
        let mut current_fixture_notices = HashSet::new();
        for kind in [
            hylla_work::WorkNodeKind::Run,
            hylla_work::WorkNodeKind::Question,
            hylla_work::WorkNodeKind::Answer,
            hylla_work::WorkNodeKind::Outcome,
            hylla_work::WorkNodeKind::Branch,
            hylla_work::WorkNodeKind::Attachment,
            hylla_work::WorkNodeKind::Card,
            hylla_work::WorkNodeKind::Comment,
            hylla_work::WorkNodeKind::Receipt,
            hylla_work::WorkNodeKind::Draft,
            hylla_work::WorkNodeKind::Notice,
            hylla_work::WorkNodeKind::Column,
            hylla_work::WorkNodeKind::Order,
            hylla_work::WorkNodeKind::Nesting,
        ] {
            for id in head.ids_of(kind) {
                let node = head.node(&id).expect("typed evidence node");
                let fingerprint = format!("{node:?}");
                if node.kind == hylla_work::WorkNodeKind::Notice
                    && node
                        .notice
                        .as_ref()
                        .and_then(|notice| notice.question_id.as_ref())
                        .is_some_and(|comment| comments.contains(comment.as_str()))
                {
                    current_fixture_notices.insert(id.clone());
                }
                if ordinal > first && previous.get(&id) != Some(&fingerprint) {
                    assert!(
                        !previous.contains_key(&id),
                        "existing row changed during recovery: {node:?}"
                    );
                    assert_eq!(
                        node.kind,
                        hylla_work::WorkNodeKind::Notice,
                        "non-Notice added during recovery: {node:?}"
                    );
                    let notice = node.notice.as_ref().expect("Notice record");
                    assert!(
                        notice
                            .question_id
                            .as_ref()
                            .is_some_and(|id| comments.contains(id.as_str())),
                        "Notice is not for fixture comment: {node:?}"
                    );
                    println!("isolated allowed notice at={ordinal}: {node:?}");
                }
                current.insert(id, fingerprint);
            }
        }
        if ordinal > first {
            for id in previous.keys() {
                if !current.contains_key(id) {
                    assert!(
                        previous_fixture_notices.contains(id),
                        "non-fixture-Notice row removed during recovery: {id}"
                    );
                    println!(
                        "isolated allowed notice retirement at={ordinal} id={id} previous={}",
                        previous[id]
                    );
                }
            }
        }
        if let Some(previous_edges) = &previous_edges {
            assert_eq!(
                &current_edges, previous_edges,
                "RECOVERY_EDGE_CONSERVATION: edge identity or payload changed at={ordinal}"
            );
        }
        previous_edges = Some(current_edges);
        previous = current;
        previous_fixture_notices = current_fixture_notices;
    }
    println!(
        "isolated recovery path={}",
        if band == first {
            "mark-equal"
        } else {
            "mark-moved-by-notices"
        }
    );
}

/// Proves the negative fixture's identity and real interval before catching any assertion.
pub async fn require_committed_offender(
    graph: &hylla_work::WorkGraph,
    evidence: &serde_json::Value,
) {
    let first = evidence["failure"].as_i64().expect("failure band");
    let last = evidence["recovery"].as_i64().expect("recovery band");
    let committed = evidence["offender"]["band"]
        .as_i64()
        .expect("offender band");
    let id = evidence["offender"]["id"]
        .as_str()
        .expect("offender identity");
    assert!(!id.is_empty(), "missing offender identity");
    assert!(
        first < committed && committed <= last,
        "offender outside actual recovery interval"
    );
    assert!(
        evidence["comments"]
            .as_array()
            .expect("final comments")
            .iter()
            .any(|value| value.as_str() == Some(id)),
        "offender missing from final evidence comments"
    );
    for (band, present) in [(first, false), (committed, true), (last, true)] {
        let head = graph
            .head_at(hylla_model::Snapshot::committed(band).expect("committed band"))
            .await
            .expect("real offender snapshot");
        let found = head
            .ids_of(hylla_work::WorkNodeKind::Comment)
            .iter()
            .any(|candidate| head.node(candidate).expect("decoded comment").id.as_str() == id);
        assert_eq!(found, present, "offender identity at actual band {band}");
    }
    println!("caller-bound negative recovery evidence: {evidence}");
}

#[cfg(test)]
mod final_anchor_controls {
    use super::check_recovery;
    use hylla_work::{
        Author, NewNotice, NewWorkNode, NoticeKind, NoticeSource, WorkGraph, WorkNodeKind,
    };
    use serde_json::json;

    async fn graph() -> (tempfile::TempDir, WorkGraph) {
        let dir = tempfile::tempdir().expect("owned observer data");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db"))
            .expect("owned UTF-8 path");
        let mut declaration = hylla_config::Cascade::new();
        for defaults in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            declaration.push(hylla_config::Layer::defaults(defaults).expect("declared defaults"));
        }
        let graph = WorkGraph::open_at(&path, &declaration)
            .await
            .expect("real work graph");
        (dir, graph)
    }

    async fn create(graph: &WorkGraph, kind: WorkNodeKind, key: &str) -> String {
        graph
            .create(
                NewWorkNode {
                    kind,
                    key: key.to_owned(),
                    author: Author::new("observer-fixture").expect("author"),
                    body: key.to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("committed fixture node")
            .id
            .as_str()
            .to_owned()
    }

    async fn comment(graph: &WorkGraph, key: &str) -> String {
        create(graph, WorkNodeKind::Comment, key).await
    }

    async fn band(graph: &WorkGraph) -> i64 {
        graph
            .head()
            .await
            .expect("actual committed head")
            .at()
            .band()
    }

    async fn notice(graph: &WorkGraph, comment: &str) -> uuid::Uuid {
        let key = uuid::Uuid::new_v4();
        graph
            .notice_add(NewNotice {
                key,
                source: NoticeSource::Terminal,
                agent: "observer-fixture".to_owned(),
                kind: NoticeKind::Comment,
                tab_id: 0,
                leaf_id: 0,
                session: None,
                shell_pid: None,
                title: Some("Observer control".to_owned()),
                question_id: Some(comment.to_owned()),
                origin: None,
                read: true,
            })
            .await
            .expect("committed notice");
        key
    }

    async fn rejects(graph: WorkGraph, evidence: serde_json::Value, expected: &str) {
        let error = tokio::spawn(async move {
            check_recovery(&graph, &evidence).await;
        })
        .await
        .expect_err("the observer must reject the committed offender");
        assert!(
            error.is_panic(),
            "observer task failed without its assertion: {error}"
        );
        let payload = error.into_panic();
        let text = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("observer assertion text");
        assert!(
            text.contains(expected),
            "expected {expected:?}, got {text:?}"
        );
    }

    #[tokio::test]
    async fn final_anchor_rejects_a_second_comment_inside_the_window() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "baseline-comment").await;
        let first = band(&graph).await;
        let second = comment(&graph, "second-comment-inside-window").await;
        let last = band(&graph).await;
        assert!(
            first < last,
            "the offender must commit inside a nonempty interval"
        );
        let at_first = graph
            .head_at(hylla_model::Snapshot::committed(first).expect("first"))
            .await
            .expect("baseline snapshot");
        let second_id = graph
            .id_for(WorkNodeKind::Comment, "second-comment-inside-window")
            .expect("second id");
        assert!(!at_first.ids_of(WorkNodeKind::Comment).contains(&second_id));
        let at_last = graph.head().await.expect("final snapshot");
        assert_eq!(
            at_last
                .node(&second_id)
                .expect("second comment retained")
                .id
                .as_str(),
            second
        );
        // The final thread may name the offender too; that must not license a comment write.
        rejects(
            graph,
            json!({ "failure": first, "recovery": last, "comments": [own, second] }),
            "non-Notice added during recovery",
        )
        .await;
    }

    #[tokio::test]
    async fn final_anchor_rejects_retirement_of_a_foreign_notice_present_at_failure() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "fixture-comment").await;
        let foreign_comment = comment(&graph, "foreign-comment").await;
        let foreign = notice(&graph, &foreign_comment).await;
        let first = band(&graph).await;
        let foreign_id = graph
            .id_for(WorkNodeKind::Notice, &foreign.to_string())
            .expect("notice id");
        let at_first = graph
            .head_at(hylla_model::Snapshot::committed(first).expect("first"))
            .await
            .expect("baseline snapshot");
        assert_eq!(
            at_first
                .node(&foreign_id)
                .expect("foreign notice at failure")
                .notice
                .expect("notice record")
                .question_id
                .as_deref(),
            Some(foreign_comment.as_str())
        );
        assert_eq!(
            graph
                .notices_clear(&[foreign])
                .await
                .expect("retire foreign notice"),
            1
        );
        let last = band(&graph).await;
        assert!(
            first < last,
            "retirement must commit inside a nonempty interval"
        );
        let foreign_retained = graph
            .head()
            .await
            .expect("final snapshot")
            .ids_of(WorkNodeKind::Notice)
            .contains(&foreign_id);
        assert!(!foreign_retained);
        rejects(
            graph,
            json!({ "failure": first, "recovery": last, "comments": [own] }),
            "non-fixture-Notice row removed during recovery",
        )
        .await;
    }

    #[tokio::test]
    async fn final_anchor_accepts_fixture_notice_creation_and_retirement() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "fixture-comment").await;
        let first = band(&graph).await;
        let notice = notice(&graph, &own).await;
        let middle = band(&graph).await;
        assert_eq!(
            graph
                .notices_clear(&[notice])
                .await
                .expect("retire own notice"),
            1
        );
        let last = band(&graph).await;
        assert!(
            first < middle && middle < last,
            "creation and retirement need distinct real bands"
        );
        check_recovery(
            &graph,
            &json!({ "failure": first, "recovery": last, "comments": [own] }),
        )
        .await;
    }

    #[tokio::test]
    async fn final_anchor_accepts_an_unmoved_mark_despite_a_later_write() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "fixture-comment").await;
        let first = band(&graph).await;
        let evidence = json!({ "failure": first, "recovery": first, "comments": [own] });
        check_recovery(&graph, &evidence).await;
        // A write after the recorded mark is outside the window and must not be charged to it.
        create(&graph, WorkNodeKind::Card, "card-after-recovery").await;
        let later = band(&graph).await;
        assert!(first < later, "the later write must commit a new band");
        check_recovery(&graph, &evidence).await;
    }

    #[tokio::test]
    async fn final_anchor_rejects_a_card_inside_the_window() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "fixture-comment").await;
        let first = band(&graph).await;
        let card = create(&graph, WorkNodeKind::Card, "card-inside-window").await;
        let last = band(&graph).await;
        assert!(
            first < last,
            "the offender must commit inside a nonempty interval"
        );
        let card_id = graph
            .id_for(WorkNodeKind::Card, "card-inside-window")
            .expect("card id");
        let at_first = graph
            .head_at(hylla_model::Snapshot::committed(first).expect("first"))
            .await
            .expect("baseline snapshot");
        assert!(!at_first.ids_of(WorkNodeKind::Card).contains(&card_id));
        let at_last = graph.head().await.expect("final snapshot");
        assert_eq!(
            at_last.node(&card_id).expect("card retained").id.as_str(),
            card
        );
        rejects(
            graph,
            json!({ "failure": first, "recovery": last, "comments": [own] }),
            "non-Notice added during recovery",
        )
        .await;
    }
}
