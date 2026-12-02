//! Archive cleanup preserves declared owners and ruling sources on real SQLite.

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{NodeQuery, SnapshotPredicate};
use hylla_work::{
    ArchivePurgePolicy, AttachPolicy, AttachmentFile, Author, DeclaredColumns, NewCard,
    NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind,
};

fn declared_policy(
    authors: Vec<String>,
    keys: Vec<String>,
) -> Result<ArchivePurgePolicy, hylla_work::ArchivePurgePolicyError> {
    ArchivePurgePolicy::new(authors, keys).map(|policy| {
        policy
            .with_declaration(hylla_settings::shipped_archive_purge().expect("fixture declaration"))
    })
}

#[tokio::test]
async fn archive_purge_closes_saved_comment_and_answer_drafts_with_their_card() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let target = work
        .create_card(card("drafts-and-purge"), &columns)
        .await
        .expect("card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "draft-question".into(),
                author: author("orch"),
                body: "What should change?".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, target.id.clone())],
        )
        .await
        .expect("question");
    let mut config = Cascade::new();
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let limits = hylla_work::WorkLimits::resolve(&config).expect("limits");
    let targets = [
        hylla_work::DraftTarget::Comment {
            card: target.id.clone(),
        },
        hylla_work::DraftTarget::Answer {
            card: target.id.clone(),
            question: question.id.clone(),
        },
    ];
    let mut saved = Vec::new();
    for draft_target in &targets {
        let draft = work
            .draft_save(
                draft_target,
                hylla_work::DraftText {
                    text: "Unsent words".into(),
                    ..Default::default()
                },
                None,
                &limits,
            )
            .await
            .expect("save draft before archive");
        saved.push(draft);
    }
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let before = work.head().await.expect("before plan").at();
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert_eq!(plan.delete_keys, ["drafts-and-purge"]);
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    assert!(
        !serde_json::to_string(&plan)
            .expect("public plan")
            .contains("Unsent words"),
        "a purge report must not expose draft text"
    );
    assert_eq!(work.head().await.expect("after plan").at(), before);
    for (draft_target, draft) in targets.iter().zip(&saved) {
        assert_eq!(
            work.draft(draft_target).await.expect("planned draft"),
            Some(draft.clone())
        );
    }
    let result = work.execute_archive_purge(&plan).await.expect("purge");
    assert_eq!(result.cards_closed, 1);
    assert!(result.journal_error.is_none());
    for id in [&target.id, &question.id] {
        assert!(matches!(
            work.node(id).await,
            Err(hylla_work::WorkError::Storage(
                hylla_storage::StorageError::NodeNotFound { .. }
            ))
        ));
    }
    for draft_target in &targets {
        assert_eq!(
            work.draft(draft_target).await.expect("purged draft"),
            None,
            "an unsent draft must not outlive its card: {draft_target:?}"
        );
        assert!(matches!(
            work.draft_save(
                draft_target,
                hylla_work::DraftText {
                    text: "A late save".into(),
                    ..Default::default()
                },
                None,
                &limits,
            )
            .await,
            Err(hylla_work::DraftError::Gone)
        ));
    }
    assert!(
        work.nodes_of(WorkNodeKind::Draft)
            .await
            .expect("open draft rows")
            .is_empty(),
        "purge must close draft rows, not only hide their text"
    );
}

#[tokio::test]
async fn archive_purge_planning_without_drafts_does_not_create_cleared_anchors() {
    let (_dir, work) = fixture().await;
    let target = work
        .create_card(
            card("no-drafts"),
            &DeclaredColumns::new(["ready"]).expect("columns"),
        )
        .await
        .expect("card");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let before = work.head().await.expect("before plan").at();
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("read-only plan");
    assert_eq!(plan.delete_keys, ["no-drafts"]);
    assert_eq!(work.head().await.expect("after plan").at(), before);
    assert!(
        work.nodes_of(WorkNodeKind::Draft)
            .await
            .expect("draft rows")
            .is_empty()
    );
    let result = work
        .execute_archive_purge(&plan)
        .await
        .expect("purge without saved drafts");
    assert_eq!(result.cards_closed, 1);
    assert!(
        work.nodes_of(WorkNodeKind::Draft)
            .await
            .expect("closed anchors")
            .is_empty()
    );
}

#[tokio::test]
async fn user_reads_close_with_a_purged_card_without_preserving_its_reader() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let target = work
        .create_card(card("read-and-purge"), &columns)
        .await
        .expect("card");
    let read = work
        .record_user_read(
            &target.id,
            &hylla_work::ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device"),
            hylla_work::UserReadAction::Read,
            &author("developer"),
        )
        .await
        .expect("user read");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert_eq!(plan.delete_keys, ["read-and-purge"]);
    work.execute_archive_purge(&plan)
        .await
        .expect("purge with user reads");
    assert!(work.node(&read.id).await.is_err());
    assert!(
        work.nodes_of(WorkNodeKind::UserRead)
            .await
            .expect("reads")
            .is_empty()
    );
}

