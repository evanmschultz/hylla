use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone)]
pub struct MetadataCheckpoint {
    pub revision: i64,
    pub notices: Vec<hylla_work::Notice>,
    pub receipts: Vec<hylla_storage::WorkReceiptMetadata>,
}

/// The live caller must fence its recovery interval before metadata can disappear.
pub async fn collect_metadata(
    mut journal: MetadataJournal,
    data: std::path::PathBuf,
    mut finished: tokio::sync::oneshot::Receiver<()>,
) -> Vec<MetadataCheckpoint> {
    let mut started = false;
    loop {
        let phase = match std::fs::read_to_string(data.join("recovery-metadata-phase")) {
            Ok(phase) => phase,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("metadata observation phase: {error}"),
        };
        if phase == "start" && !started {
            journal.start();
            started = true;
            std::fs::write(data.join("recovery-metadata-ack"), &phase)
                .expect("metadata observation acknowledgement");
        } else if phase == "stop" {
            assert!(started, "metadata stop fence before start");
            let checkpoints = journal.stop();
            std::fs::write(data.join("recovery-metadata-ack"), &phase)
                .expect("metadata observation acknowledgement");
            return checkpoints;
        }
        tokio::select! {
            _ = &mut finished => {
                panic!("actual recovery omitted metadata {} fence", if started { "stop" } else { "start" });
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(1)) => {}
        }
    }
}

// Persistent triggers, not connection-local hooks, also observe the app and CLI writers.
// Every production metadata writer bumps its revision after the payload write.
pub struct MetadataJournal {
    conn: rusqlite::Connection,
}

impl MetadataJournal {
    pub fn install(path: &std::path::Path) -> Self {
        let mut conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .expect("open existing owned fixture work.db");
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .expect("fixture journal lock bound");
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .expect("fixture journal installation lock");
        tx.execute_batch(
            "CREATE TABLE fixture_metadata_capture(active INTEGER NOT NULL);
             INSERT INTO fixture_metadata_capture VALUES(0);
             CREATE TABLE fixture_metadata_journal(
                 sequence INTEGER PRIMARY KEY, revision INTEGER NOT NULL,
                 notices TEXT NOT NULL, receipts TEXT NOT NULL);
             CREATE VIEW fixture_metadata_payload AS
             SELECT revision,
               (SELECT json_group_array(json_object('id',id,'uuid',uuid,'key',key,'record',json(record)))
                FROM (SELECT * FROM work_current_notices
                      WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main'
                      ORDER BY id)) AS notices,
               (SELECT json_group_array(json_object('id',id,'uuid',uuid,'item',item,
                       'recipient',recipient,'stage',stage,'author_id',author_id,'at',at))
                FROM (SELECT * FROM work_current_receipts
                      WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main'
                      ORDER BY id)) AS receipts
             FROM work_current_metadata
             WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND format=1;
             CREATE TRIGGER fixture_metadata_bound BEFORE INSERT ON fixture_metadata_journal
             BEGIN
               SELECT CASE WHEN (SELECT count(*) FROM fixture_metadata_journal)>=4096
                 OR (SELECT coalesce(sum(length(CAST(notices AS BLOB))+length(CAST(receipts AS BLOB))),0)
                     FROM fixture_metadata_journal)
                    +length(CAST(NEW.notices AS BLOB))+length(CAST(NEW.receipts AS BLOB))>67108864
                 THEN RAISE(ABORT,'metadata observation exceeds fixture bound; not inspected') END;
             END;
             CREATE TRIGGER fixture_metadata_revision AFTER UPDATE OF revision ON work_current_metadata
             WHEN NEW.scope_kind='artifact' AND NEW.artifact_id='hylla.work' AND NEW.branch='main'
               AND (SELECT active FROM fixture_metadata_capture)=1
             BEGIN
               INSERT INTO fixture_metadata_journal(revision,notices,receipts)
                 SELECT revision,notices,receipts FROM fixture_metadata_payload;
             END;",
        )
        .expect("install transaction-coupled fixture journal");
        tx.commit().expect("commit fixture journal installation");
        Self { conn }
    }

