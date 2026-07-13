//! `McpError` — the typed error surface every tool body in this crate
//! branches on.
//!
//! SPEC §1.1.16 requires that scope violations raise a *typed* condition
//! (`out-of-scope-write`, `traversal-error: filtered-cycle-detected`) rather
//! than a stringly-encoded message an agent has to substring-match. Every
//! variant here maps 1:1 onto an invariant named in the spec digest so a
//! future tool body can `match` on the variant instead of grepping
//! `to_string()`. [`McpError`] also converts into rmcp's wire-level
//! [`rmcp::ErrorData`] so tool handlers can `?`-propagate it directly.

use hylla_settings::TrustDecision;
use thiserror::Error;

/// Errors raised by the scope gate, the tool registry/view layer, or the
/// graph-nav tunneling primitive.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum McpError {
    /// A GDD/edit tool (`hylla_graph_edit.*`) targeted a repo path that the
    /// persisted trust table does not mark `Trusted` (DL-1/DL-10/DL-12).
    /// Raised BEFORE any byte is written. Both `Denied` and `Unknown` (no
    /// recorded consent) refuse: a headless Hylla-spawned agent has no TTY and
    /// can never self-grant filesystem trust, so anything short of an explicit
    /// human `Trusted` fails LOUD here. `path` is the CANONICALIZED
    /// (symlink-resolved) real path checked — never the raw lexical input — so
    /// the message names exactly what was denied.
    #[error("trust-required: repo path `{path}` is not trusted (decision: {decision:?})")]
    UntrustedRepo {
        /// The canonicalized real path that failed the trust gate.
        path: String,
        /// The recorded decision — `Denied` or `Unknown`, never `Trusted`.
        decision: TrustDecision,
    },

    /// A write op (`hylla_graph_edit.*`) targeted a `kind` the caller's
    /// [`crate::scope::ScopeBinding`] does not permit — SPEC §1.1.16: write
    /// ops are "symmetrically scope-gated, raising `out-of-scope-write`
    /// rather than silently succeeding."
    #[error("out-of-scope-write: kind `{kind}` is not writable under the current scope binding")]
    OutOfScopeWrite {
        /// The node/edge `kind` the write attempted to touch.
        kind: String,
    },

    /// A wire-name was called that the caller's `tools_allow`/`tools_deny`
    /// binding does not enable — the tool-level half of the "disallowed
    /// tools never appear in `tools/list`" contract (SPEC §1.1.7); this
    /// variant is what a direct `call_tool` (bypassing the advertised list)
    /// is rejected with.
    #[error("tool `{wire_name}` is not enabled for the current scope binding")]
    ToolNotEnabled {
        /// The `hylla_*` wire name that was called.
        wire_name: String,
    },

    /// Graph-nav tunneling (SPEC §1.1.16) walked into a cycle composed
    /// entirely of scope-filtered nodes, so it can never reach a visible
    /// node again — this must terminate loudly rather than loop forever or
    /// silently truncate.
    #[error("traversal-error: filtered-cycle-detected at node `{node_id}`")]
    FilteredCycleDetected {
        /// The id of the filtered node the walk revisited.
        node_id: String,
    },
}

impl From<McpError> for rmcp::ErrorData {
    /// Maps each [`McpError`] variant onto the closest-matching JSON-RPC
    /// error shape rmcp defines, carrying the variant name in `data` so a
    /// client that DOES want to branch on the typed condition (rather than
    /// the human-readable `message`) still can, without substring-matching.
    fn from(err: McpError) -> Self {
        let data = Some(serde_json::json!({ "hylla_error": variant_tag(&err) }));
        match &err {
            McpError::UntrustedRepo { .. } => {
                rmcp::ErrorData::invalid_params(err.to_string(), data)
            }
            McpError::OutOfScopeWrite { .. } => {
                rmcp::ErrorData::invalid_params(err.to_string(), data)
            }
            McpError::ToolNotEnabled { .. } => {
                rmcp::ErrorData::invalid_request(err.to_string(), data)
            }
            McpError::FilteredCycleDetected { .. } => {
                rmcp::ErrorData::internal_error(err.to_string(), data)
            }
        }
    }
}

/// A stable machine-readable tag per variant, independent of the
/// human-readable `Display` text (which callers must never substring-match).
fn variant_tag(err: &McpError) -> &'static str {
    match err {
        McpError::UntrustedRepo { .. } => "trust_required",
        McpError::OutOfScopeWrite { .. } => "out-of-scope-write",
        McpError::ToolNotEnabled { .. } => "tool-not-enabled",
        McpError::FilteredCycleDetected { .. } => "filtered-cycle-detected",
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn out_of_scope_write_displays_the_kind() {
        let err = McpError::OutOfScopeWrite {
            kind: "code.Function".into(),
        };
        assert_eq!(
            err.to_string(),
            "out-of-scope-write: kind `code.Function` is not writable under the current scope binding"
        );
    }

    #[test]
    fn filtered_cycle_displays_traversal_error_prefix() {
        let err = McpError::FilteredCycleDetected {
            node_id: "n1".into(),
        };
        assert!(
            err.to_string()
                .starts_with("traversal-error: filtered-cycle-detected")
        );
    }

    #[test]
    fn conversion_to_rmcp_error_data_carries_the_variant_tag() {
        let err = McpError::ToolNotEnabled {
            wire_name: "hylla_ingest".into(),
        };
        let data: rmcp::ErrorData = err.into();
        let payload = data.data.expect("error data must carry the variant tag");
        assert_eq!(payload["hylla_error"], "tool-not-enabled");
    }

    #[test]
    fn each_variant_maps_to_a_distinct_tag() {
        let tags = [
            variant_tag(&McpError::UntrustedRepo {
                path: "/x".into(),
                decision: TrustDecision::Unknown,
            }),
            variant_tag(&McpError::OutOfScopeWrite { kind: "x".into() }),
            variant_tag(&McpError::ToolNotEnabled {
                wire_name: "x".into(),
            }),
            variant_tag(&McpError::FilteredCycleDetected {
                node_id: "x".into(),
            }),
        ];
        let unique: std::collections::HashSet<_> = tags.iter().collect();
        assert_eq!(unique.len(), tags.len());
    }

    /// The T2 trust-gate wire contract: an `UntrustedRepo` refusal converts to
    /// rmcp `invalid_params` carrying the distinct machine tag `trust_required`
    /// (so a client branches on the typed condition, never substring-matches
    /// the message).
    #[test]
    fn untrusted_repo_carries_the_trust_required_tag() {
        let err = McpError::UntrustedRepo {
            path: "/w/proj".into(),
            decision: TrustDecision::Unknown,
        };
        let data: rmcp::ErrorData = err.into();
        let payload = data.data.expect("error data must carry the variant tag");
        assert_eq!(payload["hylla_error"], "trust_required");
    }
}
