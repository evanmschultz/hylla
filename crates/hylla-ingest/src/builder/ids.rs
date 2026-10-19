//! Pure containment/ID-composition helpers for the code builder.
//!
//! `bage::inspect::read_blocks` returns a flat, source-ordered
//! `Vec<ParsedBlock>` with no parent pointers ("containment/reference/import
//! edges are Hylla's to build" — bage's `HYLLA_NODE_CONTRACT.md` at the pinned tag). [`nest`]
//! recovers the containment tree from byte-range enclosure: because
//! tree-sitter blocks are well-nested (never partially overlapping) and
//! `read_blocks` yields them in source order, a block's nearest still-open
//! ancestor on a start-order stack IS its containing block. This is a pure,
//! storage-independent computation so [`crate::builder::code`] can build
//! parent-relative segment chains without any IO.

use std::collections::HashMap;

use hylla_model::{ArtifactRef, NodeId, NodeIdBuilder};

use crate::parser::ParsedBlock;

/// One block's position in the containment tree: its parent (by index into
/// the same `blocks` slice `nest` was called with, or `None` for a
/// top-level block), and its ordinal among same-`kind` siblings sharing that
/// parent — the position key the store-backed registry uses to recognize
/// "the same slot" across a re-ingest even when the declaration was renamed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockPos {
    /// Index of the containing block in the original slice, or `None` if
    /// this block is top-level in its file.
    pub parent: Option<usize>,
    /// 0-based ordinal among siblings of the same `kind` under `parent`, in
    /// source order.
    pub kind_ordinal: u32,
}

/// Computes each block's [`BlockPos`] from byte-range enclosure.
///
/// Maintains a stack of still-open ancestor indices ordered by start byte
/// (the order `blocks` already comes in); before processing block `i`, pops
/// every stack entry whose `end_byte` has already passed `i`'s `start_byte`
/// — what remains on top (if anything) is `i`'s containing block, because a
/// well-nested block's own start_byte cannot fall inside two different
/// still-open ancestors at once.
pub fn nest(blocks: &[ParsedBlock]) -> Vec<BlockPos> {
    let mut stack: Vec<usize> = Vec::new();
    let mut kind_counts: HashMap<(Option<usize>, String), u32> = HashMap::new();
    let mut out = Vec::with_capacity(blocks.len());

    for (i, block) in blocks.iter().enumerate() {
        while let Some(&top) = stack.last() {
            if blocks[top].locator.end_byte <= block.locator.start_byte {
                stack.pop();
            } else {
                break;
            }
        }
        let parent = stack.last().copied();
        let counter = kind_counts.entry((parent, block.kind.clone())).or_insert(0);
        let kind_ordinal = *counter;
        *counter += 1;
        out.push(BlockPos {
            parent,
            kind_ordinal,
        });
        stack.push(i);
    }

    out
}

/// Composes a hierarchical [`NodeId`] from `artifact` plus an ordered list
/// of raw segment strings, replaying them through [`NodeIdBuilder`] — the
/// only public way to construct a well-formed ID (deliberately: see
/// `hylla_model::ids`'s own module doc) — so every producer in this crate
/// builds IDs the same way instead of hand-formatting `/`-joined strings.
pub fn build_id(artifact: &ArtifactRef, segments: &[String]) -> NodeId {
    let mut builder = NodeIdBuilder::new(artifact);
    for segment in segments {
        builder = builder.segment(segment.clone());
    }
    builder.build()
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_model::HashHex;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::parser::ParsedBlock;

    fn block(kind: &str, name: &str, start: u64, end: u64) -> ParsedBlock {
        ParsedBlock {
            kind: kind.to_string(),
            name: name.to_string(),
            locator: hylla_model::Locator {
                file_path: Utf8PathBuf::from("lib.rs"),
                start_byte: start,
                end_byte: end,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 0,
                region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
                file_raw_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
                file_norm_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            },
            content: None,
            name_start: None,
        }
    }

    #[test]
    fn top_level_siblings_have_no_parent_and_increasing_kind_ordinals() {
        let blocks = vec![
            block("function_item", "foo", 0, 10),
            block("function_item", "bar", 20, 30),
        ];
        let pos = nest(&blocks);
        assert_eq!(
            pos[0],
            BlockPos {
                parent: None,
                kind_ordinal: 0
            }
        );
        assert_eq!(
            pos[1],
            BlockPos {
                parent: None,
                kind_ordinal: 1
            }
        );
    }

    #[test]
    fn nested_block_resolves_its_enclosing_parent() {
        // mod_item "inner" [0,40) contains function_item "nested" [10,20);
        // function_item "foo" [50,60) is top-level again after the mod ends.
        let blocks = vec![
            block("mod_item", "inner", 0, 40),
            block("function_item", "nested", 10, 20),
            block("function_item", "foo", 50, 60),
        ];
        let pos = nest(&blocks);
        assert_eq!(pos[0].parent, None);
        assert_eq!(pos[1].parent, Some(0));
        assert_eq!(pos[2].parent, None);
    }

    #[test]
    fn same_kind_siblings_under_the_same_parent_get_increasing_ordinals() {
        let blocks = vec![
            block("impl_item", "Foo", 0, 100),
            block("function_item", "a", 10, 20),
            block("function_item", "b", 30, 40),
        ];
        let pos = nest(&blocks);
        assert_eq!(pos[1].kind_ordinal, 0);
        assert_eq!(pos[2].kind_ordinal, 1);
    }

    #[test]
    fn distinct_kinds_under_the_same_parent_count_independently() {
        let blocks = vec![
            block("impl_item", "Foo", 0, 100),
            block("use_declaration", "std::x", 10, 20),
            block("function_item", "a", 30, 40),
        ];
        let pos = nest(&blocks);
        assert_eq!(pos[1].kind_ordinal, 0);
        assert_eq!(pos[2].kind_ordinal, 0);
    }

    #[test]
    fn build_id_composes_segments_via_node_id_builder() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = build_id(&artifact, &["lib.rs".to_string(), "foo".to_string()]);
        assert_eq!(id.as_str(), "github.com/me/foo@main/lib.rs/foo");
    }
}
