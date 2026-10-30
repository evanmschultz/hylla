//! `cargo xtask perf-terminals --job <job> --out <result.json> [--spec <spec.json>]
//! [--counts 1,10,20] [--tools <dir>] [--python <exe>]`
//!
//! Measures a lane app as its terminal count grows. Run it through `lanes.py run <job> --`, which
//! queues it as a heavy run and gives it the lane's environment.
//!
//! 1. Launches the job's app through `lanes.py app <job> --wdio`, in the background, owned by this
//!    process: the app quits if this process dies.
//! 2. Installs counters in the app's page (`page.rs`), then measures a baseline window.
//! 3. Per declared count N: opens N workload terminals plus the idle controls with the app's own
//!    new-terminal key, waits, measures an idle window, types the declared workload into the N
//!    and measures a busy window until it finishes, then ends every terminal it opened.
//! 4. Ends what is left, closes its WebDriver session, runs `lanes.py release <job>`, and checks
//!    that every process it saw and the job's test dir are gone.
//! 5. Writes one JSON result (`result.rs`), checks it reads back, and fails if anything failed.
//!
//! SIGTERM or SIGINT stops the run where it waits (`stop.rs`): it still runs step 4, then writes
//! what it measured, marked `killed` with the signal, and exits non-zero.
//!
//! Each window reads every process the app runs, the WebKit helpers it is responsible for, its
//! terminal-sessions daemon and the daemon's shells (`procstat.rs`, `window.rs`).

mod page;
mod procstat;
pub mod result;
pub mod spec;
mod stop;
mod webdriver;
mod window;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use result::{
    AppInfo, CloseOutcome, FocusWatch, GoneCheck, Host, Measured, OpenedTerminal, PageCounters,
    RunResult, SCHEMA, Step, Window, WorkloadOutcome,
};
use spec::Spec;
use stop::Stop;
use webdriver::WebDriver;
use window::{Peak, Tracked};

/// The lane test dir's name before its job, as `reap.py` and `lanetest.py` mint it.
const TESTDIR_PREFIX: &str = "hylla-lanetest-";

struct Ctx {
    job: String,
    out: PathBuf,
    spec: Spec,
    tools: PathBuf,
    python: String,
    stop: Stop,
    os: &'static dyn Os,
}

/// What the run reads about processes from the kernel. It is the seam where a test sees which
/// pid each read touches, since the run must read nothing but the responsible pid of a process
/// that is not the lane app's.
trait Os: Sync {
    fn all_pids(&self) -> Result<Vec<u32>, String>;
    fn responsible(&self, pid: u32) -> Result<u32, String>;
    fn path(&self, pid: u32) -> Result<String, String>;
    fn children(&self, pid: u32) -> Result<Vec<u32>, String>;
    fn read(&self, pid: u32, threads: bool) -> Result<procstat::Counters, String>;
}

/// The kernel itself, through `procstat`.
struct Kernel;

impl Os for Kernel {
    fn all_pids(&self) -> Result<Vec<u32>, String> {
        procstat::all_pids()
    }
    fn responsible(&self, pid: u32) -> Result<u32, String> {
        procstat::responsible(pid)
    }
    fn path(&self, pid: u32) -> Result<String, String> {
        procstat::path(pid)
    }
    fn children(&self, pid: u32) -> Result<Vec<u32>, String> {
        procstat::children(pid)
    }
    fn read(&self, pid: u32, threads: bool) -> Result<procstat::Counters, String> {
        procstat::read(pid, threads)
    }
}

/// What the run has started and not yet ended; cleanup reads it whatever failed.
#[derive(Default)]
struct Live {
    launched: bool,
    wd: Option<WebDriver>,
    app_pid: Option<u32>,
    app_dir: Option<PathBuf>,
    test_dir: Option<PathBuf>,
    counters: Option<PageCounters>,
    /// Terminals the run opened and has not ended, with their shells.
    open: Vec<OpenedTerminal>,
    /// Shell pid to terminal, for every terminal the app has shown the run.
    terminals: BTreeMap<u32, u32>,
    /// Every process a window followed, for the check that cleanup ended it.
    seen: BTreeMap<u32, (String, String)>,
    focus: Option<(String, f64, Child)>,
}

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    run_with(&parse(root, args, Stop::install()?)?)
}

fn run_with(ctx: &Ctx) -> Result<()> {
    let scratch = scratch_root(ctx)?;
    let test_dir = scratch.join(format!("{TESTDIR_PREFIX}{}", ctx.job));
    refuse_in_use(&test_dir, &ctx.job)?;
    let started = Instant::now();
    let mut res = RunResult {
        schema: SCHEMA.into(),
        job: ctx.job.clone(),
        started_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        elapsed_ms: 0,
        host: Host {
            os: std::env::consts::OS.into(),
            cores: thread::available_parallelism()
                .map(|n| n.get() as u32)
                .map_err(|e| format!("available_parallelism: {e}"))
                .into(),
        },
        spec: ctx.spec.clone(),
        app: None,
        page_counters: None,
        baseline: None,
        steps: Vec::new(),
        focus: Vec::new(),
        cleanup: result::Cleanup::default(),
        killed: None,
        errors: Vec::new(),
    };
    let mut live = Live {
        test_dir: Some(test_dir),
        ..Default::default()
    };
    if let Err(e) = collect(ctx, &mut res, &mut live) {
        res.errors.push(format!("{e:#}"));
    }
    cleanup(ctx, &mut res, &mut live);
    mark_stopped(&mut res, &ctx.stop);
    res.elapsed_ms = started.elapsed().as_millis() as u64;
    finish(&ctx.out, &res)
}

/// Refuses a job whose test dir exists: its app or data may be someone's, and the run owns its
/// app from launch to release.
fn refuse_in_use(test_dir: &Path, job: &str) -> Result<()> {
    if test_dir.exists() {
        bail!(
            "{} already exists: a lane app or its data for {job} may be in use. The run owns its \
             app from launch to release, so it starts only on a released job: `lanes.py release \
             {job}` first",
            test_dir.display(),
        );
    }
    Ok(())
}

/// Marks a run a signal stopped, after its cleanup, so the result says it is partial.
fn mark_stopped(res: &mut RunResult, stop: &Stop) {
    if let Some(sig) = stop.caught() {
        res.errors.push(format!(
            "killed by {sig}: the run stopped early, cleaned up, and holds only what it measured \
             before"
        ));
        res.killed = Some(sig);
    }
}

/// Writes the result, proves it reads back, and fails the run when it records any error.
fn finish(out: &Path, res: &RunResult) -> Result<()> {
    let text = serde_json::to_string_pretty(res)?;
    std::fs::write(out, &text).with_context(|| format!("writing {}", out.display()))?;
    result::check(&std::fs::read_to_string(out)?)
        .with_context(|| format!("{} does not read back", out.display()))?;
    println!("perf-terminals: wrote {}", out.display());
    for line in summary(res) {
        println!("{line}");
    }
    if !res.errors.is_empty() {
        bail!(
            "perf-terminals: {} error(s), recorded in {}:\n  {}",
            res.errors.len(),
            out.display(),
            res.errors.join("\n  ")
        );
    }
    Ok(())
}

fn parse(root: &Path, args: &[String], stop: Stop) -> Result<Ctx> {
    let usage = "usage: cargo xtask perf-terminals --job <job> --out <result.json> \
                 [--spec <spec.json>] [--counts 1,10,20] [--tools <dir>] [--python <exe>]";
    let mut job = None;
    let mut out = None;
    let mut spec_path = None;
    let mut counts = None;
    let mut tools = root.join(".claude").join("tools");
    let mut python = "python3".to_owned();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| anyhow!("{flag} takes a value\n{usage}"))
        };
        match flag.as_str() {
            "--job" => job = Some(value()?),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--spec" => spec_path = Some(PathBuf::from(value()?)),
            "--counts" => counts = Some(value()?),
            "--tools" => tools = PathBuf::from(value()?),
            "--python" => python = value()?,
            other => bail!("unknown argument {other:?}\n{usage}"),
        }
    }
    let job = job.ok_or_else(|| anyhow!("--job is required\n{usage}"))?;
    if job.is_empty()
        || !job
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        bail!("--job {job:?} is not a lane job name ([a-z0-9-])");
    }
    let out = out.ok_or_else(|| anyhow!("--out is required\n{usage}"))?;
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        bail!("--out {}: its folder does not exist", out.display());
    }
    let mut spec: Spec = match &spec_path {
        Some(p) => serde_json::from_str(
            &std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?,
        )
        .with_context(|| format!("{} is not a perf-terminals spec", p.display()))?,
        None => Spec::default(),
    };
    if let Some(c) = counts {
        spec.counts = c
            .split(',')
            .map(|n| n.trim().parse::<u32>())
            .collect::<Result<_, _>>()
            .with_context(|| format!("--counts {c:?} is not a list of whole numbers"))?;
    }
    spec.validate()?;
    if !tools.join("lanes.py").is_file() {
        bail!(
            "{} holds no lanes.py: name the tools folder with --tools",
            tools.display()
        );
    }
    Ok(Ctx {
        job,
        out,
        spec,
        tools,
        python,
        stop,
        os: &Kernel,
    })
}

fn tool(ctx: &Ctx, script: &str) -> Command {
    let mut c = Command::new(&ctx.python);
    c.arg("-B").arg(ctx.tools.join(script));
    c
}

