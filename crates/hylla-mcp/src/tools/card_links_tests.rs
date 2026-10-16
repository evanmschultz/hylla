//! Links an agent writes through the board tools: data beside the text, each resolved at write.
//! A file link attaches the file, pinned, and records no trust, so the person is asked before it
//! first opens; a person is linked by a name already on the card; a card or comment by its id.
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
