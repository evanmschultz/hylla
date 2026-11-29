//! The repository's own worktrunk pre-start hook (`.config/wt.toml`), run under `sh` as worktrunk
//! runs it, with this build's `hylla-build` on PATH and a temp scratch root: the cargo config it
//! writes names the claimed build folder, and caps cargo at half the cores in every worktree but
//! the gate's fixed `wt-batch3` checkout. The hook also copies the listed ignored files and links
//! the main checkout's machine file into the new worktree.

use std::fs;
use std::process::{Child, Command};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_build_clean::ROOT_MARKER;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-build");
const HOOKS: &str = include_str!("../../../.config/wt.toml");
const INCLUDE: &str = include_str!("../../../.worktreeinclude");

/// The `[pre-start]` table's lines, each `key = value` on one line, up to the next table.
fn pre_start_lines() -> impl Iterator<Item = &'static str> {
    let section = HOOKS
        .split_once("[pre-start]")
        .expect("a [pre-start] table")
        .1;
    let table = section
        .split_once("\n[")
        .map_or(section, |(table, _)| table);
    table
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
}

/// One pre-start key's command, as worktrunk reads it: a literal `'''` string or a basic `"` one
/// with no escapes.
fn pre_start(key: &str) -> &'static str {
    let value = pre_start_lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(" = "))
        .unwrap_or_else(|| panic!("a pre-start key {key}"));
    value
        .strip_prefix("'''")
        .and_then(|v| v.strip_suffix("'''"))
        .or_else(|| value.strip_prefix('"')?.strip_suffix('"'))
        .unwrap_or_else(|| panic!("{key} is a one-line literal or basic string: {value}"))
}

/// Every pre-start key, in file order.
fn pre_start_keys() -> Vec<&'static str> {
    pre_start_lines()
        .map(|l| l.split_once(" = ").expect("key = value").0)
        .collect()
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
    main: Utf8PathBuf,
}

