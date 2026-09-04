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
//! carries its own kind (`build.Lockfile.*`, `ci.Workflow`), and under the
//! SHIPPED DEFAULT declaration those kinds sit outside the declared file roots,
//! so a kind-filtered read never selects it. `ingest.file_root_kinds` is user
//! data, so a corpus that declares them would. Its producer stamps a whole-file
//! locator, and the located read below drains every open row's locator under no
//! kind filter at all, which is what recovers those paths whatever the
//! declaration says.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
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
/// how it reaches rows the kind read cannot select. A build surface — a
/// lockfile, a CI workflow — is minted under `build.Lockfile.*` or
/// `ci.Workflow`, kinds the SHIPPED DEFAULT `ingest.file_root_kinds` does not
/// name, so under that declaration no kind-filtered read returns it; its
/// producer stamps a whole-file locator, so its walked path is here whatever a
/// corpus declares. Many rows share one file, so the set is deduplicated: an
/// evicting caller must see each vanished file once.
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

/// The walked paths this artifact still holds OPEN under `walked_root` that
/// this walk no longer saw — the eviction list.
///
/// ORDER IS LOAD-BEARING: the union of both arms is restricted to
/// `walked_root` BEFORE `still_seen` is subtracted. Differencing first is
/// wrong: one artifact id legitimately spans several subtrees, so an
/// artifact-wide restatement retires every row a partial-subtree ingest never
/// walked.
///
/// `still_seen` is this walk's built plus skipped paths PLUS the build
/// surfaces' own input paths. A skipped file is on disk, so retiring it is a
/// false eviction; and the walk drops lockfiles ([`crate::skiplist`]) and
/// `.github/workflows/*.yml` ([`crate::surfaces::classify`]) before either
/// bucket exists, while [`located_file_paths`] carries both — so a walker-only
/// set evicts live build surfaces.
///
/// Paths compare AS WALKED ([`crate::walker::WalkedFile::path`]): repo-relative
/// under a relative root, absolute under an absolute one. `walked_root` must
/// carry the spelling this artifact was ingested under. A mismatched spelling
/// prefixes nothing and yields an empty list — under-eviction, never the
/// retirement of live rows.
pub fn vanished_paths(
    inventory: &FileRootInventory,
    located: &[Utf8PathBuf],
    walked_root: &Utf8Path,
    still_seen: &[Utf8PathBuf],
) -> Vec<Utf8PathBuf> {
    let under_root: BTreeSet<&Utf8Path> = inventory
        .kinds
        .iter()
        .flat_map(|entry| entry.paths.iter())
        .chain(located.iter())
        .map(Utf8PathBuf::as_path)
        .filter(|path| path.starts_with(walked_root))
        .collect();
    let seen: BTreeSet<&Utf8Path> = still_seen.iter().map(Utf8PathBuf::as_path).collect();
    // BTreeSet both dedupes the two arms and fixes the output order a caller
    // diffing runs needs.
    under_root
        .difference(&seen)
        .map(|path| (*path).to_owned())
        .collect()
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
    /// `Cargo.lock` and `.github/workflows/ci.yml` are minted under
    /// `build.Lockfile.*` and `ci.Workflow`, kinds the shipped default
    /// declaration does not name, so the kind read filters them out. Two
    /// located rows share `lib.rs`, so the path appearing once is the DISTINCT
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

    /// One set equality over the whole composition.
    ///
    /// Two real ingests under ONE artifact seed subtree `alpha` and the
    /// disjoint subtree `beta`; `alpha/gone.rs` is then deleted and `alpha` is
    /// re-walked with the PRODUCTION walker. The walk yields neither
    /// `Cargo.lock` (skip-list) nor `.github/workflows/ci.yml`
    /// (surface-owned), so the still-seen set adds those build-surface inputs
    /// alongside it — present on disk, unbuilt by the walk, and carried by the
    /// located arm.
    ///
    /// The one equality goes red if `beta` leaks in, if the still-present
    /// `a.rs` or `README.md` is retired, if either live build surface is
    /// retired, or if a path both arms carry appears twice.
    #[tokio::test]
    async fn vanished_set_equals_expected_over_deletion_non_walked_sibling_and_present_but_unbuilt()
    {
        let db_dir = TempDir::new().expect("db tempdir");
        let storage = LibsqlStorage::open_local(db_dir.path().join("hylla.db"))
            .await
            .expect("open on-disk libsql");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure schema");

        let repo_dir = TempDir::new().expect("repo tempdir");
        let root = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
        let alpha = root.join("alpha");
        let beta = root.join("beta");
        std::fs::create_dir_all(alpha.join(".github/workflows")).expect("alpha workflows dir");
        std::fs::create_dir_all(&beta).expect("beta dir");
        std::fs::write(alpha.join("a.rs"), "/// Stays.\npub fn a() -> u32 { 1 }\n")
            .expect("write surviving root");
        std::fs::write(
            alpha.join("gone.rs"),
            "/// Vanishes.\npub fn g() -> u32 { 2 }\n",
        )
        .expect("write vanishing root");
        std::fs::write(
            alpha.join("README.md"),
            "# Alpha\n\nIntro.\n\n## Usage\n\nUse it.\n",
        )
        .expect("write doc root");
        std::fs::write(
            alpha.join("Cargo.lock"),
            "[[package]]\nname = \"alpha\"\nversion = \"1.0.0\"\n",
        )
        .expect("write lockfile build surface");
        std::fs::write(
            alpha.join(".github/workflows/ci.yml"),
            "name: ci\non: push\n",
        )
        .expect("write workflow build surface");
        std::fs::write(
            beta.join("b.rs"),
            "/// Never walked.\npub fn b() -> u32 { 3 }\n",
        )
        .expect("write sibling root");

        let blob_dir = TempDir::new().expect("blob tempdir");
        let blobs = FsBlobStore::new(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob tempdir"),
        );
        let artifact =
            ArtifactRef::new("example/evict-inventory-vanished", "main").expect("artifact");

        for (subtree, snapshot) in [(&alpha, 1), (&beta, 2)] {
            IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs.clone())
                .with_content_embedding(crate::testing::content_embedding_runtime())
                .ingest(
                    subtree,
                    artifact.clone(),
                    Snapshot::committed(snapshot).expect("committed snapshot"),
                )
                .await
                .expect("real ingest through the production pipeline");
        }

        std::fs::remove_file(alpha.join("gone.rs")).expect("delete the vanished file");
        let mut still_seen: Vec<Utf8PathBuf> = crate::walker::walk(&alpha)
            .expect("re-walk alpha with the production walker")
            .into_iter()
            .map(|walked| walked.path)
            .collect();
        still_seen.push(alpha.join("Cargo.lock"));
        still_seen.push(alpha.join(".github/workflows/ci.yml"));

        let scope = Scope::Artifact(artifact);
        let inventory = file_root_inventory(&storage, &scope, &declared_kinds())
            .await
            .expect("kind read drains HEAD");
        let located = located_file_paths(&storage, &scope)
            .await
            .expect("located arm drains HEAD");

        assert_eq!(
            vanished_paths(&inventory, &located, &alpha, &still_seen),
            vec![alpha.join("gone.rs")]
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
