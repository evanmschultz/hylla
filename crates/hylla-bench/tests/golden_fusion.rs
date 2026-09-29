//! The golden-query harness for fusion weights (DL-374 item 4), on the committed
//! `tests/fixtures/golden` set: seven documents, six call links, five judged queries.
//!
//! The set is SMALL and hand-built so every expectation is checkable by eye. It proves
//! the harness runs Hylla's own composable query over real libsql and scores it with
//! the one scorer every retriever shares. It does not tune anything.

use std::path::{Path, PathBuf};
use std::process::Command;

use hylla_bench::{BenchError, Manifest};

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden")
}

fn git_repo(dir: &Path) {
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
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("README"), "bench repo\n").expect("write");
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "init"]);
}

fn run(decl: &Path, tmp: &Path, name: &str) -> hylla_bench::RunRecord {
    let repo = tmp.join(format!("repo-{name}"));
    std::fs::create_dir(&repo).expect("mkdir repo");
    git_repo(&repo);
    hylla_bench::run(decl, &tmp.join(format!("runs/{name}")), &repo).expect("bench run")
}

/// Keyword alone misses what only the graph connects: `parser.txt` never says
/// "tokens", and `main.txt`'s callees never say "pipeline". The same scorer over the
/// same judgments shows the graph part recovering them.
#[test]
fn the_graph_part_is_measured_against_keyword_alone_on_the_same_judgments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let keyword = run(&golden().join("keyword.json"), tmp.path(), "keyword");
    let fusion = run(&golden().join("fusion.json"), tmp.path(), "fusion");

    let recall = |r: &hylla_bench::RunRecord, q: &str| r.metrics.per_query[q]["recall@10"];
    assert_eq!(recall(&keyword, "q1"), 0.5, "keyword finds lexer.txt only");
    assert_eq!(recall(&fusion, "q1"), 1.0, "the graph adds parser.txt");
    assert_eq!(recall(&keyword, "q4"), 0.25, "keyword finds main.txt only");
    assert_eq!(
        recall(&fusion, "q4"),
        1.0,
        "the graph adds its three callees"
    );
    assert_eq!(recall(&fusion, "q5"), 1.0);
    assert!(
        fusion.metrics.mean["recall@10"] > keyword.metrics.mean["recall@10"],
        "keyword {:?} fusion {:?}",
        keyword.metrics.mean,
        fusion.metrics.mean
    );
    assert_eq!(
        fusion.metrics.per_query["q1"]["mrr@10"], 1.0,
        "the text match still ranks first"
    );

    let trec = std::fs::read_to_string(fusion.run_dir.join("run.trec")).expect("run");
    assert!(trec.lines().all(|l| l.ends_with(" hylla-fusion")), "{trec}");
}

/// The manifest records the fusion declaration that ran, links resolved to the file
/// that was hashed, so a reader can reproduce or dispute the number.
#[test]
fn the_manifest_records_the_declared_weights_and_links() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let record = run(&golden().join("fusion.json"), tmp.path(), "manifest");
    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(record.run_dir.join("manifest.json")).expect("read"))
            .expect("parse");
    let fusion = manifest.retriever.fusion.expect("fusion block recorded");
    assert_eq!(fusion.keyword_weight, 1.0);
    assert_eq!(fusion.graph_weight, 0.5);
    assert_eq!(
        fusion.links.as_deref(),
        Some(golden().join("links.tsv").as_path())
    );
    assert_eq!(fusion.graph.expect("graph").direction, "both");
}

fn declaration_with(dir: &Path, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(golden().join("fusion.json")).expect("read"))
            .expect("parse");
    v["corpus"]["root"] = golden().join("corpus").to_str().expect("utf8").into();
    v["queries"] = golden().join("queries.tsv").to_str().expect("utf8").into();
    v["qrels"] = golden().join("qrels.txt").to_str().expect("utf8").into();
    v["retriever"]["fusion"]["links"] = golden().join("links.tsv").to_str().expect("utf8").into();
    edit(&mut v);
    let path = dir.join("bench.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&v).expect("ser")).expect("write");
    path
}

type Edit = Box<dyn FnOnce(&mut serde_json::Value)>;

/// Every refusal fires before a run directory exists.
#[test]
fn a_bad_fusion_declaration_is_refused_before_any_output() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("mkdir");
    git_repo(&repo);

    let cases: Vec<(&str, Edit)> = vec![
        (
            "links hash",
            Box::new(|v| v["retriever"]["fusion"]["links_sha256"] = "0".repeat(64).into()),
        ),
        (
            "weight out of range",
            Box::new(|v| v["retriever"]["fusion"]["graph_weight"] = 1.5.into()),
        ),
        (
            "fusion on grep",
            Box::new(|v| v["retriever"]["kind"] = "grep".into()),
        ),
        (
            "no fusion block",
            Box::new(|v| {
                v["retriever"]
                    .as_object_mut()
                    .expect("object")
                    .remove("fusion");
            }),
        ),
        (
            "unknown direction",
            Box::new(|v| v["retriever"]["fusion"]["graph"]["direction"] = "sideways".into()),
        ),
    ];
    for (what, edit) in cases {
        let dir = tmp.path().join(what.replace(' ', "-"));
        std::fs::create_dir(&dir).expect("mkdir");
        let decl = declaration_with(&dir, edit);
        let run_dir = dir.join("run");
        let err = hylla_bench::run(&decl, &run_dir, &repo).expect_err(what);
        assert!(
            matches!(
                err,
                BenchError::RunHashMismatch { .. }
                    | BenchError::Fusion { .. }
                    | BenchError::FusionNotAllowed(_)
                    | BenchError::FusionRequired
            ),
            "{what}: {err:?}"
        );
        assert!(
            !run_dir.exists(),
            "{what}: a refused run leaves no directory"
        );
    }
}
