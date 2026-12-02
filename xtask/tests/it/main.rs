//! One test program for xtask: each integration test file is a module of it.
//!
//! Kept as their own programs:
//! - `tests/constitution.rs`: its board fixture re-runs this program by `current_exe` and
//!   `--exact board_install::mcp_fixture_process`.
//! - `tests/heavy_queue_service.rs`: a deadline group in `.config/nextest.toml` selects it by
//!   program name, and `xtask/src/heavy_queue` and the docs name it.
//! - `tests/nextest_groups.rs`: other branches select it by `binary(=nextest_groups)`.
//! - `tests/heavy_queue_fixture.rs`, `tests/heavy_serve_fixture.rs` and
//!   `tests/heavy_queue_restart.rs`: fixture programs with their own `[[test]]` entry and `test = false` in `Cargo.toml`.

mod gate_scope;
#[cfg(target_os = "macos")]
mod mutant_watch;
mod workspace_root;
