//! Parser port: one tree-sitter parse per file through
//! `bage::inspect::open_bytes`, read into the typed [`ParsedFile`] and
//! [`FileFacts`] every other `hylla-ingest` module consumes.
//!
//! Every surface — placed blocks, tier-2 sites, import/export facts, scopes,
//! re-export sites — reads the SAME tree, so a file is never parsed twice and
//! node content and cross-file facts can never come from different bytes.
//! Block positions come from the tree's own points; the positions bage does
//! not place (sites, the runs between blocks) come from one
//! `bage::region::LineIndex` per file, so no position costs a scan of the
//! text.
//!
//! `Lang::for_path` is TOTAL (anything without a registered grammar resolves
//! to `Lang::Text`), so [`FileParser::parse_bytes`] never fails because of an
//! unrecognized extension — every byte-addressable file parses, worst case
//! into the line-per-block text fallback.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::inspect::{
    self, ExportFact, Facts, ImportFact, InspectError, OpenedFile, PlacedBlock, ScopeTree, Scopes,
    Tier2Family,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use bage::parser::{Lang, Node as SyntaxNode, ParseError, Point};
use bage::region::{LineIndex, hash_region};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{HashHex, Locator, LocatorError, ReExportRule, UnitRules};
use thiserror::Error;

/// Errors parsing a single file into a [`ParsedFile`].
#[derive(Debug, Error)]
pub enum ParseFileError {
    /// The file could not be read off disk (permissions, vanished mid-walk,
    /// etc.) — never silently skipped, always surfaced to the caller.
    #[error("read {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// `bage::parser::Adapter::parse` failed for the routed [`Lang`].
    #[error("parse {path} ({lang}): {source}")]
    Parse {
        path: Utf8PathBuf,
        lang: Lang,
        #[source]
        source: ParseError,
    },
    /// bage refused to open the bytes for a reason other than the parse.
    #[error("open {path}: {source}")]
    Open {
        path: Utf8PathBuf,
        #[source]
        source: Box<InspectError>,
    },
    /// A block's byte/line range from bage was internally inconsistent
    /// (`end < start`) — this would indicate a bage regression, not bad
    /// input, so it is surfaced rather than silently dropped.
    #[error("locator for block {kind:?} {name:?} in {path}: {source}")]
    Locator {
        path: Utf8PathBuf,
        kind: String,
        name: String,
        #[source]
        source: LocatorError,
    },
    /// A block's `[start_byte, end_byte)` range did not fall on UTF-8
    /// character boundaries within the file text (would `panic!` on a raw
    /// `str` index). bage node ranges always align to boundaries, so this
    /// signals a bage regression — surfaced rather than panicking.
    #[error("block {kind:?} {name:?} range [{start_byte}, {end_byte}) off char boundary in {path}")]
    BlockSlice {
        path: Utf8PathBuf,
        kind: String,
        name: String,
        start_byte: usize,
        end_byte: usize,
    },
    /// Two blocks under one container overlap, or a block runs past its
    /// container's end, so no ordered cut of the container's bytes exists.
    #[error(
        "blocks in {path} do not nest: [{first_start}, {first_end}) and \
         [{second_start}, {second_end}) overlap"
    )]
    BlocksOverlap {
        path: Utf8PathBuf,
        first_start: u64,
        first_end: u64,
        second_start: u64,
        second_end: u64,
    },
}

/// One declaration-level block of a parsed file: the grammar node kind
/// (`"function_item"`, `"pair"`, `"line"` for the text fallback, ...), its
/// best-effort name, and the full locator bundle (byte/line range +
/// region/file hashes) needed to ground a graph node or a later GDD edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBlock {
    /// The grammar node kind, or bage's fallback markers (`"line"`/`"range"`).
    pub kind: String,
    /// The declared identifier, best-effort; empty when bage found none.
    pub name: String,
    /// Byte/line range + region/file hashes anchoring this block.
    pub locator: Locator,
    /// The EXACT source slice this block's locator byte range covers
    /// (`text[start_byte..end_byte]`) — grounds `NodeCore.content` for the
    /// decl node.
    /// Byte-for-byte the file source, never normalized/lossy. `None` iff the
    /// file is not valid UTF-8 (bage still hashes/parses raw bytes, but no
    /// lossless `String` slice exists — absence, NOT a lossy substitution).
    pub content: Option<String>,
    /// First byte of the grammar node the name was read from — where a
    /// language server is asked about this declaration. `None` when the name
    /// is empty or no single node spells it.
    pub name_start: Option<u64>,
}

/// One tier-2 analysis-substrate site (bage `tier2_sites`): a
/// resource/control-flow signal — allocation, resource
/// acquire/release, early return, panic, defer, spawn, lock acquire/release —
/// selected over the SAME parse tree as [`ParsedBlock`] but from a SEPARATE
/// surface so the tier-1 declaration outline stays byte-identical.
///
/// Unlike [`ParsedBlock`], a site's id holds no name of its own: sites are
/// DISPOSABLE (re-derived every parse), so the code builder mints a
/// deterministic id from (enclosing decl, family, intra-parent ordinal)
/// alone. Overlap is
/// intentional (a Go `defer f.Close()` is BOTH a `Defer` and a
/// `ResourceRelease` site).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSite {
    /// The classified tier-2 family (canonical taxonomy, NOT the raw grammar
    /// kind) — the code builder mints kind `code.<Family>` from this so it
    /// lands in the enrichment substrate denylist.
    pub family: Tier2Family,
    /// The grammar node kind that produced the site (`call_expression`,
    /// `return_expression`, …), kept for provenance/debugging; identity keys
    /// on `family`, never this raw kind.
    pub kind: String,
    /// Best-effort call target / first named child (`File::open`, `drop`);
    /// empty for a bare statement form (`return;`).
    pub name: String,
    /// Full locator (byte/line range + region/file hashes) grounding the site
    /// node — columns derived here (bage `Site` carries only byte offsets +
    /// lines), file hashes shared with the parent file.
    pub locator: Locator,
    /// EXACT source slice of the site's byte range. bage emits `content`
    /// byte-for-byte the source and SKIPS any OOB/non-UTF-8 site wholesale, so
    /// this is always a lossless, in-bounds substring of the enclosing decl's
    /// own content.
    pub content: String,
}

/// One run of bytes between the declaration blocks of a container — imports,
/// comments, punctuation, blank lines. With the blocks themselves these tile
/// every container that has blocks, so every byte of the file sits in exactly
/// one leaf piece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedGap {
    /// Index of the containing block in [`ParsedFile::blocks`], or `None`
    /// when the file itself is the container.
    pub parent: Option<usize>,
    /// Byte/line range + region/file hashes of the run.
    pub locator: Locator,
    /// EXACT source slice of the run; `None` iff the file is not UTF-8.
    pub content: Option<String>,
}

/// The result of parsing one file: its routed language, the whole-file
/// hashes (raw + normalized — the GDD drift-classification pair), every
/// declaration-level block bage's outline found, and every tier-2 site bage's
/// analysis substrate classified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFile {
    /// Repo-relative path that was parsed.
    pub file_path: Utf8PathBuf,
    /// The language [`Lang::for_path`] routed this file to.
    pub lang: Lang,
    /// Whole-file hash of the raw bytes as read from disk.
    pub file_raw_hash: HashHex,
    /// Whole-file hash of the bage-normalized bytes (CRLF/BOM/trailing
    /// whitespace stripped) — differs from `file_raw_hash` exactly when the
    /// file has whitespace-only drift.
    pub file_norm_hash: HashHex,
    /// Declaration-level blocks in source order.
    pub blocks: Vec<ParsedBlock>,
    /// Tier-2 analysis-substrate sites in source order (empty for an opt-out
    /// language or the grammar-free text fallback — a valid absence, never an
    /// error, per bage's tier-2 contract).
    pub sites: Vec<ParsedSite>,
    /// The whole-file source text (byte-for-byte the bytes read from disk).
    /// `None` iff the file is not valid UTF-8 (see [`ParsedBlock::content`]).
    pub content: Option<String>,
    /// The file's own `[0, len)` region. The holder node is a LOCATED region
    /// like any piece, which is what lets a reader address its bytes without
    /// a second copy of them and what lets a data file whose
    /// unit IS the file resolve its embedding input from the range.
    /// `None` iff the file is not valid UTF-8: there is then no text region
    /// to address, and the holder keeps the locator-less shape that marks it
    /// unembeddable.
    pub locator: Option<Locator>,
    /// Runs between blocks, per container, in source order; empty when the
    /// file has no blocks (the file is then its own single piece).
    pub gaps: Vec<ParsedGap>,
}

/// One file's cross-file linkage FACTS (bage `extract_facts`): the
/// structured import/re-export/export constructs the corpus-level imports pass
/// joins into real `imports` edges. A SEPARATE surface from [`ParsedBlock`]
/// (tier-1 outline) and [`ParsedSite`] (tier-2 substrate) so the anchored node
/// contract stays byte-identical; facts are DISPOSABLE (re-derived per parse,
/// never anchored) so this carries no locator/identity.
///
/// `file_path` is root-relative (the same string [`ParsedFile::file_path`] and
/// the code builder's file-node id key on), which is also the space the imports
/// resolver works in. `lang` is retained so the pass can pick the resolver's
/// per-language rules without re-routing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLinkage {
    /// Root-relative path (matches [`ParsedFile::file_path`] / the file-node id key).
    pub file_path: Utf8PathBuf,
    /// The language whose module-resolution rules apply to these facts.
    pub lang: Lang,
    /// Import constructs (`use`/`import`/`from`), source-order.
    pub imports: Vec<ImportFact>,
    /// Export constructs (Rust `pub`, TS `export`), source-order; empty for
    /// Python/Go (no syntactic export construct) — a valid absence, never an
    /// error.
    pub exports: Vec<ExportFact>,
}

/// One file's cross-file extraction bundle: the import/export [`FileLinkage`]
/// FACTS the `imports` pass joins into edges, PLUS the lexical
/// [`ScopeTree`] (occurrences + typed resolutions) the `references` pass
/// joins into decl→decl edges. Both are DISPOSABLE bage surfaces re-derived per
/// parse (never anchored), read off the same tree as the file's [`ParsedFile`]
/// by [`FileParser::parse_with_facts`]. `scopes`
/// is `None` for a language bage has no scope model for (`Scopes::Unsupported`)
/// — a typed absence the reference pass branches on, never an empty tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    /// Import/export/re-export FACTS (bage `extract_facts`).
    pub linkage: FileLinkage,
    /// Lexical scope tree: per-scope bindings + resolved value-identifier
    /// occurrences (bage `extract_scopes`). `None` = unsupported language.
    pub scopes: Option<ScopeTree>,
    /// Rust and TypeScript named and tuple field types, in the same scope arena as values.
    pub field_types: Vec<inspect::TypeOccurrence>,
    /// Every statement the language's declared rule reads as a re-export, in
    /// source order; empty when no rule is declared for the language.
    pub re_exports: Vec<ReExportSite>,
    /// Byte span of the arguments of each macro call, in source order: a
    /// server expands a call once before it answers any question about a name
    /// inside it, so the imports pass asks one such name first.
    pub macro_calls: Vec<std::ops::Range<usize>>,
}

/// The grammar node of a macro call, and the node of the arguments it holds,
/// in Rust's grammar.
const MACRO_CALL: &str = "macro_invocation";
const MACRO_ARGUMENTS: &str = "token_tree";

