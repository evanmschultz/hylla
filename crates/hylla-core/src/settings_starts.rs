//! The agents' records a launch saves and takes back, kept in the settings database through the
//! runtime's own draw.
//!
//! The launch's trait is sync, and the runtime's calls are async. This crate has no async
//! runtime of its own, so each call goes, as a job, to the runner the maker gives, on its tokio
//! runtime, and the
//! caller's thread waits for the job's answer within a bound. A job whose answer comes too late,
//! or never, is a refusal. A record such a late job saved is taken back by the job itself, and a
//! late removal is told too. The maker is told of either once the job runs to its end; a job its
//! runtime drops before then tells nothing.

use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use hylla_config::DataDirs;
use hylla_runtime::{
    AdmissionRead, AgentStartError, DrawAgent, DrawnAgent, GateProgram, LaunchAsk, LaunchError,
    LaunchFault, LaunchPreview, LaunchWho, PreviewProgram, PromptFrom, draw_agent, launch_preview,
};
use hylla_settings::{
    AgentHost, AgentTypeStartLineError, LaunchCall, SettingsDb, ShortId, StartRowsError,
};

use crate::launch_in_tab::{
    AgentStarts, CallRefusal, LaunchRequest, Removal, RemovalFailed, SaveRefused, Saved,
    StartRefused,
};

/// One call's work, as the runner gets it.
pub type RecordJob = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// Runs each job it is given to its end, on a tokio runtime of the maker's: the runtime's draw
/// spawns a tokio task, and outside a tokio runtime that panics, which ends every save as a
/// refusal with no cause shown. It must return at once: the caller's thread waits for the job,
/// not for the runner.
pub type RunRecordJob = Box<dyn Fn(RecordJob) + Send + Sync>;

/// Tells the maker of a save or a removal whose answer nobody waited for any more. It is called
/// on the runner's runtime, so it must return at once.
pub type TellUnheard = Arc<dyn Fn(&Unheard) + Send + Sync>;

/// A call whose job ended after its caller had stopped waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unheard {
    /// A save made a record. The caller was told the save refused, so the job took the record
    /// back.
    Saved {
        /// The record's short id.
        short_id: String,
        /// The agent's name the record holds.
        name: String,
        /// Whether the record was removed. When not, it stays starting and holds its name and
        /// its terminal until a person removes it.
        removed: bool,
    },
    /// A removal ended. The caller was told it failed, so a launch said the record must be
    /// removed by hand.
    Removal {
        /// The record's short id.
        short_id: String,
        /// Whether the record was removed after all.
        removed: bool,
    },
}

impl fmt::Display for Unheard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Saved {
                short_id,
                name,
                removed: true,
            } => write!(
                f,
                "the record {short_id} of agent {name} was saved after its launch stopped \
                 waiting, and was removed"
            ),
            Self::Saved {
                short_id,
                name,
                removed: false,
            } => write!(
                f,
                "the record {short_id} of agent {name} was saved after its launch stopped \
                 waiting, and could not be removed; it holds the name until it is removed by hand"
            ),
            Self::Removal {
                short_id,
                removed: true,
            } => write!(
                f,
                "the record {short_id} was removed after its launch stopped waiting; it needs no \
                 removal by hand"
            ),
            Self::Removal {
                short_id,
                removed: false,
            } => write!(
                f,
                "the record {short_id} could not be removed, and its launch had stopped waiting; \
                 it holds its name until it is removed by hand"
            ),
        }
    }
}

/// What the check of a start reads beside the launch's own request: the values the launched
/// command will have, so the check reads the start line as that command will.
#[derive(Debug, Clone)]
pub struct PreviewParts {
    /// The resolved data root.
    pub dirs: DataDirs,
    /// The person's home folder; a start line that uses it is refused when this is `None`.
    pub home: Option<PathBuf>,
    /// The host's own Hylla program.
    pub program: GateProgram,
    /// The search path the first word of the start line is found through, in the form of
    /// `PATH`: the program word, or the first wrapper when the line has one. When this is
    /// `None`, no program is found, so the check refuses every start.
    pub search_path: Option<OsString>,
}

/// What the maker gives for one launch. The launch's agent type and start folder come from its
/// request, so the record and the tab cannot be given two different ones.
pub struct OneStart {
    /// The open settings database the record is saved in.
    pub settings: SettingsDb,
    /// The read of the serves' locks, as `hylla_runtime::board_admission` makes it. It serves
    /// one save.
    pub admission: AdmissionRead,
    /// Whether Hylla made the start folder.
    pub hylla_made_start_folder: bool,
    /// The folder the agent works in, when it has one: an absolute path.
    pub working_folder: Option<String>,
    /// The calling process's claim as a host of agents, which the record stores; `None` stores
    /// none. The maker keeps a clone for as long as the agent lives.
    pub host: Option<Arc<AgentHost>>,
    /// What the check of the start reads.
    pub preview: PreviewParts,
    /// The runner every job goes to.
    pub run: RunRecordJob,
    /// How long each call waits for its job's answer. Past it the call refuses. A launch runs
    /// up to four jobs, two for the check, the save and a removal, so beside its request's own
    /// bound it can wait up to four times this. A zero wait refuses every call, while each job
    /// still runs: a save then saves, takes its record back and uses up a short id.
    pub wait: Duration,
    /// Where a call whose job ended after its caller stopped waiting is told.
    pub unheard: TellUnheard,
}

