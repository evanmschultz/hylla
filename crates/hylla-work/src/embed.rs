//! Board embeddings: the model the user named, behind the timeout-bounded
//! client and that model's declared input guard, and `work.db`'s own vector
//! index, which holds one vector per piece of card text.
//!
//! Nothing here picks a model, a width, a cap or a batch size: each comes from
//! the `models.<id>` declaration the board search setting names, through the
//! one embedding route every surface embeds by, and a missing one is refused
//! naming its key.

use std::num::NonZeroU32;

use hylla_config::Cascade;
use hylla_ingest::ContentRuntimeError;
use hylla_llm::{BoundedEmbedder, EmbedOutcome, GuardConfig, TokenCounter, guard_embed};

use crate::{WorkError, WorkGraph};

/// The generation both the board worker and board search assign to a declaration.
pub(crate) fn generation(
    cascade: &Cascade,
    algo: &str,
) -> Result<String, hylla_config::ConfigError> {
    Ok(hylla_config::resolve_board_embedding_identity(cascade, algo)?.declaration_digest())
}

/// One declared embedding model, ready to embed board text.
///
/// Holds a [`BoundedEmbedder`], so every call is under the provider's declared
/// timeouts, and the model's own input cap and batch bounds.
pub struct BoardEmbedder {
    embedder: BoundedEmbedder,
    guard: GuardConfig,
    counter: TokenCounter,
    dim: NonZeroU32,
    pub(crate) generation: Option<String>,
}

/// Keeps the guard's partitions and bisections on the same call's admission.
struct Admitted<'a> {
    transport: &'a dyn hylla_llm::Embedder,
    permission: &'a dyn hylla_llm::traits::RequestAdmission,
}

#[async_trait::async_trait]
impl hylla_llm::Embedder for Admitted<'_> {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, hylla_llm::LlmError> {
        self.transport.embed_admitted(inputs, self.permission).await
    }

    fn model_id(&self) -> &str {
        self.transport.model_id()
    }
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
            generation: None,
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
        let mut embedder = Self::new(
            declared.embedder,
            declared.guard,
            declared.counter,
            declared.dim.value,
        );
        embedder.generation = Some(generation(cascade, algo).map_err(|source| {
            ContentRuntimeError::ProviderRouteUnresolved {
                algo: algo.to_owned(),
                source: Box::new(source),
            }
        })?);
        Ok(embedder)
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
        self.embed_using(self.embedder.as_arc().as_ref(), texts)
            .await
    }

    pub(crate) async fn embed_admitted(
        &self,
        texts: &[&str],
        permission: &dyn hylla_llm::traits::RequestAdmission,
        slots: &mut [Option<EmbedOutcome>],
    ) -> Result<(), hylla_llm::LlmError> {
        let transport = Admitted {
            transport: self.embedder.as_arc().as_ref(),
            permission,
        };
        hylla_llm::guard::guard_embed_into(
            &transport,
            texts,
            &self.guard,
            |t| self.counter.count(t),
            slots,
        )
        .await
    }

    async fn embed_using(
        &self,
        transport: &dyn hylla_llm::Embedder,
        texts: &[&str],
    ) -> Result<Vec<EmbedOutcome>, WorkError> {
        guard_embed(transport, texts, &self.guard, |t| self.counter.count(t))
            .await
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
/// vector index at the embedder's width, the embedder a search embeds its
/// query with, and the least similarity a card must reach for that model to
/// return it.
pub struct BoardVectors {
    graph: WorkGraph,
    embedder: BoardEmbedder,
    min_similarity: f64,
    embed_comments: bool,
}

impl BoardVectors {
    /// Pairs a vector-capable handle with the model its vectors are made by
    /// and the similarity threshold declared for that model.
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
            embed_comments: false,
        })
    }

    /// Whether comments are embedded and score by meaning, as
    /// `board.search`'s `embed_comments` declares. Off unless set.
    #[must_use]
    pub fn embedding_comments(mut self, on: bool) -> Self {
        self.embed_comments = on;
        self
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
    /// model its vectors are made by, for a search: nothing is written to
    /// open it, so another writer's lock never holds it up.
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

    /// The vector of a search's own text, by the model the board's vectors
    /// are made by. A search embeds its query alone: the board's embed
    /// worker embeds the pieces of card text.
    ///
    /// # Errors
    /// [`WorkError::QueryTooLong`] for a query over the model's input cap;
    /// [`WorkError::Embedding`] when the model fails or returns no vector.
    pub(crate) async fn embed_query(&self, text: &str) -> Result<Vec<f32>, WorkError> {
        match self.embedder.embed(&[text]).await?.pop() {
            Some(EmbedOutcome::Embedded(v)) => Ok(v),
            Some(EmbedOutcome::TooLong { tokens, cap }) => {
                Err(WorkError::QueryTooLong { tokens, cap })
            }
            None => Err(WorkError::Embedding {
                model: self.embedder.model_id().to_owned(),
                source: hylla_llm::LlmError::Transport(
                    "the model returned no vector for the query".to_owned(),
                ),
            }),
        }
    }

    /// The least cosine similarity a card's nearest piece must reach to be
    /// returned by meaning.
    #[must_use]
    pub fn min_similarity(&self) -> f64 {
        self.min_similarity
    }

    /// Whether comments are embedded and score by meaning.
    #[must_use]
    pub fn embeds_comments(&self) -> bool {
        self.embed_comments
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
