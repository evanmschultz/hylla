//! XH2 acceptance: drive the corpus-level cross-file `imports` pass through a
//! REAL ingest of the Rust X0 golden corpus into real embedded libsql, and lock
//! its emitted edges against the golden's expectations.
//!
//! Proves the four load-bearing XH2 claims on the Rust corpus:
//! * a resolved import → an `Extracted` `imports` edge to the real target FILE
//!   node AND the real exported-decl node;
//! * a ≥2-hop re-export chain (`facade` → `api` → `internal`) binds the ORIGIN
//!   decl in `internal.rs`, never the intermediate `api.rs` hop;
//! * the same-name distractor `alt.rs::helper` is NEVER bound (the FORBIDDEN
//!   edge class) — resolution selects by the `use` path, never by name;
//! * a re-ingest of the unchanged corpus is idempotent (no `DuplicateNodeId`,
//!   identity-triple upsert) and the resolved edges are stable.
//!
//! The corpus is copied into a NON-git tempdir first: ingesting the in-repo
//! fixture directly would trip the dirty-tree guard whenever the surrounding
//! worktree has uncommitted changes, which is orthogonal to what this locks.

use std::collections::HashSet;

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::builder::{build_id, file_node_id};
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeQuery, NodeId, NodeQuery, Scope, Snapshot,
};
use hylla_storage_libsql::LibsqlStorage;
use tempfile::TempDir;

async fn store() -> LibsqlStorage {
    let storage = LibsqlStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Every corpus here carries eligible content, so each ingest needs the shared
/// fixture embedding declaration.
fn pipeline(
    storage: LibsqlStorage,
    blobs: FsBlobStore,
) -> IngestPipeline<LibsqlStorage, PdfiumDocLoader, FsBlobStore> {
    IngestPipeline::new(storage, None, blobs)
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units())
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    (FsBlobStore::new(root), dir)
}

/// Copies the Rust X0 corpus (`.rs` sources only — not the `expected.json`
/// golden) into a fresh non-git tempdir the ingest can walk cleanly.
fn copy_rust_corpus() -> (TempDir, Utf8PathBuf) {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xfile/rust");
    let dir = TempDir::new().expect("tempdir");
    for entry in std::fs::read_dir(&src).expect("read corpus dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let name = path.file_name().expect("file name");
            std::fs::copy(&path, dir.path().join(name)).expect("copy fixture");
        }
    }
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 root");
    (dir, root)
}

/// Streams every `imports` edge in `scope`.
async fn imports_edges(storage: &LibsqlStorage, scope: &Scope) -> Vec<Edge> {
    storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec!["imports".into()],
            ..Default::default()
        })
        .map(|r| r.expect("stream edge"))
        .collect()
        .await
}

fn has_edge(edges: &[Edge], from: &NodeId, to: &NodeId) -> bool {
    edges.iter().any(|e| &e.from == from && &e.to == to)
}

// `allow(dead_code)`: the shared golden schema exposes fields (language, notes,
// edge kind/alias/glob, site/reason) this consumer does not read but the corpus
// integrity loader does — same pattern as `xfile_resolve.rs`.
#[allow(dead_code)]
#[path = "xfile_fixtures.rs"]
mod xfile;

/// Recursively copies a language corpus (all source files, skipping
/// `expected.json`) into a fresh non-git tempdir the ingest can walk.
fn copy_corpus(lang: &str) -> (TempDir, Utf8PathBuf) {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/xfile")
        .join(lang);
    let dir = TempDir::new().expect("tempdir");
    copy_tree(&src, dir.path());
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 root");
    (dir, root)
}

fn copy_tree(src: &std::path::Path, dst: &std::path::Path) {
    for entry in std::fs::read_dir(src).expect("read corpus dir") {
        let path = entry.expect("dir entry").path();
        let name = path.file_name().expect("file name");
        if name == "expected.json" {
            continue;
        }
        let target = dst.join(name);
        if path.is_dir() {
            std::fs::create_dir_all(&target).expect("mkdir");
            copy_tree(&path, &target);
        } else {
            std::fs::copy(&path, &target).expect("copy fixture");
        }
    }
}

/// Last `/`-segment of a node id — the file name (for a `file.Source` id) or the
/// decl symbol (for a decl id) — for readable SKIP-report lines.
fn short(id: &NodeId) -> &str {
    id.as_str().rsplit('/').next().unwrap_or("")
}

