//! The text routes a DECLARED file rule chooses, never a parser: the
//! plain-text split for a text file with no parser, `.jsonl` as one record
//! per line, and an env template (`.env.example`) as one entry per variable.
//!
//! All are byte-addressable, so every node carries a real locator and its own
//! bytes, and the nodes under one file PARTITION it: their concatenation is the
//! file byte for byte and each byte is stored once. A file that
//! is not UTF-8, a `.jsonl` line that is not one JSON value, an env template
//! line that is not an assignment, and a character longer than the declared
//! size are each refused by name — never skipped, never read as something
//! weaker. A plain-text file that is not UTF-8 never reaches here: the
//! ingest leaves it out and names it as not read.
//!
//! Every plain-text node carries the `plain-text` label as a field — the
//! label, the splitter version and the size it cut at — so a
//! reader can always tell a size-cut node from a structural one.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::region::hash_region;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore, NodeId, Scope,
    Snapshot, SnapshotWindow, SplitLabel,
};
use thiserror::Error;

use crate::builder::code::BuildOutput;
use crate::builder::ids;
use crate::plan::MintedKinds;
use crate::split::{ClusterOverSize, SPLITTER_VERSION, SplitSize, split_text};

/// The label every plain-text node carries.
pub const PLAIN_TEXT_LABEL: &str = hylla_model::PLAIN_TEXT_LABEL;

/// The label a plain-text split at `size` puts on every node it makes.
#[must_use]
pub fn plain_text_label(size: SplitSize) -> SplitLabel {
    SplitLabel {
        label: PLAIN_TEXT_LABEL.into(),
        splitter_version: SPLITTER_VERSION,
        size_chars: u64::try_from(size.chars()).expect("a declared size fits in u64"),
    }
}
/// A file split as plain text.
pub const PLAIN_TEXT_FILE_KIND: &str = "plain-text.File";
/// One size-cut piece of a plain-text file.
pub const PLAIN_TEXT_CHUNK_KIND: &str = "plain-text.Chunk";
/// A `.jsonl` file.
pub const JSONL_FILE_KIND: &str = "jsonl.File";
/// One line of a `.jsonl` file: one complete JSON value.
pub const JSONL_RECORD_KIND: &str = "jsonl.Record";
/// An env template, `.env.example`.
pub const DOTENV_FILE_KIND: &str = "dotenv.File";
/// One variable of an env template, with the comment and blank lines above
/// it: the comment is what documents the variable.
pub const DOTENV_VARIABLE_KIND: &str = "dotenv.Variable";

/// Why a text-route file cannot be built. Every variant names the file.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum TextRouteError {
    /// The bytes are not UTF-8, so they are not text.
    #[error(
        "{path} is not UTF-8 text (invalid byte at offset {valid_up_to}): it cannot be split as text"
    )]
    NotText {
        /// The file.
        path: Utf8PathBuf,
        /// Length of the longest valid UTF-8 prefix.
        valid_up_to: usize,
    },
    /// A plain-text file holds one character longer than the declared size.
    #[error("{path}: {source}")]
    ClusterOverSize {
        /// The file.
        path: Utf8PathBuf,
        /// Where the character is and how long it is.
        #[source]
        source: ClusterOverSize,
    },
    /// A `.jsonl` line is not exactly one JSON value.
    #[error(
        "{path} line {line} is not one JSON value ({reason}): a `.jsonl` file holds one complete JSON value per line"
    )]
    NotJsonLine {
        /// The file.
        path: Utf8PathBuf,
        /// 1-based line number.
        line: usize,
        /// What the JSON parser reported.
        reason: String,
    },
    /// An env template line is neither a `KEY=value` assignment, a comment
    /// nor blank, or a quoted value never closes.
    #[error(
        "{path} line {line} {reason}: an env template holds `KEY=value` or bare `KEY` lines, `#` comments and blank lines"
    )]
    NotEnvLine {
        /// The file.
        path: Utf8PathBuf,
        /// 1-based line number.
        line: usize,
        /// What is wrong with it.
        reason: &'static str,
    },
}

