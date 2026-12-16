//! The model port over the board's declared embedding route.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use hylla_board_embed::{Model, ModelFailure, PortError, Prepared, TextResult};
use hylla_config::Cascade;
use hylla_ingest::ContentRuntimeError;
use hylla_llm::{
    EmbedOutcome, EmbeddingHookError, EmbeddingRequestObserver, EmbeddingRequestReport, LlmError,
};

use super::declaration::Declaration;
use crate::BoardEmbedder;

/// Builds the embedder a declaration names.
pub trait EmbedderSource: Send + Sync {
    /// The embedder `models.<algo>` declares in `cascade`, reporting every
    /// HTTP attempt to `observer`.
    ///
    /// # Errors
    /// The declaration does not resolve, or its key variable is unset.
    fn embedder(
        &self,
        cascade: &Cascade,
        algo: &str,
        observer: Arc<dyn EmbeddingRequestObserver>,
    ) -> Result<BoardEmbedder, ContentRuntimeError>;
}

/// The one embedding route every surface embeds by. The key is read where
/// that route reads it, from the program's environment or, when its host
/// turned that on, a new terminal's, and never kept here.
pub struct DeclaredEmbedders;

impl EmbedderSource for DeclaredEmbedders {
    fn embedder(
        &self,
        cascade: &Cascade,
        algo: &str,
        observer: Arc<dyn EmbeddingRequestObserver>,
    ) -> Result<BoardEmbedder, ContentRuntimeError> {
        let declared = hylla_ingest::content_runtime::resolve_declared_embedder_with_observer(
            cascade, algo, observer,
        )?;
        Ok(BoardEmbedder::new(
            declared.embedder,
            declared.guard,
            declared.counter,
            declared.dim.value,
        ))
    }
}

/// Every HTTP attempt the model adapter made, failed ones included.
#[derive(Debug, Default)]
pub struct RequestCounts {
    attempts: AtomicU64,
    texts: AtomicU64,
    completed: AtomicU64,
}

impl RequestCounts {
    /// Requests admitted to the HTTP boundary: each one is about to be sent.
    #[must_use]
    pub fn attempts(&self) -> u64 {
        self.attempts.load(Ordering::Acquire)
    }

    /// Texts in those requests, a text sent twice counted twice.
    #[must_use]
    pub fn texts(&self) -> u64 {
        self.texts.load(Ordering::Acquire)
    }

    /// Attempts that came back, with an answer or an error. One dropped
    /// mid-flight is an attempt that never completes.
    #[must_use]
    pub fn completed(&self) -> u64 {
        self.completed.load(Ordering::Acquire)
    }
}

impl EmbeddingRequestObserver for RequestCounts {
    fn admit(&self, inputs: &[&str]) -> Result<(), EmbeddingHookError> {
        self.attempts.fetch_add(1, Ordering::AcqRel);
        self.texts.fetch_add(
            u64::try_from(inputs.len()).unwrap_or(u64::MAX),
            Ordering::AcqRel,
        );
        Ok(())
    }

    fn observe(&self, report: &EmbeddingRequestReport) -> Result<(), EmbeddingHookError> {
        self.completed
            .fetch_add(report.http_requests, Ordering::AcqRel);
        Ok(())
    }
}

/// Sorts a failed request: one this request's content may cause, one that
/// looks like the provider failing every text alike, or one where the
/// provider says to come back later (status 429, a rate limit; 503,
/// overloaded; 502 and 504, a gateway that cannot reach the provider behind
/// it). For the first two, a piece that fails alone may be charged a try
/// under the worker's charge rule, a bounded retry policy and not a finding
/// of cause. The last pauses the provider with no probe and no try, because
/// a tiny probe can pass a limit a long text meets. The reason names the
/// class only, never the key, the texts or the provider's body.
#[must_use]
pub fn failure_class(error: &LlmError) -> ModelFailure {
    let wide = |reason: &str| ModelFailure::ProviderWide {
        reason: reason.to_owned(),
    };
    let request = |reason: &str| ModelFailure::Request {
        reason: reason.to_owned(),
    };
    match error {
        LlmError::Status { status, .. } if matches!(*status, 400 | 413 | 422) => {
            ModelFailure::Request {
                reason: format!("the provider refused this request (status {status})"),
            }
        }
        LlmError::Status { status, .. } if matches!(*status, 429 | 502 | 503 | 504) => {
            ModelFailure::Later {
                reason: format!("the provider asked to come back later (status {status})"),
            }
        }
        LlmError::Status { status, .. } => ModelFailure::ProviderWide {
            reason: format!("the provider answered status {status}"),
        },
        LlmError::Transport(_) => wide("the provider could not be reached"),
        LlmError::Timeout { .. } => request("the provider did not answer in its declared time"),
        LlmError::Decode(_) | LlmError::EmptyResult(_) => {
            request("the provider's answer could not be read")
        }
        LlmError::WidthMismatch { .. } => wide("the provider's vectors are not the declared width"),
        LlmError::ApiKeyUnavailable { .. } => wide("the embedding API key is missing"),
        LlmError::EmbeddingAdmission(_) => ModelFailure::NotSent,
        LlmError::EmbeddingObserver { .. } => wide("the request count could not be kept"),
        _ => wide("the embedding route failed"),
    }
}

/// The model the worker is bound to under its lease.
struct Bound {
    generation: String,
    embedder: BoardEmbedder,
}

