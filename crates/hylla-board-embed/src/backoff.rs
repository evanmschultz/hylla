//! How long to wait after a failure. One place, so the policy changes once.

/// Doubling delays from a first delay up to a cap. The cap bounds the
/// delay only: probes go on for as long as failures do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    first_ms: i64,
    max_ms: i64,
}

impl Backoff {
    pub fn new(first_ms: i64, max_ms: i64) -> Self {
        Self {
            first_ms: first_ms.max(0),
            max_ms: max_ms.max(0),
        }
    }

    /// The delay after the `n`-th failure in a row, counting from one:
    /// `first * 2^(n-1)`, never above the cap. `n = 0` reads as the first.
    pub fn delay_ms(&self, n: u64) -> i64 {
        let doublings = u32::try_from(n.saturating_sub(1)).unwrap_or(u32::MAX);
        let delay = 1_i64
            .checked_shl(doublings)
            .filter(|factor| *factor > 0)
            .and_then(|factor| self.first_ms.checked_mul(factor))
            .unwrap_or(self.max_ms);
        delay.min(self.max_ms)
    }

    /// The delay for the provider after `probes_failed` earlier failed probes.
    pub fn provider_delay_ms(&self, probes_failed: u64) -> i64 {
        self.delay_ms(probes_failed.saturating_add(1))
    }

    /// The delay for a piece after `tries` earlier failed tries.
    pub fn piece_delay_ms(&self, tries: u32) -> i64 {
        self.delay_ms(u64::from(tries).saturating_add(1))
    }

    /// The cap: no delay is longer.
    pub fn largest_delay_ms(&self) -> i64 {
        self.max_ms
    }
}

#[cfg(test)]
mod tests {
    use super::Backoff;

    #[test]
    fn delays_double_from_the_first_delay_up_to_the_cap() {
        let backoff = Backoff::new(1_000, 60_000);
        let delays: Vec<i64> = (1..=9).map(|n| backoff.delay_ms(n)).collect();
        assert_eq!(
            delays,
            vec![
                1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000
            ]
        );
    }

    #[test]
    fn a_very_long_run_of_failures_never_overflows() {
        let backoff = Backoff::new(1_000, 60_000);
        for n in [62, 63, 64, 65, 1_000, u64::MAX] {
            assert_eq!(backoff.delay_ms(n), 60_000, "failure {n}");
        }
        let huge = Backoff::new(i64::MAX, i64::MAX);
        assert_eq!(huge.delay_ms(2), i64::MAX);
    }

    #[test]
    fn the_zeroth_failure_reads_as_the_first() {
        assert_eq!(Backoff::new(500, 10_000).delay_ms(0), 500);
    }

    #[test]
    fn provider_and_piece_delays_count_the_failure_being_handled() {
        let backoff = Backoff::new(100, 1_000);
        assert_eq!(backoff.provider_delay_ms(0), 100);
        assert_eq!(backoff.provider_delay_ms(2), 400);
        assert_eq!(backoff.piece_delay_ms(0), 100);
        assert_eq!(backoff.piece_delay_ms(3), 800);
    }

    #[test]
    fn the_largest_delay_is_the_cap() {
        let backoff = Backoff::new(100, 1_000);
        assert_eq!(backoff.largest_delay_ms(), 1_000);
        assert_eq!(backoff.delay_ms(u64::MAX), backoff.largest_delay_ms());
    }
}
