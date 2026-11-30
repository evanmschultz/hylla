//! One JSON line per `ci-job` job, appended to the main checkout's
//! `.hylla/logs/gate/<UTC date>.jsonl`, so round times are kept to rank a fix and prove it
//! helped.
//!
//! The main checkout is the folder that holds git's common `.git` folder, the one the gate's
//! stamps live in ([`crate::gate_stamp::main_checkout`]). A line that cannot be written is one warning on
//! stderr and never changes a job's verdict. Each line is one `write` call on a file opened in
//! append mode, so runs at once never tear a line. `.gitignore` ignores `/.hylla/*`, so the log
//! is never committed.
//!
//! The run service passes a job no run id: a job's environment is the service's `BASE_ENV` and
//! `OPERATOR_ENV` keys (`heavy_queue/request.rs`), the config's `env` and `HEAVY_JOB_MARKER`
//! (`heavy_queue/request.rs`, `JobEnv`; called in `heavy_queue/operator_job.rs`). So a round's id is its head, its start in Unix
//! seconds and the process id.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;

/// The log folder, relative to the main checkout.
pub const LOG_DIR: &str = ".hylla/logs/gate";

/// The longest reason a line keeps, in characters.
const WHY_CAP: usize = 400;

/// One `ci-job` run's facts, read once at its start.
#[derive(Debug)]
pub struct Round {
    dir: PathBuf,
    id: String,
    started: u64,
    mode: String,
    checkout: PathBuf,
    gate: bool,
    head: Option<String>,
    /// Whether the checkout held only what HEAD holds; `None` when git could not tell.
    clean: Option<bool>,
}

/// One job's outcome, in the log's words.
#[derive(Debug)]
pub struct JobLine<'a> {
    pub job: &'a str,
    /// `pass`, `fail`, `reused`, `skip`, `not-selected` or `not-run`.
    pub result: &'static str,
    /// True for a pass and a reused pass.
    pub pass: bool,
    /// Wall seconds; `None` for a job this run did not execute.
    pub secs: Option<f64>,
    /// Each test that passed only after it timed out and passed alone twice.
    pub rerun_tests: Vec<String>,
    pub why: Option<&'a str>,
}

impl Round {
    /// The round of a `ci-job` run of `mode` in `root`, or `None` after one warning when its
    /// main checkout cannot be found.
    pub fn open(root: &Path, mode: &str) -> Option<Self> {
        // A unit test never writes into the real main checkout.
        if cfg!(test) && !root.starts_with(std::env::temp_dir()) {
            return None;
        }
        match Self::read(root, mode) {
            Ok(round) => Some(round),
            Err(e) => {
                eprintln!("warning: gate log: this run is not logged: {e:#}");
                None
            }
        }
    }

    fn read(root: &Path, mode: &str) -> Result<Self> {
        let main = crate::gate_stamp::main_checkout(root)?;
        let started = now_secs();
        let head = crate::ci_job::git(root, &["rev-parse", "HEAD"])
            .ok()
            .flatten();
        let clean = crate::gate_stamp::clean_tree(root)
            .ok()
            .map(|tree| tree.is_ok());
        let id = format!(
            "{}-{started}-{}",
            head.as_deref().unwrap_or("no-head"),
            std::process::id()
        );
        Ok(Self {
            dir: main.join(LOG_DIR),
            id,
            started,
            mode: mode.to_owned(),
            checkout: root.to_owned(),
            gate: crate::gate_checkout::is_gate(root),
            head,
            clean,
        })
    }

    /// The line for `job`, written at `at` Unix seconds.
    fn line(&self, at: u64, job: &JobLine<'_>) -> serde_json::Value {
        serde_json::json!({
            "schema": 1,
            "at": rfc3339(at),
            "round": self.id,
            "started": rfc3339(self.started),
            "mode": self.mode,
            "checkout": self.checkout,
            "gate": self.gate,
            "head": self.head,
            "clean": self.clean,
            "job": job.job,
            "result": job.result,
            "pass": job.pass,
            "secs": job.secs.map(|s| (s * 10.0).round() / 10.0),
            "rerun": !job.rerun_tests.is_empty(),
            "rerun_tests": job.rerun_tests,
            "why": job.why.map(first_line),
        })
    }