#[tokio::test]
async fn sentence_punctuation_does_not_hide_a_full_key_reference() {
    for punctuation in [".", ",", ")", ":"] {
        let (_dir, work) = fixture().await;
        let columns = DeclaredColumns::new(["ready"]).expect("columns");
        let key = "ruling-about-board-2026-10-23";
        let target = work.create_card(card(key), &columns).await.expect("target");
        work.archive_card(&target, author("orch"))
            .await
            .expect("archive");
        let mut live = card("live");
        live.body = format!("Read {key}{punctuation}");
        work.create_card(live, &columns).await.expect("live");
        let plan = work
            .plan_archive_purge(
                &declared_policy(vec!["developer".into()], Vec::new()).expect("policy"),
            )
            .await
            .expect("plan");
        assert!(
            plan.delete_keys.is_empty(),
            "reference ending {punctuation}: {:?}",
            plan.delete_keys
        );
    }
}

#[tokio::test]
async fn archived_descendants_of_a_kept_card_stay_kept() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut config = Cascade::new();
        config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        config
    })
    .expect("limits");
    let parent = work
        .create_card(card("parent"), &columns)
        .await
        .expect("parent");
    let child = work
        .create_card_referencing(
            card("child"),
            &columns,
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
    let grandchild = work
        .create_card_referencing(
            card("grandchild"),
            &columns,
            &limits,
            Vec::new(),
            &[],
            Some(&child.id),
        )
        .await
        .expect("grandchild");
    for node in [&child, &grandchild] {
        work.archive_card(node, author("orch"))
            .await
            .expect("archive");
    }
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert!(plan.delete_keys.is_empty(), "{:?}", plan.delete_keys);
    for key in ["child", "grandchild"] {
        assert!(
            plan.kept
                .iter()
                .find(|card| card.key == key)
                .expect("kept descendant")
                .reasons
                .iter()
                .any(|reason| reason == "child of kept")
        );
    }
}

fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn card(key: &str) -> NewCard {
    NewCard {
        key: key.into(),
        author: author("orch"),
        title: key.into(),
        column: "ready".into(),
        body: "fixture".into(),
        to: Vec::new(),
    }
}

async fn fixture() -> (tempfile::TempDir, WorkGraph) {
    let dir = tempfile::tempdir().expect("fixture directory");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("UTF-8 path");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage declaration"));
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("work declaration"));
    let work = WorkGraph::open_at(&path, &config)
        .await
        .expect("real SQLite");
    (dir, work)
}

#[tokio::test]
async fn private_policy_omission_refuses_without_exposing_or_closing_cards() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready", "hidden"]).expect("columns");
    let mut new = card("private-identity-canary");
    new.column = "hidden".into();
    let node = work.create_card(new, &columns).await.expect("private card");
    work.archive_card(&node, author("orch"))
        .await
        .expect("archive");
    let before = work.head().await.expect("head").at();
    let mut declaration = hylla_settings::shipped_archive_purge().expect("declaration");
    declaration.private_columns.clear();
    let policy = declared_policy(vec!["developer".into()], Vec::new())
        .expect("policy")
        .with_declaration(declaration.clone())
        .with_private_columns(std::collections::BTreeSet::from(["hidden".into()]));
    let error = match work.plan_archive_purge(&policy).await {
        Ok(_) => panic!("inaccessible column omitted from preservation was accepted"),
        Err(error) => error,
    };
    assert!(
        matches!(&error, hylla_work::WorkError::Corrupt { reason, .. }
        if reason == "archive purge policy conflict: private_columns omits an inaccessible column; nothing was deleted")
    );
    assert!(!error.to_string().contains("private-identity-canary"));
    assert_eq!(work.head().await.expect("unchanged").at(), before);
    assert!(work.node(&node.id).await.is_ok());
    declaration.private_columns.insert("hidden".into());
    let accepted = work
        .plan_archive_purge(&policy.with_declaration(declaration))
        .await
        .expect("explicit preservation");
    assert!(accepted.delete_keys.is_empty());
    assert!(
        !serde_json::to_string(&accepted)
            .expect("report")
            .contains("private-identity-canary")
    );
}

