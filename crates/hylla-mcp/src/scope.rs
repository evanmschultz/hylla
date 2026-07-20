//! `ScopeBinding` — the mandatory per-spawn gate SPEC §1.1.16 requires on
//! every MCP read/write/tool-list.
//!
//! §1.1.6 ("consumer-defined gating") + §1.1.16 ("search-result + graph-nav
//! consumer-gate invariant") say the CONSUMER chooses which node `kind`s and
//! `language`s it may see, and Hylla enforces that choice server-side on
//! every read AND write — never trusting an agent to self-police. A binding
//! is allow-list-first (an explicit `*_allow` set narrows to exactly that
//! set) with a deny-list applied on top (so an allow-list can still carve
//! out an exception), matching the SPEC's `kinds_allow`/`kinds_deny` naming.
//! `tools_allow`/`tools_deny` is the tool-identity half of the same
//! contract: §1.1.7 says a disallowed tool must never even appear in
//! `tools/list`, which is a coarser gate than per-result kind filtering.

use std::collections::HashSet;

use crate::authority::AuthorityBinding;
use crate::error::McpError;

/// The scope a single MCP spawn is bound to: which node `kind`s, which
/// `language`s, and which `hylla_*` tool wire-names it may use.
///
/// `None` on an `_allow` set means "no allow-list narrowing" (everything not
/// explicitly denied is permitted); an empty `HashSet` in `_allow` would
/// instead mean "nothing is permitted," which is why `_allow` is `Option`
/// rather than a possibly-empty set — the two states are not the same thing
/// and collapsing them would be exactly the kind of silent-default-coercion
/// this project's fail-loud rule forbids.
#[derive(Debug, Clone, Default)]
pub struct ScopeBinding {
    /// If `Some`, only these NODE `kind`s are visible/writable. Edges are NOT
    /// gated by an edge-kind here — an edge is authorized transitively via its
    /// two endpoint NODE kinds (`check_write` on `from`/`to`); relation-kind
    /// authority is a separate concern (D4/G14-C), not this set.
    pub kinds_allow: Option<HashSet<String>>,
    /// `kind`s excluded even if present in `kinds_allow`.
    pub kinds_deny: HashSet<String>,
    /// If `Some`, only these languages are visible.
    pub language_allow: Option<HashSet<String>>,
    /// Languages excluded even if present in `language_allow`.
    pub language_deny: HashSet<String>,
    /// If `Some`, only these `hylla_*` wire names are exposed.
    pub tools_allow: Option<HashSet<String>>,
    /// Wire names excluded even if present in `tools_allow`.
    pub tools_deny: HashSet<String>,
    /// The joined per-spawn AUTHORITY binding (SPEC §3.1.3): allowed
    /// artifact+branch, resolved snapshot ceiling/base, optional fixed range,
    /// optional shadow/session identity. `None` = UNBOUND (manual unrestricted
    /// serving); `Some` = a lagom-pinned spawn the G14-B/C handlers enforce the
    /// pins for. This unit stores it ONLY — the kind/language/tool gates above
    /// remain the sole enforced surface until those handlers land.
    pub authority: Option<AuthorityBinding>,
}

impl ScopeBinding {
    /// A binding with no `_allow` narrowing and no `_deny` exclusions —
    /// every kind, language, and tool is permitted. The default for a
    /// consumer that opts out of gating entirely (§1.1.6: Hylla supports
    /// gating, it never forces it).
    pub fn unrestricted() -> Self {
        Self::default()
    }

    /// Attaches (or clears) the per-spawn [`AuthorityBinding`], returning the
    /// binding for a builder-style bind path (`hylla serve` AC5). Kept separate
    /// from the kind/language/tool sets because authority is a DISTINCT gate
    /// dimension (SPEC §3.1.3) the G14-B/C handlers own, not a fourth allow/deny
    /// list.
    #[must_use]
    pub fn with_authority(mut self, authority: Option<AuthorityBinding>) -> Self {
        self.authority = authority;
        self
    }

    /// True if `kind` is visible/writable under this binding.
    pub fn allows_kind(&self, kind: &str) -> bool {
        allows(kind, &self.kinds_allow, &self.kinds_deny)
    }

