//! A settings change an agent asks for waits on the board for the person's
//! Approve or Deny, and only that applies it. Real SQLite for both files,
//! through the public surface only.

#[path = "support/raw_rows.rs"]
mod raw_rows;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{
    DecidedRequest, SettingsChangeSet, SettingsDb, SettingsDecision, SettingsError, ShownChange,
};
use hylla_work::settings_request::{asked_seconds, decide, decision_words, outcome_words};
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
    work: std::sync::Arc<WorkGraph>,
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

/// `settings.db` as every process opens it, under `cascade`'s declared write
/// contention, so a second host's board write waits its turn on the settings
/// fence instead of failing on it.
async fn settings_at(path: &std::path::Path, cascade: &Cascade) -> SettingsDb {
    let declared = hylla_config::resolve_storage_write_contention(cascade).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    SettingsDb::open_with_lock_budget(
        Utf8PathBuf::from_path_buf(path.to_path_buf()).expect("utf8 path"),
        budget,
    )
    .await
    .expect("open settings")
}

async fn world_under(cascade: &Cascade) -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let work_db = dir.path().join("work.db");
    let path = Utf8PathBuf::from_path_buf(work_db.clone()).expect("utf8 path");
    let settings = settings_at(&dir.path().join("settings.db"), cascade).await;
    let work = WorkGraph::open_at(&path, cascade)
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings");
    let limits = WorkLimits::resolve(cascade).expect("limits");
    World {
        _dir: dir,
        work_db,
        work: std::sync::Arc::new(work),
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
    let pending_pin = w.work.high_water().await.expect("pending pin");
    let scope = hylla_model::Scope::Artifact(hylla_model::ArtifactRef {
        artifact_id: "hylla.work".into(),
        branch: "main".into(),
    });
    let before = w.work.reader_payload_row_count().expect("observer");
    let pending: Vec<_> = futures::TryStreamExt::try_collect(
        w.work
            .storage()
            .work_pending_request_ids(scope.clone(), pending_pin),
    )
    .await
    .expect("pending discovery");
    assert_eq!(pending, vec![question.id.clone()]);
    assert_eq!(w.work.reader_payload_row_count(), Some(before));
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
    let answered_pin = w.work.high_water().await.expect("answered pin");
    let before = w.work.reader_payload_row_count().expect("observer");
    let answered: Vec<_> = futures::TryStreamExt::try_collect(
        w.work
            .storage()
            .work_pending_request_ids(scope.clone(), answered_pin),
    )
    .await
    .expect("answered discovery");
    assert!(answered.is_empty(), "a pinned answer excludes its request");
    let historical: Vec<_> = futures::TryStreamExt::try_collect(
        w.work
            .storage()
            .work_pending_request_ids(scope, pending_pin),
    )
    .await
    .expect("historical pending discovery");
    assert_eq!(
        historical,
        vec![question.id.clone()],
        "a later answer does not enter the old pin"
    );
    assert_eq!(w.work.reader_payload_row_count(), Some(before));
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
        recipients: None,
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
        recipients: None,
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

/// A yes refused because the time had ended says so to the session that asked,
/// and never "Approved" or "Denied": the person pressed Approve and nothing
/// changed. The same words typed on another setting stay that person's no.
#[test]
fn a_late_yes_reads_as_the_refusal_and_a_shape_counts_once() {
    const REFUSAL: &str =
        "This asked for a time that has ended, so nothing changed. The asker can ask again.";
    let line = |setting: &str, field: &str| ShownChange {
        setting: setting.to_owned(),
        field: field.to_owned(),
        from: None,
        to: Some("1".to_owned()),
    };
    let shape = vec![
        line("settings · board.channel_shape.orch", "value.timed.mode"),
        line(
            "settings · board.channel_shape.orch",
            "value.timed.preview_chars",
        ),
        line("settings · board.channel_shape.orch", "value.timed.until"),
    ];
    let other = vec![line("settings · board.sessions", "value.shown_days")];
    let decided = |approved, comment: Option<&str>| DecidedRequest {
        request: "q".to_owned(),
        approved,
        comment: comment.map(str::to_owned),
        changed: 0,
        decided_at: "2026-10-13T00:00:00Z".to_owned(),
        recipients: None,
    };
    let late = decided(false, Some(REFUSAL));
    assert_eq!(decision_words(&late, &shape), REFUSAL);
    assert_eq!(outcome_words(&late, &shape), REFUSAL);
    assert_eq!(
        decision_words(&late, &other),
        format!("Denied. Nothing was changed: Sessions listed for.\n\n{REFUSAL}")
    );
    assert_eq!(outcome_words(&late, &other), "Denied: nothing changed.");
    assert_eq!(
        decision_words(&decided(true, None), &shape),
        "Approved. 1 change applied."
    );
    assert_eq!(
        outcome_words(&decided(true, None), &shape),
        "Approved: 1 change applied."
    );
}

/// How long is read from what the agent asked, the last ask winning, as the
/// last write wins on the row.
#[test]
fn how_long_comes_from_the_asked_seconds() {
    let call = |arguments: serde_json::Value| SettingsCall {
        tool: "hylla_settings_board_channel_shape_set".to_owned(),
        arguments,
    };
    assert_eq!(asked_seconds(&[]), None);
    assert_eq!(
        asked_seconds(&[call(serde_json::json!({"shape": "full"}))]),
        None
    );
    assert_eq!(
        asked_seconds(&[
            call(serde_json::json!({"for_seconds": 30})),
            call(serde_json::json!({"for_seconds": 600})),
        ]),
        Some(600)
    );
}

/// The session that asked hears a late yes through the same call that refused
/// it, and the request is closed with no setting changed.
#[tokio::test]
async fn a_late_yes_is_answered_on_the_board_and_changes_nothing() {
    const REFUSAL: &str =
        "This asked for a time that has ended, so nothing changed. The asker can ask again.";
    let w = world().await;
    let changes = asked_change(
        &w.settings,
        "board.channel_shape.orch",
        serde_json::json!({"timed": {
            "mode": "preview", "preview_chars": 100, "until": "2000-01-01T00:00:00Z",
        }}),
    )
    .await;
    let question = ask(&w, "q1", changes).await;
    let refused = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orchestrator".to_owned()],
    )
    .await;
    assert!(
        matches!(&refused, Err(WorkError::SettingsDecision(e)) if matches!(**e, SettingsError::TimedAskEnded)),
        "{refused:?}"
    );
    assert!(
        w.settings
            .setting_get("board.channel_shape.orch")
            .await
            .unwrap()
            .is_none()
    );
    let answer = w.work.answer_id_of(&question.id).await.unwrap();
    assert_eq!(
        w.work
            .node(&answer)
            .await
            .expect("the refusal is on the board")
            .body,
        REFUSAL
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
    assert_eq!(finished.answered, vec![question.id.clone()]);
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
    assert!(again.answered.is_empty(), "{again:?}");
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
    let scope = hylla_model::Scope::Artifact(hylla_model::ArtifactRef {
        artifact_id: "hylla.work".into(),
        branch: "main".into(),
    });
    let facts = w
        .work
        .storage()
        .work_card_facts_of(
            &scope,
            &hylla_storage::WorkCardSelection::IdsStarting(String::new()),
            head.at(),
        )
        .await
        .expect("compact card facts");
    let mut compact = w
        .work
        .board_order_from_facts_at(&facts, head.at())
        .await
        .expect("compact order");
    ahead
        .reorder_from_facts(&facts, &mut compact)
        .expect("compact decision moves");
    assert_eq!(
        compact, order,
        "pending decision ordering matches the broad view"
    );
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

/// Board search, on every surface, finds a decision `settings.db` holds
/// whose answer the board's rows lack as every board read shows it: the card
/// in the decided column and no longer waiting. A search with no settings.db
/// reads the stored rows alone, which still ask; the card's history is the
/// raw record and is not changed.
#[tokio::test]
async fn board_search_finds_a_decision_ahead_of_the_board_as_decided() {
    use hylla_work::{BoardSearchRequest, CardState, search_board_as_declared};
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "found").await;
    let asked_in = card.column.clone().expect("on the board");
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let search = |states: Option<Vec<CardState>>, columns: Option<Vec<String>>| {
        let settings = &w.settings;
        let work = &w.work;
        async move {
            search_board_as_declared(
                work,
                Some(settings),
                None,
                BoardSearchRequest {
                    states,
                    columns,
                    ..BoardSearchRequest::default()
                },
            )
            .await
            .expect("search")
        }
    };
    let ids = |answer: &hylla_work::BoardSearchAnswer| {
        answer
            .cards
            .iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>()
    };
    let waiting = search(Some(vec![CardState::Waiting]), None).await;
    assert_eq!(ids(&waiting), vec![card.id.clone()], "asks before deciding");

    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");
    let history_before = w.work.history(&card.id).await.expect("history");

    let waiting = search(Some(vec![CardState::Waiting]), None).await;
    assert!(ids(&waiting).is_empty(), "decided, so waiting on no one");
    assert_eq!(waiting.filtered.not_in_states, 1);
    let in_done = search(None, Some(vec![done.clone()])).await;
    assert_eq!(ids(&in_done), vec![card.id.clone()]);
    let hit = &in_done.cards[0];
    assert_eq!(hit.column.as_deref(), Some(done.as_str()));
    assert_eq!(hit.states, vec![CardState::Active]);
    assert!(
        ids(&search(None, Some(vec![asked_in.clone()])).await).is_empty(),
        "no longer in the column it asked from"
    );

    let raw = w
        .work
        .search_board(&hylla_work::BoardSearch::default(), None)
        .await
        .expect("rows alone");
    let raw_hit = raw
        .cards
        .iter()
        .find(|c| c.id == card.id)
        .expect("the card");
    assert_eq!(raw_hit.column.as_deref(), Some(asked_in.as_str()));
    assert!(raw_hit.states.contains(&CardState::Waiting));
    assert_eq!(
        w.work.history(&card.id).await.expect("history"),
        history_before,
        "a search writes nothing and the record is the rows"
    );
}

/// A paged listing reads the stored rows at its pin, so a decision recorded
/// between two pages cannot move a card across them. It says how many cards
/// have a decision the rows do not hold yet. A read with no paging still shows
/// the decision, as every board read does.
#[tokio::test]
async fn a_paged_listing_keeps_its_rows_and_counts_decisions_ahead() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "paged").await;
    let asked_in = card.column.clone().expect("on the board");
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let read = |asked: serde_json::Value| {
        let settings = &w.settings;
        let work = &w.work;
        async move {
            let request = serde_json::from_value(asked).expect("request");
            let answer = hylla_work::search_board_as_declared(work, Some(settings), None, request)
                .await
                .expect("search");
            serde_json::to_value(answer).expect("wire")
        }
    };
    let first = read(serde_json::json!({"limit": 1})).await;
    assert_eq!(first["filtered"]["decisions_ahead"], 0);
    let listing = first["listing"]["token"].clone();

    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");

    for paged in [
        serde_json::json!({"limit": 1}),
        serde_json::json!({"listing": listing, "offset": 0, "limit": 1}),
    ] {
        let page = read(paged).await;
        assert_eq!(page["cards"][0]["column"], asked_in.as_str());
        assert_eq!(page["filtered"]["decisions_ahead"], 1);
    }

    let unpaged = read(serde_json::json!({})).await;
    assert_eq!(unpaged["cards"][0]["column"], done.as_str());
    assert_eq!(unpaged["filtered"]["decisions_ahead"], 0);

    // These answers show a decision a listing's stored rows do not hold, so
    // neither names one; a limit starts one that counts the decision instead.
    assert!(unpaged["listing"].is_null(), "{unpaged}");
    let counted = read(serde_json::json!({"count_only": true})).await;
    assert!(counted["listing"].is_null(), "{counted}");
    let started = read(serde_json::json!({"limit": 1})).await;
    assert!(started["listing"]["token"].is_string(), "{started}");
}

