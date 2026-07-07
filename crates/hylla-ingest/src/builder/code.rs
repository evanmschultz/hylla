//! Code builder: turns one [`ParsedFile`] into `hylla-model` nodes/edges —
//! a file node, one node per declaration block with `contains` edges
//! recovered from [`ids::nest`]'s containment tree, best-effort `imports`
//! edges (tagged `INFERRED` per the LSP-deferred ruling —
//! `docs/MVP_BUILD_PLAN.md` ruling 1), and the store-backed rename handling
//! [`registry`] provides.
//!
//! ## Identity: two independent anchor signals, not one
//!
//! A pure source-order ordinal (`(parent, kind, Nth-occurrence)`) is NOT a
//! stable slot key on its own: inserting, removing, or reordering ANY
//! same-kind sibling shifts every later sibling's ordinal, so re-resolving
//! purely by ordinal against prior state compares an unrelated declaration's
//! history to whatever now happens to sit at that position — misattributing
//! identity (a brand-new decl silently "becomes" an old one; the decl that
//! actually used to be there gets misidentified as yet another shifted
//! sibling). To avoid this, [`CodeBuilder::build_file`] resolves each block
//! through TWO signals, in order:
//!
//! 1. **Content match** (order-independent): a block whose full byte range
//!    is byte-for-byte unchanged from a prior ingest — same file, same
//!    `kind`, same `region_hash` — keeps its recorded slug regardless of
//!    where it now sits among its siblings. This alone defeats the sibling-
//!    insertion misattribution above: an untouched declaration's identity
//!    never depends on its position.
//! 2. **Ordinal fallback**, restricted to blocks the content pass did NOT
//!    match, numbered only among OTHER unmatched same-`(parent, kind)`
//!    siblings (a content-matched sibling never consumes an ordinal slot).
//!    This is what still recognizes an in-place rename (the content pass
//!    can never match a renamed decl — its bytes changed). If the ordinal
//!    fallback's recorded prior slug was ALREADY claimed this ingest by a
//!    content match (a stale ordinal anchor pointing at a slot the real
//!    owner already resolved through signal 1), that evidence is discarded
//!    and the candidate mints a fresh identity instead of a false rename.

use std::collections::{HashMap, HashSet};

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, Node, NodeCore, NodeId, NodeIdBuilder, Scope, SlugDeduper,
    Version, VersionWindow,
};
use thiserror::Error;

use crate::builder::ids::{self, BlockPos};
use crate::builder::registry::{self, NodeLookup, SlotResolution};
use crate::parser::{ParsedBlock, ParsedFile};

/// Tree-sitter node kinds this crate currently recognizes as an import
/// statement. Only `use_declaration` (Rust) is verified live against bage
/// v0.7.0 (`docs/dep-digests/bage.md` probe); the others are the
/// well-established public tree-sitter-{python,javascript,go} grammar kind
/// names, included best-effort — a wrong/missing kind here degrades to "no
/// import edge for that language", never a wrong edge, since every entry is
/// an exact literal match.
const IMPORT_KINDS: &[&str] = &[
    "use_declaration",
    "import_statement",
    "import_from_statement",
    "import_declaration",
];

/// Errors building a [`BuildOutput`] from a [`ParsedFile`].
#[derive(Debug, Error)]
pub enum BuildError<E: std::error::Error + Send + Sync + 'static> {
    /// The registry's store-backed slot lookup failed.
    #[error("slot registry lookup failed: {0}")]
    Registry(#[source] E),
    /// Two nodes minted for the same file collided on the same primary
    /// [`NodeId`]. Always a bug in this builder's identity resolution — a
    /// silent last-write-wins upsert into storage would drop one of the two
    /// colliding nodes' data (and any edges pointing at it) with no trace,
    /// so this is rejected loudly here instead of ever reaching `apply`.
    #[error("duplicate node id within one file's build output: {0}")]
    DuplicateNodeId(NodeId),
}

/// The nodes/edges one file's [`CodeBuilder::build_file`] call produces,
/// ready to fold into a `hylla_model::ChangeSet`.
#[derive(Debug, Default)]
pub struct BuildOutput {
    /// Every node minted for this file: the file node itself, one node per
    /// declaration block, each block's `registry.SlotAnchor` bookkeeping
    /// row, and any synthetic `code.ImportTarget` nodes.
    pub nodes: Vec<Node>,
    /// `contains` (structural, `EXTRACTED`) and `imports`/`renamed-to`
    /// (`INFERRED`) edges.
    pub edges: Vec<Edge>,
}

/// Builds graph content from parsed files against a store-backed slot
/// registry (see the module doc for why `R: NodeLookup` rather than a
/// concrete storage type).
pub struct CodeBuilder<'r, R: NodeLookup> {
    reader: &'r R,
}

impl<'r, R: NodeLookup> CodeBuilder<'r, R> {
    /// Builds a `CodeBuilder` reading prior slot state through `reader`.
    pub fn new(reader: &'r R) -> Self {
        Self { reader }
    }

