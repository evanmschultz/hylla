//! Code builder: turns one [`ParsedFile`] into `hylla-model` nodes/edges —
//! a file node, one node per declaration block with `contains` edges
//! recovered from [`ids::nest`]'s containment tree, and the store-backed rename
//! handling [`registry`] provides. NO cross-file edge is minted here or anywhere
//! else in this crate from source text: cross-file edges come from a language
//! server (`crate::lsp`), and a language with no server gets none rather than a
//! guessed one (DL-348 item 1).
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
//!
//! Both signals can hand a block a slug its CURRENT name would not mint, so
//! the siblings under one parent are settled together last
//! ([`settle_sibling_slugs`]): a held slug outranks a fresh one, and a fresh
//! block never takes a slug a sibling holds.

use std::collections::{HashMap, HashSet};

use camino::Utf8Path;
use hylla_model::{
    ArtifactRef, ConfidenceTier, ContainsSpan, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, OwnContentError, OwnContentFingerprint, Scope, SlugDeduper, Snapshot,
    SnapshotWindow, UnitClass, UnitRuleError, UnitRules, declared_spelling, evict_id_bounds,
};
use thiserror::Error;

use bage::inspect::Tier2Family;

use crate::builder::ids::{self, BlockPos};
use crate::builder::registry::{self, NodeLookup, RecordedSlot, SlotIds};
use crate::parser::{ParsedBlock, ParsedFile, ParsedGap, ParsedSite};
use crate::plan::MintedKinds;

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
    /// Code keys require the language's actual declaration, even without embeddings.
    #[error("missing unit declaration for language `{language}`")]
    MissingLanguage { language: String },
    /// A declaration for another language cannot classify this parse.
    #[error("unit declaration language `{declared}` does not match parsed language `{parsed}`")]
    LanguageMismatch { declared: String, parsed: String },
    /// Every emitted source kind must have a declared class.
    #[error(transparent)]
    UnitRule(#[from] UnitRuleError),
    /// Ownership must address checked, non-overlapping source ranges.
    #[error("invalid ownership range for {kind}: {start}..{end}")]
    OwnershipRange { kind: String, start: u64, end: u64 },
    /// Direct semantic boundaries must address the owner's exact bytes.
    #[error(transparent)]
    OwnContent(#[from] OwnContentError),
}

/// The nodes/edges one file's [`CodeBuilder::build_file`] call produces,
/// ready to fold into a `hylla_model::ChangeSet`.
#[derive(Debug, Default)]
pub struct BuildOutput {
    /// Every node minted for this file: the file node itself, one node per
    /// declaration block, one per interstitial run between a container's
    /// blocks, and each block's `registry.SlotAnchor` bookkeeping
    /// row.
    pub nodes: Vec<Node>,
    /// `contains` (structural, `EXTRACTED`; spanned when the child is a
    /// piece) and `renamed-to` (`INFERRED`) edges only — no cross-file edge is
    /// minted from source text.
    pub edges: Vec<Edge>,
    /// Each declaration node's name start, where a language server is asked
    /// about it. A name the grammar read outside the declaration's own bytes
    /// (a function expression named by its binding) is left out: the server
    /// places such a declaration outside the span the answer is checked
    /// against.
    pub name_starts: Vec<(NodeId, u64)>,
}

/// Builds graph content from parsed files against a store-backed slot
/// registry (see the module doc for why `R: NodeLookup` rather than a
/// concrete storage type).
pub struct CodeBuilder<'r, R: NodeLookup> {
    reader: &'r R,
    rules: &'r UnitRules,
}

impl<'r, R: NodeLookup> CodeBuilder<'r, R> {
    /// The caller supplies the same declaration used for embedding eligibility.
    pub fn new(reader: &'r R, rules: &'r UnitRules) -> Self {
        Self { reader, rules }
    }

    /// Builds the file node, one node per declaration block, containment
    /// edges, and any rename alias edges for `parsed`. No cross-file edge is
    /// minted here; those come from a language server.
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
        let positions = ids::nest(&parsed.blocks);
        let keys = source_keys::<R::Error>(parsed, self.rules, &positions)?;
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

