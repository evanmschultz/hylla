//! The one integration test program of hylla-workflow; each file here is a module of it.
//!
//! Kept as its own program: `tests/e2e_golden.rs` re-runs its own program by `--exact <test name>`
//! through `current_exe`.

mod board_declaration;
mod board_evaluation;
mod hook_kinds_open_registry;
mod shipped_defaults;
mod shipped_enrich;
mod shipped_fusion;
mod stored_composites;
mod typed_step_target;
