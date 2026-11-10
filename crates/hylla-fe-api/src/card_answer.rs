//! The developer answers a question on a card. On a run's card the run waiting at that card's gate
//! resumes on the answer; on a board card, which has no run, the answer is the whole effect.
//!
//! The answer is a work-graph node the developer authors, joined to its question by `answers`; it
//! reaches the card only through the question's `on` edge. The resume itself is the runtime's
//! developer resume, so the engine records the answer event and the next step's `caused_by`
//! names it.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};

use futures::FutureExt;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, ConfigError, DataDirs};
use hylla_runtime::GateProgram;
use hylla_runtime::run::{DeclaredRunError, DeclaredRunHost, resume_as_developer};
use hylla_settings::{GateStatus, SettingsDb, SettingsDecision, SettingsError};
use hylla_storage::StorageError;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

use crate::attachment_save::{self, AttachmentSaveError};
use crate::card_write::{RecipientError, addressed, unpicked_recipients};
use crate::dto::{CardAnswerOutcome, CardAnswerRequest, CardDecision};
use crate::parse_node_id;
use crate::work_board::{KanbanBoardError, card_run_step};
use crate::workflow_start::run_status_wire;

/// Why an answer was refused. Every refusal names what it refused; none writes an answer.
#[derive(Debug, thiserror::Error)]
pub enum CardAnswerError {
    /// A blank answer resumes a run on nothing.
    #[error("an answer must not be blank")]
    EmptyAnswer,
    /// The id names no card in `work.db`.
    #[error("no card {card_id:?} in work.db")]
    UnknownCard {
        /// The id as given.
        card_id: String,
    },
    /// The id names no question in `work.db`.
    #[error("no question {question_id:?} in work.db")]
    UnknownQuestion {
        /// The id as given.
        question_id: String,
    },
    /// The question exists but is not on this card.
    #[error("question {question_id:?} is not on card {card_id:?}")]
    QuestionNotOnCard {
        /// The question named.
        question_id: String,
        /// The card named.
        card_id: String,
    },
    /// A board card's question takes one answer, and it has one: an Approve
    /// or Deny that lost to an earlier decision gets this too.
    #[error("This was already answered, so nothing more was done. The card shows the answer.")]
    AlreadyAnswered {
        /// The question named.
        question_id: String,
    },
    /// No gate of the card's run waits at the card's step: none opened, or it was already
    /// answered or expired.
    #[error("run {run_id:?} is not waiting at step {step_key:?} (gate {state})")]
    GateNotWaiting {
        /// The card's run.
        run_id: String,
        /// The card's step.
        step_key: String,
        /// `absent`, `answered` or `expired`.
        state: &'static str,
    },
    /// The gate's declared deadline passed; it belongs to its expiry action now.
    #[error("the gate at run {run_id:?} step {step_key:?} expired at {deadline_ms}")]
    GateExpired {
        /// The card's run.
        run_id: String,
        /// The card's step.
        step_key: String,
        /// The deadline the declared timeout resolved to.
        deadline_ms: i64,
    },
    /// The card's rows are not what the projection writes.
    #[error(transparent)]
    Board(#[from] KanbanBoardError),
    /// Work-graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Reading the gate failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// A declaration the resume needs is absent or invalid; the error names its key.
    #[error(transparent)]
    Config(Arc<ConfigError>),
    /// The runtime refused or failed the resume after the answer was recorded.
    #[error(transparent)]
    Resume(Box<DeclaredRunError>),
    /// A file to attach to the answer was refused; refused before the answer is written.
    #[error(transparent)]
    Attachment(Box<AttachmentSaveError>),
    /// The recipients picked were refused, before the answer is written.
    #[error(transparent)]
    Recipients(#[from] RecipientError),
    /// The question asks the person to approve a settings change, which only
    /// Approve or Deny answers.
    #[error("this asks you to approve a settings change; choose Approve or Deny")]
    NeedsDecision,
    /// Approve or Deny was sent for a question that asks no settings change.
    #[error("this question asks for a reply, not Approve or Deny")]
    NotASettingsRequest,
    /// Approve or Deny carries no files.
    #[error("Approve or Deny carries no files; nothing was decided")]
    DecisionWithFiles,
    /// Approve or Deny carries no links.
    #[error("Approve or Deny carries no links; nothing was decided")]
    DecisionWithLinks,
    /// An answer that resumes a run's gate carries no links: the run reads
    /// its text alone.
    #[error("an answer to a run's step carries no links; nothing was answered")]
    LinksOnRunCard,
    /// A link the answer makes was refused, before anything was written.
    #[error(transparent)]
    Link(Box<crate::card_write::CardWriteError>),
    /// A setting the request changes is not what it was when it was asked,
    /// so nothing was applied and the request stays open.
    #[error(
        "{setting} changed after this was asked, so nothing was applied. Deny it, and the agent can ask again."
    )]
    SettingsChanged {
        /// The setting, by the name the Settings window gives it.
        setting: String,
    },
    /// A yes came after the end of the time the request asked for. Nothing was
    /// applied, and the session that asked gets the same words as its answer.
    #[error("{}", hylla_settings::TIMED_ASK_ENDED)]
    TimedAskEnded,
    /// `settings.db` refused or failed the decision; nothing was applied.
    #[error("the decision could not be recorded, so nothing was applied: {0}")]
    Decision(String),
    /// A Deny's reason is longer than the declared body limit
    /// (`work.limits.body_max_chars`), the one an agent's request reason
    /// meets. Refused before anything is recorded: the answer always goes
    /// whole, so no other bound holds it.
    #[error(
        "Your reason is {chars} characters long, and the most it can hold is {max}. Nothing was \
         decided. Make it shorter, then press Deny again."
    )]
    DenyReasonTooLong {
        /// The reason's length, in characters, once trimmed.
        chars: usize,
        /// The declared limit.
        max: usize,
    },
    /// A Deny's reason is, once trimmed, the very words a refused late yes
    /// records. Refused before anything is recorded: such a denial would read
    /// as a late yes to the asker and on the card.
    #[error(
        "Hylla uses these exact words when an approval comes too late. Please write your reason \
         in other words."
    )]
    DenyReasonReserved,
    /// What an approved setting needs could not be made ready, so nothing
    /// was applied and the request stays open.
    #[error(
        "{name} could not be made ready, so nothing was applied: {reason}. Deny it, and the agent can ask again."
    )]
    NotReady {
        /// The setting, by its key.
        setting: &'static str,
        /// The setting, by the name the Settings window gives it.
        name: String,
        /// Why, in the refusal's own words.
        reason: String,
    },
}

