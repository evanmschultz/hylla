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
            Report::Ingest(r) => {
                let mut line = format!(
                    "ingested {} file(s) ({} skipped): {} node(s), {} edge(s), {} blob(s), {} version window(s) closed",
                    r.files_ingested,
                    r.files_skipped,
                    r.nodes_written,
                    r.edges_written,
                    r.blobs_stored,
                    r.windows_closed
                );
                // Surface the V7 pre-ingest sweep whenever it cleaned anything —
                // a destructive removal of crashed/abandoned GDD edit residue is
                // never silent (SPEC §1.1.22 NO SILENT CAPS). Steady-state clean
                // sweeps stay quiet so the common line is uncluttered.
                if !r.reconcile.is_clean() {
                    line.push_str(&format!(
                        "; reconcile: {} working row(s) removed, {} committed HEAD reopened",
                        r.reconcile.working_rows_removed, r.reconcile.committed_rows_reopened
                    ));
                    if !r.reconcile.bands_ahead.is_empty() {
                        line.push_str(&format!(
                            ", band(s) ahead of head {:?}",
                            r.reconcile.bands_ahead
                        ));
                    }
                }
                line
            }
            Report::Debrief(r) => format!(
                "debrief visited {} node(s) (truncated={}); {} suggestion(s), {} unknown(s)",
                r.nodes.len(),
                r.truncated,
                r.suggested_next.len(),
                r.unknowns.len()
            ),
            Report::Config(r) => {
                format!("storage.db_path = {} ({})", r.db_path, r.db_path_provenance)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_report() -> Report {
        Report::Config(ConfigReport {
            db_path: ".hylla/db.sqlite3".to_string(),
            db_path_provenance: "built-in default".to_string(),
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

    #[test]
    fn human_output_names_the_resolved_db_path() {
        let report = config_report();
        assert_eq!(
            report.human(),
            "storage.db_path = .hylla/db.sqlite3 (built-in default)"
        );
    }

    /// F3: a steady-state clean sweep keeps the ingest line uncluttered — no
    /// reconcile clause when nothing was removed.
    #[test]
    fn clean_ingest_human_line_omits_the_reconcile_clause() {
        let report = Report::Ingest(hylla_ingest::IngestReport {
            files_ingested: 1,
            nodes_written: 2,
            edges_written: 1,
            ..Default::default()
        });
        let line = report.human();
        assert!(
            !line.contains("reconcile"),
            "clean sweep stays quiet: {line}"
        );
    }

    /// F3: a destructive working-band sweep is surfaced on the human line —
    /// removals + reopened HEAD + any band-ahead signal (NO SILENT CAP).
    #[test]
    fn dirty_ingest_human_line_surfaces_reconcile_removals() {
        let report = Report::Ingest(hylla_ingest::IngestReport {
            files_ingested: 1,
            reconcile: hylla_storage::ReconcileReport {
                working_rows_removed: 3,
                committed_rows_reopened: 1,
                bands_ahead: vec![5],
            },
            ..Default::default()
        });
        let line = report.human();
        assert!(
            line.contains("reconcile: 3 working row(s) removed, 1 committed HEAD reopened"),
            "reconcile removals surfaced: {line}"
        );
        assert!(
            line.contains("band(s) ahead of head [5]"),
            "band-ahead surfaced: {line}"
        );
    }
}
