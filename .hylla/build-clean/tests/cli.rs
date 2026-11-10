//! End-to-end checks with real git and real worktrunk (`wt`) in temp folders.
//!
//! Each test builds its own repository, home folder and scratch root, so neither the
//! developer's git config nor worktrunk's user config nor the machine's real scratch root is
//! read or written.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_build_clean::{
    Error, OWNER_MARKER, ROOT_MARKER, ScratchRoot, SweepEntry, claim, release, sweep_dry_run,
};

const WT: &str = "/opt/homebrew/bin/wt";
const BIN: &str = env!("CARGO_BIN_EXE_hylla-build");

struct Fixture {
    _tmp: tempfile::TempDir,
    base: Utf8PathBuf,
    home: Utf8PathBuf,
    repo: Utf8PathBuf,
    root: Utf8PathBuf,
    hook_out: Utf8PathBuf,
}

fn utf8(p: &Path) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf-8 temp path")
}

/// Environment that keeps git and wt away from the developer's own configuration.
fn isolate<'a>(cmd: &'a mut Command, home: &Utf8Path) -> &'a mut Command {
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
}

fn run_ok(cmd: &mut Command) -> Output {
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
    fn new() -> Self {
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
        // The same hook shape as wt.toml.example, with this build's binary and the temp root.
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

    fn git(&self, args: &[&str]) -> Output {
        run_ok(isolate(
            Command::new("git").arg("-C").arg(&self.repo).args(args),
            &self.home,
        ))
    }

    fn wt(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(WT);
        cmd.arg("-C")
            .arg(&self.repo)
            .arg("--config")
            .arg(self.home.join("wt-user.toml"))
            .args(args);
        run_ok(isolate(&mut cmd, &self.home))
    }

    /// Creates a worktree through worktrunk, running the pre-start hook, and returns its path.
    fn wt_create(&self, branch: &str) -> Utf8PathBuf {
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

    fn wt_remove(&self, branch: &str) {
        self.wt(&["remove", branch, "--foreground", "--yes", "--no-hooks"]);
        assert!(
            !String::from_utf8(self.git(&["worktree", "list"]).stdout)
                .expect("utf8")
                .contains(&format!(".{branch}")),
            "git still lists {branch} after wt remove"
        );
    }

    fn bin(&self) -> Command {
        let mut cmd = Command::new(BIN);
        isolate(&mut cmd, &self.home);
        cmd
    }

    fn bin_rooted(&self, args: &[&str]) -> Output {
        let mut cmd = self.bin();
        cmd.arg("--root").arg(&self.root).args(args);
        cmd.output().expect("spawn hylla-build")
    }

    fn scratch(&self) -> ScratchRoot {
        ScratchRoot::open(Some(&self.root)).expect("scratch root")
    }

    fn folder(&self, worktree: &Utf8Path) -> Utf8PathBuf {
        self.root.join(format!(
            "hylla-build-{}",
            worktree.file_name().expect("name").to_ascii_lowercase()
        ))
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn size_of(dir: &Utf8Path) -> u64 {
    hylla_build_clean::size_of(dir.as_std_path()).expect("size")
}

#[test]
fn wt_hook_claims_and_release_deletes_only_after_git_drops_the_worktree() {
    let fx = Fixture::new();
    let feat = fx.wt_create("feat");
    let other = fx.wt_create("other");
    let feat_dir = fx.folder(&feat);
    let other_dir = fx.folder(&other);

    // The pre-start hook ran the binary and printed the build folder for the caller.
    let hook_line = fs::read_to_string(&fx.hook_out).expect("hook output");
    assert_eq!(hook_line, format!("CARGO_TARGET_DIR={other_dir}\n"));
    let owner: serde_json::Value =
        serde_json::from_slice(&fs::read(feat_dir.join(OWNER_MARKER)).expect("marker"))
            .expect("json");
    assert_eq!(owner, serde_json::json!({ "worktree": feat.as_str() }));

    // Claiming again is idempotent.
    let again = fx.bin_rooted(&["claim", feat.as_str()]);
    assert!(again.status.success(), "{}", stderr(&again));
    assert_eq!(stdout(&again), format!("CARGO_TARGET_DIR={feat_dir}\n"));

    fs::write(feat_dir.join("artifact.bin"), vec![7u8; 1234]).expect("artifact");
    fs::write(other_dir.join("artifact.bin"), vec![9u8; 99]).expect("control artifact");
    let feat_bytes = size_of(&feat_dir);

    // Still on disk and listed by git: refused, nothing deleted.
    let early = fx.bin_rooted(&["release", feat.as_str(), "--repo", fx.repo.as_str()]);
    assert!(!early.status.success());
    assert!(
        stderr(&early).contains("still exists on disk"),
        "{}",
        stderr(&early)
    );
    assert!(feat_dir.join("artifact.bin").is_file());

    fx.wt_remove("feat");
    let done = fx.bin_rooted(&["release", feat.as_str(), "--repo", fx.repo.as_str()]);
    assert!(done.status.success(), "{}", stderr(&done));
    assert_eq!(
        stdout(&done),
        format!("deleted {feat_dir} {feat_bytes} bytes\n")
    );
    assert!(
        fs::symlink_metadata(&feat_dir).is_err(),
        "feat build folder survived"
    );

    // Control: the live worktree's folder is untouched.
    assert_eq!(
        fs::read(other_dir.join("artifact.bin")).expect("control"),
        vec![9u8; 99]
    );
}

#[test]
fn claim_refuses_a_folder_owned_by_another_worktree() {
    let fx = Fixture::new();
    let a = fx.base.join("a/same");
    let b = fx.base.join("b/same");
    fs::create_dir_all(&a).expect("a");
    fs::create_dir_all(&b).expect("b");
    let root = fx.scratch();
    let first = claim(&root, &a).expect("claim a");
    assert!(first.created);
    assert!(!claim(&root, &a).expect("claim a again").created);
    match claim(&root, &b) {
        Err(Error::OwnedByOther { owner, .. }) => assert_eq!(owner, a),
        other => panic!("expected OwnedByOther, got {other:?}"),
    }
}

#[test]
fn claim_refuses_a_name_that_does_not_slug() {
    let fx = Fixture::new();
    let odd = fx.base.join("has space");
    fs::create_dir_all(&odd).expect("dir");
    assert!(matches!(
        claim(&fx.scratch(), &odd),
        Err(Error::BadSlug { .. })
    ));
    let out = fx.bin_rooted(&["claim", odd.as_str()]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("does not slug cleanly"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn release_refuses_a_symlinked_build_folder() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    let folder = fx.folder(&gone);
    fs::remove_dir_all(&folder).expect("drop real folder");
    fx.wt_remove("gone");

    // A folder outside the root, marked as the removed worktree's, linked in under its name.
    let outside = fx.base.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(
        outside.join(OWNER_MARKER),
        serde_json::to_vec(&serde_json::json!({ "worktree": gone.as_str() })).expect("json"),
    )
    .expect("marker");
    fs::write(outside.join("precious"), b"keep").expect("precious");
    std::os::unix::fs::symlink(&outside, &folder).expect("symlink");

    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", fx.repo.as_str()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("is a symlink"), "{}", stderr(&out));
    assert!(
        fs::symlink_metadata(&folder)
            .expect("link")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(outside.join("precious")).expect("precious"),
        b"keep"
    );
}

#[test]
fn a_root_without_its_marker_is_refused() {
    let fx = Fixture::new();
    fs::remove_file(fx.root.join(ROOT_MARKER)).expect("drop marker");
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    let out = fx.bin_rooted(&["claim", wt.as_str()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains(ROOT_MARKER), "{}", stderr(&out));
    assert_eq!(
        fs::read_dir(&fx.root).expect("root").count(),
        0,
        "claim wrote into root"
    );
}

#[test]
fn no_declared_root_is_refused_and_the_env_root_is_honoured() {
    let fx = Fixture::new();
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    let out = fx
        .bin()
        .args(["claim", wt.as_str()])
        .output()
        .expect("spawn");
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("no scratch root declared"),
        "{}",
        stderr(&out)
    );

    let out = fx
        .bin()
        .env("CASCADE_SCRATCH_ROOT", &fx.root)
        .args(["claim", wt.as_str()])
        .output()
        .expect("spawn");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!("CARGO_TARGET_DIR={}\n", fx.folder(&wt))
    );
}

#[test]
fn sweep_dry_run_lists_the_orphan_and_the_unmarked_folder_and_deletes_nothing() {
    let fx = Fixture::new();
    let live = fx.wt_create("live");
    let gone = fx.wt_create("gone");
    fx.wt_remove("gone");
    let unmarked = fx.root.join("left-behind");
    fs::create_dir_all(&unmarked).expect("unmarked");
    fs::write(unmarked.join("x"), vec![0u8; 10]).expect("x");
    let outside = fx.base.join("elsewhere");
    fs::create_dir_all(&outside).expect("elsewhere");
    std::os::unix::fs::symlink(&outside, fx.root.join("a-link")).expect("symlink");

    let entries = sweep_dry_run(&fx.scratch(), std::slice::from_ref(&fx.repo)).expect("sweep");
    assert_eq!(
        entries,
        vec![
            SweepEntry::Orphan {
                folder: fx.folder(&gone),
                worktree: gone.clone(),
                bytes: size_of(&fx.folder(&gone)),
            },
            SweepEntry::Unmarked {
                folder: unmarked.clone(),
                bytes: 10,
            },
        ]
    );

    let out = fx.bin_rooted(&["sweep", "--dry-run", "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains(fx.folder(&gone).as_str()), "{text}");
    assert!(text.contains(unmarked.as_str()), "{text}");
    for kept in [fx.folder(&live), fx.folder(&gone), unmarked] {
        assert!(kept.is_dir(), "{kept} was touched");
    }

    let real = fx.bin_rooted(&["sweep", "--repo", fx.repo.as_str()]);
    assert!(!real.status.success(), "a real sweep must refuse");
    assert!(fx.folder(&gone).is_dir());
}

#[test]
fn release_refuses_a_worktree_git_still_lists_after_its_folder_is_gone() {
    let fx = Fixture::new();
    let stale = fx.wt_create("stale");
    let folder = fx.folder(&stale);
    // Removed from disk behind git's back: git still lists it until a prune.
    fs::remove_dir_all(&stale).expect("drop worktree dir");
    let out = fx.bin_rooted(&["release", stale.as_str(), "--repo", fx.repo.as_str()]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("still listed by git"),
        "{}",
        stderr(&out)
    );
    assert!(matches!(
        release(&fx.scratch(), &stale, &fx.repo),
        Err(Error::StillListed { .. })
    ));
    assert!(folder.is_dir(), "deleted while git still lists it");
}

#[test]
fn release_with_another_repo_never_deletes_a_live_worktrees_folder() {
    let fx = Fixture::new();
    let live = fx.wt_create("live");
    let folder = fx.folder(&live);
    fs::write(folder.join("artifact.bin"), vec![1u8; 50]).expect("artifact");

    let other_repo = fx.base.join("other-repo");
    fs::create_dir_all(&other_repo).expect("other repo");
    run_ok(isolate(
        Command::new("git")
            .arg("-C")
            .arg(&other_repo)
            .args(["init", "-q", "-b", "main"]),
        &fx.home,
    ));

    let out = fx.bin_rooted(&["release", live.as_str(), "--repo", other_repo.as_str()]);
    assert!(
        !out.status.success(),
        "released a live worktree: {}",
        stdout(&out)
    );
    assert!(stderr(&out).contains("still exists"), "{}", stderr(&out));
    assert!(folder.join("artifact.bin").is_file(), "live folder deleted");
}

#[test]
fn release_with_a_plain_folder_inside_a_repo_is_a_git_error() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    let folder = fx.folder(&gone);
    fx.wt_remove("gone");

    // A folder inside the main repository: git must not search upward and list that repository.
    let inner = fx.repo.join("notarepo");
    fs::create_dir_all(&inner).expect("inner");
    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", inner.as_str()]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("`git worktree list` failed"),
        "{}",
        stderr(&out)
    );
    assert!(folder.is_dir(), "deleted on a git failure");
}

#[test]
fn release_deletes_only_the_folder_claim_made_never_a_copied_marker() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    let folder = fx.folder(&gone);

    // A gate folder seeded by copying a build folder carries the same marker.
    let gate = fx.root.join("hylla-gate-main");
    fs::create_dir_all(&gate).expect("gate");
    fs::copy(folder.join(OWNER_MARKER), gate.join(OWNER_MARKER)).expect("copy marker");
    fs::write(gate.join("keep.bin"), vec![3u8; 77]).expect("gate artifact");

    fx.wt_remove("gone");
    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.starts_with(&format!("deleted {folder} ")), "{text}");
    assert!(
        fs::symlink_metadata(&folder).is_err(),
        "real folder survived"
    );
    assert_eq!(
        fs::read(gate.join("keep.bin")).expect("gate kept"),
        vec![3u8; 77]
    );
}

#[test]
fn a_symlinked_root_is_refused_with_or_without_a_trailing_slash() {
    let fx = Fixture::new();
    let link = fx.base.join("rootlink");
    std::os::unix::fs::symlink(&fx.root, &link).expect("symlink");
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    for spelling in [link.to_string(), format!("{link}/"), format!("{link}/.")] {
        let out = fx
            .bin()
            .args(["--root", spelling.as_str(), "claim", wt.as_str()])
            .output()
            .expect("spawn");
        assert!(
            !out.status.success(),
            "{spelling} accepted: {}",
            stdout(&out)
        );
        assert!(stderr(&out).contains("is a symlink"), "{}", stderr(&out));
    }
    assert!(
        !fx.folder(&wt).exists(),
        "claim wrote through a symlinked root"
    );
}

/// The background hook's report once it ends with a newline: the hook writes it in one line, so a
/// partial read is never taken for the answer. The bound only ends a hook that never runs.
fn wait_for_report(path: &Utf8Path) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the post-remove hook wrote no report to {path} within 60 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn wt_post_remove_hook_releases_the_build_folder() {
    let fx = Fixture::new();
    let release_out = fx.base.join("release-out.txt");
    let root = &fx.root;
    let hooks = format!(
        "[pre-start]\nhylla-build = \"'{BIN}' --root '{root}' claim {{{{ worktree_path }}}}\"\n\
         [post-remove]\nhylla-build = \"'{BIN}' --root '{root}' release {{{{ worktree_path }}}} --repo {{{{ repo_path }}}} > '{release_out}' 2>&1\"\n"
    );
    fs::write(fx.repo.join(".config/wt.toml"), hooks).expect("wt.toml");
    fx.git(&["add", "."]);
    fx.git(&["commit", "-q", "-m", "hooks"]);

    let feat = fx.wt_create("feat");
    let folder = fx.folder(&feat);
    assert!(folder.is_dir(), "pre-start hook did not claim");
    fx.wt(&["remove", "feat", "--foreground", "--yes"]);
    // worktrunk runs post-* hooks in the background even with --foreground (that flag governs the
    // removal), so the hook's own report is awaited rather than assumed done when wt returns.
    let said = wait_for_report(&release_out);
    assert!(said.starts_with(&format!("deleted {folder} ")), "{said}");
    assert!(fs::symlink_metadata(&folder).is_err(), "folder survived");
}

#[test]
fn a_git_failure_is_an_error_not_an_empty_list() {
    let fx = Fixture::new();
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    let root = fx.scratch();
    let claimed = claim(&root, &wt).expect("claim");
    fs::remove_dir_all(&wt).expect("drop worktree dir");

    let not_a_repo = fx.base.join("plain");
    fs::create_dir_all(&not_a_repo).expect("plain");
    let mut cmd = fx.bin();
    cmd.env("GIT_CEILING_DIRECTORIES", &fx.base)
        .arg("--root")
        .arg(&fx.root)
        .args(["release", wt.as_str(), "--repo", not_a_repo.as_str()]);
    let out = cmd.output().expect("spawn");
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("`git worktree list` failed"),
        "{}",
        stderr(&out)
    );
    assert!(claimed.folder.is_dir(), "deleted on a git failure");

    // The library refuses the same way; the temp folder sits inside no repository.
    assert!(matches!(
        release(&root, &wt, &not_a_repo),
        Err(Error::Git { .. })
    ));
    assert!(claimed.folder.is_dir());
}
