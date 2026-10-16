//! A person's links through the desktop write path, and a linked file read
//! by its pin (DL-644, DL-650, DL-651; plan N14, T1b, T2-T3).
//!
//! Real git repositories written through gix, real files on disk, the real
//! storage adapter and settings store.

use std::path::{Path, PathBuf};

use hylla_ingest::testing::git_repo::GitRepo;
use hylla_settings::{SettingsDb, TrustDecision};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{
    Author, Changed, EntryMeta, ItemLinks, LinkError, NewLink, NewLinkTarget, NewWorkNode,
    WorkError, WorkGraph, WorkNodeKind, pin_file,
};

use super::*;
use crate::dto::{
    CardCommentRequest, CardCreateRequest, KanbanLink, KanbanLinkTarget, LinkLines, LinkRequest,
    LinkRequestTarget,
};
use crate::work_board::{
    KanbanBoardError, LinkRead, attachment_read, attachment_trust, attachment_trust_set,
    kanban_card, link_read,
};

const FILE: &str = "src/attachment.rs";
const PLANNER: &str = "0b7a4e9e-3a52-4c5e-9d0e-6f1a2b3c4d5e";

fn numbered(n: usize) -> Vec<u8> {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<String>()
        .into_bytes()
}

struct World {
    _dir: tempfile::TempDir,
    repo: GitRepo,
    outside: PathBuf,
    work: WorkGraph,
    settings: SettingsDb,
    card_id: String,
    commit: String,
}

async fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let root = base.join("project");
    std::fs::create_dir(&root).expect("project");
    let repo = GitRepo::init(&root);
    let files: [(&str, &[u8]); 2] = [(FILE, &numbered(600)), ("README.md", b"# Links\n")];
    let commit = repo.commit("main", None, &files);
    repo.checkout("main", &files);
    let outside = base.join("elsewhere");
    std::fs::create_dir(&outside).expect("outside");
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
        .await
        .expect("schema");
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .seed_default_attachment_limits()
        .await
        .expect("limits");
    settings
        .seed_default_attachment_folder()
        .await
        .expect("folder");
    settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned()],
        })
        .await
        .expect("recipients");
    settings
        .vocab_column_declare("todo", 1000)
        .await
        .expect("todo");
    settings
        .board_identity_bind("planner", PLANNER)
        .await
        .expect("planner");
    settings
        .board_identity_bind("builder", "6c1f2d3e-4b5a-4978-8a6b-5c4d3e2f1a0b")
        .await
        .expect("builder");
    let card = card_create(
        &work,
        &settings,
        &person(),
        CardCreateRequest {
            key: "links".to_owned(),
            title: "Links".to_owned(),
            body: String::new(),
            column: "todo".to_owned(),
            to: Some(vec!["builder".to_owned()]),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("card");
    World {
        _dir: dir,
        repo,
        outside,
        work,
        settings,
        card_id: card.card_id,
        commit,
    }
}

fn person() -> Author {
    Author::new("developer").expect("author")
}

impl World {
    fn path(&self, repo_path: &str) -> PathBuf {
        self.repo.root().join(repo_path)
    }

    fn file_link(&self, key: &str, path: &Path, lines: (u32, u32)) -> LinkRequest {
        LinkRequest {
            key: key.to_owned(),
            target: LinkRequestTarget::File {
                path: path.to_str().expect("utf8").to_owned(),
                lines: Some(LinkLines {
                    start: lines.0,
                    end: lines.1,
                }),
                branch: None,
            },
        }
    }

    async fn comment(
        &self,
        key: &str,
        to: &[&str],
        links: Vec<LinkRequest>,
    ) -> Result<CardWriteOutcome, CardWriteError> {
        card_comment(
            &self.work,
            &self.settings,
            &person(),
            CardCommentRequest {
                card_id: self.card_id.clone(),
                key: key.to_owned(),
                text: "see [the lines](./ref/r1)".to_owned(),
                to: Some(to.iter().map(|s| (*s).to_owned()).collect()),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links,
            },
        )
        .await
    }

    /// A file an agent links: written straight to the work graph, as the
    /// MCP route writes it, so no trust is recorded.
    async fn agent_link(&self, key: &str, repo_path: &str) -> String {
        let pinned = pin_file(
            &self.work,
            &self.settings,
            self.repo.root().to_str().expect("utf8"),
            self.path(repo_path).to_str().expect("utf8"),
            None,
            Some("main"),
        )
        .await
        .expect("pinned");
        let card = crate::parse_node_id(&self.card_id).expect("card id");
        let (_, added) = self
            .work
            .entry_with_links(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: key.to_owned(),
                    author: Author::new("builder").expect("author"),
                    body: "see [it](./ref/r1)".to_owned(),
                    to: Vec::new(),
                },
                &card,
                Vec::new(),
                EntryMeta::default(),
                ItemLinks {
                    links: vec![NewLink {
                        key: "r1".to_owned(),
                        target: NewLinkTarget::File {
                            pinned: Box::new(pinned),
                            lines: None,
                        },
                    }],
                    names: self.settings.board_names().await.expect("names"),
                },
            )
            .await
            .expect("an agent's link");
        added[0].id.as_str().to_owned()
    }

    async fn comments(&self) -> Vec<crate::dto::KanbanEntry> {
        kanban_card(&self.work, &self.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
            .comments
    }

    async fn attachment_count(&self) -> usize {
        self.work
            .nodes_of(WorkNodeKind::Attachment)
            .await
            .expect("attachments")
            .len()
    }
}

/// T3, with the second-link reuse: a file the person links is attached with
/// the comment, recorded trusted (DL-534 item 1), and reads by its pin; a
/// second link to it at the same commit adds no second attachment. An open
/// from the card's files shows the pinned bytes after the disk changes (T2d).
#[tokio::test]
async fn a_person_linked_file_is_attached_trusted_and_read_by_its_pin() {
    let w = world().await;
    let made = w
        .comment(
            "c1",
            &["planner"],
            vec![w.file_link("r1", &w.path(FILE), (540, 585))],
        )
        .await
        .expect("a comment with a file link");
    assert_eq!(made.attached, 1, "the linked file joins the card's files");
    let comments = w.comments().await;
    let mine = comments
        .iter()
        .find(|c| c.id == made.node_id)
        .expect("the comment");
    assert_eq!(mine.attachments.len(), 1);
    let id = mine.attachments[0].attachment_id.clone();
    assert_eq!(
        mine.links,
        vec![KanbanLink {
            key: "r1".to_owned(),
            target: KanbanLinkTarget::File {
                attachment_id: id.clone(),
                lines: Some(LinkLines {
                    start: 540,
                    end: 585
                }),
            },
        }]
    );
    let trust = attachment_trust(&w.work, &w.settings, &id)
        .await
        .expect("facts");
    assert_eq!(trust.state, "trusted", "the person picked it");
    assert_eq!(trust.commit.as_deref(), Some(w.commit.as_str()));
    match link_read(&w.work, &w.settings, &id).await.expect("read") {
        LinkRead::Pinned {
            changed,
            lines,
            commit,
            branch,
            ..
        } => {
            assert_eq!(changed, Changed::Unchanged);
            assert_eq!(lines, 600);
            assert_eq!(commit.as_deref(), Some(w.commit.as_str()));
            assert_eq!(branch.as_deref(), Some("main"));
        }
        other => panic!("pinned bytes, not {other:?}"),
    }

    std::fs::write(w.path(FILE), b"today's version\n").expect("edit");
    let (_, bytes) = attachment_read(&w.work, &w.settings, &id)
        .await
        .expect("T2d: the files list opens the pinned bytes");
    assert_eq!(bytes, numbered(600));
    assert_eq!(
        attachment_trust(&w.work, &w.settings, &id)
            .await
            .expect("facts")
            .state,
        "trusted",
        "a change on disk asks nothing again"
    );

    let again = w
        .comment(
            "c2",
            &["planner"],
            vec![w.file_link("r1", &w.path(FILE), (1, 3))],
        )
        .await
        .expect("a second link to the same file");
    assert_eq!(again.attached, 0, "no second attachment");
    assert_eq!(w.attachment_count().await, 1);
}

/// T1b, T2, T2b and T2c: a file an agent links asks first, with nothing
/// read; once trusted it reads by its pin, and a change or a delete on disk
/// neither asks again nor refuses.
#[tokio::test]
async fn an_agent_linked_file_asks_first_then_reads_its_pin() {
    let w = world().await;
    let id = w.agent_link("a1", FILE).await;

    // T1b: with `.git` moved away a git read would fail; the answer is still
    // the trust question, because nothing but the record is read first.
    let git = w.repo.root().join(".git");
    let away = w.repo.root().join(".git-away");
    std::fs::rename(&git, &away).expect("move .git away");
    let asked = link_read(&w.work, &w.settings, &id).await;
    let refused = attachment_read(&w.work, &w.settings, &id).await;
    std::fs::rename(&away, &git).expect("put .git back");
    match asked.expect("the trust question") {
        LinkRead::TrustRequired { trust } => {
            assert_eq!(trust.state, "unknown");
            assert_eq!(trust.commit.as_deref(), Some(w.commit.as_str()));
            assert_eq!(trust.size, numbered(600).len() as u64);
        }
        other => panic!("asked first, not {other:?}"),
    }
    assert!(
        matches!(refused, Err(KanbanBoardError::AttachmentUntrusted(_))),
        "{refused:?}"
    );

    // T2: trusted, it reads the pinned bytes.
    attachment_trust_set(&w.work, &w.settings, &id, TrustDecision::Trusted)
        .await
        .expect("trusted");
    assert!(matches!(
        link_read(&w.work, &w.settings, &id).await.expect("read"),
        LinkRead::Pinned { .. }
    ));

    // T2b: an edit on disk is not a change to the pinned bytes.
    std::fs::write(w.path(FILE), b"edited\n").expect("edit");
    assert_eq!(
        attachment_trust(&w.work, &w.settings, &id)
            .await
            .expect("facts")
            .state,
        "trusted"
    );
    let (_, bytes) = attachment_read(&w.work, &w.settings, &id)
        .await
        .expect("the pinned bytes");
    assert_eq!(bytes, numbered(600));

    // T2c: deleted on disk, a file is still asked about and read by its pin.
    let other = w.agent_link("a2", "README.md").await;
    std::fs::remove_file(w.path("README.md")).expect("delete");
    let facts = attachment_trust(&w.work, &w.settings, &other)
        .await
        .expect("trustable by its pin");
    assert_eq!(facts.state, "unknown");
    attachment_trust_set(&w.work, &w.settings, &other, TrustDecision::Trusted)
        .await
        .expect("trusted");
    let (_, bytes) = attachment_read(&w.work, &w.settings, &other)
        .await
        .expect("read by its pin");
    assert_eq!(bytes, b"# Links\n");
}

/// T1: the repository made unreadable, an untrusted link still answers the
/// trust question; trusted, the same read reaches the repository and fails,
/// which shows a read would have noticed.
#[cfg(unix)]
#[tokio::test]
async fn an_untrusted_link_never_reads_an_unreadable_repository() {
    use std::os::unix::fs::PermissionsExt;
    let w = world().await;
    let id = w.agent_link("a1", FILE).await;
    let root = w.repo.root().to_path_buf();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let listed = std::fs::read_dir(&root).is_ok();
    let untrusted = link_read(&w.work, &w.settings, &id).await;
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("restore");
    let locked = tempfile::tempdir().expect("tempdir");
    std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let enforced = hylla_test_support::file_modes::unreadable_or_skip(
        "an_untrusted_link_never_reads_an_unreadable_repository",
        locked.path(),
    );
    std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o755))
        .expect("restore");
    if !enforced {
        return;
    }
    assert!(!listed, "modes are obeyed here, yet the repository listed");
    assert!(
        matches!(untrusted, Ok(LinkRead::TrustRequired { .. })),
        "{untrusted:?}"
    );
    attachment_trust_set(&w.work, &w.settings, &id, TrustDecision::Trusted)
        .await
        .expect("trusted");
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let trusted = link_read(&w.work, &w.settings, &id).await;
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("restore");
    assert!(
        matches!(trusted, Ok(LinkRead::RevisionUnavailable { .. })),
        "control: trusted, the read reaches the repository: {trusted:?}"
    );
}

