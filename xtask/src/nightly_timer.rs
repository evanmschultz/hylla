//! `cargo xtask nightly-timer install|remove|status [--holder <operator>]`: the launchd timer that
//! hands the nightly job to the run service.
//!
//! The timer only submits. launchd starts this program's `fire` at 03:00 each night, or at the
//! next wake when the Mac slept through 03:00. `fire` runs only inside the night window, 00:00 to
//! 06:00 local time ([`decide_at`]), so a fire made up at a wake by day skips. Inside the window
//! the last run's date decides whether this night runs ([`decide`]), and when it does, `fire`
//! runs `heavy run-job nightly` as the operator `--holder` names. The run service still judges
//! load, disk and the gate checkout's lock, and keeps the run's log. launchd has no "every other
//! night", so the record of the last run decides: a night two or more days after the last run
//! runs, so a night the Mac missed runs at the next fire inside the window.
//!
//! The timer names only the path of the operator's credential file
//! (`/Volumes/HyllaBuild/heavy-queue/grants/<holder>/credential`), never its content; the `heavy`
//! client reads it.
//!
//! What it keeps, under the checkout's `.hylla/logs/nightly/`, each within a limit `fire` holds:
//! - `last-run`: the date of the last night the run service took a run, written as soon as it
//!   took it.
//! - `fires.log`: one line per fire (ran, skipped, refused, and why), the newest
//!   [`KEEP_FIRE_LINES`].
//! - `<date>.result`: the run's `NIGHTLY_RESULT` and `NIGHTLY_HEAD` lines, its run id, key, end
//!   line and output path, the newest [`KEEP_RESULTS`]. A `FAIL` there is what a card must carry.
//! - `launchd.log`: what launchd caught of `fire`'s own output, emptied past [`LAUNCHD_LOG_MAX`].
//!
//! Dates and hours are local time. The timer file starts a copy of the xtask program that
//! installed it, [`PROGRAM`] in the checkout, so a later build of xtask never changes or removes
//! the program launchd starts.

use std::io::{BufRead as _, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

/// The launchd label, and the timer file's name in `~/Library/LaunchAgents`.
pub const LABEL: &str = "io.hylla.nightly";
/// The run service's client.
pub const HEAVY: &str = "/Volumes/HyllaBuild/heavy-bin/heavy";
/// The operator job the timer starts.
pub const JOB: &str = "nightly";
/// The operator the timer submits as unless `--holder` names another.
pub const DEFAULT_HOLDER: &str = "orch";
/// Where the run service writes each requester's credential file.
const GRANTS: &str = "/Volumes/HyllaBuild/heavy-queue/grants";
/// The setting that names the credential file to the client.
const CREDENTIAL_FILE_ENV: &str = "HEAVY_CREDENTIAL_FILE";
/// The timer's own folder, from the checkout's root.
pub const LOG_DIR: &str = ".hylla/logs/nightly";
const LAST_RUN: &str = "last-run";
const FIRES_LOG: &str = "fires.log";
const LAUNCHD_LOG: &str = "launchd.log";
/// The copy of xtask the timer file starts, from the checkout's root.
pub const PROGRAM: &str = ".hylla/bin/nightly-timer";
/// A run every this many days.
pub const EVERY_DAYS: i64 = 2;
/// The hour, local time, at which launchd fires.
pub const HOUR: u8 = 3;
/// The night window's end, local time: a fire runs only from 00:00 to before this hour.
pub const NIGHT_END_HOUR: u8 = 6;
/// How many times install asks launchd whether the old timer is gone before it loads the new one.
const UNLOAD_TRIES: u32 = 50;
/// The pause between two of those asks.
const UNLOAD_PAUSE: Duration = Duration::from_millis(100);
/// How many result files the folder keeps.
pub const KEEP_RESULTS: usize = 30;
/// How many lines the fire log keeps.
pub const KEEP_FIRE_LINES: usize = 400;
/// The size past which `fire` empties launchd's log of it.
pub const LAUNCHD_LOG_MAX: u64 = 1 << 20;

/// A local date, as days since 1970-01-01.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(pub i64);

/// A local date and hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub day: Day,
    pub hour: u8,
}

impl Now {
    /// The local date and hour now.
    pub fn local() -> Result<Self> {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("the clock is before 1970")?
            .as_secs();
        local_at(i64::try_from(secs)?)
    }
}

/// The local date and hour at `secs` since 1970, from the system's time zone.
#[cfg(target_os = "macos")]
fn local_at(secs: i64) -> Result<Now> {
    let t: libc::time_t = secs;
    // SAFETY: `tm` is plain data, so all zeros is a valid value; localtime_r only writes it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live locals; localtime_r reads `t` and writes `tm`.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        bail!("nightly-timer: the local time at {secs} cannot be read");
    }
    Ok(Now {
        day: Day(days_from_civil(
            i64::from(tm.tm_year) + 1900,
            u32::try_from(tm.tm_mon + 1)?,
            u32::try_from(tm.tm_mday)?,
        )),
        hour: u8::try_from(tm.tm_hour)?,
    })
}

/// Off macOS there is no launchd, so no timer fires; UTC stands in for the local time.
#[cfg(not(target_os = "macos"))]
fn local_at(secs: i64) -> Result<Now> {
    Ok(Now {
        day: Day(secs.div_euclid(86_400)),
        hour: u8::try_from(secs.rem_euclid(86_400) / 3_600)?,
    })
}

impl Day {
    /// `YYYY-MM-DD`, and only a real date.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let mut parts = text.splitn(3, '-');
        let y: i64 = parts.next()?.parse().ok()?;
        let m: u32 = parts.next()?.parse().ok()?;
        let d: u32 = parts.next()?.parse().ok()?;
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        let day = Self(days_from_civil(y, m, d));
        (day.to_string() == text).then_some(day)
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (y, m, d) = civil_from_days(self.0);
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a count of days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).expect("a day of the month");
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).expect("a month");
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// What one fire does, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Run(String),
    Skip(String),
}

