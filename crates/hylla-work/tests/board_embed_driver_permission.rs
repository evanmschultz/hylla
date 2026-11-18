//! The board embedding driver's last permission read: what changes between
//! the page read and a request to the model, or between a refused batch and
//! its single retries, keeps the text here. Each case has a twin where the
//! same setup without the change sends.

#[path = "support/board_embed_rig.rs"]
mod rig;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use hylla_board_embed::{
    Declared, Model, ModelFailure, PieceNow, Pieces, PortError, Prepared, TextResult, Turn, Worker,
};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::{BoardSearchSettings, SettingsChangeSet, SettingsDecision};
use hylla_test_support::fixture_server::{EmbeddingsCall, EmbeddingsReply};
use hylla_work::board_embed::{BoardModel, BoardPieces, BoardStore, BoardTimer, DeclaredEmbedders};
use hylla_work::settings_request::DECIDED_EVENT;
use hylla_work::{AskedChange, NewQuestion, WorkLimits, WorkNode, WorkNodeKind};
use rig::{Rig, bytes_of, limits, orch, search_row, until_idle, vector_of, worker_config};

const TEXT: &str = "t\n\nwords";

/// What changes under the turn.
#[derive(Clone)]
enum Change {
    Nothing,
    /// Board embedding turned off.
    Off,
    /// Another declared model of the same width.
    Model(&'static str),
    /// The person approves a settings request, recorded in `settings.db`
    /// alone, so the card's move is decided and not yet written.
    Decide {
        question: NodeId,
        changes: SettingsChangeSet,
    },
}

async fn apply(rig: &Rig, change: &Change) {
    match change {
        Change::Nothing => {}
        Change::Off => rig
            .settings
            .board_search_set(&BoardSearchSettings {
                embeddings: false,
                ..search_row("embed_a", true)
            })
            .await
            .expect("embedding off"),
        Change::Model(algo) => rig
            .settings
            .board_search_set(&search_row(algo, true))
            .await
            .expect("another model"),
        Change::Decide { question, changes } => {
            rig.settings
                .settings_request_decide(question.as_str(), SettingsDecision::Approve, changes)
                .await
                .expect("decision recorded");
        }
    }
}

/// Makes the change on the second revision read: the first is the page
/// read's, the second the check right before the send.
struct BeforeTheSend<P> {
    inner: P,
    rig: Arc<Rig>,
    change: Change,
    reads: AtomicUsize,
}

#[async_trait]
impl<P: Pieces> Pieces for BeforeTheSend<P> {
    async fn declared(&self) -> Result<Declared, PortError> {
        self.inner.declared().await
    }

    async fn revision(&self) -> Result<u64, PortError> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 1 {
            apply(&self.rig, &self.change).await;
        }
        self.inner.revision().await
    }

    async fn read(&self, node_id: &NodeId, version: Snapshot) -> Result<PieceNow, PortError> {
        self.inner.read(node_id, version).await
    }
}

/// Makes the change once the first request, the batch, has been answered.
struct AfterTheBatch<M> {
    inner: M,
    rig: Arc<Rig>,
    change: Change,
    calls: AtomicUsize,
}

#[async_trait]
impl<M: Model> Model for AfterTheBatch<M> {
    async fn prepare(&self, generation: &str) -> Result<Prepared, PortError> {
        self.inner.prepare(generation).await
    }

    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
    ) -> Result<Vec<TextResult>, ModelFailure> {
        let answer = self.inner.embed(generation, texts, timeout_ms).await;
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            apply(&self.rig, &self.change).await;
        }
        answer
    }
}

type RealModel = BoardModel<DeclaredEmbedders>;
type RacedPieces = Worker<BoardStore, BeforeTheSend<BoardPieces>, RealModel, BoardTimer>;
type RacedBatch = Worker<BoardStore, BoardPieces, AfterTheBatch<RealModel>, BoardTimer>;

/// Runs turns up to and with the first one that reached the send.
async fn to_the_send<S, P, M, T>(worker: &mut Worker<S, P, M, T>) -> Vec<Turn>
where
    S: hylla_board_embed::Store,
    P: Pieces,
    M: Model,
    T: hylla_board_embed::Timer,
{
    let mut turns = Vec::new();
    for _ in 0..10 {
        let turn = worker.turn().await;
        let sent = matches!(turn, Turn::NothingSent { .. } | Turn::Published { .. });
        turns.push(turn);
        if sent {
            return turns;
        }
    }
    panic!("no turn reached the send: {turns:?}");
}