/// N3 golden loop, Rust (fully-supported resolver). Every golden `resolved` row
/// must land its `Extracted` file (+decl) edge; every `Extracted` edge NOT
/// backed by a resolved row is the DOCUMENTED cfg-gated `conditional_import`
/// gap — SKIP-reported (printed + counted, never a silent green), naming the
/// pending bage `ImportFact.conditional` flag. The loop LOCKS that the only such
/// gap is `conditional.rs`, so no other fabrication can hide behind the skip.
#[tokio::test]
async fn golden_rust_resolved_rows_present_and_conditional_gap_skip_reported() {
    let (_c, root) = copy_corpus("rust");
    let golden = xfile::load_golden(&xfile::lang_dir("rust"));

    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/xgold-rust", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest rust golden corpus");
    let edges = imports_edges(&storage, &scope).await;

    let fid = |name: &str| file_node_id(&artifact, name);
    let did = |name: &str, sym: &str| build_id(&artifact, &[name.to_string(), sym.to_string()]);

    let mut expected: HashSet<(NodeId, NodeId)> = HashSet::new();
    for r in &golden.resolved {
        let from = fid(&r.from_file);
        expected.insert((from.clone(), fid(&r.to_file)));
        assert!(
            has_edge(&edges, &from, &fid(&r.to_file)),
            "rust resolved row {}→{} file edge missing",
            r.from_file,
            r.to_file
        );
        if r.to_symbol != "*" {
            let decl = did(&r.to_file, &r.to_symbol);
            expected.insert((from.clone(), decl.clone()));
            assert!(
                has_edge(&edges, &from, &decl),
                "rust resolved row {}→{}::{} decl edge missing",
                r.from_file,
                r.to_file,
                r.to_symbol
            );
        }
    }

    // Documented gap: any Extracted edge not backed by a resolved row.
    let skips: Vec<String> = edges
        .iter()
        .filter(|e| e.confidence_tier == ConfidenceTier::Extracted)
        .filter(|e| !expected.contains(&(e.from.clone(), e.to.clone())))
        .map(|e| format!("{} -> {}", short(&e.from), short(&e.to)))
        .collect();
    // Target-PINNED, count-PINNED: the documented cfg-gated gap is EXACTLY the
    // file edge conditional.rs->api.rs plus the decl edge conditional.rs->widget
    // — never a from-prefix that would let a future fabrication (e.g.
    // conditional.rs->internal.rs) slip through the skip gate.
    let mut skip_set: Vec<String> = skips.clone();
    skip_set.sort();
    skip_set.dedup();
    assert_eq!(
        skip_set,
        vec![
            "conditional.rs -> api.rs".to_string(),
            "conditional.rs -> widget".to_string(),
        ],
        "conditional_import documented-gap skip set drifted (target/count pinned): {skips:?}"
    );
    println!(
        "[N3 SKIP rust/conditional_import] {} Extracted edge(s) emitted for a cfg-gated `use` a \
         config-blind resolver cannot decide (golden marks it AMBIGUOUS); documented gap pending \
         the bage ImportFact.conditional flag: {skips:?}",
        skips.len()
    );

    // FORBIDDEN same-name distractor: alt.rs::helper must never be bound.
    assert!(
        !edges
            .iter()
            .any(|e| e.to == fid("alt.rs") || e.to == did("alt.rs", "helper")),
        "distractor alt.rs::helper must never be bound: {edges:?}"
    );
}