/// A decided request moves to the decided column. Where that column is private
/// to the reader, a paged read hides the card as every other read does, though
/// its stored row is elsewhere: it keeps its position and counts as withheld.
#[tokio::test]
async fn a_decision_into_a_private_column_hides_the_card_on_a_paged_read() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "private").await;
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let private: std::collections::BTreeSet<String> = [done].into_iter().collect();
    let read = |asked: serde_json::Value| {
        let (settings, work, private) = (&w.settings, &w.work, private.clone());
        async move {
            let request = serde_json::from_value(asked).expect("request");
            let answer =
                hylla_work::search_board_withholding(work, Some(settings), None, request, private)
                    .await
                    .expect("search");
            serde_json::to_value(answer).expect("wire")
        }
    };
    let shown = |answer: &serde_json::Value| {
        answer["cards"]
            .as_array()
            .expect("cards")
            .iter()
            .any(|row| row["id"] == card.id.as_str())
    };
    let first = read(serde_json::json!({"limit": 50})).await;
    assert!(shown(&first), "before the decision: {first}");
    let listing = first["listing"]["token"].clone();
    let positions = first["listing"]["positions"].clone();
    let matched = first["matched"].as_u64().expect("matched");

    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");

    for paged in [
        serde_json::json!({"limit": 50}),
        serde_json::json!({"listing": listing}),
    ] {
        let page = read(paged.clone()).await;
        assert!(!shown(&page), "{paged}: {page}");
        assert_eq!(page["filtered"]["withheld"], 1, "{paged}: {page}");
        assert_eq!(page["matched"], matched - 1, "{paged}: {page}");
        assert_eq!(page["listing"]["positions"], positions, "{paged}: {page}");
    }
    let unpaged = read(serde_json::json!({})).await;
    assert!(!shown(&unpaged), "{unpaged}");
}