    /// Appends `job`'s line. A failure is one warning; nothing else changes.
    pub fn job(&self, job: &JobLine<'_>) {
        let at = now_secs();
        let mut text = self.line(at, job).to_string().into_bytes();
        text.push(b'\n');
        if let Err(why) = append_line(&self.dir, &day_file(at), &text) {
            eprintln!("warning: gate log: {} not logged: {why}", job.job);
        }
    }
}

/// Writes `line` to `dir/file` with one `write` call in append mode. A short write is an error.
fn append_line(dir: &Path, file: &str, line: &[u8]) -> std::result::Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("make {}: {e}", dir.display()))?;
    let path = dir.join(file);
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let n = f
        .write(line)
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    if n != line.len() {
        return Err(format!(
            "short write to {}: {n} of {} bytes",
            path.display(),
            line.len()
        ));
    }
    Ok(())
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(WHY_CAP)
        .collect()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The day file for `secs`: `YYYY-MM-DD.jsonl`, by UTC date.
fn day_file(secs: u64) -> String {
    let (y, m, d) = crate::gate_stamp::civil(secs);
    format!("{y:04}-{m:02}-{d:02}.jsonl")
}

/// `secs` since the Unix epoch as `YYYY-MM-DDTHH:MM:SSZ`.
fn rfc3339(secs: u64) -> String {
    let (y, m, d) = crate::gate_stamp::civil(secs);
    let rem = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A round whose log folder is `dir`.
    pub(crate) fn round_in(dir: &Path) -> Round {
        Round {
            dir: dir.to_owned(),
            id: "abc-100-7".to_owned(),
            started: 100,
            mode: "changed".to_owned(),
            checkout: PathBuf::from("/lane"),
            gate: false,
            head: Some("abc".to_owned()),
            clean: Some(true),
        }
    }

    #[test]
    fn round_line_fields() {
        let round = round_in(Path::new("/unused"));
        let pass = round.line(
            1_709_164_861,
            &JobLine {
                job: "lint",
                result: "pass",
                pass: true,
                secs: Some(12.345),
                rerun_tests: Vec::new(),
                why: None,
            },
        );
        assert_eq!(
            pass,
            serde_json::json!({
                "schema": 1, "at": "2024-02-29T00:01:01Z", "round": "abc-100-7",
                "started": "1970-01-01T00:01:40Z", "mode": "changed", "checkout": "/lane",
                "gate": false, "head": "abc", "clean": true, "job": "lint", "result": "pass",
                "pass": true, "secs": 12.3, "rerun": false, "rerun_tests": [], "why": null,
            })
        );
        let long = format!("boom\n{}", "x".repeat(10));
        let fail = round.line(
            0,
            &JobLine {
                job: "test",
                result: "fail",
                pass: false,
                secs: Some(1.0),
                rerun_tests: Vec::new(),
                why: Some(&long),
            },
        );
        assert_eq!(fail["why"], "boom");
        assert_eq!(fail["pass"], false);
        let reused = round.line(
            0,
            &JobLine {
                job: "test",
                result: "reused",
                pass: true,
                secs: None,
                rerun_tests: vec!["a::slow".to_owned()],
                why: Some("passed by run r1"),
            },
        );
        assert_eq!(reused["secs"], serde_json::Value::Null);
        assert_eq!(reused["rerun"], true);
        assert_eq!(reused["rerun_tests"], serde_json::json!(["a::slow"]));
        assert_eq!(first_line(&"y".repeat(1000)).chars().count(), WHY_CAP);
    }

    #[test]
    fn the_day_file_is_the_utc_date() {
        assert_eq!(day_file(0), "1970-01-01.jsonl");
        assert_eq!(day_file(1_709_251_199), "2024-02-29.jsonl");
        assert_eq!(day_file(1_709_251_200), "2024-03-01.jsonl");
    }

    #[test]
    fn an_unwritable_log_warns_and_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("logs");
        std::fs::write(&blocked, "a plain file\n").unwrap();
        let round = round_in(&blocked.join("gate"));
        round.job(&JobLine {
            job: "lint",
            result: "pass",
            pass: true,
            secs: Some(1.0),
            rerun_tests: Vec::new(),
            why: None,
        });
        assert_eq!(std::fs::read_to_string(&blocked).unwrap(), "a plain file\n");
    }

    #[test]
    fn a_round_outside_the_temp_folder_is_never_opened_by_a_test() {
        assert!(Round::open(Path::new(env!("CARGO_MANIFEST_DIR")), "changed").is_none());
    }
}