/// The span of the arguments of every macro call under `root`, in source
/// order; none outside Rust, whose grammar alone has macro calls. A call's
/// arguments are tokens, never a nested call node, so the spans never
/// overlap. The walk keeps its own stack, so a deep tree cannot overflow it.
fn macro_calls(lang: Lang, root: &SyntaxNode) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    if lang != Lang::Rust {
        return out;
    }
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.named && node.kind == MACRO_CALL {
            if let Some(arguments) = node
                .children
                .iter()
                .rfind(|child| child.named && child.kind == MACRO_ARGUMENTS)
            {
                out.push(arguments.start_byte..arguments.end_byte);
            }
            continue;
        }
        stack.extend(node.children.iter().rev());
    }
    out
}

/// One re-exporting statement: where it sits, and each name inside it a
/// language server is asked to place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReExportSite {
    /// The statement's first byte: what decides which declaration re-exports.
    pub start_byte: usize,
    /// One past the statement's last byte: an answer inside the statement
    /// places the name nowhere.
    pub end_byte: usize,
    /// Byte span of each node of a declared name kind inside the statement.
    pub names: Vec<std::ops::Range<usize>>,
}

/// Every statement `rule` reads as a re-export in `path`, in source order.
/// A statement is not searched for nested statements: none of the declared
/// grammars nests one re-export inside another.
fn re_export_sites(path: &Utf8Path, root: &SyntaxNode, rule: &ReExportRule) -> Vec<ReExportSite> {
    fn visit(node: &SyntaxNode, rule: &ReExportRule, out: &mut Vec<ReExportSite>) {
        if rule.skip.contains(&node.kind) {
            return;
        }
        let marked = || {
            rule.requires_child
                .as_deref()
                .is_none_or(|kind| node.children.iter().any(|child| child.kind == kind))
        };
        if node.named && rule.statements.contains(&node.kind) && marked() {
            out.push(ReExportSite {
                start_byte: node.start_byte,
                end_byte: node.end_byte,
                names: exposed(node, rule),
            });
            return;
        }
        for child in &node.children {
            visit(child, rule, out);
        }
    }
    let declared_file = rule.files.is_empty()
        || path
            .file_name()
            .is_some_and(|name| rule.files.contains(name));
    let mut out = Vec::new();
    if declared_file {
        visit(root, rule, &mut out);
    }
    out
}

/// Span of each name `node` exposes under `rule`: a qualifier's names only
/// when nothing beside it exposes one.
fn exposed(node: &SyntaxNode, rule: &ReExportRule) -> Vec<std::ops::Range<usize>> {
    if node.named && rule.names.contains(&node.kind) {
        return std::iter::once(node.start_byte..node.end_byte).collect();
    }
    if rule.skip.contains(&node.kind) {
        return Vec::new();
    }
    let token = |at: Option<&SyntaxNode>, kinds: &std::collections::BTreeSet<String>| {
        at.is_some_and(|t| !t.named && kinds.contains(&t.kind))
    };
    let (mut placed, mut qualifiers) = (Vec::new(), Vec::new());
    for (i, child) in node.children.iter().enumerate() {
        if !child.named {
            continue;
        }
        let before = i.checked_sub(1).and_then(|j| node.children.get(j));
        let qualifier =
            token(node.children.get(i + 1), &rule.separators) || token(before, &rule.sources);
        let names = exposed(child, rule);
        if qualifier {
            qualifiers.extend(names);
        } else {
            placed.extend(names);
        }
    }
    if placed.is_empty() {
        qualifiers
    } else {
        placed
    }
}

/// The syntax kinds of each language whose bytes belong to the item they sit
/// on, as the unit rules declare them (`unit_rules.attaches.<language>`): a
/// Rust attribute above its item, a Python decorated definition, a TypeScript
/// member decorator or an `export` holding a declaration. No kind is decided
/// here: a host hands in the declaration its store holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attaching {
    by_language: BTreeMap<String, BTreeSet<String>>,
}

impl Attaching {
    /// Holds the attaching kinds of each language name.
    pub fn new(by_language: impl IntoIterator<Item = (String, BTreeSet<String>)>) -> Self {
        Self {
            by_language: by_language
                .into_iter()
                .filter(|(_, kinds)| !kinds.is_empty())
                .collect(),
        }
    }

    /// The attaching kinds each of `rules` declares.
    pub fn of_rules<'r>(rules: impl IntoIterator<Item = &'r UnitRules>) -> Self {
        Self::new(
            rules
                .into_iter()
                .map(|rules| (rules.language().to_owned(), rules.attaches().clone())),
        )
    }

    /// The attaching kinds of `language`, a [`Lang::name`]; none when it
    /// declares none.
    pub fn kinds(&self, language: &str) -> &BTreeSet<String> {
        static NONE: BTreeSet<String> = BTreeSet::new();
        self.by_language.get(language).unwrap_or(&NONE)
    }
}

/// One item ingest cuts: bage's outline block over the item's whole span,
/// the block above it included, and where the grammar's own node starts in
/// that span.
#[derive(Debug, Clone)]
pub struct Item {
    /// The block over the item's span; its start, points and region hash
    /// follow the item's start.
    pub placed: PlacedBlock,
    /// The first byte of the grammar's own node: the declaration itself,
    /// below the block above it.
    pub own_start: usize,
}

/// Every item of `opened` as one unit with the block above it: bage's outline
/// blocks, each moved back over every line directly above it to the nearest
/// blank line. A line joins only when its first token sits in the item's own
/// column; code, a Rust inner doc comment (`//!`, `/*!`, which documents its
/// container), its container's opening lines, an earlier item and the file
/// start stop it, so a file's first comment block with no blank line below it
/// joins the first item. An item starts at the first token of its top line:
/// the indentation before it is never the item's, so an item with nothing
/// above it starts where its grammar node starts.
///
/// A block of an `attaching` kind is no item of its own when it gives its
/// bytes to one: when it sits above an item with no code between them (a Rust
/// attribute, even across a blank line), or when it holds an item and ends
/// where the item ends (a Python decorated definition, a TypeScript
/// `export`). One that gives its bytes to no item stays a block. A node of an
/// attaching kind that is no block (a TypeScript member decorator) gives its
/// bytes to the item that follows it in the same body.
///
/// The region hash, start line and start column follow the new start; the end
/// and the name stay, so a language server is still asked at the name. An
/// item inside bytes the tree reads as one token (a component's script, read
/// with its own grammar), or after code on its own line, keeps its start.
/// Ingest and the GDD re-parse both cut items here, so an edit span and a
/// stored span are the same bytes.
pub fn item_blocks(opened: &OpenedFile, attaching: &BTreeSet<String>) -> Vec<Item> {
    let src = opened.tree.source.as_slice();
    let placed = inspect::read_placed_blocks(opened, false);
    let n = placed.len();
    let spans: Vec<(usize, usize)> = placed
        .iter()
        .map(|p| (p.block.start_byte, p.block.end_byte))
        .collect();
    let attaches: Vec<bool> = placed
        .iter()
        .map(|p| attaching.contains(&p.block.kind))
        .collect();
    // Blocks come outer first, so a block holds another exactly when the next
    // one starts inside it.
    let holds: Vec<bool> = (0..n)
        .map(|i| spans.get(i + 1).is_some_and(|next| next.0 < spans[i].1))
        .collect();
    let beside: HashSet<(usize, &str)> = (0..n)
        .filter(|&i| attaches[i] && !holds[i])
        .map(|i| (spans[i].0, placed[i].block.kind.as_str()))
        .collect();
    let syntax = Syntax::read(&opened.tree.root, &beside);
    let lines = LineStarts::new(src);

    let mut dropped = vec![false; n];
    let mut taken: Vec<usize> = spans.iter().map(|span| span.0).collect();
    for i in (0..n).filter(|&i| attaches[i] && !holds[i]) {
        let Some(item) = (i + 1..n).find(|&j| !attaches[j]) else {
            continue;
        };
        if spans[item].0 >= spans[i].1 && syntax.no_code(spans[i].1, spans[item].0) {
            dropped[i] = true;
            taken[item] = taken[item].min(spans[i].0);
        }
    }
    if !attaching.is_empty() {
        take_holders(
            &opened.tree.root,
            &placed,
            &attaches,
            attaching,
            &mut dropped,
            &mut taken,
        );
        take_loose(
            &opened.tree.root,
            &placed,
            &spans,
            attaching,
            &syntax,
            &mut taken,
        );
    }

    let mut out = Vec::with_capacity(n);
    let mut open: Vec<usize> = Vec::new();
    // The end of each item closed so far, in the order they closed, which
    // is the order of their ends.
    let mut closed: Vec<usize> = Vec::new();
    for (i, mut item) in placed.into_iter().enumerate() {
        if dropped[i] {
            continue;
        }
        let (start, end) = spans[i];
        while let Some(&top) = open.last() {
            if spans[top].1 > start {
                break;
            }
            closed.push(spans[top].1);
            open.pop();
        }
        // An item closed inside the attaching nodes an item takes in (a
        // function a decorator's arguments hold) becomes that item's own:
        // only an item ending before them stops it.
        let reach = taken[i].min(start);
        let before = closed.partition_point(|&closed_end| closed_end <= reach);
        let floor = before
            .checked_sub(1)
            .map_or(0, |last| closed[last])
            .max(open.last().map_or(0, |&parent| spans[parent].0));
        open.push(i);
        let wide = widened_start(src, &syntax, &lines, start, taken[i], floor);
        if wide != start {
            let (row, col) = lines.point(wide);
            item.block.start_byte = wide;
            item.block.start_line = row + 1;
            item.start_point = Point { row, col };
            item.block.region_hash = hash_region(src, wide, end);
        }
        out.push(Item {
            placed: item,
            own_start: start,
        });
    }
    // An item that took in attaching nodes holding an earlier item now starts
    // before it and holds it: outer first again, in source order.
    out.sort_by_key(|item| {
        (
            item.placed.block.start_byte,
            std::cmp::Reverse(item.placed.block.end_byte),
        )
    });
    out
}

/// Where an item starting at `start` starts with the block above it, given
/// the earliest byte an attaching node gave it (`taken`) and the byte no
/// item may reach back past (`floor`: the end of an earlier item, or its
/// container's start).
fn widened_start(
    src: &[u8],
    syntax: &Syntax,
    lines: &LineStarts,
    start: usize,
    taken: usize,
    floor: usize,
) -> usize {
    if syntax.inside_code(start) {
        return start;
    }
    let first = taken.min(start).max(floor);
    let line = lines.start_of(first);
    if line < floor || !syntax.no_code(line, first) {
        return first;
    }
    // The item's column: where the first token of its top line sits.
    let column = first_token(src, line).min(first) - line;
    let stop = floor.max(syntax.line_after_code(line, lines));
    let mut at = line;
    while at > stop {
        let above = lines.start_of(at - 1);
        if above < stop {
            break;
        }
        let lead = first_token(src, above);
        if lead >= at {
            // A blank line.
            break;
        }
        // A line inside a comment begun on a line above goes with that
        // comment, whose first line is held to the column.
        if syntax.comment_holding(lead).is_none() && lead - above != column {
            break;
        }
        at = above;
    }
    // A comment cut by the walk (a blank line inside it, or its first line
    // out of the item's column) stays whole, outside the item.
    let top = match syntax.comment_holding(at) {
        Some(end) => {
            let after = lines.start_after(end);
            if after <= line { after } else { line }
        }
        None => at,
    };
    first_token(src, top).min(first)
}

