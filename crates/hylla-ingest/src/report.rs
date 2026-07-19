//! `IngestReport` — real, non-zero counts of what one
//! `IngestPipeline::ingest` call actually did.
//!
//! `docs/RUST_REWRITE_EVALUATION.md` ("cli-config" CHANGE item): the Go MVP's
//! ingest report returned zero counts even on a successful ingest.
//! `hylla_model::ApplyReport` is the storage-layer half of that fix (every
//! count is a real observation, never a placeholder); this type is the
//! ingest-layer half — `nodes_written`/`edges_written`/`windows_closed` are
//! read straight back off the real `ApplyReport` a single `Storage::apply`
//! call returned (never re-derived or guessed), and `blobs_stored` is
//! tallied while actually building each file's output.

use camino::Utf8PathBuf;
use hylla_storage::ReconcileReport;
use serde::{Deserialize, Serialize};

use crate::surfaces::lockfile::LockfileDependencyReport;

/// Why one walked file was skipped rather than built into the graph.
///
/// A typed enum (never a free-text string) so a caller can branch on the
/// reason instead of string-matching it — the same discipline
/// `hylla_storage::StorageError`'s own doc comment describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkipReason {
    /// The file routed to the non-byte-addressable document pipeline
    /// ([`crate::router::Route::Doc`]), but this `IngestPipeline` was built
    /// with no `DocLoader` configured (see [`crate::runner::run_file`]'s
    /// doc). Skipping — rather than failing the whole ingest — lets a
    /// caller ingest a purely-code repo without binding the native pdfium
    /// library; the skip is still reported explicitly here rather than
    /// silently dropping the file (SPEC §1.1.22 NO SILENT CAPS).
    NoDocLoaderConfigured,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkipReason::NoDocLoaderConfigured => {
                write!(f, "no DocLoader configured for this pipeline")
            }
        }
    }
}

/// One skipped file, paired with why it was skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedFile {
    /// The path (as yielded by the walk) that was skipped.
    pub path: Utf8PathBuf,
    /// Why this file was skipped rather than built.
    pub reason: SkipReason,
}

/// The result of one `IngestPipeline::ingest` call.
///
/// Every count describes THIS call only, matching the same "no folded-in
/// running totals" contract `hylla_model::ApplyReport` documents, so a
/// caller can verify "this ingest did what I expected" independent of prior
/// ingest history.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IngestReport {
    /// Total files the repo walk yielded, before routing/skip decisions.
    pub files_walked: u64,
    /// Files actually built into nodes/edges and applied to storage.
    pub files_ingested: u64,
    /// Files the walk yielded but were NOT built — always
    /// `skipped.len() as u64`. See [`Self::skipped`] for the reason behind
    /// each one; never a bare count standing in for silently-dropped detail.
    pub files_skipped: u64,
    /// Every skipped file with its reason.
    pub skipped: Vec<SkippedFile>,
    /// Nodes written by this ingest's `Storage::apply` call, read straight
    /// off the real `hylla_model::ApplyReport`.
    pub nodes_written: u64,
    /// Edges written — see [`Self::nodes_written`].
    pub edges_written: u64,
    /// Content-addressed blobs stored while building doc-pipeline files
    /// (Layer0 raw bytes + one Layer1 page image per page — SPEC §6.6.6).
    pub blobs_stored: u64,
    /// Previously-open version windows closed by this ingest's `apply`
    /// call — a positive count on a re-ingest is the caller's proof real
    /// time-travel happened rather than an in-place overwrite.
    pub windows_closed: u64,
    /// The V7 pre-ingest working-band sweep result (`ReconcileReport::empty`
    /// on the steady-state clean path). A non-clean report means this ingest
    /// found and cleaned residue from a crashed/abandoned GDD edit session
    /// BEFORE applying — surfaced here so the recovery is never silent
    /// (SPEC §1.1.22 NO SILENT CAPS), not folded into the write counts.
    pub reconcile: ReconcileReport,
    /// Repo-relative paths of NESTED `go.mod`/`tsconfig.json` files the walk
    /// yielded but the XH2 cross-file resolver did NOT consult — it builds ONE
    /// corpus-global `Project` rooted at the repo root, so a monorepo
    /// sub-package's config is currently out of scope (per-config Project
    /// scoping is roadmap). Surfaced here (never silently ignored, SPEC §1.1.22
    /// NO SILENT CAPS) so a caller sees which sub-package aliases/module roots
    /// were not applied. Empty on the common single-project repo.
    #[serde(default)]
    pub ignored_project_configs: Vec<Utf8PathBuf>,
    /// Per-lockfile within-corpus dependency-graph materialization results (S4)
    /// — one entry per discovered `Cargo.lock`/`package-lock.json` whose
    /// `deps.Package`/`depends_on` graph was folded into THIS ingest's atomic
    /// apply. Each carries `packages_written`/`edges_written`/`edges_unresolved`
    /// so a caller sees exactly how complete each lockfile's graph is —
    /// unresolved (ambiguous/absent) children are REPORTED here, never silently
    /// dropped (SPEC §1.1.22 NO SILENT CAPS). Empty on a repo with no lockfile.
    #[serde(default)]
    pub lockfile_dependencies: Vec<LockfileDependencyReport>,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn default_report_is_all_zero_and_no_skips() {
        let r = IngestReport::default();
        assert_eq!(r.files_walked, 0);
        assert_eq!(r.files_ingested, 0);
        assert_eq!(r.files_skipped, 0);
        assert!(r.skipped.is_empty());
        assert_eq!(r.nodes_written, 0);
        assert_eq!(r.edges_written, 0);
        assert_eq!(r.blobs_stored, 0);
        assert_eq!(r.windows_closed, 0);
        assert!(r.reconcile.is_clean());
        assert!(r.ignored_project_configs.is_empty());
    }

    #[test]
    fn skip_reason_displays_a_human_readable_message() {
        assert_eq!(
            SkipReason::NoDocLoaderConfigured.to_string(),
            "no DocLoader configured for this pipeline"
        );
    }

    #[test]
    fn ingest_report_serde_round_trips_with_skips() {
        let report = IngestReport {
            files_walked: 3,
            files_ingested: 2,
            files_skipped: 1,
            skipped: vec![SkippedFile {
                path: Utf8PathBuf::from("paper.pdf"),
                reason: SkipReason::NoDocLoaderConfigured,
            }],
            nodes_written: 10,
            edges_written: 5,
            blobs_stored: 0,
            windows_closed: 0,
            reconcile: ReconcileReport::empty(),
            ignored_project_configs: vec![Utf8PathBuf::from("sub/go.mod")],
            lockfile_dependencies: vec![LockfileDependencyReport {
                path: Utf8PathBuf::from("Cargo.lock"),
                ecosystem: "cargo".to_string(),
                graph: hylla_deps::DepGraphReport {
                    packages_written: 3,
                    edges_written: 2,
                    edges_unresolved: 1,
                },
            }],
        };
        let json = serde_json::to_string(&report).unwrap();
        let back: IngestReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, report);
    }
}
