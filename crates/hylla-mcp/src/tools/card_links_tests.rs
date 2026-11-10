//! Links an agent writes through the board tools: data beside the text, each resolved at write.
//! A file link attaches the file pinned to the commit `HEAD` is at, or to its bytes when no commit
//! holds it, and records no trust, so whoever opens it in Hylla is asked first whether they trust
//! the file; a person is linked by a name already on the card; a card or comment by its id.
//!
//! Real `work.db` and `settings.db`, real files in a real project folder.

use std::path::PathBuf;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};

use super::*;
use crate::ScopeBinding;

const CARD: &str = "links";
const BUILDER: &str = "6c1f2d3e-4b5a-4978-8a6b-5c4d3e2f1a0b";

/// A board card the orchestrator made for `builder`, a project folder holding `notes.md`, and
/// the serve's two databases.
struct World {
    _dir: tempfile::TempDir,
    project: PathBuf,
    settings: hylla_settings::SettingsDb,
    work_db: Utf8PathBuf,
}

fn cascade(toml: &str) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(toml).expect("shipped definition"));
    cascade
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("real");
        let project = base.join("project");
        std::fs::create_dir(&project).expect("project");
        std::fs::write(
            project.join("notes.md"),
            b"line 1\nline 2\nline 3\nline 4\nline 5\n",
        )
        .expect("notes");
        // Apart from the project: nothing in Hylla's own data folder is ever attached.
        let data = base.join("data");
        std::fs::create_dir(&data).expect("data");
        let work_db = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
            .await
            .expect("work.db");
        work.create_card(
            NewCard {
                key: CARD.into(),
                author: Author::new("orchestrator").expect("author"),
                title: "Links".into(),
                column: "backlog".into(),
                body: "b".into(),
                to: vec!["builder".into()],
            },
            &hylla_work::DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("card");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        settings
            .board_identity_bind("builder", BUILDER)
            .await
            .expect("builder bound");
        Self {
            _dir: dir,
            project,
            settings,
            work_db,
        }
    }

    /// The orchestrator's serve, working in the project.
    async fn orch(&self) -> HyllaServer {
        self.serve(None).await
    }

    async fn serve(&self, pin: Option<CardPin>) -> HyllaServer {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("storage");
        let work = WorkGraph::open_at(&self.work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
            .await
            .expect("work.db");
        let limits =
            WorkLimits::resolve(&cascade(hylla_config::WORK_LIMITS_DEFAULTS_TOML)).expect("limits");
        let mut server =
            HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage))
                .with_notify(hylla_config::NotifyConfig::Disabled)
                .with_work(work)
                .with_work_limits(limits)
                .with_settings(self.settings.clone())
                .with_working_dir(&self.project);
        if let Some(pin) = pin {
            server = server.with_card_pin(pin);
        }
        server
    }

    fn notes(&self) -> String {
        self.project.join("notes.md").display().to_string()
    }

    async fn card(&self, server: &HyllaServer) -> CardDto {
        server
            .run_card_get(CardGetParams {
                card_id: CARD.into(),
                include_threads: None,
            })
            .await
            .expect("the card")
    }
}

fn link(key: &str, target: LinkTargetWire) -> LinkWire {
    LinkWire {
        key: key.into(),
        target,
    }
}

fn notes_lines(w: &World, start: u32, end: u32) -> LinkTargetWire {
    LinkTargetWire::File {
        path: w.notes(),
        lines: Some(LinkSpan { start, end }),
        branch: None,
    }
}

fn comment(body: &str, links: Vec<LinkWire>) -> CardCommentParams {
    CardCommentParams {
        card_key: Some(CARD.into()),
        author: Some("orchestrator".into()),
        body: body.into(),
        links,
        ..CardCommentParams::default()
    }
}

/// The plan's red test and the agent half of T17 in process: an agent's comment linking lines of
/// a file reads back with the link and the file among its attachments, and nothing marks the file
/// trusted, so the person is asked before it first opens.
#[tokio::test]
async fn a_comment_links_a_file_and_the_card_read_shows_both() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_comment(comment(
        "see [the notes](./ref/r1)",
        vec![link("r1", notes_lines(&w, 2, 3))],
    ))
    .await
    .expect("a comment with a file link");

    let card = w.card(&orch).await;
    let said = &card.comments[0];
    let [attached] = said.attachments.as_slice() else {
        panic!("one file on the comment: {:?}", said.attachments);
    };
    assert_eq!(attached.path, w.notes());
    assert_eq!(
        said.links,
        vec![LinkDto {
            key: "r1".into(),
            target: LinkTargetDto::File {
                attachment_id: attached.attachment_id.clone(),
                lines: Some(LinkSpan { start: 2, end: 3 }),
            },
        }]
    );
    assert_eq!(
        w.settings
            .file_trust_check(&attached.path, &attached.sha256)
            .await
            .expect("trust read"),
        hylla_settings::FileTrust::Unknown,
        "an agent's link records no trust: the person is asked first"
    );
}

/// A person link names someone already on the card, by the name an agent knows, and reads back
/// with their id and current name. A name the board does not know is refused, and nothing is
/// written.
#[tokio::test]
async fn a_person_link_names_someone_on_the_card() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_comment(comment(
        "[builder](./ref/p), over to you",
        vec![link(
            "p",
            LinkTargetWire::Person {
                name: "builder".into(),
            },
        )],
    ))
    .await
    .expect("a tag of someone on the card");
    let card = w.card(&orch).await;
    assert_eq!(
        card.comments[0].links,
        vec![LinkDto {
            key: "p".into(),
            target: LinkTargetDto::Person {
                id: BUILDER.into(),
                name: Some("builder".into()),
            },
        }]
    );

    let unknown = orch
        .run_card_comment(comment(
            "[nobody](./ref/p)",
            vec![link(
                "p",
                LinkTargetWire::Person {
                    name: "nobody".into(),
                },
            )],
        ))
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), "link-invalid", "{unknown:?}");
    assert!(unknown.to_string().contains("nobody"), "{unknown}");
    assert_eq!(w.card(&orch).await.comments.len(), 1, "nothing was written");
}

/// A card is linked by its key and a comment by its node id; each reads back naming what it
/// points at. A comment target that is a card is refused with nothing written.
#[tokio::test]
async fn card_and_comment_links_name_what_they_point_at() {
    let w = World::new().await;
    let orch = w.orch().await;
    let first = orch
        .run_card_comment(comment("first", Vec::new()))
        .await
        .expect("first");
    orch.run_card_comment(comment(
        "[this card](./ref/c) and [that](./ref/m)",
        vec![
            link(
                "c",
                LinkTargetWire::Card {
                    card_id: CARD.into(),
                },
            ),
            link(
                "m",
                LinkTargetWire::Comment {
                    node_id: first.node_id.clone(),
                },
            ),
        ],
    ))
    .await
    .expect("links to a card and a comment");
    let card = w.card(&orch).await;
    let linked = card
        .comments
        .iter()
        .find(|c| !c.links.is_empty())
        .expect("the linking comment");
    assert_eq!(
        linked.links,
        vec![
            LinkDto {
                key: "c".into(),
                target: LinkTargetDto::Card {
                    card_id: CARD.into(),
                    node_id: card.node_id.clone(),
                },
            },
            LinkDto {
                key: "m".into(),
                target: LinkTargetDto::Comment {
                    node_id: first.node_id.clone(),
                    card_id: Some(CARD.into()),
                },
            },
        ]
    );

    let wrong = orch
        .run_card_comment(comment(
            "[x](./ref/x)",
            vec![link(
                "x",
                LinkTargetWire::Comment {
                    node_id: card.node_id.clone(),
                },
            )],
        ))
        .await
        .unwrap_err();
    assert_eq!(wrong.code(), "link-invalid", "{wrong:?}");
    assert_eq!(w.card(&orch).await.comments.len(), 2, "nothing was written");
}

