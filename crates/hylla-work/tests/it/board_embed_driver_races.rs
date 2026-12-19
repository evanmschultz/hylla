//! The board embedding driver when the board, the settings or the lease
//! move under a turn: a card going private before a send, text edited
//! before a publish, a change of model, two workers on one board, and a
//! running worker stopped by its host.

use crate::board_embed_rig as rig;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use hylla_board_embed::{
    Declared, Model, ModelFailure, PieceNow, Pieces, PortError, Prepared, TextResult, Turn, Worker,
};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::{BoardEmbedSettings, SettingsDb, SettingsError};
use hylla_work::board_embed::{BoardEmbedStartError, DeclaredEmbedders, run_board_embed};
use hylla_work::{WorkGraph, WorkNodeKind};
use rig::{
    DIM, Provider, Rig, bytes_of, embed_row, orch, raw, search_row, until_idle, vector_of, vectors,
    worker_config,
};
use tokio::sync::oneshot;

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

    async fn parked_lifted(&self) -> Result<bool, PortError> {
        self.inner.parked_lifted().await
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
        admission: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<TextResult>, ModelFailure> {
        let answer = self
            .inner
            .embed(generation, texts, timeout_ms, admission)
            .await;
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

/// Switches the declared model in the settings file once the model has
/// answered for the old one.
struct SwitchesModelAfterAnswer<M> {
    inner: M,
    settings: SettingsDb,
    calls: AtomicUsize,
}

#[async_trait]
impl<M: Model> Model for SwitchesModelAfterAnswer<M> {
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
            self.settings
                .board_search_set(&search_row("embed_b", true))
                .await
                .expect("another model");
        }
        answer
    }
}

/// Every content vector of `id`, closed ones too.
fn vectors_made(rig: &Rig, id: &NodeId) -> i64 {
    raw(&rig.path)
        .query_row(
            "SELECT count(*) FROM node_embeddings WHERE node_id = ?1 AND facet = 'content'",
            [id.as_str()],
            |row| row.get(0),
        )
        .expect("vectors")
}

/// The lease's owner, or `None` while it is free or before its first claim
/// has made the state row.
fn owner(rig: &Rig) -> Option<String> {
    raw(&rig.path)
        .query_row("SELECT max(owner) FROM board_embed_state", [], |row| {
            row.get(0)
        })
        .expect("owner")
}

/// How many claims the lease has had.
fn epoch(rig: &Rig) -> i64 {
    raw(&rig.path)
        .query_row(
            "SELECT coalesce(max(epoch), 0) FROM board_embed_state",
            [],
            |row| row.get(0),
        )
        .expect("epoch")
}

/// Short waits, so a running worker turns fast; small batches, so a queue
/// takes several turns.
async fn turn_fast(rig: &Rig) {
    rig.initialize_driver_settings().await;
    rig.settings
        .board_embed_set(&BoardEmbedSettings {
            idle_wait_ms: 10,
            no_key_wait_ms: 10,
            batch_pieces: 2,
            ..embed_row()
        })
        .await
        .expect("board.embed");
}