/// A card a recorded decision takes private and that is then deleted, before its answer
/// lands, stays withheld from a listing pinned before: the delete closes the request, and
/// gives the reader back nothing the decision took. A request made after the pin counts,
/// and so does one with a later version of the card between it and the delete. A card with
/// no decision ahead when it went keeps its old row.
#[tokio::test]
async fn a_decided_card_deleted_before_its_answer_lands_stays_withheld() {
    let w = world().await;
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let private: std::collections::BTreeSet<String> = [done].into_iter().collect();
    let read = |asked: serde_json::Value| {
        let (settings, work, private) = (&w.settings, &w.work, private.clone());
        async move {
            let request = serde_json::from_value(asked).expect("request");
            let answer =
                hylla_work::search_board_withholding(work, Some(settings), None, request, private)
                    .await
                    .expect("search");
            serde_json::to_value(answer).expect("wire")
        }
    };
    let held = &w.settings;
    let record = |question: WorkNode| async move {
        let changes = match &question.settings_approval {
            Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
            other => panic!("not a request: {other:?}"),
        };
        held.settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
            .await
            .expect("record only");
    };
    let board = hylla_work::Board::new(&w.work, &w.settings);
    let developer = who("developer");

    let (moved, moved_ask) = ask_on_the_board(&w, "moved").await;
    let (landed, landed_ask) = ask_on_the_board(&w, "landed").await;
    let (undecided, _) = ask_on_the_board(&w, "undecided").await;
    let columns = hylla_work::board_columns(&w.settings)
        .await
        .expect("columns");
    let later = w
        .work
        .create_card(
            NewCard {
                key: "card-later".to_owned(),
                author: who("orch"),
                title: "Asked after the pin".to_owned(),
                column: "ready".to_owned(),
                body: "b".to_owned(),
                to: Vec::new(),
            },
            &columns.declared().expect("declared"),
        )
        .await
        .expect("card");

    let first = read(serde_json::json!({"limit": 50})).await;
    let listing = first["listing"]["token"].clone();
    let shown = |page: &serde_json::Value, card: &WorkNode| {
        page["cards"]
            .as_array()
            .expect("cards")
            .iter()
            .any(|row| row["id"] == card.id.as_str())
    };
    for card in [&moved, &landed, &undecided, &later] {
        assert!(shown(&first, card), "at the pin: {first}");
    }

    // Decided, then a later version of the card, then gone.
    record(moved_ask).await;
    let moved = board
        .place(&moved, &developer, "ready", None)
        .await
        .expect("a later version");
    w.work.delete_card(&moved).await.expect("delete");

    // Asked and decided after the pin, with the delete in the very next write.
    let changes = asked_change(&w.settings, "probe.later", serde_json::json!(true)).await;
    let later_ask = w
        .work
        .ask_settings(
            &later.id,
            NewQuestion {
                key: "later".to_owned(),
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
    record(later_ask).await;
    let later_now = w.work.node(&later.id).await.expect("card");
    w.work.delete_card(&later_now).await.expect("delete");

    // Its answer landed and the person took it back out: nothing is ahead when it goes,
    // so that decision's row revives no request.
    decide(
        &w.work,
        &w.settings,
        &landed_ask.id,
        &developer,
        SettingsDecision::Approve,
        vec!["orchestrator".to_owned()],
    )
    .await
    .expect("approve");
    let landed_now = w.work.node(&landed.id).await.expect("card");
    let landed_back = board
        .place(&landed_now, &developer, "ready", None)
        .await
        .expect("back out");
    w.work.delete_card(&landed_back).await.expect("delete");

    // No decision at all.
    let undecided_now = w.work.node(&undecided.id).await.expect("card");
    w.work.delete_card(&undecided_now).await.expect("delete");

    let page = read(serde_json::json!({"listing": listing})).await;
    assert!(!shown(&page, &moved), "a later version between: {page}");
    assert!(!shown(&page, &later), "asked after the pin: {page}");
    assert!(shown(&page, &landed), "nothing was ahead: {page}");
    assert!(shown(&page, &undecided), "the control: {page}");
    assert_eq!(page["filtered"]["withheld"], 2, "{page}");
    assert_eq!(
        page["listing"]["positions"], first["listing"]["positions"],
        "{page}"
    );

    let fresh = read(serde_json::json!({"limit": 50})).await;
    for card in [&moved, &later, &landed, &undecided] {
        assert!(
            !shown(&fresh, card),
            "a new read shows no deleted card: {fresh}"
        );
    }
}

/// `decisions_ahead` says how many of this listing's cards hold a decision. A count
/// of cards the filters left out misleads, and one of a card in a private column
/// tells a reader that card holds a decision at all.
#[tokio::test]
async fn decisions_ahead_counts_only_cards_this_listing_holds() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "counted").await;
    let asked_in = card.column.clone().expect("on the board");
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let read = |asked: serde_json::Value, private: &[&str]| {
        let (settings, work) = (&w.settings, &w.work);
        let private: std::collections::BTreeSet<String> =
            private.iter().map(|c| (*c).to_owned()).collect();
        async move {
            let request = serde_json::from_value(asked).expect("request");
            let answer =
                hylla_work::search_board_withholding(work, Some(settings), None, request, private)
                    .await
                    .expect("search");
            serde_json::to_value(answer).expect("wire")
        }
    };
    let changes = match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    };
    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only");

    let holds = read(serde_json::json!({"limit": 50}), &[]).await;
    assert_eq!(holds["filtered"]["decisions_ahead"], 1, "{holds}");

    let other_column = read(
        serde_json::json!({"limit": 50, "columns": ["no-such-column"]}),
        &[],
    )
    .await;
    assert_eq!(
        other_column["filtered"]["decisions_ahead"], 0,
        "left out by columns: {other_column}"
    );
    let other_state = read(
        serde_json::json!({"limit": 50, "states": ["archived"]}),
        &[],
    )
    .await;
    assert_eq!(
        other_state["filtered"]["decisions_ahead"], 0,
        "left out by states: {other_state}"
    );
    let private_at_the_pin = read(serde_json::json!({"limit": 50}), &[asked_in.as_str()]).await;
    assert_eq!(
        private_at_the_pin["filtered"]["decisions_ahead"], 0,
        "in a private column: {private_at_the_pin}"
    );
    let goes_private = read(serde_json::json!({"limit": 50}), &[done.as_str()]).await;
    assert_eq!(
        goes_private["filtered"]["decisions_ahead"], 0,
        "the decision takes it private: {goes_private}"
    );
    assert_eq!(goes_private["filtered"]["withheld"], 1, "{goes_private}");
}

