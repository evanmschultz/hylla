//! What the core does when a terminal of its daemon ends: the agent whose record holds that
//! terminal has ended, so its record is ended and its name can be drawn again, through
//! [`hylla_runtime::agent_end::terminal_has_ended`]. A terminal no agent's record holds changes
//! nothing.
//!
//! The daemon tells each session's end to the handler this module makes. The handler is set once
//! the host's start has settled, and the daemon keeps the ends told before then for it. The
//! handler hands one job to the core host's runtime and returns at once. While no host runs (its
//! tries ended without one, or it died), the end is one line in the daemon's log, and a record
//! that holds the terminal stays as it is.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use hylla_config::{DataDirs, ResolvedPath};
use hylla_runtime::agent_end::terminal_has_ended;
use hylla_sessions::proto::Exited;
use hylla_sessions::serve::{ExitHandler, ExitSlot};
use hylla_settings::{AgentExit, SettingsDb};
use tokio::sync::OnceCell;

use crate::entry::{KeptHost, Runner, Runtimes};
use crate::launch_ask::open_budget;

/// Ends the record that holds a terminal: the settings database in the daemon, a fake in a test.
pub(crate) trait Records: Send + Sync + 'static {
    /// Ends the record of the living or lost agent that holds `terminal`, keeping
    /// `exit` (see [`exit_of`]), and gives its short id; `None` when no agent holds it.
    fn end_holder(
        &self,
        terminal: String,
        exit: AgentExit,
    ) -> impl Future<Output = Result<Option<String>, String>> + Send;
}

/// The end a record keeps when its terminal's shell ended as `exited`. This path sees the shell,
/// never the agent's program, so it never writes an exit code: a shell that exited by itself
/// says nothing of how the program ended (`hylla launch` may have been killed while its shell
/// lived on), so the end is unknown. A signal that ended the shell, as a closed tab sends, is
/// the end this path knows, so the record keeps that signal; the program under it may still be
/// stopping, and `hylla launch` writes the program's own end over it once it has one.
fn exit_of(exited: Exited) -> AgentExit {
    match exited.signal {
        Some(signal) => AgentExit::Signalled(signal),
        None => AgentExit::Unknown,
    }
}

/// An open of the settings database.
type Opening = Pin<Box<dyn Future<Output = Result<SettingsDb, String>> + Send>>;

/// How [`Stored`] opens the settings database at a path that exists.
type Open = fn(ResolvedPath) -> Opening;

/// Opens the existing settings database at `path` under the launch's lock budget; it never makes
/// the file.
fn open_existing(path: ResolvedPath) -> Opening {
    Box::pin(async move {
        SettingsDb::open_existing_with_lock_budget(&path.path, open_budget())
            .await
            .map_err(|e| e.to_string())
    })
}

/// The settings database of the daemon's data root, opened once on the first end that finds the
/// file and kept for the handler's life, so a window that closes many tabs at once opens it once.
pub(crate) struct Stored {
    settings_db: ResolvedPath,
    opened: OnceCell<SettingsDb>,
    open: Open,
}

impl Stored {
    /// The settings database of the data root the daemon's `socket` is in.
    pub(crate) fn of(socket: &Path) -> Result<Self, String> {
        let dirs = DataDirs::of_terminal_sessions_socket(socket).map_err(|e| e.to_string())?;
        Ok(Self::opened_by(dirs.settings_db, open_existing))
    }

    fn opened_by(settings_db: ResolvedPath, open: Open) -> Self {
        Self {
            settings_db,
            opened: OnceCell::new(),
            open,
        }
    }

    /// The opened database, opening it now if this is the first need; `None` while the file is
    /// missing, as a missing file holds no record. A failed open is tried again at the next end.
    async fn settings(&self) -> Result<Option<&SettingsDb>, String> {
        if let Some(settings) = self.opened.get() {
            return Ok(Some(settings));
        }
        if !matches!(self.settings_db.path.as_std_path().try_exists(), Ok(true)) {
            return Ok(None);
        }
        self.opened
            .get_or_try_init(|| (self.open)(self.settings_db.clone()))
            .await
            .map(Some)
    }
}

impl Records for Stored {
    async fn end_holder(
        &self,
        terminal: String,
        exit: AgentExit,
    ) -> Result<Option<String>, String> {
        let Some(settings) = self.settings().await? else {
            return Ok(None);
        };
        terminal_has_ended(settings, &terminal, SystemTime::now(), exit)
            .await
            .map(|ended| ended.map(|record| record.agent.short_id.as_str().to_owned()))
            .map_err(|e| e.to_string())
    }
}

