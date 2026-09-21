//! Code builder: turns one [`ParsedFile`] into `hylla-model` nodes/edges —
//! a file node, one node per declaration block with `contains` edges
//! recovered from [`ids::nest`]'s containment tree, and the store-backed rename
//! handling [`registry`] provides. `imports` edges are NOT minted per-file here
//! (a single file cannot decide its own cross-file targets); the corpus-level
//! [`link_imports`] pass (XH2) mints them from bage import FACTS + the XH1
//! resolver after the whole build fan-out completes.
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
//!    match, resolved a WHOLE `(parent, kind)` group at once rather than
//!    block-by-block — see [`resolve_unmatched_group`]'s doc for why a
//!    single running counter is still not enough: a brand-new sibling
//!    inserted BEFORE a renamed one at the same level would otherwise
//!    "steal" the renamed decl's ordinal slot (the new decl inherits the
//!    old stable id and a fabricated `renamed-to` edge, while the actually-
//!    renamed decl mints a fresh identity — exactly backwards). If the
//!    group resolution's claimed prior slug was ALREADY claimed this
//!    ingest by a content match (a stale anchor pointing at a slot the real
//!    owner already resolved through signal 1), that evidence is discarded
//!    and the candidate mints a fresh identity instead of a false rename.
//!    Slot claims within a group are made by name-similarity ONLY when a
//!    candidate is the UNIQUE best match on both sides — a tie (two
//!    candidates equally similar to one prior slot, or vice versa) is
//!    NEVER broken by falling back to source position, since that is
//!    exactly the misattribution shape above wearing a different hat; a
//!    genuine tie mints a fresh identity for every party to it instead.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use camino::Utf8Path;
use hylla_model::{
    ArtifactRef, ConfidenceTier, ContainsSpan, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, SlugDeduper, Snapshot, SnapshotWindow, evict_id_bounds,
};
use thiserror::Error;

use bage::inspect::{ImportFact, Tier2Family};

