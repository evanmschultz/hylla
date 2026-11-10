//! Every item stores its writer's id beside the name (DL-438 item 5, DL-619
//! item 1), so a name can later move to a new id and history stays true.
//! Real `work.db` and `settings.db` files, through the public surface; every
//! check reads the row back through a second handle that looks up nothing.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_work::{
    Author, Board, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, ReceiptStage, WorkEdgeKind,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct Files {
    _dir: tempfile::TempDir,
    work: Utf8PathBuf,
    settings: Utf8PathBuf,
}

impl Files {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let at = |name: &str| Utf8PathBuf::from_path_buf(dir.path().join(name)).expect("utf8");
        Self {
            work: at("work.db"),
            settings: at("settings.db"),
            _dir: dir,
        }
    }

    async fn settings(&self) -> SettingsDb {
        let db = SettingsDb::open(self.settings.clone())
            .await
            .expect("settings.db");
        db.seed_default_board_aliases().await.expect("aliases");
        db
    }

    /// A handle that writes ids, as every Hylla process does.
    async fn writer(&self) -> WorkGraph {
        WorkGraph::open_at(&self.work, &cascade())
            .await
            .expect("work.db")
            .with_author_ids(self.settings().await)
            .await
            .expect("associate author settings")
    }

    /// A handle that looks up nothing: what it reads is what the row holds.
    async fn reader(&self) -> WorkGraph {
        WorkGraph::open_at(&self.work, &cascade())
            .await
            .expect("work.db")
    }
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

async fn stored_id(files: &Files, node: &WorkNode) -> Option<String> {
    files
        .reader()
        .await
        .node(&node.id)
        .await
        .expect("read back")
        .author
        .id()
        .map(str::to_owned)
}

