//! `hylla ingest retractions` — reconciles retraction-source facts into paper
//! `veracity` (INV-118).
//!
//! The WRITE-side CLI driver over the Wt2c1 clients/parsers + Wt2c2a apply
//! pipeline, consumed AS-IS from `hylla-ingest`'s public API (this crate adds no
//! retraction logic — it only wires source selection, snapshot derivation, and
//! the typed [`Report`](crate::report::Report) surface). Two source legs:
//! - `--rw-csv <path>`: the offline Retraction Watch CSV (PRIMARY)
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
//! # Matching scope (artifact-scoped — DL-46, W2)
//! `--artifact-id/--branch` derive the write SNAPSHOT band AND scope which DOIs
//! participate: the `ArtifactRef` is passed to `apply_retractions`, which
//! matches a parsed DOI only against `doi_bindings` UNDER this artifact. A DOI
//! bound under a DIFFERENT artifact is counted in
//! [`RetractionReport::skipped_out_of_scope`] (NO SILENT CAPS), never rewritten
//! at this run's band.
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

/// One paper root the run could not advance (HEAD already at/beyond the target
/// band with a different veracity) — the CLI's serializable mirror of the ingest
/// crate's non-`Serialize` `RetractionForwardConflict` (W4).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RetractionForwardConflictReport {
    /// The normalized DOI whose paper root could not advance.
    pub doi: String,
    /// The paper root node whose HEAD blocked the write.
    pub node_id: String,
    /// The paper root's current open-row `version_start` (packed `i64`).
    pub head_snapshot: i64,
    /// The run's target veracity-write snapshot (packed `i64`).
    pub target_snapshot: i64,
}

/// One paper root whose veracity CAS exhausted its bounded drift retries — the
/// CLI's serializable mirror of the ingest crate's non-`Serialize`
/// `RetractionExhaustion` (W1).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RetractionExhaustionReport {
    /// The normalized DOI whose paper root kept losing the race.
    pub doi: String,
    /// The contended paper root node.
    pub node_id: String,
    /// How many drift rebuilds were attempted before giving up.
    pub attempts: u32,
}

/// One matched paper root held because its HEAD is at a NON-committed working
/// band (M3) — the CLI's serializable mirror of `RetractionWorkingBandConflict`.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RetractionWorkingBandConflictReport {
    /// The normalized DOI whose paper root is at a working band.
    pub doi: String,
    /// The working-band paper root node.
    pub node_id: String,
    /// The paper root's working-band open-row `version_start` (packed `i64`).
    pub head_snapshot: i64,
}

/// One paper root the storage adapter REFUSED because its open row sits in a live
/// GDD working band — the CLI's serializable mirror of
/// `RetractionWorkingBandRefusal`. Distinct from
/// [`RetractionWorkingBandConflictReport`]: that one is the pipeline's own
/// pre-write hold, this one is the adapter's in-transaction refusal, which no
/// re-read can clear and which carries the only remedy the operator can act on.
///
/// # Secrets
/// `detail` is safe to echo because no caller text reaches it. `reject_working_clobber`
/// (hylla-storage-sqlite `apply.rs`) builds it from a COMPILED `kind` literal, the
/// stored node-id column, the `version_start` `i64`, and a `ClobberRemedy` Display
/// literal; the ingest side copies that string unchanged. A secret would have to be
/// a node id or a snapshot integer to ride here.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RetractionWorkingBandRefusalReport {
    /// The normalized DOI whose paper root the adapter refused.
    pub doi: String,
    /// The refused paper root node.
    pub node_id: String,
    /// The adapter's verbatim refusal detail, `To proceed:` remedy tail included.
    pub detail: String,
}

/// One DOI whose notice id collided with a pre-existing FOREIGN-kind node (M4) —
/// the CLI's serializable mirror of `RetractionNoticeCollision`.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RetractionNoticeCollisionReport {
    /// The normalized DOI whose notice id collided.
    pub doi: String,
    /// The colliding node id.
    pub node_id: String,
    /// The foreign kind found there (not `external.RetractionNotice`).
    pub found_kind: String,
}