/// A card-pinned agent links only cards it reaches: its own. Another card is refused as any
/// other write naming it is, and nothing is written.
#[tokio::test]
async fn a_pinned_agent_links_only_the_card_it_reaches() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_create(CardCreateParams {
        card_id: Some("elsewhere".into()),
        author: "orchestrator".into(),
        column: "backlog".into(),
        title: "Elsewhere".into(),
        body: "b".into(),
        ..CardCreateParams::default()
    })
    .await
    .expect("another card");
    let agent = w
        .serve(Some(
            CardPin::from_optional_parts(Some(CARD.into()), Some("builder".into()))
                .expect("pin")
                .expect("bound"),
        ))
        .await;
    let refused = agent
        .run_card_comment(CardCommentParams {
            body: "[there](./ref/e)".into(),
            links: vec![link(
                "e",
                LinkTargetWire::Card {
                    card_id: "elsewhere".into(),
                },
            )],
            ..CardCommentParams::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "card-outside-pin", "{refused:?}");
    agent
        .run_card_comment(CardCommentParams {
            body: "[here](./ref/h) and [lines](./ref/f)".into(),
            links: vec![
                link(
                    "h",
                    LinkTargetWire::Card {
                        card_id: CARD.into(),
                    },
                ),
                link("f", notes_lines(&w, 1, 1)),
            ],
            ..CardCommentParams::default()
        })
        .await
        .expect("its own card and a file");
    let card = w.card(&orch).await;
    assert_eq!(card.comments.len(), 1, "{:?}", card.comments);
    assert_eq!(card.comments[0].links.len(), 2);
}

/// A new card, a question, an answer and a follow-up each carry links: each linked file is
/// attached, once per card, and each item reads back with its links.
#[tokio::test]
async fn a_card_question_answer_and_follow_up_carry_links() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_create(CardCreateParams {
        card_id: Some("made".into()),
        author: "orchestrator".into(),
        column: "backlog".into(),
        title: "Made".into(),
        body: "[notes](./ref/n)".into(),
        links: vec![link("n", notes_lines(&w, 1, 2))],
        ..CardCreateParams::default()
    })
    .await
    .expect("a card with a link");
    let made = orch
        .run_card_get(CardGetParams {
            card_id: "made".into(),
            include_threads: None,
        })
        .await
        .expect("made");
    assert_eq!(made.links.len(), 1);
    assert_eq!(
        made.attachments.len(),
        1,
        "the file is attached to the card"
    );

    let asked = orch
        .run_question_ask(QuestionAskParams {
            card_id: CARD.into(),
            author: "orchestrator".into(),
            title: "These lines?".into(),
            body: "[these](./ref/q)".into(),
            links: vec![link("q", notes_lines(&w, 3, 4))],
            to: vec!["builder".into()],
            ..QuestionAskParams::default()
        })
        .await
        .expect("a question with a link");
    let reply = |follow_up| QuestionAnswerParams {
        question_id: asked.node_id.clone(),
        author: "builder".into(),
        body: "[yes, and](./ref/a)".into(),
        follow_up,
        links: vec![link("a", notes_lines(&w, 5, 5))],
    };
    orch.run_question_answer(reply(Some(FollowUpParams {
        title: "And line 5?".into(),
        refs: Vec::new(),
        work_refs: Vec::new(),
    })))
    .await
    .expect("a follow-up with a link");
    orch.run_question_answer(reply(None))
        .await
        .expect("an answer with a link");

    let card = w.card(&orch).await;
    let question = card
        .questions
        .iter()
        .find(|q| q.node_id == asked.node_id)
        .expect("the question");
    assert_eq!(question.links.len(), 1);
    assert_eq!(question.answers[0].links.len(), 1);
    let follow_up = card
        .questions
        .iter()
        .find(|q| q.node_id != asked.node_id)
        .expect("the follow-up");
    assert_eq!(follow_up.links.len(), 1);
    let files: usize = card.questions.iter().map(|q| q.attachments.len()).sum();
    assert_eq!(
        files, 1,
        "one file, linked three times on one card, is attached once"
    );
}

/// An edit's links replace the card's; an edit that leaves them out keeps them.
#[tokio::test]
async fn an_edit_replaces_the_cards_links_and_one_without_keeps_them() {
    let w = World::new().await;
    let orch = w.orch().await;
    let edit = |body: &str, links| CardEditParams {
        card_key: CARD.into(),
        author: "orchestrator".into(),
        version: None,
        title: None,
        body: Some(body.into()),
        links,
        to: None,
        editors: None,
    };
    orch.run_card_edit(edit(
        "[notes](./ref/n)",
        Some(vec![link("n", notes_lines(&w, 1, 1))]),
    ))
    .await
    .expect("an edit with a link");
    assert_eq!(w.card(&orch).await.links.len(), 1);

    orch.run_card_edit(edit("[notes](./ref/n), still", None))
        .await
        .expect("an edit leaving the links");
    assert_eq!(w.card(&orch).await.links.len(), 1, "kept");

    orch.run_card_edit(edit("no links", Some(Vec::new())))
        .await
        .expect("an edit clearing the links");
    assert!(w.card(&orch).await.links.is_empty());
}

/// An escalation carries its links and is still an escalation.
#[tokio::test]
async fn an_escalation_carries_its_links() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_comment(CardCommentParams {
        escalate: true,
        ..comment("[look](./ref/l)", vec![link("l", notes_lines(&w, 2, 2))])
    })
    .await
    .expect("an escalation with a link");
    let card = w.card(&orch).await;
    assert_eq!(card.comments[0].kind, "escalation");
    assert_eq!(card.comments[0].links.len(), 1);
    assert_eq!(card.comments[0].attachments.len(), 1);
}

/// Every file under `dir`, at any depth.
fn files_under(dir: &std::path::Path) -> std::collections::BTreeSet<PathBuf> {
    let mut found = std::collections::BTreeSet::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in std::fs::read_dir(&next).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                todo.push(path);
            } else {
                found.insert(path);
            }
        }
    }
    found
}

impl World {
    /// A file beside the project, not in it, so linking it copies it in, into the attachments
    /// folder the project is given here.
    async fn outside(&self) -> String {
        let folder = self.project.join(".hylla").join("attachments");
        self.settings
            .attachment_folder_for_set(
                self.project.to_str().expect("utf8"),
                Some(folder.to_str().expect("utf8")),
            )
            .await
            .expect("the project's attachments folder");
        let path = self.project.parent().expect("base").join("outside.md");
        std::fs::write(&path, b"one\ntwo\nthree\n").expect("outside file");
        path.display().to_string()
    }