/// A decision whose answer has landed since the pin is not ahead of anything:
/// the count reads the board as it is, though the rows stay the pin's.
#[tokio::test]
async fn a_landed_answer_is_not_counted_as_a_decision_ahead() {
    let w = world().await;
    let (_card, question) = ask_on_the_board(&w, "landed").await;
    let read = |asked: serde_json::Value| {
        let (settings, work) = (&w.settings, &w.work);
        async move {
            let request = serde_json::from_value(asked).expect("request");
            let answer = hylla_work::search_board_as_declared(work, Some(settings), None, request)
                .await
                .expect("search");
            serde_json::to_value(answer).expect("wire")
        }
    };
    let first = read(serde_json::json!({"limit": 1})).await;
    let listing = first["listing"]["token"].clone();

    decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orchestrator".to_owned()],
    )
    .await
    .expect("approve");

    let page = read(serde_json::json!({"listing": listing, "limit": 1})).await;
    assert_eq!(page["at_seq"], first["at_seq"]);
    assert_eq!(page["cards"], first["cards"], "the pin's rows");
    assert_eq!(page["filtered"]["decisions_ahead"], 0);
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

#[tokio::test]
async fn a_delayed_settings_answer_preserves_explicit_question_words() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "delayed-words").await;
    hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        None,
    )
    .await
    .unwrap();
    let edited = hylla_work::Board::new(&w.work, &w.settings)
        .edit(
            &card,
            &who("orch"),
            Some("Edited before settlement".into()),
            Some("Edited request body".into()),
            &w.limits,
        )
        .await
        .unwrap();
    let before = w.work.head().await.unwrap();
    assert!(
        before
            .sources_into(&question.id, hylla_work::WorkEdgeKind::Answers)
            .is_empty()
    );
    assert_eq!(
        before
            .card_question_words(&hylla_work::Sight::person(), &question, &card.id)
            .await
            .unwrap(),
        (question.title.clone(), question.body.clone())
    );
    hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
        .await
        .unwrap();
    let after = w.work.head().await.unwrap();
    assert_ne!(after.node(&card.id).unwrap().body, edited.body);
    assert_eq!(
        after
            .card_question_words(&hylla_work::Sight::person(), &question, &card.id)
            .await
            .unwrap(),
        (question.title.clone(), question.body.clone())
    );
}

#[tokio::test]
async fn automatic_provenance_on_a_delayed_settings_answer_pins_before_settlement() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, ChangeSet, EdgeQuery, Scope};
    use hylla_work::{NewWorkNode, WorkEdgeKind, WorkNodeKind};
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "automatic-delayed-words").await;
    // Normal settings questions are explicit; this storage control exercises imported provenance.
    let source = w
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "provenance-source".into(),
                author: who("orch"),
                body: "source".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::CausedBy, card.id.clone())],
        )
        .await
        .unwrap();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut edges: Vec<_> = w
        .work
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(source.id),
            ..EdgeQuery::default()
        })
        .try_collect()
        .await
        .unwrap();
    assert_eq!(edges.len(), 1);
    edges[0].from = question.id.clone();
    w.work
        .storage()
        .apply(ChangeSet {
            scope,
            nodes: Vec::new(),
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        None,
    )
    .await
    .unwrap();
    let edited = hylla_work::Board::new(&w.work, &w.settings)
        .edit(
            &card,
            &who("orch"),
            Some("Edited before landing".into()),
            Some("Request seen before landing".into()),
            &w.limits,
        )
        .await
        .unwrap();
    let before = w.work.head().await.unwrap();
    assert_eq!(
        before
            .card_question_words(&hylla_work::Sight::person(), &question, &card.id)
            .await
            .unwrap(),
        (edited.title.clone(), edited.body.clone())
    );
    hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
        .await
        .unwrap();
    let after = w.work.head().await.unwrap();
    assert_ne!(after.node(&card.id).unwrap().body, edited.body);
    assert_eq!(
        after
            .card_question_words(&hylla_work::Sight::person(), &question, &card.id)
            .await
            .unwrap(),
        (edited.title.clone(), edited.body.clone())
    );
}

/// One agent's work on its own card, in a column work is handed out from, held
/// by `blocker`.
async fn held_work(
    w: &World,
    key: &str,
    agent: &str,
    blocker: &hylla_model::NodeId,
) -> hylla_work::Assignment {
    let declared = hylla_work::board_columns(&w.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let on = w
        .work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author: who("orch"),
                title: key.to_owned(),
                column: "ready".to_owned(),
                body: "work".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
        .await
        .expect("card");
    let queue = w
        .settings
        .board_queue()
        .await
        .expect("read")
        .expect("declared");
    let names = w.settings.board_names().await.expect("names");
    let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
    let row = w
        .work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: on.id,
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some(agent.to_owned()),
                rank: Some(1),
                state: "queued".to_owned(),
                blocked_by: vec![blocker.clone()],
                scope: "the scope".to_owned(),
                author: who("orch"),
            },
            None,
            hylla_work::QueueRules {
                queue: &queue,
                sight: &sight,
                names: &names,
            },
            &[agent.to_owned()],
            &w.limits,
        )
        .await
        .expect("assigned");
    assert!(row.record.offer.is_none(), "held: {row:?}");
    row
}

async fn offer_of(w: &World, row: &hylla_work::Assignment) -> Option<hylla_work::QueueOffer> {
    w.work
        .assignment(&row.record.card, None)
        .await
        .expect("read")
        .expect("there")
        .record
        .offer
}

/// A decision answers its question and moves its card in one write, so it frees
/// what either held, and the agent held is told: when `decide` writes the answer,
/// and when the catch-up does after only `settings.db` recorded it.
#[tokio::test]
async fn a_decision_pushes_what_its_question_and_its_card_held() {
    let w = world().await;
    w.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");

    let (card, question) = ask_on_the_board(&w, "now").await;
    let on_question = held_work(&w, "on-question", "b-one", &question.id).await;
    let on_card = held_work(&w, "on-card", "b-two", &card.id).await;
    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orch".to_owned()],
    )
    .await
    .expect("decide");
    assert_eq!(decided.queue_push_failed, None);
    for row in [&on_question, &on_card] {
        let offer = offer_of(&w, row).await.expect("pushed");
        assert_eq!(offer.cause, hylla_settings::QueueTrigger::Released);
    }

    let (card, question) = ask_on_the_board(&w, "later").await;
    let on_question = held_work(&w, "later-question", "b-three", &question.id).await;
    let on_card = held_work(&w, "later-card", "b-four", &card.id).await;
    hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        Some(vec!["orch".to_owned()]),
    )
    .await
    .expect("recorded");
    assert!(
        offer_of(&w, &on_question).await.is_none(),
        "not on the board yet"
    );
    hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
        .await
        .expect("caught up");
    for row in [&on_question, &on_card] {
        assert!(offer_of(&w, row).await.is_some(), "pushed by the catch-up");
    }
}

