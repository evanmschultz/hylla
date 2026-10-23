//! The gate's load-flake rule (DL-600 items 2-3): a test that failed only by running out of time
//! is re-run alone, by its exact id, twice, and counts only when both re-runs pass. Any other
//! failure is real and is never re-run. The failed tests come from the tool's own reports, never
//! from its console text, because console wording is not a contract and a report is.
//!
//! The rule fails closed: a report that counts a failure no timed-out test explains, a test that
//! did not run with no skip declared, or an error outside any test is real. A Playwright serial
//! group is re-run whole, because its tests after a failure never ran.
//!
//! `cargo xtask gate-flakes <vitest-app|vitest-mobile|e2e> --run <dir> --keep-in <dir> [-- <args>]`
//! runs one §2.1 recipe step this way. Each confirmed flake goes in `<run>/ledger.tsv`, with the
//! load at its first failure and at each re-run; `gate-flakes note --run <dir>` turns the ledger
//! into the verdict's suffix, and `gate-plan --record --flakes` writes it into the stamp, so
//! `land.py pr` can name every flake in the pull request. `gate-flakes load <label>` prints the
//! machine's load for the recipe's log.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use crate::ci_job;

/// The ledger of confirmed flakes inside a run dir: suite, id, kept evidence and load,
/// tab-separated.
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
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    /// An owned fixture reports its typed bound expiry through the shared wire declaration.
    FixtureBound,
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
            Signal::FixtureBound => "fixture bound expiry",
        })
    }
}

/// Why a failed test failed, as far as re-running is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    Timeout(Signal),
    Real(String),
}

/// One failed test from a report: who, why, when, and the error text for the kept log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub id: TestId,
    pub cause: Cause,
    pub detail: String,
    /// When the failing attempt ended, in milliseconds since the epoch, where the report says.
    pub at: Option<u64>,
}

/// What one report says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Every test that ran to an end, and whether it passed. A skipped test is not here.
    pub ran: Vec<(TestId, bool)>,
    pub failures: Vec<Failure>,
    /// Failures no test id carries: a file that did not load, a hook, an unhandled error, a count
    /// no failed test explains. None can be re-run alone, so each is real.
    pub problems: Vec<String>,
    /// Tests that did not run and declared no skip.
    pub not_run: Vec<TestId>,
    /// Each Playwright test in serial mode that was not skipped by declaration, with the
    /// locations of the serial suites it sits in.
    pub serial: Vec<(TestId, Vec<String>)>,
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

/// The first line of `text`, colour codes out.
fn first_line(text: &str) -> String {
    strip_ansi(text)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

/// Whether `text` holds `before`, then one or more digits, then `after`.
fn has_count(text: &str, before: &str, after: &str) -> bool {
    text.match_indices(before).any(|(at, _)| {
        let rest = &text[at + before.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(after)
    })
}

fn fixture_bound_signal(message: &str) -> Option<Signal> {
    static MARKER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let protocol: serde_json::Value =
            serde_json::from_str(include_str!("../../app/tests/fixture-bound-protocol.json"))
                .expect("fixture bound wire declaration");
        protocol["timeout"]
            .as_str()
            .expect("timeout marker")
            .to_owned()
    });
    let marker = MARKER.as_str();
    let line = first_line(message);
    let message = line.strip_prefix("Error: ").unwrap_or(&line);
    message
        .strip_prefix(marker)
        .is_some_and(|rest| rest.starts_with(": "))
        .then_some(Signal::FixtureBound)
}

/// The timeout one Playwright error message shows, if it shows one.
pub fn playwright_signal(message: &str) -> Option<Signal> {
    let text = strip_ansi(message);
    let first = first_line(&text);
    let words = first.strip_prefix("Error: ").unwrap_or(&first);
    let assertion_header = words.starts_with("expect(") || words.starts_with("Expected:");
    let assertion = assertion_header
        && text.lines().any(|l| {
            l.trim()
                .strip_prefix("Timeout:")
                .map(str::trim_start)
                .and_then(|r| r.strip_suffix("ms"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        });
    if let Some(signal) = fixture_bound_signal(&text) {
        Some(signal)
    } else if assertion {
        Some(Signal::AssertionDeadline)
    } else if (first.starts_with("TimeoutError: ") || words.starts_with("Timeout "))
        && has_count(&first, "Timeout ", "ms exceeded")
    {
        Some(Signal::WaitDeadline)
    } else if (words.starts_with("Test timeout of ") || words.starts_with('"'))
        && (has_count(&first, "timeout of ", "ms") || has_count(&first, "Timeout of ", "ms"))
    {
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
    let runner_budgets: Vec<String> = if status == "timedOut" {
        errors
            .iter()
            .filter_map(|error| {
                let line = first_line(&strip_ansi(error));
                let words = line.strip_prefix("Error: ").unwrap_or(&line);
                let count = words
                    .strip_prefix("Test timeout of ")?
                    .strip_suffix("ms exceeded.")?;
                (!count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| words.to_owned())
            })
            .collect()
    } else {
        Vec::new()
    };
    let signals: Vec<Option<Signal>> = errors
        .iter()
        .map(|e| {
            playwright_signal(e).or_else(|| {
                let text = strip_ansi(e);
                let line = first_line(&text);
                let words = line.strip_prefix("Error: ").unwrap_or(&line);
                let press_budget = words.strip_prefix("locator.press: ");
                (status == "timedOut"
                    && (text.contains(TIMEOUT_TEARDOWN)
                        || press_budget.is_some_and(|budget| {
                            runner_budgets.iter().any(|runner| runner == budget)
                        })))
                .then_some(Signal::StatusTimedOut)
            })
        })
        .collect();
    if let Some(at) = signals.iter().position(Option::is_none) {
        return Cause::Real(format!(
            "{status}: not a timeout: {}",
            first_line(&errors[at])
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
/// `stack || message`, and vitest 4.1.12's `makeTimeoutError` gives the timeout the stack it
/// captured when the test was defined, without swapping its message in, so the words "timed out"
/// never reach the report. No other error in that runner starts its stack with this line: its
/// fixture and suite-hook errors put their own message first (`@vitest/runner`
/// `chunk-artifact.js`). [`VITEST`] holds the version this was read from.
const VITEST_TIMEOUT_STACK: &str = "Error: STACK_TRACE_ERROR";

/// The vitest whose reports this module was read from, in both projects: the JSON report's
/// timeout line, and the Reporter API the gate's second report uses.
pub const VITEST: &str = "4.1.12";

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
                 vitest {VITEST}'s JSON report and Reporter API: re-capture \
                 xtask/tests/fixtures/gate_flakes/vitest-*.json, re-read how it records a timeout \
                 and what xtask/src/gate_flakes_vitest_reporter.mjs reads, then move VITEST"
            )),
            Err(e) => out.push(format!("{}: {e}", path.display())),
        }
    }
    out
}

/// The timeout one vitest failure message shows, if it shows one. vitest records `stack ||
/// message`, so the words are on the first line, after the error's name.
pub fn vitest_signal(message: &str) -> Option<Signal> {
    if let Some(signal) = fixture_bound_signal(message) {
        return Some(signal);
    }
    let first = first_line(message);
    if first == VITEST_TIMEOUT_STACK {
        return Some(Signal::VitestTimeout);
    }
    // vitest raises its timeouts as a plain `Error`; another error type saying the same words is
    // the test's own, and not the runner's clock.
    let words = first.strip_prefix("Error: ").unwrap_or(&first);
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
            None => return Cause::Real(format!("not a timeout: {}", first_line(m))),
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

fn count(doc: &Value, field: &str) -> Result<u64> {
    doc[field]
        .as_u64()
        .with_context(|| format!("not a vitest JSON report: no `{field}` count"))
}

/// vitest's JSON report (`--reporter=json`, Jest's shape), checked against its own counts. The
/// report has no field for an error outside a test, so every failed suite it counts must sit
/// above a failed test, and a run that did not succeed must hold one; the rest is real.
pub fn read_vitest_json(doc: &Value) -> Result<Report> {
    let files = doc["testResults"]
        .as_array()
        .context("not a vitest JSON report: no `testResults` array")?;
    let mut r = Report::default();
    // Each failed test makes its file and every describe above it a failed suite.
    let mut explained = std::collections::BTreeSet::new();
    for f in files {
        let file = f["name"]
            .as_str()
            .context("a vitest test file without `name`")?
            .to_owned();
        let tests = f["assertionResults"]
            .as_array()
            .with_context(|| format!("{file}: no `assertionResults` array"))?;
        explained.insert((file.clone(), Vec::new()));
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
                    let above = strings(&t["ancestorTitles"]);
                    for n in 1..=above.len() {
                        explained.insert((file.clone(), above[..n].to_vec()));
                    }
                    let messages = strings(&t["failureMessages"]);
                    r.ran.push((id.clone(), false));
                    r.failures.push(Failure {
                        cause: classify_vitest(&messages),
                        detail: strip_ansi(&messages.join("\n\n")),
                        id,
                        at: None,
                    });
                }
                "skipped" | "todo" => {}
                // `pending` is a test that was queued or running when the run ended.
                _ => r.not_run.push(id),
            }
        }
        let message = f["message"].as_str().unwrap_or("").trim();
        if !message.is_empty() {
            r.problems.push(format!(
                "{file} failed outside any test: {}",
                first_line(message)
            ));
        }
    }
    let failed_tests = count(doc, "numFailedTests")?;
    if failed_tests != r.failures.len() as u64 {
        r.problems.push(format!(
            "the report counts {failed_tests} failed test(s) and lists {}",
            r.failures.len()
        ));
    }
    // A file with no failed test explains no suite.
    let explained = explained
        .iter()
        .filter(|(file, above)| {
            r.failures.iter().any(|x| match &x.id {
                TestId::Vitest { file: f, .. } => f == file,
                TestId::Playwright { .. } => false,
            }) || !above.is_empty()
        })
        .count() as u64;
    let failed_suites = count(doc, "numFailedTestSuites")?;
    if failed_suites != explained {
        r.problems.push(format!(
            "the report counts {failed_suites} failed suite(s), and its failed tests explain \
             {explained}: a hook, a file or a suite failed outside any test"
        ));
    }
    let success = doc["success"]
        .as_bool()
        .context("not a vitest JSON report: no `success`")?;
    if !success && failed_tests == 0 && failed_suites == 0 {
        r.problems
            .push("the run did not succeed, and the report names no failure".to_owned());
    }
    Ok(r)
}

