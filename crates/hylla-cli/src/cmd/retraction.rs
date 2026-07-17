//! `hylla ingest retractions` — reconciles retraction-source facts into paper
//! `veracity` (SPEC §14.4).
//!
//! The WRITE-side CLI driver over the Wt2c1 clients/parsers + Wt2c2a apply
//! pipeline, consumed AS-IS from `hylla-ingest`'s public API (this crate adds no
//! retraction logic — it only wires source selection, snapshot derivation, and
//! the typed [`Report`](crate::report::Report) surface). Two source legs:
//! - `--rw-csv <path>`: the offline Retraction Watch CSV (PRIMARY, SPEC.md:2488)
//!   — always available, never touches the network, so the parser/apply/report
//!   path is exercisable from a fixture alone.
//! - `--query-doi <doi>` (repeatable) + `--live`: per-DOI Crossref + OpenAlex
//!   REST lookups. OPT-IN only (SPEC posture: live source calls never fire on a
//!   default run) — `--query-doi` WITHOUT `--live` is a fail-loud error, never a
//!   silent skip.
//!
//! # Snapshot
//! Veracity writes are versioned; each lands at the next committed ingest-count
//! band of `--artifact-id/--branch` (via [`ingest::next_committed_snapshot`]),
//! forward of that band so `apply`'s forward-only guard admits it.
//!
//! # Matching scope (GLOBAL today — DL-46)
//! `--artifact-id/--branch` derive ONLY the write SNAPSHOT band; they do NOT
//! yet scope which DOIs match. `apply_retractions` matches every parsed DOI
//! against ALL persisted `doi_bindings` across the corpus, so a DOI bound under
//! a DIFFERENT artifact is still matched and rewritten at this run's band. The
//! artifact-scope filter that restricts matching to this artifact's bindings
//! lands with `Wt2c2a-wire` (that unit owns the `apply_retractions`
//! artifact-scope arg — hylla-ingest); this CLI wires the pipeline as-is until
//! then and does not claim a scoping it cannot enforce.
//!
//! # Conflicts / fallbacks (NO SILENT CAPS, SPEC §1.1.22)
//! The apply pipeline resolves same-DOI disagreements deterministically and
//! reports them; unmatched DOIs (no `--doi` binding) are counted, never
//! dropped. Both surface verbatim on [`RetractionReport`] (human + `--json`).

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use hylla_ingest::RetractionEvent;
use hylla_ingest::retraction::apply::{RetractionApplyReport, apply_retractions};
use hylla_ingest::retraction::{crossref, openalex, rw_csv};
use hylla_model::ArtifactRef;
use serde::Serialize;

use crate::cmd::{common, ingest};

/// CLI arguments for `hylla ingest retractions`.
#[derive(Debug, Args)]
pub struct RetractionArgs {
    /// Artifact whose next ingest-count band the veracity writes advance into
    /// (the papers a matched retraction fact grounds live under this artifact).
    #[arg(long)]
    pub artifact_id: String,
    /// The branch/edition line the veracity writes pin to — mirrors
    /// `hylla ingest repo`'s `--branch`.
    #[arg(long, default_value = "main")]
    pub branch: String,
    /// Local Retraction Watch CSV to parse (offline PRIMARY source): a dump or
    /// fixture, read + parsed with NO network access.
    #[arg(long)]
    pub rw_csv: Option<Utf8PathBuf>,
    /// DOIs to look up LIVE from Crossref + OpenAlex (repeatable). Requires
    /// `--live`; supplying these without `--live` is a fail-loud error.
    #[arg(long = "query-doi")]
    pub query_dois: Vec<String>,
    /// Permit network calls to the live Crossref/OpenAlex REST sources for
    /// `--query-doi` lookups. OFF by default (a default run is offline).
    #[arg(long)]
    pub live: bool,
}

