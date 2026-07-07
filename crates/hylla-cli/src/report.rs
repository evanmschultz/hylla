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
}