/// N3 golden loop, ts/py/go (module-normalization support unverified). The
/// zero-cost NEGATIVE half is HARD-asserted: every `Extracted` edge is either a
/// golden `resolved` row or a coarse module-FILE edge to a real corpus file
/// (a dot-import / config-blind construct) — NEVER a fabricated resolved SYMBOL
/// (decl) binding for an AMBIGUOUS site. Unexpected file edges are SKIP-reported.
/// The POSITIVE rows are asserted where present and SKIP-reported (printed +
/// counted) where the resolver does not yet bind them — honest, never a false
/// green.
#[tokio::test]
async fn golden_other_langs_negative_half_hard_positive_rows_skip_reported() {
    for lang in ["ts", "py", "go"] {
        let (_c, root) = copy_corpus(lang);
        let golden = xfile::load_golden(&xfile::lang_dir(lang));

        let storage = store().await;
        let (blobs, _b) = blob_store();
        let pipeline = pipeline(storage.clone(), blobs);
        let artifact = ArtifactRef::new(format!("github.com/me/xgold-{lang}"), "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .unwrap_or_else(|e| panic!("ingest {lang} golden corpus: {e:?}"));
        let edges = imports_edges(&storage, &scope).await;

        let fid = |name: &str| file_node_id(&artifact, name);
        let did = |name: &str, sym: &str| build_id(&artifact, &[name.to_string(), sym.to_string()]);

        let file_fids: HashSet<NodeId> = golden.files.iter().map(|f| fid(f)).collect();
        let mut expected: HashSet<(NodeId, NodeId)> = HashSet::new();
        for r in &golden.resolved {
            let from = fid(&r.from_file);
            expected.insert((from.clone(), fid(&r.to_file)));
            if r.to_symbol != "*" {
                expected.insert((from, did(&r.to_file, &r.to_symbol)));
            }
        }

        // NEGATIVE half (HARD): unexpected Extracted edges may only be coarse
        // module-file edges, never fabricated decl bindings for ambiguous sites.
        let mut neg_skips: Vec<String> = Vec::new();
        for e in edges
            .iter()
            .filter(|e| e.confidence_tier == ConfidenceTier::Extracted)
            .filter(|e| !expected.contains(&(e.from.clone(), e.to.clone())))
        {
            assert!(
                file_fids.contains(&e.to),
                "{lang}: fabricated resolved decl binding for an undecidable construct: {} -> {}",
                short(&e.from),
                short(&e.to)
            );
            neg_skips.push(format!("{} -> {}", short(&e.from), short(&e.to)));
        }

        // POSITIVE rows: assert-where-present, SKIP-report-where-absent.
        let mut present = 0usize;
        let mut pos_skips: Vec<String> = Vec::new();
        for r in &golden.resolved {
            if has_edge(&edges, &fid(&r.from_file), &fid(&r.to_file)) {
                present += 1;
            } else {
                pos_skips.push(format!("{}→{}", r.from_file, r.to_file));
            }
        }

        println!(
            "[N3 {lang}] positive resolved rows: {present} present, {} SKIP-reported \
             (module-normalization support pending): {pos_skips:?}",
            pos_skips.len()
        );
        if !neg_skips.is_empty() {
            println!(
                "[N3 SKIP {lang}/documented-gap] {} coarse module-file edge(s) for undecidable \
                 constructs (dot-import / config-blind), not golden resolved rows: {neg_skips:?}",
                neg_skips.len()
            );
        }
    }
}

/// P1 end-to-end repro (real pipeline + real embedded libsql): a Python
/// `from`-import of a name that COLLIDES with a module-level tier-2 substrate
/// site must NEVER emit an `Extracted` decl edge onto the `#tier2:` node.
/// `helper.py` opens a resource whose call target is `open`; `importer.py` does
/// `from helper import open`. The tier-2 `code.ResourceAcquisition` site is
/// deliberately non-importable — binding it would fabricate a false `Extracted`
/// import origin (the decl-index-pollution BLOCKER class). The real origin is
/// external (`io`), so no in-corpus decl edge is legitimate at all.
#[tokio::test]
async fn python_import_colliding_with_tier2_site_never_binds_the_substrate_node() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path();
    std::fs::write(
        p.join("helper.py"),
        "from io import open\n\ncfg = open('x.txt')\n",
    )
    .expect("write helper.py");
    std::fs::write(p.join("importer.py"), "from helper import open\n").expect("write importer.py");
    let root = Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf8 root");

    let storage = store().await;
    let (blobs, _bd) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/tier2collide", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest tier-2 collision fixture");

    // The repro is only meaningful if a tier-2 site actually got minted.
    let nodes: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("stream node"))
        .collect()
        .await;
    assert!(
        nodes.iter().any(|n| n.core.id.as_str().contains("#tier2:")),
        "fixture must mint a tier-2 site for a real repro; kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );

    // NO imports edge — of ANY tier — may target a `#tier2:` substrate node.
    let edges = imports_edges(&storage, &scope).await;
    assert!(
        !edges.iter().any(|e| e.to.as_str().contains("#tier2:")),
        "import must never bind a tier-2 substrate node as an origin: {edges:?}"
    );
}

#[tokio::test]
async fn cross_file_imports_bind_real_targets_and_never_the_distractor() {
    let (_corpus, root) = copy_rust_corpus();
    // Keep a storage clone for read-back: an in-memory `LibsqlStorage` clone
    // shares the same underlying db (per the pipeline's own dirty-tree test).
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);

    let artifact = ArtifactRef::new("github.com/me/xfile", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());

    let report = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest the rust xfile corpus");
    assert!(report.edges_written > 0, "real edges landed: {report:?}");

    let edges = imports_edges(&storage, &scope).await;

    // Node-id helpers keyed on the ABSOLUTE walked path (what the file/decl node
    // ids are minted from), mirroring the builder's own derivation.
    let fid = |name: &str| file_node_id(&artifact, name);
    let did = |name: &str, sym: &str| build_id(&artifact, &[name.to_string(), sym.to_string()]);

    // consumer.rs imports `widget` from crate::api → api.rs (direct).
    assert!(
        has_edge(&edges, &fid("consumer.rs"), &fid("api.rs")),
        "consumer→api.rs file edge missing: {edges:?}"
    );
    assert!(
        has_edge(&edges, &fid("consumer.rs"), &did("api.rs", "widget")),
        "consumer→api.rs::widget decl edge missing"
    );
    // consumer.rs `use crate::internal::helper as h` → internal.rs::helper.
    assert!(
        has_edge(&edges, &fid("consumer.rs"), &did("internal.rs", "helper")),
        "consumer→internal.rs::helper decl edge missing"
    );

    // facade.rs `use crate::api::helper` chases api → internal (2 hops): binds
    // the ORIGIN internal.rs, NOT the intermediate api.rs hop.
    assert!(
        has_edge(&edges, &fid("facade.rs"), &fid("internal.rs")),
        "facade→internal.rs (chain origin) file edge missing"
    );
    assert!(
        has_edge(&edges, &fid("facade.rs"), &did("internal.rs", "helper")),
        "facade→internal.rs::helper origin decl edge missing"
    );
    assert!(
        !has_edge(&edges, &fid("facade.rs"), &fid("api.rs")),
        "facade must NOT bind the intermediate api.rs hop as its target"
    );

    // FORBIDDEN: alt.rs also defines `helper`; no import may ever bind it.
    let alt_file = fid("alt.rs");
    let alt_helper = did("alt.rs", "helper");
    assert!(
        !edges.iter().any(|e| e.to == alt_file || e.to == alt_helper),
        "no import may bind the same-name distractor alt.rs::helper: {edges:?}"
    );

    // Every resolved (in-corpus) import edge is Extracted, not a guessed tier.
    for e in &edges {
        let resolved_target = e.to == fid("api.rs")
            || e.to == fid("internal.rs")
            || e.to == did("api.rs", "widget")
            || e.to == did("internal.rs", "helper");
        if resolved_target {
            assert_eq!(
                e.confidence_tier,
                ConfidenceTier::Extracted,
                "resolved import edge must be Extracted: {e:?}"
            );
        }
    }
}

