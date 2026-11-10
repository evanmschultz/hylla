//! Board queries use the declared bounded provider; item vectors come only from durable work.

use std::num::NonZeroU32;

use hylla_config::Cascade;
use hylla_ingest::ContentRuntimeError;
use hylla_llm::{BoundedEmbedder, EmbedOutcome, GuardConfig, TokenCounter, guard_embed};

use crate::{WorkError, WorkGraph};

/// One declared embedding model, behind its input guard and provider timeouts.
pub struct BoardEmbedder {
    embedder: BoundedEmbedder,
    guard: GuardConfig,
    counter: TokenCounter,
    dim: NonZeroU32,
}

impl BoardEmbedder {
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

    /// # Errors
    /// Names the unusable declaration, never a credential value.
    pub fn resolve(cascade: &Cascade, algo: &str) -> Result<Self, ContentRuntimeError> {
        let declared = hylla_ingest::resolve_declared_embedder(cascade, algo)?;
        Ok(Self::new(
            declared.embedder,
            declared.guard,
            declared.counter,
            declared.dim.value,
        ))
    }

    #[must_use]
    pub fn dim(&self) -> NonZeroU32 {
        self.dim
    }

    #[must_use]
    pub fn model_id(&self) -> &str {
        self.embedder.as_arc().model_id()
    }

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

pub(crate) fn cosine(value: f64) -> Result<(), WorkError> {
    if (-1.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(WorkError::BadSimilarityThreshold { value })
    }
}

/// The current vector index and the declared query model and threshold.
pub struct BoardVectors {
    graph: WorkGraph,
    embedder: BoardEmbedder,
    min_similarity: f64,
}

impl BoardVectors {
    /// # Errors
    /// Refuses absent or incompatible indexes and invalid cosine thresholds.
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

    /// # Errors
    /// Refuses a missing file, incompatible width or invalid threshold.
    pub async fn open(
        work: &WorkGraph,
        cascade: &Cascade,
        embedder: BoardEmbedder,
        min_similarity: f64,
    ) -> Result<Self, WorkError> {
        cosine(min_similarity)?;
        let graph = work.with_vectors(cascade, embedder.dim()).await?;
        Self::new(graph, embedder, min_similarity)
    }

    /// Opens only an existing index, without schema writes.
    ///
    /// # Errors
    /// Refuses an absent index, incompatible width or invalid threshold.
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

    #[must_use]
    pub fn min_similarity(&self) -> f64 {
        self.min_similarity
    }
    #[must_use]
    pub fn graph(&self) -> &WorkGraph {
        &self.graph
    }
    #[must_use]
    pub fn embedder(&self) -> &BoardEmbedder {
        &self.embedder
    }
}
