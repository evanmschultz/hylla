//! A temp repository laid out like this machine's: a bare root, the main checkout at
//! `root/main`, lanes at `root/lanes/wt-<branch>` made by real worktrunk, and a bare `origin`
//! beside it. Every command runs with a cleared environment, a temp home, no global or system git
//! config, a git ceiling at the temp folder and a working folder inside it, so nothing reaches the
//! real lanes, the real repository or GitHub. `LANE_GATE_VOLUME` names an empty folder in it, so
//! the tool sees no gate round unless a test makes one there. `LANE_BUILD_VOLUME` names another
//! empty folder, so the tool frees no real build folder. A stub `hylla` on PATH answers the
//! tool's read of who runs now from `agents.json` in the stub folder, so no test reads a real
//! Hylla store: by default `orch` and `orch2` are declared orchs, and `astra5c` and `orion`
//! builders.

// Each test program uses a different part of this module.
#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use camino::{Utf8Path, Utf8PathBuf};

pub const BIN: &str = env!("CARGO_BIN_EXE_lane");
pub const REAL_WT: &str = "/opt/homebrew/bin/wt";
pub const REFUSED: i32 = 77;

/// The stub `wt` the tool finds on PATH: it logs its argv, answers the approvals query from a
/// file when one is there, and hands everything else to the real worktrunk.
const STUB: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$STUB_DIR/argv.log"
if [ "$3 $4 $5" = "config approvals list" ] && [ -f "$STUB_DIR/approvals.json" ]; then
  cat "$STUB_DIR/approvals.json"
  exit 0
fi
exec /opt/homebrew/bin/wt "$@"
"#;

/// The stub `git`, which `stub_git` puts on PATH: it counts each `git -C <dir> fetch` the tool
/// runs, and the n-th fails with the text of `fetch-fails.<n>` in `$STUB_DIR` when that file
/// exists, as a fetch that lost to another one does. When `merge-head` is in `$STUB_DIR`, the
/// tool's merge commit call (`git -C <dir> -c commit.gpgsign=false merge`) first copies it to
/// MERGE_HEAD in that lane's git folder, as another process's merge in flight leaves it. When
/// `diff-cached-fails` is in `$STUB_DIR`, each `git -C <dir> diff --cached --name-only` fails
/// with its text on stderr and exit 128. Every other call goes on to the real git.
const STUB_GIT: &str = r#"#!/bin/sh
if [ "$1" = -C ] && [ "$3" = fetch ]; then
  n=$(( $(cat "$STUB_DIR/fetch.count" 2>/dev/null || echo 0) + 1 ))
  echo "$n" > "$STUB_DIR/fetch.count"
  [ -f "$STUB_DIR/fetch-fails.$n" ] && { cat "$STUB_DIR/fetch-fails.$n" >&2; exit 1; }
fi
if [ "$1" = -C ] && [ "$3 $4 $5" = "-c commit.gpgsign=false merge" ] && [ -f "$STUB_DIR/merge-head" ]; then
  gd=$(/opt/homebrew/bin/git -C "$2" rev-parse --absolute-git-dir) || exit 1
  cp "$STUB_DIR/merge-head" "$gd/MERGE_HEAD" || exit 1
fi
if [ "$1" = -C ] && [ "$3 $4 $5" = "diff --cached --name-only" ] && [ -f "$STUB_DIR/diff-cached-fails" ]; then
  cat "$STUB_DIR/diff-cached-fails" >&2; exit 128
fi
exec /opt/homebrew/bin/git "$@"
"#;

/// The stub `hylla` the tool finds on PATH: it logs its argv and writes the names of its
/// environment to `hylla.env`, answers only `--json board agents`, never answers when
/// `hylla-hangs` is in `$STUB_DIR`, fails with the text of `hylla-fails` when that file is
/// there, and else prints `agents.json` there; with no such file it fails as a missing list
/// would.
const STUB_HYLLA: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$STUB_DIR/hylla.log"
env | sed 's/=.*//' > "$STUB_DIR/hylla.env"
[ -f "$STUB_DIR/hylla-hangs" ] && exec sleep 600
[ "$*" = "--json board agents" ] || { echo "stub hylla: unexpected $*" >&2; exit 2; }
[ -f "$STUB_DIR/hylla-fails" ] && { cat "$STUB_DIR/hylla-fails" >&2; exit 1; }
exec cat "$STUB_DIR/agents.json"
"#;

/// The names every fixture declares, with their agent types.
pub const DECLARED: [(&str, &str); 4] = [
    ("orch", "orch"),
    ("orch2", "orch"),
    ("astra5c", "builder"),
    ("orion", "builder"),
];

