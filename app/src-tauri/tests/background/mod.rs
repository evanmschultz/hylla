//! Starts the desktop app for a test WITHOUT taking the developer's front app.
//!
//! On macOS a binary exec'd straight from a test is not launched in the
//! background, and tao activates the app as it finishes launching: its window
//! jumps in front of whatever he is typing into. So the app is placed in a
//! minimal `.app` in the shared folder and launched with `open -g`, which the system
//! denies activation. Elsewhere it is spawned directly.
//!
//! Every suite that runs the app binary as the APP (a window, an event loop)
//! goes through [`launch`]. A suite that runs it as a server, the CLI or the
//! gate, or that refuses before the event loop exists, registers no app with
//! LaunchServices and may exec it directly; `background_launch.rs` holds that
//! list and fails on a suite in neither.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// `ps` by its full path: a suite's `PATH` may lead to another one.
const PS: &str = "/bin/ps";

/// Variables `open` must forward: it hands the app launchd's environment, not
/// this process's, and the app refuses a test launch it cannot recognise.
/// `HYLLA_LANE__DEV_URL` points a dev build at the front end a run serves: the
/// gate runs a front-end-only change on main's shared dev build.
const FORWARDED: [&str; 4] = [
    "PATH",
    "NEXTEST",
    "HYLLA_TEST_NO_REAL_DATA_DIR",
    "HYLLA_LANE__DEV_URL",
];

/// This package's dir as the test runner names it at run time. Never `env!`:
/// a test binary run from a nextest archive on another checkout (a front-end
/// change on main's prebuilt tests, `--workspace-remap`) must reach THAT
/// checkout's files, and the compiled-in path is the build's checkout.
pub fn manifest_dir() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .expect("cargo test and nextest set CARGO_MANIFEST_DIR when they run a test")
}

/// Kills the app however the test leaves, and removes the state macOS kept
/// under the wrapper's bundle id and, once nothing runs from it, the wrapper.
pub struct Reaped {
    /// None until the launched app is found; nothing is signalled before then.
    /// A test that sets it to None stops every later signal to the app.
    pub pid: Option<u32>,
    /// The app's own instance, found with `pid`: everything signalled to the
    /// app goes through it, never through the bare pid.
    found: Option<Proc>,
    /// Set when the app is this test's own child.
    child: Option<Child>,
    /// The launch wrapper and the bundle id macOS keeps the app's state under.
    wrapper: Option<(PathBuf, String)>,
    /// The HOME the app was given, and the one this launch made, if it made one.
    home: PathBuf,
    made_home: Option<PathBuf>,
    /// The data dir the caller gave the app, a folder of the test's own.
    data_dir: Option<PathBuf>,
    /// The thread that keeps the app's windows parked through the machine's
    /// declared window hook ([`keep_parked`]); stopped with the app.
    parker: Option<Parker>,
    /// The `open -W` that launched the app and waits for it to end; stopped
    /// with the app.
    waiter: Option<Child>,
    /// Where the app's stdout and stderr go, and whether this launch made the
    /// file, so the drop removes it.
    log: Option<PathBuf>,
    made_log: bool,
    /// What `open` itself wrote, kept apart from the app's output; removed
    /// by the drop.
    open_log: Option<PathBuf>,
    /// When the launch began, so its exit is looked for no further back.
    launched: Instant,
    /// The claim on the id ([`claim`]), let go only after the drop has ended
    /// the app: fields drop after [`Drop::drop`] runs.
    claim: Option<Claim>,
    /// The daemon pids the earlier launches of this id that handed it to
    /// this one ([`Reaped::hand_over`]) logged: their log is gone once this
    /// launch starts, and a daemon one of them started may still serve this
    /// launch's terminals.
    handed_daemons: Vec<u32>,
    quit_fixture: bool,
}

/// A launch's id, still claimed, handed to the next launch of the same id
/// ([`launch_held`]), with what that launch must end or remove for it.
pub struct HeldId {
    id: String,
    home: PathBuf,
    made_home: Option<PathBuf>,
    claim: Claim,
    daemons: Vec<u32>,
}

impl HeldId {
    /// The bundle id the next launch runs as.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The HOME the earlier launch's app was given.
    pub fn home(&self) -> &Path {
        &self.home
    }
}

impl Reaped {
    pub fn quit_fixture(&self) -> bool {
        self.quit_fixture
    }

    #[cfg(target_os = "macos")]
    pub fn confirm_quit_app_exit(&mut self, stop_first: bool) -> Result<(), String> {
        let found = self.found.clone().ok_or("app birth identity unavailable")?;
        if stop_first {
            self.stop();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while instance_present(&found.token).map_err(|e| e.to_string())? {
            if Instant::now() >= deadline {
                return Err("app exit not confirmed".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    pub fn forget_quit_bundle(&self) {
        if let Some(id) = self.bundle_id() {
            forget_bundle_state(&self.home, id);
        }
    }

    /// The HOME the app was given.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Leaves the app running and drops nothing else of the launch, as a run
    /// killed before its drop does; its claim goes, as a dead process's lock
    /// does.
    pub fn abandon(mut self) {
        drop(self.claim.take());
        std::mem::forget(self);
    }

    /// Gives this launch's id, still claimed, to the next launch of it, once
    /// its app has quit by itself. Nothing macOS keeps under the id is
    /// removed, the web view's store among it, so the next launch sees what
    /// this one's page stored. The claim never lapses between the two: a run
    /// of the same test in another lane that took it would replace the shared
    /// wrapper and, at its end, reap what runs from it.
    pub fn hand_over(mut self) -> HeldId {
        let (_, id) = self
            .wrapper
            .clone()
            .expect("only a background launch has an id to hand over");
        let claim = self
            .claim
            .take()
            .expect("a background launch holds its id until it ends");
        if let Some(parker) = self.parker.take() {
            parker.end();
        }
        if let Some(mut waiter) = self.waiter.take() {
            // It ends by itself once the app has; a kill that fails means it
            // already did.
            let _ = waiter.kill();
            let _ = waiter.wait();
        }
        let mut daemons = std::mem::take(&mut self.handed_daemons);
        daemons.extend(logged_daemon_pids(&self.output()));
        let held = HeldId {
            id,
            home: self.home.clone(),
            made_home: self.made_home.take(),
            claim,
            daemons,
        };
        std::mem::forget(self);
        held
    }

    /// The bundle id macOS keeps this launch's state under, when it has one.
    pub fn bundle_id(&self) -> Option<&str> {
        self.wrapper.as_ref().map(|(_, id)| id.as_str())
    }

    /// The `.app` this launch ran, when it ran one.
    pub fn wrapper_path(&self) -> Option<&Path> {
        self.wrapper.as_ref().map(|(path, _)| path.as_path())
    }

    /// Ends the app and waits for it, leaving what it wrote in place until
    /// the drop.
    pub fn stop(&mut self) {
        // Best effort throughout: the process may already be gone.
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        } else if let Some(found) = self.found() {
            end_pid(&found);
            // A second stop, from the drop, has nothing left to end.
            self.pid = None;
            self.found = None;
        }
        if let Some(parker) = self.parker.take() {
            parker.end();
        }
        if let Some(mut waiter) = self.waiter.take() {
            // It ends by itself once the app has; a kill that fails means it
            // already did.
            let _ = waiter.kill();
            let _ = waiter.wait();
        }
    }

    /// The app's own instance while `pid` still names it: a test that cleared
    /// `pid` has ended every signal to it.
    fn found(&self) -> Option<Proc> {
        self.found
            .clone()
            .filter(|found| Some(found.pid) == self.pid)
    }

    /// Ends the app at once with SIGKILL, as a crash or a force quit does: no
    /// handler of its own runs. Only the instance this launch found, running
    /// this launch's wrapper, is signalled: a pid the system gave to another
    /// process since is never touched.
    ///
    /// # Panics
    /// The launch had no wrapper, the app was never found, it ran another
    /// program, it is gone, or it outlives the signal by 10 s.
    pub fn kill_now(&mut self) {
        let wrapper = self
            .wrapper_path()
            .expect("only a background launch is killed this way");
        let exe = bounds(wrapper).exe;
        let found = self
            .found()
            .expect("the app was never found, so it cannot be killed");
        let pid = found.pid;
        assert!(
            found.exe == exe,
            "pid {pid} ran {}, not {}; it is not this test's to kill",
            found.exe.display(),
            exe.display()
        );
        assert!(
            found.alive(),
            "pid {pid} no longer runs {}; it is not this test's to kill",
            exe.display()
        );
        assert!(
            found.signal(Signal::Kill),
            "SIGKILL to the app ({pid}) was refused"
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while found.alive() {
            assert!(
                Instant::now() < deadline,
                "the app ({pid}) outlived SIGKILL"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        // Gone: a later stop has nothing to end.
        self.pid = None;
        self.found = None;
        self.stop();
    }

    pub fn alive(&mut self) -> bool {
        if let Some(child) = &mut self.child {
            return matches!(child.try_wait(), Ok(None));
        }
        self.found().is_some_and(|found| found.alive())
    }

    /// The exit code once the app has exited, when this process can observe
    /// it. `None` for a background launch: the app is launchd's child, and no
    /// API reports another parent's child's status.
    pub fn exit_code(&mut self) -> Option<Option<i32>> {
        let child = self.child.as_mut()?;
        child.try_wait().ok().flatten().map(|status| status.code())
    }

    /// What the app wrote to stdout and stderr so far: the only account of
    /// why a background launch ended, since its exit status goes to launchd.
    pub fn output(&self) -> String {
        match &self.log {
            Some(log) => match std::fs::read(log) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(e) => format!("<{} unreadable: {e}>", log.display()),
            },
            None => "<the caller sent the app's output nowhere>".to_owned(),
        }
    }

    /// Why the app is gone, for a panic message: its pid, how launchd saw it
    /// end, and what it wrote.
    pub fn exit_report(&self) -> String {
        let ended = match (self.bundle_id(), self.pid) {
            (Some(id), Some(pid)) => launchd_exit(id, pid, self.launched.elapsed()),
            _ => "<no background launch: launchd has no record of it>".to_owned(),
        };
        format!(
            "the app ({:?}) exited. launchd recorded:\n{ended}\nits stdout and stderr:\n{}",
            self.pid,
            self.output()
        )
    }
}

/// How launchd recorded the end of `pid`, launched as `id`: a signal and its
/// sender, or an exit reason such as a Gatekeeper block that kills the app
/// before it runs a line of its own and so leaves it nothing to write. Read
/// from the unified log as far back as the launch, `since` ago, retried for a
/// while: the entry can land after the death is seen.
#[cfg(target_os = "macos")]
fn launchd_exit(id: &str, pid: u32, since: Duration) -> String {
    // `log show --last` counts in whole minutes at the finest.
    let last = format!("{}m", since.as_secs() / 60 + 2);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let shown = Command::new("/usr/bin/log")
            .args(["show", "--last", &last, "--style", "compact", "--predicate"])
            .arg("process == \"launchd\" AND eventMessage CONTAINS \"exited\"")
            .output();
        match shown {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                let lines = exit_lines(&text, id, pid);
                if !lines.is_empty() {
                    return lines.join("\n");
                }
            }
            Ok(out) => {
                return format!(
                    "<log show failed, {}: {}>",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Err(e) => return format!("<log show could not run: {e}>"),
        }
        if Instant::now() > deadline {
            return "<nothing within 30s; launchd records no line for a clean exit>".to_owned();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The lines of `log show` output in which launchd says how the job `id`'s
/// process `pid` ended. The job label and pid are the line's prefix, which a
/// predicate on the message never sees, so both are matched here; a reused
/// pid of another job never matches.
pub fn exit_lines<'a>(text: &'a str, id: &str, pid: u32) -> Vec<&'a str> {
    let (job, process) = (format!("application.{id}."), format!("[{pid}]:]"));
    text.lines()
        .filter(|l| {
            l.contains(&job)
                && l.contains(&process)
                && (l.contains("exited due to") || l.contains("exit reason"))
        })
        .collect()
}

/// The label launchd runs an app from one wrapper under, up to its last part:
/// `application.<id>.<the wrapper folder's file number>.<its executable's>.`,
/// as the system log writes it. A wrapper made again holds new files, so the
/// label names one wrapper's apps alone, never an earlier launch of the same
/// id at the same path.
pub fn job_label(id: &str, wrapper: u64, exe: u64) -> String {
    format!("application.{id}.{wrapper}.{exe}.")
}

/// What the system log says of the apps launchd spawned under one job label
/// ([`job_record`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord<'a> {
    /// Each pid launchd spawned under the label, first spawned first.
    pub spawned: Vec<u32>,
    /// The first of them the system killed before it ran: its termination
    /// under the label came with the exec security-policy reason.
    pub killed: Option<u32>,
    /// Whether the log already holds an end of a spawned pid under the label:
    /// such a kill, a termination of any kind, or launchd saying it exited.
    /// Until one lands, a spawn alone proves nothing about how the app ended.
    pub ended: bool,
    /// Every line, in log order, on a spawned pid's spawn or end.
    pub lines: Vec<&'a str>,
}

/// Of `log show` output (compact style), what was recorded under the job label
/// `job` ([`job_label`]). A pid counts only once a line under that label names
/// it: launchd saying it spawned it (`Successfully spawned hylla-app[<pid>]` or
/// `xpcproxy spawned with pid <pid>`), or runningboardd reporting its
/// termination (`[app<label...>:<pid>] termination reported by launchd`),
/// since the log does not always keep launchd's spawn line. A pid another job
/// names never counts. It is then killed by the system when its termination
/// under the label is reported in namespace 9 (`OS_REASON_EXEC`) with code 8,
/// the reason launchd itself words as "Gatekeeper policy ... blocked
/// execution" (`termination reported by launchd (9, 8, `). Any other
/// termination, a TERM's `(2, 15, 15)` or another exec failure among them, is
/// no such kill. syspolicyd's `Terminating process due to Gatekeeper
/// rejection: <pid>` is kept for the report only: it names a pid alone and
/// also comes for an app that had already ended another way.
pub fn job_record<'a>(text: &'a str, job: &str) -> JobRecord<'a> {
    job_record_after(text, job, &[])
}

/// [`job_record`] of a try that follows others from the same wrapper: a try
/// after a kill runs the same files, so launchd gives it the same label, and
/// the read still holds the earlier tries. The pids those tries were
/// (`earlier`) are left out, so each try is judged by its own process alone.
pub fn job_record_after<'a>(text: &'a str, job: &str, earlier: &[u32]) -> JobRecord<'a> {
    let mut spawned: Vec<u32> = Vec::new();
    for line in text.lines().filter(|line| line.contains(job)) {
        let named = spawned_pid(line).or_else(|| terminated_pid(line));
        if let Some(pid) = named.filter(|pid| !spawned.contains(pid) && !earlier.contains(pid)) {
            spawned.push(pid);
        }
    }
    let launchd_says = |line: &str, pid: u32| {
        line.contains(job)
            && line.contains(&format!("[{pid}]:]"))
            && (line.contains("spawned") || line.contains("exited") || line.contains("exit reason"))
    };
    let terminated = |line: &str, pid: u32| {
        line.contains(job)
            && line.contains(&format!(":{pid}]"))
            && line.contains("termination reported by launchd")
    };
    // Only the termination under the label says why the app ended. A
    // syspolicyd line names a pid alone, and it also comes for an app that had
    // already ended another way, so it proves nothing by itself.
    let killed_by_system = |line: &str, pid: u32| {
        terminated(line, pid) && line.contains("termination reported by launchd (9, 8, ")
    };
    let exited = |line: &str, pid: u32| {
        line.contains(job)
            && line.contains(&format!("[{pid}]:]"))
            && (line.contains("exited") || line.contains("exit reason"))
    };
    let lines = text
        .lines()
        .filter(|line| {
            spawned.iter().any(|&pid| {
                launchd_says(line, pid) || terminated(line, pid) || gatekeeper_kill(line, pid)
            })
        })
        .collect();
    let killed = spawned
        .iter()
        .copied()
        .find(|&pid| text.lines().any(|line| killed_by_system(line, pid)));
    let ends = |pid: u32| {
        text.lines()
            .any(|line| terminated(line, pid) || exited(line, pid))
    };
    let ended = killed.is_some() || spawned.iter().any(|&pid| ends(pid));
    JobRecord {
        spawned,
        killed,
        ended,
        lines,
    }
}

/// The pid whose termination runningboardd reports on `line`
/// (`[app<label...(uid)>:<pid>] termination reported by launchd`).
fn terminated_pid(line: &str) -> Option<u32> {
    if !line.contains("termination reported by launchd") {
        return None;
    }
    let at = line.find(")>:")? + ")>:".len();
    let digits: String = line[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    line[at + digits.len()..]
        .starts_with(']')
        .then(|| digits.parse().ok())
        .flatten()
}

/// The pid launchd says it spawned on `line`, in either of its two forms.
fn spawned_pid(line: &str) -> Option<u32> {
    const FORMS: [&str; 2] = [
        "Successfully spawned hylla-app[",
        "xpcproxy spawned with pid ",
    ];
    FORMS.iter().find_map(|form| {
        let at = line.find(form)? + form.len();
        let digits: String = line[at..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    })
}

/// Whether `line` is syspolicyd terminating `pid` itself for a Gatekeeper
/// rejection, never a pid that only starts with the same digits.
fn gatekeeper_kill(line: &str, pid: u32) -> bool {
    let said = format!("Terminating process due to Gatekeeper rejection: {pid}");
    line.find(&said)
        .is_some_and(|at| matches!(line[at + said.len()..].chars().next(), None | Some(',')))
}

/// How one try's app ended, as far as the system log says ([`system_end`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEnd {
    /// The system killed this pid before it ran a line of its own. The pid is
    /// only named in a report: never signalled, captured or waited on.
    Killed(u32),
    /// launchd spawned the app, the log holds its end, and no line says the
    /// system killed it.
    NotKilled,
    /// The read failed, the log names no spawn under the label, or it names
    /// a spawn and no end yet.
    NotKnown,
}

/// [`SystemEnd`] of a read of the system log (`Err` with why it failed) for the
/// job label `job` ([`job_record`]).
pub fn system_end(read: Result<&str, &str>, job: &str) -> SystemEnd {
    system_end_after(read, job, &[])
}

/// [`system_end`] of a try that follows the tries whose pids are `earlier`
/// ([`job_record_after`]).
pub fn system_end_after(read: Result<&str, &str>, job: &str, earlier: &[u32]) -> SystemEnd {
    let Ok(text) = read else {
        return SystemEnd::NotKnown;
    };
    let record = job_record_after(text, job, earlier);
    match record.killed {
        Some(pid) => SystemEnd::Killed(pid),
        None if record.ended => SystemEnd::NotKilled,
        None => SystemEnd::NotKnown,
    }
}

/// The system log's account of one try's job, for the "NO PID" report: the
/// spawn and end lines found under its label `job` for this try's own pid,
/// never the pids of the earlier tries (`earlier`, as [`job_record_after`]
/// leaves them out), then the lines the id's other jobs left, which are never
/// read as this try's, or why the read failed.
pub fn system_log_report(read: Result<&str, &str>, job: &str, earlier: &[u32], id: &str) -> String {
    let text = match read {
        Ok(text) => text,
        Err(why) => return format!("the system log read failed: {why}"),
    };
    let record = job_record_after(text, job, earlier);
    let mut said = if record.lines.is_empty() {
        format!("launchd spawned nothing under {job}")
    } else {
        record.lines.join("\n")
    };
    if !record.spawned.is_empty() && !record.ended {
        said.push_str("\nno end of it reached the system log within the read");
    }
    let any_job = format!("application.{id}.");
    let others: Vec<&str> = text
        .lines()
        .filter(|line| {
            line.contains(&any_job)
                && !line.contains(job)
                && (line.contains("spawned")
                    || line.contains("exited")
                    || line.contains("termination reported by launchd"))
        })
        .collect();
    if !others.is_empty() {
        said.push_str("\nunder other jobs of the id:\n");
        said.push_str(&others.join("\n"));
    }
    said
}

/// The `log show` predicate the system log is read through for a try's end:
/// launchd's spawns and ends, runningboardd's terminations, and Gatekeeper's
/// kills.
#[cfg(target_os = "macos")]
const END_PREDICATE: &str = "(process == \"launchd\" AND (eventMessage CONTAINS \"spawned\" \
     OR eventMessage CONTAINS \"exited\" OR eventMessage CONTAINS \"exit reason\")) \
     OR (process == \"runningboardd\" \
     AND eventMessage CONTAINS \"termination reported by launchd\") \
     OR (process == \"syspolicyd\" AND eventMessage CONTAINS \"Gatekeeper rejection\")";

/// The most a gone app's launch spends on the system log, every read of it
/// together: every gone app pays one read, and one whose kill would change
/// what happens may wait up to this for its end to land.
#[cfg(target_os = "macos")]
const SYSTEM_LOG_WITHIN: Duration = Duration::from_secs(15);

/// The system log as far back as `opened`, through [`END_PREDICATE`], read
/// again every 500 ms until it holds an end of this try's app under the job
/// `job` ([`system_end_after`] is no longer `NotKnown`): the log can land
/// after `open` has seen the app gone. Every read together is bounded by
/// [`SYSTEM_LOG_WITHIN`]. When too little of it is left for another read,
/// the last text read is returned.
///
/// # Errors
/// `log show` could not run or failed, or a read ran past what was left of
/// the bound.
#[cfg(target_os = "macos")]
fn system_log_since(opened: Instant, job: &str, earlier: &[u32]) -> Result<String, String> {
    let deadline = Instant::now() + SYSTEM_LOG_WITHIN;
    loop {
        let within = deadline.saturating_duration_since(Instant::now());
        let out = log_show_within(opened.elapsed(), END_PREDICATE, within)?;
        if !out.status.success() {
            return Err(format!(
                "log show failed, {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let settled = system_end_after(Ok(&text), job, earlier) != SystemEnd::NotKnown;
        let pause = Duration::from_millis(500);
        if settled || Instant::now() + pause >= deadline {
            return Ok(text);
        }
        std::thread::sleep(pause);
    }
}

/// `log show` of the unified log as far back as `since` ago, through
/// `predicate`, ended once it runs past `within`. The process it ends is its
/// own child, still unwaited, so the pid cannot be another's.
///
/// # Errors
/// It could not start, could not be waited on, or ran past `within`.
#[cfg(target_os = "macos")]
fn log_show_within(
    since: Duration,
    predicate: &str,
    within: Duration,
) -> Result<std::process::Output, String> {
    use std::io::Read as _;
    // `log show --last` counts in whole minutes at the finest.
    let last = format!("{}m", since.as_secs() / 60 + 2);
    let mut child = Command::new("/usr/bin/log")
        .args(["show", "--last", &last, "--style", "compact", "--predicate"])
        .arg(predicate)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("log show could not run: {e}"))?;
    // Read beside the wait, so a full pipe never holds it up.
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let out = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let err = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + within;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                // A kill that fails means it ended just now; the readers end
                // once its pipes close.
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("log show gave nothing within {within:?}"));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("log show could not be waited on: {e}"));
            }
        }
    };
    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

#[cfg(not(target_os = "macos"))]
fn launchd_exit(_id: &str, _pid: u32, _since: Duration) -> String {
    "<no launchd here>".to_owned()
}

/// One process instance as the kernel knows it: its audit token. `0[5]` is the
/// pid and `0[7]` the instance's version, which a new process on the same pid,
/// or an exec, changes. A signal sent through it reaches that instance or
/// nothing: this launcher runs beside the developer's own app and its session
/// daemon, and a bare pid may since name one of them.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token(pub [u32; 8]);

impl Token {
    /// The pid the token names.
    pub fn pid(&self) -> u32 {
        self.0[5]
    }
}

/// The signals this launcher ends a process with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
}

