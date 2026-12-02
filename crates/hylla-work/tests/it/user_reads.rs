use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReadDevice, UserReadAction, UserReadRecord,
    WorkError, WorkGraph, WorkNodeKind,
};

#[test]
fn malformed_device_identity_cannot_enter_a_typed_read_record() {
    let accepted = "0123456789abcdef0123456789abcdef";
    let record: UserReadRecord = serde_json::from_value(serde_json::json!({
        "device": accepted, "action": "read", "at": "2026-10-24T00:00:00Z"
    }))
    .expect("enrolled device identity");
    assert_eq!(record.device.as_str(), accepted);
    assert_eq!(
        ReadDevice::new(accepted.to_ascii_uppercase()).expect("hex case"),
        record.device
    );
    let huge = "a".repeat(1024 * 1024);
    for id in [
        "",
        " ",
        "phone\nother",
        "phone-a",
        " phone-a",
        "phone-a\u{200B}",
        huge.as_str(),
    ] {
        assert!(ReadDevice::new(id).is_err());
        let record =
            serde_json::json!({"device": id, "action": "read", "at": "2026-10-24T00:00:00Z"});
        assert!(
            serde_json::from_value::<UserReadRecord>(record).is_err(),
            "{id:?}"
        );
    }
}

#[test]
fn user_reads_have_a_distinct_persisted_kind_without_becoming_board_items() {
    let id = serde_json::from_value(serde_json::json!("hylla.work@main/user_read/device-item"))
        .expect("node id");
    let kind = WorkNodeKind::of_id(&id).expect("user reads have their own typed storage identity");
    assert!(!kind.is_item());
    assert!(!kind.is_entry());
    assert_eq!(kind.as_str(), "work.user_read");
}

