//! Fails a tier that leaves a test app running.
//!
//! A test app (bundle id `app.hylla.test.…`) keeps a Dock tile while it runs, on purpose, so
//! one a run never ended piles up in the Dock. The app suites launch each one from a copy,
//! `<dir>/<id>.app`, and hold the lock file `<dir>/<id>.lock` while the launch lives
//! (`app/src-tauri/tests/background/mod.rs`). Lanes on one Mac run the same tests with the same
//! ids, and a lane's scratch root decides `<dir>`, so the lock is found beside the copy the app
//! runs from. A running test app whose lock a live run holds is that run's, not a leftover; one
//! whose lock nothing holds outlived the run that started it.
//!
//! This check only reads and reports. It never signals or ends a process.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

/// The bundle id prefix of every test build.
pub const TEST_ID_PREFIX: &str = "app.hylla.test.";

/// The line a host with no test apps prints.
pub const SKIPPED: &str = "SKIP test-apps-left: not macOS, so no test app runs here and none is \
                           looked for (a declared skip, not a pass)";

/// One app `lsappinfo list` names, with a pid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub pid: u32,
    pub path: String,
    /// LaunchServices keeps the record because processes the app started still run, though the
    /// app's own process has ended (`(exited-with-subordinates)`).
    pub exited: bool,
}