#[cfg(target_os = "macos")]
mod kernel {
    #![allow(non_camel_case_types, non_upper_case_globals)]

    use super::Token;

    pub type mach_port_name_t = libc::c_uint;

    /// `task_info` flavor for the audit token, from `mach/task_info.h`.
    pub const TASK_AUDIT_TOKEN: libc::task_flavor_t = 15;
    /// Its size in naturals: `sizeof(audit_token_t) / sizeof(natural_t)`.
    pub const TASK_AUDIT_TOKEN_COUNT: libc::mach_msg_type_number_t = 8;

    extern "C" {
        /// This task's own port, which `mach_task_self()` reads.
        pub static mach_task_self_: libc::mach_port_t;
        /// From `mach/mach_traps.h`.
        pub fn task_name_for_pid(
            target_tport: mach_port_name_t,
            pid: libc::c_int,
            tn: *mut mach_port_name_t,
        ) -> libc::kern_return_t;
        /// From `mach/mach_port.h`.
        pub fn mach_port_deallocate(
            task: libc::mach_port_t,
            name: mach_port_name_t,
        ) -> libc::kern_return_t;
        /// From `libproc.h`: `sig` to the instance `audittoken` names, or
        /// `ESRCH` when no process is that instance now.
        pub fn proc_signal_with_audittoken(audittoken: *mut Token, sig: libc::c_int)
            -> libc::c_int;
    }
}

/// The token of the process `pid` names now; `None` when it names none this
/// process can see: it is gone, or not ours to see.
#[cfg(target_os = "macos")]
pub fn token_of(pid: u32) -> Option<Token> {
    let raw = libc::c_int::try_from(pid).ok()?;
    let mut name: kernel::mach_port_name_t = 0;
    // SAFETY: `name` is a valid place for the port the call returns, and the
    // task port read is this process's own, set before `main`.
    let got = unsafe { kernel::task_name_for_pid(kernel::mach_task_self_, raw, &mut name) };
    if got != 0 {
        return None;
    }
    let mut token = Token([0; 8]);
    let mut count = kernel::TASK_AUDIT_TOKEN_COUNT;
    // SAFETY: `token` holds the eight naturals `count` says, and `name` is the
    // live name port the call above returned.
    let read = unsafe {
        libc::task_info(
            name,
            kernel::TASK_AUDIT_TOKEN,
            token.0.as_mut_ptr().cast(),
            &mut count,
        )
    };
    // SAFETY: `name` is a right this function holds, released once here.
    unsafe { kernel::mach_port_deallocate(kernel::mach_task_self_, name) };
    (read == 0 && count == kernel::TASK_AUDIT_TOKEN_COUNT && token.pid() == pid).then_some(token)
}

#[cfg(not(target_os = "macos"))]
pub fn token_of(_pid: u32) -> Option<Token> {
    None
}

/// Sends `sig` to the instance `token` names: `Ok(true)` once delivered,
/// `Ok(false)` when no process is that instance now (the kernel's `ESRCH`),
/// `Err` for any other refusal.
#[cfg(target_os = "macos")]
pub fn signal_token(token: &Token, sig: Signal) -> std::io::Result<bool> {
    let number = match sig {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    probe_or_signal(token, number)
}

/// Whether the instance `token` names still runs. A pid reused by a new
/// process that is itself exiting reads as present: the caller only waits on,
/// within its own limit.
#[cfg(target_os = "macos")]
pub fn instance_present(token: &Token) -> std::io::Result<bool> {
    let pid = i32::try_from(token.pid())
        .ok()
        .filter(|&p| p > 1)
        .ok_or_else(|| std::io::Error::other("invalid launch pid"))?;
    if let Some(present) = present_by_reread(token, token_of(token.pid())) {
        return Ok(present);
    }
    // A denied task-name read does not prove exit. Signal zero via kill only
    // queries the pid; ESRCH here proves the original instance cannot remain.
    if unsafe { libc::kill(pid, 0) } == -1 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            return Ok(false);
        }
        return Err(err);
    }
    // An instance that is ending, or has ended and is not yet reaped, has no
    // task to read, and kill still finds it: the process table says which.
    if let Some(present) = ps_stat(pid).as_deref().and_then(present_by_stat) {
        return Ok(present);
    }
    // The pid may have been reaped and taken by a new process since the
    // first read; that one's identity names another lifetime.
    if let Some(present) = present_by_reread(token, token_of(token.pid())) {
        return Ok(present);
    }
    Err(std::io::Error::other(
        "pid exists but its instance identity is unreadable",
    ))
}

/// What `ps -o stat=` printed for `pid`, empty when no process has it now
/// (`ps` then ends 1 and says nothing); `None` for any other failure.
#[cfg(target_os = "macos")]
fn ps_stat(pid: libc::c_int) -> Option<String> {
    let out = Command::new(PS)
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let none_there = out.status.code() == Some(1) && out.stdout.is_empty() && out.stderr.is_empty();
    (out.status.success() || none_there).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether the instance `token` names is the one at its pid now, from a read
/// of that pid's identity: `None` when the read failed. Credentials can
/// change within one lifetime; the kernel's pidversion distinguishes two
/// lifetimes at one pid without signalling either.
pub fn present_by_reread(token: &Token, now: Option<Token>) -> Option<bool> {
    now.map(|now| now.0[7] == token.0[7])
}

/// Whether the instance a pid held is still present, from what `ps -o stat=`
/// said of that pid once its identity could not be read: `None` when that
/// does not settle it. No process there, or a zombie (`Z`), holds the pid,
/// so the instance is gone. One trying to exit (`E`) is still there.
pub fn present_by_stat(stat: &str) -> Option<bool> {
    let stat = stat.trim();
    if stat.is_empty() || stat.starts_with('Z') {
        Some(false)
    } else if stat.contains('E') {
        Some(true)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn probe_or_signal(token: &Token, number: i32) -> std::io::Result<bool> {
    let mut token = *token;
    // SAFETY: `token` is a whole audit token on this stack, which the call
    // only reads.
    let sent = unsafe { kernel::proc_signal_with_audittoken(&mut token, number) };
    let code = match sent {
        0 => return Ok(true),
        -1 => std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
        code => code,
    };
    if code == libc::ESRCH {
        Ok(false)
    } else {
        Err(std::io::Error::from_raw_os_error(code))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn signal_token(_token: &Token, _sig: Signal) -> std::io::Result<bool> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "a signal bound to a process instance is macOS's",
    ))
}

/// The path of the file the process `pid` names runs, while one does.
#[cfg(target_os = "macos")]
fn path_of(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt as _;
    let raw = libc::c_int::try_from(pid).ok()?;
    let mut buf = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let size = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is writable for the `size` bytes passed.
    let n = unsafe { libc::proc_pidpath(raw, buf.as_mut_ptr().cast(), size) };
    let n = usize::try_from(n)
        .ok()
        .filter(|n| *n > 0 && *n <= buf.len())?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..n])))
}

#[cfg(not(target_os = "macos"))]
fn path_of(_pid: u32) -> Option<PathBuf> {
    None
}

/// A process this launcher may signal: one instance, known by its token, and
/// the file it runs, resolved, inside folders of this launcher's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub token: Token,
    pub exe: PathBuf,
}

impl Proc {
    /// The process `pid` names now, once the file it runs is shown inside
    /// `shared`, the folder of test apps.
    ///
    /// # Errors
    /// It runs a file outside `shared`: not this launcher's, so never
    /// signalled.
    pub fn capture(pid: u32, shared: &Path) -> Result<Option<Proc>, String> {
        Self::capture_in(pid, &[shared.to_path_buf()])
    }

    /// [`Proc::capture`] against several folders, each resolved first.
    /// `Ok(None)` when `pid` names no process, or names another instance by
    /// the second look than by the first: there is nothing of that one left
    /// to end.
    ///
    /// # Errors
    /// It runs a file outside every one of `roots`.
    pub fn capture_in(pid: u32, roots: &[PathBuf]) -> Result<Option<Proc>, String> {
        let Some(token) = token_of(pid) else {
            return Ok(None);
        };
        let Some(exe) = path_of(pid) else {
            return Ok(None);
        };
        // The same instance both times holds `pid` all the way between, so
        // the path read is that instance's.
        if token_of(pid) != Some(token) {
            return Ok(None);
        }
        let exe = resolved(&exe);
        let roots: Vec<PathBuf> = roots
            .iter()
            .filter_map(|root| std::fs::canonicalize(root).ok())
            .collect();
        if pid > 1 && roots.iter().any(|root| inside(&exe, root)) {
            Ok(Some(Proc { pid, token, exe }))
        } else {
            Err(format!(
                "pid {pid} runs {}, outside {roots:?}: not this launcher's to signal",
                exe.display()
            ))
        }
    }

    /// Whether this very instance still runs.
    pub fn alive(&self) -> bool {
        token_of(self.pid) == Some(self.token)
    }

    /// Sends `sig` to this instance alone; whether it was delivered. A refusal
    /// other than "gone" is said on stderr, never raised: teardown calls this.
    pub fn signal(&self, sig: Signal) -> bool {
        signal_token(&self.token, sig).unwrap_or_else(|e| {
            eprintln!("{sig:?} to {self:?} was refused: {e}");
            false
        })
    }
}

/// Whether `path` lies under `root` as a path, never as a string prefix:
/// `/x/a` holds `/x/a/b`, never `/x/ab`, and never itself.
fn inside(path: &Path, root: &Path) -> bool {
    path.is_absolute() && root.is_absolute() && path.starts_with(root) && path != root
}

/// A wrapper's own paths, each resolved and shown inside the shared folder:
/// the only keys a process is matched by before it is signalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bounds {
    /// The shared folder of test apps, resolved.
    pub shared: PathBuf,
    /// The wrapper itself.
    pub wrapper: PathBuf,
    /// Its `Contents/MacOS`, where the app and its daemon's program sit.
    pub macos: PathBuf,
    /// The app's program.
    pub exe: PathBuf,
}

/// [`Bounds`] of `wrapper` in `shared`.
///
/// # Errors
/// `shared` does not resolve, or the wrapper, its `Contents/MacOS` or its
/// program resolves anywhere but its own place under it: a link there would
/// make a match name a process that is not this launch's, outside the shared
/// folder or in another test's wrapper.
pub fn wrapper_bounds(wrapper: &Path, shared: &Path) -> Result<Bounds, String> {
    let shared = std::fs::canonicalize(shared)
        .map_err(|e| format!("resolve the shared folder {}: {e}", shared.display()))?;
    // Each path must resolve to its own place under the shared folder, with
    // no link on the way: a link out names a process that is no test app's,
    // and a link into another wrapper names another test's.
    let name = wrapper
        .file_name()
        .ok_or_else(|| format!("{} names no wrapper", wrapper.display()))?;
    let own = shared.join(name);
    let check = |path: &Path, own: PathBuf| {
        let real = resolved(path);
        if real == own && inside(&real, &shared) {
            Ok(real)
        } else {
            Err(format!(
                "{} resolves to {}, not to its own place {} in the shared folder {}: \
                 refusing to match or signal anything by it",
                path.display(),
                real.display(),
                own.display(),
                shared.display()
            ))
        }
    };
    let macos = wrapper.join("Contents/MacOS");
    let exe = check(
        &macos.join("hylla-app"),
        own.join("Contents/MacOS/hylla-app"),
    )?;
    let macos = check(&macos, own.join("Contents/MacOS"))?;
    let wrapper = check(wrapper, own)?;
    Ok(Bounds {
        shared,
        wrapper,
        macos,
        exe,
    })
}

/// [`wrapper_bounds`] of `wrapper` in the [`shared_dir`].
///
/// # Panics
/// A path of the wrapper resolves outside it.
fn bounds(wrapper: &Path) -> Bounds {
    wrapper_bounds(wrapper, shared_dir()).unwrap_or_else(|why| panic!("{why}"))
}

// Teardown must not copy arbitrary child output into the test runner's log.
const POLICY_LOG_BYTES: usize = 1024 * 1024;
const POLICY_LINE_BYTES: usize = 1024;

fn policy_readback(text: &str) -> Option<String> {
    for error in [
        "AppKit is read only on the main thread",
        "AppKit has no NSApplication",
        "NSApplication has no shared application",
    ] {
        if text == format!("Err({error:?})") {
            return Some(format!("Err({error:?})"));
        }
    }
    let rest = text.strip_prefix("Ok(ReadBack { policy: ")?;
    let (policy, menu) = rest.split_once(", menu_items: ")?;
    let policy: isize = policy.parse().ok()?;
    let menu = menu.strip_suffix(" })")?;
    let menu = if menu == "None" {
        "None".to_owned()
    } else {
        let items: isize = menu
            .strip_prefix("Some(")?
            .strip_suffix(')')?
            .parse()
            .ok()?;
        format!("Some({items})")
    };
    let canonical = format!("Ok(ReadBack {{ policy: {policy}, menu_items: {menu} }})");
    (canonical == text).then_some(canonical)
}

