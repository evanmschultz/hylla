//! The golden-query harness for fusion weights (DL-374 item 4), on the committed
//! `tests/fixtures/golden` set: a fourteen-file Python package ingested through
//! Hylla's real ingest — its language server included — and forty judged queries,
//! twenty naming identifiers and twenty describing behaviour in other words.
//!
//! These tiers need no network. The hosted-route tier is `#[ignore]`d: it spends
//! money, so a bare run reports it SKIPPED, and a deliberate run without the key
//! fails naming it.

use std::path::{Path, PathBuf};
use std::process::Command;

use hylla_bench::{BenchError, Manifest};

fn golden() -> PathBuf {
    Path::new(hylla_config::source_root::test_package_dir_str()).join("tests/fixtures/golden")
}

/// The tree whose commit the manifest records as the code under test.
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

fn repo(tmp: &Path) -> PathBuf {
    let repo = tmp.join("repo");
    if !repo.exists() {
        std::fs::create_dir(&repo).expect("mkdir repo");
        git_repo(&repo);
    }
    repo
}

fn run(decl: &Path, tmp: &Path, name: &str) -> hylla_bench::RunRecord {
    hylla_bench::run(decl, &tmp.join(format!("runs/{name}")), &repo(tmp)).expect("bench run")
}

/// A copy of `base` with every input path absolute, edited by `edit`, written to `dir`.
fn declaration_with(base: &str, dir: &Path, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(golden().join(base)).expect("read")).expect("parse");
    let abs = |p: &str| golden().join(p).to_str().expect("utf8").to_owned();
    v["corpus"]["root"] = abs("repo").into();
    v["queries"] = abs("queries.tsv").into();
    v["qrels"] = abs("qrels.txt").into();
    if let Some(route) = v["retriever"]["fusion"]["ingest"]["route"].as_str() {
        let route = abs(route);
        v["retriever"]["fusion"]["ingest"]["route"] = route.into();
    }
    edit(&mut v);
    std::fs::create_dir_all(dir).expect("mkdir");
    let path = dir.join("bench.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&v).expect("ser")).expect("write");
    path
}

/// Points `v` (a copy of `openrouter.json`) at a loopback route to `base_url` instead of
/// the hosted one, and names that route's own model and dimension. Returns the route text.
fn loopback(v: &mut serde_json::Value, dir: &Path, base_url: &str) -> String {
    let text = route_rows(&format!("{base_url}/v1"), None);
    std::fs::create_dir_all(dir).expect("mkdir");
    let route = dir.join("route.json");
    std::fs::write(&route, &text).expect("write route");
    let ingest = &mut v["retriever"]["fusion"]["ingest"];
    ingest["route"] = route.to_str().expect("utf8").into();
    ingest["route_sha256"] = hylla_bench::sha256_hex(text.as_bytes()).into();
    v["models"] =
        serde_json::json!([{ "role": "embedding", "id": "fixture/text-embedding-fixture" }]);
    v["embedding_dimension"] = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.into();
    text
}

/// A route file: the fixture embedding rows routed at `base_url`, plus a `storage` row
/// placing the corpus at `corpus` when one is given.
fn route_rows(base_url: &str, corpus: Option<&Path>) -> String {
    let mut rows: serde_json::Map<String, serde_json::Value> =
        hylla_test_support::fixtures::embed_content_rows(base_url)
            .into_iter()
            .map(|(key, row)| {
                (
                    key.to_owned(),
                    serde_json::from_str(&row).expect("fixture row json"),
                )
            })
            .collect();
    if let Some(corpus) = corpus {
        rows.insert(
            "storage".to_owned(),
            serde_json::json!({ "db_path": corpus.to_str().expect("utf8") }),
        );
    }
    serde_json::to_string_pretty(&rows).expect("route json")
}

/// Set only on the child [`in_declared_env`] spawns, so that child runs the test body
/// instead of spawning again. Not `HYLLA_`-prefixed: the bench would refuse it.
const DECLARED_ENV: &str = "GOLDEN_FUSION_DECLARED_ENV";

