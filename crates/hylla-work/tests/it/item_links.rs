//! An item's links are data beside its text: a linked file becomes one of the card's attachments,
//! once; a linked card or comment is a `refers_to` edge; a person is tagged only when already on
//! the card, by id; and a file pinned to a commit is opened as that commit holds it, whatever the
//! disk holds now.
//!
//! Real git repositories written through gix, real `work.db` and
//! `settings.db` files, real files on disk.

use std::num::NonZeroU64;
use std::path::Path;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_model::{Edge, EdgeQuery, NodeId, Snapshot, SnapshotPredicate};
use hylla_settings::{AttachmentFolderDefault, AttachmentLimits, BoardNames, SettingsDb};
use hylla_work::{
    AttachPolicy, Author, BoardChange, CardChange, ChangeLine, DeclaredColumns, EntryMeta,
    ItemLinks, LineRange, Link, LinkError, LinkPin, LinkTarget, NewCard, NewLink, NewLinkTarget,
    NewWorkNode, PinnedFile, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, pin_file,
};
use uuid::Uuid;

const MAX: u64 = 1024 * 1024;
const FILE: &str = "src/attachment.rs";
const PLANNER: &str = "0b7a4e9e-3a52-4c5e-9d0e-6f1a2b3c4d5e";
const BUILDER: &str = "6c1f2d3e-4b5a-4978-8a6b-5c4d3e2f1a0b";

fn policy() -> AttachPolicy {
    AttachPolicy::new(NonZeroU64::new(MAX).expect("non-zero"))
}

