//! Binding a `--doi` to the one `doc.Doc` root an ingest produced, so a
//! later retraction match resolves the DOI to that paper.

use std::num::NonZeroU32;

use hylla_ingest::normalize_doi;
use hylla_ingest::retraction::RetractionError;
use hylla_model::{ArtifactRef, NodeId, NodeQuery, Scope};
use hylla_storage::{Storage, StorageError};

/// A DOI bind could not resolve to exactly ONE `doc.Doc` root. Typed so a
/// caller branches the two shapes rather than string-matching; the
/// `Display` line is what a scripting operator reads verbatim.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DoiBindError {
    /// The artifact carries NO `doc.Doc` root to bind, e.g. a DOI on a
    /// code-only repo, or a PDF that produced no doc spine.
    #[error("--doi {doi} binds a doc.Doc root, but ingest of {artifact} produced none")]
    NoDocRoot {
        /// The DOI that had nothing to bind to.
        doi: String,
        /// The `artifact_id/branch` that produced no doc root.
        artifact: String,
    },
    /// The artifact carries MORE THAN ONE `doc.Doc` root. A DOI names one
    /// paper, so a multi-paper walk is refused whole rather than bound to an
    /// arbitrary root.
    #[error(
        "--doi {doi} binds a SINGLE doc.Doc root, but ingest of {artifact} produced more than one (refusing to bind an arbitrary one)"
    )]
    MultipleDocRoots {
        /// The DOI that could not be bound to one root.
        doi: String,
        /// The `artifact_id/branch` with the ambiguous roots.
        artifact: String,
    },
}

/// Why [`bind_doi_to_single_root`] bound nothing.
#[derive(Debug, thiserror::Error)]
pub enum BindDoiError {
    /// The artifact holds no `doc.Doc` root, or more than one.
    #[error(transparent)]
    Refused(#[from] DoiBindError),
    /// The `doc.Doc` roots could not be read.
    #[error("the doc.Doc roots could not be read")]
    Probe(#[source] Box<StorageError>),
    /// The DOI is empty or holds a control character once normalized.
    #[error("the DOI could not be normalized")]
    Normalize(#[source] RetractionError),
    /// The binding could not be written.
    #[error("the DOI {doi} could not be bound to {node}")]
    Record {
        /// The normalized DOI.
        doi: String,
        /// The root it was bound to.
        node: NodeId,
        /// Why the write failed.
        #[source]
        source: Box<StorageError>,
    },
}

/// Binds `doi` to the single `doc.Doc` root at HEAD in `artifact`, or
/// refuses ([`DoiBindError`]) when there is not exactly one.
///
/// Reads one page of at most two roots, never a full drain: two (or a
/// truncated page) is many, one is the target, none is none. The DOI is
/// normalized before the write, so it keys the same way the retraction match
/// side re-derives it. Binding the same `(doi, scope, node)` again is a no-op
/// in storage, so a re-ingest of the same paper never fails on it.
///
/// # Errors
/// [`BindDoiError::Refused`] for none or many roots; otherwise the read, the
/// normalization or the write failed.
pub async fn bind_doi_to_single_root<S>(
    storage: &S,
    artifact: &ArtifactRef,
    doi: &str,
) -> Result<(), BindDoiError>
where
    S: Storage + ?Sized,
{
    let scope = Scope::Artifact(artifact.clone());
    let query = NodeQuery {
        scope: Some(scope.clone()),
        kinds: vec!["doc.Doc".into()],
        file_path: None,
        snapshot: None,
        version: None,
        git: None,
    };
    // Two is enough to tell none, one and many apart.
    let page = storage
        .nodes_page(query, NonZeroU32::MIN.saturating_add(1), None)
        .await
        .map_err(|e| BindDoiError::Probe(Box::new(e)))?;
    let artifact_label = format!("{}/{}", artifact.artifact_id, artifact.branch);
    if page.items.len() >= 2 || (page.truncated && !page.items.is_empty()) {
        return Err(DoiBindError::MultipleDocRoots {
            doi: doi.to_owned(),
            artifact: artifact_label,
        }
        .into());
    }
    let Some(root) = page.items.into_iter().next() else {
        return Err(DoiBindError::NoDocRoot {
            doi: doi.to_owned(),
            artifact: artifact_label,
        }
        .into());
    };
    let normalized = normalize_doi(doi).map_err(BindDoiError::Normalize)?;
    storage
        .record_doi_binding(&normalized, &scope, &root.core.id)
        .await
        .map_err(|source| BindDoiError::Record {
            doi: normalized,
            node: root.core.id,
            source: Box::new(source),
        })
}

#[cfg(test)]
mod tests {
    use hylla_model::{ChangeSet, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/doi-bind", "main").expect("artifact")
    }

    /// A fresh in-memory store holding `n` `doc.Doc` roots at band 1.
    async fn store_with_doc_roots(n: usize) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open store");
        Storage::ensure_schema(&storage).await.expect("schema");
        let scope = Scope::Artifact(artifact());
        let nodes = (0..n)
            .map(|i| Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&artifact())
                        .segment(format!("paper{i}.pdf"))
                        .build(),
                    scope: scope.clone(),
                    kind: "doc.Doc".into(),
                    name: format!("Paper {i}").into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(Snapshot::committed(1).expect("band")),
                enrichment: None,
            })
            .collect();
        Storage::apply(
            &storage,
            ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            },
        )
        .await
        .expect("seed roots");
        storage
    }

    /// One root binds under the NORMALIZED DOI, the key the retraction match
    /// side reads.
    #[tokio::test]
    async fn one_root_binds_the_normalized_doi() {
        let storage = store_with_doc_roots(1).await;
        bind_doi_to_single_root(&storage, &artifact(), "https://doi.org/10.1234/AbC")
            .await
            .expect("one root binds");
        let bindings = Storage::doi_bindings(&storage, "10.1234/abc")
            .await
            .expect("read bindings");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].scope, Scope::Artifact(artifact()));
    }

    /// None or many roots are refused by name, and nothing is bound.
    #[tokio::test]
    async fn none_or_many_roots_are_refused_and_bind_nothing() {
        let label = "github.com/hylla-io/doi-bind/main".to_owned();
        let cases = [
            (
                "no root",
                0,
                "10.2/y",
                DoiBindError::NoDocRoot {
                    doi: "10.2/y".to_owned(),
                    artifact: label.clone(),
                },
            ),
            (
                "two roots",
                2,
                "10.1/x",
                DoiBindError::MultipleDocRoots {
                    doi: "10.1/x".to_owned(),
                    artifact: label.clone(),
                },
            ),
        ];
        for (case, roots, doi, expected) in cases {
            let storage = store_with_doc_roots(roots).await;
            let err = bind_doi_to_single_root(&storage, &artifact(), doi)
                .await
                .expect_err(case);
            match err {
                BindDoiError::Refused(refused) => assert_eq!(refused, expected, "{case}"),
                other => panic!("{case}: expected a refusal, got {other:?}"),
            }
            let bindings = Storage::doi_bindings(&storage, doi)
                .await
                .expect("read bindings");
            assert!(bindings.is_empty(), "{case}: {bindings:?}");
        }
    }

    /// A DOI that is empty once normalized is refused before any write.
    #[tokio::test]
    async fn an_empty_doi_is_refused_by_normalization() {
        let storage = store_with_doc_roots(1).await;
        let err = bind_doi_to_single_root(&storage, &artifact(), "doi:")
            .await
            .expect_err("an empty DOI binds nothing");
        assert!(
            matches!(err, BindDoiError::Normalize(RetractionError::EmptyDoi)),
            "{err:?}"
        );
    }
}
