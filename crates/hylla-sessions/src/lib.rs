//! Terminal sessions that outlive the app. A daemon owns each shell's PTY and
//! keeps its newest output; the app is a client that can quit, reconnect and
//! be handed what it missed. A newer daemon can take every session over from
//! an older one, so an update never ends a shell. Unix only: the transport is
//! a unix socket.

#![cfg(unix)]

pub mod client;
pub mod daemon;
mod exits;
pub mod handover;
pub mod proto;
mod pty;
mod ring;

pub mod serve;

pub use client::{Client, ClientError, Event, Parts, dismiss, handover, identify, list};
pub use daemon::{Config, Daemon, DaemonError, leave_launcher_session};
pub use proto::{
    Attached, Exited, Handover, HandoverResult, Identity, InputStalled, Listed, Open, PROTOCOL,
    Resize,
};
