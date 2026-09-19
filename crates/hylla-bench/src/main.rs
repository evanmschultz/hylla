//! `hylla-bench`: run one declared retrieval benchmark into a fresh run directory.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;

#[derive(Parser)]
#[command(about = "Run a declared retrieval benchmark and record method + data")]
struct Args {
    /// Benchmark declaration (JSON): corpus + hashes, queries, qrels, retriever, metrics.
    #[arg(long)]
    declaration: PathBuf,
    /// Run directory to create; an existing directory is refused, never overwritten.
    #[arg(long)]
    run_dir: PathBuf,
    /// Git tree whose commit is recorded as the code under test.
    #[arg(long)]
    repo: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let record = hylla_bench::run(&args.declaration, &args.run_dir, &args.repo)
        .with_context(|| format!("benchmark {}", args.declaration.display()))?;
    println!("run: {}", record.run_dir.display());
    for (metric, value) in &record.metrics.mean {
        println!("{metric}\t{value:.6}");
    }
    if record.manifest.git.dirty {
        eprintln!(
            "warning: {} has uncommitted changes; commit {} alone does not reproduce this run",
            args.repo.display(),
            record.manifest.git.commit
        );
    }
    Ok(())
}