/// The first byte at or after `at` that is not whitespace; the source's end
/// when none is.
fn first_token(src: &[u8], at: usize) -> usize {
    src[at..]
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(src.len(), |i| at + i)
}

/// Moves each item an attaching holder ends with to the holder's start, and
/// drops the holder's own block: the holder's bytes are the item's.
fn take_holders(
    root: &SyntaxNode,
    placed: &[PlacedBlock],
    attaches: &[bool],
    attaching: &BTreeSet<String>,
    dropped: &mut [bool],
    taken: &mut [usize],
) {
    let mut unvisited: HashMap<(usize, &str), VecDeque<usize>> = HashMap::new();
    for (i, p) in placed.iter().enumerate() {
        unvisited
            .entry((p.block.start_byte, p.block.kind.as_str()))
            .or_default()
            .push_back(i);
    }
    let mut holder_blocks: HashMap<(usize, &str), usize> = HashMap::new();
    let mut path: Vec<&SyntaxNode> = Vec::new();
    let mut stack = vec![(root, 0)];
    while let Some((node, depth)) = stack.pop() {
        path.truncate(depth);
        let key = (node.start_byte, node.kind.as_str());
        let block = if node.named {
            unvisited.get_mut(&key).and_then(VecDeque::pop_front)
        } else {
            None
        };
        match block {
            Some(i) if attaches[i] => {
                holder_blocks.insert(key, i);
            }
            Some(i) => {
                // The path's first node is the root, which holds the file.
                for holder in path.iter().skip(1).rev() {
                    if holder.end_byte != node.end_byte || !attaching.contains(&holder.kind) {
                        break;
                    }
                    taken[i] = taken[i].min(holder.start_byte);
                    if let Some(&h) = holder_blocks.get(&(holder.start_byte, holder.kind.as_str()))
                    {
                        dropped[h] = true;
                    }
                }
            }
            None => {}
        }
        path.push(node);
        stack.extend(node.children.iter().rev().map(|child| (child, depth + 1)));
    }
}

/// Moves each item to the start of the run of attaching nodes that are no
/// block and sit directly before it in the same body (a TypeScript member
/// decorator, a sibling of its method), when no code lies between the run
/// and the item. A node that ends where an item it holds ends is a holder
/// ([`take_holders`]), never such a run. At a file's top level a node that holds
/// no item is a statement of its own (an `export { x }`), so the root's own
/// children are left as they are.
fn take_loose(
    root: &SyntaxNode,
    placed: &[PlacedBlock],
    spans: &[(usize, usize)],
    attaching: &BTreeSet<String>,
    syntax: &Syntax,
    taken: &mut [usize],
) {
    let mut blocks: HashMap<(usize, &str), usize> = HashMap::new();
    for (i, p) in placed.iter().enumerate() {
        blocks
            .entry((p.block.start_byte, p.block.kind.as_str()))
            .or_insert(i);
    }
    let block_of = |node: &SyntaxNode| blocks.get(&(node.start_byte, node.kind.as_str())).copied();
    // Whether `node` holds an item that ends where it ends.
    let holds_an_item = |node: &SyntaxNode| {
        let from = spans.partition_point(|span| span.0 < node.start_byte);
        spans[from..]
            .iter()
            .take_while(|span| span.0 < node.end_byte)
            .any(|span| span.1 == node.end_byte)
    };
    let mut stack: Vec<&SyntaxNode> = root.children.iter().collect();
    while let Some(parent) = stack.pop() {
        let mut run: Option<(usize, usize)> = None;
        for child in &parent.children {
            stack.push(child);
            if !child.named || child.kind.contains("comment") {
                continue;
            }
            if attaching.contains(&child.kind) && block_of(child).is_none() && !holds_an_item(child)
            {
                let start = run.map_or(child.start_byte, |(start, _)| start);
                run = Some((start, child.end_byte));
                continue;
            }
            if let (Some((start, end)), Some(item)) = (run, block_of(child))
                && syntax.no_code(end, child.start_byte)
            {
                taken[item] = taken[item].min(start);
            }
            run = None;
        }
    }
}

/// The spans of a tree's code tokens and comments, each in source order. A
/// code token is a leaf outside a comment and outside an attaching block that
/// sits beside its item. A Rust inner doc comment (`//!`, `/*!`) documents its
/// container, as `#![..]` does, so it reads as code: it joins no item below it.
struct Syntax {
    code: Vec<(usize, usize)>,
    comments: Vec<(usize, usize)>,
}

impl Syntax {
    fn read(root: &SyntaxNode, beside: &HashSet<(usize, &str)>) -> Self {
        let (mut code, mut comments) = (Vec::new(), Vec::new());
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if node.end_byte <= node.start_byte {
                continue;
            }
            let span = (node.start_byte, node.end_byte);
            if node.kind.contains("comment") {
                if node
                    .children
                    .iter()
                    .any(|child| child.kind == "inner_doc_comment_marker")
                {
                    code.push(span);
                } else {
                    comments.push(span);
                }
                continue;
            }
            if beside.contains(&(node.start_byte, node.kind.as_str())) {
                continue;
            }
            if node.children.is_empty() {
                code.push(span);
            } else {
                stack.extend(node.children.iter().rev());
            }
        }
        Self { code, comments }
    }
    /// Whether no code token has a byte in `[from, to)`.
    fn no_code(&self, from: usize, to: usize) -> bool {
        let next = self.code.partition_point(|token| token.1 <= from);
        self.code.get(next).is_none_or(|token| token.0 >= to)
    }

    /// Whether `byte` falls strictly inside one code token.
    fn inside_code(&self, byte: usize) -> bool {
        let before = self.code.partition_point(|token| token.0 < byte);
        before > 0 && self.code[before - 1].1 > byte
    }

    /// The start of the line after the last code token ending at or before
    /// `byte`; the file start when none does.
    fn line_after_code(&self, byte: usize, lines: &LineStarts) -> usize {
        match self.code.partition_point(|token| token.1 <= byte) {
            0 => 0,
            ended => lines.start_after(self.code[ended - 1].1),
        }
    }

    /// The end of the comment `byte` falls strictly inside, if any.
    fn comment_holding(&self, byte: usize) -> Option<usize> {
        let before = self.comments.partition_point(|comment| comment.0 < byte);
        (before > 0 && self.comments[before - 1].1 > byte).then(|| self.comments[before - 1].1)
    }
}

/// Where each line of a source starts.
struct LineStarts {
    starts: Vec<usize>,
    len: usize,
}

impl LineStarts {
    fn new(src: &[u8]) -> Self {
        let starts = std::iter::once(0)
            .chain(
                src.iter()
                    .enumerate()
                    .filter(|(_, b)| **b == b'\n')
                    .map(|(i, _)| i + 1),
            )
            .collect();
        Self {
            starts,
            len: src.len(),
        }
    }

    /// The zero-based line holding `byte`.
    fn line_of(&self, byte: usize) -> usize {
        self.starts.partition_point(|&start| start <= byte) - 1
    }

    /// The start of the line holding `byte`.
    fn start_of(&self, byte: usize) -> usize {
        self.starts[self.line_of(byte)]
    }

    /// The start of the line after the one holding the byte before `end`.
    fn start_after(&self, end: usize) -> usize {
        let line = self.line_of(end.saturating_sub(1));
        self.starts.get(line + 1).copied().unwrap_or(self.len)
    }

    /// The zero-based line and byte column of `byte`.
    fn point(&self, byte: usize) -> (usize, usize) {
        let line = self.line_of(byte);
        (line, byte - self.starts[line])
    }
}

/// The one door to bage's grammars: every tree a [`FileParser`] builds passes
/// through it, counted where bage asks for it, so a second parse of a file
/// cannot hide behind a path that skips [`FileParser::open`]. Its own module so
/// nothing else in this file can reach the grammars around it.
mod port {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use bage::parser::{Adapter, ByteRange, InputEdit, Lang, ParseError, ParserPort, Tree};

    pub(super) struct CountingPort {
        adapter: Adapter,
        parses: AtomicU64,
        in_flight: AtomicUsize,
        peak: AtomicUsize,
        #[cfg(test)]
        gate: Option<ParseGate>,
    }

    /// The first wave stays inside the measured parse until all workers arrive.
    /// Once open, the gate lets even a partial final wave through.
    #[cfg(test)]
    struct ParseGate {
        remaining: std::sync::Mutex<usize>,
        opened: std::sync::Condvar,
    }

    #[cfg(test)]
    impl ParseGate {
        fn arrive(&self) {
            let mut remaining = self.remaining.lock().expect("parse gate poisoned");
            if *remaining == 0 {
                return;
            }
            *remaining -= 1;
            if *remaining == 0 {
                self.opened.notify_all();
                return;
            }
            let (remaining, timeout) = self
                .opened
                .wait_timeout_while(remaining, std::time::Duration::from_secs(5), |n| *n != 0)
                .expect("parse gate poisoned");
            assert!(
                !timeout.timed_out() && *remaining == 0,
                "parses did not overlap"
            );
        }
    }

    impl CountingPort {
        pub(super) fn new() -> Self {
            Self {
                adapter: Adapter::new(),
                parses: AtomicU64::new(0),
                in_flight: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
                #[cfg(test)]
                gate: None,
            }
        }

        #[cfg(test)]
        pub(super) fn gated(workers: usize) -> Self {
            Self {
                gate: Some(ParseGate {
                    remaining: std::sync::Mutex::new(workers),
                    opened: std::sync::Condvar::new(),
                }),
                ..Self::new()
            }
        }

        pub(super) fn parses(&self) -> u64 {
            self.parses.load(Ordering::Relaxed)
        }

        pub(super) fn peak_in_flight(&self) -> usize {
            self.peak.load(Ordering::Relaxed)
        }

        /// Runs one parse, counted and tracked in flight for its duration.
        fn counted<T>(&self, parse: impl FnOnce() -> T) -> T {
            self.parses.fetch_add(1, Ordering::Relaxed);
            let now = self.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            self.peak.fetch_max(now, Ordering::AcqRel);
            #[cfg(test)]
            if let Some(gate) = &self.gate {
                gate.arrive();
            }
            let tree = parse();
            self.in_flight.fetch_sub(1, Ordering::AcqRel);
            tree
        }
    }

    impl ParserPort for CountingPort {
        fn parse(&self, lang: Lang, src: &[u8]) -> Result<Tree, ParseError> {
            self.counted(|| self.adapter.parse(lang, src))
        }

        fn parse_incremental(
            &self,
            lang: Lang,
            src: &[u8],
            old: &mut Tree,
            edit: InputEdit,
        ) -> Result<Tree, ParseError> {
            self.counted(|| self.adapter.parse_incremental(lang, src, old, edit))
        }

        fn changed_ranges(&self, old: &Tree, new: &Tree) -> Vec<ByteRange> {
            self.adapter.changed_ranges(old, new)
        }
    }
}

/// Wraps a `bage::parser::Adapter` behind the calls `hylla-ingest` needs:
/// route a file's language, parse it once, and read a [`ParsedFile`] (and,
/// for an ingest, its [`FileFacts`]) off that one tree.
///
/// A thin newtype rather than calling `bage` free functions inline so the
/// `Adapter` (which owns the registered tree-sitter grammars) is constructed
/// once and reused across a whole ingest run instead of per file. `Sync`, so
/// one parser serves every worker of a parallel ingest. Its items take in the
/// block above them by the [`Attaching`] kinds its host declares (see
/// [`item_blocks`]).
pub struct FileParser {
    port: port::CountingPort,
    hasher: XxHasher,
    attaching: Attaching,
}

