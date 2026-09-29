//! `hylla-bench-sweep`: rank a `hylla-fusion` benchmark under every point of a
//! declared weight grid, over one ingest, into a fresh directory.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;

#[derive(Parser)]
#[command(about = "Sweep hylla-fusion weights over a declared benchmark")]
struct Args {
    /// A `hylla-fusion` benchmark declaration; its weights are the `declared` point.
    #[arg(long)]
    declaration: PathBuf,
    /// Weight grid (JSON): a list of values per weight.
    #[arg(long)]
    grid: PathBuf,
    /// The declared metric the best point maximises (`ndcg@10` ...).
    #[arg(long)]
    select: String,
    /// Output directory to create; an existing one is refused, never overwritten.
    #[arg(long)]
    out: PathBuf,
    /// Git tree whose commit is recorded as the code under test.
    #[arg(long)]
    repo: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let record = hylla_bench::sweep(
        &args.declaration,
        &args.grid,
        &args.select,
        &args.out,
        &args.repo,
    )
    .with_context(|| format!("sweep {}", args.declaration.display()))?;
    let show = |label: &str, p: &hylla_bench::sweep::PointResult| {
        println!(
            "{label}\t{:?}\t{}\t{:.6}",
            p.weights, record.select, p.mean[&record.select]
        );
    };
    println!(
        "points: {} (skipped {} that weigh nothing)",
        record.points.len(),
        record.skipped_zero_weight
    );
    show("declared", &record.declared);
    show("best", &record.best);
    for fold in &record.folds {
        println!(
            "fold\tchosen {:?}\theld-out {:.6}\tdeclared held-out {:.6}",
            fold.chosen, fold.held_out_mean, fold.declared_held_out_mean
        );
    }
    if record.git.dirty {
        eprintln!(
            "warning: {} has uncommitted changes; commit {} alone does not reproduce this sweep",
            args.repo.display(),
            record.git.commit
        );
    }
    Ok(())
}
