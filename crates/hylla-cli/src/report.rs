//! The typed `Report` seam: every non-`serve` subcommand produces one of
//! these, and this is the ONE place that decides how it prints — either a
//! human-readable line (default) or machine-readable JSON (`--json`, the
//! CLI convention every Hylla subcommand shares).
//!
//! `serve` deliberately never produces a `Report` — see `cmd::run`'s doc for
//! why (stdout protocol purity: only the MCP JSON-RPC stream may touch
//! stdout while serving).

use std::io::Write as _;

use hylla_workflow::RunStatus;
use serde::Serialize;

use crate::cmd::board::BoardReport;
use crate::cmd::config::ConfigReport;
use crate::cmd::ingest::IngestRunReport;
use crate::cmd::launch::LaunchReport;
use crate::cmd::lsp::LspReport;
use crate::cmd::retraction::RetractionReport;
use crate::cmd::routes::RoutesReport;
use crate::cmd::search::SearchCliReport;
use crate::cmd::settings::SettingsReport;
use crate::cmd::skill::SkillReport;
use crate::cmd::terminal::TerminalReport;
use crate::cmd::trust::TrustReport;
use crate::cmd::workflow::WorkflowRunReport;

/// One subcommand's typed result, tagged by kind so `--json` output is
/// self-describing without a caller needing to know which subcommand ran.
#[derive(Debug, Serialize)]
#[serde(tag = "kind")]
pub enum Report {
    /// `hylla ingest`'s result — the real, non-zero counts an ingest run
    /// produced, plus any reported-not-fatal `--doi` bind failure.
    /// Boxed: it outweighs every other variant several times over.
    Ingest(Box<IngestRunReport>),
    /// `hylla skill`'s result.
    Skill(SkillReport),
    /// `hylla config show`'s result.
    Config(ConfigReport),
    /// `hylla trust {list,add,revoke}`'s result.
    Trust(TrustReport),
    /// `hylla lsp {list,add,remove}`'s result.
    Lsp(LspReport),
    /// `hylla routes {set,list}`'s result.
    Routes(RoutesReport),
    /// `hylla settings {set,get,list,reset}`'s result.
    Settings(SettingsReport),
    /// `hylla search`'s result — ranked hits plus the drain/truncation state.
    Search(SearchCliReport),
    /// `hylla terminal {list,close}`'s result.
    Terminal(TerminalReport),
    /// `hylla ingest retractions`' result — real veracity-reconcile counts plus
    /// resolved conflicts + unmatched DOIs surfaced verbatim.
    Retraction(RetractionReport),
    /// `hylla workflow run`'s result — the declaration it resolved plus the run
    /// it drove. Field contract and secret discipline live on
    /// [`WorkflowRunReport`].
    Workflow(WorkflowRunReport),
    /// `hylla board`'s result: what the change left in place.
    Board(BoardReport),
    /// `hylla launch`'s result: a preview, a program that ended, or a stop.
    Launch(LaunchReport),
}

/// How many hits the HUMAN search line lists before it says it is previewing.
/// One screen, so the operator reads a result instead of scrolling past one.
const SEARCH_PREVIEW: usize = 10;