/// A bad row elsewhere fails the release of the question, which touches no work,
/// and keeps nothing from the release of its card. The push still names the row.
#[tokio::test]
async fn a_bad_row_elsewhere_keeps_no_decision_from_its_card() {
    let w = world().await;
    w.settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let (card, question) = ask_on_the_board(&w, "beside-a-bad-row").await;
    let on_card = held_work(&w, "beside-on-card", "b-two", &card.id).await;
    let bad = held_work(&w, "bad-elsewhere", "b-three", &card.id).await;
    let plain = rusqlite::Connection::open(&w.work_db).expect("plain connection");
    let changed = plain
        .execute(
            "UPDATE nodes SET content = json_remove(content, '$.assignment.at') \
             WHERE node_id = ?1 AND version_end IS NULL",
            [bad.id.as_str()],
        )
        .expect("write the row");
    assert_eq!(changed, 1);

    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        vec!["orch".to_owned()],
    )
    .await
    .expect("the decision stands");
    let said = decided.queue_push_failed.expect("it says so");
    assert!(said.contains(bad.id.as_str()), "{said}");
    assert!(
        offer_of(&w, &on_card).await.is_some(),
        "the card's release ran"
    );
}

/// A push that fails after a decision lands leaves the decision standing, and
/// says so.
#[tokio::test]
async fn a_decisions_failed_push_says_so() {
    let w = world().await;
    let (_, question) = ask_on_the_board(&w, "bad-queue").await;
    w.settings
        .setting_set("board.queue", &serde_json::json!({"states": "not a list"}))
        .await
        .expect("write the row");
    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        vec!["orch".to_owned()],
    )
    .await
    .expect("the decision stands");
    assert!(decided.queue_push_failed.is_some(), "{decided:?}");
}

/// The catch-up's answer lands whatever its push does, so the push's failure is
/// said as that and never as a failure to answer.
#[tokio::test]
async fn a_catch_ups_failed_push_keeps_its_answer_and_says_so() {
    let w = world().await;
    let (_, question) = ask_on_the_board(&w, "bad-queue-later").await;
    let recorded = hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        Some(vec!["orch".to_owned()]),
    )
    .await
    .expect("recorded");
    w.settings
        .setting_set("board.queue", &serde_json::json!({"states": "not a list"}))
        .await
        .expect("write the row");
    let finished =
        hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
            .await
            .expect("the answer lands");
    assert_eq!(finished.answered, vec![question.id.clone()]);
    assert!(finished.queue_push_failed.is_some(), "{finished:?}");
    w.work
        .node(&recorded.answer_id)
        .await
        .expect("the answer stands");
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
    let other_settings = settings_at(&w.work_db.with_file_name("settings.db"), &cascade()).await;
    let other_work = WorkGraph::open_at(
        &Utf8PathBuf::from_path_buf(w.work_db.clone()).expect("utf8"),
        &cascade(),
    )
    .await
    .expect("a second handle on work.db")
    .with_board_settings(&other_settings)
    .await
    .expect("board settings");
    // The person on each host, told apart by the writer id each answer
    // stores: the answer goes to whom the recorded Approve named whichever
    // host writes it, so the id is what says which one did.
    let approver = who("developer").with_id("approve-host");
    let denier = who("developer").with_id("deny-host");
    let mut deny_wrote = 0;
    for attempt in 0..ATTEMPTS {
        let (card, question) = ask_on_the_board(&w, &format!("held{attempt}")).await;
        let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
        let approve = decide(
            &w.work,
            &w.settings,
            &question.id,
            &approver,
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
                    &denier,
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
        assert_eq!(
            on_board.to,
            vec!["approver".to_owned()],
            "to whom the recorded decision named, whoever wrote it"
        );
        if on_board.author.id() == Some("deny-host") {
            deny_wrote += 1;
        }
        eprintln!(
            "attempt {attempt}: answer written by {:?}",
            on_board.author.id()
        );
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
    assert_eq!(finished.answered, vec![question.id.clone()]);
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    let now = w.work.node(&card.id).await.expect("card");
    assert_eq!(now.column.as_deref(), Some(done.as_str()));
    assert_eq!(now.body, "Approved: 1 change applied.");
}

/// What recording a decision may take while another process holds
/// `work.db`'s write lock: well under one wait of the shipped lock policy, so
/// a record that waited on the lock is caught.
const RECORD_BOUND: std::time::Duration = std::time::Duration::from_secs(2);

/// Recording a decision touches `work.db` only to read it, so another
/// process holding its write lock under the SHIPPED policy never holds the
/// record up: `settings.db` applies it at once and the board is untouched.
/// The board write meets the lock as typed contention; once the lock goes,
/// the finisher writes the answer to whom the person picked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recording_a_decision_never_waits_on_work_db_and_the_finisher_writes_it_after() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "recorded").await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let asked = std::time::Instant::now();
    let recorded = hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Approve,
        Some(vec!["orch".to_owned()]),
    )
    .await
    .expect("recorded");
    let took = asked.elapsed();
    assert!(took < RECORD_BOUND, "the record waited {took:?} on work.db");
    assert!(recorded.own && recorded.same && recorded.decision.approved);
    assert_eq!(
        recorded.answer_id,
        w.work.answer_id_of(&question.id).await.expect("answer id")
    );
    assert_eq!(
        w.settings
            .setting_get("probe.recorded")
            .await
            .unwrap()
            .unwrap()
            .value,
        true,
        "applied at once"
    );
    assert_eq!(
        w.work.node(&card.id).await.expect("card").column,
        card.column,
        "the board is untouched"
    );
    drop(lock);

    // The same board write, under a policy short enough to outlast.
    let short = world_under(&short_wait()).await;
    let (_, short_question) = ask_on_the_board(&short, "contended").await;
    hylla_work::settings_request::record(
        &short.work,
        &short.settings,
        &short_question.id,
        &who("developer"),
        SettingsDecision::Approve,
        None,
    )
    .await
    .expect("recorded");
    let lock = hylla_test_support::lock::HeldWriteLock::take(&short.work_db);
    let refused = hylla_work::settings_request::finish_decided(
        &short.work,
        &short.settings,
        &who("developer"),
    )
    .await
    .expect_err("the board is held");
    assert!(refused.is_lock_contention(), "{refused:?}");
    lock.release();

    let finished =
        hylla_work::settings_request::finish_decided(&w.work, &w.settings, &who("developer"))
            .await
            .expect("finish");
    assert_eq!(finished.answered, vec![question.id.clone()]);
    let answer = w.work.node(&recorded.answer_id).await.expect("the answer");
    assert_eq!(
        answer.to,
        vec!["orch".to_owned()],
        "to whom the person picked"
    );
    let done = hylla_work::settings_request::decided_column(&w.settings)
        .await
        .expect("declared");
    assert_eq!(
        w.work.node(&card.id).await.expect("card").column.as_deref(),
        Some(done.as_str())
    );
}