/// One resolved same-DOI disagreement, mirrored onto the CLI's serializable
/// report seam ([`hylla_ingest`]'s `RetractionConflict` is not `Serialize`, so
/// the CLI owns its own `--json`-stable shape).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RetractionConflictReport {
    /// The normalized DOI the sources disagreed on.
    pub doi: String,
    /// Every distinct lifecycle kind asserted, as opaque `fact_kind` tokens.
    pub kinds: Vec<String>,
    /// The winning kind's `fact_kind` token (the assertion that set veracity).
    pub winner: String,
    /// The winning event's source token (the authority that prevailed).
    pub winner_source: String,
}

/// `hylla ingest retractions`' typed result — the REAL counts one reconcile run
/// produced, plus the resolved conflicts + unmatched DOIs surfaced verbatim
/// (NO SILENT CAPS). This is the CLI's own `Serialize` shape over the
/// non-`Serialize` [`RetractionApplyReport`], so `--json` stays contract-stable
/// independent of the ingest crate's internal type.
#[derive(Debug, Serialize)]
pub struct RetractionReport {
    /// Total events parsed from all selected sources BEFORE matching.
    pub events_parsed: u64,
    /// Which sources contributed events (provenance for the run), e.g.
    /// `["retraction-watch-csv:/dumps/rw.csv", "crossref+openalex(live)"]`.
    pub sources: Vec<String>,
    /// Events that resolved to at least one bound paper node (a write landed).
    pub events_matched: u64,
    /// `external.RetractionNotice` nodes minted.
    pub notices_minted: u64,
    /// Verb edges minted (notice → paper).
    pub edges_minted: u64,
    /// Paper nodes whose `veracity` was (re)written.
    pub veracity_writes: u64,
    /// Prior version windows closed by the veracity writes (time-travel proof).
    pub windows_closed: u64,
    /// External-fact evidence rows appended (one per matched event).
    pub facts_recorded: u64,
    /// Distinct scopes that took an atomic `apply`.
    pub scopes_applied: u64,
    /// Normalized DOIs with NO binding — reported, never dropped.
    pub unmatched: Vec<String>,
    /// Per-DOI disagreements resolved this run (empty when sources agreed).
    pub conflicts: Vec<RetractionConflictReport>,
}

impl RetractionReport {
    /// Folds the ingest-crate [`RetractionApplyReport`] into the CLI seam,
    /// carrying `events_parsed` + `sources` provenance the apply report (which
    /// only sees MATCHED events) cannot know.
    fn from_apply(apply: RetractionApplyReport, events_parsed: u64, sources: Vec<String>) -> Self {
        RetractionReport {
            events_parsed,
            sources,
            events_matched: apply.events_matched,
            notices_minted: apply.notices_minted,
            edges_minted: apply.edges_minted,
            veracity_writes: apply.veracity_writes,
            windows_closed: apply.windows_closed,
            facts_recorded: apply.facts_recorded,
            scopes_applied: apply.scopes_applied,
            unmatched: apply.unmatched,
            conflicts: apply
                .conflicts
                .into_iter()
                .map(|c| RetractionConflictReport {
                    doi: c.doi,
                    kinds: c.kinds.into_iter().map(str::to_string).collect(),
                    winner: c.winner.to_string(),
                    winner_source: c.winner_source.to_string(),
                })
                .collect(),
        }
    }
}