impl Report {
    /// Prints this report to stdout: pretty JSON when `json` is set,
    /// otherwise a short human-readable summary line. A launch's end or stop is
    /// the exception: its words go on stderr, beside the program's own output.
    pub fn print(&self, json: bool) {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(self).expect("Report always serializes")
            );
        } else if let Report::Launch(r) = self
            && r.on_stderr()
        {
            // WHY ignored: the program has already run; a closed stderr changes nothing.
            let _ = writeln!(std::io::stderr(), "{}", r.human());
        } else {
            println!("{}", self.human());
        }
    }

    /// The process exit status this report implies. `FAILURE` when the run
    /// carried a reported-not-fatal error — today only a committed ingest whose
    /// post-commit `--doi` bind failed: the report still PRINTS (the
    /// committed counts stay visible), but the operator's exit code is non-zero
    /// so a scripting harness detects the bind failure — and a workflow run
    /// whose disposition is `failed`, whose printed report carries the reason.
    /// Every other report is `SUCCESS`.
    pub fn exit_code(&self) -> std::process::ExitCode {
        match self {
            Report::Ingest(r) if r.doi_bind_error.is_some() => std::process::ExitCode::FAILURE,
            Report::Workflow(r) if r.status == RunStatus::Failed => std::process::ExitCode::FAILURE,
            Report::Launch(r) => std::process::ExitCode::from(r.exit_status()),
            _ => std::process::ExitCode::SUCCESS,
        }
    }

    /// The text [`Self::print`] writes when `--json` is not given.
    pub(crate) fn human(&self) -> String {
        match self {
            Report::Ingest(r) => {
                let mut line = format!(
                    "ingested {} file(s): {} node(s), {} edge(s), {} blob(s), {} version window(s) closed",
                    r.ingest.files_ingested,
                    r.ingest.nodes_written,
                    r.ingest.edges_written,
                    r.ingest.blobs_stored,
                    r.ingest.windows_closed
                );
                // Surface the V7 pre-ingest sweep whenever it cleaned anything —
                // a destructive removal of crashed/abandoned GDD edit residue is
                // never silent (NO SILENT CAPS). Steady-state clean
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
                    // W11-5c ruling 4: the reopen guard's REFUSED-to-reopen
                    // anomalies (conflicting later committed truth)
                    // must be visible on the human line too, not only in --json — a
                    // silently-not-reopened committed node is a fail-loud signal the
                    // operator must see (NO SILENT CAPS). Same
                    // conditional-append shape as the bands-ahead precedent above.
                    if !r.ingest.reconcile.reopen_anomalies.is_empty() {
                        line.push_str(&format!(
                            ", reopen anomal(ies) (conflicting later truth) {:?}",
                            r.ingest.reconcile.reopen_anomalies
                        ));
                    }
                }
                // Surface a reported-not-fatal `--doi` bind failure on the human
                // line too (NO SILENT CAPS): the ingest committed, but
                // the operator must see the DOI was NOT bound.
                if let Some(err) = &r.doi_bind_error {
                    line.push_str(&format!("; WARNING: --doi bind failed: {err}"));
                }
                // A missing cross-file edge is invisible in the graph, so the
                // operator is told here which languages carry none. Quiet when
                // every walked code language had a server.
                if !r.ingest.unserved_languages.is_empty() {
                    let missing: Vec<String> = r
                        .ingest
                        .unserved_languages
                        .iter()
                        .map(|u| format!("{} ({} file(s))", u.language, u.files))
                        .collect();
                    line.push_str(&format!(
                        "; no language server, so NO cross-file edges for: {}",
                        missing.join(", ")
                    ));
                }
                // Zero `implements` edges reads as "nothing implements
                // anything" unless the operator is told nobody asked.
                if !r.ingest.implements_gaps.is_empty() {
                    let unasked: Vec<String> = r
                        .ingest
                        .implements_gaps
                        .iter()
                        .map(|g| {
                            let why = match g.reason {
                                hylla_ingest::ImplementsGapReason::ServerCannotAnswer => {
                                    "server cannot answer"
                                }
                                hylla_ingest::ImplementsGapReason::NothingDeclaredImplementable => {
                                    "no type declared implementable"
                                }
                            };
                            format!("{} ({why})", g.language)
                        })
                        .collect();
                    line.push_str(&format!(
                        "; NO implements edges asked for: {}",
                        unasked.join(", ")
                    ));
                }
                // A body-less declaration with no edge to its body is summarised
                // from nothing, and so is every container above it.
                if !r.ingest.declared_body_gaps.is_empty() {
                    let unlinked: Vec<String> = r
                        .ingest
                        .declared_body_gaps
                        .iter()
                        .map(|g| {
                            let why = match g.reason {
                                hylla_ingest::DeclaredBodyGapReason::ServerPlacedNowhere => {
                                    "server placed it nowhere"
                                }
                                hylla_ingest::DeclaredBodyGapReason::NameAbsentFromSpan => {
                                    "name not in its span"
                                }
                            };
                            format!("{} ({why})", g.node_id)
                        })
                        .collect();
                    line.push_str(&format!(
                        "; WARNING: NO body found for declaration(s), summaries above them are \
                         ungrounded: {}",
                        unlinked.join(", ")
                    ));
                }
                // No edge from these is no evidence they call nothing.
                if !r.ingest.call_hierarchy_gaps.is_empty() {
                    let gaps = &r.ingest.call_hierarchy_gaps;
                    let mut files = std::collections::BTreeMap::new();
                    for gap in gaps {
                        let (path, reason) = gap.location_and_reason();
                        let (count, reasons) = files
                            .entry(path)
                            .or_insert_with(|| (0usize, std::collections::BTreeSet::new()));
                        *count += 1;
                        reasons.insert(reason);
                    }
                    let more = files.len().saturating_sub(10);
                    line.push_str(&format!("; WARNING: {} call hierarchy gap(s)", gaps.len()));
                    for (path, (count, reasons)) in files.into_iter().take(10) {
                        let why = reasons.into_iter().collect::<Vec<_>>().join("; ");
                        line.push_str(&format!("; {path}: {count} ({why})"));
                    }
                    if more > 0 {
                        line.push_str(&format!(" and {more} more files"));
                    }
                    line.push_str(
                        " (see --json for all declarations; ingest of a new commit asks again)",
                    );
                }
                if !r.ingest.unresolved_imports.is_empty() {
                    use std::collections::{BTreeMap, BTreeSet};
                    let imports = &r.ingest.unresolved_imports;
                    let mut files = BTreeMap::new();
                    for gap in imports {
                        let (count, reasons) = files
                            .entry(&gap.path)
                            .or_insert_with(|| (0usize, BTreeSet::new()));
                        *count += 1;
                        reasons.insert(gap.reason.as_deref().unwrap_or("no target found"));
                    }
                    let remaining = files.len().saturating_sub(10);
                    let shown: Vec<_> = files
                        .into_iter()
                        .take(10)
                        .map(|(path, (count, reasons))| {
                            let why = reasons.into_iter().collect::<Vec<_>>().join("; ");
                            format!("{path}: {count} ({why})")
                        })
                        .collect();
                    line.push_str(&format!(
                        "; WARNING: {} incomplete import(s): {}",
                        imports.len(),
                        shown.join(", ")
                    ));
                    if remaining > 0 {
                        line.push_str(&format!(" and {remaining} more files"));
                    }
                    line.push_str(" (see --json for all uses)");
                }
                // A re-export with no edge is summarised without what it exposes.
                if !r.ingest.re_export_gaps.is_empty() {
                    let unlinked: Vec<String> = r
                        .ingest
                        .re_export_gaps
                        .iter()
                        .map(|g| {
                            let why = match g.reason {
                                hylla_ingest::ReExportGapReason::ServerPlacedNowhere => {
                                    "server placed it nowhere"
                                }
                                hylla_ingest::ReExportGapReason::NoNameToPlace => {
                                    "no name to place"
                                }
                                hylla_ingest::ReExportGapReason::ReExportsItself => {
                                    "re-exports itself"
                                }
                            };
                            match &g.name {
                                Some(name) => format!("{}:{} `{name}` ({why})", g.path, g.line),
                                None => format!("{}:{} ({why})", g.path, g.line),
                            }
                        })
                        .collect();
                    line.push_str(&format!(
                        "; WARNING: re-export(s) not linked to what they expose: {}",
                        unlinked.join(", ")
                    ));
                }
                if let Some(skips) = skip_list_line(&r.ingest.skip_list) {
                    line.push_str(&skips);
                }
                // A unit that became several nodes no longer answers to the id
                // it had: the operator declared a size and must see what it did
                // (NO SILENT CAPS).
                if !r.ingest.content_splits.is_empty() {
                    let pieces: usize = r
                        .ingest
                        .content_splits
                        .units
                        .iter()
                        .map(|u| u.pieces.len())
                        .sum();
                    line.push_str(&format!(
                        "; {} unit(s) over the declared {} char(s) split into {} piece(s)",
                        r.ingest.content_splits.units.len(),
                        r.ingest.content_splits.limit_chars.unwrap_or_default(),
                        pieces
                    ));
                }
                if r.ingest.carried_summary_vectors > 0 {
                    line.push_str(&format!(
                        "; {} carried summary(ies) re-embedded",
                        r.ingest.carried_summary_vectors
                    ));
                }
                line.push_str(&format!(
                    "\nstored under artifact `{}`, branch `{}`",
                    r.artifact.artifact_id, r.artifact.branch
                ));
                match &r.ingest.request_trace_path {
                    Some(path) => line.push_str(&format!("\nLSP request trace: {path}")),
                    None => line.push_str("\nLSP request trace disabled: no path declared."),
                }
                if !r.ingest.not_read.is_empty() {
                    line.push('\n');
                    line.push_str(&r.ingest.not_read.to_string());
                }
                // A refused lock keeps its node but gives no dependency graph,
                // and an unresolved request gives no edge: both are invisible
                // in the graph, so each is named here and not only in --json.
                // A lock its package manager does not read either (shadowed)
                // and optional dependencies left unpinned are no fault: they
                // are in --json only.
                let unread: Vec<_> = r
                    .ingest
                    .lockfile_dependencies
                    .iter()
                    .filter_map(|lock| lock.not_read.as_ref().map(|why| (lock, why)))
                    .filter(|(_, why)| !why.shadowed)
                    .collect();
                if !unread.is_empty() {
                    line.push_str(&format!(
                        "\nWARNING: Lock files not read: {}.",
                        unread.len()
                    ));
                    for (lock, why) in unread {
                        line.push_str(&format!(
                            "\n- {} ({} reader): {}",
                            lock.path, why.reader, why.reason
                        ));
                    }
                }
                for lock in &r.ingest.lockfile_dependencies {
                    if lock.graph.edges_unresolved > 0 {
                        line.push_str(&format!(
                            "\n{}: {} unresolved dependency request(s), no edge for each.",
                            lock.path, lock.graph.edges_unresolved
                        ));
                    }
                }
                // On its own line: an edge missing because a server answered
                // while loading is invisible in the graph, so the servers that
                // could have are named with what to do about it.
                if !r.ingest.servers_without_ready_signal.is_empty() {
                    let servers: Vec<String> = r
                        .ingest
                        .servers_without_ready_signal
                        .iter()
                        .map(|s| format!("{} ({})", s.language, s.command))
                        .collect();
                    line.push_str(&format!(
                        "\nWARNING: {} Servers: {}.",
                        hylla_ingest::NO_READY_SIGNAL_WARNING,
                        servers.join(", ")
                    ));
                }
                if let Some(plain) = &r.ingest.plain_text {
                    line.push_str(&format!(
                        "\nWARNING: {}\nPlain-text label: {}; splitter version: {}; size: {} chars.",
                        plain.warning, plain.label, plain.splitter_version, plain.size_chars
                    ));
                    for path in &plain.files {
                        line.push_str(&format!("\n  {path:?}"));
                    }
                }
                // Last, on its own line: the one thing a reader must not miss
                // before searching this graph.
                if let Some(structural) = &r.ingest.structural_only {
                    line.push_str("\nWARNING: ");
                    line.push_str(&structural.warning);
                }
                line
            }
            Report::Skill(r) => format!(
                "skill visited {} node(s) (truncated={}); {} suggestion(s), {} unknown(s)",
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
                TrustReport::List { entries, truncated } => {
                    // sol r4 finding 2: render the BINDING state per row (artifact,
                    // reserve_refs, bound_durable) so a stale/mis-bound trust row is
                    // diagnosable from `hylla trust list` alone (the repair-op
                    // contract) — not only under `--json`.
                    let mut out = format!(
                        "{} trust decision(s) (truncated={truncated})",
                        entries.len()
                    );
                    for e in entries {
                        let artifact = e.artifact_id.as_deref().unwrap_or("<unbound>");
                        out.push_str(&format!(
                            "\n  {} [{}] {} artifact={} reserve_refs={} durable={}",
                            e.path,
                            e.path_kind,
                            e.decision,
                            artifact,
                            e.reserve_refs,
                            e.bound_durable,
                        ));
                    }
                    out
                }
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
                TrustReport::Repaired { reaped } => {
                    format!("repaired {reaped} crash-stale trust reserve(s)")
                }
            },
            Report::Lsp(r) => match r {
                LspReport::List { entries, truncated } => {
                    let mut out =
                        format!("{} lsp server(s) (truncated={truncated})", entries.len());
                    for e in entries {
                        out.push_str(&format!(
                            "\n  {} -> {} args={:?} root_markers={:?}",
                            e.language, e.command, e.args, e.root_markers
                        ));
                    }
                    out
                }
                LspReport::Registered(e) => format!(
                    "registered {} -> {} args={:?} root_markers={:?}",
                    e.language, e.command, e.args, e.root_markers
                ),
                LspReport::Removed { language, removed } => format!(
                    "remove {language}: {}",
                    if *removed {
                        "removed"
                    } else {
                        "no such registration"
                    }
                ),
                LspReport::Reset(e) => format!(
                    "reset {} to the shipped default -> {} args={:?} root_markers={:?}",
                    e.language, e.command, e.args, e.root_markers
                ),
            },
            Report::Settings(r) => r.human(),
            Report::Board(r) => r.line.clone(),
            Report::Terminal(r) => r.human(),
            Report::Launch(r) => r.human(),
            Report::Routes(r) => match r {
                RoutesReport::List { entries, truncated } => {
                    let mut out =
                        format!("{} agent route(s) (truncated={truncated})", entries.len());
                    for e in entries {
                        out.push_str(&format!(
                            "\n  {} -> profile={} model={} kind={} cmd={} args={:?}",
                            e.agent_type,
                            e.profile_name.as_deref().unwrap_or("none"),
                            e.model,
                            e.kind,
                            e.upstream_command,
                            e.upstream_args
                        ));
                    }
                    out
                }
                RoutesReport::Declared(e) => format!(
                    "declared route {} -> profile={} model={} kind={} cmd={} args={:?}",
                    e.agent_type,
                    e.profile_name.as_deref().unwrap_or("none"),
                    e.model,
                    e.kind,
                    e.upstream_command,
                    e.upstream_args
                ),
            },
            // The pin reads `open` when none was given, because "which snapshot
            // answered this?" is the first question a temporal result raises and
            // the absence of a flag is itself the answer.
            //
            // The human line PREVIEWS and SAYS it previews. A drained read over a
            // real corpus is thousands of rows, and a terminal wall is unreadable
            // — but a cap nobody announced is the thing the no-silent-caps rule
            // forbids, so the count and the way to see the rest are on the first
            // line. `--json` carries every hit regardless.
            Report::Search(r) => {
                let pin = match r.snapshot {
                    Some(s) => s.to_string(),
                    None => "open".to_string(),
                };
                let shown = r.hits.len().min(SEARCH_PREVIEW);
                let mut out = format!(
                    "{} hit(s), {} drained (truncated={}, snapshot={pin})",
                    r.hits.len(),
                    r.total_drained,
                    r.truncated
                );
                if let Some(limited) = &r.limited {
                    out.push_str(&format!("\nlimited: {}", limited.message));
                }
                if shown < r.hits.len() {
                    out.push_str(&format!(
                        "\nshowing top {shown}. --limit N for more, --json for all."
                    ));
                }
                for hit in r.hits.iter().take(shown) {
                    // An exploration pick is served because the ranker is
                    // exploring; unmarked, the score printed beside it reads as
                    // the reason it is here. A mixed hit names the halves that
                    // found it.
                    let mut why = match hit.explored {
                        Some(true) => "  (explored)".to_owned(),
                        _ => String::new(),
                    };
                    if !hit.reasons.is_empty() {
                        let via: Vec<&str> = hit
                            .reasons
                            .iter()
                            .map(|reason| match reason.via {
                                hylla_search::MatchVia::Keyword => "keyword",
                                hylla_search::MatchVia::Vector => "vector",
                            })
                            .collect();
                        why.push_str(&format!("  (via {})", via.join("+")));
                    }
                    out.push_str(&format!(
                        "\n  {:.3}  {}  {}  {}{why}",
                        hit.score, hit.kind, hit.name, hit.id
                    ));
                }
                out
            }
            Report::Retraction(r) => {
                // L4: counts for ALL outcome vectors ALWAYS appear (a `0` is a
                // truthful "none", never an omission), then every non-empty
                // vector's DOIs are echoed VERBATIM below (NO SILENT CAPS)
                // — a scripting operator sees WHICH DOIs, not just a
                // number. `cas_retries` + the split window counts are surfaced
                // so a contended/time-travel run is auditable from the line.
                let mut line = format!(
                    "retractions: parsed {} event(s) from {:?}; matched {}, {} veracity write(s), \
                     {} structural + {} veracity window(s) closed, {} fact(s); {} unmatched, \
                     {} out-of-scope, {} idempotent, {} forward-blocked, \
                     {} working-band-blocked, {} working-band-refused, \
                     {} notice-collision(s), {} retry-exhausted, \
                     {} cas-retr(y/ies), {} conflict(s)",
                    r.events_parsed,
                    r.sources,
                    r.events_matched,
                    r.veracity_writes,
                    r.structural_windows_closed,
                    r.veracity_windows_closed,
                    r.facts_recorded,
                    r.unmatched.len(),
                    r.skipped_out_of_scope.len(),
                    r.skipped_idempotent.len(),
                    r.forward_blocked.len(),
                    r.working_band_blocked.len(),
                    r.working_band_refused.len(),
                    r.notice_collisions.len(),
                    r.retry_exhausted.len(),
                    r.cas_retries,
                    r.conflicts.len(),
                );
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
                if !r.skipped_out_of_scope.is_empty() {
                    line.push_str(&format!("\n  out-of-scope: {:?}", r.skipped_out_of_scope));
                }
                if !r.skipped_idempotent.is_empty() {
                    line.push_str(&format!(
                        "\n  idempotent (already at target): {:?}",
                        r.skipped_idempotent
                    ));
                }
                for f in &r.forward_blocked {
                    line.push_str(&format!(
                        "\n  forward-blocked {}: {} HEAD@{} >= target@{}",
                        f.doi, f.node_id, f.head_snapshot, f.target_snapshot
                    ));
                }
                for w in &r.working_band_blocked {
                    line.push_str(&format!(
                        "\n  working-band-blocked {}: {} HEAD@{} (uncommitted GDD row)",
                        w.doi, w.node_id, w.head_snapshot
                    ));
                }
                // The adapter's detail is echoed WHOLE: its `To proceed:` tail is
                // the only step the operator can take, and a re-run cannot clear
                // the refusal, so a count here would strand the DOI (NO SILENT
                // CAPS). Safe to echo — the detail is built from compiled literals,
                // a node id and an i64 (see `RetractionWorkingBandRefusalReport`).
                for w in &r.working_band_refused {
                    line.push_str(&format!(
                        "\n  working-band-refused {}: {} — {}",
                        w.doi, w.node_id, w.detail
                    ));
                }
                for c in &r.notice_collisions {
                    line.push_str(&format!(
                        "\n  notice-collision {}: {} is a {} (not overwritten)",
                        c.doi, c.node_id, c.found_kind
                    ));
                }
                for e in &r.retry_exhausted {
                    line.push_str(&format!(
                        "\n  retry-exhausted {}: {} after {} attempt(s)",
                        e.doi, e.node_id, e.attempts
                    ));
                }
                line
            }
            Report::Workflow(r) => {
                // Matched EXHAUSTIVELY with no wildcard: a disposition added
                // upstream must fail to compile here rather than render as
                // whichever arm a catch-all happened to pick.
                let status = match r.status {
                    RunStatus::Completed => "completed",
                    RunStatus::Failed => "failed",
                    RunStatus::Cancelled => "cancelled",
                    RunStatus::Suspended => "suspended",
                };
                let mut line = format!(
                    "ran declared workflow {} ({}), definition schema v{}, as run {}: {status}",
                    r.workflow_id, r.name, r.schema_version, r.run_id,
                );
                if let Some(gate) = &r.suspended {
                    line.push_str(&format!(
                        "; waiting at gate {} for {} until {} ms",
                        gate.step_key, gate.recipient, gate.deadline_ms
                    ));
                }
                // A disposition whose reason is invisible is a silent cap: the
                // failure detail reaches the human line, not only `--json`.
                if let Some(err) = &r.error {
                    line.push_str(&format!("; {err}"));
                }
                line
            }
        }
    }
}