fn policy_record(line: &str) -> Option<String> {
    let rest = line.strip_prefix("focus: native-policy position=")?;
    let (position, rest) = rest.split_once(' ')?;
    let prefix = format!("focus: native-policy position={position}");
    if position == "run-ready" {
        let rest = rest.strip_prefix("identifier=")?;
        let (identifier, rest) = rest.split_once(" main_thread=")?;
        if identifier.is_empty()
            || !identifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return None;
        }
        let (main, read) = rest.split_once(" read=")?;
        let main: bool = main.parse().ok()?;
        let read = policy_readback(read)?;
        return Some(format!(
            "{prefix} identifier={identifier} main_thread={main} read={read}"
        ));
    }
    // A later try of the release names its number: 1 and up, written as the
    // app prints it, so no other text passes as one.
    let (prefix, rest) = match position {
        "hold-before-run" | "release-in-setup" => (prefix, rest),
        "release-retry" => {
            let (text, rest) = rest.strip_prefix("attempt=")?.split_once(' ')?;
            let attempt: u32 = text.parse().ok()?;
            if attempt == 0 || attempt.to_string() != text {
                return None;
            }
            (format!("{prefix} attempt={attempt}"), rest)
        }
        _ => return None,
    };
    let rest = rest.strip_prefix("requested=")?;
    let (requested, rest) = rest.split_once(' ')?;
    if !matches!(requested, "Prohibited" | "Regular") {
        return None;
    }
    if let Some(rest) = rest.strip_prefix("main_thread=") {
        let (main, rest) = rest.split_once(" thread=ThreadId(")?;
        let main: bool = main.parse().ok()?;
        let (thread, before) = rest.split_once(") before=")?;
        let thread: u64 = thread.parse().ok()?;
        if thread == 0 {
            return None;
        }
        let before = policy_readback(before)?;
        Some(format!("{prefix} requested={requested} main_thread={main} thread=ThreadId({thread}) before={before}"))
    } else {
        let rest = rest.strip_prefix("accepted=")?;
        let (accepted, rest) = rest.split_once(" main_thread=")?;
        let accepted: bool = accepted.parse().ok()?;
        let (main, rest) = rest.split_once(" is_running=")?;
        let main: bool = main.parse().ok()?;
        let (running, immediate) = rest.split_once(" immediate=")?;
        let running: bool = running.parse().ok()?;
        let immediate = policy_readback(immediate)?;
        Some(format!("{prefix} requested={requested} accepted={accepted} main_thread={main} is_running={running} immediate={immediate}"))
    }
}

/// Only validated native-policy records may leave the mixed child log.
/// Bounds and read failures report no child content or paths.
pub fn forward_native_policy(
    mut input: impl std::io::Read,
    output: &mut impl std::io::Write,
) -> std::io::Result<()> {
    let mut chunk = [0_u8; 4096];
    let mut line = Vec::with_capacity(POLICY_LINE_BYTES);
    let mut total = 0;
    loop {
        let available = chunk.len().min(POLICY_LOG_BYTES + 1 - total);
        let n = match input.read(&mut chunk[..available]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                return writeln!(
                    output,
                    "native-policy forwarding: read-error; diagnostics incomplete"
                )
            }
        };
        for &byte in &chunk[..n] {
            total += 1;
            if total > POLICY_LOG_BYTES || (byte != b'\n' && line.len() == POLICY_LINE_BYTES) {
                return writeln!(
                    output,
                    "native-policy forwarding: overflow; diagnostics incomplete"
                );
            }
            if byte == b'\n' {
                if let Ok(text) = std::str::from_utf8(&line) {
                    if let Some(record) = policy_record(text) {
                        writeln!(output, "{record}")?;
                    }
                }
                line.clear();
            } else {
                line.push(byte);
            }
        }
        if n == 0 {
            if let Ok(text) = std::str::from_utf8(&line) {
                if let Some(record) = policy_record(text) {
                    writeln!(output, "{record}")?;
                }
            }
            return Ok(());
        }
    }
}

pub fn require_launch_executable(id: &str, pid: u32, actual: &Path, expected: &Path) {
    assert!(
        actual == expected,
        "{id} is listed as pid {pid}, which runs {}, not this launch's {}; refusing",
        actual.display(),
        expected.display()
    );
}

impl Drop for Reaped {
    fn drop(&mut self) {
        // Best effort throughout: a drop cannot fail.
        self.stop();
        if let Some(log) = &self.log {
            use std::io::Write as _;
            let stderr = std::io::stderr();
            let mut output = stderr.lock();
            // A broken runner pipe must never cause a second panic in teardown.
            let _ = match std::fs::File::open(log) {
                Ok(input) => forward_native_policy(input, &mut output),
                Err(_) => writeln!(
                    output,
                    "native-policy forwarding: read-error; diagnostics incomplete"
                ),
            };
        }
        if let Some((wrapper, id)) = &self.wrapper {
            let plan = teardown(self.quit_fixture);
            // The app's terminal-session daemon outlives the app by design, so
            // it is ended here whether or not the app still runs: a quit
            // fixture's too, also when its test failed before its own checked
            // stop.
            // Only this launch's own daemons are ended: those its app (or an
            // earlier launch that handed it the id) logged, and the one that
            // serves its own data dir's socket. Never every process run from
            // the wrapper: the wrapper path is shared by every lane's run of
            // this test, so that would reach another run's daemon. Each is
            // ended only when the file it runs is inside this launch's own
            // folders, so a pid the system gave to another process since, and
            // nothing of the developer's, is ever reached.
            // Resolved, as the kernel names a process's file. The wrapper
            // counts only once it resolves inside the shared folder.
            if plan.end_daemons {
                let mut roots = Vec::new();
                match wrapper_bounds(wrapper, shared_dir()) {
                    Ok(bounds) => roots.push(bounds.wrapper),
                    Err(why) => {
                        eprintln!("reaping {id}: no daemon is matched by its wrapper: {why}")
                    }
                }
                roots.extend(self.made_home.as_deref().map(resolved));
                roots.extend(self.data_dir.clone());
                let mut evidence = self.handed_daemons.clone();
                evidence.extend(logged_daemon_pids(&self.output()));
                evidence.extend(self.data_dir.as_deref().and_then(serving_daemon));
                let (ours, foreign) =
                    own_daemons(evidence, &mut |pid| Proc::capture_in(pid, &roots));
                for (pid, why) in foreign {
                    eprintln!(
                        "daemon pid {pid}, named by this launch's log or data dir, is no longer \
                     this launch's ({why}); left running"
                    );
                }
                if !ours.is_empty() {
                    eprintln!(
                        "reaping {id}: TERM to its own daemons {ours:?} (from {}); KILL to \
                     one still running 10s after",
                        wrapper.display()
                    );
                }
                end_all(&ours);
            }
            // The copy goes with the claim ([`Claim::remove_copy_on_drop`])
            // once nothing runs from it: every launch copies anew anyway
            // ([`wrap_in`]), and a kept one fills the shared folder. One
            // still in use is left for the next run's sweep ([`sweep_copies`]).
            if plan.remove_copy {
                if let Some(claim) = self.claim.as_mut() {
                    claim.remove_copy_on_drop();
                }
            }
            // A quit fixture's test releases this itself, once its daemon is
            // proved gone ([`Reaped::forget_quit_bundle`]): when that test
            // fails, what macOS kept under the fixture's HOME is the evidence.
            if plan.forget_bundle_state {
                forget_bundle_state(&self.home, id);
            }
        }
        if let Some(home) = &self.made_home {
            let _ = std::fs::remove_dir_all(home);
        }
        if let (true, Some(log)) = (self.made_log, &self.log) {
            let _ = std::fs::remove_file(log);
        }
        if let Some(log) = &self.open_log {
            let _ = std::fs::remove_file(log);
        }
    }
}

/// The name of the daemon's own program, which a wrapper carries beside the
/// app's executable as the bundle does.
pub const DAEMON_PROGRAM: &str = "hylla-sessions";

/// How long a new executable file may take to start for the first time. Before
/// its first run macOS checks each new file, one at a time, and a wrapper's
/// executable is new at every launch ([`wrap_in`]): under a whole real-app
/// tier the queue of files waiting to be checked is many launches long.
pub const FIRST_START: Duration = Duration::from_secs(60);

/// Runs `exe` once with `args`, a command that does nothing and ends, and waits
/// up to [`FIRST_START`] for it to end well. A test that times a program's own
/// start runs this first, so the time macOS takes to check a new file is paid
/// here, under the bound every launch has, and never counted as the program's.
pub fn admit(exe: &Path, args: &[&str]) {
    let started = Instant::now();
    let mut run = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("run {}: {e}", exe.display()));
    let deadline = started + FIRST_START;
    loop {
        if let Some(status) = run.try_wait().expect("wait on the first run") {
            assert!(
                status.success(),
                "{} {args:?} ended {status} on its first run",
                exe.display()
            );
            eprintln!(
                "{} first ran and ended in {:?}",
                exe.display(),
                started.elapsed()
            );
            return;
        }
        if Instant::now() >= deadline {
            // Best effort: a kill or wait that fails leaves nothing more to do.
            let _ = run.kill();
            let _ = run.wait();
            panic!(
                "{} {args:?} did not end within {FIRST_START:?} of its first run",
                exe.display()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Pids of every process running a file inside `wrapper`, whatever its name:
/// its daemon program, its app executable as an older build ran the daemon,
/// or any other file this launch put there. Called once the app has ended.
/// A list to read, never to signal: the launcher signals only a [`Proc`]
/// matched within [`Bounds`].
pub fn daemon_pids(wrapper: &Path) -> Vec<u32> {
    pids_under(&resolved(&wrapper.join("Contents/MacOS")))
}

/// Pids of every process running a file inside `dir`, taken as resolved.
fn pids_under(dir: &Path) -> Vec<u32> {
    let (ours, _) = owned_by(&running(), &[dir.to_path_buf()]);
    ours
}

/// Of `table`, (pid, the file it runs), the pids that run the wrapper's app
/// executable `exe` (resolved) as an app: never its daemon program, a pid in
/// `handed` (the daemons an earlier launch handed over), or one `is_daemon`
/// says is the daemon run as the app's executable, as an older build ran it.
/// Each of those runs from the wrapper beside a relaunch by design.
pub fn apps_from_wrapper(
    table: &[(u32, String)],
    exe: &Path,
    handed: &[u32],
    is_daemon: impl Fn(u32) -> bool,
) -> Vec<u32> {
    let want = exe.to_string_lossy();
    table
        .iter()
        .filter(|(pid, comm)| *comm == want && !handed.contains(pid))
        .map(|(pid, _)| *pid)
        .filter(|pid| !is_daemon(*pid))
        .collect()
}

/// Pids whose executable is exactly `exe`, taken as resolved.
fn pids_at(exe: &Path) -> Vec<u32> {
    let want = exe.to_string_lossy();
    running()
        .into_iter()
        .filter_map(|(pid, comm)| (comm == want).then_some(pid))
        .collect()
}

/// Pids whose executable is exactly `exe`, never a prefix or substring match.
/// `exe` is resolved first: `ps` gives the path a process was started from,
/// and LaunchServices starts a bundle from its resolved path (macOS's `/var`
/// is `/private/var`), so a path reached through a link would never match the
/// app it names. A list to read, never to signal, as [`daemon_pids`] is.
pub fn pids_running(exe: &Path) -> Vec<u32> {
    pids_at(&resolved(exe))
}

/// `path` with every link resolved. When it no longer exists, its nearest
/// existing folder is resolved and the rest joined as given: a link in a folder
/// that still exists is followed all the same.
fn resolved(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if parent != path => resolved(parent).join(name),
        _ => path.to_path_buf(),
    }
}

/// Every process as (pid, the path of the file it runs).
///
/// # Panics
/// `ps` could not run or failed: an empty table would read as nothing running.
fn running() -> Vec<(u32, String)> {
    process_table().unwrap_or_else(|why| panic!("{why}"))
}

/// [`running`], or why `ps` gave no table, for a caller that must not panic.
fn process_table() -> Result<Vec<(u32, String)>, String> {
    let out = Command::new(PS)
        .args(["-axww", "-o", "pid=,comm="])
        .output()
        .map_err(|e| format!("run ps: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "ps ended {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, comm) = line.trim_start().split_once(' ')?;
            Some((pid.parse().ok()?, comm.trim().to_owned()))
        })
        .collect())
}

/// Whether a process's command line (`ps -o args=`) is the terminal-session
/// daemon run as the app's own executable, as an older build ran it: an app's
/// executable that is not an app.
pub fn runs_as_daemon(args: &str) -> bool {
    args.split_whitespace()
        .any(|arg| arg == hylla_sessions::serve::APP_ARG)
}

/// The command line `pid` runs, while it runs.
fn args_of(pid: u32) -> Option<String> {
    let out = Command::new(PS)
        .args(["-ww", "-o", "args=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let args = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !args.is_empty()).then_some(args)
}

/// Of `candidates`, (pid, the file it runs), the pids whose file lies inside
/// one of `roots`, and the rest. Inside means under the folder as a path, never
/// as a string prefix: `/x/a` holds `/x/a/b`, never `/x/ab`.
pub fn owned_by(candidates: &[(u32, String)], roots: &[PathBuf]) -> (Vec<u32>, Vec<(u32, String)>) {
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for (pid, exe) in candidates {
        let path = Path::new(exe);
        if *pid > 1 && roots.iter().any(|root| inside(path, root)) {
            ours.push(*pid);
        } else {
            theirs.push((*pid, exe.clone()));
        }
    }
    (ours, theirs)
}

/// What a launch's drop does with what the launch leaves, beyond stopping its
/// app ([`teardown`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Teardown {
    /// End the daemons its own evidence names ([`own_daemons`]).
    pub end_daemons: bool,
    /// Remove its copy once nothing runs from it.
    pub remove_copy: bool,
    /// Remove what macOS kept under its bundle id ([`forget_bundle_state`]).
    pub forget_bundle_state: bool,
}

/// What a launch's drop does, by whether the launch is a quit fixture's. Its
/// daemons and its copy go for every launch: a daemon left running holds the
/// copy, and the shared folder fills. A quit fixture keeps its bundle state:
/// its test releases that once the daemon is proved gone, and keeps it as
/// evidence when the test fails.
pub fn teardown(quit_fixture: bool) -> Teardown {
    Teardown {
        end_daemons: true,
        remove_copy: true,
        forget_bundle_state: !quit_fixture,
    }
}

/// Of the daemon pids a launch's own evidence names (`evidence`: what its
/// app logged, what an earlier launch handed it, and what serves its data
/// dir's socket), each once, the instances `capture` finds still running a
/// file of this launch's own, and the pids it refused, with why: those run a
/// file outside the launch's folders and are another process now, never
/// signalled. A pid that names no process is in neither: there is nothing
/// left to end. Whether the app still runs plays no part.
pub fn own_daemons<P>(
    mut evidence: Vec<u32>,
    capture: &mut dyn FnMut(u32) -> Result<Option<P>, String>,
) -> (Vec<P>, Vec<(u32, String)>) {
    evidence.sort_unstable();
    evidence.dedup();
    let (mut ours, mut foreign) = (Vec::new(), Vec::new());
    for pid in evidence {
        match capture(pid) {
            Ok(Some(found)) => ours.push(found),
            Ok(None) => {}
            Err(why) => foreign.push((pid, why)),
        }
    }
    (ours, foreign)
}

/// The pid of the daemon serving the terminal-session socket in `data_dir`, a
/// folder of this launch's own, when one answers.
fn serving_daemon(data_dir: &Path) -> Option<u32> {
    let socket = data_dir.join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    hylla_sessions::identify(&socket, Duration::from_secs(2))
        .ok()
        .map(|identity| identity.pid)
}

/// The pids the app's own log says it started a terminal-session daemon as,
/// or moved its terminals to, or found its terminals moved to.
pub fn logged_daemon_pids(log: &str) -> Vec<u32> {
    const SAID: [&str; 3] = [
        "terminal sessions: started daemon pid ",
        "to this version's terminal service, pid ",
        "the move to this version finished in pid ",
    ];
    let mut pids = Vec::new();
    for said in SAID {
        for (at, _) in log.match_indices(said) {
            let digits: String = log[at + said.len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(pid) = digits.parse() {
                pids.push(pid);
            }
        }
    }
    pids
}

/// One step of forgetting what macOS kept for a launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forget {
    /// A program and its arguments.
    Run(Vec<String>),
    RemoveDir(PathBuf),
    RemoveFile(PathBuf),
}

/// The prefix of every id [`launch`] mints.
const LAUNCH_ID_PREFIX: &str = "app.hylla.test.bg-";

/// Ids [`launch`] mints, and the only ones a cleanup acts on: `defaults
/// delete` takes any domain, and a wrong one is another app's settings.
pub fn is_launch_id(id: &str) -> bool {
    id.strip_prefix(LAUNCH_ID_PREFIX).is_some_and(|n| {
        !n.is_empty()
            && n.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// The folder under the declared build-scratch root that holds every lane's
/// launch wrappers: one app per test on the whole machine, whichever lane or
/// build dir launches it.
pub const SHARED_DIR: &str = "hylla-test-apps";

/// How long a launch waits for another lane's run of the same test to end.
/// Past it the launch fails, naming the holder: a wait never goes unsaid.
pub const CLAIM_WAIT: Duration = Duration::from_secs(300);

/// How often a waiting launch says it is still waiting.
const CLAIM_REPORT: Duration = Duration::from_secs(15);

/// Where a launch's wrapper goes, and the id it runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub id: String,
    pub dir: PathBuf,
}

/// The [`Site`] of launch `n` of `test` in suite `binary`. The id is the same
/// on every run of the same test, so the Dock and LaunchServices see one app
/// per launch site, never one per run, lane or build dir: it is named for the
/// test, hashed with its suite so two suites never share an id, and counted so
/// a test's several launches each have one. Nothing of the build dir enters
/// it, and the wrapper goes to the one [`shared_dir`].
pub fn site(binary: &str, test: &str, n: u32) -> Site {
    let hash = fnv1a(format!("{binary}\n{test}").as_bytes());
    Site {
        id: launch_id_for(test, hash, n),
        dir: shared_dir().to_path_buf(),
    }
}

/// The declared build-scratch root, validated: `CASCADE_SCRATCH_ROOT` is an
/// absolute, existing dir other than `/`, holding a regular (non-symlink)
/// `.hylla-scratch-root` marker that names the dir's real path. A moved or
/// copied marker marks nothing.
///
/// # Errors
/// The reason the declared value is not a scratch root.
pub fn declared_scratch_root(raw: &std::ffi::OsStr) -> Result<PathBuf, String> {
    let raw = Path::new(raw);
    if !raw.is_absolute() {
        return Err(format!(
            "CASCADE_SCRATCH_ROOT={} is not absolute",
            raw.display()
        ));
    }
    let real = std::fs::canonicalize(raw)
        .map_err(|e| format!("CASCADE_SCRATCH_ROOT={}: {e}", raw.display()))?;
    if real == Path::new("/") {
        return Err(format!(
            "CASCADE_SCRATCH_ROOT={} resolves to /",
            raw.display()
        ));
    }
    if !real.is_dir() {
        return Err(format!(
            "CASCADE_SCRATCH_ROOT={} is not a directory",
            raw.display()
        ));
    }
    let marker = real.join(".hylla-scratch-root");
    let meta = std::fs::symlink_metadata(&marker)
        .map_err(|e| format!("no marker {}: {e}", marker.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("marker {} is not a regular file", marker.display()));
    }
    let recorded = std::fs::read_to_string(&marker)
        .map_err(|e| format!("read marker {}: {e}", marker.display()))?;
    if Path::new(recorded.trim()) != real {
        return Err(format!(
            "marker {} names {:?}, not this dir",
            marker.display(),
            recorded.trim()
        ));
    }
    Ok(real)
}

/// [`SHARED_DIR`] under the declared scratch root ([`declared_scratch_root`]),
/// made on first use, when the copies no run holds are removed from it
/// ([`sweep_copies`]). With no root declared (hosted CI), one folder under the
/// system temp dir, said once: still one folder for every build dir on the
/// host. A root that is declared but refused fails loud, since the launch would
/// otherwise land where nothing cleans it.
pub fn shared_dir() -> &'static Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let declared = std::env::var_os("CASCADE_SCRATCH_ROOT").filter(|v| !v.is_empty());
        let root = if let Some(raw) = declared {
            declared_scratch_root(&raw).unwrap_or_else(|why| {
                panic!(
                    "CASCADE_SCRATCH_ROOT is declared but is not a scratch root, so there is no \
                     shared folder for test apps: {why}"
                )
            })
        } else {
            let tmp = std::env::temp_dir();
            eprintln!(
                "NOTE: no CASCADE_SCRATCH_ROOT declared; test apps share {} instead",
                tmp.join(SHARED_DIR).display()
            );
            tmp
        };
        let dir = root.join(SHARED_DIR);
        #[cfg(target_os = "macos")]
        require_internal("test wrapper folder", &dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        // Resolved, so every wrapper path names its executable as `ps` does:
        // the system temp dir sits behind a symlink on macOS, and a scratch
        // root may too.
        let dir = std::fs::canonicalize(&dir)
            .unwrap_or_else(|e| panic!("resolve {}: {e}", dir.display()));
        // A run killed before its drop leaves its copy, and no later launch of
        // another id removes it.
        sweep_with(&dir, &mut process_table);
        dir
    })
}

/// A launch's hold on its id: an exclusive lock on [`claim_path`], released
/// when the claim drops or its process dies, however it dies.
pub struct Claim {
    file: std::fs::File,
    /// The copy the claim covers, `<dir>/<id>.app`, and its id.
    copy: PathBuf,
    id: String,
    /// Set by [`Claim::remove_copy_on_drop`].
    remove_copy: bool,
}

impl Claim {
    /// Has the drop remove the copy this claim covers while the lock still
    /// holds, so no other run can be using it then, once a process table read
    /// then shows nothing runs from it. A claim that passes to a relaunch
    /// ([`Reaped::hand_over`]) is never told to: the relaunch runs from that
    /// copy.
    pub fn remove_copy_on_drop(&mut self) {
        self.remove_copy = true;
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // `file`, and with it the lock, drops only after this body.
        if !self.remove_copy {
            return;
        }
        match remove_unused_copy(&self.copy, &self.id, &mut process_table) {
            Swept::Removed => {}
            Swept::InUse => eprintln!(
                "{}: a process still runs from it; the copy is kept for the next run's sweep",
                self.copy.display()
            ),
            Swept::Failed(why) => eprintln!("{}: {why}; the copy is kept", self.copy.display()),
            other => eprintln!("{}: {other:?}; the copy is kept", self.copy.display()),
        }
    }
}

/// What a claim's drop does with its copy `copy` of `id`: removes it
/// ([`remove_copy`]) when the table `read_table` gives shows nothing runs
/// from it. The table is read under the claim, right before the rename: a copy
/// is never renamed while a process runs from it, since the kernel then names
/// that process's file by the new name, and no drop matches it as its own any
/// more ([`Proc::capture_in`]). [`Swept::InUse`] when a process runs from it;
/// [`Swept::Failed`] when the table cannot be read or the removal fails. Every
/// outcome but [`Swept::Removed`] keeps the copy.
pub fn remove_unused_copy(
    copy: &Path,
    id: &str,
    read_table: &mut dyn FnMut() -> Result<Vec<(u32, String)>, String>,
) -> Swept {
    match read_table() {
        Ok(table) if runs_from(&table, copy) => Swept::InUse,
        Ok(_) => match remove_copy(copy, id) {
            Ok(_) => Swept::Removed,
            Err(why) => Swept::Failed(why),
        },
        Err(why) => Swept::Failed(format!("no process table: {why}")),
    }
}

/// What a copy is renamed to before it is removed: `<dir>/<id>.app.removing`.
/// Only [`remove_copy`] makes it, under the claim on `id`, so the name alone
/// shows it is this suite's, with or without its `Info.plist`. A removal cut
/// short leaves it, never a half-removed `<id>.app` that blocks the next copy.
pub fn removal_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.app{REMOVING}"))
}

/// The suffix [`removal_path`] puts after `.app`.
const REMOVING: &str = ".removing";

/// Removes what a cut-short removal of `id`'s copy left in `dir`
/// ([`removal_path`]). The caller holds the claim on `id`. Returns whether
/// there was one.
///
/// # Errors
/// Something other than a folder is at that name, or the removal failed; it
/// is left as it is.
pub fn finish_removal(dir: &Path, id: &str) -> Result<bool, String> {
    let leftover = removal_path(dir, id);
    match leftover.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("read {}: {e}", leftover.display())),
        Ok(meta) if !meta.is_dir() => Err(format!(
            "{} is not a folder this suite renamed for removal; left in place",
            leftover.display()
        )),
        Ok(_) => std::fs::remove_dir_all(&leftover)
            .map(|()| true)
            .map_err(|e| format!("remove {}: {e}", leftover.display())),
    }
}

