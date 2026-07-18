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

use std::collections::{HashMap, HashSet};

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    SlugDeduper, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use bage::inspect::{ExportKind, ImportFact, Tier2Family};

use crate::builder::ids::{self, BlockPos};
use crate::builder::registry::{self, NodeLookup, SlotResolution};
use crate::parser::{FileLinkage, ParsedBlock, ParsedFile, ParsedSite};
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
    /// declaration block, and each block's `registry.SlotAnchor` bookkeeping
    /// row. `imports` targets are minted corpus-wide by [`link_imports`], not
    /// here (a file cannot decide its own cross-file targets).
    pub nodes: Vec<Node>,
    /// `contains` (structural, `EXTRACTED`) and `renamed-to` (`INFERRED`)
    /// edges. `imports` edges are minted by [`link_imports`] after the whole
    /// build fan-out completes.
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
            version,
        ));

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
            out.edges
                .push(contains_edge(&parent_id, &id, &scope, version));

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

        // Tier-2 analysis-substrate sites (DL-45 / SPEC §6.7.8). One node per
        // bage `tier2_sites` site, kind `code.<Family>` (canonical taxonomy,
        // matching `hylla-enrich`'s substrate denylist so each classifies
        // `Ineligible(AnalysisSubstrate)`), contained by its innermost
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
            out.edges
                .push(contains_edge(parent_id, &id, &scope, version));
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
fn content_anchor_id(artifact: &ArtifactRef, chain: &str) -> NodeId {
    ids::build_id(artifact, &[format!("#content:{chain}")])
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

/// Builds the `code.File` node. `content` = the whole-file source text
/// (SPEC §6.2 content-duplication, DL-45 FULL conformance) — the file node
/// carries the entire file byte-for-byte so a skill/enrichment reader never
/// re-reads disk to see a file's source. `None` iff the file is not valid
/// UTF-8 (see [`crate::parser::ParsedFile::content`]).
fn file_node(
    id: &NodeId,
    scope: &Scope,
    file_segment: &str,
    content: Option<String>,
    version: Snapshot,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "code.File".into(),
            name: file_segment.into(),
            locator: None,
            content,
            veracity: None,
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
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

fn import_target_node(id: &NodeId, scope: &Scope, target: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "code.ImportTarget".into(),
            name: target.into(),
            locator: None,
            content: None,
            veracity: None,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// The canonical PascalCase family name for a tier-2 site's kind
/// (`code.<Family>`). Kept an EXPLICIT match (never `Debug`/derive) so the
/// wire kind is a deliberate contract byte-for-byte in lockstep with
/// `hylla-enrich`'s `TIER2_ANALYSIS_SUBSTRATE_SUBTYPES` denylist — a silent
/// rename on either side would break enrichment eligibility classification.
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
    /// NOT the default — an unlisted kind is [`SpanOnly`], see above): `code.File`
    /// (a whole-file span would suppress EVERY top-level decl), `code.ImportTarget`
    /// (synthetic), and every tier-2 substrate site (a `call_expression`/`return`
    /// encloses no decl, and `use foo` must never resolve to a same-named substrate
    /// site). Absent from candidate index AND span set entirely — the only role
    /// that contributes to neither, precisely because granting either would harm
    /// (candidacy → false bind; span → File suppresses all decls).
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
        // Non-`code.` node (a doc/other node with a locator): never a code decl
        // origin, and its span lives in a different file — Excluded, not SpanOnly.
        return DeclIndexRole::Excluded;
    };
    // Meta + tier-2: the ONLY kinds whose span must NOT enclose. `code.File`'s
    // whole-file span would suppress every top-level decl; a tier-2 site encloses
    // no decl and `use foo` must never bind a same-named substrate site. Excluded,
    // never the SpanOnly default (keeps the `TIER2_FAMILY_KINDS` lockstep live).
    if bare == "File" || bare == "ImportTarget" || TIER2_FAMILY_KINDS.contains(&bare) {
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
/// an empty name. `content` = the exact source slice (SPEC §6.2, always a
/// byte-substring of the enclosing decl's content). No slot anchor: identity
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
            content: Some(site.content.clone()),
            veracity: None,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

fn contains_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Snapshot) -> Edge {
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
        version: SnapshotWindow::open(version),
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

/// The deterministic `code.File` node id for a walked `file_path` — mirrors
/// [`CodeBuilder::build_file`]'s own `file_id` derivation so the cross-file pass
/// keys the SAME id the file node was minted under.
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

/// The next hop of a re-export chain for `symbol` in `linkage`: `(source_spec,
/// source_name)`. bage's [`ExportFact`] keys `name` = the SOURCE symbol and
/// `alias` = the exported-as name, so an aliased re-export (`pub use x as y`,
/// `export { x as y } from …`) is matched on the exported-as name (`alias`, else
/// `name`) but the chain must CONTINUE under the source `name` — the origin
/// module knows the symbol by its own name, never the re-exporter's alias.
/// `None` = the file OWNS the symbol (chain origin) or does not re-export it.
fn reexport_source<'a>(linkage: &'a FileLinkage, symbol: &str) -> Option<(&'a str, &'a str)> {
    linkage.exports.iter().find_map(|e| {
        let exported_as = e.alias.as_deref().unwrap_or(&e.name);
        if e.kind == ExportKind::Reexport && exported_as == symbol {
            e.re_exported_from
                .as_deref()
                .map(|spec| (spec, e.name.as_str()))
        } else {
            None
        }
    })
}

/// Terminus of a re-export chase.
enum ReexportEnd {
    /// The chain settled on a decidable origin: the file that OWNS the symbol
    /// (or a bare `*` module bind, or a next hop that is External/Ambiguous so
    /// the current file is the best static terminus). Carries the origin file,
    /// the alias-TRANSLATED origin symbol, and the intermediate hops chased.
    Origin(camino::Utf8PathBuf, String, Vec<camino::Utf8PathBuf>),
    /// A `pub use` / `export … from` CYCLE: the chase revisited a file, so there
    /// is NO decidable origin. The caller MUST fall to the synthetic
    /// `code.ImportTarget` + `Ambiguous` arm — never a guessed mid-cycle edge or
    /// a from==to self-edge (the never-guess fail-safe).
    Cycle,
}

/// Follows a re-export chain from `start_file`/`symbol` to its terminus.
/// Terminates on the first file that OWNS the symbol (no onward re-export), on
/// an unresolvable/ambiguous next hop, or — as a distinct typed outcome — on a
/// CYCLE. The alias translation (see [`reexport_source`]) means the returned
/// origin symbol is the name the ORIGIN module owns, not the import-site alias.
fn follow_reexports(
    start_file: &camino::Utf8Path,
    symbol: &str,
    by_path: &HashMap<&camino::Utf8Path, &FileLinkage>,
    lang: Language,
    project: &Project,
) -> ReexportEnd {
    let mut cur_file = start_file.to_owned();
    let mut cur_sym = symbol.to_string();
    let mut hops: Vec<camino::Utf8PathBuf> = Vec::new();
    // Keyed on (file, symbol), NOT file alone: a legal chain may revisit a file
    // under a DIFFERENT symbol (`a` re-exports `b::x` and owns `y`; `b`
    // re-exports `a::y as x`) — that is decidable, not a cycle. Only revisiting
    // the SAME (file, symbol) is a true loop with no origin.
    let mut visited: HashSet<(camino::Utf8PathBuf, String)> = HashSet::new();
    visited.insert((cur_file.clone(), cur_sym.clone()));

    loop {
        if cur_sym == "*" {
            break;
        }
        let Some(linkage) = by_path.get(cur_file.as_path()) else {
            break;
        };
        let Some((next_spec, next_sym)) = reexport_source(linkage, &cur_sym) else {
            break;
        };
        let next_sym = next_sym.to_string();
        match resolve::resolve(
            lang,
            &cur_file,
            module_path(next_spec),
            SiteKind::Static,
            project,
        ) {
            Resolution::Resolved(next) => {
                // Qualified-path scope guard at the HOP (XH2 — same invariant
                // link_imports applies to the ORIGINAL specifier, code.rs:1376):
                // a re-export whose source specifier bound `next` by a PREFIX
                // and left trailing member segments (`pub use crate::n::E::V`
                // resolves `n.rs`, leaving member `E`) names a DEEP sub-path,
                // not a top-level decl of `next`. Terminate the chase at `next`
                // as a `*` (file-only) terminus so the file→file edge survives
                // but the bare-last-segment decl lookup NEVER binds an unrelated
                // same-named top-level decl. Without this the T3 guard is
                // bypassed through the re-export hop (falsifier W1/W2/W7).
                if resolve::resolved_leaves_member_suffix(lang, module_path(next_spec), &next) {
                    return ReexportEnd::Origin(next, "*".to_string(), hops);
                }
                if !visited.insert((next.clone(), next_sym.clone())) {
                    // Cycle: revisited the SAME (file, symbol) — no decidable
                    // origin. Hand the caller a typed Cycle so it falls to the
                    // Ambiguous arm, never a mid-cycle edge.
                    return ReexportEnd::Cycle;
                }
                hops.push(cur_file.clone());
                cur_file = next;
                // Translate the symbol across the (possibly aliased) hop.
                cur_sym = next_sym;
            }
            Resolution::External | Resolution::Ambiguous(_) => break,
        }
    }
    ReexportEnd::Origin(cur_file, cur_sym, hops)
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
/// * `file_ids` — repo-relative path → its `code.File` node id.
/// * `decls` — (repo-relative path, decl name) → decl node id.
///
/// For each import: resolve the source module; on `Resolved`, follow re-export
/// chains per symbol to the origin decl and emit an `Extracted` file→file edge
/// plus, when the origin decl is known, a name→decl edge; on `External`/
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
        for imp in &linkage.imports {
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
                        match follow_reexports(&target, &symbol, &by_path, lang, project) {
                            ReexportEnd::Origin(origin, origin_sym, _hops) => {
                                if let Some(to_file) = file_ids.get(&origin) {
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
                                if !leaves_member_suffix
                                    && origin_sym != "*"
                                    && let Some(decl_id) = decls.get(&(origin.clone(), origin_sym))
                                {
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
                            ReexportEnd::Cycle => cyclic = true,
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

#[cfg(test)]
mod xfile_tests {
    use std::collections::{BTreeSet, HashMap};

    use bage::inspect::{ExportFact, ExportKind, ImportFact, ImportedItem};
    use bage::parser::Lang;
    use camino::Utf8PathBuf;
    use hylla_model::{ArtifactRef, ConfidenceTier, Snapshot};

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
        }
    }

    fn owned(name: &str) -> ExportFact {
        ExportFact {
            name: name.to_string(),
            kind: ExportKind::Function,
            re_exported_from: None,
            alias: None,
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
        // Excluded = ONLY meta + tier-2 (span must not enclose) + non-`code.`.
        assert_eq!(super::decl_index_role("code.ResourceAcquisition"), Excluded);
        assert_eq!(super::decl_index_role("code.File"), Excluded);
        assert_eq!(super::decl_index_role("code.ImportTarget"), Excluded);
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
}
