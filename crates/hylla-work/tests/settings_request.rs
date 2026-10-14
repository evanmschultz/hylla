//! A settings change an agent asks for waits on the board for the person's
//! Approve or Deny, and only that applies it. Real SQLite for both files,
//! through the public surface only.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{
    DecidedRequest, SettingsChangeSet, SettingsDb, SettingsDecision, SettingsError, ShownChange,
};
use hylla_work::settings_request::{decide, decision_words};
use hylla_work::{
    AskedChange, Author, DeclaredColumns, NewCard, NewQuestion, SettingsApproval, SettingsCall,
    WorkError, WorkGraph, WorkLimits, WorkNode,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct World {
    _dir: tempfile::TempDir,
    work_db: std::path::PathBuf,
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
}

async fn world() -> World {
    world_under(&cascade()).await
}

/// A rival's write lock a board write waits out for about a fifth of a
/// second, then fails: the declared policy, made short so a test can outlast it.
fn short_wait() -> Cascade {
    let mut cascade = cascade();
    cascade.push(
        Layer::defaults(
            "[storage.write]\nbusy_timeout_ms = 100\nmax_attempts = 2\nbase_backoff_ms = 10\nmax_backoff_ms = 10\n",
        )
        .expect("short wait"),
    );
    cascade
}

async fn world_under(cascade: &Cascade) -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let work_db = dir.path().join("work.db");
    let path = Utf8PathBuf::from_path_buf(work_db.clone()).expect("utf8 path");
    let work = WorkGraph::open_at(&path, cascade)
        .await
        .expect("open work graph");
    let settings = SettingsDb::open(
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path"),
    )
    .await
    .expect("open settings");
    let limits = WorkLimits::resolve(cascade).expect("limits");
    World {
        _dir: dir,
        work_db,
        work,
        settings,
        limits,
    }
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

/// What an agent's write of `value` at `key` would change, made on a copy.
async fn asked_change(
    settings: &SettingsDb,
    key: &str,
    value: serde_json::Value,
) -> SettingsChangeSet {
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set(key, &value)
        .await
        .expect("write the copy");
    copy.changes().await.expect("compare")
}

async fn ask(w: &World, key: &str, changes: SettingsChangeSet) -> WorkNode {
    let card = w
        .work
        .create_card(
            NewCard {
                key: format!("card-{key}"),
                author: who("orchestrator"),
                title: "Settings change".to_owned(),
                column: "waiting".to_owned(),
                body: "asks".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["waiting"]).expect("columns"),
        )
        .await
        .expect("card");
    w.work
        .ask_settings(
            &card.id,
            NewQuestion {
                key: key.to_owned(),
                author: who("orchestrator"),
                title: "Approve a settings change?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: Some("  Turn the probe on for the review.  ".to_owned()),
                calls: vec![SettingsCall {
                    tool: "hylla_settings_probe_set".to_owned(),
                    arguments: serde_json::json!({"on": true}),
                }],
                changes,
            },
            &w.limits,
        )
        .await
        .expect("ask")
}

#[tokio::test]
async fn the_request_is_on_the_board_and_nothing_applies_until_approved() {
    let w = world().await;
    let changes = asked_change(&w.settings, "probe.on", serde_json::json!(true)).await;
    let question = ask(&w, "q1", changes).await;
    let read = w.work.node(&question.id).await.expect("read back");
    let Some(SettingsApproval::Request {
        reason,
        calls,
        shown,
        ..
    }) = read.settings_approval
    else {
        panic!("the question carries the request: {read:?}");
    };
    assert_eq!(reason.as_deref(), Some("Turn the probe on for the review."));
    assert_eq!(calls[0].tool, "hylla_settings_probe_set");
    assert_eq!(shown[0].setting, "settings · probe.on");
    assert_eq!(shown[0].to.as_deref(), Some("true"));
    assert!(
        w.settings.setting_get("probe.on").await.unwrap().is_none(),
        "nothing yet"
    );

    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orchestrator".to_owned()],
    )
    .await
    .expect("approve");
    assert_eq!(
        w.settings
            .setting_get("probe.on")
            .await
            .unwrap()
            .unwrap()
            .value,
        true
    );
    assert_eq!(decided.answer.body, "Approved. 1 change applied.");
    assert_eq!(decided.answer.to, vec!["orchestrator".to_owned()]);
    assert!(matches!(
        decided.answer.settings_approval,
        Some(SettingsApproval::Decision {
            approved: true,
            changed: 1,
            ..
        })
    ));
    let twice = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        Vec::new(),
    )
    .await;
    assert!(
        matches!(twice, Err(WorkError::AlreadyAnswered { .. })),
        "{twice:?}"
    );
}