/// A card, a comment, a question, an answer, a move with its thread line and
/// a receipt each store the id their writer's name means: a bound session's
/// through any alias of it, the person's own kept id, an unbound agent's
/// kept id. What a write hands back is what is stored.
#[tokio::test]
async fn every_kind_of_item_stores_its_writers_id() {
    let files = Files::new();
    let settings = files.settings().await;
    let orch = settings
        .board_identity_bind("orch", "u-orch")
        .await
        .expect("bind")
        .uuid;
    let work = files.writer().await;
    let columns = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");

    let card = work
        .create_card(
            NewCard {
                key: "c1".to_owned(),
                author: who("developer"),
                title: "t".to_owned(),
                column: "ready".to_owned(),
                body: "b".to_owned(),
                to: vec!["orch".to_owned()],
            },
            &columns,
        )
        .await
        .expect("card");
    let person = card.author.id().expect("the person's id").to_owned();
    assert_eq!(
        stored_id(&files, &card).await.as_deref(),
        Some(person.as_str())
    );

    let said = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "said".to_owned(),
                author: who("orchestrator"),
                body: "on it".to_owned(),
                to: vec!["developer".to_owned()],
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    assert_eq!(said.author.as_str(), "orchestrator", "the name as written");
    assert_eq!(
        stored_id(&files, &said).await,
        Some(orch.clone()),
        "through the alias"
    );

    let asked = work
        .ask(
            &card.id,
            NewQuestion {
                key: "q".to_owned(),
                author: who("builder"),
                title: "which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &WorkLimits::resolve(&cascade()).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    let builder = stored_id(&files, &asked)
        .await
        .expect("an unbound agent's id");
    assert_ne!(builder, person);
    assert_ne!(builder, orch);

    let answer = work
        .answer(&asked, who("developer"), "the first")
        .await
        .expect("answer");
    assert_eq!(stored_id(&files, &answer).await, Some(person.clone()));

    let card = work.node(&card.id).await.expect("read");
    let moved = Board::new(&work, &settings)
        .place(&card, &who("hylla-main"), "running", None)
        .await
        .expect("move");
    assert_eq!(
        moved.author.id(),
        Some(orch.as_str()),
        "handed back as stored"
    );
    assert_eq!(stored_id(&files, &moved).await, Some(orch.clone()));
    let head = files.reader().await.head().await.expect("head");
    let line = head
        .sources_into(&card.id, WorkEdgeKind::On)
        .into_iter()
        .map(|id| head.node(&id).expect("entry"))
        .find(|n| n.change.is_some())
        .expect("the move's thread line");
    assert_eq!(line.author.id(), Some(orch.as_str()));

    work.record_receipt(&said.id, &who("developer"), ReceiptStage::Received)
        .await
        .expect("receipt");
    let receipt = files
        .reader()
        .await
        .receipts_of(std::slice::from_ref(&said.id))
        .await
        .expect("receipts")[&said.id][0]
        .clone();
    let reader = files.reader().await;
    let scope = hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("work scope"),
    );
    let metadata = reader
        .storage()
        .work_current_metadata(&scope)
        .await
        .expect("metadata");
    let row = metadata
        .receipts
        .iter()
        .find(|row| row.id == receipt.id)
        .expect("receipt metadata");
    assert_eq!(row.author_id.as_deref(), Some(person.as_str()));
}

/// The kept id row of a writer that never bound a session, as stored.
async fn kept_id(settings: &SettingsDb, name: &str) -> Option<serde_json::Value> {
    settings
        .setting_get(&format!(
            "{}{name}",
            hylla_settings::BOARD_AUTHOR_KEY_PREFIX
        ))
        .await
        .expect("settings read")
        .map(|entry| entry.value)
}

/// A write refused for a bad recipient, a link to nothing, or a bad change
/// keeps no new id for its writer: settings.db is as it was. The same writer's
/// first accepted write then keeps one.
#[tokio::test]
async fn a_refused_write_keeps_no_new_id() {
    let files = Files::new();
    let settings = files.settings().await;
    let columns = DeclaredColumns::new(["todo", "done"]).expect("columns");
    let work = files.writer().await;
    let card = work
        .create_card(
            NewCard {
                key: "c".to_owned(),
                author: who("developer"),
                title: "t".to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("card");

    let comment = |to: Vec<String>, on: hylla_model::NodeId| {
        (
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "said".to_owned(),
                author: who("stranger"),
                body: "hi".to_owned(),
                to,
            },
            on,
        )
    };
    let (bad_to, on) = comment(vec![" padded".to_owned()], card.id.clone());
    let e = work
        .create(bad_to, &[(WorkEdgeKind::On, on)])
        .await
        .expect_err("bad recipient");
    assert!(
        matches!(e, hylla_work::WorkError::BadRecipient { .. }),
        "{e:?}"
    );
    assert_eq!(kept_id(&settings, "stranger").await, None);

    let nowhere = files
        .reader()
        .await
        .id_for(WorkNodeKind::Card, "never-written")
        .expect("id");
    let (dangling, on) = comment(Vec::new(), nowhere);
    work.create(dangling, &[(WorkEdgeKind::On, on)])
        .await
        .expect_err("a link to nothing");
    assert_eq!(kept_id(&settings, "stranger").await, None);

    let e = work
        .change_card(
            &card,
            hylla_work::CardChange {
                column: Some("done".to_owned()),
                ..Default::default()
            },
            Vec::new(),
            hylla_work::ChangeLine {
                author: who("stranger"),
                body: "moved".to_owned(),
                change: hylla_work::BoardChange::Moved {
                    from: "todo".to_owned(),
                    to: "done".to_owned(),
                    position: None,
                    revealed: false,
                    concealed: false,
                },
                to: vec![" padded".to_owned()],
            },
            &columns,
        )
        .await
        .expect_err("bad recipient on a change");
    assert!(
        matches!(e, hylla_work::WorkError::BadRecipient { .. }),
        "{e:?}"
    );
    assert_eq!(kept_id(&settings, "stranger").await, None);

    let (fine, on) = comment(Vec::new(), card.id.clone());
    let said = work
        .create(fine, &[(WorkEdgeKind::On, on)])
        .await
        .expect("accepted");
    assert!(kept_id(&settings, "stranger").await.is_some());
    assert!(said.author.id().is_some());
}

async fn head_node(files: &Files, id: &hylla_model::NodeId) -> WorkNode {
    files.reader().await.node(id).await.expect("node")
}

/// An item written before ids were kept still reads, with no id, and keeps
/// none when a later item by the same name is written with one. Removing a
/// name moves it to a new id; what it wrote before keeps the old one.
#[tokio::test]
async fn old_items_read_as_they_were_and_a_removed_name_moves_to_a_new_id() {
    let files = Files::new();
    let settings = files.settings().await;
    let columns = DeclaredColumns::new(["todo"]).expect("columns");
    let old = files
        .reader()
        .await
        .create_card(
            NewCard {
                key: "old".to_owned(),
                author: who("planner"),
                title: "written before ids".to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("an id-less row");
    assert_eq!(stored_id(&files, &old).await, None);

    let first = settings
        .board_identity_bind("planner", "u-first")
        .await
        .expect("bind")
        .uuid;
    let work = files.writer().await;
    let said = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "first".to_owned(),
                author: who("planner"),
                body: "first session".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, old.id.clone())],
        )
        .await
        .expect("comment");
    assert_eq!(stored_id(&files, &said).await, Some(first.clone()));
    assert_eq!(
        stored_id(&files, &old).await,
        None,
        "the old row is untouched"
    );
    assert_eq!(
        head_node(&files, &old.id).await.title.as_deref(),
        Some("written before ids")
    );

    settings
        .board_identity_remove("planner")
        .await
        .expect("remove");
    let again = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "second".to_owned(),
                author: who("planner"),
                body: "a new session under the same name".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, old.id.clone())],
        )
        .await
        .expect("comment");
    let second = stored_id(&files, &again).await.expect("a new id");
    assert_ne!(second, first, "the name moved to a new id");
    assert_eq!(
        stored_id(&files, &said).await,
        Some(first),
        "history keeps the id it was written under"
    );
}
