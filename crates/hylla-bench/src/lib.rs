//! Retrieval benchmark harness.
//!
//! A run takes a DECLARATION — corpus files with their expected SHA-256, a query set, TREC
//! qrels, a retriever kind, a retrieval depth, the metrics to compute, and the model ids and
//! embedding dimension in play — and writes a run directory holding everything a reader
//! needs to reproduce or dispute the published numbers: `manifest.json` (inputs, hashes,
//! hardware, git commit), `run.trec` (the raw ranked lists), `metrics.json` (per query and
//! mean). Every input is validated before anything is written; a refused run leaves no
//! directory behind.
//!
//! The `hylla-fusion` retriever plus `tests/fixtures/golden` is the golden-query harness
//! DL-374 item 4 requires before fusion weights may be called tuned: a real code fixture
//! through Hylla's real ingest, judged queries, and [`sweep()`] to measure every weight
//! setting of a declared grid against them.

mod declaration;
pub mod fusion;
pub mod headtohead;
pub mod judgments;
mod metrics;
pub mod prep;
mod provenance;
mod retriever;
pub mod search;
pub mod sweep;

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::declaration::{Declaration, check_corpus_path, resolve};
use crate::judgments::{Qrels, Query};
use crate::retriever::{Hit, Retriever};

pub use crate::sweep::sweep;

pub const MANIFEST_FILE: &str = "manifest.json";
pub const RUN_FILE: &str = "run.trec";
pub const METRICS_FILE: &str = "metrics.json";

#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    #[error("read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("declaration {path} is invalid: {source}")]
    Declaration {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("declaration names no corpus files")]
    EmptyCorpus,
    #[error("corpus path {0:?} must be relative and stay under the corpus root")]
    CorpusPathEscapes(String),
    #[error("id {0:?} contains whitespace, which the TREC run and qrels formats cannot carry")]
    TrecUnsafeId(String),
    #[error("corpus file {0:?} is declared twice")]
    DuplicateCorpusFile(String),
    #[error("corpus file {path} hash mismatch: declared {declared}, actual {actual}")]
    CorpusHashMismatch {
        path: PathBuf,
        declared: String,
        actual: String,
    },
    #[error("declared depth must be > 0")]
    ZeroDepth,
    #[error("declaration names no metrics")]
    NoMetrics,
    #[error("unknown metric {0:?}; expected ndcg@k, recall@k or mrr@k with k > 0")]
    UnknownMetric(String),
    #[error(
        "metric {metric} cutoff {cutoff} exceeds declared depth {depth}; the run would \
         silently cap it"
    )]
    CutoffBeyondDepth {
        metric: String,
        cutoff: usize,
        depth: usize,
    },
    #[error("unknown retriever kind {0:?}; available: grep, trec-run, hylla-fusion")]
    UnknownRetriever(String),
    #[error("retriever kind hylla-fusion requires a `fusion` block")]
    FusionRequired,
    #[error("retriever kind {0:?} runs no fusion; `fusion` would be ignored")]
    FusionNotAllowed(String),
    #[error("hylla-fusion retriever: {reason}")]
    Fusion { reason: String },
    #[error("weight sweep: {reason}")]
    Sweep { reason: String },
    #[error("retriever kind trec-run requires both `run` and `run_sha256`")]
    RunFileRequired,
    #[error("retriever kind {0:?} reads no run file; `run`/`run_sha256` would be ignored")]
    RunFileNotAllowed(String),
    #[error("run file {path} hash mismatch: declared {declared}, actual {actual}")]
    RunHashMismatch {
        path: PathBuf,
        declared: String,
        actual: String,
    },
    #[error("run {path}:{line}: {reason}")]
    MalformedRun {
        path: PathBuf,
        line: usize,
        reason: String,
    },
    #[error("source {path}:{line}: {reason}")]
    MalformedSource {
        path: PathBuf,
        line: usize,
        reason: String,
    },
    #[error("document id {0:?} is not one flat ASCII file name ([A-Za-z0-9._-]+)")]
    UnsafeDocId(String),
    #[error("document id {0:?} collides with another id on a case-insensitive filesystem")]
    DocIdCollision(String),
    #[error("source qrels judge query {0:?}, which the source query set lacks")]
    SourceUnknownQuery(String),
    #[error("source qrels for {qid:?} judge document {doc:?}, which the source corpus lacks")]
    SourceUnknownDoc { qid: String, doc: String },
    #[error("run ranks query {0:?}, which the query set does not declare")]
    RunUnknownQuery(String),
    #[error("run for {qid:?} ranks document {doc:?}, which the corpus does not declare")]
    RunUnknownDoc { qid: String, doc: String },
    #[error("queries {path}:{line}: {reason}")]
    MalformedQueries {
        path: PathBuf,
        line: usize,
        reason: String,
    },
    #[error("qrels {path}:{line}: {reason}")]
    MalformedQrels {
        path: PathBuf,
        line: usize,
        reason: String,
    },
    #[error("qrels judge query {0:?}, which the query set does not declare")]
    QrelsUnknownQuery(String),
    #[error("qrels for {qid:?} judge document {doc:?}, which the corpus does not declare")]
    QrelsUnknownDoc { qid: String, doc: String },
    #[error("query {0:?} has no relevant judgment, so its metrics are undefined")]
    QueryWithoutRelevant(String),
    #[error("run directory {0} already exists; a run never overwrites another")]
    RunDirExists(PathBuf),
    #[error("{what} provenance: {reason}")]
    Provenance { what: String, reason: String },
    #[error("write {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileHash {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorpusRecord {
    pub root: PathBuf,
    pub files: Vec<FileHash>,
}

