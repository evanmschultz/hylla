//! LLM seam for Hylla: embedder, chat model, and analogy judge ports.
//!
//! Hylla is a deterministic PROVIDER, not an agent harness (SPEC 1.1.20) —
//! this crate is the narrow seam where a model call is unavoidable: embedding
//! concept summaries for the analogy prefilter and judging cross-domain
//! analogy pairs. `traits` defines the abstract ports; `openai_compat` is the
//! openai-compat HTTP adapter (`/v1/embeddings` + `/v1/chat/completions`) —
//! a user-configured backend, NOT an implicit default (DL-41 / SPEC §7.7:
//! fail-loud when unset). Other crates (`hylla-concept`, `hylla-enrich`)
//! depend on only through the traits, never this module directly.

pub mod batch;
pub mod bounded;
pub mod conversation;
pub mod embedding_report;
pub mod fallback;
pub mod fence;
pub mod flow;
pub mod guard;
pub mod openai_compat;
pub mod prompts;
pub mod token_counter;
pub mod traits;

pub use batch::{BatchLimits, ItemCost, plan_batches};
pub use bounded::BoundedEmbedder;
pub use conversation::{
    AssistantMessage, ConversationCompletion, ConversationMessage, ConversationRequest, ToolCall,
    ToolDefinition,
};
pub use embedding_report::{
    EmbeddingHookError, EmbeddingRequestObserver, EmbeddingRequestOutcome, EmbeddingRequestReport,
    EmbeddingUsage,
};
pub use fallback::{
    FallbackAction, FallbackEvent, FallbackField, FallbackMatrixError, FallbackPolicy,
    MAX_RESUMMARIZE_ATTEMPTS, resolve_fallback,
};
pub use fence::{HYLLA_DATA_CLOSE, HYLLA_DATA_OPEN, fence_untrusted};
pub use flow::{
    BackoffPolicy, BackoffRecord, CancelSignal, FlowPolicy, FlowPolicyError, FlowReport,
    LimitChange, NeverCancelled, PressureCause, WaitRule,
};
pub use guard::{EmbedOutcome, GuardConfig, GuardRun, guard_embed};
pub use openai_compat::{Completion, DeclaredWidth, OpenAiCompat, Usage};
pub use prompts::{PromptError, Template};
pub use token_counter::{CL100K_BASE, TokenCounter};
pub use traits::{
    AnalogyJudge, ChatModel, ConceptCard, DescriptorScope, Embedded, Embedder, LlmError,
    ProviderSignals, RetryAfter, Verdict,
};