#[tokio::test]
async fn disabled_linked_rule_reports_a_conflict_and_refuses_execution() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let target = work
        .create_card(card("target"), &columns)
        .await
        .expect("target");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let source = work
        .create_card(card("live-source"), &columns)
        .await
        .expect("source");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "edge-source".into(),
            author: author("orch"),
            body: "A structured reference.".into(),
            to: Vec::new(),
        },
        &[
            (WorkEdgeKind::On, source.id.clone()),
            (WorkEdgeKind::RefersTo, target.id.clone()),
        ],
    )
    .await
    .expect("reference");
    let mut declaration = hylla_settings::shipped_archive_purge().expect("declaration");
    declaration
        .keep_rules
        .remove(&hylla_settings::ArchiveKeepRule::Linked);
    let policy = declared_policy(vec!["developer".into()], Vec::new())
        .expect("policy")
        .with_declaration(declaration.clone());
    let plan = work
        .plan_archive_purge(&policy)
        .await
        .expect("conflicted plan");
    assert_eq!(plan.delete_keys, ["target"]);
    assert_eq!(
        plan.conflicts,
        ["linked: selection would leave an incoming edge from an open node"]
    );
    let before = work.head().await.expect("head").at();
    let error = work
        .execute_archive_purge(&plan)
        .await
        .expect_err("conflict refuses");
    assert!(
        matches!(error, hylla_work::WorkError::Corrupt { reason, .. } if reason.starts_with("archive purge policy conflicts:"))
    );
    assert_eq!(work.head().await.expect("unchanged").at(), before);
    assert!(work.node(&target.id).await.is_ok());
    declaration
        .keep_rules
        .insert(hylla_settings::ArchiveKeepRule::Linked);
    let accepted = work
        .plan_archive_purge(&policy.with_declaration(declaration))
        .await
        .expect("enabled rule");
    assert!(accepted.delete_keys.is_empty());
    assert!(accepted.conflicts.is_empty());
}

#[tokio::test]
async fn protected_card_authors_do_not_implicitly_protect_commenters() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut owned = card("creator-only");
    owned.author = author("developer");
    let owned = work.create_card(owned, &columns).await.expect("owned card");
    let owned = work
        .revise(&owned, author("orch"), "edited by another author")
        .await
        .expect("edit");
    let commented = work
        .create_card(card("comment-only"), &columns)
        .await
        .expect("other author's card");
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "protected-writer-comment".into(),
                author: author("developer"),
                body: "A discussion, not ownership.".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, commented.id.clone())],
        )
        .await
        .expect("comment");
    for node in [&owned, &commented] {
        work.archive_card(node, author("orch"))
            .await
            .expect("archive");
    }
    let policy =
        declared_policy(vec!["developer".into()], Vec::new()).expect("card-author declaration");
    let plan = work.plan_archive_purge(&policy).await.expect("plan");
    assert_eq!(plan.delete_keys, ["comment-only"]);
    assert_eq!(
        plan.kept
            .iter()
            .map(|entry| entry.key.as_str())
            .collect::<Vec<_>>(),
        ["creator-only"]
    );
    let policy = policy
        .with_commenters(vec!["developer".into()])
        .expect("commenter declaration");
    let kept = work
        .plan_archive_purge(&policy)
        .await
        .expect("commenter plan");
    assert!(kept.delete_keys.is_empty());
    assert_eq!(kept.kept.len(), 2);
    work.revise(&comment, author("orch"), "Edited discussion.")
        .await
        .expect("comment edit");
    let historical = work
        .plan_archive_purge(&policy)
        .await
        .expect("historical commenter");
    assert!(historical.delete_keys.is_empty());
    let authors_only = declared_policy(vec!["developer".into()], Vec::new()).expect("authors");
    assert_eq!(
        work.plan_archive_purge(&authors_only)
            .await
            .expect("authors only")
            .delete_keys,
        ["comment-only"]
    );
    let invalid = policy
        .with_commenters(vec![String::new()])
        .expect_err("invalid commenter");
    assert!(matches!(
        invalid,
        hylla_work::ArchivePurgePolicyError::Commenter(_)
    ));
    assert_eq!(
        invalid.to_string(),
        "invalid preserved commenter: work node author must not be empty"
    );
}

#[tokio::test]
async fn receipts_and_bare_attachments_are_not_authored_thread_participation() {
    let (_dir, work) = fixture().await;
    let files = tempfile::tempdir().expect("attachment project");
    let path = files.path().join("fixture.txt");
    std::fs::write(&path, b"fixture bytes").expect("bytes");
    let file = AttachmentFile::probe(
        &path,
        None,
        &AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit")),
    )
    .expect("file");
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut cards = Vec::new();
    for key in ["receipt-only", "bare-file", "comment-file", "edited-only"] {
        cards.push(work.create_card(card(key), &columns).await.expect("card"));
    }
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "pushed-question".into(),
                author: author("orch"),
                body: "An unanswered question.".into(),
                to: vec!["developer".into()],
            },
            &[(WorkEdgeKind::On, cards[0].id.clone())],
        )
        .await
        .expect("question");
    work.record_receipt(
        &question.id,
        &author("developer"),
        hylla_work::ReceiptStage::Pushed,
    )
    .await
    .expect("receipt");
    work.attach(&cards[1].id, author("developer"), file.clone())
        .await
        .expect("bare attachment");
    work.comment_with_files(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "file-comment".into(),
            author: author("developer"),
            body: "Attached for discussion.".into(),
            to: Vec::new(),
        },
        &cards[2].id,
        vec![hylla_work::NewAttachment {
            file,
            copy_of: None,
        }],
    )
    .await
    .expect("comment and file");
    cards[3] = work
        .revise(
            &cards[3],
            author("developer"),
            "Edited by protected author.",
        )
        .await
        .expect("edit");
    for node in &cards {
        work.archive_card(node, author("orch"))
            .await
            .expect("archive");
    }
    let policy = declared_policy(vec!["developer".into()], Vec::new()).expect("authors");
    let absent = work
        .plan_archive_purge(&policy)
        .await
        .expect("without commenters");
    assert_eq!(
        absent.delete_keys,
        ["bare-file", "comment-file", "receipt-only"]
    );
    let explicit = work
        .plan_archive_purge(
            &policy
                .with_commenters(vec!["developer".into()])
                .expect("commenters"),
        )
        .await
        .expect("with commenters");
    assert_eq!(explicit.delete_keys, ["bare-file", "receipt-only"]);
}

