//! Turns two cumulative readings of a process, and the samples between them, into what the
//! window cost it; and sums those per role. A reading that failed, or a counter that went
//! backwards (a reused pid), makes the derived fields reasons, never zeros.

use std::collections::BTreeMap;

use super::procstat::{Counters, PACKAGE_IDLE_ONLY, ThreadCpu};
use super::result::{Measured, ProcessReading, RoleTotals, ThreadGroup};

/// A process the window follows.
#[derive(Debug, Clone, PartialEq)]
pub struct Tracked {
    pub role: String,
    pub pid: u32,
    pub path: String,
    pub terminal: Option<u32>,
}

/// The highest RSS and footprint seen in any successful read, and how many reads succeeded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Peak {
    pub resident: Option<u64>,
    pub footprint: Option<u64>,
    pub samples: u32,
}

impl Peak {
    pub fn add(&mut self, c: &Counters) {
        self.resident = Some(self.resident.map_or(c.resident, |r| r.max(c.resident)));
        self.footprint = Some(self.footprint.map_or(c.footprint, |f| f.max(c.footprint)));
        self.samples += 1;
    }
}

fn grew(name: &str, a: u64, b: u64) -> Result<u64, String> {
    b.checked_sub(a).ok_or_else(|| {
        format!("{name} went from {a} to {b}: the pid was likely reused by another process")
    })
}

pub fn process_reading(
    t: &Tracked,
    start: &Result<Counters, String>,
    end: &Result<Counters, String>,
    peak: &Peak,
) -> ProcessReading {
    let both: Result<(&Counters, &Counters), String> = match (start, end) {
        (Ok(a), Ok(b)) => Ok((a, b)),
        (Err(e), _) => Err(format!("unreadable at the window's start: {e}")),
        (_, Err(e)) => Err(format!("unreadable at the window's end: {e}")),
    };
    let seconds = both
        .as_ref()
        .map(|(a, b)| b.at.duration_since(a.at).as_secs_f64())
        .unwrap_or(0.0);
    let d = |name: &str, f: fn(&Counters) -> u64| -> Measured<u64> {
        both.clone()
            .and_then(|(a, b)| grew(name, f(a), f(b)))
            .into()
    };
    let d32 = |f: fn(&Counters) -> u32| -> Measured<u64> {
        both.clone()
            .map(|(a, b)| u64::from(f(b).wrapping_sub(f(a))))
            .into()
    };
    let rate = |m: &Measured<u64>| super::result::per_second(m, seconds);
    let ms = |m: Measured<u64>| m.map(|ns| ns as f64 / 1e6);
    let user = d("user time", |c| c.user_ns);
    let system = d("system time", |c| c.system_ns);
    let cpu_percent = match (&user, &system) {
        (Measured::Value(u), Measured::Value(s)) if seconds > 0.0 => {
            Measured::Value((u + s) as f64 / 1e9 / seconds * 100.0)
        }
        (Measured::Unavailable(w), _) | (_, Measured::Unavailable(w)) => {
            Measured::Unavailable(w.clone())
        }
        _ => Measured::unavailable("the two reads were taken at the same instant"),
    };
    let children = match (
        d("reaped children's user time", |c| c.child_user_ns),
        d("reaped children's system time", |c| c.child_system_ns),
    ) {
        (Measured::Value(u), Measured::Value(s)) => Measured::Value((u + s) as f64 / 1e6),
        (Measured::Unavailable(w), _) | (_, Measured::Unavailable(w)) => Measured::Unavailable(w),
    };
    let package_idle = |m: Measured<u64>| match m {
        Measured::Value(n) => Measured::unavailable(format!(
            "{PACKAGE_IDLE_ONLY}; the kernel's count in this window was {n}"
        )),
        failed => failed,
    };
    let idle = package_idle(d("idle wakeups", |c| c.idle_wakeups));
    let interrupt = d("interrupt wakeups", |c| c.interrupt_wakeups);
    let csw = d32(|c| c.context_switches);
    let end_value = |f: fn(&Counters) -> u64| -> Measured<u64> {
        end.as_ref()
            .map(f)
            .map_err(|e| format!("unreadable at the window's end: {e}"))
            .into()
    };
    let none_read = || {
        Measured::unavailable(format!(
            "no read of pid {} succeeded during the window",
            t.pid
        ))
    };
    ProcessReading {
        role: t.role.clone(),
        pid: t.pid,
        path: t.path.clone(),
        terminal: t.terminal,
        cpu_user_ms: ms(user),
        cpu_system_ms: ms(system),
        cpu_percent,
        reaped_children_cpu_ms: children,
        idle_wakeups_per_s: rate(&idle),
        idle_wakeups: idle,
        interrupt_wakeups_per_s: rate(&interrupt),
        interrupt_wakeups: interrupt,
        context_switches_per_s: rate(&csw),
        context_switches: csw,
        mach_messages_sent: d32(|c| c.messages_sent),
        mach_messages_received: d32(|c| c.messages_received),
        unix_syscalls: d32(|c| c.unix_syscalls),
        threads_end: end_value(|c| u64::from(c.threads)).map(|n| n as u32),
        resident_bytes_end: end_value(|c| c.resident),
        resident_bytes_max: peak.resident.map_or_else(none_read, Measured::Value),
        footprint_bytes_max: peak.footprint.map_or_else(none_read, Measured::Value),
        samples: peak.samples,
        threads_by_name: threads_by_name(start, end),
    }
}