/// Whether `wrapper` is a copy this suite made for `id`: a folder, never a
/// link, whose `Info.plist` is the one [`wrap_in`] writes.
pub fn own_copy(wrapper: &Path, id: &str) -> bool {
    !wrapper.is_symlink()
        && std::fs::read_to_string(wrapper.join("Contents/Info.plist"))
            .is_ok_and(|text| text == info_plist(id))
}

/// Removes `wrapper`, a copy of `id`, once it is shown to be one this suite
/// made ([`own_copy`]): first any leftover of an earlier removal
/// ([`finish_removal`]), then the copy, renamed to [`removal_path`] and
/// removed there. The caller holds the claim on `id`. Returns whether there
/// was a copy to remove.
///
/// # Errors
/// Something else is at the path, or the removal failed; it is left as it is.
pub fn remove_copy(wrapper: &Path, id: &str) -> Result<bool, String> {
    let dir = wrapper
        .parent()
        .ok_or_else(|| format!("{} has no folder", wrapper.display()))?;
    finish_removal(dir, id)?;
    if wrapper.symlink_metadata().is_err() {
        return Ok(false);
    }
    if !own_copy(wrapper, id) {
        return Err(format!(
            "{} is not a copy this suite made for {id}; left in place",
            wrapper.display()
        ));
    }
    let removing = removal_path(dir, id);
    std::fs::rename(wrapper, &removing)
        .map_err(|e| format!("rename the copy {} for removal: {e}", wrapper.display()))?;
    std::fs::remove_dir_all(&removing)
        .map(|()| true)
        .map_err(|e| format!("remove the copy {}: {e}", removing.display()))
}

/// Removes `wrapper`, a copy of `id`, where it is, for [`wrap_in`] to copy
/// anew at the same path: first any leftover of an earlier removal
/// ([`finish_removal`]). Never renamed: a relaunch replaces the copy while
/// its terminal daemon still runs from it, and a rename has the kernel name
/// that daemon's file by the new name, so the drop no longer matches it as its
/// own ([`Proc::capture_in`]). The executables go first and the `Info.plist`
/// last, so a removal cut short leaves a copy the next wrap still knows as
/// ours ([`own_copy`]). The caller holds the claim on `id`.
///
/// # Errors
/// Something else is at the path, or the removal failed; it is left as it is.
fn replace_in_place(wrapper: &Path, id: &str) -> Result<(), String> {
    let dir = wrapper
        .parent()
        .ok_or_else(|| format!("{} has no folder", wrapper.display()))?;
    finish_removal(dir, id)?;
    if wrapper.symlink_metadata().is_err() {
        return Ok(());
    }
    if !own_copy(wrapper, id) {
        return Err(format!(
            "{} exists and is not a copy this suite made for {id}",
            wrapper.display()
        ));
    }
    let macos = wrapper.join("Contents/MacOS");
    match std::fs::remove_dir_all(&macos) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("remove {}: {e}", macos.display()));
        }
        _ => {}
    }
    std::fs::remove_dir_all(wrapper).map_err(|e| format!("remove {}: {e}", wrapper.display()))
}

/// What [`sweep_copies`] did with one `.app` in the shared folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swept {
    /// No run held it and nothing ran from it, or it is a removal cut short
    /// ([`removal_path`]) no run held: removed, its lock file kept.
    Removed,
    /// Another run holds its claim: left.
    Held,
    /// A process still runs from it, as an abandoned or killed run's app or
    /// terminal daemon does: left. The next launch of that id ends a leftover
    /// app, and with it every process that runs from the copy, then replaces
    /// the copy in place. A daemon that runs from it with no app beside it is
    /// not ended by that launch, so the copy stays, and each sweep says so
    /// again, until that daemon ends.
    InUse,
    /// No lock file beside it, so no claim can show it is unused: left.
    NoLock,
    /// Not a copy this suite made (a link, another plist, another name): left.
    NotOurs,
    /// The lock or the removal failed: left, with why.
    Failed(String),
}

/// [`sweep_copies`], judging each copy by a process table `read_table` reads
/// for it alone ([`copy_in_use`]), once its lock is held: a table read
/// earlier misses a daemon a run started from the copy since. A folder of 30
/// copies no run holds costs 30 reads, one `ps` each.
pub fn sweep_with(
    dir: &Path,
    read_table: &mut dyn FnMut() -> Result<Vec<(u32, String)>, String>,
) -> Vec<(String, Swept)> {
    sweep_copies(dir, &mut |wrapper| copy_in_use(wrapper, read_table))
}

/// Whether a process in the table `read_table` gives runs from `wrapper`
/// ([`runs_from`]). A table that cannot be read counts as in use, so the copy
/// is kept.
pub fn copy_in_use(
    wrapper: &Path,
    read_table: &mut dyn FnMut() -> Result<Vec<(u32, String)>, String>,
) -> bool {
    match read_table() {
        Ok(table) => runs_from(&table, wrapper),
        Err(why) => {
            eprintln!(
                "sweep: no process table ({why}); {} kept",
                wrapper.display()
            );
            true
        }
    }
}

/// Removes every copy in `dir` that no run holds: each `<id>.app` whose lock
/// is taken here without waiting, that is this suite's ([`own_copy`]), and
/// that `in_use`, asked under that lock, says nothing runs from; and each
/// removal cut short (`<id>.app.removing`, [`removal_path`]) whose lock is
/// taken. The lock files stay, as [`claim_path`] requires. Only what a
/// person must act on is said, a line each, and what was removed in one line.
/// Returns each name with what was done, in name order.
pub fn sweep_copies(dir: &Path, in_use: &mut dyn FnMut(&Path) -> bool) -> Vec<(String, Swept)> {
    use std::fs::TryLockError;
    let removing_suffix = format!(".app{REMOVING}");
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".app") || name.ends_with(&removing_suffix))
            .collect(),
        Err(e) => {
            eprintln!("sweep of {}: unreadable: {e}", dir.display());
            return Vec::new();
        }
    };
    names.sort();
    let mut done = Vec::new();
    for name in names {
        let (id, cut_short) = match name.strip_suffix(&removing_suffix) {
            Some(id) => (id, true),
            None => (name.strip_suffix(".app").unwrap_or(&name), false),
        };
        let wrapper = dir.join(&name);
        // An earlier copy's removal in this sweep finished it already.
        if cut_short && wrapper.symlink_metadata().is_err() {
            continue;
        }
        let swept = if !is_launch_id(id) {
            Swept::NotOurs
        } else {
            let lock = claim_path(dir, id);
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&lock)
            {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Swept::NoLock,
                Err(e) => Swept::Failed(format!("open {}: {e}", lock.display())),
                Ok(file) => match file.try_lock() {
                    Err(TryLockError::WouldBlock) => Swept::Held,
                    Err(TryLockError::Error(e)) => {
                        Swept::Failed(format!("lock {}: {e}", lock.display()))
                    }
                    // Judged under the lock: no run can replace the copy meanwhile.
                    Ok(()) if cut_short => match finish_removal(dir, id) {
                        Ok(_) => Swept::Removed,
                        Err(why) if wrapper.symlink_metadata().is_ok_and(|m| m.is_dir()) => {
                            Swept::Failed(why)
                        }
                        Err(_) => Swept::NotOurs,
                    },
                    // Another run removed it after the listing: nothing to judge.
                    Ok(()) if wrapper.symlink_metadata().is_err() => continue,
                    Ok(()) if !own_copy(&wrapper, id) => Swept::NotOurs,
                    Ok(()) if in_use(&wrapper) => Swept::InUse,
                    Ok(()) => match remove_copy(&wrapper, id) {
                        Ok(_) => Swept::Removed,
                        Err(why) => Swept::Failed(why),
                    },
                },
            }
        };
        // A held copy is another run's, and a name without this suite's
        // prefix is not this suite's business: neither needs a person.
        match &swept {
            Swept::Removed | Swept::Held => {}
            Swept::NotOurs if !name.starts_with(LAUNCH_ID_PREFIX) => {}
            Swept::NoLock => eprintln!(
                "sweep: {} has no lock file beside it; left, not this suite's to judge",
                wrapper.display()
            ),
            Swept::NotOurs => eprintln!(
                "sweep: {} is named as this suite's copies are but is not one it made; left",
                wrapper.display()
            ),
            Swept::InUse => eprintln!(
                "sweep: {} kept: a process still runs from it. The next launch of its id ends a \
                 leftover app and what runs from the copy with it; a terminal daemon left with no \
                 app is not ended, and the copy stays until it ends",
                wrapper.display()
            ),
            Swept::Failed(why) => eprintln!("sweep: {} left: {why}", wrapper.display()),
        }
        done.push((name, swept));
    }
    let removed = done.iter().filter(|(_, s)| *s == Swept::Removed).count();
    if removed > 0 {
        eprintln!(
            "sweep: removed {removed} test app copies no run held from {}",
            dir.display()
        );
    }
    done
}

/// Whether a process in `table` runs a file inside `wrapper`'s
/// `Contents/MacOS`, as the app and its daemon do.
fn runs_from(table: &[(u32, String)], wrapper: &Path) -> bool {
    let (ours, _) = owned_by(table, &[resolved(&wrapper.join("Contents/MacOS"))]);
    !ours.is_empty()
}

/// The file whose lock is the claim on `id` in `dir`. Never removed: a lock
/// file deleted while another process waits on it lets two runs both hold "it".
pub fn claim_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.lock"))
}

/// Takes the claim on `id` in `dir`, waiting at most `wait` while another
/// run (another lane's, of the same test) holds it, and saying so every
/// [`CLAIM_REPORT`]. A holder that died released it with its process, so a
/// killed run never blocks the next.
///
/// # Errors
/// The lock file cannot be opened or locked, or another run still holds it
/// after `wait`; the message names the holder.
pub fn claim(dir: &Path, id: &str, wait: Duration) -> Result<Claim, String> {
    use std::fs::TryLockError;
    use std::io::Write as _;
    let path = claim_path(dir, id);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("open the claim {}: {e}", path.display()))?;
    let started = Instant::now();
    let mut said: Option<Instant> = None;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => {
                return Err(format!("lock the claim {}: {e}", path.display()));
            }
        }
        let holder = std::fs::read_to_string(&path).unwrap_or_default();
        let holder = holder.trim();
        if started.elapsed() >= wait {
            // A claim of an id this process holds itself waits too, as two
            // launchers in one test process must take turns.
            let who = if holder.starts_with(&format!("pid {} ", std::process::id())) {
                "this test process holds it itself: a launch or wrap of this id in it has not \
                 dropped its claim, and this claim waits behind it"
            } else {
                "another run of this test holds it, in another lane or in this process"
            };
            return Err(format!(
                "{id} is still held after {}s ({holder}): {who}. Refusing to launch beside it",
                wait.as_secs_f32()
            ));
        }
        if said.is_none_or(|at| at.elapsed() >= CLAIM_REPORT) {
            eprintln!(
                "WAITING: {id} is held by another run of this test, or for a moment by a \
                 clean-up of its copy (last holder: {holder}); waiting up to {}s",
                wait.as_secs_f32()
            );
            said = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if said.is_some() {
        eprintln!(
            "WAITED {:.1}s for {id}; launching",
            started.elapsed().as_secs_f32()
        );
    }
    let exe = std::env::current_exe().unwrap_or_default();
    // Read only by a waiter's message; a launch never depends on it.
    let _ = file
        .set_len(0)
        .and_then(|()| write!(file, "pid {} from {}", std::process::id(), exe.display()));
    // A removal cut short by a killed run is this holder's to finish.
    if let Err(why) = finish_removal(dir, id) {
        eprintln!("{why}");
    }
    Ok(Claim {
        file,
        copy: dir.join(format!("{id}.app")),
        id: id.to_owned(),
        remove_copy: false,
    })
}

