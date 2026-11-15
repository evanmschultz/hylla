//! Holding the lease: claim, bind the model, renew, and room for a model
//! call.

use super::{Step, Worker, port};
use crate::model::{Model, Prepared};
use crate::pieces::Pieces;
use crate::store::{Fence, Store};
use crate::timer::Timer;
use crate::turn::Turn;

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    /// The fence for this turn: the held one, renewed when little is left,
    /// or a fresh claim.
    pub(super) async fn hold_lease(&mut self) -> Step<Fence> {
        let now = self.timer.now_ms();
        match self.fence.clone() {
            Some(fence) => {
                if fence.lease_until_ms.saturating_sub(now) < self.settings.renew_when_left_ms {
                    self.renew(&fence).await
                } else {
                    Ok(fence)
                }
            }
            None => self.claim(now).await,
        }
    }

    /// Claims the lease. A new lease prepares the model again. After a
    /// missing key no claim is tried until the wait has passed.
    async fn claim(&mut self, now: i64) -> Step<Fence> {
        if let Some(until) = self.no_claim_before_ms {
            if now < until {
                return Err(Turn::NoKey {
                    wait_ms: until - now,
                });
            }
            self.no_claim_before_ms = None;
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
    /// key, or when the model cannot be readied, the lease goes back.
    pub(super) async fn bind_model(&mut self, generation: &str) -> Step<()> {
        if self.prepared.as_deref() == Some(generation) {
            return Ok(());
        }
        self.prepared = None;
        match self.model.prepare(generation).await {
            Ok(Prepared::Ready) => {
                self.prepared = Some(generation.to_owned());
                Ok(())
            }
            Ok(Prepared::NoKey) => {
                let wait_ms = self.settings.no_key_wait_ms;
                self.no_claim_before_ms = Some(self.timer.now_ms().saturating_add(wait_ms));
                self.stop().await.map_err(port)?;
                Err(Turn::NoKey { wait_ms })
            }
            Err(error) => {
                self.stop().await.map_err(port)?;
                Err(port(error))
            }
        }
    }

    pub(super) async fn renew(&mut self, fence: &Fence) -> Step<Fence> {
        let answer = self.store.renew(fence, self.settings.lease_ms).await;
        let renewed = self.settle(answer)?;
        self.fence = Some(renewed.clone());
        Ok(renewed)
    }

    /// Renews a lease that leaves no room for a model call. The store
    /// refuses to renew a lease that has ended.
    pub(super) async fn make_room(&mut self) -> Step<()> {
        let fence = self.fence_now()?;
        if self.room(&fence) > 0 {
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
