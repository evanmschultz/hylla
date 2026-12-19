//! A person's links through the desktop write path, and a linked file read
//! by its pin.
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
    CardCommentRequest, CardCreateRequest, KanbanAttachmentPin, KanbanLink, KanbanLinkTarget,
    LinkLines, LinkRequest, LinkRequestTarget,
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
    world_on(false).await
}

/// [`world`], its graph on its own `work.db` when `on_file`, so the rows a
/// read decodes can be counted.
async fn world_on(on_file: bool) -> World {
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
    let work = if on_file {
        use hylla_config::{
            Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML,
        };
        // Beside the project, never holding it, as Hylla's data folder is.
        let data = base.join("data");
        std::fs::create_dir(&data).expect("data folder");
        let path = camino::Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write policy"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        WorkGraph::open_at(&path, &cascade)
            .await
            .expect("file work graph")
    } else {
        let storage = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
            .await
            .expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    };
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
        let mut text = "see".to_owned();
        for link in &links {
            text.push_str(&format!(" [the lines](./ref/{})", link.key));
        }
        self.comment_text(&person(), key, to, links, text).await
    }

    async fn comment_text(
        &self,
        author: &Author,
        key: &str,
        to: &[&str],
        links: Vec<LinkRequest>,
        text: String,
    ) -> Result<CardWriteOutcome, CardWriteError> {
        card_comment(
            &self.work,
            &self.settings,
            author,
            CardCommentRequest {
                card_id: self.card_id.clone(),
                key: key.to_owned(),
                text,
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
        self.agent_link_on(&self.card_id, key, repo_path).await
    }

    /// [`Self::agent_link`] on a comment on the card `card_id`.
    async fn agent_link_on(&self, card_id: &str, key: &str, repo_path: &str) -> String {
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
        let card = crate::parse_node_id(card_id).expect("card id");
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

    /// Opens the repository as the project, so a file outside it is copied
    /// into its attachments folder.
    async fn open_project(&self) {
        self.settings
            .open_project_set(Some(self.repo.root().to_str().expect("utf8")))
            .await
            .expect("open project");
    }

    /// Every file in the project's attachments folder, by name, sorted.
    fn copies(&self) -> Vec<String> {
        let folder = self.repo.root().join(".hylla/attachments");
        let mut names: Vec<String> = match std::fs::read_dir(&folder) {
            Ok(entries) => entries
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("list {}: {e}", folder.display()),
        };
        names.sort();
        names
    }

    /// A file outside the project, `n` numbered lines long.
    fn outside_file(&self, name: &str, n: usize) -> PathBuf {
        let path = self.outside.join(name);
        std::fs::write(&path, numbered(n)).expect("outside file");
        path
    }
}

/// The attachment id each file link of `entry` points at, in key order.
fn linked_ids(entry: &crate::dto::KanbanEntry) -> Vec<String> {
    entry
        .links
        .iter()
        .filter_map(|l| match &l.target {
            KanbanLinkTarget::File { attachment_id, .. } => Some(attachment_id.clone()),
            _ => None,
        })
        .collect()
}

fn probe_request(path: &Path, branch: Option<&str>) -> crate::dto::LinkProbeRequest {
    crate::dto::LinkProbeRequest {
        path: path.to_str().expect("utf8").to_owned(),
        branch: branch.map(str::to_owned),
    }
}

/// What the line chooser reads before the person picks lines: a committed
/// file's commit and branch and whether its
/// uncommitted edits are left out; the branch a detached `HEAD` records
/// from the request; an outside file that would be copied in; and none of
/// it writes anything.
#[tokio::test]
async fn the_line_chooser_reads_what_a_link_would_pin_with_nothing_written() {
    let w = world().await;
    w.open_project().await;

    let clean = link_probe(&w.work, &w.settings, probe_request(&w.path(FILE), None))
        .await
        .expect("a committed file");
    assert_eq!(clean.place, hylla_work::FilePlace::Committed);
    assert_eq!(clean.lines, 600);
    assert_eq!(clean.file_name, "attachment.rs");
    assert_eq!(clean.commit.as_deref(), Some(w.commit.as_str()));
    assert_eq!(clean.branch.as_deref(), Some("main"));
    assert!(!clean.uncommitted_edits && !clean.branch_is_fallback);

    std::fs::write(w.path(FILE), numbered(700)).expect("edit");
    let edited = link_probe(&w.work, &w.settings, probe_request(&w.path(FILE), None))
        .await
        .expect("an edited file");
    assert!(edited.uncommitted_edits, "the edits are not in the link");
    assert_eq!(edited.lines, 600, "the commit's lines, not the disk's");

    std::fs::write(w.repo.root().join(".git/HEAD"), format!("{}\n", w.commit))
        .expect("detach HEAD");
    let named = link_probe(
        &w.work,
        &w.settings,
        probe_request(&w.path(FILE), Some("release")),
    )
    .await
    .expect("a branch named");
    assert!(named.branch_is_fallback);
    assert_eq!(named.branch.as_deref(), Some("release"));
    let unnamed = link_probe(&w.work, &w.settings, probe_request(&w.path(FILE), None))
        .await
        .expect_err("no branch named");
    assert_eq!(
        card_write_refusal(&unnamed).error,
        "This folder isn't on a branch. Switch to a branch, then link again."
    );

    let notes = w.outside_file("notes.md", 18);
    let outside = link_probe(&w.work, &w.settings, probe_request(&notes, None))
        .await
        .expect("an outside file");
    assert_eq!(outside.place, hylla_work::FilePlace::CopiedIn);
    assert_eq!((outside.lines, outside.commit), (18, None));
    assert_eq!(w.copies(), Vec::<String>::new(), "nothing was copied");
    assert_eq!(w.attachment_count().await, 0, "nothing was attached");
}

/// A file offered, then deleted before it is picked: the line chooser says
/// the file cannot be used and why, never that something could not be saved,
/// since nothing was being saved.
#[tokio::test]
async fn a_file_gone_before_the_pick_is_said_to_be_unreadable() {
    let w = world().await;
    w.open_project().await;
    let gone = w.repo.root().join(".hylla/attachments/gone.md");
    let refused = link_probe(&w.work, &w.settings, probe_request(&gone, None))
        .await
        .expect_err("no file there");
    let said = card_write_refusal(&refused);
    assert_eq!(
        said.error, "Hylla cannot use this file: no file exists there.",
        "{said:?}"
    );
    assert!(
        said.detail
            .as_deref()
            .is_some_and(|d| d.contains("gone.md")),
        "{said:?}"
    );
}

/// An edit of a card's text carries its links like any write: a linked file
/// joins the card's files, trusted as the person's pick. A text edit keeping
/// the reference keeps the link. A refusal leaves no change or copy.
#[tokio::test]
async fn a_card_edit_carries_its_links() {
    let w = world().await;
    w.open_project().await;
    let edit = |links: Option<Vec<LinkRequest>>, body: &str, version: String| {
        crate::dto::CardEditRequest {
            card_id: w.card_id.clone(),
            card_version: version,
            title: None,
            body: Some(body.to_owned()),
            links,
            to: None,
            editors: None,
            make_project_owned: false,
        }
    };
    let card = || async {
        kanban_card(&w.work, &w.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
    };
    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(
            Some(vec![w.file_link("r1", &w.path(FILE), (540, 585))]),
            "see [the lines](./ref/r1)",
            card().await.version,
        ),
        person(),
    )
    .await
    .expect("an edit with a link");
    let read = card().await;
    assert_eq!(read.attachments.len(), 1, "the linked file is on the card");
    let id = read.attachments[0].attachment_id.clone();
    assert_eq!(
        read.links,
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
    assert_eq!(
        attachment_trust(&w.work, &w.settings, &id)
            .await
            .expect("facts")
            .state,
        "trusted"
    );

    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(
            None,
            "see [the lines](./ref/r1), again",
            read.version.clone(),
        ),
        person(),
    )
    .await
    .expect("an edit naming no links");
    let kept = card().await;
    assert_eq!(kept.links, read.links, "no links named leaves them");

    let notes = w.outside_file("notes.md", 18);
    let refused = crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(
            Some(vec![
                w.file_link("r1", &notes, (3, 18)),
                w.file_link("r2", &w.path(FILE), (9000, 9000)),
            ]),
            "changed",
            kept.version.clone(),
        ),
        person(),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(w.copies(), Vec::<String>::new(), "the copy goes");
    let after = card().await;
    assert_eq!((&after.body, &after.links), (&kept.body, &kept.links));

    // A card the edited text links to is named by the card's links.
    let other = card_create(
        &w.work,
        &w.settings,
        &person(),
        CardCreateRequest {
            key: "other".to_owned(),
            title: "Other".to_owned(),
            body: String::new(),
            column: "todo".to_owned(),
            to: Some(vec!["builder".to_owned()]),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("other card");
    let card_link = || LinkRequest {
        key: "c".to_owned(),
        target: LinkRequestTarget::Card {
            id: other.card_id.clone(),
            title: None,
        },
    };
    let version = card().await.version;
    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(Some(vec![card_link()]), "see [other](./ref/c)", version),
        person(),
    )
    .await
    .expect("an edit linking a card");
    assert_eq!(
        card().await.links,
        vec![KanbanLink {
            key: "c".to_owned(),
            target: KanbanLinkTarget::Card {
                id: other.card_id.clone(),
                title: Some("Other".to_owned()),
            },
        }],
        "the links are replaced, the file link with them"
    );
}

/// A card with a reference in its body, ready for a text-only or title-only save.
async fn linked_for_edit(w: &World) -> crate::dto::CardEditRequest {
    w.open_project().await;
    let mut edit = crate::dto::CardEditRequest {
        card_id: w.card_id.clone(),
        card_version: kanban_card(&w.work, &w.card_id)
            .await
            .unwrap()
            .free_card
            .unwrap()
            .version,
        body: Some("[file](./ref/plan)".into()),
        links: Some(vec![w.file_link("plan", &w.path(FILE), (540, 585))]),
        title: None,
        to: None,
        editors: None,
        make_project_owned: false,
    };
    let saved = crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit.clone(),
        person(),
    )
    .await
    .unwrap();
    edit.card_version = saved.version;
    edit.links = None;
    edit.body = None;
    edit
}

#[tokio::test]
async fn a_title_only_edit_keeps_the_body_link() {
    let w = world().await;
    let mut edit = linked_for_edit(&w).await;
    edit.title = Some("Renamed".into());
    let result =
        crate::board_control::kanban_card_edit(&w.work, &w.settings, &limits(), edit, person())
            .await
            .unwrap();
    assert!(result.dropped_links.is_empty());
    let card = kanban_card(&w.work, &w.card_id)
        .await
        .unwrap()
        .free_card
        .unwrap();
    assert_eq!(card.title, "Renamed");
    assert_eq!(card.body, "[file](./ref/plan)");
    assert_eq!(card.links.len(), 1);
    assert_eq!(card.links[0].key, "plan");
}

#[tokio::test]
async fn a_private_edit_names_the_removed_link_only_in_the_reply() {
    let w = world().await;
    let mut edit = linked_for_edit(&w).await;
    w.settings
        .board_column_set_private("todo", true)
        .await
        .unwrap();
    edit.body = Some("Plain".into());
    let result =
        crate::board_control::kanban_card_edit(&w.work, &w.settings, &limits(), edit, person())
            .await
            .unwrap();
    assert_eq!(result.dropped_links, ["plan"]);
    let card = kanban_card(&w.work, &w.card_id)
        .await
        .unwrap()
        .free_card
        .unwrap();
    assert!(card.links.is_empty());
    assert_eq!(
        card.history.last().unwrap().body,
        "Edited the text while private."
    );
}

/// A failed reference change is atomic. A successful one drops the link,
/// not the attached file, and reports the key in the reply and history.
#[tokio::test]
async fn a_text_edit_drops_the_file_link_but_keeps_the_file() {
    let w = world().await;
    w.open_project().await;
    let card = || async {
        kanban_card(&w.work, &w.card_id)
            .await
            .unwrap()
            .free_card
            .unwrap()
    };
    let edit = |links, body: &str, version| crate::dto::CardEditRequest {
        card_id: w.card_id.clone(),
        card_version: version,
        body: Some(body.into()),
        links,
        title: None,
        to: None,
        editors: None,
        make_project_owned: false,
    };
    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(
            Some(vec![w.file_link("r1", &w.path(FILE), (540, 585))]),
            "[file](./ref/r1)",
            card().await.version,
        ),
        person(),
    )
    .await
    .unwrap();
    let kept = card().await;
    assert_eq!(kept.attachments.len(), 1);
    let refused = crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(None, "[new](./ref/missing)", kept.version.clone()),
        person(),
    )
    .await
    .expect_err("no link behind the new reference");
    let crate::work_board::CardChangeError::Link(error) = refused else {
        panic!("{refused}")
    };
    assert!(super::card_write_refusal(&error).error.contains("missing"));
    assert_eq!(card().await.version, kept.version);

    let result = crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(None, "Plain", kept.version),
        person(),
    )
    .await
    .expect("delete the last file reference");
    assert_eq!(
        serde_json::to_value(result).unwrap()["dropped_links"],
        serde_json::json!(["r1"])
    );
    let unlinked = card().await;
    assert!(unlinked.links.is_empty());
    assert_eq!(
        unlinked.attachments, kept.attachments,
        "the file remains listed"
    );
    assert_eq!(
        unlinked.history.last().unwrap().body,
        "Edited the text. Removed link: r1."
    );
}

