//! Parser port: wraps `bage::parser::Adapter` + `bage::inspect::read_blocks`
//! so every other `hylla-ingest` module consumes one typed [`ParsedFile`]
//! shape instead of re-deriving locators from raw `bage::inspect::Block`s.
//!
//! `bage::inspect::outline` deliberately is NOT used directly here — it
//! returns `Vec<Symbol>` with no `region_hash`, so it cannot ground a
//! [`hylla_model::Locator`] (the OCC anchor the GDD edit leg needs later).
//! `read_blocks` is the thin wrapper that already computes `region_hash` per
//! block via `bage::region::hash_region`; this module only adds the
//! whole-file raw/normalized hashes and the byte-column derivation that
//! `bage::inspect::Block` does not carry (it exposes byte offsets + lines,
//! not columns).
//!
//! `Lang::for_path` is TOTAL (anything without a registered grammar resolves
//! to `Lang::Text`), so [`ParserPort::parse_file`] never fails because of an
//! unrecognized extension — every byte-addressable file parses, worst case
//! into the line-per-block text fallback.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::inspect::{
    self, ExportFact, Facts, ImportFact, OpenedFile, ScopeTree, Scopes, Tier2Family,
};
use bage::parser::{Adapter, Lang, Node as SyntaxNode, ParseError, ParserPort as BageParserPort};
use bage::region::hash_region;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{HashHex, Locator, LocatorError, ReExportRule};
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
    /// The file changed on disk BETWEEN the first parse (node content/hashes)
    /// and the linkage re-read (a second `std::fs::read`): a concurrent editor
    /// save inside the ingest window. The two passes would otherwise ground
    /// node content on `expected` bytes and `imports` edges on `actual` bytes in
    /// the SAME atomic apply — a silent content/edge divergence. Fail loud so
    /// the run journal wipes+redoes (SPEC §1.1.22 NO SILENT CAPS) rather than
    /// commit a split-brain file. Removed once the single-parse widening lands.
    #[error("file {path} changed between parse and linkage re-read (raw hash {} -> {})", .expected.as_str(), .actual.as_str())]
    ContentChanged {
        path: Utf8PathBuf,
        expected: HashHex,
        actual: HashHex,
    },
    /// The linkage re-read's raw digest string from bage failed [`HashHex::parse`]
    /// (not a fixed 16-hex value) — a bage regression, not a content change. Kept
    /// DISTINCT from [`ContentChanged`] so the error never asserts a false
    /// `expected != actual` divergence with a self-contradictory identical pair;
    /// the malformed digest is carried verbatim for diagnosis. Practically
    /// unreachable (bage `raw_hash` is a fixed 16-hex digest), surfaced not
    /// panicked (SPEC §1.1.22 NO SILENT CAPS).
    ///
    /// [`ContentChanged`]: ParseFileError::ContentChanged
    #[error("malformed raw digest {digest:?} from bage on re-read of {path}")]
    MalformedDigest { path: Utf8PathBuf, digest: String },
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
    /// decl node per SPEC §6.2 content-duplication (DL-45 FULL conformance).
    /// Byte-for-byte the file source, never normalized/lossy. `None` iff the
    /// file is not valid UTF-8 (bage still hashes/parses raw bytes, but no
    /// lossless `String` slice exists — absence, NOT a lossy substitution).
    pub content: Option<String>,
}

/// One tier-2 analysis-substrate site (bage `tier2_sites`, DL-45 / SPEC
/// §6.7.8): a resource/control-flow signal — allocation, resource
/// acquire/release, early return, panic, defer, spawn, lock acquire/release —
/// selected over the SAME parse tree as [`ParsedBlock`] but from a SEPARATE
/// surface so the tier-1 declaration outline stays byte-identical.
///
/// Unlike [`ParsedBlock`], a site carries NO slot-registry identity: sites are
/// DISPOSABLE (re-derived every parse, never anchored across edits), so the
/// code builder mints a deterministic id from (enclosing decl, family,
/// intra-parent ordinal) alone — never a content/ordinal anchor. Overlap is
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
    /// own content (SPEC §6.2 content-duplication).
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
    /// error, per bage's tier-2 contract §8b).
    pub sites: Vec<ParsedSite>,
    /// The whole-file source text (byte-for-byte the bytes read from disk).
    /// `None` iff the file is not valid UTF-8 (see [`ParsedBlock::content`]).
    pub content: Option<String>,
    /// The file's own `[0, len)` region. The holder node is a LOCATED region
    /// like any piece, which is what lets a reader address its bytes without
    /// a second copy of them (DL-348 item 7) and what lets a data file whose
    /// unit IS the file resolve its embedding input from the range.
    /// `None` iff the file is not valid UTF-8: there is then no text region
    /// to address, and the holder keeps the locator-less shape that marks it
    /// unembeddable.
    pub locator: Option<Locator>,
    /// Runs between blocks, per container, in source order; empty when the
    /// file has no blocks (the file is then its own single piece).
    pub gaps: Vec<ParsedGap>,
}