/// The provenance every plain-text `contains` edge carries: the splitter and
/// its version, and the declared size it cut at.
#[must_use]
pub fn plain_text_provenance(size: SplitSize) -> String {
    format!(
        "hylla-ingest.{PLAIN_TEXT_LABEL}-splitter@{SPLITTER_VERSION} size={}",
        size.chars()
    )
}

/// The pieces a plain-text file splits into at `size`, checked exactly as the
/// build checks it, with nothing minted.
///
/// # Errors
/// [`TextRouteError::NotText`] or [`TextRouteError::ClusterOverSize`].
pub fn plain_text_pieces(
    path: &Utf8Path,
    src: &[u8],
    size: SplitSize,
) -> Result<Vec<String>, TextRouteError> {
    let text = utf8(path, src)?;
    if text.is_empty() {
        return Ok(Vec::new());
    }
    // The plain-text route's own rule, under any type: the route is this
    // call's own default for these files.
    split_text(text, size.chars(), hylla_model::Splitter::Paragraphs).map_err(|source| {
        TextRouteError::ClusterOverSize {
            path: path.to_owned(),
            source,
        }
    })
}

/// The lines of a `.jsonl` file, each with its own line ending, after checking
/// every line is exactly one JSON value.
///
/// # Errors
/// [`TextRouteError::NotText`] or [`TextRouteError::NotJsonLine`].
pub fn jsonl_records<'a>(path: &Utf8Path, src: &'a [u8]) -> Result<Vec<&'a str>, TextRouteError> {
    let text = utf8(path, src)?;
    let records: Vec<&str> = text.split_inclusive('\n').collect();
    for (index, record) in records.iter().enumerate() {
        let value = record
            .strip_suffix('\n')
            .map_or(*record, |v| v.strip_suffix('\r').unwrap_or(v));
        serde_json::from_str::<serde::de::IgnoredAny>(value).map_err(|error| {
            TextRouteError::NotJsonLine {
                path: path.to_owned(),
                line: index + 1,
                reason: error.to_string(),
            }
        })?;
    }
    Ok(records)
}

/// One variable of an env template: the 1-based line its assignment is on,
/// the variable's name, and the byte range of its entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotenvEntry {
    /// 1-based line of the `KEY=value` assignment.
    pub line: usize,
    /// The variable's name.
    pub name: String,
    /// Byte range of the entry: the comment and blank lines above the
    /// assignment, the assignment, and, for the last entry, what follows it.
    pub range: std::ops::Range<usize>,
}

/// The entries of an env template, which tile it: each is one assignment
/// with the comments and blank lines above it, and the last also takes the
/// lines after it. A template with comments and no assignment is one entry
/// named for no variable; an empty one has none.
///
/// A value opening with a quote runs to the matching quote, across lines.
///
/// # Errors
/// [`TextRouteError::NotText`] or [`TextRouteError::NotEnvLine`], naming the
/// first line that is not an assignment, a comment or blank, or the line a
/// quote that never closes opens on.
pub fn dotenv_entries(path: &Utf8Path, src: &[u8]) -> Result<Vec<DotenvEntry>, TextRouteError> {
    let text = utf8(path, src)?;
    let refuse = |line, reason| TextRouteError::NotEnvLine {
        path: path.to_owned(),
        line,
        reason,
    };
    let mut entries: Vec<DotenvEntry> = Vec::new();
    let (mut entry_start, mut offset) = (0usize, 0usize);
    // A quoted value still open: its quote, and the assignment it belongs to.
    let mut open: Option<(char, usize, String)> = None;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        let line = index + 1;
        offset += raw.len();
        let content = raw.trim_end_matches(['\n', '\r']);
        // A byte-order mark is an encoding marker, not part of the first
        // line; it stays in the entry's bytes so the entries still tile.
        let content = if index == 0 {
            content.strip_prefix('\u{feff}').unwrap_or(content)
        } else {
            content
        };
        let assignment = match open.take() {
            Some((quote, at, name)) => {
                if closes(content, quote) {
                    Some((at, name))
                } else {
                    open = Some((quote, at, name));
                    None
                }
            }
            None => {
                let trimmed = content.trim_start();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    None
                } else {
                    let (name, value) =
                        assignment_of(trimmed).ok_or_else(|| refuse(line, "is not a variable"))?;
                    match value.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                        Some(quote) if !closes(&value[1..], quote) => {
                            open = Some((quote, line, name));
                            None
                        }
                        _ => Some((line, name)),
                    }
                }
            }
        };
        if let Some((line, name)) = assignment {
            entries.push(DotenvEntry {
                line,
                name,
                range: entry_start..offset,
            });
            entry_start = offset;
        }
    }
    if let Some((_, at, _)) = open {
        return Err(refuse(at, "opens a quoted value that never closes"));
    }
    if entry_start < text.len() {
        match entries.last_mut() {
            Some(last) => last.range.end = text.len(),
            None => entries.push(DotenvEntry {
                line: 1,
                name: String::new(),
                range: 0..text.len(),
            }),
        }
    }
    Ok(entries)
}

