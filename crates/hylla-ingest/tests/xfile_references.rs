//! XH3 acceptance: drive the corpus-level decl→decl `references` pass through a
//! REAL ingest of the cross-file golden corpora into real embedded libsql, and
//! lock its emitted edges against the never-guess contract.
//!
//! Golden-driven (X0): every assertion reads `expected.json`'s `references`
//! section — `resolved` rows are the decidable body-use edges, `forbidden` rows
//! are the endpoints the pass must NEVER emit (shadowed locals, same-name
//! distractors, AMBIGUOUS-site decls). The wave-1 falsifier proved the OLD
//! `short()` + `HashSet` set-collapse could hide a fabricated edge whose leaf
//! names happened to match a legit pair; here the Rust set is pinned on FULL
//! node ids (no leaf collapse) with PER-EDGE field asserts (from, to,
//! relation_kind, tier, algo_provenance), and TS/Go/Py get their `forbidden`
//! half HARD-asserted with positives SKIP-reported (AF10 module normalization).
//!
//! Three probe tests reproduce the wave-1 executed counterexamples as REAL
//! pipeline runs and lock that bage v0.8.1's occurrence-stream purity kills them:
//! a qualified-path collision, a fn-body-only `use`, and the intended recursive
//! self-reference drop.
//!
//! Corpora are copied into (or written to) a NON-git tempdir first: ingesting an
//! in-repo path would trip the dirty-tree guard.

use std::collections::HashSet;

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::builder::build_id;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, NodeId, NodeQuery, Scope, Snapshot,
};
use hylla_storage_libsql::LibsqlStorage;
use tempfile::TempDir;

// `allow(dead_code)`: the shared golden schema exposes fields (language, notes,
// edge kind/alias/glob, site/reason, reference `note`) this consumer does not
// read but the corpus integrity loader does — same pattern as `xfile_ingest.rs`.
#[allow(dead_code)]
#[path = "xfile_fixtures.rs"]
mod xfile;

/// XH3 provenance stamp — the private `REFERENCES_PROVENANCE` const in
/// `code.rs`. Asserted per-edge so a stale/mixed `IMPORTS_PROVENANCE` regression
/// (which would conflate body USES with file-level `imports`) fails loud.
const REFERENCES_PROVENANCE: &str = "hylla-ingest.xfile_references@0.1.0";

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
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    (FsBlobStore::new(root), dir)
}

/// Copies a language corpus (all source files, skipping `expected.json`) into a
/// fresh non-git tempdir the ingest can walk.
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

/// Writes an inline `(rel-path, source)` corpus into a fresh non-git tempdir —
/// used by the probe tests that reproduce the wave-1 fabrication counterexamples
/// without polluting the golden corpus inventory.
fn write_corpus(files: &[(&str, &str)]) -> (TempDir, Utf8PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    for (rel, src) in files {
        let path = dir.path().join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(&path, src).expect("write fixture");
    }
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 root");
    (dir, root)
}

/// Streams every `references` edge in `scope`.
async fn references_edges(storage: &LibsqlStorage, scope: &Scope) -> Vec<Edge> {
    storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec!["references".into()],
            ..Default::default()
        })
        .map(|r| r.expect("stream edge"))
        .collect()
        .await
}

/// Streams every `imports` edge in `scope` — the file→file / name→decl edges the
/// XH2 pass emits. Used by the ambiguous-target lock to prove the FILE edge
/// survives when the decl edge is (correctly) suppressed.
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

/// Ingests an inline `write_corpus` set and returns its `references` edges + the
/// (dropped) root + artifact — the probe-test shape, factored so the XH3 honesty
/// locks share one real-pipeline path.
async fn ingest_inline(
    artifact_id: &str,
    files: &[(&str, &str)],
) -> (LibsqlStorage, Vec<Edge>, Utf8PathBuf, ArtifactRef) {
    // `_c` holds the corpus tempdir alive through the ingest; the DB is in-memory
    // libsql and does not reference the files afterward, so dropping it at return
    // (like `ingest_corpus`) is safe.
    let (_c, root) = write_corpus(files);
    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new(artifact_id, "main").unwrap();
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .unwrap_or_else(|e| panic!("ingest {artifact_id}: {e:?}"));
    let scope = Scope::Artifact(artifact.clone());
    let edges = references_edges(&storage, &scope).await;
    (storage, edges, root, artifact)
}

/// Collects every node id present in `scope` (endpoints must be REAL in-corpus
/// decls — a reference never dangles).
async fn scope_node_ids(storage: &LibsqlStorage, scope: &Scope) -> HashSet<NodeId> {
    storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("stream node").core.id)
        .collect()
        .await
}