/// Whom a recorded decision's answer goes to lives in the decision's own
/// row: handles opened afresh on the same files, as after a restart, write
/// the answer to the pick, and a decision that named no one goes to whoever
/// asked and the declared default recipients, never the asker alone. Every
/// board read before the answer lands shows the same recipients.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recorded_pick_survives_a_restart_and_no_pick_reaches_the_asker_and_the_defaults() {
    let w = world().await;
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned(), "developer".to_owned()],
        })
        .await
        .expect("declare the defaults");
    let (_, picked_q) = ask_on_the_board(&w, "picked").await;
    let (_, unpicked_q) = ask_on_the_board(&w, "unpicked").await;
    let developer = who("developer");
    let picked = hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &picked_q.id,
        &developer,
        SettingsDecision::Approve,
        Some(vec!["reviewer".to_owned()]),
    )
    .await
    .expect("recorded with a pick");
    let unpicked = hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &unpicked_q.id,
        &developer,
        SettingsDecision::Deny { comment: None },
        None,
    )
    .await
    .expect("recorded with no pick");
    let head = w.work.head().await.expect("head");
    let ahead = hylla_work::settings_request::DecisionsAhead::read(&w.work, &head, &w.settings)
        .await
        .expect("ahead");
    assert_eq!(
        ahead.on_question(&picked_q.id).expect("ahead").to,
        vec!["reviewer".to_owned()]
    );
    assert_eq!(
        ahead.on_question(&unpicked_q.id).expect("ahead").to,
        vec!["orch".to_owned(), "planner".to_owned()],
        "the asker, then the declared defaults, never the person"
    );

    // The deciding process is gone; new handles on the same files finish.
    let dir = w.work_db.parent().expect("dir").to_path_buf();
    let settings_after = settings_at(&dir.join("settings.db"), &cascade()).await;
    let after = WorkGraph::open_at(
        &Utf8PathBuf::from_path_buf(w.work_db.clone()).expect("utf8"),
        &cascade(),
    )
    .await
    .expect("reopen work.db")
    .with_board_settings(&settings_after)
    .await
    .expect("board settings");
    drop(w.work);
    let finished =
        hylla_work::settings_request::finish_decided(&after, &settings_after, &developer)
            .await
            .expect("finish after the restart");
    assert_eq!(finished.answered.len(), 2, "{finished:?}");
    assert_eq!(
        after
            .node(&picked.answer_id)
            .await
            .expect("the picked answer")
            .to,
        vec!["reviewer".to_owned()],
        "the pick outlived the process that made it"
    );
    assert_eq!(
        after
            .node(&unpicked.answer_id)
            .await
            .expect("the unpicked answer")
            .to,
        vec!["orch".to_owned(), "planner".to_owned()]
    );
}

#[tokio::test]
async fn decision_ahead_reports_corrupt_recipient_removal_history() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, NodeQuery, Scope, Snapshot};
    use hylla_work::settings_request::DecisionsAhead;

    let w = world().await;
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".into(), "builder".into()],
        })
        .await
        .expect("defaults");
    let (card, question) = ask_on_the_board(&w, "corrupt-removal").await;
    let developer = who("developer");
    let board = hylla_work::Board::new(&w.work, &w.settings);
    let both = board
        .set_recipients(&card, &developer, vec!["planner".into(), "builder".into()])
        .await
        .expect("both recipients");
    board
        .set_recipients(&both, &developer, vec!["planner".into()])
        .await
        .expect("remove builder");
    hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &developer,
        SettingsDecision::Deny { comment: None },
        None,
    )
    .await
    .expect("decision with declared recipients");
    let accepted_head = w.work.head().await.expect("accepted head");
    let accepted = DecisionsAhead::read(&w.work, &accepted_head, &w.settings)
        .await
        .expect("valid removal history");
    assert_eq!(
        accepted.on_question(&question.id).expect("decision").to,
        vec!["orch".to_owned(), "planner".to_owned()]
    );

    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let rows: Vec<_> = w
        .work
        .storage()
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            kinds: vec!["work.comment".into()],
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("history rows");
    let mut removed: Vec<_> = rows
        .into_iter()
        .filter(|row| {
            let payload: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("history content"))
                    .expect("valid history JSON");
            payload["change"]["removed"] == serde_json::json!(["builder"])
        })
        .collect();
    assert_eq!(removed.len(), 1, "one actual recipient-removal record");
    let row = removed.pop().expect("removal row");
    let corrupt_id = row.core.id.clone();
    let pin =
        Snapshot::committed(w.work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("next pin");
    raw_rows::store_next_version(&w.work_db, &corrupt_id, pin, "not a payload");
    let head = w.work.head_at(pin).await.expect("pinned raw head");
    let result = DecisionsAhead::read(&w.work, &head, &w.settings).await;
    assert!(
        matches!(&result, Err(WorkError::Corrupt { id, .. }) if *id == corrupt_id),
        "the settings-answer consumer must name the corrupt removal row: {result:?}"
    );
    let accepted_again = DecisionsAhead::read(&w.work, &accepted_head, &w.settings)
        .await
        .expect("accepted historical pin remains readable");
    assert_eq!(
        accepted_again
            .on_question(&question.id)
            .expect("decision")
            .to,
        vec!["orch".to_owned(), "planner".to_owned()]
    );
}