impl From<AttachmentSaveError> for CardAnswerError {
    fn from(e: AttachmentSaveError) -> Self {
        Self::Attachment(Box::new(e))
    }
}

/// The host's runner for developer answers: the run host that resumes, and the work graph at the
/// same `work.db` the resumed run projects into.
pub struct CardAnswerRunner {
    host: DeclaredRunHost,
    settings: SettingsDb,
    /// Shared with the catch-ups this host leaves running.
    work: Arc<WorkGraph>,
    developer: Author,
    /// The host's governing cascade: an approved setting is made ready under
    /// the same declarations the host then uses it by.
    cascade: Cascade,
    /// Why every resume would fail on a run bound, `None` when none would. Resolved at open
    /// because a cascade's layers are fixed when it is built, so the answer-time value is the same;
    /// shared because every refused answer returns it.
    undeclared: Option<Arc<ConfigError>>,
    /// The one catch-up this host may have running, which nothing waits on
    /// but [`caught_up`](Self::caught_up).
    catching_up: SingleFlight,
    /// Why the last try to make meaning search's index failed, if it did.
    meaning_index: MeaningIndex,
    /// Why a catch-up's push failed, until a decision's outcome carries it.
    decision_push_failed: DecisionPushFailed,
}

/// Where meaning search stands while its index is not made yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeaningIndexState {
    /// Being made, or about to be.
    GettingReady,
    /// The last try failed, and nothing is trying now.
    Failed {
        /// What kind of failure it was.
        cause: hylla_work::IndexFailCause,
        /// Why, in the failure's own words.
        reason: String,
    },
}

/// A job that runs at most once at a time. Asked for while it runs, it runs
/// once more after, however many times it was asked meanwhile: every ask is
/// covered by a run that starts after it, and asks never pile up runs that
/// each wait on the same lock.
#[derive(Default)]
struct SingleFlight {
    state: Arc<Mutex<Flight>>,
    /// Told whenever the runs stop, for [`SingleFlight::idle`].
    ended: Arc<tokio::sync::Notify>,
}

#[derive(Default)]
struct Flight {
    /// The owning host has drained requests and accepts no more catch-up work.
    closing: bool,
    /// A run is under way, or about to check for another.
    running: bool,
    /// Asked for while running: one more run follows.
    again: bool,
}

impl SingleFlight {
    fn flight(state: &Mutex<Flight>) -> std::sync::MutexGuard<'_, Flight> {
        state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `job` now, or once more after the run under way.
    fn request<F, Fut>(&self, job: F)
    where
        F: Fn() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        {
            let mut flight = Self::flight(&self.state);
            if flight.closing {
                return;
            }
            if flight.running {
                flight.again = true;
                return;
            }
            flight.running = true;
        }
        let (state, ended) = (Arc::clone(&self.state), Arc::clone(&self.ended));
        // Detached: `idle` waits on `ended`, and a run that panics is caught
        // so `running` is always cleared.
        drop(tokio::spawn(async move {
            loop {
                if let Err(panic) = AssertUnwindSafe(job()).catch_unwind().await {
                    tracing::warn!(
                        panic = panic_words(panic.as_ref()),
                        "a settings catch-up ended without finishing"
                    );
                }
                let mut flight = Self::flight(&state);
                if flight.again {
                    flight.again = false;
                    continue;
                }
                flight.running = false;
                break;
            }
            ended.notify_waiters();
        }));
    }

    /// Whether a run is under way or owed.
    fn running(&self) -> bool {
        Self::flight(&self.state).running
    }

    /// Waits until no run is under way or owed.
    async fn idle(&self) {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            // Registered before the check, so an end between the two is seen.
            ended.as_mut().enable();
            if !Self::flight(&self.state).running {
                return;
            }
            ended.await;
        }
    }
}