fn scratch_root(ctx: &Ctx) -> Result<PathBuf> {
    let out = tool(ctx, "reap.py")
        .arg("root")
        .output()
        .context("running reap.py root")?;
    if !out.status.success() {
        bail!(
            "reap.py root refused ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let root = String::from_utf8(out.stdout).context("reap.py root printed non-UTF-8")?;
    Ok(PathBuf::from(root.trim()))
}

/// Runs `cmd` to its end within `limit`, its stdout and stderr gathered as lines. Over the
/// limit, or once `stop` records a signal, the child is killed by its own handle and the run
/// fails loud. Cleanup passes no `stop`: it must finish whatever stopped the run.
fn run_bounded(
    mut cmd: Command,
    limit: Duration,
    what: &str,
    stop: Option<&Stop>,
) -> Result<(i32, Vec<String>)> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {what}"))?;
    let (out, err) = drain(&mut child);
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        let stopped = stop.and_then(Stop::caught);
        if Instant::now() > deadline || stopped.is_some() {
            // A child that exited meanwhile leaves nothing to kill; the bound still failed.
            let _ = child.kill();
            let _ = child.wait();
            match stopped {
                Some(sig) => bail!("{what} was ended: the run was stopped by {sig}"),
                None => bail!(
                    "{what} ran past its {:.1} s bound and was ended",
                    limit.as_secs_f64()
                ),
            }
        }
        thread::sleep(Duration::from_millis(200));
    };
    let mut lines = out.join().unwrap_or_default();
    lines.extend(err.join().unwrap_or_default());
    Ok((status.code().unwrap_or(-1), lines))
}

type Lines = thread::JoinHandle<Vec<String>>;

fn drain(child: &mut Child) -> (Lines, Lines) {
    fn reader(r: Option<impl Read + Send + 'static>) -> Lines {
        thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = r {
                // A read error leaves what was read; the exit code still speaks.
                let _ = r.read_to_string(&mut s);
            }
            s.lines().map(str::to_owned).collect()
        })
    }
    (reader(child.stdout.take()), reader(child.stderr.take()))
}

/// The pid, WebDriver address and data dir `lanes.py app` printed.
fn launched(lines: &[String]) -> Result<(u32, String, PathBuf)> {
    let pid = lines
        .iter()
        .find_map(|l| l.strip_prefix("launched pid "))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|p| p.parse().ok())
        .ok_or_else(|| {
            anyhow!(
                "lanes.py app printed no `launched pid`:\n{}",
                lines.join("\n")
            )
        })?;
    let wd = lines
        .iter()
        .find_map(|l| l.strip_prefix("WebDriver: "))
        .map(|s| s.trim().to_owned())
        .ok_or_else(|| {
            anyhow!(
                "lanes.py app printed no WebDriver address:\n{}",
                lines.join("\n")
            )
        })?;
    let data = lines
        .iter()
        .find_map(|l| l.split("HYLLA_DATA_DIR=").nth(1))
        .and_then(|rest| rest.split(';').next())
        .map(|s| PathBuf::from(s.trim()))
        .ok_or_else(|| {
            anyhow!(
                "lanes.py app printed no HYLLA_DATA_DIR:\n{}",
                lines.join("\n")
            )
        })?;
    Ok((pid, wd, data))
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