/// Whether the fire on `today` runs, from the date of the last run. No record, a night
/// [`EVERY_DAYS`] or more after the last run, and a record dated after today (a wrong record must
/// never stop the nightly) all run; anything else is skipped.
pub fn decide(last: Option<Day>, today: Day) -> Decision {
    let Some(last) = last else {
        return Decision::Run("no run is recorded".to_owned());
    };
    let since = today.0 - last.0;
    if since < 0 {
        Decision::Run(format!(
            "the recorded last run, {last}, is after today; the record is wrong"
        ))
    } else if since == 0 {
        Decision::Skip(format!("a run was handed over today, {last}"))
    } else if since < EVERY_DAYS {
        Decision::Skip(format!(
            "the last run was {last}, {since} day ago; it runs every {EVERY_DAYS} nights"
        ))
    } else if since == EVERY_DAYS {
        Decision::Run(format!("the last run was {last}; this night is due"))
    } else {
        Decision::Run(format!(
            "the last run was {last}, {since} days ago; a due night was missed"
        ))
    }
}

/// Whether a fire at `hour`, local time, is inside the night window.
pub fn in_night_window(hour: u8) -> bool {
    hour < NIGHT_END_HOUR
}

/// What a fire at `now` does: outside the night window it skips and records nothing; inside it,
/// [`decide`] rules.
pub fn decide_at(last: Option<Day>, now: Now) -> Decision {
    if !in_night_window(now.hour) {
        return Decision::Skip(format!(
            "outside the night window, 00:00 to {NIGHT_END_HOUR:02}:00 local; the hour is {:02}",
            now.hour
        ));
    }
    decide(last, now.day)
}

/// The run service's key for the run of `today`: a second fire that day is the same run.
pub fn key(today: Day) -> String {
    format!("nightly-{today}")
}

/// The credential file the run service writes for `holder`. Only its path is named.
pub fn credential_path(holder: &str) -> PathBuf {
    Path::new(GRANTS).join(holder).join("credential")
}

/// An operator name the timer file and a folder path can carry: lowercase letters, digits, `-`
/// and `_`.
fn check_holder(holder: &str) -> Result<()> {
    if holder.is_empty()
        || !holder
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        bail!("nightly-timer: --holder '{holder}' is not an operator name (a-z, 0-9, - and _)");
    }
    Ok(())
}

/// Where this timer lives: the user's home, the checkout whose `.hylla/logs/nightly` it keeps, the
/// xtask program install copies to [`PROGRAM`], and the user id whose gui domain holds it.
#[derive(Debug, Clone)]
pub struct Place {
    pub home: PathBuf,
    pub root: PathBuf,
    pub exe: PathBuf,
    pub uid: u32,
}

impl Place {
    pub fn plist(&self) -> PathBuf {
        self.home
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist"))
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join(LOG_DIR)
    }

    /// The copy of xtask the timer file starts.
    pub fn program(&self) -> PathBuf {
        self.root.join(PROGRAM)
    }

