//! `cargo xtask stand-ins [--manifest-path app/src-tauri/Cargo.toml]`: builds the stand-in
//! programs `hylla_test_support` starts for tests in other crates, before those tests run, with
//! the very `cargo build` the first such test would run (`cargo_build_args` there).
//!
//! Such a test asks cargo for its stand-in, and cargo alone decides whether it is fresh. The
//! test build of a job does not make it: cargo builds a package's binaries only for that
//! package's own integration tests, with that run's features (`--all-features` in every hosted
//! job), and a Tauri crate is a workspace of its own. So without this step the first test that
//! needs a stand-in compiles its dependency tree inside its own time limit, which a cold build on
//! a small runner can pass. Here cargo builds them into the same folder with the same command and
//! environment, so that test's ask is a no-op: the stand-ins' own build folder,
//! `<target>/stand-ins` (`hylla_test_support::stand_ins_target_dir`).
//!
//! With no argument it builds them for the workspace's tests, inside the folder cargo builds the
//! workspace in. With the desktop app's manifest it builds them for that crate's tests, inside the
//! folder its tests build in: the `-tauri` sibling of a declared `CARGO_TARGET_DIR`, as
//! `ci-job tauri-suites` gives it, else the folder cargo picks for that manifest.
//!
//! A job that runs from a nextest archive never runs this: there the stand-ins come in the
//! archive and nothing is compiled (`hylla_config::test_programs_env`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use xtask::tauri_crates::sibling_target_dir;

/// The package that holds the stand-ins.
const MANIFEST: &str = "crates/hylla-test-support/Cargo.toml";

/// `hylla_test_support::STAND_INS`; a test holds the two equal.
const NAMES: [&str; 4] = [
    "scripted_enrichment_agent",
    "scripted_node_agent",
    "recording_lsp_server",
    "refusing_board_mcp",
];

/// The stand-ins' own build folder inside a test build's: `hylla_test_support::STAND_INS_DIR`.
const STAND_INS_DIR: &str = "stand-ins";

/// The keys the build of a stand-in does not inherit:
/// `hylla_test_support::STAND_IN_CARGO_DROPPED_ENV`.
const DROPPED_ENV: [&str; 3] = ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "LLVM_PROFILE_FILE"];

/// The desktop app's manifest: the one crate outside the workspace whose tests start a stand-in.
pub const APP_MANIFEST: &str = "app/src-tauri/Cargo.toml";

/// The step label a job gives the workspace's build of the stand-ins: the command line that runs
/// it by hand.
pub const WORKSPACE_LABEL: &str = "cargo xtask stand-ins";

/// The step label of the desktop app's build of the stand-ins, as [`WORKSPACE_LABEL`].
pub const APP_LABEL: &str = "cargo xtask stand-ins --manifest-path app/src-tauri/Cargo.toml";

const USAGE: &str = "usage: cargo xtask stand-ins [--manifest-path app/src-tauri/Cargo.toml]";

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args {
        [] => workspace(root),
        [flag, manifest] if flag == "--manifest-path" && manifest == APP_MANIFEST => app(root),
        _ => bail!("{USAGE}"),
    }
}

/// Builds the stand-ins for the workspace's tests.
pub fn workspace(root: &Path) -> Result<()> {
    build(root, "Cargo.toml", None, root)
}

/// Builds the stand-ins for the desktop app's tests, from its folder, where its tests run.
pub fn app(root: &Path) -> Result<()> {
    let declared = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|d| !d.is_empty())
        .map(|base| sibling_target_dir(base, "-tauri"));
    build(root, APP_MANIFEST, declared, &root.join("app/src-tauri"))
}

/// Builds each stand-in for the build folder the tests of `callers` build in, from `cwd`, the
/// folder those tests run in, so cargo reads the same config files they do.
fn build(root: &Path, callers: &str, declared: Option<PathBuf>, cwd: &Path) -> Result<()> {
    let target = target_directory(root, callers, declared.as_deref())?;
    let manifest = root.join(MANIFEST);
    for name in NAMES {
        let args = cargo_build_args(&manifest, name, &target);
        let mut cargo = Command::new("cargo");
        cargo.args(&args).current_dir(cwd);
        for key in DROPPED_ENV {
            cargo.env_remove(key);
        }
        let status = cargo
            .status()
            .with_context(|| format!("run cargo build for {name}"))?;
        ensure!(status.success(), "building the stand-in {name} failed");
    }
    Ok(())
}

/// The folder cargo builds `manifest`'s targets in, run from `root` as a job's test step runs,
/// with `declared` as its `CARGO_TARGET_DIR` when given.
fn target_directory(root: &Path, manifest: &str, declared: Option<&Path>) -> Result<PathBuf> {
    let mut cmd = Command::new("cargo");
    cmd.args([
        "metadata",
        "--locked",
        "--no-deps",
        "--format-version",
        "1",
        "--manifest-path",
        manifest,
    ])
    .current_dir(root);
    if let Some(dir) = declared {
        cmd.env("CARGO_TARGET_DIR", dir);
    }
    let out = cmd.output().context("run cargo metadata")?;
    ensure!(
        out.status.success(),
        "cargo metadata for {manifest} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&out.stdout).context("read cargo metadata")?;
    meta["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .with_context(|| format!("cargo metadata for {manifest} names no target directory"))
}

/// The arguments a test's ask of cargo for `name` has when its test program sits in
/// `<target_dir>/debug`, where cargo puts every test build's programs: a build in
/// `<target_dir>/stand-ins`.
fn cargo_build_args(manifest: &Path, name: &str, target_dir: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["build".into(), "--locked".into(), "--manifest-path".into()];
    args.push(manifest.into());
    args.extend(["--bin".into(), name.into(), "--target-dir".into()]);
    args.push(target_dir.join(STAND_INS_DIR).into());
    args.extend(["--profile".into(), "test".into()]);
    args
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{DROPPED_ENV, NAMES, STAND_INS_DIR, cargo_build_args};

    /// The build here is the build a test asks for: the same stand-ins, and for each the same
    /// arguments as `hylla_test_support` gives cargo for a test program in a test build's
    /// `debug` folder, in the same build folder of their own, without the same keys.
    #[test]
    fn the_stand_ins_and_their_build_are_the_ones_a_test_asks_for() {
        assert_eq!(NAMES, hylla_test_support::STAND_INS);
        assert_eq!(STAND_INS_DIR, hylla_test_support::STAND_INS_DIR);
        assert_eq!(DROPPED_ENV, hylla_test_support::STAND_IN_CARGO_DROPPED_ENV);
        let manifest = Path::new("/w/crates/hylla-test-support/Cargo.toml");
        let target = Path::new("/t");
        for name in NAMES {
            assert_eq!(
                cargo_build_args(manifest, name, target),
                hylla_test_support::cargo_build_args(manifest, name, target, "debug"),
                "{name}"
            );
            let args = cargo_build_args(manifest, name, target);
            let dir = args
                .iter()
                .position(|a| a == "--target-dir")
                .map(|i| &args[i + 1]);
            assert_eq!(
                dir.map(Path::new),
                Some(Path::new("/t/stand-ins")),
                "{name}"
            );
        }
    }
}
