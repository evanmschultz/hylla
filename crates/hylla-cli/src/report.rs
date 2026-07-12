//! The typed `Report` seam: every non-`serve` subcommand produces one of
//! these, and this is the ONE place that decides how it prints — either a
//! human-readable line (default) or machine-readable JSON (`--json`,
//! SPEC-adjacent CLI convention every Hylla subcommand shares).
//!
//! `serve` deliberately never produces a `Report` — see `cmd::run`'s doc for
//! why (stdout protocol purity: only the MCP JSON-RPC stream may touch
//! stdout while serving).

use serde::Serialize;

use crate::cmd::config::ConfigReport;
use crate::cmd::data::MigrateReport;
use crate::cmd::debrief::DebriefReport;

/// One subcommand's typed result, tagged by kind so `--json` output is
/// self-describing without a caller needing to know which subcommand ran.
#[derive(Debug, Serialize)]
#[serde(tag = "kind")]
pub enum Report {
    /// `hylla ingest`'s result — the real, non-zero counts an ingest run
    /// produced.
    Ingest(hylla_ingest::IngestReport),
    /// `hylla debrief`'s result.
    Debrief(DebriefReport),
    /// `hylla config show`'s result.
    Config(ConfigReport),
    /// `hylla data migrate`'s result — source→target paths + copied counts.
    Migrate(MigrateReport),
}

impl Report {
    /// Prints this report to stdout: pretty JSON when `json` is set,
    /// otherwise a short human-readable summary line.
    pub fn print(&self, json: bool) {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(self).expect("Report always serializes")
            );
        } else {
            println!("{}", self.human());
        }
    }

    fn human(&self) -> String {
        match self {
            Report::Ingest(r) => format!(
                "ingested {} file(s) ({} skipped): {} node(s), {} edge(s), {} blob(s), {} version window(s) closed",
                r.files_ingested,
                r.files_skipped,
                r.nodes_written,
                r.edges_written,
                r.blobs_stored,
                r.windows_closed
            ),
            Report::Debrief(r) => format!(
                "debrief visited {} node(s) (truncated={}); {} suggestion(s), {} unknown(s)",
                r.nodes.len(),
                r.truncated,
                r.suggested_next.len(),
                r.unknowns.len()
            ),
            Report::Config(r) => format!(
                "data root {} ({}); corpus_db {} ({}); settings_db {} ({}); blobs {} ({})",
                r.root,
                r.root_provenance,
                r.corpus_db,
                r.corpus_db_provenance,
                r.settings_db,
                r.settings_db_provenance,
                r.blobs,
                r.blobs_provenance,
            ),
            Report::Migrate(r) => format!(
                "migrated corpus db {} -> {} ({} bytes); {} blob(s) ({} bytes) {} -> {}; source left intact",
                r.corpus_db_from,
                r.corpus_db_to,
                r.corpus_db_bytes,
                r.blobs_copied,
                r.blob_bytes,
                r.blobs_from,
                r.blobs_to,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_report() -> Report {
        Report::Config(ConfigReport {
            root: "/data/io.hylla.app".to_string(),
            root_provenance: "platform default".to_string(),
            corpus_db: "/data/io.hylla.app/hylla.db".to_string(),
            corpus_db_provenance: "under data root".to_string(),
            settings_db: "/data/io.hylla.app/settings.db".to_string(),
            settings_db_provenance: "under data root".to_string(),
            blobs: "/data/io.hylla.app/blobs".to_string(),
            blobs_provenance: "under data root".to_string(),
        })
    }

    /// Snapshot of the exact `--json` shape a caller (an agent harness
    /// scripting the CLI) can rely on — a change to this shape should show
    /// up as a reviewable snapshot diff, never a silent field rename.
    #[test]
    fn config_report_json_shape_snapshot() {
        let report = config_report();
        let json = serde_json::to_string_pretty(&report).unwrap();
        insta::assert_snapshot!(json);
    }

    fn migrate_report() -> Report {
        Report::Migrate(crate::cmd::data::MigrateReport {
            corpus_db_from: "/proj/.hylla/db.sqlite3".to_string(),
            corpus_db_to: "/data/io.hylla.app/hylla.db".to_string(),
            corpus_db_bytes: 4096,
            blobs_from: "/proj/.hylla/blobs".to_string(),
            blobs_to: "/data/io.hylla.app/blobs".to_string(),
            blobs_copied: 3,
            blob_bytes: 512,
        })
    }

    /// (d) Snapshot of `hylla data migrate --json` — the migration report shape
    /// a scripting harness relies on; a field rename shows as a snapshot diff.
    #[test]
    fn migrate_report_json_shape_snapshot() {
        let json = serde_json::to_string_pretty(&migrate_report()).unwrap();
        insta::assert_snapshot!(json);
    }

    #[test]
    fn migrate_human_output_names_both_ends_and_source_intact() {
        assert_eq!(
            migrate_report().human(),
            "migrated corpus db /proj/.hylla/db.sqlite3 -> /data/io.hylla.app/hylla.db \
             (4096 bytes); 3 blob(s) (512 bytes) /proj/.hylla/blobs -> \
             /data/io.hylla.app/blobs; source left intact"
        );
    }

    #[test]
    fn human_output_names_the_resolved_db_path() {
        let report = config_report();
        assert_eq!(
            report.human(),
            "data root /data/io.hylla.app (platform default); \
             corpus_db /data/io.hylla.app/hylla.db (under data root); \
             settings_db /data/io.hylla.app/settings.db (under data root); \
             blobs /data/io.hylla.app/blobs (under data root)"
        );
    }
}
