//! The core daemon's ingest host: one pool of language servers and one runtime for the daemon's
//! whole life. A server an ingest started stays warm for the next ingest, and the idle timer a
//! release starts runs on this runtime, so it outlives the ask that released the server.
//!
//! Nothing asks it to ingest yet, so its pool stays empty.
//!
//! The servers are the daemon's own children on pipes, so a handover cannot pass them on: the new
//! daemon starts cold. The daemon drops this host when it serves no more, after a handover too.
//! The drop closes every kept server within [`CLOSE_BOUND`], then shuts the runtime down, which
//! cancels an ingest in flight and ends the servers its lease held.
//!
//! A daemon that a signal ends drops nothing. So the pool starts each server with a mark of its
//! own, one environment variable that names this daemon and a random nonce, and each server is
//! recorded in the data root's records folder with that nonce ([`crate::server_record`]). At its
//! start this host ends the recorded servers of a daemon that is gone, and only those that still
//! carry their mark. The drop stops that pass, so it sends no signal once the host is gone.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hylla_ingest::{LspSessionPool, ServerWatch};
use tokio::runtime::{Builder, Handle, Runtime};

use crate::server_record::{self, Clock, Owner, Processes, ReapBounds, Reaped, Records};

/// The start of every line the ingest host writes to the daemon's log.
const LINE_START: &str = "hylla-core: ingest host";

/// The worker threads of the host's runtime. An ingest overlaps its parse with its servers'
/// start, so it needs more than one; the language servers do their own indexing in their own
/// processes.
pub const INGEST_WORKERS: usize = 4;

/// How long the drop lets the kept servers close in order (shutdown, then exit). The daemon waits
/// at most [`hylla_sessions::serve::KEPT_DROP_BOUND`] for its kept value's drop, so this leaves
/// room for the runtime's shutdown inside it. A server still closing then is killed.
pub const CLOSE_BOUND: Duration = Duration::from_millis(500);

/// How long the drop waits for the runtime's tasks once the servers are closed.
const RUNTIME_SHUTDOWN: Duration = Duration::from_millis(200);

/// How the daemon ends the servers a gone daemon left.
pub const REAP_BOUNDS: ReapBounds = ReapBounds {
    term_grace: Duration::from_secs(2),
    poll: Duration::from_millis(50),
    // A handover's old daemon exits about a second after the new one starts.
    owner_wait: Duration::from_secs(30),
};

/// Where and how the host records its servers and ends those a gone daemon left.
pub struct Recording {
    /// The data root's records folder.
    pub records: Records,
    /// The process table.
    pub processes: Arc<dyn Processes>,
    /// The clock the end of a server waits by.
    pub clock: Arc<dyn Clock>,
    /// This daemon.
    pub owner: Owner,
    /// How long the end of a server waits.
    pub bounds: ReapBounds,
}

/// What a start's pass over the records is given to: the daemon logs it.
pub type ReapedFn = Box<dyn FnOnce(Reaped) + Send>;

/// How the host's pool marks each server it starts and records each set once it runs.
struct HostWatch {
    recording: Arc<Recording>,
    say: fn(&str),
}

impl ServerWatch for HostWatch {
    fn mark(&self) -> Option<(&'static str, String)> {
        let Some(nonce) = server_record::fresh_nonce() else {
            (self.say)(&line(
                "a language server starts unmarked and unrecorded: the system gave no random bytes",
            ));
            return None;
        };
        Some((
            server_record::LANGUAGE_SERVER_MARK_VAR,
            server_record::mark_value(&self.recording.owner, &nonce),
        ))
    }

    fn started(&self, servers: &[(u32, String)]) {
        let recording = &self.recording;
        // The records of servers that ended while this daemon ran go here, so they do not pile up
        // until the drop.
        server_record::prune(&recording.records, recording.processes.as_ref());
        server_record::record_started(
            &recording.records,
            recording.processes.as_ref(),
            recording.owner,
            servers,
            &|said| (self.say)(&line(said)),
        );
    }
}

/// The ingest host the daemon keeps while it serves. Dropping it closes its servers; see the
/// module's words.
pub struct IngestHost {
    runtime: Option<Runtime>,
    pool: Option<Arc<LspSessionPool>>,
    recording: Option<Arc<Recording>>,
    /// Set by the drop: the start's pass over the records sends no more signals.
    stop: Arc<AtomicBool>,
    say: fn(&str),
}

