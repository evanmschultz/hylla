//! The heavy-run queue service: its typed config, its pure submit check, its requester identity,
//! its run store, its notice outbox, its socket protocol and client, the builder slots it takes,
//! and the service that queues runs and hands each admitted one to a runner. Nothing here talks to
//! the board: a holder's client writes its own notices. A runner starts runs; the one runner here,
//! the fixture runner, starts only its reviewed fixture job, as fixture proof.

pub mod config;
// The production facts reader implements the macOS-only service's trait.
#[cfg(target_os = "macos")]
pub mod facts;
// Fixture proof only: a runner of one reviewed job shape under Seatbelt, kqueue and libproc,
// beside the macOS-only service.
#[cfg(target_os = "macos")]
pub mod fixture_runner;
// Only the Unix socket protocol and service use it, and its test-only issuer draws credentials
// from /dev/urandom through the store.
#[cfg(unix)]
pub mod identity;
// The production slots: heavy-run's lock folders, with the free-space check through libc's
// statvfs, the macOS-only dependency.
#[cfg(target_os = "macos")]
pub mod lock_slots;
// The outbox shares the store's owner-only, fsynced file writes.
#[cfg(unix)]
pub mod outbox;
// Opens the store and the outbox together, so one service owns both.
#[cfg(unix)]
pub mod owned;
// The protocol and client speak over a Unix socket.
#[cfg(unix)]
pub mod protocol;
pub mod request;
// Each run's owned folders, made and removed with Unix file modes.
#[cfg(unix)]
pub mod run_home;
// The peer check reads getpeereid, through the macOS-only libc dependency.
#[cfg(target_os = "macos")]
pub mod service;
// The store's owner-only folders and fsyncs use Unix file modes.
#[cfg(unix)]
pub mod store;

pub use config::{Assignment, CONFIG_FILE, Config};
pub use request::{Admitted, Denied, Facts, JobsCap, Request, check};
