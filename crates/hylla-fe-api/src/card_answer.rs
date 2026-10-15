//! The developer answers a question on a card. On a run's card the run waiting at that card's gate
//! resumes on the answer; on a board card, which has no run, the answer is the whole effect.
//!
//! The answer is a work-graph node the developer authors, joined to its question by `answers`; it
//! reaches the card only through the question's `on` edge. The resume itself is the runtime's
//! developer resume, so the engine records the answer event and the next step's `caused_by`
//! names it.

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};

use hylla_model::NodeId;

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
    /// A setting the request changes is not what it was when it was asked,
    /// so nothing was applied and the request stays open.
    #[error(
        "{setting} changed after this was asked, so nothing was applied. Deny it, and the agent can ask again."
    )]
    SettingsChanged {
        /// The setting, by the name the Settings window gives it.
        setting: String,
    },
    /// `settings.db` refused or failed the decision; nothing was applied.
    #[error("the decision could not be recorded, so nothing was applied: {0}")]
    Decision(String),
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
    /// Whom the person picked on each decision whose answer the catch-up has
    /// not written yet, by question, with the number of the call that picked
    /// it. Kept only while this host runs: a decision finished after a
    /// restart goes to whoever asked.
    picked: Arc<Mutex<Picks>>,
    /// Numbers each decision call, so a call takes back only its own pick.
    picks: std::sync::atomic::AtomicU64,
}

/// Whom the person picked, by question, with the number of the call that
/// picked them.
type Picks = BTreeMap<NodeId, (u64, Vec<String>)>;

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

/// What a caught panic said, when it said it as text.
fn panic_words(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic with no message")
}

