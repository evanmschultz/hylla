//! A test step that failed only because tests ran out of time. Each such test runs again alone,
//! twice, one after the other, while no other step of the run goes on. When both reruns of every
//! such test pass, the step passes, and the run names each test so nobody reads the round as
//! untouched. Any other failure (an assertion, a panic, a crash, a leak, a report that cannot be
//! read, a run that stopped early) fails the step, and nothing is rerun.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use super::{Action, CommandRunner, Step};
use crate::gate_checkout;
use crate::gate_flakes::{self, Judged, RERUNS, Report, TestId};
use crate::gate_stamp::Rerun;
use crate::pinned_python::{self, Pinned};

/// Which report a test step writes, so a failed run is read test by test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reported {
    /// A workspace nextest run: its JUnit report.
    Nextest,
    /// A vitest project run: its JSON report and the gate's second report.
    Vitest,
}

/// nextest's documented exit code when one or more tests failed:
/// `NextestExitCode::TEST_RUN_FAILED` in `nextest-metadata`.
const NEXTEST_TEST_RUN_FAILED: i32 = 100;

/// vitest's exit code when tests failed.
const VITEST_TESTS_FAILED: i32 = 1;

impl Reported {
    fn suite(self) -> &'static str {
        match self {
            Reported::Nextest => "nextest",
            Reported::Vitest => "vitest",
        }
    }

    /// The exit code the runner ends with when its tests failed. Any other end, a signal or
    /// another code, is the runner's own failure, which no rerun can clear.
    fn tests_failed_code(self) -> i32 {
        match self {
            Reported::Nextest => NEXTEST_TEST_RUN_FAILED,
            Reported::Vitest => VITEST_TESTS_FAILED,
        }
    }
}

/// Where nextest writes the JUnit report of a workspace run in `root`: the `junit.path` of the
/// checkout's profile in `.config/nextest.toml`, under nextest's store dir, which is
/// `target/nextest/<profile>` in the workspace root whatever the cargo target dir.
pub(super) fn nextest_junit(root: &Path) -> PathBuf {
    let profile = gate_checkout::nextest_profile(root)
        .get(1)
        .copied()
        .unwrap_or("default");
    root.join("target/nextest").join(profile).join("junit.xml")
}

/// The build folder a step's commands get as `CARGO_TARGET_DIR`: the step's own, else
/// `child_target`, the one its job gives every child.
pub(super) fn target_dir<'a>(step: &'a Step, child_target: Option<&'a Path>) -> Option<&'a Path> {
    match &step.action {
        Action::Cmd { target_dir, .. } => target_dir.as_deref().or(child_target),
        Action::Task(_) => None,
    }
}

/// The command a step's action runs, with `args` in place of its own, in the build folder
/// [`target_dir`] names.
pub(super) fn command(
    step: &Step,
    args: &[String],
    child_target: Option<&Path>,
) -> Result<Command> {
    command_with(step, args, child_target, &|cwd| {
        pinned_python::pinned(cwd).cloned()
    })
}

/// [`command`], with the pinned CPython of a step that needs it found by `python`. A step that
/// needs it and has none fails with the refusal: it never falls back to another `python3`.
fn command_with(
    step: &Step,
    args: &[String],
    child_target: Option<&Path>,
    python: &dyn Fn(&Path) -> Result<Pinned, String>,
) -> Result<Command> {
    let Action::Cmd {
        program,
        cwd,
        env,
        pinned_python,
        ..
    } = &step.action
    else {
        bail!("`{}` runs no command", step.label);
    };
    let mut c = if *pinned_python {
        let found = python(cwd).map_err(|why| anyhow::anyhow!("`{}`: {why}", step.label))?;
        let mut c = Command::new(&found.program);
        if let Some(path) = &found.path {
            c.env("PATH", path);
        }
        c
    } else {
        Command::new(program)
    };
    c.args(args)
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (*k, v.as_str())));
    if let Some(dir) = target_dir(step, child_target) {
        c.env("CARGO_TARGET_DIR", dir);
    }
    Ok(c)
}

fn step_args(step: &Step) -> Result<&[String]> {
    match &step.action {
        Action::Cmd { args, .. } => Ok(args),
        Action::Task(_) => bail!("`{}` runs no command", step.label),
    }
}

/// The failed nextest step's own command, run on `id` alone. Its partition, its filterset and
/// its `--no-tests` go, and the one-test filterset takes their place: two `-E` are joined by OR.
pub(super) fn nextest_alone(
    step: &Step,
    id: &TestId,
    child_target: Option<&Path>,
) -> Result<Command> {
    let filter =
        gate_flakes::nextest_alone_filter(id).with_context(|| format!("{id}: no nextest test"))?;
    let mut args = Vec::new();
    let mut it = step_args(step)?.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--partition" | "-E" | "--filterset" | "--no-tests" => {
                it.next();
            }
            s if s.starts_with("--partition=")
                || s.starts_with("--filterset=")
                || s.starts_with("--no-tests=") => {}
            _ => args.push(a.clone()),
        }
    }
    args.extend(["-E".to_owned(), filter]);
    command(step, &args, child_target)
}

/// The failed vitest step's own program, folder and environment, run on `id` alone.
pub(super) fn vitest_alone(
    step: &Step,
    id: &TestId,
    child_target: Option<&Path>,
) -> Result<Command> {
    let args =
        gate_flakes::vitest_alone_args(id).with_context(|| format!("{id}: no vitest test"))?;
    command(step, &args, child_target)
}