/// One running name in `hylla --json board agents`: with its record's type and state, or with no
/// record.
pub fn running(name: &str, agent: Option<(&str, &str)>) -> String {
    let agent = agent.map_or_else(
        || "null".to_owned(),
        |(type_name, state)| {
            format!(
                r#"{{"short_id":"s-{name}","type_name":"{type_name}","state":"{state}","terminal":null}}"#
            )
        },
    );
    format!(r#"{{"name":"{name}","agent":{agent},"work":null}}"#)
}

/// What `hylla --json board agents` prints for these running entries and this `unread` value.
pub fn agents_report(entries: &[String], unread: &str) -> String {
    format!(
        r#"{{"kind":"Board","action":"agents","line":"","result":{{"running":[{}],"unread":{unread},"queue_declared":true,"pinned":"","withheld":[]}}}}"#,
        entries.join(",")
    )
}

/// Git's words for a fetch that another fetch of the same repository beat to the ref lock.
pub const LOST_REF_LOCK: &str = "error: cannot lock ref 'refs/remotes/origin/main': is at 296630294b62 but expected 91f972ea57f0";

pub struct Fixture {
    _tmp: tempfile::TempDir,
    pub base: Utf8PathBuf,
    pub home: Utf8PathBuf,
    pub stub: Utf8PathBuf,
    pub bin: Utf8PathBuf,
    pub origin: Utf8PathBuf,
    pub seed: Utf8PathBuf,
    pub root: Utf8PathBuf,
    pub main: Utf8PathBuf,
    /// The folder the tool reads the gate's marker and lock from.
    pub gate: Utf8PathBuf,
    /// The folder the tool looks for lane build folders in.
    pub builds: Utf8PathBuf,
}

pub fn utf8(p: &Path) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf-8 temp path")
}

