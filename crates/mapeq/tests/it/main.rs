//! One test program for mapeq: each integration test file is a module of it.
//!
//! Kept as their own programs:
//! - `tests/determinism.rs`: it re-runs its own program by `current_exe` and `--exact <test name>`

mod minimisation;
mod planted;
