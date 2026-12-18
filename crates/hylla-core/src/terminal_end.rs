//! What the core does when a terminal of its daemon ends: the agent whose record holds that
//! terminal has ended, so its record is ended and its name can be drawn again, through
//! [`hylla_runtime::agent_end::terminal_has_ended`]. Then its unfinished board duties are marked
//! and each card holding one is told, through [`EndedBoard::step`].
//!
//! `hylla launch` ends its own record when its program ends, then asks the core, over the
//! daemon's socket, to run the same step for that record by its short id
//! ([`hylla_sessions::proto::AgentEndedAsk`]). The record need hold no terminal. The core takes
//! the ask, answers at once, and runs the step on its host's runtime; the launch runs no step.
//! An ask of a record that ended more than [`LATE_END`] ago runs no step, with its line.
//!
//! Only a step that found the name held, for a cause that may pass, is tried again: 8 tries in
//! all, waiting 1, 2, 4, 8, 16, 32 and 64 s between them, then one "gave up" line. Any other
//! failure ends the tries at once with its line. Before each try the step gives up, with its
//! line, when a record of the same name, under any of its spellings, started after this record
//! started: a name has one holder at a time, so the duties of that name may be the newer
//! agent's. A record has one job of tries at a time: an ask or an end of a record whose job
//! runs or finished within [`LATE_END`] starts no other.
//!
//! Ends the core cannot see:
//! - `hylla launch` cannot reach the core, or no core host runs, when its program ends. The
//!   launch's end line then says loudly that the duties were left unmarked. When the record
//!   holds a terminal, that terminal's end within [`LATE_END`] still runs the step.
//! - `hylla launch` dies after it ended the record and before it asked. The same catch-up
//!   holds: a terminal no living agent's record holds, whose agent's record ended lately, runs
//!   that agent's step unless the core already took it. Any other terminal no agent's record
//!   holds changes nothing.
//! - Known gap: when that record holds no terminal (an agent started at a shell), no end ever
//!   reaches the core, so its duties stay unmarked and no line says so.
//!
//! The daemon tells each session's end to the exit handler this module makes. That handler is
//! set once the host's start has settled, and the daemon keeps the ends told before then for it.
//! Both handlers hand one job to the core host's runtime and return at once. While no host runs
//! (its tries ended without one, or it died), a terminal's end is one line in the daemon's log,
//! and a record that holds the terminal stays as it is; an ask is refused.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use std::time::{Duration, SystemTime};

use hylla_config::{DataDirs, ResolvedPath};
use hylla_runtime::agent_end::{
    BoardStepError, CORE_WRITER, EndedBoard, board_step_words, terminal_has_ended,
};
use hylla_sessions::proto::{AgentEndedAnswer, AgentEndedAsk, Exited, NOT_HOSTED_CODE};
use hylla_sessions::serve::{EndedHandler, EndedSlot, ExitHandler, ExitSlot};
use hylla_settings::{AgentExit, AgentState, SettingsDb, ShortId};
use tokio::sync::OnceCell;

use crate::entry::{KeptHost, Runner, Runtimes};
use crate::launch_ask::open_budget;

/// How long after its record ended an agent whose terminal ends still has its board step run:
/// long enough for the end of a tab to reach the core after `hylla launch` ended the record.
const LATE_END: Duration = Duration::from_secs(120);

/// The waits before each try again of a board step that found the name held: about two minutes
/// in all, long enough for the agent's own serve to let its name go.
const AGAIN: [Duration; 7] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(32),
    Duration::from_secs(64),
];

/// An agent whose record a terminal's end ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    /// The record's short id, the board step's token for this one ending.
    pub(crate) short_id: ShortId,
    /// The agent's board name.
    pub(crate) name: String,
}

/// The agent a terminal's end found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Holder {
    /// Its record held the terminal, and this end ended it.
    EndedNow(Ended),
    /// No record held the terminal; this agent's record held it and ended lately.
    EndedLately(Ended),
}

impl Holder {
    fn ended(&self) -> &Ended {
        match self {
            Self::EndedNow(ended) | Self::EndedLately(ended) => ended,
        }
    }
}

/// What one board step left, in words for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Marked {
    /// It ran to its end and left nothing.
    Done(String),
    /// The store could not finish the step. A separate end notification may pick it up.
    StoreFailed(String),
    /// It found the name held: a later try may finish it.
    Again(String),
    /// It failed, found the name held for a cause that stays, gave up for a newer agent of the
    /// name, or left duties no later try can read.
    Left(String),
}

/// The tag of the lines of the board step `hylla launch` asked for.
const ASKED: &str = "hylla launch said its agent's program ended";

/// The code of the refusal of an ended ask that names no short id.
const BAD_SHORT_ID_CODE: &str = "bad-short-id";

/// The code of the refusal of an ended ask in a daemon whose agent records cannot be found.
const NO_RECORDS_CODE: &str = "no-agent-records";

/// Ends the record that holds a terminal, then marks its agent's board duties: the settings
/// database and the board in the daemon, a fake in a test.
pub(crate) trait Records: Send + Sync + 'static {
    /// Takes back an unclaimed start or ends the living or lost holder of `terminal`, keeping
    /// `exit` (see [`exit_of`]), and gives that agent. When no agent holds it, gives the agent
    /// whose record held it and ended in the last [`LATE_END`], and writes nothing; `None` when
    /// there is no such agent either.
    fn end_holder(
        &self,
        terminal: String,
        exit: AgentExit,
    ) -> impl Future<Output = Result<Option<Holder>, String>> + Send;

    /// The agent of the ended record `short_id`, as `hylla launch` names it; `Err` with why
    /// when no record has that short id, it is not ended, or it ended more than [`LATE_END`]
    /// ago. It writes nothing.
    fn ended_record(&self, short_id: ShortId)
    -> impl Future<Output = Result<Ended, String>> + Send;

    /// Marks the unfinished board duties of `ended`, whose record is ended, and tells each card
    /// holding one, unless a record of the same name, under any spelling, started after it
    /// started. It never changes the record.
    fn mark_duties(&self, ended: Ended) -> impl Future<Output = Marked> + Send;
}

/// The wait between two tries of a board step: the runtime's timer in the daemon, a fake in a
/// test.
pub(crate) trait Pause: Send + Sync + 'static {
    /// Returns once `wait` has passed.
    fn pause(&self, wait: Duration) -> impl Future<Output = ()> + Send;
}

/// The runtime's timer.
pub(crate) struct Sleep;

impl Pause for Sleep {
    fn pause(&self, wait: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(wait)
    }
}

/// Active jobs and recent completions share one lock across both end handlers.
#[derive(Default)]
pub(crate) struct Running(Mutex<HashMap<ShortId, Option<Instant>>>);

/// The place of one short id in [`Running`], given up when its job ends.
struct Claim {
    running: Arc<Running>,
    short_id: ShortId,
    completed: bool,
}

impl Running {
    fn claim(self: &Arc<Self>, short_id: &ShortId) -> Result<Claim, &'static str> {
        let mut jobs = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        jobs.retain(|_, end| end.is_none_or(|at| now.duration_since(at) <= LATE_END));
        if let Some(end) = jobs.get(short_id) {
            return Err(if end.is_some() {
                "already finished"
            } else {
                "already runs"
            });
        }
        jobs.insert(short_id.clone(), None);
        Ok(Claim {
            running: Arc::clone(self),
            short_id: short_id.clone(),
            completed: false,
        })
    }
}