#[tokio::test]
async fn exact_device_actions_are_idempotent_and_survive_reopen() {
    let dir = tempfile::tempdir().expect("isolated root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let person = Author::new("developer").expect("person");
    let card = work
        .create_card(
            NewCard {
                key: "read-target".into(),
                author: person.clone(),
                title: "Read target".into(),
                column: "todo".into(),
                body: "Body".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    let device = ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device");
    let branch = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Branch,
                key: "not-readable".into(),
                author: person.clone(),
                body: "Not a user-read target".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("branch control");
    let unchanged = work.head().await.expect("before refusal").at();
    assert!(matches!(
        work.record_user_read(&branch.id, &device, UserReadAction::Read, &person)
            .await,
        Err(WorkError::IllegalEdge { .. })
    ));
    assert_eq!(work.head().await.expect("after refusal").at(), unchanged);
    work.record_receipt(
        &card.id,
        &Author::new("builder").expect("agent"),
        hylla_work::ReceiptStage::Received,
    )
    .await
    .expect("agent ack");
    assert!(
        !work
            .head()
            .await
            .expect("agent control")
            .user_read_state(&card.id, &device, true)
            .expect("user state")
            .read
    );
    let before_agent = work.head().await.expect("before agent read").at();
    let agent_read = work
        .record_user_read(
            &card.id,
            &device,
            UserReadAction::Read,
            &Author::new("builder").expect("agent"),
        )
        .await;
    assert!(
        matches!(agent_read, Err(WorkError::BadUserRead { .. })),
        "{agent_read:?}"
    );
    assert_eq!(
        work.head().await.expect("after agent read").at(),
        before_agent
    );
    let first = work
        .record_user_read(&card.id, &device, UserReadAction::Read, &person)
        .await
        .expect("read");
    let at = work.head().await.expect("head").at();
    let rewritten = work
        .revise(
            &first,
            Author::new("builder").expect("agent"),
            "changed action",
        )
        .await;
    assert!(
        matches!(rewritten, Err(WorkError::BadUserRead { .. })),
        "{rewritten:?}"
    );
    assert_eq!(work.head().await.expect("immutable read").at(), at);
    let rewritten = work.revise(&first, person.clone(), "changed action").await;
    assert!(
        matches!(rewritten, Err(WorkError::BadUserRead { .. })),
        "{rewritten:?}"
    );
    assert_eq!(
        work.head()
            .await
            .expect("person cannot rewrite action")
            .at(),
        at
    );
    let again = work
        .record_user_read(&card.id, &device, UserReadAction::Read, &person)
        .await
        .expect("repeat");
    assert_eq!(first.uuid, again.uuid);
    assert_eq!(work.head().await.expect("head").at(), at);
    let other = work
        .record_user_read(
            &card.id,
            &ReadDevice::new("1123456789abcdef0123456789abcdef").expect("other"),
            UserReadAction::Read,
            &person,
        )
        .await
        .expect("other read");
    assert_ne!(first.id, other.id);
    let dismissed = work
        .record_user_read(&card.id, &device, UserReadAction::Dismiss, &person)
        .await
        .expect("dismiss");
    assert_ne!(first.id, dismissed.id);
    let head = work.head().await.expect("read projection");
    assert!(
        head.user_read_state(&card.id, &device, false)
            .expect("local")
            .dismissed
    );
    let third = ReadDevice::new("2123456789abcdef0123456789abcdef").expect("third device");
    assert!(
        !head
            .user_read_state(&card.id, &third, false)
            .expect("other local")
            .read
    );
    assert!(
        head.user_read_state(&card.id, &third, true)
            .expect("shared")
            .read
    );
    assert!(
        !head
            .user_read_state(
                &card.id,
                &ReadDevice::new("1123456789abcdef0123456789abcdef").expect("other device"),
                false
            )
            .expect("read only")
            .dismissed
    );
    let later = work
        .create_card(
            NewCard {
                key: "later-target".into(),
                author: person.clone(),
                title: "Later item".into(),
                column: "todo".into(),
                body: "Arrived after the read".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("later item");
    assert!(
        !work
            .head()
            .await
            .expect("later projection")
            .user_read_state(&later.id, &device, true)
            .expect("later unread")
            .read
    );
    assert_eq!(work.node(&card.id).await.expect("target").uuid, card.uuid);
    let card = work
        .revise(&card, person.clone(), "Edited same item")
        .await
        .expect("edit target");
    assert!(
        work.head()
            .await
            .expect("edited projection")
            .user_read_state(&card.id, &device, false)
            .expect("read stays read")
            .read
    );
    let retried = work
        .record_user_read(&card.id, &device, UserReadAction::Read, &person)
        .await
        .expect("retry after edit");
    assert_eq!(retried.uuid, first.uuid);
    drop(work);
    let work = WorkGraph::open_at(&path, &cascade).await.expect("reopen");
    let kept = work.node(&first.id).await.expect("kept");
    assert_eq!(kept.uuid, first.uuid);
    assert_eq!(kept.user_read.expect("typed read").device, device);
    let deletion = work
        .delete_card_seen(&card, &std::collections::BTreeSet::new())
        .await
        .expect("delete closes user-read satellites");
    assert!(deletion.nodes.contains(&first.id));
    assert!(deletion.nodes.contains(&other.id));
    assert!(
        work.nodes_of(WorkNodeKind::UserRead)
            .await
            .expect("reads")
            .is_empty()
    );
}

#[tokio::test]
async fn related_work_cannot_hold_a_user_read_open() {
    let dir = tempfile::tempdir().expect("isolated root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let person = Author::new("developer").expect("person");
    let target = work
        .create_card(
            NewCard {
                key: "referenced-read".into(),
                author: person.clone(),
                title: "Target".into(),
                column: "todo".into(),
                body: "Body".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    let read = work
        .record_user_read(
            &target.id,
            &ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device"),
            UserReadAction::Read,
            &person,
        )
        .await
        .expect("read");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Card,
            key: "allowed-card-ref".into(),
            author: Author::new("builder").expect("agent"),
            body: "Allowed reference".into(),
            to: Vec::new(),
        },
        &[(hylla_work::WorkEdgeKind::RefersTo, target.id.clone())],
    )
    .await
    .expect("ordinary card references remain allowed");
    for edge in [
        hylla_work::WorkEdgeKind::RefersTo,
        hylla_work::WorkEdgeKind::CausedBy,
    ] {
        let before = work.head().await.expect("before").at();
        let referred = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("agent-ref-{}", edge.as_str()),
                    author: Author::new("builder").expect("agent"),
                    body: "Agent reference".into(),
                    to: Vec::new(),
                },
                &[
                    (hylla_work::WorkEdgeKind::On, target.id.clone()),
                    (edge, read.id.clone()),
                ],
            )
            .await;
        assert!(
            matches!(referred, Err(WorkError::IllegalEdge { .. })),
            "{edge:?}: {referred:?}"
        );
        assert_eq!(work.head().await.expect("after").at(), before);
    }
}

#[tokio::test]
async fn related_work_cannot_hold_an_agent_receipt_open() {
    let dir = tempfile::tempdir().expect("isolated root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let agent = Author::new("builder").expect("agent");
    let target = work
        .create_card(
            NewCard {
                key: "receipt-target".into(),
                author: agent.clone(),
                title: "Target".into(),
                column: "todo".into(),
                body: "Body".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    work.record_receipt(&target.id, &agent, hylla_work::ReceiptStage::Received)
        .await
        .expect("receipt");
    let receipt = work
        .nodes_of(WorkNodeKind::Receipt)
        .await
        .expect("receipts")
        .remove(0);
    for edge in [
        hylla_work::WorkEdgeKind::RefersTo,
        hylla_work::WorkEdgeKind::CausedBy,
    ] {
        let before = work.head().await.expect("before").at();
        let referred = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("receipt-ref-{}", edge.as_str()),
                    author: agent.clone(),
                    body: "Agent reference".into(),
                    to: Vec::new(),
                },
                &[
                    (hylla_work::WorkEdgeKind::On, target.id.clone()),
                    (edge, receipt.id.clone()),
                ],
            )
            .await;
        assert!(
            matches!(referred, Err(WorkError::IllegalEdge { .. })),
            "{edge:?}: {referred:?}"
        );
        assert_eq!(work.head().await.expect("after").at(), before);
    }
}

#[tokio::test]
async fn concurrent_retries_keep_one_user_action() {
    let dir = tempfile::tempdir().expect("isolated root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let left = WorkGraph::open_at(&path, &cascade).await.expect("left");
    let right = WorkGraph::open_at(&path, &cascade).await.expect("right");
    let person = Author::new("developer").expect("person");
    let card = left
        .create_card(
            NewCard {
                key: "race-target".into(),
                author: person.clone(),
                title: "Race target".into(),
                column: "todo".into(),
                body: "Body".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    let device = ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device");
    let (a, b) = tokio::join!(
        left.record_user_read(&card.id, &device, UserReadAction::Read, &person),
        right.record_user_read(&card.id, &device, UserReadAction::Read, &person),
    );
    assert_eq!(a.expect("left action").uuid, b.expect("right action").uuid);
    assert_eq!(
        left.nodes_of(WorkNodeKind::UserRead)
            .await
            .expect("actions")
            .len(),
        1
    );
}

#[tokio::test]
async fn clearing_a_notice_closes_its_user_reads_in_the_same_write() {
    let dir = tempfile::tempdir().expect("isolated root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let key = uuid::Uuid::new_v4();
    let notice = work
        .notice_add(hylla_work::NewNotice {
            key,
            source: hylla_work::NoticeSource::Terminal,
            agent: "builder".into(),
            kind: hylla_work::NoticeKind::Attention,
            tab_id: 1,
            leaf_id: 1,
            session: None,
            shell_pid: None,
            title: None,
            question_id: None,
            origin: None,
            read: false,
        })
        .await
        .expect("notice");
    let read = work
        .record_user_read(
            &notice.id,
            &ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device"),
            UserReadAction::Read,
            &Author::new("developer").expect("person"),
        )
        .await
        .expect("read");
    assert_eq!(
        work.notices_clear(&[key])
            .await
            .expect("clear with read satellite"),
        1
    );
    assert!(work.notices().await.expect("notices").is_empty());
    assert!(
        work.nodes_of(WorkNodeKind::UserRead)
            .await
            .expect("reads")
            .is_empty()
    );
    assert!(work.node(&read.id).await.is_err());
    let head = work.head().await.expect("open-window projection");
    assert!(
        head.sources_into(&notice.id, hylla_work::WorkEdgeKind::ReadOf)
            .is_empty()
    );
    assert!(
        !head
            .user_read_state(
                &notice.id,
                &ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device"),
                true
            )
            .expect("retired action is not projected")
            .read
    );
    use futures::TryStreamExt;
    let edges: Vec<_> = work
        .storage()
        .edges(hylla_model::EdgeQuery::default())
        .try_collect()
        .await
        .expect("open edges");
    assert!(edges.is_empty(), "{edges:?}");
    let history: Vec<_> = work
        .storage()
        .nodes(hylla_model::NodeQuery {
            snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(
                hylla_model::Snapshot::committed(0).expect("snapshot"),
            )),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("history");
    let closed = |id: &hylla_model::NodeId| {
        history
            .iter()
            .find(|row| row.core.id == *id)
            .expect("historical row")
            .version
            .snapshot_end
    };
    assert!(closed(&read.id).is_some());
    assert_eq!(closed(&read.id), closed(&notice.id));
}

#[tokio::test]
async fn reading_while_a_notice_clears_never_leaves_an_open_dangling_edge() {
    use futures::TryStreamExt;
    let dir = tempfile::tempdir().expect("isolated root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let person = Author::new("developer").expect("person");
    let device = ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device");
    for _ in 0..20 {
        let key = uuid::Uuid::new_v4();
        let notice = work
            .notice_add(hylla_work::NewNotice {
                key,
                source: hylla_work::NoticeSource::Terminal,
                agent: "builder".into(),
                kind: hylla_work::NoticeKind::Attention,
                tab_id: 1,
                leaf_id: 1,
                session: None,
                shell_pid: None,
                title: None,
                question_id: None,
                origin: None,
                read: false,
            })
            .await
            .expect("notice");
        let keys = [key];
        let (cleared, read) = tokio::join!(
            work.notices_clear(&keys),
            work.record_user_read(&notice.id, &device, UserReadAction::Read, &person),
        );
        assert_eq!(cleared.expect("clear"), 1);
        if let Ok(read) = read {
            assert!(work.node(&read.id).await.is_err());
        }
        let edges: Vec<_> = work
            .storage()
            .edges(hylla_model::EdgeQuery::default())
            .try_collect()
            .await
            .expect("edges");
        for edge in edges {
            for endpoint in [&edge.from, &edge.to] {
                work.storage()
                    .get_node(&edge.scope, endpoint)
                    .await
                    .expect("open endpoint");
            }
        }
    }
}

#[tokio::test]
async fn a_user_read_without_its_typed_record_is_refused_before_storage() {
    let dir = tempfile::tempdir().expect("isolated work root");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("UTF-8 path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let id = serde_json::from_value(serde_json::json!("hylla.work@main/user_read/bare"))
        .expect("node id");
    let kind = WorkNodeKind::of_id(&id).expect("user-read kind");
    let before = work.head().await.expect("before").at();
    let result = work
        .create(
            NewWorkNode {
                kind,
                key: "bare".to_owned(),
                author: Author::new("developer").expect("author"),
                body: "not a typed read".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await;
    assert!(
        matches!(result, Err(WorkError::BadUserRead { .. })),
        "bare read must not land: {result:?}"
    );
    assert_eq!(work.head().await.expect("after").at(), before);
}