impl App {
    /// The pid as a person must read it: an ended app's pid names no process to quit.
    fn pid_shown(&self) -> String {
        if self.exited {
            format!(
                "pid {} (ended; processes it started still run from its copy)",
                self.pid
            )
        } else {
            format!("pid {}", self.pid)
        }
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
    pub leftovers: Vec<App>,
    pub held: Vec<App>,
}

/// The step a ci-job runs after the tests of a job that launches test apps.
pub fn step(_: &Path) -> Result<()> {
    check("this job's tests")
}

/// The hand command and the step: lists the running test apps and fails naming each one no live
/// run holds. `after` names what ran before, for the message.
pub fn check(after: &str) -> Result<()> {
    let lines = judge(
        cfg!(target_os = "macos"),
        after,
        &mut list_apps,
        &mut |app| lock_of(copy_dir(Path::new(&app.path), &app.id), &app.id),
    )?;
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

/// The look itself, over a listing and a lock reader a test can fake. Returns the lines to print
/// when no leftover runs; off macOS, only the line that names the skip.
///
/// # Errors
/// A leftover runs (each named with its pid and the path it runs from), the listing failed, or a
/// lock could not be read: never a silent pass.
pub fn judge(
    macos: bool,
    after: &str,
    list: &mut dyn FnMut() -> Result<String, String>,
    lock: &mut dyn FnMut(&App) -> Result<Lock, String>,
) -> Result<Vec<String>> {
    if !macos {
        return Ok(vec![SKIPPED.to_owned()]);
    }
    let listed = match list() {
        Ok(text) => text,
        Err(why) => bail!("test-apps-left (after {after}): no list of running apps: {why}"),
    };
    let apps = match parse(&listed) {
        Ok(apps) => apps,
        Err(why) => bail!("test-apps-left (after {after}): {why}"),
    };
    let mut found = Found::default();
    let mut unread = Vec::new();
    for app in apps
        .into_iter()
        .filter(|a| a.id.starts_with(TEST_ID_PREFIX))
    {
        match lock(&app) {
            Ok(Lock::Held) => found.held.push(app),
            Ok(Lock::Free) => found.leftovers.push(app),
            Err(why) => unread.push(format!("{} pid {}: {why}", app.id, app.pid)),
        }
    }
    let mut lines: Vec<String> = found
        .held
        .iter()
        .map(|a| {
            format!(
                "test-apps-left: {} {} runs, held by a live run, not counted ({})",
                a.id,
                a.pid_shown(),
                a.path
            )
        })
        .collect();
    if found.leftovers.is_empty() && unread.is_empty() {
        lines.push(format!(
            "test-apps-left (after {after}): ok, no test app runs that a live run does not hold"
        ));
        return Ok(lines);
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    if !found.leftovers.is_empty() {
        text.push_str(&format!(
            "test-apps-left (after {after}): {} test app(s) still run and no live run holds them:",
            found.leftovers.len()
        ));
        for a in &found.leftovers {
            text.push_str(&format!("\n  {} {} from {}", a.id, a.pid_shown(), a.path));
        }
        text.push_str(
            "\nQuit each named app. The run that left it running is the fault to fix: a test \
             must end every app it starts.",
        );
    }
    for why in &unread {
        text.push_str(&format!(
            "\ntest-apps-left (after {after}): cannot tell whether a live run holds {why}"
        ));
    }
    bail!("{text}")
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
                path: r.path.unwrap_or_default(),
                exited: r.exited,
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

/// The folder the copy `path` runs from sits in, when `path` runs inside `<dir>/<id>.app`: the
/// folder the harness keeps that copy's lock in, whichever scratch root its run declared. `None`
/// for an app that runs from no such copy: no run holds a lock for it.
fn copy_dir<'a>(path: &'a Path, id: &str) -> Option<&'a Path> {
    let bundle = format!("{id}.app");
    path.ancestors()
        .find(|p| p.file_name().is_some_and(|name| name == bundle.as_str()))?
        .parent()
}

/// The harness's lock file of `id` in `dir`.
pub fn claim_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.lock"))
}

/// Whether a live run holds `id`'s lock, tried without waiting. The lock is let go at once.
/// No lock file is made: a missing one means no run ever held it here.
fn lock_of(dir: Option<&Path>, id: &str) -> Result<Lock, String> {
    use std::fs::TryLockError;
    let Some(dir) = dir else {
        return Ok(Lock::Free);
    };
    let path = claim_path(dir, id);
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
    {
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

    const TEST_ID: &str = "app.hylla.test.bg-opens-a-card-0000beef-0";

    /// Each case: a listing, the lock state every test id reads, and whether the look passes
    /// with every word in `says` in its lines or its error.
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
                    "Quit each named app",
                    "after the tests",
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
                "the tests",
                &mut || case.listed.map(str::to_owned).map_err(str::to_owned),
                &mut |app| {
                    asked.push(app.id.clone());
                    case.lock.map_err(str::to_owned)
                },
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
            // Only test ids are judged: the stable app and an app with no id never are.
            assert!(
                asked.iter().all(|id| id.starts_with(TEST_ID_PREFIX)),
                "{}: asked {asked:?}",
                case.name
            );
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
    /// is named so: its pid is no process to quit.
    #[test]
    fn an_ended_app_with_running_children_is_named_as_such() {
        let listed = LISTED.replace(
            "pid = 4242 token=[sess=100022 pid=4242 uid:501,501,501 g:20,20 pV:1] type=\"Foreground\" flavor=3",
            "pid = 4242 token=[sess=100022 pid=4242] type=\"Foreground\" Arch=ARM64 (exited-with-subordinates)",
        );
        let e = judge(true, "the tests", &mut || Ok(listed.clone()), &mut |_| {
            Ok(Lock::Free)
        })
        .unwrap_err();
        let e = format!("{e:#}");
        assert!(
            e.contains("pid 4242 (ended; processes it started still run from its copy)"),
            "{e}"
        );
        assert!(parse(LISTED).unwrap().iter().all(|a| !a.exited));
    }

    /// The lock read against real lock files: none, one nobody holds, one another handle holds.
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
        let file = std::fs::File::create(claim_path(dir.path(), id)).unwrap();
        assert_eq!(lock_of(Some(dir.path()), id), Ok(Lock::Free));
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

    /// xtask cannot depend on the app crate, so where the harness keeps a copy's lock is restated
    /// here; this pins that the harness still keeps it beside the copy and takes it with flock.
    #[test]
    fn the_harness_keeps_its_locks_where_this_check_looks() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let harness =
            std::fs::read_to_string(root.join("app/src-tauri/tests/background/mod.rs")).unwrap();
        for line in [
            "dir.join(format!(\"{id}.lock\"))",
            "copy: dir.join(format!(\"{id}.app\")),",
            "match file.try_lock() {",
            "const LAUNCH_ID_PREFIX: &str = \"app.hylla.test.bg-\";",
        ] {
            assert!(
                harness.contains(line),
                "the harness no longer says {line:?}"
            );
        }
        assert!(
            "app.hylla.test.bg-".starts_with(TEST_ID_PREFIX),
            "every id the harness mints is a test id here"
        );
    }
}