/// The agents' records of one launch, in the settings database: the check, the one save and the
/// removal [`crate::launch_in_tab()`] asks for.
///
/// Call the launch from a thread of no async runtime, such as a blocking thread. On one of the
/// runner's own runtime threads, the job can wait behind the very thread that waits for it, and
/// every call then refuses at its bound.
///
/// The check is the runtime's preview of the launch: it refuses an agent type other than the
/// request's, a type the database does not have, a start line the type does not give or the
/// values do not fill, a prompt the line has no place for, a line whose program is not on the
/// preview's search path, and a preview that filled another type's line because the name
/// changed hands while it was checked. Each refusal says which of these it is. It saves
/// nothing.
pub struct SettingsStarts {
    settings: SettingsDb,
    /// Taken by the one save.
    admission: Mutex<Option<AdmissionRead>>,
    // A successful save transfers the claim from its job to this one-shot opener.
    handoff: Mutex<Option<hylla_settings::TabHandoff>>,
    type_id: String,
    /// `None` when the request's start folder is not UTF-8, which the launch refuses first.
    start_folder: Option<String>,
    hylla_made_start_folder: bool,
    working_folder: Option<String>,
    host: Option<Arc<AgentHost>>,
    preview: PreviewParts,
    run: RunRecordJob,
    wait: Duration,
    unheard: TellUnheard,
}

impl SettingsStarts {
    /// The records of the launch `request` asks for, with what `one` gives. Pass the same
    /// `request` to the launch.
    #[must_use]
    pub fn new(one: OneStart, request: &LaunchRequest) -> Self {
        let OneStart {
            settings,
            admission,
            hylla_made_start_folder,
            working_folder,
            host,
            preview,
            run,
            wait,
            unheard,
        } = one;
        Self {
            settings,
            admission: Mutex::new(Some(admission)),
            handoff: Mutex::new(None),
            type_id: request.agent_type.clone(),
            start_folder: request.start_folder.to_str().map(str::to_owned),
            hylla_made_start_folder,
            working_folder,
            host,
            preview,
            run,
            wait,
            unheard,
        }
    }

    /// Hands `job` to the runner. False when the runner panicked.
    fn hand(&self, job: RecordJob) -> bool {
        panic::catch_unwind(AssertUnwindSafe(|| (self.run)(job))).is_ok()
    }

    /// Runs `work` through the runner and gives its answer, or `None` when none came in time.
    fn ask<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static) -> Option<T> {
        let (reply, wait) = answer_ends();
        let handed = self.hand(Box::pin(async move {
            // A caller that stopped waiting needs no answer.
            let _ = reply.send(work.await);
        }));
        wait.within(handed, self.wait)
    }
}

impl AgentStarts for SettingsStarts {
    fn check_start(
        &self,
        agent_type: &str,
        prompt: &str,
        extra_words: &[String],
        call: &LaunchCall,
    ) -> Result<(), StartRefused> {
        let Some(folder) = self.start_folder.clone() else {
            return Err(StartRefused::StartFolderNotText);
        };
        if agent_type != self.type_id {
            return Err(StartRefused::OtherType);
        }
        // The preview takes the type by its name, and the save draws by its id. So the name is
        // read by the id first, and the preview must say it filled the line of that same id: a
        // type renamed in between, its old name given to another type, is refused, never
        // checked on the other type's line. The id compared is the one the preview's own read
        // gave, so a name given back afterwards changes nothing.
        let (settings, type_id) = (self.settings.clone(), self.type_id.clone());
        let named = self.ask(async move {
            match settings.agent_type_get(&type_id).await {
                Ok(Some(row)) => Ok(row.declaration.name),
                Ok(None) => Err(StartRefused::NoSuchType),
                Err(_) => Err(StartRefused::NotRead),
            }
        });
        let name = named.ok_or(StartRefused::NoAnswer)??;
        let (settings, type_id) = (self.settings.clone(), self.type_id.clone());
        let PreviewParts {
            dirs,
            home,
            program,
            search_path,
        } = self.preview.clone();
        let (prompt, extra) = (prompt.to_owned(), extra_words.to_vec());
        let asked = Asked {
            profile: call.profile.is_some(),
            edits: !LaunchCall {
                profile: None,
                ..call.clone()
            }
            .is_empty(),
        };
        let call = call.clone();
        let fits = self.ask(async move {
            let ask = LaunchAsk {
                artifact_id: None,
                settings,
                dirs,
                who: LaunchWho::Type {
                    name,
                    start_folder: PathBuf::from(folder),
                    agent_name: None,
                },
                prompt: Some(PromptFrom::Text(prompt)),
                extra,
                home,
                program,
                search_path,
                call,
            };
            preview_fits(launch_preview(&ask).await, &type_id, asked)
        });
        fits.ok_or(StartRefused::NoAnswer)?
    }

    fn save_starting(&self, name: Option<&str>, session: &str) -> Result<Saved, SaveRefused> {
        let Some(start_folder) = self.start_folder.clone() else {
            return Err(SaveRefused::Other);
        };
        let taken = self
            .admission
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(admission) = taken else {
            return Err(SaveRefused::Other);
        };
        let handoff = hylla_settings::TabHandoff::claim(
            self.preview.dirs.agent_hosts().path.as_std_path(),
            session,
        )
        .map_err(|_| SaveRefused::Other)?;
        let input = DrawAgent {
            settings: self.settings.clone(),
            admission,
            type_id: self.type_id.clone(),
            name: name.map(str::to_owned),
            terminal: Some(session.to_owned()),
            start_folder,
            hylla_made_start_folder: self.hylla_made_start_folder,
            working_folder: self.working_folder.clone(),
            started_at: SystemTime::now(),
            host: self.host.clone(),
            take_over: Some(self.preview.dirs.clone()),
        };
        let settings = self.settings.clone();
        let tell = Arc::clone(&self.unheard);
        let (reply, wait) = answer_ends();
        let handed = self.hand(Box::pin(async move {
            if let Err((Ok(drawn), _guard)) = reply.send((draw_agent(input).await, handoff)) {
                // The caller heard a refusal, so only this job can take the record back.
                take_back(&settings, drawn, &*tell).await;
            }
        }));
        match wait.within(handed, self.wait) {
            Some((Ok(drawn), guard)) => {
                *self.handoff.lock().unwrap_or_else(PoisonError::into_inner) = Some(guard);
                Ok(Saved {
                    short_id: drawn.short_id.as_str().to_owned(),
                    name: drawn.name,
                })
            }
            Some((Err(refusal), _)) => Err(refused(&refusal)),
            None => Err(SaveRefused::Other),
        }
    }

