//! Acceptance for the benchmark harness on the committed tiny fixture.
//!
//! Hand-computed expectations for `tests/fixtures/tiny` under the grep baseline
//! (score = occurrences of each query term, ties broken by doc id ascending):
//!
//! q1 "apple":         alpha.txt (2), beta.txt (1)
//!   qrels: alpha 0, beta 2, delta 1
//!   DCG@10  = 0/log2(2) + 2/log2(3)
//!   IDCG@10 = 2/log2(2) + 1/log2(3)
//!   nDCG@10 = 2/(1 + 2*log2(3)) = 0.479624933...
//!   Recall@100 = |{beta}| / |{beta, delta}| = 0.5
//!   MRR@10 = 1/2 (first relevant at rank 2)
//! q2 "banana cherry": gamma.txt (3), alpha.txt (1), beta.txt (1)
//!   qrels: alpha 1
//!   nDCG@10 = (1/log2(3)) / 1 = 0.630929753...
//!   Recall@100 = 1, MRR@10 = 1/2
//! mean: nDCG@10 = 0.555277343..., Recall@100 = 0.75, MRR@10 = 0.5

use std::path::{Path, PathBuf};
use std::process::Command;

use hylla_bench::{BenchError, Manifest, MetricsReport};

const EPS: f64 = 1e-9;

fn fixture_dir() -> PathBuf {
    Path::new(hylla_config::source_root::test_package_dir_str()).join("tests/fixtures/tiny")
}

/// A throwaway git repo so the recorded commit is known without touching the real tree.
fn git_repo(dir: &Path) -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=bench",
                "-c",
                "user.email=bench@invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).expect("utf8")
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("README"), "bench repo\n").expect("write");
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "init"]);
    git(&["rev-parse", "HEAD"]).trim().to_string()
}

fn close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < EPS,
        "{what}: expected {expected}, got {actual}"
    );
}

#[test]
fn bench_run_records_corpus_hashes_model_ids_and_raw_results() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("mkdir repo");
    let commit = git_repo(&repo);
    let run_dir = tmp.path().join("runs/r1");
    let decl = fixture_dir().join("bench.json");

    hylla_bench::run(&decl, &run_dir, &repo).expect("bench run");

    let manifest: Manifest = serde_json::from_slice(
        &std::fs::read(run_dir.join("manifest.json")).expect("read manifest"),
    )
    .expect("parse manifest");

    assert_eq!(manifest.name, "tiny-fixture");
    let files: Vec<(&str, &str)> = manifest
        .corpus
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    assert_eq!(
        files,
        vec![
            (
                "alpha.txt",
                "f743b904cc70b923f074da79e732eb7b1e57e7528f16e0a63bb8a96adf4c7512"
            ),
            (
                "beta.txt",
                "551dc0d8185b82c062468f43842ef858497ae05f5ab14dfa77c81902681c793b"
            ),
            (
                "gamma.txt",
                "74b2ed9b8fe8ccdbe849f7255bb3bfc2fb7e9280e8b10a10f46e9f7f81e75c84"
            ),
            (
                "delta.txt",
                "9f218e818f2275be8e68f7460fab336bf5c61e00037ca2c2378e5ba4042314fc"
            ),
        ]
    );
    assert_eq!(manifest.corpus.root, fixture_dir().join("corpus"));
    assert_eq!(manifest.declaration.path, decl);
    assert_eq!(manifest.declaration.sha256.len(), 64);
    assert_eq!(manifest.queries.path, fixture_dir().join("queries.tsv"));
    assert_eq!(manifest.queries.sha256.len(), 64);
    assert_eq!(manifest.qrels.path, fixture_dir().join("qrels.txt"));
    assert_eq!(manifest.qrels.sha256.len(), 64);
    assert_eq!(manifest.models.len(), 1);
    assert_eq!(manifest.models[0].role, "embedding");
    assert_eq!(manifest.models[0].id, "fixture/declared-embedder");
    assert_eq!(manifest.embedding_dimension, Some(4));
    assert_eq!(manifest.retriever.kind, "grep");
    assert_eq!(manifest.depth, 100);
    assert_eq!(manifest.metrics, vec!["ndcg@10", "recall@100", "mrr@10"]);
    assert_eq!(manifest.git.commit, commit);
    assert!(!manifest.git.dirty, "fresh repo is clean");
    assert!(manifest.git.source.contains("git"));
    assert!(!manifest.hardware.cpu_model.is_empty());
    assert!(manifest.hardware.logical_cores > 0);
    assert!(manifest.hardware.memory_bytes > 0);
    assert!(!manifest.hardware.source.is_empty());
    assert!(!manifest.started_at.is_empty());

    let trec = std::fs::read_to_string(run_dir.join("run.trec")).expect("read run");
    assert_eq!(
        trec,
        "q1 Q0 alpha.txt 1 2 grep\n\
         q1 Q0 beta.txt 2 1 grep\n\
         q2 Q0 gamma.txt 1 3 grep\n\
         q2 Q0 alpha.txt 2 1 grep\n\
         q2 Q0 beta.txt 3 1 grep\n"
    );

    let metrics: MetricsReport =
        serde_json::from_slice(&std::fs::read(run_dir.join("metrics.json")).expect("read metrics"))
            .expect("parse metrics");
    let log2_3 = 3f64.log2();
    let q1_ndcg = 2.0 / (1.0 + 2.0 * log2_3);
    let q2_ndcg = 1.0 / log2_3;
    close(q1_ndcg, 0.479_624_933_1, "q1 ndcg decimal");
    close(metrics.per_query["q1"]["ndcg@10"], q1_ndcg, "q1 ndcg@10");
    close(metrics.per_query["q1"]["recall@100"], 0.5, "q1 recall@100");
    close(metrics.per_query["q1"]["mrr@10"], 0.5, "q1 mrr@10");
    close(metrics.per_query["q2"]["ndcg@10"], q2_ndcg, "q2 ndcg@10");
    close(metrics.per_query["q2"]["recall@100"], 1.0, "q2 recall@100");
    close(metrics.per_query["q2"]["mrr@10"], 0.5, "q2 mrr@10");
    close(
        metrics.mean["ndcg@10"],
        (q1_ndcg + q2_ndcg) / 2.0,
        "mean ndcg@10",
    );
    close(
        metrics.mean["ndcg@10"],
        0.555_277_343_3,
        "mean ndcg decimal",
    );
    close(metrics.mean["recall@100"], 0.75, "mean recall@100");
    close(metrics.mean["mrr@10"], 0.5, "mean mrr@10");
    assert_eq!(metrics.query_count, 2);
}