/// Ingests a copied language corpus and returns its `references` edges, the
/// corpus node-id set, the (now-dropped) root path (still a valid `build_id`
/// key), and the artifact.
async fn ingest_corpus(
    lang: &str,
    artifact_id: &str,
) -> (Vec<Edge>, HashSet<NodeId>, Utf8PathBuf, ArtifactRef) {
    let (_c, root) = copy_corpus(lang);
    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new(artifact_id, "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .unwrap_or_else(|e| panic!("ingest {lang} references corpus: {e:?}"));
    let edges = references_edges(&storage, &scope).await;
    let node_ids = scope_node_ids(&storage, &scope).await;
    (edges, node_ids, root, artifact)
}

/// `(file, decl)` → decl node id, keyed exactly as ingest stamps them (absolute
/// corpus path + symbol — mirrors the `did` helper in `xfile_ingest.rs`).
fn decl_id(artifact: &ArtifactRef, root: &Utf8PathBuf, file: &str, decl: &str) -> NodeId {
    build_id(
        artifact,
        &[root.join(file).as_str().to_string(), decl.to_string()],
    )
}

/// Per-edge invariant every `references` edge must satisfy — the never-guess
/// boundary is "no edge", so an emitted edge is ALWAYS a concrete `Extracted`
/// decl→decl `references` binding with the XH3 provenance and no self-loop.
fn assert_edge_fields(e: &Edge, node_ids: &HashSet<NodeId>) {
    assert_eq!(
        e.confidence_tier,
        ConfidenceTier::Extracted,
        "reference edges are always Extracted: {e:?}"
    );
    assert_eq!(e.edge_family, EdgeFamily::DependsOn, "{e:?}");
    assert_eq!(e.relation_kind.as_deref(), Some("references"), "{e:?}");
    assert_eq!(
        e.algo_provenance.as_str(),
        REFERENCES_PROVENANCE,
        "references provenance must be distinct from IMPORTS_PROVENANCE: {e:?}"
    );
    assert_ne!(e.from, e.to, "no self reference: {e:?}");
    assert!(
        node_ids.contains(&e.from) && node_ids.contains(&e.to),
        "reference endpoints must be real in-corpus decls: {e:?}"
    );
}

/// HARD-asserts the golden `forbidden` rows: none of them may appear in `edges`.
/// A row with only `to_*` forbids any edge INTO that decl; only `from_*` forbids
/// any edge OUT of it; both forbid the exact pair.
///
/// TYPO FAIL-LOUD (gate-3 MINOR): every fully-specified forbidden endpoint's
/// DECL NAME must appear as a REAL decl somewhere in the ingested corpus. A
/// stale/typo'd row (`to_decl: "helper_typo"`) names a decl that exists NOWHERE,
/// matches no edge, and would otherwise pass VACUOUSLY forever. Name-membership
/// (not exact `(file, decl)` NodeId) is the right granularity: a legitimate
/// wrong-HOP forbidden row (`index.ts/make` — `make` is re-exported through
/// `index`, owned by `models.ts`, so no `index.ts/make` NODE exists) is a REAL
/// class to guard, yet its exact NodeId is absent; the decl name `make` IS a real
/// corpus decl, so the name check passes it while still catching a pure typo.
fn assert_forbidden_absent(
    edges: &[Edge],
    forbidden: &[xfile::ForbiddenReference],
    artifact: &ArtifactRef,
    root: &Utf8PathBuf,
    node_ids: &HashSet<NodeId>,
) {
    // Every real decl NAME in the corpus (last `/`-segment of a node id — decl
    // ids are `…/<abs-file-path>/<decl>`). A forbidden decl absent from this set
    // is a typo/stale row guarding nothing.
    let decl_names: HashSet<&str> = node_ids
        .iter()
        .filter_map(|id| id.as_str().rsplit('/').next())
        .collect();
    let check_name = |decl: &str, side: &str, reason: &str| {
        assert!(
            decl_names.contains(decl),
            "forbidden.{side} decl {decl:?} names no real in-corpus decl (typo/stale row): {reason}"
        );
    };
    for f in forbidden {
        if let (Some(_), Some(de)) = (&f.from_file, &f.from_decl) {
            check_name(de, "from", &f.reason);
        }
        if let (Some(_), Some(de)) = (&f.to_file, &f.to_decl) {
            check_name(de, "to", &f.reason);
        }
        let from = match (&f.from_file, &f.from_decl) {
            (Some(fi), Some(de)) => Some(decl_id(artifact, root, fi, de)),
            _ => None,
        };
        let to = match (&f.to_file, &f.to_decl) {
            (Some(fi), Some(de)) => Some(decl_id(artifact, root, fi, de)),
            _ => None,
        };
        for e in edges {
            let from_hit = from.as_ref().is_none_or(|x| &e.from == x);
            let to_hit = to.as_ref().is_none_or(|x| &e.to == x);
            assert!(
                !(from_hit && to_hit),
                "FORBIDDEN reference emitted ({}): {e:?}",
                f.reason
            );
        }
    }
}

/// The load-bearing XH3 lock: the Rust corpus emits EXACTLY the golden
/// `resolved` references (pinned on FULL node ids — no `short()` leaf collapse),
/// every `forbidden` endpoint is absent, and every emitted edge passes the
/// per-edge field invariant.
#[tokio::test]
async fn rust_references_match_golden_exactly() {
    let (edges, node_ids, root, artifact) = ingest_corpus("rust", "github.com/me/xref-rust").await;
    let golden = xfile::load_golden(&xfile::lang_dir("rust"));

    for e in &edges {
        assert_edge_fields(e, &node_ids);
    }
    assert_forbidden_absent(
        &edges,
        &golden.references.forbidden,
        &artifact,
        &root,
        &node_ids,
    );

    // EXACT set on FULL node ids: an extra fabricated edge whose endpoints share
    // leaf names with a legit pair can no longer collapse onto it (the wave-1
    // MAJOR). `want` is the golden `resolved` rows; `got` is what ingest emitted.
    let want: HashSet<(NodeId, NodeId)> = golden
        .references
        .resolved
        .iter()
        .map(|r| {
            (
                decl_id(&artifact, &root, &r.from_file, &r.from_decl),
                decl_id(&artifact, &root, &r.to_file, &r.to_decl),
            )
        })
        .collect();
    let got: HashSet<(NodeId, NodeId)> = edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone()))
        .collect();
    assert_eq!(
        got, want,
        "rust references set is pinned to the golden resolved rows (no fabrication): {edges:?}"
    );
    assert!(!want.is_empty(), "rust golden must carry resolved rows");
}

