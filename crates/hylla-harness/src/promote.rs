//! Transcript promotion to `audit.db` + crash-safe idempotency (INV-213).
//!
//! A finished run's rundir transcript is the ground-truth tool-call stream; it must land in the
//! durable [`audit.db`](hylla_audit) BEFORE the isolated rundir is GC'd, and the promotion must
//! survive a crash at any point. The ordering this module enforces:
//!
//! 1. **fsync the transcript** — the verbatim audit provenance is on stable storage. Done while
//!    [`SeededRunDir`]'s Drop-GC is still ARMED, so a failure here GCs the tree cleanly.
//! 2. **write a promotion-pending marker** (`promotion.pending`) ATOMICALLY (tmp+fsync+rename)
//!    into the rundir — the durable "this run owes a promotion" intent, carrying the FULL promote
//!    payload so recovery needs no re-parse of harness-specific stdout. Atomic rename ⇒ never a
//!    torn marker. This is done BEFORE disarming Drop, so there is never a window where the tree
//!    is both un-GC'd-on-drop AND markerless.
//! 3. **disarm the Drop-GC** ([`SeededRunDir::into_kept`]) — only now that the marker is durable;
//!    from here a fallible return RETAINS the tree for recovery.
//! 4. **`promote_if_absent`** — idempotent ingest (a re-drive is a no-op, never a PK failure).
//! 5. **GC the rundir** in ONE op — removing the tree removes the marker with it (no separate
//!    clear step that a crash could leak as a markerless dir).
//!
//! A crash after (2) leaves the marker present ⇒ the rundir is NOT GC'd (a real `kill -9` never
//! runs Drop anyway); the next startup's [`recover_pending_promotions`] re-drives the
//! (idempotent) promotion and GCs. A crash BEFORE the marker is durable either GCs cleanly (a
//! normal early return, Drop still armed) or leaves an unpromoted markerless tree (a `kill -9` in
//! the irreducible first-write window) — never a half-promoted or silently-lost audit trail.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use hylla_audit::{AuditDb, AuditError, Contribution, PromoteReport, RunMeta, ToolCallRecord};

use crate::outcome::RunEvent;
use crate::rundir::SeededRunDir;

/// Marker filename dropped into the rundir root while a promotion is owed. Its
/// mere presence (not its absence) is the crash signal recovery scans for.
const MARKER_NAME: &str = "promotion.pending";

