//! The person's side of a settings request, as the desktop and the phone take
//! it: the answer runner both call, over the serve's own data root.
//!
//! A settings tool call over MCP answers `waiting_for_approval` and changes
//! nothing; these helpers read that answer and approve or deny it the way the
//! app does, so a test can go on to observe the change landing.

// Each test binary compiles this module on its own, so a helper only some of
// them need is genuinely dead in the others.
#![allow(dead_code)]

use std::path::Path;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_fe_api::card_answer::{CardAnswerError, CardAnswerRunner};
use hylla_fe_api::{CardAnswerOutcome, CardAnswerRequest, CardDecision};
use hylla_settings::SettingsDb;
use hylla_work::Author;
use serde_json::Value;

/// What a settings call answered while it waits for the person.
#[derive(Debug, Clone)]
pub struct Waiting {
    /// The whole answer.
    pub body: Value,
    /// The request card's node id, as the app names it.
    pub card: String,
    /// The question that asks.
    pub question: String,
}

/// The waiting answer a `tools/call` response carries, or a panic naming
/// what came back instead.
pub fn waiting(response: &Value) -> Waiting {
    let result = &response["result"];
    assert_eq!(
        result["isError"],
        Value::Bool(true),
        "a settings call must wait: {response}"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text in {response}"));
    let body: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert_eq!(body["status"], "waiting_for_approval", "{body}");
    assert_eq!(body["applied"], Value::Bool(false), "{body}");
    Waiting {
        card: body["card_node_id"]
            .as_str()
            .expect("card_node_id")
            .to_owned(),
        question: body["question_id"]
            .as_str()
            .expect("question_id")
            .to_owned(),
        body,
    }
}

/// The answer runner the desktop hosts, over the root `data_dir`: its stores
/// opened as the app opens them, under [`rows_cascade`].
pub async fn runner(data_dir: &Path) -> CardAnswerRunner {
    runner_under(data_dir, None).await
}

/// [`runner`], with `last` declared over everything else the app declares.
pub async fn runner_under(data_dir: &Path, last: Option<Layer>) -> CardAnswerRunner {
    let data_dir_layer = || {
        Layer::defaults(&format!(
            "data_dir = {:?}\n",
            data_dir.to_str().expect("utf8 data dir")
        ))
        .expect("data dir layer")
    };
    let mut bootstrap = Cascade::new();
    bootstrap.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    bootstrap.push(data_dir_layer());
    let dirs = resolve_data_dirs(&bootstrap, None).expect("resolve data dirs");
    // As the desktop opens it: the serve may hold the file mid-write.
    let declared =
        hylla_config::resolve_storage_write_contention(&bootstrap).expect("write contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = SettingsDb::open_with_lock_budget(&dirs.settings_db.path, budget)
        .await
        .expect("open settings.db");
    let mut cascade = rows_cascade(data_dir, &settings).await;
    if let Some(last) = last {
        cascade.push(last);
    }
    let audit = AuditDb::open(
        &dirs.audit_db().path,
        hylla_settings::declared_lock_policy(&bootstrap).expect("lock policy"),
    )
    .await
    .expect("open audit.db");
    CardAnswerRunner::open(
        settings,
        audit,
        dirs,
        cascade,
        Author::new("developer").expect("author"),
        hylla_fe_api::GateProgram::new(env!("CARGO_BIN_EXE_hylla")).expect("absolute"),
    )
    .await
    .expect("open the desktop's answer runner")
}

/// Shipped definitions, then the rows `settings` declares, at `data_dir`, so
/// an approved setting is made ready, and searched, under the model
/// declarations those rows make. It is the desktop's layer order less its
/// environment layer, written here because the desktop's own startup cascade
/// lives in the app crate, which this package cannot call; what the desktop's
/// cascade itself reads is proven by the app crate's own tests.
pub async fn rows_cascade(data_dir: &Path, settings: &SettingsDb) -> Cascade {
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
    cascade.push(settings.declared_layer().await.expect("declared rows"));
    cascade.push(
        Layer::defaults(&format!(
            "data_dir = {:?}\n",
            data_dir.to_str().expect("utf8 data dir")
        ))
        .expect("data dir layer"),
    );
    cascade
}

/// The person's `decision` on `waiting`, with `text` their words.
pub async fn decide(
    data_dir: &Path,
    waiting: &Waiting,
    decision: CardDecision,
    text: &str,
) -> Result<CardAnswerOutcome, CardAnswerError> {
    runner(data_dir)
        .await
        .answer_request(CardAnswerRequest {
            card_id: waiting.card.clone(),
            question_id: waiting.question.clone(),
            text: text.to_owned(),
            to: None,
            attachments: Vec::new(),
            decision: Some(decision),
            links: Vec::new(),
        })
        .await
}

/// Approves the request `response` carries and returns what the call itself
/// answered against the copy, which is now what it did.
pub async fn approve_async(data_dir: &Path, response: &Value) -> Value {
    let waiting = waiting(response);
    decide(data_dir, &waiting, CardDecision::Approve, "")
        .await
        .unwrap_or_else(|e| panic!("approve {}: {e}", waiting.body));
    waiting.body["once_approved"][0].clone()
}

/// [`approve_async`] for a test with no runtime of its own.
pub fn approve(data_dir: &Path, response: &Value) -> Value {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(approve_async(data_dir, response))
}