/// `path`, once it is shown to be this test binary or a copy of it, byte for
/// byte: the one program a background suite may run itself, which
/// `background_launch.rs`'s scan holds every such suite to. Any other file,
/// the app binary first among them, panics here before it can run.
pub fn this_suite(path: &Path) -> &Path {
    let me = std::env::current_exe().expect("this test binary");
    assert!(
        same_bytes(&me, path),
        "{} is not this test binary ({}) or a copy of it: a background suite runs only its own \
         binary itself, and the app only through `launch`",
        path.display(),
        me.display()
    );
    path
}

/// Whether the files at `a` and `b` hold the same bytes; an unreadable one
/// does not.
pub fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read as _;
    let open = |p: &Path| std::fs::File::open(p).ok();
    let (Some(fa), Some(fb)) = (open(a), open(b)) else {
        return false;
    };
    let len = |f: &std::fs::File| f.metadata().map(|m| m.len()).ok();
    if len(&fa).is_none() || len(&fa) != len(&fb) {
        return false;
    }
    let (mut ra, mut rb) = (std::io::BufReader::new(fa), std::io::BufReader::new(fb));
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let Ok(n) = ra.read(&mut ba) else {
            return false;
        };
        if n == 0 {
            return true;
        }
        if rb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

/// The [`Site`] of the launch this call makes.
fn launch_site() -> Site {
    let (binary, test, n) = launch_parts();
    site(&binary, &test, n)
}

/// The suite, the test and this process's launch count, for [`launch_site`].
/// nextest runs each test in a process of its own and names it in
/// `NEXTEST_TEST_NAME`; outside nextest the thread names the test, else a
/// free port does.
fn launch_parts() -> (String, String, u32) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static LAUNCHES: AtomicU32 = AtomicU32::new(0);
    let n = LAUNCHES.fetch_add(1, Ordering::Relaxed);
    let test = std::env::var("NEXTEST_TEST_NAME")
        .ok()
        .or_else(|| {
            std::thread::current()
                .name()
                .filter(|name| *name != "main")
                .map(str::to_owned)
        })
        .unwrap_or_else(|| format!("port-{}", free_port()));
    // Never the executable's own name: cargo puts a hash of the build in it,
    // and each rebuild would mint a new id.
    let binary = std::env::var("NEXTEST_BINARY_ID").unwrap_or_else(|_| {
        let exe = std::env::current_exe().unwrap_or_default();
        let stem = exe.file_stem().unwrap_or_default().to_string_lossy();
        let name = stem.rsplit_once('-').map_or(&*stem, |(name, _)| name);
        name.to_owned()
    });
    (binary, test, n)
}

/// [`launch_id`] from its parts: `test` folded to what [`is_launch_id`]
/// accepts and kept short, since the id also names files.
pub fn launch_id_for(test: &str, hash: u32, n: u32) -> String {
    let mut name: String = test
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9') => c,
            _ => '-',
        })
        .collect();
    name.truncate(60);
    let name = name.trim_matches('-');
    format!("{LAUNCH_ID_PREFIX}{name}-{hash:08x}-{n}")
}

/// 32-bit FNV-1a: a stable hash, the same on every run and every build.
fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

/// What macOS kept under a launch's own bundle id, outside the data dir.
/// Most of it lands in the HOME that launch was given, never this process's
/// HOME: that is the developer's, and its Library is a folder macOS guards.
/// Preferences are the exception: cfprefsd writes them under the ACCOUNT's
/// home whatever HOME the app had, so that one file, named by this launch's
/// own id, is removed there.
fn forget_bundle_state(home: &Path, id: &str) {
    let account = hylla_app_lib::modules::fs::protected::account_home();
    // Best effort throughout: this runs in a drop, which cannot fail, and a
    // step finding nothing to remove is the usual case.
    forget_bundle_state_with(home, account.as_deref(), id, &mut |step| match step {
        Forget::Run(argv) => {
            if let Some((program, args)) = argv.split_first() {
                let _ = Command::new(program)
                    .args(args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        Forget::RemoveDir(dir) => {
            let _ = std::fs::remove_dir_all(dir);
        }
        Forget::RemoveFile(file) => {
            let _ = std::fs::remove_file(file);
        }
    });
}

/// [`forget_bundle_state`] with each step handed to `run`. Nothing at all for
/// an id [`launch`] did not mint.
pub fn forget_bundle_state_with(
    home: &Path,
    account_home: Option<&Path>,
    id: &str,
    run: &mut dyn FnMut(Forget),
) {
    if !is_launch_id(id) {
        eprintln!("{id:?} is not a launch's own bundle id; nothing of it is removed");
        return;
    }
    let lib = home.join("Library");
    for dir in [
        "Application Support",
        "Caches",
        "Logs",
        "WebKit",
        "HTTPStorages",
    ] {
        run(Forget::RemoveDir(lib.join(dir).join(id)));
    }
    run(Forget::RemoveFile(
        lib.join("Preferences").join(format!("{id}.plist")),
    ));
    run(Forget::RemoveDir(
        lib.join("Saved Application State")
            .join(format!("{id}.savedState")),
    ));
    // Through cfprefsd first: removing only the file leaves its cached copy
    // of the domain, which it may write back.
    run(Forget::Run(vec![
        "defaults".to_owned(),
        "delete".to_owned(),
        id.to_owned(),
    ]));
    match account_home {
        Some(account) => run(Forget::RemoveFile(
            account
                .join("Library/Preferences")
                .join(format!("{id}.plist")),
        )),
        None => eprintln!("no account home; {id}.plist is left in its Preferences"),
    }
}

pub fn free_port() -> u16 {
    let sock = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    sock.local_addr().expect("local addr").port()
}

/// Every variable that names a place in a home, pointed inside `home`, which
/// is made with the folders they name. ZDOTDIR holds no startup files, so a
/// terminal the app opens sources none of the developer's. CFFIXED_USER_HOME
/// places WebKit's store here. It does NOT move preferences: cfprefsd writes
/// `<id>.plist` under the account's own home whatever the app is given.
pub fn home_env(home: &Path) -> Vec<(&'static str, String)> {
    let at = |rel: &str| {
        let path = if rel.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rel)
        };
        path.to_str().expect("a utf-8 launch home").to_owned()
    };
    let vars = vec![
        ("HOME", at("")),
        ("CFFIXED_USER_HOME", at("")),
        ("ZDOTDIR", at("")),
        ("HISTFILE", at(".zsh_history")),
        ("XDG_CONFIG_HOME", at(".config")),
        ("XDG_DATA_HOME", at(".local/share")),
        ("XDG_STATE_HOME", at(".local/state")),
        ("XDG_CACHE_HOME", at(".cache")),
    ];
    for (key, dir) in &vars {
        if *key != "HISTFILE" {
            std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("create {dir}: {e}"));
        }
    }
    vars
}

/// What [`own_home`] gives a launch.
struct OwnHome {
    vars: Vec<(&'static str, String)>,
    /// The HOME the app gets: the caller's, or `made`.
    home: PathBuf,
    /// The home this launch made, removed with it.
    made: Option<PathBuf>,
    /// The folder the app opens on, inside `home`.
    workspace: PathBuf,
}

/// The only mounted scratch volume used for Mac test apps is the internal
/// HyllaBuild volume. Check the existing parent too for a not-yet-made file.
#[cfg(target_os = "macos")]
pub fn internal_path(path: &Path) -> bool {
    let allowed = |p: &Path| {
        let p = p.strip_prefix("/System/Volumes/Data").unwrap_or(p);
        let p = p.strip_prefix("/").unwrap_or(p);
        !p.starts_with("Volumes") || p.starts_with("Volumes/HyllaBuild")
    };
    if !path.is_absolute()
        || !allowed(path)
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return false;
    }
    for ancestor in path.ancestors() {
        match ancestor.symlink_metadata() {
            Ok(_) => return ancestor.canonicalize().is_ok_and(|real| allowed(&real)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return false,
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn require_internal(key: &str, path: &Path) {
    assert!(
        internal_path(path),
        "test app refused {key}: use an absolute path on internal storage"
    );
}

#[cfg(target_os = "macos")]
fn launch_search_path(value: &str) -> String {
    let paths = std::env::split_paths(value).filter(|path| internal_path(path));
    let kept = std::env::join_paths(paths).expect("a valid test PATH");
    assert!(!kept.is_empty(), "test PATH has no internal program folder");
    kept.into_string().expect("a UTF-8 test PATH")
}

/// Keep the app's startup files, WebKit storage and initial workspace inside
/// the launch's home. An explicit home stays owned by its caller.
fn own_home(root: &Path, tag: &str, env: &[(&str, String)]) -> OwnHome {
    let (home, made) = match env.iter().find(|(k, _)| *k == "HOME") {
        Some((_, given)) => (PathBuf::from(given), None),
        None => {
            let made = root.join(format!("{tag}.home"));
            if made.symlink_metadata().is_ok() {
                std::fs::remove_dir_all(&made)
                    .unwrap_or_else(|e| panic!("remove the leftover {}: {e}", made.display()));
            }
            (made.clone(), Some(made))
        }
    };
    #[cfg(target_os = "macos")]
    require_internal("HOME", &home);
    let vars = home_env(&home)
        .into_iter()
        .filter(|(key, _)| !env.iter().any(|(k, _)| k == key))
        .collect();
    let workspace = home.join("workspace");
    std::fs::create_dir_all(&workspace).expect("create the launch folder");
    OwnHome {
        vars,
        home,
        made,
        workspace,
    }
}

/// Starts `bin` as the app, in the background, with `env` on top of what it
/// inherits and a home of its own ([`own_home`]); stdout and stderr go to
/// `log`, or, when none is given, to a file of the launch's own beside the
/// wrapper, kept until the drop ([`Reaped::output`]).
#[cfg(target_os = "macos")]
pub fn launch(bin: &Path, env: &[(&str, String)], log: Option<&Path>) -> Reaped {
    // One bundle id per launch site ([`site`]): nextest runs tests in
    // parallel, and the pid is found by the id LaunchServices tracks the app
    // under.
    launch_as(bin, env, log, &next_launch_id())
}

/// The bundle id [`launch`] would give its next launch, for a test that must
/// lay out the wrapper ([`wrap`]) before it launches. Each call takes the next
/// of this test's launch sites, as [`launch`] does.
pub fn next_launch_id() -> String {
    launch_site().id
}

/// The wrapper [`launch_as`] makes for `bin` under `id`, in the
/// [`shared_dir`], for a test that must run its executable before the launch
/// ([`wrap_at`]).
pub fn wrap(bin: &Path, id: &str) -> PathBuf {
    wrap_at(bin, shared_dir(), id)
}

/// [`wrap`] in `dir`. The claim on `id` is taken here and kept for the
/// launch of `id` ([`WRAPPED`]), so no other run replaces or sweeps the copy
/// while the test runs from it; that launch copies anew at the same path
/// ([`wrap_in`]) under this claim. The claim is taken before [`WRAPPED`] is
/// locked, so a wait for another run blocks no other launch of this process.
///
/// # Panics
/// Another holder of `id`, in this process or another, still holds it after
/// [`CLAIM_WAIT`].
pub fn wrap_at(bin: &Path, dir: &Path, id: &str) -> PathBuf {
    assert!(is_launch_id(id), "{id:?} is not a launch's own bundle id");
    let canon = std::fs::canonicalize(bin).unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
    let lock = claim_path(dir, id);
    let wrapped_already = WRAPPED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|(held, _)| *held == lock);
    if !wrapped_already {
        let held = claim(dir, id, CLAIM_WAIT).unwrap_or_else(|e| panic!("{e}"));
        WRAPPED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((lock, held));
    }
    wrap_in(&canon, dir, id)
}

/// The claims [`wrap_at`] took, by lock file, each kept until the launch of
/// its id takes it.
static WRAPPED: std::sync::Mutex<Vec<(PathBuf, Claim)>> = std::sync::Mutex::new(Vec::new());

/// The claim [`wrap_at`] took on `id` in `dir`, if it took one and no launch
/// has it yet.
pub fn take_wrapped(dir: &Path, id: &str) -> Option<Claim> {
    let lock = claim_path(dir, id);
    let mut wrapped = WRAPPED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let at = wrapped.iter().position(|(held, _)| *held == lock)?;
    Some(wrapped.swap_remove(at).1)
}

/// [`launch`] under the bundle id `id`, which must be one [`launch`] mints.
/// Its wrapper goes to the [`shared_dir`]; while another lane runs the same
/// test there, this waits its turn ([`claim`]). An app the system kills before
/// it runs is launched again, at most [`RELAUNCHES`] times, each said as a
/// `GATEKEEPER-KILL` line ([`wrap_in`] says why such a kill comes).
#[cfg(target_os = "macos")]
pub fn launch_as(bin: &Path, env: &[(&str, String)], log: Option<&Path>, id: &str) -> Reaped {
    launch_looking(bin, env, log, id, FirstLook::AtOnce)
}

/// When a launch first looks for its app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstLook {
    /// As soon as `open` has launched it: every launch but a test of this one.
    AtOnce,
    /// Only once the app has ended. A test of the launch itself waits so: it
    /// stands for a machine on which the app is gone before the first look,
    /// as a launch refused before its event loop exists is on a fast one.
    OnceEnded,
}

/// [`launch_as`], first looking for the app as `first_look` says.
#[cfg(target_os = "macos")]
pub fn launch_looking(
    bin: &Path,
    env: &[(&str, String)],
    log: Option<&Path>,
    id: &str,
    first_look: FirstLook,
) -> Reaped {
    launch_with(bin, env, log, id, first_look, None)
}

/// [`launch_as`] under the id an earlier launch handed over
/// ([`Reaped::hand_over`]), on the claim it still holds: no other run can
/// take the id between the two launches.
#[cfg(target_os = "macos")]
pub fn launch_held(
    bin: &Path,
    env: &[(&str, String)],
    log: Option<&Path>,
    held: HeldId,
    first_look: FirstLook,
) -> Reaped {
    let id = held.id.clone();
    launch_with(bin, env, log, &id, first_look, Some(held))
}

/// Build the complete LaunchServices request before opening any window.
#[cfg(target_os = "macos")]
fn open_command(
    wrapper: &Path,
    out: &Path,
    workspace: &Path,
    env: &[(&str, String)],
    vars: &[(&str, String)],
) -> Command {
    require_internal("wrapper", wrapper);
    require_internal("output log", out);
    require_internal("workspace", workspace);
    let mut open = Command::new("open");
    open.current_dir(workspace);
    // `-W` lets the harness detect an exit before LaunchServices lists a pid.
    open.args(["-g", "-n", "-W", "-a"]).arg(wrapper);
    open.arg("--stdout").arg(out).arg("--stderr").arg(out);
    let mut forward = |key: &str, value: &str| {
        if key == "PATH" {
            open.arg("--env")
                .arg(format!("PATH={}", launch_search_path(value)));
        } else {
            if value.starts_with('/') || matches!(key, "HOME" | "HYLLA_DATA_DIR") {
                require_internal(key, Path::new(value));
            }
            open.arg("--env").arg(format!("{key}={value}"));
        }
    };
    for (key, value) in env.iter().chain(vars) {
        forward(key, value);
    }
    for key in FORWARDED {
        if env.iter().any(|(k, _)| *k == key) {
            continue;
        }
        if let Ok(value) = std::env::var(key) {
            forward(key, &value);
        }
    }
    open.arg("--args").arg(workspace);
    open
}

#[cfg(target_os = "macos")]
#[test]
fn test_app_paths_stay_on_internal_storage() {
    let root = tempfile::tempdir().expect("test launch root");
    let own = own_home(root.path(), "test-app", &[]);
    assert_eq!(own.home, root.path().join("test-app.home"));
    assert_eq!(own.workspace, own.home.join("workspace"));
    let wrapper = root.path().join("test.app");
    let log = root.path().join("test.log");
    let env = [
        (
            "PATH",
            "/Volumes/Theseus/debug:/usr/bin:/Volumes/Other/bin:/bin".to_owned(),
        ),
        ("HYLLA_DATA_DIR", root.path().display().to_string()),
    ];
    let open = open_command(&wrapper, &log, &own.workspace, &env, &own.vars);
    assert_eq!(open.get_current_dir(), Some(own.workspace.as_path()));
    let args: Vec<_> = open.get_args().collect();
    assert!(args.contains(&std::ffi::OsStr::new("PATH=/usr/bin:/bin")));
    assert!(args.contains(&wrapper.as_os_str()));
    assert!(args.contains(&log.as_os_str()));
    assert_eq!(args.last().copied(), Some(own.workspace.as_os_str()));
    for arg in args {
        let arg = arg.to_str().unwrap();
        let value = arg.split_once('=').map_or(arg, |(_, v)| v);
        if value.starts_with('/') {
            for path in std::env::split_paths(value) {
                assert!(internal_path(&path));
            }
        }
    }
    for external in [
        "/Volumes/Theseus/lane/debug",
        "/Volumes/Other/data",
        "/System/Volumes/Data/Volumes/Theseus/test.home",
        "/Volumes/HyllaBuild/../Theseus/log",
    ] {
        let bad = [("HYLLA_DATA_DIR", external.to_owned())];
        let refused = std::panic::catch_unwind(|| {
            open_command(&wrapper, &log, &own.workspace, &bad, &own.vars)
        });
        assert!(refused.is_err(), "{external}");
    }
}

#[cfg(target_os = "macos")]
fn launch_log(id: &str) -> PathBuf {
    // launchd opens stdout before the app starts. It may not write to the
    // external build volume, even when the test itself can.
    shared_dir().join(format!("{id}.log"))
}

#[cfg(target_os = "macos")]
#[test]
fn launch_log_stays_beside_the_wrapper_not_the_binary() {
    let bin = std::env::current_exe().unwrap();
    let log = launch_log("app.hylla.test.graph");
    assert_eq!(log, shared_dir().join("app.hylla.test.graph.log"));
    assert!(!log.starts_with(beside(&bin)));
}

/// [`launch_as`]'s whole launch. An app the system kills before it runs a
/// line of its own is not an app that ended: Gatekeeper's check of the file
/// the wrapper replaced kills what runs from the wrapper's path ([`wrap_in`]).
/// So when `open` ended well, the app's own log stayed empty, and the system
/// log proves that kill for this try's own job ([`system_end`]), the launch is
/// made again from the wrapper already there, at most [`RELAUNCHES`] times, each said as a
/// `GATEKEEPER-KILL` line; a kill on the last try fails the launch. Any other
/// end is the caller's to judge, as [`after_gone`] says. The pid the log names
/// is only named in a report: never signalled, captured or waited on.
#[cfg(target_os = "macos")]
fn launch_with(
    bin: &Path,
    env: &[(&str, String)],
    log: Option<&Path>,
    id: &str,
    first_look: FirstLook,
    held: Option<HeldId>,
) -> Reaped {
    let launched = Instant::now();
    assert!(is_launch_id(id), "{id:?} is not a launch's own bundle id");
    let id = id.to_owned();
    let dir = shared_dir();
    let (claim, handed_daemons, handed_home) = match held {
        Some(held) => (held.claim, held.daemons, held.made_home),
        None => (
            take_wrapped(dir, &id)
                .unwrap_or_else(|| claim(dir, &id, CLAIM_WAIT).unwrap_or_else(|e| panic!("{e}"))),
            Vec::new(),
            None,
        ),
    };
    // Never this launch's app: a pid the system still lists for a moment.
    let quit_fixture = env
        .iter()
        .any(|(key, value)| *key == "HYLLA_WDIO_QUIT_FIXTURE" && value == "1");
    let ended_procs = if quit_fixture {
        // A shared wrapper path cannot prove a leftover belongs to this launch.
        assert!(
            app_pids(&id).is_empty(),
            "quit fixture id occupied; refusing launch"
        );
        Vec::new()
    } else {
        end_leftover(dir, &id)
    };
    let ended_here: Vec<u32> = ended_procs.iter().map(|ended| ended.pid).collect();
    let canon = std::fs::canonicalize(bin).unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
    if let Some(path) = log {
        require_internal("output log", path);
    }
    for (key, value) in env {
        if matches!(*key, "HOME" | "HYLLA_DATA_DIR") {
            require_internal(key, Path::new(value));
        }
    }
    let own = own_home(dir, &id, env);
    require_internal("workspace", &own.workspace);
    let (out, made_log) = match log {
        Some(log) => (log.to_path_buf(), false),
        None => {
            let made = launch_log(&id);
            // A leftover of the same id is an earlier launch's; its text would
            // read as this one's.
            if made.symlink_metadata().is_ok() {
                std::fs::remove_file(&made)
                    .unwrap_or_else(|e| panic!("remove the leftover {}: {e}", made.display()));
            }
            (made, true)
        }
    };
    // `open`'s own output goes to a file of its own, so what the app wrote can
    // be told from what `open` wrote: an `open` that fails says why there.
    let open_out = PathBuf::from(format!("{}.open", out.display()));
    let mut app = Reaped {
        pid: None,
        found: None,
        child: None,
        // Each try sets it once its wrapper is made.
        wrapper: None,
        home: own.home,
        // The earlier launch's home, when it made one, is this one's to
        // remove: the relaunch runs in it.
        made_home: own.made.or(handed_home),
        data_dir: data_dir_in(env),
        parker: None,
        waiter: None,
        log: Some(out.clone()),
        made_log,
        open_log: Some(open_out.clone()),
        launched,
        claim: Some(claim),
        handed_daemons,
        quit_fixture,
    };
    let plan = Plan {
        bin,
        canon: &canon,
        dir,
        id: &id,
        env,
        vars: &own.vars,
        workspace: &own.workspace,
        out: &out,
        open_out: &open_out,
        made_log,
        ended_here: &ended_here,
        ended_procs: &ended_procs,
        first_look,
    };
    let mut kills: Vec<SystemKill> = Vec::new();
    loop {
        match open_once(&mut app, &plan, &kills) {
            Opened::Ran => return app,
            Opened::KilledBySystem(kill) => {
                let so_far = GATEKEEPER_KILLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                eprintln!(
                    "GATEKEEPER-KILL: {id}: the system killed pid {} before it ran a line of its \
                     own; the system log said:\n{}\nlaunching again ({} of {RELAUNCHES}). \
                     GATEKEEPER-KILL count in this test process: {so_far}",
                    kill.pid,
                    kill.said,
                    kills.len() + 1
                );
                kills.push(kill);
            }
        }
    }
}

/// How many launches of this test process the system killed before they ran
/// ([`open_once`]); each `GATEKEEPER-KILL` line says the count so far, so a
/// run's log shows how often it happens.
#[cfg(target_os = "macos")]
static GATEKEEPER_KILLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What the report says of the system log when a gone app is not looked up
/// there: only a silent app after an `open` that ended well can have been
/// killed before it ran.
#[cfg(target_os = "macos")]
const NOT_LOOKED_UP: &str = "not looked up: the app wrote to its log, or open failed";

/// What every try of one launch ([`open_once`]) shares.
#[cfg(target_os = "macos")]
struct Plan<'a> {
    bin: &'a Path,
    /// `bin`, resolved: what the wrapper copies.
    canon: &'a Path,
    /// The [`shared_dir`] the wrapper goes to.
    dir: &'a Path,
    id: &'a str,
    env: &'a [(&'a str, String)],
    /// The variables of the launch's own home ([`own_home`]).
    vars: &'a [(&'static str, String)],
    workspace: &'a Path,
    /// The app's log, and `open`'s own beside it.
    out: &'a Path,
    open_out: &'a Path,
    made_log: bool,
    /// The leftovers the launch ended before its first try ([`end_leftover`]).
    ended_here: &'a [u32],
    ended_procs: &'a [Proc],
    first_look: FirstLook,
}

