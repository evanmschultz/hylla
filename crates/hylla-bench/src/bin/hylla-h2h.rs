//! `hylla-h2h`: graphify vs Hylla over one checked-in question key, into a fresh run
//! directory holding the manifest, every raw answer, per-query scores and the table.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;
use hylla_bench::headtohead::exec::{H2hConfig, run};

#[derive(Parser)]
#[command(about = "Head-to-head: graphify query vs Hylla search, scored against a file key")]
struct Args {
    /// Run name, recorded in the manifest.
    #[arg(long)]
    name: String,
    /// Query set, `qid<TAB>text` per line.
    #[arg(long)]
    queries: PathBuf,
    /// TREC qrels judging repo-relative files.
    #[arg(long)]
    qrels: PathBuf,
    /// Git repository holding the graph's `built_at_commit`.
    #[arg(long)]
    repo: PathBuf,
    /// graphify `graph.json`; its `built_at_commit` pins the tree both systems see.
    #[arg(long)]
    graph: PathBuf,
    #[arg(long)]
    graphify_bin: PathBuf,
    /// graphify's `--budget` (tokens); it truncates the node list past this.
    #[arg(long)]
    graphify_budget: u32,
    /// Retrieval depth, in files after projection.
    #[arg(long)]
    depth: usize,
    /// Comma-separated metrics, e.g. `recall@5,mrr@10,ndcg@10`.
    #[arg(long, value_delimiter = ',')]
    metrics: Vec<String>,
    /// Run directory to create; an existing one is refused.
    #[arg(long)]
    run_dir: PathBuf,
    /// Fresh scratch directory for the extracted tree and Hylla's data dir.
    #[arg(long)]
    work_dir: PathBuf,
    /// Bound on every subprocess step except ingest, in seconds.
    #[arg(long)]
    step_timeout_secs: u64,
    /// Bound on the Hylla ingest, in seconds.
    #[arg(long)]
    ingest_timeout_secs: u64,
    /// `hylla` binary; absent means the Hylla arms are recorded as not run.
    #[arg(long)]
    hylla_bin: Option<PathBuf>,
    /// JSON object of settings rows, key to row, declaring `models.embed_content` and its
    /// `providers.<name>` route.
    #[arg(long)]
    hylla_embed_rows: Option<PathBuf>,
    /// Artifact id the tree is ingested under.
    #[arg(long)]
    artifact_id: String,
    /// Artifact type the Hylla ingest declares.
    #[arg(long = "hylla-type")]
    hylla_type: String,
    /// Prompt set the Hylla ingest declares.
    #[arg(long)]
    hylla_prompt_profile: String,
    /// Patterns the Hylla ingest leaves out; repeat for more.
    #[arg(long)]
    hylla_ignore: Vec<String>,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let config = H2hConfig {
        name: a.name,
        queries: a.queries,
        qrels: a.qrels,
        repo: a.repo,
        graph: a.graph,
        graphify_bin: a.graphify_bin,
        graphify_budget: a.graphify_budget,
        depth: a.depth,
        metrics: a.metrics,
        run_dir: a.run_dir,
        work_dir: a.work_dir,
        step_timeout: Duration::from_secs(a.step_timeout_secs),
        ingest_timeout: Duration::from_secs(a.ingest_timeout_secs),
        hylla_bin: a.hylla_bin,
        hylla_embed_rows: a.hylla_embed_rows,
        artifact_id: a.artifact_id,
        hylla_type: a.hylla_type,
        hylla_prompt_profile: a.hylla_prompt_profile,
        hylla_ignore: a.hylla_ignore,
    };
    let outcome = run(&config).context("head-to-head")?;
    println!("run: {}\n\n{}", outcome.run_dir.display(), outcome.table);
    if !outcome.blocked.is_empty() {
        let names: Vec<&str> = outcome.blocked.iter().map(|(n, _)| n.as_str()).collect();
        bail!(
            "{} arm(s) BLOCKED ({}); the table above is incomplete",
            names.len(),
            names.join(", ")
        );
    }
    Ok(())
}