fn threads_by_name(
    start: &Result<Counters, String>,
    end: &Result<Counters, String>,
) -> Measured<BTreeMap<String, ThreadGroup>> {
    let list = |r: &Result<Counters, String>, at: &str| -> Result<ThreadCpu, String> {
        match r {
            Err(e) => Err(format!("unreadable at the window's {at}: {e}")),
            Ok(c) => match &c.thread_cpu {
                None => Err(format!("threads were not read at the window's {at}")),
                Some(Err(e)) => Err(format!("threads unreadable at the window's {at}: {e}")),
                Some(Ok(v)) => Ok(v.clone()),
            },
        }
    };
    let (a, b) = match (list(start, "start"), list(end, "end")) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return Measured::Unavailable(e),
    };
    let before: BTreeMap<u64, u64> = a.into_iter().map(|(id, _, ns)| (id, ns)).collect();
    let mut groups: BTreeMap<String, ThreadGroup> = BTreeMap::new();
    for (id, name, ns) in b {
        // A thread born in the window spent all its time in it.
        let spent = ns.saturating_sub(before.get(&id).copied().unwrap_or(0));
        let key = if name.is_empty() {
            "(unnamed)".to_owned()
        } else {
            name
        };
        let g = groups.entry(key).or_insert(ThreadGroup {
            threads: 0,
            cpu_ms: 0.0,
        });
        g.threads += 1;
        g.cpu_ms += spent as f64 / 1e6;
    }
    Measured::Value(groups)
}

fn sum_f64<'a>(items: impl Iterator<Item = (u32, &'a Measured<f64>)>, what: &str) -> Measured<f64> {
    let mut total = 0.0;
    let mut missing = Vec::new();
    for (pid, m) in items {
        match m {
            Measured::Value(v) => total += v,
            Measured::Unavailable(why) => missing.push(format!("pid {pid}: {why}")),
        }
    }
    if missing.is_empty() {
        Measured::Value(total)
    } else {
        Measured::unavailable(format!("{what} of {}", missing.join("; ")))
    }
}