/// `hylla ingest retractions`' typed result — the REAL counts one reconcile run
/// produced, plus the resolved conflicts + unmatched/out-of-scope DOIs +
/// idempotent/forward/exhaustion outcomes surfaced verbatim (NO SILENT CAPS).
/// This is the CLI's own `Serialize` shape over the non-`Serialize`
/// [`RetractionApplyReport`], so `--json` stays contract-stable independent of
/// the ingest crate's internal type.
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
    /// Prior version windows closed by the STRUCTURAL leg (notice/edge
    /// identity-triple re-open) — the provenance-axis time-travel proof (L6).
    pub structural_windows_closed: u64,
    /// Prior version windows closed by the VERACITY CAS leg (a paper root's
    /// prior `veracity` row) — the veracity-axis time-travel proof (L6).
    pub veracity_windows_closed: u64,
    /// External-fact evidence rows appended (one per matched event).
    pub facts_recorded: u64,
    /// Distinct scopes that took an atomic `apply`.
    pub scopes_applied: u64,
    /// Normalized DOIs with NO binding — reported, never dropped.
    pub unmatched: Vec<String>,
    /// DOIs bound only under a DIFFERENT artifact than this run's target (W2) —
    /// counted + surfaced, never rewritten at the wrong band.
    pub skipped_out_of_scope: Vec<String>,
    /// DOIs FULLY idempotent for a paper root (DL-51.2 / M2 verb-aware key): the
    /// root already carried the winner's target `veracity` AND the winner's verb
    /// edge (notice→paper `relation_kind`) was already present at HEAD — only THEN
    /// is a re-run a true no-op (no CAS, no notice re-upsert). Veracity-equality
    /// ALONE is NOT idempotent (a Concern→Corrected share veracity 0.5 but must
    /// still mint the `corrects` edge). Mirrors the ingest apply report.
    pub skipped_idempotent: Vec<String>,
    /// Paper roots whose veracity CAS observed a CONCURRENT advance to/beyond the
    /// derived band (DL-51.1) — reported, never clobbered backward.
    pub forward_blocked: Vec<RetractionForwardConflictReport>,
    /// Matched paper roots held because HEAD sits at a NON-committed working band
    /// (M3) — reported, never clobbered into a live GDD session.
    pub working_band_blocked: Vec<RetractionWorkingBandConflictReport>,
    /// Paper roots the adapter REFUSED mid-transaction because a live GDD session
    /// took the row — carried with the refusal detail, since the remedy is the only
    /// output the operator can act on and a retry can never clear it.
    pub working_band_refused: Vec<RetractionWorkingBandRefusalReport>,
    /// DOIs whose notice id collided with a pre-existing FOREIGN-kind node (M4) —
    /// reported + skipped, the foreign node never overwritten.
    pub notice_collisions: Vec<RetractionNoticeCollisionReport>,
    /// Paper roots whose veracity CAS lost every bounded drift retry (W1) —
    /// surfaced typed; the run finished every other DOI.
    pub retry_exhausted: Vec<RetractionExhaustionReport>,
    /// Total genuine-drift CAS rebuilds this run (W1) — `0` on an uncontended
    /// or idempotent run.
    pub cas_retries: u64,
    /// Per-DOI disagreements resolved this run (empty when sources agreed).
    pub conflicts: Vec<RetractionConflictReport>,
}