fn collect(ctx: &Ctx, res: &mut RunResult, live: &mut Live) -> Result<()> {
    let spec = &ctx.spec;
    let t0 = Instant::now();
    let mut app = tool(ctx, "lanes.py");
    app.args([
        "app",
        &ctx.job,
        "--wdio",
        "--backend",
        &spec.backend,
        "--owner-pid",
    ])
    .arg(std::process::id().to_string());
    live.launched = true;
    let (code, lines) = run_bounded(
        app,
        secs(spec.launch_timeout_seconds),
        "lanes.py app",
        Some(&ctx.stop),
    )?;
    let launch_ms = t0.elapsed().as_millis() as u64;
    if let Ok((pid, _, _)) = launched(&lines) {
        live.app_pid = Some(pid);
    }
    if code != 0 {
        bail!("lanes.py app exited {code}:\n{}", lines.join("\n"));
    }
    let (pid, url, data) = launched(&lines)?;
    if let Some(dir) = data.parent() {
        live.test_dir = Some(dir.to_owned());
    }
    let exe = procstat::path(pid).map_err(|e| anyhow!("the launched app: {e}"))?;
    live.app_dir = Path::new(&exe).parent().map(Path::to_owned);
    let wd = WebDriver::open(&url, secs(spec.request_timeout_seconds))?;
    live.wd = Some(wd);
    main_window(wd_of(live)?, secs(spec.open_timeout_seconds), &ctx.stop)?;
    let counters = page::counters(&wd_of(live)?.run(
        page::INSTALL,
        &[json!({"longFrameMs": spec.long_frame_ms, "mutations": spec.observe_mutations})],
    )?)?;
    res.page_counters = Some(counters.clone());
    live.counters = Some(counters);
    let preexisting = sessions(wd_of(live)?)?;
    for (id, shell) in &preexisting {
        live.terminals.insert(*shell, *id);
    }
    res.app = Some(AppInfo {
        pid,
        executable: exe,
        webdriver: url,
        launch_output: lines,
        launch_elapsed_ms: launch_ms,
        preexisting_terminals: preexisting.iter().map(|(id, _)| *id).collect(),
    });
    let (baseline, _) = measure(ctx, live, "baseline", Mode::Idle(spec.baseline_seconds))?;
    res.baseline = Some(baseline);
    for &n in &spec.counts {
        ctx.stop.check()?;
        let label = format!("{n} terminals");
        if spec.focus_watch {
            let seconds = focus_seconds(spec);
            let child = tool(ctx, "lanes.py")
                .args(["focus-check", &ctx.job, "--seconds"])
                .arg(format!("{seconds:.0}"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context("starting lanes.py focus-check")?;
            live.focus = Some((label.clone(), seconds, child));
        }
        let step = run_step(ctx, live, n);
        if let Some(watch) = end_focus(live, false) {
            res.focus.push(watch);
        }
        let step = step?;
        res.steps.push(step);
    }
    Ok(())
}

/// How long a step's focus watch runs: the step's declared windows, plus the allowance for
/// opening its terminals.
fn focus_seconds(spec: &Spec) -> f64 {
    spec.focus_open_allowance_seconds
        + spec.settle_seconds
        + spec.idle_seconds
        + spec.workload.least_seconds()
}

fn wd_of(live: &Live) -> Result<&WebDriver> {
    live.wd
        .as_ref()
        .ok_or_else(|| anyhow!("no WebDriver session"))
}

/// Whether `url` is the app's main page: its root, served bare or as `index.html`.
fn is_main_page(url: &str) -> bool {
    let path = url
        .split_once("://")
        .map(|(_, rest)| rest.split_once('/').map_or("", |(_, p)| p))
        .unwrap_or("/");
    let path = path.split(['?', '#']).next().unwrap_or("");
    path.is_empty() || path == "index.html"
}

/// Makes the app's main window, the one on `/`, the one the session drives.
fn main_window(wd: &WebDriver, limit: Duration, stop: &Stop) -> Result<()> {
    let deadline = Instant::now() + limit;
    loop {
        for h in wd.window_handles()? {
            wd.switch_to(&h)?;
            if !is_main_page(&wd.url()?) {
                continue;
            }
            let bridge = wd.run(
                "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
                &[],
            )?;
            if bridge == json!(true) {
                return Ok(());
            }
        }
        if Instant::now() > deadline {
            bail!(
                "no window shows the app's main page with its IPC bridge within {} s",
                limit.as_secs()
            );
        }
        stop.sleep(Duration::from_millis(250))?;
    }
}

/// Calls a desktop command as the run's own, so the page counts it apart.
fn invoke(
    wd: &WebDriver,
    cmd: &str,
    args: Value,
    raw: Option<&str>,
    headers: Value,
) -> Result<Value> {
    let reply = wd.run_async(
        page::INVOKE,
        &[
            json!(cmd),
            args,
            raw.map_or(Value::Null, |r| json!(r)),
            headers,
        ],
    )?;
    if let Some(ok) = reply.get("ok") {
        return Ok(ok.clone());
    }
    bail!(
        "{cmd} refused: {}",
        reply
            .get("err")
            .map_or_else(|| reply.to_string(), Value::to_string)
    )
}

/// `(terminal id, shell pid)` for every terminal the app's terminal service lists.
fn sessions(wd: &WebDriver) -> Result<Vec<(u32, u32)>> {
    let list = invoke(wd, "pty_sessions", json!({}), None, json!({}))?;
    let rows = list
        .as_array()
        .ok_or_else(|| anyhow!("pty_sessions answered {list}, not a list"))?;
    rows.iter()
        .map(|r| {
            let id = r.get("id").and_then(Value::as_u64);
            let shell = r.get("shellPid").and_then(Value::as_u64);
            match (id, shell) {
                (Some(id), Some(shell)) => Ok((id as u32, shell as u32)),
                _ => Err(anyhow!("a pty_sessions row lacks id or shellPid: {r}")),
            }
        })
        .collect()
}

fn run_step(ctx: &Ctx, live: &mut Live, n: u32) -> Result<Step> {
    let spec = &ctx.spec;
    let label = format!("{n} terminals");
    let total = n + spec.idle_controls;
    let page_start = wd_of(live)?.run(page::RESET, &[json!(false)])?;
    let opening = Instant::now();
    let mut opened = Vec::new();
    for i in 0..total {
        let t = open_terminal(ctx, live, i < n)?;
        opened.push(t.clone());
        live.open.push(t);
    }
    let open_elapsed = opening.elapsed();
    let open_page = span_reading(ctx, live, &page_start, open_elapsed)?;
    ctx.stop.sleep(secs(spec.settle_seconds))?;
    let mut step = Step {
        terminals: n,
        idle_controls: spec.idle_controls,
        opened: opened.clone(),
        open_elapsed_ms: open_elapsed.as_millis() as u64,
        open_page: Some(open_page),
        idle: None,
        busy: None,
        workload: None,
        close: None,
        close_page: None,
    };
    let (idle, _) = measure(
        ctx,
        live,
        &format!("{label}: idle"),
        Mode::Idle(spec.idle_seconds),
    )?;
    step.idle = Some(idle);
    let workers: Vec<OpenedTerminal> = opened.iter().filter(|t| t.workload).cloned().collect();
    let (busy, outcome) = measure(ctx, live, &format!("{label}: busy"), Mode::Busy(&workers))?;
    step.busy = Some(busy);
    step.workload = outcome;
    let page_start = wd_of(live)?.run(page::RESET, &[json!(false)])?;
    let closing = Instant::now();
    let close = close_terminals(ctx, live, &opened);
    step.close_page = Some(span_reading(ctx, live, &page_start, closing.elapsed())?);
    step.close = Some(close?);
    Ok(step)
}

/// What the page counted from `start`, a reset's reply, until now: the counters over opening or
/// closing a step's terminals, which no measured window covers. Frames are not counted there.
fn span_reading(
    ctx: &Ctx,
    live: &Live,
    start: &Value,
    elapsed: Duration,
) -> Result<result::PageReading> {
    let end = wd_of(live)?.run(page::READ, &[])?;
    let counters = live
        .counters
        .as_ref()
        .ok_or_else(|| anyhow!("the page's counters were never installed"))?;
    Ok(page::reading(&page::Inputs {
        counters,
        start,
        end: &end,
        seconds: elapsed.as_secs_f64(),
        own_expected: 0,
        driver_prefixes: &ctx.spec.driver_command_prefixes,
    }))
}

fn open_terminal(ctx: &Ctx, live: &mut Live, workload: bool) -> Result<OpenedTerminal> {
    let spec = &ctx.spec;
    let wd = wd_of(live)?;
    let before: BTreeSet<u32> = sessions(wd)?.into_iter().map(|(id, _)| id).collect();
    let t0 = Instant::now();
    let sent = wd.run(page::KEY, &[serde_json::to_value(&spec.open_key)?])?;
    let deadline = t0 + secs(spec.open_timeout_seconds);
    loop {
        if let Some((id, shell)) = new_terminal(&before, &sessions(wd)?)? {
            let t = OpenedTerminal {
                id,
                shell_pid: shell,
                workload,
                open_ms: t0.elapsed().as_millis() as u64,
            };
            live.terminals.insert(shell, id);
            return Ok(t);
        }
        if Instant::now() > deadline {
            bail!(
                "the declared open_key {:?} opened no terminal within {} s (the page said {sent}): \
                 declare the key the app's tab.new shortcut is bound to",
                spec.open_key,
                spec.open_timeout_seconds
            );
        }
        ctx.stop.sleep(Duration::from_millis(100))?;
    }
}

/// The one terminal in `now` that was not in `before` and has its shell, once there is one. Two
/// or more would mean something else opened a terminal meanwhile, and the run could not tell
/// which is its own.
fn new_terminal(before: &BTreeSet<u32>, now: &[(u32, u32)]) -> Result<Option<(u32, u32)>> {
    let fresh: Vec<(u32, u32)> = now
        .iter()
        .copied()
        .filter(|(id, shell)| !before.contains(id) && *shell > 0)
        .collect();
    match fresh.as_slice() {
        [one] => Ok(Some(*one)),
        [] => Ok(None),
        many => bail!(
            "one new-terminal key opened {} terminals ({many:?}): the run cannot tell its own",
            many.len()
        ),
    }
}

fn close_terminals(ctx: &Ctx, live: &mut Live, opened: &[OpenedTerminal]) -> Result<CloseOutcome> {
    let t0 = Instant::now();
    let mut ended = Vec::new();
    let mut errors = Vec::new();
    {
        let wd = wd_of(live)?;
        for t in opened {
            match invoke(wd, "pty_end", json!({"id": t.id}), None, json!({})) {
                Ok(_) => ended.push(t.id),
                Err(e) => errors.push(format!("terminal {}: {e:#}", t.id)),
            }
        }
    }
    live.open.retain(|t| !ended.contains(&t.id));
    let shells: Vec<u32> = opened.iter().map(|t| t.shell_pid).collect();
    let still = wait_gone(&shells, secs(ctx.spec.close_timeout_seconds));
    closed_clean(CloseOutcome {
        elapsed_ms: t0.elapsed().as_millis() as u64,
        ended,
        errors,
        shells_still_running: still,
    })
}

/// A close that failed to end a terminal, or left a shell running, fails the step.
fn closed_clean(outcome: CloseOutcome) -> Result<CloseOutcome> {
    if !outcome.errors.is_empty() || !outcome.shells_still_running.is_empty() {
        bail!(
            "closing the step's terminals left work behind: {:?}, shells still running {:?}",
            outcome.errors,
            outcome.shells_still_running
        );
    }
    Ok(outcome)
}

/// The pids among `pids` still running when `limit` runs out.
fn wait_gone(pids: &[u32], limit: Duration) -> Vec<u32> {
    let deadline = Instant::now() + limit;
    loop {
        let alive: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|p| procstat::alive(*p))
            .collect();
        if alive.is_empty() || Instant::now() > deadline {
            return alive;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

enum Mode<'a> {
    Idle(f64),
    Busy(&'a [OpenedTerminal]),
}

/// Every process the app accounts for: itself, its daemon and the daemon's shells, and every
/// other process macOS holds it responsible for (its WebKit helpers among them).
fn discover(ctx: &Ctx, live: &mut Live) -> Result<Vec<Tracked>> {
    let os = ctx.os;
    let app = live.app_pid.ok_or_else(|| anyhow!("no app pid"))?;
    let app_path = os.path(app).map_err(|e| anyhow!("the app: {e}"))?;
    let program = live
        .app_dir
        .as_ref()
        .ok_or_else(|| anyhow!("no app dir"))?
        .join(&ctx.spec.daemon_program);
    let program = program.to_string_lossy();
    // WebKit's helpers are launchd XPC services, not the app's children, so no walk down from
    // the app finds them; macOS records the app as each one's responsible process instead. That
    // number is all the run reads about a process it does not own: path, children and counters
    // are read only for the app's own children and the processes that map to the app, and the
    // daemon's descendants.
    let mut owned: BTreeSet<u32> = os
        .all_pids()
        .map_err(|e| anyhow!(e))?
        .into_iter()
        .filter(|&p| p != app && os.responsible(p) == Ok(app))
        .collect();
    owned.extend(os.children(app).map_err(|e| anyhow!(e))?);
    let paths: BTreeMap<u32, String> = owned
        .iter()
        .filter_map(|&p| os.path(p).ok().map(|path| (p, path)))
        .collect();
    let mut tracked = vec![Tracked {
        role: "app".into(),
        pid: app,
        path: app_path,
        terminal: None,
    }];
    let daemons: Vec<u32> = paths
        .iter()
        .filter(|(_, path)| **path == program)
        .map(|(p, _)| *p)
        .collect();
    let mut under_daemon = BTreeSet::new();
    let mut queue = daemons.clone();
    while let Some(p) = queue.pop() {
        if under_daemon.insert(p) {
            queue.extend(os.children(p).unwrap_or_default());
        }
    }
    for &d in &daemons {
        tracked.push(Tracked {
            role: "daemon".into(),
            pid: d,
            path: program.to_string(),
            terminal: None,
        });
        for shell in os.children(d).map_err(|e| anyhow!(e))? {
            let Ok(path) = os.path(shell) else {
                continue;
            };
            tracked.push(Tracked {
                role: "shell".into(),
                pid: shell,
                path,
                terminal: live.terminals.get(&shell).copied(),
            });
        }
    }
    for (&p, path) in &paths {
        if under_daemon.contains(&p) {
            continue;
        }
        tracked.push(Tracked {
            role: responsible_role(path).into(),
            pid: p,
            path: path.clone(),
            terminal: None,
        });
    }
    for t in &tracked {
        live.seen
            .entry(t.pid)
            .or_insert_with(|| (t.role.clone(), t.path.clone()));
    }
    Ok(tracked)
}

/// One reading of each process the window follows, and of no other.
fn read_all(
    os: &dyn Os,
    procs: &[Tracked],
    threads: bool,
) -> Vec<Result<procstat::Counters, String>> {
    procs.iter().map(|p| os.read(p.pid, threads)).collect()
}

/// The role of a process macOS holds the app responsible for: a WebKit helper, or another child.
fn responsible_role(path: &str) -> &'static str {
    if path.contains("/com.apple.WebKit.") {
        "webkit"
    } else {
        "app-child"
    }
}

/// Whether a busy window is over: every workload ended, or its declared bound ran out. Before
/// the workload's own sleeps can have run, it is never over.
fn busy_over(spec: &Spec, elapsed: f64, unfinished: impl FnOnce() -> Vec<u32>) -> Option<Vec<u32>> {
    if elapsed < spec.workload.least_seconds() {
        return None;
    }
    let left = unfinished();
    (left.is_empty() || elapsed >= spec.busy_max_seconds).then_some(left)
}

fn measure(
    ctx: &Ctx,
    live: &mut Live,
    label: &str,
    mode: Mode,
) -> Result<(Window, Option<WorkloadOutcome>)> {
    let spec = &ctx.spec;
    let procs = discover(ctx, live)?;
    let wd = wd_of(live)?;
    let frames = matches!(mode, Mode::Busy(_)) || spec.frames_in_idle_windows;
    let load_before: Measured<[f64; 3]> = procstat::load_average().into();
    let starts = read_all(ctx.os, &procs, true);
    let mut peaks: Vec<Peak> = starts
        .iter()
        .map(|s| {
            let mut peak = Peak::default();
            if let Ok(c) = s {
                peak.add(c);
            }
            peak
        })
        .collect();
    let reset = wd.run(page::RESET, &[json!(frames)])?;
    let t0 = Instant::now();
    let mut own = 0u64;
    let line = spec.workload.line();
    if let Mode::Busy(workers) = &mode {
        for t in *workers {
            invoke(
                wd,
                "pty_write",
                json!({}),
                Some(&format!("{line}\r")),
                json!({"x-pty-id": t.id.to_string()}),
            )
            .with_context(|| format!("typing the workload into terminal {}", t.id))?;
            own += 1;
        }
    }
    let tick = Duration::from_millis(spec.sample_ms);
    let mut unfinished = Vec::new();
    loop {
        ctx.stop.sleep(tick)?;
        for (c, peak) in read_all(ctx.os, &procs, false).iter().zip(peaks.iter_mut()) {
            if let Ok(c) = c {
                peak.add(c);
            }
        }
        let elapsed = t0.elapsed().as_secs_f64();
        match &mode {
            Mode::Idle(seconds) => {
                if elapsed >= *seconds {
                    break;
                }
            }
            Mode::Busy(workers) => {
                let still = || {
                    workers
                        .iter()
                        .filter(|t| procstat::children(t.shell_pid).is_ok_and(|c| !c.is_empty()))
                        .map(|t| t.id)
                        .collect()
                };
                if let Some(left) = busy_over(spec, elapsed, still) {
                    unfinished = left;
                    break;
                }
            }
        }
    }
    let end_page = wd.run(page::READ, &[])?;
    let elapsed = t0.elapsed();
    let ends = read_all(ctx.os, &procs, true);
    for (end, peak) in ends.iter().zip(peaks.iter_mut()) {
        if let Ok(c) = end {
            peak.add(c);
        }
    }
    let load_after: Measured<[f64; 3]> = procstat::load_average().into();
    let processes: Vec<_> = procs
        .iter()
        .zip(starts.iter().zip(ends.iter()))
        .zip(peaks.iter())
        .map(|((t, (s, e)), peak)| window::process_reading(t, s, e, peak))
        .collect();
    let counters = live
        .counters
        .as_ref()
        .ok_or_else(|| anyhow!("the page's counters were never installed"))?;
    let page = page::reading(&page::Inputs {
        counters,
        start: &reset,
        end: &end_page,
        seconds: elapsed.as_secs_f64(),
        own_expected: own,
        driver_prefixes: &spec.driver_command_prefixes,
    });
    let outcome = match &mode {
        Mode::Idle(_) => None,
        Mode::Busy(workers) => Some(WorkloadOutcome {
            command: line,
            declared_bytes_per_terminal: spec.workload.bytes_per_terminal(),
            terminals: workers.len() as u32,
            finished: unfinished.is_empty(),
            elapsed_ms: elapsed.as_millis() as u64,
            unfinished: unfinished.clone(),
        }),
    };
    let window = Window {
        label: label.into(),
        elapsed_ms: elapsed.as_millis() as u64,
        load_before,
        load_after,
        roles: window::role_totals(&processes),
        processes,
        page,
    };
    if !unfinished.is_empty() {
        bail!(
            "{label}: the workload still ran in terminals {unfinished:?} after busy_max_seconds \
             ({} s)",
            spec.busy_max_seconds
        );
    }
    Ok((window, outcome))
}

/// Waits for the step's focus watch, or with `kill`, ends it by its own handle.
fn end_focus(live: &mut Live, kill: bool) -> Option<FocusWatch> {
    let (step, seconds, mut child) = live.focus.take()?;
    let (out, err) = drain(&mut child);
    if kill {
        // A watch that already ended leaves nothing to kill.
        let _ = child.kill();
    }
    let deadline = Instant::now() + secs(seconds) + Duration::from_secs(60);
    let exit = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code().ok_or_else(|| format!("focus-check ended by {s}")),
            Ok(None) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("focus-check ran past its bound and was ended".to_owned());
            }
            Ok(None) => thread::sleep(Duration::from_millis(200)),
            Err(e) => break Err(format!("waiting for focus-check: {e}")),
        }
    };
    let mut output = out.join().unwrap_or_default();
    output.extend(err.join().unwrap_or_default());
    Some(FocusWatch {
        step,
        seconds,
        exit: if kill {
            Measured::unavailable("the run ended early and stopped the watch")
        } else {
            exit.into()
        },
        output,
    })
}

