//! The xtask library face: code a second binary target of this crate needs to
//! share with `main.rs`. Everything else stays in `main.rs`'s own modules.

// The builder-run locks, shared by `cargo xtask heavy-run` and the heavy queue.
pub mod heavy_run;

// The footprint and pid-walk syscalls it reads exist only on macOS.
#[cfg(target_os = "macos")]
pub mod mutant_watch;

// The gate checkout and heavy queue identify a process by pid and start time.
#[cfg(target_os = "macos")]
pub mod proc_probe;

// The heavy-run queue service and its client, for the `heavy` binary.
pub mod heavy_queue;

// The Tauri crates' manifests and build folders, which the ci-jobs and the heavy queue both name.
pub mod tauri_crates;
