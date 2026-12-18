//! Code builder: turns one [`ParsedFile`] into `hylla-model` nodes/edges —
//! a file node, one node per declaration block with `contains` edges
//! recovered from [`ids::nest`]'s containment tree. NO cross-file edge is
//! minted here or anywhere else in this crate from source text: cross-file
//! edges come from a language server (`crate::lsp`), and a language with no
//! server gets none rather than a guessed one.
//!
//! ## Identity: a declaration's id is its path
//!
//! A declaration's id is its parent's id plus the slug its current name
//! mints. Every sibling under one parent shares one [`SlugDeduper`] scope,
//! whatever its kind, so no two siblings share an id. A renamed declaration
//! therefore gets a new id: the old id is absent from the ingest and closes,
//! and the new one opens. Nothing is recorded to carry an id across a rename.

use std::collections::{HashMap, HashSet};

use hylla_model::{
    ArtifactRef, ConfidenceTier, ContainsSpan, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, SlugDeduper, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use bage::inspect::Tier2Family;

use crate::builder::ids::{self, BlockPos};
use crate::parser::{ParsedBlock, ParsedFile, ParsedGap, ParsedSite};
use crate::plan::MintedKinds;

/// Errors building a [`BuildOutput`] from a [`ParsedFile`].
#[derive(Debug, Error)]
pub enum BuildError {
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
    /// blocks, and one per tier-2 site.
    pub nodes: Vec<Node>,
    /// `contains` (structural, `EXTRACTED`; spanned when the child is a
    /// piece) and `annotates` edges only — no cross-file edge is minted from
    /// source text.
    pub edges: Vec<Edge>,
    /// Each declaration node's name start, where a language server is asked
    /// about it: inside the declaration's own bytes, or before them for a
    /// function expression named by its binding (`const f = () => …`), which
    /// a server places at that name. A pass that checks an answer against the
    /// declaration's bytes reads only a name inside them.
    pub name_starts: Vec<(NodeId, u64)>,
}

/// Builds graph content from parsed files. It reads no prior state: every
/// id is the declaration's path.
#[derive(Debug, Default)]
pub struct CodeBuilder;

impl CodeBuilder {
    /// Builds a `CodeBuilder`.
    pub fn new() -> Self {
        Self
    }

    /// Builds the file node, one node per declaration block, and containment
    /// edges for `parsed`. No cross-file edge is minted here; those come
    /// from a language server.
    ///
    /// # Errors
    /// [`BuildError::DuplicateNodeId`] if this file's own blocks resolve two
    /// nodes onto the same primary [`NodeId`] (an identity bug, never
    /// expected — see [`BuildError::DuplicateNodeId`]'s doc).
    pub fn build_file(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        parsed: &ParsedFile,
    ) -> Result<BuildOutput, BuildError> {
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

        let resolved_segments = resolve_block_segments(&file_segment, &parsed.blocks, &positions);
        let resolved_ids: Vec<NodeId> = resolved_segments
            .iter()
            .map(|segments| ids::build_id(artifact, segments))
            .collect();

        for (i, block) in parsed.blocks.iter().enumerate() {
            let parent_id = match positions[i].parent {
                Some(p) => &resolved_ids[p],
                None => &file_id,
            };
            let id = &resolved_ids[i];

            // A grammar reads a name inside the declaration's bytes, or before
            // them where a binding names a function expression.
            if let Some(at) = block.name_start.filter(|at| *at < block.locator.end_byte) {
                out.name_starts.push((id.clone(), at));
            }
            out.nodes
                .push(decl_node(id, &scope, block, block_ordinals[i], version));
            out.edges.push(contains_edge(
                parent_id,
                id,
                &scope,
                version,
                Some(span_of(&block.locator, block_ordinals[i])),
            ));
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
            out.nodes.push(interstitial_node(
                &id,
                &scope,
                gap,
                gap_ordinals[g],
                version,
            ));
            out.edges.push(contains_edge(
                parent_id,
                &id,
                &scope,
                version,
                Some(span_of(&gap.locator, gap_ordinals[g])),
            ));
        }

        // Tier-2 analysis-substrate sites. One node per
        // bage `tier2_sites` site, kind `code.<Family>` (canonical taxonomy;
        // eligibility reads it as the declared snake_case family, which the
        // shipped unit rules class `graph_only`), contained by its innermost
        // enclosing tier-1 decl (or the file node when no decl encloses it).
        //
        // Identity is DETERMINISTIC + DISPOSABLE: (enclosing decl segments +
        // family + intra-(parent, family) ordinal). Sites are re-derived every
        // parse and never carried across edits; the deterministic id lets a
        // forward-only re-ingest close the prior window + mint fresh via the
        // same identity triple. Tier-2 nodes deliberately get NEITHER
        // `imports` NOR LLM edges — three-tier sourcing routes those to
        // tier-1 decls only.
        let mut tier2_ordinals: HashMap<(Option<usize>, &'static str), u32> = HashMap::new();
        for site in &parsed.sites {
            let enclosing = innermost_enclosing_block(
                &parsed.blocks,
                site.locator.start_byte,
                site.locator.end_byte,
            );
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

        // Defense in depth against an identity bug minting one id twice:
        // reject rather than let a downstream `apply` upsert silently last-write-win two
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

/// The id segments [`CodeBuilder::build_file`] mints for each of `blocks`,
/// from the file segment down, in `blocks` order. A slug depends on every
/// earlier sibling under the same parent, so the whole file is resolved in
/// one pass.
fn resolve_block_segments(
    file_segment: &str,
    blocks: &[ParsedBlock],
    positions: &[BlockPos],
) -> Vec<Vec<String>> {
    let root = [file_segment.to_owned()];
    let mut resolved: Vec<Vec<String>> = Vec::with_capacity(blocks.len());
    let mut dedup = SlugDeduper::new();
    // Each parent's dedup scope key, built once, when its first child asks
    // for it.
    let mut child_scopes: Vec<Option<String>> = Vec::with_capacity(blocks.len());
    for (block, pos) in blocks.iter().zip(positions) {
        let parent_segments: &[String] = match pos.parent {
            Some(p) => &resolved[p],
            None => &root,
        };
        // Scoped by parent path ONLY, deliberately NOT also by `block.kind`:
        // a `NodeId` carries no kind marker, so `struct Foo` and `impl Foo`
        // under one parent must be deduped against EACH OTHER or both mint
        // `Foo` and collide.
        let scope_key: &str = match pos.parent {
            Some(p) => child_scopes[p].get_or_insert_with(|| parent_segments.join("/")),
            None => file_segment,
        };
        let slug = dedup.next(scope_key, effective_name(&block.name));
        let own_segments = child_segments(parent_segments, &slug);
        resolved.push(own_segments);
        child_scopes.push(None);
    }
    resolved
}

/// The symbol chain at byte `at` of `parsed`: the id segments
/// [`CodeBuilder::build_file`] mints below the file segment for the innermost
/// declaration holding `at`, escaped and deduplicated as there. `None` when
/// no declaration holds `at`.
///
/// A piece split from that declaration carries the same chain with its
/// ordinal on the last segment; the split size is not in `parsed`, so this
/// answers the declaration.
pub fn symbol_chain_at(parsed: &ParsedFile, at: u64) -> Option<Vec<String>> {
    let block = innermost_enclosing_block(&parsed.blocks, at, at.saturating_add(1))?;
    let positions = ids::nest(&parsed.blocks);
    let mut segments =
        resolve_block_segments(parsed.file_path.as_str(), &parsed.blocks, &positions)
            .swap_remove(block);
    segments.remove(0);
    Some(segments)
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

/// The id segments of a child named `slug` under `parent_segments`: the ONE
/// place a declared name becomes an id segment, so a `/` inside a name never
/// splits the id (see [`hylla_model::escape_name_segment`]).
fn child_segments(parent_segments: &[String], slug: &str) -> Vec<String> {
    let mut segments = parent_segments.to_vec();
    segments.push(hylla_model::escape_name_segment(slug).into_owned());
    segments
}

/// Builds the per-file holder node: the root of the file's ordered piece
/// edges, whose span offsets are file-relative and so cannot hang from a
/// container spanning two files.
///
/// Its kind sits OUTSIDE the `code.` namespace because a code node is a
/// language unit and a file is not one in any language.
///
/// `content` is the whole-file source text, but survives [`strip_container_content`]
/// only when the file has no pieces — a file WITH pieces holds its bytes in
/// them and addresses its own region through `locator`.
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
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
        position: None,
    }
}

/// Builds one declaration node. `content` = the EXACT source slice of the
/// block's locator byte range (`ParsedBlock::content`). Identity is the
/// declaration's path and never reads this field. `position` is the span
/// ordinal of the `contains` edge into it.
fn decl_node(
    id: &NodeId,
    scope: &Scope,
    block: &crate::parser::ParsedBlock,
    position: u32,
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
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
        position: Some(position),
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
/// encloses `start..end`, or `None` when no decl encloses it (a top-level
/// statement — then contained by the file node). Blocks are well-nested, so "innermost"
/// is the enclosing block with the greatest `start_byte` (deepest); an exact
/// `start_byte` tie breaks to the smaller `end_byte`. NEVER by source order —
/// enclosure is a pure byte-range fact, order-independent.
fn innermost_enclosing_block(blocks: &[ParsedBlock], s: u64, e: u64) -> Option<usize> {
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
/// would store the same bytes twice. Identity is disposable, keyed only on the
/// deterministic id built by the caller.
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
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
        position: None,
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
/// keeping a copy here would store them twice.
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
/// its run, so the file reproduces from its leaves. `position` is the span
/// ordinal of the `contains` edge into it.
fn interstitial_node(
    id: &NodeId,
    scope: &Scope,
    gap: &ParsedGap,
    position: u32,
    version: Snapshot,
) -> Node {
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
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
        position: Some(position),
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
mod build_bounds_tests {
    use camino::Utf8Path;
    use hylla_model::{ArtifactRef, SLOT_ANCHOR_KIND, Snapshot, evict_id_bounds};

    use super::CodeBuilder;
    use crate::parser::FileParser;

    /// A minified data file nests hundreds of thousands of blocks under tens of
    /// thousands of parents. Grouping siblings per parent must cost one pass,
    /// never a scan of every block per parent (minutes at this size).
    #[test]
    fn a_one_line_5_mb_json_builds_in_linear_time() {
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

        let started = std::time::Instant::now();
        let out = CodeBuilder::new()
            .build_file(&artifact, Snapshot::committed(1).unwrap(), &parsed)
            .unwrap();
        let took = started.elapsed();
        assert!(out.nodes.len() > parsed.blocks.len());
        assert!(
            took < std::time::Duration::from_secs(60),
            "{} blocks built in {took:?}",
            parsed.blocks.len()
        );
    }

    /// The join between minting and eviction: every id the builder EMITS
    /// below the file node falls inside the bounds its file evicts under,
    /// and none is a slot row. Asserted on real builder output, never by
    /// comparing two spellings of the prefix, which stays green when both are
    /// wrong together.
    #[test]
    fn emitted_ids_fall_inside_the_evict_bounds_of_their_file_and_none_is_a_slot_row() {
        let parsed = FileParser::new()
            .parse_bytes(
                Utf8Path::new("anchors.rs"),
                b"fn alpha() {}\nstruct Beta;\nimpl Beta {\n    fn gamma() {}\n}\n",
            )
            .unwrap();
        let artifact = ArtifactRef::new("github.com/me/anchors", "main").unwrap();
        let out = CodeBuilder::new()
            .build_file(&artifact, Snapshot::committed(1).unwrap(), &parsed)
            .unwrap();

        let bounds = evict_id_bounds(&artifact, &parsed.file_path);
        assert!(out.nodes.len() > 1, "{:?}", out.nodes);
        for node in &out.nodes {
            assert_ne!(node.core.kind, SLOT_ANCHOR_KIND, "{}", node.core.id);
            let id = node.core.id.as_str().to_owned();
            assert!(
                id == bounds.exact_primary.as_str() || bounds.primary_children.contains(&id),
                "{id} escapes the eviction bounds {:?}",
                bounds.primary_children
            );
        }
    }
}

#[cfg(test)]
mod position_tests {
    use std::collections::HashMap;

    use camino::Utf8Path;
    use hylla_model::{ArtifactRef, EdgeFamily, NodeId, Snapshot};

    use super::CodeBuilder;

    /// Every node a spanned `contains` edge reaches holds that edge's ordinal
    /// as its position; every other node (the file, a tier-2 site) holds none.
    #[test]
    fn the_builder_gives_each_piece_its_contains_ordinal_as_its_position() {
        let cases = [
            (
                "lib.rs",
                "use std::fmt;\n\nstruct S;\n\nimpl S {\n    fn a(&self) {\n        for _ in 0..2 {}\n    }\n\n    fn b(&self) {}\n}\n\nfn f() {}\n",
            ),
            (
                "m.py",
                "import os\n\nclass A:\n    def m(self):\n        pass\n\n    def n(self):\n        pass\n\n\ndef g():\n    pass\n",
            ),
            (
                "m.ts",
                "import x from 'x';\n\nexport class C {\n  m(): void {}\n\n  n(): void {}\n}\n\nexport function f() {}\n",
            ),
        ];
        let artifact = ArtifactRef::new("github.com/me/places", "main").expect("artifact");
        for (path, src) in cases {
            let parsed = crate::testing::shipped_parser()
                .parse_bytes(Utf8Path::new(path), src.as_bytes())
                .expect("parse");
            let out = CodeBuilder::new()
                .build_file(
                    &artifact,
                    Snapshot::committed(1).expect("snapshot"),
                    &parsed,
                )
                .expect("build");
            let ordinal_into: HashMap<&NodeId, u32> = out
                .edges
                .iter()
                .filter(|e| e.edge_family == EdgeFamily::Contains)
                .filter_map(|e| e.span.as_ref().map(|s| (&e.to, s.ordinal)))
                .collect();
            assert!(
                ordinal_into.values().any(|ordinal| *ordinal > 0),
                "{path}: a container holds several pieces"
            );
            for node in &out.nodes {
                assert_eq!(
                    node.position,
                    ordinal_into.get(&node.core.id).copied(),
                    "{path}: {} ({})",
                    node.core.id,
                    node.core.kind
                );
            }
            let file = out
                .nodes
                .iter()
                .find(|n| n.core.kind == hylla_model::node::SOURCE_FILE_KIND)
                .expect("a file node");
            assert_eq!(file.position, None, "{path}: the file is in no container");
        }
    }
}

#[cfg(test)]
mod item_identity_tests {
    use camino::Utf8Path;
    use hylla_model::{ArtifactRef, Node, Snapshot};

    use super::CodeBuilder;
    use crate::parser::{FileParser, ParsedFile};

    /// Declaration ids as (kind, id), sorted.
    type DeclIds = Vec<(String, String)>;

    /// Every declaration node of `out` as (kind, id), sorted.
    fn decl_ids(nodes: &[Node]) -> DeclIds {
        let mut ids: Vec<(String, String)> = nodes
            .iter()
            .filter(|n| n.core.kind.as_str().starts_with("code.") && n.core.locator.is_some())
            .filter(|n| !n.core.kind.as_str().ends_with(".interstitial"))
            .map(|n| (n.core.kind.to_string(), n.core.id.to_string()))
            .collect();
        ids.sort();
        ids
    }

    /// Builds `v1`, then `v2`, as two ingests do; returns both builds'
    /// declaration ids.
    fn ingest_twice(v1: &ParsedFile, v2: &ParsedFile) -> (DeclIds, DeclIds) {
        let artifact = ArtifactRef::new("github.com/me/items", "main").expect("artifact");
        let first = CodeBuilder::new()
            .build_file(&artifact, Snapshot::committed(1).expect("snapshot"), v1)
            .expect("build v1");
        let second = CodeBuilder::new()
            .build_file(&artifact, Snapshot::committed(2).expect("snapshot"), v2)
            .expect("build v2");
        (decl_ids(&first.nodes), decl_ids(&second.nodes))
    }

    fn parse(path: &str, src: &str) -> ParsedFile {
        crate::testing::shipped_parser()
            .parse_bytes(Utf8Path::new(path), src.as_bytes())
            .expect("parse")
    }

    /// A store ingested while every block stood alone keeps its items' ids
    /// when they take in the block above them: each id is the item's path,
    /// which the widened bytes do not change. The attribute nodes are gone.
    #[test]
    fn items_keep_their_ids_when_they_take_in_the_block_above() {
        let cases = [
            (
                "lib.rs",
                "/// A thing.\n#[derive(Debug)]\npub struct S {\n    #[allow(dead_code)]\n    a: u8,\n}\n\nimpl S {\n    /// Makes one.\n    #[inline]\n    pub fn new() -> Self {\n        S { a: 0 }\n    }\n}\n\n#[test]\nfn f() {}\n",
            ),
            (
                "m.py",
                "# A note.\nclass A:\n    # m does.\n    def m(self):\n        pass\n\n\n# g does.\ndef g():\n    pass\n",
            ),
            (
                "m.ts",
                "/** C. */\nexport class C {\n  /** m. */\n  m(): void {}\n}\n\n// f.\nexport function f() {}\n",
            ),
        ];
        for (path, src) in cases {
            let outline = FileParser::new()
                .parse_outline_only(Utf8Path::new(path), src.as_bytes())
                .expect("parse");
            let items = parse(path, src);
            assert_ne!(
                outline
                    .blocks
                    .iter()
                    .map(|b| &b.locator)
                    .collect::<Vec<_>>(),
                items.blocks.iter().map(|b| &b.locator).collect::<Vec<_>>(),
                "{path}: the items widen"
            );
            let (before, after) = ingest_twice(&outline, &items);
            let expected: Vec<(String, String)> = before
                .into_iter()
                .filter(|(kind, _)| kind != "code.attribute_item")
                .collect();
            assert_eq!(after, expected, "{path}");
        }
    }

    /// A store cut while a decorated Python definition was a node of its own
    /// holds the definition under it (`m.py/g/g`). The definition now takes
    /// the decorator's bytes and sits under the file (`m.py/g`), and what it
    /// holds moves with it: the one change the developer accepted. After it,
    /// removing or adding the decorator keeps every id.
    #[test]
    fn a_decorated_python_definition_moves_up_once_and_then_keeps_its_ids() {
        let decorated = "@cache\ndef g():\n    class Inner:\n        pass\n";
        let plain = "def g():\n    class Inner:\n        pass\n";
        let pair = |kind: &str, path: &str| {
            (
                format!("code.{kind}"),
                format!("github.com/me/items@main/{path}"),
            )
        };
        let outline = FileParser::new()
            .parse_outline_only(Utf8Path::new("m.py"), decorated.as_bytes())
            .expect("parse");
        let (before, after) = ingest_twice(&outline, &parse("m.py", decorated));
        assert_eq!(
            before,
            [
                pair("class_definition", "m.py/g/g/Inner"),
                pair("decorated_definition", "m.py/g"),
                pair("function_definition", "m.py/g/g"),
            ],
            "the store cut before"
        );
        assert_eq!(
            after,
            [
                pair("class_definition", "m.py/g/Inner"),
                pair("function_definition", "m.py/g"),
            ],
            "the one change accepted"
        );
        for (from, to) in [(decorated, plain), (plain, decorated)] {
            let (before, after) = ingest_twice(&parse("m.py", from), &parse("m.py", to));
            assert_eq!(after, before, "{from:?} to {to:?}");
        }
    }

    /// A decorator added to a Python class and its method is part of each:
    /// neither is re-identified, and no holder node appears.
    #[test]
    fn adding_a_python_decorator_keeps_the_class_and_method_ids() {
        let plain = "class A:\n    def m(self):\n        pass\n\ndef g():\n    pass\n";
        let decorated = "@dataclass\nclass A:\n    @staticmethod\n    def m():\n        pass\n\n@cache\ndef g():\n    pass\n";
        let (before, after) = ingest_twice(&parse("m.py", plain), &parse("m.py", decorated));
        assert_eq!(after, before);
    }
}

#[cfg(test)]
mod symbol_chain_tests {
    use std::collections::HashSet;

    use camino::Utf8Path;
    use hylla_model::{ArtifactRef, Node, Snapshot};

    use super::{CodeBuilder, decl_kind, symbol_chain_at};
    use crate::builder::ids;
    use crate::parser::ParsedFile;

    fn parse(path: &str, src: &str) -> ParsedFile {
        crate::testing::shipped_parser()
            .parse_bytes(Utf8Path::new(path), src.as_bytes())
            .expect("parse")
    }

    fn offset(src: &str, needle: &str) -> u64 {
        u64::try_from(src.find(needle).expect(needle)).expect("offset fits in u64")
    }

    /// The declaration node `build_file` minted that holds byte `at` most
    /// tightly: the latest start, then the earliest end.
    fn innermost_minted<'a>(decls: &[&'a Node], at: u64) -> Option<&'a Node> {
        decls
            .iter()
            .copied()
            .filter(|n| {
                let l = n.core.locator.as_ref().expect("a declaration is located");
                l.start_byte <= at && at < l.end_byte
            })
            .max_by(|a, b| {
                let (a, b) = (a.core.locator.as_ref(), b.core.locator.as_ref());
                let (a, b) = (a.expect("located"), b.expect("located"));
                a.start_byte
                    .cmp(&b.start_byte)
                    .then(b.end_byte.cmp(&a.end_byte))
            })
    }

    /// At every byte of each file, and past its end, the chain rebuilds the id
    /// the builder minted for the innermost declaration there, and is `None`
    /// where the builder minted none.
    #[test]
    fn the_chain_at_every_byte_rebuilds_the_id_the_builder_minted_there() {
        let cases = [
            (
                "lib.rs",
                "mod outer {\n    fn inner() {}\n}\n\nstruct S;\n\nimpl S {\n    fn m(&self) {}\n}\n\nimpl Foo for S {\n    fn m(&self) {}\n}\n\nmod tests {\n    use super::*;\n}\n",
            ),
            (
                "m.py",
                "# A note.\nclass A:\n    def m(self):\n        pass\n\n    def m(self):\n        pass\n\n\n@cache\ndef g():\n    class Inner:\n        pass\n",
            ),
            (
                "m.ts",
                "/** C. */\nexport class C {\n  /** m. */\n  m(): void {}\n}\n\nexport function f() {\n  const g = () => 1;\n}\n",
            ),
            (
                "data.json",
                "{\"a/b\": {\"c\": 1}, \"d\": [1, {\"e\": 2}]}\n",
            ),
        ];
        let artifact = ArtifactRef::new("github.com/me/chains", "main").expect("artifact");
        for (path, src) in cases {
            let parsed = parse(path, src);
            let out = CodeBuilder::new()
                .build_file(
                    &artifact,
                    Snapshot::committed(1).expect("snapshot"),
                    &parsed,
                )
                .expect("build");
            let block_places: HashSet<(String, u64, u64)> = parsed
                .blocks
                .iter()
                .map(|b| (decl_kind(&b.kind), b.locator.start_byte, b.locator.end_byte))
                .collect();
            let decls: Vec<&Node> = out
                .nodes
                .iter()
                .filter(|n| {
                    n.core.locator.as_ref().is_some_and(|l| {
                        block_places.contains(&(n.core.kind.to_string(), l.start_byte, l.end_byte))
                    })
                })
                .collect();
            assert_eq!(
                decls.len(),
                parsed.blocks.len(),
                "{path}: one node per block"
            );

            let mut hit: HashSet<&str> = HashSet::new();
            let end = u64::try_from(src.len()).expect("len fits in u64");
            for at in (0..=end + 2).chain([u64::MAX]) {
                let chain = symbol_chain_at(&parsed, at);
                match (innermost_minted(&decls, at), chain) {
                    (None, None) => {}
                    (Some(node), Some(chain)) => {
                        let mut segments = vec![parsed.file_path.as_str().to_owned()];
                        segments.extend(chain);
                        assert_eq!(
                            ids::build_id(&artifact, &segments),
                            node.core.id,
                            "{path} at byte {at}"
                        );
                        hit.insert(node.core.id.as_str());
                    }
                    (expected, got) => panic!(
                        "{path} at byte {at}: minted {:?}, chain {got:?}",
                        expected.map(|n| &n.core.id)
                    ),
                }
            }
            assert!(!hit.is_empty(), "{path}: some byte lies in a declaration");
        }
    }

    /// Named places read as the chain a reader expects: nesting, siblings
    /// deduplicated across kinds, a nameless declaration, a `/` in a name.
    #[test]
    fn named_places_give_their_chains() {
        let rust = "mod outer {\n    fn inner() {}\n}\n\nstruct S;\n\nimpl S {\n    fn m(&self) {}\n}\n\nimpl Foo for S {\n    fn n(&self) {}\n}\n\nmod tests {\n    use super::*;\n}\n";
        let python = "class A:\n    def m(self):\n        pass\n";
        let cases: [(&str, &str, u64, Option<&[&str]>); 9] = [
            (
                "lib.rs",
                rust,
                offset(rust, "inner"),
                Some(&["outer", "inner"]),
            ),
            ("lib.rs", rust, offset(rust, "struct S"), Some(&["S"])),
            ("lib.rs", rust, offset(rust, "fn m"), Some(&["S-2", "m"])),
            (
                "lib.rs",
                rust,
                offset(rust, "fn n"),
                Some(&["<S as Foo>", "n"]),
            ),
            (
                "lib.rs",
                rust,
                offset(rust, "use super"),
                Some(&["tests", "anonymous"]),
            ),
            ("lib.rs", rust, offset(rust, "\n\nstruct") + 1, None),
            (
                "lib.rs",
                rust,
                u64::try_from(rust.len()).expect("len") + 5,
                None,
            ),
            ("m.py", python, offset(python, "pass"), Some(&["A", "m"])),
            ("empty.rs", "", 0, None),
        ];
        for (path, src, at, expected) in cases {
            let parsed = parse(path, src);
            let expected = expected.map(|e| e.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
            assert_eq!(
                symbol_chain_at(&parsed, at),
                expected,
                "{path} at byte {at}"
            );
        }
    }
}
