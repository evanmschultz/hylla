//! The person's own writes are never cut: a card, a comment, an answer and a
//! card edit far over the declared body limit land whole through the routes
//! every host writes through, over a real data root. The declared limit
//! governs what an agent writes, never what the person writes.

use hylla_audit::AuditDb;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkLimits, WorkNodeKind};

use super::*;
use crate::dto::{CardAnswerRequest, CardCommentRequest, CardCreateRequest, CardEditRequest};

/// Far over the shipped body limit, and near the longest comment the board
/// already holds.
const LONG: usize = 60_000;

struct Scene {
    _dir: tempfile::TempDir,
    runner: CardAnswerRunner,
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
}

/// The runner as a host opens it, over a fresh data root under the shipped
/// declarations.
async fn scene() -> Scene {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = std::fs::canonicalize(dir.path())
        .expect("canonical")
        .join("data");
    std::fs::create_dir(&data).expect("data root");
    let data_layer = || {
        Layer::defaults(&format!(
            "data_dir = {:?}\n",
            data.to_str().expect("utf8 data dir")
        ))
        .expect("data dir layer")
    };
    let mut bootstrap = Cascade::new();
    bootstrap.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    bootstrap.push(data_layer());
    let dirs = resolve_data_dirs(&bootstrap, None).expect("dirs");
    let declared = hylla_config::resolve_storage_write_contention(&bootstrap).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = SettingsDb::open_with_lock_budget(&dirs.settings_db.path, budget)
        .await
        .expect("settings.db");
    settings
        .seed_default_attachment_limits()
        .await
        .expect("attachment limits");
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

    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
    cascade.push(settings.declared_layer().await.expect("declared rows"));
    cascade.push(data_layer());
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    assert!(
        LONG > limits.body_max_chars(),
        "the test text must be over the shipped limit"
    );
    let audit = AuditDb::open(
        &dirs.audit_db().path,
        hylla_settings::declared_lock_policy(&bootstrap).expect("lock policy"),
    )
    .await
    .expect("audit.db");
    let work = WorkGraph::open(&dirs, &cascade).await.expect("work.db");
    let runner = CardAnswerRunner::open(
        settings.clone(),
        audit,
        dirs,
        cascade,
        person(),
        GateProgram::new("/nonexistent/hylla").expect("absolute"),
    )
    .await
    .expect("runner");
    Scene {
        _dir: dir,
        runner,
        work,
        settings,
        limits,
    }
}

fn person() -> Author {
    Author::new("developer").expect("author")
}

fn long_text(letter: char) -> String {
    std::iter::repeat_n(letter, LONG).collect()
}

impl Scene {
    async fn create(&self, key: &str, body: String) -> String {
        crate::card_write::card_create(
            &self.work,
            &self.settings,
            &person(),
            CardCreateRequest {
                key: key.to_owned(),
                title: "Long".to_owned(),
                body,
                column: "todo".to_owned(),
                to: Some(vec!["planner".to_owned()]),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("a long card from the person lands")
        .card_id
    }

    async fn card(&self, card_id: &str) -> crate::dto::KanbanFreeCard {
        crate::work_board::kanban_card(&self.work, card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
    }
}

/// A card, a comment and an answer the person writes, each far over the
/// declared body limit, land and read back whole.
#[tokio::test]
async fn the_persons_card_comment_and_answer_over_the_limit_land_whole() {
    let s = scene().await;
    let card_body = long_text('c');
    let card_id = s.create("long-card", card_body.clone()).await;
    assert_eq!(s.card(&card_id).await.body, card_body);

    let comment = long_text('m');
    crate::card_write::card_comment(
        &s.work,
        &s.settings,
        &person(),
        CardCommentRequest {
            card_id: card_id.clone(),
            key: "long-comment".to_owned(),
            text: comment.clone(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        },
    )
    .await
    .expect("a long comment from the person lands");

    let card_node = crate::parse_node_id(&card_id).expect("card id");
    let question = s
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-long".to_owned(),
                author: Author::new("planner").expect("author"),
                body: "say it all".to_owned(),
                to: vec!["developer".to_owned()],
            },
            &[(WorkEdgeKind::On, card_node)],
        )
        .await
        .expect("question")
        .id
        .as_str()
        .to_owned();
    let answer = long_text('a');
    s.runner
        .answer_request(CardAnswerRequest {
            card_id: card_id.clone(),
            question_id: question,
            text: answer.clone(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            decision: None,
            links: Vec::new(),
        })
        .await
        .expect("a long answer from the person lands");
    s.runner.caught_up().await;

    let read = s.card(&card_id).await;
    assert_eq!(read.comments.len(), 1, "one comment");
    assert_eq!(read.comments[0].body.chars().count(), LONG);
    assert_eq!(read.comments[0].body, comment);
    let answers: Vec<_> = read.questions.into_iter().flat_map(|q| q.answers).collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].body.chars().count(), LONG);
    assert_eq!(answers[0].body, answer);
}

/// The person's edit of their card's text far over the declared body limit
/// lands whole; the declared title limit still refuses a title over it.
#[tokio::test]
async fn the_persons_card_edit_over_the_body_limit_lands_and_the_title_limit_holds() {
    let s = scene().await;
    let card_id = s.create("edit-card", "short".to_owned()).await;
    let version = s.card(&card_id).await.version;
    let edit = |title: Option<String>, body: Option<String>, version: String| CardEditRequest {
        card_id: card_id.clone(),
        card_version: version,
        title,
        body,
        links: None,
        to: None,
        editors: None,
    };
    let body = long_text('e');
    crate::board_control::kanban_card_edit(
        &s.work,
        &s.settings,
        &s.limits,
        edit(None, Some(body.clone()), version),
        person(),
    )
    .await
    .expect("a long edit from the person lands");
    let read = s.card(&card_id).await;
    assert_eq!(read.body.chars().count(), LONG);
    assert_eq!(read.body, body);

    let title = "t".repeat(s.limits.title_max_chars() + 1);
    let refused = crate::board_control::kanban_card_edit(
        &s.work,
        &s.settings,
        &s.limits,
        edit(Some(title), None, read.version.clone()),
        person(),
    )
    .await
    .expect_err("a title over its limit is still refused");
    assert!(
        matches!(
            refused,
            crate::work_board::CardChangeError::Refused(hylla_work::WorkError::TooLong {
                field: "title",
                ..
            })
        ),
        "{refused:?}"
    );
    assert_eq!(s.card(&card_id).await.title, "Long", "nothing changed");
}