    pub fn domain(&self) -> String {
        format!("gui/{}", self.uid)
    }
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The timer file: [`PROGRAM`]'s `fire` at [`HOUR`]:00 each night, in the checkout, as `holder`.
/// It has no fire at load, which would run by day. It carries no credential and no secret.
pub fn render_plist(place: &Place, holder: &str) -> String {
    let path = |p: &Path| xml(&p.to_string_lossy());
    let args: String = [
        path(&place.program()),
        "nightly-timer".to_owned(),
        "fire".to_owned(),
        "--holder".to_owned(),
        xml(holder),
    ]
    .iter()
    .map(|a| format!("\t\t<string>{a}</string>\n"))
    .collect();
    let log = path(&place.logs().join(LAUNCHD_LOG));
    let root = path(&place.root);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\t<string>{LABEL}</string>\n\
         \t<key>ProgramArguments</key>\n\t<array>\n{args}\t</array>\n\
         \t<key>WorkingDirectory</key>\n\t<string>{root}</string>\n\
         \t<key>StartCalendarInterval</key>\n\t<dict>\n\
         \t\t<key>Hour</key>\n\t\t<integer>{HOUR}</integer>\n\
         \t\t<key>Minute</key>\n\t\t<integer>0</integer>\n\
         \t</dict>\n\
         \t<key>ProcessType</key>\n\t<string>Background</string>\n\
         \t<key>StandardOutPath</key>\n\t<string>{log}</string>\n\
         \t<key>StandardErrorPath</key>\n\t<string>{log}</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// The calls into launchd, a seam so a test never reaches the real one.
pub trait Launchctl {
    /// Loads `plist` into `domain`.
    fn bootstrap(&mut self, domain: &str, plist: &Path) -> Result<()>;
    /// Unloads `label` from `domain`; false when it was not loaded.
    fn bootout(&mut self, domain: &str, label: &str) -> Result<bool>;
    /// launchd's account of `label` in `domain`, or None when it is not loaded.
    fn print(&mut self, domain: &str, label: &str) -> Result<Option<String>>;
}

/// The real `/bin/launchctl`.
pub struct RealLaunchctl;

const LAUNCHCTL: &str = "/bin/launchctl";

impl Launchctl for RealLaunchctl {
    fn bootstrap(&mut self, domain: &str, plist: &Path) -> Result<()> {
        let out = Command::new(LAUNCHCTL)
            .arg("bootstrap")
            .arg(domain)
            .arg(plist)
            .output()
            .context("starting launchctl bootstrap")?;
        if !out.status.success() {
            bail!(
                "launchctl bootstrap {domain} {} failed ({}): {}",
                plist.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    fn bootout(&mut self, domain: &str, label: &str) -> Result<bool> {
        let out = Command::new(LAUNCHCTL)
            .arg("bootout")
            .arg(format!("{domain}/{label}"))
            .output()
            .context("starting launchctl bootout")?;
        Ok(out.status.success())
    }

    fn print(&mut self, domain: &str, label: &str) -> Result<Option<String>> {
        let out = Command::new(LAUNCHCTL)
            .arg("print")
            .arg(format!("{domain}/{label}"))
            .output()
            .context("starting launchctl print")?;
        Ok(out
            .status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
    }
}

/// What the client printed for one `run-job`.
#[derive(Debug, Clone, Default)]
pub struct Handed {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The hand-over to the run service, a seam so a test never reaches the real one.
pub trait Heavy {
    /// `heavy run-job nightly --holder <holder> --key <key>`, with the credential file named. It
    /// calls `line` with each line the client prints on its standard output as it prints it, so
    /// the caller learns the run's id once the service has taken the run, hours before its end.
    fn run_job(
        &mut self,
        holder: &str,
        key: &str,
        credential: &Path,
        line: &mut dyn FnMut(&str),
    ) -> Result<Handed>;
}

/// The real client at [`HEAVY`].
pub struct RealHeavy;

impl Heavy for RealHeavy {
    fn run_job(
        &mut self,
        holder: &str,
        key: &str,
        credential: &Path,
        line: &mut dyn FnMut(&str),
    ) -> Result<Handed> {
        let mut child = Command::new(HEAVY)
            .args(["run-job", JOB, "--holder", holder, "--key", key])
            .env(CREDENTIAL_FILE_ENV, credential)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {HEAVY} run-job {JOB}"))?;
        let mut errors = child
            .stderr
            .take()
            .context("the client's stderr is not piped")?;
        let stderr = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = errors.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let out = child
            .stdout
            .take()
            .context("the client's stdout is not piped")?;
        let mut stdout = String::new();
        for bytes in std::io::BufReader::new(out).split(b'\n') {
            let bytes = bytes.with_context(|| format!("reading {HEAVY} run-job {JOB}'s output"))?;
            let text = String::from_utf8_lossy(&bytes);
            line(&text);
            stdout.push_str(&text);
            stdout.push('\n');
        }
        let status = child
            .wait()
            .with_context(|| format!("waiting for {HEAVY} run-job {JOB}"))?;
        Ok(Handed {
            code: status.code(),
            stdout,
            stderr: stderr.join().unwrap_or_default(),
        })
    }
}

/// What a handed run's client lines say: its id, its end line, and its output file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunSeen {
    pub id: Option<String>,
    pub end: Option<String>,
    pub output: Option<PathBuf>,
}

/// A run id as the client prints it: `r` and digits, as `r1422`.
fn is_id(word: &str) -> bool {
    word.strip_prefix('r')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The run id of the client's `<id> <state>` line, the line it prints once the service took the
/// run.
pub fn submitted_id(line: &str) -> Option<String> {
    let mut words = line.trim().split(' ');
    let id = words.next()?;
    (is_id(id) && words.next().is_some()).then(|| id.to_owned())
}

/// Reads the client's lines: `<id> <state>` once submitted, `heavy: <id> output <path>` and
/// `heavy: <id> <state> exit <n>` at the end.
pub fn read_client(handed: &Handed) -> RunSeen {
    let mut seen = RunSeen::default();
    for line in handed.stdout.lines().chain(handed.stderr.lines()) {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("heavy: ") {
            let mut words = rest.splitn(3, ' ');
            let (Some(id), Some(what)) = (words.next(), words.next()) else {
                continue;
            };
            if !is_id(id) {
                continue;
            }
            let tail = words.next();
            if what == "output" {
                seen.output = tail.map(PathBuf::from);
            } else if tail.is_some_and(|t| t.starts_with("exit ")) {
                seen.end = Some(line.to_owned());
            }
            seen.id.get_or_insert_with(|| id.to_owned());
        } else if seen.id.is_none() {
            seen.id = submitted_id(line);
        }
    }
    seen
}

/// The last line of a run's output that starts with `prefix`, as `NIGHTLY_RESULT:` or
/// `NIGHTLY_HEAD:`.
pub fn last_line(output: &str, prefix: &str) -> Option<String> {
    output
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with(prefix))
        .map(str::to_owned)
}

fn read_last(logs: &Path) -> Option<Day> {
    std::fs::read_to_string(logs.join(LAST_RUN))
        .ok()
        .and_then(|t| Day::parse(&t))
}

fn write_last(logs: &Path, day: Day) -> Result<()> {
    let path = logs.join(LAST_RUN);
    std::fs::write(&path, format!("{day}\n")).with_context(|| format!("writing {}", path.display()))
}

/// Appends one line to the fire log and keeps its newest [`KEEP_FIRE_LINES`].
fn log_fire(logs: &Path, today: Day, line: &str) -> Result<()> {
    let path = logs.join(FIRES_LOG);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let new = format!("{today} {line}");
    let mut lines: Vec<&str> = old.lines().collect();
    lines.push(&new);
    let from = lines.len().saturating_sub(KEEP_FIRE_LINES);
    let mut text = lines[from..].join("\n");
    text.push('\n');
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

/// Removes all but the newest [`KEEP_RESULTS`] result files; their dated names sort by age.
fn trim_results(logs: &Path) -> Result<()> {
    let mut results: Vec<PathBuf> = std::fs::read_dir(logs)
        .with_context(|| format!("reading {}", logs.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "result"))
        .collect();
    results.sort();
    let extra = results.len().saturating_sub(KEEP_RESULTS);
    for old in &results[..extra] {
        std::fs::remove_file(old).with_context(|| format!("removing {}", old.display()))?;
    }
    Ok(())
}

/// Empties launchd's log of the fire once it passes [`LAUNCHD_LOG_MAX`].
fn trim_launchd_log(logs: &Path) -> Result<()> {
    let path = logs.join(LAUNCHD_LOG);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LAUNCHD_LOG_MAX) {
        std::fs::File::create(&path).with_context(|| format!("emptying {}", path.display()))?;
    }
    Ok(())
}

/// Copies the xtask program at `place.exe` to [`PROGRAM`] in the checkout, through a new file
/// renamed over the old one, so a fire that runs the old copy keeps its file.
fn put_program(place: &Place) -> Result<PathBuf> {
    let to = place.program();
    let dir = to.parent().expect("the program has a folder");
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let new = dir.join("nightly-timer.new");
    std::fs::copy(&place.exe, &new)
        .with_context(|| format!("copying {} to {}", place.exe.display(), new.display()))?;
    std::fs::rename(&new, &to)
        .with_context(|| format!("moving {} to {}", new.display(), to.display()))?;
    Ok(to)
}

/// Asks launchd up to `tries` times, `pause` apart, until it no longer finds the timer in
/// `domain`. launchd unloads a job after bootout returns, and a bootstrap before then fails.
fn wait_unloaded(
    launchd: &mut dyn Launchctl,
    domain: &str,
    tries: u32,
    pause: Duration,
) -> Result<()> {
    for n in 0..tries {
        if launchd.print(domain, LABEL)?.is_none() {
            return Ok(());
        }
        if n + 1 < tries {
            std::thread::sleep(pause);
        }
    }
    bail!(
        "nightly-timer: launchd still has {domain}/{LABEL} after bootout and {tries} checks; \
         nothing new is loaded, run install again"
    )
}

/// Puts the timer in place: copies this program to [`PROGRAM`], writes the timer file into
/// `~/Library/LaunchAgents` and loads it. A timer already loaded is unloaded first, and gone, so an
/// install replaces it. It records no run, so with none recorded the first fire inside the night
/// window runs.
pub fn install(place: &Place, holder: &str, today: Day, launchd: &mut dyn Launchctl) -> Result<()> {
    check_holder(holder)?;
    let logs = place.logs();
    std::fs::create_dir_all(&logs).with_context(|| format!("making {}", logs.display()))?;
    let program = put_program(place)?;
    let plist = place.plist();
    let dir = plist.parent().expect("the timer file has a folder");
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    std::fs::write(&plist, render_plist(place, holder))
        .with_context(|| format!("writing {}", plist.display()))?;
    let domain = place.domain();
    launchd.bootout(&domain, LABEL)?;
    wait_unloaded(launchd, &domain, UNLOAD_TRIES, UNLOAD_PAUSE)?;
    launchd.bootstrap(&domain, &plist)?;
    let first = match read_last(&logs) {
        None => "no run is recorded, so the first fire inside the window runs".to_owned(),
        Some(last) => format!("the last run was {last}"),
    };
    log_fire(&logs, today, &format!("installed: {first}"))?;
    println!(
        "nightly-timer: {LABEL} loaded in {domain} from {}; it starts {} at {HOUR:02}:00, runs only \
         from 00:00 to {NIGHT_END_HOUR:02}:00 local and every {EVERY_DAYS} nights as `{holder}`; \
         {first}; logging in {}",
        plist.display(),
        program.display(),
        logs.display()
    );
    Ok(())
}

/// Removes `path`; false when there was none.
fn remove_file(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

/// Takes the timer away: unloads it and removes its file and its copy of the program. Its log
/// folder stays, with the results.
pub fn remove(place: &Place, launchd: &mut dyn Launchctl) -> Result<()> {
    let domain = place.domain();
    let loaded = launchd.bootout(&domain, LABEL)?;
    let plist = place.plist();
    let had = remove_file(&plist)?;
    let program = place.program();
    let had_program = remove_file(&program)?;
    println!(
        "nightly-timer: {LABEL} {} in {domain}; {} {}; {} {}; {} stays",
        if loaded { "unloaded" } else { "was not loaded" },
        if had { "removed" } else { "no file at" },
        plist.display(),
        if had_program {
            "removed"
        } else {
            "no program at"
        },
        program.display(),
        place.logs().display()
    );
    Ok(())
}

/// Says whether the timer file and its program exist, whether it is loaded, the last run, and
/// what a fire inside tonight's window does.
pub fn status(place: &Place, today: Day, launchd: &mut dyn Launchctl) -> Result<String> {
    let plist = place.plist();
    let program = place.program();
    let loaded = launchd.print(&place.domain(), LABEL)?.is_some();
    let last = read_last(&place.logs());
    let next = match decide(last, today) {
        Decision::Run(why) => format!("runs: {why}"),
        Decision::Skip(why) => format!("skips: {why}"),
    };
    let present = |p: &Path| if p.is_file() { "present" } else { "absent" };
    Ok(format!(
        "nightly-timer: {LABEL}: file {} ({}); program {} ({}); {}; last run {}; a fire in \
         today's window {next}",
        plist.display(),
        present(&plist),
        program.display(),
        present(&program),
        if loaded { "loaded" } else { "not loaded" },
        last.map_or_else(|| "none".to_owned(), |d| d.to_string()),
    ))
}

/// One fire: decide, and when this night runs, hand the job over, record the run once the
/// service has taken it, wait for its end, then write its result file. A refused hand-over
/// records no run, so the next fire asks again. Every end of a fire that ran leaves a line in the
/// fire log.
pub fn fire(root: &Path, holder: &str, now: Now, heavy: &mut dyn Heavy) -> Result<()> {
    check_holder(holder)?;
    let today = now.day;
    let logs = root.join(LOG_DIR);
    std::fs::create_dir_all(&logs).with_context(|| format!("making {}", logs.display()))?;
    trim_launchd_log(&logs)?;
    let why = match decide_at(read_last(&logs), now) {
        Decision::Skip(why) => return log_fire(&logs, today, &format!("skipped: {why}")),
        Decision::Run(why) => why,
    };
    let key = key(today);
    let mut taken: Option<String> = None;
    let mut unrecorded: Option<anyhow::Error> = None;
    let handed = heavy.run_job(holder, &key, &credential_path(holder), &mut |line| {
        if taken.is_some() {
            return;
        }
        if let Some(id) = submitted_id(line) {
            if let Err(e) = write_last(&logs, today) {
                unrecorded = Some(e);
            }
            taken = Some(id);
        }
    });
    let handed = match handed {
        Ok(handed) => handed,
        Err(e) => {
            let run = taken
                .as_deref()
                .map_or_else(String::new, |id| format!("; run {id}"));
            log_fire(
                &logs,
                today,
                &format!("failed: {why}; key {key}{run}; the client failed: {e:#}"),
            )?;
            return Err(e);
        }
    };
    if let Some(e) = &unrecorded {
        log_fire(&logs, today, &format!("unrecorded: key {key}; {e:#}"))?;
    }
    let seen = read_client(&handed);
    let Some(id) = seen.id.clone().or(taken) else {
        let said = handed
            .stderr
            .lines()
            .chain(handed.stdout.lines())
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("no output")
            .trim()
            .to_owned();
        log_fire(
            &logs,
            today,
            &format!("refused: {why}; key {key}; exit {:?}: {said}", handed.code),
        )?;
        bail!("nightly-timer: the run service took no run: {said}");
    };
    let output_text = seen
        .output
        .as_deref()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let result = output_text
        .as_deref()
        .and_then(|o| last_line(o, "NIGHTLY_RESULT:"))
        .unwrap_or_else(|| {
            "NIGHTLY_RESULT: UNKNOWN (no result line in the run's output)".to_owned()
        });
    let head = output_text
        .as_deref()
        .and_then(|o| last_line(o, "NIGHTLY_HEAD:"))
        .unwrap_or_else(|| "NIGHTLY_HEAD: UNKNOWN (no head line in the run's output)".to_owned());
    let end = seen
        .end
        .clone()
        .unwrap_or_else(|| format!("no end line; the client exited {:?}", handed.code));
    let output = seen
        .output
        .as_deref()
        .map_or_else(|| "unknown".to_owned(), |p| p.display().to_string());
    let file = logs.join(format!("{today}.result"));
    let mut f =
        std::fs::File::create(&file).with_context(|| format!("writing {}", file.display()))?;
    writeln!(
        f,
        "{result}\n{head}\nrun: {id}\nkey: {key}\nend: {end}\noutput: {output}"
    )?;
    log_fire(&logs, today, &format!("ran: {why}; run {id}; {result}"))?;
    trim_results(&logs)?;
    match unrecorded {
        Some(e) => Err(e.context("nightly-timer: the run ran, but its date is not recorded")),
        None => Ok(()),
    }
}

const USAGE: &str =
    "usage: cargo xtask nightly-timer <install [--holder <operator>]|remove|status>";

fn holder_flag(args: &[String]) -> Result<String> {
    match args {
        [] => Ok(DEFAULT_HOLDER.to_owned()),
        [flag, holder] if flag == "--holder" => Ok(holder.clone()),
        _ => bail!("nightly-timer: unexpected arguments {args:?}\n{USAGE}"),
    }
}

#[cfg(target_os = "macos")]
fn uid() -> u32 {
    // SAFETY: getuid takes no argument and always succeeds.
    unsafe { libc::getuid() }
}

#[cfg(not(target_os = "macos"))]
fn uid() -> u32 {
    0
}

/// The real place: the user's home, the checkout at `root`, this program, this user.
fn real_place(root: &Path) -> Result<Place> {
    if !cfg!(target_os = "macos") {
        bail!("nightly-timer: launchd is macOS only");
    }
    let home = std::env::var_os("HOME").context("nightly-timer: HOME is not set")?;
    Ok(Place {
        home: PathBuf::from(home),
        root: root.to_path_buf(),
        exe: std::env::current_exe().context("nightly-timer: this program's path")?,
        uid: uid(),
    })
}

/// `cargo xtask nightly-timer`; `fire` is what launchd runs.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let Some((what, rest)) = args.split_first() else {
        bail!("{USAGE}");
    };
    match what.as_str() {
        "install" => {
            let holder = holder_flag(rest)?;
            install(
                &real_place(root)?,
                &holder,
                Now::local()?.day,
                &mut RealLaunchctl,
            )
        }
        "remove" if rest.is_empty() => remove(&real_place(root)?, &mut RealLaunchctl),
        "status" if rest.is_empty() => {
            println!(
                "{}",
                status(&real_place(root)?, Now::local()?.day, &mut RealLaunchctl)?
            );
            Ok(())
        }
        "fire" => fire(root, &holder_flag(rest)?, Now::local()?, &mut RealHeavy),
        _ => bail!("{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        Day::parse(text).unwrap_or_else(|| panic!("{text} is a date"))
    }

    #[test]
    fn a_date_reads_and_prints_the_same() {
        assert_eq!(Day(0).to_string(), "1970-01-01");
        for text in ["2026-11-29", "2024-02-29", "2000-03-01", "1999-12-31"] {
            assert_eq!(day(text).to_string(), text);
        }
        assert_eq!(day("2026-03-01").0 - day("2026-02-28").0, 1);
        assert_eq!(Day::parse("2026-02-30"), None);
        assert_eq!(Day::parse("2026-13-01"), None);
        assert_eq!(Day::parse("garbage"), None);
    }

    /// Every other night: the night after a run skips, the second runs, and a missed night runs at
    /// the next fire; no record and a record after today run.
    #[test]
    fn a_night_runs_two_days_after_the_last_run_or_later() {
        let last = day("2026-11-27");
        let at = |d: &str| decide(Some(last), day(d));
        assert!(
            matches!(at("2026-11-27"), Decision::Skip(_)),
            "{:?}",
            at("2026-11-27")
        );
        assert!(
            matches!(at("2026-11-28"), Decision::Skip(_)),
            "{:?}",
            at("2026-11-28")
        );
        assert!(matches!(at("2026-11-29"), Decision::Run(ref w) if w.contains("due")));
        assert!(matches!(at("2026-12-02"), Decision::Run(ref w) if w.contains("missed")));
        assert!(matches!(at("2026-11-20"), Decision::Run(ref w) if w.contains("wrong")));
        assert!(matches!(decide(None, last), Decision::Run(_)));
    }

    /// The night window: 00:00 to before 06:00 local, and launchd's 03:00 is inside it. Outside
    /// it a fire skips whatever the record says; inside it the record decides.
    #[test]
    fn a_fire_runs_only_inside_the_night_window() {
        assert!(in_night_window(HOUR));
        for hour in 0..NIGHT_END_HOUR {
            assert!(in_night_window(hour), "{hour}");
        }
        for hour in NIGHT_END_HOUR..24 {
            assert!(!in_night_window(hour), "{hour}");
        }
        let today = day("2026-11-29");
        let at = |hour| decide_at(None, Now { day: today, hour });
        assert!(matches!(at(0), Decision::Run(_)));
        assert!(matches!(at(5), Decision::Run(_)));
        assert!(
            matches!(at(6), Decision::Skip(ref w) if w.starts_with("outside the night window")),
            "{:?}",
            at(6)
        );
        assert!(matches!(at(23), Decision::Skip(_)));
        let ran_today = decide_at(
            Some(today),
            Now {
                day: today,
                hour: 3,
            },
        );
        assert!(matches!(ran_today, Decision::Skip(ref w) if w.contains("today")));
    }

    /// The local clock gives a real date and an hour of the day.
    #[test]
    fn the_local_time_is_a_date_and_an_hour() {
        let now = Now::local().unwrap();
        assert!(now.hour < 24, "{now:?}");
        assert!(day("2026-01-01") <= now.day, "{now:?}");
        let at_epoch = local_at(0).unwrap();
        assert!((Day(-1)..=Day(1)).contains(&at_epoch.day), "{at_epoch:?}");
    }

    /// The client prints run ids as `r` and digits; only its `<id> <state>` line names the taken
    /// run.
    #[test]
    fn a_run_id_is_r_and_digits() {
        assert_eq!(submitted_id("r1422 queued"), Some("r1422".to_owned()));
        assert_eq!(
            submitted_id("r7 queued (same key, same run)"),
            Some("r7".to_owned())
        );
        for no in [
            "1422 queued",
            "r queued",
            "rx1 queued",
            "r1422",
            "heavy: r1 running",
            "",
        ] {
            assert_eq!(submitted_id(no), None, "{no}");
        }
    }

    fn place(home: &Path, root: &Path) -> Place {
        Place {
            home: home.to_path_buf(),
            root: root.to_path_buf(),
            exe: PathBuf::from("/build/debug/xtask"),
            uid: 501,
        }
    }

    #[test]
    fn the_timer_file_fires_at_three_as_the_holder_and_names_no_secret() {
        let p = place(Path::new("/home/u"), Path::new("/repo & co"));
        let text = render_plist(&p, "orch");
        assert!(text.contains("<string>io.hylla.nightly</string>"), "{text}");
        assert!(
            text.contains("<key>Hour</key>\n\t\t<integer>3</integer>"),
            "{text}"
        );
        assert!(
            text.contains("<key>Minute</key>\n\t\t<integer>0</integer>"),
            "{text}"
        );
        assert!(!text.contains("RunAtLoad"), "{text}");
        assert!(
            text.contains(
                "\t\t<string>/repo &amp; co/.hylla/bin/nightly-timer</string>\n\
                 \t\t<string>nightly-timer</string>\n\
                 \t\t<string>fire</string>\n\t\t<string>--holder</string>\n\
                 \t\t<string>orch</string>\n"
            ),
            "{text}"
        );
        assert!(!text.contains("/build/debug/xtask"), "{text}");
        assert!(text.contains("<string>/repo &amp; co</string>"), "{text}");
        assert!(
            text.contains("/repo &amp; co/.hylla/logs/nightly/launchd.log"),
            "{text}"
        );
        assert!(!text.contains("credential"), "{text}");
        assert_eq!(
            p.plist(),
            Path::new("/home/u/Library/LaunchAgents/io.hylla.nightly.plist")
        );
        assert_eq!(
            credential_path("orch"),
            Path::new("/Volumes/HyllaBuild/heavy-queue/grants/orch/credential")
        );
    }

    /// A launchd stand-in. After a bootout it still finds the job for `linger` more prints, as
    /// launchd does while it unloads.
    #[derive(Default)]
    struct FakeLaunchd {
        calls: Vec<String>,
        loaded: bool,
        linger: u32,
        lingering: u32,
    }

    impl Launchctl for FakeLaunchd {
        fn bootstrap(&mut self, domain: &str, plist: &Path) -> Result<()> {
            self.calls
                .push(format!("bootstrap {domain} {}", plist.display()));
            if self.loaded || self.lingering > 0 {
                bail!("bootstrap while the job is still loaded");
            }
            self.loaded = true;
            Ok(())
        }
        fn bootout(&mut self, domain: &str, label: &str) -> Result<bool> {
            self.calls.push(format!("bootout {domain}/{label}"));
            let was = std::mem::take(&mut self.loaded);
            if was {
                self.lingering = self.linger;
            }
            Ok(was)
        }
        fn print(&mut self, domain: &str, label: &str) -> Result<Option<String>> {
            self.calls.push(format!("print {domain}/{label}"));
            if self.loaded {
                return Ok(Some(String::new()));
            }
            if self.lingering > 0 {
                self.lingering -= 1;
                return Ok(Some(String::new()));
            }
            Ok(None)
        }
    }

    /// Install copies the program into the checkout, writes the timer file under the given home
    /// and loads it in the user's gui domain once launchd has let the old one go; it records no
    /// run. Remove unloads it and takes the file and the program.
    #[test]
    fn install_and_remove_touch_only_the_given_home_through_the_seam() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let build = tempfile::tempdir().unwrap();
        let mut p = place(home.path(), root.path());
        p.exe = build.path().join("xtask");
        std::fs::write(&p.exe, "the xtask program").unwrap();
        let mut launchd = FakeLaunchd::default();
        let today = day("2026-11-29");
        install(&p, "orch", today, &mut launchd).unwrap();
        let plist = p.plist();
        assert!(plist.starts_with(home.path()));
        assert_eq!(
            std::fs::read_to_string(&plist).unwrap(),
            render_plist(&p, "orch")
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(PROGRAM)).unwrap(),
            "the xtask program"
        );
        assert_eq!(
            launchd.calls,
            [
                "bootout gui/501/io.hylla.nightly".to_owned(),
                "print gui/501/io.hylla.nightly".to_owned(),
                format!("bootstrap gui/501 {}", plist.display()),
            ]
        );
        assert_eq!(read_last(&p.logs()), None, "install records no run");
        assert!(matches!(
            decide_at(
                read_last(&p.logs()),
                Now {
                    day: today,
                    hour: HOUR
                }
            ),
            Decision::Run(_)
        ));
        let said = status(&p, today, &mut launchd).unwrap();
        assert!(said.contains("(present); program "), "{said}");
        assert!(
            said.contains("nightly-timer (present); loaded; last run none"),
            "{said}"
        );
        write_last(&p.logs(), day("2026-11-01")).unwrap();
        std::fs::write(&p.exe, "a newer xtask").unwrap();
        launchd.linger = 2;
        launchd.calls.clear();
        install(&p, "orch", today, &mut launchd).unwrap();
        assert_eq!(
            launchd.calls,
            [
                "bootout gui/501/io.hylla.nightly".to_owned(),
                "print gui/501/io.hylla.nightly".to_owned(),
                "print gui/501/io.hylla.nightly".to_owned(),
                "print gui/501/io.hylla.nightly".to_owned(),
                format!("bootstrap gui/501 {}", plist.display()),
            ],
            "the new timer loads only once launchd no longer finds the old one"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(PROGRAM)).unwrap(),
            "a newer xtask"
        );
        assert_eq!(
            read_last(&p.logs()),
            Some(day("2026-11-01")),
            "a second install keeps the record"
        );
        launchd.linger = 0;
        remove(&p, &mut launchd).unwrap();
        assert!(!plist.exists());
        assert!(
            !root.path().join(PROGRAM).exists(),
            "remove takes the program"
        );
        assert!(
            launchd
                .calls
                .last()
                .unwrap()
                .starts_with("bootout gui/501/")
        );
        assert!(!launchd.loaded);
        assert!(p.logs().is_dir(), "the logs stay");
        let said = status(&p, today, &mut launchd).unwrap();
        assert!(
            said.contains("nightly-timer (absent); not loaded"),
            "{said}"
        );
        assert!(install(&p, "../x", today, &mut launchd).is_err());
    }

    /// The wait for launchd to let the old timer go is bounded: past its tries it fails and loads
    /// nothing.
    #[test]
    fn the_wait_for_the_old_timer_to_unload_is_bounded() {
        let mut launchd = FakeLaunchd {
            loaded: true,
            linger: u32::MAX,
            ..FakeLaunchd::default()
        };
        launchd.bootout("gui/501", LABEL).unwrap();
        let e = wait_unloaded(&mut launchd, "gui/501", 3, Duration::ZERO).unwrap_err();
        assert!(
            e.to_string().contains("still has gui/501/io.hylla.nightly"),
            "{e}"
        );
        assert_eq!(
            launchd
                .calls
                .iter()
                .filter(|c| c.starts_with("print "))
                .count(),
            3
        );
        assert!(!launchd.calls.iter().any(|c| c.starts_with("bootstrap ")));
    }

    /// A run service stand-in: it feeds each stdout line to the caller, notes what the record
    /// said after the first, and then returns what it was given, or fails to start.
    struct FakeHeavy {
        handed: Handed,
        asked: Vec<(String, String, PathBuf)>,
        logs: Option<PathBuf>,
        last_at_first_line: Option<Option<Day>>,
        cannot_start: bool,
    }

    impl FakeHeavy {
        fn new(handed: Handed) -> Self {
            Self {
                handed,
                asked: Vec::new(),
                logs: None,
                last_at_first_line: None,
                cannot_start: false,
            }
        }
    }

    impl Heavy for FakeHeavy {
        fn run_job(
            &mut self,
            holder: &str,
            key: &str,
            credential: &Path,
            line: &mut dyn FnMut(&str),
        ) -> Result<Handed> {
            self.asked
                .push((holder.to_owned(), key.to_owned(), credential.to_path_buf()));
            if self.cannot_start {
                bail!("starting {HEAVY} run-job {JOB}: No such file or directory");
            }
            for (n, l) in self.handed.stdout.lines().enumerate() {
                line(l);
                if n == 0 {
                    self.last_at_first_line = Some(self.logs.as_deref().and_then(read_last));
                }
            }
            Ok(self.handed.clone())
        }
    }

    fn at_three(text: &str) -> Now {
        Now {
            day: day(text),
            hour: HOUR,
        }
    }

    /// A due fire hands the job over under the day's key, records the run as soon as the client
    /// names it, and writes the run's result file with its `NIGHTLY_RESULT` and `NIGHTLY_HEAD`
    /// lines and run id; the next night skips without asking.
    #[test]
    fn a_due_fire_writes_the_result_file_and_the_next_night_skips() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("output.log");
        std::fs::write(
            &out,
            "NIGHTLY_HEAD: abc; branch: main; tree: clean; files differing from origin/main: 0\n\
             NIGHTLY_RESULT: FAIL\n",
        )
        .unwrap();
        let logs = root.path().join(LOG_DIR);
        let mut heavy = FakeHeavy::new(Handed {
            code: Some(1),
            stdout: "r42 queued\n".to_owned(),
            stderr: format!(
                "heavy: r42 running\nheavy: r42 output {}\nheavy: r42 failed exit 1\n",
                out.display()
            ),
        });
        heavy.logs = Some(logs.clone());
        std::fs::create_dir_all(&logs).unwrap();
        write_last(&logs, day("2026-11-27")).unwrap();
        fire(root.path(), "orch", at_three("2026-11-29"), &mut heavy).unwrap();
        assert_eq!(
            heavy.asked,
            [(
                "orch".to_owned(),
                "nightly-2026-11-29".to_owned(),
                credential_path("orch")
            )]
        );
        assert_eq!(
            heavy.last_at_first_line,
            Some(Some(day("2026-11-29"))),
            "the run is recorded once the service took it, before the client returns"
        );
        let result = std::fs::read_to_string(logs.join("2026-11-29.result")).unwrap();
        assert!(
            result.starts_with(
                "NIGHTLY_RESULT: FAIL\nNIGHTLY_HEAD: abc; branch: main; tree: clean; \
                 files differing from origin/main: 0\nrun: r42\n"
            ),
            "{result}"
        );
        assert!(result.contains("end: heavy: r42 failed exit 1"), "{result}");
        assert_eq!(read_last(&logs), Some(day("2026-11-29")));
        fire(root.path(), "orch", at_three("2026-11-30"), &mut heavy).unwrap();
        assert_eq!(heavy.asked.len(), 1, "the next night skips");
        let fires = std::fs::read_to_string(logs.join(FIRES_LOG)).unwrap();
        assert!(fires.contains("2026-11-29 ran: "), "{fires}");
        assert!(fires.contains("2026-11-30 skipped: "), "{fires}");
    }

    /// A fire outside the night window asks nothing and records nothing.
    #[test]
    fn a_fire_by_day_skips_and_records_nothing() {
        let root = tempfile::tempdir().unwrap();
        let mut heavy = FakeHeavy::new(Handed::default());
        let noon = Now {
            day: day("2026-11-29"),
            hour: 12,
        };
        fire(root.path(), "orch", noon, &mut heavy).unwrap();
        assert!(heavy.asked.is_empty());
        let logs = root.path().join(LOG_DIR);
        assert_eq!(read_last(&logs), None);
        let fires = std::fs::read_to_string(logs.join(FIRES_LOG)).unwrap();
        assert!(
            fires.contains("2026-11-29 skipped: outside the night window"),
            "{fires}"
        );
    }

    /// A refused hand-over records no run, so the next fire asks again.
    #[test]
    fn a_refused_fire_records_no_run() {
        let root = tempfile::tempdir().unwrap();
        let mut heavy = FakeHeavy::new(Handed {
            code: Some(77),
            stdout: String::new(),
            stderr: "heavy: denied: no such operator job for this requester\n".to_owned(),
        });
        let e = fire(root.path(), "orch", at_three("2026-11-29"), &mut heavy).unwrap_err();
        assert!(e.to_string().contains("no such operator job"), "{e}");
        let logs = root.path().join(LOG_DIR);
        assert_eq!(read_last(&logs), None);
        let fires = std::fs::read_to_string(logs.join(FIRES_LOG)).unwrap();
        assert!(fires.contains("refused: "), "{fires}");
        assert!(fire(root.path(), "orch", at_three("2026-11-30"), &mut heavy).is_err());
        assert_eq!(heavy.asked.len(), 2);
    }

    /// A client that cannot start leaves its error in the fire log and records no run.
    #[test]
    fn a_client_that_cannot_start_is_logged() {
        let root = tempfile::tempdir().unwrap();
        let mut heavy = FakeHeavy::new(Handed::default());
        heavy.cannot_start = true;
        let e = fire(root.path(), "orch", at_three("2026-11-29"), &mut heavy).unwrap_err();
        assert!(e.to_string().contains("No such file"), "{e}");
        let logs = root.path().join(LOG_DIR);
        assert_eq!(read_last(&logs), None);
        let fires = std::fs::read_to_string(logs.join(FIRES_LOG)).unwrap();
        assert!(
            fires.contains("2026-11-29 failed: ") && fires.contains("No such file"),
            "{fires}"
        );
    }

    #[test]
    fn the_folder_keeps_its_limits() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..(KEEP_RESULTS + 3) {
            let name = format!("{}.result", Day(20_000 + i64::try_from(n).unwrap()));
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        trim_results(dir.path()).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), KEEP_RESULTS);
        assert_eq!(left[0], format!("{}.result", Day(20_003)));
        for n in 0..(KEEP_FIRE_LINES + 5) {
            log_fire(dir.path(), Day(0), &format!("line {n}")).unwrap();
        }
        let fires = std::fs::read_to_string(dir.path().join(FIRES_LOG)).unwrap();
        assert_eq!(fires.lines().count(), KEEP_FIRE_LINES);
        assert!(fires.ends_with(&format!("line {}\n", KEEP_FIRE_LINES + 4)));
    }
}