#[tokio::test]
async fn a_denial_changes_nothing_and_sends_the_persons_words_back() {
    let w = world().await;
    let changes = asked_change(&w.settings, "probe.on", serde_json::json!(true)).await;
    let question = ask(&w, "q1", changes).await;
    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny {
            comment: Some("Leave it off until Friday.".to_owned()),
        },
        vec!["orchestrator".to_owned()],
    )
    .await
    .expect("deny");
    assert!(w.settings.setting_get("probe.on").await.unwrap().is_none());
    assert_eq!(
        decided.answer.body, "Denied. Nothing was changed: Probe on.\n\nLeave it off until Friday.",
        "the agent reads what was denied, then the person's words"
    );
}

/// A denial of many settings names the first few and counts the rest, so the
/// answer stays one short message.
#[test]
fn a_denial_of_many_settings_names_a_few_and_counts_the_rest() {
    let shown: Vec<ShownChange> = (0..8)
        .map(|i| ShownChange {
            setting: format!("agent routes · r{i}"),
            field: "argv".to_owned(),
            from: None,
            to: Some("x".to_owned()),
        })
        .collect();
    let denied = DecidedRequest {
        request: "q".to_owned(),
        approved: false,
        comment: None,
        changed: 0,
        decided_at: "2026-10-13T00:00:00Z".to_owned(),
    };
    assert_eq!(
        decision_words(&denied, &shown),
        "Denied. Nothing was changed: Agent routes: r0; Agent routes: r1; Agent routes: r2; Agent routes: r3; Agent routes: r4; and 3 more."
    );
}

/// A denial names each setting as the Settings window does, never by its
/// stored key, and a setting changed in several parts is named once.
#[test]
fn a_denial_names_settings_in_the_persons_words() {
    let line = |setting: &str, field: &str| ShownChange {
        setting: setting.to_owned(),
        field: field.to_owned(),
        from: None,
        to: Some("1".to_owned()),
    };
    let shown = vec![
        line("settings · board.attachment_limits", "value.max_bytes"),
        line("settings · board.search", "value.embeddings"),
        line("settings · board.search", "value.embedding_model"),
    ];
    let denied = DecidedRequest {
        request: "q".to_owned(),
        approved: false,
        comment: Some("Not now.".to_owned()),
        changed: 0,
        decided_at: "2026-10-13T00:00:00Z".to_owned(),
    };
    let words = decision_words(&denied, &shown);
    assert_eq!(
        words,
        "Denied. Nothing was changed: Largest attachment; Search by meaning.\n\nNot now."
    );
    assert!(
        !words.contains("board.") && !words.contains("value."),
        "{words}"
    );
}

