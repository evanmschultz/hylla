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
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
}

async fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph");
    let settings = SettingsDb::open(
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path"),
    )
    .await
    .expect("open settings");
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    World {
        _dir: dir,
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
/// and applies nothing a second time.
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
    let decided = decide(
        &w.work,
        &w.settings,
        &question.id,
        &who("developer"),
        SettingsDecision::Deny { comment: None },
        Vec::new(),
    )
    .await
    .expect("finish");
    assert_eq!(decided.answer.body, decision_words(&recorded, &[]));
    assert!(decided.decision.approved, "the recorded decision stands");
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
