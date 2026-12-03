//! Fails a tier that leaves a test app running.
//!
//! A test app (bundle id `app.hylla.test.…`) keeps a Dock tile while it runs, on purpose, so
//! one a run never ended piles up in the Dock. The app suites launch each one from a copy,
//! `<dir>/<id>.app`, under an id that starts with [`LAUNCH_ID_PREFIX`], and hold the lock file
//! `<dir>/<id>.lock` while the launch lives (`app/src-tauri/tests/background/mod.rs`). Lanes on
//! one Mac run the same tests with the same ids, and a lane's scratch root decides `<dir>`, so the
//! lock is found beside the copy the app runs from. A running test app whose lock a live run holds
//! is that run's, not a leftover; one whose lock nothing holds outlived the run that started it.
//! A test build that runs from no such copy (a lane's slot build, the shared front-end build) was
//! started by no test run: it is named and not counted.
//!
//! This check only reads and reports. It never signals or ends a process.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};

/// The bundle id prefix of every test build.
pub const TEST_ID_PREFIX: &str = "app.hylla.test.";

/// The prefix of every id the app suites' harness launches a copy under.
pub const LAUNCH_ID_PREFIX: &str = "app.hylla.test.bg-";

/// The line a host with no test apps prints.
pub const SKIPPED: &str = "SKIP test-apps-left: not macOS, so no test app runs here and none is \
                           looked for (a declared skip, not a pass)";

/// How long one wait of the settle lasts.
pub const SETTLE_STEP: Duration = Duration::from_millis(250);

/// How many waits the settle takes at most: 10 s of [`SETTLE_STEP`]s.
pub const SETTLE_WAITS: u32 = 40;

/// One app `lsappinfo list` names, with a pid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub pid: u32,
    /// The executable it runs, when its record names one.
    pub path: Option<String>,
    /// LaunchServices keeps the record because processes the app started still run, though the
    /// app's own process has ended (`(exited-with-subordinates)`).
    pub exited: bool,
    /// The pids its record lists as related (`relatedCoalitionPIDs`): for an ended app, the
    /// processes it started that keep its record, not all of them run from its copy (a shell it
    /// started is one).
    pub related: Vec<u32>,
}

impl App {
    /// The pid as a person must read it: an ended app's pid names no process to quit.
    fn pid_shown(&self) -> String {
        if self.exited {
            format!("pid {} (ended)", self.pid)
        } else {
            format!("pid {}", self.pid)
        }
    }

    fn path_shown(&self) -> &str {
        self.path.as_deref().unwrap_or("")
    }

    /// What a person must do to end it.
    fn to_end(&self) -> String {
        if !self.exited {
            return "Quit the named app.".to_owned();
        }
        if self.related.is_empty() {
            let copy = self.path.as_deref().map_or_else(
                || "its copy".to_owned(),
                |p| {
                    copy_bundle(Path::new(p), &self.id)
                        .map_or_else(|| p.to_owned(), |c| c.display().to_string())
                },
            );
            return format!("its app has ended; end the processes that still run from {copy}.");
        }
        let pids: Vec<String> = self.related.iter().map(u32::to_string).collect();
        format!(
            "its app has ended; the processes it started still run: end those its record \
             names: pids {}.",
            pids.join(", ")
        )
    }
}

/// Whether a live run holds the lock of an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    /// A live run holds it: that run's app.
    Held,
    /// No run holds it, or there is no lock file: nobody owns the app.
    Free,
}

/// What one look found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Launched from a harness copy, and no live run holds its lock.
    pub leftovers: Vec<App>,
    /// Launched from a harness copy, and a live run holds its lock.
    pub held: Vec<App>,
    /// A test build that runs from no harness copy: no test run started it.
    pub foreign: Vec<App>,
    /// Each test app whose owner this look could not tell, with why.
    pub unread: Vec<String>,
}

/// The step a ci-job runs after the tests of a job that launches test apps.
pub fn step(_: &Path) -> Result<()> {
    check("after this job's tests")
}