/// The gate's second vitest report ([`VITEST_REPORTER`]): an error outside any test, an
/// unhandled error, or an interrupted run is real, and both reports must describe one run. Sets
/// each failure's time from it.
fn read_vitest_extra(extra: &Value, r: &mut Report) -> Result<()> {
    let reason = extra["reason"]
        .as_str()
        .context("not the gate's vitest report: no `reason`")?;
    if reason != "passed" && reason != "failed" {
        r.problems.push(format!("the run ended {reason}"));
    }
    let unhandled = extra["unhandled"]
        .as_array()
        .context("not the gate's vitest report: no `unhandled` list")?;
    for e in unhandled {
        r.problems.push(format!(
            "an unhandled error: {}",
            first_line(e.as_str().unwrap_or("(not a string)"))
        ));
    }
    let modules = extra["modules"]
        .as_array()
        .context("not the gate's vitest report: no `modules` list")?;
    let mut ends = BTreeMap::new();
    let mut failed = 0;
    let mut files = Vec::new();
    for m in modules {
        let id = m["id"]
            .as_str()
            .context("the gate's vitest report: a module without `id`")?;
        files.push(id.to_owned());
        for e in strings(&m["errors"]) {
            r.problems
                .push(format!("{id} failed outside any test: {}", first_line(&e)));
        }
        for s in m["suites"].as_array().into_iter().flatten() {
            for e in strings(&s["errors"]) {
                r.problems.push(format!(
                    "{id} > {} failed outside any test: {}",
                    s["name"].as_str().unwrap_or("?"),
                    first_line(&e)
                ));
            }
        }
        for t in m["tests"].as_array().into_iter().flatten() {
            if t["state"].as_str() == Some("failed") {
                failed += 1;
                if let (Some(name), Some(end)) = (t["name"].as_str(), t["end"].as_f64()) {
                    ends.insert((id.to_owned(), name.to_owned()), end as u64);
                }
            }
        }
    }
    let unknown = r
        .ran
        .iter()
        .map(|(id, _)| id)
        .chain(&r.not_run)
        .any(|id| match id {
            TestId::Vitest { file, .. } => !files.contains(file),
            TestId::Playwright { .. } => true,
        });
    if failed != r.failures.len() || unknown {
        r.problems.push(format!(
            "the two vitest reports disagree: {failed} failed test(s) in the gate's report, {} in \
             the JSON report",
            r.failures.len()
        ));
    }
    for f in &mut r.failures {
        if let TestId::Vitest { file, full_name } = &f.id {
            f.at = ends.get(&(file.clone(), full_name.clone())).copied();
        }
    }
    Ok(())
}

/// Both vitest reports of one run, read together.
pub fn read_vitest(doc: &Value, extra: &Value) -> Result<Report> {
    let mut r = read_vitest_json(doc)?;
    read_vitest_extra(extra, &mut r)?;
    Ok(r)
}

/// Milliseconds since the epoch of an ISO 8601 UTC time as Playwright writes it,
/// `2026-10-20T18:47:09.747Z`.
pub fn iso_ms(s: &str) -> Option<u64> {
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let shape = s.len() == 24
        && s.as_bytes()[4] == b'-'
        && s.as_bytes()[7] == b'-'
        && s.as_bytes()[10] == b'T'
        && s.as_bytes()[19] == b'.'
        && s.ends_with('Z');
    if !shape {
        return None;
    }
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, min, sec, ms) = (num(11, 13)?, num(14, 16)?, num(17, 19)?, num(20, 23)?);
    // Days from 1970-01-01 to y-m-d in the proleptic Gregorian calendar (H. Hinnant).
    let yy = if m <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from((((days * 24 + h) * 60 + min) * 60 + sec) * 1000 + ms).ok()
}

/// Playwright's JSON report (`--reporter=json`): files, then describe suites, then specs, then one
/// test per project, then one result per attempt.
pub fn read_playwright(doc: &Value, config: &str) -> Result<Report> {
    let suites = doc["suites"]
        .as_array()
        .context("not a Playwright JSON report: no `suites` array")?;
    let mut r = Report::default();
    for e in doc["errors"].as_array().into_iter().flatten() {
        r.problems.push(format!(
            "{config}: run error: {}",
            first_line(e["message"].as_str().unwrap_or("(no message)"))
        ));
    }
    for s in suites {
        walk_playwright(s, &[], config, &mut r)?;
    }
    Ok(r)
}

