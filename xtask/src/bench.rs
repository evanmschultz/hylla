//! `cargo xtask bench --declaration <file> --run-dir <dir>`: run a declared retrieval
//! benchmark through the `hylla-bench` binary, recording THIS workspace's commit as the
//! code under test.
//!
//! Shells out rather than linking the crate: xtask stays free of product dependencies, and
//! the run exercises the same binary a user would invoke.

use std::path::Path;

use anyhow::{Result, bail};

pub fn bench(workspace_root: &Path, args: &[String]) -> Result<()> {
    if args
        .iter()
        .any(|a| a == "--repo" || a.starts_with("--repo="))
    {
        bail!("`cargo xtask bench` records the workspace commit itself; do not pass --repo");
    }
    let root = workspace_root
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("workspace root is not UTF-8"))?;
    let mut cmd: Vec<&str> = vec![
        "run",
        "--locked",
        "-q",
        "-p",
        "hylla-bench",
        "--bin",
        "hylla-bench",
        "--",
        "--repo",
        root,
    ];
    cmd.extend(args.iter().map(String::as_str));
    crate::run("cargo", &cmd)
}