#[tokio::test]
async fn a_written_answer_and_an_agent_cannot_settle_a_request() {
    let w = world().await;
    let changes = asked_change(&w.settings, "probe.on", serde_json::json!(true)).await;
    let question = ask(&w, "q1", changes).await;
    let written = w.work.answer(&question, who("developer"), "yes").await;
    assert!(
        matches!(written, Err(WorkError::DecisionOnly { .. })),
        "{written:?}"
    );
    let by_agent = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("orchestrator"),
        SettingsDecision::Approve,
        Vec::new(),
    )
    .await;
    assert!(
        matches!(by_agent, Err(WorkError::DecisionOnly { .. })),
        "{by_agent:?}"
    );
    assert!(w.settings.setting_get("probe.on").await.unwrap().is_none());
    assert!(
        w.settings
            .settings_request_decision(question.id.as_str())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_stale_request_applies_nothing_and_stays_open_for_a_denial() {
    let w = world().await;
    w.settings
        .setting_set("probe.on", &serde_json::json!(false))
        .await
        .unwrap();
    let changes = asked_change(&w.settings, "probe.on", serde_json::json!(true)).await;
    let question = ask(&w, "q1", changes).await;
    w.settings
        .setting_set("probe.on", &serde_json::json!("theirs"))
        .await
        .unwrap();
    let stale = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        Vec::new(),
    )
    .await;
    assert!(
        matches!(&stale, Err(WorkError::SettingsDecision(e)) if matches!(**e, SettingsError::ChangeStale { .. })),
        "{stale:?}"
    );
    assert_eq!(
        w.settings
            .setting_get("probe.on")
            .await
            .unwrap()
            .unwrap()
            .value,
        "theirs"
    );
    decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        Vec::new(),
    )
    .await
    .expect("still open, so it can be denied");
}

/// The process stopped after settings.db recorded the decision and before the
/// answer reached the board: deciding again writes the answer from the record
/// and applies nothing a second time, and that later call is told the
/// question was already answered, since an earlier decision stands.
#[tokio::test]
async fn a_decision_recorded_without_its_answer_is_finished_not_reapplied() {
    let w = world().await;
    let changes = asked_change(&w.settings, "probe.on", serde_json::json!(true)).await;
    let question = ask(&w, "q1", changes.clone()).await;
    let recorded = w
        .settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");
    // The person changes it again before the answer is finished.
    w.settings
        .setting_set("probe.on", &serde_json::json!(false))
        .await
        .unwrap();
    let later = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        Vec::new(),
    )
    .await;
    let Err(WorkError::AlreadyAnswered { answer, .. }) = later else {
        panic!("the earlier decision stands: {later:?}");
    };
    let answer = w
        .work
        .node(&answer)
        .await
        .expect("the answer is on the board");
    assert_eq!(answer.body, decision_words(&recorded, &shown_of(&question)));
    assert!(
        matches!(
            answer.settings_approval,
            Some(SettingsApproval::Decision { approved: true, .. })
        ),
        "the recorded decision stands: {answer:?}"
    );
    assert_eq!(
        w.settings
            .setting_get("probe.on")
            .await
            .unwrap()
            .unwrap()
            .value,
        false,
        "nothing applied a second time"
    );
}

/// What `question` showed the person.
fn shown_of(question: &WorkNode) -> Vec<ShownChange> {
    match &question.settings_approval {
        Some(SettingsApproval::Request { shown, .. }) => shown.clone(),
        other => panic!("not a request: {other:?}"),
    }
}

/// A resent Approve after the process stopped between the two writes finishes
/// the answer, and since it asks what was recorded, it is the one Ok.
#[tokio::test]
async fn a_resent_approve_that_finishes_its_own_recorded_decision_is_ok() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "resent").await;
    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only, as a stopped process left it");
    let resent = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orch".to_owned()],
    )
    .await
    .expect("the resent Approve finishes its own decision");
    assert!(resent.decision.approved);
    assert_eq!(resent.answer.body, "Approved. 1 change applied.");
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    assert_eq!(
        w.work.node(&card.id).await.expect("card").column.as_deref(),
        Some(done.as_str())
    );
    let again = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        Vec::new(),
    )
    .await;
    assert!(
        matches!(again, Err(WorkError::AlreadyAnswered { .. })),
        "one Ok per decision: {again:?}"
    );
}

