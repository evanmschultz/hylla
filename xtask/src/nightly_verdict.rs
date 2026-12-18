//! Hosted nightly results shared by builders and the orch across worktrees.
//! The first poll starts at the latest finish. Later polls compare attempts, not a
//! high-water ID: an older run can finish late or be retried. `check-mine` only
//! reads the list. The explicit command fills in jobs for open reds and prints
//! every new result. Only the orch can say which board card covers a run.
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::Path;

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

trait Source {
    fn now(&self) -> u64;
    fn pages(&self, path: &str) -> Result<Value>;
    fn first_after(&self, green: &str, tested: &str) -> Result<String>;
}

#[derive(Deserialize)]
struct Run {
    id: u64,
    run_attempt: u64,
    head_sha: String,
    head_branch: Option<String>,
    updated_at: String,
    status: String,
    conclusion: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Verdict {
    attempt: u64,
    tested: String,
    finished: u64,
    conclusion: String,
    green: Option<String>,
    card: Option<String>,
    jobs: Option<Vec<String>>,
    reported: bool,
}

impl Verdict {
    fn red(&self) -> bool {
        !matches!(
            self.conclusion.as_str(),
            "success" | "cancelled" | "skipped" | "neutral"
        )
    }
    fn open(&self) -> bool {
        self.red() && self.card.is_none()
    }

    fn load_jobs(&mut self, id: u64, source: &impl Source) -> Result<()> {
        if self.red() && self.jobs.is_none() {
            let pages = source.pages(&format!("runs/{id}/attempts/{}/jobs", self.attempt))?;
            let mut names = Vec::new();
            for page in pages.as_array().context("expected job pages")? {
                for job in page["jobs"].as_array().context("expected jobs")? {
                    if matches!(
                        job["conclusion"].as_str(),
                        Some("failure" | "timed_out" | "action_required" | "startup_failure")
                    ) {
                        names.push(job["name"].as_str().context("missing job name")?.to_owned());
                    }
                }
            }
            self.jobs = Some(names);
        }
        Ok(())
    }

    fn report(&mut self, id: u64, source: &impl Source) -> Result<String> {
        let jobs_error = self.load_jobs(id, source).err();
        let first = match &self.green {
            None => "no known green".to_owned(),
            Some(base) if base == &self.tested => "same commit as last green".to_owned(),
            Some(base) => source.first_after(base, &self.tested)?,
        };
        let mut text = format!(
            "Nightly {id} attempt {} of {}: {}\nTested: {}. First main commit after last green: {first}.",
            self.attempt,
            crate::gate_stamp::utc(self.finished),
            self.conclusion,
            self.tested
        );
        if let Some(names) = &self.jobs {
            let jobs = if names.is_empty() {
                "none named; inspect the run".into()
            } else {
                names.join(", ")
            };
            text.push_str(&format!("\nFailed jobs: {jobs}."));
        }
        if let Some(error) = jobs_error {
            text.push_str(&format!(
                "\nFailed jobs unavailable: {error:#}. Read the run before posting."
            ));
        }
        if let Some(card) = &self.card {
            text.push_str(&format!(" Card: {card}."));
        }
        Ok(text)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    checked: Option<u64>,
    failed: bool,
    // Remember even historical attempts: a rerun may have an old ID.
    seen: BTreeMap<u64, u64>,
    results: BTreeMap<u64, Verdict>,
}

impl State {
    fn notice(&mut self, source: &impl Source) -> String {
        let now = source.now();
        if !self.checked.is_some_and(|at| now >= at && now - at < 1800) {
            self.checked = Some(now);
            self.failed = self.refresh(source).is_err();
        }
        let mut lines = Vec::new();
        if self.failed {
            lines.push(
                "the nightly's verdict could not be read; run cargo xtask nightly-verdict"
                    .to_string(),
            );
        }
        for (id, result) in &self.results {
            if result.open() {
                let age = if now.saturating_sub(result.finished) > 86400 {
                    "OVERDUE: "
                } else {
                    ""
                };
                let date = crate::gate_stamp::utc(result.finished);
                lines.push(format!(
                    "{age}tell your orch: the nightly run {id} of {} is red and has no card",
                    &date[..10]
                ));
            }
        }
        lines.join("\n")
    }