/// Stands in for `wt step copy-ignored`, which needs a real repository: it copies the one listed
/// file the race test watches, and like the real step it skips a file that already exists.
const WT_STUB: &str = "#!/bin/sh\nmkdir -p .hylla && { [ -e .hylla/heavy-run.toml ] || printf 'copied\\n' > .hylla/heavy-run.toml; }\n";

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
        let wt = bin.join("wt");
        fs::write(&wt, WT_STUB).expect("wt stub");
        fs::set_permissions(&wt, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("wt stub executable");
        let main = base.join("main");
        fs::create_dir_all(main.join(".hylla")).expect("main .hylla");
        fs::write(main.join(".hylla/MACHINE.md"), b"# machine\n").expect("main machine file");
        Self {
            _tmp: tmp,
            base,
            root,
            bin,
            main,
        }
    }

    /// A new, empty worktree folder named `name`.
    fn worktree(&self, name: &str) -> Utf8PathBuf {
        let worktree = self.base.join("lanes").join(name);
        fs::create_dir_all(&worktree).expect("worktree");
        worktree
    }

    /// Starts pre-start `key` for `worktree` under `sh`, in the worktree, with the templates
    /// filled in as worktrunk fills them.
    fn spawn(&self, key: &str, worktree: &Utf8Path) -> Child {
        let script = pre_start(key)
            .replace("{{ worktree_path }}", &sh_word(worktree))
            .replace(
                "{{ worktree_path_of_branch('main') }}",
                &sh_word(&self.main),
            );
        let path = format!("{}:{}", self.bin, std::env::var("PATH").unwrap_or_default());
        Command::new("sh")
            .args(["-c", &script])
            .current_dir(worktree)
            .env("PATH", path)
            .env("CASCADE_SCRATCH_ROOT", &self.root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn sh")
    }

    /// Waits for a started key and returns its stdout; a failure fails the test.
    fn finish(key: &str, child: Child) -> String {
        let out = child.wait_with_output().expect("wait sh");
        assert!(
            out.status.success(),
            "the {key} hook failed: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The cargo config claim writes for a capped worktree folder `name`.
    fn claimed(&self, name: &str, jobs: usize) -> String {
        let folder = self.root.join(format!("hylla-build-{name}"));
        format!("[build]\ntarget-dir = \"{folder}\"\njobs = {jobs}\n")
    }

    /// Runs the hook for a new worktree folder named `name`; returns the cargo config it wrote.
    fn run(&self, name: &str) -> String {
        let worktree = self.worktree(name);
        let stdout = Self::finish("hylla-build", self.spawn("hylla-build", &worktree));
        let folder = self.root.join(format!("hylla-build-{name}"));
        assert_eq!(stdout, format!("CARGO_TARGET_DIR={folder}\n"));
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

#[test]
fn the_copy_key_requires_the_include_list() {
    assert_eq!(pre_start("copy"), "wt step copy-ignored --require-include");
}

#[test]
fn a_new_worktree_gets_the_heavy_run_settings_copied() {
    assert!(
        INCLUDE.lines().any(|l| l.trim() == ".hylla/heavy-run.toml"),
        "{INCLUDE}"
    );
}

#[test]
fn the_machine_key_links_the_main_checkouts_machine_file() {
    let hook = Hook::new();
    let worktree = hook.worktree("wt-feat");
    Hook::finish("machine", hook.spawn("machine", &worktree));
    let link = worktree.join(".hylla/MACHINE.md");
    let meta = fs::symlink_metadata(&link).expect("the hook made .hylla/MACHINE.md");
    assert!(meta.file_type().is_symlink(), "{link} is not a link");
    assert_eq!(
        fs::read_link(&link).expect("read link"),
        hook.main.join(".hylla/MACHINE.md")
    );
    assert_eq!(
        fs::read_to_string(&link).expect("follow link"),
        "# machine\n"
    );
}

/// No include pattern may reach a file another pre-start key writes: copy-ignored would then race
/// claim for `.hylla/cargo-build.toml`, or put a plain `.hylla/MACHINE.md` where the link goes.
/// A pattern naming either file, naming the `.hylla` folder whole, or with a glob outside a fixed
/// folder other than `.hylla` is refused.
#[test]
fn the_include_list_reaches_no_file_another_key_writes() {
    let globbed = |s: &str| s.contains(['*', '?', '[']);
    for line in INCLUDE.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path = line.trim_start_matches('/');
        assert!(
            !path.contains("cargo-build.toml") && !path.contains("MACHINE.md"),
            "{line} names a file another key writes"
        );
        let first = path.split_once('/').map(|(first, _)| first);
        let reaches = match first {
            None => true,
            Some(first) => {
                first == ".hylla" && (path == ".hylla/" || globbed(path)) || globbed(first)
            }
        };
        assert!(!reaches, "{line} can match a file another key writes");
    }
}

/// worktrunk runs a table's keys at once; none of them may spoil the cargo config claim writes.
/// The stand-in `wt` copies only `.hylla/heavy-run.toml`, and makes `.hylla` with `mkdir -p`;
/// the real copy-ignored making `.hylla` beside the other keys is not run here, and
/// `the_include_list_reaches_no_file_another_key_writes` holds what it may copy.
#[test]
fn every_pre_start_key_at_once_leaves_the_cargo_config_as_claim_wrote_it() {
    assert_eq!(pre_start_keys(), ["hylla-build", "copy", "machine"]);
    let hook = Hook::new();
    let cores = std::thread::available_parallelism().expect("cores").get();
    for n in 0..8 {
        let name = format!("wt-race-{n}");
        let worktree = hook.worktree(&name);
        let children: Vec<_> = pre_start_keys()
            .into_iter()
            .map(|key| (key, hook.spawn(key, &worktree)))
            .collect();
        for (key, child) in children {
            Hook::finish(key, child);
        }
        let written = fs::read_to_string(worktree.join(".hylla/cargo-build.toml"))
            .expect("claim wrote .hylla/cargo-build.toml");
        assert_eq!(written, hook.claimed(&name, cores.div_ceil(2)));
        assert!(
            fs::symlink_metadata(worktree.join(".hylla/MACHINE.md"))
                .expect("machine file")
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(worktree.join(".hylla/heavy-run.toml")).expect("copied file"),
            "copied\n"
        );
    }
}
