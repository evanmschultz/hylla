//! Store-backed stable-slug registry.
//!
//! A declaration's primary [`NodeId`] must stay the same across a re-ingest
//! even when the source renames it — otherwise every enrichment summary
//! and edge anchored to the old ID silently orphans. This module is the
//! mechanism: each declaration slot (a [`crate::builder::ids::BlockPos`]
//! turned into a deterministic, name-independent key — `.../#<kind>-<ordinal>`)
//! records two things in lightweight bookkeeping rows
//! (`kind = "registry.SlotAnchor"`):
//!
//! - the slug the declaration's CURRENT name mints, which the next ingest
//!   matches a renamed declaration against, and
//! - the slug its primary id was minted from, which it keeps for good.
//!
//! The two are separate because a rename changes the first and never the
//! second. Were the id read back from the name, a second rename would move the
//! id to the first rename's name. The id's slug gets its own row only while
//! the two differ, so a never-renamed slot stays one row.
//!
//! [`NodeLookup`] is a deliberately narrow port (one read method, not the
//! full `hylla_storage::Storage` surface) so this module has no dependency
//! on any concrete storage adapter — `hylla-storage-sqlite` is only a
//! dev-dependency of this crate, so real in-process-SQLite coverage comes
//! from a test-local `impl NodeLookup for SqliteStorage` instead of a
//! production dependency on either `hylla-storage` or `hylla-storage-sqlite`.

use hylla_model::{
    ArtifactRef, Node, NodeCore, NodeId, SLOT_ANCHOR_KIND, Scope, Snapshot, SnapshotWindow,
};

use crate::builder::ids;

/// The read capability the registry needs: does a node already exist at
/// `id` (HEAD, i.e. the currently-open version window) in `scope`.
///
/// An associated `Error` type (rather than a fixed error enum) keeps this
/// port implementable by any backing store without that store having to
/// know about a registry-specific error type — mirrors the
/// `hylla_model::node::Validate` associated-error convention.
#[async_trait::async_trait]
pub trait NodeLookup: Send + Sync {
    /// The typed error a concrete implementor's lookup can fail with.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Reads the HEAD node at `id` in `scope`, or `None` if none exists.
    /// Never an error for "not found" — that is exactly the case of a slot
    /// no prior ingest recorded.
    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, Self::Error>;
}

/// The bookkeeping row ids of one declaration slot.
#[derive(Debug, Clone)]
pub struct SlotIds {
    /// Records the slug the declaration's current name mints.
    name: NodeId,
    /// Records the slug the declaration's id was minted from, while that
    /// differs from `name`'s.
    owner: NodeId,
}

impl SlotIds {
    /// The ids of the slot keyed `slot_key` under `parent_segments`. The key
    /// is name-independent (`#<kind>-<ordinal>`), so a renamed declaration
    /// still finds its slot.
    pub fn new(artifact: &ArtifactRef, parent_segments: &[String], slot_key: &str) -> Self {
        let mut segments = parent_segments.to_vec();
        segments.push(slot_key.to_owned());
        let name = ids::build_id(artifact, &segments);
        *segments.last_mut().expect("the slot key was just pushed") = format!("{slot_key}:owns");
        let owner = ids::build_id(artifact, &segments);
        Self { name, owner }
    }
}

/// What a prior ingest recorded at one declaration slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedSlot {
    /// The slug the declaration's name minted on that ingest: what a rename
    /// is matched against.
    pub name: String,
    /// The slug the declaration's primary id was minted from: what it keeps
    /// across every rename.
    pub owns: String,
}

/// Reads what a prior ingest recorded at `slot`, or `None` for a slot no
/// prior ingest recorded.
///
/// # Errors
/// Propagates whatever `reader.lookup` fails with (a backend/IO error; "not
/// found" is `Ok(None)`).
pub async fn read<R: NodeLookup>(
    reader: &R,
    scope: &Scope,
    slot: &SlotIds,
) -> Result<Option<RecordedSlot>, R::Error> {
    let Some(name) = reader.lookup(scope, &slot.name).await? else {
        return Ok(None);
    };
    let name = name.core.name.to_string();
    let owns = match reader.lookup(scope, &slot.owner).await? {
        Some(owner) => owner.core.name.to_string(),
        None => name.clone(),
    };
    Ok(Some(RecordedSlot { name, owns }))
}