    fn refresh(&mut self, source: &impl Source) -> Result<()> {
        #[derive(Deserialize)]
        struct Page {
            workflow_runs: Vec<Run>,
        }
        let pages: Vec<Page> = serde_json::from_value(source.pages("workflows/nightly.yml/runs")?)?;
        let mut runs = Vec::new();
        for run in pages.into_iter().flat_map(|page| page.workflow_runs) {
            if run.status != "completed" {
                continue;
            }
            let date = run.updated_at.replace('Z', ".000Z");
            let finished = crate::gate_flakes::iso_ms(&date).context("bad completion time")? / 1000;
            let conclusion = run.conclusion.clone().context("missing conclusion")?;
            runs.push((finished, run, conclusion));
        }
        runs.sort_by_key(|(time, r, _)| (*time, r.id, r.run_attempt));
        let newest = runs.last().context("no completed nightly")?.1.id;
        let bootstrap = self.seen.is_empty();
        let mut green = None;
        for (finished, run, conclusion) in runs {
            let id = run.id;
            let seen = self.seen.entry(id).or_default();
            if run.run_attempt > *seen {
                *seen = run.run_attempt;
                if !bootstrap || id == newest {
                    let card = self.results.remove(&id).and_then(|old| old.card);
                    self.results.insert(
                        id,
                        Verdict {
                            attempt: run.run_attempt,
                            tested: run.head_sha.clone(),
                            finished,
                            conclusion: conclusion.clone(),
                            green: green
                                .clone()
                                .filter(|_| run.head_branch.as_deref() == Some("main")),
                            card,
                            jobs: None,
                            reported: false,
                        },
                    );
                }
            }
            if conclusion == "success" && run.head_branch.as_deref() == Some("main") {
                green = Some(run.head_sha);
            }
        }
        Ok(())
    }
}

fn execute(dir: &Path, source: &impl Source, args: &[String]) -> Result<String> {
    fs::create_dir_all(dir)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("nightly-verdict.lock"))?;
    lock.try_lock().context("another nightly reader is busy")?;
    let path = dir.join("nightly-verdict.json");
    let mut state: State = match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
        Err(e) => return Err(e.into()),
    };
    let text = match args {
        [flag] if flag == "--notice" => {
            let before = state.checked;
            let text = state.notice(source);
            if before == state.checked {
                return Ok(text);
            }
            text
        }
        [] => {
            state.refresh(source)?;
            state.checked = Some(source.now());
            state.failed = false;
            let mut reports = Vec::new();
            for (&id, result) in &mut state.results {
                if !result.reported || result.open() {
                    reports.push(result.report(id, source)?);
                    result.reported = true;
                }
            }
            state.results.retain(|_, r| r.red() || r.card.is_some());
            if reports.is_empty() {
                "No new results or open red nights.".into()
            } else {
                reports.join("\n\n")
            }
        }
        [flag, id, key, card]
            if flag == "--carded"
                && key == "--card"
                && !card.is_empty()
                && card
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) =>
        {
            let result = state
                .results
                .get_mut(&id.parse::<u64>()?)
                .context("unknown nightly run")?;
            if !result.red() {
                bail!("not a red night")
            }
            if let Some(old) = &result.card
                && old != card
            {
                bail!("already carded as {old}")
            }
            result.card = Some(card.clone());
            result.reported = true;
            format!("Nightly {id} recorded on card {card}")
        }
        _ => bail!("usage: cargo xtask nightly-verdict [--carded <run id> --card <card id>]"),
    };
    let tmp = path.with_extension("new");
    fs::write(&tmp, serde_json::to_vec(&state)?)?;
    fs::rename(tmp, path)?;
    Ok(text)
}