/// Same-name-in-two-files locks import-graph selection: `internal::helper` and
/// `alt::helper` share a NAME; a re-ingest is idempotent AND the reference still
/// binds by the `use` PATH, never name-globally onto the distractor.
#[tokio::test]
async fn rust_references_idempotent_and_bind_by_import_graph() {
    let (_c, root) = copy_corpus("rust");
    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/xref-rust-idem", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest");
    let first = references_edges(&storage, &scope).await;

    // Forward-only re-ingest of the UNCHANGED corpus (identity-triple upsert):
    // no DuplicateNodeId, and the resolved reference set is byte-stable.
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("idempotent re-ingest");
    let second = references_edges(&storage, &scope).await;

    let key = |edges: &[Edge]| -> HashSet<(NodeId, NodeId)> {
        edges
            .iter()
            .map(|e| (e.from.clone(), e.to.clone()))
            .collect()
    };
    assert_eq!(
        key(&first),
        key(&second),
        "re-ingest of the unchanged corpus yields the SAME references (idempotent)"
    );

    let did = |name: &str, sym: &str| decl_id(&artifact, &root, name, sym);
    assert!(
        key(&second).contains(&(did("consumer.rs", "run"), did("internal.rs", "helper"))),
        "reference binds by import path to internal::helper"
    );
    assert!(
        !key(&second)
            .iter()
            .any(|(_, to)| to == &did("alt.rs", "helper")),
        "same-name distractor alt::helper never bound"
    );
}

/// TS/Go/Py never-fabricate lock: the golden `forbidden` half is HARD-asserted
/// (distractors, AMBIGUOUS-site decls) and every emitted edge passes the
/// per-edge invariant; positive rows are SKIP-reported (module normalization is
/// AF10-partial for non-Rust — an honest SKIP, never a false green).
#[tokio::test]
async fn other_langs_references_forbidden_hard_positives_skip_reported() {
    for lang in ["ts", "go", "py"] {
        let (edges, node_ids, root, artifact) =
            ingest_corpus(lang, &format!("github.com/me/xref-{lang}")).await;
        let golden = xfile::load_golden(&xfile::lang_dir(lang));

        for e in &edges {
            assert_edge_fields(e, &node_ids);
        }
        assert_forbidden_absent(
            &edges,
            &golden.references.forbidden,
            &artifact,
            &root,
            &node_ids,
        );

        let printed: Vec<String> = edges
            .iter()
            .map(|e| format!("{} -> {}", e.from.as_str(), e.to.as_str()))
            .collect();
        println!(
            "[XH3 SKIP {lang}] {} references edge(s) emitted; forbidden half hard-asserted, \
             positives SKIP-reported (AF10 module normalization non-Rust): {printed:?}\n  \
             known_gaps: {:?}",
            edges.len(),
            golden.references.known_gaps
        );
    }
}

/// Wave-1 BLOCKER reproduced as a REAL pipeline run: a qualified-path call
/// (`crate::internal::helper()`) sitting beside an UNUSED `use crate::alt::helper`
/// used to fabricate a wrong-target `g → alt::helper` edge (the path-head name
/// collided with the import spelling). bage v0.8.1 purges path-position
/// identifiers from the occurrence stream, so no `ImportedName` occurrence
/// reaches the pass → ZERO reference edges. Locks the fix upstream + the
/// defense-in-depth same-file-decl guard behind it.
#[tokio::test]
async fn qualified_path_collision_emits_no_reference() {
    let (_c, root) = write_corpus(&[
        ("internal.rs", "pub fn helper() -> u32 { 1 }\n"),
        ("alt.rs", "pub fn helper() -> u32 { 99 }\n"),
        (
            "p8.rs",
            "use crate::alt::helper;\npub fn g() -> u32 { crate::internal::helper() }\n",
        ),
    ]);
    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/xref-qualcollide", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest qualified-collision corpus");
    let edges = references_edges(&storage, &scope).await;

    let alt_helper = decl_id(&artifact, &root, "alt.rs", "helper");
    assert!(
        !edges.iter().any(|e| e.to == alt_helper),
        "unused `use crate::alt::helper` must NEVER become a reference target: {edges:?}"
    );
    // The fully-qualified `crate::internal::helper()` call is a path-position use,
    // NOT an imported-name body use, so it emits nothing either → zero edges is
    // the v0.8.1 purity guarantee.
    assert!(
        edges.is_empty(),
        "no reference edge from a qualified-path collision corpus: {edges:?}"
    );
}

/// Wave-1 MAJOR reproduced: a fn-body `use crate::internal::helper;` whose symbol
/// is NEVER used used to fabricate a `g → internal::helper` edge (the import
/// statement's own path identifier landed inside the decl span). bage v0.8.1
/// drops import-declaration identifiers from occurrences → ZERO edges.
#[tokio::test]
async fn fn_body_use_only_emits_no_reference() {
    let (_c, root) = write_corpus(&[
        ("internal.rs", "pub fn helper() -> u32 { 1 }\n"),
        (
            "p3.rs",
            "pub fn g() -> u32 { use crate::internal::helper; 7 }\n",
        ),
    ]);
    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/xref-bodyuse", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest fn-body-use corpus");
    let edges = references_edges(&storage, &scope).await;

    assert!(
        edges.is_empty(),
        "an UNUSED fn-body `use` must fabricate no reference (import decl, not a body use): {edges:?}"
    );
}

