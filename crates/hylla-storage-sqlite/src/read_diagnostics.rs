//! Opt-in, store-local board read costs without payloads or SQL parameters.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// Fixed counters keep observation bounded even for a whole-board read.
#[derive(Default)]
pub struct ReadDiagnostics {
    enabled: AtomicBool,
    counts: [AtomicU64; 8],
}

/// Store-local calls, mapped rows and SQLite virtual-machine work.
#[derive(Clone, Copy)]
pub enum ReadEvent {
    IdSeek,
    CardFactsStatement,
    MetadataStatement,
    MetadataReceipt,
    ReceiptsCall,
    ReceiptsOfCall,
    ReceiptConversion,
    /// SQLite steps in the pinned receipt query, including rows it filters out.
    MetadataReceiptVmStep,
}

impl ReadDiagnostics {
    /// Enables only this store and its shared handles; no global switch.
    pub fn enable(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    /// No clock, allocation or counter write while disabled.
    pub fn count(&self, event: ReadEvent) {
        if self.enabled.load(Ordering::Relaxed) {
            self.counts[event as usize].fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Publishes SQLite's statement work only while this store is observed.
    pub(crate) fn statement_steps(&self, statement: &rusqlite::Statement<'_>) {
        if self.enabled.load(Ordering::Relaxed) {
            let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
            self.counts[ReadEvent::MetadataReceiptVmStep as usize]
                .fetch_add(steps as u64, Ordering::Relaxed);
        }
    }

    /// Accumulates hot-loop events locally; totals become visible on drop.
    pub fn counter(&self, event: ReadEvent) -> Option<ReadCounter<'_>> {
        self.enabled.load(Ordering::Relaxed).then_some(ReadCounter {
            diagnostics: self,
            event,
            count: 0,
        })
    }

    /// The published total includes local counters only after they are dropped.
    pub fn total(&self, event: ReadEvent) -> u64 {
        self.counts[event as usize].load(Ordering::Relaxed)
    }

    fn snapshot(&self) -> [u64; 8] {
        std::array::from_fn(|i| self.counts[i].load(Ordering::Relaxed))
    }

    /// Nested phases report inclusive elapsed time and store-local counter deltas.
    pub fn phase(self: &Arc<Self>, name: &'static str) -> Option<ReadPhase> {
        self.enabled.load(Ordering::Relaxed).then(|| ReadPhase {
            diagnostics: Arc::clone(self),
            name,
            before: self.snapshot(),
            started: Instant::now(),
        })
    }
}

/// One publication per iterator avoids an atomic write for every converted row.
pub struct ReadCounter<'a> {
    diagnostics: &'a ReadDiagnostics,
    event: ReadEvent,
    count: u64,
}

impl ReadCounter<'_> {
    /// Counts only work actually consumed, including a partially read iterator.
    pub fn count(&mut self) {
        self.count += 1;
    }
}

impl Drop for ReadCounter<'_> {
    fn drop(&mut self) {
        self.diagnostics.counts[self.event as usize].fetch_add(self.count, Ordering::Relaxed);
    }
}

/// Drop reports incomplete phases too, so an early return does not hide their cost.
pub struct ReadPhase {
    diagnostics: Arc<ReadDiagnostics>,
    name: &'static str,
    before: [u64; 8],
    started: Instant,
}

impl Drop for ReadPhase {
    fn drop(&mut self) {
        let after = self.diagnostics.snapshot();
        let delta: [u64; 8] = std::array::from_fn(|i| after[i] - self.before[i]);
        eprintln!(
            "board read phase={} elapsed={:?} id_seek={} facts_sql={} metadata_sql={} metadata_receipts={} receipts_calls={} receipts_of_calls={} receipt_conversions={} receipt_vm_steps={}",
            self.name,
            self.started.elapsed(),
            delta[0],
            delta[1],
            delta[2],
            delta[3],
            delta[4],
            delta[5],
            delta[6],
            delta[7],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{ReadDiagnostics, ReadEvent};

    #[test]
    fn local_counter_publishes_only_consumed_items_on_drop() {
        let diagnostics = ReadDiagnostics::default();
        diagnostics.enable(true);
        let mut counter = diagnostics.counter(ReadEvent::ReceiptConversion).unwrap();
        let mut receipts = (0..5).inspect(move |_| {
            counter.count();
        });
        assert_eq!(diagnostics.snapshot()[6], 0);
        assert_eq!(receipts.next(), Some(0));
        assert_eq!(receipts.next(), Some(1));
        assert_eq!(diagnostics.snapshot()[6], 0);
        drop(receipts);
        assert_eq!(diagnostics.snapshot()[6], 2);
    }

    #[test]
    fn disabled_diagnostics_do_not_create_local_counters() {
        let diagnostics = ReadDiagnostics::default();
        assert!(diagnostics.counter(ReadEvent::ReceiptConversion).is_none());
        diagnostics.count(ReadEvent::ReceiptConversion);
        assert_eq!(diagnostics.snapshot(), [0; 8]);
    }
}
