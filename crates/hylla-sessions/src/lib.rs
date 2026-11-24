//! Terminal sessions that outlive the app. A daemon owns each shell's PTY and
//! keeps its newest output; the app is a client that can quit, reconnect and
//! be handed what it missed. A newer daemon can take every session over from
//! an older one, so an update never ends a shell. The daemon is unix only: the
//! transport is a unix socket. The ring and the modes it keeps are not, so the
//! app's own replays on every platform use the same ones.

#[cfg(unix)]
pub mod client;
#[cfg(unix)]
pub mod daemon;
#[cfg(unix)]
mod exits;
#[cfg(unix)]
pub mod handover;
#[cfg(target_os = "macos")]
mod instance;
pub mod modes;
#[cfg(unix)]
mod process;
#[cfg(unix)]
pub mod proto;
#[cfg(unix)]
mod pty;
pub mod ring;

#[cfg(unix)]
pub mod serve;
#[cfg(unix)]
pub mod terminals;

#[cfg(unix)]
pub use client::{
    Client, ClientError, Created, Event, Parts, Watch, dismiss, handover, identify, list,
    list_closed, rename, reset_modes, set_owner, watch,
};
#[cfg(unix)]
pub use daemon::{Config, Daemon, DaemonError, leave_launcher_session};
#[cfg(unix)]
pub use process::{ClosingSession, Reaping};
#[cfg(unix)]
pub use proto::{
    AlreadyThere, Attached, Exited, Handover, HandoverResult, Identity, InputStalled, Listed, Open,
    Owner, PROTOCOL, Resize,
};
#[cfg(unix)]
pub use pty::{fork_lock, wait_exited};
pub use ring::SizeAt;