pub fn notice(root: &Path) {
    match crate::gate_stamp::main_checkout(root).and_then(|main| {
        execute(
            &main.join(".hylla/logs"),
            &Github(root),
            &["--notice".into()],
        )
    }) {
        Ok(text) if !text.is_empty() => eprintln!("{text}"),
        Ok(_) => (),
        Err(e) => eprintln!("the nightly's verdict could not be read: {e:#}"),
    }
}

struct Github<'a>(&'a Path);

impl Source for Github<'_> {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    }
    fn pages(&self, path: &str) -> Result<Value> {
        let mut child = Command::new("gh")
            .current_dir(self.0)
            .args([
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/actions/{path}?per_page=100"),
            ])
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdout = child.stdout.take().context("gh output missing")?;
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = send.send(stdout.read_to_end(&mut bytes).map(|_| bytes));
        });
        // Bound the child itself, not just its stdout: it can close the pipe before exiting.
        let deadline = Instant::now() + Duration::from_secs(3);
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                bail!("gh api {path} timed out")
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if !status.success() {
            bail!("gh api {path} failed; check access")
        }
        let bytes = recv.recv_timeout(deadline.saturating_duration_since(Instant::now()))??;
        Ok(serde_json::from_slice(&bytes)?)
    }
    fn first_after(&self, green: &str, tested: &str) -> Result<String> {
        for sha in [green, tested] {
            if sha.len() != 40 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
                bail!("bad commit id")
            }
        }
        let history = crate::ci_job::git(
            self.0,
            &["rev-list", "--first-parent", tested, &format!("^{green}")],
        )?;
        if let Some(first) = history.as_deref().and_then(|s| s.lines().last())
            && crate::ci_job::git(self.0, &["rev-parse", &format!("{first}^1")])?.as_deref()
                == Some(green)
        {
            return Ok(first.into());
        }
        Ok(format!(
            "unavailable (check local main history from {green})"
        ))
    }
}

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let dir = crate::gate_stamp::main_checkout(root)?.join(".hylla/logs");
    println!("{}", execute(&dir, &Github(root), args)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fixture {
        now: u64,
        runs: Value,
    }
    impl Source for Fixture {
        fn now(&self) -> u64 {
            self.now
        }
        fn pages(&self, path: &str) -> Result<Value> {
            if self.runs.is_null() {
                bail!("offline")
            }
            match path {
                "workflows/nightly.yml/runs" => Ok(json!([{"workflow_runs": self.runs}])),
                "runs/50278374254/attempts/1/jobs" => Ok(json!([
                    {"jobs":[{"name":"docs","conclusion":"success"},{"name":"real app","conclusion":"failure"}]},
                    {"jobs":[{"name":"browser 1/6","conclusion":"failure"}]}
                ])),
                _ => bail!("unknown {path}"),
            }
        }
        fn first_after(&self, green: &str, tested: &str) -> Result<String> {
            match (green, tested) {
                ("abc", "05e6aa263380") => Ok("def".into()),
                _ => bail!("no such history"),
            }
        }
    }
    fn red() -> Value {
        json!({"id":50278374254_u64,"run_attempt":1,"head_sha":"05e6aa263380","head_branch":"main",
            "status":"completed","updated_at":"2026-12-18T11:00:00Z","conclusion":"failure"})
    }
    #[test]
    fn a_red_report_is_ready_to_post_and_stays_open_until_carded() {
        let dir = tempfile::tempdir().unwrap();
        let mut source = Fixture {
            now: 1797591600,
            runs: json!([red()]),
        };
        let report = execute(dir.path(), &source, &[]).unwrap();
        for text in [
            "50278374254",
            "05e6aa263380",
            "real app, browser 1/6",
            "no known green",
        ] {
            assert!(report.contains(text), "{text} missing: {report}");
        }
        assert!(!report.contains("docs"));
        source.runs = Value::Null;
        let mark = ["--carded", "50278374254", "--card", "card-18"].map(String::from);
        assert!(
            execute(dir.path(), &source, &mark)
                .unwrap()
                .contains("card-18")
        );
    }

    fn notice(dir: &Path, source: &Fixture) -> String {
        execute(dir, source, &["--notice".into()]).unwrap()
    }
    #[test]
    fn notice_is_shared_throttled_and_survives_a_later_green_and_an_outage() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let mut source = Fixture {
            now: 1797591600,
            runs: json!([red()]),
        };
        let line = notice(dir, &source);
        assert!(
            line.contains(
                "tell your orch: the nightly run 50278374254 of 2026-12-18 is red and has no card"
            ),
            "{line}"
        );
        source.runs = Value::Null;
        source.now += 1799;
        assert_eq!(notice(dir, &source), line);
        source.now += 1;
        let error = notice(dir, &source);
        assert!(error.contains("could not be read") && error.contains("50278374254"));
        let mut green = red();
        green["id"] = json!(99);
        green["conclusion"] = json!("success");
        green["updated_at"] = json!("2026-12-19T11:00:00Z");
        source.runs = json!([green, red()]);
        assert_eq!(notice(dir, &source), error);
        source.now += 86400;
        let overdue = notice(dir, &source);
        assert!(
            overdue.contains("OVERDUE")
                && overdue.contains("50278374254")
                && !overdue.contains("could not")
        );
        let mark = ["--carded", "50278374254", "--card", "card-18"].map(String::from);
        execute(dir, &source, &mark).unwrap();
        assert_eq!(notice(dir, &source), "");
    }
    #[test]
    fn late_finish_and_retry_are_reported_once_with_the_previous_main_green() {
        let dir = tempfile::tempdir().unwrap();
        let mut green = red();
        green["id"] = json!(1);
        green["conclusion"] = json!("success");
        green["updated_at"] = json!("2026-12-17T11:00:00Z");
        green["head_sha"] = json!("abc");
        let mut pending = red();
        pending["status"] = json!("in_progress");
        pending["conclusion"] = Value::Null;
        let mut source = Fixture {
            now: 1797591600,
            runs: json!([pending, green]),
        };
        assert!(notice(dir.path(), &source).is_empty());
        source.runs = json!([red(), green]);
        let report = execute(dir.path(), &source, &[]).unwrap();
        assert!(
            report.contains("First main commit after last green: def"),
            "{report}"
        );
        let mut retry = red();
        retry["run_attempt"] = json!(2);
        retry["conclusion"] = json!("success");
        source.runs = json!([retry, green]);
        let report = execute(dir.path(), &source, &[]).unwrap();
        assert!(report.contains("50278374254 attempt 2") && !report.contains("failure"));
        assert_eq!(report.matches("50278374254").count(), 1);
        assert!(notice(dir.path(), &source).is_empty());
        assert!(
            !report.contains("Nightly 1 attempt"),
            "old greens should not be reprinted: {report}"
        );
    }
    #[test]
    fn a_missing_job_list_does_not_hide_another_night_or_lose_the_red() {
        let dir = tempfile::tempdir().unwrap();
        let mut source = Fixture {
            now: 1797591600,
            runs: json!([red()]),
        };
        notice(dir.path(), &source);
        let mut other = red();
        other["id"] = json!(88);
        other["updated_at"] = json!("2026-12-18T12:00:00Z");
        source.runs = json!([other, red()]);
        let report = execute(dir.path(), &source, &[]).unwrap();
        assert!(
            report.contains("jobs unavailable") && report.contains("real app"),
            "{report}"
        );
        let lines = notice(dir.path(), &source);
        assert_eq!(lines.lines().count(), 2);
        for args in [
            ["--carded", "88", "--card", ""],
            ["--carded", "88", "--card", "two words"],
            ["--carded", "999", "--card", "abc"],
        ] {
            assert!(execute(dir.path(), &source, &args.map(String::from)).is_err());
        }
        assert_eq!(notice(dir.path(), &source), lines);
    }
}