    fn remove_unstarted(&self, short_id: &str) -> Result<Removal, RemovalFailed> {
        let Ok(short_id) = ShortId::parse(short_id) else {
            return Err(RemovalFailed);
        };
        let settings = self.settings.clone();
        let tell = Arc::clone(&self.unheard);
        let (reply, wait) = answer_ends();
        let handed = self.hand(Box::pin(async move {
            let removal = match settings.agent_record_remove_failed_start(&short_id).await {
                Ok(()) => Ok(Removal::Removed),
                Err(hylla_settings::SettingsError::AgentRecordNotFound { .. }) => {
                    Ok(Removal::AlreadyGone)
                }
                Err(_) => Err(RemovalFailed),
            };
            if reply.send(removal).is_err() {
                // The caller heard a failure, so only this job can say how the removal ended.
                tell(&Unheard::Removal {
                    short_id: short_id.as_str().to_owned(),
                    removed: removal.is_ok(),
                });
            }
        }));
        wait.within(handed, self.wait).unwrap_or(Err(RemovalFailed))
    }
}

/// The launch's refusal for the draw's: a given name another agent or a board session holds is
/// a taken name, a given name that is no board name or starts with a hyphen keeps its own kind,
/// and every other refusal is another reason.
fn refused(refusal: &AgentStartError) -> SaveRefused {
    match refusal {
        AgentStartError::NameTaken { .. }
        | AgentStartError::NameHeldByAnotherType { .. }
        | AgentStartError::BoardUnreadable { .. } => SaveRefused::NameTaken(refusal.to_string()),
        AgentStartError::GivenNameInvalid { .. } => SaveRefused::GivenNameInvalid,
        AgentStartError::GivenNameHyphen { .. } => SaveRefused::GivenNameHyphen,
        _ => SaveRefused::Other,
    }
}

/// What a launch's call asks for beyond its type's own line.
#[derive(Clone, Copy)]
struct Asked {
    /// A start profile of its own.
    profile: bool,
    /// Changes to the line: a model, the before text or the components.
    edits: bool,
}

/// The check's answer for `preview`, read for the type `type_id`: the line must be of that
/// type, and the file it starts must be found (the program, or the first wrapper of a wrapped
/// line), so the typed command starts what the check read.
fn preview_fits(
    preview: Result<LaunchPreview, LaunchError>,
    type_id: &str,
    asked: Asked,
) -> Result<(), StartRefused> {
    let preview = preview.map_err(|stopped| preview_refusal(&stopped.source, asked))?;
    if preview.type_id != type_id {
        return Err(StartRefused::TypeChanged);
    }
    match preview.program {
        // On a wrapped line the launch starts the first wrapper, so that is the file that
        // must be found; the words it is handed are found by the wrapper's own means.
        PreviewProgram::Found(_) | PreviewProgram::Wrapped { .. } => Ok(()),
        PreviewProgram::NoProgram(_) => Err(StartRefused::NoProgram),
    }
}

/// The check's refusal for the preview's `fault`, for a launch whose call `asked` for what it
/// says.
fn preview_refusal(fault: &LaunchFault, asked: Asked) -> StartRefused {
    match fault {
        LaunchFault::NoPlaceForPrompt { .. } => StartRefused::NoPromptPlace,
        LaunchFault::RepeatedFlag(_) => StartRefused::RepeatedFlag,
        LaunchFault::ProfileNameBlank => StartRefused::NoSuchProfile,
        LaunchFault::Call(edit) => StartRefused::CallRefused(CallRefusal::Edit(edit.clone())),
        LaunchFault::Line(line) => line_refusal(line, asked),
        _ => StartRefused::LineNotFilled,
    }
}

/// The check's refusal for the store's refusal of a start line. The type was read by its id
/// just before, so a name no type holds now means the type changed. A missing profile is the
/// one the launch asked for when it asked for one, else the type's own. A missing profile whose
/// asked name looks like a key value is still a missing profile; its name is not shown. An edit
/// that does not fit, a component it names that no row has, and a line the edits leave unable
/// to start are the call's refusal when the call asked for edits, each with its reason: the
/// reason shows no value the person typed, so a caller that cannot preview learns why.
fn line_refusal(line: &AgentTypeStartLineError, asked: Asked) -> StartRefused {
    let profile_asked = asked.profile;
    match line {
        AgentTypeStartLineError::UnknownId { .. } => StartRefused::NoSuchType,
        AgentTypeStartLineError::UnknownName { .. } => StartRefused::TypeChanged,
        AgentTypeStartLineError::NoStartProfile { .. } => StartRefused::NoStartLine,
        AgentTypeStartLineError::NoModel { .. } => StartRefused::LineNotFilled,
        AgentTypeStartLineError::Line(rows) => match rows.as_ref() {
            StartRowsError::ProfileNotFound { .. } | StartRowsError::KeyLikeName { .. }
                if profile_asked =>
            {
                StartRefused::NoSuchProfile
            }
            StartRowsError::ProfileNotFound { .. } => StartRefused::NoStartLine,
            StartRowsError::Edit(edit) => {
                StartRefused::CallRefused(CallRefusal::Edit(edit.clone()))
            }
            StartRowsError::ComponentNotFound { name } if asked.edits => {
                StartRefused::CallRefused(CallRefusal::NoComponent(name.as_str().to_owned()))
            }
            StartRowsError::Profile { fault, .. } if asked.edits => {
                StartRefused::CallRefused(CallRefusal::Line(fault.kind()))
            }
            StartRowsError::KeyLikeName { .. } if asked.edits => {
                StartRefused::CallRefused(CallRefusal::KeyLikeName)
            }
            StartRowsError::Storage(_) => StartRefused::NotRead,
            _ => StartRefused::LineNotFilled,
        },
    }
}