/// What one try of a launch came to.
#[cfg(target_os = "macos")]
enum Opened {
    /// The app was found, or it ended as the caller's to judge.
    Ran,
    /// The system killed the try's app before it ran a line of its own.
    KilledBySystem(SystemKill),
}

/// A try's app the system killed, as the system log names it.
#[cfg(target_os = "macos")]
struct SystemKill {
    /// Only named in a report: never signalled, captured or waited on.
    pid: u32,
    /// What the system log said of the try's job ([`system_log_report`]).
    said: String,
}

/// One try of [`launch_with`]: the wrapper made new, `open` run on it, and the
/// look for the app until it is found or gone. Everything a try reads is its
/// own: the app log's length when its `open` starts, `open`'s own log, its
/// `open` child, its start time and its wrapper's files. `app` takes the app
/// once found. The kills of the earlier tries (`kills`) say how many tries are
/// left, and go into the failure when this one is killed too.
#[cfg(target_os = "macos")]
fn open_once(app: &mut Reaped, plan: &Plan<'_>, kills: &[SystemKill]) -> Opened {
    let (bin, id, out, open_out) = (plan.bin, plan.id, plan.out, plan.open_out);
    // A try after a kill runs the wrapper already there: putting another new
    // file at the path could meet the same kill ([`wrap_in`]).
    let wrapper = match (&app.wrapper, kills.is_empty()) {
        (Some((kept, _)), false) => kept.clone(),
        _ => wrap_in(plan.canon, plan.dir, id),
    };
    let wrapper_keys = bounds(&wrapper);
    // Read before `open` runs: the label launchd gives this try's app names
    // these files ([`job_label`]).
    let files = wrapper_files(&wrapper);
    app.wrapper = Some((wrapper.clone(), id.to_owned()));
    let mut open = open_command(&wrapper, out, plan.workspace, plan.env, plan.vars);
    let open_log =
        std::fs::File::create(open_out).unwrap_or_else(|e| panic!("{}: {e}", open_out.display()));
    let open_err = open_log.try_clone().expect("share the open log");
    let written = || std::fs::metadata(out).map_or(0, |m| m.len());
    let before = written();
    let mut waiter = open
        .stdin(Stdio::null())
        .stdout(open_log)
        .stderr(open_err)
        .spawn()
        .expect("run open");
    let opened = Instant::now();
    if plan.first_look == FirstLook::OnceEnded {
        let deadline = Instant::now() + Duration::from_secs(60);
        while waiter.try_wait().expect("wait on open").is_none() {
            assert!(
                Instant::now() < deadline,
                "{} did not end within 60s",
                bin.display()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let deadline = Instant::now() + FIRST_START;
    loop {
        // Read before the pids: an `open` that has ended means the app has, so
        // no pid read after it can be a start this loop would miss.
        let ended = waiter.try_wait().expect("wait on open");
        let found = lsappinfo_find(id);
        // Only a probe: nothing is signalled before its instance is captured.
        let alive = |pid| token_of(pid).is_some();
        match look(pids_in(&found), plan.ended_here, ended.is_some(), &alive) {
            Look::App(pid) => match Proc::capture(pid, &wrapper_keys.shared) {
                Ok(Some(own)) => {
                    // Another test's app sits in the shared folder too: only
                    // this launch's own wrapper program is this launch's app.
                    require_launch_executable(id, pid, &own.exe, &wrapper_keys.exe);
                    app.pid = Some(pid);
                    app.parker = keep_parked(own.clone(), id, out, plan.made_log);
                    app.found = Some(own);
                    app.waiter = Some(waiter);
                    return Opened::Ran;
                }
                // Gone between the look and the capture: looked for again.
                Ok(None) => assert!(
                    Instant::now() < deadline,
                    "{} did not start within {FIRST_START:?}: pid {pid} was listed, then gone",
                    bin.display()
                ),
                Err(why) => panic!("{id} is listed as pid {pid}, no test app: {why}; refusing"),
            },
            Look::Gone => {
                // `try_wait` read `open`'s end, so its child is reaped: nothing
                // of this try is left to end before another.
                let status = ended.expect("only an ended open reads as gone");
                // Started and already gone, or never started: both are the
                // caller's to judge from what it wrote, unless the system log
                // proves the system killed it before it ran. Only that proof
                // is waited for, bounded ([`system_log_since`]).
                let said = std::fs::read_to_string(open_out).unwrap_or_default();
                let wrote = written() > before;
                // The app's log and home go with the drop, so what tells an
                // app that quit from an `open` that met another app is said
                // here.
                let leftovers_now: Vec<(&Proc, bool)> = plan
                    .ended_procs
                    .iter()
                    .map(|leftover| (leftover, leftover.alive()))
                    .collect();
                let from_wrapper = pids_under(&wrapper_keys.macos);
                let job = files
                    .as_ref()
                    .map(|&(bundle, exe)| job_label(id, bundle, exe))
                    .unwrap_or_default();
                // Only a silent app after an `open` that ended well can be
                // launched again, so only then is its end waited for.
                let look_up = status.success() && !wrote;
                // A try after a kill has the earlier tries' label: their pids
                // are never read as this try's.
                let earlier: Vec<u32> = kills.iter().map(|kill| kill.pid).collect();
                // The read costs a second or more, so no other gone app pays
                // for it.
                let read = if look_up {
                    files
                        .clone()
                        .and_then(|_| system_log_since(opened, &job, &earlier))
                } else {
                    Err(NOT_LOOKED_UP.to_owned())
                };
                let read = read.as_deref().map_err(String::as_str);
                let system = if look_up {
                    system_log_report(read, &job, &earlier, id)
                } else {
                    NOT_LOOKED_UP.to_owned()
                };
                eprintln!(
                    "NO PID: {id}, {:?} after open started. open ended {status}; open said:\n{}\n\
                     the app's output so far:\n{}\nlsappinfo find said:\n{}\nleftovers this \
                     launch ended, as (identity, still alive): {leftovers_now:?}\nprocesses \
                     running from the wrapper: {from_wrapper:?}\nthe system log said of this \
                     try's app:\n{system}",
                    opened.elapsed(),
                    said.trim(),
                    app.output(),
                    found.trim()
                );
                let killed = match system_end_after(read, &job, &earlier) {
                    SystemEnd::Killed(pid) => Some(pid),
                    SystemEnd::NotKilled | SystemEnd::NotKnown => None,
                };
                let left = tries_left(kills.len());
                match after_gone(status.success(), wrote, killed.is_some(), left) {
                    AfterGone::Return => {
                        if !status.success() {
                            eprintln!(
                                "open -g {} ended {status} after its app ran and ended: {}",
                                bin.display(),
                                said.trim()
                            );
                        }
                        return Opened::Ran;
                    }
                    AfterGone::LaunchAgain => {
                        let pid = killed.expect("only a proven kill launches again");
                        // Only an app blocks a relaunch: the wrapper's daemon
                        // program, a daemon handed over from the earlier launch
                        // and an older build's daemon run as the app's
                        // executable keep running beside it by design.
                        let apps_running = apps_from_wrapper(
                            &running(),
                            &wrapper_keys.exe,
                            &app.handed_daemons,
                            |pid| args_of(pid).is_some_and(|args| runs_as_daemon(&args)),
                        );
                        assert!(
                            apps_running.is_empty(),
                            "GATEKEEPER-KILL: {id}: the system killed pid {pid}, but {apps_running:?} \
                             still run the wrapper's app; refusing to launch again beside them. \
                             The system log said:\n{system}"
                        );
                        return Opened::KilledBySystem(SystemKill { pid, said: system });
                    }
                    AfterGone::Fail => {
                        assert!(
                            status.success(),
                            "open -g {}: {status}, and the app wrote nothing. open said:\n{said}\n\
                             the app's output:\n{}",
                            bin.display(),
                            app.output()
                        );
                        let pid = killed.expect("only a proven kill fails an open that ended well");
                        let earlier: Vec<String> = kills
                            .iter()
                            .map(|kill| format!("pid {}:\n{}", kill.pid, kill.said))
                            .collect();
                        panic!(
                            "GATEKEEPER-KILL: {id}: the system killed the app before it ran a \
                             line of its own on all {} launches in a row, which is a real fault. \
                             The last, pid {pid}:\n{system}\nthe earlier ones:\n{}",
                            kills.len() + 1,
                            earlier.join("\n")
                        );
                    }
                }
            }
            Look::NotYet => assert!(
                Instant::now() < deadline,
                "{} did not start within {FIRST_START:?}; its stdout and stderr:\n{}\nopen said:\n{}",
                bin.display(),
                app.output(),
                std::fs::read_to_string(open_out).unwrap_or_default()
            ),
            Look::Many(many) => panic!("one launch started {} apps as {id}: {many:?}", many.len()),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The file numbers of `wrapper`'s folder and of its app's executable, which
/// launchd's job label for an app run from it carries ([`job_label`]).
///
/// # Errors
/// Either file cannot be read.
#[cfg(target_os = "macos")]
pub fn wrapper_files(wrapper: &Path) -> Result<(u64, u64), String> {
    use std::os::unix::fs::MetadataExt as _;
    let number = |path: &Path| {
        std::fs::symlink_metadata(path)
            .map(|meta| meta.ino())
            .map_err(|e| format!("read the file number of {}: {e}", path.display()))
    };
    Ok((
        number(wrapper)?,
        number(&wrapper.join("Contents/MacOS/hylla-app"))?,
    ))
}

/// Ends an app already running as `id` before a launch of it. The caller holds
/// the claim on `id` ([`claim`]), which a live run of this test in any lane
/// would hold, so such an app is a leftover of a run whose process died before
/// its drop ran (nextest's slow-timeout terminate); refusing for it would fail
/// every later run. Said loudly, since it should be rare. An app under `id`
/// running any other executable than the shared wrapper in `dir` is refused,
/// never ended: the pid would be a guess, and its wrapper must not be replaced
/// under it.
///
/// The leftover is looked for in LaunchServices' list and in the process table
/// both: either can miss an app the other names. It counts as ended only once
/// its pids are gone, the list names none of them, and nothing runs from the
/// wrapper any more, its daemon among them: the wrapper is rebuilt at the same
/// path next, and an `open` of it must meet no part of the old app.
///
/// Every pid either source names is captured as one instance ([`Proc`])
/// before anything is decided, and only those instances are signalled. Returns
/// the ones it ended.
///
/// # Panics
/// A wrapper path resolves outside `dir` ([`wrapper_bounds`]), a named pid
/// runs a file outside `dir`, a listed one runs anything but the wrapper's
/// program, or the leftover is not gone within 30 s.
#[cfg(target_os = "macos")]
fn end_leftover(dir: &Path, id: &str) -> Vec<Proc> {
    let wrapper = dir.join(format!("{id}.app"));
    let keys = wrapper_bounds(&wrapper, dir).unwrap_or_else(|why| panic!("{why}"));
    let exe = keys.exe.as_path();
    let listed = app_pids(id);
    let table = pids_at(exe);
    let mut named: Vec<u32> = listed.iter().chain(&table).copied().collect();
    named.sort_unstable();
    named.dedup();
    let captured: Vec<Proc> = named
        .into_iter()
        .filter_map(|pid| {
            Proc::capture(pid, &keys.shared).unwrap_or_else(|why| {
                panic!("{id} names pid {pid}: {why}; refusing, nothing signalled")
            })
        })
        .collect();
    let alive = |pid| captured.iter().any(|found| found.pid == pid);
    // An older build's daemon runs the app's executable too, and is no app.
    let from_wrapper: Vec<u32> = captured
        .iter()
        .filter(|found| found.exe == exe)
        .filter(|found| !args_of(found.pid).is_some_and(|args| runs_as_daemon(&args)))
        .map(|found| found.pid)
        .collect();
    let running = leftovers(listed.clone(), &from_wrapper, &alive).unwrap_or_else(|foreign| {
        panic!(
            "{id} already runs as {foreign:?}, not from {}; refusing",
            exe.display()
        )
    });
    let running: Vec<Proc> = captured
        .iter()
        .filter(|found| running.contains(&found.pid))
        .cloned()
        .collect();
    if running.is_empty() {
        if !listed.is_empty() || !table.is_empty() {
            eprintln!(
                "LEFTOVER: none of {id} is alive: the system list names {listed:?} and the \
                 process table names {table:?} for {}",
                exe.display()
            );
        }
        return running;
    }
    eprintln!(
        "LEFTOVER: {id} already runs as {running:?} (system list {listed:?}, process table \
         {table:?}), left by a killed run of this test; ending it before this launch"
    );
    for found in &running {
        end_pid(found);
    }
    // Its terminal-session daemon runs from the same wrapper, which is about
    // to be replaced.
    for pid in pids_under(&keys.macos) {
        match Proc::capture_in(pid, std::slice::from_ref(&keys.macos)) {
            Ok(Some(daemon)) => {
                daemon.signal(Signal::Term);
            }
            Ok(None) => {}
            Err(why) => eprintln!("LEFTOVER: {why}; left running"),
        }
    }
    let ended: Vec<u32> = running.iter().map(|found| found.pid).collect();
    let still = |pid| match running.iter().find(|found| found.pid == pid) {
        Some(found) => found.alive(),
        None => token_of(pid).is_some(),
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let left = not_yet_ended(&ended, app_pids(id), &still);
        let in_wrapper = pids_under(&keys.macos);
        if left.is_empty() && in_wrapper.is_empty() {
            eprintln!("LEFTOVER: {ended:?} ended; launching {id}");
            return running;
        }
        assert!(
            Instant::now() < deadline,
            "{id} still runs or is listed as {left:?}, and {in_wrapper:?} still run from {}, \
             30s after its leftover was ended",
            keys.macos.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What still stands between ending a leftover's pids (`ended`) and the next
/// launch: those still alive, and of the pids LaunchServices lists under the
/// id, those still running or ended here. A quit app stays listed for a
/// moment, and an `open` that meets it may attach to it.
pub fn not_yet_ended(ended: &[u32], listed: Vec<u32>, alive: &dyn Fn(u32) -> bool) -> Vec<u32> {
    let mut left: Vec<u32> = ended.iter().copied().filter(|pid| alive(*pid)).collect();
    for pid in listed {
        if !left.contains(&pid) && (ended.contains(&pid) || alive(pid)) {
            left.push(pid);
        }
    }
    left
}

/// Of the pids LaunchServices lists, those `alive` says still run. It lists a
/// quit app, pid and all, for a moment after the process is gone, and a pid
/// that is gone is no app at all.
pub fn still_running(listed: Vec<u32>, alive: &dyn Fn(u32) -> bool) -> Vec<u32> {
    listed.into_iter().filter(|pid| alive(*pid)).collect()
}

/// What one look for a launch's app found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    /// One app runs under the id: this launch's.
    App(u32),
    /// `open` has ended and no app runs under the id: it started and ended,
    /// or never started.
    Gone,
    /// Nothing runs under the id yet, and `open` still waits on its app.
    NotYet,
    /// Several apps run under the id at once.
    Many(Vec<u32>),
}

/// [`Look`] from the pids LaunchServices lists under the id, the pids this
/// launch ended before it started (`ended_here`, never its app), whether
/// `open` (which ends once its app has) had ended before they were read, and
/// which pids still run. Only a running pid is an app: a quit one stays listed
/// for a moment, and read as the app it would be signalled in its place.
pub fn look(
    listed: Vec<u32>,
    ended_here: &[u32],
    open_ended: bool,
    alive: &dyn Fn(u32) -> bool,
) -> Look {
    let listed = listed
        .into_iter()
        .filter(|pid| !ended_here.contains(pid))
        .collect();
    match still_running(listed, alive).as_slice() {
        [pid] => Look::App(*pid),
        [] if open_ended => Look::Gone,
        [] => Look::NotYet,
        many => Look::Many(many.to_vec()),
    }
}

/// Whether an `open` that ended with no app running ended as a launch may.
/// `open` also ends nonzero for an app that ended before it could start
/// watching it, so an app whose own log grew ran, whatever `open` says. The
/// log is the app's alone: `open` writes to a file of its own, or its own
/// complaint would read as the app having run.
pub fn open_ended_well(open_succeeded: bool, app_log_grew: bool) -> bool {
    open_succeeded || app_log_grew
}

/// How many times a launch is made again after the system killed its app
/// before it ran ([`after_gone`]). A kill on every one of the tries is a real
/// fault, never chance.
pub const RELAUNCHES: u32 = 2;

/// How many more tries a launch has once the system has killed its app on
/// `kills` tries ([`RELAUNCHES`]).
pub fn tries_left(kills: usize) -> u32 {
    RELAUNCHES.saturating_sub(u32::try_from(kills).unwrap_or(u32::MAX))
}

/// What a launch does once `open` has ended and no app runs under its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterGone {
    /// The app ran and ended, or nothing proves otherwise: the caller's to
    /// judge.
    Return,
    /// The system killed the app before it ran: launched again.
    LaunchAgain,
    /// The launch failed: `open` failed with the app silent, or the system
    /// killed the app on the last try.
    Fail,
}

/// [`AfterGone`] from whether `open` succeeded, whether the app's own log grew,
/// whether the system log proves the system killed the app before it ran
/// ([`SystemEnd::Killed`]), and how many tries are left. Only an `open` that
/// ended well with the app silent and a proven kill launches again: an app
/// whose log grew ran, and its end is the caller's, whatever the log says.
pub fn after_gone(
    open_succeeded: bool,
    app_log_grew: bool,
    killed_by_system: bool,
    tries_left: u32,
) -> AfterGone {
    if !open_ended_well(open_succeeded, app_log_grew) {
        return AfterGone::Fail;
    }
    if app_log_grew || !killed_by_system {
        return AfterGone::Return;
    }
    if tries_left > 0 {
        AfterGone::LaunchAgain
    } else {
        AfterGone::Fail
    }
}

/// What a launch does about the pids LaunchServices lists under its id
/// before it starts, and those the process table shows running the launch's
/// own wrapper (`from_wrapper`): `Ok` with every running one of both to end,
/// or `Err` with the listed running ones that run anything else. A pid that no
/// longer runs is neither: it is an app that already quit. The process table
/// counts on its own: the list can be empty while the app runs.
///
/// # Errors
/// A running pid under the id runs something other than the wrapper.
pub fn leftovers(
    listed: Vec<u32>,
    from_wrapper: &[u32],
    alive: &dyn Fn(u32) -> bool,
) -> Result<Vec<u32>, Vec<u32>> {
    let running = still_running(listed, alive);
    let foreign: Vec<u32> = running
        .iter()
        .copied()
        .filter(|pid| !from_wrapper.contains(pid))
        .collect();
    if !foreign.is_empty() {
        return Err(foreign);
    }
    let unlisted: Vec<u32> = from_wrapper
        .iter()
        .copied()
        .filter(|pid| !running.contains(pid) && alive(*pid))
        .collect();
    Ok(running.into_iter().chain(unlisted).collect())
}

/// The data dir `env` gives the app, made absolute and real so a daemon's
/// path can be checked against it.
fn data_dir_in(env: &[(&str, String)]) -> Option<PathBuf> {
    let (_, dir) = env.iter().find(|(k, _)| *k == "HYLLA_DATA_DIR")?;
    std::fs::canonicalize(dir).ok()
}

/// TERM the instance `found`, wait up to 10s for it to go, then KILL it and
/// wait up to 10s more for it to leave the process table, each bound to that
/// instance: a claim's drop that still saw it would keep the copy it ran from.
/// One that outlives the KILL is said, not signalled again.
fn end_pid(found: &Proc) {
    end_all(std::slice::from_ref(found));
}

/// [`end_pid`] for every instance in `procs` at once: one TERM each, one
/// shared 10s wait, then KILL to those still there.
fn end_all(procs: &[Proc]) {
    for found in procs {
        found.signal(Signal::Term);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while procs.iter().any(Proc::alive) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let left: Vec<&Proc> = procs.iter().filter(|found| found.alive()).collect();
    for found in &left {
        eprintln!("ENDING: pid {} outlived TERM by 10s; KILL", found.pid);
        found.signal(Signal::Kill);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while left.iter().any(|found| found.alive()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    for found in left.iter().filter(|found| found.alive()) {
        eprintln!(
            "ENDING: pid {} still runs 10s after SIGKILL; its copy is kept until it is gone",
            found.pid
        );
    }
}

#[cfg(not(target_os = "macos"))]
pub fn launch(bin: &Path, env: &[(&str, String)], log: Option<&Path>) -> Reaped {
    let launched = Instant::now();
    let sink = || match log {
        Some(path) => Stdio::from(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        ),
        None => Stdio::null(),
    };
    let own = own_home(&beside(bin), &launch_site().id, env);
    let mut command = Command::new(bin);
    // What `open` never forwards on macOS, so both paths start the app alike.
    command.env_remove("RUST_LOG");
    let child = command
        .envs(env.iter().chain(&own.vars).map(|(k, v)| (*k, v.as_str())))
        .arg(&own.workspace)
        .stdin(Stdio::null())
        .stdout(sink())
        .stderr(sink())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {}: {e}", bin.display()));
    Reaped {
        pid: Some(child.id()),
        // The child is this process's own and unreaped, so it alone is
        // signalled, through `child`.
        found: None,
        child: Some(child),
        wrapper: None,
        home: own.home,
        made_home: own.made,
        data_dir: data_dir_in(env),
        // The hook's contract is macOS's: it names an app by its bundle id,
        // and a launch here has none.
        parker: None,
        waiter: None,
        log: log.map(Path::to_path_buf),
        made_log: false,
        open_log: None,
        launched,
        claim: None,
        handed_daemons: Vec::new(),
        quit_fixture: false,
    }
}

/// The binary's folder outside any bundle. Only non-Mac launches put a home here.
fn beside(bin: &Path) -> PathBuf {
    let bin = std::fs::canonicalize(bin).unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
    let mut dir = bin.parent().expect("a binary has a parent").to_path_buf();
    while let Some(app) = dir
        .ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"))
    {
        dir = app.parent().expect("a bundle has a parent").to_path_buf();
    }
    dir
}

/// A minimal `.app` around `bin` in `dir`, because `open` launches bundles
/// only; no bundle nests another. The executable is a file of the wrapper's own, never a
/// hard link to `bin`: macOS assesses each launch by the path the kernel gives
/// its executable, and a file with several links is named by whichever link
/// was last looked up, so one test removing its wrapper while another's
/// launch waits to be assessed gets that launch killed by Gatekeeper. On APFS
/// [`std::fs::copy`] clones, so the file costs no space.
///
/// Every launch copies anew, at the same path, even when a leftover of the
/// same id holds the same bytes: macOS checks each new app file before it
/// runs, one file at a time, which spaces a suite's launches out. Kept files
/// let every app of a real-app run start at once, and LaunchServices, under
/// that load, lost the release of a held app's activation policy, so apps
/// failed their own setup. A leftover is removed first, so nothing is ever
/// written through a name that may reach `bin`.
///
/// Gatekeeper checks a new file by its path. When its check of the earlier
/// file is still running as the next launch replaces that file, the check
/// finds another file at the path, and the system kills what runs from it,
/// the new app among it, before the app runs a line of its own. Relaunches
/// stay at this one path all the same: the product hands a running terminal
/// daemon over to a relaunched app only when the daemon runs from the app's
/// own path, as an update in place does. So a launch ([`launch_as`]) launches
/// again when the system log proves that kill ([`system_end`]).
pub fn wrap_in(bin: &Path, dir: &Path, id: &str) -> PathBuf {
    let wrapper = dir.join(format!("{id}.app"));
    let plist_path = wrapper.join("Contents/Info.plist");
    let plist = info_plist(id);
    let macos = wrapper.join("Contents/MacOS");
    let exe = macos.join("hylla-app");
    // The daemon's own program sits beside the app's executable, as in the
    // bundle; the app opens no terminal without it.
    let program = bin
        .parent()
        .expect("a binary has a parent")
        .join(DAEMON_PROGRAM);
    replace_in_place(&wrapper, id).unwrap_or_else(|why| panic!("{why}; refusing to wrap"));
    std::fs::create_dir_all(&macos).expect("create the wrapper");
    // Written before the executable, so a copy that fails part way leaves a
    // wrapper the next launch knows as ours and replaces, never one that
    // blocks every later run of this test.
    std::fs::write(&plist_path, plist).expect("write Info.plist");
    std::fs::copy(bin, &exe)
        .unwrap_or_else(|e| panic!("clone {} into the wrapper: {e}", bin.display()));
    std::fs::copy(&program, macos.join(DAEMON_PROGRAM)).unwrap_or_else(|e| {
        panic!(
            "clone the daemon's program {} into the wrapper: {e}",
            program.display()
        )
    });
    wrapper
}

/// The `Info.plist` of the copy for `id`: what shows a copy is this suite's.
pub fn info_plist(id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>hylla-app</string>
<key>CFBundleIdentifier</key><string>{id}</string>
<key>CFBundleName</key><string>hylla-app</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
"#
    )
}

/// Pids of the apps LaunchServices runs as `id`. Never matched by executable
/// path: an older build's terminal-session daemon ran the same executable.
#[cfg(target_os = "macos")]
pub fn app_pids(id: &str) -> Vec<u32> {
    pids_in(&lsappinfo_find(id))
}

/// The pids of the apps an `lsappinfo find` answer (`found`) lists.
#[cfg(target_os = "macos")]
fn pids_in(found: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    for asn in asns(found) {
        let info = Command::new("lsappinfo")
            .args(["info", "-only", "pid", &asn])
            .output()
            .expect("run lsappinfo info");
        let info = String::from_utf8_lossy(&info.stdout).into_owned();
        if let Some(pid) = listed_pid(&info).unwrap_or_else(|e| panic!("{asn}: {e}")) {
            pids.push(pid);
        }
    }
    pids
}

/// The pid in one ASN's `lsappinfo info -only pid` output; `None` while the
/// app listed under it is not running: `lsappinfo find` lists an app before it
/// has a pid and for a moment after it quit, and its pid then reads
/// `[ NULL ]`, or the output is empty. The caller's polling decides what that
/// means.
///
/// # Errors
/// The output carries no pid field at all, or one that is neither a number nor
/// `[ NULL ]`: a layout this reader does not know.
pub fn listed_pid(info: &str) -> Result<Option<u32>, String> {
    if let Some(pid) = pid_from_info(info) {
        return Ok(Some(pid));
    }
    let null = pid_field(info).is_some_and(|value| value.starts_with("[ NULL ]"));
    if null || info.trim().is_empty() {
        return Ok(None);
    }
    Err(format!("lsappinfo gave no pid: {info:?}"))
}

/// The ASNs (`ASN:0x0-0x1a2b3c:`) of the apps LaunchServices runs as `id`.
#[cfg(target_os = "macos")]
fn app_asns(id: &str) -> Vec<String> {
    asns(&lsappinfo_find(id))
}

/// The raw answer of `lsappinfo find bundleid=<id>`.
#[cfg(target_os = "macos")]
fn lsappinfo_find(id: &str) -> String {
    let found = Command::new("lsappinfo")
        .args(["find", &format!("bundleid={id}")])
        .output()
        .expect("run lsappinfo find");
    String::from_utf8_lossy(&found.stdout).into_owned()
}

/// Every ASN in `lsappinfo find` or `front` output, in the bare form
/// `lsappinfo info` takes: `ASN:0x0-0x1a2b3c-"Name":` -> `ASN:0x0-0x1a2b3c:`.
pub fn asns(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|token| token.strip_prefix("ASN:"))
        .map(|asn| {
            let bare = asn.split(['"', ':']).next().unwrap_or("");
            format!("ASN:{}:", bare.trim_end_matches('-'))
        })
        .collect()
}

/// The full record `lsappinfo info <ASN>` prints, empty when that app is gone.
/// The full record, never `-only`: `-only` prints a different layout on each
/// macOS (one quoted key per line, `"CFBundleIdentifier"=…`, before 27; a record
/// of NULL fields on 27), so a reader of one layout reads nothing on the other.
#[cfg(target_os = "macos")]
fn app_record(asn: &str) -> String {
    let out = Command::new("lsappinfo")
        .args(["info", asn])
        .output()
        .expect("run lsappinfo info");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The `type` LaunchServices records for the app running as `id`:
/// `Foreground` for a regular app (a Dock icon), `UIElement` for an accessory
/// one (none), `BackgroundOnly` while held. `None` while no app runs as `id`
/// or its type is not recorded yet.
///
/// # Errors
/// Several apps run as `id`, or the record carries no `type` field: a layout
/// this reader does not know, which must never read as "not yet".
#[cfg(target_os = "macos")]
pub fn app_type(id: &str) -> Result<Option<String>, String> {
    match app_asns(id).as_slice() {
        [] => Ok(None),
        [asn] => {
            let record = app_record(asn);
            if record.trim().is_empty() {
                return Ok(None);
            }
            record_field(&record, "type")
        }
        many => Err(format!("{} apps run as {id}: {many:?}", many.len())),
    }
}

/// The bundle id of the app in front; `None` when nothing is in front or it
/// has no bundle id.
///
/// # Errors
/// The front app's record carries no `bundleID` field: a layout this reader
/// does not know, under which the front check would see nothing.
#[cfg(target_os = "macos")]
pub fn front_bundle() -> Result<Option<String>, String> {
    let front = Command::new("lsappinfo")
        .arg("front")
        .output()
        .expect("run lsappinfo front");
    let Some(asn) = asns(&String::from_utf8_lossy(&front.stdout))
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let record = app_record(&asn);
    if record.trim().is_empty() {
        return Ok(None);
    }
    record_field(&record, "bundleID")
}

/// The quoted value of `key=` in a full `lsappinfo info` record; `[ NULL ]` is
/// none.
///
/// # Errors
/// No `key=` in `record` at all.
pub fn record_field(record: &str, key: &str) -> Result<Option<String>, String> {
    let at = format!("{key}=");
    let start = record
        .find(&at)
        .ok_or_else(|| format!("no {at} field in the lsappinfo record: {record:?}"))?;
    let rest = &record[start + at.len()..];
    Ok(rest
        .strip_prefix('"')
        .and_then(|r| r.find('"').map(|end| r[..end].to_owned())))
}

/// What the machine's declared window hook says of the screen. A test app must
/// never move the developer's screen to the parking workspace: a window manager
/// did so while the front app stayed his own, so the front app alone cannot
/// show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Workspace {
    /// The workspace the screen shows, and the one test windows are parked on.
    Focused {
        /// The focused workspace's name.
        name: String,
        /// The parking workspace's name.
        parking: String,
    },
    /// Nothing to watch here, no hook declared or no window manager running;
    /// why.
    Absent(String),
}

/// The variable naming the machine's window hook. The hook sits outside this
/// repository: only the machine knows its window manager. Its contract:
/// `<hook> <pid> <bundle id>` parks every window of that app and activates
/// nothing, exiting 0 (each stdout line a move it made) or [`HOOK_NO_WINDOW`];
/// `<hook> workspace` is its query form ([`read_query`]). Any other exit, or a
/// run past [`HOOK_TIMEOUT`], is a failure. It is called several times a
/// second, so it must be quick and idempotent.
pub const PARK_HOOK_VAR: &str = "PARK_TEST_WINDOW_HOOK";

/// The hook's query form: `<hook> workspace`.
pub const HOOK_QUERY: &str = "workspace";

/// The hook's exit when no window manager runs here.
pub const HOOK_NO_MANAGER: i32 = 69;

/// A query past this is a failure: a watch must never hang on its hook.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(10);

/// One answer to `<hook> workspace`: exit 0 with one `focused <name>` and one
/// `parking <name>` line, or [`HOOK_NO_MANAGER`].
///
/// # Errors
/// Any other answer. A hook that predates the query reads the word as a pid
/// and answers exit 0 with nothing, or 75; read as "no window manager", the
/// watch would quietly stop watching the screen.
pub fn read_query(code: Option<i32>, out: &str, err: &str) -> Result<Workspace, String> {
    let said = format!("{} {}", err.trim(), out.trim()).trim().to_owned();
    if code == Some(HOOK_NO_MANAGER) {
        return Ok(Workspace::Absent(format!(
            "the window hook says no window manager runs here: {said}"
        )));
    }
    let lines: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let value = |key: &str| -> Option<String> {
        let mut found = lines.iter().filter_map(|l| {
            l.split_once(char::is_whitespace)
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.trim().to_owned())
        });
        let first = found.next();
        found.next().map_or(first, |_| None)
    };
    match (code, lines.len(), value("focused"), value("parking")) {
        (Some(0), 2, Some(name), Some(parking)) => Ok(Workspace::Focused { name, parking }),
        _ => Err(format!(
            "`<hook> {HOOK_QUERY}` exited {code:?} without one `focused <name>` and one \
             `parking <name>` line ({said}); a hook that predates the query answers like this: \
             give it the query form"
        )),
    }
}

/// [`read_query`] over one run of the declared hook's query form, bounded by
/// [`HOOK_TIMEOUT`]. No hook declared: [`Workspace::Absent`], said.
///
/// # Errors
/// The hook could not run, ran past its bound, or gave any answer
/// [`read_query`] refuses.
#[cfg(target_os = "macos")]
pub fn focused_workspace() -> Result<Workspace, String> {
    let Some(hook) = std::env::var_os(PARK_HOOK_VAR).filter(|v| !v.is_empty()) else {
        return Ok(Workspace::Absent(format!(
            "no {PARK_HOOK_VAR} declared, so no window manager is asked"
        )));
    };
    let shown = Path::new(&hook).display().to_string();
    let (code, out, err) = run_hook(
        Command::new(&hook).arg(HOOK_QUERY),
        &format!("{shown} {HOOK_QUERY}"),
    )?;
    read_query(code, &out, &err).map_err(|e| e.replace("<hook>", &shown))
}

/// One run of a hook `command`, bounded by [`HOOK_TIMEOUT`] and killed past
/// it, so no caller ever waits on a hook that hangs: its exit code (`None`
/// when a signal ended it), stdout and stderr. `shown` names the call in an
/// error.
///
/// # Errors
/// The hook could not run, ran past its bound, or its output could not be
/// read.
pub fn run_hook(
    command: &mut Command,
    shown: &str,
) -> Result<(Option<i32>, String, String), String> {
    use std::io::Read as _;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("`{shown}` could not run: {e}"))?;
    let deadline = Instant::now() + HOOK_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                // Killed so the caller never waits on it; its exit is not read.
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("`{shown}` ran past {}s", HOOK_TIMEOUT.as_secs()));
            }
            Err(e) => return Err(format!("`{shown}`: {e}")),
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_string(&mut out)
            .map_err(|e| format!("`{shown}` stdout: {e}"))?;
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_string(&mut err)
            .map_err(|e| format!("`{shown}` stderr: {e}"))?;
    }
    Ok((status.code(), out, err))
}

/// The hook's exit when the app has no window yet: ask again.
pub const HOOK_NO_WINDOW: i32 = 75;

/// How often a parker calls the hook. A window the app opens after launch,
/// such as Settings or a dialog, sits where the developer works for at most
/// about this long; a window manager rule keyed on the app's name alone did
/// not always catch one.
pub const PARK_POLL: Duration = Duration::from_millis(300);

/// The declared window hook from the value of [`PARK_HOOK_VAR`]: `None` when
/// unset or empty, so nothing parks.
///
/// # Errors
/// A value that is not an absolute path to an executable file. A hook that is
/// declared and cannot run must never read as none declared.
pub fn park_hook(value: Option<&std::ffi::OsStr>) -> Result<Option<PathBuf>, String> {
    use std::os::unix::fs::PermissionsExt as _;
    let Some(raw) = value.filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let hook = PathBuf::from(raw);
    let executable = hook.is_absolute()
        && std::fs::metadata(&hook)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if !executable {
        return Err(format!(
            "{PARK_HOOK_VAR}={} is not an executable file named by absolute path; declare the \
             hook's full path, or unset it to park nothing",
            hook.display()
        ));
    }
    Ok(Some(hook))
}

/// Calls `<hook> <pid> <bundle>` every `interval` while `alive()` and until
/// `stop` is set, writing to `log` each line the hook prints (a window it
/// moved). A failed call is written as `NOT PARKED`, once until the failure
/// changes, and the loop goes on: stopping would leave every later window
/// where the developer works. `recovered` is written when calls succeed again.
///
/// # Errors
/// `log` cannot be written: a parker that cannot say what it did must not
/// look as though it parked.
pub fn park_loop(
    hook: &Path,
    pid: u32,
    bundle: &str,
    alive: impl Fn() -> bool,
    stop: &std::sync::atomic::AtomicBool,
    interval: Duration,
    log: &mut impl std::io::Write,
) -> std::io::Result<()> {
    park_loop_with_status(hook, pid, bundle, alive, stop, interval, log, |_| {})
}

/// Status changes must remain visible when the caller's log is transient.
#[allow(clippy::too_many_arguments)]
fn park_loop_with_status(
    hook: &Path,
    pid: u32,
    bundle: &str,
    alive: impl Fn() -> bool,
    stop: &std::sync::atomic::AtomicBool,
    interval: Duration,
    log: &mut impl std::io::Write,
    mut status: impl FnMut(&str),
) -> std::io::Result<()> {
    use std::sync::atomic::Ordering;
    let shown = format!("{} {pid} {bundle}", hook.display());
    let mut last: Option<String> = None;
    while !stop.load(Ordering::Relaxed) && alive() {
        let mut call = Command::new(hook);
        call.arg(pid.to_string()).arg(bundle);
        let failure = match run_hook(&mut call, &shown) {
            Ok((Some(0 | HOOK_NO_WINDOW), out, _)) => {
                for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    writeln!(log, "parked pid {pid} ({bundle}): {line}")?;
                }
                None
            }
            Ok((code, out, err)) => {
                let said = if err.trim().is_empty() {
                    out.trim()
                } else {
                    err.trim()
                };
                let said = if said.is_empty() { "no output" } else { said };
                let ended =
                    code.map_or_else(|| "ended by a signal".to_owned(), |c| format!("exited {c}"));
                Some(format!("`{shown}` {ended}: {said}"))
            }
            Err(why) => Some(why),
        };
        match &failure {
            Some(now) if last.as_ref() != Some(now) => {
                let every = interval.as_millis();
                let line = format!("NOT PARKED: {now}; retrying every {every}ms");
                status(&line);
                writeln!(log, "{line}")?;
            }
            None if last.is_some() => {
                let line = format!("recovered: `{shown}` parks again");
                status(&line);
                writeln!(log, "{line}")?;
            }
            _ => {}
        }
        log.flush()?;
        last = failure;
        // In short steps, so a stop is seen within one of them.
        let until = Instant::now() + interval;
        while !stop.load(Ordering::Relaxed) && Instant::now() < until {
            std::thread::sleep(interval.min(Duration::from_millis(20)));
        }
    }
    Ok(())
}

/// A running [`park_loop`] for one app, ended by [`Parker::end`].
pub struct Parker {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<std::io::Result<()>>,
}

impl Parker {
    /// Stops the loop and waits for it: at most one hook call
    /// ([`HOOK_TIMEOUT`]) and one poll step. Runs inside a drop, so a parker
    /// that failed is said, never raised.
    pub fn end(self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        match self.thread.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("NOT PARKED: the window parker's log failed: {e}"),
            Err(_) => eprintln!("NOT PARKED: the window parker panicked"),
        }
    }
}

/// Starts a [`park_loop`] for app `pid`, running as `bundle`, through the
/// machine's declared window hook ([`PARK_HOOK_VAR`]), so a window this launch
/// opens never stays where the developer is typing. It writes to `log` and
/// ends with the app; [`Reaped::stop`] ends it sooner. With no hook declared it
/// says so in `log` and starts nothing.
///
/// # Panics
/// The hook is declared but cannot run ([`park_hook`]), or `log` cannot be
/// opened or written.
#[cfg(target_os = "macos")]
fn keep_parked(app: Proc, bundle: &str, log: &Path, transient_log: bool) -> Option<Parker> {
    use std::io::Write as _;
    let pid = app.pid;
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap_or_else(|e| panic!("{}: {e}", log.display()));
    let declared = std::env::var_os(PARK_HOOK_VAR);
    let Some(hook) = park_hook(declared.as_deref()).unwrap_or_else(|why| panic!("{why}")) else {
        writeln!(
            out,
            "no {PARK_HOOK_VAR} declared: nothing parks the windows of pid {pid} ({bundle}); \
             they stay where `open -g` puts them, behind the active window"
        )
        .unwrap_or_else(|e| panic!("{}: {e}", log.display()));
        return None;
    };
    writeln!(
        out,
        "calling {} {pid} {bundle} every {}ms while the app runs",
        hook.display(),
        PARK_POLL.as_millis()
    )
    .unwrap_or_else(|e| panic!("{}: {e}", log.display()));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&stop);
    let bundle = bundle.to_owned();
    let thread = std::thread::spawn(move || {
        // The app's own instance: a pid the system gave another process since
        // reads as the app gone.
        let alive = || app.alive();
        park_loop_with_status(
            &hook,
            pid,
            &bundle,
            alive,
            &flag,
            PARK_POLL,
            &mut out,
            |line| {
                if transient_log {
                    eprintln!("{line}");
                }
            },
        )
    });
    Some(Parker { stop, thread })
}

