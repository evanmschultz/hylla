//! `LibsqlStorage::apply` — the sole write primitive, with real
//! window-closing.
//!
//! Every node/edge write goes through the same two-step identity-triple
//! upsert: (1) close any still-open row sharing this identity but an
//! earlier `version_start` (an `UPDATE ... SET version_end = ...` that never
//! deletes the row — the closed row physically remains, which is what makes
//! `as_of` reads possible later), then (2) insert the new row (or,
//! if a row already exists at exactly this `version_start`, update it in
//! place — a re-apply of the same version is idempotent, not a new history
//! entry). Both steps for every node/edge in the batch, plus any
//! `evict_file_paths` closes, run inside ONE libsql transaction so the whole
//! `ChangeSet` lands atomically or not at all (SPEC "the sole atomic write
//! primitive" ruling).

use hylla_model::{
    ApplyReport, ChangeSet, ConfidenceTier, Edge, Enrichment, EnrichmentStatus, Locator, Node,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{CasExpectation, CasIntent};
use libsql::{Transaction, TransactionBehavior};

use crate::{LibsqlError, LibsqlStorage, scope_columns};

/// Bounded retry budget for `apply_cas` on transient lock contention
/// (`SQLITE_BUSY`/`SQLITE_LOCKED`) — each attempt runs on a FRESH transaction
/// (SPEC §6.7.6.2 "retry on a fresh transaction, never reuse a rolled-back
/// handle, bounded"). Small: the embedded store is single-writer, so real
/// contention is brief; an unbounded loop would mask a genuine deadlock.
const CAS_BUSY_MAX_ATTEMPTS: u32 = 8;

/// `true` for a libsql error that a fresh-transaction retry can plausibly
/// clear: SQLite `SQLITE_BUSY` (5) / `SQLITE_LOCKED` (6). Every other failure
/// is deterministic and re-running it only burns the budget.
fn is_retryable_lock(err: &LibsqlError) -> bool {
    matches!(err, LibsqlError::Backend(libsql::Error::SqliteFailure(code, _)) if *code == 5 || *code == 6)
}

/// Renders a [`ConfidenceTier`] as the string stored in the `edges.
/// confidence_tier` column — matches the wire form
/// [`ConfidenceTier`]'s own `SCREAMING_SNAKE_CASE` serde rename, so a value
/// read back and JSON-serialized elsewhere is byte-identical to what is
/// stored here.
fn confidence_tier_str(tier: ConfidenceTier) -> &'static str {
    match tier {
        ConfidenceTier::Extracted => "EXTRACTED",
        ConfidenceTier::Inferred => "INFERRED",
        ConfidenceTier::Ambiguous => "AMBIGUOUS",
    }
}

/// Renders an [`EnrichmentStatus`] as the string stored in the promoted
/// `nodes.enrichment_status` column — byte-identical to the value's own
/// `snake_case` serde rename inside `enrichment_json`, so the queryable
/// column and the lossless blob never disagree on the wire spelling.
fn enrichment_status_str(status: EnrichmentStatus) -> &'static str {
    match status {
        EnrichmentStatus::Enriched => "enriched",
        EnrichmentStatus::EnrichmentIneligible => "enrichment_ineligible",
    }
}

impl LibsqlStorage {
    /// Applies `cs` atomically: every node/edge upsert and every file
    /// eviction in the batch lands, or none of it does.
    ///
    /// # Errors
    /// - [`LibsqlError::Validation`] if any node/edge in `cs` fails its own
    ///   validation (checked BEFORE any write, so a failure here guarantees
    ///   zero writes happened).
    /// - [`LibsqlError::ScopeMismatch`] if a node/edge declares a `scope`
    ///   different from `cs.scope`.
    /// - [`LibsqlError::EvictionRequiresVersion`] if `evict_file_paths` is
    ///   non-empty but the batch carries no nodes/edges to derive a write
    ///   version from.
    /// - [`LibsqlError::Backend`]/[`LibsqlError::Json`] on a libsql or
    ///   locator/enrichment serialization failure — the transaction is
    ///   dropped without committing, rolling back any partial work.
    pub async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, LibsqlError> {
        let batch_version = validate_batch(&cs)?;
        reject_working_band(&cs)?;
        let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        let windows_closed =
            write_batch(&tx, &cs, scope_kind, artifact_id, branch, batch_version).await?;

        let mut report = ApplyReport::for_changeset(&cs);
        report.windows_closed = windows_closed;

        tx.commit().await?;
        Ok(report)
    }

    /// The GDD graph-leg compare-and-set write (SPEC §6.7.6.2): applies `cs`
    /// only if `expect`'s node still matches its open row on BOTH
    /// `version_start` (monotonic lineage — closes ABA) AND `region_hash`
    /// (content anchor). The gate ([`cas_gate`]) and the batch write
    /// ([`write_batch`]) share ONE `BEGIN IMMEDIATE` transaction, so the write
    /// lock the transaction holds forbids any concurrent commit from slipping
    /// between the predicate check and the row mutation (single-writer TOCTOU
    /// closure). A failed predicate is a LOUD [`LibsqlError::CasDrift`] with
    /// zero writes — never the silent 0-rows no-op SPEC §6.7.6.2 forbids.
    ///
    /// Enrichment channel: `hylla_submit_summary` writes enrichment IN PLACE
    /// at the node's SAME `version_start` (§1.1.24's ratified
    /// enrichment-in-place), which the version/region gate cannot see. So the
    /// batch's `enrichment` fields are NOT trusted from the caller's
    /// (possibly stale) read — [`graft_open_carryforward`] re-reads every batch
    /// node's currently-open enrichment AND `veracity` INSIDE this same
    /// transaction and carries them forward, making "structural re-ingest never
    /// touches enrichment or veracity" hold at commit time, not merely at read
    /// time. A concurrent summary submit or veracity write is therefore never
    /// silently reverted (lost update).
    ///
    /// Intent ([`CasExpectation::intent`]): `Structural` (default) is the GDD
    /// re-ingest above. `VeracityWrite` (§14.4 external-fact path) flips two
    /// things — the gate keys on `version_start` ALONE (the target is a
    /// locator-less paper root with no `region_hash`), and the graft KEEPS the
    /// caller's `veracity` for `expect.node_id` (that caller IS the authority),
    /// while still grafting enrichment + every sibling's veracity forward.
    ///
    /// # Errors
    /// - [`LibsqlError::CasDrift`] if `expect`'s node has no open row, drifted
    ///   its `version_start`, or drifted its `region_hash`.
    /// - Every error [`LibsqlStorage::apply`] can raise (validation, scope,
    ///   version, backend), plus [`LibsqlError::Backend`] if transient lock
    ///   contention outlives [`CAS_BUSY_MAX_ATTEMPTS`] fresh-transaction
    ///   retries.
    pub async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, LibsqlError> {
        let mut cs = cs;
        let batch_version = validate_batch(&cs)?;

        // The CAS is single-node structural re-ingest: the batch MUST carry
        // the node it gates, or the expectation is meaningless (fail-loud
        // rather than silently CAS one node while writing an unrelated batch).
        if !cs.nodes.iter().any(|n| n.core.id == expect.node_id) {
            return Err(LibsqlError::CasDrift {
                id: expect.node_id,
                detail: "changeset does not contain the CAS-expected node".to_string(),
            });
        }

        let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);

