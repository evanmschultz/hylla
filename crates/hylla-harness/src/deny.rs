//! The builtin-tool floor a route DECLARES (DL-304 item 1).
//!
//! A compiled constant a user cannot override is a HYLLA.md §1 violation even
//! when its value is the one we want, so the floor arrives as data: the route's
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
//!
//! Beyond the deny list the asset may declare the rest of a spawned agent's
//! floor: an ALLOWLIST, harness launch flags, and generated-settings keys. Those
//! are harness-specific by nature, so only an adapter that can honour them
//! accepts them; the others refuse by field name
//! ([`crate::AdapterError::FloorFieldUnsupported`]).

use serde::Deserialize;
use serde_json::{Map, Value};

/// A spawned agent's declared builtin-tool floor, in DECLARED order.
///
/// Order is preserved rather than sorted: the generated config is snapshotted,
/// and re-ordering a user's declaration would make the file disagree with the
/// asset it came from.
///
/// EMPTY IS LEGAL AND MEANS EMPTY — a spawned agent with its harness's full
/// builtin surface, shell included (DL-304 item 1a). It is never a stand-in for
/// "undeclared": an absent `deny_set_ref` never reaches this type, because the
/// resolve layer refuses it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuiltinDenySet {
    deny: Vec<String>,
    allow: Vec<String>,
    args: Vec<String>,
    settings: Map<String, Value>,
}

impl BuiltinDenySet {
    /// Wraps a declared deny list verbatim, declaring nothing else.
    #[must_use]
    pub fn new(tools: Vec<String>) -> Self {
        Self {
            deny: tools,
            ..Self::default()
        }
    }

    /// The declared tool names to deny.
    #[must_use]
    pub fn as_slice(&self) -> &[String] {
        &self.deny
    }

    /// Whether the declaration denies nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.deny.is_empty()
    }

    /// Tool rules the harness may run without asking. Under a refuse-unless-allowed
    /// permission mode this list IS the floor: a tool it does not name is refused.
    #[must_use]
    pub fn allow(&self) -> &[String] {
        &self.allow
    }

    /// Harness launch flags, appended verbatim — where inheritance of the parent's
    /// settings, hooks, skills and builtin tools is switched off.
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Extra keys for the harness's generated settings file.
    #[must_use]
    pub fn settings(&self) -> &Map<String, Value> {
        &self.settings
    }

    /// The first floor field beyond `deny` this declaration sets, if any. An
    /// adapter that can honour only `deny` refuses on it by name.
    #[must_use]
    pub fn first_non_deny_field(&self) -> Option<&'static str> {
        if !self.allow.is_empty() {
            Some("allow")
        } else if !self.args.is_empty() {
            Some("args")
        } else if !self.settings.is_empty() {
            Some("settings")
        } else {
            None
        }
    }
}

/// The on-disk asset shape: one TOML document under `packaging/lagom/deny/`,
/// git-tracked and editable beside the lagom policies it accompanies (DL-301,
/// DL-304 item 1b).
///
/// `deny_unknown_fields` so a misspelled key is a refusal rather than a document
/// that parses to an EMPTY floor — silently handing an agent the full builtin
/// surface is the failure mode this shape exists to prevent. `deny` stays
/// required for the same reason; the other fields are optional because an
/// absent one declares nothing.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenySetDocument {
    /// Tool names, in the spelling the target harness uses. No normalization:
    /// approval lookup is an exact match in every harness we ship an adapter for,
    /// so a case-folded key would be INERT (the `ast-edit`/`ast_edit` hole).
    pub deny: Vec<String>,
    /// Tool rules the harness may run without asking.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Harness launch flags, appended verbatim.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra keys for the generated settings file.
    #[serde(default)]
    pub settings: Map<String, Value>,
}

impl From<DenySetDocument> for BuiltinDenySet {
    fn from(doc: DenySetDocument) -> Self {
        Self {
            deny: doc.deny,
            allow: doc.allow,
            args: doc.args,
            settings: doc.settings,
        }
    }
}
