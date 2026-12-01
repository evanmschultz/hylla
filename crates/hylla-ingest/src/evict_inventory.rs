//! HEAD inventory of the DECLARED file-root kinds, keyed on the root-relative
//! walked path.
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

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use futures::StreamExt;
use hylla_model::{ArtifactRef, Node, NodeIdBuilder, NodeQuery, Scope};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;

/// The walked paths one declared file-root kind currently roots at HEAD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindRoots {
    /// The declared kind, echoed back so a caller can tell a kind that matched
    /// nothing from a kind nobody asked for.
    pub kind: SmolStr,
    /// Each open row's `NodeCore.name`. Under the SHIPPED DEFAULT declaration
    /// every declared kind's producer stamps the walked path there verbatim.
    /// `ingest.file_root_kinds` is user data, so a corpus declaring a kind
    /// whose producer names something else — a basename, a page ordinal —
    /// puts that here instead, and a caller diffing this against a walk must
    /// know which declaration it is reading.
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
            version: None,
            git: None,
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
        version: None,
        git: None,
    });
    let mut paths = BTreeSet::new();
    while let Some(row) = rows.next().await {
        if let Some(locator) = row?.core.locator {
            paths.insert(locator.file_path);
        }
    }
    Ok(paths.into_iter().collect())
}

/// The file roots among the OPEN `rows` of `artifact`, grouped by kind in kind
/// order: every row whose id is the path id of the path it names.
///
/// The in-memory twin of [`file_root_inventory`] for a caller already holding
/// the rows. It keys on identity rather than on a kind list, because the path
/// id is what eviction closes by: a row passing this test is exactly a row an
/// eviction of its name reaches, whatever kind minted it, and a locator-less
/// root — the only row an empty file has — is found like any other.
#[must_use]
pub fn file_roots_in<'a>(
    artifact: &ArtifactRef,
    rows: impl IntoIterator<Item = &'a Node>,
) -> FileRootInventory {
    let mut by_kind: BTreeMap<SmolStr, BTreeSet<Utf8PathBuf>> = BTreeMap::new();
    for row in rows {
        if row.version.is_closed() {
            continue;
        }
        let name = row.core.name.as_str();
        if row.core.id == NodeIdBuilder::new(artifact).segment(name).build() {
            by_kind
                .entry(row.core.kind.clone())
                .or_default()
                .insert(Utf8PathBuf::from(name));
        }
    }
    FileRootInventory {
        kinds: by_kind
            .into_iter()
            .map(|(kind, paths)| KindRoots {
                kind,
                paths: paths.into_iter().collect(),
            })
            .collect(),
    }
}

/// Every distinct path a LOCATED open row among `rows` points at, sorted: the
/// in-memory twin of [`located_file_paths`].
#[must_use]
pub fn located_paths_in<'a>(rows: impl IntoIterator<Item = &'a Node>) -> Vec<Utf8PathBuf> {
    rows.into_iter()
        .filter(|row| row.version.is_open())
        .filter_map(|row| row.core.locator.as_ref())
        .map(|locator| locator.file_path.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Which of this artifact's open paths an eviction pass may retire.
///
/// One artifact id legitimately spans several subtrees, so the two cases are
/// genuinely different questions and the caller is the only party that knows
/// which it is asking. Making that a TYPE rather than a path spelling is what
/// keeps artifact-wide retirement a decision instead of an accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvictionScope {
    /// Every open path in the artifact is a candidate, with no prefix
    /// restriction at all.
    ///
    /// The caller's EXPLICIT choice, never inferred: stored paths carry no
    /// root, so no spelling can tell "the whole artifact" from a caller that
    /// passed the wrong subtree, and the two differ by the whole artifact. So
    /// the caller says which it means.
    WholeArtifact,
    /// Only the open paths sitting COMPONENT-WISE under this root-relative
    /// sub-path of the artifact root.
    ///
    /// A sibling subtree merely sharing the root's string prefix is a different
    /// subtree, and its live rows survive.
    Subtree(Utf8PathBuf),
}

/// A [`EvictionScope::Subtree`] root that restricts nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EvictionRootError {
    /// Refused rather than answered: `Utf8Path::starts_with` admits every path
    /// under a root carrying no normal component, so the subtree restriction
    /// would silently collapse into [`EvictionScope::WholeArtifact`] and the
    /// returned list would retire the whole artifact under a caller that asked
    /// for one subtree.
    #[error(
        "eviction subtree `{walked_root}` names no subtree; use `EvictionScope::WholeArtifact` to retire artifact-wide deliberately"
    )]
    DegenerateRoot {
        /// The spelling as received, so a caller can see which of its own
        /// inputs it passed through unvalidated.
        walked_root: Utf8PathBuf,
    },
}