        // Bounded fresh-transaction retry on transient lock contention only —
        // a `CasDrift`/validation/backend error is deterministic and returns
        // immediately.
        let mut attempt: u32 = 0;
        loop {
            attempt += 1;
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .await?;

            match cas_gate(&tx, scope_kind, artifact_id, branch, &expect).await {
                Ok(()) => {}
                Err(e) if is_retryable_lock(&e) && attempt < CAS_BUSY_MAX_ATTEMPTS => {
                    drop(tx);
                    continue;
                }
                Err(e) => return Err(e),
            }

            // Same-transaction enrichment+veracity graft (see the method doc):
            // the open rows read here are pinned by this IMMEDIATE transaction's
            // write lock, so a concurrent in-place summary submit / veracity
            // write either happened-before (and is carried forward) or
            // serializes after this whole CAS write. Re-run on every retry
            // attempt — each fresh transaction sees fresh state.
            match graft_open_carryforward(
                &tx,
                scope_kind,
                artifact_id,
                branch,
                &mut cs.nodes,
                &expect,
            )
            .await
            {
                Ok(()) => {}
                Err(e) if is_retryable_lock(&e) && attempt < CAS_BUSY_MAX_ATTEMPTS => {
                    drop(tx);
                    continue;
                }
                Err(e) => return Err(e),
            }

            let windows_closed =
                match write_batch(&tx, &cs, scope_kind, artifact_id, branch, batch_version).await {
                    Ok(n) => n,
                    Err(e) if is_retryable_lock(&e) && attempt < CAS_BUSY_MAX_ATTEMPTS => {
                        drop(tx);
                        continue;
                    }
                    Err(e) => return Err(e),
                };

            let mut report = ApplyReport::for_changeset(&cs);
            report.windows_closed = windows_closed;

            match tx.commit().await {
                Ok(()) => return Ok(report),
                Err(e) => {
                    let err = LibsqlError::Backend(e);
                    if is_retryable_lock(&err) && attempt < CAS_BUSY_MAX_ATTEMPTS {
                        continue;
                    }
                    return Err(err);
                }
            }
        }
    }
}

#[cfg(test)]
impl LibsqlStorage {
    /// TEST-ONLY fixture seed: runs `cs` through the SAME `write_batch` column
    /// path + window-close as [`LibsqlStorage::apply`] but WITHOUT the public
    /// working-band guard ([`reject_working_band`]), so a test can construct
    /// pre-existing GDD working-band rows — the crashed/abandoned-session
    /// residue the guard forbids production writers from ever creating. Rows
    /// land byte-identically to `apply`; only the guard is skipped. Never
    /// compiled into the shipping adapter.
    pub(crate) async fn seed_raw(&self, cs: ChangeSet) -> Result<(), LibsqlError> {
        let batch_version = validate_batch(&cs)?;
        let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        write_batch(&tx, &cs, scope_kind, artifact_id, branch, batch_version).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// `true` when `s` lands in a GDD *working band* — at or above band 1
/// (`>= SCALE`) AND off a committed `SCALE` boundary (`% SCALE != 0`). This is
/// BYTE-IDENTICAL to `reconcile_working_band`'s destroy predicate
/// ([`crate::reconcile`]): a general `apply()` write landing here would be
/// silently swept by the next ingest. Legacy RAW sub-`SCALE` band-0 snapshots
/// (`Snapshot::new(1..)`, the MCP/fe-api ingest paths) are committed content,
/// NOT working residue, and are deliberately EXCLUDED — the two guards must
/// never disagree or reconcile would delete rows `apply` accepted.
fn is_gdd_working_band(s: Snapshot) -> bool {
    let v = s.value();
    v >= Snapshot::SCALE && v % Snapshot::SCALE != 0
}

/// Rejects a [`ChangeSet`] (the GENERAL, non-GDD write unit) whose any
/// node/edge `version_start` lands in a GDD working band — the systemic guard
/// that closes the raw-`+1` mint class (F1): such a row is exactly what the
/// next ingest's `reconcile_working_band` DESTROYS, so accepting it is silent
/// data loss. Working-band writes are legitimate ONLY through
/// `advance_working`/`promote_working` (the GDD leg), never `apply`. Checked
/// BEFORE any write, so a rejection guarantees zero writes.
///
/// NOT applied to `apply_cas`: that is the GDD graph-leg CAS primitive and its
/// working-band writes are the legitimate edit path this guard exempts.
///
/// # Errors
/// [`LibsqlError::WorkingBandApply`] carrying the first offending
/// `version_start`.
fn reject_working_band(cs: &ChangeSet) -> Result<(), LibsqlError> {
    let offender = cs
        .nodes
        .iter()
        .map(|n| n.version.version_start)
        .chain(cs.edges.iter().map(|e| e.version.version_start))
        .find(|s| is_gdd_working_band(*s));
    if let Some(s) = offender {
        return Err(LibsqlError::WorkingBandApply {
            version_start: s.value(),
        });
    }
    Ok(())
}

/// Validates `cs` and derives the version this batch writes at — the shared
/// pre-transaction checks of [`LibsqlStorage::apply`] and
/// [`LibsqlStorage::apply_cas`]. Returns the batch write version (`None` only
/// for an empty batch, which the eviction guard already rejects when it would
/// matter).
///
/// # Errors
/// - [`LibsqlError::Validation`] if `cs` fails its own validation.
/// - [`LibsqlError::ScopeMismatch`] if any node/edge declares a foreign scope.
/// - [`LibsqlError::EvictionRequiresVersion`] if evictions carry no version.
fn validate_batch(cs: &ChangeSet) -> Result<Option<Snapshot>, LibsqlError> {
    cs.validate()?;

    for node in &cs.nodes {
        if node.core.scope != cs.scope {
            return Err(LibsqlError::ScopeMismatch {
                expected: cs.scope.clone(),
                actual: node.core.scope.clone(),
            });
        }
    }
    for edge in &cs.edges {
        if edge.scope != cs.scope {
            return Err(LibsqlError::ScopeMismatch {
                expected: cs.scope.clone(),
                actual: edge.scope.clone(),
            });
        }
    }

    // The version this batch writes at, derived from its own content — an
    // eviction with no accompanying nodes/edges has no version to close prior
    // windows at, so it is rejected rather than guessed.
    let batch_version: Option<Snapshot> = cs
        .nodes
        .iter()
        .map(|n| n.version.version_start)
        .chain(cs.edges.iter().map(|e| e.version.version_start))
        .max();

    if !cs.evict_file_paths.is_empty() && batch_version.is_none() {
        return Err(LibsqlError::EvictionRequiresVersion);
    }
    Ok(batch_version)
}

/// The transactional body shared by [`LibsqlStorage::apply`] and
/// [`LibsqlStorage::apply_cas`]: runs `cs`'s evictions, node upserts, and edge
/// upserts against `tx` (which the caller opened `IMMEDIATE` and commits).
/// Returns the total number of version windows this batch closed.
///
/// # Errors
/// [`LibsqlError::Snapshot`] on a backward write, [`LibsqlError::Backend`]/
/// [`LibsqlError::Json`] on a libsql or serialization failure.
async fn write_batch(
    tx: &Transaction,
    cs: &ChangeSet,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    batch_version: Option<Snapshot>,
) -> Result<u64, LibsqlError> {
    let mut windows_closed: u64 = 0;

    // Evictions run first: closing every still-open node under an evicted
    // path before any of this batch's own nodes are inserted, so a re-ingest
    // that both evicts and re-adds nodes for the same path never has its own
    // new rows swept up by the eviction.
    if let Some(version) = batch_version {
        for path in &cs.evict_file_paths {
            let closed = tx
                .execute(
                    "UPDATE nodes SET version_end = ?1
                     WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                       AND file_path = ?5 AND version_end IS NULL",
                    (
                        version.value(),
                        scope_kind,
                        artifact_id,
                        branch,
                        path.as_str(),
                    ),
                )
                .await?;
            windows_closed += closed;
        }
    }

    for node in &cs.nodes {
        windows_closed += apply_node(tx, scope_kind, artifact_id, branch, node).await?;
    }
    for edge in &cs.edges {
        windows_closed += apply_edge(tx, scope_kind, artifact_id, branch, edge).await?;
    }

    Ok(windows_closed)
}

/// Replaces every batch node's `enrichment` (and, under [`CasIntent::Structural`],
/// its `veracity`) with its identity's CURRENTLY open-row values, read inside the
/// caller's `IMMEDIATE` transaction — the [`LibsqlStorage::apply_cas`] graft that
/// keeps a concurrent in-place `hylla_submit_summary` (same `version_start`,
/// invisible to the CAS gate) or a prior veracity write from being clobbered by a
/// batch built from a stale read.
///
/// `veracity` is grafted for the SAME reason as `enrichment`: a STRUCTURAL
/// re-ingest node carries no external-fact weight, so upserting it unguarded
/// would silently NULL a durable value the open row held (lost update). The ONE
/// exception is the [`CasIntent::VeracityWrite`] target (`expect.node_id` under
/// that intent): that caller IS the veracity authority, so its supplied value is
/// KEPT — grafting the open row's veracity over it would revert the very write
/// this call exists to make. Enrichment is ALWAYS grafted (both intents), and a
/// node with no open row (freshly minted in this batch) keeps whatever the caller
/// supplied.
///
/// # Errors
/// [`LibsqlError::Backend`]/[`LibsqlError::Json`] on a libsql or
/// enrichment-deserialization failure.
async fn graft_open_carryforward(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    nodes: &mut [Node],
    expect: &CasExpectation,
) -> Result<(), LibsqlError> {
    for node in nodes {
        // The one node whose caller-supplied veracity is authoritative: the
        // VeracityWrite target. Every other node (siblings, or ANY node under
        // Structural intent) grafts the open row's veracity forward.
        let keep_caller_veracity =
            matches!(expect.intent, CasIntent::VeracityWrite) && node.core.id == expect.node_id;

        let mut rows = tx
            .query(
                "SELECT enrichment_json, veracity FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND version_end IS NULL",
                (scope_kind, artifact_id, branch, node.core.id.as_str()),
            )
            .await?;
        let Some(row) = rows.next().await? else {
            continue;
        };
        let enrichment_json: Option<String> = row.get(0)?;
        node.enrichment = enrichment_json
            .as_deref()
            .map(serde_json::from_str::<Enrichment>)
            .transpose()?;
        if !keep_caller_veracity {
            // f64→f32 narrow, mirroring `row_to_node` hydration; a stored value
            // is already range-validated so it round-trips without a re-check.
            let veracity: Option<f64> = row.get(1)?;
            node.core.veracity = veracity.map(|v| v as f32);
        }
    }
    Ok(())
}

/// The compare-and-set predicate (SPEC §6.7.6.2), run inside the same
/// `IMMEDIATE` transaction as the write it gates. Reads the node's single
/// currently-open row and asserts it still matches `expect` on BOTH
/// `version_start` (§3.1.2 monotonic lineage — this is what closes ABA, since
/// content A→B→A restores `region_hash` but never `version_start`) AND
/// `region_hash` (content anchor, §6.7.6.1). Any mismatch — or a missing /
/// duplicated open row — is a LOUD [`LibsqlError::CasDrift`], never a silent
/// no-op.
///
/// `region_hash` lives inside the `locator_json` blob (not its own column),
/// so it is compared in-code after deserializing the stored locator rather
/// than as a raw `WHERE region_hash = ?` clause; inside `IMMEDIATE` (write
/// lock held) this read-then-compare is race-free, exactly as SPEC §6.7.6.2's
/// index-key-uniqueness argument guarantees for the `WHERE`-predicate form.
///
/// # Errors
/// [`LibsqlError::CasDrift`] on drift; [`LibsqlError::Backend`]/
/// [`LibsqlError::Json`] on a libsql or locator-deserialization failure.
async fn cas_gate(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    expect: &CasExpectation,
) -> Result<(), LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT version_start, locator_json FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND version_end IS NULL",
            (scope_kind, artifact_id, branch, expect.node_id.as_str()),
        )
        .await?;