/// The person links a file in an attachments folder from the app as any
/// other project file: the shipped default `.hylla/attachments`, hidden, and a
/// project's own visible folder. Each is pointed at where it lies; nothing is
/// copied.
#[tokio::test]
async fn a_person_links_a_file_in_an_attachments_folder_hidden_or_not() {
    let w = world().await;
    w.open_project().await;
    let root = w.repo.root().to_path_buf();
    let saved = root.join(".hylla/attachments/sketch.md");
    std::fs::create_dir_all(saved.parent().expect("folder")).expect("the default folder");
    std::fs::write(&saved, numbered(12)).expect("a saved copy");
    let own = root.join("shared/own");
    std::fs::create_dir_all(&own).expect("own folder");
    let notes = own.join("notes.md");
    std::fs::write(&notes, numbered(8)).expect("a file in the own folder");
    w.settings
        .attachment_folder_for_set(
            root.to_str().expect("utf8"),
            Some(own.to_str().expect("utf8")),
        )
        .await
        .expect("the project's own folder");

    w.comment(
        "c-folder",
        &["planner"],
        vec![
            w.file_link("r1", &saved, (2, 4)),
            w.file_link("r2", &notes, (1, 8)),
        ],
    )
    .await
    .expect("a file in an attachments folder links like any other");

    let comment = w.comments().await.pop().expect("the comment");
    assert_eq!(linked_ids(&comment).len(), 2, "{comment:?}");
    let card = crate::parse_node_id(&w.card_id).expect("card id");
    let mut paths: Vec<String> = w
        .work
        .card_files(&card)
        .await
        .expect("files")
        .into_iter()
        .filter_map(|n| n.attachment.map(|a| a.path().to_owned()))
        .collect();
    paths.sort();
    let mut want = vec![
        saved.to_str().expect("utf8").to_owned(),
        notes.to_str().expect("utf8").to_owned(),
    ];
    want.sort();
    assert_eq!(paths, want, "each pointed at where it lies");
    assert_eq!(w.copies(), ["sketch.md"], "nothing is copied");
}

