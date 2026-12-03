//! The store port over the board file's own embedding queue and state row.

use std::sync::Arc;

use async_trait::async_trait;
use hylla_board_embed::{
    Fence, Fenced, Page, Phase, PieceFailure, PieceResult, PortError, Published, Refused, SetAside,
    Store, StoreState, TextResult, Waiting,
};
use hylla_model::Scope;
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
use hylla_storage_sqlite::{
    BoardEmbedClock, BoardEmbedFence, BoardEmbedPhase, BoardEmbedPieceFailure, BoardEmbedRefused,
    BoardEmbedResult, BoardEmbedSetAside, SqliteError, SqliteStorage,
};
use tokio::sync::OnceCell;

use super::declaration::CascadeSource;
use crate::WorkGraph;

fn storage(error: SqliteError) -> PortError {
    PortError::new(format!("the board store: {error}"))
}

fn to_store(fence: &Fence) -> BoardEmbedFence {
    BoardEmbedFence {
        owner: fence.owner.clone(),
        epoch: fence.epoch,
        lease_until_ms: fence.lease_until_ms,
    }
}

fn from_store(fence: BoardEmbedFence) -> Fence {
    Fence {
        owner: fence.owner,
        epoch: fence.epoch,
        lease_until_ms: fence.lease_until_ms,
    }
}

fn phase(phase: BoardEmbedPhase) -> Phase {
    match phase {
        BoardEmbedPhase::Closing => Phase::Closing,
        BoardEmbedPhase::Filling => Phase::Filling,
        BoardEmbedPhase::Idle => Phase::Idle,
    }
}

/// A fenced answer in the port's terms. Missing queue triggers are not a
/// refusal the worker can act on: the file must be opened again to remake
/// them, so it is a port failure.
fn fenced<T>(answer: Result<BoardEmbedResult<T>, SqliteError>) -> Result<Fenced<T>, PortError> {
    match answer.map_err(storage)? {
        Ok(value) => Ok(Ok(value)),
        Err(BoardEmbedRefused::FenceLost(_)) => Ok(Err(Refused::FenceLost)),
        Err(BoardEmbedRefused::WrongGeneration) => Ok(Err(Refused::WrongGeneration)),
        Err(BoardEmbedRefused::WrongPhase(_)) => Ok(Err(Refused::WrongPhase)),
        Err(BoardEmbedRefused::QueueTriggersMissing) => Err(PortError::new(
            "the board store: the embedding queue's triggers are missing; open the board again to remake them",
        )),
    }
}

fn write_of(result: PieceResult) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: result.node_id,
        facet: EmbeddingFacet::Content,
        expected_snapshot_start: result.snapshot_start,
        expected_content_fingerprint: result.fingerprint,
        outcome: match result.result {
            TextResult::Vector(vector) => EmbeddingOutcome::Embedded(vector),
            TextResult::TooLong => EmbeddingOutcome::RejectedOverCap,
        },
    }
}

/// The board file's embedding store, on one shared clock.
pub struct BoardStore {
    graph: Arc<WorkGraph>,
    file: Arc<SqliteStorage>,
    scope: Scope,
    clock: BoardEmbedClock,
    cascades: Arc<dyn CascadeSource>,
    /// A handle that knows the vector index's width, which publishing needs.
    /// Made on the first publish: the index may not exist when the worker
    /// starts, and once made its width never changes.
    vectors: OnceCell<WorkGraph>,
}

impl BoardStore {
    pub(crate) fn new(
        graph: Arc<WorkGraph>,
        file: Arc<SqliteStorage>,
        clock: BoardEmbedClock,
        cascades: Arc<dyn CascadeSource>,
    ) -> Self {
        let scope = graph.scope.clone();
        Self {
            graph,
            file,
            scope,
            clock,
            cascades,
            vectors: OnceCell::new(),
        }
    }

    async fn vector_file(&self) -> Result<&SqliteStorage, PortError> {
        let graph = self
            .vectors
            .get_or_try_init(|| async {
                let width = self
                    .graph
                    .vector_index_width()
                    .await
                    .map_err(|e| PortError::new(format!("the board store: {e}")))?
                    .ok_or_else(|| {
                        PortError::new("the board store: the vector index is not made yet")
                    })?;
                let cascade = self.cascades.cascade().await?;
                self.graph
                    .reading_vectors(&cascade, width)
                    .await
                    .map_err(|e| PortError::new(format!("the board store: {e}")))
            })
            .await?;
        graph
            .file
            .as_deref()
            .ok_or_else(|| PortError::new("the board store: the vector handle has no file"))
    }
}

#[async_trait]
impl Store for BoardStore {
    async fn admits(
        &self,
        fence: &Fence,
        generation: &str,
        minimum_ms: u64,
    ) -> Result<bool, PortError> {
        self.file
            .board_embed_admits(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                minimum_ms,
            )
            .await
            .map_err(storage)
    }

    async fn claim(&self, owner: &str, lease_ms: i64) -> Result<Option<Fence>, PortError> {
        let claimed = self
            .file
            .board_embed_claim(&self.scope, owner, &self.clock, lease_ms)
            .await
            .map_err(storage)?;
        Ok(claimed.map(from_store))
    }

    async fn renew(&self, fence: &Fence, lease_ms: i64) -> Result<Fenced<Fence>, PortError> {
        let renewed = self
            .file
            .board_embed_renew(&self.scope, &to_store(fence), &self.clock, lease_ms)
            .await
            .map_err(storage)?;
        Ok(renewed.map(from_store).ok_or(Refused::FenceLost))
    }