/// Removes the record `drawn` names, and tells `tell` whether it was removed.
async fn take_back(
    settings: &SettingsDb,
    drawn: DrawnAgent,
    tell: &(dyn Fn(&Unheard) + Send + Sync),
) {
    let removed = settings
        .agent_record_remove_failed_start(&drawn.short_id)
        .await
        .is_ok();
    tell(&Unheard::Saved {
        short_id: drawn.short_id.as_str().to_owned(),
        name: drawn.name,
        removed,
    });
}

/// The two ends of one job's answer.
fn answer_ends<T>() -> (Reply<T>, Wait<T>) {
    let (sender, heard) = mpsc::sync_channel(1);
    let gave_up = Arc::new(Mutex::new(false));
    (
        Reply {
            sender,
            gave_up: Arc::clone(&gave_up),
        },
        Wait { heard, gave_up },
    )
}

/// The job's end of its answer.
struct Reply<T> {
    sender: SyncSender<T>,
    /// Set once the caller stopped waiting.
    gave_up: Arc<Mutex<bool>>,
}

impl<T> Reply<T> {
    /// Sends `value` to the caller, or gives it back when the caller stopped waiting.
    fn send(self, value: T) -> Result<(), T> {
        // Held through the send, so the caller stops waiting wholly before it or after it.
        let gave_up = self.gave_up.lock().unwrap_or_else(PoisonError::into_inner);
        if *gave_up {
            return Err(value);
        }
        self.sender.try_send(value).map_err(|unsent| match unsent {
            TrySendError::Full(value) | TrySendError::Disconnected(value) => value,
        })
    }
}

/// The caller's end of a job's answer.
struct Wait<T> {
    heard: Receiver<T>,
    gave_up: Arc<Mutex<bool>>,
}

impl<T> Wait<T> {
    /// The answer, waited for up to `bound` when the job was handed over. Then the caller stops
    /// waiting: an answer sent before that is still taken, and a later one goes back to its job.
    /// A job dropped unanswered ends the wait at once.
    fn within(self, handed: bool, bound: Duration) -> Option<T> {
        if handed && let Ok(value) = self.heard.recv_timeout(bound) {
            return Some(value);
        }
        self.give_up()
    }

    /// Stops waiting, and takes an answer that was sent before. While this end still stands,
    /// the channel would take a later answer too, and drop it with this end: the flag sends that
    /// answer back to its job instead.
    fn give_up(&self) -> Option<T> {
        *self.gave_up.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.heard.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::fs;
    use std::future::Future;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError, mpsc};
    use std::time::{Duration, SystemTime};

    use hylla_config::{DataDirs, PathProvenance, ResolvedPath};
    use hylla_runtime::core_host::{
        CoreHost, CoreRegistry, ForkLock, HostConfig, HostLimits, HostReport, LEAST_ROUND_GAP,
        SystemClock,
    };
    use hylla_runtime::{GateProgram, agent_end::test_board};
    use hylla_settings::launcher_arguments::VALUE_LIMIT;
    use hylla_settings::{LaunchCall, ProfileName, SettingsDb, StartEntry, StartPart};

    use super::{
        Asked, OneStart, PreviewParts, RecordJob, RunRecordJob, SettingsStarts, TellUnheard,
        Unheard, answer_ends, line_refusal,
    };
    use crate::launch_in_tab::{
        AgentStarts, CallRefusal, LaunchRequest, SaveRefused, StartRefused, Terminal,
    };

    /// The failure bound of every wait. A passing test never waits this long.
    const BOUND: Duration = Duration::from_secs(10);
    /// The bound each record call waits for its job.
    const CALL: Duration = Duration::from_secs(5);
    /// The shipped agent type every check starts from.
    const TYPE_NAME: &str = "builder";
    /// The program word of the shipped type's start line.
    const PROGRAM_WORD: &str = "claude";
    /// The prompt every check passes.
    const PROMPT: &str = "a prompt\n";
    /// A start profile name no row has, in the shape of a live key: made up.
    const KEY_LIKE_PROFILE: &str = "sk_live_FAKEfake0FAKEfake0FA";

    /// A launch's call that asks only for the start profile `profile`.
    fn profiled(profile: &str) -> LaunchCall {
        LaunchCall {
            profile: Some(profile.to_owned()),
            ..LaunchCall::default()
        }
    }
    /// The terminal session every save names.
    const SESSION: &str = "agent-tab-1";

    /// A component no row has is the launch's own change refused only when the launch asked for
    /// changes; with none asked it is the stored profile's, and the line is not filled.
    ///
    /// Red: in `line_refusal`, drop `if asked.edits` from the `ComponentNotFound` arm.
    #[test]
    fn a_missing_component_is_the_calls_refusal_only_when_it_asked_for_changes() {
        let missing = || {
            hylla_settings::AgentTypeStartLineError::Line(Box::new(
                hylla_settings::StartRowsError::ComponentNotFound {
                    name: ProfileName::parse("no-such-component").expect("a name"),
                },
            ))
        };
        let asked = |edits| Asked {
            profile: false,
            edits,
        };
        assert_eq!(
            line_refusal(&missing(), asked(true)),
            StartRefused::CallRefused(CallRefusal::NoComponent("no-such-component".to_owned()))
        );
        assert_eq!(
            line_refusal(&missing(), asked(false)),
            StartRefused::LineNotFilled
        );
    }

    /// It fails when an answer sent after its caller stopped waiting, while the caller's end
    /// still stands, is taken by the channel instead of going back to its job.
    #[test]
    fn an_answer_after_the_caller_gave_up_goes_back_to_its_job() {
        let (reply, wait) = answer_ends::<u8>();
        assert_eq!(wait.give_up(), None);
        assert_eq!(reply.send(7), Err(7));
    }

    /// It fails when an answer sent before its caller stopped waiting is lost. Control for the
    /// check above.
    #[test]
    fn an_answer_before_the_caller_gave_up_is_taken() {
        let (reply, wait) = answer_ends::<u8>();
        assert_eq!(reply.send(7), Ok(()));
        assert_eq!(wait.give_up(), Some(7));
    }

