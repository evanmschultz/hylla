//! The Tauri crates outside the workspace, named once for the ci-jobs and the heavy queue.

use std::ffi::OsString;
use std::path::PathBuf;

pub const DESKTOP_MANIFEST: &str = "app/src-tauri/Cargo.toml";
pub const NIGHTLY_ONLY: &str = "App tests run only in the nightly on GitHub.";

/// The crates the Tauri suites build, each with the `CARGO_TARGET_DIR` suffix that keeps it off
/// the workspace's artifacts. Both are excluded from the workspace, so every `--workspace` tool
/// is blind to them and whatever reaches them has to name them here.
pub const TAURI_MANIFESTS: &[(&str, &str)] = &[
    ("mobile/src-tauri/Cargo.toml", "-mobile"),
    (DESKTOP_MANIFEST, "-tauri"),
];

/// The Tauri crate's build folder beside the declared `CARGO_TARGET_DIR` `base`.
pub fn sibling_target_dir(mut base: OsString, suffix: &str) -> PathBuf {
    base.push(suffix);
    PathBuf::from(base)
}