    async fn release(&self, fence: &Fence) -> Result<(), PortError> {
        // A lease already taken by another owner is not this worker's to give.
        self.file
            .board_embed_release(&self.scope, &to_store(fence))
            .await
            .map_err(storage)?;
        Ok(())
    }

    async fn release_owner(&self, owner: &str) -> Result<(), PortError> {
        self.file
            .board_embed_release_owner(&self.scope, owner)
            .await
            .map_err(storage)?;
        Ok(())
    }

    async fn state(&self) -> Result<StoreState, PortError> {
        let state = self
            .file
            .board_embed_state(&self.scope, (self.clock)())
            .await
            .map_err(storage)?;
        Ok(StoreState {
            owner: state.owner,
            lease_until_ms: state.lease_until_ms,
            generation: state.generation,
            vectors_valid: state.vectors_valid,
            phase: phase(state.phase),
            provider_failure: state.provider_failure,
            provider_failures: state.provider_failures,
            provider_next_probe_ms: state.provider_next_probe_ms,
        })
    }

    async fn begin_generation(
        &self,
        fence: &Fence,
        generation: &str,
    ) -> Result<Fenced<()>, PortError> {
        let begun = self
            .file
            .board_embed_begin_generation(&self.scope, &to_store(fence), &self.clock, generation)
            .await;
        Ok(fenced(begun)?.map(|_| ()))
    }

    async fn close_page(
        &self,
        fence: &Fence,
        generation: &str,
        limit: u32,
    ) -> Result<Fenced<Page>, PortError> {
        let closed = self
            .file
            .board_embed_close_page(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                limit,
            )
            .await;
        Ok(fenced(closed)?.map(|page| Page { more: page.more }))
    }

    async fn fill_page(
        &self,
        fence: &Fence,
        generation: &str,
        limit: u32,
    ) -> Result<Fenced<Page>, PortError> {
        let filled = self
            .file
            .board_embed_fill_page(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                limit,
            )
            .await;
        Ok(fenced(filled)?.map(|page| Page { more: page.more }))
    }

    async fn queue_page(&self, limit: u32) -> Result<Vec<Waiting>, PortError> {
        let page = self
            .file
            .board_embed_queue_page(&self.scope, (self.clock)(), limit)
            .await
            .map_err(storage)?;
        Ok(page
            .into_iter()
            .map(|row| Waiting {
                node_id: row.node_id,
                snapshot_start: row.snapshot_start,
                tries: row.tries,
            })
            .collect())
    }

    async fn publish(
        &self,
        fence: &Fence,
        generation: &str,
        results: Vec<PieceResult>,
    ) -> Result<Fenced<Published>, PortError> {
        let file = self.vector_file().await?;
        let writes = results.into_iter().map(write_of).collect();
        let published = file
            .board_embed_publish(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                writes,
            )
            .await;
        Ok(fenced(published)?.map(|p| Published {
            embedded: p.embedded,
            too_long: p.too_long,
            changed: p.changed,
            not_queued: p.not_queued,
        }))
    }

    async fn piece_failed(
        &self,
        fence: &Fence,
        generation: &str,
        failure: PieceFailure,
    ) -> Result<Fenced<()>, PortError> {
        let failure = BoardEmbedPieceFailure {
            node_id: failure.node_id,
            snapshot_start: failure.snapshot_start,
            content_fingerprint: failure.fingerprint,
            error: failure.error,
            retry_in_ms: failure.retry_in_ms,
            max_tries: failure.max_tries,
        };
        let marked = self
            .file
            .board_embed_piece_failed(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                &failure,
            )
            .await;
        Ok(fenced(marked)?.map(|_| ()))
    }

    async fn set_aside(
        &self,
        fence: &Fence,
        generation: &str,
        aside: &SetAside,
    ) -> Result<Fenced<()>, PortError> {
        let keys = |pieces: &[Waiting]| -> Vec<_> {
            pieces
                .iter()
                .map(|piece| (piece.node_id.clone(), piece.snapshot_start))
                .collect()
        };
        let aside = BoardEmbedSetAside {
            held: keys(&aside.held),
            retry_in_ms: aside.retry_in_ms,
            parked: keys(&aside.parked),
            gone: keys(&aside.gone),
        };
        let set = self
            .file
            .board_embed_set_aside(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                &aside,
            )
            .await;
        Ok(fenced(set)?.map(|_| ()))
    }

    async fn unpark(&self, fence: &Fence, generation: &str) -> Result<Fenced<u64>, PortError> {
        let woken = self
            .file
            .board_embed_unpark(&self.scope, &to_store(fence), &self.clock, generation)
            .await;
        fenced(woken)
    }

    async fn retry_stale(
        &self,
        fence: &Fence,
        generation: &str,
        older_than_ms: i64,
    ) -> Result<Fenced<u64>, PortError> {
        let woken = self
            .file
            .board_embed_retry_stale(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                older_than_ms,
            )
            .await;
        fenced(woken)
    }

    async fn provider_failed(
        &self,
        fence: &Fence,
        generation: &str,
        reason: &str,
        retry_in_ms: i64,
    ) -> Result<Fenced<()>, PortError> {
        let paused = self
            .file
            .board_embed_provider_failed(
                &self.scope,
                &to_store(fence),
                &self.clock,
                generation,
                reason,
                retry_in_ms,
            )
            .await;
        fenced(paused)
    }

    async fn provider_recovered(
        &self,
        fence: &Fence,
        generation: &str,
    ) -> Result<Fenced<()>, PortError> {
        let recovered = self
            .file
            .board_embed_provider_recovered(&self.scope, &to_store(fence), &self.clock, generation)
            .await;
        fenced(recovered)
    }
}
