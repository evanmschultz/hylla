//! `NodeQuery` / `EdgeQuery` — the filter shapes shared by every storage read
//! path (`nodes`/`nodes_page`/`edges`/`edges_page`).
//!
//! Independent corpus endpoints use `axes`. The legacy `snapshot` route retains
//! the GDD/WORK edit clock. A read cannot combine these different clocks.

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::ids::NodeId;
use crate::scope::Scope;
use crate::snapshot::Snapshot;

/// A typed comparator over the legacy GDD/WORK edit clock.
/// Independent corpus endpoints use [`crate::ValidatedAxisQuery`] instead.
/// Two distinct read shapes are encoded:
///
/// - [`At`](Self::At) — POINT-IN-TIME / `as_of`: the single row whose half-open
///   window `[version_start, version_end)` CONTAINS the snapshot (state *as of*
///   that snapshot). This is the sugar the old `as_of_version` field carried;
///   build it via [`SnapshotPredicate::at`].
/// - the four INEQUALITIES ([`Before`](Self::Before)/[`AtOrBefore`](Self::AtOrBefore)/
///   [`After`](Self::After)/[`AtOrAfter`](Self::AtOrAfter)) — HISTORY selection by
///   the row's `version_start` (the snapshot each row BECAME current at), so a
///   single identity can yield MULTIPLE historical rows (e.g. `>= s` = every
///   version that opened at or after `s`). `version_start` is the natural axis:
///   it is the monotonic per-row birth clock, unlike the point containment `At`
///   uses.
///
/// A dedicated enum (never a `(op, snapshot)` tuple + stringly op) so the SQL
/// builder and the in-memory contract backend both match EXHAUSTIVELY — a new
/// comparator cannot be added without every match arm being revisited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapshotPredicate {
    /// `=` point-in-time: the row whose window contains this snapshot (the
    /// `as_of` read). Sugar constructor: [`SnapshotPredicate::at`].
    At(Snapshot),
    /// `<` rows whose `version_start` is strictly before this snapshot.
    Before(Snapshot),
    /// `<=` rows whose `version_start` is at or before this snapshot.
    AtOrBefore(Snapshot),
    /// `>` rows whose `version_start` is strictly after this snapshot.
    After(Snapshot),
    /// `>=` rows whose `version_start` is at or after this snapshot.
    AtOrAfter(Snapshot),
    /// Rows whose window CLOSED strictly after this snapshot: `version_end`
    /// set and greater than it, whenever the row opened. What a reader that
    /// last looked at this snapshot needs to learn what was replaced or
    /// deleted since, without reading the whole history.
    ClosedAfter(Snapshot),
}

impl SnapshotPredicate {
    /// The `as_of` SUGAR: a point-in-time read of the state AS OF `snapshot`
    /// (the row whose window contains it). Named so call sites read as the old
    /// `as_of_version: Some(v)` intent while going through the typed comparator.
    #[must_use]
    pub fn at(snapshot: Snapshot) -> Self {
        Self::At(snapshot)
    }
}

/// Filters a `nodes`/`nodes_page` storage read.
///
/// Without `axes`, `scope: None` means "no scope filter" (search across every
/// scope the caller is otherwise permitted to see). With `axes`, it selects
/// exactly the validated artifact and shared corpus scopes. `Some(scope)`
/// narrows to one validated scope when axes are present, or to any one scope
/// otherwise. `kinds: Vec::new()` means "any
/// kind" — an empty allow-list is "unfiltered", never "match nothing",
/// matching the same convention used by the MCP `scope_binding.kinds_allow`
/// gate (SPEC §1.1.16) where an absent filter is permissive, not exclusive.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeQuery {
    /// Restrict to one scope. With `axes`, `None` selects its exact validated
    /// scope list; without `axes`, `None` adds no scope filter.
    pub scope: Option<Scope>,
    /// Restrict to these structural kinds (e.g. `code.Function`), or empty
    /// for no kind filter.
    pub kinds: Vec<SmolStr>,
    /// Restrict to nodes whose locator points at this `file_path`, or `None`
    /// for no file filter. Backed by the denormalized indexed `file_path`
    /// column (SPEC §6.7.5:1589) — the read the GDD intersection re-ingest
    /// (§6.7.5:1623) pulls EVERY open node in an edited file with, to refresh
    /// each one's file-level drift hashes + shifted offsets after one edit.
    pub file_path: Option<Utf8PathBuf>,
    /// The temporal comparator (time-travel), or `None` for HEAD (the open
    /// window). `None` reads current state; `Some(pred)` selects history per
    /// [`SnapshotPredicate`]. `as_of` = `Some(SnapshotPredicate::at(v))`.
    pub snapshot: Option<SnapshotPredicate>,
    /// Independent corpus endpoint predicates over the validated selected scopes.
    /// Cannot be combined with `snapshot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<crate::ValidatedAxisQuery>,
}