/// The count the person reads after Approve is the count they were shown,
/// whatever number of rows the approval wrote.
#[tokio::test]
async fn the_outcome_counts_the_changes_the_person_was_shown() {
    let w = world().await;
    let copy = w.settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set(
            "probe.many",
            &serde_json::json!({"a": 1, "b": 2, "c": 3, "d": 4, "e": 5, "f": 6}),
        )
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    assert_eq!(changes.rows.len(), 1, "one row");
    let (card, question) = ask_on_the_board_with(&w, "many", changes).await;
    assert_eq!(shown_of(&question).len(), 6, "six lines shown");
    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orch".to_owned()],
    )
    .await
    .expect("approve");
    assert_eq!(decided.decision.changed, 1, "one row written");
    assert_eq!(decided.answer.body, "Approved. 6 changes applied.");
    assert_eq!(
        w.work.node(&card.id).await.expect("card").body,
        "Approved: 6 changes applied."
    );
}

/// The process stopped after settings.db recorded the decision and before the
/// answer reached the board: at the next start the answer is written from
/// the record, the card leaves Waiting on you, nothing is applied twice, and
/// a second start finds nothing left to finish.
#[tokio::test]
async fn at_start_a_recorded_decision_without_its_answer_is_finished_once() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "stopped").await;
    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");
    // Changed again before the restart: an approval applied twice would undo it.
    w.settings
        .setting_set("probe.stopped", &serde_json::json!(false))
        .await
        .unwrap();
    let finished =
        hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
            .await
            .expect("finish");
    assert_eq!(finished, vec![question.id.clone()]);
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let now = w.work.node(&card.id).await.expect("card");
    assert_eq!(now.column.as_deref(), Some(done.as_str()));
    assert_eq!(now.body, "Approved: 1 change applied.");
    let answers = w
        .work
        .nodes_of(hylla_work::WorkNodeKind::Answer)
        .await
        .expect("answers");
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(answers[0].body, "Approved. 1 change applied.");
    assert_eq!(answers[0].to, vec!["orch".to_owned()], "to whoever asked");
    assert_eq!(
        w.settings
            .setting_get("probe.stopped")
            .await
            .unwrap()
            .unwrap()
            .value,
        false,
        "nothing applied a second time"
    );
    let again =
        hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
            .await
            .expect("finish again");
    assert!(again.is_empty(), "{again:?}");
}