use crate::builder::ids::{self, BlockPos};
use crate::builder::registry::{self, NodeLookup, SlotResolution};
use crate::parser::{FileLinkage, ParsedBlock, ParsedFile, ParsedGap, ParsedSite};
use crate::resolve::{self, Language, Project, Resolution, SiteKind};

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
    /// declaration block, one per interstitial run between a container's
    /// blocks, and each block's `registry.SlotAnchor` bookkeeping
    /// row. `imports` targets are minted corpus-wide by [`link_imports`], not
    /// here (a file cannot decide its own cross-file targets).
    pub nodes: Vec<Node>,
    /// `contains` (structural, `EXTRACTED`; spanned when the child is a
    /// piece) and `renamed-to` (`INFERRED`) edges. `imports` edges are minted
    /// by [`link_imports`] after the whole build fan-out completes.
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
    /// edges, and any rename alias edges for `parsed`. `imports` edges are
    /// minted separately by the corpus-level [`link_imports`] pass.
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
        version: Snapshot,
        parsed: &ParsedFile,
    ) -> Result<BuildOutput, BuildError<R::Error>> {
        let scope = Scope::Artifact(artifact.clone());
        let file_segment = parsed.file_path.as_str().to_string();
        let file_id = NodeIdBuilder::new(artifact)
            .segment(file_segment.clone())
            .build();

        let mut out = BuildOutput::default();
        out.nodes.push(file_node(
            &file_id,
            &scope,
            &file_segment,
            parsed.content.clone(),
            parsed.locator.clone(),
            version,
        ));

        let positions = ids::nest(&parsed.blocks);
        let (block_ordinals, gap_ordinals) =
            piece_ordinals(&parsed.blocks, &positions, &parsed.gaps);

        // Pass 1 — content match, order-independent: does a prior ingest
        // already record an anchor for THIS exact file+kind+region_hash? If
        // so this block is byte-for-byte unchanged and keeps its recorded
        // slug no matter where it now sits among its siblings (module doc,
        // signal 1). Every matched slug is tracked in `consumed_slugs` so
        // pass 2's ordinal fallback can recognize a stale anchor that
        // belongs to an already-resolved sibling rather than to itself.
        let mut content_matches: Vec<Option<String>> = Vec::with_capacity(parsed.blocks.len());
        let mut consumed_slugs: HashSet<String> = HashSet::new();
        // Two-or-more SIBLINGS (same `pos.parent`, same `kind`) can be
        // byte-for-byte IDENTICAL — most commonly a bare attribute repeated
        // verbatim (`#[test]` above every fn in a test module), or an
        // identical statement duplicated across two different function
        // bodies — so `(kind, region_hash)` alone is not always a unique
        // fingerprint within one file. `content_chains[i]` is this block's
        // full ancestor fingerprint chain (built from its PARENT's own
        // already-computed chain, since `ids::nest` + source-order iteration
        // guarantee a parent's index always precedes its children's), so two
        // identical-content blocks under two DIFFERENT parents never share a
        // chain even when a same-(parent, kind, region_hash) occurrence
        // counter alone would otherwise collide them. It never affects the
        // common case (content unique among its `(parent, kind)` siblings is
        // always the sole member of its local group, so it always gets
        // ordinal 0 there, independent of the raw sibling-index values —
        // which is what keeps signal 1 position-independent for that case).
        let mut content_ordinals: HashMap<(Option<usize>, String, String), u32> = HashMap::new();
        let mut content_chains: Vec<String> = Vec::with_capacity(parsed.blocks.len());
        for (i, block) in parsed.blocks.iter().enumerate() {
            let group_key = (
                positions[i].parent,
                block.kind.clone(),
                block.locator.region_hash.as_str().to_string(),
            );
            let counter = content_ordinals.entry(group_key).or_insert(0);
            let ordinal = *counter;
            *counter += 1;

            let parent_chain: &str = match positions[i].parent {
                Some(p) => &content_chains[p],
                None => file_segment.as_str(),
            };
            let chain = format!(
                "{parent_chain}/{}:{}:{ordinal}",
                block.kind,
                block.locator.region_hash.as_str()
            );

            let content_id = content_anchor_id(artifact, &chain);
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
            content_chains.push(chain);
        }

        let mut resolved_segments: Vec<Vec<String>> = Vec::with_capacity(parsed.blocks.len());
        let mut resolved_ids: Vec<NodeId> = Vec::with_capacity(parsed.blocks.len());
        let mut dedup = SlugDeduper::new();
        // `dedup.next` must run exactly once per block, in ascending
        // source-index order, regardless of whether that call happens at
        // the block's own turn in this loop or earlier — via a group
        // resolution lookahead (see `resolve_unmatched_group`'s doc). This
        // cache is what makes "compute once, read many times" safe.
        let mut candidate_slugs: HashMap<usize, String> = HashMap::new();
        let mut resolved_groups: HashSet<(Option<usize>, String)> = HashSet::new();
        let mut slot_decisions: HashMap<usize, SlotDecision> = HashMap::new();

        for (i, block) in parsed.blocks.iter().enumerate() {
            let pos: &BlockPos = &positions[i];
            let (parent_segments, parent_id): (Vec<String>, NodeId) = match pos.parent {
                Some(p) => (resolved_segments[p].clone(), resolved_ids[p].clone()),
                None => (vec![file_segment.clone()], file_id.clone()),
            };

            // Scoped by parent path ONLY, deliberately NOT also by
            // `block.kind`: a resolved `NodeId` is built purely from
            // `parent_segments` + the stable slug (`own_segments` below) —
            // it carries no kind marker — so two same-named siblings that
            // differ only in kind under the SAME parent (e.g. `struct Foo`
            // and `impl Foo` both top-level, or `impl Foo` and `impl Trait
            // for Foo`, a hugely common real-Rust shape) must still be
            // deduped against EACH OTHER, not against a kind-partitioned
            // counter that would let both mint the un-suffixed `Foo` slug
            // and collide into the same id ([`BuildError::DuplicateNodeId`],
            // reproduced live ingesting `hylla-model`'s own
            // `ArtifactRef`/`impl ArtifactRef`/`impl fmt::Display for
            // ArtifactRef` trio).
            let dedup_scope = parent_segments.join("/");

            // `renamed_from`, once `Some`, is the OLD slug this block's
            // primary id must alias FROM — the only case that mints a
            // `renamed-to` edge.
            let (stable_slug, renamed_from): (String, Option<String>) =
                if let Some(prior_slug) = &content_matches[i] {
                    // Signal 1 hit: unchanged content, no rename, no
                    // ordinal anchor needed for this block. Still advance
                    // the dedup counter for this block's own name so a
                    // later unmatched same-named sibling gets the correct
                    // disambiguating suffix.
                    candidate_slugs
                        .entry(i)
                        .or_insert_with(|| dedup.next(&dedup_scope, effective_name(&block.name)));
                    (prior_slug.clone(), None)
                } else {
                    // Signal 2: resolve this block's WHOLE (parent, kind)
                    // group together, the first time any member of it is
                    // reached — see `resolve_unmatched_group`'s doc for why
                    // per-block greedy ordinal matching alone is
                    // insufficient.
                    let group_key = (pos.parent, block.kind.clone());
                    if !resolved_groups.contains(&group_key) {
                        resolved_groups.insert(group_key.clone());

                        let member_indices: Vec<usize> = (0..parsed.blocks.len())
                            .filter(|&j| {
                                positions[j].parent == pos.parent
                                    && parsed.blocks[j].kind == block.kind
                                    && content_matches[j].is_none()
                            })
                            .collect();

                        let mut members: Vec<(usize, String)> =
                            Vec::with_capacity(member_indices.len());
                        for &j in &member_indices {
                            let slug = candidate_slugs
                                .entry(j)
                                .or_insert_with(|| {
                                    dedup.next(&dedup_scope, effective_name(&parsed.blocks[j].name))
                                })
                                .clone();
                            members.push((j, slug));
                        }

                        let (decisions, anchor_nodes) = resolve_unmatched_group(
                            self.reader,
                            &scope,
                            artifact,
                            &parent_segments,
                            &block.kind,
                            &members,
                            &consumed_slugs,
                            version,
                        )
                        .await
                        .map_err(BuildError::Registry)?;
                        out.nodes.extend(anchor_nodes);
                        slot_decisions.extend(decisions);
                    }

                    let decision = slot_decisions.remove(&i).expect(
                        "resolve_unmatched_group resolves every member of this block's group, \
                         including this block, before any of them is read back",
                    );
                    (decision.stable_slug, decision.renamed_from)
                };

            let candidate_slug = candidate_slugs
                .get(&i)
                .cloned()
                .expect("candidate_slug computed for every block above");

            let mut own_segments = parent_segments.clone();
            own_segments.push(stable_slug.clone());
            let id = ids::build_id(artifact, &own_segments);

            // The content anchor always gets (re)written under this
            // block's CURRENT bytes, recording its resolved slug — this is
            // what lets a future unchanged re-ingest hit signal 1 directly.
            let content_id = content_anchor_id(artifact, &content_chains[i]);
            out.nodes
                .push(anchor_node(&content_id, &scope, &stable_slug, version));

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
            out.edges.push(contains_edge(
                &parent_id,
                &id,
                &scope,
                version,
                Some(span_of(&block.locator, block_ordinals[i])),
            ));

            // `imports` edges are NO LONGER minted per-block here: a single file
            // cannot decide its own import targets (the target decl lives in
            // ANOTHER file). The corpus-level [`link_imports`] pass runs after
            // the whole build fan-out and emits real file→file / name→decl edges
            // from bage's import FACTS + the XH1 resolver — replacing the old
            // literal-kind-match heuristic that guessed a synthetic target from
            // the `use` statement's own text.

            resolved_segments.push(own_segments);
            resolved_ids.push(id);
        }

        // Interstitial pieces: the bytes between a container's blocks, so the
        // container's spans tile it. Identity is the run's position among its
        // container's runs — deterministic, so unchanged bytes re-ingest to
        // the same ids.
        let mut gap_counts: HashMap<Option<usize>, u32> = HashMap::new();
        for (g, gap) in parsed.gaps.iter().enumerate() {
            let (parent_segments, parent_id): (&[String], &NodeId) = match gap.parent {
                Some(p) => (&resolved_segments[p], &resolved_ids[p]),
                None => (std::slice::from_ref(&file_segment), &file_id),
            };
            let counter = gap_counts.entry(gap.parent).or_insert(0);
            let n = *counter;
            *counter += 1;
            let mut own_segments = parent_segments.to_vec();
            own_segments.push(format!("#interstitial:{n}"));
            let id = ids::build_id(artifact, &own_segments);
            out.nodes.push(interstitial_node(&id, &scope, gap, version));
            out.edges.push(contains_edge(
                parent_id,
                &id,
                &scope,
                version,
                Some(span_of(&gap.locator, gap_ordinals[g])),
            ));
        }

        // Tier-2 analysis-substrate sites (DL-45 / SPEC §6.7.8). One node per
        // bage `tier2_sites` site, kind `code.<Family>` (canonical taxonomy;
        // eligibility reads it as the declared snake_case family, which the
        // shipped unit rules class `graph_only`), contained by its innermost
        // enclosing tier-1 decl (or the file node when no decl encloses it).
        //
        // Identity is DETERMINISTIC + DISPOSABLE: (enclosing decl segments +
        // family + intra-(parent, family) ordinal) — NO slot-registry anchor
        // and NO content/ordinal-fallback pass. Sites are re-derived every
        // parse and never carried across edits, so a stable slot key would be
        // meaningless; the deterministic id lets a forward-only re-ingest
        // close the prior window + mint fresh via the same identity triple.
        // Tier-2 nodes deliberately get NEITHER `imports` NOR `renamed-to`/LLM
        // edges — three-tier sourcing routes those to tier-1 decls only.
        let mut tier2_ordinals: HashMap<(Option<usize>, &'static str), u32> = HashMap::new();
        for site in &parsed.sites {
            let enclosing = innermost_enclosing_block(&parsed.blocks, site);
            let (parent_segments, parent_id): (&[String], &NodeId) = match enclosing {
                Some(p) => (&resolved_segments[p], &resolved_ids[p]),
                None => (std::slice::from_ref(&file_segment), &file_id),
            };
            let family = family_kind(site.family);
            let counter = tier2_ordinals.entry((enclosing, family)).or_insert(0);
            let ordinal = *counter;
            *counter += 1;

            let mut own_segments = parent_segments.to_vec();
            own_segments.push(format!("#tier2:{family}:{ordinal}"));
            let id = ids::build_id(artifact, &own_segments);

            out.nodes
                .push(tier2_node(&id, &scope, site, family, version));
            // `annotates`, never `contains`: a site marks bytes its enclosing
            // piece already holds and sites overlap each other, so it is not a
            // piece of anything and must not appear where a reader tiles a
            // container's bytes (`ANNOTATES_VERB`).
            out.edges
                .push(annotates_edge(&id, parent_id, &scope, version));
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

/// Stable fallback used in place of a block's raw name when bage found none
/// (e.g. a glob import `use super::*;` in a test module — real, common Rust,
/// not a parse error: `bage::inspect::read_blocks` reports `name: ""` for it,
/// same shape as [`hylla_model::SlugDeduper`]'s empty-title fallback for
/// markdown headings). Without this, [`decl_node`] would mint a `NodeCore`
/// with an empty `name`, which `hylla_model::Node::validate` rejects
/// (`NodeError::EmptyName`) at `apply` time — surfaced downstream, far from
/// its actual cause, instead of never arising.
const EMPTY_BLOCK_NAME_FALLBACK: &str = "anonymous";

/// Substitutes [`EMPTY_BLOCK_NAME_FALLBACK`] for `name` when bage found no
/// name for a block; otherwise passes `name` through unchanged. Every
/// identity/name-derivation input in [`CodeBuilder::build_file`] and
/// [`decl_node`] goes through this so an empty name can never reach a
/// [`SlugDeduper`] call or a [`NodeCore::name`](hylla_model::NodeCore) field.
fn effective_name(name: &str) -> &str {
    if name.is_empty() {
        EMPTY_BLOCK_NAME_FALLBACK
    } else {
        name
    }
}

/// The content-match anchor id for a block, given its precomputed `chain`
/// (module doc, signal 1; `build_file`'s `content_chains` computation) — the
/// full ancestor fingerprint path of `kind:region_hash:ordinal` segments up
/// to the file root. Built from CONTENT fingerprints alone (never a resolved
/// name-based parent segment), so this lookup never depends on another
/// block's SLUG having resolved first — every block in the file can still be
/// probed in one pass (`build_file`'s pass 1) in plain source order,
/// regardless of containment nesting, because a parent's chain is always
/// computed before its children's (`ids::nest` + source-order guarantee: a
/// parent's index always precedes its children's).
///
/// Minted through [`evict_id_bounds`], which owns the content-anchor root
/// segment: eviction brackets exactly these ids, so a second spelling of that
/// segment here would let the two drift back into a stringly contract.
fn content_anchor_id(artifact: &ArtifactRef, chain: &str) -> NodeId {
    evict_id_bounds(artifact, Utf8Path::new(chain)).exact_content_anchor
}

/// One unmatched block's resolved identity within its `(parent, kind)`
/// group, produced by [`resolve_unmatched_group`].
struct SlotDecision {
    /// The slug this block's primary [`NodeId`] must be built from — the
    /// recorded prior slug if this block claimed a rename, else the
    /// block's own current-name-derived candidate slug.
    stable_slug: String,
    /// `Some(old_slug)` only if this block claimed a rename (its recorded
    /// prior slug differs from its own current name) — the only case that
    /// mints a `renamed-to` alias edge.
    renamed_from: Option<String>,
}

/// The shared leading-character run length between `a` and `b` — a cheap
/// similarity score used by [`resolve_unmatched_group`] to disambiguate
/// which of several unmatched candidates a recorded prior slug most likely
/// belongs to. Chosen over full edit distance because it needs no extra
/// dependency and cheaply captures the common "append/replace a suffix"
/// rename shape (`foo` -> `foo2`, `Handler` -> `HandlerV2`); critically, an
/// EXACT match (an unrenamed decl whose ordinal merely drifted) always
/// scores maximally, so it always wins the greedy assignment below over any
/// merely-partial-prefix contender.
fn prefix_similarity(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

/// Reads the raw slug recorded at `anchor_id` (if any), independent of any
/// specific candidate's own name.
///
/// [`registry::resolve`] can only answer "is THIS candidate's name the one
/// recorded here" (New/Stable/Renamed relative to a single candidate);
/// [`resolve_unmatched_group`] needs the recorded name itself so it can
/// compare it against EVERY candidate in the group, not just whichever one
/// happens to share this anchor's ordinal position. Passing `""` — never a
/// legal [`SlugDeduper`] output — as the probe candidate guarantees
/// `registry::resolve` reports `Renamed` (never `Stable`) whenever an
/// anchor exists, which is exactly the raw recorded value this needs.
async fn probe_prior_slug<R: NodeLookup>(
    reader: &R,
    scope: &Scope,
    anchor_id: &NodeId,
) -> Result<Option<String>, R::Error> {
    match registry::resolve(reader, scope, anchor_id, "").await? {
        SlotResolution::New | SlotResolution::Stable => Ok(None),
        SlotResolution::Renamed { prior_slug } => Ok(Some(prior_slug)),
    }
}

/// Resolves EVERY unmatched block sharing one `(parent, kind)` group
/// together, rather than block-by-block, so a same-level sibling insertion
/// can never misattribute a genuinely renamed sibling's identity onto an
/// unrelated new sibling purely because it happens to land at that
/// sibling's old ordinal position.
///
/// # Why block-by-block ordinal matching alone is insufficient
///
/// A pure per-block, first-come ordinal probe (numbered by source position
/// among unmatched siblings) cannot distinguish "the decl that used to be
/// at slot 0 moved to slot 1 because something new was inserted before it"
/// from "the decl that is now at slot 0 IS the one slot 0 used to record" —
/// both look identical from position alone. This resolves the ambiguity
/// with the only other signal available without a full content diff: name
/// similarity ([`prefix_similarity`]). Every candidate in the group is
/// scored against every LIVE (non-stale) recorded slot in the group, and
/// slots are claimed one similarity level at a time (highest first); a
/// pairing is only claimed when it is the UNIQUE candidate at that level on
/// BOTH sides. A single unmatched candidate against a single live prior
/// slot (e.g. `foo` -> `bar`, no shared prefix) is always unambiguous and
/// claims normally — position is never consulted, deliberately: it is the
/// exact signal that produces the misattribution this function exists to
/// prevent, so a genuine tie mints a fresh identity for every party to it
/// instead of guessing by position.
///
/// Each member's OWN naive ordinal position (its index within `members`,
/// which is source order) is still what gets WRITTEN as its bookkeeping
/// anchor for the next ingest — only which prior recorded slug a member is
/// allowed to CLAIM changes.
///
/// Returns the resolved [`SlotDecision`] per block index plus every
/// bookkeeping `registry.SlotAnchor` node this group's members write.
#[allow(clippy::too_many_arguments)]
async fn resolve_unmatched_group<R: NodeLookup>(
    reader: &R,
    scope: &Scope,
    artifact: &ArtifactRef,
    parent_segments: &[String],
    kind: &str,
    members: &[(usize, String)],
    consumed_slugs: &HashSet<String>,
    version: Snapshot,
) -> Result<(HashMap<usize, SlotDecision>, Vec<Node>), R::Error> {
    let mut own_anchor_ids = Vec::with_capacity(members.len());
    let mut prior_slugs: Vec<Option<String>> = Vec::with_capacity(members.len());
    for ordinal in 0..members.len() {
        let mut anchor_segments = parent_segments.to_vec();
        anchor_segments.push(format!("#{kind}-{ordinal}"));
        let anchor_id = ids::build_id(artifact, &anchor_segments);
        let prior = probe_prior_slug(reader, scope, &anchor_id)
            .await?
            .filter(|slug| !consumed_slugs.contains(slug));
        own_anchor_ids.push(anchor_id);
        prior_slugs.push(prior);
    }

    // Score every (member, live prior slot) pair.
    let mut scored: Vec<(usize, usize, usize)> = Vec::new();
    for (member_pos, (_, candidate_slug)) in members.iter().enumerate() {
        for (prior_ordinal, prior) in prior_slugs.iter().enumerate() {
            if let Some(prior_slug) = prior {
                scored.push((
                    member_pos,
                    prior_ordinal,
                    prefix_similarity(candidate_slug, prior_slug),
                ));
            }
        }
    }

    // Claim strictly by descending similarity score, processing one score
    // level at a time, and ONLY when a (member, prior) pairing is the
    // UNIQUE candidate on BOTH sides among what remains unclaimed at that
    // score level — never by falling back to source position to break a
    // genuine tie. A positional tie-break silently reproduces the exact
    // misattribution this function exists to prevent (module doc): a
    // brand-new sibling that happens to share AS MUCH name-similarity with
    // a stale slot as the genuinely renamed sibling would otherwise "win"
    // that slot purely because it landed at the slot's old ordinal
    // position. When two-or-more candidates are equally good matches for
    // one prior slot (or one candidate is equally close to two-or-more
    // prior slots), there is no signal left to break the tie correctly —
    // minting a fresh identity for every party to the tie is the fail-safe
    // choice: it can under-detect a genuine rename in a truly ambiguous
    // case, but it never fabricates a rename edge onto the wrong target.
    let mut claimed_priors: HashSet<usize> = HashSet::new();
    let mut claimed_members: HashSet<usize> = HashSet::new();
    let mut claim: HashMap<usize, usize> = HashMap::new();

    let mut score_levels: Vec<usize> = scored.iter().map(|&(_, _, score)| score).collect();
    score_levels.sort_unstable();
    score_levels.dedup();
    for &score in score_levels.iter().rev() {
        let round: Vec<(usize, usize)> = scored
            .iter()
            .filter(|&&(member_pos, prior_ordinal, s)| {
                s == score
                    && !claimed_members.contains(&member_pos)
                    && !claimed_priors.contains(&prior_ordinal)
            })
            .map(|&(member_pos, prior_ordinal, _)| (member_pos, prior_ordinal))
            .collect();

        let mut member_counts: HashMap<usize, usize> = HashMap::new();
        let mut prior_counts: HashMap<usize, usize> = HashMap::new();
        for &(member_pos, prior_ordinal) in &round {
            *member_counts.entry(member_pos).or_insert(0) += 1;
            *prior_counts.entry(prior_ordinal).or_insert(0) += 1;
        }

        for (member_pos, prior_ordinal) in round {
            if member_counts[&member_pos] == 1 && prior_counts[&prior_ordinal] == 1 {
                claimed_members.insert(member_pos);
                claimed_priors.insert(prior_ordinal);
                claim.insert(member_pos, prior_ordinal);
            }
        }
    }

    let mut decisions = HashMap::with_capacity(members.len());
    let mut anchor_nodes = Vec::with_capacity(members.len());
    for (member_pos, (block_index, candidate_slug)) in members.iter().enumerate() {
        // The bookkeeping anchor records the CURRENT name at this block's
        // own naive ordinal position, so a later stable re-ingest under
        // the new name resolves `Stable`, not an endless repeated
        // `Renamed`.
        anchor_nodes.push(anchor_node(
            &own_anchor_ids[member_pos],
            scope,
            candidate_slug,
            version,
        ));

        let decision = match claim.get(&member_pos) {
            Some(&prior_ordinal) => {
                let recorded = prior_slugs[prior_ordinal]
                    .clone()
                    .expect("a claimed prior slot always has a recorded slug");
                let renamed_from = (recorded != *candidate_slug).then(|| recorded.clone());
                SlotDecision {
                    stable_slug: recorded,
                    renamed_from,
                }
            }
            None => SlotDecision {
                stable_slug: candidate_slug.clone(),
                renamed_from: None,
            },
        };
        decisions.insert(*block_index, decision);
    }

    Ok((decisions, anchor_nodes))
}

/// Builds the per-file holder node: the root of the file's ordered piece
/// edges, whose span offsets are file-relative and so cannot hang from a
/// container spanning two files.
///
/// Its kind sits OUTSIDE the `code.` namespace because a code node is a
/// language unit and a file is not one in any language (DL-348 item 2).
///
/// `content` is the whole-file source text, but survives [`strip_container_content`]
/// only when the file has no pieces — a file WITH pieces holds its bytes in
/// them and addresses its own region through `locator` (DL-348 item 7).
/// Both are `None` iff the file is not valid UTF-8 (see
/// [`crate::parser::ParsedFile::content`]).
fn file_node(
    id: &NodeId,
    scope: &Scope,
    file_segment: &str,
    content: Option<String>,
    locator: Option<hylla_model::Locator>,
    version: Snapshot,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: hylla_model::node::SOURCE_FILE_KIND.into(),
            name: file_segment.into(),
            locator,
            content,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

fn anchor_node(id: &NodeId, scope: &Scope, stable_slug: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "registry.SlotAnchor".into(),
            name: stable_slug.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// Builds one declaration node. `content` = the EXACT source slice of the
/// block's locator byte range (`ParsedBlock::content`, SPEC §6.2
/// content-duplication, DL-45 FULL conformance) — identity still keys on
/// the locator's `region_hash`, not on this field, so populating it does not
/// disturb the two-pass content-match/ordinal-fallback resolution.
fn decl_node(
    id: &NodeId,
    scope: &Scope,
    block: &crate::parser::ParsedBlock,
    version: Snapshot,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: format!("code.{}", block.kind).into(),
            name: effective_name(&block.name).into(),
            locator: Some(block.locator.clone()),
            content: block.content.clone(),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// Kind of the stub this builder mints for an import target; it shares the
/// `code.` prefix with parser kinds but no parser emits it.
pub(crate) const IMPORT_TARGET_KIND: &str = "code.ImportTarget";

fn import_target_node(id: &NodeId, scope: &Scope, target: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: IMPORT_TARGET_KIND.into(),
            name: target.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// The canonical PascalCase family name for a tier-2 site's kind
/// (`code.<Family>`). Kept an EXPLICIT match (never `Debug`/derive) so the
/// wire kind is a deliberate contract: its snake_case form must match the
/// family a unit-rule declaration names, or eligibility refuses the site as
/// undeclared.
fn family_kind(family: Tier2Family) -> &'static str {
    match family {
        Tier2Family::Allocation => "Allocation",
        Tier2Family::ResourceAcquisition => "ResourceAcquisition",
        Tier2Family::ResourceRelease => "ResourceRelease",
        Tier2Family::EarlyReturn => "EarlyReturn",
        Tier2Family::Panic => "Panic",
        Tier2Family::Defer => "Defer",
        Tier2Family::Spawn => "Spawn",
        Tier2Family::LockAcquire => "LockAcquire",
        Tier2Family::LockRelease => "LockRelease",
    }
}

/// The nine tier-2 substrate family suffixes (`code.<Family>`) — the exact set
/// [`family_kind`] can emit. Single const so the XH2 decl-index filter
/// ([`decl_index_role`]) and the tier-2 minter stay in lockstep: a
/// family added on one side but not the other would silently re-admit substrate
/// sites into the (path, name) import-origin index — the false-`Extracted`
/// class where `use foo` binds a `ResourceAcquisition` site sharing the name.
/// `tier2_family_kinds_cover_all_variants` locks it against every enum variant.
const TIER2_FAMILY_KINDS: [&str; 9] = [
    "Allocation",
    "ResourceAcquisition",
    "ResourceRelease",
    "EarlyReturn",
    "Panic",
    "Defer",
    "Spawn",
    "LockAcquire",
    "LockRelease",
];

/// Role a tier-1 grammar block plays in the cross-file `(path, name)` import-
/// origin index. The old boolean `is_importable_decl_kind` conflated THREE
/// independent axes — "is an import origin" and "encloses its members" and
/// "is a transparent wrapper" — and collapsing them re-opened the false-
/// `Extracted` gate on whichever axis the boolean got wrong (impl-method shadow
/// when a non-origin also lost its enclosing span; decorator-wrapper false-bind
/// when a transparent wrapper was treated as an origin). Splitting the roles is
/// the fix: each kind maps to exactly one policy. Single-sourced here so
/// `pipeline.rs` indexes on the SAME taxonomy the minter emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeclIndexRole {
    /// Normal importable decl on the [`IMPORTABLE_DECL_KINDS`] allowlist
    /// (`fn`/`struct`/`class`/…): an `import` binds it BY NAME **and** its byte
    /// span ENCLOSES nested members (keeping a method/inner fn off the top-level
    /// index). Indexed as a candidate AND contributes an enclosing span. This is
    /// the ONLY candidacy role, and it is reachable ONLY by allowlist — never by
    /// default (the default is [`SpanOnly`], the non-fabricating axis).
    ///
    /// [`SpanOnly`]: DeclIndexRole::SpanOnly
    CandidateAndSpan,
    /// The DEFAULT role: a block that ENCLOSES its members but is NEVER an import
    /// origin. Named examples: Rust `impl Foo` (name `Foo` would shadow the real
    /// `struct Foo`, yet its methods must not leak top-level) and TS `namespace N`
    /// / `internal_module` (encloses nested exports). AND every kind not on the
    /// [`IMPORTABLE_DECL_KINDS`] allowlist, a wrapper, or a meta/tier-2 kind — the
    /// non-decl grammar nodes bage's open substring outline over-emits
    /// (`attribute_item`, `foreign_mod_item`, `class_pattern`, an unknown future
    /// kind).
    ///
    /// INVARIANT (why this is the safe default, not [`Excluded`]): the two axes
    /// are ASYMMETRIC. The SPAN axis is CONSERVATIVE — an enclosing span only ever
    /// REMOVES a nested candidate from the top-level `(path, name)` index (a recall
    /// miss at worst). The CANDIDACY axis FABRICATES — it ADDS a bind. So candidacy
    /// stays deny-by-default (allowlist only) while the span contribution is safe
    /// to grant by default: an unknown kind encloses-but-never-binds, keeping the
    /// table safe on BOTH axes against every future grammar kind. Dropping the span
    /// for unknowns (making them [`Excluded`]) regressed TS `internal_module` — its
    /// lost enclosing span un-suppressed a nested `export function f`, which then
    /// source-order first-won over the genuine top-level export of the same name.
    ///
    /// [`Excluded`]: DeclIndexRole::Excluded
    SpanOnly,
    /// Transparent wrapper: excluded from BOTH the candidate index AND the span
    /// set, so the real inner definition it wraps stays top-level and binds.
    /// Python `decorated_definition` wraps a `function_definition`/
    /// `class_definition`; the wrapper node is named after the DECORATOR
    /// (false-bind if indexed) and its span would otherwise swallow the inner
    /// `def` (silent decl-edge loss). Distinct from [`SpanOnly`] precisely
    /// because its span must NOT enclose — the inner def is the real top-level
    /// item, not a member.
    ///
    /// [`SpanOnly`]: DeclIndexRole::SpanOnly
    Transparent,
    /// Reserved for the meta + tier-2 kinds whose span must NOT enclose (so it is
    /// NOT the default — an unlisted kind is [`SpanOnly`], see above): every
    /// non-`code.` kind, the per-file holder included (a whole-file span would
    /// suppress EVERY top-level decl), `code.ImportTarget` (synthetic), and every
    /// tier-2 substrate site (a `call_expression`/`return` encloses no decl, and
    /// `use foo` must never resolve to a same-named substrate site). Absent from
    /// candidate index AND span set entirely — the only role that contributes to
    /// neither, precisely because granting either would harm (candidacy → false
    /// bind; span → the file holder suppresses all decls).
    ///
    /// [`SpanOnly`]: DeclIndexRole::SpanOnly
    Excluded,
}

/// Grammar node kinds that are TRANSPARENT wrappers ([`DeclIndexRole::Transparent`]):
/// excluded from candidate index AND span set so the wrapped inner definition
/// stays top-level and binds. Two wrapper shapes, same policy:
///   * Python `decorated_definition` wraps a `function_definition`/
///     `class_definition`; the wrapper is named after the DECORATOR (false-bind)
///     and its span would swallow the inner def (silent decl-edge loss for
///     `@property`/`@cache`/`@app.route`-decorated defs).
///   * TS `ambient_declaration` (`declare function f` / `declare namespace N`)
///     wraps the real inner `function_declaration`/`internal_module`; the wrapper
///     carries the inner's name and appears FIRST in source (would first-win),
///     so treating it as an origin false-binds the wrapper. Transparent keeps the
///     inner decl top-level so a genuine `declare function f` still binds.
///
/// Extend deliberately.
const TRANSPARENT_WRAPPER_KINDS: [&str; 2] = ["decorated_definition", "ambient_declaration"];

/// The tier-1 grammar node kinds that are genuine IMPORTABLE declarations — the
/// [`DeclIndexRole::CandidateAndSpan`] allowlist (DENY-BY-DEFAULT: only a kind
/// listed here becomes an import-origin candidate; see [`decl_index_role`]).
///
/// The set = what `bage` itself treats as a declaration for the FOUR resolver
/// languages (`resolve/mod.rs`: Rust, TypeScript/JS, Python, Go — the only
/// languages whose imports bind to decl nodes), sourced+quoted from bage@v0.8.0
/// (checkout `9ddbc22`):
///   * Rust — `rust_exports` `pub` item query: `[(function_item) (struct_item)
///     (enum_item) (trait_item) (const_item) (static_item) (mod_item)
///     (type_item) (union_item)]` (facts.rs:444). `impl_item` is NOT a decl here
///     (it is [`DeclIndexRole::SpanOnly`]).
///   * TS/JS — `ts_decl_exports` match arms: `function_declaration`,
///     `generator_function_declaration`, `class_declaration`,
///     `abstract_class_declaration`, `interface_declaration`, `enum_declaration`,
///     `type_alias_declaration`, `lexical_declaration`, `variable_declaration`
///     (facts.rs:622-631).
///   * Python — module-level def kinds `function_definition` / `class_definition`
///     (facts.rs:1358; Python has no export syntax — every top-level def/class is
///     importable).
///   * Go — package-level `*_declaration` kinds bage's outline emits
///     (`function_declaration` shared with TS/JS, plus `method_declaration`,
///     `type_declaration`, `const_declaration`, `var_declaration`).
///
/// bage's `is_decl_kind` (inspect.rs) is a SUBSTRING matcher over an OPEN grammar
/// node set — it over-emits non-decl kinds (`attribute_item`, `foreign_mod_item`,
/// `class_pattern`, `ambient_declaration`, …) that end in `_item`/`_declaration`
/// or contain `class`/`definition`. Under-listing here only ever MISSES a real
/// decl edge (a tolerable recall gap); it can NEVER admit one of those non-decl
/// kinds as a false-`Extracted` bind — which is the whole point of deny-by-
/// default and the gate criterion this table exists to satisfy.
const IMPORTABLE_DECL_KINDS: [&str; 24] = [
    // Rust (bage facts.rs:444 `pub` export item query).
    "function_item",
    "struct_item",
    "enum_item",
    "trait_item",
    "const_item",
    "static_item",
    "mod_item",
    "type_item",
    "union_item",
    // Python (bage facts.rs:1358 module-level defs; no export syntax).
    "function_definition",
    "class_definition",
    // TypeScript/JavaScript (bage facts.rs:622-631 export decl arms).
    "function_declaration",
    "generator_function_declaration",
    "class_declaration",
    "abstract_class_declaration",
    "interface_declaration",
    "enum_declaration",
    "type_alias_declaration",
    "lexical_declaration",
    "variable_declaration",
    // Go package-level decls (`function_declaration` shared above).
    "method_declaration",
    "type_declaration",
    "const_declaration",
    "var_declaration",
];

/// Classifies a full `code.<…>` node kind into its [`DeclIndexRole`]. Candidacy
/// (the FABRICATING axis) is DENY-BY-DEFAULT — a kind is an import-origin
/// candidate ONLY on the [`IMPORTABLE_DECL_KINDS`] allowlist. The span (the
/// CONSERVATIVE axis) is grant-by-default — every unlisted kind is
/// [`DeclIndexRole::SpanOnly`], enclosing-but-never-binding, so an unknown
/// grammar kind can only ever MISS a decl, never fabricate one, on BOTH axes.
/// Single-sourced here so `pipeline.rs`'s decl index filters on the SAME taxonomy
/// the minter emits; a divergence would re-open the false-`Extracted` gate
/// criterion. Order: meta/tier-2 (span must not enclose) → wrapper → allowlist →
/// SpanOnly default.
pub(crate) fn decl_index_role(kind: &str) -> DeclIndexRole {
    let Some(bare) = kind.strip_prefix("code.") else {
        // Non-`code.` node — the per-file holder, a doc node, a container:
        // never a code decl origin, and the holder's whole-file span would
        // suppress every top-level decl. Excluded, not SpanOnly.
        return DeclIndexRole::Excluded;
    };
    // Meta, interstitial pieces + tier-2: the ONLY `code.` kinds whose span must
    // NOT enclose. An interstitial run lies between decls and is never one; a
    // tier-2 site encloses no decl and `use foo` must never bind a same-named
    // substrate site. Excluded,
    // never the SpanOnly default (keeps the `TIER2_FAMILY_KINDS` lockstep live).
    if bare == "ImportTarget" || kind == INTERSTITIAL_KIND || TIER2_FAMILY_KINDS.contains(&bare) {
        return DeclIndexRole::Excluded;
    }
    if TRANSPARENT_WRAPPER_KINDS.contains(&bare) {
        return DeclIndexRole::Transparent;
    }
    if IMPORTABLE_DECL_KINDS.contains(&bare) {
        return DeclIndexRole::CandidateAndSpan;
    }
    // DEFAULT = SpanOnly (conservative): an unlisted kind — Rust `impl_item`, TS
    // `internal_module`/`module`, or any non-decl grammar node bage over-emits
    // (`attribute_item`, `foreign_mod_item`, `class_pattern`, an unknown future
    // kind) — ENCLOSES its members but is NEVER an import origin. The span can
    // only MISS a real decl (recall gap); the fabricating candidacy axis stayed
    // allowlist-only above. Excluding unknowns instead would drop enclosing spans
    // and leak nested members to the top level (the `internal_module` regression).
    DeclIndexRole::SpanOnly
}

/// Index (into `blocks`) of the innermost tier-1 decl whose byte range fully
/// encloses `site`, or `None` when no decl encloses it (a top-level statement
/// — then contained by the file node). Blocks are well-nested, so "innermost"
/// is the enclosing block with the greatest `start_byte` (deepest); an exact
/// `start_byte` tie breaks to the smaller `end_byte`. NEVER by source order —
/// enclosure is a pure byte-range fact, order-independent.
fn innermost_enclosing_block(blocks: &[ParsedBlock], site: &ParsedSite) -> Option<usize> {
    let s = site.locator.start_byte;
    let e = site.locator.end_byte;
    let mut best: Option<usize> = None;
    for (i, b) in blocks.iter().enumerate() {
        if b.locator.start_byte <= s && e <= b.locator.end_byte {
            best = match best {
                None => Some(i),
                Some(bi) => {
                    let cur = &blocks[bi].locator;
                    let cand = &b.locator;
                    if cand.start_byte > cur.start_byte
                        || (cand.start_byte == cur.start_byte && cand.end_byte < cur.end_byte)
                    {
                        Some(i)
                    } else {
                        Some(bi)
                    }
                }
            };
        }
    }
    best
}

/// Builds one tier-2 analysis-substrate node. `kind` = `code.<Family>` (the
/// canonical family, matching the enrichment substrate denylist); `name` = the
/// site's best-effort call target, falling back to the family name when bage
/// found no named child (a bare `return;`) so `Node::validate` never rejects
/// an empty name. It carries NO content: a site is a MARKER on bytes a piece
/// already holds, and its locator is how it points at them — copying them here
/// would store the same bytes twice (DL-348 item 7). No slot anchor: identity
/// is disposable, keyed only on the deterministic id built by the caller.
fn tier2_node(
    id: &NodeId,
    scope: &Scope,
    site: &ParsedSite,
    family: &str,
    version: Snapshot,
) -> Node {
    let name = if site.name.is_empty() {
        family
    } else {
        site.name.as_str()
    };
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: format!("code.{family}").into(),
            name: name.into(),
            locator: Some(site.locator.clone()),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

pub(crate) fn contains_edge(
    from: &NodeId,
    to: &NodeId,
    scope: &Scope,
    version: Snapshot,
    span: Option<ContainsSpan>,
) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.code_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span,
        version: SnapshotWindow::open(version),
    }
}

/// Drops the `content` of every node the spanned `contains` edges make a
/// CONTAINER: its bytes live in the pieces below it, which tile it exactly, so
/// keeping a copy here would store them twice (DL-348 item 7).
///
/// A container is not left without a way to reach its bytes — it keeps the
/// `contains` edges that address them, and its own `locator`.
///
/// Runs over the WHOLE ingest output, after the split has re-pointed pieces:
/// whether a node is a container is only known once every piece exists, and a
/// unit the split divided becomes one only there.
pub fn strip_container_content(nodes: &mut [Node], edges: &[Edge]) {
    let containers: HashSet<&NodeId> = edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains && e.span.is_some())
        .map(|e| &e.from)
        .collect();
    for node in nodes.iter_mut() {
        if containers.contains(&node.core.id) {
            node.core.content = None;
        }
    }
}

/// Binds a tier-2 marker to the node whose bytes it annotates
/// ([`hylla_model::edge::ANNOTATES_VERB`]).
fn annotates_edge(site: &NodeId, target: &NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from: site.clone(),
        to: target.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(hylla_model::edge::ANNOTATES_VERB.into()),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.code_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

/// Kind of the pieces holding the bytes between a container's blocks. It
/// carries the parser prefix because its class is declared per language like
/// any parser kind, never fixed here.
pub(crate) const INTERSTITIAL_KIND: &str = "code.interstitial";

/// Position of every piece among its container's pieces: `blocks[i]` gets
/// `.0[i]`, `gaps[g]` gets `.1[g]`. Pieces order by start byte; the parser
/// already refused overlap, so byte order is the only order.
fn piece_ordinals(
    blocks: &[ParsedBlock],
    positions: &[BlockPos],
    gaps: &[ParsedGap],
) -> (Vec<u32>, Vec<u32>) {
    // (start, end, is_gap, index into blocks or gaps) per container.
    type Piece = (u64, u64, bool, usize);
    let mut per_parent: HashMap<Option<usize>, Vec<Piece>> = HashMap::new();
    for (i, (block, pos)) in blocks.iter().zip(positions).enumerate() {
        per_parent.entry(pos.parent).or_default().push((
            block.locator.start_byte,
            block.locator.end_byte,
            false,
            i,
        ));
    }
    for (g, gap) in gaps.iter().enumerate() {
        per_parent.entry(gap.parent).or_default().push((
            gap.locator.start_byte,
            gap.locator.end_byte,
            true,
            g,
        ));
    }
    let mut block_ordinals = vec![0; blocks.len()];
    let mut gap_ordinals = vec![0; gaps.len()];
    for pieces in per_parent.values_mut() {
        pieces.sort_unstable();
        for (ordinal, &(_, _, is_gap, index)) in pieces.iter().enumerate() {
            let ordinal = u32::try_from(ordinal).expect("a container holds fewer than 2^32 pieces");
            if is_gap {
                gap_ordinals[index] = ordinal;
            } else {
                block_ordinals[index] = ordinal;
            }
        }
    }
    (block_ordinals, gap_ordinals)
}

fn span_of(locator: &hylla_model::Locator, ordinal: u32) -> ContainsSpan {
    ContainsSpan {
        ordinal,
        start: locator.start_byte,
        end: locator.end_byte,
    }
}

/// One interstitial piece node: graph structure holding the exact bytes of
/// its run, so the file reproduces from its leaves.
fn interstitial_node(id: &NodeId, scope: &Scope, gap: &ParsedGap, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: INTERSTITIAL_KIND.into(),
            name: "interstitial".into(),
            locator: Some(gap.locator.clone()),
            content: gap.content.clone(),
            veracity: None,
            embedding_rejected: false,
            // Bytes between declarations call nothing.
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// Provenance stamp for corpus-level `imports` edges — bumped from the
/// superseded `hylla-ingest.imports@0.1.0` literal-kind heuristic to mark the
/// XH2 fact+resolver source (a stale-provenance query would otherwise silently
/// mix old guessed edges with the new resolved ones).
const IMPORTS_PROVENANCE: &str = "hylla-ingest.xfile_imports@0.2.0";

/// Builds one `imports` edge at the given confidence `tier`. A `Resolved` target
/// (real in-corpus file/decl) is `Extracted` (confidence 1.0); an unresolved
/// (`External`/`Ambiguous`) fallback pointing at a synthetic `code.ImportTarget`
/// is `Ambiguous` — the never-guess boundary made visible in the tier, never a
/// fabricated concrete target dressed as `Extracted`.
fn imports_edge(
    from: &NodeId,
    to: &NodeId,
    scope: &Scope,
    version: Snapshot,
    tier: ConfidenceTier,
) -> Edge {
    let confidence = match tier {
        ConfidenceTier::Ambiguous => 0.5,
        _ => 1.0,
    };
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: IMPORTS_PROVENANCE.into(),
        confidence,
        confidence_tier: tier,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

fn rename_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        // Rename-alias edges (§6.9) carry the `renamed-to` verb; the three
        // structural families offer no dedicated alias family, so they ride
        // the open-enumeration `depends_on` verb slot.
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("renamed-to".into()),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.rename_registry@0.1.0".into(),
        confidence: 0.8,
        confidence_tier: ConfidenceTier::Inferred,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

// ===========================================================================
// XH2 — corpus-level cross-file `imports` edge pass.
//
// Runs ONCE after the whole build fan-out completes (the pipeline's
// single-writer seam), consuming every file's bage import/export FACTS
// ([`FileLinkage`]) plus the assembled file/decl node ids. For each import it
// resolves the source specifier through the XH1 [`crate::resolve`] resolver,
// follows re-export chains to their origin decl (cycle-guarded, never a hang),
// and emits REAL edges only where DECIDABLE — every unresolved/ambiguous import
// keeps a synthetic `code.ImportTarget` at `Ambiguous` tier, never a guessed
// concrete target.
// ===========================================================================

/// The nodes/edges the corpus-level [`link_imports`] pass contributes: any
/// synthetic `code.ImportTarget` fallback nodes plus the `imports` edges.
#[derive(Debug, Default)]
pub struct CrossFileOutput {
    /// Synthetic `code.ImportTarget` nodes for unresolved/ambiguous imports
    /// (deduped by id across the whole corpus).
    pub nodes: Vec<Node>,
    /// `imports` edges: `Extracted` file→file / name→decl for resolved imports,
    /// `Ambiguous` file→`ImportTarget` for the rest.
    pub edges: Vec<Edge>,
}

/// The deterministic per-file holder node id for a root-relative `file_path` —
/// mirrors [`CodeBuilder::build_file`]'s own `file_id` derivation so the
/// cross-file pass keys the SAME id the file node was minted under. An absolute
/// path here would tie the id to one checkout directory.
pub fn file_node_id(artifact: &ArtifactRef, file_path: &str) -> NodeId {
    NodeIdBuilder::new(artifact).segment(file_path).build()
}

/// Maps a bage [`bage::parser::Lang`] to the resolver's [`Language`], or `None`
/// for a language with no module-resolution rules (which is exactly the set for
/// which bage returns no facts, so callers never hit `None` for a real
/// linkage).
fn resolve_language(lang: bage::parser::Lang) -> Option<Language> {
    use bage::parser::Lang;
    Some(match lang {
        Lang::Rust => Language::Rust,
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => Language::TypeScript,
        Lang::Python => Language::Python,
        Lang::Go => Language::Go,
        _ => return None,
    })
}

/// The module path handed to the resolver for an import. bage already splits the
/// source module (`source_specifier`) from the imported symbols (`items`), and
/// every language the resolver handles resolves on the module portion alone
/// (Rust `crate::api` binds `api.rs`; the trailing symbol is a decl inside it),
/// so the specifier passes through verbatim — never re-concatenating a symbol
/// the resolver would then have to strip back off.
fn module_path(spec: &str) -> &str {
    spec
}

/// The module-level imports `imp` stands for. bage reports a Rust `use` with no
/// path prefix (`use Kind as K;`, `use {a, b};`) with an EMPTY `source_specifier`
/// because each ITEM is itself a module path, so such an import splits into one
/// whole-module import per item; resolving the empty specifier instead would
/// collapse every one onto a single nameless target. A nested glob item
/// (`use {a::*}`) keeps its glob meaning under its own prefix. An item naming no
/// module (a bare `*`) and a prefixless import with no items name nothing to
/// link, so they contribute nothing rather than a guessed target.
fn module_imports(imp: &ImportFact) -> Vec<Cow<'_, ImportFact>> {
    if !imp.source_specifier.is_empty() {
        return vec![Cow::Borrowed(imp)];
    }
    imp.items
        .iter()
        .filter_map(|item| {
            let (spec, glob) = match item.name.strip_suffix("::*") {
                Some(prefix) => (prefix, true),
                None => (item.name.as_str(), false),
            };
            (!spec.is_empty() && spec != "*").then(|| {
                Cow::Owned(ImportFact {
                    source_specifier: spec.to_string(),
                    items: Vec::new(),
                    glob,
                    re_export: imp.re_export,
                })
            })
        })
        .collect()
}

/// The source-side symbol names an import brings in. An import with named
/// `items` yields one per item's SOURCE name; a bare/glob/side-effect import
/// (empty `items`) OR a WHOLE-MODULE import (see [`is_whole_module_import`])
/// yields the single sentinel `"*"` — a module-level bind whose individual names
/// are unknown, so it links file→file only (never a fabricated per-name decl
/// edge).
fn import_symbols(imp: &ImportFact) -> Vec<String> {
    if imp.items.is_empty() || is_whole_module_import(imp) {
        vec!["*".to_string()]
    } else {
        imp.items.iter().map(|it| it.name.clone()).collect()
    }
}

/// Whether `imp` is a WHOLE-MODULE import that bage encoded with the MODULE as a
/// redundant `item` rather than a member symbol: Python `import X [as Y]` and Go
/// `import y "x"` both emit one item whose SOURCE `name` is the module specifier
/// itself (bage `facts.rs` python_imports `aliased_import` / go_imports aliased
/// arms), because those grammars carry no `from`/member syntax. Such an import
/// binds the MODULE (file→file), never a coincidentally same-named top-level decl
/// INSIDE it (`import helper as h` must not bind `def helper`) — the module-vs-
/// symbol distinction the flat [`ImportFact`] shape otherwise erases.
///
/// A genuine member import (`from m import s`, `use m::s`) names `s ≠ m`, so this
/// never misfires on it. The sole degenerate collision is a self-named member
/// (`from X import X`) — an astronomically rare construct — which degrades to a
/// file→file bind: a tolerable recall miss, never a fabricated decl edge.
fn is_whole_module_import(imp: &ImportFact) -> bool {
    !imp.glob && imp.items.len() == 1 && imp.items[0].name == imp.source_specifier
}

/// A single re-export branch of an exported name (see [`reexport_branches`]).
enum Branch<'a> {
    /// Onward hop to ANOTHER module: `(source specifier, SOURCE name)`. The chase
    /// resolves the specifier and continues under the source name — the origin
    /// module knows the symbol by its own name, never the re-exporter's alias.
    Module(&'a str, &'a str),
    /// A SOURCELESS aliased export (`export { make as build }`, no `from`): the
    /// exported-as name rebinds a SOURCE name in the SAME file. TS models this as
    /// an `ExportKind::Other` row with `alias` set and `re_exported_from == None`
    /// (falsifier gate-4 BLOCKER #2: previously ignored, so the exported-as alias
    /// first-wins bound an unrelated same-named decl instead of the source).
    SameFile(&'a str),
}

/// Every DISTINCT re-export branch of `symbol` in `linkage` — the source(s) the
/// exported-as name forwards to. bage's [`ExportFact`] keys `name` = the SOURCE
/// symbol and `alias` = the exported-as name, so an aliased re-export
/// (`pub use x as y`, `export { x as y } from …`) is MATCHED on the exported-as
/// name but CHASED under the source `name`. Covers BOTH cross-module re-exports
/// (`re_exported_from` set — any [`ExportKind`], not just `Reexport`, so a
/// `pub use` tagged `Other` is not lost) AND sourceless aliased exports
/// (`export { x as y }`, `re_exported_from == None`, `alias` present and ≠ source
/// — a same-file rename, never a plain owned export).
///
/// DISTINCTNESS is the split-origin signal: 2+ distinct branches (`pub use
/// crate::a::X; pub use crate::b::X`) = a SPLIT the caller degrades to
/// never-guess; two byte-identical rows collapse to one branch (a re-export
/// listed twice is not an ambiguity).
///
/// bage v0.8.4 export shapes (BF4) that flow through the `exported_as == symbol`
/// match WITHOUT special-casing: RESTRICTED-visibility re-exports
/// (`pub(crate) use crate::a::X` → row `name = X`, `visibility = Restricted`) —
/// coexistence is visibility-AGNOSTIC, a bounded re-export counts like a public
/// one; brace-group leaves (`pub use crate::{a::X}` → FLATTENED `name = X`,
/// `re_exported_from = crate::a`); bare-module (`pub use util` → `name = util`,
/// `re_exported_from = util`); `{self}` (`pub use crate::a::{self}` → module
/// leaf `name = a`, never a literal `self`); `pub extern crate foo [as bar]`.
/// GLOB rows (`name = "*"`, `glob = true`) do NOT flow here (no leaf to match) —
/// the chokepoint treats them as anonymous uniqueness-poison instead.
fn reexport_branches<'a>(linkage: &'a FileLinkage, symbol: &str) -> Vec<Branch<'a>> {
    let mut branches: Vec<Branch<'a>> = Vec::new();
    for e in &linkage.exports {
        let exported_as = e.alias.as_deref().unwrap_or(&e.name);
        if exported_as != symbol {
            continue;
        }
        let branch = match e.re_exported_from.as_deref() {
            // Cross-module re-export (`pub use crate::a::X`, `export … from`).
            Some(spec) => Branch::Module(spec, e.name.as_str()),
            // Sourceless rename (`export { make as build }`): a same-file rebind.
            // A plain owned export (`export function foo` — no alias) is NOT a
            // branch; only a genuine rename (alias present, alias ≠ source) is.
            None if e.alias.as_deref().is_some_and(|a| a != e.name) => {
                Branch::SameFile(e.name.as_str())
            }
            None => continue,
        };
        let dup = branches.iter().any(|b| match (b, &branch) {
            (Branch::Module(s1, n1), Branch::Module(s2, n2)) => s1 == s2 && n1 == n2,
            (Branch::SameFile(n1), Branch::SameFile(n2)) => n1 == n2,
            _ => false,
        });
        if !dup {
            branches.push(branch);
        }
    }
    branches
}

/// Outcome of the ONE decl-target binding chokepoint [`resolve_decl_target`].
/// INVARIANT: `Unique` is returned IFF the chokepoint proved EXACTLY ONE
/// in-corpus top-level decl candidate for `(start_file, symbol)` across ALL
/// branches (the file's own decl AND every re-export hop / aliased same-file
/// rebind). Zero or 2+ candidates collapse to [`DeclTarget::FileEdge`]
/// (never-guess) — the file→file edge survives, NO decl edge is minted.
enum DeclTarget {
    /// Proven-unique origin decl: its id + its file (for the file→file edge).
    Unique {
        file: camino::Utf8PathBuf,
        decl: NodeId,
    },
    /// Zero or 2+ candidates — an own-decl that COEXISTS with a re-export of the
    /// same name (facade own-decl-vs-re-export split), a cross-file split origin
    /// (2+ providers), an ambiguous multi-decl name, a glob re-export beside any
    /// named candidate (unknown-member uniqueness-poison), a member-suffix `*`, or
    /// a whole-module/external terminus. `file` = the best file→file terminus so
    /// the caller keeps that edge; `None` never occurs post top-level `Resolved`.
    FileEdge { file: Option<camino::Utf8PathBuf> },
    /// A re-export CYCLE with no decidable origin — the caller routes to the
    /// synthetic `code.ImportTarget` fallback (never a mid-cycle guess or a
    /// from==to self-edge).
    Cycle,
}

/// THE single target-binding chokepoint (falsifier gate-4 TERMINAL UNIFICATION).
/// Both [`link_imports`] and [`link_references`] bind a decl target ONLY through
/// here. The four earlier per-LAYER ambiguity checks — same-file `ambiguous_
/// decls`, cross-file export-index split, facade own-decl-vs-re-export, and the
/// alias-translation arms — each leaked a wrong-TARGET class because they were
/// applied on DIFFERENT sides of the seam; gathering ALL candidates in ONE walk
/// closes every hybrid. A definite decl edge exists ONLY on the `Unique` return
/// (uniqueness PROVED here), never a caller-side first-wins lookup.
///
/// Walks the re-export chain from `(start_file, symbol)`; at each file the symbol
/// may be OWNED by a top-level decl AND/OR re-exported onward. Rules (all
/// never-guess), evaluated per file:
///   * OWN decl coexists with ANY re-export branch of the same name → SPLIT
///     (`pub use crate::a::X` beside `pub const X`; `pub(crate) use crate::a::X`
///     beside `pub trait X`; `pub use self::X as Y` beside `pub trait Y`;
///     `export { make as build }` beside `type build`) → ambiguous.
///   * A GLOB re-export (`pub use crate::a::*`, `export * as ns`) coexists with an
///     own decl OR any explicit branch → ambiguous (unknown members may re-provide
///     the symbol cross-namespace; gate-5 S3/S4). Cannot tell which the use binds.
///   * The name is in `ambiguous_decls` (2+ top-level decls) → ambiguous.
///   * 2+ DISTINCT re-export branches (cross-file split origin) → ambiguous.
///   * Exactly one own decl, no branch → the UNIQUE origin.
///   * Exactly one branch, no own decl → chase it (alias-translated across the
///     hop, member-suffix + cycle guarded) and recurse.
///   * `symbol == "*"` (whole-module/glob), a member-suffix hop, or an
///     unresolvable onward hop → a file-only terminus (no decl — never a
///     bare-name Owned lookup, the gate-4 `self::X as Y` BLOCKER fix).
fn resolve_decl_target(
    start_file: &camino::Utf8Path,
    symbol: &str,
    by_path: &HashMap<&camino::Utf8Path, &FileLinkage>,
    decls: &HashMap<(camino::Utf8PathBuf, String), NodeId>,
    ambiguous_decls: &HashSet<(camino::Utf8PathBuf, String)>,
    lang: Language,
    project: &Project,
) -> DeclTarget {
    let mut cur_file = start_file.to_owned();
    let mut cur_sym = symbol.to_string();
    // Keyed on (file, symbol), NOT file alone: a legal chain may revisit a file
    // under a DIFFERENT symbol (`a` re-exports `b::x` and owns `y`; `b`
    // re-exports `a::y as x`) — decidable, not a cycle. Only revisiting the SAME
    // (file, symbol) is a true loop with no origin.
    let mut visited: HashSet<(camino::Utf8PathBuf, String)> = HashSet::new();
    visited.insert((cur_file.clone(), cur_sym.clone()));

    loop {
        // A glob/whole-module sentinel names no decl — file-only terminus.
        if cur_sym == "*" {
            return DeclTarget::FileEdge {
                file: Some(cur_file),
            };
        }
        let key = (cur_file.clone(), cur_sym.clone());
        let multi = ambiguous_decls.contains(&key);
        let owns = multi || decls.contains_key(&key);
        let linkage = by_path.get(cur_file.as_path()).copied();
        let branches = linkage
            .map(|l| reexport_branches(l, &cur_sym))
            .unwrap_or_default();
        // A wildcard re-export (`pub use a::*`, `export * from`, `export * as ns`)
        // has UNKNOWN members (bage v0.8.4 glob row `name = "*"`), so it may ITSELF
        // provide `cur_sym`. `reexport_branches` cannot name it (no leaf), so it is
        // gathered here as an anonymous extra candidate SOURCE: beside an own decl
        // OR any explicit branch it defeats uniqueness (gate-5 S3 Rust glob
        // cross-namespace, S4 TS `export * as ns`). Alone (no own decl, no branch)
        // the symbol may come from the glob only — the chain still terminates at a
        // file-edge below (no decl to name), never a guessed bind.
        let has_glob = linkage.is_some_and(|l| l.exports.iter().any(|e| e.glob));

        // AMBIGUITY (never-guess): an own decl AND a re-export of the same name
        // coexist (facade split), OR 2+ top-level decls of the name, OR 2+
        // distinct re-export branches (cross-file split origin), OR a glob
        // re-export coexists with any named candidate (own decl / branch).
        let glob_poison = has_glob && (owns || !branches.is_empty());
        if (owns && !branches.is_empty()) || multi || branches.len() >= 2 || glob_poison {
            return DeclTarget::FileEdge {
                file: Some(cur_file),
            };
        }

        // No re-export onward: the chain terminates HERE.
        if branches.is_empty() {
            return match decls.get(&key) {
                Some(decl) => DeclTarget::Unique {
                    file: cur_file,
                    decl: decl.clone(),
                },
                // Not owned and not re-exported: recall miss / external leaf —
                // file-only terminus, never a guessed bind.
                None => DeclTarget::FileEdge {
                    file: Some(cur_file),
                },
            };
        }

        // Exactly one branch, no own decl → follow it.
        let (next_spec, next_sym): (String, String) = match &branches[0] {
            Branch::Module(spec, name) => (spec.to_string(), name.to_string()),
            // Same-file rename: stay in this file under the source name.
            Branch::SameFile(name) => {
                let name = name.to_string();
                if !visited.insert((cur_file.clone(), name.clone())) {
                    return DeclTarget::Cycle;
                }
                cur_sym = name;
                continue;
            }
        };
        match resolve::resolve(
            lang,
            &cur_file,
            module_path(&next_spec),
            SiteKind::Static,
            project,
        ) {
            Resolution::Resolved(next) => {
                // Qualified-path scope guard at the HOP (XH2): a re-export whose
                // source specifier bound `next` by a PREFIX leaving trailing
                // member segments (`pub use crate::n::E::V` → `n.rs` + member `E`)
                // names a DEEP sub-path, not a top-level decl — file-only terminus
                // so the bare-last-segment lookup never binds an unrelated decl.
                if resolve::resolved_leaves_member_suffix(lang, module_path(&next_spec), &next) {
                    return DeclTarget::FileEdge { file: Some(next) };
                }
                if !visited.insert((next.clone(), next_sym.clone())) {
                    return DeclTarget::Cycle;
                }
                cur_file = next;
                cur_sym = next_sym;
            }
            // Unresolvable onward hop: the name IS re-exported (so this file does
            // NOT own it — coexistence was ruled out above), but the origin left
            // the corpus → file-only terminus, NEVER a bare-name Owned lookup
            // (gate-4 BLOCKER #2 `pub use self::X as Y` fix: the old External arm
            // fell through and bound the coincidental same-named trait).
            Resolution::External | Resolution::Ambiguous(_) => {
                return DeclTarget::FileEdge {
                    file: Some(cur_file),
                };
            }
        }
    }
}

/// Records `edge` into `edges` unless it is a from==to self-edge (never a real
/// import relation) or a `(from, to)` duplicate — all `imports` edges share the
/// verb, so the pair identifies the edge. Free fn (not a closure) so the
/// `Ambiguous`-fallback helper can share the same dedup state without a
/// borrow-checker clash on two live closures.
fn push_import_edge(seen: &mut HashSet<(NodeId, NodeId)>, edges: &mut Vec<Edge>, edge: Edge) {
    if edge.from == edge.to {
        return;
    }
    if seen.insert((edge.from.clone(), edge.to.clone())) {
        edges.push(edge);
    }
}

/// Emits the synthetic `code.ImportTarget` node (deduped by id) + one
/// `Ambiguous` file→target edge for an import that has no decidable in-corpus
/// origin — the External/Ambiguous resolution AND the re-export CYCLE case both
/// route here, so an undecidable import is NEVER a guessed `Extracted` edge.
#[allow(clippy::too_many_arguments)]
fn emit_ambiguous(
    artifact: &ArtifactRef,
    scope: &Scope,
    version: Snapshot,
    from_id: &NodeId,
    importer: &camino::Utf8Path,
    lang: Language,
    spec: &str,
    out: &mut CrossFileOutput,
    seen_targets: &mut HashSet<NodeId>,
    seen_edges: &mut HashSet<(NodeId, NodeId)>,
) {
    // Namespace the synthetic id so unrelated undecidable imports never collapse
    // onto ONE Ambiguous node (ambiguity-bookkeeping precision): always by
    // language (same literal specifier in two languages = two targets), and for
    // a RELATIVE specifier (`./x`, `../x`) additionally by the importer's dir —
    // `./x` from two directories names two different files. Package/absolute
    // specifiers stay dir-independent (same package from anywhere = one target).
    let segment = if spec.starts_with('.') {
        let dir = importer
            .parent()
            .map(camino::Utf8Path::as_str)
            .unwrap_or("");
        format!("import:{lang:?}:{dir}:{spec}")
    } else {
        format!("import:{lang:?}:{spec}")
    };
    let target_id = NodeIdBuilder::new(artifact).segment(segment).build();
    if seen_targets.insert(target_id.clone()) {
        out.nodes
            .push(import_target_node(&target_id, scope, spec, version));
    }
    push_import_edge(
        seen_edges,
        &mut out.edges,
        imports_edge(
            from_id,
            &target_id,
            scope,
            version,
            ConfidenceTier::Ambiguous,
        ),
    );
}

/// Corpus-level cross-file `imports` pass (XH2). All paths are REPO-RELATIVE
/// (`linkages[*].file_path`, `file_ids` keys, `decls` keys, resolver output) so
/// the caller normalizes walked paths once and the engine stays free of any
/// repo-root plumbing.
///
/// * `file_ids` — repo-relative path → its per-file holder node id.
/// * `decls` — (repo-relative path, decl name) → decl node id.
/// * `ambiguous_decls` — `(path, name)` keys with 2+ top-level decls; folded
///   into the [`resolve_decl_target`] chokepoint as ONE candidate source so a
///   resolved origin in this set fails uniqueness (no name→decl bind), the
///   file→file edge unaffected (never-guess).
///
/// For each import: resolve the source module; on `Resolved`, bind each symbol
/// through the [`resolve_decl_target`] chokepoint — a `Unique` outcome emits an
/// `Extracted` file→file edge AND a name→decl edge, a `FileEdge` outcome emits
/// ONLY the file→file edge (never-guess across a split/ambiguity); on `External`/
/// `Ambiguous`, OR when a chased symbol hits a re-export CYCLE, emit one deduped
/// synthetic `code.ImportTarget` node + an `Ambiguous` edge (never a mid-cycle
/// or self-edge guess). Edges are deduped by `(from, to)` (all share the
/// `imports` verb), so the same target reached twice (e.g. an explicit import
/// plus a glob) collapses to one edge.
pub fn link_imports(
    artifact: &ArtifactRef,
    version: Snapshot,
    project: &Project,
    linkages: &[FileLinkage],
    file_ids: &HashMap<camino::Utf8PathBuf, NodeId>,
    decls: &HashMap<(camino::Utf8PathBuf, String), NodeId>,
    ambiguous_decls: &HashSet<(camino::Utf8PathBuf, String)>,
) -> CrossFileOutput {
    let scope = Scope::Artifact(artifact.clone());
    let mut out = CrossFileOutput::default();
    let mut seen_targets: HashSet<NodeId> = HashSet::new();
    let mut seen_edges: HashSet<(NodeId, NodeId)> = HashSet::new();

    let by_path: HashMap<&camino::Utf8Path, &FileLinkage> = linkages
        .iter()
        .map(|l| (l.file_path.as_path(), l))
        .collect();

    for linkage in linkages {
        let Some(lang) = resolve_language(linkage.lang) else {
            continue;
        };
        let Some(from_id) = file_ids.get(&linkage.file_path) else {
            continue;
        };
        for imp in linkage.imports.iter().flat_map(module_imports) {
            let imp = imp.as_ref();
            let res = resolve::resolve(
                lang,
                &linkage.file_path,
                module_path(&imp.source_specifier),
                SiteKind::Static,
                project,
            );
            match res {
                Resolution::Resolved(target) => {
                    // Qualified-path scope guard (XH2): if the specifier bound the
                    // file by a PREFIX and its trailing segments name in-file
                    // members (`use crate::m::E::V` → `m.rs` + member `E`), the
                    // imported item is a DEEP sub-path, not a top-level decl — so
                    // emit the file→file edge only, never a bare-last-segment decl
                    // bind to an unrelated same-named top-level decl.
                    let leaves_member_suffix = resolve::resolved_leaves_member_suffix(
                        lang,
                        module_path(&imp.source_specifier),
                        &target,
                    );
                    // A symbol whose re-export chase hits a cycle has no
                    // decidable origin — fall to the Ambiguous fallback for the
                    // whole import rather than a mid-cycle guess.
                    let mut cyclic = false;
                    for symbol in import_symbols(imp) {
                        // The FILE→FILE edge target (always emitted when the
                        // terminus is in-corpus) and, on `Unique`, the decl edge —
                        // decl SUPPRESSED under a member-suffix import specifier
                        // (the T3 guard on the ORIGINAL specifier the chokepoint
                        // cannot see; it only knows the resolved start file).
                        let (file_edge, decl_edge) = match resolve_decl_target(
                            &target,
                            &symbol,
                            &by_path,
                            decls,
                            ambiguous_decls,
                            lang,
                            project,
                        ) {
                            DeclTarget::Unique { file, decl } => {
                                (Some(file), (!leaves_member_suffix).then_some(decl))
                            }
                            DeclTarget::FileEdge { file } => (file, None),
                            DeclTarget::Cycle => {
                                cyclic = true;
                                (None, None)
                            }
                        };
                        if let Some(f) = &file_edge
                            && let Some(to_file) = file_ids.get(f)
                        {
                            push_import_edge(
                                &mut seen_edges,
                                &mut out.edges,
                                imports_edge(
                                    from_id,
                                    to_file,
                                    &scope,
                                    version,
                                    ConfidenceTier::Extracted,
                                ),
                            );
                        }
                        if let Some(decl_id) = &decl_edge {
                            push_import_edge(
                                &mut seen_edges,
                                &mut out.edges,
                                imports_edge(
                                    from_id,
                                    decl_id,
                                    &scope,
                                    version,
                                    ConfidenceTier::Extracted,
                                ),
                            );
                        }
                    }
                    if cyclic {
                        emit_ambiguous(
                            artifact,
                            &scope,
                            version,
                            from_id,
                            &linkage.file_path,
                            lang,
                            &imp.source_specifier,
                            &mut out,
                            &mut seen_targets,
                            &mut seen_edges,
                        );
                    }
                }
                Resolution::External | Resolution::Ambiguous(_) => emit_ambiguous(
                    artifact,
                    &scope,
                    version,
                    from_id,
                    &linkage.file_path,
                    lang,
                    &imp.source_specifier,
                    &mut out,
                    &mut seen_targets,
                    &mut seen_edges,
                ),
            }
        }
    }
    out
}

// ===========================================================================
// XH3 — corpus-level decl→decl `references` edge pass.
//
// Runs alongside [`link_imports`] on the SAME single-writer seam, over bage's
// scope/occurrence surface (§8d). For every value-identifier OCCURRENCE bage
// resolved to `ImportedName` (a definite local import, NEVER a glob member,
// shadowed local, or poisoned name — bage's never-guess contract), this pass
// binds the use to the IMPORTED symbol's ORIGIN decl through the SAME XH1
// resolver + the SINGLE [`resolve_decl_target`] chokepoint (member-suffix guard,
// split/ambiguity degrade) the imports pass uses, and emits a decl→decl
// `references` edge from the enclosing decl. `LocalBinding`/`Undecidable`
// occurrences emit NOTHING (the shadowing +
// never-guess guarantees hold at the edge layer). A whole-module import name
// (XB1 `self` leaf) is a file-edge class, not a decl reference — emitted only by
// the imports pass. Inherits the AF11 known gap (bage `ImportFact` carries no
// SiteKind, so a #[cfg]/dynamic import's USE, if one existed, would resolve
// `Static`).
//
// UPSTREAM SCOPE-BINDING (bage v0.8.3). Three axes of §8d over-resolution are
// killed in bage BEFORE occurrences reach here (each probe-verified v0.8.3):
//   1. Path/import-decl purity (v0.8.1): path-position / import-decl / export-from
//      / extern-crate identifiers are dropped from `occurrences`, so a qualified
//      path head (`crate::internal::helper()` beside an unused `use crate::alt::
//      helper`) and a body-local `use`/`from … import` statement's OWN path
//      identifier never reach this pass (`qualified_path_collision_*`,
//      `fn_body_use_*`).
//   2. Fn-body import SCOPE-BINDING (v0.8.2): an import DECLARED in a function
//      body binds its local names to that fn's scope ONLY (Rust module/block
//      boundaries; Python `from m import x` dotted heads). So in
//      `def g(): from m import helper; helper()` beside `def h(): helper()`,
//      g's `helper` resolves `ImportedName` (edge g→origin) while h's bare
//      `helper` falls to `Undecidable` (NO edge from h). The wave-1 flattening
//      fabrication (a sibling fn inheriting a scoped import) is fixed upstream;
//      locked BOTH-DIRECTION by `flattening_py_sibling_fn_*` / `flattening_rust_
//      twin_*` (positive g-edge AND forbidden h-edge).
//   3. Definition-name purity (v0.8.3): a DECLARATION's OWN name identifier is
//      dropped from `occurrences` — a definition site is never a use. Kills the
//      Rust associated-item class (`use crate::origin::helper` beside
//      `impl S { pub fn helper() {} }`, zero body uses → the assoc-fn decl-name
//      no longer mis-resolves `ImportedName`); locked FIXED-upstream by
//      `assoc_item_decl_name_emits_no_reference` (regression tripwire — a bage
//      downgrade re-fabricates and fails). ALSO closes the Python PEP-695
//      type-param class: `class C[T]` / `def f[T]` beside `from mod import T`
//      now scope-bind `T` (both forms probe-verified 0 edges v0.8.3) — the class
//      the gate-2 round listed LIVE is NO LONGER a residual (Python has NONE).
//
// TWO ORTHOGONAL never-guess axes, DO NOT conflate:
//   (A) SOURCE-occurrence legitimacy — is this `ImportedName` occurrence a
//       genuine cross-file use, or a bage §8d.1 mis-tag of a LOCAL name? Guarded
//       by the file-global `decls.contains_key` check below.
//   (B) TARGET-decl uniqueness — given a genuine import, does it bind EXACTLY
//       ONE in-corpus origin decl? Decided by the SINGLE [`resolve_decl_target`]
//       chokepoint (own-decl/re-export/alias candidates gathered together).
//
// TARGET UNIFICATION (falsifier gate-4 TERMINAL). Every wrong-TARGET class the
// earlier rounds leaked — same-file `ambiguous_decls`, cross-file export-index
// split, facade own-decl-vs-re-export hybrid, `self::X as Y` / `export {x as y}`
// alias arms — arose because the ambiguity checks lived on DIFFERENT sides of the
// seam and each new layer slipped past the others. `resolve_decl_target` gathers
// ALL candidates in ONE walk and mints a decl edge ONLY on proven uniqueness
// (its `Unique` return); everything else degrades to a file-edge (never-guess).
// The `ambiguous_decls` set is now just ONE candidate source folded into the
// chokepoint, not a separate caller-side check. Locked by the gate-4 corpora:
// `split_origin_reexport_*`, `facade_owndecl_vs_reexport_*` (Rust+TS),
// `self_alias_reexport_*`, `sourceless_alias_export_*`, plus the same-file
// `ambiguous_multi_decl_target_*`.
//
// AXIS-B SCOPE (gate-5, truthful — NOT a universal structural proof). The
// candidate universe is `decls`/`ambiguous_decls` (the top-level decl index) PLUS
// bage-EMITTED re-export/glob rows (§8c). Uniqueness is proven over THAT universe,
// so completeness rides on bage's fact coverage — the gate-4 "CLOSED structurally"
// framing was refuted by gate-5 shapes bage v0.8.3 dropped. bage v0.8.4 (BF4)
// closes them by EMITTING the missing rows — restricted-vis `pub(crate) use`
// (gate-5 P5), brace-group flatten (S2), bare-module / `{self}` / `pub extern
// crate` — all now flow through `reexport_branches`; glob rows (`name = "*"`) are
// gathered as anonymous uniqueness-poison (S3 Rust cross-namespace, S4 TS
// `export * as ns`). Locked by `facade_owndecl_vs_{pubcrate,bracegroup,glob}_
// reexport_rust_*` (real-pipeline) + the `xfile_tests` shape units. REMAINING
// candidate-source gaps (never-guess or routed, not closed here): bage emits ZERO
// Python export rows, so a Python import-rebind facade (`def X` then `from a
// import X`) is still a wrong-target risk (AF, DEFERRED.md); a top-level re-export
// redirecting a MEMBER-suffix import (`use crate::m::E::V` → chased terminus) keeps
// a wrong-target FILE edge (gate-5 MAJOR, DEFERRED.md); nested-module scope-less
// export rows (`mod hidden { pub use … }`) are file-wide (NIT, non-compiling
// consumer only); MACRO-EXPANDED exports — a `pub use`/`pub` item generated by a
// `macro_rules!` body or a proc-macro (`macro_rules! rex { () => { pub use
// crate::a::X; }; } rex!();`) — are INVISIBLE to tree-sitter (bage v0.8.4
// `rust_exports` queries `(use_declaration)`, facts.rs:455; a macro body is an
// opaque `token_tree`), so the chokepoint sees `owns=true, branches=[],
// has_glob=false` → false-`Unique` and mints a WRONG-TARGET decl edge to the
// facade's OWN like-named decl (same candidate-source-hole family as the Python
// zero-rows gap; WRONG direction, not conservative — gate-5 XH3-seal MAJOR,
// DEFERRED.md AF15). Locked by `macro_expanded_reexport_binds_own_decl_gap`
// (known-gap lock — deliberate-flip on the bage-side export-axis fix).
//
// SAME-FILE-DECL GUARD SCOPE (axis A, truthful). The `decls.contains_key` guard
// below covers ONLY the TOP-LEVEL same-file-decl collision subset: a use whose
// name ALSO names a TOP-LEVEL decl in this file (e.g. `import { E }` beside a
// top-level `enum E`), a §8d.1 bage mis-tag. VERIFIED FIRING:
// `guard_fires_on_toplevel_same_name_decl_collision` (top-level TS enum). It is
// DEFENSE-IN-DEPTH, not a general §8d.1 fix.
//
// §8d.1 KNOWN-GAP FABRICATIONS (axis A; AF15; ts golden `references.known_gaps`).
// SCOPE OF CLAIM: this list enumerates the PROBED false-`ImportedName` classes on
// bage v0.8.3, NOT a proof of exhaustive coverage — a §8d.1 mis-tag outside the
// probed corpora is possible and would be conservative or fabricating per bage's
// tag, orthogonal to the target chokepoint. PROBED residuals (each verified 1
// fabricated edge v0.8.3, all TypeScript, none colliding with a top-level decl so
// axis-A guard structurally cannot fire): nested TS `enum` (in a fn/method body);
// TS `namespace`/`internal_module` (SpanOnly — never in the top-level `decls`
// index); TS `using` decl (5.2). PROBED-CLOSED: Rust assoc-item decl-name and
// Python PEP-695 type-params (`class C[T]`/`def f[T]`) both 0 edges v0.8.3 (bage
// definition-name purity, axis 3); Go probed non-fabricating (generic params in
// TYPE position; dot-import stays `Undecidable`, glob-member class). Real fix =
// bage-side scope binding of the probed TS constructs (we own bage).
//
// TARGET AMBIGUITY (axis B, all via the chokepoint, never-guess). A resolved
// import may fail target-uniqueness in several shapes, each → file-edge only:
//   * SAME-FILE multi-decl: origin `(file, name)` maps to 2+ TOP-LEVEL decls in
//     ONE file (`pub trait X` + `pub const X`) → `ambiguous_decls` key, folded
//     into the chokepoint (`ambiguous_multi_decl_target_*`).
//   * CROSS-FILE split origin: a facade re-exports the SAME name from 2+ DISTINCT
//     providers (`pub use crate::a::X; pub use crate::b::X`)
//     (`split_origin_reexport_*`).
//   * FACADE own-decl-vs-re-export: a facade OWNS `X` AND re-exports `X`
//     (`pub use crate::a::X` beside `pub const X`; `pub(crate) use crate::a::X`
//     beside `pub trait X` — gate-5 P5; brace-group `pub use crate::{a::X}` — S2;
//     `pub use self::X as Y` beside `pub trait Y`; TS `export { make as build }`
//     beside `type build`) — the hybrid seam the earlier per-layer checks each
//     missed (`facade_owndecl_vs_reexport_*`, `facade_owndecl_vs_{pubcrate,
//     bracegroup}_reexport_rust_*`, `self_alias_reexport_*`,
//     `sourceless_alias_export_*`).
//   * GLOB uniqueness-poison: a wildcard re-export row (`pub use crate::a::*`,
//     `export * from`, `export * as ns`; bage `glob = true`, `name = "*"`) has
//     UNKNOWN members, so beside ANY named candidate (own decl / branch) it defeats
//     uniqueness — the anonymous extra source (gate-5 S3/S4,
//     `facade_owndecl_vs_glob_reexport_rust_*` + `glob_reexport_poisons_own_decl`).
// The imports pass keeps the file→file edge; the reference pass emits nothing.
//
// OVER-SUPPRESSION MISS CLASSES (axis A, conservative — MISS, never fabricate;
// probe-verified v0.8.3). A legit scoped-import reference edge is SILENTLY LOST
// because the axis-A guard machinery is coarser than bage's per-occurrence scope:
//   * FILE-GLOBAL GUARD: the `decls.contains_key` guard fires for EVERY use of a
//     name that also names a top-level decl — including a fn-scoped re-import
//     (`def helper` top-level + `def g(): from origin import helper; helper()`),
//     dropping g's real edge (locked by
//     `over_suppression_global_guard_drops_scoped_reimport`).
//   * `local_import_index` SCOPE-BLINDNESS: the index is file-level, so two
//     sibling fns each with `from a import x` collapse `x` to
//     `LocalImport::Ambiguous` and BOTH lose their (identical-provider) edge.
//   * @overload / multi-def TARGET: an origin with 2+ top-level defs of the same
//     name (`@overload def pick` ×N) is in `ambiguous_decls`, so a legit importer
//     use of `pick` is suppressed (correct FROM, undecidable which decl node).
// Real fix = carry bage occurrence scope through so a scoped import beats the
// file-global guard/index, and treat identical duplicate providers as one Member;
// bage-side scope-id exposure + hylla plumbing (routed known-gap, not corpus).
//
// COARSE-FROM CLASS (containment-true, never false — the FROM decl is COARSER
// than the innermost carrier, but always a real enclosing decl). Two PROBED
// members, both from a decl kind absent from `decl_spans`:
//   * TS `method_definition` is not a `CandidateAndSpan` kind, so a use inside a
//     TS method attributes its FROM to the enclosing CLASS node (the innermost
//     span present), not the method
//     (`ts_method_use_coarse_from_attributed_to_class`).
//   * Python `decorated_definition` is `Transparent` (span omitted), so a use
//     inside a decorated method attributes its FROM to the enclosing CLASS, not
//     the method (`py_decorator_use_coarse_from_attributed_to_class`).
// Real fix = add the child method/decorated span to `decl_spans` (finer FROM
// granularity); the coarse attribution is a MISS on precision, never a false edge.
// ===========================================================================

/// Provenance stamp for corpus-level decl→decl `references` edges (XH3). Distinct
/// from [`IMPORTS_PROVENANCE`] so a query can separate body-level symbol USES
/// from file-level `imports` — a stale-provenance mix would conflate the two
/// relation classes.
const REFERENCES_PROVENANCE: &str = "hylla-ingest.xfile_references@0.1.0";

/// Builds one decl→decl `references` edge — ALWAYS `Extracted`: emitted ONLY
/// when bage vouched the occurrence `ImportedName` AND the resolver bound a
/// concrete in-corpus ORIGIN decl. An undecidable use emits NOTHING (there is no
/// `Ambiguous` reference placeholder — unlike `imports`, a body use with no
/// decidable origin is simply not a reference edge). `references` rides the open
/// `depends_on` verb slot (§2.10) like `imports`/`renamed-to`.
fn references_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("references".into()),
        scope: scope.clone(),
        algo_provenance: REFERENCES_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

/// What a local name in a file's import set refers to, for the reference pass.
/// Only [`LocalImport::Member`] can ground a decl→decl reference.
#[derive(Debug)]
enum LocalImport {
    /// A specific imported symbol: `(source module specifier, SOURCE symbol
    /// name)`. A body use of the local name references this symbol's origin decl.
    Member(String, String),
    /// A whole-module / bare-module import (`import x`, `from . import m`, Go
    /// `import "x/y"`): the local name binds a MODULE, so a use is a file-edge
    /// class (XB1 `self` leaf), never a decl reference — emit nothing.
    Module,
    /// The local name is provided by TWO+ imports (genuine ambiguity): never
    /// guess which origin — emit nothing.
    Ambiguous,
}

/// Final `/`-`.`-`::`-segment of an import local name (`a::b::C` → `C`),
/// mirroring bage's own `last_segment` so the key matches the bare identifier
/// text bage tags `ImportedName`. A glob/`*` sentinel yields `None`.
fn local_leaf(s: &str) -> Option<&str> {
    let seg = s.rsplit(['/', '.', ':']).next().unwrap_or(s);
    if seg.is_empty() || seg == "*" || seg.ends_with('*') {
        None
    } else {
        Some(seg)
    }
}

/// Builds `local name → LocalImport` for one file's imports, matching bage's
/// `imported_local_names` derivation so every key is a name bage could tag
/// `ImportedName`. Glob imports contribute nothing (members unknown → bage keeps
/// such uses `Undecidable`); a name provided by two imports collapses to
/// [`LocalImport::Ambiguous`] (never-guess).
fn local_import_index(imports: &[ImportFact]) -> HashMap<String, LocalImport> {
    use std::collections::hash_map::Entry;
    let mut idx: HashMap<String, LocalImport> = HashMap::new();
    let put = |idx: &mut HashMap<String, LocalImport>, key: &str, li: LocalImport| {
        match idx.entry(key.to_string()) {
            Entry::Vacant(v) => {
                v.insert(li);
            }
            // A second provider of the same local name = genuine ambiguity.
            Entry::Occupied(mut o) => {
                o.insert(LocalImport::Ambiguous);
            }
        }
    };
    for imp in imports {
        if imp.glob {
            continue;
        }
        if imp.items.is_empty() {
            // Bare module/side-effect import: binds the module's leaf name.
            if let Some(leaf) = local_leaf(&imp.source_specifier) {
                put(&mut idx, leaf, LocalImport::Module);
            }
            continue;
        }
        let whole = is_whole_module_import(imp);
        for it in &imp.items {
            let local = it.alias.as_deref().unwrap_or(&it.name);
            let Some(leaf) = local_leaf(local) else {
                continue;
            };
            let li = if whole {
                LocalImport::Module
            } else {
                LocalImport::Member(imp.source_specifier.clone(), it.name.clone())
            };
            put(&mut idx, leaf, li);
        }
    }
    idx
}

/// Innermost decl node id (by byte range) whose span encloses `[start, end)` in
/// `spans` (a file's `(start, end, id)` decl list) — the reference's FROM decl.
/// `None` = the use sits at module top level (no enclosing decl); references are
/// decl→decl, so such a use emits nothing. Innermost = greatest `start`, tie
/// broken to smaller `end` — a pure byte-range fact, never source order (mirrors
/// [`innermost_enclosing_block`]).
fn enclosing_decl(spans: &[(u64, u64, NodeId)], start: u64, end: u64) -> Option<&NodeId> {
    let mut best: Option<&(u64, u64, NodeId)> = None;
    for cand in spans {
        if cand.0 <= start && end <= cand.1 {
            best = match best {
                None => Some(cand),
                Some(b) => {
                    if cand.0 > b.0 || (cand.0 == b.0 && cand.1 < b.1) {
                        Some(cand)
                    } else {
                        Some(b)
                    }
                }
            };
        }
    }
    best.map(|(_, _, id)| id)
}

/// The decl→decl `references` edges the reference pass contributes (no synthetic
/// nodes — an undecidable use emits nothing, so there is no `ImportTarget`
/// fallback here).
#[derive(Debug, Default)]
pub struct ReferenceOutput {
    /// `Extracted` decl→decl `references` edges (deduped by `(from, to)`).
    pub edges: Vec<Edge>,
}

/// Corpus-level cross-file `references` pass (XH3). All paths REPO-RELATIVE
/// (matching [`link_imports`]).
///
/// * `scopes_by_file` — repo-relative path → its bage [`ScopeTree`].
/// * `decls` — (repo-relative path, decl name) → decl node id (the SAME
///   top-level import-origin index the imports pass keys; the reference target).
/// * `decl_spans` — repo-relative path → every tier-1 decl's `(start, end, id)`;
///   used to find the FROM decl ENCLOSING an occurrence (a method/nested fn, so
///   this is a SUPERSET of `decls`, not restricted to top level).
///
/// * `ambiguous_decls` — `(path, name)` keys that map to 2+ TOP-LEVEL decls
///   (distinct-namespace Rust `trait X`+`const X`, etc.); folded into the
///   [`resolve_decl_target`] chokepoint as ONE candidate source (a resolved
///   origin in this set fails uniqueness → no decl edge, never-guess).
///
/// For each `ImportedName` occurrence: map its local name to the import that
/// provides it; a [`LocalImport::Member`] resolves the source module then binds
/// the ORIGIN decl ONLY through the [`resolve_decl_target`] chokepoint (which
/// gathers own-decl + re-export + alias candidates and returns `Unique` only on
/// proven uniqueness) — when that is `Unique` AND the use is inside a decl, emits
/// a `references` edge. `Module`/`Ambiguous` local
/// names, a use with no enclosing decl, a chokepoint `FileEdge` (member-suffix
/// `*`, split/ambiguous target), a `Cycle`, or a name that is ALSO a same-file
/// TOP-LEVEL decl (§8d.1 false-`ImportedName` guard — top-level subset ONLY, see
/// the module header for the PROBED known-gap classes) all emit NOTHING. Edges
/// deduped by `(from, to)`.
///
/// RECURSIVE self-reference (a body use whose re-export chase settles back on
/// the SAME enclosing decl — e.g. `helper2` uses `fh`, a re-export alias OF
/// `helper2`) is dropped by [`push_import_edge`]'s `from==to` guard. This is
/// INTENDED, not a missed edge: a self-loop carries no cross-file information —
/// the whole point of the pass is to surface which OTHER decl a body depends on.
/// Locked by `tests/xfile_references.rs::self_reference_via_reexport_is_dropped`.
#[allow(clippy::too_many_arguments)]
pub fn link_references(
    artifact: &ArtifactRef,
    version: Snapshot,
    project: &Project,
    linkages: &[FileLinkage],
    scopes_by_file: &HashMap<camino::Utf8PathBuf, bage::inspect::ScopeTree>,
    decls: &HashMap<(camino::Utf8PathBuf, String), NodeId>,
    decl_spans: &HashMap<camino::Utf8PathBuf, Vec<(u64, u64, NodeId)>>,
    ambiguous_decls: &HashSet<(camino::Utf8PathBuf, String)>,
) -> ReferenceOutput {
    let scope = Scope::Artifact(artifact.clone());
    let mut out = ReferenceOutput::default();
    let mut seen_edges: HashSet<(NodeId, NodeId)> = HashSet::new();

    let by_path: HashMap<&camino::Utf8Path, &FileLinkage> = linkages
        .iter()
        .map(|l| (l.file_path.as_path(), l))
        .collect();

    for linkage in linkages {
        let Some(lang) = resolve_language(linkage.lang) else {
            continue;
        };
        let Some(scopes) = scopes_by_file.get(&linkage.file_path) else {
            continue;
        };
        let idx = local_import_index(&linkage.imports);
        if idx.is_empty() {
            continue;
        }
        let spans = decl_spans.get(&linkage.file_path);

        for occ in &scopes.occurrences {
            // Only DEFINITE imported names reference cross-file. `LocalBinding`
            // (shadowing) and `Undecidable` (glob member, unknown global,
            // poisoned) emit nothing — the never-guess guarantee at the edge.
            if occ.resolution != bage::inspect::Resolution::ImportedName {
                continue;
            }
            let Some(LocalImport::Member(spec, source_name)) = idx.get(&occ.name) else {
                // No mapping (defensive), or a Module/Ambiguous local name.
                continue;
            };
            // §8d.1 guard (DEFENSE-IN-DEPTH, TOP-LEVEL SUBSET ONLY): a name that
            // is ALSO a TOP-LEVEL decl in THIS file is a bage mis-tag (e.g.
            // `import { E }` beside a top-level `enum E`) — local-decl AND import
            // = genuinely ambiguous → no edge. VERIFIED FIRING: top-level TS
            // enum collision (`guard_fires_on_toplevel_same_name_decl_collision`).
            // This covers ONLY the top-level-collision subset — the residual TS
            // classes (nested enum, `namespace`/`internal_module` SpanOnly, TS
            // `using`) do NOT collide with a top-level decl, so the guard
            // STRUCTURALLY cannot fire and they remain LIVE §8d.1 fabrications
            // (AF15; ts golden known_gaps; Python PEP-695 CLOSED in bage v0.8.3).
            // WARNING — over-suppression: this file-global guard ALSO drops a
            // LEGIT fn-scoped re-import whose name matches a top-level decl (see
            // the module header OVER-SUPPRESSION block +
            // `over_suppression_global_guard_drops_scoped_reimport`). Real fix is
            // bage-side scope binding — this is not a general §8d.1 close.
            if decls.contains_key(&(linkage.file_path.clone(), occ.name.clone())) {
                continue;
            }
            match resolve::resolve(
                lang,
                &linkage.file_path,
                module_path(spec),
                SiteKind::Static,
                project,
            ) {
                Resolution::Resolved(target) => {
                    // Qualified-path member-suffix guard (same as the imports
                    // pass): a specifier that bound `target` by a PREFIX leaves
                    // member segments → a deep sub-path, never a top-level decl.
                    if resolve::resolved_leaves_member_suffix(lang, module_path(spec), &target) {
                        continue;
                    }
                    // ONE chokepoint (gate-4): a decl edge is emitted ONLY when
                    // `resolve_decl_target` PROVED a unique origin. `FileEdge`
                    // (split/ambiguous/`*`/external) and `Cycle` emit no reference
                    // edge (the imports pass keeps any file→file edge).
                    let DeclTarget::Unique { decl, .. } = resolve_decl_target(
                        &target,
                        source_name,
                        &by_path,
                        decls,
                        ambiguous_decls,
                        lang,
                        project,
                    ) else {
                        continue;
                    };
                    let Some(spans) = spans else {
                        continue;
                    };
                    let Some(from_decl) =
                        enclosing_decl(spans, occ.start_byte as u64, occ.end_byte as u64)
                    else {
                        continue;
                    };
                    push_import_edge(
                        &mut seen_edges,
                        &mut out.edges,
                        references_edge(from_decl, &decl, &scope, version),
                    );
                }
                // No in-corpus origin decl to reference.
                Resolution::External | Resolution::Ambiguous(_) => continue,
            }
        }
    }
    out
}

#[cfg(test)]
mod xfile_tests {
    use std::collections::{BTreeSet, HashMap, HashSet};

    use bage::facts::ExportVisibility;
    use bage::inspect::{ExportFact, ExportKind, ImportFact, ImportedItem};
    use bage::parser::Lang;
    use camino::Utf8PathBuf;
    use hylla_model::{ArtifactRef, ConfidenceTier, Edge, NodeId, Snapshot};

    use super::{FileLinkage, file_node_id, link_imports};
    use crate::resolve::Project;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/xf", "main").unwrap()
    }

    fn imp(spec: &str, item: &str, re_export: bool) -> ImportFact {
        ImportFact {
            source_specifier: spec.to_string(),
            items: vec![ImportedItem {
                name: item.to_string(),
                alias: None,
            }],
            glob: false,
            re_export,
        }
    }

    fn reexport(name: &str, from: &str) -> ExportFact {
        ExportFact {
            name: name.to_string(),
            kind: ExportKind::Reexport,
            re_exported_from: Some(from.to_string()),
            alias: None,
            glob: false,
            visibility: ExportVisibility::Public,
        }
    }

    fn owned(name: &str) -> ExportFact {
        ExportFact {
            name: name.to_string(),
            kind: ExportKind::Function,
            re_exported_from: None,
            alias: None,
            glob: false,
            visibility: ExportVisibility::Public,
        }
    }

    /// An ALIASED re-export (`pub use crate::<from>::<name> as <alias>`): matched
    /// at the import site by `alias`, chased onward under the source `name`.
    fn reexport_as(name: &str, alias: &str, from: &str) -> ExportFact {
        ExportFact {
            name: name.to_string(),
            kind: ExportKind::Reexport,
            re_exported_from: Some(from.to_string()),
            alias: Some(alias.to_string()),
            glob: false,
            visibility: ExportVisibility::Public,
        }
    }

    /// A RESTRICTED-visibility re-export (`pub(crate)/pub(super) use crate::<from>
    /// ::<name>`): bage v0.8.4 EMITS these (kind `Reexport`, `visibility =
    /// Restricted`) so a bounded re-export coexisting with a same-name own decl is
    /// detectable. Visibility is coexistence-agnostic in the chokepoint — a
    /// restricted branch counts exactly like a public one (gate-5 P5).
    fn restricted_reexport(name: &str, from: &str) -> ExportFact {
        ExportFact {
            name: name.to_string(),
            kind: ExportKind::Reexport,
            re_exported_from: Some(from.to_string()),
            alias: None,
            glob: false,
            visibility: ExportVisibility::Restricted,
        }
    }

    /// A GLOB (wildcard) re-export (`pub use crate::<from>::*`, `export * from`):
    /// bage row `name = "*"`, `glob = true`. Members are UNKNOWN, so a glob row
    /// beside any own decl / explicit branch = uniqueness-poison (gate-5 S3/S4).
    fn glob_reexport(from: &str) -> ExportFact {
        ExportFact {
            name: "*".to_string(),
            kind: ExportKind::Reexport,
            re_exported_from: Some(from.to_string()),
            alias: None,
            glob: true,
            visibility: ExportVisibility::Public,
        }
    }

    /// XH2 T2 unit: `is_whole_module_import` fires ONLY on bage's module-as-item
    /// shape (Python `import X [as Y]` / Go `import y "x"`: the sole item's SOURCE
    /// name equals the module specifier), never on a genuine member import
    /// (`from m import s`, item ≠ module) nor on a glob.
    #[test]
    fn whole_module_import_detects_module_as_item_only() {
        // `import helper as h` → item name == specifier == module.
        let module_alias = ImportFact {
            source_specifier: "helper".into(),
            items: vec![ImportedItem {
                name: "helper".into(),
                alias: Some("h".into()),
            }],
            glob: false,
            re_export: false,
        };
        assert!(super::is_whole_module_import(&module_alias));
        // Genuine member import: item ≠ module → binds the member, not the module.
        let member = ImportFact {
            source_specifier: "m".into(),
            items: vec![ImportedItem {
                name: "s".into(),
                alias: None,
            }],
            glob: false,
            re_export: false,
        };
        assert!(!super::is_whole_module_import(&member));
        // A glob is a wildcard bind, handled as "*" upstream — never this shape.
        let globby = ImportFact {
            source_specifier: "m".into(),
            items: vec![ImportedItem {
                name: "m".into(),
                alias: None,
            }],
            glob: true,
            re_export: false,
        };
        assert!(!super::is_whole_module_import(&globby));
    }

    /// N1 falsifier probe shape: a `pub use` re-export CYCLE (`a` re-exports `x`
    /// from `b`, `b` re-exports `x` from `a`) plus a third file `c` importing
    /// through it. The cycle has NO decidable origin, so every import that chases
    /// it falls to a synthetic `code.ImportTarget` at `Ambiguous` tier — ZERO
    /// `Extracted` edges, and never a from==to self-edge or a mid-cycle guess.
    #[test]
    fn reexport_cycle_falls_to_ambiguous_never_extracted() {
        let art = artifact();
        let files: BTreeSet<Utf8PathBuf> = ["a.rs", "b.rs", "c.rs"]
            .iter()
            .map(Utf8PathBuf::from)
            .collect();
        let project = Project::new(files);
        let linkages = vec![
            FileLinkage {
                file_path: Utf8PathBuf::from("a.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::b", "x", true)],
                exports: vec![reexport("x", "crate::b")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("b.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::a", "x", true)],
                exports: vec![reexport("x", "crate::a")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("c.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::a", "x", false)],
                exports: vec![],
            },
        ];
        let mut file_ids = HashMap::new();
        for f in ["a.rs", "b.rs", "c.rs"] {
            file_ids.insert(Utf8PathBuf::from(f), file_node_id(&art, f));
        }
        let decls = HashMap::new();

        let out = link_imports(
            &art,
            Snapshot::new(1),
            &project,
            &linkages,
            &file_ids,
            &decls,
            &HashSet::new(),
        );

        // No fabricated resolved edge for the cycle.
        assert!(
            out.edges
                .iter()
                .all(|e| e.confidence_tier == ConfidenceTier::Ambiguous),
            "cycle imports must be Ambiguous, not Extracted: {:?}",
            out.edges
        );
        // No from==to self-edge anywhere.
        assert!(
            out.edges.iter().all(|e| e.from != e.to),
            "no self-edge may be emitted for a cycle: {:?}",
            out.edges
        );
        // c.rs's import through the cycle lands on a synthetic ImportTarget.
        let c_id = file_node_id(&art, "c.rs");
        assert!(
            out.edges
                .iter()
                .any(|e| e.from == c_id && e.confidence_tier == ConfidenceTier::Ambiguous),
            "c.rs import through the cycle must fall to an Ambiguous ImportTarget"
        );
    }

    /// N2 falsifier probe shape: an aliased re-export chain. `mid.rs` does
    /// `pub use crate::origin::real as shiny`; `app.rs` imports `crate::mid::shiny`.
    /// The chase must TRANSLATE `shiny`→`real` at the aliased hop and bind the
    /// TRUE origin decl `origin.rs::real`, never a same-named `decoy.rs::shiny`.
    #[test]
    fn aliased_reexport_binds_true_origin_not_same_named_decoy() {
        let art = artifact();
        let files: BTreeSet<Utf8PathBuf> = ["app.rs", "mid.rs", "origin.rs", "decoy.rs"]
            .iter()
            .map(Utf8PathBuf::from)
            .collect();
        let project = Project::new(files);
        let linkages = vec![
            FileLinkage {
                file_path: Utf8PathBuf::from("app.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::mid", "shiny", false)],
                exports: vec![],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("mid.rs"),
                lang: Lang::Rust,
                imports: vec![],
                exports: vec![reexport_as("real", "shiny", "crate::origin")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("origin.rs"),
                lang: Lang::Rust,
                imports: vec![],
                exports: vec![owned("real")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("decoy.rs"),
                lang: Lang::Rust,
                imports: vec![],
                exports: vec![owned("shiny")],
            },
        ];
        let mut file_ids = HashMap::new();
        for f in ["app.rs", "mid.rs", "origin.rs", "decoy.rs"] {
            file_ids.insert(Utf8PathBuf::from(f), file_node_id(&art, f));
        }
        let mut decls = HashMap::new();
        let real_decl = super::ids::build_id(&art, &["origin.rs".to_string(), "real".to_string()]);
        let decoy_decl = super::ids::build_id(&art, &["decoy.rs".to_string(), "shiny".to_string()]);
        decls.insert(
            (Utf8PathBuf::from("origin.rs"), "real".to_string()),
            real_decl.clone(),
        );
        decls.insert(
            (Utf8PathBuf::from("decoy.rs"), "shiny".to_string()),
            decoy_decl.clone(),
        );

        let out = link_imports(
            &art,
            Snapshot::new(1),
            &project,
            &linkages,
            &file_ids,
            &decls,
            &HashSet::new(),
        );
        let app_id = file_node_id(&art, "app.rs");
        let origin_id = file_node_id(&art, "origin.rs");

        assert!(
            out.edges
                .iter()
                .any(|e| e.from == app_id && e.to == origin_id),
            "app must bind the alias-translated origin file origin.rs: {:?}",
            out.edges
        );
        assert!(
            out.edges
                .iter()
                .any(|e| e.from == app_id && e.to == real_decl),
            "app must bind the TRUE origin decl origin.rs::real (alias translated): {:?}",
            out.edges
        );
        assert!(
            !out.edges.iter().any(|e| e.to == decoy_decl),
            "the same-named decoy.rs::shiny decl must NEVER be bound: {:?}",
            out.edges
        );
    }

    /// Gate-5 chokepoint fixtures for the bage v0.8.4 export-fact shapes (BF4).
    /// A three-file facade corpus: `origin.rs` owns the const, `facade.rs` owns a
    /// SAME-NAME `sym` decl AND re-exports `origin`'s via `reexports`, `consumer`
    /// imports `sym` from the facade. Returns (out.edges, consumer file id, facade
    /// file id, origin decl id, facade decl id) so each shape asserts identically:
    /// coexistence → consumer→facade FILE edge survives, NEVER a decl edge to
    /// either same-name decl (never-guess). `facade_owns` toggles whether the
    /// facade holds its own `sym` decl (coexistence vs a lone re-export).
    fn facade_shape_edges(
        sym: &str,
        reexports: Vec<ExportFact>,
        facade_owns: bool,
    ) -> (Vec<Edge>, NodeId, NodeId, NodeId, Option<NodeId>) {
        let art = artifact();
        let files: BTreeSet<Utf8PathBuf> = ["origin.rs", "facade.rs", "consumer.rs"]
            .iter()
            .map(Utf8PathBuf::from)
            .collect();
        let project = Project::new(files);
        let linkages = vec![
            FileLinkage {
                file_path: Utf8PathBuf::from("origin.rs"),
                lang: Lang::Rust,
                imports: vec![],
                exports: vec![owned(sym)],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("facade.rs"),
                lang: Lang::Rust,
                imports: vec![],
                exports: reexports,
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("consumer.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::facade", sym, false)],
                exports: vec![],
            },
        ];
        let mut file_ids = HashMap::new();
        for f in ["origin.rs", "facade.rs", "consumer.rs"] {
            file_ids.insert(Utf8PathBuf::from(f), file_node_id(&art, f));
        }
        let mut decls = HashMap::new();
        let origin_decl = super::ids::build_id(&art, &["origin.rs".to_string(), sym.to_string()]);
        decls.insert(
            (Utf8PathBuf::from("origin.rs"), sym.to_string()),
            origin_decl.clone(),
        );
        let facade_decl = facade_owns.then(|| {
            let id = super::ids::build_id(&art, &["facade.rs".to_string(), sym.to_string()]);
            decls.insert(
                (Utf8PathBuf::from("facade.rs"), sym.to_string()),
                id.clone(),
            );
            id
        });
        let out = link_imports(
            &art,
            Snapshot::new(1),
            &project,
            &linkages,
            &file_ids,
            &decls,
            &HashSet::new(),
        );
        (
            out.edges,
            file_node_id(&art, "consumer.rs"),
            file_node_id(&art, "facade.rs"),
            origin_decl,
            facade_decl,
        )
    }

    /// Asserts the never-guess end state shared by every gate-5 coexistence shape:
    /// the consumer→facade FILE edge survives (the import WAS processed — the
    /// no-decl assert is not vacuous), and NO decl edge to either same-name decl.
    fn assert_no_decl_edge(
        edges: &[Edge],
        consumer: &NodeId,
        facade: &NodeId,
        origin_decl: &NodeId,
        facade_decl: &Option<NodeId>,
    ) {
        assert!(
            edges.iter().any(|e| &e.from == consumer && &e.to == facade),
            "consumer→facade file edge survives: {edges:?}"
        );
        assert!(
            !edges.iter().any(|e| &e.to == origin_decl),
            "no decl edge to the re-exported origin: {edges:?}"
        );
        if let Some(fd) = facade_decl {
            assert!(
                !edges.iter().any(|e| &e.to == fd),
                "no decl edge to the facade's own same-name decl: {edges:?}"
            );
        }
    }

    /// Gate-5 S3 (glob poison): a `pub use crate::origin::*` glob row
    /// (bage `name = "*"`, `glob = true`) coexists with the facade's own decl.
    /// Unknown members may re-provide the symbol cross-namespace → poison.
    #[test]
    fn glob_reexport_poisons_own_decl_bind() {
        let (edges, consumer, facade, origin_decl, facade_decl) =
            facade_shape_edges("X", vec![glob_reexport("crate::origin")], true);
        assert_no_decl_edge(&edges, &consumer, &facade, &origin_decl, &facade_decl);
    }

    /// Gate-5 P5 (restricted-vis coexistence): a `pub(crate) use crate::origin::X`
    /// row (bage `visibility = Restricted`) counts for coexistence exactly like a
    /// public re-export — own decl + restricted branch → never-guess.
    #[test]
    fn restricted_reexport_coexists_own_decl_no_decl_edge() {
        let (edges, consumer, facade, origin_decl, facade_decl) =
            facade_shape_edges("X", vec![restricted_reexport("X", "crate::origin")], true);
        assert_no_decl_edge(&edges, &consumer, &facade, &origin_decl, &facade_decl);
    }

    /// Gate-5 bare-module facade: `pub use crate::util` (bage flattens to
    /// `name = util`, `re_exported_from = crate`) coexisting with a same-name own
    /// decl → coexistence → never-guess (the shape flows in as a named branch).
    #[test]
    fn bare_module_reexport_coexists_own_decl_no_decl_edge() {
        let (edges, consumer, facade, origin_decl, facade_decl) =
            facade_shape_edges("util", vec![reexport("util", "crate")], true);
        assert_no_decl_edge(&edges, &consumer, &facade, &origin_decl, &facade_decl);
    }

    /// Gate-5 `{self}` facade: `pub use crate::origin::{self}` (bage resolves the
    /// module leaf to `name = origin`, NEVER a literal `self`) coexisting with a
    /// same-name own decl → coexistence → never-guess.
    #[test]
    fn self_group_reexport_coexists_own_decl_no_decl_edge() {
        let (edges, consumer, facade, origin_decl, facade_decl) =
            facade_shape_edges("origin", vec![reexport("origin", "crate")], true);
        assert_no_decl_edge(&edges, &consumer, &facade, &origin_decl, &facade_decl);
    }

    /// Gate-5 `pub extern crate` facade: `pub extern crate serde` (bage
    /// `name = serde`, `re_exported_from = serde`) — the source is an EXTERNAL
    /// crate, so the lone re-export chases off-corpus → file edge, never a guessed
    /// decl. Asserts the extern-crate row is visible (branch chased, no own-decl
    /// bare-name bind) yet mints no wrong decl edge.
    #[test]
    fn pub_extern_crate_reexport_no_decl_edge() {
        // No facade own decl: a lone extern-crate re-export whose origin leaves
        // the corpus must NOT fall back to a bare-name Owned lookup.
        let (edges, consumer, facade, origin_decl, facade_decl) =
            facade_shape_edges("serde", vec![reexport("serde", "serde")], false);
        assert_no_decl_edge(&edges, &consumer, &facade, &origin_decl, &facade_decl);
    }

    /// A ≥2-hop re-export chain (`facade` → `api` → `internal`) binds the
    /// importing file to the ORIGIN decl, not the first hop, and emits the
    /// name→decl edge at the origin.
    #[test]
    fn multi_hop_reexport_binds_origin_decl() {
        let art = artifact();
        let files: BTreeSet<Utf8PathBuf> = ["facade.rs", "api.rs", "internal.rs"]
            .iter()
            .map(Utf8PathBuf::from)
            .collect();
        let project = Project::new(files);
        let linkages = vec![
            FileLinkage {
                file_path: Utf8PathBuf::from("facade.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::api", "helper", true)],
                exports: vec![reexport("helper", "crate::api")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("api.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::internal", "helper", true)],
                exports: vec![reexport("helper", "crate::internal")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("internal.rs"),
                lang: Lang::Rust,
                imports: vec![],
                exports: vec![owned("helper")],
            },
        ];
        let mut file_ids = HashMap::new();
        for f in ["facade.rs", "api.rs", "internal.rs"] {
            file_ids.insert(Utf8PathBuf::from(f), file_node_id(&art, f));
        }
        let mut decls = HashMap::new();
        let helper_decl =
            super::ids::build_id(&art, &["internal.rs".to_string(), "helper".to_string()]);
        decls.insert(
            (Utf8PathBuf::from("internal.rs"), "helper".to_string()),
            helper_decl.clone(),
        );

        let out = link_imports(
            &art,
            Snapshot::new(1),
            &project,
            &linkages,
            &file_ids,
            &decls,
            &HashSet::new(),
        );
        let facade_id = file_node_id(&art, "facade.rs");
        let internal_id = file_node_id(&art, "internal.rs");
        let api_id = file_node_id(&art, "api.rs");

        assert!(
            out.edges
                .iter()
                .any(|e| e.from == facade_id && e.to == internal_id),
            "facade must bind the ORIGIN file internal.rs: {:?}",
            out.edges
        );
        assert!(
            !out.edges
                .iter()
                .any(|e| e.from == facade_id && e.to == api_id),
            "facade must NOT bind the intermediate hop api.rs as its file target"
        );
        assert!(
            out.edges
                .iter()
                .any(|e| e.from == facade_id && e.to == helper_decl),
            "facade must bind the origin `helper` decl in internal.rs"
        );
    }

    /// Lockstep guard: every `Tier2Family` variant's `family_kind` suffix is in
    /// [`TIER2_FAMILY_KINDS`], so [`decl_index_role`] classes every substrate
    /// kind the minter can emit as [`DeclIndexRole::Excluded`] (the P1 false-
    /// `Extracted` class).
    #[test]
    fn tier2_family_kinds_cover_all_variants() {
        use bage::inspect::Tier2Family::*;

        use super::DeclIndexRole;
        for fam in [
            Allocation,
            ResourceAcquisition,
            ResourceRelease,
            EarlyReturn,
            Panic,
            Defer,
            Spawn,
            LockAcquire,
            LockRelease,
        ] {
            let suffix = super::family_kind(fam);
            assert!(
                super::TIER2_FAMILY_KINDS.contains(&suffix),
                "family_kind({fam:?}) = {suffix} not in TIER2_FAMILY_KINDS — decl index would \
                 re-admit this substrate kind as an import origin"
            );
            assert_eq!(
                super::decl_index_role(&format!("code.{suffix}")),
                DeclIndexRole::Excluded,
                "tier-2 kind code.{suffix} must be Excluded (never an import origin, never a span)"
            );
        }
    }

    /// [`decl_index_role`] maps each kind to exactly one policy: candidacy is
    /// DENY-BY-DEFAULT (only [`IMPORTABLE_DECL_KINDS`] = `CandidateAndSpan`); the
    /// span is GRANT-BY-DEFAULT (unlisted → `SpanOnly`, enclose-but-never-bind).
    /// `decorated_definition`/`ambient_declaration` wrappers = `Transparent`
    /// (excluded from both, inner def stays top-level). ONLY meta + tier-2 kinds
    /// (whose span must NOT enclose) = `Excluded`. Locks the XH2 BLOCKER probe
    /// kinds AND the `internal_module` regression (unlisted container → SpanOnly,
    /// so its span still suppresses nested exports).
    #[test]
    fn decl_index_role_classifies_each_kind() {
        use super::DeclIndexRole::*;
        // Allowlisted importable decls (one per resolver language) — the only
        // candidacy role.
        assert_eq!(
            super::decl_index_role("code.function_item"),
            CandidateAndSpan
        );
        assert_eq!(super::decl_index_role("code.struct_item"), CandidateAndSpan);
        assert_eq!(
            super::decl_index_role("code.function_definition"),
            CandidateAndSpan
        );
        assert_eq!(
            super::decl_index_role("code.class_declaration"),
            CandidateAndSpan
        );
        assert_eq!(
            super::decl_index_role("code.method_declaration"),
            CandidateAndSpan
        );
        // Transparent wrappers (excluded from BOTH axes).
        assert_eq!(
            super::decl_index_role("code.decorated_definition"),
            Transparent
        );
        assert_eq!(
            super::decl_index_role("code.ambient_declaration"),
            Transparent
        );
        // SpanOnly = the default. Rust `impl`, TS `internal_module`/`module`
        // containers (the regression: their span MUST stay to suppress nested
        // exports), the XH2 BLOCKER non-decl probe kinds bage over-emits, and any
        // unknown/future kind — all enclose-but-never-bind.
        assert_eq!(super::decl_index_role("code.impl_item"), SpanOnly);
        assert_eq!(super::decl_index_role("code.internal_module"), SpanOnly);
        assert_eq!(super::decl_index_role("code.module"), SpanOnly);
        assert_eq!(super::decl_index_role("code.attribute_item"), SpanOnly);
        assert_eq!(super::decl_index_role("code.foreign_mod_item"), SpanOnly);
        assert_eq!(super::decl_index_role("code.class_pattern"), SpanOnly);
        assert_eq!(
            super::decl_index_role("code.some_future_grammar_kind"),
            SpanOnly
        );
        assert_eq!(super::decl_index_role("code.class"), SpanOnly);
        // Excluded = ONLY meta + interstitial + tier-2 (span must not enclose)
        // + non-`code.`.
        assert_eq!(super::decl_index_role("code.ResourceAcquisition"), Excluded);
        assert_eq!(
            super::decl_index_role(hylla_model::node::SOURCE_FILE_KIND),
            Excluded
        );
        assert_eq!(super::decl_index_role("code.ImportTarget"), Excluded);
        assert_eq!(super::decl_index_role("code.interstitial"), Excluded);
        assert_eq!(super::decl_index_role("registry.SlotAnchor"), Excluded);
    }

    /// Deny-by-default self-consistency: EVERY [`IMPORTABLE_DECL_KINDS`] entry
    /// classifies as `CandidateAndSpan` and is disjoint from the wrapper / tier-2
    /// sets — a kind can hold exactly one role, so a future edit that double-lists
    /// a kind is caught here rather than silently shifting a decl off the import
    /// index.
    #[test]
    fn importable_allowlist_all_candidate_and_disjoint() {
        use super::DeclIndexRole;
        for k in super::IMPORTABLE_DECL_KINDS {
            assert_eq!(
                super::decl_index_role(&format!("code.{k}")),
                DeclIndexRole::CandidateAndSpan,
                "allowlisted kind code.{k} must be CandidateAndSpan"
            );
            assert!(
                !super::TRANSPARENT_WRAPPER_KINDS.contains(&k)
                    && !super::TIER2_FAMILY_KINDS.contains(&k)
                    && k != "File"
                    && k != "ImportTarget",
                "code.{k} is double-listed across DeclIndexRole sets"
            );
        }
    }

    /// P5 NIT: a legal Rust chain revisits a FILE under a DIFFERENT symbol
    /// (`a` re-exports `b::x` + owns `y`; `b` re-exports `a::y as x`). The origin
    /// `a.rs::y` is decidable — the (file, symbol)-keyed visited set must NOT
    /// downgrade it to a cycle/Ambiguous the way file-only keying did.
    #[test]
    fn different_symbol_chain_revisiting_file_binds_origin_not_cycle() {
        let art = artifact();
        let files: BTreeSet<Utf8PathBuf> = ["a.rs", "b.rs", "app.rs"]
            .iter()
            .map(Utf8PathBuf::from)
            .collect();
        let project = Project::new(files);
        let linkages = vec![
            FileLinkage {
                file_path: Utf8PathBuf::from("a.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::b", "x", true)],
                exports: vec![reexport("x", "crate::b"), owned("y")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("b.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::a", "y", true)],
                exports: vec![reexport_as("y", "x", "crate::a")],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("app.rs"),
                lang: Lang::Rust,
                imports: vec![imp("crate::a", "x", false)],
                exports: vec![],
            },
        ];
        let mut file_ids = HashMap::new();
        for f in ["a.rs", "b.rs", "app.rs"] {
            file_ids.insert(Utf8PathBuf::from(f), file_node_id(&art, f));
        }
        let mut decls = HashMap::new();
        let y_decl = super::ids::build_id(&art, &["a.rs".to_string(), "y".to_string()]);
        decls.insert((Utf8PathBuf::from("a.rs"), "y".to_string()), y_decl.clone());

        let out = link_imports(
            &art,
            Snapshot::new(1),
            &project,
            &linkages,
            &file_ids,
            &decls,
            &HashSet::new(),
        );
        let app_id = file_node_id(&art, "app.rs");
        assert!(
            out.edges.iter().any(|e| e.from == app_id
                && e.to == y_decl
                && e.confidence_tier == ConfidenceTier::Extracted),
            "app must bind the decidable origin decl a.rs::y (not a false cycle): {:?}",
            out.edges
        );
    }

    /// P5 NIT: two importers in DIFFERENT dirs both `import "./x"` (unresolved →
    /// Ambiguous). The relative specifier names two different files, so the
    /// synthetic `code.ImportTarget` ids must be dir-namespaced — never collapse
    /// onto one shared Ambiguous node.
    #[test]
    fn ambiguous_relative_specifier_ids_namespaced_by_importer_dir() {
        let art = artifact();
        let files: BTreeSet<Utf8PathBuf> = ["dir1/a.ts", "dir2/b.ts"]
            .iter()
            .map(Utf8PathBuf::from)
            .collect();
        let project = Project::new(files);
        let linkages = vec![
            FileLinkage {
                file_path: Utf8PathBuf::from("dir1/a.ts"),
                lang: Lang::TypeScript,
                imports: vec![imp("./x", "thing", false)],
                exports: vec![],
            },
            FileLinkage {
                file_path: Utf8PathBuf::from("dir2/b.ts"),
                lang: Lang::TypeScript,
                imports: vec![imp("./x", "thing", false)],
                exports: vec![],
            },
        ];
        let mut file_ids = HashMap::new();
        for f in ["dir1/a.ts", "dir2/b.ts"] {
            file_ids.insert(Utf8PathBuf::from(f), file_node_id(&art, f));
        }
        let decls = HashMap::new();

        let out = link_imports(
            &art,
            Snapshot::new(1),
            &project,
            &linkages,
            &file_ids,
            &decls,
            &HashSet::new(),
        );
        let targets: Vec<_> = out
            .nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == "code.ImportTarget")
            .map(|n| &n.core.id)
            .collect();
        assert_eq!(
            targets.len(),
            2,
            "each dir's `./x` needs its OWN Ambiguous ImportTarget, no collision: {targets:?}"
        );
    }

    // ===================================================================
    // XH3 — reference-pass pure-helper units (the ScopeTree-independent
    // logic; end-to-end occurrence resolution is locked by the real-ingest
    // integration test `tests/xfile_references.rs`).
    // ===================================================================

    use super::{LocalImport, enclosing_decl, local_import_index, local_leaf};

    fn item(name: &str, alias: Option<&str>) -> ImportedItem {
        ImportedItem {
            name: name.to_string(),
            alias: alias.map(str::to_string),
        }
    }

    fn import(spec: &str, items: Vec<ImportedItem>, glob: bool) -> ImportFact {
        ImportFact {
            source_specifier: spec.to_string(),
            items,
            glob,
            re_export: false,
        }
    }

    /// A prefixless import splits into one whole-module import per item, a
    /// nested glob keeps its glob under its own prefix, and an item or import
    /// naming no module yields nothing; a prefixed import passes through intact.
    #[test]
    fn module_imports_splits_prefixless_use_per_item() {
        use super::module_imports;

        let prefixed = import("crate::a", vec![item("B", None)], false);
        let kept = module_imports(&prefixed);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].as_ref(), &prefixed);

        let group = import(
            "",
            vec![
                item("alpha", None),
                item("Kind", Some("K")),
                item("sync::*", None),
                item("*", None),
            ],
            false,
        );
        let split: Vec<(String, bool, usize)> = module_imports(&group)
            .iter()
            .map(|i| (i.source_specifier.clone(), i.glob, i.items.len()))
            .collect();
        assert_eq!(
            split,
            vec![
                ("alpha".to_string(), false, 0),
                ("Kind".to_string(), false, 0),
                ("sync".to_string(), true, 0),
            ]
        );

        assert!(module_imports(&import("", vec![], false)).is_empty());
    }

    /// `local_leaf` mirrors bage's `last_segment` (the bare identifier bage tags
    /// `ImportedName`) and rejects the glob sentinels that are never a bindable
    /// local name.
    #[test]
    fn local_leaf_takes_last_segment_and_rejects_globs() {
        assert_eq!(local_leaf("a::b::C"), Some("C"));
        assert_eq!(local_leaf("os.path"), Some("path"));
        assert_eq!(local_leaf("x/y/z"), Some("z"));
        assert_eq!(local_leaf("plain"), Some("plain"));
        assert_eq!(local_leaf("*"), None);
        assert_eq!(local_leaf("a::*"), None);
        assert_eq!(local_leaf(""), None);
    }

    /// The local-name index maps a MEMBER import to `(specifier, source name)`
    /// keyed on the LOCAL alias, keeps a whole-module import as `Module` (a
    /// module ref, never a decl reference — XB1 `self` leaf), skips glob members,
    /// and collapses a name provided by TWO imports to `Ambiguous` (never-guess).
    #[test]
    fn local_import_index_classifies_member_module_glob_and_collision() {
        let imports = vec![
            // Aliased member: local `h` → source symbol `helper` in `crate::internal`.
            import("crate::internal", vec![item("helper", Some("h"))], false),
            // Whole-module import (`import helper as m` shape): item name == spec.
            import("helper", vec![item("helper", Some("m"))], false),
            // Glob: contributes no specific local name.
            import("crate::api", vec![], true),
            // Bare module import: binds the module leaf `core` as a module ref.
            import("crate::core", vec![], false),
        ];
        let idx = local_import_index(&imports);

        assert!(
            matches!(idx.get("h"), Some(LocalImport::Member(spec, name)) if spec == "crate::internal" && name == "helper"),
            "aliased member `h` → (crate::internal, helper): {:?}",
            idx.get("h")
        );
        assert!(
            matches!(idx.get("m"), Some(LocalImport::Module)),
            "whole-module import local `m` is a Module ref, not a decl reference"
        );
        assert!(!idx.contains_key("api"), "glob contributes no local name");
        assert!(
            matches!(idx.get("core"), Some(LocalImport::Module)),
            "bare module import binds the module leaf as a Module ref"
        );

        // Two imports both providing local `dup` → Ambiguous (never guess origin).
        let collide = vec![
            import("crate::a", vec![item("dup", None)], false),
            import("crate::b", vec![item("dup", None)], false),
        ];
        assert!(
            matches!(
                local_import_index(&collide).get("dup"),
                Some(LocalImport::Ambiguous)
            ),
            "a local name from two imports is Ambiguous"
        );
    }

    /// `enclosing_decl` picks the INNERMOST (deepest by byte range) decl that
    /// contains the occurrence — a method inside an `impl`, never the outer span —
    /// and returns `None` for a module-top-level use (no enclosing decl → no
    /// reference edge, since references are decl→decl).
    #[test]
    fn enclosing_decl_picks_innermost_and_none_at_top_level() {
        let art = artifact();
        let outer = file_node_id(&art, "outer");
        let inner = file_node_id(&art, "inner");
        // outer [0,100) encloses inner [40,80).
        let spans = vec![(0u64, 100u64, outer.clone()), (40u64, 80u64, inner.clone())];

        // A use at [50,55) sits inside BOTH → innermost `inner` wins.
        assert_eq!(enclosing_decl(&spans, 50, 55), Some(&inner));
        // A use at [10,15) sits only in `outer`.
        assert_eq!(enclosing_decl(&spans, 10, 15), Some(&outer));
        // A use at [200,205) sits in neither → module top level, no FROM decl.
        assert_eq!(enclosing_decl(&spans, 200, 205), None);
        // An empty span set (a file with no decls) → no FROM decl.
        let none: Vec<(u64, u64, NodeId)> = Vec::new();
        assert_eq!(enclosing_decl(&none, 0, 1), None);
    }
}