    /// A card the orchestrator made, with one comment on it whose node id is returned.
    async fn card_with_comment(&self, orch: &HyllaServer, key: &str) -> String {
        orch.run_card_create(CardCreateParams {
            card_id: Some(key.into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: key.into(),
            body: "b".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("another card");
        orch.run_card_comment(CardCommentParams {
            card_key: Some(key.into()),
            ..comment("over there", Vec::new())
        })
        .await
        .expect("a comment there")
        .node_id
    }

    fn agent_pin() -> CardPin {
        CardPin::from_optional_parts(Some(CARD.into()), Some("builder".into()))
            .expect("pin")
            .expect("bound")
    }
}

/// The refusal a link to a comment no one can see gets: the same words as for an id that names
/// nothing, so the refusal says nothing of where the comment is.
async fn hidden_comment_refusal(server: &HyllaServer, node_id: &str) -> String {
    let refused = server
        .run_card_comment(CardCommentParams {
            card_key: server.card_pin().is_none().then(|| CARD.into()),
            author: server.card_pin().is_none().then(|| "orchestrator".into()),
            body: "[that](./ref/m)".into(),
            links: vec![link(
                "m",
                LinkTargetWire::Comment {
                    node_id: node_id.into(),
                },
            )],
            ..CardCommentParams::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "link-invalid", "{refused:?}");
    refused.to_string().replace(node_id, "<id>")
}

/// A card-pinned agent reaches only its own card, so a comment on another card is not one it can
/// link: refused as an id that names nothing, never naming the card it is on, and nothing is
/// written.
#[tokio::test]
async fn a_pinned_agent_cannot_link_a_comment_on_another_card() {
    let w = World::new().await;
    let orch = w.orch().await;
    let there = w.card_with_comment(&orch, "elsewhere").await;
    let agent = w.serve(Some(World::agent_pin())).await;

    let refused = hidden_comment_refusal(&agent, &there).await;
    assert!(!refused.contains("elsewhere"), "{refused}");
    let nothing = hidden_comment_refusal(&agent, "00000000-0000-7000-8000-000000000000").await;
    assert_eq!(refused, nothing, "told apart from an id that names nothing");
    assert!(
        w.card(&orch).await.comments.is_empty(),
        "nothing was written"
    );
}

/// A comment on a card in a column that is the person's alone is not there to an agent: linking
/// it is refused as an id that names nothing, and nothing is written.
#[tokio::test]
async fn a_comment_on_a_private_card_cannot_be_linked() {
    let w = World::new().await;
    w.settings
        .board_column_add("mine", None)
        .await
        .expect("a column");
    let work = WorkGraph::open_at(&w.work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
        .await
        .expect("work.db");
    let private = work
        .create_card(
            NewCard {
                key: "private-card".into(),
                author: Author::new("developer").expect("author"),
                title: "Mine".into(),
                column: "mine".into(),
                body: "b".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["mine"]).expect("columns"),
        )
        .await
        .expect("a card in it");
    let said = work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "private-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "mine".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, private.id.clone())],
            EntryMeta::default(),
        )
        .await
        .expect("a comment on it");
    w.settings
        .board_column_set_private("mine", true)
        .await
        .expect("private");
    let orch = w.orch().await;

    let refused = hidden_comment_refusal(&orch, &said.id.to_string()).await;
    assert!(!refused.contains("private-card"), "{refused}");
    let nothing = hidden_comment_refusal(&orch, "00000000-0000-7000-8000-000000000000").await;
    assert_eq!(refused, nothing, "told apart from an id that names nothing");
    assert!(
        w.card(&orch).await.comments.is_empty(),
        "nothing was written"
    );
}

/// A link to a card, and to a comment on it, made while the card was open, reads back as unseen
/// once its column is the person's alone: the link is there, and nothing of what it points at is
/// said to an agent, not its key and not its id (DL-691 item 2).
#[tokio::test]
async fn a_link_to_what_turned_private_reads_as_unseen() {
    let w = World::new().await;
    w.settings
        .board_column_add("mine", None)
        .await
        .expect("a column");
    let work = WorkGraph::open_at(&w.work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
        .await
        .expect("work.db");
    let secret = work
        .create_card(
            NewCard {
                key: "secret-card".into(),
                author: Author::new("developer").expect("author"),
                title: "Mine".into(),
                column: "mine".into(),
                body: "b".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["mine"]).expect("columns"),
        )
        .await
        .expect("a card in it");
    let said = work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "secret-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "mine".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, secret.id.clone())],
            EntryMeta::default(),
        )
        .await
        .expect("a comment on it");
    let orch = w.orch().await;
    orch.run_card_comment(comment(
        "[that card](./ref/c) and [that comment](./ref/m) and [here](./ref/h)",
        vec![
            link(
                "c",
                LinkTargetWire::Card {
                    card_id: "secret-card".into(),
                },
            ),
            link(
                "m",
                LinkTargetWire::Comment {
                    node_id: said.id.to_string(),
                },
            ),
            link(
                "h",
                LinkTargetWire::Card {
                    card_id: CARD.into(),
                },
            ),
        ],
    ))
    .await
    .expect("linked while the card was open");
    w.settings
        .board_column_set_private("mine", true)
        .await
        .expect("private");

    let card = w.card(&orch).await;
    let linked = card
        .comments
        .iter()
        .find(|c| !c.links.is_empty())
        .expect("the linking comment");
    assert_eq!(
        linked.links,
        vec![
            LinkDto {
                key: "c".into(),
                target: LinkTargetDto::Unseen,
            },
            LinkDto {
                key: "m".into(),
                target: LinkTargetDto::Unseen,
            },
            LinkDto {
                key: "h".into(),
                target: LinkTargetDto::Card {
                    card_id: CARD.into(),
                    node_id: card.node_id.clone(),
                },
            },
        ]
    );
    let read = serde_json::to_string(&linked.links).expect("json");
    assert!(!read.contains("secret"), "{read}");
    assert!(!read.contains(&said.id.to_string()), "{read}");
}

impl World {
    /// A card keyed `key` in the column `mine`, which is then made the person's alone, after
    /// `before` has run on it while it was still open to agents.
    async fn turned_private<F, Fut>(&self, orch: &HyllaServer, key: &str, before: F)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        self.settings
            .board_column_add("mine", None)
            .await
            .expect("a column");
        orch.run_card_create(CardCreateParams {
            card_id: Some(key.into()),
            author: "orchestrator".into(),
            column: "mine".into(),
            title: "Mine".into(),
            body: "b".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("a card in it");
        before().await;
        self.settings
            .board_column_set_private("mine", true)
            .await
            .expect("private");
    }
}

/// A file attached to a card in a column that is the person's alone reads as unseen to an agent,
/// wherever the link to it is written: the read asks the one access check of the file's own card
/// (DL-691 items 2-3). No write makes such a link from another card today, so the stored link is
/// handed to the read as a visible item would carry it.
#[tokio::test]
async fn a_file_on_a_private_card_reads_as_unseen_from_a_visible_item() {
    let w = World::new().await;
    let orch = w.orch().await;
    w.turned_private(&orch, "mine-card", || async {
        orch.run_card_comment(CardCommentParams {
            card_key: Some("mine-card".into()),
            ..comment(
                "see [the notes](./ref/r1)",
                vec![link("r1", notes_lines(&w, 1, 2))],
            )
        })
        .await
        .expect("a file linked there while the card was open");
    })
    .await;
    let work = WorkGraph::open_at(&w.work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
        .await
        .expect("work.db");
    let mine = work
        .id_for(WorkNodeKind::Card, "mine-card")
        .expect("the private card");
    let [file] = work
        .card_files(&mine)
        .await
        .expect("its files")
        .try_into()
        .unwrap_or_else(|files: Vec<WorkNode>| panic!("one file on the private card: {files:?}"));
    let stored = [hylla_work::Link {
        key: "f".into(),
        target: hylla_work::LinkTarget::File {
            attachment: file.id.clone(),
            lines: None,
        },
    }];
    let head = work.head().await.expect("head");
    let ahead = orch
        .decisions_ahead("test", &work, &head)
        .await
        .expect("decisions");
    let read = |sight: &Sight| {
        link_dtos(&head, None, &stored, &shows_in(&head, &ahead, sight)).expect("links read")
    };

    assert_eq!(
        read(&orch.sight("test").await.expect("sight")),
        vec![LinkDto {
            key: "f".into(),
            target: LinkTargetDto::Unseen,
        }],
        "an agent sees that a link is there and nothing of the file"
    );
    assert_eq!(
        read(&Sight::person()),
        vec![LinkDto {
            key: "f".into(),
            target: LinkTargetDto::File {
                attachment_id: file.id.to_string(),
                lines: None,
            },
        }],
        "the person sees the file"
    );
}

/// A card in a column that is the person's alone is not there to an agent: it cannot read it, nor
/// write on it, whether it is pinned to it or is the orchestrator, and the refusal says the same as
/// for a card that does not exist (DL-574 item 3, DL-691 item 3).
#[tokio::test]
async fn an_agent_cannot_read_or_write_a_private_card() {
    let w = World::new().await;
    let orch = w.orch().await;
    w.turned_private(&orch, "mine-card", || async {}).await;
    let pinned = w
        .serve(Some(
            CardPin::from_optional_parts(Some("mine-card".into()), Some("builder".into()))
                .expect("pin")
                .expect("bound"),
        ))
        .await;

    // Every caller and tool is asked before any answer is judged, so a
    // refusal missing anywhere is said with all the others.
    let mut answers = Vec::new();
    for (who, server) in [("pinned", &pinned), ("orchestrator", &orch)] {
        let read = server
            .run_card_get(CardGetParams {
                card_id: "mine-card".into(),
                include_threads: None,
            })
            .await
            .map(|_| ())
            .map_err(|e| e.code());
        answers.push((who, "get", read));
        let wrote = server
            .run_card_comment(CardCommentParams {
                card_key: server.card_pin().is_none().then(|| "mine-card".into()),
                author: server.card_pin().is_none().then(|| "orchestrator".into()),
                body: "on your card".into(),
                ..CardCommentParams::default()
            })
            .await
            .map(|_| ())
            .map_err(|e| e.code());
        answers.push((who, "comment", wrote));
    }
    assert_eq!(
        answers,
        [
            ("pinned", "get", Err("card-not-found")),
            ("pinned", "comment", Err("card-not-found")),
            ("orchestrator", "get", Err("card-not-found")),
            ("orchestrator", "comment", Err("card-not-found")),
        ]
    );
    let work = WorkGraph::open_at(&w.work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
        .await
        .expect("work.db");
    let mine = work
        .id_for(WorkNodeKind::Card, "mine-card")
        .expect("the private card");
    assert!(
        work.head()
            .await
            .expect("head")
            .sources_into(&mine, WorkEdgeKind::On)
            .is_empty(),
        "nothing was written on it"
    );
}

/// A file from outside the project is copied in to be linked; when a later link in the same write
/// is refused, the copy goes again: no file is left in the project and nothing is attached.
#[tokio::test]
async fn a_refused_write_leaves_no_copy_made_for_its_links() {
    let w = World::new().await;
    let orch = w.orch().await;
    let outside = w.outside().await;
    let before = files_under(&w.project);

    let refused = orch
        .run_card_comment(comment(
            "[copied](./ref/c) [too far](./ref/x)",
            vec![
                link(
                    "c",
                    LinkTargetWire::File {
                        path: outside.clone(),
                        lines: Some(LinkSpan { start: 1, end: 2 }),
                        branch: None,
                    },
                ),
                link("x", notes_lines(&w, 4, 9)),
            ],
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "link-invalid", "{refused:?}");
    assert_eq!(files_under(&w.project), before, "the copy is gone");
    let card = w.card(&orch).await;
    assert!(card.comments.is_empty() && card.attachments.is_empty());

    // Positive control: the same file linked alone is copied in, so a copy was made above.
    orch.run_card_comment(comment(
        "[copied](./ref/c)",
        vec![link(
            "c",
            LinkTargetWire::File {
                path: outside,
                lines: Some(LinkSpan { start: 1, end: 2 }),
                branch: None,
            },
        )],
    ))
    .await
    .expect("the file alone links");
    assert_eq!(
        files_under(&w.project).len(),
        before.len() + 1,
        "linking a file from outside copies it in"
    );
}

/// An outcome carries links as a comment does.
#[tokio::test]
async fn an_outcome_carries_links() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_note(
        "hylla_card_outcome",
        WorkNodeKind::Outcome,
        CardNoteParams {
            card_key: Some(CARD.into()),
            author: Some("orchestrator".into()),
            body: "done: [notes](./ref/n)".into(),
            links: vec![link("n", notes_lines(&w, 1, 2))],
            ..CardNoteParams::default()
        },
    )
    .await
    .expect("an outcome with a link");
    let card = w.card(&orch).await;
    assert_eq!(card.outcomes[0].links.len(), 1, "{:?}", card.outcomes);
    assert_eq!(card.outcomes[0].attachments.len(), 1);
}

/// A card-pinned agent's question carries links.
#[tokio::test]
async fn a_pinned_agents_question_carries_links() {
    let w = World::new().await;
    let agent = w.serve(Some(World::agent_pin())).await;
    agent
        .run_card_ask(CardWriteParams {
            card_id: CARD.into(),
            agent_id: "builder".into(),
            body: "[these](./ref/q)?".into(),
            links: vec![link("q", notes_lines(&w, 3, 3))],
        })
        .await
        .expect("a question with a link");
    let card = w.card(&w.orch().await).await;
    assert_eq!(card.questions[0].links.len(), 1, "{:?}", card.questions);
    assert_eq!(card.questions[0].attachments.len(), 1);
}

/// Each board batch item that writes an item carries links: a new card, a question, a comment
/// and an outcome.
#[tokio::test]
async fn board_batch_items_carry_links() {
    let w = World::new().await;
    let orch = w.orch().await;
    let lines = |start, end| vec![link("n", notes_lines(&w, start, end))];
    orch.run_board_batch(BoardBatchParams {
        author: "orchestrator".into(),
        items: vec![
            BoardBatchItem::Create {
                card_key: Some("made".into()),
                column: "backlog".into(),
                title: "Made".into(),
                body: "[n](./ref/n)".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                parent_card_key: None,
                to: Vec::new(),
                links: lines(1, 1),
            },
            BoardBatchItem::Comment {
                card_key: "made".into(),
                body: "[n](./ref/n)".into(),
                escalate: false,
                label: None,
                notify: None,
                to: Vec::new(),
                links: lines(2, 2),
            },
            BoardBatchItem::Ask {
                card_key: CARD.into(),
                title: "Q".into(),
                body: "[n](./ref/n)".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                to: vec!["builder".into()],
                links: lines(3, 3),
            },
            BoardBatchItem::Outcome {
                card_key: CARD.into(),
                body: "[n](./ref/n)".into(),
                label: None,
                links: lines(4, 4),
            },
        ],
    })
    .await
    .expect("a batch with links");
    let made = orch
        .run_card_get(CardGetParams {
            card_id: "made".into(),
            include_threads: None,
        })
        .await
        .expect("made");
    assert_eq!(made.links.len(), 1, "the card");
    assert_eq!(made.comments[0].links.len(), 1, "the comment");
    let card = w.card(&orch).await;
    assert_eq!(card.questions[0].links.len(), 1, "the question");
    assert_eq!(card.outcomes[0].links.len(), 1, "the outcome");
}

/// A board batch whose later item has a bad link writes nothing, and leaves no copy an earlier
/// item's link made.
#[tokio::test]
async fn a_board_batch_refused_for_a_link_leaves_nothing() {
    let w = World::new().await;
    let orch = w.orch().await;
    let outside = w.outside().await;
    let before = files_under(&w.project);
    let refused = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![
                BoardBatchItem::Comment {
                    card_key: CARD.into(),
                    body: "[c](./ref/c)".into(),
                    escalate: false,
                    label: None,
                    notify: None,
                    to: Vec::new(),
                    links: vec![link(
                        "c",
                        LinkTargetWire::File {
                            path: outside,
                            lines: None,
                            branch: None,
                        },
                    )],
                },
                BoardBatchItem::Outcome {
                    card_key: CARD.into(),
                    body: "[x](./ref/x)".into(),
                    label: None,
                    links: vec![link("x", notes_lines(&w, 4, 9))],
                },
            ],
        })
        .await
        .unwrap_err();
    let said = refused.to_string();
    assert!(
        said.contains("item 1") && said.contains("lines 4 to 9"),
        "{said}"
    );
    assert_eq!(files_under(&w.project), before, "the copy is gone");
    let card = w.card(&orch).await;
    assert!(card.comments.is_empty() && card.outcomes.is_empty() && card.attachments.is_empty());
}

/// A default recipient who has never written has no board id until a mention makes one. So a
/// comment to them can link them, and a refused batch must not leave that id behind.
fn comment_to_planner(card_key: &str) -> BoardBatchItem {
    batch_note(card_key, &["planner"], link_to_planner())
}

fn link_to_planner() -> Vec<LinkWire> {
    vec![link(
        "p",
        LinkTargetWire::Person {
            name: "planner".into(),
        },
    )]
}

fn batch_note(card_key: &str, to: &[&str], links: Vec<LinkWire>) -> BoardBatchItem {
    BoardBatchItem::Comment {
        card_key: card_key.into(),
        body: "[planner](./ref/p)".into(),
        escalate: false,
        label: None,
        notify: None,
        to: to.iter().map(|name| (*name).to_owned()).collect(),
        links,
    }
}

impl World {
    /// A comment sent to them puts them on the card, and makes them no id.
    async fn planner_is_on_the_card(&self) {
        self.orch()
            .await
            .run_card_comment(CardCommentParams {
                to: vec!["planner".into()],
                ..comment("for the planner", Vec::new())
            })
            .await
            .expect("a comment to the planner");
        assert!(self.planners_id().await.is_none(), "still no id");
    }

    /// The refusal of a link to the planner, off the card: at item 0, with no row kept.
    async fn assert_refused_off_the_card(
        &self,
        refused: &CardToolError,
        authors: &[(String, String)],
    ) {
        let said = refused.to_string();
        assert!(
            said.contains("item 0") && said.contains("not on this card"),
            "{said}"
        );
        assert_eq!(
            self.settings.board_authors().await.expect("authors"),
            authors,
            "the refused batch left a settings row"
        );
        assert!(self.planners_id().await.is_none(), "no id was made");
    }

    async fn planner_is_a_default_with_no_id(&self) {
        self.settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["planner".to_owned()],
            })
            .await
            .expect("recipients");
        assert!(self.planners_id().await.is_none(), "no id yet");
    }

    async fn planners_id(&self) -> Option<String> {
        self.settings
            .board_authors()
            .await
            .expect("authors")
            .into_iter()
            .find_map(|(name, id)| (name == "planner").then_some(id))
    }
}

/// One bad item writes nothing: item 0 links a person with no id, item 1 names a key by its
/// start and refuses, and the id item 0 would have made is not in `settings.db`.
#[tokio::test]
async fn a_board_batch_refused_at_a_later_item_leaves_no_id_for_a_person_it_links() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    let authors = w.settings.board_authors().await.expect("authors");
    let refused = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![comment_to_planner(CARD), comment_to_planner("lin")],
        })
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("item 1"), "{refused}");
    assert_eq!(
        w.settings.board_authors().await.expect("authors"),
        authors,
        "the refused batch left a settings row"
    );
    assert!(w.card(&orch).await.comments.is_empty(), "nothing landed");
}

