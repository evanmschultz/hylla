//! The daemon's watch for living terminals that have lost the board.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use hylla_settings::{BoardNames, ShortId};
use hylla_work::queue_holder::{NameLock, name_lock_read};

trait Clock {
    fn elapsed(&self) -> Duration;
}
impl Clock for Instant {
    fn elapsed(&self) -> Duration {
        Instant::elapsed(self)
    }
}
trait Probe {
    fn read(&self, names: &[String]) -> NameLock;
}
impl Probe for Path {
    fn read(&self, names: &[String]) -> NameLock {
        name_lock_read(self, names)
    }
}

/// One message for all agents due on the same look.
pub struct Outage(Vec<(ShortId, String)>);

/// What this look learned, including diagnostics only on the first failed read.
#[derive(Default)]
pub struct Scan {
    /// Changes that the daemon should log.
    pub lines: Vec<String>,
    /// One grouped delivery, if due.
    pub notice: Option<Outage>,
}

/// Result of one grouped attempt, applied before the next look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// At least one destination accepted it.
    Accepted,
    /// Log only, by configuration.
    Disabled,
    /// No destination accepted it.
    Failed,
}

impl Outage {
    /// Whether the phone should use its fixed plural sentence.
    #[must_use]
    pub fn several(&self) -> bool {
        self.0.len() > 1
    }

    /// For the daemon log and ntfy, never Apple.
    #[must_use]
    pub fn text(&self) -> String {
        if self.several() {
            format!(
                "{} agents have had no board for 10 minutes: {}",
                self.0.len(),
                self.0
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            format!("{} has had no board for 10 minutes", self.0[0].1)
        }
    }
}

#[derive(Clone, Copy)]
enum Loss {
    Waiting(Duration),
    Due(u8),
    Finished,
}

/// Only held in memory. A daemon restart starts the ten minutes again at its first look.
#[derive(Default)]
pub struct BoardWatch {
    losses: BTreeMap<ShortId, Loss>,
    unread: BTreeSet<ShortId>,
    boot_unread: bool,
}

impl BoardWatch {
    /// Observe every spelling without taking any lock. `origin` stays fixed for this watch.
    pub fn check(
        &mut self,
        records: Option<&[(ShortId, String)]>,
        names: &BoardNames,
        dir: &Path,
        origin: &Instant,
    ) -> Scan {
        self.observe(records, names, dir, origin)
    }

    fn observe(
        &mut self,
        records: Option<&[(ShortId, String)]>,
        names: &BoardNames,
        probe: &(impl Probe + ?Sized),
        clock: &impl Clock,
    ) -> Scan {
        let Some(records) = records else {
            let mut scan = Scan::default();
            if !self.boot_unread {
                scan.lines
                    .push("Board watch: cannot read the boot id".into());
                self.boot_unread = true;
                self.losses
                    .retain(|_, loss| !matches!(loss, Loss::Waiting(_)));
            }
            return scan;
        };
        let readings = records
            .iter()
            // Old records only required a nonempty name. Never show a path or free text.
            .filter(|(_, name)| hylla_config::is_board_name(names.current(name)))
            .map(|(id, name)| {
                (
                    id,
                    names.current(name),
                    probe.read(&names.all_names_of(name)),
                )
            })
            .collect::<Vec<_>>();
        let (next, notice) = self.advance(readings, clock.elapsed());
        *self = next;
        notice
    }

