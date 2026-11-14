//! Calling the model and handling how it fails.

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;

use hylla_model::HashHex;

use super::{Step, Worker};
use crate::model::{Model, ModelFailure, TextResult};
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
    /// Pieces the model refused on their own.
    pub(super) failed: u64,
    /// Pieces taken out before a request: their text changed or could not
    /// be read.
    pub(super) withdrawn: u64,
    /// Pieces taken out before a request because policy now holds them.
    pub(super) held: Vec<Waiting>,
    /// Pieces taken out before a request because they are gone.
    pub(super) gone: Vec<Waiting>,
    /// Whether any request reached the model.
    pub(super) called: bool,
}

type Answer = Result<Vec<TextResult>, ModelFailure>;

/// How many times a request's policy check may use up the lease's room
/// before the turn gives the request up.
const ROUNDS: u32 = 2;

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    /// Sends one batch. A provider-wide failure pauses the provider and ends
    /// the turn. A refused batch of several is sent again one piece at a
    /// time, so only the piece at fault counts a try.
    pub(super) async fn ask_model(
        &mut self,
        generation: &str,
        batch: Vec<Candidate>,
        probes_failed: u64,
    ) -> Step<Answers> {
        let mut answers = Answers::default();
        let Some((batch, answer)) = self.send(generation, batch, &mut answers).await? else {
            return Ok(answers);
        };
        match answer {
            Ok(results) => answers.results = batch.into_iter().zip(results).collect(),
            Err(ModelFailure::ProviderWide { reason }) => {
                return Err(self.provider_down(generation, reason, probes_failed).await);
            }
            Err(ModelFailure::OtherModel) => return Err(self.model_changed()),
            Err(ModelFailure::Request { reason }) if batch.len() == 1 => {
                self.piece_failed(generation, &batch[0], reason).await?;
                answers.failed = 1;
            }
            Err(ModelFailure::Request { .. }) => {
                self.one_by_one(generation, batch, probes_failed, &mut answers)
                    .await?;
            }
        }
        Ok(answers)
    }

    async fn one_by_one(
        &mut self,
        generation: &str,
        batch: Vec<Candidate>,
        probes_failed: u64,
        answers: &mut Answers,
    ) -> Step<()> {
        for piece in batch {
            let sent = self.send(generation, vec![piece], answers).await?;
            let Some((mut sent, answer)) = sent else {
                continue;
            };
            let piece = sent.swap_remove(0);
            match answer {
                Ok(mut results) => {
                    let result = results.swap_remove(0);
                    answers.results.push((piece, result));
                }
                Err(ModelFailure::ProviderWide { reason }) => {
                    return Err(self.provider_down(generation, reason, probes_failed).await);
                }
                Err(ModelFailure::OtherModel) => return Err(self.model_changed()),
                Err(ModelFailure::Request { reason }) => {
                    self.piece_failed(generation, &piece, reason).await?;
                    answers.failed += 1;
                }
            }
        }
        Ok(())
    }

    /// One model call. Each round renews a lease with no room left, then
    /// policy clears the request as the last await before the call; `None`
    /// when it left nothing to send. The timeout is the lease's time left,
    /// less the margin, measured after that check. When the check used the
    /// room up, the next round renews and checks policy again; after
    /// `ROUNDS` the turn ends as `NoRoom` and nothing is sent. No store
    /// call is open while the model runs.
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
        answers.called = true;
        let answer = self.embed_within(generation, texts, timeout_ms).await;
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
    async fn embed_within(&self, generation: &str, texts: Vec<String>, timeout_ms: i64) -> Answer {
        let mut call = pin!(self.model.embed(generation, texts, timeout_ms));
        let mut timer = pin!(self.timer.sleep(timeout_ms));
        poll_fn(|cx| {
            if let Poll::Ready(answer) = call.as_mut().poll(cx) {
                return Poll::Ready(answer);
            }
            if timer.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(ModelFailure::ProviderWide {
                    reason: format!("the model did not answer in {timeout_ms} ms"),
                }));
            }
            Poll::Pending
        })
        .await
    }

    /// The model is bound to another generation. Nothing is stored and no
    /// try is counted; the next turn prepares the model again.
    fn model_changed(&mut self) -> Turn {
        self.prepared = None;
        Turn::ModelChanged
    }

    /// Pauses the provider. The text was not at fault, so no try is counted.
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

    async fn piece_failed(
        &mut self,
        generation: &str,
        piece: &Candidate,
        error: String,
    ) -> Step<()> {
        let failure = PieceFailure {
            node_id: piece.waiting.node_id.clone(),
            version_start: piece.waiting.version_start,
            fingerprint: piece.fingerprint.clone(),
            error,
            retry_in_ms: self.backoff.piece_delay_ms(piece.waiting.tries),
            max_tries: self.settings.max_tries,
        };
        let fence = self.fence_now()?;
        let answer = self.store.piece_failed(&fence, generation, failure).await;
        self.settle(answer)
    }
}
