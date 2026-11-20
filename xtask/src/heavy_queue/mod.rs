//! The heavy-run queue service's typed config and its pure submit check. Nothing here opens a
//! socket, keeps a queue or starts a process: the caller reads the facts, this decides.

pub mod config;
pub mod request;

pub use config::{CONFIG_FILE, Config};
pub use request::{Admitted, Denied, Facts, Request, check};