/// Runs a retraction reconcile: collects events from the selected sources,
/// derives the forward veracity-write snapshot for `--artifact-id/--branch`,
/// and applies them via the Wt2c2a pipeline.
///
/// # Errors
/// Fail-loud on: no source selected, `--query-doi` without `--live`, a CSV
/// read/parse failure, a live-source failure, or an `apply_retractions` error
/// (storage / forward-only / malformed DOI). A run that selects a source but
/// yields zero events still succeeds with an all-zero report (an empty CSV is a
/// truthful "nothing to reconcile", not an error).
pub async fn run(
    config_path: Option<&Utf8Path>,
    args: RetractionArgs,
) -> anyhow::Result<RetractionReport> {
    // Fail-loud on an empty or contradictory source selection BEFORE opening
    // storage: a run with no source would be a silent no-op, and --query-doi
    // without --live would silently skip the network the operator asked for.
    if args.rw_csv.is_none() && args.query_dois.is_empty() {
        anyhow::bail!(
            "no retraction source selected: pass --rw-csv <path> and/or --query-doi <doi> --live"
        );
    }
    if !args.query_dois.is_empty() && !args.live {
        anyhow::bail!(
            "--query-doi hits the live Crossref/OpenAlex network sources; pass --live to opt in"
        );
    }

    let storage = common::open_storage(config_path).await?;
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;

    let mut events: Vec<RetractionEvent> = Vec::new();
    let mut sources: Vec<String> = Vec::new();

    if let Some(csv_path) = args.rw_csv.as_deref() {
        events.extend(parse_rw_csv(csv_path)?);
        sources.push(format!("retraction-watch-csv:{csv_path}"));
    }

    if args.live && !args.query_dois.is_empty() {
        events.extend(fetch_live(&args.query_dois).await?);
        sources.push(format!(
            "crossref+openalex(live):{} doi(s)",
            args.query_dois.len()
        ));
    }

    let events_parsed = events.len() as u64;

    // Forward veracity-write snapshot = the artifact's next committed band, the
    // same ingest-count derivation `hylla ingest repo` uses (single-sourced).
    let snapshot = ingest::next_committed_snapshot(&storage, &artifact).await?;
    let retrieved_at = now_epoch_millis()?;

    let apply = apply_retractions(&storage, &events, snapshot, retrieved_at)
        .await
        .context("apply retraction events to graph veracity")?;

    Ok(RetractionReport::from_apply(apply, events_parsed, sources))
}

/// Reads + parses a Retraction Watch CSV file into typed events (offline).
/// A missing/unreadable file or a malformed row is fail-loud (the parser names
/// the offending 1-based line).
fn parse_rw_csv(path: &Utf8Path) -> anyhow::Result<Vec<RetractionEvent>> {
    let file = std::fs::File::open(path).with_context(|| format!("open --rw-csv {path}"))?;
    rw_csv::parse_csv(file).with_context(|| format!("parse Retraction Watch CSV {path}"))
}

/// Fetches retraction events for each DOI from the LIVE Crossref + OpenAlex REST
/// sources (SPEC §14.4 REST legs). Sequential per DOI (small caller-supplied
/// set); both source clients are timeout-bounded ([`hylla_ingest`] builds them).
/// Any source/HTTP failure is fail-loud with the offending DOI as context.
async fn fetch_live(dois: &[String]) -> anyhow::Result<Vec<RetractionEvent>> {
    let cx = crossref::client().context("build Crossref client")?;
    let oa = openalex::client().context("build OpenAlex client")?;
    let mut out = Vec::new();
    for doi in dois {
        out.extend(
            crossref::fetch_work(&cx, doi)
                .await
                .with_context(|| format!("Crossref lookup for DOI {doi}"))?,
        );
        out.extend(
            openalex::fetch_work(&oa, doi)
                .await
                .with_context(|| format!("OpenAlex lookup for DOI {doi}"))?,
        );
    }
    Ok(out)
}