fn untried(rig: &Rig, id: &NodeId) {
    assert_eq!(rig.open_vectors(id), 0);
    let row = rig.queue_row(id).expect("still queued");
    assert_eq!((row.state.as_str(), row.tries), ("waiting", 0), "{row:?}");
}

fn models(rig: &Rig) -> Vec<String> {
    let calls = rig.calls.lock().expect("log");
    calls.iter().map(|call| call.model.clone()).collect()
}

/// One card in `todo`, and a worker whose last check before the send sees
/// `change` made.
async fn changed_before_the_send(change: Change) -> (Arc<Rig>, NodeId, RacedPieces) {
    let rig = Arc::new(Rig::plain(true).await);
    let card = rig.card("c", "todo", "t", "words").await;
    let ports = rig.ports();
    let pieces = BeforeTheSend {
        inner: ports.pieces,
        rig: Arc::clone(&rig),
        change,
        reads: AtomicUsize::new(0),
    };
    let worker = Worker::new(
        ports.store,
        pieces,
        ports.model,
        ports.timer,
        worker_config(),
        "owner-a",
    );
    (rig, card.id, worker)
}

#[tokio::test]
async fn embedding_turned_off_before_the_last_check_sends_nothing() {
    let (rig, card, mut worker) = changed_before_the_send(Change::Off).await;

    let turns = to_the_send(&mut worker).await;

    assert_eq!(
        rig.requests(),
        0,
        "no request reached the provider: {turns:?}"
    );
    assert_eq!(turns.last(), Some(&Turn::NothingSent { held: 1, gone: 0 }));
    untried(&rig, &card);
    assert_eq!(worker.turn().await, Turn::Off);
    assert_eq!(rig.requests(), 0);

    let (rig, card, mut worker) = changed_before_the_send(Change::Nothing).await;
    to_the_send(&mut worker).await;
    assert_eq!(rig.sent(), vec![TEXT.to_owned()], "the twin sends its text");
    assert_eq!(rig.open_vectors(&card), 1);
}

#[tokio::test]
async fn a_model_changed_before_the_last_check_sends_nothing_then_the_new_model_embeds() {
    let (rig, card, mut worker) = changed_before_the_send(Change::Model("embed_b")).await;

    let turns = to_the_send(&mut worker).await;

    assert_eq!(rig.requests(), 0, "neither model was asked: {turns:?}");
    assert_eq!(turns.last(), Some(&Turn::NothingSent { held: 1, gone: 0 }));
    untried(&rig, &card);
    // A held piece waits out the hold before it is read again.
    rig.advance(limits().held_wait_ms);
    until_idle(&mut worker).await;
    assert_eq!(rig.sent(), vec![TEXT.to_owned()]);
    assert_eq!(models(&rig), vec!["fixture-b".to_owned()]);
    assert_eq!(
        rig.open_vector_bytes(),
        vec![(
            card.as_str().to_owned(),
            bytes_of(&vector_of("fixture-b", TEXT))
        )]
    );
}