/// The walked paths this artifact still holds OPEN within `scope` that this
/// walk no longer saw — the eviction list.
///
/// The restriction [`EvictionScope::Subtree`] applies must EXIST for a
/// partial-subtree ingest: one artifact id legitimately spans several subtrees,
/// so an unrestricted difference there retires every row that ingest never
/// walked. WHERE it sits is free — intersection and difference commute — so
/// only its presence is observable, and a subtree root that restricts nothing
/// is refused rather than silently answering the artifact-wide question.
///
/// `still_seen` is this walk's built plus skipped paths PLUS the input path of
/// every build surface. A skipped file is on disk, so retiring it is a false
/// eviction; and [`crate::walker::walk`] keeps a file out of both buckets,
/// naming it in `Walk::not_read` instead, whenever
/// [`crate::skiplist::SkipList::matching_rule`] or
/// [`crate::surfaces::classify::is_surface_owned`] claims it, while
/// [`located_file_paths`] carries those paths back through their producers'
/// whole-file locators — so a walker-only set evicts live build surfaces.
/// THOSE TWO PREDICATES ARE THE RULE. A caller composing `still_seen` from a
/// list of spellings instead evicts the first live file whose extension or
/// name the predicates accept and the list does not carry.
///
/// Paths compare ROOT-RELATIVE ([`crate::walker::WalkedFile::path`]): walked
/// paths, file-root names and located `file_path` values are all relative to
/// the ingest root, and a `Subtree` root is a sub-path of that one artifact
/// root. Separately rooted ingests under one artifact therefore share one path
/// namespace. An absolute or otherwise mismatched `Subtree` spelling prefixes
/// nothing and yields an empty list — under-eviction, never the retirement of
/// live rows.
///
/// # Errors
/// [`EvictionRootError::DegenerateRoot`] when a [`EvictionScope::Subtree`] root
/// carries no normal component.
pub fn vanished_paths(
    inventory: &FileRootInventory,
    located: &[Utf8PathBuf],
    scope: &EvictionScope,
    still_seen: &[Utf8PathBuf],
) -> Result<Vec<Utf8PathBuf>, EvictionRootError> {
    if let EvictionScope::Subtree(walked_root) = scope
        && !walked_root
            .components()
            .any(|component| matches!(component, Utf8Component::Normal(_)))
    {
        return Err(EvictionRootError::DegenerateRoot {
            walked_root: walked_root.clone(),
        });
    }
    let under_root: BTreeSet<&Utf8Path> = inventory
        .kinds
        .iter()
        .flat_map(|entry| entry.paths.iter())
        .chain(located.iter())
        .map(Utf8PathBuf::as_path)
        .filter(|path| match scope {
            EvictionScope::WholeArtifact => true,
            EvictionScope::Subtree(walked_root) => path.starts_with(walked_root),
        })
        .collect();
    let seen: BTreeSet<&Utf8Path> = still_seen.iter().map(Utf8PathBuf::as_path).collect();
    // BTreeSet both dedupes the two arms and fixes the output order a caller
    // diffing runs needs.
    Ok(under_root
        .difference(&seen)
        .map(|path| (*path).to_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use hylla_blob_fs::FsBlobStore;
    use hylla_config::{Cascade, INGEST_DEFAULTS_TOML, Layer, resolve_file_root_kinds};
    use hylla_doc::PdfiumDocLoader;
    use hylla_model::{ArtifactRef, Snapshot};
    use hylla_storage_sqlite::SqliteStorage;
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

    /// Keeps the tempdirs alive for the corpus's lifetime — an on-disk SQLite
    /// file whose directory is dropped stops answering.
    struct Corpus {
        storage: SqliteStorage,
        scope: Scope,
        code_paths: Vec<Utf8PathBuf>,
        doc_path: Utf8PathBuf,
        _db: TempDir,
        _blobs: TempDir,
        _repo: TempDir,
    }

    /// One real `IngestPipeline` run into a real ON-DISK SQLite corpus over a
    /// tempdir holding `code_roots` Rust files, one markdown file and NO
    /// doc-route file, so `doc.Doc` is a declared kind matching zero rows.
    ///
    /// `open_local` yields a vector-LESS adapter, and an ingest carrying
    /// eligible content is rejected before any write without a declaration, so
    /// the width is configured before the schema and the runtime attached.
    async fn ingest_fixture(code_roots: usize) -> Corpus {
        let db_dir = TempDir::new().expect("db tempdir");
        let storage = SqliteStorage::open_local(db_dir.path().join("hylla.db"))
            .await
            .expect("open on-disk SQLite");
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
            code_paths.push(Utf8PathBuf::from(name));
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
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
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
            doc_path: Utf8PathBuf::from("README.md"),
            _db: db_dir,
            _blobs: blob_dir,
            _repo: repo_dir,
        }
    }

    /// The whole returned value against one literal: every `file.Source` root,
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
                        kind: "file.Source".into(),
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
                    KindRoots {
                        kind: "plain-text.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "jsonl.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "dotenv.File".into(),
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
        let storage = SqliteStorage::open_local(db_dir.path().join("hylla.db"))
            .await
            .expect("open on-disk SQLite");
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
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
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
                    Utf8PathBuf::from(".github/workflows/ci.yml"),
                    Utf8PathBuf::from("Cargo.lock"),
                    Utf8PathBuf::from("lib.rs"),
                ],
                vec![Utf8PathBuf::from("lib.rs")],
            )
        );
    }

    /// The two reads plus the walk an eviction pass over this artifact would
    /// see, every one of them produced by the real pipeline and real walker.
    ///
    /// The tempdirs stay owned so the on-disk SQLite file and the walked tree
    /// outlive the reads taken from them.
    struct VanishedFixture {
        inventory: FileRootInventory,
        located: Vec<Utf8PathBuf>,
        alpha: Utf8PathBuf,
        alpha2: Utf8PathBuf,
        beta: Utf8PathBuf,
        still_seen: Vec<Utf8PathBuf>,
        _db: TempDir,
        _blobs: TempDir,
        _repo: TempDir,
    }

    /// One real ingest of ONE artifact root seeds subtree `alpha`, the disjoint
    /// subtree `beta`, and `alpha2` — a sibling sharing `alpha`'s STRING prefix
    /// but no component prefix, which is what tells a component-wise
    /// restriction from a string one. Every path is relative to that root.
    ///
    /// The build surfaces: a lockfile and a Dockerfile, both of which
    /// [`crate::surfaces::classify::is_surface_owned`] drops, both
    /// in `alpha`; and a `.yml` and a `.yaml` workflow at the root's own
    /// `.github/workflows`, the one directory the workflow walker scans. The
    /// two workflow spellings are both live, so a still-seen set composed from
    /// one spelling rather than from the predicate returns the other as
    /// vanished under the artifact-wide scope. None reaches the walk's built or
    /// skipped buckets, all are on disk, and all are carried by the located arm
    /// — so the still-seen set adds them, exactly as a production caller must.
    ///
    /// Two `alpha` files are deleted before the re-walk, which re-walks
    /// `alpha` alone and prefixes its root-relative results with `alpha`, so
    /// `beta` and `alpha2` are never re-walked. The expected list has two
    /// elements in a determinate order.
    async fn vanished_fixture() -> VanishedFixture {
        let db_dir = TempDir::new().expect("db tempdir");
        let storage = SqliteStorage::open_local(db_dir.path().join("hylla.db"))
            .await
            .expect("open on-disk SQLite");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure schema");

        let repo_dir = TempDir::new().expect("repo tempdir");
        let root = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
        let alpha = root.join("alpha");
        let alpha2 = root.join("alpha2");
        let beta = root.join("beta");
        std::fs::create_dir_all(&alpha).expect("alpha dir");
        std::fs::create_dir_all(root.join(".github/workflows")).expect("root workflows dir");
        std::fs::create_dir_all(&alpha2).expect("alpha2 dir");
        std::fs::create_dir_all(&beta).expect("beta dir");
        std::fs::write(alpha.join("a.rs"), "/// Stays.\npub fn a() -> u32 { 1 }\n")
            .expect("write surviving root");
        std::fs::write(
            alpha.join("gone.rs"),
            "/// Vanishes.\npub fn g() -> u32 { 2 }\n",
        )
        .expect("write first vanishing root");
        std::fs::write(
            alpha.join("vanished.rs"),
            "/// Vanishes too.\npub fn v() -> u32 { 4 }\n",
        )
        .expect("write second vanishing root");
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
            root.join(".github/workflows/ci.yml"),
            "name: ci\non: push\n",
        )
        .expect("write workflow build surface");
        std::fs::write(
            root.join(".github/workflows/release.yaml"),
            "name: release\non: tag\n",
        )
        .expect("write yaml-spelled workflow build surface");
        std::fs::write(alpha.join("Dockerfile"), "FROM scratch\n")
            .expect("write dockerfile build surface");
        std::fs::write(
            alpha2.join("live.rs"),
            "/// A string-prefix sibling that stays.\npub fn l() -> u32 { 5 }\n",
        )
        .expect("write prefix-sibling root");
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

        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &root,
                artifact.clone(),
                Snapshot::committed(1).expect("committed snapshot"),
            )
            .await
            .expect("real ingest through the production pipeline");

        std::fs::remove_file(alpha.join("gone.rs")).expect("delete the first vanished file");
        std::fs::remove_file(alpha.join("vanished.rs")).expect("delete the second vanished file");
        let (alpha, alpha2, beta) = (
            Utf8PathBuf::from("alpha"),
            Utf8PathBuf::from("alpha2"),
            Utf8PathBuf::from("beta"),
        );
        let mut still_seen: Vec<Utf8PathBuf> = crate::walker::walk(&root.join(&alpha))
            .expect("re-walk alpha with the production walker")
            .files
            .into_iter()
            .map(|walked| alpha.join(walked.path))
            .collect();
        still_seen.push(alpha.join("Cargo.lock"));
        still_seen.push(Utf8PathBuf::from(".github/workflows/ci.yml"));
        still_seen.push(Utf8PathBuf::from(".github/workflows/release.yaml"));
        still_seen.push(alpha.join("Dockerfile"));

        let scope = Scope::Artifact(artifact);
        let inventory = file_root_inventory(&storage, &scope, &declared_kinds())
            .await
            .expect("kind read drains HEAD");
        let located = located_file_paths(&storage, &scope)
            .await
            .expect("located arm drains HEAD");

        VanishedFixture {
            inventory,
            located,
            alpha,
            alpha2,
            beta,
            still_seen,
            _db: db_dir,
            _blobs: blob_dir,
            _repo: repo_dir,
        }
    }

    /// One ordered equality over the whole composition.
    ///
    /// Red if `beta` or the string-prefix sibling `alpha2` leaks in, if the
    /// still-present `a.rs` or `README.md` is retired, if any live build
    /// surface — either workflow spelling, the lockfile, the Dockerfile — is
    /// retired, if a path both arms carry appears twice, or if the output
    /// order moves.
    #[tokio::test]
    async fn vanished_set_equals_expected_over_deletion_non_walked_sibling_and_present_but_unbuilt()
    {
        let fixture = vanished_fixture().await;

        assert_eq!(
            vanished_paths(
                &fixture.inventory,
                &fixture.located,
                &EvictionScope::Subtree(fixture.alpha.clone()),
                &fixture.still_seen,
            )
            .expect("a real subtree root is accepted"),
            vec![
                fixture.alpha.join("gone.rs"),
                fixture.alpha.join("vanished.rs"),
            ]
        );
    }

    /// The same inputs under the OTHER scope: no prefix restriction, so the
    /// never-walked `beta` and the string-prefix sibling `alpha2` are in the
    /// difference too.
    ///
    /// That is the documented meaning of the caller asking artifact-wide, not
    /// a leak — which is why it can only be reached by naming
    /// [`EvictionScope::WholeArtifact`] and never by a degenerate spelling.
    #[tokio::test]
    async fn whole_artifact_scope_returns_the_artifact_wide_difference() {
        let fixture = vanished_fixture().await;

        assert_eq!(
            vanished_paths(
                &fixture.inventory,
                &fixture.located,
                &EvictionScope::WholeArtifact,
                &fixture.still_seen,
            )
            .expect("the whole-artifact scope has no root to refuse"),
            vec![
                fixture.alpha.join("gone.rs"),
                fixture.alpha.join("vanished.rs"),
                fixture.alpha2.join("live.rs"),
                fixture.beta.join("b.rs"),
            ]
        );
    }

    /// Accept-vs-control on the SAME real inputs: a `Subtree` naming a subtree
    /// answers, a `Subtree` naming none is refused with its spelling named.
    ///
    /// Every component kind that is not `Normal` is here — none, root, current
    /// and parent — so a predicate recognising particular spellings rather
    /// than ranging over the components fails this. Without the refusal
    /// `starts_with` admits every open path, and a caller that asked for one
    /// subtree silently retires the whole artifact.
    #[tokio::test]
    async fn a_degenerate_subtree_root_is_refused_rather_than_listing_the_whole_artifact() {
        let fixture = vanished_fixture().await;

        assert!(
            !vanished_paths(
                &fixture.inventory,
                &fixture.located,
                &EvictionScope::Subtree(fixture.alpha.clone()),
                &fixture.still_seen,
            )
            .expect("a real subtree root is accepted")
            .is_empty(),
            "control: these inputs do produce a list under a real subtree root"
        );

        for spelling in ["", "/", ".", ".."] {
            assert_eq!(
                vanished_paths(
                    &fixture.inventory,
                    &fixture.located,
                    &EvictionScope::Subtree(Utf8PathBuf::from(spelling)),
                    &fixture.still_seen,
                ),
                Err(EvictionRootError::DegenerateRoot {
                    walked_root: Utf8PathBuf::from(spelling),
                }),
                "subtree root `{spelling}` restricts nothing and must be refused"
            );
        }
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
                        kind: "file.Source".into(),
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
                    KindRoots {
                        kind: "plain-text.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "jsonl.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "dotenv.File".into(),
                        paths: Vec::new(),
                    },
                ],
            }
        );
    }

    fn in_memory_artifact() -> ArtifactRef {
        ArtifactRef::new("example/evict-inventory-rows", "main").expect("artifact")
    }

    /// A window opened at `start` and closed at `end`.
    fn closed(start: i64, end: i64) -> hylla_model::SnapshotWindow {
        hylla_model::SnapshotWindow::open(Snapshot::new(start))
            .close(Snapshot::new(end))
            .expect("the end is after the start")
    }

    /// A locator-less file root: its id is the path id of the path it names.
    fn root_row(kind: &str, path: &str, version: hylla_model::SnapshotWindow) -> Node {
        Node {
            core: hylla_model::NodeCore {
                id: NodeIdBuilder::new(&in_memory_artifact())
                    .segment(path)
                    .build(),
                scope: Scope::Artifact(in_memory_artifact()),
                kind: kind.into(),
                name: path.into(),
                ..hylla_model::NodeCore::default()
            },
            version,
            enrichment: None,
        }
    }

    /// A declaration named `name` located in the file at `path`.
    fn located_row(name: &str, path: &str, version: hylla_model::SnapshotWindow) -> Node {
        let hash = hylla_model::HashHex::parse("ef46db3751d8e999").expect("hash");
        Node {
            core: hylla_model::NodeCore {
                id: NodeIdBuilder::new(&in_memory_artifact())
                    .segment(name)
                    .build(),
                scope: Scope::Artifact(in_memory_artifact()),
                kind: "code.Function".into(),
                name: name.into(),
                locator: Some(hylla_model::Locator {
                    file_path: path.into(),
                    start_byte: 0,
                    end_byte: 1,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 1,
                    region_hash: hash.clone(),
                    file_raw_hash: hash.clone(),
                    file_norm_hash: hash,
                }),
                ..hylla_model::NodeCore::default()
            },
            version,
            enrichment: None,
        }
    }

    /// Only an open file root is in the in-memory inventory: a closed root of
    /// the same kind is left out, and a kind holding only closed roots has no
    /// entry.
    #[test]
    fn file_roots_in_counts_open_roots_and_skips_closed_ones() {
        let open = hylla_model::SnapshotWindow::open(Snapshot::new(2));
        let rows = [
            root_row("file.Source", "live.rs", open),
            root_row("file.Source", "gone.rs", closed(1, 2)),
            root_row("doc.File", "old.md", closed(1, 2)),
        ];

        assert_eq!(
            file_roots_in(&in_memory_artifact(), &rows),
            FileRootInventory {
                kinds: vec![KindRoots {
                    kind: "file.Source".into(),
                    paths: vec![Utf8PathBuf::from("live.rs")],
                }],
            }
        );
    }

    /// Only an open located row gives its path: a closed row's file is left
    /// out.
    #[test]
    fn located_paths_in_returns_open_rows_paths_and_skips_closed_ones() {
        let open = hylla_model::SnapshotWindow::open(Snapshot::new(2));
        let rows = [
            located_row("live_fn", "live.rs", open),
            located_row("gone_fn", "gone.rs", closed(1, 2)),
        ];

        assert_eq!(located_paths_in(&rows), vec![Utf8PathBuf::from("live.rs")]);
    }
}