    /// Builds the file node, one node per declaration block, containment
    /// edges, import edges, and any rename alias edges for `parsed`.
    ///
    /// See the module doc for why identity resolution is two signals
    /// (content match, then a content-match-scoped ordinal fallback) rather
    /// than a single source-order ordinal.
    ///
    /// # Errors
    /// - [`BuildError::Registry`] if a slot lookup against `reader` fails.
    /// - [`BuildError::DuplicateNodeId`] if this file's own blocks resolve
    ///   two nodes onto the same primary [`NodeId`] (an identity-resolution
    ///   bug, never expected — see [`BuildError::DuplicateNodeId`]'s doc).
    pub async fn build_file(
        &self,
        artifact: &ArtifactRef,
        version: Version,
        parsed: &ParsedFile,
    ) -> Result<BuildOutput, BuildError<R::Error>> {
        let scope = Scope::Artifact(artifact.clone());
        let file_segment = parsed.file_path.as_str().to_string();
        let file_id = NodeIdBuilder::new(artifact)
            .segment(file_segment.clone())
            .build();

        let mut out = BuildOutput::default();
        out.nodes
            .push(file_node(&file_id, &scope, &file_segment, version));

        let positions = ids::nest(&parsed.blocks);

        // Pass 1 — content match, order-independent: does a prior ingest
        // already record an anchor for THIS exact file+kind+region_hash? If
        // so this block is byte-for-byte unchanged and keeps its recorded
        // slug no matter where it now sits among its siblings (module doc,
        // signal 1). Every matched slug is tracked in `consumed_slugs` so
        // pass 2's ordinal fallback can recognize a stale anchor that
        // belongs to an already-resolved sibling rather than to itself.
        let mut content_matches: Vec<Option<String>> = Vec::with_capacity(parsed.blocks.len());
        let mut consumed_slugs: HashSet<String> = HashSet::new();
        for block in &parsed.blocks {
            let content_id = content_anchor_id(artifact, &file_segment, block);
            let found = self
                .reader
                .lookup(&scope, &content_id)
                .await
                .map_err(BuildError::Registry)?;
            let slug = found.map(|n| n.core.name.as_str().to_string());
            if let Some(slug) = &slug {
                consumed_slugs.insert(slug.clone());
            }
            content_matches.push(slug);
        }

        let mut resolved_segments: Vec<Vec<String>> = Vec::with_capacity(parsed.blocks.len());
        let mut resolved_ids: Vec<NodeId> = Vec::with_capacity(parsed.blocks.len());
        let mut dedup = SlugDeduper::new();
        let mut import_targets: HashSet<String> = HashSet::new();
        // Ordinal counted only among blocks the content pass left unmatched
        // (module doc, signal 2) — a content-matched sibling never consumes
        // a slot here, so it can never bump an unrelated candidate onto its
        // recorded anchor.
        let mut unmatched_ordinal: HashMap<(Option<usize>, String), u32> = HashMap::new();

        for (i, block) in parsed.blocks.iter().enumerate() {
            let pos: &BlockPos = &positions[i];
            let (parent_segments, parent_id): (Vec<String>, NodeId) = match pos.parent {
                Some(p) => (resolved_segments[p].clone(), resolved_ids[p].clone()),
                None => (vec![file_segment.clone()], file_id.clone()),
            };

            let dedup_scope = format!("{}#{}", parent_segments.join("/"), block.kind);
            let candidate_slug = dedup.next(&dedup_scope, &block.name);

            // `renamed_from`, once `Some`, is the OLD slug this block's
            // primary id must alias FROM — the only case that mints a
            // `renamed-to` edge.
            let (stable_slug, renamed_from, anchor_write): (
                String,
                Option<String>,
                Option<NodeId>,
            ) = if let Some(prior_slug) = &content_matches[i] {
                // Signal 1 hit: unchanged content, no rename, no
                // ordinal anchor needed for this block.
                (prior_slug.clone(), None, None)
            } else {
                let ordinal_key = (pos.parent, block.kind.clone());
                let ordinal = *unmatched_ordinal.entry(ordinal_key.clone()).or_insert(0);
                unmatched_ordinal.insert(ordinal_key, ordinal + 1);

                let mut anchor_segments = parent_segments.clone();
                anchor_segments.push(format!("#{}-{}", block.kind, ordinal));
                let anchor_id = ids::build_id(artifact, &anchor_segments);

                let resolution =
                    registry::resolve(self.reader, &scope, &anchor_id, &candidate_slug)
                        .await
                        .map_err(BuildError::Registry)?;

                match resolution {
                    SlotResolution::New | SlotResolution::Stable => {
                        (candidate_slug.clone(), None, Some(anchor_id))
                    }
                    SlotResolution::Renamed { prior_slug }
                        if consumed_slugs.contains(&prior_slug) =>
                    {
                        // Stale evidence: `prior_slug` was already
                        // claimed this ingest by a content-matched
                        // sibling (module doc) — this ordinal anchor
                        // belongs to a decl that has since moved
                        // position, not to this candidate. Mint a
                        // fresh identity instead of a false rename.
                        (candidate_slug.clone(), None, Some(anchor_id))
                    }
                    SlotResolution::Renamed { prior_slug } => {
                        (prior_slug.clone(), Some(prior_slug), Some(anchor_id))
                    }
                }
            };

            let mut own_segments = parent_segments.clone();
            own_segments.push(stable_slug.clone());
            let id = ids::build_id(artifact, &own_segments);

            // The content anchor always gets (re)written under this
            // block's CURRENT bytes, recording its resolved slug — this is
            // what lets a future unchanged re-ingest hit signal 1 directly.
            let content_id = content_anchor_id(artifact, &file_segment, block);
            out.nodes
                .push(anchor_node(&content_id, &scope, &stable_slug, version));
            // The ordinal anchor (only minted on the signal-2 path) records
            // the CURRENT name, not the stable slug, so a later stable
            // re-ingest under the new name resolves `Stable`, not an
            // endless repeated `Renamed`.
            if let Some(anchor_id) = anchor_write {
                out.nodes
                    .push(anchor_node(&anchor_id, &scope, &candidate_slug, version));
            }

            if renamed_from.is_some() {
                // `id` already carries the prior (stable) slug; the alias
                // edge's target is the id a fresh encounter of the CURRENT
                // name would compute.
                let mut naive_segments = parent_segments.clone();
                naive_segments.push(candidate_slug.clone());
                let naive_id = ids::build_id(artifact, &naive_segments);
                out.edges.push(rename_edge(&id, &naive_id, &scope, version));
            }

            out.nodes.push(decl_node(&id, &scope, block, version));
            out.edges
                .push(contains_edge(&parent_id, &id, &scope, version));

            if IMPORT_KINDS.contains(&block.kind.as_str()) && !block.name.is_empty() {
                let target_id = NodeIdBuilder::new(artifact)
                    .segment(format!("import:{}", block.name))
                    .build();
                if import_targets.insert(block.name.clone()) {
                    out.nodes
                        .push(import_target_node(&target_id, &scope, &block.name, version));
                }
                out.edges
                    .push(import_edge(&file_id, &target_id, &scope, version));
            }

            resolved_segments.push(own_segments);
            resolved_ids.push(id);
        }

        // Defense in depth against a resolution bug reintroducing the
        // collision this whole scheme exists to prevent: reject rather
        // than let a downstream `apply` upsert silently last-write-win two
        // different decls onto the same primary id.
        let mut seen_ids: HashSet<NodeId> = HashSet::with_capacity(out.nodes.len());
        for node in &out.nodes {
            if !seen_ids.insert(node.core.id.clone()) {
                return Err(BuildError::DuplicateNodeId(node.core.id.clone()));
            }
        }

        Ok(out)
    }
}

