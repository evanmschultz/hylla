//! `hylla-bench-search`: rank a benchmark's queries with Hylla's own vector search over
//! a corpus `hylla ingest` built, and time that search.
//!
//! Every setting a served `hylla_search` resolves — corpus location and width, the
//! embedding route, the exact/approximate declaration — comes from the SAME data root's
//! settings rows through the CLI's own cascade, and the call timed is the
//! `hylla_search::vector_search` the MCP vector mode calls. Query embedding happens
//! once, outside the timed region, so the latency measured is the index's alone; the
//! vectors are written out so an exact and an approximate run rank identical inputs.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use camino::Utf8PathBuf;
use clap::Parser;
use hylla_bench::search::{self, NodeHit, Pool};
use hylla_bench::{judgments, sha256_hex};
use hylla_cli::cmd::common::{self, HostEnv};
use hylla_config::VectorSearchDeclaration;
use hylla_model::{ArtifactRef, Scope, VectorSearchMode};
use hylla_storage::Storage;
use hylla_storage_sqlite::{SqliteStorage, VectorIndexDeclaration};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Parser)]
#[command(about = "Rank benchmark queries with Hylla vector search and time it")]
struct Args {
    /// The data root the corpus was ingested under; its settings rows also carry the
    /// search mode.
    #[arg(long)]
    data_dir: Utf8PathBuf,
    #[arg(long)]
    artifact_id: String,
    #[arg(long)]
    branch: String,
    /// Query set (`.jsonl` or `qid<TAB>text`).
    #[arg(long)]
    queries: PathBuf,
    /// Nodes requested per search; documents are pooled from these.
    #[arg(long)]
    k: NonZeroU32,
    /// Documents written per query to the run file.
    #[arg(long)]
    depth: usize,
    /// `file` or `max`.
    #[arg(long)]
    pool: Pool,
    /// Timed passes over the query set, after one untimed warm-up pass.
    #[arg(long)]
    repeats: NonZeroU32,
    /// Reuse query vectors a previous run wrote instead of embedding again.
    #[arg(long)]
    query_vectors: Option<PathBuf>,
    /// `hits.jsonl` of an exact run over the same corpus and vectors: report how many
    /// of its node neighbours this run found.
    #[arg(long)]
    exact_hits: Option<PathBuf>,
    /// `bench.template.json` from `hylla-bench-prep`: write a runnable declaration.
    #[arg(long)]
    template: Option<PathBuf>,
    /// Metrics for that declaration (`ndcg@10` ...).
    #[arg(long, num_args = 1..)]
    metrics: Vec<String>,
    /// Output directory to create; an existing one is refused.
    #[arg(long)]
    out: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct QueryVector {
    #[serde(rename = "_id")]
    id: String,
    embedding: Vec<f32>,
}

#[derive(Serialize, Deserialize)]
struct QueryHits {
    qid: String,
    hits: Vec<NodeHit>,
}

fn write_new(path: &Path, body: &[u8]) -> Result<()> {
    std::fs::write(path, body).with_context(|| format!("write {}", path.display()))
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    text.lines()
        .enumerate()
        .map(|(i, l)| {
            serde_json::from_str(l).with_context(|| format!("{}:{}", path.display(), i + 1))
        })
        .collect()
}

fn main() -> Result<()> {
    let args = Args::parse();
    // One thread: the search is timed, and a work-stealing pool adds scheduling noise
    // the index does not cause.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build tokio runtime")?
        .block_on(run(args))
}

async fn run(a: Args) -> Result<()> {
    if a.depth == 0 {
        bail!("--depth must be > 0");
    }
    if a.template.is_some() == a.metrics.is_empty() {
        bail!("--template and --metrics go together");
    }
    let settings_path = a.data_dir.join("settings.db");
    if !settings_path.as_std_path().is_file() {
        bail!("{settings_path} does not exist; ingest under this data root first");
    }
    // Only the root comes from outside the rows, so the report's row hash names every
    // declaration the run resolved.
    let env = HostEnv::with_data_dir(&a.data_dir);
    let cascade = common::build_cascade_with_settings(&env)
        .await
        .context("resolve the declared settings")?;
    let dirs = common::resolve_dirs(&env)
        .await
        .context("resolve data dirs")?;
    // Every stored row, in key order, so the report names exactly what was declared.
    let mut rows_text = String::new();
    for row in common::open_settings_db(&env)
        .await
        .context("open settings.db")?
        .setting_list(None)
        .await
        .context("list the settings rows")?
        .items
    {
        let _ = writeln!(rows_text, "{}\t{}", row.key, row.value); // String write
    }
    let dim = hylla_config::models::resolve_optional_embedding_dim(
        &cascade,
        hylla_ingest::EMBED_CONTENT_ALGO,
    )
    .context("resolve models.embed_content width")?
    .context("config declares no models.embed_content width")?;
    let declared = hylla_config::resolve_vector_search(&cascade).context("search.vector")?;
    let (mode, index) = match declared.mode {
        VectorSearchDeclaration::Exact => (VectorSearchMode::Exact, VectorIndexDeclaration::Exact),
        VectorSearchDeclaration::Approximate { candidates, index } => (
            VectorSearchMode::Approximate { candidates },
            VectorIndexDeclaration::Approximate(index),
        ),
    };
    let model: String = cascade
        .resolve_optional::<String>("models.embed_content.model")
        .context("models.embed_content.model")?
        .context("config declares no models.embed_content.model")?
        .value;

    let db = &dirs.corpus_db.path;
    if !db.as_std_path().is_file() {
        bail!("corpus {db} does not exist; ingest first");
    }
    let write_contention = hylla_storage_sqlite::WriteContention::from(
        hylla_settings::declared_lock_policy(&cascade).context("resolve corpus lock policy")?,
    );
    let storage = SqliteStorage::open_local(
        db.as_str(),
        hylla_model::GraphRole::Corpus,
        Some(write_contention),
    )
    .await
    .with_context(|| format!("open {db}"))?;
    storage
        .configure_embedding_dim(dim.value)
        .context("configure corpus width")?;
    storage
        .configure_vector_index(index)
        .context("configure the declared vector index")?;
    Storage::ensure_schema(&storage)
        .await
        .context("ensure schema")?;

    let q_path = &a.queries;
    let q_text =
        std::fs::read_to_string(q_path).with_context(|| format!("read {}", q_path.display()))?;
    let queries = judgments::parse_queries(q_path, &q_text)?;

    std::fs::create_dir(&a.out).with_context(|| format!("create {}", a.out.display()))?;

    let (vectors, vectors_path) = match &a.query_vectors {
        Some(p) => (read_jsonl::<QueryVector>(p)?, p.clone()),
        None => {
            let runtime = hylla_ingest::resolve_content_embedding_runtime(&cascade, &dim)
                .context("resolve the content-embedding route")?;
            let mut out = Vec::with_capacity(queries.len());
            for chunk in queries.chunks(64) {
                let texts: Vec<&str> = chunk.iter().map(|q| q.text.as_str()).collect();
                let embedded = runtime
                    .embedder()
                    .embed(&texts)
                    .await
                    .context("embed queries")?;
                if embedded.len() != chunk.len() {
                    bail!(
                        "embedder returned {} vectors for {}",
                        embedded.len(),
                        chunk.len()
                    );
                }
                out.extend(chunk.iter().zip(embedded).map(|(q, e)| QueryVector {
                    id: q.id.clone(),
                    embedding: e,
                }));
            }
            let p = a.out.join("query_vectors.jsonl");
            let mut body = String::new();
            for v in &out {
                let _ = writeln!(body, "{}", serde_json::to_string(v)?); // String write
            }
            write_new(&p, body.as_bytes())?;
            (out, p)
        }
    };
    // Leaked once for the process: the vectors outlive every search, and a 'static
    // borrow keeps the timed call free of per-call clones.
    let vectors: &'static [QueryVector] = Box::leak(vectors.into_boxed_slice());
    let by_id: HashMap<&str, &'static [f32]> = vectors
        .iter()
        .map(|v| (v.id.as_str(), v.embedding.as_slice()))
        .collect();
    let missing: Vec<&str> = queries
        .iter()
        .map(|q| q.id.as_str())
        .filter(|id| !by_id.contains_key(id))
        .collect();
    if !missing.is_empty() {
        bail!(
            "no vector for {} queries, first {:?}",
            missing.len(),
            missing[0]
        );
    }

    let artifact =
        ArtifactRef::new(a.artifact_id.as_str(), a.branch.as_str()).context("artifact ref")?;
    let scope = Scope::Artifact(artifact);
    let prefix = format!("{}@{}/", a.artifact_id, a.branch);

    let k = a.k;
    let search = |v: &'static [f32]| {
        let storage = &storage;
        let scope = &scope;
        async move { hylla_search::vector_search(storage, v, k, Some(scope), mode).await }
    };

