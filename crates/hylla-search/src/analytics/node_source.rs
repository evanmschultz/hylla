//! Where one node's source is on this machine: the file and the lines an
//! editor opens for it.
//!
//! The corpus holds root-relative paths only, so the file on disk is the
//! artifact's recorded checkout joined to the node's locator. That join lives
//! here, with the check that keeps it inside the checkout, so no client ever
//! builds a path. The read is one node row by id and one recorded root: no
//! edge and no scope scan.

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
    /// The scope has no checkout on this machine: the corpus has none, and an
    /// artifact has none until it is ingested here.
    NoRoot,
    /// The locator's path is absolute or climbs out of the checkout, so a join
    /// would name a file outside the artifact.
    OutsideRoot,
}

/// Where node `id` of `scope` is on this machine, at the scope's head.
///
/// Reads the one node row ([`Storage::get_node`]) and, for a located node of
/// an artifact, the one recorded root. The corpus answers
/// [`NoSourceReason::NoRoot`] before any read.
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
    let Scope::Artifact(artifact) = scope else {
        return none(NoSourceReason::NoRoot);
    };
    let node = storage.get_node(scope, id).await?;
    let Some(locator) = node.core.locator else {
        return none(NoSourceReason::NoLocator);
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
    let absolute_path = root
        .join(relative)
        .into_os_string()
        .into_string()
        .map_err(|bad| {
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;

    use hylla_model::{
        ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analytics::counting_storage::CountingNodeRows;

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

    fn roots() -> Roots {
        Roots(HashMap::from([(
            artifact(),
            PathBuf::from("/work/checkout"),
        )]))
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
        let cases = [
            (
                "located",
                Some(locator("src/lib.rs")),
                found("/work/checkout/src/lib.rs"),
            ),
            (
                "dotted",
                Some(locator("./src/a.rs")),
                found("/work/checkout/src/a.rs"),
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
            (
                "empty",
                Some(locator("")),
                no_source(NoSourceReason::OutsideRoot),
            ),
        ];
        let storage = store(cases.iter().map(|(n, l, _)| node(n, l.clone())).collect()).await;
        for (name, _, want) in cases {
            let id = node(name, None).core.id;
            let got = node_source(&storage, &roots(), &scope(), &id)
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

    /// The corpus has no checkout, so it answers before reading anything.
    #[tokio::test]
    async fn the_corpus_has_no_root_and_reads_nothing() {
        let storage = CountingNodeRows::new(store(Vec::new()).await);
        let id = node("concept", None).core.id;
        let got = node_source(&storage, &roots(), &Scope::Corpus, &id)
            .await
            .expect("the read answers");
        assert_eq!(got, no_source(NoSourceReason::NoRoot));
        assert_eq!(storage.point_reads.load(Ordering::SeqCst), 0);
    }

    /// The read is the one node row by id: no scope scan and no edge.
    #[tokio::test]
    async fn the_read_is_one_node_row_and_no_edge() {
        let located = node("located", Some(locator("src/lib.rs")));
        let others = (0..20).map(|i| node(&format!("other_{i}"), None));
        let storage = CountingNodeRows::new(
            store(std::iter::once(located.clone()).chain(others).collect()).await,
        );
        node_source(&storage, &roots(), &scope(), &located.core.id)
            .await
            .expect("the read answers");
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
        let storage = store(Vec::new()).await;
        let error = node_source(&storage, &roots(), &scope(), &node("gone", None).core.id)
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
            let got = node_source(&storage, &roots(), &scope(), &id)
                .await
                .expect("the read answers");
            let NodeSource::Found { end_line, .. } = got else {
                panic!("case {name}: {got:?}");
            };
            assert_eq!(end_line, want_end, "case {name}");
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
        ] {
            assert_eq!(
                serde_json::to_value(no_source(reason)).unwrap(),
                serde_json::json!({ "kind": "no_source", "reason": word }),
            );
        }
    }
}