/// One file's cross-file linkage FACTS (bage `extract_facts`, §8c / XB1): the
/// structured import/re-export/export constructs the corpus-level XH2 pass
/// joins into real `imports` edges. A SEPARATE surface from [`ParsedBlock`]
/// (tier-1 outline) and [`ParsedSite`] (tier-2 substrate) so the anchored node
/// contract stays byte-identical; facts are DISPOSABLE (re-derived per parse,
/// never anchored) so this carries no locator/identity.
///
/// `file_path` is root-relative (the same string [`ParsedFile::file_path`] and
/// the code builder's file-node id key on), which is also the space the XH2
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
/// FACTS the XH2 `imports` pass joins into edges, PLUS the lexical
/// [`ScopeTree`] (occurrences + typed resolutions) the XH3 `references` pass
/// joins into decl→decl edges. Both are DISPOSABLE bage surfaces re-derived per
/// parse (never anchored); grouped so the SINGLE re-parse in
/// [`FileParser::extract_linkage`] yields both without a third parse. `scopes`
/// is `None` for a language bage has no scope model for (`Scopes::Unsupported`)
/// — a typed absence the reference pass branches on, never an empty tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    /// Import/export/re-export FACTS (bage `extract_facts`, §8c).
    pub linkage: FileLinkage,
    /// Lexical scope tree: per-scope bindings + resolved value-identifier
    /// occurrences (bage `extract_scopes`, §8d). `None` = unsupported language.
    pub scopes: Option<ScopeTree>,
    /// Every statement the language's declared rule reads as a re-export, in
    /// source order; empty when no rule is declared for the language.
    pub re_exports: Vec<ReExportSite>,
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

/// Wraps a `bage::parser::Adapter` behind the one call `hylla-ingest` needs:
/// read a file, route its language, parse, and emit a [`ParsedFile`].
///
/// A thin newtype rather than calling `bage` free functions inline so the
/// `Adapter` (which owns the registered tree-sitter grammars) is constructed
/// once and reused across a whole ingest run instead of per file.
pub struct FileParser {
    adapter: Adapter,
    hasher: XxHasher,
}

impl Default for FileParser {
    fn default() -> Self {
        Self::new()
    }
}

