//! `scripts/ci-budget.sh` against a fake `gh`: the hosted-CI spend cap must count every billed
//! minute, refuse a run at the stop line, disable and re-enable only what it owns, and change
//! nothing when it cannot read the API. The script is the only guard on a billed account, so its
//! suite runs wherever xtask's tests do.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// 2026-11-12T12:00:00Z.
const NOW: u64 = 1_794_484_800;
const DAY: &str = "2026-11-12";
const REPO: &str = "owner/repo";

/// Stands in for every `gh` call the script makes, from files in `$FAKE_GH`. Each call's argv is
/// appended to `calls`. `fail` makes every `api` call fail as an unreachable API would;
/// `fail-once` fails the next one after printing a partial page.
const FAKE_GH: &str = r#"#!/usr/bin/env bash
set -eu
d="$FAKE_GH"
printf '%s\n' "$*" >>"$d/calls"
case "$1 $2" in
"api -X")
	[ -e "$d/fail" ] && { echo "HTTP 503: unavailable" >&2; exit 1; }
	[ -e "$d/fail-once" ] && { rm "$d/fail-once"; echo "1"; echo "HTTP 502" >&2; exit 1; }
	case "$4" in
	*/actions/runs) [ -e "$d/runs" ] && cat "$d/runs"; exit 0 ;;
	*/actions/runs/*/jobs)
		id="${4%/jobs}"; id="${id##*/}"
		[ -e "$d/jobs-$id" ] && cat "$d/jobs-$id"; exit 0 ;;
	esac ;;
"api repos/"*)
	[ -e "$d/fail" ] && { echo "HTTP 503: unavailable" >&2; exit 1; }
	cat "$d/state"; exit 0 ;;
"workflow disable") echo disabled_manually >"$d/state"; exit 0 ;;
"workflow enable") echo active >"$d/state"; exit 0 ;;
"run list")
	status=""
	prev=""
	for a in "$@"; do [ "$prev" = "--status" ] && status="$a"; prev="$a"; done
	[ -e "$d/list-$status" ] && cat "$d/list-$status"; exit 0 ;;
"run cancel")
	for f in "$d"/list-*; do
		[ -e "$f" ] || continue
		grep -vx "$3" "$f" >"$f.next" || true
		mv "$f.next" "$f"
	done
	exit 0 ;;
esac
echo "fake gh: unexpected call: $*" >&2
exit 99
"#;

const FAKE_OSASCRIPT: &str = "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>\"$FAKE_GH/notified\"\n";

