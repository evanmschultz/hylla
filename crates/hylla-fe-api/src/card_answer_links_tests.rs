//! The person's answer carrying links, through the answer runner every host
//! answers through: the real runner over a real data root, real files and a
//! real git repository.

use std::path::{Path, PathBuf};

use hylla_audit::AuditDb;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};

use super::*;
use crate::dto::{
    CardAnswerRequest, CardCreateRequest, CardDecision, LinkLines, LinkRequest, LinkRequestTarget,
};

const FILE: &str = "src/attachment.rs";

fn numbered(n: usize) -> Vec<u8> {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<String>()
        .into_bytes()
}

struct Scene {
    _dir: tempfile::TempDir,
    repo: GitRepo,
    outside: PathBuf,
    runner: CardAnswerRunner,
    work: WorkGraph,
    settings: SettingsDb,
    /// The folder where each live session holds its board name, as the
    /// runner reads it; nothing makes it until a test does. Only macOS
    /// reads a lock.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    sessions: PathBuf,
}

/// The runner as a host opens it, over a fresh data root, beside a project
/// repository and a folder outside it.
async fn scene() -> Scene {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let root = base.join("project");
    std::fs::create_dir(&root).expect("project");
    let repo = GitRepo::init(&root);
    let files: [(&str, &[u8]); 1] = [(FILE, &numbered(600))];
    repo.commit("main", None, &files);
    repo.checkout("main", &files);
    let outside = base.join("elsewhere");
    std::fs::create_dir(&outside).expect("outside");

    let data = base.join("data");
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
        .open_project_set(Some(root.to_str().expect("utf8")))
        .await
        .expect("open project");

    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
    cascade.push(settings.declared_layer().await.expect("declared rows"));
    cascade.push(data_layer());
    let audit = AuditDb::open(
        &dirs.audit_db().path,
        hylla_settings::declared_lock_policy(&bootstrap).expect("lock policy"),
    )
    .await
    .expect("audit.db");
    let work = WorkGraph::open(&dirs, &cascade).await.expect("work.db");
    let sessions = dirs.board_sessions().path.into_std_path_buf();
    let runner = CardAnswerRunner::open(
        settings.clone(),
        audit,
        dirs,
        cascade,
        Author::new("developer").expect("author"),
        GateProgram::new("/nonexistent/hylla").expect("absolute"),
    )
    .await
    .expect("runner");
    Scene {
        _dir: dir,
        repo,
        outside,
        runner,
        work,
        settings,
        sessions,
    }
}