fn cleanup(ctx: &Ctx, res: &mut RunResult, live: &mut Live) {
    let limit = secs(ctx.spec.close_timeout_seconds);
    if let Some(watch) = end_focus(live, true) {
        res.focus.push(watch);
    }
    if let Some(wd) = &live.wd {
        let open = std::mem::take(&mut live.open);
        for t in &open {
            match invoke(wd, "pty_end", json!({"id": t.id}), None, json!({})) {
                Ok(_) => res.cleanup.terminals_ended.push(t.id),
                Err(e) => res
                    .cleanup
                    .errors
                    .push(format!("ending terminal {}: {e:#}", t.id)),
            }
        }
        let shells: Vec<u32> = open.iter().map(|t| t.shell_pid).collect();
        for pid in wait_gone(&shells, limit) {
            res.cleanup
                .errors
                .push(format!("shell {pid} still runs after its terminal ended"));
        }
        match wd.close() {
            Ok(()) => res.cleanup.webdriver_session_closed = true,
            Err(e) => res
                .cleanup
                .errors
                .push(format!("closing the WebDriver session: {e:#}")),
        }
    }
    live.wd = None;
    let release = || {
        let mut release = tool(ctx, "lanes.py");
        release.args(["release", &ctx.job]);
        run_bounded(release, Duration::from_secs(300), "lanes.py release", None)
    };
    settle(res, live, limit, release);
}

