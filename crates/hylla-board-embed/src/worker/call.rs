//! Calling the model and handling how it fails.

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;

use hylla_model::HashHex;

use super::{Step, Worker};
use crate::model::{Model, ModelFailure, PROBE_TEXT, TextResult};
use crate::pieces::Pieces;
use crate::store::{PieceFailure, Store, Waiting};
use crate::timer::Timer;
use crate::turn::Turn;

/// A piece policy allows, with the text that may be sent.
pub(super) struct Candidate {
    pub(super) waiting: Waiting,
    pub(super) text: String,
    pub(super) fingerprint: HashHex,
    /// The policy revision this piece was last read under.
    pub(super) revision: u64,
}

/// The model's answers for one batch, and what policy took out of it.
#[derive(Default)]
pub(super) struct Answers {
    pub(super) results: Vec<(Candidate, TextResult)>,
    /// Pieces charged a failed try.
    pub(super) failed: u64,
    /// Pieces taken out before a request: their text changed or could not
    /// be read.
    pub(super) withdrawn: u64,
    /// Pieces taken out before a request because policy now holds them.
    pub(super) held: Vec<Waiting>,
    /// Pieces taken out before a request because a setting now parks them.
    pub(super) parked: Vec<Waiting>,
    /// Pieces taken out before a request because they are gone.
    pub(super) gone: Vec<Waiting>,
    /// Whether any request reached the model.
    pub(super) called: bool,
    remaining: std::sync::atomic::AtomicUsize,
    /// The turn's early end, when it still lets `results` be stored: the
    /// provider paused or the lease had no room left.
    pub(super) stop: Option<Turn>,
}

struct CallPermission<'a> {
    store: &'a dyn Store,
    pieces: &'a dyn Pieces,
    fence: &'a crate::Fence,
    generation: &'a str,
    revision: Option<u64>,
    minimum_ms: u64,
    timer: &'a dyn Timer,
    deadline_ms: i64,
    remaining: &'a std::sync::atomic::AtomicUsize,
    exhausted: std::sync::atomic::AtomicBool,
    dispatched: std::sync::atomic::AtomicBool,
    // The transport needs only the decision. The worker also needs the cause.
    failure: std::sync::OnceLock<crate::PortError>,
}

impl CallPermission<'_> {
    async fn check(&self) -> Result<bool, crate::PortError> {
        if !self
            .store
            .admits(self.fence, self.generation, self.minimum_ms)
            .await?
        {
            return Ok(false);
        }
        if let Some(revision) = self.revision
            && !self.pieces.still_allowed(revision, self.generation).await?
        {
            return Ok(false);
        }
        Ok(self.timer.elapsed_ms() < self.deadline_ms
            && self
                .fence
                .lease_until_ms
                .saturating_sub(self.timer.now_ms())
                >= self.minimum_ms as i64)
    }
}

#[async_trait::async_trait]
impl crate::Admission for CallPermission<'_> {
    async fn admit(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.dispatched.store(false, Ordering::Release);
        if self.failure.get().is_some() {
            return false;
        }
        match self.check().await {
            Ok(allowed) => {
                if !allowed {
                    return false;
                }
                if self.remaining.load(Ordering::Acquire) == 0 {
                    self.exhausted.store(true, Ordering::Release);
                    return false;
                }
                true
            }
            Err(error) => {
                self.failure.get_or_init(|| error);
                false
            }
        }
    }

    fn dispatch(&self) -> bool {
        use std::sync::atomic::Ordering;
        let allowed = self
            .remaining
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok();
        self.dispatched.store(allowed, Ordering::Release);
        if !allowed {
            self.exhausted.store(true, Ordering::Release);
        }
        allowed
    }
}

type Answer = Result<Vec<TextResult>, ModelFailure>;

/// How many rounds may find less room than the request timeout just before
/// a request, after a renewal, before the turn gives the request up.
const ROUNDS: u32 = 2;