impl Scene {
    /// A board card with one question from planner on it: the card's id and
    /// the question's.
    async fn board_question(&self, key: &str) -> (String, String) {
        let card = crate::card_write::card_create(
            &self.work,
            &self.settings,
            &Author::new("developer").expect("author"),
            CardCreateRequest {
                key: key.to_owned(),
                title: "Links".to_owned(),
                body: String::new(),
                column: "todo".to_owned(),
                to: Some(vec!["planner".to_owned()]),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("card");
        let card_id = crate::parse_node_id(&card.card_id).expect("card id");
        let question = self.question_on(&card_id, key).await;
        (card.card_id, question)
    }

    /// A board card with one settings request on it, asking a setting of its
    /// own: the card's id and the question's.
    async fn settings_question(&self, key: &str) -> (String, String) {
        let card = crate::card_write::card_create(
            &self.work,
            &self.settings,
            &Author::new("developer").expect("author"),
            CardCreateRequest {
                key: key.to_owned(),
                title: "Settings".to_owned(),
                body: String::new(),
                column: "todo".to_owned(),
                to: Some(vec!["planner".to_owned()]),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("card");
        let card_id = crate::parse_node_id(&card.card_id).expect("card id");
        let copy = self.settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set(&format!("probe.{key}"), &serde_json::json!(true))
            .await
            .expect("write the copy");
        let mut cascade = Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
        let question = self
            .work
            .ask_settings(
                &card_id,
                hylla_work::NewQuestion {
                    key: format!("ask-{key}"),
                    author: Author::new("planner").expect("author"),
                    title: "Approve changing a probe?".to_owned(),
                    body: "One setting.".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                hylla_work::AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes: copy.changes().await.expect("compare"),
                },
                &hylla_work::WorkLimits::resolve(&cascade).expect("limits"),
            )
            .await
            .expect("ask");
        (card.card_id, question.id.as_str().to_owned())
    }

    async fn question_on(&self, card: &hylla_model::NodeId, key: &str) -> String {
        self.work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: format!("q-{key}"),
                    author: Author::new("planner").expect("author"),
                    body: "which lines?".to_owned(),
                    to: vec!["developer".to_owned()],
                },
                &[(WorkEdgeKind::On, card.clone())],
            )
            .await
            .expect("question")
            .id
            .as_str()
            .to_owned()
    }

    fn file_link(key: &str, path: &Path, lines: (u32, u32)) -> LinkRequest {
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

    fn answer(card: &str, question: &str, links: Vec<LinkRequest>) -> CardAnswerRequest {
        CardAnswerRequest {
            card_id: card.to_owned(),
            question_id: question.to_owned(),
            text: if links.is_empty() {
                "plain answer".into()
            } else {
                links
                    .iter()
                    .map(|l| format!("[lines](./ref/{}) ", l.key))
                    .collect()
            },
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            decision: None,
            links,
        }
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

    async fn answers(&self, card: &str) -> Vec<crate::dto::KanbanEntry> {
        crate::work_board::kanban_card(&self.work, card)
            .await
            .expect("read")
            .free_card
            .expect("card")
            .questions
            .into_iter()
            .flat_map(|q| q.answers)
            .collect()
    }
}

/// A reply that names no one goes to whoever asked and the defaults, less a
/// default taken off its card, as the composer starts.
#[tokio::test]
async fn an_unpicked_reply_leaves_out_a_default_taken_off_its_card() {
    let s = scene().await;
    s.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned(), "builder".to_owned()],
        })
        .await
        .expect("recipients");
    let (card, question) = s.board_question("off").await;
    let node = s
        .work
        .node(&crate::parse_node_id(&card).expect("id"))
        .await
        .expect("the card");
    let board = hylla_work::Board::new(&s.work, &s.settings);
    let node = board
        .set_recipients(
            &node,
            s.runner.developer(),
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("builder added");
    board
        .set_recipients(&node, s.runner.developer(), vec!["planner".to_owned()])
        .await
        .expect("builder taken off");
    let answered = s
        .runner
        .answer(&card, &question, "Yes.")
        .await
        .expect("an unpicked reply");
    let answers = s.answers(&card).await;
    let mine = answers
        .iter()
        .find(|a| a.id == answered.answer_id)
        .expect("the answer");
    assert_eq!(
        mine.to,
        vec!["planner".to_owned()],
        "builder hears nothing more here"
    );
    s.runner.caught_up().await;
}

impl Scene {
    /// For each of `keys`, two cards drafted in a column that is the person's
    /// alone: `<key>-off` with builder unticked, and `<key>-control`, which
    /// never held builder. With `sent` each leaves by a move; without it the
    /// column turns public and no card moves, so no sending line exists to read
    /// a removal from. Returns each `(off, control)` card id.
    async fn drafted_with_builder_unticked(
        &self,
        keys: &[&str],
        sent: bool,
    ) -> Vec<(String, String)> {
        let developer = self.runner.developer();
        self.settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["planner".to_owned(), "builder".to_owned()],
            })
            .await
            .expect("recipients");
        self.settings
            .board_column_add("ideas", Some("Ideas"))
            .await
            .expect("add");
        self.settings
            .board_column_set_private("ideas", true)
            .await
            .expect("private");
        let board = hylla_work::Board::new(&self.work, &self.settings);
        let mut pairs = Vec::new();
        for key in keys {
            let mut cards = Vec::new();
            for (suffix, first_to, untick) in [
                (
                    "off",
                    vec!["planner".to_owned(), "builder".to_owned()],
                    true,
                ),
                ("control", vec!["planner".to_owned()], false),
            ] {
                let card = crate::card_write::card_create(
                    &self.work,
                    &self.settings,
                    developer,
                    CardCreateRequest {
                        key: format!("{key}-{suffix}"),
                        title: "Drafted".to_owned(),
                        body: String::new(),
                        column: "ideas".to_owned(),
                        to: Some(first_to),
                        attachments: Vec::new(),
                        links: Vec::new(),
                    },
                )
                .await
                .expect("a private card");
                let card_id = crate::parse_node_id(&card.card_id).expect("card id");
                let mut node = self.work.node(&card_id).await.expect("the card");
                if untick {
                    node = board
                        .set_recipients(&node, developer, vec!["planner".to_owned()])
                        .await
                        .expect("builder unticked");
                }
                if sent {
                    board
                        .place(&node, developer, "todo", None)
                        .await
                        .expect("sent");
                }
                cards.push(card.card_id);
            }
            let control = cards.pop().expect("the control");
            let off = cards.pop().expect("the card that took builder off");
            pairs.push((off, control));
        }
        if !sent {
            self.settings
                .board_column_set_private("ideas", false)
                .await
                .expect("public");
        }
        pairs
    }

