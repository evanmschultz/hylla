//! The integration tests of `hylla-mcp`, in one test program so the crate links once.
//!
//! Kept as their own programs in `tests/`:
//! - `question_notify.rs`: it sets and removes a process-wide environment variable.

mod enrichment_prompt_per_kind;
mod lagom_policy_descriptions;
mod shipped_type_limits;