    fn start(&mut self) {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .expect("metadata start fence lock");
        assert_eq!(
            tx.execute(
                "INSERT INTO fixture_metadata_journal(revision,notices,receipts)
             SELECT revision,notices,receipts FROM fixture_metadata_payload",
                [],
            )
            .expect("complete baseline payload"),
            1,
            "initialized metadata scope"
        );
        tx.execute("UPDATE fixture_metadata_capture SET active=1", [])
            .expect("enable fixture capture");
        tx.commit().expect("commit exact metadata start fence");
    }

    fn stop(&mut self) -> Vec<MetadataCheckpoint> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .expect("metadata stop fence lock");
        // Keep an unrevisioned endpoint change visible to the unchanged oracle too.
        tx.execute_batch(
            "INSERT INTO fixture_metadata_journal(revision,notices,receipts)
             SELECT revision,notices,receipts FROM fixture_metadata_payload p
             WHERE NOT EXISTS(SELECT 1 FROM fixture_metadata_journal j
               WHERE j.sequence=(SELECT max(sequence) FROM fixture_metadata_journal)
               AND j.revision=p.revision AND j.notices=p.notices AND j.receipts=p.receipts);
             UPDATE fixture_metadata_capture SET active=0;",
        )
        .expect("complete metadata stop payload");
        let mut checkpoints = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT revision,notices,receipts FROM fixture_metadata_journal ORDER BY sequence",
            ).expect("ordered committed fixture journal");
            let mut rows = stmt.query([]).expect("committed fixture payloads");
            while let Some(row) = rows.next().expect("journal row") {
                let notices: String = row.get(1).expect("full notice JSON");
                let notices: Vec<hylla_storage::WorkNoticeMetadata> =
                    serde_json::from_str(&notices).expect("typed complete notice rows");
                let receipts: String = row.get(2).expect("full receipt JSON");
                checkpoints.push(checkpoint_from_metadata(
                    hylla_storage::WorkCurrentMetadata {
                        revision: row.get(0).expect("captured revision"),
                        notices,
                        receipts: serde_json::from_str(&receipts)
                            .expect("typed complete receipt rows"),
                    },
                ));
            }
        }
        assert!(!checkpoints.is_empty(), "missing journal baseline");
        tx.execute_batch(
            "DROP TRIGGER fixture_metadata_revision;
             DROP TRIGGER fixture_metadata_bound;
             DROP VIEW fixture_metadata_payload;
             DROP TABLE fixture_metadata_journal;
             DROP TABLE fixture_metadata_capture;",
        )
        .expect("end owned fixture capture");
        tx.commit().expect("commit exact metadata stop fence");
        checkpoints
    }
}

pub async fn metadata_checkpoint(graph: &hylla_work::WorkGraph) -> MetadataCheckpoint {
    let scope = hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("work scope"),
    );
    let metadata = graph
        .storage()
        .work_current_metadata(&scope)
        .await
        .expect("coherent current metadata checkpoint");
    checkpoint_from_metadata(metadata)
}

fn checkpoint_from_metadata(metadata: hylla_storage::WorkCurrentMetadata) -> MetadataCheckpoint {
    let mut notices: Vec<_> = metadata
        .notices
        .into_iter()
        .map(|row| hylla_work::Notice {
            id: row.id,
            uuid: uuid::Uuid::parse_str(&row.uuid).expect("notice row UUID"),
            key: uuid::Uuid::parse_str(&row.key).expect("notice key UUID"),
            record: serde_json::from_value(row.record).expect("complete notice payload"),
        })
        .collect();
    notices.sort_by(|left, right| left.id.cmp(&right.id));
    let mut receipts = metadata.receipts;
    receipts.sort_by(|left, right| left.id.cmp(&right.id));
    MetadataCheckpoint {
        revision: metadata.revision,
        notices,
        receipts,
    }
}

