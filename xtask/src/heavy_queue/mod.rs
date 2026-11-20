//! The heavy-run queue service's typed config, its pure submit check, its run store and its notice
//! outbox. Nothing here opens a socket, keeps a queue, starts a process or talks to the board: the
//! caller reads the facts and acts, this decides and records.

pub mod config;
// The outbox shares the store's owner-only, fsynced file writes.
#[cfg(unix)]
pub mod outbox;
pub mod request;
// The store's owner-only folders and fsyncs use Unix file modes.
#[cfg(unix)]
pub mod store;

pub use config::{Assignment, CONFIG_FILE, Config};
pub use request::{Admitted, Denied, Facts, Request, check};
