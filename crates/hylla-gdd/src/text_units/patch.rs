//! Markdown text held in memory as addressable units, and a patch over them.
//!
//! A unit is exactly bage's block: its kind, its byte span and its region hash, as bage
//! gives them, so a hash an agent echoes anchors the same bytes GDD anchors in a Markdown
//! file. A list item and the paragraph inside it are two units over two spans, so each can
//! be changed on its own. A patch op changes exactly its unit's bytes.
//!
//! A patch resolves every op against the text as read, refuses the whole patch on the first
//! op that does not resolve to one unit, and splices all ops in one pass, so a refusal
//! changes nothing and two ops never see each other's output.

use super::InspectError;

/// One addressable unit of a text: bage's block, unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// bage's block kind, such as `pipe_table_row` or `list_item`.
    pub kind: String,
    /// 1-based line of `start_byte`.
    pub start_line: usize,
    /// 1-based line of the unit's last byte, so a unit ending on its line break does not
    /// reach the next line.
    pub end_line: usize,
    /// bage's first byte of the unit.
    pub start_byte: usize,
    /// bage's byte after the unit's last one.
    pub end_byte: usize,
    /// bage's region hash of `start_byte..end_byte`.
    pub region_hash: String,
}

/// Why an outline or a patch could not be made. Each names what it refused.
#[derive(Debug, thiserror::Error)]
pub enum UnitError {
    /// bage could not parse the text.
    #[error("the card's text could not be read as Markdown: {0}")]
    Parse(#[from] InspectError),
    /// No unit holds this hash at the lines named, or at all: its text changed since it was read.
    #[error(
        "op {index}: no unit holds region_hash {hash}{}: its text changed since it was read; read the outline again",
        at_lines(*lines)
    )]
    Conflict {
        /// The op's place in the patch.
        index: usize,
        /// The region hash the op names.
        hash: String,
        /// The lines the op names, when it names them.
        lines: Option<(usize, usize)>,
    },
    /// More than one unit holds this hash, so which one is meant is not decidable.
    #[error(
        "op {index}: {count} units hold region_hash {hash}; name the unit's lines too, as the outline gives them"
    )]
    Ambiguous {
        /// The op's place in the patch.
        index: usize,
        /// The region hash the op names.
        hash: String,
        /// How many units hold the hash.
        count: usize,
    },
    /// Two ops change the same bytes, so their order would decide the text.
    #[error("op {index} changes the unit with region_hash {hash}, which an earlier op changes too")]
    Overlap {
        /// The later op's place in the patch.
        index: usize,
        /// The region hash the later op names.
        hash: String,
    },
    /// An op whose text does not fit it: replace and insert need text, remove takes none.
    #[error("op {index}: {reason}")]
    BadOp {
        /// The op's place in the patch.
        index: usize,
        /// What does not fit.
        reason: &'static str,
    },
}

fn at_lines(lines: Option<(usize, usize)>) -> String {
    match lines {
        Some((start, end)) => format!(" at lines {start} to {end}"),
        None => String::new(),
    }
}

impl UnitError {
    /// The region hash the refusal names, if it names one.
    pub fn hash(&self) -> Option<&str> {
        match self {
            Self::Conflict { hash, .. }
            | Self::Ambiguous { hash, .. }
            | Self::Overlap { hash, .. } => Some(hash),
            Self::Parse(_) | Self::BadOp { .. } => None,
        }
    }
}