    let Some(row) = rows.next().await? else {
        return Err(LibsqlError::CasDrift {
            id: expect.node_id.clone(),
            detail: "no open row for node identity (evicted or never ingested)".to_string(),
        });
    };
    let open_start: i64 = row.get(0)?;
    let locator_json: Option<String> = row.get(1)?;

    // Exactly-one-open-row is the crate's own identity invariant; a second
    // open row means corrupt lineage, surfaced loudly rather than silently
    // CAS-ing against an arbitrary one.
    if rows.next().await?.is_some() {
        return Err(LibsqlError::CasDrift {
            id: expect.node_id.clone(),
            detail: "multiple open rows for identity (corrupt version lineage)".to_string(),
        });
    }

    if open_start != expect.expected_version_start.value() {
        return Err(LibsqlError::CasDrift {
            id: expect.node_id.clone(),
            detail: format!(
                "version_start expected {} but open row is {} (concurrent write / ABA)",
                expect.expected_version_start.value(),
                open_start
            ),
        });
    }

    // VeracityWrite (§14.4): the target is a locator-less paper root, so there is
    // NO region_hash to anchor — `version_start` (checked above) IS the whole CAS.
    // Returning here BEFORE the locator requirement is what lets a paper root pass
    // a gate the Structural arm would reject for "no locator".
    if matches!(expect.intent, CasIntent::VeracityWrite) {
        return Ok(());
    }

    let Some(json) = locator_json else {
        return Err(LibsqlError::CasDrift {
            id: expect.node_id.clone(),
            detail: "open row has no locator (not byte-addressable) to anchor a CAS against"
                .to_string(),
        });
    };
    let locator: Locator = serde_json::from_str(&json)?;
    if locator.region_hash != expect.expected_region_hash {
        return Err(LibsqlError::CasDrift {
            id: expect.node_id.clone(),
            detail: format!(
                "region_hash expected {} but open row is {} (concurrent edit to this node)",
                expect.expected_region_hash.as_str(),
                locator.region_hash.as_str()
            ),
        });
    }

    Ok(())
}