/// The rows recording `recorded` at `slot` for the next ingest to [`read`]:
/// the name row always, the owner row only while the id's slug differs from
/// the name's. Every re-ingest re-states what it keeps and closes the rest,
/// so an owner row a slot no longer needs closes with it.
pub fn rows(
    slot: &SlotIds,
    scope: &Scope,
    recorded: &RecordedSlot,
    version: Snapshot,
) -> Vec<Node> {
    let mut rows = vec![bookkeeping_node(&slot.name, scope, &recorded.name, version)];
    if recorded.owns != recorded.name {
        rows.push(bookkeeping_node(
            &slot.owner,
            scope,
            &recorded.owns,
            version,
        ));
    }
    rows
}

/// One locator-less, content-less bookkeeping row holding `slug` at `id`.
pub(crate) fn bookkeeping_node(id: &NodeId, scope: &Scope, slug: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: SLOT_ANCHOR_KIND.into(),
            name: slug.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::convert::Infallible;

    use pretty_assertions::assert_eq;

    use super::*;

    /// An observation-only, in-memory spy over `NodeLookup`: it replays the
    /// rows [`rows`] mints, so `read` is checked against exactly what the
    /// write side records. The REAL store-backed path is covered by the
    /// pipeline's rename tests.
    struct SeededReader(HashMap<String, Node>);

    #[async_trait::async_trait]
    impl NodeLookup for SeededReader {
        type Error = Infallible;
        async fn lookup(&self, _scope: &Scope, id: &NodeId) -> Result<Option<Node>, Infallible> {
            Ok(self.0.get(id.as_str()).cloned())
        }
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn slot() -> SlotIds {
        SlotIds::new(&artifact(), &["lib.rs".to_owned()], "#function_item-0")
    }

    fn seeded(recorded: &RecordedSlot) -> SeededReader {
        let scope = Scope::Artifact(artifact());
        SeededReader(
            rows(&slot(), &scope, recorded, Snapshot::new(1))
                .into_iter()
                .map(|node| (node.core.id.to_string(), node))
                .collect(),
        )
    }

    fn recorded(name: &str, owns: &str) -> RecordedSlot {
        RecordedSlot {
            name: name.to_owned(),
            owns: owns.to_owned(),
        }
    }

    #[tokio::test]
    async fn an_unrecorded_slot_reads_none() {
        let reader = SeededReader(HashMap::new());
        let scope = Scope::Artifact(artifact());
        assert_eq!(read(&reader, &scope, &slot()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_never_renamed_slot_is_one_row_and_owns_its_name() {
        let slot_rows = rows(
            &slot(),
            &Scope::Artifact(artifact()),
            &recorded("foo", "foo"),
            Snapshot::new(1),
        );
        assert_eq!(slot_rows.len(), 1);
        let reader = seeded(&recorded("foo", "foo"));
        let scope = Scope::Artifact(artifact());
        assert_eq!(
            read(&reader, &scope, &slot()).await.unwrap(),
            Some(recorded("foo", "foo"))
        );
    }

    #[tokio::test]
    async fn a_renamed_slot_reads_back_its_name_and_the_id_it_owns_apart() {
        let reader = seeded(&recorded("foo3", "foo"));
        let scope = Scope::Artifact(artifact());
        assert_eq!(
            read(&reader, &scope, &slot()).await.unwrap(),
            Some(recorded("foo3", "foo"))
        );
    }

    #[test]
    fn the_owner_row_never_shares_an_id_with_the_name_row() {
        let slot = slot();
        assert_ne!(slot.name, slot.owner);
    }
}
