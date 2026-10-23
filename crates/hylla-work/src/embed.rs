//! Board embeddings: the model the user named, behind the timeout-bounded
//! client and that model's declared input guard, writing one vector per piece
//! of card text into `work.db`'s own vector index.
//!
//! Nothing here picks a model, a width, a cap or a batch size: each comes from
//! the `models.<id>` declaration the board search setting names, through the
//! one embedding route every surface embeds by, and a missing one is refused
//! naming its key.

use std::num::NonZeroU32;

use hylla_config::Cascade;
use hylla_ingest::ContentRuntimeError;
use hylla_llm::{BoundedEmbedder, EmbedOutcome, GuardConfig, TokenCounter, guard_embed};
use hylla_model::Scope;
use hylla_search::SearchError;
use hylla_storage::EmbeddingWrite;

use crate::{WorkError, WorkGraph};

/// One declared embedding model, ready to embed board text.
///
/// Holds a [`BoundedEmbedder`], so every call is under the provider's declared
/// timeouts, and the model's own input cap and batch bounds.
pub struct BoardEmbedder {
    embedder: BoundedEmbedder,
    guard: GuardConfig,
    counter: TokenCounter,
    dim: NonZeroU32,
}

impl BoardEmbedder {
    /// Assembles an embedder from parts already resolved: the path tests and
    /// [`resolve`](Self::resolve) share.
    #[must_use]
    pub fn new(
        embedder: BoundedEmbedder,
        guard: GuardConfig,
        counter: TokenCounter,
        dim: NonZeroU32,
    ) -> Self {
        Self {
            embedder,
            guard,
            counter,
            dim,
        }
    }

    /// The embedder `models.<algo>` declares in `cascade`, through the one
    /// embedding route ([`hylla_ingest::resolve_declared_embedder`]).
    ///
    /// # Errors
    /// [`ContentRuntimeError`] naming the declaration at fault. The key
    /// variable's VALUE never enters an error.
    pub fn resolve(cascade: &Cascade, algo: &str) -> Result<Self, ContentRuntimeError> {
        let declared = hylla_ingest::resolve_declared_embedder(cascade, algo)?;
        Ok(Self::new(
            declared.embedder,
            declared.guard,
            declared.counter,
            declared.dim.value,
        ))
    }

    /// The width every vector this model returns has.
    #[must_use]
    pub fn dim(&self) -> NonZeroU32 {
        self.dim
    }

    /// The model's id, as its embedder reports it.
    #[must_use]
    pub fn model_id(&self) -> &str {
        self.embedder.as_arc().model_id()
    }

    /// One outcome per text, in order: a vector, or a typed over-cap slot for a
    /// text the model's declared cap refuses. Any other failure stops the call.
    ///
    /// # Errors
    /// [`WorkError::Embedding`] for a transport, timeout or provider failure.
    pub(crate) async fn embed(&self, texts: &[&str]) -> Result<Vec<EmbedOutcome>, WorkError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        // A board search has no cancel of its own: the request that asked for
        // it ends when its answer does.
        guard_embed(
            self.embedder.as_arc().as_ref(),
            texts,
            &self.guard,
            |t| self.counter.count(t),
            &hylla_llm::NeverCancelled,
        )
        .await
        .map(|run| run.outcomes)
        .map_err(|source| WorkError::Embedding {
            model: self.model_id().to_owned(),
            source,
        })
    }
}

/// Refuses a threshold that is not a cosine similarity, NaN included.
pub(crate) fn cosine(value: f64) -> Result<(), WorkError> {
    if (-1.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(WorkError::BadSimilarityThreshold { value })
    }
}

/// The board's vector side: a handle on `work.db` whose store carries a
/// vector index at the embedder's width, the embedder itself, and the least
/// similarity a card must reach for that model to return it.
pub struct BoardVectors {
    graph: WorkGraph,
    embedder: BoardEmbedder,
    min_similarity: f64,
}

impl BoardVectors {
    /// Pairs a vector-capable handle with the embedder that fills it and the
    /// similarity threshold declared for its model.
    ///
    /// # Errors
    /// [`WorkError::BadSimilarityThreshold`] for a threshold that is not a
    /// cosine similarity; [`WorkError::VectorIndexAbsent`] when `graph`'s
    /// store carries no vector index; [`WorkError::VectorWidthMismatch`] when
    /// its width is not the model's.
    pub fn new(
        graph: WorkGraph,
        embedder: BoardEmbedder,
        min_similarity: f64,
    ) -> Result<Self, WorkError> {
        cosine(min_similarity)?;
        let index = graph
            .storage()
            .vector()
            .ok_or(WorkError::VectorIndexAbsent)?;
        if index.dim() != embedder.dim() {
            return Err(WorkError::VectorWidthMismatch {
                index: index.dim(),
                model: embedder.dim(),
            });
        }
        Ok(Self {
            graph,
            embedder,
            min_similarity,
        })
    }

    /// Opens a second handle on `work`'s file with a vector index at the
    /// embedder's width, and pairs them.
    ///
    /// # Errors
    /// As [`WorkGraph::with_vectors`] and [`BoardVectors::new`].
    pub async fn open(
        work: &WorkGraph,
        cascade: &Cascade,
        embedder: BoardEmbedder,
        min_similarity: f64,
    ) -> Result<Self, WorkError> {
        // Before the file is touched: a threshold no cosine can be is the
        // declaration's fault, whatever the index holds.
        cosine(min_similarity)?;
        let graph = work.with_vectors(cascade, embedder.dim()).await?;
        Self::new(graph, embedder, min_similarity)
    }

    /// Pairs a handle on the index `work`'s file already holds with the
    /// embedder that fills it, for a search: nothing is written to open it,
    /// so another writer's lock never holds it up.
    ///
    /// # Errors
    /// As [`WorkGraph::reading_vectors`] and [`BoardVectors::new`].
    pub async fn reading(
        work: &WorkGraph,
        cascade: &Cascade,
        embedder: BoardEmbedder,
        min_similarity: f64,
    ) -> Result<Self, WorkError> {
        cosine(min_similarity)?;
        let graph = work.reading_vectors(cascade, embedder.dim()).await?;
        Self::new(graph, embedder, min_similarity)
    }

    /// Saves `writes` if `work.db` is free now, and says whether it did.
    /// Held by another writer, nothing is saved and nobody waits: these are
    /// vectors a search already holds, so a later search saves them.
    ///
    /// # Errors
    /// Any failure but a held lock.
    pub(crate) async fn save(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<bool, WorkError> {
        let trying = match self.graph.trying_vectors(self.embedder.dim()).await {
            Ok(trying) => Some(trying),
            // Storage handed in whole has no file to try apart from.
            Err(WorkError::VectorsNeedAFile) => None,
            Err(e) if e.is_lock_contention() => return Ok(false),
            Err(e) => return Err(e),
        };
        let store = trying.as_ref().unwrap_or(&self.graph).storage().as_ref();
        match hylla_search::vector::apply_embedding_outcomes(store, scope, writes).await {
            Ok(_) => Ok(true),
            Err(SearchError::Storage(e)) => {
                let e = WorkError::Storage(e);
                if e.is_lock_contention() {
                    Ok(false)
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The least cosine similarity a card's nearest piece must reach to be
    /// returned by meaning.
    #[must_use]
    pub fn min_similarity(&self) -> f64 {
        self.min_similarity
    }

    /// The vector-capable handle.
    #[must_use]
    pub fn graph(&self) -> &WorkGraph {
        &self.graph
    }

    /// The embedder.
    #[must_use]
    pub fn embedder(&self) -> &BoardEmbedder {
        &self.embedder
    }
}