/// The same for the pinned agent's batch, which refuses an empty item.
#[tokio::test]
async fn a_card_batch_refused_at_a_later_item_leaves_no_id_for_a_person_it_links() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    w.planner_is_on_the_card().await;
    let agent = w.serve(Some(World::agent_pin())).await;
    let authors = w.settings.board_authors().await.expect("authors");
    let refused = agent
        .run_card_batch(CardBatchParams {
            card_id: CARD.into(),
            agent_id: "builder".into(),
            items: vec![
                CardBatchItem::Comment {
                    body: "[planner](./ref/p)".into(),
                    links: vec![link(
                        "p",
                        LinkTargetWire::Person {
                            name: "planner".into(),
                        },
                    )],
                },
                CardBatchItem::Comment {
                    body: " ".into(),
                    links: Vec::new(),
                },
            ],
        })
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("item 1"), "{refused}");
    assert_eq!(
        w.settings.board_authors().await.expect("authors"),
        authors,
        "the refused batch left a settings row"
    );
}

/// A link to someone the write would find off the card, in the pinned agent's batch: refused
/// while checking, with no id made for them.
#[tokio::test]
async fn a_card_batch_linking_a_person_off_the_card_writes_nothing() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let agent = w.serve(Some(World::agent_pin())).await;
    let orch = w.orch().await;
    let authors = w.settings.board_authors().await.expect("authors");
    let refused = agent
        .run_card_batch(CardBatchParams {
            card_id: CARD.into(),
            agent_id: "builder".into(),
            items: vec![CardBatchItem::Comment {
                body: "[planner](./ref/p)".into(),
                links: link_to_planner(),
            }],
        })
        .await
        .unwrap_err();
    w.assert_refused_off_the_card(&refused, &authors).await;
    assert!(w.card(&orch).await.comments.is_empty(), "nothing landed");
}