    /// Whom a reply naming no one to a question on `card` goes to.
    async fn unpicked_reply(&self, card: &str, key: &str) -> Vec<String> {
        let card_id = crate::parse_node_id(card).expect("card id");
        let question = self.question_on(&card_id, key).await;
        let answered = self
            .runner
            .answer(card, &question, "Yes.")
            .await
            .expect("an unpicked reply");
        let answers = self.answers(card).await;
        answers
            .iter()
            .find(|a| a.id == answered.answer_id)
            .expect("the answer")
            .to
            .clone()
    }

    /// A settings request from orch on `card`, by a question key of its own.
    async fn settings_request_on(&self, card: &str, key: &str) -> hylla_model::NodeId {
        let copy = self.settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set(&format!("probe.{key}"), &serde_json::json!(true))
            .await
            .expect("write the copy");
        let changes = copy.changes().await.expect("compare");
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut cascade = Cascade::new();
            cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
            cascade
        })
        .expect("limits");
        self.work
            .ask_settings(
                &crate::parse_node_id(card).expect("card id"),
                hylla_work::NewQuestion {
                    key: key.to_owned(),
                    author: Author::new("orch").expect("author"),
                    title: "Approve changing Probe?".to_owned(),
                    body: "One setting.".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                hylla_work::AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes,
                },
                &limits,
            )
            .await
            .expect("asked")
            .id
    }
}

/// Each reply on a card that took builder off leaves builder out, and only
/// there.
async fn assert_unpicked_replies_leave_builder_out(sent: bool) {
    let s = scene().await;
    let pairs = s.drafted_with_builder_unticked(&["reply"], sent).await;
    let (off, control) = &pairs[0];
    assert_eq!(
        s.unpicked_reply(off, "off").await,
        vec!["planner".to_owned()],
        "builder hears nothing more here"
    );
    assert_eq!(
        s.unpicked_reply(control, "control").await,
        vec!["planner".to_owned(), "builder".to_owned()],
        "no default was taken off this card"
    );
    s.runner.caught_up().await;
}

/// A default unticked in a column that is the person's alone stays off a reply
/// that names no one once the card is sent, though the line's words name no
/// one. The control sends the same way with no default taken off.
#[tokio::test]
async fn an_unpicked_reply_leaves_out_a_default_unticked_in_a_private_column() {
    assert_unpicked_replies_leave_builder_out(true).await;
}

/// The same when the column turns public and the card never moves: the line is
/// all that records the removal, and its words do not.
#[tokio::test]
async fn an_unpicked_reply_leaves_out_a_default_unticked_in_a_column_turned_public() {
    assert_unpicked_replies_leave_builder_out(false).await;
}