/// Through the desktop's edit: a card the edit links cannot be deleted until
/// an edit unlinks it, and an edit naming the links the card already holds
/// writes nothing, not even "Edited the links.".
#[tokio::test]
async fn a_card_edit_holds_what_it_links_and_the_same_edit_writes_nothing() {
    let w = world().await;
    let other = card_create(
        &w.work,
        &w.settings,
        &person(),
        CardCreateRequest {
            key: "held".to_owned(),
            title: "Held".to_owned(),
            body: String::new(),
            column: "todo".to_owned(),
            to: Some(vec!["builder".to_owned()]),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("other card");
    let work = &w.work;
    let read = |id: String| async move {
        kanban_card(work, &id)
            .await
            .expect("read")
            .free_card
            .expect("card")
    };
    let edit = |links: Vec<LinkRequest>, version: String| crate::dto::CardEditRequest {
        card_id: w.card_id.clone(),
        card_version: version,
        title: None,
        body: Some(
            if links.is_empty() {
                "plain"
            } else {
                "[held](./ref/c)"
            }
            .into(),
        ),
        links: Some(links),
        to: None,
        editors: None,
        make_project_owned: false,
    };
    let link = LinkRequest {
        key: "c".to_owned(),
        target: LinkRequestTarget::Card {
            id: other.card_id.clone(),
            title: None,
        },
    };
    let held_version = read(other.card_id.clone()).await.version;
    let delete_other =
        || crate::work_board::kanban_card_delete(&w.work, &other.card_id, &held_version, &[]);

    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(vec![link.clone()], read(w.card_id.clone()).await.version),
        person(),
    )
    .await
    .expect("an edit linking the other card");
    let held = delete_other().await;
    assert!(
        matches!(
            &held,
            Err(crate::work_board::CardDeleteError::StillReferenced { .. })
        ),
        "{held:?}"
    );

    let before = read(w.card_id.clone()).await;
    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(vec![link], before.version.clone()),
        person(),
    )
    .await
    .expect("the same links again");
    let after = read(w.card_id.clone()).await;
    assert_eq!(after.version, before.version, "no new version");
    assert_eq!(
        after.comments.len(),
        before.comments.len(),
        "no thread line"
    );

    // A resend may leave out a link only to a settled card; this board declares the held
    // card's own column settled, so the unlink stands and its hold can be seen to go.
    w.settings
        .board_settled_set(&hylla_settings::BoardSettled {
            settled_columns: vec!["todo".to_owned()],
        })
        .await
        .expect("settled columns declared");
    crate::board_control::kanban_card_edit(
        &w.work,
        &w.settings,
        &limits(),
        edit(Vec::new(), after.version),
        person(),
    )
    .await
    .expect("an edit unlinking it");
    delete_other().await.expect("nothing links it now");
}

fn limits() -> hylla_work::WorkLimits {
    hylla_work::WorkLimits::resolve(&{
        let mut c = hylla_config::Cascade::new();
        c.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"),
        );
        c
    })
    .expect("limits")
}

