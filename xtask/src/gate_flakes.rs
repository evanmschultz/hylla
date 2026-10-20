//! The gate's load-flake rule (DL-600 items 2-3): a test that failed only by running out of time
//! is re-run alone, by its exact id, twice, and counts only when both re-runs pass. Any other
//! failure is real and is never re-run. The failed tests come from the tool's own JSON report,
//! never from its console text, because console wording is not a contract and a report is.
//!
//! `cargo xtask gate-flakes <vitest-app|vitest-mobile|e2e> --run <dir> --keep-in <dir> [-- <args>]`
//! runs one §2.1 recipe step this way. Each confirmed flake goes in `<run>/ledger.tsv`, which
//! `gate-flakes note --run <dir>` turns into the verdict's suffix and `gate-plan --record --flakes`
//! writes into the stamp, so `land.py pr` can name every flake in the pull request.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::ci_job;

/// The ledger of confirmed flakes inside a run dir: suite, id and kept evidence, tab-separated.
pub const LEDGER: &str = "ledger.tsv";

/// The recipe steps the rule covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    VitestApp,
    VitestMobile,
    E2e,
}

impl Suite {
    pub const ALL: [Suite; 3] = [Suite::VitestApp, Suite::VitestMobile, Suite::E2e];

    pub fn name(self) -> &'static str {
        match self {
            Suite::VitestApp => "vitest-app",
            Suite::VitestMobile => "vitest-mobile",
            Suite::E2e => "e2e",
        }
    }

    fn parse(s: &str) -> Option<Suite> {
        Suite::ALL.into_iter().find(|x| x.name() == s)
    }

    /// The package directory the tool runs in.
    fn dir(self) -> &'static str {
        match self {
            Suite::VitestApp | Suite::E2e => "app",
            Suite::VitestMobile => "mobile",
        }
    }
}

/// One test, named exactly enough to run it alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestId {
    /// A vitest test: its file as the report names it, and its full name (describe titles and
    /// its own title, joined by spaces, which is what `--testNamePattern` is matched against).
    Vitest { file: String, full_name: String },
    /// A Playwright test: the config that ran it, its project, its file relative to the config's
    /// test dir, then its describe titles and its own title.
    Playwright {
        config: String,
        project: String,
        file: String,
        titles: Vec<String>,
    },
}

/// Playwright's test-list delimiter. A title that holds it cannot be named alone.
const PATH_SEP: &str = "›";

impl TestId {
    /// Why this test cannot be named alone, if it cannot. A ledger line or a test-list line that
    /// splits in the wrong place would re-run another test, or none.
    fn unnameable(&self) -> Option<String> {
        let parts: Vec<&str> = match self {
            TestId::Vitest { file, full_name } => vec![file, full_name],
            TestId::Playwright {
                config,
                project,
                file,
                titles,
            } => {
                let mut v = vec![config.as_str(), project.as_str(), file.as_str()];
                v.extend(titles.iter().map(String::as_str));
                if titles.iter().any(|t| t.contains(PATH_SEP)) {
                    return Some(format!(
                        "a title holds `{PATH_SEP}`, the test-list delimiter"
                    ));
                }
                v
            }
        };
        parts
            .iter()
            .any(|p| p.chars().any(char::is_control))
            .then(|| "a name holds a control character".to_owned())
    }
}

impl fmt::Display for TestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TestId::Vitest { file, full_name } => write!(f, "{file} > {}", full_name.trim()),
            TestId::Playwright {
                config,
                project,
                file,
                titles,
            } => write!(
                f,
                "{config} [{project}] {PATH_SEP} {file} {PATH_SEP} {}",
                titles.join(&format!(" {PATH_SEP} "))
            ),
        }
    }
}

/// What showed that a failure was a timeout. A closed list: anything else is a real failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Playwright's own result status `timedOut`.
    StatusTimedOut,
    /// A Playwright locator assertion that gave up at its deadline: its header carries a
    /// `Timeout: <n>ms` line, which Playwright writes only when the matcher timed out.
    AssertionDeadline,
    /// A Playwright action, wait or polled predicate that gave up: `Timeout <n>ms exceeded`.
    WaitDeadline,
    /// A Playwright test, hook or fixture past its time budget: `timeout of <n>ms`.
    TimeBudget,
    /// vitest's own test or hook timeout: `Test timed out in <n>ms.` or `Hook timed out in <n>ms.`,
    /// or the line its JSON report records in their place ([`VITEST_TIMEOUT_STACK`]).
    VitestTimeout,
    /// `vi.waitFor` or `vi.waitUntil` giving up with no error of the callback's own:
    /// `Timed out in waitFor!` or `Timed out in waitUntil!`.
    VitestWait,
}

impl fmt::Display for Signal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Signal::StatusTimedOut => "status timedOut",
            Signal::AssertionDeadline => "assertion deadline",
            Signal::WaitDeadline => "wait deadline",
            Signal::TimeBudget => "time budget",
            Signal::VitestTimeout => "vitest timeout",
            Signal::VitestWait => "vitest wait",
        })
    }
}

/// Why a failed test failed, as far as re-running is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    Timeout(Signal),
    Real(String),
}

/// One failed test from a report: who, why, and the error text for the kept log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub id: TestId,
    pub cause: Cause,
    pub detail: String,
}

/// What one report says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Every test that ran to an end, and whether it passed. A skipped test is not here.
    pub ran: Vec<(TestId, bool)>,
    pub failures: Vec<Failure>,
    /// Failures no test id carries: a file that did not load, a run-level error. None can be
    /// re-run alone, so each is real.
    pub problems: Vec<String>,
}