struct Fake {
    dir: tempfile::TempDir,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(dir.path().join("gh")).unwrap();
        for (name, body) in [("gh", FAKE_GH), ("osascript", FAKE_OSASCRIPT)] {
            let path = bin.join(name);
            std::fs::write(&path, body).unwrap();
            make_executable(&path);
        }
        let fake = Fake { dir };
        fake.put("state", "active\n");
        fake
    }

    fn gh(&self) -> PathBuf {
        self.dir.path().join("gh")
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn put(&self, name: &str, body: &str) {
        std::fs::write(self.gh().join(name), body).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.gh().join(name)).unwrap_or_default()
    }

    /// One run with these jobs, each `(status, started_at, completed_at, label)`. A `skipped`
    /// status is a completed job whose conclusion is skipped; `completed` concludes success.
    fn run(&self, id: u64, jobs: &[(&str, Option<&str>, Option<&str>, &str)]) {
        let mut runs = self.read("runs");
        runs.push_str(&format!("{id}\n"));
        self.put("runs", &runs);
        let lines: String = jobs
            .iter()
            .map(|(status, started, completed, label)| {
                let (status, conclusion) = match *status {
                    "skipped" => ("completed", Some("skipped")),
                    "completed" => ("completed", Some("success")),
                    other => (other, None),
                };
                format!(
                    "{}\n",
                    serde_json::json!({
                        "status": status,
                        "conclusion": conclusion,
                        "started_at": started,
                        "completed_at": completed,
                        "labels": [label],
                    })
                )
            })
            .collect();
        self.put(&format!("jobs-{id}"), &lines);
    }

    fn calls(&self, verb: &str) -> Vec<String> {
        self.read("calls")
            .lines()
            .filter(|l| l.starts_with(verb))
            .map(str::to_owned)
            .collect()
    }

    fn script(&self, mode: &str, now: u64, env: &[(&str, &str)]) -> Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("scripts/ci-budget.sh");
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut c = Command::new("bash");
        c.arg(script)
            .arg(mode)
            .env("PATH", path)
            .env("HOME", self.dir.path())
            .env("FAKE_GH", self.gh())
            .env("CI_BUDGET_HOME", self.home())
            .env("CI_BUDGET_NOW", now.to_string())
            .env("CI_BUDGET_REPO", REPO)
            .env("CI_BUDGET_RETRY_SECONDS", "0")
            .env_remove("GITHUB_REPOSITORY")
            .env_remove("CI_BUDGET_LIMIT_USD")
            .env_remove("CI_BUDGET_STOP_USD")
            .env_remove("CI_BUDGET_WORKFLOW");
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.home().join("watch.log")).unwrap_or_default()
    }

    fn owned_state(&self) -> String {
        std::fs::read_to_string(self.home().join("disabled-by-watcher")).unwrap_or_default()
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn said(o: &Output) -> String {
    format!(
        "status {:?}\nstdout {}\nstderr {}",
        o.status.code(),
        stdout(o),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// `minutes` whole minutes of one finished Linux job.
fn linux_minutes(fake: &Fake, id: u64, minutes: u32) {
    let end = format!("2026-11-12T{:02}:{:02}:00Z", 1 + minutes / 60, minutes % 60);
    fake.run(
        id,
        &[(
            "completed",
            Some("2026-11-12T01:00:00Z"),
            Some(&end),
            "ubuntu-24.04",
        )],
    );
}

#[test]
fn under_the_stop_line_check_passes_and_prints_one_line() {
    let fake = Fake::new();
    linux_minutes(&fake, 1, 10);
    let o = fake.script("check", NOW, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(
        stdout(&o),
        "spent=0.06 limit=1.60 runs=1 minutes=10\n",
        "{}",
        said(&o)
    );
    assert!(!fake.home().exists(), "check must write nothing");
}

#[test]
fn each_job_is_rounded_up_to_the_whole_minute_at_its_runners_rate() {
    let fake = Fake::new();
    fake.run(
        1,
        &[
            // 61 s bills 2 minutes.
            (
                "completed",
                Some("2026-11-12T01:00:00Z"),
                Some("2026-11-12T01:01:01Z"),
                "ubuntu-24.04",
            ),
            // A skipped job bills nothing, though the API gives it a start and an end (two
            // seconds apart in real runs).
            (
                "skipped",
                Some("2026-11-12T01:00:00Z"),
                Some("2026-11-12T01:00:02Z"),
                "ubuntu-24.04",
            ),
            // A queued job has not started.
            ("queued", None, None, "ubuntu-24.04"),
        ],
    );
    // 1 s of macOS bills one macOS minute.
    fake.run(
        2,
        &[(
            "completed",
            Some("2026-11-12T02:00:00Z"),
            Some("2026-11-12T02:00:01Z"),
            "macos-26",
        )],
    );
    let o = fake.script("check", NOW, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    // 2 x 0.006 + 1 x 0.062 = 0.074, rounded up to the cent.
    assert_eq!(
        stdout(&o),
        "spent=0.08 limit=1.60 runs=2 minutes=3\n",
        "{}",
        said(&o)
    );
}

#[test]
fn an_unknown_runner_label_is_priced_high() {
    let fake = Fake::new();
    fake.run(
        1,
        &[(
            "completed",
            Some("2026-11-12T01:00:00Z"),
            Some("2026-11-12T01:10:00Z"),
            "ubuntu-24.04-16core",
        )],
    );
    let o = fake.script("check", NOW, &[]);
    assert_eq!(
        stdout(&o),
        "spent=0.80 limit=1.60 runs=1 minutes=10\n",
        "{}",
        said(&o)
    );
}

#[test]
fn a_running_job_is_counted_to_now() {
    let fake = Fake::new();
    // Started 125 s before NOW and still running: 3 minutes so far.
    fake.run(
        1,
        &[(
            "in_progress",
            Some("2026-11-12T11:57:55Z"),
            None,
            "ubuntu-24.04",
        )],
    );
    let o = fake.script("check", NOW, &[]);
    assert_eq!(
        stdout(&o),
        "spent=0.02 limit=1.60 runs=1 minutes=3\n",
        "{}",
        said(&o)
    );
}

#[test]
fn at_the_stop_line_check_refuses() {
    let fake = Fake::new();
    // 267 minutes = 1.602 USD.
    linux_minutes(&fake, 1, 267);
    let o = fake.script("check", NOW, &[]);
    assert_eq!(o.status.code(), Some(3), "{}", said(&o));
    assert!(
        stdout(&o).starts_with("spent=1.61 limit=1.60 "),
        "{}",
        said(&o)
    );
    // Exactly at an overridden line also refuses.
    let o = fake.script("check", NOW, &[("CI_BUDGET_STOP_USD", "1.602")]);
    assert_eq!(o.status.code(), Some(3), "{}", said(&o));
    let o = fake.script("check", NOW, &[("CI_BUDGET_STOP_USD", "1.603")]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
}

#[test]
fn an_unreadable_api_fails_closed_in_both_modes() {
    let fake = Fake::new();
    linux_minutes(&fake, 1, 10);
    fake.put("fail", "");
    let o = fake.script("check", NOW, &[]);
    assert_eq!(o.status.code(), Some(2), "{}", said(&o));
    assert!(!stdout(&o).contains("spent="), "{}", said(&o));

    fake.put("calls", "");
    let o = fake.script("watch", NOW, &[]);
    assert_eq!(o.status.code(), Some(2), "{}", said(&o));
    assert!(
        fake.log().contains("error: cannot read Actions usage"),
        "{}",
        fake.log()
    );
    assert!(
        fake.calls("workflow").is_empty(),
        "{:?}",
        fake.read("calls")
    );
    assert!(fake.calls("run").is_empty(), "{:?}", fake.read("calls"));
    assert_eq!(fake.owned_state(), "");
}

/// A passing failure is read again, and the partial page before it is not counted.
#[test]
fn one_failed_read_is_retried_without_counting_twice() {
    let fake = Fake::new();
    linux_minutes(&fake, 1, 10);
    fake.put("fail-once", "");
    let o = fake.script("check", NOW, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(
        stdout(&o),
        "spent=0.06 limit=1.60 runs=1 minutes=10\n",
        "{}",
        said(&o)
    );
}

#[test]
fn an_unparseable_limit_fails_loud() {
    let fake = Fake::new();
    let o = fake.script("check", NOW, &[("CI_BUDGET_STOP_USD", "two dollars")]);
    assert_eq!(o.status.code(), Some(64), "{}", said(&o));
    let o = fake.script("watch", NOW, &[("CI_BUDGET_LIMIT_USD", "-1")]);
    assert_eq!(o.status.code(), Some(64), "{}", said(&o));
}

#[test]
fn under_the_limit_watch_changes_nothing_and_logs_one_line() {
    let fake = Fake::new();
    linux_minutes(&fake, 1, 10);
    let o = fake.script("watch", NOW, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(
        fake.log(),
        "2026-11-12T12:00:00Z spent=0.06 limit=2.00 runs=1 minutes=10 action=none\n"
    );
    assert!(fake.calls("workflow").is_empty());
    assert!(fake.calls("run").is_empty());
}

#[test]
fn over_the_limit_watch_disables_once_cancels_and_notifies_once() {
    let fake = Fake::new();
    // 334 minutes = 2.004 USD.
    linux_minutes(&fake, 1, 334);
    fake.put("list-in_progress", "11\n12\n");
    fake.put("list-queued", "13\n");
    let o = fake.script("watch", NOW, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(
        fake.calls("workflow"),
        [format!("workflow disable ci.yml -R {REPO}")]
    );
    let mut cancelled = fake.calls("run cancel");
    cancelled.sort();
    assert_eq!(
        cancelled,
        [11, 12, 13].map(|id| format!("run cancel {id} -R {REPO}"))
    );
    assert_eq!(fake.owned_state(), format!("{DAY}\n"));
    assert_eq!(fake.read("notified").lines().count(), 1);
    assert!(
        fake.log()
            .ends_with("action=disabled workflow=active cancelled=3\n"),
        "{}",
        fake.log()
    );

    // The next tick: already disabled, nothing left to cancel, no second notice.
    let o = fake.script("watch", NOW + 600, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(fake.calls("workflow").len(), 1, "{}", fake.read("calls"));
    assert_eq!(fake.calls("run cancel").len(), 3);
    assert_eq!(fake.read("notified").lines().count(), 1);
    assert!(
        fake.log()
            .ends_with("workflow=disabled_manually cancelled=0\n"),
        "{}",
        fake.log()
    );

    // Re-enabled by hand the same day: disabled again, but still one notice that day.
    fake.put("state", "active\n");
    let o = fake.script("watch", NOW + 1200, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(fake.calls("workflow disable").len(), 2);
    assert_eq!(fake.read("notified").lines().count(), 1);
}

#[test]
fn a_new_day_re_enables_only_what_the_watcher_disabled() {
    let tomorrow = NOW + 86_400;
    // The watcher disabled it yesterday: enabled again, state cleared.
    let fake = Fake::new();
    std::fs::create_dir_all(fake.home()).unwrap();
    std::fs::write(fake.home().join("disabled-by-watcher"), format!("{DAY}\n")).unwrap();
    fake.put("state", "disabled_manually\n");
    let o = fake.script("watch", tomorrow, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(
        fake.calls("workflow"),
        [format!("workflow enable ci.yml -R {REPO}")]
    );
    assert_eq!(fake.owned_state(), "");
    assert!(
        fake.log()
            .ends_with(&format!("action=enabled disabled_on={DAY}\n")),
        "{}",
        fake.log()
    );
    // A second tick that day does nothing more.
    let o = fake.script("watch", tomorrow + 600, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert_eq!(fake.calls("workflow").len(), 1);

    // Disabled by someone else: left disabled.
    let fake = Fake::new();
    fake.put("state", "disabled_manually\n");
    let o = fake.script("watch", tomorrow, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert!(fake.calls("workflow").is_empty(), "{}", fake.read("calls"));

    // The same day as the watcher's own disable: not re-enabled yet.
    let fake = Fake::new();
    std::fs::create_dir_all(fake.home()).unwrap();
    std::fs::write(fake.home().join("disabled-by-watcher"), format!("{DAY}\n")).unwrap();
    let o = fake.script("watch", NOW + 600, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert!(fake.calls("workflow").is_empty(), "{}", fake.read("calls"));
}