/// A refused link writes nothing: no comment, no attachment, and no copy of
/// a file from outside the project left behind.
#[tokio::test]
async fn a_refused_link_leaves_nothing_behind() {
    let w = world().await;
    w.settings
        .open_project_set(Some(w.repo.root().to_str().expect("utf8")))
        .await
        .expect("open project");

    let past = w
        .comment(
            "c1",
            &["planner"],
            vec![w.file_link("r1", &w.path(FILE), (9000, 9000))],
        )
        .await;
    assert!(
        matches!(
            past,
            Err(CardWriteError::Work(WorkError::Link(
                LinkError::LinesOutOfRange { lines: 600, .. }
            )))
        ),
        "{past:?}"
    );

    // The item being written does not put planner on the card (N12); the
    // outside file it also links was copied in, and goes with the refusal.
    let notes = w.outside.join("notes.md");
    std::fs::write(&notes, numbered(18)).expect("notes");
    let tagged = w
        .comment(
            "c2",
            &["planner"],
            vec![
                w.file_link("r1", &notes, (3, 18)),
                LinkRequest {
                    key: "p".to_owned(),
                    target: LinkRequestTarget::Person {
                        id: PLANNER.to_owned(),
                    },
                },
            ],
        )
        .await;
    let Err(e) = tagged else {
        panic!("planner is not on the card before this comment");
    };
    assert!(
        matches!(
            e,
            CardWriteError::Work(WorkError::Link(LinkError::NotOnCard { .. }))
        ),
        "{e:?}"
    );
    assert_eq!(
        card_write_refusal(&e).error,
        "Only someone already on this card can be tagged. Nothing was sent."
    );
    let folder = w.repo.root().join(".hylla/attachments");
    let left: Vec<_> = match std::fs::read_dir(&folder) {
        Ok(entries) => entries.map(|e| e.expect("entry").path()).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("list {}: {e}", folder.display()),
    };
    assert_eq!(
        left,
        Vec::<PathBuf>::new(),
        "the copy goes with the refusal"
    );
    assert!(w.comments().await.is_empty());
    assert_eq!(w.attachment_count().await, 0);

    w.comment("c3", &["planner"], Vec::new())
        .await
        .expect("a comment to planner");
    w.comment(
        "c4",
        &["planner"],
        vec![LinkRequest {
            key: "p".to_owned(),
            target: LinkRequestTarget::Person {
                id: PLANNER.to_owned(),
            },
        }],
    )
    .await
    .expect("planner is on the card now");
}