/// Asked about one card, the read opens no decision on another, so damage there stops
/// nothing. Asked about the damaged card it fails loud, and so does the whole read.
#[tokio::test]
async fn a_read_on_one_card_opens_no_decision_on_another() {
    use hylla_work::settings_request::{DECIDED_EVENT, DecisionsAhead, record};
    use std::collections::BTreeSet;

    let w = world().await;
    let (healthy, healthy_question) = ask_on_the_board(&w, "healthy").await;
    let (damaged, damaged_question) = ask_on_the_board(&w, "damaged").await;
    let (undecided, _) = ask_on_the_board(&w, "undecided").await;
    for question in [&healthy_question, &damaged_question] {
        record(
            &w.work,
            &w.settings,
            &question.id,
            &who("developer"),
            SettingsDecision::Deny { comment: None },
            None,
        )
        .await
        .expect("recorded");
    }
    let head = w.work.head().await.expect("head");
    let on = |card: &WorkNode| BTreeSet::from([card.id.clone()]);

    let only_healthy = DecisionsAhead::read_on_cards(&w.work, &head, &w.settings, &on(&healthy))
        .await
        .expect("a healthy decision");
    assert!(only_healthy.on_question(&healthy_question.id).is_some());
    assert!(only_healthy.on_question(&damaged_question.id).is_none());
    assert!(only_healthy.column.is_some(), "a decision is ahead");

    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            &w._dir.path().join("settings.db"),
            &format!(
                "UPDATE settings_decisions SET recipients = '[1]' WHERE request = '{}'",
                damaged_question.id
            ),
        ),
        1,
        "one decision to damage"
    );
    DecisionsAhead::read_on_cards(&w.work, &head, &w.settings, &on(&healthy))
        .await
        .expect("the damage is on another card");
    let refused = DecisionsAhead::read_on_cards(&w.work, &head, &w.settings, &on(&damaged)).await;
    assert!(
        matches!(&refused, Err(WorkError::SettingsDecision(_))),
        "{refused:?}"
    );
    let whole = DecisionsAhead::read(&w.work, &head, &w.settings).await;
    assert!(
        matches!(&whole, Err(WorkError::SettingsDecision(_))),
        "the control: the whole read opens it: {whole:?}"
    );

    let event = w
        .settings
        .vocab_event_get(DECIDED_EVENT)
        .await
        .expect("read")
        .expect("seeded");
    w.settings
        .vocab_event_declare(&event.name, &event.scope, None)
        .await
        .expect("undeclare its column");
    let nowhere = DecisionsAhead::read_on_cards(&w.work, &head, &w.settings, &on(&healthy)).await;
    assert!(
        matches!(&nowhere, Err(WorkError::NoDecidedColumn { .. })),
        "{nowhere:?}"
    );
    let no_decision = DecisionsAhead::read_on_cards(&w.work, &head, &w.settings, &on(&undecided))
        .await
        .expect("a card with no decision needs no column");
    assert!(no_decision.is_empty());
    assert!(no_decision.column.is_none());
}

/// A default removed from the card must not receive the decision's answer.
#[tokio::test]
async fn an_unpicked_decision_leaves_out_a_default_its_card_took_off() {
    let w = world().await;
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned(), "builder".to_owned()],
        })
        .await
        .expect("declare the defaults");
    let (card, question) = ask_on_the_board(&w, "off").await;
    let developer = who("developer");
    let board = hylla_work::Board::new(&w.work, &w.settings);
    let both = board
        .set_recipients(
            &w.work.node(&card.id).await.expect("card"),
            &developer,
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("both");
    board
        .set_recipients(&both, &developer, vec!["planner".to_owned()])
        .await
        .expect("builder taken off");
    let recorded = hylla_work::settings_request::record(
        &w.work,
        &w.settings,
        &question.id,
        &developer,
        SettingsDecision::Deny { comment: None },
        None,
    )
    .await
    .expect("recorded with no pick");
    let head = w.work.head().await.expect("head");
    let ahead = hylla_work::settings_request::DecisionsAhead::read(&w.work, &head, &w.settings)
        .await
        .expect("ahead");
    assert_eq!(
        ahead.on_question(&question.id).expect("ahead").to,
        vec!["orch".to_owned(), "planner".to_owned()],
        "builder hears nothing more from this card"
    );
    let scope = hylla_model::Scope::Artifact(hylla_model::ArtifactRef {
        artifact_id: "hylla.work".into(),
        branch: "main".into(),
    });
    let before = w.work.reader_payload_row_count().expect("observer");
    let removed = w
        .work
        .storage()
        .work_recipient_removals(&scope, &card.id, head.at())
        .await
        .expect("compact removal history");
    assert_eq!(removed, vec![vec!["builder".to_owned()]]);
    assert_eq!(
        w.work.reader_payload_row_count(),
        Some(before),
        "removal projection maps no discussion payloads"
    );
    let rejoined = board
        .set_recipients(
            &w.work.node(&card.id).await.expect("current card"),
            &developer,
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("builder rejoins after pin");
    let pinned = hylla_work::settings_request::DecisionsAhead::read(&w.work, &head, &w.settings)
        .await
        .expect("old pinned recipient evidence");
    assert_eq!(
        pinned
            .on_question(&question.id)
            .expect("pinned decision")
            .to,
        vec!["orch".to_owned(), "planner".to_owned()],
        "a recipient change after the head cannot change its fallback recipients"
    );
    board
        .set_recipients(&rejoined, &developer, vec!["planner".to_owned()])
        .await
        .expect("builder taken off again");
    hylla_work::settings_request::finish_decided(&w.work, &w.settings, &developer)
        .await
        .expect("finish");
    assert_eq!(
        w.work
            .node(&recorded.answer_id)
            .await
            .expect("the answer")
            .to,
        vec!["orch".to_owned(), "planner".to_owned()]
    );
}

/// `declared_recipients` leaves out exactly the names in `off`, by current
/// name, and keeps whoever asked even when they are among them.
#[tokio::test]
async fn declared_recipients_leave_out_exactly_the_names_taken_off() {
    let w = world().await;
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec![
                "planner".to_owned(),
                "builder".to_owned(),
                "reviewer".to_owned(),
            ],
        })
        .await
        .expect("declare the defaults");
    let declared = |asker: Option<&'static str>, off: Vec<&'static str>| {
        let settings = w.settings.clone();
        async move {
            let off: Vec<String> = off.into_iter().map(str::to_owned).collect();
            hylla_work::settings_request::declared_recipients(&settings, "developer", asker, &off)
                .await
                .expect("declared")
        }
    };
    assert_eq!(
        declared(None, vec![]).await,
        ["planner", "builder", "reviewer"]
    );
    assert_eq!(
        declared(None, vec!["builder"]).await,
        ["planner", "reviewer"]
    );
    assert_eq!(
        declared(Some("builder"), vec!["builder"]).await,
        ["builder", "planner", "reviewer"],
        "whoever asked is answered, though the card took them off as a default"
    );
}

/// A board read answers at once even while another process holds `work.db`'s
/// write lock and a write on the same handle waits it out.
const READ_AT_ONCE: std::time::Duration = std::time::Duration::from_millis(200);

