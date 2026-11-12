//! A card's Markdown text as addressable units, and a patch over them.
//!
//! A unit is exactly bage's block: its kind, its byte span and its region hash, as bage
//! gives them, so a hash an agent echoes anchors the same bytes GDD anchors in a Markdown
//! file. A list item and the paragraph inside it are two units over two spans, so each can
//! be changed on its own. A patch op changes exactly its unit's bytes.
//!
//! A patch resolves every op against the text as read, refuses the whole patch on the first
//! op that does not resolve to one unit, and splices all ops in one pass, so a refusal
//! changes nothing and two ops never see each other's output.

use std::sync::OnceLock;

/// What a parse of a card's text is labelled: bage picks its language by the name.
const CARD_TEXT_NAME: &str = "card.md";

/// One addressable unit of a card's text: bage's block, unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    /// bage's block kind, such as `pipe_table_row` or `list_item`.
    pub(crate) kind: String,
    /// 1-based line of `start_byte`.
    pub(crate) start_line: usize,
    /// 1-based line of the unit's last byte, so a unit ending on its line break does not
    /// reach the next line.
    pub(crate) end_line: usize,
    /// bage's first byte of the unit.
    pub(crate) start_byte: usize,
    /// bage's byte after the unit's last one.
    pub(crate) end_byte: usize,
    /// bage's region hash of `start_byte..end_byte`.
    pub(crate) region_hash: String,
}

/// Why an outline or a patch could not be made. Each names what it refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum UnitError {
    /// bage could not parse the text.
    #[error("the card's text could not be read as Markdown: {0}")]
    Parse(#[from] bage::inspect::InspectError),
    /// No unit holds this hash at the lines named, or at all: its text changed since it was read.
    #[error(
        "op {index}: no unit holds region_hash {hash}{}: its text changed since it was read; read the outline again",
        at_lines(*lines)
    )]
    Conflict {
        index: usize,
        hash: String,
        lines: Option<(usize, usize)>,
    },
    /// More than one unit holds this hash, so which one is meant is not decidable.
    #[error(
        "op {index}: {count} units hold region_hash {hash}; name the unit's lines too, as the outline gives them"
    )]
    Ambiguous {
        index: usize,
        hash: String,
        count: usize,
    },
    /// Two ops change the same bytes, so their order would decide the text.
    #[error("op {index} changes the unit with region_hash {hash}, which an earlier op changes too")]
    Overlap { index: usize, hash: String },
    /// An op whose text does not fit it: replace and insert need text, remove takes none.
    #[error("op {index}: {reason}")]
    BadOp { index: usize, reason: &'static str },
}

fn at_lines(lines: Option<(usize, usize)>) -> String {
    match lines {
        Some((start, end)) => format!(" at lines {start} to {end}"),
        None => String::new(),
    }
}

impl UnitError {
    /// The refusal code the card tools answer with.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Parse(_) => "card-text-unreadable",
            Self::Conflict { .. } => "unit-conflict",
            Self::Ambiguous { .. } => "unit-ambiguous",
            Self::Overlap { .. } => "unit-overlap",
            Self::BadOp { .. } => "patch-op-invalid",
        }
    }

    /// The region hash the refusal names, if it names one.
    pub(crate) fn hash(&self) -> Option<&str> {
        match self {
            Self::Conflict { hash, .. }
            | Self::Ambiguous { hash, .. }
            | Self::Overlap { hash, .. } => Some(hash),
            Self::Parse(_) | Self::BadOp { .. } => None,
        }
    }

    /// A parse failure is the server's; every other refusal is the caller's to fix.
    pub(crate) fn is_internal(&self) -> bool {
        matches!(self, Self::Parse(_))
    }
}

/// The one parser every outline and patch uses: it holds only grammar handles.
fn parser() -> &'static bage::parser::Adapter {
    static ADAPTER: OnceLock<bage::parser::Adapter> = OnceLock::new();
    ADAPTER.get_or_init(bage::parser::Adapter::new)
}

/// Every unit of `text`, in bage's order: a unit inside another comes after it.
pub(crate) fn units(text: &str) -> Result<Vec<Unit>, UnitError> {
    let opened = bage::inspect::open_bytes(parser(), CARD_TEXT_NAME, text.as_bytes())?;
    Ok(bage::inspect::read_blocks(&opened, false)
        .into_iter()
        .map(|block| Unit {
            kind: block.kind,
            start_line: block.start_line,
            end_line: block.end_line,
            start_byte: block.start_byte,
            end_byte: block.end_byte,
            region_hash: block.region_hash,
        })
        .collect())
}

/// What one op does to its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpKind {
    /// The unit's bytes become the text, ending on a line break when the unit's did.
    Replace,
    /// The text goes at the unit's end byte.
    InsertAfter,
    /// The text goes at the unit's start byte.
    InsertBefore,
    /// The unit's bytes go.
    Remove,
}

/// One op as the caller names it.
#[derive(Debug, Clone)]
pub(crate) struct Op<'a> {
    pub(crate) kind: OpKind,
    pub(crate) hash: &'a str,
    /// The unit's lines as the outline gave them, when the caller names them.
    pub(crate) lines: Option<(usize, usize)>,
    pub(crate) text: Option<&'a str>,
}

