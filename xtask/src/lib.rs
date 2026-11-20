//! The xtask library face: code a second binary target of this crate needs to
//! share with `main.rs`. Everything else stays in `main.rs`'s own modules.

// The builder-run locks, shared by `cargo xtask heavy-run` and the heavy queue.
pub mod heavy_run;

// The footprint and pid-walk syscalls it reads exist only on macOS.
#[cfg(target_os = "macos")]
pub mod mutant_watch;

// The heavy-run queue service's config and submit check, for the `heavy` binary.
pub mod heavy_queue;