    fn advance(&self, readings: Vec<(&ShortId, &str, NameLock)>, now: Duration) -> (Self, Scan) {
        let mut next = Self::default();
        let mut scan = Scan::default();
        let mut due = Vec::new();
        for (id, name, lock) in readings {
            let previous = self.losses.get(id).copied();
            // No file also means no holder. An unreadable lock cannot prove either
            // continued loss or recovery. Preserve the retry budget across unknowns.
            if let NameLock::Unread(_) = lock {
                next.unread.insert(id.clone());
                if !self.unread.contains(id) {
                    scan.lines
                        .push(format!("Board watch: cannot read the lock for {name}"));
                }
                if let Some(loss @ (Loss::Due(_) | Loss::Finished)) = previous {
                    next.losses.insert(id.clone(), loss);
                }
                continue;
            }
            if lock == NameLock::Held {
                continue;
            }
            let loss = match previous {
                Some(Loss::Waiting(start))
                    if now.saturating_sub(start) >= Duration::from_secs(600) =>
                {
                    Loss::Due(0)
                }
                Some(loss) => loss,
                None => Loss::Waiting(now),
            };
            if matches!(loss, Loss::Due(_)) {
                due.push((id.clone(), name.to_owned()));
            }
            next.losses.insert(id.clone(), loss);
        }
        scan.notice = (!due.is_empty()).then_some(Outage(due));
        (next, scan)
    }

