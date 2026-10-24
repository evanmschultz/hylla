//! `cargo fmt` reports a clean tree when rustfmt never ran, so the version is read before any
//! formatting verdict is believed.
//!
//! Measured on macOS with Homebrew's rust ahead of rustup: `rustfmt` dies on a dyld load error
//! before it writes a byte, `cargo fmt --version` exits 0 printing nothing, and
//! `cargo fmt --all -- --check` exits 0 printing nothing. Exit status alone cannot tell a clean
//! tree from a tool that never ran, and a tier that launders the second as the first is worse than
//! one nobody runs.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// What a live rustfmt's `--version` stdout begins with.
const VERSION_PREFIX: &str = "rustfmt ";

/// The version line, or why it proves nothing. Pure, so the refusal is testable against the
/// measured shape rather than only against a host that happens to be broken.
fn proof(ok: bool, stdout: &str) -> Result<String, String> {
    let line = stdout.trim();
    match (ok, line.starts_with(VERSION_PREFIX)) {
        (true, true) => Ok(line.to_owned()),
        (false, _) => Err(format!("it exited non-zero (stdout: {})", quoted(line))),
        (true, false) => Err(format!(
            "it exited 0 but printed no rustfmt version (stdout: {})",
            quoted(line)
        )),
    }
}

fn quoted(s: &str) -> String {
    if s.is_empty() {
        "empty".to_owned()
    } else {
        format!("`{s}`")
    }
}

/// The first `name` on PATH, for an error that names the binary actually being run.
fn first_on_path(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| crate::ci_job::is_executable(p))
        .map(|p| p.display().to_string())
}

/// The rustfmt `cargo fmt` will use, proven live by its own version line.
///
/// Probed THROUGH `cargo fmt` rather than `rustfmt` directly: cargo-fmt resolves the binary
/// itself, so any other lens can report on one the formatting step never runs.
pub fn proven_rustfmt(root: &Path) -> Result<String> {
    let out = Command::new("cargo")
        .args(["fmt", "--version"])
        .current_dir(root)
        .output()
        .context("failed to spawn `cargo fmt --version`")?;
    match proof(out.status.success(), &String::from_utf8_lossy(&out.stdout)) {
        Ok(v) => Ok(v),
        Err(why) => {
            let named = |n: &str| first_on_path(n).unwrap_or_else(|| format!("no {n} on PATH"));
            bail!(
                "rustfmt never ran: `cargo fmt --version` proves nothing because {why}.\n  \
                 A formatting verdict taken here would be unproven, not clean.\n  \
                 first rustfmt on PATH: {}\n  \
                 first cargo on PATH:   {}\n  \
                 A Homebrew rust ahead of rustup ships a rustfmt that dies on load. Put rustup's \
                 bin dir first on PATH, or `rustup component add rustfmt`.",
                named("rustfmt"),
                named("cargo"),
            )
        }
    }
}

/// `cargo fmt --all -- --check`, behind the proof.
pub fn check(root: &Path) -> Result<()> {
    run(root, &["fmt", "--all", "--", "--check"])
}

/// `cargo fmt --manifest-path <manifest> -- --check`, behind the proof: `--all` stops at the
/// workspace, so a workspace-excluded crate is checked by naming it.
pub fn check_manifest(root: &Path, manifest: &str) -> Result<()> {
    run(root, &["fmt", "--manifest-path", manifest, "--", "--check"])
}

/// `cargo fmt --all`, behind the same proof: a dead rustfmt rewrites nothing and still exits 0.
pub fn format(root: &Path) -> Result<()> {
    run(root, &["fmt", "--all"])
}

fn run(root: &Path, args: &[&str]) -> Result<()> {
    println!("  {}", proven_rustfmt(root)?);
    let status = Command::new("cargo")
        .args(args)
        .current_dir(root)
        .status()
        .with_context(|| format!("failed to spawn `cargo {}`", args.join(" ")))?;
    if !status.success() {
        bail!("`cargo {}` exited with {status}", args.join(" "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: &str = "rustfmt 1.9.0-stable (48a229ceae 2026-09-01)";

    #[test]
    fn a_version_line_is_the_only_proof_rustfmt_ran() {
        assert_eq!(proof(true, LIVE).unwrap(), LIVE);
        assert_eq!(proof(true, &format!("{LIVE}\n")).unwrap(), LIVE);
    }

    /// The measured Homebrew shape: exit 0, nothing on stdout. Exit status alone calls this clean.
    #[test]
    fn exit_zero_with_no_version_is_refused_and_says_it_printed_nothing() {
        let e = proof(true, "").unwrap_err();
        assert!(e.contains("exited 0"), "{e}");
        assert!(e.contains("empty"), "{e}");
        assert!(proof(true, "   \n").is_err());
    }

    #[test]
    fn another_tools_version_is_not_rustfmts() {
        for s in ["cargo-fmt 1.0.0", "clippy 0.1.99", "1.9.0-stable"] {
            assert!(proof(true, s).is_err(), "{s}");
        }
    }

    #[test]
    fn a_non_zero_exit_is_refused_even_when_it_printed_a_version() {
        assert!(proof(false, LIVE).unwrap_err().contains("non-zero"));
        assert!(proof(false, "").is_err());
    }

    /// The live host's own toolchain, so the refusal is exercised end to end rather than only
    /// against strings. Red here means this host cannot prove a formatting verdict.
    #[test]
    fn the_running_host_proves_its_rustfmt() {
        let v = proven_rustfmt(&crate::workspace_root().unwrap()).unwrap();
        assert!(v.starts_with(VERSION_PREFIX), "{v}");
    }
}
