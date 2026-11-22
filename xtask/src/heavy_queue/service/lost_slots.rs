//! Slots no run of this service can free by itself. A slot is lost when an ordinary run's record
//! keeps its claim after the run ended for its client: its end kept the slot (no end of file, not
//! our child, an uncertain watch, a spawn not recorded, a release that failed, a group still live
//! or a cancel with its group not proven empty), its admission failed with a lock that may stand,
//! a restart left it, or the store could not record its end. Nothing frees such a claim by a
//! clock: only the tick on its plain proof, or an operator's act. A claim counts only while its
//! lock may stand: its slot still carries its line, or a search finds its holder's line, or the
//! locks cannot be read. A record whose lock the slots read as free (a release whose record
//! failed, a take that left nothing) refuses no run.
//!
//! A slot a live run of this service holds is not lost, since that run will end. An operator
//! job's run takes no slot, and its kept hold has its own limit. A lock folder no run of this
//! service claims (the old locks' own holders) is not counted: it frees by itself.
//!
//! When the lost claims reach the number of slots the service may take ([`Slots::count`]),
//! every ordinary run would wait without end, so each submit and each queued head is refused
//! with [`ALL_SLOTS_LOST`] instead. The state is read from the records, never latched: at each
//! submit, each end that keeps a claim, the scheduler's start and `held`; and, while an episode
//! stands, at the queue's head, each list and each free, so it lifts the moment one claim is
//! freed. A restart-left run the tick may still free counts while its claim stands, and the
//! refusal lifts on the tick that frees it.
//!
//! Each episode, from the moment every slot is lost to the moment one is not, gets one
//! `all-slots-lost` audit line with the runs, one line on the serving console's output, and one
//! `all-slots-lost-ended` audit line when it ends. Every session's list shows the same text as
//! its hold, and `held` at the console names the runs.

use super::*;

/// An episode in which every slot is lost: the runs that hold them and the number of slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AllLost {
    pub(super) ids: Vec<RunId>,
    pub(super) slots: usize,
}

impl AllLost {
    /// The console's line for this episode.
    pub(super) fn line(&self) -> String {
        format!(
            "heavy: all {} slots are lost: runs {} hold them and no end was proven; every \
             session's runs are denied until a reconcile frees one",
            self.slots,
            join_ids(&self.ids)
        )
    }
}

fn join_ids(ids: &[RunId]) -> String {
    ids.iter()
        .map(RunId::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl Shared {
    /// Whether run `meta`'s record keeps a slot claim no live run of this service owns, with a
    /// lock that may still stand.
    fn is_lost(&self, inner: &Inner, meta: &Meta) -> bool {
        let ended = meta.state.is_finished() || inner.unrecorded.contains_key(&meta.id);
        meta.lock_open() && ended && !self.operator_run(inner, meta) && self.lock_may_stand(meta)
    }

    /// Whether the lock run `meta` claims may still stand: its slot carries its exact line, or,
    /// with no line recorded, some slot carries a line in its holder's form. A lock that cannot be
    /// read, or a check that panics, counts as standing; only a lock read as free does not.
    fn lock_may_stand(&self, meta: &Meta) -> bool {
        let read = panic::catch_unwind(AssertUnwindSafe(|| match (&meta.slot, &meta.lock_line) {
            (Some(slot), Some(line)) => self.slots.holds(slot, line),
            _ => {
                let holder = meta.id.lock_holder(&meta.holder);
                let owns = |line: &str| crate::heavy_run::is_holder_line_of(line, &holder);
                self.slots.find_line(&owns).map(|found| found.is_some())
            }
        }));
        !matches!(read, Ok(Ok(false)))
    }

    /// The episode when every slot is lost now, read from the records, with the audit and the
    /// console told once when an episode starts or ends. A record that cannot be read, or slots
    /// that do not say their count, give none and change nothing, so a doubt never refuses a run.
    pub(super) fn all_slots_lost(&self, inner: &mut Inner) -> Option<AllLost> {
        let count = panic::catch_unwind(AssertUnwindSafe(|| self.slots.count())).ok()??;
        let runs = inner.store.runs().ok()?;
        let ids: Vec<RunId> = runs
            .iter()
            .filter(|meta| self.is_lost(inner, meta))
            .map(|meta| meta.id)
            .collect();
        if count > 0 && ids.len() >= count {
            let lost = AllLost { ids, slots: count };
            if inner.all_lost.is_none() {
                self.audit.write(
                    "all-slots-lost",
                    json!({
                        "ids": lost.ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                        "slots": count,
                    }),
                );
                eprintln!("{}", lost.line());
            }
            inner.all_lost = Some(lost.clone());
            return Some(lost);
        }
        if let Some(was) = inner.all_lost.take() {
            self.audit.write(
                "all-slots-lost-ended",
                json!({
                    "ids": was.ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "lost_now": ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "slots": count,
                }),
            );
        }
        None
    }

    /// [`Shared::all_slots_lost`] only while an episode stands, so a caller on a hot path reads
    /// the records only then.
    pub(super) fn still_all_lost(&self, inner: &mut Inner) -> Option<AllLost> {
        inner.all_lost.as_ref()?;
        self.all_slots_lost(inner)
    }
}
