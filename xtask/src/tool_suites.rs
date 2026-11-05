//! `cargo xtask tool-suites`: every `.claude/tools` suite, under the pinned Python.
//!
//! The tools drive this Mac's lanes, simulators and scratch volume, so their suites run in the
//! local gate only; hosted CI runs the hook suites, which guard every session (DL-533 item 5).
//! The directory is the list: a suite added beside the others runs without anyone naming it.
//! Every suite runs even after one fails, so a red one cannot hide another's verdict.
//!
//! A suite that has a real tier behind a stand-in (DL-435) must RUN it here: this step sets
//! [`REQUIRE_VAR`], and such a suite fails where it would otherwise print SKIP. Every SKIP line any
//! suite still prints is named again at the end, so none reads as a pass. Before the suites, on
//! macOS, [`SHARED_APP`] brings main's shared desktop up to date for the pair suite's shared tier.

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::ci_job::{self, PYTHON};
use crate::gate_flakes;

pub const DIR: &str = ".claude/tools";

/// Tells a suite the gate selected it, so its real tier must run (`lanes_declare_test.py`).
pub const REQUIRE_VAR: &str = "XTASK_TOOL_SUITES_REQUIRE_REAL";
pub const PAIR_CLI_VAR: &str = "XTASK_PAIR_ORDER_CLI";

fn pair_cli_command(root: &Path, target: &Path) -> Command {
    let mut command = Command::new("cargo");
    command
        .args(["build", "--locked", "-p", "hylla-cli", "--bin", "hylla"])
        .current_dir(root)
        .env("CARGO_TARGET_DIR", target);
    command
}

fn build_pair_cli(root: &Path) -> Result<PathBuf> {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("tool-suites needs an absolute CARGO_TARGET_DIR for its CLI")?;
    let status = pair_cli_command(root, &target)
        .status()
        .context("building this checkout's CLI for tool-suites")?;
    if !status.success() {
        bail!("tool-suites CLI build failed: {status}");
    }
    let binary = target
        .join("debug")
        .join(format!("hylla{}", std::env::consts::EXE_SUFFIX));
    if !binary.is_file() {
        bail!(
            "tool-suites CLI build produced no binary at {}",
            binary.display()
        );
    }
    Ok(binary)
}

/// Brings `main`'s shared wdio desktop up to date before the suites run: `lanes_pair_test.py`'s
/// shared tier runs on it, and under [`REQUIRE_VAR`] fails where it is stale, so without this step
/// the tier would run only when someone happened to have built it. The verb builds only when main
/// moved or a product is missing, inside the gate's own run-queue budget.
pub const SHARED_APP: [&str; 5] = [
    "-B",
    ".claude/tools/lanes.py",
    "shared-app",
    "--base",
    "main",
];

/// Runs [`SHARED_APP`] in `root`; its failure names what it leaves without a desktop.
pub fn shared_app(root: &Path) -> Result<()> {
    println!("\n▶ python3 {}", SHARED_APP.join(" "));
    let status = Command::new("python3")
        .args(SHARED_APP)
        .current_dir(root)
        .status()
        .context("failed to spawn python3 for lanes.py shared-app")?;
    if !status.success() {
        bail!(
            "lanes.py shared-app ({status}): main's shared desktop is not current, so \
             lanes_pair_test's shared tier cannot run"
        );
    }
    Ok(())
}

/// Every `*_test.py` in [`DIR`], sorted. None found is an error: an empty or unreadable
/// directory must not pass as "every suite green".
pub fn suites(root: &Path) -> Result<Vec<PathBuf>> {
    let dir = root.join(DIR);
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
        let path = entry
            .with_context(|| format!("read {}", dir.display()))?
            .path();
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with("_test.py"))
        {
            out.push(path);
        }
    }
    if out.is_empty() {
        bail!("no *_test.py suites in {}", dir.display());
    }
    out.sort();
    Ok(out)
}

/// What a run of the suites found: each failed suite with its status, and every SKIP line with
/// the suite that printed it.
#[derive(Debug, Default)]
pub struct Report {
    pub failed: Vec<String>,
    pub skips: Vec<String>,
}

/// Where the gate's load-flake rule keeps a tool suite's re-runs: the run's ledger dir, and the
/// scratch root its evidence dirs go in (`gate-flakes`, DL-600).
#[derive(Clone, Debug)]
pub struct FlakeRun {
    pub run: PathBuf,
    pub keep_in: PathBuf,
}