/// Typed promotion/recovery failures — one variant per fallible step so callers
/// branch on kind, never string-match (HYLLA.md §8).
#[derive(Debug, Error)]
pub enum PromoteError {
    /// fsync of the transcript, or a marker read/write/remove, failed.
    #[error("promotion io at {path}: {source}")]
    Io {
        /// The path whose fs op failed.
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A promotion-pending marker on disk could not be (de)serialized — the run's
    /// promote payload is unreadable, so recovery cannot proceed. Surfaced
    /// fail-loud rather than silently dropping an owed audit trail.
    #[error("promotion marker at {path} is corrupt: {source}")]
    Marker {
        /// The marker path that failed to (de)serialize.
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    /// The underlying `audit.db` promote failed.
    #[error("audit promote for run {run_id} failed: {source}")]
    Audit {
        /// The run whose promotion failed.
        run_id: String,
        #[source]
        source: AuditError,
    },
}

/// Outcome of one startup recovery sweep: EVERY rundir that recovered PLUS EVERY
/// per-dir failure — nothing silently dropped (SPEC §1.1.22 NO SILENT CAPS). A
/// corrupt/failed marker for one run must neither abort the sweep NOR hide the
/// runs that DID recover, so the caller receives both lists and decides policy
/// (log, alert, re-drive). Returning only the first error (and discarding the
/// recovered set) would silently lose already-promoted-and-GC'd runs from the
/// record and bury every failure after the first — a silent recovery the
/// module contract forbids.
#[derive(Debug)]
pub struct RecoveryReport {
    /// Every rundir recovered this sweep — `(run_id, promote report)`, scan order.
    pub recovered: Vec<(String, PromoteReport)>,
    /// Every per-dir failure (corrupt marker, audit error, tree-removal io,
    /// non-utf8 rundir) — ALL surfaced, not just the first. Empty ⇒ clean sweep.
    pub errors: Vec<PromoteError>,
}

/// The durable promote payload persisted in the rundir marker. Carrying the fully
/// resolved [`RunMeta`] + tool-call stream + contributions (not just a pointer to
/// the raw transcript) keeps recovery decoupled from harness-specific stdout
/// re-parsing: startup deserializes this and re-drives `promote_if_absent`
/// directly. The transcript stays as fsync'd provenance (its xxHash64 is in
/// `run.transcript_xxh64`).
#[derive(Debug, Serialize, Deserialize)]
struct PromotionMarker {
    run: RunMeta,
    tool_calls: Vec<ToolCallRecord>,
    contributions: Vec<Contribution>,
}

/// Extract the audit tool-call stream from a normalized [`RunEvent`] slice: one
/// [`ToolCallRecord`] per [`RunEvent::ToolCall`], `seq`-ordered by stream
/// position, paired with its later [`RunEvent::ToolResult`] (matched by call id)
/// for `result_digest` / `result_bytes` / `is_error`. A call with no result yet
/// (crashed mid-tool) still records — never dropped (fail-loud); its result
/// fields read empty. The row count therefore equals the transcript's tool-call
/// count — INV-213 says the FULL stream persists.
///
/// `base_ts_ms` stamps every record: the normalized stream carries no per-event
/// wall clock, so audit ordering is by `seq` (exact) and `ts_ms` is the coarse
/// run-start anchor — documented, not a silent fudge.
fn tool_calls_from_events(events: &[RunEvent], base_ts_ms: i64) -> Vec<ToolCallRecord> {
    // First pass: index results by their originating call id.
    let mut results: HashMap<&str, (&serde_json::Value, bool)> = HashMap::new();
    for ev in events {
        if let RunEvent::ToolResult {
            id,
            output,
            is_error,
        } = ev
        {
            results.insert(id.as_str(), (output, *is_error));
        }
    }

    let mut out = Vec::new();
    let mut seq: i64 = 0;
    for ev in events {
        if let RunEvent::ToolCall { id, name, input } = ev {
            let (result_digest, result_bytes, is_error) = match results.get(id.as_str()) {
                Some((output, err)) => {
                    let bytes = output.to_string();
                    (digest(&bytes), bytes.len() as i64, *err)
                }
                None => (String::new(), 0, false),
            };
            out.push(ToolCallRecord {
                seq,
                ts_ms: base_ts_ms,
                tool_name: name.clone(),
                args_json: input.to_string(),
                result_digest,
                result_bytes,
                is_error,
            });
            seq += 1;
        }
    }
    out
}

/// Non-cryptographic content digest (std SipHash via [`std::hash::DefaultHasher`],
/// hex `u64`) of a tool result payload. This is a change/dedup fingerprint for the
/// audit trail — NOT a security hash and NOT the payload itself (only its digest +
/// byte length are stored, per [`ToolCallRecord`]). Kept dep-free deliberately.
fn digest(s: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Promote a COMPLETED run's transcript into `audit.db`, then GC its rundir —
/// durable-before-delete, crash-idempotent (see module docs for the 4-step
/// ordering). `events` is the run's normalized stream (from the spawn engine /
/// H5 parsers); `run` + `contributions` are the caller-resolved audit metadata.
///
/// Consumes `dir`: on success its tree is removed; on any error the tree (with
/// its fsync'd transcript + pending marker) is retained for [`recover_pending_promotions`].
///
/// # Errors
/// [`PromoteError::Io`] (transcript fsync / marker fs op), [`PromoteError::Marker`]
/// (serialize), or [`PromoteError::Audit`] (`audit.db` promote).
pub async fn promote_on_completion(
    audit: &AuditDb,
    dir: SeededRunDir,
    run: RunMeta,
    contributions: Vec<Contribution>,
    events: &[RunEvent],
) -> Result<PromoteReport, PromoteError> {
    // Non-consuming path reads: `dir` stays owned (Drop-GC still ARMED) through the
    // durable-marker write below, so any failure BEFORE the marker is durable GCs
    // the tree cleanly — no stranded markerless leak, no half-promoted state.
    let root = dir.root().to_path_buf();
    let transcript = dir.transcript();

    // (1) Durable transcript provenance (the verbatim audit source). fsync while
    // Drop is armed: a failure here Drop-GCs the tree — nothing owed, nothing lost
    // beyond an unpromotable transcript (which was never yet promised to audit.db).
    fsync_file(&transcript).await?;

    // (2) Durable promotion-pending marker carrying the FULL promote payload —
    // written atomically (tmp+fsync+rename, see `write_marker`) so a crash mid-write
    // never leaves a torn marker. This is the owed-promotion signal; it MUST become
    // durable BEFORE the Drop-GC is disarmed, so there is never a window where the
    // tree is both un-GC'd-on-drop AND markerless (the AC2 sub-window bug).
    let tool_calls = tool_calls_from_events(events, run.started_ms);
    let run_id = run.run_id.clone();
    let marker = PromotionMarker {
        run,
        tool_calls,
        contributions,
    };
    let marker_path = root.join(MARKER_NAME);
    write_marker(&marker_path, &marker).await?;

    // (3) Marker is durable ⇒ disarm the Drop-GC. From here a fallible return
    // RETAINS the tree (marker + transcript) so `recover_pending_promotions`
    // re-drives the idempotent promotion on next startup.
    let _kept = dir.into_kept();

    // (4) Idempotent promote — a re-drive after a crash is a no-op, never a PK fail.
    let report = audit
        .promote_if_absent(&marker.run, &marker.tool_calls, &marker.contributions)
        .await
        .map_err(|source| PromoteError::Audit {
            run_id: run_id.clone(),
            source,
        })?;

    // (5) Promotion durable in audit.db ⇒ GC the whole tree in ONE op. Removing the
    // tree also removes the marker, so there is no "marker cleared but tree still
    // present" window that a crash could leak as a markerless dir (the old two-step
    // remove_path→remove_tree gap). A crash mid-removal at worst leaves the marker
    // in place ⇒ recovery re-drives an idempotent no-op + re-GCs.
    remove_tree(&root).await?;
    Ok(report)
}

/// Startup crash recovery: scan `<base>/runs/*/` for uncleared promotion markers
/// (a crash between promote-completion and rundir GC) and, for each, re-drive the
/// idempotent promotion, clear the marker, and GC the rundir. Returns a
/// [`RecoveryReport`] carrying EVERY recovered `(run_id, report)` AND EVERY per-dir
/// failure — NO SILENT recovery (SPEC §1.1.22): a partial sweep never discards the
/// runs that DID land nor buries failures past the first.
///
/// A missing `<base>/runs` dir (nothing ran yet) recovers nothing — an empty report.
/// Rundirs WITHOUT a marker are untouched (out of scope: a mid-run crash left no
/// completed transcript to promote).
///
/// Per-dir isolation: one rundir's failure (a corrupt marker, an audit error, a
/// non-utf8 path) does NOT abort recovery of the OTHERS — every dir is attempted and
/// its outcome recorded into [`RecoveryReport::recovered`] or [`RecoveryReport::errors`].
/// So one torn/corrupt marker cannot wedge recovery of every other pending run on
/// startup (the old `?`-in-loop aborted the whole scan), and the caller sees the
/// full picture rather than the first-error-only view that hid the rest.
///
/// # Errors
/// Only a whole-scan failure aborts fail-loud with [`PromoteError::Io`] (the `runs`
/// dir cannot be opened or its stream cannot be advanced — no entries left to read).
/// Per-dir failures are collected into the returned report, not raised here.
pub async fn recover_pending_promotions(
    audit: &AuditDb,
    base: &Utf8Path,
) -> Result<RecoveryReport, PromoteError> {
    let runs_dir = base.join("runs");
    let mut entries = match tokio::fs::read_dir(runs_dir.as_std_path()).await {
        Ok(entries) => entries,
        // Nothing ran yet — no runs dir means no pending promotions.
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RecoveryReport {
                recovered: Vec::new(),
                errors: Vec::new(),
            });
        }
        Err(source) => {
            return Err(PromoteError::Io {
                path: runs_dir,
                source,
            });
        }
    };

    let mut recovered = Vec::new();
    // Accumulate EVERY per-dir failure (not just the first) alongside the recovered
    // runs: a single bad marker must neither block the other pending runs from
    // recovering nor hide either the recovered set or the later errors.
    let mut errors = Vec::new();
    loop {
        // A dir-scan failure itself is unrecoverable (no more entries to read), so
        // it still aborts fail-loud — distinct from a per-dir promote/marker failure.
        let entry = entries
            .next_entry()
            .await
            .map_err(|source| PromoteError::Io {
                path: runs_dir.clone(),
                source,
            })?;
        let Some(entry) = entry else { break };
        // A non-utf8 rundir path is a per-dir defect, not a scan-abort: record it
        // and keep sweeping the rest (consistent with the corrupt-marker path).
        let root = match Utf8PathBuf::from_path_buf(entry.path()) {
            Ok(root) => root,
            Err(p) => {
                errors.push(PromoteError::Io {
                    path: runs_dir.clone(),
                    source: std::io::Error::other(format!("non-utf8 rundir path: {}", p.display())),
                });
                continue;
            }
        };
        match recover_one(audit, &root).await {
            Ok(Some(item)) => recovered.push(item),
            // No marker ⇒ nothing owed for this rundir; left untouched.
            Ok(None) => {}
            Err(err) => errors.push(err),
        }
    }
    Ok(RecoveryReport { recovered, errors })
}

/// Recover a SINGLE rundir: read its marker (absent ⇒ `Ok(None)`, nothing owed),
/// re-drive the idempotent promotion, then GC the whole tree (which removes the
/// marker with it — no separate clear step to leak a markerless dir). A corrupt
/// marker is fail-loud [`PromoteError::Marker`], never silently skipped.
async fn recover_one(
    audit: &AuditDb,
    root: &Utf8Path,
) -> Result<Option<(String, PromoteReport)>, PromoteError> {
    let marker_path = root.join(MARKER_NAME);
    let bytes = match tokio::fs::read(marker_path.as_std_path()).await {
        Ok(bytes) => bytes,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(PromoteError::Io {
                path: marker_path,
                source,
            });
        }
    };
    let marker: PromotionMarker =
        serde_json::from_slice(&bytes).map_err(|source| PromoteError::Marker {
            path: marker_path.clone(),
            source,
        })?;

