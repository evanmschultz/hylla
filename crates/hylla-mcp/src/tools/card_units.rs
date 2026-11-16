//! A card's text as units and a patch over them, with the refusal codes the card tools
//! answer with when an outline or a patch is refused.

pub(crate) use hylla_gdd::text_units::{Op, OpKind, UnitError, patched, units};

/// What the card tools answer for a refused outline or patch.
pub(crate) trait UnitRefusal {
    /// The refusal code the card tools answer with.
    fn code(&self) -> &'static str;

    /// A parse failure is the server's; every other refusal is the caller's to fix.
    fn is_internal(&self) -> bool;
}

impl UnitRefusal for UnitError {
    fn code(&self) -> &'static str {
        match self {
            Self::Parse(_) => "card-text-unreadable",
            Self::Conflict { .. } => "unit-conflict",
            Self::Ambiguous { .. } => "unit-ambiguous",
            Self::Overlap { .. } => "unit-overlap",
            Self::BadOp { .. } => "patch-op-invalid",
        }
    }

    fn is_internal(&self) -> bool {
        matches!(self, Self::Parse(_))
    }
}