/// Removes from `cmd` every `HYLLA_*` variable this process inherited from the calling
/// shell, so the child sees only what the test declares on it.
fn without_ambient_hylla(cmd: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("HYLLA_") {
            cmd.env_remove(name);
        }
    }
    cmd
}

/// Runs the test named `test` in a child of this test binary with no `HYLLA_*` variable,
/// and returns true once it passed; inside that child returns false, and the caller runs
/// its body. The bench refuses a run while any `HYLLA_*` variable is set, and this process
/// inherits whatever the calling shell exports (`HYLLA_TERMINAL` inside Hylla's own
/// terminal), so a run in this process would check the shell, not the declaration.
fn in_declared_env(test: &str) -> bool {
    if std::env::var_os(DECLARED_ENV).is_some() {
        return false;
    }
    let out = without_ambient_hylla(&mut Command::new(
        std::env::current_exe().expect("this test binary"),
    ))
    // --include-ignored: a deliberately run ignored tier reaches its own body too.
    .args([test, "--exact", "--include-ignored", "--test-threads=1"])
    .env(DECLARED_ENV, "1")
    .output()
    .expect("spawn this test binary");
    let stdout = String::from_utf8_lossy(&out.stdout);
    // "1 passed", not just success: a misspelt name selects zero tests and exits 0.
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{test} in its declared environment:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

fn is_fusion(err: &BenchError, needle: &str) -> bool {
    matches!(err, BenchError::Fusion { reason } if reason.contains(needle))
}

fn manifest(record: &hylla_bench::RunRecord) -> Manifest {
    serde_json::from_slice(&std::fs::read(record.run_dir.join("manifest.json")).expect("read"))
        .expect("parse")
}

fn mean_over(record: &hylla_bench::RunRecord, prefix: &str, metric: &str) -> f64 {
    let values: Vec<f64> = record
        .metrics
        .per_query
        .iter()
        .filter(|(q, _)| q.starts_with(prefix))
        .map(|(_, m)| m[metric])
        .collect();
    assert!(!values.is_empty(), "no `{prefix}` queries");
    values.iter().sum::<f64>() / values.len() as f64
}

/// The corpus is ingested by Hylla's own ingest: the language server ran (no language
/// lost its cross-file edges), the graph has edges, and every hit maps back to a file.
#[test]
fn the_fusion_retriever_ranks_a_corpus_hylla_ingested_with_its_language_server() {
    if in_declared_env(
        "the_fusion_retriever_ranks_a_corpus_hylla_ingested_with_its_language_server",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let record = run(&golden().join("fusion.json"), tmp.path(), "fusion");
    let fusion = manifest(&record).fusion.expect("fusion report recorded");

    let ingest = &fusion.ingest;
    assert_eq!(ingest["files_ingested"], 14, "{ingest:#}");
    assert_eq!(
        ingest["unserved_languages"],
        serde_json::json!([]),
        "python's server ran: {ingest:#}"
    );
    assert!(
        ingest["edges_written"].as_u64().expect("edges")
            > ingest["files_ingested"].as_u64().expect("files"),
        "{ingest:#}"
    );
    assert_eq!(fusion.corpus_commit.len(), 40, "{}", fusion.corpus_commit);
    assert!(
        fusion.route.is_none(),
        "a structural ingest declares no route"
    );

    assert_eq!(fusion.queries.len(), 40);
    let trec = std::fs::read_to_string(record.run_dir.join("run.trec")).expect("run");
    for (qid, q) in &fusion.queries {
        assert!(q.keyword_retrieved.is_some(), "{qid}: {q:?}");
        assert!(q.graph_nodes.is_some(), "{qid}: the graph part ran: {q:?}");
        assert_eq!(q.vector_retrieved, None, "{qid}: no vector part was asked");
        assert!(q.documents <= 5, "{qid}: {q:?}");
        assert_eq!(
            q.served.len(),
            q.nodes,
            "{qid}: every served node is recorded"
        );
        // Each ranked document is the first served node's file, in served order.
        let mut first_seen: Vec<&str> = Vec::new();
        for doc in q.served.iter().filter_map(|s| s.document.as_deref()) {
            if !first_seen.contains(&doc) {
                first_seen.push(doc);
            }
        }
        let ranked: Vec<&str> = trec
            .lines()
            .filter(|l| l.starts_with(&format!("{qid} ")))
            .filter_map(|l| l.split(' ').nth(2))
            .collect();
        assert_eq!(ranked, first_seen[..ranked.len()], "{qid}");
        assert_eq!(ranked.len(), first_seen.len().min(5), "{qid}");
    }
    assert!(trec.lines().all(|l| l.ends_with(" hylla-fusion")), "{trec}");
    assert!(
        trec.lines()
            .all(|l| l.split(' ').nth(2).is_some_and(|d| d.starts_with("minic/"))),
        "every ranked document is a corpus file: {trec}"
    );
}

/// A route that would move the corpus out of the run's own scratch directory is
/// refused before the ingest writes anything there.
#[test]
fn a_route_that_moves_the_corpus_out_of_the_scratch_dir_is_refused() {
    if in_declared_env("a_route_that_moves_the_corpus_out_of_the_scratch_dir_is_refused") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let outside = tmp.path().join("outside.db");
    let text = route_rows("http://127.0.0.1:9/v1", Some(&outside));
    let route = tmp.path().join("route.json");
    std::fs::write(&route, &text).expect("write route");
    let decl = declaration_with("openrouter.json", &tmp.path().join("decl"), |v| {
        let ingest = &mut v["retriever"]["fusion"]["ingest"];
        ingest["route"] = route.to_str().expect("utf8").into();
        ingest["route_sha256"] = hylla_bench::sha256_hex(text.as_bytes()).into();
        v["models"] =
            serde_json::json!([{ "role": "embedding", "id": "fixture/text-embedding-fixture" }]);
        v["embedding_dimension"] = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.into();
    });
    let run_dir = tmp.path().join("run");
    let err = hylla_bench::run(&decl, &run_dir, &repo(tmp.path())).expect_err("refused");
    assert!(
        matches!(&err, BenchError::Fusion { reason } if reason.contains("outside the run's scratch dir")),
        "{err:?}"
    );
    assert!(
        !outside.exists(),
        "nothing was written at the redirected path"
    );
    assert!(!run_dir.exists());
}

/// Keyword alone against keyword plus the graph, same judgments, same scorer. On
/// identifier queries the text match must still rank first; the graph part must
/// reach documents keyword alone never ranked.
#[test]
fn the_graph_part_is_measured_against_keyword_alone_on_the_same_judgments() {
    if in_declared_env("the_graph_part_is_measured_against_keyword_alone_on_the_same_judgments") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let keyword = run(&golden().join("keyword.json"), tmp.path(), "keyword");
    let fusion = run(&golden().join("fusion.json"), tmp.path(), "fusion");

    let k = manifest(&keyword).fusion.expect("keyword report");
    let f = manifest(&fusion).fusion.expect("fusion report");
    assert!(k.queries.values().all(|q| q.graph_nodes.is_none()));
    assert!(
        f.queries
            .values()
            .any(|q| q.graph_nodes.is_some_and(|n| n > 0)),
        "the graph walk reached nodes"
    );

    let docs = |r: &hylla_bench::RunRecord| -> std::collections::BTreeSet<(String, String)> {
        std::fs::read_to_string(r.run_dir.join("run.trec"))
            .expect("run")
            .lines()
            .map(|l| {
                let f: Vec<&str> = l.split(' ').collect();
                (f[0].to_owned(), f[2].to_owned())
            })
            .collect()
    };
    let added = docs(&fusion).difference(&docs(&keyword)).count();
    assert!(
        added > 0,
        "the graph part ranked no document keyword alone missed"
    );

    assert!(
        mean_over(&keyword, "lex", "mrr@5") >= 0.9,
        "identifier queries find their definition: {:?}",
        keyword.metrics.per_query
    );
    assert!(
        mean_over(&fusion, "lex", "mrr@5") >= 0.9,
        "adding the graph keeps the text match on top: {:?}",
        fusion.metrics.per_query
    );
}

/// The vector part embeds each query through the declared route and ranks against the
/// vectors the ingest wrote; the manifest names the route that ran.
#[test]
fn a_declared_route_asks_the_vector_part_and_the_manifest_records_it() {
    if in_declared_env("a_declared_route_asks_the_vector_part_and_the_manifest_records_it") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    let mut text = String::new();
    let decl = declaration_with("openrouter.json", &tmp.path().join("decl"), |v| {
        text = loopback(v, &tmp.path().join("route"), &base);
    });
    let record = run(&decl, tmp.path(), "loopback");
    let fusion = manifest(&record).fusion.expect("fusion report");

    let recorded = fusion.route.expect("route recorded");
    assert_eq!(recorded.model, "fixture/text-embedding-fixture");
    assert_eq!(
        recorded.embedding_dimension as usize,
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
    );
    assert_eq!(recorded.vector_search, "exact");
    assert_eq!(recorded.sha256, hylla_bench::sha256_hex(text.as_bytes()));
    for (qid, q) in &fusion.queries {
        assert!(
            q.vector_retrieved.is_some_and(|n| n > 0),
            "{qid}: the vector part found stored vectors: {q:?}"
        );
    }
}

type Edit = Box<dyn FnOnce(&mut serde_json::Value)>;
type Expect = fn(&BenchError) -> bool;

/// Which declaration a refusal case edits. `Loopback` is `openrouter.json` routed at a
/// local server that counts requests, so a refusal that failed to fire would run the
/// whole ingest there — and succeed — instead of spending on the hosted route or
/// failing for want of its key.
#[derive(Clone, Copy)]
enum Base {
    Structural,
    Loopback,
}

/// Every refusal fires before a run directory exists and before any ingest, since each
/// is a fault in the declaration alone. Each case names the refusal it expects: an
/// ingest that fails for its own reasons is not the guard firing.
#[test]
fn a_bad_fusion_declaration_is_refused_before_any_output() {
    if in_declared_env("a_bad_fusion_declaration_is_refused_before_any_output") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = repo(tmp.path());
    let (server, requests) =
        hylla_test_support::fixture_server::spawn_counting_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );

    let names_one_model: Expect = |e| is_fusion(e, "must name exactly one `embedding` model");
    let cases: Vec<(&str, Base, Edit, Expect)> = vec![
        (
            "route hash",
            Base::Loopback,
            Box::new(|v| {
                v["retriever"]["fusion"]["ingest"]["route_sha256"] = "0".repeat(64).into()
            }),
            |e| matches!(e, BenchError::RunHashMismatch { .. }),
        ),
        (
            "weight out of range",
            Base::Structural,
            Box::new(|v| v["retriever"]["fusion"]["graph_weight"] = 1.5.into()),
            |e| is_fusion(e, "graph_weight = 1.5 is outside"),
        ),
        (
            "fusion on grep",
            Base::Structural,
            Box::new(|v| v["retriever"]["kind"] = "grep".into()),
            |e| matches!(e, BenchError::FusionNotAllowed(k) if k == "grep"),
        ),
        (
            "no fusion block",
            Base::Structural,
            Box::new(|v| {
                v["retriever"]
                    .as_object_mut()
                    .expect("object")
                    .remove("fusion");
            }),
            |e| matches!(e, BenchError::FusionRequired),
        ),
        (
            "unknown direction",
            Base::Structural,
            Box::new(|v| v["retriever"]["fusion"]["graph"]["direction"] = "sideways".into()),
            |e| is_fusion(e, "graph.direction \"sideways\""),
        ),
        (
            "vector part over a structural ingest",
            Base::Structural,
            Box::new(|v| v["retriever"]["fusion"]["vector"] = serde_json::json!({})),
            |e| is_fusion(e, "the vector part needs an embeddings ingest"),
        ),
        (
            "embeddings ingest with no route",
            Base::Structural,
            Box::new(|v| v["retriever"]["fusion"]["ingest"]["mode"] = "embeddings".into()),
            |e| is_fusion(e, "needs `route` and `route_sha256`"),
        ),
        (
            "structural ingest with a route",
            Base::Loopback,
            Box::new(|v| v["retriever"]["fusion"]["ingest"]["mode"] = "structural".into()),
            |e| is_fusion(e, "a structural ingest embeds nothing"),
        ),
        (
            "manifest names no embedding model",
            Base::Loopback,
            Box::new(|v| v["models"] = serde_json::json!([])),
            names_one_model,
        ),
        (
            "manifest names another model",
            Base::Loopback,
            Box::new(|v| v["models"][0]["id"] = "fixture/another-model".into()),
            names_one_model,
        ),
        (
            "manifest names two embedding models",
            Base::Loopback,
            Box::new(|v| {
                v["models"] = serde_json::json!([
                    { "role": "embedding", "id": "fixture/text-embedding-fixture" },
                    { "role": "embedding", "id": "fixture/text-embedding-fixture" },
                ])
            }),
            names_one_model,
        ),
        (
            "manifest names another dimension",
            Base::Loopback,
            Box::new(|v| v["embedding_dimension"] = 3072.into()),
            names_one_model,
        ),
        (
            "manifest names no dimension",
            Base::Loopback,
            Box::new(|v| v["embedding_dimension"] = serde_json::Value::Null),
            names_one_model,
        ),
        (
            "embedding model with no route",
            Base::Structural,
            Box::new(|v| v["models"] = serde_json::json!([{ "role": "embedding", "id": "x/y" }])),
            |e| is_fusion(e, "but no route runs"),
        ),
        (
            "k below depth",
            Base::Structural,
            Box::new(|v| v["retriever"]["fusion"]["k"] = 3.into()),
            |e| is_fusion(e, "k = 3 is below depth 5"),
        ),
        (
            "unknown field",
            Base::Structural,
            Box::new(|v| v["retriever"]["fusion"]["links"] = "links.tsv".into()),
            |e| matches!(e, BenchError::Declaration { .. }),
        ),
    ];
    for (what, base, edit, expect) in cases {
        let dir = tmp.path().join(what.replace(' ', "-"));
        let decl = match base {
            Base::Structural => declaration_with("fusion.json", &dir, edit),
            Base::Loopback => declaration_with("openrouter.json", &dir, |v| {
                loopback(v, &dir.join("route"), &server);
                edit(v);
            }),
        };
        let run_dir = dir.join("run");
        let Err(err) = hylla_bench::run(&decl, &run_dir, &repo) else {
            panic!("{what}: the run went ahead");
        };
        assert!(expect(&err), "{what}: {err:?}");
        assert!(
            !run_dir.exists(),
            "{what}: a refused run leaves no directory"
        );
    }
    assert_eq!(
        requests.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "a refusal fires before the ingest embeds anything"
    );
}

/// The ingest and the query embedder resolve their settings through the full cascade,
/// where a `HYLLA_*` variable outranks the route file the manifest records. Such a
/// variable is refused before any output, naming it and never printing its value.
/// Run through the real binary: the variable is set on the child, never on this process.
#[test]
fn an_ambient_hylla_variable_is_refused_before_any_output() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = repo(tmp.path());
    let (server, requests) =
        hylla_test_support::fixture_server::spawn_counting_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
    let decl = declaration_with("openrouter.json", &tmp.path().join("decl"), |v| {
        loopback(v, &tmp.path().join("route"), &server);
    });
    let run_dir = tmp.path().join("run");
    let out = without_ambient_hylla(&mut Command::new(env!("CARGO_BIN_EXE_hylla-bench")))
        .arg("--declaration")
        .arg(&decl)
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("--repo")
        .arg(&repo)
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "fixture/some-other-model",
        )
        .output()
        .expect("spawn hylla-bench");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "the override was accepted: {stderr}");
    assert!(
        stderr.contains("HYLLA_MODELS__EMBED_CONTENT__MODEL"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("some-other-model"),
        "a value is never printed: {stderr}"
    );
    assert!(!run_dir.exists());
    assert_eq!(
        requests.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "refused before the ingest embedded anything"
    );
}

