//! HEAD inventory of the DECLARED file-root kinds, keyed on the walked path.
//!
//! A file root is minted `locator: None`, so the denormalized `file_path`
//! column is null for it and a `file_path` query is structurally blind to the
//! rows an eviction pass most needs to see. `NodeCore.name` is the only place
//! the walked path survives, and only a KIND-filtered read can reach it.
//!
//! Which kinds root a walked file is a DECLARATION (`ingest.file_root_kinds`),
//! never a compiled list: a corpus minting other path-named kinds overrides it
//! and this read follows.
//!
//! The kind read is one of TWO. A build surface — a lockfile, a CI workflow —
//! carries its own kind (`build.Lockfile.*`, `ci.Workflow`), and those kinds sit
//! outside the declared file roots, so a kind-filtered read never selects it
//! however it is named. Its producer stamps a whole-file locator, and the
//! located read below drains every open row's locator under no kind filter at
//! all, which is what recovers those paths.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_model::{NodeQuery, Scope};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;

/// The walked paths one declared file-root kind currently roots at HEAD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindRoots {
    /// The declared kind, echoed back so a caller can tell a kind that matched
    /// nothing from a kind nobody asked for.
    pub kind: SmolStr,
    /// Each open row's `NodeCore.name`, which IS the walked path verbatim.
    pub paths: Vec<Utf8PathBuf>,
}

/// Per-declared-kind HEAD inventory of the file roots in one scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRootInventory {
    /// One entry per DECLARED kind, in declaration order, INCLUDING kinds that
    /// matched zero rows — a caller comparing this against a walk must be able
    /// to distinguish an empty kind from an unasked one.
    pub kinds: Vec<KindRoots>,
}

/// Drains HEAD in `scope` for every kind `file_root_kinds` declares and returns
/// their walked paths.
///
/// Cursor-drained with no limit: a truncated inventory would evict a subset and
/// leave live windows open with nothing reporting the shortfall.
///
/// # Errors
/// Any [`StorageError`] the underlying node stream raises.
pub async fn file_root_inventory<S>(
    storage: &S,
    scope: &Scope,
    file_root_kinds: &[String],
) -> Result<FileRootInventory, StorageError>
where
    S: Storage + ?Sized,
{
    let mut kinds = Vec::with_capacity(file_root_kinds.len());
    for declared in file_root_kinds {
        let kind = SmolStr::from(declared.as_str());
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            kinds: vec![kind.clone()],
            file_path: None,
            snapshot: None,
        });
        let mut paths = Vec::new();
        while let Some(row) = rows.next().await {
            paths.push(Utf8PathBuf::from(row?.core.name.as_str()));
        }
        // The stream promises no order, and a caller diffing two inventories
        // needs one.
        paths.sort();
        kinds.push(KindRoots { kind, paths });
    }
    Ok(FileRootInventory { kinds })
}