impl IngestHost {
    /// Starts the host: its runtime, and an empty pool that records each server it starts when
    /// `recording` is given. Then, on the runtime, one pass over the records ends the servers of
    /// a gone daemon and gives what it did to `reaped`. It returns before that pass ends. Each
    /// thing the host reports is one line to `say`.
    ///
    /// # Errors
    /// When the runtime cannot be made.
    pub fn start(
        recording: Option<Recording>,
        say: fn(&str),
        reaped: ReapedFn,
    ) -> io::Result<Self> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(INGEST_WORKERS)
            .thread_name("hylla-core-ingest")
            .enable_all()
            .build()?;
        let recording = recording.map(Arc::new);
        let pool = match &recording {
            Some(recording) => LspSessionPool::watched(Arc::new(HostWatch {
                recording: Arc::clone(recording),
                say,
            })),
            None => LspSessionPool::new(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(recording) = &recording {
            let pass = Arc::clone(recording);
            let stopped = Arc::clone(&stop);
            // The pass waits for a handover's old daemon to go, so it runs off the workers.
            drop(runtime.spawn_blocking(move || {
                reaped(server_record::reap_orphans(
                    &pass.records,
                    pass.processes.as_ref(),
                    pass.clock.as_ref(),
                    pass.owner,
                    pass.bounds,
                    &stopped,
                ));
            }));
        }
        Ok(Self {
            runtime: Some(runtime),
            pool: Some(pool),
            recording,
            stop,
            say,
        })
    }

    /// The pool every ingest the daemon runs shares.
    #[must_use]
    pub fn pool(&self) -> Arc<LspSessionPool> {
        Arc::clone(self.pool.as_ref().expect("the pool lives until the drop"))
    }

    /// The runtime every ingest the daemon runs, and every idle timer of its pool, runs on.
    #[must_use]
    pub fn handle(&self) -> Handle {
        self.runtime
            .as_ref()
            .expect("the runtime lives until the drop")
            .handle()
            .clone()
    }
}

impl Drop for IngestHost {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let (Some(runtime), Some(pool)) = (self.runtime.take(), self.pool.take()) else {
            return;
        };
        let (recording, say) = (self.recording.take(), self.say);
        let close = move || {
            close_pool(&runtime, pool, say);
            runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
            if let Some(recording) = recording {
                server_record::prune(&recording.records, recording.processes.as_ref());
            }
        };
        if Handle::try_current().is_ok() {
            // A runtime is neither blocked on nor dropped inside another runtime's context.
            std::thread::scope(|scope| {
                if scope.spawn(close).join().is_err() {
                    say(&line("closing its language servers panicked"));
                }
            });
        } else {
            close();
        }
    }
}

/// Closes every server `pool` keeps, in order, for at most [`CLOSE_BOUND`], then drops the
/// pool on `runtime`, which kills any server still closing. A root closed while an ingest holds
/// its servers closes them at their release, or when the runtime's shutdown drops that ingest.
fn close_pool(runtime: &Runtime, pool: Arc<LspSessionPool>, say: fn(&str)) {
    let mut roots: Vec<_> = pool
        .warm()
        .into_iter()
        .map(|warm| warm.key.source_root)
        .collect();
    roots.sort();
    roots.dedup();
    runtime.block_on(async {
        let closing = async {
            for root in &roots {
                for failure in pool.close_root(root).await {
                    say(&line(&format!(
                        "language server {} of {root} was killed past its shutdown bounds: {}",
                        failure.language, failure.cause
                    )));
                }
            }
        };
        if tokio::time::timeout(CLOSE_BOUND, closing).await.is_err() {
            say(&line(&format!(
                "its language servers did not close within {CLOSE_BOUND:?}; the rest are killed"
            )));
        }
    });
    let _inside = runtime.enter();
    drop(pool);
}

/// The ingest host the daemon serving `socket` keeps, or `None` when its runtime cannot be
/// made. It records its servers in the records folder of the data root the socket sits in. A
/// socket that is not a data root's, or a daemon whose own instance cannot be read, gets a host
/// that records nothing; one line says so.
#[must_use]
pub fn in_daemon(socket: &Path, sink: fn(&str)) -> Option<IngestHost> {
    let recording = recording_in_daemon(socket, sink);
    let reaped: ReapedFn = Box::new(move |reaped: Reaped| {
        if reaped != Reaped::default() {
            sink(&line(&reaped.line()));
        }
    });
    match IngestHost::start(recording, sink, reaped) {
        Ok(host) => Some(host),
        Err(e) => {
            sink(&line(&format!(
                "did not start; the daemon serves without it: {e}"
            )));
            None
        }
    }
}

/// Off macOS no process instance can be read, so no server is recorded or ever signalled, and
/// that is the plain case there: nothing is said.
#[cfg(not(target_os = "macos"))]
fn recording_in_daemon(_socket: &Path, _sink: fn(&str)) -> Option<Recording> {
    None
}

/// How the daemon serving `socket` records its servers; see [`in_daemon`].
#[cfg(target_os = "macos")]
fn recording_in_daemon(socket: &Path, sink: fn(&str)) -> Option<Recording> {
    use crate::server_record::{SystemClock, SystemProcesses};
    use hylla_config::DataDirs;

    match DataDirs::of_terminal_sessions_socket(socket) {
        Ok(dirs) => own(&SystemProcesses).map_or_else(
            || {
                sink(&line(
                    "records no language server: this daemon's own process instance cannot be read",
                ));
                None
            },
            |owner| {
                Some(Recording {
                    records: Records::new(dirs.language_server_records().path.into_std_path_buf()),
                    processes: Arc::new(SystemProcesses),
                    clock: Arc::new(SystemClock),
                    owner,
                    bounds: REAP_BOUNDS,
                })
            },
        ),
        Err(e) => {
            sink(&line(&format!("records no language server: {e}")));
            None
        }
    }
}

/// This process as the owner of the servers it starts.
#[cfg(target_os = "macos")]
fn own(processes: &dyn Processes) -> Option<Owner> {
    let pid = std::process::id();
    processes
        .instance(pid)
        .map(|instance| Owner { pid, instance })
}

/// `said` as one line of the daemon's log.
fn line(said: &str) -> String {
    format!("{LINE_START}: {}", said.replace('\n', "\\n"))
}