/// Wave-1 MINOR locked as INTENDED behavior: a body use whose re-export chase
/// settles back on the SAME enclosing decl (`helper2` uses `fh`, a re-export
/// alias OF `helper2`) is dropped by `push_import_edge`'s `from==to` guard. A
/// self-loop carries no cross-file information — the drop is deliberate, not a
/// missed edge (documented on `link_references`).
#[tokio::test]
async fn self_reference_via_reexport_is_dropped() {
    let (_c, root) = write_corpus(&[
        (
            "internal2.rs",
            "use crate::facade2::fh;\npub fn helper2() -> u32 { fh() }\n",
        ),
        ("facade2.rs", "pub use crate::internal2::helper2 as fh;\n"),
    ]);
    let storage = store().await;
    let (blobs, _b) = blob_store();
    let pipeline = pipeline(storage.clone(), blobs);
    let artifact = ArtifactRef::new("github.com/me/xref-selfref", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("ingest self-reference corpus");
    let edges = references_edges(&storage, &scope).await;

    let helper2 = decl_id(&artifact, &root, "internal2.rs", "helper2");
    assert!(
        !edges.iter().any(|e| e.from == helper2 && e.to == helper2),
        "recursive self-reference is intentionally dropped (no from==to edge): {edges:?}"
    );
    assert!(
        edges.is_empty(),
        "the only candidate reference was the self-loop; nothing else should emit: {edges:?}"
    );
}

/// XH3 honesty (DL-57) — BLOCKER flattening FIXED upstream, BOTH DIRECTIONS,
/// Python. bage v0.8.2 scope-binds a fn-body `from m import x` to that fn only:
/// `g`'s body use of `helper` binds `ImportedName` (edge g→origin) while the
/// SIBLING `h`'s bare `helper` falls to `Undecidable` (NO edge from h). The
/// wave-1 fabrication was `h` inheriting g's scoped import.
#[tokio::test]
async fn flattening_py_sibling_fn_binds_only_scoped_use() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-pyflat",
        &[
            ("mod.py", "def helper():\n    return 1\n"),
            (
                "main.py",
                "def g():\n    from mod import helper\n    return helper()\n\ndef h():\n    return helper()\n",
            ),
        ],
    )
    .await;

    let g = decl_id(&artifact, &root, "main.py", "g");
    let h = decl_id(&artifact, &root, "main.py", "h");
    let helper = decl_id(&artifact, &root, "mod.py", "helper");
    assert!(
        edges.iter().any(|e| e.from == g && e.to == helper),
        "g's scoped body import STILL references mod.helper: {edges:?}"
    );
    assert!(
        !edges.iter().any(|e| e.from == h),
        "sibling h never inherits g's scoped import (Undecidable, no edge): {edges:?}"
    );
}

/// XH3 honesty (DL-57) — Rust twin of the flattening lock, BOTH DIRECTIONS. A
/// fn-body `use crate::internal::helper` binds to that fn's block scope: `g`'s
/// use references the origin, the sibling `h`'s bare `helper` does NOT.
#[tokio::test]
async fn flattening_rust_twin_binds_only_scoped_use() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-rsflat",
        &[
            ("internal.rs", "pub fn helper() -> u32 { 1 }\n"),
            (
                "consumer.rs",
                "pub fn g() -> u32 { use crate::internal::helper; helper() }\npub fn h() -> u32 { helper() }\n",
            ),
        ],
    )
    .await;

    let g = decl_id(&artifact, &root, "consumer.rs", "g");
    let h = decl_id(&artifact, &root, "consumer.rs", "h");
    let helper = decl_id(&artifact, &root, "internal.rs", "helper");
    assert!(
        edges.iter().any(|e| e.from == g && e.to == helper),
        "g's block-scoped use STILL references internal::helper: {edges:?}"
    );
    assert!(
        !edges.iter().any(|e| e.from == h),
        "sibling h never inherits g's block-scoped use (Undecidable, no edge): {edges:?}"
    );
}

/// XH3 honesty (DL-57) — the same-file-decl guard's REAL firing case. A
/// top-level TS `enum E` colliding with `import { E }` is a §8d.1 bage mis-tag
/// (the use of the local enum is tagged `ImportedName`); the guard sees `E` is
/// ALSO a top-level decl in this file and suppresses the edge. Without the guard
/// this fabricates `f → origin.ts/E`. This is the ONLY subset the guard covers —
/// see the module header + AF15 for the residual classes it CANNOT.
#[tokio::test]
async fn guard_fires_on_toplevel_same_name_decl_collision() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-guardfire",
        &[
            ("origin.ts", "export enum E { A }\n"),
            (
                "consumer.ts",
                "import { E } from './origin';\nexport enum E { B }\nexport function f() { return E.B; }\n",
            ),
        ],
    )
    .await;

    let origin_e = decl_id(&artifact, &root, "origin.ts", "E");
    assert!(
        !edges.iter().any(|e| e.to == origin_e),
        "top-level same-name enum collision is guarded — no edge to origin.ts/E: {edges:?}"
    );
    assert!(
        edges.is_empty(),
        "the guarded mis-tag was the only candidate; nothing else emits: {edges:?}"
    );
}

