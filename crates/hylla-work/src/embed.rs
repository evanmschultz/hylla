//! Board embeddings: the model the user named, behind the timeout-bounded
//! client and that model's declared input guard, writing one vector per piece
//! of card text into `work.db`'s own vector index.
//!
//! Nothing here picks a model, a width, a cap or a batch size: each comes from
//! the `models.<id>` declaration the board search setting names, and a missing
//! one is refused naming its key.

use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;

use hylla_config::{
    Cascade, ConfigError, resolve_max_batch_tokens, resolve_provider_model, resolve_secret_from_env,
};
use hylla_llm::{
    BatchLimits, BoundedEmbedder, DeclaredWidth, EmbedOutcome, GuardConfig, OpenAiCompat,
    TokenCounter, guard_embed,
};

use crate::{WorkError, WorkGraph};

/// Why a board embedder could not be built from the declarations.
#[derive(Debug, thiserror::Error)]
pub enum BoardEmbedderError {
    /// `models.<id>` or its provider does not resolve.
    #[error("models.{algo} does not resolve to an embedding route: {source}")]
    Config {
        /// The declared model id.
        algo: String,
        /// The config authority's own reason, naming the key.
        #[source]
        source: Box<ConfigError>,
    },
    /// A key the board embedder needs is not declared.
    #[error("models.{algo}.{key} is required to embed the board; declare it")]
    Missing {
        /// The declared model id.
        algo: String,
        /// The missing leaf.
        key: &'static str,
    },
    /// The declared tokenizer is not one this build can count with.
    #[error("models.{algo}.tokenizer `{tokenizer}` could not be resolved: {source}")]
    Tokenizer {
        /// The declared model id.
        algo: String,
        /// The declared tokenizer.
        tokenizer: String,
        /// Why it could not be built.
        #[source]
        source: hylla_llm::LlmError,
    },
    /// A declared count is zero or does not fit this platform.
    #[error("models.{algo}.{key} = {value} is not a usable positive count")]
    BadCount {
        /// The declared model id.
        algo: String,
        /// The offending leaf.
        key: &'static str,
        /// Its value.
        value: u64,
    },
    /// The provider's key variable is unset; only its NAME is ever carried.
    #[error("api key environment variable `{var}` is unset or blank")]
    ApiKeyUnset {
        /// The variable's name.
        var: String,
    },
    /// The local HTTP client could not be built.
    #[error("build the timeout-bounded embedding client for models.{algo}: {source}")]
    Client {
        /// The declared model id.
        algo: String,
        /// The build failure.
        #[source]
        source: hylla_llm::LlmError,
    },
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

    /// The embedder `models.<algo>` declares in `cascade`.
    ///
    /// # Errors
    /// [`BoardEmbedderError`] naming the declaration at fault. The key
    /// variable's VALUE never enters an error.
    pub fn resolve(cascade: &Cascade, algo: &str) -> Result<Self, BoardEmbedderError> {
        let config = |source| BoardEmbedderError::Config {
            algo: algo.to_owned(),
            source: Box::new(source),
        };
        let missing = |key| BoardEmbedderError::Missing {
            algo: algo.to_owned(),
            key,
        };
        let count = |key, value: u64| {
            usize::try_from(value)
                .ok()
                .and_then(NonZeroUsize::new)
                .ok_or_else(|| BoardEmbedderError::BadCount {
                    algo: algo.to_owned(),
                    key,
                    value,
                })
        };
        let resolved = resolve_provider_model(cascade, algo).map_err(config)?;
        let entry = &resolved.model;
        let dim = entry
            .require_embedding_dim(algo)
            .map_err(|_| missing("embedding_dim"))?
            .value;
        let cap = entry
            .require_max_input_tokens(algo)
            .map_err(|_| missing("max_input_tokens"))?
            .value;
        let tokenizer = entry
            .tokenizer
            .as_ref()
            .ok_or_else(|| missing("tokenizer"))?;
        let counter = TokenCounter::resolve(&tokenizer.value).map_err(|source| {
            BoardEmbedderError::Tokenizer {
                algo: algo.to_owned(),
                tokenizer: tokenizer.value.clone(),
                source,
            }
        })?;
        let batch_tokens = resolve_max_batch_tokens(cascade, entry).map_err(config)?;
        let guard = GuardConfig {
            max_input_tokens: count("max_input_tokens", cap)?.get(),
            // Absent margin is no buffer; the hard cap still refuses.
            margin: usize::try_from(entry.margin_tokens()).map_err(|_| {
                BoardEmbedderError::BadCount {
                    algo: algo.to_owned(),
                    key: "margin",
                    value: entry.margin_tokens(),
                }
            })?,
            batch: BatchLimits {
                max_batch_tokens: count("max_batch_tokens", batch_tokens.value)?,
                max_batch_items: entry
                    .max_batch_items
                    .as_ref()
                    .map(|items| count("max_batch_items", items.value))
                    .transpose()?,
                max_batch_bytes: entry
                    .max_batch_bytes
                    .as_ref()
                    .map(|bytes| count("max_batch_bytes", bytes.value))
                    .transpose()?,
            },
        };
        let api_key = match &resolved.provider.key_env_var {
            Some(name) => Some(resolve_secret_from_env(&name.value).map_err(|_| {
                BoardEmbedderError::ApiKeyUnset {
                    var: name.value.as_str().to_owned(),
                }
            })?),
            None => None,
        };
        let embedder = OpenAiCompat::new(
            resolved.provider.base_url.value.as_str(),
            resolved.route.wire_model.as_str(),
            api_key,
            Duration::from_millis(resolved.provider.timeout_ms.value.get()),
            Duration::from_millis(resolved.provider.connect_timeout_ms.value.get()),
        )
        .map_err(|source| BoardEmbedderError::Client {
            algo: algo.to_owned(),
            source,
        })?
        .into_bounded(DeclaredWidth {
            width: dim,
            request: entry.request_dimensions.as_ref().is_some_and(|r| r.value),
        });
        Ok(Self::new(embedder, guard, counter, dim))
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
        guard_embed(self.embedder.as_arc().as_ref(), texts, &self.guard, |t| {
            self.counter.count(t)
        })
        .await
        .map_err(|source| WorkError::Embedding {
            model: self.model_id().to_owned(),
            source,
        })
    }
}

/// Refuses a threshold that is not a cosine similarity, NaN included.
fn cosine(value: f64) -> Result<(), WorkError> {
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