    let report = audit
        .promote_if_absent(&marker.run, &marker.tool_calls, &marker.contributions)
        .await
        .map_err(|source| PromoteError::Audit {
            run_id: marker.run.run_id.clone(),
            source,
        })?;
    // Single-op tree removal (marker included) — no clear→GC gap to leak.
    remove_tree(root).await?;
    Ok(Some((marker.run.run_id, report)))
}

/// Atomically write the promotion-pending marker: serialize → write a sibling
/// `<name>.tmp` → fsync its data → `rename` it onto the final path → fsync the
/// parent dir. The `rename` is the atomic swap-in, so a crash mid-write leaves at
/// most a stale `.tmp` (ignored by recovery, which reads only the exact marker
/// name) and NEVER a torn/half-written marker that recovery would hard-fail on.
/// fsyncs make both the data and the dirent durable across a crash.
async fn write_marker(path: &Utf8Path, marker: &PromotionMarker) -> Result<(), PromoteError> {
    let bytes = serde_json::to_vec(marker).map_err(|source| PromoteError::Marker {
        path: path.to_path_buf(),
        source,
    })?;
    let tmp = Utf8PathBuf::from(format!("{path}.tmp"));
    tokio::fs::write(tmp.as_std_path(), &bytes)
        .await
        .map_err(|source| PromoteError::Io {
            path: tmp.clone(),
            source,
        })?;
    fsync_file(&tmp).await?;
    tokio::fs::rename(tmp.as_std_path(), path.as_std_path())
        .await
        .map_err(|source| PromoteError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if let Some(parent) = path.parent() {
        fsync_dir(parent)?;
    }
    Ok(())
}

/// fsync a file's data to stable storage (opened write-append; no bytes written —
/// this is a pure `sync_all`).
async fn fsync_file(path: &Utf8Path) -> Result<(), PromoteError> {
    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .append(true)
        .open(path.as_std_path())
        .await
        .map_err(|source| PromoteError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    file.sync_all().await.map_err(|source| PromoteError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// fsync a directory's own metadata so a just-created/removed dirent is durable
/// (POSIX: open the dir as a fd, `sync_all`). Short blocking syscall run inline.
fn fsync_dir(path: &Utf8Path) -> Result<(), PromoteError> {
    let file = std::fs::File::open(path.as_std_path()).map_err(|source| PromoteError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    file.sync_all().map_err(|source| PromoteError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Remove the whole rundir tree after a successful promotion (marker removed with
/// it — the owed-promotion signal and the tree vanish in one op, no clear→GC gap).
///
/// NotFound-tolerant: startup recovery running CONCURRENTLY with an in-flight
/// completion may both (idempotently) promote the SAME run, then race this removal —
/// the loser finds the tree already gone. The post-condition (tree absent for a
/// promoted run) is satisfied either way, so an already-removed tree is SUCCESS, not
/// a spurious [`PromoteError::Io`] on a run that in fact completed cleanly.
async fn remove_tree(root: &Utf8Path) -> Result<(), PromoteError> {
    match tokio::fs::remove_dir_all(root.as_std_path()).await {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(PromoteError::Io {
            path: root.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{ClaudeJsonParser, CodexJsonlParser};
    use crate::rundir::RunDir;
    use crate::spawn::LineParser;

    /// A VERBATIM `codex exec --json` capture (codex-cli 0.153.4) — provenance in
    /// `tests/fixtures/PROVENANCE.md`. A real capture cannot drift from what codex
    /// emits the way a hand-written stream can; it can only go stale, visibly.
    const CODEX_TOOLS_FIXTURE: &str = include_str!("../tests/fixtures/codex_jsonl_tools.jsonl");

    /// Count of fixture lines whose TOP-LEVEL `type` is `item.started` — computed,
    /// never a literal and never a list of item kinds, so a capture that later
    /// gains a new codex tool kind is covered by construction.
    fn fixture_item_started_lines() -> usize {
        CODEX_TOOLS_FIXTURE
            .lines()
            .filter(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .and_then(|v| {
                        v.get("type")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned)
                    })
                    .as_deref()
                    == Some("item.started")
            })
            .count()
    }

    /// ORACLE, observed at the layer that writes audit rows: a codex stream
    /// promotes exactly one [`ToolCallRecord`] per `item.started` line, and every
    /// one of them is PAIRED — non-empty `result_digest`, non-zero `result_bytes`
    /// — which only an `item.completed` carrying the same id, ordered after its
    /// call, can produce. Before this mapping a codex run promoted ZERO rows.
    #[test]
    fn codex_tool_items_promote_one_paired_row_per_item_started() {
        let expected = fixture_item_started_lines();
        assert!(expected > 0, "fixture must carry item.started lines");

        let mut p = CodexJsonlParser::default();
        for line in CODEX_TOOLS_FIXTURE.lines() {
            p.push_line(line);
        }
        let events = p.finalize(Some(0), 1).events;
        let rows = tool_calls_from_events(&events, 100);

        assert_eq!(rows.len(), expected, "one audit row per item.started");
        for row in &rows {
            assert!(
                !row.result_digest.is_empty(),
                "{} unpaired: empty digest",
                row.tool_name
            );
            assert!(
                row.result_bytes > 0,
                "{} unpaired: zero result bytes",
                row.tool_name
            );
            assert!(
                !row.is_error,
                "{} is a successful capture item",
                row.tool_name
            );
        }
    }

    fn base() -> (tempfile::TempDir, Utf8PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8 tempdir");
        (tmp, base)
    }

    fn run_meta(run_id: &str, started_ms: i64) -> RunMeta {
        RunMeta {
            run_id: run_id.to_owned(),
            workflow_id: Some("wf1".to_owned()),
            agent_id: "a1".to_owned(),
            run_kind: "enrichment".to_owned(),
            step_key: Some("s1".to_owned()),
            harness: "claude".to_owned(),
            model: "opus".to_owned(),
            started_ms,
            ended_ms: Some(started_ms + 10),
            outcome: "ok".to_owned(),
            usage_json: "{}".to_owned(),
            transcript_xxh64: "0".to_owned(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: Some("wf-run-1".to_owned()),
            output_bytes: Some(0),
        }
    }

    /// A real claude stream-json transcript fixture with TWO tool calls (paired
    /// results), folded through the real [`ClaudeJsonParser`] — no mock parser.
    fn claude_fixture_events() -> Vec<RunEvent> {
        let lines = [
            r#"{"type":"system","subtype":"init","session_id":"s","model":"opus","mcp_servers":[]}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"hylla_skill_x","input":{"q":"a"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"hylla_gdd_edit","input":{"path":"x.rs"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"boom","is_error":true}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"done"}"#,
        ];
        let mut p = ClaudeJsonParser::default();
        let mut events = Vec::new();
        for l in lines {
            events.extend(p.parse_line(l));
        }
        events
    }

    async fn audit() -> AuditDb {
        AuditDb::open_in_memory().await.expect("audit open")
    }

    /// AC1: a completed run promotes; audit tool_call rows == the transcript's
    /// tool-call count, extracted via the REAL parser. Marker cleared + tree GC'd.
    #[tokio::test]
    async fn completed_run_promotes_row_count_equals_transcript_tool_calls() {
        let (_tmp, base) = base();
        let db = audit().await;
        let seeded = RunDir::new(&base, "w6a-ok").seed().await.expect("seed");
        let root = seeded.root().to_path_buf();
        tokio::fs::write(seeded.transcript().as_std_path(), b"raw stdout\n")
            .await
            .expect("write transcript");

        let events = claude_fixture_events();
        let n_tool_calls = events
            .iter()
            .filter(|e| matches!(e, RunEvent::ToolCall { .. }))
            .count();
        assert_eq!(n_tool_calls, 2, "fixture has two tool calls");

        let report =
            promote_on_completion(&db, seeded, run_meta("w6a-ok", 100), Vec::new(), &events)
                .await
                .expect("promote");
        assert_eq!(report.tool_calls_written, 2);

        // Rows in audit.db == transcript tool-call count, is_error preserved.
        let calls = db.tool_calls("w6a-ok", None).await.expect("calls");
        assert_eq!(calls.items.len(), 2);
        assert_eq!(calls.items[0].tool_name, "hylla_skill_x");
        assert!(!calls.items[0].is_error);
        assert!(calls.items[1].is_error, "t2 result was is_error=true");

        // Marker cleared + rundir GC'd on the clean path.
        assert!(!root.exists(), "rundir must be GC'd after promotion");
    }

    /// AC2: crash between completion and promotion — simulate by writing the
    /// marker + fsyncing the transcript, then NOT clearing (kill). The rundir is
    /// NOT GC'd; recovery re-drives the promotion (idempotent) and completes GC.
    #[tokio::test]
    async fn crash_before_clear_retries_on_startup_no_double_rows() {
        let (_tmp, base) = base();
        let db = audit().await;
        let seeded = RunDir::new(&base, "w6a-crash").seed().await.expect("seed");
        let root = seeded.root().to_path_buf();
        tokio::fs::write(seeded.transcript().as_std_path(), b"raw\n")
            .await
            .expect("write transcript");

        // Simulate the crash window: disarm Drop, fsync transcript, write marker,
        // promote — but DIE before clearing the marker / GC'ing the tree.
        let kept = seeded.into_kept();
        let events = claude_fixture_events();
        let tool_calls = tool_calls_from_events(&events, 100);
        let marker = PromotionMarker {
            run: run_meta("w6a-crash", 100),
            tool_calls,
            contributions: Vec::new(),
        };
        fsync_file(&kept.transcript()).await.expect("fsync");
        let marker_path = root.join(MARKER_NAME);
        write_marker(&marker_path, &marker).await.expect("marker");
        db.promote_if_absent(&marker.run, &marker.tool_calls, &[])
            .await
            .expect("first promote");
        // <-- crash here: marker present, tree intact.
        assert!(root.exists(), "rundir NOT GC'd while marker present");
        assert!(marker_path.exists(), "marker uncleared after crash");

        // Startup recovery: idempotent re-promote + clear + GC.
        let report = recover_pending_promotions(&db, &base)
            .await
            .expect("recover");
        assert!(report.errors.is_empty(), "clean sweep: {:?}", report.errors);
        assert_eq!(report.recovered.len(), 1);
        assert_eq!(report.recovered[0].0, "w6a-crash");

        // No double rows despite two promote drives.
        let calls = db.tool_calls("w6a-crash", None).await.expect("calls");
        assert_eq!(calls.items.len(), 2, "no dup rows after retry");
        assert!(!root.exists(), "rundir GC'd after recovery");
    }

    /// AC3: an orphaned/reaped run promotes its PARTIAL transcript (a tool call
    /// with no result) with outcome=orphaned; the record is still written.
    #[tokio::test]
    async fn orphaned_run_promotes_partial_transcript() {
        let (_tmp, base) = base();
        let db = audit().await;
        let seeded = RunDir::new(&base, "w6a-orphan").seed().await.expect("seed");
        tokio::fs::write(seeded.transcript().as_std_path(), b"partial\n")
            .await
            .expect("write transcript");

        // Partial stream: a tool_use with NO matching tool_result (reaped mid-call).
        let mut p = ClaudeJsonParser::default();
        let mut events = Vec::new();
        events.extend(p.parse_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"hylla_skill_x","input":{}}]}}"#,
        ));

        let mut meta = run_meta("w6a-orphan", 100);
        meta.outcome = "orphaned".to_owned();
        let report = promote_on_completion(&db, seeded, meta, Vec::new(), &events)
            .await
            .expect("promote partial");
        assert_eq!(report.tool_calls_written, 1, "partial call still recorded");

        let got = db.run("w6a-orphan").await.expect("q").expect("some");
        assert_eq!(got.outcome, "orphaned");
        let calls = db.tool_calls("w6a-orphan", None).await.expect("calls");
        assert_eq!(calls.items.len(), 1);
        assert!(!calls.items[0].is_error, "no result ⇒ default non-error");
        assert_eq!(calls.items[0].result_bytes, 0, "no result payload");
    }

    /// AC4: recovery over a dir with NO marker is a no-op; a marker-only dir
    /// recovers exactly once. Also proves the durable-before-delete ordering: the
    /// tree survives (marker present) until recovery clears it.
    #[tokio::test]
    async fn recovery_skips_unmarked_and_processes_marked_once() {
        let (_tmp, base) = base();
        let db = audit().await;

        // Unmarked, completed-and-GC'd-elsewhere style dir: seed, no marker.
        let unmarked = RunDir::new(&base, "w6a-unmarked")
            .seed()
            .await
            .expect("seed");
        let unmarked_root = unmarked.into_kept(); // keep it around, no marker.

        // Marked dir owed a promotion.
        let marked = RunDir::new(&base, "w6a-marked").seed().await.expect("seed");
        let marked_root = marked.root().to_path_buf();
        let events = claude_fixture_events();
        let marker = PromotionMarker {
            run: run_meta("w6a-marked", 100),
            tool_calls: tool_calls_from_events(&events, 100),
            contributions: Vec::new(),
        };
        write_marker(&marked_root.join(MARKER_NAME), &marker)
            .await
            .expect("marker");
        let _keep = marked.into_kept();

        let report = recover_pending_promotions(&db, &base)
            .await
            .expect("recover");
        assert!(report.errors.is_empty(), "clean sweep: {:?}", report.errors);
        assert_eq!(report.recovered.len(), 1, "only the marked dir recovers");
        assert_eq!(report.recovered[0].0, "w6a-marked");
        assert!(!marked_root.exists(), "marked dir GC'd");
        assert!(
            unmarked_root.root().exists(),
            "unmarked dir untouched by recovery"
        );

        // Second recovery pass: nothing left owed.
        let again = recover_pending_promotions(&db, &base)
            .await
            .expect("recover2");
        assert!(
            again.recovered.is_empty(),
            "idempotent — no marker left to process"
        );
        assert!(again.errors.is_empty(), "clean: {:?}", again.errors);
    }

    /// One corrupt marker must NOT wedge recovery of OTHER pending runs (per-dir
    /// isolation) AND must NOT hide the runs that DID recover: a good marker
    /// alongside a corrupt one is still promoted + GC'd, and the corrupt-marker
    /// error is surfaced in the report's `errors` (not raised — which would discard
    /// the recovered set — and not first-error-only). This locks the MODERATE fix:
    /// the sweep reports BOTH lists, no silent recovery.
    #[tokio::test]
    async fn corrupt_marker_does_not_block_other_recoveries() {
        let (_tmp, base) = base();
        let db = audit().await;

        // A good, recoverable run.
        let good = RunDir::new(&base, "w6a-good").seed().await.expect("seed");
        let good_root = good.root().to_path_buf();
        let events = claude_fixture_events();
        let marker = PromotionMarker {
            run: run_meta("w6a-good", 100),
            tool_calls: tool_calls_from_events(&events, 100),
            contributions: Vec::new(),
        };
        write_marker(&good_root.join(MARKER_NAME), &marker)
            .await
            .expect("good marker");
        let _keep_good = good.into_kept();

        // A corrupt marker in a different rundir.
        let bad = RunDir::new(&base, "w6a-bad").seed().await.expect("seed");
        let bad_root = bad.into_kept();
        tokio::fs::write(
            bad_root.root().join(MARKER_NAME).as_std_path(),
            b"{not json",
        )
        .await
        .expect("write corrupt marker");

        let report = recover_pending_promotions(&db, &base)
            .await
            .expect("sweep completes; per-dir errors ride in the report, not raised");
        // Corrupt marker surfaced in errors — never silently dropped, never aborting.
        assert_eq!(
            report.errors.len(),
            1,
            "corrupt marker surfaced: {:?}",
            report.errors
        );
        assert!(
            matches!(report.errors[0], PromoteError::Marker { .. }),
            "got {:?}",
            report.errors[0]
        );
        // The good run is reported recovered — NOT discarded by the error path.
        assert_eq!(report.recovered.len(), 1, "good run reported recovered");
        assert_eq!(report.recovered[0].0, "w6a-good");

        // The GOOD run was recovered despite the corrupt sibling: rows landed + its
        // tree GC'd; the corrupt dir is left in place for inspection.
        let calls = db.tool_calls("w6a-good", None).await.expect("calls");
        assert_eq!(
            calls.items.len(),
            2,
            "good run recovered past corrupt sibling"
        );
        assert!(!good_root.exists(), "good rundir GC'd");
        assert!(
            bad_root.root().exists(),
            "corrupt rundir left for inspection"
        );
    }

    /// A corrupt marker is surfaced fail-loud in the report's `errors` as a
    /// [`PromoteError::Marker`], never silently skipped (an owed audit trail must
    /// not vanish) — the sweep itself still completes `Ok`.
    #[tokio::test]
    async fn corrupt_marker_is_fail_loud() {
        let (_tmp, base) = base();
        let db = audit().await;
        let seeded = RunDir::new(&base, "w6a-corrupt")
            .seed()
            .await
            .expect("seed");
        let root = seeded.into_kept();
        tokio::fs::write(root.root().join(MARKER_NAME).as_std_path(), b"{not json")
            .await
            .expect("write corrupt marker");

        let report = recover_pending_promotions(&db, &base)
            .await
            .expect("sweep completes; corrupt marker rides in the report's errors");
        assert!(report.recovered.is_empty(), "nothing recoverable");
        assert_eq!(report.errors.len(), 1, "corrupt marker surfaced fail-loud");
        assert!(
            matches!(report.errors[0], PromoteError::Marker { .. }),
            "got {:?}",
            report.errors[0]
        );
    }

    /// NIT lock: `remove_tree` on an already-absent tree is SUCCESS, not a spurious
    /// [`PromoteError::Io`]. Models the concurrent recovery ∥ completion race where
    /// both idempotently promote the SAME run then race the GC — the loser finds the
    /// tree gone but the post-condition (promoted run's tree absent) already holds.
    #[tokio::test]
    async fn remove_tree_absent_is_success() {
        let (_tmp, base) = base();
        let missing = base.join("never-existed");
        remove_tree(&missing)
            .await
            .expect("absent tree removal is a no-op success, not an Io error");
    }
}