/// XH3 honesty (DL-57) — MAJOR ambiguous-target degrade. `origin.rs` has TWO
/// distinct-namespace top-level decls named `X` (`pub trait X` + `pub const X`,
/// valid Rust; nodes `X` and `X-2`). The value use `X` binds the CONST, but the
/// first-wins `decls` index would mint a wrong-TARGET edge to the TRAIT node.
/// Never-guess: NO reference decl edge is emitted for the ambiguous key, while
/// the imports FILE→FILE edge (`consumer.rs → origin.rs`) survives.
#[tokio::test]
async fn ambiguous_multi_decl_target_no_decl_edge_file_edge_present() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-ambig",
        &[
            (
                "origin.rs",
                "pub trait X { fn m(&self); }\npub const X: u8 = 1;\n",
            ),
            (
                "consumer.rs",
                "use crate::origin::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let scope = Scope::Artifact(artifact.clone());

    let origin_x = decl_id(&artifact, &root, "origin.rs", "X");
    assert!(
        !edges.iter().any(|e| e.to == origin_x),
        "ambiguous multi-decl target is never bound first-wins (no decl edge): {edges:?}"
    );
    assert!(
        edges.is_empty(),
        "the ambiguous X was the only reference candidate — nothing emits: {edges:?}"
    );

    // The FILE→FILE imports edge must survive (the degrade is decl-level only).
    let imports = imports_edges(&storage, &scope).await;
    let consumer = build_id(&artifact, &[root.join("consumer.rs").as_str().to_string()]);
    let origin_file = build_id(&artifact, &[root.join("origin.rs").as_str().to_string()]);
    assert!(
        imports
            .iter()
            .any(|e| e.from == consumer && e.to == origin_file),
        "imports file→file edge survives the ambiguous-target degrade: {imports:?}"
    );
    // ...and no imports edge binds the ambiguous decl either (consistent policy).
    assert!(
        !imports.iter().any(|e| e.to == origin_x),
        "imports pass also suppresses the ambiguous name→decl bind: {imports:?}"
    );
}

/// XH3 honesty gate-3 (DL-57) — assoc-item DECL-NAME fabrication FIXED UPSTREAM
/// (bage v0.8.3). The gate-2 BLOCKER: `origin.rs pub fn helper()` +
/// `consumer.rs use crate::origin::helper; impl S { pub fn helper() {} }` with
/// ZERO body uses used to fabricate `S/helper → origin.rs/helper` — bage buffered
/// the assoc-fn DECLARATION-name identifier as an `ImportedName` occurrence. v0.8.3
/// drops definition-name identifiers from occurrences (a definition site is never a
/// use), so NO occurrence reaches the pass → ZERO edges. This locks the upstream
/// fix as a regression tripwire (a bage downgrade re-fabricates and fails here).
#[tokio::test]
async fn assoc_item_decl_name_emits_no_reference() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-assocdecl",
        &[
            ("origin.rs", "pub fn helper() {}\n"),
            (
                "consumer.rs",
                "use crate::origin::helper;\npub struct S;\nimpl S { pub fn helper() {} }\n",
            ),
        ],
    )
    .await;

    let origin_helper = decl_id(&artifact, &root, "origin.rs", "helper");
    assert!(
        !edges.iter().any(|e| e.to == origin_helper),
        "assoc-item decl name is never a use → no edge to origin.rs/helper: {edges:?}"
    );
    assert!(
        edges.is_empty(),
        "zero body uses → zero reference edges (v0.8.3 decl-name purity): {edges:?}"
    );
}

/// XH3 honesty gate-3 (DL-57) — split-origin re-export AMBIGUITY degrade (BLOCKER
/// #2). A facade re-exports the SAME name `X` from TWO distinct providers
/// (`a.rs pub trait X` + `b.rs pub const X`, valid Rust). The value use `X` binds
/// the CONST, but `follow_reexports`' first-wins chase would mint a WRONG-TARGET
/// edge to the TRAIT (`a.rs/X`); the same-FILE `ambiguous_decls` guard cannot see
/// a cross-FILE export-index split. `reexport_step` degrades the terminus to
/// `ReexportEnd::Ambiguous` (never-guess): NO reference decl edge, and the imports
/// pass keeps only the file→file edge to the FACADE.
#[tokio::test]
async fn split_origin_reexport_no_decl_edge_file_edge_present() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-split",
        &[
            ("a.rs", "pub trait X { fn m(&self); }\n"),
            ("b.rs", "pub const X: u8 = 1;\n"),
            ("facade.rs", "pub use crate::a::X;\npub use crate::b::X;\n"),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let scope = Scope::Artifact(artifact.clone());

    let a_x = decl_id(&artifact, &root, "a.rs", "X");
    let b_x = decl_id(&artifact, &root, "b.rs", "X");
    assert!(
        !edges.iter().any(|e| e.to == a_x || e.to == b_x),
        "split-origin never guesses a decl target across the facade split: {edges:?}"
    );
    assert!(
        edges.is_empty(),
        "the split `X` was the only reference candidate — nothing emits: {edges:?}"
    );

    // The file→file imports edge to the FACADE survives (never-guess is decl-level).
    let imports = imports_edges(&storage, &scope).await;
    let consumer = build_id(&artifact, &[root.join("consumer.rs").as_str().to_string()]);
    let facade_file = build_id(&artifact, &[root.join("facade.rs").as_str().to_string()]);
    assert!(
        imports
            .iter()
            .any(|e| e.from == consumer && e.to == facade_file),
        "imports file→file edge to the facade survives the split-origin degrade: {imports:?}"
    );
    // The CONSUMER never binds a decl across the split (never-guess). The facade's
    // OWN `pub use crate::a::X` / `pub use crate::b::X` legitimately bind
    // facade→a.rs/X and facade→b.rs/X (those are facade's real imports, not the
    // consumer guessing through the split) — so scope the suppression to consumer.
    assert!(
        !imports
            .iter()
            .any(|e| e.from == consumer && (e.to == a_x || e.to == b_x)),
        "imports pass suppresses the consumer's split name→decl bind: {imports:?}"
    );
}

/// XH3 honesty gate-3 (DL-57) — OVER-SUPPRESSION miss class, conservative
/// direction (MISS, never fabricate). Locks the MOST COMMON shape: a top-level
/// same-file decl (`def helper`) makes the file-global same-file-decl guard
/// (`decls.contains_key`) fire for EVERY use of that name — including a LEGIT
/// function-scoped re-import (`def g(): from origin import helper; helper()`),
/// which bage v0.8.3 correctly scope-binds `ImportedName`. The guard is
/// file-global (no occurrence-scope awareness), so g's real edge to
/// `origin.py/helper` is SILENTLY LOST. This asserts the CURRENT (miss) behavior
/// so the real fix — carrying bage occurrence scope past the file-global guard —
/// is an OBSERVABLE change, not a silent drift. See the module header
/// "OVER-SUPPRESSION MISS CLASSES" block.
#[tokio::test]
async fn over_suppression_global_guard_drops_scoped_reimport() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-oversuppress",
        &[
            ("origin.py", "def helper():\n    return 1\n"),
            (
                "consumer.py",
                "def helper():\n    return 0\ndef g():\n    from origin import helper\n    return helper()\n",
            ),
        ],
    )
    .await;

    let g = decl_id(&artifact, &root, "consumer.py", "g");
    let helper = decl_id(&artifact, &root, "origin.py", "helper");
    // CONSERVATIVE MISS: the legit g→origin.helper edge is dropped by the
    // file-global guard. If a future scope-aware guard restores it, THIS assert
    // flips — that is the intended tripwire, not a fabrication risk.
    assert!(
        !edges.iter().any(|e| e.from == g && e.to == helper),
        "documented over-suppression: file-global guard drops g's scoped re-import (miss): {edges:?}"
    );
}

