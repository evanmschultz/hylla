//! The board embedding driver when the board, the settings or the lease
//! move under a turn: a card going private before a send, text edited
//! before a publish, a change of model, and two workers on one board.

#[path = "support/board_embed_rig.rs"]
mod rig;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use hylla_board_embed::{
    Declared, Model, ModelFailure, PieceNow, Pieces, PortError, Prepared, TextResult, Turn, Worker,
};
use hylla_model::{NodeId, Snapshot};
use hylla_work::WorkNodeKind;
use rig::{Rig, bytes_of, orch, search_row, until_idle, vector_of, worker_config};

/// Moves a card into the private column on the second revision read: the
/// first is the page read's, the second the check right before the send.
struct GoesPrivate<P> {
    inner: P,
    rig: Arc<Rig>,
    card: NodeId,
    reads: AtomicUsize,
}

#[async_trait]
impl<P: Pieces> Pieces for GoesPrivate<P> {
    async fn declared(&self) -> Result<Declared, PortError> {
        self.inner.declared().await
    }

    async fn revision(&self) -> Result<u64, PortError> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 1 {
            self.rig.move_to(&self.card, "secret").await;
        }
        self.inner.revision().await
    }

    async fn read(&self, node_id: &NodeId, version: Snapshot) -> Result<PieceNow, PortError> {
        self.inner.read(node_id, version).await
    }
}

#[tokio::test]
async fn a_card_moved_private_after_the_page_read_is_not_sent() {
    let rig = Arc::new(Rig::plain(true).await);
    let card = rig.card("c", "todo", "soon private", "keep it").await;
    let ports = rig.ports();
    let pieces = GoesPrivate {
        inner: ports.pieces,
        rig: Arc::clone(&rig),
        card: card.id.clone(),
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

    let turns = until_idle(&mut worker).await;

    assert!(rig.sent().is_empty(), "nothing was sent: {turns:?}");
    assert_eq!(rig.open_vectors(&card.id), 0);
    let row = rig.queue_row(&card.id).expect("its new version waits");
    assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));
    // The move wrote a new version, so the check before the send finds the
    // version it read gone; the new version is then held as private.
    assert!(
        turns.contains(&Turn::NothingSent { held: 0, gone: 1 }),
        "the check before the send took it out: {turns:?}"
    );
    assert!(
        turns.contains(&Turn::NothingSent { held: 1, gone: 0 }),
        "its new version is held: {turns:?}"
    );
}

/// Edits the card's text once the model has answered for the old text.
struct EditsAfterAnswer<M> {
    inner: M,
    rig: Arc<Rig>,
    card: NodeId,
    calls: AtomicUsize,
}

#[async_trait]
impl<M: Model> Model for EditsAfterAnswer<M> {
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
            let now = self.rig.work.node(&self.card).await.expect("card");
            self.rig
                .work
                .revise(&now, orch(), "new words")
                .await
                .expect("edit");
        }
        answer
    }
}

#[tokio::test]
async fn text_edited_before_the_publish_stores_nothing_old_and_embeds_the_new() {
    let rig = Arc::new(Rig::plain(true).await);
    let card = rig.card("c", "todo", "title", "old words").await;
    let ports = rig.ports();
    let model = EditsAfterAnswer {
        inner: ports.model,
        rig: Arc::clone(&rig),
        card: card.id.clone(),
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

    let turns = until_idle(&mut worker).await;

    assert_eq!(
        rig.sent(),
        vec![
            "title\n\nold words".to_owned(),
            "title\n\nnew words".to_owned()
        ]
    );
    assert_eq!(rig.open_vectors(&card.id), 1);
    let stored = rig.open_vector_bytes();
    assert_eq!(
        stored,
        vec![(
            card.id.as_str().to_owned(),
            bytes_of(&vector_of("fixture-a", "title\n\nnew words"))
        )],
        "only the new text's vector is stored"
    );
    assert!(
        turns.iter().any(|turn| matches!(
            turn,
            Turn::Published {
                embedded: 0,
                withdrawn: 1,
                ..
            }
        )),
        "the old text's answer was withdrawn: {turns:?}"
    );
    assert_eq!(rig.queued(), 0);
}

#[tokio::test]
async fn another_model_of_the_same_width_closes_the_old_vectors_and_makes_them_again() {
    let rig = Rig::plain(true).await;
    let card = rig.card("c", "todo", "title", "body").await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "c-c", &card.id, "a note")
        .await;
    let (mut worker, _) = rig.worker();
    until_idle(&mut worker).await;
    let first = rig.generation().expect("a generation");
    assert_eq!(rig.all_open_vectors(), 2);

    rig.settings
        .board_search_set(&search_row("embed_b", true))
        .await
        .expect("another model");
    let turns = until_idle(&mut worker).await;

    let second = rig.generation().expect("a generation");
    assert_ne!(second, first, "the generation names the model");
    assert!(
        matches!(turns.first(), Some(Turn::Closed { .. })),
        "the change starts with the close: {turns:?}"
    );
    let mut want = vec![
        (
            card.id.as_str().to_owned(),
            bytes_of(&vector_of("fixture-b", "title\n\nbody")),
        ),
        (
            comment.id.as_str().to_owned(),
            bytes_of(&vector_of("fixture-b", "a note")),
        ),
    ];
    want.sort();
    assert_eq!(
        rig.open_vector_bytes(),
        want,
        "every open vector is the new model's"
    );
    assert_eq!(rig.queued(), 0);
}

#[tokio::test]
async fn two_workers_share_one_lease_and_the_second_finishes_when_it_ends() {
    let rig = Rig::plain(true).await;
    let mut cards = Vec::new();
    for i in 0..3 {
        cards.push(
            rig.card(&format!("c{i}"), "todo", "t", &format!("body {i}"))
                .await,
        );
    }
    let (mut first, _) = rig.worker();
    let (mut second, _) = rig.worker();

    assert!(matches!(first.turn().await, Turn::Closed { .. }));
    assert_eq!(second.turn().await, Turn::NoLease, "one lease at a time");
    rig.advance(worker_config().lease_ms + 1);
    until_idle(&mut second).await;
    let owner = second.fence().expect("the second holds it").owner.clone();
    let (_, _, _, held_by) = rig.state_row();
    assert_eq!(held_by, Some(owner));
    assert_eq!(first.turn().await, Turn::FenceLost, "the first lost it");

    for card in &cards {
        assert_eq!(rig.open_vectors(&card.id), 1, "one open vector each");
    }
    assert_eq!(rig.queued(), 0);
}
