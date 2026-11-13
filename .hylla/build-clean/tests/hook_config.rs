//! The repository's own worktrunk pre-start hook (`.config/wt.toml`), run under `sh` as worktrunk
//! runs it, with this build's `hylla-build` on PATH and a temp scratch root: the cargo config it
//! writes names the claimed build folder, and caps cargo at half the cores in every worktree but
//! the gate's fixed `wt-batch3` checkout (DL-771).

use std::fs;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_build_clean::ROOT_MARKER;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-build");
const HOOKS: &str = include_str!("../../../.config/wt.toml");

/// The pre-start `hylla-build` command, as worktrunk reads it.
fn pre_start() -> &'static str {
    let section = HOOKS
        .split_once("[pre-start]")
        .expect("a [pre-start] table")
        .1;
    let body = section
        .split_once("hylla-build = '''")
        .expect("a literal hylla-build hook")
        .1;
    body.split_once("'''").expect("a closed literal").0
}

/// `path` as one shell word, the way worktrunk escapes a template variable.
fn sh_word(path: &Utf8Path) -> String {
    format!("'{}'", path.as_str().replace('\'', r"'\''"))
}

struct Hook {
    _tmp: tempfile::TempDir,
    base: Utf8PathBuf,
    root: Utf8PathBuf,
    bin: Utf8PathBuf,
}

impl Hook {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        // A space in every path proves the hook leans on the escaping, not on luck.
        let canon = fs::canonicalize(tmp.path()).expect("canon");
        let base = Utf8PathBuf::from_path_buf(canon)
            .expect("utf-8 temp path")
            .join("with space");
        let root = base.join("scratch");
        let bin = base.join("bin");
        fs::create_dir_all(&root).expect("root");
        fs::write(root.join(ROOT_MARKER), b"").expect("root marker");
        fs::create_dir_all(&bin).expect("bin");
        std::os::unix::fs::symlink(BIN, bin.join("hylla-build")).expect("hylla-build on PATH");
        Self {
            _tmp: tmp,
            base,
            root,
            bin,
        }
    }

    /// Runs the hook for a new worktree folder named `name`; returns the cargo config it wrote.
    fn run(&self, name: &str) -> String {
        let worktree = self.base.join("lanes").join(name);
        fs::create_dir_all(&worktree).expect("worktree");
        let script = pre_start().replace("{{ worktree_path }}", &sh_word(&worktree));
        let path = format!("{}:{}", self.bin, std::env::var("PATH").unwrap_or_default());
        let out = Command::new("sh")
            .args(["-c", &script])
            .env("PATH", path)
            .env("CASCADE_SCRATCH_ROOT", &self.root)
            .output()
            .expect("spawn sh");
        assert!(
            out.status.success(),
            "the hook failed for {name}: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let folder = self.root.join(format!("hylla-build-{name}"));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("CARGO_TARGET_DIR={folder}\n")
        );
        let written = fs::read_to_string(worktree.join(".hylla/cargo-build.toml"))
            .expect("the hook wrote .hylla/cargo-build.toml");
        assert!(
            written.starts_with(&format!("[build]\ntarget-dir = \"{folder}\"\n")),
            "{written}"
        );
        written
    }
}

fn jobs(written: &str) -> Vec<&str> {
    written
        .lines()
        .filter(|l| l.trim_start().starts_with("jobs"))
        .collect()
}

#[test]
fn a_worktree_beside_the_gate_builds_with_half_the_cores() {
    let hook = Hook::new();
    let cores = std::thread::available_parallelism().expect("cores").get();
    let written = hook.run("wt-feat");
    assert_eq!(
        jobs(&written),
        [format!("jobs = {}", cores.div_ceil(2)).as_str()],
        "{written}"
    );
}

#[test]
fn the_gate_checkout_keeps_every_core() {
    let hook = Hook::new();
    let written = hook.run("wt-batch3");
    assert!(jobs(&written).is_empty(), "{written}");
    // A name that only starts like the gate's is capped like any other worktree.
    assert_eq!(jobs(&hook.run("wt-batch3-copy")).len(), 1);
}