/// The board's embedding model, bound to one generation at a time.
pub struct BoardModel<E> {
    declaration: Declaration,
    source: E,
    requests: Arc<RequestCounts>,
    bound: Mutex<Option<Arc<Bound>>>,
}

impl<E: EmbedderSource> BoardModel<E> {
    pub(crate) fn new(declaration: Declaration, source: E) -> Self {
        Self {
            declaration,
            source,
            requests: Arc::new(RequestCounts::default()),
            bound: Mutex::new(None),
        }
    }

    /// The totals of every HTTP attempt this model made.
    #[must_use]
    pub fn requests(&self) -> Arc<RequestCounts> {
        Arc::clone(&self.requests)
    }

    fn bind(&self, bound: Option<Arc<Bound>>) -> Result<(), PortError> {
        *self
            .bound
            .lock()
            .map_err(|_| PortError::new("the model lock was poisoned"))? = bound;
        Ok(())
    }

    fn bound_to(&self, generation: &str) -> Option<Arc<Bound>> {
        let bound = self.bound.lock().ok()?.clone()?;
        (bound.generation == generation).then_some(bound)
    }
}

fn outcome(outcome: EmbedOutcome) -> TextResult {
    match outcome {
        EmbedOutcome::Embedded(vector) => TextResult::Vector(vector),
        EmbedOutcome::TooLong { .. } => TextResult::TooLong,
    }
}

/// Transfers guard outcomes even when the worker drops the adapter mid-request.
struct GuardSlots<'a> {
    outcomes: Vec<Option<EmbedOutcome>>,
    destination: &'a mut [Option<TextResult>],
}

impl Drop for GuardSlots<'_> {
    fn drop(&mut self) {
        for (slot, result) in self.destination.iter_mut().zip(self.outcomes.drain(..)) {
            *slot = result.map(outcome);
        }
    }
}

struct Permission<'a> {
    call: &'a dyn hylla_board_embed::Admission,
    dispatched: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl hylla_llm::traits::RequestAdmission for Permission<'_> {
    async fn admit(&self) -> Result<(), EmbeddingHookError> {
        self.dispatched.store(false, Ordering::Release);
        if !self.call.admit().await {
            return Err(EmbeddingHookError::AdmissionRefused);
        }
        Ok(())
    }

    fn dispatch(&self) -> Result<(), EmbeddingHookError> {
        if !self.call.dispatch() {
            return Err(EmbeddingHookError::AdmissionRefused);
        }
        self.dispatched.store(true, Ordering::Release);
        Ok(())
    }
}

#[async_trait]
impl<E: EmbedderSource> Model for BoardModel<E> {
    async fn prepare(&self, generation: &str) -> Result<Prepared, PortError> {
        self.bind(None)?;
        let current = self
            .declaration
            .current()
            .await?
            .ok_or_else(|| PortError::new("board embedding is off"))?;
        if current.generation != generation {
            return Err(PortError::new(
                "the declared board model changed since this turn read it",
            ));
        }
        hylla_ingest::content_runtime::ask_key_off_runtime(&current.cascade, &current.algo).await;
        let observer: Arc<dyn EmbeddingRequestObserver> =
            Arc::<RequestCounts>::clone(&self.requests);
        match self
            .source
            .embedder(&current.cascade, &current.algo, observer)
        {
            Ok(embedder) => {
                self.bind(Some(Arc::new(Bound {
                    generation: generation.to_owned(),
                    embedder,
                })))?;
                Ok(Prepared::Ready)
            }
            Err(ContentRuntimeError::ApiKeyEnvVarUnset { .. }) => Ok(Prepared::NoKey),
            Err(error) => Err(PortError::new(format!(
                "the board model can't be used: {}",
                error.explain()
            ))),
        }
    }

    /// Dropping the returned future drops the HTTP request with it.
    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
        admission: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<TextResult>, ModelFailure> {
        let mut slots = vec![None; texts.len()];
        match self
            .embed_into(generation, texts, timeout_ms, admission, &mut slots)
            .await
        {
            Ok(()) => Ok(slots
                .into_iter()
                .map(|slot| slot.expect("guard answered every input"))
                .collect()),
            Err(cause) if slots.iter().any(Option::is_some) => Err(ModelFailure::Partial {
                slots,
                cause: Box::new(cause),
            }),
            Err(cause) => Err(cause),
        }
    }

    async fn embed_into(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
        admission: &dyn hylla_board_embed::Admission,
        destination: &mut [Option<TextResult>],
    ) -> Result<(), ModelFailure> {
        assert_eq!(texts.len(), destination.len());
        let Some(bound) = self.bound_to(generation) else {
            return Err(ModelFailure::OtherModel);
        };
        let limit = Duration::from_millis(u64::try_from(timeout_ms).unwrap_or(0));
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let permission = Permission {
            call: admission,
            dispatched: false.into(),
        };
        let mut slots = GuardSlots {
            outcomes: vec![None; refs.len()],
            destination,
        };
        match tokio::time::timeout(
            limit,
            bound
                .embedder
                .embed_admitted(&refs, &permission, &mut slots.outcomes),
        )
        .await
        {
            Err(_) if !permission.dispatched.load(Ordering::Acquire) => Err(ModelFailure::NotSent),
            Err(_) => Err(ModelFailure::Request {
                reason: format!("the model did not answer in {timeout_ms} ms"),
            }),
            Ok(result) => result.map_err(|error| failure_class(&error)),
        }
    }
}