/// Pieces that may fail alone, with no real piece answered, before the turn
/// sends no more of its batch.
const EARLY_STOP: usize = 2;

/// How many request timeouts the pieces sent alone in one turn may take
/// before no further piece is sent alone that turn.
const ALONE_TIMEOUTS: i64 = 3;

/// The pause reason when the probe is answered and board text is not.
const PROBE_ONLY: &str = "the provider answers the probe but not board text";

/// What the pieces sent alone in one turn showed.
#[derive(Default)]
struct Alone {
    /// Pieces that failed alone, in the order sent, with the reason.
    suspects: Vec<(Candidate, String)>,
    /// Real pieces the provider answered with a vector. A text too long is
    /// not counted: that answer may not have come from the provider.
    answered: u32,
    /// The early stop or the time cap left pieces of the batch unsent.
    unsent: bool,
}

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    /// Sends one batch. A failed batch of several is sent again one piece at
    /// a time; a batch of one is its own piece sent alone. What a piece
    /// that fails alone is charged follows the charge rule in
    /// [`Self::one_by_one`]. A batch that fails provider-wide is followed by
    /// the probe first, so a provider down for every text pauses before any
    /// piece is sent alone. A provider that says to come back later pauses
    /// at once, with no probe and no try.
    ///
    /// When the provider pauses or the lease has no room, the answers
    /// already paid for are kept with the turn's end in `stop`, so the
    /// caller can still store them.
    pub(super) async fn ask_model(
        &mut self,
        generation: &str,
        batch: Vec<Candidate>,
        probes_failed: u64,
    ) -> Step<Answers> {
        let mut answers = Answers {
            // A singleton is its own recovery attempt and may need one probe.
            // Otherwise: the batch, each piece alone, and both fixed probes.
            remaining: (if batch.len() == 1 {
                2
            } else {
                batch.len().saturating_add(3)
            })
            .into(),
            ..Answers::default()
        };
        match self
            .ask(generation, batch, probes_failed, &mut answers)
            .await
        {
            Ok(()) => {}
            Err(stop @ (Turn::Paused { .. } | Turn::NoRoom | Turn::RequestLimit)) => {
                answers.stop = Some(stop)
            }
            Err(stop @ (Turn::PolicyMoving | Turn::PortError { .. }))
                if !answers.results.is_empty() =>
            {
                answers.stop = Some(stop)
            }
            Err(turn) => return Err(turn),
        }
        Ok(answers)
    }

    async fn ask(
        &mut self,
        generation: &str,
        batch: Vec<Candidate>,
        probes_failed: u64,
        answers: &mut Answers,
    ) -> Step<()> {
        let Some((batch, answer)) = self.send(generation, batch, answers).await? else {
            return Ok(());
        };
        let (reason, wide) = match answer {
            Ok(results) => {
                answers.results = batch.into_iter().zip(results).collect();
                return Ok(());
            }
            Err(ModelFailure::Partial { slots, cause }) => {
                if slots.len() != batch.len() {
                    return Err(Turn::PortError {
                        message: "partial model answer has the wrong length".into(),
                    });
                }
                answers.results.extend(
                    batch
                        .into_iter()
                        .zip(slots)
                        .filter_map(|(piece, slot)| Some((piece, slot?))),
                );
                return Err(match *cause {
                    ModelFailure::AdmissionError(error) => super::port(error),
                    ModelFailure::RequestLimit => Turn::RequestLimit,
                    ModelFailure::NotSent => Turn::PolicyMoving,
                    ModelFailure::OtherModel => self.model_changed(),
                    ModelFailure::Later { reason } | ModelFailure::ProviderWide { reason } => {
                        self.provider_down(generation, reason, probes_failed).await
                    }
                    ModelFailure::Request { reason } => Turn::PortError { message: reason },
                    ModelFailure::Partial { .. } => Turn::PortError {
                        message: "nested partial model answer".into(),
                    },
                });
            }
            Err(ModelFailure::AdmissionError(error)) => return Err(super::port(error)),
            Err(ModelFailure::RequestLimit) => return Err(Turn::RequestLimit),
            Err(ModelFailure::NotSent) => return Err(Turn::PolicyMoving),
            Err(ModelFailure::OtherModel) => return Err(self.model_changed()),
            Err(ModelFailure::Later { reason }) => {
                return Err(self.provider_down(generation, reason, probes_failed).await);
            }
            Err(ModelFailure::ProviderWide { reason }) => (reason, true),
            Err(ModelFailure::Request { reason }) => (reason, false),
        };
        if batch.len() == 1 {
            let alone = Alone {
                suspects: batch.into_iter().zip([reason]).collect(),
                ..Alone::default()
            };
            return self.charge(generation, alone, probes_failed, answers).await;
        }
        if wide && let Err(down) = self.provider_works(generation, answers).await? {
            return Err(self.provider_down(generation, down, probes_failed).await);
        }
        self.one_by_one(generation, batch, probes_failed, answers)
            .await
    }

    /// Sends each piece of a failed batch alone, then charges by this rule.
    ///
    /// A piece that fails alone, as a request or provider-wide, is a
    /// suspect: it is not charged at once. Once two pieces have failed alone
    /// and no real piece has been answered, the rest of the batch is not
    /// sent this turn and stays as it was. When the loop ends:
    /// - one real piece or more was answered alone: every suspect is
    ///   charged a try, with the piece delay, and no probe is sent;
    /// - none was: the probe is sent. A probe that fails, or says to come
    ///   back later, pauses the provider and charges nothing. A probe that
    ///   is answered charges the first suspect only, and its next try waits
    ///   the provider's largest delay. When another suspect or an unsent
    ///   piece is left uncharged, the turn then pauses the provider with
    ///   [`PROBE_ONLY`]; that pause counts as a failed probe, so such turns
    ///   in a row wait longer each time.
    ///
    /// The probe proves only that the provider answers the probe. One real
    /// answer proves only that one request worked. Neither proves a text is
    /// at fault: a charge is a bounded retry policy, not a finding of cause.
    /// The bound is `max_tries` and the delays between tries. A piece that
    /// reaches `max_tries` is failed; it comes back to waiting when its text
    /// or the model changes, when an orchestrator asks for it from the
    /// failed list, and by itself with one more try after
    /// `failed_retry_wait_ms`.
    ///
    /// The time cap. The phase of pieces sent alone starts just before the
    /// first one is sent, on [`Timer::elapsed_ms`], so a wall clock that
    /// steps back does not lengthen it; nothing resets that start. Once
    /// more than `ALONE_TIMEOUTS` request timeouts have passed since then,
    /// no further piece is sent alone this turn, and the rest stay untried,
    /// as after the early stop. The cap is elapsed time, whatever the
    /// answers were: answered, refused, too long and timed-out requests all
    /// use it up. It stops a request from starting and never shortens one,
    /// since a shorter timeout would charge good text. So the requests of
    /// this phase end at most `ALONE_TIMEOUTS + 1` request timeouts after it
    /// began, besides the store work and policy check before the last one.
    /// The answers already obtained are stored as usual, and an unsent piece
    /// is not charged.
    ///
    /// Bounds per turn, for a batch of `n`: with a real answer, at most
    /// `n + 2` calls (the batch, a probe after a provider-wide batch, each
    /// piece alone); with none, at most five (the batch, that probe, two
    /// pieces that fail alone, the probe) besides pieces answered too long,
    /// and at most one piece charged. Probes are outside the time cap: a
    /// turn sends at most two, one after a provider-wide batch and one
    /// before a charge with no real answer, and each lasts at most one
    /// request timeout. So a turn's request time is at most the first batch,
    /// the two probes and the phase above: seven request timeouts, 210 s at
    /// the seeded 30 s. That bounds request time only, not store work or
    /// publication, which come on top.
    ///
    /// At the seeded settings (five tries, a largest delay of 600 s), a
    /// piece charged only on the probe path is failed no sooner than 40
    /// minutes after its first charge, since its charges are at least the
    /// largest delay apart.
    async fn one_by_one(
        &mut self,
        generation: &str,
        batch: Vec<Candidate>,
        probes_failed: u64,
        answers: &mut Answers,
    ) -> Step<()> {
        let mut alone = Alone::default();
        let budget_ms = self
            .settings
            .request_timeout_ms
            .saturating_mul(ALONE_TIMEOUTS);
        let mut started_ms = None;
        for piece in batch {
            let now_ms = self.timer.elapsed_ms();
            let start_ms = *started_ms.get_or_insert(now_ms);
            let early = alone.answered == 0 && alone.suspects.len() >= EARLY_STOP;
            if early || now_ms.saturating_sub(start_ms) > budget_ms {
                alone.unsent = true;
                break;
            }
            let sent = self.send(generation, vec![piece], answers).await?;
            let Some((mut sent, answer)) = sent else {
                continue;
            };
            let piece = sent.swap_remove(0);
            match answer {
                Ok(mut results) => {
                    let result = results.swap_remove(0);
                    if matches!(result, TextResult::Vector(_)) {
                        alone.answered += 1;
                    }
                    answers.results.push((piece, result));
                }
                Err(ModelFailure::Partial { .. }) => {
                    return Err(Turn::PortError {
                        message: "partial answer for a single text".into(),
                    });
                }
                Err(ModelFailure::AdmissionError(error)) => return Err(super::port(error)),
                Err(ModelFailure::RequestLimit) => return Err(Turn::RequestLimit),
                Err(ModelFailure::NotSent) => return Err(Turn::PolicyMoving),
                Err(ModelFailure::OtherModel) => return Err(self.model_changed()),
                Err(ModelFailure::Later { reason }) => {
                    return Err(self.provider_down(generation, reason, probes_failed).await);
                }
                Err(ModelFailure::ProviderWide { reason } | ModelFailure::Request { reason }) => {
                    alone.suspects.push((piece, reason));
                }
            }
        }
        self.charge(generation, alone, probes_failed, answers).await
    }

    /// Charges the suspects of one turn by the rule on [`Self::one_by_one`].
    async fn charge(
        &mut self,
        generation: &str,
        alone: Alone,
        probes_failed: u64,
        answers: &mut Answers,
    ) -> Step<()> {
        if alone.answered > 0 {
            for (piece, reason) in alone.suspects {
                let wait_ms = self.backoff.piece_delay_ms(piece.waiting.tries);
                self.piece_failed(generation, &piece, reason, wait_ms)
                    .await?;
                answers.failed += 1;
            }
            return Ok(());
        }
        let mut suspects = alone.suspects.into_iter();
        let Some((first, reason)) = suspects.next() else {
            return Ok(());
        };
        if let Err(down) = self.provider_works(generation, answers).await? {
            return Err(self.provider_down(generation, down, probes_failed).await);
        }
        let wait_ms = self.backoff.largest_delay_ms();
        self.piece_failed(generation, &first, reason, wait_ms)
            .await?;
        answers.failed += 1;
        if suspects.next().is_some() || alone.unsent {
            let reason = PROBE_ONLY.to_owned();
            return Err(self.provider_down(generation, reason, probes_failed).await);
        }
        Ok(())
    }

    /// Sends the fixed probe text alone. It is not board content, so policy
    /// does not check it. `Ok` inside means the provider answered the probe,
    /// and nothing more; `Err` inside holds the reason the probe failed,
    /// a provider that says to come back later included.
    ///
    /// The probe gets the full request timeout, as [`Self::send`] gives a
    /// request: when the room left is below it, nothing is sent and the
    /// next round renews; after `ROUNDS` the turn ends as `NoRoom`.
    async fn provider_works(
        &mut self,
        generation: &str,
        answers: &mut Answers,
    ) -> Step<Result<(), String>> {
        for _ in 0..ROUNDS {
            self.make_room().await?;
            let Some(timeout_ms) = self.timeout_now()? else {
                continue;
            };
            let probe = vec![PROBE_TEXT.to_owned()];
            let answer = self
                .embed_within(generation, probe, timeout_ms, None, &answers.remaining)
                .await;
            answers.called |= !matches!(
                answer,
                Err(ModelFailure::NotSent
                    | ModelFailure::RequestLimit
                    | ModelFailure::OtherModel
                    | ModelFailure::AdmissionError(_))
            );
            return match answer {
                Ok(_) => Ok(Ok(())),
                Err(ModelFailure::Partial { .. }) => Err(Turn::PortError {
                    message: "partial answer for a single probe".into(),
                }),
                Err(ModelFailure::AdmissionError(error)) => Err(super::port(error)),
                Err(ModelFailure::RequestLimit) => Err(Turn::RequestLimit),
                Err(ModelFailure::NotSent) => Err(Turn::NoRoom),
                Err(ModelFailure::OtherModel) => Err(self.model_changed()),
                Err(
                    ModelFailure::ProviderWide { reason }
                    | ModelFailure::Later { reason }
                    | ModelFailure::Request { reason },
                ) => Ok(Err(reason)),
            };
        }
        Err(Turn::NoRoom)
    }

    /// One model call, always with the full request timeout. Each round
    /// renews a lease with less room left than the request timeout, then
    /// policy clears the request as the last await before the call; `None`
    /// when it left nothing to send. The room is measured again after that
    /// check: when the check or a step of the clock left less room than the
    /// request timeout, nothing is sent and nothing is charged, and the
    /// next round renews and checks policy again. After `ROUNDS` such
    /// rounds the turn ends as `NoRoom`; the answers already in `answers`
    /// are kept. No store call is open while the model runs.
    async fn send(
        &mut self,
        generation: &str,
        mut batch: Vec<Candidate>,
        answers: &mut Answers,
    ) -> Step<Option<(Vec<Candidate>, Answer)>> {
        for _ in 0..ROUNDS {
            self.make_room().await?;
            batch = self.clear(batch, answers).await?;
            if batch.is_empty() {
                return Ok(None);
            }
            if let Some(timeout_ms) = self.timeout_now()? {
                return Ok(Some(
                    self.call(generation, batch, timeout_ms, answers).await,
                ));
            }
        }
        Err(Turn::NoRoom)
    }

    /// Sends the batch at once: nothing is awaited before the model call,
    /// so the timeout still fits the lease. An answer of the wrong length
    /// is a failure of this request.
    async fn call(
        &self,
        generation: &str,
        batch: Vec<Candidate>,
        timeout_ms: i64,
        answers: &mut Answers,
    ) -> (Vec<Candidate>, Answer) {
        let texts = batch.iter().map(|piece| piece.text.clone()).collect();
        let wanted = batch.len();
        let answer = self
            .embed_within(
                generation,
                texts,
                timeout_ms,
                Some(batch[0].revision),
                &answers.remaining,
            )
            .await;
        answers.called |= !matches!(
            answer,
            Err(ModelFailure::NotSent
                | ModelFailure::RequestLimit
                | ModelFailure::OtherModel
                | ModelFailure::AdmissionError(_))
        );
        let answer = answer.and_then(|results| {
            if results.len() == wanted {
                Ok(results)
            } else {
                Err(ModelFailure::Request {
                    reason: format!(
                        "the model gave {} answers for {wanted} texts",
                        results.len()
                    ),
                })
            }
        });
        (batch, answer)
    }

    /// The model call, raced against the worker's own timer, so the worker
    /// stops waiting when the timeout ends. The call is polled first, so an
    /// answer that is ready wins. When the timer ends first the call is
    /// dropped; the adapter must then end the underlying request. This
    /// bounds the call only while this task's executor keeps running it.
    async fn embed_within(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
        revision: Option<u64>,
        remaining: &std::sync::atomic::AtomicUsize,
    ) -> Answer {
        let fence = self.fence.as_ref().ok_or(ModelFailure::NotSent)?;
        let permission = CallPermission {
            store: &self.store,
            pieces: &self.pieces,
            fence,
            generation,
            revision,
            minimum_ms: u64::try_from(timeout_ms.saturating_add(self.settings.lease_margin_ms))
                .map_err(|_| ModelFailure::NotSent)?,
            timer: &self.timer,
            deadline_ms: self.timer.elapsed_ms().saturating_add(timeout_ms),
            remaining,
            exhausted: false.into(),
            dispatched: false.into(),
            failure: Default::default(),
        };
        let mut slots = vec![None; texts.len()];
        let status = {
            let mut call =
                self.model
                    .embed_into(generation, texts, timeout_ms, &permission, &mut slots);
            let mut timer = pin!(self.timer.sleep(timeout_ms));
            poll_fn(|cx| {
                if let Poll::Ready(answer) = call.as_mut().poll(cx) {
                    return Poll::Ready(answer);
                }
                if timer.as_mut().poll(cx).is_ready() {
                    if !permission
                        .dispatched
                        .load(std::sync::atomic::Ordering::Acquire)
                    {
                        return Poll::Ready(Err(ModelFailure::NotSent));
                    }
                    return Poll::Ready(Err(ModelFailure::Request {
                        reason: format!("the model did not answer in {timeout_ms} ms"),
                    }));
                }
                Poll::Pending
            })
            .await
        };
        let status = match permission.failure.into_inner() {
            Some(error) => Err(ModelFailure::AdmissionError(error)),
            None if permission.exhausted.into_inner() => Err(ModelFailure::RequestLimit),
            None => status,
        };
        match status {
            Ok(()) => {
                slots
                    .into_iter()
                    .collect::<Option<_>>()
                    .ok_or_else(|| ModelFailure::Request {
                        reason: "the model left an input unanswered".into(),
                    })
            }
            Err(cause) if slots.iter().any(Option::is_some) => Err(ModelFailure::Partial {
                slots,
                cause: Box::new(cause),
            }),
            Err(cause) => Err(cause),
        }
    }

    /// The model is bound to another generation. Nothing is stored and no
    /// try is counted; the next turn prepares the model again.
    fn model_changed(&mut self) -> Turn {
        self.prepared = None;
        Turn::ModelChanged
    }

    /// Pauses the provider and counts one failed probe, so the wait grows
    /// with each pause in a row. It charges no piece.
    async fn provider_down(
        &mut self,
        generation: &str,
        reason: String,
        probes_failed: u64,
    ) -> Turn {
        let wait_ms = self.backoff.provider_delay_ms(probes_failed);
        let fence = match self.fence_now() {
            Ok(fence) => fence,
            Err(turn) => return turn,
        };
        let answer = self
            .store
            .provider_failed(&fence, generation, &reason, wait_ms)
            .await;
        match self.settle(answer) {
            Ok(()) => Turn::Paused { reason, wait_ms },
            Err(turn) => turn,
        }
    }

    /// Charges one try; the piece is due again `retry_in_ms` from now.
    async fn piece_failed(
        &mut self,
        generation: &str,
        piece: &Candidate,
        error: String,
        retry_in_ms: i64,
    ) -> Step<()> {
        let failure = PieceFailure {
            node_id: piece.waiting.node_id.clone(),
            snapshot_start: piece.waiting.snapshot_start,
            fingerprint: piece.fingerprint.clone(),
            error,
            retry_in_ms,
            max_tries: self.settings.max_tries,
        };
        let fence = self.fence_now()?;
        let answer = self.store.piece_failed(&fence, generation, failure).await;
        self.settle(answer)
    }
}