/// XH3 honesty (DL-57) — TS method COARSE-FROM lock. TS `method_definition` is
/// not a `CandidateAndSpan` kind, so a use inside a method attributes its FROM to
/// the enclosing CLASS node (`consumer.ts/C`), not the method `go`. Coarser, but
/// containment-true (never a false edge) — this LOCKS the current attribution so
/// a future FROM-granularity fix is an OBSERVABLE change, not a silent drift.
#[tokio::test]
async fn ts_method_use_coarse_from_attributed_to_class() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-tsmethod",
        &[
            ("origin.ts", "export function widget() { return 1; }\n"),
            (
                "consumer.ts",
                "import { widget } from './origin';\nexport class C {\n  go() { return widget(); }\n}\n",
            ),
        ],
    )
    .await;

    let class_c = decl_id(&artifact, &root, "consumer.ts", "C");
    let widget = decl_id(&artifact, &root, "origin.ts", "widget");
    assert!(
        edges.iter().any(|e| e.from == class_c && e.to == widget),
        "TS method use attributes FROM to the enclosing CLASS node (coarse): {edges:?}"
    );
    // No FINER-grained method-node FROM exists today (locked so a fix is visible).
    let method_go = decl_id(&artifact, &root, "consumer.ts", "C/go");
    assert!(
        !edges.iter().any(|e| e.from == method_go),
        "TS method_definition is NOT a reference FROM today (coarse-FROM gap): {edges:?}"
    );
}

// ===========================================================================
// XH3 gate-4 TERMINAL UNIFICATION — the `resolve_decl_target` chokepoint corpora.
// Each was an EXECUTED falsifier counterexample: a hybrid own-decl / re-export /
// alias seam that a per-layer ambiguity check leaked as a wrong-TARGET edge. The
// single chokepoint gathers ALL candidates and mints a decl edge ONLY on proven
// uniqueness — so every one degrades to never-guess (no decl edge) while the
// file→file imports edge survives. Discriminating: the corpus RESOLVES (the file
// edge proves the import was processed), so "no wrong decl edge" is not vacuous.
// ===========================================================================

/// Streams the `imports`/`references` split for a gate-4 corpus and asserts the
/// consumer's decl bind is fully suppressed (never-guess) while the file→file
/// import edge to the FACADE survives — the shared shape of the four BLOCKER
/// corpora. `wrong` = the decl ids the pre-fix per-layer checks would have bound.
async fn assert_split_suppressed_file_edge_present(
    storage: &LibsqlStorage,
    ref_edges: &[Edge],
    artifact: &ArtifactRef,
    root: &Utf8PathBuf,
    consumer_file: &str,
    facade_file: &str,
    wrong: &[NodeId],
) {
    let scope = Scope::Artifact(artifact.clone());
    assert!(
        !ref_edges.iter().any(|e| wrong.contains(&e.to)),
        "chokepoint never guesses a decl target across the split: {ref_edges:?}"
    );
    assert!(
        ref_edges.is_empty(),
        "the split symbol was the only reference candidate — nothing emits: {ref_edges:?}"
    );
    let imports = imports_edges(storage, &scope).await;
    let consumer = build_id(artifact, &[root.join(consumer_file).as_str().to_string()]);
    let facade = build_id(artifact, &[root.join(facade_file).as_str().to_string()]);
    assert!(
        imports.iter().any(|e| e.from == consumer && e.to == facade),
        "consumer→facade file→file import edge survives the split: {imports:?}"
    );
    assert!(
        !imports
            .iter()
            .any(|e| e.from == consumer && wrong.contains(&e.to)),
        "imports pass also suppresses the consumer's split name→decl bind: {imports:?}"
    );
}

/// Gate-4 BLOCKER #1 (Rust, non-aliased). `facade.rs` OWNS `pub const X` AND
/// re-exports `pub use crate::a::X` (a trait) — distinct namespaces, valid Rust.
/// The value use `X` binds the CONST, but the old `reexport_step` saw ONLY the
/// re-export (facade's own decl invisible) and `ambiguous_decls` saw ONLY the own
/// decl (the re-export invisible) — the hybrid seam neither guarded. The
/// chokepoint gathers BOTH (own decl + re-export branch coexist) → ambiguous.
#[tokio::test]
async fn facade_owndecl_vs_reexport_rust_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-own-rs",
        &[
            ("a.rs", "pub trait X { fn m(&self); }\n"),
            ("facade.rs", "pub use crate::a::X;\npub const X: u8 = 1;\n"),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![
        decl_id(&artifact, &root, "a.rs", "X"),
        decl_id(&artifact, &root, "facade.rs", "X"),
    ];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.rs",
        "facade.rs",
        &wrong,
    )
    .await;
}

