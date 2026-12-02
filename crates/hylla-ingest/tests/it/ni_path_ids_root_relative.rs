//! Path ids, names and locators are relative to the artifact root:
//! one commit ingested from any checkout directory, under any
//! spelling of that directory, yields one graph.
//!
//! The fixture is a real, clean git checkout, so the dirty-tree guard runs its
//! production arm rather than the non-git admit.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, EdgeQuery, NodeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

type Files = BTreeMap<&'static str, &'static str>;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/me/rootrel", "main").expect("artifact ref")
}

/// A function calling another plus a cross-file import (edges), a directory
/// of Markdown files, one file per build surface, and a Dockerfile.
fn fixture() -> Files {
    BTreeMap::from([
        (
            "src/lib.rs",
            "mod util;\nuse crate::util::helper;\n\npub fn a() -> i32 {\n    b() + helper()\n}\n\npub fn b() -> i32 {\n    1\n}\n",
        ),
        ("src/util.rs", "pub fn helper() -> i32 {\n    2\n}\n"),
        (
            "docs/guide.md",
            "# Guide\n\nHow to use it.\n\n## Setup\n\nRun it.\n",
        ),
        ("docs/notes.md", "# Notes\n\nSome notes.\n"),
        (
            "Cargo.lock",
            "version = 3\n\n[[package]]\nname = \"rootrel\"\nversion = \"0.1.0\"\n",
        ),
        ("Dockerfile", "FROM scratch\n"),
        (".github/workflows/ci.yml", "name: ci\non: push\n"),
    ])
}

fn sig() -> gix::actor::SignatureRef<'static> {
    gix::actor::SignatureRef {
        name: "T".into(),
        email: "t@t.test".into(),
        time: "1700000000 +0000",
    }
}

/// Writes the tree for `files` (paths relative to this tree), children first.
/// Entries sort as git does: a directory compares as its name plus `/`.
fn write_tree(repo: &gix::Repository, files: &[(&str, &str)]) -> gix::ObjectId {
    let mut blobs: Vec<(String, gix::ObjectId)> = Vec::new();
    let mut dirs: BTreeMap<String, Vec<(&str, &str)>> = BTreeMap::new();
    for (path, bytes) in files {
        match path.split_once('/') {
            Some((dir, rest)) => dirs.entry(dir.to_owned()).or_default().push((rest, bytes)),
            None => blobs.push((
                (*path).to_owned(),
                repo.write_blob(bytes).expect("write blob").detach(),
            )),
        }
    }
    let mut entries: Vec<(String, gix::objs::tree::Entry)> = Vec::new();
    for (name, oid) in blobs {
        entries.push((
            name.clone(),
            gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: name.as_str().into(),
                oid,
            },
        ));
    }
    for (name, children) in dirs {
        let oid = write_tree(repo, &children);
        entries.push((
            format!("{name}/"),
            gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Tree.into(),
                filename: name.as_str().into(),
                oid,
            },
        ));
    }
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let tree = gix::objs::Tree {
        entries: entries.into_iter().map(|(_, e)| e).collect(),
    };
    repo.write_object(&tree).expect("write tree").detach()
}

/// A clean git checkout of the fixture at `root`: one commit on `main`, the
/// worktree and index matching it.
fn checkout(root: &Utf8Path) {
    std::fs::create_dir_all(root).expect("create checkout dir");
    gix::init(root.as_std_path()).expect("gix init");
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("point HEAD at main");
    let repo = gix::open(root.as_std_path()).expect("gix open");
    let files: Vec<(&str, &str)> = fixture().into_iter().collect();
    let tree = write_tree(&repo, &files);
    repo.commit_as(sig(), sig(), "HEAD", "fixture", tree, None::<gix::ObjectId>)
        .expect("commit");
    for (path, bytes) in &files {
        let target = root.join(path);
        std::fs::create_dir_all(target.parent().expect("file has a parent")).expect("mkdir");
        std::fs::write(&target, bytes).expect("write worktree file");
    }
    repo.index_from_tree(&tree)
        .expect("index from tree")
        .write(gix::index::write::Options::default())
        .expect("write index");
}

