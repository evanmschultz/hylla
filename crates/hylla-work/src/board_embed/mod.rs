//! The board embedding worker's adapters: its four ports over the board
//! file, the settings, the declared model and one shared clock.
//!
//! A host starts a worker on its own task with [`spawn_board_embed`], or
//! builds one with [`board_embed_worker`] and runs it itself. An
//! orchestrator lists the pieces that failed with [`board_embed_failed`]
//! and puts them back with [`board_embed_retry`].

mod declaration;
mod failed;
mod model;
mod pieces;
mod run;
mod settings;
mod store;

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hylla_board_embed::{Settings, Timer, Worker};
use hylla_settings::SettingsDb;
use hylla_storage_sqlite::BoardEmbedClock;

pub use declaration::{CascadeSource, CurrentCascade};
pub use failed::{
    FAILED_LIST_DEFAULT, FAILED_LIST_MOST, FailedPage, FailedPiece, FailedPieceKind,
    board_embed_failed, board_embed_retry,
};
pub use model::{BoardModel, DeclaredEmbedders, EmbedderSource, RequestCounts, failure_class};
pub use pieces::BoardPieces;
pub use run::{
    BoardEmbedStartError, BoardEmbedTask, run_board_embed, spawn_board_embed, wall_clock,
};
pub use settings::{EmbedSettingsError, worker_settings};
pub use store::BoardStore;

use crate::{WorkError, WorkGraph};

/// The worker's time: the clock the store reads, so the lease the store
/// grants and the time the worker measures it by are one. Durations are
/// measured from `started`, which never goes back.
pub struct BoardTimer {
    clock: BoardEmbedClock,
    started: Instant,
}

#[async_trait]
impl Timer for BoardTimer {
    fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    fn elapsed_ms(&self) -> i64 {
        i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    async fn sleep(&self, ms: i64) {
        tokio::time::sleep(Duration::from_millis(u64::try_from(ms).unwrap_or(0))).await;
    }
}

/// The four ports over one board.
pub struct BoardEmbedPorts<E> {
    pub store: BoardStore,
    pub pieces: BoardPieces,
    pub model: BoardModel<E>,
    pub timer: BoardTimer,
}

impl<E: EmbedderSource> BoardEmbedPorts<E> {
    /// The ports over `graph`'s board file.
    ///
    /// # Errors
    /// [`WorkError::VectorsNeedAFile`] for a graph built over storage alone:
    /// the queue and the lease live in the file.
    pub fn new(
        graph: Arc<WorkGraph>,
        settings: SettingsDb,
        cascades: Arc<dyn CascadeSource>,
        embedders: E,
        clock: BoardEmbedClock,
    ) -> Result<Self, WorkError> {
        let file = graph.file.clone().ok_or(WorkError::VectorsNeedAFile)?;
        let declaration = declaration::Declaration {
            settings,
            cascades: Arc::clone(&cascades),
        };
        Ok(Self {
            store: BoardStore::new(Arc::clone(&graph), file, Arc::clone(&clock), cascades),
            pieces: BoardPieces::new(graph, declaration.clone()),
            model: BoardModel::new(declaration, embedders),
            timer: BoardTimer {
                clock,
                started: Instant::now(),
            },
        })
    }
}

/// The worker over the real board, settings and model.
pub type BoardEmbedWorker<E> = Worker<BoardStore, BoardPieces, BoardModel<E>, BoardTimer>;

/// Builds a worker under a fresh owner id, and the counts of every request
/// its model makes.
///
/// # Errors
/// As [`BoardEmbedPorts::new`].
pub fn board_embed_worker<E: EmbedderSource>(
    graph: Arc<WorkGraph>,
    settings: SettingsDb,
    cascades: Arc<dyn CascadeSource>,
    embedders: E,
    clock: BoardEmbedClock,
    worker: Settings,
) -> Result<(BoardEmbedWorker<E>, Arc<RequestCounts>), WorkError> {
    let ports = BoardEmbedPorts::new(graph, settings, cascades, embedders, clock)?;
    let requests = ports.model.requests();
    let owner = uuid::Uuid::new_v4().to_string();
    Ok((
        Worker::new(
            ports.store,
            ports.pieces,
            ports.model,
            ports.timer,
            worker,
            owner,
        ),
        requests,
    ))
}