/// Gate-4 BLOCKER #1 (Rust, ALIASED re-export variant, falsifier G2).
/// `facade.rs` OWNS `pub const X` AND re-exports `pub use crate::a::Y as X` — the
/// exported-as name `X` collides with the own const. The chokepoint matches the
/// re-export on the exported-as name AND sees the own decl → coexistence →
/// ambiguous (never the aliased trait `a.rs/Y`, never the const).
#[tokio::test]
async fn facade_owndecl_vs_aliased_reexport_rust_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-alias-rs",
        &[
            ("a.rs", "pub trait Y { fn m(&self); }\n"),
            (
                "facade.rs",
                "pub use crate::a::Y as X;\npub const X: u8 = 1;\n",
            ),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![
        decl_id(&artifact, &root, "a.rs", "Y"),
        decl_id(&artifact, &root, "facade.rs", "X"),
    ];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.rs",
        "facade.rs",
        &wrong,
    )
    .await;
}

/// Gate-4 BLOCKER #2 (Rust, `pub use self::X as Y`). `facade.rs` OWNS a trait `Y`
/// AND re-exports its own const `X` AS `Y` (`pub use self::X as Y`). The value use
/// `Y` binds the re-exported const, but the old External arm broke BEFORE the
/// alias translation and fell through to a bare `(facade, Y)` lookup — binding the
/// TRAIT. The chokepoint sees own-decl `Y` coexists with a re-export of `Y` →
/// ambiguous, never a bare-name Owned lookup after the unresolvable `self::` hop.
#[tokio::test]
async fn self_alias_reexport_rust_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-self-alias-rs",
        &[
            (
                "facade.rs",
                "pub const X: u8 = 1;\npub trait Y { fn m(&self); }\npub use self::X as Y;\n",
            ),
            (
                "consumer.rs",
                "use crate::facade::Y;\npub fn f() -> u8 { Y }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![decl_id(&artifact, &root, "facade.rs", "Y")];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.rs",
        "facade.rs",
        &wrong,
    )
    .await;
}

/// Gate-4 BLOCKER #1 (TypeScript, type-only re-export, falsifier S9).
/// `facade.ts` OWNS `export const X` AND re-exports `export type { X } from './a'`.
/// The value use `X` binds the const, the type re-export would bind `a.ts/X`. Own
/// decl + re-export branch coexist → the chokepoint degrades to never-guess.
#[tokio::test]
async fn facade_owndecl_vs_reexport_ts_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-own-ts",
        &[
            ("a.ts", "export type X = number;\n"),
            (
                "facade.ts",
                "export type { X } from './a';\nexport const X = 1;\n",
            ),
            (
                "consumer.ts",
                "import { X } from './facade';\nexport function f() { return X; }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![
        decl_id(&artifact, &root, "a.ts", "X"),
        decl_id(&artifact, &root, "facade.ts", "X"),
    ];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.ts",
        "facade.ts",
        &wrong,
    )
    .await;
}

/// Gate-4 BLOCKER #2 (TypeScript, SOURCELESS aliased export, falsifier S10).
/// `facade.ts` OWNS `export type build` AND has a sourceless rename
/// `export { make as build }` (an `ExportKind::Other` row, no `from`). The old
/// `reexport_step` ignored non-`Reexport` rows so the exported-as `build` first-
/// wins bound the TYPE ALIAS; the real value binds `make`. `reexport_branches`
/// now honors the sourceless alias (`SameFile(make)`), so own-decl `build`
/// coexists with a re-export branch → ambiguous (never the type alias).
#[tokio::test]
async fn sourceless_alias_export_ts_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-sourceless-ts",
        &[
            (
                "facade.ts",
                "export type build = string;\nconst make = 1;\nexport { make as build };\n",
            ),
            (
                "consumer.ts",
                "import { build } from './facade';\nexport function f() { return build; }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![decl_id(&artifact, &root, "facade.ts", "build")];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.ts",
        "facade.ts",
        &wrong,
    )
    .await;
}

/// Gate-4 MINOR (Python decorator COARSE-FROM, falsifier S11). A decorator use
/// `@dec` inside a class method attributes its FROM to the enclosing CLASS node,
/// not the method — `decorated_definition` is `Transparent` (span omitted from
/// `decl_spans`), so `enclosing_decl` finds the class. Containment-TRUE (the class
/// DOES contain the use), never a false edge — the SAME coarse-FROM class as the
/// TS `method_definition` gap, now documented + locked for Python too. A future
/// finer-FROM fix flips the method-absence assert (observable, not silent drift).
#[tokio::test]
async fn py_decorator_use_coarse_from_attributed_to_class() {
    let (_s, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-pydecorator",
        &[
            ("origin.py", "def dec(fn):\n    return fn\n"),
            (
                "consumer.py",
                "from origin import dec\n\n\nclass C:\n    @dec\n    def m(self):\n        return 1\n",
            ),
        ],
    )
    .await;

    let class_c = decl_id(&artifact, &root, "consumer.py", "C");
    let dec = decl_id(&artifact, &root, "origin.py", "dec");
    assert!(
        edges.iter().any(|e| e.from == class_c && e.to == dec),
        "decorator use attributes FROM to the enclosing CLASS node (coarse): {edges:?}"
    );
    // Every reference edge FROM is the coarse class node — no finer method FROM
    // exists today (locked so a future decl_spans method-span fix is visible).
    assert!(
        edges.iter().all(|e| e.from == class_c),
        "no finer-than-class FROM for a decorated-method use today (coarse-FROM gap): {edges:?}"
    );
}

// ===========================================================================
// XH3 gate-5 — bage v0.8.4 export-fact shapes (BF4) at the chokepoint. Each was
// an EXECUTED gate-5 falsifier counterexample where a bage row class was invisible
// to `reexport_branches` (restricted-vis SKIPPED, brace-group name-mangled, glob
// row name="*") so the facade's own decl read as false-Unique. v0.8.4 EMITS the
// restricted + brace rows (they flow through the exported-as match) and the
// chokepoint treats glob rows as anonymous uniqueness-poison — every one now
// degrades to never-guess (file→file edge survives, no wrong decl edge).
// ===========================================================================