#[test]
fn malformed_preservation_declarations_are_refused() {
    for key in ["", " ruling", "ruling ", "\n"] {
        assert!(declared_policy(vec!["developer".into()], vec![key.into()]).is_err());
    }
    assert!(declared_policy(vec!["".into()], Vec::new()).is_err());
    assert!(matches!(
        declared_policy(Vec::new(), Vec::new()),
        Err(hylla_work::ArchivePurgePolicyError::NoAuthors)
    ));
}

#[tokio::test]
async fn uppercase_prefix_preserves_all_matches_and_unmatched_keys_refuse_execution() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    for key in ["a1b2c3d4-one", "a1b2c3d4-two", "unrelated"] {
        let made = work.create_card(card(key), &columns).await.expect("card");
        work.archive_card(&made, author("orch"))
            .await
            .expect("archive");
    }
    let policy = declared_policy(
        vec!["developer".into()],
        vec!["A1B2C3D4".into(), "missing-ruling".into()],
    )
    .expect("policy");
    let plan = work.plan_archive_purge(&policy).await.expect("plan");
    assert_eq!(plan.delete_keys, ["unrelated"]);
    assert_eq!(plan.kept.len(), 2);
    assert_eq!(plan.unmatched_keys, ["missing-ruling"]);
    let error = work
        .execute_archive_purge(&plan)
        .await
        .expect_err("unmatched ruling refuses");
    assert!(
        matches!(error, hylla_work::WorkError::Corrupt { reason, .. } if reason == "unmatched preservation keys: [\"missing-ruling\"]; nothing was deleted")
    );
    assert_eq!(
        work.head()
            .await
            .expect("unchanged")
            .ids_of(WorkNodeKind::Card)
            .len(),
        3
    );
}

#[tokio::test]
async fn dry_run_keeps_declared_authors_keys_and_prefixes_without_changing_rows() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    for (key, writer, archived) in [
        ("human", "developer", true),
        ("ruling", "orch", true),
        ("a1b2c3d4-1111-4222-8333-444444444444", "orch", true),
        ("unrelated", "orch", true),
        ("active", "orch", false),
    ] {
        let card = work
            .create_card(
                NewCard {
                    key: key.into(),
                    author: author(writer),
                    title: key.into(),
                    column: "ready".into(),
                    body: "owned purge fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("create card");
        if archived {
            let card = work
                .revise(&card, author("orch"), "agent-edited fixture body")
                .await
                .expect("agent edit");
            work.archive_card(&card, author("orch"))
                .await
                .expect("archive");
        }
    }
    let before = work.head().await.expect("head").at();
    let policy = declared_policy(
        vec!["developer".into()],
        vec!["ruling".into(), "a1b2c3d4".into()],
    )
    .expect("declared preservation policy");
    let plan = work.plan_archive_purge(&policy).await.expect("dry run");
    assert_eq!(plan.delete_keys, ["unrelated"]);
    assert_eq!(plan.kept.len(), 4);
    assert_eq!(work.head().await.expect("unchanged head").at(), before);
}

#[tokio::test]
async fn plain_text_mentions_and_protected_thread_writers_preserve_cards() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut cards = Vec::new();
    for key in [
        "live",
        "mentioned",
        "a1b2c3d4-target",
        "human-thread",
        "doomed",
    ] {
        cards.push(work.create_card(card(key), &columns).await.expect("card"));
    }
    for (key, index, writer, body) in [
        ("live-note", 0, "orch", "Read mentioned before proceeding."),
        ("transitive-note", 1, "orch", "The ruling is A1B2C3D4."),
        ("human-note", 3, "developer", "Keep my discussion."),
    ] {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.into(),
                author: author(writer),
                body: body.into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, cards[index].id.clone())],
        )
        .await
        .expect("thread entry");
    }
    for card in &cards[1..] {
        work.archive_card(card, author("orch"))
            .await
            .expect("archive");
    }
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert_eq!(plan.delete_keys, ["doomed", "human-thread"]);
    assert_eq!(plan.kept.len(), 3);
    let explicit = work
        .plan_archive_purge(
            &declared_policy(vec!["developer".into()], Vec::new())
                .expect("policy")
                .with_commenters(vec!["developer".into()])
                .expect("commenters"),
        )
        .await
        .expect("explicit commenters");
    assert_eq!(explicit.delete_keys, ["doomed"]);
    assert_eq!(explicit.kept.len(), 4);
}