impl Default for FileParser {
    fn default() -> Self {
        Self::new()
    }
}

impl FileParser {
    /// Builds a parser with every bage grammar registered that attaches no
    /// kind: its items take in the comments above them and nothing else. A
    /// host that ingests hands in its declared kinds through
    /// [`Self::with_attaching`].
    pub fn new() -> Self {
        Self::with_attaching(Attaching::default())
    }

    /// Builds a parser with every bage grammar registered, attaching the
    /// kinds `attaching` declares: a host hands in the ones its unit rules
    /// hold, so a parse cuts items as its store declares them.
    #[must_use]
    pub fn with_attaching(attaching: Attaching) -> Self {
        Self {
            port: port::CountingPort::new(),
            hasher: XxHasher,
            attaching,
        }
    }

    /// How many trees this parser has built. An ingest builds one per file it
    /// parses, and the count is how that is checked.
    #[must_use]
    pub fn parses(&self) -> u64 {
        self.port.parses()
    }

    /// The most parses this parser has had running at once.
    #[must_use]
    pub fn peak_parses_in_flight(&self) -> usize {
        self.port.peak_in_flight()
    }

    /// Hold the first parses in flight until `workers` overlap.
    #[cfg(test)]
    pub(crate) fn gated(workers: usize) -> Self {
        Self {
            port: port::CountingPort::gated(workers),
            hasher: XxHasher,
            attaching: Attaching::default(),
        }
    }

    /// The one parse of `src` as the bytes of `file_path`.
    fn open(&self, file_path: &Utf8Path, src: &[u8]) -> Result<OpenedFile, ParseFileError> {
        inspect::open_bytes(&self.port, file_path.as_str(), src).map_err(|error| match error {
            InspectError::Parse { lang, source, .. } => ParseFileError::Parse {
                path: file_path.to_owned(),
                lang,
                source,
            },
            source => ParseFileError::Open {
                path: file_path.to_owned(),
                source: Box::new(source),
            },
        })
    }

    /// Every heading section of the Markdown `src`, read off one parse through
    /// this parser, so a Markdown file's tree is counted like any other.
    ///
    /// # Errors
    /// bage's parse failure.
    pub fn markdown_sections(
        &self,
        src: &[u8],
    ) -> Result<Vec<crate::builder::MarkdownSection>, ParseError> {
        crate::builder::doc::sections_in(&self.port, src)
    }

    /// The Markdown `src` parsed once through this parser, so its tree is
    /// counted like any other: the heading sections and the links come off it.
    ///
    /// # Errors
    /// bage's parse failure.
    pub(crate) fn markdown_tree(&self, src: &[u8]) -> Result<bage::parser::Tree, ParseError> {
        bage::parser::ParserPort::parse(&self.port, Lang::Markdown, src)
    }

    /// Parses `file_path` (read fresh from disk) into a [`ParsedFile`].
    ///
    /// Reads the whole file exactly once so the raw bytes both feed the
    /// parser and the whole-file hashes — no separate re-read for hashing.
    pub fn parse_file(&self, file_path: &Utf8Path) -> Result<ParsedFile, ParseFileError> {
        self.parse_file_in(Utf8Path::new(""), file_path)
    }

    /// Parses `root/file_path`, keying every locator and the returned
    /// [`ParsedFile::file_path`] on root-relative `file_path`. The root is
    /// explicit so no read depends on the process working directory.
    pub fn parse_file_in(
        &self,
        root: &Utf8Path,
        file_path: &Utf8Path,
    ) -> Result<ParsedFile, ParseFileError> {
        let read_path = root.join(file_path);
        let src = std::fs::read(&read_path).map_err(|source| ParseFileError::Read {
            path: read_path.clone(),
            source,
        })?;
        self.parse_bytes(file_path, &src)
    }

    /// Parses `src` as the bytes of root-relative `file_path`. Where the bytes
    /// come from — a git blob or a disk file — is the caller's decision.
    ///
    /// # Errors
    /// As [`Self::parse_file_in`], minus the read.
    pub fn parse_bytes(
        &self,
        file_path: &Utf8Path,
        src: &[u8],
    ) -> Result<ParsedFile, ParseFileError> {
        let opened = self.open(file_path, src)?;
        let items = self.items(&opened);
        self.read_tree(file_path, src, &opened, items)
    }

    /// [`Self::parse_bytes`] and the file's cross-file [`FileFacts`], both
    /// read off the one parse. `re_exports` is looked up by the language's
    /// name, so which statements re-export is never decided here.
    ///
    /// The facts are `None` for a language bage reads no facts for and no
    /// rule declares re-exports in — a typed absence, never a guessed fact.
    ///
    /// # Errors
    /// As [`Self::parse_bytes`].
    pub fn parse_with_facts<'r>(
        &self,
        file_path: &Utf8Path,
        src: &[u8],
        re_exports: impl FnOnce(&str) -> Option<&'r ReExportRule>,
    ) -> Result<(ParsedFile, Option<FileFacts>), ParseFileError> {
        let opened = self.open(file_path, src)?;
        let items = self.items(&opened);
        let parsed = self.read_tree(file_path, src, &opened, items)?;
        let facts = facts_of(file_path, &opened, re_exports);
        Ok((parsed, facts))
    }

    /// `src` parsed as bage's outline cuts it, each block over its own grammar
    /// node alone: the shape a store ingested before items took in the block
    /// above them holds.
    #[cfg(test)]
    pub(crate) fn parse_outline_only(
        &self,
        file_path: &Utf8Path,
        src: &[u8],
    ) -> Result<ParsedFile, ParseFileError> {
        let opened = self.open(file_path, src)?;
        let items = inspect::read_placed_blocks(&opened, false);
        self.read_tree(file_path, src, &opened, items)
    }

    /// The items of `opened`, each with the block above it.
    fn items(&self, opened: &OpenedFile) -> Vec<PlacedBlock> {
        item_blocks(opened, self.attaching.kinds(opened.lang.name()))
            .into_iter()
            .map(|item| item.placed)
            .collect()
    }

    /// Reads every piece of `opened`, the tree of `src`, with `items` as its
    /// blocks.
    fn read_tree(
        &self,
        file_path: &Utf8Path,
        src: &[u8],
        opened: &OpenedFile,
        items: Vec<PlacedBlock>,
    ) -> Result<ParsedFile, ParseFileError> {
        // Content grounding needs a lossless `str` view of the
        // exact bytes. bage still parses/hashes raw bytes, so a non-UTF-8
        // file is NOT a parse failure (would regress ingest of odd-encoding
        // files + the GDD anchor hash-parity fixtures); instead `content`
        // is `None` — honest absence, never a lossy `from_utf8_lossy`
        // substitution that would break "content == EXACT source slice".
        let text: Option<&str> = std::str::from_utf8(src).ok();
        let lang = opened.lang;
        let lines = LineIndex::new(src);
        let col = |byte: usize| lines.position_for_byte(byte).1 as u32;

        // bage's XxHasher always emits a 16-char lowercase-hex xxh64 digest
        // (format!("{:016x}", ...)) — HashHex::parse cannot reject it, so an
        // internal-invariant `expect` documents that rather than threading a
        // dead error branch through this function's signature.
        let file_raw_hash = HashHex::parse(raw_hash(&self.hasher, src))
            .expect("bage XxHasher always emits a well-formed 16-char hex digest");
        let file_norm_hash = HashHex::parse(norm_hash(&self.hasher, src))
            .expect("bage XxHasher always emits a well-formed 16-char hex digest");

        let blocks = items
            .into_iter()
            .map(|placed| {
                let PlacedBlock {
                    block,
                    start_point,
                    end_point,
                    name_range,
                } = placed;
                let region_hash = HashHex::parse(block.region_hash.clone())
                    .expect("bage region_hash is always a well-formed 16-char hex digest");
                let locator = Locator {
                    file_path: file_path.to_owned(),
                    start_byte: block.start_byte as u64,
                    end_byte: block.end_byte as u64,
                    start_line: block.start_line as u32,
                    start_col: start_point.col as u32,
                    end_line: block.end_line as u32,
                    end_col: end_point.col as u32,
                    region_hash,
                    file_raw_hash: file_raw_hash.clone(),
                    file_norm_hash: file_norm_hash.clone(),
                };
                locator
                    .validate()
                    .map_err(|source| ParseFileError::Locator {
                        path: file_path.to_owned(),
                        kind: block.kind.clone(),
                        name: block.name.clone(),
                        source,
                    })?;
                // EXACT source slice over the block's byte range (only when
                // the file is UTF-8). `.get` (not raw `str` indexing) so a
                // bage range off a char boundary surfaces typed instead of
                // panicking; `None` file text => `None` content.
                let content = match text {
                    Some(t) => Some(
                        t.get(block.start_byte..block.end_byte)
                            .ok_or_else(|| ParseFileError::BlockSlice {
                                path: file_path.to_owned(),
                                kind: block.kind.clone(),
                                name: block.name.clone(),
                                start_byte: block.start_byte,
                                end_byte: block.end_byte,
                            })?
                            .to_owned(),
                    ),
                    None => None,
                };
                // Only a node that spells the declared name names it: a trait
                // impl is named `<Type as Trait>`, and the type node bage
                // reads that from would ask a server about the TYPE.
                let name_start = name_range
                    .filter(|range| src.get(range.start..range.end) == Some(block.name.as_bytes()))
                    .map(|range| range.start as u64);
                Ok(ParsedBlock {
                    kind: block.kind,
                    name: block.name,
                    locator,
                    content,
                    name_start,
                })
            })
            .collect::<Result<Vec<_>, ParseFileError>>()?;

        // Tier-2 sites over the SAME tree (separate surface from
        // `read_blocks`, so the tier-1 outline stays byte-identical). bage
        // guarantees each emitted site's byte range is in-bounds + valid
        // UTF-8 (OOB/non-UTF-8 sites skipped wholesale), so `content` is
        // always the lossless source slice; the locator only adds the columns
        // + file hashes bage's `Site` does not carry.
        let sites = inspect::tier2_sites(opened)
            .into_iter()
            .map(|site| {
                let start_col = col(site.start_byte);
                let end_col = col(site.end_byte);
                let region_hash = HashHex::parse(site.region_hash.clone())
                    .expect("bage region_hash is always a well-formed 16-char hex digest");
                let locator = Locator {
                    file_path: file_path.to_owned(),
                    start_byte: site.start_byte as u64,
                    end_byte: site.end_byte as u64,
                    start_line: site.start_line as u32,
                    start_col,
                    end_line: site.end_line as u32,
                    end_col,
                    region_hash,
                    file_raw_hash: file_raw_hash.clone(),
                    file_norm_hash: file_norm_hash.clone(),
                };
                locator
                    .validate()
                    .map_err(|source| ParseFileError::Locator {
                        path: file_path.to_owned(),
                        kind: site.kind.clone(),
                        name: site.name.clone(),
                        source,
                    })?;
                Ok(ParsedSite {
                    family: site.family,
                    kind: site.kind,
                    name: site.name,
                    locator,
                    content: site.content,
                })
            })
            .collect::<Result<Vec<_>, ParseFileError>>()?;

        let gaps = gaps_between_blocks(
            file_path,
            src,
            text,
            &lines,
            &blocks,
            &file_raw_hash,
            &file_norm_hash,
        )?;

        let locator = text.map(|_| {
            let (end_line, end_col) = lines.position_for_byte(src.len());
            Locator {
                file_path: file_path.to_owned(),
                start_byte: 0,
                end_byte: src.len() as u64,
                start_line: 1,
                start_col: 0,
                end_line: end_line as u32,
                end_col: end_col as u32,
                region_hash: HashHex::parse(hash_region(src, 0, src.len()))
                    .expect("bage region_hash is always a well-formed 16-char hex digest"),
                file_raw_hash: file_raw_hash.clone(),
                file_norm_hash: file_norm_hash.clone(),
            }
        });

        Ok(ParsedFile {
            file_path: file_path.to_owned(),
            lang,
            file_raw_hash,
            file_norm_hash,
            blocks,
            sites,
            content: text.map(str::to_owned),
            locator,
            gaps,
        })
    }
}

