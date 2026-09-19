//! Pre-admission gate: bounds the handshakes the desktop is working on before anyone has proven
//! who they are. Every unadmitted handshake costs the desktop Diffie-Hellman work and a socket
//! held for up to the admission timeout, so an unbounded count is a denial of service on the
//! open port. Sans-IO and clock-injected: the caller supplies the source address and `now`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The caller's declaration; nothing here has a compiled default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandshakeLimits {
    /// Handshakes in flight at once, across every source.
    pub pending: usize,
    /// Handshakes one source address may start per `window`.
    pub per_source: usize,
    pub window: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GateRefusal {
    #[error("{limit} handshakes are already pending")]
    Pending { limit: usize },
    #[error("{addr} started {limit} handshakes within {window:?}")]
    SourceRate {
        addr: IpAddr,
        limit: usize,
        window: Duration,
    },
}

#[derive(Debug, Default)]
struct State {
    pending: usize,
    /// Window start and handshakes started in it, per source.
    sources: HashMap<IpAddr, (Instant, usize)>,
}

#[derive(Clone, Debug)]
pub struct HandshakeGate {
    limits: HandshakeLimits,
    state: Arc<Mutex<State>>,
}

/// One pending handshake; the slot frees when this drops, admitted or not.
#[derive(Debug)]
pub struct HandshakePermit {
    state: Arc<Mutex<State>>,
}

impl Drop for HandshakePermit {
    fn drop(&mut self) {
        lock(&self.state).pending -= 1;
    }
}

impl HandshakeGate {
    pub fn new(limits: HandshakeLimits) -> Self {
        Self {
            limits,
            state: Arc::default(),
        }
    }

    pub fn limits(&self) -> HandshakeLimits {
        self.limits
    }

    /// Handshakes currently holding a permit.
    pub fn pending(&self) -> usize {
        lock(&self.state).pending
    }

    /// A refused attempt is not charged to its source: only started handshakes cost the desktop.
    pub fn enter(&self, source: IpAddr, now: Instant) -> Result<HandshakePermit, GateRefusal> {
        let HandshakeLimits {
            pending,
            per_source,
            window,
        } = self.limits;
        let mut state = lock(&self.state);
        // Expired windows go on every attempt, so the map holds only sources seen within one
        // window rather than every address ever seen.
        state
            .sources
            .retain(|_, (start, _)| now.saturating_duration_since(*start) < window);
        let started = state.sources.get(&source).map_or(0, |(_, n)| *n);
        if started >= per_source {
            return Err(GateRefusal::SourceRate {
                addr: source,
                limit: per_source,
                window,
            });
        }
        if state.pending >= pending {
            return Err(GateRefusal::Pending { limit: pending });
        }
        state.pending += 1;
        state.sources.entry(source).or_insert((now, 0)).1 += 1;
        Ok(HandshakePermit {
            state: self.state.clone(),
        })
    }
}

/// The state is two counters left consistent by every critical section, so a panic elsewhere
/// cannot leave it half-written.
fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
