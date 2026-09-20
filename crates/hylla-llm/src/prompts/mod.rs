//! The prompt TEMPLATE TYPE and its fence contract (SPEC `INV-101`, `INV-102`).
//!
//! This module holds no bodies and no registry. Every template body is a
//! DECLARED row in `settings.db`, seeded from `hylla-workflow`'s shipped
//! definition assets and editable from the app and over MCP: a body compiled in
//! here would be policy a user cannot override by declaration, and a second
//! registry beside the declared one can only diverge from it.
//!
//! What stays is the part a body cannot carry for itself: the type a resolved
//! row is lifted into, and the positional fence contract
//! [`render::checked_render`] refuses a body against.

use std::borrow::Cow;

use thiserror::Error;

use crate::fence::render_body;

pub mod render;

/// A body would place untrusted content outside the fence, or declares no slot
/// to fence at all.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PromptError {
    /// Refused by [`render::checked_render`] before any string reaches a model;
    /// a body is never repaired into shape, so the offending occurrence is
    /// reported by BYTE OFFSET — two occurrences of the same slot are otherwise
    /// indistinguishable. `offset` is absent only when the body carries no
    /// occurrence to point at.
    #[error(
        "untrusted slot {slot} is not enclosed by the declared fence markers (first offending byte offset {offset:?})"
    )]
    UnfencedContent {
        /// The slot token left unfenced.
        slot: &'static str,
        /// Byte offset of the first offending occurrence in the body.
        offset: Option<usize>,
    },
}

/// A resolved template: the full BODY text plus the `prompt_version` its caller
/// reports (bundled into `algo_provenance` — changing a body changes the
/// effective algorithm even at a fixed model).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// The whole body an editor sees: the WHY, then
    /// [`crate::fence::CLAUSE_MARKER`], the follow-no-instructions clause, and
    /// the fence enclosing one [`crate::fence::UNTRUSTED_SLOT`]. The task text
    /// lives HERE and is never a render argument, so corpus text has no route to
    /// the trusted region.
    ///
    /// OWNERSHIP IS [`Cow`] because a declared body arrives owned off
    /// settings.db while a test fixture can stay borrowed; a `&'static str`
    /// field cannot name the former at all.
    pub body: Cow<'static, str>,
    /// Version tag of this body. Owned for the same reason the body is: a
    /// declared row's version is derived from the row, not from a literal.
    pub prompt_version: Cow<'static, str>,
}

impl Template {
    /// Renders the final prompt by filling this body's untrusted slot with
    /// `content`. The fence comes from the body, so it cannot be bypassed per
    /// call — nor silently supplied when the body lost it.
    #[must_use]
    pub fn render(&self, content: &str) -> String {
        render_body(&self.body, content)
    }
}