/// The hand command and the step: lists the running test apps and fails naming each one no live
/// run holds. `when` says when the look runs, for the message.
pub fn check(when: &str) -> Result<()> {
    let lines = judge(
        cfg!(target_os = "macos"),
        when,
        &mut list_apps,
        &mut |app| {
            let path = app.path.as_deref().map(Path::new);
            lock_of(path.and_then(|p| copy_dir(p, &app.id)), &app.id)
        },
        &mut std::thread::sleep,
    )?;
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

/// The look itself, over a listing, a lock reader and a sleeper a test can fake. Returns the lines
/// to print when no leftover runs; off macOS, only the line that names the skip.
///
/// A first look that finds a leftover, or a test app whose owner it cannot tell, looks again every
/// [`SETTLE_STEP`], up to [`SETTLE_WAITS`] times, and stops at the first look that finds
/// neither. The last look decides both: an app that left the list, or whose lock a run took or
/// became readable, meanwhile is judged as that look sees it, and an app that came back under a
/// new pid is judged as the new one.
///
/// # Errors
/// A leftover runs at the last look (each named with its pid, the path it runs from and what to
/// end), any look's listing failed, or a test app's owner could not be told: never a silent pass.
pub fn judge(
    macos: bool,
    when: &str,
    list: &mut dyn FnMut() -> Result<String, String>,
    lock: &mut dyn FnMut(&App) -> Result<Lock, String>,
    wait: &mut dyn FnMut(Duration),
) -> Result<Vec<String>> {
    if !macos {
        return Ok(vec![SKIPPED.to_owned()]);
    }
    let mut found = look(when, list, lock)?;
    let mut waits = 0;
    // A settle before the judgement, not a retry of a test: LaunchServices drops an ended app's
    // record, its helpers end and its run lets go of its lock a moment after the process the
    // harness waits for has gone.
    while !(found.leftovers.is_empty() && found.unread.is_empty()) && waits < SETTLE_WAITS {
        wait(SETTLE_STEP);
        waits += 1;
        found = look(when, list, lock)?;
    }
    let settled = if waits == 0 {
        String::new()
    } else {
        format!(
            " after {} looks over {:.2} s of settle",
            waits + 1,
            (SETTLE_STEP * waits).as_secs_f64()
        )
    };
    let mut lines: Vec<String> = found
        .held
        .iter()
        .map(|a| {
            format!(
                "test-apps-left: {} {} runs, held by a live run, not counted ({})",
                a.id,
                a.pid_shown(),
                a.path_shown()
            )
        })
        .collect();
    lines.extend(found.foreign.iter().map(|a| {
        format!(
            "test-apps-left: {} {} runs from no test copy, so no test run started it; not \
             counted ({})",
            a.id,
            a.pid_shown(),
            a.path_shown()
        )
    }));
    if found.leftovers.is_empty() && found.unread.is_empty() {
        lines.push(format!(
            "test-apps-left ({when}): ok{settled}, no test app runs that a live run does \
             not hold"
        ));
        return Ok(lines);
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    if !found.leftovers.is_empty() {
        text.push_str(&format!(
            "test-apps-left ({when}): {} test app(s) still run and no live run holds \
             them{settled}:",
            found.leftovers.len()
        ));
        for a in &found.leftovers {
            text.push_str(&format!(
                "\n  {} {} from {}: {}",
                a.id,
                a.pid_shown(),
                a.path_shown(),
                a.to_end()
            ));
        }
        text.push_str(
            "\nThe run that left it running is the fault to fix: a test must end every app it \
             starts. It may be older than this run: a leftover of any run fails this check until \
             it is ended.",
        );
    }
    for why in &found.unread {
        text.push_str(&format!(
            "\ntest-apps-left ({when}): cannot tell whether a live run holds {why}{settled}"
        ));
    }
    bail!("{text}")
}

/// One listing, each test app sorted by who owns it.
fn look(
    when: &str,
    list: &mut dyn FnMut() -> Result<String, String>,
    lock: &mut dyn FnMut(&App) -> Result<Lock, String>,
) -> Result<Found> {
    let listed = match list() {
        Ok(text) => text,
        Err(why) => bail!("test-apps-left ({when}): no list of running apps: {why}"),
    };
    let apps = match parse(&listed) {
        Ok(apps) => apps,
        Err(why) => bail!("test-apps-left ({when}): {why}"),
    };
    let mut found = Found::default();
    for app in apps
        .into_iter()
        .filter(|a| a.id.starts_with(TEST_ID_PREFIX))
    {
        let Some(path) = app.path.as_deref() else {
            found.unread.push(format!(
                "{} pid {}: its record names no executable path",
                app.id, app.pid
            ));
            continue;
        };
        if !launched_by_a_run(Path::new(path), &app.id) {
            found.foreign.push(app);
            continue;
        }
        match lock(&app) {
            Ok(Lock::Held) => found.held.push(app),
            Ok(Lock::Free) => found.leftovers.push(app),
            Err(why) => found
                .unread
                .push(format!("{} pid {}: {why}", app.id, app.pid)),
        }
    }
    Ok(found)
}

/// Whether `id` running `path` is a launch of the app suites' harness: an id it mints, run from
/// the copy `<dir>/<id>.app` it makes.
fn launched_by_a_run(path: &Path, id: &str) -> bool {
    id.starts_with(LAUNCH_ID_PREFIX) && copy_dir(path, id).is_some()
}

/// Every app with a bundle id and a pid in `lsappinfo list`'s full records.
///
/// # Errors
/// The text holds no record with a bundle id: a layout this reader does not know, which must
/// never read as "nothing runs" (the system's own apps are always listed).
pub fn parse(text: &str) -> Result<Vec<App>, String> {
    let mut records: Vec<Record> = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        if is_record_head(line) {
            records.push(Record::default());
            continue;
        }
        let Some(rec) = records.last_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("bundleID=") {
            rec.id = quoted(rest);
        } else if let Some(rest) = line.strip_prefix("executable path=") {
            rec.path = quoted(rest);
        } else if let Some(rest) = line.strip_prefix("pid = ") {
            rec.pid = rest.split_whitespace().next().and_then(|p| p.parse().ok());
            rec.exited = rest.contains("(exited-with-subordinates)");
        } else if let Some((_, rest)) = line.split_once("relatedCoalitionPIDs: (") {
            rec.related = rest
                .split(')')
                .next()
                .unwrap_or("")
                .split(',')
                .filter_map(|p| p.trim().parse().ok())
                .collect();
        }
    }
    if !records.iter().any(|r| r.id.is_some()) {
        return Err(format!(
            "lsappinfo list gave {} record(s) and no bundleID line: a layout this reader does \
             not know",
            records.len()
        ));
    }
    Ok(records
        .into_iter()
        .filter_map(|r| {
            Some(App {
                id: r.id?,
                pid: r.pid?,
                path: r.path,
                exited: r.exited,
                related: r.related,
            })
        })
        .collect())
}

/// The fields of one record that this check reads.
#[derive(Default)]
struct Record {
    id: Option<String>,
    pid: Option<u32>,
    path: Option<String>,
    exited: bool,
    related: Vec<u32>,
}

/// A record's first line, as ` 12) "Name" ASN:0x0-0x1001: `.
fn is_record_head(line: &str) -> bool {
    line.split_once(") ").is_some_and(|(n, rest)| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && rest.contains("ASN:")
    })
}