/// The human line's skip-list clause: which lists a settings row changed.
/// The files the list dropped are named once, under "On the skip list" in the
/// not-read block. `None` when every list is the shipped one.
fn skip_list_line(report: &hylla_ingest::skiplist::SkipListReport) -> Option<String> {
    let default = hylla_config::Provenance::Default.to_string();
    let changed: Vec<String> = report
        .declared
        .iter()
        .flat_map(|list| {
            [
                ("filenames", &list.filenames),
                ("dirs", &list.dirs),
                ("extensions", &list.extensions),
            ]
        })
        .filter(|(_, list)| list.provenance != default)
        .map(|(name, list)| format!("{name} from {}", list.provenance))
        .collect();
    (!changed.is_empty()).then(|| format!("; skip list changed: {}", changed.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ingest_report(r: IngestRunReport) -> Report {
        Report::Ingest(Box::new(r))
    }

    fn stored_under() -> hylla_model::ArtifactRef {
        hylla_model::ArtifactRef::new("github.com/a/b", "main").unwrap()
    }

    #[test]
    fn the_human_line_names_a_changed_list_only() {
        use hylla_ingest::skiplist::{SkipList, SkipListReport};
        assert_eq!(skip_list_line(&SkipListReport::default()), None);
        let shipped = SkipListReport {
            declared: Some(Box::new(SkipList::shipped())),
        };
        assert_eq!(skip_list_line(&shipped), None);

        let mut declared = SkipList::shipped();
        declared.dirs.provenance = "settings:ingest.skip".to_owned();
        let report = SkipListReport {
            declared: Some(Box::new(declared)),
        };
        assert_eq!(
            skip_list_line(&report).unwrap(),
            "; skip list changed: dirs from settings:ingest.skip"
        );
    }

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

    /// Snapshot of `hylla trust add --json` (like Config) — a field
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

    /// `hylla workflow run --json`: the resolved identity PLUS what the run did,
    /// one `kind` envelope tag, and NO `capability`/`definition` key — a leak of
    /// either would show as a failing assertion, not a silent field addition.
    ///
    /// The `run_id` is the JOIN KEY an operator reads the settings event log
    /// with, so a report that dropped it would leave the durable rows
    /// unreachable even though they exist.
    #[test]
    fn workflow_report_json_carries_the_run_identity_and_disposition() {
        let report = Report::Workflow(crate::cmd::workflow::WorkflowRunReport {
            workflow_id: "wf1".to_string(),
            name: "nightly review".to_string(),
            schema_version: 1,
            run_id: "wf1".to_string(),
            status: RunStatus::Completed,
            error: None,
            suspended: None,
        });
        let json = serde_json::to_string_pretty(&report).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["kind"], "Workflow");
        assert_eq!(v["workflow_id"], "wf1");
        assert_eq!(v["name"], "nightly review");
        assert_eq!(v["schema_version"], 1);
        assert_eq!(v["run_id"], "wf1");
        assert_eq!(v["status"], "completed");
        assert_eq!(
            v.as_object().unwrap().len(),
            8,
            "identity + run + tag only, no extra fields: {json}"
        );
        assert_eq!(
            report.human(),
            "ran declared workflow wf1 (nightly review), definition schema v1, as run wf1: completed"
        );
    }

    /// A FAILED disposition carries its reason onto both surfaces. A run that
    /// failed for an invisible reason is a silent cap; the human line is the
    /// surface that would otherwise drop it.
    #[test]
    fn workflow_report_failure_detail_reaches_json_and_the_human_line() {
        let report = Report::Workflow(crate::cmd::workflow::WorkflowRunReport {
            workflow_id: "wf1".to_string(),
            name: "nightly review".to_string(),
            schema_version: 1,
            run_id: "wf1".to_string(),
            status: RunStatus::Failed,
            error: Some("step a failed: no route for enrichment".to_string()),
            suspended: None,
        });
        let v: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&report).unwrap()).unwrap();
        assert_eq!(v["status"], "failed");
        assert_eq!(v["error"], "step a failed: no route for enrichment");
        let line = report.human();
        assert!(line.contains(": failed;"), "{line}");
        assert!(
            line.contains("no route for enrichment"),
            "the reason is on the human line: {line}"
        );
        assert_eq!(
            format!("{:?}", report.exit_code()),
            format!("{:?}", std::process::ExitCode::FAILURE),
            "a failed run exits non-zero"
        );
    }

    /// Only a failed disposition changes the exit status.
    #[test]
    fn a_workflow_report_exits_non_zero_only_when_failed() {
        for (status, failure) in [
            (RunStatus::Completed, false),
            (RunStatus::Suspended, false),
            (RunStatus::Cancelled, false),
            (RunStatus::Failed, true),
        ] {
            let report = Report::Workflow(crate::cmd::workflow::WorkflowRunReport {
                workflow_id: "wf1".to_string(),
                name: "n".to_string(),
                schema_version: 1,
                run_id: "wf1".to_string(),
                status,
                error: None,
                suspended: None,
            });
            let expected = if failure {
                std::process::ExitCode::FAILURE
            } else {
                std::process::ExitCode::SUCCESS
            };
            assert_eq!(
                format!("{:?}", report.exit_code()),
                format!("{expected:?}"),
                "{status:?}"
            );
        }
    }

    /// THE PREVIEW CAP IS ANNOUNCED, NEVER SILENT. The human search line lists
    /// [`SEARCH_PREVIEW`] hits out of a larger set; a cap nobody stated would be
    /// exactly the silent cap Hylla forbids, so the line must SAY it is previewing,
    /// name how many it showed, and name the way to the rest. The control below
    /// shows a set that fits printing no notice at all — so the notice tracks a
    /// cut that happened rather than the cap's existence.
    #[test]
    fn the_search_preview_cap_is_reported_on_the_human_line() {
        use crate::cmd::search::{SearchCliReport, SearchHitEntry};

        let hits = |n: usize| {
            (0..n)
                .map(|i| SearchHitEntry {
                    id: format!("id{i}"),
                    kind: "code.Function".to_string(),
                    name: format!("hit{i}"),
                    language: None,
                    score: 1.0,
                    explored: None,
                    reasons: Vec::new(),
                })
                .collect::<Vec<_>>()
        };
        let report = |n: usize| {
            Report::Search(SearchCliReport {
                hits: hits(n),
                total_drained: n,
                truncated: false,
                snapshot: None,
                limited: None,
            })
        };

        let capped = report(SEARCH_PREVIEW + 1).human();
        assert_eq!(
            capped.lines().filter(|l| l.starts_with("  ")).count(),
            SEARCH_PREVIEW,
            "the cap is real: {capped}"
        );
        assert!(
            capped.contains(&format!("showing top {SEARCH_PREVIEW}")),
            "a preview that dropped hits MUST say how many it showed: {capped}"
        );
        assert!(
            capped.contains("--json"),
            "and MUST name the way to the rest: {capped}"
        );

        // Control: nothing was dropped, so there is no truncation to announce.
        let whole = report(SEARCH_PREVIEW).human();
        assert_eq!(
            whole.lines().filter(|l| l.starts_with("  ")).count(),
            SEARCH_PREVIEW
        );
        assert!(
            !whole.contains("showing top"),
            "the notice tracks the cut, not the cap: {whole}"
        );
    }

    /// An exploration pick is served because the ranker is EXPLORING, not
    /// because it scored. The human line prints a score beside every row, so an
    /// unmarked pick reads as the score that put it there — a row present for a
    /// reason the operator cannot see.
    #[test]
    fn the_human_line_marks_an_exploration_pick_and_leaves_scored_hits_alone() {
        use crate::cmd::search::{SearchCliReport, SearchHitEntry};

        let hit = |name: &str, explored| SearchHitEntry {
            id: format!("id-{name}"),
            kind: "code.Function".to_string(),
            name: name.to_string(),
            language: None,
            score: 1.0,
            explored,
            reasons: Vec::new(),
        };
        let human = Report::Search(SearchCliReport {
            hits: vec![hit("scored", None), hit("lifted", Some(true))],
            total_drained: 12,
            truncated: true,
            snapshot: None,
            limited: None,
        })
        .human();

        let line = |name: &str| {
            human
                .lines()
                .find(|l| l.contains(name))
                .unwrap_or_else(|| panic!("no line for {name}: {human}"))
                .to_string()
        };
        assert!(
            line("lifted").contains("explored"),
            "the lifted row must say why it is here: {human}"
        );
        assert!(
            !line("scored").contains("explored"),
            "and a scored row must not claim it was: {human}"
        );
    }

    /// F2: `Report::Retraction.human()` surfaces the conflict DOIs and
    /// the unmatched DOIs VERBATIM (NO SILENT CAPS) — a human-line
    /// operator sees WHICH DOIs disagreed / had no binding, not just counts.
    #[test]
    fn retraction_human_surfaces_conflict_and_unmatched_dois_verbatim() {
        use crate::cmd::retraction::{
            RetractionConflictReport, RetractionExhaustionReport, RetractionForwardConflictReport,
            RetractionNoticeCollisionReport, RetractionReport, RetractionWorkingBandConflictReport,
        };

        let report = Report::Retraction(RetractionReport {
            events_parsed: 6,
            sources: vec!["retraction-watch-csv:/dumps/rw.csv".to_string()],
            events_matched: 2,
            notices_minted: 1,
            edges_minted: 1,
            veracity_writes: 1,
            structural_windows_closed: 0,
            veracity_windows_closed: 1,
            facts_recorded: 2,
            scopes_applied: 1,
            unmatched: vec!["10.9999/unbound.z".to_string()],
            skipped_out_of_scope: vec!["10.5555/elsewhere.q".to_string()],
            skipped_idempotent: vec!["10.7777/already.done".to_string()],
            forward_blocked: vec![RetractionForwardConflictReport {
                doi: "10.3333/newer.state".to_string(),
                node_id: "n:paper".to_string(),
                head_snapshot: 5_000_000,
                target_snapshot: 3_000_000,
            }],
            working_band_blocked: vec![RetractionWorkingBandConflictReport {
                doi: "10.6666/mid.edit".to_string(),
                node_id: "n:editing".to_string(),
                head_snapshot: 2_000_001,
            }],
            working_band_refused: Vec::new(),
            notice_collisions: vec![RetractionNoticeCollisionReport {
                doi: "10.8888/collide".to_string(),
                node_id: "n:squatter".to_string(),
                found_kind: "file.Source".to_string(),
            }],
            retry_exhausted: vec![RetractionExhaustionReport {
                doi: "10.4444/contended".to_string(),
                node_id: "n:contended".to_string(),
                attempts: 8,
            }],
            cas_retries: 2,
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
        // L4: every one of the five new outcome vectors renders its DOIs
        // verbatim, and cas_retries + the split window counts are on the line.
        assert!(
            line.contains("out-of-scope:") && line.contains("10.5555/elsewhere.q"),
            "out-of-scope DOI verbatim: {line}"
        );
        assert!(
            line.contains("idempotent (already at target):")
                && line.contains("10.7777/already.done"),
            "idempotent DOI verbatim: {line}"
        );
        assert!(
            line.contains("forward-blocked 10.3333/newer.state")
                && line.contains("HEAD@5000000 >= target@3000000"),
            "forward-blocked entry verbatim: {line}"
        );
        assert!(
            line.contains("retry-exhausted 10.4444/contended")
                && line.contains("after 8 attempt(s)"),
            "retry-exhausted entry verbatim: {line}"
        );
        assert!(
            line.contains("working-band-blocked 10.6666/mid.edit") && line.contains("HEAD@2000001"),
            "working-band-blocked entry verbatim: {line}"
        );
        assert!(
            line.contains("notice-collision 10.8888/collide") && line.contains("is a file.Source"),
            "notice-collision entry verbatim: {line}"
        );
        assert!(
            line.contains("2 cas-retr(y/ies)")
                && line.contains("0 structural + 1 veracity window(s) closed"),
            "cas_retries + split windows on the line: {line}"
        );
    }

    /// A working-band refusal reaches the OPERATOR on both surfaces. The adapter's
    /// `To proceed:` remedy is the only actionable output the pipeline produces for
    /// a live-GDD-session refusal, and it survives only if it is carried VERBATIM
    /// across the `from_apply` seam and printed under its own heading — a count, a
    /// truncation, or a dropped mapping leaves the operator with a DOI that appears
    /// in no report entry at all (NO SILENT CAPS).
    #[test]
    fn working_band_refusal_reaches_json_and_the_human_line_with_its_remedy() {
        use hylla_ingest::retraction::apply::{
            RetractionApplyReport, RetractionWorkingBandRefusal,
        };

        // The producer's REAL shape: hylla-storage-sqlite `reject_working_clobber`
        // interpolates a compiled `kind` literal, the stored node id, the i64
        // `snapshot_start`, and `ClobberRemedy::Ingest`'s Display literal.
        let detail = "veracity write on an anchored root would close a LIVE GDD working open row \
                      (version_start 2000001) into the committed band — a committed apply must \
                      not clobber an in-flight edit (advance_working/promote_working own the \
                      working band). To proceed: commit the GDD session, or abandon it, then \
                      re-ingest."
            .to_string();
        let apply = RetractionApplyReport {
            events_matched: 1,
            working_band_refused: vec![RetractionWorkingBandRefusal {
                doi: "10.2222/held.by.session".to_string(),
                node_id: "n:held".to_string(),
                detail: detail.clone(),
            }],
            ..Default::default()
        };

        let report = Report::Retraction(crate::cmd::retraction::RetractionReport::from_apply(
            apply,
            1,
            vec!["retraction-watch-csv:/dumps/rw.csv".to_string()],
        ));

        let json = serde_json::to_string_pretty(&report).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let entry = &v["working_band_refused"][0];
        assert_eq!(entry["doi"], "10.2222/held.by.session", "json: {json}");
        assert_eq!(entry["node_id"], "n:held", "json: {json}");
        assert_eq!(
            entry["detail"].as_str(),
            Some(detail.as_str()),
            "the remedy tail survives the seam untruncated: {json}"
        );

        let line = report.human();
        assert!(
            line.contains("working-band-refused 10.2222/held.by.session"),
            "the refusal has its own heading naming the DOI: {line}"
        );
        assert!(
            line.contains("To proceed: commit the GDD session, or abandon it, then re-ingest"),
            "the operator's remedy sentence is on the line: {line}"
        );
    }

    /// F3: a steady-state clean sweep keeps the ingest line uncluttered — no
    /// reconcile clause when nothing was removed.
    #[test]
    fn clean_ingest_human_line_omits_the_reconcile_clause() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                nodes_written: 2,
                edges_written: 1,
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            !line.contains("reconcile"),
            "clean sweep stays quiet: {line}"
        );
    }

    #[test]
    fn request_trace_status_is_rendered_once() {
        for path in [
            None,
            Some(camino::Utf8PathBuf::from("evidence/requests.jsonl")),
        ] {
            let report = ingest_report(crate::cmd::ingest::IngestRunReport {
                ingest: hylla_ingest::IngestReport {
                    request_trace_path: path.clone(),
                    ..Default::default()
                },
                doi_bind_error: None,
                artifact: stored_under(),
            });
            let human = report.human();
            assert_eq!(human.matches("LSP request trace").count(), 1);
            match path {
                Some(path) => assert!(human.contains(path.as_str()), "{human}"),
                None => assert!(human.contains("disabled: no path declared"), "{human}"),
            }
        }
    }

    /// Every file the walk left out is named on the human output too.
    #[test]
    fn ingest_human_output_names_files_left_out() {
        let mut not_read = hylla_ingest::NotRead::default();
        not_read.push(
            hylla_ingest::NotReadReason::NeverIngested,
            camino::Utf8PathBuf::from(".env"),
        );
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                not_read,
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(!line.contains("skipped"), "no ingest skips a file: {line}");
        assert!(
            line.ends_with(
                "\nNot read: 1 file.\n- Never ingested (may hold secrets): 1 file: `.env`."
            ),
            "{line}"
        );
    }

    /// A refused lock is named with its reader and reason, and a lock with
    /// unresolved requests with their count; a clean lock, a shadowed lock and
    /// optional dependencies left unpinned add no line.
    #[test]
    fn ingest_human_output_names_refused_locks_and_unresolved_counts() {
        let locks: Vec<hylla_ingest::surfaces::lockfile::LockfileDependencyReport> =
            serde_json::from_value(serde_json::json!([
                {
                    "path": "old/pnpm-lock.yaml",
                    "ecosystem": "npm",
                    "graph": {"packages_written": 0, "edges_written": 0,
                              "edges_unresolved": 0, "edges_self_referential": 0},
                    "not_read": {"reader": "Pnpm", "reason": "lockfileVersion 5.4 is not read"}
                },
                {
                    "path": "web/bun.lock",
                    "ecosystem": "npm",
                    "graph": {"packages_written": 9, "edges_written": 7,
                              "edges_unresolved": 3, "edges_self_referential": 0}
                },
                {
                    "path": "Cargo.lock",
                    "ecosystem": "cargo",
                    "graph": {"packages_written": 2, "edges_written": 1,
                              "edges_unresolved": 0, "edges_self_referential": 0,
                              "optional_not_locked": 4}
                },
                {
                    "path": "npm/package-lock.json",
                    "ecosystem": "npm",
                    "graph": {"packages_written": 0, "edges_written": 0,
                              "edges_unresolved": 0, "edges_self_referential": 0},
                    "not_read": {"reader": "Npm", "shadowed": true,
                                 "reason": "npm reads npm-shrinkwrap.json in this folder and ignores this file"}
                }
            ]))
            .expect("lock reports");
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                lockfile_dependencies: locks,
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            line.contains(
                "\nWARNING: Lock files not read: 1.\n\
                 - old/pnpm-lock.yaml (Pnpm reader): lockfileVersion 5.4 is not read"
            ),
            "{line}"
        );
        assert!(
            line.contains("\nweb/bun.lock: 3 unresolved dependency request(s), no edge for each."),
            "{line}"
        );
        assert!(
            !line.contains("Cargo.lock"),
            "a clean lock adds no line: {line}"
        );
        assert!(
            !line.contains("package-lock.json"),
            "a shadowed lock adds no line: {line}"
        );
    }

    /// A structural-only ingest ends its human output with the warning that
    /// the graph has no embeddings and no summaries; an
    /// embedding ingest's output carries no such line.
    #[test]
    fn a_structural_only_ingest_warns_on_the_human_line() {
        let structural = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                structural_only: Some(hylla_ingest::StructuralOnlyReport::new()),
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        })
        .human();
        assert!(
            structural.ends_with(&format!(
                "\nWARNING: {}",
                hylla_ingest::STRUCTURAL_ONLY_WARNING
            )),
            "{structural}"
        );
        let embedded = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport::default(),
            doi_bind_error: None,
            artifact: stored_under(),
        })
        .human();
        assert!(!embedded.contains("WARNING"), "{embedded}");
    }

    #[test]
    fn plain_text_report_warns_and_names_every_path_on_both_surfaces() {
        let mut paths: Vec<camino::Utf8PathBuf> = (0..70)
            .map(|i| format!("notes/note-{i:03}.txt").into())
            .collect();
        paths.extend([
            "notes/new\n  forged-entry.txt".into(),
            "notes/escape-\u{1b}[2J-control-\r\t\u{7}\u{7f}.txt".into(),
            "notes/literal-\\n-\"quoted\".txt".into(),
        ]);
        let plain = hylla_ingest::PlainTextReport::new(paths.clone(), 731);
        let expected = serde_json::to_value(&plain).expect("plain-text report");
        let report = ingest_report(IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                plain_text: Some(plain.clone()),
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let human = report.human();
        assert!(
            human.contains(&format!("WARNING: {}", plain.warning)),
            "{human}"
        );
        assert!(human.contains("WEAKER RESULT"), "{human}");
        assert!(
            human.contains(&format!(
                "Plain-text label: {}; splitter version: {}; size: 731 chars.",
                plain.label, plain.splitter_version
            )),
            "{human}"
        );
        let named: Vec<&str> = human
            .lines()
            .filter_map(|line| line.strip_prefix("  "))
            .collect();
        let escaped: Vec<String> = paths.iter().map(|p| format!("{:?}", p.as_str())).collect();
        assert_eq!(named, escaped, "one quoted, escaped entry per file");
        assert!(
            human.chars().all(|ch| ch == '\n' || !ch.is_control()),
            "filename controls must not reach the terminal: {human:?}"
        );
        let encoded = serde_json::to_string(&report).expect("CLI report");
        let json: serde_json::Value = serde_json::from_str(&encoded).expect("JSON round-trip");
        assert_eq!(json["plain_text"], expected);
        let decoded: Vec<String> =
            serde_json::from_value(json["plain_text"]["files"].clone()).expect("exact paths");
        assert_eq!(
            decoded,
            paths.iter().map(|p| p.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn ingest_without_plain_text_omits_its_warning_and_metadata() {
        let report = ingest_report(IngestRunReport {
            ingest: hylla_ingest::IngestReport::default(),
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let human = report.human();
        assert!(!human.contains("WEAKER RESULT"), "{human}");
        assert!(!human.contains("splitter version"), "{human}");
        assert!(serde_json::to_value(&report).expect("CLI report")["plain_text"].is_null());
    }

    /// F3: a destructive working-band sweep is surfaced on the human line —
    /// removals + reopened HEAD + any band-ahead signal (NO SILENT CAP).
    #[test]
    fn dirty_ingest_human_line_surfaces_reconcile_removals() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                reconcile: hylla_storage::ReconcileReport {
                    working_rows_removed: 3,
                    committed_rows_reopened: 1,
                    bands_ahead: vec![5],
                    reopen_anomalies: Vec::new(),
                },
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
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

    /// W11-5c ruling 4: the reopen-guard anomaly names (conflicting later
    /// committed truth, never silently reopened) surface on the human line. A
    /// dropped append fails this — the operator would never see the fail-loud
    /// signal outside --json.
    #[test]
    fn dirty_ingest_human_line_surfaces_reopen_anomalies() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                reconcile: hylla_storage::ReconcileReport {
                    working_rows_removed: 1,
                    committed_rows_reopened: 0,
                    bands_ahead: Vec::new(),
                    reopen_anomalies: vec!["node:me/foo#thing".to_string()],
                },
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            line.contains("reopen anomal(ies) (conflicting later truth)")
                && line.contains("node:me/foo#thing"),
            "reopen anomalies surfaced on human line: {line}"
        );
    }

    /// An unserved language reaches the human line naming the language and its
    /// file count — the absence of cross-file edges is otherwise invisible.
    #[test]
    fn ingest_human_line_surfaces_unserved_languages() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 2,
                unserved_languages: vec![hylla_ingest::UnservedLanguage {
                    language: "go".to_string(),
                    files: 2,
                }],
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            line.contains("NO cross-file edges for") && line.contains("go (2 file(s))"),
            "unserved language surfaced on human line: {line}"
        );
    }

    /// A queried server with no declared ready signal reaches the human output
    /// by language and command, with what the gap means; an ingest whose
    /// servers all declared one carries no such line.
    #[test]
    fn ingest_human_output_names_servers_without_a_ready_signal() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 2,
                servers_without_ready_signal: vec![
                    hylla_ingest::ServerWithoutReadySignal {
                        language: "python".to_string(),
                        command: "pyright-langserver".to_string(),
                    },
                    hylla_ingest::ServerWithoutReadySignal {
                        language: "typescript".to_string(),
                        command: "tsc".to_string(),
                    },
                ],
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let text = report.human();
        assert!(
            text.ends_with(&format!(
                "\nWARNING: {} Servers: python (pyright-langserver), typescript (tsc).",
                hylla_ingest::NO_READY_SIGNAL_WARNING
            )),
            "{text}"
        );
        let json = serde_json::to_value(&report).expect("serialize");
        assert_eq!(
            json["servers_without_ready_signal"],
            serde_json::json!([
                {"language": "python", "command": "pyright-langserver"},
                {"language": "typescript", "command": "tsc"},
            ]),
            "{json}"
        );
        let signalled = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport::default(),
            doi_bind_error: None,
            artifact: stored_under(),
        })
        .human();
        assert!(!signalled.contains("ready signal"), "{signalled}");
    }

    /// A unit the declared size divided reaches the human line: its id is gone
    /// from the graph, so a silent split leaves the operator holding nothing.
    #[test]
    fn ingest_human_line_surfaces_a_content_split() {
        let artifact = hylla_model::ArtifactRef::new("example/split", "main").expect("artifact");
        let id = |segment: &str| {
            hylla_model::NodeIdBuilder::new(&artifact)
                .segment(segment)
                .build()
        };
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                content_splits: hylla_ingest::ContentSplitReport {
                    limit_chars: Some(120),
                    units: vec![hylla_ingest::SplitUnit {
                        original: id("wide"),
                        pieces: vec![id("wide_0"), id("wide_1"), id("wide_2")],
                        chars: 400,
                    }],
                },
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            line.contains("1 unit(s) over the declared 120 char(s) split into 3 piece(s)"),
            "the split surfaced on the human line: {line}"
        );
    }

    /// Nothing over size → the clause is absent (quiet common case).
    #[test]
    fn ingest_human_line_omits_the_split_clause_when_nothing_split() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        assert!(!report.human().contains("split into"));
    }

    #[test]
    fn ingest_human_line_surfaces_carried_summary_vectors_only_when_written() {
        let line = |carried| {
            ingest_report(crate::cmd::ingest::IngestRunReport {
                ingest: hylla_ingest::IngestReport {
                    files_ingested: 1,
                    carried_summary_vectors: carried,
                    ..Default::default()
                },
                doi_bind_error: None,
                artifact: stored_under(),
            })
            .human()
        };
        assert!(
            line(3).contains("3 carried summary(ies) re-embedded"),
            "{}",
            line(3)
        );
        assert!(!line(0).contains("carried summary"), "{}", line(0));
    }

    /// Every language served → the clause is absent (quiet common case).
    #[test]
    fn ingest_human_line_omits_unserved_clause_when_none() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                files_ingested: 1,
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        assert!(
            !report.human().contains("cross-file edges for"),
            "no clause when empty: {}",
            report.human()
        );
        assert!(!report.human().contains("implements"), "{}", report.human());
    }

    /// Go's missing `implements` edges reach the human line with the reason.
    #[test]
    fn ingest_human_line_surfaces_implements_gaps() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                implements_gaps: vec![hylla_ingest::ImplementsGap {
                    language: "go".to_string(),
                    reason: hylla_ingest::ImplementsGapReason::NothingDeclaredImplementable,
                }],
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            line.contains("NO implements edges asked for: go (no type declared implementable)"),
            "{line}"
        );
    }

    /// A `mod x;` the server placed nowhere reaches the human line as a warning, named.
    #[test]
    fn ingest_human_line_warns_on_declared_body_gaps() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                declared_body_gaps: vec![hylla_ingest::DeclaredBodyGap {
                    node_id: "x@main::src/lib.rs/report".to_string(),
                    reason: hylla_ingest::DeclaredBodyGapReason::ServerPlacedNowhere,
                }],
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(line.contains("WARNING: NO body found"), "{line}");
        assert!(
            line.contains("x@main::src/lib.rs/report (server placed it nowhere)"),
            "{line}"
        );
    }

    #[test]
    fn call_hierarchy_gaps_preview_ten_files_but_json_keeps_every_declaration() {
        let timeout = "No answer before the deadline.";
        let mut gaps: Vec<_> = (0..12)
            .rev()
            .map(|i| hylla_ingest::CallHierarchyGap {
                node_id: format!("x@main::src/{i:02}.rs/start"),
                path: Some(format!("src/{i:02}.rs")),
                reason: None,
            })
            .collect();
        gaps.push(hylla_ingest::CallHierarchyGap {
            node_id: "x@main::src/00.rs/stop".into(),
            path: Some("src/00.rs".into()),
            reason: Some(timeout.into()),
        });
        let expected = serde_json::to_value(&gaps).unwrap();
        let report = ingest_report(IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                call_hierarchy_gaps: gaps,
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(line.contains("13 ") && line.contains("call"), "{line}");
        assert!(line.contains("src/00.rs: 2"), "{line}");
        assert!(line.contains(timeout), "{line}");
        assert!(line.contains("no callable placed"), "{line}");
        for i in 0..12 {
            let path = format!("src/{i:02}.rs");
            assert_eq!(line.contains(&path), i < 10, "{path}: {line}");
        }
        assert!(line.contains("and 2 more files"), "{line}");
        assert!(line.contains("--json"), "{line}");
        assert!(line.contains("new commit"), "{line}");
        assert!(line.contains("again") || line.contains("re-ask"), "{line}");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["call_hierarchy_gaps"], expected);
        assert_eq!(json["call_hierarchy_gaps"][12]["reason"], timeout);
    }

    #[test]
    fn ingest_human_line_names_incomplete_imports_and_reasons() {
        let gap = |path: &str, reason: Option<&str>| hylla_ingest::lsp::imports::UnresolvedImport {
            path: path.into(),
            line: 4,
            name: "take".into(),
            language: "rust".into(),
            reason: reason.map(str::to_owned),
        };
        let line = ingest_report(IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                unresolved_imports: std::iter::repeat_n(
                    gap("a.rs", Some("No answer before the deadline.")),
                    1000,
                )
                .chain((0..11).map(|i| gap(&format!("b{i:02}.rs"), None)))
                .collect(),
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        })
        .human();
        assert!(line.contains("WARNING: 1011 incomplete import(s)"));
        assert!(line.contains("a.rs: 1000 (No answer before the deadline.)"));
        assert!(line.contains("b08.rs: 1 (no target found)"));
        assert!(!line.contains("b09.rs"));
        assert!(line.contains("and 2 more files"));
        assert!(line.contains("--json"));
    }

    /// A re-export left unlinked reaches the human line by file and line.
    #[test]
    fn ingest_human_line_warns_on_re_export_gaps() {
        let report = ingest_report(crate::cmd::ingest::IngestRunReport {
            ingest: hylla_ingest::IngestReport {
                re_export_gaps: vec![
                    hylla_ingest::ReExportGap {
                        node_id: "x@main::src/lib.rs".to_string(),
                        path: "src/lib.rs".to_string(),
                        line: 4,
                        name: None,
                        reason: hylla_ingest::ReExportGapReason::NoNameToPlace,
                    },
                    hylla_ingest::ReExportGap {
                        node_id: "x@main::index.ts".to_string(),
                        path: "index.ts".to_string(),
                        line: 1,
                        name: Some("./index".to_string()),
                        reason: hylla_ingest::ReExportGapReason::ReExportsItself,
                    },
                ],
                ..Default::default()
            },
            doi_bind_error: None,
            artifact: stored_under(),
        });
        let line = report.human();
        assert!(
            line.contains(
                "WARNING: re-export(s) not linked to what they expose: src/lib.rs:4 (no name to \
                 place), index.ts:1 `./index` (re-exports itself)"
            ),
            "{line}"
        );
    }
}
