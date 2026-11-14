//! Wall times for a `ci-job` run: each job's, each step's and the whole run's, so its summary
//! shows where the time went and a live log names each step as it ends.

use std::time::{Duration, Instant};

/// How many steps the summary's slowest list names.
const SLOWEST: usize = 8;

/// One step's wall time inside its job.
pub struct StepTime {
    pub job: String,
    pub label: String,
    pub took: Duration,
}

/// The times a run measured; a job that ran nothing in this run has no entry.
#[derive(Default)]
pub struct Times {
    pub jobs: Vec<(&'static str, Duration)>,
    pub steps: Vec<StepTime>,
    pub total: Duration,
}

impl Times {
    pub fn job(&self, name: &str) -> Option<Duration> {
        self.jobs.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
    }

    /// The lines after the job list: the run's total, then its slowest steps.
    pub fn tail(&self) -> Vec<String> {
        let mut lines = vec![format!("total wall time: {}", duration(self.total))];
        let slow = slowest(&self.steps, SLOWEST);
        if !slow.is_empty() {
            lines.push("slowest steps:".to_owned());
        }
        lines.extend(
            slow.iter()
                .map(|s| format!("  {:>8}  {} › {}", duration(s.took), s.job, s.label)),
        );
        lines
    }
}

/// Runs `step`, prints the line a live log follows and records its time in `took`.
pub fn timed<T>(took: &mut Vec<StepTime>, job: &str, label: &str, step: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = step();
    let elapsed = start.elapsed();
    println!("step done: {job} › {label} in {}", duration(elapsed));
    took.push(StepTime {
        job: job.to_owned(),
        label: label.to_owned(),
        took: elapsed,
    });
    out
}

/// A short human time: `3.6s` under a minute, `12m 04s` under an hour, else `1h 02m`. Tenths
/// are cut, never rounded, so `59.96s` stays `59.9s` and never reads as a minute.
pub fn duration(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..60 => format!("{secs}.{}s", d.subsec_millis() / 100),
        60..3600 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

/// The `n` longest steps, longest first; equal times keep run order.
pub fn slowest(steps: &[StepTime], n: usize) -> Vec<&StepTime> {
    let mut by: Vec<&StepTime> = steps.iter().collect();
    by.sort_by_key(|s| std::cmp::Reverse(s.took));
    by.truncate(n);
    by
}

/// One summary line: the verdict word first, as readers grep it, then the time column, the
/// job and the reason, if any.
pub fn job_line(word: &str, time: &str, name: &str, why: Option<&str>) -> String {
    let line = format!("  {word:<12}  {time:>8}  {name}");
    match why {
        Some(why) => format!("{line} — {why}"),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(job: &str, label: &str, secs: u64) -> StepTime {
        StepTime {
            job: job.to_owned(),
            label: label.to_owned(),
            took: Duration::from_secs(secs),
        }
    }

    #[test]
    fn durations_read_in_the_largest_useful_unit() {
        let ms = Duration::from_millis;
        assert_eq!(duration(ms(0)), "0.0s");
        assert_eq!(duration(ms(3_600)), "3.6s");
        assert_eq!(duration(ms(59_999)), "59.9s");
        assert_eq!(duration(ms(60_000)), "1m 00s");
        assert_eq!(duration(ms(107_000)), "1m 47s");
        assert_eq!(duration(ms(724_500)), "12m 04s");
        assert_eq!(duration(ms(3_720_000)), "1h 02m");
    }

    #[test]
    fn slowest_steps_are_longest_first_capped_and_ties_keep_run_order() {
        let steps = [
            step("lint", "clippy", 30),
            step("test", "nextest", 600),
            step("lint", "fmt", 30),
            step("test", "doc", 5),
        ];
        let got: Vec<_> = slowest(&steps, 3)
            .iter()
            .map(|s| s.label.as_str())
            .collect();
        assert_eq!(got, ["nextest", "clippy", "fmt"]);
        assert!(slowest(&[], 8).is_empty());
    }

    #[test]
    fn the_tail_names_the_total_then_the_slowest_steps() {
        let times = Times {
            steps: vec![step("lint", "fmt", 4), step("test", "nextest", 724)],
            total: Duration::from_secs(2100),
            ..Times::default()
        };
        assert_eq!(
            times.tail(),
            [
                "total wall time: 35m 00s",
                "slowest steps:",
                "   12m 04s  test › nextest",
                "      4.0s  lint › fmt",
            ]
        );
        assert_eq!(Times::default().tail(), ["total wall time: 0.0s"]);
    }
}