/// `target` spelled relative to the process working directory, climbing to
/// the filesystem root with `..` components.
fn relative_spelling(target: &Utf8Path) -> Utf8PathBuf {
    let cwd = std::env::current_dir().expect("cwd");
    let depth = cwd
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    let mut out = Utf8PathBuf::new();
    for _ in 0..depth {
        out.push("..");
    }
    out.push(target.as_str().trim_start_matches('/'));
    out
}

/// What one ingest produced, keyed on what the ids and locators say.
struct Ingested {
    /// `(node id, Locator.file_path)` at HEAD.
    pairs: BTreeSet<(String, Option<String>)>,
    /// Every node id, name and locator path at HEAD.
    texts: Vec<String>,
    /// Every edge at HEAD as `from-[family:relation]->to`.
    edges: BTreeSet<String>,
}

impl Ingested {
    fn ids(&self) -> BTreeSet<&str> {
        self.pairs.iter().map(|(id, _)| id.as_str()).collect()
    }
}

/// Ingests `root` (spelled exactly as given) into a fresh on-disk store.
async fn ingest(root: &Utf8Path) -> Ingested {
    let work = TempDir::new().expect("store tempdir");
    let storage = SqliteStorage::open_local(work.path().join("corpus.db"))
        .await
        .expect("open corpus file");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension");
    storage.ensure_schema().await.expect("ensure_schema");
    let blobs = FsBlobStore::new(
        Utf8PathBuf::from_path_buf(work.path().join("blobs")).expect("utf8 blob dir"),
    );
    let pipeline: IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore> =
        IngestPipeline::new(storage.clone(), None, blobs)
            .with_language_servers(testing::serverless_languages())
            .with_content_embedding(testing::content_embedding_runtime())
            .with_embedding_units(testing::shipped_embedding_units());
    pipeline
        .ingest(root, artifact(), Snapshot::committed(1).expect("snapshot"))
        .await
        .unwrap_or_else(|e| panic!("ingest {root}: {e}"));

    let scope = Scope::Artifact(artifact());
    let nodes: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("stream node"))
        .collect()
        .await;
    let edges: Vec<_> = storage
        .edges(EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        })
        .map(|r| r.expect("stream edge"))
        .collect()
        .await;

    let mut texts = Vec::new();
    let mut pairs = BTreeSet::new();
    for n in &nodes {
        let file = n.core.locator.as_ref().map(|l| l.file_path.to_string());
        texts.push(n.core.id.to_string());
        texts.push(n.core.name.to_string());
        texts.extend(file.clone());
        pairs.insert((n.core.id.to_string(), file));
    }
    let edges = edges
        .iter()
        .map(|e| {
            format!(
                "{}-[{}:{}]->{}",
                e.from,
                e.edge_family.as_str(),
                e.relation_kind.as_deref().unwrap_or("-"),
                e.to
            )
        })
        .collect();
    Ingested {
        pairs,
        texts,
        edges,
    }
}

fn utf8(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir")
}

/// Three spellings of three checkouts: absolute; absolute under an ancestor
/// named `build` (a skip-list directory); and relative, climbing from the
/// process working directory with `..`. Each store must equal ONE literal
/// `(id, locator path)` set and ONE literal edge set, written here rather than
/// computed by code under test.
///
/// The test binary runs with its working directory at `crates/hylla-ingest`,
/// which holds its own `src/lib.rs`: a reader that drops the root reads other
/// bytes, and the `#content` region-hash literals move.
#[tokio::test(flavor = "multi_thread")]
async fn root_relative_ids_and_locators_equal_one_literal_set_across_three_spellings() {
    let tmp = TempDir::new().expect("tempdir");
    let one = utf8(&tmp).join("checkout-one");
    let two = utf8(&tmp).join("build/checkout-two");
    let three_abs = utf8(&tmp).join("checkout-three");
    checkout(&one);
    checkout(&two);
    checkout(&three_abs);
    let three = relative_spelling(&three_abs);
    assert!(three.is_relative(), "setup: {three} is relative");
    assert!(three.exists(), "setup: {three} resolves");

    let want_pairs: BTreeSet<(String, Option<String>)> = PAIRS
        .iter()
        .map(|(id, file)| ((*id).to_owned(), file.map(str::to_owned)))
        .collect();
    let want_edges: BTreeSet<String> = EDGES.iter().map(|e| (*e).to_owned()).collect();
    for root in [&one, &two, &three] {
        let got = ingest(root).await;
        assert_eq!(got.pairs, want_pairs, "(id, locator) set for {root}");
        assert_eq!(got.edges, want_edges, "edge set for {root}");
    }
}