/// Gate-5 P5 (Rust `pub(crate) use`). `facade.rs` OWNS `pub trait X` AND
/// re-exports `pub(crate) use crate::a::X` (a const, distinct namespace). bage
/// v0.8.3 SKIPPED the restricted-vis use (no `ExportFact`) so the own trait read
/// false-Unique and bound the wrong target; v0.8.4 emits it `visibility =
/// Restricted` and coexistence (visibility-agnostic) → ambiguous.
#[tokio::test]
async fn facade_owndecl_vs_pubcrate_reexport_rust_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-pubcrate-rs",
        &[
            ("a.rs", "pub const X: u8 = 1;\n"),
            (
                "facade.rs",
                "pub trait X { fn m(&self); }\npub(crate) use crate::a::X;\n",
            ),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![
        decl_id(&artifact, &root, "a.rs", "X"),
        decl_id(&artifact, &root, "facade.rs", "X"),
    ];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.rs",
        "facade.rs",
        &wrong,
    )
    .await;
}

/// Gate-5 S2 (Rust brace-group re-export). `facade.rs` OWNS `pub trait X` AND
/// re-exports `pub use crate::{a::X}`. bage v0.8.3 emitted the group item name
/// `a::X` (≠ the imported `X`) so it was invisible; v0.8.4 FLATTENS to leaf
/// `name = X`, `re_exported_from = crate::a` — the branch now coexists with the
/// own trait → ambiguous.
#[tokio::test]
async fn facade_owndecl_vs_bracegroup_reexport_rust_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-brace-rs",
        &[
            ("a.rs", "pub const X: u8 = 1;\n"),
            (
                "facade.rs",
                "pub trait X { fn m(&self); }\npub use crate::{a::X};\n",
            ),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![
        decl_id(&artifact, &root, "a.rs", "X"),
        decl_id(&artifact, &root, "facade.rs", "X"),
    ];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.rs",
        "facade.rs",
        &wrong,
    )
    .await;
}

/// Gate-5 S3 (Rust glob cross-namespace). `facade.rs` OWNS `pub trait X` AND
/// globs `pub use crate::a::*` (which re-exports a const `X`). The glob row
/// (`name = "*"`) names no leaf, so `reexport_branches` cannot see it; the
/// chokepoint treats ANY glob row beside a named candidate as uniqueness-poison
/// (unknown members may re-provide `X`) → never-guess, never the glob-provided
/// const nor the own trait.
#[tokio::test]
async fn facade_owndecl_vs_glob_reexport_rust_no_decl_edge() {
    let (storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-glob-rs",
        &[
            ("a.rs", "pub const X: u8 = 1;\n"),
            (
                "facade.rs",
                "pub trait X { fn m(&self); }\npub use crate::a::*;\n",
            ),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let wrong = vec![
        decl_id(&artifact, &root, "a.rs", "X"),
        decl_id(&artifact, &root, "facade.rs", "X"),
    ];
    assert_split_suppressed_file_edge_present(
        &storage,
        &edges,
        &artifact,
        &root,
        "consumer.rs",
        "facade.rs",
        &wrong,
    )
    .await;
}

/// Gate-5 XH3-seal MAJOR (macro-expanded re-export) — KNOWN-GAP LOCK, NOT a fix.
/// `facade.rs` OWNS `pub trait X` AND re-exports the value `crate::a::X` (a const)
/// THROUGH a `macro_rules!` body (`macro_rules! rex { () => { pub use crate::a::X;
/// }; } rex!();`). The macro body is an opaque `token_tree` to tree-sitter, so bage
/// v0.8.4 `rust_exports` (queries `(use_declaration)`, facts.rs:455) emits NO
/// re-export row — the chokepoint sees `owns=true, branches=[], has_glob=false` →
/// false-`Unique` and binds the consumer's value use `X` to the facade's OWN TRAIT
/// (WRONG target: the value X is the `a.rs` const; wrong DIRECTION, not conservative
/// — cf. the visible-re-export S2/S3 cases above that all degrade to a file edge).
///
/// This test PINS the current wrong-target decl edge so the gap is explicit, not
/// silent (code.rs REMAINING-gaps header + DEFERRED.md AF15). A bage-side
/// export-axis fix (macro-presence uniqueness-poison) makes the branch coexist with
/// the own decl → ambiguous → the decl edge VANISHES, DELIBERATELY flipping this
/// assert: swap it for `assert_split_suppressed_file_edge_present` then.
#[tokio::test]
async fn macro_expanded_reexport_binds_own_decl_gap() {
    let (_storage, edges, root, artifact) = ingest_inline(
        "github.com/me/xref-facade-macro-rs",
        &[
            ("a.rs", "pub const X: u8 = 1;\n"),
            (
                "facade.rs",
                "pub trait X { fn m(&self); }\n\
                 macro_rules! rex { () => { pub use crate::a::X; }; }\nrex!();\n",
            ),
            (
                "consumer.rs",
                "use crate::facade::X;\npub fn f() -> u8 { X }\n",
            ),
        ],
    )
    .await;
    let facade_trait = decl_id(&artifact, &root, "facade.rs", "X");
    // KNOWN GAP: the macro-hidden re-export leaves the own trait as the sole visible
    // candidate → a wrong-target decl edge into facade.rs/X exists TODAY. Flip on
    // the bage export-axis fix (see doc comment).
    assert!(
        edges.iter().any(|e| e.to == facade_trait),
        "KNOWN-GAP LOCK: macro-hidden re-export currently mis-binds the value use to \
         the facade's own trait; a bage export-axis fix flips this: {edges:?}"
    );
}