/// The same in the board batch, whose comment is sent to no one who would put them there.
#[tokio::test]
async fn a_board_batch_linking_a_person_off_the_card_writes_nothing() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    let authors = w.settings.board_authors().await.expect("authors");
    let refused = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![batch_note(CARD, &[], link_to_planner())],
        })
        .await
        .unwrap_err();
    w.assert_refused_off_the_card(&refused, &authors).await;
    assert!(w.card(&orch).await.comments.is_empty(), "nothing landed");
}

/// A known person off the card refuses while checking too, so the id an earlier item of the
/// batch owes is never made, and that earlier item never lands.
#[tokio::test]
async fn a_batch_linking_a_known_person_off_the_card_keeps_no_id_an_earlier_item_owes() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    w.settings
        .board_identity_bind("stranger", "00000000-0000-4000-8000-00000000abcd")
        .await
        .expect("stranger bound");
    let orch = w.orch().await;
    let authors = w.settings.board_authors().await.expect("authors");
    let refused = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![
                comment_to_planner(CARD),
                batch_note(
                    CARD,
                    &[],
                    vec![link(
                        "s",
                        LinkTargetWire::Person {
                            name: "stranger".into(),
                        },
                    )],
                ),
            ],
        })
        .await
        .unwrap_err();
    let said = refused.to_string();
    assert!(
        said.contains("item 1") && said.contains("not on this card"),
        "{said}"
    );
    assert_eq!(
        w.settings.board_authors().await.expect("authors"),
        authors,
        "the refused batch left a settings row"
    );
    assert!(w.card(&orch).await.comments.is_empty(), "nothing landed");
}