/// Why the board's vector index for meaning search could not be made, kept
/// so a meaning search says so rather than "getting ready" for ever. Cleared
/// by a pass that makes it, finds it made, or is asked to try again.
#[derive(Clone, Default)]
struct MeaningIndex(Arc<Mutex<Option<(hylla_work::IndexFailCause, String)>>>);

impl MeaningIndex {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<(hylla_work::IndexFailCause, String)>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn failed(&self, refusal: &hylla_work::BoardSearchRefusal) {
        *self.slot() = Some((hylla_work::IndexFailCause::of(refusal), refusal.to_string()));
    }

    fn clear(&self) {
        *self.slot() = None;
    }

    fn failure(&self) -> Option<(hylla_work::IndexFailCause, String)> {
        self.slot().clone()
    }
}

/// Why a catch-up's push for a decision failed, kept for the next decision's
/// outcome: the call that made the decision has returned by then, so that is the
/// first reply that can carry it.
#[derive(Clone, Default)]
struct DecisionPushFailed(Arc<Mutex<Option<String>>>);

impl DecisionPushFailed {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn keep(&self, reason: String) {
        *self.slot() = Some(reason);
    }

    fn take(&self) -> Option<String> {
        self.slot().take()
    }
}

/// Why one catch-up pass stopped short.
enum CatchUp {
    /// `work.db` was held by another writer: try again.
    Held(Box<dyn std::error::Error + Send + Sync>),
    /// Anything else, each failure already logged: left for the next
    /// decision, answer or start.
    Failed,
}

/// Logs a catch-up leg that failed for a reason other than a held lock.
fn leg_failed(leg: &'static str, e: &dyn std::error::Error) {
    tracing::warn!(
        leg,
        error = %e,
        "a settings decision is recorded but what it owes work.db could not be written; board \
         reads show the decision, and the next decision or answer tries again"
    );
}

/// One catch-up pass: every recorded decision's answer onto the board, then
/// the vector index an approved meaning search needs. The two are owed
/// apart, so the index is made even when an answer could not be written:
/// meaning search never stays "getting ready" behind an unrelated fault. A
/// held lock on either leg tries the whole pass again.
async fn catch_up_once(
    work: &WorkGraph,
    settings: &SettingsDb,
    developer: &Author,
    cascade: &Cascade,
    index: &MeaningIndex,
    push_failed: &DecisionPushFailed,
) -> Result<(), CatchUp> {
    let mut failed = false;
    match hylla_work::settings_request::finish_decided(work, settings, developer).await {
        Ok(done) => {
            if !done.answered.is_empty() {
                tracing::info!(
                    answered = done.answered.len(),
                    "settings decisions caught up on the board"
                );
            }
            if let Some(reason) = done.queue_push_failed {
                tracing::error!(
                    %reason,
                    "a settings decision's answer landed but what it released was not pushed; \
                     each agent it held is handed its work by its next event"
                );
                push_failed.keep(reason);
            }
        }
        Err(e) if e.is_lock_contention() => return Err(CatchUp::Held(Box::new(e))),
        Err(e) => {
            leg_failed("answers", &e);
            failed = true;
        }
    }
    match hylla_work::ready_declared_board_search(work, settings, Some(cascade)).await {
        Ok(made) => {
            index.clear();
            if made {
                tracing::info!("the board's vector index for meaning search is made");
            }
        }
        Err(e)
            if matches!(&e, hylla_work::BoardSearchRefusal::Work(inner)
                if inner.is_lock_contention()) =>
        {
            return Err(CatchUp::Held(Box::new(e)));
        }
        Err(e) => {
            leg_failed("meaning-search index", &e);
            index.failed(&e);
            failed = true;
        }
    }
    if failed { Err(CatchUp::Failed) } else { Ok(()) }
}

/// What a caught panic said, when it said it as text.
fn panic_words(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic with no message")
}

impl CardAnswerRunner {
    /// Joins this runner's independent board consumer at its owning host's shutdown boundary.
    /// A request or a cloned runner ending must not call this while the host still serves writes.
    ///
    /// # Errors
    /// Returns a worker, publication or ownership-release failure.
    pub async fn stop_board_write_embeddings(
        &self,
    ) -> Result<(), hylla_work::BoardWriteEmbedFailure> {
        SingleFlight::flight(&self.catching_up.state).closing = true;
        self.caught_up().await;
        self.work.stop_board_write_embeddings().await
    }