/// The content-match anchor id for `block` (module doc, signal 1): keyed by
/// `file_segment` + `block.kind` + `block.locator.region_hash`, NOT by any
/// resolved parent-chain segment, so this lookup never depends on another
/// block having resolved first — every block in the file can be probed in
/// one order-independent first pass (`build_file`'s pass 1) regardless of
/// containment nesting or source order.
fn content_anchor_id(artifact: &ArtifactRef, file_segment: &str, block: &ParsedBlock) -> NodeId {
    ids::build_id(
        artifact,
        &[
            file_segment.to_string(),
            format!(
                "#content:{}:{}",
                block.kind,
                block.locator.region_hash.as_str()
            ),
        ],
    )
}

fn file_node(id: &NodeId, scope: &Scope, file_segment: &str, version: Version) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "code.File".into(),
            name: file_segment.into(),
            locator: None,
        },
        version: VersionWindow::open(version),
        enrichment: None,
    }
}

fn anchor_node(id: &NodeId, scope: &Scope, stable_slug: &str, version: Version) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "registry.SlotAnchor".into(),
            name: stable_slug.into(),
            locator: None,
        },
        version: VersionWindow::open(version),
        enrichment: None,
    }
}

fn decl_node(
    id: &NodeId,
    scope: &Scope,
    block: &crate::parser::ParsedBlock,
    version: Version,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: format!("code.{}", block.kind).into(),
            name: block.name.as_str().into(),
            locator: Some(block.locator.clone()),
        },
        version: VersionWindow::open(version),
        enrichment: None,
    }
}

fn import_target_node(id: &NodeId, scope: &Scope, target: &str, version: Version) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "code.ImportTarget".into(),
            name: target.into(),
            locator: None,
        },
        version: VersionWindow::open(version),
        enrichment: None,
    }
}

fn contains_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Version) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        kind: "contains".into(),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.code_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        version: VersionWindow::open(version),
    }
}

fn import_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Version) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        kind: "imports".into(),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.imports@0.1.0".into(),
        confidence: 0.6,
        confidence_tier: ConfidenceTier::Inferred,
        version: VersionWindow::open(version),
    }
}

fn rename_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Version) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        kind: "renamed-to".into(),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.rename_registry@0.1.0".into(),
        confidence: 0.8,
        confidence_tier: ConfidenceTier::Inferred,
        version: VersionWindow::open(version),
    }
}
