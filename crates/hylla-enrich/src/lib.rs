//! Agent-driven enrichment substrate for Hylla.
//!
//! This crate holds the pure, store-independent parts of the bottom-up
//! summary pipeline: the [`gate`] that decides whether a node's containment
//! children are all satisfied (summarized or explicitly ineligible), and the
//! [`policy`] that classifies which nodes are valid summary targets in the
//! first place. Both are deliberately kept free of any `hylla-storage`
//! dependency so they are trivially unit-testable — the store-backed wiring
//! (`hylla_enrichment_context`/`hylla_submit_summary`/`hylla_enrichment_ready`)
//! lands in a later unit's `handlers` module and composes these two seams
//! rather than re-implementing their decisions.

pub mod gate;
pub mod policy;

pub use gate::{GateError, containment_complete};
pub use policy::{DefaultEligibilityPolicy, Eligibility, EligibilityPolicy, IneligibleReason};