    /// Opens `work.db` where `dirs` puts it, the file the resumed run's projection opens, so the
    /// answer and the run's board rows share one graph. `developer` authors every answer and the
    /// rows the resumed run projects; `gate` is the host's own binary, which every spawned agent's
    /// MCP entry launches.
    ///
    /// A settings request `settings.db` holds a decision on whose answer is not on the board
    /// (the process stopped between the two writes) starts catching up here, without holding the
    /// start, to whom the decision's row names: until it lands, every board read shows the
    /// decision from `settings.db`.
    ///
    /// # Errors
    /// `work.db` cannot be opened, or its write-contention declaration is absent or invalid.
    pub async fn open(
        settings: SettingsDb,
        audit: AuditDb,
        dirs: DataDirs,
        cascade: Cascade,
        developer: Author,
        gate: GateProgram,
    ) -> Result<Self, WorkError> {
        let work = WorkGraph::open(&dirs, &cascade)
            .await?
            .with_author_ids(settings.clone())
            .await?
            .with_board_write_embeddings(settings.clone(), cascade.clone())?;
        // Not a refusal to open: a host that is never answered needs neither declaration.
        let undeclared = hylla_config::resolve_workflow_run_bounds(&cascade)
            .err()
            .map(Arc::new);
        let host = DeclaredRunHost::new(
            settings.clone(),
            audit,
            dirs,
            cascade.clone(),
            developer.clone(),
            gate,
        );
        let runner = Self {
            host,
            settings,
            work: Arc::new(work),
            developer,
            cascade,
            undeclared,
            catching_up: SingleFlight::default(),
            meaning_index: MeaningIndex::default(),
            decision_push_failed: DecisionPushFailed::default(),
        };
        runner.catch_up();
        Ok(runner)
    }

    /// Asks for what every decision `settings.db` holds still owes `work.db`,
    /// and returns at once: nobody waits on it, since every board read
    /// already shows the decision. That is each answer the board's rows do
    /// not hold yet, written to whom the decision's own row names, and the
    /// board's vector index when an approval turned meaning search on (until
    /// it is made, a meaning search says it is getting ready). At most one
    /// catch-up runs at a time; asked for while one runs, it runs once more
    /// after.
    ///
    /// `work.db` held by another writer past the declared wait is no fault of
    /// the decision, so the catch-up logs it and tries again at once, each try
    /// waiting as the declared lock policy says, until the lock goes. Any
    /// other failure is logged and left for the next decision or answer, or
    /// the next start.
    fn catch_up(&self) {
        let work = Arc::clone(&self.work);
        let settings = self.settings.clone();
        let developer = self.developer.clone();
        let cascade = Arc::new(self.cascade.clone());
        let index = self.meaning_index.clone();
        let push_failed = self.decision_push_failed.clone();
        self.catching_up.request(move || {
            let (work, settings, developer, cascade, index, push_failed) = (
                Arc::clone(&work),
                settings.clone(),
                developer.clone(),
                Arc::clone(&cascade),
                index.clone(),
                push_failed.clone(),
            );
            async move {
                loop {
                    match catch_up_once(
                        &work,
                        &settings,
                        &developer,
                        &cascade,
                        &index,
                        &push_failed,
                    )
                    .await
                    {
                        Ok(()) => return,
                        Err(CatchUp::Held(e)) => {
                            tracing::warn!(
                                error = %e,
                                "a settings decision is recorded but work.db is held by another \
                                 writer; board reads show the decision, and the catch-up tries \
                                 again"
                            );
                            // Spaced by the declared policy's longest backoff,
                            // so a policy that waits on nothing still does
                            // not spin.
                            if let Some(policy) = work.lock_policy() {
                                tokio::time::sleep(policy.max_backoff()).await;
                            }
                        }
                        Err(CatchUp::Failed) => return,
                    }
                }
            }
        });
    }

    /// Waits until no catch-up is running or owed, each landed or logged.
    /// Nothing a person does waits on this; a test or a host closing down
    /// does.
    pub async fn caught_up(&self) {
        self.catching_up.idle().await;
    }

    /// Where meaning search stands while a search found its index not made:
    /// failed, with the reason, when the last try failed and none is under
    /// way; otherwise getting ready, and a try is asked for when none is
    /// under way, so "getting ready" always has something making it.
    #[must_use]
    pub fn meaning_index_state(&self) -> MeaningIndexState {
        if self.catching_up.running() {
            return MeaningIndexState::GettingReady;
        }
        match self.meaning_index.failure() {
            Some((cause, reason)) => MeaningIndexState::Failed { cause, reason },
            None => {
                self.catch_up();
                MeaningIndexState::GettingReady
            }
        }
    }

    /// The person's "Try again" after meaning search failed to get ready:
    /// the failure is set aside and the index is tried again, in the
    /// background like every catch-up.
    pub fn retry_meaning_index(&self) {
        self.meaning_index.clear();
        self.catch_up();
    }

    /// Records the developer's `text` as the answer to `question_id` on `card_id`, addressed to
    /// whoever asked and the declared default recipients. On a run's card it then resumes the run
    /// waiting at that card's gate with it; a board card has no run, so its outcome carries none.
    ///
    /// Everything that can refuse before the run is touched is checked before the answer is
    /// written, so a refused answer leaves no node.
    ///
    /// # Errors
    /// [`CardAnswerError`] naming the refusal; [`CardAnswerError::Resume`] when the runtime refuses
    /// or fails the resume after the answer landed.
    pub async fn answer(
        &self,
        card_id: &str,
        question_id: &str,
        text: &str,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        self.answer_to(card_id, question_id, text, Vec::new(), None)
            .await
    }

    /// Who the developer is: the author of every answer, and of every file
    /// attached from this host.
    #[must_use]
    pub fn developer(&self) -> &Author {
        &self.developer
    }

