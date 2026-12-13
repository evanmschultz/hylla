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
#[cfg(all(unix, debug_assertions))]
mod fixture;
#[cfg(unix)]
pub mod handover;
pub mod ids;
#[cfg(unix)]
pub mod ingest;
#[cfg(target_os = "macos")]
pub mod instance;
#[cfg(unix)]
pub mod launch;
pub mod modes;
#[cfg(unix)]
mod place;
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
mod socket_state;
#[cfg(unix)]
pub mod terminals;

#[cfg(unix)]
pub use client::{
    AgentEndedError, AgentLaunchError, Client, ClientError, Created, Event, Gone, IngestAskError,
    Parts, Watch, agent_ended, agent_launch, dismiss, handover, identify, ingest, list,
    list_closed, rename, reset_modes, set_owner, terminal_start, watch,
};
#[cfg(unix)]
pub use daemon::{Config, Daemon, DaemonError, leave_launcher_session};
#[cfg(unix)]
pub use process::{ClosingSession, Reaping, wait_exit_unreaped};
#[cfg(unix)]
pub use proto::{
    AGENT_ENDED_BOUND, AGENT_LAUNCH_BOUND, AgentEndedAnswer, AgentEndedAsk, AgentLaunchAnswer,
    AgentLaunchAsk, AlreadyThere, Attached, Exited, Handover, HandoverResult, INGEST_BEAT,
    INGEST_BUILD, INGEST_FRAME_BOUND, INGEST_IDLE_BOUND, Identity, IngestAnswer, IngestAnswered,
    IngestAsk, IngestAskMode, IngestProgress, InputStalled, LAUNCH_EDIT_KEYS,
    LAUNCH_EDIT_REFUSED_CODE, LAUNCH_EDIT_REFUSED_WORDS, Listed, NOT_HOSTED_CODE, Open, Owner,
    PROTOCOL, Resize, TerminalStartAnswer, TerminalStartAsk,
};
#[cfg(unix)]
pub use pty::{fork_lock, wait_exited};
pub use ring::SizeAt;
