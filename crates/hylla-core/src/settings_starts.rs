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
    AdmissionRead, AgentStartError, DrawAgent, DrawnAgent, GateProgram, LaunchAsk, LaunchWho,
    PromptFrom, draw_agent, launch_preview,
};
use hylla_settings::{AgentHost, SettingsDb, ShortId};

use crate::launch_in_tab::{
    AgentStarts, LaunchRequest, RemovalFailed, SaveRefused, Saved, StartRefused,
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
    /// `PATH`: the program word, or the first wrapper when the line has one.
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
    /// bound it can wait up to four times this. A zero wait refuses every call, while each job still runs:
    /// a save then saves, takes its record back and uses up a short id.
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
/// values do not fill, a prompt the line has no place for, and a preview that filled another
/// type's line because the name changed hands while it was checked. It saves nothing.
pub struct SettingsStarts {
    settings: SettingsDb,
    /// Taken by the one save.
    admission: Mutex<Option<AdmissionRead>>,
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
    ) -> Result<(), StartRefused> {
        let (Some(folder), true) = (self.start_folder.clone(), agent_type == self.type_id) else {
            return Err(StartRefused);
        };
        // The preview takes the type by its name, and the save draws by its id. So the name is
        // read by the id first, and the preview must say it filled the line of that same id: a
        // type renamed in between, its old name given to another type, is refused, never
        // checked on the other type's line. The id compared is the one the preview's own read
        // gave, so a name given back afterwards changes nothing.
        let (settings, type_id) = (self.settings.clone(), self.type_id.clone());
        let named = self.ask(async move {
            let row = settings.agent_type_get(&type_id).await.ok().flatten()?;
            Some(row.declaration.name)
        });
        let Some(Some(name)) = named else {
            return Err(StartRefused);
        };
        let (settings, type_id) = (self.settings.clone(), self.type_id.clone());
        let PreviewParts {
            dirs,
            home,
            program,
            search_path,
        } = self.preview.clone();
        let (prompt, extra) = (prompt.to_owned(), extra_words.to_vec());
        let fits = self.ask(async move {
            let ask = LaunchAsk {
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
            };
            launch_preview(&ask)
                .await
                .is_ok_and(|preview| preview.type_id == type_id)
        });
        if fits == Some(true) {
            Ok(())
        } else {
            Err(StartRefused)
        }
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
        };
        let settings = self.settings.clone();
        let tell = Arc::clone(&self.unheard);
        let (reply, wait) = answer_ends();
        let handed = self.hand(Box::pin(async move {
            if let Err(Ok(drawn)) = reply.send(draw_agent(input).await) {
                // The caller heard a refusal, so only this job can take the record back.
                take_back(&settings, drawn, &*tell).await;
            }
        }));
        match wait.within(handed, self.wait) {
            Some(Ok(drawn)) => Ok(Saved {
                short_id: drawn.short_id.as_str().to_owned(),
                name: drawn.name,
            }),
            Some(Err(refusal)) => Err(refused(&refusal)),
            None => Err(SaveRefused::Other),
        }
    }

    fn remove_unstarted(&self, short_id: &str) -> Result<(), RemovalFailed> {
        let Ok(short_id) = ShortId::parse(short_id) else {
            return Err(RemovalFailed);
        };
        let settings = self.settings.clone();
        let tell = Arc::clone(&self.unheard);
        let (reply, wait) = answer_ends();
        let handed = self.hand(Box::pin(async move {
            let removed = settings
                .agent_record_remove_failed_start(&short_id)
                .await
                .is_ok();
            if reply.send(removed).is_err() {
                // The caller heard a failure, so only this job can say how the removal ended.
                tell(&Unheard::Removal {
                    short_id: short_id.as_str().to_owned(),
                    removed,
                });
            }
        }));
        if wait.within(handed, self.wait) == Some(true) {
            Ok(())
        } else {
            Err(RemovalFailed)
        }
    }
}

/// The launch's refusal for the draw's: a given name another agent or a board session holds is
/// a taken name, and every other refusal is another reason.
fn refused(refusal: &AgentStartError) -> SaveRefused {
    if matches!(refusal, AgentStartError::NameTaken { .. }) {
        SaveRefused::NameTaken
    } else {
        SaveRefused::Other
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
    use super::answer_ends;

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
}