/// The annotations of a test and of each of its attempts.
fn annotations(test: &Value) -> Vec<&Value> {
    let attempts = test["results"].as_array().into_iter().flatten();
    test["annotations"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(attempts.flat_map(|x| x["annotations"].as_array().into_iter().flatten()))
        .collect()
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
            let notes = annotations(test);
            let declared_skip = notes
                .iter()
                .any(|a| matches!(a["type"].as_str(), Some("skip" | "fixme")));
            let serial: Vec<String> = notes
                .iter()
                .filter(|a| a["type"].as_str() == Some("serial"))
                .map(|a| {
                    let l = &a["location"];
                    format!("{}:{}:{}", l["file"], l["line"], l["column"])
                })
                .collect();
            if !serial.is_empty() && !declared_skip {
                let mut serial = serial;
                serial.sort();
                serial.dedup();
                r.serial.push((id.clone(), serial));
            }
            let results = test["results"].as_array().cloned().unwrap_or_default();
            match test["status"].as_str() {
                Some("skipped") if declared_skip => {}
                // Skipped with no skip declared: a serial group or a hook stopped it.
                Some("skipped") => r.not_run.push(id),
                Some("expected") => r.ran.push((id, true)),
                Some("unexpected" | "flaky") => {
                    let mut cause = None;
                    let mut at = None;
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
                        if at.is_none() {
                            at = x["startTime"]
                                .as_str()
                                .and_then(iso_ms)
                                .map(|t| t + x["duration"].as_u64().unwrap_or(0));
                        }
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
                        at,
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

/// The serial groups of one report, each as its tests in report order. Tests that share a serial
/// suite in one config and project are one group; a nested serial suite joins its outer one,
/// because Playwright stops the outermost serial suite at its first failure.
pub fn serial_groups(serial: &[(TestId, Vec<String>)]) -> Vec<Vec<TestId>> {
    let key = |id: &TestId, loc: &str| match id {
        TestId::Playwright {
            config, project, ..
        } => format!("{config}\u{0}{project}\u{0}{loc}"),
        TestId::Vitest { .. } => String::new(),
    };
    let mut groups: Vec<(Vec<String>, Vec<TestId>)> = Vec::new();
    for (id, locs) in serial {
        let keys: Vec<String> = locs.iter().map(|l| key(id, l)).collect();
        let hits: Vec<usize> = groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.0.iter().any(|k| keys.contains(k)))
            .map(|(i, _)| i)
            .collect();
        let Some((&at, later)) = hits.split_first() else {
            groups.push((keys, vec![id.clone()]));
            continue;
        };
        // Later groups this test joins fold into the first, from the back so indices hold.
        for &i in later.iter().rev() {
            let (k, ids) = groups.remove(i);
            groups[at].0.extend(k);
            groups[at].1.extend(ids);
        }
        groups[at].0.extend(keys);
        groups[at].1.push(id.clone());
    }
    groups.into_iter().map(|(_, ids)| ids).collect()
}

/// What is re-run alone: one test, or a whole serial group, sent by the timeout that names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub ids: Vec<TestId>,
    pub first: Failure,
}

impl Unit {
    /// How the log, the ledger and the verdict name it.
    pub fn label(&self) -> String {
        match self.ids.len() {
            1 => self.first.id.to_string(),
            n => format!("{} (its serial group of {n}, re-run whole)", self.first.id),
        }
    }
}

/// A first run, judged: what to re-run, and every real failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judged {
    pub timeouts: Vec<Unit>,
    pub real: Vec<String>,
}

/// Splits a first run's failures. The exit status and the report must agree: a failing exit with
/// no failure in the report, or a passing exit over failed tests, is a run nobody can read, so it
/// is real. A serial group whose failures are all timeouts is re-run whole; a group whose failure
/// is real makes the tests it stopped real too.
pub fn judge(what: &str, exit_ok: bool, report: &Report) -> Judged {
    let mut j = Judged {
        real: report.problems.clone(),
        ..Judged::default()
    };
    let groups = serial_groups(&report.serial);
    let group_of = |id: &TestId| groups.iter().position(|g| g.contains(id));
    let mut failed_in: Vec<Vec<&Failure>> = vec![Vec::new(); groups.len()];
    let mut stopped_in: Vec<Vec<&TestId>> = vec![Vec::new(); groups.len()];
    for f in &report.failures {
        match (group_of(&f.id), &f.cause, f.id.unnameable()) {
            (Some(g), _, _) => failed_in[g].push(f),
            (None, Cause::Timeout(_), None) => j.timeouts.push(Unit {
                ids: vec![f.id.clone()],
                first: f.clone(),
            }),
            (None, Cause::Timeout(_), Some(why)) => {
                j.real.push(format!("{}: timed out, but {why}", f.id));
            }
            (None, Cause::Real(why), _) => j.real.push(format!("{}: {why}", f.id)),
        }
    }
    for id in &report.not_run {
        match group_of(id) {
            Some(g) => stopped_in[g].push(id),
            None => j
                .real
                .push(format!("{id}: did not run, and declares no skip")),
        }
    }
    for ((group, failed), stopped) in groups.iter().zip(failed_in).zip(stopped_in) {
        let Some(first) = failed.first() else {
            for id in stopped {
                j.real.push(format!(
                    "{id}: did not run, and no test of its serial group failed"
                ));
            }
            continue;
        };
        let mut why: Vec<String> = failed
            .iter()
            .filter_map(|f| match &f.cause {
                Cause::Real(why) => Some(format!("{}: {why}", f.id)),
                Cause::Timeout(_) => None,
            })
            .collect();
        why.extend(group.iter().filter_map(|id| {
            id.unnameable()
                .map(|w| format!("{id}: its serial group timed out, but {w}"))
        }));
        if why.is_empty() {
            j.timeouts.push(Unit {
                ids: group.clone(),
                first: (*first).clone(),
            });
            continue;
        }
        j.real.extend(why);
        for id in stopped {
            j.real.push(format!(
                "{id}: did not run after {} failed in its serial group, and that group is no flake",
                first.id
            ));
        }
    }
    let quiet = report.failures.is_empty() && report.problems.is_empty();
    if !exit_ok && quiet && report.not_run.is_empty() {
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

/// Whether a re-run ran exactly `unit`'s tests, alone, and every one passed.
pub fn alone_passed(
    unit: &Unit,
    exit_ok: bool,
    report: &Report,
) -> std::result::Result<(), String> {
    if let Some(p) = report.problems.first() {
        return Err(p.clone());
    }
    if let Some(id) = report.not_run.first() {
        return Err(format!("{id} did not run"));
    }
    if let Some(f) = report.failures.first() {
        let who = if unit.ids.len() == 1 {
            "it".to_owned()
        } else {
            f.id.to_string()
        };
        return Err(match &f.cause {
            Cause::Timeout(s) => format!("{who} timed out again ({s})"),
            Cause::Real(why) => format!("{who} failed: {why}"),
        });
    }
    let mut want = unit.ids.clone();
    want.sort();
    let mut got: Vec<TestId> = report.ran.iter().map(|(t, _)| t.clone()).collect();
    got.sort();
    if got.is_empty() {
        return Err("no test ran: the id selected nothing".to_owned());
    }
    if got != want || report.ran.iter().any(|(_, passed)| !passed) {
        return Err(format!(
            "the run did not hold exactly this test or group: {}",
            got.iter()
                .map(TestId::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if !exit_ok {
        return Err("it passed, but the run exited non-zero".to_owned());
    }
    Ok(())
}

/// How many times a timed-out test is re-run alone. Both must pass (DL-600 item 2).
pub const RERUNS: u32 = 2;

/// What re-running a step's timeouts came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// Timed out, then passed alone every time: load flakes, each owed a card.
    pub flakes: Vec<Unit>,
    /// Every real failure, a failed re-run included.
    pub failed: Vec<String>,
}

/// Re-runs each unit alone up to [`RERUNS`] times through `rerun(unit, attempt)`. A failed attempt
/// ends that unit's re-runs: it can no longer pass both. Real failures are carried, never re-run.
pub fn settle(
    judged: Judged,
    mut rerun: impl FnMut(&Unit, u32) -> Result<std::result::Result<(), String>>,
) -> Result<Settled> {
    let mut out = Settled {
        failed: judged.real,
        ..Settled::default()
    };
    'units: for u in judged.timeouts {
        for attempt in 1..=RERUNS {
            if let Err(why) = rerun(&u, attempt)? {
                out.failed.push(format!(
                    "{}: timed out, then re-run {attempt} of {RERUNS} alone failed: {why}",
                    u.label()
                ));
                continue 'units;
            }
        }
        out.flakes.push(u);
    }
    Ok(out)
}

/// One machine load reading: the 1- and 5-minute load averages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    pub one: f64,
    pub five: f64,
}

impl fmt::Display for Load {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "load1 {:.2} load5 {:.2}", self.one, self.five)
    }
}

/// The first two numbers of a load-average line: `sysctl -n vm.loadavg` prints `{ 1.5 2.5 3.5 }`,
/// and `/proc/loadavg` prints `1.5 2.5 3.5 1/200 4321`.
pub fn parse_loadavg(text: &str) -> Option<Load> {
    let mut nums = text
        .split_whitespace()
        .filter(|w| *w != "{" && *w != "}")
        .map(str::parse::<f64>);
    let one = nums.next()?.ok()?;
    let five = nums.next()?.ok()?;
    let sane = |x: f64| x.is_finite() && x >= 0.0;
    (sane(one) && sane(five)).then_some(Load { one, five })
}

/// The machine's load now.
pub fn load_now() -> Result<Load> {
    let text = if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/loadavg").context("reading /proc/loadavg")?
    } else {
        let o = Command::new("/usr/sbin/sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .context("running `sysctl -n vm.loadavg`")?;
        if !o.status.success() {
            bail!("`sysctl -n vm.loadavg` exited {}", o.status);
        }
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    parse_loadavg(&text).with_context(|| format!("not a load average: {text:?}"))
}

/// How often the load is read while a step's first run goes on.
const SAMPLE_EVERY: Duration = Duration::from_secs(5);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The load, read every [`SAMPLE_EVERY`] while a step's first run goes on, so each failure can be
/// matched to the load at its own moment.
/// Load readings, each with when it was taken in milliseconds since the epoch.
type Samples = Vec<(u64, Load)>;

struct Sampler {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<Samples>>>,
}

/// A step that ends early stops its sampler too.
impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Sampler {
    fn start() -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut out = Vec::new();
            loop {
                out.push((now_ms(), load_now()?));
                let next = Instant::now() + SAMPLE_EVERY;
                while Instant::now() < next {
                    if flag.load(Ordering::Relaxed) {
                        return Ok(out);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        });
        Sampler {
            stop,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Result<Samples> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread
            .take()
            .context("the load sampler was already joined")?
            .join()
            .map_err(|_| anyhow!("the load sampler panicked"))?
    }
}

/// The reading in force at `at`: the last taken at or before it, else the first.
pub fn load_at(samples: &[(u64, Load)], at: u64) -> Option<Load> {
    samples
        .iter()
        .rev()
        .find(|(t, _)| *t <= at)
        .or(samples.first())
        .map(|(_, l)| *l)
}

/// One confirmed flake as the ledger holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flake {
    pub suite: String,
    pub id: String,
    pub kept: String,
    /// The load at its first failure and at each re-run.
    pub load: String,
}

impl Flake {
    /// How the verdict names it: its step, then its id.
    pub fn label(&self) -> String {
        format!("{}: {}", self.suite, self.id)
    }

    /// How the stamp and the pull request name it: its label and the load it ran under.
    pub fn record(&self) -> String {
        format!("{} ({})", self.label(), self.load)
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
            [suite, id, kept, load]
                if Suite::parse(suite).is_some() && !id.is_empty() && !load.is_empty() =>
            {
                Ok(Flake {
                    suite: (*suite).to_owned(),
                    id: (*id).to_owned(),
                    kept: (*kept).to_owned(),
                    load: (*load).to_owned(),
                })
            }
            _ => bail!(
                "{}: a line that is not `suite\\tid\\tkept\\tload`: {l:?}",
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
    writeln!(fh, "{}\t{}\t{}\t{}", f.suite, f.id, f.kept, f.load)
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

/// The reporter that writes the gate's second vitest report, through vitest's Reporter API.
const VITEST_REPORTER: &str = include_str!("gate_flakes_vitest_reporter.mjs");

/// The environment variable that names the second report's file for [`VITEST_REPORTER`].
const VITEST_REPORT_VAR: &str = "GATE_FLAKES_VITEST_REPORT";

/// The arguments the gate adds so vitest writes its JSON report to `out`, and the gate's own
/// report through `reporter`, beside its console.
fn vitest_report_args(out: &Path, reporter: &Path) -> Vec<String> {
    vec![
        "--reporter=default".to_owned(),
        "--reporter=json".to_owned(),
        format!("--outputFile.json={}", out.display()),
        format!("--reporter={}", reporter.display()),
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
        let dir = self.keep_in.join(format!(
            "hylla-evidence-flake-{}-{head}-{}-{}",
            self.suite.name(),
            now_ms() / 1000,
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

/// One vitest run with its JSON report at `out` and the gate's own beside it: the exit and both
/// reports read together.
fn run_vitest(p: &Place, args: &[String], out: &Path) -> Result<(bool, Result<Report>)> {
    let dir = p.root.join(p.suite.dir());
    let bin = dir.join("node_modules/.bin/vitest");
    let reporter = p.work.join("gate-reporter.mjs");
    std::fs::write(&reporter, VITEST_REPORTER)
        .with_context(|| format!("writing {}", reporter.display()))?;
    let extra = out.with_extension("gate.json");
    let mut c = Command::new(&bin);
    c.args(args)
        .args(vitest_report_args(out, &reporter))
        .env(VITEST_REPORT_VAR, &extra)
        .current_dir(&dir);
    let ok = status_ok(&mut c, &format!("{} {}", bin.display(), args.join(" ")))?;
    let report = read_json(out).and_then(|d| {
        let x = read_json(&extra).context("the gate's second vitest report")?;
        read_vitest(&d, &x)
    });
    Ok((ok, report))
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

/// A config's name as one file name: `tests/fixtures/x/a.config.ts` is `tests-fixtures-x-a`.
fn stem(config: &str) -> String {
    config
        .trim_end_matches(".ts")
        .trim_end_matches(".config")
        .replace(['/', '\\'], "-")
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
    let sampler = Sampler::start();
    let judged_all = match suite {
        Suite::VitestApp | Suite::VitestMobile => {
            let out = p.work.join("first.json");
            let (ok, report) = run_vitest(&p, args, &out)?;
            first_reports.push(out.with_extension("gate.json"));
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
    let samples = sampler.finish()?;
    // vitest names files by absolute path; the ledger, the stamp and a pull request name them
    // from the checkout's root, which reads the same on every machine.
    let prefix = format!("{}/", root.display());
    let shown = |s: String| s.replacen(&prefix, "", 1);
    println!(
        "gate-flakes: {}: {} to re-run alone, {} real failure(s)",
        suite.name(),
        judged_all.timeouts.len(),
        judged_all.real.len()
    );
    for r in &judged_all.real {
        println!("gate-flakes: REAL, never re-run: {}", shown(r.clone()));
    }
    // The load at each unit's first failure, then at the start of each of its re-runs.
    let mut loads: Vec<Vec<String>> = Vec::new();
    if !judged_all.timeouts.is_empty() {
        let kept = p.kept()?;
        for f in &first_reports {
            if let Some(name) = f.file_name() {
                std::fs::copy(f, kept.join(name))
                    .with_context(|| format!("keeping {}", f.display()))?;
            }
        }
        for (n, u) in judged_all.timeouts.iter().enumerate() {
            let Cause::Timeout(signal) = &u.first.cause else {
                bail!("{}: sent to re-run with no timeout", u.label());
            };
            let at = u.first.at.unwrap_or_else(now_ms);
            let load = load_at(&samples, at).context("no load was read during the first run")?;
            loads.push(vec![format!("first failure {load}")]);
            let log = kept.join(format!("{}-first-failure.txt", n + 1));
            std::fs::write(
                &log,
                format!(
                    "test: {}\nsignal: {signal}\n{load} at the first failure\n\n{}\n",
                    u.label(),
                    u.first.detail
                ),
            )
            .with_context(|| format!("writing {}", log.display()))?;
            println!(
                "gate-flakes: TIMEOUT, re-run alone {RERUNS}x: {} ({signal}; {load} at the first \
                 failure)",
                shown(u.label())
            );
        }
    }
    let units: Vec<Unit> = judged_all.timeouts.clone();
    let mut n = 0;
    let settled = settle(judged_all, |unit, attempt| {
        n += 1;
        let load = load_now()?;
        if let Some(at) = units.iter().position(|u| u == unit) {
            loads[at].push(format!("re-run {attempt} {load}"));
        }
        println!(
            "gate-flakes: re-run {attempt} of {RERUNS} alone, {load}: {}",
            shown(unit.label())
        );
        let out = p.work.join(format!("rerun-{n}.json"));
        let (ok, report) = match &unit.first.id {
            TestId::Vitest { .. } => {
                let a = vitest_alone_args(&unit.first.id).context("a vitest id")?;
                let got = run_vitest(&p, &a, &out)?;
                if let Some(k) = &p.kept {
                    // The second report is evidence beside the first; its absence is already
                    // in the verdict below.
                    let _ = std::fs::copy(
                        out.with_extension("gate.json"),
                        k.join(format!("rerun-{n}.gate.json")),
                    );
                }
                got
            }
            TestId::Playwright { config, .. } => {
                let list = p.work.join(format!("rerun-{n}.list"));
                let lines: Vec<String> = unit
                    .ids
                    .iter()
                    .map(|id| playwright_list_line(id).context("a Playwright id"))
                    .collect::<Result<_>>()?;
                std::fs::write(&list, format!("{}\n", lines.join("\n")))
                    .with_context(|| format!("writing {}", list.display()))?;
                let (_, other) = extras
                    .iter()
                    .find(|(c, _)| c == config)
                    .with_context(|| format!("{config} is no config this step ran"))?;
                let mut a = other.clone();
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
            Ok(r) => alone_passed(unit, ok, &r),
            Err(e) => Err(format!("its report cannot be read: {e:#}")),
        };
        println!(
            "gate-flakes: re-run {attempt} of {RERUNS} alone: {}: {}",
            shown(unit.label()),
            match &verdict {
                Ok(()) => "passed".to_owned(),
                Err(why) => format!("FAILED: {why}"),
            }
        );
        Ok(verdict)
    })?;
    for f in &settled.flakes {
        let kept = p.kept()?;
        let at = units
            .iter()
            .position(|u| u == f)
            .context("a flake that was never sent to re-run")?;
        let flake = Flake {
            suite: suite.name().to_owned(),
            id: shown(f.label()),
            kept: kept.display().to_string(),
            load: loads[at].join("; "),
        };
        append_ledger(&p.run, &flake)?;
        let signal = match &f.first.cause {
            Cause::Timeout(s) => s.to_string(),
            Cause::Real(_) => String::new(),
        };
        println!(
            "GATE_FLAKE_CARD: {} `{}` timed out under load ({signal}; {}) and passed alone \
             {RERUNS} times; first failure kept in {}. It needs a card: make it fast and \
             deterministic, never a raised timeout (DL-600).",
            suite.name(),
            flake.id,
            flake.load,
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
     --keep-in <dir> [-- <vitest args>] | note --run <dir> | load <label>";

/// `cargo xtask gate-flakes`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    if let [what, label] = args
        && what == "load"
    {
        println!("gate-load: {label}: {}", load_now()?);
        return Ok(());
    }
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

    fn timeout(id: TestId) -> Failure {
        Failure {
            id,
            cause: Cause::Timeout(Signal::VitestTimeout),
            detail: String::new(),
            at: None,
        }
    }

    fn one(f: &Failure) -> Unit {
        Unit {
            ids: vec![f.id.clone()],
            first: f.clone(),
        }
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

    /// The vite-warm-entry ordering test at load1 26-31 (batch gate 7f053f435): its outer budget
    /// ran out while its nested runner's setup expired. Read as the nested runner's text, the
    /// expiry is no evidence and the attempt is real; raised by the spec as the typed expiry it
    /// read from the nested run's own report, it is a timeout. The spec's own tests prove it
    /// raises the one for an expiry and keeps any other failure real.
    #[test]
    fn a_nested_setup_expiry_counts_only_when_raised_as_the_typed_expiry() {
        let budget = "Test timeout of 30000ms exceeded.";
        let as_text = "Error: [vite-warm-entry] owned browser event=process acquired; pid=65839; \
             elapsed=171ms; load1=26.822265625\n[vite-warm-entry] desktop http://127.0.0.1:62869: \
             FAILED; stage=shell readiness; duration=30002ms; bound=30000ms FixtureBoundExpired \
             [Error]: HYLLA_FIXTURE_BOUND_EXPIRED: warm-entry operation exceeded 30000ms\n\n  \
             191 |     releaseEntry();";
        assert!(matches!(
            classify_playwright("timedOut", &s(&[budget, as_text])),
            Cause::Real(why) if why.contains("not a timeout")
                && why.contains("[vite-warm-entry] owned browser event=process acquired")
        ));
        let typed = "Error: HYLLA_FIXTURE_BOUND_EXPIRED: nested runner: fixture bound expiry: \
             Vite setup failed";
        assert_eq!(
            classify_playwright("timedOut", &s(&[budget, typed])),
            Cause::Timeout(Signal::StatusTimedOut)
        );
        assert_eq!(
            classify_playwright("failed", &s(&[typed])),
            Cause::Timeout(Signal::FixtureBound)
        );
    }

    #[test]
    fn wrapped_warm_entry_expiry_is_a_timeout_but_assertions_are_real() {
        let expiry = "Error: phone Vite (app) failed: [vite-warm-entry] phone-desktop: FAILED; stage=shell readiness; duration=30006ms; bound=30000ms — warm-entry operation exceeded 30000ms";
        assert!(matches!(
            classify_playwright("failed", &s(&[expiry])),
            Cause::Real(_)
        ));
        let marked = format!("Error: HYLLA_FIXTURE_BOUND_EXPIRED: {expiry}");
        assert_eq!(
            classify_playwright("failed", &s(&[&marked])),
            Cause::Timeout(Signal::FixtureBound)
        );
        assert_eq!(
            classify_vitest(&s(&[&marked])),
            Cause::Timeout(Signal::FixtureBound)
        );
        for real in [
            format!("Error: assertion failed\n{marked}"),
            format!("Error: reported {marked}"),
            "TypeError: HYLLA_FIXTURE_BOUND_EXPIRED: foreign".to_owned(),
            "Error: HYLLA_FIXTURE_BOUND_EXPIRED_extra: foreign".to_owned(),
            "x\nTimeout: 5000ms\n".to_owned(),
            "Error: phone failed\nAggregateError: mixed\nTimeoutError: locator.waitFor: Timeout 30000ms exceeded.\nError: assertion failed".to_owned(),
        ] {
            assert!(matches!(
                classify_playwright("failed", &s(&[&real])),
                Cause::Real(_)
            ));
            assert!(matches!(classify_vitest(&s(&[&real])), Cause::Real(_)));
        }
        assert!(matches!(
            classify_playwright("failed", &s(&[&marked, "Error: expected 2 to be 3"])),
            Cause::Real(_)
        ));
        assert!(matches!(
            classify_vitest(&s(&[&marked, "Error: expected 2 to be 3"])),
            Cause::Real(_)
        ));
        assert!(matches!(
            classify_playwright(
                "failed",
                &s(&["Error: phone Vite (app) failed: AssertionError: expected 2 to be 3"])
            ),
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

    #[test]
    fn locator_press_budget_companion_requires_matching_runner_timeout() {
        let budget = "Test timeout of 30000ms exceeded.".to_owned();
        let press = "Error: locator.press: Test timeout of 30000ms exceeded.\nCall log:\n  - waiting for getByLabel('Max input tokens')".to_owned();
        assert_eq!(
            classify_playwright("timedOut", &[budget.clone(), press.clone()]),
            Cause::Timeout(Signal::StatusTimedOut)
        );
        for status in ["failed", "interrupted"] {
            assert!(matches!(
                classify_playwright(status, &[budget.clone(), press.clone()]),
                Cause::Real(_)
            ));
        }
        for bad in [
            "Error: locator.press: Test timeout of 40000ms exceeded.",
            "Error: locator.press: Test timeout of 30000ms exceeded. TypeError",
            "Error: locator.press: Test timeout of ms exceeded.",
            "Error: diagnostic\nlocator.press: Test timeout of 30000ms exceeded.",
        ] {
            assert!(
                matches!(
                    classify_playwright("timedOut", &[budget.clone(), bad.to_owned()]),
                    Cause::Real(_)
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            classify_playwright("timedOut", std::slice::from_ref(&press)),
            Cause::Real(_)
        ));
        for real in [
            "expect(received).toBe(expected)\nExpected: 3\nReceived: 2",
            "Error: Element is not attached to the DOM",
            "Error: entry HTTP 503",
            "TypeError: missing field",
        ] {
            for errors in [
                vec![real.to_owned(), budget.clone(), press.clone()],
                vec![budget.clone(), press.clone(), real.to_owned()],
            ] {
                assert!(
                    matches!(classify_playwright("timedOut", &errors), Cause::Real(_)),
                    "{real}"
                );
            }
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
            classify_playwright(
                "failed",
                &["expect(locator).toBeVisible()\nTimeout: 5000ms\n".to_owned()]
            ),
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

    #[test]
    fn fixture_marker_survives_report_reading_without_hiding_real_errors() {
        let marker = "Error: HYLLA_FIXTURE_BOUND_EXPIRED: phone setup";
        for (errors, timeout) in [
            (vec![marker], true),
            (vec![marker, "Error: expected 2 to be 3"], false),
            (
                vec![
                    "Error: phone failed\nTimeoutError: Timeout 30000ms exceeded\nAssertionError: bad",
                ],
                false,
            ),
        ] {
            let errors: Vec<_> = errors
                .iter()
                .map(|message| serde_json::json!({"message": message}))
                .collect();
            let doc = pw_report(serde_json::json!([{
                "projectName": "mobile-375x667", "status": "unexpected", "results": [{
                    "status": "failed", "retry": 0, "errors": errors
                }]
            }]));
            let report = read_playwright(&doc, "playwright.config.ts").unwrap();
            let judged = judge("e2e", false, &report);
            assert_eq!(judged.timeouts.len(), usize::from(timeout));
            assert_eq!(judged.real.is_empty(), timeout);
        }
    }

    /// Describe titles nest under the file; a test skipped by declaration is not counted, and
    /// one skipped with none did not run; a flaky one is a failure, judged by its failed attempt.
    #[test]
    fn a_playwright_report_names_each_test_by_its_whole_path() {
        let doc = pw_report(serde_json::json!([
            {"projectName": "desktop-1280x800", "status": "unexpected", "results": [
                {"status": "timedOut", "retry": 0, "startTime": "2026-10-20T18:47:09.747Z",
                 "duration": 2002, "errors": [{"message": "Test timeout of 3000ms exceeded."}]}
            ]},
            {"projectName": "mobile-375x667", "status": "skipped", "results": [{"status": "skipped", "errors": []}]},
            {"projectName": "webkit-375x667", "status": "skipped", "annotations": [{"type": "fixme"}],
             "results": [{"status": "skipped", "errors": []}]},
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
        assert_eq!(r.not_run, vec![id("mobile-375x667")]);
        assert_eq!(r.failures.len(), 2);
        assert_eq!(r.failures[0].cause, Cause::Timeout(Signal::StatusTimedOut));
        assert_eq!(r.failures[0].at, Some(1_792_522_029_747 + 2002));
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
            r.problems,
            vec!["c: run error: Timed out waiting 900000ms from config.webServer.".to_owned()]
        );
        assert!(read_playwright(&serde_json::json!({}), "c").is_err());
        let mut odd = pw_report(serde_json::json!([{"projectName": "p", "status": "weird"}]));
        assert_eq!(read_playwright(&odd, "c").unwrap().problems.len(), 1);
        odd["suites"][0]["suites"][0]["specs"][0]["tests"][0]["status"] = "expected".into();
        assert_eq!(read_playwright(&odd, "c").unwrap().ran.len(), 1);
    }

    /// A file that failed outside any test cannot be re-run alone, so it is real; so is a failed
    /// suite no failed test explains.
    #[test]
    fn a_vitest_report_names_tests_and_file_failures() {
        let doc = serde_json::json!({"numFailedTests": 1, "numFailedTestSuites": 3, "success": false,
            "testResults": [
            {"name": "/c/a.test.ts", "status": "failed", "message": "", "assertionResults": [
                {"fullName": "d t", "ancestorTitles": ["d"], "status": "failed", "failureMessages": ["Error: Test timed out in 1000ms."]},
                {"fullName": "d u", "ancestorTitles": ["d"], "status": "passed", "failureMessages": []},
                {"fullName": "d v", "ancestorTitles": ["d"], "status": "skipped", "failureMessages": []},
                {"fullName": "d w", "ancestorTitles": ["d"], "status": "todo", "failureMessages": []},
                {"fullName": "d x", "ancestorTitles": ["d"], "status": "pending", "failureMessages": []}
            ]},
            {"name": "/c/b.test.ts", "status": "failed", "message": "Failed to load url ./x", "assertionResults": []}
        ]});
        let r = read_vitest_json(&doc).unwrap();
        assert_eq!(r.ran.len(), 2);
        assert_eq!(r.failures.len(), 1);
        assert_eq!(r.failures[0].cause, Cause::Timeout(Signal::VitestTimeout));
        assert_eq!(
            r.not_run,
            vec![TestId::Vitest {
                file: "/c/a.test.ts".to_owned(),
                full_name: "d x".to_owned()
            }]
        );
        assert_eq!(r.problems.len(), 2, "{:?}", r.problems);
        assert!(r.problems[0].contains("Failed to load url"));
        assert!(r.problems[1].contains("3 failed suite(s)") && r.problems[1].contains("explain 2"));
        let mut counted = doc.clone();
        counted["numFailedTestSuites"] = 2.into();
        counted["numFailedTests"] = 2.into();
        let p = read_vitest_json(&counted).unwrap().problems;
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[1].contains("counts 2 failed test(s) and lists 1"),
            "{p:?}"
        );
        let quiet = serde_json::json!({"numFailedTests": 0, "numFailedTestSuites": 0,
            "success": false, "testResults": []});
        assert_eq!(
            read_vitest_json(&quiet).unwrap().problems,
            vec!["the run did not succeed, and the report names no failure".to_owned()]
        );
        let mut fine = quiet.clone();
        fine["success"] = true.into();
        assert_eq!(read_vitest_json(&fine).unwrap(), Report::default());
        for field in ["numFailedTests", "numFailedTestSuites", "success"] {
            let mut gone = fine.clone();
            gone.as_object_mut().unwrap().remove(field);
            assert!(read_vitest_json(&gone).is_err(), "{field}");
        }
        assert!(read_vitest_json(&serde_json::json!({"numTotalTests": 0})).is_err());
    }

    /// Exit and report must agree, and a timeout that cannot be named alone is real.
    #[test]
    fn judge_keeps_only_nameable_timeouts_and_refuses_disagreement() {
        let t = timeout(vt(" t"));
        let wrong = Failure {
            cause: Cause::Real("not a timeout: expected 2 to be 3".to_owned()),
            ..timeout(vt(" w"))
        };
        let r = Report {
            ran: vec![(vt(" t"), false), (vt(" w"), false)],
            failures: vec![t.clone(), wrong],
            ..Report::default()
        };
        let j = judge("vitest-app", false, &r);
        assert_eq!(j.timeouts, vec![one(&t)]);
        assert_eq!(
            j.real,
            vec![format!("{}: not a timeout: expected 2 to be 3", vt(" w"))]
        );
        assert_eq!(judge("x", true, &Report::default()), Judged::default());
        assert_eq!(
            judge("x", false, &Report::default()).real,
            vec!["x exited non-zero, and its report names no failed test".to_owned()]
        );
        let stopped = Report {
            not_run: vec![vt(" n")],
            ..Report::default()
        };
        assert_eq!(
            judge("x", false, &stopped).real,
            vec![format!("{}: did not run, and declares no skip", vt(" n"))]
        );
        let problem = Report {
            problems: vec!["p".to_owned()],
            ..Report::default()
        };
        assert_eq!(judge("x", false, &problem).real, vec!["p".to_owned()]);
        let only_timeout = Report {
            ran: vec![(vt(" t"), false)],
            failures: vec![t.clone()],
            ..Report::default()
        };
        assert_eq!(
            judge("x", true, &only_timeout).real,
            vec!["x exited 0, and its report names 1 failed test(s)".to_owned()]
        );
        let unnameable = Failure {
            id: pw(&["a › b"]),
            ..t
        };
        let r = Report {
            failures: vec![unnameable],
            ..Report::default()
        };
        let j = judge("e2e", false, &r);
        assert!(
            j.timeouts.is_empty() && j.real[0].contains("delimiter"),
            "{j:?}"
        );
    }

    /// A re-run counts only when it ran exactly this test or group, alone, and all passed.
    #[test]
    fn a_rerun_passes_only_alone_and_green() {
        let id = pw(&["flake probe", "t"]);
        let f = Failure {
            cause: Cause::Timeout(Signal::StatusTimedOut),
            ..timeout(id.clone())
        };
        let unit = one(&f);
        let ran = |passed: bool| Report {
            ran: vec![(id.clone(), passed)],
            failures: if passed { vec![] } else { vec![f.clone()] },
            ..Report::default()
        };
        assert_eq!(alone_passed(&unit, true, &ran(true)), Ok(()));
        assert_eq!(
            alone_passed(&unit, false, &ran(true)),
            Err("it passed, but the run exited non-zero".to_owned())
        );
        assert_eq!(
            alone_passed(&unit, false, &ran(false)),
            Err("it timed out again (status timedOut)".to_owned())
        );
        let real = Report {
            failures: vec![Failure {
                cause: Cause::Real("wrong".to_owned()),
                ..f.clone()
            }],
            ..ran(false)
        };
        assert_eq!(
            alone_passed(&unit, false, &real),
            Err("it failed: wrong".to_owned())
        );
        assert_eq!(
            alone_passed(&unit, true, &Report::default()),
            Err("no test ran: the id selected nothing".to_owned())
        );
        let two = Report {
            ran: vec![(id.clone(), true), (pw(&["other"]), true)],
            ..Report::default()
        };
        assert!(alone_passed(&unit, true, &two).is_err());
        let other = Report {
            ran: vec![(pw(&["other"]), true)],
            ..Report::default()
        };
        assert!(alone_passed(&unit, true, &other).is_err());
        let failed_quietly = Report {
            ran: vec![(id.clone(), false)],
            ..Report::default()
        };
        assert!(alone_passed(&unit, true, &failed_quietly).is_err());
        let stopped = Report {
            not_run: vec![pw(&["other"])],
            ..ran(true)
        };
        assert!(
            alone_passed(&unit, true, &stopped)
                .unwrap_err()
                .ends_with("did not run")
        );
        let problem = Report {
            problems: vec!["an unhandled error: x".to_owned()],
            ..ran(true)
        };
        assert_eq!(
            alone_passed(&unit, true, &problem),
            Err("an unhandled error: x".to_owned())
        );
        // A group names the test that failed again.
        let group = Unit {
            ids: vec![id.clone(), pw(&["other"])],
            first: f.clone(),
        };
        let again = Report {
            failures: vec![Failure {
                id: pw(&["other"]),
                ..f.clone()
            }],
            ..two.clone()
        };
        assert!(
            alone_passed(&group, false, &again)
                .unwrap_err()
                .contains("other timed out again")
        );
        assert_eq!(alone_passed(&group, true, &two), Ok(()));
    }

    /// Each unit is re-run twice and counts only when both pass; the first failed re-run ends it;
    /// a real failure is never handed to the re-runner.
    #[test]
    fn settle_reruns_timeouts_twice_and_never_a_real_failure() {
        let t = |n: &str| one(&timeout(vt(n)));
        let judged = Judged {
            timeouts: vec![t(" once"), t(" always"), t(" second")],
            real: vec!["/c/a.test.ts >  wrong: not a timeout".to_owned()],
        };
        let mut calls = Vec::new();
        let out = settle(judged, |u, attempt| {
            let TestId::Vitest { full_name, .. } = &u.first.id else {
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
        let err = settle(
            Judged {
                timeouts: vec![t(" x")],
                real: vec![],
            },
            |_, _| bail!("spawn failed"),
        );
        assert!(err.is_err());
    }

    /// The ledger reads back what the steps wrote, refuses a line or a file it cannot read, and
    /// the verdict's suffix is the card's exact form; the stamp's form adds the load.
    #[test]
    fn the_ledger_round_trips_and_the_note_names_every_flake() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_ledger(d.path()).unwrap(), vec![]);
        assert_eq!(note(&[]), "");
        let f = |suite: &str, id: &str| Flake {
            suite: suite.to_owned(),
            id: id.to_owned(),
            kept: "/k".to_owned(),
            load: "first failure load1 9.00 load5 8.00".to_owned(),
        };
        append_ledger(d.path(), &f("e2e", "a")).unwrap();
        append_ledger(d.path(), &f("vitest-app", "b")).unwrap();
        let read = read_ledger(d.path()).unwrap();
        assert_eq!(read, vec![f("e2e", "a"), f("vitest-app", "b")]);
        assert_eq!(note(&read), " (2 flakes re-run: e2e: a, vitest-app: b)");
        assert_eq!(note(&read[..1]), " (1 flakes re-run: e2e: a)");
        assert_eq!(
            read[0].record(),
            "e2e: a (first failure load1 9.00 load5 8.00)"
        );
        for bad in [
            "nonsense\tx\ty\tz\n",
            "e2e\tonly-two\n",
            "e2e\ta\t/k\n",
            "e2e\t\t/k\tl\n",
            "e2e\ta\t/k\t\n",
        ] {
            std::fs::write(d.path().join(LEDGER), bad).unwrap();
            assert!(read_ledger(d.path()).is_err(), "{bad:?}");
        }
        let unreadable = tempfile::tempdir().unwrap();
        std::fs::create_dir(unreadable.path().join(LEDGER)).unwrap();
        assert!(
            read_ledger(unreadable.path()).is_err(),
            "a ledger that cannot be read read as no flakes"
        );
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
        assert!(pw(&["a\nb"]).unnameable().is_some());
    }

    const VITEST_FIRST: &str = include_str!("../tests/fixtures/gate_flakes/vitest-first.json");
    const VITEST_RERUN: &str = include_str!("../tests/fixtures/gate_flakes/vitest-rerun-once.json");
    const PW_FIRST: &str = include_str!("../tests/fixtures/gate_flakes/playwright-first.json");
    const PW_RERUN: &str = include_str!("../tests/fixtures/gate_flakes/playwright-rerun-once.json");

    fn doc(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// Real vitest 4.1.12 JSON reports of a probe: two runner timeouts (whose report lines read
    /// `Error: STACK_TRACE_ERROR`, never "timed out") and one wrong value; then the timeout
    /// re-run alone by the arguments this module builds, which ran it and skipped the rest.
    #[test]
    fn a_real_vitest_report_is_read_and_judged() {
        let r = read_vitest_json(&doc(VITEST_FIRST)).unwrap();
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
        let names: Vec<String> = j.timeouts.iter().map(Unit::label).collect();
        assert_eq!(
            names,
            vec![
                format!("{file} > flake probe times out on its first run only"),
                format!("{file} > flake probe times out on every run"),
            ]
        );
        assert_eq!(j.real.len(), 1, "{:?}", j.real);
        let once = one(&timeout(id("flake probe times out on its first run only")));
        assert_eq!(
            vitest_alone_args(&once.first.id).unwrap()[3],
            "--testNamePattern=^flake probe times out on its first run only$"
        );
        let rerun = read_vitest_json(&doc(VITEST_RERUN)).unwrap();
        assert_eq!(alone_passed(&once, true, &rerun), Ok(()));
        assert!(
            alone_passed(
                &one(&timeout(id("flake probe times out on every run"))),
                true,
                &rerun
            )
            .is_err(),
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

    /// Real Playwright 1.64.1 reports of a probe: `timedOut` twice and a wrong value; then the
    /// timeout re-run alone through the `--test-list` line this module builds.
    #[test]
    fn a_real_playwright_report_is_read_and_judged() {
        let r = read_playwright(&doc(PW_FIRST), "playwright.config.ts").unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let j = judge("playwright.config.ts", false, &r);
        let lines: Vec<String> = j
            .timeouts
            .iter()
            .map(|t| playwright_list_line(&t.first.id).unwrap())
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
                .all(|t| t.first.cause == Cause::Timeout(Signal::StatusTimedOut))
        );
        assert_eq!(j.real.len(), 1);
        assert!(
            j.real[0].contains("control fails by a wrong value"),
            "{:?}",
            j.real
        );
        assert!(j.real[0].contains("not a timeout"), "{:?}", j.real);
        let rerun = read_playwright(&doc(PW_RERUN), "playwright.config.ts").unwrap();
        assert_eq!(alone_passed(&j.timeouts[0], true, &rerun), Ok(()));
        assert!(alone_passed(&j.timeouts[1], true, &rerun).is_err());
        // The same test under another config is another test.
        let other = read_playwright(&doc(PW_RERUN), "playwright.quiet.config.ts").unwrap();
        assert!(alone_passed(&j.timeouts[0], true, &other).is_err());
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
        let stems: Vec<String> = configs.iter().map(|c| stem(c)).collect();
        let mut unique = stems.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            stems.len(),
            "two configs share a report: {stems:?}"
        );
        assert!(stems.iter().all(|s| !s.contains('/')), "{stems:?}");
    }

    #[test]
    fn colour_codes_come_out_and_words_stay() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[39m plain"), "red plain");
        assert_eq!(strip_ansi("no codes"), "no codes");
        assert_eq!(strip_ansi("a[b] c\u{1b}d"), "a[b] c\u{1b}d");
    }

    #[test]
    fn signals_name_themselves() {
        let all = [
            (Signal::StatusTimedOut, "status timedOut"),
            (Signal::AssertionDeadline, "assertion deadline"),
            (Signal::WaitDeadline, "wait deadline"),
            (Signal::TimeBudget, "time budget"),
            (Signal::VitestTimeout, "vitest timeout"),
            (Signal::VitestWait, "vitest wait"),
        ];
        for (s, want) in all {
            assert_eq!(s.to_string(), want);
        }
    }

    /// Load averages as macOS and Linux print them, and the reading in force at a moment.
    #[test]
    fn the_load_is_read_and_matched_to_its_moment() {
        assert_eq!(
            parse_loadavg("{ 2.47 2.67 2.86 }\n"),
            Some(Load {
                one: 2.47,
                five: 2.67
            })
        );
        assert_eq!(
            parse_loadavg("0.52 0.58 0.59 1/389 12345\n"),
            Some(Load {
                one: 0.52,
                five: 0.58
            })
        );
        for bad in [
            "", "{ }", "{ 1.0 }", "a b c", "-1 2 3", "NaN 1 1", "1 inf 1",
        ] {
            assert_eq!(parse_loadavg(bad), None, "{bad:?}");
        }
        let l = |x: f64| Load { one: x, five: x };
        assert_eq!(
            Load {
                one: 1.234,
                five: 20.0
            }
            .to_string(),
            "load1 1.23 load5 20.00"
        );
        let samples = [(100, l(1.0)), (200, l(2.0)), (300, l(3.0))];
        assert_eq!(load_at(&samples, 250), Some(l(2.0)));
        assert_eq!(load_at(&samples, 200), Some(l(2.0)));
        assert_eq!(load_at(&samples, 999), Some(l(3.0)));
        assert_eq!(load_at(&samples, 50), Some(l(1.0)));
        assert_eq!(load_at(&[], 50), None);
        let now = load_now().unwrap();
        assert!(now.one >= 0.0 && now.five >= 0.0);
        let sampler = Sampler::start();
        std::thread::sleep(Duration::from_millis(100));
        let got = sampler.finish().unwrap();
        assert_eq!(
            got.len(),
            1,
            "one reading at the start, the next after {SAMPLE_EVERY:?}"
        );
        assert!(got[0].0 > 1_700_000_000_000 && got[0].0 <= now_ms());
        // A step that ends early drops its sampler, which must stop reading.
        let early = Sampler::start();
        let flag = Arc::clone(&early.stop);
        drop(early);
        assert!(
            flag.load(Ordering::Relaxed),
            "a dropped sampler kept reading"
        );
    }

    #[test]
    fn playwright_times_are_read_as_utc() {
        for (s, want) in [
            ("1970-01-01T00:00:00.000Z", Some(0)),
            ("2026-10-20T18:47:09.747Z", Some(1_792_522_029_747)),
            ("2000-02-29T23:59:59.999Z", Some(951_868_799_999)),
            ("2024-12-31T12:00:00.000Z", Some(1_735_646_400_000)),
            ("2100-03-01T00:00:00.000Z", Some(4_107_542_400_000)),
            ("2026-10-20 18:47:09.747Z", None),
            ("2026-10-20T18:47:09.747", None),
            ("2026-10-20T18:47:09Z", None),
            ("2026/10-20T18:47:09.747Z", None),
            ("2026-10/20T18:47:09.747Z", None),
            ("2026-10-20T18:47:09,747Z", None),
            ("2026-10-20T18:47:09.747X", None),
            ("1969-12-31T23:59:59.999Z", None),
            ("2026-1x-20T18:47:09.747Z", None),
        ] {
            assert_eq!(iso_ms(s), want, "{s}");
        }
    }

    const VITEST_PROBES: &str = include_str!("../tests/fixtures/gate_flakes/vitest-probes.json");
    const PW_PROBES: &str = include_str!("../tests/fixtures/gate_flakes/playwright-probes.json");

    /// One real captured report, by its key in a probes fixture.
    fn probe(set: &str, key: &str) -> Value {
        let all: Value = serde_json::from_str(set).unwrap();
        let v = all[key].clone();
        assert!(!v.is_null(), "no probe report {key}");
        v
    }

    fn vitest_probe_report(name: &str) -> Report {
        read_vitest(
            &probe(VITEST_PROBES, &format!("{name}-first")),
            &probe(VITEST_PROBES, &format!("{name}-first-extra")),
        )
        .unwrap()
    }

    /// Real vitest 4.1.12 reports of the four probes whose failure sits outside any test, read
    /// with the gate's second report: each names that failure, and none is a flake.
    #[test]
    fn a_vitest_failure_outside_a_test_is_real() {
        let probes = "/checkout/probes/vitest";
        for (name, want) in [
            (
                "before-all-timeout",
                vec![
                    "the report counts 3 failed suite(s), and its failed tests explain 2: a hook, \
                     a file or a suite failed outside any test"
                        .to_owned(),
                    format!(
                        "{probes}/before-all-timeout.test.mjs > hooked failed outside any test: \
                         Error: Hook timed out in 1000ms."
                    ),
                ],
            ),
            (
                "after-all-timeout",
                vec![format!(
                    "{probes}/after-all-timeout.test.mjs > both failed outside any test: Error: \
                     Hook timed out in 1000ms."
                )],
            ),
            (
                "before-all-value",
                vec![
                    "the report counts 3 failed suite(s), and its failed tests explain 2: a hook, \
                     a file or a suite failed outside any test"
                        .to_owned(),
                    format!(
                        "{probes}/before-all-value.test.mjs > hooked failed outside any test: \
                         AssertionError: expected 2 to be 3 // Object.is equality"
                    ),
                ],
            ),
            (
                "unhandled",
                vec!["an unhandled error: Error: an unhandled error after the test".to_owned()],
            ),
        ] {
            let r = vitest_probe_report(name);
            assert_eq!(r.problems, want, "{name}");
            assert_eq!(r.failures.len(), 1, "{name}");
            assert!(r.failures[0].at.is_some(), "{name}: no failure time");
            let j = judge("vitest-app", false, &r);
            assert_eq!(j.real, want, "{name}");
        }
        let clean = vitest_probe_report("timeout-once");
        assert!(clean.problems.is_empty(), "{:?}", clean.problems);
        assert_eq!(clean.failures[0].at, Some(1_792_650_780_593));
        assert_eq!(judge("v", false, &clean).timeouts.len(), 1);
    }

    /// The two vitest reports must describe one run: a second report that is missing, from
    /// another run, or interrupted is real.
    #[test]
    fn the_two_vitest_reports_must_agree() {
        let first = probe(VITEST_PROBES, "timeout-once-first");
        let extra = probe(VITEST_PROBES, "timeout-once-first-extra");
        let other = probe(VITEST_PROBES, "timeout-once-rerun-extra");
        let p = read_vitest(&first, &other).unwrap().problems;
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("the two vitest reports disagree"), "{p:?}");
        let mut elsewhere = extra.clone();
        elsewhere["modules"][0]["id"] = "/elsewhere.test.mjs".into();
        assert_eq!(read_vitest(&first, &elsewhere).unwrap().problems.len(), 1);
        let mut stopped = extra.clone();
        stopped["reason"] = "interrupted".into();
        assert_eq!(
            read_vitest(&first, &stopped).unwrap().problems,
            vec!["the run ended interrupted".to_owned()]
        );
        let mut module = extra.clone();
        module["modules"][0]["errors"] = serde_json::json!(["SyntaxError: x\nmore"]);
        assert_eq!(
            read_vitest(&first, &module).unwrap().problems,
            vec![
                "/checkout/probes/vitest/timeout-once.test.mjs failed outside any test: \
                  SyntaxError: x"
                    .to_owned()
            ]
        );
        for field in ["reason", "unhandled", "modules"] {
            let mut gone = extra.clone();
            gone.as_object_mut().unwrap().remove(field);
            assert!(read_vitest(&first, &gone).is_err(), "{field}");
        }
        let mut no_id = extra.clone();
        no_id["modules"][0].as_object_mut().unwrap().remove("id");
        assert!(read_vitest(&first, &no_id).is_err());
    }

    fn pw_probe(key: &str) -> Report {
        read_playwright(&probe(PW_PROBES, key), "playwright.config.ts").unwrap()
    }

    fn pid(project: &str, file: &str, titles: &[&str]) -> TestId {
        TestId::Playwright {
            config: "playwright.config.ts".to_owned(),
            project: project.to_owned(),
            file: file.to_owned(),
            titles: s(titles),
        }
    }

    /// Real Playwright 1.64.1 reports: a serial group whose first test timed out is one unit per
    /// project, the tests it stopped included; a nested serial suite joins the file's.
    #[test]
    fn a_timed_out_serial_group_is_one_unit() {
        let r = pw_probe("serial-timeout-first");
        assert_eq!(r.not_run.len(), 4);
        let j = judge("playwright.config.ts", false, &r);
        assert!(j.real.is_empty(), "{:?}", j.real);
        let group = |p: &str| -> Vec<TestId> {
            ["first times out once", "second", "third"]
                .iter()
                .map(|t| pid(p, "serial-timeout.spec.ts", &["serial group", t]))
                .collect()
        };
        let ids: Vec<Vec<TestId>> = j.timeouts.iter().map(|u| u.ids.clone()).collect();
        assert_eq!(
            ids,
            vec![group("desktop-1280x800"), group("mobile-375x667")]
        );
        assert_eq!(
            j.timeouts[0].label(),
            "playwright.config.ts [desktop-1280x800] › serial-timeout.spec.ts › serial group › \
             first times out once (its serial group of 3, re-run whole)"
        );
        let whole = pw_probe("serial-timeout-rerun-desktop");
        assert_eq!(alone_passed(&j.timeouts[0], true, &whole), Ok(()));
        assert!(alone_passed(&j.timeouts[1], true, &whole).is_err());
        let partial = pw_probe("serial-timeout-rerun-partial");
        assert!(
            alone_passed(&j.timeouts[0], true, &partial)
                .unwrap_err()
                .starts_with("the run did not hold exactly this test or group")
        );
        let nested = judge("c", false, &pw_probe("nested-serial-first"));
        assert!(nested.real.is_empty(), "{:?}", nested.real);
        let titles: Vec<String> = nested.timeouts[0]
            .ids
            .iter()
            .map(|id| playwright_list_line(id).unwrap())
            .collect();
        assert_eq!(
            titles,
            vec![
                "[desktop-1280x800] › nested-serial.spec.ts › file-level a",
                "[desktop-1280x800] › nested-serial.spec.ts › file-level d",
                "[desktop-1280x800] › nested-serial.spec.ts › inner › b times out once",
                "[desktop-1280x800] › nested-serial.spec.ts › inner › c",
            ]
        );
        assert_eq!(
            alone_passed(
                &nested.timeouts[0],
                true,
                &pw_probe("nested-serial-rerun-desktop")
            ),
            Ok(())
        );
    }

    /// A serial group whose first failure is real is no flake, and the tests it stopped are
    /// real too; a test that did not run outside serial mode is real; a declared skip is fine.
    #[test]
    fn a_stopped_test_is_real_unless_its_group_timed_out() {
        let j = judge("c", false, &pw_probe("serial-value-first"));
        assert!(j.timeouts.is_empty());
        assert_eq!(j.real.len(), 4, "{:?}", j.real);
        assert!(j.real[0].contains("first fails by value: failed: not a timeout"));
        assert!(j.real[1].ends_with(
            "serial group › second: did not run after playwright.config.ts [desktop-1280x800] › \
             serial-value.spec.ts › serial group › first fails by value failed in its serial \
             group, and that group is no flake"
        ));
        let j = judge("c", false, &pw_probe("hook-timeout-first"));
        assert_eq!(j.timeouts.len(), 2);
        assert_eq!(
            j.real,
            vec![
                format!(
                    "{}: did not run, and declares no skip",
                    pid(
                        "desktop-1280x800",
                        "hook-timeout.spec.ts",
                        &["hooked", "two"]
                    )
                ),
                format!(
                    "{}: did not run, and declares no skip",
                    pid("mobile-375x667", "hook-timeout.spec.ts", &["hooked", "two"])
                ),
            ]
        );
        let r = pw_probe("unannotated-skip-first");
        let stopped: Vec<String> = r.not_run.iter().map(TestId::to_string).collect();
        assert_eq!(
            stopped,
            vec![
                "playwright.config.ts [desktop-1280x800] › unannotated-skip.spec.ts › hooked › two",
                "playwright.config.ts [mobile-375x667] › unannotated-skip.spec.ts › hooked › two",
            ],
            "a declared skip, fixme or run-time skip counted as a test that did not run"
        );
        // A serial test that did not run, in a group where nothing failed, is real.
        let mut lone = pw_probe("serial-timeout-rerun-desktop");
        lone.ran.pop();
        let third = pid(
            "desktop-1280x800",
            "serial-timeout.spec.ts",
            &["serial group", "third"],
        );
        lone.not_run.push(third.clone());
        assert_eq!(
            judge("c", false, &lone).real,
            vec![format!(
                "{third}: did not run, and no test of its serial group failed"
            )]
        );
        // A group with a test that cannot be named alone cannot be re-run.
        let mut odd = pw_probe("serial-timeout-first");
        for (id, _) in &mut odd.serial {
            if let TestId::Playwright { titles, .. } = id
                && titles.last().is_some_and(|t| t == "third")
            {
                titles.push("a › b".to_owned());
            }
        }
        let j = judge("c", false, &odd);
        assert!(j.timeouts.is_empty(), "{:?}", j.timeouts);
        assert!(
            j.real.iter().any(|w| w.contains("delimiter")),
            "{:?}",
            j.real
        );
    }

    /// A checkout whose vitest, Playwright and tsc are scripts that log their arguments and hand
    /// back real captured reports in a planned order, so `step` runs whole on real report bytes.
    struct Fake {
        dir: tempfile::TempDir,
    }

    const FAKE_TOOL: &str = r#"#!/bin/sh
root=$(cd "$(dirname "$0")/../../.." && pwd)
tool=$(basename "$0")
printf '%s\n' "$tool $*" >> "$root/calls.log"
k=$(grep -c "^$tool " "$root/calls.log")
plan="$root/plan/$tool-$k"
if ! test -f "$plan"; then
  test "$tool" = tsc && exit 0
  echo "fake $tool: no plan $plan" >&2; exit 97
fi
REPORT=""; EXTRA=""; CODE=0
. "$plan"
out=""
for a in "$@"; do case "$a" in --outputFile.json=*) out="${a#--outputFile.json=}";; esac; done
if test -n "${PLAYWRIGHT_JSON_OUTPUT_FILE:-}"; then out="$PLAYWRIGHT_JSON_OUTPUT_FILE"; fi
if test -n "$REPORT"; then cp "$REPORT" "$out"; fi
if test -n "$EXTRA" && test -n "${GATE_FLAKES_VITEST_REPORT:-}"; then cp "$EXTRA" "$GATE_FLAKES_VITEST_REPORT"; fi
prev=""
for a in "$@"; do case "$prev" in --test-list) cp "$a" "$root/plan/$tool-$k.list.seen";; esac; prev="$a"; done
exit "$CODE"
"#;

    impl Fake {
        /// `e2e` is the app's `test:e2e` script.
        fn new(e2e: &str) -> Fake {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            for (pkg, tools) in [
                ("app", &["vitest", "playwright", "tsc"][..]),
                ("mobile", &["vitest"][..]),
            ] {
                let bin = dir.path().join(pkg).join("node_modules/.bin");
                std::fs::create_dir_all(&bin).unwrap();
                for t in tools {
                    let p = bin.join(t);
                    std::fs::write(&p, FAKE_TOOL).unwrap();
                    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                }
            }
            std::fs::write(
                dir.path().join("app/package.json"),
                serde_json::json!({"scripts": {"test:e2e": e2e}}).to_string(),
            )
            .unwrap();
            std::fs::create_dir_all(dir.path().join("plan")).unwrap();
            Fake { dir }
        }

        fn root(&self) -> &Path {
            self.dir.path()
        }

        /// The `k`th call of `tool` writes `report` (and `extra`, the gate's second vitest
        /// report) and exits `code`.
        fn plan(&self, tool: &str, k: usize, report: &Value, extra: Option<&Value>, code: i32) {
            let plan = self.root().join("plan");
            let r = plan.join(format!("{tool}-{k}.report.json"));
            std::fs::write(&r, report.to_string()).unwrap();
            let mut text = format!("REPORT='{}'\nCODE={code}\n", r.display());
            if let Some(x) = extra {
                let e = plan.join(format!("{tool}-{k}.extra.json"));
                std::fs::write(&e, x.to_string()).unwrap();
                text.push_str(&format!("EXTRA='{}'\n", e.display()));
            }
            std::fs::write(plan.join(format!("{tool}-{k}")), text).unwrap();
        }

        /// The `k`th call of `tool` writes nothing and exits `code`.
        fn plan_silent(&self, tool: &str, k: usize, code: i32) {
            std::fs::write(
                self.root().join("plan").join(format!("{tool}-{k}")),
                format!("CODE={code}\n"),
            )
            .unwrap();
        }

        fn calls(&self) -> Vec<String> {
            std::fs::read_to_string(self.root().join("calls.log"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }

        /// The `--test-list` the `k`th call of `tool` was given.
        fn list_seen(&self, tool: &str, k: usize) -> Vec<String> {
            std::fs::read_to_string(self.root().join(format!("plan/{tool}-{k}.list.seen")))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }

        fn run_dir(&self) -> PathBuf {
            self.root().join("run")
        }

        fn keep(&self) -> PathBuf {
            self.root().join("keep")
        }

        fn step(&self, suite: Suite, args: &[&str]) -> Result<()> {
            let run = self.run_dir();
            std::fs::create_dir_all(&run).unwrap();
            step(self.root(), suite, &run, &self.keep(), &s(args))
        }

        /// The one evidence dir the step kept, with the names of the files in it.
        fn kept(&self) -> (PathBuf, Vec<String>) {
            let dirs: Vec<PathBuf> = std::fs::read_dir(self.keep())
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            assert_eq!(dirs.len(), 1, "{dirs:?}");
            let mut names: Vec<String> = std::fs::read_dir(&dirs[0])
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            (dirs[0].clone(), names)
        }
    }

    /// Plans a vitest probe: its first run, then its timed-out test alone, passing, twice.
    fn vitest_probe(fake: &Fake, tool: &str, name: &str) {
        let first = probe(VITEST_PROBES, &format!("{name}-first"));
        let extra = probe(VITEST_PROBES, &format!("{name}-first-extra"));
        fake.plan(tool, 1, &first, Some(&extra), 1);
        for k in [2, 3] {
            let r = probe(VITEST_PROBES, &format!("{name}-rerun"));
            let x = probe(VITEST_PROBES, &format!("{name}-rerun-extra"));
            fake.plan(tool, k, &r, Some(&x), 0);
        }
    }

    const E2E_ONE: &str = "tsc -p x && playwright test";

    /// A failure outside any test beside a timed-out test fails the step, even when the timed-out
    /// test then passes alone: vitest's JSON report alone cannot show these four.
    #[test]
    fn a_vitest_failure_outside_a_test_fails_beside_a_timeout() {
        let mut passed = Vec::new();
        for name in [
            "before-all-timeout",
            "after-all-timeout",
            "before-all-value",
            "unhandled",
        ] {
            let fake = Fake::new(E2E_ONE);
            vitest_probe(&fake, "vitest", name);
            match fake.step(Suite::VitestApp, &["run"]) {
                Ok(()) => passed.push(name),
                Err(e) => assert!(
                    format!("{e:#}").contains("outside any test")
                        || format!("{e:#}").contains("an unhandled error"),
                    "{name}: {e:#}"
                ),
            }
        }
        assert_eq!(passed, Vec::<&str>::new(), "these steps passed");
    }

    /// The timeout-once probe through the whole step: it is re-run alone twice, both pass, and
    /// the ledger, the evidence and the log name it with the load it ran under.
    #[test]
    fn a_vitest_timeout_that_passes_alone_twice_is_a_flake() {
        let fake = Fake::new(E2E_ONE);
        vitest_probe(&fake, "vitest", "timeout-once");
        fake.step(Suite::VitestApp, &["run"]).unwrap();
        let calls = fake.calls();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(calls[0].starts_with("vitest run --reporter=default --reporter=json"));
        for c in &calls[1..] {
            assert!(
                c.starts_with(
                    "vitest run --allowOnly=false /checkout/probes/vitest/timeout-once.test.mjs \
                     --testNamePattern=^probe times out once$ --reporter=default"
                ),
                "{c}"
            );
            assert!(c.contains("gate-reporter.mjs"), "{c}");
        }
        let flakes = read_ledger(&fake.run_dir()).unwrap();
        assert_eq!(flakes.len(), 1);
        assert_eq!(
            flakes[0].label(),
            "vitest-app: /checkout/probes/vitest/timeout-once.test.mjs > probe times out once"
        );
        let parts: Vec<&str> = flakes[0].load.split("; ").collect();
        assert_eq!(parts.len(), 3, "{}", flakes[0].load);
        assert!(parts[0].starts_with("first failure load1 "), "{parts:?}");
        assert!(parts[1].starts_with("re-run 1 load1 "), "{parts:?}");
        assert!(parts[2].starts_with("re-run 2 load1 "), "{parts:?}");
        let (dir, names) = fake.kept();
        assert_eq!(flakes[0].kept, dir.display().to_string());
        assert!(dir.starts_with(fake.keep()));
        assert!(
            dir.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("hylla-evidence-flake-vitest-app-nohead-")
        );
        assert_eq!(
            names,
            s(&[
                "1-first-failure.txt",
                "first.gate.json",
                "first.json",
                "rerun-1.gate.json",
                "rerun-1.json",
                "rerun-2.gate.json",
                "rerun-2.json",
            ])
        );
        let log = std::fs::read_to_string(dir.join("1-first-failure.txt")).unwrap();
        assert!(log.contains("signal: vitest timeout\nload1 "), "{log}");
        assert!(log.contains("STACK_TRACE_ERROR"), "{log}");
        // The reporter the gate hands vitest is the one in the tree.
        let reporter = fake.run_dir().join("vitest-app/gate-reporter.mjs");
        assert_eq!(std::fs::read_to_string(reporter).unwrap(), VITEST_REPORTER);
    }

    /// A timeout that fails a re-run, a re-run whose report is missing, and a first run whose
    /// report is missing all fail the step.
    #[test]
    fn a_failed_or_unreadable_rerun_fails_the_step() {
        let fake = Fake::new(E2E_ONE);
        vitest_probe(&fake, "vitest", "timeout-once");
        fake.plan(
            "vitest",
            3,
            &probe(VITEST_PROBES, "timeout-once-first"),
            Some(&probe(VITEST_PROBES, "timeout-once-first-extra")),
            1,
        );
        let e = fake.step(Suite::VitestApp, &["run"]).unwrap_err();
        assert!(
            format!("{e:#}").contains("re-run 2 of 2 alone failed"),
            "{e:#}"
        );
        assert!(read_ledger(&fake.run_dir()).unwrap().is_empty());
        let fake = Fake::new(E2E_ONE);
        vitest_probe(&fake, "vitest", "timeout-once");
        fake.plan_silent("vitest", 2, 0);
        let e = fake.step(Suite::VitestApp, &["run"]).unwrap_err();
        assert!(
            format!("{e:#}").contains("its report cannot be read"),
            "{e:#}"
        );
        assert_eq!(fake.calls().len(), 2);
        let fake = Fake::new(E2E_ONE);
        vitest_probe(&fake, "vitest", "timeout-once");
        fake.plan(
            "vitest",
            2,
            &probe(VITEST_PROBES, "timeout-once-rerun"),
            None,
            0,
        );
        let e = fake.step(Suite::VitestApp, &["run"]).unwrap_err();
        assert!(format!("{e:#}").contains("second vitest report"), "{e:#}");
        let fake = Fake::new(E2E_ONE);
        fake.plan_silent("vitest", 1, 1);
        let e = fake.step(Suite::VitestApp, &["run"]).unwrap_err();
        assert!(
            format!("{e:#}").contains("its report cannot be read"),
            "{e:#}"
        );
    }

    /// A clean run passes and keeps nothing; the same report under a failing exit fails; the
    /// mobile step runs the mobile package's vitest.
    #[test]
    fn a_clean_step_passes_and_its_exit_must_agree() {
        let clean = probe(VITEST_PROBES, "timeout-once-rerun");
        let extra = probe(VITEST_PROBES, "timeout-once-rerun-extra");
        for (suite, pkg) in [(Suite::VitestApp, "app"), (Suite::VitestMobile, "mobile")] {
            let fake = Fake::new(E2E_ONE);
            fake.plan("vitest", 1, &clean, Some(&extra), 0);
            fake.step(suite, &["related", "src/x.ts"]).unwrap();
            assert!(!fake.keep().exists(), "a clean step kept evidence");
            let work = fake.run_dir().join(suite.name());
            assert!(!work.join("first.json").exists() && !work.join("first.gate.json").exists());
            assert_eq!(fake.calls().len(), 1);
            assert!(fake.calls()[0].starts_with("vitest related src/x.ts --reporter=default"));
            assert!(
                fake.root()
                    .join(pkg)
                    .join("node_modules/.bin/vitest")
                    .exists(),
                "{pkg}"
            );
            let other = if pkg == "app" { "mobile" } else { "app" };
            std::fs::remove_file(fake.root().join(other).join("node_modules/.bin/vitest")).unwrap();
            std::fs::remove_file(fake.root().join("calls.log")).unwrap();
            fake.plan("vitest", 1, &clean, Some(&extra), 0);
            fake.step(suite, &["run"]).unwrap();
            fake.plan("vitest", 2, &clean, Some(&extra), 1);
            let e = fake.step(suite, &["run"]).unwrap_err();
            assert!(format!("{e:#}").contains("exited non-zero"), "{e:#}");
        }
    }

    fn plan_reruns(fake: &Fake, from: usize, keys: &[&str]) {
        for (k, key) in keys.iter().enumerate() {
            fake.plan("playwright", from + k, &probe(PW_PROBES, key), None, 0);
        }
    }

    /// A serial group whose first test timed out is re-run whole: every test of the group is
    /// named in the re-run, and a re-run that ran only the first test is no pass.
    #[test]
    fn a_serial_group_is_re_run_whole() {
        let fake = Fake::new(E2E_ONE);
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "serial-timeout-first"),
            None,
            1,
        );
        plan_reruns(
            &fake,
            2,
            &[
                "serial-timeout-rerun-partial",
                "serial-timeout-rerun-partial",
                "serial-timeout-rerun-partial-mobile",
                "serial-timeout-rerun-partial-mobile",
            ],
        );
        assert!(
            fake.step(Suite::E2e, &[]).is_err(),
            "the group's other tests never ran, and the step passed"
        );
        assert_eq!(
            fake.list_seen("playwright", 2),
            vec![
                "[desktop-1280x800] › serial-timeout.spec.ts › serial group › first times out once",
                "[desktop-1280x800] › serial-timeout.spec.ts › serial group › second",
                "[desktop-1280x800] › serial-timeout.spec.ts › serial group › third",
            ],
            "the re-run does not name the whole group"
        );
    }

    /// The serial group probe through the whole step, its group passing alone twice in each
    /// project: two flakes, every test of each group run.
    #[test]
    fn a_serial_group_that_passes_alone_twice_is_a_flake() {
        let fake = Fake::new(E2E_ONE);
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "serial-timeout-first"),
            None,
            1,
        );
        plan_reruns(
            &fake,
            2,
            &[
                "serial-timeout-rerun-desktop",
                "serial-timeout-rerun-desktop",
                "serial-timeout-rerun-mobile",
                "serial-timeout-rerun-mobile",
            ],
        );
        fake.step(Suite::E2e, &[]).unwrap();
        let flakes: Vec<String> = read_ledger(&fake.run_dir())
            .unwrap()
            .iter()
            .map(Flake::label)
            .collect();
        assert_eq!(
            flakes,
            vec![
                "e2e: playwright.config.ts [desktop-1280x800] › serial-timeout.spec.ts › serial \
                 group › first times out once (its serial group of 3, re-run whole)",
                "e2e: playwright.config.ts [mobile-375x667] › serial-timeout.spec.ts › serial \
                 group › first times out once (its serial group of 3, re-run whole)",
            ]
        );
        for k in 2..=5 {
            assert_eq!(fake.list_seen("playwright", k).len(), 3, "re-run {k}");
        }
        let (_, names) = fake.kept();
        assert!(
            names.contains(&"first-playwright.json".to_owned()),
            "{names:?}"
        );
        assert!(names.contains(&"rerun-4.json".to_owned()), "{names:?}");
    }

    /// A serial group whose first test fails by value is never re-run, and fails the step.
    #[test]
    fn a_serial_group_with_a_real_failure_is_never_re_run() {
        let fake = Fake::new(E2E_ONE);
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "serial-value-first"),
            None,
            1,
        );
        let e = fake.step(Suite::E2e, &[]).unwrap_err();
        assert!(format!("{e:#}").contains("4 failure(s)"), "{e:#}");
        assert_eq!(
            fake.calls(),
            vec![
                "tsc -p x".to_owned(),
                "playwright test -c playwright.config.ts --reporter=list,json".to_owned()
            ]
        );
    }

    /// A test that did not run, outside serial mode and with no skip declared, fails the step,
    /// even when the test whose hook timed out passes alone.
    #[test]
    fn a_test_that_did_not_run_outside_serial_mode_fails() {
        let fake = Fake::new(E2E_ONE);
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "hook-timeout-first"),
            None,
            1,
        );
        plan_reruns(
            &fake,
            2,
            &[
                "hook-timeout-rerun-desktop",
                "hook-timeout-rerun-desktop",
                "hook-timeout-rerun-mobile",
                "hook-timeout-rerun-mobile",
            ],
        );
        assert!(
            fake.step(Suite::E2e, &[]).is_err(),
            "`two` never ran, and the step passed: {:?}",
            fake.calls()
        );
    }

    /// Every config the script runs is run and judged, each keeps its own report, and a
    /// config's re-run carries that config and its own arguments.
    #[test]
    fn every_e2e_config_is_judged_and_re_run_with_its_own_arguments() {
        let fake = Fake::new(
            "tsc --noEmit -p e.json && { playwright test; a=$?; playwright test -c \
             tests/fixtures/w/controls.config.ts --workers 1; b=$?; test $a -eq 0 && test $b -eq 0; }",
        );
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "nested-serial-rerun-desktop"),
            None,
            0,
        );
        fake.plan(
            "playwright",
            2,
            &probe(PW_PROBES, "serial-timeout-first"),
            None,
            1,
        );
        plan_reruns(
            &fake,
            3,
            &[
                "serial-timeout-rerun-desktop",
                "serial-timeout-rerun-desktop",
                "serial-timeout-rerun-mobile",
                "serial-timeout-rerun-mobile",
            ],
        );
        fake.step(Suite::E2e, &[]).unwrap();
        let calls = fake.calls();
        assert_eq!(calls.len(), 7, "{calls:?}");
        assert_eq!(calls[0], "tsc --noEmit -p e.json");
        assert_eq!(
            calls[2],
            "playwright test -c tests/fixtures/w/controls.config.ts --workers 1 \
             --reporter=list,json"
        );
        for c in &calls[3..] {
            assert!(
                c.starts_with(
                    "playwright test -c tests/fixtures/w/controls.config.ts --workers 1 --test-list "
                ),
                "{c}"
            );
        }
        let flakes = read_ledger(&fake.run_dir()).unwrap();
        assert!(
            flakes[0]
                .id
                .starts_with("tests/fixtures/w/controls.config.ts [desktop-1280x800]"),
            "{flakes:?}"
        );
        let (_, names) = fake.kept();
        assert!(
            names.contains(&"first-playwright.json".to_owned())
                && names.contains(&"first-tests-fixtures-w-controls.json".to_owned()),
            "{names:?}"
        );
        // The first config's failure is judged too, not only the last config's.
        let fake = Fake::new(
            "tsc -p x && { playwright test; a=$?; playwright test -c q.config.ts; b=$?; }",
        );
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "serial-value-first"),
            None,
            1,
        );
        fake.plan(
            "playwright",
            2,
            &probe(PW_PROBES, "serial-timeout-rerun-desktop"),
            None,
            0,
        );
        assert!(fake.step(Suite::E2e, &[]).is_err());
    }

    /// The e2e step takes no arguments, and its type-check must pass before any config runs.
    #[test]
    fn the_e2e_step_refuses_arguments_and_a_failed_type_check() {
        let fake = Fake::new(E2E_ONE);
        assert!(fake.step(Suite::E2e, &["--grep", "x"]).is_err());
        assert!(fake.calls().is_empty());
        std::fs::write(fake.root().join("plan/tsc-1"), "CODE=2\n").unwrap();
        let e = fake.step(Suite::E2e, &[]).unwrap_err();
        assert!(format!("{e:#}").contains("type-check failed"), "{e:#}");
        assert_eq!(fake.calls(), vec!["tsc -p x".to_owned()]);
    }

    /// The command line: a step, `note`, and `load`, and every argument it refuses.
    #[test]
    fn the_command_line_runs_a_step_note_and_load() {
        let fake = Fake::new(E2E_ONE);
        vitest_probe(&fake, "vitest", "timeout-once");
        let run = fake.run_dir().display().to_string();
        let keep = fake.keep().display().to_string();
        super::run(
            fake.root(),
            &s(&["vitest-app", "--run", &run, "--keep-in", &keep, "--", "run"]),
        )
        .unwrap();
        assert!(fake.calls()[0].starts_with("vitest run --reporter=default"));
        assert_eq!(read_ledger(&fake.run_dir()).unwrap().len(), 1);
        super::run(fake.root(), &s(&["note", "--run", &run])).unwrap();
        super::run(fake.root(), &s(&["load", "a step: start"])).unwrap();
        for bad in [
            vec![],
            vec!["vitest-app", "--keep-in", &keep],
            vec!["vitest-app", "--run", &run],
            vec!["vitest-app", "--run"],
            vec!["vitest-app", "--run", &run, "--keep-in"],
            vec!["vitest-app", "--run", &run, "--keep-in", &keep, "--what"],
            vec!["vitest-ap", "--run", &run, "--keep-in", &keep],
            vec!["note", "--run", &run, "--keep-in", &keep],
            vec!["note", "--run", &run, "--", "x"],
            vec!["note"],
            vec!["load"],
        ] {
            assert!(super::run(fake.root(), &s(&bad)).is_err(), "{bad:?}");
        }
        assert_eq!(fake.calls().len(), 3, "a refused command ran a tool");
        std::fs::write(fake.run_dir().join(LEDGER), "nonsense\ta\tb\tc\n").unwrap();
        assert!(super::run(fake.root(), &s(&["note", "--run", &run])).is_err());
    }
}