    /// Apply one result per agent. A newcomer grouped with a retry has its own five tries.
    #[must_use]
    pub fn finish(&mut self, notice: Outage, delivery: Delivery) -> Option<String> {
        let mut stopped = Vec::new();
        for (id, name) in notice.0 {
            let Some(loss) = self.losses.get_mut(&id) else {
                continue;
            };
            let Loss::Due(failures) = *loss else { continue };
            *loss = match delivery {
                Delivery::Failed if failures < 4 => Loss::Due(failures + 1),
                Delivery::Failed => {
                    stopped.push(name);
                    Loss::Finished
                }
                Delivery::Accepted | Delivery::Disabled => Loss::Finished,
            };
        }
        (!stopped.is_empty()).then(|| {
            format!(
                "Board outage: stopped after 5 failed attempts for {}",
                stopped.join(", ")
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Look(u64, NameLock);
    impl Clock for Look {
        fn elapsed(&self) -> Duration {
            Duration::from_secs(self.0)
        }
    }
    impl Probe for Look {
        fn read(&self, _: &[String]) -> NameLock {
            self.1
        }
    }

    fn agent() -> (ShortId, String) {
        (ShortId::parse("aaaaaa").expect("id"), "aurelius3".into())
    }

    impl BoardWatch {
        fn look(
            &mut self,
            seconds: u64,
            lock: NameLock,
            records: &[(ShortId, String)],
        ) -> Option<String> {
            let look = Look(seconds, lock);
            let notice = self
                .observe(Some(records), &BoardNames::default(), &look, &look)
                .notice?;
            let text = notice.text();
            assert_eq!(self.finish(notice, Delivery::Accepted), None);
            Some(text)
        }
    }

    #[test]
    fn retry_next_look_until_success_or_five_failures() {
        for success in [true, false] {
            let mut watch = BoardWatch::default();
            let records = [agent()];
            assert_eq!(watch.look(0, NameLock::Free, &records), None);
            for attempt in 1..=6 {
                let look = Look(480 + 120 * attempt, NameLock::Free);
                let scan = watch.observe(Some(&records), &BoardNames::default(), &look, &look);
                if attempt == 6 || (success && attempt > 2) {
                    assert!(scan.notice.is_none());
                    continue;
                }
                let notice = scan.notice.expect("due");
                let stopped = watch.finish(
                    notice,
                    if success && attempt == 2 {
                        Delivery::Accepted
                    } else {
                        Delivery::Failed
                    },
                );
                if attempt == 5 {
                    assert_eq!(
                        stopped.as_deref(),
                        Some("Board outage: stopped after 5 failed attempts for aurelius3")
                    );
                } else {
                    assert_eq!(stopped, None);
                }
            }
        }
    }

    #[test]
    fn a_held_lock_after_five_failures_gives_the_next_outage_five_fresh_tries() {
        let mut watch = BoardWatch::default();
        let records = [agent()];
        let names = BoardNames::default();
        for start in [0, 1440] {
            assert_eq!(watch.look(start, NameLock::Free, &records), None);
            for age in [600, 720, 840, 960, 1080] {
                let look = Look(start + age, NameLock::Free);
                let notice = watch
                    .observe(Some(&records), &names, &look, &look)
                    .notice
                    .expect("still due");
                let stopped = watch.finish(notice, Delivery::Failed);
                assert_eq!(stopped.is_some(), age == 1080);
            }
            assert_eq!(watch.look(start + 1200, NameLock::Free, &records), None);
            assert_eq!(watch.look(start + 1320, NameLock::Held, &records), None);
        }
    }

    #[test]
    fn a_new_outage_grouped_with_the_last_retry_keeps_its_own_budget() {
        let mut watch = BoardWatch::default();
        let records = [
            agent(),
            (ShortId::parse("bbbbbb").expect("id"), "curie".into()),
        ];
        let names = BoardNames::default();
        assert_eq!(watch.look(0, NameLock::Free, &records[..1]), None);
        assert_eq!(watch.look(480, NameLock::Free, &records), None);
        for t in [600, 720, 840, 960, 1080, 1200] {
            let look = Look(t, NameLock::Free);
            let notice = watch
                .observe(Some(&records), &names, &look, &look)
                .notice
                .expect("due");
            assert_eq!(notice.several(), t == 1080);
            if t == 1200 {
                assert_eq!(notice.text(), "curie has had no board for 10 minutes");
            }
            let stopped = watch.finish(notice, Delivery::Failed);
            assert_eq!(
                stopped.as_deref(),
                (t == 1080)
                    .then_some("Board outage: stopped after 5 failed attempts for aurelius3")
            );
        }
    }

    #[test]
    fn boot_read_failure_breaks_waiting_but_does_not_rearm_log_only() {
        let mut watch = BoardWatch::default();
        let records = [agent()];
        let names = BoardNames::default();
        let look = Look(599, NameLock::Free);
        assert_eq!(watch.look(0, NameLock::Free, &records), None);
        assert!(watch.observe(None, &names, &look, &look).notice.is_none());
        assert_eq!(watch.look(600, NameLock::Free, &records), None);
        let look = Look(1200, NameLock::Free);
        let notice = watch
            .observe(Some(&records), &names, &look, &look)
            .notice
            .expect("due");
        assert_eq!(watch.finish(notice, Delivery::Disabled), None);
        assert!(watch.observe(None, &names, &look, &look).notice.is_none());
        assert_eq!(watch.look(1320, NameLock::Free, &records), None);
        assert_eq!(watch.look(1920, NameLock::Free, &records), None);
    }

    #[test]
    fn unreadable_boot_and_lock_log_once_until_readable_again() {
        let mut watch = BoardWatch::default();
        let records = [agent()];
        let unread = NameLock::Unread(hylla_work::queue_holder::HolderUnknown::IdentityChanged);
        let mut scan = |boot: bool, lock| {
            let look = Look(0, lock);
            watch
                .observe(
                    boot.then_some(records.as_slice()),
                    &BoardNames::default(),
                    &look,
                    &look,
                )
                .lines
        };
        for _ in 0..2 {
            assert_eq!(
                scan(false, unread),
                ["Board watch: cannot read the boot id"]
            );
            assert!(scan(false, unread).is_empty());
            assert_eq!(
                scan(true, unread),
                ["Board watch: cannot read the lock for aurelius3"]
            );
            assert!(scan(true, unread).is_empty());
            assert!(scan(true, NameLock::Held).is_empty());
        }
    }

    #[test]
    fn board_watch_waits_ten_minutes_and_reports_only_once() {
        let mut watch = BoardWatch::default();
        let records = [agent()];
        for t in [0, 120, 240, 360, 480, 599] {
            assert_eq!(watch.look(t, NameLock::Free, &records), None);
        }
        assert_eq!(
            watch.look(600, NameLock::Free, &records).as_deref(),
            Some("aurelius3 has had no board for 10 minutes")
        );
        assert_eq!(watch.look(1200, NameLock::Free, &records), None);
    }

    #[test]
    fn a_non_board_name_never_reaches_the_log_or_phone() {
        let mut watch = BoardWatch::default();
        let records = [(agent().0, "/not/a/name".into())];
        assert_eq!(watch.look(0, NameLock::NoLockFile, &records), None);
        assert_eq!(watch.look(600, NameLock::NoLockFile, &records), None);
    }

    #[test]
    fn startup_flap_recovery_and_rearm() {
        let mut watch = BoardWatch::default();
        let records = [agent()];
        let expected = "aurelius3 has had no board for 10 minutes";
        use NameLock::{Free, Held, NoLockFile};
        for (time, lock, message) in [
            (0, NoLockFile, None),
            (5, Held, None),
            (60, Free, None),
            (659, Held, None),
            (660, Free, None),
            (1259, Free, None),
            (1260, Free, Some(expected)),
            (1261, Held, None),
            (1262, Free, None),
            (1863, Free, Some(expected)),
        ] {
            assert_eq!(
                watch.look(time, lock, &records).as_deref(),
                message,
                "at {time}"
            );
        }
    }

    #[test]
    fn ending_or_replacing_a_record_drops_the_wait() {
        let mut watch = BoardWatch::default();
        let mut records = [agent()];
        assert_eq!(watch.look(0, NameLock::Free, &records), None);
        assert_eq!(watch.look(600, NameLock::Free, &[]), None);
        assert_eq!(watch.look(601, NameLock::Free, &records), None);
        records[0].0 = ShortId::parse("bbbbbb").expect("replacement");
        assert_eq!(watch.look(1201, NameLock::Free, &records), None);
    }

    #[test]
    fn grouped_outage_leaves_later_losses_for_their_own_deadline() {
        let mut watch = BoardWatch::default();
        let records = [
            (ShortId::parse("bbbbbb").expect("id"), "ashoka2".into()),
            agent(),
            (ShortId::parse("cccccc").expect("id"), "curie".into()),
        ];
        assert_eq!(watch.look(0, NameLock::NoLockFile, &records[..2]), None);
        assert_eq!(watch.look(120, NameLock::Free, &records), None);
        assert_eq!(
            watch.look(600, NameLock::Free, &records).as_deref(),
            Some("2 agents have had no board for 10 minutes: ashoka2, aurelius3")
        );
        assert_eq!(
            watch.look(720, NameLock::Free, &records).as_deref(),
            Some("curie has had no board for 10 minutes")
        );
    }

    #[test]
    fn unreadable_is_neither_continuous_loss_nor_recovery() {
        let mut watch = BoardWatch::default();
        let records = [agent()];
        let unread = NameLock::Unread(hylla_work::queue_holder::HolderUnknown::IdentityChanged);
        for (time, lock) in [(0, NameLock::Free), (599, unread), (600, NameLock::Free)] {
            assert_eq!(watch.look(time, lock, &records), None);
        }
        assert!(watch.look(1200, NameLock::Free, &records).is_some());
        assert_eq!(watch.look(1300, unread, &records), None);
        assert_eq!(watch.look(1400, NameLock::Free, &records), None);
        assert_eq!(watch.look(2000, NameLock::Free, &records), None);
    }

    #[test]
    fn restart_forgets_both_waiting_and_reported_losses() {
        let records = [agent()];
        let mut watch = BoardWatch::default();
        assert_eq!(watch.look(0, NameLock::NoLockFile, &records), None);
        for start in [600, 1800] {
            watch = BoardWatch::default();
            assert_eq!(watch.look(start, NameLock::NoLockFile, &records), None);
            assert!(
                watch
                    .look(start + 600, NameLock::NoLockFile, &records)
                    .is_some()
            );
        }
    }
}
