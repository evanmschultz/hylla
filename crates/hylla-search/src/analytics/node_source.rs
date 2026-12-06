//! Where one node's source is on this machine: the file and the lines an
//! editor opens for it.
//!
//! The corpus holds root-relative paths only, so the file on disk is the
//! artifact's recorded checkout joined to the node's locator. That join lives
//! here, with the check that keeps it inside the checkout, so no client ever
//! builds a path. The read is one node row by id and one recorded root: no
//! edge and no scope scan. The check looks at what the joined path reaches on
//! disk, so a link inside the checkout cannot lead the editor out of it; it
//! reads no file and follows no link to its bytes.

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;

use hylla_model::{ArtifactRef, NodeId, Scope};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;

/// What [`ArtifactRoots::artifact_root`] answers: the recorded checkout, if
/// any, or the host store's own failure.
pub type RootRead<'f> = Pin<
    Box<
        dyn Future<Output = Result<Option<PathBuf>, Box<dyn std::error::Error + Send + Sync>>>
            + Send
            + 'f,
    >,
>;

/// Where an artifact's checkout is on this machine.
///
/// A port because the host owns the store the root is recorded in: ingest
/// writes it there, as machine-local state the corpus never holds.
pub trait ArtifactRoots: Send + Sync {
    /// The ABSOLUTE checkout `artifact` was last ingested from on this
    /// machine, or `None` when it was never ingested here.
    fn artifact_root<'s, 'a, 'f>(&'s self, artifact: &'a ArtifactRef) -> RootRead<'f>
    where
        's: 'f,
        'a: 'f;
}

/// One node's source: the file and its lines, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeSource {
    /// The node's span, in a file on this machine.
    Found {
        /// The file, absolute: the recorded checkout joined to the locator's
        /// root-relative path.
        absolute_path: String,
        /// First line of the span, 1-based.
        start_line: u32,
        /// Last line the span holds a character of, 1-based: a span that
        /// ends at column 0 ends on the line before.
        end_line: u32,
    },
    /// No file can be named for the node.
    NoSource {
        /// Why.
        reason: NoSourceReason,
    },
}

/// Why a node has no source on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoSourceReason {
    /// The node is not a span of a file: it carries no locator.
    NoLocator,
    /// The scope has no checkout on this machine: the corpus has none, an
    /// artifact has none until it is ingested here, and a recorded checkout
    /// that is not on disk (gone, or a link to nothing) is none.
    NoRoot,
    /// The locator's path is absolute or climbs out of the checkout, or a link
    /// on its way leads out of the checkout, so a join would name a file
    /// outside the artifact.
    OutsideRoot,
    /// A part of the path on disk cannot be followed: a link on its way leads
    /// to nothing or into a loop, or a folder on its way may not be searched.
    /// No one can say where the path leads, so no file is named.
    UnreachablePath,
}

