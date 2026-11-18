//! Holding the lease: claim, bind the model, renew, and room for a model
//! call.

use super::{NoClaim, Step, Worker, port};
use crate::model::{Model, Prepared};
use crate::pieces::Pieces;
use crate::store::{Fence, Store};
use crate::timer::Timer;
use crate::turn::Turn;

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    /// The fence for this turn: the held one, renewed when little is left,
    /// or a fresh claim.
    pub(super) async fn hold_lease(&mut self, generation: &str) -> Step<Fence> {
        let now = self.timer.now_ms();
        match self.fence.clone() {
            Some(fence) => {
                if fence.lease_until_ms.saturating_sub(now) < self.settings.renew_when_left_ms {
                    self.renew(&fence).await
                } else {
                    Ok(fence)
                }
            }
            None => self.claim(generation, now).await,
        }
    }

    /// Claims the lease. A new lease prepares the model again. After the
    /// model of `generation` could not be readied, no claim is tried until
    /// the wait has passed, so a lasting cause costs no store write a turn.
    async fn claim(&mut self, generation: &str, now: i64) -> Step<Fence> {
        let lifted = self
            .no_claim
            .as_ref()
            .is_some_and(|no_claim| no_claim.generation != generation || now >= no_claim.until_ms);
        if lifted {
            self.no_claim = None;
        }
        if let Some(no_claim) = &self.no_claim {
            return Err(match &no_claim.failed {
                None => Turn::NoKey {
                    wait_ms: no_claim.until_ms - now,
                },
                Some(reason) => Turn::Unusable {
                    reason: reason.clone(),
                },
            });
        }
        let claimed = self
            .store
            .claim(&self.owner, self.settings.lease_ms)
            .await
            .map_err(port)?;
        let Some(fence) = claimed else {
            return Err(Turn::NoLease);
        };
        self.fence = Some(fence.clone());
        self.prepared = None;
        Ok(fence)
    }

    /// Binds the model to the turn's generation: once per claim, and again
    /// when the declared generation changed under a live lease. Without a
    /// key, or when the model cannot be readied, the lease goes back and
    /// no claim is made for this generation before `no_key_wait_ms`.
    pub(super) async fn bind_model(&mut self, generation: &str) -> Step<()> {
        if self.prepared.as_deref() == Some(generation) {
            return Ok(());
        }
        self.prepared = None;
        let (failed, turn) = match self.model.prepare(generation).await {
            Ok(Prepared::Ready) => {
                self.prepared = Some(generation.to_owned());
                return Ok(());
            }
            Ok(Prepared::NoKey) => (
                None,
                Turn::NoKey {
                    wait_ms: self.settings.no_key_wait_ms,
                },
            ),
            Err(error) => (
                Some(error.message.clone()),
                Turn::Unusable {
                    reason: error.message,
                },
            ),
        };
        self.no_claim = Some(NoClaim {
            generation: generation.to_owned(),
            until_ms: self
                .timer
                .now_ms()
                .saturating_add(self.settings.no_key_wait_ms),
            failed,
        });
        self.stop().await.map_err(port)?;
        Err(turn)
    }

    pub(super) async fn renew(&mut self, fence: &Fence) -> Step<Fence> {
        let answer = self.store.renew(fence, self.settings.lease_ms).await;
        let renewed = self.settle(answer)?;
        self.fence = Some(renewed.clone());
        Ok(renewed)
    }

    /// Renews a lease that leaves less room than the request timeout, so a
    /// call whose failure can count against a piece gets its full time. The
    /// store refuses to renew a lease that has ended.
    pub(super) async fn make_room(&mut self) -> Step<()> {
        let fence = self.fence_now()?;
        if self.room(&fence) >= self.settings.request_timeout_ms {
            return Ok(());
        }
        let fence = self.renew(&fence).await?;
        if self.room(&fence) <= 0 {
            return Err(Turn::PortError {
                message: "the lease leaves no room for a model call: lease_ms must exceed lease_margin_ms".to_owned(),
            });
        }
        Ok(())
    }

    /// The timeout for a model call made now: the request timeout, cut to
    /// the lease's time left now less the margin. `None` when no room is
    /// left. It awaits nothing, so the caller can call the model at once.
    pub(super) fn timeout_now(&self) -> Step<Option<i64>> {
        let room = self.room(&self.fence_now()?);
        Ok((room > 0).then(|| room.min(self.settings.request_timeout_ms)))
    }

    fn room(&self, fence: &Fence) -> i64 {
        fence
            .lease_until_ms
            .saturating_sub(self.timer.now_ms())
            .saturating_sub(self.settings.lease_margin_ms)
    }
}