/// A question carries its links like any item: the board reads them by key
/// beside the question's text, and the file it links is on the question.
#[tokio::test]
async fn the_board_reads_a_questions_links() {
    let w = world().await;
    let card = crate::parse_node_id(&w.card_id).expect("card id");
    let pinned = pin_file(
        &w.work,
        &w.settings,
        w.repo.root().to_str().expect("utf8"),
        w.path(FILE).to_str().expect("utf8"),
        None,
        None,
    )
    .await
    .expect("pinned");
    let asked = w
        .work
        .ask_with_links(
            &card,
            hylla_work::NewQuestion {
                key: "q-links".to_owned(),
                author: Author::new("builder").expect("author"),
                title: "Which lines?".to_owned(),
                body: "These [lines](./ref/f) on [this card](./ref/c)?".to_owned(),
                refs: Vec::new(),
                to: vec!["developer".to_owned()],
                terminal: None,
            },
            &limits(),
            &[],
            ItemLinks {
                links: vec![
                    NewLink {
                        key: "f".to_owned(),
                        target: NewLinkTarget::File {
                            pinned: Box::new(pinned),
                            lines: Some(hylla_work::LineRange::new(3, 4).expect("range")),
                        },
                    },
                    NewLink {
                        key: "c".to_owned(),
                        target: NewLinkTarget::Card(card.clone()),
                    },
                ],
                names: w.settings.board_names().await.expect("names"),
            },
        )
        .await
        .expect("a question with links");

    let read = kanban_card(&w.work, &w.card_id)
        .await
        .expect("read")
        .free_card
        .expect("card");
    let question = read
        .questions
        .iter()
        .find(|q| q.id == asked.id.as_str())
        .expect("the question");
    assert_eq!(question.attachments.len(), 1, "the file is on the question");
    assert_eq!(
        question.links,
        vec![
            KanbanLink {
                key: "f".to_owned(),
                target: KanbanLinkTarget::File {
                    attachment_id: question.attachments[0].attachment_id.clone(),
                    lines: Some(LinkLines { start: 3, end: 4 }),
                },
            },
            KanbanLink {
                key: "c".to_owned(),
                target: KanbanLinkTarget::Card {
                    id: w.card_id.clone(),
                    title: Some("Links".to_owned()),
                },
            },
        ]
    );
}

