//! What the core does when a terminal of its daemon ends: the agent whose record holds that
//! terminal has ended, so its record is ended and its name can be drawn again, through
//! [`hylla_runtime::agent_end::terminal_has_ended`]. A terminal no agent's record holds changes
//! nothing.
//!
//! The daemon tells each session's end to the handler this module makes. The handler hands one
//! job to the core host's runtime and returns at once. While no host runs, the end is one line
//! in the daemon's log, and a record that holds the terminal stays as it is.

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use hylla_config::{DataDirs, ResolvedPath};
use hylla_runtime::agent_end::terminal_has_ended;
use hylla_sessions::proto::Exited;
use hylla_sessions::serve::ExitHandler;
use hylla_settings::{AgentExit, SettingsDb};

use crate::entry::{Runner, Runtimes};
use crate::launch_ask::open_budget;

/// Ends the record that holds a terminal: the settings database in the daemon, a fake in a test.
pub(crate) trait Records: Send + Sync + 'static {
    /// Ends the record of the starting, living or lost agent that holds `terminal`, keeping
    /// `exit`, how the terminal ended, and gives its short id; `None` when no agent holds it.
    fn end_holder(
        &self,
        terminal: String,
        exit: AgentExit,
    ) -> impl Future<Output = Result<Option<String>, String>> + Send;
}

/// The end a record keeps of a terminal that ended as `exited`: its code when it has one, else
/// its signal, else unknown, never exit 0.
fn exit_of(exited: Exited) -> AgentExit {
    match (exited.code, exited.signal) {
        (Some(code), _) => AgentExit::Exited(code),
        (None, Some(signal)) => AgentExit::Signalled(signal),
        (None, None) => AgentExit::Unknown,
    }
}

/// The settings database of the daemon's data root.
pub(crate) struct Stored {
    settings_db: ResolvedPath,
}

impl Stored {
    /// The settings database of the data root the daemon's `socket` is in.
    pub(crate) fn of(socket: &Path) -> Result<Self, String> {
        let dirs = DataDirs::of_terminal_sessions_socket(socket).map_err(|e| e.to_string())?;
        Ok(Self {
            settings_db: dirs.settings_db,
        })
    }
}

impl Records for Stored {
    async fn end_holder(
        &self,
        terminal: String,
        exit: AgentExit,
    ) -> Result<Option<String>, String> {
        let path = &self.settings_db.path;
        // A missing file holds no record, and the open below never makes one.
        if !matches!(path.as_std_path().try_exists(), Ok(true)) {
            return Ok(None);
        }
        let settings = SettingsDb::open_existing_with_lock_budget(path, open_budget())
            .await
            .map_err(|e| e.to_string())?;
        terminal_has_ended(&settings, &terminal, SystemTime::now(), exit)
            .await
            .map(|ended| ended.map(|record| record.agent.short_id.as_str().to_owned()))
            .map_err(|e| e.to_string())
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
        if let Some(line) = line_of(&session, outcome) {
            sink(&line);
        }
    }));
}

/// The log line of the end of `session`, or none when no record held it.
fn line_of(session: &str, outcome: Result<Option<String>, String>) -> Option<String> {
    match outcome {
        Ok(None) => None,
        Ok(Some(short_id)) => Some(format!(
            "hylla-core: terminal {session} ended, so the agent record {short_id} is ended and \
             its name is free"
        )),
        Err(why) => Some(format!(
            "hylla-core: terminal {session} ended, and the agent record that holds it could not \
             be ended: {why}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Mutex;

    use super::*;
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

    /// A terminal's end becomes the exit its record keeps: the code when the daemon read one,
    /// else the signal (a hard close), else unknown. Fails when a signal is lost behind a
    /// missing code, or when an end with neither reads as exit 0.
    #[test]
    fn a_terminal_end_becomes_the_exit_its_record_keeps() {
        for (case, code, signal, kept) in [
            ("exit 0", Some(0), None, AgentExit::Exited(0)),
            ("exit 1", Some(1), None, AgentExit::Exited(1)),
            ("a hard close", None, Some(9), AgentExit::Signalled(9)),
            ("neither read", None, None, AgentExit::Unknown),
        ] {
            assert_eq!(exit_of(Exited { code, signal }), kept, "{case}");
        }
    }

    /// One case: its name, whether a host runs, what the records answer, and the parts the one
    /// log line must hold (none for no line).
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
    /// never when none runs; a record ended or not ended is one line naming the terminal, and a
    /// terminal no record holds writes none. Fails when an end with no host is lost without a
    /// line, when a miss is logged, or when the wrong terminal or another exit is asked about.
    #[test]
    fn an_end_asks_about_its_own_terminal_and_logs_what_came_of_it() {
        let cases: [Case; 4] = [
            ("no host", false, Ok(None), &["no core host runs"]),
            ("no holder", true, Ok(None), &[]),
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
            if wanted.is_empty() {
                assert!(lines.is_empty(), "{case}: {lines:?}");
            } else {
                assert_eq!(lines.len(), 1, "{case}: {lines:?}");
                assert!(lines[0].contains("terminal desktop-7"), "{case}: {lines:?}");
                for part in wanted {
                    assert!(lines[0].contains(part), "{case}: {lines:?}");
                }
            }
        }
    }
}