/// A decision naming no one on a card whose column turned public, with no move.
/// It reads the removal two ways, and a fix to one alone fails here: the person's
/// route fills in whom it goes to as it records; a row recorded with no pick is
/// read by the decision laid ahead of the board and by the answer the catch-up
/// writes from it.
#[tokio::test]
async fn an_unpicked_settings_decision_leaves_out_a_default_unticked_in_a_column_turned_public() {
    let s = scene().await;
    let pairs = s
        .drafted_with_builder_unticked(&["route", "row"], false)
        .await;
    let (left_out, kept) = (
        vec!["orch".to_owned(), "planner".to_owned()],
        vec![
            "orch".to_owned(),
            "planner".to_owned(),
            "builder".to_owned(),
        ],
    );

    let mut recorded = Vec::new();
    let row = &pairs[1];
    for (card, key, wanted) in [
        (&row.0, "q-row-off", &left_out),
        (&row.1, "q-row-control", &kept),
    ] {
        let question = s.settings_request_on(card, key).await;
        let decided = hylla_work::settings_request::record(
            &s.work,
            &s.settings,
            &question,
            s.runner.developer(),
            hylla_settings::SettingsDecision::Deny { comment: None },
            None,
        )
        .await
        .expect("recorded with no pick");
        let head = s.work.head().await.expect("head");
        let ahead = hylla_work::settings_request::DecisionsAhead::read(&s.work, &head, &s.settings)
            .await
            .expect("ahead");
        assert_eq!(
            &ahead.on_question(&question).expect("decided").to,
            wanted,
            "{key}: the decision ahead"
        );
        recorded.push((decided.answer_id, wanted));
    }

    let route = &pairs[0];
    for (card, key, wanted) in [
        (&route.0, "q-route-off", &left_out),
        (&route.1, "q-route-control", &kept),
    ] {
        let question = s.settings_request_on(card, key).await;
        let outcome = s
            .runner
            .decide(card, question.as_str(), CardDecision::Deny, "", None)
            .await
            .expect("the person's route, naming no one");
        recorded.push((
            crate::parse_node_id(&outcome.answer_id).expect("answer id"),
            wanted,
        ));
    }

    s.runner.caught_up().await;
    for (answer, wanted) in recorded {
        assert_eq!(
            &s.work.node(&answer).await.expect("the answer").to,
            wanted,
            "{answer}: the answer as written"
        );
    }
}

/// An answer's file link attaches the file to the answer, pinned, and
/// records it trusted: the person picked it. The board shows
/// the answer's link.
#[tokio::test]
async fn an_answers_linked_file_is_attached_and_trusted() {
    let s = scene().await;
    let (card, question) = s.board_question("a1").await;
    let path = s.repo.root().join(FILE);
    let answered = s
        .runner
        .answer_request(Scene::answer(
            &card,
            &question,
            vec![Scene::file_link("r1", &path, (540, 585))],
        ))
        .await
        .expect("an answer with a link");
    let answers = s.answers(&card).await;
    let mine = answers
        .iter()
        .find(|a| a.id == answered.answer_id)
        .expect("the answer");
    assert_eq!(mine.attachments.len(), 1, "the file is on the answer");
    let id = mine.attachments[0].attachment_id.clone();
    assert_eq!(
        mine.links,
        vec![crate::dto::KanbanLink {
            key: "r1".to_owned(),
            target: crate::dto::KanbanLinkTarget::File {
                attachment_id: id.clone(),
                lines: Some(LinkLines {
                    start: 540,
                    end: 585
                }),
            },
        }]
    );
    let trust = crate::work_board::attachment_trust(&s.work, &s.settings, &id)
        .await
        .expect("facts");
    assert_eq!(trust.state, "trusted", "the person picked it");
    assert!(matches!(
        crate::work_board::link_read(&s.work, &s.settings, &id)
            .await
            .expect("read"),
        crate::work_board::LinkRead::Pinned { .. }
    ));
    s.runner.caught_up().await;
}

/// A refused answer removes every copy it made for its links: one refused
/// by a later link, and one whose write is refused because the question
/// was already answered. Nothing is written either time.
#[tokio::test]
async fn a_refused_answer_leaves_no_copy() {
    let s = scene().await;
    let (card, question) = s.board_question("a2").await;
    let notes = s.outside.join("notes.md");
    std::fs::write(&notes, numbered(18)).expect("notes");
    let path = s.repo.root().join(FILE);

    let past = s
        .runner
        .answer_request(Scene::answer(
            &card,
            &question,
            vec![
                Scene::file_link("r1", &notes, (3, 18)),
                Scene::file_link("r2", &path, (9000, 9000)),
            ],
        ))
        .await
        .expect_err("lines past the end");
    assert!(matches!(past, CardAnswerError::Link(_)), "{past:?}");
    assert_eq!(s.copies(), Vec::<String>::new());
    assert!(s.answers(&card).await.is_empty(), "no answer was written");

    s.runner
        .answer_request(Scene::answer(&card, &question, Vec::new()))
        .await
        .expect("a plain answer");
    let again = s
        .runner
        .answer_request(Scene::answer(
            &card,
            &question,
            vec![Scene::file_link("r1", &notes, (3, 18))],
        ))
        .await
        .expect_err("already answered");
    assert!(
        matches!(again, CardAnswerError::AlreadyAnswered { .. }),
        "{again:?}"
    );
    assert_eq!(s.copies(), Vec::<String>::new(), "the copy goes with it");
    s.runner.caught_up().await;
}