    /// The core's real host, with one tick piece that runs every job queued for it, in order.
    struct Exec {
        host: Option<CoreHost>,
        queue: mpsc::Sender<RecordJob>,
    }

    impl Exec {
        fn new() -> Self {
            let (queue, queued) = mpsc::channel::<RecordJob>();
            let queued = Arc::new(Mutex::new(queued));
            let mut registry = CoreRegistry::new();
            registry.on_tick("record-jobs", move |now: SystemTime| {
                let ready: Vec<RecordJob> = queued
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .try_iter()
                    .collect();
                async move {
                    for job in ready {
                        job.await;
                    }
                    Ok::<_, Infallible>(now.checked_add(Duration::from_millis(1)))
                }
            });
            let host = CoreHost::spawn(
                registry,
                HostConfig {
                    limits: HostLimits {
                        longest_sleep: LEAST_ROUND_GAP,
                        piece_limit: BOUND,
                        shutdown_limit: BOUND,
                    },
                    clock: Arc::new(SystemClock),
                    report: Box::new(|_: HostReport| {}),
                    fork_lock: ForkLock::new(),
                },
            )
            .expect("start the core's host");
            Self {
                host: Some(host),
                queue,
            }
        }

        /// A runner that queues each job for the host and returns at once.
        fn runner(&self) -> RunRecordJob {
            let queue = self.queue.clone();
            Box::new(move |job: RecordJob| {
                // A host that has stopped drops the job, and the call refuses.
                let _ = queue.send(job);
            })
        }