/// Sets the daemon's exit handler on `slot`, [`handler`] over `records`, once the start of
/// `host` has settled: at once when it already has, else on the host's starter thread as it
/// settles. Until then the slot keeps each end, so an end told before the host runs reaches the
/// records once it runs, rather than finding no host. The slot's own queue holds them, bounded
/// and in order, so the handler keeps no second one. A slot that already has a handler keeps
/// it, with one line to `sink`.
pub(crate) fn answer_once_settled<R: Records>(
    host: &KeptHost,
    slot: ExitSlot,
    records: R,
    sink: fn(&str),
) {
    let ends = handler(host.runtimes(), records, sink);
    host.when_settled(Box::new(move || set(&slot, ends, sink)));
}

/// The exit handler of a daemon whose agent records cannot be found, for `why`: each end is one
/// line that says its record cannot be written and why.
pub(crate) fn unwritable(why: String, sink: fn(&str)) -> ExitHandler {
    Box::new(move |session: &str, _: Exited| {
        sink(&format!(
            "hylla-core: terminal {session} ended; an agent record that holds it cannot be \
             written, as the daemon found no data root: {why}"
        ));
    })
}

/// Sets `ends` on `slot`, or writes one line when a handler was set before.
pub(crate) fn set(slot: &ExitSlot, ends: ExitHandler, sink: fn(&str)) {
    if slot.answer_with(ends).is_err() {
        sink("hylla-core: an exit handler was already set; this one is not used");
    }
}

/// The daemon's exit handler: each session's end, and how it ended, goes to `records` on the
/// host's runtime, found through `runtimes` at each end, and what came of it is one line to
/// `sink`.
pub(crate) fn handler<R: Records>(runtimes: Runtimes, records: R, sink: fn(&str)) -> ExitHandler {
    let records = Arc::new(records);
    Box::new(move |session: &str, exited: Exited| {
        tell(runtimes.runner(), &records, session, exit_of(exited), sink);
    })
}

/// Hands the end of `session`, as `exit`, to `run`, or writes one line when no host runs.
fn tell<R: Records>(
    run: Option<Runner>,
    records: &Arc<R>,
    session: &str,
    exit: AgentExit,
    sink: fn(&str),
) {
    let Some(run) = run else {
        sink(&format!(
            "hylla-core: terminal {session} ended while no core host runs; an agent record that \
             holds it stays as it is"
        ));
        return;
    };
    let records = Arc::clone(records);
    let session = session.to_owned();
    run(Box::pin(async move {
        let outcome = records.end_holder(session.clone(), exit).await;
        sink(&line_of(&session, outcome));
    }));
}