/// Waits until `probe` gives a value.
async fn eventually<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    for _ in 0..1_000 {
        if let Some(value) = probe() {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("{what} did not happen within 5 s");
}

/// A worker its host runs on a task of its own.
struct Running {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<(), BoardEmbedStartError>>,
}

impl Running {
    fn start(rig: &Rig, work: Arc<WorkGraph>) -> Self {
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(run_board_embed(
            work,
            rig.settings.clone(),
            rig.cascades(),
            DeclaredEmbedders,
            rig.clock(),
            async move {
                let _ = stopped.await;
            },
        ));
        Self { stop, task }
    }

    async fn stop(self) -> Result<(), BoardEmbedStartError> {
        self.stop.send(()).expect("the worker still runs");
        self.task.await.expect("the worker's task")
    }
}

/// Startup must refuse before running, even when the host is already stopping.
async fn refused_start_preserves_settings(rig: &Rig) -> BoardEmbedStartError {
    rig.card("c", "todo", "t", "body").await;
    let before = rig.settings.setting_list(None).await.expect("settings");
    let error = run_board_embed(
        Arc::clone(&rig.work),
        rig.settings.clone(),
        rig.cascades(),
        DeclaredEmbedders,
        rig.clock(),
        std::future::ready(()),
    )
    .await
    .expect_err("invalid startup settings must refuse");
    assert_eq!(
        rig.settings.setting_list(None).await.expect("settings"),
        before,
        "a refused start must not seed or repair settings"
    );
    assert_eq!(rig.requests(), 0, "no provider work on a refused start");
    error
}

#[tokio::test]
async fn missing_catchup_refuses_start_without_seeding() {
    let rig = Rig::plain(true).await;
    rig.settings
        .board_embed_set(&embed_row())
        .await
        .expect("valid board.embed");
    assert!(
        rig.settings
            .board_catchup()
            .await
            .expect("catchup")
            .is_none()
    );

    let error = refused_start_preserves_settings(&rig).await;

    assert!(matches!(
        error,
        BoardEmbedStartError::Settings(SettingsError::Undeclared {
            key: "board.catchup",
            ..
        })
    ));
}

#[tokio::test]
async fn missing_embed_refuses_start_without_seeding() {
    let rig = Rig::plain(true).await;
    rig.settings
        .seed_default_board_catchup()
        .await
        .expect("valid board.catchup");
    assert!(rig.settings.board_embed().await.expect("embed").is_none());

    let error = refused_start_preserves_settings(&rig).await;

    assert!(matches!(
        error,
        BoardEmbedStartError::Settings(SettingsError::Undeclared {
            key: "board.embed",
            ..
        })
    ));
}

#[tokio::test]
async fn malformed_required_rows_refuse_start_without_repair() {
    for key in ["board.catchup", "board.embed"] {
        let rig = Rig::plain(true).await;
        rig.initialize_driver_settings().await;
        rig.settings
            .setting_set(key, &serde_json::json!({"lease_ms": "not a number"}))
            .await
            .expect("store malformed declaration through the public settings API");

        let error = refused_start_preserves_settings(&rig).await;

        assert!(
            matches!(
                error,
                BoardEmbedStartError::Settings(SettingsError::CorruptRow(_))
            ),
            "{key}: {error:?}"
        );
    }
}

#[tokio::test]
async fn incompatible_required_rows_refuse_start_without_repair() {
    let rig = Rig::plain(true).await;
    rig.initialize_driver_settings().await;
    rig.settings
        .board_embed_set(&BoardEmbedSettings {
            request_timeout_ms: 60_000,
            ..embed_row()
        })
        .await
        .expect("valid alone, but exceeds the lease less its margin");

    let error = refused_start_preserves_settings(&rig).await;

    assert!(matches!(
        error,
        BoardEmbedStartError::Limits(ref limits) if limits.field == "request_timeout_ms"
    ));
}

mod real_wait {
    use super::*;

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
        let held = first.fence().expect("the first holds it").clone();
        assert_eq!(
            second.turn().await,
            Turn::NoLease {
                owner: Some(held.owner),
                lease_until_ms: Some(held.lease_until_ms),
            },
            "one lease at a time, and the refusal names its holder"
        );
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

    #[tokio::test]
    async fn a_model_changed_in_the_settings_after_the_answer_stores_no_old_vector_and_the_queue_finishes()
     {
        let rig = Rig::plain(true).await;
        let card = rig.card("c", "todo", "title", "body").await;
        let ports = rig.ports();
        let model = SwitchesModelAfterAnswer {
            inner: ports.model,
            settings: rig.settings.clone(),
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

        let models: Vec<String> = rig
            .calls
            .lock()
            .expect("log")
            .iter()
            .map(|call| call.model.clone())
            .collect();
        assert_eq!(models, vec!["fixture-a", "fixture-b"], "{turns:?}");
        assert!(
            turns.iter().any(|turn| matches!(
                turn,
                Turn::Published {
                    embedded: 0,
                    withdrawn: 1,
                    ..
                }
            )),
            "the old model's answer was withdrawn: {turns:?}"
        );
        assert_eq!(
            rig.open_vector_bytes(),
            vec![(
                card.id.as_str().to_owned(),
                bytes_of(&vector_of("fixture-b", "title\n\nbody"))
            )],
            "the open vector is the new model's"
        );
        assert_eq!(vectors_made(&rig, &card.id), 1, "no old vector was stored");
        assert_eq!(rig.queued(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_running_workers_publish_each_piece_once_across_a_stop() {
        let rig = Rig::plain(true).await;
        turn_fast(&rig).await;
        let mut cards = Vec::new();
        for i in 0..6 {
            cards.push(
                rig.card(&format!("c{i}"), "todo", "t", &format!("body {i}"))
                    .await,
            );
        }

        let first = Running::start(&rig, Arc::clone(&rig.work));
        let first_owner = eventually("the first claim", || owner(&rig)).await;
        let other = WorkGraph::open_at(&rig.path, &rig.host)
            .await
            .expect("a second handle on the board");
        let second = Running::start(&rig, Arc::new(other));
        first.stop().await.expect("the first stops");
        let second_owner = eventually("the second claim", || {
            owner(&rig).filter(|owner| *owner != first_owner)
        })
        .await;
        eventually("every piece embedded", || {
            (rig.queued() == 0 && cards.iter().all(|card| rig.open_vectors(&card.id) == 1))
                .then_some(())
        })
        .await;
        second.stop().await.expect("the second stops");

        assert_ne!(second_owner, first_owner);
        // A request the stop cut short may be sent again by the next holder;
        // what is stored is each piece's one vector.
        for card in &cards {
            assert_eq!(rig.open_vectors(&card.id), 1, "one open vector each");
            assert_eq!(vectors_made(&rig, &card.id), 1, "each piece published once");
        }
        assert_eq!(rig.state_row().3, None, "the lease is given up");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stop_releases_the_lease() {
        let rig = Rig::plain(true).await;
        turn_fast(&rig).await;
        rig.card("c", "todo", "t", "body").await;
        let running = Running::start(&rig, Arc::clone(&rig.work));
        eventually("the claim", || owner(&rig)).await;

        running.stop().await.expect("the worker stops");

        // The rig's clock does not move, so a lease not given up would still
        // hold.
        assert_eq!(rig.state_row().3, None, "the lease is given up");
        let (mut next, _) = rig.worker();
        let turn = next.turn().await;
        assert!(
            !matches!(turn, Turn::NoLease { .. }),
            "the next worker claims at once: {turn:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn no_key_does_not_fail_the_start() {
        let rig = Rig::new(
            "embed_keyed",
            true,
            Some(DIM),
            Provider::Answer(Box::new(vectors)),
        )
        .await;
        turn_fast(&rig).await;
        rig.card("c", "todo", "t", "body").await;
        let before = rig.settings.setting_list(None).await.expect("settings");
        run_board_embed(
            Arc::clone(&rig.work),
            rig.settings.clone(),
            rig.cascades(),
            DeclaredEmbedders,
            rig.clock(),
            tokio::time::sleep(Duration::from_millis(50)),
        )
        .await
        .expect("valid settings and a missing key are no startup failure");

        assert_eq!(rig.requests(), 0, "nothing was sent");
        assert_eq!(epoch(&rig), 0, "without a key nothing is claimed");
        assert_eq!(
            rig.settings.setting_list(None).await.expect("settings"),
            before,
            "starting leaves the host's settings unchanged"
        );
    }
}
