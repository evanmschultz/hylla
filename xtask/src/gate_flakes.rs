//! The gate's load-flake rule, from the shared rule "a failing test means we built something
//! wrong": a test that failed only by running out of time is re-run alone, by its exact id,
//! twice, and counts only when both re-runs pass. Any other
//! failure is real and is never re-run. The failed tests come from the tool's own reports, never
//! from its console text, because console wording is not a contract and a report is.
//!
//! The rule fails closed: a report that counts a failure no timed-out test explains, a test that
//! did not run with no skip declared, or an error outside any test is real. A Playwright serial
//! group is re-run whole, because its tests after a failure never ran.
//!
//! `cargo xtask gate-flakes <vitest-app|vitest-mobile|e2e> --run <dir> --keep-in <dir> [-- <args>]`
//! runs one gate-plan recipe step this way (`e2e` also takes `--shard <i>/<n>`: each browser
//! config runs only that part, and Playwright's own retry is always off), and `gate-flakes real-app ... --filter <set> --junit <path>
//! -- <nextest command>` the real-app tier, reading nextest's JUnit report. Each confirmed flake goes in `<run>/ledger.tsv`, with the
//! load at its first failure and at each re-run; `gate-flakes note --run <dir>` turns the ledger
//! into the verdict's suffix, and `gate-plan --record --flakes` writes it into the stamp, so the
//! pull request can name every flake. Each step that ended red or with a flake lists its cases in
//! `<run>/<suite>/reds.tsv` ([`REDS`]): what a reader copies onto each test's card. `gate-flakes load <label>` prints the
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

use crate::{ci_job, gate_checkout};

/// The ledger of confirmed flakes inside a run dir: suite, id, kept evidence and load,
/// tab-separated.
pub const LEDGER: &str = "ledger.tsv";

/// The recipe steps the rule covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    VitestApp,
    /// The app's real-programs run, a step of its own inside the vitest-app tier: its inventory
    /// and work files sit beside the unit run's, never over them.
    VitestRealPrograms,
    VitestMobile,
    E2e,
    RealApp,
}

impl Suite {
    pub const ALL: [Suite; 5] = [
        Suite::VitestApp,
        Suite::VitestRealPrograms,
        Suite::VitestMobile,
        Suite::E2e,
        Suite::RealApp,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Suite::VitestApp => "vitest-app",
            Suite::VitestRealPrograms => "vitest-real-programs",
            Suite::VitestMobile => "vitest-mobile",
            Suite::E2e => "e2e",
            Suite::RealApp => "real-app",
        }
    }

    fn parse(s: &str) -> Option<Suite> {
        Suite::ALL.into_iter().find(|x| x.name() == s)
    }

    /// The package directory the tool runs in.
    fn dir(self) -> &'static str {
        match self {
            Suite::VitestApp | Suite::VitestRealPrograms | Suite::E2e => "app",
            Suite::VitestMobile => "mobile",
            Suite::RealApp => "app/src-tauri",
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
    /// A nextest test: its binary id (`hylla-app::it`) and its name
    /// (`real_app_board_specs::real_app_board_specs_pass_against_the_real_desktop`).
    Nextest { binary: String, test: String },
}

/// Playwright's test-list delimiter. A title that holds it cannot be named alone.
const PATH_SEP: &str = "›";

impl TestId {
    /// Why this test cannot be named alone, if it cannot. A ledger line or a test-list line that
    /// splits in the wrong place would re-run another test, or none.
    pub(crate) fn unnameable(&self) -> Option<String> {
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
            // Spliced into a filterset as `=<name>`, so only a plain Rust name is safe there.
            TestId::Nextest { binary, test } => {
                let plain = |s: &str| {
                    !s.is_empty()
                        && s.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "_:-".contains(c))
                };
                if !(plain(binary) && plain(test)) {
                    return Some(
                        "its binary id or name holds more than letters, digits, `_`, `:` and `-`"
                            .to_owned(),
                    );
                }
                vec![binary, test]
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
            TestId::Nextest { binary, test } => write!(f, "{binary} {test}"),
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
    /// nextest ended the test at its own slow-timeout: its JUnit failure type `test timeout`.
    NextestTimeout,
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
            Signal::NextestTimeout => "nextest timeout",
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
/// `timedOut`, the call the timeout's teardown cut short ([`TIMEOUT_TEARDOWN`]), and a press or
/// an expect or single-method locator/page call that names the same result's own
/// `Test timeout of Nms exceeded.`, are part of it.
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
                let call_budget = words.split_once(": ").and_then(|(call, budget)| {
                    let method = call
                        .strip_prefix("locator.")
                        .or_else(|| call.strip_prefix("page."))?;
                    (!method.is_empty()
                        && method
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                    .then_some(budget)
                });
                let is_runner = |budget: &str| runner_budgets.iter().any(|r| r == budget);
                // An expect still waiting when the test's budget ran out names that budget on a
                // line of its own, and has no `Timeout:` line of its own bound.
                let cut_expect = words.starts_with("expect(")
                    && text
                        .lines()
                        .any(|l| l.strip_prefix("Error: ").is_some_and(is_runner));
                (status == "timedOut"
                    && (text.contains(TIMEOUT_TEARDOWN)
                        || call_budget.is_some_and(is_runner)
                        || cut_expect))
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
/// front-end change, which runs no xtask test, and a timeout read the old way would then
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

/// A vitest test: a timeout only when every message it failed with is one. Its signal is the
/// runner's own timeout only when every message is that one; otherwise it is the first other
/// signal, so a test that also hit a `waitFor` deadline never reads as the runner's clock alone.
pub fn classify_vitest(messages: &[String]) -> Cause {
    let mut kept: Option<Signal> = None;
    for m in messages {
        match vitest_signal(m) {
            Some(s) => {
                if kept.is_none_or(|k| k == Signal::VitestTimeout) {
                    kept = Some(s);
                }
            }
            None => return Cause::Real(format!("not a timeout: {}", first_line(m))),
        }
    }
    match kept {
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
                TestId::Playwright { .. } | TestId::Nextest { .. } => false,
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
            TestId::Playwright { .. } | TestId::Nextest { .. } => true,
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
        TestId::Vitest { .. } | TestId::Nextest { .. } => String::new(),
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

/// One XML element as far as nextest's JUnit report needs: its name, attributes, text and
/// children.
#[derive(Debug, Default)]
struct Elem {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Elem>,
}

impl Elem {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// The five predefined entities and character references, and nothing else: an entity this does
/// not know is a report this cannot read.
fn xml_text(raw: &str) -> Result<String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = rest[at..]
            .find(';')
            .with_context(|| format!("an `&` with no `;`: {:?}", &rest[at..]))?;
        let name = &rest[at + 1..at + end];
        let c = match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = name.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32)
                    .with_context(|| format!("an entity this does not read: &{name};"))?
            }
        };
        out.push(c);
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// A narrow XML reader for nextest's JUnit report: elements, quoted attributes, text and the
/// entities [`xml_text`] reads, under one optional `<?xml ?>` declaration. A comment, CDATA,
/// a doctype or any other shape is refused, so a report written another way fails the step as
/// real rather than being read wrong.
fn read_xml(doc: &str) -> Result<Elem> {
    let mut s = doc.trim_start();
    if let Some(rest) = s.strip_prefix("<?xml") {
        let end = rest.find("?>").context("an unclosed `<?xml` declaration")?;
        s = rest[end + 2..].trim_start();
    }
    let (root, rest) = xml_elem(s)?;
    if !rest.trim().is_empty() {
        bail!("text after the root element: {:?}", first_line(rest));
    }
    Ok(root)
}

fn xml_name(s: &str) -> (&str, &str) {
    let n = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || "_-:.".contains(c)))
        .unwrap_or(s.len());
    (&s[..n], &s[n..])
}

/// One element at the start of `s`, and what follows it.
fn xml_elem(s: &str) -> Result<(Elem, &str)> {
    let s = s
        .strip_prefix('<')
        .with_context(|| format!("not an element: {:?}", first_line(s)))?;
    let (name, mut s) = xml_name(s);
    if name.is_empty() {
        bail!("an element with no name: {:?}", first_line(s));
    }
    let mut e = Elem {
        name: name.to_owned(),
        ..Elem::default()
    };
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("/>") {
            return Ok((e, rest));
        }
        if let Some(rest) = s.strip_prefix('>') {
            s = rest;
            break;
        }
        let (key, rest) = xml_name(s);
        if key.is_empty() {
            bail!(
                "<{name}>: an attribute this does not read: {:?}",
                first_line(s)
            );
        }
        let rest = rest
            .trim_start()
            .strip_prefix('=')
            .with_context(|| format!("<{name}> {key}: no `=`"))?
            .trim_start();
        let quote = rest
            .chars()
            .next()
            .filter(|q| *q == '"' || *q == '\'')
            .with_context(|| format!("<{name}> {key}: an unquoted value"))?;
        let body = &rest[1..];
        let end = body
            .find(quote)
            .with_context(|| format!("<{name}> {key}: an unclosed value"))?;
        e.attrs.push((key.to_owned(), xml_text(&body[..end])?));
        s = &body[end + 1..];
    }
    loop {
        let at = s
            .find('<')
            .with_context(|| format!("<{name}> is never closed"))?;
        e.text.push_str(&xml_text(&s[..at])?);
        s = &s[at..];
        if let Some(rest) = s.strip_prefix("</") {
            let (closed, rest) = xml_name(rest);
            if closed != name {
                bail!("<{name}> closed as </{closed}>");
            }
            let rest = rest
                .trim_start()
                .strip_prefix('>')
                .with_context(|| format!("</{name}: no `>`"))?;
            return Ok((e, rest));
        }
        if s.starts_with("<!") || s.starts_with("<?") {
            bail!("<{name}>: markup this does not read: {:?}", first_line(s));
        }
        let (child, rest) = xml_elem(s)?;
        e.children.push(child);
        s = rest;
    }
}

/// Milliseconds since the epoch of a JUnit timestamp as nextest writes it, in local time with
/// its offset: `2026-10-23T10:16:50.082-07:00`.
pub fn junit_ms(s: &str) -> Option<u64> {
    let (at, offset) = s.split_at_checked(s.len().checked_sub(6)?)?;
    let sign = match offset.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (h, m) = offset[1..].split_once(':')?;
    let shift = (h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?) * 60_000;
    let utc = i64::try_from(iso_ms(&format!("{at}Z"))?).ok()?;
    u64::try_from(utc - sign * shift).ok()
}

/// The one line that leads the message of the one panic in a failed test's output, or why
/// there is none: a second panic, from a drop or another thread, makes the lead nobody's.
pub fn panic_lead(text: &str) -> std::result::Result<String, String> {
    let lines: Vec<&str> = text.lines().collect();
    let at: Vec<usize> = lines
        .iter()
        .enumerate()
        // `thread '<name>' (<id>) panicked at <file>:<line>:<col>:`, the id since Rust 1.92.
        .filter(|(_, l)| l.starts_with("thread '") && l.contains(" panicked at "))
        .map(|(i, _)| i)
        .collect();
    match at.as_slice() {
        [one] => lines
            .get(one + 1)
            .map(|l| (*l).to_owned())
            .ok_or_else(|| "a panic with no message".to_owned()),
        [] => Err("no panic in its output".to_owned()),
        _ => Err(format!("{} panics in its output", at.len())),
    }
}

/// Where a real-app test keeps its inner vitest report, as `<test>.json` beside the gate's second
/// report `<test>.gate.json` (`REPORT_DIR_ENV` in `app/src-tauri/tests/real_app/mod.rs`). A
/// tooling knob, so outside the product's `HYLLA_` namespace, which the app reads as its own.
pub const REALAPP_REPORT_DIR: &str = "XTASK_REALAPP_REPORT_DIR";

/// The gate's second vitest reporter, which the real-app harness adds to its inner run.
pub const REALAPP_REPORTER: &str = "XTASK_REALAPP_GATE_REPORTER";