/// Filters an `edges`/`edges_page` storage read.
///
/// `from`/`to` narrow to edges touching a specific endpoint node; both
/// `None` means "no endpoint filter". See [`NodeQuery`] for the `scope`/
/// `kinds`/`snapshot` conventions, which this type mirrors.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EdgeQuery {
    /// Restrict to one scope. With `axes`, `None` selects its exact validated
    /// scope list; without `axes`, `None` adds no scope filter.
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
    /// The temporal comparator (time-travel), or `None` for HEAD — see
    /// [`NodeQuery::snapshot`].
    pub snapshot: Option<SnapshotPredicate>,
    /// Independent corpus endpoint predicates over the validated selected scopes.
    /// Cannot be combined with `snapshot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<crate::ValidatedAxisQuery>,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;

    #[test]
    fn default_node_query_has_no_filters_and_head_snapshot() {
        let q = NodeQuery::default();
        assert_eq!(q.scope, None);
        assert!(q.kinds.is_empty());
        assert_eq!(q.file_path, None);
        assert_eq!(q.snapshot, None);
    }

    #[test]
    fn node_query_carries_a_file_path_filter() {
        let q = NodeQuery {
            file_path: Some(Utf8PathBuf::from("src/main.rs")),
            ..Default::default()
        };
        assert_eq!(
            q.file_path.as_deref().map(|p| p.as_str()),
            Some("src/main.rs")
        );
        let json = serde_json::to_string(&q).unwrap();
        let back: NodeQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q);
    }

    #[test]
    fn at_sugar_is_the_equality_predicate() {
        // as_of = SUGAR over the equality predicate: `at(v)` == `At(v)`.
        assert_eq!(
            SnapshotPredicate::at(Snapshot::new(7)),
            SnapshotPredicate::At(Snapshot::new(7))
        );
    }

    #[test]
    fn node_query_carries_a_snapshot_predicate() {
        let q = NodeQuery {
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(7))),
            ..Default::default()
        };
        assert_eq!(q.snapshot, Some(SnapshotPredicate::At(Snapshot::new(7))));
    }

    #[test]
    fn default_edge_query_has_no_endpoint_filters() {
        let q = EdgeQuery::default();
        assert_eq!(q.from, None);
        assert_eq!(q.to, None);
        assert_eq!(q.snapshot, None);
    }

    #[test]
    fn edge_query_can_pin_both_endpoints_and_a_snapshot() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let a = NodeIdBuilder::new(&artifact).segment("a").build();
        let b = NodeIdBuilder::new(&artifact).segment("b").build();
        let q = EdgeQuery {
            from: Some(a.clone()),
            to: Some(b.clone()),
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(3))),
            ..Default::default()
        };
        assert_eq!(q.from, Some(a));
        assert_eq!(q.to, Some(b));
        assert_eq!(
            q.snapshot,
            Some(SnapshotPredicate::AtOrAfter(Snapshot::new(3)))
        );
    }

    #[test]
    fn snapshot_predicate_serde_round_trips_every_variant() {
        for pred in [
            SnapshotPredicate::At(Snapshot::new(1)),
            SnapshotPredicate::Before(Snapshot::new(2)),
            SnapshotPredicate::AtOrBefore(Snapshot::new(3)),
            SnapshotPredicate::After(Snapshot::new(4)),
            SnapshotPredicate::AtOrAfter(Snapshot::new(5)),
            SnapshotPredicate::ClosedAfter(Snapshot::new(6)),
        ] {
            let json = serde_json::to_string(&pred).unwrap();
            let back: SnapshotPredicate = serde_json::from_str(&json).unwrap();
            assert_eq!(back, pred);
        }
    }

    #[test]
    fn node_query_serde_round_trips() {
        let q = NodeQuery {
            kinds: vec![SmolStr::from("code.Function")],
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            ..Default::default()
        };
        let json = serde_json::to_string(&q).unwrap();
        let back: NodeQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q);
    }
}