/// Reads before a read that saw no focused workspace counts as one.
pub const WORKSPACE_TRIES: u32 = 5;

/// [`focused_workspace`] through [`settle`]; with no hook declared there is
/// nothing to read again.
#[cfg(target_os = "macos")]
pub fn settled_workspace() -> Result<Workspace, String> {
    if std::env::var_os(PARK_HOOK_VAR).is_none_or(|v| v.is_empty()) {
        return focused_workspace();
    }
    settle(
        focused_workspace,
        WORKSPACE_TRIES,
        Duration::from_millis(200),
    )
}

/// The first read of `read` that names a focused workspace, read up to `tries`
/// times `pause` apart. A window manager busy moving windows has answered "not
/// running" for one read and named its workspace on the next, so one blind read
/// is not the screen going unwatched. A read naming a workspace, the parking
/// one included, is taken at once. Blind every time, the last read's kind is
/// returned carrying every answer, so it still fails the watch.
pub fn settle(
    mut read: impl FnMut() -> Result<Workspace, String>,
    tries: u32,
    pause: Duration,
) -> Result<Workspace, String> {
    let mut blind = Vec::new();
    let mut absent = false;
    for n in 0..tries.max(1) {
        if n > 0 {
            std::thread::sleep(pause);
        }
        match read() {
            Ok(seen @ Workspace::Focused { .. }) => return Ok(seen),
            Ok(Workspace::Absent(why)) => {
                absent = true;
                blind.push(why);
            }
            Err(why) => {
                absent = false;
                blind.push(why);
            }
        }
    }
    let said = format!(
        "{} reads in a row saw no focused workspace: {}",
        blind.len(),
        blind.join(" | ")
    );
    if absent {
        Ok(Workspace::Absent(said))
    } else {
        Err(said)
    }
}