/// Where a suite that reports its cases writes the report (`lanetest.run_cases`).
pub const SUITE_REPORT_VAR: &str = "XTASK_TOOL_SUITE_REPORT";

/// The ledger's name for this step.
pub const LEDGER_SUITE: &str = "tool-suites";

/// One run of `suite`, with `env` set: its exit, every SKIP line, and its report when asked for
/// one at `report`.
fn run_suite(
    root: &Path,
    suite: &Path,
    env: &[(&str, &str)],
    report: Option<&Path>,
    skips: &mut Vec<String>,
) -> Result<(std::process::ExitStatus, Option<serde_json::Value>)> {
    let rel = suite.strip_prefix(root).unwrap_or(suite);
    println!("\n▶ python3 -B {}", rel.display());
    let mut c = Command::new("python3");
    c.arg("-B")
        .arg(suite)
        .current_dir(root)
        .env(REQUIRE_VAR, "1")
        .envs(env.iter().copied())
        .stdout(Stdio::piped());
    if let Some(r) = report {
        // A report left by an earlier run would be read as this one's.
        match std::fs::remove_file(r) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("removing {}", r.display()));
            }
            _ => {}
        }
        c.env(SUITE_REPORT_VAR, r);
    } else {
        // A report path inherited from a caller would be written to as this run's.
        c.env_remove(SUITE_REPORT_VAR);
    }
    let mut child = c
        .spawn()
        .with_context(|| format!("failed to spawn python3 for {}", rel.display()))?;
    let out = child.stdout.take().context("the suite's stdout")?;
    for line in BufReader::new(out).lines() {
        let line = line.with_context(|| format!("read the output of {}", rel.display()))?;
        println!("{line}");
        if line.trim_start().starts_with("SKIP") {
            skips.push(format!("{}: {}", rel.display(), line.trim()));
        }
    }
    let status = child
        .wait()
        .with_context(|| format!("wait for {}", rel.display()))?;
    let read = report
        .filter(|r| r.exists())
        .map(|r| {
            std::fs::read_to_string(r)
                .with_context(|| format!("reading {}", r.display()))
                .and_then(|t| {
                    serde_json::from_str(&t).with_context(|| format!("parsing {}", r.display()))
                })
        })
        .transpose()?;
    Ok((status, read))
}

/// What a failed suite's report allows: its cases variable and the cases to re-run alone, or why
/// the failure is real. Fails closed: no report, a report not written to its end, a failure
/// outside any case, or any failed case that did not end on its typed deadline is real.
pub fn judge_suite(report: Option<&serde_json::Value>) -> Result<(String, Vec<String>), String> {
    let r = report.ok_or("it wrote no case report")?;
    if r["complete"] != serde_json::Value::Bool(true) {
        return Err("its case report was not written to its end".to_owned());
    }
    let outside: Vec<&str> = r["outside"]
        .as_array()
        .ok_or("its case report has no `outside` list")?
        .iter()
        .map(|o| o.as_str().unwrap_or("(not a string)"))
        .collect();
    if !outside.is_empty() {
        return Err(format!(
            "it failed outside any case: {}",
            outside.join("; ")
        ));
    }
    let var = r["cases_var"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("its case report names no cases variable")?;
    let mut timeouts = Vec::new();
    for c in r["cases"]
        .as_array()
        .ok_or("its case report has no cases")?
    {
        let name = c["case"].as_str().ok_or("a case with no name")?;
        match c["outcome"].as_str() {
            Some("passed") => {}
            Some("timeout") => timeouts.push(name.to_owned()),
            Some("failed") => return Err(format!("{name} failed, and not on its deadline")),
            other => return Err(format!("{name} ended {other:?}")),
        }
    }
    if timeouts.is_empty() {
        return Err("it failed, and its report names no failed case".to_owned());
    }
    Ok((var.to_owned(), timeouts))
}

/// Whether a re-run of `case` alone ran it alone and passed.
fn passed_alone(case: &str, ok: bool, report: Option<&serde_json::Value>) -> Result<(), String> {
    let r = report.ok_or("it wrote no case report")?;
    if r["complete"] != serde_json::Value::Bool(true)
        || r["outside"].as_array().is_none_or(|o| !o.is_empty())
    {
        return Err(format!("its report is not a clean whole run: {r}"));
    }
    let ran: Vec<(&str, &str)> = r["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            (
                c["case"].as_str().unwrap_or(""),
                c["outcome"].as_str().unwrap_or(""),
            )
        })
        .collect();
    if ran != [(case, "passed")] {
        return Err(format!(
            "the run did not hold exactly this case, passed: {ran:?}"
        ));
    }
    if !ok {
        return Err("it passed, but the suite exited non-zero".to_owned());
    }
    Ok(())
}