/// A decision `settings.db` holds whose answer the board's rows lack reads,
/// with nothing written, as the answer's write will leave it: the answer's
/// own id and words, the outcome, and the card on top of the decided column
/// under its pinned cards. Once the answer lands, nothing is ahead.
#[tokio::test]
async fn a_decision_ahead_of_the_board_reads_as_its_answer_will_leave_it() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "ahead").await;
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let columns = hylla_work::board_columns(&w.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let board = hylla_work::Board::new(&w.work, &w.settings);
    let mut in_done = Vec::new();
    for key in ["pinned", "plain"] {
        let c = w
            .work
            .create_card(
                NewCard {
                    key: format!("done-{key}"),
                    author: who("orch"),
                    title: key.to_owned(),
                    column: done.clone(),
                    body: "done".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        in_done.push(c);
    }
    board
        .pin(&in_done[0], &who("developer"), true)
        .await
        .expect("pin");
    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");

    let before = w.work.high_water().await.expect("mark");
    let head = w.work.head().await.expect("head");
    let ahead = hylla_work::settings_request::DecisionsAhead::read(&w.work, &head, &w.settings)
        .await
        .expect("read");
    assert_eq!(w.work.high_water().await.expect("mark"), before, "no write");
    let decided = ahead.on_question(&question.id).expect("ahead");
    assert_eq!(decided.card, card.id);
    assert_eq!(decided.answer, "Approved. 1 change applied.");
    assert_eq!(decided.outcome, "Approved: 1 change applied.");
    assert_eq!(decided.asker, "orch");
    assert_eq!(ahead.column.as_deref(), Some(done.as_str()));
    assert_eq!(
        ahead.column_of(&card.id, Some("anywhere")),
        Some(done.as_str())
    );
    let created = w
        .work
        .first_versions(hylla_work::WorkNodeKind::Card)
        .await
        .expect("first versions");
    let mut order = head.board_order(&created).expect("order");
    ahead.reorder(&head, &mut order).expect("reorder");
    assert_eq!(
        order.columns.get(&done).cloned().unwrap_or_default(),
        vec![
            in_done[0].id.clone(),
            card.id.clone(),
            in_done[1].id.clone()
        ],
        "under the pinned card, over the rest"
    );
    assert!(
        order
            .columns
            .iter()
            .filter(|(c, _)| **c != done)
            .all(|(_, list)| !list.contains(&card.id)),
        "out of the column it leaves"
    );

    // The answer's write lands where the read said, with the id it said.
    hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
        .await
        .expect("finish");
    let head = w.work.head().await.expect("head");
    let landed = head
        .sources_into(&question.id, hylla_work::WorkEdgeKind::Answers)
        .pop()
        .expect("answered");
    assert_eq!(landed, decided.answer_id);
    let created = w
        .work
        .first_versions(hylla_work::WorkNodeKind::Card)
        .await
        .expect("first versions");
    assert_eq!(
        head.board_order(&created)
            .expect("order")
            .columns
            .get(&done)
            .cloned()
            .unwrap_or_default(),
        vec![
            in_done[0].id.clone(),
            card.id.clone(),
            in_done[1].id.clone()
        ],
        "the write put it where the read did"
    );
    let after = hylla_work::settings_request::DecisionsAhead::read(&w.work, &head, &w.settings)
        .await
        .expect("read");
    assert!(after.is_empty(), "{after:?}");
}

/// A request's card as the MCP gate puts it: in the board's first column
/// that asks the person, placed in that column's order.
async fn ask_on_the_board(w: &World, key: &str) -> (WorkNode, WorkNode) {
    let changes = asked_change(
        &w.settings,
        &format!("probe.{key}"),
        serde_json::json!(true),
    )
    .await;
    ask_on_the_board_with(w, key, changes).await
}

/// [`ask_on_the_board`], asking `changes`.
async fn ask_on_the_board_with(
    w: &World,
    key: &str,
    changes: SettingsChangeSet,
) -> (WorkNode, WorkNode) {
    let columns = hylla_work::board_columns(&w.settings)
        .await
        .expect("columns");
    let waiting = columns
        .list()
        .iter()
        .find(|c| c.needs_human)
        .expect("a column asks the person")
        .name
        .clone();
    let card = w
        .work
        .create_card(
            NewCard {
                key: format!("card-{key}"),
                author: who("orch"),
                title: "Change setting: Probe".to_owned(),
                column: waiting.clone(),
                body: "orch asks to change settings.".to_owned(),
                to: Vec::new(),
            },
            &columns.declared().expect("declared"),
        )
        .await
        .expect("card");
    let card = hylla_work::Board::new(&w.work, &w.settings)
        .place(&card, &who("developer"), &waiting, Some(0))
        .await
        .expect("placed in its column's order");
    let question = w
        .work
        .ask_settings(
            &card.id,
            NewQuestion {
                key: key.to_owned(),
                author: who("orch"),
                title: "Approve changing Probe?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: None,
                calls: Vec::new(),
                changes,
            },
            &w.limits,
        )
        .await
        .expect("ask");
    (w.work.node(&card.id).await.expect("card"), question)
}

/// DL-561: once decided, the request no longer waits on the person, so its
/// card leaves Waiting on you for the declared column in the same write as
/// the answer, approved or denied.
#[tokio::test]
async fn a_decided_request_leaves_waiting_on_you_in_the_same_write() {
    let w = world().await;
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("the board declares where decided work goes");
    for (key, decision) in [
        ("yes", SettingsDecision::Approve),
        ("no", SettingsDecision::Deny { comment: None }),
    ] {
        let (card, question) = ask_on_the_board(&w, key).await;
        let waiting = card.column.clone().expect("on the board");
        assert_ne!(waiting, done);
        let head = w.work.head().await.expect("head");
        let order = head
            .board_order(
                &w.work
                    .first_versions(hylla_work::WorkNodeKind::Card)
                    .await
                    .expect("first"),
            )
            .expect("order");
        assert!(
            order
                .columns
                .get(&waiting)
                .is_some_and(|ids| ids.contains(&card.id)),
            "placed in its column's order first"
        );

        let decided = decide(
            &w.work,
            &w.settings,
            &question.id,
            &who("developer"),
            decision,
            vec!["orch".to_owned()],
        )
        .await
        .expect("decide");
        let moved = w.work.node(&card.id).await.expect("card");
        assert_eq!(moved.column.as_deref(), Some(done.as_str()), "{key}");
        assert_eq!(
            moved.body,
            if key == "yes" {
                "Approved: 1 change applied."
            } else {
                "Denied: nothing changed."
            },
            "{key}: the card says what was decided, not the ask"
        );
        let card_now = w.work.history(&card.id).await.expect("history");
        let answer_at = w.work.history(&decided.answer.id).await.expect("history");
        assert_eq!(
            card_now.last().expect("a version").window.version_start,
            answer_at[0].window.version_start,
            "{key}: the move and the answer are one write"
        );
        let head = w.work.head().await.expect("head");
        let order = head
            .board_order(
                &w.work
                    .first_versions(hylla_work::WorkNodeKind::Card)
                    .await
                    .expect("first"),
            )
            .expect("order");
        assert!(
            !order
                .columns
                .get(&waiting)
                .is_some_and(|ids| ids.contains(&card.id)),
            "{key}: it left its place in Waiting on you"
        );
    }
}

/// Eight Approves and Denies race on one request: the call settings.db
/// recorded always returns, and at most one more, the call that wrote the
/// answer asking what was recorded; every other gets the typed
/// AlreadyAnswered, and the board holds one answer whose decision is the
/// recorded one. Never none.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn of_racing_decisions_one_or_two_land_and_the_rest_are_already_answered() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "race").await;
    let developer = who("developer");
    let calls = (0..8).map(|i| {
        let decision = if i % 2 == 0 {
            SettingsDecision::Approve
        } else {
            SettingsDecision::Deny {
                comment: Some(format!("no {i}")),
            }
        };
        decide(
            &w.work,
            &w.settings,
            &question.id,
            &developer,
            decision,
            vec!["orch".to_owned()],
        )
    });
    let results = futures::future::join_all(calls).await;
    let landed: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
    let lost = results
        .iter()
        .filter(|r| matches!(r, Err(WorkError::AlreadyAnswered { .. })))
        .count();
    assert!(
        (1..=2).contains(&landed.len()),
        "one or two land, never none: {results:?}"
    );
    assert_eq!(landed.len() + lost, 8, "{results:?}");
    let recorded = w
        .settings
        .settings_request_decision(question.id.as_str())
        .await
        .expect("read")
        .expect("one decision");
    let answers = w
        .work
        .nodes_of(hylla_work::WorkNodeKind::Answer)
        .await
        .expect("answers");
    assert_eq!(answers.len(), 1, "one answer on the board: {answers:?}");
    let on_board = &answers[0];
    assert!(
        matches!(on_board.settings_approval, Some(SettingsApproval::Decision { approved, .. }) if approved == recorded.approved),
        "{on_board:?}"
    );
    for winner in &landed {
        assert_eq!(winner.decision, recorded);
        assert_eq!(winner.answer.id, on_board.id);
    }
    for r in &results {
        if let Err(WorkError::AlreadyAnswered { answer, .. }) = r {
            assert_eq!(*answer, on_board.id, "every loser names the one answer");
        }
    }
    let moved = w.work.node(&card.id).await.expect("card");
    assert_eq!(
        moved.body,
        hylla_work::settings_request::outcome_words(&recorded, &shown_of(&question))
    );
}

/// A request whose card someone already put in the decided column still
/// takes the outcome as its body, in the answer's write.
#[tokio::test]
async fn a_card_already_in_the_decided_column_still_says_the_outcome() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "there").await;
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    hylla_work::Board::new(&w.work, &w.settings)
        .place(&card, &who("developer"), &done, Some(0))
        .await
        .expect("moved by hand");
    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        Vec::new(),
    )
    .await
    .expect("deny");
    let now = w.work.node(&card.id).await.expect("card");
    assert_eq!(now.column.as_deref(), Some(done.as_str()));
    assert_eq!(now.body, "Denied: nothing changed.");
    let card_now = w.work.history(&card.id).await.expect("history");
    let answer_at = w.work.history(&decided.answer.id).await.expect("history");
    assert_eq!(
        card_now.last().expect("a version").window.version_start,
        answer_at[0].window.version_start,
        "the body and the answer are one write"
    );
}

