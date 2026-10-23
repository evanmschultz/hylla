//! The summary half of the embedding rule: a summary is ALWAYS embedded
//! whenever one exists (DL-320 item 3), so the gated submit path takes a route
//! that produces the vector and every failure of that route STOPS the submit.
//!
//! Nothing here chooses a provider, a model or a width — all three arrive
//! already declared, exactly as they do for content.

use std::num::NonZeroU32;
use std::sync::Arc;

use async_trait::async_trait;
use hylla_llm::{BoundedEmbedder, EmbedOutcome, GuardConfig, LlmError, TokenCounter, guard_embed};
use hylla_model::NodeId;
use thiserror::Error;

/// Why one summary produced no vector.
///
/// Every arm is terminal for that submission: there is no continue-without and
/// no silent degrade, so a caller branches on the variant to report, never to
/// proceed.
#[derive(Debug, Error)]
pub enum SummaryEmbedError {
    /// The declared per-model cap refused the summary before it left the
    /// machine. Splitting a summary is structural work, not this path's.
    #[error(
        "summary for {node_id} is over the {cap}-token cap declared for model `{model}`{}",
        .tokens.map_or_else(String::new, |t| format!(" ({t} tokens)"))
    )]
    OverCap {
        /// The node whose summary was refused.
        node_id: NodeId,
        /// Locally counted tokens, absent when the provider reported the cap.
        tokens: Option<usize>,
        /// The declared effective cap.
        cap: usize,
        /// The declared model.
        model: String,
    },
    /// The declared endpoint refused, errored, or ran out its bound.
    #[error("summary embedding for {node_id} failed on model `{model}`: {source}")]
    Provider {
        /// The node whose summary was being embedded.
        node_id: NodeId,
        /// The declared model.
        model: String,
        /// The provider fault, verbatim.
        #[source]
        source: LlmError,
    },
    /// The vector cannot be filed at the declared index width.
    #[error(
        "summary embedding for {node_id} came back {actual} wide; model `{model}` is declared {expected}"
    )]
    DimensionMismatch {
        /// The node whose summary was being embedded.
        node_id: NodeId,
        /// The declared model.
        model: String,
        /// The declared width.
        expected: NonZeroU32,
        /// What the provider returned.
        actual: usize,
    },
    /// One input must yield exactly one slot; anything else breaks the
    /// index-preserving contract the whole guard rests on.
    #[error("model `{model}` returned {returned} outcome slots for one summary of {node_id}")]
    OutcomeCountMismatch {
        /// The node whose summary was being embedded.
        node_id: NodeId,
        /// The declared model.
        model: String,
        /// Slots returned.
        returned: usize,
    },
}

/// The route from an accepted summary to its vector.
///
/// A port rather than a concrete dependency because the declaration lives with
/// the host: this crate must be unable to name a provider.
#[async_trait]
pub trait SummaryEmbedder: Send + Sync {
    /// The vector for one node's accepted summary.
    ///
    /// # Errors
    /// [`SummaryEmbedError`] — every arm stops the submit.
    async fn embed_summary(
        &self,
        node_id: &NodeId,
        summary: &str,
    ) -> Result<Vec<f32>, SummaryEmbedError>;
}

/// A summary-embedding route built from an already-declared model.
///
/// TIMEOUT BOUNDING IS TYPE-LEVEL: the field is a [`BoundedEmbedder`], whose
/// ctor is crate-private to `hylla-llm`, so an unbounded embedder has no path
/// in. A hang is a silent failure, and silent is the worst case.
#[derive(Clone)]
pub struct SummaryEmbeddingRuntime {
    embedder: BoundedEmbedder,
    guard: GuardConfig,
    token_counter: TokenCounter,
    model: String,
    dimension: NonZeroU32,
}

/// Rejected summary-embedding declarations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SummaryRuntimeError {
    /// No model identity was declared.
    #[error("summary embedding model id must not be blank")]
    BlankModel,
    /// A threshold is per-model, so a declaration naming a model the injected
    /// embedder does not serve would apply the wrong cap and the wrong width.
    #[error(
        "summary embedding model id `{configured_model}` does not match injected embedder model `{embedder_model}`"
    )]
    ModelMismatch {
        /// What the caller declared.
        configured_model: String,
        /// What the embedder answers.
        embedder_model: String,
    },
}

impl SummaryEmbeddingRuntime {
    /// Bind a declared model, cap, tokenizer and width to a bounded embedder.
    ///
    /// # Errors
    /// [`SummaryRuntimeError`] for a blank or mismatched model identity.
    pub fn new(
        embedder: BoundedEmbedder,
        guard: GuardConfig,
        token_counter: TokenCounter,
        model: impl Into<String>,
        dimension: NonZeroU32,
    ) -> Result<Self, SummaryRuntimeError> {
        let model = model.into();
        if model.trim().is_empty() {
            return Err(SummaryRuntimeError::BlankModel);
        }
        let embedder_model = embedder.as_arc().model_id().to_owned();
        if model != embedder_model {
            return Err(SummaryRuntimeError::ModelMismatch {
                configured_model: model,
                embedder_model,
            });
        }
        Ok(Self {
            embedder,
            guard,
            token_counter,
            model,
            dimension,
        })
    }

    /// The declared model identity, already matched to the embedder.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The declared vector width.
    #[must_use]
    pub fn dimension(&self) -> NonZeroU32 {
        self.dimension
    }

    /// The exact injected embedder.
    #[must_use]
    pub fn embedder(&self) -> &Arc<dyn hylla_llm::Embedder> {
        self.embedder.as_arc()
    }
}

impl std::fmt::Debug for SummaryEmbeddingRuntime {
    /// Provider internals, summaries and vectors stay out of diagnostics.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SummaryEmbeddingRuntime")
            .field("model", &self.model)
            .field("dimension", &self.dimension)
            .field("guard", &self.guard)
            .field("tokenizer", &self.token_counter.tokenizer_name())
            .finish()
    }
}

#[async_trait]
impl SummaryEmbedder for SummaryEmbeddingRuntime {
    async fn embed_summary(
        &self,
        node_id: &NodeId,
        summary: &str,
    ) -> Result<Vec<f32>, SummaryEmbedError> {
        let counter = self.token_counter;
        // One summary per submit: the submit itself is the unit a caller
        // cancels, so the embed carries no cancel of its own.
        let mut outcomes = guard_embed(
            self.embedder.as_arc().as_ref(),
            &[summary],
            &self.guard,
            |text: &str| counter.count(text),
            &hylla_llm::NeverCancelled,
        )
        .await
        .map(|run| run.outcomes)
        .map_err(|source| SummaryEmbedError::Provider {
            node_id: node_id.clone(),
            model: self.model.clone(),
            source,
        })?;
        if outcomes.len() != 1 {
            return Err(SummaryEmbedError::OutcomeCountMismatch {
                node_id: node_id.clone(),
                model: self.model.clone(),
                returned: outcomes.len(),
            });
        }
        match outcomes.remove(0) {
            EmbedOutcome::Embedded(vector) => {
                let expected =
                    usize::try_from(self.dimension.get()).expect("a declared u32 width fits usize");
                if vector.len() != expected {
                    return Err(SummaryEmbedError::DimensionMismatch {
                        node_id: node_id.clone(),
                        model: self.model.clone(),
                        expected: self.dimension,
                        actual: vector.len(),
                    });
                }
                Ok(vector)
            }
            EmbedOutcome::TooLong { tokens, cap } => Err(SummaryEmbedError::OverCap {
                node_id: node_id.clone(),
                tokens,
                cap,
                model: self.model.clone(),
            }),
        }
    }
}