/// Runs each suite with `python3 -B` in `root`, [`REQUIRE_VAR`] set, its output passed through
/// as it comes and every line starting `SKIP` kept.
///
/// With `flakes`, the load-flake rule (DL-600): a suite that failed only on its typed
/// deadlines has each such case re-run alone, by name, [`gate_flakes::RERUNS`] times, and counts
/// only when every re-run passes; each such case goes in the run's ledger.
#[cfg(test)]
fn run_with(root: &Path, all: &[PathBuf], flakes: Option<&FlakeRun>) -> Result<Report> {
    run_with_cli(root, all, flakes, None)
}

fn run_with_cli(
    root: &Path,
    all: &[PathBuf],
    flakes: Option<&FlakeRun>,
    cli: Option<&Path>,
) -> Result<Report> {
    let mut report = Report::default();
    let work = flakes.map(|f| f.run.join(LEDGER_SUITE));
    if let Some(w) = &work {
        std::fs::create_dir_all(w).with_context(|| format!("creating {}", w.display()))?;
    }
    for suite in all {
        let rel = suite
            .strip_prefix(root)
            .unwrap_or(suite)
            .display()
            .to_string();
        // A suite that could not be run or judged is a failure of its own; the others still run,
        // so every failure is named before the step fails.
        if let Err(e) = one_suite(root, suite, &rel, flakes, work.as_deref(), cli, &mut report) {
            report.failed.push(format!("{rel}: {e:#}"));
        }
    }
    Ok(report)
}

/// One suite of [`run_with_cli`]: its run, and with `flakes` its typed deadlines re-run alone.
fn one_suite(
    root: &Path,
    suite: &Path,
    rel: &str,
    flakes: Option<&FlakeRun>,
    work: Option<&Path>,
    cli: Option<&Path>,
    report: &mut Report,
) -> Result<()> {
    let stem = suite
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let first = work.map(|w| w.join(format!("{stem}-first.json")));
    let cli_value = cli.map(|p| p.to_string_lossy().into_owned());
    let env: Vec<(&str, &str)> = cli_value
        .as_deref()
        .map(|p| vec![(PAIR_CLI_VAR, p)])
        .unwrap_or_default();
    let (status, read) = run_suite(root, suite, &env, first.as_deref(), &mut report.skips)?;
    if status.success() {
        return Ok(());
    }
    let failed_at = gate_flakes::load_now()?;
    let (Some(f), Some(w), Some(first)) = (flakes, work, &first) else {
        report.failed.push(format!("{rel} (failed: {status})"));
        return Ok(());
    };
    let (var, cases) = match judge_suite(read.as_ref()) {
        Ok(v) => v,
        Err(why) => {
            println!("tool-suites: REAL, never re-run: {rel}: {why}");
            report.failed.push(format!("{rel} ({status}): {why}"));
            return Ok(());
        }
    };
    let kept = kept_dir(root, f)?;
    // Evidence is copied only into the dir the gate named: a path anywhere else (a relative one
    // would be the checkout) is refused before any byte is written.
    if !kept.starts_with(&f.keep_in) || kept == f.keep_in {
        bail!(
            "the evidence dir {} is not inside {}",
            kept.display(),
            f.keep_in.display()
        );
    }
    std::fs::copy(first, kept.join(format!("{stem}-first.json")))
        .with_context(|| format!("keeping {}", first.display()))?;
    'cases: for case in cases {
        let mut loads = vec![format!("first failure {failed_at}")];
        println!(
            "tool-suites: TIMEOUT, re-run alone {}x: {rel} {case}",
            gate_flakes::RERUNS
        );
        for attempt in 1..=gate_flakes::RERUNS {
            let load = gate_flakes::load_now()?;
            loads.push(format!("re-run {attempt} {load}"));
            let out = w.join(format!("{stem}-{case}-rerun-{attempt}.json"));
            // A re-run prints the SKIP lines the first run already named.
            let mut retry_env = env.clone();
            retry_env.push((var.as_str(), case.as_str()));
            let (status, read) = run_suite(root, suite, &retry_env, Some(&out), &mut Vec::new())?;
            if out.exists() {
                std::fs::copy(&out, kept.join(out.file_name().unwrap_or_default()))
                    .with_context(|| format!("keeping {}", out.display()))?;
            }
            if let Err(why) = passed_alone(&case, status.success(), read.as_ref()) {
                report.failed.push(format!(
                    "{rel} {case}: timed out, then re-run {attempt} of {} alone failed \
                     ({status}): {why}",
                    gate_flakes::RERUNS
                ));
                continue 'cases;
            }
        }
        let flake = gate_flakes::Flake {
            suite: LEDGER_SUITE.to_owned(),
            id: format!("{rel} {case}"),
            kept: kept.display().to_string(),
            load: loads.join("; "),
        };
        gate_flakes::append_ledger(&f.run, &flake)?;
        println!(
            "GATE_FLAKE_CARD: tool-suites `{}` timed out under load ({}) and passed alone {} \
             times; first report kept in {}. It needs a card: make it fast and \
             deterministic, never a raised timeout (DL-600).",
            flake.id,
            flake.load,
            gate_flakes::RERUNS,
            kept.display()
        );
    }
    Ok(())
}