/// Drains HEAD in `scope` and returns every DISTINCT path a LOCATED open row
/// points at, sorted.
///
/// The second read an eviction pass needs, and it filters on NO kind, which is
/// how it reaches rows the kind read structurally cannot select. A build surface
/// — a lockfile, a CI workflow — is minted under `build.Lockfile.*` or
/// `ci.Workflow`, kinds outside `ingest.file_root_kinds`, so no kind-filtered
/// read returns it; its producer stamps a whole-file locator, so its walked path
/// is here. Many rows share one file, so the set is deduplicated: an evicting
/// caller must see each vanished file once.
///
/// Cursor-drained with no limit, for the same reason the kind read is: a
/// truncated set evicts a subset and leaves live windows open silently.
///
/// # Errors
/// Any [`StorageError`] the underlying node stream raises.
pub async fn located_file_paths<S>(
    storage: &S,
    scope: &Scope,
) -> Result<Vec<Utf8PathBuf>, StorageError>
where
    S: Storage + ?Sized,
{
    let mut rows = storage.nodes(NodeQuery {
        scope: Some(scope.clone()),
        kinds: Vec::new(),
        file_path: None,
        snapshot: None,
    });
    let mut paths = BTreeSet::new();
    while let Some(row) = rows.next().await {
        if let Some(locator) = row?.core.locator {
            paths.insert(locator.file_path);
        }
    }
    Ok(paths.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use hylla_blob_fs::FsBlobStore;
    use hylla_config::{Cascade, INGEST_DEFAULTS_TOML, Layer, resolve_file_root_kinds};
    use hylla_doc::PdfiumDocLoader;
    use hylla_model::{ArtifactRef, Snapshot};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;
    use crate::IngestPipeline;

    /// Enough Rust roots that a single-page read at any plausible default limit
    /// returns fewer paths than the corpus holds.
    const CODE_ROOTS: usize = 130;

    /// The declaration this read is a consumer of — resolved, never spelled.
    fn declared_kinds() -> Vec<String> {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(INGEST_DEFAULTS_TOML).expect("valid defaults toml"));
        resolve_file_root_kinds(&cascade)
            .expect("defaults resolve")
            .value
    }

    /// Keeps the tempdirs alive for the corpus's lifetime — an on-disk libsql
    /// file whose directory is dropped stops answering.
    struct Corpus {
        storage: LibsqlStorage,
        scope: Scope,
        code_paths: Vec<Utf8PathBuf>,
        doc_path: Utf8PathBuf,
        _db: TempDir,
        _blobs: TempDir,
        _repo: TempDir,
    }

    /// One real `IngestPipeline` run into a real ON-DISK libsql corpus over a
    /// tempdir holding `code_roots` Rust files, one markdown file and NO
    /// doc-route file, so `doc.Doc` is a declared kind matching zero rows.
    ///
    /// `open_local` yields a vector-LESS adapter, and an ingest carrying
    /// eligible content is rejected before any write without a declaration, so
    /// the width is configured before the schema and the runtime attached.
    async fn ingest_fixture(code_roots: usize) -> Corpus {
        let db_dir = TempDir::new().expect("db tempdir");
        let storage = LibsqlStorage::open_local(db_dir.path().join("hylla.db"))
            .await
            .expect("open on-disk libsql");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure schema");

        let repo_dir = TempDir::new().expect("repo tempdir");
        let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
        let mut code_paths = Vec::with_capacity(code_roots);
        for i in 0..code_roots {
            let name = format!("mod_{i:03}.rs");
            std::fs::write(
                repo_dir.path().join(&name),
                format!("/// Root {i}.\npub fn f{i}() -> u32 {{ {i} }}\n"),
            )
            .expect("write rust root");
            code_paths.push(repo.join(&name));
        }
        code_paths.sort();
        std::fs::write(
            repo_dir.path().join("README.md"),
            "# Fixture\n\nIntro.\n\n## Usage\n\nUse it.\n",
        )
        .expect("write markdown root");

        let blob_dir = TempDir::new().expect("blob tempdir");
        let blobs = FsBlobStore::new(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob tempdir"),
        );
        let artifact = ArtifactRef::new("example/evict-inventory", "main").expect("artifact");

        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .ingest(
                &repo,
                artifact.clone(),
                Snapshot::committed(1).expect("committed snapshot"),
            )
            .await
            .expect("real ingest through the production pipeline");

        Corpus {
            storage,
            scope: Scope::Artifact(artifact),
            code_paths,
            doc_path: repo.join("README.md"),
            _db: db_dir,
            _blobs: blob_dir,
            _repo: repo_dir,
        }
    }

    /// The whole returned value against one literal: every `code.File` root,
    /// the `doc.File` root, and the zero-match `doc.Doc` kind carried rather
    /// than dropped.
    #[tokio::test]
    async fn kind_read_yields_every_declared_root_and_carries_the_zero_match_kind() {
        let corpus = ingest_fixture(CODE_ROOTS).await;

        let inventory = file_root_inventory(&corpus.storage, &corpus.scope, &declared_kinds())
            .await
            .expect("kind read drains HEAD");

        assert_eq!(
            inventory,
            FileRootInventory {
                kinds: vec![
                    KindRoots {
                        kind: "code.File".into(),
                        paths: corpus.code_paths.clone(),
                    },
                    KindRoots {
                        kind: "doc.File".into(),
                        paths: vec![corpus.doc_path.clone()],
                    },
                    KindRoots {
                        kind: "doc.Doc".into(),
                        paths: Vec::new(),
                    },
                ],
            }
        );
    }

    /// The two reads over ONE corpus: a build surface reaches the located arm
    /// and is invisible to the kind read, so neither arm is redundant.
    ///
    /// `Cargo.lock` and `.github/workflows/ci.yml` are minted by the build
    /// surfaces under a PACKAGE/WORKFLOW name, never the walked path, so the
    /// name-keyed kind read cannot reach them at any declaration. Two located
    /// rows share `lib.rs`, so the path appearing once is the DISTINCT
    /// property under observation rather than an accident of the fixture.
    #[tokio::test]
    async fn located_arm_recovers_the_build_surface_root_the_kind_read_misses() {
        let db_dir = TempDir::new().expect("db tempdir");
        let storage = LibsqlStorage::open_local(db_dir.path().join("hylla.db"))
            .await
            .expect("open on-disk libsql");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure schema");

        let repo_dir = TempDir::new().expect("repo tempdir");
        let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
        std::fs::write(
            repo_dir.path().join("lib.rs"),
            "/// First root decl.\npub fn one() -> u32 { 1 }\n\
             /// Second root decl, so two located rows share one path.\npub fn two() -> u32 { 2 }\n",
        )
        .expect("write rust root");
        std::fs::write(
            repo_dir.path().join("Cargo.lock"),
            "[[package]]\nname = \"root\"\nversion = \"1.0.0\"\n",
        )
        .expect("write lockfile build surface");
        std::fs::create_dir_all(repo_dir.path().join(".github/workflows")).expect("workflows dir");
        std::fs::write(
            repo_dir.path().join(".github/workflows/ci.yml"),
            "name: ci\non: push\n",
        )
        .expect("write ci workflow build surface");

        let blob_dir = TempDir::new().expect("blob tempdir");
        let blobs = FsBlobStore::new(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob tempdir"),
        );
        let artifact = ArtifactRef::new("example/evict-inventory-build", "main").expect("artifact");

        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .ingest(
                &repo,
                artifact.clone(),
                Snapshot::committed(1).expect("committed snapshot"),
            )
            .await
            .expect("real ingest through the production pipeline");

        let scope = Scope::Artifact(artifact);
        let located = located_file_paths(&storage, &scope)
            .await
            .expect("located arm drains HEAD");
        let kind_read: Vec<Utf8PathBuf> = file_root_inventory(&storage, &scope, &declared_kinds())
            .await
            .expect("kind read drains HEAD")
            .kinds
            .into_iter()
            .flat_map(|entry| entry.paths)
            .collect();

        assert_eq!(
            (located, kind_read),
            (
                vec![
                    repo.join(".github/workflows/ci.yml"),
                    repo.join("Cargo.lock"),
                    repo.join("lib.rs"),
                ],
                vec![repo.join("lib.rs")],
            )
        );
    }

    /// The same shape at the smallest corpus that still carries both
    /// locator-less roots — one Rust file, one markdown file, no doc route.
    #[tokio::test]
    async fn kind_read_carries_the_zero_match_kind_on_a_minimal_corpus() {
        let corpus = ingest_fixture(1).await;

        let inventory = file_root_inventory(&corpus.storage, &corpus.scope, &declared_kinds())
            .await
            .expect("kind read drains HEAD");

        assert_eq!(
            inventory,
            FileRootInventory {
                kinds: vec![
                    KindRoots {
                        kind: "code.File".into(),
                        paths: corpus.code_paths.clone(),
                    },
                    KindRoots {
                        kind: "doc.File".into(),
                        paths: vec![corpus.doc_path.clone()],
                    },
                    KindRoots {
                        kind: "doc.Doc".into(),
                        paths: Vec::new(),
                    },
                ],
            }
        );
    }
}