/// The nextest step's own selection as a test list: the same profile, features, filterset and
/// partition, so it names every test the run should have run.
pub(super) fn nextest_list(step: &Step, child_target: Option<&Path>) -> Result<Command> {
    let mut args = Vec::new();
    let mut listed = false;
    let mut it = step_args(step)?.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "run" if !listed && args.last().is_some_and(|p: &String| p == "nextest") => {
                listed = true;
                args.push("list".to_owned());
            }
            "--no-fail-fast" => {}
            "--no-tests" => {
                it.next();
            }
            s if s.starts_with("--no-tests=") => {}
            _ => args.push(a.clone()),
        }
    }
    if !listed {
        bail!("`{}` is no nextest run", step.label);
    }
    args.extend(["--message-format".to_owned(), "json".to_owned()]);
    command(step, &args, child_target)
}

/// Every test a `cargo nextest list --message-format json` output says the run selects.
pub(super) fn listed_tests(stdout: &[u8]) -> Result<BTreeSet<TestId>> {
    let doc: serde_json::Value =
        serde_json::from_slice(stdout).context("the test list is not JSON")?;
    let suites = doc["rust-suites"]
        .as_object()
        .context("the test list has no `rust-suites`")?;
    let mut out = BTreeSet::new();
    for (key, suite) in suites {
        let binary = suite["binary-id"].as_str().unwrap_or(key);
        let Some(cases) = suite["testcases"].as_object() else {
            continue;
        };
        for (name, case) in cases {
            if case["filter-match"]["status"] == "matches" {
                out.insert(TestId::Nextest {
                    binary: binary.to_owned(),
                    test: name.clone(),
                });
            }
        }
    }
    Ok(out)
}

/// One step's report files, removed when the step ends, pass or fail.
pub(super) struct Reports {
    kind: Reported,
    dir: PathBuf,
    junit: PathBuf,
}

impl Reports {
    /// A fresh folder for `kind`'s reports in the checkout's build folder, or the temp dir.
    pub(super) fn open(root: &Path, kind: Reported) -> Result<Self> {
        static OPENED: AtomicU64 = AtomicU64::new(0);
        let base = gate_checkout::target_dir(root, std::env::var_os("CARGO_TARGET_DIR").as_deref())
            .unwrap_or_else(std::env::temp_dir);
        let n = OPENED.fetch_add(1, Ordering::Relaxed);
        // A folder of its own straight in `base`: a shared parent would be one step's to remove
        // while another step makes its folder inside it.
        let dir = base.join(format!("ci-job-reports-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let reports = Self {
            kind,
            dir,
            junit: nextest_junit(root),
        };
        if kind == Reported::Vitest {
            let reporter = reports.reporter();
            std::fs::write(&reporter, gate_flakes::VITEST_REPORTER)
                .with_context(|| format!("writing {}", reporter.display()))?;
        }
        Ok(reports)
    }

    fn reporter(&self) -> PathBuf {
        self.dir.join("gate-reporter.mjs")
    }

    fn vitest_files(&self, name: &str) -> (PathBuf, PathBuf) {
        let out = self.dir.join(format!("{name}.json"));
        let extra = out.with_extension("gate.json");
        (out, extra)
    }

    /// Makes `c` write the report called `name`, and clears what an earlier run left there,
    /// which would be read as this run's.
    pub(super) fn prepare(&self, c: &mut Command, name: &str) -> Result<()> {
        match self.kind {
            Reported::Nextest => remove_if_there(&self.junit),
            Reported::Vitest => {
                let (out, extra) = self.vitest_files(name);
                remove_if_there(&out)?;
                remove_if_there(&extra)?;
                c.args(gate_flakes::vitest_report_args(&out, &self.reporter()))
                    .env(gate_flakes::VITEST_REPORT_VAR, &extra);
                Ok(())
            }
        }
    }

    /// The report called `name` that the last prepared run wrote.
    pub(super) fn read(&self, name: &str) -> Result<Report> {
        match self.kind {
            Reported::Nextest => {
                let text = std::fs::read_to_string(&self.junit)
                    .with_context(|| format!("no JUnit report at {}", self.junit.display()))?;
                // A workspace test keeps no inner run, so no folder holds one.
                gate_flakes::read_junit(&text, &self.dir.join("no-inner-runs"))
            }
            Reported::Vitest => {
                let (out, extra) = self.vitest_files(name);
                gate_flakes::read_vitest_files(&out, &extra)
            }
        }
    }
}

impl Drop for Reports {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        if self.kind == Reported::Nextest {
            remove_junit(&self.junit);
        }
    }
}

/// Removes the JUnit report a nextest run in `root` wrote, and the folders it sits in that hold
/// nothing else, up to the checkout's `target`. Every nextest run in a step writes it, the ones
/// whose report nobody reads too.
pub(super) fn remove_nextest_junit(root: &Path) {
    remove_junit(&nextest_junit(root));
}

