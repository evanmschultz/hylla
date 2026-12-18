//! `SqliteStorage::apply` — the sole write primitive, with real
//! window-closing.
//!
//! Every node/edge write goes through the same two-step identity-triple
//! upsert: (1) close any still-open row sharing this identity but an
//! earlier `snapshot_start` (an `UPDATE ... SET snapshot_end = ...` that never
//! deletes the row — the closed row physically remains, which is what makes
//! `as_of` reads possible later), then (2) insert the new row (or,
//! if a row already exists at exactly this `snapshot_start`, update it in
//! place — a re-apply of the same version is idempotent, not a new history
//! entry). Both steps for every node/edge in the batch, plus any
//! `evict_file_paths` closes, run inside ONE transaction so the whole
//! `ChangeSet` lands atomically or not at all (`apply` is the sole atomic
//! write primitive).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use hylla_model::{
    ApplyReport, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus,
    INGEST_OWNED_OUTBOUND_KINDS, Locator, Node, NodeId, Scope, Snapshot, SnapshotWindow,
    scope::evict_id_bounds,
};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{
    BoardFormat, CasExpectation, CasIntent, ConceptRefineWrite, EmbeddingFacet, EmbeddingOutcome,
    EmbeddingWrite, VeracityAnchor,
};
use rusqlite::{Connection, OptionalExtension};

use crate::{
    SqliteError, SqliteStorage, StoreRole,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    edge_rows, node_rows, scope_columns,
    window::{
        Layout, PerLayout, in_layout, per_layout, published_edge_sql, push_edge_endpoint_visibility,
    },
};

/// One structurally retired node plus the exact snapshot that closes its
/// durable embedding window.
///
/// Produced by [`evict_paths`] from the same per-identity close decision used
/// for the node row. [`write_prevalidated_batch`] and committed Structural CAS
/// consume it in the caller's transaction; working-band Structural CAS and
/// raw test seeding deliberately do not, so working-band vector windows remain
/// GDD-owned.
#[derive(Debug)]
pub(crate) struct RetiredNodeEmbeddingWindow {
    pub(crate) node_id: NodeId,
    pub(crate) close_at: Snapshot,
}

/// The file's layout with the scope's three columns: every statement of one
/// scope's write takes all four.
#[derive(Clone, Copy)]
pub(crate) struct LayoutScope<'a> {
    pub(crate) layout: Layout,
    pub(crate) scope_kind: &'a str,
    pub(crate) artifact_id: &'a str,
    pub(crate) branch: &'a str,
}

/// Internal structural write result, including the embedding-close plan that
/// only committed ordinary/candidate callers may execute.
#[derive(Debug, Default)]
struct BatchWriteOutcome {
    copied_edges: u64,
    windows_closed: u64,
    retired_embedding_windows: Vec<RetiredNodeEmbeddingWindow>,
    /// The identity of every node window this batch ACTUALLY closed in the
    /// committed band — the per-node fact a summary over the batch's inputs
    /// cannot express, since a working-band sibling out-ranks a committed
    /// close. The embedding sweep reads exactly these identities.
    committed_node_closes: Vec<NodeId>,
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

/// `(span_ordinal, span_start, span_end)` column values.
pub(crate) type SpanColumns = (Option<i64>, Option<i64>, Option<i64>);

/// An edge's span as the three nullable `edges.span_*` columns. Refuses an
/// offset SQLite's signed INTEGER cannot hold rather than wrapping it.
pub(crate) fn span_columns(edge: &Edge) -> Result<SpanColumns, SqliteError> {
    let Some(span) = edge.span else {
        return Ok((None, None, None));
    };
    let out_of_range = || {
        SqliteError::Validation(hylla_model::ChangeSetError::Edge(
            hylla_model::EdgeError::SpanOutOfRange {
                start: span.start,
                end: span.end,
            },
        ))
    };
    Ok((
        Some(i64::from(span.ordinal)),
        Some(i64::try_from(span.start).map_err(|_| out_of_range())?),
        Some(i64::try_from(span.end).map_err(|_| out_of_range())?),
    ))
}

/// Renders an [`EnrichmentStatus`] as the string stored in the promoted
/// `nodes.enrichment_status` column — byte-identical to the value's own
/// `snake_case` serde rename inside `enrichment_json`, so the queryable
/// column and the lossless blob never disagree on the wire spelling.
pub(crate) fn enrichment_status_str(status: EnrichmentStatus) -> &'static str {
    match status {
        EnrichmentStatus::Enriched => "enriched",
        EnrichmentStatus::EnrichmentIneligible => "enrichment_ineligible",
    }
}

impl SqliteStorage {
    /// Applies `cs` atomically: every node/edge upsert and every file
    /// eviction in the batch lands, or none of it does.
    ///
    /// # Errors
    /// - [`SqliteError::Validation`] if any node/edge in `cs` fails its own
    ///   validation (checked BEFORE any write, so a failure here guarantees
    ///   zero writes happened).
    /// - [`SqliteError::ScopeMismatch`] if a node/edge declares a `scope`
    ///   different from `cs.scope`.
    /// - [`SqliteError::EvictionRequiresVersion`] if `evict_file_paths` is
    ///   non-empty but the batch carries no nodes/edges to derive a write
    ///   version from.
    /// - [`SqliteError::Backend`]/[`SqliteError::Json`] on a SQLite or
    ///   locator/enrichment serialization failure — the transaction is
    ///   dropped without committing, rolling back any partial work.
    /// - [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported
    ///   stamp, read again under the write lock; nothing is written.
    pub async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, SqliteError> {
        self.apply_landing(cs, Landing::Anywhere).await
    }

    /// Backs [`hylla_storage::Storage::apply_forward`]: [`apply`](Self::apply),
    /// with the scope's high-water mark read again inside the write
    /// transaction, before the batch lands.
    ///
    /// # Errors
    /// Every error [`apply`](Self::apply) raises, plus
    /// [`SqliteError::CasDrift`] with [`CasDriftCause::StaleSnapshot`] naming
    /// the lowest-landing row when it opens or closes at or below that mark.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, SqliteError> {
        self.apply_landing(cs, Landing::AboveHighWater).await
    }

    async fn apply_landing(
        &self,
        cs: ChangeSet,
        landing: Landing,
    ) -> Result<ApplyReport, SqliteError> {
        let layout = self.layout();
        let batch_version = prevalidate_apply_batch(&cs)?;
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, format) = crate::schema::begin_checked_write(conn, role)?;
                let artifact = match &cs.scope {
                    Scope::Artifact(artifact) => Some(artifact),
                    Scope::Corpus => None,
                };
                if let Some(artifact) = artifact {
                    reject_applied_checkpoint(&tx, artifact, "apply")?;
                }
                if landing == Landing::AboveHighWater {
                    let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
                    reject_stale_landing(&tx, scope_kind, artifact_id, branch, format, &cs)?;
                }
                let report = write_prevalidated_batch(
                    &tx,
                    role,
                    layout,
                    &cs,
                    batch_version,
                    HeldScopeWrite::RowByRow,
                )?;
                if let Some(artifact) = artifact {
                    bump_mutation_epoch(&tx, artifact)?;
                }
                tx.commit()?;
                Ok(report)
            })
            .await
    }

    /// The shared compare-and-set write: applies `cs` only when the selected
    /// [`CasIntent`] gate passes. `InitializeContent` matches its explicit
    /// expected physical-absence or committed trim-blank state; `Structural`
    /// uses `snapshot_start` + `region_hash`; `VeracityWrite` uses its per-node
    /// anchor map. The gate ([`cas_gate`]) and the batch write
    /// ([`write_batch`]) share ONE `BEGIN IMMEDIATE` transaction, so the write
    /// lock the transaction holds forbids any concurrent commit from slipping
    /// between the predicate check and the row mutation (single-writer TOCTOU
    /// closure). A failed predicate is a LOUD [`SqliteError::CasDrift`] with
    /// zero writes — never a silent 0-rows no-op.
    ///
    /// Enrichment channel: `hylla_submit_summary` writes enrichment IN PLACE
    /// at the node's SAME `snapshot_start` (the ratified
    /// enrichment-in-place), which the version/region gate cannot see. So the
    /// batch's `enrichment` fields are NOT trusted from the caller's
    /// (possibly stale) read — [`graft_open_carryforward`] re-reads every batch
    /// node's currently-open enrichment AND `veracity` INSIDE this same
    /// transaction and carries them forward, making "structural re-ingest never
    /// touches enrichment or veracity" hold at commit time, not merely at read
    /// time. A concurrent summary submit or veracity write is therefore never
    /// silently reverted (lost update).
    ///
    /// Intent ([`CasExpectation::intent`]): `Structural` is the GDD re-ingest
    /// above — gates ONE node on `snapshot_start` + `region_hash`. `VeracityWrite`
    /// (the external-fact path) differs on four axes — the gate keys a PER-NODE
    /// anchor MAP: every anchored id (gated root + authoritative
    /// siblings) is checked in-txn on `snapshot_start` + `content_hash` (a
    /// locator-less paper root has no `region_hash`, so its
    /// [`hylla_model::content_fingerprint`] is the second anchor), and an
    /// absent/evicted anchored node is a LOUD `CasDrift` (no resurrection); the
    /// graft KEEPS the caller's `veracity` for EVERY anchored id (a multi-paper
    /// batch, MAJOR-3) while grafting enrichment + unnamed nodes' veracity
    /// forward; each anchored batch row MUST ADVANCE past its anchor (so
    /// a same-version in-place veracity write cannot silently clobber a competing
    /// writer); and the working-band exemption does NOT apply (a committed paper
    /// root, MAJOR-2).
    ///
    /// `ConceptMutation` anchors exact live corpus concepts on
    /// `snapshot_start` + set-equal live alias inventory. Artifact batches are
    /// edge-only `expresses` writes whose targets are an anchor subset. On a
    /// corpus store, each open membership must bind its live artifact source. Corpus
    /// retirement also proves global zero live `expresses` membership inside
    /// this transaction. Membership writes and prune calls that use this intent
    /// cannot both succeed from one stale zero-member read; wiring plain submit
    /// callers into the intent is separate caller work.
    ///
    /// `EnrichmentSubmit` is the atomic bottom-up summary write and the ONLY
    /// intent that lands IN PLACE at an unchanged `snapshot_start` (no window
    /// advances, `windows_closed == 0`). Lineage therefore gates nothing on its
    /// own: the anchors are the target's `content_fingerprint`, its EXACT typed
    /// prior enrichment, and a set-equal live `contains` child frontier whose
    /// every member still matches its own version/content/prior-enrichment
    /// anchor. A version holds one summary: a prior that is an accepted summary
    /// written for this version is refused, so the in-place write only fills a
    /// row that had none, or replaces once a summary carried onto it (marked
    /// `review_due`). Two submitters racing from one stale read collide on the prior
    /// enrichment, so exactly one wins. The graft is INVERTED for this intent:
    /// only the caller's enrichment survives, every other target field comes
    /// from the in-transaction open row.
    ///
    /// # Errors
    /// - [`SqliteError::CasDrift`] if an anchored node has no open row, drifted
    ///   its `snapshot_start`/`region_hash`/`content_hash`, a `VeracityWrite`
    ///   batch row failed to advance past its anchor, `cs` omits
    ///   `expect.node_id`, or `cs` carries a DUPLICATE node identity (H1 — the
    ///   ordered ON CONFLICT upsert would silently clobber the CAS-anchored row).
    /// - [`SqliteError::WorkingBandApply`] if a `VeracityWrite` batch mints at a
    ///   GDD working-band snapshot (MAJOR-2).
    /// - [`SqliteError::CasDrift`] (W11-5c ruling 1) if a `Structural` batch mints
    ///   a working-band NODE at a non-artifact scope
    ///   ([`reject_corpus_scope_working_band`]) or at a band other than the
    ///   artifact session band `max(head, 1)`
    ///   ([`reject_structural_working_band_authority`]) — the CAS-door half of the
    ///   session-band authority the `advance_working_set` open gate enforces.
    /// - Every error [`SqliteStorage::apply`] can raise (validation, scope,
    ///   version, backend), plus [`SqliteError::WriteContention`] if lock
    ///   contention outlives the declared
    ///   [`WriteContention`](crate::WriteContention) attempts. Each attempt is a
    ///   FRESH transaction, so a racer that waited out the
    ///   winner re-reads committed state and reports `CasDrift`, never the lock.
    /// - [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported
    ///   stamp, read again under the write lock; nothing is written.
    pub async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, SqliteError> {
        self.apply_cas_with_summary_vector(cs, expect, None, Landing::Anywhere, None, None)
            .await
    }

    /// Backs [`hylla_storage::Storage::apply_cas_forward`]:
    /// [`apply_cas`](Self::apply_cas), with the scope's high-water mark read
    /// again inside the write transaction, before the batch lands.
    ///
    /// # Errors
    /// Every error [`apply_cas`](Self::apply_cas) raises, plus
    /// [`SqliteError::CasDrift`] with [`CasDriftCause::StaleSnapshot`] naming
    /// the gated node when a row the batch writes opens or closes at or below
    /// that mark.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, SqliteError> {
        self.apply_cas_with_summary_vector(cs, expect, None, Landing::AboveHighWater, None, None)
            .await
    }

    /// [`CasIntent::EnrichmentSubmit`] plus the summary's own vector, in ONE
    /// transaction.
    ///
    /// A summary is ALWAYS embedded, so the summary and its
    /// vector are one decision: a second call could land the text and lose the
    /// vector, and the node would then be permanently unsearchable by its
    /// summary with nothing left to retry. The vector is anchored on the same
    /// `snapshot_start` and content fingerprint as the submit itself, which
    /// EnrichmentSubmit writes IN PLACE onto a row with no summary of its own
    /// yet, so the summary is visible to the facet's own accepted-summary gate
    /// within this transaction. A refused submit writes no vector.
    ///
    /// # Errors
    /// [`SqliteError::CasDrift`] for a non-`EnrichmentSubmit` intent or any
    /// drift [`apply_cas`](Self::apply_cas) raises;
    /// [`SqliteError::EmbeddingDimensionMismatch`],
    /// [`SqliteError::EmbeddingNonFinite`] or the vectorless-store refusal
    /// before the transaction opens.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn apply_enrichment_submit(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, SqliteError> {
        let CasIntent::EnrichmentSubmit {
            expected_content_fingerprint,
            ..
        } = &expect.intent
        else {
            return Err(SqliteError::CasDrift {
                id: expect.node_id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: "apply_enrichment_submit requires the EnrichmentSubmit intent".to_string(),
            });
        };
        let write = EmbeddingWrite {
            node_id: expect.node_id.clone(),
            facet: EmbeddingFacet::Summary,
            expected_snapshot_start: expect.expected_snapshot_start,
            expected_content_fingerprint: expected_content_fingerprint.clone(),
            outcome: EmbeddingOutcome::Embedded(summary_embedding),
        };
        // Width, finiteness and the store's vector capability decide before any
        // write, so an undeclared corpus refuses instead of half-landing.
        let this = self.clone();
        let write = self
            .conn
            .with_conn(move |conn| {
                this.prevalidate_embedding_outcomes(conn, std::slice::from_ref(&write))?;
                Ok(write.clone())
            })
            .await?;
        self.apply_cas_with_summary_vector(cs, expect, Some(write), Landing::Anywhere, None, None)
            .await
    }

    /// A whole [`ConceptRefineWrite`] — the corpus concept/alias mutation plus
    /// every artifact scope whose `expresses` membership moves — in ONE
    /// transaction.
    ///
    /// [`apply_cas`](Self::apply_cas) cannot express this: it writes ONE
    /// [`ChangeSet`], hence ONE scope, and `ConceptMutation`'s `mint` widens
    /// that by exactly one corpus NODE. A merge closes membership in every
    /// artifact that expressed the source sense, so lowering it as N `apply_cas`
    /// calls can strand k artifacts repointed with the concept still canonical.
    ///
    /// Gate order differs from `apply_cas` in exactly one place, and it is why
    /// the two cannot share a body: the retirement zero-member predicate runs
    /// AFTER the membership writes. Those closes are what empty the concept, and
    /// they are inside this transaction, so checking first would refuse every
    /// merge that has any member at all.
    ///
    /// # Errors
    /// - [`SqliteError::CasDrift`] with [`CasDriftCause::MalformedIntent`] for a
    ///   corpus batch that is not corpus-scoped, a membership batch that is not
    ///   artifact-scoped, two membership batches naming ONE artifact scope, an
    ///   empty write, or any batch failing the concept-mutation vocabulary.
    /// - [`SqliteError::CasDrift`] with [`CasDriftCause::AnchorDrift`] for a
    ///   drifted anchor, a drifted alias inventory, or a retiring concept that
    ///   still has live `expresses` membership once the batches have landed.
    /// - Every error [`SqliteStorage::apply`] can raise, plus
    ///   [`SqliteError::WriteContention`].
    /// - [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported
    ///   stamp, read again under the write lock; nothing is written.
    pub async fn apply_concept_refine(
        &self,
        write: ConceptRefineWrite,
    ) -> Result<ApplyReport, SqliteError> {
        let layout = self.layout();
        let malformed = |id: &NodeId, detail: String| SqliteError::CasDrift {
            id: id.clone(),
            cause: CasDriftCause::MalformedIntent,
            detail,
        };
        if !write.anchors.contains_key(&write.gated) {
            return Err(malformed(
                &write.gated,
                "ConceptRefineWrite anchors map omits the gated node_id".to_string(),
            ));
        }
        if let Some(corpus) = &write.corpus
            && corpus.scope != Scope::Corpus
        {
            return Err(malformed(
                &write.gated,
                "ConceptRefineWrite corpus batch is not corpus-scoped".to_string(),
            ));
        }
        let mut seen_scopes = BTreeSet::<(String, String)>::new();
        for batch in &write.memberships {
            let Scope::Artifact(artifact) = &batch.scope else {
                return Err(malformed(
                    &write.gated,
                    "ConceptRefineWrite membership batch is not artifact-scoped".to_string(),
                ));
            };
            // One scope, one batch: a second batch at the same scope would write
            // twice at one scope in an order nothing defines, and the later write
            // would close the earlier one's rows.
            if !seen_scopes.insert((
                artifact.artifact_id.to_string(),
                artifact.branch.to_string(),
            )) {
                return Err(malformed(
                    &write.gated,
                    format!(
                        "ConceptRefineWrite names artifact scope {}@{} twice",
                        artifact.artifact_id, artifact.branch
                    ),
                ));
            }
        }
        if write.corpus.is_none() && write.memberships.is_empty() {
            return Err(malformed(
                &write.gated,
                "ConceptRefineWrite carries no batches".to_string(),
            ));
        }

        let mut versioned = Vec::new();
        let no_retirements = BTreeSet::new();
        for batch in write.corpus.iter().chain(&write.memberships) {
            let batch_version = validate_batch(batch)?;
            if let Some((id, detail)) = find_duplicate_identity(batch) {
                return Err(SqliteError::CasDrift {
                    id,
                    cause: CasDriftCause::MalformedIntent,
                    detail,
                });
            }
            // Retirement is a CORPUS mutation and the vocabulary guard refuses
            // it on an artifact batch. In a multi-scope lowering the retirement
            // rows are in the corpus batch, so the artifact batches are checked
            // as what they are — edge-only membership — while their `anchors`
            // still bound which senses they may point at.
            let batch_retirements = match batch.scope {
                Scope::Corpus => &write.retirements,
                Scope::Artifact(_) => &no_retirements,
            };
            validate_concept_mutation_batch(
                batch,
                &write.gated,
                &write.anchors,
                batch_retirements,
                None,
            )?;
            versioned.push(batch_version);
        }

        // Each attempt is its own operation on the connection, so every step
        // of it, BEGIN and COMMIT included, is inside the retry.
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                Self::apply_concept_refine_attempt(conn, layout, role, &write, &versioned)
            })
            .await
    }

    /// One fresh-transaction attempt of
    /// [`apply_concept_refine`](Self::apply_concept_refine).
    ///
    /// Starts from the PRISTINE caller batches for the same reason
    /// [`apply_cas_attempt`](Self::apply_cas_attempt) does: the graft rewrites
    /// corpus rows from live state, and a batch shared across attempts would
    /// carry attempt N's grafted values into attempt N+1.
    fn apply_concept_refine_attempt(
        conn: &mut Connection,
        layout: Layout,
        role: StoreRole,
        write: &ConceptRefineWrite,
        versioned: &[Option<Snapshot>],
    ) -> Result<ApplyReport, SqliteError> {
        let (tx, _) = crate::schema::begin_checked_write(conn, role)?;

        for batch in &write.memberships {
            if let Scope::Artifact(artifact) = &batch.scope {
                reject_applied_checkpoint(&tx, artifact, "apply_concept_refine")?;
            }
        }

        // The graft and the anchor gate both speak `CasExpectation`; this states
        // the same intent the single-scope path states, so neither behaves
        // differently here than it does under `apply_cas`.
        let expect = CasExpectation {
            node_id: write.gated.clone(),
            expected_snapshot_start: write
                .anchors
                .get(&write.gated)
                .expect("gated id was validated as an anchor key")
                .expected_snapshot_start,
            intent: CasIntent::ConceptMutation {
                anchors: write.anchors.clone(),
                retirements: write.retirements.clone(),
                mint: None,
            },
        };

        let empty_nodes: &[Node] = &[];
        let empty_edges: &[Edge] = &[];
        gate_concept_anchors(
            &tx,
            layout,
            role,
            &write.anchors,
            &write.retirements,
            None,
            write.corpus.as_ref().map_or(empty_nodes, |cs| &cs.nodes),
            write.corpus.as_ref().map_or(empty_edges, |cs| &cs.edges),
        )?;

        for batch in &write.memberships {
            gate_membership_sources(&tx, layout, role, batch)?;
        }

        let mut report = ApplyReport::default();
        let mut versions = versioned.iter();
        let mut corpus_closes: Vec<NodeId> = Vec::new();

        if let Some(corpus) = &write.corpus {
            let batch_version = *versions.next().expect("one version per batch");
            let mut attempt = corpus.clone();
            graft_open_carryforward(&tx, layout, "corpus", "", "", &mut attempt.nodes, &expect)?;
            let corpus_scope = LayoutScope {
                layout,
                scope_kind: "corpus",
                artifact_id: "",
                branch: "",
            };
            let outcome = write_batch(&tx, role, &corpus_scope, &attempt, batch_version, true)?;
            report.nodes_written += attempt.nodes.len() as u64;
            report.edges_written += attempt.edges.len() as u64 + outcome.copied_edges;
            report.windows_closed += outcome.windows_closed;
            corpus_closes = outcome.committed_node_closes;
        }

        for batch in &write.memberships {
            let batch_version = *versions.next().expect("one version per batch");
            let (scope_kind, artifact_id, branch) = scope_columns(&batch.scope);
            let batch_scope = LayoutScope {
                layout,
                scope_kind,
                artifact_id,
                branch,
            };
            let outcome = write_batch(&tx, role, &batch_scope, batch, batch_version, true)?;
            report.edges_written += batch.edges.len() as u64;
            report.windows_closed += outcome.windows_closed;
            // Membership batches are edge-only (the vocabulary guard rejects a
            // node), so they close no node window and orphan no embedding.
        }

        // AFTER the writes, never before: the closes that empty a retiring
        // concept are the membership batches above, and they are in THIS
        // transaction. Reading the predicate first would refuse every merge that
        // had any member at all.
        gate_retirements_have_no_members(&tx, layout, role, &write.retirements)?;

        crate::vector::sweep_orphan_embedding_windows(
            &tx,
            layout,
            "corpus",
            "",
            "",
            &corpus_closes,
        )?;
        for batch in &write.memberships {
            if let Scope::Artifact(artifact) = &batch.scope {
                bump_mutation_epoch(&tx, artifact)?;
            }
        }
        tx.commit()?;
        Ok(report)
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn apply_work_receipts_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<ApplyReport, SqliteError> {
        self.refuse_projection_on_compact()?;
        self.apply_cas_with_summary_vector(
            cs,
            expect,
            None,
            Landing::AboveHighWater,
            Some(routes.to_vec()),
            None,
        )
        .await
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn apply_work_addressed_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<ApplyReport, SqliteError> {
        self.refuse_projection_on_compact()?;
        self.apply_cas_with_summary_vector(
            cs,
            expect,
            None,
            Landing::AboveHighWater,
            None,
            Some(routes.to_vec()),
        )
        .await
    }

    async fn apply_cas_with_summary_vector(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        summary_vector: Option<EmbeddingWrite>,
        landing: Landing,
        receipt_routes: Option<Vec<hylla_storage::WorkReceiptRoute>>,
        addressed_routes: Option<Vec<hylla_storage::WorkAddressedRoute>>,
    ) -> Result<ApplyReport, SqliteError> {
        let batch_version = validate_batch(&cs)?;

        // H1 (runtime-proven BLOCKER): a CAS batch carrying TWO rows for one node
        // identity is a caller bug the ordered ON CONFLICT upsert would resolve as
        // a silent in-place clobber — reject BOTH intents up-front, before any of
        // the version/working-band checks (`reject_non_advancing_veracity` inspects
        // only the `.find()`-first row, so a `[thing@v2 open, thing@v2 closed@v3]`
        // batch would otherwise slip the gate and land the identity dead). Surfaced
        // as `CasDrift` on this path (a stale-anchor-class fault callers already
        // branch on for the CAS surface).
        if let Some((id, detail)) = find_duplicate_identity(&cs) {
            return Err(SqliteError::CasDrift {
                id,
                cause: CasDriftCause::MalformedIntent,
                detail,
            });
        }

        // AF32: InitializeContent is a one-node CAS. Its only permitted side
        // effect is the new node's OWN outgoing edges, and only on creation: the
        // `Missing` gate proves no node row of this identity AND no edge row
        // sourced at it exists, so those edges overwrite nobody's state, while
        // any other edge or an eviction would ride an unanchored write through
        // the first-content decision.
        if let CasIntent::InitializeContent {
            expected,
            requires_open,
        } = &expect.intent
        {
            if requires_open.contains(&expect.node_id) {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent requires_open names the node it creates".to_string(),
                });
            }
            if !cs.evict_file_paths.is_empty() {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent batch carries evict_file_paths".to_string(),
                });
            }
            if !cs.edges.is_empty() && *expected != InitializeContentExpected::Missing {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent carries edges only when creating (expected Missing)"
                        .to_string(),
                });
            }
            if cs.nodes.len() != 1 || cs.nodes[0].core.id != expect.node_id {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent batch must contain exactly the one CAS-target node"
                        .to_string(),
                });
            }
            if cs.nodes[0]
                .core
                .content
                .as_deref()
                .is_none_or(|content| content.trim().is_empty())
            {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent target content must be non-blank".to_string(),
                });
            }
            if cs.nodes[0].version.is_closed() {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent target payload must be open".to_string(),
                });
            }
            if is_gdd_working_band(cs.nodes[0].version.snapshot_start) {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "InitializeContent target payload must use a committed version_start"
                        .to_string(),
                });
            }
            let created_at = cs.nodes[0].version.snapshot_start;
            if let Some(edge) = cs
                .edges
                .iter()
                .find(|edge| edge.from != expect.node_id || !edge.version.opened_at(created_at))
            {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: format!(
                        "InitializeContent edge {} -> {} must be an open edge FROM the created node at its snapshot_start",
                        edge.from.as_str(),
                        edge.to.as_str()
                    ),
                });
            }
        }

        if let CasIntent::CreateGroup { anchors, moves } = &expect.intent {
            validate_create_group_batch(&cs, &expect.node_id, anchors, moves)?;
        }

        // A VeracityWrite targets a COMMITTED paper root, so — unlike the
        // legitimate working-band Structural GDD edit this CAS otherwise exempts —
        // a working-band snapshot in its batch is a caller bug that `reconcile`
        // would silently destroy (or an unrelated `promote` would re-stamp):
        // MAJOR-2. Reject it LOUD, before any transaction opens. The batch must
        // also ADVANCE each anchored node past its expected `snapshot_start`:
        // a same-version in-place veracity write does not close a
        // window, so two competing same-version writers would both pass the gate
        // and the second would silently clobber the first — forcing an advance
        // makes them collide on the version anchor instead.
        if let CasIntent::VeracityWrite { anchors } = &expect.intent {
            // The anchor map IS the veracity CAS (G1): an EMPTY map gates
            // nothing (a silent no-CAS write of caller veracity), and a map that
            // OMITS the gated root leaves `expect.node_id`'s veracity ungated —
            // and, worse, `graft_open_carryforward` would then compute
            // `keep_caller_veracity = false` for the gated root and SILENTLY
            // REVERT it to the open row's value. Both are caller bugs, rejected
            // LOUD before any transaction opens, so a mis-keyed map cannot
            // silently revert the gated root's veracity.
            if anchors.is_empty() {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "VeracityWrite anchors map is empty (gates no node)".to_string(),
                });
            }
            if !anchors.contains_key(&expect.node_id) {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "VeracityWrite anchors map omits the gated node_id (its veracity would be ungated / silently grafted away)".to_string(),
                });
            }
            // J2: eviction is re-ingest machinery — an UNANCHORED, destructive
            // window-close (`write_batch` closes every open row under the path
            // before this batch's rows land). A VeracityWrite gates ONE committed
            // paper root; letting it also carry `evict_file_paths` would slip a
            // CAS-unprotected mass close past the anchor. Reject LOUD, zero writes.
            if !cs.evict_file_paths.is_empty() {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "VeracityWrite batch carries evict_file_paths (unanchored destructive close has no place in a veracity CAS)".to_string(),
                });
            }
            reject_working_band(&cs)?;
            reject_non_advancing_veracity(&cs, anchors)?;
        }

        if let CasIntent::ConceptMutation {
            anchors,
            retirements,
            mint,
        } = &expect.intent
        {
            validate_concept_mutation_batch(
                &cs,
                &expect.node_id,
                anchors,
                retirements,
                mint.as_deref(),
            )?;
        }

        if let CasIntent::EnrichmentSubmit {
            expected_content_fingerprint,
            expected_prior_enrichment,
            ..
        } = &expect.intent
        {
            validate_enrichment_submit_batch(
                &cs,
                &expect.node_id,
                expect.expected_snapshot_start,
                expected_content_fingerprint,
                expected_prior_enrichment.as_ref(),
            )?;
        }

        if let CasIntent::Retire {
            anchors,
            absent,
            creates,
        } = &expect.intent
        {
            validate_retire_batch(&cs, &expect.node_id, anchors, absent, creates)?;
        }

        // AF7(c): the Structural GDD arm allows working-band NODES (the legit edit
        // path) but ONLY at session-band + artifact scope (W11-5c ruling 1, below);
        // a working-band EDGE has no business ARRIVING in an `apply_cas` BATCH —
        // working edge rows are minted ONLY through the GDD edge leg
        // (`advance_working_set` `EdgeOpen`/`EdgeClose`, D3s-1a), never a committed
        // `apply`/`apply_cas` write. A working-band edge here is a MIS-ROUTED write
        // (its promote/reconcile/abandon lifecycle lands in D3s-2 and runs through
        // the working-band leg, not this path), so reject it LOUD, zero writes.
        // (VeracityWrite already rejected every working-band row.)
        if let CasIntent::Structural { .. } = &expect.intent {
            // W11-5e: a caller-supplied working-band NODE CLOSE is an
            // ILLEGAL input class — working closes are minted by the coordinator's
            // generated close legs / advance_working_set, never a caller payload.
            // Kills the sol_b eviction-loss + sol_d resurrection doors before any
            // transaction opens (deterministic, zero writes). Working-band EDGES
            // (open OR closed) are the next guard's job (WorkingBandApply,
            // contract-locked) — the node arm here closes the door the Structural
            // working-band-NODE exemption otherwise left open.
            reject_structural_pre_closed_working_end(&cs)?;
            reject_working_band_edges(&cs)?;
            // W11-5c ruling 1 (scope arm): a working-band NODE is a GDD session
            // edit, and a GDD session pins ONE `ArtifactRef` — corpus scope has no
            // session band, so a corpus-scoped working mint would strand reconcile
            // residue no session can promote. Deterministic (no DB read), rejected
            // before the transaction opens; the SESSION-BAND arm runs in-txn below.
            reject_corpus_scope_working_band(&cs)?;
        }

        // The CAS gates `expect.node_id`: the batch MUST carry it, or the
        // expectation is meaningless (fail-loud rather than silently CAS one node
        // while writing an unrelated batch).
        if !matches!(&expect.intent, CasIntent::ConceptMutation { .. })
            && !cs.nodes.iter().any(|n| n.core.id == expect.node_id)
        {
            return Err(SqliteError::CasDrift {
                id: expect.node_id,
                cause: CasDriftCause::MalformedIntent,
                detail: "changeset does not contain the CAS-expected node".to_string(),
            });
        }

        // Every step of an attempt, BEGIN and COMMIT included, is inside the
        // retry: a lock failure anywhere leaves the attempt's outcome unknown.
        let this = self.clone();
        self.conn
            .with_conn(move |conn| {
                this.apply_cas_attempt(
                    conn,
                    &cs,
                    &expect,
                    batch_version,
                    CasAttemptOptions {
                        summary_vector: summary_vector.as_ref(),
                        landing,
                        receipt_routes: receipt_routes.as_deref(),
                        addressed_routes: addressed_routes.as_deref(),
                    },
                )
            })
            .await
    }

    /// One fresh-transaction attempt of [`apply_cas`](Self::apply_cas).
    ///
    /// Starts from the PRISTINE caller batch: non-EnrichmentSubmit intents
    /// graft enrichment + non-authoritative veracity in place, EnrichmentSubmit
    /// grafts every target field but the caller's enrichment, and a batch
    /// shared across attempts would carry attempt N's grafted values into
    /// attempt N+1's no-open-row branch as if they were the caller's.
    fn apply_cas_attempt(
        &self,
        conn: &mut Connection,
        cs: &ChangeSet,
        expect: &CasExpectation,
        batch_version: Option<Snapshot>,
        options: CasAttemptOptions<'_>,
    ) -> Result<ApplyReport, SqliteError> {
        let layout = self.layout();
        let CasAttemptOptions {
            summary_vector,
            landing,
            receipt_routes,
            addressed_routes,
        } = options;
        let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
        let artifact = match &cs.scope {
            Scope::Artifact(artifact) => Some(artifact),
            Scope::Corpus => None,
        };
        let mut cs_attempt = cs.clone();
        if let Some(routes) = receipt_routes {
            let valid = cs.evict_file_paths.is_empty()
                && routes.len() == cs.nodes.len()
                && cs.edges.len() == cs.nodes.len()
                && cs.nodes.iter().all(|node| {
                    node.core.kind == "work.receipt"
                        && node.version.is_open()
                        && routes
                            .iter()
                            .filter(|route| {
                                route.node_id == node.core.id
                                    && route.snapshot_start == node.version.snapshot_start
                            })
                            .count()
                            == 1
                        && cs
                            .edges
                            .iter()
                            .filter(|edge| {
                                edge.from == node.core.id
                                    && edge.relation_kind.as_deref() == Some("receipt_of")
                                    && edge.version == node.version
                            })
                            .count()
                            == 1
                });
            if !valid {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "receipt projection write must cover exactly the receipt node and edge batch".into(),
                });
            }
        }

        if let Some(routes) = addressed_routes {
            let items: Vec<_> = cs
                .nodes
                .iter()
                .filter(|node| {
                    matches!(
                        node.core.kind.as_str(),
                        "work.card" | "work.comment" | "work.question" | "work.answer"
                    )
                })
                .collect();
            if !cs.evict_file_paths.is_empty()
                || routes.len() != items.len()
                || items.iter().any(|node| {
                    routes
                        .iter()
                        .filter(|route| {
                            route.node_id == node.core.id
                                && route.snapshot_start == node.version.snapshot_start
                        })
                        .count()
                        != 1
                })
            {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "addressed metadata must cover exactly the Work item versions".into(),
                });
            }
        }
        let role = self.role;
        let (tx, format) = crate::schema::begin_checked_write(conn, role)?;
        let addressed_projection_ready = addressed_routes.is_some()
            && crate::work_receipts::addressed_state(&tx, scope_kind, artifact_id, branch)?.ready;
        let receipt_projection_ready = receipt_routes.is_some()
            && crate::work_receipts::projection_state(&tx, scope_kind, artifact_id, branch)?.ready;

        if let Some(artifact) = artifact {
            reject_applied_checkpoint(&tx, artifact, "apply_cas")?;
        }
        let cas_scope = LayoutScope {
            layout,
            scope_kind,
            artifact_id,
            branch,
        };
        cas_gate(
            &tx,
            &cas_scope,
            role,
            expect,
            &cs_attempt.nodes,
            &cs_attempt.edges,
        )?;

        if matches!(&expect.intent, CasIntent::ConceptMutation { .. }) {
            gate_membership_sources(&tx, layout, role, &cs_attempt)?;
        }

        // After the anchors, so a lost race on the rows themselves reports as
        // the drift it is; before the batch, so the mark is what every other
        // writer committed and nothing of ours.
        if landing == Landing::AboveHighWater {
            reject_stale_landing(&tx, scope_kind, artifact_id, branch, format, cs)?;
        }

        // W11-5c ruling 1 (session-band arm): a Structural working-band NODE
        // mint MUST land at the artifact SESSION BAND (`max(head, 1)`, read
        // in-txn from the ONE authoritative head source shared with `advance`/
        // `promote`), never a caller-trusted band. A retired band (< session)
        // is un-promotable — its `committed(N+1)` mapping already exists and
        // reconcile deletes it — and a leapfrog band (> session) commits a
        // phantom future. This closes the CAS door on the same authority the
        // `advance_working_set` open gate enforces (P3 retired + P7 leapfrog).
        // VeracityWrite batches carry no working row here (rejected pre-txn), so
        // gate on `Structural`.
        if let CasIntent::Structural { .. } = &expect.intent {
            reject_structural_working_band_authority(
                &tx,
                layout,
                scope_kind,
                artifact_id,
                branch,
                &cs_attempt,
            )?;
        }

        // Same-transaction carry-forward graft (see the method doc):
        // the open rows read here are pinned by this IMMEDIATE transaction's
        // write lock, so a concurrent in-place summary submit / veracity
        // write either happened-before (and is carried forward) or
        // serializes after this whole CAS write. Re-run on every retry
        // attempt — each fresh transaction sees fresh state.
        graft_open_carryforward(
            &tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            &mut cs_attempt.nodes,
            expect,
        )?;

        // The corpus leg of the concept substrate. It rides THIS transaction, so
        // a membership write that fails after it cannot leave the sense behind:
        // the whole multi-scope lowering lands or none of it does.
        if let CasIntent::ConceptMutation {
            mint: Some(mint), ..
        } = &expect.intent
        {
            let mut corpus_cs = ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![mint.node.clone()],
                edges: Vec::new(),
            };
            // A blank heal writes over a row that may already carry enrichment
            // and veracity the caller never read.
            graft_open_carryforward(&tx, layout, "corpus", "", "", &mut corpus_cs.nodes, expect)?;
            let corpus_scope = LayoutScope {
                layout,
                scope_kind: "corpus",
                artifact_id: "",
                branch: "",
            };
            let mint_outcome = write_batch(
                &tx,
                role,
                &corpus_scope,
                &corpus_cs,
                Some(mint.node.version.snapshot_start),
                true,
            )?;
            // The gates admit only an open mint at its own start, so this list
            // is empty today and the sweep reads nothing. Kept so a change
            // that lets this leg close a node window still retires its vector.
            crate::vector::sweep_orphan_embedding_windows(
                &tx,
                layout,
                "corpus",
                "",
                "",
                &mint_outcome.committed_node_closes,
            )?;
        }

        let write_outcome = write_batch(&tx, role, &cas_scope, &cs_attempt, batch_version, true)?;

        // After the batch, never before: its own closes are what clear the
        // edges it retires, and an edge committed since the caller read is
        // what this exists to catch. A create carries no edge, so an open
        // edge naming one was written by someone else onto a fresh identity.
        if let CasIntent::Retire {
            anchors, creates, ..
        } = &expect.intent
        {
            reject_dangling_edges(
                &tx,
                layout,
                scope_kind,
                artifact_id,
                branch,
                anchors.keys().chain(creates),
            )?;
            // A Compact file keeps receipts as table rows, which go with
            // their item in this write; a Legacy batch closes its receipt nodes.
            if format == BoardFormat::Compact {
                crate::work_receipts::remove_rows_of_closed_items(
                    &tx,
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                    anchors.keys(),
                )?;
            }
        }

        // After the submit, never before: the facet's own gate demands an
        // accepted non-empty summary on the open row, and this intent is what
        // puts it there.
        if let Some(write) = summary_vector {
            self.write_prevalidated_embedding_outcomes(
                &tx,
                &cs.scope,
                std::slice::from_ref(write),
            )?;
        }

        // Structural CAS has two distinct bands. A committed structural
        // re-ingest owns durable vector retirement just like ordinary
        // apply/candidate and closes the plan in this SAME transaction.
        // A working-band GDD edit is an overlay whose reconcile/promote
        // lifecycle owns its vector state, so it must not close durable
        // vector history here.
        if matches!(&expect.intent, CasIntent::Structural { .. })
            && batch_version.is_some_and(|snapshot| !is_gdd_working_band(snapshot))
        {
            crate::vector::close_retired_embedding_windows(
                &tx,
                layout,
                scope_kind,
                artifact_id,
                branch,
                &write_outcome.retired_embedding_windows,
            )?;
        }

        // Retirement is an invariant of the committed transaction, not of
        // one route or one intent: any node window this batch closes
        // outside the eviction plan would otherwise leave its embedding row
        // open, and `top_k` filters the EMBEDDING window. The working band
        // is exempt for the same reason as the close above — a GDD overlay's
        // promote/reconcile lifecycle owns durable vector state.
        //
        // The decision reads what this transaction CLOSED, never a summary
        // over what it was HANDED: a Structural batch may legitimately mix a
        // committed close with a working-band mint, and any aggregate over
        // the input ranks the working sibling highest, hiding the close.
        // Which identities to sweep is all this decides — each orphan's
        // ENDPOINT is its own node's close, read by the sweep itself, because
        // one batch may close many identities at many snapshots.
        crate::vector::sweep_orphan_embedding_windows(
            &tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            &write_outcome.committed_node_closes,
        )?;

        let mut report = ApplyReport::for_changeset(&cs_attempt);
        report.edges_written += write_outcome.copied_edges;
        report.windows_closed = write_outcome.windows_closed;

        if let Some(artifact) = artifact {
            bump_mutation_epoch(&tx, artifact)?;
        }
        if let Some(routes) = addressed_routes {
            crate::work_receipts::write_addressed_routes(
                &tx,
                scope_kind,
                artifact_id,
                branch,
                routes,
            )?;
            if addressed_projection_ready {
                tx.execute("UPDATE work_addressed_projection_state SET validated_generation=generation WHERE scope_kind=? AND artifact_id=? AND branch=?", (scope_kind,artifact_id,branch))?;
            }
        }
        if let Some(routes) = receipt_routes {
            crate::work_receipts::write_routes(&tx, scope_kind, artifact_id, branch, routes)?;
            if receipt_projection_ready {
                tx.execute(
                    "UPDATE work_receipt_projection_state SET validated_generation=generation WHERE scope_kind=? AND artifact_id=? AND branch=?",
                    (scope_kind, artifact_id, branch),
                )?;
            }
        }
        tx.commit()?;
        self.cas_commits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(report)
    }
}

#[cfg(test)]
impl SqliteStorage {
    /// TEST-ONLY fixture seed: runs `cs` through the SAME graph-table
    /// [`write_batch`] column path + window-close as [`SqliteStorage::apply`]
    /// but WITHOUT the public working-band guard ([`reject_working_band`]), so
    /// a test can construct pre-existing GDD working-band rows — the
    /// crashed/abandoned-session residue the guard forbids production writers
    /// from ever creating. It intentionally does NOT consume the returned
    /// embedding-close plan: raw fixtures must not manufacture production
    /// vector retirement. Never compiled into the shipping adapter.
    pub(crate) async fn seed_raw(&self, cs: ChangeSet) -> Result<(), SqliteError> {
        let layout = self.layout();
        let role = self.role;
        let batch_version = validate_batch(&cs)?;
        self.conn
            .with_conn(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
                let tx =
                    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                let artifact = match &cs.scope {
                    Scope::Artifact(artifact) => Some(artifact),
                    Scope::Corpus => None,
                };
                if let Some(artifact) = artifact {
                    reject_applied_checkpoint(&tx, artifact, "seed_raw")?;
                }
                let seed_scope = LayoutScope {
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                };
                let _ = write_batch(&tx, role, &seed_scope, &cs, batch_version, false)?;
                if let Some(artifact) = artifact {
                    bump_mutation_epoch(&tx, artifact)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }
}

pub(crate) use crate::window::is_gdd_working_band;

/// The clobber vocabulary is the PORT's: [`SqliteError::CasDrift`] maps to
/// `StorageError::CasDrift`, whose detail carries this text on a documented
/// route, so the double, the shared contract suite and the MCP boundary read
/// the same items. [`WindowBound`] is here for the same reason its siblings
/// are — the bound label is asserted against BOTH backends, so an adapter-local
/// spelling would be a second source for one contract.
pub(crate) use hylla_storage::{CasDriftCause, ClobberRemedy, REMEDY_MARKER, error::WindowBound};

/// Rejects LOUD when `offender` names a LIVE GDD working row that a COMMITTED
/// write would destroy. Two shapes reach it: an existing working OPEN row a
/// committed close is about to fold into the committed band, and a caller
/// PAYLOAD carrying a working stamp on either window end. Either way the
/// in-flight overlay would be lost with no history, since working rows carry
/// none. `advance_working`/`promote_working` own that band.
///
/// Surfaced as [`SqliteError::CasDrift`] naming `id` — the existing typed
/// variant, matching the VeracityWrite precedent above rather than widening the
/// sibling lane's error space. `id_raw` is the stored node id (or edge `from`
/// id): callers hold it as a raw column string, so it is parsed only on the
/// reject path. `kind` labels the write path, `remedy` is the caller's
/// (see [`ClobberRemedy`]) — the guard cannot know it. `end` is the bound the
/// offender came from, so the detail sends the reader to the column that
/// actually collided instead of the one a start-shaped caller happens to hold.
pub(crate) fn reject_working_clobber(
    id_raw: &str,
    offender: i64,
    end: WindowBound,
    kind: &str,
    remedy: ClobberRemedy,
) -> Result<(), SqliteError> {
    if is_gdd_working_band(Snapshot::new(offender)) {
        return Err(SqliteError::CasDrift {
            id: crate::reads::parse_node_id(id_raw)?,
            cause: CasDriftCause::WorkingBandClobber { remedy },
            detail: format!(
                "{kind} would close a LIVE GDD working open row ({end} {offender}) into the \
                 committed band — a committed apply must not clobber an in-flight edit \
                 (advance_working/promote_working own the working band). {REMEDY_MARKER} {remedy}."
            ),
        });
    }
    Ok(())
}

/// Rejects LOUD when a live containment edge on a grounding frontier sits in a
/// GDD working band. Sibling of [`reject_working_clobber`], NOT a call of it:
/// nothing here closes the edge, so the clobber sentence would name a fault
/// that did not happen. What is wrong is the GROUNDING — a claim about a
/// frontier another session is still editing is stale before it lands.
///
/// The remedy is the caller's ([`ClobberRemedy`]) and rendered through the same
/// [`REMEDY_MARKER`] tail, so remedy text stays in the port's ONE Display impl
/// and the receiving agent gets the same actionable ending from every refusal.
fn reject_working_frontier(
    id_raw: &str,
    edge_start: i64,
    remedy: ClobberRemedy,
) -> Result<(), SqliteError> {
    if is_gdd_working_band(Snapshot::new(edge_start)) {
        return Err(SqliteError::CasDrift {
            id: crate::reads::parse_node_id(id_raw)?,
            cause: CasDriftCause::FrontierMidEdit { remedy },
            detail: format!(
                "the grounding frontier is mid-edit: a live contains edge sits in a GDD working \
                 band ({} {edge_start}), so no committed grounding claim can be made \
                 about this frontier. {REMEDY_MARKER} {remedy}.",
                WindowBound::Start
            ),
        });
    }
    Ok(())
}

/// Rejects a [`ChangeSet`] (the GENERAL, non-GDD write unit) whose any
/// node/edge `snapshot_start` OR `snapshot_end` lands in a GDD working band — the
/// systemic guard that closes the raw-`+1` mint class (F1): such a row reads
/// as an open edit session, which blocks every later ingest and which an
/// abandon deletes, so accepting it is data loss. Working-band writes are legitimate ONLY
/// through `advance_working`/`promote_working` (the GDD leg), never `apply`.
/// Checked BEFORE any write, so a rejection guarantees zero writes.
///
/// Both window ends are scanned (K1, runtime-proven probe5): a committed
/// `snapshot_start` closed INTO the working band (`snapshot_end % SCALE != 0`) is
/// NOT the row a working-band sweep deletes — it is the row the sweep
/// RESURRECTS (`UPDATE ... SET snapshot_end = NULL`, [`crate::reconcile`]). A
/// `VeracityWrite` batch carrying an unnamed sibling closed at a working-band
/// `snapshot_end` thus passed the old `snapshot_start`-only scan (`Ok`), then an
/// abandon re-opened the closed window — a phantom resurrection the CAS
/// exists to forbid. Scanning `snapshot_end` too rejects it LOUD, zero writes.
///
/// Applied to `apply_cas` ONLY under [`CasIntent::VeracityWrite`] (a committed
/// paper-root write, MAJOR-2): the `Structural` GDD graph-leg arm is
/// EXEMPT because its working-band writes are the legitimate edit path.
///
/// # Errors
/// [`SqliteError::WorkingBandApply`] carrying the first offending snapshot (its
/// `snapshot_start` field is the window-end value when the end is the offender —
/// the offending snapshot, not necessarily a start).
fn reject_working_band(cs: &ChangeSet) -> Result<(), SqliteError> {
    // Flatten each window to BOTH its ends: a committed start closed into the
    // working band is a reconcile-resurrection hazard, not just a working start.
    let node_snaps = cs
        .nodes
        .iter()
        .flat_map(|n| std::iter::once(n.version.snapshot_start).chain(n.version.snapshot_end));
    let edge_snaps = cs
        .edges
        .iter()
        .flat_map(|e| std::iter::once(e.version.snapshot_start).chain(e.version.snapshot_end));
    let offender = node_snaps
        .chain(edge_snaps)
        .find(|s| is_gdd_working_band(*s));
    if let Some(s) = offender {
        return Err(SqliteError::WorkingBandApply {
            snapshot_start: s.value(),
        });
    }
    Ok(())
}

/// Rejects an `apply_cas` batch (AF7(c)) carrying an EDGE whose `snapshot_start`
/// or `snapshot_end` lands in a GDD working band.
///
/// SUPERSEDED CONTRACT (D3s-1a): edges CAN now carry a working band — but ONLY
/// through the GDD edge leg [`SqliteStorage::advance_working_set`]
/// (`EdgeOpen`/`EdgeClose`), never a committed `apply`/`apply_cas` write. A
/// working-band edge ARRIVING in this batch is therefore a MIS-ROUTED write, not
/// legitimate working residue: `apply_cas` writes committed content, so it must
/// refuse a working-band edge and send it back through the working-band leg.
/// [`SqliteStorage::promote_working`] + [`crate::reconcile`] NOW re-stamp/sweep
/// working EDGE rows too (D3s-2 landed — promote.rs edge leg + reconcile
/// reopen-edge sweep). Edges stay mint-only (D3s-1a: no committed edge is closed
/// INTO a band), so this committed-write reject is the only door that must still
/// turn a working-band edge away.
///
/// Applied to the `Structural` GDD arm, which EXEMPTS working-band NODES (the
/// legitimate in-session edit path) via the `reject_working_band` skip but whose
/// edges must still land committed. The `VeracityWrite` arm already rejects ALL
/// working-band rows (nodes included) via [`reject_working_band`]. Checked before
/// any transaction opens, so a rejection guarantees zero writes.
///
/// # Errors
/// [`SqliteError::WorkingBandApply`] carrying the first offending edge snapshot.
fn reject_working_band_edges(cs: &ChangeSet) -> Result<(), SqliteError> {
    let offender = cs
        .edges
        .iter()
        .flat_map(|e| std::iter::once(e.version.snapshot_start).chain(e.version.snapshot_end))
        .find(|s| is_gdd_working_band(*s));
    if let Some(s) = offender {
        return Err(SqliteError::WorkingBandApply {
            snapshot_start: s.value(),
        });
    }
    Ok(())
}

/// W11-5e PRE-CLOSED WORKING-END door removal: rejects a `Structural`
/// `apply_cas` batch carrying a caller-supplied NODE whose `snapshot_end` is
/// `Some` AND lands in a GDD working band.
///
/// A working-band CLOSE is minted EXCLUSIVELY by the coordinator's generated
/// close legs ([`close_open_node_window`], run inside [`write_batch`]) or by
/// [`SqliteStorage::advance_working_set`] — NEVER a caller `ChangeSet` payload.
/// The `Structural` arm otherwise EXEMPTS working-band NODES (the legit
/// in-session first-edit OPEN mint, `snapshot_end` None), which left a
/// caller-supplied working-band NODE END as the door two executed MAJORs walked
/// past the session-band authority (both crafted the working END at the session
/// band, so [`reject_structural_working_band_authority`] waved them through):
/// - `sol_b` EVICTION LOSS: a working-END-ONLY carrier (committed `snapshot_start`,
///   working `snapshot_end`) keeps [`validate_batch`]'s `batch_version` — the MAX
///   over version_STARTS only — COMMITTED, so [`evict_paths`] closes UNRELATED
///   committed rows at a `% SCALE == 0` end INVISIBLE to every reconcile/abandon
///   reopen arm → permanent silent loss (a legit working edit closes evict targets
///   at a working end the sweep can reopen; the committed start subverts that).
/// - `sol_d` RESURRECTION: the same-PK `ON CONFLICT (…, snapshot_start) DO UPDATE
///   SET snapshot_end` upsert lets a caller row REWRITE a CLOSED committed deletion's
///   `snapshot_end` into the working band → later-truth EVIDENCE DESTROYED → a
///   later working-band sweep or abandon resurrects the
///   committed-deleted identity (the guard defeated by evidence destruction, not
///   predicate bypass).
///
/// EDGES need no arm here: a working-band EDGE (start OR end) is ALREADY rejected
/// by [`reject_working_band_edges`] (typed [`SqliteError::WorkingBandApply`],
/// contract-locked) — committed `apply_cas` never carries a working edge, opened
/// OR closed, so the edge pre-closed-end class was never a live door. Scanning
/// edges here too would only re-type that contract-locked reject.
///
/// Deterministic (no DB read) so it runs BEFORE any transaction opens — a
/// rejection guarantees ZERO writes. Surfaced as [`SqliteError::CasDrift`] (the
/// stale-anchor-class fault CAS callers already branch on, matching the sibling
/// working-band-authority rejects) naming the offending node id.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the first node closed into a working band.
fn reject_structural_pre_closed_working_end(cs: &ChangeSet) -> Result<(), SqliteError> {
    if let Some(n) = cs
        .nodes
        .iter()
        .find(|n| n.version.snapshot_end.is_some_and(is_gdd_working_band))
    {
        return Err(SqliteError::CasDrift {
            id: n.core.id.clone(),
            cause: CasDriftCause::WorkingBandAuthority,
            detail: format!(
                "Structural CAS carries a caller NODE closed into a GDD working band \
                 ({} {}) — a working-band close is minted only by the coordinator's \
                 generated close legs or advance_working_set, never a caller payload (the sol_b \
                 eviction-loss / sol_d resurrection door)",
                WindowBound::End,
                n.version.snapshot_end.map_or(0, |s| s.value())
            ),
        });
    }
    Ok(())
}

/// W11-5c ruling 1 (scope arm): rejects a `Structural` `apply_cas` batch that
/// mints a GDD working-band NODE at a NON-artifact (corpus) scope. A working
/// band is a live GDD session overlay, and a GDD session pins exactly ONE
/// `ArtifactRef` ([`hylla_model::Scope::Artifact`]); corpus scope has no session
/// and thus no [`crate::advance::artifact_head_committed_band`] to authorize a
/// band, so a corpus working mint would strand reconcile residue no promote/
/// reconcile can ever reach (both key on `(artifact_id, branch)`). Deterministic
/// — no DB read — so it runs BEFORE the transaction opens; the session-band
/// equality arm ([`reject_structural_working_band_authority`]) runs in-txn.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the first corpus-scoped working-band node.
fn reject_corpus_scope_working_band(cs: &ChangeSet) -> Result<(), SqliteError> {
    if matches!(cs.scope, Scope::Artifact(_)) {
        return Ok(());
    }
    let offender = cs.nodes.iter().find(|n| {
        is_gdd_working_band(n.version.snapshot_start)
            || n.version.snapshot_end.is_some_and(is_gdd_working_band)
    });
    if let Some(n) = offender {
        return Err(SqliteError::CasDrift {
            id: n.core.id.clone(),
            cause: CasDriftCause::WorkingBandAuthority,
            detail: "Structural CAS mints a GDD working-band node at non-artifact (corpus) scope \
                     — working bands are artifact-keyed (a session pins one ArtifactRef); a corpus \
                     working write has no session band and strands reconcile residue"
                .to_string(),
        });
    }
    Ok(())
}

/// W11-5c ruling 1 (session-band arm): rejects a `Structural` `apply_cas` batch
/// whose ANY working-band node snapshot (start OR end) lands at a band other than
/// the artifact SESSION BAND `max(head, 1)`, where `head` is
/// [`crate::advance::artifact_head_committed_band`] read IN-TXN — the ONE
/// authoritative head source shared with the `advance_working_set` open gate and
/// `promote_working`'s forward guard, so the CAS door and the working-band leg
/// can never disagree on "the current band".
///
/// This closes the SECOND public authority door the W11-5b falsification opened:
/// before this, `apply_cas(Structural)` minted working NODES at ANY caller band
/// (executed: a RETIRED band `< session` whose `committed(N+1)` mapping already
/// exists, so promote conflicts and reconcile deletes it — P3; and a LEAPFROG
/// band `> session` — P7). The `max(_, 1)` clamp matches `crate::advance::derive_new_snapshot`
/// so a band-0/no-committed-content artifact authorizes exactly band 1 (a real
/// working row), never band 0's fake-committed `working(0,1) == 1`. Corpus scope
/// is already rejected pre-txn ([`reject_corpus_scope_working_band`]), so a
/// working row reaching here is artifact-scoped.
///
/// PURE read (one aggregate); a committed-only batch (no working node) exits
/// before the read. Runs after [`cas_gate`], before any write, so a rejection
/// leaves ZERO writes across the whole CAS.
///
/// SELF-ADVANCE CEILING (W11-5d ruling 2, the executed PROBE-X kill): once a
/// working node is present, the batch may NOT also carry a COMMITTED row (node OR
/// edge, on EITHER endpoint) whose band EXCEEDS the pre-write session base
/// `max(head, 1)`. Before this, a single atomic batch `[X@committed(5),
/// A@working(1,1)]` passed — the session-band arm compared `A`'s band against the
/// PRE-write head (1), then the batch's own `X@committed(5)` advanced head past the
/// mint, stranding an un-promotable working edit reconcile silently sweeps. The
/// letter of the session-band rule held; its INTENT was violable in one batch.
/// Working mints and head-advancing committed writes never legitimately share a
/// Structural batch (a GDD first edit closes the committed row it edits at its OWN
/// band `== head`, never opens a higher committed row), so this is a LOUD
/// [`SqliteError::CasDrift`], zero writes. A committed row AT or BELOW the session
/// base (the edited row's own close, band `<= head`) is fine — only a band strictly
/// above the base is a self-advance.
///
/// # Errors
/// - [`SqliteError::CasDrift`] naming the first off-band working node, or (ceiling)
///   the first committed row whose band exceeds the session base.
/// - [`SqliteError::Backend`] if the in-txn head read hits transient lock
///   contention (the caller retries under the CAS lock budget).
fn reject_structural_working_band_authority(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    cs: &ChangeSet,
) -> Result<(), SqliteError> {
    // Committed-only re-ingest carries no working row — nothing to gate, skip the
    // head read entirely.
    let has_working = cs.nodes.iter().any(|n| {
        is_gdd_working_band(n.version.snapshot_start)
            || n.version.snapshot_end.is_some_and(is_gdd_working_band)
    });
    if !has_working {
        return Ok(());
    }
    let head =
        crate::advance::artifact_head_committed_band(tx, layout, scope_kind, artifact_id, branch)?;
    let session_band = head.max(1);
    for n in &cs.nodes {
        for snap in [Some(n.version.snapshot_start), n.version.snapshot_end]
            .into_iter()
            .flatten()
        {
            if is_gdd_working_band(snap) && snap.band() != session_band {
                return Err(SqliteError::CasDrift {
                    id: n.core.id.clone(),
                    cause: CasDriftCause::WorkingBandAuthority,
                    detail: format!(
                        "Structural CAS mints working-band node {id} at band {band}, but the \
                         artifact session band is max(head_committed_band {head}, 1) = \
                         {session_band} — a retired or leapfrogged band strands an un-promotable \
                         edit (reconcile deletes it)",
                        id = n.core.id.as_str(),
                        band = snap.band(),
                    ),
                });
            }
        }
    }
    // SELF-ADVANCE CEILING (W11-5d ruling 2): with a working mint in the batch, a
    // COMMITTED snapshot (start or end, node OR edge) whose band exceeds
    // `session_band` would head-advance PAST the mint in the same atomic write —
    // reject. A committed snapshot is one NOT in a working band; its band is
    // `snap.band()` (raw sub-`SCALE` rows resolve to band 0, always `<= session`).
    for n in &cs.nodes {
        for snap in [Some(n.version.snapshot_start), n.version.snapshot_end]
            .into_iter()
            .flatten()
        {
            if !is_gdd_working_band(snap) && snap.band() > session_band {
                return Err(SqliteError::CasDrift {
                    id: n.core.id.clone(),
                    cause: CasDriftCause::WorkingBandAuthority,
                    detail: format!(
                        "Structural CAS batch carries a working mint AND a committed node {id} at \
                         band {band} above the session base max(head {head}, 1) = {session_band} \
                         — head-advancing committed writes and working mints never share one \
                         Structural batch (the mint would strand un-promotable)",
                        id = n.core.id.as_str(),
                        band = snap.band(),
                    ),
                });
            }
        }
    }
    for e in &cs.edges {
        for snap in [Some(e.version.snapshot_start), e.version.snapshot_end]
            .into_iter()
            .flatten()
        {
            if !is_gdd_working_band(snap) && snap.band() > session_band {
                return Err(SqliteError::CasDrift {
                    id: e.from.clone(),
                    cause: CasDriftCause::WorkingBandAuthority,
                    detail: format!(
                        "Structural CAS batch carries a working mint AND a committed edge \
                         {from}->{to} at band {band} above the session base max(head {head}, 1) = \
                         {session_band} — head-advancing committed writes and working mints never \
                         share one Structural batch",
                        from = e.from.as_str(),
                        to = e.to.as_str(),
                        band = snap.band(),
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Detects a batch carrying TWO+ rows for ONE node/edge identity (H1/J1,
/// runtime-proven BLOCKER; the reject extends to plain `apply`).
/// [`write_batch`] applies batch rows IN ORDER, each an idempotent
/// `ON CONFLICT (… snapshot_start) DO UPDATE` upsert; a second row at the same
/// `snapshot_start` OVERWRITES the first in place — INCLUDING its `snapshot_end`
/// and `veracity`. A batch `[thing@c2 open, thing[c2,c3) closed]` thus lands the
/// identity with NO open row while the per-row eviction re-add filter (which sees
/// the open row) still treats it as re-added — stranding a dangling open incident
/// edge with the node absent at HEAD (PROBE-D). The SAME clobber hazard exists for
/// EDGES (J1, `dupattack2`): [`apply_edge`]'s ON CONFLICT upsert lets a second row
/// for one edge identity clobber the first, landing it with NO open row yet
/// returning `Ok`.
///
/// A duplicate identity in ONE batch is therefore ALWAYS a deterministic caller
/// bug on BOTH write paths — the `apply_cas` gate anchors one lineage, and plain
/// `apply`'s outcome would otherwise depend on batch order, which is not a
/// benign last-wins. The two callers wrap this into their own typed variant
/// ([`SqliteError::CasDrift`] for CAS, [`SqliteError::DuplicateBatchIdentity`] for
/// plain apply); both check it BEFORE any transaction opens, so a rejection
/// guarantees zero writes.
///
/// Edge identity = the ON CONFLICT key MINUS `snapshot_start`:
/// `(from, to, edge_family, relation_kind)` (scope is uniform per batch,
/// [`validate_batch`]); empty-string encodes `relation_kind = None`, exactly as
/// [`apply_edge`] stores it — so two rows for one lineage at ANY version match.
///
/// Returns `Some((id, detail))` naming the first duplicate (edge names its
/// `from`), or `None` when every identity is unique.
fn find_duplicate_identity(cs: &ChangeSet) -> Option<(NodeId, String)> {
    let mut seen: BTreeSet<&NodeId> = BTreeSet::new();
    for node in &cs.nodes {
        if !seen.insert(&node.core.id) {
            return Some((
                node.core.id.clone(),
                format!(
                    "batch carries multiple rows for one node identity ({})",
                    node.core.id.as_str()
                ),
            ));
        }
    }
    let mut seen_edges: BTreeSet<(&str, &str, &str, &str)> = BTreeSet::new();
    for edge in &cs.edges {
        let key = (
            edge.from.as_str(),
            edge.to.as_str(),
            edge.edge_family.as_str(),
            edge.relation_kind.as_deref().unwrap_or(""),
        );
        if !seen_edges.insert(key) {
            return Some((
                edge.from.clone(),
                format!(
                    "batch carries multiple rows for one edge identity ({}->{} family={} relation={})",
                    edge.from.as_str(),
                    edge.to.as_str(),
                    edge.edge_family.as_str(),
                    edge.relation_kind.as_deref().unwrap_or("<none>"),
                ),
            ));
        }
    }
    None
}

/// Rejects a [`CasIntent::VeracityWrite`] batch that does NOT strictly advance an
/// anchored node past its `expected_snapshot_start`. A same-`snapshot_start`
/// veracity write upserts IN PLACE (no window close), so two writers reading the
/// same open row would both pass the gate and the second would silently clobber
/// the first (lost update). Requiring an advance makes the second collide on the
/// version anchor instead. Checked BEFORE any transaction opens, so a rejection
/// guarantees zero writes; a caller retries idempotency by read-check-skip, never
/// a re-issued same-version write.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the first anchored node whose batch row fails
/// to advance (or is absent from the batch — an anchored node whose veracity the
/// caller claims to write MUST be present to write it).
fn reject_non_advancing_veracity(
    cs: &ChangeSet,
    anchors: &BTreeMap<NodeId, VeracityAnchor>,
) -> Result<(), SqliteError> {
    for (id, anchor) in anchors {
        let Some(node) = cs.nodes.iter().find(|n| &n.core.id == id) else {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: "veracity anchor names a node absent from the batch".to_string(),
            });
        };
        // The batch row for an anchored node MUST land at HEAD (G4): a
        // pre-closed window (`snapshot_end = Some(_)`) would advance past the
        // anchor yet leave the identity with NO open row — a silent-eviction the
        // CAS otherwise succeeds through, so the very veracity we claim to write
        // lands on a dead row. Reject LOUD before any transaction opens.
        if node.version.is_closed() {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: "veracity write batch row is closed (version_end set) but must land open at HEAD".to_string(),
            });
        }
        if node.version.snapshot_start <= anchor.expected_snapshot_start {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: format!(
                    "veracity write must advance version_start past {} but batch row is {} \
                     (same-version in-place write / competing writer)",
                    anchor.expected_snapshot_start.value(),
                    node.version.snapshot_start.value()
                ),
            });
        }
    }
    Ok(())
}

/// Validates the closed enrichment-submit batch vocabulary + the caller's own
/// enrichment payload before opening a transaction. The in-transaction state
/// predicates (target/child open rows, containment frontier) live in
/// [`cas_gate`]; this guard keeps an otherwise-valid enrichment anchor from
/// authorizing unrelated graph writes ("CAS smuggling"), refuses a second
/// summary on a version that already holds its own (a carried `review_due`
/// summary is a placeholder one submit replaces), and keeps the pass counter one
/// past the prior so a stale payload cannot masquerade as a fresh review.
fn validate_enrichment_submit_batch(
    cs: &ChangeSet,
    gated_id: &NodeId,
    expected_snapshot_start: Snapshot,
    expected_content_fingerprint: &hylla_model::HashHex,
    expected_prior_enrichment: Option<&Enrichment>,
) -> Result<(), SqliteError> {
    let malformed = |detail: &str| SqliteError::CasDrift {
        id: gated_id.clone(),
        cause: CasDriftCause::MalformedIntent,
        detail: detail.to_string(),
    };
    // Artifact-only: containment children and the enrichment frontier are an
    // artifact concept; a corpus-scoped submit has no `contains` frontier to
    // ground against and would gate nothing.
    if !matches!(cs.scope, Scope::Artifact(_)) {
        return Err(malformed(
            "EnrichmentSubmit requires an artifact-scoped batch",
        ));
    }
    if !cs.evict_file_paths.is_empty() {
        return Err(malformed("EnrichmentSubmit batch carries evict_file_paths"));
    }
    if !cs.edges.is_empty() {
        return Err(malformed("EnrichmentSubmit batch carries edges"));
    }
    if cs.nodes.len() != 1 || cs.nodes[0].core.id != *gated_id {
        return Err(malformed(
            "EnrichmentSubmit batch must contain exactly the one CAS-target node",
        ));
    }
    let target = &cs.nodes[0];
    // BOTH window ends scanned with the canonical predicate (K1): a committed
    // start closed INTO the working band is the row `reconcile` RESURRECTS, not
    // the row it deletes, so a start-only scan lets a phantom resurrection past.
    //
    // Raised THROUGH the clobber producer: the payload IS the row the agent
    // grounded on, so a working stamp on it means a GDD session moved the target
    // under a submit already in flight — precisely the state
    // [`reject_working_clobber`] names. `WorkingBandApply` carries no detail and
    // no remedy, so it reaches the enrichment agent untagged with nothing it can
    // act on; the agent holds no session authority, hence
    // [`ClobberRemedy::EnrichmentSubmit`].
    for (end, snapshot) in std::iter::once((WindowBound::Start, target.version.snapshot_start))
        .chain(target.version.snapshot_end.map(|s| (WindowBound::End, s)))
    {
        reject_working_clobber(
            gated_id.as_str(),
            snapshot.value(),
            end,
            "enrichment submit payload",
            ClobberRemedy::EnrichmentSubmit,
        )?;
    }
    if target.version.is_closed() {
        return Err(malformed(
            "EnrichmentSubmit target payload must be an open window",
        ));
    }
    // In-place by construction: an enrichment submit never advances lineage, so
    // a payload at any other `snapshot_start` is a mis-routed structural write.
    if target.version.snapshot_start != expected_snapshot_start {
        return Err(malformed(
            "EnrichmentSubmit target payload must write in place at expect.expected_version_start",
        ));
    }
    if target.core.content_fingerprint() != *expected_content_fingerprint {
        return Err(malformed(
            "EnrichmentSubmit target payload content_fingerprint does not match the expected anchor",
        ));
    }

    let Some(enrichment) = target.enrichment.as_ref() else {
        return Err(malformed(
            "EnrichmentSubmit target must carry the submitted enrichment",
        ));
    };
    if enrichment.status != EnrichmentStatus::Enriched {
        return Err(malformed(
            "EnrichmentSubmit target enrichment must have status Enriched",
        ));
    }
    // A submit is the completion of a review pass, so it can never simultaneously
    // declare itself stale — accepting `review_due` would immediately re-queue the
    // node the submit just satisfied.
    if enrichment.review_due {
        return Err(malformed(
            "EnrichmentSubmit target enrichment must not be review_due",
        ));
    }
    // A version holds one summary. A carried summary, marked `review_due`, is
    // a placeholder that one submit replaces. Refusing any other accepted prior
    // here is enough for a racer too: the in-transaction anchor requires the
    // open row's enrichment to equal this prior exactly, and the submit that
    // replaced a carried summary cleared its flag, so no submit lands on a row
    // that already holds a summary written for it.
    if expected_prior_enrichment
        .is_some_and(|prior| prior.status == EnrichmentStatus::Enriched && !prior.review_due)
    {
        return Err(malformed(
            "EnrichmentSubmit target already holds an accepted summary; a version holds one summary",
        ));
    }
    let prior_pass = expected_prior_enrichment.map_or(0, |prior| prior.review_pass);
    let Some(expected_pass) = prior_pass.checked_add(1) else {
        return Err(malformed(
            "EnrichmentSubmit review_pass would overflow past the prior pass",
        ));
    };
    if enrichment.review_pass != expected_pass {
        return Err(malformed(
            "EnrichmentSubmit review_pass must be exactly one past the expected prior pass",
        ));
    }
    Ok(())
}

/// Validates the corpus-scope sense an artifact-scoped membership batch mints
/// in its own transaction. The mint rides the INTENT rather than the batch
/// because a [`ChangeSet`] is single-scope, so this guard is what keeps the
/// second scope as narrow as the first: one open, committed, trim-nonblank
/// `concept.Concept` row, at the gated identity, carrying nothing else.
fn validate_concept_mint(
    cs: &ChangeSet,
    gated_id: &NodeId,
    anchors: &BTreeMap<NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    retirements: &BTreeSet<NodeId>,
    mint: &hylla_storage::traits::ConceptMint,
) -> Result<(), SqliteError> {
    let malformed = |id: NodeId, detail: &str| SqliteError::CasDrift {
        id,
        cause: CasDriftCause::MalformedIntent,
        detail: detail.to_string(),
    };
    let node = &mint.node;
    if !matches!(cs.scope, Scope::Artifact(_)) {
        return Err(malformed(
            gated_id.clone(),
            "only an artifact-scoped ConceptMutation may carry a corpus mint",
        ));
    }
    if node.core.scope != Scope::Corpus {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint must be corpus-scoped",
        ));
    }
    if node.core.id != *gated_id {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint must be the gated node_id",
        ));
    }
    if !anchors.contains_key(&node.core.id) {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint is not an anchored exact concept",
        ));
    }
    if retirements.contains(&node.core.id) {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation cannot mint and retire one exact concept",
        ));
    }
    if node.core.kind.as_str() != "concept.Concept" {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint must carry concept.Concept",
        ));
    }
    if node.version.is_closed() {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint payload must be open",
        ));
    }
    if is_gdd_working_band(node.version.snapshot_start) {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint payload must use a committed version_start",
        ));
    }
    if node
        .core
        .content
        .as_deref()
        .is_none_or(|content| content.trim().is_empty())
    {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint content must be non-blank",
        ));
    }
    let anchor = anchors
        .get(&node.core.id)
        .expect("mint anchor presence was checked");
    if anchor.expected_snapshot_start != node.version.snapshot_start {
        return Err(malformed(
            node.core.id.clone(),
            "ConceptMutation mint anchor lineage must equal the minted version_start",
        ));
    }
    // Under `Missing` the in-transaction gate proves physical absence, so no
    // live alias can exist; a non-empty inventory would be an assertion the
    // skipped liveness check is the only thing that could have refuted.
    if mint.expected == InitializeContentExpected::Missing && !anchor.expected_aliases.is_empty() {
        return Err(malformed(
            node.core.id.clone(),
            "a Missing ConceptMutation mint cannot anchor live aliases",
        ));
    }
    Ok(())
}

/// Validates the closed concept-mutation batch vocabulary before opening a
/// transaction. The in-transaction state predicates live in [`cas_gate`]; this
/// guard prevents an otherwise-valid anchor from authorizing unrelated graph
/// writes ("CAS smuggling").
fn validate_concept_mutation_batch(
    cs: &ChangeSet,
    gated_id: &NodeId,
    anchors: &BTreeMap<NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    retirements: &BTreeSet<NodeId>,
    mint: Option<&hylla_storage::traits::ConceptMint>,
) -> Result<(), SqliteError> {
    let malformed = |id: NodeId, detail: &str| SqliteError::CasDrift {
        id,
        cause: CasDriftCause::MalformedIntent,
        detail: detail.to_string(),
    };
    if anchors.is_empty() {
        return Err(malformed(
            gated_id.clone(),
            "ConceptMutation anchors map is empty",
        ));
    }
    if !anchors.contains_key(gated_id) {
        return Err(malformed(
            gated_id.clone(),
            "ConceptMutation anchors map omits the gated node_id",
        ));
    }
    if let Some(id) = retirements.iter().find(|id| !anchors.contains_key(*id)) {
        return Err(malformed(
            id.clone(),
            "ConceptMutation retirement is not an anchored exact concept",
        ));
    }
    if !cs.evict_file_paths.is_empty() {
        return Err(malformed(
            gated_id.clone(),
            "ConceptMutation batch carries evict_file_paths",
        ));
    }
    let working_offender =
        cs.nodes
            .iter()
            .flat_map(|n| std::iter::once(n.version.snapshot_start).chain(n.version.snapshot_end))
            .chain(cs.edges.iter().flat_map(|e| {
                std::iter::once(e.version.snapshot_start).chain(e.version.snapshot_end)
            }))
            .find(|snapshot| is_gdd_working_band(*snapshot));
    if let Some(snapshot) = working_offender {
        return Err(malformed(
            gated_id.clone(),
            &format!(
                "ConceptMutation batch carries GDD working-band snapshot {}",
                snapshot.value()
            ),
        ));
    }
    if cs.nodes.is_empty() && cs.edges.is_empty() {
        return Err(malformed(
            gated_id.clone(),
            "ConceptMutation batch is empty",
        ));
    }
    if let Some(mint) = mint {
        validate_concept_mint(cs, gated_id, anchors, retirements, mint)?;
    }

    match &cs.scope {
        Scope::Artifact(_) => {
            if !retirements.is_empty() {
                return Err(malformed(
                    gated_id.clone(),
                    "artifact-scoped ConceptMutation cannot retire corpus concepts",
                ));
            }
            if !cs.nodes.is_empty() {
                return Err(malformed(
                    gated_id.clone(),
                    "artifact-scoped ConceptMutation must be edge-only",
                ));
            }
            for edge in &cs.edges {
                if edge.edge_family != EdgeFamily::DependsOn
                    || edge.relation_kind.as_deref() != Some("expresses")
                {
                    return Err(malformed(
                        edge.from.clone(),
                        "artifact-scoped ConceptMutation may carry only depends_on/expresses edges",
                    ));
                }
                if !anchors.contains_key(&edge.to) {
                    return Err(malformed(
                        edge.to.clone(),
                        "expresses edge targets an unanchored exact concept",
                    ));
                }
            }
        }
        Scope::Corpus => {
            let mut alias_owners = BTreeMap::<NodeId, NodeId>::new();
            for (target, anchor) in anchors {
                for alias in &anchor.expected_aliases {
                    if let Some(first) = alias_owners.insert(alias.clone(), target.clone())
                        && first != *target
                    {
                        return Err(malformed(
                            alias.clone(),
                            "one expected live alias appears under multiple anchored targets",
                        ));
                    }
                }
            }
            let expected_aliases = alias_owners.keys().cloned().collect::<BTreeSet<_>>();
            for node in &cs.nodes {
                let retired = retirements.contains(&node.core.id);
                let expected_alias = expected_aliases.contains(&node.core.id);
                if node.core.kind.as_str() == "concept.ConceptAlias"
                    && node.version.is_open()
                    && retirements
                        .iter()
                        .any(|target| node.core.content.as_deref() == Some(target.as_str()))
                {
                    return Err(malformed(
                        node.core.id.clone(),
                        "open concept alias cannot target a concept retiring in the same mutation",
                    ));
                }
                if !retired && !expected_alias {
                    return Err(malformed(
                        node.core.id.clone(),
                        "corpus ConceptMutation carries an unanchored concept/alias node",
                    ));
                }
                if retired {
                    let closes_concept =
                        node.core.kind.as_str() == "concept.Concept" && node.version.is_closed();
                    let replaces_with_alias =
                        node.core.kind.as_str() == "concept.ConceptAlias" && node.version.is_open();
                    if !closes_concept && !replaces_with_alias {
                        return Err(malformed(
                            node.core.id.clone(),
                            "retirement row must close concept.Concept or replace it with an open concept.ConceptAlias",
                        ));
                    }
                    if replaces_with_alias {
                        let anchor = anchors
                            .get(&node.core.id)
                            .expect("retirement subset was validated");
                        if node.version.snapshot_start <= anchor.expected_snapshot_start {
                            return Err(malformed(
                                node.core.id.clone(),
                                "canonical-to-alias replacement must advance version_start past the concept anchor",
                            ));
                        }
                    }
                } else if node.core.kind.as_str() != "concept.ConceptAlias" {
                    return Err(malformed(
                        node.core.id.clone(),
                        "expected alias mutation must carry concept.ConceptAlias",
                    ));
                }
            }
            for retirement in retirements {
                if !cs.nodes.iter().any(|node| &node.core.id == retirement) {
                    return Err(malformed(
                        retirement.clone(),
                        "ConceptMutation retirement has no matching corpus node mutation",
                    ));
                }
            }
            let allowed_alias_sources = expected_aliases
                .into_iter()
                .chain(retirements.iter().cloned())
                .collect::<BTreeSet<_>>();
            let batch_alias_nodes = cs
                .nodes
                .iter()
                .filter(|node| node.core.kind.as_str() == "concept.ConceptAlias")
                .map(|node| node.core.id.clone())
                .collect::<BTreeSet<_>>();
            for retirement in retirements {
                let anchor = anchors
                    .get(retirement)
                    .expect("retirement subset was validated");
                if let Some(unpaired) = anchor
                    .expected_aliases
                    .iter()
                    .find(|alias| !batch_alias_nodes.contains(*alias))
                {
                    return Err(malformed(
                        unpaired.clone(),
                        "retiring a concept requires a paired mutation for every expected live alias",
                    ));
                }
            }
            for edge in &cs.edges {
                if edge.edge_family != EdgeFamily::DependsOn
                    || edge.relation_kind.as_deref() != Some("alias-of")
                {
                    return Err(malformed(
                        edge.from.clone(),
                        "corpus ConceptMutation may carry only depends_on/alias-of edges",
                    ));
                }
                if !allowed_alias_sources.contains(&edge.from)
                    || !batch_alias_nodes.contains(&edge.from)
                {
                    return Err(malformed(
                        edge.from.clone(),
                        "alias-of edge endpoints are outside the anchored concept/alias inventory or lack a paired alias node",
                    ));
                }
                if edge.version.is_open() && !anchors.contains_key(&edge.to) {
                    return Err(malformed(
                        edge.from.clone(),
                        "open alias-of edge requires an anchored target",
                    ));
                }
                if edge.version.is_open() && retirements.contains(&edge.to) {
                    return Err(malformed(
                        edge.from.clone(),
                        "open alias-of edge cannot target a concept retiring in the same mutation",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Validates `cs` and derives the version this batch writes at — the shared
/// pre-transaction checks of [`SqliteStorage::apply`] and
/// [`SqliteStorage::apply_cas`]. Returns the batch write version (`None` only
/// for an empty batch, which the eviction guard already rejects when it would
/// matter).
///
/// # Errors
/// - [`SqliteError::Validation`] if `cs` fails its own validation.
/// - [`SqliteError::ScopeMismatch`] if any node/edge declares a foreign scope.
/// - [`SqliteError::EvictionRequiresVersion`] if evictions carry no version.
fn validate_batch(cs: &ChangeSet) -> Result<Option<Snapshot>, SqliteError> {
    validate_batch_at(cs, None)
}

/// [`validate_batch`] for a caller that knows the version its batch writes
/// at: an eviction-only batch closes at `declared` instead of being refused,
/// and no row that starts before it closes the batch's evictions earlier.
fn validate_batch_at(
    cs: &ChangeSet,
    declared: Option<Snapshot>,
) -> Result<Option<Snapshot>, SqliteError> {
    cs.validate()?;

    for node in &cs.nodes {
        if node.core.scope != cs.scope {
            return Err(SqliteError::ScopeMismatch {
                expected: cs.scope.clone(),
                actual: node.core.scope.clone(),
            });
        }
    }
    for edge in &cs.edges {
        if edge.scope != cs.scope {
            return Err(SqliteError::ScopeMismatch {
                expected: cs.scope.clone(),
                actual: edge.scope.clone(),
            });
        }
    }

    // The version this batch writes at, derived from its own content — an
    // eviction with no accompanying nodes/edges has no version to close prior
    // windows at, so it is rejected rather than guessed. A declared version
    // counts as one more row: an ingest candidate's edge row that closes in
    // place starts before it, and must not pull the eviction back.
    let batch_version: Option<Snapshot> = cs
        .nodes
        .iter()
        .map(|n| n.version.snapshot_start)
        .chain(cs.edges.iter().map(|e| e.version.snapshot_start))
        .chain(declared)
        .max();

    if !cs.evict_file_paths.is_empty() && batch_version.is_none() {
        return Err(SqliteError::EvictionRequiresVersion);
    }
    Ok(batch_version)
}

/// Runs the complete zero-write validation used by ordinary [`SqliteStorage::apply`]
/// and the combined ingest-candidate transaction.
///
/// Keeping this as one helper prevents the journal path from accepting a
/// batch shape ordinary `apply` rejects (duplicate identity or working-band
/// content) while letting both callers open their own transaction boundary.
pub(crate) fn prevalidate_apply_batch(cs: &ChangeSet) -> Result<Option<Snapshot>, SqliteError> {
    prevalidate_apply_batch_at(cs, None)
}

/// [`prevalidate_apply_batch`] for a batch whose write version is known
/// before its rows are read: an ingest candidate writes every row at its
/// candidate snapshot, so a re-ingest that only drops files still closes them.
pub(crate) fn prevalidate_apply_batch_at(
    cs: &ChangeSet,
    declared: Option<Snapshot>,
) -> Result<Option<Snapshot>, SqliteError> {
    let batch_version = validate_batch_at(cs, declared)?;
    // A duplicate identity in ONE batch is a deterministic
    // caller bug — the ordered ON CONFLICT upsert would clobber in place and
    // its `[open, closed]` shape slips the eviction re-add filter (PROBE-D),
    // stranding a dangling open incident edge. Reject LOUD, ZERO writes, so
    // per-identity outcome stays well-defined (one row per identity).
    if let Some((id, detail)) = find_duplicate_identity(cs) {
        return Err(SqliteError::DuplicateBatchIdentity { id, detail });
    }
    reject_working_band(cs)?;
    Ok(batch_version)
}

/// Writes a batch already accepted by [`prevalidate_apply_batch`] into the
/// caller-owned transaction and returns the exact ordinary-apply report.
///
/// This is deliberately the same [`write_batch`] body ordinary `apply` uses;
/// the ingest checkpoint composes it with vector writes and journal insertion
/// before committing.
pub(crate) fn write_prevalidated_batch(
    tx: &Connection,
    role: StoreRole,
    layout: Layout,
    cs: &ChangeSet,
    batch_version: Option<Snapshot>,
    held: HeldScopeWrite,
) -> Result<ApplyReport, SqliteError> {
    let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
    let outcome = write_batch_with(
        tx,
        role,
        layout,
        cs,
        scope_kind,
        artifact_id,
        branch,
        batch_version,
        true,
        held,
    )?;
    crate::vector::close_retired_embedding_windows(
        tx,
        layout,
        scope_kind,
        artifact_id,
        branch,
        &outcome.retired_embedding_windows,
    )?;
    // Retirement is an invariant of this transaction, not of the eviction
    // route: any other way a node window closes here would otherwise leave the
    // embedding row open, and `top_k` filters the EMBEDDING window. Reads only
    // the identities this batch actually CLOSED; the endpoint is per node and
    // belongs to the sweep, so the batch version stays out of the retirement
    // decision.
    crate::vector::sweep_orphan_embedding_windows(
        tx,
        layout,
        scope_kind,
        artifact_id,
        branch,
        &outcome.committed_node_closes,
    )?;
    let mut report = ApplyReport::for_changeset(cs);
    report.edges_written += outcome.copied_edges;
    report.windows_closed = outcome.windows_closed;
    Ok(report)
}

/// The transactional body shared by [`SqliteStorage::apply`] and
/// [`SqliteStorage::apply_cas`]: runs `cs`'s evictions, node upserts, and edge
/// upserts against `tx` (which the caller opened `IMMEDIATE` and commits).
/// Returns graph close counts plus each retired node's exact embedding-close
/// plan; the caller decides whether its committed/GDD authority may consume
/// that plan.
///
/// `enforce_non_overlap` is FALSE only for the test-only raw seed, whose whole
/// purpose is constructing the corrupt histories production writers must be
/// unable to create; every production route passes TRUE.
///
/// # Errors
/// [`SqliteError::Snapshot`] on a backward write, [`SqliteError::CasDrift`] on a
/// window overlapping the identity's closed history, [`SqliteError::Backend`]/
/// [`SqliteError::Json`] on a SQLite or serialization failure.
fn write_batch(
    tx: &Connection,
    role: StoreRole,
    scope: &LayoutScope<'_>,
    cs: &ChangeSet,
    batch_version: Option<Snapshot>,
    enforce_non_overlap: bool,
) -> Result<BatchWriteOutcome, SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    write_batch_with(
        tx,
        role,
        layout,
        cs,
        scope_kind,
        artifact_id,
        branch,
        batch_version,
        enforce_non_overlap,
        HeldScopeWrite::RowByRow,
    )
}

/// [`write_batch`], with the caller choosing how the rows of a scope that
/// already holds rows are written. The raw seed (`enforce_non_overlap`
/// false) always writes row by row.
#[allow(clippy::too_many_arguments)]
fn write_batch_with(
    tx: &Connection,
    role: StoreRole,
    layout: Layout,
    cs: &ChangeSet,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    batch_version: Option<Snapshot>,
    enforce_non_overlap: bool,
    held: HeldScopeWrite,
) -> Result<BatchWriteOutcome, SqliteError> {
    let scope = &LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    };
    let mut outcome = BatchWriteOutcome::default();
    let batched = held == HeldScopeWrite::Batched && enforce_non_overlap;
    let probes = ProbePlan::for_scope(tx, scope_kind, artifact_id, branch, enforce_non_overlap)?;

    // Evictions run first (before this batch's own upserts): they close the
    // retired NODE windows under each path AND the incident EDGE windows anchored
    // to those nodes (WG1 / AF7(a)(b)(e)). Per-row + forward-guarded + re-add-aware
    // — see [`evict_paths`].
    if let Some(version) = batch_version {
        let eviction = evict_paths(tx, scope, cs, version, probes)?;
        outcome.windows_closed += eviction.windows_closed;
        outcome.committed_node_closes.extend(
            eviction
                .retired_embedding_windows
                .iter()
                .filter(|retired| !is_gdd_working_band(retired.close_at))
                .map(|retired| retired.node_id.clone()),
        );
        outcome
            .retired_embedding_windows
            .extend(eviction.retired_embedding_windows);
    }

    // The validated batch has unique identities. With both tables empty in
    // scope and every input open, each row inserts exactly once and a binding
    // can only resolve to another open row in this batch or remain unbound.
    // No raw seeds, retained history, or small writes take the bulk path.
    if role == StoreRole::Corpus
        && !probes.nodes
        && !probes.edges
        && cs.nodes.len() + cs.edges.len() >= FRESH_NODE_ROWS
        && cs.nodes.iter().all(|n| n.version.snapshot_end.is_none())
        && cs.edges.iter().all(|e| e.version.snapshot_end.is_none())
    {
        crate::head_counts::write_fresh(tx, scope, cs, || {
            insert_fresh_nodes(tx, scope_kind, artifact_id, branch, &cs.nodes)?;
            insert_fresh_edges(tx, role, scope_kind, artifact_id, branch, &cs.edges)
        })?;
        return Ok(outcome);
    }

    // A scope holding no node row has no window for a row to close, so its rows
    // need no probe and are written many to a statement.
    let probed_nodes: &[Node] = if probes.nodes {
        &cs.nodes
    } else {
        insert_fresh_nodes(tx, scope_kind, artifact_id, branch, &cs.nodes)?;
        &[]
    };
    let node_closes = if batched {
        apply_nodes_batched(tx, layout, scope_kind, artifact_id, branch, probed_nodes)?
    } else {
        probed_nodes
            .iter()
            .map(|node| apply_node(tx, scope, node, enforce_non_overlap, probes.nodes))
            .collect::<Result<Vec<u64>, SqliteError>>()?
    };
    let mut successors = Vec::new();
    for (node, closed) in probed_nodes.iter().zip(node_closes) {
        if role == StoreRole::Corpus
            && probes.edges
            && closed > 0
            && node.version.snapshot_end.is_none()
        {
            successors.push((node.core.id.as_str(), node.version.snapshot_start.value()));
        }
        outcome.windows_closed += closed;
        // A close belongs to the NODE that caused it, never to the batch: the
        // endpoint is this row's own `snapshot_end` when it states one, else the
        // `snapshot_start` that closed the prior window.
        if closed > 0 {
            let close_at = node.version.last_stamp();
            if !is_gdd_working_band(close_at) {
                outcome.committed_node_closes.push(node.core.id.clone());
            }
        }
    }
    // The same holds for a scope holding no edge row.
    let probed_edges: &[Edge] = if probes.edges {
        &cs.edges
    } else {
        insert_fresh_edges(tx, role, scope_kind, artifact_id, branch, &cs.edges)?;
        &[]
    };
    if batched {
        outcome.windows_closed += apply_edges_batched(
            tx,
            role,
            layout,
            scope_kind,
            artifact_id,
            branch,
            probed_edges,
        )?;
    } else {
        for edge in probed_edges {
            outcome.windows_closed += apply_edge(
                tx,
                role,
                layout,
                scope_kind,
                artifact_id,
                branch,
                edge,
                enforce_non_overlap,
                probes.edges,
            )?;
        }
    }

    if !successors.is_empty() {
        outcome.copied_edges = copy_incident_edges(tx, scope, IncidentWriter::Apply(&successors))?;
        outcome.windows_closed += outcome.copied_edges;
    }
    Ok(outcome)
}

pub(crate) enum IncidentWriter<'a> {
    /// Node ID and successor start. Ingest carries across adjacent windows only.
    Apply(&'a [(&'a str, i64)]),
    /// Node ID, successor start and exact predecessor start from the working plan.
    Working(&'a [(&'a str, i64, i64)]),
}

/// Only still-open edges are carried: a fresh close or restatement in this
/// batch has already retired its previous generation.
pub(crate) fn copy_incident_edges(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    writer: IncidentWriter<'_>,
) -> Result<u64, SqliteError> {
    let (plan, input) = match writer {
        IncidentWriter::Apply(nodes) => (edge_rows::PLAN_COPIES, serde_json::to_string(nodes)?),
        IncidentWriter::Working(nodes) => (
            edge_rows::PLAN_WORKING_COPIES,
            serde_json::to_string(nodes)?,
        ),
    };
    tx.execute_batch(edge_rows::CREATE_COPY_PLAN)?;
    tx.prepare_cached(plan)?
        .execute((input, scope.scope_kind, scope.artifact_id, scope.branch))?;
    if matches!(writer, IncidentWriter::Apply(_)) {
        let mut check = tx.prepare_cached(
            "SELECT e.from_id, e.snapshot_start FROM incident_copy_plan p
             CROSS JOIN edges e WHERE e.rowid=p.edge AND e.snapshot_start >= ?1
             AND e.snapshot_start % ?1 <> 0 LIMIT 1",
        )?;
        if let Some((id, prior)) = check
            .query_row([Snapshot::SCALE], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .optional()?
        {
            reject_working_clobber(
                &id,
                prior,
                WindowBound::Start,
                "carry incident edge",
                ClobberRemedy::Ingest,
            )?;
        }
    }
    tx.execute(edge_rows::REBIND_AT_START, ())?;
    tx.execute(edge_rows::REMOVE_REBOUND, ())?;
    let copied = tx.prepare_cached(edge_rows::INSERT_COPIES)?.execute(())?;
    tx.prepare_cached(edge_rows::CLOSE_COPY_SOURCES)?
        .execute(())?;
    tx.execute("DELETE FROM incident_copy_plan", ())?;
    Ok(copied as u64)
}

/// How [`write_batch_with`] writes the rows of a scope that already holds
/// rows. A scope holding no row takes the many-row write either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldScopeWrite {
    /// Each row reads, closes and writes its own window: every caller but
    /// the ingest checkpoint, the board's writes among them.
    RowByRow,
    /// Each chunk of [`FRESH_NODE_ROWS`] rows reads its windows in one
    /// statement and writes in one: the ingest checkpoint, whose re-ingest
    /// restates many rows of a scope that holds them.
    Batched,
}

/// Which tables a batch must probe row by row before it writes.
///
/// A scope holding no row of a table has no window there for a batch row to
/// close or overlap, so every per-row probe against that table can only answer
/// "none". The probes are skipped only on that evidence, read inside the
/// writer's own `IMMEDIATE` transaction, and only for a batch already refused
/// when it carries two rows for one identity (every caller that enforces
/// non-overlap checks that before writing): such a batch cannot meet a row of
/// its own either.
#[derive(Debug, Clone, Copy)]
struct ProbePlan {
    nodes: bool,
    edges: bool,
}

impl ProbePlan {
    fn for_scope(
        tx: &Connection,
        scope_kind: &str,
        artifact_id: &str,
        branch: &str,
        enforce_non_overlap: bool,
    ) -> Result<Self, SqliteError> {
        if !enforce_non_overlap {
            return Ok(Self {
                nodes: true,
                edges: true,
            });
        }
        let holds = |sql: &str| -> Result<bool, SqliteError> {
            let mut stmt = tx.prepare_cached(sql)?;
            Ok(stmt.query_row((scope_kind, artifact_id, branch), |row| row.get(0))?)
        };
        Ok(Self {
            nodes: holds(
                "SELECT EXISTS (SELECT 1 FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3)",
            )?,
            edges: holds(
                "SELECT EXISTS (SELECT 1 FROM edges
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3)",
            )?,
        })
    }
}

/// Distinct statement texts a write prepares through the connection's
/// statement cache: this module's, plus the embedding sweep's two
/// per-identity reads (`crate::vector`). The cache is sized to hold every one
/// at once, so a large batch never re-prepares a statement the cache evicted
/// between rows.
pub(crate) const APPLY_STATEMENTS: usize = 39;

/// Closes the version windows an eviction retires (AF7(a)/(b)/(e), WG1): the
/// still-open NODE windows under each evicted `file_path` AND the incident EDGE
/// windows anchored to those retired nodes. Runs BEFORE this batch's own upserts
/// (which is why re-added identities are handled specially). Also seeds the
/// OUTBOUND incident close for every node the batch re-states open, BY NODE
/// IDENTITY (fixB P1a — see [`close_incident_edges`]). Returns the total
/// window count closed.
///
/// PER-ROW, not a blanket `UPDATE ... SET snapshot_end = ?`, with a per-identity
/// close version (the duplicate-identity reject guarantees ≤1 batch row per identity):
/// - An identity the batch RE-OPENS (carries an OPEN window) is SKIPPED —
///   [`apply_node`] closes its prior window at that identity's OWN new
///   `snapshot_start`. Closing it here at the batch MAX would open the AF7(a)
///   overlapping window (old `[start, MAX)` overlaps a re-added `[new < MAX, HEAD)`).
/// - An identity the batch RE-STATES with a PRE-CLOSED window `[c2,c3)` closes
///   HERE at that restatement's OWN `snapshot_start` (c2), NOT the batch MAX (c5):
///   closing at MAX left `[c1, c5)` open while `apply_node` upserts `[c2, c3)`
///   INSIDE it — TWO windows at as_of c2 (PROBE-A/B overlap). Closing at c2 makes
///   the windows ADJACENT (`[c1,c2)` + `[c2,c3)`), never overlapping.
/// - A SAME-START restatement (open row starts at c2, restated `[c2,c3)`) has NO
///   forward window here — [`apply_node`]'s in-place upsert rewrites the row; the
///   evict-close is SKIPPED (M-D1 m1), else `close(c2)` on `open(c2)` would false-
///   reject the shape the no-evict path accepts. The identity is still marked
///   retired so its OTHER incident edges close.
/// - Every OTHER retired identity (no batch row) closes at the batch MAX.
/// - Each close goes through [`SnapshotWindow::close`], so a close version not
///   strictly forward of the open row is a LOUD [`SqliteError::Snapshot`], never a
///   corrupt backward window (forward-guarded on BOTH the MAX and the restated
///   path, AF7(b) probe6).
fn evict_paths(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    cs: &ChangeSet,
    version: Snapshot,
    probes: ProbePlan,
) -> Result<BatchWriteOutcome, SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    let mut windows_closed = 0u64;
    // Identities the batch RE-OPENS — their prior window is `apply_node`'s to
    // close, at the identity's own new version. OUTCOME-AWARE (F-D1-2 item 2):
    // only a batch row carrying an OPEN window (`snapshot_end` None) re-opens HEAD.
    let readded_open: BTreeSet<&str> = cs
        .nodes
        .iter()
        .filter(|n| n.version.is_open())
        .map(|n| n.core.id.as_str())
        .collect();
    // Identities the batch RE-STATES with a pre-closed window → id → that row's
    // `snapshot_start`, the version this eviction closes the prior open window at
    // (adjacent, never overlapping). Duplicate identities are rejected
    // up-front, so first-wins insert is unambiguous.
    let mut restated_close: BTreeMap<&str, Snapshot> = BTreeMap::new();
    for n in &cs.nodes {
        if n.version.is_closed() {
            restated_close
                .entry(n.core.id.as_str())
                .or_insert(n.version.snapshot_start);
        }
    }
    // Node ids this eviction actually RETIRED (absent at HEAD) — seeds the
    // incident-edge close on BOTH endpoints (a retired node dangles either way).
    let mut evicted: BTreeSet<String> = BTreeSet::new();
    // Exact close snapshot for each retired identity's durable embedding
    // window. A map de-duplicates repeated eviction paths while preserving a
    // deterministic NodeId-ordered plan.
    let mut retired_embedding_windows: BTreeMap<NodeId, Snapshot> = BTreeMap::new();
    // Node ids the batch RE-STATES OPEN (KEPT at HEAD) in an EVICTING batch —
    // seeds the incident-edge close on the OUTBOUND endpoint ONLY (fixB /
    // sol-d1-1). Edge liveness is decided by edge RESTATEMENT, not node
    // eviction: a re-ingest that KEEPS node A but DROPS edge A→B must close
    // A→B — both endpoints live, so the read-side dangling filter cannot drop
    // it. Only outbound (`from_id`) edges are this batch's to retire; an
    // inbound edge a sibling file still declares must survive.
    //
    // SEEDED BY NODE IDENTITY, never by locator/file_path presence (fixB P1a):
    // production `file.Source`/anchor/cross-file nodes are LOCATOR-LESS
    // (`file_path` NULL — hylla-ingest builder `file_node`), so the old
    // path-keyed seeding never saw the re-added file node and its dropped
    // `imports`/`contains` edges stayed OPEN forever — the exact class this
    // close exists for. A kept node is "present" because the batch re-states
    // it open, irrespective of locator. Gated on the eviction declaration: a
    // batch with no `evict_file_paths` is an incremental write (GDD/concept/
    // enrichment), NOT an authoritative per-file restatement, and must never
    // retire non-restated edges.
    let readded_present: BTreeSet<String> = if cs.evict_file_paths.is_empty() {
        BTreeSet::new()
    } else {
        readded_open.iter().map(|id| (*id).to_string()).collect()
    };

    let (locator_sql, union_sql) = evict_drain_sql(layout);
    // Corpus scope carries no artifact id root, so no path-derived bounds exist
    // for it and it keeps the locator arm alone.
    let evict_artifact = cs.scope.artifact();
    // No node row in the scope means nothing under any path to retire.
    let evicting = if probes.nodes {
        cs.evict_file_paths.as_slice()
    } else {
        &[]
    };

    for path in evicting {
        // Drain the open rows under the path FIRST (no reentrant statement on
        // `tx` while a query cursor is live), then close each individually.
        let open: Vec<(String, i64)> = match evict_artifact {
            None => open_rows_in_scope(
                tx,
                locator_sql.as_str(),
                (scope_kind, artifact_id, branch, path.as_str()),
            )?,
            Some(artifact) => {
                let bounds = evict_id_bounds(artifact, path);
                open_rows_in_scope(
                    tx,
                    union_sql.as_str(),
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        path.as_str(),
                        bounds.exact_primary.as_str(),
                        bounds.primary_children.start.as_str(),
                        bounds.primary_children.end.as_str(),
                        bounds.exact_content_anchor.as_str(),
                        bounds.content_anchor_children.start.as_str(),
                        bounds.content_anchor_children.end.as_str(),
                    ),
                )?
            }
        };

        for (node_id, open_start) in open {
            // AF7(h) evict path: an eviction (a committed write)
            // must not close a LIVE working open row into the committed band —
            // a mid-session GDD edit under an evicted path is advance_working's.
            reject_working_clobber(
                &node_id,
                open_start,
                WindowBound::Start,
                "evict",
                ClobberRemedy::Ingest,
            )?;
            if readded_open.contains(node_id.as_str()) {
                // apply_node owns closing this identity's prior NODE window at its
                // OWN new version (closing here at the batch MAX would open the
                // AF7(a) overlap). Its DROPPED outbound edges close via the
                // identity-seeded `readded_present` probe (fixB P1a — seeded
                // above from the batch, no path-keyed insert here).
                continue;
            }
            // Restated identity closes at its own `snapshot_start`; every other at
            // the batch MAX. Forward-only via the domain model's own guard.
            let close_at = restated_close
                .get(node_id.as_str())
                .copied()
                .unwrap_or(version);
            // Same-start restatement (M-D1 m1): the open row and the restated row
            // share `snapshot_start` (c2), so there is NO forward window to close —
            // `apply_node`'s ON-CONFLICT in-place upsert rewrites the row to its
            // pre-closed `[c2,c3)` shape. `close(c2)` on `open(c2)` here would be a
            // false LOUD `NonForwardVersion` reject of the identical shape the
            // no-evict path accepts via `close_open_node_window`'s same-start branch
            // (`if open_start == new_start`). Skip the close but STILL mark the identity retired so
            // its OTHER incident edges close (node is absent at HEAD once the
            // restatement lands).
            if close_at.value() == open_start {
                retired_embedding_windows.insert(crate::reads::parse_node_id(&node_id)?, close_at);
                evicted.insert(node_id);
                continue;
            }
            SnapshotWindow::open(Snapshot::new(open_start)).close(close_at)?;
            tx.prepare_cached(node_rows::CLOSE_AT_EVICT_SQL.get(layout))?
                .execute((
                    close_at.value(),
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id.as_str(),
                    open_start,
                ))?;
            windows_closed += 1;
            retired_embedding_windows.insert(crate::reads::parse_node_id(&node_id)?, close_at);
            evicted.insert(node_id);
        }
    }

    // No edge row in the scope means no incident edge to close.
    if probes.edges && (!evicted.is_empty() || !readded_present.is_empty()) {
        windows_closed += close_incident_edges(
            tx,
            layout,
            IncidentCloseCtx {
                cs,
                scope_kind,
                artifact_id,
                branch,
                version,
                evicted: &evicted,
                readded_present: &readded_present,
            },
        )?;
    }
    Ok(BatchWriteOutcome {
        copied_edges: 0,
        windows_closed,
        retired_embedding_windows: retired_embedding_windows
            .into_iter()
            .map(|(node_id, close_at)| RetiredNodeEmbeddingWindow { node_id, close_at })
            .collect(),
        // The eviction's own closes reach the caller through
        // `retired_embedding_windows`; `write_batch` folds them in.
        committed_node_closes: Vec::new(),
    })
}

/// The open rows under one evicted path: the locator arm alone, and the
/// locator arm with the id-family arms.
///
/// Locator equality alone cannot see the locator-less kinds under an evicted
/// path — their `file_path` is NULL — so the id families reach them instead.
/// Independent arms, never one OR'd predicate: the OR form plans as a full
/// SCAN once statistics exist. `UNION ALL`, never `UNION`: a `UNION` merges its
/// arms in key order, so the locator arm walks the whole scope in primary-key
/// order instead of its index, once per evicted path and over every closed
/// row the scope has ever held. [`open_rows_in_scope`] keeps each row once.
pub(crate) fn evict_drain_sql(layout: Layout) -> (String, String) {
    const OPEN_IN_SCOPE: PerLayout = per_layout!(|w| concat!(
        "SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND ",
        w::open!()
    ));
    let open_in_scope = OPEN_IN_SCOPE.get(layout);
    let locator_sql = format!("{open_in_scope} AND file_path = ?4");
    let union_sql = format!(
        "{locator_sql}
         UNION ALL {open_in_scope} AND node_id = ?5
         UNION ALL {open_in_scope} AND node_id >= ?6 AND node_id < ?7
         UNION ALL {open_in_scope} AND node_id = ?8
         UNION ALL {open_in_scope} AND node_id >= ?9 AND node_id < ?10"
    );
    (locator_sql, union_sql)
}

/// Every distinct `(node_id, snapshot_start)` a statement selects, in that
/// order, read to the end and released before returning so the caller may
/// write the rows it names. Distinct here rather than in SQL, because a SQL
/// `UNION` would hand its arms to a merge that reads them in key order.
fn open_rows_in_scope<P: rusqlite::Params>(
    tx: &Connection,
    sql: &str,
    params: P,
) -> Result<Vec<(String, i64)>, SqliteError> {
    let mut stmt = tx.prepare_cached(sql)?;
    let mut rows = stmt.query(params)?;
    let mut open = BTreeSet::new();
    while let Some(row) = rows.next()? {
        open.insert((row.get(0)?, row.get(1)?));
    }
    Ok(open.into_iter().collect())
}

/// Immutable scope + seed inputs for [`close_incident_edges`], bundled into ONE
/// struct so the fn stays under the arg-count lint WITHOUT an `#[allow]` (fixB
/// QA / sol-d1-c). The two seed sets carry DISTINCT probe semantics documented on
/// [`close_incident_edges`]: `evicted` = retired (absent-at-HEAD) → both endpoints,
/// any provenance; `readded_present` = batch-restated-open (identity-seeded,
/// evicting batches only) → OUTBOUND only, gated to
/// [`INGEST_OWNED_OUTBOUND_KINDS`].
struct IncidentCloseCtx<'a> {
    /// The batch being applied — its `edges` decide which incident edges the batch
    /// RE-OPENS/RE-STATES (skipped here, [`apply_edge`]'s to close).
    cs: &'a ChangeSet,
    /// Scope-triple columns keying the `edges` table probe.
    scope_kind: &'a str,
    artifact_id: &'a str,
    branch: &'a str,
    /// Batch MAX snapshot — the close version for every incident edge with no
    /// per-identity restatement row.
    version: Snapshot,
    /// Retired (absent-at-HEAD) node ids — probe BOTH endpoints, ANY provenance.
    evicted: &'a BTreeSet<String>,
    /// Node ids the evicting batch re-states OPEN (identity-seeded, fixB P1a —
    /// locator-less `file.Source` nodes included) — probe OUTBOUND only, and ONLY
    /// ingest-owned edge kinds, so cross-surface edges survive.
    readded_present: &'a BTreeSet<String>,
}

/// The open edges of a scope whose `column` (`from_id` or `to_id`) is one
/// node, for [`close_incident_edges`].
pub(crate) fn incident_edges_sql(layout: Layout, column: &str) -> String {
    format!(
        "SELECT from_id, to_id, edge_family, relation_kind, snapshot_start FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND {column} = ?4 AND {open}",
        open = in_layout!(layout, |w| w::open!())
    )
}

/// Closes open EDGE windows incident to a node this eviction retired (WG1 /
/// AF7(e) ruling: eviction closes nodes + incident edges). This REDUCES dangling
/// edges (an edge whose `from`/`to` endpoint is absent at HEAD) but does NOT
/// guarantee their absence: a batch may add an edge to a never-present endpoint,
/// so endpoint existence stays READ-SIDE-DEFENDED (B3/B4d filter dangling edges
/// at query time), never write-side-guaranteed. Per-row forward-only-guarded like
/// the node close, with the SAME per-identity close version:
/// an edge the batch RE-OPENS (carries an OPEN window) is skipped ([`apply_edge`]
/// owns that window close); an edge the batch RE-STATES with a PRE-CLOSED window
/// `[c2,c3)` closes HERE at that restatement's OWN `snapshot_start` (c2), not the
/// batch MAX — closing at MAX left `[c1,MAX)` open while `apply_edge` upserts
/// `[c2,c3)` inside it (PROBE-A/B edge overlap); a SAME-START edge restatement
/// (open row also at c2) SKIPS the close (M-D1 m1) — `apply_edge`'s in-place upsert
/// owns it, and `close(c2)` on `open(c2)` would false-reject; every other incident
/// edge closes at the batch MAX.
///
/// SEEDED BY TWO sets, distinct probe direction (fixB / sol-d1-1): `evicted`
/// nodes are ABSENT at HEAD, so BOTH endpoints (`from_id` + `to_id`) are probed at
/// ANY provenance (a retired node dangles every incident edge, WG1/AF7(e));
/// `readded_present` nodes are KEPT by the evicting batch (re-stated open,
/// IDENTITY-seeded from the batch itself — locator-less `file.Source`/anchor/
/// cross-file nodes included, fixB P1a), so ONLY `from_id` (OUTBOUND) is probed
/// AND only edges whose kind the structural-ingest surface OWNS + re-emits
/// ([`INGEST_OWNED_OUTBOUND_KINDS`]) are closed — the re-ingest is authoritative
/// over the edges IT authors FROM its nodes, never edges a sibling file
/// (`imports` INTO them) OR a DIFFERENT surface declares. **Invariant: edge
/// liveness by RESTATEMENT, scoped to ingest-owned families** — a cross-surface
/// edge (hylla-concept `expresses`, a retraction notice edge, a rename alias) is
/// not restated by a structural re-ingest and MUST survive; both its endpoints
/// stay live, so the read-side dangling filter cannot drop it either. Before the
/// fix a re-added-open node was skipped entirely (dropped OUTBOUND ingest edge
/// stayed OPEN forever); the naive fix (close EVERY outbound edge) was
/// PROVENANCE-BLIND — it retired concept-authored `expresses` edges the ingest
/// never touched (fixB QA-MAJOR); the path-keyed fix seeded off the open row's
/// `file_path` — NULL for every production file node — so the flagship dropped
/// `imports` class stayed unreachable (fixB P1a).
///
/// # Panics on unknown kinds? No — the gate is an ALLOWLIST membership test, so an
/// edge kind ingest does not own simply survives (the safe direction).
fn close_incident_edges(
    tx: &Connection,
    layout: Layout,
    ctx: IncidentCloseCtx<'_>,
) -> Result<u64, SqliteError> {
    let IncidentCloseCtx {
        cs,
        scope_kind,
        artifact_id,
        branch,
        version,
        evicted,
        readded_present,
    } = ctx;
    // Per-evicted-node INDEXED lookups (F-D1 MIN-2), replacing the old
    // full-scope open-edge scan: for each retired node id, probe the open edges
    // it anchors on BOTH endpoints (`from_id` rides the primary key, `to_id`
    // rides idx_edges_open_by_to). An edge with BOTH endpoints evicted matches
    // twice, so identities dedupe on the ON CONFLICT key (endpoints + families +
    // snapshot_start). Buffer first (no reentrant UPDATE while a read cursor is
    // live), then close each individually.
    let mut seen: BTreeSet<(String, String, String, String, i64)> = BTreeSet::new();
    // Each target carries its per-identity close version.
    let mut targets: Vec<(String, String, String, String, i64, Snapshot)> = Vec::new();
    // The batch's own edge identities, read once: per open incident edge they
    // decide whether the batch re-opens it and where a restatement closes it.
    let identity = |e: &'_ Edge| {
        (
            e.from.as_str().to_owned(),
            e.to.as_str().to_owned(),
            e.edge_family.as_str().to_owned(),
            e.relation_kind.as_deref().unwrap_or("").to_owned(),
        )
    };
    let reopened: HashSet<(String, String, String, String)> = cs
        .edges
        .iter()
        .filter(|e| e.version.is_open())
        .map(identity)
        .collect();
    let mut restated_at: HashMap<(String, String, String, String), Snapshot> = HashMap::new();
    for e in cs.edges.iter().filter(|e| e.version.is_closed()) {
        restated_at
            .entry(identity(e))
            .or_insert(e.version.snapshot_start);
    }
    // RETIRED (absent) nodes probe BOTH endpoints at ANY provenance; RE-ADDED
    // (present) nodes probe OUTBOUND (`from_id`) ONLY and gate on ingest ownership
    // (`ingest_owned_only`) — see the fn doc (fixB / sol-d1-1 + QA-MAJOR). `seen`
    // dedupes across passes, so a node somehow in both is harmless.
    let probes = evicted
        .iter()
        .map(|id| (id.as_str(), &["from_id", "to_id"][..], false))
        .chain(
            readded_present
                .iter()
                .map(|id| (id.as_str(), &["from_id"][..], true)),
        );
    for (node_id, columns, ingest_owned_only) in probes {
        for &column in columns {
            let sql = incident_edges_sql(layout, column);
            let mut stmt = tx.prepare_cached(&sql)?;
            let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id))?;
            while let Some(row) = rows.next()? {
                let from_id: String = row.get(0)?;
                let to_id: String = row.get(1)?;
                let edge_family: String = row.get(2)?;
                let relation_kind: String = row.get(3)?;
                let open_start: i64 = row.get(4)?;
                // Ownership gate (fixB QA-MAJOR): a re-added-OPEN node's outbound
                // probe retires ONLY edge kinds the structural-ingest surface OWNS
                // + re-emits. A cross-surface edge (concept `expresses`, retraction,
                // rename alias) it never authored is not a DROP — its endpoint is
                // live at HEAD, so it must survive the re-ingest. Retired-node
                // (evicted) probes skip the gate: those endpoints are ABSENT, so
                // every incident edge genuinely dangles.
                if ingest_owned_only
                    && !INGEST_OWNED_OUTBOUND_KINDS
                        .iter()
                        .any(|&(fam, rk)| fam == edge_family && rk == relation_kind)
                {
                    continue;
                }
                let key = (
                    from_id.clone(),
                    to_id.clone(),
                    edge_family.clone(),
                    relation_kind.clone(),
                    open_start,
                );
                // Dedupe (both-endpoints-evicted edge seen twice) — first-wins.
                if !seen.insert(key) {
                    continue;
                }
                let edge_identity = (
                    from_id.clone(),
                    to_id.clone(),
                    edge_family.clone(),
                    relation_kind.clone(),
                );
                // An edge the batch RE-OPENS is `apply_edge`'s to close at its own
                // version. OUTCOME-AWARE (F-D1-2 item 2, mirror of the node skip):
                // only an OPEN-window batch row (`snapshot_end` None) re-opens HEAD.
                if reopened.contains(&edge_identity) {
                    continue;
                }
                // A pre-CLOSED-window edge row re-states history without re-opening
                // — close the stale open window at THAT row's `snapshot_start`
                // (adjacent, never overlapping); every other
                // incident edge closes at the batch MAX. Duplicate edge
                // identities are rejected, so the first restatement is the only one.
                let close_at = restated_at.get(&edge_identity).copied().unwrap_or(version);
                // Same-start edge restatement (M-D1 m1): open row and restated row
                // share `snapshot_start`; `apply_edge`'s ON-CONFLICT upsert rewrites
                // the row in place, so there is no forward window to close here —
                // closing would false-reject `NonForwardVersion` (mirror of the node
                // skip above / the no-evict `close_open_edge_window` same-start
                // branch, `if open_start == new_start`).
                if close_at.value() == open_start {
                    continue;
                }
                targets.push((
                    from_id,
                    to_id,
                    edge_family,
                    relation_kind,
                    open_start,
                    close_at,
                ));
            }
        }
    }

    let mut windows_closed = 0u64;
    for (from_id, to_id, edge_family, relation_kind, open_start, close_at) in targets {
        // AF7(h) incident-edge evict: never close a LIVE working
        // open incident edge into the committed band; `from_id` names the reject.
        reject_working_clobber(
            &from_id,
            open_start,
            WindowBound::Start,
            "evict incident edge",
            ClobberRemedy::Ingest,
        )?;
        SnapshotWindow::open(Snapshot::new(open_start)).close(close_at)?;
        tx.prepare_cached(edge_rows::CLOSE_AT_EVICT_SQL.get(layout))?
            .execute((
                close_at.value(),
                scope_kind,
                artifact_id,
                branch,
                from_id.as_str(),
                to_id.as_str(),
                edge_family.as_str(),
                relation_kind.as_str(),
                open_start,
            ))?;
        windows_closed += 1;
    }
    Ok(windows_closed)
}

/// The open-row read [`graft_open_carryforward`] makes for every intent but
/// `EnrichmentSubmit`, once per batch node.
pub(crate) const GRAFT_CARRYFORWARD_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT enrichment_json, veracity, embedding_rejected, structural_only FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND ",
    w::open!()
));

/// The open-row read [`graft_open_carryforward`] makes once per batch node,
/// every raw-text column cast to BLOB.
pub(crate) const GRAFT_OPEN_ROW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT CAST(kind AS BLOB) AS kind,
                            CAST(name AS BLOB) AS name,
                            locator_json,
                            CAST(content AS BLOB) AS content,
                            veracity, embedding_rejected, external_calls_json,
                            split_label_json, structural_only
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND ",
    w::open!()
));

/// For every intent except [`CasIntent::EnrichmentSubmit`], replaces every batch
/// node's `enrichment` (and, under [`CasIntent::Structural`], its `veracity`)
/// with its identity's CURRENTLY open-row values, read inside the caller's
/// `IMMEDIATE` transaction. [`CasIntent::EnrichmentSubmit`] is the inverse:
/// caller enrichment is authoritative while every other target field comes from
/// the current open row. This [`SqliteStorage::apply_cas`] graft prevents a
/// stale batch from clobbering an in-place `hylla_submit_summary` or prior
/// veracity write.
///
/// `veracity` is grafted for the SAME reason as `enrichment`: a STRUCTURAL
/// re-ingest node carries no external-fact weight, so upserting it unguarded
/// would silently NULL a durable value the open row held (lost update). The
/// exceptions are the [`CasIntent::VeracityWrite`] AUTHORITATIVE nodes — every
/// id keyed in the intent's `anchors` map (the gated root AND every authoritative
/// sibling, MAJOR-3): those callers ARE the veracity authority,
/// so their supplied values are KEPT — grafting the open row's veracity over them
/// would revert the very write this call exists to make. For every
/// non-`EnrichmentSubmit` intent, enrichment AND `embedding_rejected` are
/// grafted. The over-cap embed-reject flag is set by a
/// separate in-place embed pass at the SAME `snapshot_start` (invisible to the
/// CAS gate, no VeracityWrite-style authority carve-out), so a structural batch
/// built from a stale `embedding_rejected = false` read would silently REVERT a
/// queryable reject — the same lost-update class the veracity graft defends.
/// `EnrichmentSubmit` keeps only caller enrichment and grafts the current
/// `embedding_rejected` with all other target fields. A node with no open row
/// (freshly minted in this batch) keeps whatever the caller supplied.
///
/// # Errors
/// [`SqliteError::Backend`]/[`SqliteError::Json`] on a SQLite or
/// enrichment-deserialization failure.
fn graft_open_carryforward(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    nodes: &mut [Node],
    expect: &CasExpectation,
) -> Result<(), SqliteError> {
    // EnrichmentSubmit INVERTS the graft (E4C-1B1E unit A): the caller's
    // enrichment is the ONLY authoritative field, and EVERY other current field
    // of the open row is grafted onto the payload. The gate already proved
    // identity/lineage/content-hash, so this cannot change what was CAS-anchored
    // — it preserves the fields the fingerprint does NOT cover (`veracity`,
    // `embedding_rejected`) plus anything a same-version writer touched, so an
    // in-place summary submit can never clobber a concurrent structural,
    // veracity, or embed-reject write with the submitter's stale read.
    if let CasIntent::EnrichmentSubmit { .. } = &expect.intent {
        // Every raw-text column casts to BLOB because this graft REWRITES what
        // it reads: `kind`, `name` (a tier-2 node's is its whole source
        // expression) and `content` may each legally contain U+0000
        // (`crate::text`), and a short read here would be written back.
        let mut stmt = tx.prepare_cached(GRAFT_OPEN_ROW_SQL.get(layout))?;
        for node in nodes {
            let mut rows = stmt.query((scope_kind, artifact_id, branch, node.core.id.as_str()))?;
            let Some(row) = rows.next()? else {
                continue;
            };
            node.core.external_calls = row
                .get::<_, Option<String>>(6)?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            node.core.split_label = crate::reads::split_label_from(row.get(7)?)?;
            node.core.structural_only = crate::reads::structural_only_from(row.get(8)?)?;
            // `kind`/`name` are NOT NULL in the schema, so a NULL here is
            // corruption rather than an absent value.
            node.core.kind = crate::text::blob_text(row, 0, "kind")?
                .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?
                .into();
            node.core.name = crate::text::blob_text(row, 1, "name")?
                .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?
                .into();
            node.core.locator = row
                .get::<_, Option<String>>(2)?
                .as_deref()
                .map(serde_json::from_str::<Locator>)
                .transpose()?;
            node.core.content = crate::text::blob_text(row, 3, "content")?;
            // f64→f32 narrow, mirroring `row_to_node` hydration.
            node.core.veracity = row.get::<_, Option<f64>>(4)?.map(|v| v as f32);
            node.core.embedding_rejected = row.get::<_, i64>(5)? != 0;
            // `node.enrichment` deliberately UNTOUCHED — the submitted summary.
        }
        return Ok(());
    }

    let mut stmt = tx.prepare_cached(GRAFT_CARRYFORWARD_SQL.get(layout))?;
    for node in nodes {
        // The nodes whose caller-supplied veracity is authoritative under
        // VeracityWrite: EVERY id keyed in the anchor map (the gated root AND
        // every authoritative sibling, MAJOR-3 — a multi-paper
        // batch must preserve EVERY anchored root's veracity, not just the gated
        // one). Every other node (unnamed batch nodes, or ANY node under
        // Structural intent) grafts the open row's veracity forward.
        let keep_caller_veracity = match &expect.intent {
            CasIntent::VeracityWrite { anchors } => anchors.contains_key(&node.core.id),
            // EnrichmentSubmit returned above; listed for exhaustiveness.
            CasIntent::InitializeContent { .. }
            | CasIntent::CreateGroup { .. }
            | CasIntent::Structural { .. }
            | CasIntent::ConceptMutation { .. }
            | CasIntent::EnrichmentSubmit { .. }
            | CasIntent::Retire { .. } => false,
        };

        let mut rows = stmt.query((scope_kind, artifact_id, branch, node.core.id.as_str()))?;
        let Some(row) = rows.next()? else {
            continue;
        };
        // No CAS write embeds content, so a node a structural-only ingest wrote
        // stays labelled through every edit of it.
        node.core.structural_only |= crate::reads::structural_only_from(row.get(3)?)?;
        let enrichment_json: Option<String> = row.get(0)?;
        node.enrichment = enrichment_json
            .as_deref()
            .map(serde_json::from_str::<Enrichment>)
            .transpose()?;
        // Over-cap embed-reject flag grafted forward like enrichment (INTEGER
        // 0/1 → `bool`, mirroring `row_to_node` hydration), ALWAYS: no
        // VeracityWrite-style authority carve-out — a concurrent in-place embed
        // pass owns this flag, and a stale structural batch must not revert it.
        node.core.embedding_rejected = row.get::<_, i64>(2)? != 0;
        if !keep_caller_veracity {
            // f64→f32 narrow, mirroring `row_to_node` hydration; a stored value
            // is already range-validated so it round-trips without a re-check.
            let veracity: Option<f64> = row.get(1)?;
            node.core.veracity = veracity.map(|v| v as f32);
        }
    }
    Ok(())
}

/// Drifts when ANY edge row — open or closed, of any identity — is sourced at
/// `node_id` in this scope.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the first such row's identity;
/// [`SqliteError::Backend`] on a SQLite failure.
fn reject_existing_edges_from(
    tx: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &NodeId,
) -> Result<(), SqliteError> {
    let mut stmt = tx.prepare_cached(
        "SELECT to_id, edge_family, relation_kind, snapshot_start, snapshot_end
             FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND from_id = ?4
             ORDER BY snapshot_start
             LIMIT 1",
    )?;
    let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id.as_str()))?;
    let Some(row) = rows.next()? else {
        return Ok(());
    };
    let to_id: String = row.get(0)?;
    let edge_family: String = row.get(1)?;
    let relation_kind: String = row.get(2)?;
    let snapshot_start: i64 = row.get(3)?;
    let snapshot_end = crate::window::end_from_stored(row.get(4)?);
    Err(SqliteError::CasDrift {
        id: node_id.clone(),
        cause: CasDriftCause::AnchorDrift,
        detail: format!(
            "InitializeContent expected no edge sourced at the created node but found {} -> {to_id} family={edge_family} relation={} window=[{snapshot_start}, {})",
            node_id.as_str(),
            if relation_kind.is_empty() {
                "<none>"
            } else {
                relation_kind.as_str()
            },
            snapshot_end.map_or_else(|| "open".to_string(), |end| end.to_string()),
        ),
    })
}

/// Refuses a [`CasIntent::CreateGroup`] batch no create of new nodes makes:
/// every node open, committed, non-blank and at one `snapshot_start` with every
/// edge, every edge sourced at a created node or a move its anchored source
/// names in `moves`, the gated node among them and not anchored, every
/// anchored node in the batch and advanced past its anchor, `moves` naming
/// only anchored nodes, and no eviction.
///
/// # Errors
/// [`SqliteError::CasDrift`] with [`CasDriftCause::MalformedIntent`].
fn validate_create_group_batch(
    cs: &ChangeSet,
    gated: &NodeId,
    anchors: &BTreeMap<NodeId, VeracityAnchor>,
    moves: &BTreeMap<NodeId, String>,
) -> Result<(), SqliteError> {
    let malformed = |detail: String| {
        Err(SqliteError::CasDrift {
            id: gated.clone(),
            cause: CasDriftCause::MalformedIntent,
            detail,
        })
    };
    if !cs.evict_file_paths.is_empty() {
        return malformed("CreateGroup batch carries evict_file_paths".to_string());
    }
    if anchors.contains_key(gated) {
        return malformed("CreateGroup anchors the node it creates".to_string());
    }
    reject_non_advancing_veracity(cs, anchors)?;
    let Some(created_at) = cs
        .nodes
        .iter()
        .find(|n| n.core.id == *gated)
        .map(|n| n.version.snapshot_start)
    else {
        return malformed("CreateGroup batch does not contain the gated node".to_string());
    };
    if is_gdd_working_band(created_at) {
        return malformed("CreateGroup nodes must use a committed version_start".to_string());
    }
    for node in &cs.nodes {
        if !node.version.opened_at(created_at) {
            return malformed(format!(
                "CreateGroup node {} must be open at the group's version_start",
                node.core.id.as_str()
            ));
        }
        if node
            .core
            .content
            .as_deref()
            .is_none_or(|content| content.trim().is_empty())
        {
            return malformed(format!(
                "CreateGroup node {} content must be non-blank",
                node.core.id.as_str()
            ));
        }
    }
    if let Some(unanchored) = moves.keys().find(|id| !anchors.contains_key(*id)) {
        return malformed(format!(
            "CreateGroup moves edges of {}, which it does not anchor",
            unanchored.as_str()
        ));
    }
    if let Some(edge) = cs.edges.iter().find(|edge| {
        if anchors.contains_key(&edge.from) {
            !is_move(edge, moves, created_at)
        } else {
            !edge.version.opened_at(created_at) || !cs.nodes.iter().any(|n| n.core.id == edge.from)
        }
    }) {
        return malformed(format!(
            "CreateGroup edge {} -> {} must be an open edge FROM a created node at its snapshot_start, or a move its anchored source names",
            edge.from.as_str(),
            edge.to.as_str()
        ));
    }
    Ok(())
}

/// Whether `edge`, sourced at an anchored node, is a move that node's entry
/// in `moves` allows: of the named relation kind, and either opened at the
/// group's `snapshot_start` or an earlier row closed there.
fn is_move(edge: &Edge, moves: &BTreeMap<NodeId, String>, created_at: Snapshot) -> bool {
    let named = moves
        .get(&edge.from)
        .is_some_and(|kind| edge.relation_kind.as_deref() == Some(kind.as_str()));
    let window = &edge.version;
    let opened = window.opened_at(created_at);
    let closed = window.started_before(created_at) && window.ends_at(created_at);
    named && (opened || closed)
}

/// The `Missing` gate for every created node of a [`CasIntent::CreateGroup`]
/// batch: no row of any of them, no edge sourced at any of them, and every
/// edge target the batch does not write open now, under the write lock;
/// every anchored node still the open row its anchor names; and each edge an
/// anchored node moves opened only where no row of its identity is open, or
/// closed only from the row still open.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the first node or target that fails.
fn gate_create_group(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    anchors: &BTreeMap<NodeId, VeracityAnchor>,
    batch_nodes: &[Node],
    batch_edges: &[Edge],
) -> Result<(), SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    gate_open_anchors(
        tx,
        layout,
        scope_kind,
        artifact_id,
        branch,
        anchors,
        "create group anchor",
    )?;
    for node in batch_nodes {
        let id = &node.core.id;
        if anchors.contains_key(id) {
            continue;
        }
        // No edges: only the row gate, since this node's own links may point
        // at its siblings, which that gate would read as absent targets.
        gate_initialize_content(
            tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            id,
            InitializeContentExpected::Missing,
            node.version.snapshot_start,
            &[],
        )?;
        if batch_edges.iter().any(|edge| edge.from == *id) {
            reject_existing_edges_from(tx, scope_kind, artifact_id, branch, id)?;
        }
    }
    for edge in batch_edges {
        // A move by an anchored node: an open must not stack on an open row
        // of its identity, which the upsert would close silently, and a close
        // must name the row still open, or a rival moved it first.
        if anchors.contains_key(&edge.from) {
            let open = open_edge_start(tx, layout, scope_kind, artifact_id, branch, edge)?;
            let closing = edge.version.is_closed();
            let expected = closing.then_some(edge.version.snapshot_start.value());
            if open != expected {
                return Err(SqliteError::CasDrift {
                    id: edge.from.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: format!(
                        "CreateGroup {} edge {} -> {} expected its open row at {expected:?} but found {open:?}",
                        if closing { "closing" } else { "opening" },
                        edge.from.as_str(),
                        edge.to.as_str()
                    ),
                });
            }
            if closing {
                continue;
            }
        }
        if batch_nodes.iter().any(|n| n.core.id == edge.to) {
            continue;
        }
        if open_row_version_start(tx, layout, scope_kind, artifact_id, branch, &edge.to)?.is_none()
        {
            return Err(SqliteError::CasDrift {
                id: edge.to.clone(),
                cause: CasDriftCause::TargetAbsent,
                detail: format!(
                    "CreateGroup edge {} -> {} targets a node with no open row",
                    edge.from.as_str(),
                    edge.to.as_str()
                ),
            });
        }
    }
    Ok(())
}

/// The open-window read of [`open_edge_start`].
pub(crate) const OPEN_EDGE_START_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND ",
    w::open!()
));

/// The `snapshot_start` of the open row of `edge`'s identity, if one is open.
///
/// # Errors
/// [`SqliteError::Backend`] on a SQLite failure.
fn open_edge_start(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
) -> Result<Option<i64>, SqliteError> {
    let mut stmt = tx.prepare_cached(OPEN_EDGE_START_SQL.get(layout))?;
    let mut rows = stmt.query(rusqlite::params![
        scope_kind,
        artifact_id,
        branch,
        edge.from.as_str(),
        edge.to.as_str(),
        edge.edge_family.as_str(),
        edge.relation_kind.as_deref().unwrap_or(""),
    ])?;
    match rows.next()? {
        Some(row) => Ok(Some(row.get(0)?)),
        None => Ok(None),
    }
}

/// The create-or-heal state gate, taken by identity + scope columns rather than
/// by the [`CasExpectation`], so the concept substrate can run it against the
/// CORPUS row it mints inside an ARTIFACT-scoped membership transaction.
///
/// # Errors
/// [`SqliteError::CasDrift`] when the observed state is not the expected one;
/// [`SqliteError::Backend`]/[`SqliteError::Json`] on a SQLite or decode failure.
#[allow(clippy::too_many_arguments)]
fn gate_initialize_content(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &NodeId,
    expected: InitializeContentExpected,
    expected_snapshot_start: Snapshot,
    batch_edges: &[Edge],
) -> Result<(), SqliteError> {
    let mut stmt = tx.prepare_cached(
        // `content` casts to BLOB so the blankness gate below sees the whole
        // stored value: content may legally begin with U+0000 (`crate::text`),
        // and a populated row read short would look blank and be healed over.
        "SELECT snapshot_start, snapshot_end, CAST(content AS BLOB) AS content
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
             ORDER BY snapshot_start",
    )?;
    let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id.as_str()))?;
    let mut physical_rows = 0_u64;
    let mut open_row: Option<(i64, Option<String>)> = None;
    while let Some(row) = rows.next()? {
        physical_rows += 1;
        let snapshot_end = crate::window::end_from_stored(row.get(1)?);
        if snapshot_end.is_none() {
            if open_row.is_some() {
                return Err(SqliteError::CasDrift {
                    id: node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "multiple open rows for identity (corrupt version lineage)".to_string(),
                });
            }
            open_row = Some((row.get(0)?, crate::text::blob_text(row, 2, "content")?));
        }
    }

    if expected == InitializeContentExpected::Missing {
        if physical_rows != 0 {
            return Err(SqliteError::CasDrift {
                id: node_id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "InitializeContent expected physical absence but found {physical_rows} physical row(s), including closed history"
                ),
            });
        }
        // Edges upsert on their identity key, so a row a rival already
        // sourced at this not-yet-existing id would be rewritten in
        // place. Absence of the node proves nothing about its edges.
        if !batch_edges.is_empty() {
            reject_existing_edges_from(tx, scope_kind, artifact_id, branch, node_id)?;
        }
        // Read here, under the write lock, because the caller's own read of a
        // link target proves nothing once another writer can close it first.
        for edge in batch_edges.iter().filter(|edge| edge.to != *node_id) {
            if open_row_version_start(tx, layout, scope_kind, artifact_id, branch, &edge.to)?
                .is_none()
            {
                return Err(SqliteError::CasDrift {
                    id: edge.to.clone(),
                    cause: CasDriftCause::TargetAbsent,
                    detail: format!(
                        "InitializeContent edge {} -> {} targets a node with no open row",
                        node_id.as_str(),
                        edge.to.as_str()
                    ),
                });
            }
        }
        return Ok(());
    }

    let Some((snapshot_start, content)) = open_row else {
        return Err(SqliteError::CasDrift {
            id: node_id.clone(),
            cause: CasDriftCause::TargetAbsent,
            detail: "InitializeContent expected a blank open row but found only closed history or physical absence"
                .to_string(),
        });
    };
    reject_working_clobber(
        node_id.as_str(),
        snapshot_start,
        WindowBound::Start,
        "concept content submit",
        ClobberRemedy::ConceptSubmit,
    )?;
    if snapshot_start != expected_snapshot_start.value() {
        return Err(SqliteError::CasDrift {
            id: node_id.clone(),
            cause: CasDriftCause::AnchorDrift,
            detail: format!(
                "blank open row version_start expected {} but is {} (lineage drift / ABA)",
                expected_snapshot_start.value(),
                snapshot_start
            ),
        });
    }
    if content
        .as_deref()
        .is_some_and(|content| !content.trim().is_empty())
    {
        return Err(SqliteError::CasDrift {
            id: node_id.clone(),
            cause: CasDriftCause::AnchorDrift,
            detail: "open row already has non-blank content".to_string(),
        });
    }
    Ok(())
}

/// The live containment frontier query before applying Corpus endpoint visibility.
pub(crate) const LIVE_CONTAINMENT_CHILDREN_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT to_id, snapshot_start FROM edges
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND from_id = ?4 AND edge_family = 'contains'
                       AND ",
    w::open!()
));

/// A persistent write must preserve both current links and links that abandon can restore.
fn corpus_head_edge_sql(layout: Layout, sql: PerLayout, tail: &str, index: &str) -> String {
    let open = in_layout!(layout, |w| w::open!());
    let prefix = sql
        .get(layout)
        .strip_suffix(tail)
        .and_then(|sql| sql.strip_suffix(open))
        .expect("edge gate ends with its window and SQL tail");
    let published = published_edge_sql(layout);
    let mut head = vec![open.to_owned()];
    let mut params = Vec::new();
    push_edge_endpoint_visibility(layout, &mut head, &mut params, None);
    assert!(params.is_empty(), "HEAD endpoint checks have no bounds");
    let prefix = prefix.replace("FROM edges", &format!("FROM edges INDEXED BY {index}"));
    let candidate = crate::window::guard_candidate_sql(layout);
    format!(
        "{prefix}{candidate} AND (({published}) OR ({})){tail}",
        head.join(" AND ")
    )
}

fn live_containment_children_sql(layout: Layout, role: StoreRole) -> &'static str {
    static CORPUS_SQL: [LazyLock<String>; 2] = [
        LazyLock::new(|| {
            corpus_head_edge_sql(
                Layout::NullOpen,
                LIVE_CONTAINMENT_CHILDREN_SQL,
                "",
                "idx_edges_guard_children",
            )
        }),
        LazyLock::new(|| {
            corpus_head_edge_sql(
                Layout::MaxOpen,
                LIVE_CONTAINMENT_CHILDREN_SQL,
                "",
                "idx_edges_guard_children",
            )
        }),
    ];
    match role {
        StoreRole::Work => LIVE_CONTAINMENT_CHILDREN_SQL.get(layout),
        StoreRole::Corpus => CORPUS_SQL[layout.index()].as_str(),
    }
}

/// An opening membership must bind the live source on its own artifact clock.
/// A close may name a historical source.
fn gate_membership_sources(
    tx: &rusqlite::Transaction<'_>,
    layout: Layout,
    role: StoreRole,
    batch: &ChangeSet,
) -> Result<(), SqliteError> {
    if role != StoreRole::Corpus || !matches!(batch.scope, Scope::Artifact(_)) {
        return Ok(());
    }
    let (scope_kind, artifact_id, branch) = scope_columns(&batch.scope);
    let mut source = tx.prepare_cached(edge_rows::live_membership_source_sql(layout))?;
    for edge in batch.edges.iter().filter(|edge| edge.version.is_open()) {
        let live: bool = source.query_row(
            (
                scope_kind,
                artifact_id,
                branch,
                edge.from.as_str(),
                edge.version.snapshot_start.value(),
            ),
            |row| row.get(0),
        )?;
        if !live {
            return Err(SqliteError::CasDrift {
                id: edge.from.clone(),
                cause: CasDriftCause::StaleSnapshot,
                detail: "membership snapshot does not bind the live artifact source".into(),
            });
        }
    }
    Ok(())
}

/// The compare-and-set predicate, run inside the same
/// `IMMEDIATE` transaction as the write it gates, dispatching on
/// [`CasExpectation::intent`]:
///
/// - [`CasIntent::InitializeContent`] — drains every physical row for the target
///   identity. `Missing` passes only zero node rows and, when the batch carries
///   edges, zero edge rows of any identity or window sourced at the target
///   ([`reject_existing_edges_from`]); `Blank` permits closed history
///   but requires exactly one committed open trim-blank row at
///   `expect.expected_snapshot_start`.
/// - [`CasIntent::CreateGroup`] — the `Missing` gate on every batch node, with
///   each edge target outside the batch read for an open row.
/// - [`CasIntent::Structural`] — gates the SINGLE node `expect.node_id` on BOTH
///   `snapshot_start` (monotonic lineage — closes ABA, since content
///   A→B→A restores `region_hash` but never `snapshot_start`) AND the intent's
///   `expected_region_hash` (content anchor).
/// - [`CasIntent::VeracityWrite`] — gates EVERY id in the per-node `anchors` map
///   (the gated root AND every authoritative sibling), each on its own
///   `snapshot_start` + `content_hash` ([`hylla_model::content_fingerprint`], the
///   region-hash analog a locator-less paper root has instead). Checking
///   every entry in THIS transaction is what closes the stale-sibling clobber and
///   the evicted-node resurrection a single-node gate let through: an anchored
///   node that drifted OR has no open row is a LOUD [`SqliteError::CasDrift`].
/// - [`CasIntent::ConceptMutation`] — gates every exact corpus concept anchor on
///   live kind + `snapshot_start` + set-equal live `alias-of` source inventory,
///   then checks each retirement target has no live `expresses` edge in ANY
///   scope.
/// - [`CasIntent::EnrichmentSubmit`] — gates the target on `snapshot_start` +
///   `content_fingerprint` + EXACT typed prior enrichment (the in-place anchor
///   `snapshot_start` cannot supply), then on a set-equal live `contains` child
///   frontier — each anchored child re-checked on its own version, content hash,
///   and prior enrichment — then each anchored dependency on its version. Any
///   missing/duplicate/working/changed/added/removed target, edge, child or
///   dependency is `CasDrift` with zero writes.
///
/// `region_hash`/content live inside the `locator_json`/`content` columns (not a
/// dedicated hash column), so they are compared in-code after reading the stored
/// row rather than as a raw `WHERE ... = ?` clause; inside `IMMEDIATE` (write
/// lock held) this read-then-compare is race-free, exactly as index-key
/// uniqueness guarantees for the `WHERE`-predicate form.
///
/// # Errors
/// [`SqliteError::CasDrift`] on drift/missing/duplicate open row;
/// [`SqliteError::Backend`]/[`SqliteError::Json`] on a SQLite or
/// locator-deserialization failure.
fn cas_gate(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    role: StoreRole,
    expect: &CasExpectation,
    batch_nodes: &[Node],
    batch_edges: &[Edge],
) -> Result<(), SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    match &expect.intent {
        CasIntent::InitializeContent {
            expected,
            requires_open,
        } => {
            gate_initialize_content(
                tx,
                layout,
                scope_kind,
                artifact_id,
                branch,
                &expect.node_id,
                *expected,
                expect.expected_snapshot_start,
                batch_edges,
            )?;
            // Read under the write lock: the caller's own read of these
            // proves nothing once another writer can close them first.
            for id in requires_open {
                if open_row_version_start(tx, layout, scope_kind, artifact_id, branch, id)?
                    .is_none()
                {
                    return Err(SqliteError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::TargetAbsent,
                        detail: format!(
                            "InitializeContent of {} requires an open row of {}",
                            expect.node_id.as_str(),
                            id.as_str()
                        ),
                    });
                }
            }
            Ok(())
        }
        CasIntent::CreateGroup { anchors, .. } => {
            gate_create_group(tx, scope, anchors, batch_nodes, batch_edges)
        }
        CasIntent::Structural {
            expected_region_hash,
        } => {
            let row = open_cas_row(tx, layout, scope_kind, artifact_id, branch, &expect.node_id)?;
            // AF7(h) TOCTOU: a concurrent advance_working may have
            // moved this identity into a working band AFTER the caller's read but
            // BEFORE this gate. The `snapshot_start` equality below matches by
            // value, so an `expected_snapshot_start` that happened to equal the
            // working open row's start would PASS and the structural write would
            // close a LIVE working row into the committed band. Reject the working
            // open row LOUD first — a structural CAS targets a committed row.
            reject_working_clobber(
                expect.node_id.as_str(),
                row.snapshot_start,
                WindowBound::Start,
                "structural CAS",
                ClobberRemedy::GddSession,
            )?;
            if row.snapshot_start != expect.expected_snapshot_start.value() {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: format!(
                        "version_start expected {} but open row is {} (concurrent write / ABA)",
                        expect.expected_snapshot_start.value(),
                        row.snapshot_start
                    ),
                });
            }
            let Some(json) = row.locator_json else {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail:
                        "open row has no locator (not byte-addressable) to anchor a CAS against"
                            .to_string(),
                });
            };
            let locator: Locator = serde_json::from_str(&json)?;
            if locator.region_hash != *expected_region_hash {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: format!(
                        "region_hash expected {} but open row is {} (concurrent edit to this node)",
                        expected_region_hash.as_str(),
                        locator.region_hash.as_str()
                    ),
                });
            }
            Ok(())
        }
        CasIntent::VeracityWrite { anchors } => {
            gate_open_anchors(
                tx,
                layout,
                scope_kind,
                artifact_id,
                branch,
                anchors,
                "veracity write on an anchored root",
            )?;
            // AF7(h) CLASS close (F-D1 M3): the anchored loop above rejects a live
            // working open row only for the ids in `anchors`. An UNNAMED batch
            // sibling (a node in the ChangeSet with no anchor entry) still flows
            // through `apply_node`, whose `close_open_node_window` would close its
            // LIVE working open row INTO the committed band — the same TOCTOU
            // resurrection the anchored check exists to forbid, just via a
            // different row. Reject a working open row for EVERY batch node id, not
            // anchors only. A freshly-minted sibling (no open row) is fine.
            for node in batch_nodes {
                if anchors.contains_key(&node.core.id) {
                    continue; // already gated above (working start rejected there)
                }
                let Some(open_start) = open_row_version_start(
                    tx,
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                    &node.core.id,
                )?
                else {
                    continue;
                };
                reject_working_clobber(
                    node.core.id.as_str(),
                    open_start,
                    WindowBound::Start,
                    "veracity write on an unnamed batch sibling",
                    ClobberRemedy::Ingest,
                )?;
            }
            Ok(())
        }
        CasIntent::ConceptMutation {
            anchors,
            retirements,
            mint,
        } => {
            gate_concept_anchors(
                tx,
                layout,
                role,
                anchors,
                retirements,
                mint.as_deref(),
                batch_nodes,
                batch_edges,
            )?;
            // Nothing in an `apply_cas` batch can empty a retiring concept: its
            // artifact membership lives in another scope this single-scope batch
            // cannot reach. `apply_concept_refine` is exactly the caller that
            // can, and it runs this predicate AFTER its own membership closes.
            gate_retirements_have_no_members(tx, layout, role, retirements)
        }
        CasIntent::EnrichmentSubmit {
            expected_content_fingerprint,
            expected_prior_enrichment,
            children,
            dependencies,
        } => {
            // (1) TARGET: exactly one committed open row (open_cas_row raises
            //     CasDrift for missing OR duplicate), never a live working row —
            //     an in-place enrichment write onto a GDD working overlay would
            //     be lost when the session is abandoned.
            let row = open_cas_row(tx, layout, scope_kind, artifact_id, branch, &expect.node_id)?;
            reject_working_clobber(
                expect.node_id.as_str(),
                row.snapshot_start,
                WindowBound::Start,
                "enrichment submit CAS",
                ClobberRemedy::EnrichmentSubmit,
            )?;
            if row.snapshot_start != expect.expected_snapshot_start.value() {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: format!(
                        "version_start expected {} but open row is {} (concurrent write / ABA)",
                        expect.expected_snapshot_start.value(),
                        row.snapshot_start
                    ),
                });
            }
            let open_hash = row.content_fingerprint()?;
            if open_hash != *expected_content_fingerprint {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: format!(
                        "content_hash expected {} but open row is {} (concurrent in-place content re-apply)",
                        expected_content_fingerprint.as_str(),
                        open_hash.as_str()
                    ),
                });
            }
            // The load-bearing anchor for an IN-PLACE write: `snapshot_start` is
            // unchanged by a competing submit, so exact prior enrichment is what
            // makes two submitters from one stale read collide instead of
            // last-writing. Compared TYPED, not by pass counter — a competing
            // submit that landed first is drift, whatever its pass.
            if row.enrichment()? != *expected_prior_enrichment {
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "prior enrichment drifted (a competing summary submit landed first)"
                        .to_string(),
                });
            }

            // (2) FRONTIER: the exact live containment children, read in THIS
            //     transaction. A working-band edge means the frontier is mid-GDD
            //     edit and no committed grounding claim can be made about it.
            let mut live_children = BTreeSet::<NodeId>::new();
            let mut stmt = tx.prepare_cached(live_containment_children_sql(layout, role))?;
            let mut rows =
                stmt.query((scope_kind, artifact_id, branch, expect.node_id.as_str()))?;
            while let Some(edge_row) = rows.next()? {
                let to_raw: String = edge_row.get(0)?;
                let edge_start: i64 = edge_row.get(1)?;
                reject_working_frontier(
                    expect.node_id.as_str(),
                    edge_start,
                    ClobberRemedy::EnrichmentSubmit,
                )?;
                let child_id = crate::reads::parse_node_id(&to_raw)?;
                if !live_children.insert(child_id) {
                    // A set-equality check alone would silently collapse corrupt
                    // duplicate live containment rows. Do not name the child:
                    // this detail can reach an agent-facing boundary.
                    return Err(SqliteError::CasDrift {
                        id: expect.node_id.clone(),
                        cause: CasDriftCause::CorruptHistory,
                        detail: "duplicate live contains child identity in containment frontier (corrupt edge lineage)".to_string(),
                    });
                }
            }
            // Set-equality, reported by COUNTS only: the detail string flows to
            // an agent-facing surface, so naming the unexpected live ids would
            // leak graph contents the caller was not authorized to read.
            let anchored: BTreeSet<&NodeId> = children.keys().collect();
            let live_ref: BTreeSet<&NodeId> = live_children.iter().collect();
            if anchored != live_ref {
                let added = live_ref.difference(&anchored).count();
                let removed = anchored.difference(&live_ref).count();
                return Err(SqliteError::CasDrift {
                    id: expect.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: format!(
                        "containment child set drifted: {} anchored, {} live, {added} unanchored live child(ren), {removed} anchored child(ren) absent",
                        anchored.len(),
                        live_ref.len()
                    ),
                });
            }

            // (3) Each anchored child still exactly as the summary was grounded.
            for (child_id, anchor) in children {
                let child = open_cas_row(tx, layout, scope_kind, artifact_id, branch, child_id)?;
                reject_working_clobber(
                    child_id.as_str(),
                    child.snapshot_start,
                    WindowBound::Start,
                    "enrichment submit CAS child",
                    ClobberRemedy::EnrichmentSubmit,
                )?;
                if child.snapshot_start != anchor.expected_snapshot_start.value() {
                    return Err(SqliteError::CasDrift {
                        id: child_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: format!(
                            "child version_start expected {} but open row is {} (child re-ingested since grounding)",
                            anchor.expected_snapshot_start.value(),
                            child.snapshot_start
                        ),
                    });
                }
                let child_hash = child.content_fingerprint()?;
                if child_hash != anchor.expected_content_hash {
                    return Err(SqliteError::CasDrift {
                        id: child_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: format!(
                            "child content_hash expected {} but open row is {} (in-place child rewrite since grounding)",
                            anchor.expected_content_hash.as_str(),
                            child_hash.as_str()
                        ),
                    });
                }
                if child.enrichment()? != anchor.expected_prior_enrichment {
                    return Err(SqliteError::CasDrift {
                        id: child_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: "child enrichment drifted (the summary was grounded in a superseded child summary)"
                            .to_string(),
                    });
                }
            }

            // (4) Each anchored dependency still at the generation the summary
            //     was grounded in: a dependency written again since then owes
            //     the target a new summary, whether or not the target's own
            //     row moved.
            for (dependency_id, expected_start) in dependencies {
                let dependency =
                    open_cas_row(tx, layout, scope_kind, artifact_id, branch, dependency_id)?;
                reject_working_clobber(
                    dependency_id.as_str(),
                    dependency.snapshot_start,
                    WindowBound::Start,
                    "enrichment submit CAS dependency",
                    ClobberRemedy::EnrichmentSubmit,
                )?;
                if dependency.snapshot_start != expected_start.value() {
                    return Err(SqliteError::CasDrift {
                        id: dependency_id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: format!(
                            "dependency version_start expected {} but open row is {} (dependency re-ingested since grounding)",
                            expected_start.value(),
                            dependency.snapshot_start
                        ),
                    });
                }
            }
            Ok(())
        }
        CasIntent::Retire {
            anchors,
            absent,
            creates,
        } => {
            // Read under the write lock, so a first write of the identity
            // that committed after the caller read refuses the whole batch.
            for id in absent.iter().chain(creates) {
                reject_any_node_row(tx, scope_kind, artifact_id, branch, id)?;
            }
            for (id, anchor) in anchors {
                let row = open_cas_row(tx, layout, scope_kind, artifact_id, branch, id)?;
                reject_working_clobber(
                    id.as_str(),
                    row.snapshot_start,
                    WindowBound::Start,
                    "retire",
                    ClobberRemedy::Ingest,
                )?;
                if row.snapshot_start != anchor.expected_snapshot_start.value() {
                    return Err(SqliteError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: format!(
                            "version_start expected {} but open row is {} (written since it was read)",
                            anchor.expected_snapshot_start.value(),
                            row.snapshot_start
                        ),
                    });
                }
                let open_hash = row.content_fingerprint()?;
                if open_hash != anchor.expected_content_hash {
                    return Err(SqliteError::CasDrift {
                        id: id.clone(),
                        cause: CasDriftCause::AnchorDrift,
                        detail: format!(
                            "content_hash expected {} but open row is {} (rewritten in place since it was read)",
                            anchor.expected_content_hash.as_str(),
                            open_hash.as_str()
                        ),
                    });
                }
            }
            Ok(())
        }
    }
}

/// Checks EVERY anchored node in the write's own transaction: each
/// must have one committed open row at its anchored `snapshot_start` whose
/// content still hashes to its anchored fingerprint. A missing open row
/// surfaces as `CasDrift` from `open_cas_row`, so an evicted anchored node can
/// never resurrect through a graft: the gate rejects the whole batch first.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the first anchored node that fails.
fn gate_open_anchors(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    anchors: &BTreeMap<NodeId, VeracityAnchor>,
    what: &'static str,
) -> Result<(), SqliteError> {
    for (id, anchor) in anchors {
        let row = open_cas_row(tx, layout, scope_kind, artifact_id, branch, id)?;
        // AF7(h) in-txn TOCTOU close: a concurrent `advance_working` may have
        // moved this node into a GDD working band AFTER the wire's phase-1
        // `is_working()` check but BEFORE this gate. The wire's
        // `reject_working_band` scans only the BATCH's rows, and the version
        // anchor below matches by EQUALITY — so a working open-row start that
        // happened to equal the anchor would pass, closing a LIVE working row
        // into the committed band. Reject the working open row LOUD in-txn: an
        // anchored write MUST target a committed row.
        reject_working_clobber(
            id.as_str(),
            row.snapshot_start,
            WindowBound::Start,
            what,
            ClobberRemedy::Ingest,
        )?;
        if row.snapshot_start != anchor.expected_snapshot_start.value() {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "version_start expected {} but open row is {} (concurrent write / ABA)",
                    anchor.expected_snapshot_start.value(),
                    row.snapshot_start
                ),
            });
        }
        // A locator-less row's second anchor is its `content_fingerprint`:
        // gating on `snapshot_start` alone let a same-snapshot in-place
        // content re-apply slip a stale CAS through (MAJOR-1).
        let open_locator = row
            .locator_json
            .as_deref()
            .map(serde_json::from_str::<Locator>)
            .transpose()?;
        let open_hash = hylla_model::content_fingerprint(
            &row.kind,
            &row.name,
            row.content.as_deref(),
            open_locator.as_ref(),
        );
        if open_hash != anchor.expected_content_hash {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "content_hash expected {} but open row is {} (concurrent in-place content re-apply)",
                    anchor.expected_content_hash.as_str(),
                    open_hash.as_str()
                ),
            });
        }
    }
    Ok(())
}

/// The first open edge on a retired node, as [`reject_dangling_edges`] reads
/// it.
pub(crate) const DANGLING_EDGE_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT from_id, to_id, relation_kind FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND ",
    w::open!(),
    " AND (from_id = ?4 OR to_id = ?4)
                 LIMIT 1"
));

/// Refuses a [`CasIntent::Retire`] write that would leave an open edge naming
/// a node it closed. Runs after the batch lands inside the same transaction,
/// so it sees both the batch's own closes and any edge another writer
/// committed after the caller read.
///
/// # Errors
/// [`SqliteError::CasDrift`] (`AnchorDrift`) naming the retired node and the
/// edge still open on it; [`SqliteError::Backend`] on a SQLite failure.
fn reject_dangling_edges<'a>(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    retired: impl IntoIterator<Item = &'a NodeId>,
) -> Result<(), SqliteError> {
    let mut stmt = tx.prepare_cached(DANGLING_EDGE_SQL.get(layout))?;
    for id in retired {
        let mut rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;
        if let Some(row) = rows.next()? {
            let from: String = row.get(0)?;
            let to: String = row.get(1)?;
            let relation: String = row.get(2)?;
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "retiring {} would leave the open edge {from} -> {to} relation={} naming it",
                    id.as_str(),
                    if relation.is_empty() {
                        "<none>"
                    } else {
                        relation.as_str()
                    }
                ),
            });
        }
    }
    Ok(())
}

/// Refuses a [`CasIntent::Retire`] absent or created identity that already
/// has a row, open or closed: an open row is a write the caller never read,
/// and closed history is an identity that was retired before.
///
/// # Errors
/// [`SqliteError::CasDrift`] (`AnchorDrift`) naming the identity;
/// [`SqliteError::Backend`] on a SQLite failure.
fn reject_any_node_row(
    tx: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    id: &NodeId,
) -> Result<(), SqliteError> {
    let mut stmt = tx.prepare_cached(
        "SELECT COUNT(*) FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
    )?;
    let rows: i64 = stmt.query_row((scope_kind, artifact_id, branch, id.as_str()), |row| {
        row.get(0)
    })?;
    if rows != 0 {
        return Err(SqliteError::CasDrift {
            id: id.clone(),
            cause: CasDriftCause::AnchorDrift,
            detail: format!(
                "Retire expected no row of {} but found {rows}, closed history included",
                id.as_str()
            ),
        });
    }
    Ok(())
}

struct CasAttemptOptions<'a> {
    summary_vector: Option<&'a EmbeddingWrite>,
    landing: Landing,
    receipt_routes: Option<&'a [hylla_storage::WorkReceiptRoute]>,
    addressed_routes: Option<&'a [hylla_storage::WorkAddressedRoute]>,
}

/// Where a CAS batch may land relative to what its scope already recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    /// Wherever the intent's own gate admits.
    Anywhere,
    /// Strictly above the scope's high-water mark as the write transaction
    /// reads it: [`SqliteStorage::apply_cas_forward`].
    AboveHighWater,
}

/// Refuses a forward batch any of whose rows opens or closes at or below the
/// scope's high-water mark, read in `tx` before the batch lands. The row's
/// landing is its close when it carries one, else its open: a close carries
/// the window it ends, which was recorded long ago. On a Compact file the mark
/// includes the receipt change numbers, so node, edge and receipt writes share
/// one rising sequence.
///
/// # Errors
/// [`SqliteError::CasDrift`] (`StaleSnapshot`) naming the lowest-landing row
/// (an edge by its source), or [`SqliteError::Backend`] on a SQLite failure.
fn reject_stale_landing(
    tx: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    format: hylla_storage::BoardFormat,
    cs: &ChangeSet,
) -> Result<(), SqliteError> {
    let high = crate::reads::scope_high_water(tx, scope_kind, artifact_id, branch, format, None)?;
    let landing = |window: SnapshotWindow| window.last_stamp();
    let lowest = cs
        .nodes
        .iter()
        .map(|node| (landing(node.version), &node.core.id))
        .chain(
            cs.edges
                .iter()
                .map(|edge| (landing(edge.version), &edge.from)),
        )
        .min_by_key(|(at, _)| *at);
    match lowest {
        Some((at, id)) if at <= high => Err(SqliteError::CasDrift {
            id: id.clone(),
            cause: CasDriftCause::StaleSnapshot,
            detail: format!(
                "the batch lands at {} but its scope already recorded {}",
                at.value(),
                high.value()
            ),
        }),
        _ => Ok(()),
    }
}

/// Checks a [`CasIntent::Retire`] batch's shape before any transaction opens:
/// it closes exactly its anchored nodes at their anchored windows, opens one
/// row per create where the gated node closes, writes no row for an absent
/// identity, and every edge it carries is a close touching an anchored node
/// and no absent or created identity.
///
/// # Errors
/// [`SqliteError::CasDrift`] (`MalformedIntent`) naming the first offence, or
/// [`SqliteError::WorkingBandApply`] for a working-band snapshot.
fn validate_retire_batch(
    cs: &ChangeSet,
    gated: &NodeId,
    anchors: &BTreeMap<NodeId, hylla_storage::RetireAnchor>,
    absent: &BTreeSet<NodeId>,
    creates: &BTreeSet<NodeId>,
) -> Result<(), SqliteError> {
    let malformed = |id: &NodeId, detail: String| SqliteError::CasDrift {
        id: id.clone(),
        cause: CasDriftCause::MalformedIntent,
        detail,
    };
    if !anchors.contains_key(gated) {
        return Err(malformed(
            gated,
            "Retire anchors map omits the gated node_id".to_string(),
        ));
    }
    if !cs.evict_file_paths.is_empty() {
        return Err(malformed(
            gated,
            "Retire batch carries evict_file_paths".to_string(),
        ));
    }
    reject_working_band(cs)?;
    if let Some(id) = absent
        .iter()
        .chain(creates)
        .find(|id| anchors.contains_key(*id))
        .or_else(|| absent.intersection(creates).next())
    {
        return Err(malformed(
            id,
            "Retire names one identity in more than one of anchors, absent and creates".to_string(),
        ));
    }
    // Creates land where the gated node closes: that is the snapshot the
    // whole batch commits at.
    let close = cs
        .nodes
        .iter()
        .find(|n| &n.core.id == gated)
        .and_then(|n| n.version.snapshot_end);
    for node in &cs.nodes {
        let id = &node.core.id;
        let window = node.version;
        if let Some(anchor) = anchors.get(id) {
            if window.is_open() || window.snapshot_start != anchor.expected_snapshot_start {
                return Err(malformed(
                    id,
                    "Retire node row must close the anchored window".to_string(),
                ));
            }
        } else if creates.contains(id) {
            if !close.is_some_and(|at| window.opened_at(at)) {
                return Err(malformed(
                    id,
                    "Retire create row must open where the gated node closes".to_string(),
                ));
            }
        } else {
            return Err(malformed(
                id,
                "Retire batch carries a node it does not anchor or create".to_string(),
            ));
        }
    }
    // Duplicate identities are refused before this runs, so equal counts
    // with every row named means every name has its row.
    if cs.nodes.len() != anchors.len() + creates.len() {
        let missing = anchors
            .keys()
            .chain(creates)
            .find(|id| !cs.nodes.iter().any(|n| &n.core.id == *id))
            .unwrap_or(gated);
        return Err(malformed(
            missing,
            "Retire batch omits a row it names".to_string(),
        ));
    }
    if let Some(edge) = cs.edges.iter().find(|edge| {
        let born = |id: &NodeId| absent.contains(id) || creates.contains(id);
        edge.version.is_open()
            || !(anchors.contains_key(&edge.from) || anchors.contains_key(&edge.to))
            || born(&edge.from)
            || born(&edge.to)
    }) {
        return Err(malformed(
            gated,
            format!(
                "Retire edge {} -> {} must be a close touching an anchored node",
                edge.from.as_str(),
                edge.to.as_str()
            ),
        ));
    }
    Ok(())
}

macro_rules! live_alias_inventory_tail {
    () => {
        "
             ORDER BY from_id"
    };
}

/// The Work inventory statement and the base for the Corpus statement.
pub(crate) const LIVE_ALIAS_INVENTORY_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT from_id FROM edges
             WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
               AND to_id = ?1 AND edge_family = 'depends_on'
               AND relation_kind = 'alias-of' AND ",
    w::open!(),
    live_alias_inventory_tail!()
));

fn live_alias_inventory_sql(layout: Layout, role: StoreRole) -> &'static str {
    fn corpus_sql(layout: Layout) -> String {
        corpus_head_edge_sql(
            layout,
            LIVE_ALIAS_INVENTORY_SQL,
            live_alias_inventory_tail!(),
            "idx_edges_guard_aliases",
        )
    }
    static CORPUS_SQL: [LazyLock<String>; 2] = [
        LazyLock::new(|| corpus_sql(Layout::NullOpen)),
        LazyLock::new(|| corpus_sql(Layout::MaxOpen)),
    ];
    match role {
        StoreRole::Work => LIVE_ALIAS_INVENTORY_SQL.get(layout),
        StoreRole::Corpus => CORPUS_SQL[layout.index()].as_str(),
    }
}

/// Exact source-id inventory of live corpus `depends_on/alias-of` edges
/// targeting `concept_id`.
fn live_alias_inventory(
    tx: &Connection,
    layout: Layout,
    role: StoreRole,
    concept_id: &NodeId,
) -> Result<BTreeSet<NodeId>, SqliteError> {
    let mut stmt = tx.prepare_cached(live_alias_inventory_sql(layout, role))?;
    let mut rows = stmt.query([concept_id.as_str()])?;
    let mut aliases = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        aliases.insert(crate::reads::parse_node_id(&raw)?);
    }
    Ok(aliases)
}

#[derive(Debug)]
struct StoredOpenAliasProjection {
    to: NodeId,
    snapshot_start: Snapshot,
}

/// The in-transaction anchor half of the concept substrate's gate: every
/// anchored corpus concept is live, `concept.Concept`, at its expected
/// `snapshot_start`, with a set-equal live alias inventory, and every alias
/// transition in the batch accounts for its stored-open projections.
///
/// Split from the retirement predicate because the two run at DIFFERENT points
/// for a multi-scope refine: anchors before any write, zero-member after the
/// membership closes that make it true.
#[allow(clippy::too_many_arguments)]
fn gate_concept_anchors(
    tx: &Connection,
    layout: Layout,
    role: StoreRole,
    anchors: &BTreeMap<NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    retirements: &BTreeSet<NodeId>,
    mint: Option<&hylla_storage::traits::ConceptMint>,
    batch_nodes: &[Node],
    batch_edges: &[Edge],
) -> Result<(), SqliteError> {
    // A mint under `Missing` has no live corpus row to anchor — this
    // transaction is what creates it — so the create-or-heal gate stands
    // in for the liveness check on exactly that id.
    let minted_missing = mint.and_then(|mint| {
        (mint.expected == InitializeContentExpected::Missing).then_some(&mint.node.core.id)
    });
    if let Some(mint) = mint {
        let anchor = anchors
            .get(&mint.node.core.id)
            .expect("mint id was validated as an anchor key");
        gate_initialize_content(
            tx,
            layout,
            "corpus",
            "",
            "",
            &mint.node.core.id,
            mint.expected,
            anchor.expected_snapshot_start,
            &[],
        )?;
    }
    for (id, anchor) in anchors {
        if minted_missing == Some(id) {
            continue;
        }
        let row = open_cas_row(tx, layout, "corpus", "", "", id)?;
        if row.kind != "concept.Concept" {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "exact concept target has live kind {}, expected concept.Concept",
                    row.kind
                ),
            });
        }
        if row.snapshot_start != anchor.expected_snapshot_start.value() {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "concept version_start expected {} but open row is {}",
                    anchor.expected_snapshot_start.value(),
                    row.snapshot_start
                ),
            });
        }
        let actual_aliases = live_alias_inventory(tx, layout, role, id)?;
        if actual_aliases != anchor.expected_aliases {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "live alias inventory drifted: expected {:?}, actual {:?}",
                    anchor.expected_aliases, actual_aliases
                ),
            });
        }
    }
    validate_alias_transitions(tx, layout, anchors, retirements, batch_nodes, batch_edges)
}

/// Proves every retiring concept has ZERO live `expresses` membership across ALL
/// artifact scopes, read inside the caller's write-locked transaction.
fn gate_retirements_have_no_members(
    tx: &Connection,
    layout: Layout,
    role: StoreRole,
    retirements: &BTreeSet<NodeId>,
) -> Result<(), SqliteError> {
    for id in retirements {
        if let Some(member) = first_live_expresses_member(tx, layout, role, id)? {
            return Err(SqliteError::CasDrift {
                id: id.clone(),
                cause: CasDriftCause::AnchorDrift,
                detail: format!(
                    "cannot retire concept with live expresses membership from {member}"
                ),
            });
        }
    }
    Ok(())
}

/// Validates each corpus alias mutation against its exact live node/projection
/// state while the caller's IMMEDIATE transaction holds the write lock.
fn validate_alias_transitions(
    tx: &Connection,
    layout: Layout,
    anchors: &BTreeMap<NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    retirements: &BTreeSet<NodeId>,
    batch_nodes: &[Node],
    batch_edges: &[Edge],
) -> Result<(), SqliteError> {
    // The request alone decides a `malformed` refusal; `drifted` is reserved
    // for a check that read live state the caller's view no longer matches.
    let malformed = |id: NodeId, detail: String| SqliteError::CasDrift {
        id,
        cause: CasDriftCause::MalformedIntent,
        detail,
    };
    let drifted = |id: NodeId, detail: String| SqliteError::CasDrift {
        id,
        cause: CasDriftCause::AnchorDrift,
        detail,
    };
    let mut old_targets = BTreeMap::<NodeId, NodeId>::new();
    for (target, anchor) in anchors {
        for alias in &anchor.expected_aliases {
            if let Some(first) = old_targets.insert(alias.clone(), target.clone())
                && first != *target
            {
                return Err(malformed(
                    alias.clone(),
                    "one expected live alias appears under multiple anchored targets".to_string(),
                ));
            }
        }
    }

    for node in batch_nodes
        .iter()
        .filter(|node| node.core.kind.as_str() == "concept.ConceptAlias")
    {
        let source = &node.core.id;
        let Some(target) = node.core.content.as_deref().and_then(|content| {
            anchors
                .keys()
                .find(|candidate| candidate.as_str() == content)
        }) else {
            return Err(malformed(
                source.clone(),
                "concept.ConceptAlias content must equal one exact anchored target id".to_string(),
            ));
        };
        if source == target {
            return Err(malformed(
                source.clone(),
                "concept.ConceptAlias cannot target itself".to_string(),
            ));
        }
        if node.version.is_open() && retirements.contains(target) {
            return Err(malformed(
                source.clone(),
                "open concept alias cannot target a concept retiring in the same mutation"
                    .to_string(),
            ));
        }
        let open_batch = batch_edges
            .iter()
            .filter(|edge| edge.from == *source && edge.version.is_open())
            .collect::<Vec<_>>();
        let closed_batch = batch_edges
            .iter()
            .filter(|edge| edge.from == *source && edge.version.is_closed())
            .collect::<Vec<_>>();
        let stored_open = stored_open_alias_projections(tx, layout, source)?;

        if retirements.contains(source) {
            let anchor = anchors
                .get(source)
                .expect("retirement subset was validated");
            if node.version.snapshot_start <= anchor.expected_snapshot_start {
                return Err(malformed(
                    source.clone(),
                    "canonical-to-alias replacement must advance version_start past the concept anchor"
                        .to_string(),
                ));
            }
            const NO_OLD_PROJECTION: &str =
                "canonical-to-alias replacement cannot carry or inherit an old alias projection";
            if !closed_batch.is_empty() {
                return Err(malformed(source.clone(), NO_OLD_PROJECTION.to_string()));
            }
            if !stored_open.is_empty() {
                return Err(drifted(source.clone(), NO_OLD_PROJECTION.to_string()));
            }
            if open_batch.len() != 1
                || open_batch[0].to != *target
                || open_batch[0].version.snapshot_start != node.version.snapshot_start
            {
                return Err(malformed(
                    source.clone(),
                    "canonical-to-alias replacement must open exactly one paired alias-of projection at the replacement version"
                        .to_string(),
                ));
            }
            continue;
        }

        let Some(old_target) = old_targets.get(source) else {
            return Err(malformed(
                source.clone(),
                "alias mutation source is absent from the expected live alias inventory"
                    .to_string(),
            ));
        };
        let current = open_cas_row(tx, layout, "corpus", "", "", source)?;
        if current.kind != "concept.ConceptAlias"
            || current.content.as_deref() != Some(old_target.as_str())
        {
            return Err(drifted(
                source.clone(),
                "live alias node kind/content does not match its expected anchored target"
                    .to_string(),
            ));
        }
        let every_stored_open_closed_once = closed_batch.len() == stored_open.len()
            && stored_open.iter().all(|projection| {
                closed_batch
                    .iter()
                    .filter(|edge| {
                        edge.to == projection.to
                            && edge.version.snapshot_start == projection.snapshot_start
                    })
                    .count()
                    == 1
            })
            && closed_batch.iter().all(|edge| {
                stored_open.iter().any(|projection| {
                    edge.to == projection.to
                        && edge.version.snapshot_start == projection.snapshot_start
                })
            });
        if !every_stored_open_closed_once {
            return Err(drifted(
                source.clone(),
                "alias retarget/close must close every stored-open alias-of projection exactly once"
                    .to_string(),
            ));
        }

        for edge in &closed_batch {
            if !anchors.contains_key(&edge.to) && !retired_alias_target(tx, &edge.to, edge.version)?
            {
                return Err(drifted(
                    edge.to.clone(),
                    "unanchored projection close requires a retired canonical target".to_string(),
                ));
            }
        }

        if let Some(node_end) = node.version.snapshot_end {
            const CLOSE_ONLY: &str = "close-only alias mutation must pair the exact live alias node and every old projection at one close version";
            if target != old_target
                || !open_batch.is_empty()
                || closed_batch
                    .iter()
                    .any(|edge| !edge.version.ends_at(node_end))
            {
                return Err(malformed(source.clone(), CLOSE_ONLY.to_string()));
            }
            if node.version.snapshot_start != Snapshot::new(current.snapshot_start) {
                return Err(drifted(source.clone(), CLOSE_ONLY.to_string()));
            }
        } else {
            const RETARGET: &str = "alias retarget must advance the alias node, close every old projection at that version, and open exactly one projection matching node content";
            if target == old_target
                || open_batch.len() != 1
                || open_batch[0].to != *target
                || open_batch[0].version.snapshot_start != node.version.snapshot_start
                || closed_batch
                    .iter()
                    .any(|edge| !edge.version.ends_at(node.version.snapshot_start))
            {
                return Err(malformed(source.clone(), RETARGET.to_string()));
            }
            if node.version.snapshot_start <= Snapshot::new(current.snapshot_start) {
                return Err(drifted(source.clone(), RETARGET.to_string()));
            }
        }
    }
    Ok(())
}

/// The projection must have pointed at a published canonical row, and the last
/// published row must be a finally closed concept. An open row of any kind
/// still requires a live-target anchor, including a working replacement.
fn retired_alias_target(
    tx: &Connection,
    target: &NodeId,
    projection: SnapshotWindow,
) -> Result<bool, SqliteError> {
    let mut stmt = tx.prepare_cached(
        "SELECT kind, snapshot_start, snapshot_end FROM nodes
         WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = '' AND node_id = ?1
         ORDER BY snapshot_start DESC",
    )?;
    let mut rows = stmt.query([target.as_str()])?;
    let mut latest_published = true;
    let mut canonical_at_start = None;
    while let Some(row) = rows.next()? {
        let Some(end) = crate::window::end_from_stored(row.get(2)?).map(Snapshot::new) else {
            return Ok(false);
        };
        let start = Snapshot::new(row.get(1)?);
        if is_gdd_working_band(start) {
            continue;
        }
        let canonical = row.get::<_, String>(0)? == "concept.Concept";
        if latest_published {
            if !canonical || is_gdd_working_band(end) || end > projection.last_stamp() {
                return Ok(false);
            }
            latest_published = false;
        }
        if start <= projection.snapshot_start && canonical_at_start.is_none() {
            canonical_at_start =
                Some(canonical && (is_gdd_working_band(end) || end > projection.snapshot_start));
        }
    }
    Ok(canonical_at_start == Some(true))
}

/// Transition cleanup must close stored-open projections even when a bound endpoint hides them.
pub(crate) const STORED_OPEN_ALIAS_PROJECTIONS_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT to_id, snapshot_start FROM edges
             WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
               AND from_id = ?1 AND edge_family = 'depends_on'
               AND relation_kind = 'alias-of' AND ",
    w::open!(),
    "
             ORDER BY to_id, snapshot_start"
));

fn stored_open_alias_projections(
    tx: &Connection,
    layout: Layout,
    alias_id: &NodeId,
) -> Result<Vec<StoredOpenAliasProjection>, SqliteError> {
    let mut stmt = tx.prepare_cached(STORED_OPEN_ALIAS_PROJECTIONS_SQL.get(layout))?;
    let mut rows = stmt.query([alias_id.as_str()])?;
    let mut projections = Vec::new();
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        projections.push(StoredOpenAliasProjection {
            to: crate::reads::parse_node_id(&raw)?,
            snapshot_start: Snapshot::new(row.get(1)?),
        });
    }
    Ok(projections)
}

macro_rules! first_live_expresses_member_tail {
    () => {
        "
             ORDER BY scope_kind, artifact_id, branch, from_id
             LIMIT 1"
    };
}

/// The Work statement and the base for the Corpus statement.
pub(crate) const FIRST_LIVE_EXPRESSES_MEMBER_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT from_id FROM edges
             WHERE to_id = ?1 AND edge_family = 'depends_on'
               AND relation_kind = 'expresses' AND ",
    w::open!(),
    first_live_expresses_member_tail!()
));

fn first_live_expresses_member_sql(layout: Layout, role: StoreRole) -> &'static str {
    fn corpus_sql(layout: Layout) -> String {
        corpus_head_edge_sql(
            layout,
            FIRST_LIVE_EXPRESSES_MEMBER_SQL,
            first_live_expresses_member_tail!(),
            "idx_edges_guard_members",
        )
    }
    static CORPUS_SQL: [LazyLock<String>; 2] = [
        LazyLock::new(|| corpus_sql(Layout::NullOpen)),
        LazyLock::new(|| corpus_sql(Layout::MaxOpen)),
    ];
    match role {
        StoreRole::Work => FIRST_LIVE_EXPRESSES_MEMBER_SQL.get(layout),
        StoreRole::Corpus => CORPUS_SQL[layout.index()].as_str(),
    }
}

#[cfg(test)]
pub(crate) fn corpus_guard_benchmark_sql(layout: Layout) -> [&'static str; 4] {
    [
        first_live_expresses_member_sql(layout, StoreRole::Corpus),
        live_alias_inventory_sql(layout, StoreRole::Corpus),
        STORED_OPEN_ALIAS_PROJECTIONS_SQL.get(layout),
        live_containment_children_sql(layout, StoreRole::Corpus),
    ]
}

/// One globally live `expresses` source targeting `concept_id`, if any.
///
/// Deliberately omits scope predicates: retirement is corpus-global while
/// memberships live under every artifact scope.
fn first_live_expresses_member(
    tx: &Connection,
    layout: Layout,
    role: StoreRole,
    concept_id: &NodeId,
) -> Result<Option<String>, SqliteError> {
    let mut stmt = tx.prepare_cached(first_live_expresses_member_sql(layout, role))?;
    let mut rows = stmt.query([concept_id.as_str()])?;
    match rows.next()? {
        Some(row) => Ok(Some(row.get(0)?)),
        None => Ok(None),
    }
}

/// The open-window read of [`open_row_version_start`].
pub(crate) const OPEN_ROW_VERSION_START_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND ",
    w::open!()
));

/// The `snapshot_start` of the SINGLE open row for `node_id`, or `None` when the
/// identity has no open row (freshly minted this batch). Unlike
/// [`open_cas_row`], a missing row is NOT an error here — the caller (the F-D1 M3
/// batch-wide working-band sweep) only cares whether an EXISTING open row is a
/// live GDD working band. This reads `rows.next()` ONCE and returns that row's
/// `snapshot_start`; it does NOT probe for a second row. A duplicate open row is
/// corrupt lineage that the crate's write path (`apply`/`apply_cas` — the ONLY
/// mutators, both single-writer + duplicate-identity-guarded) cannot produce, so
/// it is unreachable through the port and detected by NEITHER this path nor
/// `close_open_node_window` (which likewise reads one row). `open_cas_row` alone
/// probes a second row, and only on the anchored CAS surface. Double-mirror
/// (InMemory) fidelity for the corrupt-lineage divergence is routed to M4.
fn open_row_version_start(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &NodeId,
) -> Result<Option<i64>, SqliteError> {
    let mut stmt = tx.prepare_cached(OPEN_ROW_VERSION_START_SQL.get(layout))?;
    let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id.as_str()))?;
    match rows.next()? {
        Some(row) => Ok(Some(row.get(0)?)),
        None => Ok(None),
    }
}

/// The single currently-open row's CAS-relevant fields for one identity.
struct OpenCasRow {
    snapshot_start: i64,
    locator_json: Option<String>,
    kind: String,
    name: String,
    content: Option<String>,
    /// Lossless stored enrichment blob — the typed prior-enrichment anchor
    /// `EnrichmentSubmit` compares against (the promoted status/pass columns are
    /// a projection, so only this round-trips an EXACT prior value).
    enrichment_json: Option<String>,
}

impl OpenCasRow {
    /// This open row's [`hylla_model::content_fingerprint`] — the same primitive
    /// the caller hashes its own `NodeCore` with, so both sides of a CAS anchor
    /// are computed once and identically.
    fn content_fingerprint(&self) -> Result<hylla_model::HashHex, SqliteError> {
        let locator = self
            .locator_json
            .as_deref()
            .map(serde_json::from_str::<Locator>)
            .transpose()?;
        Ok(hylla_model::content_fingerprint(
            &self.kind,
            &self.name,
            self.content.as_deref(),
            locator.as_ref(),
        ))
    }

    /// This open row's exact stored enrichment (`None` = never enriched).
    fn enrichment(&self) -> Result<Option<Enrichment>, SqliteError> {
        Ok(self
            .enrichment_json
            .as_deref()
            .map(serde_json::from_str::<Enrichment>)
            .transpose()?)
    }
}

/// The open-row read every [`open_cas_row`] anchor check makes.
///
/// Every raw-text column the anchors cover casts to BLOB so they see the bytes
/// that were written: `kind`, `name` (a tier-2 node's is its whole source
/// expression) and `content` may each legally contain U+0000 (`crate::text`).
pub(crate) const OPEN_CAS_ROW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, locator_json,
                    CAST(kind AS BLOB) AS kind,
                    CAST(name AS BLOB) AS name,
                    CAST(content AS BLOB) AS content, enrichment_json
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND ",
    w::open!()
));

/// Reads the SINGLE currently-open row for `node_id` inside the caller's
/// `IMMEDIATE` transaction — the shared read every [`cas_gate`] anchor check is
/// grounded in. A missing open row (evicted / never ingested) OR a duplicated
/// one (corrupt version lineage) is a LOUD [`SqliteError::CasDrift`], never a
/// silent CAS against an arbitrary row.
///
/// # Errors
/// [`SqliteError::CasDrift`] on a missing/duplicate open row;
/// [`SqliteError::Backend`] on a SQLite read failure.
fn open_cas_row(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &NodeId,
) -> Result<OpenCasRow, SqliteError> {
    let mut stmt = tx.prepare_cached(OPEN_CAS_ROW_SQL.get(layout))?;
    let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id.as_str()))?;

    let Some(row) = rows.next()? else {
        return Err(SqliteError::CasDrift {
            id: node_id.clone(),
            cause: CasDriftCause::TargetAbsent,
            detail: "no open row for node identity (evicted or never ingested)".to_string(),
        });
    };
    let out = OpenCasRow {
        snapshot_start: row.get(0)?,
        locator_json: row.get(1)?,
        // `kind`/`name` are NOT NULL in the schema, so a NULL here is corruption
        // rather than an absent value.
        kind: crate::text::blob_text(row, 2, "kind")?
            .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?,
        name: crate::text::blob_text(row, 3, "name")?
            .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?,
        content: crate::text::blob_text(row, 4, "content")?,
        enrichment_json: row.get(5)?,
    };

    // Exactly-one-open-row is the crate's own identity invariant; a second
    // open row means corrupt lineage, surfaced loudly rather than silently
    // CAS-ing against an arbitrary one.
    if rows.next()?.is_some() {
        return Err(SqliteError::CasDrift {
            id: node_id.clone(),
            cause: CasDriftCause::CorruptHistory,
            detail: "multiple open rows for identity (corrupt version lineage)".to_string(),
        });
    }

    Ok(out)
}

/// Half-open `[start,end)` rendering of a node window, `HEAD` for an open end.
fn describe_window(start: i64, end: Option<i64>) -> String {
    end.map_or_else(
        || format!("[{start},HEAD)"),
        |value| format!("[{start},{value})"),
    )
}

/// The closed-history read [`reject_closed_window_overlap`] makes. A row whose
/// end is the open end is no closed row, so it is left out.
pub(crate) const CLOSED_WINDOW_OVERLAP_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, snapshot_end FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    "
               AND snapshot_start <> ?5
               AND ?5 < snapshot_end
               AND (?6 IS NULL OR snapshot_start < ?6)
             ORDER BY snapshot_start
             LIMIT 1"
));

/// Refuses an incoming node window that INTERSECTS an already-CLOSED window of
/// the same identity.
///
/// [`close_open_node_window`] only sees rows with `snapshot_end IS NULL`, so a
/// write landing inside an identity's closed history is invisible to it: it
/// reports nothing to close and the caller's unconditional insert then commits
/// two windows covering the same snapshot. Non-overlap is what every temporal
/// read resolves against, so the storage layer owes it rather than trusting
/// callers to be forward-only.
///
/// TOUCHING IS NOT OVERLAPPING: half-open windows make a write at exactly a
/// prior window's end the ordinary next generation, and a write strictly after
/// one is an ordinary gap. Both stay legal. So does a SAME-`snapshot_start`
/// write, which the caller's `ON CONFLICT` upsert rewrites in place rather than
/// multiplying.
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the identity and both windows.
fn reject_closed_window_overlap(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    node_id: &NodeId,
    new_start: i64,
    new_end: Option<i64>,
) -> Result<(), SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    let mut stmt = tx.prepare_cached(CLOSED_WINDOW_OVERLAP_SQL.get(layout))?;
    let mut rows = stmt.query((
        scope_kind,
        artifact_id,
        branch,
        node_id.as_str(),
        new_start,
        new_end,
    ))?;

    let Some(row) = rows.next()? else {
        return Ok(());
    };
    Err(node_overlap_error(
        node_id,
        new_start,
        new_end,
        (row.get(0)?, row.get(1)?),
    ))
}

/// A closed window's start and end, as an overlap read returns them.
type PriorWindow = (i64, Option<i64>);

/// The refusal of an incoming node window that intersects the closed window
/// `prior` of the same identity.
fn node_overlap_error(
    node_id: &NodeId,
    new_start: i64,
    new_end: Option<i64>,
    prior: (i64, Option<i64>),
) -> SqliteError {
    SqliteError::CasDrift {
        id: node_id.clone(),
        cause: CasDriftCause::WindowOverlap,
        detail: format!(
            "incoming node window {} overlaps the closed window {}",
            describe_window(new_start, new_end),
            describe_window(prior.0, prior.1)
        ),
    }
}

pub(crate) use crate::edge_rows::{
    EDGE_COLUMNS, FRESH_EDGE_ROWS, cached_edge_sql, edge_upsert_rows_sql,
};
pub(crate) use crate::node_rows::{
    FRESH_NODE_ROWS, FULL_FRESH_NODE_SQL, NODE_COLUMNS, NODE_UPSERT_SQL, node_upsert_rows_sql,
};

/// The open-window read every node row of a scope holding rows makes first.
pub(crate) const OPEN_NODE_WINDOW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND ",
    w::open!()
));

/// Closes any open prior window for `node`'s identity, then upserts its row
/// at its own `snapshot_start`. Returns how many rows the close step
/// affected (0 or 1 — an identity has at most one open row at a time).
///
/// `probe` is false only when [`ProbePlan`] proved the scope holds no node
/// row, so there is no window to overlap or close.
fn apply_node(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    node: &Node,
    enforce_non_overlap: bool,
    probe: bool,
) -> Result<u64, SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    let node_id = node.core.id.as_str();
    let new_start = node.version.snapshot_start.value();

    if enforce_non_overlap && probe {
        reject_closed_window_overlap(
            tx,
            scope,
            &node.core.id,
            new_start,
            node.version.snapshot_end.map(Snapshot::value),
        )?;
    }

    let closed = if probe {
        close_open_node_window(
            tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            node_id,
            new_start,
            node.version.snapshot_end.map(Snapshot::value),
        )?
    } else {
        0
    };

    tx.prepare_cached(NODE_UPSERT_SQL)?
        .execute(rusqlite::params_from_iter(node_row(
            scope_kind,
            artifact_id,
            branch,
            node,
        )?))?;

    Ok(closed)
}

/// Writes every node of a scope that holds no node row, [`FRESH_NODE_ROWS`]
/// to a statement.
///
/// Every statement that writes `nodes` also pays for the keyword index its
/// triggers keep, whether or not a trigger fires: written one row to a
/// statement, a 1.05M-node ingest spent 64 s of a 76 s write there, and 500
/// rows to a statement brought the whole write to ~11 s. The rows, their
/// order, the conflict rule and every trigger are those of the row-by-row
/// write; only the statement count changes. A scope with rows takes the
/// row-by-row write or, on the ingest checkpoint, [`apply_nodes_batched`]:
/// both read and close each row's open window first.
fn insert_fresh_nodes(
    tx: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    nodes: &[Node],
) -> Result<(), SqliteError> {
    for chunk in nodes.chunks(FRESH_NODE_ROWS) {
        let mut values = Vec::with_capacity(chunk.len() * NODE_COLUMNS);
        for node in chunk {
            values.extend(node_row(scope_kind, artifact_id, branch, node)?);
        }
        write_node_chunk(tx, chunk.len(), values)?;
    }
    Ok(())
}

/// Writes the nodes of a scope that holds rows a chunk of [`FRESH_NODE_ROWS`]
/// at a time, and returns each node's close count in batch order.
///
/// Each chunk reads its closed-window overlaps and its open windows in one
/// statement each, decides every row in Rust through the rules
/// [`apply_node`] applies, then closes and writes. The batch carries at most
/// one row per identity (the caller refuses one that does not), and every
/// read and write touches only the row's own identity, so a read made before
/// the chunk's writes sees what the row-by-row read would. The closes run
/// before the upserts, so an identity's open row is closed before its next
/// row lands, as in the row-by-row write; the upserts keep batch order, so
/// rowids and the conflict rule match it.
///
/// The first failing row by batch order returns its error, as in the
/// row-by-row write. A SQL failure in a chunk's writes now comes after the
/// checks of that chunk's later rows. The row builders bind only values the
/// table's CHECK constraints accept, so only a trigger's refusal or a
/// storage failure could show that order, and the transaction rolls back
/// either way.
fn apply_nodes_batched(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    nodes: &[Node],
) -> Result<Vec<u64>, SqliteError> {
    let mut closes = Vec::with_capacity(nodes.len());
    for chunk in nodes.chunks(FRESH_NODE_ROWS) {
        let overlaps = closed_node_overlaps(tx, layout, scope_kind, artifact_id, branch, chunk)?;
        let open = open_node_windows(tx, layout, scope_kind, artifact_id, branch, chunk)?;
        let mut to_close = Vec::new();
        let mut values = Vec::with_capacity(chunk.len() * NODE_COLUMNS);
        for ((node, overlap), open_start) in chunk.iter().zip(overlaps).zip(open) {
            let new_start = node.version.snapshot_start.value();
            let new_end = node.version.snapshot_end.map(Snapshot::value);
            if let Some(prior) = overlap {
                return Err(node_overlap_error(&node.core.id, new_start, new_end, prior));
            }
            let node_id = node.core.id.as_str();
            let closed = match open_window_step(
                node_id,
                "committed node apply",
                open_start,
                new_start,
                new_end,
            )? {
                OpenWindowStep::InPlace(closed) => closed,
                OpenWindowStep::Close { open_start } => {
                    to_close.push((node_id, open_start, new_start));
                    1
                }
            };
            values.extend(node_row(scope_kind, artifact_id, branch, node)?);
            closes.push(closed);
        }
        for (node_id, open_start, new_start) in to_close {
            close_node_window_at(
                tx,
                LayoutScope {
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                },
                node_id,
                open_start,
                new_start,
            )?;
        }
        write_node_chunk(tx, chunk.len(), values)?;
    }
    Ok(closes)
}

/// Writes one chunk of node rows, bound in [`NODE_UPSERT_SQL`]'s column
/// order, in one statement.
fn write_node_chunk(
    tx: &Connection,
    rows: usize,
    values: Vec<rusqlite::types::Value>,
) -> Result<(), SqliteError> {
    with_chunk_statement(
        tx,
        rows,
        FRESH_NODE_ROWS,
        &FULL_FRESH_NODE_SQL,
        node_upsert_rows_sql,
        |stmt| {
            stmt.execute(rusqlite::params_from_iter(values))?;
            Ok(())
        },
    )
}

/// Runs `run` on the statement for a chunk of `rows` rows: the cached
/// `full` text for a full chunk of `full_rows`, else `text(rows)`.
fn with_chunk_statement<T>(
    tx: &Connection,
    rows: usize,
    full_rows: usize,
    full: &str,
    text: impl FnOnce(usize) -> String,
    run: impl FnOnce(&mut rusqlite::Statement<'_>) -> Result<T, SqliteError>,
) -> Result<T, SqliteError> {
    if rows == full_rows {
        let mut stmt = tx.prepare_cached(full)?;
        run(&mut stmt)
    } else {
        // The last chunk's length differs batch to batch, so it is never
        // kept in the cache, where it would evict a statement in use.
        let mut stmt = tx.prepare(&text(rows))?;
        run(&mut stmt)
    }
}

/// The `VALUES` rows of a chunk read: row `i` is `(i, ?a, ?b, ...)` with
/// `width` parameters, numbered after the three scope parameters.
fn chunk_values(rows: usize, width: usize) -> String {
    let mut values = String::new();
    for row in 0..rows {
        if row > 0 {
            values.push_str(", ");
        }
        values.push_str(&format!("({row}"));
        for column in 0..width {
            values.push_str(&format!(", ?{}", 4 + row * width + column));
        }
        values.push(')');
    }
    values
}

/// The three scope parameters every chunk read binds first.
fn scope_values(scope_kind: &str, artifact_id: &str, branch: &str) -> Vec<rusqlite::types::Value> {
    use rusqlite::types::Value;
    vec![
        Value::Text(scope_kind.to_owned()),
        Value::Text(artifact_id.to_owned()),
        Value::Text(branch.to_owned()),
    ]
}

/// Runs a chunk read whose rows start with the chunk index, and keeps for
/// each index the first row `read` gives, in the read's order.
fn first_per_row<T>(
    stmt: &mut rusqlite::Statement<'_>,
    params: Vec<rusqlite::types::Value>,
    rows: usize,
    read: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<Option<T>>, SqliteError> {
    let mut found: Vec<Option<T>> = (0..rows).map(|_| None).collect();
    let mut cursor = stmt.query(rusqlite::params_from_iter(params))?;
    while let Some(row) = cursor.next()? {
        let index: i64 = row.get(0)?;
        let slot = usize::try_from(index)
            .ok()
            .filter(|&slot| slot < rows)
            .ok_or_else(|| {
                SqliteError::CorruptRow(format!("chunk read returned row index {index}"))
            })?;
        if found[slot].is_none() {
            found[slot] = Some(read(row)?);
        }
    }
    Ok(found)
}

/// [`OPEN_NODE_WINDOW_SQL`] for a chunk of `rows` identities: each one's
/// open start, by its index in the chunk. `CROSS JOIN` keeps the chunk the
/// outer loop, so each identity is one primary-key search.
pub(crate) fn open_node_windows_sql(layout: Layout, rows: usize) -> String {
    format!(
        concat!(
            "WITH b(b_i, b_id) AS (VALUES {}) ",
            "SELECT b.b_i, n.snapshot_start FROM b CROSS JOIN nodes AS n ",
            "WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3 ",
            "AND n.node_id = b.b_id AND ",
            "{open_n}"
        ),
        chunk_values(rows, 1),
        open_n = in_layout!(layout, |w| w::open!("n."))
    )
}

/// [`open_node_windows_sql`] for a full chunk, the one text kept cached.
pub(crate) static FULL_OPEN_NODE_WINDOWS_SQL: [std::sync::LazyLock<String>; 2] = [
    std::sync::LazyLock::new(|| open_node_windows_sql(Layout::NullOpen, FRESH_NODE_ROWS)),
    std::sync::LazyLock::new(|| open_node_windows_sql(Layout::MaxOpen, FRESH_NODE_ROWS)),
];

/// [`CLOSED_WINDOW_OVERLAP_SQL`] for a chunk of `rows` identities: every
/// closed window each incoming window overlaps, earliest first, by the
/// identity's index in the chunk.
pub(crate) fn closed_node_overlaps_sql(layout: Layout, rows: usize) -> String {
    format!(
        concat!(
            "WITH b(b_i, b_id, b_s, b_e) AS (VALUES {}) ",
            "SELECT b.b_i, n.snapshot_start, n.snapshot_end FROM b CROSS JOIN nodes AS n ",
            "WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3 ",
            // The unary `+` keeps the version terms off every index, so the
            // read searches by identity, never along the scope's closed rows.
            "AND n.node_id = b.b_id AND +",
            "{closed_n}",
            " AND +",
            "{not_open_end_n}",
            " ",
            "AND n.snapshot_start <> b.b_s AND b.b_s < +n.snapshot_end ",
            "AND (b.b_e IS NULL OR n.snapshot_start < b.b_e) ",
            "ORDER BY b.b_i, n.snapshot_start"
        ),
        chunk_values(rows, 3),
        closed_n = in_layout!(layout, |w| w::closed!("n.")),
        not_open_end_n = in_layout!(layout, |w| w::not_open_end!("n."))
    )
}

/// [`closed_node_overlaps_sql`] for a full chunk, the one text kept cached.
pub(crate) static FULL_CLOSED_NODE_OVERLAPS_SQL: [std::sync::LazyLock<String>; 2] = [
    std::sync::LazyLock::new(|| closed_node_overlaps_sql(Layout::NullOpen, FRESH_NODE_ROWS)),
    std::sync::LazyLock::new(|| closed_node_overlaps_sql(Layout::MaxOpen, FRESH_NODE_ROWS)),
];

/// Each chunk node's open start, when its identity has an open row.
fn open_node_windows(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    chunk: &[Node],
) -> Result<Vec<Option<i64>>, SqliteError> {
    use rusqlite::types::Value;
    let mut params = scope_values(scope_kind, artifact_id, branch);
    params.extend(
        chunk
            .iter()
            .map(|node| Value::Text(node.core.id.as_str().to_owned())),
    );
    with_chunk_statement(
        tx,
        chunk.len(),
        FRESH_NODE_ROWS,
        &FULL_OPEN_NODE_WINDOWS_SQL[layout.index()],
        |rows| open_node_windows_sql(layout, rows),
        |stmt| first_per_row(stmt, params, chunk.len(), |row| row.get(1)),
    )
}

/// The earliest closed window each chunk node's window overlaps, if any.
fn closed_node_overlaps(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    chunk: &[Node],
) -> Result<Vec<Option<PriorWindow>>, SqliteError> {
    use rusqlite::types::Value;
    let mut params = scope_values(scope_kind, artifact_id, branch);
    for node in chunk {
        params.push(Value::Text(node.core.id.as_str().to_owned()));
        params.push(Value::Integer(node.version.snapshot_start.value()));
        params.push(
            node.version
                .snapshot_end
                .map_or(Value::Null, |end| Value::Integer(end.value())),
        );
    }
    with_chunk_statement(
        tx,
        chunk.len(),
        FRESH_NODE_ROWS,
        &FULL_CLOSED_NODE_OVERLAPS_SQL[layout.index()],
        |rows| closed_node_overlaps_sql(layout, rows),
        |stmt| {
            first_per_row(stmt, params, chunk.len(), |row| {
                Ok((row.get(1)?, row.get(2)?))
            })
        },
    )
}

/// One node's row, in [`NODE_UPSERT_SQL`]'s column order.
pub(crate) fn node_row(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node: &Node,
) -> Result<[rusqlite::types::Value; NODE_COLUMNS], SqliteError> {
    use rusqlite::types::Value;
    let text = |s: &str| Value::Text(s.to_owned());
    let opt_text = |s: Option<String>| s.map_or(Value::Null, Value::Text);
    let opt_int = |i: Option<i64>| i.map_or(Value::Null, Value::Integer);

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
    let snapshot_end = node.version.snapshot_end.map(Snapshot::value);
    let content = node.core.content.clone();
    // Durable external-fact weight; `None` stores SQL NULL — the
    // truthful "no fact asserted" legacy value, never a fabricated number.
    let veracity = node.core.veracity.map(f64::from);
    // Over-cap embed-reject flag (E4C-0). `bool`→`i64`
    // (0/1) for the INTEGER column; round-trips back through `row_to_node`'s
    // `!= 0` hydration. Written on EVERY upsert (never left to the column
    // DEFAULT) so a re-embed that clears it overwrites a prior `1`.
    let embedding_rejected = i64::from(node.core.embedding_rejected);
    let external_calls_json = crate::reads::external_calls_json(&node.core.external_calls)?;
    let split_label_json = crate::reads::split_label_json(node.core.split_label.as_ref())?;
    let structural_only = i64::from(node.core.structural_only);

    Ok([
        text(scope_kind),
        text(artifact_id),
        text(branch),
        text(node.core.id.as_str()),
        text(node.core.kind.as_str()),
        text(node.core.name.as_str()),
        opt_text(file_path),
        opt_text(locator_json),
        Value::Integer(node.version.snapshot_start.value()),
        opt_int(snapshot_end),
        opt_text(enrichment_json),
        opt_text(enrichment_status.map(str::to_owned)),
        opt_int(review_due),
        opt_int(review_pass),
        opt_text(content),
        veracity.map_or(Value::Null, Value::Real),
        Value::Integer(embedding_rejected),
        opt_text(external_calls_json),
        opt_text(split_label_json),
        Value::Integer(structural_only),
    ])
}

/// The closed-history read [`reject_closed_edge_window_overlap`] makes, on
/// the same terms as [`CLOSED_WINDOW_OVERLAP_SQL`].
pub(crate) const CLOSED_EDGE_WINDOW_OVERLAP_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, snapshot_end FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    "
               AND snapshot_start <> ?8
               AND ?8 < snapshot_end
               AND (?9 IS NULL OR snapshot_start < ?9)
             ORDER BY snapshot_start
             LIMIT 1"
));

/// Edge counterpart of [`reject_closed_window_overlap`], keyed on the edge
/// identity tuple. [`close_open_edge_window`] shares the node function's
/// open-only blind spot, so an edge write landing inside its identity's closed
/// history is equally invisible there and equally able to commit two windows
/// covering one snapshot. An edge is closed and a new one opened whenever a
/// dependency changes, so edge windows are read temporally on the same terms as
/// node windows.
///
/// Touching and same-`snapshot_start` writes stay legal for the reasons given on
/// [`reject_closed_window_overlap`].
///
/// # Errors
/// [`SqliteError::CasDrift`] naming the edge's `from` endpoint and both windows.
#[allow(clippy::too_many_arguments)]
fn reject_closed_edge_window_overlap(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
    relation_kind: &str,
    new_start: i64,
    new_end: Option<i64>,
) -> Result<(), SqliteError> {
    let mut stmt = tx.prepare_cached(CLOSED_EDGE_WINDOW_OVERLAP_SQL.get(layout))?;
    let mut rows = stmt.query(rusqlite::params![
        scope_kind,
        artifact_id,
        branch,
        edge.from.as_str(),
        edge.to.as_str(),
        edge.edge_family.as_str(),
        relation_kind,
        new_start,
        new_end,
    ])?;

    let Some(row) = rows.next()? else {
        return Ok(());
    };
    Err(edge_overlap_error(
        edge,
        relation_kind,
        new_start,
        new_end,
        (row.get(0)?, row.get(1)?),
    ))
}

/// The refusal of an incoming edge window that intersects the closed window
/// `prior` of the same identity.
fn edge_overlap_error(
    edge: &Edge,
    relation_kind: &str,
    new_start: i64,
    new_end: Option<i64>,
    prior: (i64, Option<i64>),
) -> SqliteError {
    SqliteError::CasDrift {
        id: edge.from.clone(),
        cause: CasDriftCause::WindowOverlap,
        detail: format!(
            "incoming edge window {} to {} ({}/{}) overlaps the closed window {}",
            describe_window(new_start, new_end),
            edge.to.as_str(),
            edge.edge_family.as_str(),
            relation_kind,
            describe_window(prior.0, prior.1)
        ),
    }
}

/// Closes any open prior window for `edge`'s identity, then upserts its row
/// at its own `snapshot_start`. See [`apply_node`] for the shared shape and
/// [`write_batch`] for why `enforce_non_overlap` exists, and [`ProbePlan`] for
/// `probe`.
#[allow(clippy::too_many_arguments)]
fn apply_edge(
    tx: &Connection,
    role: StoreRole,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
    enforce_non_overlap: bool,
    probe: bool,
) -> Result<u64, SqliteError> {
    let from_id = edge.from.as_str();
    let to_id = edge.to.as_str();
    let edge_family = edge.edge_family.as_str();
    // Empty-string sentinel encodes `relation_kind = None` (contains /
    // defines_value_of). Stored NOT NULL so it participates in the identity
    // PRIMARY KEY — a NULL there would be treated as distinct per row by
    // SQLite and break forward-only window-closing for non-depends_on edges.
    let relation_kind = edge.relation_kind.as_deref().unwrap_or("");
    let new_start = edge.version.snapshot_start.value();

    if enforce_non_overlap && probe {
        reject_closed_edge_window_overlap(
            tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            edge,
            relation_kind,
            new_start,
            edge.version.snapshot_end.map(Snapshot::value),
        )?;
    }

    let closed = if probe {
        close_open_edge_window(
            tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
            new_start,
            edge.version.snapshot_end.map(Snapshot::value),
        )?
    } else {
        0
    };

    tx.prepare_cached(cached_edge_sql(role, false))?
        .execute(rusqlite::params_from_iter(edge_row(
            scope_kind,
            artifact_id,
            branch,
            edge,
        )?))?;

    Ok(closed)
}

/// Writes every edge of a scope that holds no edge row, [`FRESH_EDGE_ROWS`]
/// to a statement.
///
/// One statement per edge makes a large fresh batch pay statement overhead
/// once per edge. SQLite runs a multi-row `INSERT` row by row, in `VALUES`
/// order: rowids, the `ON CONFLICT` rule (a later row meeting an earlier one
/// of the same statement takes the `DO UPDATE`) and every row trigger behave
/// as in the row-by-row write. With no edge row in the scope, the row-by-row
/// write closes no window either, so the batch's close count is unchanged.
fn insert_fresh_edges(
    tx: &Connection,
    role: StoreRole,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edges: &[Edge],
) -> Result<(), SqliteError> {
    for chunk in edges.chunks(FRESH_EDGE_ROWS) {
        let mut values = Vec::with_capacity(chunk.len() * EDGE_COLUMNS);
        for edge in chunk {
            values.extend(edge_row(scope_kind, artifact_id, branch, edge)?);
        }
        write_edge_chunk(tx, role, chunk.len(), values)?;
    }
    Ok(())
}

/// The edge counterpart of [`apply_nodes_batched`], a chunk of
/// [`FRESH_EDGE_ROWS`] at a time, keyed on the edge identity
/// (`from_id`, `to_id`, `edge_family`, `relation_kind`). Returns the
/// windows the batch's edges closed. The same reasons and the same one
/// difference in error order hold.
fn apply_edges_batched(
    tx: &Connection,
    role: StoreRole,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edges: &[Edge],
) -> Result<u64, SqliteError> {
    let mut windows_closed = 0;
    for chunk in edges.chunks(FRESH_EDGE_ROWS) {
        let overlaps = closed_edge_overlaps(tx, layout, scope_kind, artifact_id, branch, chunk)?;
        let open = open_edge_windows(tx, layout, scope_kind, artifact_id, branch, chunk)?;
        let mut to_close = Vec::new();
        let mut values = Vec::with_capacity(chunk.len() * EDGE_COLUMNS);
        for ((edge, overlap), open_start) in chunk.iter().zip(overlaps).zip(open) {
            let relation_kind = edge.relation_kind.as_deref().unwrap_or("");
            let new_start = edge.version.snapshot_start.value();
            let new_end = edge.version.snapshot_end.map(Snapshot::value);
            if let Some(prior) = overlap {
                return Err(edge_overlap_error(
                    edge,
                    relation_kind,
                    new_start,
                    new_end,
                    prior,
                ));
            }
            let from_id = edge.from.as_str();
            windows_closed += match open_window_step(
                from_id,
                "committed edge apply",
                open_start,
                new_start,
                new_end,
            )? {
                OpenWindowStep::InPlace(closed) => closed,
                OpenWindowStep::Close { open_start } => {
                    let identity = (
                        from_id,
                        edge.to.as_str(),
                        edge.edge_family.as_str(),
                        relation_kind,
                    );
                    to_close.push((identity, open_start, new_start));
                    1
                }
            };
            values.extend(edge_row(scope_kind, artifact_id, branch, edge)?);
        }
        for (identity, open_start, new_start) in to_close {
            close_edge_window_at(
                tx,
                LayoutScope {
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                },
                identity,
                open_start,
                new_start,
            )?;
        }
        write_edge_chunk(tx, role, chunk.len(), values)?;
    }
    Ok(windows_closed)
}

/// Writes one chunk of edge rows, bound in [`edge_upsert_rows_sql`]'s column
/// order, in one statement.
fn write_edge_chunk(
    tx: &Connection,
    role: StoreRole,
    rows: usize,
    values: Vec<rusqlite::types::Value>,
) -> Result<(), SqliteError> {
    with_chunk_statement(
        tx,
        rows,
        FRESH_EDGE_ROWS,
        cached_edge_sql(role, true),
        |rows| edge_upsert_rows_sql(role, rows),
        |stmt| {
            stmt.execute(rusqlite::params_from_iter(values))?;
            Ok(())
        },
    )
}

/// The open-window read of [`close_open_edge_window`] for a chunk of `rows`
/// edge identities: each one's open start, by its index in the chunk.
pub(crate) fn open_edge_windows_sql(layout: Layout, rows: usize) -> String {
    format!(
        concat!(
            "WITH b(b_i, b_from, b_to, b_family, b_relation) AS (VALUES {}) ",
            "SELECT b.b_i, e.snapshot_start FROM b CROSS JOIN edges AS e ",
            "WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3 ",
            "AND e.from_id = b.b_from AND e.to_id = b.b_to ",
            "AND e.edge_family = b.b_family AND e.relation_kind = b.b_relation AND ",
            "{open_e}"
        ),
        chunk_values(rows, 4),
        open_e = in_layout!(layout, |w| w::open!("e."))
    )
}

/// [`open_edge_windows_sql`] for a full chunk, the one text kept cached.
pub(crate) static FULL_OPEN_EDGE_WINDOWS_SQL: [std::sync::LazyLock<String>; 2] = [
    std::sync::LazyLock::new(|| open_edge_windows_sql(Layout::NullOpen, FRESH_EDGE_ROWS)),
    std::sync::LazyLock::new(|| open_edge_windows_sql(Layout::MaxOpen, FRESH_EDGE_ROWS)),
];

/// The closed-history read of [`reject_closed_edge_window_overlap`] for a
/// chunk of `rows` edge identities: every closed window each incoming window
/// overlaps, earliest first, by the identity's index in the chunk.
pub(crate) fn closed_edge_overlaps_sql(layout: Layout, rows: usize) -> String {
    format!(
        concat!(
            "WITH b(b_i, b_from, b_to, b_family, b_relation, b_s, b_e) AS (VALUES {}) ",
            "SELECT b.b_i, e.snapshot_start, e.snapshot_end FROM b CROSS JOIN edges AS e ",
            "WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3 ",
            "AND e.from_id = b.b_from AND e.to_id = b.b_to ",
            "AND e.edge_family = b.b_family AND e.relation_kind = b.b_relation ",
            // As in the node read, the unary `+` keeps the version terms off
            // every index.
            "AND +",
            "{closed_e}",
            " AND +",
            "{not_open_end_e}",
            " ",
            "AND e.snapshot_start <> b.b_s AND b.b_s < +e.snapshot_end ",
            "AND (b.b_e IS NULL OR e.snapshot_start < b.b_e) ",
            "ORDER BY b.b_i, e.snapshot_start"
        ),
        chunk_values(rows, 6),
        closed_e = in_layout!(layout, |w| w::closed!("e.")),
        not_open_end_e = in_layout!(layout, |w| w::not_open_end!("e."))
    )
}

/// [`closed_edge_overlaps_sql`] for a full chunk, the one text kept cached.
pub(crate) static FULL_CLOSED_EDGE_OVERLAPS_SQL: [std::sync::LazyLock<String>; 2] = [
    std::sync::LazyLock::new(|| closed_edge_overlaps_sql(Layout::NullOpen, FRESH_EDGE_ROWS)),
    std::sync::LazyLock::new(|| closed_edge_overlaps_sql(Layout::MaxOpen, FRESH_EDGE_ROWS)),
];

/// The identity parameters of one edge, the stand-in `""` for no relation
/// kind included.
fn edge_identity_values(edge: &Edge) -> [rusqlite::types::Value; 4] {
    use rusqlite::types::Value;
    [
        Value::Text(edge.from.as_str().to_owned()),
        Value::Text(edge.to.as_str().to_owned()),
        Value::Text(edge.edge_family.as_str().to_owned()),
        Value::Text(edge.relation_kind.as_deref().unwrap_or("").to_owned()),
    ]
}

/// Each chunk edge's open start, when its identity has an open row.
fn open_edge_windows(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    chunk: &[Edge],
) -> Result<Vec<Option<i64>>, SqliteError> {
    let mut params = scope_values(scope_kind, artifact_id, branch);
    for edge in chunk {
        params.extend(edge_identity_values(edge));
    }
    with_chunk_statement(
        tx,
        chunk.len(),
        FRESH_EDGE_ROWS,
        &FULL_OPEN_EDGE_WINDOWS_SQL[layout.index()],
        |rows| open_edge_windows_sql(layout, rows),
        |stmt| first_per_row(stmt, params, chunk.len(), |row| row.get(1)),
    )
}

/// The earliest closed window each chunk edge's window overlaps, if any.
fn closed_edge_overlaps(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    chunk: &[Edge],
) -> Result<Vec<Option<PriorWindow>>, SqliteError> {
    use rusqlite::types::Value;
    let mut params = scope_values(scope_kind, artifact_id, branch);
    for edge in chunk {
        params.extend(edge_identity_values(edge));
        params.push(Value::Integer(edge.version.snapshot_start.value()));
        params.push(
            edge.version
                .snapshot_end
                .map_or(Value::Null, |end| Value::Integer(end.value())),
        );
    }
    with_chunk_statement(
        tx,
        chunk.len(),
        FRESH_EDGE_ROWS,
        &FULL_CLOSED_EDGE_OVERLAPS_SQL[layout.index()],
        |rows| closed_edge_overlaps_sql(layout, rows),
        |stmt| {
            first_per_row(stmt, params, chunk.len(), |row| {
                Ok((row.get(1)?, row.get(2)?))
            })
        },
    )
}

/// One edge's row, in [`edge_upsert_rows_sql`]'s column order. Both the row-by-row
/// and the many-row write bind this, so the two cannot store different values.
pub(crate) fn edge_row(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
) -> Result<[rusqlite::types::Value; EDGE_COLUMNS], SqliteError> {
    use rusqlite::types::Value;
    let text = |s: &str| Value::Text(s.to_owned());
    let opt_int = |i: Option<i64>| i.map_or(Value::Null, Value::Integer);

    // Empty-string sentinel for `relation_kind = None`; see [`apply_edge`].
    let relation_kind = edge.relation_kind.as_deref().unwrap_or("");
    // Durable external-fact weight. `None` stores SQL NULL, so an
    // edge with no weight never reads back as one weighted zero.
    let veracity = edge.veracity.map(f64::from);
    let (span_ordinal, span_start, span_end) = span_columns(edge)?;

    Ok([
        text(scope_kind),
        text(artifact_id),
        text(branch),
        text(edge.from.as_str()),
        text(edge.to.as_str()),
        text(edge.edge_family.as_str()),
        text(relation_kind),
        text(edge.algo_provenance.as_str()),
        Value::Real(f64::from(edge.confidence)),
        text(confidence_tier_str(edge.confidence_tier)),
        veracity.map_or(Value::Null, Value::Real),
        Value::Integer(edge.version.snapshot_start.value()),
        opt_int(edge.version.snapshot_end.map(Snapshot::value)),
        opt_int(span_ordinal),
        opt_int(span_start),
        opt_int(span_end),
    ])
}

/// Looks up the single open row (if any) for a node identity and, when the
/// new write is strictly forward of it, closes it. A SAME-`snapshot_start` write
/// runs no close here, but if it carries a `snapshot_end` (`new_end`) the caller's
/// ON CONFLICT upsert closes the window in place — counted as 1 so `windows_closed`
/// never under-reports that real open→closed transition (fixB / sol-d1-8).
/// Returns 0/1 closed rows.
///
/// This performs the forward-only check EXPLICITLY (via
/// [`SnapshotWindow::close`], the domain model's own guard) rather than
/// relying on a `WHERE snapshot_start < ?1` filter on the `UPDATE` — that
/// filter alone silently no-ops (0 rows affected, no error) on a backward or
/// duplicate write, leaving the stale row open and letting the unconditional
/// `INSERT` that follows create a SECOND open row for the same identity,
/// which corrupts the crate's own "at most one open row per identity"
/// invariant that real `as_of` reads depend on. Looking the open row
/// up first lets a backward write fail loudly with [`SqliteError::Snapshot`]
/// instead.
///
/// # Errors
/// [`SqliteError::Snapshot`] if an open row exists whose `snapshot_start` is
/// not strictly less than `new_start` (i.e. the write is backward or, if
/// truly a duplicate of the SAME `snapshot_start`, is left untouched here and
/// handled by the caller's `ON CONFLICT` upsert instead of being treated as
/// a window close).
#[allow(clippy::too_many_arguments)]
fn close_open_node_window(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &str,
    new_start: i64,
    new_end: Option<i64>,
) -> Result<u64, SqliteError> {
    // Read and released before the close below writes the same table.
    let open_start: Option<i64> = {
        let mut stmt = tx.prepare_cached(OPEN_NODE_WINDOW_SQL.get(layout))?;
        let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id))?;
        match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        }
    };
    match open_window_step(
        node_id,
        "committed node apply",
        open_start,
        new_start,
        new_end,
    )? {
        OpenWindowStep::InPlace(closed) => Ok(closed),
        OpenWindowStep::Close { open_start } => {
            close_node_window_at(
                tx,
                LayoutScope {
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                },
                node_id,
                open_start,
                new_start,
            )?;
            Ok(1)
        }
    }
}

/// What one row does to its identity's open window. The row-by-row and the
/// batched write both decide through [`open_window_step`], so the two cannot
/// differ on a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenWindowStep {
    /// No separate close runs. The count is what the row's own upsert closes:
    /// 0 with no open row or on a same-start re-open, 1 when a same-start row
    /// carries a `snapshot_end` and the upsert closes the window in place.
    InPlace(u64),
    /// The open row starting at `open_start` closes at the row's own start.
    Close { open_start: i64 },
}

/// Decides what a row starting at `new_start` does to the open window of its
/// identity `id`, which starts at `open_start` when one is open.
///
/// # Errors
/// [`SqliteError::CasDrift`] when the open row is a live GDD working row;
/// [`SqliteError::Snapshot`] when the row is not strictly forward of it.
fn open_window_step(
    id: &str,
    apply: &str,
    open_start: Option<i64>,
    new_start: i64,
    new_end: Option<i64>,
) -> Result<OpenWindowStep, SqliteError> {
    let Some(open_start) = open_start else {
        // No prior open row for this identity — nothing to close.
        return Ok(OpenWindowStep::InPlace(0));
    };

    // A committed apply must not close a LIVE working open row into the
    // committed band — that is a mid-session GDD edit only
    // advance_working/promote_working may move.
    reject_working_clobber(
        id,
        open_start,
        WindowBound::Start,
        apply,
        ClobberRemedy::Ingest,
    )?;

    if open_start == new_start {
        // SAME `snapshot_start`: no separate close runs — the caller's
        // `ON CONFLICT` upsert rewrites the row in place. But if the incoming row
        // carries a `snapshot_end` while the open row had none, that upsert
        // TRANSITIONS the window open→closed, a real close the count must
        // reflect. A same-start re-OPEN (`new_end` None) is idempotent → 0.
        return Ok(OpenWindowStep::InPlace(u64::from(new_end.is_some())));
    }

    // Enforce forward-only via the domain model's own guard — never a raw
    // comparison re-derived here.
    SnapshotWindow::open(Snapshot::new(open_start)).close(Snapshot::new(new_start))?;
    Ok(OpenWindowStep::Close { open_start })
}

/// Closes the open node row of `node_id` that starts at `open_start`, at
/// `new_start`.
fn close_node_window_at(
    tx: &Connection,
    scope: LayoutScope<'_>,
    node_id: &str,
    open_start: i64,
    new_start: i64,
) -> Result<(), SqliteError> {
    tx.prepare_cached(node_rows::CLOSE_AT_APPLY_SQL.get(scope.layout))?
        .execute((
            new_start,
            scope.scope_kind,
            scope.artifact_id,
            scope.branch,
            node_id,
            open_start,
        ))?;
    Ok(())
}

/// The open-window read [`close_open_edge_window`] makes before its close.
pub(crate) const OPEN_EDGE_WINDOW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND ",
    w::open!()
));

/// Edge counterpart of [`close_open_node_window`] — identical shape, keyed
/// on the edge identity tuple `(from_id, to_id, edge_family, relation_kind)`
/// instead of a single `node_id`. See that function's doc comment for why the
/// open row is looked up and validated explicitly rather than relying on a
/// raw `<` filter, AND for why a same-start row carrying `new_end` counts as a
/// window close (the upsert transitions open→closed — fixB / sol-d1-8).
///
/// # Errors
/// [`SqliteError::Snapshot`] under the same condition as
/// [`close_open_node_window`].
#[allow(clippy::too_many_arguments)]
fn close_open_edge_window(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    from_id: &str,
    to_id: &str,
    edge_family: &str,
    relation_kind: &str,
    new_start: i64,
    new_end: Option<i64>,
) -> Result<u64, SqliteError> {
    // Read and released before the close below writes the same table.
    let open_start: Option<i64> = {
        let mut stmt = tx.prepare_cached(OPEN_EDGE_WINDOW_SQL.get(layout))?;
        let mut rows = stmt.query((
            scope_kind,
            artifact_id,
            branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
        ))?;
        match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        }
    };
    // A live working open EDGE row is refused as a node row is; `from_id`
    // names it.
    match open_window_step(
        from_id,
        "committed edge apply",
        open_start,
        new_start,
        new_end,
    )? {
        OpenWindowStep::InPlace(closed) => Ok(closed),
        OpenWindowStep::Close { open_start } => {
            close_edge_window_at(
                tx,
                LayoutScope {
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                },
                (from_id, to_id, edge_family, relation_kind),
                open_start,
                new_start,
            )?;
            Ok(1)
        }
    }
}

/// Closes the open edge row of `identity` (`from_id`, `to_id`,
/// `edge_family`, `relation_kind`) that starts at `open_start`, at
/// `new_start`.
fn close_edge_window_at(
    tx: &Connection,
    scope: LayoutScope<'_>,
    identity: (&str, &str, &str, &str),
    open_start: i64,
    new_start: i64,
) -> Result<(), SqliteError> {
    let (from_id, to_id, edge_family, relation_kind) = identity;
    tx.prepare_cached(edge_rows::CLOSE_AT_APPLY_SQL.get(scope.layout))?
        .execute((
            new_start,
            scope.scope_kind,
            scope.artifact_id,
            scope.branch,
            from_id,
            to_id,
            edge_family,
            relation_kind,
            open_start,
        ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, EdgeFamily, Enrichment, EnrichmentStatus, HashHex, NodeCore, NodeIdBuilder,
        Scope, SnapshotWindow, corpus_concept_namespace,
    };
    use hylla_test_support::rows::{EmbeddingRow, ScopeKey, Window, end_from_stored, open_sql};
    use pretty_assertions::assert_eq;
    use rusqlite::TransactionBehavior;
    use tokio::sync::Barrier;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    /// The overlap reads take their closed test from the window home and keep
    /// the text they had, so the statement cache and the plan see the same text.
    #[test]
    fn the_closed_overlap_reads_keep_their_text() {
        let layout = crate::window::Layout::NullOpen;
        assert_eq!(
            closed_node_overlaps_sql(layout, 2),
            format!(
                concat!(
                    "WITH b(b_i, b_id, b_s, b_e) AS (VALUES {}) ",
                    "SELECT b.b_i, n.snapshot_start, n.snapshot_end FROM b CROSS JOIN nodes AS n ",
                    "WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3 ",
                    "AND n.node_id = b.b_id AND +n.snapshot_end IS NOT NULL ",
                    "AND +n.snapshot_end < 9223372036854775807 ",
                    "AND n.snapshot_start <> b.b_s AND b.b_s < +n.snapshot_end ",
                    "AND (b.b_e IS NULL OR n.snapshot_start < b.b_e) ",
                    "ORDER BY b.b_i, n.snapshot_start"
                ),
                chunk_values(2, 3)
            )
        );
        assert_eq!(
            closed_edge_overlaps_sql(layout, 2),
            format!(
                concat!(
                    "WITH b(b_i, b_from, b_to, b_family, b_relation, b_s, b_e) AS (VALUES {}) ",
                    "SELECT b.b_i, e.snapshot_start, e.snapshot_end FROM b CROSS JOIN edges AS e ",
                    "WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3 ",
                    "AND e.from_id = b.b_from AND e.to_id = b.b_to ",
                    "AND e.edge_family = b.b_family AND e.relation_kind = b.b_relation ",
                    "AND +e.snapshot_end IS NOT NULL ",
                    "AND +e.snapshot_end < 9223372036854775807 ",
                    "AND e.snapshot_start <> b.b_s AND b.b_s < +e.snapshot_end ",
                    "AND (b.b_e IS NULL OR e.snapshot_start < b.b_e) ",
                    "ORDER BY b.b_i, e.snapshot_start"
                ),
                chunk_values(2, 6)
            )
        );
    }

    /// Schema-ready test store with a concrete vector capability.
    async fn vector_store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("non-zero"))
            .expect("configure vector dim");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn fresh_corpus_mint_does_not_sweep_unrelated_embedding_windows() {
        use hylla_storage::traits::{ConceptMint, ConceptMutationAnchor};

        let storage = vector_store().await;
        let first = Snapshot::committed(1).expect("first");
        let second = Snapshot::committed(2).expect("second");
        let orphan_id = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("orphan")
            .build();
        let mut orphan = node_at(first.value());
        orphan.core.id = orphan_id.clone();
        orphan.core.scope = Scope::Corpus;
        orphan.core.kind = "concept.Concept".into();
        orphan.version = SnapshotWindow::open(first)
            .close(second)
            .expect("closed window");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                nodes: vec![orphan],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("closed corpus node");
        let stored_id = orphan_id.clone();
        storage
            .conn
            .with_conn(move |conn| {
                EmbeddingRow::new(
                    ScopeKey::corpus(),
                    stored_id.as_str(),
                    "content",
                    vec![0u8; 32],
                    Window::open(first.value()),
                )
                .insert(conn)?;
                Ok(())
            })
            .await
            .expect("legacy open vector");
        let source = node_at(first.value());
        let source_id = source.core.id.clone();
        storage
            .apply(changeset_with(vec![source]))
            .await
            .expect("source");
        let concept_id = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("fresh-mint")
            .build();
        let mut concept = node_at(second.value());
        concept.core.id = concept_id.clone();
        concept.core.scope = Scope::Corpus;
        concept.core.kind = "concept.Concept".into();
        concept.core.content = Some("new concept".into());
        let edge = Edge {
            from: source_id,
            to: concept_id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "fixture".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(second),
            span: None,
        };
        storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Artifact(artifact()),
                    nodes: vec![],
                    edges: vec![edge],
                    evict_file_paths: vec![],
                },
                CasExpectation {
                    node_id: concept_id.clone(),
                    expected_snapshot_start: second,
                    intent: CasIntent::ConceptMutation {
                        anchors: BTreeMap::from([(
                            concept_id,
                            ConceptMutationAnchor {
                                expected_snapshot_start: second,
                                expected_aliases: BTreeSet::new(),
                            },
                        )]),
                        retirements: BTreeSet::new(),
                        mint: Some(Box::new(ConceptMint {
                            node: concept,
                            expected: InitializeContentExpected::Missing,
                        })),
                    },
                },
            )
            .await
            .expect("fresh mint");
        let end: Option<i64> = storage.conn.with_read(move |conn| {
            conn.query_row("SELECT snapshot_end FROM node_embeddings WHERE scope_kind='corpus' AND node_id=?", [orphan_id.as_str()], |row| row.get(0).map(end_from_stored)).map_err(SqliteError::from)
        }).await.expect("embedding window");
        assert_eq!(
            end, None,
            "a mint closing no node must not sweep unrelated corpus history"
        );
    }

    #[tokio::test]
    async fn concept_mint_cas_rejects_a_stale_membership_source_without_writes() {
        use futures::TryStreamExt;
        use hylla_model::{EdgeQuery, NodeQuery, SnapshotPredicate};
        use hylla_storage::traits::{ConceptMint, ConceptMutationAnchor};

        let storage = store().await;
        let membership_snapshot = Snapshot::committed(1).expect("membership snapshot");
        let replacement_snapshot = Snapshot::committed(2).expect("replacement snapshot");
        let concept_snapshot = Snapshot::committed(3).expect("corpus mint snapshot");
        let source = node_at(membership_snapshot.value());
        let source_id = source.core.id.clone();
        let scope = source.core.scope.clone();
        storage
            .apply(changeset_with(vec![source]))
            .await
            .expect("seed membership source");

        let concept = transition_concept("stale-membership-mint", concept_snapshot);
        let concept_id = concept.core.id.clone();
        let membership = Edge {
            from: source_id.clone(),
            to: concept_id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            scope: scope.clone(),
            algo_provenance: "fixture".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(membership_snapshot),
            span: None,
        };
        let mut replacement = node_at(replacement_snapshot.value());
        replacement.core.content = Some("changed source".into());
        storage
            .apply(changeset_with(vec![replacement]))
            .await
            .expect("replace source before the mint lands");

        let err = storage
            .apply_cas(
                ChangeSet {
                    edges: vec![membership],
                    ..changeset_with(vec![])
                },
                CasExpectation {
                    node_id: concept_id.clone(),
                    expected_snapshot_start: concept_snapshot,
                    intent: CasIntent::ConceptMutation {
                        anchors: BTreeMap::from([(
                            concept_id.clone(),
                            ConceptMutationAnchor {
                                expected_snapshot_start: concept_snapshot,
                                expected_aliases: BTreeSet::new(),
                            },
                        )]),
                        retirements: BTreeSet::new(),
                        mint: Some(Box::new(ConceptMint {
                            node: concept,
                            expected: InitializeContentExpected::Missing,
                        })),
                    },
                },
            )
            .await
            .expect_err("mint must reject a membership bound to the replaced source row");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, cause: CasDriftCause::StaleSnapshot, .. }
                if id == &source_id),
            "expected stale snapshot for the source, got {err:?}"
        );

        let concepts: Vec<_> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Corpus),
                snapshot: Some(SnapshotPredicate::AtOrAfter(concept_snapshot)),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("read corpus history");
        assert!(concepts.is_empty(), "rejected mint stored a corpus concept");

        // Point reads could hide a stored edge bound to the replaced row.
        let memberships: Vec<_> = storage
            .edges(EdgeQuery {
                scope: Some(scope),
                from: Some(source_id),
                to: Some(concept_id),
                snapshot: Some(SnapshotPredicate::AtOrAfter(membership_snapshot)),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("read membership history");
        assert!(memberships.is_empty(), "rejected mint stored a membership");
    }

    /// The refine route's corpus batch closes a concept's node window (a
    /// prune), and the same write closes the concept's open vector at that
    /// close. Nothing else on this route retires a corpus vector, so the
    /// batch's own closed ids are the only thing that can.
    #[tokio::test]
    async fn a_refine_prune_closes_the_concept_vector_in_the_same_write() {
        use hylla_storage::traits::ConceptMutationAnchor;

        let storage = vector_store().await;
        let live = Snapshot::committed(1).expect("c1");
        let close_at = Snapshot::committed(2).expect("c2");
        let concept = race_concept(live);
        let concept_id = concept.core.id.clone();
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed the live concept");
        let stored_id = concept_id.clone();
        storage
            .conn
            .with_conn(move |conn| {
                EmbeddingRow::new(
                    ScopeKey::corpus(),
                    stored_id.as_str(),
                    "content",
                    vec![0u8; 32],
                    Window::open(live.value()),
                )
                .insert(conn)?;
                Ok(())
            })
            .await
            .expect("the concept's open vector");

        let mut retired = concept;
        retired.version = SnapshotWindow::open(live)
            .close(close_at)
            .expect("close concept");
        storage
            .apply_concept_refine(ConceptRefineWrite {
                corpus: Some(ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![retired],
                    edges: Vec::new(),
                }),
                memberships: Vec::new(),
                anchors: BTreeMap::from([(
                    concept_id.clone(),
                    ConceptMutationAnchor {
                        expected_snapshot_start: live,
                        expected_aliases: BTreeSet::new(),
                    },
                )]),
                retirements: BTreeSet::from([concept_id.clone()]),
                gated: concept_id.clone(),
            })
            .await
            .expect("the prune lands");

        let read_id = concept_id.clone();
        let end: Option<i64> = storage
            .conn
            .with_read(move |conn| {
                conn.query_row(
                    "SELECT snapshot_end FROM node_embeddings WHERE scope_kind='corpus' AND node_id=?",
                    [read_id.as_str()],
                    |row| row.get(0).map(end_from_stored),
                )
                .map_err(SqliteError::from)
            })
            .await
            .expect("embedding window");
        assert_eq!(
            end,
            Some(close_at.value()),
            "the write that closed the concept closed its vector at the same close"
        );
    }

    /// Raw vector windows for one artifact identity.
    async fn embedding_windows(storage: &SqliteStorage, id: &NodeId) -> Vec<(i64, Option<i64>)> {
        let scope = Scope::Artifact(artifact());
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY snapshot_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("embedding windows");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("embedding window row") {
            windows.push((
                row.get(0).expect("version_start"),
                end_from_stored(row.get(1).expect("version_end")),
            ));
        }
        windows
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node_at(snapshot_start: i64) -> Node {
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot_start)),
            enrichment: None,
            position: None,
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
    /// carrying a `snapshot_start` in a GDD working band (`>= SCALE`, off a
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
            matches!(err, SqliteError::WorkingBandApply { snapshot_start } if snapshot_start == working),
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

    /// A node whose window OPENS on a committed boundary but CLOSES into a GDD
    /// working band (`snapshot_end % SCALE != 0`) — the probe5 shape. The
    /// `snapshot_start` is committed, so the old `snapshot_start`-only guard let
    /// it through.
    fn node_closed_into_working(committed_start: i64, working_end: i64) -> Node {
        let mut n = node_at(committed_start);
        n.version = SnapshotWindow::open(Snapshot::new(committed_start))
            .close(Snapshot::new(working_end))
            .expect("close forward");
        n
    }

    /// K1 HAZARD PROOF (probe5): a COMMITTED row closed INTO the working band is
    /// NOT swept by `reconcile_working_band` — it is RESURRECTED
    /// (`snapshot_end → NULL`). Seeded raw (guard bypassed), one reconcile pass
    /// re-opens the closed window, proving the resurrection the guard must
    /// forbid at the write boundary is real.
    #[tokio::test]
    async fn reconcile_resurrects_a_committed_row_closed_into_working_band() {
        let storage = store().await;
        let committed = Snapshot::committed(1).unwrap().value();
        let working = committed + 1; // N*SCALE + 1, a working-band snapshot
        storage
            .seed_raw(changeset_with(vec![node_closed_into_working(
                committed, working,
            )]))
            .await
            .expect("seed the closed-into-working row raw (guard bypassed)");

        let report = storage
            .reconcile_working_band(&artifact(), 1)
            .await
            .expect("reconcile");
        assert_eq!(
            report.committed_rows_reopened, 1,
            "reconcile resurrects the committed row closed into the working band"
        );
    }

    /// K1 GUARD (probe5 closed): plain `apply` REJECTS a `ChangeSet` whose node
    /// closes into a GDD working band (committed `snapshot_start`, working-band
    /// `snapshot_end`) — the shape `reconcile` would resurrect. Rejected LOUD and
    /// typed carrying the offending END snapshot, with ZERO writes: the
    /// resurrection stays unconstructible through `apply`.
    #[tokio::test]
    async fn apply_rejects_a_working_band_version_end() {
        let storage = store().await;
        let committed = Snapshot::committed(1).unwrap().value();
        let working = committed + 1;
        let err = storage
            .apply(changeset_with(vec![node_closed_into_working(
                committed, working,
            )]))
            .await
            .expect_err("closed-into-working ChangeSet must be rejected");
        assert!(
            matches!(err, SqliteError::WorkingBandApply { snapshot_start } if snapshot_start == working),
            "typed WorkingBandApply carrying the offending window END, got {err:?}"
        );
        let mut rows = storage
            .conn
            .query("SELECT COUNT(*) FROM nodes", ())
            .await
            .expect("count query");
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0, "rejected apply performed no writes");
    }

    /// The acceptance test this unit exists for: apply twice at increasing
    /// versions for the same node identity, and confirm BOTH rows are
    /// physically present afterward — the first with a closed window, the
    /// second still open. This is what "real time-travel, not a Go-MVP-style
    /// snapshot_end column nobody ever writes" means concretely.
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
                "SELECT snapshot_start, snapshot_end FROM nodes
                 WHERE node_id = ?1 ORDER BY snapshot_start",
                [NodeIdBuilder::new(&artifact())
                    .segment("thing")
                    .build()
                    .as_str()],
            )
            .await
            .expect("query rows");

        let first = rows.next().await.unwrap().expect("first row present");
        let first_start: i64 = first.get(0).unwrap();
        let first_end: Option<i64> = end_from_stored(first.get(1).unwrap());
        assert_eq!(first_start, 1);
        assert_eq!(
            first_end,
            Some(2),
            "first row's window must be closed at v2"
        );

        let second = rows.next().await.unwrap().expect("second row present");
        let second_start: i64 = second.get(0).unwrap();
        let second_end: Option<i64> = end_from_stored(second.get(1).unwrap());
        assert_eq!(second_start, 2);
        assert_eq!(second_end, None, "second row must still be open (HEAD)");

        assert!(
            rows.next().await.unwrap().is_none(),
            "exactly two rows total"
        );
    }

    /// One node and one edge from it, both under `artifact`, opening at
    /// `version`.
    fn node_and_edge_on(artifact: &ArtifactRef, version: i64) -> ChangeSet {
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(artifact).segment("thing").build();
        let mut node = node_at(version);
        node.core.id = id.clone();
        node.core.scope = scope.clone();
        let mut edge = edge_at("dep", version, None);
        edge.from = id;
        edge.to = NodeIdBuilder::new(artifact).segment("dep").build();
        edge.scope = scope.clone();
        ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes: vec![node],
            edges: vec![edge],
        }
    }

    /// Every `(branch, snapshot_start, snapshot_end)` row of `table`, in order.
    async fn branch_windows(
        storage: &SqliteStorage,
        table: &str,
    ) -> Vec<(String, i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT branch, snapshot_start, snapshot_end FROM {table}
                     ORDER BY branch, snapshot_start"
                ),
                (),
            )
            .await
            .expect("window query");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("window row") {
            windows.push((
                row.get(0).expect("branch"),
                row.get(1).expect("version_start"),
                end_from_stored(row.get(2).expect("version_end")),
            ));
        }
        windows
    }

    /// `count` nodes under `artifact`, each with one edge to the next, every
    /// node carrying `word` in its content, all opening at `version`.
    fn chain_on(artifact: &ArtifactRef, version: i64, count: usize, word: &str) -> ChangeSet {
        let scope = Scope::Artifact(artifact.clone());
        let id = |i: usize| {
            NodeIdBuilder::new(artifact)
                .segment(format!("n{i}"))
                .build()
        };
        let nodes = (0..count)
            .map(|i| {
                let mut node = node_at(version);
                node.core.id = id(i);
                node.core.scope = scope.clone();
                node.core.name = format!("n{i}").into();
                node.core.content = Some(format!("fn n{i}() {{ {word} }}"));
                node
            })
            .collect();
        let edges = (0..count)
            .map(|i| {
                let mut edge = edge_at("next", version, None);
                edge.from = id(i);
                edge.to = id((i + 1) % count);
                edge.scope = scope.clone();
                edge
            })
            .collect();
        ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        }
    }

    /// How many times the statement the connection's cache holds for `sql` has
    /// run. A statement prepared anew per row is not the cached one, and one
    /// evicted mid-batch restarts its count, so either reads short. SQLite
    /// counts each trigger program a run fires as a run too.
    async fn cached_runs(storage: &SqliteStorage, sql: &str) -> i32 {
        let conn = storage.conn.connection().await;
        let stmt = conn.prepare_cached(sql).expect("prepare cached");
        stmt.get_status(rusqlite::StatementStatus::Run)
    }

    #[tokio::test]
    async fn failed_fresh_edges_roll_back_nodes_counts_and_bulk_marker() {
        let storage = store().await;
        storage.conn.execute_batch("CREATE TEMP TRIGGER fail_bulk BEFORE INSERT ON edges
            WHEN EXISTS(SELECT 1 FROM corpus_head_counts WHERE scope_kind='' AND artifact_id='fresh')
             AND (SELECT count(*) FROM nodes)=500 BEGIN SELECT RAISE(ABORT,'bulk edge failure'); END;").await.unwrap();
        let err = storage
            .apply(chain_on(&artifact(), 1, 500, "first"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("bulk edge failure"), "{err}");
        // The independent recount rejects any extra key, including a stranded marker.
        storage.check_corpus_head_counts().await.unwrap();
        let head = storage.graph_head(None).await.unwrap();
        assert_eq!((head.node_count, head.edge_count), (0, 0));
        storage
            .apply(chain_on(&artifact(), 1, 2, "small"))
            .await
            .unwrap();
        storage.check_corpus_head_counts().await.unwrap();
    }

    #[tokio::test]
    async fn another_writer_cannot_see_or_use_the_bulk_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corpus.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage.ensure_schema().await.unwrap();
        let rival = rusqlite::Connection::open(&path).unwrap();
        rival.busy_timeout(std::time::Duration::ZERO).unwrap();
        let batch = chain_on(&artifact(), 1, 500, "first");
        let (scope_kind, artifact_id, branch) = scope_columns(&batch.scope);
        let scope = LayoutScope {
            layout: storage.layout(),
            scope_kind,
            artifact_id,
            branch,
        };
        {
            let mut conn = storage.conn.connection().await;
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap();
            crate::head_counts::write_fresh(&tx,&scope,&batch,|| {
                insert_fresh_nodes(&tx,scope_kind,artifact_id,branch,&batch.nodes)?;
                let marker="SELECT EXISTS(SELECT 1 FROM corpus_head_counts WHERE scope_kind='' AND artifact_id='fresh')";
                assert!(tx.query_row(marker,[],|r|r.get::<_,bool>(0))?);
                assert!(!rival.query_row(marker,[],|r|r.get::<_,bool>(0))?);
                let err=rival.execute_batch("BEGIN IMMEDIATE").unwrap_err();
                assert!(matches!(err,rusqlite::Error::SqliteFailure(ref code,_) if code.code == rusqlite::ErrorCode::DatabaseBusy),"{err}");
                insert_fresh_edges(&tx,storage.role,scope_kind,artifact_id,branch,&batch.edges)
            }).unwrap();
            tx.commit().unwrap();
        }
        rival
            .execute(
                "UPDATE nodes SET snapshot_end=2 WHERE rowid=(SELECT min(rowid) FROM nodes)",
                [],
            )
            .unwrap();
        storage.check_corpus_head_counts().await.unwrap();
        let head = storage.graph_head(None).await.unwrap();
        assert_eq!((head.node_count, head.edge_count), (499, 498));
    }

    #[tokio::test]
    async fn fresh_thousand_row_write_steps() {
        let storage = store().await;
        let mut previous = [0; 2];
        for version in [1, 2] {
            ingest_write(
                &storage,
                chain_on(&artifact(), version, 1000, "first"),
                HeldScopeWrite::Batched,
            )
            .await
            .unwrap();
            storage.check_corpus_head_counts().await.unwrap();
            let conn = storage.conn.connection().await;
            for (i, sql) in [&**FULL_FRESH_NODE_SQL, cached_edge_sql(storage.role, true)]
                .into_iter()
                .enumerate()
            {
                let steps = conn
                    .prepare_cached(sql)
                    .unwrap()
                    .get_status(rusqlite::StatementStatus::VmStep);
                let cost = steps - previous[i];
                eprintln!("version {version} table {i}: {cost}");
                previous[i] = steps;
                assert!(cost > 0);
                if version == 1 {
                    assert!(
                        cost < [245_000, 330_000][i],
                        "per-row HEAD maintenance returned: {cost}"
                    );
                }
            }
        }
    }

    // Measure the trigger programs independently with single-row writes.
    // Each insert maintains the snapshot time, scoped HEAD and total HEAD;
    // a node also maintains FTS. The first scope insert additionally enters
    // the total UPDATE trigger on the sentinel (its WHEN is false).
    const NODE_PROGRAMS: i32 = 4;
    const EDGE_PROGRAMS: i32 = 3;
    // The fresh bulk path enters the HEAD trigger but skips its body,
    // so the total trigger only runs once outside the chunk statements.
    const BULK_NODE_PROGRAMS: i32 = 3;
    const BULK_EDGE_PROGRAMS: i32 = 2;

    #[tokio::test]
    async fn a_single_insert_pins_the_trigger_work_per_row() {
        let storage = store().await;
        let main = artifact();
        storage.apply(chain_on(&main, 1, 2, "first")).await.unwrap();
        // Keep one real edge n0 -> n1, not a one-node ring (a forbidden self-loop).
        let mut second = chain_on(&main, 2, 2, "second");
        second.nodes.truncate(1);
        second.edges.truncate(1);
        storage.apply(second).await.unwrap();
        assert_eq!(
            cached_runs(&storage, NODE_UPSERT_SQL).await - 1,
            NODE_PROGRAMS
        );
        assert_eq!(
            cached_runs(&storage, cached_edge_sql(storage.role, false)).await - 1,
            EDGE_PROGRAMS
        );
    }

    /// Strip trigger subprograms from SQLite's run count to test that the
    /// cached statement itself ran once per chunk or per row, without eviction.
    #[tokio::test]
    async fn every_row_of_a_batch_runs_on_one_cached_statement() {
        let layout = crate::window::Layout::NullOpen;
        const ROWS: usize = 2 * FRESH_NODE_ROWS + 3;
        let rows = i32::try_from(ROWS).expect("small");
        let chunk = i32::try_from(FRESH_NODE_ROWS).expect("small");
        let storage = store().await;
        // Isolate per-row recompilation from the first temp-schema change
        // when a revision creates its incident copy plan.
        storage
            .conn
            .execute_batch(crate::edge_rows::CREATE_COPY_PLAN)
            .await
            .unwrap();
        let main = artifact();

        storage
            .apply(chain_on(&main, 1, ROWS, "first"))
            .await
            .expect("fresh scope at v1");
        assert_eq!(
            cached_runs(&storage, &FULL_FRESH_NODE_SQL).await - 2 * chunk * BULK_NODE_PROGRAMS,
            2,
            "two cached node chunks"
        );
        assert_eq!(
            cached_runs(&storage, NODE_UPSERT_SQL).await,
            0,
            "a fresh scope takes no row-by-row write"
        );
        assert_eq!(
            cached_runs(&storage, cached_edge_sql(storage.role, true)).await
                - 2 * chunk * BULK_EDGE_PROGRAMS,
            2,
            "two cached edge chunks"
        );
        assert_eq!(
            cached_runs(&storage, cached_edge_sql(storage.role, false)).await,
            0,
            "a fresh scope takes no row-by-row edge write"
        );

        let again = storage
            .apply(chain_on(&main, 2, ROWS, "second"))
            .await
            .expect("same scope at v2");
        assert_eq!(
            again.windows_closed,
            2 * ROWS as u64,
            "every v1 window closed"
        );
        assert_eq!(
            cached_runs(&storage, NODE_UPSERT_SQL).await - NODE_PROGRAMS * rows,
            rows
        );
        assert_eq!(
            cached_runs(&storage, cached_edge_sql(storage.role, false)).await
                - EDGE_PROGRAMS * rows,
            rows
        );
        assert_eq!(
            cached_runs(&storage, OPEN_NODE_WINDOW_SQL.get(layout)).await,
            rows,
            "only the scope holding rows reads each node's open window"
        );
        let conn = storage.conn.connection().await;
        for sql in [
            &*FULL_FRESH_NODE_SQL,
            cached_edge_sql(storage.role, true),
            NODE_UPSERT_SQL,
            cached_edge_sql(storage.role, false),
        ] {
            let stmt = conn.prepare_cached(sql).unwrap();
            assert_eq!(
                stmt.get_status(rusqlite::StatementStatus::RePrepare),
                0,
                "cached write recompiled: {sql:.50}"
            );
        }
    }

    /// Only the high-water component of a fixed-size card-shaped forward CAS
    /// must stay flat as node and edge history grows, not the whole write.
    #[tokio::test]
    async fn forward_card_cas_high_water_vm_cost_is_flat_with_history() {
        use crate::reads::HIGH_WATER_SQL;
        use rusqlite::StatementStatus::{FullscanStep, Run, VmStep};

        let mut baseline = None;
        for count in [16, 256, 4096] {
            let storage = store().await;
            for version in [1, 2] {
                storage
                    .apply(chain_on(&artifact(), version, count, "history"))
                    .await
                    .expect("seed open and closed node and edge history");
            }
            let mut card = node_at(3);
            card.core.id = NodeIdBuilder::new(&artifact()).segment("card").build();
            card.core.kind = "work.Card".into();
            card.core.name = "card".into();
            card.core.content = Some(
                r#"{"title":"A card","body":"Fixed payload","column":"ready","owner":"builder"}"#
                    .to_owned(),
            );
            let mut edge = edge_at("parent", 3, None);
            edge.from = card.core.id.clone();
            edge.to = NodeIdBuilder::new(&artifact()).segment("n0").build();
            let cs = ChangeSet {
                scope: card.core.scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![card.clone()],
                edges: vec![edge],
            };
            {
                let conn = storage.conn.connection().await;
                for sql in HIGH_WATER_SQL {
                    let stmt = conn.prepare_cached(sql).expect("cached high-water SQL");
                    for status in [Run, VmStep, FullscanStep] {
                        stmt.reset_status(status);
                        assert_eq!(stmt.get_status(status), 0);
                    }
                }
            }
            let report = storage
                .apply_cas_forward(
                    cs,
                    CasExpectation {
                        node_id: card.core.id.clone(),
                        expected_snapshot_start: card.version.snapshot_start,
                        intent: CasIntent::InitializeContent {
                            expected: InitializeContentExpected::Missing,
                            requires_open: BTreeSet::new(),
                        },
                    },
                )
                .await
                .expect("card-shaped forward CAS lands");
            let mut vm_steps = 0;
            for sql in HIGH_WATER_SQL {
                assert_eq!(
                    cached_runs(&storage, sql).await,
                    1,
                    "history={count}: actual forward write must run each cached aggregate"
                );
                let conn = storage.conn.connection().await;
                let stmt = conn.prepare_cached(sql).expect("same cached aggregate");
                let steps = stmt.get_status(VmStep);
                assert!(steps > 0, "history={count}: aggregate must execute");
                vm_steps += steps;
                assert_eq!(stmt.get_status(FullscanStep), 0, "history={count}");
            }
            assert_eq!(
                vm_steps,
                *baseline.get_or_insert(vm_steps),
                "history={count}"
            );
            assert_eq!((report.nodes_written, report.edges_written), (1, 1));
            assert_eq!(
                storage
                    .get_node(&card.core.scope, &card.core.id)
                    .await
                    .expect("persisted card"),
                card
            );
            let mut rows = storage
                .conn
                .query(
                    "SELECT to_id, snapshot_start, snapshot_end FROM edges WHERE from_id = ?1",
                    [card.core.id.as_str()],
                )
                .await
                .expect("persisted card edge");
            let row = rows.next().await.unwrap().expect("edge written");
            assert_eq!(
                row.get::<String>(0).unwrap(),
                NodeIdBuilder::new(&artifact())
                    .segment("n0")
                    .build()
                    .as_str()
            );
            assert_eq!(row.get::<i64>(1).unwrap(), 3);
            assert_eq!(end_from_stored(row.get(2).unwrap()), None);
            assert!(rows.next().await.unwrap().is_none());
        }
    }

    /// The ingest checkpoint's write body, in one `IMMEDIATE` transaction,
    /// with the caller choosing how a scope holding rows is written.
    async fn ingest_write(
        storage: &SqliteStorage,
        cs: ChangeSet,
        held: HeldScopeWrite,
    ) -> Result<ApplyReport, SqliteError> {
        let layout = storage.layout();
        let role = storage.role;
        storage
            .conn
            .with_conn(move |conn| {
                let batch_version = prevalidate_apply_batch(&cs)?;
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let report = write_prevalidated_batch(&tx, role, layout, &cs, batch_version, held)?;
                tx.commit()?;
                Ok(report)
            })
            .await
    }

    /// A re-ingest of a scope holding rows reads every chunk's windows in one
    /// statement per read and writes the chunk in one statement, on the same
    /// cached texts as a fresh scope's write. Two full chunks and a tail: the
    /// full-chunk texts are the widest binds of the write, so this also
    /// proves they fit SQLite's bound-parameter limit. A plain `apply`, the
    /// route the board writes through, still writes row by row.
    #[tokio::test]
    async fn a_restate_on_a_scope_holding_rows_runs_the_many_row_write() {
        let layout = crate::window::Layout::NullOpen;
        const ROWS: usize = 2 * FRESH_NODE_ROWS + 9;
        let rows = i32::try_from(ROWS).expect("small");
        let chunk = i32::try_from(FRESH_NODE_ROWS).expect("small");
        let storage = store().await;
        let main = artifact();
        storage
            .apply(chain_on(&main, 1, ROWS, "first"))
            .await
            .expect("fresh scope at v1");
        let node_writes = cached_runs(&storage, &FULL_FRESH_NODE_SQL).await;
        let edge_writes = cached_runs(&storage, cached_edge_sql(storage.role, true)).await;

        let report = ingest_write(
            &storage,
            chain_on(&main, 2, ROWS, "second"),
            HeldScopeWrite::Batched,
        )
        .await
        .expect("restate at v2");
        assert_eq!(
            report.windows_closed,
            2 * ROWS as u64,
            "every v1 window closed"
        );
        assert_eq!(
            cached_runs(&storage, &FULL_FRESH_NODE_SQL).await
                - node_writes
                - 2 * chunk * NODE_PROGRAMS,
            2,
            "two cached node chunks"
        );
        assert_eq!(
            cached_runs(&storage, cached_edge_sql(storage.role, true)).await
                - edge_writes
                - 2 * chunk * EDGE_PROGRAMS,
            2,
            "two cached edge chunks"
        );
        for sql in [
            &*FULL_OPEN_NODE_WINDOWS_SQL[layout.index()],
            &*FULL_CLOSED_NODE_OVERLAPS_SQL[layout.index()],
            &*FULL_OPEN_EDGE_WINDOWS_SQL[layout.index()],
            &*FULL_CLOSED_EDGE_OVERLAPS_SQL[layout.index()],
        ] {
            assert_eq!(
                cached_runs(&storage, sql).await,
                2,
                "one read per full chunk"
            );
        }
        for sql in [
            NODE_UPSERT_SQL,
            OPEN_NODE_WINDOW_SQL.get(layout),
            CLOSED_WINDOW_OVERLAP_SQL.get(layout),
            cached_edge_sql(storage.role, false),
        ] {
            assert_eq!(
                cached_runs(&storage, sql).await,
                0,
                "no row read or written alone"
            );
        }

        storage
            .apply(chain_on(&main, 3, ROWS, "third"))
            .await
            .expect("plain apply at v3");
        assert_eq!(
            cached_runs(&storage, NODE_UPSERT_SQL).await - NODE_PROGRAMS * rows,
            rows
        );
        assert_eq!(
            cached_runs(&storage, cached_edge_sql(storage.role, false)).await
                - EDGE_PROGRAMS * rows,
            rows
        );
    }

    /// Writes `cs` as the ingest checkpoint does, `held` choosing how a scope
    /// holding rows is written, and renders the whole outcome or the error.
    async fn write_held(
        storage: &SqliteStorage,
        cs: ChangeSet,
        held: HeldScopeWrite,
    ) -> Result<String, String> {
        let layout = storage.layout();
        let role = storage.role;
        storage
            .conn
            .with_conn(move |conn| {
                let batch_version = prevalidate_apply_batch(&cs)?;
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let (scope_kind, artifact_id, branch) = scope_columns(&cs.scope);
                let outcome = write_batch_with(
                    &tx,
                    role,
                    layout,
                    &cs,
                    scope_kind,
                    artifact_id,
                    branch,
                    batch_version,
                    true,
                    held,
                )?;
                tx.commit()?;
                Ok(format!("{outcome:?}"))
            })
            .await
            .map_err(|error| format!("{error:?}"))
    }

    /// Seeds two stores alike (`seed` by `apply`, `raw` by the raw seed),
    /// writes `batch` into one row by row and into the other batched, and
    /// asserts both give the same outcome or error and store the same rows:
    /// every node and edge column and rowid, the keyword index, the receipt
    /// generations and the snapshot rows. Snapshot rows are compared as a set
    /// without their time: the batched write runs a chunk's closes before its
    /// upserts, so a snapshot row can be inserted by another statement first.
    async fn the_two_writes_agree(
        seed: &[ChangeSet],
        raw: &[ChangeSet],
        batch: &ChangeSet,
    ) -> Result<String, String> {
        let mut seen = Vec::new();
        for held in [HeldScopeWrite::RowByRow, HeldScopeWrite::Batched] {
            let storage = store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("receipt triggers");
            for cs in seed {
                storage.apply(cs.clone()).await.expect("seed");
            }
            for cs in raw {
                storage.seed_raw(cs.clone()).await.expect("raw seed");
            }
            let result = write_held(&storage, batch.clone(), held).await;
            let mut words = Vec::new();
            for word in ["first", "later", "second", "fn", "n7", "n506"] {
                words.push(keyword_hits(&storage, word).await);
            }
            storage
                .conn
                .execute(
                    "INSERT INTO nodes_fts(nodes_fts, rank) VALUES ('integrity-check', 1)",
                    (),
                )
                .await
                .expect("the index matches the rows it covers");
            seen.push((
                result,
                stored_node_rows(&storage).await,
                stored_edge_rows(&storage).await,
                words,
            ));
        }
        let batched = seen.pop().expect("batched");
        let row_by_row = seen.pop().expect("row by row");
        assert_eq!(batched, row_by_row);
        batched.0
    }

    /// The node and edge of chain row `i` of [`chain_on`], with their
    /// window set to `window`.
    fn chain_row(cs: &ChangeSet, i: usize, window: SnapshotWindow) -> (Node, Edge) {
        let mut node = cs.nodes[i].clone();
        node.version = window;
        let mut edge = cs.edges[i].clone();
        edge.version = window;
        (node, edge)
    }

    /// A re-ingest restating a scope holding rows stores exactly what the
    /// row-by-row write stores, in one batch holding every case the write
    /// decides: a forward close, a forward row that arrives closed, a
    /// same-start re-open, a same-start row with an end, a new identity, an
    /// identity whose only history is closed, and an eviction that retires
    /// some located rows and re-adds others. Large enough for a full chunk
    /// and a tail.
    #[tokio::test]
    async fn the_batched_restate_stores_exactly_what_the_row_write_stores() {
        const ROWS: usize = FRESH_NODE_ROWS + 40;
        let main = artifact();
        let open = |at: i64| SnapshotWindow::open(Snapshot::new(at));
        let closed = |at: i64, end: i64| open(at).close(Snapshot::new(end)).expect("window");
        let located = located_node(1, REGION_A).core.locator;

        let mut first = chain_on(&main, 1, ROWS, "first");
        for node in &mut first.nodes[..20] {
            node.core.locator.clone_from(&located);
        }
        // Rows open at 5 for the same-start cases, and a closed history.
        let later = chain_on(&main, 5, ROWS, "later");
        let mut same = ChangeSet {
            nodes: Vec::new(),
            edges: Vec::new(),
            ..later.clone()
        };
        for i in ROWS - 20..ROWS {
            let (mut node, mut edge) = chain_row(&later, i, open(5));
            node.core.id = NodeIdBuilder::new(&main).segment(format!("s{i}")).build();
            edge.from = node.core.id.clone();
            same.nodes.push(node);
            same.edges.push(edge);
        }
        let history = ChangeSet {
            nodes: vec![{
                let mut node = node_at(1);
                node.core.id = NodeIdBuilder::new(&main).segment("history").build();
                node.version = closed(1, 3);
                node
            }],
            edges: Vec::new(),
            ..later.clone()
        };

        let mut batch = ChangeSet {
            nodes: Vec::new(),
            edges: Vec::new(),
            evict_file_paths: vec!["src/lib.rs".into()],
            ..later.clone()
        };
        for i in (0..10).chain(20..ROWS - 20) {
            let window = if i % 50 == 0 { closed(5, 6) } else { open(5) };
            let (mut node, edge) = chain_row(&later, i, window);
            if i < 10 {
                node.core.locator.clone_from(&located);
            }
            batch.nodes.push(node);
            batch.edges.push(edge);
        }
        for (i, (node, edge)) in same.nodes.iter().zip(&same.edges).enumerate() {
            let window = if i % 2 == 0 { open(5) } else { closed(5, 7) };
            let mut node = node.clone();
            node.version = window;
            node.core.content = Some(format!("fn second{i}() {{ second }}"));
            let mut edge = edge.clone();
            edge.version = window;
            batch.nodes.push(node);
            batch.edges.push(edge);
        }
        for i in 0..10 {
            let mut node = node_at(5);
            node.core.id = NodeIdBuilder::new(&main).segment(format!("new{i}")).build();
            node.core.content = Some(format!("fn new{i}() {{ second }}"));
            let mut edge = edge_at("next", 5, None);
            edge.from = node.core.id.clone();
            batch.nodes.push(node);
            batch.edges.push(edge);
        }
        let mut readded = history.nodes[0].clone();
        readded.version = open(4);
        batch.nodes.push(readded);

        let outcome = the_two_writes_agree(&[first, same], &[history], &batch)
            .await
            .expect("the restate lands");
        assert!(outcome.contains("windows_closed: "), "{outcome}");
    }

    /// A refused restate fails the same way on both writes: the same error,
    /// for the same row, the first failing row by batch order, in the first
    /// chunk and in the tail.
    #[tokio::test]
    async fn the_batched_restate_refuses_what_the_row_write_refuses() {
        const ROWS: usize = FRESH_NODE_ROWS + 40;
        let main = artifact();
        let open = |at: i64| SnapshotWindow::open(Snapshot::new(at));
        let closed = |at: i64, end: i64| open(at).close(Snapshot::new(end)).expect("window");
        let id = |segment: &str| NodeIdBuilder::new(&main).segment(segment).build();
        let lone = |segment: &str, window: SnapshotWindow| {
            let mut node = node_at(1);
            node.core.id = id(segment);
            node.version = window;
            node
        };
        let scope_of = |nodes: Vec<Node>| ChangeSet {
            scope: Scope::Artifact(main.clone()),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        };
        let working = Snapshot::working(1, 1).expect("working").value();
        let committed = Snapshot::committed(2).expect("committed").value();
        let seed = vec![
            chain_on(&main, 1, ROWS, "first"),
            scope_of(vec![lone("ahead", open(7))]),
        ];
        let raw = vec![
            scope_of(vec![lone("history", closed(1, 3))]),
            scope_of(vec![lone("history", closed(3, 5))]),
            scope_of(vec![lone("working", open(working))]),
        ];
        let restated = chain_on(&main, 5, ROWS, "second");

        // Each case: the row put at `at` in the restate, and what the error
        // must name.
        let cases: [(&str, Node, usize, &str); 5] = [
            ("backward", lone("ahead", open(6)), 3, "Snapshot"),
            (
                "earliest closed overlap",
                lone("history", open(2)),
                3,
                "overlaps the closed window [1,3)",
            ),
            ("in the tail", lone("history", open(2)), ROWS - 2, "[1,3)"),
            (
                "working open row",
                lone("working", open(committed)),
                3,
                "WorkingBandClobber",
            ),
            ("first of two", lone("ahead", open(6)), 2, "Snapshot"),
        ];
        for (case, row, at, names) in cases {
            let mut batch = restated.clone();
            batch.nodes.insert(at, row);
            if case == "first of two" {
                batch.nodes.insert(at + 1, lone("history", open(2)));
            }
            let error = the_two_writes_agree(&seed, &raw, &batch)
                .await
                .expect_err(case);
            assert!(error.contains(names), "{case}: {error}");
        }

        // Edges fail alike too: one written backward of its open row, and
        // one inside the closed window its identity's later row closed.
        let mut far = edge_at("far", 9, None);
        far.from = id("ahead");
        let mut ahead = restated.clone();
        ahead.nodes.clear();
        let mut moved = restated.edges[3].clone();
        moved.version = open(9);
        ahead.edges = vec![far.clone(), moved.clone()];
        for (case, mut edge, names) in [
            ("edge backward", far, "Snapshot"),
            (
                "edge inside a closed window",
                moved,
                "overlaps the closed window [1,9)",
            ),
        ] {
            edge.version = open(4);
            let mut batch = restated.clone();
            batch.edges.insert(3, edge);
            if case == "edge inside a closed window" {
                batch.edges.remove(4);
            }
            let error = the_two_writes_agree(&[seed[0].clone(), ahead.clone()], &[], &batch)
                .await
                .expect_err(case);
            assert!(error.contains(names), "{case}: {error}");
        }
    }

    /// Every chunk read searches the table by its primary key, one identity
    /// at a time, never a scan of the scope. Checked without statistics and
    /// with them, since either is how a store plans.
    #[tokio::test]
    async fn every_chunk_read_searches_by_identity() {
        let layout = crate::window::Layout::NullOpen;
        let storage = store().await;
        storage
            .apply(chain_on(&artifact(), 1, 40, "plan"))
            .await
            .expect("rows to plan over");
        for analysed in [false, true] {
            if analysed {
                storage
                    .conn
                    .execute_batch("ANALYZE")
                    .await
                    .expect("analyse");
            }
            for (sql, width, table, key) in [
                (open_node_windows_sql(layout, 3), 1, "n", "node_id=?"),
                (closed_node_overlaps_sql(layout, 3), 3, "n", "node_id=?"),
                (open_edge_windows_sql(layout, 3), 4, "e", "from_id=?"),
                (closed_edge_overlaps_sql(layout, 3), 6, "e", "from_id=?"),
            ] {
                let plan = plan_of(&storage, &sql, 3 + 3 * width).await;
                assert!(
                    plan.iter()
                        .any(|line| line.starts_with(&format!("SEARCH {table} USING"))
                            && line.contains(key)),
                    "analysed={analysed}: {plan:?}"
                );
                assert!(
                    !plan
                        .iter()
                        .any(|line| line.starts_with(&format!("SCAN {table}"))),
                    "analysed={analysed}: {plan:?}"
                );
            }
        }
    }

    /// Every line of SQLite's plan for `sql`.
    async fn plan_of(storage: &SqliteStorage, sql: &str, params: usize) -> Vec<String> {
        let values: Vec<String> = (0..params).map(|i| format!("p{i}")).collect();
        let mut rows = storage
            .conn
            .query(
                &format!("EXPLAIN QUERY PLAN {sql}"),
                rusqlite::params_from_iter(values.iter()),
            )
            .await
            .expect("plan");
        let mut lines = Vec::new();
        while let Some(row) = rows.next().await.expect("plan row") {
            lines.push(row.get::<String>(3).expect("detail"));
        }
        lines
    }

    /// An eviction drains every evicted path, so each arm of the drain must
    /// ride an index that narrows past the scope: an arm that walks the whole
    /// scope costs every row the scope has ever held, once per path. Checked
    /// without statistics and with them, since either is how a store plans.
    #[tokio::test]
    async fn every_arm_of_the_eviction_drain_narrows_past_the_scope() {
        let layout = crate::window::Layout::NullOpen;
        let storage = store().await;
        storage
            .apply(chain_on(&artifact(), 1, 40, "drain"))
            .await
            .expect("rows to plan over");
        let (locator_sql, union_sql) = evict_drain_sql(layout);
        for analysed in [false, true] {
            if analysed {
                storage
                    .conn
                    .execute_batch("ANALYZE")
                    .await
                    .expect("analyse");
            }
            for (sql, params) in [(&locator_sql, 4), (&union_sql, 10)] {
                let plan = plan_of(&storage, sql, params).await;
                let reads: Vec<&String> =
                    plan.iter().filter(|line| line.contains("nodes")).collect();
                assert!(!reads.is_empty(), "{plan:?}");
                for line in reads {
                    assert!(
                        line.starts_with("SEARCH nodes USING")
                            && !line.ends_with("(scope_kind=? AND artifact_id=? AND branch=?)"),
                        "analysed={analysed}: an arm walks the whole scope: {line}\n{plan:?}"
                    );
                }
            }
        }
    }

    /// The node rows whose content holds `word`, by the keyword index.
    async fn keyword_hits(storage: &SqliteStorage, word: &str) -> Vec<(String, String, i64)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT n.branch, n.node_id, n.snapshot_start FROM nodes_fts
                 JOIN nodes n ON n.rowid = nodes_fts.rowid
                 WHERE nodes_fts MATCH ?1 ORDER BY n.branch, n.node_id, n.snapshot_start",
                [word],
            )
            .await
            .expect("keyword query");
        let mut hits = Vec::new();
        while let Some(row) = rows.next().await.expect("hit row") {
            hits.push((
                row.get(0).expect("branch"),
                row.get(1).expect("node_id"),
                row.get(2).expect("version_start"),
            ));
        }
        hits
    }

    /// Every stored node row, every column but its uuid, in the order the rows
    /// were written. A uuid is random per row, so two stores never share one.
    async fn stored_node_rows(storage: &SqliteStorage) -> Vec<Vec<rusqlite::types::Value>> {
        let mut names = storage
            .conn
            .query(
                "SELECT group_concat(name, ', ') FROM pragma_table_info('nodes') \
                 WHERE name <> 'uuid'",
                (),
            )
            .await
            .expect("column names");
        let columns: String = names
            .next()
            .await
            .expect("names row")
            .expect("one row")
            .get(0)
            .expect("names");
        let mut rows = storage
            .conn
            .query(
                &format!("SELECT rowid, {columns} FROM nodes ORDER BY rowid"),
                (),
            )
            .await
            .expect("node rows");
        let columns = rows.column_count();
        let mut stored = Vec::new();
        while let Some(row) = rows.next().await.expect("node row") {
            stored.push(
                (0..columns)
                    .map(|i| row.get::<rusqlite::types::Value>(i).expect("column"))
                    .collect(),
            );
        }
        stored
    }

    /// A fresh scope's nodes, written many to a statement, are stored exactly
    /// as the row-by-row write stores them: same rows, same columns, same
    /// rowids, and the same keyword index. Large enough for full chunks and a
    /// tail, and varied in every column the row carries.
    #[tokio::test]
    async fn the_chunked_fresh_write_stores_exactly_what_the_row_write_stores() {
        use hylla_model::{Enrichment, EnrichmentStatus, ExternalCall, SplitLabel};
        const ROWS: usize = FRESH_NODE_ROWS + 7;
        let mut cs = chain_on(&artifact(), 1, ROWS, "alpha");
        for (i, node) in cs.nodes.iter_mut().enumerate() {
            if i % 3 == 0 {
                node.core.locator = located_node(1, REGION_A).core.locator;
                node.core.veracity = Some(0.5);
                node.core.structural_only = true;
            }
            if i % 5 == 0 {
                node.core.external_calls = vec![ExternalCall {
                    name: format!("ext{i}"),
                    detail: String::new(),
                    path: "std/lib.rs".into(),
                    line: 1,
                    character: 2,
                }];
                node.core.split_label = Some(SplitLabel {
                    label: "plain-text".into(),
                    splitter_version: 1,
                    size_chars: 40,
                });
                node.core.content = None;
            }
            if i % 7 == 0 {
                node.enrichment = Some(Enrichment {
                    algo_provenance: "summarize@0.1.0".into(),
                    algo_version: "v1".into(),
                    review_due: i % 2 == 0,
                    last_reviewed_at: None,
                    review_pass: 2,
                    status: EnrichmentStatus::Enriched,
                    summary: format!("summary {i}"),
                });
            }
        }

        let chunked = store().await;
        chunked.apply(cs.clone()).await.expect("chunked write");
        // The test-only raw seed always probes, so it writes row by row.
        let row_by_row = store().await;
        row_by_row.seed_raw(cs).await.expect("row-by-row write");

        let stored = stored_node_rows(&chunked).await;
        assert_eq!(stored.len(), ROWS);
        assert_eq!(stored, stored_node_rows(&row_by_row).await);
        for word in ["alpha", "fn", "n7", "n506"] {
            assert_eq!(
                keyword_hits(&chunked, word).await,
                keyword_hits(&row_by_row, word).await,
                "{word}"
            );
        }
        assert_eq!(
            keyword_hits(&chunked, "alpha").await.len(),
            ROWS - ROWS / 5 - 1
        );
        chunked
            .conn
            .execute(
                "INSERT INTO nodes_fts(nodes_fts, rank) VALUES ('integrity-check', 1)",
                (),
            )
            .await
            .expect("the index matches the rows it covers");
    }

    /// Every stored edge row, every column but its uuid, in the order the rows
    /// were written, then each scope's receipt-projection generation, which a
    /// row trigger bumps once per `receipt_of` edge, then every snapshot row
    /// but its time and uuid, which the snapshot-time trigger writes.
    async fn stored_edge_rows(storage: &SqliteStorage) -> Vec<Vec<rusqlite::types::Value>> {
        let mut names = storage
            .conn
            .query(
                "SELECT group_concat(CASE name WHEN 'from_row' THEN \
                    '(SELECT rowid FROM nodes WHERE uuid = edges.from_row)' \
                  WHEN 'to_row' THEN '(SELECT rowid FROM nodes WHERE uuid = edges.to_row)' \
                  ELSE name END, ', ') FROM pragma_table_info('edges') WHERE name <> 'uuid'",
                (),
            )
            .await
            .expect("column names");
        let columns: String = names
            .next()
            .await
            .expect("names row")
            .expect("one row")
            .get(0)
            .expect("names");
        // The two fixture stores use the same node insertion order, not the same UUIDs.
        // Resolve a present reference before comparing it; a dangling UUID must not look absent.
        let mut broken = storage.conn.query(
            "SELECT 1 FROM edges e WHERE (e.from_row IS NOT NULL AND NOT EXISTS \
             (SELECT 1 FROM nodes WHERE uuid = e.from_row)) OR (e.to_row IS NOT NULL AND NOT EXISTS \
             (SELECT 1 FROM nodes WHERE uuid = e.to_row)) LIMIT 1", (),
        ).await.expect("validate endpoint references");
        assert!(
            broken.next().await.expect("endpoint check").is_none(),
            "dangling endpoint UUID"
        );
        let mut stored = Vec::new();
        for read in [
            format!("SELECT rowid, {columns} FROM edges ORDER BY rowid"),
            "SELECT scope_kind, artifact_id, branch, generation \
             FROM work_receipt_projection_state ORDER BY scope_kind, artifact_id, branch"
                .to_owned(),
            "SELECT scope_kind, artifact_id, branch, snapshot, backfilled \
             FROM snapshots ORDER BY scope_kind, artifact_id, branch, snapshot"
                .to_owned(),
        ] {
            let mut rows = storage.conn.query(&read, ()).await.expect("edge rows");
            let width = rows.column_count();
            while let Some(row) = rows.next().await.expect("edge row") {
                stored.push(
                    (0..width)
                        .map(|i| row.get::<rusqlite::types::Value>(i).expect("column"))
                        .collect(),
                );
            }
        }
        stored
    }

    /// A fresh scope's edges, written many to a statement, are stored exactly
    /// as the row-by-row write stores them: same rows, same columns, same
    /// rowids, and the same trigger effects. Large enough for two full chunks
    /// and a tail, and varied in every column the row carries.
    #[tokio::test]
    async fn the_chunked_fresh_edge_write_stores_exactly_what_the_row_write_stores() {
        use hylla_model::ContainsSpan;
        const ROWS: usize = 2 * FRESH_EDGE_ROWS + 9;
        let mut cs = chain_on(&artifact(), 1, ROWS, "alpha");
        for (i, edge) in cs.edges.iter_mut().enumerate() {
            match i % 4 {
                0 => {
                    edge.edge_family = EdgeFamily::Contains;
                    edge.relation_kind = None;
                    edge.span = Some(ContainsSpan {
                        ordinal: u32::try_from(i).expect("small"),
                        start: (i * 10) as u64,
                        end: (i * 10 + 7) as u64,
                    });
                }
                1 => {
                    edge.edge_family = EdgeFamily::DefinesValueOf;
                    edge.relation_kind = None;
                }
                2 => edge.relation_kind = Some("receipt_of".into()),
                _ => edge.relation_kind = Some("calls".into()),
            }
            if i % 3 == 0 {
                edge.veracity = Some(0.25);
                edge.confidence = 0.5;
                edge.confidence_tier = ConfidenceTier::Inferred;
                edge.algo_provenance = "lsp@0.2.0".into();
            }
            if i % 5 == 0 {
                edge.version = SnapshotWindow::open(Snapshot::new(1))
                    .close(Snapshot::new(3))
                    .expect("close edge window");
            }
        }

        // The receipt schema installs the edge row triggers whose effect is
        // compared below.
        let chunked = store().await;
        chunked
            .ensure_work_receipt_schema()
            .await
            .expect("receipt triggers");
        chunked.apply(cs.clone()).await.expect("chunked write");
        assert_eq!(
            cached_runs(&chunked, cached_edge_sql(chunked.role, false)).await,
            0,
            "the chunked store wrote no edge row by row"
        );
        // The test-only raw seed always probes, so it writes row by row.
        let row_by_row = store().await;
        row_by_row
            .ensure_work_receipt_schema()
            .await
            .expect("receipt triggers");
        row_by_row.seed_raw(cs).await.expect("row-by-row write");

        let stored = stored_edge_rows(&chunked).await;
        // Every edge row, then at least the batch scope's receipt generation.
        assert!(stored.len() > ROWS, "{}", stored.len());
        assert_eq!(stored, stored_edge_rows(&row_by_row).await);

        // Both stores bind one row builder, so the comparison above cannot see
        // two of its columns swapped. Known edges, read back as literals, can.
        use rusqlite::types::Value::{Integer, Null, Real, Text};
        let text = |s: &str| Text(s.to_owned());
        let id = |i: usize| text(&format!("github.com/me/foo@main/n{i}"));
        let scope = || [text("artifact"), text("github.com/me/foo"), text("main")];
        let row = |rowid: i64, cells: [rusqlite::types::Value; 13], endpoints: [i64; 2]| {
            let mut row = vec![Integer(rowid)];
            row.extend(scope());
            row.extend(cells);
            row.extend(endpoints.map(Integer));
            row
        };
        // A span, a weight and a closed window, with every span value distinct.
        let spanned = [
            id(60),
            id(61),
            text("contains"),
            text(""),
            text("lsp@0.2.0"),
            Real(0.5),
            text("INFERRED"),
            Real(0.25),
            Integer(1),
            Integer(3),
            Integer(60),
            Integer(600),
            Integer(607),
        ];
        assert_eq!(stored[60], row(61, spanned, [61, 62]));
        // A relation kind, a weight and a closed window.
        let related = [
            id(15),
            id(16),
            text("depends_on"),
            text("calls"),
            text("lsp@0.2.0"),
            Real(0.5),
            text("INFERRED"),
            Real(0.25),
            Integer(1),
            Integer(3),
            Null,
            Null,
            Null,
        ];
        assert_eq!(stored[15], row(16, related, [16, 17]));
        // No relation kind, no weight, an open window.
        let bare = [
            id(1),
            id(2),
            text("defines_value_of"),
            text(""),
            text("tree-sitter@0.1.0"),
            Real(f64::from(0.9_f32)),
            text("EXTRACTED"),
            Null,
            Integer(1),
            Null,
            Null,
            Null,
            Null,
        ];
        assert_eq!(stored[1], row(2, bare, [2, 3]));
    }

    /// The per-row probes are skipped only for a scope holding no row. A
    /// branch with rows must still have its prior node AND edge windows
    /// closed, and a fresh branch beside it writes without touching it.
    #[tokio::test]
    async fn a_branch_holding_rows_is_probed_and_a_fresh_branch_beside_it_is_not() {
        let storage = store().await;
        let main = artifact();
        let feature = ArtifactRef::new("github.com/me/foo", "feature").unwrap();

        storage
            .apply(node_and_edge_on(&main, 1))
            .await
            .expect("main at v1");
        let fresh = storage
            .apply(node_and_edge_on(&feature, 1))
            .await
            .expect("feature at v1, a branch holding no row");
        assert_eq!(fresh.windows_closed, 0);

        let again = storage
            .apply(node_and_edge_on(&main, 2))
            .await
            .expect("main at v2");
        assert_eq!(
            again.windows_closed, 2,
            "the node and edge windows main opened at v1 both close"
        );
        let expected = vec![
            ("feature".to_owned(), 1, None),
            ("main".to_owned(), 1, Some(2)),
            ("main".to_owned(), 2, None),
        ];
        assert_eq!(branch_windows(&storage, "nodes").await, expected);
        assert_eq!(branch_windows(&storage, "edges").await, expected);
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

    /// The single identity every window test in this block writes, closed at
    /// `end` (`None` = HEAD).
    fn node_window(snapshot_start: i64, snapshot_end: Option<i64>) -> Node {
        let mut node = node_at(snapshot_start);
        if let Some(end) = snapshot_end {
            node.version = SnapshotWindow::open(Snapshot::new(snapshot_start))
                .close(Snapshot::new(end))
                .expect("close forward");
        }
        node
    }

    /// Every stored `(snapshot_start, snapshot_end)` node window for the shared
    /// test identity, in start order.
    async fn node_windows(storage: &SqliteStorage) -> Vec<(i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM nodes
                 WHERE node_id = ?1 ORDER BY snapshot_start",
                [NodeIdBuilder::new(&artifact())
                    .segment("thing")
                    .build()
                    .as_str()],
            )
            .await
            .expect("node window query");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("node window row") {
            windows.push((
                row.get(0).expect("version_start"),
                end_from_stored(row.get(1).expect("version_end")),
            ));
        }
        windows
    }

    /// THE ORACLE: a committed apply landing INSIDE an identity's already-closed
    /// window is refused. `close_open_node_window` reads only open rows, so the
    /// closed `[1,5)` is invisible to it and only this refusal stops the
    /// unconditional insert committing `[(1,Some(5)), (3,None)]` — an overlap
    /// reachable from production through the public `apply` route.
    #[tokio::test]
    async fn apply_overlapping_a_closed_window_is_refused_and_commits_nothing() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![node_window(1, Some(5))]))
            .await
            .expect("seed the closed window [1,5)");

        let outcome = storage.apply(changeset_with(vec![node_at(3)])).await;
        // Read the committed state BEFORE unwrapping, so a route that accepts
        // the overlap is observed by the WINDOW assertion rather than only by an
        // `expect_err` panic that never reaches it.
        let windows = node_windows(&storage).await;
        assert_eq!(
            windows,
            vec![(1, Some(5))],
            "the overlapping apply committed a second window"
        );

        let err = outcome.expect_err("an apply inside a closed window must be refused");
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();
        assert!(
            matches!(&err, SqliteError::CasDrift { id: got, cause: CasDriftCause::WindowOverlap, detail }
                if *got == id
                    && detail.contains("[3,HEAD)")
                    && detail.contains("[1,5)")),
            "typed refusal naming the identity and BOTH windows, got {err:?}"
        );
    }

    /// The over-refusal guard: an apply strictly AFTER a closed window, an apply
    /// ABUTTING it at exactly its end (touching is not overlapping), and the
    /// ordinary close-then-open re-stamp all still succeed. Without this the
    /// overlap refusal above is satisfiable by a blanket refusal that breaks
    /// ordinary ingest.
    #[tokio::test]
    async fn forward_applies_around_a_closed_window_still_succeed() {
        let after = store().await;
        after
            .apply(changeset_with(vec![node_window(1, Some(5))]))
            .await
            .expect("seed [1,5)");
        after
            .apply(changeset_with(vec![node_at(7)]))
            .await
            .expect("an apply strictly after a closed window succeeds");
        assert_eq!(node_windows(&after).await, vec![(1, Some(5)), (7, None)]);

        let abutting = store().await;
        abutting
            .apply(changeset_with(vec![node_window(1, Some(5))]))
            .await
            .expect("seed [1,5)");
        abutting
            .apply(changeset_with(vec![node_at(5)]))
            .await
            .expect("an apply abutting a closed window's end succeeds");
        assert_eq!(node_windows(&abutting).await, vec![(1, Some(5)), (5, None)]);

        let restamp = store().await;
        restamp
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("open [1,HEAD)");
        restamp
            .apply(changeset_with(vec![node_at(3)]))
            .await
            .expect("the ordinary close-then-open re-stamp succeeds");
        assert_eq!(node_windows(&restamp).await, vec![(1, Some(3)), (3, None)]);
    }

    /// An edge-only `ChangeSet` under this artifact's scope.
    fn edge_changeset(edges: Vec<Edge>) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges,
        }
    }

    /// Every stored `(snapshot_start, snapshot_end)` edge window for the shared
    /// `edge_at("dep", ..)` identity, in start order.
    async fn edge_windows(storage: &SqliteStorage) -> Vec<(i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM edges
                 WHERE from_id = ?1 AND to_id = ?2 ORDER BY snapshot_start",
                (
                    located_id().as_str(),
                    NodeIdBuilder::new(&artifact())
                        .segment("dep")
                        .build()
                        .as_str(),
                ),
            )
            .await
            .expect("edge window query");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("edge window row") {
            windows.push((
                row.get(0).expect("version_start"),
                end_from_stored(row.get(1).expect("version_end")),
            ));
        }
        windows
    }

    /// THE EDGE ORACLE, on the same terms as the node one: a committed apply
    /// landing INSIDE an edge identity's already-closed window is refused.
    /// `close_open_edge_window` reads only open rows, so the closed `[1,5)` is
    /// invisible to it and only this refusal stops the unconditional insert
    /// committing `[(1,Some(5)), (3,None)]`. An EDGE is closed and a new one
    /// opened whenever a dependency changes, so edge windows carry the same
    /// non-overlap duty as node windows.
    #[tokio::test]
    async fn apply_overlapping_a_closed_edge_window_is_refused_and_commits_nothing() {
        let storage = store().await;
        storage
            .apply(edge_changeset(vec![edge_at("dep", 1, Some(5))]))
            .await
            .expect("seed the closed edge window [1,5)");

        let outcome = storage
            .apply(edge_changeset(vec![edge_at("dep", 3, None)]))
            .await;
        // Committed state read BEFORE unwrapping, so a route that ACCEPTS the
        // overlap is caught by the window assertion rather than an `expect_err`
        // panic that never reaches it.
        let windows = edge_windows(&storage).await;
        assert_eq!(
            windows,
            vec![(1, Some(5))],
            "the overlapping apply committed a second edge window"
        );

        let err = outcome.expect_err("an edge apply inside a closed window must be refused");
        assert!(
            matches!(&err, SqliteError::CasDrift { id: got, cause: CasDriftCause::WindowOverlap, detail }
                if *got == located_id()
                    && detail.contains("[3,HEAD)")
                    && detail.contains("[1,5)")),
            "typed refusal naming the identity and BOTH windows, got {err:?}"
        );
    }

    /// The edge over-refusal guard: strictly after, abutting at exactly the
    /// prior end (touching is not overlapping), and the ordinary
    /// close-then-open re-stamp all still succeed — otherwise the refusal above
    /// is satisfiable by a blanket refusal that breaks ordinary ingest.
    #[tokio::test]
    async fn forward_edge_applies_around_a_closed_window_still_succeed() {
        let after = store().await;
        after
            .apply(edge_changeset(vec![edge_at("dep", 1, Some(5))]))
            .await
            .expect("seed [1,5)");
        after
            .apply(edge_changeset(vec![edge_at("dep", 7, None)]))
            .await
            .expect("an edge apply strictly after a closed window succeeds");
        assert_eq!(edge_windows(&after).await, vec![(1, Some(5)), (7, None)]);

        let abutting = store().await;
        abutting
            .apply(edge_changeset(vec![edge_at("dep", 1, Some(5))]))
            .await
            .expect("seed [1,5)");
        abutting
            .apply(edge_changeset(vec![edge_at("dep", 5, None)]))
            .await
            .expect("an edge apply abutting a closed window's end succeeds");
        assert_eq!(edge_windows(&abutting).await, vec![(1, Some(5)), (5, None)]);

        let restamp = store().await;
        restamp
            .apply(edge_changeset(vec![edge_at("dep", 1, None)]))
            .await
            .expect("open [1,HEAD)");
        restamp
            .apply(edge_changeset(vec![edge_at("dep", 3, None)]))
            .await
            .expect("the ordinary close-then-open edge re-stamp succeeds");
        assert_eq!(edge_windows(&restamp).await, vec![(1, Some(3)), (3, None)]);
    }

    /// Regression test for the adversarial-QA finding: applying a node at
    /// `snapshot_start=5` (opening a row), then applying the SAME identity at
    /// `snapshot_start=2` (backward) must be REJECTED with
    /// `SqliteError::Snapshot`, and must leave exactly the original open row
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
            matches!(err, SqliteError::Snapshot(_)),
            "expected SqliteError::Snapshot, got {err:?}"
        );

        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM nodes WHERE node_id = ?1",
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
        let end: Option<i64> = end_from_stored(only.get(1).unwrap());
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
        // Build the id UNDER `other` so the node is item-VALID (AF8 coherent with
        // its own scope): item-level `Node::validate` precedes the backend
        // `validate_batch` gate, so an AF8-incoherent id would mask the backend
        // ScopeMismatch this case locks.
        let mut node = node_at(1);
        node.core.id = NodeIdBuilder::new(&other).segment("thing").build();
        node.core.scope = Scope::Artifact(other);

        let err = storage.apply(changeset_with(vec![node])).await.unwrap_err();
        assert!(matches!(err, SqliteError::ScopeMismatch { .. }));
    }

    #[tokio::test]
    async fn eviction_without_any_content_is_rejected() {
        let storage = store().await;
        let mut cs = changeset_with(vec![]);
        cs.evict_file_paths.push("src/old.rs".into());

        let err = storage.apply(cs).await.unwrap_err();
        assert!(matches!(err, SqliteError::EvictionRequiresVersion));
    }

    #[tokio::test]
    async fn invalid_node_fails_validation_before_any_write() {
        let storage = store().await;
        let mut bad = node_at(1);
        bad.core.name = Default::default();

        let err = storage.apply(changeset_with(vec![bad])).await.unwrap_err();
        assert!(matches!(err, SqliteError::Validation(_)));

        let mut rows = storage.conn.query("SELECT * FROM nodes", ()).await.unwrap();
        assert!(
            rows.next().await.unwrap().is_none(),
            "zero writes on validation failure"
        );
    }

    /// Wt1 AC1: node `veracity` round-trips through real SQLite for the full
    /// boundary set `Some(0.0)`/`Some(0.5)`/`None` — reads hydrate EXACTLY what
    /// was written (`Some(0.0)` is a real asserted zero-fact, distinct from
    /// `None` = no fact). Each identity is distinct so all three coexist.
    #[tokio::test]
    async fn node_veracity_round_trips_some_and_none_through_sqlite() {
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
                matches!(err, SqliteError::Validation(_)),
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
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
            position: None,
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

    // --- graph-leg CAS (`apply_cas`) -----------------------------------------

    const REGION_A: &str = "aaaaaaaaaaaaaaaa";
    const REGION_B: &str = "bbbbbbbbbbbbbbbb";
    const FILE_HASH: &str = "cccccccccccccccc";

    /// A node carrying a real (parse-valid) locator so `apply_cas`'s gate has a
    /// stored `region_hash` to compare against — `node_at` above is locatorless.
    fn located_node(snapshot_start: i64, region_hex: &str) -> Node {
        located_node_seg("located", snapshot_start, region_hex)
    }

    /// [`located_node`] under an arbitrary identity segment, for multi-node
    /// CAS batches (edited node + sibling).
    fn located_node_seg(segment: &str, snapshot_start: i64, region_hex: &str) -> Node {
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot_start)),
            enrichment: None,
            position: None,
        }
    }

    fn located_id() -> hylla_model::NodeId {
        NodeIdBuilder::new(&artifact()).segment("located").build()
    }

    fn expectation(snapshot_start: i64, region_hex: &str) -> CasExpectation {
        use hylla_model::HashHex;
        CasExpectation {
            node_id: located_id(),
            expected_snapshot_start: Snapshot::new(snapshot_start),
            intent: CasIntent::Structural {
                expected_region_hash: HashHex::parse(region_hex).unwrap(),
            },
        }
    }

    fn initialize_id() -> NodeId {
        NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("initialize-content")
            .build()
    }

    fn initialize_node(content: &str) -> Node {
        Node {
            core: NodeCore {
                id: initialize_id(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: "initialize-content".into(),
                locator: None,
                content: Some(content.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        }
    }

    fn initialize_changeset(content: &str) -> ChangeSet {
        ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![initialize_node(content)],
            edges: Vec::new(),
        }
    }

    fn initialize_expectation(expected: InitializeContentExpected) -> CasExpectation {
        initialize_expectation_at(expected, Snapshot::committed(1).unwrap())
    }

    fn initialize_expectation_at(
        expected: InitializeContentExpected,
        expected_snapshot_start: Snapshot,
    ) -> CasExpectation {
        CasExpectation {
            node_id: initialize_id(),
            expected_snapshot_start,
            intent: CasIntent::InitializeContent {
                expected,
                requires_open: BTreeSet::new(),
            },
        }
    }

    async fn initialize_physical_rows(
        storage: &SqliteStorage,
    ) -> Vec<(
        i64,
        Option<i64>,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<f64>,
        i64,
    )> {
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end, kind, name, content, locator_json,
                        enrichment_json, veracity, embedding_rejected
                 FROM nodes WHERE node_id = ?1 ORDER BY snapshot_start",
                [initialize_id().as_str()],
            )
            .await
            .expect("physical rows");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("next physical row") {
            out.push((
                row.get(0).unwrap(),
                end_from_stored(row.get(1).unwrap()),
                row.get(2).unwrap(),
                row.get(3).unwrap(),
                row.get(4).unwrap(),
                row.get(5).unwrap(),
                row.get(6).unwrap(),
                row.get(7).unwrap(),
                row.get(8).unwrap(),
            ));
        }
        out
    }

    async fn assert_initialize_race(
        a: &SqliteStorage,
        b: &SqliteStorage,
        first_content: &'static str,
        second_content: &'static str,
        expected: InitializeContentExpected,
    ) -> &'static str {
        let barrier = Arc::new(Barrier::new(2));
        let first_barrier = Arc::clone(&barrier);
        let second_barrier = Arc::clone(&barrier);
        let first = async {
            first_barrier.wait().await;
            a.apply_cas(
                initialize_changeset(first_content),
                initialize_expectation(expected),
            )
            .await
        };
        let second = async {
            second_barrier.wait().await;
            b.apply_cas(
                initialize_changeset(second_content),
                initialize_expectation(expected),
            )
            .await
        };
        let (first_result, second_result) = tokio::join!(first, second);

        match (first_result, second_result) {
            (Ok(_), Err(SqliteError::CasDrift { .. })) => first_content,
            (Err(SqliteError::CasDrift { .. }), Ok(_)) => second_content,
            (first, second) => {
                panic!("expected exactly one Ok and one CasDrift, got {first:?}, {second:?}")
            }
        }
    }

    #[tokio::test]
    async fn initialize_content_simultaneous_miss_has_exactly_one_winner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("initialize-miss.db");
        let a = SqliteStorage::open_local_waiting(&path).await;
        a.ensure_schema().await.expect("ensure schema");
        let b = SqliteStorage::open_local_waiting(&path).await;

        let winner = assert_initialize_race(
            &a,
            &b,
            "first grounded content",
            "second grounded content",
            InitializeContentExpected::Missing,
        )
        .await;

        let mut rows = a
            .conn
            .query(
                "SELECT COUNT(*), MAX(content) FROM nodes WHERE node_id = ?1",
                [initialize_id().as_str()],
            )
            .await
            .expect("physical-row query");
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 1, "one physical row");
        assert_eq!(
            row.get::<String>(1).unwrap(),
            winner,
            "durable content belongs to the CAS winner"
        );
    }

    #[tokio::test]
    async fn initialize_content_simultaneous_blank_heal_has_exactly_one_winner_and_grafts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("initialize-blank.db");
        let a = SqliteStorage::open_local_waiting(&path).await;
        a.ensure_schema().await.expect("ensure schema");
        let b = SqliteStorage::open_local_waiting(&path).await;

        let mut blank = initialize_node(" \n\t");
        blank.core.veracity = Some(0.75);
        blank.core.embedding_rejected = true;
        blank.enrichment = Some(Enrichment {
            algo_provenance: "summary@test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 2,
            status: EnrichmentStatus::Enriched,
            summary: "existing enrichment".to_string(),
        });
        let expected_enrichment = blank.enrichment.clone();
        a.apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![blank],
            edges: Vec::new(),
        })
        .await
        .expect("seed trim-blank row");

        let winner = assert_initialize_race(
            &a,
            &b,
            "first healed content",
            "second healed content",
            InitializeContentExpected::Blank,
        )
        .await;

        let mut rows = a
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE node_id = ?1",
                [initialize_id().as_str()],
            )
            .await
            .expect("physical-row query");
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            1,
            "blank heal updates the one physical row in place"
        );
        let head = a
            .get_node(&Scope::Corpus, &initialize_id())
            .await
            .expect("initialized head");
        assert_eq!(head.core.content.as_deref(), Some(winner));
        assert_eq!(head.enrichment, expected_enrichment, "enrichment grafted");
        assert_eq!(head.core.veracity, Some(0.75), "veracity grafted");
        assert!(head.core.embedding_rejected, "reject flag grafted");
    }

    fn race_concept(version: Snapshot) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&corpus_concept_namespace())
                    .segment("submit-prune-race")
                    .build(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: "submit-prune-race".into(),
                locator: None,
                content: Some("grounded race concept".to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(version),
            enrichment: None,
            position: None,
        }
    }

    fn concept_race_expectation(id: &NodeId, version: Snapshot, retire: bool) -> CasExpectation {
        let mut anchors = BTreeMap::new();
        anchors.insert(
            id.clone(),
            hylla_storage::traits::ConceptMutationAnchor {
                expected_snapshot_start: version,
                expected_aliases: BTreeSet::new(),
            },
        );
        CasExpectation {
            node_id: id.clone(),
            expected_snapshot_start: version,
            intent: CasIntent::ConceptMutation {
                anchors,
                retirements: retire.then(|| id.clone()).into_iter().collect(),
                mint: None,
            },
        }
    }

    fn transition_concept(segment: &str, version: Snapshot) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&corpus_concept_namespace())
                    .segment(segment)
                    .build(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: segment.into(),
                locator: None,
                content: Some(format!("grounded {segment}")),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(version),
            enrichment: None,
            position: None,
        }
    }

    fn transition_alias(segment: &str, target: &NodeId, version: SnapshotWindow) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&corpus_concept_namespace())
                    .segment(segment)
                    .build(),
                scope: Scope::Corpus,
                kind: "concept.ConceptAlias".into(),
                name: segment.into(),
                locator: None,
                content: Some(target.as_str().to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version,
            enrichment: None,
            position: None,
        }
    }

    fn transition_alias_edge(from: NodeId, to: NodeId, version: SnapshotWindow) -> Edge {
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("alias-of".into()),
            scope: Scope::Corpus,
            algo_provenance: "concept-transition-test".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version,
        }
    }

    fn transition_expectation(
        gated_id: &NodeId,
        anchor_rows: Vec<(NodeId, Snapshot, BTreeSet<NodeId>)>,
        retirements: BTreeSet<NodeId>,
    ) -> CasExpectation {
        let anchors = anchor_rows
            .into_iter()
            .map(|(id, expected_snapshot_start, expected_aliases)| {
                (
                    id,
                    hylla_storage::traits::ConceptMutationAnchor {
                        expected_snapshot_start,
                        expected_aliases,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        CasExpectation {
            node_id: gated_id.clone(),
            expected_snapshot_start: anchors
                .get(gated_id)
                .expect("gated transition anchor")
                .expected_snapshot_start,
            intent: CasIntent::ConceptMutation {
                anchors,
                retirements,
                mint: None,
            },
        }
    }

    async fn seed_alias_transition(
        storage: &SqliteStorage,
        a_segment: &str,
        b_segment: &str,
        alias_segment: &str,
        version: Snapshot,
    ) -> (Node, Node, Node, Edge) {
        let a = transition_concept(a_segment, version);
        let b = transition_concept(b_segment, version);
        let alias = transition_alias(alias_segment, &a.core.id, SnapshotWindow::open(version));
        let old_edge = transition_alias_edge(
            alias.core.id.clone(),
            a.core.id.clone(),
            SnapshotWindow::open(version),
        );
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), alias.clone()],
                edges: vec![old_edge.clone()],
            })
            .await
            .expect("seed canonical concepts and alias");
        (a, b, alias, old_edge)
    }

    #[tokio::test]
    async fn concept_alias_inventory_matches_corpus_head_after_source_closes() {
        use futures::TryStreamExt;
        use hylla_model::{EdgeQuery, SnapshotPredicate};

        let storage = store().await;
        let start = Snapshot::committed(1).unwrap();
        let alias_end = Snapshot::committed(2).unwrap();
        let concept_end = Snapshot::committed(3).unwrap();
        let (concept, _, mut alias, _) =
            seed_alias_transition(&storage, "inventory-a", "inventory-b", "inventory-x", start)
                .await;
        let id = concept.core.id.clone();
        let alias_id = alias.core.id.clone();
        let query = EdgeQuery {
            scope: Some(Scope::Corpus),
            to: Some(id.clone()),
            kinds: vec!["alias-of".into()],
            ..Default::default()
        };
        let head = || storage.edges(query.clone()).try_collect::<Vec<_>>();
        let live = head().await.unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].from, alias_id);

        let corpus = |node| ChangeSet {
            scope: Scope::Corpus,
            nodes: vec![node],
            edges: vec![],
            evict_file_paths: vec![],
        };
        let mut retired = concept;
        retired.version = retired.version.close(concept_end).unwrap();
        let retire_with_empty_inventory = || {
            storage.apply_cas(
                corpus(retired.clone()),
                concept_race_expectation(&id, start, true),
            )
        };
        let err = retire_with_empty_inventory()
            .await
            .expect_err("an empty inventory omits the visible alias");
        assert!(
            matches!(
                err,
                SqliteError::CasDrift {
                    id: ref drifted_id,
                    cause: CasDriftCause::AnchorDrift,
                    ref detail,
                } if drifted_id == &id && detail.starts_with("live alias inventory drifted:")
            ),
            "expected inventory drift, got {err:?}"
        );
        assert_eq!(
            storage.get_node(&Scope::Corpus, &id).await.unwrap().version,
            SnapshotWindow::open(start)
        );

        alias.version = alias.version.close(alias_end).unwrap();
        storage
            .apply(corpus(alias))
            .await
            .expect("close the alias source without restating its projection");
        assert!(head().await.unwrap().is_empty());
        let history = storage
            .edges(EdgeQuery {
                snapshot: Some(SnapshotPredicate::AtOrBefore(alias_end)),
                ..query.clone()
            })
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].from, alias_id);
        assert!(history[0].version.is_open(), "only the alias source closed");

        retire_with_empty_inventory()
            .await
            .expect("CAS must accept the empty alias inventory visible at HEAD");
        assert!(matches!(
            storage.get_node(&Scope::Corpus, &id).await,
            Err(SqliteError::NodeNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn concept_alias_close_requires_hidden_stored_open_projection() {
        use futures::TryStreamExt;
        use hylla_model::{EdgeQuery, SnapshotPredicate};

        let storage = store().await;
        let [s1, s2, s3, s4, s5] = [1, 2, 3, 4, 5].map(|n| Snapshot::committed(n).unwrap());
        let (a, b, original, mut hidden) =
            seed_alias_transition(&storage, "cleanup-a", "cleanup-b", "cleanup-x", s1).await;
        let corpus = |node, edges| ChangeSet {
            scope: Scope::Corpus,
            nodes: vec![node],
            edges,
            evict_file_paths: vec![],
        };
        let id = &original.core.id;
        let query = EdgeQuery {
            scope: Some(Scope::Corpus),
            from: Some(id.clone()),
            kinds: vec!["alias-of".into()],
            ..Default::default()
        };
        let head = || storage.edges(query.clone()).try_collect::<Vec<_>>();
        let history = || {
            storage
                .edges(EdgeQuery {
                    snapshot: Some(SnapshotPredicate::AtOrBefore(s4)),
                    ..query.clone()
                })
                .try_collect::<Vec<_>>()
        };

        let mut closed = original.clone();
        closed.version = closed.version.close(s2).unwrap();
        storage.apply(corpus(closed, vec![])).await.unwrap();
        let mut current = transition_alias("cleanup-x", &b.core.id, SnapshotWindow::open(s3));
        let mut visible = transition_alias_edge(id.clone(), b.core.id.clone(), current.version);
        storage
            .apply(corpus(current.clone(), vec![visible.clone()]))
            .await
            .unwrap();
        let live = head().await.unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].to, b.core.id);
        let stored = history().await.unwrap();
        assert_eq!(stored.len(), 2);
        assert!(stored.iter().all(|edge| edge.version.is_open()));

        let expect = || {
            transition_expectation(
                &b.core.id,
                vec![
                    (a.core.id.clone(), s1, BTreeSet::new()),
                    (b.core.id.clone(), s1, BTreeSet::from([id.clone()])),
                ],
                BTreeSet::new(),
            )
        };
        current.version = current.version.close(s4).unwrap();
        visible.version = visible.version.close(s4).unwrap();
        hidden.version = hidden.version.close(s4).unwrap();
        let err = storage
            .apply_cas(corpus(current.clone(), vec![visible.clone()]), expect())
            .await
            .expect_err("the close omitted the hidden projection");
        assert!(
            matches!(err, SqliteError::CasDrift {
                id: ref source, cause: CasDriftCause::AnchorDrift, ref detail,
            } if source == id && detail.contains("close every stored-open alias-of projection")),
            "{err:?}"
        );
        storage
            .apply_cas(corpus(current, vec![visible, hidden]), expect())
            .await
            .expect("close both stored projections");

        storage
            .apply(corpus(
                transition_alias("cleanup-x", &a.core.id, SnapshotWindow::open(s5)),
                vec![],
            ))
            .await
            .unwrap();
        assert_eq!(
            storage.get_node(&Scope::Corpus, id).await.unwrap().version,
            SnapshotWindow::open(s5)
        );
        assert!(head().await.unwrap().is_empty());
        let stored = history().await.unwrap();
        assert_eq!(stored.len(), 2);
        for (target, start) in [(&a.core.id, s1), (&b.core.id, s3)] {
            assert!(stored.iter().any(|edge| &edge.to == target
                && edge.version == SnapshotWindow::open(start).close(s4).unwrap()));
        }
    }

    type AliasNodeHistory = Vec<(String, Option<String>, i64, Option<i64>)>;
    type AliasEdgeHistory = Vec<(String, i64, Option<i64>)>;

    async fn alias_transition_state(
        storage: &SqliteStorage,
        alias_id: &NodeId,
    ) -> (AliasNodeHistory, AliasEdgeHistory) {
        let mut node_rows = storage
            .conn
            .query(
                "SELECT kind, content, snapshot_start, snapshot_end
                 FROM nodes
                 WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
                   AND node_id = ?1
                 ORDER BY snapshot_start",
                [alias_id.as_str()],
            )
            .await
            .expect("alias node history");
        let mut nodes = Vec::new();
        while let Some(row) = node_rows.next().await.expect("next alias node") {
            nodes.push((
                row.get(0).unwrap(),
                row.get(1).unwrap(),
                row.get(2).unwrap(),
                end_from_stored(row.get(3).unwrap()),
            ));
        }

        let mut edge_rows = storage
            .conn
            .query(
                "SELECT to_id, snapshot_start, snapshot_end
                 FROM edges
                 WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
                   AND from_id = ?1 AND edge_family = 'depends_on'
                   AND relation_kind = 'alias-of'
                 ORDER BY to_id, snapshot_start",
                [alias_id.as_str()],
            )
            .await
            .expect("alias projection history");
        let mut edges = Vec::new();
        while let Some(row) = edge_rows.next().await.expect("next alias edge") {
            edges.push((
                row.get(0).unwrap(),
                row.get(1).unwrap(),
                end_from_stored(row.get(2).unwrap()),
            ));
        }
        (nodes, edges)
    }

    #[tokio::test]
    async fn concept_alias_unanchored_projection_close_guards() {
        let [s1, s2, s3, s4, s5] = [1, 2, 3, 4, 5].map(|n| Snapshot::committed(n).unwrap());
        for (case, refusal) in [
            ("retired", None),
            ("wrong start", Some("close every stored-open")),
            ("no history", Some("requires a retired canonical target")),
            ("working close", Some("requires a retired canonical target")),
            (
                "live replacement",
                Some("requires a retired canonical target"),
            ),
            (
                "open",
                Some("open alias-of edge requires an anchored target"),
            ),
            ("unpaired", Some("lack a paired alias node")),
        ] {
            let storage = store().await;
            let corpus = |nodes, edges| ChangeSet {
                scope: Scope::Corpus,
                nodes,
                edges,
                evict_file_paths: vec![],
            };
            let mut old = transition_concept("old", s1);
            let current = transition_concept("current", s1);
            let mut alias = transition_alias("x", &old.core.id, SnapshotWindow::open(s1));
            let source = alias.core.id.clone();
            let mut hidden =
                transition_alias_edge(source.clone(), old.core.id.clone(), alias.version);
            let mut nodes = vec![current.clone(), alias.clone()];
            if case != "no history" {
                nodes.push(old.clone());
            }
            storage
                .apply(corpus(nodes, vec![hidden.clone()]))
                .await
                .unwrap();
            alias.version = alias.version.close(s2).unwrap();
            storage.apply(corpus(vec![alias], vec![])).await.unwrap();
            let mut alias = transition_alias("x", &current.core.id, SnapshotWindow::open(s3));
            let mut visible =
                transition_alias_edge(source.clone(), current.core.id.clone(), alias.version);
            storage
                .apply(corpus(vec![alias.clone()], vec![visible.clone()]))
                .await
                .unwrap();
            if case != "no history" {
                old.version = old.version.close(s3).unwrap();
                storage
                    .apply(corpus(vec![old.clone()], vec![]))
                    .await
                    .unwrap();
            }
            if case == "working close" {
                storage
                    .conn
                    .execute(
                        "UPDATE nodes SET snapshot_end=?1 WHERE scope_kind='corpus' AND node_id=?2",
                        (
                            Snapshot::working(3, 1).unwrap().value(),
                            old.core.id.as_str(),
                        ),
                    )
                    .await
                    .unwrap();
            }
            if case == "live replacement" {
                let replacement =
                    transition_alias("old", &current.core.id, SnapshotWindow::open(s4));
                storage
                    .apply(corpus(vec![replacement], vec![]))
                    .await
                    .unwrap();
            }
            alias.version = alias.version.close(s5).unwrap();
            visible.version = visible.version.close(s5).unwrap();
            hidden.version = match case {
                "wrong start" => SnapshotWindow::open(s2).close(s5).unwrap(),
                "open" => SnapshotWindow::open(s5),
                _ => hidden.version.close(s5).unwrap(),
            };
            let nodes = if case == "unpaired" {
                vec![]
            } else {
                vec![alias]
            };
            let expect = transition_expectation(
                &current.core.id,
                vec![(
                    current.core.id.clone(),
                    s1,
                    BTreeSet::from([source.clone()]),
                )],
                BTreeSet::new(),
            );
            let before = alias_transition_state(&storage, &source).await;
            let result = storage
                .apply_cas(corpus(nodes, vec![hidden, visible]), expect)
                .await;
            if let Some(reason) = refusal {
                let err = result.expect_err(case);
                assert!(
                    matches!(&err, SqliteError::CasDrift { detail, .. } if detail.contains(reason)),
                    "{case}: {err:?}"
                );
                assert_eq!(
                    alias_transition_state(&storage, &source).await,
                    before,
                    "{case}"
                );
            } else {
                result.expect("exact stored projection with a retired target");
                let (_, edges) = alias_transition_state(&storage, &source).await;
                assert_eq!(edges.len(), 2);
                assert!(edges.iter().all(|(_, _, end)| *end == Some(s5.value())));
            }
        }
    }

    #[tokio::test]
    async fn concept_alias_unpaired_retarget_rejects_with_zero_physical_writes() {
        let storage = store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let (a, b, alias, _) =
            seed_alias_transition(&storage, "unpaired-a", "unpaired-b", "unpaired-x", c1).await;
        let alias_id = alias.core.id.clone();
        let before = alias_transition_state(&storage, &alias_id).await;

        let err = storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![transition_alias(
                        "unpaired-x",
                        &b.core.id,
                        SnapshotWindow::open(c2),
                    )],
                    edges: vec![transition_alias_edge(
                        alias_id.clone(),
                        b.core.id.clone(),
                        SnapshotWindow::open(c2),
                    )],
                },
                transition_expectation(
                    &a.core.id,
                    vec![
                        (
                            a.core.id.clone(),
                            c1,
                            [alias_id.clone()].into_iter().collect(),
                        ),
                        (b.core.id.clone(), c1, BTreeSet::new()),
                    ],
                    BTreeSet::new(),
                ),
            )
            .await
            .expect_err("unpaired X→A plus X→B must reject");
        assert!(
            matches!(err, SqliteError::CasDrift { ref id, .. } if id == &alias_id),
            "{err:?}"
        );
        assert_eq!(
            alias_transition_state(&storage, &alias_id).await,
            before,
            "rejected retarget preserves exact node/projection history"
        );
        let head = storage
            .get_node(&Scope::Corpus, &alias_id)
            .await
            .expect("old alias survives");
        assert_eq!(head.core.content.as_deref(), Some(a.core.id.as_str()));
    }

    #[tokio::test]
    async fn concept_alias_same_start_canonical_replacement_rejects_without_history_rewrite() {
        let storage = store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let a = transition_concept("same-start-a", c1);
        let b = transition_concept("same-start-b", c1);
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed canonical concepts");
        let before = alias_transition_state(&storage, &a.core.id).await;

        let err = storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![transition_alias(
                        "same-start-a",
                        &b.core.id,
                        SnapshotWindow::open(c1),
                    )],
                    edges: vec![transition_alias_edge(
                        a.core.id.clone(),
                        b.core.id.clone(),
                        SnapshotWindow::open(c1),
                    )],
                },
                transition_expectation(
                    &a.core.id,
                    vec![
                        (a.core.id.clone(), c1, BTreeSet::new()),
                        (b.core.id.clone(), c1, BTreeSet::new()),
                    ],
                    [a.core.id.clone()].into_iter().collect(),
                ),
            )
            .await
            .expect_err("same-start canonical replacement must reject");
        assert!(
            matches!(err, SqliteError::CasDrift { ref id, .. } if id == &a.core.id),
            "{err:?}"
        );
        assert_eq!(
            alias_transition_state(&storage, &a.core.id).await,
            before,
            "same-start rejection preserves exact canonical history"
        );
        assert_eq!(
            before,
            (
                vec![(
                    "concept.Concept".to_string(),
                    a.core.content.clone(),
                    c1.value(),
                    None,
                )],
                Vec::new(),
            )
        );
    }

    #[tokio::test]
    async fn concept_alias_paired_retarget_has_exactly_one_live_projection() {
        let storage = store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let (a, b, alias, mut old_edge) =
            seed_alias_transition(&storage, "paired-a", "paired-b", "paired-x", c1).await;
        let alias_id = alias.core.id.clone();
        old_edge.version = SnapshotWindow::open(c1).close(c2).expect("close old");

        storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![transition_alias(
                        "paired-x",
                        &b.core.id,
                        SnapshotWindow::open(c2),
                    )],
                    edges: vec![
                        old_edge,
                        transition_alias_edge(
                            alias_id.clone(),
                            b.core.id.clone(),
                            SnapshotWindow::open(c2),
                        ),
                    ],
                },
                transition_expectation(
                    &a.core.id,
                    vec![
                        (
                            a.core.id.clone(),
                            c1,
                            [alias_id.clone()].into_iter().collect(),
                        ),
                        (b.core.id.clone(), c1, BTreeSet::new()),
                    ],
                    BTreeSet::new(),
                ),
            )
            .await
            .expect("paired retarget lands");

        let head = storage
            .get_node(&Scope::Corpus, &alias_id)
            .await
            .expect("retargeted alias");
        assert_eq!(head.core.content.as_deref(), Some(b.core.id.as_str()));
        assert_eq!(head.version.snapshot_start, c2);
        let (_, projections) = alias_transition_state(&storage, &alias_id).await;
        let live = projections
            .iter()
            .filter(|(_, _, snapshot_end)| snapshot_end.is_none())
            .collect::<Vec<_>>();
        assert_eq!(live.len(), 1, "exactly one live alias-of projection");
        assert_eq!(live[0].0, b.core.id.as_str());
        assert!(
            projections.iter().any(|(to, start, end)| {
                to == a.core.id.as_str() && *start == c1.value() && *end == Some(c2.value())
            }),
            "old X→A projection closed exactly at the retarget version"
        );
    }

    #[tokio::test]
    async fn concept_alias_same_batch_cycle_rejects_with_zero_physical_writes() {
        let storage = store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let a = transition_concept("cycle-a", c1);
        let b = transition_concept("cycle-b", c1);
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed canonical A/B");
        let before_a = alias_transition_state(&storage, &a.core.id).await;
        let before_b = alias_transition_state(&storage, &b.core.id).await;

        let err = storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![
                        transition_alias("cycle-a", &b.core.id, SnapshotWindow::open(c2)),
                        transition_alias("cycle-b", &a.core.id, SnapshotWindow::open(c2)),
                    ],
                    edges: vec![
                        transition_alias_edge(
                            a.core.id.clone(),
                            b.core.id.clone(),
                            SnapshotWindow::open(c2),
                        ),
                        transition_alias_edge(
                            b.core.id.clone(),
                            a.core.id.clone(),
                            SnapshotWindow::open(c2),
                        ),
                    ],
                },
                transition_expectation(
                    &a.core.id,
                    vec![
                        (a.core.id.clone(), c1, BTreeSet::new()),
                        (b.core.id.clone(), c1, BTreeSet::new()),
                    ],
                    [a.core.id.clone(), b.core.id.clone()].into_iter().collect(),
                ),
            )
            .await
            .expect_err("same-batch A→B/B→A cycle must reject");
        assert!(
            matches!(err, SqliteError::CasDrift { ref id, .. } if id == &a.core.id),
            "{err:?}"
        );
        assert_eq!(
            alias_transition_state(&storage, &a.core.id).await,
            before_a,
            "A history is byte-stable after cycle rejection"
        );
        assert_eq!(
            alias_transition_state(&storage, &b.core.id).await,
            before_b,
            "B history is byte-stable after cycle rejection"
        );
    }

    #[tokio::test]
    async fn concept_alias_retarget_to_retiring_target_rejects_with_zero_physical_writes() {
        let storage = store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let (a, b, alias, mut old_edge) = seed_alias_transition(
            &storage,
            "retiring-target-a",
            "retiring-target-b",
            "retiring-target-x",
            c1,
        )
        .await;
        let alias_id = alias.core.id.clone();
        let before_alias = alias_transition_state(&storage, &alias_id).await;
        let before_b = alias_transition_state(&storage, &b.core.id).await;
        old_edge.version = SnapshotWindow::open(c1).close(c2).expect("close old");
        let mut close_b = b.clone();
        close_b.version = SnapshotWindow::open(c1).close(c2).expect("close B");

        let err = storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![
                        transition_alias("retiring-target-x", &b.core.id, SnapshotWindow::open(c2)),
                        close_b,
                    ],
                    edges: vec![
                        old_edge,
                        transition_alias_edge(
                            alias_id.clone(),
                            b.core.id.clone(),
                            SnapshotWindow::open(c2),
                        ),
                    ],
                },
                transition_expectation(
                    &a.core.id,
                    vec![
                        (
                            a.core.id.clone(),
                            c1,
                            [alias_id.clone()].into_iter().collect(),
                        ),
                        (b.core.id.clone(), c1, BTreeSet::new()),
                    ],
                    [b.core.id.clone()].into_iter().collect(),
                ),
            )
            .await
            .expect_err("X→B while B retires must reject");
        assert!(
            matches!(err, SqliteError::CasDrift { ref id, .. } if id == &alias_id),
            "{err:?}"
        );
        assert_eq!(
            alias_transition_state(&storage, &alias_id).await,
            before_alias,
            "X→A history is byte-stable after retiring-target rejection"
        );
        assert_eq!(
            alias_transition_state(&storage, &b.core.id).await,
            before_b,
            "B history is byte-stable after retiring-target rejection"
        );
    }

    #[tokio::test]
    async fn unbound_membership_target_does_not_hide_the_edge_or_allow_retirement() {
        use futures::TryStreamExt;
        use hylla_model::{EdgeQuery, SnapshotPredicate};

        let storage = store().await;
        let project_pin = Snapshot::committed(2).unwrap();
        let concept_start = Snapshot::committed(20).unwrap();
        let mut concept = race_concept(concept_start);
        let source = node_at(project_pin.value());
        let member = source.core.id.clone();
        let scope = source.core.scope.clone();
        let query = EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(member.clone()),
            snapshot: Some(SnapshotPredicate::At(project_pin)),
            ..Default::default()
        };
        let id = concept.core.id.clone();
        let edge = Edge {
            from: member.clone(),
            to: id.clone(),
            scope: scope.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(project_pin),
        };
        storage
            .apply(ChangeSet {
                scope,
                nodes: vec![source],
                edges: vec![edge],
                evict_file_paths: vec![],
            })
            .await
            .unwrap();
        let read = || storage.edges(query.clone()).try_collect::<Vec<_>>();
        assert_eq!(
            read().await.unwrap().len(),
            1,
            "a NULL target imposes no point-read condition"
        );
        let corpus = |node| ChangeSet {
            scope: Scope::Corpus,
            nodes: vec![node],
            edges: vec![],
            evict_file_paths: vec![],
        };
        storage.apply(corpus(concept.clone())).await.unwrap();
        let live = read().await.unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].to, id);
        concept.version = concept
            .version
            .close(Snapshot::committed(21).unwrap())
            .unwrap();
        let err = storage
            .apply_cas(
                corpus(concept),
                concept_race_expectation(&id, concept_start, true),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, SqliteError::CasDrift { detail, .. } if detail.contains(member.as_str()))
        );
    }

    #[tokio::test]
    async fn working_only_expresses_member_blocks_concept_retirement_until_abandon() {
        use futures::TryStreamExt;
        use hylla_storage::{WorkingEdgeOpen, WorkingSetOp};
        let storage = store().await;
        let start = Snapshot::committed(2).unwrap();
        let working = Snapshot::working(2, 1).unwrap();
        let concept_start = Snapshot::committed(20).unwrap();
        let source = located_lib_node("working-only-member", start.value());
        let member = source.core.id.clone();
        let scope = source.core.scope.clone();
        storage.apply(changeset_with(vec![source])).await.unwrap();
        let mut concept = race_concept(concept_start);
        let id = concept.core.id.clone();
        let corpus = |node| ChangeSet {
            scope: Scope::Corpus,
            nodes: vec![node],
            edges: vec![],
            evict_file_paths: vec![],
        };
        storage.apply(corpus(concept.clone())).await.unwrap();
        let members = hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(member.clone()),
            to: Some(id.clone()),
            kinds: vec!["expresses".into()],
            ..Default::default()
        };
        let at_head = || storage.edges(members.clone()).try_collect::<Vec<_>>();
        storage
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                edge: Edge {
                    from: member.clone(),
                    to: id.clone(),
                    scope,
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some("expresses".into()),
                    algo_provenance: "human-curated".into(),
                    confidence: 1.0,
                    confidence_tier: ConfidenceTier::Extracted,
                    veracity: None,
                    span: None,
                    version: SnapshotWindow::open(working),
                },
            })])
            .await
            .unwrap();
        let visible = at_head().await.unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].version, SnapshotWindow::open(working));
        concept.version = concept
            .version
            .close(Snapshot::committed(21).unwrap())
            .unwrap();
        let retire = || {
            storage.apply_cas(
                corpus(concept.clone()),
                concept_race_expectation(&id, concept_start, true),
            )
        };
        let err = retire()
            .await
            .expect_err("the working member is visible at HEAD");
        assert!(
            matches!(err, SqliteError::CasDrift { id: ref concept_id, cause: CasDriftCause::AnchorDrift, ref detail } if concept_id == &id && detail.ends_with(member.as_str())),
            "wrong refusal: {err:?}"
        );
        assert_eq!(
            storage.get_node(&Scope::Corpus, &id).await.unwrap().version,
            SnapshotWindow::open(concept_start)
        );
        storage.abandon_working_band(&artifact()).await.unwrap();
        assert!(at_head().await.unwrap().is_empty());
        retire().await.expect("abandon removed the only membership");
        assert!(matches!(
            storage.get_node(&Scope::Corpus, &id).await,
            Err(SqliteError::NodeNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn concept_retirement_counts_only_visible_expresses_members() {
        let storage = store().await;
        let project_start = Snapshot::committed(2).unwrap();
        let project_end = Snapshot::committed(3).unwrap();
        let concept_start = Snapshot::committed(20).unwrap();
        let concept_end = Snapshot::committed(21).unwrap();
        let concept = race_concept(concept_start);
        let id = concept.core.id.clone();
        let corpus = |node| ChangeSet {
            scope: Scope::Corpus,
            nodes: vec![node],
            edges: vec![],
            evict_file_paths: vec![],
        };
        storage.apply(corpus(concept.clone())).await.unwrap();
        // The hidden member sorts first, so a raw open-row scan names the wrong blocker.
        let mut closed = plain_node("a-closed-member", project_start.value());
        let mut live = located_lib_node("z-live-member", project_start.value());
        let scope = closed.core.scope.clone();
        let membership = |source: &Node| Edge {
            from: source.core.id.clone(),
            to: id.clone(),
            scope: scope.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(project_start),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![closed.clone(), live.clone()],
                edges: vec![membership(&closed), membership(&live)],
                evict_file_paths: vec![],
            })
            .await
            .expect("seed both artifact memberships");

        closed.version = closed.version.close(project_end).unwrap();
        let closed_id = closed.core.id.clone();
        storage
            .apply(changeset_with(vec![closed]))
            .await
            .expect("close the first source without restating its membership");
        use futures::TryStreamExt;
        let members = hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(id.clone()),
            kinds: vec!["expresses".into()],
            ..Default::default()
        };
        let at_head = storage
            .edges(members.clone())
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        assert_eq!(at_head.len(), 1);
        assert_eq!(at_head[0].from, live.core.id);
        let history = storage
            .edges(hylla_model::EdgeQuery {
                from: Some(closed_id),
                snapshot: Some(hylla_model::SnapshotPredicate::AtOrBefore(project_end)),
                ..members
            })
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
        assert!(history[0].version.is_open(), "only the source closed");

        let mut retired = concept;
        retired.version = retired.version.close(concept_end).unwrap();
        let retire = || {
            storage.apply_cas(
                corpus(retired.clone()),
                concept_race_expectation(&id, concept_start, true),
            )
        };
        let err = retire()
            .await
            .expect_err("the live source blocks retirement");
        assert!(
            matches!(
                err,
                SqliteError::CasDrift {
                    id: ref concept_id,
                    cause: CasDriftCause::AnchorDrift,
                    ref detail,
                } if concept_id == &id && detail.ends_with(live.core.id.as_str())
            ),
            "the refusal must name the visible member, not the earlier closed member: {err:?}"
        );

        storage
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: scope.clone(),
                    id: live.core.id.clone(),
                    expected_snapshot: project_start,
                    expected_region_hash: live.core.locator.as_ref().unwrap().region_hash.clone(),
                },
            )])
            .await
            .expect("provisionally close the only published member");
        let provisional_retirement = retire().await;
        storage.abandon_working_band(&artifact()).await.unwrap();
        let restored = storage
            .edges(hylla_model::EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(live.core.id.clone()),
                to: Some(id.clone()),
                kinds: vec!["expresses".into()],
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        assert_eq!(
            restored.len(),
            1,
            "abandon restores the published membership"
        );
        assert!(
            matches!(
                provisional_retirement,
                Err(SqliteError::CasDrift {
                    cause: CasDriftCause::AnchorDrift,
                    ..
                })
            ),
            "retirement must not orphan a published membership after abandon: {provisional_retirement:?}"
        );
        storage
            .get_node(&Scope::Corpus, &id)
            .await
            .expect("published concept survives");

        live.version = live.version.close(project_end).unwrap();
        storage
            .apply(changeset_with(vec![live]))
            .await
            .expect("close the last visible source without restating its membership");
        retire().await.expect("no visible member blocks retirement");
        assert!(matches!(
            storage.get_node(&Scope::Corpus, &id).await,
            Err(SqliteError::NodeNotFound { .. })
        ));
    }

    /// Two independent real-SQLite handles start from the same exact live
    /// concept read. A membership write and zero-member corpus retirement that
    /// BOTH explicitly use `ConceptMutation` serialize so exactly one lands and
    /// durable state is never "retired + live member" or "live + missing
    /// successful member". Plain-submit caller wiring is outside this proof.
    #[tokio::test]
    async fn concept_cas_membership_vs_zero_member_prune_has_exactly_one_consistent_winner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("concept-submit-prune.db");
        let a = SqliteStorage::open_local_waiting(&path).await;
        a.ensure_schema().await.expect("ensure schema");
        let b = SqliteStorage::open_local_waiting(&path).await;
        let version = Snapshot::committed(1).expect("c1");
        let close_at = Snapshot::committed(2).expect("c2");
        let concept = race_concept(version);
        let concept_id = concept.core.id.clone();
        a.apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![concept.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("seed exact live concept");
        let source = node_at(version.value());
        let source_id = source.core.id.clone();
        let artifact_scope = source.core.scope.clone();
        a.apply(ChangeSet {
            scope: artifact_scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![source],
            edges: Vec::new(),
        })
        .await
        .expect("seed artifact member");

        let submit_cs = ChangeSet {
            scope: artifact_scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![Edge {
                from: source_id,
                to: concept_id.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some("expresses".into()),
                scope: artifact_scope,
                algo_provenance: "human-curated".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(version),
            }],
        };
        let mut retired = concept;
        retired.version = SnapshotWindow::open(version)
            .close(close_at)
            .expect("close concept");
        let prune_cs = ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![retired],
            edges: Vec::new(),
        };
        let barrier = Arc::new(Barrier::new(2));
        let submit_barrier = Arc::clone(&barrier);
        let prune_barrier = Arc::clone(&barrier);
        let submit = async {
            submit_barrier.wait().await;
            a.apply_cas(
                submit_cs,
                concept_race_expectation(&concept_id, version, false),
            )
            .await
        };
        let prune = async {
            prune_barrier.wait().await;
            b.apply_cas(
                prune_cs,
                concept_race_expectation(&concept_id, version, true),
            )
            .await
        };
        let (submit_result, prune_result) = tokio::join!(submit, prune);
        let submit_won = match (&submit_result, &prune_result) {
            (Ok(_), Err(SqliteError::CasDrift { .. })) => true,
            (Err(SqliteError::CasDrift { .. }), Ok(_)) => false,
            pair => panic!("expected one Ok + one CasDrift, got {pair:?}"),
        };

        let mut concept_rows = a
            .conn
            .query(
                &format!(
                    "SELECT COUNT(*) FROM nodes
                 WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
                   AND node_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [concept_id.as_str()],
            )
            .await
            .expect("concept state");
        let concept_live: i64 = concept_rows.next().await.unwrap().unwrap().get(0).unwrap();
        let mut membership_rows = a
            .conn
            .query(
                &format!(
                    "SELECT COUNT(*) FROM edges
                 WHERE to_id = ?1 AND edge_family = 'depends_on'
                   AND relation_kind = 'expresses' AND {open}",
                    open = open_sql("")
                ),
                [concept_id.as_str()],
            )
            .await
            .expect("membership state");
        let membership_live: i64 = membership_rows
            .next()
            .await
            .unwrap()
            .unwrap()
            .get(0)
            .unwrap();
        assert_eq!(
            (concept_live, membership_live),
            if submit_won { (1, 1) } else { (0, 0) },
            "durable state must be either live+member or retired+zero-member"
        );
    }

    #[tokio::test]
    async fn initialize_content_expected_state_mismatch_rejects_without_writes() {
        let blank_store = store().await;
        blank_store
            .apply(initialize_changeset(" \t"))
            .await
            .expect("seed blank");
        let err = blank_store
            .apply_cas(
                initialize_changeset("must not land"),
                initialize_expectation(InitializeContentExpected::Missing),
            )
            .await
            .expect_err("Missing expectation must reject an existing blank row");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        let blank_head = blank_store
            .get_node(&Scope::Corpus, &initialize_id())
            .await
            .expect("blank survives");
        assert_eq!(blank_head.core.content.as_deref(), Some(" \t"));

        let missing_store = store().await;
        let err = missing_store
            .apply_cas(
                initialize_changeset("must not mint"),
                initialize_expectation(InitializeContentExpected::Blank),
            )
            .await
            .expect_err("Blank expectation must reject physical absence");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        let mut rows = missing_store
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE node_id = ?1",
                [initialize_id().as_str()],
            )
            .await
            .expect("count");
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            0,
            "mismatched Blank expectation minted nothing"
        );
    }

    #[tokio::test]
    async fn initialize_content_blank_rejects_stale_version_lineage_without_writes() {
        let storage = store().await;
        storage
            .apply(initialize_changeset(" \t"))
            .await
            .expect("seed blank v1");
        let mut blank_v2 = initialize_node("\n ");
        blank_v2.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![blank_v2],
                edges: Vec::new(),
            })
            .await
            .expect("advance blank lineage to v2");
        let before = initialize_physical_rows(&storage).await;

        let mut attempted = initialize_node("must not land");
        attempted.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        let err = storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![attempted],
                    edges: Vec::new(),
                },
                initialize_expectation_at(
                    InitializeContentExpected::Blank,
                    Snapshot::committed(1).unwrap(),
                ),
            )
            .await
            .expect_err("blank v1 expectation must reject blank v2");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        assert_eq!(
            initialize_physical_rows(&storage).await,
            before,
            "stale blank lineage reject must alter no physical row bytes"
        );
    }

    #[tokio::test]
    async fn initialize_content_blank_heals_later_open_lineage_with_closed_history_in_place() {
        let storage = store().await;
        storage
            .apply(initialize_changeset("first blank"))
            .await
            .expect("seed blank v1");

        let enrichment = Enrichment {
            algo_provenance: "summary@test".into(),
            algo_version: "v2".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 3,
            status: EnrichmentStatus::Enriched,
            summary: "v2 enrichment".to_string(),
        };
        let mut blank_v2 = initialize_node(" \n");
        blank_v2.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        blank_v2.enrichment = Some(enrichment.clone());
        blank_v2.core.veracity = Some(0.625);
        blank_v2.core.embedding_rejected = true;
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![blank_v2],
                edges: Vec::new(),
            })
            .await
            .expect("advance blank lineage to v2");
        let before = initialize_physical_rows(&storage).await;
        assert_eq!(before.len(), 2, "closed v1 plus open v2");

        let mut healed = initialize_node("grounded content");
        healed.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        storage
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![healed],
                    edges: Vec::new(),
                },
                initialize_expectation_at(
                    InitializeContentExpected::Blank,
                    Snapshot::committed(2).unwrap(),
                ),
            )
            .await
            .expect("heal exact blank v2 lineage");

        let after = initialize_physical_rows(&storage).await;
        assert_eq!(after.len(), 2, "heal remints no history row");
        assert_eq!(after[0], before[0], "closed v1 bytes remain unchanged");
        assert_eq!(after[1].0, Snapshot::committed(2).unwrap().value());
        assert_eq!(after[1].1, None, "v2 remains the sole open row");
        assert_eq!(after[1].4.as_deref(), Some("grounded content"));
        let head = storage
            .get_node(&Scope::Corpus, &initialize_id())
            .await
            .expect("healed head");
        assert_eq!(head.version.snapshot_start, Snapshot::committed(2).unwrap());
        assert_eq!(head.enrichment, Some(enrichment));
        assert_eq!(head.core.veracity, Some(0.625));
        assert!(head.core.embedding_rejected);
    }

    #[tokio::test]
    async fn initialize_content_missing_rejects_closed_history_without_reopening() {
        let storage = store().await;
        let mut closed = initialize_node("closed history");
        closed.version = SnapshotWindow::open(Snapshot::committed(1).unwrap())
            .close(Snapshot::committed(2).unwrap())
            .expect("closed history window");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![closed],
                edges: Vec::new(),
            })
            .await
            .expect("seed closed history only");
        let before = initialize_physical_rows(&storage).await;
        assert_eq!(before.len(), 1);
        assert!(before[0].1.is_some(), "seed has no open row");

        let err = storage
            .apply_cas(
                initialize_changeset("must not reopen"),
                initialize_expectation(InitializeContentExpected::Missing),
            )
            .await
            .expect_err("Missing must reject physical closed history");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        assert_eq!(
            initialize_physical_rows(&storage).await,
            before,
            "closed history must remain byte-identical and closed"
        );
    }

    #[tokio::test]
    async fn initialize_content_rejects_working_or_preclosed_payload_without_writes() {
        let working_store = store().await;
        let mut working = initialize_node("working payload");
        working.version =
            SnapshotWindow::open(Snapshot::new(Snapshot::committed(1).unwrap().value() + 1));
        let err = working_store
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![working],
                    edges: Vec::new(),
                },
                initialize_expectation(InitializeContentExpected::Missing),
            )
            .await
            .expect_err("working payload must reject");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        let preclosed_store = store().await;
        let mut preclosed = initialize_node("preclosed payload");
        preclosed.version = SnapshotWindow::open(Snapshot::committed(1).unwrap())
            .close(Snapshot::committed(2).unwrap())
            .expect("valid closed window");
        let err = preclosed_store
            .apply_cas(
                ChangeSet {
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![preclosed],
                    edges: Vec::new(),
                },
                initialize_expectation(InitializeContentExpected::Missing),
            )
            .await
            .expect_err("preclosed payload must reject");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        for storage in [&working_store, &preclosed_store] {
            let mut rows = storage
                .conn
                .query(
                    "SELECT COUNT(*) FROM nodes WHERE node_id = ?1",
                    [initialize_id().as_str()],
                )
                .await
                .expect("count");
            assert_eq!(
                rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
                0,
                "invalid payload performed zero writes"
            );
        }
    }

    async fn open_row(storage: &SqliteStorage) -> Node {
        storage
            .get_node(&Scope::Artifact(artifact()), &located_id())
            .await
            .expect("located node present")
    }

    async fn total_rows(storage: &SqliteStorage) -> i64 {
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
        assert_eq!(head.version.snapshot_start, Snapshot::new(2));
        assert_eq!(
            head.core.locator.unwrap().region_hash.as_str(),
            REGION_B,
            "HEAD carries the post-CAS region_hash"
        );
    }

    /// A committed Structural CAS is a durable re-ingest and closes the
    /// evicted node's vector in the same transaction at the exact close
    /// snapshot.
    #[tokio::test]
    async fn committed_structural_cas_closes_evicted_embedding_window() {
        let storage = vector_store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let mut victim = located_node_seg("victim", c1.value(), REGION_A);
        victim.core.locator.as_mut().expect("locator").file_path = "src/victim.rs".into();
        storage
            .apply(changeset_with(vec![
                located_node(c1.value(), REGION_A),
                victim.clone(),
            ]))
            .await
            .expect("seed anchor and victim");
        storage
            .upsert_node_embedding(&Scope::Artifact(artifact()), &victim.core.id, c1, &[1.0; 8])
            .await
            .expect("seed victim vector");

        let committed_reingest = ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec!["src/victim.rs".into()],
            nodes: vec![located_node(c2.value(), REGION_B)],
            edges: Vec::new(),
        };
        storage
            .apply_cas(committed_reingest, expectation(c1.value(), REGION_A))
            .await
            .expect("committed structural CAS");
        assert_eq!(
            embedding_windows(&storage, &victim.core.id).await,
            vec![(c1.value(), Some(c2.value()))]
        );
    }

    /// A working-band Structural CAS is a GDD overlay. Its reversible graph
    /// eviction must not close durable vector history; promote/reconcile owns
    /// the working-band lifecycle.
    #[tokio::test]
    async fn working_structural_cas_does_not_close_evicted_embedding_window() {
        let storage = vector_store().await;
        let c1 = Snapshot::committed(1).expect("c1");
        let working = Snapshot::working(1, 1).expect("working");
        let mut victim = located_node_seg("victim", c1.value(), REGION_A);
        victim.core.locator.as_mut().expect("locator").file_path = "src/victim.rs".into();
        storage
            .apply(changeset_with(vec![
                located_node(c1.value(), REGION_A),
                victim.clone(),
            ]))
            .await
            .expect("seed anchor and victim");
        storage
            .upsert_node_embedding(&Scope::Artifact(artifact()), &victim.core.id, c1, &[1.0; 8])
            .await
            .expect("seed victim vector");

        let working_reingest = ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec!["src/victim.rs".into()],
            nodes: vec![located_node(working.value(), REGION_B)],
            edges: Vec::new(),
        };
        storage
            .apply_cas(working_reingest, expectation(c1.value(), REGION_A))
            .await
            .expect("working structural CAS");
        assert_eq!(
            embedding_windows(&storage, &victim.core.id).await,
            vec![(c1.value(), None)],
            "GDD working-band eviction leaves durable vector history open"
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
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // Not orphaned: HEAD is still the concurrent v2/B write, and no v3 row
        // was created — exactly two rows total (closed v1 + open v2).
        let head = open_row(&storage).await;
        assert_eq!(head.version.snapshot_start, Snapshot::new(2));
        assert_eq!(head.core.locator.unwrap().region_hash.as_str(), REGION_B);
        assert_eq!(
            total_rows(&storage).await,
            2,
            "the rejected CAS wrote zero rows"
        );
    }

    /// ABA is closed by `snapshot_start`, not the content hash: content
    /// A→B→A restores the ORIGINAL `region_hash`, yet the stale expectation is
    /// still rejected because every mutation bumped `snapshot_start`.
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
        // snapshot_start (1 vs 3) differs — the arm that catches ABA.
        let err = storage
            .apply_cas(
                changeset_with(vec![located_node(4, REGION_B)]),
                expectation(1, REGION_A),
            )
            .await
            .expect_err("ABA must be rejected via version_start");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        assert_eq!(
            open_row(&storage).await.version.snapshot_start,
            Snapshot::new(3),
            "HEAD untouched by the rejected ABA CAS"
        );
    }

    /// The `region_hash` arm: same `snapshot_start`, different content anchor →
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
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        assert_eq!(
            open_row(&storage).await.version.snapshot_start,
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
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
    }

    // --- W11-5c ruling 1: CAS-door session-band + artifact-scope authority -----

    /// A `Structural` CAS expectation on `seg` anchored at `open_start` /
    /// `REGION_A` — the pre-edit open row the gate must still find.
    fn seg_expectation(seg: &str, open_start: i64) -> CasExpectation {
        CasExpectation {
            node_id: NodeIdBuilder::new(&artifact()).segment(seg).build(),
            expected_snapshot_start: Snapshot::new(open_start),
            intent: CasIntent::Structural {
                expected_region_hash: hylla_model::HashHex::parse(REGION_A).unwrap(),
            },
        }
    }

    /// W11-5c ruling 1 (session-band arm, P3 RETIRED band): after HEAD advanced to
    /// band 2 (`A@committed(1)` + `B@committed(2)`), a Structural CAS minting `A`'s
    /// working row at the RETIRED band 1 is un-promotable — its `committed(2)`
    /// mapping already exists — so the CAS door MUST reject it LOUD, zero writes,
    /// exactly as the `advance_working_set` open gate does. Deleting the in-txn
    /// session-band check ships this green (the mint would land at band 1).
    #[tokio::test]
    async fn structural_cas_rejects_a_retired_working_band() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node_seg(
                "a",
                Snapshot::committed(1).unwrap().value(),
                REGION_A,
            )]))
            .await
            .expect("seed A@committed(1)");
        storage
            .apply(changeset_with(vec![located_node_seg(
                "b",
                Snapshot::committed(2).unwrap().value(),
                REGION_A,
            )]))
            .await
            .expect("seed B@committed(2) ⇒ artifact head band 2");

        let committed1 = Snapshot::committed(1).unwrap().value();
        let retired = Snapshot::working(1, 1).unwrap().value(); // band 1, retired
        let err = storage
            .apply_cas(
                changeset_with(vec![located_node_seg("a", retired, REGION_A)]),
                seg_expectation("a", committed1),
            )
            .await
            .expect_err("retired-band Structural CAS must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        // Zero writes: A's HEAD is still the untouched committed(1) row.
        let head = storage
            .get_node(
                &Scope::Artifact(artifact()),
                &NodeIdBuilder::new(&artifact()).segment("a").build(),
            )
            .await
            .expect("A present");
        assert_eq!(head.version.snapshot_start, Snapshot::committed(1).unwrap());
    }

    /// W11-5c ruling 1 (session-band arm, P7 LEAPFROG band): with HEAD at band 1
    /// (`A@committed(1)`), a Structural CAS minting `A` at band 100 leapfrogs the
    /// session band and would commit a phantom future — rejected LOUD. Deleting the
    /// in-txn session-band check ships this green.
    #[tokio::test]
    async fn structural_cas_rejects_a_leapfrog_working_band() {
        let storage = store().await;
        let committed1 = Snapshot::committed(1).unwrap().value();
        storage
            .apply(changeset_with(vec![located_node_seg(
                "a", committed1, REGION_A,
            )]))
            .await
            .expect("seed A@committed(1) ⇒ head band 1");

        let leapfrog = Snapshot::working(100, 1).unwrap().value(); // band 100
        let err = storage
            .apply_cas(
                changeset_with(vec![located_node_seg("a", leapfrog, REGION_A)]),
                seg_expectation("a", committed1),
            )
            .await
            .expect_err("leapfrog-band Structural CAS must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
    }

    /// W11-5c ruling 1 (scope arm): a Structural CAS minting a GDD working-band
    /// NODE at CORPUS scope is illegal regardless of band — corpus has no session,
    /// so the write would strand reconcile residue no promote can reach. Seeded so
    /// the gate + the session-band arm BOTH pass (`C@committed(1)` corpus ⇒ head
    /// band 1, mint at the matching band 1): only the pre-txn scope reject stands
    /// between it and a successful write, so deleting that reject ships this green.
    #[tokio::test]
    async fn structural_cas_rejects_a_corpus_scope_working_band() {
        let storage = store().await;
        let committed1 = Snapshot::committed(1).unwrap().value();
        // AF8 (D2): a Corpus-scoped node's id must live under the corpus-concept
        // namespace — build seed/mint/expectation under it so the probe exercises
        // the CAS-door SCOPE reject, not a NodeCore field-validation fault.
        let corpus_c = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("c")
            .build();
        let mut seed = located_node_seg("c", committed1, REGION_A);
        seed.core.scope = Scope::Corpus;
        seed.core.id = corpus_c.clone();
        let seed_cs = ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![seed],
            edges: Vec::new(),
        };
        storage
            .apply(seed_cs)
            .await
            .expect("seed C@committed(1) corpus");

        let mut mint = located_node_seg("c", Snapshot::working(1, 1).unwrap().value(), REGION_A);
        mint.core.scope = Scope::Corpus;
        mint.core.id = corpus_c.clone();
        let mint_cs = ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![mint],
            edges: Vec::new(),
        };
        let expectation = CasExpectation {
            node_id: corpus_c.clone(),
            expected_snapshot_start: Snapshot::new(committed1),
            intent: CasIntent::Structural {
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            },
        };
        let err = storage
            .apply_cas(mint_cs, expectation)
            .await
            .expect_err("corpus-scope working-band Structural CAS must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
    }

    /// W11-5d ruling 2 (executed PROBE-X): a SELF-ADVANCING Structural batch —
    /// `[X@committed(5), A@working(1,1)]` in ONE atomic CAS anchored on `A` — must
    /// be rejected LOUD, zero writes. The session-band arm compares `A`'s band
    /// against the PRE-write head (band 1, so `A@working(1,1)` passes), but the
    /// batch's OWN `X@committed(5)` would advance head to band 5 in the same write,
    /// stranding `A` at a now-retired band reconcile silently sweeps. Head-advancing
    /// committed writes and working mints never share one Structural batch.
    /// Pre-fix the letter of the session-band rule held and the batch landed.
    #[tokio::test]
    async fn structural_cas_rejects_a_self_advancing_committed_row() {
        let storage = store().await;
        let committed1 = Snapshot::committed(1).unwrap().value();
        storage
            .apply(changeset_with(vec![located_node_seg(
                "a", committed1, REGION_A,
            )]))
            .await
            .expect("seed A@committed(1) ⇒ head band 1");

        let x_committed5 = Snapshot::committed(5).unwrap().value();
        let a_working = Snapshot::working(1, 1).unwrap().value(); // band 1 == pre-write head
        let err = storage
            .apply_cas(
                changeset_with(vec![
                    located_node_seg("x", x_committed5, REGION_A),
                    located_node_seg("a", a_working, REGION_A),
                ]),
                seg_expectation("a", committed1),
            )
            .await
            .expect_err("a self-advancing Structural batch must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
        // Zero writes: X absent, A's HEAD still the untouched committed(1) row.
        let scope = Scope::Artifact(artifact());
        let x_absent = storage
            .get_node(
                &scope,
                &NodeIdBuilder::new(&artifact()).segment("x").build(),
            )
            .await;
        assert!(
            matches!(x_absent, Err(SqliteError::NodeNotFound { .. })),
            "X never written: {x_absent:?}"
        );
        let a_head = storage
            .get_node(
                &scope,
                &NodeIdBuilder::new(&artifact()).segment("a").build(),
            )
            .await
            .expect("A present");
        assert_eq!(
            a_head.version.snapshot_start,
            Snapshot::committed(1).unwrap()
        );

        // FOLLOW-UP: the SAME work split into two calls behaves
        // correctly. First the committed apply advances head to band 5; then the
        // session-band authority ENFORCES that the working mint land at band 5 — a
        // band-1 mint is now retired (rejected), a band-5 mint lands.
        storage
            .apply(changeset_with(vec![located_node_seg(
                "x",
                x_committed5,
                REGION_A,
            )]))
            .await
            .expect("committed X advances head to band 5");
        let retired = storage
            .apply_cas(
                changeset_with(vec![located_node_seg("a", a_working, REGION_A)]),
                seg_expectation("a", committed1),
            )
            .await
            .expect_err("band-1 mint is retired once head is band 5");
        assert!(
            matches!(retired, SqliteError::CasDrift { .. }),
            "{retired:?}"
        );
        let a_at_band5 = Snapshot::working(5, 1).unwrap().value();
        storage
            .apply_cas(
                changeset_with(vec![located_node_seg("a", a_at_band5, REGION_A)]),
                seg_expectation("a", committed1),
            )
            .await
            .expect("the working mint at the session band 5 lands");
        let a_head = storage
            .get_node(
                &scope,
                &NodeIdBuilder::new(&artifact()).segment("a").build(),
            )
            .await
            .expect("A present at working band 5");
        assert_eq!(
            a_head.version.snapshot_start,
            Snapshot::working(5, 1).unwrap()
        );
    }

    /// W11-5e MAJOR **sol_b — EVICTION LOSS via a working-END-only
    /// carrier**. A `Structural` CAS whose anchored node opens committed but
    /// CLOSES into the working band keeps `batch_version` (the MAX over
    /// version_STARTS only) COMMITTED, so the batch's `evict_file_paths` closes an
    /// UNRELATED committed node at a `% SCALE == 0` end no reconcile/abandon reopen
    /// arm can restore — permanent silent loss (a legit working edit closes evict
    /// targets at a working end the sweep CAN reopen; the committed start subverts
    /// that). The pre-closed-working-end door reject kills it: LOUD `CasDrift`,
    /// ZERO writes, the victim stays live at HEAD. Deleting
    /// `reject_structural_pre_closed_working_end` ships the loss (the victim is
    /// evicted at a committed end, unrecoverable).
    #[tokio::test]
    async fn structural_cas_rejects_a_working_end_carrier_that_would_evict_committed_content() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());

        // Unrelated committed content on a DISTINCT file path (so the evict below
        // targets only it, never the edited node).
        let mut victim =
            located_node_seg("victim", Snapshot::committed(1).unwrap().value(), REGION_B);
        victim.core.locator.as_mut().unwrap().file_path = "src/victim.rs".into();
        storage
            .apply(changeset_with(vec![victim]))
            .await
            .expect("seed victim@committed(1) live on src/victim.rs");

        // The edited node holds the artifact head at band 2 (the session band).
        let committed2 = Snapshot::committed(2).unwrap().value();
        storage
            .apply(changeset_with(vec![located_node_seg(
                "located", committed2, REGION_A,
            )]))
            .await
            .expect("seed located@committed(2) ⇒ head band 2");

        // The carrier: located opens committed(2) (== stored head, in-place) and
        // CLOSES into the working band at band 2, PLUS an unrelated eviction. Its
        // committed START keeps batch_version committed(2), so the evict would
        // close the victim at committed(2) — invisible to every reopen arm.
        let working2 = Snapshot::working(2, 1).unwrap().value();
        let mut carrier = located_node_seg("located", committed2, REGION_A);
        carrier.version = SnapshotWindow::open(Snapshot::new(committed2))
            .close(Snapshot::new(working2))
            .expect("close located into the working band");
        let mut cs = changeset_with(vec![carrier]);
        cs.evict_file_paths.push("src/victim.rs".into());

        let err = storage
            .apply_cas(cs, expectation(committed2, REGION_A))
            .await
            .expect_err("a working-END-only carrier must be rejected at the door");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // ZERO writes: the victim is STILL live at HEAD (pre-fix it was evicted at
        // a committed end no reconcile could reopen — permanent loss).
        let victim_id = NodeIdBuilder::new(&artifact()).segment("victim").build();
        let victim_head = storage
            .get_node(&scope, &victim_id)
            .await
            .expect("victim still live at HEAD — the whole CAS was rejected");
        assert_eq!(
            victim_head.version.snapshot_start,
            Snapshot::committed(1).unwrap()
        );
        assert_eq!(
            victim_head.version.snapshot_end, None,
            "victim window still OPEN"
        );

        // The edited node is untouched too (still open at committed(2)).
        let located_head = storage
            .get_node(&scope, &located_id())
            .await
            .expect("located present");
        assert_eq!(
            located_head.version.snapshot_start,
            Snapshot::committed(2).unwrap()
        );
        assert_eq!(located_head.version.snapshot_end, None);

        // A reconcile pass finds nothing to reopen — the loss never happened.
        let rc = storage
            .reconcile_working_band(&artifact(), 2)
            .await
            .expect("reconcile");
        assert_eq!(rc.committed_rows_reopened, 0);
    }

    /// W11-5e MAJOR **sol_d — RESURRECTION via same-PK upsert**. A
    /// `Structural` CAS batch pairs a legit working OPEN (the anchored edit) with
    /// a SIBLING row at a CLOSED committed deletion's `snapshot_start` carrying a
    /// working-band `snapshot_end`: the `ON CONFLICT (…, snapshot_start) DO UPDATE
    /// SET snapshot_end` upsert REWRITES the deletion evidence (a committed close)
    /// into the working band, so the next reconcile RESURRECTS the
    /// committed-deleted identity (the guard defeated by evidence destruction, not
    /// predicate bypass). The door reject kills it: LOUD `CasDrift`, ZERO writes,
    /// the deletion evidence intact, reconcile reopens nothing. Deleting the guard
    /// ships the resurrection.
    #[tokio::test]
    async fn structural_cas_rejects_a_working_end_that_would_rewrite_a_committed_deletion() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());

        // The edited node holds the artifact head at band 1 (the session band).
        let committed1 = Snapshot::committed(1).unwrap().value();
        storage
            .apply(changeset_with(vec![located_node_seg(
                "located", committed1, REGION_A,
            )]))
            .await
            .expect("seed located@committed(1) ⇒ head band 1");

        // A committed-DELETED sibling: a pre-closed committed window
        // [committed(1), committed(2)) with NO open row — the deletion evidence
        // sol_d attacks.
        let committed2 = Snapshot::committed(2).unwrap().value();
        let mut deleted = located_node_seg("gone", committed1, REGION_B);
        deleted.version = SnapshotWindow::open(Snapshot::new(committed1))
            .close(Snapshot::new(committed2))
            .expect("pre-closed committed deletion");
        deleted.core.locator.as_mut().unwrap().file_path = "src/gone.rs".into();
        storage
            .apply(changeset_with(vec![deleted]))
            .await
            .expect("seed the committed deletion [committed(1), committed(2))");

        // The malicious batch: located working OPEN at band 1 (the legit-looking
        // anchored edit) + the sibling `gone` at snapshot_start committed(1) closed
        // INTO the working band. The same-PK upsert rewrites `gone`'s committed(2)
        // deletion end into working(1,1) — evidence destroyed.
        let working1 = Snapshot::working(1, 1).unwrap().value();
        let edit = located_node_seg("located", working1, REGION_A);
        let mut sibling = located_node_seg("gone", committed1, REGION_B);
        sibling.version = SnapshotWindow::open(Snapshot::new(committed1))
            .close(Snapshot::new(working1))
            .expect("close gone into the working band");
        sibling.core.locator.as_mut().unwrap().file_path = "src/gone.rs".into();
        let cs = changeset_with(vec![edit, sibling]);

        let err = storage
            .apply_cas(cs, expectation(committed1, REGION_A))
            .await
            .expect_err("a working-END sibling rewriting a committed deletion must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // ZERO writes: the deletion evidence is INTACT — `gone`'s closed row still
        // ends at committed(2), NOT the working band (pre-fix it was rewritten).
        let gone_id = NodeIdBuilder::new(&artifact()).segment("gone").build();
        let gone_end: i64 = {
            let mut rows = storage
                .conn
                .query(
                    "SELECT snapshot_end FROM nodes WHERE node_id = ?1 AND snapshot_start = ?2",
                    (gone_id.as_str(), committed1),
                )
                .await
                .expect("query gone row");
            rows.next().await.unwrap().unwrap().get(0).unwrap()
        };
        assert_eq!(
            gone_end, committed2,
            "the committed deletion end is unrewritten"
        );

        // The edited node never moved into the working band either.
        let located_head = storage
            .get_node(&scope, &located_id())
            .await
            .expect("located present");
        assert_eq!(
            located_head.version.snapshot_start,
            Snapshot::committed(1).unwrap()
        );

        // And reconcile resurrects NOTHING — the deletion evidence survived, so the
        // committed-deleted identity stays deleted.
        let rc = storage
            .reconcile_working_band(&artifact(), 1)
            .await
            .expect("reconcile");
        assert_eq!(rc.committed_rows_reopened, 0, "no resurrection");
    }

    /// G5 regression (enrichment-in-place × graph-leg CAS): a concurrent
    /// `hylla_submit_summary` writes enrichment IN PLACE at the same
    /// `snapshot_start` — invisible to the CAS gate. The same-transaction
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
        // `hylla-enrich` submit_one does: same snapshot_start, window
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
        // (snapshot_start and region_hash unchanged by the submit).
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
            assert_eq!(head.version.snapshot_start, Snapshot::new(2));
            assert_eq!(
                head.enrichment.as_ref().map(|e| e.summary.as_str()),
                Some(summary),
                "{segment}: the concurrent submit survives the structural CAS batch"
            );
        }
    }

    /// A GDD session advanced the submit target into the working band BETWEEN
    /// the enrichment agent's pinned read and its submit, so the pinned read
    /// still resolves the committed row — now CLOSED at the working snapshot —
    /// and `submit_summary` puts that row into the batch verbatim. The refusal
    /// must be the clobber producer's `CasDrift`: the agent holds no session
    /// authority, so a remedy-free `WorkingBandApply` leaves it nothing to do
    /// and reaches it as an untagged catch-all.
    ///
    /// The offending bound here is `snapshot_end`, and the detail names a schema
    /// column its reader will go and query — so labelling this offender
    /// `snapshot_start` points at a row that is fine.
    #[tokio::test]
    async fn enrichment_submit_payload_clobber_names_the_colliding_window_end() {
        use std::num::NonZeroU32;

        use hylla_model::query::{NodeQuery, SnapshotPredicate};
        use hylla_storage::traits::WorkingAdvance;

        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let committed = Snapshot::committed(1).unwrap();
        storage
            .apply(changeset_with(vec![located_node(
                committed.value(),
                REGION_A,
            )]))
            .await
            .expect("seed the committed target");

        let report = storage
            .advance_working(WorkingAdvance {
                node: located_node(committed.value(), REGION_A),
                expected_snapshot: committed,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit into the working band");
        let working = report.new_snapshot;

        // The agent's pinned read, through the same production reader
        // `read_node_at` drains: the committed row, closed at `working`.
        let page = storage
            .nodes_page(
                NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(SnapshotPredicate::at(committed)),
                    ..Default::default()
                },
                NonZeroU32::new(16).expect("non-zero"),
                None,
            )
            .await
            .expect("pinned read");
        let mut pinned = page
            .items
            .into_iter()
            .find(|node| node.core.id == located_id() && !node.version.snapshot_start.is_working())
            .expect("the pinned committed row still resolves");
        assert_eq!(
            pinned.version.snapshot_end,
            Some(working),
            "the pinned row carries the working close the submit will resubmit"
        );

        let expected_content_fingerprint = pinned.core.content_fingerprint();
        pinned.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a grounded summary".into(),
        });

        let err = storage
            .apply_cas(
                changeset_with(vec![pinned]),
                CasExpectation {
                    node_id: located_id(),
                    expected_snapshot_start: committed,
                    intent: CasIntent::EnrichmentSubmit {
                        expected_content_fingerprint,
                        expected_prior_enrichment: None,
                        children: BTreeMap::new(),
                        dependencies: BTreeMap::new(),
                    },
                },
            )
            .await
            .expect_err("a working-stamped submit payload must fail loud");

        let SqliteError::CasDrift { detail, .. } = &err else {
            panic!("the clobber producer's typed CasDrift, got {err:?}");
        };
        assert!(
            detail.contains("To proceed:"),
            "the refusal carries the remedy marker, got {detail}"
        );
        assert!(
            detail.contains(&ClobberRemedy::EnrichmentSubmit.to_string()),
            "the refusal carries the EnrichmentSubmit remedy, got {detail}"
        );
        assert!(
            detail.contains(&format!("{} {}", WindowBound::End, working.value())),
            "the refusal names the END that collided, got {detail}"
        );
        assert!(
            !detail.contains(&WindowBound::Start.to_string()),
            "the bound that did not collide must not be named, got {detail}"
        );
    }

    /// Wt1 fix-round (lost-update): a `veracity` written IN PLACE at the same
    /// `snapshot_start` is invisible to the CAS gate exactly like an enrichment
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

        // Concurrent veracity writes land IN PLACE at v1 (same snapshot_start /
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
            assert_eq!(head.version.snapshot_start, Snapshot::new(2));
            assert_eq!(
                head.core.veracity,
                Some(veracity),
                "{segment}: the concurrent veracity write survives the structural CAS batch"
            );
        }
    }

    /// E4C-0 (lost-update): an `embedding_rejected = true` written IN PLACE by a
    /// concurrent embed pass at the same `snapshot_start` is invisible to the CAS
    /// gate exactly like an enrichment/veracity submit. The same-transaction
    /// graft must carry it into the structural batch (built from a STALE
    /// `embedding_rejected = false` read) so HEAD never silently REVERTS the
    /// queryable reject.
    #[tokio::test]
    async fn apply_cas_grafts_a_concurrent_in_place_embedding_rejected_write() {
        let storage = store().await;

        // A (edited) + B (sibling) open at v1 — the state the GDD edit READ,
        // both with the default `embedding_rejected = false`.
        let a_v1 = located_node_seg("located", 1, REGION_A);
        let b_v1 = located_node_seg("sibling", 1, REGION_B);
        storage
            .apply(changeset_with(vec![a_v1.clone(), b_v1.clone()]))
            .await
            .expect("seed A + B at v1");

        // Concurrent embed pass flags BOTH over-cap IN PLACE at v1 (same
        // snapshot_start / region_hash) AFTER the edit's read but BEFORE its CAS.
        let mut a_rej = a_v1.clone();
        a_rej.core.embedding_rejected = true;
        let mut b_rej = b_v1.clone();
        b_rej.core.embedding_rejected = true;
        storage
            .apply(changeset_with(vec![a_rej, b_rej]))
            .await
            .expect("in-place embedding_rejected writes at v1");

        // Structural batch built from the STALE read: embedding_rejected = false
        // on both (located_node_seg default). The gate on A still matches.
        let report = storage
            .apply_cas(
                changeset_with(vec![
                    located_node_seg("located", 2, REGION_B),
                    located_node_seg("sibling", 2, REGION_B),
                ]),
                expectation(1, REGION_A),
            )
            .await
            .expect("CAS gate passes — the in-place embed-reject is invisible to it");
        assert_eq!(report.windows_closed, 2);

        // HEAD (v2) retains BOTH grafted flags — never a silent revert to false.
        let scope = Scope::Artifact(artifact());
        for segment in ["located", "sibling"] {
            let id = NodeIdBuilder::new(&artifact()).segment(segment).build();
            let head = storage.get_node(&scope, &id).await.expect("HEAD row");
            assert_eq!(head.version.snapshot_start, Snapshot::new(2));
            assert!(
                head.core.embedding_rejected,
                "{segment}: the concurrent embed-reject survives the structural CAS batch"
            );
        }
    }

    /// A [`CasExpectation`] for the LOCATOR-LESS `node_at` identity ("thing") —
    /// the docload.rs paper-root shape a veracity write targets — under a
    /// chosen [`CasIntent`]. `expected_snapshot_start` is consulted only under
    /// `Structural`; a `VeracityWrite` carries per-node versions in its anchors.
    fn paper_expectation(snapshot_start: i64, intent: CasIntent) -> CasExpectation {
        CasExpectation {
            node_id: NodeIdBuilder::new(&artifact()).segment("thing").build(),
            expected_snapshot_start: Snapshot::new(snapshot_start),
            intent,
        }
    }

    /// The stable [`hylla_model::content_fingerprint`] of the `node_at`/"thing"
    /// paper root (content/locator-less, so version-independent) — the
    /// content anchor a `VeracityWrite` expectation carries.
    fn paper_hash() -> hylla_model::HashHex {
        node_at(1).core.content_fingerprint()
    }

    /// A single-paper [`CasIntent::VeracityWrite`] whose one anchor is the "thing"
    /// paper root at `snapshot_start` + [`paper_hash`] — the common
    /// retraction-pipeline shape (per-node map, one entry).
    fn veracity_intent(snapshot_start: i64) -> CasIntent {
        let mut anchors = BTreeMap::new();
        anchors.insert(
            NodeIdBuilder::new(&artifact()).segment("thing").build(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(snapshot_start),
                expected_content_hash: paper_hash(),
            },
        );
        CasIntent::VeracityWrite { anchors }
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

    /// ACCEPTANCE (Wt2c2c): the external-fact pipeline CAS-writes a paper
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
                paper_expectation(1, veracity_intent(1)),
            )
            .await
            .expect_err("stale veracity CAS must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // HEAD untouched: still the concurrent v2 write, no v3 row minted.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(2));
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");

        // Retry off a FRESH read (open row is v2): the veracity write lands.
        let mut fresh = node_at(3);
        fresh.core.veracity = Some(0.0);
        let report = storage
            .apply_cas(
                changeset_with(vec![fresh]),
                paper_expectation(2, veracity_intent(2)),
            )
            .await
            .expect("fresh veracity CAS lands");
        assert_eq!(report.windows_closed, 1, "the v2 window closed");

        let head = storage
            .get_node(&scope, &id)
            .await
            .expect("HEAD after veracity write");
        assert_eq!(head.version.snapshot_start, Snapshot::new(3));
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
    /// `snapshot_start` alone. A snapshot_start mismatch is still LOUD under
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

        // Structural intent has no anchor for a locator-less node → CasDrift
        // (the open row carries no locator to match the region against).
        let err = storage
            .apply_cas(
                changeset_with(vec![node_at(2)]),
                paper_expectation(
                    1,
                    CasIntent::Structural {
                        expected_region_hash: hylla_model::HashHex::parse(REGION_A).unwrap(),
                    },
                ),
            )
            .await
            .expect_err("structural CAS on a locator-less node has no region anchor");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // VeracityWrite intent gates on snapshot_start ALONE → the same node lands.
        let mut verac = node_at(2);
        verac.core.veracity = Some(0.7);
        let report = storage
            .apply_cas(
                changeset_with(vec![verac]),
                paper_expectation(1, veracity_intent(1)),
            )
            .await
            .expect("veracity CAS gates on version_start alone");
        assert_eq!(report.windows_closed, 1);
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.core.veracity, Some(0.7));

        // A snapshot_start mismatch under veracity intent is STILL LOUD CasDrift
        // (open row is v2, expectation names v1).
        let err = storage
            .apply_cas(
                changeset_with(vec![node_at(3)]),
                paper_expectation(1, veracity_intent(1)),
            )
            .await
            .expect_err("stale version_start under veracity intent must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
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
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");
    }

    /// A locator-less paper root under `segment`, for multi-paper VeracityWrite
    /// batches (docload.rs root shape — no locator, `veracity` unset).
    fn paper_node(segment: &str, snapshot_start: i64) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact),
                kind: "doc.Paper".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot_start)),
            enrichment: None,
            position: None,
        }
    }

    /// AF7(h) in-txn TOCTOU close: the wire's phase-1 `is_working()` check and the
    /// CAS gate are separate reads, so a concurrent `advance_working` can move a
    /// paper root into a GDD working band between them; the version anchor matches
    /// by EQUALITY, so a working open-row start equal to the anchor would pass and
    /// CLOSE a live working row into the committed band. The adapter must reject the
    /// working open row IN-TXN. Seeded raw (guard bypassed) to construct the
    /// working-band open row the concurrent editor would have left.
    #[tokio::test]
    async fn veracity_cas_rejects_a_working_band_open_row() {
        let storage = store().await;
        let id = NodeIdBuilder::new(&artifact()).segment("wb-root").build();
        let working = Snapshot::committed(1).unwrap().value() + 1; // band 1, off boundary

        // A concurrent GDD edit left this root's open row in the working band.
        storage
            .seed_raw(changeset_with(vec![paper_node("wb-root", working)]))
            .await
            .expect("seed the working-band open row raw (guard bypassed)");

        // The veracity write's batch is legitimately COMMITTED and advances past
        // the working anchor, so it clears every pre-transaction guard; only the
        // in-txn open-row is_working reject can catch it.
        let mut committed_write = paper_node("wb-root", Snapshot::committed(2).unwrap().value());
        committed_write.core.veracity = Some(0.5);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(working),
                expected_content_hash: paper_node("wb-root", working).core.content_fingerprint(),
            },
        );
        let err = storage
            .apply_cas(
                changeset_with(vec![committed_write]),
                CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: Snapshot::new(working),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect_err("a veracity write over a working-band open row must be rejected");
        assert!(
            matches!(err, SqliteError::CasDrift { ref detail, .. } if detail.contains("working band")),
            "in-txn working-band reject is a typed CasDrift naming the live edit session, got {err:?}"
        );

        // Zero writes: the working-band row is untouched (still open, no veracity).
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end, veracity FROM nodes WHERE node_id = ?1",
                [id.as_str()],
            )
            .await
            .expect("query rows");
        let only = rows.next().await.unwrap().expect("one row");
        let start: i64 = only.get(0).unwrap();
        let end: Option<i64> = end_from_stored(only.get(1).unwrap());
        let veracity: Option<f64> = only.get(2).unwrap();
        assert_eq!(start, working, "the working-band row is untouched");
        assert_eq!(end, None, "still open");
        assert_eq!(veracity, None, "no veracity landed on the rejected write");
        assert!(rows.next().await.unwrap().is_none(), "exactly one row");
    }

    /// MAJOR-1: `snapshot_start` alone is NOT a sufficient
    /// VeracityWrite CAS token. A same-`snapshot_start` in-place content re-apply
    /// (the idempotent / crash wipe+redo path) mutates the paper root's content
    /// WITHOUT advancing the snapshot; a stale-content veracity CAS must fail
    /// LOUD on the `content_hash` anchor (never the silent clobber the
    /// version-only groundwork allowed).
    #[tokio::test]
    async fn veracity_cas_rejects_same_version_content_reapply() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        // A paper root at v1 with the content the pipeline READS.
        let mut original = node_at(1);
        original.core.content = Some("original body".into());
        storage
            .apply(changeset_with(vec![original.clone()]))
            .await
            .expect("seed v1");
        // The expectation captures the fingerprint of what was read.
        let stale_hash = original.core.content_fingerprint();

        // A concurrent idempotent re-apply lands at the SAME snapshot_start=1,
        // mutating content in place (no window close, no forward advance).
        let mut reapplied = node_at(1);
        reapplied.core.content = Some("mutated body".into());
        storage
            .apply(changeset_with(vec![reapplied]))
            .await
            .expect("in-place content re-apply at v1");

        // Veracity CAS from the stale read: snapshot_start still matches (open row
        // is v1) but content drifted → LOUD CasDrift on the content anchor. The
        // batch row advances to v2, so the reject is the content anchor.
        let mut write = node_at(2);
        write.core.veracity = Some(0.0);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: stale_hash,
            },
        );
        let err = storage
            .apply_cas(
                changeset_with(vec![write]),
                CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: Snapshot::new(1),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect_err("stale content at the same version_start must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // HEAD untouched: still the v1 re-applied content, veracity unset.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(1));
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");
        assert_eq!(head.core.content.as_deref(), Some("mutated body"));
    }

    /// MAJOR-2: the GDD working-band exemption does NOT extend to a
    /// VeracityWrite (a COMMITTED paper-root write). A veracity batch minted at a
    /// working-band snapshot is a caller bug `reconcile` would silently destroy —
    /// rejected LOUD and typed, before any transaction opens.
    #[tokio::test]
    async fn veracity_cas_rejects_working_band_batch() {
        let storage = store().await;
        let working = Snapshot::committed(1).unwrap().value() + 1;
        let mut write = node_at(working);
        write.core.veracity = Some(0.0);
        let err = storage
            .apply_cas(
                changeset_with(vec![write]),
                paper_expectation(1, veracity_intent(1)),
            )
            .await
            .expect_err("a working-band VeracityWrite batch must be rejected");
        assert!(
            matches!(err, SqliteError::WorkingBandApply { snapshot_start } if snapshot_start == working),
            "typed WorkingBandApply carrying the offender, got {err:?}"
        );
        // Zero writes: the guard runs before the transaction opens.
        let mut rows = storage
            .conn
            .query("SELECT COUNT(*) FROM nodes", ())
            .await
            .expect("count query");
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0, "rejected veracity CAS performed no writes");
    }

    /// MAJOR-3: a multi-paper VeracityWrite batch preserves the caller's
    /// veracity for the gated node AND every named authoritative sibling — none
    /// silently grafted away — while an UNNAMED node still grafts the open row's
    /// value forward (proving the set is load-bearing, not blanket-keep). The
    /// report is truthful (all windows closed).
    #[tokio::test]
    async fn veracity_cas_multi_paper_batch_preserves_all_named_veracity() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());

        // Three locator-less paper roots at v1. C is seeded with NO veracity so
        // the graft carrying its open value forward is observable as `None`.
        let a = paper_node("paper-a", 1);
        let b = paper_node("paper-b", 1);
        let c = paper_node("paper-c", 1);
        storage
            .apply(changeset_with(vec![a.clone(), b.clone(), c.clone()]))
            .await
            .expect("seed A+B+C v1");

        let a_id = NodeIdBuilder::new(&artifact()).segment("paper-a").build();
        let b_id = NodeIdBuilder::new(&artifact()).segment("paper-b").build();
        let c_id = NodeIdBuilder::new(&artifact()).segment("paper-c").build();

        // Batch: A gated, B a named authoritative sibling (both carry caller
        // veracity that must survive); C unnamed carries a caller veracity that
        // MUST be overwritten by the graft (open row was `None`).
        let mut a2 = paper_node("paper-a", 2);
        a2.core.veracity = Some(0.3);
        let mut b2 = paper_node("paper-b", 2);
        b2.core.veracity = Some(0.8);
        let mut c2 = paper_node("paper-c", 2);
        c2.core.veracity = Some(0.1);

        // Anchor BOTH A and B (per-node map) at v1 + their fingerprints;
        // C is unnamed. Every anchored batch row advances v1→v2.
        let mut anchors = BTreeMap::new();
        anchors.insert(
            a_id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: a.core.content_fingerprint(),
            },
        );
        anchors.insert(
            b_id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: b.core.content_fingerprint(),
            },
        );
        let report = storage
            .apply_cas(
                changeset_with(vec![a2, b2, c2]),
                CasExpectation {
                    node_id: a_id.clone(),
                    expected_snapshot_start: Snapshot::new(1),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect("multi-paper veracity CAS lands");
        assert_eq!(report.windows_closed, 3, "all three v1 windows closed");

        let ha = storage.get_node(&scope, &a_id).await.expect("HEAD A");
        let hb = storage.get_node(&scope, &b_id).await.expect("HEAD B");
        let hc = storage.get_node(&scope, &c_id).await.expect("HEAD C");
        assert_eq!(
            ha.core.veracity,
            Some(0.3),
            "gated node keeps caller veracity"
        );
        assert_eq!(
            hb.core.veracity,
            Some(0.8),
            "named authoritative sibling keeps caller veracity, never grafted away"
        );
        assert_eq!(
            hc.core.veracity, None,
            "an UNNAMED node grafts the open row's veracity (None) forward, dropping the caller's value"
        );
    }

    /// The MAJOR: a per-node anchor map gates EVERY authoritative
    /// sibling in-txn. A sibling concurrently advanced AFTER the read (its open
    /// row drifted its `snapshot_start`) makes the whole batch a LOUD CasDrift
    /// with ZERO writes — the single-node groundwork clobbered it because only
    /// the gated node was checked. FAILS against pre-fix behavior: pre-fix, B's
    /// staleness was never inspected, so B's caller veracity would land.
    #[tokio::test]
    async fn veracity_cas_rejects_a_stale_authoritative_sibling_and_writes_nothing() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let a_id = NodeIdBuilder::new(&artifact()).segment("paper-a").build();
        let b_id = NodeIdBuilder::new(&artifact()).segment("paper-b").build();

        storage
            .apply(changeset_with(vec![
                paper_node("paper-a", 1),
                paper_node("paper-b", 1),
            ]))
            .await
            .expect("seed A+B v1 (what the pipeline read)");
        // A racing writer advances B to v2 AFTER the pipeline's v1 read.
        storage
            .apply(changeset_with(vec![paper_node("paper-b", 2)]))
            .await
            .expect("concurrent advance of B to v2");

        // Batch anchors A@v1 + B@v1; both batch rows advance, so the reject is
        // the GATE catching B's drifted open row (v2 ≠ anchored v1).
        let mut a2 = paper_node("paper-a", 2);
        a2.core.veracity = Some(0.3);
        let mut b3 = paper_node("paper-b", 3);
        b3.core.veracity = Some(0.8);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            a_id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: paper_node("paper-a", 1).core.content_fingerprint(),
            },
        );
        anchors.insert(
            b_id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: paper_node("paper-b", 1).core.content_fingerprint(),
            },
        );
        let err = storage
            .apply_cas(
                changeset_with(vec![a2, b3]),
                CasExpectation {
                    node_id: a_id.clone(),
                    expected_snapshot_start: Snapshot::new(1),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect_err("a stale authoritative sibling must fail the whole batch");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // Zero writes: A never got its veracity, B's HEAD is still the racing v2.
        let ha = storage.get_node(&scope, &a_id).await.expect("HEAD A");
        let hb = storage.get_node(&scope, &b_id).await.expect("HEAD B");
        assert_eq!(ha.version.snapshot_start, Snapshot::new(1));
        assert_eq!(ha.core.veracity, None, "gated node got nothing");
        assert_eq!(hb.version.snapshot_start, Snapshot::new(2), "B untouched");
    }

    /// An anchored sibling that was EVICTED (its window closed, no open
    /// row) is a LOUD CasDrift — it can never resurrect via the graft's
    /// else-continue because the gate rejects the whole batch first. FAILS
    /// against pre-fix behavior: pre-fix never read the sibling's open row, so
    /// its batch row would land, re-opening an evicted identity.
    #[tokio::test]
    async fn veracity_cas_rejects_an_evicted_authoritative_sibling() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let a_id = NodeIdBuilder::new(&artifact()).segment("paper-a").build();
        let sib_id = NodeIdBuilder::new(&artifact()).segment("sib").build();

        // A = locator-less paper root; sib = located (so it can be evicted by
        // file_path). Both open at v1.
        storage
            .apply(changeset_with(vec![
                paper_node("paper-a", 1),
                located_node_seg("sib", 1, REGION_A),
            ]))
            .await
            .expect("seed A + located sib v1");
        // Evict sib's file: closes its window, leaving NO open row (a marker node
        // supplies the batch version the eviction closes at).
        let evict = ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec!["src/lib.rs".into()],
            nodes: vec![paper_node("evict-marker", 2)],
            edges: Vec::new(),
        };
        storage.apply(evict).await.expect("evict sib's file");

        // Batch anchors A@v1 + sib@v1 and includes both (advancing v1→v2). The
        // gate reads sib → no open row → CasDrift, before any write.
        let mut a2 = paper_node("paper-a", 2);
        a2.core.veracity = Some(0.3);
        let mut sib2 = located_node_seg("sib", 2, REGION_A);
        sib2.core.veracity = Some(0.8);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            a_id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: paper_node("paper-a", 1).core.content_fingerprint(),
            },
        );
        anchors.insert(
            sib_id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: located_node_seg("sib", 1, REGION_A)
                    .core
                    .content_fingerprint(),
            },
        );
        let err = storage
            .apply_cas(
                changeset_with(vec![a2, sib2]),
                CasExpectation {
                    node_id: a_id.clone(),
                    expected_snapshot_start: Snapshot::new(1),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect_err("an evicted authoritative sibling must fail the batch");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // Zero writes / no resurrection: A untouched, sib has no open row.
        let ha = storage.get_node(&scope, &a_id).await.expect("HEAD A");
        assert_eq!(ha.core.veracity, None, "gated node got nothing");
        let sib_head = storage.get_node(&scope, &sib_id).await;
        assert!(
            matches!(sib_head, Err(SqliteError::NodeNotFound { .. })),
            "sib stays evicted (no open row), never resurrected: {sib_head:?}"
        );
    }

    /// `VeracityWrite` must ADVANCE snapshot_start. Two competing writers
    /// both read the paper root at v1; the first lands (advancing v1→v2), the
    /// second — issuing a same-`snapshot_start` in-place write at v1 — is a LOUD
    /// typed reject, never a silent overwrite of the first writer's value.
    #[tokio::test]
    async fn veracity_cas_rejects_a_non_advancing_same_version_write() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("seed paper root v1");

        // Writer 1 advances v1→v2, setting veracity 0.3.
        let mut w1 = node_at(2);
        w1.core.veracity = Some(0.3);
        storage
            .apply_cas(
                changeset_with(vec![w1]),
                paper_expectation(2, veracity_intent(1)),
            )
            .await
            .expect("writer 1 lands (advancing)");

        // Writer 2 (from the same v1 read) tries a same-version in-place write at
        // v2, anchored at v2 → non-advancing (2 ≤ 2) → typed reject, zero writes.
        let mut w2 = node_at(2);
        w2.core.veracity = Some(0.9);
        let err = storage
            .apply_cas(
                changeset_with(vec![w2]),
                paper_expectation(2, veracity_intent(2)),
            )
            .await
            .expect_err("a same-version in-place veracity write must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // The first writer's value stands — never silently clobbered.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(2));
        assert_eq!(
            head.core.veracity,
            Some(0.3),
            "writer 1's veracity is intact; writer 2 was rejected, not silently applied"
        );
    }

    /// The content gate anchors on the OPEN ROW, not the incoming batch
    /// node — proven both directions. Direction 1 (PASS): the open row matches
    /// the anchor while the INCOMING node carries different content — the gate
    /// passes (it never inspects the incoming node's content).
    #[tokio::test]
    async fn veracity_cas_content_gate_passes_on_open_row_match_despite_incoming_drift() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        let mut seed = node_at(1);
        seed.core.content = Some("open body".into());
        storage
            .apply(changeset_with(vec![seed.clone()]))
            .await
            .expect("seed v1 = 'open body'");
        let anchor_hash = seed.core.content_fingerprint();

        // Incoming write carries DIFFERENT content than the anchor, yet the OPEN
        // ROW still matches the anchor → gate passes, write lands.
        let mut write = node_at(2);
        write.core.content = Some("totally different incoming".into());
        write.core.veracity = Some(0.5);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: anchor_hash,
            },
        );
        storage
            .apply_cas(
                changeset_with(vec![write]),
                CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: Snapshot::new(1),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect("gate anchors on the open row, not the incoming node's content");
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.core.veracity, Some(0.5));
        assert_eq!(
            head.core.content.as_deref(),
            Some("totally different incoming")
        );
    }

    /// Direction 2 (REJECT): the INCOMING node's fingerprint equals the
    /// anchor, but the OPEN ROW drifted (a concurrent in-place content re-apply)
    /// → gate rejects. Proves the compare is against the stored row, never the
    /// caller-supplied incoming content.
    #[tokio::test]
    async fn veracity_cas_content_gate_rejects_on_open_row_drift_despite_incoming_match() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        let mut seed = node_at(1);
        seed.core.content = Some("open body".into());
        storage
            .apply(changeset_with(vec![seed.clone()]))
            .await
            .expect("seed v1 = 'open body'");
        let anchor_hash = seed.core.content_fingerprint();

        // Concurrent in-place re-apply drifts the OPEN ROW's content at v1.
        let mut reapply = node_at(1);
        reapply.core.content = Some("drifted body".into());
        storage
            .apply(changeset_with(vec![reapply]))
            .await
            .expect("in-place content drift at v1");

        // Incoming write's content EQUALS the anchor ('open body'), but the open
        // row drifted → reject on the open-row content anchor.
        let mut write = node_at(2);
        write.core.content = Some("open body".into());
        write.core.veracity = Some(0.5);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: anchor_hash,
            },
        );
        let err = storage
            .apply_cas(
                changeset_with(vec![write]),
                CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: Snapshot::new(1),
                    intent: CasIntent::VeracityWrite { anchors },
                },
            )
            .await
            .expect_err("open-row content drift must reject even when incoming matches the anchor");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(1));
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");
        assert_eq!(head.core.content.as_deref(), Some("drifted body"));
    }

    /// G1: an EMPTY `anchors` map gates NO node — a silent no-CAS write of the
    /// caller's veracity. Rejected LOUD before any transaction opens, zero writes.
    #[tokio::test]
    async fn veracity_cas_rejects_an_empty_anchors_map() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();
        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("seed v1");

        let mut write = node_at(2);
        write.core.veracity = Some(0.0);
        let err = storage
            .apply_cas(
                changeset_with(vec![write]),
                paper_expectation(
                    1,
                    CasIntent::VeracityWrite {
                        anchors: BTreeMap::new(),
                    },
                ),
            )
            .await
            .expect_err("an empty anchors map gates nothing and must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // Zero writes: HEAD untouched at v1, veracity unset.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(1));
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");
    }

    /// G1 (mis-keyed map): a `VeracityWrite` whose `anchors` map OMITS the gated
    /// `node_id` (keys only a sibling) is rejected LOUD — proving the gated root's
    /// veracity SURVIVES. Pre-fix, `graft_open_carryforward` computed
    /// `keep_caller_veracity = false` for the un-anchored gated root and silently
    /// REVERTED its veracity to the open row's value; now the whole batch fails.
    #[tokio::test]
    async fn veracity_cas_rejects_anchors_missing_gated_node_and_gated_veracity_survives() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        // Seed the gated root at v1 WITH a durable veracity that must survive.
        let mut seed = node_at(1);
        seed.core.veracity = Some(0.5);
        storage
            .apply(changeset_with(vec![seed]))
            .await
            .expect("seed gated root v1 with veracity");

        // The batch would advance the gated root to v2 with a new veracity, but
        // the anchor map keys a DIFFERENT node ("other"), never the gated root.
        let mut write = node_at(2);
        write.core.veracity = Some(0.9);
        let mut anchors = BTreeMap::new();
        anchors.insert(
            NodeIdBuilder::new(&artifact()).segment("other").build(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: paper_hash(),
            },
        );
        let err = storage
            .apply_cas(
                changeset_with(vec![write]),
                paper_expectation(1, CasIntent::VeracityWrite { anchors }),
            )
            .await
            .expect_err("anchors omitting the gated node must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // The gated root's veracity is intact — never silently grafted away.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(1));
        assert_eq!(
            head.core.veracity,
            Some(0.5),
            "the gated root's veracity survives the rejected mis-keyed CAS"
        );
    }

    /// H1 (runtime-proven BLOCKER): a `VeracityWrite` batch carrying TWO rows for
    /// the SAME identity slips `reject_non_advancing_veracity` (it inspects only
    /// the `.find()`-first row) — but `write_batch`'s ordered ON CONFLICT upsert
    /// then lets the SECOND row overwrite the first IN PLACE. The exact
    /// counterexample `[thing@v2 open veracity=0.9, thing@v2 closed-at-v3]` would
    /// land the identity with NO open row and its veracity DESTROYED. The up-front
    /// dup-identity guard now rejects it LOUD (`CasDrift`) with ZERO writes: the
    /// seeded open row + its veracity stay intact.
    #[tokio::test]
    async fn veracity_cas_rejects_a_duplicate_identity_batch_and_writes_nothing() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();

        // Seed the paper root at v1 WITH a durable veracity that must survive.
        let mut seed = node_at(1);
        seed.core.veracity = Some(0.5);
        storage
            .apply(changeset_with(vec![seed]))
            .await
            .expect("seed v1 with veracity");

        // The exact counterexample: two rows, same identity "thing" at v2 — the
        // first open with a caller veracity, the second PRE-CLOSED at v3.
        let mut open_row = node_at(2);
        open_row.core.veracity = Some(0.9);
        let mut closed_row = node_at(2);
        closed_row.core.veracity = None;
        closed_row.version = SnapshotWindow::open(Snapshot::new(2))
            .close(Snapshot::new(3))
            .expect("close v2 at v3");

        let err = storage
            .apply_cas(
                changeset_with(vec![open_row, closed_row]),
                paper_expectation(1, veracity_intent(1)),
            )
            .await
            .expect_err("a duplicate-identity CAS batch must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // Zero writes: the seeded open v1 row and its veracity are byte-intact.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(
            head.version.snapshot_start,
            Snapshot::new(1),
            "open row intact at v1"
        );
        assert_eq!(head.version.snapshot_end, None, "still open at HEAD");
        assert_eq!(
            head.core.veracity,
            Some(0.5),
            "veracity intact — the rejected dup CAS destroyed nothing"
        );
    }

    /// G4: an anchored batch row carrying a CLOSED window (`snapshot_end = Some`)
    /// is rejected LOUD — it would advance past the anchor yet leave the identity
    /// with no open row (silent eviction the CAS otherwise succeeds through).
    #[tokio::test]
    async fn veracity_cas_rejects_a_closed_window_anchored_row() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();
        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("seed v1");

        // A batch row that advances v1→v2 but is PRE-CLOSED at v3 (no HEAD row).
        let mut write = node_at(2);
        write.core.veracity = Some(0.0);
        write.version = SnapshotWindow::open(Snapshot::new(2))
            .close(Snapshot::new(3))
            .expect("close v2 at v3");
        let err = storage
            .apply_cas(
                changeset_with(vec![write]),
                paper_expectation(1, veracity_intent(1)),
            )
            .await
            .expect_err("a closed-window anchored veracity row must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // HEAD intact: still the open v1 row, veracity unset.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(1));
        assert_eq!(head.version.snapshot_end, None, "root still open at HEAD");
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");
    }

    /// Builds a `DependsOn`/`imports` edge under this artifact's scope, from
    /// `located` to `to_seg`, at `version` (optionally pre-closed at `close_at`)
    /// — the `dupattack2` edge shape.
    fn edge_at(to_seg: &str, version: i64, close_at: Option<i64>) -> Edge {
        let artifact = artifact();
        let version = {
            let open = SnapshotWindow::open(Snapshot::new(version));
            match close_at {
                Some(c) => open.close(Snapshot::new(c)).expect("close edge window"),
                None => open,
            }
        };
        Edge {
            from: located_id(),
            to: NodeIdBuilder::new(&artifact).segment(to_seg).build(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version,
        }
    }

    async fn total_edge_rows(storage: &SqliteStorage) -> i64 {
        let mut rows = storage
            .conn
            .query("SELECT COUNT(*) FROM edges", ())
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap().get(0).unwrap()
    }

    /// J1 (runtime-proven `dupattack2`): a CAS batch carrying TWO rows for one
    /// EDGE identity `[E@v2 open, E@v2 closed-at-v3]` slips
    /// `reject_non_advancing_veracity` (nodes-only) but `write_batch`'s ordered
    /// ON CONFLICT edge upsert would land the edge with NO open row (HEAD edge
    /// count 0) yet return `Ok(2)`. The edge arm of `find_duplicate_identity`
    /// now rejects it LOUD (`CasDrift`) with ZERO edge writes — proven under a
    /// `Structural` batch (the exact counterexample shape).
    #[tokio::test]
    async fn apply_cas_rejects_a_duplicate_edge_identity_batch_and_writes_nothing() {
        let storage = store().await;
        storage
            .apply(changeset_with(vec![located_node(1, REGION_A)]))
            .await
            .expect("seed located node v1");

        // T advances v1→v2; the SAME edge identity appears twice — open at v2 and
        // pre-closed at v3.
        let mut cs = changeset_with(vec![located_node(2, REGION_A)]);
        cs.edges.push(edge_at("dep", 2, None));
        cs.edges.push(edge_at("dep", 2, Some(3)));

        let err = storage
            .apply_cas(cs, expectation(1, REGION_A))
            .await
            .expect_err("a duplicate-edge-identity CAS batch must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // Zero writes: the reject runs before any transaction opens, so no edge
        // row landed AND the node stayed at v1.
        assert_eq!(total_edge_rows(&storage).await, 0, "no edge rows written");
        let head = open_row(&storage).await;
        assert_eq!(
            head.version.snapshot_start,
            Snapshot::new(1),
            "the located node stayed at v1 — the whole batch was rejected"
        );
    }

    /// J2: a `VeracityWrite` batch carrying `evict_file_paths` is a LOUD
    /// `CasDrift` reject — eviction is unanchored destructive re-ingest machinery
    /// with no place in a veracity CAS. Zero writes.
    #[tokio::test]
    async fn veracity_cas_rejects_evict_file_paths() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let id = NodeIdBuilder::new(&artifact()).segment("thing").build();
        storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("seed v1");

        let mut write = node_at(2);
        write.core.veracity = Some(0.0);
        let mut cs = changeset_with(vec![write]);
        cs.evict_file_paths.push("src/lib.rs".into());
        let err = storage
            .apply_cas(cs, paper_expectation(1, veracity_intent(1)))
            .await
            .expect_err("a VeracityWrite batch with evict_file_paths must be rejected");
        assert!(matches!(err, SqliteError::CasDrift { .. }), "{err:?}");

        // HEAD intact: still the open v1 row, veracity unset.
        let head = storage.get_node(&scope, &id).await.expect("HEAD");
        assert_eq!(head.version.snapshot_start, Snapshot::new(1));
        assert_eq!(head.core.veracity, None, "the rejected CAS set nothing");
    }

    /// A locator-less node under `artifact()` named `segment`, opened at
    /// `version` — a plain edge endpoint for the clobber-reachability test.
    fn plain_node(segment: &str, version: i64) -> Node {
        let a = artifact();
        let mut n = node_at(version);
        n.core.id = NodeIdBuilder::new(&a).segment(segment).build();
        n.core.name = segment.into();
        n
    }

    /// A byte-addressable node at `src/lib.rs` opened at `snapshot`, named by
    /// `segment` — the located seed the readded-open incident-edge close evicts +
    /// re-adds.
    fn located_lib_node(segment: &str, snapshot: i64) -> Node {
        let a = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&a).segment(segment).build(),
                scope: Scope::Artifact(a),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: Some(Locator {
                    file_path: String::from("src/lib.rs").into(),
                    start_byte: 0,
                    end_byte: 10,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 10,
                    region_hash: HashHex::parse("ef46db3751d8e999").expect("hash"),
                    file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("hash"),
                    file_norm_hash: HashHex::parse("eff696b098387009").expect("hash"),
                }),
                content: Some(segment.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot)),
            enrichment: None,
            position: None,
        }
    }

    /// fixB QA-MAJOR fail-loud, newly REACHABLE via the
    /// readded-open outbound probe: a re-ingest that RE-ADDS a KEPT node whose
    /// OUTBOUND ingest-owned edge is a LIVE GDD working open row must REJECT the
    /// whole `apply` through [`reject_working_clobber`] (in
    /// [`close_incident_edges`]) — a committed apply must never close an in-flight
    /// working edit into the committed band (advance/promote_working own that
    /// band). Pre-fix the kept node was skipped in `evict_paths`, so its working
    /// edge was never probed; the outbound-close fix makes this clobber guard
    /// reachable, and this locks it as a typed [`SqliteError::CasDrift`] naming the
    /// node, ZERO writes (rollback leaves the working edge open).
    #[tokio::test]
    async fn reingest_readded_node_with_live_working_outbound_edge_is_rejected() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let committed2 = Snapshot::committed(2).unwrap().value();
        let committed3 = Snapshot::committed(3).unwrap().value();
        // A LIVE GDD working open snapshot (band N>=1, off a committed boundary).
        let working = Snapshot::committed(1).unwrap().value() + 7;

        let kept = located_lib_node("wkeep", committed2);
        let target = plain_node("wtarget", committed2);
        // Ingest-OWNED (imports) outbound edge FROM kept, opened in the WORKING
        // band — seeded raw (the public working-band guard forbids real writers).
        let working_edge = Edge {
            from: kept.core.id.clone(),
            to: target.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: scope.clone(),
            algo_provenance: "hylla-ingest.xfile_imports@0.2.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(working)),
        };
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![kept.clone(), target],
                edges: vec![working_edge],
            })
            .await
            .expect("seed kept+target+working outbound edge raw");

        // Re-ingest src/lib.rs: RE-ADD kept OPEN at committed(3). The kept node's
        // live working outbound imports edge is now probed by
        // `close_incident_edges` and must trip the clobber guard.
        let reingest = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec!["src/lib.rs".into()],
            nodes: vec![located_lib_node("wkeep", committed3)],
            edges: Vec::new(),
        };
        let err = storage
            .apply(reingest)
            .await
            .expect_err("re-ingest clobbering a live working outbound edge must be rejected");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, .. } if *id == kept.core.id),
            "typed CasDrift naming the kept node whose working edge would clobber, got {err:?}"
        );

        // Fail-loud = ZERO effect: the working edge is still OPEN at its start.
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT COUNT(*) FROM edges WHERE snapshot_start = ?1 AND {open}",
                    open = open_sql("")
                ),
                [working],
            )
            .await
            .expect("count query");
        let open: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(open, 1, "the live working edge must remain open (rollback)");
    }

    /// A doc block's `links-to` edge is ingest-owned: a re-ingest that keeps
    /// the block but no longer finds one of its links closes that edge, and
    /// the link it states again stays open.
    #[tokio::test]
    async fn a_reingest_that_drops_a_doc_link_closes_its_edge() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let committed2 = Snapshot::committed(2).unwrap().value();
        let committed3 = Snapshot::committed(3).unwrap().value();

        let block = located_lib_node("block", committed2);
        let dropped = plain_node("dropped", committed2);
        let kept = plain_node("kept", committed2);
        let link = |to: &Node, at: i64| Edge {
            from: block.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(hylla_model::edge::LINKS_TO_VERB.into()),
            scope: scope.clone(),
            algo_provenance: "hylla-ingest.doc_links@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(at)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![block.clone(), dropped.clone(), kept.clone()],
                edges: vec![link(&dropped, committed2), link(&kept, committed2)],
            })
            .await
            .expect("seed the block and both links");

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec!["src/lib.rs".into()],
                nodes: vec![located_lib_node("block", committed3)],
                edges: vec![link(&kept, committed3)],
            })
            .await
            .expect("re-ingest keeps the block and one link");

        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT to_id FROM edges WHERE from_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [block.core.id.as_str()],
            )
            .await
            .expect("open edge query");
        let mut open = Vec::new();
        while let Some(row) = rows.next().await.expect("open edge row") {
            open.push(row.get::<String>(0).expect("to_id"));
        }
        assert_eq!(
            open,
            vec![kept.core.id.to_string()],
            "the dropped link closes and the restated one stays open"
        );
    }

    /// A locator-less node of an arbitrary kind — the shape a `file_path` key
    /// structurally cannot select.
    fn kinded_node(artifact: &ArtifactRef, segment: &str, kind: &str, version: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(version)),
            enrichment: None,
            position: None,
        }
    }

    /// Every still-open node id across EVERY scope, so a foreign-scope leak is
    /// visible rather than filtered out by the assertion itself.
    async fn open_node_ids(storage: &SqliteStorage) -> BTreeSet<String> {
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT node_id FROM nodes WHERE {open}",
                    open = open_sql("")
                ),
                (),
            )
            .await
            .expect("open node query");
        let mut ids = BTreeSet::new();
        while let Some(row) = rows.next().await.expect("open node row") {
            ids.insert(row.get::<String>(0).expect("node_id"));
        }
        ids
    }

    /// The eviction predicate must be exact in BOTH directions: too wide and it
    /// silently closes a neighbour, too narrow and it silently spares the row it
    /// exists to close. Neither miss announces itself, so both are asserted on
    /// ONE fixture.
    ///
    /// Closes: all six in-mechanism locator-less kinds under the evicted paths,
    /// reachable only through the id arms. Spares: `src/a.rs` and `src/ab`,
    /// which merely EXTEND the evicted prefix, plus the same path under another
    /// branch and another artifact.
    #[tokio::test]
    async fn eviction_closes_locatorless_kinds_and_spares_prefix_neighbours() {
        let storage = store().await;
        let main = artifact();
        let dev = ArtifactRef::new("github.com/me/foo", "dev").unwrap();
        let other = ArtifactRef::new("github.com/me/bar", "main").unwrap();
        let v1 = Snapshot::committed(1).unwrap().value();
        let v2 = Snapshot::committed(2).unwrap().value();

        let retired = [
            ("src/a", "file.Source"),
            ("src/a/#function-0", "registry.SlotAnchor"),
            ("#content:src/a/function:d34db33f:0", "registry.SlotAnchor"),
            ("docs/g.md", "doc.File"),
            ("papers/p.pdf", "doc.Doc"),
            ("papers/p.pdf/0", "doc.Page"),
            ("papers/p.pdf/0/chunk-0", "doc.Chunk"),
        ];
        let spared = [
            ("src/a.rs", "file.Source"),
            ("src/ab", "file.Source"),
            ("src/ab/#function-0", "registry.SlotAnchor"),
            ("#content:src/ab/function:beefbeef:0", "registry.SlotAnchor"),
            ("docs/g.markdown", "doc.File"),
        ];
        let seed_nodes: Vec<Node> = retired
            .iter()
            .chain(spared.iter())
            .map(|(segment, kind)| kinded_node(&main, segment, kind, v1))
            .collect();
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: seed_nodes,
                edges: Vec::new(),
            })
            .await
            .expect("seed main-branch rows");
        for foreign in [&dev, &other] {
            storage
                .apply(ChangeSet {
                    scope: Scope::Artifact(foreign.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: vec![kinded_node(foreign, "src/a", "file.Source", v1)],
                    edges: Vec::new(),
                })
                .await
                .expect("seed foreign-scope row");
        }

        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: vec!["src/a".into(), "docs/g.md".into(), "papers/p.pdf".into()],
                nodes: vec![plain_node("post", v2)],
                edges: Vec::new(),
            })
            .await
            .expect("eviction applies");

        let open = open_node_ids(&storage).await;
        for (segment, kind) in retired {
            let id = NodeIdBuilder::new(&main).segment(segment).build();
            assert!(
                !open.contains(id.as_str()),
                "{kind} at {segment} must be closed by the eviction"
            );
        }
        for (segment, kind) in spared {
            let id = NodeIdBuilder::new(&main).segment(segment).build();
            assert!(
                open.contains(id.as_str()),
                "{kind} at {segment} extends the evicted prefix but is NOT under it — must stay open"
            );
        }
        for foreign in [&dev, &other] {
            let id = NodeIdBuilder::new(foreign).segment("src/a").build();
            assert!(
                open.contains(id.as_str()),
                "{id} differs in branch or artifact — must stay open"
            );
        }
    }

    /// A node whose locator AND id both sit under an evicted path is reached by
    /// two arms of the drain; it is closed once and counted once.
    #[tokio::test]
    async fn a_node_two_drain_arms_reach_is_closed_and_counted_once() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let v1 = Snapshot::committed(1).unwrap().value();
        let v2 = Snapshot::committed(2).unwrap().value();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![located_node_seg("src/lib.rs/f", v1, REGION_A)],
                edges: Vec::new(),
            })
            .await
            .expect("seed a node under src/lib.rs by locator and by id");
        let report = storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: vec!["src/lib.rs".into()],
                nodes: vec![plain_node("post", v2)],
                edges: Vec::new(),
            })
            .await
            .expect("eviction applies");
        assert_eq!(report.windows_closed, 1, "one node, one close");
    }

    /// ACCEPT-THE-TRIP: the id arms reach a locator-less `file.Source` that a live
    /// GDD session holds in the working band, so an eviction over that path
    /// trips [`reject_working_clobber`].
    /// Wanted: fail loud, typed, zero mutation — quietly evicting the committed
    /// base out from under an in-flight edit is the corruption this refusal
    /// prevents.
    #[tokio::test]
    async fn eviction_over_a_live_working_locatorless_file_node_is_rejected() {
        let storage = store().await;
        let main = artifact();
        let working = Snapshot::committed(1).unwrap().value() + 5;
        let live = kinded_node(&main, "src/a", "file.Source", working);
        storage
            .seed_raw(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![live.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed live working file node raw");

        let err = storage
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: vec!["src/a".into()],
                nodes: vec![plain_node("post", Snapshot::committed(2).unwrap().value())],
                edges: Vec::new(),
            })
            .await
            .expect_err("eviction over a live GDD working row must be rejected");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, .. } if *id == live.core.id),
            "typed CasDrift naming the offending path's node, got {err:?}"
        );
        assert!(
            open_node_ids(&storage)
                .await
                .contains(live.core.id.as_str()),
            "fail-loud means ZERO mutation — the working row stays open"
        );
    }

    /// The refusal is only useful if the operator learns what to do next: Hylla
    /// deliberately cannot clear the residue, so the message must name BOTH
    /// human choices and the retry. Asserted on the RENDERED error, because that
    /// is the only text an operator ever sees.
    #[tokio::test]
    async fn working_clobber_refusal_states_both_remedies_on_the_rendered_error() {
        let storage = store().await;
        let main = artifact();
        let working = Snapshot::committed(1).unwrap().value() + 9;
        let live = kinded_node(&main, "src/remedy", "file.Source", working);
        storage
            .seed_raw(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![live.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed live working file node raw");

        let err = storage
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: vec!["src/remedy".into()],
                nodes: vec![plain_node(
                    "remedy-post",
                    Snapshot::committed(2).unwrap().value(),
                )],
                edges: Vec::new(),
            })
            .await
            .expect_err("eviction over a live GDD working row must be rejected");

        let rendered = err.to_string();
        for remedy in ["commit the GDD session", "abandon it", "then re-ingest"] {
            assert!(
                rendered.contains(remedy),
                "the rendered refusal must state the remedy {remedy:?}, got {rendered}"
            );
        }
    }

    /// A remedy is only actionable by whoever receives it. The ingest operator
    /// owns the session and can resolve it; an enrichment agent submitting a
    /// summary owns nothing and cannot re-ingest anything, so telling it to
    /// would send it at work it has no authority to do. Both arms drive REAL
    /// production surfaces into the one guard, because a remedy chosen by the
    /// guard rather than the caller is invisible from any single arm.
    #[tokio::test]
    async fn working_clobber_remedy_tracks_the_caller() {
        let main = artifact();

        // INGEST ARM: eviction closes a live working row.
        let ingest_store = store().await;
        let working = Snapshot::committed(1).unwrap().value() + 7;
        let live = kinded_node(&main, "src/tracks", "file.Source", working);
        ingest_store
            .seed_raw(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![live],
                edges: Vec::new(),
            })
            .await
            .expect("seed live working file node raw");
        let ingest_rendered = ingest_store
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: vec!["src/tracks".into()],
                nodes: vec![plain_node(
                    "tracks-post",
                    Snapshot::committed(2).unwrap().value(),
                )],
                edges: Vec::new(),
            })
            .await
            .expect_err("eviction over a live GDD working row must be rejected")
            .to_string();
        assert!(
            ingest_rendered.contains("commit the GDD session, or abandon it, then re-ingest"),
            "the ingest caller keeps the session-resolving remedy, got {ingest_rendered}"
        );

        // ENRICHMENT ARM: a submit whose grounding child moved into the band.
        let submit_store = store().await;
        let committed = Snapshot::committed(1).unwrap().value();
        let (parent, child, edge) = enrichment_seed(committed);
        submit_store
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![edge],
            })
            .await
            .expect("seed parent+child+contains");
        let mut working_child = child.clone();
        working_child.version = SnapshotWindow::open(Snapshot::new(committed + 4));
        submit_store
            .seed_raw(changeset_with(vec![working_child.clone()]))
            .await
            .expect("move the grounding child into a live working band");
        let submit_rendered = submit_store
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "grounded summary")),
                enrichment_expectation(&parent, &working_child, None),
            )
            .await
            .expect_err("a submit grounded on a live working child must be rejected")
            .to_string();
        assert!(
            !submit_rendered.contains("re-ingest"),
            "an enrichment agent cannot re-ingest, so the remedy must not ask it to, got \
             {submit_rendered}"
        );
        assert!(
            submit_rendered.contains("resubmit"),
            "the remedy must name the action this caller CAN take, got {submit_rendered}"
        );
    }

    // ---- E4C-1B1E unit A: atomic enrichment-submit CAS ----------------------

    fn submit_enrichment(pass: u32, summary: &str) -> Enrichment {
        Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: pass,
            status: EnrichmentStatus::Enriched,
            summary: summary.to_string(),
        }
    }

    /// A contained-node fixture: parent + one child, both committed at `version`,
    /// joined by an open `contains` edge.
    fn enrichment_seed(version: i64) -> (Node, Node, Edge) {
        let scope = Scope::Artifact(artifact());
        let mut parent = plain_node("esubmit-parent", version);
        parent.core.content = Some("parent body".to_string());
        let mut child = plain_node("esubmit-child", version);
        child.core.content = Some("child body".to_string());
        let edge = Edge {
            from: parent.core.id.clone(),
            to: child.core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope,
            algo_provenance: "hylla-ingest.structural@0.2.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(version)),
        };
        (parent, child, edge)
    }

    fn enrichment_expectation(
        parent: &Node,
        child: &Node,
        prior: Option<Enrichment>,
    ) -> CasExpectation {
        let mut children = BTreeMap::new();
        children.insert(
            child.core.id.clone(),
            hylla_storage::traits::EnrichmentChildAnchor {
                expected_snapshot_start: child.version.snapshot_start,
                expected_content_hash: child.core.content_fingerprint(),
                expected_prior_enrichment: child.enrichment.clone(),
            },
        );
        CasExpectation {
            node_id: parent.core.id.clone(),
            expected_snapshot_start: parent.version.snapshot_start,
            intent: CasIntent::EnrichmentSubmit {
                expected_content_fingerprint: parent.core.content_fingerprint(),
                expected_prior_enrichment: prior,
                children,
                dependencies: BTreeMap::new(),
            },
        }
    }

    fn enrichment_submit_cs(parent: &Node, enrichment: Enrichment) -> ChangeSet {
        let mut node = parent.clone();
        node.enrichment = Some(enrichment);
        changeset_with(vec![node])
    }

    #[tokio::test]
    async fn enrichment_submit_cannot_omit_a_published_child_with_a_working_close() {
        use futures::TryStreamExt;
        let storage = vector_store().await;
        let start = Snapshot::committed(1).unwrap();
        let (parent, live_child, live_edge) = enrichment_seed(start.value());
        let child = located_lib_node("esubmit-provisional-child", start.value());
        let scope = parent.core.scope.clone();
        let query = hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(parent.core.id.clone()),
            to: Some(child.core.id.clone()),
            kinds: vec!["contains".into()],
            ..Default::default()
        };
        let head = || storage.edges(query.clone()).try_collect::<Vec<_>>();
        let child_edge = Edge {
            to: child.core.id.clone(),
            ..live_edge.clone()
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec![],
                nodes: vec![parent.clone(), live_child.clone(), child.clone()],
                edges: vec![live_edge, child_edge],
            })
            .await
            .unwrap();
        assert_eq!(head().await.unwrap().len(), 1);
        storage
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: scope.clone(),
                    id: child.core.id.clone(),
                    expected_snapshot: start,
                    expected_region_hash: child.core.locator.as_ref().unwrap().region_hash.clone(),
                },
            )])
            .await
            .unwrap();
        assert!(head().await.unwrap().is_empty());
        let result = storage
            .apply_enrichment_submit(
                enrichment_submit_cs(&parent, submit_enrichment(1, "grounded in one child")),
                enrichment_expectation(&parent, &live_child, None),
                vec![1.0; 8],
            )
            .await;
        storage.abandon_working_band(&artifact()).await.unwrap();
        assert_eq!(head().await.unwrap().len(), 1, "abandon restores the link");
        assert!(
            matches!(result, Err(SqliteError::CasDrift { ref id, cause: CasDriftCause::AnchorDrift, ref detail }) if id == &parent.core.id && detail.starts_with("containment child set drifted:")),
            "submit must reject omission of the provisionally closed child: {result:?}"
        );
        assert_eq!(
            storage
                .get_node(&scope, &parent.core.id)
                .await
                .unwrap()
                .enrichment,
            None
        );
    }

    #[tokio::test]
    async fn enrichment_submit_frontier_matches_corpus_head_with_a_closed_endpoint() {
        use futures::TryStreamExt;
        use hylla_model::EdgeQuery;

        let storage = vector_store().await;
        assert_eq!(storage.role, StoreRole::Corpus);
        let start = Snapshot::committed(1).unwrap();
        let end = Snapshot::committed(2).unwrap();
        let (parent, live_child, live_edge) = enrichment_seed(start.value());
        let mut closed_child = plain_node("esubmit-closed-child", start.value());
        let closed_edge = Edge {
            to: closed_child.core.id.clone(),
            ..live_edge.clone()
        };
        let scope = parent.core.scope.clone();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), live_child.clone(), closed_child.clone()],
                edges: vec![live_edge, closed_edge],
            })
            .await
            .expect("seed both bound containment links");
        closed_child.version = closed_child.version.close(end).unwrap();
        let closed_id = closed_child.core.id.clone();
        storage
            .apply(changeset_with(vec![closed_child]))
            .await
            .expect("close the endpoint without restating the link");

        let history = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(parent.core.id.clone()),
                to: Some(closed_id),
                kinds: vec!["contains".into()],
                snapshot: Some(hylla_model::SnapshotPredicate::AtOrBefore(end)),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("read stored containment history");
        assert_eq!(history.len(), 1);
        assert!(history[0].version.is_open(), "only the endpoint closed");

        let head = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(parent.core.id.clone()),
                kinds: vec!["contains".into()],
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("read HEAD containment");
        assert_eq!(
            head.iter().map(|edge| &edge.to).collect::<Vec<_>>(),
            vec![&live_child.core.id],
            "HEAD sees only the live child"
        );

        let summary = submit_enrichment(1, "grounded in the live child");
        let batch = enrichment_submit_cs(&parent, summary.clone());
        let correct = enrichment_expectation(&parent, &live_child, None);
        let mut wrong = correct.clone();
        let CasIntent::EnrichmentSubmit { children, .. } = &mut wrong.intent else {
            unreachable!("enrichment expectation must check the child set");
        };
        children.clear();
        let summary_vector = vec![1.0; 8];
        let err = storage
            .apply_enrichment_submit(batch.clone(), wrong, summary_vector.clone())
            .await
            .expect_err("CAS must reject a frontier missing the live child");
        assert!(
            matches!(
                err,
                SqliteError::CasDrift {
                    ref id,
                    cause: CasDriftCause::AnchorDrift,
                    ref detail,
                } if id == &parent.core.id && detail.starts_with("containment child set drifted:")
            ),
            "expected containment child set drift, got {err:?}"
        );
        assert_eq!(
            storage
                .get_node(&scope, &parent.core.id)
                .await
                .unwrap()
                .enrichment,
            None,
            "the refused submit must not write enrichment"
        );

        storage
            .apply_enrichment_submit(batch, correct, summary_vector)
            .await
            .expect("CAS must accept the same containment frontier as HEAD");
        assert_eq!(
            storage
                .get_node(&scope, &parent.core.id)
                .await
                .unwrap()
                .enrichment,
            Some(summary)
        );
    }

    /// A frontier refusal stops a submit that closes NOTHING, so the clobber
    /// sentence would mis-describe the fault — yet the agent needs the same
    /// remedy, and it can only receive one if the frontier site renders it too.
    /// Driven through the production submit surface over embedded SQLite,
    /// because a remedy present only in the guard is invisible from the caller.
    #[tokio::test]
    async fn enrichment_submit_on_a_working_frontier_edge_states_its_remedy() {
        let storage = store().await;
        let main = artifact();
        let committed = Snapshot::committed(1).unwrap().value();
        let (parent, child, edge) = enrichment_seed(committed);
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![edge.clone()],
            })
            .await
            .expect("seed parent+child+contains");

        let mut working_edge = edge;
        working_edge.version = SnapshotWindow::open(Snapshot::new(committed + 4));
        storage
            .seed_raw(ChangeSet {
                scope: Scope::Artifact(main.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![working_edge],
            })
            .await
            .expect("move the containment frontier edge into a live working band");

        let err = storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "grounded summary")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
            .expect_err("a submit grounded on a live working frontier edge must be rejected");
        assert!(
            matches!(
                err,
                SqliteError::CasDrift {
                    cause: CasDriftCause::FrontierMidEdit {
                        remedy: ClobberRemedy::EnrichmentSubmit
                    },
                    ..
                }
            ),
            "a mid-edit frontier is typed apart from a clobber, got {err:?}"
        );
        let rendered = err.to_string();

        assert!(
            rendered.contains("To proceed:"),
            "a frontier refusal must name a remedy like every other working-band refusal, got \
             {rendered}"
        );
        assert!(
            rendered.contains(
                "re-request enrichment context once the GDD session has promoted, then resubmit \
                 against the fresh anchors"
            ),
            "the remedy must be the submitting agent's, got {rendered}"
        );
        assert!(
            !rendered.contains("would close a LIVE GDD working open row"),
            "this submit closes no row — the clobber sentence would name a fault that did not \
             happen, got {rendered}"
        );
        assert!(
            rendered.contains("the grounding frontier is mid-edit"),
            "the leading sentence must state the real fault, got {rendered}"
        );
    }

    /// The concept submitter owns neither the GDD session nor an enrichment
    /// context request, so both of the older remedies name authority it does
    /// not hold. The only move it has is to come back once the session settles,
    /// and it learns that only if this site renders its own remedy. Driven
    /// through the production `apply_cas` surface over embedded SQLite.
    #[tokio::test]
    async fn concept_submit_over_a_working_open_row_states_the_resubmit_remedy() {
        let storage = store().await;
        let mut live = initialize_node(" \n");
        live.version =
            SnapshotWindow::open(Snapshot::new(Snapshot::committed(1).unwrap().value() + 5));
        storage
            .seed_raw(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![live],
                edges: Vec::new(),
            })
            .await
            .expect("seed the concept identity into a live GDD working band");

        let rendered = storage
            .apply_cas(
                initialize_changeset("grounded concept body"),
                initialize_expectation(InitializeContentExpected::Blank),
            )
            .await
            .expect_err("a concept submit over a live working open row must be rejected")
            .to_string();

        assert!(
            rendered.contains("To proceed:"),
            "a concept-submit refusal must name a remedy like every other working-band refusal, \
             got {rendered}"
        );
        assert!(
            rendered.contains(
                "resubmit this concept once the GDD session on the artifact has promoted or been \
                 abandoned"
            ),
            "the remedy must be the submitting agent's own, got {rendered}"
        );
        assert!(
            !rendered.contains("re-ingest"),
            "this agent cannot ingest, so the remedy must not ask it to, got {rendered}"
        );
    }

    /// TWO REAL HANDLES on ONE file db submit from the SAME stale prior read:
    /// exactly one lands, the loser is a typed `CasDrift`, and the durable row
    /// carries exactly the winner's summary at ONE physical row (in-place, no
    /// second lineage entry). The barrier proves same-stale-expectation
    /// one-winner serialization; it intentionally does not claim forced
    /// transaction overlap or lock contention. `snapshot_start` alone cannot
    /// supply this guarantee — an in-place write never advances it, so the
    /// prior-enrichment anchor serializes the two writers.
    #[tokio::test]
    async fn enrichment_submit_two_handles_same_stale_expectation_have_one_winner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("enrichment-submit-race.db");
        let a = SqliteStorage::open_local_waiting(&path).await;
        a.ensure_schema().await.expect("ensure schema");
        let b = SqliteStorage::open_local_waiting(&path).await;

        let committed = Snapshot::committed(1).unwrap().value();
        let (parent, child, edge) = enrichment_seed(committed);
        a.apply(ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes: vec![parent.clone(), child.clone()],
            edges: vec![edge],
        })
        .await
        .expect("seed parent+child+contains");

        let barrier = Arc::new(Barrier::new(2));
        let first_barrier = Arc::clone(&barrier);
        let second_barrier = Arc::clone(&barrier);
        let first = async {
            first_barrier.wait().await;
            a.apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "summary from writer A")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
        };
        let second = async {
            second_barrier.wait().await;
            b.apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "summary from writer B")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
        };
        let (first_result, second_result) = tokio::join!(first, second);
        let winner = match (&first_result, &second_result) {
            (Ok(_), Err(SqliteError::CasDrift { .. })) => "summary from writer A",
            (Err(SqliteError::CasDrift { .. }), Ok(_)) => "summary from writer B",
            pair => panic!("expected exactly one Ok + one CasDrift, got {pair:?}"),
        };

        let mut rows = a
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE node_id = ?1",
                [parent.core.id.as_str()],
            )
            .await
            .expect("physical row count");
        let physical: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(
            physical, 1,
            "an in-place submit writes ONE physical row, never a second lineage entry"
        );

        let head = a
            .get_node(&Scope::Artifact(artifact()), &parent.core.id)
            .await
            .expect("HEAD after race");
        assert_eq!(
            head.enrichment.expect("winner's enrichment").summary,
            winner,
            "the durable summary is exactly the winner's, never a blend"
        );
        assert_eq!(
            head.version.snapshot_start.value(),
            committed,
            "the winning submit advanced no window"
        );
    }

    /// A LIVE GDD working open row (target OR child) and a working-band `contains`
    /// edge each reject the submit LOUD with zero writes: an in-place enrichment
    /// write onto working residue is exactly what the next
    /// `reconcile_working_band` destroys, and a mid-edit frontier cannot ground a
    /// committed summary. Seeded raw — no public writer can create these rows.
    #[tokio::test]
    async fn enrichment_submit_rejects_working_band_rows_and_edges_without_writes() {
        let committed = Snapshot::committed(1).unwrap().value();
        let working = committed + 7;
        let scope = Scope::Artifact(artifact());

        // (a) target open row is in the working band.
        let storage = store().await;
        let (parent, child, edge) = enrichment_seed(committed);
        let mut working_parent = parent.clone();
        working_parent.version = SnapshotWindow::open(Snapshot::new(working));
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![working_parent.clone(), child.clone()],
                edges: vec![edge.clone()],
            })
            .await
            .expect("seed working-band target raw");
        let err = storage
            .apply_cas(
                enrichment_submit_cs(&working_parent, submit_enrichment(1, "s")),
                enrichment_expectation(&working_parent, &child, None),
            )
            .await
            .expect_err("a working-band target must be rejected");
        // CasDrift ALONE: an or-pattern here cannot detect a revert to the
        // remedy-free variant, which is the whole point of this arm. The
        // variant alone is not enough either — the actionable half is the
        // remedy, and a submitter holding no session authority can carry out
        // only `EnrichmentSubmit`'s. The offending bound here is a START, which
        // is what keeps the end label a real choice rather than a constant the
        // sibling end-offender test could not tell apart.
        let SqliteError::CasDrift { detail, .. } = &err else {
            panic!("working-band target rejects with the clobber producer's CasDrift, got {err:?}");
        };
        assert!(
            detail.contains(&ClobberRemedy::EnrichmentSubmit.to_string()),
            "the refusal carries the EnrichmentSubmit remedy, got {detail}"
        );
        assert!(
            detail.contains(&format!("{} {working}", WindowBound::Start)),
            "the refusal names the START that collided, got {detail}"
        );

        // (b) child open row is in the working band.
        let storage = store().await;
        let (parent, child, edge) = enrichment_seed(committed);
        let mut working_child = child.clone();
        working_child.version = SnapshotWindow::open(Snapshot::new(working));
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), working_child.clone()],
                edges: vec![edge.clone()],
            })
            .await
            .expect("seed working-band child raw");
        let err = storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "s")),
                enrichment_expectation(&parent, &working_child, None),
            )
            .await
            .expect_err("a working-band child must be rejected");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, .. } if *id == working_child.core.id),
            "typed CasDrift naming the working-band child, got {err:?}"
        );
        assert_eq!(
            enriched_row_count(&storage).await,
            0,
            "the rejected submit wrote no enrichment"
        );

        // (c) the containment edge itself is working-band residue.
        let storage = store().await;
        let (parent, child, mut working_edge) = enrichment_seed(committed);
        working_edge.version = SnapshotWindow::open(Snapshot::new(working));
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![working_edge],
            })
            .await
            .expect("seed working-band contains edge raw");
        let err = storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "s")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
            .expect_err("a working-band contains edge must be rejected");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, .. } if *id == parent.core.id),
            "typed CasDrift naming the target, got {err:?}"
        );
        assert_eq!(
            enriched_row_count(&storage).await,
            0,
            "the rejected submit wrote no enrichment"
        );

        // (d) an anchored dependency's open row is in the working band: the
        //     refusal names the remedy, not a plain drift.
        let storage = store().await;
        let (parent, child, edge) = enrichment_seed(committed);
        let mut working_dependency = plain_node("esubmit-dependency", working);
        working_dependency.core.content = Some("dependency body".to_string());
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone(), working_dependency.clone()],
                edges: vec![edge],
            })
            .await
            .expect("seed working-band dependency raw");
        let mut expectation = enrichment_expectation(&parent, &child, None);
        let CasIntent::EnrichmentSubmit { dependencies, .. } = &mut expectation.intent else {
            unreachable!("enrichment_expectation builds an enrichment submit");
        };
        dependencies.insert(
            working_dependency.core.id.clone(),
            Snapshot::committed(1).unwrap(),
        );
        let err = storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "s")),
                expectation,
            )
            .await
            .expect_err("a working-band dependency must be rejected");
        assert!(
            matches!(
                &err,
                SqliteError::CasDrift {
                    id,
                    cause: CasDriftCause::WorkingBandClobber {
                        remedy: ClobberRemedy::EnrichmentSubmit
                    },
                    ..
                } if *id == working_dependency.core.id
            ),
            "the clobber refusal naming the working-band dependency, got {err:?}"
        );
        assert_eq!(
            enriched_row_count(&storage).await,
            0,
            "the rejected submit wrote no enrichment"
        );
    }

    /// How many rows currently carry any enrichment blob — the zero-write probe
    /// for a rejected submit.
    async fn enriched_row_count(storage: &SqliteStorage) -> i64 {
        let mut rows = storage
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes WHERE enrichment_json IS NOT NULL",
                (),
            )
            .await
            .expect("enrichment count query");
        rows.next().await.unwrap().unwrap().get(0).unwrap()
    }

    /// Corrupt lineage (two open rows for one identity) is a LOUD reject on both
    /// the target and the anchored-child read, never a CAS against an arbitrary
    /// row. Seeded raw at two distinct committed starts.
    #[tokio::test]
    async fn enrichment_submit_rejects_duplicate_open_rows_without_writes() {
        let committed = Snapshot::committed(1).unwrap().value();
        let scope = Scope::Artifact(artifact());
        let storage = store().await;
        let (parent, child, edge) = enrichment_seed(committed);
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![edge],
            })
            .await
            .expect("seed committed fixture");
        // A SECOND open row for the child identity, inserted directly (no writer
        // can produce this shape; `write_batch` would close the prior window).
        let a = artifact();
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                                    locator_json, content, snapshot_start,
                                    enrichment_json, enrichment_status, review_due, review_pass,
                                    veracity, embedding_rejected)
                 VALUES ('artifact', ?1, ?2, ?3, 'code.Function', 'esubmit-child',
                         NULL, 'child body', ?4, NULL, NULL, NULL, NULL, NULL, 0)",
                (
                    a.artifact_id.as_str(),
                    a.branch.as_str(),
                    child.core.id.as_str(),
                    Snapshot::committed(2).unwrap().value(),
                ),
            )
            .await
            .expect("insert a second open child row");

        let err = storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "s")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
            .expect_err("a duplicated open child row must be rejected");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == child.core.id && detail.contains("multiple open rows")),
            "typed CasDrift naming the corrupt child lineage, got {err:?}"
        );
        assert_eq!(
            enriched_row_count(&storage).await,
            0,
            "the rejected submit wrote no enrichment"
        );
    }

    /// Corrupt containment lineage with TWO distinct live edge rows to the SAME
    /// child is not a valid set frontier. The gate must reject rather than silently
    /// collapse the duplicate in its `BTreeSet`; detail remains content-free so it
    /// is safe for the agent-facing submit boundary. Seeded raw because public
    /// writers close the old row before opening its successor.
    #[tokio::test]
    async fn enrichment_submit_rejects_duplicate_live_contains_child_without_writes() {
        let committed = Snapshot::committed(1).unwrap().value();
        let scope = Scope::Artifact(artifact());
        let storage = store().await;
        let (parent, child, edge) = enrichment_seed(committed);
        storage
            .seed_raw(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![edge.clone()],
            })
            .await
            .expect("seed committed fixture");

        let a = artifact();
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO edges
                    (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
                     algo_provenance, confidence, confidence_tier, veracity, snapshot_start)
                 SELECT scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
                        algo_provenance, confidence, confidence_tier, veracity, ?5
                 FROM edges
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND from_id = ?3 AND to_id = ?4 AND edge_family = 'contains'
                   AND snapshot_start = ?6 AND {open}",
                    open = open_sql("")
                ),
                (
                    a.artifact_id.as_str(),
                    a.branch.as_str(),
                    parent.core.id.as_str(),
                    child.core.id.as_str(),
                    Snapshot::committed(2).unwrap().value(),
                    committed,
                ),
            )
            .await
            .expect("insert a second live contains row for the same child");

        let err = storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "s")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
            .expect_err("duplicated live containment child must reject");
        assert!(
            matches!(&err, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == parent.core.id
                    && detail.contains("duplicate live contains child identity")
                    && !detail.contains(child.core.id.as_str())),
            "typed, content-free target CasDrift expected, got {err:?}"
        );
        assert_eq!(
            enriched_row_count(&storage).await,
            0,
            "the rejected submit wrote no enrichment"
        );
    }

    /// The INVERTED graft: under `EnrichmentSubmit` ONLY the caller's enrichment
    /// is authoritative. A concurrent SAME-`snapshot_start` veracity +
    /// `embedding_rejected` write (invisible to the lineage anchor, and excluded
    /// from `content_fingerprint`) must survive the submit rather than being
    /// clobbered by the submitter's stale read.
    #[tokio::test]
    async fn enrichment_submit_grafts_a_concurrent_same_version_veracity_and_embed_write() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let committed = Snapshot::committed(1).unwrap().value();
        let (parent, child, edge) = enrichment_seed(committed);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![edge],
            })
            .await
            .expect("seed parent+child+contains");

        // A concurrent in-place write lands veracity + embed-reject at the SAME
        // snapshot_start (content untouched, so the fingerprint anchor still holds).
        let mut weighted = parent.clone();
        weighted.core.veracity = Some(0.75);
        weighted.core.embedding_rejected = true;
        storage
            .apply(changeset_with(vec![weighted]))
            .await
            .expect("concurrent same-version veracity/embed write");

        // The submitter's batch carries the STALE pre-write core.
        storage
            .apply_cas(
                enrichment_submit_cs(&parent, submit_enrichment(1, "grounded summary")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
            .expect("the submit lands");

        let head = storage
            .get_node(&scope, &parent.core.id)
            .await
            .expect("HEAD after submit");
        assert_eq!(
            head.enrichment.expect("submitted enrichment").summary,
            "grounded summary",
            "the caller's enrichment is authoritative"
        );
        assert_eq!(
            head.core.veracity,
            Some(0.75),
            "the concurrent veracity write survives the submit's stale read"
        );
        assert!(
            head.core.embedding_rejected,
            "the concurrent embed-reject write survives the submit's stale read"
        );
    }

    /// A summary submit never drops a node's `plain-text` label:
    /// the label is the stored row's, whatever the submitter's
    /// payload carries.
    #[tokio::test]
    async fn enrichment_submit_keeps_the_stored_split_label() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let committed = Snapshot::committed(1).unwrap().value();
        let (mut parent, child, edge) = enrichment_seed(committed);
        let label = hylla_model::SplitLabel {
            label: "plain-text".into(),
            splitter_version: 1,
            size_chars: 40,
        };
        parent.core.split_label = Some(label.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![edge],
            })
            .await
            .expect("seed a labelled parent, its child and the contains edge");

        let mut unlabelled = parent.clone();
        unlabelled.core.split_label = None;
        storage
            .apply_cas(
                enrichment_submit_cs(&unlabelled, submit_enrichment(1, "grounded summary")),
                enrichment_expectation(&parent, &child, None),
            )
            .await
            .expect("the submit lands");

        let head = storage
            .get_node(&scope, &parent.core.id)
            .await
            .expect("HEAD after submit");
        assert_eq!(
            head.enrichment.expect("submitted enrichment").summary,
            "grounded summary"
        );
        assert_eq!(head.core.split_label, Some(label), "the label survives");
    }
}