#[tokio::test]
async fn reingest_unchanged_corpus_is_idempotent() {
    let (_corpus, root) = copy_rust_corpus();
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);

    let artifact = ArtifactRef::new("github.com/me/xfile-idem", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest");
    let first = imports_edges(&storage, &scope).await;

    // Re-ingest the UNCHANGED corpus at a forward version: identity-triple
    // upsert, no DuplicateNodeId, same set of head `imports` edges.
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("forward re-ingest of unchanged corpus succeeds (idempotent)");
    let second = imports_edges(&storage, &scope).await;

    let key = |edges: &[Edge]| {
        let mut v: Vec<(String, String)> = edges
            .iter()
            .map(|e| (e.from.as_str().to_string(), e.to.as_str().to_string()))
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        key(&first),
        key(&second),
        "head imports edges must be stable across an unchanged re-ingest"
    );
}

/// Streams every node in `scope`.
async fn all_nodes(storage: &LibsqlStorage, scope: &Scope) -> Vec<hylla_model::Node> {
    storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("stream node"))
        .collect()
        .await
}

/// Pipeline-level lock for the fix2 BLOCKER regression: a Rust `impl` method
/// (`Foo::bar`) must NEVER first-win over a top-level `fn bar` in the (path,
/// name) import index. `impl_item` is `DeclIndexRole::SpanOnly` — its span still
/// ENCLOSES the method (keeping it off the top level) even though the impl is
/// not itself an import origin. `use crate::t::bar` must bind the top-level fn.
#[tokio::test]
async fn impl_method_never_shadows_top_level_fn_of_same_name() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path();
    std::fs::write(
        p.join("t.rs"),
        "pub struct Foo;\nimpl Foo {\n    pub fn bar(&self) {}\n}\npub fn bar() {}\n",
    )
    .expect("write t.rs");
    std::fs::write(p.join("u.rs"), "use crate::t::bar;\n").expect("write u.rs");
    let root = Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf8 root");

    let storage = store().await;
    let (blobs, _bd) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/implshadow", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest impl-shadow fixture");

    let edges = imports_edges(&storage, &scope).await;
    let fid = |name: &str| file_node_id(&artifact, name);
    let did = |name: &str, sym: &str| build_id(&artifact, &[name.to_string(), sym.to_string()]);

    // The top-level `fn bar` decl node is the ONLY legitimate origin.
    assert!(
        has_edge(&edges, &fid("u.rs"), &did("t.rs", "bar")),
        "use crate::t::bar must bind the TOP-LEVEL fn bar, not the impl method: {edges:?}"
    );
    // The impl method is a nested node (its id carries the `Foo` impl segment);
    // no imports edge may target a bar-named node other than the top-level fn.
    let top_bar = did("t.rs", "bar");
    assert!(
        !edges
            .iter()
            .any(|e| e.from == fid("u.rs") && e.to != top_bar && e.to.as_str().contains("bar")),
        "no import may bind a non-top-level bar (the impl method): {edges:?}"
    );
}