#[tokio::test]
async fn an_external_open_comment_reference_preserves_its_archived_target() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let target = work
        .create_card(card("external-target"), &columns)
        .await
        .expect("target");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "external-comment".into(),
            author: author("orch"),
            body: "standalone reference".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::RefersTo, target.id.clone())],
    )
    .await
    .expect("external reference");
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert!(plan.delete_keys.is_empty());
    assert_eq!(plan.kept[0].key, "external-target");
    assert_eq!(
        plan.kept[0].reasons,
        ["referenced by an external open node"]
    );
}

/// Writes an open edge of a kind no build writes from `from` to `to`,
/// straight through storage, as a later build with a new kind would.
async fn write_later_kind_edge(
    work: &WorkGraph,
    from: &hylla_model::NodeId,
    to: &hylla_model::NodeId,
) {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Scope, Snapshot, SnapshotWindow,
    };
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope"));
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("next band");
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: Vec::new(),
            edges: vec![Edge {
                from: from.clone(),
                to: to.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some("kind_from_a_later_build".into()),
                scope,
                algo_provenance: "fixture".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                version: SnapshotWindow::open(at),
                span: None,
            }],
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("edge of a later build's kind");
}

#[tokio::test]
async fn an_external_reference_of_an_unknown_kind_preserves_its_archived_target() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let target = work
        .create_card(card("external-target"), &columns)
        .await
        .expect("target");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let anchor = work
        .create_card(card("anchor"), &columns)
        .await
        .expect("anchor");
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "external-comment".into(),
                author: author("orch"),
                body: "standalone reference".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::RefersTo, anchor.id.clone())],
        )
        .await
        .expect("standalone comment");
    write_later_kind_edge(&work, &comment.id, &target.id).await;
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert!(plan.delete_keys.is_empty(), "{:?}", plan.delete_keys);
    let reasons = plan
        .kept
        .iter()
        .find(|kept| kept.key == "external-target")
        .map(|kept| kept.reasons.clone());
    assert_eq!(
        reasons,
        Some(vec!["referenced by an external open node".to_owned()])
    );
}

/// A live card's own edge of an unknown kind does not keep its archived
/// target through the thread walk, which skips the kind, but the scan of
/// every edge still finds it: the plan reports a conflict and closes nothing.
#[tokio::test]
async fn a_live_cards_edge_of_an_unknown_kind_refuses_the_purge_of_its_target() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let target = work
        .create_card(card("target"), &columns)
        .await
        .expect("target");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let live = work
        .create_card(card("live-source"), &columns)
        .await
        .expect("source");
    write_later_kind_edge(&work, &live.id, &target.id).await;
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("an unknown kind does not fail the plan");
    assert_eq!(
        plan.conflicts,
        ["linked: selection would leave an incoming edge from an open node"]
    );
    let before = work.head().await.expect("head").at();
    let error = work
        .execute_archive_purge(&plan)
        .await
        .expect_err("conflict refuses");
    assert!(
        matches!(error, hylla_work::WorkError::Corrupt { reason, .. } if reason.starts_with("archive purge policy conflicts:"))
    );
    assert_eq!(work.head().await.expect("unchanged").at(), before);
    assert!(work.node(&target.id).await.is_ok());
}

#[tokio::test]
async fn live_child_keeps_its_archived_parent() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let parent = work
        .create_card(card("parent"), &columns)
        .await
        .expect("parent");
    work.archive_card(&parent, author("orch"))
        .await
        .expect("archive");
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut config = Cascade::new();
        config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        config
    })
    .expect("resolved limits");
    work.create_card_referencing(
        card("child"),
        &columns,
        &limits,
        Vec::new(),
        &[],
        Some(&parent.id),
    )
    .await
    .expect("child");
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    assert!(plan.delete_keys.is_empty());
    assert_eq!(plan.kept.len(), 2);
}