/// One nextest failure: a timeout only by nextest's own slow-timeout, by a panic led by the
/// typed bound marker, or by an inner vitest run, kept by the harness, whose every failure is a
/// timeout. Anything else, a wrong value among it, is real.
pub fn classify_nextest(kind: &str, text: &str, inner: Option<Result<Report>>) -> Cause {
    // nextest 0.9.146 writes a failed test as `test failure with exit code <n>`.
    let failed = kind == "test failure"
        || kind
            .strip_prefix("test failure with exit code ")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if kind == "test timeout" {
        return Cause::Timeout(Signal::NextestTimeout);
    }
    if !failed {
        return Cause::Real(format!("nextest {kind}"));
    }
    let lead = match panic_lead(text) {
        Ok(l) => l,
        Err(why) => return Cause::Real(why),
    };
    if let Some(s) = fixture_bound_signal(&lead) {
        return Cause::Timeout(s);
    }
    match inner {
        Some(Ok(r)) if !r.failures.is_empty() => {
            if let Some(p) = r.problems.first() {
                return Cause::Real(format!("its specs: {p}"));
            }
            if let Some(id) = r.not_run.first() {
                return Cause::Real(format!("its specs: {id} did not run"));
            }
            let mut first = None;
            for f in &r.failures {
                match &f.cause {
                    Cause::Timeout(s) => {
                        first.get_or_insert(*s);
                    }
                    Cause::Real(why) => return Cause::Real(format!("its specs: {}: {why}", f.id)),
                }
            }
            first.map_or_else(
                || Cause::Real("its specs failed with no failure".to_owned()),
                Cause::Timeout,
            )
        }
        Some(Err(e)) => Cause::Real(format!("its specs' report cannot be read: {e:#}")),
        _ => Cause::Real(format!("not a timeout: {lead}")),
    }
}

/// A test's name without the module path a program of several test files gives it.
fn short_name(test: &str) -> &str {
    test.rsplit("::").next().unwrap_or(test)
}

/// The inner vitest run a real-app test kept in `dir`, if it kept one.
fn kept_inner(dir: &Path, test: &str) -> Option<Result<Report>> {
    let json = dir.join(format!("{test}.json"));
    if !json.exists() {
        return None;
    }
    Some(read_json(&json).and_then(|d| {
        let x = read_json(&dir.join(format!("{test}.gate.json")))
            .context("the gate's second vitest report of its specs")?;
        read_vitest(&d, &x)
    }))
}

/// nextest's JUnit report (`[profile.gate-flakes.junit]` in `app/src-tauri/.config/nextest.toml`),
/// checked against its own counts, with each real-app test's kept inner run from `inner`.
pub fn read_junit(doc: &str, inner: &Path) -> Result<Report> {
    let root = read_xml(doc)?;
    if root.name != "testsuites" {
        bail!("not a JUnit report: its root is <{}>", root.name);
    }
    let mut r = Report::default();
    let mut errors = 0;
    let mut names: BTreeMap<&str, usize> = BTreeMap::new();
    let mut shorts: BTreeMap<&str, usize> = BTreeMap::new();
    for suite in &root.children {
        for case in &suite.children {
            if case.name == "testcase" {
                let name = case.attr("name").unwrap_or("");
                *names.entry(name).or_default() += 1;
                *shorts.entry(short_name(name)).or_default() += 1;
            }
        }
    }
    for suite in &root.children {
        if suite.name != "testsuite" {
            bail!("JUnit: <{}> where a <testsuite> goes", suite.name);
        }
        let binary = suite
            .attr("name")
            .context("JUnit: a <testsuite> without `name`")?;
        for case in &suite.children {
            if case.name != "testcase" {
                bail!("JUnit {binary}: <{}> where a <testcase> goes", case.name);
            }
            let test = case
                .attr("name")
                .with_context(|| format!("JUnit {binary}: a <testcase> without `name`"))?;
            if case.attr("classname") != Some(binary) {
                bail!("JUnit {binary} {test}: its classname is not its suite's name");
            }
            let id = TestId::Nextest {
                binary: binary.to_owned(),
                test: test.to_owned(),
            };
            let mut failure = None;
            let mut skipped = false;
            for c in &case.children {
                match c.name.as_str() {
                    "system-out" | "system-err" => {}
                    "skipped" => skipped = true,
                    "failure" | "error" if failure.is_none() => failure = Some(c),
                    other => bail!("JUnit {id}: <{other}>, which this does not read"),
                }
            }
            if skipped {
                if failure.is_some() {
                    bail!("JUnit {id}: skipped and failed");
                }
                continue;
            }
            let Some(f) = failure else {
                r.ran.push((id, true));
                continue;
            };
            if f.name == "error" {
                errors += 1;
            }
            let kind = f.attr("type").unwrap_or("");
            let text = if f.text.trim().is_empty() {
                f.attr("message").unwrap_or("")
            } else {
                f.text.as_str()
            };
            let out: Vec<&str> = case
                .children
                .iter()
                .filter(|c| c.name.starts_with("system-"))
                .map(|c| c.text.as_str())
                .collect();
            // A name two binaries share cannot say whose inner run was kept. A test that is a
            // module of the one program `it` (`real_app_x::t`) may have kept its run under its
            // own `t`, which counts only when no other test ends in that `t`. A test of any
            // other program never reads a run kept under a shorter name, and a test with no
            // module path reads its own name only when no module's test ends in it either.
            let short = short_name(test);
            let kept = (names.get(test) == Some(&1)
                && (short != test || shorts.get(test) == Some(&1)))
            .then(|| kept_inner(inner, test))
            .flatten()
            .or_else(|| {
                (binary.ends_with("::it") && short != test && shorts.get(short) == Some(&1))
                    .then(|| kept_inner(inner, short))
                    .flatten()
            });
            let cause = if f.name == "error" {
                Cause::Real(format!("nextest error {kind}"))
            } else {
                classify_nextest(kind, text, kept)
            };
            r.ran.push((id.clone(), false));
            r.failures.push(Failure {
                id,
                cause,
                detail: format!("{text}\n{}", out.join("\n")),
                at: case.attr("timestamp").and_then(junit_ms).map(|t| {
                    let secs = case
                        .attr("time")
                        .and_then(|x| x.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    t + (secs * 1000.0) as u64
                }),
            });
        }
    }
    let count = |field: &str| -> Result<u64> {
        root.attr(field)
            .and_then(|v| v.parse().ok())
            .with_context(|| format!("JUnit: no `{field}` count on <testsuites>"))
    };
    let failed = (r.failures.len() - errors) as u64;
    if count("failures")? != failed || count("errors")? != errors as u64 {
        r.problems.push(format!(
            "the JUnit report counts {} failure(s) and {} error(s), and lists {failed} and {errors}",
            count("failures")?,
            count("errors")?
        ));
    }
    if count("tests")? != r.ran.len() as u64 {
        r.problems.push(format!(
            "the JUnit report counts {} test(s), and lists {} that ran",
            count("tests")?,
            r.ran.len()
        ));
    }
    Ok(r)
}

/// The filterset that runs `id` alone.
pub fn nextest_alone_filter(id: &TestId) -> Option<String> {
    let TestId::Nextest { binary, test } = id else {
        return None;
    };
    Some(format!("binary_id(={binary}) & test(={test})"))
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

/// How many times a timed-out test is re-run alone. Both must pass.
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

/// What a `ci-job` test step may re-run alone: its timed-out tests, only when the runner's own
/// clock ended every failed test ([`Signal::NextestTimeout`] for a nextest test,
/// [`Signal::VitestTimeout`] for a vitest one). A timeout beside any other failure is never
/// re-run: the reasons the step fails with come back instead, and so does a report that cannot be
/// read or names nothing to re-run. A nextest test that panicked and then hung is a real failure:
/// its panic is an assertion that failed, whatever ended it.
pub fn timeouts_alone(
    what: &str,
    exit_ok: bool,
    report: Result<Report>,
) -> std::result::Result<Vec<Unit>, Vec<String>> {
    let j = judged(what, exit_ok, report);
    let mut real = j.real;
    for u in &j.timeouts {
        match (&u.first.id, &u.first.cause) {
            (TestId::Nextest { .. }, Cause::Timeout(Signal::NextestTimeout))
                if u.first.detail.contains("panicked at") =>
            {
                real.push(format!(
                    "{}: it panicked, then timed out; a panic is never rerun",
                    u.label()
                ));
            }
            (TestId::Nextest { .. }, Cause::Timeout(Signal::NextestTimeout))
            | (TestId::Vitest { .. }, Cause::Timeout(Signal::VitestTimeout)) => {}
            (_, Cause::Timeout(s)) => real.push(format!(
                "{}: {s}, which is not the runner's own test timeout",
                u.label()
            )),
            (_, Cause::Real(why)) => real.push(format!("{}: {why}", u.label())),
        }
    }
    if !real.is_empty() {
        return Err(real);
    }
    if j.timeouts.is_empty() {
        return Err(vec![format!("{what}: no failed test timed out")]);
    }
    Ok(j.timeouts)
}

/// The file each step writes in its own work dir when it ended red or with a flake: one line per
/// case, its four fields split by tabs ([`reds_tsv`]).
pub const REDS: &str = "reds.tsv";

/// One case of a step's list ([`REDS`]): the test as its card names it, how it failed, what its
/// re-runs alone came to, and the first line of the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Red {
    pub case: String,
    pub class: &'static str,
    pub reruns: String,
    pub why: String,
}

/// A failure that was no timeout: an assertion, or any other error the test raised.
pub const RED_FAILED: &str = "failed, not a timeout";
/// A failure that was a timeout.
pub const RED_TIMED_OUT: &str = "timed out";
/// A test that did not run and declares no skip.
pub const RED_NOT_RUN: &str = "did not run";
/// A failure no single test explains: a run error, a report that cannot be read, an exit status
/// the report does not account for.
pub const RED_OUTSIDE: &str = "outside any test";

/// What a case that was never re-run says about its re-runs.
const NEVER_RERUN: &str = "never re-run";

/// How a case is named on its card: a Playwright test as its file, its describe titles, its own
/// title and its project, with its config after it when that is not the main one; any other test
/// as the log names it.
pub fn case_name(id: &TestId) -> String {
    match id {
        TestId::Playwright {
            config,
            project,
            file,
            titles,
        } => {
            let mut parts = vec![file.as_str()];
            parts.extend(titles.iter().map(String::as_str));
            parts.push(project);
            let name = parts.join(&format!(" {PATH_SEP} "));
            if config == ci_job::E2E_CONFIGS[0] {
                name
            } else {
                format!("{name} ({config})")
            }
        }
        other => other.to_string(),
    }
}

/// Every case of one step a reader must put on a card: each test the first run failed in some
/// other way than a timeout (never re-run), each unit that timed out with how many of its
/// [`RERUNS`] re-runs alone passed (both passed: it counts as passed and is still owed a card),
/// and each test that did not run. `outcomes` holds, for each of `judged.timeouts` in order, the
/// re-runs that passed and why the next one failed. When `failed` is not empty and no line above
/// is red, one line outside any test carries it, so a red step never lists only green cases.
pub fn reds(
    reports: &[std::result::Result<Report, String>],
    judged: &Judged,
    outcomes: &[(u32, Option<String>)],
    failed: &[String],
) -> Vec<Red> {
    let in_unit = |id: &TestId| judged.timeouts.iter().any(|u| u.ids.contains(id));
    let mut out = Vec::new();
    for report in reports {
        let r = match report {
            Ok(r) => r,
            Err(e) => {
                out.push(Red {
                    case: "(no test)".to_owned(),
                    class: RED_OUTSIDE,
                    reruns: NEVER_RERUN.to_owned(),
                    why: format!("its report cannot be read: {}", first_line(e)),
                });
                continue;
            }
        };
        for f in r.failures.iter().filter(|f| !in_unit(&f.id)) {
            let (class, why) = match &f.cause {
                Cause::Real(why) => (RED_FAILED, first_line(why)),
                Cause::Timeout(s) => (
                    RED_TIMED_OUT,
                    format!("{s}; its serial group failed for real, or it cannot be named alone"),
                ),
            };
            out.push(Red {
                case: case_name(&f.id),
                class,
                reruns: NEVER_RERUN.to_owned(),
                why,
            });
        }
        for id in r.not_run.iter().filter(|id| !in_unit(id)) {
            out.push(Red {
                case: case_name(id),
                class: RED_NOT_RUN,
                reruns: NEVER_RERUN.to_owned(),
                why: NOT_RUN_WHY.to_owned(),
            });
        }
        for p in &r.problems {
            out.push(Red {
                case: "(no test)".to_owned(),
                class: RED_OUTSIDE,
                reruns: NEVER_RERUN.to_owned(),
                why: first_line(p),
            });
        }
    }
    for (u, (passed, why)) in judged.timeouts.iter().zip(outcomes) {
        let mut case = case_name(&u.first.id);
        if u.ids.len() > 1 {
            case.push_str(&format!(
                " (its serial group of {}, re-run whole)",
                u.ids.len()
            ));
        }
        let signal = match &u.first.cause {
            Cause::Timeout(s) => s.to_string(),
            Cause::Real(why) => first_line(why),
        };
        out.push(Red {
            case,
            class: RED_TIMED_OUT,
            reruns: if *passed == RERUNS {
                format!("{passed} of {RERUNS} passed alone: counts as passed, owed a card")
            } else {
                format!("{passed} of {RERUNS} passed alone")
            },
            why: why.as_deref().map_or(signal, first_line),
        });
    }
    let flake = |r: &Red| r.class == RED_TIMED_OUT && r.reruns.starts_with(&format!("{RERUNS} of"));
    if !failed.is_empty() && out.iter().all(flake) {
        out.push(Red {
            case: "(no test)".to_owned(),
            class: RED_OUTSIDE,
            reruns: NEVER_RERUN.to_owned(),
            why: first_line(&failed.join("; ")),
        });
    }
    out
}

/// Why a test that did not run is red: the report cannot tell a missing skip from a serial group
/// that a real failure stopped.
pub const NOT_RUN_WHY: &str = "no skip declared, or a failure stopped its serial group";

/// What a timed-out unit's re-runs say while they have not ended, or when an error ended the step
/// before they did.
pub const RERUNS_UNFINISHED: &str = "its re-runs did not finish: read the step's log";

/// Writes the step's list ([`REDS`]) into `work`, each field read from the checkout's root
/// (`prefix` stripped), or removes this step's earlier list when nothing is listed.
fn write_reds(work: &Path, suite: Suite, prefix: &str, listed: &[Red]) -> Result<()> {
    let path = work.join(REDS);
    if listed.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("removing {}", path.display()))
            }
            _ => Ok(()),
        };
    }
    std::fs::write(&path, reds_tsv(listed, prefix))
        .with_context(|| format!("writing {}", path.display()))?;
    println!(
        "gate-flakes: {}: {} case(s) listed in {}",
        suite.name(),
        listed.len(),
        path.display()
    );
    Ok(())
}

