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
    let mut previous = BTreeMap::new();
    let mut previous_fixture_notices = HashSet::new();
    for ordinal in first..=band {
        let head = graph
            .head_at(hylla_model::Snapshot::committed(ordinal).expect("diagnostic committed band"))
            .await
            .expect("diagnostic snapshot");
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