        /// Runs `work`, named `job` in a failure, on the host and waits for its answer.
        fn block<T: Send + 'static>(
            &self,
            job: &'static str,
            work: impl Future<Output = T> + Send + 'static,
        ) -> T {
            let (answer, heard) = mpsc::channel();
            self.queue
                .send(Box::pin(async move {
                    let _ = answer.send(work.await);
                }))
                .expect("the host takes jobs");
            heard.recv_timeout(BOUND).unwrap_or_else(|e| {
                panic!("waited {BOUND:?} for the host to run the job {job:?}: {e}")
            })
        }
    }

    impl Drop for Exec {
        fn drop(&mut self) {
            if let Some(host) = self.host.take() {
                // A host that does not stop in time is left to end by itself.
                let _ = host.shutdown();
            }
        }
    }

    /// The temporary folder of one check: the data root, a start folder, a search folder that
    /// holds a stand-in of the start line's program, and one that holds nothing.
    struct Place {
        /// Removed when the check leaves.
        _dir: tempfile::TempDir,
        root: PathBuf,
        start: PathBuf,
        with_program: PathBuf,
        without_program: PathBuf,
    }

    impl Place {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let root = fs::canonicalize(dir.path()).expect("the folder's real path");
            let start = root.join("start");
            let with_program = root.join("bin");
            let without_program = root.join("empty-bin");
            for made in [&start, &with_program, &without_program] {
                fs::create_dir(made).expect("make a folder");
            }
            let program = with_program.join(PROGRAM_WORD);
            fs::write(&program, "#!/bin/sh\n").expect("write the stand-in program");
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
                .expect("make the stand-in program runnable");
            Self {
                _dir: dir,
                root,
                start,
                with_program,
                without_program,
            }
        }

        /// A launch of type `agent_type`. Only its type and start folder are read here.
        fn request(&self, agent_type: &str) -> LaunchRequest {
            LaunchRequest {
                socket: self.root.join("s.sock"),
                session: SESSION.into(),
                space: "space-7".into(),
                requested_space: Some("space-7".into()),
                agent_type: agent_type.into(),
                name: None,
                start_folder: self.start.clone(),
                prompt_folder: self.root.clone(),
                hylla: self.root.join("hylla"),
                prompt: PROMPT.into(),
                extra_words: Vec::new(),
                call: LaunchCall::default(),
                within: CALL,
                terminal: Terminal {
                    argv: vec!["/bin/sh".into()],
                    env: Vec::new(),
                    cols: 80,
                    rows: 24,
                    ring_bytes: 1024,
                    name_max_chars: 64,
                },
            }
        }
    }

    /// A settings database in memory, with the shipped rows, and the check's data root. Nothing
    /// here reads the settings file by its path, so none is made: a new file's first open runs
    /// every migration with a disk flush each, which is set-up and not what a check measures.
    struct Store {
        dirs: DataDirs,
        settings: SettingsDb,
        /// The id of the shipped type [`TYPE_NAME`].
        type_id: String,
    }

    impl Store {
        fn new(exec: &Exec, root: &Path) -> Self {
            let root = root.to_str().expect("a utf-8 folder").to_owned();
            let under = |name: &str| ResolvedPath {
                path: format!("{root}/{name}").into(),
                provenance: PathProvenance::UnderRoot,
            };
            let dirs = DataDirs {
                root: ResolvedPath {
                    path: root.clone().into(),
                    provenance: PathProvenance::UnderRoot,
                },
                corpus_db: under("hylla.db"),
                settings_db: under("settings.db"),
                blobs: under("blobs"),
            };
            let settings = exec
                .block("open the settings database", SettingsDb::open_in_memory())
                .expect("open the settings database");
            let seeded = settings.clone();
            let type_id = exec.block("seed the shipped rows", async move {
                seeded
                    .seed_default_start_rows()
                    .await
                    .expect("seed the start rows");
                seeded
                    .seed_default_agent_types()
                    .await
                    .expect("seed the agent types");
                seeded
                    .agent_type_get_by_name(TYPE_NAME)
                    .await
                    .expect("read the shipped type")
                    .expect("the shipped type")
                    .id
            });
            Self {
                dirs,
                settings,
                type_id,
            }
        }

        /// Stores a copy of the shipped type as `name`, with the start profile `profile`, and
        /// gives its id.
        fn type_with_profile(&self, exec: &Exec, name: &str, profile: &str) -> String {
            let settings = self.settings.clone();
            let (name, profile) = (name.to_owned(), profile.to_owned());
            exec.block("store a type with a profile", async move {
                let mut declared = settings
                    .agent_type_get_by_name(TYPE_NAME)
                    .await
                    .expect("read the shipped type")
                    .expect("the shipped type")
                    .declaration;
                declared.name = name;
                declared.profile = profile;
                settings
                    .agent_type_upsert(None, &declared.stated())
                    .await
                    .expect("store the type")
                    .id
            })
        }

        /// Stores a type whose start line is the program word alone, with no place for a
        /// prompt, and gives its id.
        fn quiet_type(&self, exec: &Exec) -> String {
            let settings = self.settings.clone();
            exec.block("store a profile with no place for a prompt", async move {
                let only_program = StartEntry {
                    component: ProfileName::parse("claude-program").expect("a name"),
                    optional: false,
                };
                settings
                    .start_profile_create(
                        &ProfileName::parse("no-prompt").expect("a name"),
                        "",
                        &[only_program],
                    )
                    .await
                    .expect("the profile with no place for a prompt");
            });
            self.type_with_profile(exec, "quiet", "no-prompt")
        }

        /// The records of `request`, with jobs going to `run`, and the program word found
        /// through `search`.
        fn starts(
            &self,
            run: RunRecordJob,
            search: &Path,
            request: &LaunchRequest,
        ) -> SettingsStarts {
            let unheard: TellUnheard = Arc::new(|_: &Unheard| {});
            let one = OneStart {
                settings: self.settings.clone(),
                admission: test_board::admit_all(),
                hylla_made_start_folder: false,
                working_folder: None,
                host: None,
                preview: PreviewParts {
                    dirs: self.dirs.clone(),
                    home: Some(PathBuf::from(self.dirs.root.path.as_str()).join("home")),
                    program: GateProgram::new("/fixture/hylla").expect("an absolute program"),
                    search_path: Some(search.as_os_str().to_owned()),
                },
                run,
                wait: CALL,
                unheard,
            };
            SettingsStarts::new(one, request)
        }

        /// How many short ids were ever given.
        fn given(&self, exec: &Exec) -> usize {
            let settings = self.settings.clone();
            exec.block("read the given short ids", async move {
                settings.agent_short_ids_given().await
            })
            .expect("read the given short ids")
            .len()
        }
    }

    /// It fails when a start whose program the search path does not hold passes the check.
    /// Control: the same start passes when the search path holds the program.
    #[test]
    fn a_start_whose_program_is_not_on_the_search_path_is_refused_as_no_program() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let request = place.request(&store.type_id);
        let found = store.starts(exec.runner(), &place.with_program, &request);
        assert_eq!(
            found.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
            Ok(()),
            "control: the search path holds the program"
        );
        let missing = store.starts(exec.runner(), &place.without_program, &request);
        assert_eq!(
            missing.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
            Err(StartRefused::NoProgram)
        );
        assert_eq!(store.given(&exec), 0);
    }

    /// It fails when the check reads the type's own profile in place of the one the launch asks
    /// for, or when a profile no row has, its name in a key value's shape too, is refused as
    /// anything but a missing profile. The stand-in program is `claude`, so the shipped `codex`
    /// profile is refused as no program: that shows the asked profile was read. Nothing is saved.
    ///
    /// Red: in `line_refusal`, drop `StartRowsError::ProfileNotFound { .. } |` or
    /// `StartRowsError::KeyLikeName { .. }` from the arm that gives `NoSuchProfile`.
    #[test]
    fn the_check_reads_the_profile_the_launch_asks_for() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let request = place.request(&store.type_id);
        let starts = store.starts(exec.runner(), &place.with_program, &request);
        assert_eq!(
            starts.check_start(&store.type_id, PROMPT, &[], &profiled("claude-code")),
            Ok(()),
            "control: the type's own profile, asked for by name"
        );
        let starts = store.starts(exec.runner(), &place.with_program, &request);
        assert_eq!(
            starts.check_start(&store.type_id, PROMPT, &[], &profiled("codex")),
            Err(StartRefused::NoProgram)
        );
        let starts = store.starts(exec.runner(), &place.with_program, &request);
        assert_eq!(
            starts.check_start(&store.type_id, PROMPT, &[], &profiled("no-such-profile")),
            Err(StartRefused::NoSuchProfile)
        );
        let starts = store.starts(exec.runner(), &place.with_program, &request);
        assert_eq!(
            starts.check_start(&store.type_id, PROMPT, &[], &profiled(KEY_LIKE_PROFILE)),
            Err(StartRefused::NoSuchProfile),
            "a missing profile whose name looks like a key value"
        );
        assert_eq!(store.given(&exec), 0);
    }

    /// It fails when a launch's call with changes that fit is refused, or when a change that
    /// does not fit, a component no row has, or a line the changes leave unable to start is
    /// refused as anything but the call's refusal with its own reason, which a caller with no
    /// preview reads. Nothing is saved.
    ///
    /// Red: in `line_refusal`, drop the `StartRowsError::Edit(edit) => ...` arm, and the place
    /// no profile has is refused as a line not filled.
    #[test]
    fn the_check_reads_the_changes_the_launchs_call_makes() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let request = place.request(&store.type_id);
        let changes = |call: LaunchCall| {
            let starts = store.starts(exec.runner(), &place.with_program, &request);
            starts.check_start(&store.type_id, PROMPT, &[], &call)
        };
        let words = |w: &[&str]| w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            changes(LaunchCall {
                model: Some("claude-made-up-1".to_owned()),
                words: words(&["6.2=plan"]),
                ..LaunchCall::default()
            }),
            Ok(()),
            "control: changes that fit"
        );
        let refused = |call: LaunchCall| match changes(call) {
            Err(StartRefused::CallRefused(why)) => why,
            other => panic!("not the call's refusal: {other:?}"),
        };
        let place = refused(LaunchCall {
            drops: words(&["9"]),
            ..LaunchCall::default()
        });
        assert_eq!(
            place,
            CallRefusal::Edit(hylla_settings::CallEditError::NoPlace {
                flag: "drop",
                place: 9,
                places: 8
            })
        );
        assert_eq!(
            StartRefused::CallRefused(place).to_string(),
            "a change the launch asks for to its start line is refused: --drop names place 9, \
             and the start profile has 8; places are counted from one, in the order the profile \
             lists its components"
        );
        assert_eq!(
            refused(LaunchCall {
                uses: words(&["2=no-such-component"]),
                ..LaunchCall::default()
            }),
            CallRefusal::NoComponent("no-such-component".to_owned())
        );
        let cannot_start = refused(LaunchCall {
            adds: words(&["8=claude-channels"]),
            ..LaunchCall::default()
        });
        assert!(
            matches!(cannot_start, CallRefusal::Line(_)),
            "{cannot_start:?}"
        );
        assert!(
            cannot_start
                .to_string()
                .starts_with("after the changes the line cannot start: "),
            "{cannot_start}"
        );
        assert!(
            matches!(
                refused(LaunchCall {
                    drops: words(&["x"]),
                    ..LaunchCall::default()
                }),
                CallRefusal::Edit(hylla_settings::CallEditError::Shape { flag: "drop", .. })
            ),
            "a change not in its flag's form"
        );
        assert_eq!(store.given(&exec), 0);
    }

    /// It fails when a wrapped start line whose first wrapper the search path holds is
    /// refused, or when one whose first wrapper it does not hold passes: on a wrapped line the
    /// wrapper is the file the launch starts, and the program word is not looked for.
    ///
    /// Red: in `preview_fits`, change
    /// `PreviewProgram::Found(_) | PreviewProgram::Wrapped { .. } => Ok(()),` to
    /// `PreviewProgram::Found(_) => Ok(()),` and add
    /// `PreviewProgram::Wrapped { .. } => Err(StartRefused::NoProgram),`.
    #[test]
    fn a_wrapped_start_passes_when_its_first_wrapper_is_found_and_is_refused_when_not() {
        const WRAPPER_WORD: &str = "wrap";
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let settings = store.settings.clone();
        exec.block("store the wrapped program component", async move {
            let word = |text: &str| vec![StartPart::Text(text.to_owned())];
            settings
                .start_component_update(
                    &ProfileName::parse("claude-program").expect("a name"),
                    &[word(WRAPPER_WORD), word(PROGRAM_WORD)],
                )
                .await
                .expect("the wrapped program component");
        });
        let with_wrapper = place.root.join("wrapper-bin");
        fs::create_dir(&with_wrapper).expect("make a folder");
        let wrapper = with_wrapper.join(WRAPPER_WORD);
        fs::write(&wrapper, "#!/bin/sh\n").expect("write the stand-in wrapper");
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))
            .expect("make the stand-in wrapper runnable");
        let request = place.request(&store.type_id);

        let found = store.starts(exec.runner(), &with_wrapper, &request);
        assert_eq!(
            found.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
            Ok(()),
            "the search path holds the wrapper and not the program"
        );
        let missing = store.starts(exec.runner(), &place.with_program, &request);
        assert_eq!(
            missing.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
            Err(StartRefused::NoProgram),
            "the search path holds the program and not the wrapper"
        );
        assert_eq!(store.given(&exec), 0);
    }

    /// It fails when a check refusal is told as another cause than its own: a type id no type
    /// has, a type with no start profile, a line with no place for the prompt, a line its values
    /// cannot fill, a Claude type with no model, an extra word that gives `--model` again,
    /// another type than the request's, or a runner that drops the job.
    ///
    /// Red: in `preview_refusal`, drop
    /// `LaunchFault::RepeatedFlag(_) => StartRefused::RepeatedFlag,`. Also red: in `line_refusal`, change
    /// `AgentTypeStartLineError::NoModel { .. } => StartRefused::LineNotFilled,` to
    /// `AgentTypeStartLineError::NoModel { .. } => StartRefused::NoStartLine,`.
    #[test]
    fn each_refusal_of_the_check_names_its_own_cause() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let bin = &place.with_program;
        let check = |type_id: &str, prompt: &str| {
            let request = place.request(type_id);
            store.starts(exec.runner(), bin, &request).check_start(
                type_id,
                prompt,
                &[],
                &LaunchCall::default(),
            )
        };

        assert_eq!(check("no-such-type", PROMPT), Err(StartRefused::NoSuchType));
        let no_profile = store.type_with_profile(&exec, "no-profile", "");
        assert_eq!(check(&no_profile, PROMPT), Err(StartRefused::NoStartLine));
        let quiet = store.quiet_type(&exec);
        assert_eq!(check(&quiet, PROMPT), Err(StartRefused::NoPromptPlace));
        let too_long = "a".repeat(VALUE_LIMIT + 1);
        assert_eq!(
            check(&store.type_id, &too_long),
            Err(StartRefused::LineNotFilled)
        );
        let settings = store.settings.clone();
        let no_model = exec.block("store a type with no model", async move {
            let mut declared = settings
                .agent_type_get_by_name(TYPE_NAME)
                .await
                .expect("read the shipped type")
                .expect("the shipped type")
                .declaration;
            declared.name = "no-model".to_owned();
            declared.model.clear();
            settings
                .agent_type_upsert(None, &declared.stated())
                .await
                .expect("store the type with no model")
                .id
        });
        assert_eq!(check(&no_model, PROMPT), Err(StartRefused::LineNotFilled));

        let request = place.request(&store.type_id);
        let starts = store.starts(exec.runner(), bin, &request);
        for extra in [vec!["--model", "x"], vec!["--model=x"]] {
            let extra: Vec<String> = extra.into_iter().map(str::to_owned).collect();
            assert_eq!(
                starts.check_start(&store.type_id, PROMPT, &extra, &LaunchCall::default()),
                Err(StartRefused::RepeatedFlag),
                "{extra:?}"
            );
        }
        assert_eq!(
            starts.check_start("another-type", PROMPT, &[], &LaunchCall::default()),
            Err(StartRefused::OtherType)
        );
        let drops = store.starts(Box::new(drop::<RecordJob>), bin, &request);
        assert_eq!(
            drops.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
            Err(StartRefused::NoAnswer)
        );
        assert_eq!(store.given(&exec), 0);
    }

    /// It fails when a declared name the save finds is no board name, or one that starts with a
    /// hyphen, is told as another reason, or when such a save gives a short id.
    #[test]
    fn a_declared_name_that_is_no_board_name_or_starts_with_a_hyphen_keeps_its_kind() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let request = place.request(&store.type_id);
        let cases = [
            ("Builder 1", SaveRefused::GivenNameInvalid),
            ("-x", SaveRefused::GivenNameHyphen),
        ];
        for (name, kind) in cases {
            let starts = store.starts(exec.runner(), &place.with_program, &request);
            assert_eq!(
                starts.save_starting(Some(name), SESSION),
                Err(kind),
                "{name:?}"
            );
        }
        assert_eq!(store.given(&exec), 0);
    }
    #[test]
    fn a_typed_tab_keeps_the_handoff_until_the_daemon_lists_it() {
        use hylla_sessions::proto::{self, Listed, Tag};
        use hylla_settings::TabHandoff;
        use std::os::unix::net::{UnixListener, UnixStream};
        for visible in [false, true] {
            let place = Place::new();
            let exec = Exec::new();
            let store = Store::new(&exec, &place.root);
            let mut request = place.request(&store.type_id);
            request.name = Some("pending".into());
            let starts = store.starts(exec.runner(), &place.with_program, &request);
            let socket = request.socket.clone();
            let hosts = store.dirs.agent_hosts().path;
            let listener = UnixListener::bind(&socket).expect("listener");
            let peer = std::thread::spawn(move || {
                let mut typed = false;
                let mut protected = false;
                loop {
                    let (mut stream, _) = listener.accept().expect("accept");
                    stream.set_read_timeout(Some(BOUND)).expect("bound");
                    let Some((hello, _)) = proto::read_frame(&mut stream).expect("hello") else {
                        break;
                    };
                    assert_eq!(hello, Tag::Hello);
                    let (tag, _) = proto::read_frame(&mut stream)
                        .expect("request")
                        .expect("frame");
                    match tag {
                        Tag::Watch => proto::write_frame(&mut stream, Tag::Watching, &[])
                            .expect("watch then disconnect"),
                        Tag::Create => {
                            let attached = hylla_sessions::Attached {
                                pid: 1,
                                created: true,
                                truncated: false,
                                replay_bytes: 1,
                                cols: 80,
                                rows: 24,
                                offset: 1,
                                resumed: false,
                                sizes: Vec::new(),
                                input_timeout_ms: None,
                                space: Some("space-7".into()),
                            };
                            proto::write_json(&mut stream, Tag::Attached, &attached)
                                .expect("attach");
                            proto::write_frame(&mut stream, Tag::Replay, b"$").expect("prompt");
                            let (tag, mut line) = proto::read_frame(&mut stream)
                                .expect("input")
                                .expect("line");
                            assert_eq!(tag, Tag::Input);
                            line.push(b'\n');
                            proto::write_frame(&mut stream, Tag::Output, &line).expect("echo");
                            typed = true;
                        }
                        Tag::List => {
                            protected =
                                typed && TabHandoff::claim(hosts.as_std_path(), SESSION).is_err();
                            let session = if visible { SESSION } else { "other" };
                            proto::write_json(
                                &mut stream,
                                Tag::Listing,
                                &[Listed {
                                    session: session.into(),
                                    ..Listed::default()
                                }],
                            )
                            .expect("listing");
                        }
                        _ => panic!("unexpected {tag:?}"),
                    }
                }
                protected
            });
            let result = crate::launch_in_tab(request, &starts);
            drop(starts);
            let end = UnixStream::connect(socket).expect("end");
            end.shutdown(std::net::Shutdown::Write).expect("send EOF");
            assert!(
                peer.join().expect("peer"),
                "unprotected before visibility: {result:?}"
            );
            assert!(matches!(
                (visible, result),
                (true, crate::Launch::Typed(_)) | (false, crate::Launch::Unknown(_, _))
            ));
        }
    }

    #[test]
    fn a_saved_tab_keeps_its_handoff_until_the_opener_finishes() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let request = place.request(&store.type_id);
        let starts = store.starts(exec.runner(), &place.with_program, &request);
        starts
            .save_starting(Some("pending"), SESSION)
            .expect("save");
        let hosts = store.dirs.agent_hosts().path;
        let try_claim = || hylla_settings::TabHandoff::claim(hosts.as_std_path(), SESSION);
        assert!(try_claim().is_err(), "still opening");
        drop(starts);
        assert!(try_claim().is_ok(), "opener finished");
    }

    #[test]
    fn a_tab_exit_can_take_back_the_start_before_undo() {
        let place = Place::new();
        let exec = Exec::new();
        let store = Store::new(&exec, &place.root);
        let request = place.request(&store.type_id);
        let starts = store.starts(exec.runner(), &place.with_program, &request);
        let saved = starts
            .save_starting(Some("pending"), SESSION)
            .expect("save");
        let settings = store.settings.clone();
        exec.block("terminal end", async move {
            settings
                .agent_record_end_holding_terminal(
                    SESSION,
                    SystemTime::now().into(),
                    hylla_settings::AgentExit::Signalled(1),
                )
                .await
                .expect("end");
        });
        let removal = starts.remove_unstarted(&saved.short_id);
        assert_eq!(removal, Ok(crate::Removal::AlreadyGone));
        let reply = crate::Undone {
            why: crate::Unstarted::NotTyped(crate::Reason::ShellEnded),
            receipt: crate::Receipt {
                short_id: saved.short_id,
                name: saved.name,
                session: SESSION.into(),
            },
            removal,
            prompt_file_removed: true,
        };
        assert!(
            reply
                .to_string()
                .contains("the start was already taken back")
        );
    }
}