/// Every process's reading, summed by role. A sum missing any of its processes is a reason.
pub fn role_totals(readings: &[ProcessReading]) -> BTreeMap<String, RoleTotals> {
    let mut roles: BTreeMap<String, Vec<&ProcessReading>> = BTreeMap::new();
    for r in readings {
        roles.entry(r.role.clone()).or_default().push(r);
    }
    roles
        .into_iter()
        .map(|(role, rs)| {
            let cpu: Vec<(u32, Measured<f64>)> = rs
                .iter()
                .map(|r| {
                    let m = match (&r.cpu_user_ms, &r.cpu_system_ms) {
                        (Measured::Value(u), Measured::Value(s)) => Measured::Value(u + s),
                        (Measured::Unavailable(w), _) | (_, Measured::Unavailable(w)) => {
                            Measured::Unavailable(w.clone())
                        }
                    };
                    (r.pid, m)
                })
                .collect();
            let footprints: Vec<(u32, Measured<f64>)> = rs
                .iter()
                .map(|r| (r.pid, r.footprint_bytes_max.clone().map(|v| v as f64)))
                .collect();
            let footprint = sum_f64(footprints.iter().map(|(p, m)| (*p, m)), "footprint");
            let totals = RoleTotals {
                processes: rs.len() as u32,
                cpu_ms: sum_f64(cpu.iter().map(|(p, m)| (*p, m)), "cpu"),
                cpu_percent: sum_f64(rs.iter().map(|r| (r.pid, &r.cpu_percent)), "cpu percent"),
                idle_wakeups_per_s: Measured::unavailable(PACKAGE_IDLE_ONLY),
                interrupt_wakeups_per_s: sum_f64(
                    rs.iter().map(|r| (r.pid, &r.interrupt_wakeups_per_s)),
                    "interrupt wakeups",
                ),
                context_switches_per_s: sum_f64(
                    rs.iter().map(|r| (r.pid, &r.context_switches_per_s)),
                    "context switches",
                ),
                footprint_bytes_max_sum: footprint.map(|f| f as u64),
            };
            (role, totals)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn counters(at: Instant, scale: u64) -> Counters {
        Counters {
            at,
            user_ns: 100_000_000 * scale,
            system_ns: 50_000_000 * scale,
            child_user_ns: 10_000_000 * scale,
            child_system_ns: 5_000_000 * scale,
            idle_wakeups: 40 * scale,
            interrupt_wakeups: 60 * scale,
            resident: 1000 * scale,
            footprint: 2000 * scale,
            context_switches: (u32::MAX - 5).wrapping_add(10 * scale as u32),
            messages_sent: 3 * scale as u32,
            messages_received: 4 * scale as u32,
            unix_syscalls: 5 * scale as u32,
            threads: 7,
            thread_cpu: Some(Ok(vec![
                (1, String::new(), 1_000_000 * scale),
                (2, "hylla-pty-flusher".into(), 2_000_000 * scale),
                (3, "hylla-pty-flusher".into(), 3_000_000 * scale),
            ])),
        }
    }

    fn tracked() -> Tracked {
        Tracked {
            role: "app".into(),
            pid: 42,
            path: "/x/app".into(),
            terminal: None,
        }
    }

    #[test]
    fn two_reads_two_seconds_apart_give_costs_and_rates() {
        let t0 = Instant::now();
        let a = counters(t0, 1);
        let b = counters(t0 + Duration::from_secs(2), 3);
        let mut peak = Peak::default();
        peak.add(&a);
        peak.add(&b);
        let r = process_reading(&tracked(), &Ok(a), &Ok(b), &peak);
        assert_eq!(r.cpu_user_ms, Measured::Value(200.0));
        assert_eq!(r.cpu_system_ms, Measured::Value(100.0));
        assert_eq!(r.cpu_percent, Measured::Value(15.0));
        assert_eq!(r.reaped_children_cpu_ms, Measured::Value(30.0));
        assert_eq!(r.interrupt_wakeups, Measured::Value(120));
        assert_eq!(r.interrupt_wakeups_per_s, Measured::Value(60.0));
        // The task's 32-bit counter wrapped between the reads.
        assert_eq!(r.context_switches, Measured::Value(20));
        assert_eq!(r.resident_bytes_max, Measured::Value(3000));
        assert_eq!(r.footprint_bytes_max, Measured::Value(6000));
        assert_eq!(r.samples, 2);
        let groups = r.threads_by_name.value().unwrap();
        assert_eq!(
            groups["hylla-pty-flusher"],
            ThreadGroup {
                threads: 2,
                cpu_ms: 10.0
            }
        );
        assert_eq!(groups["(unnamed)"].threads, 1);
    }

    #[test]
    fn a_failed_read_makes_every_derived_field_a_reason_never_zero() {
        let t0 = Instant::now();
        let r = process_reading(
            &tracked(),
            &Ok(counters(t0, 1)),
            &Err("proc_pid_rusage for pid 42: No such process".into()),
            &Peak::default(),
        );
        for m in [&r.cpu_user_ms, &r.cpu_percent, &r.interrupt_wakeups_per_s] {
            assert!(
                matches!(m, Measured::Unavailable(w) if w.contains("No such process")),
                "{m:?}"
            );
        }
        assert!(matches!(&r.context_switches, Measured::Unavailable(_)));
        assert!(matches!(&r.threads_end, Measured::Unavailable(_)));
        assert!(matches!(&r.resident_bytes_max, Measured::Unavailable(w) if w.contains("pid 42")));
        assert!(matches!(&r.threads_by_name, Measured::Unavailable(_)));
    }

    #[test]
    fn reads_at_one_instant_give_no_rate_rather_than_a_division_by_zero() {
        let t0 = Instant::now();
        let r = process_reading(
            &tracked(),
            &Ok(counters(t0, 1)),
            &Ok(counters(t0, 3)),
            &Peak::default(),
        );
        assert!(
            matches!(&r.cpu_percent, Measured::Unavailable(w) if w.contains("same instant")),
            "{:?}",
            r.cpu_percent
        );
        assert!(
            matches!(&r.interrupt_wakeups_per_s, Measured::Unavailable(w) if w.contains("0 s"))
        );
        assert_eq!(r.interrupt_wakeups, Measured::Value(120));
    }

    /// The package-idle count follows the host's load, so it is never a process's figure: the
    /// kernel's count is kept inside the reason, for the process and for its role.
    #[test]
    fn package_idle_wakeups_are_a_reason_that_keeps_the_kernels_count() {
        let t0 = Instant::now();
        let r = process_reading(
            &tracked(),
            &Ok(counters(t0, 1)),
            &Ok(counters(t0 + Duration::from_secs(2), 3)),
            &Peak::default(),
        );
        for m in [
            r.idle_wakeups.clone().map(|n| n as f64),
            r.idle_wakeups_per_s.clone(),
        ] {
            assert!(
                matches!(&m, Measured::Unavailable(w)
                    if w.starts_with(PACKAGE_IDLE_ONLY) && w.contains("was 80")),
                "{m:?}"
            );
        }
        let totals = role_totals(std::slice::from_ref(&r));
        assert_eq!(
            totals["app"].idle_wakeups_per_s,
            Measured::unavailable(PACKAGE_IDLE_ONLY)
        );
        assert_eq!(totals["app"].interrupt_wakeups_per_s, Measured::Value(60.0));
    }

    #[test]
    fn a_counter_that_went_backwards_is_a_reused_pid_not_a_reading() {
        let t0 = Instant::now();
        let r = process_reading(
            &tracked(),
            &Ok(counters(t0, 3)),
            &Ok(counters(t0 + Duration::from_secs(1), 1)),
            &Peak::default(),
        );
        assert!(matches!(&r.cpu_user_ms, Measured::Unavailable(w) if w.contains("reused")));
    }

    #[test]
    fn a_role_total_missing_a_process_says_which() {
        let t0 = Instant::now();
        let ok = process_reading(
            &tracked(),
            &Ok(counters(t0, 1)),
            &Ok(counters(t0 + Duration::from_secs(1), 2)),
            &Peak::default(),
        );
        let gone = process_reading(
            &Tracked {
                pid: 43,
                ..tracked()
            },
            &Ok(counters(t0, 1)),
            &Err("gone".into()),
            &Peak::default(),
        );
        let totals = role_totals(std::slice::from_ref(&ok));
        assert_eq!(totals["app"].cpu_ms, Measured::Value(150.0));
        assert_eq!(totals["app"].processes, 1);
        let totals = role_totals(&[ok, gone]);
        assert!(matches!(&totals["app"].cpu_ms, Measured::Unavailable(w) if w.contains("pid 43")));
    }

    /// The kernel's own answer for a process that is gone, through the whole reading.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_process_that_ended_reads_as_reasons() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .spawn()
            .unwrap();
        let pid = child.id();
        let start = super::super::procstat::read(pid, true);
        assert!(start.is_ok(), "{start:?}");
        child.kill().unwrap();
        child.wait().unwrap();
        let end = super::super::procstat::read(pid, true);
        let r = process_reading(
            &Tracked { pid, ..tracked() },
            &start,
            &end,
            &Peak::default(),
        );
        assert!(
            matches!(&r.interrupt_wakeups, Measured::Unavailable(w) if w.contains(&pid.to_string())),
            "{:?}",
            r.interrupt_wakeups
        );
        assert!(r.cpu_percent.value().is_none());
    }
}