    /// [`answer`](Self::answer), addressed to exactly the names in `to` as the person picked
    /// them, or as [`answer`](Self::answer) addresses it when `to` is `None`, with
    /// `attachments`, absolute paths of files on this computer, attached to the answer. Every
    /// file is read and checked before the answer is written, and attached before a waiting run
    /// resumes, so the run sees them.
    ///
    /// # Errors
    /// As [`answer`](Self::answer); [`CardAnswerError::Recipients`] for a refused recipient and
    /// [`CardAnswerError::Attachment`] for a refused file, both before the answer is written.
    pub async fn answer_with_files(
        &self,
        card_id: &str,
        question_id: &str,
        text: &str,
        attachments: Vec<String>,
        to: Option<Vec<String>>,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        self.answer_to(card_id, question_id, text, attachments, to)
            .await
    }

    /// Answers as `request` says: the person's Approve or Deny on a settings
    /// request, or their written answer to any other question. Every host,
    /// the phone's included, answers through here.
    ///
    /// # Errors
    /// As [`answer_with_files`](Self::answer_with_files) and
    /// [`decide`](Self::decide).
    pub async fn answer_request(
        &self,
        request: CardAnswerRequest,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        match request.decision {
            Some(decision) => {
                if !request.attachments.is_empty() {
                    return Err(CardAnswerError::DecisionWithFiles);
                }
                if !request.links.is_empty() {
                    return Err(CardAnswerError::DecisionWithLinks);
                }
                self.decide(
                    &request.card_id,
                    &request.question_id,
                    decision,
                    &request.text,
                    request.to,
                )
                .await
            }
            None => {
                let answered = self
                    .answer_once(
                        &request.card_id,
                        &request.question_id,
                        &request.text,
                        request.attachments,
                        request.to,
                        request.links,
                    )
                    .await;
                self.catch_up();
                answered
            }
        }
    }

    /// The person's Approve or Deny on the settings request `question_id` on
    /// `card_id`. An approval applies every change in one write, or none when
    /// a setting changed since it was asked; a denial applies nothing and
    /// carries `text`, their words, back to the agent that asked.
    ///
    /// # Errors
    /// [`CardAnswerError::NotASettingsRequest`],
    /// [`CardAnswerError::SettingsChanged`],
    /// [`CardAnswerError::TimedAskEnded`], [`CardAnswerError::Decision`],
    /// [`CardAnswerError::DenyReasonTooLong`] or
    /// [`CardAnswerError::DenyReasonReserved`] before anything is recorded,
    /// or as [`answer`](Self::answer).
    pub async fn decide(
        &self,
        card_id: &str,
        question_id: &str,
        decision: CardDecision,
        text: &str,
        to: Option<Vec<String>>,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        let decided = self
            .decide_once(card_id, question_id, decision, text, to)
            .await;
        // Whatever this call did, a decision's row still behind gets its try.
        self.catch_up();
        decided
    }

    /// [`decide`](Self::decide), with no catch-up after it.
    async fn decide_once(
        &self,
        card_id: &str,
        question_id: &str,
        decision: CardDecision,
        text: &str,
        to: Option<Vec<String>>,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        let (card, question) = self.question_on(card_id, question_id).await?;
        if question.settings_approval.is_none() {
            return Err(CardAnswerError::NotASettingsRequest);
        }
        let comment = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        if let (CardDecision::Deny, Some(reason)) = (decision, &comment) {
            if reason == hylla_settings::TIMED_ASK_ENDED {
                return Err(CardAnswerError::DenyReasonReserved);
            }
            self.reason_within_limit(reason)?;
        }
        let to = match to {
            Some(to) => to,
            None => {
                unpicked_recipients(
                    &self.work,
                    &self.settings,
                    &self.developer,
                    Some(question.author.as_str()),
                    Some(&card),
                )
                .await?
            }
        };
        let to = addressed::<CardAnswerError>(
            &self.work,
            &self.settings,
            &self.developer,
            Some(card_id),
            &to,
        )
        .await?;
        if decision == CardDecision::Approve {
            self.ready_for_approval(&question).await?;
        }
        let decision = match decision {
            CardDecision::Approve => SettingsDecision::Approve,
            CardDecision::Deny => SettingsDecision::Deny { comment },
        };
        // Whom the answer goes to is recorded in the decision's own row, in
        // the same write, so whichever pass or process writes the answer,
        // after a restart included, reaches them; a call that lost records
        // nothing, its pick included.
        let recorded = hylla_work::settings_request::record(
            &self.work,
            &self.settings,
            &question.id,
            &self.developer,
            decision,
            Some(to),
        )
        .await;
        let refused = |e: WorkError| match e {
            WorkError::AlreadyAnswered { .. } => CardAnswerError::AlreadyAnswered {
                question_id: question_id.to_owned(),
            },
            WorkError::NotASettingsRequest { .. } => CardAnswerError::NotASettingsRequest,
            WorkError::SettingsDecision(inner) => match *inner {
                SettingsError::ChangeStale { setting } => {
                    CardAnswerError::SettingsChanged { setting }
                }
                SettingsError::TimedAskEnded => CardAnswerError::TimedAskEnded,
                SettingsError::RequestDecided { .. } => CardAnswerError::AlreadyAnswered {
                    question_id: question_id.to_owned(),
                },
                other => CardAnswerError::Decision(other.to_string()),
            },
            other => other.into(),
        };
        // settings.db is the truth about a decision, and every board read
        // shows what it holds, so the call returns once it is recorded; the
        // card's row is the catch-up's. Only the call settings.db recorded is
        // told it decided; any other was already answered, whatever it
        // asked, since the board already shows the decision held.
        let recorded = recorded.map_err(refused)?;
        if !recorded.own {
            return Err(CardAnswerError::AlreadyAnswered {
                question_id: question_id.to_owned(),
            });
        }
        // The catch-up writes this decision's answer and pushes what it released
        // after this call returns, so this reply can only say what an earlier
        // decision's push did.
        Ok(CardAnswerOutcome {
            embedding: None,
            answer_id: recorded.answer_id.as_str().to_owned(),
            run_id: None,
            step_key: None,
            run_status: None,
            queue_push_failed: self
                .decision_push_failed
                .take()
                .map(|reason| format!("an earlier decision's push failed: {reason}")),
        })
    }