/// Cuts every container that holds blocks into its child blocks plus the
/// runs between them. A container without blocks is itself a leaf piece and
/// yields nothing.
///
/// # Errors
/// [`ParseFileError::BlocksOverlap`] when siblings overlap or a child
/// outruns its container; [`ParseFileError::BlockSlice`] when a run falls off
/// a UTF-8 boundary.
fn gaps_between_blocks(
    file_path: &Utf8Path,
    src: &[u8],
    text: Option<&str>,
    lines: &LineIndex,
    blocks: &[ParsedBlock],
    file_raw_hash: &HashHex,
    file_norm_hash: &HashHex,
) -> Result<Vec<ParsedGap>, ParseFileError> {
    if blocks.is_empty() {
        return Ok(Vec::new());
    }
    let positions = crate::builder::ids::nest(blocks);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); blocks.len() + 1];
    // Slot 0 is the file; slot i + 1 is block i.
    for (i, pos) in positions.iter().enumerate() {
        children[pos.parent.map_or(0, |p| p + 1)].push(i);
    }

    let mut out = Vec::new();
    for (slot, kids) in children.iter().enumerate() {
        if kids.is_empty() {
            continue;
        }
        let (parent, start, end) = match slot.checked_sub(1) {
            None => (None, 0, src.len()),
            Some(p) => (
                Some(p),
                blocks[p].locator.start_byte as usize,
                blocks[p].locator.end_byte as usize,
            ),
        };
        let mut ranges = Vec::with_capacity(kids.len() + 1);
        let mut cursor = start;
        let mut previous = (start as u64, start as u64);
        for &k in kids {
            let (ks, ke) = (blocks[k].locator.start_byte, blocks[k].locator.end_byte);
            let clash = if (ks as usize) < cursor {
                Some(previous)
            } else if ke as usize > end {
                Some((start as u64, end as u64))
            } else {
                None
            };
            if let Some((first_start, first_end)) = clash {
                return Err(ParseFileError::BlocksOverlap {
                    path: file_path.to_owned(),
                    first_start,
                    first_end,
                    second_start: ks,
                    second_end: ke,
                });
            }
            if ks as usize > cursor {
                ranges.push((cursor, ks as usize));
            }
            cursor = ke as usize;
            previous = (ks, ke);
        }
        if cursor < end {
            ranges.push((cursor, end));
        }
        for (s, e) in ranges {
            let content = match text {
                Some(t) => Some(
                    t.get(s..e)
                        .ok_or_else(|| ParseFileError::BlockSlice {
                            path: file_path.to_owned(),
                            kind: "interstitial".to_owned(),
                            name: String::new(),
                            start_byte: s,
                            end_byte: e,
                        })?
                        .to_owned(),
                ),
                None => None,
            };
            let (start_line, start_col) = lines.position_for_byte(s);
            let (end_line, end_col) = lines.position_for_byte(e);
            out.push(ParsedGap {
                parent,
                locator: Locator {
                    file_path: file_path.to_owned(),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: start_line as u32,
                    start_col: start_col as u32,
                    end_line: end_line as u32,
                    end_col: end_col as u32,
                    region_hash: HashHex::parse(hash_region(src, s, e))
                        .expect("bage region_hash is always a well-formed 16-char hex digest"),
                    file_raw_hash: file_raw_hash.clone(),
                    file_norm_hash: file_norm_hash.clone(),
                },
                content,
            });
        }
    }
    Ok(out)
}