/// Releases the job when the run launched its app, then checks that every process the run saw
/// and the job's test dir are gone. `release` is the one call that leaves this process.
fn settle(
    res: &mut RunResult,
    live: &mut Live,
    limit: Duration,
    release: impl FnOnce() -> Result<(i32, Vec<String>)>,
) {
    if live.launched {
        res.cleanup.release_ran = true;
        match release() {
            Ok((code, lines)) => {
                res.cleanup.release_exit = Some(Measured::Value(code));
                res.cleanup.release_output = lines;
                if code != 0 {
                    res.cleanup
                        .errors
                        .push(format!("lanes.py release exited {code}"));
                }
            }
            Err(e) => {
                res.cleanup.release_exit = Some(Measured::unavailable(format!("{e:#}")));
                res.cleanup.errors.push(format!("{e:#}"));
            }
        }
    }
    if let Some(app) = live.app_pid {
        live.seen
            .entry(app)
            .or_insert_with(|| ("app".into(), procstat::path(app).unwrap_or_default()));
    }
    let deadline = Instant::now() + limit;
    loop {
        let left = live
            .seen
            .iter()
            .filter(|(pid, (_, path))| still_same(**pid, path))
            .count();
        if left == 0 || Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    for (pid, (role, path)) in &live.seen {
        let gone = !still_same(*pid, path);
        if !gone {
            res.cleanup.errors.push(format!(
                "{role} pid {pid} ({path}) still runs after cleanup"
            ));
        }
        res.cleanup.gone.push(GoneCheck {
            role: role.clone(),
            pid: *pid,
            gone,
        });
    }
    if let Some(dir) = &live.test_dir {
        res.cleanup.test_dir = dir.display().to_string();
        res.cleanup.test_dir_gone = !dir.exists();
        if live.launched && dir.exists() {
            res.cleanup.errors.push(format!(
                "the job's test dir {} is still there",
                dir.display()
            ));
        }
    }
    res.errors
        .extend(res.cleanup.errors.iter().map(|e| format!("cleanup: {e}")));
}

/// Whether `pid` still runs the program it ran when seen: a reused pid is gone for this check.
fn still_same(pid: u32, path: &str) -> bool {
    procstat::path(pid).is_ok_and(|now| now == path)
}

/// The result in short: one line per window, the React commits of each step's opening and
/// closing, and the cleanup.
fn summary(res: &RunResult) -> Vec<String> {
    let mut lines = Vec::new();
    let show = |w: &Window| {
        let role = |r: &str| {
            w.roles.get(r).map_or("-".to_owned(), |t| {
                format!(
                    "cpu {} wakeups/s idle {} interrupt {} csw/s {}",
                    fmt(&t.cpu_percent, "%"),
                    fmt(&t.idle_wakeups_per_s, ""),
                    fmt(&t.interrupt_wakeups_per_s, ""),
                    fmt(&t.context_switches_per_s, "")
                )
            })
        };
        format!(
            "  {:<22} {:>6} ms | app {} | webkit {} | daemon {} | shells {} | page invokes/s {} \
             deliveries/s {} frames/s {} react commits {}",
            w.label,
            w.elapsed_ms,
            role("app"),
            role("webkit"),
            role("daemon"),
            role("shell"),
            fmt(&w.page.invokes_per_s, ""),
            fmt(&w.page.deliveries_per_s, ""),
            fmt(&w.page.frames_per_s, ""),
            fmt(&w.page.react_commits.clone().map(|n| n as f64), "")
        )
    };
    if let Some(b) = &res.baseline {
        lines.push(show(b));
    }
    let commits = |p: &Option<result::PageReading>| {
        p.as_ref().map_or("-".to_owned(), |p| {
            fmt(&p.react_commits.clone().map(|n| n as f64), "")
        })
    };
    for s in &res.steps {
        for w in [&s.idle, &s.busy].into_iter().flatten() {
            lines.push(show(w));
        }
        lines.push(format!(
            "  {} terminals: react commits while opening {} and while closing {}",
            s.terminals,
            commits(&s.open_page),
            commits(&s.close_page)
        ));
    }
    lines.push(format!(
        "  cleanup: {} terminals ended, release exit {:?}, {} processes checked gone, test dir \
         gone: {}",
        res.cleanup.terminals_ended.len(),
        res.cleanup.release_exit,
        res.cleanup.gone.iter().filter(|g| g.gone).count(),
        res.cleanup.test_dir_gone
    ));
    lines
}

fn fmt(m: &Measured<f64>, unit: &str) -> String {
    match m {
        Measured::Value(v) => format!("{v:.1}{unit}"),
        Measured::Unavailable(_) => "unavailable".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_lines_lanes_py_prints_are_read() {
        let lines: Vec<String> = [
            "backend: main (nothing differs from main)",
            "launched pid 58930 in the background, HYLLA_DATA_DIR=/V/hylla-lanetest-j/data; it \
             quits when owner pid 31083 ends, or at `lanes.py release j`",
            "WebDriver: http://127.0.0.1:53452",
        ]
        .map(str::to_owned)
        .to_vec();
        let (pid, wd, data) = launched(&lines).unwrap();
        assert_eq!(pid, 58930);
        assert_eq!(wd, "http://127.0.0.1:53452");
        assert_eq!(data, PathBuf::from("/V/hylla-lanetest-j/data"));
        assert!(launched(&lines[..1]).is_err());
    }

    /// `lanes.py app` is what prints those lines; a reworded print is caught here, not at a
    /// launch that cannot find its app.
    #[test]
    fn lanes_py_still_prints_what_the_run_reads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let lanes = std::fs::read_to_string(root.join(".claude/tools/lanes.py")).unwrap();
        for printed in [
            "f\"launched pid {pid} in the background, HYLLA_DATA_DIR={data};",
            "print(f\"WebDriver: http://127.0.0.1:{env['TAURI_WEBDRIVER_PORT']}\")",
        ] {
            assert!(
                lanes.contains(printed),
                "lanes.py no longer prints {printed}"
            );
        }
        let reap = std::fs::read_to_string(root.join(".claude/tools/reap.py")).unwrap();
        assert!(reap.contains(&format!("TESTDIR_PREFIX = \"{TESTDIR_PREFIX}\"")));
    }

    #[test]
    fn a_command_past_its_bound_is_ended_and_fails_loud() {
        let mut c = Command::new("/bin/sleep");
        c.arg("30");
        let t0 = Instant::now();
        let err = run_bounded(c, Duration::from_millis(300), "sleep", None).unwrap_err();
        assert!(format!("{err}").contains("past its 0.3 s bound"), "{err}");
        assert!(t0.elapsed() < Duration::from_secs(10));
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "echo out; echo err >&2; exit 3"]);
        let (code, lines) = run_bounded(c, Duration::from_secs(10), "sh", None).unwrap();
        assert_eq!(code, 3);
        assert_eq!(lines, vec!["out", "err"]);
    }

    #[test]
    fn a_stopped_run_ends_the_command_it_waits_on() {
        let stop = Stop::private();
        let s2 = stop;
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            s2.raise(stop::SIGTERM);
        });
        let mut c = Command::new("/bin/sleep");
        c.arg("30");
        let t0 = Instant::now();
        let err = run_bounded(c, Duration::from_secs(60), "sleep", Some(&stop)).unwrap_err();
        t.join().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert_eq!(
            format!("{err}"),
            "sleep was ended: the run was stopped by SIGTERM"
        );
        // With no stop to read, as in cleanup, a recorded signal does not end the command.
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "sleep 0.5; exit 4"]);
        assert_eq!(
            run_bounded(c, Duration::from_secs(10), "sh", None)
                .unwrap()
                .0,
            4
        );
    }

    /// A real process for the checks to find, ended when the test ends, failed or not.
    struct Sleeper(Child);

    impl Sleeper {
        fn pid(&self) -> u32 {
            self.0.id()
        }

        fn end(&mut self) {
            self.0.kill().unwrap();
            self.0.wait().unwrap();
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            // Already ended by the test, or its failure left it running: either way it ends.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn sleeper() -> Sleeper {
        Sleeper(Command::new("/bin/sleep").arg("30").spawn().unwrap())
    }

    /// A run that launched an app, with `pid` seen as a shell and `dir` as its test dir.
    #[cfg(target_os = "macos")]
    fn launched_live(pid: u32, dir: &Path) -> Live {
        let mut live = Live {
            launched: true,
            test_dir: Some(dir.to_owned()),
            ..Default::default()
        };
        live.seen
            .insert(pid, ("shell".into(), procstat::path(pid).unwrap()));
        live
    }

    fn empty_result() -> RunResult {
        RunResult {
            schema: SCHEMA.into(),
            job: "j".into(),
            started_unix_ms: 0,
            elapsed_ms: 0,
            host: Host {
                os: "macos".into(),
                cores: Measured::Value(1),
            },
            spec: Spec::default(),
            app: None,
            page_counters: None,
            baseline: None,
            steps: vec![],
            focus: vec![],
            cleanup: result::Cleanup::default(),
            killed: None,
            errors: vec![],
        }
    }

    /// The release ends the job's processes and test dir; the check then finds them gone.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_release_that_ends_everything_is_checked_gone() {
        let mut child = sleeper();
        let pid = child.pid();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hylla-lanetest-j");
        std::fs::create_dir(&dir).unwrap();
        let mut live = launched_live(pid, &dir);
        let mut res = empty_result();
        let mut called = 0;
        settle(&mut res, &mut live, Duration::from_secs(10), || {
            called += 1;
            child.end();
            std::fs::remove_dir(&dir).unwrap();
            Ok((0, vec!["ok kill".into()]))
        });
        assert_eq!(called, 1);
        assert!(res.cleanup.release_ran);
        assert_eq!(res.cleanup.release_exit, Some(Measured::Value(0)));
        assert_eq!(res.cleanup.release_output, vec!["ok kill"]);
        assert_eq!(
            res.cleanup.gone,
            vec![GoneCheck {
                role: "shell".into(),
                pid,
                gone: true
            }]
        );
        assert!(res.cleanup.test_dir_gone);
        assert!(res.cleanup.errors.is_empty(), "{:?}", res.cleanup.errors);
        assert!(res.errors.is_empty(), "{:?}", res.errors);
    }

    /// A process that ends a moment after the release returns is waited for, not reported.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_process_that_ends_after_the_release_is_waited_for() {
        let mut child = sleeper();
        let pid = child.pid();
        let tmp = tempfile::tempdir().unwrap();
        let mut live = launched_live(pid, &tmp.path().join("gone"));
        let mut res = empty_result();
        let t0 = Instant::now();
        let mut ender = None;
        settle(&mut res, &mut live, Duration::from_secs(20), || {
            ender = Some(thread::spawn(move || {
                thread::sleep(Duration::from_millis(400));
                child.end();
            }));
            Ok((0, vec![]))
        });
        ender.unwrap().join().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert_eq!(res.cleanup.gone.len(), 1);
        assert!(res.cleanup.gone[0].gone, "{:?}", res.errors);
        assert!(res.errors.is_empty(), "{:?}", res.errors);
    }

    fn focus_live(script: &str, seconds: f64) -> Live {
        let child = Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Live {
            focus: Some(("1 terminals".into(), seconds, child)),
            ..Default::default()
        }
    }

    /// A step's focus watch is waited for and its exit and output kept.
    #[test]
    fn a_focus_watch_is_waited_for_and_its_exit_kept() {
        let mut live = focus_live("sleep 0.5; echo moved; echo err >&2; exit 2", 1.0);
        let w = end_focus(&mut live, false).unwrap();
        assert!(live.focus.is_none());
        assert_eq!(w.step, "1 terminals");
        assert_eq!(w.seconds, 1.0);
        assert_eq!(w.exit, Measured::Value(2));
        assert_eq!(w.output, vec!["moved", "err"]);
        assert!(end_focus(&mut live, false).is_none());
    }

    /// Ended early, a watch is stopped at once and its exit says why it has none.
    #[test]
    fn a_focus_watch_ended_early_is_stopped_and_says_so() {
        let mut live = focus_live("sleep 30", 30.0);
        let t0 = Instant::now();
        let w = end_focus(&mut live, true).unwrap();
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert!(
            matches!(&w.exit, Measured::Unavailable(why) if why.contains("ended early")),
            "{:?}",
            w.exit
        );
    }

    /// A release that leaves a process or the test dir behind is an error, never a pass.
    #[test]
    #[cfg(target_os = "macos")]
    fn what_a_release_leaves_running_is_an_error() {
        let mut child = sleeper();
        let pid = child.pid();
        let tmp = tempfile::tempdir().unwrap();
        let mut live = launched_live(pid, tmp.path());
        let mut res = empty_result();
        settle(&mut res, &mut live, Duration::from_millis(300), || {
            Ok((3, vec![]))
        });
        let alive = procstat::alive(pid);
        child.end();
        assert!(alive);
        assert_eq!(res.cleanup.gone.len(), 1);
        assert!(!res.cleanup.gone[0].gone);
        assert!(!res.cleanup.test_dir_gone);
        let all = res.errors.join("\n");
        for want in [
            "cleanup: lanes.py release exited 3",
            &format!("cleanup: shell pid {pid} ("),
            "still runs after cleanup",
            "is still there",
        ] {
            assert!(all.contains(want), "missing {want:?} in {all}");
        }
    }

    #[test]
    fn a_release_that_could_not_run_says_why() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("never-made");
        let mut live = Live {
            launched: true,
            test_dir: Some(gone),
            ..Default::default()
        };
        let mut res = empty_result();
        settle(&mut res, &mut live, Duration::from_millis(100), || {
            Err(anyhow!("lanes.py release ran past its bound"))
        });
        assert_eq!(
            res.cleanup.release_exit,
            Some(Measured::unavailable("lanes.py release ran past its bound"))
        );
        assert_eq!(
            res.errors,
            vec!["cleanup: lanes.py release ran past its bound"]
        );
        assert!(res.cleanup.test_dir_gone);
    }

    /// A run that never launched has nothing to release, and its absent test dir is no error.
    #[test]
    fn a_run_that_launched_nothing_releases_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut live = Live {
            test_dir: Some(tmp.path().to_owned()),
            ..Default::default()
        };
        let mut res = empty_result();
        settle(&mut res, &mut live, Duration::from_millis(100), || {
            panic!("released a job the run never launched")
        });
        assert!(!res.cleanup.release_ran);
        assert_eq!(res.cleanup.release_exit, None);
        assert!(res.errors.is_empty(), "{:?}", res.errors);
    }

    /// The app's own pid is checked even when no window saw it, and a pid now running another
    /// program is gone for this check.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_app_is_checked_and_a_reused_pid_reads_as_gone() {
        let mut app = sleeper();
        let mut other = sleeper();
        let tmp = tempfile::tempdir().unwrap();
        let mut live = Live {
            app_pid: Some(app.pid()),
            test_dir: Some(tmp.path().join("x")),
            ..Default::default()
        };
        live.seen
            .insert(other.pid(), ("webkit".into(), "/not/what/it/runs".into()));
        let mut res = empty_result();
        settle(
            &mut res,
            &mut live,
            Duration::from_millis(300),
            || unreachable!(),
        );
        let app_alive = procstat::alive(app.pid());
        app.end();
        other.end();
        assert!(app_alive);
        let by_pid: BTreeMap<u32, (String, bool)> = res
            .cleanup
            .gone
            .iter()
            .map(|g| (g.pid, (g.role.clone(), g.gone)))
            .collect();
        assert_eq!(by_pid[&app.pid()], ("app".into(), false));
        assert_eq!(by_pid[&other.pid()], ("webkit".into(), true));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn wait_gone_names_only_what_still_runs() {
        let mut a = sleeper();
        let mut b = sleeper();
        b.end();
        let t0 = Instant::now();
        let left = wait_gone(&[a.pid(), b.pid()], Duration::from_millis(300));
        assert!(t0.elapsed() >= Duration::from_millis(300));
        // A process that ends during the wait ends the wait early.
        let pid = a.pid();
        let ender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            a.end();
            a
        });
        let t0 = Instant::now();
        let after = wait_gone(&[pid], Duration::from_secs(20));
        let a = ender.join().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert_eq!(after, Vec::<u32>::new());
        assert_eq!(left, vec![a.pid()]);
        assert_eq!(
            wait_gone(&[a.pid()], Duration::from_secs(5)),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn a_stopped_run_is_marked_killed_written_and_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("r.json");
        let stop = Stop::private();
        let mut res = empty_result();
        mark_stopped(&mut res, &stop);
        assert_eq!(res.killed, None);
        finish(&out, &res).unwrap();
        stop.raise(stop::SIGTERM);
        mark_stopped(&mut res, &stop);
        assert_eq!(res.killed.as_deref(), Some("SIGTERM"));
        let err = format!("{:#}", finish(&out, &res).unwrap_err());
        assert!(
            err.contains("1 error(s)") && err.contains("killed by SIGTERM"),
            "{err}"
        );
        let back = result::check(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(back, res);
    }

    #[test]
    fn a_job_whose_test_dir_exists_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let err = format!("{:#}", refuse_in_use(tmp.path(), "j").unwrap_err());
        assert!(err.contains("lanes.py release j"), "{err}");
        refuse_in_use(&tmp.path().join("absent"), "j").unwrap();
    }

    #[test]
    fn only_the_root_page_is_the_main_window() {
        for url in [
            "http://localhost:61561/",
            "http://localhost:61561",
            "tauri://localhost/index.html",
            "http://localhost:1/?x=1#y",
        ] {
            assert!(is_main_page(url), "{url}");
        }
        for url in [
            "http://localhost:61561/settings",
            "http://localhost:1/index.html/x",
            "about:blank",
        ] {
            assert!(!is_main_page(url), "{url}");
        }
    }

    #[test]
    fn the_new_terminal_is_the_one_fresh_row_with_a_shell() {
        let before = BTreeSet::from([1]);
        assert_eq!(new_terminal(&before, &[(1, 10)]).unwrap(), None);
        // A terminal whose shell has not started yet is not opened yet.
        assert_eq!(new_terminal(&before, &[(1, 10), (2, 0)]).unwrap(), None);
        assert_eq!(
            new_terminal(&before, &[(1, 10), (2, 20)]).unwrap(),
            Some((2, 20))
        );
        let err = format!(
            "{:#}",
            new_terminal(&before, &[(2, 20), (3, 30)]).unwrap_err()
        );
        assert!(err.contains("opened 2 terminals"), "{err}");
    }

    #[test]
    fn a_close_that_left_work_fails_the_step() {
        let ok = CloseOutcome {
            elapsed_ms: 1,
            ended: vec![1],
            errors: vec![],
            shells_still_running: vec![],
        };
        assert_eq!(closed_clean(ok.clone()).unwrap(), ok);
        let left = CloseOutcome {
            shells_still_running: vec![9],
            ..ok.clone()
        };
        assert!(closed_clean(left).is_err());
        let failed = CloseOutcome {
            errors: vec!["terminal 1: gone".into()],
            ..ok
        };
        assert!(closed_clean(failed).is_err());
    }

    #[test]
    fn a_busy_window_ends_when_its_workload_does_or_its_bound_runs_out() {
        let spec = Spec::default();
        let least = spec.workload.least_seconds();
        // Before the workload's own sleeps are over, nothing is asked and the window runs on.
        assert_eq!(busy_over(&spec, least - 0.1, || unreachable!()), None);
        assert_eq!(busy_over(&spec, least, Vec::new), Some(vec![]));
        assert_eq!(busy_over(&spec, least + 1.0, || vec![4]), None);
        assert_eq!(
            busy_over(&spec, spec.busy_max_seconds, || vec![4]),
            Some(vec![4])
        );
    }

    #[test]
    fn helpers_are_webkit_by_path_and_the_watch_covers_the_step() {
        assert_eq!(
            responsible_role(
                "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent"
            ),
            "webkit"
        );
        assert_eq!(responsible_role("/usr/bin/login"), "app-child");
        let spec = Spec::default();
        assert_eq!(
            focus_seconds(&spec),
            spec.focus_open_allowance_seconds
                + spec.settle_seconds
                + spec.idle_seconds
                + spec.workload.least_seconds()
        );
    }

    #[test]
    fn a_bad_command_line_is_refused_before_anything_starts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("r.json");
        let out = out.to_str().unwrap();
        let parse = |root: &Path, a: &[String]| parse(root, a, Stop::private());
        assert!(parse(root, &args(&["--out", out])).is_err());
        assert!(parse(root, &args(&["--job", "Bad_Job", "--out", out])).is_err());
        assert!(parse(root, &args(&["--job", "j", "--out", "/no/such/dir/r.json"])).is_err());
        assert!(
            parse(
                root,
                &args(&["--job", "j", "--out", out, "--counts", "1,x"])
            )
            .is_err()
        );
        assert!(parse(root, &args(&["--job", "j", "--out", out, "--counts", "0"])).is_err());
        let ctx = parse(
            root,
            &args(&["--job", "j", "--out", out, "--counts", "2, 4"]),
        )
        .unwrap();
        assert_eq!(ctx.spec.counts, vec![2, 4]);
    }

    #[test]
    fn every_flag_lands_where_the_run_reads_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let tools = root.join(".claude/tools");
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("r.json");
        let spec = tmp.path().join("s.json");
        std::fs::write(&spec, r#"{"counts":[3],"idle_controls":2}"#).unwrap();
        let a = |extra: &[&str]| {
            let mut v: Vec<String> = [
                "--job",
                "lane-2",
                "--out",
                out.to_str().unwrap(),
                "--tools",
                tools.to_str().unwrap(),
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            v.extend(extra.iter().map(|s| s.to_string()));
            v
        };
        let ctx = parse(
            root,
            &a(&["--spec", spec.to_str().unwrap(), "--python", "/bin/echo"]),
            Stop::private(),
        )
        .unwrap();
        assert_eq!(ctx.job, "lane-2");
        assert_eq!(ctx.out, out);
        assert_eq!(ctx.tools, tools);
        assert_eq!(ctx.python, "/bin/echo");
        assert_eq!(
            (ctx.spec.counts.clone(), ctx.spec.idle_controls),
            (vec![3], 2)
        );
        // --counts after a spec overrides the spec's counts.
        let ctx = parse(
            root,
            &a(&["--spec", spec.to_str().unwrap(), "--counts", "5"]),
            Stop::private(),
        )
        .unwrap();
        assert_eq!(ctx.spec.counts, vec![5]);
        assert_eq!(ctx.python, "python3");
        let refused = |extra: &[&str]| {
            format!(
                "{:#}",
                parse(root, &a(extra), Stop::private()).err().unwrap()
            )
        };
        assert!(refused(&["--surprise"]).contains("unknown argument"));
        assert!(refused(&["--python"]).contains("--python takes a value"));
        assert!(refused(&["--tools", tmp.path().to_str().unwrap()]).contains("holds no lanes.py"));
        assert!(refused(&["--spec", out.to_str().unwrap()]).contains("reading"));
        std::fs::write(&spec, r#"{"count":[3]}"#).unwrap();
        assert!(refused(&["--spec", spec.to_str().unwrap()]).contains("not a perf-terminals spec"));
        let empty = parse(
            root,
            &["--job", "", "--out", out.to_str().unwrap()].map(str::to_owned),
            Stop::private(),
        );
        assert!(empty.is_err());
    }

    fn echo_ctx(job: &str, out: &Path) -> Ctx {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        Ctx {
            job: job.into(),
            out: out.to_owned(),
            spec: Spec::default(),
            tools: root.join(".claude/tools"),
            python: "/bin/echo".into(),
            stop: Stop::private(),
            os: &Kernel,
        }
    }

    /// A run a signal stopped before its app could start: cleanup still releases the job, and
    /// the written result names the signal and fails the run.
    #[test]
    fn a_run_stopped_by_a_signal_writes_a_result_marked_killed() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("r.json");
        let ctx = echo_ctx("j", &out);
        ctx.stop.raise(stop::SIGTERM);
        let err = format!("{:#}", run_with(&ctx).unwrap_err());
        assert!(err.contains("killed by SIGTERM"), "{err}");
        let res = result::check(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(res.killed.as_deref(), Some("SIGTERM"));
        assert!(res.cleanup.release_ran);
        assert!(
            res.errors
                .iter()
                .any(|e| e.starts_with("killed by SIGTERM")),
            "{:?}",
            res.errors
        );
    }

    /// A host of made-up processes that records every read and the pid it touched.
    struct Recorder {
        procs: Vec<FakeProc>,
        calls: std::sync::Mutex<Vec<(&'static str, u32)>>,
    }

    struct FakeProc {
        pid: u32,
        parent: u32,
        responsible: u32,
        path: &'static str,
    }

    impl Recorder {
        fn get(&self, what: &'static str, pid: u32) -> Result<&FakeProc, String> {
            self.calls.lock().unwrap().push((what, pid));
            self.procs
                .iter()
                .find(|p| p.pid == pid)
                .ok_or_else(|| format!("no pid {pid}"))
        }
    }

    impl Os for Recorder {
        fn all_pids(&self) -> Result<Vec<u32>, String> {
            Ok(self.procs.iter().map(|p| p.pid).collect())
        }
        fn responsible(&self, pid: u32) -> Result<u32, String> {
            self.get("responsible", pid).map(|p| p.responsible)
        }
        fn path(&self, pid: u32) -> Result<String, String> {
            self.get("path", pid).map(|p| p.path.to_owned())
        }
        fn children(&self, pid: u32) -> Result<Vec<u32>, String> {
            self.get("children", pid)?;
            Ok(self
                .procs
                .iter()
                .filter(|p| p.parent == pid)
                .map(|p| p.pid)
                .collect())
        }
        fn read(&self, pid: u32, threads: bool) -> Result<procstat::Counters, String> {
            self.get("read", pid)?;
            Ok(procstat::Counters {
                at: Instant::now(),
                user_ns: 0,
                system_ns: 0,
                child_user_ns: 0,
                child_system_ns: 0,
                idle_wakeups: 0,
                interrupt_wakeups: 0,
                resident: 0,
                footprint: 0,
                context_switches: 0,
                messages_sent: 0,
                messages_received: 0,
                unix_syscalls: 0,
                threads: 1,
                thread_cpu: threads.then(|| Ok(vec![])),
            })
        }
    }

    /// Only the responsible pid is read for a process that is not the lane app's, even one
    /// running a program of the same name; counters, paths and children are read only for the
    /// app, its own children, what maps to it, and the daemon's shells.
    #[test]
    fn counters_are_read_only_for_processes_tied_to_the_lane_app() {
        let fake = |pid, parent, responsible, path| FakeProc {
            pid,
            parent,
            responsible,
            path,
        };
        let webcontent = "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/\
                          com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent";
        let os: &'static Recorder = Box::leak(Box::new(Recorder {
            procs: vec![
                fake(100, 1, 100, "/lane/Hylla"),
                fake(200, 1, 100, webcontent),
                fake(300, 1, 300, webcontent),
                fake(400, 100, 100, "/lane/hylla-sessions"),
                fake(500, 400, 100, "/bin/zsh"),
                fake(600, 1, 600, "/lane/hylla-sessions"),
                fake(700, 600, 600, "/bin/zsh"),
            ],
            calls: std::sync::Mutex::new(Vec::new()),
        }));
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            os,
            ..echo_ctx("j", &tmp.path().join("r.json"))
        };
        let mut live = Live {
            app_pid: Some(100),
            app_dir: Some(PathBuf::from("/lane")),
            ..Default::default()
        };
        live.terminals.insert(500, 3);
        let procs = discover(&ctx, &mut live).unwrap();
        let readings = read_all(ctx.os, &procs, true);
        let tracked: Vec<(&str, u32, Option<u32>)> = procs
            .iter()
            .map(|t| (t.role.as_str(), t.pid, t.terminal))
            .collect();
        assert_eq!(
            tracked,
            vec![
                ("app", 100, None),
                ("daemon", 400, None),
                ("shell", 500, Some(3)),
                ("webkit", 200, None),
            ]
        );
        assert!(readings.iter().all(Result::is_ok));
        let calls = os.calls.lock().unwrap().clone();
        let read: BTreeSet<u32> = calls
            .iter()
            .filter(|(what, _)| *what == "read")
            .map(|(_, p)| *p)
            .collect();
        assert_eq!(read, BTreeSet::from([100, 200, 400, 500]));
        for stranger in [300, 600, 700] {
            let touched: Vec<&str> = calls
                .iter()
                .filter(|(_, p)| *p == stranger)
                .map(|(what, _)| *what)
                .collect();
            assert_eq!(touched, ["responsible"], "pid {stranger}");
        }
    }

    fn window(label: &str) -> Window {
        let counters = page::counters(&json!({"invokes": null, "deliveries": null,
            "frames": null, "mutations": null, "react": null}))
        .unwrap();
        let page = page::reading(&page::Inputs {
            counters: &counters,
            start: &json!({"visibility": "visible", "reactRoots": 1}),
            end: &json!({"visibility": "visible", "hasFocus": false, "framesOn": true,
                "own": 0, "byCommand": {"pty_sessions": 20}, "deliveries": 41, "channel": 0,
                "bytes": 0, "unsized": 0, "frames": 120, "longFrames": 0, "maxGap": 17,
                "mutations": 0, "react": 3, "hidden": 0}),
            seconds: 2.0,
            own_expected: 0,
            driver_prefixes: &[],
        });
        let totals = result::RoleTotals {
            processes: 1,
            cpu_ms: Measured::Value(10.0),
            cpu_percent: Measured::Value(12.34),
            idle_wakeups_per_s: Measured::unavailable(procstat::PACKAGE_IDLE_ONLY),
            interrupt_wakeups_per_s: Measured::Value(49.06),
            context_switches_per_s: Measured::Value(150.0),
            footprint_bytes_max_sum: Measured::Value(1),
        };
        Window {
            label: label.into(),
            elapsed_ms: 2000,
            load_before: Measured::Value([1.0; 3]),
            load_after: Measured::Value([1.0; 3]),
            processes: vec![],
            roles: BTreeMap::from([("app".to_owned(), totals)]),
            page,
        }
    }

    /// One line per window, with each role's figures or `-` for a role it has none of, a line
    /// per step for React commits, and the cleanup.
    #[test]
    fn the_summary_has_a_line_per_window_step_and_cleanup() {
        let mut res = empty_result();
        res.baseline = Some(window("baseline"));
        res.steps.push(Step {
            terminals: 2,
            idle_controls: 1,
            opened: vec![],
            open_elapsed_ms: 0,
            open_page: Some(window("x").page),
            idle: Some(window("2 terminals: idle")),
            busy: None,
            workload: None,
            close: None,
            close_page: None,
        });
        res.cleanup.terminals_ended = vec![1, 2];
        res.cleanup.release_exit = Some(Measured::Value(0));
        res.cleanup.gone = vec![
            GoneCheck {
                role: "app".into(),
                pid: 1,
                gone: true,
            },
            GoneCheck {
                role: "shell".into(),
                pid: 2,
                gone: false,
            },
        ];
        res.cleanup.test_dir_gone = true;
        let app = "app cpu 12.3% wakeups/s idle unavailable interrupt 49.1 csw/s 150.0";
        let rest = "webkit - | daemon - | shells - | page invokes/s 10.0 deliveries/s 20.5 \
                    frames/s 60.0 react commits 3.0";
        assert_eq!(
            summary(&res),
            vec![
                format!("  baseline{}2000 ms | {app} | {rest}", " ".repeat(17)),
                format!(
                    "  2 terminals: idle{}2000 ms | {app} | {rest}",
                    " ".repeat(8)
                ),
                "  2 terminals: react commits while opening 3.0 and while closing -".to_owned(),
                "  cleanup: 2 terminals ended, release exit Some(Value(0)), 1 processes checked \
                 gone, test dir gone: true"
                    .to_owned(),
            ]
        );
    }

    /// `reap.py root`'s answer is the scratch root; a refusal is an error. The interpreter is
    /// the stand-in here, so no tool of ours runs.
    #[test]
    fn the_scratch_root_is_what_reap_py_prints() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = echo_ctx("j", &tmp.path().join("r.json"));
        let want = format!("-B {} root", ctx.tools.join("reap.py").display());
        assert_eq!(scratch_root(&ctx).unwrap(), PathBuf::from(want));
        let ctx = Ctx {
            python: "/usr/bin/false".into(),
            ..ctx
        };
        assert!(format!("{:#}", scratch_root(&ctx).unwrap_err()).contains("reap.py root refused"));
    }

    /// A whole run whose interpreter only echoes: the app never starts, the launch fails loud,
    /// cleanup still releases the job, and the result is written and fails the run.
    #[test]
    fn a_run_whose_launch_fails_still_releases_and_writes_its_result() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let tools = root.join(".claude/tools");
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("r.json");
        let args: Vec<String> = [
            "--job",
            "j",
            "--out",
            out.to_str().unwrap(),
            "--python",
            "/bin/echo",
        ]
        .map(str::to_owned)
        .to_vec();
        let err = format!("{:#}", run(root, &args).unwrap_err());
        assert!(err.contains("printed no `launched pid`"), "{err}");
        let res = result::check(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(res.job, "j");
        assert!(res.app.is_none() && res.steps.is_empty() && res.killed.is_none());
        assert!(res.cleanup.release_ran);
        assert_eq!(res.cleanup.release_exit, Some(Measured::Value(0)));
        assert_eq!(
            res.cleanup.release_output,
            vec![format!("-B {} release j", tools.join("lanes.py").display())]
        );
        let test_dir = format!(
            "-B {} root/{TESTDIR_PREFIX}j",
            tools.join("reap.py").display()
        );
        assert_eq!(res.cleanup.test_dir, test_dir);
        assert!(res.cleanup.test_dir_gone);
        assert_eq!(res.errors.len(), 1, "{:?}", res.errors);
    }

    /// The kernel reader is procstat's, pid for pid, on this test's own process and its child.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_kernel_reader_reads_this_process_and_its_child() {
        let mut child = sleeper();
        let own = std::process::id();
        let os: &dyn Os = &Kernel;
        let all = os.all_pids();
        let kids = os.children(own);
        let path = os.path(child.pid());
        let responsible = os.responsible(own);
        let read = os.read(own, false);
        child.end();
        assert!(all.unwrap().contains(&child.pid()));
        assert!(kids.unwrap().contains(&child.pid()));
        assert!(path.unwrap().ends_with("/sleep"));
        assert_eq!(responsible, procstat::responsible(own));
        assert!(responsible.unwrap() > 1);
        assert!(read.unwrap().threads >= 1);
    }

    /// Off macOS the kernel reader has no libproc to read, so every read fails loud and no
    /// process reads as alive.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn the_kernel_reader_fails_loud_off_macos() {
        let why = "per-process counters are read through macOS libproc; this host is not macOS";
        let own = std::process::id();
        let os: &dyn Os = &Kernel;
        assert_eq!(os.all_pids().unwrap_err(), why);
        assert_eq!(os.children(own).unwrap_err(), why);
        assert_eq!(os.path(own).unwrap_err(), why);
        assert_eq!(os.responsible(own).unwrap_err(), why);
        assert_eq!(os.read(own, false).err().unwrap(), why);
        assert_eq!(procstat::load_average().unwrap_err(), why);
        assert!(!procstat::alive(own));
    }

    #[test]
    fn a_summary_figure_is_rounded_or_says_unavailable() {
        assert_eq!(fmt(&Measured::Value(1.26), "%"), "1.3%");
        assert_eq!(fmt(&Measured::unavailable("x"), "%"), "unavailable");
    }

    #[test]
    fn a_command_ended_by_a_signal_has_no_exit_code() {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "kill -9 $$"]);
        let (code, _) = run_bounded(c, Duration::from_secs(10), "sh", None).unwrap();
        assert_eq!(code, -1);
        assert_eq!(secs(1.5), Duration::from_millis(1500));
    }

    use super::webdriver::tests::{NULL, SESSION, serve};

    fn driver(
        replies: Vec<&'static str>,
    ) -> (WebDriver, thread::JoinHandle<Vec<(String, String)>>) {
        let (port, server) = serve([vec![SESSION, NULL], replies].concat());
        let wd =
            WebDriver::open(&format!("http://127.0.0.1:{port}"), Duration::from_secs(5)).unwrap();
        (wd, server)
    }

    const BRIDGE: &str = r#"{"value":true}"#;
    const NO_BRIDGE: &str = r#"{"value":false}"#;

    /// The main window is the root page with the IPC bridge; a settings window is passed over.
    #[test]
    fn the_main_window_is_found_among_others() {
        let (wd, server) = driver(vec![
            r#"{"value":["settings","main"]}"#,
            NULL,
            r#"{"value":"http://localhost:1/settings"}"#,
            NULL,
            r#"{"value":"http://localhost:1/"}"#,
            BRIDGE,
        ]);
        main_window(&wd, Duration::from_secs(5), &Stop::private()).unwrap();
        let seen = server.join().unwrap();
        assert_eq!(seen[5].1, r#"{"handle":"main"}"#);
    }

    /// A main page whose bridge is not up yet is looked at again until it is.
    #[test]
    fn the_main_window_is_waited_for_until_its_bridge_is_up() {
        let (wd, server) = driver(vec![
            r#"{"value":["main"]}"#,
            NULL,
            r#"{"value":"http://localhost:1/"}"#,
            NO_BRIDGE,
            r#"{"value":["main"]}"#,
            NULL,
            r#"{"value":"http://localhost:1/"}"#,
            BRIDGE,
        ]);
        main_window(&wd, Duration::from_secs(5), &Stop::private()).unwrap();
        assert_eq!(server.join().unwrap().len(), 10);
    }

    /// The run's own command reaches the page as the INVOKE script's arguments, and the page's
    /// `ok` or `err` comes back as the answer or the error.
    #[test]
    fn a_command_is_sent_as_the_runs_own_and_its_answer_read() {
        let (wd, server) = driver(vec![
            r#"{"value":{"ok":5}}"#,
            r#"{"value":{"err":"no such terminal"}}"#,
            r#"{"value":{"neither":1}}"#,
        ]);
        let ok = invoke(&wd, "pty_end", json!({"id": 2}), None, json!({})).unwrap();
        let err = invoke(
            &wd,
            "pty_write",
            json!({}),
            Some("ls\r"),
            json!({"x-pty-id": "2"}),
        );
        let odd = invoke(&wd, "pty_end", json!({}), None, json!({}));
        let seen = server.join().unwrap();
        assert_eq!(ok, json!(5));
        assert!(
            format!("{:#}", err.unwrap_err()).contains("pty_write refused: \"no such terminal\"")
        );
        assert!(format!("{:#}", odd.unwrap_err()).contains("{\"neither\":1}"));
        let sent: Value = serde_json::from_str(&seen[2].1).unwrap();
        assert_eq!(sent["script"], json!(page::INVOKE));
        assert_eq!(sent["args"], json!(["pty_end", {"id": 2}, null, {}]));
        let sent: Value = serde_json::from_str(&seen[3].1).unwrap();
        assert_eq!(
            sent["args"],
            json!(["pty_write", {}, "ls\r", {"x-pty-id": "2"}])
        );
    }

    #[test]
    fn terminals_are_read_as_id_and_shell_and_a_bad_row_fails_loud() {
        let (wd, server) = driver(vec![
            r#"{"value":{"ok":[{"id":1,"shellPid":10},{"id":2,"shellPid":0,"name":null}]}}"#,
            r#"{"value":{"ok":[{"id":1}]}}"#,
            r#"{"value":{"ok":{"id":1}}}"#,
        ]);
        assert_eq!(sessions(&wd).unwrap(), vec![(1, 10), (2, 0)]);
        assert!(format!("{:#}", sessions(&wd).unwrap_err()).contains("lacks id or shellPid"));
        assert!(format!("{:#}", sessions(&wd).unwrap_err()).contains("not a list"));
        server.join().unwrap();
    }

    /// The key is sent once, and the list is read again until the new terminal's shell is up.
    #[test]
    fn a_terminal_opens_with_the_declared_key_and_is_waited_for() {
        let (wd, server) = driver(vec![
            r#"{"value":{"ok":[{"id":1,"shellPid":10}]}}"#,
            r#"{"value":{"handled":true,"tabs":1}}"#,
            r#"{"value":{"ok":[{"id":1,"shellPid":10},{"id":2,"shellPid":0}]}}"#,
            r#"{"value":{"ok":[{"id":1,"shellPid":10},{"id":2,"shellPid":20}]}}"#,
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let ctx = echo_ctx("j", &tmp.path().join("r.json"));
        let mut live = Live {
            wd: Some(wd),
            ..Default::default()
        };
        let t = open_terminal(&ctx, &mut live, true).unwrap();
        let seen = server.join().unwrap();
        assert_eq!((t.id, t.shell_pid, t.workload), (2, 20, true));
        assert_eq!(live.terminals.get(&20), Some(&2));
        let key: Value = serde_json::from_str(&seen[3].1).unwrap();
        assert_eq!(
            key["args"],
            json!([serde_json::to_value(&ctx.spec.open_key).unwrap()])
        );
        assert_eq!(seen.len(), 6);
    }

    #[test]
    fn a_key_that_opens_nothing_within_the_bound_fails_loud() {
        let (wd, server) = driver(vec![
            r#"{"value":{"ok":[]}}"#,
            r#"{"value":{"handled":false,"tabs":0}}"#,
            r#"{"value":{"ok":[]}}"#,
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let mut ctx = echo_ctx("j", &tmp.path().join("r.json"));
        ctx.spec.open_timeout_seconds = 0.000_001;
        let mut live = Live {
            wd: Some(wd),
            ..Default::default()
        };
        let err = format!("{:#}", open_terminal(&ctx, &mut live, false).unwrap_err());
        assert!(err.contains("opened no terminal"), "{err}");
        server.join().unwrap();
    }

    fn opened(id: u32, shell_pid: u32) -> OpenedTerminal {
        OpenedTerminal {
            id,
            shell_pid,
            workload: true,
            open_ms: 1,
        }
    }

    /// Closing a step ends each of its terminals, forgets only those, and fails on any it could
    /// not end.
    #[test]
    fn a_close_ends_the_steps_terminals_and_keeps_the_others_open() {
        let mut gone = sleeper();
        gone.end();
        let (wd, server) = driver(vec![
            r#"{"value":{"ok":null}}"#,
            r#"{"value":{"ok":null}}"#,
            r#"{"value":{"err":"no such terminal"}}"#,
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let ctx = echo_ctx("j", &tmp.path().join("r.json"));
        let mut live = Live {
            wd: Some(wd),
            open: vec![opened(1, gone.pid()), opened(2, gone.pid()), opened(9, 1)],
            ..Default::default()
        };
        let step = [opened(1, gone.pid()), opened(2, gone.pid())];
        let out = close_terminals(&ctx, &mut live, &step).unwrap();
        assert_eq!(out.ended, vec![1, 2]);
        assert!(out.shells_still_running.is_empty());
        assert_eq!(live.open, vec![opened(9, 1)]);
        let err = close_terminals(&ctx, &mut live, &[opened(9, gone.pid())]).unwrap_err();
        assert!(format!("{err:#}").contains("no such terminal"), "{err:#}");
        assert_eq!(live.open, vec![opened(9, 1)]);
        let seen = server.join().unwrap();
        let sent: Value = serde_json::from_str(&seen[3].1).unwrap();
        assert_eq!(sent["args"], json!(["pty_end", {"id": 2}, null, {}]));
    }

    #[test]
    fn no_main_window_within_the_bound_fails_loud() {
        let (wd, server) = driver(vec![
            r#"{"value":["settings"]}"#,
            NULL,
            r#"{"value":"http://localhost:1/settings"}"#,
        ]);
        let err = format!(
            "{:#}",
            main_window(&wd, Duration::ZERO, &Stop::private()).unwrap_err()
        );
        assert!(err.contains("no window shows the app's main page"), "{err}");
        server.join().unwrap();
    }
}
