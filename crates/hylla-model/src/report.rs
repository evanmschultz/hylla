//! `ApplyReport` — what a `Storage::apply(ChangeSet)` call actually did.
//!
//! The Go MVP's ingest report returned zero counts even on a successful
//! ingest. This type is the
//! storage-layer half of that fix: every field is a real count the adapter
//! observed while performing the write, never a placeholder zero. Adapters
//! populate the closed-window count too, so a caller can positively confirm
//! real time-travel happened (a re-ingest that updates existing rows closes
//! prior windows rather than silently overwriting them).

use serde::{Deserialize, Serialize};

use crate::changeset::ChangeSet;

/// The result of one successful `apply(ChangeSet)` call.
///
/// All counts describe THIS call's batch only — an adapter must not fold in
/// running totals from prior calls, so a caller can verify "this apply did
/// what I asked" independent of history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApplyReport {
    /// Number of nodes written (inserted or updated) by this batch.
    pub nodes_written: u64,
    /// Number of edges written (inserted or updated) by this batch.
    pub edges_written: u64,
    /// Number of previously-open version windows closed by this batch (real
    /// time-travel: an upsert to an existing identity-triple key closes the
    /// prior row instead of overwriting it in place).
    pub windows_closed: u64,
    /// Number of file paths whose prior nodes/edges were evicted by this
    /// batch's `evict_file_paths`. A `deps.Package` id path there closes
    /// package rows, not a file, and is not counted.
    pub files_evicted: u64,
}

impl ApplyReport {
    /// Builds a report whose `nodes_written`/`edges_written`/`files_evicted`
    /// counts reflect exactly what `cs` asked to write — the shape an
    /// adapter starts from before adding the `windows_closed` count it
    /// observes at write time (this constructor cannot know that; it is
    /// derived from the adapter's actual upsert behavior, not from the
    /// batch alone).
    pub fn for_changeset(cs: &ChangeSet) -> Self {
        Self {
            nodes_written: cs.nodes.len() as u64,
            edges_written: cs.edges.len() as u64,
            windows_closed: 0,
            files_evicted: cs
                .evict_file_paths
                .iter()
                .filter(|path| {
                    path.components()
                        .next()
                        .is_none_or(|first| first.as_str() != crate::ids::DEP_PACKAGE_SEGMENT)
                })
                .count() as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;
    use crate::node::{Node, NodeCore};
    use crate::scope::Scope;
    use crate::snapshot::{Snapshot, SnapshotWindow};

    fn node(name: &str) -> Node {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(name).build(),
                scope: Scope::Artifact(artifact),
                kind: SmolStr::from("code.Function"),
                name: SmolStr::from(name),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        }
    }

    #[test]
    fn default_report_is_all_zero_counts() {
        let r = ApplyReport::default();
        assert_eq!(r.nodes_written, 0);
        assert_eq!(r.edges_written, 0);
        assert_eq!(r.windows_closed, 0);
        assert_eq!(r.files_evicted, 0);
    }

    #[test]
    fn for_changeset_reports_real_non_zero_counts() {
        let cs = ChangeSet {
            scope: Scope::Artifact(ArtifactRef::new("github.com/me/foo", "main").unwrap()),
            evict_file_paths: vec![Utf8PathBuf::from("src/old.rs")],
            nodes: vec![node("a"), node("b")],
            edges: Vec::new(),
        };

        let report = ApplyReport::for_changeset(&cs);
        assert_eq!(report.nodes_written, 2);
        assert_eq!(report.edges_written, 0);
        assert_eq!(report.files_evicted, 1);
    }

    /// A `deps.Package` id path evicts a package row, not a file, so
    /// `files_evicted` leaves it out.
    #[test]
    fn files_evicted_counts_file_paths_only() {
        let cs = ChangeSet {
            scope: Scope::Artifact(ArtifactRef::new("github.com/me/foo", "main").unwrap()),
            evict_file_paths: vec![
                Utf8PathBuf::from("src/old.rs"),
                Utf8PathBuf::from("deps-package/cargo/itoa/1.0.0"),
            ],
            nodes: vec![node("a")],
            edges: Vec::new(),
        };

        assert_eq!(ApplyReport::for_changeset(&cs).files_evicted, 1);
    }

    #[test]
    fn apply_report_serde_round_trips() {
        let r = ApplyReport {
            nodes_written: 5,
            edges_written: 3,
            windows_closed: 1,
            files_evicted: 0,
        };
        let json = serde_json::to_string(&r).unwrap();
        let back: ApplyReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }
}