/// A run reads its answer's text alone, so an answer on a run's card that
/// carries links is refused before anything is copied or written.
#[tokio::test]
async fn an_answer_on_a_runs_card_carries_no_links() {
    let s = scene().await;
    let orch = || Author::new("orch").expect("author");
    let run = s
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "r-run".into(),
                author: orch(),
                body: "wf".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let card = s
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "r-run:step%3A0".into(),
                author: orch(),
                body: "step".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("run card");
    let question = s.question_on(&card.id, "run").await;
    let notes = s.outside.join("notes.md");
    std::fs::write(&notes, numbered(18)).expect("notes");
    let refused = s
        .runner
        .answer_request(Scene::answer(
            card.id.as_str(),
            &question,
            vec![Scene::file_link("r1", &notes, (3, 18))],
        ))
        .await
        .expect_err("links on a run's card");
    assert!(
        matches!(refused, CardAnswerError::LinksOnRunCard),
        "{refused:?}"
    );
    assert_eq!(s.copies(), Vec::<String>::new(), "nothing was copied");
    s.runner.caught_up().await;
}

/// Approve or Deny carries no links, refused before anything is read.
#[tokio::test]
async fn a_decision_carries_no_links() {
    let s = scene().await;
    let (card, question) = s.board_question("a3").await;
    let mut request = Scene::answer(
        &card,
        &question,
        vec![Scene::file_link("r1", &s.repo.root().join(FILE), (1, 2))],
    );
    request.decision = Some(CardDecision::Approve);
    let refused = s
        .runner
        .answer_request(request)
        .await
        .expect_err("a decision with links");
    assert!(
        matches!(refused, CardAnswerError::DecisionWithLinks),
        "{refused:?}"
    );
    s.runner.caught_up().await;
}