impl CardAnswerRunner {
    /// Opens `work.db` where `dirs` puts it, the file the resumed run's projection opens, so the
    /// answer and the run's board rows share one graph. `developer` authors every answer and the
    /// rows the resumed run projects; `gate` is the host's own binary, which every spawned agent's
    /// MCP entry launches.
    ///
    /// A settings request `settings.db` holds a decision on whose answer is not on the board
    /// (the process stopped between the two writes) starts catching up here, without holding the
    /// start: until it lands, every board read shows the decision from `settings.db`.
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
            .with_author_ids(settings.clone());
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
            picked: Arc::default(),
            picks: std::sync::atomic::AtomicU64::new(0),
        };
        runner.catch_up();
        Ok(runner)
    }

    /// Asks for the answer of every decision `settings.db` holds that the
    /// board's rows do not yet, and returns at once: nobody waits on it, since
    /// every board read already shows the decision. At most one catch-up runs
    /// at a time; asked for while one runs, it runs once more after.
    ///
    /// `work.db` held by another writer past the declared wait is no fault of
    /// the answer, so the catch-up logs it and tries again at once, each try
    /// waiting as the declared lock policy says, until the lock goes. Any
    /// other failure is logged and left for the next decision or answer, or
    /// the next start.
    fn catch_up(&self) {
        let work = Arc::clone(&self.work);
        let settings = self.settings.clone();
        let developer = self.developer.clone();
        let picked = Arc::clone(&self.picked);
        self.catching_up.request(move || {
            let (work, settings, developer, picked) = (
                Arc::clone(&work),
                settings.clone(),
                developer.clone(),
                Arc::clone(&picked),
            );
            async move {
                loop {
                    let to: BTreeMap<NodeId, Vec<String>> = picked
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .iter()
                        .map(|(question, (_, to))| (question.clone(), to.clone()))
                        .collect();
                    match hylla_work::settings_request::finish_decided_to(
                        &work, &settings, &developer, &to,
                    )
                    .await
                    {
                        Ok(done) => {
                            let mut held = picked
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            for question in &done {
                                held.remove(question);
                            }
                            drop(held);
                            if !done.is_empty() {
                                tracing::info!(
                                    answered = done.len(),
                                    "settings decisions caught up on the board"
                                );
                            }
                            return;
                        }
                        Err(e) if e.is_lock_contention() => {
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
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                "a settings decision is recorded but its card's row could not be \
                                 updated; board reads show the decision, and the next decision or \
                                 answer tries again"
                            );
                            return;
                        }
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
                self.answer_to(
                    &request.card_id,
                    &request.question_id,
                    &request.text,
                    request.attachments,
                    request.to,
                )
                .await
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
    /// [`CardAnswerError::SettingsChanged`], [`CardAnswerError::Decision`],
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
        let (_card, question) = self.question_on(card_id, question_id).await?;
        if question.settings_approval.is_none() {
            return Err(CardAnswerError::NotASettingsRequest);
        }
        let to = match to {
            Some(to) => to,
            None => {
                unpicked_recipients(
                    &self.settings,
                    &self.developer,
                    Some(question.author.as_str()),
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
            text,
        )
        .await?;
        if decision == CardDecision::Approve {
            self.ready_for_approval(&question).await?;
        }
        let comment = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        let decision = match decision {
            CardDecision::Approve => SettingsDecision::Approve,
            CardDecision::Deny => SettingsDecision::Deny { comment },
        };
        // Whom the person picked is in place before settings.db records the
        // decision, so a catch-up already running that finishes it writes
        // the answer to them.
        let mine = self
            .picks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let held = self
            .picked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(question.id.clone(), (mine, to));
        let recorded = hylla_work::settings_request::record(
            &self.work,
            &self.settings,
            &question.id,
            &self.developer,
            decision,
        )
        .await;
        if !recorded.as_ref().is_ok_and(|r| r.own) {
            // Not this call's decision: its pick goes, unless a later call's
            // pick has replaced it already.
            let mut picked = self
                .picked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if picked.get(&question.id).is_some_and(|(by, _)| *by == mine) {
                match held {
                    Some(earlier) => picked.insert(question.id.clone(), earlier),
                    None => picked.remove(&question.id),
                };
            }
        }
        let refused = |e: WorkError| match e {
            WorkError::AlreadyAnswered { .. } => CardAnswerError::AlreadyAnswered {
                question_id: question_id.to_owned(),
            },
            WorkError::NotASettingsRequest { .. } => CardAnswerError::NotASettingsRequest,
            WorkError::SettingsDecision(inner) => match *inner {
                SettingsError::ChangeStale { setting } => {
                    CardAnswerError::SettingsChanged { setting }
                }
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
        Ok(CardAnswerOutcome {
            answer_id: recorded.answer_id.as_str().to_owned(),
            run_id: None,
            step_key: None,
            run_status: None,
        })
    }

    /// Makes ready what the request on `question` needs outside `settings.db`
    /// before an approval applies it, as the Settings window does before it
    /// writes the same setting: a board search turned on gets its vector index
    /// at the named model's width. Asking made none of it; a request already
    /// decided needs none.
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
        hylla_work::ready_board_search(&self.work, Some(&self.cascade), &board)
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
            .answer_once(card_id, question_id, text, attachments, to)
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
                    &self.settings,
                    &self.developer,
                    Some(question.author.as_str()),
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
            text,
        )
        .await?;
        let files = attachment_save::probe(&self.work, &self.settings, attachments).await?;

        // A card with its own column is a board card: no gate waits on it, so it needs neither
        // the run declarations nor a gate's key for its answer.
        if card.column.is_some() {
            let answer = self
                .work
                .answer_addressed(&question, self.developer.clone(), text, to)
                .await
                .map_err(|e| match e {
                    WorkError::AlreadyAnswered { .. } => CardAnswerError::AlreadyAnswered {
                        question_id: question_id.to_owned(),
                    },
                    other => other.into(),
                })?;
            self.attach_all(&answer, files).await?;
            return Ok(CardAnswerOutcome {
                answer_id: answer.id.as_str().to_owned(),
                run_id: None,
                step_key: None,
                run_status: None,
            });
        }
        let (run_id, step_key) = card_run_step(&self.work, &card.id).await?;
        let gate_uuid = self.waiting_gate(&run_id, &step_key).await?;
        // The resume resolves these after the answer lands; an absent one would strand it.
        if let Some(undeclared) = &self.undeclared {
            return Err(CardAnswerError::Config(undeclared.clone()));
        }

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
                &[(WorkEdgeKind::Answers, question.id)],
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

        let report = resume_as_developer(
            &self.host,
            &run_id,
            &step_key,
            serde_json::Value::String(text.to_owned()),
        )
        .await
        .map_err(|e| CardAnswerError::Resume(Box::new(e)))?;
        Ok(CardAnswerOutcome {
            answer_id: answer.id.as_str().to_owned(),
            run_id: Some(run_id),
            step_key: Some(step_key),
            run_status: Some(run_status_wire(report.status).to_owned()),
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
