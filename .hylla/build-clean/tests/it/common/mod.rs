//! A temp repository, home folder and scratch root, driven with real git and real worktrunk
//! (`wt`), so neither the developer's git config nor worktrunk's user config nor the machine's
//! real scratch root is read or written.

// Each test program uses a different part of this module.
#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_build_clean::{OWNER_MARKER, ROOT_MARKER, ScratchRoot};

pub const WT: &str = "/opt/homebrew/bin/wt";
pub const BIN: &str = env!("CARGO_BIN_EXE_hylla-build");

pub struct Fixture {
    _tmp: tempfile::TempDir,
    pub base: Utf8PathBuf,
    pub home: Utf8PathBuf,
    pub repo: Utf8PathBuf,
    pub root: Utf8PathBuf,
    pub hook_out: Utf8PathBuf,
}

pub fn utf8(p: &Path) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf-8 temp path")
}

/// Environment that keeps git and wt away from the developer's own configuration.
pub fn isolate<'a>(cmd: &'a mut Command, home: &Utf8Path) -> &'a mut Command {
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("CASCADE_SCRATCH_ROOT")
        .env("SCCACHE_CONF", sccache_config(home))
        .env_remove("SCCACHE_BASEDIRS")
}

/// The sccache settings file every isolated command reads; it exists only when a test writes it.
pub fn sccache_config(home: &Utf8Path) -> Utf8PathBuf {
    home.join("sccache-config")
}

pub fn run_ok(cmd: &mut Command) -> Output {
    let out = cmd.output().expect("spawn");
    assert!(
        out.status.success(),
        "{cmd:?} failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

impl Fixture {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        // A space in every path proves the hook lines rely on worktrunk's own shell escaping of
        // template variables, not on luck.
        let base = utf8(&fs::canonicalize(tmp.path()).expect("canon")).join("with space");
        fs::create_dir_all(&base).expect("base");
        let home = base.join("home");
        let repo = base.join("repo");
        let root = base.join("scratch");
        let hook_out = base.join("hook-out.txt");
        fs::create_dir_all(home.join(".config")).expect("home");
        fs::create_dir_all(repo.join(".config")).expect("repo");
        fs::create_dir_all(&root).expect("root");
        fs::write(root.join(ROOT_MARKER), b"").expect("root marker");
        fs::write(home.join("wt-user.toml"), b"").expect("wt user config");
        // The pre-start hook of wt.toml.example, with this build's binary and the temp root.
        let hook = format!(
            "[pre-start]\nhylla-build = \"'{BIN}' --root '{root}' claim {{{{ worktree_path }}}} > '{hook_out}'\"\n"
        );
        fs::write(repo.join(".config/wt.toml"), hook).expect("wt.toml");
        let fx = Self {
            _tmp: tmp,
            base,
            home,
            repo,
            root,
            hook_out,
        };
        fx.git(&["init", "-q", "-b", "main"]);
        fx.git(&["add", "."]);
        fx.git(&["commit", "-q", "-m", "init"]);
        fx
    }

    pub fn git(&self, args: &[&str]) -> Output {
        run_ok(isolate(
            Command::new("git").arg("-C").arg(&self.repo).args(args),
            &self.home,
        ))
    }

    pub fn wt(&self, args: &[&str]) -> Output {
        run_ok(&mut self.wt_cmd(args))
    }

    /// Runs worktrunk and returns its output whatever the exit code.
    pub fn wt_output(&self, args: &[&str]) -> Output {
        self.wt_cmd(args).output().expect("spawn wt")
    }

    fn wt_cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(WT);
        cmd.arg("-C")
            .arg(&self.repo)
            .arg("--config")
            .arg(self.home.join("wt-user.toml"))
            .args(args);
        isolate(&mut cmd, &self.home);
        cmd
    }

    /// Creates a worktree through worktrunk, running the pre-start hook, and returns its path.
    pub fn wt_create(&self, branch: &str) -> Utf8PathBuf {
        self.wt(&["switch", "--create", branch, "--no-cd", "--yes"]);
        let listed = self.git(&["worktree", "list", "--porcelain"]);
        let text = String::from_utf8(listed.stdout).expect("utf8");
        let path = text
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .map(Utf8PathBuf::from)
            .find(|p| {
                p.file_name()
                    .is_some_and(|n| n.ends_with(&format!(".{branch}")))
            })
            .unwrap_or_else(|| panic!("wt made no worktree for {branch}: {text}"));
        utf8(&fs::canonicalize(&path).expect("canon worktree"))
    }

    pub fn wt_remove(&self, branch: &str) {
        self.wt(&["remove", branch, "--foreground", "--yes", "--no-hooks"]);
        assert!(
            !String::from_utf8(self.git(&["worktree", "list"]).stdout)
                .expect("utf8")
                .contains(&format!(".{branch}")),
            "git still lists {branch} after wt remove"
        );
    }

    pub fn bin(&self) -> Command {
        let mut cmd = Command::new(BIN);
        isolate(&mut cmd, &self.home);
        cmd
    }

    pub fn bin_rooted(&self, args: &[&str]) -> Output {
        let mut cmd = self.bin();
        cmd.arg("--root").arg(&self.root).args(args);
        cmd.output().expect("spawn hylla-build")
    }

    pub fn scratch(&self) -> ScratchRoot {
        ScratchRoot::open(Some(&self.root)).expect("scratch root")
    }

    pub fn folder(&self, worktree: &Utf8Path) -> Utf8PathBuf {
        self.root.join(format!(
            "hylla-build-{}",
            worktree.file_name().expect("name").to_ascii_lowercase()
        ))
    }

    /// Writes an owner marker naming `worktree` into `folder`, replacing any marker there.
    pub fn mark(&self, folder: &Utf8Path, worktree: &Utf8Path) {
        let body = serde_json::to_vec(&serde_json::json!({ "worktree": worktree.as_str() }))
            .expect("json");
        fs::write(folder.join(OWNER_MARKER), body).expect("marker");
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

pub fn size_of(dir: &Utf8Path) -> u64 {
    hylla_build_clean::size_of(dir.as_std_path()).expect("size")
}
