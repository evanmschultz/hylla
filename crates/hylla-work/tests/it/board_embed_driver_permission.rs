//! The board embedding driver's last permission read: what changes between
//! the page read and a request to the model, or between a refused batch and
//! its single retries, keeps the text here. Each case has a twin where the
//! same setup without the change sends.

use crate::board_embed_rig as rig;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use hylla_board_embed::{
    Declared, Model, ModelFailure, PieceNow, Pieces, PortError, Prepared, TextResult, Turn, Worker,
};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::{BoardSearchSettings, SettingsChangeSet, SettingsDecision};
use hylla_storage_sqlite::BOARD_EMBED_PARKED_MS;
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

    async fn parked_lifted(&self) -> Result<bool, PortError> {
        self.inner.parked_lifted().await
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
        admission: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<TextResult>, ModelFailure> {
        let answer = self
            .inner
            .embed(generation, texts, timeout_ms, admission)
            .await;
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

/// The transport refuses the second singleton before dispatch.
struct RefuseSecondSingle<M>(M);

#[async_trait]
impl<M: Model> Model for RefuseSecondSingle<M> {
    async fn prepare(&self, generation: &str) -> Result<Prepared, PortError> {
        self.0.prepare(generation).await
    }

    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
        admission: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<TextResult>, ModelFailure> {
        if texts.len() == 1 && texts[0] == "b\n\ntwo" {
            return Err(ModelFailure::NotSent);
        }
        self.0.embed(generation, texts, timeout_ms, admission).await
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

/// A card in the private column with one comment, and a worker run until
/// idle over them, which sends nothing.
async fn a_private_card_with_a_comment(embed_comments: bool) -> (Rig, WorkNode, WorkNode) {
    let rig = Rig::plain(embed_comments).await;
    let card = rig.card("c", "secret", "a card", "text").await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "c-c", &card.id, "a remark")
        .await;
    let (mut worker, _) = rig.worker();
    let turns = until_idle(&mut worker).await;
    assert_eq!(rig.requests(), 0, "both are held: {turns:?}");
    untried(&rig, &card.id);
    untried(&rig, &comment.id);
    (rig, card, comment)
}

/// After the hold has run out, a worker that knows nothing of the first one,
/// as after a restart or a lease handover, publishes the moved card and its
/// comment.
async fn a_fresh_worker_publishes(rig: &Rig, card: &WorkNode, comment: &WorkNode) {
    rig.advance(limits().held_wait_ms);
    let (mut fresh, _) = rig.worker();
    let turns = until_idle(&mut fresh).await;
    let sent = rig.sent();
    assert!(
        sent.contains(&"a card\n\ntext".to_owned()),
        "{sent:?} {turns:?}"
    );
    assert!(sent.contains(&"a remark".to_owned()), "{sent:?} {turns:?}");
    let moved = rig.work.node(&card.id).await.expect("card");
    assert_eq!(rig.open_vectors(&moved.id), 1, "the card is published");
    assert_eq!(rig.open_vectors(&comment.id), 1, "the comment is published");
    assert_eq!(rig.queue_row(&comment.id), None, "settled");
}

mod real_wait {
    use super::*;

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

    #[tokio::test]
    async fn refusal_after_one_singleton_keeps_its_answer_and_leaves_the_other_untried() {
        let rig = Rig::answering("embed_a", true, Box::new(refuses_batches)).await;
        let a = rig.card("a", "todo", "a", "one").await;
        let b = rig.card("b", "todo", "b", "two").await;
        let ports = rig.ports();
        let mut worker = Worker::new(
            ports.store,
            ports.pieces,
            RefuseSecondSingle(ports.model),
            ports.timer,
            worker_config(),
            "owner-a",
        );
        for _ in 0..10 {
            if worker.turn().await == Turn::PolicyMoving {
                break;
            }
        }
        assert_eq!(rig.sent(), ["a\n\none", "b\n\ntwo", "a\n\none"]);
        assert_eq!(rig.open_vectors(&a.id), 1);
        assert_eq!(rig.queue_row(&a.id), None);
        untried(&rig, &b.id);
    }

    /// The first partition succeeds. The second is refused. Turning embedding
    /// off before publication must withdraw the earlier answer.
    #[tokio::test]
    async fn partial_partition_publishes_only_still_allowed_answers() {
        for change in [Change::Nothing, Change::Off] {
            let rig = Arc::new(
                Rig::answering(
                    "embed_single",
                    false,
                    Box::new(|call| {
                        if call.inputs.iter().any(|text| text == "b\n\ntwo") {
                            EmbeddingsReply::Status(429, "rate limited".into())
                        } else {
                            rig::vectors(call)
                        }
                    }),
                )
                .await,
            );
            let a = rig.card("a", "todo", "a", "one").await;
            let b = rig.card("b", "todo", "b", "two").await;
            let allowed = matches!(change, Change::Nothing);
            let ports = rig.ports();
            let model = AfterTheBatch {
                inner: ports.model,
                rig: Arc::clone(&rig),
                change,
                calls: AtomicUsize::new(0),
            };
            let mut worker = Worker::new(
                ports.store,
                ports.pieces,
                model,
                ports.timer,
                worker_config(),
                "owner-a",
            );
            for _ in 0..10 {
                let turn = worker.turn().await;
                if matches!(turn, Turn::Paused { .. }) {
                    break;
                }
            }
            assert_eq!(rig.sent(), ["a\n\none", "b\n\ntwo"]);
            untried(&rig, &b.id);
            if allowed {
                assert_eq!(rig.open_vectors(&a.id), 1);
                assert_eq!(rig.queue_row(&a.id), None);
            } else {
                untried(&rig, &a.id);
            }
        }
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

    #[tokio::test]
    async fn a_comment_on_a_step_in_a_public_column_is_sent_once() {
        let (rig, comment) = on_a_step(WorkNodeKind::Comment, "todo").await;

        assert_eq!(rig.sent(), vec!["step words".to_owned()]);
        assert_eq!(rig.open_vectors(&comment.id), 1);
    }

    #[tokio::test]
    async fn comments_off_are_parked_and_embedded_once_the_switch_turns_on() {
        let rig = Rig::plain(false).await;
        let card = rig.card("c", "todo", "a card", "text").await;
        let comment = rig
            .entry(WorkNodeKind::Comment, "c-c", &card.id, "a remark")
            .await;
        let (mut worker, _) = rig.worker();

        until_idle(&mut worker).await;

        let row = rig.queue_row(&comment.id).expect("parked");
        assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));
        assert_eq!(row.next_try_ms, Some(BOARD_EMBED_PARKED_MS));
        let requests = rig.requests();
        rig.advance(limits().held_wait_ms);
        until_idle(&mut worker).await;
        assert_eq!(
            rig.requests(),
            requests,
            "a parked comment is not read again"
        );

        rig.settings
            .board_search_set(&search_row("embed_a", true))
            .await
            .expect("comments on");
        until_idle(&mut worker).await;

        assert_eq!(rig.open_vectors(&comment.id), 1);
        assert_eq!(rig.queue_row(&comment.id), None, "settled");
    }

    #[tokio::test]
    async fn a_comment_on_a_card_moved_out_of_a_private_column_is_embedded_without_an_edit_of_the_comment()
     {
        let (rig, card, comment) = a_private_card_with_a_comment(true).await;
        let version = rig.open_version(&comment.id);

        rig.move_to(&card.id, "todo").await;

        assert_eq!(
            rig.open_version(&comment.id),
            version,
            "the move leaves the comment's own version as it was"
        );
        a_fresh_worker_publishes(&rig, &card, &comment).await;
    }

    #[tokio::test]
    async fn a_parked_comment_on_a_card_moved_out_of_a_private_column_is_embedded_once_comments_turn_on()
     {
        let (rig, card, comment) = a_private_card_with_a_comment(false).await;
        let version = rig.open_version(&comment.id);

        rig.move_to(&card.id, "todo").await;
        rig.settings
            .board_search_set(&search_row("embed_a", true))
            .await
            .expect("comments on");

        assert_eq!(rig.open_version(&comment.id), version);
        a_fresh_worker_publishes(&rig, &card, &comment).await;
    }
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