/// A board that declares nowhere for decided work refuses the decision
/// whole: nothing is applied and nothing is answered.
#[tokio::test]
async fn a_board_with_nowhere_for_decided_work_decides_nothing() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "nowhere").await;
    let event = w
        .settings
        .vocab_event_get(hylla_work::settings_request::DECIDED_EVENT)
        .await
        .expect("read")
        .expect("seeded");
    w.settings
        .vocab_event_declare(&event.name, &event.scope, None)
        .await
        .expect("undeclare its column");
    let refused = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        Vec::new(),
    )
    .await;
    assert!(
        matches!(refused, Err(WorkError::NoDecidedColumn { .. })),
        "{refused:?}"
    );
    assert!(
        w.settings
            .setting_get("probe.nowhere")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        w.work.node(&card.id).await.expect("card").column,
        card.column
    );
}

/// The Approve's caller is still waiting to write its answer when a Deny
/// arrives, finds the approval recorded, and both race to write that
/// answer. Whichever writes it, the Approve settings.db recorded gets its
/// `Ok` and the Deny is told it was already answered: never zero `Ok`. Run
/// until the Deny has written the answer at least once, the case where the
/// Approve's caller once got no `Ok` at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deny_that_finishes_a_recorded_approve_leaves_the_approve_its_ok() {
    const ATTEMPTS: usize = 8;
    let w = world().await;
    // The Deny comes from another host (the phone's desktop, a devserver):
    // its own handles on the same two files, so it waits on the lock beside
    // the Approve rather than behind it.
    let other_work = WorkGraph::open_at(
        &Utf8PathBuf::from_path_buf(w.work_db.clone()).expect("utf8"),
        &cascade(),
    )
    .await
    .expect("a second handle on work.db");
    let other_settings = SettingsDb::open(
        Utf8PathBuf::from_path_buf(w.work_db.with_file_name("settings.db")).expect("utf8"),
    )
    .await
    .expect("a second handle on settings.db");
    let developer = who("developer");
    let mut deny_wrote = 0;
    for attempt in 0..ATTEMPTS {
        let (card, question) = ask_on_the_board(&w, &format!("held{attempt}")).await;
        let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
        let approve = decide(
            &w.work,
            &w.settings,
            &question.id,
            &developer,
            SettingsDecision::Approve,
            vec!["approver".to_owned()],
        );
        let deny = async {
            // The Approve has recorded its decision and waits on the lock.
            while w
                .settings
                .settings_request_decision(question.id.as_str())
                .await
                .expect("read")
                .is_none()
            {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            // Long enough that the Approve's wait has grown slower than the
            // Deny's first ones, so the Deny often writes first.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                lock.release();
            };
            let (denied, ()) = futures::join!(
                decide(
                    &other_work,
                    &other_settings,
                    &question.id,
                    &developer,
                    SettingsDecision::Deny {
                        comment: Some("no".to_owned()),
                    },
                    vec!["denier".to_owned()],
                ),
                release,
            );
            denied
        };
        let (approved, denied) = futures::join!(approve, deny);
        let approved = approved.expect("the recorded Approve gets its Ok");
        assert!(approved.decision.approved);
        let Err(WorkError::AlreadyAnswered { answer, .. }) = denied else {
            panic!("the Deny lost to the recorded Approve: {denied:?}");
        };
        assert_eq!(answer, approved.answer.id, "one answer");
        let on_board = w.work.node(&answer).await.expect("answer");
        assert!(
            matches!(
                on_board.settings_approval,
                Some(SettingsApproval::Decision { approved: true, .. })
            ),
            "{on_board:?}"
        );
        assert_eq!(
            w.work.node(&card.id).await.expect("card").body,
            "Approved: 1 change applied."
        );
        if on_board.to == vec!["denier".to_owned()] {
            deny_wrote += 1;
        }
        eprintln!("attempt {attempt}: answer written for {:?}", on_board.to);
        if deny_wrote > 0 {
            break;
        }
    }
    assert!(
        deny_wrote > 0,
        "in {ATTEMPTS} tries the Deny never wrote the answer, so the case under test never ran"
    );
}