/// The text between the first two quotes of `rest`; `None` for `[ NULL ]`.
fn quoted(rest: &str) -> Option<String> {
    let (_, after) = rest.split_once('"')?;
    let (inner, _) = after.split_once('"')?;
    Some(inner.to_owned())
}

/// `lsappinfo list`'s output, or why it gave none.
fn list_apps() -> Result<String, String> {
    let out = std::process::Command::new("lsappinfo")
        .arg("list")
        .output()
        .map_err(|e| format!("run lsappinfo list: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "lsappinfo list ended {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The copy `<dir>/<id>.app` that `path` runs inside, if any.
fn copy_bundle<'a>(path: &'a Path, id: &str) -> Option<&'a Path> {
    let bundle = format!("{id}.app");
    path.ancestors()
        .find(|p| p.file_name().is_some_and(|name| name == bundle.as_str()))
}

/// The folder the copy `path` runs from sits in, when `path` runs inside `<dir>/<id>.app`: the
/// folder the harness keeps that copy's lock in, whichever scratch root its run declared. `None`
/// for an app that runs from no such copy: no run holds a lock for it.
fn copy_dir<'a>(path: &'a Path, id: &str) -> Option<&'a Path> {
    copy_bundle(path, id)?.parent()
}

/// The harness's lock file of `id` in `dir`.
pub fn claim_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.lock"))
}