fn by(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn numbered(n: usize) -> Vec<u8> {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<String>()
        .into_bytes()
}

fn range(start: u32, end: u32) -> Option<LineRange> {
    Some(LineRange::new(start, end).expect("range"))
}

/// A project repository with one committed file, a card on the board, and
/// the two databases, with `planner` and `builder` bound to known ids.
struct World {
    _dir: tempfile::TempDir,
    repo: GitRepo,
    work: WorkGraph,
    settings: SettingsDb,
    card: WorkNode,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let root = base.join("project");
        std::fs::create_dir(&root).expect("project");
        let repo = GitRepo::init(&root);
        let files: [(&str, &[u8]); 2] = [(FILE, &numbered(600)), ("README.md", b"# Links\n")];
        repo.commit("main", None, &files);
        repo.checkout("main", &files);
        let data = base.join("data");
        std::fs::create_dir(&data).expect("data");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
        let work = WorkGraph::open_at(
            &Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8"),
            &cascade,
        )
        .await
        .expect("work.db");
        let settings =
            SettingsDb::open(Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("utf8"))
                .await
                .expect("settings.db");
        settings
            .attachment_limits_set(&AttachmentLimits {
                max_bytes: NonZeroU64::new(MAX).expect("non-zero"),
            })
            .await
            .expect("limits");
        settings
            .attachment_folder_default_set(&AttachmentFolderDefault {
                in_repo: ".hylla/attachments".to_owned(),
            })
            .await
            .expect("default folder");
        for (name, id) in [("planner", PLANNER), ("builder", BUILDER)] {
            settings.board_identity_bind(name, id).await.expect("bound");
        }
        let card = work
            .create_card(
                NewCard {
                    key: "links".into(),
                    author: by("orchestrator"),
                    title: "Links".into(),
                    column: "todo".into(),
                    body: "see".into(),
                    to: vec!["builder".to_owned()],
                },
                &DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        Self {
            _dir: dir,
            repo,
            work,
            settings,
            card,
        }
    }

    fn path(&self, repo_path: &str) -> String {
        self.repo
            .root()
            .join(repo_path)
            .to_str()
            .expect("utf8")
            .to_owned()
    }

    async fn pin(&self, repo_path: &str, lines: Option<LineRange>) -> PinnedFile {
        pin_file(
            &self.work,
            &self.settings,
            self.repo.root().to_str().expect("utf8"),
            &self.path(repo_path),
            lines,
            Some("main"),
        )
        .await
        .expect("pinned")
    }

    async fn names(&self) -> BoardNames {
        self.settings.board_names().await.expect("names")
    }

    async fn links(&self, links: Vec<NewLink>) -> ItemLinks {
        ItemLinks {
            links,
            names: self.names().await,
        }
    }

    async fn comment(
        &self,
        key: &str,
        to: &[&str],
        links: Vec<NewLink>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        self.work
            .entry_with_links(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: key.to_owned(),
                    author: by("developer"),
                    body: linked_text(&links),
                    to: to.iter().map(|s| (*s).to_owned()).collect(),
                },
                &self.card.id,
                Vec::new(),
                EntryMeta::default(),
                self.links(links).await,
            )
            .await
    }

    /// Whether a comment under `key` was written.
    async fn written(&self, key: &str) -> bool {
        let id = self.work.id_for(WorkNodeKind::Comment, key).expect("an id");
        self.work.node(&id).await.is_ok()
    }

    async fn attachment_count(&self) -> usize {
        self.work
            .nodes_of(WorkNodeKind::Attachment)
            .await
            .expect("attachments")
            .len()
    }

    /// Edits the card, as it reads now, to hold exactly `links`, changing
    /// nothing else.
    async fn edit_links(&self, links: Vec<NewLink>) -> Result<WorkNode, WorkError> {
        self.edit_links_on(&self.card.id, links).await
    }

    /// Edits the card `id`, as it reads now, to hold exactly `links`.
    async fn edit_links_on(&self, id: &NodeId, links: Vec<NewLink>) -> Result<WorkNode, WorkError> {
        let now = self.work.node(id).await.expect("the card");
        let text = linked_text(&links);
        self.work
            .change_card_with_links(
                &now,
                CardChange {
                    body: (text != now.body).then_some(text),
                    ..Default::default()
                },
                ChangeLine {
                    author: by("developer"),
                    body: "Edited the links.".to_owned(),
                    change: BoardChange::Edited {
                        title: false,
                        body: false,
                    },
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["todo"]).expect("columns"),
                self.links(links).await,
            )
            .await
    }

    /// Every `refers_to` row from the card since it was made, open or
    /// closed, as stored.
    async fn refers_rows(&self) -> Vec<Edge> {
        let made = self.work.history(&self.card.id).await.expect("history")[0]
            .window
            .snapshot_start;
        let rows: Vec<Edge> = self
            .work
            .storage()
            .edges(EdgeQuery {
                from: Some(self.card.id.clone()),
                snapshot: Some(SnapshotPredicate::AtOrAfter(made)),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await
            .expect("edges");
        rows.into_iter()
            .filter(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::RefersTo.as_str()))
            .collect()
    }

    /// The window the card's version at HEAD opened at.
    async fn head_start(&self) -> Snapshot {
        self.work
            .history(&self.card.id)
            .await
            .expect("history")
            .last()
            .expect("a version")
            .window
            .snapshot_start
    }

    /// How many board-change lines the card's thread holds.
    async fn change_lines(&self) -> usize {
        let head = self.work.head().await.expect("head");
        head.sources_into(&self.card.id, WorkEdgeKind::On)
            .iter()
            .filter(|id| head.node(id).expect("entry").change.is_some())
            .count()
    }
}

fn linked_text(links: &[NewLink]) -> String {
    links
        .iter()
        .map(|l| format!("see [the lines](./ref/{}) ", l.key))
        .collect()
}

fn link(key: &str, target: NewLinkTarget) -> NewLink {
    NewLink {
        key: key.to_owned(),
        target,
    }
}

fn file(pinned: PinnedFile, lines: Option<LineRange>) -> NewLinkTarget {
    NewLinkTarget::File {
        pinned: Box::new(pinned),
        lines,
    }
}

fn person(id: &str) -> NewLinkTarget {
    NewLinkTarget::Person(Uuid::parse_str(id).expect("uuid"))
}

/// The linked file is in the card's files, pinned to its commit, and a
/// second link to the same file at the same commit adds nothing.
#[tokio::test]
async fn a_linked_file_is_attached_once_and_a_second_link_reuses_it() {
    let w = World::new().await;
    let (comment, added) = w
        .comment(
            "c1",
            &[],
            vec![link(
                "r1",
                file(w.pin(FILE, range(540, 585)).await, range(540, 585)),
            )],
        )
        .await
        .expect("the comment and its file");
    assert_eq!(
        added.len(),
        1,
        "the linked file is attached with the comment"
    );
    let attached = &added[0];
    assert!(matches!(
        attached.attachment.as_ref().and_then(|f| f.pinned()),
        Some(LinkPin::Git { .. })
    ));
    assert_eq!(
        comment.links,
        vec![Link {
            key: "r1".to_owned(),
            target: LinkTarget::File {
                attachment: attached.id.clone(),
                lines: range(540, 585),
            },
        }]
    );
    assert_eq!(
        w.work.node(&comment.id).await.expect("read back").links,
        comment.links,
        "the links are stored, not only returned"
    );
    let on_comment = w.work.attachments_of(&comment.id).await.expect("files");
    assert_eq!(
        on_comment.iter().map(|n| &n.id).collect::<Vec<_>>(),
        vec![&attached.id]
    );

    let (again, more) = w
        .comment(
            "c2",
            &[],
            vec![link(
                "r1",
                file(w.pin(FILE, range(1, 3)).await, range(1, 3)),
            )],
        )
        .await
        .expect("a second link to the same file");
    assert!(more.is_empty(), "no second attachment: {more:?}");
    assert_eq!(
        again.links[0].target,
        LinkTarget::File {
            attachment: attached.id.clone(),
            lines: range(1, 3),
        }
    );
    assert_eq!(w.attachment_count().await, 1);

    // Two links to one file in one item are one attachment too.
    let (_, both) = w
        .comment(
            "c3",
            &[],
            vec![
                link("a", file(w.pin("README.md", None).await, None)),
                link(
                    "b",
                    file(w.pin("README.md", range(1, 1)).await, range(1, 1)),
                ),
            ],
        )
        .await
        .expect("two links to one new file");
    assert_eq!(both.len(), 1, "{both:?}");
    assert_eq!(w.attachment_count().await, 2);
}

/// A linked card or comment is a `refers_to` edge from the item; a target
/// of the wrong kind, or one that does not exist, refuses the whole write.
#[tokio::test]
async fn a_linked_card_or_comment_is_a_refers_to_edge() {
    let w = World::new().await;
    let (first, _) = w.comment("c1", &[], Vec::new()).await.expect("first");
    let (second, _) = w
        .comment(
            "c2",
            &[],
            vec![
                link("card", NewLinkTarget::Card(w.card.id.clone())),
                link("c", NewLinkTarget::Comment(first.id.clone())),
                link("again", NewLinkTarget::Card(w.card.id.clone())),
            ],
        )
        .await
        .expect("links to a card and a comment");
    let refers: Vec<_> = w
        .work
        .edges_from(&second.id)
        .await
        .expect("edges")
        .into_iter()
        .filter(|e| e.kind == WorkEdgeKind::RefersTo)
        .map(|e| e.to)
        .collect();
    assert_eq!(refers.len(), 2, "one edge per target: {refers:?}");
    assert!(refers.contains(&w.card.id) && refers.contains(&first.id));

    let wrong = w
        .comment(
            "c3",
            &[],
            vec![link("x", NewLinkTarget::Card(first.id.clone()))],
        )
        .await;
    assert!(
        matches!(
            wrong,
            Err(WorkError::Link(LinkError::WrongTarget {
                found: WorkNodeKind::Comment,
                ..
            }))
        ),
        "{wrong:?}"
    );
    let missing = w
        .comment(
            "c4",
            &[],
            vec![link(
                "x",
                NewLinkTarget::Comment(w.work.id_for(WorkNodeKind::Comment, "nope").expect("id")),
            )],
        )
        .await;
    assert!(
        matches!(missing, Err(WorkError::UnknownRef { .. })),
        "{missing:?}"
    );
    assert!(!w.written("c3").await && !w.written("c4").await);
}

/// An edit of the card's links moves its `refers_to` edges in the same write
/// as the edit: a card it now links cannot be deleted, and once the link is
/// edited away it can. Each edge opens, and closes, at the very version of
/// the card that made the change, so no reader sees the one without the
/// other.
#[tokio::test]
async fn a_card_edit_moves_its_refers_to_edges_in_the_same_write() {
    let w = World::new().await;
    let columns = DeclaredColumns::new(["todo"]).expect("columns");
    let other = w
        .work
        .create_card(
            NewCard {
                key: "other".into(),
                author: by("orchestrator"),
                title: "Other".into(),
                column: "todo".into(),
                body: "linked".into(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("other card");

    w.edit_links(vec![link("o", NewLinkTarget::Card(other.id.clone()))])
        .await
        .expect("an edit linking the other card");
    let linked_at = w.head_start().await;
    let rows = w.refers_rows().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].to, other.id);
    assert_eq!(
        (rows[0].version.snapshot_start, rows[0].version.snapshot_end),
        (linked_at, None),
        "the edge opens with the version that links it"
    );
    let held = w.work.delete_card(&other).await;
    assert!(
        matches!(&held, Err(WorkError::StillReferenced { node, by })
            if *node == other.id && by.contains(&w.card.id)),
        "{held:?}"
    );

    w.edit_links(Vec::new())
        .await
        .expect("an edit removing the link");
    let unlinked_at = w.head_start().await;
    let rows = w.refers_rows().await;
    assert_eq!(
        rows.len(),
        1,
        "the edge closes, nothing new opens: {rows:?}"
    );
    assert_eq!(
        (rows[0].version.snapshot_start, rows[0].version.snapshot_end),
        (linked_at, Some(unlinked_at)),
        "the edge closes with the version that drops the link"
    );
    let other = w
        .work
        .node(&other.id)
        .await
        .expect("other, as it reads now");
    w.work
        .delete_card(&other)
        .await
        .expect("nothing links the other card now");
}

/// The open `refers_to` targets of `id`.
async fn refers_from(work: &WorkGraph, id: &NodeId) -> Vec<NodeId> {
    work.edges_from(id)
        .await
        .expect("edges")
        .into_iter()
        .filter(|e| e.kind == WorkEdgeKind::RefersTo)
        .map(|e| e.to)
        .collect()
}

/// A card made referring to `related` work nodes keeps those edges whatever
/// its links do: linking a related card and then editing the link away
/// leaves the related edge open and the card undeletable, while an edge a
/// link opened on the same card still closes with its link.
#[tokio::test]
async fn a_related_edge_outlives_a_link_to_the_same_card() {
    let w = World::new().await;
    let columns = DeclaredColumns::new(["todo"]).expect("columns");
    let limits = hylla_work::WorkLimits::resolve(&shipped_limits()).expect("limits");
    let new = |key: &str| NewCard {
        key: key.into(),
        author: by("orchestrator"),
        title: key.into(),
        column: "todo".into(),
        body: "a card".into(),
        to: Vec::new(),
    };
    let x = w.work.create_card(new("x"), &columns).await.expect("x");
    let y = w.work.create_card(new("y"), &columns).await.expect("y");
    let b = w
        .work
        .create_card_referencing(
            new("b"),
            &columns,
            &limits,
            Vec::new(),
            std::slice::from_ref(&x.id),
            None,
        )
        .await
        .expect("b, related to x");

    w.edit_links_on(
        &b.id,
        vec![
            link("x", NewLinkTarget::Card(x.id.clone())),
            link("y", NewLinkTarget::Card(y.id.clone())),
        ],
    )
    .await
    .expect("b links x and y");
    let mut both = refers_from(&w.work, &b.id).await;
    both.sort();
    let mut expected = vec![x.id.clone(), y.id.clone()];
    expected.sort();
    assert_eq!(both, expected, "one edge per target");

    w.edit_links_on(&b.id, Vec::new())
        .await
        .expect("b's links edited away");
    assert_eq!(
        refers_from(&w.work, &b.id).await,
        vec![x.id.clone()],
        "the related edge stays and the link-made one closes"
    );
    let x_now = w.work.node(&x.id).await.expect("x");
    let held = w.work.delete_card(&x_now).await;
    assert!(
        matches!(&held, Err(WorkError::StillReferenced { node, by })
            if *node == x.id && by.contains(&b.id)),
        "{held:?}"
    );
    let y_now = w.work.node(&y.id).await.expect("y");
    w.work
        .delete_card(&y_now)
        .await
        .expect("nothing refers to y once its link is gone");
}

/// An edit that changes nothing writes nothing: no new version of the card,
/// no thread line.
#[tokio::test]
async fn an_edit_that_changes_nothing_writes_nothing() {
    let w = World::new().await;
    let (first, _) = w.comment("c1", &[], Vec::new()).await.expect("a comment");
    let links = || vec![link("c", NewLinkTarget::Comment(first.id.clone()))];
    let edited = w.edit_links(links()).await.expect("an edit linking");
    let versions = w.work.history(&w.card.id).await.expect("history").len();
    let lines = w.change_lines().await;

    let again = w.edit_links(links()).await.expect("the same links again");
    assert_eq!(again.uuid, edited.uuid, "the version read is the one kept");
    assert_eq!(
        w.work.history(&w.card.id).await.expect("history").len(),
        versions,
        "no new version"
    );
    assert_eq!(w.change_lines().await, lines, "no thread line");
}

/// A person is tagged only once on the card, or when the item tagging them
/// is sent to them: a comment naming `planner` in its own `to` tags
/// `planner`; a later one sent to no one still can, since `planner` is on
/// the card now.
#[tokio::test]
async fn a_tag_is_only_for_someone_already_on_the_card() {
    let w = World::new().await;
    let stranger = Uuid::new_v4().to_string();
    let refused = w
        .comment("c1", &[], vec![link("p", person(&stranger))])
        .await;
    assert!(
        matches!(refused, Err(WorkError::Link(LinkError::NotOnCard { .. }))),
        "{refused:?}"
    );
    assert!(!w.written("c1").await);

    let (tagged, _) = w
        .comment("c2", &[], vec![link("p", person(BUILDER))])
        .await
        .expect("builder is on the card: the card names them");
    assert_eq!(
        tagged.links[0].target,
        LinkTarget::Person {
            id: Uuid::parse_str(BUILDER).expect("uuid")
        }
    );

    let own = w.comment("c3", &[], vec![link("p", person(PLANNER))]).await;
    assert!(
        matches!(own, Err(WorkError::Link(LinkError::NotOnCard { .. }))),
        "planner is not on the card and this is not sent to them: {own:?}"
    );
    assert!(!w.written("c3").await);
    w.comment("c4", &["planner"], vec![link("p", person(PLANNER))])
        .await
        .expect("a comment sent to planner tags planner");
    w.comment("c5", &[], vec![link("p", person(PLANNER))])
        .await
        .expect("planner is on the card now");
}

/// An item's own recipients count as on the card for its links:
/// a new card, and a comment, may tag whom they are sent to. Someone it
/// is not sent to and who is not on the card still may not be tagged.
#[tokio::test]
async fn an_items_own_recipients_can_be_tagged() {
    let w = World::new().await;
    let columns = DeclaredColumns::new(["todo"]).expect("columns");
    let (card, _) = w
        .work
        .create_card_with_links(
            NewCard {
                key: "draft".into(),
                author: by("developer"),
                title: "Draft".into(),
                column: "todo".into(),
                body: "ask [@builder](./ref/p)".into(),
                to: vec!["builder".to_owned()],
            },
            &columns,
            Vec::new(),
            w.links(vec![link("p", person(BUILDER))]).await,
        )
        .await
        .expect("a new card tags whom it is sent to");
    assert_eq!(
        card.links[0].target,
        LinkTarget::Person {
            id: Uuid::parse_str(BUILDER).expect("uuid")
        }
    );
    w.comment("c1", &["planner"], vec![link("p", person(PLANNER))])
        .await
        .expect("a comment tags whom it is sent to");
    let stranger = Uuid::new_v4().to_string();
    let refused = w
        .comment("c2", &["planner"], vec![link("p", person(&stranger))])
        .await;
    assert!(
        matches!(refused, Err(WorkError::Link(LinkError::NotOnCard { .. }))),
        "{refused:?}"
    );
}

/// A link to a comment names the card the comment is on, and
/// an answer's link names the card its question is on.
#[tokio::test]
async fn a_comment_link_names_its_card() {
    let w = World::new().await;
    let (first, _) = w.comment("c1", &[], Vec::new()).await.expect("comment");
    let (second, _) = w
        .comment(
            "c2",
            &[],
            vec![link("r", NewLinkTarget::Comment(first.id.clone()))],
        )
        .await
        .expect("a link to the comment");
    assert_eq!(
        second.links[0].target,
        LinkTarget::Comment {
            id: first.id.clone(),
            card: Some(w.card.id.clone()),
        }
    );
    let read = w.work.node(&second.id).await.expect("read back");
    assert_eq!(read.links, second.links, "stored as made");
}

/// A person target is an id: a name alone does not decode, so no stored
/// link can mean whoever holds the name later.
#[test]
fn a_person_target_by_name_alone_does_not_decode() {
    let by_name = serde_json::json!({"key": "p", "target": {"kind": "person", "name": "planner"}});
    assert!(serde_json::from_value::<Link>(by_name).is_err());
    let not_an_id = serde_json::json!({"key": "p", "target": {"kind": "person", "id": "planner"}});
    assert!(serde_json::from_value::<Link>(not_an_id).is_err());
    let by_id = serde_json::json!({"key": "p", "target": {"kind": "person", "id": PLANNER}});
    assert!(serde_json::from_value::<Link>(by_id).is_ok());
}

/// Every key is one the text's `./ref/<key>` can name, once per item; a
/// refused key writes nothing, its file included.
#[tokio::test]
async fn keys_are_nameable_and_unique_within_an_item() {
    let w = World::new().await;
    for (key, links) in [
        (
            "c1",
            vec![
                link("r1", NewLinkTarget::Card(w.card.id.clone())),
                link("r1", file(w.pin(FILE, None).await, None)),
            ],
        ),
        (
            "c2",
            vec![link("r 1", NewLinkTarget::Card(w.card.id.clone()))],
        ),
        ("c3", vec![link("", NewLinkTarget::Card(w.card.id.clone()))]),
    ] {
        let refused = w.comment(key, &[], links).await;
        assert!(
            matches!(
                refused,
                Err(WorkError::Link(
                    LinkError::DuplicateKey { .. } | LinkError::BadKey { .. }
                ))
            ),
            "{key}: {refused:?}"
        );
        assert!(!w.written(key).await);
    }
    assert_eq!(
        w.attachment_count().await,
        0,
        "a refused write attaches nothing"
    );
}

/// Lines past the pinned file's end are refused at write, before anything
/// lands.
#[tokio::test]
async fn lines_past_the_pinned_end_are_refused() {
    let w = World::new().await;
    let refused = w
        .comment(
            "c1",
            &[],
            vec![link("r1", file(w.pin(FILE, None).await, range(9000, 9000)))],
        )
        .await;
    assert!(
        matches!(
            refused,
            Err(WorkError::Link(LinkError::LinesPastPin { lines: 600, .. }))
        ),
        "{refused:?}"
    );
    assert!(!w.written("c1").await);
    assert_eq!(w.attachment_count().await, 0);
}

/// A new card and an answer carry links as a comment does.
#[tokio::test]
async fn a_new_card_and_an_answer_carry_links() {
    let w = World::new().await;
    let columns = DeclaredColumns::new(["todo"]).expect("columns");
    let (card, added) = w
        .work
        .create_card_with_links(
            NewCard {
                key: "second".into(),
                author: by("developer"),
                title: "Second".into(),
                column: "todo".into(),
                body: "[the code](./ref/r1) [card](./ref/c)".into(),
                to: Vec::new(),
            },
            &columns,
            Vec::new(),
            w.links(vec![
                link("r1", file(w.pin(FILE, range(2, 4)).await, range(2, 4))),
                link("c", NewLinkTarget::Card(w.card.id.clone())),
            ])
            .await,
        )
        .await
        .expect("a card with links");
    assert_eq!(added.len(), 1);
    assert_eq!(card.links.len(), 2);
    assert_eq!(
        w.work.attachments_of(&card.id).await.expect("files").len(),
        1
    );
    let limits = hylla_work::WorkLimits::resolve(&shipped_limits()).expect("limits");
    let mirror = w
        .work
        .ask_about_card(&card, by("developer"), &limits, None)
        .await
        .expect("mirror of a linked card");
    assert_eq!(mirror.body, card.body);
    assert!(mirror.links.is_empty());
    // No one is on a card before it is made but whom it is sent to.
    let tag = w
        .work
        .create_card_with_links(
            NewCard {
                key: "third".into(),
                author: by("developer"),
                title: "Third".into(),
                column: "todo".into(),
                body: String::new(),
                to: vec!["planner".to_owned()],
            },
            &columns,
            Vec::new(),
            w.links(vec![link("p", person(BUILDER))]).await,
        )
        .await;
    assert!(
        matches!(tag, Err(WorkError::Link(LinkError::NotOnCard { .. }))),
        "{tag:?}"
    );

    let question = w
        .work
        .ask(
            &w.card.id,
            hylla_work::NewQuestion {
                key: "q1".into(),
                author: by("builder"),
                title: "Which lines?".into(),
                body: "Which lines?".into(),
                refs: Vec::new(),
                to: vec!["developer".to_owned()],
                terminal: None,
            },
            &hylla_work::WorkLimits::resolve(&shipped_limits()).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    let answer = w
        .work
        .answer_with_links(
            &question,
            by("developer"),
            "[these](./ref/r1)",
            vec!["builder".to_owned()],
            w.links(vec![link(
                "r1",
                file(w.pin(FILE, range(7, 9)).await, range(7, 9)),
            )])
            .await,
        )
        .await
        .expect("an answer with a link");
    let read = w.work.node(&answer.id).await.expect("read back");
    assert_eq!(read.links.len(), 1);
    let LinkTarget::File { attachment, .. } = &read.links[0].target else {
        panic!("a file link: {:?}", read.links);
    };
    assert_eq!(
        w.work.attachments_of(&answer.id).await.expect("files")[0].id,
        *attachment,
        "the file it links is attached to the answer"
    );
}

/// A card made with corpus refs, related work nodes, a parent and links lands all of them in one
/// write. A link and a related ref naming the same target would share one edge, and an edit
/// dropping the link could not tell whose it was, so that card is refused with nothing written.
#[tokio::test]
async fn a_card_made_with_links_and_related_refs_keeps_each_apart() {
    let w = World::new().await;
    let columns = DeclaredColumns::new(["todo"]).expect("columns");
    let limits = hylla_work::WorkLimits::resolve(&shipped_limits()).expect("limits");
    let new = |key: &str| NewCard {
        key: key.into(),
        author: by("orchestrator"),
        title: key.into(),
        column: "todo".into(),
        body: "[the code](./ref/r1)".into(),
        to: Vec::new(),
    };
    let err = w
        .work
        .create_card(new("x"), &columns)
        .await
        .expect_err("dangling reference");
    assert!(err.to_string().contains("Missing from links: r1."));
    let x = w
        .work
        .create_card(
            NewCard {
                body: "Target".into(),
                ..new("x")
            },
            &columns,
        )
        .await
        .expect("x");
    let (card, added) = w
        .work
        .create_card_linking(
            new("both"),
            &columns,
            &limits,
            Vec::new(),
            std::slice::from_ref(&x.id),
            Some(&w.card.id),
            w.links(vec![link(
                "r1",
                file(w.pin(FILE, range(2, 4)).await, range(2, 4)),
            )])
            .await,
        )
        .await
        .expect("a card with a related ref, a parent and a link");
    assert_eq!(added.len(), 1, "the linked file is attached with the card");
    assert_eq!(card.links.len(), 1);
    assert_eq!(refers_from(&w.work, &card.id).await, vec![x.id.clone()]);

    let shared = w
        .work
        .create_card_linking(
            new("shared"),
            &columns,
            &limits,
            Vec::new(),
            std::slice::from_ref(&x.id),
            None,
            w.links(vec![link("x", NewLinkTarget::Card(x.id.clone()))])
                .await,
        )
        .await;
    assert!(
        matches!(&shared, Err(WorkError::Link(LinkError::AlsoRelated { id })) if *id == x.id),
        "{shared:?}"
    );
    let id = w.work.id_for(WorkNodeKind::Card, "shared").expect("id");
    assert!(w.work.node(&id).await.is_err(), "nothing was written");
}

/// A follow-up question and an escalation carry links as a comment does: the file is attached to
/// the item, and the escalation is still an escalation.
#[tokio::test]
async fn a_follow_up_and_an_escalation_carry_links() {
    let w = World::new().await;
    let limits = hylla_work::WorkLimits::resolve(&shipped_limits()).expect("limits");
    let question = w
        .work
        .ask(
            &w.card.id,
            hylla_work::NewQuestion {
                key: "q1".into(),
                author: by("builder"),
                title: "Which lines?".into(),
                body: "Which lines?".into(),
                refs: Vec::new(),
                to: vec!["developer".to_owned()],
                terminal: None,
            },
            &limits,
            &[],
        )
        .await
        .expect("question");
    let follow_up = w
        .work
        .follow_up_with_links(
            &question.id,
            hylla_work::NewQuestion {
                key: "q2".into(),
                author: by("orchestrator"),
                title: "These?".into(),
                body: "[these](./ref/r1)".into(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits,
            &[],
            w.links(vec![link(
                "r1",
                file(w.pin(FILE, range(7, 9)).await, range(7, 9)),
            )])
            .await,
        )
        .await
        .expect("a follow-up with a link");
    assert_eq!(follow_up.links.len(), 1);
    assert_eq!(
        w.work
            .attachments_of(&follow_up.id)
            .await
            .expect("files")
            .len(),
        1,
        "the linked file is attached to the follow-up"
    );
    assert!(
        w.work
            .edges_from(&follow_up.id)
            .await
            .expect("edges")
            .iter()
            .any(|e| e.kind == WorkEdgeKind::CausedBy && e.to == question.id),
        "it still replies to the question"
    );

    let (escalation, added) = w
        .work
        .escalate_with_links(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "e1".into(),
                author: by("orchestrator"),
                body: "[look](./ref/r1)".into(),
                to: Vec::new(),
            },
            &w.card.id,
            EntryMeta::default(),
            w.links(vec![link("r1", file(w.pin("README.md", None).await, None))])
                .await,
        )
        .await
        .expect("an escalation with a link");
    assert!(escalation.escalated);
    assert_eq!(escalation.links.len(), 1);
    assert_eq!(added.len(), 1);
}

fn shipped_limits() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(
        Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("shipped work limits"),
    );
    cascade
}

/// A file pinned to a commit is opened as the commit holds it: an edit or a
/// delete on disk changes nothing, and a commit gone is said so, never
/// replaced with today's file.
#[tokio::test]
async fn a_commit_pinned_file_opens_as_its_commit_holds_it() {
    let w = World::new().await;
    let (_, added) = w
        .comment(
            "c1",
            &[],
            vec![link(
                "r1",
                file(w.pin(FILE, range(1, 2)).await, range(1, 2)),
            )],
        )
        .await
        .expect("linked");
    let id = added[0].id.clone();
    let on_disk = Path::new(&w.path(FILE)).to_path_buf();

    std::fs::write(&on_disk, b"edited on disk\n").expect("edit");
    let (_, bytes) = w
        .work
        .read_attachment(&id, &policy())
        .await
        .expect("an edit on disk never refuses a pinned read");
    assert_eq!(bytes, numbered(600));
    let (_, now) = w
        .work
        .attachment_now(&id, &policy())
        .await
        .expect("the pinned record");
    assert_eq!(
        now.sha256(),
        added[0].attachment.as_ref().expect("file").sha256()
    );

    std::fs::remove_file(&on_disk).expect("delete");
    let (_, bytes) = w
        .work
        .read_attachment(&id, &policy())
        .await
        .expect("a delete on disk never refuses a pinned read");
    assert_eq!(bytes, numbered(600));
    w.work
        .attachment_now(&id, &policy())
        .await
        .expect("still trustable by its pin");

    let Some(LinkPin::Git { commit, .. }) = added[0].attachment.as_ref().and_then(|f| f.pinned())
    else {
        panic!("a commit pin");
    };
    w.repo.drop_object(commit);
    let gone = w.work.read_attachment(&id, &policy()).await;
    assert!(
        matches!(
            gone,
            Err(WorkError::Link(LinkError::RevisionUnavailable { .. }))
        ),
        "{gone:?}"
    );
}

/// A question or an outcome on the card carries links as a comment does, each landing with its
/// file attached; an escalation is a comment's alone, so any other kind sent as one is refused
/// with nothing written; and a comment with files still takes only a comment.
#[tokio::test]
async fn a_question_and_an_outcome_carry_links_and_only_a_comment_escalates() {
    let w = World::new().await;
    let entry = |kind, key: &str| NewWorkNode {
        kind,
        key: key.to_owned(),
        author: by("builder"),
        body: format!("see [the lines](./ref/{key})"),
        to: Vec::new(),
    };
    for (kind, key, line) in [
        (WorkNodeKind::Question, "q1", 3),
        (WorkNodeKind::Outcome, "o1", 4),
    ] {
        let lines = range(line, line);
        let (written, added) = w
            .work
            .entry_with_links(
                entry(kind, key),
                &w.card.id,
                Vec::new(),
                EntryMeta::default(),
                w.links(vec![link(key, file(w.pin(FILE, lines).await, lines))])
                    .await,
            )
            .await
            .unwrap_or_else(|e| panic!("{kind:?} with a link: {e}"));
        assert_eq!(written.kind, kind);
        assert_eq!(written.links.len(), 1, "{kind:?}");
        assert!(added.len() <= 1, "{kind:?}: {added:?}");
    }

    let before = w.attachment_count().await;
    let refused = w
        .work
        .escalate_with_links(
            entry(WorkNodeKind::Outcome, "o2"),
            &w.card.id,
            EntryMeta::default(),
            w.links(vec![link(
                "o2",
                file(w.pin(FILE, range(5, 5)).await, range(5, 5)),
            )])
            .await,
        )
        .await;
    assert!(
        matches!(refused, Err(WorkError::WrongKind { .. })),
        "{refused:?}"
    );
    let outcome = w.work.id_for(WorkNodeKind::Outcome, "o2").expect("an id");
    assert!(w.work.node(&outcome).await.is_err(), "nothing was written");
    assert_eq!(w.attachment_count().await, before);

    let plain = w
        .work
        .entry_with_files(
            entry(WorkNodeKind::Outcome, "o3"),
            &w.card.id,
            Vec::new(),
            EntryMeta::default(),
        )
        .await;
    assert!(
        matches!(plain, Err(WorkError::WrongKind { .. })),
        "{plain:?}"
    );
}

#[tokio::test]
async fn every_entry_requires_matching_keys_and_can_link_its_own_card() {
    let w = World::new().await;
    let target = || vec![link("here", NewLinkTarget::Card(w.card.id.clone()))];
    for kind in [
        WorkNodeKind::Comment,
        WorkNodeKind::Outcome,
        WorkNodeKind::Question,
    ] {
        let entry = |body: &str| NewWorkNode {
            kind,
            key: "entry".into(),
            author: by("builder"),
            body: body.into(),
            to: Vec::new(),
        };
        let before = w.work.high_water().await.unwrap();
        let bad = w
            .work
            .entry_with_links(
                entry("no words"),
                &w.card.id,
                vec![],
                EntryMeta::default(),
                w.links(target()).await,
            )
            .await
            .expect_err("orphan");
        assert!(
            bad.to_string().contains("Missing from text: here."),
            "{bad}"
        );
        assert_eq!(w.work.high_water().await.unwrap(), before);
        let (made, _) = w
            .work
            .entry_with_links(
                entry("[card](./ref/here)"),
                &w.card.id,
                vec![],
                EntryMeta::default(),
                w.links(target()).await,
            )
            .await
            .expect("own card");
        if kind == WorkNodeKind::Question {
            let before = w.work.high_water().await.unwrap();
            let err = w
                .work
                .answer(&made, by("developer"), "[card](./ref/here)")
                .await
                .expect_err("missing link");
            assert!(
                err.to_string().contains("Missing from links: here."),
                "{err}"
            );
            assert_eq!(w.work.high_water().await.unwrap(), before);
            w.work
                .answer_with_links(
                    &made,
                    by("developer"),
                    "[card](./ref/here)",
                    vec![],
                    w.links(target()).await,
                )
                .await
                .expect("answer links own card");
        }
    }
}