const PAIRS: &[(&str, Option<&str>)] = &[
    // The artifact node: no path segment, so its id is the bare `id@branch`
    // and it carries no locator.
    ("github.com/me/rootrel@main", None),
    (
        "github.com/me/rootrel@main/#content:src/lib.rs/function_item:458b4b0c87d095a9:0",
        None,
    ),
    (
        "github.com/me/rootrel@main/#content:src/lib.rs/function_item:548175ebff70f153:0",
        None,
    ),
    (
        "github.com/me/rootrel@main/#content:src/lib.rs/mod_item:f2ee7d87accad1f0:0",
        None,
    ),
    (
        "github.com/me/rootrel@main/#content:src/lib.rs/use_declaration:5188c73a07eeff56:0",
        None,
    ),
    (
        "github.com/me/rootrel@main/#content:src/util.rs/function_item:53cad4d0f090ac9e:0",
        None,
    ),
    (
        "github.com/me/rootrel@main/.github/workflows/ci.yml",
        Some(".github/workflows/ci.yml"),
    ),
    ("github.com/me/rootrel@main/Cargo.lock", Some("Cargo.lock")),
    ("github.com/me/rootrel@main/Dockerfile", Some("Dockerfile")),
    (
        "github.com/me/rootrel@main/#content:Dockerfile/from_instruction:a6b392c2a326f364:0",
        None,
    ),
    (
        "github.com/me/rootrel@main/Dockerfile/#from_instruction-0",
        None,
    ),
    (
        "github.com/me/rootrel@main/Dockerfile/#interstitial:0",
        Some("Dockerfile"),
    ),
    (
        "github.com/me/rootrel@main/Dockerfile/anonymous",
        Some("Dockerfile"),
    ),
    (
        "github.com/me/rootrel@main/deps-package/cargo/rootrel/0.1.0",
        None,
    ),
    ("github.com/me/rootrel@main/docs/guide.md", None),
    ("github.com/me/rootrel@main/docs/guide.md/#section-0", None),
    (
        "github.com/me/rootrel@main/docs/guide.md/guide",
        Some("docs/guide.md"),
    ),
    (
        "github.com/me/rootrel@main/docs/guide.md/guide/#section-0",
        None,
    ),
    (
        "github.com/me/rootrel@main/docs/guide.md/guide/setup",
        Some("docs/guide.md"),
    ),
    ("github.com/me/rootrel@main/docs/notes.md", None),
    ("github.com/me/rootrel@main/docs/notes.md/#section-0", None),
    (
        "github.com/me/rootrel@main/docs/notes.md/notes",
        Some("docs/notes.md"),
    ),
    ("github.com/me/rootrel@main/src/lib.rs", Some("src/lib.rs")),
    (
        "github.com/me/rootrel@main/src/lib.rs/#function_item-0",
        None,
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/#function_item-1",
        None,
    ),
    ("github.com/me/rootrel@main/src/lib.rs/#mod_item-0", None),
    (
        "github.com/me/rootrel@main/src/lib.rs/#use_declaration-0",
        None,
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/#interstitial:0",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/#interstitial:1",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/#interstitial:2",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/#interstitial:3",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/util.rs/#interstitial:0",
        Some("src/util.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/a",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/b",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/crate::util::helper",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/lib.rs/util",
        Some("src/lib.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/util.rs",
        Some("src/util.rs"),
    ),
    (
        "github.com/me/rootrel@main/src/util.rs/#function_item-0",
        None,
    ),
    (
        "github.com/me/rootrel@main/src/util.rs/helper",
        Some("src/util.rs"),
    ),
];

const EDGES: &[&str] = &[
    // Rust declares no container above the file, so the artifact node holds the
    // two Rust files directly.
    "github.com/me/rootrel@main-[contains:-]->github.com/me/rootrel@main/src/lib.rs",
    "github.com/me/rootrel@main-[contains:-]->github.com/me/rootrel@main/src/util.rs",
    // A Dockerfile declares no container either, and holds its instruction
    // and the line break after it.
    "github.com/me/rootrel@main-[contains:-]->github.com/me/rootrel@main/Dockerfile",
    "github.com/me/rootrel@main/Dockerfile-[contains:-]->github.com/me/rootrel@main/Dockerfile/#interstitial:0",
    "github.com/me/rootrel@main/Dockerfile-[contains:-]->github.com/me/rootrel@main/Dockerfile/anonymous",
    "github.com/me/rootrel@main/docs/guide.md-[contains:-]->github.com/me/rootrel@main/docs/guide.md/guide",
    "github.com/me/rootrel@main/docs/guide.md/guide-[contains:-]->github.com/me/rootrel@main/docs/guide.md/guide/setup",
    "github.com/me/rootrel@main/docs/notes.md-[contains:-]->github.com/me/rootrel@main/docs/notes.md/notes",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/#interstitial:0",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/#interstitial:1",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/#interstitial:2",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/#interstitial:3",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/a",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/b",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/crate::util::helper",
    "github.com/me/rootrel@main/src/lib.rs-[contains:-]->github.com/me/rootrel@main/src/lib.rs/util",
    // `lib.rs` imports `util.rs`, and no cross-file edge appears: this run has
    // no language server, and nothing resolves an import from source text.
    "github.com/me/rootrel@main/src/util.rs-[contains:-]->github.com/me/rootrel@main/src/util.rs/#interstitial:0",
    "github.com/me/rootrel@main/src/util.rs-[contains:-]->github.com/me/rootrel@main/src/util.rs/helper",
];

#[tokio::test(flavor = "multi_thread")]
async fn ids_identical_across_two_checkout_directories() {
    let tmp = TempDir::new().expect("tempdir");
    let one = utf8(&tmp).join("checkout-one");
    let two = utf8(&tmp).join("elsewhere/checkout-two");
    checkout(&one);
    checkout(&two);
    let a = ingest(&one).await;
    let b = ingest(&two).await;
    assert!(!a.pairs.is_empty(), "precondition: ingest wrote nodes");
    let (ids_a, ids_b) = (a.ids(), b.ids());
    assert!(
        ids_a == ids_b,
        "the same commit from two checkout directories yields different ids ({} differ), e.g. {:?}",
        ids_a.symmetric_difference(&ids_b).count(),
        ids_a.difference(&ids_b).take(3).collect::<Vec<_>>()
    );
    assert_eq!(a.pairs, b.pairs, "(id, locator path) sets differ");
    assert_eq!(a.edges, b.edges, "edge sets differ");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_id_or_path_contains_checkout_root() {
    let tmp = TempDir::new().expect("tempdir");
    let root = utf8(&tmp).join("checkout-root-marker");
    checkout(&root);
    let canonical = std::fs::canonicalize(&root)
        .expect("canonicalize checkout")
        .to_string_lossy()
        .into_owned();
    let got = ingest(&root).await;
    assert!(!got.texts.is_empty(), "precondition: ingest wrote nodes");
    let leaks: Vec<&String> = got
        .texts
        .iter()
        .chain(got.edges.iter())
        .filter(|t| {
            t.contains(root.as_str())
                || t.contains(&canonical)
                || t.contains("checkout-root-marker")
        })
        .collect();
    assert!(
        leaks.is_empty(),
        "{} node ids/names/paths or edges carry the checkout root `{root}`, e.g. {:?}",
        leaks.len(),
        leaks.first()
    );
}