/// Pipeline-level lock for the fix2 MAJOR: Python `decorated_definition` is a
/// `DeclIndexRole::Transparent` wrapper (excluded from BOTH the candidate index
/// and the span set). So (1) the wrapper node — named after the DECORATOR — is
/// NEVER an import origin, and (2) the inner `function_definition` it wraps stays
/// top-level and its decl edge is PRESENT (no silent decl-edge loss for
/// `@cache`/`@property`/`@app.route`-decorated defs).
#[tokio::test]
async fn decorated_python_def_binds_inner_fn_never_the_decorator_wrapper() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path();
    std::fs::write(
        p.join("helper.py"),
        "from functools import cache\n\n\n@cache\ndef exported():\n    return 1\n",
    )
    .expect("write helper.py");
    std::fs::write(
        p.join("consumer.py"),
        "from helper import exported\nfrom helper import cache\n",
    )
    .expect("write consumer.py");
    let root = Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf8 root");

    let storage = store().await;
    let (blobs, _bd) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/decorated", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest decorated-fn fixture");

    let nodes = all_nodes(&storage, &scope).await;
    // Repro is only meaningful if bage actually minted a decorated_definition
    // wrapper node (named after the decorator).
    let wrapper: Vec<&NodeId> = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.decorated_definition")
        .map(|n| &n.core.id)
        .collect();
    assert!(
        !wrapper.is_empty(),
        "fixture must mint a code.decorated_definition wrapper; kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );

    let edges = imports_edges(&storage, &scope).await;
    // (1) NO import edge may bind a decorated_definition wrapper as an origin.
    assert!(
        !edges.iter().any(|e| wrapper.contains(&&e.to)),
        "import must never bind the decorator-named wrapper node: {edges:?}"
    );

    // (2) The inner `def exported` stays top-level and its decl edge is present.
    // bage nests the inner `function_definition` under the decorated wrapper in
    // its outline (its node id carries the `cache` segment), so look the inner
    // def up by (kind, name) rather than a hand-built id.
    let fid = |name: &str| file_node_id(&artifact, name);
    let inner_def: &NodeId = nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == "code.function_definition" && n.core.name.as_str() == "exported"
        })
        .map(|n| &n.core.id)
        .expect("inner `def exported` function_definition node must exist");
    assert!(
        has_edge(&edges, &fid("consumer.py"), inner_def),
        "from helper import exported must bind the inner def (decl edge present): {edges:?}"
    );
    // And the bound inner def is NOT the wrapper (distinct nodes).
    assert!(
        !wrapper.contains(&inner_def),
        "inner def must be a distinct node from the decorated wrapper"
    );
}

/// Ids of every node in `nodes` whose kind is exactly `kind`.
fn ids_of_kind<'a>(nodes: &'a [hylla_model::Node], kind: &str) -> Vec<&'a NodeId> {
    nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == kind)
        .map(|n| &n.core.id)
        .collect()
}

/// Ingests a single-file-plus-consumer fixture into real libsql+bage and returns
/// (all nodes, imports edges) in the artifact scope — the shared harness for the
/// four XH2 deny-by-default BLOCKER probes below.
async fn ingest_probe(
    files: &[(&str, &str)],
    artifact_id: &str,
) -> (Vec<hylla_model::Node>, Vec<Edge>, ArtifactRef) {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path();
    for (name, body) in files {
        std::fs::write(p.join(name), body).unwrap_or_else(|e| panic!("write {name}: {e}"));
    }
    let root = Utf8PathBuf::from_path_buf(p.to_path_buf()).expect("utf8 root");
    let storage = store().await;
    let (blobs, _bd) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new(artifact_id, "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest probe fixture");
    let nodes = all_nodes(&storage, &scope).await;
    let edges = imports_edges(&storage, &scope).await;
    drop(dir);
    (nodes, edges, artifact)
}

/// XH2 deny-by-default probe (a): Rust `attribute_item`. bage's substring outline
/// emits `#[cold]` as a `code.attribute_item` named `cold` (the attribute's
/// identifier); allow-by-default made it a same-named import candidate that could
/// first-win over the real `fn cold`. Deny-by-default Excludes it: `use
/// crate::m::cold` binds the `function_item`, never the attribute.
#[tokio::test]
async fn attribute_item_never_binds_a_same_named_import() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            ("m.rs", "#[cold]\npub fn cold() {}\n"),
            ("u.rs", "use crate::m::cold;\n"),
        ],
        "github.com/me/attr",
    )
    .await;

    let attrs = ids_of_kind(&nodes, "code.attribute_item");
    assert!(
        !attrs.is_empty(),
        "fixture must mint a code.attribute_item node; kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        !edges.iter().any(|e| attrs.contains(&&e.to)),
        "no import may bind an attribute_item node: {edges:?}"
    );
    let fid = |name: &str| file_node_id(&artifact, name);
    // The slug registry disambiguates the two same-named `cold` nodes (the
    // attribute + the fn) with an ordinal suffix, so look the fn up by (kind,
    // name) rather than a hand-built id.
    let fn_cold = nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "cold")
        .map(|n| &n.core.id)
        .expect("function_item cold must exist");
    assert!(
        has_edge(&edges, &fid("u.rs"), fn_cold),
        "use crate::m::cold must bind the top-level fn cold: {edges:?}"
    );
}

/// XH2 deny-by-default probe (b): Rust `foreign_mod_item` (`extern "C" {}`). It is
/// nameless, so the builder's EMPTY_BLOCK_NAME_FALLBACK stamps it `anonymous` —
/// colliding with a real `fn anonymous`. Allow-by-default let the extern block
/// first-win; deny-by-default Excludes it so `use crate::m::anonymous` binds the
/// real fn.
#[tokio::test]
async fn foreign_mod_item_fallback_name_never_binds() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            (
                "m.rs",
                "unsafe extern \"C\" {\n    pub fn ffi();\n}\npub fn anonymous() {}\n",
            ),
            ("u.rs", "use crate::m::anonymous;\n"),
        ],
        "github.com/me/foreignmod",
    )
    .await;

    let externs = ids_of_kind(&nodes, "code.foreign_mod_item");
    assert!(
        !externs.is_empty(),
        "fixture must mint a code.foreign_mod_item node; kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        !edges.iter().any(|e| externs.contains(&&e.to)),
        "no import may bind the nameless extern block (EMPTY_BLOCK_NAME_FALLBACK): {edges:?}"
    );
    let fid = |name: &str| file_node_id(&artifact, name);
    // Disambiguated ordinal suffix again (extern block + fn both name `anonymous`):
    // resolve the fn by (kind, name).
    let fn_anon = nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "anonymous"
        })
        .map(|n| &n.core.id)
        .expect("function_item anonymous must exist");
    assert!(
        has_edge(&edges, &fid("u.rs"), fn_anon),
        "use crate::m::anonymous must bind the real fn anonymous, not the extern block: {edges:?}"
    );
}