/// A link to a thread item says which kind it is, so a screen can name one
/// the board does not show; and the refusal to delete a card names what links
/// it in plain words, a link in its text by the link's label.
#[tokio::test]
async fn a_link_says_its_items_kind_and_a_refusal_says_a_link_by_its_label() {
    let w = world().await;
    let card = crate::parse_node_id(&w.card_id).expect("card id");
    let other = card_create(
        &w.work,
        &w.settings,
        &person(),
        CardCreateRequest {
            key: "held".to_owned(),
            title: "Held".to_owned(),
            body: String::new(),
            column: "todo".to_owned(),
            to: Some(vec!["builder".to_owned()]),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("other card");
    let asked = w
        .work
        .ask_with_links(
            &card,
            hylla_work::NewQuestion {
                key: "q-rule".to_owned(),
                author: Author::new("builder").expect("author"),
                title: "Same rule as [the other card](./ref/c1)?".to_owned(),
                body: "As before.".to_owned(),
                refs: Vec::new(),
                to: vec!["developer".to_owned()],
                terminal: None,
            },
            &limits(),
            &[],
            ItemLinks {
                links: vec![NewLink {
                    key: "c1".to_owned(),
                    target: NewLinkTarget::Card(crate::parse_node_id(&other.card_id).expect("id")),
                }],
                names: w.settings.board_names().await.expect("names"),
            },
        )
        .await
        .expect("a question linking the other card");
    let first = w
        .comment("c1", &["planner"], Vec::new())
        .await
        .expect("a comment");
    let entry = |key: &str, id: &str| LinkRequest {
        key: key.to_owned(),
        target: LinkRequestTarget::Comment { id: id.to_owned() },
    };
    let made = w
        .comment(
            "c2",
            &["planner"],
            vec![entry("q", asked.id.as_str()), entry("m", &first.node_id)],
        )
        .await
        .expect("a comment linking a question and a comment");
    let comments = w.comments().await;
    let linking = comments
        .iter()
        .find(|c| c.id == made.node_id)
        .expect("the linking comment");
    assert_eq!(
        linking.links,
        vec![
            KanbanLink {
                key: "q".to_owned(),
                target: KanbanLinkTarget::Comment {
                    id: asked.id.as_str().to_owned(),
                    entry: Some(crate::dto::KanbanLinkedEntry::Question),
                    card_id: Some(card.as_str().to_owned()),
                },
            },
            KanbanLink {
                key: "m".to_owned(),
                target: KanbanLinkTarget::Comment {
                    id: first.node_id.clone(),
                    entry: Some(crate::dto::KanbanLinkedEntry::Comment),
                    card_id: Some(card.as_str().to_owned()),
                },
            },
        ]
    );

    let version = kanban_card(&w.work, &other.card_id)
        .await
        .expect("read")
        .free_card
        .expect("card")
        .version;
    let held = crate::work_board::kanban_card_delete(&w.work, &other.card_id, &version, &[])
        .await
        .expect_err("a question links it");
    assert_eq!(
        held.to_string(),
        "Still linked from the question “Same rule as the other card?” on the card “Links”. \
         Delete those first."
    );
}

/// A refusal names a card as the board shows it: its title as written, never
/// read as Markdown. A thread item is named in the board's own word for it,
/// with the article that word takes.
#[tokio::test]
async fn a_refusal_names_a_card_by_its_title_as_written_and_an_item_by_its_word() {
    let w = world().await;
    let make = |key: &str, title: &str| CardCreateRequest {
        key: key.to_owned(),
        title: title.to_owned(),
        body: String::new(),
        column: "todo".to_owned(),
        to: Some(vec!["builder".to_owned()]),
        attachments: Vec::new(),
        links: Vec::new(),
    };
    let raw = card_create(
        &w.work,
        &w.settings,
        &person(),
        make("raw", "Use `cfg_if` in **one** place_"),
    )
    .await
    .expect("raw card");
    let held = card_create(&w.work, &w.settings, &person(), make("held", "Held"))
        .await
        .expect("held card");
    let raw_id = crate::parse_node_id(&raw.card_id).expect("raw id");
    let held_id = crate::parse_node_id(&held.card_id).expect("held id");
    w.work
        .entry_with_links(
            NewWorkNode {
                kind: WorkNodeKind::Outcome,
                key: "done".to_owned(),
                author: Author::new("builder").expect("author"),
                body: "Done as [held](./ref/h1).".to_owned(),
                to: Vec::new(),
            },
            &raw_id,
            Vec::new(),
            EntryMeta::default(),
            ItemLinks {
                links: vec![NewLink {
                    key: "h1".to_owned(),
                    target: NewLinkTarget::Card(held_id),
                }],
                names: w.settings.board_names().await.expect("names"),
            },
        )
        .await
        .expect("an outcome linking the held card");
    let version = kanban_card(&w.work, &held.card_id)
        .await
        .expect("read")
        .free_card
        .expect("card")
        .version;
    let refused = crate::work_board::kanban_card_delete(&w.work, &held.card_id, &version, &[])
        .await
        .expect_err("an outcome links it");
    assert_eq!(
        refused.to_string(),
        "Still linked from an outcome on the card “Use `cfg_if` in **one** place_”. \
         Delete those first."
    );
}

/// A link made while the folder's `HEAD` is on no branch records the branch
/// the request names; naming none is refused in words that say what to do
/// now and name no control the person cannot find.
#[tokio::test]
async fn a_link_on_a_detached_head_names_its_branch_or_is_refused() {
    let w = world().await;
    std::fs::write(w.repo.root().join(".git/HEAD"), format!("{}\n", w.commit))
        .expect("detach HEAD");

    let refused = w
        .comment(
            "c1",
            &["planner"],
            vec![w.file_link("r1", &w.path(FILE), (1, 2))],
        )
        .await
        .expect_err("no branch named");
    assert!(
        matches!(
            refused,
            CardWriteError::Work(WorkError::Link(LinkError::NoBranch { .. }))
        ),
        "{refused:?}"
    );
    let said = card_write_refusal(&refused);
    assert_eq!(
        said.error,
        "This folder isn't on a branch. Switch to a branch, then link again."
    );
    let detail = said.detail.expect("more");
    assert!(!detail.contains("Pick"), "names no picker: {detail}");
    assert!(w.comments().await.is_empty());

    let mut named = w.file_link("r1", &w.path(FILE), (1, 2));
    if let LinkRequestTarget::File { branch, .. } = &mut named.target {
        *branch = Some("release".to_owned());
    }
    let made = w
        .comment("c2", &["planner"], vec![named])
        .await
        .expect("the request names the branch");
    let comments = w.comments().await;
    let id = linked_ids(comments.iter().find(|c| c.id == made.node_id).expect("it"))
        .pop()
        .expect("a file link");
    match link_read(&w.work, &w.settings, &id).await.expect("read") {
        LinkRead::Pinned { branch, .. } => assert_eq!(branch.as_deref(), Some("release")),
        other => panic!("pinned, not {other:?}"),
    }
}

/// A link refused after an earlier link in the same item copied a file in
/// takes that copy with it, on a new card and on a comment alike: every
/// refusal removes every copy made for that write.
#[tokio::test]
async fn a_link_refused_after_a_copy_removes_the_copy() {
    let w = world().await;
    w.open_project().await;
    let notes = w.outside_file("notes.md", 18);
    let links = || {
        vec![
            w.file_link("r1", &notes, (3, 18)),
            w.file_link("r2", &w.path(FILE), (9000, 9000)),
        ]
    };

    let commented = w.comment("c1", &["planner"], links()).await;
    assert!(
        matches!(
            commented,
            Err(CardWriteError::Work(WorkError::Link(
                LinkError::LinesOutOfRange { lines: 600, .. }
            )))
        ),
        "{commented:?}"
    );
    assert_eq!(w.copies(), Vec::<String>::new(), "the comment's copy goes");

    let created = card_create(
        &w.work,
        &w.settings,
        &person(),
        CardCreateRequest {
            key: "refused".to_owned(),
            title: "Refused".to_owned(),
            body: "see [notes](./ref/r1)".to_owned(),
            column: "todo".to_owned(),
            to: Some(vec!["builder".to_owned()]),
            attachments: Vec::new(),
            links: links(),
        },
    )
    .await;
    assert!(created.is_err(), "{created:?}");
    assert_eq!(w.copies(), Vec::<String>::new(), "the card's copy goes");
    assert!(w.comments().await.is_empty());
    assert_eq!(w.attachment_count().await, 0);
}

/// The same outside file linked twice in one item is copied once and
/// attached once; a later item on the card linking the same bytes reuses
/// that copy and that attachment: never a duplicate.
#[tokio::test]
async fn the_same_outside_file_is_copied_and_attached_once() {
    let w = world().await;
    w.open_project().await;
    let notes = w.outside_file("notes.md", 18);

    let made = w
        .comment(
            "c1",
            &["planner"],
            vec![
                w.file_link("r1", &notes, (3, 18)),
                w.file_link("r2", &notes, (1, 2)),
            ],
        )
        .await
        .expect("two links to one outside file");
    assert_eq!(made.attached, 1, "one attachment");
    assert_eq!(w.copies(), ["notes.md"], "one copy");
    let comments = w.comments().await;
    let first = linked_ids(&comments[0]);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0], first[1], "both links point at the one attachment");

    let again = w
        .comment("c2", &["planner"], vec![w.file_link("r1", &notes, (5, 6))])
        .await
        .expect("a later link to the same bytes");
    assert_eq!(again.attached, 0, "no second attachment");
    assert_eq!(w.copies(), ["notes.md"], "no second copy");
    assert_eq!(w.attachment_count().await, 1);
    let comments = w.comments().await;
    let later = comments
        .iter()
        .find(|c| c.id == again.node_id)
        .expect("the later comment");
    assert_eq!(linked_ids(later), [first[0].clone()]);

    // Other bytes under the same name are another file.
    std::fs::write(&notes, numbered(19)).expect("edit the outside file");
    let changed = w
        .comment(
            "c3",
            &["planner"],
            vec![w.file_link("r1", &notes, (19, 19))],
        )
        .await
        .expect("a link to the changed file");
    assert_eq!(changed.attached, 1);
    assert_eq!(w.copies(), ["notes (2).md", "notes.md"]);

    // A copy that no longer holds the bytes is never reused for them.
    std::fs::write(
        w.repo.root().join(".hylla/attachments/notes (2).md"),
        b"tampered\n",
    )
    .expect("change the copy");
    let fresh = w
        .comment("c4", &["planner"], vec![w.file_link("r1", &notes, (1, 1))])
        .await
        .expect("a link once the copy changed");
    assert_eq!(fresh.attached, 1);
    assert_eq!(w.copies(), ["notes (2).md", "notes (3).md", "notes.md"]);
}