pub fn check_metadata_checkpoints(
    checkpoints: &[MetadataCheckpoint],
    comments: &HashSet<String>,
    receipt_items: &HashSet<String>,
) {
    assert!(
        !checkpoints.is_empty(),
        "missing current metadata checkpoints"
    );
    for pair in checkpoints.windows(2) {
        let before = &pair[0];
        let after = &pair[1];
        assert!(
            after.revision >= before.revision,
            "metadata revision regressed"
        );
        assert!(
            after.revision - before.revision <= 1,
            "missing intermediate metadata checkpoint; transient mutations are not inspected"
        );
        let previous: BTreeMap<_, _> = before
            .notices
            .iter()
            .map(|notice| (&notice.id, notice))
            .collect();
        let current: BTreeMap<_, _> = after
            .notices
            .iter()
            .map(|notice| (&notice.id, notice))
            .collect();
        let fixture_notice = |notice: &hylla_work::Notice| {
            notice
                .record
                .question_id
                .as_ref()
                .is_some_and(|id| comments.contains(id))
        };
        for (id, notice) in &current {
            if previous.get(id) == Some(notice) {
                continue;
            }
            assert!(
                !previous.contains_key(id),
                "existing metadata notice changed during recovery: {notice:?}"
            );
            assert!(
                fixture_notice(notice),
                "Notice is not for fixture comment: {notice:?}"
            );
        }
        for (id, notice) in &previous {
            if !current.contains_key(id) {
                assert!(
                    fixture_notice(notice),
                    "non-fixture-Notice row removed during recovery: {id}"
                );
            }
        }
        let previous_receipts: BTreeMap<_, _> = before
            .receipts
            .iter()
            .map(|receipt| (&receipt.id, receipt))
            .collect();
        let current_receipts: BTreeMap<_, _> = after
            .receipts
            .iter()
            .map(|receipt| (&receipt.id, receipt))
            .collect();
        assert_eq!(
            previous_receipts.len(),
            before.receipts.len(),
            "duplicate receipt identity"
        );
        assert_eq!(
            current_receipts.len(),
            after.receipts.len(),
            "duplicate receipt identity"
        );
        for (id, receipt) in &previous_receipts {
            assert_eq!(
                current_receipts.get(id),
                Some(receipt),
                "RECOVERY_RECEIPT_CONSERVATION: existing receipt removed or payload changed"
            );
        }
        // Viewing a fixture comment may add its first human Received acknowledgment.
        // Delivered and Pushed are separate events, not progress toward Received.
        for (id, receipt) in &current_receipts {
            if previous_receipts.contains_key(id) {
                continue;
            }
            assert!(
                receipt_items.contains(receipt.item.as_str())
                    && receipt.recipient == "developer"
                    && receipt.stage == hylla_work::ReceiptStage::Received,
                "RECOVERY_RECEIPT_INSERTION: forbidden item, recipient or stage: {receipt:?}"
            );
            assert!(
                !previous_receipts
                    .values()
                    .any(|old| old.item == receipt.item
                        && old.recipient == receipt.recipient
                        && old.stage == receipt.stage),
                "RECOVERY_RECEIPT_INSERTION: duplicate literal receipt key"
            );
        }
        if after.revision == before.revision {
            assert_eq!(
                current, previous,
                "notice state changed without a metadata revision"
            );
            assert_eq!(
                current_receipts, previous_receipts,
                "receipt state changed without a metadata revision"
            );
        }
    }
}