#[tokio::test]
async fn private_columns_keep_cards_without_reporting_their_keys_or_source_reasons() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready", "private"]).expect("columns");
    let mut new = card("secret-card-key");
    new.column = "private".into();
    let private = work.create_card(new, &columns).await.expect("private card");
    work.archive_card(&private, author("orch"))
        .await
        .expect("archive");
    let target = work
        .create_card(card("public-target"), &columns)
        .await
        .expect("target");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "private-reference".into(),
            author: author("orch"),
            body: "public-target".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, private.id.clone())],
    )
    .await
    .expect("private thread");
    let mut declaration = hylla_settings::shipped_archive_purge().expect("declaration");
    declaration.private_columns = std::collections::BTreeSet::from(["private".into()]);
    let policy = declared_policy(vec!["developer".into()], Vec::new())
        .expect("policy")
        .with_declaration(declaration)
        .with_private_columns(std::collections::BTreeSet::from(["private".into()]));
    let plan = work.plan_archive_purge(&policy).await.expect("plan");
    assert!(plan.delete_keys.is_empty());
    assert_eq!(plan.kept.len(), 1);
    assert_eq!(plan.kept[0].key, "public-target");
    assert!(
        !serde_json::to_string(&plan)
            .expect("report")
            .contains("secret-card-key")
    );
}

#[tokio::test]
async fn live_thread_links_preserve_archived_targets_transitively_but_not_the_reverse() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut cards = Vec::new();
    for key in ["live", "first", "second", "doomed"] {
        cards.push(
            work.create_card(
                NewCard {
                    key: key.into(),
                    author: author("orch"),
                    title: key.into(),
                    column: "ready".into(),
                    body: "fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card"),
        );
    }
    for (key, from, to) in [
        ("live-link", 0, 1),
        ("transitive-link", 1, 2),
        ("reverse-link", 3, 0),
    ] {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.into(),
                author: author("orch"),
                body: "a reference".into(),
                to: Vec::new(),
            },
            &[
                (WorkEdgeKind::On, cards[from].id.clone()),
                (WorkEdgeKind::RefersTo, cards[to].id.clone()),
            ],
        )
        .await
        .expect("linked comment");
    }
    for card in &cards[1..] {
        work.archive_card(card, author("orch"))
            .await
            .expect("archive");
    }
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("dry run");
    assert_eq!(plan.delete_keys, ["doomed"]);
    assert_eq!(
        plan.kept
            .iter()
            .map(|card| card.key.as_str())
            .collect::<Vec<_>>(),
        ["first", "live", "second"]
    );
}

#[tokio::test]
async fn one_purge_closes_linked_archived_cards_together_and_preserves_history() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut ids = Vec::new();
    for key in ["left", "right"] {
        let card = work
            .create_card(
                NewCard {
                    key: key.into(),
                    author: author("orch"),
                    title: key.into(),
                    column: "ready".into(),
                    body: "fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        work.archive_card(&card, author("orch"))
            .await
            .expect("archive");
        ids.push(card.id);
    }
    for (key, from, to) in [("left-link", 0, 1), ("right-link", 1, 0)] {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.into(),
                author: author("orch"),
                body: "mutual reference".into(),
                to: Vec::new(),
            },
            &[
                (WorkEdgeKind::On, ids[from].clone()),
                (WorkEdgeKind::RefersTo, ids[to].clone()),
            ],
        )
        .await
        .expect("reference");
    }
    let before = work.head().await.expect("head").at();
    let policy = declared_policy(vec!["developer".into()], Vec::new()).expect("policy");
    let plan = work.plan_archive_purge(&policy).await.expect("plan");
    let result = work
        .execute_archive_purge(&plan)
        .await
        .expect("one atomic purge");
    assert_eq!(result.cards_closed, 2);
    assert!(
        work.head()
            .await
            .expect("head")
            .ids_of(WorkNodeKind::Card)
            .is_empty()
    );
    let historic = work
        .storage()
        .nodes(NodeQuery {
            snapshot: Some(SnapshotPredicate::At(before)),
            ..NodeQuery::default()
        })
        .try_collect::<Vec<_>>()
        .await
        .expect("history");
    for id in ids {
        assert!(historic.iter().any(|node| node.core.id == id));
    }
}

#[tokio::test]
async fn a_user_read_after_planning_refuses_the_whole_batch() {
    let (_dir, work) = fixture().await;
    let target = work
        .create_card(
            card("read-after-plan"),
            &DeclaredColumns::new(["ready"]).expect("columns"),
        )
        .await
        .expect("card");
    work.archive_card(&target, author("orch"))
        .await
        .expect("archive");
    let policy = declared_policy(vec!["developer".into()], Vec::new()).expect("policy");
    let plan = work.plan_archive_purge(&policy).await.expect("plan");
    assert_eq!(plan.delete_keys, ["read-after-plan"]);
    let read = work
        .record_user_read(
            &target.id,
            &hylla_work::ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device"),
            hylla_work::UserReadAction::Read,
            &author("developer"),
        )
        .await
        .expect("later read");
    let before = work.head().await.expect("before refusal").at();
    assert!(matches!(
        work.execute_archive_purge(&plan).await,
        Err(hylla_work::WorkError::Storage(
            hylla_storage::StorageError::CasDrift { .. }
        ))
    ));
    assert_eq!(work.head().await.expect("after refusal").at(), before);
    assert!(work.node(&target.id).await.is_ok());
    assert!(work.node(&read.id).await.is_ok());
    let refreshed = work
        .plan_archive_purge(&policy)
        .await
        .expect("refresh plan");
    work.execute_archive_purge(&refreshed)
        .await
        .expect("close current membership");
    assert!(work.node(&target.id).await.is_err());
    assert!(work.node(&read.id).await.is_err());
}