        out.nodes
            .last_mut()
            .expect("file holder")
            .core
            .own_content_fingerprint = keys.file;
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
        // Each block's current-name-derived slug, computed once per block in
        // ascending source order among its siblings.
        let mut candidate_slugs: HashMap<usize, String> = HashMap::new();
        let mut resolved_parents: HashSet<Option<usize>> = HashSet::new();
        let mut slot_decisions: HashMap<usize, SlotDecision> = HashMap::new();
        // Each parent's blocks in source order, gathered once: a file holds
        // as many parents as blocks, so finding siblings by a scan per parent
        // would cost the square of the block count.
        let mut children_of: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (j, pos) in positions.iter().enumerate() {
            children_of.entry(pos.parent).or_default().push(j);
        }

        for (i, block) in parsed.blocks.iter().enumerate() {
            let pos: &BlockPos = &positions[i];
            let (parent_segments, parent_id): (Vec<String>, NodeId) = match pos.parent {
                Some(p) => (resolved_segments[p].clone(), resolved_ids[p].clone()),
                None => (vec![file_segment.clone()], file_id.clone()),
            };

            // Every sibling under one parent is resolved together, the first
            // time any of them is reached: a slug is unique only among ALL
            // its siblings, and which slugs are already held is known only
            // once every sibling's content match and rename claim is.
            if resolved_parents.insert(pos.parent) {
                let siblings: &[usize] = children_of
                    .get(&pos.parent)
                    .expect("every block's parent has the block among its children");

                // Scoped by parent path ONLY, deliberately NOT also by
                // `block.kind`: a resolved `NodeId` carries no kind marker,
                // so `struct Foo` and `impl Foo` under one parent must be
                // deduped against EACH OTHER or both mint `Foo` and collide.
                let dedup_scope = parent_segments.join("/");
                for &j in siblings {
                    candidate_slugs.insert(
                        j,
                        dedup.next(&dedup_scope, effective_name(&parsed.blocks[j].name)),
                    );
                }

                // Signal 2: resolve each WHOLE (parent, kind) group of
                // unmatched siblings together — see `resolve_unmatched_group`'s
                // doc for why per-block greedy ordinal matching alone is
                // insufficient.
                let mut kinds: Vec<&str> = Vec::new();
                for &j in siblings {
                    let kind = parsed.blocks[j].kind.as_str();
                    if !kinds.contains(&kind) {
                        kinds.push(kind);
                    }
                }
                let mut decisions: HashMap<usize, SlotDecision> = HashMap::new();
                let mut groups: Vec<SlotGroup> = Vec::with_capacity(kinds.len());
                for kind in kinds {
                    let of_kind = siblings
                        .iter()
                        .copied()
                        .filter(|&j| parsed.blocks[j].kind == kind);
                    let members: Vec<(usize, String)> = of_kind
                        .clone()
                        .filter(|&j| content_matches[j].is_none())
                        .map(|j| (j, candidate_slugs[&j].clone()))
                        .collect();
                    // The names the unchanged siblings of this kind carry: a
                    // recorded slot naming one belongs to that sibling, and
                    // any other recorded slot to a declaration that is gone.
                    let held: HashSet<String> = of_kind
                        .filter(|&j| content_matches[j].is_some())
                        .map(|j| candidate_slugs[&j].clone())
                        .collect();
                    let prior = prior_slots(self.reader, &scope, artifact, &parent_segments, kind)
                        .await
                        .map_err(BuildError::Registry)?;
                    if !members.is_empty() {
                        decisions.extend(resolve_unmatched_group(&members, &prior, |slot| {
                            consumed_slugs.contains(&slot.owns) || held.contains(&slot.name)
                        }));
                    }
                    groups.push(SlotGroup {
                        kind,
                        members,
                        prior,
                        held,
                    });
                }

                let settled = settle_sibling_slugs(
                    siblings,
                    &content_matches,
                    decisions,
                    &candidate_slugs,
                    |j| effective_name(&parsed.blocks[j].name),
                );
                // Slots are written only once every sibling is settled: the
                // id a slot records as owned is the settled one, which a
                // collision with a sibling can move off a claimed slug.
                for group in &groups {
                    out.nodes.extend(group.slot_rows(
                        &scope,
                        artifact,
                        &parent_segments,
                        &settled,
                        version,
                    ));
                }
                slot_decisions.extend(settled);
            }

            // `renamed_from`, once `Some`, is the OLD slug this block's
            // primary id must alias FROM — the only case that mints a
            // `renamed-to` edge.
            let SlotDecision {
                stable_slug,
                renamed_from,
                ..
            } = slot_decisions.remove(&i).expect(
                "every sibling under this block's parent is settled before any is read back",
            );

            let candidate_slug = candidate_slugs
                .get(&i)
                .cloned()
                .expect("candidate_slug computed for every block above");

            let own_segments = child_segments(&parent_segments, &stable_slug);
            let id = ids::build_id(artifact, &own_segments);

            // The content anchor always gets (re)written under this
            // block's CURRENT bytes, recording its resolved slug — this is
            // what lets a future unchanged re-ingest hit signal 1 directly.
            let content_id = content_anchor_id(artifact, &content_chains[i]);
            out.nodes.push(registry::bookkeeping_node(
                &content_id,
                &scope,
                &stable_slug,
                version,
            ));

            if renamed_from.is_some() {
                // `id` already carries the prior (stable) slug; the alias
                // edge's target is the id a fresh encounter of the CURRENT
                // name would compute.
                let naive_id =
                    ids::build_id(artifact, &child_segments(&parent_segments, &candidate_slug));
                out.edges.push(rename_edge(&id, &naive_id, &scope, version));
            }

            if let Some(at) = block
                .name_start
                .filter(|at| (block.locator.start_byte..block.locator.end_byte).contains(at))
            {
                out.name_starts.push((id.clone(), at));
            }
            let mut node = decl_node(&id, &scope, block, version);
            node.core.own_content_fingerprint = keys.blocks[i].clone();
            out.nodes.push(node);
            out.edges.push(contains_edge(
                &parent_id,
                &id,
                &scope,
                version,
                Some(span_of(&block.locator, block_ordinals[i])),
            ));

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
            let mut node = interstitial_node(&id, &scope, gap, version);
            node.core.own_content_fingerprint = keys.gaps[g].clone();
            out.nodes.push(node);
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
        for (site_index, site) in parsed.sites.iter().enumerate() {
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

            let mut node = tier2_node(&id, &scope, site, family, version);
            node.core.own_content_fingerprint = keys.sites[site_index].clone();
            out.nodes.push(node);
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

struct SourceKeys {
    file: Option<OwnContentFingerprint>,
    blocks: Vec<Option<OwnContentFingerprint>>,
    gaps: Vec<Option<OwnContentFingerprint>>,
    sites: Vec<Option<OwnContentFingerprint>>,
}

/// Keys describe semantic ownership before storage deduplication removes bytes.
fn source_keys<E: std::error::Error + Send + Sync + 'static>(
    parsed: &ParsedFile,
    rules: &UnitRules,
    positions: &[BlockPos],
) -> Result<SourceKeys, BuildError<E>> {
    let language = parsed.lang.name().to_owned();
    if rules.language() != language {
        return Err(BuildError::LanguageMismatch {
            declared: rules.language().to_owned(),
            parsed: language,
        });
    }
    let file_class = rules.classify(hylla_model::node::SOURCE_FILE_KIND)?;
    let classes = parsed
        .blocks
        .iter()
        .map(|b| rules.classify(&b.kind))
        .collect::<Result<Vec<_>, _>>()?;
    let gap_class = if parsed.gaps.is_empty() {
        None
    } else {
        Some(rules.classify("interstitial")?)
    };
    for site in &parsed.sites {
        rules.classify(&declared_spelling(family_kind(site.family)))?;
    }
    let invalid = |kind: &str, start, end| BuildError::OwnershipRange {
        kind: kind.to_owned(),
        start,
        end,
    };
    if let Some(locator) = &parsed.locator {
        if locator.start_byte != 0
            || parsed
                .content
                .as_ref()
                .is_some_and(|s| locator.end_byte != s.len() as u64)
        {
            return Err(invalid(
                hylla_model::node::SOURCE_FILE_KIND,
                locator.start_byte,
                locator.end_byte,
            ));
        }
    }
    let file_end = parsed
        .content
        .as_ref()
        .map(|s| s.len() as u64)
        .or_else(|| parsed.locator.as_ref().map(|l| l.end_byte));
    let bounds = |parent: Option<usize>| -> (u64, u64) {
        parent
            .map(|p| {
                let l = &parsed.blocks[p].locator;
                (l.start_byte, l.end_byte)
            })
            .unwrap_or((0, file_end.unwrap_or(u64::MAX)))
    };
    let check = |kind: &str, l: &hylla_model::Locator, text: Option<&str>, parent| {
        let (start, end) = bounds(parent);
        if l.start_byte > l.end_byte
            || l.start_byte < start
            || l.end_byte > end
            || text.is_some_and(|s| s.len() as u64 != l.end_byte - l.start_byte)
        {
            return Err(invalid(kind, l.start_byte, l.end_byte));
        }
        if let Some(source) = &parsed.content {
            let a = usize::try_from(l.start_byte).ok();
            let b = usize::try_from(l.end_byte).ok();
            let slice = a.zip(b).and_then(|(a, b)| source.get(a..b));
            if slice.is_none() || text.is_some_and(|text| Some(text) != slice) {
                return Err(invalid(kind, l.start_byte, l.end_byte));
            }
        }
        Ok(())
    };
    // Structural siblings cannot overlap; annotations deliberately can.
    let mut pieces: HashMap<Option<usize>, Vec<(u64, u64)>> = HashMap::new();
    let mut previous_start = 0;
    for (i, block) in parsed.blocks.iter().enumerate() {
        let l = &block.locator;
        if l.start_byte < previous_start {
            return Err(invalid(&block.kind, l.start_byte, l.end_byte));
        }
        previous_start = l.start_byte;
        check(
            &block.kind,
            l,
            block.content.as_deref(),
            positions[i].parent,
        )?;
        pieces
            .entry(positions[i].parent)
            .or_default()
            .push((l.start_byte, l.end_byte));
    }
    for gap in &parsed.gaps {
        if gap.parent.is_some_and(|p| p >= parsed.blocks.len()) {
            return Err(invalid(
                "interstitial",
                gap.locator.start_byte,
                gap.locator.end_byte,
            ));
        }
        check(
            "interstitial",
            &gap.locator,
            gap.content.as_deref(),
            gap.parent,
        )?;
        pieces
            .entry(gap.parent)
            .or_default()
            .push((gap.locator.start_byte, gap.locator.end_byte));
    }
    for siblings in pieces.values_mut() {
        siblings.sort_unstable();
        for pair in siblings.windows(2) {
            if pair[1].0 < pair[0].1 {
                return Err(invalid("overlapping pieces", pair[1].0, pair[1].1));
            }
        }
    }
    for site in &parsed.sites {
        check(
            family_kind(site.family),
            &site.locator,
            Some(&site.content),
            None,
        )?;
    }
    // A graph-only wrapper passes semantic boundaries to its nearest owner.
    // Stopping at a boundary prevents nested units from being subtracted twice.
    let mut boundaries: HashMap<Option<usize>, Vec<(u64, u64)>> = HashMap::new();
    for gap in &parsed.gaps {
        if gap_class != Some(UnitClass::GraphOnly) {
            boundaries
                .entry(gap.parent)
                .or_default()
                .push((gap.locator.start_byte, gap.locator.end_byte));
        }
    }
    let key = |text: Option<&str>,
               class: UnitClass,
               start: u64,
               children: &[(u64, u64)]|
     -> Result<Option<OwnContentFingerprint>, BuildError<E>> {
        let Some(text) = text else { return Ok(None) };
        if class != UnitClass::Container {
            return Ok(Some(OwnContentFingerprint::from_unit_bytes(
                text.as_bytes(),
            )));
        }
        let ranges = children
            .iter()
            .map(|&(a, b)| {
                let a = a.checked_sub(start).and_then(|v| usize::try_from(v).ok());
                let b = b.checked_sub(start).and_then(|v| usize::try_from(v).ok());
                match (a, b) {
                    (Some(a), Some(b)) => Ok(a..b),
                    _ => Err(invalid("semantic child", start, start)),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(OwnContentFingerprint::from_container_bytes(
            text.as_bytes(),
            &ranges,
        )?))
    };
    let mut blocks = vec![None; parsed.blocks.len()];
    for i in (0..parsed.blocks.len()).rev() {
        let block = &parsed.blocks[i];
        let children = boundaries.remove(&Some(i)).unwrap_or_default();
        blocks[i] = key(
            block.content.as_deref(),
            classes[i],
            block.locator.start_byte,
            &children,
        )?;
        let parent = boundaries.entry(positions[i].parent).or_default();
        if classes[i] == UnitClass::GraphOnly {
            parent.extend(children);
        } else {
            parent.push((block.locator.start_byte, block.locator.end_byte));
        }
    }
    let file = key(
        parsed.content.as_deref(),
        file_class,
        0,
        &boundaries.remove(&None).unwrap_or_default(),
    )?;
    let gaps = parsed
        .gaps
        .iter()
        .map(|g| {
            key(
                g.content.as_deref(),
                gap_class.expect("nonempty gaps classified"),
                g.locator.start_byte,
                &[],
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sites = parsed
        .sites
        .iter()
        .map(|s| Some(OwnContentFingerprint::from_unit_bytes(s.content.as_bytes())))
        .collect();
    Ok(SourceKeys {
        file,
        blocks,
        gaps,
        sites,
    })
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
    /// slug its claimed slot owns, else the block's own
    /// current-name-derived candidate slug.
    stable_slug: String,
    /// `Some(owned_slug)` only if the slug this block's claimed slot owns
    /// differs from what its current name mints — the only case that mints a
    /// `renamed-to` alias edge.
    renamed_from: Option<String>,
    /// Whether `stable_slug` is a recorded prior slug this block claimed, as
    /// opposed to one minted fresh from its current name.
    claimed: bool,
}

/// The id segments of a child named `slug` under `parent_segments`: the ONE
/// place a declared name becomes an id segment, so a `/` inside a name never
/// splits the id (see [`hylla_model::escape_name_segment`]).
fn child_segments(parent_segments: &[String], slug: &str) -> Vec<String> {
    let mut segments = parent_segments.to_vec();
    segments.push(hylla_model::escape_name_segment(slug).into_owned());
    segments
}

/// Settles the final slug of every sibling under one parent so no two share
/// one.
///
/// A slug held by history outranks one minted fresh: a byte-for-byte unchanged
/// block keeps the slug it was recorded under first, then a rename claim keeps
/// the prior slug it claimed. Neither need equal what the block's CURRENT name
/// would mint — a rename keeps its old slug, and an upgraded parser can name
/// the same bytes differently — so a new block's own name can dedupe onto a
/// slug a sibling already holds. A fresh block therefore steps to the next
/// `-N` suffix no sibling holds. A claim or content slug that is itself already
/// held falls back to fresh the same way rather than collide.
///
/// Returns one [`SlotDecision`] per sibling. `claims` holds
/// [`resolve_unmatched_group`]'s decision for every sibling with no content
/// match.
fn settle_sibling_slugs<'n>(
    siblings: &[usize],
    content_matches: &[Option<String>],
    mut claims: HashMap<usize, SlotDecision>,
    candidate_slugs: &HashMap<usize, String>,
    base_name: impl Fn(usize) -> &'n str,
) -> HashMap<usize, SlotDecision> {
    let mut taken: HashSet<String> = HashSet::with_capacity(siblings.len());
    let mut settled: HashMap<usize, SlotDecision> = HashMap::with_capacity(siblings.len());
    let mut fresh: Vec<usize> = Vec::new();

    for &j in siblings {
        if let Some(slug) = &content_matches[j] {
            if taken.insert(slug.clone()) {
                settled.insert(
                    j,
                    SlotDecision {
                        stable_slug: slug.clone(),
                        renamed_from: None,
                        claimed: true,
                    },
                );
            } else {
                fresh.push(j);
            }
        }
    }
    for &j in siblings {
        if content_matches[j].is_some() {
            continue;
        }
        let decision = claims
            .remove(&j)
            .expect("resolve_unmatched_group decides every unmatched sibling");
        if decision.claimed && taken.insert(decision.stable_slug.clone()) {
            settled.insert(j, decision);
        } else {
            fresh.push(j);
        }
    }

    fresh.sort_unstable();
    for j in fresh {
        let candidate = &candidate_slugs[&j];
        let slug = if taken.contains(candidate) {
            (2u32..)
                .map(|n| format!("{}-{n}", base_name(j)))
                .find(|s| !taken.contains(s))
                .expect("an unbounded suffix range always has a free slug")
        } else {
            candidate.clone()
        };
        taken.insert(slug.clone());
        settled.insert(
            j,
            SlotDecision {
                stable_slug: slug,
                renamed_from: None,
                claimed: false,
            },
        );
    }
    settled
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
/// A member is matched on the NAME a slot recorded — the name its declaration
/// carried last, the closest thing to its current one — and a claim takes the
/// id the slot OWNS, which no rename changes.
///
/// `prior` is every slot the group recorded, not just the first
/// `members.len()`: a renamed declaration's slot may sit past them, behind an
/// unchanged or deleted sibling's, and an unseen slot is a rename lost or
/// claimed by the wrong member. A slot `taken` names a declaration this
/// ingest already resolved, and no member may claim it.
///
/// Returns the resolved [`SlotDecision`] per block index.
fn resolve_unmatched_group(
    members: &[(usize, String)],
    prior: &[RecordedSlot],
    taken: impl Fn(&RecordedSlot) -> bool,
) -> HashMap<usize, SlotDecision> {
    // Score every (member, live prior slot) pair. The live slots are gathered
    // first: a group with no recorded slot — every first ingest — scores
    // nothing, rather than walking every member past every empty slot.
    let live: Vec<(usize, &RecordedSlot)> = prior
        .iter()
        .enumerate()
        .filter(|(_, slot)| !taken(slot))
        .collect();
    let mut scored: Vec<(usize, usize, usize)> = Vec::new();
    for (member_pos, (_, candidate_slug)) in members.iter().enumerate() {
        for &(prior_ordinal, slot) in &live {
            scored.push((
                member_pos,
                prior_ordinal,
                prefix_similarity(candidate_slug, &slot.name),
            ));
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

    members
        .iter()
        .enumerate()
        .map(|(member_pos, (block_index, candidate_slug))| {
            let decision = match claim.get(&member_pos) {
                Some(&prior_ordinal) => {
                    let owns = prior[prior_ordinal].owns.clone();
                    let renamed_from = (owns != *candidate_slug).then(|| owns.clone());
                    SlotDecision {
                        stable_slug: owns,
                        renamed_from,
                        claimed: true,
                    }
                }
                None => SlotDecision {
                    stable_slug: candidate_slug.clone(),
                    renamed_from: None,
                    claimed: false,
                },
            };
            (*block_index, decision)
        })
        .collect()
}

/// One `(parent, kind)` group's slot state for this ingest: what the prior
/// ingest recorded, and which blocks changed.
struct SlotGroup<'k> {
    kind: &'k str,
    /// The blocks with no content match, in source order, each with the slug
    /// its current name mints.
    members: Vec<(usize, String)>,
    /// Every slot a prior ingest recorded, in ordinal order.
    prior: Vec<RecordedSlot>,
    /// The current names of the unchanged blocks.
    held: HashSet<String>,
}

impl SlotGroup<'_> {
    /// Every slot row this group writes for the next ingest.
    ///
    /// Each changed block records, at its own ordinal among `members`, the
    /// slug its current name mints beside the id it settled on, so a stable
    /// re-ingest under a new name still finds the id it owns. Then each
    /// `prior` slot an unchanged block still `held` is re-stated, packed right
    /// after: a re-ingest closes every row of a file it does not re-state, so
    /// without this an unchanged re-ingest would close the whole registry and
    /// a rename on the ingest after it would find no slot.
    ///
    /// A slot naming no current declaration is NOT carried: its declaration is
    /// gone, and a slot that outlived it would hand its identity to whatever
    /// unrelated declaration is added next. The slots are packed with no gap,
    /// which is what lets [`prior_slots`] stop at the first missing ordinal.
    fn slot_rows(
        &self,
        scope: &Scope,
        artifact: &ArtifactRef,
        parent_segments: &[String],
        settled: &HashMap<usize, SlotDecision>,
        version: Snapshot,
    ) -> Vec<Node> {
        let changed = self.members.iter().map(|(j, candidate_slug)| RecordedSlot {
            name: candidate_slug.clone(),
            owns: settled[j].stable_slug.clone(),
        });
        let carried = self
            .prior
            .iter()
            .filter(|slot| self.held.contains(&slot.name))
            .cloned();
        changed
            .chain(carried)
            .enumerate()
            .flat_map(|(ordinal, recorded)| {
                let slot = slot_ids(artifact, parent_segments, self.kind, ordinal);
                registry::rows(&slot, scope, &recorded, version)
            })
            .collect()
    }
}

/// The name-independent slot of the `ordinal`-th `kind` block under one
/// parent.
fn slot_ids(
    artifact: &ArtifactRef,
    parent_segments: &[String],
    kind: &str,
    ordinal: usize,
) -> SlotIds {
    SlotIds::new(artifact, parent_segments, &format!("#{kind}-{ordinal}"))
}

/// Every slot a prior ingest recorded for one `(parent, kind)` group, in
/// ordinal order.
///
/// Reading stops at the first missing ordinal because every ingest writes a
/// group's slots with no gap ([`SlotGroup::slot_rows`]), and a re-ingest
/// closes every slot it does not re-state.
async fn prior_slots<R: NodeLookup>(
    reader: &R,
    scope: &Scope,
    artifact: &ArtifactRef,
    parent_segments: &[String],
    kind: &str,
) -> Result<Vec<RecordedSlot>, R::Error> {
    let mut slots = Vec::new();
    for ordinal in 0.. {
        let slot = slot_ids(artifact, parent_segments, kind, ordinal);
        match registry::read(reader, scope, &slot).await? {
            Some(recorded) => slots.push(recorded),
            None => break,
        }
    }
    Ok(slots)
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
            split_label: None,
            structural_only: false,
            own_content_fingerprint: None,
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
            kind: decl_kind(&block.kind).into(),
            name: effective_name(&block.name).into(),
            locator: Some(block.locator.clone()),
            content: block.content.clone(),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
            own_content_fingerprint: None,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// The kind a declaration block of parser kind `block_kind` is stored under.
fn decl_kind(block_kind: &str) -> String {
    format!("code.{block_kind}")
}

/// The kind a tier-2 site of `family` ([`family_kind`]) is stored under.
fn site_kind(family: &str) -> String {
    format!("code.{family}")
}

/// Every kind [`CodeBuilder::build_file`] stores for `parsed`, spelled by the
/// same helpers the node constructors use, so the plan names what nodes carry.
/// Slot anchors are left out: bookkeeping, never summarized.
pub(crate) fn minted_kinds(parsed: &ParsedFile) -> MintedKinds {
    let mut kinds = MintedKinds::default();
    kinds.fixed.insert(hylla_model::node::SOURCE_FILE_KIND);
    kinds
        .declared
        .extend(parsed.blocks.iter().map(|block| decl_kind(&block.kind)));
    kinds.declared.extend(
        parsed
            .sites
            .iter()
            .map(|site| site_kind(family_kind(site.family))),
    );
    if !parsed.gaps.is_empty() {
        kinds.declared.insert(INTERSTITIAL_KIND.to_owned());
    }
    kinds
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
            kind: site_kind(family).into(),
            name: name.into(),
            locator: Some(site.locator.clone()),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
            own_content_fingerprint: None,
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
/// Runs over the WHOLE ingest output, BEFORE the split: a container still
/// carrying its bytes there would copy them into pieces that the children
/// below it already hold. Stripped first, it splits as a locator-only unit.
/// The split creates no new container — a piece's parent contained the unit it
/// replaced, with a span, so it was already one.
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
            split_label: None,
            structural_only: false,
            own_content_fingerprint: None,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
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

/// The deterministic per-file holder node id for a root-relative `file_path` —
/// mirrors [`CodeBuilder::build_file`]'s own `file_id` derivation so the
/// cross-file pass keys the SAME id the file node was minted under. An absolute
/// path here would tie the id to one checkout directory.
pub fn file_node_id(artifact: &ArtifactRef, file_path: &str) -> NodeId {
    NodeIdBuilder::new(artifact).segment(file_path).build()
}

#[cfg(test)]
mod content_anchor_bounds_tests {
    use camino::Utf8Path;
    use hylla_model::{ArtifactRef, SLOT_ANCHOR_KIND, Scope, Snapshot, evict_id_bounds};

    use super::{CodeBuilder, NodeId};
    use crate::parser::FileParser;
    use crate::pipeline::StorageNodeLookup;

    /// A first ingest's base: a real store holding nothing, so every slot
    /// resolves `New` — the state that makes the builder MINT anchors rather
    /// than reuse recorded ones.
    async fn fresh_store(artifact: &ArtifactRef) -> StorageNodeLookup {
        StorageNodeLookup::holding(&Scope::Artifact(artifact.clone()), Vec::new()).await
    }

    /// A minified data file nests hundreds of thousands of blocks under tens of
    /// thousands of parents. Grouping siblings per parent must cost one pass,
    /// never a scan of every block per parent (minutes at this size).
    #[tokio::test]
    async fn a_one_line_5_mb_json_builds_in_linear_time() {
        let mut src = String::from("{\"items\":[");
        let mut n = 0;
        while src.len() < 5 * 1024 * 1024 {
            if n > 0 {
                src.push(',');
            }
            src.push_str(&format!(
                "{{\"id\":{n},\"name\":\"n{n}\",\"tags\":[\"a\",\"b\"],\"meta\":{{\"k\":\"v{n}\"}}}}"
            ));
            n += 1;
        }
        src.push_str("]}");
        let parsed = FileParser::new()
            .parse_bytes(Utf8Path::new("big.json"), src.as_bytes())
            .unwrap();
        let artifact = ArtifactRef::new("github.com/me/big", "main").unwrap();

        let store = fresh_store(&artifact).await;
        let started = std::time::Instant::now();
        let out = CodeBuilder::new(
            &store,
            &hylla_settings::shipped_unit_rules()
                .unwrap()
                .into_iter()
                .find(|r| r.language() == parsed.lang.name().to_owned())
                .unwrap(),
        )
        .build_file(&artifact, Snapshot::committed(1).unwrap(), &parsed)
        .await
        .unwrap();
        let took = started.elapsed();
        assert!(out.nodes.len() > parsed.blocks.len());
        assert!(
            took < std::time::Duration::from_secs(60),
            "{} blocks built in {took:?}",
            parsed.blocks.len()
        );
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
        let store = fresh_store(&artifact).await;
        let out = CodeBuilder::new(
            &store,
            &hylla_settings::shipped_unit_rules()
                .unwrap()
                .into_iter()
                .find(|r| r.language() == parsed.lang.name().to_owned())
                .unwrap(),
        )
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
