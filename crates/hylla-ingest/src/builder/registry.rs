//! Store-backed stable-slug registry (SPEC §6.9).
//!
//! A declaration's primary [`NodeId`] must stay the same across a re-ingest
//! even when the source renames it — otherwise every enrichment summary
//! and edge anchored to the old ID silently orphans. This module is the
//! mechanism: for each declaration slot (a [`crate::builder::ids::BlockPos`]
//! turned into a deterministic, name-independent "anchor" ID —
//! `.../#<kind>-<ordinal>`), it looks up a lightweight bookkeeping node
//! (`kind = "registry.SlotAnchor"`) recording which slug last occupied that
//! slot. If none exists, this is the slot's first encounter: the freshly
//! computed slug is used and becomes the anchor's recorded value going
//! forward (`SlotResolution::New`). If one exists and the recorded slug
//! matches the freshly computed one, nothing changed
//! (`SlotResolution::Stable`). If it exists with a DIFFERENT recorded slug,
//! the declaration was renamed in place: the caller keeps minting the
//! primary ID from the OLD (recorded) slug — never orphaning anything
//! anchored to it — while [`crate::builder::code::CodeBuilder`] mints a
//! `renamed-to` alias edge to the ID a caller would naturally compute from
//! the CURRENT name (`SlotResolution::Renamed`).
//!
//! [`NodeLookup`] is a deliberately narrow port (one read method, not the
//! full `hylla_storage::Storage` surface) so this module has no dependency
//! on any concrete storage adapter — `hylla-storage-libsql` is only a
//! dev-dependency of this crate today (`docs/MVP_BUILD_PLAN.md`'s U2.3
//! `blocked_by` excludes U1.9, which is what lands `impl Storage for
//! LibsqlStorage`), so real in-process-libsql coverage comes from a
//! test-local `impl NodeLookup for LibsqlStorage` instead of a production
//! dependency on either `hylla-storage` or `hylla-storage-libsql`.

use hylla_model::{Node, NodeId, Scope};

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
    /// Never an error for "not found" — that is exactly the `None` case a
    /// [`SlotResolution::New`] slot produces.
    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, Self::Error>;
}

/// What the registry learned about one declaration slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotResolution {
    /// No anchor existed for this slot yet — `candidate_slug` is authoritative.
    New,
    /// An anchor existed and already recorded `candidate_slug` — unchanged.
    Stable,
    /// An anchor existed recording a DIFFERENT slug: the declaration at this
    /// slot was renamed. The primary ID must keep using `prior_slug`, not
    /// the freshly computed candidate.
    Renamed { prior_slug: String },
}

/// Resolves one declaration slot against prior graph state.
///
/// `anchor_id` is the slot's name-independent position key (see this
/// module's doc); `candidate_slug` is the slug [`SlugDeduper`] would assign
/// this declaration on a from-scratch (first-ever) encounter, from its
/// CURRENT name.
///
/// [`hylla_model::SlugDeduper`]: hylla_model::SlugDeduper
///
/// # Errors
/// Propagates whatever `reader.lookup` fails with (a backend/IO error, not a
/// "not found" — that case is `Ok(None)` and resolves to
/// [`SlotResolution::New`]).
pub async fn resolve<R: NodeLookup>(
    reader: &R,
    scope: &Scope,
    anchor_id: &NodeId,
    candidate_slug: &str,
) -> Result<SlotResolution, R::Error> {
    match reader.lookup(scope, anchor_id).await? {
        None => Ok(SlotResolution::New),
        Some(anchor) => {
            let prior_slug = anchor.core.name.as_str();
            if prior_slug == candidate_slug {
                Ok(SlotResolution::Stable)
            } else {
                Ok(SlotResolution::Renamed {
                    prior_slug: prior_slug.to_string(),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::convert::Infallible;
    use std::sync::Mutex;

    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow};
    use pretty_assertions::assert_eq;

    use super::*;

    /// An observation-only, in-memory spy over `NodeLookup`: it never
    /// fabricates domain behavior, it just replays whatever real `Node`
    /// values the test seeds into it — the same "spy, not a behavioral
    /// mock" carve-out the workspace's no-mocks test policy allows, kept
    /// deliberately tiny (a `HashMap` lookup) so `resolve`'s pure
    /// decision logic can be unit-tested without spinning up libsql; the
    /// REAL store-backed path is covered by `tests/builder_code.rs`.
    struct SeededReader(Mutex<HashMap<String, Node>>);

    #[async_trait::async_trait]
    impl NodeLookup for SeededReader {
        type Error = Infallible;
        async fn lookup(&self, _scope: &Scope, id: &NodeId) -> Result<Option<Node>, Infallible> {
            Ok(self.0.lock().unwrap().get(id.as_str()).cloned())
        }
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn anchor_node(id: &NodeId, slug: &str) -> Node {
        Node {
            core: NodeCore {
                id: id.clone(),
                scope: Scope::Artifact(artifact()),
                kind: "registry.SlotAnchor".into(),
                name: slug.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    #[tokio::test]
    async fn unknown_anchor_resolves_new() {
        let reader = SeededReader(Mutex::new(HashMap::new()));
        let anchor_id = NodeIdBuilder::new(&artifact())
            .segment("#function_item-0")
            .build();
        let scope = Scope::Artifact(artifact());
        let res = resolve(&reader, &scope, &anchor_id, "foo").await.unwrap();
        assert_eq!(res, SlotResolution::New);
    }

    #[tokio::test]
    async fn matching_recorded_slug_resolves_stable() {
        let artifact = artifact();
        let anchor_id = NodeIdBuilder::new(&artifact)
            .segment("#function_item-0")
            .build();
        let mut seed = HashMap::new();
        seed.insert(
            anchor_id.as_str().to_string(),
            anchor_node(&anchor_id, "foo"),
        );
        let reader = SeededReader(Mutex::new(seed));

        let scope = Scope::Artifact(artifact);
        let res = resolve(&reader, &scope, &anchor_id, "foo").await.unwrap();
        assert_eq!(res, SlotResolution::Stable);
    }

    #[tokio::test]
    async fn differing_recorded_slug_resolves_renamed_with_the_prior_slug() {
        let artifact = artifact();
        let anchor_id = NodeIdBuilder::new(&artifact)
            .segment("#function_item-0")
            .build();
        let mut seed = HashMap::new();
        seed.insert(
            anchor_id.as_str().to_string(),
            anchor_node(&anchor_id, "foo"),
        );
        let reader = SeededReader(Mutex::new(seed));

        let scope = Scope::Artifact(artifact);
        let res = resolve(&reader, &scope, &anchor_id, "bar").await.unwrap();
        assert_eq!(
            res,
            SlotResolution::Renamed {
                prior_slug: "foo".to_string()
            }
        );
    }
}
