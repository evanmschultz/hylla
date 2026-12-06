//! Agent-driven enrichment substrate for Hylla: the bottom-up summary
//! pipeline.
//!
//! Two parts are pure and read no store, so they are unit-tested on their own:
//! the [`gate`] decides whether a node's containment children are all
//! satisfied (summarized or explicitly ineligible), and the [`policy`]
//! classifies which nodes are valid summary targets in the first place. The
//! crate as a whole depends on `hylla-storage`: the store-backed wiring
//! (`hylla_enrichment_context`/`hylla_submit_summary`/`hylla_enrichment_ready`)
//! in the [`handlers`] module reads and writes through it. It composes the two
//! pure seams rather than re-implementing their decisions.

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