/// An input file as consumed: resolved path plus the SHA-256 of the bytes actually read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputRecord {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelId {
    pub role: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrieverDecl {
    pub kind: String,
    /// The ranked list a `trec-run` retriever scores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_sha256: Option<String>,
    /// The weights and graph walk a `hylla-fusion` retriever runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fusion: Option<fusion::FusionDecl>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hardware {
    /// The OS command or file the other fields were read from.
    pub source: String,
    pub cpu_model: String,
    pub logical_cores: u64,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRecord {
    pub source: String,
    pub commit: String,
    /// Uncommitted changes mean the commit alone does not reproduce the code that ran.
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub started_at: String,
    pub declaration: InputRecord,
    pub corpus: CorpusRecord,
    pub queries: InputRecord,
    pub qrels: InputRecord,
    pub retriever: RetrieverDecl,
    pub depth: usize,
    pub metrics: Vec<String>,
    pub models: Vec<ModelId>,
    pub embedding_dimension: Option<u32>,
    pub hardware: Hardware,
    pub git: GitRecord,
    /// What the `hylla-fusion` retriever ingested and how each query ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fusion: Option<fusion::FusionReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsReport {
    pub query_count: usize,
    /// Arithmetic mean over every declared query.
    pub mean: BTreeMap<String, f64>,
    pub per_query: BTreeMap<String, BTreeMap<String, f64>>,
}

#[derive(Debug, Clone)]
pub struct RunRecord {
    pub run_dir: PathBuf,
    pub manifest: Manifest,
    pub metrics: MetricsReport,
}

fn read(path: &Path) -> Result<Vec<u8>, BenchError> {
    std::fs::read(path).map_err(|source| BenchError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn read_text(path: &Path) -> Result<String, BenchError> {
    String::from_utf8(read(path)?).map_err(|e| BenchError::Io {
        path: path.to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}"); // writing to a String cannot fail
            s
        })
}

/// Runs the declared benchmark and writes its run directory. `repo` is the tree whose
/// commit is recorded as the code under test.
pub fn run(declaration: &Path, run_dir: &Path, repo: &Path) -> Result<RunRecord, BenchError> {
    let (loaded, retriever) = load(declaration)?;
    // Before the retriever runs: an ingest is too expensive to throw away on a name clash.
    if run_dir.exists() {
        return Err(BenchError::RunDirExists(run_dir.to_path_buf()));
    }
    let (retriever, fusion) = retriever.prepare(&loaded.queries, &loaded.docs, loaded.depth)?;
    let provenance = Provenance::now(repo)?;
    let (trec, report) = score(&loaded, &loaded.retriever_decl.kind, |q| {
        retriever.retrieve(q, &loaded.docs, loaded.depth)
    });
    let manifest = loaded.manifest(loaded.retriever_decl.clone(), fusion, provenance);
    write_run_dir(run_dir, &manifest, &trec, &report)?;
    Ok(RunRecord {
        run_dir: run_dir.to_path_buf(),
        manifest,
        metrics: report,
    })
}

/// A declaration with every input read, hashed and cross-checked: everything a run
/// consumes, validated before anything is written.
pub(crate) struct Loaded {
    pub name: String,
    pub declaration: InputRecord,
    pub corpus_root: PathBuf,
    pub files: Vec<FileHash>,
    pub docs: BTreeMap<String, Vec<u8>>,
    pub queries: Vec<Query>,
    pub queries_record: InputRecord,
    pub qrels: Qrels,
    pub qrels_record: InputRecord,
    pub retriever_decl: RetrieverDecl,
    pub depth: usize,
    pub metric_specs: Vec<metrics::Metric>,
    pub metrics: Vec<String>,
    pub models: Vec<ModelId>,
    pub embedding_dimension: Option<u32>,
}

pub(crate) fn load(declaration: &Path) -> Result<(Loaded, Retriever), BenchError> {
    // Canonical, so every path recorded in the manifest is absolute and means the same
    // thing whatever directory the run was launched from.
    let declaration = &std::fs::canonicalize(declaration).map_err(|source| BenchError::Io {
        path: declaration.to_path_buf(),
        source,
    })?;
    let decl_bytes = read(declaration)?;
    let decl: Declaration =
        serde_json::from_slice(&decl_bytes).map_err(|source| BenchError::Declaration {
            path: declaration.to_path_buf(),
            source,
        })?;
    let base = declaration.parent().unwrap_or(Path::new("."));

    if decl.depth == 0 {
        return Err(BenchError::ZeroDepth);
    }
    if decl.metrics.is_empty() {
        return Err(BenchError::NoMetrics);
    }
    let metric_specs = decl
        .metrics
        .iter()
        .map(|m| metrics::parse(m))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(m) = metric_specs.iter().find(|m| m.cutoff > decl.depth) {
        return Err(BenchError::CutoffBeyondDepth {
            metric: m.name.clone(),
            cutoff: m.cutoff,
            depth: decl.depth,
        });
    }
    let mut retriever_decl = decl.retriever;
    retriever_decl.run = retriever_decl.run.map(|p| resolve(base, &p));
    if let Some(fusion) = retriever_decl.fusion.as_mut() {
        fusion.ingest.route = fusion.ingest.route.as_ref().map(|p| resolve(base, p));
    }
    let route = retriever_decl
        .fusion
        .as_ref()
        .and_then(|f| f.ingest.route.as_deref());
    let retriever = Retriever::from_decl(&retriever_decl, retriever_decl.run.as_deref(), route)?;
    retriever.check_declaration(&decl.models, decl.embedding_dimension, decl.depth)?;

    let corpus_root = resolve(base, &decl.corpus.root);
    let docs = verify_corpus(&corpus_root, &decl.corpus.files)?;

    let queries_path = resolve(base, &decl.queries);
    let queries_text = read_text(&queries_path)?;
    let queries = judgments::parse_queries(&queries_path, &queries_text)?;
    let qrels_path = resolve(base, &decl.qrels);
    let qrels_text = read_text(&qrels_path)?;
    let qrels = judgments::parse_qrels(&qrels_path, &qrels_text)?;
    judgments::cross_check(&queries, &qrels, |d| docs.contains_key(d))?;
    retriever.check(&queries, &docs)?;

    let loaded = Loaded {
        name: decl.name,
        declaration: InputRecord {
            path: declaration.to_path_buf(),
            sha256: sha256_hex(&decl_bytes),
        },
        corpus_root,
        files: decl.corpus.files,
        docs,
        queries,
        queries_record: InputRecord {
            path: queries_path,
            sha256: sha256_hex(queries_text.as_bytes()),
        },
        qrels,
        qrels_record: InputRecord {
            path: qrels_path,
            sha256: sha256_hex(qrels_text.as_bytes()),
        },
        retriever_decl,
        depth: decl.depth,
        metric_specs,
        metrics: decl.metrics,
        models: decl.models,
        embedding_dimension: decl.embedding_dimension,
    };
    Ok((loaded, retriever))
}

/// When, where and on which commit a run happened.
pub(crate) struct Provenance {
    pub started_at: String,
    pub hardware: Hardware,
    pub git: GitRecord,
}

impl Provenance {
    pub(crate) fn now(repo: &Path) -> Result<Self, BenchError> {
        let started_at =
            OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .map_err(|e| BenchError::Provenance {
                    what: "clock".into(),
                    reason: e.to_string(),
                })?;
        Ok(Self {
            started_at,
            hardware: provenance::hardware()?,
            git: provenance::git(repo)?,
        })
    }
}

impl Loaded {
    pub(crate) fn manifest(
        &self,
        retriever: RetrieverDecl,
        fusion: Option<fusion::FusionReport>,
        provenance: Provenance,
    ) -> Manifest {
        Manifest {
            name: self.name.clone(),
            started_at: provenance.started_at,
            declaration: self.declaration.clone(),
            corpus: CorpusRecord {
                root: self.corpus_root.clone(),
                files: self.files.clone(),
            },
            queries: self.queries_record.clone(),
            qrels: self.qrels_record.clone(),
            retriever,
            depth: self.depth,
            metrics: self.metrics.clone(),
            models: self.models.clone(),
            embedding_dimension: self.embedding_dimension,
            hardware: provenance.hardware,
            git: provenance.git,
            fusion,
        }
    }
}

/// The ONE scorer: every retriever's ranked lists, every sweep point, go through here.
pub(crate) fn score(
    loaded: &Loaded,
    tag: &str,
    hits_of: impl Fn(&Query) -> Vec<Hit>,
) -> (String, MetricsReport) {
    let mut trec = String::new();
    let mut per_query: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    let mut sums: BTreeMap<String, f64> = BTreeMap::new();
    for q in &loaded.queries {
        let hits = hits_of(q);
        for h in &hits {
            let _ = writeln!(trec, "{} Q0 {} {} {} {tag}", q.id, h.doc, h.rank, h.score); // writing to a String cannot fail
        }
        let ranked: Vec<&str> = hits.iter().map(|h| h.doc.as_str()).collect();
        let judged = &loaded.qrels[&q.id];
        let scores = per_query.entry(q.id.clone()).or_default();
        for m in &loaded.metric_specs {
            let v = metrics::score(m, &ranked, judged);
            scores.insert(m.name.clone(), v);
            *sums.entry(m.name.clone()).or_default() += v;
        }
    }
    let n = loaded.queries.len();
    let report = MetricsReport {
        query_count: n,
        mean: sums.into_iter().map(|(k, s)| (k, s / n as f64)).collect(),
        per_query,
    };
    (trec, report)
}

/// Reads every declared file and refuses the first whose bytes differ from the declared
/// hash: a benchmark over a corpus other than the declared one measures something else.
fn verify_corpus(root: &Path, files: &[FileHash]) -> Result<BTreeMap<String, Vec<u8>>, BenchError> {
    if files.is_empty() {
        return Err(BenchError::EmptyCorpus);
    }
    let mut seen = HashSet::new();
    let mut docs = BTreeMap::new();
    for f in files {
        check_corpus_path(&f.path)?;
        if !seen.insert(f.path.as_str()) {
            return Err(BenchError::DuplicateCorpusFile(f.path.clone()));
        }
        let path = root.join(&f.path);
        let bytes = read(&path)?;
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(&f.sha256) {
            return Err(BenchError::CorpusHashMismatch {
                path,
                declared: f.sha256.clone(),
                actual,
            });
        }
        docs.insert(f.path.clone(), bytes);
    }
    Ok(docs)
}

pub(crate) fn write_run_dir(
    run_dir: &Path,
    manifest: &Manifest,
    trec: &str,
    report: &MetricsReport,
) -> Result<(), BenchError> {
    let werr = |path: &Path| {
        let path = path.to_path_buf();
        move |source| BenchError::Write { path, source }
    };
    if let Some(parent) = run_dir.parent() {
        std::fs::create_dir_all(parent).map_err(werr(parent))?;
    }
    // create_dir, not create_dir_all: it fails on an existing directory, closing the race
    // between the early existence check and this write.
    std::fs::create_dir(run_dir).map_err(|source| {
        if source.kind() == std::io::ErrorKind::AlreadyExists {
            BenchError::RunDirExists(run_dir.to_path_buf())
        } else {
            BenchError::Write {
                path: run_dir.to_path_buf(),
                source,
            }
        }
    })?;
    let files = [
        (MANIFEST_FILE, pretty(manifest)),
        (RUN_FILE, trec.to_string()),
        (METRICS_FILE, pretty(report)),
    ];
    for (name, body) in files {
        let path = run_dir.join(name);
        std::fs::write(&path, body).map_err(werr(&path))?;
    }
    Ok(())
}

/// These records hold only strings, numbers and string-keyed maps, for which serde_json
/// serialization has no failure path.
pub(crate) fn pretty<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).expect("plain-data record serializes")
}