#[tokio::test]
async fn an_unarchived_card_after_planning_refuses_the_whole_batch() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut archived = Vec::new();
    for key in ["unchanged", "restored"] {
        let card = work
            .create_card(
                NewCard {
                    key: key.into(),
                    author: author("orch"),
                    title: key.into(),
                    column: "ready".into(),
                    body: "fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        archived.push(
            work.archive_card(&card, author("orch"))
                .await
                .expect("archive"),
        );
    }
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    work.unarchive_card(&archived[1], author("orch"))
        .await
        .expect("restore");
    let refusal = work
        .execute_archive_purge(&plan)
        .await
        .expect_err("stale selection refuses");
    assert!(matches!(
        refusal,
        hylla_work::WorkError::Storage(hylla_storage::StorageError::CasDrift { .. })
    ));
    for card in archived {
        assert!(
            work.node(&card.id).await.is_ok(),
            "a refused batch closes no card"
        );
    }
}

#[tokio::test]
async fn a_plan_cannot_be_executed_on_another_work_store() {
    let (_left_dir, left) = fixture().await;
    let (_right_dir, right) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let made = left
        .create_card(card("nonempty"), &columns)
        .await
        .expect("card");
    left.archive_card(&made, author("orch"))
        .await
        .expect("archive");
    let policy = declared_policy(vec!["developer".into()], Vec::new()).expect("policy");
    let plan = left.plan_archive_purge(&policy).await.expect("plan");
    assert_eq!(plan.delete_keys, ["nonempty"]);
    let refusal = right
        .execute_archive_purge(&plan)
        .await
        .expect_err("different store");
    assert!(
        matches!(refusal, hylla_work::WorkError::Corrupt { reason, .. } if reason == "archive purge plan belongs to a different work scope")
    );
    let mut altered = plan.clone();
    altered.delete_keys.push("invented".into());
    assert_eq!(
        left.execute_archive_purge(&altered)
            .await
            .expect("pinned selection ignores report tampering")
            .cards_closed,
        1
    );
}

#[tokio::test]
async fn a_new_live_reference_refuses_every_close_in_a_stale_plan() {
    let (_dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let live = work
        .create_card(card("live"), &columns)
        .await
        .expect("live card");
    let mut archived = Vec::new();
    for key in ["left", "right"] {
        let card = work.create_card(card(key), &columns).await.expect("card");
        archived.push(
            work.archive_card(&card, author("orch"))
                .await
                .expect("archive"),
        );
    }
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "new-reference".into(),
            author: author("orch"),
            body: "arrived after planning".into(),
            to: Vec::new(),
        },
        &[
            (WorkEdgeKind::On, live.id),
            (WorkEdgeKind::RefersTo, archived[1].id.clone()),
        ],
    )
    .await
    .expect("new live reference");
    let refusal = work
        .execute_archive_purge(&plan)
        .await
        .expect_err("stale selection refuses");
    assert!(matches!(
        refusal,
        hylla_work::WorkError::Storage(hylla_storage::StorageError::CasDrift { .. })
    ));
    for card in archived {
        assert!(
            work.node(&card.id).await.is_ok(),
            "a stale reference rolls back the batch"
        );
    }
}

#[tokio::test]
async fn committed_attachment_cleanup_is_durable_across_reopen() {
    let (dir, work) = fixture().await;
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let created = work
        .create_card(card("with-file"), &columns)
        .await
        .expect("card");
    let files = tempfile::tempdir().expect("separate attachment project");
    let file_path = files.path().join("owned.txt");
    std::fs::write(&file_path, b"owned fixture bytes").expect("fixture bytes");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit"));
    let file = AttachmentFile::probe(&file_path, None, &policy)
        .expect("probe fixture file")
        .pin_content(None);
    work.attach(&created.id, author("orch"), file)
        .await
        .expect("attach");
    work.archive_card(&created, author("orch"))
        .await
        .expect("archive");
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    work.execute_archive_purge(&plan).await.expect("purge");
    drop(plan);
    drop(work);
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let reopened = WorkGraph::open_at(&path, &config).await.expect("reopen");
    let pending = reopened
        .pending_attachment_cleanup()
        .await
        .expect("durable cleanup");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].files.len(), 1);
    assert_eq!(
        pending[0].files[0].path(),
        file_path
            .canonicalize()
            .expect("canonical fixture path")
            .to_str()
            .expect("UTF-8")
    );
    assert!(
        file_path.exists(),
        "graph commit alone never removes file bytes"
    );
    let settings_path =
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("settings path");
    let settings = hylla_settings::SettingsDb::open(&settings_path)
        .await
        .expect("settings");
    let result = reopened
        .cleanup_purged_attachments(&settings, files.path())
        .await
        .expect("cleanup report");
    assert_eq!(
        result.quarantined.len(),
        0,
        "an original project file is never deleted"
    );
    assert!(file_path.exists());
    assert!(
        reopened
            .pending_attachment_cleanup()
            .await
            .expect("original done")
            .is_empty()
    );
}