/// The evidence dir for this run's tool-suite flakes, named `hylla-evidence-*` so every sweep
/// keeps it.
fn kept_dir(root: &Path, f: &FlakeRun) -> Result<PathBuf> {
    let head = ci_job::git(root, &["rev-parse", "--short=12", "HEAD"])?
        .unwrap_or_else(|| "nohead".to_owned());
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let dir = f.keep_in.join(format!(
        "hylla-evidence-flake-{LEDGER_SUITE}-{head}-{secs}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

/// `cargo xtask tool-suites [--run <dir> --keep-in <dir>]`: the gate passes both, so a suite
/// that failed only on its typed deadlines is re-run case by case (DL-600); `cargo xtask ci`
/// passes neither, and a failure is a failure.
pub fn cli(root: &Path, args: &[String]) -> Result<()> {
    check_with(root, parse_cli(args)?.as_ref())
}

/// The flake run `args` name, or None when they name neither dir.
fn parse_cli(args: &[String]) -> Result<Option<FlakeRun>> {
    let mut it = args.iter();
    let (mut run, mut keep_in) = (None, None);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--run" => run = Some(PathBuf::from(it.next().context("--run needs a dir")?)),
            "--keep-in" => {
                keep_in = Some(PathBuf::from(it.next().context("--keep-in needs a dir")?));
            }
            other => bail!("tool-suites: unexpected argument '{other}'"),
        }
    }
    match (run, keep_in) {
        (Some(run), Some(keep_in)) => Ok(Some(FlakeRun { run, keep_in })),
        (None, None) => Ok(None),
        _ => bail!("tool-suites: --run and --keep-in go together"),
    }
}

pub fn check(root: &Path) -> Result<()> {
    check_with(root, None)
}

fn check_with(root: &Path, flakes: Option<&FlakeRun>) -> Result<()> {
    check_with_builder(root, flakes, build_pair_cli)
}

fn check_with_builder(
    root: &Path,
    flakes: Option<&FlakeRun>,
    build_cli: impl FnOnce(&Path) -> Result<PathBuf>,
) -> Result<()> {
    if !ci_job::probe(root, &PYTHON.probe) {
        bail!("python3 is not the pinned interpreter: {}", PYTHON.hint);
    }
    let all = suites(root)?;
    let cli = build_cli(root)?;
    // The lanes suites need macOS and skip elsewhere, and so does the desktop they would run on.
    let shared = if cfg!(target_os = "macos") {
        shared_app(root).err()
    } else {
        None
    };
    let mut report = run_with_cli(root, &all, flakes, Some(&cli))?;
    if !cfg!(target_os = "macos") {
        report
            .skips
            .push("SKIP the shared-app step: main's shared desktop needs macOS".to_owned());
    }
    if let Some(e) = shared {
        report.failed.push(format!("{e:#}"));
    }
    if !report.skips.is_empty() {
        println!(
            "\n{} SKIP line(s) in the tool suites — named; not a pass for these:\n  {}",
            report.skips.len(),
            report.skips.join("\n  ")
        );
    }
    if !report.failed.is_empty() {
        bail!(
            "{} of {} tool suites failed:\n  {}",
            report.failed.len(),
            all.len(),
            report.failed.join("\n  ")
        );
    }
    println!("{} tool suites green", all.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(crate::test_package_dir())
            .parent()
            .unwrap()
            .to_path_buf()
    }

    /// Positive control: the real directory holds the suites this step exists for.
    #[test]
    fn every_tool_suite_on_disk_is_found() {
        let found = suites(&root()).unwrap();
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        for want in ["reap_test.py", "lanes_test.py", "statusline_test.py"] {
            assert!(names.iter().any(|n| n == want), "{want}: {names:?}");
        }
        assert!(names.iter().all(|n| n.ends_with("_test.py")), "{names:?}");
        assert!(
            !names.iter().any(|n| n == "reap.py"),
            "a tool is not a suite"
        );
    }

    #[test]
    fn a_directory_with_no_suites_is_refused() {
        let dir = std::env::temp_dir().join(format!("tool-suites-empty-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(DIR)).unwrap();
        std::fs::write(dir.join(DIR).join("tool.py"), "").unwrap();
        let err = suites(&dir).unwrap_err().to_string();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.contains("no *_test.py suites"), "{err}");
    }

    #[test]
    fn a_missing_directory_is_refused() {
        let dir = std::env::temp_dir().join(format!("tool-suites-none-{}", std::process::id()));
        assert!(suites(&dir).is_err());
    }

    /// Suites written into a fresh root, each its body.
    fn fake_root(bodies: &[(&str, &str)]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        for (name, body) in bodies {
            std::fs::write(dir.path().join(DIR).join(name), body).unwrap();
        }
        let all = suites(dir.path()).unwrap();
        (dir, all)
    }

    #[test]
    fn cli_build_uses_this_checkout_locked_and_the_declared_target() {
        let checkout = Path::new("/fixture/checkout");
        let target = Path::new("/fixture/target");
        let command = pair_cli_command(checkout, target);
        assert_eq!(command.get_program(), "cargo");
        let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            ["build", "--locked", "-p", "hylla-cli", "--bin", "hylla"]
        );
        assert_eq!(command.get_current_dir(), Some(checkout));
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == "CARGO_TARGET_DIR" && value == Some(target.as_os_str()))
        );
    }

    #[test]
    fn suites_receive_the_selected_built_cli_path() {
        let (dir, all) = fake_root(&[(
            "cli_test.py",
            "import os, pathlib\np = pathlib.Path(os.environ['XTASK_PAIR_ORDER_CLI'])\nassert p.name == 'hylla-built-here'\nassert p.read_text() == 'this checkout'\n",
        )]);
        let binary = dir.path().join("hylla-built-here");
        std::fs::write(&binary, "this checkout").unwrap();
        let report = run_with_cli(dir.path(), &all, None, Some(&binary)).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }

    /// A suite with a real tier is told the gate requires it, and fails where it would skip.
    #[test]
    fn every_suite_is_told_its_real_tier_must_run() {
        let (dir, all) = fake_root(&[(
            "real_test.py",
            "import os, sys\n\
             if os.environ.get('XTASK_TOOL_SUITES_REQUIRE_REAL') != '1':\n\
             \x20   print('SKIP the real tier: not required')\n\
             \x20   sys.exit(0)\n\
             sys.exit(3)\n",
        )]);
        let report = run_with(dir.path(), &all, None).unwrap();
        assert_eq!(report.skips, Vec::<String>::new(), "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert!(
            report.failed[0].starts_with(".claude/tools/real_test.py"),
            "{report:?}"
        );
    }

    /// A root whose `lanes.py` records its argv in `argv.txt` and exits `code`.
    fn fake_lanes(code: i32) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(
            dir.path().join(DIR).join("lanes.py"),
            format!(
                "import sys\nopen('argv.txt', 'w').write(' '.join(sys.argv[1:]))\nsys.exit({code})\n"
            ),
        )
        .unwrap();
        dir
    }

    /// The shared-app step asks `lanes.py` for main's shared desktop, from the root.
    #[test]
    fn the_shared_app_step_asks_lanes_for_mains_desktop() {
        let dir = fake_lanes(0);
        shared_app(dir.path()).unwrap();
        let argv = std::fs::read_to_string(dir.path().join("argv.txt")).unwrap();
        assert_eq!(argv, "shared-app --base main");
    }

    /// A shared-app build that fails is a failure, naming the tier it leaves without a desktop.
    #[test]
    fn a_failed_shared_app_step_fails() {
        let dir = fake_lanes(4);
        let err = format!("{:#}", shared_app(dir.path()).unwrap_err());
        assert!(err.contains("lanes.py shared-app"), "{err}");
        assert!(err.contains("shared tier cannot run"), "{err}");
    }

    /// A suite body that writes `report` (JSON) to the gate's report path, as `lanetest.run_cases`
    /// does, when it runs as `case` (or as the whole suite when `case` is empty), then exits `code`.
    fn reporting_suite(plan: &[(&str, &str, i32)]) -> String {
        let mut body = String::from(
            "import json, os, sys\nonly = os.environ.get('PROBE_TEST_CASES', '')\n\
             out = os.environ.get('XTASK_TOOL_SUITE_REPORT')\nplan = {\n",
        );
        for (case, report, code) in plan {
            body.push_str(&format!("  {case:?}: ({report:?}, {code}),\n"));
        }
        body.push_str(
            "}\nreport, code = plan[only]\nif out and report:\n    open(out, 'w').write(report)\n\
             sys.exit(code)\n",
        );
        body
    }

    fn report(cases: &[(&str, &str)], outside: &[&str], complete: bool) -> String {
        serde_json::json!({
            "suite": "probe",
            "cases_var": "PROBE_TEST_CASES",
            "cases": cases.iter().map(|(c, o)| serde_json::json!({
                "case": c, "outcome": o, "detail": [format!("{c} said so")],
            })).collect::<Vec<_>>(),
            "outside": outside,
            "complete": complete,
        })
        .to_string()
    }

    fn flake_run(dir: &Path) -> FlakeRun {
        FlakeRun {
            run: dir.join("run"),
            keep_in: dir.join("keep"),
        }
    }

    /// A suite whose one failed case raised its typed deadline is re-run, that case alone by name,
    /// twice; both pass, so the suite counts and the flake is in the ledger.
    #[test]
    fn cli_path_reaches_initial_suite_and_each_timeout_rerun() {
        let first = report(&[("slow", "timeout")], &[], true);
        let alone = report(&[("slow", "passed")], &[], true);
        let body = format!(
            "import os\nassert os.environ['XTASK_PAIR_ORDER_CLI'].endswith('/built-hylla')\n{}",
            reporting_suite(&[("", &first, 1), ("slow", &alone, 0)])
        );
        let (dir, all) = fake_root(&[("probe_test.py", &body)]);
        let binary = dir.path().join("built-hylla");
        let flakes = flake_run(dir.path());
        let report = run_with_cli(dir.path(), &all, Some(&flakes), Some(&binary)).unwrap();
        assert!(report.failed.is_empty(), "{report:?}");
    }

    #[test]
    fn a_suite_timeout_that_passes_alone_twice_is_a_flake() {
        let first = report(&[("a", "passed"), ("slow", "timeout")], &[], true);
        let alone = report(&[("slow", "passed")], &[], true);
        let (dir, all) = fake_root(&[(
            "probe_test.py",
            &reporting_suite(&[("", &first, 1), ("slow", &alone, 0)]),
        )]);
        let flakes = flake_run(dir.path());
        let report = run_with(dir.path(), &all, Some(&flakes)).unwrap();
        assert!(report.failed.is_empty(), "{report:?}");
        let ledger = crate::gate_flakes::read_ledger(&flakes.run).unwrap();
        assert_eq!(
            ledger.iter().map(|f| f.label()).collect::<Vec<_>>(),
            ["tool-suites: .claude/tools/probe_test.py slow"]
        );
        assert!(
            ledger[0].load.starts_with("first failure load1 "),
            "{ledger:?}"
        );
        assert!(
            ledger[0].kept.contains("hylla-evidence-flake-tool-suites-"),
            "{ledger:?}"
        );
    }

    /// Fails closed: a wrong value beside the timeout, a failure outside any case, a report that
    /// is not complete or not written, and a re-run that fails or runs another case are all real,
    /// and none of the first four is ever re-run.
    #[test]
    fn a_suite_failure_that_is_not_only_typed_deadlines_is_real() {
        let alone = report(&[("slow", "passed")], &[], true);
        for (why, first) in [
            (
                "a wrong value",
                report(&[("bad", "failed"), ("slow", "timeout")], &[], true),
            ),
            (
                "outside any case",
                report(&[("slow", "timeout")], &["setup failed"], true),
            ),
            ("not complete", report(&[("slow", "timeout")], &[], false)),
            ("no report", String::new()),
            ("no failed case", report(&[("a", "passed")], &[], true)),
        ] {
            let (dir, all) = fake_root(&[(
                "probe_test.py",
                &reporting_suite(&[("", &first, 1), ("slow", &alone, 0)]),
            )]);
            let flakes = flake_run(dir.path());
            let got = run_with(dir.path(), &all, Some(&flakes)).unwrap();
            assert_eq!(got.failed.len(), 1, "{why}: {got:?}");
            assert!(
                crate::gate_flakes::read_ledger(&flakes.run)
                    .unwrap()
                    .is_empty(),
                "{why}"
            );
        }
        for (why, rerun, code) in [
            ("fails again", report(&[("slow", "timeout")], &[], true), 1),
            (
                "runs another case",
                report(&[("slow", "passed"), ("a", "passed")], &[], true),
                0,
            ),
            (
                "exits non-zero",
                report(&[("slow", "passed")], &[], true),
                1,
            ),
        ] {
            let first = report(&[("slow", "timeout")], &[], true);
            let (dir, all) = fake_root(&[(
                "probe_test.py",
                &reporting_suite(&[("", &first, 1), ("slow", &rerun, code)]),
            )]);
            let flakes = flake_run(dir.path());
            let got = run_with(dir.path(), &all, Some(&flakes)).unwrap();
            assert_eq!(got.failed.len(), 1, "{why}: {got:?}");
            assert!(got.failed[0].contains("alone failed"), "{why}: {got:?}");
        }
    }

    /// Without a flake run (as `cargo xtask ci` calls it), a failed suite is failed, re-run never.
    #[test]
    fn with_no_flake_run_a_timeout_is_a_failure() {
        let first = report(&[("slow", "timeout")], &[], true);
        let alone = report(&[("slow", "passed")], &[], true);
        let (dir, all) = fake_root(&[(
            "probe_test.py",
            &reporting_suite(&[("", &first, 1), ("slow", &alone, 0)]),
        )]);
        let failed = run_with(dir.path(), &all, None).unwrap().failed;
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].contains("exit status: 1"), "{failed:?}");
    }

    /// A suite that cannot be judged is a failure of its own, and every other suite still runs
    /// and is named before the step fails.
    #[test]
    fn a_suite_that_cannot_be_judged_does_not_hide_the_others() {
        let first = report(&[("slow", "timeout")], &[], true);
        let (dir, all) = fake_root(&[
            ("a_test.py", &reporting_suite(&[("", &first, 1)])),
            ("b_test.py", "import sys\nsys.exit(2)\n"),
        ]);
        let flakes = flake_run(dir.path());
        // a's report path cannot be cleared, so a cannot be judged.
        std::fs::create_dir_all(flakes.run.join(LEDGER_SUITE).join("a_test-first.json/x")).unwrap();
        let failed = run_with(dir.path(), &all, Some(&flakes)).unwrap().failed;
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert!(
            failed[0].starts_with(".claude/tools/a_test.py") && failed[0].contains("removing"),
            "{failed:?}"
        );
        assert!(
            failed[1].starts_with(".claude/tools/b_test.py"),
            "{failed:?}"
        );
    }

    /// A stale report that cannot be removed stops the run: it would be read as this run's.
    #[test]
    fn a_stale_report_that_cannot_be_removed_stops_the_run() {
        let (dir, all) = fake_root(&[("probe_test.py", "")]);
        let stuck = dir.path().join("report.json");
        std::fs::create_dir_all(stuck.join("inside")).unwrap();
        let err = run_suite(dir.path(), &all[0], &[], Some(&stuck), &mut Vec::new()).unwrap_err();
        assert!(format!("{err:#}").contains("removing"), "{err:#}");
    }

    /// A re-run counts only when its report is whole AND nothing failed outside its case.
    #[test]
    fn a_rerun_counts_only_from_a_whole_clean_report() {
        let doc = |cases: &[(&str, &str)], outside: &[&str], complete: bool| -> serde_json::Value {
            serde_json::from_str(&report(cases, outside, complete)).unwrap()
        };
        let one = [("slow", "passed")];
        assert!(passed_alone("slow", true, Some(&doc(&one, &[], true))).is_ok());
        for (why, r) in [
            ("not whole", doc(&one, &[], false)),
            ("failed outside", doc(&one, &["teardown failed"], true)),
        ] {
            assert!(passed_alone("slow", true, Some(&r)).is_err(), "{why}");
        }
        assert!(passed_alone("slow", true, None).is_err());
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The gate passes both dirs and gets the re-run; `ci` passes neither; anything else refuses.
    #[test]
    fn the_command_line_takes_both_dirs_or_neither() {
        let both = parse_cli(&args(&["--run", "r", "--keep-in", "k"]))
            .unwrap()
            .unwrap();
        assert_eq!(
            (both.run, both.keep_in),
            (PathBuf::from("r"), PathBuf::from("k"))
        );
        assert!(parse_cli(&[]).unwrap().is_none());
        for bad in [
            &["--run", "r"][..],
            &["--keep-in", "k"],
            &["--run"],
            &["--keep-in"],
            &["--other"],
        ] {
            assert!(parse_cli(&args(bad)).is_err(), "{bad:?}");
        }
        // The command refuses a bad line before it runs any suite.
        assert!(cli(&root(), &args(&["--other"])).is_err());
    }

    /// The whole step fails when one suite fails, and passes when every suite does, on the pinned
    /// interpreter; on any other it refuses before running one.
    #[test]
    fn the_step_fails_on_a_failed_suite_and_passes_on_green_ones() {
        let pinned = ci_job::probe(&root(), &PYTHON.probe);
        for (body, green) in [
            ("import sys\nsys.exit(0)\n", true),
            ("import sys\nsys.exit(1)\n", false),
        ] {
            let dir = fake_lanes(0);
            std::fs::write(dir.path().join(DIR).join("one_test.py"), body).unwrap();
            let got = check_with_builder(dir.path(), None, |build_root| {
                assert_eq!(build_root, dir.path());
                let binary = build_root.join("hylla-built-here");
                std::fs::write(&binary, "fixture build output")?;
                Ok(binary)
            });
            if !pinned {
                let err = format!("{:#}", got.unwrap_err());
                assert!(err.contains("not the pinned interpreter"), "{err}");
            } else if green {
                got.unwrap();
            } else {
                let err = format!("{:#}", got.unwrap_err());
                assert!(err.contains("1 of 1 tool suites failed"), "{err}");
            }
        }
    }

    #[test]
    fn failed_cli_build_stops_the_step_before_suites() {
        if !ci_job::probe(&root(), &PYTHON.probe) {
            return;
        }
        let dir = fake_lanes(0);
        let marker = dir.path().join("suite-ran");
        std::fs::write(
            dir.path().join(DIR).join("one_test.py"),
            format!(
                "from pathlib import Path\nPath({:?}).touch()\n",
                marker.to_string_lossy()
            ),
        )
        .unwrap();
        let error = check_with_builder(dir.path(), None, |_| bail!("fixture CLI build failure"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("fixture CLI build failure"), "{error}");
        assert!(
            !marker.exists(),
            "suite ran after failed prerequisite build"
        );
    }

    /// Every SKIP line is kept with the suite that printed it, and a skip alone fails nothing.
    #[test]
    fn every_skip_line_is_named_with_its_suite() {
        let (dir, all) = fake_root(&[
            (
                "a_test.py",
                "print('ran')\nprint('SKIP one: no tool here')\n",
            ),
            (
                "b_test.py",
                "print('  SKIP two: indented')\nprint('not a SKIP line')\n",
            ),
        ]);
        let report = run_with(dir.path(), &all, None).unwrap();
        assert_eq!(
            report.skips,
            [
                ".claude/tools/a_test.py: SKIP one: no tool here",
                ".claude/tools/b_test.py: SKIP two: indented",
            ],
            "{report:?}"
        );
        assert!(report.failed.is_empty(), "{report:?}");
    }
}