    let mut hits: Vec<QueryHits> = Vec::with_capacity(queries.len());
    for q in &queries {
        let found = search(by_id[q.id.as_str()]).await?;
        hits.push(QueryHits {
            qid: q.id.clone(),
            hits: found
                .into_iter()
                .map(|h| NodeHit {
                    node_id: h.id.as_str().to_string(),
                    kind: h.kind.to_string(),
                    score: h.score,
                })
                .collect(),
        });
    }
    let mut samples: HashMap<String, Vec<f64>> = HashMap::new();
    let mut all = Vec::new();
    for _ in 0..a.repeats.get() {
        for q in &queries {
            let v = by_id[q.id.as_str()];
            let t = Instant::now();
            let found = search(v).await?;
            let us = t.elapsed().as_secs_f64() * 1e6;
            std::hint::black_box(found);
            samples.entry(q.id.clone()).or_default().push(us);
            all.push(us);
        }
    }

    let mut trec = String::new();
    let mut hits_body = String::new();
    let mut short = 0usize;
    let tag = match mode {
        VectorSearchMode::Exact => "hylla-vector-exact".to_string(),
        VectorSearchMode::Approximate { candidates } => format!("hylla-vector-ann{candidates}"),
    };
    for qh in &hits {
        let docs = search::pool_docs(&qh.hits, &prefix, a.pool, a.depth);
        // Hits that map to no document mean the pooling rule does not fit this corpus;
        // scoring the empty run would publish zeros as a measurement.
        if docs.is_empty() && !qh.hits.is_empty() {
            bail!(
                "query {}: {} hits pooled to no document under {:?} (first hit {})",
                qh.qid,
                qh.hits.len(),
                a.pool,
                qh.hits[0].node_id
            );
        }
        if docs.len() < a.depth {
            short += 1;
        }
        for (i, (doc, score)) in docs.iter().enumerate() {
            let _ = writeln!(trec, "{} Q0 {doc} {} {score} {tag}", qh.qid, i + 1); // String write
        }
        let _ = writeln!(hits_body, "{}", serde_json::to_string(qh)?); // String write
    }
    let run_path = a.out.join("run.trec");
    write_new(&run_path, trec.as_bytes())?;
    write_new(&a.out.join("hits.jsonl"), hits_body.as_bytes())?;
    write_new(
        &a.out.join("samples_us.json"),
        &serde_json::to_vec(&samples)?,
    )?;