fn remove_junit(junit: &Path) {
    let _ = std::fs::remove_file(junit);
    // `<profile>`, then `nextest`, then `target`; `remove_dir` leaves a folder that holds anything.
    for dir in junit.ancestors().skip(1).take(3) {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

fn remove_if_there(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Whether the nextest run ran every test it selects. A run that stopped early (its global
/// timeout) leaves tests out of its report, and those never ran at all.
fn every_listed_test_ran(
    step: &Step,
    child_target: Option<&Path>,
    ran: &BTreeSet<TestId>,
    runner: &mut CommandRunner<'_>,
) -> std::result::Result<(), Vec<String>> {
    let fail = |why: String| vec![format!("`{}`: {why}; nothing is rerun", step.label)];
    let mut c = nextest_list(step, child_target).map_err(|e| fail(format!("{e:#}")))?;
    let out =
        (runner.output)(&mut c).map_err(|e| fail(format!("its test list did not start: {e}")))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = text.lines().rev().take(5).collect();
        return Err(fail(format!(
            "its test list exited with {}: {}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
        )));
    }
    let listed = listed_tests(&out.stdout).map_err(|e| fail(format!("{e:#}")))?;
    if listed != *ran {
        let names = |s: Vec<&TestId>| {
            s.iter()
                .take(5)
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return Err(fail(format!(
            "it selects {} test(s) and its report holds {} (not in the report: {}; not selected: {})",
            listed.len(),
            ran.len(),
            names(listed.difference(ran).collect()),
            names(ran.difference(&listed).collect()),
        )));
    }
    Ok(())
}

/// A failed reported step, read: the tests it passed only by their reruns, or every reason it
/// fails. `status` is how the step's run ended: its report counts only when the runner ended
/// with its own test-failure exit code. Each rerun is its own process with one test, run one
/// after another, and it and the test list build where the step did: in `child_target` when the
/// step has no build folder of its own.
pub(super) fn settle_timeouts(
    root: &Path,
    step: &Step,
    child_target: Option<&Path>,
    kind: Reported,
    status: ExitStatus,
    reports: &Reports,
    runner: &mut CommandRunner<'_>,
) -> std::result::Result<Vec<Rerun>, Vec<String>> {
    let expected = kind.tests_failed_code();
    if status.code() != Some(expected) {
        return Err(vec![format!(
            "`{}`: the runner ended with {status}, not with its test-failure exit code \
             {expected}; nothing is rerun",
            step.label
        )]);
    }
    let first = reports.read("first");
    let ran: BTreeSet<TestId> = first
        .as_ref()
        .map(|r| r.ran.iter().map(|(id, _)| id.clone()).collect())
        .unwrap_or_default();
    let units = gate_flakes::timeouts_alone(&step.label, false, first)?;
    if kind == Reported::Nextest {
        every_listed_test_ran(step, child_target, &ran, runner)?;
    }
    // vitest names files by absolute path; the summary and the receipt name them from the root.
    let prefix = format!("{}/", root.display());
    let shown = |s: String| s.replacen(&prefix, "", 1);
    for u in &units {
        println!(
            "ci-job: TIMEOUT, rerun alone {RERUNS}x: {}",
            shown(u.label())
        );
    }
    let mut n = 0;
    let judged = Judged {
        timeouts: units,
        real: Vec::new(),
    };
    let settled = gate_flakes::settle(judged, |unit, attempt| {
        n += 1;
        let name = format!("rerun-{n}");
        let mut c = match kind {
            Reported::Nextest => nextest_alone(step, &unit.first.id, child_target)?,
            Reported::Vitest => vitest_alone(step, &unit.first.id, child_target)?,
        };
        reports.prepare(&mut c, &name)?;
        let label = shown(unit.label());
        println!("ci-job: rerun {attempt} of {RERUNS} alone: {label}");
        let ok = (runner.status)(&mut c)
            .with_context(|| format!("failed to spawn the rerun of {label}"))?
            .success();
        let verdict = match reports.read(&name) {
            Ok(r) => gate_flakes::alone_passed(unit, ok, &r),
            Err(e) => Err(format!("its report cannot be read: {e:#}")),
        };
        println!(
            "ci-job: rerun {attempt} of {RERUNS} alone: {label}: {}",
            match &verdict {
                Ok(()) => "passed".to_owned(),
                Err(why) => format!("FAILED: {why}"),
            }
        );
        Ok(verdict)
    })
    .map_err(|e| vec![format!("{e:#}")])?;
    if !settled.failed.is_empty() {
        return Err(settled.failed.into_iter().map(shown).collect());
    }
    Ok(settled
        .flakes
        .iter()
        .map(|u| Rerun {
            suite: kind.suite().to_owned(),
            test: shown(u.label()),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Output;

    use super::super::{
        cmd, in_dir, independent, reported, run_job_steps, run_step, with_env, with_pinned_python,
    };
    use super::*;

    /// A lint Python step, run by the interpreter `python` finds.
    fn python_step() -> Step {
        with_pinned_python(cmd(Path::new("/ws"), "python3", &["-B", "suite_test.py"]))
    }

    #[test]
    fn a_pinned_python_step_runs_the_interpreter_found_with_its_folder_first_on_path() {
        let found = Pinned {
            program: PathBuf::from("/py/bin/python3.14"),
            path: Some("/py/bin:/usr/bin".into()),
        };
        let step = python_step();
        let Action::Cmd { args, .. } = &step.action else {
            unreachable!()
        };
        let c = command_with(&step, args, None, &|cwd| {
            assert_eq!(cwd, Path::new("/ws"));
            Ok(found.clone())
        })
        .unwrap();
        assert_eq!(c.get_program(), "/py/bin/python3.14");
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["-B", "suite_test.py"]);
        assert_eq!(c.get_current_dir(), Some(Path::new("/ws")));
        let path = c.get_envs().find(|(k, _)| *k == "PATH").map(|(_, v)| v);
        assert_eq!(path, Some(Some(std::ffi::OsStr::new("/py/bin:/usr/bin"))));
        // A PATH that already finds it first is left as the child inherits it.
        let c = command_with(&step, args, None, &|_| {
            Ok(Pinned {
                path: None,
                ..found.clone()
            })
        })
        .unwrap();
        assert_eq!(c.get_program(), "/py/bin/python3.14");
        assert!(c.get_envs().all(|(k, _)| k != "PATH"));
    }

    #[test]
    fn a_pinned_python_step_with_no_interpreter_fails_with_the_refusal() {
        let step = python_step();
        let Action::Cmd { args, .. } = &step.action else {
            unreachable!()
        };
        let err = command_with(&step, args, None, &|_| {
            Err("no CPython 3.14.10 found; install CPython 3.14.10".to_owned())
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("3.14.10"), "{err}");
        assert!(err.contains("python3 -B suite_test.py"), "{err}");
    }

    #[test]
    fn a_step_without_the_pin_never_looks_for_it() {
        let step = cmd(Path::new("/ws"), "cargo", &["check"]);
        let Action::Cmd { args, .. } = &step.action else {
            unreachable!()
        };
        let c = command_with(&step, args, None, &|_| panic!("looked for the pin")).unwrap();
        assert_eq!(c.get_program(), "cargo");
    }

    const BIN: &str = "hylla-ingest::reingest_parity";
    const TIMEOUT: &str = "test timeout";
    const FAILED: &str = "test failure with exit code 101";
    /// A test that panicked on an assertion in a task it spawned, then hung until nextest ended
    /// it: a `test timeout` whose captured stderr holds the panic.
    const HUNG_AFTER_PANIC: &str = "test timeout after a panic";
    const VITEST_PROBES: &str = include_str!("../../tests/fixtures/gate_flakes/vitest-probes.json");

    /// A JUnit report of tests in [`BIN`], in the shape nextest writes: each passed, or failed with
    /// its failure type.
    fn junit(cases: &[(&str, Option<&str>)]) -> String {
        let failures = cases.iter().filter(|(_, f)| f.is_some()).count();
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"nextest-run\" \
             tests=\"{}\" skipped=\"0\" failures=\"{failures}\" errors=\"0\" uuid=\"u\" \
             timestamp=\"2026-10-23T10:16:50.082-07:00\" time=\"1.0\">\n    <testsuite \
             name=\"{BIN}\" tests=\"{}\">\n",
            cases.len(),
            cases.len()
        );
        for (t, f) in cases {
            let at = "timestamp=\"2026-10-23T10:16:50.082-07:00\" time=\"0.008\"";
            out.push_str(&match f {
                None => format!("        <testcase name=\"{t}\" classname=\"{BIN}\" {at}/>\n"),
                // nextest writes a timeout with no text; what the test printed is its output.
                Some(TIMEOUT) => format!(
                    "        <testcase name=\"{t}\" classname=\"{BIN}\" {at}>\n            \
                     <failure type=\"test timeout\"/>\n            <system-out>running 1 \
                     test\n</system-out>\n            <system-err></system-err>\n        \
                     </testcase>\n"
                ),
                Some(HUNG_AFTER_PANIC) => format!(
                    "        <testcase name=\"{t}\" classname=\"{BIN}\" {at}>\n            \
                     <failure type=\"test timeout\"/>\n            <system-out>running 1 \
                     test\n</system-out>\n            <system-err>thread 'tokio-runtime-worker' \
                     panicked at src/lib.rs:1:1:\nassertion failed</system-err>\n        \
                     </testcase>\n"
                ),
                Some(kind) => format!(
                    "        <testcase name=\"{t}\" classname=\"{BIN}\" {at}>\n            \
                     <failure message=\"thread '{t}' panicked\" type=\"{kind}\">thread '{t}' \
                     panicked at src/lib.rs:1:1:\nassertion failed</failure>\n        </testcase>\n"
                ),
            });
        }
        out.push_str("    </testsuite>\n</testsuites>\n");
        out
    }

    /// A `cargo nextest list --message-format json` output that selects `tests` of [`BIN`], and
    /// one more it does not select.
    fn listing(tests: &[&str]) -> Vec<u8> {
        let mut cases = serde_json::Map::new();
        for t in tests {
            cases.insert(
                (*t).to_owned(),
                serde_json::json!({"ignored": false, "filter-match": {"status": "matches"}}),
            );
        }
        cases.insert(
            "in_another_partition".to_owned(),
            serde_json::json!({"ignored": false,
                "filter-match": {"status": "mismatch", "reason": "partition"}}),
        );
        serde_json::to_vec(&serde_json::json!({
            "test-count": tests.len(),
            "rust-suites": {BIN: {"binary-id": BIN, "status": "listed", "testcases": cases}},
        }))
        .unwrap()
    }

    fn vitest_probe(key: &str) -> String {
        let all: serde_json::Value = serde_json::from_str(VITEST_PROBES).unwrap();
        assert!(!all[key].is_null(), "no probe report {key}");
        all[key].to_string()
    }

    /// One planned run: the report it writes (with the gate's second report for vitest) and its
    /// exit code.
    struct Planned {
        report: String,
        extra: Option<String>,
        code: i32,
    }

    fn nextest(report: String, code: i32) -> Planned {
        Planned {
            report,
            extra: None,
            code,
        }
    }

    /// What one run was given.
    #[derive(Debug)]
    struct Ran {
        args: Vec<String>,
        cwd: Option<PathBuf>,
        env: Vec<(String, String)>,
    }

    fn ran(c: &Command) -> Ran {
        Ran {
            args: c
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
            cwd: c.get_current_dir().map(Path::to_path_buf),
            env: c
                .get_envs()
                .filter_map(|(k, v)| {
                    Some((
                        k.to_string_lossy().into_owned(),
                        v?.to_string_lossy().into_owned(),
                    ))
                })
                .collect(),
        }
    }

    /// Runs `step` with each status call writing the next planned report and exiting its code,
    /// and each output call answering `list`. Returns the step's result, every run, and every
    /// test list asked for.
    fn drive(
        root: &Path,
        step: &Step,
        plan: Vec<Planned>,
        list: &[u8],
    ) -> (Result<Vec<Rerun>>, Vec<Ran>, Vec<Ran>) {
        drive_with(root, plan, list, |runner| {
            run_step(root, step, None, runner)
        })
    }

    /// [`drive`] for any call that takes the runner: `go` gets it and its result comes back.
    fn drive_with<R>(
        root: &Path,
        plan: Vec<Planned>,
        list: &[u8],
        go: impl FnOnce(&mut CommandRunner<'_>) -> R,
    ) -> (R, Vec<Ran>, Vec<Ran>) {
        let junit = nextest_junit(root);
        let mut plan = plan.into_iter();
        let (mut runs, mut lists) = (Vec::new(), Vec::new());
        let mut status = |c: &mut Command| -> std::io::Result<ExitStatus> {
            let r = ran(c);
            let p = plan
                .next()
                .unwrap_or_else(|| panic!("a run nobody planned: {r:?}"));
            match &p.extra {
                // A step with no report writes none.
                None if p.report.is_empty() => {}
                None => {
                    std::fs::create_dir_all(junit.parent().unwrap()).unwrap();
                    std::fs::write(&junit, &p.report).unwrap();
                }
                Some(extra) => {
                    let out = r
                        .args
                        .iter()
                        .find_map(|a| a.strip_prefix("--outputFile.json="))
                        .expect("a vitest run names its JSON report");
                    std::fs::write(out, &p.report).unwrap();
                    let (_, second) = r
                        .env
                        .iter()
                        .find(|(k, _)| k == gate_flakes::VITEST_REPORT_VAR)
                        .expect("a vitest run names the gate's second report");
                    std::fs::write(second, extra).unwrap();
                }
            }
            runs.push(r);
            // A negative planned code is death by that signal.
            Ok(if p.code < 0 {
                ExitStatus::from_raw(-p.code)
            } else {
                ExitStatus::from_raw(p.code << 8)
            })
        };
        let mut output = |c: &mut Command| -> std::io::Result<Output> {
            lists.push(ran(c));
            Ok(Output {
                status: ExitStatus::from_raw(0),
                stdout: list.to_vec(),
                stderr: Vec::new(),
            })
        };
        let got = go(&mut CommandRunner {
            status: &mut status,
            output: &mut output,
        });
        assert!(plan.next().is_none(), "a planned run never ran");
        assert!(!junit.exists(), "the step left its JUnit report behind");
        assert!(
            !root.join("target").exists(),
            "the step left the folders of its JUnit report behind"
        );
        (got, runs, lists)
    }

    /// A workspace partition run, as `ci-job changed` plans it.
    fn nextest_step(root: &Path) -> Step {
        let step = cmd(
            root,
            "cargo",
            &[
                "nextest",
                "run",
                "--locked",
                "--all-features",
                "--workspace",
                "--exclude",
                "hylla-foundation",
                "--no-fail-fast",
                "--partition",
                "hash:2/3",
            ],
        );
        reported(independent(step), Reported::Nextest)
    }

    fn slow_alone() -> String {
        format!("binary_id(={BIN}) & test(=slow)")
    }

    /// A test that only timed out runs again alone twice, each time by itself in its own process
    /// with no partition; both pass, so the step passes and names it. The run's test list is
    /// read once, before any rerun.
    #[test]
    fn a_nextest_timeout_that_passes_alone_twice_passes_the_step() {
        let d = tempfile::tempdir().unwrap();
        let step = nextest_step(d.path());
        let first = junit(&[("slow", Some(TIMEOUT)), ("quick", None)]);
        let alone = || nextest(junit(&[("slow", None)]), 0);
        let (got, runs, lists) = drive(
            d.path(),
            &step,
            vec![nextest(first, 100), alone(), alone()],
            &listing(&["slow", "quick"]),
        );
        assert_eq!(
            got.unwrap(),
            [Rerun {
                suite: "nextest".to_owned(),
                test: format!("{BIN} slow"),
            }]
        );
        assert_eq!(runs.len(), 3, "{runs:?}");
        assert_eq!(lists.len(), 1, "{lists:?}");
        let list = &lists[0].args;
        assert_eq!(&list[..2], ["nextest", "list"], "{list:?}");
        assert!(
            list.windows(2).any(|w| w == ["--partition", "hash:2/3"]),
            "{list:?}"
        );
        assert!(list.ends_with(&["--message-format".to_owned(), "json".to_owned()]));
        assert!(!list.iter().any(|a| a == "--no-fail-fast"), "{list:?}");
        for rerun in &runs[1..] {
            let a = &rerun.args;
            assert_eq!(&a[..2], ["nextest", "run"], "{a:?}");
            assert!(!a.iter().any(|x| x.starts_with("--partition")), "{a:?}");
            assert_eq!(a.iter().filter(|x| *x == "-E").count(), 1, "{a:?}");
            assert!(a.ends_with(&["-E".to_owned(), slow_alone()]), "{a:?}");
            assert_eq!(rerun.cwd.as_deref(), Some(d.path()));
        }
    }

    /// A step with no build folder of its own runs in the one its job gives every child, and so
    /// do its test list and each rerun alone, nextest and vitest alike.
    #[test]
    fn the_test_list_and_every_rerun_build_in_the_jobs_child_folder() {
        let d = tempfile::tempdir().unwrap();
        let build = d.path().join("gate-build");
        let target = |r: &Ran| {
            r.env
                .iter()
                .find(|(k, _)| k == "CARGO_TARGET_DIR")
                .map(|(_, v)| PathBuf::from(v))
        };
        let step = nextest_step(d.path());
        let alone = || nextest(junit(&[("slow", None)]), 0);
        let (got, runs, lists) = drive_with(
            d.path(),
            vec![
                nextest(junit(&[("slow", Some(TIMEOUT)), ("quick", None)]), 100),
                alone(),
                alone(),
            ],
            &listing(&["slow", "quick"]),
            |runner| run_step(d.path(), &step, Some(&build), runner),
        );
        assert_eq!(got.unwrap().len(), 1);
        assert_eq!((runs.len(), lists.len()), (3, 1));
        for r in runs.iter().chain(&lists) {
            assert_eq!(target(r).as_deref(), Some(build.as_path()), "{r:?}");
        }
        let step = vitest_step(d.path());
        let planned = |key: &str, code| Planned {
            report: vitest_probe(key),
            extra: Some(vitest_probe(&format!("{key}-extra"))),
            code,
        };
        let (got, runs, _) = drive_with(
            d.path(),
            vec![
                planned("timeout-once-first", 1),
                planned("timeout-once-rerun", 0),
                planned("timeout-once-rerun", 0),
            ],
            b"",
            |runner| run_step(d.path(), &step, Some(&build), runner),
        );
        assert_eq!(got.unwrap().len(), 1);
        assert_eq!(runs.len(), 3);
        for r in &runs {
            assert_eq!(target(r).as_deref(), Some(build.as_path()), "{r:?}");
        }
    }

    /// The rerun drops the step's own filterset and `--no-tests`: two `-E` are joined by OR, so a
    /// kept one would run every test it selects beside the one rerun.
    #[test]
    fn a_rerun_replaces_the_steps_filterset_and_partition() {
        let d = tempfile::tempdir().unwrap();
        let step = cmd(
            d.path(),
            "cargo",
            &[
                "nextest",
                "run",
                "--profile",
                "gate",
                "--workspace",
                "-E",
                "package(=hylla-ingest)",
                "--no-tests=warn",
                "--no-tests",
                "fail",
                "--no-fail-fast",
                "--partition",
                "hash:1/3",
            ],
        );
        let id = TestId::Nextest {
            binary: BIN.to_owned(),
            test: "slow".to_owned(),
        };
        let a = ran(&nextest_alone(&step, &id, None).unwrap()).args;
        assert_eq!(
            a,
            [
                "nextest",
                "run",
                "--profile",
                "gate",
                "--workspace",
                "--no-fail-fast",
                "-E"
            ]
            .iter()
            .map(|s| (*s).to_owned())
            .chain([slow_alone()])
            .collect::<Vec<_>>()
        );
        let l = ran(&nextest_list(&step, None).unwrap()).args;
        assert_eq!(
            l,
            [
                "nextest",
                "list",
                "--profile",
                "gate",
                "--workspace",
                "-E",
                "package(=hylla-ingest)",
                "--partition",
                "hash:1/3",
                "--message-format",
                "json",
            ]
        );
    }

    /// A failure that is not a timeout is never rerun, and neither is a timeout beside one: the
    /// step fails on its first run, with today's first line.
    #[test]
    fn an_assertion_or_a_timeout_beside_one_is_never_rerun() {
        for first in [
            junit(&[("wrong", Some(FAILED))]),
            junit(&[("slow", Some(TIMEOUT)), ("wrong", Some(FAILED))]),
            junit(&[("wrong", Some(HUNG_AFTER_PANIC))]),
        ] {
            let d = tempfile::tempdir().unwrap();
            let step = nextest_step(d.path());
            let (got, runs, lists) = drive(
                d.path(),
                &step,
                vec![nextest(first, 100)],
                &listing(&["slow", "wrong"]),
            );
            let e = format!("{:#}", got.unwrap_err());
            assert!(
                e.starts_with(&format!("step failed: `{}` exited with", step.label)),
                "{e}"
            );
            assert!(e.contains("wrong"), "{e}");
            assert_eq!((runs.len(), lists.len()), (1, 0), "never rerun");
        }
    }

    /// One failed rerun fails the step, the first or the second; after a failed first rerun no
    /// second one runs.
    #[test]
    fn a_timeout_whose_rerun_fails_fails_the_step() {
        let alone = |ok: bool| {
            if ok {
                nextest(junit(&[("slow", None)]), 0)
            } else {
                nextest(junit(&[("slow", Some(TIMEOUT))]), 100)
            }
        };
        for (reruns, attempt) in [
            (vec![alone(true), alone(false)], 2),
            (vec![alone(false)], 1),
        ] {
            let d = tempfile::tempdir().unwrap();
            let step = nextest_step(d.path());
            let mut plan = vec![nextest(junit(&[("slow", Some(TIMEOUT))]), 100)];
            let planned = reruns.len();
            plan.extend(reruns);
            let (got, runs, _) = drive(d.path(), &step, plan, &listing(&["slow"]));
            let e = format!("{:#}", got.unwrap_err());
            assert!(
                e.contains(&format!("re-run {attempt} of 2 alone failed")),
                "{e}"
            );
            assert_eq!(runs.len(), 1 + planned);
        }
    }

    /// A run that selects more tests than its report holds stopped early, so the tests it left
    /// out never ran: the step fails and nothing is rerun.
    #[test]
    fn a_timeout_in_a_run_that_stopped_early_is_never_rerun() {
        let d = tempfile::tempdir().unwrap();
        let step = nextest_step(d.path());
        let first = junit(&[("slow", Some(TIMEOUT))]);
        let (got, runs, lists) = drive(
            d.path(),
            &step,
            vec![nextest(first, 100)],
            &listing(&["slow", "never_ran"]),
        );
        let e = format!("{:#}", got.unwrap_err());
        assert!(e.contains("nothing is rerun"), "{e}");
        assert!(e.contains("never_ran"), "{e}");
        assert_eq!((runs.len(), lists.len()), (1, 1));
    }

    fn vitest_step(root: &Path) -> Step {
        let dir = root.join("app");
        let step = cmd(
            root,
            dir.join("node_modules/.bin/vitest"),
            &["run", "--allowOnly=false"],
        );
        let step = with_env(step, "CI_JOB_RERUN_PROBE", "1");
        reported(independent(in_dir(step, dir)), Reported::Vitest)
    }

    /// A vitest test that timed out runs again alone twice, by its file and its anchored full
    /// name, from the step's folder and with its environment; both pass, so the step passes.
    #[test]
    fn a_vitest_timeout_that_passes_alone_twice_passes_the_step() {
        let d = tempfile::tempdir().unwrap();
        let step = vitest_step(d.path());
        let planned = |key: &str, code| Planned {
            report: vitest_probe(key),
            extra: Some(vitest_probe(&format!("{key}-extra"))),
            code,
        };
        let (got, runs, lists) = drive(
            d.path(),
            &step,
            vec![
                planned("timeout-once-first", 1),
                planned("timeout-once-rerun", 0),
                planned("timeout-once-rerun", 0),
            ],
            b"",
        );
        let test = "/checkout/probes/vitest/timeout-once.test.mjs > probe times out once";
        assert_eq!(
            got.unwrap(),
            [Rerun {
                suite: "vitest".to_owned(),
                test: test.to_owned(),
            }]
        );
        assert_eq!((runs.len(), lists.len()), (3, 0));
        assert_eq!(&runs[0].args[..2], ["run", "--allowOnly=false"]);
        assert!(runs[0].args.contains(&"--reporter=json".to_owned()));
        for r in &runs[1..] {
            assert_eq!(
                &r.args[..4],
                [
                    "run",
                    "--allowOnly=false",
                    "/checkout/probes/vitest/timeout-once.test.mjs",
                    "--testNamePattern=^probe times out once$",
                ]
            );
            assert_eq!(r.cwd.as_deref(), Some(d.path().join("app").as_path()));
            assert!(
                r.env
                    .contains(&("CI_JOB_RERUN_PROBE".to_owned(), "1".to_owned()))
            );
        }
    }

    /// A vitest test that failed on its own assertion is never rerun.
    #[test]
    fn a_vitest_assertion_is_never_rerun() {
        let d = tempfile::tempdir().unwrap();
        let step = vitest_step(d.path());
        let mut first: serde_json::Value =
            serde_json::from_str(&vitest_probe("timeout-once-first")).unwrap();
        first["testResults"][0]["assertionResults"][0]["failureMessages"] =
            serde_json::json!(["AssertionError: expected 1 to be 2"]);
        let (got, runs, _) = drive(
            d.path(),
            &step,
            vec![Planned {
                report: first.to_string(),
                extra: Some(vitest_probe("timeout-once-first-extra")),
                code: 1,
            }],
            b"",
        );
        let e = format!("{:#}", got.unwrap_err());
        assert!(e.contains("not a timeout: AssertionError"), "{e}");
        assert_eq!(runs.len(), 1);
    }

    /// A runner that wrote a whole timeout report and then died by a signal, or ended with any
    /// code but its own test-failure exit, crashed: the step fails as before, and nothing is
    /// rerun or listed.
    #[test]
    fn a_runner_that_crashed_after_a_timeout_report_is_never_rerun() {
        for code in [-9, -15, 1, 101] {
            let d = tempfile::tempdir().unwrap();
            let step = nextest_step(d.path());
            let (got, runs, lists) = drive(
                d.path(),
                &step,
                vec![nextest(junit(&[("slow", Some(TIMEOUT))]), code)],
                &listing(&["slow"]),
            );
            let e = format!("{:#}", got.unwrap_err());
            assert!(
                e.starts_with(&format!("step failed: `{}` exited with", step.label)),
                "{e}"
            );
            assert!(
                e.contains("not with its test-failure exit code 100; nothing is rerun"),
                "{code}: {e}"
            );
            assert_eq!((runs.len(), lists.len()), (1, 0), "{code}: never rerun");
        }
        for code in [-9, 2, 100] {
            let d = tempfile::tempdir().unwrap();
            let step = vitest_step(d.path());
            let (got, runs, lists) = drive(
                d.path(),
                &step,
                vec![Planned {
                    report: vitest_probe("timeout-once-first"),
                    extra: Some(vitest_probe("timeout-once-first-extra")),
                    code,
                }],
                b"",
            );
            let e = format!("{:#}", got.unwrap_err());
            assert!(
                e.contains("not with its test-failure exit code 1; nothing is rerun"),
                "{code}: {e}"
            );
            assert_eq!((runs.len(), lists.len()), (1, 0), "{code}: never rerun");
        }
    }

    /// A vitest test that failed on the runner's timeout and on a `waitFor` deadline, in either
    /// order, did not fail only by the runner's own clock: it is never rerun.
    #[test]
    fn a_vitest_timeout_beside_a_wait_deadline_is_never_rerun() {
        let runner = "Error: Test timed out in 1000ms.";
        let wait = "Error: Timed out in waitFor!";
        for messages in [[runner, wait], [wait, runner]] {
            let d = tempfile::tempdir().unwrap();
            let step = vitest_step(d.path());
            let mut first: serde_json::Value =
                serde_json::from_str(&vitest_probe("timeout-once-first")).unwrap();
            first["testResults"][0]["assertionResults"][0]["failureMessages"] =
                serde_json::json!(messages);
            let (got, runs, _) = drive(
                d.path(),
                &step,
                vec![Planned {
                    report: first.to_string(),
                    extra: Some(vitest_probe("timeout-once-first-extra")),
                    code: 1,
                }],
                b"",
            );
            let e = format!("{:#}", got.unwrap_err());
            assert!(
                e.contains("vitest wait, which is not the runner's own test timeout"),
                "{messages:?}: {e}"
            );
            assert_eq!(runs.len(), 1, "{messages:?}: never rerun");
        }
    }

    /// A step passed by its reruns hands its tests to the job: `run_job_steps` passes the job and
    /// puts each one in the list the summary, the ledger and the receipt read, beside a later
    /// step that passed on its own.
    #[test]
    fn a_job_hands_on_every_test_its_steps_passed_only_by_reruns() {
        let d = tempfile::tempdir().unwrap();
        let steps = [
            nextest_step(d.path()),
            independent(cmd(d.path(), "true", &[])),
        ];
        let alone = || nextest(junit(&[("slow", None)]), 0);
        let ((verdict, reruns), runs, _) = drive_with(
            d.path(),
            vec![
                nextest(junit(&[("slow", Some(TIMEOUT)), ("quick", None)]), 100),
                alone(),
                alone(),
                nextest(String::new(), 0),
            ],
            &listing(&["slow", "quick"]),
            |runner| {
                let mut reruns = Vec::new();
                let verdict = run_job_steps(
                    d.path(),
                    "test",
                    None,
                    None,
                    &steps,
                    runner,
                    &mut Vec::new(),
                    &mut reruns,
                );
                (verdict, reruns)
            },
        );
        if let super::super::Verdict::Fail(e) = &verdict {
            panic!("the job failed: {e}");
        }
        assert!(matches!(verdict, super::super::Verdict::Pass));
        assert_eq!(runs.len(), 4);
        assert_eq!(
            reruns,
            [Rerun {
                suite: "nextest".to_owned(),
                test: format!("{BIN} slow"),
            }]
        );
    }

    /// Steps that open and drop their report folders side by side never take each other's place
    /// away, and every folder goes when its step ends.
    #[test]
    fn report_folders_opened_side_by_side_all_open_and_all_go() {
        let d = tempfile::tempdir().unwrap();
        let build = d.path().join("build");
        std::fs::create_dir_all(d.path().join(".hylla")).unwrap();
        std::fs::write(
            d.path().join(".hylla/cargo-build.toml"),
            format!("[build]\ntarget-dir = {:?}\n", build.display().to_string()),
        )
        .unwrap();
        let root = d.path();
        let start = std::sync::Barrier::new(8);
        let failures: Vec<String> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        let mut failures = Vec::new();
                        for _ in 0..200 {
                            match Reports::open(root, Reported::Vitest) {
                                Ok(r) => {
                                    let dir = r.dir.clone();
                                    drop(r);
                                    if dir.exists() {
                                        failures.push(format!("{} stayed", dir.display()));
                                    }
                                }
                                Err(e) => failures.push(format!("{e:#}")),
                            }
                        }
                        failures
                    })
                })
                .collect();
            threads
                .into_iter()
                .flat_map(|t| t.join().unwrap())
                .collect()
        });
        assert!(
            failures.is_empty(),
            "{} failures, first: {:?}",
            failures.len(),
            failures.first()
        );
        // The caller's CARGO_TARGET_DIR outranks the checkout's config; only this test writes here.
        if std::env::var_os("CARGO_TARGET_DIR").is_none() {
            let left: Vec<_> = std::fs::read_dir(&build)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            assert!(left.is_empty(), "left behind: {left:?}");
        }
    }
}