/// The current wall-clock instant as epoch millis, stamped on every external
/// fact as the observation time (storage mints no hidden clock — SPEC §14.4).
/// A system clock before the Unix epoch is fail-loud rather than a nonsense
/// negative timestamp.
fn now_epoch_millis() -> anyhow::Result<i64> {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_millis();
    i64::try_from(millis).context("epoch-millis timestamp overflows i64")
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage::{ArtifactMeta, Storage};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    // A synthetic RW CSV: REAL column headers (matching the RW distribution),
    // INVENTED rows — no dataset row is copied (RW license unresolved, OQ6).
    const RW_HEADERS: &str =
        "Record ID,RetractionDate,RetractionDOI,OriginalPaperDOI,RetractionNature,Reason";

    fn write_csv(dir: &std::path::Path, rows: &str) -> Utf8PathBuf {
        let path = dir.join("rw.csv");
        std::fs::write(&path, format!("{RW_HEADERS}\n{rows}")).unwrap();
        Utf8PathBuf::from_path_buf(path).unwrap()
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/retraction-cli", "main").unwrap()
    }

    fn paper_id(seg: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(seg).build()
    }

    /// Writes a config TOML pointing at a real on-disk libsql db so `run` and a
    /// read-back handle share ONE database, then seeds a `doc.Doc` paper root
    /// bound to `doi` at committed band 1.
    async fn seed_bound_paper(db_path: &std::path::Path, seg: &str, doi: &str) -> LibsqlStorage {
        let storage = LibsqlStorage::open_local(db_path.to_str().unwrap())
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let scope = Scope::Artifact(artifact());
        let node = Node {
            core: NodeCore {
                id: paper_id(seg),
                scope: scope.clone(),
                kind: "doc.Doc".into(),
                name: "A Paper".into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        };
        Storage::apply(
            &storage,
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            },
        )
        .await
        .unwrap();
        // Record the artifact's latest_version so `next_committed_snapshot`
        // derives band 2 (the pipeline does this at a real `ingest repo`; the
        // bare-apply seed here must mirror it so the veracity write lands
        // FORWARD of the paper and closes its band-1 window).
        Storage::upsert_artifact(
            &storage,
            &artifact(),
            &ArtifactMeta {
                display_name: "retraction-cli".to_string(),
                latest_version: Snapshot::committed(1).unwrap(),
            },
        )
        .await
        .unwrap();
        Storage::record_doi_binding(&storage, doi, &scope, &paper_id(seg))
            .await
            .unwrap();
        storage
    }

    fn config_for(db_path: &std::path::Path) -> Utf8PathBuf {
        let dir = tempfile::tempdir().unwrap();
        let dir = Box::leak(Box::new(dir));
        let cfg = Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(
            &cfg,
            format!("[storage]\ndb_path = \"{}\"\n", db_path.display()),
        )
        .unwrap();
        cfg
    }

    fn args(artifact_id: &str, rw_csv: Option<Utf8PathBuf>) -> RetractionArgs {
        RetractionArgs {
            artifact_id: artifact_id.to_string(),
            branch: "main".to_string(),
            rw_csv,
            query_dois: Vec::new(),
            live: false,
        }
    }

    /// A single bound retraction from a CSV lands veracity + a fact + a report
    /// whose real counts confirm the write (the parser/apply/report path is
    /// exercised end-to-end from a fixture, no network).
    #[tokio::test]
    async fn rw_csv_run_applies_veracity_and_reports_real_counts() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db.sqlite3");
        let storage = seed_bound_paper(&db, "paper.pdf", "10.1234/synthetic.a").await;
        drop(storage);

        let csv = write_csv(
            dir.path(),
            "1,5/1/2020 0:00,10.1234/retract.a,10.1234/synthetic.a,Retraction,Fabrication",
        );
        let cfg = config_for(&db);

        let report = run(
            Some(&cfg),
            args("github.com/hylla-io/retraction-cli", Some(csv)),
        )
        .await
        .expect("retraction run");

        assert_eq!(report.events_parsed, 1);
        assert_eq!(report.events_matched, 1);
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(report.notices_minted, 1);
        assert_eq!(report.facts_recorded, 1);
        assert_eq!(report.windows_closed, 1, "the paper's band-1 window closed");
        assert!(report.unmatched.is_empty());
        assert!(report.conflicts.is_empty());

        // Veracity actually landed on the paper HEAD.
        let storage = LibsqlStorage::open_local(db.to_str().unwrap())
            .await
            .unwrap();
        let head = Storage::get_node(
            &storage,
            &Scope::Artifact(artifact()),
            &paper_id("paper.pdf"),
        )
        .await
        .unwrap();
        assert_eq!(head.core.veracity, Some(0.0), "Retracted → veracity 0.0");
    }

    /// Two same-DOI CSV rows with DIFFERENT natures = a resolved conflict, and
    /// an UNBOUND DOI = an unmatched fallback — both surfaced on the report
    /// (NO SILENT CAPS), never collapsed.
    #[tokio::test]
    async fn conflicts_and_unmatched_are_surfaced_in_the_report() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db.sqlite3");
        let storage = seed_bound_paper(&db, "paper.pdf", "10.1234/synthetic.a").await;
        drop(storage);

        // Row 1+2: same bound DOI, disagreeing natures (Concern vs Retraction)
        // → resolved conflict. Row 3: an UNBOUND DOI → unmatched fallback.
        let csv = write_csv(
            dir.path(),
            "1,1/1/2019 0:00,10.1/r1,10.1234/synthetic.a,Expression of concern,x\n\
             2,2/1/2021 0:00,10.1/r2,10.1234/synthetic.a,Retraction,y\n\
             3,3/1/2020 0:00,10.1/r3,10.9999/unbound.z,Retraction,z",
        );
        let cfg = config_for(&db);

        let report = run(
            Some(&cfg),
            args("github.com/hylla-io/retraction-cli", Some(csv)),
        )
        .await
        .expect("retraction run");

        assert_eq!(report.events_parsed, 3);
        assert_eq!(report.events_matched, 2, "two events on the bound DOI");
        assert_eq!(report.unmatched, vec!["10.9999/unbound.z".to_string()]);
        assert_eq!(report.conflicts.len(), 1);
        let c = &report.conflicts[0];
        assert_eq!(c.doi, "10.1234/synthetic.a");
        // Latest date (2021 Retraction) wins.
        assert_eq!(c.winner, "retracted");
        assert_eq!(c.winner_source, "retraction-watch");
        assert!(c.kinds.contains(&"retracted".to_string()));
        assert!(c.kinds.contains(&"concern".to_string()));
    }

    /// No source selected = fail-loud (a silent no-op would hide that nothing
    /// reconciled).
    #[tokio::test]
    async fn no_source_selected_is_fail_loud() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(&dir.path().join("db.sqlite3"));
        let err = run(Some(&cfg), args("github.com/hylla-io/x", None))
            .await
            .expect_err("no source must be rejected");
        assert!(
            format!("{err}").contains("no retraction source selected"),
            "got: {err}"
        );
    }

    /// `--query-doi` without `--live` is fail-loud (never a silent skip of the
    /// network the operator asked for).
    #[tokio::test]
    async fn query_doi_without_live_is_fail_loud() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(&dir.path().join("db.sqlite3"));
        let mut a = args("github.com/hylla-io/x", None);
        a.query_dois = vec!["10.1/x".to_string()];
        let err = run(Some(&cfg), a)
            .await
            .expect_err("--query-doi without --live must be rejected");
        assert!(format!("{err}").contains("--live"), "got: {err}");
    }

    /// `--json` shape of the CLI report is contract-stable — a field rename
    /// shows as a reviewable snapshot diff, never a silent break for a scripting
    /// harness.
    #[test]
    fn retraction_report_json_shape_snapshot() {
        let report = RetractionReport {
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
        };
        let json = serde_json::to_string_pretty(&report).unwrap();
        insta::assert_snapshot!(json);
    }

    /// Live Crossref+OpenAlex leg — the opt-in network tier. `#[ignore]` IS the
    /// SKIP mechanism (the workspace-wide convention, e.g. the ollama/pdfium
    /// tiers): a bare `cargo nextest run` reports it SKIPPED (never a false
    /// PASS via an eprintln early-return), and a deliberate run that forgot the
    /// env var fails LOUD on the assert rather than silently no-op'ing.
    #[tokio::test]
    #[ignore = "hits live Crossref/OpenAlex; set HYLLA_RETRACTION_LIVE=1 to run"]
    async fn live_query_doi_env_gated() {
        assert_eq!(
            std::env::var("HYLLA_RETRACTION_LIVE").as_deref(),
            Ok("1"),
            "HYLLA_RETRACTION_LIVE=1 must be set to run the live Crossref/OpenAlex tier"
        );
        let events = fetch_live(&["10.1016/S0140-6736(97)11096-0".to_string()])
            .await
            .expect("live fetch");
        assert!(
            events
                .iter()
                .any(|e| e.kind == hylla_ingest::RetractionKind::Retracted),
            "the known Wakefield retraction is flagged by at least one source"
        );
    }
}