    let ann_overlap = match &a.exact_hits {
        None => None,
        Some(p) => {
            let exact: HashMap<String, Vec<NodeHit>> = read_jsonl::<QueryHits>(p)?
                .into_iter()
                .map(|q| (q.qid, q.hits))
                .collect();
            let mut sum = 0.0;
            for qh in &hits {
                let e = exact
                    .get(&qh.qid)
                    .with_context(|| format!("exact hits lack query {}", qh.qid))?;
                sum += search::overlap(&qh.hits, e);
            }
            Some(sum / hits.len() as f64)
        }
    };

    let file_bytes = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    let wal = PathBuf::from(format!("{db}-wal"));
    let report = json!({
        "settings": { "data_dir": a.data_dir.as_str(), "rows_sha256": sha256_hex(rows_text.as_bytes()) },
        "corpus_db": { "path": db.as_str(), "bytes": file_bytes(db.as_std_path()), "wal_bytes": file_bytes(&wal) },
        "artifact": { "artifact_id": a.artifact_id, "branch": a.branch },
        "embedding_model": model,
        "embedding_dimension": dim.value.get(),
        "mode": tag,
        "mode_declared_by": declared.declared_by.map(|p| p.to_string()),
        "k": a.k.get(),
        "depth": a.depth,
        "pool": format!("{:?}", a.pool),
        "queries": queries.len(),
        "queries_with_fewer_than_depth_docs": short,
        "query_vectors": { "path": vectors_path, "sha256": sha256_hex(&std::fs::read(&vectors_path)?) },
        "repeats": a.repeats.get(),
        "latency": search::summarize(&all),
        "ann_overlap_at_k_vs_exact": ann_overlap,
        "run_sha256": sha256_hex(trec.as_bytes()),
    });
    write_new(
        &a.out.join("search.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;

    if let Some(template) = &a.template {
        let base = template
            .parent()
            .context("template has no parent directory")?
            .canonicalize()?;
        let mut t: Value = serde_json::from_slice(&std::fs::read(template)?)?;
        let abs = |v: &Value| -> Result<Value> {
            let rel = v.as_str().context("template path is not a string")?;
            Ok(base.join(rel).to_string_lossy().into_owned().into())
        };
        t["corpus"]["root"] = abs(&t["corpus"]["root"])?;
        t["queries"] = abs(&t["queries"])?;
        t["qrels"] = abs(&t["qrels"])?;
        t["retriever"] = json!({
            "kind": "trec-run",
            "run": run_path.canonicalize()?,
            "run_sha256": sha256_hex(trec.as_bytes()),
        });
        t["depth"] = a.depth.into();
        t["metrics"] = a.metrics.clone().into();
        t["models"] = json!([{ "role": "embedding", "id": model }]);
        t["embedding_dimension"] = dim.value.get().into();
        t["name"] = format!(
            "{}/{tag}/pool-{:?}",
            t["name"].as_str().unwrap_or(""),
            a.pool
        )
        .to_lowercase()
        .into();
        write_new(&a.out.join("bench.json"), &serde_json::to_vec_pretty(&t)?)?;
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