/// A file the person links is attached with the comment, recorded trusted
/// as their own pick, and reads by its pin; a second link to it at the same
/// commit adds no second attachment. An open from the card's files shows the
/// pinned bytes after the disk changes.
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
    assert_eq!(
        mine.attachments[0].pin,
        Some(KanbanAttachmentPin::Commit {
            commit: w.commit.clone(),
            branch: "main".to_owned(),
        }),
        "the board read shows the commit the link pinned"
    );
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
        .expect("the files list opens the pinned bytes");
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

/// A file an agent links asks first, with nothing read; once trusted it reads by its pin, and a
/// change or a delete on disk neither asks again nor refuses.
#[tokio::test]
async fn an_agent_linked_file_asks_first_then_reads_its_pin() {
    let w = world().await;
    let id = w.agent_link("a1", FILE).await;

    // With `.git` moved away a git read would fail; the answer is still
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

    // Trusted, it reads the pinned bytes.
    attachment_trust_set(&w.work, &w.settings, &id, TrustDecision::Trusted)
        .await
        .expect("trusted");
    assert!(matches!(
        link_read(&w.work, &w.settings, &id).await.expect("read"),
        LinkRead::Pinned { .. }
    ));

    // An edit on disk is not a change to the pinned bytes.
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

    // Deleted on disk, a file is still asked about and read by its pin.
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

/// With the repository made unreadable, an untrusted link still answers the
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

    // tester is not on the card and this is not sent to them; the outside
    // file it also links was copied in, and goes with the refusal.
    w.settings
        .board_identity_bind("tester", "7f000000-0000-4000-8000-000000000001")
        .await
        .expect("tester");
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
                        name: "tester".to_owned(),
                        id: None,
                    },
                },
            ],
        )
        .await;
    let Err(e) = tagged else {
        panic!("tester is not on the card, nor sent this comment");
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
        "Only someone on this card, or someone this goes to, can be mentioned. Nothing was sent."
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

    w.comment(
        "c4",
        &["planner"],
        vec![LinkRequest {
            key: "p".to_owned(),
            target: LinkRequestTarget::Person {
                name: "planner".to_owned(),
                id: Some(PLANNER.to_owned()),
            },
        }],
    )
    .await
    .expect("a comment mentions whom it is sent to");
    let wrong = w
        .comment(
            "c5",
            &["planner"],
            vec![LinkRequest {
                key: "p".to_owned(),
                target: LinkRequestTarget::Person {
                    name: "planner".to_owned(),
                    id: Some("6c1f2d3e-4b5a-4978-8a6b-5c4d3e2f1a0b".to_owned()),
                },
            }],
        )
        .await;
    assert!(
        matches!(wrong, Err(CardWriteError::BadLink { .. })),
        "a name and an id that are not one person: {wrong:?}"
    );
}

/// A mention of a declared default recipient that has never bound a session
/// or written is by an id made for them then, kept, and the one their own
/// writes later use: a mention has a name and an id.
#[tokio::test]
async fn a_mention_of_a_recipient_with_no_id_yet_makes_their_one_id() {
    let w = world().await;
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned(), "valv".to_owned()],
        })
        .await
        .expect("valv is a declared recipient");
    assert_eq!(
        w.settings.board_names().await.expect("names").id_of("valv"),
        None,
        "valv has no id yet"
    );
    w.comment(
        "c1",
        &["valv"],
        vec![LinkRequest {
            key: "v".to_owned(),
            target: LinkRequestTarget::Person {
                name: "valv".to_owned(),
                id: None,
            },
        }],
    )
    .await
    .expect("a mention of whom it is sent to");
    let kept = w
        .settings
        .board_author_id("valv", "never-minted")
        .await
        .expect("valv's id");
    assert_ne!(kept, "never-minted", "the mention made valv's id");
    let read = crate::work_board::kanban_card_now(&w.work, &w.settings, &w.card_id)
        .await
        .expect("read")
        .free_card
        .expect("card");
    assert_eq!(
        read.comments[0].links[0].target,
        KanbanLinkTarget::Person {
            id: kept,
            name: Some("valv".to_owned()),
        },
        "a name and its id"
    );
    let ghost = w
        .comment(
            "c2",
            &["planner"],
            vec![LinkRequest {
                key: "g".to_owned(),
                target: LinkRequestTarget::Person {
                    name: "ghost".to_owned(),
                    id: None,
                },
            }],
        )
        .await;
    assert!(
        matches!(ghost, Err(CardWriteError::BadLink { .. })),
        "a name the board does not know mints nothing: {ghost:?}"
    );
    assert_eq!(
        w.settings
            .board_names()
            .await
            .expect("names")
            .id_of("ghost"),
        None
    );
}

/// A tag is stored by id only, so the screen can say who it is only if the
/// read names them: by the name the board knows them by when it is read.
#[tokio::test]
async fn a_tag_reads_with_the_name_its_person_goes_by() {
    let w = world().await;
    w.comment("c1", &["planner"], Vec::new())
        .await
        .expect("a comment to planner");
    w.comment(
        "c2",
        &["planner"],
        vec![LinkRequest {
            key: "p".to_owned(),
            target: LinkRequestTarget::Person {
                name: "planner".to_owned(),
                id: None,
            },
        }],
    )
    .await
    .expect("planner is on the card");
    let tagged = vec![KanbanLink {
        key: "p".to_owned(),
        target: KanbanLinkTarget::Person {
            id: PLANNER.to_owned(),
            name: Some("planner".to_owned()),
        },
    }];

    let whole = crate::work_board::kanban_card_now(&w.work, &w.settings, &w.card_id)
        .await
        .expect("read")
        .free_card
        .expect("card");
    assert_eq!(whole.comments[1].links, tagged, "the card read whole");

    // The board's own list leaves thread texts out but keeps each item's
    // links, named the same way, so no screen ever has only an id to show.
    w.settings
        .seed_default_board_sessions()
        .await
        .expect("sessions");
    let changes = crate::board_sync::kanban_board_since(
        &w.work,
        &w.settings,
        None,
        None,
        &crate::dto::KanbanBoardSinceRequest::default(),
    )
    .await
    .expect("changes");
    let light = changes
        .free_cards
        .iter()
        .find(|c| c.id == w.card_id)
        .expect("the card on the board");
    assert_eq!(light.comments[1].links, tagged, "the board's list");
}

