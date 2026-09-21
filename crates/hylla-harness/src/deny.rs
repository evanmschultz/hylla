//! The builtin-tool deny set a route DECLARES (DL-304 item 1).
//!
//! A compiled constant a user cannot override is a HYLLA.md §1 violation even
//! when its value is the one we want, so the set arrives as data: the route's
//! `deny_set_ref` names an editable asset under `packaging/`, the resolve layer
//! loads it, and the adapter stamps exactly what it was handed.
//!
//! DL-197 splits what a deny set buys. CONTEXT MINIMALITY needs the adapter to
//! actually REMOVE the tool from the advertised set; AUTHORITY GATING is the
//! lagom seal plus pinned arguments and never deny-by-name. A harness whose only
//! deny surface is an approval gate therefore buys the first of those NOTHING,
//! which is why an adapter with no per-tool deny surface at all refuses a
//! non-empty set ([`crate::AdapterError::DenySetUnsupported`]) instead of
//! accepting a declaration it cannot honour.

use serde::{Deserialize, Serialize};

/// Tool names denied to one spawned agent, in DECLARED order.
///
/// Order is preserved rather than sorted: the generated config is snapshotted,
/// and re-ordering a user's declaration would make the file disagree with the
/// asset it came from.
///
/// EMPTY IS LEGAL AND MEANS EMPTY — a spawned agent with its harness's full
/// builtin surface, shell included (DL-304 item 1a). It is never a stand-in for
/// "undeclared": an absent `deny_set_ref` never reaches this type, because the
/// resolve layer refuses it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BuiltinDenySet(Vec<String>);

impl BuiltinDenySet {
    /// Wraps a declared list verbatim.
    #[must_use]
    pub fn new(tools: Vec<String>) -> Self {
        Self(tools)
    }

    /// The declared tool names.
    #[must_use]
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    /// Whether the declaration denies nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The on-disk asset shape: one TOML document under `packaging/lagom/deny/`,
/// git-tracked and editable beside the lagom policies it accompanies (DL-301,
/// DL-304 item 1b).
///
/// `deny_unknown_fields` so a misspelled key is a refusal rather than a document
/// that parses to an EMPTY deny set — silently handing an agent the full builtin
/// surface is the failure mode this shape exists to prevent.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenySetDocument {
    /// Tool names, in the spelling the target harness uses. No normalization:
    /// approval lookup is an exact match in every harness we ship an adapter for,
    /// so a case-folded key would be INERT (the `ast-edit`/`ast_edit` hole).
    pub deny: Vec<String>,
}

impl From<DenySetDocument> for BuiltinDenySet {
    fn from(doc: DenySetDocument) -> Self {
        Self(doc.deny)
    }
}
