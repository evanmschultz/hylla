//! The one core daemon's entry: the terminal-session daemon, with the core's host started inside
//! the same process.
//!
//! This crate sits above the terminal daemon (`hylla-sessions`) and the runtime
//! (`hylla-runtime`), so neither of them depends on the other. `hylla-mcp` uses the terminal
//! daemon, and it reaches neither the runtime nor this crate.
//!
//! Today the hook starts the core's host on an empty registry: no piece is registered, so the host
//! only says it started, wakes and stops. Nothing outside this crate's tests calls its entries yet.
//! The installed app and its daemon program keep the terminal daemon's own entry until the
//! developer has seen the panic measure: in a build with `panic = "abort"`, a panic in the core
//! ends the daemon and every terminal with it.
//!
//! The daemon is unix only, so this crate is too.

#[cfg(unix)]
mod entry;

#[cfg(unix)]
pub use entry::{app_entry, core_hook, main_from};

#[cfg(unix)]
#[doc(hidden)]
pub use entry::{core_hook_with, kept_host};
