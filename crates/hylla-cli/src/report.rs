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
use crate::cmd::ingest::IngestRunReport;
use crate::cmd::retraction::RetractionReport;
use crate::cmd::trust::TrustReport;

/// One subcommand's typed result, tagged by kind so `--json` output is
/// self-describing without a caller needing to know which subcommand ran.
#[derive(Debug, Serialize)]
#[serde(tag = "kind")]
pub enum Report {
    /// `hylla ingest`'s result — the real, non-zero counts an ingest run
    /// produced, plus any reported-not-fatal `--doi` bind failure (DL-46).
    Ingest(IngestRunReport),
    /// `hylla debrief`'s result.
    Debrief(DebriefReport),
    /// `hylla config show`'s result.
    Config(ConfigReport),
    /// `hylla data migrate`'s result — source→target paths + copied counts.
    Migrate(MigrateReport),
    /// `hylla trust {list,add,revoke}`'s result.
    Trust(TrustReport),
    /// `hylla ingest retractions`' result — real veracity-reconcile counts plus
    /// resolved conflicts + unmatched DOIs surfaced verbatim.
    Retraction(RetractionReport),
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

    /// The process exit status this report implies. `FAILURE` when the run
    /// carried a reported-not-fatal error — today only a committed ingest whose
    /// post-commit `--doi` bind failed (DL-46): the report still PRINTS (the
    /// committed counts stay visible), but the operator's exit code is non-zero
    /// so a scripting harness detects the bind failure. Every other report is
    /// `SUCCESS`.
    pub fn exit_code(&self) -> std::process::ExitCode {
        match self {
            Report::Ingest(r) if r.doi_bind_error.is_some() => std::process::ExitCode::FAILURE,
            _ => std::process::ExitCode::SUCCESS,
        }
    }