pub fn code(out: &Output) -> i32 {
    out.status.code().unwrap_or(-1)
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

pub fn run_ok(cmd: &mut Command) -> Output {
    let out = cmd.output().expect("spawn");
    assert!(
        out.status.success(),
        "{cmd:?} failed: {}\n{}",
        stdout(&out),
        stderr(&out)
    );
    out
}

impl Fixture {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = utf8(&fs::canonicalize(tmp.path()).expect("canon"));
        let home = base.join("home");
        let stub = base.join("stub");
        let bin = base.join("bin");
        fs::create_dir_all(home.join(".config/worktrunk")).expect("home");
        fs::create_dir_all(&stub).expect("stub");
        fs::create_dir_all(&bin).expect("bin");
        let gate = base.join("gate");
        fs::create_dir_all(&gate).expect("gate");
        let builds = base.join("builds");
        fs::create_dir_all(&builds).expect("builds");
        fs::write(
            home.join(".config/worktrunk/config.toml"),
            "worktree-path = \"{{ repo_path }}/lanes/wt-{{ branch | sanitize }}\"\n",
        )
        .expect("wt config");
        use std::os::unix::fs::PermissionsExt as _;
        for (program, text) in [("wt", STUB), ("hylla", STUB_HYLLA)] {
            let path = bin.join(program);
            fs::write(&path, text).expect("stub program");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let fx = Self {
            origin: base.join("origin.git"),
            seed: base.join("seed"),
            root: base.join("root"),
            main: base.join("root/main"),
            gate,
            builds,
            _tmp: tmp,
            base,
            home,
            stub,
            bin,
        };
        fx.git(
            &fx.base,
            &["init", "-q", "--bare", "-b", "main", fx.origin.as_str()],
        );
        fx.git(
            &fx.base,
            &["clone", "-q", fx.origin.as_str(), fx.seed.as_str()],
        );
        fx.git(&fx.seed, &["config", "commit.gpgsign", "false"]);
        fs::write(fx.seed.join("a.txt"), "one\ntwo\nthree\n").expect("a");
        fs::write(fx.seed.join("b.txt"), "b\n").expect("b");
        fs::write(
            fx.seed.join(".gitignore"),
            "/.hylla/*\n!/.hylla/constitutions.json\n",
        )
        .expect("ignore");
        fx.git(&fx.seed, &["add", "."]);
        fx.git(&fx.seed, &["commit", "-q", "-m", "init"]);
        fx.git(&fx.seed, &["push", "-q", "origin", "main"]);
        fx.git(
            &fx.base,
            &[
                "clone",
                "-q",
                "--bare",
                fx.origin.as_str(),
                fx.root.as_str(),
            ],
        );
        fx.git(
            &fx.root,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        );
        // Every worktree shares the bare root's config.
        fx.git(&fx.root, &["config", "commit.gpgsign", "false"]);
        fx.git(&fx.root, &["fetch", "-q", "origin"]);
        // The main checkout is a worktree of the bare root, as on this machine; worktrunk makes
        // every other lane.
        fx.git(
            &fx.root,
            &["worktree", "add", "-q", fx.main.as_str(), "main"],
        );
        fx.declare(&DECLARED);
        assert_eq!(
            fx.found("hylla").as_deref(),
            Some(fx.bin.join("hylla").as_str()),
            "the hylla on the fixture PATH must be the stub"
        );
        let url = fx.git_text(&fx.main, &["remote", "get-url", "origin"]);
        assert!(
            url.trim().starts_with(fx.base.as_str()),
            "origin {url} is outside the temp folder"
        );
        fx
    }

    /// A command with a cleared environment that keeps it inside the temp folder.
    pub fn cmd(&self, program: &str, cwd: &Utf8Path) -> Command {
        let canon = utf8(&fs::canonicalize(cwd).expect("canon cwd"));
        assert!(
            canon.starts_with(&self.base),
            "{canon} is outside the temp folder {}",
            self.base
        );
        let mut cmd = Command::new(program);
        cmd.current_dir(&canon)
            .env_clear()
            .env(
                "PATH",
                format!("{}:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin", self.bin),
            )
            .env("TMPDIR", std::env::temp_dir())
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CEILING_DIRECTORIES", &self.base)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .env("STUB_DIR", &self.stub)
            .env("GH_CONFIG_DIR", self.home.join(".config/gh"))
            .env("GH_HOST", "github.invalid")
            .env("LANE_GATE_VOLUME", &self.gate)
            .env("LANE_BUILD_VOLUME", &self.builds)
            .env("LANE_TEST_POLL_MS", "0");
        cmd
    }

    pub fn git(&self, dir: &Utf8Path, args: &[&str]) -> Output {
        run_ok(self.cmd("/opt/homebrew/bin/git", dir).args(args))
    }

    pub fn git_text(&self, dir: &Utf8Path, args: &[&str]) -> String {
        stdout(&self.git(dir, args))
    }

    /// Exit status of a git call that may fail.
    pub fn git_code(&self, dir: &Utf8Path, args: &[&str]) -> i32 {
        code(
            &self
                .cmd("/opt/homebrew/bin/git", dir)
                .args(args)
                .output()
                .expect("git"),
        )
    }

    pub fn head(&self, dir: &Utf8Path) -> String {
        self.git_text(dir, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// Runs the tool in `cwd`.
    pub fn lane(&self, cwd: &Utf8Path, args: &[&str]) -> Output {
        self.cmd(BIN, cwd).args(args).output().expect("spawn lane")
    }

    /// Makes a lane on a new branch from origin/main through real worktrunk; returns its path.
    pub fn make_lane(&self, branch: &str) -> Utf8PathBuf {
        run_ok(self.cmd(REAL_WT, &self.main).args([
            "switch",
            "--create",
            branch,
            "--base",
            "origin/main",
            "--no-cd",
            "--yes",
        ]));
        let path = self
            .root
            .join("lanes")
            .join(format!("wt-{}", branch.replace('/', "-")));
        assert!(path.is_dir(), "wt made no lane at {path}");
        path
    }

    pub fn set_owner(&self, branch: &str, owner: &str) {
        let key = format!("branch.{branch}.hyllaowner");
        self.git(&self.main, &["config", "--local", &key, owner]);
    }

    pub fn owner(&self, branch: &str) -> Option<String> {
        let key = format!("branch.{branch}.hyllaowner");
        let out = self
            .cmd("/opt/homebrew/bin/git", &self.main)
            .args(["config", "--get", &key])
            .output()
            .expect("git");
        out.status.success().then(|| stdout(&out).trim().to_owned())
    }

    /// Commits `content` to `file` on origin's main through the seed clone; returns the commit.
    pub fn advance_origin(&self, file: &str, content: &str) -> String {
        self.git(&self.seed, &["pull", "-q", "--ff-only"]);
        self.write(&self.seed, file, content);
        self.git(&self.seed, &["add", file]);
        self.git(&self.seed, &["commit", "-q", "-m", "chore: move origin"]);
        self.git(&self.seed, &["push", "-q", "origin", "main"]);
        self.head(&self.seed)
    }

    /// Commits `content` to `file` in a lane with plain git, as a test's set-up.
    pub fn commit_in(&self, dir: &Utf8Path, file: &str, content: &str) -> String {
        fs::write(dir.join(file), content).expect("write");
        self.git(dir, &["add", file]);
        self.git(dir, &["commit", "-q", "-m", "test: set-up"]);
        self.head(dir)
    }

    pub fn write(&self, dir: &Utf8Path, file: &str, content: &str) {
        let path = dir.join(file);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, content).expect("write");
    }

    pub fn approvals(&self, state: &str) {
        fs::write(
            self.stub.join("approvals.json"),
            format!("{{\"state\": \"{state}\", \"commands\": [], \"stale\": []}}"),
        )
        .expect("approvals");
    }

    /// Declares exactly these running names, each with a living record of its type.
    pub fn declare(&self, names: &[(&str, &str)]) {
        let entries: Vec<String> = names
            .iter()
            .map(|(name, type_name)| running(name, Some((type_name, "living"))))
            .collect();
        self.agents_json(&agents_report(&entries, "null"));
    }

    /// Makes the stub `hylla` print `text` for the list of who runs now.
    pub fn agents_json(&self, text: &str) {
        fs::write(self.stub.join("agents.json"), text).expect("agents.json");
    }

    /// Makes the stub `hylla` fail with `text` on stderr.
    pub fn hylla_fails(&self, text: &str) {
        fs::write(self.stub.join("hylla-fails"), format!("{text}\n")).expect("hylla knob");
    }

    /// Makes the stub `hylla` never answer.
    pub fn hylla_hangs(&self) {
        fs::write(self.stub.join("hylla-hangs"), "").expect("hylla knob");
    }

    /// The names of the environment the stub `hylla` last ran with, one per line.
    pub fn hylla_env(&self) -> Vec<String> {
        fs::read_to_string(self.stub.join("hylla.env"))
            .expect("the stub hylla ran")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Every argv the stub `hylla` saw, one line each.
    pub fn hylla_calls(&self) -> Vec<String> {
        fs::read_to_string(self.stub.join("hylla.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Every argv the stub `wt` saw, one line each.
    pub fn wt_calls(&self) -> Vec<String> {
        fs::read_to_string(self.stub.join("argv.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Holds the gate checkout's lock in the test's gate folder, as a running round does, until
    /// the returned file drops.
    pub fn hold_gate_lock(&self) -> fs::File {
        let path = self.gate.join("gate-checkout-run.lock");
        fs::write(&path, "gate (test)").expect("gate lock");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("open gate lock");
        file.try_lock().expect("take gate lock");
        file
    }

    /// The path of `program` as the fixture's PATH finds it, if any.
    pub fn found(&self, program: &str) -> Option<String> {
        let out = self
            .cmd("/bin/sh", &self.base)
            .args(["-c", "command -v \"$0\"", program])
            .output()
            .expect("sh");
        out.status.success().then(|| stdout(&out).trim().to_owned())
    }

    /// Puts the stub `git` first on PATH and proves it is the one found.
    pub fn stub_git(&self) {
        use std::os::unix::fs::PermissionsExt as _;
        let path = self.bin.join("git");
        fs::write(&path, STUB_GIT).expect("stub git");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        let found = stdout(&run_ok(
            self.cmd("/bin/sh", &self.base)
                .args(["-c", "command -v git"]),
        ));
        assert_eq!(found.trim(), path.as_str(), "git must be the stub");
    }

    /// Makes the n-th fetch of the tool fail with `text` on stderr.
    pub fn fetch_fails(&self, n: u32, text: &str) {
        fs::write(
            self.stub.join(format!("fetch-fails.{n}")),
            format!("{text}\n"),
        )
        .expect("fetch knob");
    }

    /// Makes the tool's merge commit call under the stub `git` find MERGE_HEAD naming `commit`
    /// already in the lane, written just after the tool's own checks.
    pub fn merge_head_appears(&self, commit: &str) {
        fs::write(self.stub.join("merge-head"), format!("{commit}\n")).expect("merge-head knob");
    }

    /// Makes every `git -C <dir> diff --cached --name-only` under the stub `git` fail with `text`.
    pub fn diff_cached_fails(&self, text: &str) {
        fs::write(self.stub.join("diff-cached-fails"), format!("{text}\n")).expect("diff knob");
    }

    /// The lane's own git folder.
    pub fn git_dir(&self, lane: &Utf8Path) -> Utf8PathBuf {
        Utf8PathBuf::from(
            self.git_text(lane, &["rev-parse", "--absolute-git-dir"])
                .trim(),
        )
    }

    /// Holds the lane lock of `lane` as another lane command does, with `line` in its file,
    /// until the returned file drops.
    pub fn hold_lane_lock(&self, lane: &Utf8Path, line: &str) -> fs::File {
        let path = self.git_dir(lane).join("lane.lock");
        fs::write(&path, line).expect("lane lock");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("open lane lock");
        file.try_lock().expect("take lane lock");
        file
    }

    /// How many fetches the tool ran under the stub `git`.
    pub fn fetch_calls(&self) -> u32 {
        fs::read_to_string(self.stub.join("fetch.count"))
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0)
    }

    pub fn lanes_dir(&self, name: &str) -> Utf8PathBuf {
        self.root.join("lanes").join(name)
    }
}