/// Every unit of `text`, in bage's order: a unit inside another comes after it.
///
/// # Errors
/// [`UnitError::Parse`] when bage cannot parse the text.
pub fn units(text: &str) -> Result<Vec<Unit>, UnitError> {
    Ok(super::markdown_blocks(text)?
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
pub enum OpKind {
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
pub struct Op<'a> {
    /// What the op does to its unit.
    pub kind: OpKind,
    /// The region hash of the unit the op changes.
    pub hash: &'a str,
    /// The unit's lines as the outline gave them, when the caller names them.
    pub lines: Option<(usize, usize)>,
    /// The new text: needed by replace and insert, refused by remove.
    pub text: Option<&'a str>,
}

/// `text` with every op of `ops` applied, each resolved against `text` as given. Nothing is
/// changed when any op does not resolve to exactly one unit.
///
/// # Errors
/// [`UnitError::Parse`] when bage cannot parse `text`; [`UnitError::Conflict`] or
/// [`UnitError::Ambiguous`] when an op names no one unit; [`UnitError::BadOp`] when an op's
/// text does not fit its kind; [`UnitError::Overlap`] when two ops change the same bytes.
pub fn patched(text: &str, ops: &[Op<'_>]) -> Result<String, UnitError> {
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
        // The indent or quote markers before a nested unit on its first line, when only
        // those stand before it: what puts a line at the unit's depth.
        let depth = container_prefix(text, start);
        let splice = match (op.kind, op.text) {
            // A unit that owns its break keeps one, so text sent without it never merges
            // the next block into this one; a table row's break is its table's.
            (OpKind::Replace, Some(new)) if owns_break => (start, end, with_break(new)),
            (OpKind::Replace, Some(new)) => (start, end, new.to_owned()),
            // Inserted text stands on its own line at the unit's depth, so the unit beside
            // it keeps its own line and its own nesting.
            (OpKind::InsertBefore, Some(new)) => (
                start,
                start,
                format!("{}{}", with_break(new), depth.unwrap_or_default()),
            ),
            (OpKind::InsertAfter, Some(new)) if owns_break => (
                end,
                end,
                format!("{}{}", depth.unwrap_or_default(), with_break(new)),
            ),
            (OpKind::InsertAfter, Some(new)) => {
                // The break after the unit now follows the new text.
                (
                    end,
                    end,
                    format!("\n{}", new.strip_suffix('\n').unwrap_or(new)),
                )
            }
            (OpKind::Remove, None) => {
                // A nested unit's indent goes with it, so the next line keeps its own depth.
                let start = depth.map_or(start, |prefix| start - prefix.len());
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

/// The bytes from the start of `start`'s line to `start`, when they are only indent and
/// quote markers and there is at least one: a nested unit's depth. `None` at a line's start,
/// or when a list marker or text stands before the unit.
fn container_prefix(text: &str, start: usize) -> Option<&str> {
    let line_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
    let prefix = &text[line_start..start];
    (!prefix.is_empty() && prefix.bytes().all(|b| matches!(b, b' ' | b'\t' | b'>')))
        .then_some(prefix)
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

    fn replace<'a>(unit: &'a Unit, text: &'a str) -> Op<'a> {
        Op {
            kind: OpKind::Replace,
            hash: &unit.region_hash,
            lines: Some((unit.start_line, unit.end_line)),
            text: Some(text),
        }
    }

    /// The unit of `kind` starting on `line`.
    fn unit_at(all: &[Unit], kind: &str, line: usize) -> Unit {
        all.iter()
            .find(|u| u.kind == kind && u.start_line == line)
            .unwrap_or_else(|| panic!("no {kind} at line {line}: {all:?}"))
            .clone()
    }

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
        let para = unit_at(&all, "paragraph", 1);
        assert!(
            text[..para.end_byte].ends_with('\n'),
            "the control: the paragraph owns its break: {para:?}"
        );
        let out = patched(text, &[replace(&para, "x")]).expect("the patch");
        assert!(out.starts_with("x\n"), "the break kept: {out:?}");
        assert!(
            out.lines().any(|l| l == "# Next"),
            "the heading on its own line: {out:?}"
        );
    }

    /// A tick box is its list item's text: ticking one item changes that item's line
    /// alone, and every other item, ticked or not, keeps its bytes.
    #[test]
    fn ticking_one_task_list_item_changes_only_its_line() {
        let text = "# Tasks\n\n- [ ] one\n- [x] two\n- [ ] three\n";
        let all = units(text).expect("units");
        let three = unit_at(&all, "list_item", 5);
        assert_eq!(
            &text[three.start_byte..three.end_byte],
            "- [ ] three\n",
            "the control: the item is its whole line: {three:?}"
        );
        let out = patched(text, &[replace(&three, "- [x] three")]).expect("the patch");
        assert_eq!(out, "# Tasks\n\n- [ ] one\n- [x] two\n- [x] three\n");

        // Unticking the middle one leaves the items around it as they are.
        let all = units(&out).expect("units");
        let two = unit_at(&all, "list_item", 4);
        let out = patched(&out, &[replace(&two, "- [ ] two")]).expect("the patch");
        assert_eq!(out, "# Tasks\n\n- [ ] one\n- [ ] two\n- [x] three\n");
    }

    /// The paragraph of an outer list item is its own unit, ending before the nested
    /// item's indent, so replacing it keeps the nested item nested and its bytes whole.
    #[test]
    fn replacing_an_outer_items_paragraph_keeps_the_nested_item_nested() {
        let text = "- a\n  - b\n  - c\n- d\n";
        let all = units(text).expect("units");
        let outer = unit_at(&all, "paragraph", 1);
        assert_eq!(
            &text[outer.start_byte..outer.end_byte],
            "a\n",
            "the control: the paragraph stops before the nested indent: {all:?}"
        );
        let out = patched(text, &[replace(&outer, "a, edited")]).expect("the patch");
        assert_eq!(out, "- a, edited\n  - b\n  - c\n- d\n");
    }

    /// A nested item is addressed on its own: replacing or removing it leaves its parent
    /// and its sibling exactly as they were.
    #[test]
    fn a_nested_item_changes_alone() {
        let text = "- a\n  - b\n  - c\n- d\n";
        let all = units(text).expect("units");
        let b = unit_at(&all, "list_item", 2);
        let out = patched(text, &[replace(&b, "- b, edited")]).expect("the replace");
        assert_eq!(out, "- a\n  - b, edited\n  - c\n- d\n");

        let all = units(&out).expect("units");
        let c = unit_at(&all, "list_item", 3);
        let out = patched(
            &out,
            &[Op {
                kind: OpKind::Remove,
                hash: &c.region_hash,
                lines: Some((c.start_line, c.end_line)),
                text: None,
            }],
        )
        .expect("the remove");
        assert_eq!(out, "- a\n  - b, edited\n- d\n");
    }

    /// Text inserted beside a nested item lands at that item's depth, and the item keeps
    /// its own indent, so neither leaves the outer item's list.
    #[test]
    fn an_insert_beside_a_nested_item_lands_at_its_depth() {
        let text = "- a\n  - b\n- d\n";
        let all = units(text).expect("units");
        let b = unit_at(&all, "list_item", 2);
        let insert = |kind, text| Op {
            kind,
            hash: &b.region_hash,
            lines: Some((b.start_line, b.end_line)),
            text: Some(text),
        };
        let after = patched(text, &[insert(OpKind::InsertAfter, "- c")]).expect("after");
        assert_eq!(after, "- a\n  - b\n  - c\n- d\n");
        let before = patched(text, &[insert(OpKind::InsertBefore, "- a2")]).expect("before");
        assert_eq!(before, "- a\n  - a2\n  - b\n- d\n");
        for out in [&after, &before] {
            // The parser's own reading: the outer item still holds both nested lines.
            let outer = unit_at(&units(out).expect("units"), "list_item", 1);
            assert_eq!(outer.end_line, 3, "both stay inside `a`: {out:?} {outer:?}");
        }
    }
}
