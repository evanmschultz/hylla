//! `hylla-bench-prep`: convert a downloaded public retrieval set into the harness layout.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use hylla_bench::prep;

#[derive(Clone, Copy, ValueEnum)]
enum SourceKind {
    /// BEIR layout: corpus.jsonl, queries.jsonl, `qrels/<split>.tsv`.
    Beir,
    /// Hugging Face dataset-viewer `/rows` pages (CoIR/MTEB columns).
    HfRows,
}

#[derive(Parser)]
#[command(about = "Convert a public retrieval set into the benchmark harness layout")]
struct Args {
    #[arg(long, value_enum)]
    source: SourceKind,
    /// Benchmark name recorded in the declaration template.
    #[arg(long)]
    name: String,
    /// Output directory to create; an existing one is refused.
    #[arg(long)]
    out: PathBuf,
    /// BEIR: the dataset directory.
    #[arg(long)]
    beir_dir: Option<PathBuf>,
    /// BEIR: the qrels split to judge with.
    #[arg(long)]
    split: Option<String>,
    /// hf-rows: every corpus page.
    #[arg(long, num_args = 1..)]
    corpus_pages: Vec<PathBuf>,
    /// hf-rows: every queries page.
    #[arg(long, num_args = 1..)]
    query_pages: Vec<PathBuf>,
    /// hf-rows: every qrels page of the evaluated split.
    #[arg(long, num_args = 1..)]
    qrels_pages: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let src = match a.source {
        SourceKind::Beir => {
            let (Some(dir), Some(split)) = (&a.beir_dir, &a.split) else {
                bail!("--source beir needs --beir-dir and --split");
            };
            if !(a.corpus_pages.is_empty() && a.query_pages.is_empty() && a.qrels_pages.is_empty())
            {
                bail!("--source beir reads no --*-pages; they would be ignored");
            }
            prep::read_beir(dir, split).context("read BEIR source")?
        }
        SourceKind::HfRows => {
            if a.beir_dir.is_some() || a.split.is_some() {
                bail!("--source hf-rows reads no --beir-dir/--split; they would be ignored");
            }
            if a.corpus_pages.is_empty() || a.query_pages.is_empty() || a.qrels_pages.is_empty() {
                bail!("--source hf-rows needs --corpus-pages, --query-pages and --qrels-pages");
            }
            prep::read_hf_source(&a.corpus_pages, &a.query_pages, &a.qrels_pages)
                .context("read dataset-viewer pages")?
        }
    };
    let p = prep::write_prepared(&src, &a.name, &a.out).context("write prepared set")?;
    println!(
        "docs\t{}\nqueries\t{}\njudgments\t{}\ntemplate\t{}",
        p.docs,
        p.queries,
        p.judgments,
        p.template.display()
    );
    Ok(())
}