/// The variable name and raw value of a `KEY=value` line (an `export`
/// prefix allowed), or `None` when the line is not one.
///
/// A bare `KEY` line, optionally followed by a `#` comment, names a variable
/// with no value: dotenv loaders read it that way, and in a template it is
/// how a variable is listed without a placeholder.
fn assignment_of(line: &str) -> Option<(String, &str)> {
    let line = line
        .strip_prefix("export")
        .filter(|rest| rest.starts_with([' ', '\t']))
        .map_or(line, str::trim_start);
    let (key, value) = match line.split_once('=') {
        Some(split) => split,
        None => (line.split_once('#').map_or(line, |(key, _)| key), ""),
    };
    let key = key.trim_end();
    let mut chars = key.chars();
    let first = chars.next()?;
    let valid = (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    valid.then(|| (key.to_owned(), value.trim_start()))
}

/// Whether `rest` holds the `quote` that closes a value; inside double
/// quotes a backslash escapes the next character.
fn closes(rest: &str, quote: char) -> bool {
    let mut escaped = false;
    for c in rest.chars() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quote == '"' {
            escaped = true;
        } else if c == quote {
            return true;
        }
    }
    false
}

/// Builds an env template: one [`DOTENV_FILE_KIND`] node and one
/// [`DOTENV_VARIABLE_KIND`] node per entry, id'd by its assignment's line.
///
/// # Errors
/// As [`dotenv_entries`].
pub fn build_dotenv(
    artifact: &ArtifactRef,
    version: Snapshot,
    path: &Utf8Path,
    src: &[u8],
) -> Result<BuildOutput, TextRouteError> {
    let entries = dotenv_entries(path, src)?;
    let text = utf8(path, src)?;
    Ok(build_pieces(
        artifact,
        version,
        path,
        src,
        DOTENV_FILE_KIND,
        entries.iter().map(|entry| {
            let name = if entry.name.is_empty() {
                "comments".to_owned()
            } else {
                entry.name.clone()
            };
            (
                format!("line-{}", entry.line),
                name,
                &text[entry.range.clone()],
            )
        }),
        DOTENV_VARIABLE_KIND,
        "hylla-ingest.dotenv-entries@1",
    ))
}

/// Builds a plain-text file: one [`PLAIN_TEXT_FILE_KIND`] node and one
/// [`PLAIN_TEXT_CHUNK_KIND`] node per piece at `size`.
///
/// # Errors
/// As [`plain_text_pieces`].
pub fn build_plain_text(
    artifact: &ArtifactRef,
    version: Snapshot,
    path: &Utf8Path,
    src: &[u8],
    size: SplitSize,
) -> Result<BuildOutput, TextRouteError> {
    let pieces = plain_text_pieces(path, src, size)?;
    let provenance = plain_text_provenance(size);
    let mut out = build_pieces(
        artifact,
        version,
        path,
        src,
        PLAIN_TEXT_FILE_KIND,
        pieces.iter().enumerate().map(|(n, piece)| {
            let name = format!("chunk-{n}");
            (name.clone(), name, piece.as_str())
        }),
        PLAIN_TEXT_CHUNK_KIND,
        &provenance,
    );
    let label = plain_text_label(size);
    for node in &mut out.nodes {
        node.core.split_label = Some(label.clone());
    }
    Ok(out)
}

