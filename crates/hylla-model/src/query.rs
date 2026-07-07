//! `NodeQuery` / `EdgeQuery` — the filter shapes shared by every storage read
//! path (`nodes`/`nodes_page`/`edges`/`edges_page`).
//!
//! Both queries carry `as_of_version: Option<Version>` because real
//! time-travel is a locked ruling for this rebuild (`RUST_REWRITE_LESSONS.md`
//! §6, `docs/MVP_BUILD_PLAN.md` preamble item 4): a read with `as_of_version
//! = None` sees HEAD (the currently-open window), and a read with
//! `Some(v)` must resolve to whichever row's `VersionWindow` contains `v` —
//! including a closed history row — rather than always returning latest
//! state as the Go MVP effectively did despite carrying the column.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::ids::NodeId;
use crate::scope::Scope;
use crate::version::Version;

/// Filters a `nodes`/`nodes_page` storage read.
///
/// `scope: None` means "no scope filter" (search across every scope the
/// caller is otherwise permitted to see); `Some(scope)` narrows to one
/// artifact or to the shared corpus scope. `kinds: Vec::new()` means "any
/// kind" — an empty allow-list is "unfiltered", never "match nothing",
/// matching the same convention used by the MCP `scope_binding.kinds_allow`
/// gate (SPEC §1.1.16) where an absent filter is permissive, not exclusive.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeQuery {
    /// Restrict to one scope, or `None` for no scope filter.
    pub scope: Option<Scope>,
    /// Restrict to these structural kinds (e.g. `code.Function`), or empty
    /// for no kind filter.
    pub kinds: Vec<SmolStr>,
    /// Read as of this version (time-travel), or `None` for HEAD.
    pub as_of_version: Option<Version>,
}

/// Filters an `edges`/`edges_page` storage read.
///
/// `from`/`to` narrow to edges touching a specific endpoint node; both
/// `None` means "no endpoint filter". See [`NodeQuery`] for the `scope`/
/// `kinds`/`as_of_version` conventions, which this type mirrors.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EdgeQuery {
    /// Restrict to one scope, or `None` for no scope filter.
    pub scope: Option<Scope>,
    /// Restrict to these edge kinds (e.g. `imports`, `contains`), or empty
    /// for no kind filter.
    pub kinds: Vec<SmolStr>,
    /// Restrict to edges originating at this node, or `None` for any
    /// source.
    pub from: Option<NodeId>,
    /// Restrict to edges terminating at this node, or `None` for any
    /// target.
    pub to: Option<NodeId>,
    /// Read as of this version (time-travel), or `None` for HEAD.
    pub as_of_version: Option<Version>,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;

    #[test]
    fn default_node_query_has_no_filters_and_head_version() {
        let q = NodeQuery::default();
        assert_eq!(q.scope, None);
        assert!(q.kinds.is_empty());
        assert_eq!(q.as_of_version, None);
    }

    #[test]
    fn node_query_carries_as_of_version() {
        let q = NodeQuery {
            as_of_version: Some(Version::new(7)),
            ..Default::default()
        };
        assert_eq!(q.as_of_version, Some(Version::new(7)));
    }

    #[test]
    fn default_edge_query_has_no_endpoint_filters() {
        let q = EdgeQuery::default();
        assert_eq!(q.from, None);
        assert_eq!(q.to, None);
        assert_eq!(q.as_of_version, None);
    }

    #[test]
    fn edge_query_can_pin_both_endpoints_and_a_version() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let a = NodeIdBuilder::new(&artifact).segment("a").build();
        let b = NodeIdBuilder::new(&artifact).segment("b").build();
        let q = EdgeQuery {
            from: Some(a.clone()),
            to: Some(b.clone()),
            as_of_version: Some(Version::new(3)),
            ..Default::default()
        };
        assert_eq!(q.from, Some(a));
        assert_eq!(q.to, Some(b));
        assert_eq!(q.as_of_version, Some(Version::new(3)));
    }

    #[test]
    fn node_query_serde_round_trips() {
        let q = NodeQuery {
            kinds: vec![SmolStr::from("code.Function")],
            as_of_version: Some(Version::new(1)),
            ..Default::default()
        };
        let json = serde_json::to_string(&q).unwrap();
        let back: NodeQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q);
    }
}