    /// True if `language` is visible under this binding.
    pub fn allows_language(&self, language: &str) -> bool {
        allows(language, &self.language_allow, &self.language_deny)
    }

    /// True if the `hylla_*` wire name `tool` is exposed under this
    /// binding.
    pub fn allows_tool(&self, tool: &str) -> bool {
        allows(tool, &self.tools_allow, &self.tools_deny)
    }

    /// Gates a write op by `kind`, per SPEC §1.1.16 ("write ops... raising
    /// `out-of-scope-write` rather than silently succeeding").
    pub fn check_write(&self, kind: &str) -> Result<(), McpError> {
        if self.allows_kind(kind) {
            Ok(())
        } else {
            Err(McpError::OutOfScopeWrite { kind: kind.into() })
        }
    }

    /// Gates a direct tool call by wire name, per SPEC §1.1.7's tool-level
    /// half of the gate.
    pub fn check_tool(&self, wire_name: &str) -> Result<(), McpError> {
        if self.allows_tool(wire_name) {
            Ok(())
        } else {
            Err(McpError::ToolNotEnabled {
                wire_name: wire_name.into(),
            })
        }
    }
}

/// The shared allow-then-deny evaluation both `kinds_allow`/`kinds_deny` and
/// `language_allow`/`language_deny` (and `tools_allow`/`tools_deny`) apply:
/// an explicit allow-list narrows first, then a deny-list always wins.
fn allows(value: &str, allow: &Option<HashSet<String>>, deny: &HashSet<String>) -> bool {
    if deny.contains(value) {
        return false;
    }
    match allow {
        Some(set) => set.contains(value),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn unrestricted_allows_everything() {
        let scope = ScopeBinding::unrestricted();
        assert!(scope.allows_kind("code.Function"));
        assert!(scope.allows_language("rust"));
        assert!(scope.allows_tool("hylla_search"));
    }

    #[test]
    fn allow_list_narrows_to_exactly_itself() {
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(HashSet::from([String::from("code.Function")]));
        assert!(scope.allows_kind("code.Function"));
        assert!(!scope.allows_kind("code.Class"));
    }

    #[test]
    fn deny_list_wins_even_over_an_explicit_allow() {
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(HashSet::from([String::from("code.Function")]));
        scope.kinds_deny = HashSet::from([String::from("code.Function")]);
        assert!(!scope.allows_kind("code.Function"));
    }

    #[test]
    fn check_write_raises_out_of_scope_write_for_a_denied_kind() {
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_deny = HashSet::from([String::from("code.Function")]);
        let err = scope.check_write("code.Function").unwrap_err();
        assert_eq!(
            err,
            McpError::OutOfScopeWrite {
                kind: "code.Function".into()
            }
        );
    }

    #[test]
    fn check_write_succeeds_for_an_allowed_kind() {
        let scope = ScopeBinding::unrestricted();
        assert!(scope.check_write("code.Function").is_ok());
    }

    #[test]
    fn check_tool_raises_tool_not_enabled_when_outside_the_allow_list() {
        let mut scope = ScopeBinding::unrestricted();
        scope.tools_allow = Some(HashSet::from([String::from("hylla_search")]));
        let err = scope.check_tool("hylla_ingest").unwrap_err();
        assert_eq!(
            err,
            McpError::ToolNotEnabled {
                wire_name: "hylla_ingest".into()
            }
        );
    }

    #[test]
    fn empty_allow_set_permits_nothing_distinct_from_none() {
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(HashSet::new());
        assert!(!scope.allows_kind("code.Function"));
    }

    #[test]
    fn unrestricted_is_authority_unbound_and_with_authority_binds() {
        use hylla_model::ArtifactRef;

        use crate::authority::{AuthorityBinding, VersionPin};

        let scope = ScopeBinding::unrestricted();
        assert!(scope.authority.is_none(), "unrestricted is unbound");

        let binding = AuthorityBinding {
            artifact: ArtifactRef::new("github.com/me/foo", "main").unwrap(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let bound = ScopeBinding::unrestricted().with_authority(Some(binding.clone()));
        assert_eq!(bound.authority, Some(binding));
    }
}