impl RetractionReport {
    /// Folds the ingest-crate [`RetractionApplyReport`] into the CLI seam,
    /// carrying `events_parsed` + `sources` provenance the apply report (which
    /// only sees MATCHED events) cannot know.
    pub(crate) fn from_apply(
        apply: RetractionApplyReport,
        events_parsed: u64,
        sources: Vec<String>,
    ) -> Self {
        RetractionReport {
            events_parsed,
            sources,
            events_matched: apply.events_matched,
            notices_minted: apply.notices_minted,
            edges_minted: apply.edges_minted,
            veracity_writes: apply.veracity_writes,
            structural_windows_closed: apply.structural_windows_closed,
            veracity_windows_closed: apply.veracity_windows_closed,
            facts_recorded: apply.facts_recorded,
            scopes_applied: apply.scopes_applied,
            unmatched: apply.unmatched,
            skipped_out_of_scope: apply.skipped_out_of_scope,
            skipped_idempotent: apply.skipped_idempotent,
            forward_blocked: apply
                .forward_blocked
                .into_iter()
                .map(|f| RetractionForwardConflictReport {
                    doi: f.doi,
                    node_id: f.node_id,
                    head_snapshot: f.head_snapshot,
                    target_snapshot: f.target_snapshot,
                })
                .collect(),
            working_band_blocked: apply
                .working_band_blocked
                .into_iter()
                .map(|w| RetractionWorkingBandConflictReport {
                    doi: w.doi,
                    node_id: w.node_id,
                    head_snapshot: w.head_snapshot,
                })
                .collect(),
            working_band_refused: apply
                .working_band_refused
                .into_iter()
                .map(|w| RetractionWorkingBandRefusalReport {
                    doi: w.doi,
                    node_id: w.node_id,
                    // Verbatim: truncating or summarizing here destroys the remedy
                    // tail, which is the whole reason the entry is not count-only.
                    detail: w.detail,
                })
                .collect(),
            notice_collisions: apply
                .notice_collisions
                .into_iter()
                .map(|c| RetractionNoticeCollisionReport {
                    doi: c.doi,
                    node_id: c.node_id,
                    found_kind: c.found_kind,
                })
                .collect(),
            retry_exhausted: apply
                .retry_exhausted
                .into_iter()
                .map(|e| RetractionExhaustionReport {
                    doi: e.doi,
                    node_id: e.node_id,
                    attempts: e.attempts,
                })
                .collect(),
            cas_retries: apply.cas_retries,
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
pub async fn run(env: &common::HostEnv, args: RetractionArgs) -> anyhow::Result<RetractionReport> {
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

    let storage = common::open_storage(env).await?;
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

    let apply = apply_retractions(&storage, &events, snapshot, retrieved_at, &artifact)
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
/// sources. Sequential per DOI (small caller-supplied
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
/// fact as the observation time (storage mints no hidden clock).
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
    use hylla_storage_sqlite::SqliteStorage;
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

    /// Writes a config TOML pointing at a real on-disk SQLite db so `run` and a
    /// read-back handle share ONE database, then seeds a `doc.Doc` paper root
    /// bound to `doi` at committed band 1.
    async fn seed_bound_paper(db_path: &std::path::Path, seg: &str, doi: &str) -> SqliteStorage {
        let storage = SqliteStorage::open_local(
            db_path.to_str().unwrap(),
            hylla_model::GraphRole::Corpus,
            None,
        )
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            axes: hylla_test_support::fixtures::fixture_axes(),
            enrichment: None,
        };
        Storage::apply(
            &storage,
            ChangeSet {
                scope: scope.clone(),
                position: hylla_test_support::fixtures::fixture_position(),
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
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .unwrap();
        Storage::record_doi_binding(&storage, doi, &scope, &paper_id(seg))
            .await
            .unwrap();
        storage
    }

    /// A sandbox data root whose `storage` row places the corpus at `db_path`:
    /// the row moves the corpus only, so `settings.db` stays in the sandbox.
    /// The caller holds the root for as long as the test runs: nothing removes
    /// it at process exit.
    async fn config_for(db_path: &std::path::Path) -> (tempfile::TempDir, common::HostEnv) {
        let dir = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        hylla_settings::SettingsDb::open(&root.join("settings.db"))
            .await
            .expect("open settings.db")
            .setting_set(
                hylla_config::STORAGE_ROW,
                &serde_json::json!({"db_path": db_path.to_str().unwrap()}),
            )
            .await
            .expect("write the storage row");
        (dir, common::HostEnv::with_data_dir(&root))
    }

    #[test]
    fn a_sandbox_data_root_leaves_nothing_behind() {
        for test in [
            "rw_csv_run_applies_veracity_and_reports_real_counts",
            "conflicts_and_unmatched_are_surfaced_in_the_report",
            "no_source_selected_is_fail_loud",
            "query_doi_without_live_is_fail_loud",
        ] {
            let left = hylla_test_support::tmp_leak::left_in_tmp(
                &format!("cmd::retraction::tests::{test}"),
                false,
            );
            assert_eq!(
                left,
                Vec::<String>::new(),
                "{test}: a data root outlived it"
            );
        }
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
        let (_data, cfg) = config_for(&db).await;

        let report = run(&cfg, args("github.com/hylla-io/retraction-cli", Some(csv)))
            .await
            .expect("retraction run");

        assert_eq!(report.events_parsed, 1);
        assert_eq!(report.events_matched, 1);
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(report.notices_minted, 1);
        assert_eq!(report.facts_recorded, 1);
        assert_eq!(
            report.veracity_windows_closed, 1,
            "the paper's band-1 window closed by the veracity leg"
        );
        assert_eq!(
            report.structural_windows_closed, 0,
            "a fresh notice mint closes no structural window"
        );
        assert!(report.unmatched.is_empty());
        assert!(report.conflicts.is_empty());

        // Veracity actually landed on the paper HEAD.
        let storage =
            SqliteStorage::open_local(db.to_str().unwrap(), hylla_model::GraphRole::Corpus, None)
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
        let (_data, cfg) = config_for(&db).await;

        let report = run(&cfg, args("github.com/hylla-io/retraction-cli", Some(csv)))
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
        let (_data, cfg) = config_for(&dir.path().join("db.sqlite3")).await;
        let err = run(&cfg, args("github.com/hylla-io/x", None))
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
        let (_data, cfg) = config_for(&dir.path().join("db.sqlite3")).await;
        let mut a = args("github.com/hylla-io/x", None);
        a.query_dois = vec!["10.1/x".to_string()];
        let err = run(&cfg, a)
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
            structural_windows_closed: 0,
            veracity_windows_closed: 1,
            facts_recorded: 2,
            scopes_applied: 1,
            unmatched: vec!["10.9999/unbound.z".to_string()],
            skipped_out_of_scope: vec!["10.5555/elsewhere.q".to_string()],
            skipped_idempotent: Vec::new(),
            forward_blocked: Vec::new(),
            working_band_blocked: Vec::new(),
            working_band_refused: Vec::new(),
            notice_collisions: Vec::new(),
            retry_exhausted: Vec::new(),
            cas_retries: 0,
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