/// Whether a live run holds `id`'s lock, tried without waiting. The lock is let go at once.
/// The file is opened read-only, since flock needs no write access, and no lock file is made: a
/// missing one means no run ever held it here.
fn lock_of(dir: Option<&Path>, id: &str) -> Result<Lock, String> {
    use std::fs::TryLockError;
    let Some(dir) = dir else {
        return Ok(Lock::Free);
    };
    let path = claim_path(dir, id);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Lock::Free),
        Err(e) => return Err(format!("open {}: {e}", path.display())),
    };
    match file.try_lock() {
        Ok(()) => Ok(Lock::Free),
        Err(TryLockError::WouldBlock) => Ok(Lock::Held),
        Err(TryLockError::Error(e)) => Err(format!("lock {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Two records as `lsappinfo list` prints them on macOS 27, the stable app and a test app.
    const LISTED: &str = r#" 6) "Hylla" ASN:0x0-0xe00e: (in front)
    bundleID="app.hylla"
    bundle path="/Applications/Hylla.app"
    executable path="/Applications/Hylla.app/Contents/MacOS/Hylla"
    pid = 984 token=[sess=100022 pid=984 uid:501,501,501 g:20,20 pV:2544] type="Foreground" flavor=3
 7) "hylla-app" ASN:0x0-0x10010:
    bundleID="app.hylla.test.bg-opens-a-card-0000beef-0"
    bundle path="/s/hylla-test-apps/app.hylla.test.bg-opens-a-card-0000beef-0.app"
    executable path="/s/hylla-test-apps/app.hylla.test.bg-opens-a-card-0000beef-0.app/Contents/MacOS/hylla-app"
    pid = 4242 token=[sess=100022 pid=4242 uid:501,501,501 g:20,20 pV:1] type="Foreground" flavor=3
 8) "universalaccessd" ASN:0x0-0xc00c:
    bundleID=[ NULL ]
    executable path="/usr/sbin/universalaccessd"
    pid = 963 token=[sess=100022] type="BackgroundOnly"
"#;

    const ONLY_STABLE: &str = r#" 6) "Hylla" ASN:0x0-0xe00e: (in front)
    bundleID="app.hylla"
    executable path="/Applications/Hylla.app/Contents/MacOS/Hylla"
    pid = 984 token=[sess=100022] type="Foreground"
"#;

    /// A lane's slot build: a test id that runs from a build's own bundle, not a harness copy.
    const SLOT: &str = r#" 6) "Hylla" ASN:0x0-0xe00e: (in front)
    bundleID="app.hylla"
    executable path="/Applications/Hylla.app/Contents/MacOS/Hylla"
    pid = 984 token=[sess=100022] type="Foreground"
 9) "Hylla" ASN:0x0-0x20020:
    bundleID="app.hylla.test.slot1"
    executable path="/b/hylla-build-wt-x-tauri/debug/bundle/macos/Hylla.app/Contents/MacOS/hylla-app"
    pid = 777 token=[sess=100022] type="Foreground"
"#;

    /// A harness id that runs from no copy of its own.
    const BG_FROM_NO_COPY: &str = r#" 6) "Hylla" ASN:0x0-0xe00e: (in front)
    bundleID="app.hylla"
    executable path="/Applications/Hylla.app/Contents/MacOS/Hylla"
    pid = 984 token=[sess=100022] type="Foreground"
 9) "hylla-app" ASN:0x0-0x20020:
    bundleID="app.hylla.test.bg-opens-a-card-0000beef-0"
    executable path="/b/debug/bundle/macos/Hylla.app/Contents/MacOS/hylla-app"
    pid = 778 token=[sess=100022] type="Foreground"
"#;

    /// A slot id in the copy shape: the shape alone is not a harness launch.
    const SLOT_IN_COPY_SHAPE: &str = r#" 6) "Hylla" ASN:0x0-0xe00e: (in front)
    bundleID="app.hylla"
    executable path="/Applications/Hylla.app/Contents/MacOS/Hylla"
    pid = 984 token=[sess=100022] type="Foreground"
 9) "hylla-app" ASN:0x0-0x20020:
    bundleID="app.hylla.test.slot2"
    executable path="/s/app.hylla.test.slot2.app/Contents/MacOS/hylla-app"
    pid = 779 token=[sess=100022] type="Foreground"