/// The log line of the end of `session`. An end no record held has its line too, so a settings
/// database replaced under the daemon, where every holder reads as missing, shows in the log.
fn line_of(session: &str, outcome: Result<Option<String>, String>) -> String {
    match outcome {
        Ok(None) => format!("hylla-core: terminal {session} ended; no agent record holds it"),
        Ok(Some(short_id)) => format!(
            "hylla-core: terminal {session} ended, so the agent record {short_id} is ended and \
             its name is free"
        ),
        Err(why) => format!(
            "hylla-core: terminal {session} ended, and the agent record that holds it could not \
             be ended: {why}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    use hylla_runtime::core_host::{CoreHost, HostLimits};
    use hylla_sessions::serve::Start;

    use super::*;
    use crate::entry::{Backoff, HostState, SpawnFn, kept_host_with};
    use crate::settings_starts::RecordJob;

    thread_local! {
        /// The lines the sink was given on this thread. The fake runner runs each job here.
        static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn to_lines(line: &str) {
        LINES.with(|lines| lines.borrow_mut().push(line.to_owned()));
    }

    /// The records of a test: they keep each terminal asked about, with its exit, and give one
    /// answer.
    struct Fake {
        asked: Mutex<Vec<(String, AgentExit)>>,
        answer: Result<Option<String>, String>,
    }

    impl Records for Fake {
        async fn end_holder(
            &self,
            terminal: String,
            exit: AgentExit,
        ) -> Result<Option<String>, String> {
            self.asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((terminal, exit));
            self.answer.clone()
        }
    }

    /// A terminal's end becomes the exit its record keeps: the signal that ended the shell (a
    /// closed tab), else unknown. Fails when the shell's own exit code is kept as the program's,
    /// which would read a person's later `exit` as a clean end, or when a signal is lost.
    #[test]
    fn a_terminal_end_becomes_the_exit_its_record_keeps() {
        for (case, code, signal, kept) in [
            ("the shell exited 0", Some(0), None, AgentExit::Unknown),
            ("the shell exited 1", Some(1), None, AgentExit::Unknown),
            ("a hang-up", None, Some(1), AgentExit::Signalled(1)),
            ("a hard close", None, Some(9), AgentExit::Signalled(9)),
            ("neither read", None, None, AgentExit::Unknown),
        ] {
            assert_eq!(exit_of(Exited { code, signal }), kept, "{case}");
        }
    }

    /// The opens [`counted`] made. Only
    /// [`the_settings_database_is_opened_once_for_many_ends_and_never_made`] opens through it.
    static OPENS: AtomicUsize = AtomicUsize::new(0);

    /// [`open_existing`], counted in [`OPENS`].
    fn counted(path: ResolvedPath) -> Opening {
        OPENS.fetch_add(1, Ordering::SeqCst);
        open_existing(path)
    }

    /// The ends of a daemon's terminals share one open of the settings database, made at the
    /// first end that finds the file; an end while the file is missing opens nothing and makes
    /// no file. Fails when each end opens the database again, so a window closing many tabs
    /// opens it many times, or when an end makes the file.
    #[test]
    fn the_settings_database_is_opened_once_for_many_ends_and_never_made() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dirs = DataDirs::of_terminal_sessions_socket(
            &dir.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET),
        )
        .expect("the data root");
        let path = dirs.settings_db.path.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        // Made after the runtime, so its open database goes before the runtime does.
        let stored = Stored::opened_by(dirs.settings_db, counted);
        runtime.block_on(async {
            let missing = stored
                .end_holder("desktop-1".to_owned(), AgentExit::Unknown)
                .await;
            assert_eq!(missing, Ok(None));
            assert_eq!(OPENS.load(Ordering::SeqCst), 0, "a missing file was opened");
            assert!(!path.as_std_path().exists(), "an end made the file");

            drop(SettingsDb::open(&path).await.expect("make the file"));
            for terminal in ["desktop-1", "desktop-2", "desktop-3"] {
                let held = stored
                    .end_holder(terminal.to_owned(), AgentExit::Signalled(1))
                    .await;
                assert_eq!(held, Ok(None), "{terminal}");
            }
            assert_eq!(OPENS.load(Ordering::SeqCst), 1, "each end opened the file");
        });
    }

    /// One case: its name, whether a host runs, what the records answer, and the parts the one
    /// log line must hold.
    type Case = (
        &'static str,
        bool,
        Result<Option<String>, String>,
        &'static [&'static str],
    );

    /// A runner that runs each job to its end on this thread, before it returns.
    fn here() -> Runner {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        Arc::new(move |job: RecordJob| runtime.block_on(job))
    }

    /// Each end of a terminal asks the records about that terminal alone when a host runs, and
    /// never when none runs; each end, a terminal no record holds too, is one line naming the
    /// terminal. Fails when an end is lost without a line (a settings database replaced under
    /// the daemon reads as no holder), or when the wrong terminal or another exit is asked about.
    #[test]
    fn an_end_asks_about_its_own_terminal_and_logs_what_came_of_it() {
        let cases: [Case; 4] = [
            ("no host", false, Ok(None), &["no core host runs"]),
            ("no holder", true, Ok(None), &["no agent record holds it"]),
            (
                "a holder",
                true,
                Ok(Some("abc234".to_owned())),
                &["agent record abc234 is ended", "name is free"],
            ),
            (
                "a failed end",
                true,
                Err("the database is busy".to_owned()),
                &["could not be ended: the database is busy"],
            ),
        ];
        for (case, hosted, answer, wanted) in cases {
            LINES.with(|lines| lines.borrow_mut().clear());
            let records = Arc::new(Fake {
                asked: Mutex::new(Vec::new()),
                answer,
            });
            let exit = AgentExit::Signalled(1);
            tell(hosted.then(here), &records, "desktop-7", exit, to_lines);
            let asked = records
                .asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let expected_asked: Vec<(String, AgentExit)> = if hosted {
                vec![("desktop-7".to_owned(), exit)]
            } else {
                Vec::new()
            };
            assert_eq!(asked, expected_asked, "{case}");
            let lines = LINES.with(|lines| lines.borrow().clone());
            assert_eq!(lines.len(), 1, "{case}: {lines:?}");
            assert!(lines[0].contains("terminal desktop-7"), "{case}: {lines:?}");
            for part in wanted {
                assert!(lines[0].contains(part), "{case}: {lines:?}");
            }
        }
    }

    /// The failure bound of every wait. A passing test never waits this long.
    const BOUND: Duration = Duration::from_secs(10);

    fn no_line(_: &str) {}

    /// The records of a test whose job runs on the host's own runtime: each terminal asked
    /// about, with its exit, is sent on a channel.
    struct Sent {
        sent: mpsc::Sender<(String, AgentExit)>,
        later_recorded: tokio::sync::Notify,
    }

    impl Records for Sent {
        async fn end_holder(
            &self,
            terminal: String,
            exit: AgentExit,
        ) -> Result<Option<String>, String> {
            // A slow record for the early end lets the later terminal finish first.
            let early = terminal == "desktop-7";
            if early {
                self.later_recorded.notified().await;
            }
            self.sent
                .send((terminal, exit))
                .map_err(|e| e.to_string())?;
            if !early {
                self.later_recorded.notify_one();
            }
            Ok(None)
        }
    }

    /// Both the end kept before startup and the later end reach the records. The slot hands
    /// kept ends to its handler in order, but each terminal's record job runs independently.
    #[test]
    fn an_end_before_the_host_runs_reaches_the_records_once_it_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
        let (go, gate) = mpsc::channel::<()>();
        let spawn: SpawnFn = Box::new(move |registry, config, start_gate| {
            gate.recv_timeout(BOUND)
                .map_err(|e| io::Error::other(e.to_string()))?;
            CoreHost::spawn_gated(registry, config, start_gate)
        });
        let host = kept_host_with(
            Start::Serve,
            socket,
            hylla_sessions::fork_lock(),
            no_line,
            HostLimits {
                longest_sleep: Duration::from_secs(60),
                piece_limit: Duration::from_secs(120),
                shutdown_limit: Duration::from_secs(2),
            },
            Backoff {
                first: Duration::from_millis(1),
                factor: 1,
                cap: Duration::from_millis(1),
                tries: 1,
            },
            BOUND,
            spawn,
        );
        assert!(
            matches!(host.settled_within(Duration::ZERO), HostState::Trying),
            "the host must not run yet"
        );
        let slot = ExitSlot::default();
        let (sent, asked) = mpsc::channel();
        let records = Sent {
            sent,
            later_recorded: tokio::sync::Notify::new(),
        };
        answer_once_settled(&host, slot.clone(), records, no_line);
        let hang_up = Exited {
            code: None,
            signal: Some(1),
        };
        slot.tell("desktop-7", hang_up, no_line);

        go.send(()).expect("the start waits");
        assert!(
            matches!(host.settled_within(BOUND), HostState::Hosting(_)),
            "the host runs"
        );
        slot.tell("desktop-8", hang_up, no_line);
        let mut got = [(); 2].map(|()| {
            asked
                .recv_timeout(BOUND)
                .expect("both ends reach the records")
        });
        got.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            ["desktop-7", "desktop-8"].map(|id| (id.to_owned(), AgentExit::Signalled(1)))
        );
    }

    /// A daemon whose agent records cannot be found writes one line for each end, naming its
    /// terminal and why, and keeps no end. Fails when an end is kept for a handler that never
    /// comes, or is silent.
    #[test]
    fn an_end_with_no_records_to_write_is_one_line_with_why() {
        LINES.with(|lines| lines.borrow_mut().clear());
        let slot = ExitSlot::default();
        set(&slot, unwritable("no home".to_owned(), to_lines), to_lines);
        let hang_up = Exited {
            code: None,
            signal: Some(1),
        };
        for terminal in ["desktop-1", "desktop-2"] {
            slot.tell(terminal, hang_up, to_lines);
        }
        let lines = LINES.with(|lines| lines.borrow().clone());
        assert_eq!(lines.len(), 2, "{lines:?}");
        for (line, terminal) in lines.iter().zip(["desktop-1", "desktop-2"]) {
            for part in [terminal, "cannot be written", "no home"] {
                assert!(line.contains(part), "{lines:?}");
            }
        }
    }
}