/// Escape sequences out, so a message reads as its words. Playwright colours its matcher headers.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' && it.peek() == Some(&'[') {
            it.next();
            for d in it.by_ref() {
                if ('@'..='~').contains(&d) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether `text` holds `before`, then one or more digits, then `after`.
fn has_count(text: &str, before: &str, after: &str) -> bool {
    text.match_indices(before).any(|(at, _)| {
        let rest = &text[at + before.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(after)
    })
}

/// The timeout one Playwright error message shows, if it shows one.
pub fn playwright_signal(message: &str) -> Option<Signal> {
    let text = strip_ansi(message);
    let assertion = text.lines().any(|l| {
        l.trim()
            .strip_prefix("Timeout:")
            .map(str::trim_start)
            .and_then(|r| r.strip_suffix("ms"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if assertion {
        Some(Signal::AssertionDeadline)
    } else if has_count(&text, "Timeout ", "ms exceeded") {
        Some(Signal::WaitDeadline)
    } else if has_count(&text, "timeout of ", "ms") || has_count(&text, "Timeout of ", "ms") {
        Some(Signal::TimeBudget)
    } else {
        None
    }
}

/// What a pending page call says when Playwright closes the page at the test's timeout. Only
/// beside status `timedOut` is it the timeout's own teardown; anywhere else it is real.
const TIMEOUT_TEARDOWN: &str = "Target page, context or browser has been closed";

/// One Playwright attempt: a timeout only when its status says so or every error it raised is a
/// timeout. A soft assertion's wrong value beside a timeout makes the attempt real. Under
/// `timedOut`, the call the timeout's teardown cut short ([`TIMEOUT_TEARDOWN`]) is part of it.
pub fn classify_playwright(status: &str, errors: &[String]) -> Cause {
    let signals: Vec<Option<Signal>> = errors
        .iter()
        .map(|e| {
            playwright_signal(e).or_else(|| {
                (status == "timedOut" && strip_ansi(e).contains(TIMEOUT_TEARDOWN))
                    .then_some(Signal::StatusTimedOut)
            })
        })
        .collect();
    if let Some(at) = signals.iter().position(Option::is_none) {
        let first = strip_ansi(&errors[at]);
        return Cause::Real(format!(
            "{status}: not a timeout: {}",
            first.lines().next().unwrap_or("").trim()
        ));
    }
    match status {
        "timedOut" => Cause::Timeout(Signal::StatusTimedOut),
        "failed" => match signals.first() {
            Some(Some(s)) => Cause::Timeout(*s),
            _ => Cause::Real("failed with no error".to_owned()),
        },
        other => Cause::Real(format!("status {other}")),
    }
}

/// The first line vitest's JSON report gives its own test or hook timeout. The report keeps
/// `stack || message`, and vitest 4.1.11's `makeTimeoutError` gives the timeout the stack it
/// captured when the test was defined, without swapping its message in, so the words "timed out"
/// never reach the report. No other error in that runner starts its stack with this line: its
/// fixture and suite-hook errors put their own message first (`@vitest/runner`
/// `chunk-artifact.js`). [`VITEST`] holds the version this was read from.
const VITEST_TIMEOUT_STACK: &str = "Error: STACK_TRACE_ERROR";

/// The vitest whose report [`VITEST_TIMEOUT_STACK`] was read from, in both projects.
pub const VITEST: &str = "4.1.11";

/// Where a project's pinned vitest is not [`VITEST`]. In `ci-job lint`, because a vitest bump is a
/// front-end change, which runs no xtask test (DL-440), and a timeout read the old way would then
/// be called real, or a real failure a timeout.
pub fn vitest_pin_problems(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for project in ["app", "mobile"] {
        let path = root.join(project).join("package.json");
        let pinned = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            .map(|v| v["devDependencies"]["vitest"].as_str().map(str::to_owned));
        match pinned {
            Ok(Some(v)) if v == VITEST => {}
            Ok(found) => out.push(format!(
                "{project}/package.json pins vitest {found:?}; xtask/src/gate_flakes.rs reads \
                 vitest {VITEST}'s JSON report: re-capture xtask/tests/fixtures/gate_flakes/vitest-*.json, \
                 re-read how it records a timeout, then move VITEST"
            )),
            Err(e) => out.push(format!("{}: {e}", path.display())),
        }
    }
    out
}

/// The timeout one vitest failure message shows, if it shows one. vitest records `stack ||
/// message`, so the words are on the first line, after the error's name.
pub fn vitest_signal(message: &str) -> Option<Signal> {
    let text = strip_ansi(message);
    let first = text.lines().next().unwrap_or("").trim();
    if first == VITEST_TIMEOUT_STACK {
        return Some(Signal::VitestTimeout);
    }
    // vitest raises its timeouts as a plain `Error`; another error type saying the same words is
    // the test's own, and not the runner's clock.
    let words = first.strip_prefix("Error: ").unwrap_or(first);
    let runner = ["Test timed out in ", "Hook timed out in "]
        .iter()
        .any(|p| words.starts_with(p) && has_count(words, p, "ms."));
    if runner {
        return Some(Signal::VitestTimeout);
    }
    if words == "Timed out in waitFor!" || words == "Timed out in waitUntil!" {
        return Some(Signal::VitestWait);
    }
    None
}

/// A vitest test: a timeout only when every message it failed with is one.
pub fn classify_vitest(messages: &[String]) -> Cause {
    let mut first = None;
    for m in messages {
        match vitest_signal(m) {
            Some(s) => {
                first.get_or_insert(s);
            }
            None => {
                let line = strip_ansi(m);
                return Cause::Real(format!(
                    "not a timeout: {}",
                    line.lines().next().unwrap_or("").trim()
                ));
            }
        }
    }
    match first {
        Some(s) => Cause::Timeout(s),
        None => Cause::Real("failed with no message".to_owned()),
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// vitest's JSON report (`--reporter=json`, Jest's shape).
pub fn read_vitest(doc: &Value) -> Result<Report> {
    let files = doc["testResults"]
        .as_array()
        .context("not a vitest JSON report: no `testResults` array")?;
    let mut r = Report::default();
    for f in files {
        let file = f["name"]
            .as_str()
            .context("a vitest test file without `name`")?
            .to_owned();
        let tests = f["assertionResults"]
            .as_array()
            .with_context(|| format!("{file}: no `assertionResults` array"))?;
        let mut failed_here = 0;
        for t in tests {
            let status = t["status"]
                .as_str()
                .with_context(|| format!("{file}: a test without `status`"))?;
            let full_name = t["fullName"]
                .as_str()
                .with_context(|| format!("{file}: a test without `fullName`"))?
                .to_owned();
            let id = TestId::Vitest {
                file: file.clone(),
                full_name,
            };
            match status {
                "passed" => r.ran.push((id, true)),
                "failed" => {
                    failed_here += 1;
                    let messages = strings(&t["failureMessages"]);
                    r.ran.push((id.clone(), false));
                    r.failures.push(Failure {
                        cause: classify_vitest(&messages),
                        detail: strip_ansi(&messages.join("\n\n")),
                        id,
                    });
                }
                _ => {}
            }
        }
        let message = f["message"].as_str().unwrap_or("").trim();
        if f["status"].as_str() == Some("failed") && (!message.is_empty() || failed_here == 0) {
            let said = strip_ansi(message);
            r.problems.push(format!(
                "{file} failed outside any test: {}",
                said.lines().next().unwrap_or("(no message)")
            ));
        }
    }
    Ok(r)
}

/// Playwright's JSON report (`--reporter=json`): files, then describe suites, then specs, then one
/// test per project, then one result per attempt.
pub fn read_playwright(doc: &Value, config: &str) -> Result<Report> {
    let suites = doc["suites"]
        .as_array()
        .context("not a Playwright JSON report: no `suites` array")?;
    let mut r = Report::default();
    for e in doc["errors"].as_array().into_iter().flatten() {
        let m = strip_ansi(e["message"].as_str().unwrap_or("(no message)"));
        r.problems.push(format!(
            "{config}: run error: {}",
            m.lines().next().unwrap_or("")
        ));
    }
    for s in suites {
        walk_playwright(s, &[], config, &mut r)?;
    }
    Ok(r)
}

fn walk_playwright(suite: &Value, above: &[String], config: &str, r: &mut Report) -> Result<()> {
    for spec in suite["specs"].as_array().into_iter().flatten() {
        let file = spec["file"]
            .as_str()
            .context("a Playwright spec without `file`")?
            .to_owned();
        let mut titles = above.to_vec();
        titles.push(
            spec["title"]
                .as_str()
                .context("a Playwright spec without `title`")?
                .to_owned(),
        );
        for test in spec["tests"].as_array().into_iter().flatten() {
            let project = test["projectName"]
                .as_str()
                .context("a Playwright test without `projectName`")?
                .to_owned();
            let id = TestId::Playwright {
                config: config.to_owned(),
                project,
                file: file.clone(),
                titles: titles.clone(),
            };
            let results = test["results"].as_array().cloned().unwrap_or_default();
            match test["status"].as_str() {
                Some("skipped") => {}
                Some("expected") => {
                    let passed = results
                        .iter()
                        .any(|x| x["status"].as_str() == Some("passed"));
                    if passed {
                        r.ran.push((id, true));
                    }
                }
                Some("unexpected" | "flaky") => {
                    let mut cause = None;
                    let mut detail = Vec::new();
                    for x in &results {
                        let status = x["status"].as_str().unwrap_or("");
                        if matches!(status, "passed" | "skipped") {
                            continue;
                        }
                        let errors: Vec<String> = x["errors"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|e| {
                                e["message"]
                                    .as_str()
                                    .or(e["stack"].as_str())
                                    .unwrap_or("")
                                    .to_owned()
                            })
                            .collect();
                        detail.push(format!(
                            "attempt {} ({status}):\n{}",
                            x["retry"].as_u64().unwrap_or(0) + 1,
                            strip_ansi(&errors.join("\n\n"))
                        ));
                        let this = classify_playwright(status, &errors);
                        cause = match (cause, this) {
                            (None, c) => Some(c),
                            (Some(Cause::Timeout(_)), c @ Cause::Real(_)) => Some(c),
                            (keep, _) => keep,
                        };
                    }
                    r.ran.push((id.clone(), false));
                    r.failures.push(Failure {
                        id,
                        cause: cause.unwrap_or_else(|| {
                            Cause::Real("reported unexpected with no failed attempt".to_owned())
                        }),
                        detail: detail.join("\n\n"),
                    });
                }
                other => r
                    .problems
                    .push(format!("{id}: a test status this does not know: {other:?}")),
            }
        }
    }
    for child in suite["suites"].as_array().into_iter().flatten() {
        let mut next = above.to_vec();
        next.push(
            child["title"]
                .as_str()
                .context("a Playwright suite without `title`")?
                .to_owned(),
        );
        walk_playwright(child, &next, config, r)?;
    }
    Ok(())
}

/// A first run, judged: the timeouts to re-run, and every real failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judged {
    pub timeouts: Vec<Failure>,
    pub real: Vec<String>,
}

/// Splits a first run's failures. The exit status and the report must agree: a failing exit with
/// no failed test in the report, or a passing exit over failed tests, is a run nobody can read,
/// so it is real.
pub fn judge(what: &str, exit_ok: bool, report: &Report) -> Judged {
    let mut j = Judged {
        real: report.problems.clone(),
        ..Judged::default()
    };
    for f in &report.failures {
        match (&f.cause, f.id.unnameable()) {
            (Cause::Timeout(_), None) => j.timeouts.push(f.clone()),
            (Cause::Timeout(_), Some(why)) => {
                j.real.push(format!("{}: timed out, but {why}", f.id));
            }
            (Cause::Real(why), _) => j.real.push(format!("{}: {why}", f.id)),
        }
    }
    if !exit_ok && report.failures.is_empty() && report.problems.is_empty() {
        j.real.push(format!(
            "{what} exited non-zero, and its report names no failed test"
        ));
    }
    if exit_ok && !report.failures.is_empty() {
        j.real.push(format!(
            "{what} exited 0, and its report names {} failed test(s)",
            report.failures.len()
        ));
    }
    j
}

/// Whether a re-run ran exactly `id`, alone, and it passed.
pub fn alone_passed(
    id: &TestId,
    exit_ok: bool,
    report: &Report,
) -> std::result::Result<(), String> {
    if let Some(p) = report.problems.first() {
        return Err(p.clone());
    }
    match report.ran.as_slice() {
        [(ran, true)] if ran == id && exit_ok && report.failures.is_empty() => Ok(()),
        [(ran, true)] if ran == id => Err("it passed, but the run exited non-zero".to_owned()),
        [(ran, false)] if ran == id => Err(match report.failures.first() {
            Some(f) => match &f.cause {
                Cause::Timeout(s) => format!("it timed out again ({s})"),
                Cause::Real(why) => format!("it failed: {why}"),
            },
            None => "it failed".to_owned(),
        }),
        [] => Err("no test ran: the id selected nothing".to_owned()),
        ran => Err(format!(
            "the run did not hold exactly this test: {}",
            ran.iter()
                .map(|(t, _)| t.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        )),
    }
}

/// How many times a timed-out test is re-run alone. Both must pass (DL-600 item 2).
pub const RERUNS: u32 = 2;

/// What re-running a step's timeouts came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// Timed out, then passed alone every time: load flakes, each owed a card.
    pub flakes: Vec<Failure>,
    /// Every real failure, a failed re-run included.
    pub failed: Vec<String>,
}

/// Re-runs each timeout alone up to [`RERUNS`] times through `rerun(id, attempt)`. A failed
/// attempt ends that test's re-runs: it can no longer pass both. Real failures are carried, never
/// re-run.
pub fn settle(
    judged: Judged,
    mut rerun: impl FnMut(&TestId, u32) -> Result<std::result::Result<(), String>>,
) -> Result<Settled> {
    let mut out = Settled {
        failed: judged.real,
        ..Settled::default()
    };
    'tests: for t in judged.timeouts {
        for attempt in 1..=RERUNS {
            if let Err(why) = rerun(&t.id, attempt)? {
                out.failed.push(format!(
                    "{}: timed out, then re-run {attempt} of {RERUNS} alone failed: {why}",
                    t.id
                ));
                continue 'tests;
            }
        }
        out.flakes.push(t);
    }
    Ok(out)
}

/// One confirmed flake as the ledger holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flake {
    pub suite: String,
    pub id: String,
    pub kept: String,
}

impl Flake {
    /// How the verdict, the stamp and the pull request name it: its step, then its id.
    pub fn label(&self) -> String {
        format!("{}: {}", self.suite, self.id)
    }
}

/// The confirmed flakes of one gate run; none when no step wrote a ledger.
pub fn read_ledger(run: &Path) -> Result<Vec<Flake>> {
    let path = run.join(LEDGER);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| match l.split('\t').collect::<Vec<_>>().as_slice() {
            [suite, id, kept] if Suite::parse(suite).is_some() && !id.is_empty() => Ok(Flake {
                suite: (*suite).to_owned(),
                id: (*id).to_owned(),
                kept: (*kept).to_owned(),
            }),
            _ => bail!(
                "{}: a line that is not `suite\\tid\\tkept`: {l:?}",
                path.display()
            ),
        })
        .collect()
}

fn append_ledger(run: &Path, f: &Flake) -> Result<()> {
    use std::io::Write;
    let path = run.join(LEDGER);
    let mut fh = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    writeln!(fh, "{}\t{}\t{}", f.suite, f.id, f.kept)
        .with_context(|| format!("writing {}", path.display()))
}

/// The verdict's suffix: empty with no flake, else ` (N flakes re-run: <ids>)`.
pub fn note(flakes: &[Flake]) -> String {
    if flakes.is_empty() {
        return String::new();
    }
    let ids: Vec<String> = flakes.iter().map(Flake::label).collect();
    format!(" ({} flakes re-run: {})", flakes.len(), ids.join(", "))
}

/// Characters a JavaScript `RegExp` reads as syntax.
fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if "\\^$.*+?()[]{}|/-".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The vitest arguments that run `id` alone: its file, and its full name anchored at both ends.
pub fn vitest_alone_args(id: &TestId) -> Option<Vec<String>> {
    let TestId::Vitest { file, full_name } = id else {
        return None;
    };
    Some(vec![
        "run".to_owned(),
        "--allowOnly=false".to_owned(),
        file.clone(),
        format!("--testNamePattern=^{}$", regex_escape(full_name)),
    ])
}

/// The `--test-list` line that names `id` alone: project, file, then every title.
pub fn playwright_list_line(id: &TestId) -> Option<String> {
    let TestId::Playwright {
        project,
        file,
        titles,
        ..
    } = id
    else {
        return None;
    };
    let mut parts = vec![format!("[{project}]"), file.clone()];
    parts.extend(titles.iter().cloned());
    Some(parts.join(&format!(" {PATH_SEP} ")))
}

/// The arguments the gate adds so vitest writes its JSON report to `out` beside its console.
fn vitest_report_args(out: &Path) -> Vec<String> {
    vec![
        "--reporter=default".to_owned(),
        "--reporter=json".to_owned(),
        format!("--outputFile.json={}", out.display()),
    ]
}

/// Where one step keeps its reports and its flakes' evidence.
struct Place {
    root: PathBuf,
    suite: Suite,
    work: PathBuf,
    run: PathBuf,
    keep_in: PathBuf,
    kept: Option<PathBuf>,
}

impl Place {
    /// The evidence dir, made once. Named `hylla-evidence-*`, which every sweep keeps.
    fn kept(&mut self) -> Result<PathBuf> {
        if let Some(k) = &self.kept {
            return Ok(k.clone());
        }
        let head = ci_job::git(&self.root, &["rev-parse", "--short=12", "HEAD"])?
            .unwrap_or_else(|| "nohead".to_owned());
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dir = self.keep_in.join(format!(
            "hylla-evidence-flake-{}-{head}-{secs}-{}",
            self.suite.name(),
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        self.kept = Some(dir.clone());
        Ok(dir)
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("no report at {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

fn status_ok(c: &mut Command, label: &str) -> Result<bool> {
    println!("gate-flakes: running {label}");
    let s = c
        .status()
        .with_context(|| format!("failed to spawn {label}"))?;
    Ok(s.success())
}

/// One vitest run with a JSON report at `out`: the exit and the report.
fn run_vitest(p: &Place, args: &[String], out: &Path) -> Result<(bool, Result<Report>)> {
    let bin = p.root.join(p.suite.dir()).join("node_modules/.bin/vitest");
    let mut c = Command::new(&bin);
    c.args(args)
        .args(vitest_report_args(out))
        .current_dir(p.root.join(p.suite.dir()));
    let ok = status_ok(&mut c, &format!("{} {}", bin.display(), args.join(" ")))?;
    Ok((ok, read_json(out).and_then(|d| read_vitest(&d))))
}

/// One Playwright run of `config` with a JSON report at `out`.
fn run_playwright(
    p: &Place,
    config: &str,
    extra: &[String],
    out: &Path,
) -> Result<(bool, Result<Report>)> {
    let app = p.root.join("app");
    let bin = app.join("node_modules/.bin/playwright");
    let mut c = Command::new(&bin);
    c.args(["test", "-c", config])
        .args(extra)
        .arg("--reporter=list,json")
        .env("PLAYWRIGHT_JSON_OUTPUT_FILE", out)
        .current_dir(&app);
    let ok = status_ok(
        &mut c,
        &format!("{} test -c {config} {}", bin.display(), extra.join(" ")),
    )?;
    Ok((ok, read_json(out).and_then(|d| read_playwright(&d, config))))
}

/// A first run's verdict, its report unreadable being a real failure of its own.
fn judged(what: &str, ok: bool, report: Result<Report>) -> Judged {
    match report {
        Ok(r) => judge(what, ok, &r),
        Err(e) => Judged {
            real: vec![format!("{what}: its report cannot be read: {e:#}")],
            ..Judged::default()
        },
    }
}

fn merge(into: &mut Judged, from: Judged) {
    into.timeouts.extend(from.timeouts);
    into.real.extend(from.real);
}

fn stem(config: &str) -> &str {
    config.trim_end_matches(".ts").trim_end_matches(".config")
}

/// Runs one step under the rule: the whole step once, then each timeout alone, twice.
fn step(root: &Path, suite: Suite, run: &Path, keep_in: &Path, args: &[String]) -> Result<()> {
    let work = run.join(suite.name());
    std::fs::create_dir_all(&work).with_context(|| format!("creating {}", work.display()))?;
    let mut p = Place {
        root: root.to_path_buf(),
        suite,
        work,
        run: run.to_path_buf(),
        keep_in: keep_in.to_path_buf(),
        kept: None,
    };
    let mut first_reports = Vec::new();
    let mut extras: Vec<(String, Vec<String>)> = Vec::new();
    let judged_all = match suite {
        Suite::VitestApp | Suite::VitestMobile => {
            let out = p.work.join("first.json");
            let (ok, report) = run_vitest(&p, args, &out)?;
            first_reports.push(out);
            judged(suite.name(), ok, report)
        }
        Suite::E2e => {
            if !args.is_empty() {
                bail!("gate-flakes e2e runs what `pnpm test:e2e` runs; it takes no arguments");
            }
            let (tsc, runs) = ci_job::e2e_script(root)?;
            let app = root.join("app");
            let mut c = Command::new(app.join("node_modules/.bin/tsc"));
            c.args(&tsc).current_dir(&app);
            if !status_ok(&mut c, &format!("tsc {}", tsc.join(" ")))? {
                bail!("{}: the e2e type-check failed", suite.name());
            }
            let mut all = Judged::default();
            for (config, other) in runs {
                let out = p.work.join(format!("first-{}.json", stem(&config)));
                let (ok, report) = run_playwright(&p, &config, &other, &out)?;
                first_reports.push(out);
                merge(&mut all, judged(&config, ok, report));
                extras.push((config, other));
            }
            all
        }
    };
    // vitest names files by absolute path; the ledger, the stamp and a pull request name them
    // from the checkout's root, which reads the same on every machine.
    let prefix = format!("{}/", root.display());
    let shown = |s: String| s.replacen(&prefix, "", 1);
    println!(
        "gate-flakes: {}: {} timed out, {} real failure(s)",
        suite.name(),
        judged_all.timeouts.len(),
        judged_all.real.len()
    );
    for r in &judged_all.real {
        println!("gate-flakes: REAL, never re-run: {}", shown(r.clone()));
    }
    if !judged_all.timeouts.is_empty() {
        let kept = p.kept()?;
        for f in &first_reports {
            if let Some(name) = f.file_name() {
                std::fs::copy(f, kept.join(name))
                    .with_context(|| format!("keeping {}", f.display()))?;
            }
        }
        for (n, t) in judged_all.timeouts.iter().enumerate() {
            let Cause::Timeout(signal) = &t.cause else {
                continue;
            };
            let log = kept.join(format!("{}-first-failure.txt", n + 1));
            std::fs::write(
                &log,
                format!("test: {}\nsignal: {signal}\n\n{}\n", t.id, t.detail),
            )
            .with_context(|| format!("writing {}", log.display()))?;
            println!(
                "gate-flakes: TIMEOUT, re-run alone {RERUNS}x: {} ({signal})",
                shown(t.id.to_string())
            );
        }
    }
    let mut n = 0;
    let settled = settle(judged_all, |id, attempt| {
        n += 1;
        let out = p.work.join(format!("rerun-{n}.json"));
        let (ok, report) = match id {
            TestId::Vitest { .. } => {
                let a = vitest_alone_args(id).expect("a vitest id");
                run_vitest(&p, &a, &out)?
            }
            TestId::Playwright { config, .. } => {
                let list = p.work.join(format!("rerun-{n}.list"));
                let line = playwright_list_line(id).expect("a Playwright id");
                std::fs::write(&list, format!("{line}\n"))
                    .with_context(|| format!("writing {}", list.display()))?;
                let other = extras
                    .iter()
                    .find(|(c, _)| c == config)
                    .map(|(_, o)| o.clone())
                    .unwrap_or_default();
                let mut a = other;
                a.push("--test-list".to_owned());
                a.push(list.display().to_string());
                run_playwright(&p, config, &a, &out)?
            }
        };
        if let Some(k) = &p.kept {
            // A re-run that wrote no report has its reason in the verdict below; there is
            // nothing to keep, and the verdict, not the copy, decides the step.
            let _ = std::fs::copy(&out, k.join(format!("rerun-{n}.json")));
        }
        let verdict = match report {
            Ok(r) => alone_passed(id, ok, &r),
            Err(e) => Err(format!("its report cannot be read: {e:#}")),
        };
        println!(
            "gate-flakes: re-run {attempt} of {RERUNS} alone: {}: {}",
            shown(id.to_string()),
            match &verdict {
                Ok(()) => "passed".to_owned(),
                Err(why) => format!("FAILED: {why}"),
            }
        );
        Ok(verdict)
    })?;
    for f in &settled.flakes {
        let kept = p.kept()?;
        let flake = Flake {
            suite: suite.name().to_owned(),
            id: shown(f.id.to_string()),
            kept: kept.display().to_string(),
        };
        append_ledger(&p.run, &flake)?;
        let signal = match &f.cause {
            Cause::Timeout(s) => s.to_string(),
            Cause::Real(_) => String::new(),
        };
        println!(
            "GATE_FLAKE_CARD: {} `{}` timed out under load ({signal}) and passed alone {RERUNS} \
             times; first failure kept in {}. It needs a card: make it fast and deterministic, \
             never a raised timeout (DL-600).",
            suite.name(),
            flake.id,
            kept.display()
        );
    }
    if settled.failed.is_empty() {
        if p.kept.is_none() {
            // A clean step's reports are scratch; only a timeout's are evidence. One that cannot
            // be removed stays in the gate's own build dir, which `cargo clean` reclaims.
            for f in &first_reports {
                let _ = std::fs::remove_file(f);
            }
        }
        println!(
            "gate-flakes: {}: PASS ({} flakes re-run)",
            suite.name(),
            settled.flakes.len()
        );
        return Ok(());
    }
    bail!(
        "{}: {} failure(s):\n  {}",
        suite.name(),
        settled.failed.len(),
        settled.failed.join("\n  ").replace(&prefix, "")
    )
}

const USAGE: &str = "usage: cargo xtask gate-flakes <vitest-app|vitest-mobile|e2e> --run <dir> \
     --keep-in <dir> [-- <vitest args>] | note --run <dir>";

/// `cargo xtask gate-flakes`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let (head, tail) = match args.iter().position(|a| a == "--") {
        Some(at) => (&args[..at], &args[at + 1..]),
        None => (args, &[][..]),
    };
    let mut it = head.iter();
    let what = it.next().context(USAGE)?;
    let mut run_dir: Option<PathBuf> = None;
    let mut keep_in: Option<PathBuf> = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--run" => run_dir = Some(it.next().context("--run needs a dir")?.into()),
            "--keep-in" => keep_in = Some(it.next().context("--keep-in needs a dir")?.into()),
            other => bail!("gate-flakes: unexpected argument '{other}'\n{USAGE}"),
        }
    }
    let run_dir = run_dir.with_context(|| format!("gate-flakes: --run is required\n{USAGE}"))?;
    if what == "note" {
        if keep_in.is_some() || !tail.is_empty() {
            bail!("gate-flakes note takes only --run\n{USAGE}");
        }
        print!("{}", note(&read_ledger(&run_dir)?));
        return Ok(());
    }
    let suite =
        Suite::parse(what).with_context(|| format!("gate-flakes: no step '{what}'\n{USAGE}"))?;
    let keep_in =
        keep_in.with_context(|| format!("gate-flakes: --keep-in is required\n{USAGE}"))?;
    std::fs::create_dir_all(&run_dir).with_context(|| format!("creating {}", run_dir.display()))?;
    step(root, suite, &run_dir, &keep_in, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pw(titles: &[&str]) -> TestId {
        TestId::Playwright {
            config: "playwright.config.ts".to_owned(),
            project: "desktop-1280x800".to_owned(),
            file: "flake-probe.spec.ts".to_owned(),
            titles: titles.iter().map(|t| (*t).to_owned()).collect(),
        }
    }

    fn vt(name: &str) -> TestId {
        TestId::Vitest {
            file: "/checkout/app/tests/flake-probe.test.ts".to_owned(),
            full_name: name.to_owned(),
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    /// vitest's own timeout words are a timeout; a wrong value, another error type saying the
    /// same words, and the words anywhere but the start are not.
    #[test]
    fn vitest_timeouts_are_the_runners_own_words_only() {
        for (m, want) in [
            (
                "Error: Test timed out in 1000ms.\nIf this is a long-running test, pass a timeout",
                Some(Signal::VitestTimeout),
            ),
            (
                "Error: Hook timed out in 10000ms.\nIf this is a long-running hook",
                Some(Signal::VitestTimeout),
            ),
            ("Test timed out in 5ms.", Some(Signal::VitestTimeout)),
            (
                "Error: STACK_TRACE_ERROR\n    at task (file:///x/chunk-artifact.js:1784:27)",
                Some(Signal::VitestTimeout),
            ),
            ("Error: STACK_TRACE_ERROR and more", None),
            ("TypeError: STACK_TRACE_ERROR", None),
            ("Error: Timed out in waitFor!", Some(Signal::VitestWait)),
            ("Error: Timed out in waitUntil!", Some(Signal::VitestWait)),
            (
                "AssertionError: expected 2 to be 3 // Object.is equality",
                None,
            ),
            ("TypeError: Test timed out in 5ms.", None),
            ("Error: the probe said Test timed out in 5ms.", None),
            ("Error: Test timed out in ms.", None),
            ("Error: expected 'a' to be 'b'", None),
        ] {
            assert_eq!(vitest_signal(m), want, "{m}");
        }
        assert_eq!(
            classify_vitest(&s(&["Error: Test timed out in 1000ms."])),
            Cause::Timeout(Signal::VitestTimeout)
        );
        assert!(matches!(classify_vitest(&[]), Cause::Real(_)));
        assert!(matches!(
            classify_vitest(&s(&[
                "Error: Test timed out in 1000ms.",
                "AssertionError: expected 2 to be 3"
            ])),
            Cause::Real(_)
        ));
    }

    /// Playwright's timeout forms, coloured as its matcher header prints them, and what is not one.
    #[test]
    fn playwright_timeouts_are_a_closed_list() {
        let header = "\u{1b}[2mexpect(\u{1b}[22m\u{1b}[31mlocator\u{1b}[39m\u{1b}[2m).\u{1b}[22m\
             toBeVisible\u{1b}[2m(\u{1b}[22m\u{1b}[2m)\u{1b}[22m failed\n\nLocator: getByText('x')\n\
             Expected: visible\nTimeout: 5000ms\nError: element(s) not found\n";
        for (m, want) in [
            (header, Some(Signal::AssertionDeadline)),
            (
                "Expected: 3\nTimeout:  5000ms\n",
                Some(Signal::AssertionDeadline),
            ),
            (
                "TimeoutError: locator.click: Timeout 30000ms exceeded.",
                Some(Signal::WaitDeadline),
            ),
            (
                "Timeout 5000ms exceeded while waiting on the predicate",
                Some(Signal::WaitDeadline),
            ),
            ("Test timeout of 3000ms exceeded.", Some(Signal::TimeBudget)),
            (
                "\"beforeAll\" hook timeout of 30000ms exceeded.",
                Some(Signal::TimeBudget),
            ),
            (
                "Error: \u{1b}[2mexpect(\u{1b}[22mreceived).toBe(expected)\n\nExpected: 3\nReceived: 2",
                None,
            ),
            ("backend readiness timed out after 30000ms", None),
            ("Timeout: ms", None),
            ("Timeout: 5000ms and more", None),
        ] {
            assert_eq!(playwright_signal(m), want, "{m:?}");
        }
    }

    /// An attempt is a timeout only when its status says so or every error is one; a soft
    /// assertion's wrong value beside a timeout is real.
    #[test]
    fn a_playwright_attempt_is_a_timeout_only_when_every_error_is() {
        let budget = "Test timeout of 3000ms exceeded.".to_owned();
        let wrong = "expect(received).toBe(expected)\n\nExpected: 3\nReceived: 2".to_owned();
        assert_eq!(
            classify_playwright("timedOut", std::slice::from_ref(&budget)),
            Cause::Timeout(Signal::StatusTimedOut)
        );
        assert_eq!(
            classify_playwright("timedOut", &[]),
            Cause::Timeout(Signal::StatusTimedOut)
        );
        assert!(matches!(
            classify_playwright("timedOut", &[budget.clone(), wrong.clone()]),
            Cause::Real(_)
        ));
        assert_eq!(
            classify_playwright("failed", &["Error: Timeout: 5000ms".to_owned()]),
            Cause::Real("failed: not a timeout: Error: Timeout: 5000ms".to_owned()),
            "the header form is a whole line"
        );
        assert_eq!(
            classify_playwright("failed", &["x\nTimeout: 5000ms\n".to_owned()]),
            Cause::Timeout(Signal::AssertionDeadline)
        );
        assert!(matches!(
            classify_playwright("failed", &[wrong]),
            Cause::Real(_)
        ));
        assert!(matches!(classify_playwright("failed", &[]), Cause::Real(_)));
        // From a real gate run: the page call the timeout's teardown cut short is the timeout's.
        let cut =
            "Error: locator.textContent: Target page, context or browser has been closed\n\n  \
             217 |     await outgoingEdgeRows.first().click();"
                .to_owned();
        let budget30 = "\u{1b}[31mTest timeout of 30000ms exceeded.\u{1b}[39m".to_owned();
        assert_eq!(
            classify_playwright("timedOut", &[budget30.clone(), cut.clone()]),
            Cause::Timeout(Signal::StatusTimedOut)
        );
        assert!(
            matches!(
                classify_playwright("failed", std::slice::from_ref(&cut)),
                Cause::Real(_)
            ),
            "a closed page with no timeout is real"
        );
        // Also from that run, and not a timeout's teardown: an element gone from the page.
        let detached =
            "Error: locator.scrollIntoViewIfNeeded: Element is not attached to the DOM".to_owned();
        assert!(matches!(
            classify_playwright("timedOut", &[budget30, detached]),
            Cause::Real(_)
        ));
        assert!(matches!(
            classify_playwright("interrupted", &[]),
            Cause::Real(_)
        ));
    }

    fn pw_report(tests: Value) -> Value {
        serde_json::json!({
            "suites": [{
                "title": "flake-probe.spec.ts",
                "file": "flake-probe.spec.ts",
                "specs": [],
                "suites": [{
                    "title": "flake probe",
                    "file": "flake-probe.spec.ts",
                    "specs": [{
                        "title": "t",
                        "file": "flake-probe.spec.ts",
                        "tests": tests,
                    }],
                }],
            }],
            "errors": [],
        })
    }

    /// Describe titles nest under the file; a skipped test is not counted; a flaky one is a
    /// failure, judged by its failed attempt.
    #[test]
    fn a_playwright_report_names_each_test_by_its_whole_path() {
        let doc = pw_report(serde_json::json!([
            {"projectName": "desktop-1280x800", "status": "unexpected", "results": [
                {"status": "timedOut", "retry": 0, "errors": [{"message": "Test timeout of 3000ms exceeded."}]}
            ]},
            {"projectName": "mobile-375x667", "status": "skipped", "results": [{"status": "skipped", "errors": []}]},
            {"projectName": "tablet-768x1024", "status": "expected", "results": [{"status": "passed", "errors": []}]},
            {"projectName": "webkit-1280x800", "status": "flaky", "results": [
                {"status": "failed", "retry": 0, "errors": [{"message": "Expected: 3\nReceived: 2"}]},
                {"status": "passed", "retry": 1, "errors": []}
            ]},
        ]));
        let r = read_playwright(&doc, "playwright.config.ts").unwrap();
        let id = |p: &str| TestId::Playwright {
            config: "playwright.config.ts".to_owned(),
            project: p.to_owned(),
            file: "flake-probe.spec.ts".to_owned(),
            titles: s(&["flake probe", "t"]),
        };
        assert_eq!(
            r.ran,
            vec![
                (id("desktop-1280x800"), false),
                (id("tablet-768x1024"), true),
                (id("webkit-1280x800"), false)
            ]
        );
        assert_eq!(r.failures.len(), 2);
        assert_eq!(r.failures[0].cause, Cause::Timeout(Signal::StatusTimedOut));
        assert!(matches!(r.failures[1].cause, Cause::Real(_)));
        assert_eq!(
            playwright_list_line(&id("desktop-1280x800")).unwrap(),
            "[desktop-1280x800] › flake-probe.spec.ts › flake probe › t"
        );
        let mut errs = doc.clone();
        errs["errors"] =
            serde_json::json!([{"message": "Timed out waiting 900000ms from config.webServer."}]);
        let r = read_playwright(&errs, "c").unwrap();
        assert_eq!(
            r.problems.len(),
            1,
            "a run-level error is real: {:?}",
            r.problems
        );
        assert!(read_playwright(&serde_json::json!({}), "c").is_err());
    }

    /// A file that failed outside any test cannot be re-run alone, so it is real.
    #[test]
    fn a_vitest_report_names_tests_and_file_failures() {
        let doc = serde_json::json!({"testResults": [
            {"name": "/c/a.test.ts", "status": "failed", "message": "", "assertionResults": [
                {"fullName": " d t", "status": "failed", "failureMessages": ["Error: Test timed out in 1000ms."]},
                {"fullName": " d u", "status": "passed", "failureMessages": []},
                {"fullName": " d v", "status": "skipped", "failureMessages": []}
            ]},
            {"name": "/c/b.test.ts", "status": "failed", "message": "Failed to load url ./x", "assertionResults": []}
        ]});
        let r = read_vitest(&doc).unwrap();
        assert_eq!(r.ran.len(), 2);
        assert_eq!(r.failures.len(), 1);
        assert_eq!(r.failures[0].cause, Cause::Timeout(Signal::VitestTimeout));
        assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
        assert!(r.problems[0].contains("Failed to load url"));
        assert!(read_vitest(&serde_json::json!({"numTotalTests": 0})).is_err());
    }

    /// Exit and report must agree, and a timeout that cannot be named alone is real.
    #[test]
    fn judge_keeps_only_nameable_timeouts_and_refuses_disagreement() {
        let timeout = Failure {
            id: vt(" t"),
            cause: Cause::Timeout(Signal::VitestTimeout),
            detail: String::new(),
        };
        let wrong = Failure {
            id: vt(" w"),
            cause: Cause::Real("not a timeout: expected 2 to be 3".to_owned()),
            detail: String::new(),
        };
        let r = Report {
            ran: vec![(vt(" t"), false), (vt(" w"), false)],
            failures: vec![timeout.clone(), wrong],
            problems: vec![],
        };
        let j = judge("vitest-app", false, &r);
        assert_eq!(j.timeouts, vec![timeout.clone()]);
        assert_eq!(j.real.len(), 1);
        assert!(j.real[0].contains("expected 2 to be 3"));
        assert_eq!(judge("x", true, &Report::default()), Judged::default());
        assert_eq!(judge("x", false, &Report::default()).real.len(), 1);
        let only_timeout = Report {
            ran: vec![(vt(" t"), false)],
            failures: vec![timeout.clone()],
            problems: vec![],
        };
        assert_eq!(judge("x", true, &only_timeout).real.len(), 1);
        let unnameable = Failure {
            id: pw(&["a › b"]),
            ..timeout
        };
        let r = Report {
            ran: vec![],
            failures: vec![unnameable],
            problems: vec![],
        };
        let j = judge("e2e", false, &r);
        assert!(
            j.timeouts.is_empty() && j.real[0].contains("delimiter"),
            "{j:?}"
        );
    }

    /// A re-run counts only when it ran exactly this test, alone, and it passed.
    #[test]
    fn a_rerun_passes_only_alone_and_green() {
        let id = pw(&["flake probe", "t"]);
        let one = |passed: bool| Report {
            ran: vec![(id.clone(), passed)],
            failures: if passed {
                vec![]
            } else {
                vec![Failure {
                    id: id.clone(),
                    cause: Cause::Timeout(Signal::StatusTimedOut),
                    detail: String::new(),
                }]
            },
            problems: vec![],
        };
        assert_eq!(alone_passed(&id, true, &one(true)), Ok(()));
        assert!(alone_passed(&id, false, &one(true)).is_err());
        assert!(
            alone_passed(&id, false, &one(false))
                .unwrap_err()
                .contains("timed out again")
        );
        assert!(alone_passed(&id, true, &Report::default()).is_err());
        let two = Report {
            ran: vec![(id.clone(), true), (pw(&["other"]), true)],
            ..Report::default()
        };
        assert!(alone_passed(&id, true, &two).is_err());
        let other = Report {
            ran: vec![(pw(&["other"]), true)],
            ..Report::default()
        };
        assert!(alone_passed(&id, true, &other).is_err());
    }

    /// Each timeout is re-run twice and counts only when both pass; the first failed re-run ends
    /// it; a real failure is never handed to the re-runner.
    #[test]
    fn settle_reruns_timeouts_twice_and_never_a_real_failure() {
        let t = |n: &str| Failure {
            id: vt(n),
            cause: Cause::Timeout(Signal::VitestTimeout),
            detail: String::new(),
        };
        let judged = Judged {
            timeouts: vec![t(" once"), t(" always"), t(" second")],
            real: vec!["/c/a.test.ts >  wrong: not a timeout".to_owned()],
        };
        let mut calls = Vec::new();
        let out = settle(judged, |id, attempt| {
            let TestId::Vitest { full_name, .. } = id else {
                unreachable!()
            };
            calls.push((full_name.clone(), attempt));
            Ok(match (full_name.as_str(), attempt) {
                (" once", _) => Ok(()),
                (" second", 1) => Ok(()),
                _ => Err("it timed out again (vitest timeout)".to_owned()),
            })
        })
        .unwrap();
        assert_eq!(
            calls,
            vec![
                (" once".to_owned(), 1),
                (" once".to_owned(), 2),
                (" always".to_owned(), 1),
                (" second".to_owned(), 1),
                (" second".to_owned(), 2)
            ]
        );
        assert_eq!(out.flakes, vec![t(" once")]);
        assert_eq!(out.failed.len(), 3, "{:?}", out.failed);
        assert!(out.failed[0].contains("wrong"));
        assert!(out.failed[1].contains("always") && out.failed[1].contains("re-run 1 of 2"));
        assert!(out.failed[2].contains("second") && out.failed[2].contains("re-run 2 of 2"));
    }

    /// The ledger reads back what the steps wrote, refuses a line it cannot read, and the
    /// verdict's suffix is the card's exact form.
    #[test]
    fn the_ledger_round_trips_and_the_note_names_every_flake() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_ledger(d.path()).unwrap(), vec![]);
        assert_eq!(note(&[]), "");
        let f = |suite: &str, id: &str| Flake {
            suite: suite.to_owned(),
            id: id.to_owned(),
            kept: "/k".to_owned(),
        };
        append_ledger(d.path(), &f("e2e", "a")).unwrap();
        append_ledger(d.path(), &f("vitest-app", "b")).unwrap();
        let read = read_ledger(d.path()).unwrap();
        assert_eq!(read, vec![f("e2e", "a"), f("vitest-app", "b")]);
        assert_eq!(note(&read), " (2 flakes re-run: e2e: a, vitest-app: b)");
        assert_eq!(note(&read[..1]), " (1 flakes re-run: e2e: a)");
        std::fs::write(d.path().join(LEDGER), "nonsense\tx\ty\n").unwrap();
        assert!(read_ledger(d.path()).is_err());
        std::fs::write(d.path().join(LEDGER), "e2e\tonly-two\n").unwrap();
        assert!(read_ledger(d.path()).is_err());
    }

    /// A vitest name is matched as a regular expression, so every character it holds is escaped
    /// and the whole name is anchored: no other test can match it.
    #[test]
    fn a_vitest_rerun_names_its_test_exactly() {
        let args = vitest_alone_args(&vt(" d (1+1) [x] a.b $y")).unwrap();
        assert_eq!(
            args,
            s(&[
                "run",
                "--allowOnly=false",
                "/checkout/app/tests/flake-probe.test.ts",
                "--testNamePattern=^ d \\(1\\+1\\) \\[x\\] a\\.b \\$y$"
            ])
        );
        assert!(vitest_alone_args(&pw(&["t"])).is_none());
        assert!(playwright_list_line(&vt("t")).is_none());
        assert!(vt("a\tb").unnameable().is_some());
        assert!(vt("a b").unnameable().is_none());
    }

    const VITEST_FIRST: &str = include_str!("../tests/fixtures/gate_flakes/vitest-first.json");
    const VITEST_RERUN: &str = include_str!("../tests/fixtures/gate_flakes/vitest-rerun-once.json");
    const PW_FIRST: &str = include_str!("../tests/fixtures/gate_flakes/playwright-first.json");
    const PW_RERUN: &str = include_str!("../tests/fixtures/gate_flakes/playwright-rerun-once.json");

    fn doc(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// Real vitest 4.1.11 reports of the probe: two runner timeouts (whose report lines read
    /// `Error: STACK_TRACE_ERROR`, never "timed out") and one wrong value; then the timeout
    /// re-run alone by the arguments this module builds, which ran it and skipped the rest.
    #[test]
    fn a_real_vitest_report_is_read_and_judged() {
        let r = read_vitest(&doc(VITEST_FIRST)).unwrap();
        let file = "/checkout/app/tests/flake-probe.test.ts";
        let id = |n: &str| TestId::Vitest {
            file: file.to_owned(),
            full_name: n.to_owned(),
        };
        let causes: Vec<&Cause> = r.failures.iter().map(|f| &f.cause).collect();
        assert_eq!(causes.len(), 3);
        assert_eq!(*causes[0], Cause::Timeout(Signal::VitestTimeout));
        assert!(matches!(causes[1], Cause::Real(w) if w.contains("expected 2 to be 3")));
        assert_eq!(*causes[2], Cause::Timeout(Signal::VitestTimeout));
        let j = judge("vitest-app", false, &r);
        let names: Vec<String> = j.timeouts.iter().map(|t| t.id.to_string()).collect();
        assert_eq!(
            names,
            vec![
                format!("{file} > flake probe times out on its first run only"),
                format!("{file} > flake probe times out on every run"),
            ]
        );
        assert_eq!(j.real.len(), 1, "{:?}", j.real);
        let once = id("flake probe times out on its first run only");
        assert_eq!(
            vitest_alone_args(&once).unwrap()[3],
            "--testNamePattern=^flake probe times out on its first run only$"
        );
        let rerun = read_vitest(&doc(VITEST_RERUN)).unwrap();
        assert_eq!(alone_passed(&once, true, &rerun), Ok(()));
        assert!(
            alone_passed(&id("flake probe times out on every run"), true, &rerun).is_err(),
            "a re-run that ran another test passed this one"
        );
    }

    /// The `STACK_TRACE_ERROR` reading holds only for the vitest it was read from; a bump must
    /// re-capture the fixtures and re-read the runner before this rule is trusted again.
    #[test]
    fn the_vitest_timeout_form_is_pinned_to_the_vitest_it_was_read_from() {
        let root = crate::workspace_root().unwrap();
        assert_eq!(vitest_pin_problems(&root), Vec::<String>::new());
        let d = tempfile::tempdir().unwrap();
        for (project, v) in [("app", VITEST), ("mobile", "4.2.0")] {
            std::fs::create_dir_all(d.path().join(project)).unwrap();
            std::fs::write(
                d.path().join(project).join("package.json"),
                format!("{{\"devDependencies\": {{\"vitest\": \"{v}\"}}}}"),
            )
            .unwrap();
        }
        let p = vitest_pin_problems(d.path());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("mobile/package.json pins vitest Some(\"4.2.0\")"));
        let lint = std::fs::read_to_string(root.join("xtask/src/workflow_drift.rs")).unwrap();
        assert!(
            lint.contains("gate_flakes::vitest_pin_problems(root)"),
            "ci-job lint no longer holds the vitest pin"
        );
    }

    /// Real Playwright 1.64.1 reports of the probe: `timedOut` twice and a wrong value; then the
    /// timeout re-run alone through the `--test-list` line this module builds.
    #[test]
    fn a_real_playwright_report_is_read_and_judged() {
        let r = read_playwright(&doc(PW_FIRST), "playwright.config.ts").unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let j = judge("playwright.config.ts", false, &r);
        let lines: Vec<String> = j
            .timeouts
            .iter()
            .map(|t| playwright_list_line(&t.id).unwrap())
            .collect();
        assert_eq!(
            lines,
            vec![
                "[desktop-1280x800] › flake-probe.spec.ts › flake probe › times out on its first run only",
                "[desktop-1280x800] › flake-probe.spec.ts › flake probe › times out on every run",
            ]
        );
        assert!(
            j.timeouts
                .iter()
                .all(|t| t.cause == Cause::Timeout(Signal::StatusTimedOut))
        );
        assert_eq!(j.real.len(), 1);
        assert!(
            j.real[0].contains("control fails by a wrong value"),
            "{:?}",
            j.real
        );
        assert!(j.real[0].contains("not a timeout"), "{:?}", j.real);
        let rerun = read_playwright(&doc(PW_RERUN), "playwright.config.ts").unwrap();
        assert_eq!(alone_passed(&j.timeouts[0].id, true, &rerun), Ok(()));
        assert!(alone_passed(&j.timeouts[1].id, true, &rerun).is_err());
        // The same test under another config is another test.
        let other = read_playwright(&doc(PW_RERUN), "playwright.quiet.config.ts").unwrap();
        assert!(alone_passed(&j.timeouts[0].id, true, &other).is_err());
    }

    /// The e2e step runs `pnpm test:e2e`'s own type-check and configs, read from the script, so
    /// the gate's full matrix and the script cannot drift apart.
    #[test]
    fn the_e2e_step_runs_what_the_script_runs() {
        let (tsc, runs) = ci_job::e2e_script(&crate::workspace_root().unwrap()).unwrap();
        assert_eq!(tsc, s(&["--noEmit", "-p", "tsconfig.e2e.json"]));
        let configs: Vec<&str> = runs.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(configs, ci_job::E2E_CONFIGS);
        assert!(runs.iter().all(|(_, other)| other.is_empty()), "{runs:?}");
    }

    #[test]
    fn colour_codes_come_out_and_words_stay() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[39m plain"), "red plain");
        assert_eq!(strip_ansi("no codes"), "no codes");
    }
}