"#;

    /// A test app whose record names no executable.
    const NO_PATH: &str = r#" 6) "Hylla" ASN:0x0-0xe00e: (in front)
    bundleID="app.hylla"
    executable path="/Applications/Hylla.app/Contents/MacOS/Hylla"
    pid = 984 token=[sess=100022] type="Foreground"
 9) "hylla-app" ASN:0x0-0x20020:
    bundleID="app.hylla.test.bg-opens-a-card-0000beef-0"
    executable path=[ NULL ]
    pid = 4243 token=[sess=100022] type="Foreground"
"#;

    const TEST_ID: &str = "app.hylla.test.bg-opens-a-card-0000beef-0";

    /// Each case: a listing, the lock state every judged id reads, and whether the look passes
    /// with every word in `says` in its lines or its error. Every look of a case lists the same.
    #[test]
    fn the_look_over_a_case_table() {
        struct Case {
            name: &'static str,
            macos: bool,
            listed: Result<&'static str, &'static str>,
            lock: Result<Lock, &'static str>,
            passes: bool,
            says: &'static [&'static str],
        }
        let cases = [
            Case {
                name: "no test app runs",
                macos: true,
                listed: Ok(ONLY_STABLE),
                lock: Ok(Lock::Free),
                passes: true,
                says: &["ok, no test app runs"],
            },
            Case {
                name: "one runs and no run holds its lock",
                macos: true,
                listed: Ok(LISTED),
                lock: Ok(Lock::Free),
                passes: false,
                says: &[
                    TEST_ID,
                    "pid 4242",
                    "/s/hylla-test-apps/app.hylla.test.bg-opens-a-card-0000beef-0.app/Contents/MacOS/hylla-app",
                    "Quit the named app",
                    "(after the tests)",
                    "a test must end every app it starts",
                    "It may be older than this run: a leftover of any run fails this check until \
                     it is ended.",
                ],
            },
            Case {
                name: "one runs and a live run holds its lock",
                macos: true,
                listed: Ok(LISTED),
                lock: Ok(Lock::Held),
                passes: true,
                says: &[TEST_ID, "held by a live run, not counted", "ok,"],
            },
            Case {
                name: "a slot build runs from no test copy",
                macos: true,
                listed: Ok(SLOT),
                lock: Ok(Lock::Free),
                passes: true,
                says: &[
                    "app.hylla.test.slot1 pid 777 runs from no test copy, so no test run started \
                     it; not counted",
                    "ok,",
                ],
            },
            Case {
                name: "a harness id runs from no copy",
                macos: true,
                listed: Ok(BG_FROM_NO_COPY),
                lock: Ok(Lock::Free),
                passes: true,
                says: &["pid 778 runs from no test copy", "ok,"],
            },
            Case {
                name: "a slot id in the copy shape",
                macos: true,
                listed: Ok(SLOT_IN_COPY_SHAPE),
                lock: Ok(Lock::Free),
                passes: true,
                says: &["app.hylla.test.slot2 pid 779 runs from no test copy", "ok,"],
            },
            Case {
                name: "a test app's record names no executable",
                macos: true,
                listed: Ok(NO_PATH),
                lock: Ok(Lock::Free),
                passes: false,
                says: &[
                    "cannot tell",
                    TEST_ID,
                    "pid 4243",
                    "names no executable path",
                ],
            },
            Case {
                name: "the lock cannot be read",
                macos: true,
                listed: Ok(LISTED),
                lock: Err("lock /x: denied"),
                passes: false,
                says: &["cannot tell", TEST_ID, "lock /x: denied"],
            },
            Case {
                name: "the listing fails",
                macos: true,
                listed: Err("run lsappinfo list: not found"),
                lock: Ok(Lock::Free),
                passes: false,
                says: &["no list of running apps", "not found"],
            },
            Case {
                name: "the listing is empty",
                macos: true,
                listed: Ok(""),
                lock: Ok(Lock::Free),
                passes: false,
                says: &["0 record(s)", "a layout this reader does not know"],
            },
            Case {
                name: "a listing in a layout with no bundleID line",
                macos: true,
                listed: Ok(
                    " 1) \"x\" ASN:0x0-0x1:\n    CFBundleIdentifier=\"app.hylla.test.bg-a-1-0\"\n",
                ),
                lock: Ok(Lock::Free),
                passes: false,
                says: &["1 record(s)", "a layout this reader does not know"],
            },
            Case {
                name: "not macOS",
                macos: false,
                listed: Err("never read"),
                lock: Err("never read"),
                passes: true,
                says: &["SKIP test-apps-left", "a declared skip, not a pass"],
            },
        ];
        for case in cases {
            let mut asked = Vec::new();
            let got = judge(
                case.macos,
                "after the tests",
                &mut || case.listed.map(str::to_owned).map_err(str::to_owned),
                &mut |app| {
                    asked.push(app.id.clone());
                    case.lock.map_err(str::to_owned)
                },
                &mut |_| {},
            );
            let text = match &got {
                Ok(lines) => lines.join("\n"),
                Err(e) => format!("{e:#}"),
            };
            assert_eq!(got.is_ok(), case.passes, "{}: {text}", case.name);
            for word in case.says {
                assert!(
                    text.contains(word),
                    "{}: no {word:?} in:\n{text}",
                    case.name
                );
            }
            // Only harness launches are judged: the stable app, a slot build and an app with no
            // id never are.
            assert!(
                asked.iter().all(|id| id.starts_with(LAUNCH_ID_PREFIX)),
                "{}: asked {asked:?}",
                case.name
            );
        }
    }

    /// The settle over scripted looks: each case lists what each look sees (the test app's pid,
    /// or none) and the lock it reads, and how the judgement ends. No case sleeps: the sleeper
    /// only counts.
    #[test]
    fn the_settle_over_a_case_table() {
        /// What one look lists: the test app under a pid and its lock, the test app under a pid
        /// with a lock that cannot be read, nothing, or a failed list.
        #[derive(Clone, Copy)]
        enum Seen {
            Runs(u32, Lock),
            Unread(u32),
            Nothing,
            ListFails,
        }
        struct Case {
            name: &'static str,
            /// The looks in order; the last one repeats for every look after it.
            looks: &'static [Seen],
            passes: bool,
            waits: u32,
            says: &'static [&'static str],
            never_says: &'static [&'static str],
        }
        use Seen::{ListFails, Nothing, Runs, Unread};
        let cases = [
            Case {
                name: "nothing on look 1: no second look",
                looks: &[Nothing],
                passes: true,
                waits: 0,
                says: &["ok, no test app runs"],
                never_says: &["looks"],
            },
            Case {
                name: "a leftover on look 1 is gone on look 2",
                looks: &[Runs(4242, Lock::Free), Nothing],
                passes: true,
                waits: 1,
                says: &["ok after 2 looks over 0.25 s of settle"],
                never_says: &[TEST_ID],
            },
            Case {
                name: "a leftover on look 1 is held on look 2",
                looks: &[Runs(4242, Lock::Free), Runs(4242, Lock::Held)],
                passes: true,
                waits: 1,
                says: &["held by a live run, not counted", "ok after 2 looks"],
                never_says: &[],
            },
            Case {
                name: "a leftover that stays to the end",
                looks: &[Runs(4242, Lock::Free)],
                passes: false,
                waits: SETTLE_WAITS,
                says: &["pid 4242", "after 41 looks over 10.00 s of settle"],
                never_says: &[],
            },
            Case {
                name: "a new pid under the same id, gone before the end",
                looks: &[
                    Runs(4242, Lock::Free),
                    Runs(5000, Lock::Free),
                    Runs(5000, Lock::Free),
                    Nothing,
                ],
                passes: true,
                waits: 3,
                says: &["ok after 4 looks over 0.75 s of settle"],
                never_says: &[TEST_ID],
            },
            Case {
                name: "a new pid under the same id that stays to the end",
                looks: &[Runs(4242, Lock::Free), Runs(5000, Lock::Free)],
                passes: false,
                waits: SETTLE_WAITS,
                says: &["pid 5000", "after 41 looks"],
                never_says: &["pid 4242"],
            },
            Case {
                name: "unread on look 1, readable and gone on look 2",
                looks: &[Unread(4242), Nothing],
                passes: true,
                waits: 1,
                says: &["ok after 2 looks over 0.25 s of settle"],
                never_says: &[TEST_ID, "cannot tell"],
            },
            Case {
                name: "unread to the end",
                looks: &[Unread(4242)],
                passes: false,
                waits: SETTLE_WAITS,
                says: &[
                    "cannot tell whether a live run holds",
                    "pid 4242: lock /x: denied",
                    "after 41 looks over 10.00 s of settle",
                ],
                never_says: &["still run and no live run holds"],
            },
            Case {
                name: "the listing fails during the settle",
                looks: &[Runs(4242, Lock::Free), ListFails],
                passes: false,
                waits: 1,
                says: &["no list of running apps", "lsappinfo gone"],
                never_says: &[],
            },
        ];
        for case in cases {
            let at = Cell::new(0usize);
            let seen = || case.looks[at.get().min(case.looks.len() - 1)];
            let mut waited = Vec::new();
            let got = judge(
                true,
                "after the tests",
                &mut || {
                    let s = seen();
                    at.set(at.get() + 1);
                    match s {
                        Runs(pid, _) | Unread(pid) => Ok(LISTED.replace("4242", &pid.to_string())),
                        Nothing => Ok(ONLY_STABLE.to_owned()),
                        ListFails => Err("lsappinfo gone".to_owned()),
                    }
                },
                &mut |_| {
                    // The listing moved `at` on already; this look's lock is the look before it.
                    match case.looks[(at.get() - 1).min(case.looks.len() - 1)] {
                        Runs(_, lock) => Ok(lock),
                        Unread(_) => Err("lock /x: denied".to_owned()),
                        _ => unreachable!("a lock asked with no app listed"),
                    }
                },
                &mut |d| waited.push(d),
            );
            let text = match &got {
                Ok(lines) => lines.join("\n"),
                Err(e) => format!("{e:#}"),
            };
            assert_eq!(got.is_ok(), case.passes, "{}: {text}", case.name);
            assert_eq!(
                u32::try_from(waited.len()).unwrap(),
                case.waits,
                "{}: {text}",
                case.name
            );
            assert!(waited.iter().all(|d| *d == SETTLE_STEP), "{}", case.name);
            assert_eq!(
                u32::try_from(at.get()).unwrap(),
                case.waits + 1,
                "{}: looks",
                case.name
            );
            for word in case.says {
                assert!(
                    text.contains(word),
                    "{}: no {word:?} in:\n{text}",
                    case.name
                );
            }
            for word in case.never_says {
                assert!(!text.contains(word), "{}: {word:?} in:\n{text}", case.name);
            }
            if !case.passes {
                assert!(
                    text.matches(&format!("{TEST_ID} pid")).count() <= 1,
                    "{}: the app is named more than once:\n{text}",
                    case.name
                );
            }
        }
    }

    /// A non-test app is ignored even when its lock would read free: the stable app's id shares
    /// the prefix up to `app.hylla` only.
    #[test]
    fn only_test_ids_count() {
        let apps = parse(LISTED).unwrap();
        let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["app.hylla", TEST_ID]);
        assert!(!"app.hylla".starts_with(TEST_ID_PREFIX));
        assert!(!"app.hylla.testing".starts_with(TEST_ID_PREFIX));
    }

    /// An app whose own process ended while processes it started still run keeps its record, and
    /// is named so: its pid is no process to quit, and the message names what to end.
    #[test]
    fn an_ended_app_with_running_children_is_named_as_such() {
        let ended = LISTED.replace(
            "pid = 4242 token=[sess=100022 pid=4242 uid:501,501,501 g:20,20 pV:1] type=\"Foreground\" flavor=3",
            "pid = 4242 token=[sess=100022 pid=4242] type=\"Foreground\" Arch=ARM64 (exited-with-subordinates) \n    coalition: 24553    relatedCoalitionIDs: ( 24551)  relatedCoalitionPIDs: ( 31633, 31811)",
        );
        let no_related = ended.replace("relatedCoalitionPIDs: ( 31633, 31811)", "");
        for (listed, says) in [
            (
                ended,
                "pid 4242 (ended) from /s/hylla-test-apps/app.hylla.test.bg-opens-a-card-0000beef-0.app/Contents/MacOS/hylla-app: \
                 its app has ended; the processes it started still run: end those its record \
                 names: pids 31633, 31811.",
            ),
            (
                no_related,
                "its app has ended; end the processes that still run from \
                 /s/hylla-test-apps/app.hylla.test.bg-opens-a-card-0000beef-0.app.",
            ),
        ] {
            let e = judge(
                true,
                "after the tests",
                &mut || Ok(listed.clone()),
                &mut |_| Ok(Lock::Free),
                &mut |_| {},
            )
            .unwrap_err();
            let e = format!("{e:#}");
            assert!(e.contains(says), "{e}");
            assert!(!e.contains("Quit the named app"), "{e}");
        }
        assert!(
            parse(LISTED)
                .unwrap()
                .iter()
                .all(|a| !a.exited && a.related.is_empty())
        );
    }

    /// The lock read against real lock files: none, one nobody holds, one another handle holds.
    /// The lock file is read-only, so the read works through a read-only handle, as flock allows.
    #[test]
    fn the_lock_read_against_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let id = "app.hylla.test.bg-lock-1-0";
        assert_eq!(lock_of(None, id), Ok(Lock::Free));
        assert_eq!(lock_of(Some(dir.path()), id), Ok(Lock::Free));
        assert!(
            !claim_path(dir.path(), id).exists(),
            "a missing lock file is never made"
        );
        drop(std::fs::File::create(claim_path(dir.path(), id)).unwrap());
        let mut perms = std::fs::metadata(claim_path(dir.path(), id))
            .unwrap()
            .permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(claim_path(dir.path(), id), perms).unwrap();
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(claim_path(dir.path(), id))
                .is_err(),
            "the lock file takes no write handle"
        );
        assert_eq!(lock_of(Some(dir.path()), id), Ok(Lock::Free));
        let file = std::fs::File::open(claim_path(dir.path(), id)).unwrap();
        file.lock().unwrap();
        assert_eq!(lock_of(Some(dir.path()), id), Ok(Lock::Held));
        file.unlock().unwrap();
        assert_eq!(lock_of(Some(dir.path()), id), Ok(Lock::Free));
    }

    /// The lock is found beside the copy the app runs from, in whichever folder that copy is.
    #[test]
    fn the_lock_is_found_beside_the_copy_the_app_runs_from() {
        let dir = tempfile::tempdir().unwrap();
        let id = "app.hylla.test.bg-beside-1-0";
        let exe = dir
            .path()
            .join(format!("{id}.app/Contents/MacOS/hylla-app"));
        assert_eq!(copy_dir(&exe, id), Some(dir.path()));
        assert!(launched_by_a_run(&exe, id));
        for (path, why) in [
            (
                "/Applications/Hylla.app/Contents/MacOS/Hylla",
                "no copy of this id",
            ),
            (
                "/s/app.hylla.test.bg-other-1-0.app/Contents/MacOS/hylla-app",
                "another id's copy",
            ),
        ] {
            assert_eq!(copy_dir(Path::new(path), id), None, "{why}");
            assert!(!launched_by_a_run(Path::new(path), id), "{why}");
        }
        let file = std::fs::File::create(claim_path(dir.path(), id)).unwrap();
        file.lock().unwrap();
        assert_eq!(lock_of(copy_dir(&exe, id), id), Ok(Lock::Held));
        assert_eq!(
            lock_of(copy_dir(Path::new("/elsewhere/hylla-app"), id), id),
            Ok(Lock::Free),
            "an app that runs from no copy has no lock a run holds"
        );
    }

    /// xtask cannot depend on the app crate, so where the harness keeps a copy's lock, and the id
    /// prefix it launches under, are restated here; this pins that the harness still keeps the
    /// lock beside the copy, takes it with flock and mints ids under the same prefix.
    #[test]
    fn the_harness_keeps_its_locks_where_this_check_looks() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let harness =
            std::fs::read_to_string(root.join("app/src-tauri/tests/background/mod.rs")).unwrap();
        for line in [
            "dir.join(format!(\"{id}.lock\"))".to_owned(),
            "copy: dir.join(format!(\"{id}.app\")),".to_owned(),
            "match file.try_lock() {".to_owned(),
            format!("const LAUNCH_ID_PREFIX: &str = \"{LAUNCH_ID_PREFIX}\";"),
        ] {
            assert!(
                harness.contains(&line),
                "the harness no longer says {line:?}"
            );
        }
        assert!(
            LAUNCH_ID_PREFIX.starts_with(TEST_ID_PREFIX),
            "every id the harness mints is a test id here"
        );
    }

    /// The reader against the real tool: the system's own apps are always listed with a bundle
    /// id. It launches nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_real_listing_parses() {
        let apps = parse(&list_apps().unwrap()).unwrap();
        assert!(apps.iter().any(|a| !a.id.is_empty()), "{apps:?}");
    }
}