/// A link key the text could not name refuses while checking, with no id kept for the same
/// item's person.
#[tokio::test]
async fn a_batch_with_a_bad_link_key_keeps_no_id() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    let authors = w.settings.board_authors().await.expect("authors");
    let mut links = link_to_planner();
    links.push(link(
        "not a key",
        LinkTargetWire::Person {
            name: "planner".into(),
        },
    ));
    let refused = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![batch_note(CARD, &["planner"], links)],
        })
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("item 0"), "{refused}");
    assert_eq!(
        w.settings.board_authors().await.expect("authors"),
        authors,
        "the refused batch left a settings row"
    );
}

/// The controls: an earlier item of the batch puts its recipient on the card, so a later item
/// may link them, on a card the batch itself makes as well as one already there.
#[tokio::test]
async fn a_batch_links_a_person_an_earlier_item_put_on_the_card() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    let link_only = |card_key: &str| batch_note(card_key, &[], link_to_planner());
    let addressed = batch_note(CARD, &["planner"], Vec::new());
    let made = BoardBatchItem::Create {
        card_key: Some("made-here".into()),
        column: "backlog".into(),
        title: "made".into(),
        body: "b".into(),
        refs: Vec::new(),
        work_refs: Vec::new(),
        parent_card_key: None,
        to: vec!["planner".into()],
        links: Vec::new(),
    };
    orch.run_board_batch(BoardBatchParams {
        author: "orchestrator".into(),
        items: vec![addressed, link_only(CARD), made, link_only("made-here")],
    })
    .await
    .expect("every item lands");
    let id = w.planners_id().await.expect("the id is made");
    let card = w.card(&orch).await;
    let said = card
        .comments
        .iter()
        .find(|said| !said.links.is_empty())
        .expect("the comment that links");
    let LinkTargetDto::Person { id: linked, .. } = &said.links[0].target else {
        panic!("a person: {:?}", said.links);
    };
    assert_eq!(linked, &id);
}

/// The pinned agent's batch likewise: its own earlier item puts it on the card, so a later
/// item may link it.
#[tokio::test]
async fn a_card_batch_links_the_writer_of_an_earlier_item() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let pin = CardPin::from_optional_parts(Some(CARD.into()), Some("planner".into()))
        .expect("pin")
        .expect("bound");
    let agent = w.serve(Some(pin)).await;
    agent
        .run_card_batch(CardBatchParams {
            card_id: CARD.into(),
            agent_id: "planner".into(),
            items: vec![
                CardBatchItem::Comment {
                    body: "first".into(),
                    links: Vec::new(),
                },
                CardBatchItem::Comment {
                    body: "[planner](./ref/p)".into(),
                    links: link_to_planner(),
                },
            ],
        })
        .await
        .expect("both items land");
    let orch = w.orch().await;
    assert_eq!(w.card(&orch).await.comments.len(), 2);
}

/// A single comment takes the same check, so its refusal leaves no id either.
#[tokio::test]
async fn a_single_comment_linking_a_person_off_the_card_keeps_no_id() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    let authors = w.settings.board_authors().await.expect("authors");
    let refused = orch
        .run_card_comment(comment("[planner](./ref/p)", link_to_planner()))
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("not on this card"),
        "{refused}"
    );
    assert_eq!(
        w.settings.board_authors().await.expect("authors"),
        authors,
        "the refused comment left a settings row"
    );
}

/// The control: a batch that passes makes the id once, and both items link by it, so holding
/// the id back loses no link.
#[tokio::test]
async fn a_board_batch_that_passes_makes_the_id_once_and_links_by_it() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    orch.run_board_batch(BoardBatchParams {
        author: "orchestrator".into(),
        items: vec![comment_to_planner(CARD), comment_to_planner(CARD)],
    })
    .await
    .expect("both items land");
    let id = w.planners_id().await.expect("the id is made");
    let card = w.card(&orch).await;
    assert_eq!(card.comments.len(), 2, "{:?}", card.comments);
    for said in &card.comments {
        let [only] = said.links.as_slice() else {
            panic!("one link: {:?}", said.links);
        };
        let LinkTargetDto::Person { id: linked, .. } = &only.target else {
            panic!("a person: {:?}", only.target);
        };
        assert_eq!(linked, &id);
    }
}

/// A single write makes the id too, with no batch to wait for.
#[tokio::test]
async fn a_single_comment_makes_the_id_of_a_person_it_links() {
    let w = World::new().await;
    w.planner_is_a_default_with_no_id().await;
    let orch = w.orch().await;
    orch.run_card_comment(CardCommentParams {
        to: vec!["planner".into()],
        ..comment(
            "[planner](./ref/p)",
            vec![link(
                "p",
                LinkTargetWire::Person {
                    name: "planner".into(),
                },
            )],
        )
    })
    .await
    .expect("the comment");
    let id = w.planners_id().await.expect("the id is made");
    let card = w.card(&orch).await;
    let LinkTargetDto::Person { id: linked, .. } = &card.comments[0].links[0].target else {
        panic!("a person: {:?}", card.comments[0].links);
    };
    assert_eq!(linked, &id);
}

/// Each card batch item carries links: a comment, a question and an outcome.
#[tokio::test]
async fn card_batch_items_carry_links() {
    let w = World::new().await;
    let agent = w.serve(Some(World::agent_pin())).await;
    let lines = |start, end| vec![link("n", notes_lines(&w, start, end))];
    agent
        .run_card_batch(CardBatchParams {
            card_id: CARD.into(),
            agent_id: "builder".into(),
            items: vec![
                CardBatchItem::Comment {
                    body: "[n](./ref/n)".into(),
                    links: lines(1, 1),
                },
                CardBatchItem::Ask {
                    body: "[n](./ref/n)".into(),
                    links: lines(2, 2),
                },
                CardBatchItem::Outcome {
                    body: "[n](./ref/n)".into(),
                    links: lines(3, 3),
                },
            ],
        })
        .await
        .expect("a card batch with links");
    let card = w.card(&w.orch().await).await;
    assert_eq!(card.comments[0].links.len(), 1, "the comment");
    assert_eq!(card.questions[0].links.len(), 1, "the question");
    assert_eq!(card.outcomes[0].links.len(), 1, "the outcome");
}

/// An id given as a comment that names a card, or an entry on no card, is refused in the very
/// words used for an id that names nothing, so no refusal says what the id is.
#[tokio::test]
async fn a_comment_link_to_what_is_not_a_reachable_comment_reads_as_nothing() {
    let w = World::new().await;
    let orch = w.orch().await;
    let nothing = hidden_comment_refusal(&orch, "00000000-0000-7000-8000-000000000000").await;
    let card = w.card(&orch).await;
    assert_eq!(
        hidden_comment_refusal(&orch, &card.node_id).await,
        nothing,
        "a card's id is told apart from an id that names nothing"
    );
    let work = WorkGraph::open_at(&w.work_db, &cascade(STORAGE_WRITE_DEFAULTS_TOML))
        .await
        .expect("work.db");
    let loose = work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "loose-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "on nothing".into(),
                to: Vec::new(),
            },
            &[],
            EntryMeta::default(),
        )
        .await
        .expect("a comment on no card");
    assert_eq!(
        hidden_comment_refusal(&orch, &loose.id.to_string()).await,
        nothing,
        "a comment on no card is told apart from an id that names nothing"
    );
    assert!(
        w.card(&orch).await.comments.is_empty(),
        "nothing was written"
    );
}

