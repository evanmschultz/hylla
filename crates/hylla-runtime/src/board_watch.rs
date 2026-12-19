//! The daemon's watch for living terminals that have lost the board.

use std::collections::BTreeMap;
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
pub struct Outage(Vec<String>);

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
                self.0.join(", ")
            )
        } else {
            format!("{} has had no board for 10 minutes", self.0[0])
        }
    }
}

#[derive(Clone, Copy)]
enum Loss {
    Waiting(Duration),
    Reported,
}

/// Only held in memory. A daemon restart starts the ten minutes again at its first look.
#[derive(Default)]
pub struct BoardWatch(BTreeMap<ShortId, Loss>);

impl BoardWatch {
    /// Observe every spelling without taking any lock. `origin` stays fixed for this watch.
    pub fn check(
        &mut self,
        records: &[(ShortId, String)],
        names: &BoardNames,
        dir: &Path,
        origin: &Instant,
    ) -> Option<Outage> {
        self.observe(records, names, dir, origin)
    }

    fn observe(
        &mut self,
        records: &[(ShortId, String)],
        names: &BoardNames,
        probe: &(impl Probe + ?Sized),
        clock: &impl Clock,
    ) -> Option<Outage> {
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

    fn advance(
        &self,
        readings: Vec<(&ShortId, &str, NameLock)>,
        now: Duration,
    ) -> (Self, Option<Outage>) {
        let mut next = Self::default();
        let mut due = Vec::new();
        for (id, name, lock) in readings {
            let previous = self.0.get(id).copied();
            // No file also means no holder (a first serve may never have connected).
            // An unreadable lock cannot prove either continued loss or recovery.
            let loss = match (lock, previous) {
                (NameLock::Held, _) => continue,
                (_, Some(Loss::Reported)) => Loss::Reported,
                (NameLock::Unread(_), _) => continue,
                (_, Some(Loss::Waiting(start)))
                    if now.saturating_sub(start) >= Duration::from_secs(600) =>
                {
                    due.push(name.to_owned());
                    Loss::Reported
                }
                (_, waiting) => waiting.unwrap_or(Loss::Waiting(now)),
            };
            next.0.insert(id.clone(), loss);
        }
        (next, (!due.is_empty()).then_some(Outage(due)))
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
            self.observe(records, &BoardNames::default(), &look, &look)
                .map(|notice| notice.text())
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
