//! The one core daemon's entry: the terminal-session daemon, with the core's host started inside
//! the same process.
//!
//! This crate sits above the terminal daemon (`hylla-sessions`) and the runtime
//! (`hylla-runtime`), so neither of them depends on the other. `hylla-mcp` uses the terminal
//! daemon, and it reaches neither the runtime nor this crate.
//!
//! The hook starts the core's host with one piece: the audit retention, which prunes the data
//! root's `audit.db` by the declared `audit.retention_days` at the host's start and once a day.
//! The hook returns at once and starts the host on a thread of its own. A start that fails is
//! one line in the daemon's log and is tried again a bounded number of times, as [`core_hook`]
//! says; then one line says the daemon serves without a core host until it restarts. Limits the
//! host refuses end the tries at the first.
//!
//! The crate also holds the one step that needs both sides, the launch of an agent into a tab
//! ([`launch_in_tab()`]): it saves the agent's record, writes its prompt to a private file, opens
//! the tab in the daemon and types the launch command. [`SettingsStarts`] gives that launch the
//! agents' records in the settings database (`hylla-settings`), through the runtime's own draw.
//!
//! The hook also starts the daemon's ingest host ([`IngestHost`]): one pool of language servers
//! and one runtime for the daemon's whole life, so a server stays warm between ingests. It records
//! each server it starts, so the next daemon on the same data root can end the servers of one that
//! died without closing them.
//!
//! The hook also sets the daemon's ingest handler ([`IngestAsks`]). An ingest ask that reaches
//! the daemon's socket is checked (no embedding key needed, no ingest of that artifact and branch
//! already running) and run on the ingest host's runtime with its pool. An ask from another build
//! runs too, with the daemon's own ingest code; the answer names the daemon's build. The
//! daemon's runner is not wired to the pipeline yet ([`NotWired`]), and no client sends the ask.
//!
//! The hook also sets the daemon's launch handler. A launch ask that reaches the daemon's socket
//! opens a tab and launches an agent of a stored type in it, through that same launch, while the
//! core's host runs; it is refused while none runs. The daemon serves only its own user, so the
//! handler takes no name as a permission.
//!
//! The hook also sets the daemon's exit handler. When a terminal of the daemon ends, the agent
//! whose record holds that terminal has ended: its record is ended and its name is free to be
//! drawn again, on the core host's runtime while it runs.
//!
//! The installed app and its daemon program call these entries. Both are built so panics unwind,
//! and refuse to compile otherwise: in a build with `panic = "abort"`, a panic in the core ends
//! the daemon and every terminal with it.
//!
//! The `start-fault` feature makes the host's start panic on demand, so a release build can prove
//! the daemon serves on. A build that ships never turns it on.
//!
//! The daemon is unix only, so this crate is too.
//!
//! [`core_hook`]: crate::core_hook

#[cfg(unix)]
mod board_notice;
#[cfg(unix)]
mod entry;
#[cfg(unix)]
mod ingest_ask;
#[cfg(unix)]
mod ingest_host;
#[cfg(target_os = "macos")]
pub mod keeper;
#[cfg(unix)]
mod launch_ask;
#[cfg(unix)]
mod launch_in_tab;
#[cfg(unix)]
mod launch_line;
#[cfg(unix)]
mod open_and_type;
#[cfg(unix)]
pub mod server_record;
#[cfg(unix)]
mod settings_starts;
#[cfg(unix)]
mod terminal_end;

#[cfg(unix)]
pub use entry::{app_entry, core_hook, main_from};
#[cfg(unix)]
pub use hylla_runtime::check_agent_hosts;
#[cfg(unix)]
pub use ingest_ask::{
    BUSY_CODE, IngestAsks, IngestJob, IngestRun, IngestRunner, NEEDS_A_KEY_CODE, NEEDS_A_KEY_WORDS,
    NOT_WIRED_CODE, NOT_WIRED_WORDS, NotWired, STOPPED_CODE, check_key,
};
#[cfg(unix)]
pub use ingest_host::IngestHost;
#[cfg(unix)]
pub use launch_in_tab::{
    AgentStarts, CallRefusal, Launch, LaunchRequest, PROMPT_FOLDER, Receipt, Refusal, Removal,
    RemovalFailed, SaveRefused, Saved, StartRefused, Terminal, Undone, Unstarted, WordFault,
    launch_in_tab,
};
#[cfg(unix)]
pub use launch_line::{LaunchLineError, launch_line};
#[cfg(unix)]
pub use open_and_type::{Outcome, Reason, open_and_type};
#[cfg(unix)]
pub use settings_starts::{
    OneStart, PreviewParts, RecordJob, RunRecordJob, SettingsStarts, TellUnheard, Unheard,
};

#[cfg(unix)]
#[doc(hidden)]
pub use entry::{
    Backoff, HostState, KeptHost, SpawnFn, core_hook_with, core_hook_with_account, kept_host,
    kept_host_with,
};
#[cfg(unix)]
#[doc(hidden)]
pub use ingest_host::{CLOSE_BOUND, INGEST_WORKERS, REAP_BOUNDS, ReapedFn, Recording, in_daemon};
#[cfg(unix)]
#[doc(hidden)]
pub use launch_ask::AccountFn;
