//! How many provider requests one call keeps in flight, and how it backs off
//! under pressure (DL-669 item 1).
//!
//! Every number and every rule here is the operator's declaration: Hylla
//! enforces it and compiles none. The shipped default is a definition a user
//! may edit; a missing or malformed one refuses before any request.
//!
//! What Hylla fixes is the vocabulary of pressure ([`PressureCause`]) and the
//! faults that are never pressure, whatever is declared: an authentication or
//! billing refusal is a fault to report, not load to wait out.

use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::time::Duration;

/// The causes a back-off policy may name as pressure. Hylla's typed API: a
/// declaration names these and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PressureCause {
    /// HTTP 429, other than a quota or billing refusal.
    TooManyRequests,
    /// HTTP 503.
    ServiceUnavailable,
    /// HTTP 402 that carries a `Retry-After`. Without one, 402 is a billing
    /// fault and is never retried.
    PaymentRequiredWithRetryAfter,
    /// The host's descriptor table was full (`EMFILE`/`ENFILE`).
    DescriptorsExhausted,
    /// A request outlived its declared timeout.
    Timeout,
}

impl PressureCause {
    /// Every cause, in declaration-name order.
    pub const ALL: [Self; 5] = [
        Self::TooManyRequests,
        Self::ServiceUnavailable,
        Self::PaymentRequiredWithRetryAfter,
        Self::DescriptorsExhausted,
        Self::Timeout,
    ];

    /// The name a declaration uses for this cause.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::TooManyRequests => "status_429",
            Self::ServiceUnavailable => "status_503",
            Self::PaymentRequiredWithRetryAfter => "status_402_with_retry_after",
            Self::DescriptorsExhausted => "descriptors_exhausted",
            Self::Timeout => "timeout",
        }
    }

    /// The cause a declaration names, or `None` for a name outside the
    /// vocabulary.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cause| cause.name() == name)
    }
}

/// How the in-flight limit moves: `new = floor(current × multiply) + add`,
/// held within `1..=max_in_flight`. One shape covers the usual rules (halve on
/// pressure, add one on success) without Hylla choosing one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimitChange {
    /// Factor applied first; finite and above zero.
    pub multiply: f64,
    /// Step added after the factor.
    pub add: i64,
}

impl LimitChange {
    /// The limit after this change, from `current`, never below one and never
    /// above `ceiling`.
    #[must_use]
    pub fn apply(&self, current: usize, ceiling: NonZeroUsize) -> usize {
        // Limits are small counts, far inside f64's exact integer range.
        let scaled = (current as f64 * self.multiply).floor() + self.add as f64;
        if scaled.is_nan() || scaled < 1.0 {
            1
        } else {
            (scaled.min(ceiling.get() as f64) as usize).max(1)
        }
    }
}

/// How long to wait before retrying a batch the provider gave no
/// `Retry-After` for: `initial × multiplier^(attempt − 1)`, at most `max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaitRule {
    /// The first wait.
    pub initial: Duration,
    /// Growth per further attempt; finite and at least one.
    pub multiplier: f64,
    /// The longest single wait.
    pub max: Duration,
}

impl WaitRule {
    /// The wait before retry number `attempt` (1-based) of one batch.
    #[must_use]
    pub fn wait(&self, attempt: u32) -> Duration {
        let exponent = i32::try_from(attempt.saturating_sub(1)).unwrap_or(i32::MAX);
        let seconds = self.initial.as_secs_f64() * self.multiplier.powi(exponent);
        if !seconds.is_finite() || seconds >= self.max.as_secs_f64() {
            self.max
        } else {
            Duration::from_secs_f64(seconds)
        }
    }
}

/// The declared back-off: which causes are pressure, how the limit falls and
/// rises, how long to wait, and the total wait one call may spend.
#[derive(Debug, Clone, PartialEq)]
pub struct BackoffPolicy {
    /// The causes that count as pressure; any other failure is a fault.
    pub pressure: Vec<PressureCause>,
    /// How the limit falls on each pressure answer.
    pub on_pressure: LimitChange,
    /// How the limit rises on each success.
    pub on_success: LimitChange,
    /// The wait when the provider sent no readable `Retry-After`.
    pub wait: WaitRule,
    /// The most one call waits in total before it gives up, loudly.
    pub total_wait: Duration,
}

impl BackoffPolicy {
    /// Whether `cause` was declared as pressure.
    #[must_use]
    pub fn treats_as_pressure(&self, cause: PressureCause) -> bool {
        self.pressure.contains(&cause)
    }
}

/// One provider's declared flow: the in-flight ceiling and its back-off.
///
/// No `Default`: an undeclared flow must refuse, never resolve to a bound
/// nobody chose.
///
/// ```compile_fail
/// let _ = hylla_llm::FlowPolicy::default();
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct FlowPolicy {
    /// The most requests in flight at once.
    pub max_in_flight: NonZeroUsize,
    /// What happens under pressure.
    pub backoff: BackoffPolicy,
}

/// Why a flow declaration cannot be enforced.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FlowPolicyError {
    /// A limit factor that is not a finite number above zero.
    #[error("flow `{field}` must be a finite number above zero, got {value}")]
    InvalidFactor {
        /// The declared field.
        field: &'static str,
        /// The declared value.
        value: f64,
    },
    /// A wait multiplier that is not a finite number of at least one.
    #[error("flow `wait_multiplier` must be a finite number of at least 1, got {value}")]
    InvalidWaitMultiplier {
        /// The declared value.
        value: f64,
    },
    /// A first wait longer than the longest wait.
    #[error("flow `wait_initial_ms` ({initial:?}) exceeds `wait_max_ms` ({max:?})")]
    WaitInitialAboveMax {
        /// The declared first wait.
        initial: Duration,
        /// The declared longest wait.
        max: Duration,
    },
}