/// Builds a `.jsonl` file: one [`JSONL_FILE_KIND`] node and one
/// [`JSONL_RECORD_KIND`] node per line, id'd by its 1-based line number.
///
/// # Errors
/// As [`jsonl_records`].
pub fn build_jsonl(
    artifact: &ArtifactRef,
    version: Snapshot,
    path: &Utf8Path,
    src: &[u8],
) -> Result<BuildOutput, TextRouteError> {
    let records = jsonl_records(path, src)?;
    Ok(build_pieces(
        artifact,
        version,
        path,
        src,
        JSONL_FILE_KIND,
        records.iter().enumerate().map(|(index, record)| {
            let line = index + 1;
            (format!("line-{line}"), format!("line {line}"), *record)
        }),
        JSONL_RECORD_KIND,
        "hylla-ingest.jsonl-lines@1",
    ))
}

/// The kinds a text route stores for one file.
pub(crate) fn minted_kinds(file_kind: &'static str, piece_kind: &'static str) -> MintedKinds {
    let mut kinds = MintedKinds::default();
    kinds.fixed.extend([file_kind, piece_kind]);
    kinds
}

fn utf8<'a>(path: &Utf8Path, src: &'a [u8]) -> Result<&'a str, TextRouteError> {
    std::str::from_utf8(src).map_err(|error| TextRouteError::NotText {
        path: path.to_owned(),
        valid_up_to: error.valid_up_to(),
    })
}

/// The plain-text chunks of the stretches `ranges` of `src`, a file whose
/// own structure holds the rest of its bytes. Each stretch is cut as a
/// plain-text file is, at `size`; its pieces are named `chunk-N`, numbered
/// on from 0 across the stretches, and each carries the plain-text label and
/// a `contains` edge from the file node. No file node is built: the file's
/// own builder makes it.
///
/// # Errors
/// As [`plain_text_pieces`] over a stretch's bytes, with each offset counted
/// from the start of the file.
pub(crate) fn plain_text_chunks_of(
    artifact: &ArtifactRef,
    version: Snapshot,
    path: &Utf8Path,
    src: &[u8],
    ranges: &[std::ops::Range<usize>],
    size: SplitSize,
) -> Result<BuildOutput, TextRouteError> {
    let frame = FileFrame::of(artifact, version, path, src);
    let provenance = plain_text_provenance(size);
    let mut out = BuildOutput::default();
    let mut next = 0usize;
    for range in ranges {
        let from = range.start;
        let pieces = plain_text_pieces(path, &src[range.clone()], size).map_err(|e| match e {
            TextRouteError::NotText { path, valid_up_to } => TextRouteError::NotText {
                path,
                valid_up_to: valid_up_to + from,
            },
            TextRouteError::ClusterOverSize { path, mut source } => {
                source.at_byte += from;
                TextRouteError::ClusterOverSize { path, source }
            }
            other => other,
        })?;
        let first = next;
        next += pieces.len();
        frame.push_pieces(
            &mut out,
            from,
            pieces.iter().enumerate().map(|(n, piece)| {
                let name = format!("chunk-{}", first + n);
                (name.clone(), name, piece.as_str())
            }),
            PLAIN_TEXT_CHUNK_KIND,
            &provenance,
        );
    }
    let label = plain_text_label(size);
    for node in &mut out.nodes {
        node.core.split_label = Some(label.clone());
    }
    Ok(out)
}

/// One file node plus one located node per piece, in order. `pieces` yields
/// `(id segment, name, text)` and must partition `src`.
#[allow(clippy::too_many_arguments)]
fn build_pieces<'a>(
    artifact: &ArtifactRef,
    version: Snapshot,
    path: &Utf8Path,
    src: &[u8],
    file_kind: &str,
    pieces: impl Iterator<Item = (String, String, &'a str)>,
    piece_kind: &str,
    provenance: &str,
) -> BuildOutput {
    let frame = FileFrame::of(artifact, version, path, src);
    let mut out = BuildOutput::default();
    out.nodes.push(node(
        &frame.file_id,
        &frame.scope,
        file_kind,
        &frame.file_segment,
        None,
        None,
        version,
    ));
    frame.push_pieces(&mut out, 0, pieces, piece_kind, provenance);
    out
}

/// What every piece of one file shares: the file, its node's id and the
/// hashes of its bytes.
struct FileFrame<'f> {
    artifact: &'f ArtifactRef,
    version: Snapshot,
    path: &'f Utf8Path,
    src: &'f [u8],
    scope: Scope,
    file_segment: String,
    file_id: NodeId,
    file_raw_hash: HashHex,
    file_norm_hash: HashHex,
}