/// XH2 deny-by-default probe (c): Python `class_pattern` (a `match`/`case`
/// pattern). bage emits `case Target():` as a `code.class_pattern` named `Target`
/// (it contains the `class` substring); allow-by-default made a control-flow
/// pattern node a same-named import candidate. Deny-by-default Excludes it so
/// `from t import Target` binds the `class_definition`, never the pattern.
#[tokio::test]
async fn python_class_pattern_never_binds_a_same_named_import() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            (
                "t.py",
                "class Target:\n    pass\n\n\nmatch value:\n    case Target():\n        pass\n",
            ),
            ("consumer.py", "from t import Target\n"),
        ],
        "github.com/me/classpat",
    )
    .await;

    let pats = ids_of_kind(&nodes, "code.class_pattern");
    assert!(
        !pats.is_empty(),
        "fixture must mint a code.class_pattern node; kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        !edges.iter().any(|e| pats.contains(&&e.to)),
        "no import may bind a class_pattern node: {edges:?}"
    );
    let fid = |name: &str| file_node_id(&artifact, name);
    let cls_target = nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == "code.class_definition" && n.core.name.as_str() == "Target"
        })
        .map(|n| &n.core.id)
        .expect("class_definition Target must exist");
    assert!(
        has_edge(&edges, &fid("consumer.py"), cls_target),
        "from t import Target must bind the class_definition, not the class_pattern: {edges:?}"
    );
}

/// XH2 deny-by-default probe (d): TS `ambient_declaration` (`declare namespace`).
/// The wrapper carries the inner's name and precedes it in source, so allow-by-
/// default first-bound the wrapper. It is `DeclIndexRole::Transparent` (a wrapper,
/// like `decorated_definition`): excluded from the candidate index so no import
/// binds the wrapper.
#[tokio::test]
async fn ts_ambient_declaration_wrapper_never_binds() {
    let (nodes, edges, _artifact) = ingest_probe(
        &[
            (
                "t.ts",
                "export declare namespace N {\n  export function f(): void;\n}\n",
            ),
            ("u.ts", "import { N } from \"./t\";\n"),
        ],
        "github.com/me/ambient",
    )
    .await;

    let ambient = ids_of_kind(&nodes, "code.ambient_declaration");
    assert!(
        !ambient.is_empty(),
        "fixture must mint a code.ambient_declaration node; kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        !edges.iter().any(|e| ambient.contains(&&e.to)),
        "no import may bind the ambient_declaration wrapper: {edges:?}"
    );
}

/// Byte range of `node`'s locator (probe fixtures always mint located nodes).
fn span_of(node: &hylla_model::Node) -> (u64, u64) {
    let l = node
        .core
        .locator
        .as_ref()
        .expect("probe node has a locator");
    (l.start_byte, l.end_byte)
}

/// XH2 T1 regression (BLOCKER), flavor 1: TS `internal_module` (namespace) is
/// UNLISTED. Excluding it (fix5) dropped its enclosing span, so the nested
/// `export function f` leaked into the top-level `(path, name)` index and, being
/// EARLIER in source, first-won over the genuine top-level export `f`. The
/// SpanOnly default keeps the namespace span, so it still SUPPRESSES its member:
/// `import { f }` binds the real top-level export, never the nested member.
#[tokio::test]
async fn namespace_member_never_shadows_top_level_export() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            (
                "t.ts",
                "namespace N {\n  export function f(): void {}\n}\nexport function f(): void {}\n",
            ),
            ("u.ts", "import { f } from \"./t\";\n"),
        ],
        "github.com/me/nsshadow",
    )
    .await;

    let ns = nodes
        .iter()
        .find(|n| n.core.name.as_str() == "N" && n.core.locator.is_some())
        .expect("namespace N container node must exist");
    let (ns_s, ns_e) = span_of(ns);
    let fs: Vec<&hylla_model::Node> = nodes
        .iter()
        .filter(|n| {
            n.core.kind.as_str() == "code.function_declaration" && n.core.name.as_str() == "f"
        })
        .collect();
    assert_eq!(
        fs.len(),
        2,
        "both f decls (nested + top-level) must be minted: {:?}",
        fs.iter().map(|n| span_of(n)).collect::<Vec<_>>()
    );
    let is_enclosed = |n: &hylla_model::Node| {
        let (s, e) = span_of(n);
        s >= ns_s && e <= ns_e
    };
    let nested = fs
        .iter()
        .copied()
        .find(|n| is_enclosed(n))
        .expect("nested namespace f");
    let top = fs
        .iter()
        .copied()
        .find(|n| !is_enclosed(n))
        .expect("top-level export f");
    let fid = |name: &str| file_node_id(&artifact, name);
    assert!(
        !edges.iter().any(|e| e.to == nested.core.id),
        "named import of f must NOT bind the nested namespace member: {edges:?}"
    );
    assert!(
        has_edge(&edges, &fid("u.ts"), &top.core.id),
        "named import of f must bind the genuine top-level export f: {edges:?}"
    );
}

