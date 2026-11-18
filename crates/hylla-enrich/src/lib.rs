//! Agent-driven enrichment substrate for Hylla.
//!
//! This crate holds the pure, store-independent parts of the bottom-up
//! summary pipeline: the [`gate`] that decides whether a node's containment
//! children are all satisfied (summarized or explicitly ineligible), and the
//! [`policy`] that classifies which nodes are valid summary targets in the
//! first place. Both are deliberately kept free of any `hylla-storage`
//! dependency so they are trivially unit-testable — the store-backed wiring
//! (`hylla_enrichment_context`/`hylla_submit_summary`/`hylla_enrichment_ready`)
//! lands in the [`handlers`] module and composes these two seams rather
//! than re-implementing their decisions.

pub mod gate;
pub mod handlers {
    pub mod context;
    pub mod ready;
    pub mod submit;
    pub mod summary_submit;
}
pub mod plan;
pub mod policy;
pub mod ready;
pub mod scc;
pub mod summary_embed;

pub use gate::{GateError, containment_complete};
pub use handlers::context::{
    ChildStatus, EnrichmentContext, EnrichmentStore, HandlerError, enrichment_context,
};
pub use handlers::ready::enrichment_ready;
pub use handlers::submit::{SubmitOutcome, SummarySubmission, submit_summaries};
pub use handlers::summary_submit::{
    SubmitBinding, SummaryBatch, SummaryClaims, SummaryItem, SummaryItemOutcome,
    submit_summary_batch,
};
pub use plan::{EnrichmentPlan, PlanError, Unit};
pub use policy::{
    DeclaredEligibilityPolicy, Eligibility, EligibilityError, EligibilityPolicy, IneligibleReason,
    LanguageOf,
};
pub use ready::{EnrichState, ReadyBatch, ReadyUnit};
pub use scc::{Condensation, LevelError, condense};
pub use summary_embed::{
    SummaryEmbedError, SummaryEmbedder, SummaryEmbeddingRuntime, SummaryRuntimeError,
};