/// Starts a card write on `w`'s own handle that must wait on a held lock, and
/// returns once it is waiting.
async fn queue_a_write(w: &World, key: &str) -> tokio::task::JoinHandle<()> {
    let work = std::sync::Arc::clone(&w.work);
    let key = key.to_owned();
    let write = tokio::spawn(async move {
        work.create_card(
            NewCard {
                key,
                author: who("orch"),
                title: "Queued".to_owned(),
                column: "waiting".to_owned(),
                body: "waits on the lock".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["waiting"]).expect("columns"),
        )
        .await
        .expect("the queued write lands once the lock goes");
    });
    // Inside the declared wait by now: it is seconds long, this is not.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        !write.is_finished(),
        "the write must be waiting on the lock"
    );
    write
}

/// While another process holds `work.db`'s write lock and a write on the
/// same handle waits on it, every board read answers at once: reads have a
/// connection of their own, which the rival's write lock does not stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_board_read_answers_at_once_while_a_write_on_the_same_handle_waits_on_a_held_lock() {
    let w = world().await;
    let (card, question) = ask_on_the_board(&w, "reads").await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let write = queue_a_write(&w, "queued").await;

    for _ in 0..3 {
        let asked = std::time::Instant::now();
        let head = w.work.head().await.expect("head");
        let node = w.work.node(&card.id).await.expect("card");
        let edges = w.work.edges_from(&question.id).await.expect("edges");
        let took = asked.elapsed();
        assert!(
            took < READ_AT_ONCE,
            "board reads took {took:?} behind a write waiting on the lock"
        );
        assert!(head.node(&card.id).is_ok());
        assert_eq!(node.id, card.id);
        assert!(!edges.is_empty());
        eprintln!("board reads under the held lock: {took:?}");
    }
    assert!(!write.is_finished(), "the reads did not wait the write out");
    lock.release();
    write.await.expect("the queued write");
}

/// Another process holds `work.db` longer than the declared backoffs add up
/// to, yet within the declared wait: a board write waits the lock out and
/// lands, since each retry first waits for the lock as declared.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_board_write_waits_out_a_lock_held_longer_than_its_backoffs() {
    const HELD: std::time::Duration = std::time::Duration::from_millis(1500);
    let w = world().await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let write = queue_a_write(&w, "outlasts-backoffs").await;
    tokio::time::sleep(HELD).await;
    assert!(
        !write.is_finished(),
        "the write gave up before the lock was let go"
    );
    lock.release();
    write.await.expect("the write lands once the lock goes");
}

/// The person's Approve is recorded in settings.db promptly while another
/// process holds `work.db` and a write on the same handle waits on it: the
/// board reads a decision makes first do not wait behind that write.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approve_reaches_settings_db_promptly_while_work_db_is_held() {
    const PROMPTLY: std::time::Duration = std::time::Duration::from_secs(2);
    let w = world().await;
    let (_card, question) = ask_on_the_board(&w, "prompt").await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let write = queue_a_write(&w, "queued-before").await;

    let asked = std::time::Instant::now();
    let decision = {
        let (work, settings, id) = (
            std::sync::Arc::clone(&w.work),
            w.settings.clone(),
            question.id.clone(),
        );
        tokio::spawn(async move {
            decide(
                &work,
                &settings,
                &id,
                &who("developer"),
                SettingsDecision::Approve,
                vec!["orch".to_owned()],
            )
            .await
        })
    };
    while w
        .settings
        .settings_request_decision(question.id.as_str())
        .await
        .expect("read")
        .is_none()
    {
        assert!(
            asked.elapsed() < PROMPTLY,
            "the Approve was not recorded in {PROMPTLY:?} while work.db was held"
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    eprintln!(
        "Approve recorded in settings.db {:?} after it was sent, under the held lock",
        asked.elapsed()
    );
    assert!(
        !decision.is_finished(),
        "its answer still waits on the lock"
    );
    lock.release();
    write.await.expect("the queued write");
    let decided = decision
        .await
        .expect("join")
        .expect("the Approve gets its Ok");
    assert!(decided.decision.approved);
}

/// Eight Approves race on one request while `work.db` is held, so every one
/// finds the decision recorded before any answer can land. `Ok` goes to the
/// call settings.db recorded and to the call that wrote the answer, which
/// may be the same call: one or two. Every other call decided the same and
/// wrote nothing, so it is told the request was already answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn under_a_held_lock_eight_same_approves_get_one_or_two_ok() {
    let w = world().await;
    let (_card, question) = ask_on_the_board(&w, "same").await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let developer = who("developer");
    let calls = futures::future::join_all((0..8).map(|_| {
        decide(
            &w.work,
            &w.settings,
            &question.id,
            &developer,
            SettingsDecision::Approve,
            vec!["orch".to_owned()],
        )
    }));
    let release = async {
        // Every call has recorded or read the decision and waits on the lock.
        while w
            .settings
            .settings_request_decision(question.id.as_str())
            .await
            .expect("read")
            .is_none()
        {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        lock.release();
    };
    let (results, ()) = futures::join!(calls, release);
    let ok = results.iter().filter(|r| r.is_ok()).count();
    let lost = results
        .iter()
        .filter(|r| matches!(r, Err(WorkError::AlreadyAnswered { .. })))
        .count();
    assert!((1..=2).contains(&ok), "one or two Ok: {results:?}");
    assert_eq!(ok + lost, 8, "{results:?}");
    let answers = w
        .work
        .nodes_of(hylla_work::WorkNodeKind::Answer)
        .await
        .expect("answers");
    assert_eq!(answers.len(), 1, "one answer: {answers:?}");
}

/// Eight Approves on one request while `work.db` stays held past the
/// declared wait: none can write the answer, so the decision is the only
/// thing that makes a call's own, and exactly one call, the one settings.db
/// recorded, is told the decision is its own. The rest decided the same but
/// wrote nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn when_the_board_stays_held_only_the_recorded_call_is_told_the_decision_is_its_own() {
    let w = world_under(&short_wait()).await;
    let (_card, question) = ask_on_the_board(&w, "held-same").await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&w.work_db);
    let developer = who("developer");
    let results = futures::future::join_all((0..8).map(|_| {
        decide(
            &w.work,
            &w.settings,
            &question.id,
            &developer,
            SettingsDecision::Approve,
            vec!["orch".to_owned()],
        )
    }))
    .await;
    lock.release();
    let mut yours = 0;
    for r in &results {
        match r {
            Err(WorkError::DecidedBoardBehind {
                approved: true,
                yours: mine,
                ..
            }) => yours += usize::from(*mine),
            Err(WorkError::AlreadyAnswered { .. }) => {}
            other => panic!("the board was held throughout: {other:?}"),
        }
    }
    assert_eq!(yours, 1, "only the recorded call: {results:?}");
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