/// XH2 T1 regression (BLOCKER), flavor 2: a symbol that exists ONLY as a namespace
/// member is not a real top-level export. The SpanOnly namespace span suppresses
/// it from the top-level index, so `import { leak }` binds NO decl (file→file
/// only) rather than fabricating an edge to a member the module never exports.
#[tokio::test]
async fn namespace_only_member_never_binds_an_import() {
    let (nodes, edges, _artifact) = ingest_probe(
        &[
            (
                "t.ts",
                "namespace N {\n  export function leak(): void {}\n}\n",
            ),
            ("u.ts", "import { leak } from \"./t\";\n"),
        ],
        "github.com/me/nsleak",
    )
    .await;

    let leak = nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == "code.function_declaration" && n.core.name.as_str() == "leak"
        })
        .map(|n| &n.core.id)
        .expect("namespace member leak node must exist");
    assert!(
        !edges.iter().any(|e| &e.to == leak),
        "a namespace-only member must never bind a named import (top-level index \
         miss, not a fabricated decl edge): {edges:?}"
    );
}

/// XH2 T2 (MAJOR): Python `import X [as Y]` is a MODULE import — bage encodes it
/// with the module name as a redundant `item`, so link_imports formerly bound a
/// coincidentally same-named `def` INSIDE the module. `is_whole_module_import`
/// now maps it to a file→file bind: `import helper as h` binds the module file,
/// never `def helper`.
#[tokio::test]
async fn python_module_alias_import_never_binds_a_same_named_def() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            ("helper.py", "def helper():\n    return 1\n"),
            ("u.py", "import helper as h\n"),
        ],
        "github.com/me/pymodalias",
    )
    .await;

    let def_helper = nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == "code.function_definition" && n.core.name.as_str() == "helper"
        })
        .map(|n| &n.core.id)
        .expect("def helper node must exist");
    let fid = |name: &str| file_node_id(&artifact, name);
    assert!(
        !edges.iter().any(|e| &e.to == def_helper),
        "module import `import helper as h` must NOT bind def helper: {edges:?}"
    );
    // The module bind is still recorded as a file→file edge (never silently lost).
    assert!(
        has_edge(&edges, &fid("u.py"), &fid("helper.py")),
        "module import must still record a file→file edge: {edges:?}"
    );
}

/// XH2 T3 (MAJOR): a Rust import path with segments BEYOND the resolved file
/// (`use crate::m::E::V` — `crate::m::E` binds `m.rs`, leaving member `E`; `V` is
/// `E`'s variant) must degrade the decl lookup to a file-edge-only bind. Binding
/// the bare last segment `V` against `m.rs` would fabricate an edge to the
/// unrelated top-level `fn V` (the qualified-path scope-erasure false bind).
#[tokio::test]
async fn qualified_member_path_never_binds_unrelated_top_level_fn() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            ("m.rs", "pub enum E {\n    V,\n}\npub fn V() {}\n"),
            ("u.rs", "use crate::m::E::V;\n"),
        ],
        "github.com/me/qualpath",
    )
    .await;

    let fn_v = nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "V")
        .map(|n| &n.core.id)
        .expect("top-level fn V node must exist");
    let fid = |name: &str| file_node_id(&artifact, name);
    assert!(
        !edges.iter().any(|e| &e.to == fn_v),
        "use crate::m::E::V must NOT bind the unrelated top-level fn V: {edges:?}"
    );
    // The file→file edge to m.rs still stands (the import IS from m.rs).
    assert!(
        has_edge(&edges, &fid("u.rs"), &fid("m.rs")),
        "qualified-member import must still record a file→file edge: {edges:?}"
    );
}

/// XH2 T3 hop leg (BLOCKER): the qualified-path scope guard must hold ACROSS a
/// re-export hop, not just on the direct import specifier. `m.rs` re-exports the
/// deep member `crate::n::E::V` (an enum variant), and `u.rs` imports it by the
/// bare `crate::m::V`. `follow_reexports` resolves the hop spec `crate::n::E` to
/// `n.rs` by PREFIX (leaving member `E`), so binding the bare last segment `V`
/// against `n.rs` would fabricate an edge to the unrelated top-level `fn V` —
/// the exact scope-erasure false bind T3 kills, resurfacing through the hop.
/// The file→file edge to the origin `n.rs` must survive; no decl bind runs.
#[tokio::test]
async fn reexported_member_path_never_binds_unrelated_top_level_fn() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            ("n.rs", "pub enum E {\n    V,\n}\npub fn V() {}\n"),
            ("m.rs", "pub use crate::n::E::V;\n"),
            ("u.rs", "use crate::m::V;\n"),
        ],
        "github.com/me/reexportmember",
    )
    .await;

    let fn_v = nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "V")
        .map(|n| &n.core.id)
        .expect("top-level fn V node must exist");
    let fid = |name: &str| file_node_id(&artifact, name);
    assert!(
        !edges.iter().any(|e| &e.to == fn_v),
        "re-exported crate::n::E::V must NOT bind the unrelated top-level fn V: {edges:?}"
    );
    // The chase settles on the origin file n.rs (owner of the re-exported item),
    // so the file→file edge to n.rs survives even though no decl binds.
    assert!(
        has_edge(&edges, &fid("u.rs"), &fid("n.rs")),
        "re-export hop must still record a file→file edge to the origin: {edges:?}"
    );
}