/// Closes any open prior window for `node`'s identity, then upserts its row
/// at its own `version_start`. Returns how many rows the close step
/// affected (0 or 1 — an identity has at most one open row at a time).
async fn apply_node(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node: &Node,
) -> Result<u64, LibsqlError> {
    let node_id = node.core.id.as_str();
    let new_start = node.version.version_start.value();

    let closed =
        close_open_node_window(tx, scope_kind, artifact_id, branch, node_id, new_start).await?;

    let file_path = node
        .core
        .locator
        .as_ref()
        .map(|l| l.file_path.as_str().to_string());
    let locator_json = node
        .core
        .locator
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let enrichment_json = node
        .enrichment
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    // Promoted queryable projections of the enrichment record — written from
    // the same `Option<Enrichment>` as `enrichment_json` (their source of
    // truth) so a filter over these columns can never disagree with the blob.
    let enrichment_status = node
        .enrichment
        .as_ref()
        .map(|e| enrichment_status_str(e.status));
    let review_due = node.enrichment.as_ref().map(|e| i64::from(e.review_due));
    let review_pass = node.enrichment.as_ref().map(|e| i64::from(e.review_pass));
    let version_end = node.version.version_end.map(Snapshot::value);
    let content = node.core.content.clone();
    // Durable external-fact weight (DL-33 OQ1); `None` stores SQL NULL — the
    // truthful "no fact asserted" legacy value, never a fabricated number.
    let veracity = node.core.veracity.map(f64::from);

    tx.execute(
        "INSERT INTO nodes
            (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
             locator_json, version_start, version_end, enrichment_json,
             enrichment_status, review_due, review_pass, content, veracity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT (scope_kind, artifact_id, branch, node_id, version_start) DO UPDATE SET
            kind = excluded.kind,
            name = excluded.name,
            file_path = excluded.file_path,
            locator_json = excluded.locator_json,
            version_end = excluded.version_end,
            enrichment_json = excluded.enrichment_json,
            enrichment_status = excluded.enrichment_status,
            review_due = excluded.review_due,
            review_pass = excluded.review_pass,
            content = excluded.content,
            veracity = excluded.veracity",
        (
            scope_kind,
            artifact_id,
            branch,
            node_id,
            node.core.kind.as_str(),
            node.core.name.as_str(),
            file_path,
            locator_json,
            new_start,
            version_end,
            enrichment_json,
            enrichment_status,
            review_due,
            review_pass,
            content,
            veracity,
        ),
    )
    .await?;

    Ok(closed)
}

/// Closes any open prior window for `edge`'s identity, then upserts its row
/// at its own `version_start`. See [`apply_node`] for the shared shape.
async fn apply_edge(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
) -> Result<u64, LibsqlError> {
    let from_id = edge.from.as_str();
    let to_id = edge.to.as_str();
    let edge_family = edge.edge_family.as_str();
    // Empty-string sentinel encodes `relation_kind = None` (contains /
    // defines_value_of). Stored NOT NULL so it participates in the identity
    // PRIMARY KEY — a NULL there would be treated as distinct per row by
    // SQLite and break forward-only window-closing for non-depends_on edges.
    let relation_kind = edge.relation_kind.as_deref().unwrap_or("");
    let new_start = edge.version.version_start.value();

    let closed = close_open_edge_window(
        tx,
        scope_kind,
        artifact_id,
        branch,
        from_id,
        to_id,
        edge_family,
        relation_kind,
        new_start,
    )
    .await?;

    let version_end = edge.version.version_end.map(Snapshot::value);
    // Durable external-fact weight (DL-33 OQ2). The field exists NOW so the
    // column + wire shape are fixed, but production code leaves it `None`
    // (stored SQL NULL) until EG1 — round-tripped faithfully regardless.
    let veracity = edge.veracity.map(f64::from);

    tx.execute(
        "INSERT INTO edges
            (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
             algo_provenance, confidence, confidence_tier, veracity, version_start, version_end)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
         DO UPDATE SET
            algo_provenance = excluded.algo_provenance,
            confidence = excluded.confidence,
            confidence_tier = excluded.confidence_tier,
            veracity = excluded.veracity,
            version_end = excluded.version_end",
        (
            scope_kind,
            artifact_id,
            branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
            edge.algo_provenance.as_str(),
            f64::from(edge.confidence),
            confidence_tier_str(edge.confidence_tier),
            veracity,
            new_start,
            version_end,
        ),
    )
    .await?;

    Ok(closed)
}

/// Looks up the single open row (if any) for a node identity and, when the
/// new write is strictly forward of it, closes it. Returns 0/1 closed rows.
///
/// This performs the forward-only check EXPLICITLY (via
/// [`SnapshotWindow::close`], the domain model's own guard) rather than
/// relying on a `WHERE version_start < ?1` filter on the `UPDATE` — that
/// filter alone silently no-ops (0 rows affected, no error) on a backward or
/// duplicate write, leaving the stale row open and letting the unconditional
/// `INSERT` that follows create a SECOND open row for the same identity,
/// which corrupts the crate's own "at most one open row per identity"
/// invariant that real `as_of` reads depend on. Looking the open row
/// up first lets a backward write fail loudly with [`LibsqlError::Snapshot`]
/// instead.
///
/// # Errors
/// [`LibsqlError::Snapshot`] if an open row exists whose `version_start` is
/// not strictly less than `new_start` (i.e. the write is backward or, if
/// truly a duplicate of the SAME `version_start`, is left untouched here and
/// handled by the caller's `ON CONFLICT` upsert instead of being treated as
/// a window close).
#[allow(clippy::too_many_arguments)]
async fn close_open_node_window(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &str,
    new_start: i64,
) -> Result<u64, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT version_start FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND version_end IS NULL",
            (scope_kind, artifact_id, branch, node_id),
        )
        .await?;

    let Some(row) = rows.next().await? else {
        // No prior open row for this identity — nothing to close.
        return Ok(0);
    };
    let open_start: i64 = row.get(0)?;

    if open_start == new_start {
        // A re-apply of the SAME version is idempotent in-place via the
        // caller's `ON CONFLICT` upsert, not a window close.
        return Ok(0);
    }

    // Enforce forward-only via the domain model's own guard — never a raw
    // comparison re-derived here.
    SnapshotWindow::open(Snapshot::new(open_start)).close(Snapshot::new(new_start))?;

    tx.execute(
        "UPDATE nodes SET version_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
           AND version_start = ?6 AND version_end IS NULL",
        (
            new_start,
            scope_kind,
            artifact_id,
            branch,
            node_id,
            open_start,
        ),
    )
    .await?;

    Ok(1)
}