#[tokio::test]
async fn cleanup_removes_only_an_unchanged_unreferenced_file_in_the_declared_folder() {
    let (dir, work) = fixture().await;
    let project = tempfile::tempdir().expect("attachment project");
    let root = project.path().canonicalize().expect("project root");
    let folder = root.join(".hylla/attachments");
    std::fs::create_dir_all(&folder).expect("declared folder");
    let path = folder.join("owned.txt");
    std::fs::write(&path, b"owned fixture").expect("fixture bytes");
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("settings path"),
    )
    .await
    .expect("settings");
    settings
        .attachment_folder_for_set(
            root.to_str().expect("root"),
            Some(folder.to_str().expect("folder")),
        )
        .await
        .expect("declare folder");
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let made = work
        .create_card(card("owned-file"), &columns)
        .await
        .expect("card");
    let file = AttachmentFile::probe(
        &path,
        None,
        &AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit")),
    )
    .expect("probe");
    work.attach(&made.id, author("orch"), file)
        .await
        .expect("attach");
    work.archive_card(&made, author("orch"))
        .await
        .expect("archive");
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    work.execute_archive_purge(&plan).await.expect("purge");
    let live = work
        .create_card(card("live-file"), &columns)
        .await
        .expect("live card");
    let shared = AttachmentFile::probe(
        &path,
        None,
        &AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit")),
    )
    .expect("shared probe");
    work.attach(&live.id, author("orch"), shared)
        .await
        .expect("shared live path");
    let shared_report = work
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("shared-file report");
    assert!(shared_report.quarantined.is_empty());
    assert_eq!(shared_report.retained.len(), 1);
    assert!(path.exists());
    work.delete_card(&live)
        .await
        .expect("remove live reference");
    std::fs::write(&path, b"changed fixture").expect("change bytes");
    let refused = work
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("changed-file report");
    assert!(refused.quarantined.is_empty());
    assert_eq!(refused.retained.len(), 1);
    assert!(path.exists());
    assert_eq!(
        work.pending_attachment_cleanup()
            .await
            .expect("still pending")
            .len(),
        1
    );
    std::fs::write(&path, b"owned fixture").expect("restore fixture bytes");
    let cleaned = work
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("cleanup");
    assert_eq!(cleaned.quarantined.len(), 1);
    assert_eq!(cleaned.quarantined[0].0, path.to_str().expect("path"));
    assert_eq!(
        std::fs::read(&cleaned.quarantined[0].1).expect("recoverable bytes"),
        b"owned fixture"
    );
    assert!(!path.exists());
    assert!(
        work.pending_attachment_cleanup()
            .await
            .expect("pending")
            .is_empty()
    );
}

#[tokio::test]
async fn cleanup_retry_finishes_after_one_file_was_already_removed() {
    let (dir, work) = fixture().await;
    let project = tempfile::tempdir().expect("project");
    let root = project.path().canonicalize().expect("root");
    let folder = root.join(".hylla/attachments");
    std::fs::create_dir_all(&folder).expect("folder");
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("path"),
    )
    .await
    .expect("settings");
    settings
        .attachment_folder_for_set(
            root.to_str().expect("root"),
            Some(folder.to_str().expect("folder")),
        )
        .await
        .expect("declare folder");
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let made = work
        .create_card(card("two-files"), &columns)
        .await
        .expect("card");
    let paths = [folder.join("first.txt"), folder.join("second.txt")];
    for path in &paths {
        std::fs::write(path, b"original").expect("fixture bytes");
        let file = AttachmentFile::probe(
            path,
            None,
            &AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit")),
        )
        .expect("probe");
        work.attach(&made.id, author("orch"), file)
            .await
            .expect("attach");
    }
    work.archive_card(&made, author("orch"))
        .await
        .expect("archive");
    let plan = work
        .plan_archive_purge(&declared_policy(vec!["developer".into()], Vec::new()).expect("policy"))
        .await
        .expect("plan");
    work.execute_archive_purge(&plan).await.expect("purge");
    std::fs::write(&paths[1], b"changed").expect("change second file");
    let first = work
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("partial cleanup");
    assert_eq!(first.quarantined.len(), 1);
    assert_eq!(first.retained.len(), 1);
    std::fs::write(&paths[1], b"original").expect("restore second file");
    let retry = work
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("retry");
    assert_eq!(retry.quarantined.len(), 1);
    assert!(
        retry.retained.is_empty(),
        "an already removed file must not block retry: {retry:?}"
    );
    assert!(
        work.pending_attachment_cleanup()
            .await
            .expect("pending")
            .is_empty()
    );
}
