//! The xtask library face: code a second binary target of this crate needs to
//! share with `main.rs`. Everything else stays in `main.rs`'s own modules.

// The footprint and pid-walk syscalls it reads exist only on macOS.
#[cfg(target_os = "macos")]
pub mod mutant_watch;
