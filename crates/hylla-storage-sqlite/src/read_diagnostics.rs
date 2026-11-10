//! Opt-in, store-local board read costs without payloads or SQL parameters.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// Fixed counters keep observation bounded even for a whole-board read.
#[derive(Default)]
pub struct ReadDiagnostics {
    enabled: AtomicBool,
    membership_plan_reported: AtomicBool,
    unavailable_vm_counts: AtomicU64,
    counts: [AtomicU64; 10],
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
    /// Compact card facts actually returned by the adapter, before deduplication.
    CardFactsRow,
    /// SQLite VM steps of compact facts statements, excluding identity enumeration.
    CardFactsVmStep,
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
            self.record_statement_steps(statement.get_status(rusqlite::StatementStatus::VmStep));
        }
    }

    /// Facts counters exclude ID enumeration and Rust mapping in both measured routes.
    pub(crate) fn card_facts_steps(&self, statement: &rusqlite::Statement<'_>) {
        if self.enabled.load(Ordering::Relaxed) {
            let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
            match u64::try_from(steps) {
                Ok(steps) => {
                    self.counts[ReadEvent::CardFactsVmStep as usize]
                        .fetch_add(steps, Ordering::Relaxed);
                }
                Err(_) => eprintln!(
                    "board read facts_vm_steps=unavailable reason=negative_sqlite_counter raw={steps}; accumulated facts VM total is incomplete"
                ),
            }
        }
    }

    fn record_statement_steps(&self, steps: i32) {
        match u64::try_from(steps) {
            Ok(steps) => {
                self.counts[ReadEvent::MetadataReceiptVmStep as usize]
                    .fetch_add(steps, Ordering::Relaxed);
            }
            Err(_) => {
                self.unavailable_vm_counts.fetch_add(1, Ordering::Relaxed);
                eprintln!(
                    "board read receipt_vm_steps=unavailable reason=negative_sqlite_counter raw={steps}; accumulated VM total is incomplete"
                );
            }
        }
    }

    /// One plan per observed store bounds output without truncating the fixed query's plan.
    pub(crate) fn membership_plan<P: rusqlite::Params>(
        &self,
        conn: &rusqlite::Connection,
        sql: &str,
        params: P,
    ) {
        if !self.enabled.load(Ordering::Relaxed)
            || self.membership_plan_reported.swap(true, Ordering::Relaxed)
        {
            return;
        }
        let report = || -> rusqlite::Result<()> {
            let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let mut rows = statement.query(params)?;
            eprintln!("board read membership bound EXPLAIN QUERY PLAN begin");
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let parent: i64 = row.get(1)?;
                let auxiliary: i64 = row.get(2)?;
                let detail: String = row.get(3)?;
                eprintln!(
                    "board read membership plan id={id} parent={parent} auxiliary={auxiliary} detail={detail}"
                );
            }
            eprintln!("board read membership bound EXPLAIN QUERY PLAN end");
            Ok(())
        };
        if report().is_err() {
            // Diagnostics must not reject an otherwise valid board read or expose bound data.
            eprintln!(
                "board read membership EXPLAIN QUERY PLAN unavailable: diagnostic failed; any preceding plan is incomplete"
            );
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

    /// Local counters publish on drop. VM totals exclude loudly reported unavailable samples.
    pub fn total(&self, event: ReadEvent) -> u64 {
        self.counts[event as usize].load(Ordering::Relaxed)
    }

    fn snapshot(&self) -> [u64; 10] {
        std::array::from_fn(|i| self.counts[i].load(Ordering::Relaxed))
    }

    /// Nested phases report inclusive elapsed time and store-local counter deltas.
    pub fn phase(self: &Arc<Self>, name: &'static str) -> Option<ReadPhase> {
        self.enabled.load(Ordering::Relaxed).then(|| ReadPhase {
            diagnostics: Arc::clone(self),
            name,
            before: self.snapshot(),
            unavailable_vm_before: self.unavailable_vm_counts.load(Ordering::Relaxed),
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
    before: [u64; 10],
    unavailable_vm_before: u64,
    started: Instant,
}

impl Drop for ReadPhase {
    fn drop(&mut self) {
        let after = self.diagnostics.snapshot();
        let delta: [u64; 10] = std::array::from_fn(|i| after[i] - self.before[i]);
        let unavailable_vm = self
            .diagnostics
            .unavailable_vm_counts
            .load(Ordering::Relaxed)
            - self.unavailable_vm_before;
        let vm_steps = if unavailable_vm == 0 {
            delta[7].to_string()
        } else {
            format!(
                "unavailable(known_steps={},unavailable_samples={unavailable_vm})",
                delta[7]
            )
        };
        eprintln!(
            "board read phase={} elapsed={:?} id_seek={} facts_sql={} metadata_sql={} metadata_receipts={} receipts_calls={} receipts_of_calls={} receipt_conversions={} receipt_vm_steps={} facts_rows={} facts_vm_steps={}",
            self.name,
            self.started.elapsed(),
            delta[0],
            delta[1],
            delta[2],
            delta[3],
            delta[4],
            delta[5],
            delta[6],
            vm_steps,
            delta[8],
            delta[9],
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
    fn negative_vm_samples_are_unavailable_without_corrupting_known_counts() {
        let diagnostics = ReadDiagnostics::default();
        diagnostics.record_statement_steps(0);
        diagnostics.record_statement_steps(i32::MAX);
        diagnostics.record_statement_steps(-1);
        diagnostics.record_statement_steps(i32::MIN);
        diagnostics.record_statement_steps(17);
        assert_eq!(
            diagnostics.total(ReadEvent::MetadataReceiptVmStep),
            i32::MAX as u64 + 17
        );
        assert_eq!(
            diagnostics
                .unavailable_vm_counts
                .load(std::sync::atomic::Ordering::Relaxed),
            2
        );
    }

    #[test]
    fn disabled_diagnostics_do_not_create_local_counters() {
        let diagnostics = ReadDiagnostics::default();
        assert!(diagnostics.counter(ReadEvent::ReceiptConversion).is_none());
        diagnostics.count(ReadEvent::ReceiptConversion);
        assert!(diagnostics.snapshot().iter().all(|count| *count == 0));
    }
}