impl<'f> FileFrame<'f> {
    fn of(artifact: &'f ArtifactRef, version: Snapshot, path: &'f Utf8Path, src: &'f [u8]) -> Self {
        let hasher = XxHasher;
        let file_segment = path.as_str().to_owned();
        Self {
            artifact,
            version,
            path,
            src,
            scope: Scope::Artifact(artifact.clone()),
            file_id: ids::build_id(artifact, std::slice::from_ref(&file_segment)),
            file_segment,
            file_raw_hash: HashHex::parse(raw_hash(&hasher, src))
                .expect("bage XxHasher always emits a well-formed 16-char hex digest"),
            file_norm_hash: HashHex::parse(norm_hash(&hasher, src))
                .expect("bage XxHasher always emits a well-formed 16-char hex digest"),
        }
    }

    /// One located node per piece, laid end to end from byte `from`, each
    /// with a `contains` edge from the file node. `pieces` yields `(id
    /// segment, name, text)`.
    fn push_pieces<'a>(
        &self,
        out: &mut BuildOutput,
        from: usize,
        pieces: impl Iterator<Item = (String, String, &'a str)>,
        piece_kind: &str,
        provenance: &str,
    ) {
        let (mut line, mut col) = advance(1, 0, &self.src[..from]);
        let mut start = from;
        for (segment, name, text) in pieces {
            let end = start + text.len();
            let (end_line, end_col) = advance(line, col, text.as_bytes());
            let locator = Locator {
                file_path: self.path.to_owned(),
                start_byte: start as u64,
                end_byte: end as u64,
                start_line: line,
                start_col: col,
                end_line,
                end_col,
                region_hash: HashHex::parse(hash_region(self.src, start, end))
                    .expect("bage region_hash is always a well-formed 16-char hex digest"),
                file_raw_hash: self.file_raw_hash.clone(),
                file_norm_hash: self.file_norm_hash.clone(),
            };
            let id = ids::build_id(self.artifact, &[self.file_segment.clone(), segment]);
            out.nodes.push(node(
                &id,
                &self.scope,
                piece_kind,
                &name,
                Some(locator),
                Some(text.to_owned()),
                self.version,
            ));
            out.edges.push(Edge {
                from: self.file_id.clone(),
                to: id,
                edge_family: EdgeFamily::Contains,
                relation_kind: None,
                scope: self.scope.clone(),
                algo_provenance: provenance.into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(self.version),
            });
            (start, line, col) = (end, end_line, end_col);
        }
    }
}

/// Line and byte column reached after reading `text` from `(line, col)`.
fn advance(line: u32, col: u32, text: &[u8]) -> (u32, u32) {
    let breaks = u32::try_from(text.iter().filter(|&&b| b == b'\n').count()).unwrap_or(u32::MAX);
    match text.iter().rposition(|&b| b == b'\n') {
        Some(at) => (
            line.saturating_add(breaks),
            u32::try_from(text.len() - at - 1).unwrap_or(u32::MAX),
        ),
        None => (
            line,
            col.saturating_add(u32::try_from(text.len()).unwrap_or(u32::MAX)),
        ),
    }
}