/// Whatever `HYLLA_*` variable the calling shell exports, a run's result is the one the
/// test declared: the ranking test, run with `HYLLA_TERMINAL` set on its process, still
/// passes every assertion it makes about the ranked golden set.
#[test]
fn an_ambient_hylla_variable_cannot_change_a_tests_result() {
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .args([
            "the_fusion_retriever_ranks_a_corpus_hylla_ingested_with_its_language_server",
            "--exact",
            "--test-threads=1",
        ])
        .env("HYLLA_TERMINAL", "1")
        .env_remove(DECLARED_ENV)
        .output()
        .expect("spawn this test binary");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// One ingest, every grid point ranked by the one scorer: the declared point's
/// numbers equal the same weights' grid point, the best point is no worse than any,
/// and both are written as full run directories.
#[test]
fn a_sweep_scores_every_grid_point_over_one_ingest() {
    if in_declared_env("a_sweep_scores_every_grid_point_over_one_ingest") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let grid = tmp.path().join("grid.json");
    std::fs::write(
        &grid,
        r#"{"keyword_weight":[0.5,1.0],"vector_weight":[0.0],"graph_weight":[0.0,0.5],"graph_hop_decay":[0.5]}"#,
    )
    .expect("write grid");
    let out = tmp.path().join("sweep");
    let record = hylla_bench::sweep(
        &golden().join("fusion.json"),
        &grid,
        "ndcg@5",
        &out,
        &repo(tmp.path()),
    )
    .expect("sweep");

    assert_eq!(record.points.len(), 4);
    assert_eq!(record.skipped_zero_weight, 0);
    let declared = record
        .points
        .iter()
        .find(|p| p.weights == record.declared.weights)
        .expect("the declared weights are a grid point");
    assert_eq!(
        declared.mean, record.declared.mean,
        "one ranking, one scorer"
    );
    for p in &record.points {
        assert!(p.mean["ndcg@5"] <= record.best.mean["ndcg@5"], "{p:?}");
    }
    let with_graph = |g: f64| {
        record
            .points
            .iter()
            .find(|p| p.weights.keyword_weight == 1.0 && p.weights.graph_weight == g)
            .expect("grid point")
            .mean
            .clone()
    };
    assert_ne!(
        with_graph(0.0),
        with_graph(0.5),
        "each point ranks under its own weights"
    );
    assert_eq!(record.folds.len(), 2);
    assert_eq!(
        record.folds[0].chosen_on.len() + record.folds[1].chosen_on.len(),
        40
    );

    let read = |dir: &str| -> Manifest {
        serde_json::from_slice(&std::fs::read(out.join(dir).join("manifest.json")).expect("read"))
            .expect("parse")
    };
    let best = read("best");
    let fusion = best.retriever.fusion.expect("fusion decl");
    assert_eq!(fusion.weights(), record.best.weights);
    assert!(
        best.fusion.expect("report").grid.is_some(),
        "best names its grid"
    );
    assert!(read("declared").fusion.expect("report").grid.is_none());
    assert!(out.join("sweep.json").is_file());
}

/// A sweep refuses before any output: a retriever with no weights, a metric the
/// declaration does not compute, a grid varying a part the declaration never asks.
#[test]
fn a_bad_sweep_is_refused_before_any_output() {
    if in_declared_env("a_bad_sweep_is_refused_before_any_output") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = repo(tmp.path());
    let grid = |name: &str, body: &str| {
        let p = tmp.path().join(name);
        std::fs::write(&p, body).expect("write grid");
        p
    };
    let ok = grid(
        "ok.json",
        r#"{"keyword_weight":[1.0],"vector_weight":[0.0],"graph_weight":[0.5],"graph_hop_decay":[0.5]}"#,
    );
    let vector = grid(
        "vector.json",
        r#"{"keyword_weight":[1.0],"vector_weight":[0.0,0.5],"graph_weight":[0.5],"graph_hop_decay":[0.5]}"#,
    );
    let grep = declaration_with("fusion.json", &tmp.path().join("grep"), |v| {
        v["retriever"] = serde_json::json!({ "kind": "grep" });
    });
    let cases = [
        ("grep has no weights", grep, ok.clone(), "ndcg@5"),
        (
            "unknown metric",
            golden().join("fusion.json"),
            ok,
            "ndcg@10",
        ),
        (
            "vector not asked",
            golden().join("fusion.json"),
            vector,
            "ndcg@5",
        ),
    ];
    // On a loopback route that counts requests, a refusal that waited for the ingest
    // shows as spend.
    let (server, requests) =
        hylla_test_support::fixture_server::spawn_counting_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
    let hosted = declaration_with("openrouter.json", &tmp.path().join("hosted"), |v| {
        loopback(v, &tmp.path().join("route"), &server);
    });
    let unweighted = grid(
        "unweighted.json",
        r#"{"keyword_weight":[0.0],"vector_weight":[0.0],"graph_weight":[0.0],"graph_hop_decay":[0.5]}"#,
    );
    let weighted = grid(
        "weighted.json",
        r#"{"keyword_weight":[0.5,1.0],"vector_weight":[0.5],"graph_weight":[0.5],"graph_hop_decay":[0.5]}"#,
    );
    let one_query = {
        let dir = tmp.path().join("one-query");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("queries.tsv"), "lex01\ttokenize\n").expect("write queries");
        let qrels: String = std::fs::read_to_string(golden().join("qrels.txt"))
            .expect("read qrels")
            .lines()
            .filter(|l| l.starts_with("lex01 "))
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(dir.join("qrels.txt"), qrels).expect("write qrels");
        declaration_with("openrouter.json", &dir, |v| {
            loopback(v, &tmp.path().join("route"), &server);
            v["queries"] = dir.join("queries.tsv").to_str().expect("utf8").into();
            v["qrels"] = dir.join("qrels.txt").to_str().expect("utf8").into();
        })
    };
    let spending = [
        (
            "every point weighs nothing",
            hosted,
            unweighted,
            "the grid holds no point",
        ),
        (
            "one query has no half to hold out",
            one_query,
            weighted,
            "at least two queries",
        ),
    ];

    for (what, decl, grid, select) in cases {
        let out = tmp.path().join(what.replace(' ', "-"));
        let err = hylla_bench::sweep(&decl, &grid, select, &out, &repo).expect_err(what);
        assert!(matches!(err, BenchError::Sweep { .. }), "{what}: {err:?}");
        assert!(!out.exists(), "{what}: a refused sweep leaves no directory");
    }
    for (what, decl, grid, needle) in spending {
        let out = tmp.path().join(what.replace(' ', "-"));
        let Err(err) = hylla_bench::sweep(&decl, &grid, "ndcg@5", &out, &repo) else {
            panic!("{what}: the sweep ran");
        };
        assert!(
            matches!(&err, BenchError::Sweep { reason } if reason.contains(needle)),
            "{what}: {err:?}"
        );
        assert!(!out.exists(), "{what}: a refused sweep leaves no directory");
    }
    assert_eq!(
        requests.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "every refusal fires before the ingest embeds anything"
    );
}