/// How long one field of [`REDS`] may be: the first line of a reason, cut so a table stays read.
const RED_FIELD_CHARS: usize = 240;

/// The list as [`REDS`] holds it: one line per case, its four fields split by tabs. Each field
/// loses every `strip` (the checkout's root) before it is cut to [`RED_FIELD_CHARS`], so a long
/// path never shows the machine's own prefix. Each field is one line and ready for a Markdown
/// table cell: a tab or line break is a space, and `|` is escaped.
pub fn reds_tsv(reds: &[Red], strip: &str) -> String {
    let cell = |s: &str| -> String {
        let s = if strip.is_empty() {
            s.to_owned()
        } else {
            s.replace(strip, "")
        };
        let one: String = s
            .chars()
            .map(|c| {
                if matches!(c, '\t' | '\n' | '\r') {
                    ' '
                } else {
                    c
                }
            })
            .take(RED_FIELD_CHARS)
            .collect();
        one.replace('|', "\\|")
    };
    reds.iter()
        .map(|r| {
            format!(
                "{}\t{}\t{}\t{}\n",
                cell(&r.case),
                cell(r.class),
                cell(&r.reruns),
                cell(&r.why)
            )
        })
        .collect()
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

pub(crate) fn append_ledger(run: &Path, f: &Flake) -> Result<()> {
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
pub(crate) const VITEST_REPORTER: &str = include_str!("gate_flakes_vitest_reporter.mjs");

/// The environment variable that names the second report's file for [`VITEST_REPORTER`].
pub(crate) const VITEST_REPORT_VAR: &str = "GATE_FLAKES_VITEST_REPORT";

/// The arguments the gate adds so vitest writes its JSON report to `out`, and the gate's own
/// report through `reporter`, beside its console.
pub(crate) fn vitest_report_args(out: &Path, reporter: &Path) -> Vec<String> {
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

/// Both vitest reports of one run, read from `out` (the JSON report) and `extra` (the gate's own).
pub(crate) fn read_vitest_files(out: &Path, extra: &Path) -> Result<Report> {
    read_json(out).and_then(|d| {
        let x = read_json(extra).context("the gate's second vitest report")?;
        read_vitest(&d, &x)
    })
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
/// reports read together. The gate's checkout takes every core; any other keeps the config's cap
/// ([`gate_checkout::vitest_workers_env`]).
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
    if let Some((key, value)) = gate_checkout::vitest_workers_env(&p.root) {
        c.env(key, value);
    }
    let ok = status_ok(&mut c, &format!("{} {}", bin.display(), args.join(" ")))?;
    Ok((ok, read_vitest_files(out, &extra)))
}

/// The e2e setting that keeps a failed test's browser protocol capture
/// (`app/tests/e2e-failure-evidence.ts`). A re-run declares it: a test that fails alone after
/// timing out under load is the failure the capture exists to explain, and a first run would
/// pay its cost on every test.
pub(crate) const E2E_PROTOCOL_CAPTURE: (&str, &str) = ("E2E_PROTOCOL_CAPTURE", "1");

/// Playwright's flag that sets its retry count, here to none, over the config's.
const NO_RETRIES: &str = "--retries=0";

/// One Playwright run of `config` with a JSON report at `out`; a `rerun` declares
/// [`E2E_PROTOCOL_CAPTURE`]. Playwright's own retry is off in every run: the configs retry a
/// failed test once where `CI` is set, which would run an assertion again and hand this rule a
/// test it already re-ran.
fn run_playwright(
    p: &Place,
    config: &str,
    extra: &[String],
    out: &Path,
    rerun: bool,
) -> Result<(bool, Result<Report>)> {
    let app = p.root.join("app");
    let bin = app.join("node_modules/.bin/playwright");
    let failure = out.with_extension("page-server-failure.json");
    check_page_server_failure(&failure)?;
    let mut c = Command::new(&bin);
    c.args(["test", "-c", config])
        .args(extra)
        .arg(NO_RETRIES)
        .arg("--reporter=list,json")
        .env("PLAYWRIGHT_JSON_OUTPUT_FILE", out)
        .env("XTASK_E2E_PAGE_SERVER_FAILURE", &failure)
        .current_dir(&app);
    if rerun {
        c.env(E2E_PROTOCOL_CAPTURE.0, E2E_PROTOCOL_CAPTURE.1);
    }
    let ok = status_ok(
        &mut c,
        &format!("{} test -c {config} {}", bin.display(), extra.join(" ")),
    )?;
    check_page_server_failure(&failure)?;
    Ok((ok, read_json(out).and_then(|d| read_playwright(&d, config))))
}

fn check_page_server_failure(failure: &Path) -> Result<()> {
    match std::fs::read_to_string(failure) {
        Ok(text) => {
            let cause: Value = serde_json::from_str(&text)
                .with_context(|| format!("parsing page server failure {}", failure.display()))?;
            bail!(
                "{}; Node {} ({}); last stderr:\n{}",
                cause["message"]
                    .as_str()
                    .context("page server failure has no message")?,
                cause["runtime"]["version"]
                    .as_str()
                    .context("page server failure has no Node version")?,
                cause["runtime"]["executable"]
                    .as_str()
                    .context("page server failure has no Node executable")?,
                cause["stderr"]
                    .as_str()
                    .context("page server failure has no stderr")?,
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("reading page server failure"),
    }
    Ok(())
}

/// What the real-app step runs: the recipe's nextest command and filter, and where that
/// command's `gate-flakes` profile writes its JUnit report.
#[derive(Clone, Debug)]
pub struct RealAppRun {
    pub command: Vec<String>,
    pub filter: String,
    pub junit: PathBuf,
}

/// One nextest run of `filter` under the `gate-flakes` profile, its JUnit report copied to `out`
/// and read with the inner vitest runs its tests kept in `<out stem>-specs`.
fn run_nextest(
    p: &Place,
    real: &RealAppRun,
    filter: &str,
    out: &Path,
) -> Result<(bool, Result<Report>)> {
    let (prog, rest) = real
        .command
        .split_first()
        .context("gate-flakes real-app: no nextest command after `--`")?;
    let specs = out.with_extension("specs");
    std::fs::create_dir_all(&specs).with_context(|| format!("creating {}", specs.display()))?;
    let reporter = p.work.join("gate-reporter.mjs");
    std::fs::write(&reporter, VITEST_REPORTER)
        .with_context(|| format!("writing {}", reporter.display()))?;
    // An earlier run's report would be read as this one's.
    match std::fs::remove_file(&real.junit) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("removing {}", real.junit.display()));
        }
        _ => {}
    }
    let mut c = Command::new(prog);
    c.args(rest)
        .args(["--profile", "gate-flakes", "-E", filter])
        .env(REALAPP_REPORT_DIR, &specs)
        .env(REALAPP_REPORTER, &reporter);
    let ok = status_ok(&mut c, &format!("{} -E {filter}", real.command.join(" ")))?;
    let report = std::fs::read_to_string(&real.junit)
        .with_context(|| format!("no JUnit report at {}", real.junit.display()))
        .and_then(|text| {
            std::fs::write(out, &text).with_context(|| format!("writing {}", out.display()))?;
            read_junit(&text, &specs)
        });
    Ok((ok, report))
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

/// Runs one step under the rule: the whole step once, then each timeout alone, twice. `shard`
/// (e2e only) runs that part of each browser config's first run; the setup probes run whole, and
/// a re-run names its tests, so it takes no shard.
fn step(
    root: &Path,
    suite: Suite,
    run: &Path,
    keep_in: &Path,
    args: &[String],
    real: Option<&RealAppRun>,
    shard: Option<(u32, u32)>,
) -> Result<()> {
    if (suite == Suite::RealApp) != real.is_some() {
        bail!("gate-flakes: --filter and --junit go with real-app, and only with it\n{USAGE}");
    }
    if shard.is_some() && suite != Suite::E2e {
        bail!("gate-flakes: --shard goes with e2e, and only with it\n{USAGE}");
    }
    let work = run.join(suite.name());
    std::fs::create_dir_all(&work).with_context(|| format!("creating {}", work.display()))?;
    // An earlier step's list in the same run dir would be read as this one's.
    match std::fs::remove_file(work.join(REDS)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("removing {}", work.join(REDS).display()));
        }
        _ => {}
    }
    let mut p = Place {
        root: root.to_path_buf(),
        suite,
        work,
        run: run.to_path_buf(),
        keep_in: keep_in.to_path_buf(),
        kept: None,
    };
    let mut first_reports = Vec::new();
    let mut read: Vec<Result<Report, String>> = Vec::new();
    let mut keep = |r: &Result<Report>| {
        read.push(r.as_ref().cloned().map_err(|e| format!("{e:#}")));
    };
    let mut extras: Vec<(String, Vec<String>)> = Vec::new();
    let sampler = Sampler::start();
    let judged_all = match suite {
        Suite::VitestApp | Suite::VitestRealPrograms | Suite::VitestMobile => {
            let out = p.work.join("first.json");
            let (ok, report) = run_vitest(&p, args, &out)?;
            first_reports.push(out.with_extension("gate.json"));
            first_reports.push(out);
            keep(&report);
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
                let mut first = other.clone();
                if let Some((i, n)) = shard.filter(|(_, n)| *n > 1)
                    && !ci_job::E2E_SETUP_CONFIGS.contains(&config.as_str())
                {
                    first.push(format!("--shard={i}/{n}"));
                }
                let (ok, report) = run_playwright(&p, &config, &first, &out, false)?;
                first_reports.push(out);
                keep(&report);
                merge(&mut all, judged(&config, ok, report));
                extras.push((config, other));
            }
            all
        }
        Suite::RealApp => {
            let real = real.context("a real-app step with no nextest run")?;
            let out = p.work.join("first.xml");
            let (ok, report) = run_nextest(&p, real, &real.filter, &out)?;
            first_reports.push(out.clone());
            keep(&report);
            // The specs' reports each failed test kept are its evidence too.
            if let Ok(kept) = std::fs::read_dir(out.with_extension("specs")) {
                first_reports.extend(kept.filter_map(|e| e.ok().map(|e| e.path())));
            }
            judged(suite.name(), ok, report)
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
    // The first run's cases are listed before any evidence is kept or any re-run starts, so an
    // error on the way still leaves them for the summary. The list is written again at the end.
    let unfinished = vec![(0, Some(RERUNS_UNFINISHED.to_owned())); judged_all.timeouts.len()];
    write_reds(
        &p.work,
        suite,
        &prefix,
        &reds(&read, &judged_all, &unfinished, &judged_all.real),
    )?;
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
    let judged_copy = judged_all.clone();
    // Each unit's re-runs that passed alone, and why the one after them failed.
    let mut outcomes: Vec<(u32, Option<String>)> = vec![(0, None); units.len()];
    let mut n = 0;
    let settled = settle(judged_all, |unit, attempt| {
        n += 1;
        let load = load_now()?;
        let at = units.iter().position(|u| u == unit);
        if let Some(at) = at {
            loads[at].push(format!("re-run {attempt} {load}"));
        }
        println!(
            "gate-flakes: re-run {attempt} of {RERUNS} alone, {load}: {}",
            shown(unit.label())
        );
        let ext = if suite == Suite::RealApp {
            "xml"
        } else {
            "json"
        };
        let out = p.work.join(format!("rerun-{n}.{ext}"));
        let (ok, report) = match &unit.first.id {
            TestId::Nextest { .. } => {
                let real = real.context("a nextest id outside the real-app step")?;
                let alone = nextest_alone_filter(&unit.first.id).context("a nextest id")?;
                run_nextest(&p, real, &alone, &out)?
            }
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
                run_playwright(&p, config, &a, &out, true)?
            }
        };
        if let Some(k) = &p.kept {
            // A re-run that wrote no report has its reason in the verdict below; there is
            // nothing to keep, and the verdict, not the copy, decides the step.
            let _ = std::fs::copy(&out, k.join(format!("rerun-{n}.{ext}")));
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
        if let Some(at) = at {
            match &verdict {
                Ok(()) => outcomes[at].0 += 1,
                Err(why) => outcomes[at].1 = Some(why.clone()),
            }
        }
        Ok(verdict)
    })?;
    write_reds(
        &p.work,
        suite,
        &prefix,
        &reds(&read, &judged_copy, &outcomes, &settled.failed),
    )?;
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
             deterministic, never a raised timeout.",
            suite.name(),
            flake.id,
            flake.load,
            kept.display()
        );
    }
    // Written before a clean step's reports go, so the gate-run payload names every test.
    let flaked: Vec<TestId> = settled.flakes.iter().flat_map(|u| u.ids.clone()).collect();
    let evidence = p
        .kept
        .as_ref()
        .map_or(String::new(), |k| k.display().to_string());
    crate::gate_run::write_inventory(
        &p.run,
        &crate::gate_run::step_inventory(suite.name(), &read, &first_reports, &flaked, &evidence),
    )?;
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

const USAGE: &str = "usage: cargo xtask gate-flakes \
     <vitest-app|vitest-real-programs|vitest-mobile> --run <dir> \
     --keep-in <dir> [-- <vitest args>] | e2e --run <dir> --keep-in <dir> [--shard <i>/<n>] | real-app --run <dir> --keep-in <dir> --filter <filterset> \
     --junit <path> -- <nextest command> | note --run <dir> | load <label>";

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
    let mut filter: Option<String> = None;
    let mut junit: Option<PathBuf> = None;
    let mut shard: Option<(u32, u32)> = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--run" => run_dir = Some(it.next().context("--run needs a dir")?.into()),
            "--keep-in" => keep_in = Some(it.next().context("--keep-in needs a dir")?.into()),
            "--filter" => filter = Some(it.next().context("--filter needs a filterset")?.clone()),
            "--junit" => junit = Some(it.next().context("--junit needs a path")?.into()),
            "--shard" => {
                let v = it.next().context("--shard needs <i>/<n>")?;
                shard = ci_job::shard_value("--shard", Some(v))
                    .map_err(|why| anyhow!("gate-flakes: {why}"))?;
            }
            other => bail!("gate-flakes: unexpected argument '{other}'\n{USAGE}"),
        }
    }
    let run_dir = run_dir.with_context(|| format!("gate-flakes: --run is required\n{USAGE}"))?;
    let real = match (filter, junit) {
        (Some(filter), Some(junit)) if what == "real-app" && !tail.is_empty() => Some(RealAppRun {
            command: tail.to_vec(),
            filter,
            junit,
        }),
        (None, None) if what != "real-app" => None,
        _ => bail!(
            "gate-flakes: real-app takes --filter, --junit and its nextest command after `--`, \
             and no other step takes them\n{USAGE}"
        ),
    };
    if what == "note" {
        if keep_in.is_some() || !tail.is_empty() || shard.is_some() {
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
    step(root, suite, &run_dir, &keep_in, tail, real.as_ref(), shard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_page_server_exit_stops_playwright_before_the_next_spec() {
        let dir = tempfile::tempdir().unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let place = Place {
            root: root.to_path_buf(),
            suite: Suite::E2e,
            work: dir.path().to_path_buf(),
            run: dir.path().to_path_buf(),
            keep_in: dir.path().to_path_buf(),
            kept: None,
        };
        let out = dir.path().join("report.json");
        let error = run_playwright(
            &place,
            "tests/fixtures/page-server-exit/playwright.config.ts",
            &[],
            &out,
            false,
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("page server aborted: abort: controlled page-server failure"),
            "unexpected page-server guard error: {error:#}"
        );
        assert!(
            message.contains("Node v"),
            "missing runtime diagnostic: {error:#}"
        );
        let report = read_json(&out).unwrap();
        assert_eq!(
            report["suites"][0]["specs"][1]["tests"][0]["results"],
            serde_json::json!([])
        );
    }

    #[test]
    fn a_page_server_exit_refuses_the_tier_with_its_runtime_and_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("page-server.json");
        check_page_server_failure(&path).unwrap();
        assert!(check_page_server_failure(dir.path()).is_err());
        let cause = serde_json::json!({
            "message": "page server aborted: controlled abort",
            "runtime": { "version": "v26.12.1", "executable": "/owned/node" },
            "stderr": "last diagnostic\n",
        });
        std::fs::write(&path, cause.to_string()).unwrap();
        let error = check_page_server_failure(&path).unwrap_err().to_string();
        assert!(error.contains("page server aborted: controlled abort"));
        assert!(error.contains("Node v26.12.1 (/owned/node)"));
        assert!(error.contains("last diagnostic"));
        for malformed in ["{", "{}", r#"{"message":"missing runtime"}"#] {
            std::fs::write(&path, malformed).unwrap();
            assert!(check_page_server_failure(&path).is_err(), "{malformed}");
        }
    }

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

    /// A vitest test that failed with the runner's timeout and a `waitFor` deadline, in either
    /// order, keeps the `waitFor` signal, so `ci-job` never reruns it; two runner timeouts stay
    /// the runner's.
    #[test]
    fn a_vitest_test_is_the_runners_timeout_only_when_every_message_is() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        let runner = "Error: Test timed out in 1000ms.";
        let wait = "Error: Timed out in waitFor!";
        for messages in [[runner, wait], [wait, runner]] {
            assert_eq!(
                classify_vitest(&s(&messages)),
                Cause::Timeout(Signal::VitestWait),
                "{messages:?}"
            );
        }
        assert_eq!(
            classify_vitest(&s(&[runner, runner])),
            Cause::Timeout(Signal::VitestTimeout)
        );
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

    /// The panic's own lead line, and nothing else, says whether an owned bound ran out.
    #[test]
    fn a_nextest_failure_is_a_timeout_only_by_its_own_signals() {
        let panic = |lead: &str| {
            format!(
                "thread 'real_app_x' panicked at tests/real_app/mod.rs:219:13:\n{lead}\nnote: run \
                 with `RUST_BACKTRACE=1` environment variable to display a backtrace"
            )
        };
        let expiry = panic(&format!(
            "{}: the card: not within 30s; last answer {{}}",
            marker()
        ));
        assert_eq!(
            classify_nextest("test failure", &expiry, None),
            Cause::Timeout(Signal::FixtureBound)
        );
        assert_eq!(
            classify_nextest("test timeout", "", None),
            Cause::Timeout(Signal::NextestTimeout)
        );
        // Gate 5's card-drop red: a wrong value after a stall reads as what it is.
        let wrong = panic(
            "assertion `left == right` failed: the project changed with no moment to offer the \
             folder again",
        );
        assert!(matches!(
            classify_nextest("test failure", &wrong, None),
            Cause::Real(why) if why.contains("the project changed")
        ));
        for real in [
            panic(&format!("the card: {}: not led by it", marker())),
            panic("POST /session: error sending request: connection refused"),
            format!("{expiry}\n{}", panic("a drop panicked as well")),
            "no panic here".to_owned(),
            "thread 'x' panicked at a.rs:1:1:".to_owned(),
        ] {
            assert!(
                matches!(
                    classify_nextest("test failure", &real, None),
                    Cause::Real(_)
                ),
                "{real}"
            );
        }
        for kind in [
            "test abort",
            "leak",
            "",
            "test failure with exit code ",
            "test failure with exit code 1x",
        ] {
            assert!(
                matches!(classify_nextest(kind, &expiry, None), Cause::Real(_)),
                "{kind}"
            );
        }
        assert_eq!(
            classify_nextest("test failure with exit code 101", &expiry, None),
            Cause::Timeout(Signal::FixtureBound)
        );
        // Only a line that opens a panic counts as one: a message's own words do not.
        let quoted = format!("{expiry}\nthe app panicked at startup, it said");
        assert_eq!(
            classify_nextest("test failure", &quoted, None),
            Cause::Timeout(Signal::FixtureBound)
        );
        assert_eq!(
            panic_lead("no panic"),
            Err("no panic in its output".to_owned())
        );
    }

    /// A real-app test's kept inner run counts only when every failure in it is a timeout and the
    /// run has no failure outside a test.
    #[test]
    fn a_kept_inner_run_is_a_timeout_only_when_all_of_it_is() {
        let lead = "thread 'real_app_x' panicked at tests/real_app/mod.rs:740:9:\nvitest exited \
                    exit status: 1";
        let timed = vitest_probe_report("timeout-once");
        assert_eq!(
            classify_nextest("test failure", lead, Some(Ok(timed.clone()))),
            Cause::Timeout(Signal::VitestTimeout)
        );
        let mut wrong = timed.clone();
        wrong.failures[0].cause = Cause::Real("not a timeout: AssertionError".to_owned());
        assert!(matches!(
            classify_nextest("test failure", lead, Some(Ok(wrong))),
            Cause::Real(_)
        ));
        let mut outside = timed.clone();
        outside
            .problems
            .push("a.test.ts failed outside any test: x".to_owned());
        assert!(matches!(
            classify_nextest("test failure", lead, Some(Ok(outside))),
            Cause::Real(_)
        ));
        let mut stopped = timed.clone();
        stopped.not_run.push(vt("later"));
        assert!(matches!(
            classify_nextest("test failure", lead, Some(Ok(stopped))),
            Cause::Real(_)
        ));
        // A kept run that passed says the panic came after it, from something else, which the
        // verdict names.
        let passed = Report::default();
        assert_eq!(
            classify_nextest("test failure", lead, Some(Ok(passed))),
            Cause::Real("not a timeout: vitest exited exit status: 1".to_owned())
        );
        assert!(matches!(
            classify_nextest("test failure", lead, Some(Err(anyhow!("torn")))),
            Cause::Real(_)
        ));
    }

    /// The reader takes the five entities and character references, and refuses every other
    /// shape, so a report written another way fails as real.
    #[test]
    fn the_junit_reader_refuses_what_it_does_not_read() {
        assert_eq!(
            xml_text("a &lt;b&gt; &amp; &quot;c&quot; &apos;d&apos; &#65;&#x42;").unwrap(),
            "a <b> & \"c\" 'd' AB"
        );
        for bad in ["&nbsp;", "&#xZZ;", "& lone", "&#1114112;"] {
            assert!(xml_text(bad).is_err(), "{bad}");
        }
        let ok = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="0" failures="0" errors="0"></testsuites>"#;
        assert_eq!(read_xml(ok).unwrap().name, "testsuites");
        for markup in [
            "<testsuites><!-- x --></testsuites>",
            "<testsuites><?pi x?></testsuites>",
        ] {
            let e = format!("{:#}", read_xml(markup).unwrap_err());
            assert!(e.contains("markup this does not read"), "{e}");
        }
        let single = read_xml("<testsuites name='a \"b\"'/>").unwrap();
        assert_eq!(single.attr("name"), Some("a \"b\""));
        for bad in [
            "<testsuites><!-- note --></testsuites>",
            "<testsuites><![CDATA[x]]></testsuites>",
            "<!DOCTYPE x><testsuites/>",
            "<testsuites></testsuite>",
            "<testsuites a=b/>",
            "<testsuites>",
            "<testsuites/>trailing",
        ] {
            assert!(read_xml(bad).is_err(), "{bad}");
        }
    }

    /// The real-app harness keeps its specs' reports under the names this step reads, and the
    /// Tauri crate's nextest declares the profile whose JUnit report it reads.
    #[test]
    fn the_real_app_harness_and_profile_speak_this_steps_names() {
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src-tauri/tests");
        let paths = real_app_harnesses(&tests);
        assert!(
            !paths.is_empty(),
            "no real-app harness in {}: tests/real_app/ or tests/it/real_app",
            tests.display()
        );
        for path in paths {
            let harness = std::fs::read_to_string(&path).unwrap();
            for want in [
                format!("pub const REPORT_DIR_ENV: &str = \"{REALAPP_REPORT_DIR}\";"),
                format!("pub const GATE_REPORTER_ENV: &str = \"{REALAPP_REPORTER}\";"),
                format!(".env(\"{VITEST_REPORT_VAR}\", gate_report(&report))"),
                "format!(\"{}.json\", self.test)".to_owned(),
                "format!(\"{}.gate.json\", self.test)".to_owned(),
            ] {
                assert!(harness.contains(&want), "{} lacks {want}", path.display());
            }
        }
        let config: toml::Value =
            toml::from_str(include_str!("../../app/src-tauri/.config/nextest.toml")).unwrap();
        assert_eq!(
            config["profile"]["gate-flakes"]["junit"]["path"].as_str(),
            Some("junit.xml")
        );
    }

    /// Every real-app harness under `tests`: the helper of each real-app program,
    /// `real_app/mod.rs`, and the module of the one program they share, `it/real_app/mod.rs` or
    /// `it/real_app.rs`. A half-done move can leave two, and each compiles into a program.
    fn real_app_harnesses(tests: &Path) -> Vec<std::path::PathBuf> {
        ["real_app/mod.rs", "it/real_app/mod.rs", "it/real_app.rs"]
            .map(|p| tests.join(p))
            .into_iter()
            .filter(|p| p.is_file())
            .collect()
    }

    /// The control on the harness check: with a harness in both places, both are read.
    #[test]
    fn every_real_app_harness_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let tests = dir.path();
        assert!(real_app_harnesses(tests).is_empty());
        for rel in ["real_app/mod.rs", "it/real_app/mod.rs"] {
            let path = tests.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        assert_eq!(
            real_app_harnesses(tests),
            [
                tests.join("real_app/mod.rs"),
                tests.join("it/real_app/mod.rs")
            ]
        );
    }

    /// A nextest test is re-run by its exact binary id and name; a name a filterset could misread
    /// cannot be named alone.
    #[test]
    fn a_nextest_test_is_named_alone_by_its_binary_and_name() {
        for (binary, test) in [
            (
                "hylla-app::it",
                "real_app_card_drop::real_app_adds_files_dropped_on_a_card",
            ),
            (
                "hylla-app::real_app_card_drop",
                "real_app_adds_files_dropped_on_a_card",
            ),
        ] {
            let id = TestId::Nextest {
                binary: binary.to_owned(),
                test: test.to_owned(),
            };
            assert_eq!(
                nextest_alone_filter(&id).unwrap(),
                format!("binary_id(={binary}) & test(={test})")
            );
            assert_eq!(id.unnameable(), None);
        }
        for (binary, test) in [("a::b", "x)|test(y"), ("a b", "t"), ("a", "")] {
            let id = TestId::Nextest {
                binary: binary.to_owned(),
                test: test.to_owned(),
            };
            assert!(id.unnameable().is_some(), "{id}");
        }
        assert_eq!(nextest_alone_filter(&vt("x")), None);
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

    /// An expect the runner's test budget cut short, before its own bound fired, is part of that
    /// timeout: the two errors of gate 6's ingest-wait result, verbatim. Only exact equality with
    /// the same result's budget counts.
    #[test]
    fn an_expect_cut_short_by_the_runner_budget_is_part_of_the_timeout() {
        let budget = "\u{1b}[31mTest timeout of 180000ms exceeded.\u{1b}[39m".to_owned();
        let cut = |line: &str| {
            format!(
                "Error: \u{1b}[2mexpect(\u{1b}[22m\u{1b}[31mlocator\u{1b}[39m\u{1b}[2m).\u{1b}[22m\
                 toBeEnabled\u{1b}[2m(\u{1b}[22m\u{1b}[2m)\u{1b}[22m failed\n\nLocator: \
                 getByRole('combobox', {{ name: 'Type', exact: true }})\nExpected: enabled\n\
                 {line}\n\nCall log:\n\u{1b}[2m  - Expect \"toBeEnabled\" getByRole('combobox', \
                 {{ name: 'Type', exact: true }}) with timeout 30000ms\u{1b}[22m\n\u{1b}[2m  - \
                 waiting for getByRole('combobox', {{ name: 'Type', exact: true }})\u{1b}[22m\n\
                 \u{1b}[2m  - Test timeout of 180000ms exceeded.\u{1b}[22m\n\n\n  75 | async \
                 function fillForm(page: Page, path: string): Promise<void> {{\n"
            )
        };
        let expect = cut("Error: Test timeout of 180000ms exceeded.");
        assert_eq!(
            classify_playwright("timedOut", &[budget.clone(), expect.clone()]),
            Cause::Timeout(Signal::StatusTimedOut)
        );
        for (why, status, errors) in [
            (
                "not timedOut",
                "failed",
                vec![budget.clone(), expect.clone()],
            ),
            (
                "no runner budget in the result",
                "timedOut",
                vec![expect.clone()],
            ),
            (
                "another budget",
                "timedOut",
                vec![
                    budget.clone(),
                    cut("Error: Test timeout of 30000ms exceeded."),
                ],
            ),
            (
                "not the exact line",
                "timedOut",
                vec![
                    budget.clone(),
                    cut("Error: Test timeout of 180000ms exceeded. Received: 3"),
                ],
            ),
            (
                "a budget with no count",
                "timedOut",
                vec![
                    "Test timeout of ms exceeded.".to_owned(),
                    cut("Error: Test timeout of ms exceeded."),
                ],
            ),
            (
                "a wrong value beside it",
                "timedOut",
                vec![
                    budget.clone(),
                    expect.clone(),
                    "expect(received).toBe(expected)\nExpected: 3\nReceived: 2".to_owned(),
                ],
            ),
            (
                "not an expect",
                "timedOut",
                vec![
                    budget.clone(),
                    "Error: entry HTTP 503\nError: Test timeout of 180000ms exceeded.".to_owned(),
                ],
            ),
        ] {
            assert!(
                matches!(classify_playwright(status, &errors), Cause::Real(_)),
                "{why}"
            );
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

    /// A pending page call carries the runner's timeout, not an independent assertion failure.
    #[test]
    fn captured_page_call_test_timeouts_survive_report_classification() {
        for message in [
            "Error: page.goto: Test timeout of 30000ms exceeded.",
            "Error: page.screenshot: Test timeout of 30000ms exceeded.",
            "Error: page.evaluate: Test timeout of 30000ms exceeded.",
        ] {
            for wrong in [false, true] {
                let mut errors = vec![
                    serde_json::json!({"message": "\u{1b}[31mTest timeout of 30000ms exceeded.\u{1b}[39m"}),
                    serde_json::json!({"message": message}),
                ];
                if wrong {
                    errors.push(serde_json::json!({"message":
                        "Error: expect(received).toBeGreaterThan(expected)\nExpected: > 3\nReceived: 2"}));
                }
                let doc = pw_report(serde_json::json!([{
                    "projectName": "desktop-1280x800", "status": "unexpected", "results": [{
                        "status": "timedOut", "retry": 0, "errors": errors
                    }]
                }]));
                let report = read_playwright(&doc, "playwright.config.ts").unwrap();
                let judged = judge("e2e", false, &report);
                assert_eq!(
                    judged.timeouts.len(),
                    usize::from(!wrong),
                    "{message}, wrong={wrong}"
                );
                assert_eq!(
                    judged.real.len(),
                    usize::from(wrong),
                    "{message}, wrong={wrong}"
                );
            }
        }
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

    /// API errors need the matching runner signal; similar text must not enable retries.
    #[test]
    fn page_call_budget_requires_matching_runner_and_status() {
        let runner = "\u{1b}[31mTest timeout of 30000ms exceeded.\u{1b}[39m".to_owned();
        for message in [
            "Error: page.goto: net::ERR_ABORTED",
            "Error: page.goto: Timeout 5000ms exceeded.",
            "Error: page.goto: Test timeout of ms exceeded.",
            "Error: page.goto: Test timeout of 30000ms exceeded. trailing",
            "Error: page.mouse.click: Test timeout of 30000ms exceeded.",
            "Error: page.goto: Test timeout of 5000ms exceeded.",
        ] {
            assert_eq!(playwright_signal(message), None, "{message}");
            assert!(
                matches!(
                    classify_playwright("timedOut", &[runner.clone(), message.to_owned()]),
                    Cause::Real(_)
                ),
                "{message}"
            );
        }
        let malformed_runner = "Test timeout of 30000ms extra ms exceeded.".to_owned();
        let malformed_page = format!("page.goto: {malformed_runner}");
        assert!(matches!(
            classify_playwright("timedOut", &[malformed_runner, malformed_page]),
            Cause::Real(_)
        ));
        for prefix in ["Error: ", ""] {
            let page = format!("{prefix}page.goto: Test timeout of 30000ms exceeded.");
            assert_eq!(playwright_signal(&page), None);
            assert!(matches!(
                classify_playwright("timedOut", std::slice::from_ref(&page)),
                Cause::Real(_)
            ));
            assert!(matches!(
                classify_playwright("failed", &[runner.clone(), page.clone()]),
                Cause::Real(_)
            ));
            assert_eq!(
                classify_playwright("timedOut", &[runner.clone(), page]),
                Cause::Timeout(Signal::StatusTimedOut)
            );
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
        let lint = std::fs::read_to_string(root.join("xtask/src/ci_job.rs")).unwrap();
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
printf '%s\n' "$tool ${E2E_PROTOCOL_CAPTURE-unset}" >> "$root/capture.log"
printf '%s\n' "$tool ${XTASK_VITEST_WORKERS-unset}" >> "$root/workers.log"
k=$(grep -c "^$tool " "$root/calls.log")
plan="$root/plan/$tool-$k"
if ! test -f "$plan"; then
  test "$tool" = tsc && exit 0
  echo "fake $tool: no plan $plan" >&2; exit 97
fi
REPORT=""; EXTRA=""; JUNIT=""; INNER=""; CODE=0
. "$plan"
if test -n "$JUNIT"; then mkdir -p "$(dirname "$JUNIT_OUT")"; cp "$JUNIT" "$JUNIT_OUT"; fi
if test -n "$INNER"; then cp -R "$INNER"/. "$XTASK_REALAPP_REPORT_DIR"/; fi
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
                ("app", &["vitest", "playwright", "tsc", "nextest"][..]),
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

        /// Each call's `tool` and the `XTASK_VITEST_WORKERS` it saw, `unset` when none.
        fn workers(&self) -> Vec<String> {
            std::fs::read_to_string(self.root().join("workers.log"))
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
            self.step_shard(suite, args, None)
        }

        fn step_shard(&self, suite: Suite, args: &[&str], shard: Option<(u32, u32)>) -> Result<()> {
            let run = self.run_dir();
            std::fs::create_dir_all(&run).unwrap();
            step(
                self.root(),
                suite,
                &run,
                &self.keep(),
                &s(args),
                None,
                shard,
            )
        }

        /// The step's list of cases, each split into its four fields.
        fn reds(&self, suite: Suite) -> Vec<Vec<String>> {
            std::fs::read_to_string(self.run_dir().join(suite.name()).join(REDS))
                .unwrap_or_default()
                .lines()
                .map(|l| l.split('\t').map(str::to_owned).collect())
                .collect()
        }

        /// The real-app step, its nextest the fake `nextest` in the app's tools, its JUnit
        /// report where [`Self::junit`] says.
        fn step_real(&self) -> Result<()> {
            let run = self.run_dir();
            std::fs::create_dir_all(&run).unwrap();
            let command = vec![
                self.root()
                    .join("app/node_modules/.bin/nextest")
                    .display()
                    .to_string(),
                "run".to_owned(),
                "--run-ignored".to_owned(),
                "only".to_owned(),
            ];
            let real = RealAppRun {
                command: command.clone(),
                filter: "binary(real_app_a) | binary(real_app_b)".to_owned(),
                junit: self.junit(),
            };
            step(
                self.root(),
                Suite::RealApp,
                &run,
                &self.keep(),
                &command,
                Some(&real),
                None,
            )
        }

        fn junit(&self) -> PathBuf {
            self.root().join("target/nextest/gate-flakes/junit.xml")
        }

        /// The `k`th nextest call writes `junit`, keeps `specs` (name, bytes) as the inner
        /// runs its tests kept, and exits `code`.
        fn plan_nextest(&self, k: usize, junit: &str, specs: &[(&str, &Value)], code: i32) {
            let plan = self.root().join("plan");
            let j = plan.join(format!("nextest-{k}.junit.xml"));
            std::fs::write(&j, junit).unwrap();
            let inner = plan.join(format!("nextest-{k}.specs"));
            std::fs::create_dir_all(&inner).unwrap();
            for (name, v) in specs {
                std::fs::write(inner.join(name), v.to_string()).unwrap();
            }
            std::fs::write(
                plan.join(format!("nextest-{k}")),
                format!(
                    "JUNIT='{}'\nJUNIT_OUT='{}'\nINNER='{}'\nCODE={code}\n",
                    j.display(),
                    self.junit().display(),
                    inner.display()
                ),
            )
            .unwrap();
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

    /// In the gate's marked checkout the first run and each re-run take every core, past the
    /// config's cap, through the environment: a `--maxWorkers` would lose to each project's own
    /// config.
    #[test]
    fn the_gate_checkouts_vitest_runs_take_every_core() {
        let fake = Fake::new(E2E_ONE);
        std::fs::create_dir_all(fake.root().join(".hylla")).unwrap();
        std::fs::write(fake.root().join(gate_checkout::MARKER), "").unwrap();
        vitest_probe(&fake, "vitest", "timeout-once");
        fake.step(Suite::VitestApp, &["run"]).unwrap();
        let calls = fake.calls();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(!calls.iter().any(|c| c.contains("maxWorkers")), "{calls:?}");
        let every_core = format!("vitest {}", gate_checkout::VITEST_EVERY_CORE);
        assert_eq!(fake.workers(), vec![every_core; 3]);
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
        // Outside the gate's marked checkout no run sets a worker count: each sees only what its
        // caller had, so the config's cap holds.
        assert!(!calls.iter().any(|c| c.contains("maxWorkers")), "{calls:?}");
        let inherited =
            std::env::var(gate_checkout::VITEST_WORKERS_ENV).unwrap_or_else(|_| "unset".to_owned());
        assert_eq!(fake.workers(), vec![format!("vitest {inherited}"); 3]);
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

    /// The app's unit and real-programs steps share one run dir and keep apart: each writes its
    /// own inventory and works in its own folder, so the second never overwrites the first.
    #[test]
    fn the_app_unit_and_real_programs_steps_keep_their_own_inventories() {
        let clean = probe(VITEST_PROBES, "timeout-once-rerun");
        let extra = probe(VITEST_PROBES, "timeout-once-rerun-extra");
        let fake = Fake::new(E2E_ONE);
        fake.plan("vitest", 1, &clean, Some(&extra), 0);
        fake.step(Suite::VitestApp, &["run"]).unwrap();
        fake.plan("vitest", 2, &clean, Some(&extra), 0);
        fake.step(
            Suite::VitestRealPrograms,
            &["run", "--project=real-programs"],
        )
        .unwrap();
        let calls = fake.calls();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(
            calls[1].starts_with("vitest run --project=real-programs"),
            "{calls:?}"
        );
        let run = fake.run_dir();
        for s in [Suite::VitestApp, Suite::VitestRealPrograms] {
            let path = crate::gate_run::inventory_path(&run, s.name());
            let inv: crate::gate_run::StepInventory =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(inv.suite, s.name());
            assert!(!inv.tests.is_empty(), "{}", s.name());
            assert!(run.join(s.name()).is_dir(), "{}", s.name());
        }
        assert_eq!(
            Suite::parse("vitest-real-programs"),
            Some(Suite::VitestRealPrograms)
        );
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
        // A green step with flakes lists them: each counts as passed and is owed a card.
        let reds = fake.reds(Suite::E2e);
        assert_eq!(reds.len(), 2, "{reds:?}");
        for (r, project) in reds.iter().zip(["desktop-1280x800", "mobile-375x667"]) {
            assert_eq!(
                r[0],
                format!(
                    "serial-timeout.spec.ts › serial group › first times out once › {project} \
                     (its serial group of 3, re-run whole)"
                )
            );
            assert_eq!(r[1], RED_TIMED_OUT);
            assert_eq!(r[2], "2 of 2 passed alone: counts as passed, owed a card");
        }
        let (_, names) = fake.kept();
        assert!(
            names.contains(&"first-playwright.json".to_owned()),
            "{names:?}"
        );
        assert!(names.contains(&"rerun-4.json".to_owned()), "{names:?}");
    }

    /// An error that ends the step before its re-runs do still leaves the first run's cases
    /// listed: the summary names them, never only "failed outside any test".
    #[test]
    fn an_error_before_the_re_runs_end_keeps_the_first_runs_list() {
        let fake = Fake::new(E2E_ONE);
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "serial-timeout-first"),
            None,
            1,
        );
        // The first re-run's test list cannot be written: a folder holds its name.
        std::fs::create_dir_all(fake.run_dir().join("e2e/rerun-1.list")).unwrap();
        let e = fake.step(Suite::E2e, &[]).unwrap_err();
        assert!(format!("{e:#}").contains("rerun-1.list"), "{e:#}");
        assert_eq!(fake.calls().len(), 2, "{:?}", fake.calls());
        let reds = fake.reds(Suite::E2e);
        assert_eq!(reds.len(), 2, "{reds:?}");
        for r in &reds {
            assert_eq!(r[1], RED_TIMED_OUT, "{r:?}");
            assert_eq!(r[2], format!("0 of {RERUNS} passed alone"), "{r:?}");
            assert_eq!(r[3], RERUNS_UNFINISHED, "{r:?}");
        }
    }

    /// Only a re-run declares the protocol capture: the first run takes whatever its caller
    /// declared, so a plain gate pays for no capture.
    #[test]
    fn only_a_playwright_re_run_declares_the_protocol_capture() {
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
        let caller = std::env::var(E2E_PROTOCOL_CAPTURE.0).unwrap_or_else(|_| "unset".to_owned());
        let seen: Vec<String> = std::fs::read_to_string(fake.root().join("capture.log"))
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("playwright "))
            .map(str::to_owned)
            .collect();
        let mut want = vec![format!("playwright {caller}")];
        want.extend(std::iter::repeat_n("playwright 1".to_owned(), 4));
        assert_eq!(seen, want);
        assert_eq!(E2E_PROTOCOL_CAPTURE, ("E2E_PROTOCOL_CAPTURE", "1"));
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
                "playwright test -c playwright.config.ts --retries=0 --reporter=list,json"
                    .to_owned()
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
            "playwright test -c tests/fixtures/w/controls.config.ts --workers 1 --retries=0 \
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

    /// A shard runs that part of each browser config and the setup probes whole, Playwright's
    /// retry off in every run; the step lists each red case by its test, a failure that is no
    /// timeout marked never re-run. The flag goes with e2e only.
    #[test]
    fn a_sharded_e2e_step_runs_its_part_and_lists_each_red_case() {
        let setup = ci_job::E2E_SETUP_CONFIGS[0];
        let fake = Fake::new(&format!(
            "tsc -p x && {{ playwright test; a=$?; playwright test -c {setup}; b=$?; }}"
        ));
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
        assert!(fake.step_shard(Suite::E2e, &[], Some((2, 6))).is_err());
        assert_eq!(
            fake.calls(),
            vec![
                "tsc -p x".to_owned(),
                "playwright test -c playwright.config.ts --shard=2/6 --retries=0 \
                 --reporter=list,json"
                    .to_owned(),
                format!("playwright test -c {setup} --retries=0 --reporter=list,json"),
            ],
            "a failure that is no timeout was re-run, or a config ran the wrong part"
        );
        let reds = fake.reds(Suite::E2e);
        assert!(!reds.is_empty());
        for r in &reds {
            assert_eq!(r.len(), 4, "{r:?}");
            assert_eq!(r[2], "never re-run", "{r:?}");
            assert!(
                r[0].starts_with("serial-value.spec.ts › ") || r[0] == "(no test)",
                "{r:?}"
            );
        }
        assert!(reds.iter().any(|r| r[1] == RED_FAILED), "{reds:?}");
        // One shard of one passes no flag; a shard outside e2e is refused before anything runs.
        let fake = Fake::new(E2E_ONE);
        fake.plan(
            "playwright",
            1,
            &probe(PW_PROBES, "serial-timeout-rerun-desktop"),
            None,
            0,
        );
        fake.step_shard(Suite::E2e, &[], Some((1, 1))).unwrap();
        assert_eq!(
            fake.calls()[1],
            "playwright test -c playwright.config.ts --retries=0 --reporter=list,json"
        );
        assert!(
            fake.reds(Suite::E2e).is_empty(),
            "a clean step lists nothing"
        );
        let fake = Fake::new(E2E_ONE);
        assert!(
            fake.step_shard(Suite::VitestApp, &["run"], Some((1, 2)))
                .is_err()
        );
        assert!(fake.calls().is_empty());
    }

    /// Real Playwright 1.64.1 reports: the wrong value is a failure that is no timeout, never
    /// re-run; each timeout says how many of its re-runs alone passed. A red step whose failure
    /// names no test still lists one line, and each field fits one table cell.
    #[test]
    fn the_red_list_names_each_case_and_how_it_failed() {
        let r = read_playwright(&doc(PW_FIRST), "playwright.config.ts").unwrap();
        let j = judge("playwright.config.ts", false, &r);
        assert_eq!(j.timeouts.len(), 2);
        let outcomes = [
            (RERUNS, None),
            (1, Some("it timed out again (status timedOut)".to_owned())),
        ];
        let listed = reds(&[Ok(r)], &j, &outcomes, &["x".to_owned()]);
        let rows: Vec<(&str, &str, &str)> = listed
            .iter()
            .map(|r| (r.case.as_str(), r.class, r.reruns.as_str()))
            .collect();
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(
            rows[0]
                .0
                .starts_with("flake-probe.spec.ts › flake probe › ")
                && rows[0].0.ends_with(" › desktop-1280x800")
                && rows[0].1 == RED_FAILED
                && rows[0].2 == "never re-run",
            "{rows:?}"
        );
        assert_eq!(
            rows[1],
            (
                "flake-probe.spec.ts › flake probe › times out on its first run only › \
                 desktop-1280x800",
                RED_TIMED_OUT,
                "2 of 2 passed alone: counts as passed, owed a card"
            )
        );
        assert_eq!(
            rows[2],
            (
                "flake-probe.spec.ts › flake probe › times out on every run › desktop-1280x800",
                RED_TIMED_OUT,
                "1 of 2 passed alone"
            )
        );
        assert_eq!(listed[2].why, "it timed out again (status timedOut)");
        // Nothing names a test: one line outside any test, so a red step never lists nothing.
        for (reports, failed) in [
            (
                vec![Err("not JSON".to_owned())],
                vec!["e2e: unreadable".to_owned()],
            ),
            (
                Vec::new(),
                vec!["e2e exited non-zero, and its report names no failed test".to_owned()],
            ),
        ] {
            let l = reds(&reports, &Judged::default(), &[], &failed);
            assert_eq!(l.len(), 1, "{l:?}");
            assert_eq!(l[0].class, RED_OUTSIDE);
        }
        assert!(reds(&[], &Judged::default(), &[], &[]).is_empty());
        // Another config follows the name; a cell holds one line and no bare `|`.
        let quiet = TestId::Playwright {
            config: "playwright.quiet.config.ts".to_owned(),
            project: "desktop-1280x800".to_owned(),
            file: "board-poll.spec.ts".to_owned(),
            titles: s(&["polls"]),
        };
        assert_eq!(
            case_name(&quiet),
            "board-poll.spec.ts › polls › desktop-1280x800 (playwright.quiet.config.ts)"
        );
        let tsv = reds_tsv(
            &[Red {
                case: "a | b".to_owned(),
                class: RED_FAILED,
                reruns: "never re-run".to_owned(),
                why: "line one\tand\nline two".to_owned(),
            }],
            "",
        );
        assert_eq!(
            tsv,
            "a \\| b\tfailed, not a timeout\tnever re-run\tline one and line two\n"
        );
        // The checkout's root goes before the cut, so a long root never fills a field.
        let root = format!("/{}/", "r".repeat(RED_FIELD_CHARS));
        let tsv = reds_tsv(
            &[Red {
                case: "(no test)".to_owned(),
                class: RED_OUTSIDE,
                reruns: "never re-run".to_owned(),
                why: format!("{root}app/tests/e2e/a.spec.ts did not load"),
            }],
            &root,
        );
        assert_eq!(
            tsv,
            format!(
                "(no test)\t{RED_OUTSIDE}\tnever re-run\tapp/tests/e2e/a.spec.ts did not load\n"
            )
        );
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

    /// Real-app tests as nextest names them: modules of the app's one test program `it`.
    const CARD_DROP: (&str, &str) = (
        "hylla-app::it",
        "real_app_card_drop::real_app_adds_files_dropped_on_a_card",
    );
    const BOARD_SPECS: (&str, &str) = (
        "hylla-app::it",
        "real_app_board_specs::real_app_board_specs_pass_against_the_real_desktop",
    );
    /// The board specs test's own name, under which the harness keeps its inner vitest run.
    const BOARD_SPECS_OWN: &str = "real_app_board_specs_pass_against_the_real_desktop";

    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }

    /// One test of a [`junit`] report: its binary id and name, and its failure type and text when
    /// it failed.
    type JunitCase<'a> = ((&'a str, &'a str), Option<(&'a str, &'a str)>);

    /// A JUnit report in the shape nextest 0.9.146 writes (`nextest-junit.xml` holds a captured
    /// one): each test passed, or failed with its failure type and panic text.
    fn junit(cases: &[JunitCase]) -> String {
        let failures = cases.iter().filter(|(_, f)| f.is_some()).count();
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"nextest-run\" \
             tests=\"{}\" skipped=\"0\" failures=\"{failures}\" errors=\"0\" uuid=\"u\" \
             timestamp=\"2026-10-23T10:16:50.082-07:00\" time=\"1.0\">\n",
            cases.len()
        );
        let mut binaries: Vec<&str> = Vec::new();
        for ((b, _), _) in cases {
            if !binaries.contains(b) {
                binaries.push(b);
            }
        }
        for b in binaries {
            let n = cases.iter().filter(|((x, _), _)| *x == b).count();
            out.push_str(&format!("    <testsuite name=\"{b}\" tests=\"{n}\">\n"));
            for ((_, t), f) in cases.iter().filter(|((x, _), _)| *x == b) {
                let at = "timestamp=\"2026-10-23T10:16:50.082-07:00\" time=\"0.008\"";
                match f {
                    None => out.push_str(&format!(
                        "        <testcase name=\"{t}\" classname=\"{b}\" {at}/>\n"
                    )),
                    Some((kind, text)) => out.push_str(&format!(
                        "        <testcase name=\"{t}\" classname=\"{b}\" {at}>\n            \
                         <failure message=\"{}\" type=\"{kind}\">{}</failure>\n            \
                         <system-out>running 1 test\n</system-out>\n        </testcase>\n",
                        xml_escape(text.lines().next().unwrap_or("")),
                        xml_escape(text)
                    )),
                }
            }
            out.push_str("    </testsuite>\n");
        }
        out.push_str("</testsuites>\n");
        out
    }

    fn junit_clean() -> String {
        junit(&[(CARD_DROP, None)])
    }

    /// The failure type nextest 0.9.146 writes for a test that panicked.
    const FAILED: &str = "test failure with exit code 101";

    fn panicked(test: &str, lead: &str) -> String {
        format!(
            "thread '{test}' (594949009) panicked at tests/real_app/mod.rs:219:13:\n{lead}\nnote: \
             run with `RUST_BACKTRACE=1` environment variable to display a backtrace"
        )
    }

    /// An `<error>` is a real failure, counted apart from failures; a test with two failures, or
    /// a child this does not know, is a report this does not read.
    #[test]
    fn junit_errors_count_apart_and_odd_shapes_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let case = |body: &str, failures: u32, errors: u32| {
            format!(
                "<testsuites tests=\"2\" failures=\"{failures}\" errors=\"{errors}\">\
                 <testsuite name=\"b::x\"><testcase name=\"t\" classname=\"b::x\">{body}\
                 </testcase><testcase name=\"u\" classname=\"b::x\"><failure type=\"test \
                 timeout\"/></testcase></testsuite></testsuites>"
            )
        };
        let r = read_junit(
            &case("<error type=\"test abort\">x</error>", 1, 1),
            dir.path(),
        )
        .unwrap();
        assert_eq!(r.problems, Vec::<String>::new());
        assert_eq!(r.failures.len(), 2);
        assert!(matches!(&r.failures[0].cause, Cause::Real(why) if why.contains("test abort")));
        let r = read_junit(&case("<error type=\"e\">x</error>", 2, 0), dir.path()).unwrap();
        assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
        for bad in [
            "<failure type=\"a\">x</failure><failure type=\"b\">y</failure>",
            "<rerunFailure type=\"a\">x</rerunFailure>",
            "<skipped/><failure type=\"a\">x</failure>",
        ] {
            assert!(read_junit(&case(bad, 2, 0), dir.path()).is_err(), "{bad}");
        }
    }

    /// The captured report of nextest 0.9.146 on a probe crate, one test per ending: read as
    /// what each ending is, with its counts agreeing.
    #[test]
    fn a_captured_nextest_report_reads_each_ending_as_what_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let r = read_junit(
            include_str!("../tests/fixtures/gate_flakes/nextest-junit.xml"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(r.problems, Vec::<String>::new());
        let id = |t: &str| TestId::Nextest {
            binary: "junit-probe::probe".to_owned(),
            test: t.to_owned(),
        };
        assert_eq!(r.ran.len(), 6);
        assert!(r.ran.contains(&(id("passes"), true)));
        assert!(r.ran.contains(&(id("ignored_passes"), true)));
        let cause = |t: &str| {
            r.failures
                .iter()
                .find(|f| f.id == id(t))
                .map(|f| f.cause.clone())
                .unwrap()
        };
        assert_eq!(
            cause("fails_on_a_typed_bound_expiry"),
            Cause::Timeout(Signal::FixtureBound)
        );
        assert_eq!(
            cause("runs_past_the_slow_timeout"),
            Cause::Timeout(Signal::NextestTimeout)
        );
        assert!(matches!(
            cause("fails_on_a_wrong_value"),
            Cause::Real(why) if why.contains("the project changed")
        ));
        assert!(matches!(cause("ignored_fails"), Cause::Real(_)));
        // 10:22:39.916 at -07:00, plus its 9 ms.
        let typed = r
            .failures
            .iter()
            .find(|f| f.id == id("fails_on_a_typed_bound_expiry"))
            .unwrap();
        assert_eq!(typed.at, junit_ms("2026-10-23T17:22:39.925+00:00"));
        assert_eq!(
            junit_ms("2026-10-23T10:22:39.916-07:00"),
            iso_ms("2026-10-23T17:22:39.916Z")
        );
        assert_eq!(junit_ms("2026-10-23T10:22:39.916"), None);
        assert_eq!(
            junit_ms("2026-10-23T23:00:00.000+05:30"),
            iso_ms("2026-10-23T17:30:00.000Z")
        );
        assert_eq!(junit_ms("2026-10-23T23:00:00.000*05:30"), None);
    }

    /// The typed bound marker, from the wire declaration this module reads it from.
    fn marker() -> String {
        let protocol: Value =
            serde_json::from_str(include_str!("../../app/tests/fixture-bound-protocol.json"))
                .unwrap();
        protocol["timeout"].as_str().unwrap().to_owned()
    }

    fn expired() -> String {
        format!(
            "{}: POST /session/s/window/rect: operation timed out",
            marker()
        )
    }

    /// A real-app test whose owned deadline ran out under load is re-run alone, by its binary id
    /// and name, twice, and named in the ledger; the step passes.
    #[test]
    fn a_real_app_timeout_that_passes_alone_twice_is_a_flake() {
        let fake = Fake::new(E2E_ONE);
        let first = junit(&[
            (BOARD_SPECS, None),
            (
                CARD_DROP,
                Some((FAILED, &panicked(CARD_DROP.1, &expired()))),
            ),
        ]);
        fake.plan_nextest(1, &first, &[], 100);
        for k in [2, 3] {
            fake.plan_nextest(k, &junit(&[(CARD_DROP, None)]), &[], 0);
        }
        fake.step_real().unwrap();
        let calls = fake.calls();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(
            calls[0].ends_with(
                "run --run-ignored only --profile gate-flakes -E binary(real_app_a) | \
                 binary(real_app_b)"
            ),
            "{}",
            calls[0]
        );
        for c in &calls[1..] {
            assert!(
                c.ends_with(
                    "run --run-ignored only --profile gate-flakes -E \
                     binary_id(=hylla-app::it) & \
                     test(=real_app_card_drop::real_app_adds_files_dropped_on_a_card)"
                ),
                "{c}"
            );
        }
        let flakes = read_ledger(&fake.run_dir()).unwrap();
        assert_eq!(
            flakes.iter().map(Flake::label).collect::<Vec<_>>(),
            ["real-app: hylla-app::it real_app_card_drop::real_app_adds_files_dropped_on_a_card"]
        );
        let (dir, names) = fake.kept();
        assert!(names.contains(&"first.xml".to_owned()), "{names:?}");
        assert!(names.contains(&"rerun-2.xml".to_owned()), "{names:?}");
        let log = std::fs::read_to_string(dir.join("1-first-failure.txt")).unwrap();
        assert!(log.contains("signal: fixture bound expiry\n"), "{log}");
    }

    /// Gate 5's card-drop red, a wrong value after a stall, is real: never re-run, and the step
    /// fails naming it.
    #[test]
    fn a_real_app_wrong_value_is_never_re_run() {
        let fake = Fake::new(E2E_ONE);
        let wrong = panicked(
            CARD_DROP.1,
            "assertion `left == right` failed: the project changed with no moment to offer the \
             folder again",
        );
        fake.plan_nextest(1, &junit(&[(CARD_DROP, Some((FAILED, &wrong)))]), &[], 100);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(e.contains("the project changed with no moment"), "{e}");
        assert_eq!(fake.calls().len(), 1, "a wrong value was re-run");
        assert!(read_ledger(&fake.run_dir()).unwrap().is_empty());
    }

    /// The board specs' inner vitest run, kept by the harness, whose only failure timed out: the
    /// Rust test is re-run alone; a re-run that ran another test beside it is no pass.
    #[test]
    fn a_real_app_specs_timeout_reruns_and_a_rerun_must_be_alone() {
        let fake = Fake::new(E2E_ONE);
        let lead = panicked(BOARD_SPECS.1, "vitest exited exit status: 1");
        let first = junit(&[(BOARD_SPECS, Some((FAILED, &lead)))]);
        let inner = probe(VITEST_PROBES, "timeout-once-first");
        let extra = probe(VITEST_PROBES, "timeout-once-first-extra");
        let (json, gate) = (
            format!("{BOARD_SPECS_OWN}.json"),
            format!("{BOARD_SPECS_OWN}.gate.json"),
        );
        let kept = [(json.as_str(), &inner), (gate.as_str(), &extra)];
        fake.plan_nextest(1, &first, &kept, 100);
        fake.plan_nextest(2, &junit(&[(BOARD_SPECS, None), (CARD_DROP, None)]), &[], 0);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(
            e.contains("re-run 1 of 2 alone failed: the run did not hold exactly this test"),
            "{e}"
        );
        // Without the gate's second report the kept run cannot be read whole, so it is real.
        let fake = Fake::new(E2E_ONE);
        fake.plan_nextest(1, &first, &kept[..1], 100);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(e.contains("second vitest report"), "{e}");
        assert_eq!(fake.calls().len(), 1);
    }

    /// A real-app test that is a module of one program is named `module::test` in the report,
    /// while its kept inner run may be under its own name: either is read, the short one only
    /// when no other test ends in it.
    #[test]
    fn a_kept_inner_run_is_found_under_a_module_tests_own_name() {
        let lead = panicked(BOARD_SPECS_OWN, "vitest exited exit status: 1");
        let full = BOARD_SPECS.1.to_owned();
        let one = junit(&[(("hylla-app::it", &full), Some((FAILED, &lead)))]);
        let keep = |dir: &Path, name: &str| {
            for (file, key) in [
                (format!("{name}.json"), "timeout-once-first"),
                (format!("{name}.gate.json"), "timeout-once-first-extra"),
            ] {
                let v = probe(VITEST_PROBES, key);
                std::fs::write(dir.join(file), serde_json::to_string(&v).unwrap()).unwrap();
            }
        };
        let cause = |doc: &str, dir: &Path| {
            let r = read_junit(doc, dir).unwrap();
            r.failures
                .into_iter()
                .find(|f| {
                    f.id == TestId::Nextest {
                        binary: "hylla-app::it".to_owned(),
                        test: full.clone(),
                    }
                })
                .unwrap()
                .cause
        };
        for name in [full.as_str(), BOARD_SPECS_OWN] {
            let dir = tempfile::tempdir().unwrap();
            keep(dir.path(), name);
            assert!(
                matches!(cause(&one, dir.path()), Cause::Timeout(_)),
                "{name}"
            );
        }
        // Another module's test of the same own name: the short file is no longer this test's.
        let dir = tempfile::tempdir().unwrap();
        keep(dir.path(), BOARD_SPECS_OWN);
        let other = format!("real_app_board::{BOARD_SPECS_OWN}");
        let two = junit(&[
            (("hylla-app::it", &full), Some((FAILED, &lead))),
            (("hylla-app::it", &other), None),
        ]);
        assert!(matches!(cause(&two, dir.path()), Cause::Real(_)));
    }

    /// A test with a module path in a program other than `it` never reads a run kept under its
    /// own short name: that file can be another program's.
    #[test]
    fn a_short_kept_run_is_read_only_for_the_one_program() {
        let lead = panicked(BOARD_SPECS_OWN, "vitest exited exit status: 1");
        let full = format!("tests::{BOARD_SPECS_OWN}");
        let dir = tempfile::tempdir().unwrap();
        for (file, key) in [
            (format!("{BOARD_SPECS_OWN}.json"), "timeout-once-first"),
            (
                format!("{BOARD_SPECS_OWN}.gate.json"),
                "timeout-once-first-extra",
            ),
        ] {
            let v = probe(VITEST_PROBES, key);
            std::fs::write(dir.path().join(file), serde_json::to_string(&v).unwrap()).unwrap();
        }
        for (binary, timeout) in [
            ("hylla-app::real_app_board_specs", false),
            ("hylla-app::it", true),
        ] {
            let doc = junit(&[((binary, &full), Some((FAILED, &lead)))]);
            let r = read_junit(&doc, dir.path()).unwrap();
            let cause = &r.failures[0].cause;
            assert_eq!(
                matches!(cause, Cause::Timeout(_)),
                timeout,
                "{binary}: {cause:?}"
            );
        }
    }

    /// A test with no module path never reads a run kept under its name when a module's test of
    /// the one program ends in the same name: that file can be the module test's.
    #[test]
    fn a_test_without_a_module_reads_its_name_only_when_no_module_test_ends_in_it() {
        let lead = panicked(BOARD_SPECS_OWN, "vitest exited exit status: 1");
        let dir = tempfile::tempdir().unwrap();
        for (file, key) in [
            (format!("{BOARD_SPECS_OWN}.json"), "timeout-once-first"),
            (
                format!("{BOARD_SPECS_OWN}.gate.json"),
                "timeout-once-first-extra",
            ),
        ] {
            let v = probe(VITEST_PROBES, key);
            std::fs::write(dir.path().join(file), serde_json::to_string(&v).unwrap()).unwrap();
        }
        let program = ("hylla-app::real_app_board_specs", BOARD_SPECS_OWN);
        let full = format!("real_app_board_specs::{BOARD_SPECS_OWN}");
        let alone = junit(&[(program, Some((FAILED, &lead)))]);
        let beside = junit(&[
            (program, Some((FAILED, &lead))),
            (("hylla-app::it", &full), None),
        ]);
        for (doc, timeout) in [(&alone, true), (&beside, false)] {
            let r = read_junit(doc, dir.path()).unwrap();
            let cause = &r.failures[0].cause;
            assert_eq!(
                matches!(cause, Cause::Timeout(_)),
                timeout,
                "{doc}: {cause:?}"
            );
        }
    }

    /// A report whose counts disagree with its tests, a report that is missing, and a failing
    /// exit over a clean report are each real.
    #[test]
    fn a_real_app_report_that_cannot_be_trusted_fails_the_step() {
        let fake = Fake::new(E2E_ONE);
        let lying = junit(&[(
            CARD_DROP,
            Some((FAILED, &panicked(CARD_DROP.1, &expired()))),
        )])
        .replace("failures=\"1\"", "failures=\"2\"");
        fake.plan_nextest(1, &lying, &[], 100);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        // Its timeout is still re-run, as every step's are; the count stays a real failure.
        assert!(e.contains("the JUnit report counts 2 failure(s)"), "{e}");
        let fake = Fake::new(E2E_ONE);
        fake.plan_silent("nextest", 1, 100);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(e.contains("no JUnit report"), "{e}");
        let fake = Fake::new(E2E_ONE);
        fake.plan_nextest(1, &junit(&[(CARD_DROP, None)]), &[], 100);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(e.contains("exited non-zero"), "{e}");
        // A clean run passes, and an earlier run's report at the path is never read as its own.
        let fake = Fake::new(E2E_ONE);
        fake.plan_nextest(1, &junit(&[(CARD_DROP, None)]), &[], 0);
        fake.step_real().unwrap();
        fake.plan_silent("nextest", 2, 0);
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(e.contains("no JUnit report"), "{e}");
        // A report path that cannot be cleared is refused before nextest runs.
        let fake = Fake::new(E2E_ONE);
        std::fs::create_dir_all(fake.junit().join("held")).unwrap();
        let e = format!("{:#}", fake.step_real().unwrap_err());
        assert!(e.contains("removing"), "{e}");
        assert!(fake.calls().is_empty());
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
        let junit = fake.junit().display().to_string();
        for bad in [
            vec![
                "real-app",
                "--run",
                &run,
                "--keep-in",
                &keep,
                "--",
                "nextest",
            ],
            vec![
                "real-app",
                "--run",
                &run,
                "--keep-in",
                &keep,
                "--filter",
                "f",
                "--",
                "x",
            ],
            vec![
                "real-app",
                "--run",
                &run,
                "--keep-in",
                &keep,
                "--filter",
                "f",
                "--junit",
                &junit,
            ],
            vec![
                "vitest-app",
                "--run",
                &run,
                "--keep-in",
                &keep,
                "--filter",
                "f",
                "--junit",
                &junit,
            ],
            vec!["real-app", "--run", &run, "--keep-in", &keep, "--filter"],
        ] {
            assert!(super::run(fake.root(), &s(&bad)).is_err(), "{bad:?}");
        }
        assert_eq!(
            fake.calls().len(),
            3,
            "a refused real-app command ran a tool"
        );
        fake.plan_nextest(1, &junit_clean(), &[], 0);
        let nextest = fake.root().join("app/node_modules/.bin/nextest");
        let nextest = nextest.display().to_string();
        super::run(
            fake.root(),
            &s(&[
                "real-app",
                "--run",
                &run,
                "--keep-in",
                &keep,
                "--filter",
                "binary(x)",
                "--junit",
                &junit,
                "--",
                &nextest,
                "run",
            ]),
        )
        .unwrap();
        assert_eq!(
            fake.calls().last().unwrap(),
            "nextest run --profile gate-flakes -E binary(x)"
        );
        std::fs::write(fake.run_dir().join(LEDGER), "nonsense\ta\tb\tc\n").unwrap();
        assert!(super::run(fake.root(), &s(&["note", "--run", &run])).is_err());
    }

    /// The reasons a step fails with, or the one unit it may rerun.
    fn alone(
        exit_ok: bool,
        report: Result<Report>,
    ) -> std::result::Result<Vec<String>, Vec<String>> {
        timeouts_alone("step", exit_ok, report).map(|u| u.iter().map(Unit::label).collect())
    }

    /// A ci-job step reruns only when every failed test ran out of the runner's own time:
    /// nextest's `test timeout`, or vitest's `Test timed out in <n>ms.` and the stand-in line its
    /// JSON report records. An assertion, a timeout beside one, an unreadable report or an exit
    /// that disagrees with the report is a reason to fail, never a rerun.
    #[test]
    fn a_step_reruns_only_when_every_failure_timed_out() {
        let dir = tempfile::tempdir().unwrap();
        let read = |cases: &[JunitCase]| read_junit(&junit(cases), dir.path());
        let timed_out = (("b::x", "slow"), Some(("test timeout", "")));
        let text = panicked("wrong", "assertion failed");
        let wrong = (("b::x", "wrong"), Some((FAILED, text.as_str())));
        assert_eq!(
            alone(false, read(&[timed_out])),
            Ok(vec!["b::x slow".to_owned()])
        );
        assert!(alone(false, read(&[wrong])).is_err());
        let mixed = alone(false, read(&[timed_out, wrong])).unwrap_err();
        assert!(mixed.iter().any(|r| r.contains("wrong")), "{mixed:?}");
        assert!(alone(false, Err(anyhow!("no JUnit report"))).is_err());
        assert!(
            alone(false, read(&[(("b::x", "ok"), None)])).is_err(),
            "a red exit, no failure"
        );
        assert!(
            alone(true, read(&[timed_out])).is_err(),
            "a green exit over a failure"
        );
        let text = panicked("hung", "assertion failed");
        let hung = alone(
            false,
            read(&[(("b::x", "hung"), Some(("test timeout", text.as_str())))]),
        )
        .unwrap_err();
        assert!(hung[0].contains("panicked, then timed out"), "{hung:?}");
        let id = TestId::Nextest {
            binary: "b::x".to_owned(),
            test: "inner".to_owned(),
        };
        let inner = Report {
            ran: vec![(id.clone(), false)],
            failures: vec![Failure {
                id,
                cause: Cause::Timeout(Signal::VitestTimeout),
                detail: String::new(),
                at: None,
            }],
            ..Report::default()
        };
        let inner = alone(false, Ok(inner)).unwrap_err();
        assert!(
            inner[0].contains("not the runner's own test timeout"),
            "a nextest test whose inner vitest run timed out: {inner:?}"
        );

        let first = probe(VITEST_PROBES, "timeout-once-first");
        let extra = probe(VITEST_PROBES, "timeout-once-first-extra");
        let vitest = |message: &str| {
            let mut d = first.clone();
            d["testResults"][0]["assertionResults"][0]["failureMessages"] =
                serde_json::json!([message]);
            alone(false, read_vitest(&d, &extra))
        };
        let name = "/checkout/probes/vitest/timeout-once.test.mjs > probe times out once";
        assert_eq!(
            alone(false, read_vitest(&first, &extra)),
            Ok(vec![name.to_owned()])
        );
        assert_eq!(
            vitest(
                "Error: Test timed out in 5000ms.\nIf this is a long-running test, pass a timeout"
            ),
            Ok(vec![name.to_owned()])
        );
        assert!(vitest("AssertionError: expected 1 to be 2").is_err());
        let wait = vitest("Error: Timed out in waitFor!").unwrap_err();
        assert!(
            wait[0].contains("not the runner's own test timeout"),
            "{wait:?}"
        );
    }
}