/// Where node `id` of `scope` is on this machine, at the scope's head.
///
/// Reads the one node row ([`Storage::get_node`]) and, for a located node of
/// an artifact, the one recorded root. A node with no locator is
/// [`NoSourceReason::NoLocator`] in any scope; a located corpus node is
/// [`NoSourceReason::NoRoot`], as is one whose recorded checkout is not on
/// disk. A file that is not on disk in a checkout that is is still
/// [`NodeSource::Found`]: the editor says it is missing.
///
/// # Errors
/// [`SearchError::Storage`] when the node read fails, a missing node
/// included; [`SearchError::ArtifactRoot`] when the root store fails or holds
/// a root that is not an absolute UTF-8 path.
pub async fn node_source<S, R>(
    storage: &S,
    roots: &R,
    scope: &Scope,
    id: &NodeId,
) -> Result<NodeSource, SearchError>
where
    S: Storage + ?Sized,
    R: ArtifactRoots + ?Sized,
{
    let none = |reason| Ok(NodeSource::NoSource { reason });
    let node = storage.get_node(scope, id).await?;
    let Some(locator) = node.core.locator else {
        return none(NoSourceReason::NoLocator);
    };
    let Scope::Artifact(artifact) = scope else {
        return none(NoSourceReason::NoRoot);
    };
    let Some(relative) = inside_root(locator.file_path.as_std_path()) else {
        return none(NoSourceReason::OutsideRoot);
    };
    let Some(root) = roots
        .artifact_root(artifact)
        .await
        .map_err(SearchError::ArtifactRoot)?
    else {
        return none(NoSourceReason::NoRoot);
    };
    if !root.is_absolute() {
        return Err(SearchError::ArtifactRoot(
            format!("the recorded checkout {} is not absolute", root.display()).into(),
        ));
    }
    let file = root.join(relative);
    // A checkout that is not on disk (gone, or a link to nothing) holds no
    // file, so it is no root at all.
    let Ok(real_root) = tokio::fs::canonicalize(&root).await else {
        return none(NoSourceReason::NoRoot);
    };
    // A path that cannot be followed says nothing of where it leads, so it is
    // told apart from one that leads to a real place outside.
    let Some(real_file) = real_path(&file).await else {
        return none(NoSourceReason::UnreachablePath);
    };
    if !real_file.starts_with(&real_root) {
        return none(NoSourceReason::OutsideRoot);
    }
    let absolute_path = file.into_os_string().into_string().map_err(|bad| {
        SearchError::ArtifactRoot(format!("the recorded checkout {bad:?} is not UTF-8").into())
    })?;
    // A span that ends at column 0 holds nothing of its end line, and an
    // editor selects the last line whole.
    let end_line = if locator.end_col == 0 && locator.end_line > locator.start_line {
        locator.end_line - 1
    } else {
        locator.end_line
    };
    Ok(NodeSource::Found {
        absolute_path,
        start_line: locator.start_line,
        end_line,
    })
}

/// `path` as a path below a root, or `None` when joining it to one could
/// leave the root: it is absolute, holds a `..`, or names no file at all.
fn inside_root(path: &Path) -> Option<PathBuf> {
    let mut below = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => below.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!below.as_os_str().is_empty()).then_some(below)
}