/// Edge counterpart of [`close_open_node_window`] — identical shape, keyed
/// on the edge identity tuple `(from_id, to_id, edge_family, relation_kind)`
/// instead of a single `node_id`. See that function's doc comment for why the
/// open row is looked up and validated explicitly rather than relying on a
/// raw `<` filter.
///
/// # Errors
/// [`LibsqlError::Snapshot`] under the same condition as
/// [`close_open_node_window`].
#[allow(clippy::too_many_arguments)]
async fn close_open_edge_window(
    tx: &libsql::Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    from_id: &str,
    to_id: &str,
    edge_family: &str,
    relation_kind: &str,
    new_start: i64,
) -> Result<u64, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT version_start FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND version_end IS NULL",
            (
                scope_kind,
                artifact_id,
                branch,
                from_id,
                to_id,
                edge_family,
                relation_kind,
            ),
        )
        .await?;

    let Some(row) = rows.next().await? else {
        return Ok(0);
    };
    let open_start: i64 = row.get(0)?;

    if open_start == new_start {
        return Ok(0);
    }

    SnapshotWindow::open(Snapshot::new(open_start)).close(Snapshot::new(new_start))?;

    tx.execute(
        "UPDATE edges SET version_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
           AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
           AND version_start = ?9 AND version_end IS NULL",
        (
            new_start,
            scope_kind,
            artifact_id,
            branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
            open_start,
        ),
    )
    .await?;

    Ok(1)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, Enrichment, EnrichmentStatus, NodeCore, NodeIdBuilder, Scope, SnapshotWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node_at(version_start: i64) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("thing").build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: "thing".into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(version_start)),
            enrichment: None,
        }
    }

    fn changeset_with(nodes: Vec<Node>) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        }
    }

    /// F1 SYSTEMIC GUARD: a `ChangeSet` (the general, non-GDD write unit)
    /// carrying a `version_start` in a GDD working band (`>= SCALE`, off a
    /// committed boundary — here `committed(1) + 1 = N*SCALE + 1`) is rejected
    /// LOUD and typed, with ZERO writes. It is precisely the residue
    /// `reconcile_working_band` would sweep, so accepting it is silent data
    /// loss; working-band writes go through `advance_working`/`promote_working`.
    #[tokio::test]
    async fn apply_rejects_a_working_band_version_start() {
        let storage = store().await;
        let working = Snapshot::committed(1).unwrap().value() + 1;
        let err = storage
            .apply(changeset_with(vec![node_at(working)]))
            .await
            .expect_err("working-band ChangeSet must be rejected");
        assert!(
            matches!(err, LibsqlError::WorkingBandApply { version_start } if version_start == working),
            "typed WorkingBandApply carrying the offender, got {err:?}"
        );
        // Zero writes: the guard runs before the transaction opens.
        let mut rows = storage
            .conn
            .query("SELECT COUNT(*) FROM nodes", ())
            .await
            .expect("count query");
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0, "rejected apply performed no writes");
    }

    /// The guard EXEMPTS committed writes: a `ChangeSet` on a committed `SCALE`
    /// boundary (`% SCALE == 0`) applies normally. Paired with the existing
    /// raw-band-0 tests (`node_at(1)`/`node_at(2)`, which the guard's `>= SCALE`
    /// clause also passes), this proves the general write path is unregressed.
    #[tokio::test]
    async fn apply_accepts_a_committed_boundary_version_start() {
        let storage = store().await;
        let committed = Snapshot::committed(2).unwrap().value();
        let report = storage
            .apply(changeset_with(vec![node_at(committed)]))
            .await
            .expect("committed-boundary apply succeeds");
        assert_eq!(report.nodes_written, 1);
    }

    /// The acceptance test this unit exists for: apply twice at increasing
    /// versions for the same node identity, and confirm BOTH rows are
    /// physically present afterward — the first with a closed window, the
    /// second still open. This is what "real time-travel, not a Go-MVP-style
    /// version_end column nobody ever writes" means concretely.
    #[tokio::test]
    async fn second_apply_closes_the_first_rows_window_and_both_rows_survive() {
        let storage = store().await;

        let report1 = storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("first apply");
        assert_eq!(report1.nodes_written, 1);
        assert_eq!(report1.windows_closed, 0);

        let report2 = storage
            .apply(changeset_with(vec![node_at(2)]))
            .await
            .expect("second apply");
        assert_eq!(report2.nodes_written, 1);
        assert_eq!(report2.windows_closed, 1);

        let mut rows = storage
            .conn
            .query(
                "SELECT version_start, version_end FROM nodes
                 WHERE node_id = ?1 ORDER BY version_start",
                [NodeIdBuilder::new(&artifact())
                    .segment("thing")
                    .build()
                    .as_str()],
            )
            .await
            .expect("query rows");

        let first = rows.next().await.unwrap().expect("first row present");
        let first_start: i64 = first.get(0).unwrap();
        let first_end: Option<i64> = first.get(1).unwrap();
        assert_eq!(first_start, 1);
        assert_eq!(
            first_end,
            Some(2),
            "first row's window must be closed at v2"
        );

        let second = rows.next().await.unwrap().expect("second row present");
        let second_start: i64 = second.get(0).unwrap();
        let second_end: Option<i64> = second.get(1).unwrap();
        assert_eq!(second_start, 2);
        assert_eq!(second_end, None, "second row must still be open (HEAD)");

        assert!(
            rows.next().await.unwrap().is_none(),
            "exactly two rows total"
        );
    }

    #[tokio::test]
    async fn reapplying_the_same_version_updates_in_place_not_a_new_row() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .unwrap();

        let mut repeat = node_at(1);
        repeat.core.name = "renamed".into();
        let report = storage
            .apply(changeset_with(vec![repeat]))
            .await
            .expect("re-apply same version");
        assert_eq!(
            report.windows_closed, 0,
            "same version_start is not a prior window"
        );

        let mut rows = storage
            .conn
            .query("SELECT name FROM nodes", ())
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("one row");
        let name: String = row.get(0).unwrap();
        assert_eq!(name, "renamed");
        assert!(
            rows.next().await.unwrap().is_none(),
            "still exactly one row"
        );
    }

    /// Regression test for the adversarial-QA finding: applying a node at
    /// `version_start=5` (opening a row), then applying the SAME identity at
    /// `version_start=2` (backward) must be REJECTED with
    /// `LibsqlError::Snapshot`, and must leave exactly the original open row
    /// in place — never a second, simultaneously-open row for one identity.
    #[tokio::test]
    async fn backward_version_write_is_rejected_and_does_not_open_a_second_row() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![node_at(5)]))
            .await
            .expect("first apply opens v5");

        let err = storage
            .apply(changeset_with(vec![node_at(2)]))
            .await
            .expect_err("backward write must be rejected");
        assert!(
            matches!(err, LibsqlError::Snapshot(_)),
            "expected LibsqlError::Snapshot, got {err:?}"
        );

        let mut rows = storage
            .conn
            .query(
                "SELECT version_start, version_end FROM nodes WHERE node_id = ?1",
                [NodeIdBuilder::new(&artifact())
                    .segment("thing")
                    .build()
                    .as_str()],
            )
            .await
            .expect("query rows");

        let only = rows
            .next()
            .await
            .unwrap()
            .expect("exactly one row survives");
        let start: i64 = only.get(0).unwrap();
        let end: Option<i64> = only.get(1).unwrap();
        assert_eq!(start, 5, "the original v5 row must be untouched");
        assert_eq!(end, None, "the original v5 row must still be open");
        assert!(
            rows.next().await.unwrap().is_none(),
            "no second row was created by the rejected backward write"
        );

        // A subsequent FORWARD write still succeeds and closes v5 normally —
        // proving the rejection above did not corrupt state for later valid
        // writes.
        let report = storage
            .apply(changeset_with(vec![node_at(10)]))
            .await
            .expect("forward apply after a rejected backward write");
        assert_eq!(report.windows_closed, 1);
    }

    #[tokio::test]
    async fn scope_mismatch_between_node_and_changeset_is_rejected() {
        let storage = store().await;
        let other = ArtifactRef::new("github.com/me/other", "main").unwrap();
        let mut node = node_at(1);
        node.core.scope = Scope::Artifact(other);

        let err = storage.apply(changeset_with(vec![node])).await.unwrap_err();
        assert!(matches!(err, LibsqlError::ScopeMismatch { .. }));
    }

    #[tokio::test]
    async fn eviction_without_any_content_is_rejected() {
        let storage = store().await;
        let mut cs = changeset_with(vec![]);
        cs.evict_file_paths.push("src/old.rs".into());

        let err = storage.apply(cs).await.unwrap_err();
        assert!(matches!(err, LibsqlError::EvictionRequiresVersion));
    }

    #[tokio::test]
    async fn invalid_node_fails_validation_before_any_write() {
        let storage = store().await;
        let mut bad = node_at(1);
        bad.core.name = Default::default();

        let err = storage.apply(changeset_with(vec![bad])).await.unwrap_err();
        assert!(matches!(err, LibsqlError::Validation(_)));

        let mut rows = storage.conn.query("SELECT * FROM nodes", ()).await.unwrap();
        assert!(
            rows.next().await.unwrap().is_none(),
            "zero writes on validation failure"
        );
    }

    /// Wt1 AC1: node `veracity` round-trips through real libsql for the full
    /// boundary set `Some(0.0)`/`Some(0.5)`/`None` — reads hydrate EXACTLY what
    /// was written (`Some(0.0)` is a real asserted zero-fact, distinct from
    /// `None` = no fact). Each identity is distinct so all three coexist.
    #[tokio::test]
    async fn node_veracity_round_trips_some_and_none_through_libsql() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let cases = [
            ("verac_zero", Some(0.0f32)),
            ("verac_half", Some(0.5)),
            ("verac_none", None),
        ];

        let mut nodes = Vec::new();
        for (segment, veracity) in cases {
            let mut n = node_at(1);
            n.core.id = NodeIdBuilder::new(&artifact()).segment(segment).build();
            n.core.name = segment.into();
            n.core.veracity = veracity;
            nodes.push(n);
        }
        storage
            .apply(changeset_with(nodes))
            .await
            .expect("apply three veracity variants");

        for (segment, expected) in cases {
            let back = storage
                .get_node(
                    &scope,
                    &NodeIdBuilder::new(&artifact()).segment(segment).build(),
                )
                .await
                .expect("read back");
            assert_eq!(
                back.core.veracity, expected,
                "{segment}: veracity hydrates exactly"
            );
        }
    }

    /// Wt1 AC2: an out-of-range `Some` veracity is rejected typed with ZERO
    /// writes (validate-all-before-any-write) — never silently clamped.
    #[tokio::test]
    async fn out_of_range_veracity_is_rejected_before_any_write() {
        for bad in [1.5f32, -0.1] {
            let storage = store().await;
            let mut n = node_at(1);
            n.core.veracity = Some(bad);
            let err = storage
                .apply(changeset_with(vec![n]))
                .await
                .expect_err("out-of-range veracity must be rejected");
            assert!(
                matches!(err, LibsqlError::Validation(_)),
                "typed, got {err:?}"
            );
            let mut rows = storage
                .conn
                .query("SELECT COUNT(*) FROM nodes", ())
                .await
                .unwrap();
            let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(count, 0, "rejected apply wrote nothing for {bad}");
        }
    }

    /// Builds an enriched node under a distinct identity `segment`, carrying a
    /// fully-populated [`Enrichment`] record for round-trip / filter proofs.
    fn enriched_node(segment: &str, status: EnrichmentStatus, review_pass: u32) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: Some(Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: matches!(status, EnrichmentStatus::Enriched),
                last_reviewed_at: None,
                review_pass,
                status,
                summary: format!("grounded summary for {segment}"),
            }),
        }
    }

    /// ACCEPTANCE (U3): the promoted `enrichment_status` column filters at the
    /// storage layer — `WHERE enrichment_status = 'enriched'` returns ONLY the
    /// enriched node, never the ineligible one, without deserializing any
    /// blob. Proves the column is real, populated by `apply`, and selective.
    #[tokio::test]
    async fn where_enrichment_status_filters_correctly() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![
                enriched_node("enriched_fn", EnrichmentStatus::Enriched, 2),
                enriched_node("stub_fn", EnrichmentStatus::EnrichmentIneligible, 0),
            ]))
            .await
            .expect("apply two enriched nodes");

        let mut rows = storage
            .conn
            .query(
                "SELECT node_id, review_due, review_pass FROM nodes
                 WHERE enrichment_status = ?1",
                ["enriched"],
            )
            .await
            .expect("filter by enrichment_status");

        let row = rows
            .next()
            .await
            .unwrap()
            .expect("one enriched row matches");
        let node_id: String = row.get(0).unwrap();
        let review_due: i64 = row.get(1).unwrap();
        let review_pass: i64 = row.get(2).unwrap();
        assert!(
            node_id.ends_with("enriched_fn"),
            "matched the enriched node, got {node_id}"
        );
        assert_eq!(review_due, 1, "promoted review_due mirrors the record");
        assert_eq!(review_pass, 2, "promoted review_pass mirrors the record");
        assert!(
            rows.next().await.unwrap().is_none(),
            "the ineligible node must NOT match enrichment_status = 'enriched'"
        );

        // Symmetric proof the other bucket is also selectable.
        let mut ineligible = storage
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE enrichment_status = ?1",
                ["enrichment_ineligible"],
            )
            .await
            .expect("filter ineligible");
        let count: i64 = ineligible.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 1, "exactly the one ineligible node");
    }

    /// The full [`Enrichment`] struct survives an `apply` → `get_node` round
    /// trip byte-for-byte — the promoted columns are a redundant query
    /// surface, NOT a replacement, so hydration still comes losslessly from
    /// `enrichment_json` (summary prose, provenance, timestamps intact).
    #[tokio::test]
    async fn enrichment_round_trips_losslessly_through_storage() {
        let storage = store().await;
        let node = enriched_node("round_trip_fn", EnrichmentStatus::Enriched, 7);
        let expected = node.enrichment.clone();

        storage
            .apply(changeset_with(vec![node]))
            .await
            .expect("apply enriched node");

        let back = storage
            .get_node(
                &Scope::Artifact(artifact()),
                &NodeIdBuilder::new(&artifact())
                    .segment("round_trip_fn")
                    .build(),
            )
            .await
            .expect("read enriched node back");

        assert_eq!(
            back.enrichment, expected,
            "the whole Enrichment record must round-trip losslessly via enrichment_json"
        );
    }

    // --- SPEC §6.7.6.2 graph-leg CAS (`apply_cas`) --------------------------

    const REGION_A: &str = "aaaaaaaaaaaaaaaa";
    const REGION_B: &str = "bbbbbbbbbbbbbbbb";
    const FILE_HASH: &str = "cccccccccccccccc";

    /// A node carrying a real (parse-valid) locator so `apply_cas`'s gate has a
    /// stored `region_hash` to compare against — `node_at` above is locatorless.
    fn located_node(version_start: i64, region_hex: &str) -> Node {
        located_node_seg("located", version_start, region_hex)
    }

    /// [`located_node`] under an arbitrary identity segment, for multi-node
    /// CAS batches (edited node + sibling).
    fn located_node_seg(segment: &str, version_start: i64, region_hex: &str) -> Node {
        use hylla_model::HashHex;
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: Some(Locator {
                    file_path: "src/lib.rs".into(),
                    start_byte: 0,
                    end_byte: 10,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    region_hash: HashHex::parse(region_hex).unwrap(),
                    file_raw_hash: HashHex::parse(FILE_HASH).unwrap(),
                    file_norm_hash: HashHex::parse(FILE_HASH).unwrap(),
                }),
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(version_start)),
            enrichment: None,
        }
    }

    fn located_id() -> hylla_model::NodeId {
        NodeIdBuilder::new(&artifact()).segment("located").build()
    }

    fn expectation(version_start: i64, region_hex: &str) -> CasExpectation {
        use hylla_model::HashHex;
        CasExpectation {
            node_id: located_id(),
            expected_version_start: Snapshot::new(version_start),
            expected_region_hash: HashHex::parse(region_hex).unwrap(),
            intent: CasIntent::Structural,
        }
    }

    async fn open_row(storage: &LibsqlStorage) -> Node {
        storage
            .get_node(&Scope::Artifact(artifact()), &located_id())
            .await
            .expect("located node present")
    }

    async fn total_rows(storage: &LibsqlStorage) -> i64 {
        let mut rows = storage
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE node_id = ?1",
                [located_id().as_str()],
            )
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap().get(0).unwrap()
    }

    /// Happy path: the open row still matches the expectation, so the CAS write
    /// lands — the prior window closes and the new content becomes HEAD.
    #[tokio::test]
    async fn apply_cas_lands_when_the_open_row_still_matches() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node(1, REGION_A)]))
            .await
            .expect("seed v1");

        let report = storage
            .apply_cas(
                changeset_with(vec![located_node(2, REGION_B)]),
                expectation(1, REGION_A),
            )
            .await
            .expect("CAS applies when the open row still matches");
        assert_eq!(report.windows_closed, 1, "the v1 window closed");

        let head = open_row(&storage).await;
        assert_eq!(head.version.version_start, Snapshot::new(2));
        assert_eq!(
            head.core.locator.unwrap().region_hash.as_str(),
            REGION_B,
            "HEAD carries the post-CAS region_hash"
        );
    }

    /// ACCEPTANCE: a node mutated between the GDD resolve and the graph write
    /// makes the CAS fail LOUD with `CasDrift` and writes NOTHING — the landed
    /// file edit is never silently orphaned onto a drifted graph row.
    #[tokio::test]
    async fn apply_cas_rejects_a_concurrently_mutated_node_and_writes_nothing() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node(1, REGION_A)]))
            .await
            .expect("seed v1 (what the GDD resolve read)");
        // A racing writer advances the same identity to v2 AFTER the resolve.
        storage
            .apply(changeset_with(vec![located_node(2, REGION_B)]))
            .await
            .expect("concurrent mutation to v2");

        // The CAS still carries the STALE expectation from the v1 resolve.
        let err = storage
            .apply_cas(
                changeset_with(vec![located_node(3, REGION_A)]),
                expectation(1, REGION_A),
            )
            .await
            .expect_err("stale CAS must be rejected");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");

        // Not orphaned: HEAD is still the concurrent v2/B write, and no v3 row
        // was created — exactly two rows total (closed v1 + open v2).
        let head = open_row(&storage).await;
        assert_eq!(head.version.version_start, Snapshot::new(2));
        assert_eq!(head.core.locator.unwrap().region_hash.as_str(), REGION_B);
        assert_eq!(
            total_rows(&storage).await,
            2,
            "the rejected CAS wrote zero rows"
        );
    }

    /// ABA is closed by `version_start`, not the content hash: content
    /// A→B→A restores the ORIGINAL `region_hash`, yet the stale expectation is
    /// still rejected because every mutation bumped `version_start`.
    #[tokio::test]
    async fn apply_cas_rejects_aba_via_version_start_even_when_region_hash_matches() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node(1, REGION_A)]))
            .await
            .expect("v1 = A (resolve read)");
        storage
            .apply(changeset_with(vec![located_node(2, REGION_B)]))
            .await
            .expect("v2 = B");
        storage
            .apply(changeset_with(vec![located_node(3, REGION_A)]))
            .await
            .expect("v3 = A again (content round-trips, region_hash back to A)");

        // Expectation region_hash (A) MATCHES the current open row (v3=A); only
        // version_start (1 vs 3) differs — the arm that catches ABA.
        let err = storage
            .apply_cas(
                changeset_with(vec![located_node(4, REGION_B)]),
                expectation(1, REGION_A),
            )
            .await
            .expect_err("ABA must be rejected via version_start");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");
        assert_eq!(
            open_row(&storage).await.version.version_start,
            Snapshot::new(3),
            "HEAD untouched by the rejected ABA CAS"
        );
    }

    /// The `region_hash` arm: same `version_start`, different content anchor →
    /// rejected (a concurrent edit that changed THIS node in place).
    #[tokio::test]
    async fn apply_cas_rejects_a_region_hash_mismatch() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node(1, REGION_A)]))
            .await
            .expect("seed v1 = A");

        let err = storage
            .apply_cas(
                changeset_with(vec![located_node(2, REGION_B)]),
                expectation(1, REGION_B), // version matches, region does not
            )
            .await
            .expect_err("region_hash drift must be rejected");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");
        assert_eq!(
            open_row(&storage).await.version.version_start,
            Snapshot::new(1),
            "untouched v1 row survives"
        );
    }

    /// No open row for the identity (never ingested / evicted) is drift, not a
    /// silent success.
    #[tokio::test]
    async fn apply_cas_rejects_when_no_open_row_exists() {
        let storage = store().await;
        let err = storage
            .apply_cas(
                changeset_with(vec![located_node(2, REGION_A)]),
                expectation(1, REGION_A),
            )
            .await
            .expect_err("no open row is drift");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");
    }

    /// G5 regression (§1.1.24 enrichment-in-place × §6.7.6.2): a concurrent
    /// `hylla_submit_summary` writes enrichment IN PLACE at the same
    /// `version_start` — invisible to the CAS gate. The same-transaction
    /// graft must carry that fresh enrichment into the structural batch
    /// (built from a STALE read) for the edited node AND every sibling, so
    /// HEAD never silently reverts a summary.
    #[tokio::test]
    async fn apply_cas_grafts_a_concurrent_in_place_enrichment_submit() {
        let storage = store().await;

        // A (edited) and B (sibling) open at v1 — the state the GDD edit READ.
        let a_v1 = located_node_seg("located", 1, REGION_A);
        let b_v1 = located_node_seg("sibling", 1, REGION_B);
        storage
            .apply(changeset_with(vec![a_v1.clone(), b_v1.clone()]))
            .await
            .expect("seed A + B at v1");

        // Concurrent summary submits land IN PLACE at v1 (exactly what
        // `hylla-enrich` submit_one does: same version_start, window
        // untouched) AFTER the edit's read but BEFORE its CAS write.
        let fresh = |summary: &str| Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: summary.to_string(),
        };
        let mut a_enriched = a_v1.clone();
        a_enriched.enrichment = Some(fresh("A fresh summary"));
        let mut b_enriched = b_v1.clone();
        b_enriched.enrichment = Some(fresh("B fresh summary"));
        storage
            .apply(changeset_with(vec![a_enriched, b_enriched]))
            .await
            .expect("in-place enrichment submits at v1");

        // The structural batch was built from the STALE (pre-submit) read:
        // enrichment = None on both nodes. The gate on A still matches
        // (version_start and region_hash unchanged by the submit).
        let report = storage
            .apply_cas(
                changeset_with(vec![
                    located_node_seg("located", 2, REGION_B),
                    located_node_seg("sibling", 2, REGION_B),
                ]),
                expectation(1, REGION_A),
            )
            .await
            .expect("CAS gate passes — the in-place submit is invisible to it");
        assert_eq!(report.windows_closed, 2);

        // HEAD (v2) retains BOTH fresh summaries — never a silent revert.
        let scope = Scope::Artifact(artifact());
        for (segment, summary) in [
            ("located", "A fresh summary"),
            ("sibling", "B fresh summary"),
        ] {
            let id = NodeIdBuilder::new(&artifact()).segment(segment).build();
            let head = storage.get_node(&scope, &id).await.expect("HEAD row");
            assert_eq!(head.version.version_start, Snapshot::new(2));
            assert_eq!(
                head.enrichment.as_ref().map(|e| e.summary.as_str()),
                Some(summary),
                "{segment}: the concurrent submit survives the structural CAS batch"
            );
        }
    }

    /// Wt1 fix-round (lost-update): a `veracity` written IN PLACE at the same
    /// `version_start` is invisible to the CAS gate exactly like an enrichment
    /// submit. The same-transaction graft must carry it into the structural
    /// batch (built from a STALE `veracity = None` read) so HEAD never silently
    /// NULLs a durable external-fact weight.
    #[tokio::test]
    async fn apply_cas_grafts_a_concurrent_in_place_veracity_write() {
        let storage = store().await;

        // A (edited) + B (sibling) open at v1 — the state the GDD edit READ.
        let a_v1 = located_node_seg("located", 1, REGION_A);
        let b_v1 = located_node_seg("sibling", 1, REGION_B);
        storage
            .apply(changeset_with(vec![a_v1.clone(), b_v1.clone()]))
            .await
            .expect("seed A + B at v1");

        // Concurrent veracity writes land IN PLACE at v1 (same version_start /
        // region_hash) AFTER the edit's read but BEFORE its CAS write.
        let mut a_verac = a_v1.clone();
        a_verac.core.veracity = Some(0.5);
        let mut b_verac = b_v1.clone();
        b_verac.core.veracity = Some(0.9);
        storage
            .apply(changeset_with(vec![a_verac, b_verac]))
            .await
            .expect("in-place veracity writes at v1");

        // Structural batch built from the STALE read: veracity = None on both.
        let report = storage
            .apply_cas(
                changeset_with(vec![
                    located_node_seg("located", 2, REGION_B),
                    located_node_seg("sibling", 2, REGION_B),
                ]),
                expectation(1, REGION_A),
            )
            .await
            .expect("CAS gate passes — the in-place veracity write is invisible to it");
        assert_eq!(report.windows_closed, 2);

        // HEAD (v2) retains BOTH grafted weights — never a silent NULL.
        let scope = Scope::Artifact(artifact());
        for (segment, veracity) in [("located", 0.5f32), ("sibling", 0.9f32)] {
            let id = NodeIdBuilder::new(&artifact()).segment(segment).build();
            let head = storage.get_node(&scope, &id).await.expect("HEAD row");
            assert_eq!(head.version.version_start, Snapshot::new(2));
            assert_eq!(
                head.core.veracity,
                Some(veracity),
                "{segment}: the concurrent veracity write survives the structural CAS batch"
            );
        }
    }

    /// A [`CasExpectation`] for the LOCATOR-LESS `node_at` identity ("thing") —
    /// the docload.rs paper-root shape a §14.4 veracity write targets — under a
    /// chosen [`CasIntent`]. `expected_region_hash` is a placeholder: it is never
    /// consulted under `VeracityWrite` (the whole point — a paper root has none).
    fn paper_expectation(version_start: i64, intent: CasIntent) -> CasExpectation {
        use hylla_model::HashHex;
        CasExpectation {
            node_id: NodeIdBuilder::new(&artifact()).segment("thing").build(),
            expected_version_start: Snapshot::new(version_start),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            intent,
        }
    }

    /// A concurrent enrichment record with a distinct `summary`, for proving the
    /// veracity-write graft preserves an in-flight summary.
    fn concurrent_summary(summary: &str) -> Enrichment {
        Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: summary.to_string(),
        }
    }

    /// ACCEPTANCE (Wt2c2c): the §14.4 external-fact pipeline CAS-writes a paper
    /// root's `veracity` through `apply_cas` under [`CasIntent::VeracityWrite`].
    /// Read HEAD at v1, a concurrent enrichment/apply write advances it to v2,
    /// then a STALE-expectation veracity CAS must fail LOUD (never a stale
    /// overwrite) — and a retry off a FRESH read lands, setting `veracity` while
    /// PRESERVING the concurrent write's summary (the graft never NULLs it).
    #[tokio::test]
    async fn veracity_write_cas_rejects_stale_expectation_then_lands_on_retry() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        // A paper root ingested at v1 — locator-less (docload.rs roots carry no
        // locator), `veracity` unset. This is what the retraction pipeline reads.
        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("seed paper root v1");

        // A concurrent enrichment/apply write lands a summary AND advances the
        // open row to v2 AFTER the pipeline's v1 read.
        let mut enriched = node_at(2);
        enriched.enrichment = Some(concurrent_summary("concurrent summary"));
        storage
            .apply(changeset_with(vec![enriched]))
            .await
            .expect("concurrent enrichment write to v2");

        // STALE veracity CAS (expectation still v1) → typed CasDrift, zero writes.
        let mut stale = node_at(3);
        stale.core.veracity = Some(0.0);
        let err = storage
            .apply_cas(
                changeset_with(vec![stale]),
                paper_expectation(1, CasIntent::VeracityWrite),
            )
            .await
            .expect_err("stale veracity CAS must be rejected");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");

        // HEAD untouched: still the concurrent v2 write, no v3 row minted.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.version_start, Snapshot::new(2));
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");

        // Retry off a FRESH read (open row is v2): the veracity write lands.
        let mut fresh = node_at(3);
        fresh.core.veracity = Some(0.0);
        let report = storage
            .apply_cas(
                changeset_with(vec![fresh]),
                paper_expectation(2, CasIntent::VeracityWrite),
            )
            .await
            .expect("fresh veracity CAS lands");
        assert_eq!(report.windows_closed, 1, "the v2 window closed");

        let head = storage
            .get_node(&scope, &id)
            .await
            .expect("HEAD after veracity write");
        assert_eq!(head.version.version_start, Snapshot::new(3));
        assert_eq!(
            head.core.veracity,
            Some(0.0),
            "veracity set by the write — the caller's value is kept, not grafted away"
        );
        assert_eq!(
            head.enrichment.as_ref().map(|e| e.summary.as_str()),
            Some("concurrent summary"),
            "the concurrent summary is PRESERVED (grafted), never NULLed by the stale veracity batch"
        );
    }

    /// The gate anchor contrast: a locator-less paper root CANNOT pass a
    /// `Structural` CAS (no `region_hash` to anchor — `CasDrift` "no locator"),
    /// but the SAME node passes a [`CasIntent::VeracityWrite`] CAS keyed on
    /// `version_start` alone. A version_start mismatch is still LOUD under
    /// veracity intent — the lineage gate is never dropped, only the region arm.
    #[tokio::test]
    async fn veracity_intent_gates_locatorless_root_on_version_start_where_structural_cannot() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("seed locator-less paper root v1");

        // Structural intent has no anchor for a locator-less node → CasDrift.
        let err = storage
            .apply_cas(
                changeset_with(vec![node_at(2)]),
                paper_expectation(1, CasIntent::Structural),
            )
            .await
            .expect_err("structural CAS on a locator-less node has no region anchor");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");

        // VeracityWrite intent gates on version_start ALONE → the same node lands.
        let mut verac = node_at(2);
        verac.core.veracity = Some(0.7);
        let report = storage
            .apply_cas(
                changeset_with(vec![verac]),
                paper_expectation(1, CasIntent::VeracityWrite),
            )
            .await
            .expect("veracity CAS gates on version_start alone");
        assert_eq!(report.windows_closed, 1);
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.core.veracity, Some(0.7));

        // A version_start mismatch under veracity intent is STILL LOUD CasDrift
        // (open row is v2, expectation names v1).
        let err = storage
            .apply_cas(
                changeset_with(vec![node_at(3)]),
                paper_expectation(1, CasIntent::VeracityWrite),
            )
            .await
            .expect_err("stale version_start under veracity intent must be rejected");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");
    }

    /// The batch must contain the node it claims to CAS — a mismatch is a
    /// caller bug surfaced loudly, never a CAS of one node while writing an
    /// unrelated batch.
    #[tokio::test]
    async fn apply_cas_rejects_a_changeset_that_omits_the_expected_node() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node(1, REGION_A)]))
            .await
            .expect("seed");
        // `node_at` builds a DIFFERENT identity ("thing"), not `located`.
        let err = storage
            .apply_cas(changeset_with(vec![node_at(2)]), expectation(1, REGION_A))
            .await
            .expect_err("changeset omits the CAS-expected node");
        assert!(matches!(err, LibsqlError::CasDrift { .. }), "{err:?}");
    }
}