/// What a test saw of the focused workspace while a test app ran. Only a move
/// TO the parking workspace is the app's doing: the developer's screen then
/// lands where test windows live. Any other move is his own switching, kept to
/// report and never failed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScreenWatch {
    /// The workspace focused as the watch began; `None` when none was read.
    pub start: Option<String>,
    /// The workspace test windows are parked on.
    pub parking: Option<String>,
    /// Each change seen, in order: `(from, to)`.
    pub moves: Vec<(String, String)>,
    /// Reads that failed, or named another parking workspace.
    pub unread: Vec<String>,
}

impl ScreenWatch {
    /// A watch from `start` with test windows parked on `parking`.
    #[must_use]
    pub fn new(start: &str, parking: &str) -> Self {
        Self {
            start: Some(start.to_owned()),
            parking: Some(parking.to_owned()),
            ..Self::default()
        }
    }

    /// Takes one read of the screen; `when` names it in a failure. A parking
    /// workspace other than the one the watch began with is a failure: a move
    /// to it could not be judged.
    pub fn read(&mut self, read: Result<Workspace, String>, when: &str) {
        let Some(start) = &self.start else { return };
        match read {
            Ok(Workspace::Focused { name, parking }) => {
                if Some(&parking) != self.parking.as_ref() {
                    self.unread.push(format!(
                        "{when}: the parking workspace changed from {:?} to {parking:?}",
                        self.parking
                    ));
                }
                let last = self.moves.last().map_or(start, |(_, to)| to);
                if last != &name {
                    self.moves.push((last.clone(), name));
                }
            }
            Ok(Workspace::Absent(why)) | Err(why) => self.unread.push(format!("{when}: {why}")),
        }
    }

    /// The moves that landed on the parking workspace.
    #[must_use]
    pub fn to_parking(&self) -> Vec<(String, String)> {
        self.moves
            .iter()
            .filter(|(_, to)| Some(to) == self.parking.as_ref())
            .cloned()
            .collect()
    }
}

/// WindowServer's refusal of a front request from an app that cannot be
/// activated: the form it takes for an app held `Prohibited`.
pub const HELD_REFUSAL: &str = "due to the activation count being 0";

/// What WindowServer said about requests to bring one pid in front.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FrontRequests {
    /// Refused because the app could not be activated at all ([`HELD_REFUSAL`]).
    pub held: Vec<String>,
    /// Every other line about a request from the pid: a refusal WindowServer
    /// judged on the app's windows ("is frontable. Denying"), which it grants
    /// once a window exists, or wording this reader does not know.
    pub other: Vec<String>,
    /// Lines handing events to the pid as the new frontmost process.
    pub granted: Vec<String>,
}

/// [`FrontRequests`] for `pid` from `log show` output. A request names the
/// pid as `(pid = N)` or `for pid N `; one granted is followed by a line
/// handing events to `<pid: N>` as the new frontmost process.
#[must_use]
pub fn front_requests(text: &str, pid: u32) -> FrontRequests {
    let (eq, bare, to) = (
        format!("(pid = {pid})"),
        format!("for pid {pid} "),
        format!("<pid: {pid}>"),
    );
    let mut seen = FrontRequests::default();
    for line in text
        .lines()
        .filter(|l| l.contains("SetFrontProcessWithInfo"))
    {
        let kept = line.trim().to_owned();
        if line.contains(&eq) || line.contains(&bare) {
            if line.contains(HELD_REFUSAL) {
                seen.held.push(kept);
            } else {
                seen.other.push(kept);
            }
        } else if line.contains("Deferring events from frontmost process") && line.contains(&to) {
            seen.granted.push(kept);
        }
    }
    seen
}

/// [`front_requests`] for `pid` in WindowServer's log since `since` ago. The
/// log can trail the event, so it is read until it has caught up with the
/// moment of this call.
#[cfg(target_os = "macos")]
pub fn front_requests_since(pid: u32, since: Duration) -> Result<FrontRequests, String> {
    let last = format!("{}m", since.as_secs() / 60 + 2);
    // Written after the requests, so once it shows the log holds them too.
    let mark = format!("hylla-front-requests-mark-{pid}-{}", free_port());
    Command::new("/usr/bin/logger")
        .arg(&mark)
        .status()
        .map_err(|e| format!("logger could not run: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let shown = Command::new("/usr/bin/log")
            .args(["show", "--last", &last, "--style", "compact", "--predicate"])
            .arg(format!(
                "(process == \"WindowServer\" AND eventMessage CONTAINS \"SetFrontProcessWithInfo\") \
                 OR eventMessage CONTAINS \"{mark}\""
            ))
            .output()
            .map_err(|e| format!("log show could not run: {e}"))?;
        if !shown.status.success() {
            return Err(format!(
                "log show failed, {}: {}",
                shown.status,
                String::from_utf8_lossy(&shown.stderr).trim()
            ));
        }
        let text = String::from_utf8_lossy(&shown.stdout);
        if text.contains(&mark) {
            return Ok(front_requests(&text, pid));
        }
        if Instant::now() > deadline {
            return Err(format!("the log never showed {mark} within 30s"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The pid in `lsappinfo info -only pid` output, which macOS has printed both as
/// `"pid"=N` and as `pid = N` inside a record of NULL fields. Read only where a
/// line starts with the key: the full record also carries `token=[… pid=…]`.
pub fn pid_from_info(info: &str) -> Option<u32> {
    pid_field(info)?.split_whitespace().next()?.parse().ok()
}

/// What follows `pid =` (or `"pid"=`) on the first line that starts with that key.
fn pid_field(info: &str) -> Option<&str> {
    info.lines().find_map(|line| {
        let line = line.trim_start();
        let rest = line
            .strip_prefix("\"pid\"")
            .or_else(|| line.strip_prefix("pid"))?;
        Some(rest.trim_start().strip_prefix('=')?.trim_start())
    })
}