    /// Refuses a Deny `reason` longer than the declared body limit, read from
    /// the host's cascade as the serve reads it for an agent's request reason,
    /// so both sides of one request meet one declared limit.
    ///
    /// # Errors
    /// [`CardAnswerError::DenyReasonTooLong`]; [`CardAnswerError::Work`]
    /// when the `work.limits` declaration is missing or invalid.
    fn reason_within_limit(&self, reason: &str) -> Result<(), CardAnswerError> {
        let limits = hylla_work::WorkLimits::resolve(&self.cascade)?;
        match limits.check_body("reason", reason) {
            Ok(()) => Ok(()),
            Err(WorkError::TooLong { chars, max, .. }) => {
                Err(CardAnswerError::DenyReasonTooLong { chars, max })
            }
            Err(other) => Err(other.into()),
        }
    }

    /// Hands over what the person's landed answer released, saying why not
    /// rather than failing an answer that stands.
    async fn push_answered(&self, question: &hylla_model::NodeId) -> Option<String> {
        let failed = hylla_work::Board::new(&self.work, &self.settings)
            .release(question, &self.developer)
            .await
            .err()
            .map(|e| e.to_string());
        if let Some(reason) = &failed {
            tracing::error!(%question, %reason, "an answer's queue push failed");
        }
        failed
    }

    /// Checks, before an approval applies the request on `question`, that
    /// what it needs outside `settings.db` can be made: a board search turned
    /// on needs a vector index at the named model's declared width. It only
    /// reads, so a held `work.db` never holds the approval up; the index is
    /// the catch-up's to make once the approval is recorded. Asking made none
    /// of it; a request already decided needs none.
    ///
    /// # Errors
    /// [`CardAnswerError::NotReady`] naming the setting; nothing is applied.
    async fn ready_for_approval(&self, question: &WorkNode) -> Result<(), CardAnswerError> {
        let Some(hylla_work::SettingsApproval::Request { changes, .. }) =
            &question.settings_approval
        else {
            return Ok(());
        };
        let not_ready = |reason: String| CardAnswerError::NotReady {
            setting: hylla_settings::BOARD_SEARCH_KEY,
            name: hylla_settings::settings_key_words(hylla_settings::BOARD_SEARCH_KEY),
            reason,
        };
        if self
            .settings
            .settings_request_decision(question.id.as_str())
            .await
            .map_err(|e| CardAnswerError::Decision(e.to_string()))?
            .is_some()
        {
            return Ok(());
        }
        let Some(board) = changes
            .board_search_written()
            .map_err(|e| not_ready(e.to_string()))?
        else {
            return Ok(());
        };
        let current = self
            .settings
            .current_cascade(&self.cascade)
            .await
            .map_err(|e| not_ready(e.to_string()))?;
        hylla_work::check_board_search(&self.work, Some(&current), &board)
            .await
            .map_err(|e| not_ready(e.to_string()))
    }

    /// The card and the question on it the ids name.
    async fn question_on(
        &self,
        card_id: &str,
        question_id: &str,
    ) -> Result<(WorkNode, WorkNode), CardAnswerError> {
        let card = self
            .node_of(card_id, WorkNodeKind::Card)
            .await?
            .ok_or_else(|| CardAnswerError::UnknownCard {
                card_id: card_id.to_owned(),
            })?;
        let question = self
            .node_of(question_id, WorkNodeKind::Question)
            .await?
            .ok_or_else(|| CardAnswerError::UnknownQuestion {
                question_id: question_id.to_owned(),
            })?;
        let on_card = self
            .work
            .edges_from(&question.id)
            .await?
            .iter()
            .any(|e| e.kind == WorkEdgeKind::On && e.to == card.id);
        if !on_card {
            return Err(CardAnswerError::QuestionNotOnCard {
                question_id: question_id.to_owned(),
                card_id: card_id.to_owned(),
            });
        }
        Ok((card, question))
    }

    /// The one answer path; `to` of `None` addresses the asker and the default recipients.
    async fn answer_to(
        &self,
        card_id: &str,
        question_id: &str,
        text: &str,
        attachments: Vec<String>,
        to: Option<Vec<String>>,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        let answered = self
            .answer_once(card_id, question_id, text, attachments, to, Vec::new())
            .await;
        // Whatever this call did, a decision's row still behind gets its try.
        self.catch_up();
        answered
    }

