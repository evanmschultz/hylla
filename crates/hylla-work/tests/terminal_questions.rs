//! A question remembers the desktop terminal it was asked from, and the ones
//! that cover a terminal's wait can be found by its name. Real SQLite, through the
//! public surface only.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, DEVELOPER, DeclaredColumns, NewCard, NewQuestion, ReceiptStage, WorkError, WorkGraph,
    WorkLimits, WorkNode, WorkNodeKind,
};

const HERE: &str = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.7";
const THERE: &str = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.8";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade()).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "ask"]).expect("columns")
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: who("orchestrator"),
            title: format!("card {key}"),
            column: "todo".to_owned(),
            body: "body".to_owned(),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card")
}

fn question(key: &str, terminal: Option<&str>) -> NewQuestion {
    NewQuestion {
        key: key.to_owned(),
        author: who("orchestrator"),
        title: format!("question {key}"),
        body: "which?".to_owned(),
        refs: Vec::new(),
        to: Vec::new(),
        terminal: terminal.map(str::to_owned),
    }
}

/// A question asked from a terminal is found by that terminal's name until it
/// is answered; one from another terminal, or from none, never is.
#[tokio::test]
async fn an_open_question_is_found_by_the_terminal_it_was_asked_from_until_answered() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c").await;

    let here = work
        .ask(&on.id, question("q-here", Some(HERE)), &limits(), &[])
        .await
        .expect("ask here");
    assert_eq!(here.terminal.as_deref(), Some(HERE));
    assert_eq!(
        work.node(&here.id).await.expect("read").terminal.as_deref(),
        Some(HERE),
        "the stored row keeps the terminal"
    );
    pushed(&work, &here).await;
    let there = work
        .ask(&on.id, question("q-there", Some(THERE)), &limits(), &[])
        .await
        .expect("ask there");
    pushed(&work, &there).await;
    let none = work
        .ask(&on.id, question("q-none", None), &limits(), &[])
        .await
        .expect("ask from no terminal");
    pushed(&work, &none).await;

    assert_eq!(
        work.questions_covering(HERE).await.expect("read"),
        vec![here.id.clone()]
    );

    work.answer(&here, who("developer"), "this one")
        .await
        .expect("answer");
    assert!(
        work.questions_covering(HERE)
            .await
            .expect("read")
            .is_empty(),
        "an answered question still covers its terminal"
    );
    assert_eq!(
        work.questions_covering(THERE).await.expect("read").len(),
        1,
        "answering one terminal's question closed another's"
    );
}

/// A card moved into a column that needs the person asks about itself from the
/// mover's terminal, and a follow-up keeps the terminal its asker gave.
#[tokio::test]
async fn a_card_asking_about_itself_and_a_follow_up_keep_their_terminal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let made = card(&work, "c").await;
    let moved = work
        .move_card(&made, who("orchestrator"), "ask", &columns())
        .await
        .expect("move");
    let asked = work
        .ask_about_card(
            &moved,
            who("orchestrator"),
            &limits(),
            Some(HERE.to_owned()),
        )
        .await
        .expect("ask about card");
    assert_eq!(asked.terminal.as_deref(), Some(HERE));

    let follow = work
        .follow_up(&asked.id, question("q-follow", Some(THERE)), &limits(), &[])
        .await
        .expect("follow up");
    assert_eq!(follow.terminal.as_deref(), Some(THERE));
    pushed(&work, &asked).await;
    pushed(&work, &follow).await;
    assert_eq!(
        work.questions_covering(HERE).await.expect("read"),
        vec![asked.id.clone()]
    );
}

/// Records that `question`'s push reached the person's phone, as `hylla serve`
/// does once the sink accepts it.
async fn pushed(work: &WorkGraph, question: &WorkNode) {
    work.record_receipt(&question.id, &who(DEVELOPER), ReceiptStage::Pushed)
        .await
        .expect("record the push");
}

/// A question covers its terminal's wait only while it is unanswered, its push
/// went out, and its card is on the board: an archived card is out of sight,
/// and a question nobody was told about told nobody.
#[tokio::test]
async fn a_question_covers_its_terminal_only_while_pushed_unanswered_and_on_the_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c").await;
    let silent = work
        .ask(&on.id, question("q-silent", Some(HERE)), &limits(), &[])
        .await
        .expect("ask, push not sent");
    assert!(
        work.questions_covering(HERE)
            .await
            .expect("read")
            .is_empty(),
        "a question whose push never went out covers its terminal"
    );

    pushed(&work, &silent).await;
    assert_eq!(
        work.questions_covering(HERE).await.expect("read"),
        vec![silent.id.clone()]
    );
    let delivered = work
        .ask(&on.id, question("q-delivered", Some(HERE)), &limits(), &[])
        .await
        .expect("ask");
    work.record_receipt(&delivered.id, &who("orchestrator"), ReceiptStage::Delivered)
        .await
        .expect("a session receipt");
    assert_eq!(
        work.questions_covering(HERE).await.expect("read"),
        vec![silent.id.clone()],
        "a receipt that is not the phone push covers the terminal"
    );

    let archived = work
        .archive_card(&work.node(&on.id).await.expect("card"), who(DEVELOPER))
        .await
        .expect("archive");
    assert!(
        work.questions_covering(HERE)
            .await
            .expect("read")
            .is_empty(),
        "a question on an archived card covers its terminal"
    );
    work.unarchive_card(&archived, who(DEVELOPER))
        .await
        .expect("unarchive");
    assert_eq!(
        work.questions_covering(HERE).await.expect("read"),
        vec![silent.id.clone()]
    );
}

/// A terminal name the app never writes is refused before anything lands.
#[tokio::test]
async fn a_bad_terminal_name_is_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c").await;
    for (i, bad) in ["", "a b", "x\ny"].into_iter().enumerate() {
        let key = format!("q-bad-{i}");
        let refused = work
            .ask(&on.id, question(&key, Some(bad)), &limits(), &[])
            .await;
        assert!(
            matches!(refused, Err(WorkError::BadTerminal { .. })),
            "{bad:?}: {refused:?}"
        );
    }
    assert!(
        work.nodes_of(WorkNodeKind::Question)
            .await
            .expect("read")
            .is_empty(),
        "a refused question was written"
    );
}