#[cfg(test)]
mod content_anchor_bounds_tests {
    use camino::Utf8Path;
    use hylla_model::{ArtifactRef, Node, SLOT_ANCHOR_KIND, Scope, Snapshot, evict_id_bounds};

    use super::{CodeBuilder, NodeId};
    use crate::builder::registry::NodeLookup;
    use crate::parser::FileParser;

    /// A first-ingest store: every slot resolves `New`, which is the state that
    /// makes the builder MINT anchors rather than reuse recorded ones.
    struct FreshStore;

    #[async_trait::async_trait]
    impl NodeLookup for FreshStore {
        type Error = std::convert::Infallible;

        async fn lookup(&self, _scope: &Scope, _id: &NodeId) -> Result<Option<Node>, Self::Error> {
            Ok(None)
        }
    }

    /// The join between minting and eviction: ids the builder actually EMITS
    /// must fall inside the bounds their file evicts under. Asserted on real
    /// builder output, never by comparing two spellings of the prefix, which
    /// stays green when both are wrong together.
    #[tokio::test]
    async fn emitted_content_anchors_fall_inside_the_evict_bounds_of_their_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = Utf8Path::from_path(dir.path()).unwrap().join("anchors.rs");
        std::fs::write(&path, "fn alpha() {}\nfn beta() {}\n").unwrap();
        let parsed = FileParser::new().parse_file(&path).unwrap();

        let artifact = ArtifactRef::new("github.com/me/anchors", "main").unwrap();
        let out = CodeBuilder::new(&FreshStore)
            .build_file(&artifact, Snapshot::committed(1).unwrap(), &parsed)
            .await
            .unwrap();

        let bounds = evict_id_bounds(&artifact, &parsed.file_path);
        let anchors: Vec<&NodeId> = out
            .nodes
            .iter()
            .filter(|n| n.core.kind == SLOT_ANCHOR_KIND)
            .map(|n| &n.core.id)
            .collect();
        assert_eq!(
            anchors.len(),
            4,
            "two decls, each with an ordinal and a content anchor: {anchors:?}"
        );

        let mut in_content = 0;
        for id in anchors {
            let s = id.as_str().to_string();
            let content = bounds.content_anchor_children.contains(&s);
            in_content += usize::from(content);
            assert!(
                content || bounds.primary_children.contains(&s),
                "{id} escapes both eviction arms {:?} / {:?}",
                bounds.primary_children,
                bounds.content_anchor_children
            );
        }
        assert_eq!(in_content, 2, "one content anchor per decl");
    }
}