impl Scene {
    /// One agent's work on a new card in `column`, waiting on `blocker`.
    async fn work_on(
        &self,
        key: &str,
        column: &str,
        agent: &str,
        blocker: Option<&hylla_model::NodeId>,
    ) -> hylla_work::Assignment {
        let developer = Author::new("developer").expect("author");
        let declared = hylla_work::board_columns(&self.settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let on = self
            .work
            .create_card(
                hylla_work::NewCard {
                    key: key.to_owned(),
                    author: developer.clone(),
                    title: key.to_owned(),
                    column: column.to_owned(),
                    body: "work".to_owned(),
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("card");
        let queue = self
            .settings
            .board_queue()
            .await
            .expect("read")
            .expect("declared");
        let names = self.settings.board_names().await.expect("names");
        let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
        let columns = hylla_work::board_columns(&self.settings)
            .await
            .expect("columns");
        let settled = hylla_work::board_settled(&self.settings)
            .await
            .expect("settled");
        let mut cascade = Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
        let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
        self.work
            .assignment_set(
                hylla_work::AssignmentSet {
                    card: on.id,
                    duty: None,
                    owner: Some("planner".to_owned()),
                    assignee: Some(agent.to_owned()),
                    rank: Some(1),
                    state: "queued".to_owned(),
                    blocked_by: blocker.into_iter().cloned().collect(),
                    scope: "the scope".to_owned(),
                    author: developer,
                },
                None,
                hylla_work::QueueRules {
                    queue: &queue,
                    sight: &sight,
                    names: &names,
                    columns: &columns,
                    settled: &settled,
                },
                &[agent.to_owned()],
                &limits,
            )
            .await
            .expect("assigned")
    }

    async fn offered(&self, row: &hylla_work::Assignment) -> bool {
        self.work
            .assignment(&row.record.card, None)
            .await
            .expect("read")
            .expect("there")
            .record
            .offer
            .is_some()
    }

    /// `card` moved to `column` on the person's route.
    async fn moved(&self, card: &str, column: &str) -> crate::dto::CardMoveOutcome {
        let node = self
            .work
            .node(&crate::parse_node_id(card).expect("id"))
            .await
            .expect("the card");
        crate::work_board::kanban_card_move(
            &self.work,
            &self.settings,
            card,
            &node.uuid.to_string(),
            column,
            None,
            Author::new("developer").expect("author"),
        )
        .await
        .expect("moved")
    }
}

/// The person's answer and the person's move reach the agents they held, through
/// the routes every host uses.
#[tokio::test]
async fn the_persons_answer_and_move_push_what_they_released() {
    let s = scene().await;
    s.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let (card, question) = s.board_question("gate").await;
    let question_id = crate::parse_node_id(&question).expect("id");
    let on_question = s
        .work_on("on-question", "ready", "b-one", Some(&question_id))
        .await;
    assert!(!s.offered(&on_question).await, "control: held");
    let answered = s
        .runner
        .answer(&card, &question, "Yes.")
        .await
        .expect("answered");
    assert_eq!(answered.queue_push_failed, None);
    assert!(s.offered(&on_question).await, "the answer pushed it");

    let gate = crate::parse_node_id(&card).expect("id");
    let on_card = s.work_on("on-card", "ready", "b-two", Some(&gate)).await;
    assert!(!s.offered(&on_card).await, "control: held");
    let moved = s.moved(&card, "done").await;
    assert!(moved.changed);
    assert_eq!(moved.card.queue_push_failed, None);
    assert!(s.offered(&on_card).await, "the move pushed it");
    s.runner.caught_up().await;
}

/// A push that fails on the person's route leaves the write standing and says so
/// in what the host gets back.
#[tokio::test]
async fn a_failed_push_on_the_persons_route_says_so() {
    let s = scene().await;
    let (card, question) = s.board_question("gate").await;
    s.settings
        .setting_set("board.queue", &serde_json::json!({"states": "not a list"}))
        .await
        .expect("write the row");
    let answered = s
        .runner
        .answer(&card, &question, "Yes.")
        .await
        .expect("the answer stands");
    assert!(answered.queue_push_failed.is_some(), "{answered:?}");
    let moved = s.moved(&card, "done").await;
    assert!(moved.changed, "the move stands");
    assert!(moved.card.queue_push_failed.is_some(), "{moved:?}");
    s.runner.caught_up().await;
}

/// The person's move says what the queue left undone beside it: a card it freed stays,
/// since the queue's declared column takes no card.
/// Red: in `kanban_card_move`, set `queue_warning: None`.
#[tokio::test]
async fn the_persons_move_says_what_the_queue_left_undone() {
    let s = scene().await;
    let mut queue = hylla_settings::shipped_board_queue().expect("the seed");
    queue.eligible_columns.push("nowhere".to_owned());
    queue.moves_into = Some("nowhere".to_owned());
    s.settings
        .setting_set(
            "board.queue",
            &serde_json::to_value(&queue).expect("the queue"),
        )
        .await
        .expect("write the row");
    let gate = s
        .work_on("gate", "backlog", "b-one", None)
        .await
        .record
        .card;
    s.work_on("waits", "ready", "b-two", Some(&gate)).await;

    let moved = s.moved(gate.as_str(), "done").await;
    assert!(moved.changed, "the move stands");
    let warned = moved.queue_warning.clone().expect("a warning");
    assert!(warned.contains("moves_into"), "{warned}");
    let text = serde_json::to_string(&moved).expect("json");
    assert!(text.contains("\"queue_warning\""), "{text}");
}

/// A settings decision is pushed by the catch-up after its reply has gone, so a
/// failed push is not lost: the next decision's reply carries it, once, as an
/// earlier decision's.
#[tokio::test]
async fn a_failed_push_of_a_decision_reaches_the_next_decisions_reply() {
    let s = scene().await;
    s.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let shipped = s
        .settings
        .board_queue()
        .await
        .expect("read")
        .expect("declared");
    let mut asked = Vec::new();
    for key in ["first", "second", "third"] {
        asked.push(s.settings_question(key).await);
    }
    let deny = async |(card, question): &(String, String)| {
        let mut request = Scene::answer(card, question, Vec::new());
        request.decision = Some(CardDecision::Deny);
        s.runner.answer_request(request).await.expect("decided")
    };

    s.settings
        .setting_set("board.queue", &serde_json::json!({"states": "not a list"}))
        .await
        .expect("write the row");
    let first = deny(&asked[0]).await;
    assert_eq!(first.queue_push_failed, None, "not pushed yet");
    s.runner.caught_up().await;

    s.settings
        .setting_set(
            "board.queue",
            &serde_json::to_value(&shipped).expect("json"),
        )
        .await
        .expect("restore the row");
    let second = deny(&asked[1]).await;
    let said = second.queue_push_failed.expect("the first decision's");
    assert!(
        said.starts_with("an earlier decision's push failed"),
        "{said}"
    );
    s.runner.caught_up().await;

    let third = deny(&asked[2]).await;
    assert_eq!(third.queue_push_failed, None, "said once");
    s.runner.caught_up().await;
}

/// The person's delete ends the duties on the card, keeps each in the queue's
/// finished state, and names them.
#[tokio::test]
async fn the_persons_delete_ends_the_duties_on_its_card_and_names_them() {
    let s = scene().await;
    s.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let row = s.work_on("doomed", "backlog", "b-one", None).await;
    let card = s.work.node(&row.record.card).await.expect("the card");
    let outcome = crate::work_board::kanban_card_delete_settled(
        &s.work,
        &s.settings,
        card.id.as_str(),
        &card.uuid.to_string(),
        &[],
    )
    .await
    .expect("deleted");
    assert_eq!(outcome.queue_push_failed, None);
    assert_eq!(outcome.duties_ended, [row.id.to_string()]);
    assert!(outcome.assignments_left.is_empty(), "{outcome:?}");
    let kept = s
        .work
        .assignment(&row.record.card, row.record.duty.as_deref())
        .await
        .expect("read")
        .expect("kept");
    let queue = s
        .settings
        .board_queue()
        .await
        .expect("read")
        .expect("declared");
    assert_eq!(
        queue.state(&kept.record.state).map(|state| state.means),
        Some(hylla_settings::QueueStateMeans::Finished),
        "{kept:?}"
    );
    s.runner.caught_up().await;
}

/// The person's archive and restore tell the queue what they stopped and freed:
/// the offer is spent by the archive, so the restore tells the agent again.
#[tokio::test]
async fn the_persons_archive_and_restore_reach_the_queue() {
    let s = scene().await;
    s.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let row = s.work_on("parked", "ready", "b-one", None).await;
    assert!(s.offered(&row).await, "control: told");
    let card = row.record.card.to_string();
    let archive = async |archived: bool| {
        let node = s.work.node(&row.record.card).await.expect("the card");
        crate::work_board::kanban_card_archive(
            &s.work,
            &s.settings,
            &card,
            &node.uuid.to_string(),
            archived,
            Author::new("developer").expect("author"),
        )
        .await
        .expect("the write stands")
    };
    let stopped = archive(true).await;
    assert_eq!(stopped.queue_push_failed, None);
    assert!(!s.offered(&row).await, "the archive spent it");
    let freed = archive(false).await;
    assert_eq!(freed.queue_push_failed, None);
    assert!(s.offered(&row).await, "the restore told it again");
    s.runner.caught_up().await;
}

/// The person's delete spends the offer on work waiting on the card, so a later
/// write freeing that work tells its agent; a queue it cannot settle is said, with
/// the delete standing.
#[tokio::test]
async fn the_persons_delete_reaches_the_queue_and_says_when_it_could_not() {
    let s = scene().await;
    s.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let delete = async |id: &hylla_model::NodeId| {
        let node = s.work.node(id).await.expect("the card");
        crate::work_board::kanban_card_delete_settled(
            &s.work,
            &s.settings,
            node.id.as_str(),
            &node.uuid.to_string(),
            &[],
        )
        .await
        .expect("deleted")
    };
    let gate = s.work_on("gate", "done", "b-two", None).await.record.card;
    let waiting = s.work_on("waiting", "ready", "b-one", Some(&gate)).await;
    assert!(
        s.offered(&waiting).await,
        "control: its blocker is finished"
    );
    let outcome = delete(&gate).await;
    assert_eq!(outcome.queue_push_failed, None);
    assert!(!s.offered(&waiting).await, "the delete spent it");

    let doomed = s.work_on("doomed", "backlog", "b-three", None).await;
    s.settings
        .setting_set("board.queue", &serde_json::json!({"states": "not a list"}))
        .await
        .expect("write the row");
    let outcome = delete(&doomed.record.card).await;
    assert!(outcome.queue_push_failed.is_some(), "{outcome:?}");
    assert_eq!(
        outcome.assignments_left,
        [doomed.id.to_string()],
        "still open"
    );
    assert!(outcome.duties_ended.is_empty(), "{outcome:?}");
    s.runner.caught_up().await;
}

/// An answer and a decision left unpicked go to whoever asked and the running
/// defaults: an asker not running now is still sent the answer, which is
/// stored by name, and the sender is told. A picked name that is running adds
/// nothing to the answer; a picked name that is not, other than the asker,
/// refuses it. The lock read answers only on macOS.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn names_held_an_answer_names_an_asker_nobody_holds() {
    let s = scene().await;
    std::fs::create_dir_all(&s.sessions).expect("lock folder");
    std::fs::write(s.sessions.join("planner.lock"), b"").expect("a free lock");
    let builder = hylla_settings::claim_board_name(&s.sessions, "builder").expect("held");
    s.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned(), "builder".to_owned()],
        })
        .await
        .expect("recipients");
    let told = serde_json::json!({"names": ["planner"], "note": hylla_work::NOT_HELD_NOTE});

    let (card, question) = s.board_question("asked").await;
    let answered = s
        .runner
        .answer_with_files(&card, &question, "Yes.", Vec::new(), None)
        .await
        .expect("an unpicked answer");
    assert_eq!(
        serde_json::to_value(&answered).expect("json")["not_held"],
        told,
        "{answered:?}"
    );
    let answers = s.answers(&card).await;
    let stored = answers
        .iter()
        .find(|a| a.id == answered.answer_id)
        .expect("the answer");
    assert_eq!(
        stored.to,
        ["planner", "builder"],
        "stored by name as before"
    );

    let (settings_card, request) = s.settings_question("decide").await;
    let decided = s
        .runner
        .answer_request(CardAnswerRequest {
            card_id: settings_card,
            question_id: request,
            text: "No.".to_owned(),
            to: None,
            attachments: Vec::new(),
            decision: Some(CardDecision::Deny),
            links: Vec::new(),
        })
        .await
        .expect("an unpicked decision");
    assert_eq!(
        serde_json::to_value(&decided).expect("json")["not_held"],
        told,
        "{decided:?}"
    );

    let (card, question) = s.board_question("held").await;
    let held = s
        .runner
        .answer_request(CardAnswerRequest {
            card_id: card,
            question_id: question,
            text: "Yes.".to_owned(),
            to: Some(vec!["builder".to_owned()]),
            attachments: Vec::new(),
            decision: None,
            links: Vec::new(),
        })
        .await
        .expect("a picked answer");
    assert_eq!(held.not_held, None);
    assert!(
        serde_json::to_value(&held)
            .expect("json")
            .get("not_held")
            .is_none(),
        "{held:?}"
    );

    drop(builder);
    let (card, question) = s.board_question("gone").await;
    let refused = s
        .runner
        .answer_request(CardAnswerRequest {
            card_id: card,
            question_id: question,
            text: "Yes.".to_owned(),
            to: Some(vec!["planner".to_owned(), "builder".to_owned()]),
            attachments: Vec::new(),
            decision: None,
            links: Vec::new(),
        })
        .await
        .expect_err("builder is picked and not running");
    assert!(
        matches!(
            &refused,
            crate::card_answer::CardAnswerError::Recipients(
                crate::card_write::RecipientError::NotAlive { names }
            ) if *names == ["builder"]
        ),
        "the asker is not refused, the other name is: {refused:?}"
    );
    s.runner.caught_up().await;
}

#[tokio::test]
async fn a_denial_with_a_dangling_reference_leaves_the_decision_open() {
    let s = scene().await;
    let (card, question) = s.settings_question("denied").await;
    let mut request = Scene::answer(&card, &question, Vec::new());
    request.decision = Some(CardDecision::Deny);
    request.text = "[missing](./ref/no)".into();
    let err = s
        .runner
        .answer_request(request.clone())
        .await
        .expect_err("unmatched key");
    assert!(err.to_string().contains("Missing from links: no."), "{err}");
    request.text = "No".into();
    s.runner.answer_request(request).await.expect("still open");
    s.runner.caught_up().await;
}
