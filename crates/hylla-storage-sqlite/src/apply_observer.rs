//! Opt-in numeric progress for a single apply, without sinks under database locks.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Stable numeric phase identifiers used by fixture output.
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum ApplyPhase {
    Validation = 0,
    Acquire = 1,
    Eviction = 2,
    Nodes = 3,
    Edges = 4,
    Commit = 5,
}

/// Operation slots report sampled invocations and nanoseconds, never full totals.
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum ApplyOperation {
    NodeOverlap = 0,
    NodeExistence = 1,
    NodeClose = 2,
    NodeUpsert = 3,
    NodeRetirement = 4,
    EdgeOverlap = 5,
    EdgeExistence = 6,
    EdgeClose = 7,
    EdgeUpsert = 8,
}

/// Deterministic row sampling bounds clocks without retaining row identities.
/// An odd stride reaches both alternating row classes, but can still alias other
/// periodic input patterns. These samples are not random or population estimates.
pub const ROW_SAMPLE_STRIDE: usize = 1021;

pub(crate) struct OperationTimer<'a> {
    observer: &'a ApplyObserver,
    operation: ApplyOperation,
    start: Instant,
}

impl Drop for OperationTimer<'_> {
    fn drop(&mut self) {
        let index = self.operation as usize;
        let elapsed = u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.observer.operation_ns[index].fetch_add(elapsed, Ordering::Relaxed);
        self.observer.operation_samples[index].fetch_add(1, Ordering::Relaxed);
    }
}

/// One apply owns this fixed-size record; retries overwrite slots, never grow it.
/// Samples are independent atomic observations, not a transactional snapshot.
pub struct ApplyObserver {
    start: Instant,
    phase: AtomicU64,
    elapsed_us: AtomicU64,
    attempts: AtomicU64,
    nodes: AtomicU64,
    edges: AtomicU64,
    ends_us: [AtomicU64; 6],
    operation_samples: [AtomicU64; 9],
    operation_ns: [AtomicU64; 9],
}

impl Default for ApplyObserver {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            phase: AtomicU64::new(0),
            elapsed_us: AtomicU64::new(0),
            attempts: AtomicU64::new(0),
            nodes: AtomicU64::new(0),
            edges: AtomicU64::new(0),
            ends_us: std::array::from_fn(|_| AtomicU64::new(0)),
            operation_samples: std::array::from_fn(|_| AtomicU64::new(0)),
            operation_ns: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

impl ApplyObserver {
    fn clock(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    pub(crate) fn begin(&self, phase: ApplyPhase) {
        self.elapsed_us.store(self.clock(), Ordering::Relaxed);
        self.phase.store(phase as u64, Ordering::Relaxed);
    }

    pub(crate) fn end(&self, phase: ApplyPhase) {
        let now = self.clock();
        self.elapsed_us.store(now, Ordering::Relaxed);
        self.ends_us[phase as usize].store(now, Ordering::Relaxed);
    }

    pub(crate) fn operation(&self, operation: ApplyOperation) -> OperationTimer<'_> {
        OperationTimer {
            observer: self,
            operation,
            start: Instant::now(),
        }
    }

    /// Nine fixed pairs of sampled invocation counts and summed sampled nanoseconds.
    /// Includes failed sampled calls; independently loaded slots can straddle an update.
    pub fn operation_sample(&self) -> [[u64; 2]; 9] {
        std::array::from_fn(|index| {
            [
                self.operation_samples[index].load(Ordering::Relaxed),
                self.operation_ns[index].load(Ordering::Relaxed),
            ]
        })
    }

    pub(crate) fn attempt(&self) {
        for slot in self
            .operation_samples
            .iter()
            .chain(self.operation_ns.iter())
        {
            slot.store(0, Ordering::Relaxed);
        }
        self.attempts.fetch_add(1, Ordering::Relaxed);
        self.nodes.store(0, Ordering::Relaxed);
        self.edges.store(0, Ordering::Relaxed);
        for end in &self.ends_us[1..] {
            end.store(0, Ordering::Relaxed);
        }
    }

    pub(crate) fn rows(&self, phase: ApplyPhase, completed: usize, end: bool) {
        if end || completed.is_multiple_of(100_000) {
            let slot = match phase {
                ApplyPhase::Nodes => &self.nodes,
                ApplyPhase::Edges => &self.edges,
                _ => return,
            };
            slot.store(completed as u64, Ordering::Relaxed);
            self.elapsed_us.store(self.clock(), Ordering::Relaxed);
        }
    }

    /// phase, elapsed microseconds, attempt, completed nodes, completed edges,
    /// then six phase-end timestamps. Zero end timestamps mean not yet observed.
    pub fn sample(&self) -> [u64; 11] {
        let mut sample = [0; 11];
        for (index, slot) in [
            &self.phase,
            &self.elapsed_us,
            &self.attempts,
            &self.nodes,
            &self.edges,
        ]
        .into_iter()
        .enumerate()
        {
            sample[index] = slot.load(Ordering::Relaxed);
        }
        for (index, slot) in self.ends_us.iter().enumerate() {
            sample[index + 5] = slot.load(Ordering::Relaxed);
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_sampling_covers_even_and_odd_rows() {
        let sampled: Vec<_> = (0..4096_usize)
            .filter(|index| index.is_multiple_of(ROW_SAMPLE_STRIDE))
            .collect();
        assert_eq!(sampled, [0, 1021, 2042, 3063, 4084]);
        assert!(sampled.iter().any(|index| index % 2 == 0));
        assert!(sampled.iter().any(|index| index % 2 == 1));
    }

    #[test]
    fn operation_samples_are_fixed_and_reset_per_attempt() {
        let observer = ApplyObserver::default();
        observer.attempt();
        {
            let _timer = observer.operation(ApplyOperation::NodeExistence);
        }
        {
            let _timer = observer.operation(ApplyOperation::EdgeUpsert);
        }
        let sample = observer.operation_sample();
        assert_eq!(sample.len(), 9);
        assert_eq!(sample[ApplyOperation::NodeExistence as usize][0], 1);
        assert_eq!(sample[ApplyOperation::EdgeUpsert as usize][0], 1);
        assert_eq!(sample[ApplyOperation::NodeOverlap as usize], [0, 0]);
        observer.attempt();
        assert_eq!(observer.operation_sample(), [[0, 0]; 9]);
    }

    #[test]
    fn checkpoints_and_phase_ends_publish_fixed_slots() {
        let observer = ApplyObserver::default();
        observer.attempt();
        observer.begin(ApplyPhase::Nodes);
        observer.rows(ApplyPhase::Nodes, 99_999, false);
        assert_eq!(observer.sample()[3], 0);
        observer.rows(ApplyPhase::Nodes, 100_000, false);
        assert_eq!(observer.sample()[3], 100_000);
        observer.rows(ApplyPhase::Nodes, 100_001, true);
        observer.end(ApplyPhase::Nodes);
        observer.begin(ApplyPhase::Edges);
        observer.rows(ApplyPhase::Edges, 7, true);
        let sample = observer.sample();
        assert_eq!(&sample[0..1], &[4]);
        assert_eq!(&sample[2..5], &[1, 100_001, 7]);
        assert!(sample[8] <= sample[1]);
        observer.attempt();
        assert_eq!(&observer.sample()[2..5], &[2, 0, 0]);
    }
}