/// Lines count from 1: the served schema says so, and a 0 is refused in plain words with nothing
/// written.
#[tokio::test]
async fn line_zero_is_refused_and_the_schema_says_lines_start_at_one() {
    let router = crate::HyllaServer::combined_tool_router();
    let tool = router
        .list_all()
        .into_iter()
        .find(|t| t.name == "hylla_card_comment")
        .expect("the comment tool is routed");
    let schema = serde_json::Value::Object((*tool.input_schema).clone());
    let targets = schema["properties"]["links"]["items"]["properties"]["target"]["oneOf"]
        .as_array()
        .expect("tagged link targets");
    let file = targets
        .iter()
        .find(|target| target["properties"]["kind"]["const"] == "file")
        .expect("file target");
    let span = file["properties"]["lines"]["anyOf"]
        .as_array()
        .expect("optional line span")
        .iter()
        .find(|span| span["type"] == "object")
        .expect("line span object");
    assert_eq!(span["properties"]["start"]["minimum"], 1, "{schema:#}");
    assert_eq!(span["properties"]["end"]["minimum"], 1, "{schema:#}");

    let w = World::new().await;
    let orch = w.orch().await;
    for (start, end) in [(0, 2), (0, 0)] {
        let refused = orch
            .run_card_comment(comment(
                "[zero](./ref/z)",
                vec![link("z", notes_lines(&w, start, end))],
            ))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "link-invalid", "{refused:?}");
        assert!(
            refused.to_string().contains("the first line is 1"),
            "{refused}"
        );
    }
    let card = w.card(&orch).await;
    assert!(card.comments.is_empty() && card.attachments.is_empty());
}

/// A second file beside the project, so linking it copies it in too.
fn outside_too(w: &World) -> String {
    let path = w.project.parent().expect("base").join("outside-too.md");
    std::fs::write(&path, b"four\nfive\n").expect("second outside file");
    path.display().to_string()
}

fn batch_comment(path: String) -> BoardBatchItem {
    BoardBatchItem::Comment {
        card_key: CARD.into(),
        body: "[c](./ref/c)".into(),
        escalate: false,
        label: None,
        notify: None,
        to: Vec::new(),
        links: vec![link(
            "c",
            LinkTargetWire::File {
                path,
                lines: None,
                branch: None,
            },
        )],
    }
}

/// A batch whose write fails midway, after every item passed its checks, keeps the copy the item
/// that landed made and leaves none for the items never attempted: the third item's copy, made
/// while it was checked, is gone, and nothing is attached for it.
#[tokio::test]
async fn a_batch_stopped_midway_leaves_no_copy_for_the_items_never_attempted() {
    let w = World::new().await;
    let orch = w.orch().await;
    let first = w.outside().await;
    let third = outside_too(&w);
    let before = files_under(&w.project);
    let work = orch.work_for(BOARD_BATCH).expect("work");
    let items = [
        batch_comment(first),
        BoardBatchItem::Create {
            card_key: Some("second".into()),
            column: "backlog".into(),
            title: "second".into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_key: None,
            to: Vec::new(),
            links: Vec::new(),
        },
        batch_comment(third),
    ];
    let mut plan = BoardPlan::default();
    let mut steps = Vec::new();
    for item in items {
        let step = orch
            .plan_item(work, &mut plan, "orchestrator", item)
            .await
            .expect("every item passes its checks");
        steps.push(("item", serde_json::json!({}), Planned::Board(step)));
    }
    assert_eq!(
        files_under(&w.project).len(),
        before.len() + 2,
        "checking the items copied both files in"
    );
    // A rival claims the second key after the checks and before the write.
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Card,
            key: "second".into(),
            author: Author::new("rival").expect("author"),
            body: "rival".into(),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("rival");

    let err = orch
        .run_planned(BOARD_BATCH, work, &mut plan, steps)
        .await
        .unwrap_err();
    let CardToolError::BatchIncomplete { ref items, .. } = err else {
        panic!("{err:?}");
    };
    let statuses: Vec<BatchItemStatus> = items.iter().map(|i| i.status).collect();
    assert_eq!(
        statuses,
        [
            BatchItemStatus::Landed,
            BatchItemStatus::Failed,
            BatchItemStatus::NotAttempted
        ]
    );
    assert_eq!(
        files_under(&w.project).len(),
        before.len() + 1,
        "only the landed item's copy is left"
    );
    let card = w.card(&orch).await;
    let [said] = card.comments.as_slice() else {
        panic!("only the first comment: {:?}", card.comments);
    };
    assert_eq!(said.attachments.len(), 1, "{:?}", said.attachments);
    assert!(card.attachments.is_empty(), "{:?}", card.attachments);
}

/// A batch whose audit row cannot be started, because the serve's run has ended, writes nothing
/// and leaves no copy any of its items' links made.
#[tokio::test]
async fn a_batch_whose_audit_cannot_start_leaves_no_copy() {
    let w = World::new().await;
    let audit = hylla_audit::AuditDb::open_in_memory()
        .await
        .expect("audit.db");
    let orch = w.orch().await.with_audit(audit.clone());
    audit
        .start_live_run(&hylla_audit::LiveRunStart {
            run_id: "ended".to_owned(),
            workflow_id: None,
            agent_id: "orchestrator".to_owned(),
            run_kind: "mcp-serve".to_owned(),
            step_key: None,
            harness: "test/0".to_owned(),
            model: String::new(),
            started_ms: 1,
        })
        .await
        .expect("a run");
    orch.live_run
        .set("ended".to_owned())
        .expect("the serve's run");
    crate::close_live_run(&audit, "ended", true)
        .await
        .expect("the run ends");
    let first = w.outside().await;
    let second = outside_too(&w);
    let before = files_under(&w.project);

    let err = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![batch_comment(first), batch_comment(second)],
        })
        .await
        .unwrap_err();
    let CardToolError::BatchIncomplete { ref items, .. } = err else {
        panic!("{err:?}");
    };
    assert_eq!(
        items[0].error.as_ref().expect("why").hylla_error,
        "audit-write-failed",
        "{err}"
    );
    assert_eq!(files_under(&w.project), before, "no copy is left");
    let card = w.card(&orch).await;
    assert!(card.comments.is_empty() && card.attachments.is_empty());
}

