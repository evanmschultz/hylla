//! The integration tests of `hylla-core`, in one test program so the crate links once.
//!
//! Kept as their own programs in `tests/`:
//! - `entry.rs`: it starts its own program again (`current_exe`, `--exact`) as its daemon.
//! - `launch_in_tab.rs`: it starts its own program again (`current_exe`, `--exact`) as its daemon.
//! - `open_and_type.rs`: it starts its own program again (`current_exe`, `--exact`) as its daemon.
//! - `settings_starts.rs`: it starts its own program again (`current_exe`, `--exact`) as its daemon.

#[cfg(unix)]
mod host;
#[cfg(target_os = "macos")]
mod ingest_ask;
#[cfg(target_os = "macos")]
mod ingest_host;
#[cfg(unix)]
mod launch_ask;
#[cfg(unix)]
mod launch_line_shells;
#[cfg(unix)]
mod release_daemon;
// The name-lock read a launch's save needs exists only on macOS.
#[cfg(target_os = "macos")]
mod terminal_end;
