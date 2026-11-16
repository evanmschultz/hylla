//! The edit blocks of a Markdown text held in memory, as bage outlines a Markdown file.
//!
//! A host editing text that lives in no file, such as a board card's body, anchors it by the
//! same block kinds, byte spans and region hashes GDD anchors a Markdown file by, so a hash
//! an agent echoes names the bytes bage would name. The blocks are the units a patch names
//! and changes.

use std::sync::OnceLock;

pub use bage::inspect::{Block, InspectError};
pub use bage::region::hash_region;

mod patch;

pub use patch::{Op, OpKind, Unit, UnitError, patched, units};

/// What a parse of in-memory text is labelled: bage picks its language by the name.
const MARKDOWN_NAME: &str = "text.md";

/// The one parser every call uses: it holds only grammar handles.
fn parser() -> &'static bage::parser::Adapter {
    static ADAPTER: OnceLock<bage::parser::Adapter> = OnceLock::new();
    ADAPTER.get_or_init(bage::parser::Adapter::new)
}

/// Every edit block of `text` read as Markdown, in bage's order: a block inside another, as a
/// paragraph inside a list item, comes after it.
///
/// # Errors
/// [`InspectError`] when bage cannot parse the text.
pub fn markdown_blocks(text: &str) -> Result<Vec<Block>, InspectError> {
    let opened = bage::inspect::open_bytes(parser(), MARKDOWN_NAME, text.as_bytes())?;
    Ok(bage::inspect::read_blocks(&opened, false))
}