pub async fn check_recovery_with_checkpoints(
    graph: &hylla_work::WorkGraph,
    evidence: &serde_json::Value,
    checkpoints: &[MetadataCheckpoint],
) {
    let comments = evidence["comments"]
        .as_array()
        .expect("fixture comments")
        .iter()
        .map(|id| id.as_str().expect("comment id").to_owned())
        .collect();
    let receipt_items: HashSet<String> = evidence["receipt_items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|id| id.as_str().expect("declared receipt item").to_owned())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        receipt_items.is_subset(&comments),
        "receipt allowlist exceeds fixture comments"
    );
    check_metadata_checkpoints(checkpoints, &comments, &receipt_items);
    // The stop fence ends this claim. Channel restart and later cleanup may
    // legitimately change current metadata after the observer has stopped.
    check_recovery(graph, evidence).await;
}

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
    // WHY: two imports, because this file is formatted under both the 2021
    // (app) and 2024 (hylla-work) editions, which sort mixed-case lists apart.
    use super::MetadataCheckpoint;
    use super::{check_recovery, check_recovery_with_checkpoints, metadata_checkpoint};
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

    /// A card sits in a column or belongs to a run; a board card needs no run.
    async fn board_card(graph: &WorkGraph, key: &str) -> String {
        graph
            .create_card(
                hylla_work::NewCard {
                    key: key.to_owned(),
                    author: Author::new("observer-fixture").expect("author"),
                    title: key.to_owned(),
                    column: "todo".to_owned(),
                    body: key.to_owned(),
                    to: Vec::new(),
                },
                &hylla_work::DeclaredColumns::new(["todo"]).expect("declared columns"),
            )
            .await
            .expect("committed fixture card")
            .id
            .as_str()
            .to_owned()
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
        rejects_with_checkpoints(graph, evidence, Vec::new(), expected).await;
    }

    async fn rejects_with_checkpoints(
        graph: WorkGraph,
        evidence: serde_json::Value,
        checkpoints: Vec<MetadataCheckpoint>,
        expected: &str,
    ) {
        let error = tokio::spawn(async move {
            if checkpoints.is_empty() {
                check_recovery(&graph, &evidence).await;
            } else {
                check_recovery_with_checkpoints(&graph, &evidence, &checkpoints).await;
            }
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
    async fn live_caller_rejects_transient_foreign_notice_by_identity() {
        let (dir, graph) = graph().await;
        let own = comment(&graph, "live-fixture-comment").await;
        let foreign = comment(&graph, "live-foreign-comment").await;
        let first = band(&graph).await;
        let (finished, receiver) = tokio::sync::oneshot::channel();
        let mut declaration = hylla_config::Cascade::new();
        for defaults in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            declaration.push(hylla_config::Layer::defaults(defaults).expect("observer defaults"));
        }
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("observer path");
        let _observer_graph = WorkGraph::open_at(&path, &declaration)
            .await
            .expect("independent live reader");
        let journal = super::MetadataJournal::install(path.as_std_path());
        let observer = tokio::spawn(super::collect_metadata(
            journal,
            dir.path().to_owned(),
            receiver,
        ));
        std::fs::write(dir.path().join("recovery-metadata-phase"), "start")
            .expect("start live collector");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                match std::fs::read_to_string(dir.path().join("recovery-metadata-ack")) {
                    Ok(phase) if phase == "start" => break,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => panic!("live collector acknowledgement: {error}"),
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("live collector start deadline");
        let key = notice(&graph, &foreign).await;
        assert_eq!(
            graph.notices_clear(&[key]).await.expect("clear transient"),
            1
        );
        std::fs::write(dir.path().join("recovery-metadata-phase"), "stop")
            .expect("stop live collector");
        let checkpoints = tokio::time::timeout(std::time::Duration::from_secs(5), observer)
            .await
            .expect("live collector stop deadline")
            .expect("live collector task");
        drop(finished);
        assert!(checkpoints.first().expect("baseline").notices.is_empty());
        assert!(checkpoints.last().expect("final").notices.is_empty());
        assert_eq!(band(&graph).await, first, "metadata preserves graph floor");
        assert_eq!(checkpoints.len(), 3, "both transient commits captured");
        assert_eq!(checkpoints[1].notices[0].key, key);
        rejects_with_checkpoints(
            graph,
            json!({ "failure": first, "recovery": first, "comments": [own] }),
            checkpoints,
            "Notice is not for fixture comment",
        )
        .await;
    }

    #[tokio::test]
    async fn journal_captures_add_clear_with_drain_suspended_and_gap_still_rejects() {
        let (dir, graph) = graph().await;
        let own = comment(&graph, "journal-fixture-comment").await;
        let first = band(&graph).await;
        let mut journal = super::MetadataJournal::install(&dir.path().join("work.db"));
        journal.start();
        let baseline = metadata_checkpoint(&graph).await;
        // No journal read occurs between these real, independently committed writes.
        let key = notice(&graph, &own).await;
        let added = metadata_checkpoint(&graph).await;
        assert_eq!(graph.notices_clear(&[key]).await.expect("clear"), 1);
        let retired = metadata_checkpoint(&graph).await;
        let checkpoints = journal.stop();
        assert_eq!(checkpoints.len(), 3);
        for (captured, actual) in checkpoints.iter().zip([&baseline, &added, &retired]) {
            assert_eq!(captured.revision, actual.revision);
            assert_eq!(captured.notices, actual.notices);
            assert_eq!(captured.receipts, actual.receipts);
        }
        check_recovery_with_checkpoints(
            &graph,
            &json!({ "failure": first, "recovery": first, "comments": [own.clone()] }),
            &checkpoints,
        )
        .await;
        let mut dropped = checkpoints;
        dropped.remove(1);
        rejects_with_checkpoints(
            graph,
            json!({ "failure": first, "recovery": first, "comments": [own] }),
            dropped,
            "missing intermediate metadata checkpoint",
        )
        .await;
    }

    #[tokio::test]
    async fn journal_captures_complete_receipt_payload() {
        let (dir, graph) = graph().await;
        let own = comment(&graph, "journal-receipt-comment").await;
        let first = band(&graph).await;
        let mut journal = super::MetadataJournal::install(&dir.path().join("work.db"));
        journal.start();
        let id = serde_json::from_value(json!(own)).expect("comment node id");
        graph
            .record_receipt(
                &id,
                &Author::new("developer").expect("recipient"),
                hylla_work::ReceiptStage::Received,
            )
            .await
            .expect("real receipt writer");
        let current = metadata_checkpoint(&graph).await;
        let checkpoints = journal.stop();
        assert_eq!(checkpoints.len(), 2);
        assert_eq!(checkpoints[1].receipts, current.receipts);
        assert_eq!(checkpoints[1].receipts.len(), 1);
        check_recovery_with_checkpoints(
            &graph,
            &json!({ "failure": first, "recovery": first,
                     "comments": [own.clone()], "receipt_items": [own] }),
            &checkpoints,
        )
        .await;
    }

    #[tokio::test]
    async fn journal_overflow_is_loud_and_does_not_truncate() {
        let (dir, _graph) = graph().await;
        let mut journal = super::MetadataJournal::install(&dir.path().join("work.db"));
        journal.start();
        let tx = journal.conn.transaction().expect("owned bound control");
        let error = tx.execute_batch(
            "WITH RECURSIVE copies(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM copies WHERE n<4096)
             INSERT INTO fixture_metadata_journal(revision,notices,receipts)
             SELECT p.revision,p.notices,p.receipts FROM fixture_metadata_payload p,copies;",
        ).expect_err("overflow must refuse, never truncate");
        let overflow = error.to_string();
        assert!(overflow.contains("metadata observation exceeds fixture bound"));
        tx.rollback().expect("rollback bound control");
        assert_eq!(
            journal.stop().len(),
            1,
            "baseline survives refused overflow"
        );
    }

    #[tokio::test]
    async fn journal_rollback_leaves_no_committed_checkpoint() {
        let (dir, graph) = graph().await;
        let own = comment(&graph, "rollback-comment").await;
        let key = notice(&graph, &own).await;
        let baseline = metadata_checkpoint(&graph).await;
        let path = dir.path().join("work.db");
        let mut journal = super::MetadataJournal::install(&path);
        journal.start();
        let mut writer = rusqlite::Connection::open(&path).expect("independent fixture writer");
        let tx = writer.transaction().expect("rollback transaction");
        assert_eq!(
            tx.execute(
                "DELETE FROM work_current_notices WHERE key=?",
                [key.to_string()]
            )
            .expect("transactional clear"),
            1
        );
        tx.execute("UPDATE work_current_metadata SET revision=revision+1 WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main'", []).expect("transactional revision");
        let captured: i64 = tx
            .query_row("SELECT count(*) FROM fixture_metadata_journal", [], |row| {
                row.get(0)
            })
            .expect("journal inside transaction");
        assert_eq!(captured, 2, "trigger ran before rollback");
        tx.rollback().expect("explicit rollback");
        let checkpoints = journal.stop();
        assert_eq!(checkpoints.len(), 1, "rolled-back revision must not escape");
        assert_eq!(checkpoints[0].revision, baseline.revision);
        assert_eq!(checkpoints[0].notices, baseline.notices);
        assert_eq!(checkpoints[0].receipts, baseline.receipts);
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
        let baseline = metadata_checkpoint(&graph).await;
        assert_eq!(baseline.notices.len(), 1);
        assert_eq!(baseline.notices[0].key, foreign);
        assert_eq!(
            baseline.notices[0].record.question_id.as_deref(),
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
        assert_eq!(first, last, "notice retirement preserves the graph band");
        let retired = metadata_checkpoint(&graph).await;
        assert!(retired.notices.is_empty());
        assert_eq!(retired.revision, baseline.revision + 1);
        rejects_with_checkpoints(
            graph,
            json!({ "failure": first, "recovery": last, "comments": [own] }),
            vec![baseline, retired],
            "non-fixture-Notice row removed during recovery",
        )
        .await;
    }

    #[tokio::test]
    async fn final_anchor_accepts_fixture_notice_creation_and_retirement() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "fixture-comment").await;
        let first = band(&graph).await;
        let baseline = metadata_checkpoint(&graph).await;
        let notice = notice(&graph, &own).await;
        let added = metadata_checkpoint(&graph).await;
        let middle = band(&graph).await;
        assert_eq!(
            graph
                .notices_clear(&[notice])
                .await
                .expect("retire own notice"),
            1
        );
        let last = band(&graph).await;
        assert_eq!(first, middle, "notice creation preserves graph band");
        assert_eq!(middle, last, "notice retirement preserves graph band");
        let retired = metadata_checkpoint(&graph).await;
        assert_eq!(added.revision, baseline.revision + 1);
        assert_eq!(retired.revision, added.revision + 1);
        assert!(baseline.notices.is_empty());
        assert_eq!(added.notices.len(), 1);
        assert_eq!(added.notices[0].key, notice);
        assert!(retired.notices.is_empty());
        check_recovery_with_checkpoints(
            &graph,
            &json!({ "failure": first, "recovery": last, "comments": [own] }),
            &[baseline, added, retired],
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
        board_card(&graph, "card-after-recovery").await;
        let later = band(&graph).await;
        assert!(first < later, "the later write must commit a new band");
        check_recovery(&graph, &evidence).await;
    }

    #[tokio::test]
    async fn final_anchor_rejects_a_card_inside_the_window() {
        let (_dir, graph) = graph().await;
        let own = comment(&graph, "fixture-comment").await;
        let first = band(&graph).await;
        let card = board_card(&graph, "card-inside-window").await;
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
