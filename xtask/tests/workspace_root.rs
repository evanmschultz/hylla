//! The gate's root comes from the tree the binary is RUN in, asserted through the REAL binary.
//!
//! The unit tests reach the walk directly and stay green when the production entry point goes
//! back to a compile-time constant, so only spawning `xtask` with a chosen cwd can see the wiring.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NO_ROOT: &str = "no workspace root at or above";

fn xtask(cwd: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("doc-foundation")
        .current_dir(cwd)
        .output()
        .expect("spawning the built xtask binary")
}

/// `current_dir` resolves symlinks, so the child names its cwd differently from `TempDir::path`
/// on macOS unless both sides are canonical.
fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().canonicalize().unwrap();
    (d, p)
}

#[test]
fn a_cwd_outside_any_workspace_fails_loud_naming_it() {
    let (_d, dir) = canonical_tempdir();
    let out = xtask(&dir);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "the gate ran somewhere else: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(err.contains(NO_ROOT), "{err}");
    assert!(err.contains(&dir.display().to_string()), "{err}");
}

/// The control on the refusal above: the same binary and subcommand, run from inside the
/// workspace, must not raise it.
#[test]
fn a_cwd_inside_the_workspace_resolves_the_root() {
    let package = std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package");
    let src = Path::new(&package).join("src");
    let out = xtask(&src);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains(NO_ROOT), "{err}");
}
