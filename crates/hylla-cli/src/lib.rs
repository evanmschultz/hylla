//! Library surface for the `hylla` binary.
//!
//! Split out from `main.rs` (rather than keeping everything in the bin)
//! so the command tree's own logic is directly unit/integration-testable —
//! `tests/*.rs` and `main.rs` both go through this crate's public API,
//! never re-implement it.

pub mod cmd;
pub mod failure;
pub mod host;
pub mod report;