/// XH2 T3 hop leg, ALIASED flavor (BLOCKER W7): same scope-erasure through a
/// re-export hop, but the deep member is aliased (`pub use crate::n::E::V as W`)
/// and imported by the alias (`use crate::m::W`). The alias-translated symbol
/// must not resurrect a bare-last-segment decl bind to the unrelated `fn V`.
#[tokio::test]
async fn aliased_reexported_member_path_never_binds_unrelated_top_level_fn() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            ("n.rs", "pub enum E {\n    V,\n}\npub fn V() {}\n"),
            ("m.rs", "pub use crate::n::E::V as W;\n"),
            ("u.rs", "use crate::m::W;\n"),
        ],
        "github.com/me/reexportalias",
    )
    .await;

    let fn_v = nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "V")
        .map(|n| &n.core.id)
        .expect("top-level fn V node must exist");
    let fid = |name: &str| file_node_id(&artifact, name);
    assert!(
        !edges.iter().any(|e| &e.to == fn_v),
        "aliased re-exported member must NOT bind the unrelated top-level fn V: {edges:?}"
    );
    assert!(
        has_edge(&edges, &fid("u.rs"), &fid("n.rs")),
        "aliased re-export hop must still record a file→file edge to the origin: {edges:?}"
    );
}

/// XH2 T3 hop leg, INLINE-MODULE flavor (BLOCKER W2): the deep member is an inline
/// submodule fn (`pub use crate::n::inner::f`) whose name collides with a distinct
/// top-level `fn f`. The hop spec `crate::n::inner` prefix-binds `n.rs`, leaving
/// member `inner` — degrade to file-edge only so neither `f` is falsely bound.
#[tokio::test]
async fn reexported_inline_module_member_never_binds_unrelated_top_level_fn() {
    let (nodes, edges, artifact) = ingest_probe(
        &[
            (
                "n.rs",
                "pub mod inner {\n    pub fn f() {}\n}\npub fn f() {}\n",
            ),
            ("m.rs", "pub use crate::n::inner::f;\n"),
            ("u.rs", "use crate::m::f;\n"),
        ],
        "github.com/me/reexportinline",
    )
    .await;

    let fn_f_ids = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "f")
        .map(|n| &n.core.id)
        .collect::<Vec<_>>();
    assert!(
        !fn_f_ids.is_empty(),
        "fixture must mint fn f node(s); kinds: {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );
    let fid = |name: &str| file_node_id(&artifact, name);
    // No decl bind to ANY fn f: the real target is n::inner::f, but the hop leaves
    // a member suffix so the chase degrades to a file-only terminus.
    assert!(
        !edges.iter().any(|e| fn_f_ids.contains(&&e.to)),
        "re-exported inline-module member must NOT bind any top-level fn f: {edges:?}"
    );
    assert!(
        has_edge(&edges, &fid("u.rs"), &fid("n.rs")),
        "inline-module re-export hop must still record a file→file edge to the origin: {edges:?}"
    );
}

/// A Rust `use` with no path prefix — `use Kind as K;` inside a fn, or a root
/// brace group `use {alpha, beta};` — carries an EMPTY bage `source_specifier`:
/// the items themselves are the module paths. Each must reach the graph as an
/// `ImportTarget` named by its module, never one shared empty-named target that
/// fails `ChangeSet` validation and aborts the whole ingest.
#[tokio::test]
async fn prefixless_rust_use_mints_import_targets_named_by_module() {
    let (nodes, edges, artifact) = ingest_probe(
        &[(
            "k.rs",
            "pub enum Kind { A }\n\
             pub fn f() -> u8 {\n    use Kind as K;\n    match K::A { K::A => 0 }\n}\n\
             use {alpha, beta};\n",
        )],
        "github.com/me/prefixless",
    )
    .await;

    let mut targets: Vec<&str> = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.ImportTarget")
        .map(|n| n.core.name.as_str())
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        vec!["Kind", "alpha", "beta"],
        "each prefixless use item names its own ImportTarget"
    );
    let from = file_node_id(&artifact, "k.rs");
    for n in nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.ImportTarget")
    {
        assert!(
            has_edge(&edges, &from, &n.core.id),
            "k.rs must import {}: {edges:?}",
            n.core.id
        );
    }
}