impl FileParser {
    /// Builds a parser with every bage grammar registered.
    pub fn new() -> Self {
        Self {
            adapter: Adapter::new(),
            hasher: XxHasher,
        }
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
        // Content grounding (SPEC §6.2) needs a lossless `str` view of the
        // exact bytes. bage still parses/hashes raw bytes, so a non-UTF-8
        // file is NOT a parse failure (would regress ingest of odd-encoding
        // files + the GDD anchor hash-parity fixtures); instead `content`
        // is `None` — honest absence, never a lossy `from_utf8_lossy`
        // substitution that would break "content == EXACT source slice".
        let text: Option<&str> = std::str::from_utf8(src).ok();
        let lang = Lang::for_path(file_path.as_str());
        let tree = self
            .adapter
            .parse(lang, src)
            .map_err(|source| ParseFileError::Parse {
                path: file_path.to_owned(),
                lang,
                source,
            })?;
        let opened = OpenedFile {
            path: file_path.as_str().to_owned(),
            lang,
            tree,
        };

        // bage's XxHasher always emits a 16-char lowercase-hex xxh64 digest
        // (format!("{:016x}", ...)) — HashHex::parse cannot reject it, so an
        // internal-invariant `expect` documents that rather than threading a
        // dead error branch through this function's signature.
        let file_raw_hash = HashHex::parse(raw_hash(&self.hasher, src))
            .expect("bage XxHasher always emits a well-formed 16-char hex digest");
        let file_norm_hash = HashHex::parse(norm_hash(&self.hasher, src))
            .expect("bage XxHasher always emits a well-formed 16-char hex digest");

        let blocks = inspect::read_blocks(&opened, false)
            .into_iter()
            .map(|block| {
                let start_col = byte_col(src, block.start_byte);
                let end_col = byte_col(src, block.end_byte);
                let region_hash = HashHex::parse(block.region_hash.clone())
                    .expect("bage region_hash is always a well-formed 16-char hex digest");
                let locator = Locator {
                    file_path: file_path.to_owned(),
                    start_byte: block.start_byte as u64,
                    end_byte: block.end_byte as u64,
                    start_line: block.start_line as u32,
                    start_col,
                    end_line: block.end_line as u32,
                    end_col,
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
                Ok(ParsedBlock {
                    kind: block.kind,
                    name: block.name,
                    locator,
                    content,
                })
            })
            .collect::<Result<Vec<_>, ParseFileError>>()?;

        // Tier-2 sites over the SAME tree (separate surface from
        // `read_blocks`, so the tier-1 outline stays byte-identical). bage
        // guarantees each emitted site's byte range is in-bounds + valid
        // UTF-8 (OOB/non-UTF-8 sites skipped wholesale), so `content` is
        // always the lossless source slice; the locator only adds the columns
        // + file hashes bage's `Site` does not carry.
        let sites = inspect::tier2_sites(&opened)
            .into_iter()
            .map(|site| {
                let start_col = byte_col(src, site.start_byte);
                let end_col = byte_col(src, site.end_byte);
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
            &blocks,
            &file_raw_hash,
            &file_norm_hash,
        )?;

        let locator = text.map(|_| Locator {
            file_path: file_path.to_owned(),
            start_byte: 0,
            end_byte: src.len() as u64,
            start_line: 1,
            start_col: 0,
            end_line: line_count(src),
            end_col: byte_col(src, src.len()),
            region_hash: HashHex::parse(hash_region(src, 0, src.len()))
                .expect("bage region_hash is always a well-formed 16-char hex digest"),
            file_raw_hash: file_raw_hash.clone(),
            file_norm_hash: file_norm_hash.clone(),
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
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(
            src.iter()
                .enumerate()
                .filter(|(_, b)| **b == b'\n')
                .map(|(i, _)| i + 1),
        )
        .collect();
    let line_of = |offset: usize| line_starts.partition_point(|&s| s <= offset) as u32;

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
            out.push(ParsedGap {
                parent,
                locator: Locator {
                    file_path: file_path.to_owned(),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: line_of(s),
                    start_col: byte_col(src, s),
                    end_line: line_of(e),
                    end_col: byte_col(src, e),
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

impl FileParser {
    /// Extracts the cross-file [`FileFacts`] for `file_path` — the bage
    /// import/export FACTS (§8c) the corpus-level XH2 `imports` pass joins into
    /// edges, PLUS the lexical scope tree (§8d) the XH3 `references` pass joins
    /// into decl→decl edges. Both come off the SAME re-parse (no third parse).
    ///
    /// A SEPARATE, lighter pass than [`Self::parse_file`]: it reads + parses the
    /// file and runs `extract_facts` + `extract_scopes` only (no outline/tier-2/
    /// hashing/content).
    /// The XH2 resolution pass runs AFTER the parallel build fan-out (the
    /// single-writer seam), where the worker's `ParsedFile` is already dropped,
    /// so facts are re-derived here rather than threaded through the runner's
    /// `Send`-safe output (a future unit widening that output removes the second
    /// parse). `Facts::Unsupported` (a language with no bage query set, or the
    /// text fallback) yields `None` — a typed absence, never a guessed fact.
    ///
    /// `expected_raw_hash` = the raw-byte hash the FIRST parse ([`Self::parse_file`]
    /// via `run_bage_file`) computed for the same file; this re-read's raw hash
    /// is cross-checked against it and a mismatch is fail-loud
    /// [`ParseFileError::ContentChanged`] — closing the TOCTOU window where an
    /// editor save between the two reads would ground node content and `imports`
    /// edges on DIFFERENT bytes inside one atomic apply. `None` skips the check
    /// (the markdown route yields no linkage and computes no first-parse hash).
    ///
    /// # Errors
    /// [`ParseFileError::Read`]/[`ParseFileError::Parse`] on I/O or a parse
    /// failure — surfaced (never a silent empty linkage that would drop real
    /// cross-file edges); [`ParseFileError::ContentChanged`] on a mid-ingest edit.
    pub fn extract_linkage(
        &self,
        file_path: &Utf8Path,
        expected_raw_hash: Option<&HashHex>,
    ) -> Result<Option<FileFacts>, ParseFileError> {
        self.extract_linkage_in(Utf8Path::new(""), file_path, expected_raw_hash)
    }

    /// [`Self::extract_linkage`] reading `root/file_path` and keying the facts
    /// on root-relative `file_path`, like [`Self::parse_file_in`].
    ///
    /// # Errors
    /// As [`Self::extract_linkage`].
    pub fn extract_linkage_in(
        &self,
        root: &Utf8Path,
        file_path: &Utf8Path,
        expected_raw_hash: Option<&HashHex>,
    ) -> Result<Option<FileFacts>, ParseFileError> {
        let read_path = root.join(file_path);
        let src = std::fs::read(&read_path).map_err(|source| ParseFileError::Read {
            path: read_path.clone(),
            source,
        })?;
        self.extract_linkage_bytes(file_path, &src, expected_raw_hash)
    }

    /// [`Self::extract_linkage`] over `src`, the bytes of root-relative
    /// `file_path`.
    ///
    /// # Errors
    /// As [`Self::extract_linkage`], minus the read.
    pub fn extract_linkage_bytes(
        &self,
        file_path: &Utf8Path,
        src: &[u8],
        expected_raw_hash: Option<&HashHex>,
    ) -> Result<Option<FileFacts>, ParseFileError> {
        self.extract_linkage_declared(file_path, src, expected_raw_hash, |_| None)
    }

    /// [`Self::extract_linkage_bytes`], also reading the re-exports `re_exports`
    /// declares for the file's language — the rule is looked up by the
    /// language's name, so which statements re-export is never decided here.
    ///
    /// # Errors
    /// As [`Self::extract_linkage_bytes`].
    pub fn extract_linkage_declared<'r>(
        &self,
        file_path: &Utf8Path,
        src: &[u8],
        expected_raw_hash: Option<&HashHex>,
        re_exports: impl FnOnce(&str) -> Option<&'r ReExportRule>,
    ) -> Result<Option<FileFacts>, ParseFileError> {
        if let Some(expected) = expected_raw_hash {
            let digest = raw_hash(&self.hasher, src);
            // bage's raw_hash is a fixed 16-hex-char digest, so parse cannot fail
            // on well-formed output; a malformed digest is a bage regression, NOT
            // a content change — surface it as its OWN typed variant carrying the
            // raw string (never a self-contradictory ContentChanged{expected==actual}).
            let actual =
                HashHex::parse(digest.clone()).map_err(|_| ParseFileError::MalformedDigest {
                    path: file_path.to_owned(),
                    digest,
                })?;
            if &actual != expected {
                return Err(ParseFileError::ContentChanged {
                    path: file_path.to_owned(),
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        let lang = Lang::for_path(file_path.as_str());
        let tree = self
            .adapter
            .parse(lang, src)
            .map_err(|source| ParseFileError::Parse {
                path: file_path.to_owned(),
                lang,
                source,
            })?;
        let opened = OpenedFile {
            path: file_path.as_str().to_owned(),
            lang,
            tree,
        };
        let re_exports = re_exports(lang.name())
            .map(|rule| re_export_sites(file_path, &opened.tree.root, rule))
            .unwrap_or_default();
        match inspect::extract_facts(&opened) {
            Facts::Supported { imports, exports } => {
                // Scopes come off the SAME `opened` tree (§8d occurrence
                // resolution): a language with facts but no scope model yields
                // `None` (never an empty tree the reference pass would misread
                // as "resolved, zero occurrences").
                let scopes = match inspect::extract_scopes(&opened) {
                    Scopes::Supported(tree) => Some(tree),
                    Scopes::Unsupported { .. } => None,
                };
                Ok(Some(FileFacts {
                    linkage: FileLinkage {
                        file_path: file_path.to_owned(),
                        lang,
                        imports,
                        exports,
                    },
                    scopes,
                    re_exports,
                }))
            }
            // A declared rule is honoured whether or not bage models the
            // language's imports: dropping its sites would read as "nothing
            // re-exported".
            Facts::Unsupported { .. } if !re_exports.is_empty() => Ok(Some(FileFacts {
                linkage: FileLinkage {
                    file_path: file_path.to_owned(),
                    lang,
                    imports: Vec::new(),
                    exports: Vec::new(),
                },
                scopes: None,
                re_exports,
            })),
            Facts::Unsupported { .. } => Ok(None),
        }
    }
}

/// The 0-based UTF-8 byte offset of `byte_offset` within its line: the
/// distance back to the previous `\n` (or the start of `src` if there is
/// none). `bage::inspect::Block` only carries byte offsets and 1-based line
/// numbers, not columns, so this derives the convenience field
/// [`hylla_model::Locator`] carries alongside the authoritative byte range.
fn byte_col(src: &[u8], byte_offset: usize) -> u32 {
    let bound = byte_offset.min(src.len());
    let line_start = src[..bound]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    (bound - line_start) as u32
}

/// 1-based line number of the position one past the last byte of `src` —
/// the `end_line` of a locator covering the whole file.
fn line_count(src: &[u8]) -> u32 {
    (1 + src.iter().filter(|b| **b == b'\n').count()) as u32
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

    /// SPEC §6.2 / DL-45 FULL conformance: every block's `content` is the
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
        let facts = FileParser::new()
            .extract_linkage_declared(Utf8Path::new(path), src.as_bytes(), None, |language| {
                rules
                    .iter()
                    .find(|r| r.language() == language)
                    .and_then(hylla_model::UnitRules::re_exports)
            })
            .expect("parse")
            .expect("a declared language has facts");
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
        let facts = FileParser::new()
            .extract_linkage_bytes(Utf8Path::new("lib.rs"), b"pub use a::B;\n", None)
            .expect("parse")
            .expect("rust facts");
        assert!(facts.re_exports.is_empty(), "{:?}", facts.re_exports);
    }

    /// Q5 TOCTOU: the matching first-parse hash lets the linkage re-read through;
    /// a STALE expected hash (file edited between the two reads) is fail-loud
    /// [`ParseFileError::ContentChanged`], never a silent content/edge split.
    #[test]
    fn extract_linkage_cross_checks_first_parse_hash() {
        let dir = TempDir::new().expect("create temp dir");
        let path = write_fixture(&dir, "lib.rs", "use crate::api::Thing;\n\nfn work() {}\n");
        let parser = FileParser::new();
        let parsed = parser.parse_file(&path).expect("parse fixture");

        // Correct hash → re-read agrees, facts returned (linkage + scopes).
        let facts = parser
            .extract_linkage(&path, Some(&parsed.file_raw_hash))
            .expect("matching hash passes")
            .expect("rust `use` yields Supported facts");
        assert!(
            !facts.linkage.imports.is_empty(),
            "the `use crate::api::Thing` import is extracted"
        );
        assert!(
            facts.scopes.is_some(),
            "rust has a scope model → Supported scope tree"
        );

        // Stale/mismatched hash → the mid-ingest edit is surfaced, not clobbered.
        let stale = HashHex::parse("0000000000000000").expect("valid 16-hex");
        let err = parser
            .extract_linkage(&path, Some(&stale))
            .expect_err("stale hash must fail loud");
        assert!(
            matches!(err, ParseFileError::ContentChanged { .. }),
            "expected ContentChanged, got {err:?}"
        );

        // `None` skips the check entirely (markdown/doc route).
        assert!(
            parser.extract_linkage(&path, None).is_ok(),
            "None expected-hash skips the cross-check"
        );
    }

    /// R2 NIT: the malformed-digest fallback is its OWN variant, never a
    /// self-contradictory `ContentChanged{expected == actual}`. A real content
    /// change carries DISTINCT expected/actual; the (unreachable) malformed digest
    /// carries the raw string and does not assert a hash transition at all.
    #[test]
    fn malformed_digest_variant_is_distinct_from_content_changed() {
        let path = Utf8PathBuf::from("m.rs");
        let malformed = ParseFileError::MalformedDigest {
            path: path.clone(),
            digest: "not-hex".to_string(),
        };
        let msg = malformed.to_string();
        assert!(
            msg.contains("malformed") && msg.contains("not-hex"),
            "MalformedDigest must surface the raw digest, got {msg:?}"
        );
        assert!(
            !msg.contains("->"),
            "MalformedDigest must NOT claim a hash transition, got {msg:?}"
        );

        let a = HashHex::parse("0000000000000000").expect("16-hex");
        let b = HashHex::parse("1111111111111111").expect("16-hex");
        let changed = ParseFileError::ContentChanged {
            path,
            expected: a.clone(),
            actual: b.clone(),
        };
        assert_ne!(
            a.as_str(),
            b.as_str(),
            "a genuine ContentChanged carries distinct expected/actual"
        );
        assert!(changed.to_string().contains("->"));
    }
}