    fn human(&self) -> String {
        match self {
            Report::Ingest(r) => {
                let mut line = format!(
                    "ingested {} file(s) ({} skipped): {} node(s), {} edge(s), {} blob(s), {} version window(s) closed",
                    r.ingest.files_ingested,
                    r.ingest.files_skipped,
                    r.ingest.nodes_written,
                    r.ingest.edges_written,
                    r.ingest.blobs_stored,
                    r.ingest.windows_closed
                );
                // Surface the V7 pre-ingest sweep whenever it cleaned anything —
                // a destructive removal of crashed/abandoned GDD edit residue is
                // never silent (SPEC §1.1.22 NO SILENT CAPS). Steady-state clean
                // sweeps stay quiet so the common line is uncluttered.
                if !r.ingest.reconcile.is_clean() {
                    line.push_str(&format!(
                        "; reconcile: {} working row(s) removed, {} committed HEAD reopened",
                        r.ingest.reconcile.working_rows_removed,
                        r.ingest.reconcile.committed_rows_reopened
                    ));
                    if !r.ingest.reconcile.bands_ahead.is_empty() {
                        line.push_str(&format!(
                            ", band(s) ahead of head {:?}",
                            r.ingest.reconcile.bands_ahead
                        ));
                    }
                }
                // Surface a reported-not-fatal `--doi` bind failure on the human
                // line too (DL-46 / NO SILENT CAPS): the ingest committed, but
                // the operator must see the DOI was NOT bound.
                if let Some(err) = &r.doi_bind_error {
                    line.push_str(&format!("; WARNING: --doi bind failed: {err}"));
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
            Report::Trust(r) => match r {
                TrustReport::List { entries, truncated } => format!(
                    "{} trust decision(s) (truncated={truncated})",
                    entries.len()
                ),
                TrustReport::Added {
                    path,
                    path_kind,
                    decision,
                } => format!("recorded {decision} {path_kind} for {path}"),
                TrustReport::Revoked { path, removed } => {
                    format!(
                        "revoke {path}: {}",
                        if *removed {
                            "removed"
                        } else {
                            "no such decision"
                        }
                    )
                }
            },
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
            Report::Retraction(r) => {
                let mut line = format!(
                    "retractions: parsed {} event(s) from {:?}; matched {}, {} veracity write(s), \
                     {} window(s) closed, {} fact(s); {} unmatched, {} conflict(s)",
                    r.events_parsed,
                    r.sources,
                    r.events_matched,
                    r.veracity_writes,
                    r.windows_closed,
                    r.facts_recorded,
                    r.unmatched.len(),
                    r.conflicts.len(),
                );
                // Surface conflicts + unmatched DOIs verbatim (NO SILENT CAPS,
                // SPEC §1.1.22): a scripting operator on the human line still
                // sees WHICH DOIs disagreed / had no binding, not just a count.
                if !r.conflicts.is_empty() {
                    for c in &r.conflicts {
                        line.push_str(&format!(
                            "\n  conflict {}: {:?} -> winner {} ({})",
                            c.doi, c.kinds, c.winner, c.winner_source
                        ));
                    }
                }
                if !r.unmatched.is_empty() {
                    line.push_str(&format!("\n  unmatched: {:?}", r.unmatched));
                }
                line
            }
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

    fn trust_added_report() -> Report {
        Report::Trust(TrustReport::Added {
            path: "/w/proj".to_string(),
            path_kind: "repo",
            decision: "trusted",
        })
    }

    /// F1: `hylla trust add --json` must emit exactly ONE `kind` key — the
    /// [`Report`] envelope tag. The inner path-kind is `path_kind`, so the
    /// flattened object can never carry a DUPLICATE `"kind"`. `serde_json::Value`
    /// silently collapses dup keys (last wins), so this counts the raw string.
    #[test]
    fn trust_added_json_has_a_single_kind_key() {
        let json = serde_json::to_string_pretty(&trust_added_report()).unwrap();
        let kind_keys = json.matches("\"kind\"").count();
        assert_eq!(
            kind_keys, 1,
            "exactly one `kind` (the envelope tag): {json}"
        );
        // The envelope tag is the Trust discriminant, and the path-kind survives
        // under its non-colliding name.
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["kind"], "Trust");
        assert_eq!(v["path_kind"], "repo");
        assert_eq!(v["decision"], "trusted");
    }

    /// Snapshot of `hylla trust add --json` (like Config/Migrate) — a field
    /// rename or a reintroduced `kind` collision shows as a reviewable diff.
    #[test]
    fn trust_added_report_json_shape_snapshot() {
        let json = serde_json::to_string_pretty(&trust_added_report()).unwrap();
        insta::assert_snapshot!(json);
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

    /// F2 (DL-46): `Report::Retraction.human()` surfaces the conflict DOIs and
    /// the unmatched DOIs VERBATIM (NO SILENT CAPS, SPEC §1.1.22) — a human-line
    /// operator sees WHICH DOIs disagreed / had no binding, not just counts.
    #[test]
    fn retraction_human_surfaces_conflict_and_unmatched_dois_verbatim() {
        use crate::cmd::retraction::{RetractionConflictReport, RetractionReport};

        let report = Report::Retraction(RetractionReport {
            events_parsed: 3,
            sources: vec!["retraction-watch-csv:/dumps/rw.csv".to_string()],
            events_matched: 2,
            notices_minted: 1,
            edges_minted: 1,
            veracity_writes: 1,
            windows_closed: 1,
            facts_recorded: 2,
            scopes_applied: 1,
            unmatched: vec!["10.9999/unbound.z".to_string()],
            conflicts: vec![RetractionConflictReport {
                doi: "10.1234/synthetic.a".to_string(),
                kinds: vec!["retracted".to_string(), "concern".to_string()],
                winner: "retracted".to_string(),
                winner_source: "retraction-watch".to_string(),
            }],
        });
        let line = report.human();
        // The conflicting DOI + its resolution appear verbatim, not a count.
        assert!(
            line.contains("conflict 10.1234/synthetic.a")
                && line.contains("winner retracted (retraction-watch)"),
            "conflict DOI surfaced verbatim: {line}"
        );
        // The unmatched DOI appears verbatim, never dropped to a bare number.
        assert!(
            line.contains("unmatched:") && line.contains("10.9999/unbound.z"),
            "unmatched DOI surfaced verbatim: {line}"
        );
    }

    /// F3: a steady-state clean sweep keeps the ingest line uncluttered — no
    /// reconcile clause when nothing was removed.
    #[test]
    fn clean_ingest_human_line_omits_the_reconcile_clause() {
        let report = Report::Ingest(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                nodes_written: 2,
                edges_written: 1,
                ..Default::default()
            },
            doi_bind_error: None,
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
        let report = Report::Ingest(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                reconcile: hylla_storage::ReconcileReport {
                    working_rows_removed: 3,
                    committed_rows_reopened: 1,
                    bands_ahead: vec![5],
                },
                ..Default::default()
            },
            doi_bind_error: None,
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