impl FlowPolicy {
    /// Checks the declaration as the engine will read it.
    ///
    /// # Errors
    /// [`FlowPolicyError`] naming the first field the engine cannot enforce.
    pub fn validate(&self) -> Result<(), FlowPolicyError> {
        let backoff = &self.backoff;
        for (field, value) in [
            ("on_pressure_multiply", backoff.on_pressure.multiply),
            ("on_success_multiply", backoff.on_success.multiply),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(FlowPolicyError::InvalidFactor { field, value });
            }
        }
        if !backoff.wait.multiplier.is_finite() || backoff.wait.multiplier < 1.0 {
            return Err(FlowPolicyError::InvalidWaitMultiplier {
                value: backoff.wait.multiplier,
            });
        }
        if backoff.wait.initial > backoff.wait.max {
            return Err(FlowPolicyError::WaitInitialAboveMax {
                initial: backoff.wait.initial,
                max: backoff.wait.max,
            });
        }
        Ok(())
    }
}

/// A caller's cancel, as the guard waits on it. Both halves are needed: the
/// flag is checked before work starts, and the future ends a wait at once.
pub trait CancelSignal: Send + Sync {
    /// Whether cancel was requested.
    fn is_cancelled(&self) -> bool;

    /// Resolves once cancel is requested; at once if it already was.
    fn cancelled(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// The signal of a caller that has no cancel to offer: it never fires.
#[derive(Debug, Clone, Copy, Default)]
pub struct NeverCancelled;

impl CancelSignal for NeverCancelled {
    fn is_cancelled(&self) -> bool {
        false
    }

    fn cancelled(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(std::future::pending())
    }
}

/// One back-off the guard took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackoffRecord {
    /// What the provider or the host answered.
    pub cause: PressureCause,
    /// How long the batch waited before its retry.
    pub wait: Duration,
    /// Whether the wait was the provider's `Retry-After`.
    pub from_retry_after: bool,
    /// The in-flight limit after this answer.
    pub limit_after: usize,
}

/// What one guarded call did with its flow declaration.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FlowReport {
    /// Requests sent, retries included.
    pub requests: usize,
    /// The most requests in flight at once.
    pub peak_in_flight: usize,
    /// Every back-off, in the order taken.
    pub backoffs: Vec<BackoffRecord>,
    /// The waits summed, as counted against the declared total.
    pub waited: Duration,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ceiling(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).expect("non-zero")
    }

    #[test]
    fn a_limit_change_stays_within_one_and_the_ceiling() {
        let halve = LimitChange {
            multiply: 0.5,
            add: 0,
        };
        let add_one = LimitChange {
            multiply: 1.0,
            add: 1,
        };
        assert_eq!(halve.apply(8, ceiling(8)), 4);
        assert_eq!(halve.apply(1, ceiling(8)), 1, "never below one");
        assert_eq!(add_one.apply(8, ceiling(8)), 8, "never above the ceiling");
        assert_eq!(add_one.apply(3, ceiling(8)), 4);
        let drop_two = LimitChange {
            multiply: 1.0,
            add: -2,
        };
        assert_eq!(drop_two.apply(2, ceiling(8)), 1);
    }

    #[test]
    fn a_wait_grows_by_attempt_and_stops_at_its_max() {
        let rule = WaitRule {
            initial: Duration::from_millis(100),
            multiplier: 2.0,
            max: Duration::from_millis(500),
        };
        assert_eq!(rule.wait(1), Duration::from_millis(100));
        assert_eq!(rule.wait(2), Duration::from_millis(200));
        assert_eq!(rule.wait(3), Duration::from_millis(400));
        assert_eq!(rule.wait(4), Duration::from_millis(500));
        assert_eq!(rule.wait(u32::MAX), Duration::from_millis(500));
    }

    #[test]
    fn every_cause_round_trips_by_name_and_an_unknown_name_is_none() {
        for cause in PressureCause::ALL {
            assert_eq!(PressureCause::parse(cause.name()), Some(cause));
        }
        assert_eq!(PressureCause::parse("status_401"), None);
        assert_eq!(PressureCause::parse("429"), None);
    }

    #[test]
    fn a_policy_the_engine_cannot_enforce_is_refused_by_field() {
        let mut policy = FlowPolicy {
            max_in_flight: ceiling(4),
            backoff: BackoffPolicy {
                pressure: vec![PressureCause::TooManyRequests],
                on_pressure: LimitChange {
                    multiply: 0.5,
                    add: 0,
                },
                on_success: LimitChange {
                    multiply: 1.0,
                    add: 1,
                },
                wait: WaitRule {
                    initial: Duration::from_millis(10),
                    multiplier: 2.0,
                    max: Duration::from_secs(1),
                },
                total_wait: Duration::from_secs(5),
            },
        };
        assert_eq!(policy.validate(), Ok(()));
        policy.backoff.on_pressure.multiply = f64::NAN;
        assert!(matches!(
            policy.validate(),
            Err(FlowPolicyError::InvalidFactor {
                field: "on_pressure_multiply",
                ..
            })
        ));
        policy.backoff.on_pressure.multiply = 0.5;
        policy.backoff.wait.multiplier = 0.5;
        assert!(matches!(
            policy.validate(),
            Err(FlowPolicyError::InvalidWaitMultiplier { .. })
        ));
        policy.backoff.wait.multiplier = 2.0;
        policy.backoff.wait.initial = Duration::from_secs(2);
        assert!(matches!(
            policy.validate(),
            Err(FlowPolicyError::WaitInitialAboveMax { .. })
        ));
    }
}
