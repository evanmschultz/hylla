//! Explicit preparation keeps large fixture construction outside consumer timeouts.
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};

pub const PREPARE_SECONDS: u64 = 1200;

pub fn cli(root: &Path, args: &[String]) -> Result<()> {
    let Some(separator) = args.iter().position(|arg| arg == "--") else {
        bail!(
            "usage: cargo xtask board-prepared --scales base,tenfold --prepare-seconds 1200 -- cargo nextest run --locked -p hylla-work -p hylla-mcp --all-features"
        );
    };
    ensure!(
        separator == 4 && args[0] == "--scales" && args[2] == "--prepare-seconds",
        "expected --scales <base,tenfold> --prepare-seconds <positive integer> -- <command>"
    );
    let seconds: u64 = args[3]
        .parse()
        .context("finite preparation deadline seconds")?;
    ensure!(seconds > 0, "preparation deadline must be positive");
    let command = &args[separator + 1..];
    ensure!(!command.is_empty(), "missing consumer command");
    let mut consumer = Command::new(&command[0]);
    consumer.args(&command[1..]).current_dir(root);
    run(root, &args[1], seconds, &mut consumer)
}

pub fn required(program: &str, args: &[&str]) -> bool {
    let packages: Vec<&str> = args
        .windows(2)
        .filter(|pair| pair[0] == "-p" || pair[0] == "--package")
        .map(|pair| pair[1])
        .collect();
    if !packages.is_empty()
        && !packages
            .iter()
            .any(|name| matches!(*name, "hylla-work" | "hylla-mcp"))
    {
        return false;
    }
    program == "cargo"
        && !args.contains(&"--no-run")
        && !args.contains(&"--manifest-path")
        && ((args.first() == Some(&"nextest") && args.get(1) == Some(&"run"))
            || args.first() == Some(&"llvm-cov") && !args.contains(&"report"))
}

pub fn run(root: &Path, scales: &str, seconds: u64, consumer: &mut Command) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    ensure!(
        scales
            .split(',')
            .all(|scale| matches!(scale, "base" | "tenfold") && seen.insert(scale)),
        "scales must be a nonempty unique list of base,tenfold"
    );
    let total = Instant::now();
    let owner = tempfile::tempdir().context("run-owned board seed root")?;
    let preparation = Command::new("cargo")
        .args([
            "run",
            "--locked",
            "-p",
            "hylla-work",
            "--example",
            "board-prepare",
            "--",
        ])
        .arg(owner.path())
        .arg(scales)
        .arg(seconds.to_string())
        .current_dir(root)
        .status()
        .context("run board preparation")?;
    eprintln!(
        "BOARD_RUN preparation={:?} declared_preparation_seconds={seconds} cooperative=true",
        total.elapsed()
    );
    ensure!(
        preparation.success(),
        "board preparation failed: {preparation}; consumers not started"
    );
    // Compilation and process startup are included in the declared preparation bound.
    ensure!(
        total.elapsed().as_secs_f64() < seconds as f64,
        "board preparation exceeded {seconds}s; consumers not started"
    );
    use sha2::Digest;
    let hashes = || -> Result<Vec<Vec<u8>>> {
        scales
            .split(',')
            .map(|scale| {
                let bytes = std::fs::read(owner.path().join(scale).join("work.db"))
                    .context("read run-owned seed for integrity check")?;
                Ok(sha2::Sha256::digest(bytes).to_vec())
            })
            .collect()
    };
    let before = hashes()?;
    let consumers = Instant::now();
    let status = consumer
        .env("HYLLA_PREPARED_BOARD_RUN", owner.path())
        .status()
        .context("run prepared board consumers")?;
    eprintln!(
        "BOARD_RUN consumers={:?} total={:?} status={status}",
        consumers.elapsed(),
        total.elapsed()
    );
    // status() joins the consumer runner before ownership can remove its seeds.
    ensure!(hashes()? == before, "consumer run changed a prepared seed");
    ensure!(
        status.success(),
        "prepared board consumers failed: {status}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_runs_prepare_but_builds_and_native_manifests_do_not() {
        assert!(required("cargo", &["nextest", "run", "--workspace"]));
        assert!(required("cargo", &["llvm-cov", "--no-report", "nextest"]));
        assert!(!required("cargo", &["nextest", "run", "--no-run"]));
        assert!(!required(
            "cargo",
            &[
                "nextest",
                "run",
                "--manifest-path",
                "app/src-tauri/Cargo.toml"
            ]
        ));
        assert!(!required("cargo", &["llvm-cov", "report"]));
    }
}