/// The hosted tier: OpenRouter's `openai/text-embedding-3-small`, the route HYLLA §8
/// names for embedding evidence. The key comes from the environment only.
///
/// ```text
/// OPENROUTER_API_KEY=… cargo nextest run -p hylla-bench --run-ignored ignored-only openrouter
/// ```
#[test]
#[ignore = "spends money on OpenRouter; set OPENROUTER_API_KEY and run ignored"]
fn the_openrouter_route_ranks_the_golden_set() {
    match std::env::var("OPENROUTER_API_KEY") {
        Ok(key) if !key.is_empty() => {}
        _ => panic!("OPENROUTER_API_KEY must be set to run the OpenRouter golden tier"),
    }
    if in_declared_env("the_openrouter_route_ranks_the_golden_set") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let keyword = run(&golden().join("keyword.json"), tmp.path(), "keyword");
    let hosted = run(&golden().join("openrouter.json"), tmp.path(), "openrouter");
    let fusion = manifest(&hosted).fusion.expect("fusion report");

    let route = fusion.route.expect("route recorded");
    assert_eq!(route.model, "openrouter/openai/text-embedding-3-small");
    assert_eq!(route.embedding_dimension, 1536);
    for (qid, q) in &fusion.queries {
        assert!(q.vector_retrieved.is_some_and(|n| n > 0), "{qid}: {q:?}");
    }
    assert!(
        mean_over(&hosted, "sem", "recall@5") > mean_over(&keyword, "sem", "recall@5"),
        "the vector part finds behaviour described in other words: hosted {:?} keyword {:?}",
        hosted.metrics.per_query,
        keyword.metrics.per_query
    );
}
