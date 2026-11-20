//! The heavy-run queue service's typed config, its pure submit check and its run store. Nothing
//! here opens a socket, keeps a queue or starts a process: the caller reads the facts and acts,
//! this decides and records.

pub mod config;
pub mod request;
// The store's owner-only folders and fsyncs use Unix file modes.
#[cfg(unix)]
pub mod store;

pub use config::{CONFIG_FILE, Config};
pub use request::{Admitted, Denied, Facts, Request, check};