/// `text` with every op of `ops` applied, each resolved against `text` as given. Nothing is
/// changed when any op does not resolve to exactly one unit.
pub(crate) fn patched(text: &str, ops: &[Op<'_>]) -> Result<String, UnitError> {
    if ops.is_empty() {
        return Ok(text.to_owned());
    }
    let units = units(text)?;
    let src = text.as_bytes();
    // (start, end, replacement, op index): a byte range replaced, empty for an insert.
    let mut splices: Vec<(usize, usize, String, usize)> = Vec::with_capacity(ops.len());
    for (index, op) in ops.iter().enumerate() {
        let unit = resolve(&units, index, op)?;
        let (start, end) = (unit.start_byte, unit.end_byte);
        // Whether the unit holds its own line break: a paragraph or heading does, a table
        // row does not, as its table owns the break.
        let owns_break = src[..end].ends_with(b"\n");
        let splice = match (op.kind, op.text) {
            // A unit that owns its break keeps one, so text sent without it never merges
            // the next block into this one; a table row's break is its table's.
            (OpKind::Replace, Some(new)) if owns_break => (start, end, with_break(new)),
            (OpKind::Replace, Some(new)) => (start, end, new.to_owned()),
            // Inserted text stands on its own line, so the unit beside it keeps its own.
            (OpKind::InsertBefore, Some(new)) => (start, start, with_break(new)),
            (OpKind::InsertAfter, Some(new)) if owns_break => (end, end, with_break(new)),
            (OpKind::InsertAfter, Some(new)) => {
                // The break after the unit now follows the new text.
                (
                    end,
                    end,
                    format!("\n{}", new.strip_suffix('\n').unwrap_or(new)),
                )
            }
            (OpKind::Remove, None) => {
                let starts_line = start == 0 || src[start - 1] == b'\n';
                if owns_break || !starts_line {
                    (start, end, String::new())
                } else if src.get(end) == Some(&b'\n') {
                    // A unit filling its line but not owning its break, as a table row,
                    // takes the break with it, so no empty line is left inside its table.
                    (start, end + 1, String::new())
                } else if start > 0 {
                    // The last line has no break after it, so the one before it goes.
                    (start - 1, end, String::new())
                } else {
                    (start, end, String::new())
                }
            }
            (OpKind::Remove, Some(_)) => {
                return Err(UnitError::BadOp {
                    index,
                    reason: "remove takes no text",
                });
            }
            (_, None) => {
                return Err(UnitError::BadOp {
                    index,
                    reason: "replace, insert_after and insert_before need text",
                });
            }
        };
        splices.push((splice.0, splice.1, splice.2, index));
    }
    // A stable sort keeps the caller's order for inserts at one place.
    splices.sort_by_key(|(start, end, _, _)| (*start, *end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end, new, index) in splices {
        if start < at {
            return Err(UnitError::Overlap {
                index,
                hash: ops[index].hash.to_owned(),
            });
        }
        out.push_str(&text[at..start]);
        out.push_str(&new);
        at = end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// `new` ending on a line break, adding one only when it has none.
fn with_break(new: &str) -> String {
    if new.ends_with('\n') {
        new.to_owned()
    } else {
        format!("{new}\n")
    }
}

/// The one unit `op` names: by hash and lines when it gives lines, else by hash alone.
/// Units over the same bytes are one unit, since changing either changes the same text.
fn resolve<'u>(units: &'u [Unit], index: usize, op: &Op<'_>) -> Result<&'u Unit, UnitError> {
    let mut found: Vec<&Unit> = Vec::new();
    for unit in units.iter().filter(|u| {
        u.region_hash == op.hash
            && op
                .lines
                .is_none_or(|(start, end)| (u.start_line, u.end_line) == (start, end))
    }) {
        if !found
            .iter()
            .any(|f| (f.start_byte, f.end_byte) == (unit.start_byte, unit.end_byte))
        {
            found.push(unit);
        }
    }
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(UnitError::Conflict {
            index,
            hash: op.hash.to_owned(),
            lines: op.lines,
        }),
        many => Err(UnitError::Ambiguous {
            index,
            hash: op.hash.to_owned(),
            count: many.len(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_patch_returns_the_text_unchanged() {
        assert_eq!(patched("- a\n", &[]).expect("no ops"), "- a\n");
    }

    /// Text sent without a break in place of a paragraph, which owns its break, must not
    /// pull the next heading onto its line.
    #[test]
    fn a_paragraph_replaced_without_a_break_keeps_the_next_heading_on_its_own_line() {
        let text = "para\n\n# Next\n";
        let all = units(text).expect("units");
        let para = all
            .iter()
            .find(|u| u.kind == "paragraph")
            .unwrap_or_else(|| panic!("a paragraph: {all:?}"));
        assert!(
            text[..para.end_byte].ends_with('\n'),
            "the control: the paragraph owns its break: {para:?}"
        );
        let out = patched(
            text,
            &[Op {
                kind: OpKind::Replace,
                hash: &para.region_hash,
                lines: None,
                text: Some("x"),
            }],
        )
        .expect("the patch");
        assert!(out.starts_with("x\n"), "the break kept: {out:?}");
        assert!(
            out.lines().any(|l| l == "# Next"),
            "the heading on its own line: {out:?}"
        );
    }
}