fn node(
    id: &NodeId,
    scope: &Scope,
    kind: &str,
    name: &str,
    locator: Option<Locator>,
    content: Option<String>,
    version: Snapshot,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: kind.into(),
            name: name.into(),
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

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/text", "main").expect("artifact")
    }

    fn size(chars: usize) -> SplitSize {
        SplitSize::checked_against_cap(NonZeroUsize::new(chars).expect("positive"), u64::MAX)
            .expect("under any cap")
    }

    fn snapshot() -> Snapshot {
        Snapshot::committed(1).expect("snapshot")
    }

    /// Every piece's locator names exactly its own bytes, the pieces tile the
    /// file, and each piece's region hash is the hash of that range.
    fn assert_tiles(out: &BuildOutput, src: &[u8]) {
        let mut cursor = 0u64;
        for piece in out.nodes.iter().skip(1) {
            let l = piece.core.locator.as_ref().expect("a piece is located");
            assert_eq!(l.start_byte, cursor, "{} leaves a gap", piece.core.id);
            let bytes = &src[l.start_byte as usize..l.end_byte as usize];
            assert_eq!(
                piece.core.content.as_deref().map(str::as_bytes),
                Some(bytes),
                "{} stores bytes other than its range",
                piece.core.id
            );
            assert_eq!(
                l.region_hash,
                HashHex::parse(hash_region(src, l.start_byte as usize, l.end_byte as usize))
                    .unwrap()
            );
            cursor = l.end_byte;
        }
        assert_eq!(
            cursor,
            src.len() as u64,
            "the pieces stop short of the file"
        );
    }

    #[test]
    fn a_plain_text_file_is_labelled_cut_at_the_size_and_tiled() {
        let src = "First paragraph, short.\n\nSecond paragraph runs a little longer than that.\n\
                   Third line.\n"
            .as_bytes();
        let out = build_plain_text(
            &artifact(),
            snapshot(),
            Utf8Path::new("notes.txt"),
            src,
            size(40),
        )
        .expect("text");

        assert_eq!(out.nodes[0].core.kind.as_str(), PLAIN_TEXT_FILE_KIND);
        assert!(out.nodes.len() > 2, "the file splits: {:?}", out.nodes);
        for piece in &out.nodes[1..] {
            assert_eq!(piece.core.kind.as_str(), PLAIN_TEXT_CHUNK_KIND);
            assert!(piece.core.content.as_ref().unwrap().chars().count() <= 40);
        }
        let label = SplitLabel {
            label: "plain-text".into(),
            splitter_version: SPLITTER_VERSION,
            size_chars: 40,
        };
        for node in &out.nodes {
            assert_eq!(
                node.core.split_label.as_ref(),
                Some(&label),
                "{} carries the label, the splitter version and the size",
                node.core.id
            );
            hylla_model::Validate::validate(node).expect("a labelled node validates");
        }
        assert_eq!(
            out.nodes[1].core.content.as_deref(),
            Some("First paragraph, short.\n\n"),
            "the first cut is at the blank line"
        );
        for edge in &out.edges {
            assert_eq!(edge.from, out.nodes[0].core.id);
            assert_eq!(
                edge.algo_provenance.as_str(),
                format!("hylla-ingest.plain-text-splitter@{SPLITTER_VERSION} size=40"),
                "every piece names the splitter version and the size"
            );
        }
        assert_eq!(out.edges.len(), out.nodes.len() - 1);
        assert_tiles(&out, src);
    }

    /// The plain-text route prefers a blank line over a later line break in
    /// the same window, where the line rule code and PDF use would take the
    /// line break: this fixture cuts differently under the two rules.
    #[test]
    fn a_plain_text_file_cuts_at_a_blank_line_before_a_later_line_break() {
        let src = "Para one.\n\nline two\nline three runs on past the size\n".as_bytes();
        let window = &src[..30];
        assert!(
            window.ends_with(b"line three") && window.starts_with(b"Para one.\n\nline two\n"),
            "the first window holds a blank line, then a later line break"
        );
        let out = build_plain_text(
            &artifact(),
            snapshot(),
            Utf8Path::new("notes.txt"),
            src,
            size(30),
        )
        .expect("text");
        assert_eq!(
            out.nodes[1].core.content.as_deref(),
            Some("Para one.\n\n"),
            "the first cut is at the blank line, not the later line break"
        );
        assert_tiles(&out, src);
    }

    #[test]
    fn a_plain_text_piece_keeps_its_line_and_column() {
        let src = "alpha beta\ngamma delta\nepsilon\n".as_bytes();
        let out = build_plain_text(
            &artifact(),
            snapshot(),
            Utf8Path::new("a.txt"),
            src,
            size(12),
        )
        .expect("text");
        for piece in &out.nodes[1..] {
            let l = piece.core.locator.as_ref().unwrap();
            let before = std::str::from_utf8(&src[..l.start_byte as usize]).unwrap();
            let line = 1 + before.matches('\n').count() as u32;
            let col = before
                .rfind('\n')
                .map_or(before.len(), |nl| before.len() - nl - 1) as u32;
            assert_eq!(
                (l.start_line, l.start_col),
                (line, col),
                "{}",
                piece.core.id
            );
        }
    }

    #[test]
    fn a_binary_file_is_refused_as_not_text() {
        let error = build_plain_text(
            &artifact(),
            snapshot(),
            Utf8Path::new("book.epub"),
            b"PK\x03\x04\xff\xfe",
            size(40),
        )
        .expect_err("zip bytes are not text");
        assert_eq!(
            error,
            TextRouteError::NotText {
                path: "book.epub".into(),
                valid_up_to: 4
            }
        );
        assert!(error.to_string().contains("book.epub"), "{error}");
    }

    #[test]
    fn a_character_over_the_size_is_refused_by_file() {
        let src = "hi \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}".as_bytes();
        let error = build_plain_text(
            &artifact(),
            snapshot(),
            Utf8Path::new("e.txt"),
            src,
            size(4),
        )
        .expect_err("a 5-code-point family at size 4");
        assert!(
            matches!(&error, TextRouteError::ClusterOverSize { path, source } if path == "e.txt" && source.chars == 5),
            "{error:?}"
        );
    }

    #[test]
    fn an_empty_plain_text_file_is_one_file_node() {
        let out = build_plain_text(
            &artifact(),
            snapshot(),
            Utf8Path::new("empty.txt"),
            b"",
            size(4),
        )
        .expect("empty is text");
        assert_eq!(out.nodes.len(), 1);
        assert!(out.edges.is_empty());
    }

    #[test]
    fn a_jsonl_file_is_one_record_per_line_keyed_by_line_number() {
        let src = "{\"id\":1,\"text\":\"a\"}\r\n[1,2,3]\n\"just a string\"\n{\"nested\":{\"k\":[true,null]}}"
            .as_bytes();
        let out = build_jsonl(
            &artifact(),
            snapshot(),
            Utf8Path::new("data/rows.jsonl"),
            src,
        )
        .expect("jsonl");

        assert_eq!(out.nodes[0].core.kind.as_str(), JSONL_FILE_KIND);
        let records: Vec<(&str, &str)> = out.nodes[1..]
            .iter()
            .map(|n| (n.core.id.as_str(), n.core.content.as_deref().unwrap()))
            .collect();
        assert_eq!(
            records,
            [
                (
                    "example/text@main/data/rows.jsonl/line-1",
                    "{\"id\":1,\"text\":\"a\"}\r\n"
                ),
                ("example/text@main/data/rows.jsonl/line-2", "[1,2,3]\n"),
                (
                    "example/text@main/data/rows.jsonl/line-3",
                    "\"just a string\"\n"
                ),
                (
                    "example/text@main/data/rows.jsonl/line-4",
                    "{\"nested\":{\"k\":[true,null]}}"
                ),
            ]
        );
        for n in &out.nodes[1..] {
            assert_eq!(n.core.kind.as_str(), JSONL_RECORD_KIND);
        }
        assert_eq!(out.nodes[2].core.locator.as_ref().unwrap().start_line, 2);
        assert_tiles(&out, src);
    }

    #[test]
    fn a_jsonl_line_that_is_not_one_json_value_is_refused_by_line() {
        for (src, bad_line) in [
            ("{\"a\":1}\n{\"b\":\n2}\n", 2),
            ("{\"a\":1}\n\n{\"b\":2}\n", 2),
            ("{\"a\":1} {\"b\":2}\n", 1),
            ("{\"a\":1}\nnot json\n", 2),
        ] {
            let error = build_jsonl(
                &artifact(),
                snapshot(),
                Utf8Path::new("x.jsonl"),
                src.as_bytes(),
            )
            .expect_err(src);
            assert!(
                matches!(&error, TextRouteError::NotJsonLine { line, .. } if *line == bad_line),
                "{src:?}: {error:?}"
            );
            assert!(error.to_string().contains("x.jsonl line"), "{error}");
        }
    }

    #[test]
    fn a_trailing_newline_ends_the_last_record_rather_than_adding_one() {
        let out = build_jsonl(&artifact(), snapshot(), Utf8Path::new("x.jsonl"), b"1\n2\n")
            .expect("jsonl");
        assert_eq!(out.nodes.len(), 3, "a file node and two records");
        assert!(
            out.nodes.iter().all(|n| n.core.split_label.is_none()),
            "a declared record route cuts at records, not at a size"
        );
    }

    /// An env template is one entry per variable: the comment and blank
    /// lines above an assignment belong to it, a quoted value runs across
    /// lines, and the last entry takes what follows it. The entries tile the
    /// file and carry no size label.
    #[test]
    fn an_env_template_is_one_entry_per_variable_with_its_comment() {
        let src = "# Where the API lives\nAPI_URL=https://example.test\n\n\
                   # Signing key, PEM\nexport SIGNING_KEY=\"-----BEGIN\nabc\n-----END\"\n\
                   DEBUG=\n# trailing note\n"
            .as_bytes();
        let out = build_dotenv(
            &artifact(),
            snapshot(),
            Utf8Path::new("svc/.env.example"),
            src,
        )
        .expect("env template");

        assert_eq!(out.nodes[0].core.kind.as_str(), DOTENV_FILE_KIND);
        assert_eq!(out.nodes[0].core.name.as_str(), "svc/.env.example");
        let entries: Vec<(&str, &str, &str)> = out.nodes[1..]
            .iter()
            .map(|n| {
                assert_eq!(n.core.kind.as_str(), DOTENV_VARIABLE_KIND);
                assert!(n.core.split_label.is_none());
                (
                    n.core.id.as_str().rsplit('/').next().unwrap(),
                    n.core.name.as_str(),
                    n.core.content.as_deref().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                (
                    "line-2",
                    "API_URL",
                    "# Where the API lives\nAPI_URL=https://example.test\n"
                ),
                (
                    "line-5",
                    "SIGNING_KEY",
                    "\n# Signing key, PEM\nexport SIGNING_KEY=\"-----BEGIN\nabc\n-----END\"\n"
                ),
                ("line-8", "DEBUG", "DEBUG=\n# trailing note\n"),
            ]
        );
        assert_tiles(&out, src);
    }

    #[test]
    fn an_env_template_line_that_is_not_an_assignment_is_refused_by_line() {
        for (src, bad_line) in [
            ("A=1\nnot an assignment\n", 2),
            ("A=1\n=no key\n", 2),
            ("1ABC=x\n", 1),
            ("A=1\nB=\"never closed\nC=3\n", 2),
        ] {
            let error = build_dotenv(
                &artifact(),
                snapshot(),
                Utf8Path::new(".env.example"),
                src.as_bytes(),
            )
            .expect_err(src);
            assert!(
                matches!(&error, TextRouteError::NotEnvLine { line, .. } if *line == bad_line),
                "{src:?}: {error:?}"
            );
            assert!(error.to_string().contains(".env.example line"), "{error}");
        }
    }

    /// A leading byte-order mark and a bare `KEY` line are what editors and
    /// templates really write; both read as the entries they are, and the
    /// mark stays in the first entry's bytes so the entries still tile.
    #[test]
    fn an_env_template_takes_a_byte_order_mark_and_a_bare_key() {
        let src = "\u{feff}API_URL=\nSECRET_KEY\nexport TOKEN # set by CI\n".as_bytes();
        let out = build_dotenv(&artifact(), snapshot(), Utf8Path::new(".env.example"), src)
            .expect("env template");
        let names: Vec<&str> = out.nodes[1..]
            .iter()
            .map(|n| n.core.name.as_str())
            .collect();
        assert_eq!(names, ["API_URL", "SECRET_KEY", "TOKEN"]);
        assert_eq!(
            out.nodes[1].core.content.as_deref(),
            Some("\u{feff}API_URL=\n")
        );
        assert_tiles(&out, src);
    }

    #[test]
    fn an_env_template_of_comments_alone_is_one_entry_and_an_empty_one_none() {
        let out = build_dotenv(
            &artifact(),
            snapshot(),
            Utf8Path::new(".env.example"),
            b"# nothing to set yet\n",
        )
        .expect("comments");
        assert_eq!(out.nodes.len(), 2);
        assert_eq!(out.nodes[1].core.name.as_str(), "comments");
        let empty = build_dotenv(&artifact(), snapshot(), Utf8Path::new(".env.example"), b"")
            .expect("empty");
        assert_eq!(empty.nodes.len(), 1, "only the file node");
    }
}