/// Refuses any request of more than one text, so a batch goes one by one.
fn refuses_batches(call: &EmbeddingsCall) -> EmbeddingsReply {
    if call.inputs.len() > 1 {
        EmbeddingsReply::Status(400, r#"{"error":{"message":"one at a time"}}"#.to_owned())
    } else {
        rig::vectors(call)
    }
}

/// Two cards in `todo`, a provider that refuses their batch, and a worker
/// that sees `change` made once the batch is answered.
async fn changed_after_the_batch(change: Change) -> (Arc<Rig>, [WorkNode; 2], RacedBatch) {
    let rig = Arc::new(Rig::answering("embed_a", true, Box::new(refuses_batches)).await);
    let first = rig.card("a", "todo", "a", "one").await;
    let second = rig.card("b", "todo", "b", "two").await;
    let ports = rig.ports();
    let model = AfterTheBatch {
        inner: ports.model,
        rig: Arc::clone(&rig),
        change,
        calls: AtomicUsize::new(0),
    };
    let worker = Worker::new(
        ports.store,
        ports.pieces,
        model,
        ports.timer,
        worker_config(),
        "owner-a",
    );
    (rig, [first, second], worker)
}

#[tokio::test]
async fn embedding_turned_off_after_a_refused_batch_sends_no_single_retry() {
    let (rig, cards, mut worker) = changed_after_the_batch(Change::Off).await;

    let turns = to_the_send(&mut worker).await;

    assert_eq!(rig.requests(), 1, "only the refused batch: {turns:?}");
    for card in &cards {
        untried(&rig, &card.id);
    }
    assert_eq!(worker.turn().await, Turn::Off);
    assert_eq!(rig.requests(), 1);
}

#[tokio::test]
async fn a_model_changed_after_a_refused_batch_sends_no_single_retry_then_the_new_one_embeds() {
    let (rig, cards, mut worker) = changed_after_the_batch(Change::Model("embed_b")).await;

    let turns = to_the_send(&mut worker).await;

    assert_eq!(rig.requests(), 1, "only the refused batch: {turns:?}");
    for card in &cards {
        untried(&rig, &card.id);
    }
    rig.advance(limits().held_wait_ms);
    until_idle(&mut worker).await;
    let models = models(&rig);
    assert_eq!(models[0], "fixture-a", "the refused batch");
    assert!(
        models[1..].iter().all(|m| m == "fixture-b"),
        "no request to the old model after the change: {models:?}"
    );
    for card in &cards {
        let text = format!("{}\n\n{}", card.title.as_deref().expect("title"), card.body);
        assert!(
            rig.open_vector_bytes().contains(&(
                card.id.as_str().to_owned(),
                bytes_of(&vector_of("fixture-b", &text))
            )),
            "{} holds the new model's vector",
            card.id
        );
    }
}

#[tokio::test]
async fn without_a_change_a_refused_batch_retries_each_piece_once() {
    let (rig, cards, mut worker) = changed_after_the_batch(Change::Nothing).await;

    to_the_send(&mut worker).await;

    let sent = rig.sent();
    assert_eq!(rig.requests(), 3, "the batch, then each piece: {sent:?}");
    assert_eq!(sent[2..], ["a\n\none".to_owned(), "b\n\ntwo".to_owned()]);
    for card in &cards {
        assert_eq!(rig.open_vectors(&card.id), 1);
    }
}

/// A settings request on `card`, not decided.
async fn request_on(rig: &Rig, card: &NodeId) -> (WorkNode, SettingsChangeSet) {
    let copy = rig.settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.board_embed", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let limits = WorkLimits::resolve(&rig.host).expect("limits");
    let question = rig
        .work
        .ask_settings(
            card,
            NewQuestion {
                key: "c-q".to_owned(),
                author: orch(),
                title: "Approve changing Probe?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits,
        )
        .await
        .expect("ask");
    (question, changes)
}

/// A decided request's card goes to `column`.
async fn decided_into(rig: &Rig, column: &str) {
    let event = rig
        .settings
        .vocab_event_get(DECIDED_EVENT)
        .await
        .expect("read")
        .expect("seeded");
    rig.settings
        .vocab_event_declare(&event.name, &event.scope, Some(column))
        .await
        .expect("declare its column");
}

/// A card in `todo` whose settings request is decided, not yet written,
/// and whose decided column is `into`.
async fn decided_ahead(into: &str) -> (Rig, NodeId, NodeId) {
    let rig = Rig::plain(true).await;
    let card = rig.card("c", "todo", "t", "words").await;
    let (question, changes) = request_on(&rig, &card.id).await;
    decided_into(&rig, into).await;
    apply(
        &rig,
        &Change::Decide {
            question: question.id.clone(),
            changes,
        },
    )
    .await;
    (rig, card.id, question.id)
}

#[tokio::test]
async fn a_card_decided_into_a_private_column_is_held_before_the_move_is_written() {
    let (rig, card, question) = decided_ahead("secret").await;
    let (mut worker, _) = rig.worker();

    let turns = until_idle(&mut worker).await;

    assert_eq!(rig.requests(), 0, "nothing reached the provider: {turns:?}");
    untried(&rig, &card);
    untried(&rig, &question);
    assert_eq!(
        rig.work.node(&card).await.expect("card").column.as_deref(),
        Some("todo"),
        "the move is still unwritten"
    );

    let (rig, card, _) = decided_ahead("doing").await;
    let (mut worker, _) = rig.worker();
    until_idle(&mut worker).await;
    let sent = rig.sent();
    assert_eq!(
        sent.iter().filter(|text| *text == TEXT).count(),
        1,
        "the twin decided into a public column sends the card: {sent:?}"
    );
    assert_eq!(rig.open_vectors(&card), 1);
}

#[tokio::test]
async fn a_decision_into_a_private_column_recorded_before_the_last_check_sends_nothing() {
    let rig = Arc::new(Rig::plain(true).await);
    let card = rig.card("c", "todo", "t", "words").await;
    let (question, changes) = request_on(&rig, &card.id).await;
    decided_into(&rig, "secret").await;
    let ports = rig.ports();
    let pieces = BeforeTheSend {
        inner: ports.pieces,
        rig: Arc::clone(&rig),
        change: Change::Decide {
            question: question.id.clone(),
            changes,
        },
        reads: AtomicUsize::new(0),
    };
    let mut worker = Worker::new(
        ports.store,
        pieces,
        ports.model,
        ports.timer,
        worker_config(),
        "owner-a",
    );

    let turns = to_the_send(&mut worker).await;

    assert_eq!(rig.requests(), 0, "nothing reached the provider: {turns:?}");
    assert_eq!(turns.last(), Some(&Turn::NothingSent { held: 2, gone: 0 }));
    untried(&rig, &card.id);
    untried(&rig, &question.id);
}

#[tokio::test]
async fn a_question_an_answer_and_an_outcome_under_a_private_card_are_never_sent() {
    let rig = Rig::plain(true).await;
    let mut held = Vec::new();
    let mut open = Vec::new();
    for (key, column, list) in [("hid", "secret", &mut held), ("open", "todo", &mut open)] {
        let card = rig.card(key, column, key, "card").await;
        let question = rig
            .question(&format!("{key}-q"), &card.id, "why", key)
            .await;
        let answer = rig
            .work
            .answer(&question, orch(), &format!("because {key}"))
            .await
            .expect("answer");
        let outcome = rig
            .entry(
                WorkNodeKind::Outcome,
                &format!("{key}-o"),
                &card.id,
                &format!("{key} shipped"),
            )
            .await;
        list.extend([question, answer, outcome]);
    }
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    let sent = rig.sent();
    for (node, text) in held
        .iter()
        .zip(["why\n\nhid", "because hid", "hid shipped"])
    {
        assert!(
            !sent.contains(&text.to_owned()),
            "{:?} sent: {sent:?}",
            node.kind
        );
        untried(&rig, &node.id);
    }
    for (node, text) in open
        .iter()
        .zip(["why\n\nopen", "because open", "open shipped"])
    {
        assert!(sent.contains(&text.to_owned()), "{:?}: {sent:?}", node.kind);
        assert_eq!(rig.open_vectors(&node.id), 1, "{:?}", node.kind);
    }
}

/// An entry of `kind` on a run's step whose column is `column`, with the
/// worker run until idle.
async fn on_a_step(kind: WorkNodeKind, column: &str) -> (Rig, WorkNode) {
    let rig = Rig::plain(true).await;
    let step = rig.step("run1", column).await;
    let entry = rig.entry(kind, "run1-e", &step.id, "step words").await;
    let (mut worker, _) = rig.worker();
    until_idle(&mut worker).await;
    (rig, entry)
}

#[tokio::test]
async fn a_comment_on_a_step_in_a_private_column_is_never_sent() {
    let (rig, comment) = on_a_step(WorkNodeKind::Comment, "secret").await;

    assert_eq!(rig.requests(), 0, "sent: {:?}", rig.sent());
    untried(&rig, &comment.id);
}

#[tokio::test]
async fn a_question_on_a_step_in_a_private_column_is_never_sent() {
    let (rig, question) = on_a_step(WorkNodeKind::Question, "secret").await;

    assert_eq!(rig.requests(), 0, "sent: {:?}", rig.sent());
    untried(&rig, &question.id);
}

#[tokio::test]
async fn a_comment_on_a_step_in_an_undeclared_column_is_never_sent() {
    // Settings ship `running` declared; no one declares `nowhere`.
    let (rig, comment) = on_a_step(WorkNodeKind::Comment, "nowhere").await;

    assert_eq!(rig.requests(), 0, "sent: {:?}", rig.sent());
    untried(&rig, &comment.id);
}

#[tokio::test]
async fn a_comment_on_a_step_in_a_public_column_is_sent_once() {
    let (rig, comment) = on_a_step(WorkNodeKind::Comment, "todo").await;

    assert_eq!(rig.sent(), vec!["step words".to_owned()]);
    assert_eq!(rig.open_vectors(&comment.id), 1);
}

#[tokio::test]
async fn a_comment_on_a_card_with_no_column_that_is_no_step_is_never_sent() {
    let rig = Rig::plain(true).await;
    // Its body names a public column; only a step's body is its column.
    let card = rig.bare(WorkNodeKind::Card, "loose", "todo", &[]).await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "loose-c", &card.id, "loose words")
        .await;
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    assert_eq!(rig.requests(), 0, "sent: {:?}", rig.sent());
    untried(&rig, &comment.id);
}
