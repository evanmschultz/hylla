//! One test program for hylla-sqlite: each integration test file is a module of it.
//!
//! Kept as their own programs:
//! - `tests/admission.rs`: it re-runs its own program by `current_exe` and `--exact fixture_child`

mod admitted_conn;
mod current_admission_gap;