/// The cross-file [`FileFacts`] of `opened`: the bage import/export FACTS
/// the `imports` pass joins into edges, the lexical scope tree its
/// occurrence positions come from, and the re-export sites `re_exports`
/// declares, and where its macro calls take their arguments.
/// `Facts::Unsupported` (a language with no bage query set, or the text
/// fallback) yields `None` unless a declared rule found re-exports.
fn facts_of<'r>(
    file_path: &Utf8Path,
    opened: &OpenedFile,
    re_exports: impl FnOnce(&str) -> Option<&'r ReExportRule>,
) -> Option<FileFacts> {
    let lang = opened.lang;
    let re_exports = re_exports(lang.name())
        .map(|rule| re_export_sites(file_path, &opened.tree.root, rule))
        .unwrap_or_default();
    match inspect::extract_facts(opened) {
        Facts::Supported { imports, exports } => {
            // A language with facts but no scope model yields `None`, never an
            // empty tree a pass would misread as "resolved, zero occurrences".
            let (scopes, mut field_types) =
                if matches!(lang, Lang::Rust | Lang::TypeScript | Lang::Tsx) {
                    inspect::extract_scopes_with_types(opened)
                } else {
                    (inspect::extract_scopes(opened), Vec::new())
                };
            field_types.retain(|site| {
                matches!(
                    site.position,
                    inspect::TypePosition::Field | inspect::TypePosition::TupleField
                )
            });
            let scopes = match scopes {
                Scopes::Supported(tree) => Some(tree),
                Scopes::Unsupported { .. } => None,
            };
            Some(FileFacts {
                linkage: FileLinkage {
                    file_path: file_path.to_owned(),
                    lang,
                    imports,
                    exports,
                },
                scopes,
                field_types,
                re_exports,
                macro_calls: macro_calls(lang, &opened.tree.root),
            })
        }
        // A declared rule is honoured whether or not bage models the
        // language's imports: dropping its sites would read as "nothing
        // re-exported".
        Facts::Unsupported { .. } if !re_exports.is_empty() => Some(FileFacts {
            linkage: FileLinkage {
                file_path: file_path.to_owned(),
                lang,
                imports: Vec::new(),
                exports: Vec::new(),
            },
            scopes: None,
            field_types: Vec::new(),
            re_exports,
            macro_calls: Vec::new(),
        }),
        Facts::Unsupported { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    /// Pins the bage/Hylla xxHash64 cross-system parity vectors directly
    /// against `bage::hashing`, so a future bage bump that silently changes
    /// the digest format is caught here rather than downstream.
    #[test]
    fn xxhash_parity_vectors_match_bage() {
        let h = XxHasher;
        assert_eq!(raw_hash(&h, b""), "ef46db3751d8e999");
        assert_eq!(raw_hash(&h, b"hello world\n"), "5215e13b207d6d8c");

        let v4 = b"a \t\r\nb\r\n\xEF\xBB\xBFc  \n";
        assert_eq!(raw_hash(&h, v4), "ea797be75ac87c05");
        assert_eq!(norm_hash(&h, v4), "eff696b098387009");
    }

    fn write_fixture(dir: &TempDir, name: &str, content: &str) -> Utf8PathBuf {
        let path = Utf8PathBuf::from_path_buf(dir.path().join(name))
            .expect("temp dir path is valid UTF-8");
        std::fs::write(&path, content).expect("write fixture file");
        path
    }

    #[test]
    fn rust_fixture_yields_decl_blocks_with_locators() {
        let dir = TempDir::new().expect("create temp dir");
        let path = write_fixture(
            &dir,
            "lib.rs",
            "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n",
        );

        let parsed = FileParser::new().parse_file(&path).expect("parse fixture");

        assert_eq!(parsed.lang, Lang::Rust);
        let names: Vec<&str> = parsed.blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["foo", "bar"]);
        for block in &parsed.blocks {
            assert_eq!(block.kind, "function_item");
            block
                .locator
                .validate()
                .expect("bage-derived locator is never inverted");
            assert_eq!(block.locator.file_raw_hash, parsed.file_raw_hash);
            assert_eq!(block.locator.file_norm_hash, parsed.file_norm_hash);
        }
    }

    #[test]
    fn json_fixture_yields_pair_blocks_and_file_hashes() {
        let dir = TempDir::new().expect("create temp dir");
        let path = write_fixture(&dir, "config.json", "{\n  \"name\": \"hylla\"\n}\n");

        let parsed = FileParser::new().parse_file(&path).expect("parse fixture");

        assert_eq!(parsed.lang, Lang::Json);
        assert_eq!(parsed.blocks.len(), 1);
        let block = &parsed.blocks[0];
        assert_eq!(block.kind, "pair");
        assert_eq!(block.name, "name");

        // File hashes are computed even for a data-grammar file whose
        // outline is non-empty here, and must stay non-empty/valid for a
        // file whose outline WOULD be empty too (no block to hang them off).
        let bytes = std::fs::read(&path).expect("re-read fixture for cross-check");
        let h = XxHasher;
        assert_eq!(parsed.file_raw_hash.as_str(), raw_hash(&h, &bytes));
        assert_eq!(parsed.file_norm_hash.as_str(), norm_hash(&h, &bytes));
    }

    /// Leaf pieces of `parsed` in byte order: childless blocks plus gaps.
    fn leaf_pieces(parsed: &ParsedFile) -> Vec<(u64, u64, String)> {
        let positions = crate::builder::ids::nest(&parsed.blocks);
        let has_child: Vec<bool> = (0..parsed.blocks.len())
            .map(|i| positions.iter().any(|p| p.parent == Some(i)))
            .collect();
        let mut out: Vec<(u64, u64, String)> = parsed
            .blocks
            .iter()
            .zip(&has_child)
            .filter(|(_, has)| !**has)
            .map(|(b, _)| {
                (
                    b.locator.start_byte,
                    b.locator.end_byte,
                    b.content.clone().unwrap(),
                )
            })
            .chain(parsed.gaps.iter().map(|g| {
                (
                    g.locator.start_byte,
                    g.locator.end_byte,
                    g.content.clone().unwrap(),
                )
            }))
            .collect();
        out.sort_by_key(|p| (p.0, p.1));
        out
    }

    #[test]
    fn gaps_and_leaf_blocks_tile_each_file_exactly() {
        let cases = [
            (
                "lib.rs",
                "//! doc\nuse std::fmt;\n\n// lead\npub struct A { x: u8 }\n\nimpl A {\n    // inner\n    fn f(&self) {}\n\n    fn g() {}\n}\n",
            ),
            (
                "m.py",
                "import os\n\n# c\nclass K:\n    x = 1\n\n    def f(self):\n        pass\n",
            ),
            (
                "m.go",
                "package m\n\nimport \"fmt\"\n\n// F does\nfunc F() { fmt.Println() }\n",
            ),
            (
                "m.ts",
                "import { x } from './x';\n\nexport class C {\n  m(): void {}\n}\n",
            ),
            ("c.json", "{\n  \"a\": {\"b\": 1},\n  \"c\": [1]\n}\n"),
            ("notes.txt", "one\n\ntwo\n"),
            (
                "items.rs",
                "//! head\n\n/// S.\n#[derive(Debug)]\nstruct S {\n    #[allow(x)]\n    a: u8,\n}\n\n#[test]\n\nfn f() {\n    #[rustfmt::skip]\n    g();\n}\n",
            ),
            (
                "items.py",
                "# c\n@dataclass\nclass K:\n    # m\n    @staticmethod\n    def m():\n        pass\n",
            ),
            (
                "items.ts",
                "import { x } from './x';\n/** C. */\n@dec\nexport class C {\n  /** m. */\n  m(): void {}\n}\nexport { x };\n",
            ),
        ];
        let dir = TempDir::new().expect("create temp dir");
        for (name, src) in cases {
            let path = write_fixture(&dir, name, src);
            let parsed = FileParser::new().parse_file(&path).expect("parse");
            assert!(
                !parsed.gaps.is_empty(),
                "{name}: expected interstitial runs"
            );
            let pieces = leaf_pieces(&parsed);
            let mut cursor = 0;
            for (s, e, _) in &pieces {
                assert_eq!(
                    *s, cursor,
                    "{name}: gap or overlap at byte {cursor}: {pieces:#?}"
                );
                cursor = *e;
            }
            assert_eq!(cursor as usize, src.len(), "{name}: tail uncovered");
            let rebuilt: String = pieces.iter().map(|p| p.2.as_str()).collect();
            assert_eq!(rebuilt, src, "{name}");
            for gap in &parsed.gaps {
                gap.locator.validate().expect("gap locator well-formed");
                let s = gap.locator.start_byte as usize;
                assert_eq!(
                    gap.locator.start_line as usize,
                    src[..s].matches('\n').count() + 1
                );
            }
        }
    }

    #[test]
    fn a_file_without_blocks_has_no_gaps() {
        let dir = TempDir::new().expect("create temp dir");
        let path = write_fixture(&dir, "empty.json", "");
        let parsed = FileParser::new().parse_file(&path).expect("parse");
        assert!(parsed.blocks.is_empty() && parsed.gaps.is_empty());
    }

    /// Full content conformance: every block's `content` is the
    /// EXACT source slice of its locator byte range, and the file `content`
    /// is the whole file byte-for-byte — asserted against a re-read of the
    /// raw bytes (no re-derivation from the parser's own view).
    #[test]
    fn block_and_file_content_are_exact_source_slices() {
        let dir = TempDir::new().expect("create temp dir");
        let src = "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n";
        let path = write_fixture(&dir, "lib.rs", src);

        let parsed = FileParser::new().parse_file(&path).expect("parse fixture");

        let bytes = std::fs::read(&path).expect("re-read fixture");
        let text = std::str::from_utf8(&bytes).expect("fixture is UTF-8");
        assert_eq!(
            parsed.content.as_deref(),
            Some(text),
            "file content == whole file text"
        );
        for block in &parsed.blocks {
            let start = block.locator.start_byte as usize;
            let end = block.locator.end_byte as usize;
            assert_eq!(
                block.content.as_deref(),
                Some(&text[start..end]),
                "block {:?} content == exact source slice of its byte range",
                block.name
            );
        }
        // First fn body byte range covers exactly its own source, no more.
        assert_eq!(
            parsed.blocks[0].content.as_deref(),
            Some("fn foo() -> i32 {\n    1\n}")
        );
    }

    /// Non-UTF-8 file bytes still PARSE (bage hashes/parses raw bytes), but
    /// `content` is `None` — honest absence, never a lossy/empty
    /// substitution (would break "content == EXACT source slice").
    #[test]
    fn non_utf8_file_parses_with_none_content_never_lossy() {
        let dir = TempDir::new().expect("create temp dir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("bad.rs"))
            .expect("temp dir path is valid UTF-8");
        std::fs::write(&path, [0x66, 0x6e, 0xff, 0xfe]).expect("write non-utf8 bytes");

        let parsed = FileParser::new()
            .parse_file(&path)
            .expect("non-utf8 file still parses (raw-byte hashing)");
        assert_eq!(parsed.content, None, "no lossless text => None, not lossy");
        assert!(
            parsed.blocks.iter().all(|b| b.content.is_none()),
            "every block content is None for a non-utf8 file"
        );
    }

    /// bage tier-2 substrate surfaces `File::open` + `drop` as
    /// `ResourceAcquisition`/`ResourceRelease` sites with validated locators
    /// whose `content` is the exact source slice; the tier-1 outline (`blocks`)
    /// is unaffected (still just the enclosing function).
    #[test]
    fn rust_fixture_surfaces_tier2_resource_sites_with_exact_content() {
        let dir = TempDir::new().expect("create temp dir");
        // No `let` binding: bage's outline emits a decl block for a `let`, so
        // keeping the sites bare expression statements makes the enclosing
        // decl the FUNCTION (matches the code builder's containment target).
        let src = "use std::fs::File;\nfn work() {\n    File::open(\"x\").ok();\n    drop(0);\n}\n";
        let path = write_fixture(&dir, "lib.rs", src);

        let parsed = FileParser::new().parse_file(&path).expect("parse fixture");

        let families: Vec<Tier2Family> = parsed.sites.iter().map(|s| s.family).collect();
        assert!(
            families.contains(&Tier2Family::ResourceAcquisition),
            "File::open must classify ResourceAcquisition: {families:?}"
        );
        assert!(
            families.contains(&Tier2Family::ResourceRelease),
            "drop(f) must classify ResourceRelease: {families:?}"
        );
        for site in &parsed.sites {
            site.locator
                .validate()
                .expect("site locator never inverted");
            let start = site.locator.start_byte as usize;
            let end = site.locator.end_byte as usize;
            assert_eq!(
                site.content,
                src[start..end],
                "site content == exact source slice of its byte range"
            );
        }
        // Tier-1 outline untouched: still just the tier-1 decls (the `use`
        // and the fn) — the tier-2 surface never mutates `blocks`.
        let names: Vec<&str> = parsed.blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["std::fs::File", "work"]);
    }

    /// An opt-out language (JSON has no tier-2 table) yields NO sites — a valid
    /// absence, never an error — so ingest of such a file is unchanged.
    #[test]
    fn opt_out_language_yields_no_tier2_sites() {
        let dir = TempDir::new().expect("create temp dir");
        let path = write_fixture(&dir, "config.json", "{\n  \"name\": \"hylla\"\n}\n");
        let parsed = FileParser::new().parse_file(&path).expect("parse fixture");
        assert!(parsed.sites.is_empty(), "JSON is a tier-2 opt-out language");
    }

    #[test]
    fn unrecognized_extension_falls_back_to_text_lang_total_routing() {
        let dir = TempDir::new().expect("create temp dir");
        let path = write_fixture(&dir, "notes.txt", "line one\nline two\n");

        let parsed = FileParser::new().parse_file(&path).expect("parse fixture");

        assert_eq!(parsed.lang, Lang::Text);
        assert_eq!(parsed.blocks.len(), 2);
        assert!(parsed.blocks.iter().all(|b| b.kind == "line"));
    }

    /// The re-export sites of `src` under the SHIPPED rule for `path`'s
    /// language, each as (statement text, name texts).
    fn shipped_sites(path: &str, src: &str) -> Vec<(String, Vec<String>)> {
        let rules = hylla_settings::shipped_unit_rules().expect("shipped seed parses");
        let (_, facts) = FileParser::new()
            .parse_with_facts(Utf8Path::new(path), src.as_bytes(), |language| {
                rules
                    .iter()
                    .find(|r| r.language() == language)
                    .and_then(hylla_model::UnitRules::re_exports)
            })
            .expect("parse");
        let facts = facts.expect("a declared language has facts");
        let word = |at: &std::ops::Range<usize>| src[at.clone()].to_owned();
        facts
            .re_exports
            .iter()
            .map(|site| {
                let line = src[site.start_byte..].lines().next().unwrap_or_default();
                (line.to_owned(), site.names.iter().map(word).collect())
            })
            .collect()
    }

    fn owned(sites: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        sites
            .iter()
            .map(|(line, names)| {
                (
                    (*line).to_owned(),
                    names.iter().map(|n| (*n).to_owned()).collect(),
                )
            })
            .collect()
    }

    /// Only a `use` carrying a visibility re-exports, and only what it
    /// exposes is placed: a path's last segment, each list item, an alias.
    /// A module the path passes through is never placed — `a` in
    /// `crate::a::Shown` is where `Shown` lives — except under a glob, where
    /// the last module IS what is exposed.
    #[test]
    fn rust_re_exports_place_only_the_exposed_names() {
        let src = "use crate::a::Hidden;\npub use crate::a::Shown;\npub(crate) use b::{C, D as E};\npub use f::*;\npub use a::b::*;\npub(in crate::x) use crate::lsp::symbols::first_import_uses;\npub use foo;\nmod inner {\n    pub use super::g::H;\n}\n";
        assert_eq!(
            shipped_sites("lib.rs", src),
            owned(&[
                ("pub use crate::a::Shown;", &["Shown"]),
                ("pub(crate) use b::{C, D as E};", &["C", "D", "E"]),
                ("pub use f::*;", &["f"]),
                ("pub use a::b::*;", &["b"]),
                (
                    "pub(in crate::x) use crate::lsp::symbols::first_import_uses;",
                    &["first_import_uses"]
                ),
                ("pub use foo;", &["foo"]),
                ("pub use super::g::H;", &["H"]),
            ])
        );
    }

    /// Only an `export` naming a source module forwards anything, and the
    /// source is placed only for `export *`, which names nothing else.
    /// `export default "hello"` holds a string and forwards nothing.
    #[test]
    fn typescript_re_exports_are_the_exports_from_a_source() {
        let src = "export { a, b as c } from \"./m\";\nexport * from \"./n\";\nexport { local };\nexport function own() {}\nimport { x } from \"./x\";\nconst local = 1;\nexport default \"hello\";\n";
        for path in ["index.ts", "index.tsx", "index.js"] {
            assert_eq!(
                shipped_sites(path, src),
                owned(&[
                    ("export { a, b as c } from \"./m\";", &["a", "b", "c"]),
                    ("export * from \"./n\";", &["./n"]),
                ]),
                "{path}"
            );
        }
    }

    /// A package's `__init__.py` re-exports through its module-scope
    /// from-imports, placing the imported names; the module after `from` is
    /// placed only for `import *`, and then as its last segment. An import in a
    /// function binds a local, and a plain module's from-import is left to the
    /// `imports` pass.
    #[test]
    fn python_re_exports_are_a_package_facades_from_imports() {
        let src = "import os\nfrom .shapes import Square, area as a\nfrom . import helpers\nfrom pkg.deep import *\nfrom pkg.other import helper\ntry:\n    from .fast import speedy\nexcept ImportError:\n    pass\ndef f():\n    from pkg import X\nclass K:\n    from pkg import Y\n";
        assert_eq!(
            shipped_sites("pkg/__init__.py", src),
            owned(&[
                (
                    "from .shapes import Square, area as a",
                    &["Square", "area", "a"]
                ),
                ("from . import helpers", &["helpers"]),
                ("from pkg.deep import *", &["deep"]),
                ("from pkg.other import helper", &["helper"]),
                ("from .fast import speedy", &["speedy"]),
            ])
        );
        assert_eq!(shipped_sites("pkg/deep.py", src), owned(&[]));
    }

    /// No declared rule reads no re-export, whatever the file holds.
    #[test]
    fn an_undeclared_language_reads_no_re_export() {
        let (_, facts) = FileParser::new()
            .parse_with_facts(Utf8Path::new("lib.rs"), b"pub use a::B;\n", |_| None)
            .expect("parse");
        let facts = facts.expect("rust facts");
        assert!(facts.re_exports.is_empty(), "{:?}", facts.re_exports);
    }

    /// Blocks, sites, facts, scopes and re-exports all come off ONE tree:
    /// reading every surface of a file costs exactly one parse.
    #[test]
    fn every_surface_of_a_file_is_read_off_one_parse() {
        let parser = FileParser::new();
        let src = "use std::fs::File;\npub use crate::a::Shown;\n\npub fn work() {\n    File::open(\"x\").ok();\n    helper(1);\n}\n";
        let rules = hylla_settings::shipped_unit_rules().expect("shipped seed parses");
        let (parsed, facts) = parser
            .parse_with_facts(Utf8Path::new("src/lib.rs"), src.as_bytes(), |language| {
                rules
                    .iter()
                    .find(|r| r.language() == language)
                    .and_then(hylla_model::UnitRules::re_exports)
            })
            .expect("parse");
        assert_eq!(parser.parses(), 1, "one file, one parse");

        let facts = facts.expect("rust has facts");
        assert!(!parsed.blocks.is_empty() && !parsed.sites.is_empty());
        assert!(!facts.linkage.imports.is_empty(), "the `use` is a fact");
        assert!(facts.scopes.is_some(), "rust has a scope model");
        assert_eq!(facts.re_exports.len(), 1, "the `pub use` re-exports");

        parser
            .parse_bytes(Utf8Path::new("src/other.rs"), b"fn f() {}\n")
            .expect("parse");
        assert_eq!(parser.parses(), 2, "a second file is the second parse");
    }

    /// A macro call's arguments are read as one span, and an imported name used
    /// inside them falls in it; a name outside every call falls in none. A
    /// grammar with no macro calls reads none.
    #[test]
    fn the_arguments_of_each_macro_call_are_one_span() {
        let parser = FileParser::new();
        let src = "use crate::cmds::{a, b, c};\n\nfn run() {\n    handler![a, b];\n    let _ = c;\n    println!(\"{}\", 1);\n}\n";
        let (_, facts) = parser
            .parse_with_facts(Utf8Path::new("src/lib.rs"), src.as_bytes(), |_| None)
            .expect("parse");
        let facts = facts.expect("rust has facts");
        let spans: Vec<&str> = facts
            .macro_calls
            .iter()
            .map(|span| &src[span.clone()])
            .collect();
        assert_eq!(spans, ["[a, b]", "(\"{}\", 1)"]);
        let imported: Vec<(&str, Option<usize>)> = facts
            .scopes
            .as_ref()
            .expect("rust has a scope model")
            .occurrences
            .iter()
            .filter(|o| o.resolution == bage::facts::Resolution::ImportedName)
            .map(|o| {
                let call = facts
                    .macro_calls
                    .iter()
                    .position(|span| span.contains(&o.start_byte));
                (o.name.as_str(), call)
            })
            .collect();
        assert_eq!(imported, [("a", Some(0)), ("b", Some(0)), ("c", None)]);

        let (_, facts) = parser
            .parse_with_facts(
                Utf8Path::new("src/a.ts"),
                b"import { a } from './b';\nexport function f() { return a(); }\n",
                |_| None,
            )
            .expect("parse");
        assert!(facts.expect("typescript has facts").macro_calls.is_empty());
    }

    /// Every column the parser hands out — block, site, run between blocks,
    /// whole file — is the byte column a line table gives for the same byte,
    /// on LF, CRLF and multi-byte text alike.
    #[test]
    fn every_column_is_the_line_tables_column_for_its_byte() {
        let cases = [
            (
                "lib.rs",
                "//! doc\nuse std::fs::File;\n\nfn één() {\n    File::open(\"é\").ok();\n}\n\nstruct S { a: u8 }\n",
            ),
            (
                "crlf.rs",
                "fn a() {\r\n    drop(1);\r\n}\r\n\r\nfn b() {}\r\n",
            ),
            (
                "m.py",
                "import os\n\nclass K:\n    def f(self):\n        open('x')\n",
            ),
            ("data.json", "{\"a\": {\"b\": 1}, \"ü\": [1, 2]}"),
            ("notes.txt", "one\n\ntwo"),
        ];
        for (name, src) in cases {
            let parsed = FileParser::new()
                .parse_bytes(Utf8Path::new(name), src.as_bytes())
                .expect("parse");
            let lines = LineIndex::new(src.as_bytes());
            let check = |what: &str, locator: &Locator| {
                let at = |byte: u64| {
                    let (line, col) = lines.position_for_byte(byte as usize);
                    (line as u32, col as u32)
                };
                assert_eq!(
                    (locator.start_line, locator.start_col),
                    at(locator.start_byte),
                    "{name} {what} start"
                );
                assert_eq!(
                    (locator.end_line, locator.end_col),
                    at(locator.end_byte),
                    "{name} {what} end"
                );
            };
            for block in &parsed.blocks {
                check(&format!("block {}", block.name), &block.locator);
            }
            for site in &parsed.sites {
                check(&format!("site {}", site.name), &site.locator);
            }
            for gap in &parsed.gaps {
                check("gap", &gap.locator);
            }
            check("file", parsed.locator.as_ref().expect("utf-8 file"));
        }
    }

    /// A declaration's name start is the name the grammar read, never the
    /// first match of its text: a decorator spelling the name comes first in a
    /// Python definition, and a Go method shares its receiver's type name.
    #[test]
    fn a_name_start_points_at_the_declared_name() {
        let python = "@register(\"handle\")\ndef handle():\n    pass\n";
        let go = "package m\n\ntype Area struct{}\n\nfunc (Area Area) Area() int { return 1 }\n";
        let cases = [
            (
                "m.py",
                python,
                "handle",
                ["function_definition"].as_slice(),
                python.find("def handle").expect("def") + "def ".len(),
            ),
            (
                "m.go",
                go,
                "Area",
                ["method_declaration"].as_slice(),
                go.find(") Area()").expect("method") + ") ".len(),
            ),
        ];
        for (name, src, declared, kinds, expected) in cases {
            let parsed = FileParser::new()
                .parse_bytes(Utf8Path::new(name), src.as_bytes())
                .expect("parse");
            let mut checked = 0;
            for block in parsed
                .blocks
                .iter()
                .filter(|b| b.name == declared && kinds.contains(&b.kind.as_str()))
            {
                let at = block.name_start.expect("a named block has a name start") as usize;
                assert_eq!(
                    at, expected,
                    "{name} {}: the name the grammar read",
                    block.kind
                );
                checked += 1;
            }
            assert_eq!(checked, kinds.len(), "{name}: {:?}", parsed.blocks);
        }
    }

    /// A declaration's stored content holds its doc comment and its
    /// attributes: the developer ruled both part of the item. The file's own
    /// inner doc, past a blank line, and the code above stay outside it.
    #[test]
    fn a_declaration_holds_its_doc_comment_and_attributes() {
        let cases = [
            (
                "lib.rs",
                "//! File.\n\n/// Doc.\n#[inline]\npub fn f() {}\n",
                "f",
                "/// Doc.\n#[inline]\npub fn f() {}",
            ),
            (
                "lib.rs",
                "pub trait Shape {}\n\n/// Doc.\npub trait Area {}\n",
                "Area",
                "/// Doc.\npub trait Area {}",
            ),
            (
                "m.ts",
                "/**\n * Doc.\n */\nfunction g() {}\n",
                "g",
                "/**\n * Doc.\n */\nfunction g() {}",
            ),
            (
                "m.ts",
                "const a = 1;\n// Doc.\nfunction h() {}\n",
                "h",
                "// Doc.\nfunction h() {}",
            ),
        ];
        for (name, src, declared, own) in cases {
            let parsed = crate::testing::shipped_parser()
                .parse_bytes(Utf8Path::new(name), src.as_bytes())
                .expect("parse");
            let block = parsed
                .blocks
                .iter()
                .find(|b| b.name == declared)
                .unwrap_or_else(|| panic!("{name}: {declared} in {:?}", parsed.blocks));
            assert_eq!(block.content.as_deref(), Some(own), "{name} {declared}");
        }
    }

    /// A trait impl is named `<Type as Trait>`, which no node of the source
    /// spells, so it has no name start: asked at its type, a server would
    /// answer about the type and every impl of it. An inherent impl is named
    /// by its type, which it spells.
    #[test]
    fn a_name_no_node_spells_has_no_name_start() {
        let src = "struct BlobRef;\nimpl BlobRef { fn new() {} }\nimpl Validate for BlobRef {}\n";
        let parsed = FileParser::new()
            .parse_bytes(Utf8Path::new("lib.rs"), src.as_bytes())
            .expect("parse");
        let start = |name: &str| {
            parsed
                .blocks
                .iter()
                .find(|b| b.kind == "impl_item" && b.name == name)
                .unwrap_or_else(|| panic!("no impl named {name}: {:?}", parsed.blocks))
                .name_start
        };
        assert_eq!(
            start("BlobRef"),
            Some(src.find("impl BlobRef").expect("inherent") as u64 + 5)
        );
        assert_eq!(start("<BlobRef as Validate>"), None);
    }

    /// Placing every position must cost one pass over the text, never one per
    /// position: a minified file holds hundreds of thousands of blocks on ONE
    /// line, where a scan back to the line start per position is quadratic.
    /// Both shapes finish far inside the bound a quadratic placement (minutes)
    /// cannot meet.
    #[test]
    fn a_one_line_5_mb_json_and_a_200k_line_file_parse_in_linear_time() {
        let mut minified = String::from("{\"items\":[");
        let mut n = 0;
        while minified.len() < 5 * 1024 * 1024 {
            if n > 0 {
                minified.push(',');
            }
            minified.push_str(&format!(
                "{{\"id\":{n},\"name\":\"n{n}\",\"tags\":[\"a\",\"b\"],\"meta\":{{\"k\":\"v{n}\"}}}}"
            ));
            n += 1;
        }
        minified.push_str("]}");
        let tall: String = (0..200_000).map(|i| format!("line {i}\n")).collect();

        for (name, src) in [("big.json", minified), ("tall.txt", tall)] {
            let started = std::time::Instant::now();
            let parsed = FileParser::new()
                .parse_bytes(Utf8Path::new(name), src.as_bytes())
                .expect("parse");
            let took = started.elapsed();
            assert!(
                parsed.blocks.len() > 100_000,
                "{name}: {}",
                parsed.blocks.len()
            );
            assert!(
                took < std::time::Duration::from_secs(30),
                "{name}: {} blocks placed in {took:?}",
                parsed.blocks.len()
            );
        }
    }

    /// The blocks of `src` whose kind is one of `kinds`, as (kind, content),
    /// in source order.
    fn blocks_of(path: &str, src: &str, kinds: &[&str]) -> Vec<(String, String)> {
        crate::testing::shipped_parser()
            .parse_bytes(Utf8Path::new(path), src.as_bytes())
            .expect("parse")
            .blocks
            .into_iter()
            .filter(|b| kinds.contains(&b.kind.as_str()))
            .map(|b| (b.kind, b.content.expect("UTF-8 source")))
            .collect()
    }

    /// An item takes in every line directly above it back to the nearest
    /// blank line that starts in its own column, its attributes and
    /// decorators wherever they sit, and the `export` it is declared under.
    /// Code, a Rust inner doc comment, a container's opening line, a line out
    /// of the item's column and an earlier item stop it; a block of an
    /// attaching kind is no node of its own. An item starts at the first
    /// token of its top line, never at the indentation before it.
    #[test]
    fn an_item_takes_in_the_block_above_it() {
        type Case = (
            &'static str,
            &'static str,
            &'static str,
            &'static [(&'static str, &'static str)],
            &'static [&'static str],
        );
        let cases: &[Case] = &[
            (
                "doc and attribute",
                "lib.rs",
                "/// d\n#[inline]\nfn f() {}\n",
                &[("function_item", "/// d\n#[inline]\nfn f() {}")],
                &["attribute_item"],
            ),
            (
                "a comment past a blank line stays outside",
                "lib.rs",
                "// loose\n\n/// d\nfn f() {}\n",
                &[("function_item", "/// d\nfn f() {}")],
                &[],
            ),
            (
                "a file header stays with the file",
                "lib.rs",
                "//! header\n\nfn f() {}\n",
                &[("function_item", "fn f() {}")],
                &[],
            ),
            (
                "an attribute is the item's across a blank line",
                "lib.rs",
                "#[test]\n\nfn f() {}\n",
                &[("function_item", "#[test]\n\nfn f() {}")],
                &["attribute_item"],
            ),
            (
                "a method stops at its container's opening line",
                "lib.rs",
                "impl A {\n    /// m\n    #[inline]\n    fn m() {}\n}\n",
                &[
                    (
                        "impl_item",
                        "impl A {\n    /// m\n    #[inline]\n    fn m() {}\n}",
                    ),
                    ("function_item", "/// m\n    #[inline]\n    fn m() {}"),
                ],
                &["attribute_item"],
            ),
            (
                "a method stops at a container opening over several lines",
                "lib.rs",
                "impl<T> A<T>\nwhere\n    T: Copy,\n{\n    // m\n    fn m() {}\n}\n",
                &[("function_item", "// m\n    fn m() {}")],
                &[],
            ),
            (
                "a field takes its attribute",
                "lib.rs",
                "struct S {\n    #[serde(default)]\n    a: u8,\n}\n",
                &[
                    (
                        "struct_item",
                        "struct S {\n    #[serde(default)]\n    a: u8,\n}",
                    ),
                    ("field_declaration", "#[serde(default)]\n    a: u8"),
                ],
                &["attribute_item"],
            ),
            (
                "an inner attribute stays a node and stops the item",
                "lib.rs",
                "#![allow(x)]\nfn f() {}\n",
                &[
                    ("inner_attribute_item", "#![allow(x)]"),
                    ("function_item", "fn f() {}"),
                ],
                &[],
            ),
            (
                "an attribute on no item stays a node",
                "lib.rs",
                "fn f() {\n    #[rustfmt::skip]\n    g();\n}\n",
                &[
                    (
                        "function_item",
                        "fn f() {\n    #[rustfmt::skip]\n    g();\n}",
                    ),
                    ("attribute_item", "#[rustfmt::skip]"),
                ],
                &[],
            ),
            (
                "an item with nothing above it starts where its declaration starts",
                "lib.rs",
                "impl A {\n    fn m() {}\n}\n",
                &[("function_item", "fn m() {}")],
                &[],
            ),
            (
                "a block doc comment joins whole",
                "lib.rs",
                "impl A {\n    /**\n     * d\n     */\n    fn m() {}\n}\n",
                &[("function_item", "/**\n     * d\n     */\n    fn m() {}")],
                &[],
            ),
            (
                "a header comment with no blank line below joins the first item",
                "lib.rs",
                "// header\nfn f() {}\n",
                &[("function_item", "// header\nfn f() {}")],
                &[],
            ),
            (
                "an inner line doc stays with the file",
                "lib.rs",
                "//! docs\nmod a;\n",
                &[("mod_item", "mod a;")],
                &[],
            ),
            (
                "an inner block doc stays with the file",
                "lib.rs",
                "/*! docs */\nfn g() {}\n",
                &[("function_item", "fn g() {}")],
                &[],
            ),
            (
                "an inner doc stays with its module",
                "lib.rs",
                "mod m {\n //! d\n fn f(){} }\n",
                &[("function_item", "fn f(){}")],
                &[],
            ),
            (
                "a comment deeper than the item stays outside it",
                "lib.rs",
                "impl A {\n    fn a() {}\n        // deeper\n    fn b() {}\n}\n",
                &[
                    ("function_item", "fn a() {}"),
                    ("function_item", "fn b() {}"),
                ],
                &[],
            ),
            (
                "a comment in the item's column joins it",
                "lib.rs",
                "impl A {\n    fn a() {}\n    // about b\n    fn b() {}\n}\n",
                &[
                    ("function_item", "fn a() {}"),
                    ("function_item", "// about b\n    fn b() {}"),
                ],
                &[],
            ),
            (
                "the tail of a Python body stays outside the next function",
                "m.py",
                "def a():\n    x = 1\n    # note\ndef b():\n    pass\n",
                &[
                    ("function_definition", "def a():\n    x = 1\n    # note"),
                    ("function_definition", "def b():\n    pass"),
                ],
                &[],
            ),
            (
                "a TypeScript member takes its decorator and the doc above it",
                "m.ts",
                "class A {\n  /** d */\n  @dec()\n  m() {}\n}\n",
                &[("method_definition", "/** d */\n  @dec()\n  m() {}")],
                &[],
            ),
            (
                "a TypeScript member takes every decorator, one holding a function",
                "m.ts",
                "class A {\n  @a\n  @Get(() => B)\n  m() {}\n}\n",
                &[
                    ("method_definition", "@a\n  @Get(() => B)\n  m() {}"),
                    ("arrow_function", "() => B"),
                ],
                &[],
            ),
            (
                "a JavaScript method holds its decorators itself",
                "m.js",
                "class A {\n  /** d */\n  @dec()\n  m() {}\n}\n",
                &[("method_definition", "/** d */\n  @dec()\n  m() {}")],
                &[],
            ),
            (
                "a TSX member takes its decorator and the doc above it",
                "m.tsx",
                "class A {\n  /** d */\n  @dec()\n  m() {}\n}\n",
                &[("method_definition", "/** d */\n  @dec()\n  m() {}")],
                &[],
            ),
            (
                "a decorated exported class holds the function its decorator holds",
                "m.ts",
                "@Mod(() => B)\nexport class A {}\n",
                &[
                    ("class_declaration", "@Mod(() => B)\nexport class A {}"),
                    ("arrow_function", "() => B"),
                ],
                &[],
            ),
            (
                "an export of no declaration is no item's",
                "m.ts",
                "export { x };\nfunction g() {}\n",
                &[("function_declaration", "function g() {}")],
                &[],
            ),
            (
                "an earlier item and its trailing comment stop the next",
                "lib.rs",
                "fn a() {} // x\n// about b\nfn b() {}\n",
                &[
                    ("function_item", "fn a() {}"),
                    ("function_item", "// about b\nfn b() {}"),
                ],
                &[],
            ),
            (
                "a decorated function is one unit",
                "m.py",
                "@dec\ndef f():\n    pass\n",
                &[("function_definition", "@dec\ndef f():\n    pass")],
                &["decorated_definition"],
            ),
            (
                "a decorated method takes its comment and decorator",
                "m.py",
                "class A:\n    # note\n    @staticmethod\n    def m():\n        pass\n",
                &[
                    (
                        "class_definition",
                        "class A:\n    # note\n    @staticmethod\n    def m():\n        pass",
                    ),
                    (
                        "function_definition",
                        "# note\n    @staticmethod\n    def m():\n        pass",
                    ),
                ],
                &["decorated_definition"],
            ),
            (
                "an exported function starts at its line",
                "m.ts",
                "/** d */\nexport function f() {}\n",
                &[("function_declaration", "/** d */\nexport function f() {}")],
                &[],
            ),
            (
                "a decorated exported class takes its decorator",
                "m.ts",
                "@dec\nexport class A {}\n",
                &[("class_declaration", "@dec\nexport class A {}")],
                &[],
            ),
            (
                "a function bound mid-line keeps its start",
                "m.ts",
                "const f = () => 1;\n",
                &[
                    ("lexical_declaration", "const f = () => 1;"),
                    ("arrow_function", "() => 1"),
                ],
                &[],
            ),
            (
                "a Go doc comment joins its function",
                "m.go",
                "package m\n\n// F does.\nfunc F() {}\n",
                &[("function_declaration", "// F does.\nfunc F() {}")],
                &[],
            ),
            (
                "pairs on one line keep their starts",
                "c.json",
                "{\"a\": 1, \"b\": 2}\n",
                &[("pair", "\"a\": 1"), ("pair", "\"b\": 2")],
                &[],
            ),
        ];
        let mut got = Vec::new();
        let mut want = Vec::new();
        for (case, path, src, expected, absent) in cases {
            let mut kinds: Vec<&str> = expected.iter().map(|(kind, _)| *kind).collect();
            kinds.extend(absent.iter());
            got.push((*case, blocks_of(path, src, &kinds)));
            want.push((
                *case,
                expected
                    .iter()
                    .map(|(kind, content)| ((*kind).to_owned(), (*content).to_owned()))
                    .collect::<Vec<_>>(),
            ));
        }
        assert_eq!(got, want);
    }

    /// A widened item's locator is its own: the region hash covers the wider
    /// bytes, the start line and column are where it now starts, and the
    /// name a language server is asked about is still the name.
    #[test]
    fn a_widened_item_hashes_and_places_its_own_bytes() {
        let src = "use a::b;\n\n/// d\n#[inline]\nfn f() {}\n";
        let parsed = crate::testing::shipped_parser()
            .parse_bytes(Utf8Path::new("lib.rs"), src.as_bytes())
            .expect("parse");
        let f = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .expect("the function");
        let start = src.find("/// d").expect("doc");
        assert_eq!(
            (
                f.locator.start_byte,
                f.locator.start_line,
                f.locator.start_col
            ),
            (start as u64, 3, 0)
        );
        assert_eq!(
            f.locator.region_hash.as_str(),
            hash_region(src.as_bytes(), start, f.locator.end_byte as usize)
        );
        assert_eq!(f.name_start, Some(src.find("f()").expect("name") as u64));
    }

    /// A language declared with no kind holds no entry: its kinds are none,
    /// and the declaration equals one that never named it, so two hosts that
    /// differ only by an empty list cut items alike.
    #[test]
    fn an_empty_attaching_list_declares_nothing() {
        let empty = Attaching::new([("go".to_owned(), BTreeSet::new())]);
        assert!(empty.kinds("go").is_empty());
        assert_eq!(empty, Attaching::default());
        let rust = |extra: Option<&str>| {
            Attaching::new(
                [(
                    "rust".to_owned(),
                    BTreeSet::from(["attribute_item".to_owned()]),
                )]
                .into_iter()
                .chain(extra.map(|language| (language.to_owned(), BTreeSet::new()))),
            )
        };
        assert_eq!(rust(Some("go")), rust(None));
    }

    /// A parser no host declared kinds for attaches none: an attribute stays
    /// a block of its own, and the item below it takes in nothing above the
    /// attribute's code. A host that ingests declares its kinds.
    #[test]
    fn a_parser_with_no_declared_kind_attaches_nothing() {
        let src = "/// d\n#[inline]\nfn f() {}\n";
        let blocks: Vec<(String, Option<String>)> = FileParser::new()
            .parse_bytes(Utf8Path::new("lib.rs"), src.as_bytes())
            .expect("parse")
            .blocks
            .into_iter()
            .map(|b| (b.kind, b.content))
            .collect();
        assert_eq!(
            blocks,
            [
                (
                    "attribute_item".to_owned(),
                    Some("/// d\n#[inline]".to_owned())
                ),
                ("function_item".to_owned(), Some("fn f() {}".to_owned())),
            ]
        );
    }
}