    /// [`answer_to`](Self::answer_to), with no catch-up after it.
    async fn answer_once(
        &self,
        card_id: &str,
        question_id: &str,
        text: &str,
        attachments: Vec<String>,
        to: Option<Vec<String>>,
        links: Vec<crate::dto::LinkRequest>,
    ) -> Result<CardAnswerOutcome, CardAnswerError> {
        if text.trim().is_empty() {
            return Err(CardAnswerError::EmptyAnswer);
        }
        let (card, question) = self.question_on(card_id, question_id).await?;
        // Refused before anything is checked or written: only Approve or
        // Deny answers a settings request.
        if question.settings_approval.is_some() {
            return Err(CardAnswerError::NeedsDecision);
        }
        let picked = match to {
            Some(to) => to,
            None => {
                unpicked_recipients(
                    &self.work,
                    &self.settings,
                    &self.developer,
                    Some(question.author.as_str()),
                    Some(&card),
                )
                .await?
            }
        };
        let to = addressed::<CardAnswerError>(
            &self.work,
            &self.settings,
            &self.developer,
            Some(card_id),
            &picked,
        )
        .await?;
        let files = attachment_save::probe(&self.work, &self.settings, attachments).await?;
        if card.column.is_none() && !links.is_empty() {
            return Err(CardAnswerError::LinksOnRunCard);
        }
        let (links, copies) =
            crate::card_write::item_links(&self.work, &self.settings, Some(&card.id), links)
                .await
                .map_err(|e| CardAnswerError::Link(Box::new(e)))?;

        // A card with its own column is a board card: no gate waits on it, so it needs neither
        // the run declarations nor a gate's key for its answer.
        if card.column.is_some() {
            let written = self
                .work
                .answer_with_links(&question, self.developer.clone(), text, to, links)
                .await;
            if written.is_err() {
                crate::card_write::remove_copies(&copies);
            }
            let answer = written.map_err(|e| match e {
                WorkError::AlreadyAnswered { .. } => CardAnswerError::AlreadyAnswered {
                    question_id: question_id.to_owned(),
                },
                other => other.into(),
            })?;
            // Each file a link attached is the person's own pick, so it is
            // trusted as theirs.
            for node in self.work.attachments_of(&answer.id).await? {
                crate::work_board::trust_own_file(
                    &self.settings,
                    crate::work_board::file_of(&node)?,
                )
                .await?;
            }
            self.attach_all(&answer, files).await?;
            let queue_push_failed = self.push_answered(&question.id).await;
            return Ok(CardAnswerOutcome {
                embedding: crate::card_write::write_embedding_status(&self.work, &answer).await,
                answer_id: answer.id.as_str().to_owned(),
                run_id: None,
                step_key: None,
                run_status: None,
                queue_push_failed,
            });
        }
        let (run_id, step_key) = card_run_step(&self.work, &card.id).await?;
        let gate_uuid = self.waiting_gate(&run_id, &step_key).await?;
        // The resume resolves these after the answer lands; an absent one would strand it.
        if let Some(undeclared) = &self.undeclared {
            return Err(CardAnswerError::Config(undeclared.clone()));
        }

        let asked = question.id;
        // Keyed by the gate it settles: a gate takes one answer, so a racing second one collides.
        let answer = match self
            .work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Answer,
                    key: gate_uuid,
                    author: self.developer.clone(),
                    body: text.to_owned(),
                    to,
                },
                &[(WorkEdgeKind::Answers, asked.clone())],
            )
            .await
        {
            Ok(answer) => answer,
            Err(WorkError::AlreadyExists { .. }) => {
                return Err(CardAnswerError::GateNotWaiting {
                    run_id,
                    step_key,
                    state: "answered",
                });
            }
            Err(other) => return Err(other.into()),
        };
        self.attach_all(&answer, files).await?;
        let queue_push_failed = self.push_answered(&asked).await;

        let report = resume_as_developer(
            &self.host,
            &run_id,
            &step_key,
            serde_json::Value::String(text.to_owned()),
        )
        .await
        .map_err(|e| CardAnswerError::Resume(Box::new(e)))?;
        Ok(CardAnswerOutcome {
            embedding: crate::card_write::write_embedding_status(&self.work, &answer).await,
            answer_id: answer.id.as_str().to_owned(),
            run_id: Some(run_id),
            step_key: Some(step_key),
            run_status: Some(run_status_wire(report.status).to_owned()),
            queue_push_failed,
        })
    }

    /// Attaches every checked file to `answer`, as the developer, and records
    /// each as trusted: the person sending the answer chose it (DL-534 item 1).
    async fn attach_all(
        &self,
        answer: &WorkNode,
        files: Vec<hylla_work::AttachmentFile>,
    ) -> Result<(), CardAnswerError> {
        for file in files {
            let node = self
                .work
                .attach(&answer.id, self.developer.clone(), file)
                .await?;
            crate::work_board::trust_own_file(&self.settings, crate::work_board::file_of(&node)?)
                .await?;
        }
        Ok(())
    }

    /// The node `raw` names when it is a `kind`; `None` for a malformed id, an absent node, or a
    /// node of another kind.
    async fn node_of(
        &self,
        raw: &str,
        kind: WorkNodeKind,
    ) -> Result<Option<WorkNode>, CardAnswerError> {
        let Ok(id) = parse_node_id(raw) else {
            return Ok(None);
        };
        match self.work.node(&id).await {
            Ok(node) if node.kind == kind => Ok(Some(node)),
            Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// The uuid of the gate waiting at `(run_id, step_key)`, refused unless it is waiting and
    /// inside its deadline. The runtime re-checks both at resume; this read exists so a refusal
    /// comes before the answer is written.
    async fn waiting_gate(&self, run_id: &str, step_key: &str) -> Result<String, CardAnswerError> {
        let not_waiting = |state| CardAnswerError::GateNotWaiting {
            run_id: run_id.to_owned(),
            step_key: step_key.to_owned(),
            state,
        };
        let row = self
            .settings
            .gate_get(run_id, step_key)
            .await?
            .ok_or_else(|| not_waiting("absent"))?;
        match row.status {
            GateStatus::Waiting => {}
            GateStatus::Answered => return Err(not_waiting("answered")),
            GateStatus::Expired => return Err(not_waiting("expired")),
        }
        if now_unix_ms() >= row.open.deadline_ms {
            return Err(CardAnswerError::GateExpired {
                run_id: run_id.to_owned(),
                step_key: step_key.to_owned(),
                deadline_ms: row.open.deadline_ms,
            });
        }
        Ok(row.uuid)
    }
}

/// A clock before the epoch reads as the epoch, which only makes a deadline look further away;
/// the runtime's own check at resume still bounds it.
fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
#[path = "card_answer_links_tests.rs"]
mod links_tests;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    /// Long enough that only a broken flight reaches it, so a hang fails loud.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// How many runs overlap, the most that ever did, and how many ran.
    #[derive(Default)]
    struct Runs {
        active: AtomicUsize,
        most: AtomicUsize,
        done: AtomicUsize,
    }

    /// A run that takes a while, as a catch-up waiting on a held lock does.
    fn slow_job(
        runs: &Arc<Runs>,
    ) -> impl Fn() -> futures::future::BoxFuture<'static, ()> + Send + use<> {
        let runs = Arc::clone(runs);
        move || {
            let runs = Arc::clone(&runs);
            async move {
                let now = runs.active.fetch_add(1, Ordering::SeqCst) + 1;
                runs.most.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(40)).await;
                runs.active.fetch_sub(1, Ordering::SeqCst);
                runs.done.fetch_add(1, Ordering::SeqCst);
            }
            .boxed()
        }
    }

    async fn idle(flight: &SingleFlight) {
        tokio::time::timeout(PATIENCE, flight.idle())
            .await
            .expect("the flight ends");
    }

    /// Many asks while a run is under way, from many tasks at once, make one
    /// more run after it, never a second run beside it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn asks_during_a_run_make_one_more_run_and_never_two_at_once() {
        let flight = Arc::new(SingleFlight::default());
        let runs = Arc::new(Runs::default());
        flight.request(slow_job(&runs));
        let asks = (0..16).map(|_| {
            let (flight, runs) = (Arc::clone(&flight), Arc::clone(&runs));
            tokio::spawn(async move {
                for _ in 0..8 {
                    flight.request(slow_job(&runs));
                    tokio::task::yield_now().await;
                }
            })
        });
        for ask in futures::future::join_all(asks).await {
            ask.expect("asked");
        }
        idle(&flight).await;
        assert_eq!(runs.most.load(Ordering::SeqCst), 1, "never two at once");
        assert_eq!(
            runs.done.load(Ordering::SeqCst),
            2,
            "the run under way, then one more for every ask during it"
        );

        flight.request(slow_job(&runs));
        idle(&flight).await;
        assert_eq!(
            runs.done.load(Ordering::SeqCst),
            3,
            "an ask after the runs end starts one"
        );
        assert_eq!(runs.most.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn closing_catch_up_finishes_the_owed_pass_before_consumer_shutdown() {
        let flight = SingleFlight::default();
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let job = || {
            let release = release.clone();
            let completed = completed.clone();
            move || {
                let release = release.clone();
                let completed = completed.clone();
                async move {
                    release.acquire().await.expect("release pass").forget();
                    completed.fetch_add(1, Ordering::SeqCst);
                }
            }
        };
        flight.request(job());
        flight.request(job());
        SingleFlight::flight(&flight.state).closing = true;
        flight.request(job());
        let joined = flight.idle();
        tokio::pin!(joined);
        assert!(futures::poll!(&mut joined).is_pending());
        release.add_permits(2);
        joined.await;
        assert_eq!(
            completed.load(Ordering::SeqCst),
            2,
            "both admitted passes finish"
        );
        flight.request(job());
        assert!(
            !flight.running(),
            "closed admission never restarts the producer"
        );
    }

    /// A run that panics still ends the flight, so the next ask runs.
    #[tokio::test]
    async fn a_run_that_panics_leaves_the_flight_free_for_the_next_ask() {
        let flight = SingleFlight::default();
        flight.request(|| async { panic!("the run failed") });
        idle(&flight).await;
        let runs = Arc::new(Runs::default());
        flight.request(slow_job(&runs));
        idle(&flight).await;
        assert_eq!(runs.done.load(Ordering::SeqCst), 1);
    }
}