/// Rewrites the fixture declaration into `dir` with absolute paths, applying `edit`.
fn declaration_with(dir: &Path, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
    let mut v: serde_json::Value = serde_json::from_slice(
        &std::fs::read(fixture_dir().join("bench.json")).expect("read fixture"),
    )
    .expect("parse fixture");
    v["corpus"]["root"] = fixture_dir().join("corpus").to_str().expect("utf8").into();
    v["queries"] = fixture_dir()
        .join("queries.tsv")
        .to_str()
        .expect("utf8")
        .into();
    v["qrels"] = fixture_dir()
        .join("qrels.txt")
        .to_str()
        .expect("utf8")
        .into();
    edit(&mut v);
    let path = dir.join("bench.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&v).expect("ser")).expect("write");
    path
}

#[test]
fn corpus_hash_mismatch_is_refused_before_any_run_output() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let wrong = "0".repeat(64);
    let decl = declaration_with(tmp.path(), |v| {
        v["corpus"]["files"][1]["sha256"] = wrong.clone().into();
    });
    let run_dir = tmp.path().join("run");

    let err = hylla_bench::run(&decl, &run_dir, tmp.path()).expect_err("mismatch must refuse");
    match err {
        BenchError::CorpusHashMismatch {
            path,
            declared,
            actual,
        } => {
            assert_eq!(path, fixture_dir().join("corpus/beta.txt"));
            assert_eq!(declared, wrong);
            assert_eq!(
                actual,
                "551dc0d8185b82c062468f43842ef858497ae05f5ab14dfa77c81902681c793b"
            );
        }
        other => panic!("expected CorpusHashMismatch, got {other:?}"),
    }
    assert!(!run_dir.exists(), "a refused run writes nothing");
}