/// settings.db recorded the Approve, then the board stayed locked past the
/// declared wait: the call says plainly that the change was applied and the
/// card is behind, the card still asks, and once the lock is gone the
/// finisher writes the answer and the card leaves Waiting on you.
#[tokio::test]
async fn a_board_write_that_fails_after_the_decision_says_so_and_is_finished_later() {
    let w = world_under(&short_wait()).await;
    let (card, question) = ask_on_the_board(&w, "behind").await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let behind = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orch".to_owned()],
    )
    .await;
    let Err(
        e @ WorkError::DecidedBoardBehind {
            approved: true,
            yours: true,
            ..
        },
    ) = behind
    else {
        panic!("the decision stands and the board is behind: {behind:?}");
    };
    assert!(
        e.to_string()
            .starts_with("Approved, and the change was applied. The card could not be updated yet"),
        "{e}"
    );
    assert_eq!(
        w.settings
            .setting_get("probe.behind")
            .await
            .unwrap()
            .unwrap()
            .value,
        true,
        "applied"
    );
    assert_eq!(
        w.work.node(&card.id).await.expect("card").column,
        card.column,
        "the card has not moved yet"
    );
    lock.release();
    let finished =
        hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
            .await
            .expect("finish");
    assert_eq!(finished, vec![question.id.clone()]);
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let now = w.work.node(&card.id).await.expect("card");
    assert_eq!(now.column.as_deref(), Some(done.as_str()));
    assert_eq!(now.body, "Approved: 1 change applied.");
}

#[tokio::test]
async fn an_empty_change_is_never_asked() {
    let w = world().await;
    let none = SettingsChangeSet::default();
    let card = w
        .work
        .create_card(
            NewCard {
                key: "c".to_owned(),
                author: who("orchestrator"),
                title: "t".to_owned(),
                column: "waiting".to_owned(),
                body: "b".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["waiting"]).expect("columns"),
        )
        .await
        .expect("card");
    let refused = w
        .work
        .ask_settings(
            &card.id,
            NewQuestion {
                key: "q".to_owned(),
                author: who("orchestrator"),
                title: "t".to_owned(),
                body: "b".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: none,
            },
            &w.limits,
        )
        .await;
    assert!(
        matches!(refused, Err(WorkError::NotASettingsRequest { .. })),
        "{refused:?}"
    );
}