/// The person changes who a card goes to from the screen: each name is
/// checked as a pick is, a line names who changed what, a card may go to no
/// one, and a change made with the title, text or links is refused with
/// nothing changed.
#[tokio::test]
async fn the_person_changes_who_a_card_goes_to() {
    let w = world().await;
    let read = || async {
        crate::work_board::kanban_card(&w.work, &w.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
    };
    let edit = |to: &[&str], version: String| crate::dto::CardEditRequest {
        card_id: w.card_id.clone(),
        card_version: version,
        title: None,
        body: None,
        links: None,
        to: Some(to.iter().map(|s| (*s).to_owned()).collect()),
        editors: None,
        make_project_owned: false,
    };
    let limits = limits();
    let change = |request| {
        crate::board_control::kanban_card_edit(&w.work, &w.settings, &limits, request, person())
    };

    let before = read().await;
    assert_eq!(before.to, ["builder"]);
    change(edit(&["builder", "planner"], before.version))
        .await
        .expect("planner added");
    let added = read().await;
    assert_eq!(added.to, ["builder", "planner"]);
    assert!(
        added.comments.iter().all(|c| c.change.is_none()),
        "the line is history, not thread"
    );
    let line = added.history.last().expect("a line");
    assert_eq!(
        (line.author.as_str(), line.body.as_str()),
        ("developer", "Added planner.")
    );
    assert_eq!(
        line.change.as_ref().and_then(|c| c["action"].as_str()),
        Some("recipients")
    );

    let ghost = change(edit(&["ghost"], added.version.clone()))
        .await
        .expect_err("no one is called ghost");
    assert!(
        matches!(ghost, crate::work_board::CardChangeError::Recipients(_)),
        "{ghost:?}"
    );
    let mut mixed = edit(&["planner"], added.version.clone());
    mixed.title = Some("New title".to_owned());
    let mixed = change(mixed).await.expect_err("one change per line");
    assert!(
        matches!(
            mixed,
            crate::work_board::CardChangeError::RecipientsWithText
        ),
        "{mixed:?}"
    );
    assert_eq!(read().await.to, ["builder", "planner"], "nothing changed");
    // Who may edit goes on its own too, and only the card's author names it.
    let editors_with = |set: &dyn Fn(&mut crate::dto::CardEditRequest)| {
        let mut request = crate::dto::CardEditRequest {
            to: None,
            editors: Some(vec!["builder".to_owned()]),
            ..edit(&[], added.version.clone())
        };
        set(&mut request);
        request
    };
    for (what, request) in [
        (
            "to",
            editors_with(&|r| r.to = Some(vec!["planner".to_owned()])),
        ),
        ("title", editors_with(&|r| r.title = Some("New".to_owned()))),
        ("body", editors_with(&|r| r.body = Some("New".to_owned()))),
        ("links", editors_with(&|r| r.links = Some(Vec::new()))),
    ] {
        let both = change(request).await.expect_err("one change per line");
        assert!(
            matches!(both, crate::work_board::CardChangeError::EditorsWithOther),
            "{what}: {both:?}"
        );
    }

    change(edit(&[], added.version)).await.expect("to no one");
    let none = read().await;
    assert!(none.to.is_empty());
    assert_eq!(
        none.history.last().map(|l| l.body.as_str()),
        Some("Removed builder and planner.")
    );

    // A card an agent made for the person: the person keeps themself on it
    // and adds another. Only the card's maker can never be one it goes to.
    let made = w
        .work
        .create_card(
            hylla_work::NewCard {
                key: "for-me".to_owned(),
                author: Author::new("planner").expect("author"),
                title: "For the person".to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
                to: vec!["developer".to_owned()],
            },
            &hylla_work::DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("an agent's card");
    let theirs = || async {
        crate::work_board::kanban_card(&w.work, made.id.as_str())
            .await
            .expect("read")
            .free_card
            .expect("card")
    };
    let mine = |to: &[&str], version: String| crate::dto::CardEditRequest {
        card_id: made.id.as_str().to_owned(),
        ..edit(to, version)
    };
    change(mine(&["developer", "builder"], theirs().await.version))
        .await
        .expect("the person keeps themself and adds builder");
    let kept = theirs().await;
    assert_eq!(kept.to, ["developer", "builder"]);
    let maker = change(mine(&["planner"], kept.version))
        .await
        .expect_err("a card never goes to its maker");
    assert!(
        matches!(
            maker,
            crate::work_board::CardChangeError::Recipients(
                crate::card_write::RecipientError::ToSelf { .. }
            )
        ),
        "{maker:?}"
    );
    // The person names no editor on an agent's card: only its author does.
    let naming = crate::dto::CardEditRequest {
        to: None,
        editors: Some(vec!["builder".to_owned()]),
        ..mine(&[], theirs().await.version)
    };
    let naming = change(naming)
        .await
        .expect_err("only the author names editors");
    assert!(
        matches!(&naming, crate::work_board::CardChangeError::NotAllowed(_))
            && naming
                .to_string()
                .contains("Only planner, who made this card, names who may edit it"),
        "{naming:?}"
    );
    assert!(
        theirs()
            .await
            .history
            .iter()
            .all(|c| c.change.as_ref().and_then(|c| c["action"].as_str()) != Some("editors"))
    );
}

impl World {
    /// A card in "todo", by `key`.
    async fn todo_card(&self, key: &str) -> String {
        card_create(
            &self.work,
            &self.settings,
            &person(),
            CardCreateRequest {
                key: key.to_owned(),
                title: format!("Card {key}"),
                body: String::new(),
                column: "todo".to_owned(),
                to: Some(vec!["builder".to_owned()]),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("card")
        .card_id
    }

    /// Other cards up to `count` in all, each with two comments, so the board
    /// grows around the cards a test reads.
    async fn grow_to(&self, made: &mut usize, count: usize) {
        for index in *made..count {
            let card = self.todo_card(&format!("other-{index}")).await;
            let card = crate::parse_node_id(&card).expect("card id");
            for entry in 0..2 {
                self.work
                    .create(
                        NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: format!("other-{index}-{entry}"),
                            author: Author::new("writer").expect("writer"),
                            body: "Another card's thread. ".repeat(16),
                            to: Vec::new(),
                        },
                        &[(hylla_work::WorkEdgeKind::On, card.clone())],
                    )
                    .await
                    .expect("other thread entry");
            }
        }
        *made = count;
    }
}

/// A linked file read costs the same rows on a board of any size: its access
/// check reads only what places that file on its card, never the board. Both
/// an untrusted file, which answers the trust question, and a trusted one,
/// read by its pin, are measured. Card speed-3-card-scoped-reads-2026-11-12.
#[tokio::test]
async fn a_link_read_reads_the_same_rows_on_a_board_of_any_size() {
    let w = world_on(true).await;
    let trusted = w.agent_link("a1", FILE).await;
    attachment_trust_set(&w.work, &w.settings, &trusted, TrustDecision::Trusted)
        .await
        .expect("trusted");
    let untrusted = w.agent_link("a2", "README.md").await;
    let mut made = 0;
    // (other cards, trusted read rows, untrusted read rows)
    let mut measured: Vec<(usize, u64, u64)> = Vec::new();
    for others in [0, 16, 64] {
        w.grow_to(&mut made, others).await;
        let mut rows = Vec::new();
        for id in [&trusted, &untrusted] {
            let before = w.work.reader_payload_row_count().expect("real adapter");
            let read = link_read(&w.work, &w.settings, id).await.expect("read");
            rows.push(w.work.reader_payload_row_count().expect("rows") - before);
            match (id == &trusted, read) {
                (true, LinkRead::Pinned { .. }) | (false, LinkRead::TrustRequired { .. }) => {}
                (_, other) => panic!("{id}: {other:?}"),
            }
        }
        measured.push((others, rows[0], rows[1]));
    }
    let (_, trusted_rows, untrusted_rows) = measured[0];
    for &(others, t, u) in &measured {
        assert_eq!(
            (t, u),
            (trusted_rows, untrusted_rows),
            "beside {others} other cards a link read (trusted, untrusted) {t}, {u} rows; \
             on the bare board {trusted_rows}, {untrusted_rows}: {measured:?}"
        );
    }
}

/// The access check a link read makes on the rows it reads answers as the
/// check on the whole board answered, for the person and for an agent who may
/// not see "todo": a file on a comment on an archived card, on a sub-card two
/// levels down, and on an open card; an id naming no file; and a card's id
/// given as a file's. The reply is the one that check leads to.
#[tokio::test]
async fn a_link_read_answers_as_the_whole_board_check_answered() {
    let w = world().await;
    let board = hylla_work::Board::new(&w.work, &w.settings);
    let node = |id: &String| {
        let id = crate::parse_node_id(id).expect("id");
        let work = &w.work;
        async move { work.node(&id).await.expect("card") }
    };
    let archived = w.todo_card("archived").await;
    let on_archived = w.agent_link_on(&archived, "on-archived", FILE).await;
    board
        .archive(&node(&archived).await, &person(), true)
        .await
        .expect("archive");
    let parent = w.todo_card("parent").await;
    let child = w.todo_card("child").await;
    let grandchild = w.todo_card("grandchild").await;
    for (card, under) in [(&child, &parent), (&grandchild, &child)] {
        let under = crate::parse_node_id(under).expect("id");
        board
            .reparent(&node(card).await, &person(), Some(&under))
            .await
            .expect("reparent");
    }
    let on_deep = w.agent_link_on(&grandchild, "on-deep", FILE).await;
    let on_comment = w.agent_link("on-comment", FILE).await;
    let nothing = w
        .work
        .id_for(WorkNodeKind::Attachment, "no-such-file")
        .expect("id")
        .as_str()
        .to_owned();

    let head = w.work.head().await.expect("whole board");
    let at = w.work.high_water().await.expect("pin");
    let agent = hylla_work::Sight::new(
        hylla_work::Reader::Agent,
        ["todo".to_owned()].into_iter().collect(),
    );
    for target in [&on_archived, &on_deep, &on_comment, &nothing, &w.card_id] {
        let id = crate::parse_node_id(target).expect("id");
        let subject = hylla_work::Subject::Attachment(&id);
        let view = w.work.sight_head_at(&[subject], at).await.expect("view");
        for sight in [hylla_work::Sight::person(), agent.clone()] {
            assert_eq!(
                sight.sees_in(&view, None, subject).expect("narrow"),
                sight.sees(&head, None, subject).expect("whole"),
                "{target} as {:?}",
                sight.reader()
            );
        }
        let read = link_read(&w.work, &w.settings, target).await;
        if [&nothing, &w.card_id].contains(&target) {
            assert!(
                matches!(&read, Err(KanbanBoardError::Work(WorkError::UnknownAttachment { id }))
                    if id == target),
                "{target}: {read:?}"
            );
        } else {
            match read.expect("read") {
                LinkRead::TrustRequired { trust } => assert_eq!(&trust.attachment_id, target),
                other => panic!("{target}: asked first, not {other:?}"),
            }
        }
    }
    let deep = crate::parse_node_id(&on_deep).expect("id");
    assert!(
        !agent
            .sees(&head, None, hylla_work::Subject::Attachment(&deep))
            .expect("whole"),
        "control: the agent's check hides a file in a column it may not see"
    );
}

#[path = "card_write_archived_link_tests.rs"]
mod archived_link_tests;

#[path = "card_link_title_tests.rs"]
mod card_link_title_tests;

#[tokio::test]
async fn mismatched_keys_are_a_plain_refusal_not_a_file_error() {
    let w = world().await;
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".into(), "valv".into()],
        })
        .await
        .unwrap();
    let err = w
        .comment_text(
            &Author::new("builder").unwrap(),
            "missing",
            &["valv"],
            vec![LinkRequest {
                key: "v".into(),
                target: LinkRequestTarget::Person {
                    name: "valv".into(),
                    id: None,
                },
            }],
            "[missing](./ref/r1)".into(),
        )
        .await
        .unwrap_err();
    assert_eq!(w.settings.board_names().await.unwrap().id_of("valv"), None);
    let said = crate::card_write::card_write_refusal(&err);
    assert!(said.error.contains("Missing from links: r1."), "{said:?}");
    assert!(w.comments().await.is_empty());
}