/// A serve whose audit has no live run refuses a batch before any item runs, so no item's
/// copy stays.
#[tokio::test]
async fn a_batch_with_no_live_audit_run_leaves_no_copy() {
    let w = World::new().await;
    let audit = hylla_audit::AuditDb::open_in_memory()
        .await
        .expect("audit.db");
    let orch = w.orch().await.with_audit(audit);
    let first = w.outside().await;
    let before = files_under(&w.project);
    let err = orch
        .run_board_batch(BoardBatchParams {
            author: "orchestrator".into(),
            items: vec![batch_comment(first)],
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "audit-write-failed", "{err:?}");
    assert_eq!(files_under(&w.project), before, "no copy is left");
}

/// A card links itself once it is made, as the tool text says; a card being made cannot, since
/// the key names no card yet, and nothing is written.
#[tokio::test]
async fn a_card_links_itself_only_once_it_is_made() {
    let w = World::new().await;
    let orch = w.orch().await;
    let itself = |card_id: &str| {
        vec![link(
            "me",
            LinkTargetWire::Card {
                card_id: card_id.into(),
            },
        )]
    };
    let refused = orch
        .run_card_create(CardCreateParams {
            card_id: Some("fresh".into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: "Fresh".into(),
            body: "[me](./ref/me)".into(),
            links: itself("fresh"),
            ..CardCreateParams::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "card-not-found", "{refused:?}");
    let agent = w.serve(Some(World::agent_pin())).await;
    agent
        .run_card_comment(CardCommentParams {
            body: "[this card](./ref/me)".into(),
            links: itself(CARD),
            ..CardCommentParams::default()
        })
        .await
        .expect("a pinned agent links its own card");
    let card = w.card(&orch).await;
    assert_eq!(card.comments[0].links.len(), 1);
}

/// A file git tracks is linked at the commit `HEAD` is at when the link is made, and every read
/// shows that commit: a second link after a new commit pins the new one, and the first keeps its own.
#[tokio::test]
async fn a_linked_tracked_file_reads_back_pinned_to_heads_commit_at_link_time() {
    let w = World::new().await;
    let repo = hylla_ingest::testing::git_repo::GitRepo::init(&w.project);
    let first: [(&str, &[u8]); 1] = [("notes.md", b"one\ntwo\nthree\n")];
    let at_first = repo.commit("main", None, &first);
    repo.checkout("main", &first);
    let orch = w.orch().await;
    let whole = || LinkTargetWire::File {
        path: w.notes(),
        lines: None,
        branch: None,
    };
    orch.run_card_comment(comment("[then](./ref/r1)", vec![link("r1", whole())]))
        .await
        .expect("the first link");
    let second: [(&str, &[u8]); 1] = [("notes.md", b"one\ntwo\nthree\nfour\n")];
    let at_second = repo.commit("main", None, &second);
    repo.checkout("main", &second);
    orch.run_card_comment(comment("[now](./ref/r1)", vec![link("r1", whole())]))
        .await
        .expect("the second link");
    assert_ne!(at_first, at_second, "precondition: two commits");

    let card = w.card(&orch).await;
    let pins: Vec<Option<AttachmentPinDto>> = card
        .comments
        .iter()
        .map(|c| {
            let [attached] = c.attachments.as_slice() else {
                panic!("one file on each comment: {:?}", c.attachments);
            };
            attached.pin.clone()
        })
        .collect();
    let at = |commit: &str| {
        Some(AttachmentPinDto::Commit {
            commit: commit.to_owned(),
            branch: "main".to_owned(),
        })
    };
    assert_eq!(pins, vec![at(&at_first), at(&at_second)]);
    let served = serde_json::to_value(&card.comments[0].attachments[0]).expect("JSON");
    assert_eq!(
        served["pin"],
        serde_json::json!({ "kind": "commit", "commit": at_first, "branch": "main" }),
        "the wire carries the pin: {served}"
    );
}

/// A file no commit holds is pinned by its bytes, and a read says so.
#[tokio::test]
async fn a_linked_untracked_file_reads_back_pinned_by_its_bytes() {
    let w = World::new().await;
    let orch = w.orch().await;
    orch.run_card_comment(comment(
        "[it](./ref/r1)",
        vec![link("r1", notes_lines(&w, 1, 2))],
    ))
    .await
    .expect("a link");
    let card = w.card(&orch).await;
    assert_eq!(
        card.comments[0].attachments[0].pin,
        Some(AttachmentPinDto::Content)
    );
}

/// A file inside a declared attachments folder, hidden or not, is a project file like any
/// other: an agent that names it by path links and attaches it.
#[tokio::test]
async fn an_agents_link_by_path_to_a_file_in_an_attachments_folder_attaches_it() {
    let w = World::new().await;
    let project = w.project.to_str().expect("utf8");
    w.settings
        .attachment_folder_default_set(&hylla_settings::AttachmentFolderDefault {
            in_repo: "shared".to_owned(),
        })
        .await
        .expect("a default folder that is not hidden");
    let own = w.project.join(".hylla/attachments");
    std::fs::create_dir_all(&own).expect("own folder");
    w.settings
        .attachment_folder_for_set(project, Some(own.to_str().expect("utf8")))
        .await
        .expect("the project's own folder");
    std::fs::create_dir_all(w.project.join("shared")).expect("shared");
    let saved = [w.project.join("shared/plan.md"), own.join("sketch.md")];
    for file in &saved {
        std::fs::write(file, b"saved for a card\n").expect("a saved file");
    }
    let orch = w.orch().await;
    for file in &saved {
        orch.run_card_comment(comment(
            "[it](./ref/r1)",
            vec![link(
                "r1",
                LinkTargetWire::File {
                    path: file.display().to_string(),
                    lines: None,
                    branch: None,
                },
            )],
        ))
        .await
        .unwrap_or_else(|e| panic!("{file:?} links: {e:?}"));
    }
    let card = w.card(&orch).await;
    let attached: Vec<Vec<String>> = card
        .comments
        .iter()
        .map(|c| c.attachments.iter().map(|a| a.path.clone()).collect())
        .collect();
    let want: Vec<Vec<String>> = saved
        .iter()
        .map(|f| vec![f.display().to_string()])
        .collect();
    assert_eq!(attached, want, "each comment holds the file it linked");
    let links: Vec<usize> = card.comments.iter().map(|c| c.links.len()).collect();
    assert_eq!(links, vec![1, 1], "each comment holds its link");
}

/// A file from outside is copied into the attachments folder; an agent that links that copy
/// again by its path gets the copy itself, and no second copy is made.
#[tokio::test]
async fn an_agents_link_to_a_copy_by_its_path_attaches_the_copy_itself() {
    let w = World::new().await;
    let orch = w.orch().await;
    let outside = w.outside().await;
    let own = w.project.join(".hylla").join("attachments");
    let file = |path: String| {
        link(
            "r1",
            LinkTargetWire::File {
                path,
                lines: None,
                branch: None,
            },
        )
    };
    orch.run_card_comment(comment("[outside](./ref/r1)", vec![file(outside)]))
        .await
        .expect("a file from outside is copied in");
    let copied = w
        .card(&orch)
        .await
        .comments
        .iter()
        .flat_map(|c| c.attachments.iter().map(|a| a.path.clone()))
        .find(|p| std::path::Path::new(p).starts_with(&own))
        .expect("the copy, in the attachments folder");
    let before = files_under(&w.project);
    orch.run_card_comment(comment("[again](./ref/r1)", vec![file(copied.clone())]))
        .await
        .expect("the copy links again by its path");
    assert_eq!(files_under(&w.project), before, "no second copy");
    let card = w.card(&orch).await;
    let path_of: std::collections::BTreeMap<String, String> = card
        .attachments
        .iter()
        .chain(card.comments.iter().flat_map(|c| c.attachments.iter()))
        .map(|a| (a.attachment_id.clone(), a.path.clone()))
        .collect();
    let linked: Vec<Vec<Option<String>>> = card
        .comments
        .iter()
        .map(|c| {
            c.links
                .iter()
                .map(|l| match &l.target {
                    LinkTargetDto::File { attachment_id, .. } => {
                        path_of.get(attachment_id).cloned()
                    }
                    _ => None,
                })
                .collect()
        })
        .collect();
    assert_eq!(
        linked,
        vec![vec![Some(copied.clone())], vec![Some(copied)]],
        "both links reach the one copy"
    );
}

/// Lines past the end of the file refuse the write whole: no comment, no file.
#[tokio::test]
async fn lines_past_the_file_write_nothing() {
    let w = World::new().await;
    let orch = w.orch().await;
    let refused = orch
        .run_card_comment(comment(
            "[too far](./ref/r1)",
            vec![link("r1", notes_lines(&w, 4, 9))],
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "link-invalid", "{refused:?}");
    let card = w.card(&orch).await;
    assert!(card.comments.is_empty() && card.attachments.is_empty());
}