#[test]
fn metric_cutoff_beyond_declared_depth_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let decl = declaration_with(tmp.path(), |v| v["depth"] = 10.into());
    let err = hylla_bench::run(&decl, &tmp.path().join("run"), tmp.path())
        .expect_err("recall@100 over depth 10 would be a silent cap");
    assert!(
        matches!(
            err,
            BenchError::CutoffBeyondDepth {
                cutoff: 100,
                depth: 10,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn undeclared_retriever_kind_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let decl = declaration_with(tmp.path(), |v| v["retriever"]["kind"] = "bm25".into());
    let err = hylla_bench::run(&decl, &tmp.path().join("run"), tmp.path())
        .expect_err("unknown retriever");
    assert!(
        matches!(&err, BenchError::UnknownRetriever(k) if k == "bm25"),
        "{err:?}"
    );
}

/// The trec-run retriever scores a ranked list another program produced, over a JSONL
/// query set. By hand, qrels q1: alpha 0, beta 2, delta 1; q2: alpha 1.
/// q1 ranked delta, gamma, beta: DCG@10 = 1/1 + 0 + 2/log2(4) = 2;
///   IDCG@10 = 2/1 + 1/log2(3); nDCG@10 = 2/(2 + 1/log2(3)) = 0.7601875...; MRR@10 = 1.
/// q2 absent from the run retrieved nothing: every metric 0, and it still counts.
#[test]
fn trec_run_retriever_scores_a_declared_run_over_jsonl_queries() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let run_text =
        "q1 Q0 delta.txt 1 0.9 sys\nq1 Q0 gamma.txt 2 0.5 sys\nq1 Q0 beta.txt 3 0.25 sys\n";
    let run_path = tmp.path().join("sys.trec");
    std::fs::write(&run_path, run_text).expect("write run");
    let queries = tmp.path().join("queries.jsonl");
    std::fs::write(
        &queries,
        "{\"_id\":\"q1\",\"text\":\"apple\\nwith a newline\"}\n{\"_id\":\"q2\",\"text\":\"banana\\tcherry\"}\n",
    )
    .expect("write queries");
    let decl = declaration_with(tmp.path(), |v| {
        v["queries"] = queries.to_str().expect("utf8").into();
        v["retriever"] = serde_json::json!({
            "kind": "trec-run",
            "run": run_path.to_str().expect("utf8"),
            "run_sha256": hylla_bench::sha256_hex(run_text.as_bytes()),
        });
    });
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("mkdir repo");
    git_repo(&repo);
    let run_dir = tmp.path().join("run");
    let record = hylla_bench::run(&decl, &run_dir, &repo).expect("bench run");

    let q1 = 2.0 / (2.0 + 1.0 / 3f64.log2());
    close(q1, 0.760_187_533_4, "q1 ndcg decimal");
    close(record.metrics.per_query["q1"]["ndcg@10"], q1, "q1 ndcg@10");
    close(record.metrics.per_query["q1"]["mrr@10"], 1.0, "q1 mrr@10");
    close(
        record.metrics.per_query["q1"]["recall@100"],
        1.0,
        "q1 recall@100",
    );
    close(record.metrics.per_query["q2"]["ndcg@10"], 0.0, "q2 ndcg@10");
    close(record.metrics.mean["ndcg@10"], q1 / 2.0, "mean ndcg@10");
    assert_eq!(
        record.manifest.retriever.run.as_deref(),
        Some(run_path.as_path())
    );
    assert_eq!(
        std::fs::read_to_string(run_dir.join("run.trec")).expect("read"),
        run_text.replace("sys", "trec-run")
    );
}

#[test]
fn trec_run_hash_mismatch_and_foreign_documents_are_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let run_path = tmp.path().join("sys.trec");
    std::fs::write(&run_path, "q1 Q0 nowhere.txt 1 1 sys\n").expect("write run");
    let with = |sha: String| {
        let run_path = run_path.clone();
        declaration_with(tmp.path(), move |v| {
            v["retriever"] = serde_json::json!({
                "kind": "trec-run", "run": run_path.to_str().expect("utf8"), "run_sha256": sha,
            });
        })
    };
    let err = hylla_bench::run(&with("0".repeat(64)), &tmp.path().join("r1"), tmp.path())
        .expect_err("hash mismatch");
    assert!(matches!(err, BenchError::RunHashMismatch { .. }), "{err:?}");
    let good = hylla_bench::sha256_hex(b"q1 Q0 nowhere.txt 1 1 sys\n");
    let err = hylla_bench::run(&with(good), &tmp.path().join("r2"), tmp.path())
        .expect_err("undeclared doc");
    assert!(
        matches!(&err, BenchError::RunUnknownDoc { doc, .. } if doc == "nowhere.txt"),
        "{err:?}"
    );
    let decl = declaration_with(tmp.path(), |v| {
        v["retriever"] = serde_json::json!({ "kind": "trec-run" });
    });
    let err = hylla_bench::run(&decl, &tmp.path().join("r3"), tmp.path()).expect_err("no run");
    assert!(matches!(err, BenchError::RunFileRequired), "{err:?}");
}

#[test]
fn existing_run_dir_is_never_overwritten() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let decl = declaration_with(tmp.path(), |_| {});
    let run_dir = tmp.path().join("run");
    std::fs::create_dir(&run_dir).expect("mkdir");
    let err = hylla_bench::run(&decl, &run_dir, tmp.path()).expect_err("existing dir");
    assert!(matches!(err, BenchError::RunDirExists(_)), "{err:?}");
}