/// Where `path` is on disk with every link on its way followed: its deepest
/// part that exists, resolved, with the parts that do not exist joined on.
///
/// A missing part cannot be a link, so the resolved form of what exists
/// decides where the whole path leads. `None` when a part that exists cannot
/// be resolved (a link to nothing, a loop of links, a folder this user may not
/// search), since then no one can say where the path leads. Reads metadata
/// only.
async fn real_path(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        match tokio::fs::symlink_metadata(at).await {
            Ok(_) => break,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                missing.push(at.file_name()?);
                at = at.parent()?;
            }
            Err(_) => return None,
        }
    }
    let mut real = tokio::fs::canonicalize(at).await.ok()?;
    real.extend(missing.into_iter().rev());
    Some(real)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;

    use hylla_model::{
        ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
        corpus_concept_namespace,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analytics::counting_storage::CountingNodeRows;
    use crate::analytics::scratch::Scratch;

    /// The recorded roots, by artifact: a hand-written stand-in for the host's
    /// settings store.
    struct Roots(HashMap<ArtifactRef, PathBuf>);

    impl ArtifactRoots for Roots {
        fn artifact_root<'s, 'a, 'f>(&'s self, artifact: &'a ArtifactRef) -> RootRead<'f>
        where
            's: 'f,
            'a: 'f,
        {
            Box::pin(async move { Ok(self.0.get(artifact).cloned()) })
        }
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/node-source-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    /// A checkout on disk, recorded as the artifact's root, removed with the
    /// guard.
    fn checkout(test: &str) -> (Scratch, Roots) {
        let scratch = Scratch::new(&format!("node-source-{test}"));
        let root = scratch.0.join("checkout");
        std::fs::create_dir_all(&root).expect("checkout");
        let roots = Roots(HashMap::from([(artifact(), root)]));
        (scratch, roots)
    }

    /// The root `roots` records for the artifact.
    fn root_of(roots: &Roots) -> &Path {
        roots.0.get(&artifact()).expect("a recorded root")
    }

    /// `path` below `root`, as a found answer names it.
    fn found_at(root: &Path, path: &str) -> NodeSource {
        found(root.join(path).to_str().expect("UTF-8"))
    }

    fn locator(file_path: &str) -> Locator {
        Locator {
            file_path: String::from(file_path).into(),
            start_byte: 40,
            end_byte: 90,
            start_line: 3,
            start_col: 0,
            end_line: 7,
            end_col: 1,
            region_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    fn node(name: &str, locator: Option<Locator>) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact()).segment(name).build(),
                scope: scope(),
                kind: "code.Function".into(),
                name: name.into(),
                locator,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        }
    }

    async fn store(nodes: Vec<Node>) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        storage
    }

    fn found(path: &str) -> NodeSource {
        NodeSource::Found {
            absolute_path: path.to_owned(),
            start_line: 3,
            end_line: 7,
        }
    }

    fn no_source(reason: NoSourceReason) -> NodeSource {
        NodeSource::NoSource { reason }
    }

    /// Each node's answer, case by case: a located node of a recorded checkout
    /// is that checkout's file at the node's lines; every other case names its
    /// reason and builds no path.
    #[tokio::test]
    async fn a_node_source_is_its_checkout_file_at_its_lines_or_a_named_reason() {
        let (_scratch, roots) = checkout("cases");
        let root = root_of(&roots);
        let cases = [
            (
                "located",
                Some(locator("src/lib.rs")),
                found_at(root, "src/lib.rs"),
            ),
            (
                "dotted",
                Some(locator("./src/a.rs")),
                found_at(root, "src/a.rs"),
            ),
            ("no_locator", None, no_source(NoSourceReason::NoLocator)),
            (
                "climbs_out",
                Some(locator("src/../../etc/passwd")),
                no_source(NoSourceReason::OutsideRoot),
            ),
            (
                "absolute",
                Some(locator("/etc/passwd")),
                no_source(NoSourceReason::OutsideRoot),
            ),
            // Ingest writes no absolute locator, so even one that names a
            // file inside the checkout is refused, never opened as it stands.
            (
                "absolute_inside_the_checkout",
                Some(locator("/work/checkout/src/lib.rs")),
                no_source(NoSourceReason::OutsideRoot),
            ),
            (
                "empty",
                Some(locator("")),
                no_source(NoSourceReason::OutsideRoot),
            ),
        ];
        let storage = store(cases.iter().map(|(n, l, _)| node(n, l.clone())).collect()).await;
        for (name, _, want) in cases {
            let id = node(name, None).core.id;
            let got = node_source(&storage, &roots, &scope(), &id)
                .await
                .expect("the read answers");
            assert_eq!(got, want, "case {name}");
        }
    }

    /// An artifact never ingested on this machine has no checkout to join to.
    #[tokio::test]
    async fn an_artifact_with_no_recorded_root_has_no_source() {
        let located = node("located", Some(locator("src/lib.rs")));
        let storage = store(vec![located.clone()]).await;
        let got = node_source(&storage, &Roots(HashMap::new()), &scope(), &located.core.id)
            .await
            .expect("the read answers");
        assert_eq!(got, no_source(NoSourceReason::NoRoot));
    }

    /// A corpus node is asked for by its one row: a concept, which is part of
    /// no file, says so; a corpus node with a file has no checkout to join it
    /// to.
    #[tokio::test]
    async fn a_corpus_node_names_whether_it_has_a_file() {
        let (_scratch, roots) = checkout("corpus");
        let corpus_node = |name: &str, locator: Option<Locator>| {
            let mut node = node(name, locator);
            node.core.id = NodeIdBuilder::new(&corpus_concept_namespace())
                .segment(name)
                .build();
            node.core.scope = Scope::Corpus;
            node
        };
        let cases = [
            ("concept", None, no_source(NoSourceReason::NoLocator)),
            (
                "located",
                Some(locator("src/lib.rs")),
                no_source(NoSourceReason::NoRoot),
            ),
        ];
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: cases
                    .iter()
                    .map(|(n, l, _)| corpus_node(n, l.clone()))
                    .collect(),
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let storage = CountingNodeRows::new(storage);
        for (name, _, want) in cases {
            let id = corpus_node(name, None).core.id;
            let before = storage.point_reads.load(Ordering::SeqCst);
            let got = node_source(&storage, &roots, &Scope::Corpus, &id)
                .await
                .expect("the read answers");
            assert_eq!(got, want, "case {name}");
            assert_eq!(
                storage.point_reads.load(Ordering::SeqCst) - before,
                1,
                "case {name}: one node row"
            );
        }
    }

    /// The read is the one node row by id: no scope scan and no edge.
    #[tokio::test]
    async fn the_read_is_one_node_row_and_no_edge() {
        let (_scratch, roots) = checkout("one-row");
        let located = node("located", Some(locator("src/lib.rs")));
        let others = (0..20).map(|i| node(&format!("other_{i}"), None));
        let storage = CountingNodeRows::new(
            store(std::iter::once(located.clone()).chain(others).collect()).await,
        );
        let got = node_source(&storage, &roots, &scope(), &located.core.id)
            .await
            .expect("the read answers");
        assert_eq!(got, found_at(root_of(&roots), "src/lib.rs"));
        assert_eq!(
            (
                storage.point_reads.load(Ordering::SeqCst),
                storage.node_rows.load(Ordering::SeqCst),
                storage.edge_rows.load(Ordering::SeqCst),
            ),
            (1, 0, 0)
        );
    }

    /// A node the scope does not hold is the storage's own not-found, never a
    /// reason that hides it.
    #[tokio::test]
    async fn a_missing_node_is_the_storage_not_found() {
        let (_scratch, roots) = checkout("missing-node");
        let storage = store(Vec::new()).await;
        let error = node_source(&storage, &roots, &scope(), &node("gone", None).core.id)
            .await
            .expect_err("a missing node is an error");
        assert!(
            matches!(
                error,
                SearchError::Storage(hylla_storage::StorageError::NodeNotFound { .. })
            ),
            "{error:?}"
        );
    }

    /// A root the store holds as a relative path is refused, never resolved
    /// against the process's working folder.
    #[tokio::test]
    async fn a_relative_recorded_root_is_refused() {
        let located = node("located", Some(locator("src/lib.rs")));
        let storage = store(vec![located.clone()]).await;
        let relative = Roots(HashMap::from([(artifact(), PathBuf::from("checkout"))]));
        let error = node_source(&storage, &relative, &scope(), &located.core.id)
            .await
            .expect_err("a relative root is refused");
        assert!(matches!(error, SearchError::ArtifactRoot(_)), "{error:?}");
    }

    /// A span that ends at column 0 ends before that line: a Markdown
    /// section's end is the next heading's first column, and the editor
    /// selects its last line whole, so the answer's last line is the one
    /// before. A span inside one line keeps its line.
    #[tokio::test]
    async fn a_span_that_ends_at_column_zero_ends_on_the_line_before() {
        let (_scratch, roots) = checkout("column-zero");
        let at = |start_line, end_line| Locator {
            start_line,
            end_line,
            end_col: 0,
            ..locator("doc/a.md")
        };
        let cases = [
            ("section", at(3, 7), 6),
            ("empty_at_line_start", at(3, 3), 3),
        ];
        let storage = store(
            cases
                .iter()
                .map(|(n, l, _)| node(n, Some(l.clone())))
                .collect(),
        )
        .await;
        for (name, _, want_end) in cases {
            let id = node(name, None).core.id;
            let got = node_source(&storage, &roots, &scope(), &id)
                .await
                .expect("the read answers");
            let NodeSource::Found { end_line, .. } = got else {
                panic!("case {name}: {got:?}");
            };
            assert_eq!(end_line, want_end, "case {name}");
        }
    }

    /// Gives a folder a test locked its rights back, before the scratch folder
    /// is removed.
    #[cfg(unix)]
    struct Unlock(PathBuf);

    #[cfg(unix)]
    impl Drop for Unlock {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    /// The containment check holds on the file the path reaches on disk, not
    /// only on its text: a link that leads out of the checkout, by the file or
    /// by a folder on the way, is outside; a link that stays inside is fine; a
    /// file that is not there keeps its answer, unless a link on the way leads
    /// out. A path no one can follow (a link to nothing, a loop of links, a
    /// folder this user may not search) is unreachable, not outside. The scratch folder sits under the temporary
    /// folder, which on macOS is itself reached through a link (`/var` is
    /// `/private/var`), so the root as recorded is not its resolved form.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_check_holds_on_the_file_the_path_reaches_on_disk() {
        use std::fs::Permissions;
        use std::os::unix::fs::{PermissionsExt, symlink};

        let scratch = Scratch::new("node-source-reaches");
        let top = scratch.0.clone();
        let checkout = top.join("checkout");
        let outside = top.join("outside");
        std::fs::create_dir_all(checkout.join("src")).expect("checkout");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(checkout.join("src/lib.rs"), "fn a() {}\n").expect("inside file");
        std::fs::write(outside.join("secret.rs"), "fn b() {}\n").expect("outside file");
        symlink(outside.join("secret.rs"), checkout.join("src/out.rs")).expect("link out");
        symlink(checkout.join("src/lib.rs"), checkout.join("src/in.rs")).expect("link in");
        symlink("src/lib.rs", checkout.join("near.rs")).expect("relative link in");
        symlink(&outside, checkout.join("linked")).expect("folder link out");
        symlink(outside.join("gone.rs"), checkout.join("dangling.rs")).expect("link to nothing");
        symlink(
            checkout.join("src/gone.rs"),
            checkout.join("dangling_in.rs"),
        )
        .expect("link inside to nothing");
        symlink(checkout.join("loop_b.rs"), checkout.join("loop_a.rs")).expect("loop a");
        symlink(checkout.join("loop_a.rs"), checkout.join("loop_b.rs")).expect("loop b");
        symlink(&checkout, top.join("checkout_link")).expect("root link");
        // A sibling whose name starts with the checkout's: only a compare of
        // whole path parts tells it is outside.
        std::fs::create_dir_all(top.join("checkout-evil")).expect("sibling");
        std::fs::write(top.join("checkout-evil/x.rs"), "fn c() {}\n").expect("sibling file");
        symlink(top.join("checkout-evil/x.rs"), checkout.join("sib.rs")).expect("sibling link");

        let at = |root: &Path, path: &str| found(root.join(path).to_str().expect("UTF-8"));
        let outside = || no_source(NoSourceReason::OutsideRoot);
        let unreachable = || no_source(NoSourceReason::UnreachablePath);
        let linked_root = top.join("checkout_link");
        let locked = checkout.join("locked");
        std::fs::create_dir_all(&locked).expect("locked folder");
        std::fs::write(locked.join("x.rs"), "fn d() {}\n").expect("locked file");
        std::fs::set_permissions(&locked, Permissions::from_mode(0o000)).expect("lock");
        let _unlock = Unlock(locked.clone());
        // A user who may search any folder (root) passes the lock, so the
        // case cannot say what it means to.
        let lock_holds = std::fs::symlink_metadata(locked.join("x.rs")).is_err();
        let mut cases = vec![
            (
                "plain",
                &checkout,
                "src/lib.rs",
                at(&checkout, "src/lib.rs"),
            ),
            ("file_link_out", &checkout, "src/out.rs", outside()),
            (
                "file_link_in",
                &checkout,
                "src/in.rs",
                at(&checkout, "src/in.rs"),
            ),
            (
                "relative_link_in",
                &checkout,
                "near.rs",
                at(&checkout, "near.rs"),
            ),
            ("folder_link_out", &checkout, "linked/secret.rs", outside()),
            (
                "missing_behind_folder_link_out",
                &checkout,
                "linked/none.rs",
                outside(),
            ),
            ("link_to_nothing", &checkout, "dangling.rs", unreachable()),
            (
                "link_inside_to_nothing",
                &checkout,
                "dangling_in.rs",
                unreachable(),
            ),
            ("link_loop", &checkout, "loop_a.rs", unreachable()),
            (
                "through_a_link_loop",
                &checkout,
                "loop_a.rs/x.rs",
                unreachable(),
            ),
            ("unreadable_folder", &checkout, "locked/x.rs", unreachable()),
            (
                "link_to_a_sibling_with_the_same_start",
                &checkout,
                "sib.rs",
                outside(),
            ),
            // A file on the way is a folder that is not there, so the path
            // names a missing file inside the checkout.
            (
                "through_a_file",
                &checkout,
                "src/lib.rs/x.rs",
                at(&checkout, "src/lib.rs/x.rs"),
            ),
            (
                "missing_file",
                &checkout,
                "src/none.rs",
                at(&checkout, "src/none.rs"),
            ),
            (
                "missing_folder",
                &checkout,
                "gone/none.rs",
                at(&checkout, "gone/none.rs"),
            ),
            (
                "root_is_a_link",
                &linked_root,
                "src/lib.rs",
                at(&linked_root, "src/lib.rs"),
            ),
            (
                "root_is_a_link_file_link_out",
                &linked_root,
                "src/out.rs",
                outside(),
            ),
        ];
        if !lock_holds {
            eprintln!(
                "skipped case unreadable_folder: this user may search a folder locked to everyone"
            );
            cases.retain(|(name, ..)| *name != "unreadable_folder");
        }
        let storage = store(
            cases
                .iter()
                .map(|(n, _, path, _)| node(n, Some(locator(path))))
                .collect(),
        )
        .await;
        for (name, root, _, want) in cases {
            let roots = Roots(HashMap::from([(artifact(), root.clone())]));
            let id = node(name, None).core.id;
            let got = node_source(&storage, &roots, &scope(), &id)
                .await
                .expect("the read answers");
            assert_eq!(got, want, "case {name}");
        }
    }

    /// A recorded checkout that is not on disk is no folder on this computer,
    /// whether it is gone or a link to nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_recorded_checkout_that_is_not_on_disk_has_no_root() {
        let scratch = Scratch::new("node-source-root-not-on-disk");
        let link_to_nothing = scratch.0.join("checkout_link");
        std::os::unix::fs::symlink(scratch.0.join("gone"), &link_to_nothing).expect("root link");
        let cases = [
            ("link_to_nothing", link_to_nothing),
            ("gone", scratch.0.join("gone_checkout")),
            (
                "gone_with_its_parent",
                scratch.0.join("gone_parent/checkout"),
            ),
        ];
        let located = node("located", Some(locator("src/lib.rs")));
        let storage = store(vec![located.clone()]).await;
        for (name, root) in cases {
            let roots = Roots(HashMap::from([(artifact(), root)]));
            let got = node_source(&storage, &roots, &scope(), &located.core.id)
                .await
                .expect("the read answers");
            assert_eq!(got, no_source(NoSourceReason::NoRoot), "case {name}");
        }
    }

    /// The wire shape the app reads.
    #[test]
    fn the_wire_shape_names_its_kind_and_reason() {
        assert_eq!(
            serde_json::to_value(found("/w/a.rs")).unwrap(),
            serde_json::json!({
                "kind": "found", "absolute_path": "/w/a.rs", "start_line": 3, "end_line": 7,
            })
        );
        for (reason, word) in [
            (NoSourceReason::NoLocator, "no_locator"),
            (NoSourceReason::NoRoot, "no_root"),
            (NoSourceReason::OutsideRoot, "outside_root"),
            (NoSourceReason::UnreachablePath, "unreachable_path"),
        ] {
            assert_eq!(
                serde_json::to_value(no_source(reason)).unwrap(),
                serde_json::json!({ "kind": "no_source", "reason": word }),
            );
        }
    }
}