impl Claim {
    fn finish(mut self) {
        self.completed = true;
        self.running
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(self.short_id.clone(), Some(Instant::now()));
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        self.running
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.short_id);
    }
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
/// file and kept for the handler's life, so a window that closes many tabs at once opens it once;
/// and the board of that data root, opened for each board step alone.
pub(crate) struct Stored {
    settings_db: ResolvedPath,
    opened: OnceCell<SettingsDb>,
    open: Open,
    board: EndedBoard,
}

impl Stored {
    /// The settings database and the board of the data root the daemon's `socket` is in, the
    /// board's marks written as the core.
    pub(crate) fn of(socket: &Path) -> Result<Self, String> {
        let dirs = DataDirs::of_terminal_sessions_socket(socket).map_err(|e| e.to_string())?;
        let board = EndedBoard::of(&dirs, CORE_WRITER);
        Ok(Self::opened_by(dirs.settings_db, open_existing, board))
    }

    fn opened_by(settings_db: ResolvedPath, open: Open, board: EndedBoard) -> Self {
        Self {
            settings_db,
            opened: OnceCell::new(),
            open,
            board,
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
    ) -> Result<Option<Holder>, String> {
        let Some(settings) = self.settings().await? else {
            return Ok(None);
        };
        let now = SystemTime::now();
        let of = |record: hylla_settings::AgentRecord| Ended {
            short_id: record.agent.short_id,
            name: record.agent.name,
        };
        let ended = terminal_has_ended(settings, &terminal, now, exit)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(record) = ended {
            return Ok(Some(Holder::EndedNow(of(record))));
        }
        let since = now.checked_sub(LATE_END).unwrap_or(SystemTime::UNIX_EPOCH);
        settings
            .agent_record_ended_on_terminal_since(&terminal, since.into())
            .await
            .map(|lately| lately.map(|record| Holder::EndedLately(of(record))))
            .map_err(|e| e.to_string())
    }

    async fn ended_record(&self, short_id: ShortId) -> Result<Ended, String> {
        let Some(settings) = self.settings().await? else {
            return Err("the settings database is missing".to_owned());
        };
        let record = settings
            .agent_record_get(&short_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no agent record has the short id {short_id}"))?;
        if record.state != AgentState::Ended {
            return Err(format!(
                "the agent record {short_id} is {}, not ended",
                record.state.as_str()
            ));
        }
        let since = SystemTime::now()
            .checked_sub(LATE_END)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let Some(ended_at) = record.ended_at else {
            return Err(format!("the agent record {short_id} has no end time"));
        };
        if SystemTime::from(ended_at) < since {
            return Err(format!(
                "the agent record {short_id} ended more than {} s ago, so its name may be \
                 another agent's by now",
                LATE_END.as_secs()
            ));
        }
        Ok(Ended {
            short_id: record.agent.short_id,
            name: record.agent.name,
        })
    }

    async fn mark_duties(&self, ended: Ended) -> Marked {
        let not_marked = |why: &str| {
            Marked::Left(format!(
                "its unfinished board duties were not marked: {why}"
            ))
        };
        let settings = match self.settings().await {
            Ok(Some(settings)) => settings,
            Ok(None) => return not_marked("the settings database is gone"),
            Err(why) => {
                return Marked::StoreFailed(format!(
                    "its unfinished board duties were not marked: {why}"
                ));
            }
        };
        match newer_namesake(settings, &ended).await {
            Ok(None) => {}
            Ok(Some(newer)) => {
                return not_marked(&format!(
                    "the agent record {newer} of the same name started after it did, so the \
                     duties of that name may be the newer agent's"
                ));
            }
            Err(why) => {
                return Marked::StoreFailed(format!(
                    "its unfinished board duties were not marked: {why}"
                ));
            }
        }
        let marks = self
            .board
            .step(settings, &ended.name, &ended.short_id)
            .await;
        let held = matches!(marks, Err(BoardStepError::HeldAgain(why)) if why.may_pass());
        match board_step_words(&marks) {
            Ok(words) => Marked::Done(words),
            Err(words) if held => Marked::Again(words),
            Err(words)
                if matches!(
                    marks,
                    Err(BoardStepError::Open(_)
                        | BoardStepError::Queue(_)
                        | BoardStepError::Columns(_)
                        | BoardStepError::Marks(_))
                ) =>
            {
                Marked::StoreFailed(words)
            }
            Err(words) => Marked::Left(words),
        }
    }
}

/// The short id of another record whose name is any spelling of `ended`'s name and that started
/// after `ended`'s record started; `Ok(None)` when none did. A name has one holder at a time, so
/// such a record took the name after `ended`'s let it go, and no start time of one process is
/// compared with an end time taken by another. It only reads.
async fn newer_namesake(settings: &SettingsDb, ended: &Ended) -> Result<Option<ShortId>, String> {
    let record = settings
        .agent_record_get(&ended.short_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the agent record {} is gone", ended.short_id))?;
    let spellings = settings
        .board_names()
        .await
        .map_err(|e| e.to_string())?
        .all_names_of(&ended.name);
    settings
        .agent_record_namesake_started_after(&spellings, &ended.short_id, record.agent.started_at)
        .await
        .map(|newer| newer.map(|record| record.agent.short_id))
        .map_err(|e| e.to_string())
}

/// Sets the daemon's ended handler on `endeds` at once, over `records`, and its exit handler on
/// `exits`, [`handler`] over the same `records`, once the start of `host` has settled: at once
/// when it already has, else on the host's starter thread as it settles. Until then the exit
/// slot keeps each end, so an end told before the host runs reaches the records once it runs,
/// rather than finding no host. The slot's own queue holds them, bounded and in order, so the
/// handler keeps no second one. An ask before the host runs is refused, and its launch says so.
/// A slot that already has a handler keeps it, with one line to `sink`.
pub(crate) fn answer_once_settled<R: Records>(
    host: &KeptHost,
    exits: ExitSlot,
    endeds: &EndedSlot,
    records: R,
    sink: fn(&str),
) {
    let records = Arc::new(records);
    let pause = Arc::new(Sleep);
    let running = Arc::new(Running::default());
    let asked = ended_handler(
        host.runtimes(),
        Arc::clone(&records),
        Arc::clone(&pause),
        Arc::clone(&running),
        sink,
    );
    set_ended(endeds, asked, sink);
    let ends = handler(host.runtimes(), records, pause, running, sink);
    host.when_settled(Box::new(move || set(&exits, ends, sink)));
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

/// The ended handler of a daemon whose agent records cannot be found, for `why`: each ask is
/// refused with why, and its launch says the duties were left unmarked.
pub(crate) fn unwritable_ended(why: String) -> EndedHandler {
    Box::new(move |_: AgentEndedAsk| AgentEndedAnswer::Refused {
        code: NO_RECORDS_CODE.to_owned(),
        words: format!("the core found no data root, so no board step runs: {why}"),
    })
}

/// Sets `ends` on `slot`, or writes one line when a handler was set before.
pub(crate) fn set(slot: &ExitSlot, ends: ExitHandler, sink: fn(&str)) {
    if slot.answer_with(ends).is_err() {
        sink("hylla-core: an exit handler was already set; this one is not used");
    }
}

/// Sets `asked` on `slot`, or writes one line when a handler was set before.
pub(crate) fn set_ended(slot: &EndedSlot, asked: EndedHandler, sink: fn(&str)) {
    if slot.answer_with(asked).is_err() {
        sink("hylla-core: an ended handler was already set; this one is not used");
    }
}

/// The daemon's ended handler: each ask of `hylla launch` goes to `records` on the host's
/// runtime, found through `runtimes` at each ask, and is answered at once; see [`take_ended`].
/// `running` holds the short ids whose board step runs, shared with the exit handler.
pub(crate) fn ended_handler<R: Records, P: Pause>(
    runtimes: Runtimes,
    records: Arc<R>,
    pause: Arc<P>,
    running: Arc<Running>,
    sink: fn(&str),
) -> EndedHandler {
    Box::new(move |ask: AgentEndedAsk| {
        take_ended(runtimes.runner(), &records, &pause, &running, ask, sink)
    })
}

/// Takes the ask of `hylla launch` that the record it names has ended: hands one job to `run`,
/// which reads that record and runs its board step with the same tries as a terminal's end,
/// and answers that it took it. Refused when the ask names no short id, or when no host runs,
/// with one line to `sink`; nothing runs then. While a job of the same short id runs, in
/// `running`, the ask is taken and starts no other: that job runs the step.
fn take_ended<R: Records, P: Pause>(
    run: Option<Runner>,
    records: &Arc<R>,
    pause: &Arc<P>,
    running: &Arc<Running>,
    ask: AgentEndedAsk,
    sink: fn(&str),
) -> AgentEndedAnswer {
    let Ok(short_id) = ShortId::parse(&ask.short_id) else {
        return AgentEndedAnswer::Refused {
            code: BAD_SHORT_ID_CODE.to_owned(),
            words: "the ask names no short id, so no board step runs".to_owned(),
        };
    };
    let Some(run) = run else {
        sink(&format!(
            "hylla-core: BOARD STEP LEFT UNDONE: {ASKED} for the agent record {short_id} while \
             no core host runs"
        ));
        return AgentEndedAnswer::Refused {
            code: NOT_HOSTED_CODE.to_owned(),
            words: "no core host runs, so no board step runs".to_owned(),
        };
    };
    let claim = match running.claim(&short_id) {
        Ok(claim) => claim,
        Err(state) => {
            let words =
                format!("the board step of the agent record {short_id} {state}; skipping this ask");
            sink(&words);
            return AgentEndedAnswer::Taken { words };
        }
    };
    let words = format!("the core runs the board step of the agent record {short_id}");
    let records = Arc::clone(records);
    let pause = Arc::clone(pause);
    run(Box::pin(async move {
        match records.ended_record(short_id.clone()).await {
            Ok(ended) => {
                mark_with_tries(&*records, &*pause, ASKED, &ended, sink, claim).await;
            }
            Err(why) => sink(&format!(
                "hylla-core: BOARD STEP LEFT UNDONE: {ASKED} for the agent record {short_id}, \
                 but {why}"
            )),
        }
    }));
    AgentEndedAnswer::Taken { words }
}

/// The daemon's exit handler: each session's end, and how it ended, goes to `records` on the
/// host's runtime, found through `runtimes` at each end, and what came of it is a line to
/// `sink`. A board step tried again waits on `pause`. `running` holds the short ids whose board
/// step runs, shared with the ended handler.
pub(crate) fn handler<R: Records, P: Pause>(
    runtimes: Runtimes,
    records: Arc<R>,
    pause: Arc<P>,
    running: Arc<Running>,
    sink: fn(&str),
) -> ExitHandler {
    Box::new(move |session: &str, exited: Exited| {
        tell(
            runtimes.runner(),
            &records,
            &pause,
            &running,
            session,
            exit_of(exited),
            sink,
        );
    })
}

/// Hands the end of `session`, as `exit`, to `run`, or writes one line when no host runs. The
/// job ends the record, then runs the board step with its tries ([`mark_with_tries`]), unless
/// a job of the same short id runs, in `running`: then it says so and runs no step.
fn tell<R: Records, P: Pause>(
    run: Option<Runner>,
    records: &Arc<R>,
    pause: &Arc<P>,
    running: &Arc<Running>,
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
    let pause = Arc::clone(pause);
    let running = Arc::clone(running);
    let session = session.to_owned();
    run(Box::pin(async move {
        let outcome = records.end_holder(session.clone(), exit).await;
        sink(&line_of(&session, &outcome));
        // The record is ended before its duties are asked about, so no answer of the board
        // step can undo or hold the end.
        let Ok(Some(holder)) = outcome else {
            return;
        };
        let cause = format!("terminal {session} ended");
        let ended = holder.ended();
        match running.claim(&ended.short_id) {
            Ok(claim) => {
                mark_with_tries(&*records, &*pause, &cause, ended, sink, claim).await;
            }
            Err(state) => sink(&format!(
                "hylla-core: {cause}; the board step of the agent record {} of {} {state}, so this end starts no other",
                ended.short_id, ended.name
            )),
        }
    }));
}

/// Runs the board step of `ended`, and tries it again after each wait of [`AGAIN`] on `pause`
/// while it finds the name held; then one line of what came of it to `sink`, after `cause`.
async fn mark_with_tries<R: Records, P: Pause>(
    records: &R,
    pause: &P,
    cause: &str,
    ended: &Ended,
    sink: fn(&str),
    claim: Claim,
) {
    let mut marked = records.mark_duties(ended.clone()).await;
    let mut tries = 1;
    for wait in AGAIN {
        let Marked::Again(words) = &marked else {
            break;
        };
        sink(&again_line(cause, ended, words, wait));
        pause.pause(wait).await;
        marked = records.mark_duties(ended.clone()).await;
        tries += 1;
    }
    sink(&marks_line(cause, ended, &marked, tries));
    if !matches!(marked, Marked::StoreFailed(_)) {
        claim.finish();
    }
}

/// The log line of the end of `session`. An end no record held has its line too, so a settings
/// database replaced under the daemon, where every holder reads as missing, shows in the log.
fn line_of(session: &str, outcome: &Result<Option<Holder>, String>) -> String {
    match outcome {
        Ok(None) => format!("hylla-core: terminal {session} ended; no agent record holds it"),
        Ok(Some(Holder::EndedNow(ended))) => format!(
            "hylla-core: terminal {session} ended, so the agent record {} is ended and its name \
             is free",
            ended.short_id
        ),
        Ok(Some(Holder::EndedLately(Ended { short_id, name }))) => format!(
            "hylla-core: terminal {session} ended; no living agent record holds it, and the \
             agent record {short_id} of {name} that held it ended lately"
        ),
        Err(why) => format!(
            "hylla-core: terminal {session} ended, and the agent record that holds it could not \
             be ended: {why}"
        ),
    }
}

/// The log line of a board step of `ended`, run for `cause`, that will be tried again after
/// `wait`.
fn again_line(cause: &str, ended: &Ended, words: &str, wait: Duration) -> String {
    let Ended { short_id, name } = ended;
    format!(
        "hylla-core: {cause}, and the agent record {short_id} of {name} stays ended, but \
         {words}; trying again in {} s",
        wait.as_secs()
    )
}

/// The log line of the last board step of `ended`, run for `cause`, after `tries` tries. A step
/// that left something says so plainly, with the record kept ended.
fn marks_line(cause: &str, ended: &Ended, marked: &Marked, tries: usize) -> String {
    let Ended { short_id, name } = ended;
    match marked {
        Marked::Done(words) => {
            format!("hylla-core: {cause}, so the agent {name} ({short_id}) has ended: {words}")
        }
        Marked::Left(words) | Marked::StoreFailed(words) => format!(
            "hylla-core: BOARD STEP LEFT UNDONE: {cause}, and the agent record {short_id} of \
             {name} stays ended, but {words}"
        ),
        Marked::Again(words) => format!(
            "hylla-core: BOARD STEP LEFT UNDONE: {cause}, and the agent record {short_id} of \
             {name} stays ended, but {words}; gave up after {tries} tries"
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

    use hylla_runtime::agent_end::test_board;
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

    /// The records of a test: they keep each terminal asked about, with its exit, each short id
    /// looked up, and each agent whose duties were asked to be marked. They give one answer to
    /// each end and to each look-up, and the board step's answers in turn, the last one again
    /// once they run out.
    struct Fake {
        asked: Mutex<Vec<(String, AgentExit)>>,
        answer: Result<Option<Holder>, String>,
        looked_up: Mutex<Vec<ShortId>>,
        record: Result<Ended, String>,
        marked: Mutex<Vec<Ended>>,
        marks: Vec<Marked>,
    }

    impl Fake {
        /// Records that answer `answer` to each end, `record` to each look-up and `marks` to
        /// the board steps.
        fn new(
            answer: Result<Option<Holder>, String>,
            record: Result<Ended, String>,
            marks: Vec<Marked>,
        ) -> Self {
            Self {
                asked: Mutex::new(Vec::new()),
                answer,
                looked_up: Mutex::new(Vec::new()),
                record,
                marked: Mutex::new(Vec::new()),
                marks,
            }
        }

        fn marked_for(&self) -> Vec<Ended> {
            self.marked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    impl Records for Fake {
        async fn end_holder(
            &self,
            terminal: String,
            exit: AgentExit,
        ) -> Result<Option<Holder>, String> {
            self.asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((terminal, exit));
            self.answer.clone()
        }

        async fn ended_record(&self, short_id: ShortId) -> Result<Ended, String> {
            self.looked_up
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(short_id);
            self.record.clone()
        }

        async fn mark_duties(&self, ended: Ended) -> Marked {
            let mut marked = self
                .marked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            marked.push(ended);
            let at = (marked.len() - 1).min(self.marks.len() - 1);
            self.marks[at].clone()
        }
    }

    /// A pause that returns at once and keeps each wait it was asked for.
    #[derive(Default)]
    struct Waits(Mutex<Vec<Duration>>);

    impl Pause for Waits {
        fn pause(&self, wait: Duration) -> impl Future<Output = ()> + Send {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(wait);
            std::future::ready(())
        }
    }

    impl Waits {
        fn taken(&self) -> Vec<Duration> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    /// The agent `builder7` under the short id `abc234`.
    fn builder7() -> Ended {
        Ended {
            short_id: ShortId::parse("abc234").expect("a short id"),
            name: "builder7".to_owned(),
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
        let board = EndedBoard::with_lock(&dirs, CORE_WRITER, test_board::all_free());
        let stored = Stored::opened_by(dirs.settings_db, counted, board);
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

    /// One case: its name, whether a host runs, what the records answer to the end and to each
    /// board step in turn, how many board steps run, and the parts each log line must hold, one
    /// list per line.
    type Case = (
        &'static str,
        bool,
        Result<Option<Holder>, String>,
        Vec<Marked>,
        usize,
        Vec<Vec<&'static str>>,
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
    /// terminal. An end that found an agent, whose record it ended or whose record ended lately,
    /// then asks for that agent's duties to be marked and logs what was marked, or, plainly,
    /// what was left with the record kept ended. A step that found the name held is tried again
    /// after each wait of the backoff, with a line each time, until it passes or the waits run
    /// out; a step that left something else is not tried again. Fails when an end
    /// is lost without a line (a settings database replaced under the daemon reads as no
    /// holder), when the wrong terminal or another exit is asked about, when duties are asked
    /// about for an end that found no agent, or when a held name is never tried again.
    ///
    /// Red: in `mark_with_tries`, remove the `for wait in AGAIN { ... }` loop.
    #[test]
    fn an_end_asks_about_its_own_terminal_and_logs_what_came_of_it() {
        let done = || vec![Marked::Done("marked".to_owned())];
        let held = || Marked::Again("its board name counted as held: a live lock".to_owned());
        let held_to_the_end = std::iter::once(vec!["agent record abc234 is ended"])
            .chain(AGAIN.iter().map(|_| vec!["a live lock", "trying again in"]))
            .chain(std::iter::once(vec![
                "BOARD STEP LEFT UNDONE",
                "a live lock",
                "gave up after 8 tries",
            ]))
            .collect();
        let cases: Vec<Case> = vec![
            (
                "no host",
                false,
                Ok(None),
                done(),
                0,
                vec![vec!["no core host runs"]],
            ),
            (
                "no holder",
                true,
                Ok(None),
                done(),
                0,
                vec![vec!["no agent record holds it"]],
            ),
            (
                "a holder",
                true,
                Ok(Some(Holder::EndedNow(builder7()))),
                vec![Marked::Done(
                    "its unfinished duties on 1 cards were marked".to_owned(),
                )],
                1,
                vec![
                    vec!["agent record abc234 is ended", "name is free"],
                    vec!["builder7 (abc234) has ended", "on 1 cards were marked"],
                ],
            ),
            (
                "a holder ended lately",
                true,
                Ok(Some(Holder::EndedLately(builder7()))),
                done(),
                1,
                vec![
                    vec![
                        "no living agent record holds it",
                        "abc234 of builder7",
                        "ended lately",
                    ],
                    vec!["builder7 (abc234) has ended", "marked"],
                ],
            ),
            (
                "a holder whose unreadable duties were left",
                true,
                Ok(Some(Holder::EndedNow(builder7()))),
                vec![Marked::Left("2 duties could not be read".to_owned())],
                1,
                vec![
                    vec!["agent record abc234 is ended"],
                    vec![
                        "BOARD STEP LEFT UNDONE",
                        "abc234 of builder7 stays ended",
                        "2 duties could not be read",
                    ],
                ],
            ),
            (
                "a name held twice, then free",
                true,
                Ok(Some(Holder::EndedNow(builder7()))),
                vec![held(), held(), Marked::Done("marked".to_owned())],
                3,
                vec![
                    vec!["agent record abc234 is ended"],
                    vec!["stays ended", "a live lock", "trying again in 1 s"],
                    vec!["stays ended", "a live lock", "trying again in 2 s"],
                    vec!["builder7 (abc234) has ended", "marked"],
                ],
            ),
            (
                "a name held to the end",
                true,
                Ok(Some(Holder::EndedNow(builder7()))),
                vec![held()],
                AGAIN.len() + 1,
                held_to_the_end,
            ),
            (
                "a failed end",
                true,
                Err("the database is busy".to_owned()),
                done(),
                0,
                vec![vec!["could not be ended: the database is busy"]],
            ),
        ];
        for (case, hosted, answer, marks, steps, wanted) in cases {
            LINES.with(|lines| lines.borrow_mut().clear());
            let records = Arc::new(Fake::new(answer, Err("not asked".to_owned()), marks));
            let waits = Arc::new(Waits::default());
            let exit = AgentExit::Signalled(1);
            tell(
                hosted.then(here),
                &records,
                &waits,
                &Arc::default(),
                "desktop-7",
                exit,
                to_lines,
            );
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
            assert_eq!(records.marked_for(), vec![builder7(); steps], "{case}");
            let waits_taken = waits.taken();
            assert_eq!(waits_taken, AGAIN[..steps.saturating_sub(1)], "{case}");
            let lines = LINES.with(|lines| lines.borrow().clone());
            assert_eq!(lines.len(), wanted.len(), "{case}: {lines:?}");
            for (line, parts) in lines.iter().zip(wanted) {
                assert!(line.contains("terminal desktop-7"), "{case}: {lines:?}");
                for part in parts {
                    assert!(line.contains(part), "{case}: {lines:?}");
                }
            }
        }
    }

    /// A data root with an agent named `builder7` whose living record holds the terminal
    /// `desktop-7`, and one duty of it on the board; and the records of that root, the lock read
    /// finding every lock free. The settings database is a file, as the daemon finds it.
    struct Root {
        settings: SettingsDb,
        /// The board and the card of the agent's duty; `None` when a folder stands where
        /// `work.db` would be, so no board can be opened.
        board: Option<(test_board::WorkGraph, test_board::WorkNode)>,
        short_id: ShortId,
        /// The id of the stored `builder` type.
        type_id: String,
        /// The paths of the data root.
        dirs: DataDirs,
        records: Arc<Stored>,
        running: Arc<Running>,
        // Last, so the folder goes after the databases in it are closed.
        _temp: tempfile::TempDir,
    }

    /// The terminal the agent of a [`Root`] holds.
    const TERMINAL: &str = "desktop-7";

    /// The agent of a [`Root`].
    const AGENT: &str = "builder7";

    /// A [`Root`]. With `no_board`, a folder stands where `work.db` would be, so the board
    /// cannot be opened.
    async fn root(no_board: bool) -> Root {
        root_with(no_board, Some(TERMINAL), test_board::all_free()).await
    }

    /// A [`Root`] whose record holds `terminal`, its board read through `lock`.
    async fn root_with(
        no_board: bool,
        terminal: Option<&str>,
        lock: hylla_runtime::agent_end::LockRead,
    ) -> Root {
        root_for_start(no_board, terminal, lock, true).await
    }

    async fn root_for_start(
        no_board: bool,
        terminal: Option<&str>,
        lock: hylla_runtime::agent_end::LockRead,
        living: bool,
    ) -> Root {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = DataDirs::of_terminal_sessions_socket(
            &temp.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET),
        )
        .expect("the data root");
        let settings = SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("make the settings file");
        settings
            .seed_default_start_rows()
            .await
            .expect("the shipped start rows");
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped agent types");
        let type_id = settings
            .agent_type_list(None)
            .await
            .expect("the types")
            .items
            .into_iter()
            .find(|row| row.declaration.name == "builder")
            .expect("the builder is stored")
            .id;
        let short_id = ShortId::parse("abc234").expect("a short id");
        settings
            .agent_record_save(&hylla_settings::NewAgentRecord {
                short_id: short_id.clone(),
                name: AGENT.to_owned(),
                type_id: type_id.clone(),
                terminal: terminal.map(str::to_owned),
                start_folder: temp.path().to_str().expect("utf8").into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: SystemTime::now().into(),
                host: None,
            })
            .await
            .expect("the record is saved");
        if living {
            settings
                .agent_record_mark_living(&short_id)
                .await
                .expect("living");
        }
        let board = if no_board {
            std::fs::create_dir(&dirs.work_db().path).expect("a folder in work.db's place");
            None
        } else {
            let (work, limits) = test_board::open(&dirs).await;
            let card = test_board::duty_of(&work, &limits, "held", AGENT).await;
            Some((work, card))
        };
        let board_of = EndedBoard::with_lock(&dirs, CORE_WRITER, lock);
        let records = Arc::new(Stored::opened_by(
            dirs.settings_db.clone(),
            open_existing,
            board_of,
        ));
        Root {
            settings,
            board,
            short_id,
            type_id,
            dirs,
            records,
            running: Arc::default(),
            _temp: temp,
        }
    }

    /// Tells the end of [`TERMINAL`] to `records` through the core's own path, its job run to
    /// its end on `runtime` on this thread with waits that return at once, and gives the lines
    /// it wrote.
    fn end_terminal(runtime: &Arc<tokio::runtime::Runtime>, root: &Root) -> Vec<String> {
        LINES.with(|lines| lines.borrow_mut().clear());
        let runtime = Arc::clone(runtime);
        let run: Runner = Arc::new(move |job: RecordJob| runtime.block_on(job));
        tell(
            Some(run),
            &root.records,
            &Arc::new(Waits::default()),
            &root.running,
            TERMINAL,
            AgentExit::Signalled(1),
            to_lines,
        );
        LINES.with(|lines| lines.borrow().clone())
    }

    /// The state of the record of a [`Root`].
    async fn state_of(root: &Root) -> hylla_settings::AgentState {
        root.settings
            .agent_record_get(&root.short_id)
            .await
            .expect("the record read")
            .expect("the record is kept")
            .state
    }

    #[test]
    fn a_tab_exit_before_bind_never_marks_a_namesakes_duty() {
        let runtime = current_thread();
        let root = runtime.block_on(root_for_start(
            false,
            Some(TERMINAL),
            test_board::all_free(),
            false,
        ));
        end_terminal(&runtime, &root);
        end_terminal(&runtime, &root);
        ask_ended(&runtime, &root, Waits::default());
        runtime.block_on(async {
            let (work, card) = root.board.as_ref().expect("board");
            assert!(test_board::mark_on(work, card).await.is_none());
            assert!(test_board::notices(work, card, AGENT).await.is_empty());
            assert!(
                root.settings
                    .agent_record_get(&root.short_id)
                    .await
                    .expect("read")
                    .is_none()
            );
        });
    }

    /// A terminal's end ends the record that holds it, then marks that agent's held duty under
    /// its short id and tells the card, written as the core, and logs what it marked.
    ///
    /// Red: in `Stored::mark_duties`, change `.step(settings, &ended.name, &ended.short_id)` to
    /// `.step(settings, "nobody", &ended.short_id)`.
    #[test]
    fn a_terminal_end_marks_its_agents_held_duty_and_tells_its_card() {
        let runtime = current_thread();
        let root = runtime.block_on(root(false));
        let lines = end_terminal(&runtime, &root);
        runtime.block_on(async {
            assert_eq!(state_of(&root).await, hylla_settings::AgentState::Ended);
            let (work, card) = root.board.as_ref().expect("a board");
            let mark = test_board::mark_on(work, card).await.expect("marked");
            assert_eq!(
                (mark.name.as_str(), mark.ending.as_str()),
                (AGENT, root.short_id.as_str())
            );
            let told = test_board::notices(work, card, AGENT).await;
            assert_eq!(told.len(), 1, "{told:?}");
            assert_eq!(told[0].author.as_str(), CORE_WRITER);
            assert!(told[0].author.id().is_some(), "no writer id");
        });
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("on 1 cards were marked"), "{lines:?}");
    }

    #[test]
    fn a_terminal_close_after_an_ended_ask_leaves_a_later_duty_unmarked() {
        let runtime = current_thread();
        let root = runtime.block_on(root(false));
        runtime
            .block_on(root.settings.agent_record_mark_ended_as(
                &root.short_id,
                SystemTime::now().into(),
                AgentExit::Exited(0),
            ))
            .expect("launch ended the record");
        let (answer, _) = ask_ended(&runtime, &root, Waits::default());
        assert!(matches!(answer, AgentEndedAnswer::Taken { .. }));
        let (work, original) = root.board.as_ref().expect("a board");
        assert!(
            runtime
                .block_on(test_board::mark_on(work, original))
                .is_some()
        );
        let (_, limits) = runtime.block_on(test_board::open(&root.dirs));
        let later = runtime.block_on(test_board::duty_of(work, &limits, "later", AGENT));
        end_terminal(&runtime, &root);
        assert_eq!(runtime.block_on(test_board::mark_on(work, &later)), None);
    }

    /// A second end of the same terminal explains the skip and leaves the original notice alone.
    #[test]
    fn a_second_end_of_the_terminal_marks_nothing_again() {
        let runtime = current_thread();
        let root = runtime.block_on(root(false));
        let first = end_terminal(&runtime, &root);
        assert_eq!(first.len(), 2, "control: {first:?}");
        let again = end_terminal(&runtime, &root);
        assert_eq!(again.len(), 2, "{again:?}");
        assert!(again[0].contains("ended lately"), "{again:?}");
        assert!(again[1].contains("already finished"), "{again:?}");
        runtime.block_on(async {
            let (work, card) = root.board.as_ref().expect("a board");
            let told = test_board::notices(work, card, AGENT).await;
            assert_eq!(told.len(), 1, "a second notice: {told:?}");
        });
    }

    /// When `hylla launch` ended its agent's record and died before its board step, the end of
    /// its terminal finds that record, ended lately, and marks the agent's duty. A record that
    /// ended long before is left, and its terminal's end marks nothing.
    ///
    /// Red: in `Stored::end_holder`, return `Ok(None)` in place of the read of the record ended
    /// lately.
    #[test]
    fn a_terminal_end_marks_the_duty_of_an_agent_its_launch_ended_lately() {
        for (case, ago, marked) in [
            ("ended just now", Duration::ZERO, true),
            ("ended an hour ago", Duration::from_secs(3600), false),
        ] {
            let runtime = current_thread();
            let root = runtime.block_on(root(false));
            runtime.block_on(async {
                root.settings
                    .agent_record_mark_ended_as(
                        &root.short_id,
                        (SystemTime::now() - ago).into(),
                        AgentExit::Exited(0),
                    )
                    .await
                    .expect("the launch ended the record");
            });
            let lines = end_terminal(&runtime, &root);
            let (work, card) = root.board.as_ref().expect("a board");
            let mark = runtime.block_on(test_board::mark_on(work, card));
            assert_eq!(mark.is_some(), marked, "{case}: {lines:?}");
            if marked {
                assert_eq!(lines.len(), 2, "{case}: {lines:?}");
                assert!(lines[0].contains("ended lately"), "{case}: {lines:?}");
                assert!(
                    lines[1].contains("on 1 cards were marked"),
                    "{case}: {lines:?}"
                );
            } else {
                assert_eq!(lines.len(), 1, "{case}: {lines:?}");
                assert!(
                    lines[0].contains("no agent record holds it"),
                    "{case}: {lines:?}"
                );
            }
        }
    }

    /// A board step that fails, for any cause but a held name, leaves the record ended and its
    /// name free, is not tried again, and says plainly in the log what it left.
    ///
    /// Red: in `Stored::mark_duties`, change
    /// `let held = matches!(marks, Err(BoardStepError::HeldAgain(why)) if why.may_pass());` to
    /// `let held = marks.is_err();`.
    #[test]
    fn a_board_step_that_fails_leaves_the_record_ended_and_is_not_tried_again() {
        let runtime = current_thread();
        let root = runtime.block_on(root(true));
        let lines = end_terminal(&runtime, &root);
        runtime.block_on(async {
            assert_eq!(state_of(&root).await, hylla_settings::AgentState::Ended);
        });
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].contains("is ended and its name is free"),
            "{lines:?}"
        );
        for part in [
            "BOARD STEP LEFT UNDONE",
            "stays ended",
            "the board could not be opened",
        ] {
            assert!(lines[1].contains(part), "{lines:?}");
        }
        assert!(!lines[1].contains("gave up"), "{lines:?}");
    }

    /// The ask of `hylla launch` names a record; with a host, the core takes it at once, looks
    /// the record up by its short id, and runs its board step with the same tries as a
    /// terminal's end. An ask whose record cannot be found is taken and logged plainly. With no
    /// host, or with no short id, the ask is refused and nothing is looked up or marked.
    ///
    /// Red: in `take_ended`, answer `Taken` before the `let Some(run) = run else` check.
    #[test]
    fn an_ended_ask_is_taken_once_a_host_runs_and_runs_the_board_step() {
        let held = || Marked::Again("its board name counted as held: a live lock".to_owned());
        type AskCase = (
            &'static str,
            &'static str,
            bool,
            Result<Ended, String>,
            Vec<Marked>,
            Option<&'static str>,
            usize,
            Vec<Vec<&'static str>>,
        );
        let cases: Vec<AskCase> = vec![
            (
                "taken and marked",
                "abc234",
                true,
                Ok(builder7()),
                vec![Marked::Done("on 1 cards were marked".to_owned())],
                None,
                1,
                vec![vec![ASKED, "builder7 (abc234) has ended", "on 1 cards"]],
            ),
            (
                "taken, held once, then marked",
                "abc234",
                true,
                Ok(builder7()),
                vec![held(), Marked::Done("marked".to_owned())],
                None,
                2,
                vec![
                    vec![ASKED, "a live lock", "trying again in 1 s"],
                    vec![ASKED, "builder7 (abc234) has ended"],
                ],
            ),
            (
                "taken, no such record",
                "abc234",
                true,
                Err("no agent record has the short id abc234".to_owned()),
                vec![Marked::Done("marked".to_owned())],
                None,
                0,
                vec![vec!["BOARD STEP LEFT UNDONE", ASKED, "no agent record"]],
            ),
            (
                "no host",
                "abc234",
                false,
                Ok(builder7()),
                vec![Marked::Done("marked".to_owned())],
                Some(NOT_HOSTED_CODE),
                0,
                vec![vec!["BOARD STEP LEFT UNDONE", "no core host runs"]],
            ),
            (
                "no short id",
                "not an id",
                true,
                Ok(builder7()),
                vec![Marked::Done("marked".to_owned())],
                Some(BAD_SHORT_ID_CODE),
                0,
                Vec::new(),
            ),
        ];
        for (case, sent, hosted, record, marks, refused, steps, wanted) in cases {
            LINES.with(|lines| lines.borrow_mut().clear());
            let records = Arc::new(Fake::new(Ok(None), record, marks));
            let waits = Arc::new(Waits::default());
            let ask = AgentEndedAsk {
                short_id: sent.to_owned(),
            };
            let answer = take_ended(
                hosted.then(here),
                &records,
                &waits,
                &Arc::default(),
                ask,
                to_lines,
            );
            match (refused, &answer) {
                (None, AgentEndedAnswer::Taken { words }) => {
                    assert!(words.contains(sent), "{case}: {words}");
                }
                (Some(want), AgentEndedAnswer::Refused { code, .. }) => {
                    assert_eq!(code, want, "{case}");
                }
                _ => panic!("{case}: {answer:?}"),
            }
            let looked_up = records
                .looked_up
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let want_looked_up: Vec<ShortId> = if refused.is_none() {
                vec![ShortId::parse(sent).expect("a short id")]
            } else {
                Vec::new()
            };
            assert_eq!(looked_up, want_looked_up, "{case}");
            assert_eq!(records.marked_for(), vec![builder7(); steps], "{case}");
            assert!(records.asked.lock().expect("asked").is_empty(), "{case}");
            let lines = LINES.with(|lines| lines.borrow().clone());
            assert_eq!(lines.len(), wanted.len(), "{case}: {lines:?}");
            for (line, parts) in lines.iter().zip(wanted) {
                for part in parts {
                    assert!(line.contains(part), "{case}: {lines:?}");
                }
            }
        }
    }

    #[test]
    fn a_later_terminal_close_can_mark_after_a_database_failure() {
        let ended = builder7();
        let ask = AgentEndedAsk {
            short_id: ended.short_id.as_str().to_owned(),
        };
        let records = Arc::new(Fake::new(
            Ok(Some(Holder::EndedLately(ended.clone()))),
            Ok(ended),
            vec![
                Marked::StoreFailed("database is locked".to_owned()),
                Marked::Done("the duty was marked".to_owned()),
            ],
        ));
        let waits = Arc::new(Waits::default());
        let running = Arc::default();
        LINES.with(|lines| lines.borrow_mut().clear());
        let answer = take_ended(Some(here()), &records, &waits, &running, ask, to_lines);
        assert!(matches!(answer, AgentEndedAnswer::Taken { .. }));
        LINES.with(|lines| {
            assert!(
                lines
                    .borrow()
                    .last()
                    .expect("failure")
                    .contains("database is locked")
            )
        });
        tell(
            Some(here()),
            &records,
            &waits,
            &running,
            "desktop-1",
            AgentExit::Exited(0),
            to_lines,
        );
        LINES.with(|lines| {
            assert!(
                lines
                    .borrow()
                    .last()
                    .expect("catch-up")
                    .contains("the duty was marked"),
                "{:?}",
                lines.borrow()
            )
        });
    }

    /// Asks the core, as `hylla launch` does, to mark the duties of the record of `root`, with
    /// the job run to its end on `runtime` on this thread and waits on `pause`; gives the answer
    /// and the lines it wrote.
    fn ask_ended<P: Pause>(
        runtime: &Arc<tokio::runtime::Runtime>,
        root: &Root,
        pause: P,
    ) -> (AgentEndedAnswer, Vec<String>) {
        LINES.with(|lines| lines.borrow_mut().clear());
        let runtime = Arc::clone(runtime);
        let run: Runner = Arc::new(move |job: RecordJob| runtime.block_on(job));
        let ask = AgentEndedAsk {
            short_id: root.short_id.as_str().to_owned(),
        };
        let answer = take_ended(
            Some(run),
            &root.records,
            &Arc::new(pause),
            &root.running,
            ask,
            to_lines,
        );
        (answer, LINES.with(|lines| lines.borrow().clone()))
    }

    /// `hylla launch` ended the record of an agent typed at a shell, which holds no terminal,
    /// and asked the core: the core finds the record by its short id alone and marks the
    /// agent's duty under that short id, written as the core with the id that name means. An
    /// ask of a record that ended more than [`LATE_END`] ago marks nothing, and its line says
    /// why: its name may be another agent's by now.
    ///
    /// Red: in `Stored::ended_record`, return `Err` for a record whose `terminal` is `None`; or
    /// remove the check of the record's end time against `LATE_END`.
    #[test]
    fn an_ask_marks_the_duty_of_a_record_that_holds_no_terminal() {
        for (case, ago, marked) in [
            ("ended just now", Duration::ZERO, true),
            ("ended long ago", LATE_END + Duration::from_secs(60), false),
        ] {
            let runtime = current_thread();
            let root = runtime.block_on(root_with(false, None, test_board::all_free()));
            runtime.block_on(async {
                root.settings
                    .agent_record_mark_ended_as(
                        &root.short_id,
                        (SystemTime::now() - ago).into(),
                        AgentExit::Exited(0),
                    )
                    .await
                    .expect("the launch ended the record");
            });
            let (answer, lines) = ask_ended(&runtime, &root, Waits::default());
            assert!(
                matches!(answer, AgentEndedAnswer::Taken { .. }),
                "{case}: {answer:?}"
            );
            assert_eq!(lines.len(), 1, "{case}: {lines:?}");
            let (work, card) = root.board.as_ref().expect("a board");
            if !marked {
                for part in ["BOARD STEP LEFT UNDONE", ASKED, "ended more than 120 s ago"] {
                    assert!(lines[0].contains(part), "{case}: {lines:?}");
                }
                let mark = runtime.block_on(test_board::mark_on(work, card));
                assert_eq!(mark, None, "{case}");
                continue;
            }
            assert!(
                lines[0].contains("on 1 cards were marked"),
                "{case}: {lines:?}"
            );
            runtime.block_on(async {
                let mark = test_board::mark_on(work, card).await.expect("marked");
                assert_eq!(
                    (mark.name.as_str(), mark.ending.as_str()),
                    (AGENT, root.short_id.as_str())
                );
                let told = test_board::notices(work, card, AGENT).await;
                assert_eq!(told.len(), 1, "{told:?}");
                assert_eq!(told[0].author.as_str(), CORE_WRITER);
                assert!(told[0].author.id().is_some(), "no writer id");
            });
        }
    }

    /// A pause that, at its first wait, starts and ends a newer agent of the name [`AGENT`]: a
    /// later agent drew the name while the board step waited.
    struct Newer {
        settings: SettingsDb,
        type_id: String,
        done: Mutex<bool>,
    }

    impl Pause for Newer {
        fn pause(&self, _: Duration) -> impl Future<Output = ()> + Send {
            let first = !std::mem::replace(
                &mut *self
                    .done
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                true,
            );
            let settings = self.settings.clone();
            let type_id = self.type_id.clone();
            async move {
                if !first {
                    return;
                }
                let short_id = ShortId::parse("bcdefg").expect("a short id");
                settings
                    .agent_record_save(&hylla_settings::NewAgentRecord {
                        short_id: short_id.clone(),
                        name: AGENT.to_owned(),
                        type_id,
                        terminal: None,
                        start_folder: "/agents/bcdefg".into(),
                        hylla_made_start_folder: false,
                        working_folder: None,
                        started_at: (SystemTime::now() + Duration::from_secs(1)).into(),
                        host: None,
                    })
                    .await
                    .expect("the newer record is saved");
                settings
                    .agent_record_mark_living(&short_id)
                    .await
                    .expect("living");
                settings
                    .agent_record_mark_ended(&short_id, SystemTime::now().into())
                    .await
                    .expect("ended");
            }
        }
    }

    /// A try again after a newer agent of the same name started gives up with its line, and
    /// marks nothing: the duties of that name may be the newer agent's. The first try found the
    /// name's lock held, so it was tried again; by then the newer agent had started and ended,
    /// and the name was free.
    ///
    /// Red: in `Stored::mark_duties`, remove the `match newer_namesake(...)` check.
    #[test]
    fn a_try_again_after_a_newer_namesake_started_gives_up_and_marks_nothing() {
        let runtime = current_thread();
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        let lock: hylla_runtime::agent_end::LockRead = Box::new(move |names: &[String]| {
            if names.iter().any(|name| name == AGENT) && counted.fetch_add(1, Ordering::SeqCst) == 0
            {
                test_board::HolderObservation::Held
            } else {
                test_board::HolderObservation::Free
            }
        });
        let root = runtime.block_on(root_with(false, None, lock));
        runtime.block_on(async {
            root.settings
                .agent_record_mark_ended_as(
                    &root.short_id,
                    SystemTime::now().into(),
                    AgentExit::Exited(0),
                )
                .await
                .expect("the launch ended the record");
        });
        let newer = Newer {
            settings: root.settings.clone(),
            type_id: root.type_id.clone(),
            done: Mutex::new(false),
        };
        let (answer, lines) = ask_ended(&runtime, &root, newer);
        assert!(
            matches!(answer, AgentEndedAnswer::Taken { .. }),
            "{answer:?}"
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("trying again in 1 s"), "{lines:?}");
        for part in [
            "BOARD STEP LEFT UNDONE",
            "the agent record bcdefg of the same name started after it did",
        ] {
            assert!(lines[1].contains(part), "{lines:?}");
        }
        assert!(
            reads.load(Ordering::SeqCst) >= 1,
            "control: the lock was read"
        );
        runtime.block_on(async {
            let (work, card) = root.board.as_ref().expect("a board");
            assert_eq!(test_board::mark_on(work, card).await, None, "marked");
        });
    }

    /// Another spelling of [`AGENT`].
    const ALIAS: &str = "builder7-old";

    /// A newer namesake is another record whose name is any spelling of the ended agent's name
    /// and that started after the ended record started. Its start is never compared with the
    /// ended record's end, so a start time taken before that end, by another process's clock,
    /// still counts. A record of another name is no namesake.
    ///
    /// Red: in `newer_namesake`, read the records of `ended.name` alone, or compare their start
    /// times with the record's `ended_at`.
    #[test]
    fn a_newer_namesake_is_any_spelling_started_after_the_record() {
        for (case, newer, found) in [
            ("none", None, false),
            ("the same name, started before the end", Some(AGENT), true),
            ("another spelling", Some(ALIAS), true),
            ("another name", Some("builder8"), false),
        ] {
            let runtime = current_thread();
            let root = runtime.block_on(root_with(false, None, test_board::all_free()));
            let newer_id = ShortId::parse("bcdefg").expect("a short id");
            let got = runtime.block_on(async {
                root.settings
                    .agent_record_mark_ended_as(
                        &root.short_id,
                        (SystemTime::now() + Duration::from_secs(10)).into(),
                        AgentExit::Exited(0),
                    )
                    .await
                    .expect("the launch ended the record");
                let sessions = root.dirs.board_sessions().path.into_std_path_buf();
                std::fs::create_dir_all(&sessions).expect("the sessions folder");
                root.settings
                    .board_aliases_set(
                        &sessions,
                        &hylla_settings::BoardAliases {
                            aliases: [(ALIAS.to_owned(), AGENT.to_owned())].into(),
                        },
                    )
                    .await
                    .expect("the alias");
                if let Some(name) = newer {
                    root.settings
                        .agent_record_save(&hylla_settings::NewAgentRecord {
                            short_id: newer_id.clone(),
                            name: name.to_owned(),
                            type_id: root.type_id.clone(),
                            terminal: None,
                            start_folder: "/agents/bcdefg".into(),
                            hylla_made_start_folder: false,
                            working_folder: None,
                            started_at: (SystemTime::now() + Duration::from_secs(5)).into(),
                            host: None,
                        })
                        .await
                        .expect("the newer record is saved");
                }
                newer_namesake(&root.settings, &builder7()).await
            });
            assert_eq!(got, Ok(found.then(|| newer_id.clone())), "{case}");
        }
    }

    /// A record has one job of tries at a time. While the job of an ask runs, a second ask of
    /// the same record is taken and starts no job, and an end of its terminal says so and runs
    /// no step. The same holds for an ask just after the job finished.
    ///
    /// Red: in `Running::claim`, give a place every time.
    #[test]
    fn a_record_has_one_job_of_tries_at_a_time() {
        LINES.with(|lines| lines.borrow_mut().clear());
        let records = Arc::new(Fake::new(
            Ok(Some(Holder::EndedNow(builder7()))),
            Ok(builder7()),
            vec![Marked::Done("marked".to_owned())],
        ));
        let waits = Arc::new(Waits::default());
        let running = Arc::new(Running::default());
        let kept: Arc<Mutex<Vec<RecordJob>>> = Arc::default();
        let keep: Runner = {
            let kept = Arc::clone(&kept);
            Arc::new(move |job: RecordJob| {
                kept.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(job);
            })
        };
        let kept_jobs = || {
            kept.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len()
        };
        let ask = || AgentEndedAsk {
            short_id: "abc234".to_owned(),
        };
        let first = take_ended(
            Some(Arc::clone(&keep)),
            &records,
            &waits,
            &running,
            ask(),
            to_lines,
        );
        let second = take_ended(Some(keep), &records, &waits, &running, ask(), to_lines);
        assert!(
            matches!(&first, AgentEndedAnswer::Taken { words } if !words.contains("already")),
            "{first:?}"
        );
        assert!(
            matches!(&second, AgentEndedAnswer::Taken { words } if words.contains("already runs")),
            "{second:?}"
        );
        assert_eq!(kept_jobs(), 1, "a second job started");
        tell(
            Some(here()),
            &records,
            &waits,
            &running,
            "desktop-7",
            AgentExit::Signalled(1),
            to_lines,
        );
        assert!(records.marked_for().is_empty(), "the end ran a step");
        let job = kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop()
            .expect("the first job");
        current_thread().block_on(job);
        assert_eq!(records.marked_for(), vec![builder7()]);
        let third = take_ended(Some(here()), &records, &waits, &running, ask(), to_lines);
        assert!(
            matches!(&third, AgentEndedAnswer::Taken { words } if words.contains("already finished")),
            "{third:?}"
        );
        assert_eq!(
            records.marked_for(),
            vec![builder7()],
            "a completed job ran again"
        );
        let lines = LINES.with(|lines| lines.borrow().clone());
        assert!(
            lines
                .iter()
                .any(|line| line.contains("already runs, so this end starts no other")),
            "{lines:?}"
        );
    }

    /// A board step that found the name held for a cause that stays is left at once, with its
    /// line; one whose cause may pass is tried again until the waits run out.
    ///
    /// Red: in `Stored::mark_duties`, remove `if why.may_pass()`.
    #[test]
    fn a_held_name_is_tried_again_only_for_a_cause_that_may_pass() {
        use test_board::{HolderObservation, HolderUnknown};
        for (case, seen, again, words) in [
            (
                "no lock read here",
                HolderUnknown::UnsupportedPlatform,
                false,
                "this platform cannot read board-name locks",
            ),
            (
                "a failed read",
                HolderUnknown::Io {
                    operation: "open lock",
                    code: Some(13),
                },
                true,
                "open lock failed",
            ),
        ] {
            let lock: hylla_runtime::agent_end::LockRead = Box::new(move |names: &[String]| {
                if names.iter().any(|name| name == AGENT) {
                    HolderObservation::Unknown(seen)
                } else {
                    HolderObservation::Free
                }
            });
            let runtime = current_thread();
            let root = runtime.block_on(root_with(false, Some(TERMINAL), lock));
            let lines = end_terminal(&runtime, &root);
            let tries = if again { AGAIN.len() + 1 } else { 1 };
            assert_eq!(lines.len(), tries + 1, "{case}: {lines:?}");
            let last = lines.last().expect("a line");
            for part in ["BOARD STEP LEFT UNDONE", words] {
                assert!(last.contains(part), "{case}: {lines:?}");
            }
            assert_eq!(
                last.contains("gave up after 8 tries"),
                again,
                "{case}: {lines:?}"
            );
            let (work, card) = root.board.as_ref().expect("a board");
            let mark = runtime.block_on(test_board::mark_on(work, card));
            assert_eq!(mark, None, "{case}");
        }
    }

    /// A runtime whose jobs run on this thread, shared by a test's own reads and its ends.
    fn current_thread() -> Arc<tokio::runtime::Runtime> {
        Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime"),
        )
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
        ) -> Result<Option<Holder>, String> {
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

        async fn ended_record(&self, _: ShortId) -> Result<Ended, String> {
            Err("no ask of this test names a record".to_owned())
        }

        async fn mark_duties(&self, _: Ended) -> Marked {
            Marked::Left("no end of this test ends a record".to_owned())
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
        let endeds = EndedSlot::default();
        let records = Sent {
            sent,
            later_recorded: tokio::sync::Notify::new(),
        };
        answer_once_settled(&host, slot.clone(), &endeds, records, no_line);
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
